//! Six-neighbor support for seed-placed caves and arches. A changed column
//! has at most one finite upper solid interval above its unbounded bedrock.
use super::NaturalRock;
use crate::{
    native_lattice::{self, detail, PITCH_CELLS},
    voxel_size, FbmTerrain, Material,
};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug)]
pub(super) struct Source {
    terrain: FbmTerrain,
    // Only columns belonging to a fully ungrounded island survive the audit.
    removed: OnceLock<RemovedColumns>,
}

#[derive(Debug)]
struct RemovedColumns {
    origin: [i64; 2],
    width: usize,
    shift_down: i64,
    columns: Footprint,
}

#[derive(Debug)]
enum Footprint {
    Cells(Box<[u32]>),
    Runs(Box<[(u32, u32)]>),
}

impl Footprint {
    fn new(columns: Vec<u32>) -> Self {
        let consecutive = |a: &u32, b: &u32| *a + 1 == *b;
        let intervals = columns.chunk_by(consecutive);
        if 2 * intervals.clone().count() >= columns.len() {
            return Self::Cells(columns.into_boxed_slice());
        }
        Self::Runs(intervals.map(|run| (run[0], run[run.len() - 1])).collect())
    }

    fn contains(&self, column: u32) -> bool {
        match self {
            Self::Cells(cells) => cells.binary_search(&column).is_ok(),
            Self::Runs(runs) => {
                let index = runs.partition_point(|&(lo, _)| lo <= column);
                index > 0 && column <= runs[index - 1].1
            }
        }
    }
}

// A feature spans only a few native lattice patches. Retain their exact
// controls during the proof, including relief and wet-channel bed lowering.
// This also avoids thrashing the shared control hash when neighbors collide.
struct GroundPatch {
    heights: [i64; 4],
    relief: Option<(usize, [i64; 4])>,
    water: Option<[i64; 4]>,
}

struct FeatureGround {
    origin: [i64; 2],
    width: usize,
    patches: Vec<GroundPatch>,
}

impl FeatureGround {
    fn new(terrain: &FbmTerrain, lo: [i64; 2], hi: [i64; 2]) -> Self {
        let origin = lo.map(|v| v.div_euclid(PITCH_CELLS));
        let last = hi.map(|v| v.div_euclid(PITCH_CELLS));
        let width = (last[0] - origin[0] + 1) as usize;
        let seed = native_lattice::relief_seed(terrain.seed());
        let mut controls = Vec::new();
        for z in origin[1]..=last[1] + 1 {
            for x in origin[0]..=last[0] + 1 {
                controls.push(native_lattice::cached_control(terrain, [x * PITCH_CELLS, z * PITCH_CELLS]));
            }
        }
        let mut patches = Vec::new();
        for z in origin[1]..=last[1] {
            for x in origin[0]..=last[0] {
                let i = (z - origin[1]) as usize * (width + 1) + (x - origin[0]) as usize;
                let cols = [i, i + 1, i + width + 1, i + width + 2].map(|i| controls[i]);
                let heights = cols.map(|c| c.ground_top);
                let stages = cols.map(|c| (c.visible_top > c.ground_top).then_some(c.visible_top));
                let water = stages
                    .iter()
                    .any(Option::is_some)
                    .then(|| native_lattice::patch_water_heads(heights, stages));
                let relief = terrain
                    .lattice_relief_at([x * PITCH_CELLS, z * PITCH_CELLS])
                    .then(|| {
                        (
                            detail::tile_index([x, z], seed),
                            cols.map(native_lattice::relief_weight),
                        )
                    });
                patches.push(GroundPatch {
                    heights,
                    relief,
                    water,
                });
            }
        }
        Self {
            origin,
            width,
            patches,
        }
    }

    fn at(&self, x: i64, z: i64) -> i64 {
        let [a, b] = [x, z].map(|v| v.div_euclid(PITCH_CELLS));
        let patch = &self.patches
            [(b - self.origin[1]) as usize * self.width + (a - self.origin[0]) as usize];
        let local = [x, z].map(|v| v.rem_euclid(PITCH_CELLS));
        let sample = |c| native_lattice::interpolate(c, local, PITCH_CELLS);
        let carrier = sample(patch.heights);
        let mut ground = carrier;
        if let Some((tile, weights)) = patch.relief {
            ground += native_lattice::scale_relief(
                detail::column(tile, local[0] as usize, local[1] as usize),
                sample(weights),
            );
        }
        if let Some(water) = patch.water.map(sample) {
            if water > carrier {
                ground = ground.min(water - 1);
            }
        }
        ground
    }
}

impl Source {
    pub(super) fn shared(terrain: &FbmTerrain, tile: [i64; 2]) -> Arc<Self> {
        // Site queries across the main thread, physics and visibility workers
        // share the same completed proof. The lattice identity includes seed,
        // recipe, detail and runway. Holding a site also holds its proof.
        type Entry = ((u64, u64, [i64; 2]), Arc<Source>);
        static CACHE: Mutex<Vec<Option<Entry>>> = Mutex::new(Vec::new());
        let key = (terrain.lattice_identity(), voxel_size().to_bits(), tile);
        let slot = crate::module_flora::hash(tile[0], tile[1], key.0 as u32) as usize & 255;
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.is_empty() {
            cache.resize_with(256, || None);
        }
        if let Some((cached, source)) = &cache[slot] {
            if *cached == key {
                return source.clone();
            }
        }
        let source = Arc::new(Self {
            terrain: terrain.clone(),
            removed: OnceLock::new(),
        });
        cache[slot] = Some((key, source.clone()));
        source
    }

    pub(super) fn supported_run(
        &self,
        rock: &NaturalRock,
        x: i64,
        z: i64,
        mut span: std::ops::Range<i64>,
        material: Material,
    ) -> Option<(std::ops::Range<i64>, Material)> {
        let proof = self.removed.get_or_init(|| self.disconnected_columns(rock));
        span.start -= proof.shift_down;
        span.end -= proof.shift_down;
        if !matches!(&proof.columns, Footprint::Cells(c) if c.is_empty()) {
            let i = ((z - proof.origin[1]) * proof.width as i64 + x - proof.origin[0]) as u32;
            if proof.columns.contains(i) {
                if material == Material::Stone {
                    return None;
                }
                span.end = self.terrain.column_cells(x, z).ground_top;
            }
        }
        Some((span, material))
    }

    fn disconnected_columns(&self, rock: &NaturalRock) -> RemovedColumns {
        let (lo, hi) = rock.overlay_columns();
        let heights = FeatureGround::new(&self.terrain, lo.map(|v| v - 1), hi);
        Self::prove(rock, |x, z| heights.at(x, z))
    }

    fn prove(rock: &NaturalRock, ground_at: impl Fn(i64, i64) -> i64) -> RemovedColumns {
        #[derive(Copy, Clone, Default)]
        struct Column {
            bed: i64,
            lo: i64,
            hi: i64,
        }
        let (lo, hi) = rock.overlay_columns();
        // The halo has only unmodified solid terrain. Its height proves all
        // lateral contacts at the analytic footprint boundary.
        let origin = lo.map(|v| v - 1);
        let width = (hi[0] - lo[0] + 2) as usize;
        let depth = (hi[1] - lo[1] + 2) as usize;
        // The original arch has a 5.9 m central opening. Only translate the
        // original rock if both pier footprints can seat within half that height.
        const MAX_DROP: usize = 47;
        let arch_base = rock.arch_pier_base();
        let mut bearings = [[0u32; MAX_DROP + 2]; 2];
        let mut cols = Vec::with_capacity(width * depth);
        let mut fill = |drop: i64, measure: bool, bearings: &mut [[u32; MAX_DROP + 2]; 2]| {
            cols.clear();
            for z in origin[1]..=hi[1] {
                for x in origin[0]..=hi[0] {
                    let mut c = Column {
                        bed: i64::MIN,
                        ..Default::default()
                    };
                    if let Some((mut span, material)) = rock.analytic_run(x, z) {
                        let ground = ground_at(x, z);
                        if measure && Some(span.start) == arch_base {
                            let side = rock.arch_side(x, z);
                            let gap =
                                (span.start - ground).clamp(0, (MAX_DROP + 1) as i64) as usize;
                            bearings[side][gap] += 1;
                        }
                        span.start -= drop;
                        span.end -= drop;
                        c.bed = ground;
                        if material == Material::Air && span.start < ground {
                            c.bed = span.start;
                            c.lo = span.end;
                            c.hi = ground;
                        } else if material == Material::Stone && span.end > ground {
                            if span.start <= ground {
                                c.bed = span.end;
                            } else {
                                c.lo = span.start;
                                c.hi = span.end;
                            }
                        }
                    }
                    cols.push(c);
                }
            }
        };
        fill(0, arch_base.is_some(), &mut bearings);
        let shift_down = if arch_base.is_some() && bearings.iter().any(|b| b[0] == 0) {
            // A native bearing needs appreciable area. Choose the smallest
            // translation seating a tenth of each existing pier footprint.
            let drop = bearings
                .iter()
                .map(|counts| {
                    let needed = counts.iter().sum::<u32>().div_ceil(10);
                    let mut supported = 0;
                    counts
                        .iter()
                        .position(|&n| {
                            supported += n;
                            needed > 0 && supported >= needed
                        })
                        .unwrap_or(MAX_DROP + 1)
                })
                .max()
                .unwrap_or(0);
            if drop <= MAX_DROP {
                drop as i64
            } else {
                0
            }
        } else {
            0
        };
        if shift_down > 0 {
            fill(shift_down, false, &mut bearings);
        }
        let mut seen = vec![false; cols.len()];
        let mut queue = Vec::new();
        let mut removed = Vec::new();
        for start in 0..cols.len() {
            if cols[start].lo >= cols[start].hi || seen[start] {
                continue;
            }
            seen[start] = true;
            queue.clear();
            queue.push(start);
            let mut anchored = false;
            let mut cursor = 0;
            while cursor < queue.len() {
                let i = queue[cursor];
                cursor += 1;
                let upper = cols[i];
                for n in [i - 1, i + 1, i - width, i + width] {
                    // Sample an unmodified column only if it borders a
                    // candidate upper component. Its solid bed is the anchor.
                    if !anchored && cols[n].bed == i64::MIN {
                        let x = origin[0] + (n % width) as i64;
                        let z = origin[1] + (n / width) as i64;
                        cols[n].bed = ground_at(x, z);
                    }
                    let other = cols[n];
                    anchored |= other.bed > upper.lo;
                    if !seen[n] && other.lo < other.hi && upper.lo < other.hi && other.lo < upper.hi
                    {
                        seen[n] = true;
                        queue.push(n);
                    }
                }
            }
            if !anchored {
                removed.extend(queue.iter().map(|&i| i as u32));
            }
        }
        removed.sort_unstable();
        RemovedColumns {
            origin,
            width,
            shift_down,
            columns: Footprint::new(removed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FbmParams, FbmRecipe};

    #[test]
    fn sparse_and_run_encoded_chips_match_the_same_column_set() {
        for columns in [
            vec![],
            vec![3],
            vec![0, 2, 5, 7, 101],
            (3..61).chain(70..112).collect(),
        ] {
            let mask = Footprint::new(columns.clone());
            for i in 0..120 {
                assert_eq!(mask.contains(i), columns.contains(&i));
            }
        }
    }

    #[test]
    fn feature_stencils_match_native_beds_in_dry_wet_and_rotated_footprints() {
        let mut wet = 0;
        let mut dry = 0;
        for seed in [7, 19, 83, 6401777571733596131] {
            let terrain = FbmTerrain::new(
                seed,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail();
            for [x, z] in [[0, 0], [-631, -709], [125074, 31740], [72000, -62000]] {
                let lo = [x - 153, z - 119];
                let hi = [x + 48, z + 162];
                let ground = FeatureGround::new(&terrain, lo, hi);
                for z in (lo[1]..=hi[1]).step_by(7) {
                    for x in (lo[0]..=hi[0]).step_by(9) {
                        let col = terrain.column_cells(x, z);
                        wet += usize::from(col.visible_top > col.ground_top);
                        dry += usize::from(col.visible_top == col.ground_top);
                        assert_eq!(ground.at(x, z), col.ground_top);
                    }
                }
            }
        }
        assert!(wet > 0 && dry > 0);
    }
}
