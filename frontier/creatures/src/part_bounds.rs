//! Conservative bounds for the rounded-cell sweeps of the reduced rig.
//! These describe immutable link geometry only. The terrain decision is
//! queried at the new pose every tick, even when the link did not move.
use super::{Part, Pose, Rig, Terrain, V};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub at: V,
    pub half: V,
    radius: f64,
}
impl Bounds {
    pub fn trunk(rig: &Rig) -> Self {
        Self::new(&rig.trunk, rig.pitch)
    }
    pub fn new(part: &Part, pitch: f64) -> Self {
        let mut lo = V::splat(f64::INFINITY);
        let mut hi = -lo;
        for b in &part.cells {
            lo = lo.min(b.center);
            hi = hi.max(b.center);
        }
        Self {
            at: (lo + hi) * 0.5,
            half: (hi - lo + V::splat(pitch)) * 0.5,
            radius: 0.5 * pitch,
        }
    }
    pub fn diameter(self) -> f64 {
        2. * (self.at.abs() + self.half).length()
    }
    pub fn world(self, pose: Pose) -> Self {
        // Rotate the AABB of cell centres, then expand by the same
        // world-space radius used in overlap(). This includes every sphere.
        let q = pose.orientation;
        let r = V::splat(self.radius);
        let d = self.half - r;
        let half = if d.x == 0. && d.z == 0. {
            // One-cell paws and narrow shin or wing segments.
            (q * V::Y).abs() * d.y + r
        } else {
            (q * V::X).abs() * d.x + (q * V::Y).abs() * d.y + (q * V::Z).abs() * d.z + r
        };
        Self {
            at: pose.point(self.at),
            half,
            ..self
        }
    }
    pub fn intersects(self, other: Self) -> bool {
        (self.at - other.at)
            .abs()
            .cmple(self.half + other.half)
            .all()
    }
    #[inline]
    pub fn may_block(self, terrain: &impl Terrain, pose: Pose) -> bool {
        self.may_block_at(terrain, pose, self.world(pose))
    }
    /// Reuse the world envelope from a self-contact query at this pose.
    #[inline]
    pub(super) fn may_block_at(self, terrain: &impl Terrain, pose: Pose, b: Self) -> bool {
        // Bias outward. Transforming a centre and extents separately can
        // round the enclosure a few ulps inside a transformed cell.
        let slop = 64.
            * f64::EPSILON
            * (1.
                + self.at.abs().max_element()
                + pose.at.abs().max_element()
                + b.half.max_element());
        let half = b.half + V::splat(slop);
        terrain.may_block(b.at - half, b.at + half)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fox, humanoid, Animal, Cell, Drive, Material, VoxelGrid, Q};
    use std::cell::Cell as Count;

    struct Course<const FAST: bool> {
        grid: VoxelGrid,
        edit: Option<Cell>,
        calls: Count<usize>,
        skips: Count<usize>,
    }
    impl<const FAST: bool> Course<FAST> {
        fn new(pitch: f64) -> Self {
            Self {
                grid: VoxelGrid::new(pitch).unwrap(),
                edit: None,
                calls: Count::new(0),
                skips: Count::new(0),
            }
        }
    }
    impl<const FAST: bool> Terrain for Course<FAST> {
        fn grid(&self) -> VoxelGrid {
            self.grid
        }
        fn material(&self, c: Cell) -> Material {
            self.calls.set(self.calls.get() + 1);
            if Some(c) == self.edit || ((10..23).contains(&c.x) && c.y == 0) {
                Material::Stone
            } else if c.y < 0 {
                Material::Sand
            } else {
                Material::Air
            }
        }
        fn may_block(&self, lo: V, hi: V) -> bool {
            let s = self.grid.size_m();
            if !FAST || lo.y <= 0. || (lo.y <= s && hi.x >= 10. * s && lo.x <= 23. * s) {
                return true;
            }
            if let Some(c) = self.edit {
                let at = V::new(c.x as f64, c.y as f64, c.z as f64) * s;
                if lo.cmple(at + V::splat(s)).all() && hi.cmpge(at).all() {
                    return true;
                }
            }
            self.skips.set(self.skips.get() + 1);
            false
        }
    }
    #[test]
    fn rotated_link_encloses_every_rounded_cell() {
        for rig in [fox(68), humanoid::rig(179)] {
            for part in rig.parts() {
                let local = Bounds::new(part, rig.pitch);
                for i in 0..33 {
                    let angle = i as f64 * 0.46;
                    let pose = Pose {
                        at: V::new(-3.2, 1.2, 0.33),
                        orientation: Q::from_scaled_axis(V::new(angle, angle * 0.4, angle * 0.7)),
                    };
                    let b = local.world(pose);
                    for cell in &part.cells {
                        let r = (pose.point(cell.center) - b.at).abs() + V::splat(0.5 * rig.pitch);
                        assert!(r.cmple(b.half + V::splat(1e-12)).all());
                    }
                }
            }
        }
    }
    #[test]
    fn gating_preserves_every_pose_during_edits_and_falls() {
        for pitch in [0.03125, 0.0625, 0.125] {
            let mut fast = Course::<true>::new(pitch);
            let mut full = Course::<false>::new(pitch);
            let rig = fox(68);
            let at = V::new(-2.25, rig.clearance, -0.81);
            let mut a = Animal::new(rig.clone(), at).unwrap();
            let mut b = Animal::new(rig.clone(), at).unwrap();
            for i in 0..480 {
                if i == 48 || i == 130 {
                    let index = if i == 48 {
                        0
                    } else {
                        1 + 3 * rig.limbs.len() + 1
                    };
                    let p = a.poses()[index].point(rig.parts().nth(index).unwrap().cells[0].center);
                    let cell = fast.grid.checked_cell(p.to_array()).unwrap();
                    assert!(cell.x < 0 && cell.y > 0 && cell.z < 0);
                    fast.edit = Some(cell);
                }
                if i == 60 || i == 155 {
                    fast.edit = None;
                }
                full.edit = fast.edit;
                if i == 240 {
                    let point = a.body().at + V::Y * 0.24;
                    let impulse = V::Z * (1.7 * a.mass());
                    a.push(point, impulse);
                    b.push(point, impulse);
                }
                let drive = Drive {
                    velocity: V::X * 0.46,
                    enabled: !(240..390).contains(&i),
                    ..Drive::default()
                };
                a.step(&fast, drive);
                b.step(&full, drive);
                assert_eq!(a.velocity(), b.velocity());
                assert_eq!(a.spin(), b.spin());
                for (p, q) in a.poses().into_iter().zip(b.poses()) {
                    assert_eq!(p.at, q.at, "pitch {pitch} step {i}");
                    assert_eq!(p.orientation, q.orientation);
                }
                for (p, q) in a.feet().iter().zip(b.feet()) {
                    assert_eq!(p.velocity, q.velocity);
                    assert_eq!(p.load, q.load);
                    assert_eq!(p.grounded, q.grounded);
                }
            }
            assert!(fast.skips.get() > 0 && fast.calls.get() < full.calls.get());
        }
    }
}
