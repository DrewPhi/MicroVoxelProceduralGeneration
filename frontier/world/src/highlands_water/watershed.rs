//! A bounded native catchment upstream of a surveyed waterfall. The drainage
//! graph only chooses routes. It never replaces the 3D density or the native
//! voxel occupancy used for carving, collision, edits and rendering.
use super::{generate, Spring};
use crate::{highlands, terrain::SurfaceFlow, voxel_size, Cell, Material, World};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Clone, Debug)]
pub struct Watershed {
    /// Contains all unique edits, ready for World::replay_terrain_edits.
    pub spring: Spring,
    /// Wet centrelines in downstream order, including their confluences.
    pub tributaries: Vec<Vec<Cell>>,
    /// A wet point inside each impounded basin.
    pub lakes: Vec<Cell>,
    pub spillways: Vec<Vec<Cell>>,
    // Per native column: inclusive bed+1 and stage, then velocity in cm/s.
    flow: HashMap<[i32; 2], [i16; 4]>,
}

impl Watershed {
    fn sample(&self, cell: Cell) -> Option<[i16; 4]> {
        let key = [i32::try_from(cell.x).ok()?, i32::try_from(cell.z).ok()?];
        let span = self.flow.get(&key)?;
        (i64::from(span[0])..=i64::from(span[1]))
            .contains(&cell.y)
            .then_some(*span)
    }

    /// Horizontal water velocity in m/s. Query after checking current water
    /// occupancy, since a player may have removed or dammed the original water.
    pub fn current(&self, cell: Cell) -> [f64; 2] {
        self.sample(cell).map_or([0.; 2], |[_, _, x, z]| {
            [f64::from(x) / 100., f64::from(z) / 100.]
        })
    }

    /// A free-surface probe belongs to the final wet cell below the stage.
    /// Grade is measured only across overlapping wet layers. This excludes
    /// the vertical free fall and dry banks from the surface derivative.
    pub fn surface_flow(&self, mut cell: Cell, stage_m: f64) -> SurfaceFlow {
        if !stage_m.is_finite() || stage_m <= 0. {
            return SurfaceFlow::default();
        }
        let stage = (stage_m / voxel_size()).round() as i64;
        cell.y = cell.y.min(stage - 1);
        let Some([bottom, top, x, z]) = self.sample(cell) else {
            return SurfaceFlow::default();
        };
        let downhill_grade = std::array::from_fn(|axis| {
            let mut p = [cell.x as i32, cell.z as i32];
            let mut delta = 0.;
            let mut span = 0.;
            // Average over a quarter metre on each side so a single
            // native step does not apply a metre-per-metre surface tilt.
            for offset in [-4, 4] {
                p[axis] += offset;
                if let Some(&[a, b, _, _]) = self.flow.get(&p) {
                    if a <= top && b >= bottom {
                        delta += f64::from(offset.signum()) * (f64::from(top) - f64::from(b));
                        span += 4.;
                    }
                }
                p[axis] -= offset;
            }
            if span > 0. {
                delta / span
            } else {
                0.
            }
        });
        SurfaceFlow {
            velocity_mps: [f64::from(x) / 100., f64::from(z) / 100.],
            downhill_grade,
        }
    }

    fn new(spring: Spring) -> Self {
        let mut flow = HashMap::new();
        for &(c, m) in &spring.edits {
            if m != Material::Water {
                continue;
            }
            let speed = if c.z <= spring.lip.z {
                140
            } else {
                // The primary jet dissipates on entering the plunge pool.
                (40 - (c.x - spring.pool.x).abs() * 2 - (c.z - spring.pool.z).abs()).max(0) as i16
            };
            let h = c.y as i16;
            let span = flow
                .entry([c.x as i32, c.z as i32])
                .or_insert([h, h, 0, speed]);
            span[0] = span[0].min(h);
            span[1] = span[1].max(h);
        }
        Self {
            spring,
            tributaries: Vec::new(),
            lakes: Vec::new(),
            spillways: Vec::new(),
            flow,
        }
    }
}

/// Build one local, bounded catchment. The compact waterfall remains usable
/// if the surrounding terrain cannot support an upstream catchment.
pub fn generate_watershed(world: &World, center: [i64; 2]) -> Option<Watershed> {
    let spring = generate(world, center)?;
    let mut network = Watershed::new(spring);
    let extend = |network: &mut Watershed, pitch| {
        Plan::survey(world.seed(), network.spring.source, pitch)
            .and_then(|plan| plan.apply(world, network))
            .is_some()
    };
    if [16, 12, 8]
        .into_iter()
        .any(|pitch| extend(&mut network, pitch))
    {
        return Some(network);
    }

    // A cliff can have a fine sill but no upstream land. Survey alternate
    // ledges in the same area rather than building a suspended reservoir.
    let lip = network.spring.lip;
    let mut nearby: Vec<_> = [
        [256, 0],
        [-256, 0],
        [0, 256],
        [0, -256],
        [512, 512],
        [-512, 512],
        [512, -512],
        [-512, -512],
    ]
    .into_iter()
    .filter_map(|[x, z]| super::survey(world, [lip.x + x, lip.z + z]))
    .collect();
    nearby.sort_by_key(|(cost, _)| *cost);
    for (_, site) in nearby.into_iter().take(3) {
        if let Some(spring) = site.carve(world) {
            let mut alternate = Watershed::new(spring);
            if extend(&mut alternate, 12) {
                return Some(alternate);
            }
        }
    }
    Some(network)
}

const EDIT_LIMIT: usize = 160_000;
type Xz = [i64; 2];
const WIDTH: i64 = 9;

#[derive(Clone, Copy)]
struct Node {
    p: Cell,
    cost: i64,
    parent: i64,
}

struct Survey {
    rows: Vec<BTreeMap<i64, Node>>,
}

impl Survey {
    // Work against the flow. Each site chooses a downstream neighbour in
    // the previous band. The directed graph cannot contain a drainage loop.
    // Pay more for fill across a gap than for incision into an existing bank.
    fn new(seed: u64, outlet: Cell, count: i64, pitch: i64) -> Self {
        let mut rows = vec![BTreeMap::from([(
            0,
            Node {
                p: outlet,
                cost: 0,
                parent: 0,
            },
        )])];
        let recipe = highlands::recipe(seed);
        for row in 1..=count {
            let mut layer = BTreeMap::new();
            let prev = rows.last().unwrap();
            for i in -WIDTH.min(2 * row)..=WIDTH.min(2 * row) {
                let hash =
                    recipe.site_hash([outlet.x as i32, i as i32, outlet.z as i32], row as u32);
                let x = outlet.x + i * pitch + ((hash & 7) as i64 - 4) * pitch / 16;
                let z = outlet.z - row * pitch + (((hash >> 3) & 7) as i64 - 4) * pitch / 16;
                let terrain = highlands::column(seed, x, z).ground_top;
                let best = prev
                    .range(i - 2..=i + 2)
                    .filter_map(|(&j, n)| {
                        let dx = (x - n.p.x).abs();
                        let dz = n.p.z - z;
                        let distance = dx.max(dz);
                        let stage = (terrain - 3).clamp(n.p.y, n.p.y + distance * 3 / 4);
                        let residual = terrain - stage - 3;
                        if !(-16..=24).contains(&residual) {
                            return None;
                        }
                        let turn = (i - j - (j - n.parent)).abs();
                        let cost = n.cost
                            + dx / 2
                            + turn * 5
                            + residual * residual * if residual < 0 { 4 } else { 1 }
                            + (stage - n.p.y) / 3;
                        Some(Node {
                            p: Cell { x, y: stage, z },
                            cost,
                            parent: j,
                        })
                    })
                    .min_by_key(|n| n.cost);
                if let Some(n) = best {
                    layer.insert(i, n);
                }
            }
            if layer.is_empty() {
                break;
            }
            rows.push(layer);
        }
        Self { rows }
    }

    fn path(&self, mut i: i64) -> Vec<Cell> {
        self.rows
            .iter()
            .rev()
            .map(|layer| {
                let n = layer[&i];
                i = n.parent;
                n.p
            })
            .collect()
    }

    // Place the lower impoundment where a wide cross-section is already
    // close to the outlet level. Tall shoulders make poor lake sites.
    fn lake_path(&self, seed: u64, pitch: i64) -> Option<Vec<Cell>> {
        if self.rows.len() < 5 {
            return None;
        }
        let (&i, _) = self.rows.last()?.iter().min_by_key(|(_, n)| {
            let mut cost = n.cost;
            for d in [-pitch, pitch] {
                let h = highlands::column(seed, n.p.x + d, n.p.z).ground_top;
                cost += (h - n.p.y - 3).abs() * 8;
            }
            cost
        })?;
        Some(self.path(i))
    }

    fn headwaters(&self, pitch: i64) -> Option<[Vec<Cell>; 2]> {
        if self.rows.len() < 8 {
            return None;
        }
        let paths: Vec<_> = self
            .rows
            .last()?
            .iter()
            .map(|(&i, n)| (n.cost, self.path(i)))
            .collect();
        let mut best = None;
        for (idx, (a, left)) in paths.iter().enumerate() {
            for (b, right) in &paths[idx + 1..] {
                let middle = left.len() / 2;
                let across = right[middle].x - left[middle].x;
                let width = right[0].x - left[0].x;
                if width < 4 * pitch || across < 2 * pitch {
                    continue;
                }
                // Reward distinct catchments, allowing a shared lower reach.
                let cost = a + b - 2 * width.min(10 * pitch) - across.min(6 * pitch);
                if best.is_none_or(|(v, _, _)| cost < v) {
                    best = Some((cost, left, right));
                }
            }
        }
        let (_, a, b) = best?;
        Some([a.clone(), b.clone()])
    }
}

#[derive(Clone, Copy)]
struct Wet {
    top: i64,
    depth: i64,
    flow: [i16; 2],
    // Prefer the closest thalweg where channels meet.
    distance: i64,
}
type Bed = BTreeMap<Xz, Wet>;

fn route(bed: &mut Bed, knots: &[Cell], radius: i64) -> Vec<Cell> {
    let mut path = Vec::new();
    for pair in knots.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let length = dx.abs().max(dz.abs());
        let distance = (dx as f64).hypot(dz as f64);
        let grade = (a.y - b.y) as f64 / distance;
        // v² scales with depth and hydraulic grade. Shear reduces speed
        // on the shallow margins, while flow persists on flat reaches.
        let speed = (0.35 + ((radius as f64 / 16.) * 9.81 * grade).sqrt()).min(2.2);
        for j in 0..=length {
            let lerp = |u: i64, v: i64| (u * (length - j) + v * j + length / 2).div_euclid(length);
            let p = Cell {
                x: lerp(a.x, b.x),
                y: lerp(a.y, b.y),
                z: lerp(a.z, b.z),
            };
            if path.last() == Some(&p) {
                continue;
            }
            path.push(p);
            for x in -radius..=radius {
                for z in -radius..=radius {
                    let d = x * x + z * z;
                    if d > radius * radius {
                        continue;
                    }
                    let margin = 1. - d as f64 / (radius * radius) as f64;
                    let cm = 100. * speed * (0.44 + 0.56 * margin);
                    let wet = Wet {
                        top: p.y,
                        depth: 3 + (radius as f64 * 0.55 * margin).round() as i64,
                        flow: [dx, dz].map(|v| (cm * v as f64 / distance).round() as i16),
                        distance: d,
                    };
                    bed.entry([p.x + x, p.z + z])
                        .and_modify(|prev| {
                            if d < prev.distance {
                                *prev = wet;
                            }
                        })
                        .or_insert(wet);
                }
            }
        }
    }
    path
}

// Grow a single face-connected pool around the surveyed impoundment.
// High ribs and unsupported shelves stop the shoreline. A connected
// depression can follow a winding bank beyond the nominal catchment.
fn basin(bed: &mut Bed, seed: u64, center: Cell, radius: i64) {
    let mut queue = VecDeque::from([[0_i64, 0_i64]]);
    let side = radius * 2 + 1;
    let mut visited = vec![false; (side * side) as usize];
    let phase = if (seed as i64 ^ center.x ^ center.z) & 1 == 0 {
        1
    } else {
        -1
    };
    while let Some([x, z]) = queue.pop_front() {
        if x.abs() > radius || z.abs() > radius {
            continue;
        }
        let slot = ((x + radius) + (z + radius) * side) as usize;
        if std::mem::replace(&mut visited[slot], true) {
            continue;
        }
        let bend = phase * (radius / 2 - z.abs()).max(0) / 3;
        let d = (x - bend).pow(2) + (z * 6 / 5).pow(2);
        let r2 = radius * radius;
        if d > r2 {
            continue;
        }
        let key = [center.x + x, center.z + z];
        let at = |dy| {
            highlands::material(
                seed,
                Cell {
                    x: key[0],
                    z: key[1],
                    y: center.y + dy,
                },
            )
        };
        let margin = r2 - d;
        let allowance = 3 + margin * 11 / r2;
        if d > r2 / 20 && (at(allowance) == Material::Stone || at(-allowance) != Material::Stone) {
            continue;
        }
        let depth = 2 + margin * radius / (3 * r2);
        // Preserve the inlet current and the outlet direction, slowing
        // through the wider cross-section of the basin.
        let mut flow = [0, 0];
        if let Some(channel) = bed.get(&key) {
            flow = channel.flow.map(|v| v / 4);
        }
        bed.insert(
            key,
            Wet {
                top: center.y,
                depth,
                flow,
                distance: 0,
            },
        );
        queue.extend([[x - 1, z], [x + 1, z], [x, z - 1], [x, z + 1]]);
    }
}

fn neighbours([x, z]: Xz) -> [Xz; 4] {
    [[x - 1, z], [x + 1, z], [x, z - 1], [x, z + 1]]
}

struct Plan {
    tributaries: Vec<Vec<Cell>>,
    lakes: Vec<Cell>,
    spillways: Vec<Vec<Cell>>,
    bed: Bed,
}

impl Plan {
    fn survey(seed: u64, source: Cell, pitch: i64) -> Option<Self> {
        let outlet = Cell {
            z: source.z - 10,
            ..source
        };
        let lower = Survey::new(seed, outlet, 6, pitch);
        let mut stem = lower.lake_path(seed, pitch)?;
        let lake = stem[0];
        stem.push(source);
        let upper = Survey::new(seed, lake, 11, pitch);
        let [mut a, mut b] = upper.headwaters(pitch)?;
        // Choose the flatter bank for the upper lake. The other branch
        // descends directly into the lower basin.
        let mid = a.len() / 2;
        let relief = |p: Cell| {
            [-pitch, pitch]
                .into_iter()
                .map(|d| (highlands::column(seed, p.x + d, p.z).ground_top - p.y - 3).abs())
                .sum::<i64>()
        };
        if relief(b[mid]) < relief(a[mid]) {
            std::mem::swap(&mut a, &mut b);
        }
        let tarn = a[mid];
        let mut bed = Bed::new();
        let mut spillways = vec![
            route(&mut bed, &stem, pitch / 3 + 2),
            route(&mut bed, &a[mid..], pitch / 4 + 1),
        ];
        let mut tributaries = vec![
            route(&mut bed, &a[..=mid], pitch / 5 + 1),
            route(&mut bed, &b, pitch / 4 + 1),
        ];
        basin(&mut bed, seed, lake, pitch * 2);
        basin(&mut bed, seed, tarn, pitch * 4 / 3);
        for path in spillways.iter_mut().chain(&mut tributaries) {
            for p in path {
                p.y = bed[&[p.x, p.z]].top;
            }
        }
        // Rejoin the existing source without changing its datum or sill.
        bed.retain(|&[_, z], _| z < source.z - 4);
        Some(Self {
            tributaries,
            lakes: vec![lake, tarn],
            spillways,
            bed,
        })
    }

    fn apply(self, world: &World, network: &mut Watershed) -> Option<()> {
        let seed = world.seed();
        let runway = world.fbm_terrain()?.dirt_runway();
        let bed = self.bed;
        let mut banks = BTreeMap::<Xz, i64>::new();
        // Stepped reaches must overlap in at least two complete native
        // layers. Preserve their free surfaces and deepen only the bed.
        let mut cuts = Vec::new();
        let mut flows = Vec::with_capacity(bed.len());
        for (&key, &wet) in &bed {
            let mut floor = wet.top - wet.depth;
            for k in neighbours(key) {
                if let Some(other) = bed.get(&k) {
                    floor = floor.min(other.top - 2);
                } else if k[1] < network.spring.source.z - 4 {
                    banks
                        .entry(k)
                        .and_modify(|h| *h = (*h).max(wet.top))
                        .or_insert(wet.top);
                }
            }
            let [x, z] = key;
            if floor <= 0 || wet.top - floor > 24 || runway.is_some_and(|r| r.contains_column(x, z))
            {
                return None;
            }
            let at = |y| Cell { x, y, z };
            let mut y = floor;
            while highlands::material(seed, at(y)) != Material::Stone {
                if floor - y >= 16 {
                    return None;
                }
                cuts.push((at(y), Material::Stone));
                y -= 1;
            }
            for y in floor + 1..=wet.top {
                cuts.push((at(y), Material::Water));
            }
            // Only excavate through the local roof. A genuinely separate
            // overhanging shelf can stand above an open stream.
            for y in wet.top + 1..=wet.top + 36 {
                let c = at(y);
                let rock = highlands::material(seed, c) == Material::Stone;
                if rock
                    || world
                        .highlands_flora
                        .as_ref()
                        .is_some_and(|f| f.voxel(c).is_some())
                {
                    cuts.push((c, Material::Air));
                }
                if y >= wet.top + 12 && !rock {
                    break;
                }
                if y == wet.top + 36 {
                    return None;
                }
            }
            flows.push((
                [x as i32, z as i32],
                [(floor + 1) as i16, wet.top as i16, wet.flow[0], wet.flow[1]],
            ));
            if cuts.len() + network.spring.edits.len() > EDIT_LIMIT {
                return None;
            }
        }
        for (&[x, z], &top) in &banks {
            if runway.is_some_and(|r| r.contains_column(x, z)) {
                return None;
            }
            let mut p = Cell { x, y: top, z };
            while highlands::material(seed, p) != Material::Stone {
                if top - p.y >= 18 {
                    return None;
                }
                cuts.push((p, Material::Stone));
                p.y -= 1;
            }
        }
        if cuts.len() + network.spring.edits.len() > EDIT_LIMIT {
            return None;
        }
        // All validation precedes modifying the original spring. A failed
        // route leaves it untouched for another survey at a smaller scale.
        let keep = |k: &Xz| !bed.contains_key(k) && !banks.contains_key(k);
        network.spring.edits.retain(|(p, _)| keep(&[p.x, p.z]));
        network
            .flow
            .retain(|&[x, z], _| keep(&[x.into(), z.into()]));
        network.spring.edits.extend(cuts);
        network.flow.extend(flows);
        network.lakes = self.lakes;
        network.spillways = self.spillways;
        network.tributaries = self.tributaries;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn native_headwaters_lakes_and_spillways_feed_one_sill() {
        let mut world = World::highlands(44);
        let mut watershed = generate_watershed(&world, [53204, -94475]).unwrap();
        let edits = std::mem::take(&mut watershed.spring.edits);
        assert!(edits.len() <= EDIT_LIMIT);
        let count = edits.len();
        world.replay_terrain_edits(edits);
        assert_eq!(world.terrain_edits().len(), count);
        assert_eq!(watershed.tributaries.len(), 2);
        assert_eq!(watershed.lakes.len(), 2);
        assert_eq!(watershed.spillways.len(), 2);
        // Reachability in six native directions is stronger than checking
        // that a rendered diagonal appears to touch at a corner.
        let mut seen = HashSet::new();
        let mut stack = vec![watershed.spring.lip];
        while let Some(c) = stack.pop() {
            if !world.has_cell_override(c) || !world.contains_water(c) || !seen.insert(c) {
                continue;
            }
            stack.extend(neighbours([c.x, c.z]).map(|[x, z]| Cell { x, z, ..c }));
            stack.push(Cell { y: c.y + 1, ..c });
            stack.push(Cell { y: c.y - 1, ..c });
        }
        for p in &watershed.lakes {
            assert!(seen.contains(p));
            assert_eq!(world.material(Cell { y: p.y + 1, ..*p }), Material::Air);
        }
        for route in watershed.tributaries.iter().chain(&watershed.spillways) {
            assert!(route.iter().all(|p| seen.contains(p)));
            assert!(route.iter().any(|&p| watershed.current(p)[1] > 0.));
        }
        let lip = watershed.spring.lip;
        assert_eq!(watershed.current(lip), [0., 1.4]);
        let above = Cell {
            y: lip.y + 1,
            ..lip
        };
        let surface = watershed.surface_flow(above, above.y as f64 * voxel_size());
        assert_eq!(surface.velocity_mps, watershed.current(lip));
        assert!(surface.downhill_grade[1] >= 0.);
        assert_eq!(watershed.surface_flow(above, 0.).velocity_mps, [0.; 2]);
        assert_eq!(
            watershed.current(Cell {
                y: lip.y + 1,
                ..lip
            }),
            [0.; 2]
        );
        assert!(!seen.contains(&watershed.spring.pool));
    }
}
