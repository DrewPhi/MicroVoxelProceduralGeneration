//! A single closed gas pocket above the tank's local horizontal water
//! surface. Gas inventory is its equivalent volume at sea-level pressure.
//! The hold already displaces its entire geometric volume, so pressure
//! modifies exchange only. No second air buoyancy force is added.
use super::*;
use physics::{liquid::Compartment, Hold};

const ATM: f64 = 101_325. / (RHO as f64 * physics::GRAVITY as f64);

#[derive(Default)]
pub(super) struct Air {
    pub(super) reference: f64,
    // One exterior sample per port per tick, reused in pressure solves.
    faces: Vec<(f64, f64)>,
}

fn free(hold: &Hold) -> f64 {
    hold.native_cells().len() as f64 * f64::from(E).powi(3) - hold.fluid.water()
}

impl Air {
    pub(super) fn ambient(hold: &Hold) -> Self {
        Self {
            reference: free(hold),
            faces: Vec::with_capacity(hold.ports().len()),
        }
    }

    fn pressure(&self, hold: &Hold) -> f64 {
        let space = free(hold);
        if space == 0. && self.reference == 0. {
            return 0.;
        }
        ATM * (self.reference / space.max(1e-12) - 1.)
    }

    // Patching a submerged port displaces the water in that cell.
    // Expel it before closing the tank, otherwise a near-full tank
    // could be refitted with gas mass but no remaining gas volume.
    pub(super) fn patch_displacement(hold: &Hold) -> f64 {
        let height = waterline(hold) / f64::from(E);
        hold.ports()
            .iter()
            .map(|p| {
                (height + hold.rise(p.as_dvec3() * f64::from(E)) / f64::from(E) - f64::from(p.y)
                    + 0.5)
                    .clamp(0., 1.)
                    * f64::from(E).powi(3)
            })
            .sum()
    }

    // A dry opening vents directly. An underwater opening can bubble
    // air out if internal gas pressure exceeds the water head there.
    // Conversely, an exposed hole below the internal waterline can
    // admit air if a partial vacuum overcomes the column above it.
    fn equilibrate(&mut self, hold: &Hold) {
        let level = waterline(hold);
        let mut low = -ATM;
        let mut high = f64::INFINITY;
        for &(y, outside) in &self.faces {
            if level <= y {
                high = high.min(outside);
            }
            if outside == 0. {
                low = low.max(-(level - y).max(0.));
            }
        }
        let head = self.pressure(hold);
        let limited = head.clamp(low, high);
        if limited != head {
            self.reference = free(hold) * (1. + limited / ATM);
        }
    }

    fn flux(&self, hold: &Hold, dt: f64) -> f64 {
        let level = waterline(hold);
        let pressure = self.pressure(hold);
        self.faces
            .iter()
            .map(|&(y, outside)| {
                let head = outside - (level - y).max(0.) - pressure;
                if (head < 0. && level <= y) || (head > 0. && outside == 0.) {
                    return 0.;
                }
                // Evaluate every face against the same waterline with
                // the shared orifice law. Clamp only the aggregate change.
                let mut meter = Compartment::new(f64::MAX, 0.).unwrap();
                meter
                    .opening(f64::from(E).powi(2), head.abs(), dt)
                    .copysign(head)
            })
            .sum()
    }

    pub(super) fn exchange(
        &mut self,
        hold: &mut Hold,
        dt: f64,
        mut sample: impl FnMut(DVec3) -> f64,
    ) {
        self.faces.clear();
        self.faces.extend(hold.ports().iter().map(|p| {
            let q = p.as_dvec3() * f64::from(E);
            (q.y - hold.rise(q), sample(q).max(0.))
        }));
        self.equilibrate(hold);
        let initial = hold.fluid;
        let flow = self.flux(hold, dt);
        let mut upper = hold.fluid.exchange(flow);
        if upper == 0. {
            return;
        }
        // A short, wide tank can equalize within a single tick. Never
        // integrate through equilibrium and bounce to the opposite end.
        if self.flux(hold, dt) * upper < 0. {
            let mut lower = 0.;
            for _ in 0..24 {
                let mid = 0.5 * (lower + upper);
                hold.fluid = initial;
                hold.fluid.exchange(mid);
                if self.flux(hold, dt) * upper > 0. {
                    lower = mid;
                } else {
                    upper = mid;
                }
            }
            hold.fluid = initial;
            hold.fluid.exchange(lower);
        }
        self.equilibrate(hold);
    }
}

fn waterline(hold: &Hold) -> f64 {
    if hold.fluid.water() == 0. {
        f64::NEG_INFINITY
    } else {
        hold.waterline()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mining::Mining, ocean::Ocean};
    use glam::Vec2;

    // One bottom puncture, and optionally a second opening through the
    // deck aft of the supported seat. Ocean height is relative to keel.
    const BOX: &str = "wood -5 0 -6 5 0 6
wood -5 5 -6 5 5 6
wood -5 1 -6 -5 4 6
wood 5 1 -6 5 4 6
wood -4 1 -6 4 4 -6
wood -4 1 6 4 4 6
port 0 0 0 0 0 0
";

    fn tank(vent: bool) -> (Boat, Mining) {
        let mut source = BOX.to_owned();
        if vent {
            source.push_str("port 0 5 4 0 5 4\n");
        }
        breached(&source)
    }

    fn breached(source: &str) -> (Boat, Mining) {
        let shell = boat_shell::Shell::parse(source).unwrap();
        let (mut boat, pieces) = Boat::configured_shell(false, true, Some(shell));
        let mut models = Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        boat.refit(
            Layout {
                breach: true,
                cargo: 0,
            },
            &mut models,
        );
        (boat, models)
    }

    fn flood(boat: &mut Boat, depth: f64, n: usize) {
        let hold = boat.hull.holds.first_mut().unwrap();
        let air = boat.hull.air[0].as_mut().unwrap();
        for _ in 0..n {
            air.exchange(hold, f64::from(DT), |p| depth - p.y);
        }
        boat.update_payload(boat.hull.com);
    }

    #[test]
    fn compressed_air_reaches_hydrostatic_balance_and_replays() {
        let (mut boat, mut models) = tank(false);
        let gas = boat.hull.air[0].as_ref().unwrap().reference;
        for depth in [0.2, 1., 5., 0.5] {
            flood(&mut boat, depth, 480);
            let hold = boat.hull.holds.first().unwrap();
            let air = boat.hull.air[0].as_ref().unwrap();
            let pressure = air.pressure(hold);
            assert_eq!(air.reference, gas);
            assert!((pressure + waterline(hold) - depth).abs() < 1e-6);
            let absolute_kpa = 101.325 * (1. + pressure / ATM);
            eprintln!(
                "Keel {depth} m, absolute air pressure {absolute_kpa:.3} kPa, filled {:.3}%",
                boat.flood * 100.
            );
            assert!(absolute_kpa > 101.325 && absolute_kpa < 151.);
        }
        // Patching a wet hole retains the trapped gas. Checkpoint must
        // preserve the mass as well as the gas's compressed volume.
        let water = boat.carried_water();
        boat.refit(Layout::default(), &mut models);
        assert_eq!(boat.hull.air[0].as_ref().unwrap().reference, gas);
        assert_eq!(boat.refit_overflow, f64::from(E).powi(3));
        assert_eq!(water, boat.carried_water() + boat.refit_overflow);
        let mut ocean = Ocean::default();
        ocean.advance(START, 7, 1. / 30., |_| Vec2::ZERO);
        boat.initialized = true;
        let saved = boat.encode(&ocean).unwrap();
        assert!(saved.starts_with(b"FVHULL08"));
        let recheck = |mut payload: Vec<u8>| {
            payload.extend(crate::spillway::checkpoint::fingerprint(&payload).to_le_bytes());
            payload
        };
        let old = recheck(saved[16..saved.len() - 8].to_vec());
        let legacy = Boat::decode(&old).unwrap().0;
        assert_eq!(
            legacy.hull.air[0]
                .as_ref()
                .unwrap()
                .pressure(legacy.hull.holds.first().unwrap()),
            0.
        );
        let mut bad = saved[..saved.len() - 8].to_vec();
        bad[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(Boat::decode(&recheck(bad)).is_err());
        let (mut other, mut alt, sea) = Boat::decode(&saved).unwrap();
        assert_eq!(other.encode(&sea).unwrap(), saved);
        for (vessel, m) in [(&mut boat, &mut models), (&mut other, &mut alt)] {
            vessel.refit(
                Layout {
                    breach: true,
                    cargo: 0,
                },
                m,
            );
            flood(vessel, 2., 120);
        }
        assert_eq!(boat.carried_water(), other.carried_water());
    }

    #[test]
    fn loading_next_room_keeps_patched_tank_compressed_across_reload() {
        let source = format!("{BOX}wood -4 1 2 4 4 2\ncargo 1 1 4 1 1 4\n");
        let (mut boat, mut models) = breached(&source);
        assert_eq!(boat.hull.holds.len(), 2);
        flood(&mut boat, 2., 120);
        boat.refit(Layout::default(), &mut models);
        let pressure = |boat: &Boat| {
            boat.hull.air[0]
                .as_ref()
                .unwrap()
                .pressure(&boat.hull.holds[0])
        };
        let head = pressure(&boat);
        assert!(head > 0.);
        for cargo in [1, -1, 0] {
            boat.refit(
                Layout {
                    cargo,
                    breach: false,
                },
                &mut models,
            );
            assert_eq!(pressure(&boat), head);
            let tank = &boat.hull.holds[1];
            assert_eq!(boat.hull.air[1].as_ref().unwrap().pressure(tank), 0.);
        }
        let mut ocean = Ocean::default();
        ocean.advance(START, 7, 1. / 30., |_| Vec2::ZERO);
        boat.initialized = true;
        let saved = boat.encode(&ocean).unwrap();
        assert_eq!(pressure(&Boat::decode(&saved).unwrap().0), head);
    }

    #[test]
    fn exposed_vent_reopens_and_releases_compressed_air() {
        let (mut boat, _) = tank(true);
        // Submerge both holes briefly enough that the upper opening
        // remains above the interior waterline.
        flood(&mut boat, 1., 20);
        let hold = boat.hull.holds.first().unwrap();
        assert!(boat.hull.air[0].as_ref().unwrap().pressure(hold) > 0.);
        assert!(waterline(hold) < 5. * f64::from(E));
        let old = boat.hull.air[0].as_ref().unwrap().reference;
        flood(&mut boat, 0.20, 1);
        assert!(boat.hull.air[0].as_ref().unwrap().reference < old);
        flood(&mut boat, 0.20, 4800);
        let hold = boat.hull.holds.first().unwrap();
        assert!(boat.hull.air[0].as_ref().unwrap().pressure(hold).abs() < 1e-8);
        assert!((waterline(hold) - 0.2).abs() < 1e-4);
        assert!(boat.flood > 0.6);
    }
}
