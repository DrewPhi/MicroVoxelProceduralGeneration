//! One immutable pair of atmospheric snapshots per admitted scene slice.
use crate::{
    medium::Water,
    physics::air::{self, Projection, Sample},
    world_weather::Frame,
};
use glam::{DVec3, Quat, Vec3};
#[derive(Clone, Copy)]
pub(crate) struct Air<'a> {
    pub frame: Option<&'a Frame>,
    pub fraction: f32,
    pub fallback: Vec3,
}
impl Air<'_> {
    pub fn wind(self, p: DVec3) -> Vec3 {
        self.frame
            .map_or(self.fallback, |w| w.interpolate_wind(p, self.fraction))
    }
    pub fn ratio(self, p: DVec3) -> f32 {
        self.frame.map_or(1., |w| w.density_ratio(p, self.fraction))
    }
    pub fn drag(
        self,
        water: Option<Water<'_>>,
        center: DVec3,
        q: Quat,
        shape: Projection,
        velocity: &mut Vec3,
        spin: &mut Vec3,
        dt: f32,
    ) {
        let read = |p: DVec3| {
            if water.is_some_and(|w| w.wet(frontier_world::Cell::from_meters(p.to_array()))) {
                return None;
            }
            let (wind, ratio) = self.frame.map_or((self.fallback, 1.), |frame| {
                frame.wind_and_density(p, self.fraction)
            });
            Some(Sample {
                density: air::density(p.y) * ratio,
                wind: q.conjugate() * wind,
            })
        };
        // A single weather lookup for sub-quarter-metre chips. Wet
        // pressure points on large bodies are excluded individually.
        let compact = shape.size.max_element() <= 0.25;
        let ambient = if compact { read(center) } else { None };
        if compact && ambient.is_none() {
            return;
        }
        let mut v = q.conjugate() * *velocity;
        let mut w = q.conjugate() * *spin;
        let (old_v, old_w) = (v, w);
        shape.step(&mut v, &mut w, dt, |arm| {
            if compact {
                ambient
            } else {
                read(center + (q * arm).as_dvec3())
            }
        });
        *velocity += q * (v - old_v);
        *spin += q * (w - old_w);
    }
}
