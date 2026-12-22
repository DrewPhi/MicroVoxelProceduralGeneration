//! SI air density and bounded loads for separated rigid bodies.
use glam::{Mat3, Vec3};
pub const SEA_LEVEL_DENSITY: f32 = 1.225;
pub fn density(altitude: f64) -> f32 {
    SEA_LEVEL_DENSITY * (1. - 2.25577e-5 * (altitude as f32).clamp(-500., 11_000.)).powf(4.25588)
}

#[derive(Clone, Copy)]
pub struct Sample {
    pub density: f32,
    pub wind: Vec3,
}

pub struct Projection {
    pub size: Vec3,
    pub centers: [Vec3; 6],
    pub mass: f32,
    pub inverse: Mat3,
    /// Upper bound from occupied voxel count times voxel face area.
    pub max_area: f32,
}

impl Projection {
    /// All arguments and outputs in body axes around the mass centre.
    /// Face 2*i points in +i. Project the incoming air only, integrating
    /// quadratic resistance analytically along its local degree of freedom.
    pub fn step(
        &self,
        velocity: &mut Vec3,
        spin: &mut Vec3,
        dt: f32,
        mut sample: impl FnMut(Vec3) -> Option<Sample>,
    ) {
        let inverse_mass = self.mass.recip();
        for i in 0..3 {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let area = (self.size[j] * self.size[k]).min(self.max_area);
            if area <= 0. {
                continue;
            }
            for side in 0..2 {
                let axis = Vec3::AXES[i] * (if side == 0 { -1. } else { 1. });
                let center = self.centers[2 * i + side];
                let span = if self.size[j] > self.size[k] { j } else { k };
                // Sample opposite halves on long faces. Average the two
                // independently passive velocity updates to keep the bound
                // on light pieces, even at high angular speed.
                let split = self.size[span] > 0.25 && self.size[span] > 2. * self.size[i];
                let tip = if split {
                    Vec3::AXES[span] * (0.25 * self.size[span])
                } else {
                    Vec3::ZERO
                };
                let points = if split { 2 } else { 1 };
                let mut dv = Vec3::ZERO;
                let mut dw = Vec3::ZERO;
                for arm in [center - tip, center + tip].into_iter().take(points) {
                    let Some(gas) = sample(arm) else { continue };
                    let flow = gas.wind - *velocity - spin.cross(arm);
                    let speed = axis.dot(flow);
                    if speed <= 0. {
                        continue;
                    }
                    let torque = arm.cross(axis);
                    let angular = self.inverse * torque;
                    let mobility = inverse_mass + angular.dot(torque);
                    let resistance = 0.5 * 0.77 * gas.density * area * dt * speed;
                    let impulse =
                        resistance * speed / ((1. + resistance * mobility) * points as f32);
                    dv += axis * (inverse_mass * impulse);
                    dw += angular * impulse;
                }
                *velocity += dv;
                *spin += dw;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_stays_passive_and_transfers_momentum_at_the_exposed_face() {
        let box_drag = Projection {
            size: Vec3::ONE,
            centers: [Vec3::Y * 0.3; 6],
            mass: 1.,
            inverse: Mat3::IDENTITY,
            max_area: 1.,
        };
        let before = Vec3::X * 24.;
        let run = |altitude, wind, dt| {
            let mut velocity = before;
            let mut spin = Vec3::ZERO;
            box_drag.step(&mut velocity, &mut spin, dt, |_| {
                Some(Sample {
                    wind,
                    density: density(altitude),
                })
            });
            (velocity, spin)
        };
        assert_eq!(run(0., before, 0.1), (before, Vec3::ZERO));
        let (v, w) = run(0., Vec3::ZERO, 0.1);
        assert!(v.x < run(6000., Vec3::ZERO, 0.1).0.x && w.z > 0.);
        assert!((w - (Vec3::Y * 0.3).cross(v - before)).length() < 1e-5);
        let (v, w) = run(0., Vec3::ZERO, 50.);
        assert!(v.length_squared() + w.length_squared() < before.length_squared());
    }
}
#[test]
fn detached_wing_rolls_in_one_sided_gust_and_submerged_faces_receive_no_drag() {
    let wing = Projection {
        size: Vec3::new(4., 0.2, 1.),
        centers: [Vec3::ZERO; 6],
        mass: 8.,
        inverse: Mat3::IDENTITY,
        max_area: 4.,
    };
    let mut v = Vec3::ZERO;
    let mut w = Vec3::ZERO;
    wing.step(&mut v, &mut w, 1. / 120., |p| {
        (p.x > 0.).then_some(Sample {
            density: 1.22,
            wind: Vec3::Y * 18.,
        })
    });
    assert!(v.y > 0. && w.z > 0.);
    let before = (v, w);
    wing.step(&mut v, &mut w, 1. / 120., |_| None);
    assert_eq!(before, (v, w));
}
