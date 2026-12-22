//! Session diagnostics for impulses expressed in N s. Pressure-only contacts
//! (wind, footsteps) have no specified impulse and do not enter this budget.
//! Count the instantaneous kick to the coupled skin, before advection,
//! friction, speed limiting or retirement of the wake on later ticks.
use super::*;

#[derive(Default, Clone, Copy)]
pub(super) struct Projection {
    pub deposited: DVec3,
    pub radial: DVec3,
    pub radial_abs: f64,
    pub changed: bool,
}

#[derive(Default, Clone, Copy)]
struct Sum {
    n: u64,
    net: DVec3,
    magnitude: f64,
}

impl Sum {
    fn add(&mut self, v: DVec3) {
        self.n += 1;
        self.net += v;
        self.magnitude += v.length();
    }
    fn merge(&mut self, rhs: Self) {
        self.n += rhs.n;
        self.net += rhs.net;
        self.magnitude += rhs.magnitude;
    }
    fn json(self) -> String {
        format!(
            r#"{{"events":{},"net_ns":{:?},"sum_magnitudes_ns":{}}}"#,
            self.n,
            self.net.to_array(),
            self.magnitude
        )
    }
}

#[derive(Clone, Copy)]
pub(super) enum Rejection {
    Tiny,
    Terrain,
    QueueFull,
    RegionsFull,
    OutsideSurvey,
    NoTransfer,
    Reset,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Totals {
    requested: Sum,
    rejected: Sum,
    deposited: Sum,
    residual: Sum,
    radial: DVec3,
    radial_abs: f64,
    vertical_abs: f64,
    reasons: [u64; 7],
    pub worker_failures: u64,
}

impl Totals {
    pub(super) fn request(&mut self, v: Vec3) {
        if v != Vec3::ZERO {
            self.requested.add(v.as_dvec3());
        }
    }
    pub(super) fn reject(&mut self, v: Vec3, why: Rejection) {
        if v != Vec3::ZERO {
            self.rejected.add(v.as_dvec3());
            self.reasons[why as usize] += 1;
        }
    }
    pub(super) fn apply(&mut self, patch: &mut Patch, input: Impulse) {
        if input.momentum == Vec3::ZERO {
            patch.kick(input);
            return;
        }
        let p = patch.push(input);
        if !p.changed {
            self.reject(input.momentum, Rejection::NoTransfer);
            return;
        }
        self.deposited.add(p.deposited);
        self.radial += p.radial;
        self.radial_abs += p.radial_abs;
        // The shallow solver has no y velocity. Preserve the entire signed
        // y impulse as a residual even if symmetric outflow cancels exactly.
        self.residual.add(input.momentum.as_dvec3() - p.deposited);
        self.vertical_abs += f64::from(input.momentum.y).abs();
    }
    pub(super) fn merge(&mut self, rhs: Self) {
        self.requested.merge(rhs.requested);
        self.rejected.merge(rhs.rejected);
        self.deposited.merge(rhs.deposited);
        self.residual.merge(rhs.residual);
        self.radial += rhs.radial;
        self.radial_abs += rhs.radial_abs;
        self.vertical_abs += rhs.vertical_abs;
        self.worker_failures += rhs.worker_failures;
        for (n, r) in self.reasons.iter_mut().zip(rhs.reasons) {
            *n += r;
        }
    }
}

impl Surface {
    pub(super) fn reset_survey(&mut self) {
        let mut totals = self.totals;
        for s in std::iter::once(&*self).chain(&self.satellites) {
            for e in &s.impulses {
                totals.reject(e.momentum, Rejection::Reset);
            }
        }
        for s in &self.satellites {
            totals.merge(s.totals);
        }
        *self = Self {
            totals,
            ..Self::default()
        };
    }

    // Queues remain retryable on a worker failure. Report stalled as a
    // subset of queued, never count them as both queued and rejected.
    fn budget(&self) -> (Totals, Sum, Sum) {
        let mut totals = self.totals;
        let mut queued = Sum::default();
        let mut stalled = Sum::default();
        for s in &self.satellites {
            totals.merge(s.totals);
        }
        for s in std::iter::once(self).chain(&self.satellites) {
            for e in s.impulses.iter().filter(|e| e.momentum != Vec3::ZERO) {
                queued.add(e.momentum.as_dvec3());
                if s.pending.is_none() {
                    stalled.add(e.momentum.as_dvec3());
                }
            }
        }
        (totals, queued, stalled)
    }

    pub(crate) fn impulse_totals_json(&self) -> String {
        let (t, queued, stalled) = self.budget();
        let gap = t.requested.net - t.deposited.net - t.residual.net - t.rejected.net - queued.net;
        format!(
            concat!(
                r#"{{"requested":{},"deposited":{},"residual":{},"rejected":{},"queued":{},"stalled":{},"#,
                r#""radial_net_ns":{:?},"radial_face_abs_ns":{},"vertical_residual_abs_ns":{},"balance_error_ns":{:?},"#,
                r#""worker_failures":{},"rejections":{{"tiny":{},"terrain":{},"queue_full":{},"regions_full":{},"outside_survey":{},"no_transfer":{},"reset":{}}}}}"#
            ),
            t.requested.json(),
            t.deposited.json(),
            t.residual.json(),
            t.rejected.json(),
            queued.json(),
            stalled.json(),
            t.radial.to_array(),
            t.radial_abs,
            t.vertical_abs,
            gap.to_array(),
            t.worker_failures,
            t.reasons[0],
            t.reasons[1],
            t.reasons[2],
            t.reasons[3],
            t.reasons[4],
            t.reasons[5],
            t.reasons[6]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    #[test]
    fn wake_impulse_budget_survives_worker_loss_and_clipped_survey() {
        let terrain = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(terrain);
        let (tx, rx) = mpsc::sync_channel(1);
        let mut sea = Surface {
            pending: Some(rx),
            ..Surface::default()
        };
        let point = DVec3::new(0.01, 0., 3.);
        // One overflow. The remaining horizontal requests miss the survey
        // by stage. Only the vertical request reaches the bank.
        for _ in 0..MAX_IMPULSES {
            sea.push(&world, point, 2., Vec3::X, 0.22);
        }
        sea.push(&world, point, 0., -Vec3::Y, 0.22);
        drop(tx);
        sea.observe(&world);
        let (t, q, stalled) = sea.budget();
        assert_eq!(t.worker_failures, 1);
        assert_eq!(t.rejected.n, 1);
        assert_eq!(q.n, MAX_IMPULSES as u64);
        assert_eq!(stalled.n, q.n);

        let (tx, rx) = mpsc::sync_channel(1);
        sea.pending = Some(rx);
        assert!(tx
            .send((world.clone(), super::super::tests::flat()))
            .is_ok());
        sea.observe(&world);
        let (t, q, stalled) = sea.budget();
        assert_eq!((q.n, stalled.n), (0, 0));
        assert_eq!(t.rejected.n, MAX_IMPULSES as u64);
        assert_eq!(t.requested.n, t.rejected.n + 1);
        assert_eq!(t.deposited.n, 1);
        assert_eq!(t.residual.net.y, -1.);
        assert!(t.deposited.net.x > 0.1);
        assert!((t.radial - t.deposited.net).length() < 1e-6);
        assert!(
            (t.requested.net - t.rejected.net - t.deposited.net - t.residual.net).length() < 1e-8
        );
    }
}
