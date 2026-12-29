//! Native cells fall as a single rigid body after losing support. Contact can
//! tip the body about a vertex or edge until the mass center lies above a
//! supporting face. Its native grid remains available at every orientation.
use crate::{
    destruction::{self, Pose},
    mining::linear_rgb,
    pickaxe,
    pickaxe_demo::Grids,
    Camera,
};
use frontier_world::{
    mechanics::density,
    module_flora::hash,
    native_lattice::relief_seed,
    tree_felling::DetachedVoxelBody,
    vegetation::{PlantRecord, PlantVoxel, Species},
    voxel_size, Cell, Material, World,
};
use glam::{DVec3, IVec3, Quat, Vec3};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[path = "falling_checkpoint.rs"]
pub(crate) mod checkpoint;
#[path = "lattice_sweep.rs"]
pub(crate) mod sweep;
#[path = "falling_contacts.rs"]
pub(crate) mod contacts;
#[path = "body_fracture.rs"]
pub(crate) mod fracture;
#[path = "falling_impact.rs"]
pub(crate) mod impact;

#[path = "falling_geometry.rs"]
mod geometry;
#[path = "falling_body_construction.rs"]
mod construction;
#[path = "body_inspection.rs"]
mod body_inspection;
#[path = "rigid_rotation.rs"]
pub(crate) mod rigid_rotation;
#[path = "rock_runs.rs"]
mod rock_runs;
#[path = "stone_bricks.rs"]
mod stone_bricks;
pub(crate) use rigid_rotation::arc_segments;
use rigid_rotation::Inertia;

const STEP: f32 = crate::physics::seconds(crate::physics::BODY);

#[derive(Clone, Copy, Debug)]
struct Support {
    world: DVec3,
    local: Vec3,
    cell: Cell,
}

#[path = "rubble_contact.rs"]
pub(crate) mod rubble_contact;

#[path = "displacement.rs"]
mod displacement;

#[path = "hydrodynamics.rs"]
mod hydrodynamics;
#[path = "skip_trial.rs"]
pub(crate) mod skip_trial;

#[derive(Clone)]
struct Immersion {
    hydro: hydrodynamics::Impact,
    pockets: Option<displacement::Pockets>,
    samples: Vec<Vec3>,
    cache: Vec<(Cell, bool)>,
    revision: Option<u64>,
    volume: f32,
}

#[derive(Clone)]
pub(crate) struct FallingBody {
    stone: Option<Arc<[rock_runs::Span]>>,
    immersion: Immersion,
    pub(crate) id: u64,
    pub(crate) grids: Arc<Grids>,
    pub(crate) upload: Option<Arc<Grids>>,
    cracks: Arc<HashSet<[IVec3; 2]>>,
    mass: f32,
    center_local: Vec3,
    center: DVec3,
    radius: f32,
    local_box: [Vec3; 2],
    solid_box: [Vec3; 2],
    pub(crate) splinter: bool,
    direction: Vec3,
    rotation: Quat,
    angular: Vec3,
    velocity: Vec3,
    inertia: Inertia,
    probes: Vec<Vec3>,
    pair_probes: Vec<Vec3>,
    unprobed: u64,
    overlapping: Vec<bool>,
    anchors: Vec<Support>,
    resting: bool,
    bricks: Arc<HashMap<IVec3, usize>>,
    revision: Option<u64>,
    contacts_revision: u64,
    contact_axes: Option<ColliderAxes>,
    #[cfg(test)]
    isolated_cells: destruction::CollisionCells,
    timeline: crate::physics::Clock,
    clock: f32,
}

// Close-range unlit palette from module_flora.wgsl. Keep the grain in the
// standing model's local coordinates so its bark and leaves turn with it.
fn module_pigment(voxel: PlantVoxel, record: PlantRecord, kind: usize, seed: u32) -> [f32; 3] {
    let c = record.local_cell(voxel.cell);
    let tint = hash(record.root.x, record.root.z, seed);
    let variance = 0.80 + 0.35 * (tint & 255) as f32 / 255.;
    let warmth = ((tint >> 8) & 255) as f32 / 255.;
    let cluster = hash(
        c.x >> 3,
        c.z >> 3,
        ((c.y >> 3) as u32)
            .wrapping_mul(0x9e3779b9)
            .wrapping_add(seed),
    );
    let grain = hash(c.x, c.z, seed ^ 0x2c915a27);
    let micro = hash(
        c.x,
        c.z,
        (c.y as u32).wrapping_mul(0x141fa329).wrapping_add(seed),
    );
    let bark = matches!(voxel.material, Material::Wood | Material::Stone);
    let group = ((if bark { grain } else { cluster }) & 255) as f32 / 255.;
    let fine = (micro & 255) as f32 / 255.;
    let variation = variance * (1. + 0.34 * (group - 0.5) + 0.13 * (fine - 0.5));
    let smooth = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let color = if matches!(kind, 18 | 19 | 26 | 27) {
        let base = if kind == 19 || kind == 27 {
            Vec3::new(0.36, 0.204, 0.118)
        } else {
            Vec3::new(0.26, 0.274, 0.255)
        };
        let strata = ((c.y >> 2) & 3) as f32 * 0.047;
        (base * (0.85 + strata)).lerp(
            Vec3::new(0.276, 0.305, 0.15),
            smooth(0.56, 0.86, (cluster & 255) as f32 / 255.) * 0.27,
        )
    } else if bark {
        let base = match kind {
            6..=8 => [0.47, 0.425, 0.335],
            29 | 31 => [0.255, 0.216, 0.152],
            30 => [0.221, 0.156, 0.098],
            _ => [0.157, 0.087, 0.047],
        };
        Vec3::from_array(base)
            * Vec3::new(0.61, 0.61, 0.64).lerp(Vec3::new(1.19, 1.12, 1.), (grain & 31) as f32 / 31.)
    } else if voxel.material == Material::Leaf {
        let base = match kind {
            0..=5 => [0.052, 0.124, 0.037],
            16 | 24 => Vec3::new(0.37, 0.056, 0.018)
                .lerp(Vec3::new(0.49, 0.20, 0.042), warmth)
                .to_array(),
            17 | 14 => [0.16, 0.206, 0.061],
            20 | 23 | 25 => [0.283, 0.226, 0.082],
            21 | 12 | 28 => [0.121, 0.233, 0.052],
            22 => [0.173, 0.251, 0.057],
            29 | 31 => [0.079, 0.158, 0.042],
            30 => [0.066, 0.107, 0.054],
            _ => [0.123, 0.231, 0.049],
        };
        Vec3::from_array(base)
            * Vec3::ONE.lerp(Vec3::new(1.18, 0.981, 0.81), warmth * 0.62 + group * 0.38)
    } else if kind == 22 {
        Vec3::new(0.81, 0.53, 0.075).lerp(
            Vec3::new(0.88, 0.87, 0.68),
            smooth(0.13, 0.38, (cluster & 255) as f32 / 255.),
        )
    } else {
        Vec3::new(0.52, 0.105, 0.038)
    };
    (color * variation).to_array()
}

// For small parts the full corner manifold is inexpensive and gives a
// centered face impulse even on multi-cell blocks. Larger bodies reuse their
// existing occupied-boundary probes for the moving-pair torque estimate.
fn small_body_corners(grids: &Grids, center: Vec3, count: usize) -> Vec<Vec3> {
    if count > 64 {
        return Vec::new();
    }
    let edge = voxel_size() as f32;
    let any_solid = grids
        .cells
        .iter()
        .any(|&word| Material::ALL[(word >> 24) as usize].is_blocking());
    let mut points = Vec::new();
    for grid in &grids.grid {
        let (lo, [sx, sy, sz, offset]) = grid.block();
        for z in 0..sz {
            for y in 0..sy {
                for x in 0..sx {
                    let word = grids.cells[(offset + x + sx * (y + sy * z)) as usize];
                    if word == 0
                        || (any_solid && !Material::ALL[(word >> 24) as usize].is_blocking())
                    {
                        continue;
                    }
                    let base =
                        (lo + IVec3::new(x as i32, y as i32, z as i32)).as_vec3() * edge - center;
                    for corner in 0..8 {
                        let signs = Vec3::new(
                            (corner & 1) as f32,
                            (corner >> 1 & 1) as f32,
                            (corner >> 2) as f32,
                        ) * 2.
                            - Vec3::ONE;
                        points.push(base + signs * (0.498 * edge));
                    }
                }
            }
        }
    }
    points
}

// One bit per blocking cell omitted by the extremal probes. Derive the
// mask once from native geometry, including after a checkpoint restore.
fn unprobed_cells(probes: &[Vec3], corners: &[Vec3]) -> u64 {
    let half = voxel_size() as f32 * 0.5;
    let mut mask = 0;
    for (i, cell) in corners.chunks_exact(8).enumerate() {
        let center = (cell[0] + cell[7]) * 0.5;
        if !probes.iter().any(|p| (*p - center).abs().max_element() < half) {
            mask |= 1u64 << i;
        }
    }
    mask
}

// The pair probes on a small limb include every corner of every
// blocking cell. Nonblocking foliage still contributes to mass, drag,
// displacement and rendering, but cannot widen a contact sweep.
fn solid_box(full: [Vec3; 2], points: &[Vec3]) -> [Vec3; 2] {
    let Some(&first) = points.first() else { return full };
    let (lo, hi) = points.iter().fold((first, first), |(lo,hi), &p| (lo.min(p), hi.max(p)));
    // Corners are inset .002 cells. Round outwards beyond the cell face.
    let pad = Vec3::splat(voxel_size() as f32 * 0.003);
    [(lo + hi) * 0.5, (hi - lo) * 0.5 + pad]
}

fn local_box(grids: &Grids, center: Vec3) -> [Vec3; 2] {
    let (min, max) = grids.grid.iter().fold(
        (IVec3::splat(i32::MAX), IVec3::splat(i32::MIN)),
        |(min, max), grid| {
            let (lo, [x, y, z, _]) = grid.block();
            let hi = lo + IVec3::new(x as i32, y as i32, z as i32) - IVec3::ONE;
            (min.min(lo), max.max(hi))
        },
    );
    let edge = voxel_size() as f32;
    [
        (min.as_vec3() + max.as_vec3()) * (edge * 0.5) - center,
        (max.as_vec3() - min.as_vec3() + Vec3::ONE) * (edge * 0.5),
    ]
}

pub(crate) fn next_body_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

// Cached from immutable geometry, including when restoring old saves.
fn timber_chip(grids: &Grids) -> bool {
    let mut wood = 0;
    for &word in grids.cells.iter() {
        if word == 0 {
            continue;
        }
        match Material::ALL[(word >> 24) as usize] {
            Material::Wood if wood < 32 => wood += 1,
            Material::Leaf | Material::Flower => (),
            _ => return false,
        }
    }
    true
}

impl FallingBody {
    /// Share complete byte-identical payloads only within one publication.
    /// The temporary table owns no global references after the worker exits.
    pub(crate) fn share_payloads(bodies: &mut [Self]) {
        if bodies.len() < 2 {
            return;
        }
        let mut lengths = HashMap::new();
        for body in bodies.iter() {
            for grid in std::iter::once(&body.grids).chain(&body.upload) {
                if grid.cells.len() >= 1024 {
                    *lengths.entry(grid.cells.len()).or_insert(0usize) += 1;
                }
            }
        }
        let mut payloads = HashSet::new();
        for body in bodies {
            for grid in std::iter::once(&mut body.grids).chain(&mut body.upload) {
                if !lengths.get(&grid.cells.len()).is_some_and(|&n| n > 1) {
                    continue;
                }
                if let Some(grid) = Arc::get_mut(grid) {
                    if let Some(words) = payloads.get(&grid.cells) {
                        grid.cells = Clone::clone(words);
                    } else {
                        payloads.insert(grid.cells.clone());
                    }
                }
            }
        }
    }

    pub(crate) fn new(tree: DetachedVoxelBody, impulse: Vec3, world_seed: u64) -> Self {
        Self::build(tree, impulse, world_seed, None)
    }
    fn build(
        tree: DetachedVoxelBody,
        impulse: Vec3,
        world_seed: u64,
        inherited_direction: Option<Vec3>,
    ) -> Self {
        Self::pack(
            tree.pivot,
            tree.module,
            tree.voxels.len(),
            tree.voxels.iter().copied(),
            None,
            impulse,
            world_seed,
            inherited_direction,
        )
    }

    pub(crate) fn from_runs(rock: frontier_world::TerrainPiece, impulse: Vec3) -> Self {
        Self::pack(
            rock.pivot(),
            None,
            rock.len(),
            rock.cells(),
            Some(rock.runs()),
            impulse,
            0,
            None,
        )
    }

    fn pack(
        pivot: Cell,
        module: Option<(Cell, usize, u8)>,
        count: usize,
        voxels: impl Iterator<Item = PlantVoxel> + Clone,
        runs: Option<&[(Cell, i64, Material)]>,
        impulse: Vec3,
        world_seed: u64,
        inherited_direction: Option<Vec3>,
    ) -> Self {
        let edge = voxel_size() as f32;
        let local = |c: Cell| {
            IVec3::new(
                (c.x - pivot.x) as i32,
                (c.y - pivot.y) as i32,
                (c.z - pivot.z) as i32,
            )
        };
        let mut weighted = DVec3::ZERO;
        let mut mass = 0.;
        let mut radius = 0_f32;
        let mut min = IVec3::splat(i32::MAX);
        let mut max = IVec3::splat(i32::MIN);
        let mut solid = false;
        let mut accumulate = |base: Cell, top, material: Material| {
            let a = local(base);
            let b = local(Cell { y: top, ..base });
            min = min.min(a);
            max = max.max(b);
            let p = a.as_dvec3() * f64::from(edge);
            let q = b.as_dvec3() * f64::from(edge);
            solid |= material.is_blocking();
            let weight = density(material) * (top - base.y + 1) as f64;
            weighted += (p + q) * (weight * 0.5);
            mass += weight;
            radius = radius.max(p.length().max(q.length()) as f32);
        };
        if let Some(runs) = runs {
            for &(base, top, material) in runs {
                accumulate(base, top, material);
            }
        } else {
            for v in voxels.clone() {
                accumulate(v.cell, v.cell.y, v.material);
            }
        }
        let center_local = (weighted / mass).as_vec3();
        let lean = center_local * Vec3::new(1., 0., 1.);
        let hit = (impulse * Vec3::new(1., 0., 1.)).normalize_or_zero();
        let tall_tree =
            module.is_some_and(|(_, kind, _)| frontier_world::module_flora::is_mature_tree(kind));
        let direction = if tall_tree {
            lean + hit * (2. * edge)
        } else {
            (-center_local)
                .cross(impulse)
                .cross(Vec3::Y)
                .try_normalize()
                .unwrap_or(lean)
        }
        .try_normalize()
        .unwrap_or(Vec3::X);
        let direction = inherited_direction.unwrap_or(direction);
        let axis = Vec3::Y.cross(direction);
        // The terrain worker emits disjoint intervals. Equal material and
        // exact volume prove a filled box. Other blocking terrain can still
        // share repeated bricks after comparing their full material payload.
        let filled = runs.and_then(|runs| {
            let material = runs.first()?.2;
            let volume = (max.as_i64vec3() - min.as_i64vec3() + glam::I64Vec3::ONE)
                .to_array()
                .into_iter()
                .try_fold(1usize, |v, n| v.checked_mul(n as usize));
            (count >= 16384 && volume == Some(count) && runs.iter().all(|r| r.2 == material))
                .then_some(material)
        });
        let stone: Option<Arc<[rock_runs::Span]>> = runs
            .filter(|r| {
                (rock_runs::MIN_CELLS..=rock_runs::MAX_CELLS).contains(&count)
                    && min.abs().max(max.abs()).max_element() as u32 <= rock_runs::MAX_COORD
                    && r.len() <= (count / 4).min(rock_runs::MAX_SPANS)
                    && r.iter().all(|r| r.2.is_blocking())
            })
            .map(|r| {
                let mut spans: Vec<_> = r
                    .iter()
                    .map(|&(base, top, material)| {
                        let p = local(base);
                        rock_runs::Span {
                            material,
                            x: p.x,
                            z: p.z,
                            low: p.y,
                            high: (top - pivot.y) as i32,
                        }
                    })
                    .collect();
                spans.sort_unstable_by_key(rock_runs::Span::key);
                spans.into()
            });
        static COLORS: std::sync::OnceLock<[u32; Material::ALL.len()]> = std::sync::OnceLock::new();
        let native_colors =
            COLORS.get_or_init(|| Material::ALL.map(|m| linear_rgb(m.color()).packed() & 0xffffff));
        let words = Material::ALL.map(|m| native_colors[m as usize] | ((m as u32) << 24));
        let mut layout = geometry::PackedBuilder::new(min, max, count);
        if filled.is_some() {
            for x in (min.x >> 4)..=(max.x >> 4) {
                for y in (min.y >> 4)..=(max.y >> 4) {
                    for z in (min.z >> 4)..=(max.z >> 4) {
                        let p = IVec3::new(x, y, z) * 16;
                        layout.include(p.max(min));
                        layout.include((p + IVec3::splat(15)).min(max));
                    }
                }
            }
        } else if stone.is_some() {
            // The repeated-section builder computes its own exact bounds.
        } else if let Some(runs) = runs {
            // Each occupied brick needs only the extrema of its intersection.
            for &(base, top, _) in runs {
                let mut p = local(base);
                let last = local(Cell { y: top, ..base }).y;
                loop {
                    let end = (p.y | 15).min(last);
                    layout.include_vertical(p, end);
                    if end == last {
                        break;
                    }
                    p.y = end + 1;
                }
            }
        } else {
            for v in voxels.clone() {
                layout.include(local(v.cell));
            }
        }
        let (mut grids, addresses) = if let Some(spans) = stone.as_ref().filter(|_| filled.is_none()) {
            stone_bricks::pack(spans, &words, edge)
        } else if stone.is_some() {
            layout.allocate_blocks(edge, Some((words[filled.unwrap() as usize], true)))
        } else {
            layout.allocate(edge)
        };
        // The sampling bins span at most fourteen per axis for any body radius.
        let band = (radius / 7.).max(edge * 4.);
        let bin = |p: Vec3| (p / band).floor().as_ivec3();
        let bin_min = bin(min.as_vec3() * edge);
        let dims = bin(max.as_vec3() * edge) - bin_min + IVec3::ONE;
        let mut boundary = vec![[None::<(f32, Vec3)>; 8]; (dims.x * dims.y * dims.z) as usize];
        let signs: [Vec3; 8] = std::array::from_fn(|i| {
            Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32) * 2. - Vec3::ONE
        });
        let seed = relief_seed(world_seed);
        let module = module.map(|(root, kind, rotation)| {
            (
                PlantRecord {
                    species: Species::Rowan,
                    root,
                    variant: 0,
                    seed: 0,
                    rotation,
                },
                kind,
            )
        });
        let mut center_radius_sq = 0f32;
        if let Some(m) = filled {
            let word = (native_colors[m as usize] & 0xffffff) | ((m as u32) << 24);
            grids.cells.fill(word);
            // In a filled bin each directional extremum must be a corner.
            // Use exactly the same f32 bin boundaries as the general path.
            let ranges: [Vec<[f32; 2]>; 3] = std::array::from_fn(|a| {
                let mut r = vec![[f32::INFINITY, f32::NEG_INFINITY]; dims[a] as usize];
                for i in min[a]..=max[a] {
                    let p = i as f32 * edge;
                    let j = ((p / band).floor() as i32 - bin_min[a]) as usize;
                    r[j][0] = r[j][0].min(p);
                    r[j][1] = r[j][1].max(p);
                }
                r
            });
            let mut bins = boundary.iter_mut();
            for z in &ranges[2] {
                for y in &ranges[1] {
                    for x in &ranges[0] {
                        let extents = bins.next().unwrap();
                        for i in 0..8 {
                            let p = Vec3::new(x[i & 1], y[(i >> 1) & 1], z[i >> 2]);
                            center_radius_sq =
                                center_radius_sq.max((p - center_local).length_squared());
                            extents[i] = Some((p.dot(signs[i]), p));
                        }
                    }
                }
            }
        } else if let Some(spans) = &stone {
            // Terrain geometry has already been packed by vertical section.
            // For probes the extreme on a vertical run in a sampling bin
            // is always one of its two endpoints.
            let mut ends = vec![0; (max.y - min.y + 1) as usize];
            let mut last = max.y;
            for y in (min.y..=max.y).rev() {
                if (y as f32 * edge / band).floor() != (last as f32 * edge / band).floor() {
                    last = y;
                }
                ends[(y - min.y) as usize] = last;
            }
            // Identical vertical intervals in one (x,z) sampling bin
            // have their eight extrema on its first or last occupied z.
            let same_band = |a: &rock_runs::Span, b: &rock_runs::Span| {
                a.x == b.x && a.low == b.low && a.high == b.high
                    && (a.z as f32 * edge / band).floor() == (b.z as f32 * edge / band).floor()
            };
            for s in spans.chunk_by(same_band).flat_map(|row| {
                std::iter::once(&row[0]).chain((row.len() > 1).then(|| row.last().unwrap()))
            }) {
                let mut y = s.low;
                while y <= s.high {
                    let top = s.high.min(ends[(y - min.y) as usize]);
                    let lo = IVec3::new(s.x, y, s.z).as_vec3() * edge;
                    let b = bin(lo) - bin_min;
                    let extents = &mut boundary[(b.x + dims.x * (b.y + dims.y * b.z)) as usize];
                    let hi = lo.with_y(top as f32 * edge);
                    for p in [lo, hi] {
                        center_radius_sq =
                            center_radius_sq.max((p - center_local).length_squared());
                    }
                    for (slot, sign) in extents.iter_mut().zip(signs) {
                        let p = if sign.y > 0. { hi } else { lo };
                        let score = p.dot(sign);
                        if slot.is_none_or(|(best, _)| score > best) {
                            *slot = Some((score, p));
                        }
                    }
                    y = top + 1;
                }
            }
        } else {
            let cells = &mut grids.cells[..];
            for v in voxels.clone() {
                let cell = local(v.cell);
                let p = cell.as_vec3() * edge;
                let arm = p - center_local;
                center_radius_sq = center_radius_sq.max(arm.length_squared());
                if !solid || v.material.is_blocking() {
                    let b = bin(p) - bin_min;
                    let extents = &mut boundary[(b.x + dims.x * (b.y + dims.y * b.z)) as usize];
                    for (slot, sign) in extents.iter_mut().zip(signs) {
                        let score = p.dot(sign);
                        if slot.is_none_or(|(best, _)| score > best) {
                            *slot = Some((score, p));
                        }
                    }
                }
                let color = if let Some((record, kind)) = module {
                    linear_rgb(module_pigment(v, record, kind, seed)).packed()
                } else if v.color == v.material.color() {
                    native_colors[v.material as usize]
                } else {
                    linear_rgb(v.color).packed()
                };
                let index = layout.address(&grids.grid, cell);
                cells[index] = (color & 0xffffff) | ((v.material as u32) << 24);
            }
        }
        let mut corners = Vec::new();
        for extents in boundary {
            for (point, sign) in extents.into_iter().zip(signs) {
                if let Some((_, p)) = point {
                    corners.push(p + sign * (edge * 0.498) - center_local);
                }
            }
        }
        corners.sort_unstable_by_key(|p| p.to_array().map(f32::to_bits));
        corners.dedup();
        let pair_probes = small_body_corners(&grids, center_local, count);
        let (inertia, immersion) = if let Some(spans) = &stone {
            Inertia::from_stone(spans, center_local, count)
        } else {
            Inertia::from_grids(&grids, center_local, count)
        };
        let mass = (mass * f64::from(edge).powi(3)) as f32;
        let local_box = local_box(&grids, center_local);
        // Match the center velocity to the initial spin around the cut.
        // Starting the center at rest drove the base sideways into the stump.
        let tip = axis * (0.95 / center_local.length().max(0.4).sqrt());
        Self {
            stone,
            id: next_body_id(),
            splinter: timber_chip(&grids),
            solid_box: solid_box(local_box, &pair_probes),
            local_box,
            mass,
            upload: grids.body_upload().map(Arc::new),
            grids: Arc::new(grids),
            cracks: Arc::default(),
            center_local,
            center: DVec3::from_array(pivot.center_m()) + center_local.as_dvec3(),
            radius: center_radius_sq.sqrt() + edge,
            direction,
            rotation: Quat::IDENTITY,
            angular: if tall_tree {
                tip
            } else {
                (inertia.inverse_world(Quat::IDENTITY, (-center_local).cross(impulse)) / mass)
                    .clamp_length_max(2.)
            },
            velocity: if tall_tree {
                tip.cross(center_local)
            } else {
                Vec3::ZERO
            },
            inertia,
            immersion,
            overlapping: vec![false; corners.len()],
            unprobed: unprobed_cells(&corners, &pair_probes),
            probes: corners,
            pair_probes,
            anchors: Vec::new(),
            resting: false,
            bricks: Arc::new(addresses),
            revision: None,
            contacts_revision: 0,
            contact_axes: None,
            #[cfg(test)]
            isolated_cells: Default::default(),
            timeline: Default::default(),
            clock: 0.,
        }
    }

    pub(crate) fn local_material(&self, cell: Cell) -> Option<Material> {
        let c = IVec3::new(
            i32::try_from(cell.x).ok()?,
            i32::try_from(cell.y).ok()?,
            i32::try_from(cell.z).ok()?,
        );
        self.blocking_cell(c)
    }

    #[inline]
    fn blocking_cell(&self, c: IVec3) -> Option<Material> {
        // A lone brick already checks its own bounds and any interior gaps.
        let grid = if let [only] = self.grids.grid.as_slice() {
            only
        } else {
            &self.grids.grid[*self.bricks.get(&(c >> 4))?]
        };
        let word = grid.sample(c, &self.grids.cells);
        let m = Material::ALL[(word >> 24) as usize];
        m.is_blocking().then_some(m)
    }
    fn pose_bounds(&self, pose: Pose) -> (DVec3, DVec3) {
        let [offset, half] = self.solid_box;
        let rotation = glam::Mat3::from_quat(pose.orientation);
        let center = pose.center + (rotation * offset).as_dvec3();
        let half = rotation.x_axis.abs() * half.x
            + rotation.y_axis.abs() * half.y
            + rotation.z_axis.abs() * half.z;
        (center - half.as_dvec3(), center + half.as_dvec3())
    }

    fn swept_bounds(&self, before: Pose, after: Pose) -> (DVec3, DVec3) {
        let (min_a, max_a) = self.pose_bounds(before);
        let (min_b, max_b) = self.pose_bounds(after);
        // Each occupied point follows a circular arc around the translating
        // mass center. Add its maximum deviation from the endpoint chord.
        let cosine = before.orientation.dot(after.orientation).abs().min(1.);
        let margin = DVec3::splat(f64::from(self.radius * (1. - cosine) + 0.002));
        (min_a.min(min_b) - margin, max_a.max(max_b) + margin)
    }

    fn impact_cell(&self, point: Vec3) -> Cell {
        Cell::from_meters(
            (point + self.center_local + Vec3::splat(voxel_size() as f32 * 0.5))
                .as_dvec3()
                .to_array(),
        )
    }

    pub(crate) fn visibility(&self, camera: Camera) -> (bool, bool) {
        let relative = (self.center - camera.position).as_vec3();
        let visible = relative.length_squared() <= (camera.far + self.radius).powi(2)
            && relative.dot(camera.direction()) >= -self.radius;
        (
            visible,
            relative.length_squared() <= (260. + self.radius).powi(2),
        )
    }

    // The rowing trial supplies a pivot pose from its own hydrodynamic
    // integrator. These bodies only provide immutable native render grids.
    pub(crate) fn set_model_pose(&mut self, pivot: DVec3, rotation: Quat) {
        self.center = pivot + (rotation * self.center_local).as_dvec3();
        self.rotation = rotation;
    }

    // A kinematic model supplies its owning base's twist to the same
    // swept native pick query used by moving debris.
    pub(crate) fn set_model_twist(&mut self, root: DVec3, velocity: DVec3, spin: DVec3) {
        self.velocity = (velocity + spin.cross(self.center - root)).as_vec3();
        self.angular = spin.as_vec3();
    }

    pub(crate) fn model_pose(&self) -> (DVec3, Quat) {
        let rotation = self.rotation;
        (
            self.center - (rotation * self.center_local).as_dvec3(),
            rotation,
        )
    }
    pub(crate) fn restored(&mut self, world: &World) {
        self.revision = Some(world.revision().wrapping_sub(1));
        self.refresh_axes();
    }
    #[cfg(test)]
    fn tilt(&self) -> f32 {
        (self.rotation * Vec3::Y).y.clamp(-1., 1.).acos()
    }
    pub(crate) fn native_cells(&self) -> usize {
        self.stone.as_ref().map_or_else(
            || self.grids.cells.iter().filter(|&&word| word != 0).count(),
            |spans| spans.iter().map(|s| s.len()).sum(),
        )
    }

    pub(crate) fn sleeping(&self) -> bool {
        self.resting
    }
    pub(crate) fn world_pose(&self) -> (DVec3, Quat) {
        (self.center, self.rotation)
    }

    #[cfg(test)]
    pub(crate) fn advance(&mut self, world: &World, dt: f32) {
        let mut cells = std::mem::take(&mut self.isolated_cells);
        if self.revision != Some(world.revision()) {
            cells.invalidate();
        }
        self.advance_near(world, dt, &[], 0, &mut cells, &mut Vec::new(), None, None);
        self.isolated_cells = cells;
    }

    fn advance_near(
        &mut self,
        world: &World,
        dt: f32,
        nearby: &[contacts::SolidBody<'_>],
        epoch: u64,
        cells: &mut destruction::CollisionCells,
        impacts: &mut Vec<impact::CollisionWork>,
        surface: Option<&crate::voxel_waves::Surface>,
        air: Option<crate::aircraft::Air<'_>>,
    ) {
        self.immersion.hydro.clear();
        let wave = self.resting && self.touched_by_wave(surface);
        if self.revision != Some(world.revision()) || self.contacts_revision != epoch || wave {
            if self.revision.is_none() {
                // Procedural crowns can already interlock at the instant of a
                // cut. A probe inside another plant has no entering face until
                // it first leaves that pre-existing overlap.
                let rotation = self.rotation;
                for (probe, inside) in self.probes.iter().zip(&mut self.overlapping) {
                    let c = Cell::from_meters(
                        (self.center + (rotation * *probe).as_dvec3()).to_array(),
                    );
                    *inside = cells.blocking_with(c, |p| world.blocking_material(p)).is_some();
                }
            }
            self.revision = Some(world.revision());
            self.contacts_revision = epoch;
            // The walking mask is conservative around a rotated solid. A
            // sleeping rigid body needs material beneath its actual contact,
            // even if a different corner still overlaps that canonical cell.
            let skin = DVec3::Y * 0.003;
            let rigid = |point: DVec3| nearby.iter().any(|b| b.contains(point - skin));
            let supported = self
                .anchors
                .iter()
                .all(|p| cells.blocking_with(p.cell, |c| world.blocking_material(c)).is_some() || rigid(p.world));
            let flooded = self.resting
                && (self.immersion.revision != self.revision || wave)
                && self.can_float()
                && self.submerged(world, surface).is_some_and(|(ratio, _)| ratio > 1.);
            if !supported || flooded {
                self.anchors.clear();
                self.resting = false;
            }
        }
        if self.resting {
            return;
        }
        let steps = crate::physics::steps(&mut self.timeline, dt, crate::physics::BODY, &mut self.clock, f32::INFINITY);
        for _ in 0..steps {
            if self.resting { break; }
            if let Some(air) = air.filter(|_| crate::physics::enabled()) {
                let [offset, half] = self.local_box;
                let centers = std::array::from_fn(|i| {
                    let axis = i / 2;
                    let mut c = offset;
                    c[axis] += if i % 2 == 0 { half[axis] } else { -half[axis] };
                    c
                });
                air.drag(
                    crate::medium::Water { world, surface }, self.center, self.rotation,
                    crate::physics::air::Projection {
                        size: half * 2., centers, mass: self.mass,
                        inverse: self.inertia.world_inverse(Quat::IDENTITY).as_mat3() * self.mass.recip(),
                        max_area: self.immersion.volume / voxel_size() as f32,
                    }, &mut self.velocity, &mut self.angular, STEP,
                );
            }
            self.apply_water_forces(world, surface);
            let n = self.water_steps(world, surface);
            if n == 0 {
                self.tick(world, nearby, cells, impacts, STEP);
                continue;
            }
            // The input surface is immutable over this rigid tick only.
            let mut cache = hydrodynamics::DepthCache::new();
            let dt = STEP / n as f32;
            for _ in 0..n {
                self.apply_pressure(world, surface, dt, &mut cache);
                self.tick(world, nearby, cells, impacts, dt);
                if self.resting || !self.anchors.is_empty() { break; }
            }
        }
    }

    // The support is stationary. Its reaction cannot add work. Scale
    // translation and spin together so the pivot's velocity stays zero.
    fn limit_pivot_work(&mut self, initial: f32, height: f64) {
        let drop = (height - self.center.y) as f32;
        let available = (initial + self.mass * destruction::GRAVITY * drop).max(0.);
        let energy = self.kinetic_energy();
        if energy > available {
            let scale = (available / energy).sqrt();
            self.velocity *= scale;
            self.angular *= scale;
        }
    }

    fn kinetic_energy(&self) -> f32 {
        let angular = self.angular.as_dvec3();
        let spin = angular.dot(self.inertia.world(self.rotation) * angular);
        0.5 * self.mass * (self.velocity.length_squared() + spin as f32)
    }

    fn can_float(&self) -> bool {
        // Before the first immersion, use the bounding volume as an upper
        // bound so that dense hollow objects still wake on rising water.
        self.local_box[1].element_product() * 8. * density(Material::Water) as f32 > self.mass
    }

    pub(crate) fn needs_chip_step(
        &self,
        revision: u64,
        surface: Option<&crate::voxel_waves::Surface>,
    ) -> bool {
        self.splinter
            && (!self.resting || self.revision != Some(revision) || self.touched_by_wave(surface))
    }

    fn touched_by_wave(&self, surface: Option<&crate::voxel_waves::Surface>) -> bool {
        surface.is_some_and(|water| {
            let r = DVec3::splat(self.radius as f64);
            self.can_float()
                && water.touches(
                    Cell::from_meters((self.center - r).to_array()),
                    Cell::from_meters((self.center + r).to_array()),
                )
        })
    }

    fn submerged(&mut self, world: &World, surface: Option<&crate::voxel_waves::Surface>) -> Option<(f32, Vec3)> {
        let mut offset = Vec3::ZERO;
        let mut wet = 0;
        let water = &mut self.immersion;
        let current = water.revision == Some(world.revision());
        water.revision = Some(world.revision());
        for (i, &p) in water.samples.iter().enumerate() {
            let arm = self.rotation * p;
            let cell = Cell::from_meters((self.center + arm.as_dvec3()).to_array());
            if !current || water.cache[i].0 != cell {
                water.cache[i] = (cell, world.contains_water(cell));
            }
            // The cache holds only static occupancy. Crests and troughs
            // change without incrementing the terrain revision.
            if surface.and_then(|s| s.occupancy(cell)).unwrap_or(water.cache[i].1) {
                offset += arm;
                wet += 1;
            }
        }
        if wet == 0 {
            return None;
        }
        let sample_volume = water.volume / water.samples.len() as f32;
        let pockets = water.pockets.get_or_insert_with(|| {
            let count = (water.volume / (voxel_size() as f32).powi(3)).round() as usize;
            displacement::Pockets::build(&self.grids, self.center_local, count)
        });
        let (air, moment) = pockets.displaced(self.center, self.rotation, |c| {
            surface.and_then(|s| s.occupancy(c)).unwrap_or_else(|| world.contains_water(c))
        });
        let volume = sample_volume * wet as f32 + air;
        let ratio = density(Material::Water) as f32 * volume / self.mass;
        Some((ratio, (offset * sample_volume + moment) / volume))
    }

    fn apply_water_forces(&mut self, world: &World, surface: Option<&crate::voxel_waves::Surface>) {
        let Some((ratio, arm)) = self.submerged(world, surface) else {
            return;
        };
        let lift = Vec3::Y * (destruction::GRAVITY * STEP * ratio);
        // Exponential damping cannot reverse momentum on a long step.
        let decay = (-3.0 * ratio * STEP).exp();
        if ratio > 1.0 {
            self.anchors.clear();
        }
        if self.anchors.is_empty() {
            if crate::physics::enabled() {
                // Damp in the incident water frame. Return only the impulse
                // from drag to the surface, never a static buoyancy force.
                let point = self.center + arm.as_dvec3();
                let current = crate::medium::Water { world, surface }
                    .incident(point, f64::from(self.radius) + 0.125);
                let dv = (current - self.velocity) * (1. - decay);
                self.immersion.hydro.record_drag(point, -dv * self.mass);
                self.velocity += dv + lift;
            } else {
                self.velocity = self.velocity * decay + lift;
            }
            self.angular =
                self.angular * decay + self.inertia.inverse_world(self.rotation, arm.cross(lift));
        } else {
            self.angular *= decay;
        }
    }

    fn settle_on_supports(&mut self) {
        self.resting = true;
        self.refresh_axes();
        self.velocity = Vec3::ZERO;
        self.angular = Vec3::ZERO;
        self.timeline = Default::default();
        self.clock = 0.;
    }

    // A narrow support can fit between the extremal probes of a bin at
    // any speed. Append missing cells after the original probes so that
    // equal-time contacts keep their original order.
    fn extra_contact_corners(
        &self,
        world: &World,
        cells: &mut destruction::CollisionCells,
    ) -> Vec<Vec3> {
        let mut mask = self.unprobed;
        let mut extra = Vec::with_capacity(mask.count_ones() as usize * 8);
        while mask != 0 {
            let start = mask.trailing_zeros() as usize * 8;
            mask &= mask - 1;
            for &p in &self.pair_probes[start..start + 8] {
                // As for the regular probes, an existing overlap at a cut
                // has no entering face. Do not turn it into a new impact.
                let start = self.center + (self.rotation * p).as_dvec3();
                let c = Cell::from_meters(start.to_array());
                if cells.blocking_with(c, |c| world.blocking_material(c)).is_none() {
                    extra.push(p);
                }
            }
        }
        extra
    }

    fn tick(
        &mut self,
        world: &World,
        nearby: &[contacts::SolidBody<'_>],
        cells: &mut destruction::CollisionCells,
        impacts: &mut Vec<impact::CollisionWork>,
        dt: f32,
    ) {
        let rotation = self.rotation;
        let pinned_energy =
            (!self.anchors.is_empty() && crate::physics::enabled()).then(|| self.kinetic_energy());
        let (next_rotation, next_center) = self.predict_for(dt);
        if self.resting {
            return;
        }
        let pinned_energy = pinned_energy.filter(|_| !self.anchors.is_empty());
        let before = Pose {
            orientation: rotation,
            center: self.center,
        };
        let after = Pose {
            orientation: next_rotation,
            center: next_center,
        };
        let swept = (!nearby.is_empty()).then(|| self.swept_bounds(before, after));
        let extra = self.extra_contact_corners(world, cells);
        let overlapping = &mut self.overlapping;
        for (inside, p) in overlapping.iter_mut().zip(&self.probes) {
            if *inside {
                let cell = Cell::from_meters((self.center + (rotation * *p).as_dvec3()).to_array());
                *inside = cells.blocking_with(cell, |p| world.blocking_material(p)).is_some();
            }
        }
        let probes = || {
            self.probes
                .iter()
                .copied()
                .zip(overlapping.iter())
                .filter_map(|(p, &inside)| (!inside).then_some((0, p)))
                .chain(extra.iter().copied().map(|p| (0, p)))
        };
        let segments = rigid_rotation::arc_segments(rotation, next_rotation, self.radius);
        let mut hit = contacts::sampled_sweep::<true>(before, after, segments, probes(), |cell| {
            cells.blocking_with(cell, |c| world.blocking_material(c))
        });
        let mut target = None;
        for body in nearby {
            if !body.overlaps(swept.unwrap()) {
                continue;
            }
            if let Some(contact) = body.sweep(before, after, segments, probes()) {
                if hit.is_none_or(|old| contact.fraction < old.fraction) {
                    hit = Some(contact);
                    target = Some(body);
                }
            }
        }
        let placed = self.placement_contact(world, before, after, hit);
        if let Some(contact) = &placed {
            hit = Some(contact.hit);
            target = None;
        }
        let Some(hit) = hit else {
            self.rotation = next_rotation;
            self.center = next_center;
            if let Some(start) = pinned_energy {
                self.limit_pivot_work(start, before.center.y);
            }
            return;
        };
        if hit.fraction < 0.05 && self.grids.cells.len() > 20_000 {
            static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *TRACE
                .get_or_init(|| std::env::var("FRONTIER_CONTACT_TRACE").is_ok_and(|v| v == "1"))
            {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static SAMPLES: AtomicUsize = AtomicUsize::new(0);
                let i = SAMPLES.fetch_add(1, Ordering::Relaxed);
                if i < 8192 && i % 16 == 0 {
                    eprintln!("support_trace id={} source={} anchors={} toi={:.3} inside={} normal={:.3?} vy={:.3} spin={:.3}",
                        self.id, target.map_or(0, |s| s.body_id()), self.anchors.len(),
                        hit.fraction, hit.hit.normal == [0; 3], hit.normal, self.velocity.y,
                        self.angular.length());
                }
            }
        }
        self.rotation = rotation
            .slerp(next_rotation, hit.fraction as f32)
            .normalize();
        self.angular = self.spin_at(next_rotation, self.rotation);
        self.center = self.center.lerp(next_center, hit.fraction) + hit.normal.as_dvec3() * 0.001;
        if let Some(start) = pinned_energy {
            // The contact truncated this rotation. Gravity did not supply
            // the full predicted torque along the discarded part of the arc.
            self.limit_pivot_work(start, before.center.y);
        } else if crate::physics::enabled() {
            // A landing rewinds free flight just like a wall or pair
            // contact. Lost time must not bank gravity in the new pivot.
            self.velocity = self.velocity_at_drop(self.center.y - next_center.y, dt);
        }
        let r = self.rotation * hit.local;
        let closing_speed = -(self.velocity + self.angular.cross(r))
            .dot(hit.normal)
            .min(0.);
        let side = hit.normal.y < 0.45;
        if side && crate::physics::enabled() {
            self.strike_side(hit, target, impacts);
            return;
        }
        let mut landing = None;
        if side || impact::CollisionWork::active(closing_speed, self.mass * closing_speed) {
            let lever = r.cross(hit.normal);
            let change = self.inertia.inverse_world(self.rotation, lever);
            let impulse = closing_speed / (1. + lever.dot(change));
            let magnitude = self.mass * impulse;
            if impact::CollisionWork::active(closing_speed, magnitude) {
                let target = if let Some(other) = target {
                    impact::Surface::Body(other.impact_site(hit))
                } else {
                    impact::Surface::Terrain(hit)
                };
                let work = impact::CollisionWork::new(
                    impact::BodySite::at(self, self.impact_cell(hit.local), hit.point),
                    target,
                    hit.normal * magnitude,
                    closing_speed,
                    self.radius * 2.,
                );
                if side {
                    impacts.push(work);
                } else {
                    landing = Some((work, self.kinetic_energy()));
                }
            }
            if side {
                self.velocity += hit.normal * impulse;
                self.angular += change * impulse;
                self.anchors.clear();
                return;
            }
        }
        let mut candidates = Vec::new();
        if let Some(contact) = placed {
            self.placement_supports(contact, &mut candidates);
        }
        let exposed = self.probes.iter().zip(&self.overlapping)
            .filter_map(|(&p, &inside)| (!inside).then_some(p));
        for local in exposed.chain(extra) {
            let point = self.center + (self.rotation * local).as_dvec3();
            let below = point - DVec3::Y * 0.003;
            let above = point + DVec3::Y * 0.003;
            let cell = Cell::from_meters(below.to_array());
            let mut solid = |p: DVec3| {
                let c = Cell::from_meters(p.to_array());
                cells
                    .blocking_with(c, |p| world.blocking_material(p))
                    .is_some()
                    || nearby.iter().any(|b| b.contains(p))
            };
            if solid(below) && !solid(above) {
                candidates.push(Support {
                    world: point,
                    local,
                    cell,
                });
            }
        }
        // An initial overlap has no entering face. A buried probe may
        // provide a temporary pivot if there are no other contacts, but
        // cannot turn a real supporting edge into a false sleep polygon.
        // Exposed contacts from this probe are already in candidates.
        if candidates.is_empty() || hit.hit.normal != [0; 3] || !crate::physics::enabled() {
            candidates.push(Support {
                world: self.center + r.as_dvec3(),
                local: hit.local,
                cell: hit.hit.cell,
            });
        }
        let (anchors, stable) = rigid_rotation::support_manifold(&mut candidates, self.center);
        self.anchors = anchors;
        if stable {
            // A supporting face cancels closing and overturning motion. Its
            // normal impulse bounds the friction that can stop translation
            // and torsion within that contact patch.
            let n = hit.normal;
            let tangent = self.velocity - n * self.velocity.dot(n);
            let twist = self.supported_twist(n);
            let contact_radius = self
                .anchors
                .iter()
                .map(|p| {
                    let r = (p.world - self.center).as_vec3();
                    (r - n * r.dot(n)).length()
                })
                .fold(0f32, f32::max);
            let speed = tangent.length() + twist.abs() * contact_radius;
            let closing = -(self.velocity + self.angular.cross(r)).dot(n).min(0.);
            let available = 0.65 * closing;
            if speed > available + 0.015 {
                let retained = 1. - available / speed;
                self.velocity = tangent * retained;
                self.angular = n * (twist * retained);
                self.anchors.clear();
            } else {
                if self.grids.cells.len() > 20_000
                    && std::env::var("FRONTIER_CONTACT_TRACE").is_ok_and(|v| v == "1")
                {
                    let bearings = self.anchors.iter().map(|s| {
                        let under = s.world - DVec3::Y * 0.003;
                        let material = world.blocking_material(Cell::from_meters(under.to_array()));
                        let body = nearby.iter().find(|b| b.contains(under)).map(|b| b.body_id());
                        (s.world, material, body)
                    }).collect::<Vec<_>>();
                    eprintln!("support_sleep id={} center={:?} bearings={bearings:?}", self.id, self.center);
                }
                self.settle_on_supports();
            }
        } else {
            self.pin();
        }
        if let Some((work, before)) = landing {
            if let Some(work) = work.limit_work(before - self.kinetic_energy()) {
                impacts.push(work);
            }
        }
    }
}

// The walking controller sweeps canonical, axis-aligned cells. Test their
// overlap with the real rotated solid voxels using separating axes. Broad phase
// selection and axis preparation happen once per player step near a resting body.
pub(crate) struct BodyCollider<'a> {
    tree: &'a FallingBody,
    axes: &'a ColliderAxes,
}

#[derive(Clone)]
struct ColliderAxes {
    inverse: Quat,
    bound: Vec3,
    axes: [(Vec3, f32); 12],
}

impl FallingBody {
    pub(crate) fn walking_collider(&self, eye: DVec3) -> Option<BodyCollider<'_>> {
        (self.resting && eye.distance_squared(self.center) <= f64::from((self.radius + 5.).powi(2)))
            .then(|| self.collider())
    }

    fn refresh_axes(&mut self) {
        if !self.resting {
            self.contact_axes = None;
            return;
        }
        self.rebuild_axes();
    }

    // Kinematic models change orientation without ever going to sleep.
    // Keep the same oriented-cell overlap test as the settled walker.
    pub(crate) fn model_collider(&mut self) -> BodyCollider<'_> {
        self.rebuild_axes();
        self.collider()
    }

    fn rebuild_axes(&mut self) {
        self.contact_axes = Some(self.collider_axes());
    }

    fn collider_axes(&self) -> ColliderAxes {
        let inverse = self.rotation.conjugate();
        let local = [Vec3::X, Vec3::Y, Vec3::Z];
        let world = local.map(|v| inverse * v);
        let width = |axis: Vec3| {
            (axis.abs().element_sum() + world.iter().map(|w| axis.dot(*w).abs()).sum::<f32>()) * 0.5
        };
        let bound = Vec3::from_array(local.map(width));
        let axes = std::array::from_fn(|i| {
            let a = if i < 3 {
                world[i]
            } else {
                local[(i - 3) / 3].cross(world[(i - 3) % 3])
            };
            let extent = if a.length_squared() < 1e-10 {
                f32::INFINITY
            } else {
                width(a) - 1e-5 * a.length()
            };
            (a, extent)
        });
        ColliderAxes {
            inverse,
            bound,
            axes,
        }
    }

    pub(crate) fn collider(&self) -> BodyCollider<'_> {
        BodyCollider {
            tree: self,
            axes: self
                .contact_axes
                .as_ref()
                .expect("settled body has collision axes"),
        }
    }
}

impl BodyCollider<'_> {
    pub(crate) fn material(&self, cell: Cell) -> Option<Material> {
        self.material_at(DVec3::from_array(cell.center_m()), voxel_size() as f32)
    }

    #[inline]
    fn material_at(&self, point: DVec3, edge: f32) -> Option<Material> {
        let offset = (point - self.tree.center).as_vec3();
        if offset.length_squared() > (self.tree.radius + edge).powi(2) {
            return None;
        }
        let p = (self.axes.inverse * offset + self.tree.center_local) / edge;
        let lo = (p - self.axes.bound + Vec3::splat(1e-5)).ceil().as_ivec3();
        let hi = (p + self.axes.bound - Vec3::splat(1e-5)).floor().as_ivec3();
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                for x in lo.x..=hi.x {
                    let c = IVec3::new(x, y, z);
                    let Some(material) = self.tree.blocking_cell(c) else {
                        continue;
                    };
                    let delta = c.as_vec3() - p;
                    if self.axes.axes.iter().all(|(a, w)| delta.dot(*a).abs() < *w) {
                        return Some(material);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_rises_and_replays_from_a_submerged_checkpoint() {
        let mut world = World::new(7);
        let pivot = Cell {
            x: 10,
            y: 900,
            z: 10,
        };
        world.set_fluid_occupancy((0..16).flat_map(|x| {
            (-20..=8).map(move |y| {
                (
                    Cell {
                        x: pivot.x + x,
                        y: pivot.y + y,
                        ..pivot
                    },
                    true,
                )
            })
        }));
        let mut log = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: (0..16)
                    .map(|x| PlantVoxel {
                        cell: Cell {
                            x: pivot.x + x,
                            ..pivot
                        },
                        material: Material::Wood,
                        color: Material::Wood.color(),
                    })
                    .collect(),
            },
            Vec3::ZERO,
            7,
        );
        let start = log.center;
        log.resting = true;
        for _ in 0..15 {
            log.advance(&world, STEP);
        }
        assert!(log.center.y > start.y);
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, std::slice::from_ref(&log), std::iter::empty());
        let mut restored = checkpoint::read(&bytes).unwrap().0.bodies.pop().unwrap();
        for _ in 0..300 {
            log.advance(&world, STEP);
            restored.advance(&world, STEP);
        }
        assert_eq!(restored.center, log.center);
        assert_eq!(restored.velocity, log.velocity);
        assert!((log.center.y - start.y - 8.5 * voxel_size()).abs() < voxel_size());
    }

    #[test]
    fn a_loose_stone_crosses_canonical_water_until_solid_bed_contact() {
        let mut world = World::new(7);
        let pivot = Cell {
            x: -88,
            y: 730,
            z: 31,
        };
        let bed = Cell {
            y: pivot.y - 15,
            ..pivot
        };
        world.set(bed, Material::Stone);
        world.set_fluid_occupancy((bed.y + 1..pivot.y - 2).map(|y| (Cell { y, ..pivot }, true)));
        assert_eq!(
            world.material(Cell {
                y: bed.y + 8,
                ..bed
            }),
            Material::Water
        );
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
                module: None,
            },
            Vec3::ZERO,
            7,
        );
        let mut submerged_while_falling = false;
        for _ in 0..140 {
            body.advance(&world, STEP);
            submerged_while_falling |= !body.resting
                && world.material(Cell::from_meters(body.center.to_array())) == Material::Water;
        }
        assert!(submerged_while_falling && body.resting);
        assert_eq!(body.anchors[0].cell, bed);
        assert!(
            (body.center.y
                - DVec3::from_array(
                    Cell {
                        y: bed.y + 1,
                        ..bed
                    }
                    .center_m()
                )
                .y)
                .abs()
                < 0.003
        );
    }
    #[test]
    fn loose_voxel_slides_down_a_wall_to_the_ground() {
        let pivot = Cell {
            x: -20,
            y: 530,
            z: 19,
        };
        let floor = pivot.y - 24;
        let mut world = World::new(7);
        world.set_batch((floor..=pivot.y + 4).map(|y| {
            (
                Cell {
                    x: pivot.x + 4,
                    y,
                    ..pivot
                },
                Material::Stone,
            )
        }));
        world.set_batch((-20..=20).map(|i| {
            (
                Cell {
                    x: pivot.x + i,
                    y: floor,
                    ..pivot
                },
                Material::Stone,
            )
        }));
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Soil,
                    color: Material::Soil.color(),
                }],
            },
            Vec3::ZERO,
            7,
        );
        body.velocity.x = 1.;
        for _ in 0..500 {
            body.advance(&world, STEP);
        }
        assert!(body.resting);
        assert!(body.center.y < (floor + 3) as f64 * voxel_size());
    }

    #[test]
    fn unsupported_stone_drops_level_and_stops_the_walker() {
        let pivot = Cell {
            x: -26,
            y: 536,
            z: 19,
        };
        let mut world = World::new(7);
        let floor = Cell {
            y: pivot.y - 14,
            ..pivot
        };
        world.set(floor, Material::Wood);
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material: Material::Stone,
                    color: Material::Stone.color(),
                }],
            },
            Vec3::Y,
            7,
        );
        for _ in 0..300 {
            body.advance(&world, STEP);
        }
        assert!(body.resting);
        assert_eq!(body.tilt(), 0.);
        let cell = Cell {
            y: floor.y + 1,
            ..floor
        };
        let collider = body.walking_collider(body.center).unwrap();
        assert_eq!(collider.material(cell), Some(Material::Stone));
        assert_eq!(
            collider.material(Cell {
                x: cell.x + 1,
                ..cell
            }),
            None
        );
        assert!(body
            .walking_collider(body.center + DVec3::X * 100.)
            .is_none());
        let mut walker = crate::walking::WalkingCamera::default();
        let mut eye = DVec3::from_array(cell.center_m()) + DVec3::Y * 2.5;
        for _ in 0..120 {
            eye = DVec3::from_array(walker.advance_presented_sampled(
                eye.to_array(),
                [0.; 2],
                false,
                1. / 60.,
                false,
                |c| {
                    collider
                        .material(c)
                        .unwrap_or_else(|| world.blocking_material(c))
                },
            ));
        }
        let feet = eye.y - crate::walking::EYE_HEIGHT;
        // The walker sweeps the world lattice conservatively around rotated blocks.
        assert!(
            feet >= (cell.y + 1) as f64 * voxel_size() - 0.001
                && feet < (cell.y + 2) as f64 * voxel_size() + 0.001
        );
    }

    #[test]
    fn detached_tree_keeps_native_cells_and_topples_onto_support() {
        let mut world = World::new(7);
        let pivot = Cell {
            x: -12,
            y: 516,
            z: 17,
        };
        let voxels: Vec<_> = (0..64)
            .map(|y| PlantVoxel {
                cell: Cell {
                    y: pivot.y + y,
                    ..pivot
                },
                material: Material::Wood,
                color: [0.222, 0.138, 0.092],
            })
            .chain((-4..5).map(|z| PlantVoxel {
                cell: Cell {
                    x: pivot.x + 1,
                    y: pivot.y + 60,
                    z: pivot.z + z,
                },
                material: Material::Leaf,
                color: [0.065, 0.18, 0.035],
            }))
            .collect();
        let colors: Vec<_> = voxels
            .iter()
            .map(|v| (linear_rgb(v.color).packed() & 0xffffff) | (v.material as u32) << 24)
            .collect();
        let mut tree = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                voxels,
                module: None,
            },
            -Vec3::X * 8.,
            7,
        );
        let packed: Vec<_> = tree
            .grids
            .cells
            .iter()
            .copied()
            .filter(|&v| v != 0)
            .collect();
        for color in [colors[0], colors[64]] {
            assert_eq!(
                packed.iter().filter(|&&c| c == color).count(),
                colors.iter().filter(|&&c| c == color).count()
            );
        }
        assert_eq!(packed.len(), colors.len());

        // A two-cell gap over a high, level platform exercises both free
        // fall and a changing contact as the trunk tips onto its side.
        world.set_batch((-75..=75).flat_map(|x| {
            (-8..=8).map(move |z| {
                (
                    Cell {
                        x: pivot.x + x,
                        y: pivot.y - 3,
                        z: pivot.z + z,
                    },
                    Material::Stone,
                )
            })
        }));
        let start = tree.center;
        for _ in 0..15 {
            tree.advance(&world, STEP);
        }
        assert!(tree.center.y < start.y);
        for _ in 0..1200 {
            tree.advance(&world, STEP);
        }
        assert!(
            tree.tilt() > 1.15 && tree.tilt() < 1.8,
            "pitch {} radians",
            tree.tilt()
        );
        assert!(
            tree.resting,
            "pitch {} spin {}",
            tree.tilt(),
            tree.angular.length()
        );
        let rotation = tree.rotation;
        let occupied = |local: IVec3| {
            let p = tree.center
                + (rotation * (local.as_vec3() * voxel_size() as f32 - tree.center_local))
                    .as_dvec3();
            Cell::from_meters(p.to_array())
        };
        let collider = tree.walking_collider(tree.center).unwrap();
        assert_eq!(
            collider.material(occupied(IVec3::new(0, 32, 0))),
            Some(Material::Wood)
        );
        assert_eq!(collider.material(occupied(IVec3::new(1, 60, 4))), None);
        let settled = tree.center;
        for _ in 0..20 {
            tree.advance(&world, STEP);
        }
        assert_eq!(tree.center, settled);
    }
}

#[cfg(test)]
#[path = "falling_body_replay.rs"]
mod replay;

#[cfg(test)]
#[path = "falling_crater_replay.rs"]
pub(crate) mod crater_replay;

#[cfg(test)]
#[path = "falling_scale_replay.rs"]
mod scale_replay;

#[cfg(test)]
#[path = "falling_water_replay.rs"]
mod water_replay;
