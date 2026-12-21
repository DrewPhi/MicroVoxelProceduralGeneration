//! 6.3 compatibility adapter and independent trial switch.
pub use frontier_physics::*;
use std::sync::OnceLock;

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::woodland_volume::render_option("FRONTIER_PHYSICS_64", false))
}

pub const WATER: f32 = frontier_world::mechanics::density(frontier_world::Material::Water) as f32;

pub fn steps(clock: &mut Clock, dt: f32, period: u64, legacy: &mut f32, cap: f32) -> u64 {
    if !dt.is_finite() || dt < 0. {
        return 0;
    }
    if enabled() {
        clock.advance(dt, period)
    } else {
        *legacy += dt.min(cap);
        let mut count = 0;
        while *legacy >= seconds(period) {
            *legacy -= seconds(period);
            count += 1;
        }
        count
    }
}

#[cfg(test)]
#[path = "physics_replay.rs"]
mod replay;
