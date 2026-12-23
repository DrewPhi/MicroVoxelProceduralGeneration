//! Opt-in wind mechanism demonstration. The shaft is fixed and the two
//! models share native rendering and walker collision with fallen voxel bodies.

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
    request: Option<bool>,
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
        moving.set_model_pose(pivot, rotor.rotation().as_quat());
        moving.model_collider();
        let mut base = model(Cell::from_meters(pivot.to_array()), base, world.seed());
        base.model_collider();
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
        player: Occupant,
    ) -> crate::Result<()> {
        if !enabled() {
            return Ok(());
        }
        if self.rotor.rig.is_none() {
            if std::env::var_os("FRONTIER_WORLD_SAVE").is_some() {
                return Err("rotor demo requires an unsaved world".into());
            }
            self.rotor.rig = Some(Rig::new(world).map_err(|e| e.to_string())?);
            eprintln!("Wind rotor controls • M motor • B brake • R reverse wind • N weather or steady test wind • L spring and stops • F5 save shaft • F9 load shaft");
        }
        if let Some(load) = self.rotor.request.take() {
            match self.rotor.persist(world, player, load) {
                Ok(()) => eprintln!("Rotor {} at {SLOT}", if load { "loaded" } else { "saved" }),
                Err(e) => eprintln!("Rotor checkpoint failed: {e}"),
            }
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
            self.rotor.clock = self.rotor.clock.wrapping_add(1);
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
            let result = rig.rotor.step_obstructed(
                step,
                control,
                travel,
                |_| Some(air::Sample { density, wind }),
                |rotation| touches(&mut rig.models[1], pivot, rotation.as_quat(), player),
            )?;
            if self.rotor.clock % 120 == 0 {
                eprintln!(
                    "rotor wind={wind:?} speed={:.2}rad/s wind_torque={:.2}Nm motor={:.2}Nm brake={:.2}Nm",
                    result.speed, result.wind_torque, result.motor_torque, result.brake_torque,
                );
            }
        }
        rig.models[1].set_model_pose(rig.pivot, rig.rotor.rotation().as_quat());
        rig.models[1].model_collider();
        Ok(())
    }

    pub(super) fn rotor_material(&self, cell: Cell) -> Option<Material> {
        self.rotor
            .rig
            .as_ref()?
            .models
            .iter()
            .find_map(|m| m.collider().material(cell))
    }

    pub(crate) fn rotor_models(&self) -> &[FallingBody] {
        self.rotor.rig.as_ref().map_or(&[], |rig| &rig.models)
    }

    pub(crate) fn rotor_key(&mut self, key: KeyCode, state: ElementState, repeat: bool) -> bool {
        if !enabled() {
            return false;
        }
        if matches!(key, KeyCode::F5 | KeyCode::F9) {
            if state == ElementState::Pressed && !repeat {
                self.rotor.request = Some(key == KeyCode::F9);
            }
            return true;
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

const SLOT: &str = "output/rotor64/shaft.bin";
type Occupant = Option<(DVec3, DVec3)>;

// The walking controller sweeps canonical cells, rounded out to cell edges.
// Check the same cells in both directions so a spinning paddle cannot enter
// the space the player was just allowed to occupy.
fn touches(model: &mut FallingBody, pivot: DVec3, rotation: Quat, player: Occupant) -> bool {
    let Some((lo, hi)) = player else { return false };
    if pivot.clamp(lo, hi).distance_squared(pivot) > 4. {
        return false;
    }
    model.set_model_pose(pivot, rotation);
    let collider = model.model_collider();
    let first = Cell::from_meters((lo + voxel_size() * 0.5).to_array());
    let last = Cell::from_meters((hi - voxel_size() * 0.5).to_array());
    for x in first.x..=last.x {
        for z in first.z..=last.z {
            for y in first.y..=last.y {
                if collider.material(Cell { x, y, z }).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |acc, &b| {
        (acc ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

impl Trial {
    fn checkpoint(&self, seed: u64) -> Vec<u8> {
        let shaft = &self.rig.as_ref().unwrap().rotor;
        let mut out = b"FVAXLE01".to_vec();
        let toggles = [
            self.motor,
            self.brake,
            self.reverse,
            self.steady_wind,
            self.stops,
        ];
        let flags = toggles
            .iter()
            .enumerate()
            .fold(0u64, |v, (i, &on)| v | (u64::from(on) << i));
        for word in [
            seed,
            flags,
            self.clock,
            self.debt.to_bits(),
            shaft.angle().to_bits(),
            shaft.speed().to_bits(),
            self.rest.unwrap_or(shaft.angle()).to_bits(),
        ] {
            out.extend(word.to_le_bytes());
        }
        out.extend(checksum(&out).to_le_bytes());
        out
    }

    fn restored(world: &World, bytes: &[u8], player: Occupant) -> crate::Result<Self> {
        let word = |n: usize| u64::from_le_bytes(bytes[n * 8..n * 8 + 8].try_into().unwrap());
        if bytes.len() != 72
            || &bytes[..8] != b"FVAXLE01"
            || word(1) != world.seed()
            || word(8) != checksum(&bytes[..64])
        {
            return Err("incompatible or damaged axle checkpoint".into());
        }
        let flags = word(2);
        let clock = word(3);
        let [debt, angle, speed, rest] = [4, 5, 6, 7].map(|i| f64::from_bits(word(i)));
        let stops = flags & 16 != 0;
        let delta = (angle - rest + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
        if flags >= 32
            || clock == u64::MAX
            || !(0.0..f64::from(crate::physics::seconds(crate::physics::VEHICLE))).contains(&debt)
            || ![angle, rest]
                .iter()
                .all(|x| (0.0..std::f64::consts::TAU).contains(x))
            || !speed.is_finite()
            || speed.abs() > 1000.
            || (stops && delta.abs() > std::f64::consts::FRAC_PI_3 + 1e-10)
        {
            return Err("invalid rotor state".into());
        }
        let mut rig = Rig::new(world)?;
        rig.rotor.restore(angle, speed)?;
        let rotation = rig.rotor.rotation().as_quat();
        if touches(&mut rig.models[1], rig.pivot, rotation, player) {
            return Err("move away from the paddle before loading".into());
        }
        rig.models[1].set_model_pose(rig.pivot, rotation);
        rig.models[1].model_collider();
        Ok(Self {
            rig: Some(rig),
            motor: flags & 1 != 0,
            brake: flags & 2 != 0,
            reverse: flags & 4 != 0,
            steady_wind: flags & 8 != 0,
            stops,
            rest: stops.then_some(rest),
            clock,
            debt,
            request: None,
        })
    }

    fn persist(&mut self, world: &World, player: Occupant, load: bool) -> crate::Result<()> {
        let slot = std::path::Path::new(SLOT);
        if load {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(slot)?
                .take(73)
                .read_to_end(&mut bytes)?;
            *self = Self::restored(world, &bytes, player)?;
        } else {
            use std::io::Write;
            std::fs::create_dir_all(slot.parent().unwrap())?;
            let tmp = slot.with_extension(format!("tmp-{}", std::process::id()));
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&self.checkpoint(world.seed()))?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(tmp, slot)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_rotor_checkpoint_validates_motion_and_walker_clearance() {
        let world = World::new(19);
        let mut rig = Rig::new(&world).unwrap();
        rig.rotor.restore(0.8, 2.25).unwrap();
        let p = rig.pivot;
        let original = Trial {
            rig: Some(rig),
            motor: true,
            stops: true,
            rest: Some(0.6),
            steady_wind: true,
            clock: 123,
            debt: 0.0002,
            ..Trial::default()
        };
        let mut bytes = original.checkpoint(world.seed());
        let recovered = Trial::restored(&world, &bytes, None).unwrap();
        assert_eq!(bytes, recovered.checkpoint(world.seed()));
        let h = DVec3::splat(voxel_size() * 0.5);
        assert!(Trial::restored(&world, &bytes, Some((p - h, p + h))).is_err());
        assert!(Trial::restored(&world, &bytes[..48], None).is_err());
        bytes[43] ^= 1;
        assert!(Trial::restored(&world, &bytes, None).is_err());
    }
}
