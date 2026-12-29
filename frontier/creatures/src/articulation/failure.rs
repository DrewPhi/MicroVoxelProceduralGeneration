//! Optional, per-joint failure from the solved constraint reactions.
//! Force acts at the joint pivot. Torque is the free couple at that pivot,
//! so the lever arm from the pivot to a segment's centre is not counted twice.
use super::{Scene, TICK, V};

/// Structural thresholds are independent of actuator strength. A limp
/// motor can still transmit a force through its joint or an angular stop.
/// Omit either threshold to disable that failure mode. With both omitted
/// the sensor reports loads without ever releasing the joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakLimits {
    pub force_n: Option<f64>,
    pub torque_nm: Option<f64>,
    /// Number of consecutive fixed creature ticks above either threshold.
    pub overload_ticks: u32,
}
impl Default for BreakLimits {
    fn default() -> Self {
        Self {
            force_n: None,
            torque_nm: None,
            overload_ticks: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureMode {
    Force,
    Torque,
    Both,
}

/// Mean magnitudes of the transmitted force and torque over the last
/// fixed tick, and maxima of these means since sensor configuration.
/// After an overload failure the triggering sample remains available.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct JointStress {
    pub force_n: f64,
    pub torque_nm: f64,
    pub peak_force_n: f64,
    pub peak_torque_nm: f64,
    pub overload_ticks: u32,
    /// Thresholds exceeded on the tick that released this link.
    /// Manual severing leaves this unset.
    pub failure: Option<FailureMode>,
}

pub(super) struct Sensor {
    child: usize,
    limits: BreakLimits,
    stress: JointStress,
    pin: usize,
    motor: usize,
    stop: Option<usize>,
    linear_impulse: f64,
    angular_impulse: f64,
}
impl Sensor {
    // The contact solver rebuilds rows each substep. A hand may also
    // have reach, grasp and grip-friction rows with the same body IDs.
    // Capture only this joint's own rows at construction.
    pub(super) fn bind(&mut self, pin: usize, motor: usize, stop: Option<usize>) {
        self.pin = pin;
        self.motor = motor;
        self.stop = stop;
    }

    fn finish(&mut self) -> bool {
        let s = &mut self.stress;
        s.force_n = std::mem::take(&mut self.linear_impulse) / TICK;
        s.torque_nm = std::mem::take(&mut self.angular_impulse) / TICK;
        s.peak_force_n = s.peak_force_n.max(s.force_n);
        s.peak_torque_nm = s.peak_torque_nm.max(s.torque_nm);
        let force = self.limits.force_n.is_some_and(|limit| s.force_n > limit);
        let torque = self
            .limits
            .torque_nm
            .is_some_and(|limit| s.torque_nm > limit);
        let cause = match (force, torque) {
            (false, false) => {
                s.overload_ticks = 0;
                return false;
            }
            (true, false) => FailureMode::Force,
            (false, true) => FailureMode::Torque,
            (true, true) => FailureMode::Both,
        };
        s.overload_ticks += 1;
        if s.overload_ticks < self.limits.overload_ticks {
            return false;
        }
        s.failure = Some(cause);
        true
    }
}

impl Scene {
    /// Monitor the joint connecting this child body to its parent. Body
    /// indices come from Handle::part. Existing joints have no sensor by
    /// default. Reconfiguration resets the history of an attached joint.
    /// A failure releases the joint at the end of the overloaded tick,
    /// with both bodies retaining their solved velocities and handles.
    pub fn set_break_limits(
        &mut self,
        child: usize,
        limits: BreakLimits,
    ) -> Result<(), &'static str> {
        if limits.overload_ticks == 0
            || [limits.force_n, limits.torque_nm]
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite() || v <= 0.)
        {
            return Err("expected positive finite joint thresholds and a nonzero tick count");
        }
        let j = self
            .joints
            .get_mut(child)
            .and_then(Option::as_mut)
            .ok_or("no joint")?;
        if !j.attached {
            return Err("joint already separated");
        }
        let sensor = Sensor {
            child,
            limits,
            stress: JointStress::default(),
            pin: 0,
            motor: 0,
            stop: None,
            linear_impulse: 0.,
            angular_impulse: 0.,
        };
        if let Some(index) = j.sensor {
            self.sensors[index] = sensor;
        } else {
            j.sensor = Some(self.sensors.len());
            self.sensors.push(sensor);
        }
        Ok(())
    }

    /// None for roots, unknown indices and joints without a sensor.
    pub fn joint_stress(&self, child: usize) -> Option<JointStress> {
        let index = self.joints.get(child)?.as_ref()?.sensor?;
        Some(self.sensors[index].stress)
    }

    pub(super) fn sample_joint_reactions(&mut self) {
        // Each lambda is the *net* impulse after all iterations. Sum
        // magnitudes across substeps, then divide by TICK once. A fast
        // unrelated body increasing the substep count must not multiply a
        // single impact's inferred load. Stops and motors act together.
        for sensor in &mut self.sensors {
            if !self.joints[sensor.child].as_ref().unwrap().attached {
                continue;
            }
            let pin = &self.pins[sensor.pin];
            let motor = &self.motors[sensor.motor];
            debug_assert_eq!(pin.pair[0], sensor.child);
            debug_assert_eq!(motor.pair, pin.pair);
            let stop = sensor.stop.map_or(V::ZERO, |k| {
                let s = &self.stops[k];
                debug_assert_eq!(s.pair, pin.pair);
                s.axis * s.lambda
            });
            sensor.linear_impulse += pin.lambda.length();
            sensor.angular_impulse += (motor.lambda + stop).length();
        }
    }

    pub(super) fn finish_joint_reactions(&mut self) {
        // Release all overloaded rows only after every substep has been
        // solved. Newly separated neighbours collide from the next tick.
        for k in 0..self.sensors.len() {
            let child = self.sensors[k].child;
            if self.attached(child) && self.sensors[k].finish() {
                self.sever(child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, Cell, Material, Part, Pose, Terrain, VoxelGrid, Q};

    struct Air;
    impl Terrain for Air {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, _: Cell) -> Material {
            Material::Air
        }
    }
    // Two 1 kg links a safe distance apart, with centres along the x axis.
    // An axial impulse decouples translation from angular motion.
    fn pair() -> (Scene, usize, usize) {
        let mut s = Scene::default();
        let pitch = 1. / 16.;
        let parts = [0, 1].map(|_| Part {
            name: "link".to_owned(),
            density: 4096.,
            cells: vec![Block {
                center: V::ZERO,
                rgb: 0,
            }],
        });
        let poses = [0., 2.].map(|x| Pose {
            at: V::X * x * pitch,
            orientation: Q::IDENTITY,
        });
        let h = s.insert_chain(pitch, &parts, &poses).unwrap();
        (s, h.part(0), h.part(1))
    }

    #[test]
    fn optional_instrumentation_and_validated_reconfiguration() {
        let (mut s, root, tip) = pair();
        assert_eq!(s.joint_stress(tip), None);
        s.apply_load(tip, 240. * V::X, V::ZERO);
        s.step(&Air);
        assert!(s.attached(tip));
        s.set_break_limits(tip, BreakLimits::default()).unwrap();
        s.apply_load(tip, 240. * V::X, V::ZERO);
        s.step(&Air);
        let load = s.joint_stress(tip).unwrap();
        assert!((load.force_n - 120.).abs() < 1e-8);
        assert_eq!(load.failure, None);
        for bad in [0., -1., f64::INFINITY, f64::NAN] {
            assert!(s
                .set_break_limits(
                    tip,
                    BreakLimits {
                        force_n: Some(bad),
                        ..Default::default()
                    }
                )
                .is_err());
        }
        assert!(s
            .set_break_limits(
                tip,
                BreakLimits {
                    overload_ticks: 0,
                    ..Default::default()
                }
            )
            .is_err());
        for bad in [0, root, usize::MAX] {
            assert!(s.set_break_limits(bad, BreakLimits::default()).is_err());
        }
        assert_eq!(s.joint_stress(tip), Some(load));
        s.set_break_limits(tip, BreakLimits::default()).unwrap();
        assert_eq!(s.joint_stress(tip), Some(JointStress::default()));
        assert!(s.sever(tip));
        s.step(&Air);
        assert_eq!(s.joint_stress(tip).unwrap().failure, None);
    }

    #[test]
    fn axial_overload_is_independent_of_solver_substeps_and_never_adds_an_impulse() {
        for speed in [0., 14.] {
            let (mut s, root, tip) = pair();
            s.set_break_limits(
                tip,
                BreakLimits {
                    force_n: Some(100.),
                    ..Default::default()
                },
            )
            .unwrap();
            for (link, v) in [(root, speed), (tip, speed + 1.)] {
                s.push(link, s.pose(link).at, V::X * v);
            }
            s.step(&Air);
            assert_eq!(s.stats.steps > 1, speed > 0.);
            let stress = s.joint_stress(tip).unwrap();
            assert!((stress.force_n - 0.5 / TICK).abs() < 1e-8);
            assert_eq!(stress.failure, Some(FailureMode::Force));
            assert!(!s.attached(tip));
            for link in [root, tip] {
                assert!((s.velocity(link).x - speed - 0.5).abs() < 1e-8);
            }
            assert!(s.set_break_limits(tip, BreakLimits::default()).is_err());
            s.push(tip, s.pose(tip).at, V::X);
            s.step(&Air);
            assert!((s.velocity(tip).x - s.velocity(root).x - 1.).abs() < 1e-8);
            assert_eq!(s.joint_stress(tip), Some(stress));
        }
    }

    #[test]
    fn sustained_overload_resets_after_unloading() {
        let (mut s, _, tip) = pair();
        s.set_break_limits(
            tip,
            BreakLimits {
                force_n: Some(90.),
                overload_ticks: 2,
                ..Default::default()
            },
        )
        .unwrap();
        for (force, count) in [(240., 1), (0., 0), (220., 1), (220., 2)] {
            s.apply_load(tip, V::X * force, V::ZERO);
            s.step(&Air);
            let stress = s.joint_stress(tip).unwrap();
            assert_eq!(stress.overload_ticks, count);
            assert!((stress.peak_force_n - 120.).abs() < 1e-8);
            assert_eq!(s.attached(tip), count < 2);
        }
    }

    #[test]
    fn torque_failure_uses_transmitted_motor_and_stop_impulses() {
        let limits = BreakLimits {
            torque_nm: Some(0.02),
            ..Default::default()
        };
        let (mut s, _, tip) = pair();
        s.set_break_limits(tip, limits).unwrap();
        s.drive(tip, Q::from_rotation_x(0.5), 0.8);
        s.strength(tip, 0.);
        s.step(&Air);
        assert_eq!(s.joint_stress(tip).unwrap().torque_nm, 0.);
        s.strength(tip, 1.);
        s.step(&Air);
        let stress = s.joint_stress(tip).unwrap();
        assert_eq!(stress.failure, Some(FailureMode::Torque));
        assert!(stress.torque_nm <= 0.8 + 1e-10 && stress.torque_nm > 0.02);

        // A mechanically locked joint still transmits torque with its
        // actuator off. The stop responds on the next solver tick.
        let (mut s, _, tip) = pair();
        s.set_break_limits(tip, limits).unwrap();
        s.set_limit(tip, super::super::Limit::Socket(0.)).unwrap();
        s.strength(tip, 0.);
        s.apply_load(tip, V::ZERO, 0.2 * V::X);
        s.step(&Air);
        assert!(s.attached(tip));
        s.step(&Air);
        assert_eq!(
            s.joint_stress(tip).unwrap().failure,
            Some(FailureMode::Torque)
        );
    }
}
