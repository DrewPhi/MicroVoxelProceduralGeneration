//! The preview runs one real game actor. Its only terrain is a level floor
//! with an optional water column. Drawing uses an orthographic camera and
//! the solved rig's local voxel cubes, including depth at each pixel.
use super::{Controller, Import, MINT};
use crate::Result;
use egui::{Color32, TextureHandle, TextureOptions};
use frontier_creatures::{blueprint::Blueprint, Creature, Drive, Flow, Pose, Terrain, TICK};
use frontier_world::{Cell, Material, VoxelGrid, VOXEL_SIZE};
use glam::{DVec3 as V, Mat3, Vec3};
use std::time::Instant;

struct Tank(bool);
impl Terrain for Tank {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, cell: Cell) -> Material {
        if cell.y < 0 {
            Material::Sand
        } else if self.0 && cell.y < 32 {
            Material::Water
        } else {
            Material::Air
        }
    }
}

pub(super) struct Preview {
    actor: Creature,
    kind: Controller,
    pub key: u32,
    poses: Vec<Pose>,
    yaw: f32,
    size: f32,
    time: Instant,
    debt: f64,
    pub paused: bool,
    texture: Option<TextureHandle>,
}

impl Preview {
    pub fn new(model: &Import, key: u32) -> Result<Self> {
        let b = Blueprint::parse(&model.source)?;
        let rig = b.build(key, VOXEL_SIZE)?;
        let kind = b.controller();
        let height = match kind {
            Controller::Walk => rig.clearance,
            Controller::Fly => 1.8,
            Controller::Swim => 1.,
        };
        let actor = Creature::new(kind, rig, V::Y * height)?;
        let mut poses = vec![];
        actor.poses_into(&mut poses);
        let mut size = Vec3::ZERO;
        for (part, pose) in actor.rig().parts().zip(&poses) {
            for b in &part.cells {
                size = size.max((pose.point(b.center) - actor.body().at).as_vec3().abs());
            }
        }
        // Reserve room for the animal to turn, flap, or change stance.
        let size =
            (size.y + size.x.max(size.z) * 0.4).max(size.x.max(size.z) * 0.48) + VOXEL_SIZE as f32;
        Ok(Self {
            actor,
            kind,
            key,
            poses,
            yaw: 0.53,
            size,
            time: Instant::now(),
            debt: 0.,
            paused: false,
            texture: None,
        })
    }
    fn step(&mut self, dt: f64) {
        if self.paused {
            return;
        }
        self.debt += dt.clamp(0., 0.1);
        let speed = match self.kind {
            Controller::Walk => 0.4,
            Controller::Fly => 4.,
            Controller::Swim => 0.62,
        };
        let drive = Drive {
            velocity: V::X * speed,
            ..Drive::default()
        };
        let tank = Tank(self.kind == Controller::Swim);
        while self.debt >= TICK {
            self.actor.step(&tank, drive, Flow::default());
            self.debt -= TICK;
        }
        self.actor.poses_into(&mut self.poses);
    }
    pub fn nudge(&mut self) {
        let mass = self
            .actor
            .rig()
            .parts()
            .map(|part| part.mass(VOXEL_SIZE))
            .sum::<f64>();
        self.actor
            .push(self.actor.body().at, V::new(0., 0.4, 0.7) * mass);
        self.paused = false;
    }
    pub fn show(&mut self, ui: &mut egui::Ui, rect: egui::Rect, active: bool) {
        let response = ui.interact(rect, ui.id().with("inspect creature"), egui::Sense::drag());
        if response.dragged() {
            self.yaw += response.drag_delta().x * 0.01;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.time).as_secs_f64();
        if !active || !ui.is_rect_visible(rect) || (self.paused && !response.dragged()) {
            self.time = now;
        } else if dt >= 1. / 48. || response.dragged() || self.texture.is_none() {
            // Egui can redraw on every keystroke or mouse event.
            self.step(dt);
            self.time = now;
            let image = self.image();
            if let Some(t) = &mut self.texture {
                t.set(image, TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "creature preview",
                    image,
                    TextureOptions::LINEAR,
                ));
            }
        }
        let p = ui.painter();
        if let Some(t) = &self.texture {
            let width = rect.width().min(rect.height() * W as f32 / H as f32);
            let size = egui::vec2(width, width * H as f32 / W as f32);
            p.with_clip_rect(rect.intersect(ui.clip_rect())).image(
                t.id(),
                egui::Rect::from_center_size(rect.center(), size),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        let label = if !active || self.paused {
            "PAUSED"
        } else {
            "LIVE"
        };
        p.text(
            rect.left_top() + egui::vec2(16., 14.),
            egui::Align2::LEFT_TOP,
            format!("{label}   /   {:?}", self.kind),
            egui::FontId::monospace(12.),
            MINT,
        );
        p.text(
            rect.right_bottom() - egui::vec2(16., 12.),
            egui::Align2::RIGHT_BOTTOM,
            "Drag to orbit",
            egui::FontId::proportional(12.),
            Color32::LIGHT_GRAY,
        );
    }

    fn image(&self) -> egui::ColorImage {
        let mut pixels = vec![0u8; W * H * 3];
        let mut depth = vec![f32::NEG_INFINITY; W * H];
        let focus = self.actor.body().at;
        let view = Mat3::from_rotation_x(0.32) * Mat3::from_rotation_y(-self.yaw);
        let scale = 0.45 * H as f32 / self.size;
        let center = Vec3::new(W as f32 * 0.5, H as f32 * 0.5, 0.);
        // A floor grid travels underneath the body, making slip visible.
        let wet = self.kind == Controller::Swim;
        let floor = -(focus.y as f32) * scale;
        let world = view.transpose();
        for y in 0..H {
            for x in 0..W {
                let q = world * Vec3::new(x as f32 - center.x, center.y - y as f32, 0.);
                let distance = (floor - q.y) / world.z_axis.y;
                let grid = (q + distance * world.z_axis) / scale + focus.as_vec3();
                let line = |v: f32| v.rem_euclid(0.25) * scale < 0.95;
                let tone = (25. - distance.abs() * 0.09).max(0.) as u8;
                let light = if line(grid.x) || line(grid.z) {
                    tone
                } else {
                    tone / 2
                };
                let i = (y * W + x) * 3;
                pixels[i..i + 3].copy_from_slice(&[
                    15 + light,
                    32 + light,
                    if wet { 58 + light } else { 33 + light },
                ]);
            }
        }
        let h = VOXEL_SIZE as f32 * scale * 0.5;
        for (part, pose) in self.actor.rig().parts().zip(&self.poses) {
            let local = (view * Mat3::from_quat(pose.orientation.as_quat())).transpose();
            // A parallel camera ray at an exact right angle should not
            // introduce infinities into the slab test.
            let d = local.z_axis;
            let inv = d.signum() / d.abs().max(Vec3::splat(1e-8));
            let spread = inv.abs() * h;
            let shade = (local * Vec3::new(0.28, 0.58, 0.23)) * inv.signum();
            let r = 1.74 * h;
            for cell in &part.cells {
                let mut c = view * (pose.point(cell.center) - focus).as_vec3() * scale;
                c.y = -c.y;
                c += center;
                let rgb = cell.rgb;
                for y in ((c.y - r) as usize)..((c.y + r).ceil() as usize).min(H) {
                    let row = local.y_axis * (c.y - y as f32 - 0.5);
                    for x in ((c.x - r) as usize)..((c.x + r).ceil() as usize).min(W) {
                        let i = y * W + x;
                        if depth[i] > c.z + r {
                            continue;
                        }
                        let base = -(row + local.x_axis * (x as f32 + 0.5 - c.x)) * inv;
                        let near = base + spread;
                        let hit = near.min_element();
                        if hit < (base - spread).max_element() || c.z + hit <= depth[i] {
                            continue;
                        }
                        depth[i] = c.z + hit;
                        let lit = 0.58
                            + if hit == near.x {
                                shade.x
                            } else if hit == near.y {
                                shade.y
                            } else {
                                shade.z
                            };
                        for (j, shift) in [16, 8, 0].into_iter().enumerate() {
                            pixels[3 * i + j] = (((rgb >> shift) & 255) as f32 * lit) as u8;
                        }
                    }
                }
            }
        }
        egui::ColorImage::from_rgb([W, H], &pixels)
    }
}
const W: usize = 648;
const H: usize = 152;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_launcher_options_live_creature_preview() {
        for prompt in [
            "gold beetle 8 legs grass grazer herd of 4 nest breed",
            "green newt land group 3",
            "red adder hunter sand pack of 3",
            "blue kingfisher flock of 5",
            "teal trout school of 6",
        ] {
            let model = super::super::prompt::apply(prompt, None).unwrap();
            let mut preview = Preview::new(&model, model.key).unwrap();
            let start = preview.actor.body().at;
            preview.paused = true;
            preview.step(0.08);
            assert_eq!(preview.actor.body().at, start);
            preview.nudge();
            preview.step(0.1);
            assert!(preview.actor.body().at.is_finite());
            assert_ne!(preview.actor.body().at, start, "{prompt}");
            assert_eq!(preview.actor.rig().parts().count(), preview.poses.len());
            let image = preview.image();
            assert!(
                image
                    .pixels
                    .iter()
                    .any(|p| p.r().max(p.g()).max(p.b()) > 90),
                "{prompt}"
            );
        }
    }
}
