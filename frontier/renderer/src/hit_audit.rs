//! Additional evidence for `./eval visual --hits`. Keep the public hit
//! record byte-identical across scheduling and traversal experiments.
//! Check sampled endpoints and independently visit native cells in front
//! of a smaller set of hits. These checks never run during gameplay.
use frontier_world::{highlands, Cell, Material, World};
use serde_json::{json, Value};

const SHOOT: i32 = 1 << 29;
const RAY_COUNT: usize = 64;

pub(super) fn extra_bytes(audit: bool, paged: bool) -> u64 {
    if audit && !paged { (RAY_COUNT * 16) as u64 } else { 0 }
}

/// Use the GPU's Q22 direction and Q19 eye but the CPU's independent
/// one-cell DDA, including face order at simultaneous crossings. Include
/// leaves and shoots, which do not always block collision. Wave surfaces
/// have a separate time-dependent visibility rule.
pub(super) fn walk(
    data: &[[u32; 6]],
    directions: &[[i32; 4]],
    key: super::HitKey,
    size: [u32; 2],
    world: &World,
) -> super::Result<Value> {
    use frontier_world::{raycast_cells, voxel_size};
    let pitch = voxel_size();
    let eye = key.native;
    let origin = std::array::from_fn(|i| {
        let datum = if i == 1 { highlands::DATUM } else { 0 };
        (f64::from(eye.cell[i] + datum) + f64::from(eye.phase[i]) / 524288.) * pitch
    });
    let far = f64::from(key.projection[0][3]);
    let stride = data.len().div_ceil(RAY_COUNT);
    let mut complete = 0;
    let mut prefixes = 0;
    let mut cells = 0;
    let mut mismatches = 0;
    let mut examples = Vec::new();
    let mut long_ray = true;
    for slot in 0..data.len().div_ceil(stride) {
        let [x, y, z, pixel] = directions[slot];
        let base = slot * stride;
        let offset = (slot as u32).wrapping_add(world.seed() as u32)
            .wrapping_mul(0x9e3779b9) as usize % stride.min(data.len() - base);
        if pixel as usize != base + offset || [x, y, z] == [0; 3] {
            return Err(format!("Missing ray direction in audit slot {slot}").into());
        }
        let row = data[pixel as usize];
        if row[5] == 2 { continue; }
        let target = (row[5] == 1).then_some(Cell {
            x: i64::from(row[0] as i32),
            y: i64::from(row[1] as i32) + i64::from(highlands::DATUM),
            z: i64::from(row[2] as i32),
        });
        // Bound capture cost. Follow one distant solid in full and check
        // the first 24 m on other long rays, including apparent sky.
        let close = target.is_some_and(|c| {
            let v = [c.x, c.y, c.z];
            (0..3).map(|j| ((v[j] as f64 + 0.5) * pitch - origin[j]).powi(2))
                .sum::<f64>() <= (24. - pitch).powi(2)
        });
        let full = far <= 24. || close || (target.is_some() && long_ray);
        if full && !close && target.is_some() { long_ray = false; }
        // A final cell exactly on the far clip may round either way in
        // f32. Allow 1/64 of a cell there, without relaxing hit identity.
        let limit = if full {
            far + if target.is_some() { pitch / 64. } else { -pitch / 64. }
        } else { 24. };
        let hit = raycast_cells(origin, [x, y, z].map(f64::from), limit, |c| {
            cells += 1;
            let m = world.material_without_fluid(c);
            (!matches!(m, Material::Air | Material::Water)).then_some(m)
        });
        let actual = hit.as_ref().map(|h| h.cell);
        let face = hit.as_ref().map_or(0, |h| {
            let [a, b, c] = h.normal;
            a + 2 * b + 3 * c
        });
        if !full && actual.is_none() {
            prefixes += 1;
            continue;
        }
        complete += 1;
        // A ray starting inside a solid has no entrance face.
        if actual != target || (face != 0 && face != row[4] as i32) {
            mismatches += 1;
            if examples.len() < 8 {
                let xyz = |c: Cell| [c.x, c.y, c.z];
                examples.push(json!({
                    "pixel":[pixel as u32 % size[0], pixel as u32 / size[0]],
                    "cpu":actual.map(xyz), "gpu":target.map(xyz), "face":[face, row[4] as i32],
                    "direction":[x,y,z], "origin":origin
                }));
            }
        }
    }
    Ok(json!({
        "complete":complete, "prefixes":prefixes, "cells":cells,
        "disagreements":mismatches, "examples":examples
    }))
}

fn agrees(world: &World, c: Cell, token: i32) -> bool {
    let occupied = world.material_without_fluid(c);
    if token < 0 {
        return !matches!(occupied, Material::Air | Material::Water) && -(occupied as i32) == token;
    }
    if world.cell_overrides(c).0.is_some() {
        return false;
    }
    let stone = highlands::material(world.seed(), c).is_blocking();
    if token == 0 {
        return stone && occupied == Material::Stone;
    }
    if stone {
        return false;
    }
    world.vegetation_voxel(c).is_some_and(|v| {
        let [r, g, b] = v.color.map(|channel| (255. * channel).round() as i32);
        let tip = token & (1 << 24) == 0;
        let kind = if tip { Material::Flower } else { Material::Leaf };
        (token & SHOOT == 0 || v.material == kind)
            && v.material == occupied
            && (token & 0xffffff) == (r | (g << 8) | (b << 16))
    })
}

#[derive(Default)]
struct Counter {
    total: u64,
    max: u32,
    capped: u32,
    histogram: Vec<u32>,
}
impl Counter {
    fn record(&mut self, v: u32, limit: u32) {
        if self.histogram.is_empty() {
            self.histogram.resize(limit as usize + 1, 0);
        }
        self.histogram[v as usize] += 1;
        self.total += u64::from(v);
        self.max = self.max.max(v);
        self.capped += u32::from(v == limit);
    }
    fn report(&self, n: usize) -> Value {
        let quantile = |thousandths: usize| {
            let target = (n * thousandths).div_ceil(1000);
            let mut sum = 0;
            self.histogram.iter().position(|&count| {
                sum += count as usize;
                sum >= target
            })
        };
        json!({
            "mean": self.total as f64 / n.max(1) as f64, "max": self.max,
            "p95":quantile(950usize), "p99":quantile(990), "p999":quantile(999),
            "at_cap":self.capped
        })
    }
}

/// How much work could a spatial cache actually share? Sort addresses
/// on the CPU after capture. These are *visible* solid endpoints, so
/// the counts exclude air probes and all occluded or offscreen pages.
pub(super) fn footprint(data: &[[u32; 6]], eye: [i32; 4]) -> Value {
    let mut pages = Vec::with_capacity(data.len());
    let mut within = [0u32; 5];
    let mut steps = [0u64; 5];
    let edges = [128u32, 512, 2048, 8192, 32768];
    for row in data {
        if row[5] & 3 != 1 { continue; }
        let mut distance = 0;
        let mut key = 0u64;
        for j in 0..3 {
            let cell = row[j] as i32;
            distance = distance.max(eye[j].abs_diff(cell));
            // At 6km a cell is at most 96,001 ticks from the eye.
            // 16 bits suffice per 8-cell page over a 12 km diameter.
            key = (key << 16) | u64::from(((cell >> 3) as u32) & 65535);
        }
        pages.push(key);
        for (j, &edge) in edges.iter().enumerate() {
            if distance < edge {
                within[j] += 1;
                steps[j] += u64::from((row[5] >> 2) & 4095);
            }
        }
    }
    pages.sort_unstable();
    let visible = pages.len();
    let mut distinct = 0;
    let mut hot = [0usize; 3];
    let mut hits = [0usize; 3];
    let thresholds = [4, 16, 64];
    for run in pages.chunk_by(|a, b| a == b) {
        distinct += 1;
        for (j, &k) in thresholds.iter().enumerate() {
            if run.len() >= k {
                hot[j] += 1;
                hits[j] += run.len();
            }
        }
    }
    json!({
        "solid_pixels":visible, "visible_half_metre_pages":distinct,
        "minimum_hits":thresholds, "pages":hot, "pixels":hits,
        "box_radius_cells":edges, "pixels_inside":within, "iterations_inside":steps
    })
}

/// Sparse visible silhouettes for locating a surprising outline in
/// world space. Return the first solid and the first exposed terrain
/// below it. A pixel above a void or water need not have either.
/// Signed vertical coordinates are relative to the Earth datum.
fn silhouettes(rows: &[[u32; 6]], width: usize) -> Value {
    if width == 0 { return Value::Null; }
    let step = width.div_ceil(128);
    let mut first = vec![false; width.div_ceil(step)];
    let mut ground = first.clone();
    let mut samples = Vec::new();
    for (y, row) in rows.chunks_exact(width).enumerate() {
        for (j, hit) in row.iter().step_by(step).enumerate() {
            if ground[j] || hit[5] != 1 { continue; }
            let terrain = hit[3] == 0;
            if !first[j] || terrain {
                let [x, h, z, ..] = hit.map(|v| v as i32);
                samples.push([i32::from(terrain), (j * step) as i32, y as i32, x, h, z]);
                first[j] = true;
                ground[j] = terrain;
            }
        }
    }
    json!({"fields":["terrain","pixel_x","pixel_y","cell_x","cell_y","cell_z"],
           "column_step":step,"samples":samples})
}

pub(super) fn inspect(
    data: &mut [[u32; 6]],
    world: Option<&World>,
    size: [u32; 2],
    paged: bool,
) -> Value {
    let mut steps = Counter::default();
    let mut ground = Counter::default();
    let mut instances = Counter::default();
    let mut support = Counter::default();
    let mut detail = Counter::default();
    let mut counts = [0u32; 4];
    let mut samples = [0u32; 4];
    let mut failures = Vec::new();
    let mut mismatches = 0;
    let stride = data.len().div_ceil(512).max(1);
    for (index, row) in data.iter_mut().enumerate() {
        let info = row[5];
        row[5] &= 3;
        if !paged {
            steps.record((info >> 2) & 4095, 4095);
            ground.record((info >> 14) & 511, 511);
            instances.record(info >> 23, 511);
            let normal = row[4];
            support.record((normal >> 4) & 16383, 16383);
            detail.record(normal >> 18, 16383);
            row[4] = (((normal << 28) as i32) >> 28) as u32;
        }
        if row[5] != 1 {
            continue;
        }
        let token = row[3] as i32;
        let group = match token {
            0 => 0,
            ..0 => 3,
            _ if token & SHOOT != 0 => 1,
            _ => 2,
        };
        counts[group] += 1;
        let Some(world) = world else { continue };
        // Stratify in screen order with an independent offset per stratum.
        // Include the first visible example even for one-voxel placements.
        let slot = (index / stride) as u32;
        let offset = slot.wrapping_mul(0x9e3779b9).rotate_left(12) as usize;
        if counts[group] > 1 && index % stride != offset % stride {
            continue;
        }
        let c = Cell {
            x: i64::from(row[0] as i32),
            y: i64::from(row[1] as i32) + i64::from(highlands::DATUM),
            z: i64::from(row[2] as i32),
        };
        samples[group] += 1;
        if !agrees(world, c, token) {
            mismatches += 1;
            if failures.len() < 8 {
                let w = size[0] as usize;
                failures.push(json!({
                    "pixel":[index % w, index / w], "cell":[c.x,c.y,c.z], "token":token,
                    "cpu":format!("{:?}", world.material_without_fluid(c))
                }));
            }
        }
    }
    let n = data.len();
    let traversal = (!paged).then(|| json!({
        "iterations":steps.report(n), "cover_queries":ground.report(n),
        "instance_queries":instances.report(n), "support_queries":support.report(n),
        "detail_entries":detail.report(n)
    }));
    json!({
        "classes":["terrain", "shoot", "atlas", "placement"],
        "visible":counts, "sampled":samples, "disagreements":mismatches,
        "examples":failures, "primary_traversal":traversal,
        "silhouettes":silhouettes(data, size[0] as usize)
    })
}

#[test]
fn highlands_camera_audit_separates_ground_from_canopy_on_the_skyline() {
    let ground = [12, (-2i32) as u32, 9, 0, 0, 1];
    let tree = [4, 10, 3, 77, 0, 1];
    let sky = [0; 6];
    let rows = [sky, tree, sky, tree, ground, ground, ground, sky];
    let report = silhouettes(&rows, 2);
    assert_eq!(report["samples"], json!([
        [0, 1, 0, 4, 10, 3],
        [1, 0, 2, 12, -2, 9],
        [1, 1, 2, 12, -2, 9]
    ]));
}

#[test]
fn highlands_camera_visible_pages_and_local_work_are_disjoint() {
    let mut rows = [[0u32; 6]; 9];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = [0, 1, 2, 7, 8, -1, -9, 128, -129][i] as u32;
        row[5] = (7 << 2) | 1;
    }
    rows[8][5] = 2;
    let r = footprint(&rows, [0; 4]);
    assert_eq!(r["solid_pixels"], 8);
    assert_eq!(r["visible_half_metre_pages"], 5);
    assert_eq!(r["pages"], json!([1,0,0]));
    assert_eq!(r["pixels"], json!([4,0,0]));
    assert_eq!(r["pixels_inside"][0], 7);
    assert_eq!(r["iterations_inside"][0], 49);
}

#[test]
fn highlands_camera_audit_detects_a_skipped_solid_and_facing() {
    let mut world = World::empty(17);
    let at = |x| Cell { x, y: i64::from(highlands::DATUM), z: 0 };
    world.replay_terrain_edits([(at(2), Material::Stone), (at(5), Material::Stone)]);
    let mut key = super::HitKey {
        native: super::NativeEye {
            cell: [0; 4],
            phase: [1 << 18, 1 << 18, 1 << 18, 0],
        },
        projection: [[0.; 4]; 3],
        peak: 0,
    };
    key.projection[0][3] = 4.;
    let direction = [[1 << 22, 0, 0, 0]];
    let check = |x: u32, face: i32, kind: u32| {
        let data = [[x, 0, 0, -(Material::Stone as i32) as u32, face as u32, kind]];
        walk(&data, &direction, key, [1, 1], &world).unwrap()
    };
    assert_eq!(check(2, -1, 1)["disagreements"], 0);
    assert_eq!(check(5, -1, 1)["disagreements"], 1);
    assert_eq!(check(2, 1, 1)["disagreements"], 1);
    assert_eq!(check(0, 0, 0)["disagreements"], 1);
    assert_eq!(check(0, 0, 2)["complete"], 0);
    assert_eq!(extra_bytes(true, false), 1024);
    assert_eq!(extra_bytes(true, true), 0);
    assert_eq!(extra_bytes(false, false), 0);
}

#[test]
fn highlands_camera_audit_counters_preserve_hit_identity() {
    let mut rows = [[0u32; 6]; 4];
    for (index, row) in rows.iter_mut().enumerate() {
        row[5] = if index == 0 { 2 } else { 1 };
        row[4] = [0, 1, (-3i32) as u32, (-2i32) as u32][index];
        row[3] = [0, 0, 1 << 29, u32::MAX][index];
    }
    let original = rows;
    for row in &mut rows {row[4] &= 15;}
    rows[1][4] |= (22 << 4) | (112 << 18);
    rows[2][4] |= (17 << 4) | (37 << 18);
    rows[1][5] |= (4095 << 2) | (17 << 14) | (3 << 23);
    rows[2][5] |= (1 << 2) | (511 << 14);
    let report = inspect(&mut rows, None, [2, 2], false);
    assert_eq!(rows, original);
    assert_eq!(report["visible"], json!([1,1,0,1]));
    assert_eq!(report["silhouettes"]["samples"], json!([[1,1,0,0,0,0], [0,0,1,0,0,0]]));
    let counters = &report["primary_traversal"];
    assert_eq!(counters["iterations"]["mean"], 1024.);
    assert_eq!(counters["cover_queries"]["at_cap"], 1);
    assert_eq!(counters["instance_queries"]["max"], 3);
    assert_eq!(counters["support_queries"]["p95"], 22);
    assert_eq!(counters["detail_entries"]["p99"], 112);
    assert!(inspect(&mut rows, None, [2, 2], true)["primary_traversal"].is_null());
}
