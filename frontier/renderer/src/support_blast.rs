//! Pressure on solids which lose support in this cut. Only exposed faces
//! adjacent to actual removals are eligible. The worker changes its private
//! bodies and returns a receipt. A rejected worker never spends the budget.
use super::*;
use std::sync::Mutex;

#[derive(Clone, Copy, Default)]
pub(crate) struct Transfer {
    pub(crate) work_j: f64,
    pub(crate) momentum: DVec3,
    pub(crate) bodies: usize,
}

#[derive(Clone, Default)]
pub(crate) struct Receipt(Arc<Mutex<Transfer>>);

impl Receipt {
    pub(crate) fn read(&self) -> Transfer {
        *self.0.lock().unwrap()
    }

    pub(super) fn record(&self, event: Transfer) {
        let mut sum = self.0.lock().unwrap();
        sum.bodies += event.bodies;
        sum.work_j += event.work_j;
        sum.momentum += event.momentum;
    }
}

pub(crate) struct Load {
    pub(crate) center: Cell,
    pub(crate) squared: i64,
    pub(crate) reserve_j: f64,
    pub(crate) receipt: Receipt,
}

impl Load {
    pub(super) fn apply(
        &self,
        world: &World,
        cells: &[Cell],
        bodies: &mut [FallingBody],
    ) -> Transfer {
        let mut event = Transfer::default();
        if bodies.is_empty() || self.reserve_j <= 0. {
            return event;
        }
        let c = self.center;
        let origin = DVec3::from_array(c.center_m());
        // Each axis-aligned line through a lattice sphere has at most two
        // outward faces. Hence 6 * diameter² bounds the number of faces over
        // ALL batches. A face can touch at most one occupied native owner.
        let diameter = (2 * self.squared.isqrt() + 1) as f64;
        let share = self.reserve_j / (6. * diameter * diameter);
        let mut faces = Vec::new();
        for &p in cells {
            let x = p.x - c.x;
            let y = p.y - c.y;
            let z = p.z - c.z;
            let r2 = x * x + y * y + z * z;
            if r2 > self.squared || r2 + 2 * x.abs().max(y.abs()).max(z.abs()) + 1 <= self.squared {
                continue;
            }
            // A subsequent build may have filled this hole before the
            // worker acquired the source. The replacement isn't a vent.
            if world.cell_overrides(p).0 != Some(frontier_world::Material::Air) {
                continue;
            }
            for (d, q) in [
                (
                    x,
                    Cell {
                        x: p.x + x.signum(),
                        ..p
                    },
                ),
                (
                    y,
                    Cell {
                        y: p.y + y.signum(),
                        ..p
                    },
                ),
                (
                    z,
                    Cell {
                        z: p.z + z.signum(),
                        ..p
                    },
                ),
            ] {
                // At the equator there can be two outward faces even when
                // the incoming radial component is zero. They carry no work.
                if d == 0 || r2 + 2 * d.abs() + 1 <= self.squared {
                    continue;
                }
                // Weight by the projected area seen from the centre.
                let r = DVec3::new(x as f64, y as f64, z as f64);
                let v = r * (d.abs() as f64 / r.length_squared());
                faces.push((q, v));
            }
        }
        if faces.is_empty() {
            return event;
        }
        faces.sort_unstable_by_key(|&(p, _)| p);
        for b in bodies {
            let (base, _, _) = b.terrain_columns();
            let (_, lo, hi) = b.contact_grid();
            let (x0, x1) = (base.x + lo.x as i64, base.x + hi.x as i64);
            let start = faces.partition_point(|(p, _)| p.x < x0);
            let end = faces.partition_point(|(p, _)| p.x <= x1);
            let candidates = &faces[start..end];
            let mut sum = DVec3::ZERO;
            let mut accumulate = |&(p, n): &(Cell, DVec3)| {
                let local = Cell {
                    x: p.x - base.x,
                    y: p.y - base.y,
                    z: p.z - base.z,
                };
                if b.local_material(local).is_some() {
                    sum += n;
                }
            };
            // When many tiny pieces share an X coordinate, restrict each
            // lookup to its own Y and Z ranges instead of scanning a sheet.
            let rows = (x1 - x0 + 1).saturating_mul(i64::from(hi.y) - i64::from(lo.y) + 1);
            if rows.saturating_mul(8) < candidates.len() as i64 {
                for x in x0..=x1 {
                    for y in (base.y + lo.y as i64)..=(base.y + hi.y as i64) {
                        let lower = Cell {
                            x,
                            y,
                            z: base.z + lo.z as i64,
                        };
                        let upper = Cell {
                            x,
                            y,
                            z: base.z + hi.z as i64,
                        };
                        let a = candidates.partition_point(|(p, _)| *p < lower);
                        let z = candidates.partition_point(|(p, _)| *p <= upper);
                        candidates[a..z].iter().for_each(&mut accumulate);
                    }
                }
            } else {
                candidates.iter().for_each(&mut accumulate);
            }
            let Some(axis) = sum.try_normalize() else {
                continue;
            };
            // The line of action of every radial impulse contains the
            // origin. Resolve their resultant once with actual body inertia.
            let site = b.contact_site(origin);
            let inverse = axis.dot(site.response(axis));
            if inverse <= 0. || !inverse.is_finite() {
                continue;
            }
            let allocation = share * sum.length();
            let u = site.velocity.dot(axis);
            let root = (u * u + 2. * inverse * allocation).sqrt();
            let cap = if u >= 0. {
                2. * allocation / (root + u)
            } else {
                (root - u) / inverse
            };
            let j = cap.min(20. / inverse).min(2. * allocation / 20.) * (1. - 1e-6);
            if !(j > 0.) {
                continue;
            }
            let impulse = j * axis;
            b.contact_reaction(site, impulse);
            event.momentum += impulse;
            event.work_j += (j * (u + 0.5 * j * inverse)).max(0.);
            event.bodies += 1;
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Material;
    #[test]
    fn release_pressure_is_published_only_once_even_with_a_retry() {
        let root = Cell {
            x: -150,
            y: 15,
            z: 213,
        };
        let at = |i| Cell {
            x: root.x + i,
            ..root
        };
        let mut world = World::empty(8).with_anchors([root]).unwrap();
        world.set_batch((0..=9).map(|i| (at(i), Material::Wood)));
        let mut support = crate::edit_cache::Support::default();
        let receipt = Receipt::default();
        let load = Load {
            center: root,
            squared: 4,
            reserve_j: 512.,
            receipt: receipt.clone(),
        };
        let cuts = world.excavate_batch((0..=2).map(at));
        support.request_blast(&world, cuts, load, false);
        // Replace a surviving cell while the worker owns its old snapshot.
        world.set(at(4), Material::Stone);
        assert_eq!(receipt.read().bodies, 0);
        let mut pieces = vec![];
        support.finish(&mut world, &mut pieces).unwrap();
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].native_cells(), 7);
        let v = pieces[0].world_velocity(pieces[0].world_pose().0);
        assert!(v.x > 0. && v.y.abs() < 1e-6 && v.z.abs() < 1e-6);
        let event = receipt.read();
        assert_eq!(event.bodies, 1);
        assert!(event.momentum.x > 0. && event.work_j > 0. && event.work_j <= 512.);
        let site = pieces[0].contact_site(pieces[0].world_pose().0);
        assert!(
            (0.5 * v.as_dvec3().length_squared() / site.inverse_mass - event.work_j).abs() < 1e-5
        );
        support.finish(&mut world, &mut pieces).unwrap();
        assert_eq!(receipt.read().bodies, 1);
    }
}
