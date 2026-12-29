//! Contact geometry comes from native proxies, but each animal owns its
//! own inertia. The airborne solver only responds to translational pushes.
use super::*;
use crate::walking::{WalkingCamera, PLAYER_KG};
use frontier_physics::contact::Site as PhysicalSite;

pub(super) fn airborne(b: &Bird, point: DVec3) -> PhysicalSite {
    PhysicalSite {
        arm: point - b.body().at,
        velocity: b.velocity(),
        inverse_mass: b.mass().recip(),
        ..PhysicalSite::FIXED
    }
}

pub(super) fn submerged(a: &frontier_creatures::swim::Swimmer, point: DVec3) -> PhysicalSite {
    let arm = point - a.center();
    PhysicalSite {
        arm,
        velocity: a.velocity() + a.spin().cross(arm),
        inverse_mass: a.mass().recip(),
        inverse_inertia: a.world_inertia().inverse(),
    }
}

pub(super) fn grounded(a: &Animal, point: DVec3) -> PhysicalSite {
    let arm = point - a.body().at;
    PhysicalSite {
        arm,
        velocity: a.velocity() + a.spin().cross(arm),
        inverse_mass: a.base_mass().recip(),
        inverse_inertia: a.world_inertia().inverse(),
    }
}

#[derive(Clone, Copy)]
pub(in crate::mining) struct Site {
    owner: Owner,
    model: Option<u64>,
    part: usize,
    point: DVec3,
    pub(super) physical: PhysicalSite,
    pub(in crate::mining) velocity: Vec3,
}
impl Site {
    fn dv(&self, j: DVec3) -> DVec3 {
        self.physical.response(j)
    }
    pub(in crate::mining) fn response(&self, j: Vec3) -> Vec3 {
        self.dv(j.as_dvec3()).as_vec3()
    }
}

impl Scene {
    #[cfg(test)]
    pub(super) fn site(&self, owner: Owner, point: DVec3) -> Site {
        self.part_site(owner, 0, point)
    }
    pub(super) fn part_site(&self, owner: Owner, part: usize, point: DVec3) -> Site {
        let site = self
            .actors
            .iter()
            .find(|a| a.owner == owner)
            .and_then(|a| a.damage.site(part, point))
            .unwrap_or_else(|| match owner {
                Owner::Flyer | Owner::Flock(_) => airborne(self.bird_for(owner), point),
                Owner::Walker(id) => grounded(self.animal(id), point),
                Owner::Koi | Owner::School(_) => submerged(self.swimmer(owner), point),
            });
        Site {
            owner,
            model: None,
            part,
            point,
            physical: site,
            velocity: site.velocity.as_vec3(),
        }
    }

    // A routine body contact must not replace the scene's current player
    // disturbance. Return true when a live motor base received the impulse.
    pub(super) fn pair_push(&mut self, site: Site, j: DVec3) -> bool {
        if let Some(a) = self.actors.iter_mut().find(|a| a.owner == site.owner) {
            if a.damage.push(site.part, site.point, j) {
                return false;
            }
        }
        match site.owner {
            Owner::Flock(_) | Owner::School(_) => self.wild.push(site.owner, site.point, j),
            Owner::Flyer => {
                let flyer = self.flyer.as_mut().unwrap();
                flyer.bird.push(j);
                flyer.alert = 0.6;
            }
            Owner::Koi => self.koi.as_mut().unwrap().push(site.point, j),
            Owner::Walker(id) => self.pack.animal_mut(id).unwrap().push(site.point, j),
        }
        true
    }

    pub(super) fn push(&mut self, site: Site, j: DVec3) {
        if !self.pair_push(site, j) {
            return;
        }
        let duration = match site.owner {
            Owner::Flock(_) | Owner::School(_) => 180,
            Owner::Walker(_) => 120,
            _ => return,
        };
        self.disturbance = Some((
            site.point - j.normalize_or_zero() * 0.7,
            self.ticks() + duration,
        ));
    }

    pub(super) fn contact_walker(&mut self, walker: &mut WalkingCamera) -> Option<(Cell, Cell)> {
        let (lo, hi) = walker.occupied_bounds()?;
        for i in 0..self.actors.len() {
            let owner = self.actors[i].owner;
            let (rig, root) = match owner {
                Owner::Flyer | Owner::Flock(_) => {
                    let b = self.bird_for(owner);
                    (b.rig(), b.body().at)
                }
                Owner::Koi | Owner::School(_) => {
                    let a = self.swimmer(owner);
                    (a.rig(), a.body().at)
                }
                Owner::Walker(id) => {
                    let a = self.animal(id);
                    (a.rig(), a.body().at)
                }
            };
            if !self.actors[i].damage.active()
                && root.distance_squared(root.clamp(lo, hi)) > self.actors[i].bounds.reach.powi(2)
            {
                continue;
            }
            // Use the same inscribed spheres as trunk/terrain contact.
            // One impulse per pair avoids scaling with the voxel count.
            let mut best = (rig.pitch * 0.5).powi(2);
            let mut contact = None;
            for (part, k) in rig.parts().zip(self.actors[i].parts.clone()) {
                let (origin, q) = self.models[k].model_pose();
                for b in &part.cells {
                    let p = origin + q.as_dquat() * (b.center - self.offsets[k]);
                    let d = p - p.clamp(lo, hi);
                    if d.length_squared() < best {
                        best = d.length_squared();
                        let center = (lo + hi) * 0.5;
                        let n = d
                            .try_normalize()
                            .or_else(|| (p - center).try_normalize())
                            .or_else(|| (origin - center).try_normalize())
                            .unwrap_or(DVec3::Y);
                        contact = Some((p, n, k - self.actors[i].parts.start));
                    }
                }
            }
            if let Some((p, n, part)) = contact {
                let site = self.part_site(owner, part, p);
                let speed =
                    (DVec3::from_array(walker.velocity()) - site.velocity.as_dvec3()).dot(n);
                let inverse = n.dot(site.dv(n)) + PLAYER_KG.recip();
                if speed > 0. {
                    let j = n * (speed.min(6.) / inverse);
                    self.push(site, j);
                    walker.hull_reaction(-j / PLAYER_KG);
                    let shock = 0.5 * j.dot(site.dv(j)) * site.physical.inverse_mass;
                    if shock >= damage::STUMBLE {
                        damage::stumble(self, i);
                    }
                }
            }
        }
        Some((
            Cell::from_meters(lo.to_array()),
            Cell::from_meters(hi.to_array()),
        ))
    }
}
impl Mining {
    // Merge the moving models into each live query. Leave the expensive
    // terrain/settled-body cache and its revision key untouched.
    pub(in crate::mining) fn current_aim(&self, world: &World, camera: Camera) -> Option<Aim> {
        if !self.has_creatures() {
            return self.aim;
        }
        let (eye, dir) = crate::highlands::pick_ray(world, camera);
        let range = if self.pick.is_some() {
            PICK_REACH
        } else {
            HAND_REACH
        };
        let mut aim = self.aim;
        for m in self.creature_models() {
            let limit = aim.map_or(range, |a| a.hit.distance);
            if let Some(hit) = m.ray(eye, dir, limit) {
                if hit.distance < limit || aim.is_none() {
                    aim = Some(Aim {
                        hit,
                        point: eye + dir.as_dvec3().normalize() * hit.distance,
                        body: Some(m.id),
                    });
                }
            }
        }
        aim.filter(|a| a.hit.normal != [0; 3])
    }

    pub(in crate::mining) fn sweep_creature(
        &self,
        stroke: &Stroke,
        tool: &Lattice,
        origin: DVec3,
        hit: &mut Option<Contact>,
    ) {
        let motion = stroke.motion;
        let grip = origin + motion.start.position.as_dvec3();
        for m in self.creature_models() {
            if !m.within(grip, 1.6) {
                continue;
            }
            let limit = hit.as_ref().map_or(pickaxe::STEP, |h| h.time);
            if let Some((moving, cell, time, normal, p)) = m.sweep_pick(motion, origin, tool, limit)
            {
                if hit.as_ref().is_none_or(|h| time < h.time) {
                    *hit = Some(Contact {
                        body: Some(m.id),
                        moving,
                        cell,
                        time,
                        normal,
                        point: p,
                    });
                }
            }
        }
    }

    pub(in crate::mining) fn creature_site(&self, id: Option<u64>, point: DVec3) -> Option<Site> {
        let id = id?;
        let scene = self
            .companion
            .scenes()
            .find(|s| s.models.iter().any(|m| m.id == id))?;
        let index = scene.models.iter().position(|m| m.id == id)?;
        let actor = scene.actors.iter().find(|a| a.parts.contains(&index))?;
        let mut site = scene.part_site(actor.owner, index - actor.parts.start, point);
        site.model = Some(id);
        Some(site)
    }

    pub(in crate::mining) fn transfer_to_creature(&mut self, site: Site, j: Vec3, grip_loss: f32) {
        let Some(scene) = self.companion.scenes_mut().find(|s| {
            site.model
                .is_none_or(|id| s.models.iter().any(|m| m.id == id))
        }) else {
            return;
        };
        scene.startle(site.point, 5.5);
        let impulse = j.as_dvec3();
        let kinetic = 0.5 * impulse.dot(site.dv(impulse));
        let work = impulse.dot(site.physical.velocity) + kinetic;
        scene.push(site, impulse);
        let loss = (f64::from(grip_loss) - work).max(0.);
        let shock = kinetic.max(loss) * site.physical.inverse_mass;
        let work =
            work + damage::impact(scene, site.owner, site.part, site.point, shock, 0.2 * loss);
        self.impacts += 1;
        self.ledger.body_motion_j += work;
        self.ledger.finish(grip_loss, work as f32, 0.);
    }

    pub(in crate::mining) fn hand_contacts_creature(
        &mut self,
        aim: Aim,
        hand: Vec3,
        mass: f32,
    ) -> bool {
        let Some(site) = self.creature_site(aim.body, aim.point) else {
            return false;
        };
        let model = self
            .creature_models()
            .find(|m| Some(m.id) == aim.body)
            .unwrap();
        let normal = model.model_pose().1 * IVec3::from_array(aim.hit.normal).as_vec3();
        let j = pickaxe::coupled_contact_impulse(
            hand - site.velocity,
            normal,
            |j| j / mass + site.response(j),
            0.,
        );
        if j.length_squared() > 0. {
            self.transfer_to_creature(site, -j, -j.dot(hand + j * (0.5 / mass)));
        }
        true
    }

    // One pressure sample per physical body before excavation. A broken
    // wing behind cover must not be thrown with an exposed torso.
    pub(in crate::mining) fn blast_creature(&mut self, world: &World, point: DVec3, radius: f64) {
        for scene in self.companion.scenes_mut() {
            scene.startle(point, (radius * 12.).max(12.));
            for i in 0..scene.actors.len() {
                let owner = scene.actors[i].owner;
                let count = if scene.actors[i].damage.active() {
                    scene.actors[i].parts.len()
                } else {
                    1
                };
                for part in 0..count {
                    let at = if let Some(site) = scene.actors[i].damage.site(part, DVec3::ZERO) {
                        -site.arm
                    } else {
                        match owner {
                            Owner::Flyer | Owner::Flock(_) => scene.bird_for(owner).body().at,
                            Owner::Walker(id) => scene.animal(id).body().at,
                            Owner::Koi | Owner::School(_) => scene.swimmer(owner).center(),
                        }
                    };
                    let delta = at - point;
                    let distance = delta.length();
                    let reach = radius * 2.5;
                    if distance >= reach {
                        continue;
                    }
                    let direction = delta.try_normalize().unwrap_or(DVec3::Y);
                    let cover = distance - 2. * voxel_size();
                    if cover > 0.
                        && frontier_world::raycast_solid(
                            world,
                            at.to_array(),
                            (-direction).to_array(),
                            cover,
                        )
                        .is_some()
                    {
                        continue;
                    }
                    let site = scene.part_site(owner, part, at);
                    let speed = 9. * (1. - distance / reach).powi(2);
                    scene.push(site, direction * (speed / site.physical.inverse_mass));
                    let shock = 0.5 * speed * speed;
                    damage::impact(
                        scene,
                        owner,
                        part,
                        point,
                        shock,
                        0.05 * shock / site.physical.inverse_mass,
                    );
                }
            }
        }
    }
}
