//! Two sparse native wave regions. Keep independent basins when the wakes
//! are far apart. Coalesce into a single solver on overlap. The analytical
//! field is shared, never copied or advanced per region.
use super::*;

fn origin(p: DVec3) -> [i64; 2] {
    let c = Cell::from_meters(p.to_array());
    [c.x - SIDE as i64 / 2, c.z - SIDE as i64 / 2]
}

fn apart(a: [i64; 2], b: [i64; 2]) -> bool {
    a[0].abs_diff(b[0]) >= SIDE as u64 || a[1].abs_diff(b[1]) >= SIDE as u64
}

impl Bounds {
    pub(crate) fn include(mut self, other: Self) -> Self {
        let dx = (other.origin[0] - self.origin[0]) as i32;
        let dz = (other.origin[1] - self.origin[1]) as i32;
        for (i, shift) in [dx, 0, dz].into_iter().enumerate() {
            self.min[i] = self.min[i].min(other.min[i] + shift);
            self.max[i] = self.max[i].max(other.max[i] + shift);
        }
        self.rise = self.rise.max(other.rise);
        self.fall = self.fall.max(other.fall);
        self
    }
}

impl Surface {
    pub(crate) fn regions(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self)
            .chain(self.secondary.as_deref())
            .filter(|s| s.bounds.is_some())
    }

    pub(super) fn patch_at(&self, c: Cell) -> Option<&Patch> {
        self.patch
            .as_ref()
            .filter(|p| p.index([c.x, c.z]).is_some())
            .or_else(|| self.secondary.as_ref()?.patch.as_ref())
    }

    pub(super) fn second_deposit(&mut self, world: &World, input: Impulse) -> bool {
        if !crate::physics::enabled() {
            return false;
        }
        let Some(first) = self
            .patch
            .as_ref()
            .map(|p| p.origin)
            .or_else(|| self.impulses.first().map(|p| origin(p.point)))
        else {
            return false;
        };
        let here = origin(input.point);
        let in_second = self
            .secondary
            .as_ref()
            .and_then(|s| s.patch.as_ref())
            .is_some_and(|p| p.fits(input.point, input.stage, 7));
        if !in_second && !apart(first, here) {
            return false;
        }
        // The wake cache is local. A teleport is a new primary survey.
        if (0..2).any(|i| first[i].abs_diff(here[i]) > 1024) {
            return false;
        }
        let second = self.secondary.get_or_insert_with(Default::default);
        second.deposit_here(world, input);
        true
    }

    pub(super) fn observe_regions(&mut self, world: &World, wait: bool) {
        self.observe_inner(world, wait);
        let Some(second) = &mut self.secondary else {
            return;
        };
        second.observe_inner(world, wait);
        let (Some(primary), Some(other)) = (&mut self.patch, &second.patch) else {
            return;
        };
        if apart(primary.origin, other.origin) {
            return;
        }
        // Neither the CPU nor the GPU may sum coincident water columns.
        // Import occupied heights and continuous velocities in the overlap.
        primary.inherit(other);
        self.positions.clone_from(&primary.occupied);
        self.bounds = primary.bounds();
        self.generation = self.generation.wrapping_add(1);
        self.secondary = None;
    }

    pub(super) fn advance_secondary(&mut self, dt: f32) {
        if let Some(second) = &mut self.secondary {
            let previous = second.transfers;
            second.advance(dt);
            self.transfers += second.transfers - previous;
            if second.pending.is_none()
                && second.impulses.is_empty()
                && second.patch.as_ref().is_none_or(|p| p.age >= LIFE)
            {
                self.secondary = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_impacts_survive_simultaneous_build_and_rejoin() {
        if !crate::physics::enabled() {
            return;
        }
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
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
        let p = DVec3::new(-1., 0., -5500.);
        let q = p + DVec3::X * 10.;
        let mut s = Surface::default();
        for point in [p, q] {
            s.contact(&world, point, 0., 0.85, 0.22);
        }
        s.finish_replay_patch(&world);
        for _ in 0..22 {
            s.advance(1. / 60.);
        }
        assert_eq!(s.regions().count(), 2);
        for region in s.regions() {
            let (_, b, values) = region.frame().unwrap();
            assert!(values.iter().any(|&v| v != 0));
            assert_eq!(values.iter().map(|&v| i32::from(v)).sum::<i32>(), 0);
            for (i, &delta) in values.iter().enumerate().filter(|(_, v)| **v != 0) {
                let c = Cell {
                    x: b.origin[0] + (i % SIDE) as i64,
                    y: if delta > 0 { 0 } else { -1 },
                    z: b.origin[1] + (i / SIDE) as i64,
                };
                assert_eq!(s.occupancy(c), Some(delta > 0));
            }
        }
        s.track(&world, (q + p) * 0.5, 0.);
        s.finish_replay_patch(&world);
        assert!(s.secondary.is_none());
        for _ in 0..8 {
            s.advance(1. / 60.);
        }
        let patch = s.patch.as_ref().unwrap();
        assert_eq!(patch.occupied.iter().map(|&x| i32::from(x)).sum::<i32>(), 0);
    }
}
