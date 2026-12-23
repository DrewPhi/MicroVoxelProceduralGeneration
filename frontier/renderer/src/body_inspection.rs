//! On-demand mass audit of the immutable native body. Source spans, not
//! shared payload addresses, define the physical size of repeated stone.
use super::*;
use crate::physics::Mass;
use frontier_world::{volume::Volume, volume_summary::CellBounds};

struct Audit {
    counts: [u64; Material::ALL.len()],
    moments: Mass,
    low: IVec3,
    high: IVec3,
}

impl Audit {
    fn add(&mut self, low: IVec3, high: IVec3, material: Material) {
        self.low = self.low.min(low);
        self.high = self.high.max(high);
        let dims = high.as_i64vec3() - low.as_i64vec3() + 1;
        self.counts[material as usize] += dims.element_product() as u64;
        let center = (low.as_dvec3() + high.as_dvec3()) * (0.5 * voxel_size());
        self.moments = self.moments.join(Mass::block(
            density(material),
            center,
            dims.as_dvec3() * voxel_size(),
        ));
    }
}

impl FallingBody {
    fn audit(&self) -> Audit {
        let mut report = Audit {
            counts: [0; Material::ALL.len()],
            moments: Mass::point(0., DVec3::ZERO),
            low: IVec3::MAX,
            high: IVec3::MIN,
        };
        self.local_boxes(&mut |lo, hi, m| report.add(lo, hi, m));
        report
    }
    fn local_boxes(&self, add: &mut dyn FnMut(IVec3, IVec3, Material)) {
        if let Some(spans) = &self.stone {
            for s in spans.iter() {
                add(
                    IVec3::new(s.x, s.low, s.z),
                    IVec3::new(s.x, s.high, s.z),
                    s.material,
                );
            }
        } else {
            for grid in &self.grids.grid {
                let (lo, [sx, sy, sz, offset]) = grid.block();
                let n = (sx * sy * sz) as usize;
                let words = &self.grids.cells[offset as usize..][..n];
                if n >= 64 && words.iter().all(|w| *w == words[0]) {
                    if words[0] != 0 {
                        add(
                            lo,
                            lo + IVec3::new(sx as i32, sy as i32, sz as i32) - 1,
                            Material::ALL[(words[0] >> 24) as usize],
                        );
                    }
                    continue;
                }
                for (i, &word) in words.iter().enumerate().filter(|(_, w)| **w != 0) {
                    let k = i as u32;
                    let c = lo
                        + IVec3::new(
                            (k % sx) as i32,
                            (k / sx % sy) as i32,
                            (k / (sx * sy)) as i32,
                        );
                    add(c, c, Material::ALL[(word >> 24) as usize]);
                }
            }
        }
    }

    pub(crate) fn inspect(&self) -> String {
        use std::fmt::Write;
        let a = self.audit();
        let mut text=format!("Body {} at {:?} sleeping={} bonds broken={} bounds {:?}..{:?} (inclusive cells)\n  mass {:.6} kg, local center {:?} m, inertia {:?} kg m²\n  stored mass {:.6} kg, local center error {:.3e} m, grid words={}, spans={}",
            self.id,self.center,self.resting,self.cracks.len(),a.low,a.high,a.moments.kg,a.moments.center,a.moments.inertia,self.mass,
            a.moments.center.distance(self.center_local.as_dvec3()),self.grids.cells.len(),self.stone.as_ref().map_or(0,|s|s.len()));
        for m in Material::ALL {
            let n = a.counts[m as usize];
            if n > 0 {
                let _ = write!(
                    text,
                    "\n  {m:?} {n} cells {:.6} kg",
                    density(m) * voxel_size().powi(3) * n as f64
                );
            }
        }
        text
    }
}

// Keep the model in its local lattice. Pose changes never copy the payload.
impl Volume for FallingBody {
    fn sample(&self, c: Cell) -> Material {
        let [Ok(x), Ok(y), Ok(z)] = [c.x, c.y, c.z].map(i32::try_from) else {
            return Material::Air;
        };
        Material::ALL[(self.word(IVec3::new(x, y, z)) >> 24) as usize]
    }
    fn solids(&self, region: CellBounds, visit: &mut dyn FnMut(CellBounds, Material)) {
        self.local_boxes(&mut |lo, hi, m| {
            if !m.is_blocking() {
                return;
            }
            let min = Cell {
                x: region.min.x.max(lo.x.into()),
                y: region.min.y.max(lo.y.into()),
                z: region.min.z.max(lo.z.into()),
            };
            let max = Cell {
                x: region.max.x.min(i64::from(hi.x) + 1),
                y: region.max.y.min(i64::from(hi.y) + 1),
                z: region.max.z.min(i64::from(hi.z) + 1),
            };
            if min.x < max.x && min.y < max.y && min.z < max.z {
                visit(CellBounds { min, max }, m);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn verify(body: &FallingBody) {
        let a = body.audit();
        let cell = |v: IVec3| Cell {
            x: v.x.into(),
            y: v.y.into(),
            z: v.z.into(),
        };
        let bounds = CellBounds {
            min: cell(a.low),
            max: cell(a.high + 1),
        };
        let folded =
            frontier_runtime::moments::solid_mass(body, bounds, cell(IVec3::ZERO)).unwrap();
        assert!((folded.kg - a.moments.kg).abs() < 1e-7 * a.moments.kg);
        assert_eq!(a.counts.iter().sum::<u64>(), body.native_cells() as u64);
        assert!((a.moments.kg - body.mass as f64).abs() <= 1e-6 * a.moments.kg);
        assert!(a
            .moments
            .center
            .abs_diff_eq(body.center_local.as_dvec3(), 1e-5));
        assert!((a.moments.inertia * (1. / a.moments.kg))
            .abs_diff_eq(body.inertia.world(Quat::IDENTITY), 1e-6));
    }

    #[test]
    fn inspect_uniform_runs_without_expanding_bricks() {
        let spans: Vec<_> = (-24..24)
            .flat_map(|x| {
                (-16..16).map(move |z| rock_runs::Span {
                    material: Material::Stone,
                    x,
                    z,
                    low: -8,
                    high: 55,
                })
            })
            .collect();
        let body = rock_runs::rebuild(&spans, Vec3::Z);
        assert!(body.stone.is_some());
        assert!(body.grids.cells.len() < body.native_cells());
        verify(&body);
        eprintln!("{}", body.inspect());
    }

    #[test]
    fn inspect_shifted_mixed_body_before_and_after_reload() {
        let pivot = Cell {
            x: -987654,
            y: 201,
            z: 765432,
        };
        let voxels = (-17..=19)
            .map(|x| {
                let material = if x < 0 {
                    Material::Wood
                } else {
                    Material::Stone
                };
                PlantVoxel {
                    cell: Cell {
                        x: pivot.x + x,
                        ..pivot
                    },
                    material,
                    color: material.color(),
                }
            })
            .collect();
        let body = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        verify(&body);
        assert_eq!(body.audit().counts[Material::Wood as usize], 17);
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, std::slice::from_ref(&body), std::iter::empty());
        let (loaded, rest) = checkpoint::read(&bytes).unwrap();
        assert!(rest.is_empty());
        let copy = &loaded.bodies[0];
        assert_ne!(body.id, copy.id);
        verify(copy);
        eprintln!("{}", copy.inspect());
    }
}
