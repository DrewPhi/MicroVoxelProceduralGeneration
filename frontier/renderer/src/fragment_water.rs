//! Resolve displaced solid volume and a surface impulse on pieces that have
//! already separated. Geometry is immutable for the lifetime of the shape.
use super::*;
use crate::voxel_waves::Surface;
use crate::{
    medium::Water,
    physics::{self, liquid::dissipative_scale},
};

pub(crate) struct Samples {
    points: Box<[Vec3]>,
    volume: f32,
    edge: f32,
}
impl Samples {
    pub(super) fn projected_limit(&self) -> f32 {
        self.volume / self.edge
    }

    pub(crate) fn new(count: usize, edge: f32, point: impl Fn(usize) -> Vec3) -> Self {
        Self::bounded(count, edge, point, 48)
    }

    // Every occupied cell in the ordinary 7³ strike patch contributes
    // separately. Preserve a hard ceiling for larger imported records.
    pub(crate) fn chip(count: usize, edge: f32, point: impl Fn(usize) -> Vec3) -> Self {
        Self::bounded(count, edge, point, 343)
    }

    fn bounded(count: usize, edge: f32, point: impl Fn(usize) -> Vec3, limit: usize) -> Self {
        let n = if count <= 1 || !physics::enabled() {
            0
        } else {
            count.min(limit)
        };
        let points = (0..n)
            .map(|i| point((2 * i + 1) * count / (2 * n)))
            .collect();
        Self {
            points,
            volume: count as f32 * edge.powi(3),
            edge,
        }
    }

    /// Gravity cancels from the lift/weight comparison. Use the same
    /// quadrature and partial immersion as the active solver.
    pub(crate) fn floats_at(&self, pose: Pose, water: Water<'_>, mass: f32) -> bool {
        let points: &[Vec3] = if self.points.is_empty() {
            &[Vec3::ZERO]
        } else {
            &self.points
        };
        let volume = self.volume / points.len() as f32;
        let mut displaced = 0.;
        for &point in points {
            let sample = pose.center + (pose.orientation * point).as_dvec3();
            if let Some(q) = water.liquid(sample) {
                displaced += q.density * volume * q.fraction(self.edge);
                if displaced > mass * 1.00001 {
                    return true;
                }
            }
        }
        false
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Exchange {
    pub impulse: Vec3,
    point: DVec3,
    weight: f32,
}
impl Exchange {
    pub(crate) fn contact(self) -> Option<DVec3> {
        (self.weight > 0.).then_some(self.point)
    }
    fn add(&mut self, impulse: Vec3, point: DVec3) {
        let w = impulse.length();
        if w > 0. {
            self.weight += w;
            self.point = self
                .point
                .lerp(point, f64::from(w) / f64::from(self.weight));
            self.impulse += impulse;
        }
    }
}

impl Fragment {
    pub(crate) fn liquid_step(
        &mut self,
        world: &World,
        surface: Option<&Surface>,
        dt: f32,
        out: &mut Exchange,
    ) {
        if !physics::enabled() || dt <= 0. {
            return;
        }
        let geometry = &self.shape.wet;
        let pose = self.pose;
        let rotation = pose.orientation;
        let water = Water { world, surface };
        let mut drag = physics::Load::default();
        let mut lift = physics::Load::default();
        let mut centroid = Vec3::ZERO;
        let mut current = Vec3::ZERO;
        let mut weight = 0.;
        let count = geometry.points.len().max(1);
        let volume = geometry.volume / count as f32;
        let area = geometry.volume.powf(2. / 3.) / count as f32;
        let points: &[Vec3] = if geometry.points.is_empty() {
            &[Vec3::ZERO]
        } else {
            &geometry.points
        };
        for &p in points {
            let arm = rotation * p;
            let position = pose.center + arm.as_dvec3();
            let Some(q) = water.liquid(position) else {
                continue;
            };
            let fraction = q.fraction(geometry.edge);
            lift.apply(
                Vec3::Y * (physics::GRAVITY * q.density * volume * fraction),
                arm,
            );
            let velocity = self.velocity + self.angular.cross(arm);
            let force = q.drag(velocity, area * fraction, 0.9);
            drag.apply(force, arm);
            let strength = force.length();
            weight += strength;
            current += q.velocity * strength;
            centroid += arm * strength;
        }
        if lift.force == Vec3::ZERO {
            return;
        }
        let axes = Mat3::from_quat(rotation);
        let inverse = axes * self.shape.inverse_inertia * axes.transpose();
        let mass = self.shape.mass;
        let scale = if weight > 0. {
            let s = dissipative_scale(
                drag,
                dt,
                mass,
                inverse,
                self.velocity - current / weight,
                self.angular,
            );
            out.add(
                -drag.force * (s * dt),
                pose.center + (centroid / weight).as_dvec3(),
            );
            s
        } else {
            0.
        };
        self.velocity += (lift.force + drag.force * scale) * (dt / mass);
        self.angular += inverse * (lift.moment + drag.moment * scale) * dt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::voxel_size;
    #[test]
    fn floating_and_sinking_fragments_exchange_horizontal_momentum() {
        if !physics::enabled() {
            return;
        }
        let edge = voxel_size() as f32;
        let c = Cell {
            x: -11,
            y: 900,
            z: 0,
        };
        let mut world = World::new(7);
        world.set_fluid_occupancy([(c, true), (Cell { y: 901, ..c }, true)]);
        let pose = Pose {
            center: DVec3::from_array(c.center_m()),
            orientation: Quat::IDENTITY,
        };
        for density in [600., 2650.] {
            let mass = density * edge.powi(3);
            let mut b = Fragment::voxel(pose, Vec3::X, Vec3::ZERO, edge, mass, [1.; 3]);
            let dt = physics::seconds(physics::VEHICLE);
            let mut exchange = Exchange::default();
            b.liquid_step(&world, None, dt, &mut exchange);
            assert!(((b.velocity.x - 1.) * mass + exchange.impulse.x).abs() < 1e-6);
            assert!((0. ..1.).contains(&b.velocity.x));
            assert_eq!(exchange.contact(), Some(pose.center));
            assert_eq!(b.velocity.y > GRAVITY * dt, density < 1000.);
        }
    }
}
