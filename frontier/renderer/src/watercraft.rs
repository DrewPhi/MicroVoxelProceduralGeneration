//! Shared controls and native voxel rendering for the two open-ocean trials.
use super::*;
#[path = "jetski.rs"]
mod jetski;

pub(crate) enum Trial {
    Sail(Box<Voyage>),
    Jet(Box<jetski::Jet>),
}
pub(crate) enum Overlay {
    Sail(Instruments),
    Jet(jetski::Dash),
}
impl Overlay {
    pub fn hidden(&self) -> bool {
        match self {
            Self::Sail(s) => s.hidden,
            Self::Jet(j) => j.hidden,
        }
    }
    pub fn draw(&self, ctx: &egui::Context) {
        match self {
            Self::Sail(s) => s.draw(ctx),
            Self::Jet(j) => j.draw(ctx),
        }
    }
}
impl Trial {
    pub fn new(world: &World, jet: bool, camera: &mut Camera, launch: Option<DVec3>) -> Self {
        if jet {
            let mut j = jetski::Jet::new();
            if let Some(point) = launch {
                j.launch_at_sea(point);
            }
            j.camera(camera);
            Self::Jet(Box::new(j))
        } else {
            let v = Voyage::new(world, launch);
            v.camera(camera, 0.);
            Self::Sail(Box::new(v))
        }
    }
    pub fn key(&mut self, k: KeyCode, down: bool, repeat: bool) {
        match self {
            Self::Sail(v) => v.key(k, down, repeat),
            Self::Jet(j) => j.key(k, down, repeat),
        }
    }
    pub fn release(&mut self) {
        match self {
            Self::Sail(v) => v.release(),
            Self::Jet(j) => j.release(),
        }
    }
    pub fn look(&mut self, d: (f64, f64)) {
        match self {
            Self::Sail(v) => v.look(d),
            Self::Jet(j) => j.look(d),
        }
    }
    pub fn zoom(&mut self, amt: f32) {
        match self {
            Self::Sail(v) => v.zoom(amt),
            Self::Jet(j) => j.zoom(amt),
        }
    }
    pub fn status(&self) -> String {
        match self {
            Self::Sail(v) => v.status(),
            Self::Jet(j) => j.status(),
        }
    }
    pub fn report(&self) -> (&'static str, String) {
        match self {
            Self::Sail(v) => ("constitution", v.report()),
            Self::Jet(j) => ("jetski", j.report()),
        }
    }
    pub fn instruments(&self) -> Overlay {
        match self {
            Self::Sail(v) => Overlay::Sail(v.instruments()),
            Self::Jet(j) => Overlay::Jet(j.dash()),
        }
    }
    pub fn advance(
        &mut self,
        world: &World,
        water: &mut crate::voxel_waves::Surface,
        camera: &mut Camera,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec3,
    ) {
        match self {
            Self::Sail(v) => v.advance(world, water, camera, dt, wind),
            Self::Jet(j) => j.advance(world, water, camera, dt, wind),
        }
    }
    pub(super) fn pose(&self) -> (DVec3, Quat) {
        match self {
            Self::Sail(v) => (v.ship.pos, v.ship.rotation),
            Self::Jet(j) => j.pose(),
        }
    }
    pub(super) fn fixed(&self, m: &mut Model) {
        match self {
            Self::Sail(_) => {
                hull::build(m);
                rig::build(m)
            }
            Self::Jet(_) => jetski::hull(m),
        }
    }
    pub(super) fn moving(&self, m: &mut Model) {
        match self {
            Self::Sail(v) => {
                let s = &v.ship;
                m.moving(&s.rig, s.rudder, s.anchor, s.ports)
            }
            Self::Jet(j) => j.rider(m),
        }
    }
}
