//! Quasistatic cuts through authored rectangular decks. Reactions use simple
//! bearings between posts and a fixed root for each free overhang. The
//! rectangular section uses equal elastic modulus, with material-specific
//! failure at each native face. Unknown geometry falls back to connectivity.
use super::*;
use crate::mechanics::{density, joint_strength};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeamAxis {
    X,
    Z,
}

#[derive(Clone, Copy, Debug)]
pub struct BeamLoad {
    /// Contact anywhere inside the deck, in absolute native coordinates.
    pub cell: Cell,
    /// Downward point force, including gravity on any payload.
    pub newtons: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureMode {
    Compression,
    Tension,
    Shear,
}

#[derive(Clone, Copy, Debug)]
pub struct BeamStress {
    pub cell: Cell,
    pub mode: FailureMode,
    pub utilization: f64,
    pub moment_nm: f64,
    pub shear_n: f64,
    pub stress_pa: f64,
    pub strength_pa: f64,
}

impl BeamAxis {
    fn along(self, c: Cell) -> i64 {
        match self {
            Self::X => c.x,
            Self::Z => c.z,
        }
    }
    fn lateral(self) -> Self {
        match self {
            Self::X => Self::Z,
            Self::Z => Self::X,
        }
    }
    fn at(self, x: i64, y: i64, z: i64) -> Cell {
        match self {
            Self::X => Cell { x, y, z },
            Self::Z => Cell { x: z, y, z: x },
        }
    }
}

struct Deck {
    axis: BeamAxis,
    origin: Cell,
    length: usize,
    width: usize,
    depth: usize,
    bearings: Vec<usize>,
    force: Vec<f64>,
}

impl Deck {
    fn cell(&self, i: usize, j: usize, k: usize) -> Cell {
        self.axis.at(
            self.axis.along(self.origin) + i as i64,
            self.origin.y + j as i64,
            self.axis.lateral().along(self.origin) + k as i64,
        )
    }

    fn read(world: &World, seed: Cell, axis: BeamAxis, loads: &[BeamLoad]) -> Option<Self> {
        let solid = |p: Cell| world.is_constructed_solid(p);
        let pinned = |p: Cell| world.anchors.as_ref().is_some_and(|sites| {
            sites.contains(&(p.x, p.z, p.y))
        });
        if !solid(seed) {
            return None;
        }
        // Each bound is verified by an empty neighbor. Never accept a
        // truncated footprint or count a partly scanned section as solid.
        let extent = |a: BeamAxis, step: i64| {
            let mut x = a.along(seed);
            for _ in 0..=2048 {
                let next = x.checked_add(step)?;
                if !solid(a.at(next, seed.y, a.lateral().along(seed))) {
                    return Some(x);
                }
                x = next;
            }
            None
        };
        let left = extent(axis, -1)?;
        let right = extent(axis, 1)?;
        let side = axis.lateral();
        let low = extent(side, -1)?;
        let high = extent(side, 1)?;
        let length = (right - left + 1) as usize;
        let width = (high - low + 1) as usize;
        if length < 2 || length > 2048 || width > 128 {
            return None;
        }
        let mut depth = 1;
        while solid(Cell {
            y: seed.y.checked_add(depth)?,
            ..seed
        }) {
            depth += 1;
            if depth > 128 {
                return None;
            }
        }
        let depth = depth as usize;
        if length * width * depth > 262144 {
            return None;
        }
        let mut deck = Self {
            axis,
            origin: axis.at(left, seed.y, low),
            length,
            width,
            depth,
            bearings: Vec::new(),
            force: vec![0.; length],
        };
        let below = seed.y.checked_sub(1)?;
        let gravity = crate::voxel_size().powi(3) * 9.80665;
        let mut pier_budget = 262144usize;
        let mut substrate = SupportSearch::default();
        for i in 0..length {
            let mut bearing = false;
            for k in 0..width {
                let c = deck.cell(i, 0, k);
                let col = world.column(c.x, c.z);
                // A stump cut below the deck can stay attached above the
                // break. Its weight still loads the section, but it cannot
                // transmit a reaction to ground. Stop at unedited substrate.
                let mut pier = below;
                let mut mass = 0.;
                while solid(Cell { y: pier, ..c }) && !pinned(Cell { y: pier, ..c }) {
                    pier_budget = pier_budget.checked_sub(1)?;
                    mass += density(world.edits[&Cell { y: pier, ..c }]);
                    pier = pier.checked_sub(1)?;
                }
                if col.material_without_fluid(pier).is_blocking() {
                    bearing = true;
                } else if world.highlands_flora.is_some()
                    && world.blocking_material(Cell { y: pier, ..c }).is_blocking()
                {
                    // Only count a live trunk or formation if a direct path
                    // reaches a rooted span independently of this deck. An
                    // unresolved contact defers fracture to connectivity.
                    let at = Cell { y: pier, ..c };
                    if !world.visit_module_footings(at, &mut HashMap::new(), &|_, _| false, |q| {
                        substrate.column(world, q.x, q.z).iter()
                            .any(|s| s.bottom <= q.y && q.y <= s.top && s.rooted(world))
                    }) {
                        return None;
                    }
                    bearing = true;
                } else {
                    deck.force[i] += mass * gravity;
                }
                for j in 0..depth {
                    let p = deck.cell(i, j, k);
                    let m = *world.edits.get(&p)?;
                    if !m.is_blocking() {
                        return None;
                    }
                    bearing |= pinned(p);
                    deck.force[i] += density(m) * gravity;
                }
                // Test the perimeter once per column. An attached wall
                // or crossing beam needs a plate solve.
                for (edge, neighbor) in [
                    (k == 0, axis.at(left + i as i64, seed.y, low - 1)),
                    (k + 1 == width, axis.at(left + i as i64, seed.y, high + 1)),
                    (i == 0, axis.at(left - 1, seed.y, low + k as i64)),
                    (i + 1 == length, axis.at(right + 1, seed.y, low + k as i64)),
                ] {
                    if !edge {
                        continue;
                    }
                    let wall = world.column(neighbor.x, neighbor.z);
                    if (seed.y..seed.y + depth as i64)
                        .any(|y| wall.material_without_fluid(y).is_blocking())
                    {
                        return None;
                    }
                }
                if col
                    .material_without_fluid(seed.y + depth as i64)
                    .is_blocking()
                {
                    return None;
                }
            }
            if bearing {
                deck.bearings.push(i);
            }
        }
        for load in loads {
            let p = load.cell;
            if !load.newtons.is_finite()
                || load.newtons < 0.
                || !(left..=right).contains(&axis.along(p))
                || !(low..=high).contains(&side.along(p))
                || !(seed.y..seed.y + depth as i64).contains(&p.y)
            {
                return None;
            }
            deck.force[(axis.along(p) - left) as usize] += load.newtons;
        }
        if !deck.force.iter().sum::<f64>().is_finite() {
            return None;
        }
        Some(deck)
    }

    fn platform(world: &World, seed: Cell, loads: &[BeamLoad]) -> Option<Self> {
        Deck::read(world, seed, BeamAxis::X, loads)
            .filter(|d| d.length >= d.width)
            .or_else(|| Deck::read(world, seed, BeamAxis::Z, loads).filter(|d| d.length >= d.width))
    }

    fn peak(&self, world: &World) -> Option<BeamStress> {
        let edge = crate::voxel_size();
        let h = self.depth as f64 * edge;
        let area = h * self.width as f64 * edge;
        let inertia = area * h * h / 12.;
        let mut peak: Option<BeamStress> = None;
        // Sweep the free end toward a bearing, or one support to the next.
        // Running first moment avoids rescanning the deck for each face.
        let mut sweep = |start: usize, end: usize, supported: bool| {
            let n = start.abs_diff(end);
            if n == 0 || (supported && n == 1) {
                return;
            }
            let index = |k| if start < end { start + k } else { start - k };
            let mut shear = if supported {
                (0..n)
                    .map(|k| self.force[index(k)] * ((n - k) as f64 / n as f64))
                    .sum()
            } else {
                0.
            };
            let mut moment = 0.;
            for k in 0..n {
                let i = index(k);
                let next = index(k + 1);
                shear -= self.force[i];
                moment += shear * edge * 0.5;
                let cut = if supported && k == 0 { next } else { i };
                for j in 0..self.depth {
                    let bottom = j as f64 * edge - h / 2.;
                    let top = bottom + edge;
                    let near = 0f64.clamp(bottom, top);
                    let tau = 1.5 * shear.abs() / area * (1. - (2. * near / h).powi(2));
                    for z in 0..self.width {
                        let a = world.edits[&self.cell(i, j, z)];
                        let b = world.edits[&self.cell(next, j, z)];
                        let (ca, ta) = joint_strength(a);
                        let (cb, tb) = joint_strength(b);
                        let compression = ca.min(cb);
                        let tension = ta.min(tb);
                        let normal = |y: f64| moment * y / inertia;
                        let modes = [
                            (
                                FailureMode::Tension,
                                -normal(bottom).min(normal(top)),
                                tension,
                            ),
                            (
                                FailureMode::Compression,
                                normal(bottom).max(normal(top)),
                                compression,
                            ),
                            (
                                FailureMode::Shear,
                                tau,
                                crate::mechanics::shear_strength(a)
                                    .min(crate::mechanics::shear_strength(b)),
                            ),
                        ];
                        for (mode, stress_pa, strength_pa) in modes {
                            let utilization = stress_pa / strength_pa;
                            if peak.is_none_or(|p| utilization > p.utilization) {
                                peak = Some(BeamStress {
                                    cell: self.cell(cut, j, z),
                                    mode,
                                    utilization,
                                    moment_nm: moment,
                                    shear_n: shear,
                                    stress_pa,
                                    strength_pa,
                                });
                            }
                        }
                    }
                }
                moment += shear * edge * 0.5;
            }
        };
        sweep(0, *self.bearings.first()?, false);
        for pair in self.bearings.windows(2) {
            sweep(pair[0], pair[1], true);
        }
        sweep(self.length - 1, *self.bearings.last()?, false);
        peak
    }

    fn break_at(
        &self,
        world: &mut World,
        stress: BeamStress,
    ) -> (Vec<TerrainPiece>, Vec<DetachedVoxelBody>) {
        let i = (self.axis.along(stress.cell) - self.axis.along(self.origin)) as usize;
        let mut runs = Vec::new();
        let mut cells = Vec::new();
        for z in 0..self.width {
            for j in 0..self.depth {
                let c = self.cell(i, j, z);
                runs.push((c, c.y, world.edits[&c]));
                cells.push(c);
            }
        }
        world.set_batch(cells.iter().map(|&c| (c, Material::Air)));
        let (mut pieces, plants) = world.detach_packed(&cells);
        pieces.push(TerrainPiece {
            runs,
            count: cells.len(),
        });
        (pieces, plants)
    }
}

impl World {
    pub fn is_constructed_solid(&self, cell: Cell) -> bool {
        self.edits.point(&cell).is_some_and(|m| m.is_blocking())
    }

    /// Resolve a standing contact on an authored top face. Find the lowest
    /// common layer of its top course before following any individual pier.
    pub fn fracture_platform(
        &mut self,
        load: BeamLoad,
    ) -> Option<(BeamStress, Vec<TerrainPiece>, Vec<DetachedVoxelBody>)> {
        let top = load.cell;
        if !self.is_constructed_solid(top)
            || self.is_constructed_solid(Cell {
                y: top.y.checked_add(1)?,
                ..top
            })
        {
            return None;
        }
        let mut depth = 128;
        for axis in [BeamAxis::X, BeamAxis::Z] {
            for step in [-1, 1] {
                let mut p = top;
                for _ in 0..=2048 {
                    if !self.is_constructed_solid(p) {
                        break;
                    }
                    let mut d = 1;
                    while d < depth
                        && self.is_constructed_solid(Cell {
                            y: top.y.checked_sub(d)?,
                            ..p
                        })
                    {
                        d += 1;
                    }
                    depth = d;
                    if depth == 1 {
                        break;
                    }
                    p = axis.at(
                        axis.along(p).checked_add(step)?,
                        top.y,
                        axis.lateral().along(top),
                    );
                }
            }
        }
        let seed = Cell {
            y: top.y.checked_sub(depth - 1)?,
            ..top
        };
        let deck = Deck::platform(self, seed, &[load])?;
        let stress = deck.peak(self)?;
        if stress.utilization <= 1. {
            return None;
        }
        let (pieces, plants) = deck.break_at(self, stress);
        Some((stress, pieces, plants))
    }

    /// Seed at the lowest course of a rectangular, edited beam. Returns None
    /// for unsupported shapes, invalid loads or an absent load path.
    pub fn inspect_beam(
        &self,
        seed: Cell,
        axis: BeamAxis,
        loads: &[BeamLoad],
    ) -> Option<BeamStress> {
        Deck::read(self, seed, axis, loads)?.peak(self)
    }

    /// Fail the worst cross section once. Like excavate_loaded, transfers
    /// ownership of every removed voxel, including the broken section.
    pub fn fracture_beam(
        &mut self,
        seed: Cell,
        axis: BeamAxis,
        loads: &[BeamLoad],
    ) -> Option<(BeamStress, Vec<TerrainPiece>, Vec<DetachedVoxelBody>)> {
        let deck = Deck::read(self, seed, axis, loads)?;
        let stress = deck.peak(self)?;
        if stress.utilization <= 1. {
            return None;
        }
        let (pieces, plants) = deck.break_at(self, stress);
        Some((stress, pieces, plants))
    }
}

impl World {
    // Run after the vertical foundation pass, when the remaining deck
    // loads are known. Each rectangular floor is examined once. Natural
    // rock and tree cuts do not need a beam search.
    pub(super) fn resolve_beam_cuts(
        &mut self,
        changed: &[Cell],
        pieces: &mut Vec<TerrainPiece>,
        plants: &mut Vec<DetachedVoxelBody>,
    ) -> bool {
        if !self.edits.has_blockers() {
            return false;
        }
        let mut fractured = false;
        let mut seeds = Vec::new();
        for &c in changed {
            if self.edits.get(&c) != Some(&Material::Air) {
                continue;
            }
            // Ascend a narrow post to the first wider course. Bound this
            // walk and never assume an incomplete column is a beam.
            for dy in 1..=512 {
                let Some(y) = c.y.checked_add(dy) else {
                    break;
                };
                let seed = Cell { y, ..c };
                if !self.is_constructed_solid(seed) {
                    break;
                }
                if sides(seed.x, seed.z).any(|(x, z)| self.is_constructed_solid(Cell { x, y, z })) {
                    seeds.push(seed);
                    break;
                }
            }
        }
        seeds.sort_unstable();
        seeds.dedup();
        let mut examined = HashSet::new();
        for seed in seeds {
            if examined.contains(&seed) {
                continue;
            }
            let Some(deck) = Deck::platform(self, seed, &[]) else {
                // A malformed footprint cannot be accepted from any
                // other seed in this connected course. Avoid quadratic
                // scans if a whole wall underneath was removed at once.
                let mut queue = VecDeque::from([seed]);
                examined.insert(seed);
                let mut budget = 262144;
                'course: while let Some(c) = queue.pop_front() {
                    for (x, z) in sides(c.x, c.z) {
                        let p = Cell { x, z, ..c };
                        if !examined.contains(&p) && self.is_constructed_solid(p) {
                            if budget == 0 {
                                break 'course;
                            }
                            budget -= 1;
                            examined.insert(p);
                            queue.push_back(p);
                        }
                    }
                }
                continue;
            };
            for i in 0..deck.length {
                for k in 0..deck.width {
                    examined.insert(deck.cell(i, 0, k));
                }
            }
            if let Some(stress) = deck.peak(self).filter(|s| s.utilization > 1.) {
                let (rocks, foliage) = deck.break_at(self, stress);
                fractured = true;
                pieces.extend(rocks);
                plants.extend(foliage);
            }
        }
        fractured
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bridge(axis: BeamAxis, length: i64, depth: i64, material: Material) -> (World, Cell) {
        let mut world = World::new(7);
        let seed = axis.at(300, 160, 300);
        world.set_batch(
            (0..length)
                .flat_map(|i| (0..depth).map(move |j| (axis.at(300 + i, 160 + j, 300), material))),
        );
        for x in [300, 300 + length - 1] {
            world.set_batch((-32..160).map(|y| (axis.at(x, y, 300), Material::Stone)));
        }
        (world, seed)
    }

    #[test]
    fn occupied_anchor_bearings_follow_a_cut_and_rebuild() {
        let axis = BeamAxis::X;
        let p = |x, y| axis.at(x, y, -4);
        let mut w = World::empty(8).with_anchors([p(-10, -2), p(10, 0)]).unwrap();
        w.set_batch((-10..=10).map(|x| (p(x, 0), Material::Wood))
            .chain([(-1, Material::Stone), (-2, Material::Ice)].map(|(y, m)| (p(-10, y), m))));
        let peak = |w: &World| w.inspect_beam(p(0, 0), axis, &[]).unwrap().utilization;
        let balanced = peak(&w);
        w.set(p(-10, -2), Material::Air);
        assert!(peak(&w) > balanced);
        assert!(w.detach_packed(&[p(-10, -2)]).0.is_empty());
        w.set(p(-10, -2), Material::Ice);
        assert_eq!(peak(&w), balanced);
        w.set(p(-10, -1), Material::Air);
        assert!(peak(&w) > balanced);
        assert_eq!(w.material(p(-10, -2)), Material::Ice);
    }

    #[test]
    fn disjoint_cuts_can_unload_a_beam_before_publication() {
        let p = |x, y| Cell { x, y, z: 0 };
        let cut = p(16, -1);
        let mut world = World::empty(8)
            .with_anchors([p(0, 0), p(32, 0), cut])
            .unwrap();
        // The middle pier initially carries two stone weights. Cutting it
        // breaks just the deck between them. Each end remains anchored.
        let weights: Vec<_> = [12, 20].into_iter()
            .flat_map(|x| (-96..0).map(move |y| p(x, y)))
            .collect();
        world.set_batch((0..=32).map(|x| (p(x, 0), Material::Wood))
            .chain([(cut, Material::Stone)])
            .chain(weights.iter().map(|&c| (c, Material::Stone))));
        let peak = |w: &World| w.inspect_beam(p(16, 0), BeamAxis::X, &[]).unwrap().utilization;
        assert!(peak(&world) < 1.);
        world.set(cut, Material::Air);
        assert!(peak(&world) > 1.);
        let mut worker = world.clone();
        let mut cache = SupportCache::default();
        let (parts, _) = worker.excavate_loaded_cached(&[cut], &mut cache);
        assert!(cache.fractured_under_load());
        assert_eq!(parts.iter().map(TerrainPiece::len).sum::<usize>(), 1);
        let chip = parts[0].pivot();
        assert_eq!(chip.y, 0);
        assert!(weights.iter().all(|&c| worker.material(c) == Material::Stone));

        // A disjoint live edit removes the load without touching the chip.
        // Replaying both cuts on the new branch must preserve that wood.
        world.set_batch(weights.iter().map(|&c| (c, Material::Air)));
        assert!(peak(&world) < 1.);
        let mut changed = weights;
        changed.push(cut);
        assert!(world.excavate_loaded_cached(&changed, &mut cache).0.is_empty());
        assert!(!cache.fractured_under_load());
        assert_eq!(world.material(chip), Material::Wood);
    }

    #[test]
    fn point_load_matches_statics_and_deeper_beam_survives() {
        let edge = crate::voxel_size();
        for axis in [BeamAxis::X, BeamAxis::Z] {
            let (mut world, seed) = bridge(axis, 65, 1, Material::Wood);
            let p = axis.at(332, 160, 300);
            let loads = [BeamLoad {
                cell: p,
                newtons: 500.,
            }];
            let quiet = world.inspect_beam(seed, axis, &[]).unwrap();
            let loaded = world.inspect_beam(seed, axis, &loads).unwrap();
            assert_eq!(loaded.mode, FailureMode::Tension);
            let delta = 250. * 31.5 * edge;
            assert!((loaded.moment_nm - quiet.moment_nm - delta).abs() < 1e-9);
            assert!(quiet.utilization < 1. && loaded.utilization > 1.);
            let (deep, _) = bridge(axis, 65, 2, Material::Wood);
            assert!(deep.inspect_beam(seed, axis, &loads).unwrap().utilization < 1.);
            let (stress, pieces, _) = world.fracture_beam(seed, axis, &loads).unwrap();
            assert_eq!(pieces.iter().map(TerrainPiece::len).sum::<usize>(), 1);
            assert_eq!(world.material(stress.cell), Material::Air);
        }
    }

    #[test]
    fn cutting_bearing_breaks_loaded_beam_and_preserves_every_voxel() {
        let axis = BeamAxis::Z;
        let (mut world, seed) = bridge(axis, 40, 1, Material::Stone);
        // Broad enough foundation to survive the eccentric load.
        let cut = axis.at(339, 159, 300);
        world.set_batch(
            (301..=307)
                .flat_map(|x| (-32..160).map(move |y| (axis.at(x, y, 300), Material::Stone))),
        );
        assert!(world.inspect_beam(seed, axis, &[]).unwrap().utilization < 1.);
        // A lower cut leaves four cells hanging below the deck.
        let mut low = world.clone();
        let lower = Cell {
            y: cut.y - 4,
            ..cut
        };
        low.set(lower, Material::Air);
        let (parts, _) = low.excavate_loaded(&[lower]);
        assert_eq!(parts.iter().map(TerrainPiece::len).sum::<usize>(), 36);
        world.set(cut, Material::Air);
        assert!(world.inspect_beam(seed, axis, &[]).unwrap().utilization > 1.);
        let (pieces, _) = world.excavate_loaded(&[cut]);
        assert_eq!(pieces.iter().map(TerrainPiece::len).sum::<usize>(), 32);
        assert!(pieces
            .iter()
            .flat_map(TerrainPiece::cells)
            .all(|v| v.material == Material::Stone && world.material(v.cell) == Material::Air));
        assert!(world.excavate_loaded(&[cut]).0.is_empty());
    }

    #[test]
    fn shear_and_invalid_loads() {
        let axis = BeamAxis::X;
        let (mut world, seed) = bridge(axis, 3, 6, Material::Wood);
        let cell = axis.at(301, 160, 300);
        let stress = world
            .inspect_beam(
                seed,
                axis,
                &[BeamLoad {
                    cell,
                    newtons: 100_000.,
                }],
            )
            .unwrap();
        assert_eq!(stress.mode, FailureMode::Shear);
        assert!(stress.utilization > 1.);
        let before = world.revision();
        assert!(world
            .fracture_beam(
                seed,
                axis,
                &[BeamLoad {
                    cell,
                    newtons: f64::NAN
                }]
            )
            .is_none());
        assert_eq!(world.revision(), before);
    }
}
