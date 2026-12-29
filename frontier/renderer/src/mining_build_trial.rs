//! Fixed Earth review using the same key dispatcher, hit tests, HUD and
//! support jobs as grabbed play. Only the camera and input are scripted.
use super::*;
use crate::Viewer;
use solid::Mode;

pub(crate) struct BuildStudy {
    origin: Cell,
    film: bool,
    frame: Option<u64>,
    released: usize,
    falling: Option<(u64, f64)>,
    drop_m: f64,
    tilt_deg: f32,
}

// Positions in native cells from the centre of the first air cell.
// Half coordinates put the reticle on a face, clear of tied grid edges.
const FRONT: [f64; 3] = [-24., 29., -115.];
const SIDE: [f64; 3] = [-58., 29., 32.];
const BOTH: [f64; 3] = [-59., 40., 83.];
const WALL: [f64; 3] = [-24., 23., -8.];
const COURT: [f64; 3] = [6., 20., 8.];

fn aim(camera: &mut Camera, origin: Cell, eye: [f64; 3], target: [f64; 3]) {
    let point = |v| (center(origin) + DVec3::from_array(v) * voxel_size()).to_array();
    camera.set_explicit_pose(Some(point(eye)), Some(point(target)));
}

impl BuildStudy {
    pub(crate) fn new(world: &World, camera: &mut Camera, film: bool) -> crate::Result<Self> {
        let site = world
            .fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .ok_or("Missing graded site")?;
        let [x, z] = site.center_m();
        let origin = Cell::from_meters([x, site.height_m(), z]);
        camera.fov_y = 66.;
        aim(camera, origin, FRONT, [-56., -0.5, -8.]);
        Ok(Self {
            origin,
            film,
            frame: None,
            released: 0,
            falling: None,
            drop_m: 0.,
            tilt_deg: 0.,
        })
    }

    pub(crate) fn record(&self, frame: u64) -> bool {
        self.film
            || matches!(
                frame,
                26 | 54 | 91 | 122 | 158 | 189 | 220 | 254 | 289 | 310 | 332 | 359
            )
    }

    pub(crate) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "released_cells": self.released,
            "peak_drop_m": self.drop_m,
            "peak_tilt_deg": self.tilt_deg,
        })
    }

    // Audit both orientations including the air of the doorway. After
    // release the original alone must still belong to standing terrain.
    fn audit(&self, world: &World, standing_copy: bool) -> crate::Result<()> {
        for u in 0..64 {
            for y in 0..48 {
                let wall = y >= 36 || !(16..48).contains(&u);
                for depth in 0..4 {
                    let original = IVec3::new(u - 56, y, depth - 8);
                    let rotated = IVec3::new(46 - depth, y, u);
                    for (p, expected) in [(original, wall), (rotated, wall && standing_copy)] {
                        let c = offset(self.origin, p);
                        if world.is_constructed_solid(c) != expected
                            || (expected && world.material_without_fluid(c) != Material::Wood)
                        {
                            return Err(format!("Incorrect construction at {p:?}").into());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn step(&mut self, v: &mut Viewer) -> crate::Result<()> {
        use KeyCode::*;
        let frame = v.total_frames;
        if self.frame.replace(frame) == Some(frame) {
            return Ok(());
        }
        let previous = v.game.camera;
        let origin = self.origin;
        let point = |v: &mut Viewer, eye, target| aim(&mut v.game.camera, origin, eye, target);
        match frame {
            0 => {
                // As with a control tape, locked playback owns logical
                // capture and never requests an OS cursor grab.
                v.grabbed = true;
                v.start_box(Digit4, 48);
            }
            4 => point(v, FRONT, [7., -0.5, -5.]),
            35 => {
                v.confirm_box(Mode::Fill, 12_288)?;
                point(v, FRONT, WALL);
            }
            66 => {
                point(v, FRONT, [-40., 0., -8.5]);
                v.start_box(Digit8, 4);
            }
            70 => point(v, FRONT, [-9., 35., -8.5]),
            101 => {
                v.confirm_box(Mode::Cut, 4608)?;
                point(v, FRONT, WALL);
            }
            132 => {
                // End at the foot so the full outline clears the key strip.
                // The stamp pivots at the right pier under the first pick.
                point(v, FRONT, [7., 47., -8.5]);
                v.start_box(KeyC, 4);
            }
            136 => point(v, FRONT, [-56., 0., -8.5]),
            167 => {
                v.confirm_box(Mode::Copy, 7680)?;
                v.build_press(Period);
                point(v, SIDE, [46., -0.5, 63.]);
            }
            198 => {
                v.confirm_box(Mode::Stamp, 7680)?;
                point(v, BOTH, COURT);
            }
            229 => {
                self.audit(&v.game.world, true)?;
                point(v, SIDE, [42.5, 0., 48.]);
                v.start_box(Digit8, 4);
            }
            233 => point(v, SIDE, [42.5, 31., 63.]),
            264 => {
                v.confirm_box(Mode::Cut, 2048)?;
                point(v, SIDE, [42.5, 0., 0.]);
                v.start_box(Digit8, 4);
            }
            268 => point(v, SIDE, [42.5, 7., 15.]),
            299 => {
                v.confirm_box(Mode::Cut, 512)?;
                point(v, BOTH, COURT);
            }
            300 => {
                self.audit(&v.game.world, false)?;
                let mining = v.game.mining.as_ref().ok_or("Missing mining session")?;
                let [body] = mining.detached.as_slice() else {
                    return Err("Expected one released arch".into());
                };
                self.released = body.native_cells();
                self.falling = Some((body.id, body.world_pose().0.y));
            }
            _ => {}
        }
        // The compositor normally consumes the overlay left by the last
        // scene tick. A shot change invalidates that camera projection.
        if frame == 0 || v.game.camera != previous {
            v.update_build_preview();
            let active = v.can_mine();
            if let (Some(ui), Some(mining)) = (&mut v.settings_ui, &v.game.mining) {
                let aspect = v.width as f32 / v.height as f32;
                ui.set_mining_overlay(mining.overlay_near(
                    &v.game.world, v.game.camera, aspect, active, v.last_frame, &Default::default(),
                ));
            }
        }
        if let Some((id, start_y)) = self.falling {
            if let Some(body) = v
                .game
                .mining
                .iter()
                .flat_map(|m| &m.detached)
                .find(|b| b.id == id)
            {
                let (center, rotation) = body.world_pose();
                self.drop_m = self.drop_m.max(start_y - center.y);
                self.tilt_deg = self
                    .tilt_deg
                    .max((rotation * Vec3::Y).y.clamp(-1., 1.).acos().to_degrees());
            }
        }
        Ok(())
    }
}

impl Viewer {
    fn build_press(&mut self, code: KeyCode) {
        self.play_key(code, ElementState::Pressed, false);
        self.play_key(code, ElementState::Released, false);
    }

    fn start_box(&mut self, mode: KeyCode, depth: u32) {
        self.build_press(KeyCode::Digit0);
        self.build_press(mode);
        for _ in 1..depth {
            self.build_press(KeyCode::Equal);
        }
        self.build_press(KeyCode::KeyK);
    }

    fn confirm_box(&mut self, mode: Mode, count: usize) -> crate::Result<()> {
        let Some(Build::Solid(tool)) = self.game.mining.as_ref().map(|m| &m.build) else {
            return Err("Construction keys did not activate the tool".into());
        };
        if tool.mode != mode || tool.affected() != Some(count) {
            return Err(format!(
                "Frame {} expected {count} cells, got {:?} {:?}",
                self.total_frames,
                tool.affected(),
                tool.error
            )
            .into());
        }
        self.build_press(KeyCode::KeyK);
        if mode != Mode::Copy {
            self.build_press(KeyCode::Digit0);
        }
        Ok(())
    }
}
