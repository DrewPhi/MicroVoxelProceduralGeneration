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

const LEGACY: &[u8; 8] = b"FVFLEET1";
const MAGIC: &[u8; 8] = b"FVFLEET2";

pub(crate) fn has_fleet(src: &[u8]) -> bool {
    src.starts_with(MAGIC) || src.starts_with(LEGACY)
}
const MAX_RECORD: usize = 1 << 20;

pub(crate) fn enabled() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| crate::flags::enabled("FRONTIER_SHARED_WORLD", false))
}

pub(crate) struct View<'a> {
    pub boat: &'a Boat,
    pub flying: Option<&'a Aircraft>,
    pub parked: Option<&'a (Aircraft, Camera)>,
    pub camera: Camera,
    pub time: crate::physics::SceneTime,
    pub debris: &'a Scene,
}

pub(crate) struct Fleet {
    pub rowing: (Boat, Mining),
    pub flying: Option<Aircraft>,
    pub parked: Option<(Aircraft, Camera)>,
    pub time: crate::physics::SceneTime,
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
        let (tick, pending) = self.time.parts();
        dst.extend(tick.to_le_bytes());
        dst.extend(pending.to_le_bytes());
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
        let (time, mut p) = if let Some(mut p) = src.strip_prefix(MAGIC) {
            let tick = word(&mut p)?;
            let mut bytes = [0; 16];
            p.read_exact(&mut bytes)?;
            let time = crate::physics::SceneTime::restore(tick, u128::from_le_bytes(bytes))
                .ok_or("Invalid shared scene time")?;
            (time, p)
        } else {
            (
                Default::default(),
                src.strip_prefix(LEGACY)
                    .ok_or("Missing shared vehicle checkpoint")?,
            )
        };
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
            time,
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
            .game.world
            .fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .ok_or("Missing world runway")?;
        let mut pose = self.game.camera;
        let mut plane =
            Aircraft::park_on_runway(&self.game.world, &mut pose, runway, self.flight_aircraft)
                .ok_or("Unable to park on shared runway")?;
        plane.enable_damage();
        plane.set_wind(self.game.flight_wind);
        plane.radar.equipped = self.airborne_radar;
        let (pose, _) = plane
            .step_out(&self.game.world, pose)
            .ok_or("Blocked aircraft doorway")?;
        self.game.parked_aircraft = Some((plane, pose));
        Ok(())
    }

    /// Explicit sandbox travel, only on foot. Leave the real vehicles,
    /// their loads, the wakes and the simulation clock where they are.
    pub(super) fn visit_vehicle(&mut self, plane: bool) -> Result<()> {
        if self.game.aircraft.is_some()
            || self.game.rowing.as_ref().is_none_or(|(b, _)| b.aboard())
            || self.pending_edit.is_some()
            || self.queued_player_action.is_some()
        {
            return Err("Leave the seat and finish pending edits first".into());
        }
        let camera = if plane {
            let (plane, pose) = self.game.parked_aircraft.as_ref().ok_or("No parked aircraft")?;
            let (_, eye) = plane
                .doorway(&self.game.world, *pose)
                .ok_or("Both doors are obstructed")?;
            eye
        } else {
            let (boat, models) = self.game.rowing.as_mut().unwrap();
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
                            .unwrap_or_else(|| self.game.world.blocking_material(cell))
                    })
                })
                .ok_or("No clearance beside the hull")?;
            let mut view = self.game.camera;
            view.set_explicit_pose(
                Some(eye.to_array()),
                Some(boat.position().with_y(eye.y).to_array()),
            );
            view
        };
        if let Some(m) = &self.game.mining {
            if crate::walking::aabb_blocked(camera.position.to_array(), |c| {
                m.walking_material(c)
                    .unwrap_or_else(|| self.game.world.blocking_material(c))
            }) {
                return Err("Debris obstructs the destination".into());
            }
        }
        if let Some(m) = &mut self.game.mining {
            m.cancel();
        }
        self.game.camera = camera;
        self.set_walking(true);
        self.keys.clear();
        self.pointer = None;
        Ok(())
    }
}

/// One short-range visibility test for both ends of a hand transfer.
/// The rendered hull and blades use their transformed native grids.
#[derive(Default)]
pub(crate) struct Reach<'a> {
    boat: Option<&'a Mining>,
    aircraft: Option<(crate::aircraft::hull::Hull, glam::DVec3, glam::Mat3)>,
}

impl<'a> Reach<'a> {
    pub(crate) fn is_empty(&self) -> bool {
        self.boat.is_none() && self.aircraft.is_none()
    }

    pub(crate) fn near(
        eye: glam::DVec3,
        boat: Option<&'a (Boat, Mining)>,
        parked: Option<&(Aircraft, Camera)>,
    ) -> Self {
        Self {
            boat: boat
                .filter(|(_, m)| m.detached.iter().any(|b| {
                    b.within(eye, crate::EDIT_REACH + 2. * frontier_world::voxel_size())
                }))
                .map(|(_, m)| m),
            aircraft: parked.map(|(plane, pose)| (
                crate::aircraft::hull::Hull::new(plane, *pose),
                pose.position,
                crate::aircraft::axes(*pose).transpose(),
            )),
        }
    }

    pub(crate) fn parked_solid(&self, cell: frontier_world::Cell) -> bool {
        self.aircraft.as_ref().is_some_and(|(hull, origin, inverse)| {
            hull.contains(*inverse * (glam::DVec3::from_array(cell.center_m()) - *origin).as_vec3())
        })
    }

    pub(crate) fn overlaps(&self, cell: frontier_world::Cell) -> bool {
        self.boat.is_some_and(|m| m.detached.iter().any(|b| b.overlaps_voxel(cell)))
            || self.aircraft.as_ref().is_some_and(|(hull, origin, inverse)| {
                let center = (glam::DVec3::from_array(cell.center_m()) - *origin).as_vec3();
                hull.blocks_edit(*inverse, center, center, frontier_world::voxel_size() as f32)
            })
    }

    pub(crate) fn overlaps_box(&self, center: glam::DVec3, size: glam::Vec3) -> bool {
        let radius = f64::from(size.length()) * 0.5 + frontier_world::voxel_size();
        self.boat.is_some_and(|m| m.detached.iter().any(|b| {
            b.within(center, radius) && crate::falling_body::sweep::intersects_box(b, center, size)
        })) || self.aircraft.as_ref().is_some_and(|(hull, origin, inverse)| {
            hull.blocks_box(*inverse, (center - *origin).as_vec3(), size)
        })
    }

    pub(crate) fn parked_blocks(&self, eye: glam::DVec3, dir: glam::Vec3, distance: f64) -> bool {
        self.aircraft.as_ref().is_some_and(|(hull, origin, inverse)| {
            let start = (eye - *origin).as_vec3();
            let end = start + dir.normalize_or_zero() * distance as f32;
            hull.blocks_edit(*inverse, start, end, 0.)
        })
    }

    pub(crate) fn blocked(&self, eye: glam::DVec3, dir: glam::Vec3, distance: f64) -> bool {
        self.boat.is_some_and(|m| {
            m.detached
                .iter()
                .any(|b| b.ray(eye, dir, distance).is_some())
        }) || self.parked_blocks(eye, dir, distance)
    }
}

/// Inspect physical owners only. Render grids attached to the vessel, carried
/// fragments and intact aircraft stations already contribute through a parent.
impl crate::Viewer {
    pub(super) fn inspect_scene(&self) {
        use crate::physics::contact::graph::Node;
        let mut sums = [Totals::default(); 5];
        let mut ids = std::collections::HashSet::new();
        let mut visit = |group: usize, body: Node| {
            if !ids.insert(body.id) {
                eprintln!("Duplicate physical owner {}", body.id);
                return;
            }
            sums[group].add(body);
        };
        if let Some((boat, _)) = &self.game.rowing {
            visit(0, boat.node());
        }
        if let Some(p) = &self.game.aircraft {
            visit(1, p.node(self.game.camera));
        }
        if let Some((p, pose)) = &self.game.parked_aircraft {
            visit(1, p.node(*pose));
        }
        if let Some(m) = &self.game.mining {
            for b in &m.detached {
                visit(2, b.node());
            }
            for b in m.chip_nodes() {
                visit(3, b);
            }
        }
        for b in &self.game.destruction.bodies {
            visit(4, b.node());
        }
        eprintln!(
            "Scene tick {}  pending {:.3} ms",
            self.game.scene_time.tick(),
            self.game.scene_time.pending_seconds() * 1000.
        );
        for (label, sum) in [
            "hull and load",
            "aircraft",
            "detached solids",
            "loose chips",
            "wreckage",
        ]
        .into_iter()
        .zip(sums)
        {
            if sum.count > 0 {
                eprintln!(
                    "  {label}  {} bodies  {:.3} kg  momentum {:.3?} kg m/s  kinetic {:.3} J",
                    sum.count,
                    sum.mass,
                    sum.momentum.to_array(),
                    sum.kinetic
                );
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Totals {
    count: usize,
    mass: f64,
    momentum: glam::DVec3,
    kinetic: f64,
}
impl Totals {
    fn add(&mut self, b: crate::physics::contact::graph::Node) {
        let m = b.inverse_mass.recip();
        self.count += 1;
        self.mass += m;
        self.momentum += b.velocity * m;
        self.kinetic += 0.5
            * (b.velocity.length_squared() * m + b.spin.dot(b.inverse_inertia.inverse() * b.spin));
    }
}
