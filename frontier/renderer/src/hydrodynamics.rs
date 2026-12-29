//! Free-surface pressure on the exposed faces of moving native cells.
//! All quantities are in SI units. The force opposes water entry along
//! each face normal, so glancing hits can redirect tangential travel.
use glam::{DVec3, Quat, Vec3};

#[derive(Clone, Copy)]
pub(super) struct Face {
    pub arm: Vec3,
    pub normal: Vec3,
    pub area: f32,
    pub aspect: f32,
}

use crate::physics::Load;

#[derive(Default)]
struct Pressure {
    load: Load,
    first: Vec3,
    weight: f32,
}

impl Pressure {
    fn apply(&mut self, force: Vec3, arm: Vec3, magnitude: f32) {
        self.load.apply(force, arm);
        self.first += arm * magnitude;
        self.weight += magnitude;
    }
}

fn pressure(
    faces: &[Face],
    center: DVec3,
    rotation: Quat,
    velocity: Vec3,
    spin: Vec3,
    mut depth: impl FnMut(DVec3) -> f32,
) -> Pressure {
    let mut result = Pressure::default();
    for f in faces {
        let n = rotation * f.normal;
        let arm = rotation * f.arm;
        let approach = (velocity + spin.cross(arm)).dot(n);
        if approach <= 0. {
            continue;
        }
        let d = depth(center + arm.as_dvec3());
        if !(0.0..0.125).contains(&d) {
            continue;
        }
        let water = crate::physics::liquid::Liquid {
            density: crate::physics::WATER,
            depth: d,
            velocity: Vec3::ZERO,
        };
        let magnitude = water.moving_face(n, velocity, spin.cross(arm), f.area, f.aspect);
        result.apply(-n * magnitude, arm, magnitude);
    }
    result
}

use super::{Cell, FallingBody, World, STEP};
use crate::voxel_waves::Surface;
use frontier_world::voxel_size;
use glam::IVec3;

#[derive(Default, Clone)]
pub(super) struct Impact {
    faces: Option<Vec<Face>>,
    // Keep pressure separate for impact and skip detection. A continuously
    // submerged body can produce a wake without a new impact.
    pub(super) reaction: Vec3,
    pub(super) drag: Vec3,
    center: DVec3,
    weight: f32,
}

impl Impact {
    pub(super) fn clear(&mut self) {
        self.reaction = Vec3::ZERO;
        self.drag = Vec3::ZERO;
        self.weight = 0.;
        self.center = DVec3::ZERO;
    }

    pub(super) fn contact(&self) -> Option<DVec3> {
        (self.weight > 0.).then_some(self.center)
    }

    pub(super) fn record_drag(&mut self, point: DVec3, impulse: Vec3) {
        let w = impulse.length();
        if w > 0. {
            self.drag += impulse;
            self.weight += w;
            self.center = self.center.lerp(point, f64::from(w) / f64::from(self.weight));
        }
    }

    // Combine pressure centroids across substeps by impulse magnitude.
    // Interpolate in f64 to preserve detail at distant world coordinates.
    fn record(&mut self, center: DVec3, pressure: Pressure, dt: f32) {
        self.reaction -= pressure.load.force * dt;
        let weight = pressure.weight * dt;
        if weight > 0. && crate::physics::enabled() {
            let p = center + (pressure.first / pressure.weight).as_dvec3();
            self.weight += weight;
            self.center = self
                .center
                .lerp(p, f64::from(weight) / f64::from(self.weight));
        }
    }
}

// Resolve the instantaneous waterline at the moving face, including
// native waves. Edited pools can have multiple stacked water layers.
type Entry = Option<(Cell, i8)>;
pub(super) struct DepthCache {
    small: [Entry; 256],
    wide: Vec<Entry>,
}

impl DepthCache {
    pub(super) fn new() -> Self {
        Self {
            small: [None; 256],
            wide: Vec::new(),
        }
    }
    fn depth(&mut self, world: &World, surface: Option<&Surface>, p: DVec3) -> f32 {
        let c = Cell::from_meters(p.to_array());
        let slot = if self.wide.is_empty() {
            let index = (c.x & 7) | ((c.z & 7) << 3) | ((c.y & 3) << 6);
            &mut self.small[index as usize]
        } else {
            // A tilted plate can span several hundred cells. Avoid mapping
            // parallel faces 8 or 16 columns apart onto the same entries.
            let index = (c.x & 4095) + 23 * (c.z & 4095) + 523 * (c.y & 4095);
            &mut self.wide[(index & 4095) as usize]
        };
        let n = match *slot {
            Some((key, n)) if key == c => n,
            _ => {
                let n = water_cells(world, surface, c);
                *slot = Some((c, n));
                n
            }
        };
        if n == 0 {
            -1.
        } else {
            ((c.y + i64::from(n)) as f64 * voxel_size() - p.y) as f32
        }
    }
}

fn water_cells(world: &World, surface: Option<&Surface>, c: Cell) -> i8 {
    let limit = if crate::physics::enabled() {
        (0.125 / voxel_size()).ceil() as i64
    } else {
        2
    };
    crate::medium::Water { world, surface }
        .exposed(c, limit)
        .map_or(0, |top| (top - c.y).min(i8::MAX as i64) as i8)
}

#[path = "pressure_sweep.rs"]
mod sweep;

#[path = "pressure_boundary.rs"]
mod boundary;

impl FallingBody {
    // Volume quadrature can miss an entire wet face of a regular solid.
    // Build boundary loads from the actual shape once on first entry.
    // This never walks a large slab's intervals or a sparse bounding box.
    fn pressure_cells(&self) -> std::borrow::Cow<'_, [Vec3]> {
        let samples = &self.immersion.samples;
        let edge = voxel_size();
        let count = (f64::from(self.immersion.volume) / edge.powi(3)).round() as usize;
        if count <= samples.len() || count > 4096 || !crate::physics::enabled() {
            return std::borrow::Cow::Borrowed(samples);
        }
        let mut cells = Vec::with_capacity(count);
        for grid in &self.grids.grid {
            let (lo, [sx, sy, sz, offset]) = grid.block();
            for z in 0..sz {
                for y in 0..sy {
                    let row = offset + sx * (y + sy * z);
                    for x in 0..sx {
                        if self.grids.cells[(row + x) as usize] != 0 {
                            let p = lo + IVec3::new(x as i32, y as i32, z as i32);
                            cells.push(
                                (p.as_dvec3() * edge - self.center_local.as_dvec3()).as_vec3(),
                            );
                        }
                    }
                }
            }
        }
        debug_assert_eq!(cells.len(), count);
        std::borrow::Cow::Owned(cells)
    }

    fn exposed_faces(&self) -> Vec<Face> {
        let mut faces = Vec::new();
        let edge = voxel_size() as f32;
        if crate::physics::enabled()
            && f64::from(self.immersion.volume) > 4096.5 * voxel_size().powi(3)
        {
            return self.with_aspect(self.boundary_pressure());
        }
        let cells = self.pressure_cells();
        let area = self.immersion.volume / (cells.len() as f32 * edge);
        for &arm in cells.iter() {
            let p = ((arm + self.center_local) / edge).round().as_ivec3();
            for dir in [
                IVec3::X,
                -IVec3::X,
                IVec3::Y,
                -IVec3::Y,
                IVec3::Z,
                -IVec3::Z,
            ] {
                let c = p + dir;
                if self
                    .local_material(Cell {
                        x: c.x as i64,
                        y: c.y as i64,
                        z: c.z as i64,
                    })
                    .is_some()
                {
                    continue;
                }
                let normal = dir.as_vec3();
                faces.push(Face {
                    arm: arm + normal * (edge * 0.5),
                    normal,
                    area,
                    aspect: 0.,
                });
            }
        }
        self.with_aspect(faces)
    }
    fn with_aspect(&self, mut faces: Vec<Face>) -> Vec<Face> {
        // Span over mean thickness, using projected area in each body
        // axis. Broad thin surfaces support a longer planing flow.
        let projected = faces
            .iter()
            .fold(Vec3::ZERO, |sum, f| sum + f.normal.abs() * (0.5 * f.area));
        for face in &mut faces {
            let a = projected.dot(face.normal.abs());
            face.aspect = (a.sqrt() * a / (4. * self.immersion.volume)).min(1.);
        }
        faces
    }

    // Slow displacement stays with the buoyancy solver. Split fast
    // waterline crossings, including angular travel at the outer radius.
    pub(super) fn water_steps(&self, world: &World, surface: Option<&Surface>) -> usize {
        let speed = self.velocity.length() + self.angular.length() * self.radius;
        if !self.anchors.is_empty() || speed < 2. {
            return 0;
        }
        let end = self.center + (self.velocity * STEP).as_dvec3();
        let r = self.radius as f64 + 0.125;
        let lo = Cell::from_meters((self.center.min(end) - r).to_array());
        let hi = Cell::from_meters((self.center.max(end) + r).to_array());
        let mut near = surface.is_some_and(|s| s.touches(lo, hi));
        // The swept live-water check below already covers every edited
        // cell on the centroid rays. Only generated water needs a survey.
        if !near && !(crate::physics::enabled() && super::dry_floor(world, lo, hi).is_some()) {
            for point in [self.center, end] {
                let c = Cell::from_meters(point.to_array());
                let column = world.column(c.x, c.z);
                if column.terrain_column().is_some_and(|h| {
                    h.visible_top > h.ground_top && h.visible_top >= lo.y && h.visible_top <= hi.y
                }) {
                    near = true;
                    break;
                }
                if world.fluid_edits().len() > 0 || world.terrain_edits().len() > 0 {
                    if (lo.y..=hi.y.min(lo.y + 64)).any(|y| world.contains_water(Cell { y, ..c })) {
                        near = true;
                        break;
                    }
                }
            }
        }
        // The centroid can stay dry as a wide fragment clips an edited
        // pool. Test the swept bounds before culling its surface impulses.
        if !near && crate::physics::enabled() {
            near = world.may_touch_live_water(lo, hi);
        }
        let travel = speed * STEP;
        if !near {
            // Endpoints alone can miss a thin edited pool or a generated
            // channel. Keep the swept path for motion beyond the step cap.
            let fast = travel > voxel_size() as f32 * 16.;
            if !fast
                || !crate::physics::enabled()
                || (world.fbm_terrain().is_none()
                    && world.fluid_edits().len() == 0
                    && world.terrain_edits().len() == 0)
            {
                return 0;
            }
        }
        ((travel / (voxel_size() as f32 * 0.5)).ceil() as usize).clamp(1, 32)
    }

    pub(super) fn apply_pressure(
        &mut self,
        world: &World,
        surface: Option<&Surface>,
        dt: f32,
        cache: &mut DepthCache,
    ) {
        if self.immersion.hydro.faces.is_none() {
            self.immersion.hydro.faces = Some(self.exposed_faces());
        }
        let relative = if crate::physics::enabled() {
            self.velocity - crate::medium::Water { world, surface }
                .incident(self.center, f64::from(self.radius) + 0.125)
        } else {
            self.velocity
        };
        let faces = self.immersion.hydro.faces.as_ref().unwrap();
        if faces.len() > 256 && cache.wide.is_empty() && crate::physics::enabled() {
            cache.wide.resize(4096, None);
        }
        let sweep = dt <= STEP / 32.
            && (self.velocity.length() + self.angular.length() * self.radius) * dt
                > voxel_size() as f32 * 0.5
            && crate::physics::enabled();
        let response = pressure(
            faces,
            self.center,
            self.rotation,
            relative,
            self.angular,
            |p| {
                if sweep {
                    let arm = (p - self.center).as_vec3();
                    let delta = (self.velocity + self.angular.cross(arm)) * dt;
                    sweep::swept_depth(world, surface, p, delta.as_dvec3())
                } else {
                    cache.depth(world, surface, p)
                }
            },
        );
        let load = response.load;
        if load.force == Vec3::ZERO && load.moment == Vec3::ZERO {
            return;
        }
        let dt = dt
            * ((self.velocity.length() + self.angular.length() * self.radius - 2.) * 0.5)
                .clamp(0., 1.);
        let dv = load.force * (dt / self.mass);
        let dw = self
            .inertia
            .inverse_world(self.rotation, load.moment * (dt / self.mass));
        // Bound the impulse in the kinetic-energy metric. Light fragments
        // cannot gain energy or reverse normal velocity on a long step.
        let work = -(dv.dot(relative) + load.moment.dot(self.angular) * (dt / self.mass));
        let quadratic = dv.length_squared() + load.moment.dot(dw) * (dt / self.mass);
        let scale = (work / quadratic.max(1e-20)).clamp(0., 1.);
        self.velocity += dv * scale;
        self.angular += dw * scale;
        self.immersion
            .hydro
            .record(self.center, response, dt * scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falling_body::skip_trial::Trial;
    use frontier_world::Material;

    #[test]
    fn underwater_drag_returns_opposite_impulse_without_a_false_skip() {
        if !crate::physics::enabled() { return; }
        let mut world = World::new(7);
        let mut trial = Trial::new("flat");
        let b = &mut trial.models.detached[0];
        b.center = DVec3::Y * (900. * voxel_size());
        world.set_fluid_occupancy((-6..=6).flat_map(|x| {
            (-6..=6).flat_map(move |z| (894..906).map(move |y| (Cell { x, y, z }, true)))
        }));
        b.velocity = Vec3::X;
        b.apply_water_forces(&world, None);
        assert!(b.velocity.x > 0. && b.velocity.x < 1.);
        let impact = &b.immersion.hydro;
        assert!(impact.drag.x > 0.);
        assert!((b.mass * (b.velocity.x - 1.) + impact.drag.x).abs() < 1e-5);
        assert_eq!(impact.drag.y, 0.);
        assert_eq!(impact.reaction, Vec3::ZERO);
        assert!(impact.contact().is_some());
    }

    #[test]
    fn pressure_is_dissipative_and_acts_at_the_wet_face() {
        let face = Face {
            normal: -Vec3::Y,
            arm: Vec3::X * 0.1,
            area: 0.02,
            aspect: 1.,
        };
        let sample =
            |v, d| pressure(&[face], DVec3::ZERO, Quat::IDENTITY, v, Vec3::ZERO, |_| d).load;
        assert_eq!(sample(Vec3::Y, 0.01).force, Vec3::ZERO);
        assert_eq!(sample(-Vec3::Y, -0.02).force, Vec3::ZERO);
        assert_eq!(sample(-Vec3::Y, 0.5).force, Vec3::ZERO);
        let wet = sample(-Vec3::Y, 0.02);
        assert!(wet.force.y > 0. && wet.moment.z > 0.);
        assert!(sample(Vec3::new(8., -1., 0.), 0.02).force.y > wet.force.y);
    }

    #[test]
    fn pressure_never_adds_rigid_kinetic_energy_and_does_not_cross_a_lid() {
        let mut world = World::new(7);
        let mut trial = Trial::new("flat");
        let b = &mut trial.models.detached[0];
        let y = 900;
        b.center = DVec3::Y * (y as f64 * voxel_size());
        world.set_fluid_occupancy(
            (-6..=6).flat_map(|x| (-6..=6).map(move |z| (Cell { x, y: y - 1, z }, true))),
        );
        assert_eq!(
            water_cells(
                &world,
                None,
                Cell {
                    x: 0,
                    y: y - 1,
                    z: 0
                }
            ),
            1
        );
        for angle in [0., 0.3, 0.6, 1.2] {
            b.rotation = Quat::from_rotation_z(angle);
            b.velocity = Vec3::new(30., -12., 1.);
            b.angular = Vec3::Y * 80.;
            let before = b.kinetic_energy();
            b.apply_pressure(&world, None, STEP, &mut DepthCache::new());
            assert!(b.kinetic_energy() < before);
        }
        world.set(Cell { x: 0, y, z: 0 }, Material::Stone);
        assert_eq!(
            water_cells(
                &world,
                None,
                Cell {
                    x: 0,
                    y: y - 1,
                    z: 0
                }
            ),
            0
        );
    }
}

#[cfg(test)]
#[path = "pressure_oracle.rs"]
mod oracle;
