//! An optional player task layered on top of an ordinary Population. The lab
//! and third-party hosts can drive Journey directly, without any game UI.
use super::*;
use frontier_creatures::Drive;
use frontier_creatures::{
    checkpoint::{take, Motion},
    route::{Journey, Progress},
};
use frontier_world::EditCursor;
use winit::keyboard::KeyCode;

// Values match the on-disk actor IDs. Walker IDs are strictly between them.
const BIRD: u64 = 0;
const FISH: u64 = u64::MAX;
fn owner(id: u64) -> Owner {
    match id {
        BIRD => Owner::Flyer,
        FISH => Owner::Koi,
        id => Owner::Walker(id),
    }
}
const KEYS: [KeyCode; 6] = [
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::PageUp,
    KeyCode::PageDown,
];

#[derive(Default)]
pub(super) struct Orders {
    selected: Option<u64>,
    manual: Option<f64>,
    held: u8,
    trip: Option<Journey>,
    terrain: Option<EditCursor>,
    miss: bool,
}

fn member(pack: &Population, id: u64) -> Option<&Animal> {
    pack.animals().find(|(k, _)| *k == id).map(|(_, a)| a)
}
enum EditImpact {
    Unchanged,
    Elsewhere,
    Replan,
}
fn edits(world: &World, cursor: Option<&EditCursor>, job: &Journey) -> EditImpact {
    // A solid snapshot misses flooding and drainage. If the journal no
    // longer covers this cursor, the old plan cannot be trusted.
    match cursor.and_then(|s| world.edit_candidates(s)) {
        Some(cells) if cells.is_empty() => EditImpact::Unchanged,
        Some(cells) if !cells.iter().any(|&c| job.may_depend_on(c)) => EditImpact::Elsewhere,
        _ => EditImpact::Replan,
    }
}
impl Orders {
    #[cfg(test)]
    pub(super) fn progress(&self) -> Option<Progress> {
        self.trip.as_ref().map(Journey::status)
    }
    pub(super) fn active(&self) -> bool {
        self.trip.is_some()
            || self.manual.is_some()
                && self
                    .selected
                    .is_some_and(|id| matches!(owner(id), Owner::Walker(_)))
    }
    fn release(&mut self, pack: &mut Population) {
        if let Some(id) = self.selected.take() {
            if self.trip.take().is_some() || self.manual.is_some() {
                let _ = pack.set_drive(id, None);
                let _ = pack.set_goal(id, None);
            }
        }
        self.terrain = None;
        self.miss = false;
        self.held = 0;
        self.manual = None;
    }
    // Control the motors. Never write poses, velocities, or support states.
    pub(super) fn drive(&mut self, who: Owner, speed: f64) -> Option<Drive> {
        if self.selected.map(owner) != Some(who) {
            return None;
        }
        let heading = self.manual.as_mut()?;
        let axis =
            |bit| f64::from((self.held >> bit) & 1u8) - f64::from((self.held >> (bit + 1)) & 1u8);
        let yaw = if who == Owner::Flyer { 2.5 } else { 1.55 };
        *heading += axis(2) * yaw * TICK;
        let gaze = DVec3::new(heading.cos(), 0., -heading.sin());
        let vertical = match who {
            Owner::Flyer => 1.85,
            Owner::Koi => 0.38,
            _ => 0.,
        };
        let forward = axis(0);
        Some(Drive {
            velocity: gaze * forward * speed * if forward < 0. { 0.55 } else { 1. }
                + DVec3::Y * vertical * axis(4),
            heading: *heading,
            gaze,
            enabled: true,
        })
    }
    pub(super) fn step(&mut self, pack: &mut Population, world: &World, ground: &impl Terrain) {
        let Some(id) = self.selected else {
            return;
        };
        if self.manual.is_some() {
            if let Some(a) = member(pack, id) {
                let r = a.rig();
                let speed = (0.45 * r.stride / r.swing_seconds).clamp(0.2, 1.2);
                let d = self.drive(Owner::Walker(id), speed);
                pack.set_drive(id, d).expect("selected active walker");
            }
            return;
        }
        let Some(job) = &mut self.trip else {
            return;
        };
        // When articulated damage owns the limbs, it also owns motor
        // control. Resume from the measured landing after recovery.
        let Some(animal) = member(pack, id) else {
            job.invalidate();
            self.terrain = None;
            return;
        };
        match edits(world, self.terrain.as_ref(), job) {
            EditImpact::Unchanged => {}
            EditImpact::Elsewhere => self.terrain = Some(world.edit_cursor()),
            EditImpact::Replan => {
                job.invalidate();
                self.terrain = Some(world.edit_cursor());
            }
        }
        let drive = job.tick(ground, animal, 4);
        pack.set_drive(id, Some(drive))
            .expect("selected active walker");
    }
    pub(super) fn write(&self, out: &mut Vec<u8>, world: Option<&World>) {
        self.selected.write_motion(out);
        if self.selected.is_some() {
            // A held key belongs to a live window, never to the save file.
            self.manual.write_motion(out);
        }
        self.trip.is_some().write_motion(out);
        if let Some(j) = &self.trip {
            // Mining may edit terrain after the last creature tick. Reload
            // starts with a fresh journal cursor, so save the same replan
            // the live session would perform on its next tick.
            if world
                .is_some_and(|w| matches!(edits(w, self.terrain.as_ref(), j), EditImpact::Replan))
            {
                Journey::crossing(j.goal()).write(out);
            } else {
                j.write(out);
            }
        }
    }
    pub(super) fn read(s: &Scene, world: &World, src: &mut &[u8]) -> crate::Result<Self> {
        let selected: Option<u64> = take(src)?;
        if selected
            .is_some_and(|id| s.burrow.is_some() || !s.actors.iter().any(|a| a.owner == owner(id)))
        {
            return Err("unmatched selected walker".into());
        }
        let manual = if selected.is_some() { take(src)? } else { None };
        let trip = if take(src)? {
            let id = selected.ok_or("missing route owner")?;
            if manual.is_some() || !matches!(owner(id), Owner::Walker(_)) {
                return Err("invalid route assignment".into());
            }
            let mut water = water::Aquatic::default();
            water.begin(world);
            let terrain = water.terrain(world, None);
            Some(Journey::read(&terrain, s.animal(id), src)?)
        } else {
            None
        };
        Ok(Self {
            selected,
            held: 0,
            manual,
            trip,
            terrain: selected.map(|_| world.edit_cursor()),
            miss: false,
        })
    }
}

impl Scene {
    fn order_key(&mut self, world: &World, camera: Camera, key: KeyCode) -> bool {
        if self.burrow.is_some() {
            return false;
        }
        let o = &mut self.orders;
        match key {
            KeyCode::F1 if o.selected.is_some() => {
                o.release(&mut self.pack);
                return true;
            }
            KeyCode::F2 => {
                let candidates = || {
                    self.pack
                        .animals()
                        .map(|(id, _)| id)
                        .chain(self.flyer.as_ref().map(|_| BIRD))
                        .chain(self.koi.as_ref().map(|_| FISH))
                        .filter(|&id| {
                            self.actors
                                .iter()
                                .any(|a| a.owner == owner(id) && !a.damage.active())
                        })
                };
                let next = o
                    .selected
                    .and_then(|id| {
                        let mut it = candidates();
                        it.find(|k| *k == id)?;
                        it.next()
                    })
                    .or_else(|| candidates().next());
                o.release(&mut self.pack);
                o.selected = next;
                return next.is_some();
            }
            KeyCode::F3 => {}
            _ => return false,
        }
        let Some(id) = o
            .selected
            .or_else(|| self.pack.animals().next().map(|(id, _)| id))
        else {
            return false;
        };
        if !matches!(owner(id), Owner::Walker(_)) {
            return false;
        }
        o.selected = Some(id);
        let Some(hit) = frontier_world::raycast_cells(
            camera.position.to_array(),
            camera.direction().as_dvec3().to_array(),
            32.,
            |c| {
                let m = world.blocking_material(c);
                m.is_blocking().then_some(m)
            },
        )
        .filter(|h| h.normal[1] == 1) else {
            o.miss = true;
            return true;
        };
        o.miss = false;
        o.manual = None;
        o.held = 0;
        o.trip = Some(Journey::crossing(
            center(hit.cell) + DVec3::Y * 0.5 * voxel_size(),
        ));
        o.terrain = Some(world.edit_cursor());
        if let Some(a) = self
            .actors
            .iter_mut()
            .find(|a| a.owner == Owner::Walker(id))
        {
            a.returning = false;
        }
        true
    }
}

impl Mining {
    pub(crate) fn release_creature_keys(&mut self) {
        if let Some(s) = &mut self.companion.scene {
            s.orders.held = 0;
        }
    }
    pub(crate) fn creature_motor_key(&mut self, key: KeyCode, down: bool) -> bool {
        let Some(bit) = KEYS.iter().position(|&k| k == key) else {
            return false;
        };
        let Some(s) = &mut self.companion.scene else {
            return false;
        };
        let Some(id) = s.orders.selected else {
            return false;
        };
        if !down {
            s.orders.held &= !(1 << bit);
            return true;
        }
        if bit >= 4 && matches!(owner(id), Owner::Walker(_)) {
            return false;
        }
        if s.orders.manual.is_none() {
            let Some(a) = s.actors.iter().find(|a| a.owner == owner(id)) else {
                return false;
            };
            if a.damage.active() {
                return false;
            }
            let yaw = match a.owner {
                Owner::Walker(n) => {
                    let fwd = s.animal(n).body().orientation * DVec3::X;
                    (-fwd.z).atan2(fwd.x)
                }
                Owner::Koi => s.koi.as_ref().unwrap().heading,
                Owner::Flyer => s.flyer.as_ref().unwrap().heading,
            };
            s.orders.manual = Some(yaw);
            s.orders.trip = None;
            s.orders.terrain = None;
            s.orders.miss = false;
        }
        s.orders.held |= 1 << bit;
        true
    }
    pub(crate) fn creature_order(&mut self, world: &World, camera: Camera, key: KeyCode) -> bool {
        self.companion
            .scene
            .as_mut()
            .is_some_and(|s| s.order_key(world, camera, key))
    }
    pub(in crate::mining) fn creature_overlay(
        &self,
        camera: Camera,
        aspect: f32,
    ) -> Option<Marker> {
        let s = self.companion.scene.as_ref()?;
        let o = &s.orders;
        let id = o.selected?;
        let a = s.actors.iter().find(|a| a.owner == owner(id))?;
        let eye = camera.matrix(camera.position, aspect);
        let project = |p: DVec3| {
            let q = eye * (p - camera.position).as_vec3().extend(1.);
            (q.w > 0.025 && q.x.abs() < q.w && q.y.abs() < q.w).then(|| [q.x / q.w, q.y / q.w])
        };
        let at = if let Some(p) = a.damage.position() {
            p
        } else {
            match a.owner {
                Owner::Walker(n) => s.animal(n).body().at,
                Owner::Koi => s.koi.as_ref()?.swimmer.body().at,
                Owner::Flyer => s.flyer.as_ref()?.bird.body().at,
            }
        };
        let status = if a.damage.active() {
            "Down"
        } else if o.manual.is_some() {
            "Direct control"
        } else if o.miss {
            "Aim at the ground"
        } else {
            match o.trip.as_ref().map(Journey::status) {
                None => "Roaming",
                Some(Progress::Planning) => "Finding a route",
                Some(Progress::Walking) => "Walking",
                Some(Progress::Arrived) => "Arrived",
                Some(Progress::Blocked) => "Blocked",
                Some(Progress::Exhausted) => "Route too long",
            }
        };
        let name = s.display_name(a);
        Some(Marker {
            label: format!(
                "{}{}   ·   {}",
                name.chars().take(16).collect::<String>(),
                if matches!(a.owner, Owner::Walker(_)) {
                    format!(" {id}")
                } else {
                    String::new()
                },
                status
            ),
            walker: matches!(a.owner, Owner::Walker(_)),
            actor: project(at),
            goal: o.trip.as_ref().and_then(|j| project(j.goal())),
        })
    }
}
pub(in crate::mining) struct Marker {
    label: String,
    walker: bool,
    actor: Option<[f32; 2]>,
    goal: Option<[f32; 2]>,
}
impl Marker {
    pub(in crate::mining) fn draw(&self, ctx: &egui::Context) {
        use egui::{vec2, Align2, Color32, FontId, Stroke};
        let paint = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("walker orders"),
        ));
        let rect = ctx.screen_rect();
        let tag = rect.left_top() + vec2(15., 15.);
        let yellow = Color32::from_rgb(255, 225, 110);
        let ink = Color32::from_black_alpha(185);
        paint.rect_filled(egui::Rect::from_min_size(tag, vec2(282., 66.)), 5., ink);
        paint.text(
            tag + vec2(10., 5.),
            Align2::LEFT_TOP,
            &self.label,
            FontId::proportional(15.),
            yellow,
        );
        paint.text(
            tag + vec2(10., 25.),
            Align2::LEFT_TOP,
            "F2  Next    ·    Arrows  Steer    ·    F1  Release",
            FontId::proportional(13.),
            Color32::WHITE,
        );
        paint.text(
            tag + vec2(10., 43.),
            Align2::LEFT_TOP,
            if self.walker {
                "F3  Walk to the ground under your aim"
            } else {
                "Page Up  Rise    ·    Page Down  Descend"
            },
            FontId::proportional(13.),
            Color32::from_rgb(212, 180, 255),
        );
        for (pin, color, r) in [
            (self.actor, yellow, 9.),
            (self.goal, Color32::from_rgb(212, 180, 255), 5.),
        ] {
            if let Some([x, y]) = pin {
                let p = rect.center() + vec2(x * rect.width(), -y * rect.height()) * 0.5;
                paint.circle_stroke(p, r, Stroke::new(3.4, ink));
                paint.circle_stroke(p, r, Stroke::new(1.7, color));
            }
        }
    }
}
