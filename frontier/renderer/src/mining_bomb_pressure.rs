//! A detonation is a single external impulse event. Gather pressure in the
//! intact scene, apply one resultant to each owner and leave all topology
//! changes to the ordinary native fracture publication.
use super::*;
use crate::falling_body::impact;

#[path = "mining_bomb_exposure.rs"]
mod exposure;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PulseReport {
    pub impacted: usize,
    pub impacted_chips: usize,
    pub impacted_aircraft: usize,
    pub impacted_wreckage: usize,
    pub impacted_boats: usize,
    pub budget_j: f64,
    /// Positive kinetic work, including the vented casing on a mounted hit.
    pub work_j: f64,
    /// Work admitted to the contact ledger plus yielded aircraft joints.
    pub damage_j: f64,
    pub impulse_ns: f64,
    /// Opposite impulse taken by the casing and surrounding medium.
    pub reaction_ns: DVec3,
}

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Body(usize),
    Chip(usize),
    Aircraft,
    Wreckage(usize),
    Boat,
}

#[derive(Clone, Copy)]
enum Feature {
    Cell(Cell),
    Station(usize),
}

struct Target {
    owner: Owner,
    id: u64,
    feature: Feature,
    point: DVec3,
    direction: DVec3,
    weight: f64,
}

fn mounted(state: &State, bodies: &[FallingBody]) -> Option<Target> {
    let State::Armed { mount: Mount::Body { id, cell, offset }, .. } = *state else {
        return None;
    };
    let slot = bodies.iter().position(|b| b.id == id)?;
    let body = &bodies[slot];
    body.local_material(cell)?;
    let half = DVec3::splat(voxel_size() * 0.5);
    let face = offset.clamp(-half, half);
    let (center, rotation) = body.face_pose(cell);
    let rotation = rotation.as_dquat().normalize();
    Some(Target {
        owner: Owner::Body(slot), id, feature: Feature::Cell(cell),
        point: center + rotation * face,
        direction: (rotation * (face - offset)).try_normalize()?,
        weight: 1.,
    })
}

impl FlightScene<'_> {
    fn aircraft(&self) -> Option<(&crate::aircraft::Aircraft, Camera)> {
        self.parked.as_deref().map(|(plane, pose)| (plane, *pose))
            .or_else(|| self.pilot.as_ref().map(|(plane, pose)| (&**plane, *pose)))
    }

    fn pressure(&mut self, station: usize, origin: DVec3, impulse: DVec3, work: &mut f64) {
        if let Some((plane, pose)) = self.parked.as_deref_mut() {
            plane.pressure(*pose, station, origin, impulse, work, self.wreckage);
        } else if let Some((plane, pose)) = &mut self.pilot {
            plane.pressure(*pose, station, origin, impulse, work, self.wreckage);
        }
    }
}

// Solve u J + inverse J²/2 <= allocation/2. Include the signed contact
// velocity, hence the current spin. Use the stable root for an outgoing
// piece. Energy lost while arresting an incoming piece is never reissued.
fn motion_limit(u: f64, inverse: f64, allocation: f64) -> f64 {
    let root = (u * u + inverse * allocation).sqrt();
    if u > 0. {
        allocation / (root + u)
    } else {
        (root - u) / inverse
    }
}

impl Mining {
    #[cfg(test)]
    pub(in crate::mining::bomb) fn strike_bomb_pieces(
        &mut self, world: &mut World, origin: DVec3, multiplier: u64,
    ) -> PulseReport {
        self.strike_bomb_pieces_in(world, origin, multiplier, None, None)
    }

    pub(in crate::mining::bomb) fn strike_bomb_pieces_in(
        &mut self, world: &mut World, origin: DVec3, multiplier: u64,
        mut flight: Option<&mut FlightScene<'_>>, mut vessel: Option<&mut (crate::rowboat::Boat, Mining)>,
    ) -> PulseReport {
        let mut pulse = PulseReport {
            budget_j: pulse_budget_j(multiplier),
            ..Default::default()
        };
        if multiplier == 0 || (self.detached.is_empty() && self.fractures.is_empty()
            && flight.is_none() && vessel.is_none())
        {
            return pulse;
        }
        // Match the creature pressure reach. Limit the instantaneous wave
        // to a local 64 m horizon even for an arbitrarily large terrain cut.
        let reach = (2.5 * voxel_size() * (squared_radius(multiplier) as f64).sqrt()).min(64.);
        let front_speed = SEPARATION_SPEED * reach / (2.5 * voxel_size() * f64::from(RADIUS));
        let mount = mounted(&self.bomb, &self.detached);
        let mounted_id = mount.as_ref().map(|t| t.id);
        let targets = exposure::gather(
            world, self, mounted_id, origin, reach, flight.as_deref(), vessel.as_deref(),
        );
        // An isolated distant chip intercepts only a fraction of the wave.
        // Neither dense crowds nor the attached owner can multiply its work.
        let divisor = mount.iter().chain(&targets).map(|t| t.weight).sum::<f64>().max(1.);
        let mut charges = Vec::new();
        let (mut first, mut end) = (self.detached.len(), 0);
        for target in mount.into_iter().chain(targets) {
            let attached = mounted_id == Some(target.id);
            // Every pressure ray goes through the detonation. For their sum
            // J the total moment is exactly (origin - center) x J. Apply it
            // once, retaining the strongest actual face for the bond solve.
            let site = match target.owner {
                Owner::Body(slot) => {
                    let Feature::Cell(cell) = target.feature else { continue };
                    let body = &self.detached[slot];
                    if body.id != target.id || body.local_material(cell).is_none() {
                        continue;
                    }
                    body.contact_site(if attached { target.point } else { origin })
                }
                Owner::Chip(slot) => {
                    let chip = &self.fractures[slot];
                    if chip.body.runtime_id != target.id {
                        continue;
                    }
                    chip.body.node().site(origin)
                }
                Owner::Aircraft => {
                    let Some((plane, pose)) = flight.as_deref().and_then(|f| f.aircraft()) else {
                        continue;
                    };
                    let node = plane.node(pose);
                    if node.id != target.id { continue; }
                    node.site(origin)
                }
                Owner::Wreckage(slot) => {
                    let Some(body) = flight.as_ref().and_then(|f| f.wreckage.bodies.get(slot)) else {
                        continue;
                    };
                    if body.runtime_id != target.id { continue; }
                    body.node().site(origin)
                }
                Owner::Boat => {
                    let Some((boat, _)) = vessel.as_deref() else { continue };
                    let node = boat.node();
                    if node.id != target.id { continue; }
                    node.site(origin)
                }
            };
            let n = target.direction;
            let inverse = n.dot(site.response(n));
            if !inverse.is_finite() || inverse <= 0. { continue; }
            let allocation = pulse.budget_j * (target.weight / divisor);
            let mut j = (2. * allocation / front_speed).min(SEPARATION_SPEED / inverse);
            let (speed, work) = if attached {
                // The co-moving casing takes -J, cancelling the terms linear
                // in velocity. A lone 1x mount retains its old separation law.
                let reduced_inverse = MASS.recip() + inverse;
                j = j.min(front_speed / reduced_inverse).min((allocation / reduced_inverse).sqrt());
                (j * reduced_inverse, 0.5 * j * j * reduced_inverse)
            } else {
                let u = n.dot(site.velocity);
                j = j.min(motion_limit(u, inverse, allocation));
                (front_speed, j * (u + 0.5 * j * inverse))
            };
            let impulse = n * j;
            let half = 0.5 * allocation;
            // Like native contact damage, the station solver cannot use
            // more than the incident stopping work. A local reservation
            // also keeps tiny yield increments measurable at huge strength.
            let station_cap = half.min(0.5 * j * speed);
            match target.owner {
                Owner::Body(slot) => {
                    let Feature::Cell(cell) = target.feature else { continue };
                    let body = &mut self.detached[slot];
                    // Round the reservation down at the f32 contact solver.
                    // Ejecta can consume any remaining energy.
                    let mut cap = half as f32;
                    if f64::from(cap) > half {
                        cap = cap.next_down();
                    }
                    if let Some(work) = impact::CollisionWork::charge(
                        body, cell, target.point, impulse.as_vec3(), speed as f32, cap,
                    ) {
                        first = first.min(slot);
                        end = end.max(slot + 1);
                        charges.push(work);
                    }
                    let sleeping = body.sleeping();
                    body.contact_reaction(site, impulse);
                    if sleeping {
                        self.contacts.wake(slot, body);
                    }
                    pulse.impacted += 1;
                }
                Owner::Chip(slot) => {
                    // Loose chips have a rigid pose and inertia but no bond
                    // graph. Only their positive kinetic work is charged.
                    let body = &mut self.fractures[slot].body;
                    body.velocity = (body.velocity.as_dvec3() + impulse * site.inverse_mass).as_vec3();
                    let spin = site.inverse_inertia * site.arm.cross(impulse);
                    body.angular = (body.angular.as_dvec3() + spin).as_vec3();
                    body.sleep = 0.;
                    self.debris.wake_one(&mut self.fractures, slot);
                    pulse.impacted_chips += 1;
                }
                Owner::Aircraft => {
                    let Feature::Station(station) = target.feature else { continue };
                    let mut remaining = station_cap;
                    flight.as_mut().unwrap().pressure(station, origin, impulse, &mut remaining);
                    pulse.damage_j += station_cap - remaining;
                    pulse.impacted_aircraft += 1;
                }
                Owner::Wreckage(slot) => {
                    let station = match target.feature {
                        Feature::Station(i) => Some(i),
                        Feature::Cell(_) => None,
                    };
                    let mut remaining = station_cap;
                    flight.as_mut().unwrap().wreckage.pressure_fragment(
                        slot, station, origin, impulse, &mut remaining,
                    );
                    pulse.damage_j += station_cap - remaining;
                    pulse.impacted_wreckage += 1;
                }
                Owner::Boat => {
                    vessel.as_mut().unwrap().0.contact_reaction(site, impulse);
                    pulse.impacted_boats += 1;
                }
            }
            pulse.impulse_ns += j;
            pulse.reaction_ns -= impulse;
            pulse.work_j += work.max(0.);
        }
        if pulse.impacted != 0 {
            // A remote trigger can arrive between contacts on the worker
            // and their publication, even when no terrain cell changes.
            self.worker.invalidate();
            self.aim_signature = None;
        }
        if !charges.is_empty() {
            let before = self.body_fractures.ledger.input_j;
            // The damage solver indexes its input slice by owner ID. A
            // single hit should never index thousands of remote sleepers.
            let cuts = impact::apply_into(
                &mut charges, world, &mut self.detached[first..end], &mut self.body_fractures, None,
            );
            debug_assert!(cuts.is_empty());
            pulse.damage_j += self.body_fractures.ledger.input_j - before;
        }
        pulse
    }
}
