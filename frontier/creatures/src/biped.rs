//! Two-support locomotion. The stance ankle can move the line of
//! action of its reaction across the portion of the sole with ground.
use super::*;

// During upright stance and swing the sole remains level. Each bottom
// voxel contributes a rounded contact, including the toe and heel.
pub(super) fn sole_contact(
    terrain: &impl Terrain,
    l: &Limb,
    p: V,
    yaw: Q,
    r: f64,
    support: bool,
) -> Option<Hit> {
    let mut hit: Option<Hit> = None;
    for cell in &l.pieces[2].cells {
        if cell.center.y.abs() > 0.02 * r {
            continue;
        }
        if let Some(candidate) = overlap(terrain, p + yaw * cell.center, r) {
            // Brushing a riser with the toe does not unload a planted heel.
            // Keep side hits in the penetration solve after integration.
            if support && candidate.n.y <= 0.65 {
                continue;
            }
            if hit.as_ref().is_none_or(|best| candidate.depth > best.depth) {
                hit = Some(candidate);
            }
        }
    }
    hit
}

impl Animal {
    pub(super) fn plan_biped(&mut self, terrain: &impl Terrain, drive: Drive) {
        let rig = &self.rig;
        let s = rig.pitch;
        let yaw = Q::from_rotation_y(drive.heading);
        for f in &mut self.feet {
            f.force = V::ZERO;
            if let Some(sw) = &mut f.swing {
                sw.t += TICK;
                if (sw.t >= 0.65 * sw.duration && f.grounded) || sw.t > 1.32 * sw.duration {
                    f.swing = None;
                    self.double_support = 0.;
                }
            }
        }
        if !self.feet.iter().all(Foot::supporting) {
            return;
        }
        self.double_support += TICK;
        let velocity = flat(self.velocity);
        let target = flat(drive.velocity);
        let speed = target.length().max(velocity.length());
        let duration =
            rig.swing_seconds / (1. + 0.45 * (speed * rig.swing_seconds / rig.stride).min(1.));
        if self.double_support < duration * 0.16 {
            return;
        }
        let dir = target.normalize_or_zero();
        let mut selected = None;
        let mut best = 0.;
        for (i, (l, f)) in rig.limbs.iter().zip(&self.feet).enumerate() {
            let error = flat(self.body.at + yaw * l.rest - f.at);
            let trailing = error.dot(dir);
            let score = if speed > 0.08 {
                trailing + 0.4 * error.length() + speed * duration * 0.15
                    - if self.last_group == Some(i) {
                        0.4 * rig.stride
                    } else {
                        0.
                    }
            } else {
                error.length() - s * 0.80
            };
            if score > best {
                best = score;
                selected = Some(i);
            }
        }
        // If both boots lead a stalled pelvis, the trailing-foot scores
        // can be negative indefinitely. Recover under the projected base
        // using the more advanced foot, leaving the closer one loaded.
        let recovery = selected.is_none() && target.length() > 0.08 && velocity.dot(dir) < 0.08;
        if recovery {
            let ahead =
                |i: usize| (self.feet[i].at - self.body.at - yaw * rig.limbs[i].rest).dot(dir);
            selected = Some(usize::from(ahead(1) > ahead(0)));
        }
        let Some(i) = selected else {
            return;
        };
        let leg = &rig.limbs[i];
        // Project the base to touchdown, then place the foot ahead
        // of it for stance. Catch excess velocity on a pendulum time scale.
        let tau = (rig.clearance / G).sqrt();
        let step = if recovery {
            velocity * (duration + tau) - target * (0.25 * tau)
        } else {
            velocity * duration + target * (0.56 * duration) + (velocity - target) * tau * 0.52
        };
        let mut to = self.body.at + yaw * leg.rest + step.clamp_length_max(rig.stride);
        // During a turn, the velocity lead can put a boot on the far
        // side of its stance partner. Leave room in the landing frame,
        // before probing the floor and the path of the lifted foot.
        let stance = 1 - i;
        let span = yaw * flat(leg.rest - rig.limbs[stance].rest);
        let lateral = span.normalize_or_zero();
        let gap = (to - self.feet[stance].at).dot(lateral);
        // Preserve catch steps (the pelvis may already be outside the
        // stance) and allow a pivot when turning on the spot.
        if target.length_squared() > 0. && (self.body.orientation * V::Y).y > 0.98 {
            to += lateral * (0.70 * span.length() - gap).clamp(0., 0.80 * s);
        }
        let f = &mut self.feet[i];
        let r = s * 0.5;
        let floor = |at| {
            leg.pieces[2]
                .cells
                .iter()
                .filter(|c| c.center.y.abs() < 0.01 * s)
                .filter_map(|c| terrain.floor(at + yaw * c.center, rig.lift, rig.lift * 2.))
                .max_by(f64::total_cmp)
        };
        // On a flight of steps the highest loaded sole cell can be a
        // full toe length ahead of the ankle. Look for a rise of at least
        // two terrain cells so an isolated shallow lip keeps its usual gait.
        let (heel, toe) = leg.pieces[2]
            .cells
            .iter()
            .filter(|c| c.center.y.abs() < 0.01 * s)
            .map(|c| (yaw * c.center).dot(dir))
            .fold((0_f64, 0_f64), |(a, b), x| (a.min(x), b.max(x)));
        let toe = toe.min(rig.stride);
        let base = self.body.at + yaw * leg.rest;
        let uphill = toe > 0.
            && terrain
                .floor(base - dir * toe, rig.lift, rig.lift * 2.)
                .zip(terrain.floor(
                    base + dir * (rig.stride + 2. * toe),
                    rig.lift * 2.5,
                    rig.lift * 2.,
                ))
                .is_some_and(|(a, b)| b > a + 1.5 * terrain.grid().size_m());
        if uphill {
            // Compare tread width to the span of the contact centres.
            // Average over four sole spans so the estimate is less
            // sensitive to the exact position on a step.
            let width = (toe - heel).min(rig.stride);
            let narrow = terrain
                .floor(base, rig.lift * 2., rig.lift * 2.)
                .zip(terrain.floor(base + dir * (4. * width), rig.lift * 3., rig.lift * 2.))
                .is_some_and(|(a, b)| b - a > 3.5 * terrain.grid().size_m());
            // Aim the front of the boot near the projected pressure
            // centre. Search outward in quarter-cell increments for a
            // tread with about half a voxel diagonal of toe clearance.
            // A tie favours the nearer tread. No contact is fabricated.
            to -= dir * toe * if narrow { 1.00 } else { 0.80 };
            let nominal = to;
            let clear = dir * (s * 0.72);
            // When the entire boot cannot fit on one tread, leave room
            // behind the toe for a second row of load-bearing cells.
            let rear = dir * s * if narrow { 1.5 } else { 0.72 };
            for n in 0..=14 {
                let shift = ((n + 1) / 2) as f64 * 0.25 * s * if n % 2 == 1 { -1. } else { 1. };
                let q = nominal + dir * shift;
                if let Some(y) = floor(q) {
                    if floor(q + clear) == Some(y) && floor(q - rear) == Some(y) {
                        to = q;
                        break;
                    }
                }
            }
        }
        let travel = flat(to - f.at);
        let edge = travel.normalize_or_zero() * r;
        if !uphill && floor(to - edge) != floor(to + edge) && floor(to + edge).is_some() {
            to += edge;
        }
        to.y = floor(to).map_or(to.y - rig.lift, |y| y + r);
        let mut peak = to.y.max(f.at.y) + rig.lift * 0.76;
        let samples = (travel.length() / terrain.grid().size_m()).ceil() as usize;
        for k in 1..samples {
            let p = f.at.lerp(to, k as f64 / samples as f64);
            if let Some(y) = floor(p) {
                peak = peak.max(y + r + rig.lift * 0.5);
            }
        }
        to.y -= 0.16 * s;
        self.last_group = Some(i);
        f.swing = Some(Swing {
            from: f.at,
            to,
            t: TICK,
            duration,
            peak,
        });
    }

    pub(super) fn actuate_biped(&mut self, terrain: &impl Terrain, drive: Drive, inertia: Matrix) {
        self.actuate_biped_with_load(terrain, drive, inertia, V::ZERO, V::ZERO);
    }

    // External water loads and airborne limb forces both contribute to
    // the wrench that must be balanced on the supporting sole(s).
    pub(super) fn actuate_biped_with_load(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        inertia: Matrix,
        mut air_force: V,
        mut air_torque: V,
    ) {
        let rig = &self.rig;
        let s = rig.pitch;
        let yaw = Q::from_rotation_y(drive.heading);
        let mut height = 0.;
        let mut count = 0;
        for (l, f) in rig.limbs.iter().zip(&mut self.feet) {
            if f.supporting() {
                count += 1;
                let offset = flat(self.body.point(l.socket) - f.at);
                height += f.at.y - l.rest.y - offset.length_squared() / (2. * l.max_length());
            } else {
                let goal = if let Some(sw) = f.swing {
                    sw.goal()
                } else {
                    self.body.point(l.socket)
                        + yaw * (l.rest - l.socket).normalize() * l.max_length()
                };
                f.force = (((f.at - goal) * 6500. + f.velocity * 125. - V::Y * G) * f.mass)
                    .clamp_length_max(l.force_limit);
                air_force += f.force;
                air_torque += (f.at - self.body.at).cross(f.force);
            }
        }
        if count == 0 {
            return;
        }
        // Reserve extension for a downhill step and for the trailing foot
        // as weight transfers. Recover the full standing height at rest.
        let stride_speed = flat(drive.velocity)
            .length()
            .max(flat(self.velocity).length());
        let reserve = (stride_speed * rig.swing_seconds * 0.24).min(1.20 * s);
        let y =
            G + 350. * (height / count as f64 - reserve - self.body.at.y) - 31. * self.velocity.y;
        let force = (flat(drive.velocity - self.velocity) * 6. + V::Y * y) * self.mass - air_force;
        if force.y <= 0. {
            return;
        }
        let angle = (yaw * self.body.orientation.inverse()).to_scaled_axis();
        let torque = inertia * (angle * 210. - self.spin * 25.) - air_torque;
        let h = (self.body.at.y - height / count as f64 + rig.clearance).max(0.20);
        self.balance_biped(terrain, force, torque, h);
    }

    pub(super) fn balance_biped(
        &mut self,
        terrain: &impl Terrain,
        mut force: V,
        torque: V,
        h: f64,
    ) {
        let rig = &self.rig;
        let s = rig.pitch;
        let foot_yaw = Q::from_rotation_y(self.body.orientation.to_euler(glam::EulerRot::YXZ).0);
        let stance = [self.feet[0].supporting(), self.feet[1].supporting()];
        if !stance.contains(&true) || force.y <= 0. {
            return;
        }
        let grip = self
            .feet
            .iter()
            .filter(|f| f.supporting())
            .map(|f| f.grip)
            .fold(1., f64::min);
        let h = h.max(s);
        // r cross F = torque. Solve its two horizontal components for
        // a desired ground pressure center, then project onto support.
        let desired = flat(self.body.at) + (V::Y.cross(torque) - flat(force) * h) / force.y;
        let a = self.feet[0].at;
        let b = self.feet[1].at;
        let axis = flat(b - a);
        let mix = if !stance[0] {
            1.
        } else if !stance[1] {
            0.
        } else {
            (axis.dot(desired - a) / axis.length_squared().max(1e-8)).clamp(0., 1.)
        };
        let weights = [1. - mix, mix];
        let center = a.lerp(b, mix);
        let local = foot_yaw.inverse() * flat(desired - center);
        let mut shifts = [V::ZERO; 2];
        let mut radii = [0.; 2];
        for (i, l) in rig.limbs.iter().enumerate() {
            if weights[i] == 0. {
                continue;
            }
            // The ankle can overhang a step. Locate actual support
            // beneath the sole before moving the line of action.
            let mut nearest = V::ZERO;
            let mut dist = f64::INFINITY;
            let mut first = None;
            for cell in &l.pieces[2].cells {
                if cell.center.y.abs() > s * 0.01 {
                    continue;
                }
                let mut point = local.clamp(
                    cell.center - V::splat(s * 0.49),
                    cell.center + V::splat(s * 0.49),
                );
                let supported = |offset: V| {
                    let p = self.feet[i].at + foot_yaw * offset;
                    terrain
                        .floor(p, 0., s)
                        .is_some_and(|y| (y + s * 0.5 - p.y).abs() < s * 0.02)
                };
                let center_supported = supported(cell.center);
                if center_supported {
                    let start = *first.get_or_insert(cell.center);
                    radii[i] = cell.center.distance(start).min(s).max(radii[i]);
                }
                if !supported(point) {
                    if !center_supported {
                        continue;
                    }
                    point = cell.center;
                }
                if point.distance_squared(local) < dist {
                    dist = point.distance_squared(local);
                    nearest = point;
                }
            }
            shifts[i] = foot_yaw * nearest;
        }
        let arm = center + shifts[0].lerp(shifts[1], mix) - self.body.at;
        let balanced = (V::Y.cross(torque) - flat(arm) * force.y) / (-arm.y).max(h * 0.5);
        let horiz = flat(force)
            .lerp(balanced, 0.89)
            .clamp_length_max(grip * force.y * 0.90);
        force = V::Y * force.y + horiz;
        let mut ankle = V::ZERO;
        let mut budgets = [0.; 2];
        for (i, f) in self.feet.iter_mut().enumerate() {
            if !stance[i] {
                continue;
            }
            f.force = (force * weights[i]).clamp_length_max(rig.limbs[i].force_limit);
            f.ankle_moment = shifts[i].cross(f.force);
            ankle += (f.at - self.body.at).cross(f.force) + f.ankle_moment;
            budgets[i] = radii[i] * (grip * f.force.y - flat(f.force).length()).max(0.);
        }
        // Horizontal roll and pitch moments arise from the shifted
        // contact. Limit the additional twist by remaining friction.
        let fraction = ((torque.y - ankle.y) / (budgets[0] + budgets[1]).max(1e-10)).clamp(-1., 1.);
        for (f, budget) in self.feet.iter_mut().zip(budgets) {
            f.ankle_moment.y += fraction * budget;
        }
    }
}
/// Feed the actual leg separation and rate into opposing shoulder swing.
/// The damped secondary solver supplies inertia and limits. No gait clock.
pub(crate) fn arm_goal(
    rig: &Rig,
    feet: &[Foot],
    body: Pose,
    chain: &Chain,
    index: usize,
    rest: V,
) -> V {
    if feet.len() != 2 {
        return rest;
    }
    let same = usize::from(rig.limbs[0].socket.z.signum() != chain.socket.z.signum());
    let local = body.orientation.inverse();
    let f = |i: usize| local * (feet[i].at - body.at + feet[i].velocity * 0.08) - rig.limbs[i].rest;
    let lead = ((f(1 - same) - f(same)).x / rig.stride).clamp(-1., 1.);
    // Two hands move apart as the shoulders turn. Estimate reach from
    // the upper arm so longer arms swing through a smaller angle.
    let reach = chain.links[0].1.length() * 2.18;
    let oppose = (0.45 * rig.stride / reach).min(0.56) * lead;
    let bend = if index > 0 { 0.26 * lead.abs() } else { 0. };
    let lean = (local * V::Y).z.abs();
    let brace = -(lean * 1.55).min(0.65) * chain.socket.z.signum();
    Q::from_rotation_x(brace) * Q::from_rotation_z(oppose + bend) * rest
}

#[cfg(test)]
mod stair_tests {
    use super::*;

    struct Stairs {
        tread: i64,
        valley: bool,
    }

    impl Terrain for Stairs {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }

        fn material(&self, c: Cell) -> Material {
            let run = self.tread;
            let floor = if self.valley {
                -((20 * run - c.x.max(-1 - c.x)).max(0) / run)
            } else {
                c.x.max(0) / run
            };
            if c.y < floor {
                Material::Sand
            } else {
                Material::Air
            }
        }
    }

    #[test]
    fn planted_heel_can_hold_weight_while_the_toe_brushes_a_riser() {
        let rig = crate::humanoid::rig(68);
        let leg = &rig.limbs[0];
        let s = rig.pitch;
        let r = s * 0.5;
        let p = V::new(0.51 * s, r - 1e-6, 0.);
        let stair = Stairs {
            tread: 3,
            valley: false,
        };
        let contact = |support| sole_contact(&stair, leg, p, Q::IDENTITY, r, support);
        assert!(contact(false).unwrap().n.x < -0.99);
        assert!(contact(true).unwrap().n.y > 0.99);
    }

    #[test]
    fn stalled_double_support_replants_the_forward_boot_without_sliding() {
        let rig = crate::humanoid::rig(68);
        let s = rig.pitch;
        let ground = Stairs {
            tread: 100,
            valley: false,
        };
        let start = V::new(-1., rig.clearance, 0.);
        let mut a = Animal::new(rig, start).unwrap();
        a.double_support = 0.2;
        for (f, lead) in a.feet.iter_mut().zip([1.8, 1.25]) {
            f.at.x += lead * s;
            f.grounded = true;
        }
        let stance = a.feet[1].at;
        a.plan_biped(
            &ground,
            Drive {
                velocity: V::X * 0.55,
                ..Drive::default()
            },
        );
        let swing = a.feet[0].swing.unwrap();
        assert_eq!(swing.from, a.feet[0].at);
        assert!(swing.to.x < start.x);
        assert!(a.feet[1].supporting());
        assert_eq!(a.feet[1].at, stance);
    }

    #[test]
    fn biped_climbs_continuous_stairs_from_rest_and_a_flat_approach() {
        for seed in [0, 68, 179, u32::MAX] {
            for tread in [3, 4, 6] {
                for valley in [true, false] {
                    let rig = crate::humanoid::rig(seed);
                    let ground = Stairs { tread, valley };
                    // The valley starts with both ankles over a narrow gap.
                    // Only the toes can meet the first raised tread.
                    let start = if valley {
                        V::new(0., rig.clearance + 0.0025 - 19. * rig.pitch, 0.)
                    } else {
                        V::new(-0.75, rig.clearance + 0.002, 0.)
                    };
                    let mut a = Animal::new(rig, start).unwrap();
                    let drive = Drive {
                        velocity: V::X * 0.55,
                        ..Drive::default()
                    };
                    let mut low = 1_f64;
                    for _ in 0..1600 {
                        a.step(&ground, drive);
                        low = low.min((a.body().orientation * V::Y).y);
                    }
                    let change = a.body().at - start;
                    assert!(change.x > 2. && change.y > 0.14 && low > 0.9,
                        "seed {seed} tread {tread} valley {valley} displacement {change} upright {low}");
                }
            }
        }
    }
}
