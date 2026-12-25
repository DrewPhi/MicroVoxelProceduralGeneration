//! Lighting derived from an immutable snapshot of native solid edits.
//! A felling operation can affect both the oriented crown shadow and an
//! excavation underneath it. Publish both together, independently of water.
use crate::highland_edits::{point, Edits};
use frontier_habitat::{edited_crowns, EditedCrown};
use frontier_world::{highlands::DATUM, Cell, Material, SolidSnapshot, World};
use glam::{IVec3, Vec3};
use std::collections::{BTreeMap, BinaryHeap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

// Budget the optional bake independently of geometry, collision and the
// actual edit journal. An incomplete cavity graph must never invent a
// doorway. A missing shadow map uses the unchanged shared atlas.
const MAX_POINTS: usize = 262_144;
const MAX_CELLS: usize = 131_072;
const MAX_COLUMNS: usize = 16_384;
const ROOM_HEIGHT: i32 = 128;
const MAX_PAGES: usize = 2_048;
const MAX_PROBES: u32 = 32;
const MAX_CROSSINGS: usize = 4_194_304;
const MAX_CROWN_CELLS: usize = 1_048_576;
const SLOTS: usize = 128;
type Tops = [[i32; 4]; SLOTS];
type Point = [i32; 3];
type Pages = BTreeMap<Point, Box<[u32; 256]>>;

// Two 32-byte reports and one offset per crown slot precede the cavity
// directory. All GPU addresses in this section are relative word indices.
const CROWN_ADDRESSES: usize = 16;
const DIRECTORY: usize = CROWN_ADDRESSES + SLOTS;

struct Topology {
    crowns: Crowns,
    cavity: Option<Graph>,
}

impl Topology {
    fn directional(&self) -> bool {
        !self.crowns.maps.is_empty() || self.cavity.as_ref().is_some_and(|g| g.excavated != 0)
    }
}

struct Pending {
    source: SolidSnapshot,
    stop: Arc<AtomicBool>,
    sun: Vec3,
    job: JoinHandle<Option<(Arc<Topology>, Vec<u32>)>>,
}

pub(super) struct Cache {
    pub(super) tops: Tops,
    pub(super) probes: u32,
    source: Option<SolidSnapshot>,
    data: Option<Arc<Topology>>,
    sun: Vec3,
    pending: Option<Pending>,
}

impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(p) = &self.pending {
            p.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Cache {
    pub(super) fn new() -> Self {
        Self {
            tops: [[0; 4]; SLOTS],
            probes: 0,
            source: None,
            data: None,
            sun: Vec3::ZERO,
            pending: None,
        }
    }

    pub(super) fn refresh(&mut self, world: &World, sun: Vec3, journal: &mut Edits) {
        // Never retain an old instance, wall or sun path after an undo.
        if self
            .source
            .as_ref()
            .is_some_and(|s| !world.matches_solid_snapshot(s))
        {
            self.source = None;
            self.data = None;
            self.tops.fill([0; 4]);
            self.probes = 0;
            journal.replace_lighting(Vec::new());
        }
        if let Some(p) = &self.pending {
            if !world.matches_solid_snapshot(&p.source) {
                p.stop.store(true, Ordering::Relaxed);
            }
            if !p.job.is_finished() {
                return;
            }
            let p = self.pending.take().unwrap();
            if let Ok(result) = p.job.join() {
                if !p.stop.load(Ordering::Relaxed) {
                    self.source = Some(p.source);
                    self.sun = p.sun;
                    if let Some((data, words)) = result {
                        self.tops = data.crowns.tops;
                        self.probes = data.crowns.probes;
                        self.data = Some(data);
                        journal.replace_lighting(words);
                    }
                }
            }
        }
        if (self.source.is_some()
            && (self.sun == sun || !self.data.as_ref().is_some_and(|d| d.directional())))
            || (world.terrain_edits().len() == 0 && world.stone_cuts().len() == 0)
        {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let data = self.data.clone();
        let snapshot = data.is_none().then(|| world.clone());
        let job = std::thread::Builder::new()
            .name("edited light".into())
            .spawn(move || {
                let data = match data {
                    Some(data) => data,
                    None => {
                        let world = snapshot.as_ref()?;
                        let crowns = Crowns::collect(world, &cancel)?;
                        let cavity = collect(world, &cancel);
                        if cavity.is_none() && crowns.probes == 0 {
                            return None;
                        }
                        Arc::new(Topology { crowns, cavity })
                    }
                };
                let words = illuminate(&data, sun, &cancel);
                Some((data, words))
            });
        if let Ok(job) = job {
            self.pending = Some(Pending {
                source: world.solid_snapshot(),
                stop,
                sun,
                job,
            });
        }
    }
}

impl super::Highlands {
    /// Opt-in stills have no next tick to collect an asynchronous result.
    /// Poll the actual worker including cancellation and stale-sun retries.
    pub(crate) fn settle_survey_light(&mut self, world: &World) -> crate::Result<()> {
        use std::time::{Duration, Instant};
        let s = self.state.get_mut();
        let start = Instant::now();
        loop {
            s.edit_light.refresh(world, s.sky.light, &mut s.journal);
            if s.edit_light.pending.is_none() {
                if s.edit_light.source.is_none()
                    && (world.terrain_edits().len() > 0 || world.stone_cuts().len() > 0)
                {
                    return Err("edit-light survey worker failed to start".into());
                }
                return Ok(());
            }
            if start.elapsed() >= Duration::from_secs(20) {
                return Err("edit-light survey worker did not settle within 20 seconds".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn survey_light(&self) -> crate::Result<serde_json::Value> {
        use crate::spillway::checkpoint::fingerprint;
        let s = self.state.borrow();
        let cache = &s.edit_light;
        if s.sky.job.is_some() || (cache.sun != s.sky.light
            && cache.data.as_ref().is_some_and(|d| d.directional()))
        {
            return Err("sun changed during fixed-light survey".into());
        }
        let words = s.journal.uploaded_lighting().ok_or("edit light was not uploaded")?;
        Ok(serde_json::json!({
            "flags": s.journal.light_flags(cache.probes) as u32,
            "tops": format!("{:016x}", fingerprint(bytemuck::cast_slice(&cache.tops))),
            "words": words.len(),
            "payload": format!("{:016x}", fingerprint(bytemuck::cast_slice(words))),
            "crown_maps": cache.data.as_ref().map_or(0, |d| d.crowns.maps.len()),
            "excavated": cache.data.as_ref().and_then(|d| d.cavity.as_ref()).map_or(0, |g| g.excavated)
        }))
    }
}

#[cfg(test)]
fn cell(p: IVec3) -> Cell {
    Cell {
        x: p.x.into(),
        y: (p.y + DATUM).into(),
        z: p.z.into(),
    }
}

// The low byte is a conservative geometric height + 1. The next byte is
// visible horizontal radius + 1, zero when no above-ground samples remain.
// A miss retains the ordinary per-voxel edit walk. Linear probing also
// distinguishes vertically stacked instances.
struct Crowns {
    tops: Tops,
    probes: u32,
    maps: Vec<(usize, EditedCrown)>,
}
impl Crowns {
    fn new() -> Self {
        Self {
            tops: [[0; 4]; SLOTS],
            probes: 0,
            maps: Vec::new(),
        }
    }

    fn insert(&mut self, root: IVec3, height: i32, span: i32) -> Option<usize> {
        debug_assert!((0..=224).contains(&height) && (0..=57).contains(&span));
        let h = (root.x as u32)
            .wrapping_mul(73)
            .wrapping_add((root.z as u32).wrapping_mul(37));
        for i in 0..MAX_PROBES {
            let slot = h.wrapping_add(i) as usize & (SLOTS - 1);
            if self.tops[slot][3] == 0 {
                self.tops[slot] = root.extend((height + 1) | (span << 8)).to_array();
                self.probes = self.probes.max(i + 1);
                return Some(slot);
            }
        }
        None
    }

    fn collect(world: &World, stop: &AtomicBool) -> Option<Self> {
        let mut out = Self::new();
        let candidates = world
            .terrain_edits()
            .take(MAX_POINTS)
            .filter_map(|(c, _)| point(c).map(|_| c));
        let crowns = edited_crowns(world, candidates, SLOTS, MAX_CROWN_CELLS, || {
            stop.load(Ordering::Relaxed)
        })?;
        for crown in crowns {
            if let Some(slot) = out.insert(crown.root, crown.height, crown.span) {
                if crown.span > 0 {
                    out.maps.push((slot, crown));
                }
            }
        }
        Some(out)
    }

    fn project(&self, words: &mut Vec<u32>, sun: Vec3, stop: &AtomicBool) {
        for (slot, crown) in &self.maps {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            append_shadow(words, *slot, &crown.shadow_depths(sun));
        }
    }
}

fn append_shadow(words: &mut Vec<u32>, slot: usize, depths: &[u8]) {
    debug_assert_eq!(depths.len(), 128 * 256);
    words[CROWN_ADDRESSES + slot] = words.len() as u32;
    words.extend(
        depths
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap())),
    );
}

const AXES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];
const SKY: u32 = u32::MAX;
const ROCK: u32 = SKY - 1;
const ROOM_AIR: u32 = 1 << 14;
struct Graph {
    // Air replacing solid terrain comes first. Covered natural air
    // keeps the normal terrain light and receives only diffuse changes.
    excavated: usize,
    points: Vec<IVec3>,
    edges: Vec<[u32; 6]>,
    diffuse: Vec<u8>,
}

// Track the air side of exposed native faces. The immutable light probes
// cannot distinguish a tunnel from the solid rock it replaced. Also
// include air enclosed between the ground, a placed floor and a roof.
fn collect(world: &World, stop: &AtomicBool) -> Option<Graph> {
    if world.terrain_edits().len() > MAX_POINTS || world.stone_cuts().len() > MAX_CELLS {
        return None;
    }
    let bare = World::from_fbm_terrain(world.fbm_terrain()?.clone());
    let mut cuts = HashMap::new();
    let mut points = Vec::new();
    let mut excavated = 0;
    let mut placed = BTreeMap::<[i32; 2], Vec<i32>>::new();
    let mut add = |p: IVec3| {
        cuts.entry(p).or_insert_with(|| {
            points.push(p);
            (points.len() - 1) as u32
        });
        (points.len() <= MAX_CELLS).then_some(points.len())
    };
    for (c, m) in world.terrain_edits() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let Some(p) = point(c).map(IVec3::from_array) else {
            continue;
        };
        if matches!(m, Material::Air | Material::Water) {
            // Clearing vegetation or draining water does not dig a hole.
            if bare.material(c).is_blocking() {
                excavated = add(p)?;
            }
        } else {
            placed.entry([p.x, p.z]).or_default().push(p.y);
            if placed.len() > MAX_COLUMNS {
                return None;
            }
        }
    }
    // Archives store only the endpoints in the point map. A later refill
    // can seal a run anywhere. Use the live override at every interior cell.
    let mut remaining = MAX_CELLS;
    for (low, high) in world.stone_cuts() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        remaining =
            remaining.checked_sub(usize::try_from(low.y.abs_diff(high)).ok()?.checked_add(1)?)?;
        for y in low.y..=high {
            let c = Cell { y, ..low };
            if matches!(
                world.cell_overrides(c).0,
                Some(Material::Air | Material::Water)
            ) {
                if let Some(p) = point(c) {
                    excavated = add(IVec3::from_array(p))?;
                }
            }
        }
    }
    let ground =
        |[x, z]: [i32; 2]| bare.column(x.into(), z.into()).ground_height_cells() as i32 - DATUM;
    // A hole punched in a roof no longer has any solid overhead. Its
    // column still belongs to the room: treating every point in that
    // shaft as an exterior portal would brighten the whole wall. Close
    // one-cell gaps *only* for allocating air; do not create blockers.
    let mut openings = BTreeMap::<[i32; 2], i32>::new();
    for (&[x, z], solids) in &placed {
        let roof = *solids.last()?;
        for [dx, dz] in [[1, 0], [0, 1]] {
            if let Some(other) = placed.get(&[x + 2 * dx, z + 2 * dz]) {
                let height = roof.min(*other.last()?);
                let gap = [x + dx, z + dz];
                if placed
                    .get(&gap)
                    .is_none_or(|v| v.last().is_some_and(|h| *h < height))
                {
                    openings
                        .entry(gap)
                        .and_modify(|h| *h = (*h).max(height))
                        .or_insert(height);
                }
            }
        }
    }
    let mut tops = HashMap::new();
    for (column, solids) in placed {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // TerrainEdits iterates points in X,Y,Z order.
        let mut bottom = ground(column);
        for y in solids {
            // Very high suspended blocks still cast direct shadows. Do
            // not materialize hundreds of metres of open air beneath one.
            if y - bottom <= ROOM_HEIGHT {
                for h in bottom..y {
                    add(IVec3::new(column[0], h, column[1]))?;
                }
            }
            bottom = bottom.max(y + 1);
        }
        tops.insert(column, bottom);
    }
    for (column, y) in openings {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let bottom = *tops.entry(column).or_insert_with(|| ground(column));
        if tops.len() > MAX_COLUMNS {
            return None;
        }
        if y - bottom <= ROOM_HEIGHT {
            for h in bottom..y {
                add(IVec3::new(column[0], h, column[1]))?;
            }
        }
    }
    if points.is_empty() {
        return None;
    }
    let mut edges = vec![[ROCK; 6]; points.len()];
    for (i, &p) in points.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        for (face, dir) in AXES.into_iter().enumerate() {
            let q = p + dir;
            edges[i][face] = if let Some(&j) = cuts.get(&q) {
                j
            } else {
                // A portal requires an unobstructed vertical path to
                // exterior sky. Unclassified natural pores stay dark.
                let column = [q.x, q.z];
                let top = *tops.entry(column).or_insert_with(|| ground(column));
                if tops.len() > MAX_COLUMNS {
                    return None;
                }
                if q.y >= top {
                    SKY
                } else {
                    ROCK
                }
            };
        }
    }
    let diffuse = propagate(&edges, stop)?;
    Some(Graph {
        excavated,
        points,
        edges,
        diffuse,
    })
}

fn illuminate(data: &Topology, sun: Vec3, stop: &AtomicBool) -> Vec<u32> {
    let mut words = data
        .cavity
        .as_ref()
        .and_then(|g| light_pages(g, sun, stop))
        .and_then(pack)
        .unwrap_or_default();
    if !data.crowns.maps.is_empty() {
        if words.is_empty() {
            words.resize(DIRECTORY, 0);
        }
        data.crowns.project(&mut words, sun, stop);
    }
    if !words.is_empty() {
        words[8..11].copy_from_slice(&sun.to_array().map(f32::to_bits));
    }
    words
}

fn light_pages(graph: &Graph, sun: Vec3, stop: &AtomicBool) -> Option<Pages> {
    let Graph {
        excavated,
        points,
        edges,
        diffuse,
    } = graph;
    let mut pages = Pages::new();
    let mut budget = MAX_CROSSINGS;
    let d = sun
        .to_array()
        .map(|v| (v * 4194304.).round_ties_even() as i64);
    for (i, &p) in points.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let mut light = 1 + u32::from(diffuse[i]);
        if i >= *excavated {
            // A placed roof already casts an exact direct shadow on
            // the GPU. Replacing the underlying natural normal here
            // would imprint the roof silhouette even in full sunlight.
            light |= ROOM_AIR;
        } else {
            for (face, dir) in AXES.into_iter().enumerate() {
                if edges[i][face ^ 1] == ROCK
                    && sun.dot(dir.as_vec3()) > 0.
                    && sun.y > 0.
                    && budget > 0
                    && sunny(edges, i, face, d, &mut budget).unwrap_or(false)
                {
                    light |= 256 << face;
                }
            }
        }
        let page = pages
            .entry(p.to_array().map(|x| x >> 3))
            .or_insert_with(|| Box::new([0; 256]));
        let k = (p.x & 7) + 8 * (p.y & 7) + 64 * (p.z & 7);
        page[(k >> 1) as usize] |= light << (16 * (k & 1));
        if pages.len() > MAX_PAGES {
            return None;
        }
    }
    if budget == 0 {
        // A pathological field may exhaust the directional work allowance.
        // Keep diffuse light without a spatial seam at the completion point.
        for word in pages.values_mut().flat_map(|p| p.iter_mut()) {
            *word &= (ROOM_AIR | 255) * 0x00010001;
        }
    }
    Some(pages)
}

// First find each cell's distance to the nearest opaque boundary. Attenuate
// along the cheapest connected path from a portal, inversely with clearance.
// Light therefore survives much farther in a broad gallery than in a slit.
// Six-connected edges prevent diagonal leaks. Fixed point costs and explicit
// tie breaks make this independent of hash order and worker scheduling.
fn propagate(edges: &[[u32; 6]], stop: &AtomicBool) -> Option<Vec<u8>> {
    let mut radius = vec![u16::MAX; edges.len()];
    let mut cost = vec![u16::MAX; edges.len()];
    let mut wall = VecDeque::new();
    let mut front = BinaryHeap::new();
    for (i, neighbors) in edges.iter().enumerate() {
        if neighbors.contains(&ROCK) {
            radius[i] = 1;
            wall.push_back(i);
        }
        if neighbors.contains(&SKY) {
            cost[i] = 0;
            front.push(std::cmp::Reverse((0, i)));
        }
    }
    while let Some(i) = wall.pop_front() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let r = radius[i].saturating_add(1);
        for &j in &edges[i] {
            let j = j as usize;
            if j < radius.len() && radius[j] > r {
                radius[j] = r;
                wall.push_back(j);
            }
        }
    }
    while let Some(std::cmp::Reverse((c, i))) = front.pop() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        if c != cost[i] {
            continue;
        }
        for &j in &edges[i] {
            let j = j as usize;
            if j >= cost.len() {
                continue;
            }
            let next = c + (256 / radius[j]).max(1);
            if next < cost[j] && next < 6500 {
                cost[j] = next;
                front.push(std::cmp::Reverse((next, j)));
            }
        }
    }
    Some(
        cost.into_iter()
            .map(|c| (254. * (-f32::from(c) / 1024.).exp()).round() as u8)
            .collect(),
    )
}

// Exact rational face-centre DDA at the same direction quantization as the
// edit shader. Work in half-cells and retain integer crossing comparisons.
// A tied crossing must still find a face-connected path; a diagonal crack
// alone cannot light an enclosed room.
fn sunny(
    edges: &[[u32; 6]],
    mut i: usize,
    face: usize,
    direction: [i64; 3],
    budget: &mut usize,
) -> Option<bool> {
    let d = direction.map(i64::abs);
    if d[face / 2] == 0 {
        return Some(false);
    }
    let mut n = [1i64; 3];
    n[face / 2] = 2;
    for _ in 0..1024 {
        *budget = budget.checked_sub(1)?;
        let mut axis = 0;
        for a in 1..3 {
            if d[a] != 0 && (d[axis] == 0 || n[a] * d[axis] < n[axis] * d[a]) {
                axis = a;
            }
        }
        // At an exact corner, a wall on either outgoing side seals
        // the crack, even if one axis would step directly to SKY.
        for other in 0..3 {
            if other != axis
                && d[other] != 0
                && n[axis] * d[other] == n[other] * d[axis]
                && edges[i][2 * other + usize::from(direction[other] < 0)] == ROCK
            {
                return Some(false);
            }
        }
        match edges[i][2 * axis + usize::from(direction[axis] < 0)] {
            SKY => return Some(true),
            ROCK => return Some(false),
            j => i = j as usize,
        }
        n[axis] += 2;
    }
    Some(false)
}

// Bucket addresses are local to the correction field, independent of
// the storage binding size and the number of edits in the primary tree.
fn hash(p: Point) -> u32 {
    let [x, y, z] = p.map(|x| x as u32);
    let h = x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663) ^ z.wrapping_mul(83492791);
    let h = (h ^ (h >> 16)).wrapping_mul(2654435761);
    h ^ (h >> 16)
}
// Pairs of 16-byte directory entries followed by 8³ pages. Per cell,
// 0 is absent, 1..255 is diffuse + 1. Bits 8..13 encode sunlight on
// each entering face in AXES order. Bit 14 marks natural air.
fn pack(pages: Pages) -> Option<Vec<u32>> {
    if pages.is_empty() {
        return None;
    }
    let mask = (4 * pages.len()).next_power_of_two() - 1;
    let mut out = vec![0; DIRECTORY + (mask + 1) * 4];
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    let mut probes = 0;
    for (p, data) in pages {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
        let mut slot = hash(p) as usize & mask;
        let mut depth = 1;
        while out[DIRECTORY + 4 * slot + 3] != 0 {
            slot = (slot + 1) & mask;
            depth += 1;
            if depth > MAX_PROBES {
                return None;
            }
        }
        probes = probes.max(depth);
        let start = DIRECTORY + 4 * slot;
        out[start..start + 3].copy_from_slice(&p.map(|x| x as u32));
        out[start + 3] = out.len() as u32;
        out.extend_from_slice(&data[..]);
    }
    out[0..3].copy_from_slice(&lo.map(|x| x as u32));
    out[3] = mask as u32;
    out[4..7].copy_from_slice(&hi.map(|x| x as u32));
    out[7] = probes;
    Some(out)
}

#[cfg(test)]
mod edit_light_tests {
    use super::*;
    use crate::highlands::airfield;
    use frontier_world::DirtRunway;
    fn build(world: &World, sun: Vec3) -> Option<Vec<u32>> {
        let cancel = AtomicBool::new(false);
        let topology = Topology {
            crowns: Crowns::new(),
            cavity: Some(collect(world, &cancel)?),
        };
        let words = illuminate(&topology, sun, &cancel);
        (!words.is_empty()).then_some(words)
    }
    fn value(words: &[u32], p: IVec3) -> u32 {
        let page = p.to_array().map(|v| v >> 3);
        for i in 0..words[7] {
            let slot = (hash(page).wrapping_add(i) & words[3]) as usize;
            let row = &words[DIRECTORY + 4 * slot..];
            if row[..3] == page.map(|x| x as u32) && row[3] != 0 {
                let k = ((p.x & 7) + 8 * (p.y & 7) + 64 * (p.z & 7)) as usize;
                return words[row[3] as usize + k / 2] >> (16 * (k & 1)) & 65535;
            }
        }
        0
    }
    fn pit(r: i32) -> World {
        let mut world = airfield(8, DirtRunway::new([0, 0], DATUM.into(), true));
        let mut changes = vec![];
        for x in -r..=r {
            for z in -r..=r {
                for y in -24..0 {
                    changes.push((cell(IVec3::new(x - 1, y, z - 2)), Material::Air));
                }
            }
        }
        world.replay_terrain_edits(changes);
        world
    }
    #[test]
    fn aperture_seals_without_diagonal_leaks() {
        let mut world = pit(0);
        let at = |y| IVec3::new(-1, y, -2);
        let open = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&open, at(-1)) & 255, 255);
        assert_eq!(value(&open, at(-24)) & 1024, 1024);
        assert!((value(&open, at(-24)) & 255) <= 2);
        assert_eq!(value(&open, at(-24) + IVec3::X), 0);
        let oblique = build(&world, Vec3::ONE.normalize()).unwrap();
        assert_eq!(value(&oblique, at(-24)), value(&open, at(-24)) & 255);
        world.replay_terrain_edits([
            (cell(at(-3)), Material::Wood),
            (cell(at(-3) + IVec3::X), Material::Air),
            (cell(at(-2) + IVec3::X), Material::Air),
            (cell(at(-1) + IVec3::X), Material::Air),
        ]);
        let closed = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&closed, at(-3)), 0);
        for depth in 4..=24 {
            assert_eq!(value(&closed, at(-depth)), 1);
        }
        assert_eq!(value(&closed, at(-2)) & 1024, 1024);
    }
    #[test]
    fn gallery_width_and_roof_change_skylight() {
        let mut gallery = pit(7);
        let shaft = pit(0);
        let floor = IVec3::new(-1, -24, -2);
        let wide = build(&gallery, Vec3::Y).unwrap();
        let narrow = build(&shaft, Vec3::Y).unwrap();
        assert!((value(&wide, floor) & 255) > (value(&narrow, floor) & 255) + 50);
        let mut roof = vec![];
        for x in -8..=6 {
            for z in -9..=5 {
                roof.push((cell(IVec3::new(x, 0, z)), Material::Stone));
            }
        }
        gallery.replay_terrain_edits(roof);
        let closed = build(&gallery, Vec3::Y).unwrap();
        assert_eq!(value(&closed, floor), 1);
    }
    #[test]
    fn archive_interior_and_refill_survive_replay() {
        let mut world = World::highlands(8);
        let at = |y| Cell { x: -3, y, z: 4 };
        world.cut_stone_columns(&[(at(-23000), -22980)]).unwrap();
        let p = IVec3::from_array(point(at(-22990)).unwrap());
        let data = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&data, p), 1);
        world.replay_terrain_edits([(at(-22990), Material::Wood)]);
        let changed = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&changed, p), 0);
        assert_eq!(value(&changed, p + IVec3::Y), 1);
    }
    #[test]
    fn placed_room_has_a_real_skylight_after_cutting_one_roof_cell() {
        let mut world = airfield(8, DirtRunway::new([0, 0], DATUM.into(), true));
        let mut walls = Vec::new();
        for x in -3i32..=3 {
            for z in -3i32..=3 {
                let floor = if x.abs().max(z.abs()) == 3 { 0 } else { 8 };
                for y in floor..=8 {
                    walls.push((cell(IVec3::new(x, y, z)), Material::Wood));
                }
            }
        }
        world.replay_terrain_edits(walls);
        let floor = IVec3::ZERO;
        let roof = cell(8 * IVec3::Y);
        let sees_sky = |world: &World, point| {
            let graph = collect(world, &AtomicBool::new(false)).unwrap();
            assert_eq!(graph.excavated, 0);
            let i = graph.points.iter().position(|p| *p == point).unwrap();
            sunny(&graph.edges, i, 2, [0, 1, 0], &mut 32).unwrap()
        };
        let closed = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&closed, floor), ROOM_AIR | 1);
        assert!(!sees_sky(&world, floor));
        world.replay_terrain_edits([(roof, Material::Air)]);
        let open = build(&world, Vec3::Y).unwrap();
        let centre = value(&open, floor);
        assert!(sees_sky(&world, floor));
        assert!(!sees_sky(&world, IVec3::X));
        assert_eq!(centre & !255, ROOM_AIR);
        assert!((2..255).contains(&(centre & 255)));
        assert!((value(&open, IVec3::X) & 255) > 1);
        // Water passes light. Painted vegetation occupies a complete
        // optical voxel despite not blocking player movement.
        world.replay_terrain_edits([(roof, Material::Water)]);
        assert_eq!(build(&world, Vec3::Y).unwrap(), open);
        for material in [Material::Leaf, Material::Flower, Material::Stone] {
            world.replay_terrain_edits([(roof, material)]);
            assert_eq!(build(&world, Vec3::Y).unwrap(), closed);
        }
    }

    #[test]
    fn floating_block_keeps_ordinary_slope_light_outside_its_shadow() {
        let mut world = airfield(8, DirtRunway::new([0, 0], DATUM.into(), true));
        world.replay_terrain_edits([(cell(8 * IVec3::Y), Material::Stone)]);
        let data = Topology {
            crowns: Crowns::new(),
            cavity: collect(&world, &AtomicBool::new(false)),
        };
        assert!(!data.directional());
        let open = build(&world, Vec3::ONE.normalize()).unwrap();
        assert_eq!(value(&open, IVec3::ZERO), ROOM_AIR | 255);
        // A real cut directly under the same block keeps its face test.
        world.replay_terrain_edits([(cell(IVec3::NEG_Y), Material::Air)]);
        let cut = build(&world, Vec3::Y).unwrap();
        assert_eq!(value(&cut, IVec3::ZERO), ROOM_AIR | 255);
        assert_eq!(value(&cut, IVec3::NEG_Y) & !255, 0);
    }

    #[test]
    fn a_grazing_direction_cannot_escape_through_a_corner() {
        let mut edges = [[ROCK; 6]];
        let mut budget = 12;
        edges[0][0] = SKY;
        assert_eq!(sunny(&edges, 0, 2, [1, 2, 0], &mut budget), Some(false));
        edges[0][2] = SKY;
        assert_eq!(sunny(&edges, 0, 2, [1, 2, 0], &mut budget), Some(true));
        assert_eq!(sunny(&edges, 0, 2, [1, 2, 0], &mut 0), None);
    }

    #[test]
    fn colliding_crowns_remain_independent_of_cavity_pages() {
        let stop = AtomicBool::new(false);
        let mut crowns = Crowns::new();
        // Both roots begin in the same bucket, including the negative Z.
        let root = IVec3::new(1, 0, -1);
        let a = crowns.insert(root, 12, 1).unwrap();
        let b = crowns.insert(root + 128 * IVec3::X, 12, 1).unwrap();
        assert_ne!(a, b);
        assert_eq!(crowns.probes, 2);
        let empty = crowns.insert(root - 128 * IVec3::X, 0, 0).unwrap();
        assert_eq!(crowns.tops[empty][3], 1);
        assert_eq!(crowns.tops[a][3] & 255, 13);
        assert_eq!(crowns.tops[a][3] >> 8, 1);
        let data = Topology {
            crowns,
            cavity: collect(&pit(0), &stop),
        };
        let pack_shadow = |sun, depth| {
            let mut words = illuminate(&data, sun, &stop);
            let mut depths = vec![0u8; 128 * 256];
            depths[128 * 128 + 64] = depth;
            append_shadow(&mut words, a, &depths);
            depths[128 * 128 + 64] = 27;
            append_shadow(&mut words, b, &depths);
            words
        };
        let depth = |words: &[u32], slot: usize| {
            let start = words[CROWN_ADDRESSES + slot] as usize;
            assert!(start >= DIRECTORY);
            words[start + 128 * 32 + 16] & 255
        };
        let before = pack_shadow(Vec3::Y, 27);
        assert_eq!(before.len() % 8, 0);
        assert_eq!(depth(&before, a), 11 + 16);
        assert_eq!(depth(&before, b), 11 + 16);
        let after = pack_shadow(Vec3::Y, 22);
        assert_eq!(depth(&after, a), 6 + 16);
        assert_eq!(depth(&after, b), 11 + 16);
        assert_eq!(value(&after, IVec3::new(-1, -24, -2)) & 1024, 1024);
        let sun = Vec3::new(0.6, 0.8, 0.);
        let turned = pack_shadow(sun, 24);
        assert_eq!(turned[8..11], sun.to_array().map(f32::to_bits));
        assert_eq!(value(&turned, IVec3::new(-1, -24, -2)) & 1024, 0);
        assert_ne!(
            after[after[CROWN_ADDRESSES + a] as usize..],
            turned[turned[CROWN_ADDRESSES + a] as usize..]
        );
        assert_eq!(after[CROWN_ADDRESSES + empty], 0);
    }

    #[test]
    fn stale_worker_does_not_publish_after_rollback_or_fluid_updates() {
        let mut world = pit(1);
        let original = world.clone();
        let mut journal = Edits::new(&world);
        let mut cache = Cache::new();
        let wait = |cache: &Cache| {
            while cache.pending.as_ref().is_some_and(|p| !p.job.is_finished()) {
                std::thread::yield_now();
            }
        };
        cache.refresh(&world, Vec3::Y, &mut journal);
        assert!(cache.pending.is_some());
        world.replay_terrain_edits([(cell(IVec3::new(-1, -3, -2)), Material::Wood)]);
        journal.update(&world);
        wait(&cache);
        cache.refresh(&world, Vec3::Y, &mut journal);
        assert!(cache.source.is_none());
        assert!(cache.data.is_none());
        wait(&cache);
        cache.refresh(&world, Vec3::Y, &mut journal);
        let topology = cache.data.as_ref().unwrap().clone();
        assert_eq!(
            illuminate(&topology, Vec3::Y, &AtomicBool::new(false)),
            build(&world, Vec3::Y).unwrap()
        );
        world.set_fluid_occupancy([(cell(IVec3::new(-1, -6, -2)), true)]);
        journal.update(&world);
        cache.refresh(&world, Vec3::Y, &mut journal);
        assert!(cache.pending.is_none());
        assert!(Arc::ptr_eq(&topology, cache.data.as_ref().unwrap()));
        cache.refresh(&world, Vec3::X, &mut journal);
        wait(&cache);
        cache.refresh(&world, Vec3::X, &mut journal);
        assert_eq!(cache.sun, Vec3::X);
        assert!(Arc::ptr_eq(&topology, cache.data.as_ref().unwrap()));
        journal.update(&original);
        cache.refresh(&original, Vec3::Y, &mut journal);
        assert!(cache.data.is_none());
        assert_eq!(cache.probes, 0);
        wait(&cache);
        cache.refresh(&original, Vec3::Y, &mut journal);
        assert!(cache
            .source
            .as_ref()
            .is_some_and(|s| original.matches_solid_snapshot(s)));
    }
}
