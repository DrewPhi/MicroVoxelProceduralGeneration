//! Opt-in wind mechanism demonstration. The shaft is fixed and the two
//! draw-only models use the same native render path as fallen voxel bodies.

use super::*;
use crate::{aircraft::Air, falling_body::FallingBody, physics::air};
use frontier_runtime::rotor::{Rotor, RotorControl};
use frontier_world::{
    construction::Blueprint, tree_felling::DetachedVoxelBody, vegetation::PlantVoxel,
};
use winit::{event::ElementState, keyboard::KeyCode};

const X: f64 = 329.;
const Z: f64 = 424.;
const MOTOR_SPEED: f64 = 4.;
const GUST: Vec3 = Vec3::new(2., 0., 13.);

#[derive(Default)]
pub(super) struct Trial {
    rig: Option<Rig>,
    motor: bool,
    brake: bool,
    reverse: bool,
    steady_wind: bool,
    stops: bool,
    rest: Option<f64>,
    debt: f64,
    clock: u64,
}

struct Rig {
    rotor: Rotor,
    pivot: DVec3,
    models: [FallingBody; 2],
}

fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FRONTIER_ROTOR_TRIAL").is_some())
}

fn translated(origin: Cell, c: Cell) -> Cell {
    Cell {
        x: origin.x + c.x,
        y: origin.y + c.y,
        z: origin.z + c.z,
    }
}

fn model(
    pivot: Cell,
    voxels: impl IntoIterator<Item = (Cell, Material, [f32; 3])>,
    seed: u64,
) -> FallingBody {
    FallingBody::new(
        DetachedVoxelBody {
            pivot,
            module: None,
            voxels: voxels
                .into_iter()
                .map(|(offset, material, color)| PlantVoxel {
                    cell: translated(pivot, offset),
                    material,
                    color,
                })
                .collect(),
        },
        Vec3::ZERO,
        seed,
    )
}

impl Rig {
    fn new(world: &World) -> Result<Self, Box<dyn std::error::Error>> {
        let ground = Cell::from_meters([X, world.height_m(X, Z), Z]);
        let pivot = Cell {
            y: ground.y + 23,
            ..ground
        };
        let mut moving = Vec::new();
        for y in -12..=12 {
            moving.push((Cell { x: 0, y, z: 0 }, Material::Wood, [0.56, 0.31, 0.12]));
        }
        // A deep paddle catches a crosswind broadside. The counterweight
        // paddle presents a narrow face to the same wind direction.
        for x in -12_i64..=12 {
            if x == 0 {
                continue;
            }
            let color = if x > 0 {
                [0.88, 0.55, 0.20]
            } else {
                [0.24, 0.54, 0.58]
            };
            let half_height = if x > 0 { 10 } else { 4 };
            for y in -half_height..=half_height {
                if x.abs() < 4 && y != -half_height && y != 0 && y != half_height {
                    continue;
                }
                if x > 0 {
                    let z = -((x - 7).abs().pow(2) / 12);
                    moving.push((Cell { x, y, z }, Material::Wood, color));
                    // Connect the stepped plate wherever depth changes.
                    let next = -((x + 1 - 7).abs().pow(2) / 12);
                    if x < 12 {
                        for gap in next.min(z)..=next.max(z) {
                            if gap != z {
                                moving.push((Cell { x, y, z: gap }, Material::Wood, color));
                            }
                        }
                    }
                } else {
                    let z = (x + 12) / 2;
                    moving.push((Cell { x, y, z }, Material::Wood, color));
                    if x < -1 && (x + 13) / 2 > z {
                        moving.push((Cell { x, y, z: z + 1 }, Material::Wood, color));
                    }
                }
            }
        }
        // Connect the two shaped panels to the shaft through a common native spar.
        let occupied: HashSet<_> = moving.iter().map(|&(cell, _, _)| cell).collect();
        for x in -12..=12 {
            for z in -4..=5 {
                let cell = Cell { x, y: 0, z };
                if !occupied.contains(&cell) {
                    moving.push((cell, Material::Wood, [0.56, 0.31, 0.12]));
                }
            }
        }
        let blueprint = Blueprint::new(moving.iter().map(|&(c, m, _)| (c, m)).collect())?;
        let mut rotor = Rotor::new(&blueprint, DVec3::ZERO, DVec3::Y)?;
        rotor.restore(0.35, 0.)?;
        let mut base = Vec::new();
        for y in -32..=-12 {
            for x in -10_i64..=10 {
                for z in -10_i64..=10 {
                    let radius = if y < -22 {
                        9
                    } else if y < -18 {
                        6
                    } else {
                        4
                    };
                    if x * x + z * z <= radius * radius {
                        let color = if y == -22 || y == -18 {
                            [0.55, 0.52, 0.47]
                        } else {
                            [0.40, 0.38, 0.34]
                        };
                        base.push((Cell { x, y, z }, Material::Stone, color));
                    }
                }
            }
        }
        let mut moving = model(pivot, moving, world.seed());
        let pivot = DVec3::from_array(pivot.center_m());
        moving.set_model_pose(pivot, Quat::IDENTITY);
        let base = model(Cell::from_meters(pivot.to_array()), base, world.seed());
        Ok(Self {
            rotor,
            pivot,
            models: [base, moving],
        })
    }
}

impl Mining {
    pub(crate) fn rotor_trial(
        &mut self,
        world: &World,
        dt: f32,
        air: Air<'_>,
    ) -> crate::Result<()> {
        if !enabled() {
            return Ok(());
        }
        if self.rotor.rig.is_none() {
            if std::env::var_os("FRONTIER_WORLD_SAVE").is_some() {
                return Err("rotor demo requires an unsaved world".into());
            }
            self.rotor.rig = Some(Rig::new(world).map_err(|e| e.to_string())?);
            eprintln!("Wind rotor controls • M motor • B brake • R reverse wind • N weather or steady test wind • L spring and stops");
        }
        let rig = self.rotor.rig.as_mut().unwrap();
        // Sample on the existing vehicle clock without depending on presentation rate.
        let step = f64::from(crate::physics::seconds(crate::physics::VEHICLE));
        self.rotor.debt = (self.rotor.debt + f64::from(dt)).min(step * 12.);
        let direction = if self.rotor.reverse { -1. } else { 1. };
        let control = RotorControl {
            motor_speed: MOTOR_SPEED,
            motor_torque: if self.rotor.motor { 18. } else { 0. },
            motor_power: if self.rotor.motor { 45. } else { 0. },
            brake_torque: if self.rotor.brake { 110. } else { 0. },
        };
        while self.rotor.debt >= step {
            self.rotor.debt -= step;
            self.rotor.clock += 1;
            let steady = self.rotor.steady_wind;
            let pivot = rig.pivot;
            // The compact machine shares one atmospheric sample at the axle.
            // Native faces still handle individual lever arms and shielding.
            let wind = if steady { GUST } else { air.wind(pivot) } * direction;
            let density = air::density(pivot.y) * air.ratio(pivot);
            let travel = if self.rotor.stops {
                let rest = *self.rotor.rest.get_or_insert_with(|| rig.rotor.angle());
                Some(frontier_runtime::rotor::Travel {
                    rest,
                    half_angle: std::f64::consts::FRAC_PI_3,
                    stiffness: 16.,
                    damping: 3.,
                })
            } else {
                self.rotor.rest = None;
                None
            };
            let result = rig.rotor.step_hinge(step, control, travel, |_| {
                Some(air::Sample { density, wind })
            })?;
            if self.rotor.clock % 120 == 0 {
                eprintln!(
                    "rotor wind={wind:?} speed={:.2}rad/s wind_torque={:.2}Nm motor={:.2}Nm brake={:.2}Nm",
                    result.speed, result.wind_torque, result.motor_torque, result.brake_torque,
                );
            }
        }
        rig.models[1].set_model_pose(rig.pivot, rig.rotor.rotation().as_quat());
        Ok(())
    }

    pub(crate) fn rotor_models(&self) -> &[FallingBody] {
        self.rotor.rig.as_ref().map_or(&[], |rig| &rig.models)
    }

    pub(crate) fn rotor_key(&mut self, key: KeyCode, state: ElementState, repeat: bool) -> bool {
        if !enabled() {
            return false;
        }
        let toggle = match key {
            KeyCode::KeyM => &mut self.rotor.motor,
            KeyCode::KeyB => &mut self.rotor.brake,
            KeyCode::KeyR => &mut self.rotor.reverse,
            KeyCode::KeyL => &mut self.rotor.stops,
            KeyCode::KeyN => &mut self.rotor.steady_wind,
            _ => return false,
        };
        if state == ElementState::Pressed && !repeat {
            *toggle = !*toggle;
        }
        true
    }
}
