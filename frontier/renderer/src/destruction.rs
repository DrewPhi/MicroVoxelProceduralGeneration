//! Free voxel fragments and their interaction with canonical terrain. World
//! positions stay in f64; collision offsets and rigid-body state use metres.
use bytemuck::{Pod, Zeroable};
use frontier_world::{Cell, Material, RayHit, World};
use glam::{DVec3, Mat3, Quat, Vec3};
use std::{collections::{BTreeSet, HashMap}, sync::Arc};

pub use crate::physics::GRAVITY;
const CONTACT_SKIN: f64 = 0.002;

#[derive(Default)]
pub struct Clearance {
    // Inner tile plus an overlap for moving and rotating bodies.
    source: Option<World>,
    tiles: [Option<Roof>; 8],
    pub(crate) terrain: crate::aircraft::hull::TerrainPages,
}

#[derive(Clone, Copy)]
struct Roof {
    tile: [i64; 2],
    natural: f64,
    edited: Option<(u64, f64)>,
}

impl Clearance {
    pub fn sky(&mut self, world: &World, from: DVec3, to: DVec3, radius: f64) -> bool {
        if world.is_highlands() {
            return frontier_world::highlands::clear_sweep(world, from.to_array(), to.to_array(), radius);
        }
        use frontier_world::{
            affine_bounds::{bound_native_height, ColumnBox},
            vegetation,
        };
        let Some(terrain) = world
            .fbm_terrain()
            .filter(|_| world.topology_base_cells().is_none())
        else {
            return false;
        };
        let edge = frontier_world::voxel_size();
        let side = (64. / edge).ceil() as i64;
        let margin = (16. / edge).ceil() as i64;
        let center = Cell::from_meters(from.to_array());
        let tile = [center.x.div_euclid(side), center.z.div_euclid(side)];
        let min = tile.map(|t| t * side - margin);
        let max = min.map(|v| v + side + margin * 2);
        let inside = from.min(to) - radius;
        let outside = from.max(to) + radius;
        if inside.x < min[0] as f64 * edge
            || inside.z < min[1] as f64 * edge
            || outside.x > max[0] as f64 * edge
            || outside.z > max[1] as f64 * edge
        {
            return false;
        }
        if self.source.as_ref().is_none_or(|source| !world.shares_source_lineage(source)) {
            self.source = Some(world.clone());
            self.tiles.fill(None);
        }
        let index = ((tile[0] as usize).wrapping_mul(5) ^ tile[1] as usize) % self.tiles.len();
        let slot = &mut self.tiles[index];
        if slot.is_none_or(|r| r.tile != tile) {
            let (reach, plant_height) = if world.module_flora_enabled() {
                use frontier_world::module_flora;
                static HEIGHT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
                let max_y = *HEIGHT.get_or_init(|| module_flora::templates().iter()
                    .map(|model| model.max.y).max().unwrap_or(0));
                (module_flora::TREE_RADIUS + 2, max_y + 3)
            } else if world.vegetation_enabled() {
                (vegetation::MAX_PLANT_RADIUS_CELLS + 2, vegetation::MAX_PLANT_HEIGHT_CELLS + 3)
            } else {
                (1, 0)
            };
            let columns = ColumnBox {
                min: min.map(|v| v - reach),
                size_cells: [(side + 2 * (margin + reach)) as u32; 2],
            };
            let mut natural = bound_native_height(terrain, columns, Default::default())
                .map_or(f64::INFINITY, |bound| bound.height_range[1]);
            natural += plant_height as f64 * edge;
            // Volume formations can extend above the heightfield certificate.
            if world.raised_formations_intersect_columns(min, max) {
                natural = f64::INFINITY;
            }
            *slot = Some(Roof { tile, natural, edited: None });
        }
        let roof = slot.as_mut().unwrap();
        if inside.y <= roof.natural + edge {
            return false;
        }
        if roof.edited.is_none_or(|(revision, _)| revision != world.revision()) {
            let edits = world.edit_cells_in_bounds(
                Cell { x: min[0], y: (roof.natural / edge).floor() as i64, z: min[1] },
                Cell { x: max[0], y: i64::MAX, z: max[1] },
            );
            let mut high = roof.natural;
            for cell in edits {
                if world.material(cell).is_blocking() {
                    high = high.max((cell.y as f64 + 1.) * edge);
                }
            }
            roof.edited = Some((world.revision(), high + edge));
        }
        inside.y > roof.edited.unwrap().1
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
}

#[path = "fragment_water.rs"]
mod fragment_water;
pub(crate) use fragment_water::{Samples, Exchange};

#[path = "wreckage_contacts.rs"]
mod wreckage_contacts;
pub(crate) use wreckage_contacts::CellGroup;
#[cfg(test)]
pub(crate) use wreckage_contacts::test_hull;

pub struct Shape {
    pub(crate) collision_points: Box<[CellGroup]>,
    pub(crate) wet: Samples,
    pub(crate) probe_radius: f64,
    pub vertices: Vec<Vertex>,
    pub probes: Vec<Vec3>,
    pub center: Vec3,
    pub size: Vec3,
    pub mass: f32,
    pub inverse_inertia: Mat3,
    pub pressure_centers: [Vec3; 6],
}

// The segment between two rotated probes stays inside this radius of
// the center sweep. The posed box may exclude the rest-mass center,
// for example on an articulated gear fragment.
pub(crate) fn probe_radius(probes: impl Iterator<Item = Vec3>) -> f64 {
    let mut squared = 0_f32;
    for p in probes {
        if !p.is_finite() {
            return f64::INFINITY;
        }
        squared = squared.max(p.length_squared());
    }
    f64::from(squared.sqrt())
}

/// Project exposed faces onto each principal direction once at creation.
/// The centers of those projections provide pressure arms during flight.
pub fn pressure_centers(vertices: &[Vertex]) -> [Vec3; 6] {
    let mut areas = [0_f32; 6];
    let mut centers = [Vec3::ZERO; 6];
    for face in vertices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(face[i].position));
        let center = (a + b + c) / 3.;
        let vector = (b - a).cross(c - a).abs() * 0.5;
        let normal = Vec3::from_array(face[0].normal);
        for axis in 0..3 {
            let index = axis * 2 + usize::from(normal[axis] < 0.);
            areas[index] += vector[axis];
            centers[index] += center * vector[axis];
        }
    }
    std::array::from_fn(|i| centers[i] / areas[i].max(1e-8))
}

#[derive(Clone, Copy)]
pub struct Pose {
    pub center: DVec3,
    pub orientation: Quat,
}

#[derive(Clone, Copy)]
pub struct Contact {
    pub hit: RayHit,
    pub point: DVec3,
    pub normal: Vec3,
    pub fraction: f64,
    pub local: Vec3,
    pub node: usize,
}

/// Point sweeps on the occupied boundary. Long travel keeps the same solid
/// voxel query as near travel. Nodes can supply separate contact offsets.
pub fn sweep(
    world: &World,
    before: Pose,
    after: Pose,
    probes: impl IntoIterator<Item = (usize, Vec3)>,
) -> Option<Contact> {
    sweep_sampled(before, after, probes, |c| world.blocking_hit(c))
}

pub(crate) fn sweep_sampled(
    before: Pose,
    after: Pose,
    probes: impl IntoIterator<Item = (usize, Vec3)>,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<Contact> {
    let mut earliest: Option<Contact> = None;
    for (node, local) in probes {
        let lo = before.center + (before.orientation * local).as_dvec3();
        let hi = after.center + (after.orientation * local).as_dvec3();
        let Some(contact) = sweep_segment(lo, hi, node, local, &mut sample) else {
            continue;
        };
        if earliest.is_none_or(|e| contact.fraction < e.fraction) {
            earliest = Some(contact);
            // Equal-time contacts keep the first probe by construction.
            if contact.fraction == 0. { break; }
        }
    }
    earliest
}

pub(crate) fn sweep_segment(
    lo: DVec3,
    hi: DVec3,
    node: usize,
    local: Vec3,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<Contact> {
    let delta = hi - lo;
    let length = delta.length();
    if length < 1e-7 {
        return None;
    }
    let hit = if let Some((first, last)) = short_segment_cells(lo, hi, length) {
        if let Some(material) = sample(first) {
            RayHit { cell: first, material, distance: 0., normal: [0; 3] }
        } else {
            // An unobstructed step needs no plane distances. On contact
            // retain the canonical distance arithmetic, without repeating
            // either callback (the opening-face sampler carries state).
            let last = last?;
            let material = sample(last)?;
            frontier_world::raycast_cells(lo.to_array(), delta.to_array(), length, |c| {
                (c == last).then_some(material)
            })?
        }
    } else {
        frontier_world::raycast_cells(lo.to_array(), delta.to_array(), length, sample)?
    };
    let point = lo + delta * (hit.distance / length);
    let normal = Vec3::from_array(hit.normal.map(|n| n as f32));
    let normal = if normal == Vec3::ZERO {
        -(delta / length).as_vec3()
    } else {
        normal
    };
    (delta.dot(normal.as_dvec3()) < 0.).then(|| Contact {
        hit,
        point,
        normal,
        fraction: (hit.distance / length).clamp(0., 1.),
        local,
        node,
    })
}

// On a binary lattice, strict interior endpoints in the same cell or two
// face neighbours determine the entire ordered list of cells. A linear
// segment is monotone in each coordinate. The margin keeps endpoint
// rounding out of the decision. Leave all ties, multi-axis crossings,
// very large coordinates and decimal grids to the general traversal.
#[inline]
fn short_segment_cells(lo: DVec3, hi: DVec3, length: f64) -> Option<(Cell, Option<Cell>)> {
    let edge = frontier_world::voxel_size();
    if !(length < 2. * edge) || edge.to_bits() & ((1u64 << 52) - 1) != 0 {
        return None;
    }
    let a = lo / edge;
    let first = a.floor();
    let interior = |p: DVec3| p.min_element() > 1e-9 && p.max_element() < 1. - 1e-9;
    if !interior(a - first) || first.abs().max_element() >= (1u64 << 50) as f64 {
        return None;
    }
    let cell = |p: DVec3| Cell { x: p.x as i64, y: p.y as i64, z: p.z as i64 };
    let end = hi / edge - first;
    if interior(end) {
        return Some((cell(first), None));
    }
    let step = end.floor();
    if step.abs().element_sum() == 1. && interior(end - step) {
        return Some((cell(first), Some(cell(first + step))));
    }
    None
}

#[derive(Clone, Copy)]
pub struct Impact {
    pub contact: Contact,
    pub energy: f32,
    pub impulse: Vec3,
}

/// Resolve the normal impulse at the point and limit friction by Coulomb's
/// law. Angular velocity is stored in world axes during free flight.
pub fn collide(
    mass: f32,
    inverse_inertia: Mat3,
    orientation: Quat,
    center: DVec3,
    velocity: &mut Vec3,
    angular: &mut Vec3,
    contact: Contact,
) -> Impact {
    let r = (contact.point - center).as_vec3();
    let axes = Mat3::from_quat(orientation);
    let inverse = axes * inverse_inertia * axes.transpose();
    let v = *velocity + angular.cross(r);
    let n = contact.normal;
    let vn = v.dot(n).min(0.);
    let bounce = if vn < -2. {
        if contact.hit.material == Material::Stone {
            0.21
        } else {
            0.10
        }
    } else {
        0.
    };
    if crate::physics::enabled() {
        // Tangential motion after an eccentric normal impulse can reverse.
        // Solve in the same frame as freely moving voxel bodies and spend
        // only the energy dissipated by the combined impulse.
        use crate::physics::contact::{Exchange as ContactExchange, Site};
        let site = Site {
            arm: r.as_dvec3(),
            velocity: v.as_dvec3(),
            inverse_mass: f64::from(mass).recip(),
            inverse_inertia: inverse.as_dmat3(),
        };
        let exchange = ContactExchange::solve(
            site, Site::FIXED, n.as_dvec3(), f64::from(bounce), 0.53,
        );
        let impulse = exchange.impulse.as_vec3();
        *velocity += impulse / mass;
        *angular += inverse * r.cross(impulse);
        return Impact { contact, energy: exchange.loss as f32, impulse };
    }
    let tangent = v - n * v.dot(n);
    let mass_along = |direction: Vec3| {
        (mass.recip() + (inverse * r.cross(direction)).cross(r).dot(direction)).recip()
    };
    let effective_mass = mass_along(n);
    let impulse_n = -(1. + bounce) * vn * effective_mass;
    let t = tangent.normalize_or_zero();
    let tangent_mass = mass_along(t);
    let impulse_t = (tangent.length() * tangent_mass).min(impulse_n * 0.53);
    let impulse = n * impulse_n - t * impulse_t;
    *velocity += impulse / mass;
    *angular += inverse * r.cross(impulse);
    Impact {
        contact,
        energy: 0.5 * effective_mass * vn * vn * (1. - bounce * bounce)
            + impulse_t * (tangent.length() - 0.5 * impulse_t / tangent_mass),
        impulse,
    }
}

pub(crate) use frontier_world::mechanics::toughness;

#[path = "destruction_damage.rs"]
pub(crate) mod damage;
// One compile-time selection for all blunt impacts against native terrain.
type EarthTerrainDamage = damage::NativeDamage;

// Earth interactive play owns the same native detached-body solver as
// the fleet. Leave standalone exports and classic fixture policy intact.
pub(crate) fn retain_ejecta(world: &World) -> bool {
    crate::shared_world::enabled()
        || (world.is_highlands() && frontier_world::volume_fbm::earth::enabled())
}

/// Excavate a connected patch below the actual contact. Each removed voxel
/// spends fracture work scaled by its physical volume and remaining support.
pub(crate) fn excavate(
    world: &mut World,
    impact: Impact,
    span: f32,
    removed: impl FnMut(Cell),
) -> usize {
    excavate_accounted(world, impact, span, removed).0
}

/// Return the exported native cells and the sum of their support-dependent
/// fracture costs. No work is charged when a candidate remains in place.
pub(crate) fn excavate_accounted(
    world: &mut World,
    impact: Impact,
    span: f32,
    removed: impl FnMut(Cell),
) -> (usize, f64) {
    let (n, cost, _) = excavate_into(world,impact,span,removed,None);
    (n,cost)
}

/// A shared world returns each connected bite to the native rigid solver.
/// Standalone callers can still request an explicit export. Return cell
/// count, fracture work and the kinetic energy carried away, respectively.
pub(crate) fn excavate_into(
    world: &mut World,
    impact: Impact,
    span: f32,
    removed: impl FnMut(Cell),
    ejecta: Option<&mut Vec<crate::falling_body::FallingBody>>,
) -> (usize, f64, f64) {
    excavate_with::<EarthTerrainDamage>(world, impact, span, removed, ejecta)
}

fn excavate_with<D: damage::TerrainDamage>(
    world: &mut World,
    impact: Impact,
    span: f32,
    mut removed: impl FnMut(Cell),
    mut ejecta: Option<&mut Vec<crate::falling_body::FallingBody>>,
) -> (usize, f64, f64) {
    let mut spent = 0.;
    let edge = frontier_world::voxel_size();
    let material = impact.contact.hit.material;
    let fraction = D::coupling(material);
    if !(0.0..=1.0).contains(&fraction) {
        return (0, 0., 0.);
    }
    let mut work = impact.energy * fraction;
    let budget = work;
    let volume = edge.powi(3) as f32;
    let threshold = D::threshold_j(material, volume);
    if !work.is_finite() || work <= 0. || !threshold.is_finite() || threshold < 0. || work < threshold {
        return (0, 0., 0.);
    }
    let origin = impact.contact.hit.cell;
    let normal = impact.contact.normal;
    let radius = (0.18 + span * 0.38).clamp(0.24, 1.35);
    let offset = |a: Cell, b: Cell| {
        Vec3::new((a.x - b.x) as f32, (a.y - b.y) as f32, (a.z - b.z) as f32) * edge as f32
    };
    let mut selected = Vec::new();
    let mut native = Vec::new();
    // Neighbor support queries revisit the same cells. Mark consumed cells
    // locally while retaining the original priority and tie order.
    let mut sampled = HashMap::new();
    let mut seen = BTreeSet::new();
    let mut candidates = vec![(origin, 0_f32)];
    seen.insert(origin);
    while let Some((index, _)) = candidates
        .iter()
        .enumerate()
        .min_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
    {
        let (cell, _) = candidates.swap_remove(index);
        let mut sample = |c| *sampled.entry(c).or_insert_with(|| world.material_without_fluid(c));
        let material = sample(cell);
        if !material.is_blocking() { continue; }
        let support = neighbors(cell)
            .into_iter()
            .filter(|c| sample(*c).is_blocking())
            .count() as u8;
        let cost = D::fracture_j(material, volume, support);
        if !cost.is_finite() || cost <= 0. || work < cost || spent + f64::from(cost) > f64::from(budget) {
            continue;
        }
        sampled.insert(cell, Material::Air);
        selected.push(cell);
        if ejecta.is_some() {
            let color = crate::mining::native_pigment(world, cell, material);
            native.push(frontier_world::vegetation::PlantVoxel { cell, material, color });
        }
        work -= cost;
        spent += f64::from(cost);
        if selected.len() == 192 {
            break;
        }
        for next in neighbors(cell) {
            let delta = offset(next, origin);
            let depth = -delta.dot(normal);
            let tangent = (delta + normal * depth).length();
            let distance = (tangent * tangent + 3.2 * depth * depth).sqrt();
            if distance <= radius && depth >= -(edge as f32) && seen.insert(next) {
                candidates.push((next, distance));
            }
        }
    }
    let mut released = 0.;
    if !native.is_empty() {
        let mut piece = crate::falling_body::FallingBody::new(
            frontier_world::tree_felling::DetachedVoxelBody {
                pivot: origin, module: None, voxels: native,
            }, Vec3::ZERO, world.seed(),
        );
        // Use only residual *terrain* work. The immobile ground takes
        // the reaction. Do not charge moving-body bond work a second time.
        released = piece.launch_spall(normal, impact.impulse, f64::from(budget) - spent, impact.energy);
        ejecta.as_mut().unwrap().push(piece);
    }
    let count = selected.len();
    world.set_batch(selected.into_iter().map(|c| {
        removed(c);
        (c, Material::Air)
    }));
    (count, spent, released)
}

fn neighbors(cell: Cell) -> [Cell; 6] {
    [
        Cell {
            x: cell.x.saturating_sub(1),
            ..cell
        },
        Cell {
            x: cell.x.saturating_add(1),
            ..cell
        },
        Cell {
            y: cell.y.saturating_sub(1),
            ..cell
        },
        Cell {
            y: cell.y.saturating_add(1),
            ..cell
        },
        Cell {
            z: cell.z.saturating_sub(1),
            ..cell
        },
        Cell {
            z: cell.z.saturating_add(1),
            ..cell
        },
    ]
}

pub struct Fragment {
    pub(crate) runtime_id: u64,
    pub shape: Arc<Shape>,
    pub pose: Pose,
    pub velocity: Vec3,
    pub angular: Vec3,
    pub source: Option<crate::aircraft_damage::FragmentStructure>,
    pub(crate) sleep: f32,
    pub(crate) clock: f32,
}

impl Fragment {
    fn balance_split(&mut self, node: crate::physics::contact::graph::Node, spawned: &[Fragment]) {
        // Splinters have their own cube inertia. Keep their assigned
        // motion, including recoil, and leave the exact remaining
        // momentum about the old centre with the surviving root.
        let mut linear = node.velocity / node.inverse_mass;
        let mut angular = node.inverse_inertia.inverse() * node.spin;
        for part in spawned {
            let child = part.node();
            let p = child.velocity / child.inverse_mass;
            linear -= p;
            angular -= (child.center - node.center).cross(p)
                + child.inverse_inertia.inverse() * child.spin;
        }
        let root = self.node();
        self.velocity = (linear * root.inverse_mass).as_vec3();
        angular -= (root.center - node.center).cross(linear);
        self.angular = (root.inverse_inertia * angular).as_vec3();
    }

    pub fn voxel(
        pose: Pose,
        velocity: Vec3,
        angular: Vec3,
        edge: f32,
        mass: f32,
        color: [f32; 3],
    ) -> Self {
        let half = edge * 0.5;
        let mut vertices = Vec::with_capacity(36);
        for (n, u, v) in [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (Vec3::Z, Vec3::X, Vec3::Y),
        ] {
            for sign in [-1., 1.] {
                let n = n * sign;
                let points = [n - u - v, n + u - v, n + u + v, n - u + v];
                vertices.extend([0, 1, 2, 0, 2, 3].map(|i| Vertex {
                    position: (points[i] * half).to_array(),
                    normal: n.to_array(),
                    color,
                }));
            }
        }
        let probes: Vec<_> = [-half, half]
            .into_iter()
            .flat_map(|x| {
                [-half, half]
                    .into_iter()
                    .flat_map(move |y| [-half, half].into_iter().map(move |z| Vec3::new(x, y, z)))
            })
            .collect();
        Self {
            runtime_id: crate::falling_body::next_body_id(),
            pose,
            velocity,
            angular,
            shape: Arc::new(Shape {
                collision_points: Box::default(),
                wet: Samples::new(1,edge,|_|Vec3::ZERO),
                vertices,
                probe_radius: probe_radius(probes.iter().copied()),
                probes,
                center: Vec3::ZERO,
                size: Vec3::splat(edge),
                mass,
                inverse_inertia: Mat3::from_diagonal(Vec3::splat(6. / (mass * edge * edge))),
                pressure_centers: [Vec3::ZERO; 6],
            }),
            source: None,
            sleep: 0.,
            clock: 0.,
        }
    }

    pub fn advance(
        &mut self,
        world: &mut World,
        dt: f32,
        wind: &impl Fn(DVec3) -> Vec3,
    ) -> Option<Impact> {
        self.liquid_step(world,None,dt,&mut Exchange::default());
        self.advance_sampled(world, dt, wind, None, None, &mut Clearance::default(), |c| {
            world.blocking_hit(c)
        })
    }

    pub(crate) fn advance_sampled(
        &mut self,
        world: &World,
        dt: f32,
        wind: &impl Fn(DVec3) -> Vec3,
        air: Option<crate::aircraft::Air<'_>>,
        surface: Option<&crate::voxel_waves::Surface>,
        clearance: &mut Clearance,
        mut sample: impl FnMut(Cell) -> Option<Material>,
    ) -> Option<Impact> {
        let orientation = self.pose.orientation;
        if let Some(air)=air.filter(|_| crate::physics::enabled()){
            let shape=&self.shape;
            air.drag(Some(crate::medium::Water{world,surface}),self.pose.center,orientation,
                crate::physics::air::Projection{
                    size:shape.size,centers:shape.pressure_centers,mass:shape.mass,
                    inverse:shape.inverse_inertia,max_area:shape.wet.projected_limit(),
                },&mut self.velocity,&mut self.angular,dt);
            self.velocity.y -= GRAVITY * dt;
        } else {
            let relative = wind(self.pose.center) - self.velocity;
            self.velocity.y -= GRAVITY * dt;
            // The projected cuboid faces provide drag area in the incident flow.
            // Integrating quadratic damping analytically also handles light chips.
            let body_speed = orientation.conjugate() * relative;
            let size = self.shape.size;
            let area = Vec3::new(size.y * size.z, size.x * size.z, size.x * size.y);
            let decay = area * body_speed.abs() * (0.47 * dt / self.shape.mass);
            let delta = body_speed - body_speed / (Vec3::ONE + decay);
            self.velocity += orientation * delta;
            let spin = orientation.conjugate() * self.angular;
            let mut pressure = Vec3::ZERO;
            for axis in 0..3 {
                let face = axis * 2 + usize::from(body_speed[axis] >= 0.);
                let mut impulse = Vec3::ZERO;
                impulse[axis] = self.shape.mass * delta[axis];
                pressure += self.shape.pressure_centers[face].cross(impulse);
            }
            let inverse_moment = Vec3::new(
                self.shape.inverse_inertia.x_axis.x,
                self.shape.inverse_inertia.y_axis.y,
                self.shape.inverse_inertia.z_axis.z,
            );
            self.angular = orientation
                * ((spin + self.shape.inverse_inertia * pressure)
                    / (Vec3::ONE
                        + inverse_moment * spin.abs() * area * (size.length_squared() * 0.21 * dt)));

        }
        let target = Pose {
            center: self.pose.center + self.velocity.as_dvec3() * f64::from(dt),
            orientation: (Quat::from_scaled_axis(self.angular * dt) * orientation).normalize(),
        };
        let clear = orientation.is_normalized()
            && target.orientation.is_normalized()
            && clearance.sky(world, self.pose.center, target.center, self.shape.probe_radius);
        let native = self.source.is_some() && world.is_highlands();
        let assembly = self.source.as_ref().filter(|_| world.has_blocking_overrides() || native);
        let solid = assembly.filter(|_| !native || !clear).and_then(|s| {
            s.solid_contact(world, self.pose, target, self.shape.center, native.then_some(&mut clearance.terrain))
        });
        let sampled = if clear || native {
            None
        } else {
            sweep_sampled(
                self.pose, target, self.shape.probes.iter().map(|p| (0, *p)), |cell| {
                    let m = sample(cell)?;
                    (assembly.is_none() || world.cell_overrides(cell).0.is_none()).then_some(m)
                },
            )
        };
        let travel = solid.into_iter().chain(sampled)
            .min_by(|a, b| a.fraction.total_cmp(&b.fraction));
        let Some(contact) = travel else {
            self.pose = target;
            return None;
        };
        self.pose.center = self.pose.center.lerp(target.center, contact.fraction)
            + contact.normal.as_dvec3() * CONTACT_SKIN;
        self.pose.orientation = orientation.slerp(target.orientation, contact.fraction as f32);
        let impact = collide(
            self.shape.mass,
            self.shape.inverse_inertia,
            self.pose.orientation,
            self.pose.center,
            &mut self.velocity,
            &mut self.angular,
            contact,
        );
        if impact.energy < 15. && contact.normal.y > 0.45 {
            self.velocity *= (-dt * 9.).exp();
            self.angular *= (-dt * 15.).exp();
        }
        Some(impact)
    }
}

// Impact probes tend to revisit a small set of adjacent native cells. Direct
// addressing avoids hash-table growth during a crash. The full key is checked
// on every lookup, so aliasing only causes a fresh canonical query.
#[derive(Default, Clone)]
pub(crate) struct CollisionCells {
    entries: Vec<Option<(Cell, u64, Material)>>,
    generation: u64,
}

impl CollisionCells {
    const SLOTS: usize = 4096;

    // Dense debris can visit tens of thousands of nearby cells in one
    // tick. Grow only this solver's cache; ordinary tools keep 4096 slots.
    pub(crate) fn reserve_contacts(&mut self, bodies: usize) {
        let slots = (bodies.min(2048) * 32).next_power_of_two().max(Self::SLOTS);
        if slots > self.entries.len() && slots > Self::SLOTS {
            self.entries.resize(slots, None);
        }
    }

    fn index(&self, cell: Cell) -> usize {
        ((cell.x as usize).wrapping_mul(67) ^ (cell.y as usize).wrapping_mul(809)
            ^ (cell.z as usize).wrapping_mul(3079)) & (self.entries.len() - 1)
    }

    fn mark_excavated(&mut self, cell: Cell) {
        if !self.entries.is_empty() {
            let index = self.index(cell);
            self.entries[index] = Some((cell, self.generation, Material::Air));
        }
    }

    // A cut can encode a deep cavity with only its endpoints.
    pub(crate) fn invalidate_columns(&mut self, changed: &std::collections::HashSet<[i64; 2]>) {
        for entry in &mut self.entries {
            if entry.is_some_and(|(p, _, _)| changed.contains(&[p.x, p.z])) {
                *entry = None;
            }
        }
    }

    pub(crate) fn invalidate(&mut self) {
        if self.generation == u64::MAX {
            self.entries.fill(None);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn blocking(&mut self, world: &World, cell: Cell) -> Option<Material> {
        self.blocking_with(cell, |c| world.blocking_hit(c).unwrap_or(Material::Air))
    }

    pub(crate) fn blocking_with(
        &mut self,
        cell: Cell,
        sample: impl FnOnce(Cell) -> Material,
    ) -> Option<Material> {
        if self.entries.is_empty() {
            self.entries.resize(Self::SLOTS, None);
        }
        let index = self.index(cell);
        let slot = &mut self.entries[index];
        if let Some((position, generation, material)) = *slot {
            if position == cell && generation == self.generation {
                return material.is_blocking().then_some(material);
            }
        }
        let material = sample(cell);
        *slot = Some((cell, self.generation, material));
        material.is_blocking().then_some(material)
    }
}

#[derive(Default)]
struct ImpactWork {
    contact_j: f64,
    excavation_j: f64,
    ejection_j: f64,
    joints_j: f64,
    heat_j: f64,
}

impl ImpactWork {
    fn book(&mut self, input: f32, terrain: f64, launch: f64, remaining: f64) {
        let spent = f64::from(input) - terrain - launch - remaining;
        debug_assert!(spent >= -1e-6 && remaining >= 0.);
        self.contact_j += f64::from(input);
        self.excavation_j += terrain;
        self.ejection_j += launch;
        self.joints_j += spent.max(0.);
        self.heat_j += remaining;
    }
}

#[derive(Default)]
pub struct Scene {
    work: ImpactWork,
    pub(crate) rubble_contacts: crate::aircraft::parked_impacts::RubbleContacts,
    ejecta: Vec<crate::falling_body::FallingBody>,
    ejecta_j: f64,
    pair_loss_j: f64,
    // Both debits are portions of pair_loss_j, independent of excavation.
    pair_joints_j: f64,
    pair_launch_j: f64,
    // Frame-local history is independent of the camera and liquid wake range.
    contact_starts: Vec<Pose>,
    // Newly struck sections are visible immediately, but did not exist
    // as free actors during the preceding native sweeps.
    before_separation: Option<usize>,
    pub bodies: Vec<Fragment>,
    pub removed_cells: usize,
    // Only interactive worlds hand these cuts to the structural-gravity worker.
    pub support_cuts: Option<Vec<Cell>>,
    last_source: Option<(u64, frontier_world::EditCursor)>,
    clearance: Clearance,
    collision_cells: CollisionCells,
    falling: Vec<(usize, Pose, Pose, f32, usize, Exchange)>,
}

impl Scene {
    /// A pulse can arrive between the rigids and the water pass. On a
    /// split, never replay the former body's sweep with the new samples.
    pub(crate) fn pressure_fragment(
        &mut self, index: usize, station: Option<usize>, origin: DVec3,
        impulse: DVec3, remaining_j: &mut f64,
    ) {
        let body = &mut self.bodies[index];
        let mut node = body.node();
        node.receive(origin - node.center, impulse, DVec3::ZERO);
        body.velocity = node.velocity.as_vec3();
        body.angular = node.spin.as_vec3();
        body.sleep = 0.;
        if station.is_none() {
            return;
        }
        let mut spawned = Vec::new();
        crate::aircraft_damage::load_fragment(
            body, origin, impulse.as_vec3(), station, Some(remaining_j), &mut spawned,
        );
        if body.runtime_id != node.id {
            body.balance_split(node, &spawned);
            self.publish_split(index, spawned);
        }
    }

    pub(crate) fn separate_on_contact(&mut self, spawned: &mut Vec<Fragment>) {
        if !spawned.is_empty() {
            self.before_separation.get_or_insert(self.bodies.len());
            self.bodies.append(spawned);
        }
    }

    fn publish_split(&mut self, index: usize, spawned: Vec<Fragment>) {
        self.falling.retain(|&(slot, ..)| slot != index);
        if let Some(pose) = self.contact_starts.get_mut(index) {
            *pose = self.bodies[index].pose;
        }
        self.bodies.extend(spawned);
    }

    fn supports_current(&self, world: &World) -> bool {
        self.last_source.as_ref().is_some_and(|(revision, cursor)| {
            *revision == world.revision() && world.matches_edit_source(cursor)
        })
    }

    pub(crate) fn release_ejecta(&mut self, mining: &mut crate::mining::Mining) {
        mining.receive_ejecta(&mut self.ejecta);
    }
    pub fn interactive() -> Self {
        Self { support_cuts: Some(Vec::new()), ..Default::default() }
    }
    pub fn falling_fragments(&self) -> impl Iterator<Item = crate::play_water::WaterSweep<'_>> {
        self.falling.iter().map(|&(index, before, after, seconds, step, exchange)| {
            let body = &self.bodies[index];
            crate::play_water::WaterSweep {
                reaction: exchange.impulse,
                contact: exchange.contact(),
                before, after, seconds, step, mass: body.shape.mass,
                radius: body.shape.size.length(), probes: &body.shape.probes,
            }
        })
    }

    pub fn report(&self) -> String {
        let bodies: Vec<_> = self
            .bodies
            .iter()
            .map(|body| {
                format!(
                    "{{\"position_m\":{:?},\"mass_kg\":{},\"speed_mps\":{},\"settled\":{}}}",
                    body.pose.center.to_array(),
                    body.shape.mass,
                    body.velocity.length(),
                    body.sleep >= 1.2,
                )
            })
            .collect();
        format!(
            concat!("{{\"removed_terrain_cells\":{},\"fragments\":[{}],",
                "\"secondary_contact_j\":{},\"secondary_excavation_j\":{},",
                "\"terrain_ejection_j\":{},\"secondary_ejection_j\":{},",
                "\"secondary_joints_j\":{},\"secondary_heat_j\":{},\"wreckage_pair_loss_j\":{},",
                "\"wreckage_pair_joints_j\":{},\"wreckage_pair_launch_j\":{},",
                "\"wreckage_pair_heat_j\":{}}}"),
            self.removed_cells, bodies.join(","), self.work.contact_j,
            self.work.excavation_j, self.ejecta_j, self.work.ejection_j,
            self.work.joints_j, self.work.heat_j, self.pair_loss_j,
            self.pair_joints_j, self.pair_launch_j,
            (self.pair_loss_j - self.pair_joints_j - self.pair_launch_j).max(0.)
        )
    }

    pub fn receive(&mut self, world: &mut World, damage: &mut crate::aircraft_damage::Damage) {
        for impact in damage.impacts.drain(..) {
            let retain = self.support_cuts.is_some() && retain_ejecta(world);
            // An earlier queued hit or an edit can have replaced the target.
            if retain && world.blocking_material(impact.contact.hit.cell) != impact.contact.hit.material {
                continue;
            }
            let span = crate::aircraft_damage::asset_for(damage.kind).probes[impact.contact.node]
                .iter()
                .map(|p| p.distance(impact.contact.local))
                .fold(0_f32, f32::max);
            let (count, _, launch) = excavate_into(world, impact, span, |cell| {
                if let Some(cuts) = &mut self.support_cuts { cuts.push(cell); }
            }, retain.then_some(&mut self.ejecta));
            self.removed_cells += count;
            self.ejecta_j += launch;
        }
        self.bodies.append(&mut damage.fragments);
    }

    pub fn advance(
        &mut self,
        world: &mut World,
        eye: DVec3,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
    ) {
        self.advance_with_surface(world,eye,dt,wind,None);
    }
    pub(crate) fn advance_with_surface(
        &mut self,
        world: &mut World,
        eye: DVec3,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.advance_field(world,eye,dt,wind,None,surface);
    }

    pub(crate) fn advance_in_air(
        &mut self,
        world: &mut World,
        eye: DVec3,
        dt: f32,
        air: crate::aircraft::Air<'_>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.advance_field(world,eye,dt,|p|air.wind(p),Some(air),surface);
    }

    fn advance_field(
        &mut self,
        world: &mut World,
        eye: DVec3,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
        air: Option<crate::aircraft::Air<'_>>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.falling.clear();
        self.contact_starts.clear();
        self.before_separation = None;
        let track = crate::physics::enabled();
        if track {
            self.contact_starts.extend(self.bodies.iter().map(|body| body.pose));
        }
        self.collision_cells.invalidate();
        if !self.supports_current(world) {
            self.last_source = Some((world.revision(), world.edit_cursor()));
            for body in &mut self.bodies {
                if body.sleep >= 1.2 {
                    body.sleep = 0.;
                }
            }
        }
        let mut spawned = Vec::new();
        for (index, body) in self.bodies.iter_mut().enumerate() {
            if body.sleep >= 1.2 {
                continue;
            }
            let first = self.falling.len();
            let mut step_index = 0;
            body.clock += dt;
            let remote = body.pose.center.distance_squared(eye) > 350. * 350.;
            let approach = body.pose.center + body.velocity.as_dvec3() / 30.;
            // Highlands clearance excludes solids only. Keep the original
            // 120 Hz liquid and force integration even for distant debris.
            let clear = remote
                && !world.is_highlands()
                && self.clearance.sky(
                    world,
                    body.pose.center,
                    approach,
                    f64::from(body.shape.size.length()).max(body.shape.probe_radius) + 1.,
                );
            let step = if clear { 1. / 30. } else { 1. / 120. };
            while body.clock >= step {
                body.clock -= step;
                // Limit the arc swept per substep for fast-spinning fragments.
                let substeps = (body.angular.length() * step / 0.12).ceil().clamp(1., 6.) as usize;
                let tick = step / substeps as f32;
                for _ in 0..substeps {
                    let before = body.pose;
                    let old_shape = Arc::as_ptr(&body.shape);
                    let mut exchange = Exchange::default();
                    body.liquid_step(world,surface,tick,&mut exchange);
                    let contact = body.advance_sampled(world, tick, &wind, air, surface, &mut self.clearance, |cell| {
                        self.collision_cells.blocking(world, cell)
                    });
                    if let Some(hit) = contact {
                        // Capture the struck member before excavation. Only
                        // older procedural sources still use probe proximity.
                        let struck = (hit.energy > 280. && body.source.is_some()
                            && (world.is_highlands() || world.cell_overrides(hit.contact.hit.cell).0.is_some()))
                            .then_some(hit.contact.node);
                        let retain = self.support_cuts.is_some() && retain_ejecta(world);
                        let (removed, terrain_j, launch) = excavate_into(world, hit, body.shape.size.max_element(),
                            |cell| {
                                self.collision_cells.mark_excavated(cell);
                                if let Some(cuts) = &mut self.support_cuts { cuts.push(cell); }
                            }, retain.then_some(&mut self.ejecta));
                        self.ejecta_j += launch;
                        self.removed_cells += removed;
                        let mut remaining_j = (f64::from(hit.energy) - terrain_j - launch).max(0.);
                        if hit.energy > 280. {
                            crate::aircraft_damage::fracture_fragment(body, hit, struck, &mut remaining_j, &mut spawned);
                        }
                        self.work.book(hit.energy, terrain_j, launch, remaining_j);
                        // Use actual motion around a contact. A one-point
                        // impulse can leave residual angular velocity while
                        // a small cubical shard is visibly staying in place.
                        let quiet = hit.energy < body.shape.mass * 0.25
                            && before.center.distance(body.pose.center) < f64::from(tick * 0.71)
                            && body.velocity.length() < 0.75;
                        let supported = quiet
                            && (hit.contact.normal.y > 0.45
                                || supported_below(world, hit.contact.point));
                        if supported {
                            body.sleep += tick;
                        } else if !quiet {
                            body.sleep = 0.;
                        }
                    } else if body.velocity.length() > 0.75 {
                        body.sleep = 0.;
                    }
                    if old_shape != Arc::as_ptr(&body.shape) {
                        // A fracture changes the mass center and the occupied
                        // samples of this slot. Never connect different shapes.
                        self.falling.truncate(first);
                        if track {
                            self.contact_starts[index] = body.pose;
                        }
                    } else if (before.center != body.pose.center || before.orientation != body.pose.orientation)
                        && (exchange.impulse != Vec3::ZERO || crate::play_water::near_eye(before.center, body.pose.center, body.shape.size.length(), eye))
                    {
                        self.falling.push((index, before, body.pose, tick, step_index, exchange));
                    }
                    step_index += 1;
                }
                if body.sleep >= 1.2 {
                    body.velocity = Vec3::ZERO;
                    body.angular = Vec3::ZERO;
                    break;
                }
            }
        }
        self.bodies.extend(spawned);
    }
}

fn supported_below(world: &World, point: DVec3) -> bool {
    let edge = frontier_world::voxel_size();
    frontier_world::raycast_solid(
        world,
        (point + DVec3::Y * edge).to_array(),
        [0., -1., 0.],
        edge + 0.016,
    )
    .is_some_and(|hit| hit.normal == [0, 1, 0])
}

#[path = "scene_checkpoint.rs"]
mod scene_checkpoint;

#[cfg(test)]
mod contact_work_tests {
    use super::*;

    #[test]
    fn highlands_clearance_rechecks_wreckage_support_after_source_replacement() {
        let mut terrain = World::highlands(7);
        let mut replacement = World::highlands(93);
        assert_eq!(terrain.revision(), replacement.revision());
        let mut scene = Scene::default();
        let pose = Pose { center: DVec3::Y * 5000., orientation: Quat::IDENTITY };
        scene.bodies.push(Fragment::voxel(pose, Vec3::ZERO, Vec3::ZERO, 0.1, 1., [1.; 3]));
        scene.advance(&mut terrain, pose.center, 0., |_| Vec3::ZERO);
        scene.bodies[0].sleep = 1.2;
        scene.advance(&mut terrain, pose.center, 1. / 120., |_| Vec3::ZERO);
        assert_eq!(scene.bodies[0].pose.center, pose.center);
        scene.advance(&mut replacement, pose.center, 1. / 120., |_| Vec3::ZERO);
        assert!(scene.bodies[0].pose.center.y < pose.center.y);
    }

    #[test]
    fn highlands_clearance_keeps_offset_probes_and_remote_substeps() {
        let mut world = World::highlands(19);
        let block = Cell { x: -(1 << 25), y: 80000, z: 1 << 25 };
        let pose = Pose {
            center: DVec3::from_array(block.center_m()) - DVec3::X * 2.,
            orientation: Quat::IDENTITY,
        };
        let make = || Fragment::voxel(pose, Vec3::NEG_Y, Vec3::ZERO, 0.1, 1., [1.; 3]);
        let mut scene = Scene::default();
        scene.bodies.push(make());
        let step = 1. / 120.;
        scene.advance(&mut world, DVec3::ZERO, step, |_| Vec3::ZERO);
        assert!(scene.bodies[0].pose.center.y < pose.center.y);

        // A small part can be displaced far from its rest-mass center.
        let mut fragment = make();
        let shape = Arc::get_mut(&mut fragment.shape).unwrap();
        shape.probes = vec![Vec3::X * 2.];
        shape.probe_radius = probe_radius(shape.probes.iter().copied());
        world.set(block, Material::Wood);
        let hit = fragment.advance(&mut world, step, &|_| Vec3::ZERO).unwrap();
        assert_eq!(hit.contact.hit.cell, block);
    }

    #[test]
    fn short_sweeps_keep_native_plane_ownership() {
        let edge = frontier_world::voxel_size();
        for (start, end) in [(-0.7, -0.3), (-0.1, 0.), (0., -0.3), (0.1, -0.05), (1., 1.2)] {
            let a = DVec3::new(start, 0.5, 0.5) * edge;
            let b = DVec3::new(end, 0.5, 0.5) * edge;
            for target in -1..=1 {
                let sample = |c: Cell| (c.x == target).then_some(Material::Stone);
                let reference = frontier_world::raycast_cells(
                    a.to_array(), (b - a).to_array(), a.distance(b), sample);
                let hit = sweep_segment(a, b, 0, Vec3::ZERO, sample);
                let key = |h: RayHit| (h.cell, h.distance.to_bits(), h.normal);
                assert_eq!(reference.map(key), hit.map(|c| key(c.hit)));
            }
        }
    }

    #[test]
    fn short_sweeps_match_dda_visits_and_hit_bits() {
        let edge = frontier_world::voxel_size();
        let mut adjacent = 0;
        for base in [-16_000_000_000., -33., -1., 0., 15., 16_000_000_000., (1u64 << 50) as f64] {
            for axis in 0..3 {
                for sign in [-1., 1.] {
                    for end in [0.375, 0.75, 1. - 5e-10, 1., 1. + 5e-10, 1.125, 1.875, 2.125] {
                        for drift in [0., 0.125, end - 0.25, end - 0.25 + 1e-10] {
                            let mut a = DVec3::splat(base + 0.25);
                            let mut b = a;
                            a[axis] = base + sign * 0.25;
                            b[axis] = base + sign * end;
                            b[(axis + 1) % 3] += drift;
                            a *= edge;
                            b *= edge;
                            let length = a.distance(b);
                            if length < 1e-7 {
                                continue;
                            }
                            if matches!(short_segment_cells(a, b, length), Some((_, Some(_)))) {
                                adjacent += 1;
                            }
                            // A stateful callback exposes skipped, repeated and
                            // reordered cells as well as the final contact.
                            for stop in [1, 2, 3, usize::MAX] {
                                let mut oracle = Vec::new();
                                let mut visited = Vec::new();
                                let expected = frontier_world::raycast_cells(
                                    a.to_array(), (b - a).to_array(), length, |c| {
                                        oracle.push(c);
                                        (oracle.len() == stop).then_some(Material::Stone)
                                    },
                                );
                                let hit = sweep_segment(a, b, 0, Vec3::ZERO, |c| {
                                    visited.push(c);
                                    (visited.len() == stop).then_some(Material::Stone)
                                });
                                let key = |h: RayHit| (h.cell, h.material, h.distance.to_bits(), h.normal);
                                assert_eq!(visited, oracle, "{a:?} -> {b:?}");
                                assert_eq!(hit.map(|h| key(h.hit)), expected.map(key), "{a:?} -> {b:?}");
                            }
                        }
                    }
                }
            }
        }
        if edge == 0.0625 {
            assert!(adjacent > 0);
        }
    }

    fn contact(cell: Cell) -> Contact {
        Contact {
            hit: RayHit {
                cell,
                material: Material::Stone,
                distance: 0.,
                normal: [0, 1, 0],
            },
            point: DVec3::new(1., 0.5, -0.25),
            normal: Vec3::Y,
            local: Vec3::ZERO,
            node: 0,
            fraction: 0.,
        }
    }

    #[test]
    fn highlands_clearance_aircraft_transfers_terrain_once_in_earth_play() {
        let mut world = World::highlands(44);
        let cell = Cell { x: -8, y: 1_000_000, z: 7 };
        let volume = frontier_world::voxel_size().powi(3);
        let bulk = toughness(Material::Stone) * volume as f32;
        let impact = Impact {
            contact: Contact { point: DVec3::from_array(cell.center_m()), ..contact(cell) },
            impulse: Vec3::Y * 8.,
            energy: bulk * 1.125 / 0.055,
        };
        let mut scene = Scene::interactive();
        let mut damage = crate::aircraft_damage::Damage::default();
        let mut mining = crate::mining::Mining::default();
        world.set(cell, Material::Stone);
        damage.impacts.extend([impact, impact]);
        scene.receive(&mut world, &mut damage);
        assert_eq!(scene.removed_cells, 1);
        assert_eq!(world.material(cell), Material::Air);
        assert_eq!(scene.support_cuts.as_deref().unwrap(), [cell]);
        scene.release_ejecta(&mut mining);
        scene.release_ejecta(&mut mining);
        if !frontier_world::volume_fbm::earth::enabled() && !crate::shared_world::enabled() {
            assert!(mining.detached.is_empty());
            return;
        }
        assert_eq!(mining.detached.len(), 1);
        let piece = &mining.detached[0];
        let node = piece.node();
        let mass = frontier_world::mechanics::density(Material::Stone) * volume;
        assert_eq!(piece.native_cells(), 1);
        assert_eq!(piece.local_material(Cell::default()), Some(Material::Stone));
        assert!((node.inverse_mass.recip() - mass).abs() < 1e-6);
        assert!(node.velocity.y > 0. && node.spin == DVec3::ZERO);
        assert!((0.5 * mass * node.velocity.length_squared() - scene.ejecta_j).abs() < 1e-4);
        assert!(scene.ejecta_j <= f64::from(bulk * 0.425));
        // A delayed stone strike must leave a newly placed wood cell intact.
        world.set(cell, Material::Wood);
        damage.impacts.push(impact);
        scene.receive(&mut world, &mut damage);
        assert_eq!(world.material(cell), Material::Wood);
        assert_eq!(scene.removed_cells, 1);
    }

    #[test]
    fn highlands_clearance_wreckage_launch_swaps_damage_and_preserves_native_ownership() {
        struct Brittle;
        impl damage::TerrainDamage for Brittle {
            fn coupling(_: Material) -> f32 { 0.125 }
            fn fracture_j(m: Material, volume: f32, support: u8) -> f32 {
                toughness(m) * volume * (1. + f32::from(support) * 0.125)
            }
        }

        let cells = [0, 1, 2].map(|x| Cell { x, y: 10, z: -1 });
        let fixture = || {
            let mut w = World::empty(7);
            w.set_batch(cells.map(|p| (p, Material::Stone)));
            w
        };
        let volume = frontier_world::voxel_size().powi(3);
        let bulk = toughness(Material::Stone) * volume as f32;
        let hit = Impact {
            contact: Contact { point: DVec3::from_array(cells[0].center_m()), ..contact(cells[0]) },
            energy: bulk * 1.125 / 0.055,
            impulse: Vec3::Y,
        };
        let native = excavate_with::<damage::NativeDamage>(&mut fixture(), hit, 1., |_| {}, None);
        assert_eq!(native, (1, f64::from(bulk * 0.8), 0.));

        let mut world = fixture();
        let (mut cuts, mut bodies) = (vec![], vec![]);
        let (count, spent, launch) = excavate_with::<Brittle>(
            &mut world, hit, 1., |c| cuts.push(c), Some(&mut bodies),
        );
        // Both released cells had one neighbor when charged, because the
        // first cell ceased supporting the second immediately upon release.
        assert_eq!(count, 2);
        assert_eq!(spent, 2. * f64::from(bulk * 1.125));
        assert!(launch > 0. && spent + launch <= f64::from(hit.energy * 0.125));
        assert_eq!(cuts, cells[..2]);
        assert_eq!(cells.map(|p| world.material(p)), [Material::Air, Material::Air, Material::Stone]);
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].native_cells(), count);
        for x in 0..2 {
            assert_eq!(bodies[0].local_material(Cell { x, y: 0, z: 0 }), Some(Material::Stone));
        }
        // A stale second strike cannot spend work again or create a duplicate.
        assert_eq!(
            excavate_with::<Brittle>(&mut world, hit, 1., |_| panic!(), Some(&mut bodies)),
            (0, 0., 0.)
        );
        assert_eq!(bodies.len(), 1);
    }

    #[test]
    fn highlands_clearance_wreckage_launch_rejects_invalid_material_work() {
        struct Invalid<const EXCESS: bool>;
        impl<const EXCESS: bool> damage::TerrainDamage for Invalid<EXCESS> {
            fn coupling(_: Material) -> f32 { if EXCESS { 1.1 } else { 0.5 } }
            fn fracture_j(_: Material, _: f32, _: u8) -> f32 {
                if EXCESS { 1. } else { f32::NAN }
            }
        }
        let mut world = World::empty(9);
        let p = Cell::default();
        world.set(p, Material::Stone);
        let hit = Impact { contact: contact(p), energy: 100., impulse: Vec3::Y };
        assert_eq!(excavate_with::<Invalid<true>>(&mut world, hit, 1., |_| panic!(), None), (0, 0., 0.));
        assert_eq!(excavate_with::<Invalid<false>>(&mut world, hit, 1., |_| panic!(), None), (0, 0., 0.));
        assert_eq!(world.material(p), Material::Stone);
    }

    #[test]
    fn highlands_clearance_wreckage_launch_is_paid_once() {
        let mut work = ImpactWork::default();
        work.book(100., 16., 8., 64.);
        assert_eq!((work.joints_j, work.heat_j), (12., 64.));
        assert_eq!(work.contact_j, work.joints_j + work.heat_j + work.excavation_j + work.ejection_j);
    }

    #[test]
    fn eccentric_impact_can_only_spend_lost_kinetic_energy() {
        if !crate::physics::enabled() {
            return;
        }
        let hit = contact(Cell { x: 1, y: 2, z: 3 });
        let inertia = Mat3::from_diagonal(Vec3::new(1., 3., 0.5));
        let energy = |v: Vec3, spin: Vec3| v.length_squared() + 0.5 * spin.dot(inertia * spin);
        for i in -24..=24 {
            let mut v = Vec3::new(i as f32, -8., 1.);
            let mut spin = Vec3::new(2., 1., 0.);
            let before = energy(v, spin);
            let result = collide(
                2.,
                inertia.inverse(),
                Quat::IDENTITY,
                DVec3::ZERO,
                &mut v,
                &mut spin,
                hit,
            );
            assert!(result.energy > 0.);
            assert!((before - energy(v, spin) - result.energy).abs() < 0.0003);
        }
    }

    #[test]
    fn exposed_cell_can_break_below_bulk_crush_cost_and_cannot_be_charged_twice() {
        if !crate::physics::enabled() {
            return;
        }
        let cell = Cell {
            x: 0,
            y: 100000,
            z: 0,
        };
        let mut world = World::new(7);
        world.set(cell, Material::Stone);
        let bulk = toughness(Material::Stone) * frontier_world::voxel_size().powi(3) as f32;
        let impact = Impact {
            contact: contact(cell),
            energy: 0.8 * bulk / 0.055,
            impulse: Vec3::Y,
        };
        let mut exported = Vec::new();
        let (n, paid) = excavate_accounted(&mut world, impact, 1., |c| exported.push(c));
        assert_eq!(n, 1);
        assert_eq!(exported, [cell]);
        assert_eq!(paid, f64::from(0.7 * bulk));
        assert_eq!(
            excavate_accounted(&mut world, impact, 1., |_| panic!()),
            (0, 0.)
        );
    }
}
