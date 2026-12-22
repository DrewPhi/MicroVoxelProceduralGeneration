//! One player, one surface and one weather epoch. Vehicle records are
//! embedded inside the terrain checksum before the hydraulic survey.
use crate::{
    aircraft::{checkpoint::terrain_key, Aircraft},
    destruction::Scene,
    mining::Mining,
    rowboat::Boat,
    spillway::checkpoint::{check, word},
    Camera, Result,
};
use frontier_world::World;
use std::io::Read;

const MAGIC: &[u8; 8] = b"FVFLEET1";
const MAX_RECORD: usize = 1 << 20;

pub(crate) fn enabled() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| crate::woodland_volume::render_option("FRONTIER_SHARED_WORLD", false))
}

pub(crate) struct View<'a> {
    pub boat: &'a Boat,
    pub flying: Option<&'a Aircraft>,
    pub parked: Option<&'a (Aircraft, Camera)>,
    pub camera: Camera,
    pub debris: &'a Scene,
}

pub(crate) struct Fleet {
    pub rowing: (Boat, Mining),
    pub flying: Option<Aircraft>,
    pub parked: Option<(Aircraft, Camera)>,
    pub debris: Scene,
}

fn record<'a>(src: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = usize::try_from(word(src)?)?;
    check(n <= MAX_RECORD && n <= src.len())?;
    let (bytes, rest) = src.split_at(n);
    *src = rest;
    Ok(bytes)
}

impl View<'_> {
    pub(crate) fn write(&self, world: &World, dst: &mut Vec<u8>) -> Result<()> {
        check(crate::physics::enabled())?;
        dst.extend(MAGIC);
        dst.extend(terrain_key(world).to_le_bytes());
        let mut append = |bytes: Vec<u8>| -> Result<()> {
            check(bytes.len() <= MAX_RECORD)?;
            dst.extend((bytes.len() as u64).to_le_bytes());
            dst.extend(bytes);
            Ok(())
        };
        append(self.boat.world_record()?)?;
        let (tag, plane) = match (self.flying, self.parked) {
            (None, None) => (0, Vec::new()),
            (Some(p), None) if !self.boat.aboard() => {
                (1, p.encode_checkpoint(self.camera, world.seed())?)
            }
            (None, Some((p, pose))) => (2, p.encode_checkpoint(*pose, world.seed())?),
            _ => return Err("Conflicting vehicle occupancy".into()),
        };
        append(plane)?;
        dst.push(tag);
        self.debris.write_scene(world, dst)?;
        Ok(())
    }
}

impl Fleet {
    pub(crate) fn read(
        src: &mut &[u8],
        world: &World,
        camera: Camera,
        walking: bool,
    ) -> Result<Self> {
        let mut p = src
            .strip_prefix(MAGIC)
            .ok_or("Missing shared vehicle checkpoint")?;
        if word(&mut p)? != terrain_key(world) {
            return Err("Terrain, edits or runway differ from the shared checkpoint".into());
        }
        let rowing = Boat::from_world_record(record(&mut p)?, world.seed())?;
        let plane = record(&mut p)?;
        let mut tag = [0];
        p.read_exact(&mut tag)?;
        check(!walking || !rowing.0.aboard())?;
        let (flying, parked) = match tag[0] {
            0 if plane.is_empty() => (None, None),
            1 if !rowing.0.aboard() && !walking => {
                let (aircraft, pose) = Aircraft::decode_checkpoint(plane, world.seed())?;
                check(
                    pose.position == camera.position
                        && pose.yaw == camera.yaw
                        && pose.pitch == camera.pitch
                        && pose.roll == camera.roll,
                )?;
                (Some(aircraft), None)
            }
            2 => (
                None,
                Some(Aircraft::decode_checkpoint(plane, world.seed())?),
            ),
            _ => return Err("Invalid shared vehicle occupancy".into()),
        };
        let debris = Scene::read_scene(&mut p, world)?;
        check(debris.support_cuts.is_some())?;
        *src = p;
        Ok(Self {
            rowing,
            flying,
            parked,
            debris,
        })
    }
}

impl crate::Viewer {
    /// Only create the airframe on first launch. Loading a wreck must not
    /// also manufacture a replacement on the runway.
    pub(super) fn park_aircraft_on_strip(&mut self) -> Result<()> {
        let runway = self
            .world
            .fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .ok_or("Missing world runway")?;
        let mut pose = self.camera;
        let mut plane =
            Aircraft::park_on_runway(&self.world, &mut pose, runway, self.flight_aircraft)
                .ok_or("Unable to park on shared runway")?;
        plane.enable_damage();
        plane.set_wind(self.flight_wind);
        plane.radar.equipped = self.airborne_radar;
        let (pose, _) = plane
            .step_out(&self.world, pose)
            .ok_or("Blocked aircraft doorway")?;
        self.parked_aircraft = Some((plane, pose));
        Ok(())
    }

    /// Explicit sandbox travel, only on foot. Leave the real vehicles,
    /// their loads, the wakes and the simulation clock where they are.
    pub(super) fn visit_vehicle(&mut self, plane: bool) -> Result<()> {
        if self.aircraft.is_some()
            || self.rowing.as_ref().is_none_or(|(b, _)| b.aboard())
            || self.pending_edit.is_some()
            || self.queued_player_action.is_some()
        {
            return Err("Leave the seat and finish pending edits first".into());
        }
        let camera = if plane {
            let (plane, pose) = self.parked_aircraft.as_ref().ok_or("No parked aircraft")?;
            let (_, eye) = plane
                .doorway(&self.world, *pose)
                .ok_or("Both doors are obstructed")?;
            eye
        } else {
            let (boat, models) = self.rowing.as_mut().unwrap();
            let hull = models
                .detached
                .first_mut()
                .ok_or("Missing hull")?
                .model_collider();
            let eye = [-1., 1.]
                .into_iter()
                .map(|side| boat.exit_eye(side))
                .find(|eye| {
                    !crate::walking::aabb_blocked(eye.to_array(), |cell| {
                        hull.material(cell)
                            .unwrap_or_else(|| self.world.blocking_material(cell))
                    })
                })
                .ok_or("No clearance beside the hull")?;
            let mut view = self.camera;
            view.set_explicit_pose(
                Some(eye.to_array()),
                Some(boat.position().with_y(eye.y).to_array()),
            );
            view
        };
        if let Some(m) = &self.mining {
            if crate::walking::aabb_blocked(camera.position.to_array(), |c| {
                m.walking_material(c)
                    .unwrap_or_else(|| self.world.blocking_material(c))
            }) {
                return Err("Debris obstructs the destination".into());
            }
        }
        if let Some(m) = &mut self.mining {
            m.cancel();
        }
        self.camera = camera;
        self.set_walking(true);
        self.keys.clear();
        self.pointer = None;
        Ok(())
    }
}

/// One short-range visibility test for both ends of a hand transfer.
/// The rendered hull and blades use their transformed native grids.
#[derive(Clone, Copy, Default)]
pub(crate) struct Reach<'a> {
    boat: Option<&'a Mining>,
    aircraft: Option<(crate::aircraft_model::ModelKind, glam::DVec3, glam::Mat3)>,
}

impl<'a> Reach<'a> {
    pub(crate) fn near(
        eye: glam::DVec3,
        boat: Option<&'a (Boat, Mining)>,
        parked: Option<&(Aircraft, Camera)>,
    ) -> Self {
        Self {
            boat: boat
                .filter(|(b, _)| eye.distance_squared(b.position()) < 64.)
                .map(|(_, m)| m),
            aircraft: parked
                .filter(|(_, view)| eye.distance_squared(view.position) < 144.)
                .map(|(plane, pose)| {
                    (
                        plane.kind(),
                        pose.position,
                        crate::aircraft::axes(*pose).transpose(),
                    )
                }),
        }
    }

    pub(crate) fn parked_solid(self, cell: frontier_world::Cell) -> bool {
        self.aircraft.is_some_and(|(kind, origin, inverse)| {
            let local = inverse * (glam::DVec3::from_array(cell.center_m()) - origin).as_vec3();
            crate::aircraft::parked_solid(kind, local)
        })
    }

    pub(crate) fn blocked(self, eye: glam::DVec3, dir: glam::Vec3, distance: f64) -> bool {
        self.boat.is_some_and(|m| {
            m.detached
                .iter()
                .any(|b| b.ray(eye, dir, distance).is_some())
        }) || self.aircraft.is_some()
            && frontier_world::raycast_cells(
                eye.to_array(),
                dir.as_dvec3().to_array(),
                distance,
                |c| {
                    self.parked_solid(c)
                        .then_some(frontier_world::Material::Stone)
                },
            )
            .is_some()
    }
}
