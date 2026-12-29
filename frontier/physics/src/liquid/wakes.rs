//! Fixed-step surface flow on a square patch of native water columns.
//! The host surveys the bed and ceilings, applies impulses, owns persistent
//! arrays and publishes integer displacements. Solvers borrow one patch for
//! one step. They need no world, device, clock or save-format dependency.

use crate::ROUNDED_GRAVITY;
use glam::Vec2;

/// Duration of a wake tick, in seconds.
pub const STEP: f32 = crate::seconds(crate::VEHICLE);
/// Effective depth of a fully open face, in metres.
pub const ACTIVE_DEPTH_M: f32 = 0.42;

#[derive(Clone, Copy, Default)]
pub struct Column {
    /// Resting surface, in native cells relative to the patch datum.
    pub head: i32,
    /// Wet cells below the surface. Keep at least one in a wet column.
    pub depth: u8,
    /// Maximum permitted rise in cells, including any ceiling constraint.
    pub room: u8,
}

#[derive(Clone, Copy, Default)]
pub struct Edge {
    /// Normal velocity in m/s towards the positive axis.
    pub speed: f32,
    /// Fractional transport in cells, carried between ticks.
    pub credit: f32,
    /// Open section in metres. Zero closes the face. Fixed by the host.
    pub section: f32,
}

/// All slices have SIDE² elements in x + z * SIDE order. Face pairs point
/// towards +x and +z, with closed outer faces. Distances are metres unless
/// marked as cells. No field owns storage or outlives the host's tick.
pub struct Frame<'a, const SIDE: usize> {
    pub pitch_m: f32,
    pub age_fraction: f32,
    pub max_lift: u8,
    pub current: [f32; 2],
    pub target_wind: Vec2,
    /// The host has initialized basin rounding for a wind-driven surface.
    pub weather_driven: bool,
    /// All interior faces span ACTIVE_DEPTH_M and the current is zero.
    pub uniform_sea: bool,
    pub columns: &'a [Column],
    /// Signed displacement from rest in cells, constrained by depth and room.
    pub occupied: &'a mut [i8],
    /// Continuous displacement from rest.
    pub height: &'a mut [f32],
    /// Scratch space shared with the host's basin rounding pass.
    pub step_height: &'a mut [f32],
    pub edges: &'a mut [[Edge; 2]],
    pub wind: &'a mut Vec2,
    pub phase: &'a mut Vec2,
    /// Wind pressure expressed as equivalent water head.
    pub pressure: &'a mut [f32],
}

/// How the host should account for this step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    /// Solver updated occupancy directly. Count whole cells moved in this
    /// tick and conserve volume within each connected basin.
    Transfers(u64),
    /// Solver integrated continuous heights independently of occupancy. The
    /// host rounds heights per basin after the last tick in a batch.
    Crests,
}

/// One static call per patch per tick. Implementations must leave topology
/// intact and store all persistent state in the borrowed fields for replay.
pub trait Solver<const SIDE: usize> {
    fn step(frame: Frame<'_, SIDE>) -> Publication;
}

/// Depth-limited pressure and advection with whole-cell face transfers for
/// impulses and continuous height integration for wind-driven waves.
pub struct ShallowWater;

impl ShallowWater {
    // A pair of travelling pressure disturbances drives the existing
    // depth-limited edge solver. With no open faces there is no movement.
    // Evaluate sin(k.x x + k.z z - wt) with two short separable tables.
    fn wind_pressure<const SIDE: usize>(f: &mut Frame<'_, SIDE>) {
        if *f.wind == Vec2::ZERO && f.target_wind == Vec2::ZERO {
            return;
        }
        *f.wind += (f.target_wind - *f.wind) * (STEP / 1.25);
        f.pressure.fill(0.);
        let speed2 = f.wind.length_squared();
        if speed2 < 0.01 {
            if f.target_wind == Vec2::ZERO {
                *f.wind = Vec2::ZERO;
            }
            return;
        }
        // Air dynamic pressure / (water density * gravity). Limit the
        // forcing in extreme gusts for this eight metre surface domain.
        // Approximate wind fetch outside the small patch. Saturate
        // pressure as waves steepen instead of growing without bound.
        let fetch_gain = 1. + 3.5 / (1. + speed2 / 80.);
        let head = (fetch_gain * 0.5 * 1.225 * speed2 / (1000. * ROUNDED_GRAVITY)).min(0.057);
        let d = f.wind.normalize();
        let side = Vec2::new(-d.y, d.x);
        for (band, dir, wavelength, gain) in
            [(0, d, 3.6, 1.0), (1, d * 0.8 + side * 0.6, 1.65, 0.4)]
        {
            let k = std::f32::consts::TAU / wavelength;
            let pitch = dir * (k * f.pitch_m);
            // Gravity-wave dispersion for the solver's effective depth.
            let omega = (ROUNDED_GRAVITY * k * (ACTIVE_DEPTH_M * k).tanh()).sqrt();
            f.phase[band] = (f.phase[band] + STEP * omega) % std::f32::consts::TAU;
            let axis: [(f32, f32); SIDE] =
                std::array::from_fn(|x| (pitch.x * (x as f32 - SIDE as f32 * 0.5)).sin_cos());
            for (z, row) in f.pressure.chunks_exact_mut(SIDE).enumerate() {
                let (a, b) = (pitch.y * (z as f32 - SIDE as f32 * 0.5) - f.phase[band]).sin_cos();
                for (p, &(s, c)) in row.iter_mut().zip(&axis) {
                    *p += head * gain * (s * b + c * a);
                }
            }
        }
    }

    // Flat deep water has identical sections, no banks and no current.
    // Each face reads only its own cell and the next cell in x or z.
    // After updating those faces, the old height is dead. Store the new
    // height immediately and carry just one row of incoming velocities.
    fn sea_step<const SIDE: usize>(f: &mut Frame<'_, SIDE>, friction: f32, dt_dx: f32) {
        let accel = ROUNDED_GRAVITY * dt_dx;
        let decay: [f32; 15] = std::array::from_fn(|distance| {
            let sponge = (1. - distance as f32 / 14.).max(0.);
            friction - 0.28 * sponge * sponge
        });
        let mut back = [0.; SIDE];
        for (z, faces) in f.edges.chunks_exact_mut(SIDE).enumerate() {
            let row = z * SIDE;
            let (current, next) = f.height[row..].split_at_mut(SIDE);
            let border = z.min(SIDE - 1 - z).min(14);
            let mut left = 0.;
            for (x, e) in faces.iter_mut().enumerate() {
                let damping = decay[border.min(x.min(SIDE - 1 - x))];
                let h = current[x];
                let right = if x + 1 < SIDE {
                    ((e[0].speed - accel * (current[x + 1] - h)) * damping).clamp(-3., 3.)
                } else {
                    0.
                };
                let forward = if next.is_empty() {
                    0.
                } else {
                    ((e[1].speed - accel * (next[x] - h)) * damping).clamp(-3., 3.)
                };
                e[0].speed = right;
                e[1].speed = forward;
                let change = (left - right + back[x] - forward) * (ACTIVE_DEPTH_M * dt_dx);
                current[x] = (h + change) * 0.996;
                back[x] = forward;
                left = right;
            }
        }
    }
}

impl<const SIDE: usize> Solver<SIDE> for ShallowWater {
    fn step(mut f: Frame<'_, SIDE>) -> Publication {
        Self::wind_pressure(&mut f);
        let waves = f.weather_driven || *f.wind != Vec2::ZERO;
        let feedback = if waves { 0. } else { 0.13 };
        let edge = f.pitch_m;
        let dt_dx = STEP / edge;
        let time = f.age_fraction;
        let friction = 0.996 - 0.032 * time * time;
        if waves && f.uniform_sea && *f.wind == Vec2::ZERO && f.target_wind == Vec2::ZERO {
            Self::sea_step(&mut f, friction, dt_dx);
            return Publication::Crests;
        }
        let mut through = 0;
        f.step_height.fill(0.);
        for (i, row) in f.edges.iter_mut().enumerate() {
            for (axis, e) in row.iter_mut().enumerate() {
                if e.section == 0. {
                    continue;
                }
                let j = if axis == 0 { i + 1 } else { i + SIDE };
                let lhs = f.height[i] + f.pressure[i] + feedback * edge * f32::from(f.occupied[i]);
                let rhs = f.height[j] + f.pressure[j] + feedback * edge * f32::from(f.occupied[j]);
                e.speed =
                    ((e.speed - (rhs - lhs) * ROUNDED_GRAVITY * dt_dx) * friction).clamp(-3.0, 3.0);
                let current = f.current[axis];
                let advection = current
                    * if current >= 0. {
                        f.height[i]
                    } else {
                        f.height[j]
                    };
                let transfer = (e.speed * e.section + advection) * dt_dx;
                f.step_height[i] -= transfer;
                f.step_height[j] += transfer;
                if waves {
                    continue;
                }
                e.credit = (e.credit + transfer / edge).clamp(-2.0, 2.0);
                let s: i8 = if e.credit >= 1. {
                    1
                } else if e.credit <= -1. {
                    -1
                } else {
                    continue;
                };
                let (out, into) = if s > 0 { (i, j) } else { (j, i) };
                let donor = f.columns[out].depth.saturating_sub(1).min(f.max_lift) as i8;
                if f.occupied[out] <= -donor || f.occupied[into] >= f.columns[into].room as i8 {
                    e.credit = 0.98 * f32::from(s);
                    continue;
                }
                f.occupied[out] -= 1;
                f.occupied[into] += 1;
                e.credit -= f32::from(s);
                through += 1;
            }
        }
        for (height, change) in f.height.iter_mut().zip(f.step_height.iter()) {
            *height = (*height + change) * 0.996;
        }
        if waves {
            Publication::Crests
        } else {
            Publication::Transfers(through)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_face_integrates_flux_and_respects_native_limits() {
        // A single open face in a 2x2 grid. Pressure drives transport
        // continuously even when a bed or a ceiling blocks a whole cell.
        let pitch_m = 0.0625;
        let dt_dx = STEP / pitch_m;
        let speed = 0.2 * 9.81 * dt_dx * 0.996;
        let transfer = speed * 0.42 * dt_dx;
        for (depth, room, expected) in [(3, 1, 1i8), (1, 1, 0), (3, 0, 0)] {
            let mut columns = [Column::default(); 4];
            columns[0].depth = depth;
            columns[1].depth = 3;
            columns[1].room = room;
            let mut edges = [[Edge::default(); 2]; 4];
            edges[0][0].section = 0.42;
            edges[0][0].credit = 0.98;
            let mut occupied = [0; 4];
            let mut height = [0.2, 0., 0., 0.];
            let result = ShallowWater::step(Frame::<2> {
                pitch_m,
                age_fraction: 0.,
                max_lift: 8,
                current: [0.; 2],
                target_wind: Vec2::ZERO,
                weather_driven: false,
                uniform_sea: false,
                columns: &columns,
                occupied: &mut occupied,
                height: &mut height,
                step_height: &mut [f32::NAN; 4],
                edges: &mut edges,
                wind: &mut Vec2::default(),
                phase: &mut Vec2::default(),
                pressure: &mut [0.; 4],
            });
            assert_eq!(result, Publication::Transfers(expected as u64));
            assert_eq!(occupied, [-expected, expected, 0, 0]);
            assert_eq!(height, [(0.2 - transfer) * 0.996, transfer * 0.996, 0., 0.]);
            assert_eq!(edges[0][0].speed, speed);
            let credit = if expected == 1 {
                0.98 + transfer / pitch_m - 1.
            } else {
                0.98
            };
            assert_eq!(edges[0][0].credit, credit);
        }
    }
}
