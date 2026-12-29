//! Optional controller record inside the native play checksum. Movement is
//! resolved from the physical eye, while an ascending step may still be
//! easing on screen. Input devices and per-tick cell lookups stay local.
use super::*;
use crate::{aircraft::checkpoint::Field, mining, save_file::Atmosphere, Camera, Result, Viewer};
use frontier_runtime::routes::Route;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"FVFEET01";

pub(crate) struct PlayerView<'a> {
    controller: &'a WalkingCamera,
    camera: Camera,
    walking: bool,
    smoothing: bool,
}

pub(crate) struct Player {
    pub(crate) fleet: Option<Box<crate::shared_world::Fleet>>,
    controller: WalkingCamera,
    camera: Camera,
    walking: bool,
    smoothing: bool,
}

impl PlayerView<'_> {
    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        let offset = out.len();
        let c = self.controller;
        out.extend(MAGIC);
        self.camera.write_field(out);
        self.walking.write_field(out);
        self.smoothing.write_field(out);
        c.vertical_velocity.write_field(out);
        c.inherited.write_field(out);
        c.velocity.write_field(out);
        c.grounded.write_field(out);
        c.jump_was_held.write_field(out);
        c.last_eye.write_field(out);
        c.presented_eye.write_field(out);
        c.dive_held.write_field(out);
        c.crouch.write_field(out);
        c.water_height.write_field(out);
        c.wet_fraction.write_field(out);
        c.current.write_field(out);
        // Reject invalid live motion before replacing a known good save.
        let mut data = &out[offset..];
        if Player::read(&mut data)?.is_none() || !data.is_empty() {
            return Err("Invalid native player record".into());
        }
        Ok(())
    }
}

impl Player {
    pub(crate) fn read_fleet(&mut self, src: &mut &[u8], world: &World) -> Result<()> {
        if crate::shared_world::has_fleet(src) {
            self.fleet = Some(Box::new(crate::shared_world::Fleet::read(
                src,
                world,
                self.camera,
                self.walking,
            )?));
        }
        Ok(())
    }

    fn view(&self) -> PlayerView<'_> {
        PlayerView {
            camera: self.camera,
            controller: &self.controller,
            walking: self.walking,
            smoothing: self.smoothing,
        }
    }

    pub(crate) fn read(input: &mut &[u8]) -> Result<Option<Self>> {
        let Some(mut p) = input.strip_prefix(MAGIC) else {
            return Ok(None);
        };
        if !crate::physics::enabled() {
            return Err("Saved walking state requires FRONTIER_PHYSICS_64=1".into());
        }
        let camera = Camera::read_field(&mut p)?;
        let walking = bool::read_field(&mut p)?;
        let smoothing = bool::read_field(&mut p)?;
        let controller = WalkingCamera {
            vertical_velocity: Field::read_field(&mut p)?,
            inherited: Field::read_field(&mut p)?,
            velocity: Field::read_field(&mut p)?,
            grounded: Field::read_field(&mut p)?,
            jump_was_held: Field::read_field(&mut p)?,
            last_eye: Field::read_field(&mut p)?,
            impact_start: None,
            presented_eye: Field::read_field(&mut p)?,
            dive_held: Field::read_field(&mut p)?,
            crouch: Field::read_field(&mut p)?,
            water_height: Field::read_field(&mut p)?,
            wet_fraction: Field::read_field(&mut p)?,
            current: Field::read_field(&mut p)?,
            samples: Default::default(),
        };
        let c = &controller;
        if camera.position.abs().max_element() >= 1e10
            || camera.far <= 0.
            || camera.far > 1e9
            || !(0. ..180.).contains(&camera.fov_y)
            || camera.fov_y == 0.
            || !(-EPS..=CROUCH_DEPTH + EPS).contains(&c.crouch)
            || !(0. ..=1.).contains(&c.wet_fraction)
            || c.last_eye
                .into_iter()
                .chain(c.presented_eye)
                .flatten()
                .chain(c.water_height)
                .any(|v| v.abs() >= 1e10)
            || c.inherited
                .into_iter()
                .chain(c.velocity)
                .chain(c.current)
                .chain([c.vertical_velocity])
                .any(|v| v.abs() > 10000.)
            || (c.grounded && c.vertical_velocity != 0.)
        {
            return Err("Invalid saved player position or motion".into());
        }
        *input = p;
        Ok(Some(Self {
            fleet: None,
            camera,
            controller,
            walking,
            smoothing,
        }))
    }
}

// A load must start at the original authored terrain. Overlaying a file on
// the current mine would retain every cut made after F5.
pub(crate) struct Slot {
    base: World,
    spawn: Camera,
    red: bool,
    path: PathBuf,
    // Read-only fallback for Earth saves made before manual slots were split.
    legacy_path: Option<PathBuf>,
    // An input-locked benchmark owns its camera, never the player on disk.
    deferred_player: Option<Player>,
}

pub(crate) fn expedition_path(world: &World, autosave: bool) -> Option<PathBuf> {
    let key = mining::session::earth_checkpoint_key(world)?;
    let prefix = if autosave { "expedition" } else { "expedition-manual" };
    Some(Path::new("output/earth-play").join(format!(
        "{prefix}-{}-{key:016x}{}.bin",
        world.seed(),
        mining::wildlife_slot()
    )))
}

impl Slot {
    pub(crate) fn new(world: &World, spawn: Camera, red: bool, path: Option<&Path>) -> Self {
        let mut legacy_path = None;
        let path = path.map(Path::to_owned).unwrap_or_else(|| {
            let directory = if world.is_highlands() && world.fbm_terrain().is_some_and(|t| t.dirt_runway().is_some()) {
                "output/highlands-play/runway"
            } else if world.is_highlands() {
                "output/highlands-play"
            } else {
                "output/play64"
            };
            let fallback = Path::new(directory).join(format!("mining-{}.bin", world.seed()));
            if let Some(key) = mining::session::earth_checkpoint_key(world) {
                legacy_path = Some(fallback);
                Path::new("output/earth-play").join(format!("mining-{}-{key:016x}.bin", world.seed()))
            } else {
                fallback
            }
        });
        Self {
            base: world.clone(),
            spawn,
            red,
            path,
            legacy_path,
            deferred_player: None,
        }
    }

    fn restore_path(&self) -> Result<&Path> {
        if let Some(old) = &self.legacy_path {
            // Never bypass a current generation, even a damaged one. start()
            // verifies the old slot's full Earth identity before accepting it.
            if !mining::session::has_generation(&self.path)? && mining::session::has_generation(old)? {
                return Ok(old);
            }
        }
        Ok(&self.path)
    }
}

impl Viewer {
    pub(crate) fn load_mine(&mut self, interactive: bool) -> Result<()> {
        let slot = self.mine_slot.as_mut().ok_or("No native play slot")?;
        let path = slot.restore_path()?.to_owned();
        let (world, mut mining, mut water, mut player) = mining::session::start(
            &path,
            &slot.base,
            slot.red,
            slot.spawn.position,
            interactive,
            crate::shared_world::enabled(),
            Atmosphere {
                session: self.game.world_weather.as_mut(),
                clock: &mut self.game.weather_clock,
                settings: &mut self.visual_settings,
            },
        )?;
        if let Some(old) = &self.game.play_water {
            water.motion.invalidate_uploads(&old.motion);
        }
        if let Some(fleet) = player.as_mut().and_then(|p| p.fleet.take()) {
            self.game.scene_time = fleet.time;
            self.game.rowing = Some(fleet.rowing);
            self.game.aircraft = fleet.flying;
            self.game.parked_aircraft = fleet.parked;
            self.game.destruction = fleet.debris;
            self.keys.clear();
        }
        if let Some(previous) = self.game.mining.as_mut().filter(|_| interactive) {
            mining.keep_blueprint(previous);
        }
        self.game.world = world;
        self.game.mining = Some(mining);
        self.game.play_water = Some(water);
        if interactive {
            // A scripted camera would overwrite the restored pose next tick.
            self.route = Route::Stationary;
        }
        if (self.game.aircraft.is_none() || crate::shared_world::enabled())
            && !self.benchmark_input_lock
            && self.route == Route::Stationary
        {
            slot.deferred_player = None;
            if let Some(player) = player {
                self.game.camera = player.camera;
                self.game.walking = player.controller;
                self.visual_settings.walking = player.walking;
                if let Some(ui) = &mut self.settings_ui {
                    ui.set_walking(player.walking);
                }
                self.visual_settings.step_smoothing = player.smoothing;
            } else if interactive {
                self.game.walking.reset();
                self.game.camera = slot.spawn;
            }
        } else {
            slot.deferred_player = player;
        }
        if interactive {
            self.game.player_edit.cancel();
            self.queued_player_action = None;
            self.pointer = None;
            self.torch_check_revision = None;
            eprintln!("Mining restored at {}", path.display());
            self.throw_started = None;
            // The new scene owns its solver debts. Discard wall time from the abandoned session.
            self.presentation = Default::default();
            self.close_cockpit_cursor();
        }
        Ok(())
    }

    pub(crate) fn save_mine(&mut self, interactive: bool) -> Result<()> {
        // Exit autosaves and manual checkpoints must both reject a transient
        // charge before advancing the previous generation on disk.
        self.game.mining.as_mut().ok_or("No mining session")?.check_bomb_save()?;
        if let Some(water) = &mut self.game.play_water {
            water.voxels.finish_frame(&mut water.falls);
        }
        let slot = self.mine_slot.as_ref().ok_or("No native play slot")?;
        if let Some(dir) = slot.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let player = if self.benchmark_input_lock
            || (self.game.aircraft.is_some() && !crate::shared_world::enabled())
            || (!interactive && self.route != Route::Stationary)
        {
            slot.deferred_player.as_ref().map(Player::view)
        } else {
            crate::physics::enabled().then_some(PlayerView {
                camera: self.game.camera,
                controller: &self.game.walking,
                walking: self.visual_settings.walking,
                smoothing: self.visual_settings.step_smoothing,
            })
        };
        if crate::physics::enabled() {
            mining::session::retain_previous(&slot.path)?;
        }
        mining::session::save_play(
            &slot.path,
            &mut self.game.world,
            self.game.mining.as_mut().ok_or("No mining session")?,
            self.game.play_water.as_mut().ok_or("No water session")?,
            Some(Atmosphere {
                session: self.game.world_weather.as_mut(),
                clock: &mut self.game.weather_clock,
                settings: &mut self.visual_settings,
            }),
            player,
            if crate::shared_world::enabled() {
                Some(crate::shared_world::View {
                    time: self.game.scene_time,
                    boat: &self.game.rowing.as_ref().ok_or("Missing shared vessel")?.0,
                    flying: self.game.aircraft.as_ref(),
                    parked: self.game.parked_aircraft.as_ref(),
                    camera: self.game.camera,
                    debris: &self.game.destruction,
                })
            } else {
                None
            },
        )?;
        eprintln!("Mining saved at {}", slot.path.display());
        Ok(())
    }

    pub(crate) fn mine_checkpoint(&mut self, restore: bool) -> Result<()> {
        if self.pending_teleport.is_some()
            || self.pending_edit.is_some()
            || self.queued_player_action.is_some()
        {
            return Err("Finish the active terrain edit or teleport before a checkpoint".into());
        }
        let result = if restore {
            self.load_mine(true)
        } else {
            self.save_mine(true)
        };
        if result.is_ok() && !restore && !self.benchmark_input_lock {
            // Keep the new F5 pose authoritative on exit as well. Otherwise
            // a scripted route could autosave the older deferred player.
            self.route = Route::Stationary;
        }
        // Do not turn a blocking save into a long gravity or weather tick.
        self.last_frame = std::time::Instant::now();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{play_water::Interactions, settings::VisualSettings, world_weather::Clock};
    use frontier_runtime::weather::SolarClock;
    use glam::DVec3;

    fn snapshot(camera: Camera, c: &WalkingCamera) -> PlayerView<'_> {
        PlayerView {
            camera,
            controller: c,
            walking: true,
            smoothing: true,
        }
    }

    fn record(camera: Camera, c: &WalkingCamera) -> Vec<u8> {
        let mut b = Vec::new();
        snapshot(camera, c).write(&mut b).unwrap();
        b
    }

    #[test]
    fn desktop_launcher_options_expedition_manual_slot_is_independent() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        let world = World::highlands(44);
        let normal = Slot::new(&world, Camera::fixture(), false, None);
        let automatic = expedition_path(&world, true).unwrap();
        let fresh = expedition_path(&world, false).unwrap();
        let manual = Slot::new(&world, Camera::fixture(), false, Some(&fresh));
        assert_eq!(manual.path, fresh);
        assert_ne!(manual.path, normal.path);
        assert_ne!(manual.path, automatic);
        assert!(manual.legacy_path.is_none());
        assert_eq!(manual.restore_path().unwrap(), fresh.as_path());
    }

    #[test]
    fn highlands_save_identity_respects_named_slots_and_the_classic_default() {
        let world = World::highlands(44);
        let custom = Path::new("chosen/explicit.bin");
        let named = Slot::new(&world, Camera::fixture(), false, Some(custom));
        assert_eq!(named.path, custom);
        assert!(named.legacy_path.is_none());
        if !frontier_world::volume_fbm::earth::enabled() {
            let classic = Slot::new(&world, Camera::fixture(), false, None);
            assert_eq!(classic.path, Path::new("output/highlands-play/mining-44.bin"));
            assert!(classic.legacy_path.is_none());
        }
    }

    #[test]
    #[ignore = "Earth generator selected at process startup"]
    fn earth_spring_manual_checkpoint_preserves_the_legacy_file_and_channel() {
        assert!(frontier_world::volume_fbm::earth::enabled());
        let mut base = World::highlands(44);
        let bare = Slot::new(&base, Camera::fixture(), false, None);
        let mut basin = frontier_world::highlands_water::waterfall_watershed(&base, [53204, -94475]).unwrap();
        let lip = basin.spring.lip;
        let [bottom, _] = basin.water_span(lip.x, lip.z).unwrap();
        let stone = Cell { y: bottom, ..lip };
        base.highlands_spring = Some([basin.spring.source, lip, basin.spring.pool]);
        base.replay_terrain_edits(std::mem::take(&mut basin.spring.edits));
        base.highlands_watershed = Some(std::sync::Arc::new(basin));
        let mut slot = Slot::new(&base, Camera::fixture(), false, None);
        assert!(slot.path.starts_with("output/earth-play"));
        assert_ne!(slot.path, bare.path);
        assert_eq!(slot.legacy_path.as_deref(), Some(Path::new("output/highlands-play/mining-44.bin")));

        let dir = std::env::temp_dir().join(format!("frontier-earth-slot-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let old = dir.join("old.bin");
        slot.path = dir.join("new.bin");
        slot.legacy_path = Some(old.clone());
        let mut world = base.clone();
        let mut mine = mining::Mining::new(false);
        let mut water = Interactions::default();
        water.place_channel_stone(&mut world, stone).unwrap();
        let mut clock = Clock::new(45., SolarClock::new(45., 600.));
        let mut settings = VisualSettings::default();
        mining::session::save_play(
            &old, &mut world, &mut mine, &mut water,
            Some(Atmosphere { session: None, clock: &mut clock, settings: &mut settings }),
            None, None,
        ).unwrap();
        let bytes = std::fs::read(&old).unwrap();
        assert_eq!(slot.restore_path().unwrap(), old.as_path());
        let (scene, _) = crate::save_file::split_play(&bytes).unwrap();
        assert!(mining::session::load(bare.base, false, vec![], Some(scene)).is_err());

        let (mut restored, mut mine, mut water, _) = mining::session::start(
            slot.restore_path().unwrap(), &slot.base, false, DVec3::ZERO, true, false,
            Atmosphere { session: None, clock: &mut clock, settings: &mut settings },
        ).unwrap();
        assert_eq!(restored.material(stone), Material::Stone);
        assert_eq!(restored.highlands_spring, base.highlands_spring);
        assert!(!slot.path.exists());
        mining::session::save(&slot.path, &mut restored, &mut mine, &mut water).unwrap();
        assert_eq!(slot.restore_path().unwrap(), slot.path.as_path());
        assert_eq!(std::fs::read(&old).unwrap(), bytes);
        std::fs::remove_file(old).unwrap();
        std::fs::remove_file(slot.path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn f9_restores_distinct_terrain_revision_and_visible_edit_diff() {
        let source = World::new(19).with_vegetation();
        let slot = Slot::new(&source, Camera::fixture(), false, None);
        let a = Cell {
            x: 1,
            y: 100000,
            z: 3,
        };
        let b = Cell { x: 2, ..a };
        let mut live = source.clone();
        let mut saved = source.clone();
        live.set(a, Material::Stone);
        saved.set(b, Material::Wood);
        let mine = mining::Mining::new(false);
        let mut water = Interactions::default();
        let reload = |snapshot: &World, water: &mut Interactions| {
            let bytes = mining::session::encode(snapshot, &mine, water).unwrap();
            mining::session::load(slot.base.clone(), false, vec![], Some(&bytes))
                .unwrap()
                .0
        };
        let loaded = reload(&saved, &mut water);
        // Renderer revision guards, native overlay patches and vegetation
        // differencing use these three views of the same source lineage.
        assert!(loaded.shares_terrain_source_lineage(&live));
        assert!(loaded.revision() > live.revision() && loaded.revision() > saved.revision());
        assert_eq!(live.changed_override_cells(&loaded), vec![a, b]);
        assert_eq!(live.changed_edit_cells(&loaded), vec![a, b]);
        let clean = reload(&source, &mut water);
        assert_ne!(clean.revision(), loaded.revision());
        assert_eq!(loaded.changed_edit_cells(&clean), vec![b]);
        assert!(clean.changed_edit_cells(&source).is_empty());
    }

    #[test]
    fn walking_record_rejects_invalid_positions_and_short_reads() {
        if !crate::physics::enabled() {
            return;
        }
        let camera = Camera::fixture();
        let mut controller = WalkingCamera::default();
        controller.leave_seat(camera.position.to_array(), [2., 0., -3.]);
        controller.water_input(Some(12.), true, [0.25, 0.75]);
        let mut bytes = record(camera, &controller);
        for len in MAGIC.len()..bytes.len() {
            assert!(Player::read(&mut &bytes[..len]).is_err());
        }
        bytes[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(Player::read(&mut bytes.as_slice()).is_err());
        controller.crouch = CROUCH_DEPTH + 0.25;
        assert!(snapshot(camera, &controller).write(&mut vec![]).is_err());
        assert!(Player::read(&mut &b"FVREACH1"[..]).unwrap().is_none());
    }

    #[test]
    fn mine_file_restores_eased_step_and_continues_real_motion() {
        if !crate::physics::enabled() {
            return;
        }
        let path = std::env::temp_dir().join(format!("frontier-feet-{}", std::process::id()));
        let base = World::new(19);
        let mut world = base.clone();
        let floor = 1000.;
        let mut walker = WalkingCamera::default();
        let mut camera = Camera {
            position: DVec3::new(0., floor + EYE_HEIGHT, 0.),
            ..Camera::fixture()
        };
        let y = Cell::from_meters([0., floor, 0.]).y;
        for x in -6..60 {
            for z in -6..6 {
                world.set(
                    Cell {
                        x,
                        y: if x < 8 { y - 1 } else { y + 2 },
                        z,
                    },
                    Material::Stone,
                );
            }
        }
        let dt = 1. / 60.;
        for _ in 0..24 {
            camera.position = DVec3::from_array(walker.advance_presented(
                &world,
                camera.position.to_array(),
                [2., 0.],
                false,
                dt,
                true,
            ));
            if walker.last_eye != walker.presented_eye {
                break;
            }
        }
        assert!(walker.grounded && walker.last_eye != walker.presented_eye);
        let mut clock = Clock::new(45., SolarClock::new(45., 600.));
        let mut settings = VisualSettings::default();
        let mut mining = mining::Mining::new(true);
        let mut water = Interactions::default();
        let bytes = record(camera, &walker);
        mining::session::save_play(
            &path,
            &mut world,
            &mut mining,
            &mut water,
            Some(Atmosphere {
                session: None,
                clock: &mut clock,
                settings: &mut settings,
            }),
            Some(snapshot(camera, &walker)),
            None,
        )
        .unwrap();
        let cut = Cell {
            x: 9,
            y: y + 2,
            z: 0,
        };
        world.set(cut, Material::Air);
        clock.seconds = 65.;
        let (restored, _, _, player) = mining::session::start(
            &path,
            &base,
            true,
            DVec3::ZERO,
            true,
            false,
            Atmosphere {
                session: None,
                clock: &mut clock,
                settings: &mut settings,
            },
        )
        .unwrap();
        assert_eq!(clock.seconds, 45.);
        assert_eq!(restored.material(cut), Material::Stone);
        assert_eq!(world.material(cut), Material::Air);
        world.set(cut, Material::Stone);
        let mut copy = player.unwrap();
        assert!(copy.walking && copy.smoothing && copy.controller.samples.is_empty());
        assert_eq!(bytes, record(copy.camera, &copy.controller));
        let mut jumped = false;
        let mut crouched = false;
        let mut wet = false;
        for tick in 0..240 {
            let step = |c: &mut WalkingCamera, pose: &mut Camera, w: &World| {
                c.water_input(
                    (tick >= 155).then_some(floor + 2.),
                    (110..145).contains(&tick) || tick > 220,
                    [0.2, 0.],
                );
                pose.position = DVec3::from_array(c.advance_presented(
                    w,
                    pose.position.to_array(),
                    [0.4, 0.],
                    (8..105).contains(&tick) || tick > 190,
                    dt,
                    true,
                ));
            };
            step(&mut walker, &mut camera, &world);
            step(&mut copy.controller, &mut copy.camera, &restored);
            jumped |= walker.vertical_velocity > 4.;
            crouched |= walker.crouch > 0.5;
            wet |= walker.wet_fraction > 0.6;
            let encoded = record(camera, &walker);
            assert_eq!(
                encoded,
                record(copy.camera, &copy.controller),
                "movement tick {tick}"
            );
            if matches!(tick, 22 | 91 | 130 | 185 | 229) {
                copy = Player::read(&mut encoded.as_slice()).unwrap().unwrap();
            }
        }
        assert!(jumped && crouched && wet);
        // A world saved before player state was added retains its spawn behavior.
        mining::session::save(&path, &mut world, &mut mining, &mut water).unwrap();
        let (_, _, _, legacy) = mining::session::start(
            &path,
            &base,
            true,
            DVec3::ZERO,
            true,
            false,
            Atmosphere {
                session: None,
                clock: &mut clock,
                settings: &mut settings,
            },
        )
        .unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(legacy.is_none());
        eprintln!("walking record {} bytes, 240 matching movement ticks after step, jump, crouch and swim saves",bytes.len());
    }
}

#[cfg(test)]
mod shared_tests {
    use super::*;
    use crate::{
        aircraft::Aircraft,
        aircraft_model::ModelKind,
        destruction::Scene,
        play_water::Interactions,
        rowboat::Boat,
        shared_world::{Fleet, View},
    };
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    use glam::{DVec3, Vec3};

    #[test]
    fn shared_world_occupancy_and_terrain_restore() {
        if !crate::physics::enabled() {
            return;
        }
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let base = World::from_fbm_terrain(terrain);
        let mut world = base.clone();
        let edit = Cell {
            x: 0,
            y: 100000,
            z: 1,
        };
        world.set(edit, Material::Stone);
        let (mut boat, _) = Boat::river_trial(&world);
        let mut water = Interactions::default();
        boat.advance_on(&world, &water.motion, Vec3::ZERO, 1. / 30., [0.2, 0.1]);
        let mut camera = Camera {
            position: boat.position() + DVec3::Y * 140.,
            ..Camera::fixture()
        };
        let mut plane = Aircraft::enter_as(&world, &mut camera, ModelKind::Da62);
        plane.enable_damage();
        let parked = (plane, camera);
        let debris = Scene::interactive();
        let walker = WalkingCamera::default();
        let mut mining = mining::Mining::new(true);
        let path = std::env::temp_dir().join(format!("frontier-shared-{}", std::process::id()));
        for mode in 0..4 {
            if mode == 1 {
                boat.disembark(boat.exit_eye(1.)).unwrap();
            }
            let mut time = crate::physics::SceneTime::default();
            time.advance(std::time::Duration::from_millis(253));
            let fleet = View {
                time,
                boat: &boat,
                flying: (mode == 2).then_some(&parked.0),
                parked: (mode == 3).then_some(&parked),
                camera,
                debris: &debris,
            };
            let player = PlayerView {
                controller: &walker,
                camera,
                walking: mode == 1 || mode == 3,
                smoothing: true,
            };
            mining::session::save_play(
                &path,
                &mut world,
                &mut mining,
                &mut water,
                None,
                Some(player),
                Some(fleet),
            )
            .unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let (loaded, _, mut surface, player) =
                mining::session::restore_test(base.clone(), true, &bytes).unwrap();
            assert_eq!(loaded.material(edit), Material::Stone);
            let mut player = player.unwrap();
            let mut next = player.fleet.take().unwrap();
            assert_eq!(next.time, time);
            assert_eq!(next.rowing.0.aboard(), mode == 0);
            assert_eq!(next.flying.is_some(), mode == 2);
            assert_eq!(next.parked.is_some(), mode == 3);
            assert_eq!(
                next.rowing.0.world_record().unwrap(),
                boat.world_record().unwrap()
            );
            let mut raw = Vec::new();
            View {
                time: next.time,
                boat: &next.rowing.0,
                flying: next.flying.as_ref(),
                parked: next.parked.as_ref(),
                camera,
                debris: &next.debris,
            }
            .write(&loaded, &mut raw)
            .unwrap();
            assert!(
                Fleet::read(&mut &raw[..raw.len() - 1], &loaded, camera, player.walking).is_err()
            );
            assert!(Fleet::read(&mut &raw[..], &base, camera, player.walking).is_err());
            let mut legacy = b"FVFLEET1".to_vec();
            legacy.extend(&raw[32..]);
            let old = Fleet::read(&mut &legacy[..], &loaded, camera, player.walking).unwrap();
            assert_eq!(old.time, Default::default());
            raw[8] |= 1;
            assert!(Fleet::read(&mut &raw[..], &loaded, camera, player.walking).is_err());
            for _ in 0..12 {
                boat.advance_on(&world, &water.motion, Vec3::ZERO, 1. / 60., [0.; 2]);
                next.rowing
                    .0
                    .advance_on(&loaded, &surface.motion, Vec3::ZERO, 1. / 60., [0.; 2]);
                assert_eq!(
                    next.rowing.0.world_record().unwrap(),
                    boat.world_record().unwrap()
                );
            }
            surface.motion.observe(&loaded);
        }
        std::fs::remove_file(path).unwrap();
    }
}
