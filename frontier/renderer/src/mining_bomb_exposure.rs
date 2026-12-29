//! Pressure reaches a sampled patch on an actual posed solid. Bounds only
//! reject candidates. Native rays decide exposure in the pre-cut scene.
use super::*;
use crate::{aircraft::hull::Hull, aircraft_damage::FragmentStructure};

// Branch and bound on the native bricks. Even a dense mountain usually
// needs just the nearest brick and an occasional tie at a seam. A shared
// payload can occur at many positions, so visit placements, not word IDs.
fn nearest(body: &FallingBody, source: DVec3, reach: f64) -> Option<IVec3> {
    let bricks = &body.grids.grid;
    let half = DVec3::splat(0.5);
    let bounds = |i: usize| {
        let (lo, [x, y, z, _]) = bricks[i].block();
        let hi = lo + IVec3::new(x as i32, y as i32, z as i32) - IVec3::ONE;
        let p = source.clamp(lo.as_dvec3() - half, hi.as_dvec3() + half);
        (source.distance_squared(p), lo, hi)
    };
    let first = (0..bricks.len()).min_by(|&a, &b| bounds(a).0.total_cmp(&bounds(b).0))?;
    let mut limit = reach * reach;
    let mut best = None;
    for i in std::iter::once(first).chain((0..bricks.len()).filter(|&i| i != first)) {
        let (d2, lo, hi) = bounds(i);
        if d2 >= limit {
            continue;
        }
        let solid = |p| {
            let word = bricks[i].sample(p, &body.grids.cells);
            Material::ALL[(word >> 24) as usize].is_blocking()
        };
        let p = source.round().as_ivec3().clamp(lo, hi);
        if solid(p) {
            limit = d2;
            best = Some(p);
            continue;
        }
        // At most one 16³ brick per failed bound. Include seams, holes
        // and sparse foliage without traversing the body's empty extent.
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                for x in lo.x..=hi.x {
                    let p = IVec3::new(x, y, z);
                    let gap = ((source - p.as_dvec3()).abs() - half).max(DVec3::ZERO);
                    let d2 = gap.length_squared();
                    if d2 < limit && solid(p) {
                        limit = d2;
                        best = Some(p);
                    }
                }
            }
        }
    }
    best
}

struct Candidate<'a> {
    owner: Owner,
    id: u64,
    rotation: glam::DQuat,
    min: DVec3,
    max: DVec3,
    surface: Surface<'a>,
}

enum Surface<'a> {
    Grid(Grid<'a>),
    Aircraft {
        hull: Box<Hull>,
        wreck: Option<&'a FragmentStructure>,
        source: DVec3,
    },
}

#[derive(Clone, Copy)]
enum Cells<'a> {
    Body(&'a FallingBody),
    Chip(&'a Loose),
    Cube(f64),
}

struct Grid<'a> {
    cells: Cells<'a>,
    source: DVec3,
    edge: f64,
    anchor: IVec3,
    single: bool,
}

struct Sample {
    cell: Cell,
    distance: f64,
    incidence: f64,
}

fn chip_cells(chip: &Loose) -> impl Iterator<Item = IVec3> + '_ {
    chip.voxels.iter().enumerate().filter_map(move |(i, voxel)| {
        chip.materials.as_ref().is_none_or(|m| m[i].is_blocking()).then_some(voxel.cell)
    })
}

// Loose chips are small voxel lists without a grid index. Intersect their
// actual local cubes, including authored tool edges. This also avoids a
// potentially long grid walk through empty space to a single tiny chip.
fn trace_cubes(
    cells: impl IntoIterator<Item = IVec3>, edge: f64, origin: DVec3, ray: DVec3, limit: f64,
) -> Option<Sample> {
    let mut nearest = limit / edge;
    let mut hit = None;
    'cube: for p in cells {
        let delta = p.as_dvec3() - origin;
        let mut enter = 0.;
        let mut exit = f64::INFINITY;
        let mut incidence = 1.;
        for k in 0..3 {
            if ray[k] == 0. {
                // As in native DDA, the positive cell owns a parallel face.
                if delta[k] <= -0.5 || delta[k] > 0.5 {
                    continue 'cube;
                }
                continue;
            }
            let face = 0.5 * ray[k].signum();
            let near = (delta[k] - face) / ray[k];
            if near > enter {
                enter = near;
                incidence = ray[k].abs();
            }
            exit = exit.min((delta[k] + face) / ray[k]);
            if enter >= exit || enter > nearest {
                continue 'cube;
            }
        }
        nearest = enter;
        hit = Some(Sample { cell: offset(Cell::default(), p), distance: enter * edge, incidence });
    }
    hit
}

impl<'a> Candidate<'a> {
    fn grid(
        owner: Owner, id: u64, cells: Cells<'a>, (center, q): (DVec3, Quat),
        origin: DVec3, reach: f64,
    ) -> Option<Self> {
        let (pivot, edge, single) = match cells {
            Cells::Body(body) => (body.contact_grid().0, voxel_size(),
                body.grids.grid.len() == 1 && body.grids.cells.len() == 1),
            Cells::Chip(chip) => {
                let radius = f64::from(chip.body.shape.size.length());
                if center.distance_squared(origin) > (reach + radius).powi(2) {
                    return None;
                }
                (chip.local_center, f64::from(chip.edge), chip.voxels.len() == 1)
            }
            Cells::Cube(edge) => (Vec3::ZERO, edge, true),
        };
        let rotation = q.as_dquat().normalize();
        let source = (pivot.as_dvec3() + rotation.conjugate() * (origin - center)) / edge;
        let (anchor, lo, hi) = match cells {
            Cells::Body(body) => {
                let (_, lo, hi) = body.contact_grid();
                (nearest(body, source, reach / edge)?, lo, hi)
            }
            Cells::Chip(chip) => {
                let mut lo = IVec3::splat(i32::MAX);
                let mut hi = IVec3::splat(i32::MIN);
                let mut bound = (reach / edge).powi(2);
                let mut best = None;
                for p in chip_cells(chip) {
                    lo = lo.min(p);
                    hi = hi.max(p);
                    let gap = ((source - p.as_dvec3()).abs() - 0.5).max(DVec3::ZERO);
                    let d2 = gap.length_squared();
                    if d2 < bound {
                        bound = d2;
                        best = Some(p);
                    }
                }
                (best?, lo, hi)
            }
            Cells::Cube(_) => (IVec3::ZERO, IVec3::ZERO, IVec3::ZERO),
        };
        let middle = (lo.as_dvec3() + hi.as_dvec3()) * (edge * 0.5) - pivot.as_dvec3();
        let half = (hi.as_dvec3() - lo.as_dvec3() + 1.) * (edge * 0.5);
        let at = center + rotation * middle;
        let extent = DMat3::from_quat(rotation).abs() * half + edge * 0.001;
        Some(Self {
            owner, id, rotation, min: at - extent, max: at + extent,
            surface: Surface::Grid(Grid { cells, source, edge, anchor, single }),
        })
    }

    fn aircraft(
        owner: Owner, id: u64, hull: Hull, wreck: Option<&'a FragmentStructure>,
        (center, rotation): (DVec3, glam::DQuat), origin: DVec3, reach: f64,
    ) -> Option<Self> {
        let source = rotation.conjugate() * (origin - center);
        let (lo, hi) = hull.pressure_bounds();
        if lo.cmpgt(hi).any() || source.distance_squared(source.clamp(lo, hi)) >= reach * reach {
            return None;
        }
        let at = center + rotation * ((lo + hi) * 0.5);
        let extent = DMat3::from_quat(rotation).abs() * ((hi - lo) * 0.5);
        Some(Self {
            owner, id, rotation, min: at - extent, max: at + extent,
            surface: Surface::Aircraft { hull: Box::new(hull), wreck, source },
        })
    }

    fn blocks(&self, ray: DVec3, distance: f64, first: bool) -> bool {
        match &self.surface {
            Surface::Grid(grid) => grid.trace(ray, distance).is_some_and(|hit| {
                hit.distance < distance || (first && hit.distance == distance)
            }),
            Surface::Aircraft { hull, source, wreck } => {
                hull.blocks_pressure(*source, *source + ray * distance, *wreck)
            }
        }
    }
}

impl Grid<'_> {
    fn trace(&self, ray: DVec3, limit: f64) -> Option<Sample> {
        match self.cells {
            Cells::Chip(chip) => trace_cubes(chip_cells(chip), self.edge, self.source, ray, limit),
            Cells::Cube(_) => trace_cubes([IVec3::ZERO], self.edge, self.source, ray, limit),
            Cells::Body(body) => {
                let local = (self.source + 0.5) * self.edge;
                let hit = frontier_world::raycast_cells(
                    local.to_array(), ray.to_array(), limit, |c| body.local_material(c),
                )?;
                let incidence = if hit.normal == [0; 3] {
                    1.
                } else {
                    IVec3::from_array(hit.normal).as_dvec3().dot(ray).abs()
                };
                Some(Sample { cell: hit.cell, distance: hit.distance, incidence })
            }
        }
    }

    fn samples(&self, reach: f64, mut sample: impl FnMut(Feature, DVec3, f64, f64)) {
        // A local 3x3 pressure footprint, oriented by the nearest solid.
        // Trace back into each native square so holes and self-shadow count.
        let axis = dominant((self.anchor.as_dvec3() - self.source).abs());
        let u = DIRECTIONS[2 * ((axis + 1) % 3)];
        let v = DIRECTIONS[2 * ((axis + 2) % 3)];
        let width = if self.single { 0 } else { 1 };
        for a in -width..=width {
            for b in -width..=width {
                let p = self.anchor.wrapping_add(u * a + v * b);
                let cell = offset(Cell::default(), p);
                if let Cells::Body(body) = self.cells {
                    if body.local_material(cell).is_none() {
                        continue;
                    }
                }
                let delta = p.as_dvec3() - self.source;
                let half = DVec3::splat(0.5);
                let closest = delta - delta.clamp(-half, half);
                let margin = reach / self.edge - closest.length();
                if margin <= 0. {
                    continue;
                }
                // Aim slightly inside the cube, still inside the sphere
                // even if only a corner is in range. Resolve exact ties
                // with the same native DDA as terrain and projectile rays.
                let ray = closest.lerp(delta, margin.min(0.5)).try_normalize().unwrap_or(DVec3::Y);
                let Some(hit) = self.trace(ray, reach) else { continue };
                if hit.cell == cell && hit.distance < reach {
                    sample(Feature::Cell(cell), ray, hit.distance, self.edge * self.edge * hit.incidence);
                }
            }
        }
    }
}

// A temporary binary bounding hierarchy avoids all-pairs ray tests when a
// blast reaches many small pieces. A miss skips an entire contiguous branch.
struct Shield {
    min: DVec3,
    max: DVec3,
    next: usize,
    slot: Option<usize>,
}

impl Shield {
    fn build(out: &mut Vec<Self>, slots: &mut [usize], pieces: &[Candidate]) {
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = DVec3::splat(f64::NEG_INFINITY);
        for &i in slots.iter() {
            min = min.min(pieces[i].min);
            max = max.max(pieces[i].max);
        }
        let root = out.len();
        let slot = (slots.len() == 1).then_some(slots[0]);
        out.push(Self { min, max, slot, next: 0 });
        if slot.is_none() {
            let axis = dominant(max - min);
            let mid = slots.len() / 2;
            let key = |i: usize| pieces[i].min[axis] + pieces[i].max[axis];
            slots.select_nth_unstable_by(mid, |&a, &b| key(a).total_cmp(&key(b)));
            let (left, right) = slots.split_at_mut(mid);
            Self::build(out, left, pieces);
            Self::build(out, right, pieces);
        }
        out[root].next = out.len();
    }

    fn blocked(
        nodes: &[Self], pieces: &[Candidate], skip: usize,
        origin: DVec3, direction: DVec3, distance: f64,
    ) -> bool {
        let end = origin + direction * distance;
        let mut i = 0;
        while let Some(node) = nodes.get(i) {
            if node.slot == Some(skip)
                || !crate::physics::meets_box(origin, end, node.min, node.max)
            {
                i = node.next;
                continue;
            }
            if let Some(slot) = node.slot {
                let other = &pieces[slot];
                let ray = other.rotation.conjugate() * direction;
                if other.blocks(ray, distance, slot < skip) {
                    return true;
                }
            }
            i += 1;
        }
        false
    }
}

fn dominant(v: DVec3) -> usize {
    if v.x >= v.y && v.x >= v.z { 0 } else if v.y >= v.z { 1 } else { 2 }
}

fn aircraft<'a>(
    pieces: &mut Vec<Candidate<'a>>, flight: &'a FlightScene<'_>, origin: DVec3, reach: f64,
) {
    if let Some((plane, pose)) = flight.aircraft() {
        let node = plane.node(pose);
        let radius = f64::from(Hull::broad_radius(plane, pose));
        if node.center.distance_squared(origin) <= (reach + radius).powi(2) {
            let axes = crate::aircraft::axes(pose);
            let rotation = Quat::from_mat3(&axes).as_dquat().normalize();
            pieces.extend(Candidate::aircraft(
                Owner::Aircraft, node.id, Hull::new(plane, pose), None,
                (pose.position, rotation), origin, reach,
            ));
        }
    }
    // Wreckage owners have a conservative radius certificate. Whole parts
    // retain frozen joints, flex and exact exclusions. Independent ejected
    // cells no longer participate in their former station's pressure.
    for (slot, part) in flight.wreckage.bodies.iter().enumerate() {
        let pose = part.pose;
        if pose.center.distance_squared(origin) > (reach + part.shape.probe_radius).powi(2) {
            continue;
        }
        let owner = Owner::Wreckage(slot);
        if let Some(wreck) = &part.source {
            pieces.extend(Candidate::aircraft(
                owner, part.runtime_id, wreck.hull(part.shape.center), Some(wreck),
                (pose.center, pose.orientation.as_dquat().normalize()), origin, reach,
            ));
        } else if part.shape.collision_points.is_empty() {
            pieces.extend(Candidate::grid(
                owner, part.runtime_id, Cells::Cube(f64::from(part.shape.size.x)),
                (pose.center, pose.orientation), origin, reach,
            ));
        }
    }
}

#[derive(Default)]
struct Resultant {
    sum: DVec3,
    strongest: f64,
    face: Option<(Feature, DVec3)>,
}

impl Resultant {
    fn finish(self, owner: Owner, id: u64) -> Option<Target> {
        let (feature, point) = self.face?;
        Some(Target {
            owner, id, feature, point, direction: self.sum.try_normalize()?,
            weight: self.sum.length().min(1.),
        })
    }
}

pub(super) fn gather(
    world: &World, scene: &Mining, mounted: Option<u64>, origin: DVec3, reach: f64,
    flight: Option<&FlightScene<'_>>, vessel: Option<&(crate::rowboat::Boat, Mining)>,
) -> Vec<Target> {
    // The settled index has 2 m buckets in XZ plus the live moving slots.
    // For a large radius, scanning actual owners costs less than empty sky.
    let bodies = &scene.detached;
    let mut slots = if reach * reach >= bodies.len() as f64 {
        bodies.iter().enumerate().filter_map(|(i, b)| b.within(origin, reach).then_some(i)).collect()
    } else {
        scene.contacts.near(bodies, origin, (reach as f32).next_up())
    };
    let mut pieces: Vec<_> = slots.drain(..).filter_map(|i| {
        let b = &bodies[i];
        Candidate::grid(Owner::Body(i), b.id, Cells::Body(b), b.world_pose(), origin, reach)
    }).collect();
    // Indexed sleepers, active chips and additions pending their first tick
    // share one local query. Inventory pieces are outside the scene.
    scene.debris.near_walk(origin, DVec3::splat(reach), scene.fractures.len(), &mut slots);
    pieces.extend(slots.drain(..).filter_map(|i| {
        let chip = &scene.fractures[i];
        let pose = chip.body.pose;
        Candidate::grid(Owner::Chip(i), chip.body.runtime_id, Cells::Chip(chip),
            (pose.center, pose.orientation), origin, reach)
    }));
    if let Some(flight) = flight {
        aircraft(&mut pieces, flight, origin, reach);
    }
    if let Some((boat, grids)) = vessel {
        // These three grids are kinematic geometry. The loaded boat is
        // their only mass owner. Use the integrator pose even before paint.
        for (b, (pivot, q)) in grids.detached.iter().zip(boat.poses()) {
            let center = pivot + (q * b.contact_grid().0).as_dvec3();
            if center.distance_squared(origin) <= (reach + f64::from(b.contact_radius())).powi(2) {
                pieces.extend(Candidate::grid(Owner::Boat, boat.node().id, Cells::Body(b),
                    (center, q), origin, reach));
            }
        }
    }
    let mut shields = Vec::new();
    if pieces.len() > 1 {
        slots.extend(0..pieces.len());
        shields.reserve(2 * slots.len() - 1);
        Shield::build(&mut shields, &mut slots, &pieces);
    }
    let mut terrain = destruction::CollisionCells::default();
    let mut targets = Vec::new();
    let mut boat_patch = Resultant::default();
    for (slot, piece) in pieces.iter().enumerate() {
        if mounted == Some(piece.id) {
            continue;
        }
        let mut patch = Resultant::default();
        let hit = if piece.owner == Owner::Boat { &mut boat_patch } else { &mut patch };
        let mut sample = |feature: Feature, ray: DVec3, distance: f64, area: f64| {
            let direction = piece.rotation * ray;
            if frontier_world::raycast_cells(
                origin.to_array(), direction.to_array(), distance,
                |c| terrain.blocking(world, c),
            ).is_some() || Shield::blocked(&shields, &pieces, slot, origin, direction, distance) {
                return;
            }
            let d2 = distance * distance;
            let weight = area / (d2 + BODY_RADIUS * BODY_RADIUS) * (1. - d2 / (reach * reach)).powi(2);
            hit.sum += direction * weight;
            if weight > hit.strongest {
                hit.strongest = weight;
                hit.face = Some((feature, origin + direction * distance));
            }
        };
        match &piece.surface {
            Surface::Grid(grid) => grid.samples(reach, sample),
            Surface::Aircraft { hull, source, wreck } => {
                hull.pressure_samples(*source, reach, *wreck, |node, ray, distance, area| {
                    sample(Feature::Station(node), ray, distance, area)
                });
            }
        }
        if piece.owner != Owner::Boat {
            targets.extend(patch.finish(piece.owner, piece.id));
        }
    }
    if let Some((boat, _)) = vessel {
        targets.extend(boat_patch.finish(Owner::Boat, boat.node().id));
    }
    targets
}
