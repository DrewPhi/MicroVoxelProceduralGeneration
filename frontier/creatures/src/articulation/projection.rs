//! Split the physical constraint impulses from geometric correction.
//! Reuse the same effective masses and temporary solver storage only
//! after all physical reactions have been read.
use super::*;

impl Scene {
    pub(super) fn advance_and_project(&mut self, dt: f64) {
        if self.stops.is_empty()
            && self.pins.is_empty()
            && self.collisions.iter().all(|c| c.bias == 0.)
        {
            for body in self.bodies.iter_mut().skip(1) {
                body.integrate(dt);
            }
            return;
        }
        let b = &mut self.bodies;
        self.motion.clear();
        for a in b.iter_mut().skip(1) {
            self.motion.push((a.node.velocity, a.node.spin, V::ZERO));
            a.node.velocity = V::ZERO;
            a.node.spin = V::ZERO;
        }
        // A finite grip has no correction budget once it is overloaded.
        // Exclude reach motors, which occupy the first targets.len() rows.
        let pins = &mut self.pins[self.targets.len()..];
        for p in pins.iter_mut() {
            p.ceiling = (p.ceiling - p.lambda.length()).max(0.);
            p.velocity = p.correction;
            p.lambda = V::ZERO;
        }
        for c in &mut self.collisions {
            c.hold = c.lambda.dot(c.c.n).max(0.) * c.c.mu;
            c.lambda = V::ZERO;
        }
        for s in &mut self.stops {
            s.lambda = 0.;
        }
        for pass in 0..10 {
            for s in &mut self.stops {
                let [i, j] = s.pair;
                let w = (b[i].node.spin - b[j].node.spin).dot(s.axis);
                let next = (s.lambda + (s.speed - w) * s.inertia).max(0.);
                apply(b, s.pair, V::ZERO, V::ZERO, s.axis * (next - s.lambda));
                s.lambda = next;
            }
            if pass % 2 == 0 {
                for p in pins.iter_mut() {
                    p.solve(b);
                }
            } else {
                for p in pins.iter_mut().rev() {
                    p.solve(b);
                }
            }
            for c in &mut self.collisions {
                let n = c.c.n;
                let v = relative(b, c.pair, c.c.point);
                let normal = (c.lambda.dot(n) + (c.bias - v.dot(n)) * c.normal_mass).max(0.);
                // A loaded sole should not skate under joint correction.
                let tangent = (c.lambda - v * c.tangent_mass)
                    .reject_from_normalized(n)
                    .clamp_length_max(c.hold + normal * c.c.mu);
                let next = n * normal + tangent;
                apply(b, c.pair, c.c.point, next - c.lambda, V::ZERO);
                c.lambda = next;
            }
        }
        // Shifting the centres of a free pair by ±dt J/m changes its
        // orbital angular momentum by dt J × (v_i - v_j). Return the
        // opposite angular impulse to the pair, weighted by inertia.
        // A common boost therefore has no effect on the correction.
        for ([i, j], impulse) in pins
            .iter()
            .map(|p| (p.pair, p.lambda))
            .chain(self.collisions.iter().map(|c| (c.pair, c.lambda)))
        {
            if j == 0 || i == 0 {
                continue;
            }
            let moment = (self.motion[i - 1].0 - self.motion[j - 1].0).cross(impulse) * dt;
            if moment.length_squared() < 1e-32 {
                continue;
            }
            let r1 = moment.dot(b[i].node.inverse_inertia * moment);
            let r2 = moment.dot(b[j].node.inverse_inertia * moment);
            let left = moment * (r2 / (r1 + r2));
            self.motion[i - 1].2 += left;
            self.motion[j - 1].2 += moment - left;
        }
        for (a, &(v, w, reaction)) in b.iter_mut().skip(1).zip(&self.motion) {
            let shift = a.node.velocity * dt;
            let turn = a.node.spin * dt;
            a.node.velocity = v;
            a.node.spin = w;
            a.node.center += shift;
            a.projected_step(dt, turn, reaction);
        }
    }
}

#[test]
fn overlapping_parts_separate_without_launch_or_false_failure() {
    struct Empty;
    impl Terrain for Empty {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, _: Cell) -> Material {
            Material::Air
        }
    }
    let pitch = 0.0625_f64;
    let part = Part {
        name: "test".into(),
        density: pitch.powi(-3),
        cells: vec![Block {
            center: V::ZERO,
            rgb: 0,
        }],
    };
    let at = |x| Pose {
        at: V::X * (pitch * x),
        orientation: Q::IDENTITY,
    };
    for with_neighbor in [false, true] {
        let mut scene = Scene::default();
        let h = if with_neighbor {
            scene
                .insert_chain(
                    pitch,
                    &[part.clone(), part.clone(), part.clone()],
                    &[at(0.), at(0.5), at(1.75)],
                )
                .unwrap()
        } else {
            scene
                .insert_chain(pitch, &[part.clone(), part.clone()], &[at(0.), at(0.5)])
                .unwrap()
        };
        if with_neighbor {
            scene
                .set_break_limits(
                    h.part(2),
                    BreakLimits {
                        force_n: Some(0.05),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        assert!(scene.sever(h.part(1)));
        for _ in 0..40 {
            scene.step(&Empty);
            for i in h.indices() {
                assert!((scene.velocity(i) - scene.velocity(h.part(0))).length() < 1e-9);
                assert!(scene.spin(i).length() < 1e-9);
                assert_eq!(scene.load(i), V::ZERO);
            }
        }
        if with_neighbor {
            assert!(scene.attached(h.part(2)));
        }
        let d = scene.pose(h.part(1)).at.x - scene.pose(h.part(0)).at.x;
        assert!(d >= 0.98 * pitch && d <= pitch, "separation {d}");
    }
}
