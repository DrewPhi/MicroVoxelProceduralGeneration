//! Seeded rock masses with genuinely three-dimensional air and solid cells.
use crate::{voxel_size, Cell, FbmTerrain};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormationKind {
    Overhang,
    Grotto,
    Arch,
}

#[derive(Clone, Copy, Debug)]
pub struct RockFormation {
    kind: FormationKind,
    center: [f64; 3],
    phase: f64,
    min: Cell,
    max: Cell,
}

impl RockFormation {
    pub(crate) fn site(terrain: &FbmTerrain, site: [f64; 2]) -> [Self; 3] {
        [
            FormationKind::Overhang,
            FormationKind::Grotto,
            FormationKind::Arch,
        ]
        .map(|kind| {
            let index = kind as u32;
            let x = site[0] + (f64::from(index) - 1.) * 14.;
            let z = site[1] + [1., 3., 0.][index as usize];
            let y = [-4., 0., 4.]
                .into_iter()
                .flat_map(|dx| [-4., 0., 4.].map(|dz| terrain.ground_height_m(x + dx, z + dz)))
                .fold(f64::NEG_INFINITY, f64::max);
            let phase = f64::from(terrain.seed().rotate_left(index * 11) as u16) / 65536.;
            let min = Cell::from_meters([x - 6., y - 4., z - 6.]);
            let max = Cell::from_meters([
                x + 6. + voxel_size(),
                y + 7. + voxel_size(),
                z + 6. + voxel_size(),
            ]);
            Self {
                kind,
                center: [x, y, z],
                phase,
                min,
                max,
            }
        })
    }

    pub fn kind(self) -> FormationKind {
        self.kind
    }
    pub fn center_m(self) -> [f64; 3] {
        self.center
    }
    pub fn bounds(self) -> (Cell, Cell) {
        (self.min, self.max)
    }

    pub(crate) fn intersects_columns(self, min: [i64; 2], max: [i64; 2]) -> bool {
        min[0] < self.max.x && max[0] > self.min.x && min[1] < self.max.z && max[1] > self.min.z
    }

    pub fn contains(self, c: Cell) -> bool {
        if c.x < self.min.x
            || c.y < self.min.y
            || c.z < self.min.z
            || c.x >= self.max.x
            || c.y >= self.max.y
            || c.z >= self.max.z
        {
            return false;
        }
        let [x, y, z] = c.center_m();
        let x = x - self.center[0];
        let y = y - self.center[1];
        let z = z - self.center[2];
        // Shift adjacent bedding layers along the strike and vary the shape
        // along all three axes. These are physical breaks in the rock.
        let layer = (y + 0.16 * x - 0.10 * z + self.phase).div_euclid(0.58);
        let joint = ((layer * 0.618_034 + self.phase).rem_euclid(1.) - 0.5) * 0.44;
        let u = x + joint - 0.12 * z;
        let v = y;
        let w = z + 0.20 * x;
        let sq = |a: f64| a * a;
        match self.kind {
            FormationKind::Arch => {
                let shell = sq(u / 4.6) + sq((v - 0.65).max(0.) / 5.2) + sq(w / (2.15 + 0.18 * u));
                let gap = sq((u + 0.16 * w - 0.24) / 2.65) + sq((v - 0.18).max(0.) / 3.54);
                v >= -3.4 && shell < 1. && gap >= 1.
            }
            FormationKind::Grotto => {
                let shell = sq(u / 5.1) + sq((v - 0.12).max(0.) / 5.3) + sq((w - 0.35) / 5.2);
                let center = 0.32 * (w + 0.6) + 0.17 * w.abs();
                let hollow = sq((u - center) / 2.28) + sq((v - 1.35) / 1.68);
                let back = w < 2.9 - 0.20 * u + 0.28 * v;
                v >= -3.4 && shell < 1. && !(back && hollow < 1.)
            }
            FormationKind::Overhang => {
                let base = sq((u + 0.6) / 3.45) + sq((w - 1.82) / 2.30);
                let lip = (2.52 + 0.14 * u - 0.19 * w + joint).max(1.78);
                let slab = sq(u / 5.0) + sq((w + 0.42 + 0.18 * u) / 4.6);
                let crest = 4.88 - 1.17 * slab + joint;
                (v >= -3.4 && v <= lip + 0.5 && base < 1.) || (slab < 1. && v > lip && v < crest)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe, Material, World};

    #[test]
    fn seeded_arch_keeps_native_air_below_its_roof() {
        let world = World::fbm(
            83,
            FbmParams {
                recipe: FbmRecipe::Landforms,
                ..Default::default()
            },
        )
        .unwrap()
        .with_formation_site([-4200., 1800.]);
        let arch = world.rock_formations()[2];
        let [x, y, z] = arch.center_m();
        assert_eq!(
            world.material(Cell::from_meters([x, y + 1.7, z])),
            Material::Air
        );
        assert_eq!(
            world.material(Cell::from_meters([x, y + 4.4, z])),
            Material::Stone
        );
        assert!(crate::raycast_solid(&world, [x, y + 1.7, z], [0., 1., 0.], 6.).is_some());
    }
}

/// A seed-placed rock feature on the native Eroded source. It has a bounded
/// footprint and produces at most one changed vertical run per column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NaturalRockKind {
    Cave,
    Overhang,
    Arch,
}

#[derive(Clone, Copy, Debug)]
pub struct NaturalRock {
    kind: NaturalRockKind,
    center: [f64; 3],
    uphill: [f64; 2],
    phase: f64,
}

const SITE_CELLS: i64 = 28_672; // 1792 m
const SEARCH_PAD_CELLS: i64 = 256; // generous bound around the feature center
// Along-axis interval, half-width and half-height.
const CAVE_PROFILE: [f64; 4] = [-11.5, 11.8, 2.9, 2.1];
const OVERHANG_PROFILE: [f64; 4] = [-7.5, 3.7, 5.8, 1.75];
// Includes the sinusoidal radius variation and numerical margin.
const ARCH_WIDTH_BOUND: f64 = 8.5;
const ARCH_DEPTH_BOUND: f64 = 3.4;
const CAVITY_SWELL_BOUND: f64 = 1.16;
const CAVITY_BEND_BOUND: f64 = 0.91;


thread_local! {
    static SITES: std::cell::RefCell<(u64, Vec<(i64, i64, Option<NaturalRock>)>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

impl NaturalRock {
    pub fn kind(self) -> NaturalRockKind {
        self.kind
    }

    pub fn center_m(self) -> [f64; 3] {
        self.center
    }

    /// Half-open horizontal candidate footprint. The analytic run rejects
    /// the corners; this rectangle is only for locating possible columns.
    pub fn columns(self) -> ([i64; 2], [i64; 2]) {
        let root = Cell::from_meters(self.center);
        let pad = match self.kind {
            NaturalRockKind::Cave => 218,
            NaturalRockKind::Overhang => 164,
            NaturalRockKind::Arch => 183,
        };
        ([root.x - pad, root.z - pad], [root.x + pad + 1, root.z + pad + 1])
    }

    /// A conservative rectangle for enumerating the columns of a whole feature.
    pub fn overlay_columns(self) -> ([i64; 2], [i64; 2]) {
        let (original_lo, original_hi) = self.columns();
        let [ax, az] = self.uphill;
        let norm = ax * ax + az * az;
        if !norm.is_finite() || norm < 0.1 {
            return (original_lo, original_hi);
        }
        let (low, high) = if self.kind == NaturalRockKind::Arch {
            // Invert the two shear equations for the outer cap extent.
            let scale = 1. / ((1. - 0.21 * 0.21) * norm);
            let x = ((-0.21 * ax - az).abs() * ARCH_WIDTH_BOUND
                + (ax + 0.21 * az).abs() * ARCH_DEPTH_BOUND) * scale;
            let z = ((-0.21 * az + ax).abs() * ARCH_WIDTH_BOUND
                + (az - 0.21 * ax).abs() * ARCH_DEPTH_BOUND) * scale;
            ([-x, -z], [x, z])
        } else {
            let [front, back, width, _] = if self.kind == NaturalRockKind::Cave {
                CAVE_PROFILE
            } else {
                OVERHANG_PROFILE
            };
            let cross = width * CAVITY_SWELL_BOUND + CAVITY_BEND_BOUND;
            let range = |along: f64, across: f64| {
                let a = along * front;
                let b = along * back;
                ((a.min(b) - across.abs() * cross) / norm,
                 (a.max(b) + across.abs() * cross) / norm)
            };
            let x = range(ax, -az);
            let z = range(az, ax);
            ([x.0, z.0], [x.1, z.1])
        };
        let voxel = voxel_size();
        let center = [self.center[0], self.center[2]];
        // A spare voxel and .01 m absorb endpoint and coordinate rounding.
        let guard = voxel + 0.01;
        let lo = std::array::from_fn(|i| original_lo[i].max(
            ((center[i] + low[i] - guard) / voxel).floor() as i64));
        let hi = std::array::from_fn(|i| original_hi[i].min(
            ((center[i] + high[i] + guard) / voxel).ceil() as i64));
        (lo, hi)
    }

    pub fn run(self, x: i64, z: i64) -> Option<(std::ops::Range<i64>, crate::Material)> {
        use crate::Material;
        let [x, _, z] = Cell { x, y: 0, z }.center_m();
        let dx = x - self.center[0];
        let dz = z - self.center[2];
        let [ax, az] = self.uphill;
        let along = dx * ax + dz * az;
        let cross = -dx * az + dz * ax;
        let (lo, hi, material) = match self.kind {
            NaturalRockKind::Arch => {
                // Bedding and an asymmetric shoulder break up the cap and
                // leave one thicker pier. The opening follows a different
                // joint than the outer face.
                let u = cross + 0.21 * along;
                let v = along + 0.21 * cross;
                // Both limits exceed the largest possible sinusoidal
                // radii (8.43 and 3.32 m). Outside, the cap cannot be solid.
                if u.abs() > ARCH_WIDTH_BOUND || v.abs() > ARCH_DEPTH_BOUND {
                    return None;
                }
                let strike = std::f64::consts::TAU * self.phase;
                let shoulder = 8.0 + 0.43 * (cross * 0.38 + strike).sin();
                let depth = 2.9 + 0.42 * (cross * 0.63 - strike).cos();
                let outer = 1. - (u / shoulder).powi(2) - (v / depth).powi(2);
                if outer <= 0. {
                    return None;
                }
                let cap = 1.08 * (cross * 0.26 + strike).sin()
                    + 0.70 * (cross * 0.85 + 0.45 * along).sin()
                    + 0.25 * (cross * 2.7 - along).sin();
                let outer_roof = 9.1 * outer.sqrt() + cap;
                let seam = u - 0.71 + 0.26 * (cross * 0.8 + strike).cos();
                let inner = 1. - (seam / 5.45).powi(2);
                let floor = if inner > 0. {
                    let spring = 5.9 * inner.sqrt() + 0.35 * (cross * 1.1 + along * 0.32).sin();
                    (spring * 2.5).round() / 2.5
                } else {
                    -2.3
                };
                (floor, outer_roof, Material::Stone)
            }
            NaturalRockKind::Cave | NaturalRockKind::Overhang => {
                let [front, back, width, height] = if self.kind == NaturalRockKind::Cave {
                    CAVE_PROFILE
                } else {
                    OVERHANG_PROFILE
                };
                // Bend is at most .90 m and the width swells by at
                // most 16%. This wider envelope needs no trig evaluation.
                if !(front..back).contains(&along)
                    || cross.abs() > width * CAVITY_SWELL_BOUND + CAVITY_BEND_BOUND
                {
                    return None;
                }
                let wiggle = (along * 0.31 + std::f64::consts::TAU * self.phase).sin();
                let back_cap = ((along - back + 3.) / 3.).max(0.);
                let bend = 0.66 * wiggle + 0.24 * (0.91 * along + 4.1 * self.phase).sin();
                let swell = 1. + 0.16 * (0.57 * along - 5.3 * self.phase).cos();
                let lateral = (cross - bend) / (width * swell);
                let chamber = 1. - lateral.powi(2) - back_cap.powi(2);
                if chamber <= 0. {
                    return None;
                }
                let half = height * chamber.sqrt() * (0.91 + 0.09 * wiggle);
                let rise = 0.065 * along;
                let floor = rise - (half * 0.72).min(1.35)
                    + 0.13 * (cross * 1.3 + along * 0.6).sin();
                let ceiling = rise + half + 0.21 * (cross * 2.2 - along * 0.93).sin();
                (floor, ceiling, Material::Air)
            }
        };
        if lo >= hi {
            return None;
        }
        // A native cell is in the half-open interval iff its center is in it.
        let quantize = |v: f64| ((self.center[1] + v) / voxel_size() - 0.5).ceil() as i64;
        let span = quantize(lo)..quantize(hi);
        (!span.is_empty()).then_some((span, material))
    }

    fn site(terrain: &FbmTerrain, tile: [i64; 2]) -> Option<Self> {
        let hash = crate::module_flora::hash(
            tile[0],
            tile[1],
            crate::native_lattice::relief_seed(terrain.seed()) ^ 0x51c4_be71,
        );
        // Multiple deterministic candidates give a patch the opportunity to
        // find exposed rock while leaving most of the world unmodified.
        let origin = tile.map(|i| i * SITE_CELLS);
        let mut best: Option<(f64, Self)> = None;
        for index in 0..7 {
            let key = crate::module_flora::hash(tile[0] + index * 7123, tile[1], hash);
            let center = [
                origin[0] + 640 + i64::from(key & 65535) * (SITE_CELLS - 1280) / 65536,
                origin[1] + 640 + i64::from(key >> 16) * (SITE_CELLS - 1280) / 65536,
            ];
            let world = center.map(|p| (p as f64 + 0.5) * voxel_size());
            if terrain.dirt_runway().is_some_and(|runway| {
                runway.intersects(world.map(|v| v - 18.), world.map(|v| v + 18.))
            }) {
                continue;
            }
            let column = terrain.column_cells(center[0], center[1]);
            let y = column.ground_top as f64 * voxel_size();
            if y < 14. || column.visible_top != column.ground_top {
                continue;
            }
            let sample = |axis: usize, offset: f64| {
                let mut p = world;
                p[axis] += offset;
                terrain.ground_height_m(p[0], p[1])
            };
            let x = sample(0, 12.) - sample(0, -12.);
            let z = sample(1, 12.) - sample(1, -12.);
            let fall = x.hypot(z);
            let phase = f64::from(key & 255) / 256.;
            let direction = if fall >= 0.5 {
                [x / fall, z / fall]
            } else {
                [0., 1.]
            };
            let around = |meters: f64| {
                terrain.ground_height_m(
                    world[0] + meters * direction[0],
                    world[1] + meters * direction[1],
                )
            };
            let drop = y - around(-9.5);
            let rise = around(7.) - y;
            let (kind, elevation, score) = match (hash >> 24) % 3 {
                0 if drop > 6.1 && rise > 2.4 && fall > 10. => {
                    (NaturalRockKind::Cave, y - 3.5, drop.min(rise * 2.))
                }
                1 if drop > 4.1 && fall > 8. => (NaturalRockKind::Overhang, y - 2.1, drop),
                2 if fall < 6. && column.ground_surface == crate::Material::Stone => {
                    (NaturalRockKind::Arch, y - 0.2, 6. - fall + phase)
                }
                _ => continue,
            };
            if best.is_none_or(|(previous, _)| score > previous) {
                best = Some((
                    score,
                    Self {
                        kind,
                        center: [world[0], elevation, world[1]],
                        uphill: direction,
                        phase,
                    },
                ));
            }
        }
        best.map(|(_, rock)| rock)
    }

    fn cached(terrain: &FbmTerrain, identity: u64, tile: [i64; 2]) -> Option<Self> {
        // No borrow spans evaluation, which samples the regular terrain lattice.
        let slot = crate::module_flora::hash(tile[0], tile[1], 0x9d85_78a3) as usize & 511;
        if let Some(value) = SITES.with(|cache| {
            let cache = cache.borrow();
            if cache.0 != identity {
                return None;
            }
            let &(x, z, rock) = cache.1.get(slot)?;
            ([x, z] == tile).then_some(rock)
        }) {
            return value;
        }
        let result = Self::site(terrain, tile);
        SITES.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.0 != identity {
                cache.0 = identity;
                cache.1.clear();
                cache.1.resize(512, (i64::MIN, i64::MIN, None));
            }
            cache.1[slot] = (tile[0], tile[1], result);
        });
        result
    }

    pub(crate) fn at(terrain: &FbmTerrain, identity: u64, x: i64, z: i64) -> Option<Self> {
        // Centers stay inside their site by more than the largest footprint.
        let tile = [x, z].map(|p| p.div_euclid(SITE_CELLS));
        let rock = Self::cached(terrain, identity, tile)?;
        let (lo, hi) = rock.columns();
        (lo[0] <= x && x < hi[0] && lo[1] <= z && z < hi[1]).then_some(rock)
    }

    pub(crate) fn in_columns(
        terrain: &FbmTerrain,
        identity: u64,
        lo: [i64; 2],
        hi: [i64; 2],
    ) -> Vec<Self> {
        let mut rocks = Vec::new();
        let first = lo.map(|c| c.div_euclid(SITE_CELLS));
        let last = hi.map(|c| (c - 1).div_euclid(SITE_CELLS));
        for z in first[1]..=last[1] {
            for x in first[0]..=last[0] {
                // Skip whole site margins before sampling any terrain.
                let margin = 640 - SEARCH_PAD_CELLS;
                let site = [x * SITE_CELLS, z * SITE_CELLS];
                if (0..2)
                    .any(|i| hi[i] <= site[i] + margin || lo[i] >= site[i] + SITE_CELLS - margin)
                {
                    continue;
                }
                if let Some(rock) = Self::cached(terrain, identity, [x, z]) {
                    let (a, b) = rock.columns();
                    if (0..2).all(|i| lo[i] < b[i] && hi[i] > a[i]) {
                        rocks.push(rock);
                    }
                }
            }
        }
        rocks
    }
}

#[cfg(test)]
mod natural_tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe, Material, World};

    #[test]
    fn native_features_survive_window_changes_and_allow_player_edits() {
        let mut types = [false; 3];
        for seed in [7, 19, 83] {
            let terrain = FbmTerrain::new(
                seed,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail();
            let rocks = terrain.natural_rocks_in_columns([-320_000; 2], [320_000; 2]);
            assert!(!rocks.is_empty(), "seed {seed}");
            let mut world = World::from_fbm_terrain(terrain.clone());
            for kind in [
                NaturalRockKind::Cave,
                NaturalRockKind::Overhang,
                NaturalRockKind::Arch,
            ] {
                let Some(rock) = rocks.iter().copied().find(|r| r.kind() == kind) else {
                    continue;
                };
                types[kind as usize] = true;
                let [x, _, z] = rock.center_m();
                let c = Cell::from_meters(rock.center_m());
                let (lo, hi) = rock.columns();
                let (overlay_lo, overlay_hi) = rock.overlay_columns();
                for z in lo[1]..hi[1] {
                    for x in lo[0]..hi[0] {
                        if !(overlay_lo[0]..overlay_hi[0]).contains(&x)
                            || !(overlay_lo[1]..overlay_hi[1]).contains(&z)
                        {
                            assert!(rock.run(x, z).is_none(), "{kind:?} at {x},{z}");
                        }
                    }
                }
                let small = terrain.natural_rocks_in_columns(lo, hi);
                assert!(small
                    .iter()
                    .any(|r| r.center_m() == rock.center_m() && r.kind() == kind));
                let (run, material) = rock.run(c.x, c.z).unwrap();
                let y = if kind == NaturalRockKind::Arch {
                    run.end - 1
                } else {
                    (run.start + run.end) / 2
                };
                let sample = Cell { y, ..c };
                assert_eq!(
                    world.material(sample),
                    material,
                    "seed {seed} {kind:?} at {x},{z}"
                );
                if kind == NaturalRockKind::Arch {
                    assert_eq!(
                        world.material(Cell {
                            y: run.start - 1,
                            ..c
                        }),
                        Material::Air
                    );
                }
                let opposite = if material == Material::Air {
                    Material::Stone
                } else {
                    Material::Air
                };
                world.set(sample, opposite);
                assert_eq!(world.material(sample), opposite);
            }
        }
        assert_eq!(types, [true; 3]);
    }
}
