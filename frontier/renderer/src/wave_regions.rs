//! Sparse native wave regions. Keep independent basins when the wakes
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
            .chain(&self.satellites)
            .filter(|s| s.bounds.is_some())
    }

    pub(super) fn patch_at(&self, c: Cell) -> Option<&Patch> {
        std::iter::once(self)
            .chain(&self.satellites)
            .filter_map(|s| s.patch.as_ref())
            .find(|p| p.index([c.x, c.z]).is_some())
    }

    fn anchor(&self) -> Option<[i64; 2]> {
        self.patch
            .as_ref()
            .map(|p| p.origin)
            .or_else(|| self.impulses.front().map(|p| origin(p.point)))
    }

    pub(super) fn second_deposit(&mut self, world: &World, input: Impulse) -> bool {
        if !crate::physics::enabled() {
            return false;
        }
        let Some(first) = self.anchor() else {
            return false;
        };
        let here = origin(input.point);
        // Route to an existing survey (including one still being built)
        // before allocating a worker. Do not evict the player for debris.
        if self
            .patch
            .as_ref()
            .is_some_and(|p| p.fits(input.point, input.stage, 7))
        {
            return false;
        }
        if let Some(r) = self.satellites.iter_mut().find(|s| {
            s.patch
                .as_ref()
                .is_some_and(|p| p.fits(input.point, input.stage, 7))
        }) {
            r.deposit_here(world, input);
            return true;
        }
        if !apart(first, here) {
            return false;
        }
        let nearby = self
            .satellites
            .iter()
            .position(|s| s.anchor().is_some_and(|a| !apart(a, here)));
        let i = if let Some(i) = nearby {
            i
        } else if self.satellites.len() < REGIONS - 1 {
            self.satellites.push(Self::default());
            self.satellites.len() - 1
        } else {
            // Recycle the oldest quiet survey only. A distant contact never
            // cancels another worker or drops its unapplied impulses.
            let Some((i, _)) = self
                .satellites
                .iter()
                .enumerate()
                .filter(|(_, s)| s.pending.is_none() && s.impulses.is_empty() && s.age()>=0.5)
                .max_by(|(_, a), (_, b)| a.age().total_cmp(&b.age()))
            else {
                self.totals.reject(input.momentum, Rejection::RegionsFull);
                return true;
            };
            self.totals.merge(self.satellites[i].totals);
            self.satellites[i] = Self::default();
            i
        };
        self.satellites[i].deposit_here(world, input);
        true
    }

    fn age(&self) -> f32 {
        self.patch.as_ref().map_or(LIFE, |p| p.age)
    }

    fn merge(&mut self, other: &Self) -> bool {
        let (Some(primary), Some(other)) = (&mut self.patch, &other.patch) else {
            return false;
        };
        if apart(primary.origin, other.origin) {
            return false;
        }
        primary.inherit(other);
        self.positions.clone_from(&primary.occupied);
        self.bounds = primary.bounds();
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub(super) fn observe_regions(&mut self, world: &World, wait: bool) {
        self.observe_inner(world, wait);
        if self.satellites.is_empty() {
            return;
        }
        let mut regions = std::mem::take(&mut self.satellites);
        let mut i = 0;
        while i < regions.len() {
            regions[i].observe_inner(world, wait);
            let (prior, tail) = regions.split_at_mut(i);
            let s = &tail[0];
            if s.pending.is_none()
                && s.impulses.is_empty()
                && (self.merge(s) || prior.iter_mut().any(|r| r.merge(s)))
            {
                self.totals.merge(regions.remove(i).totals);
            } else {
                i += 1;
            }
        }
        self.satellites = regions;
    }

    pub(super) fn advance_secondary<S: wakes::Solver<SIDE>>(&mut self, dt: f32) {
        self.satellites.retain_mut(|s| {
            let previous = s.transfers;
            s.advance_with::<S>(dt);
            self.transfers += s.transfers - previous;
            let keep = s.pending.is_some() || !s.impulses.is_empty() || s.age() < LIFE;
            if !keep {
                self.totals.merge(s.totals);
            }
            keep
        });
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
        assert!(s.satellites.is_empty());
        for _ in 0..8 {
            s.advance(1. / 60.);
        }
        let patch = s.patch.as_ref().unwrap();
        assert_eq!(patch.occupied.iter().map(|&x| i32::from(x)).sum::<i32>(), 0);
    }
}
