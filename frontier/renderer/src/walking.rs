//! Small axis-swept canonical-cell walking controller, independent of display LOD.
use frontier_world::{voxel_size, Cell, Material, World};
use std::collections::HashMap;
use crate::{falling_body::BodyCollider, rowboat::Boat};
use glam::DVec3;

type Hull<'a> = (&'a mut Boat, BodyCollider<'a>);

#[path = "walking_impact.rs"]
pub(crate) mod impact;
#[path = "walking_save.rs"]
pub(crate) mod save;

pub(crate) const PLAYER_KG: f64 = 85.;
pub const EYE_HEIGHT: f64 = 1.6875;
const BODY_HEIGHT: f64 = 1.75;
const HALF_WIDTH: f64 = 0.225;
const EPS: f64 = 1e-8;
use crate::physics::CHARACTER_GRAVITY as GRAVITY;
const JUMP_SPEED: f64 = 5.5;
const STEP_HEIGHT_M: f64 = 0.1875;
// Keep the feet fixed while bending the knees. The camera and swept
// head move together. Ctrl is still the dive stroke in swimming depth.
const CROUCH_DEPTH: f64 = 0.625;
const CROUCH_SPEED: f64 = 2.;

pub(crate) fn stride(velocity: [f64; 2], crouch: f64) -> [f64; 2] {
    if crouch > 0. {
        let speed = velocity[0].hypot(velocity[1]);
        if speed > 2. {
            return velocity.map(|v| v * (2. / speed));
        }
    }
    velocity
}

#[derive(Default)]
pub struct WalkingCamera {
    vertical_velocity: f64,
    inherited: [f64; 2],
    velocity: [f64; 3],
    grounded: bool,
    jump_was_held: bool,
    last_eye: Option<[f64; 3]>,
    // Transient physical start of this tick. Do not persist a stale sweep.
    impact_start: Option<[f64; 3]>,
    samples: HashMap<Cell, bool>,
    presented_eye: Option<[f64; 3]>,
    dive_held: bool,
    crouch: f64,
    water_height: Option<f64>,
    wet_fraction: f64,
    current: [f64; 2],
}
impl WalkingCamera {
    pub fn reset(&mut self) {
        self.inherited = [0.; 2];
        self.velocity = [0.; 3];
        self.vertical_velocity = 0.;
        self.grounded = false;
        self.jump_was_held = false;
        self.last_eye = None;
        self.impact_start = None;
        self.samples.clear();
        self.presented_eye = None;
        self.dive_held = false;
        self.crouch = 0.;
        self.water_height = None;
        self.wet_fraction = 0.;
        self.current = [0.; 2];
    }

    pub(crate) fn leave_seat(&mut self, eye: [f64; 3], velocity: [f64; 3]) {
        self.reset();
        self.last_eye = Some(eye);
        self.presented_eye = Some(eye);
        self.velocity = velocity;
        self.inherited = [velocity[0], velocity[2]];
        self.vertical_velocity = velocity[1];
    }

    pub(crate) fn velocity(&self) -> [f64; 3] {
        self.velocity
    }

    // The moving vessel must hit the same set of whole cells tested by
    // the walking sweep, including the current crouch and physical feet.
    pub(crate) fn occupied_bounds(&self) -> Option<(DVec3, DVec3)> {
        let (low, mut high) = bounds(self.physical_eye()?);
        high[1] -= self.crouch;
        let (lo, hi) = indices(low, high);
        let edge = voxel_size();
        Some((DVec3::from_array(lo.map(|v| v as f64 * edge)),
              DVec3::from_array(hi.map(|v| (v + 1) as f64 * edge))))
    }

    pub(crate) fn hull_reaction(&mut self, dv: DVec3) {
        self.inherited[0] += dv.x;
        self.inherited[1] += dv.z;
        self.vertical_velocity += dv.y;
        self.velocity = (DVec3::from_array(self.velocity) + dv).to_array();
        if dv.y != 0. { self.grounded = false; }
    }

    pub fn water_input(&mut self, height: Option<f64>, dive: bool, current: [f64; 2]) {
        self.current = current;
        self.water_height = height;
        self.dive_held = dive;
    }

    pub fn wet_fraction(&self) -> f64 {
        self.wet_fraction
    }
    /// Render-only upward step easing. Collision and gravity continue from
    /// last_eye, never from the eased presentation. External camera changes
    /// (teleports/flight/routes) invalidate the presentation history.
    pub fn advance_presented(
        &mut self,
        world: &World,
        eye: [f64; 3],
        velocity: [f64; 2],
        jump: bool,
        dt: f64,
        smooth: bool,
    ) -> [f64; 3] {
        self.advance_presented_sampled(eye, velocity, jump, dt, smooth, |c| {
            world.blocking_material(c)
        })
    }
    pub(crate) fn advance_presented_sampled(
        &mut self,
        eye: [f64; 3],
        velocity: [f64; 2],
        jump: bool,
        dt: f64,
        smooth: bool,
        material: impl FnMut(Cell) -> Material,
    ) -> [f64; 3] {
        self.advance_with_hull(eye, velocity, jump, dt, smooth, None, material)
    }

    pub(crate) fn advance_with_hull(
        &mut self,
        eye: [f64; 3],
        velocity: [f64; 2],
        jump: bool,
        dt: f64,
        smooth: bool,
        hull: Option<Hull<'_>>,
        material: impl FnMut(Cell) -> Material,
    ) -> [f64; 3] {
        let continuous = self.presented_eye == Some(eye);
        let physical = if continuous {
            self.last_eye.unwrap_or(eye)
        } else {
            eye
        };
        let previous = self.presented_eye.filter(|_| continuous);
        let actual = self.advance_contacts(physical, velocity, jump, dt, hull, material);
        let shown = ease_step(
            previous,
            actual,
            dt,
            smooth && self.grounded && !jump && self.wet_fraction < 0.4,
        );
        self.presented_eye = Some(shown);
        shown
    }
    /// Standing-height reference over the physical feet. Water displacement,
    /// edits and chip contacts use this point even while the camera ducks.
    pub fn physical_eye(&self) -> Option<[f64; 3]> {
        self.last_eye.map(|mut eye| {
            eye[1] += self.crouch;
            eye
        })
    }

    /// Project the body center onto the contacting plane. Avoid applying
    /// full dry weight while swimming or a walking animation is airborne.
    pub(crate) fn standing_cell(&self) -> Option<Cell> {
        if !self.grounded || self.wet_fraction >= 0.4 {
            return None;
        }
        let [x, y, z] = self.physical_eye()?;
        let feet = y - EYE_HEIGHT;
        let edge = voxel_size();
        let c = Cell::from_meters([x, feet - edge * 0.5, z]);
        ((feet - (c.y as f64 + 1.) * edge).abs() <= 0.002).then_some(c)
    }

    pub(crate) fn crouch_offset(&self) -> f64 {
        self.crouch
    }
    pub fn advance(
        &mut self,
        world: &World,
        eye: [f64; 3],
        horizontal_velocity: [f64; 2],
        jump_held: bool,
        dt: f64,
    ) -> [f64; 3] {
        self.advance_sampled(eye, horizontal_velocity, jump_held, dt, |c| {
            world.blocking_material(c)
        })
    }
    fn advance_sampled(
        &mut self,
        eye: [f64; 3],
        horizontal: [f64; 2],
        jump_held: bool,
        dt: f64,
        material: impl FnMut(Cell) -> Material,
    ) -> [f64; 3] {
        self.advance_contacts(eye, horizontal, jump_held, dt, None, material)
    }

    fn advance_contacts(
        &mut self,
        mut eye: [f64; 3],
        horizontal: [f64; 2],
        jump_held: bool,
        dt: f64,
        hull: Option<Hull<'_>>,
        mut material: impl FnMut(Cell) -> Material,
    ) -> [f64; 3] {
        if !eye
            .into_iter()
            .chain(horizontal)
            .chain([dt])
            .all(f64::is_finite)
            || dt <= 0.
        {
            return eye;
        }
        // Shared by sweeps/substeps; querying a canonical cell twice never
        // repeats procedural terrain or tree work within this simulation tick.
        self.samples.clear();
        let samples = &mut self.samples;
        let (mut boat, collider) = match hull {
            Some((b, hull)) => (Some(b), Some(hull)),
            None => (None, None),
        };
        let factor = boat.as_ref().map_or(1., |b| b.walk_speed_factor());
        let horizontal = horizontal.map(|v| v * factor);
        let mut solid = |c| {
            *samples.entry(c).or_insert_with(|| {
                collider.as_ref().and_then(|h| h.material(c))
                    .unwrap_or_else(|| material(c)).is_blocking()
            })
        };
        // Probe and stair-clearance sweeps are speculative. Exchange
        // momentum only on the face that actually stopped movement.
        let mut contact = |cell: Option<Cell>, axis: usize, speed: f64, tangent: DVec3| {
            let cell = cell?;
            collider.as_ref()?.material(cell).filter(|m| m.is_blocking())?;
            boat.as_deref_mut()?.swimmer_contact(cell, axis, speed, tangent)
        };
        let relocated = self
            .last_eye
            .is_none_or(|last| last.into_iter().zip(eye).any(|(a, b)| (a - b).abs() > 2.));
        if relocated {
            self.inherited = [0.; 2];
            self.crouch = 0.;
            self.vertical_velocity = 0.;
            self.grounded = false;
            if overlaps(eye, &mut solid) {
                // Startup/teleport only. Ordinary frames use leading faces.
                let start = eye;
                for step in 1..=32 {
                    eye[1] = start[1] + step as f64 * voxel_size();
                    if !overlaps(eye, &mut solid) {
                        break;
                    }
                }
                if overlaps(eye, &mut solid) {
                    eye = start;
                }
            }
        }
        // Convert from the physical camera to the fixed-height reference
        // used for foot sweeps. Only the top of the AABB changes.
        eye[1] += self.crouch;
        let start = eye;
        self.impact_start = Some(start);
        let elapsed = dt.min(0.25);
        if self.dive_held
            && crate::physics::enabled()
            && immersion(self.water_height, eye[1]) < 0.37
        {
            self.crouch = (self.crouch + CROUCH_SPEED * elapsed).min(CROUCH_DEPTH);
        } else if self.crouch > 0. {
            let rise = self.crouch.min(CROUCH_SPEED * elapsed);
            // Standing back up sweeps all newly exposed head cells. Keep
            // enough knee bend to clear a beam until we leave its footprint.
            self.crouch -= sweep(eye, self.crouch, 1, rise, &mut solid);
        }
        let (probe, support) = sweep_hit(eye, self.crouch, 1, -0.002, &mut solid);
        let supports = |cell: Option<Cell>| {
            cell.and_then(|c| collider.as_ref()?.material(c)).is_some_and(|m| m.is_blocking())
        };
        let mut on_deck = supports(support) && self.vertical_velocity <= 0.;
        self.grounded = self.vertical_velocity <= 0. && probe > -0.002 + EPS;
        self.wet_fraction = immersion(self.water_height, eye[1]);
        if self.grounded && jump_held && !self.jump_was_held && self.wet_fraction < 0.55 {
            self.vertical_velocity = JUMP_SPEED;
            on_deck = false;
            self.grounded = false;
        }
        self.jump_was_held = jump_held;
        let horizontal = stride(horizontal, self.crouch);
        let speed = horizontal[0]
            .abs()
            .max(horizontal[1].abs())
            .max(self.current[0].abs() + horizontal[0].abs() + self.inherited[0].abs())
            .max(self.current[1].abs() + horizontal[1].abs() + self.inherited[1].abs())
            .max(self.vertical_velocity.abs() + GRAVITY * elapsed);
        let steps = (elapsed * 120.)
            .ceil()
            .max((elapsed * speed / (voxel_size() * 0.5)).ceil())
            .max(1.) as usize;
        let sub_dt = elapsed / steps as f64;
        let mut post = [None; 2];
        let step_cells = (STEP_HEIGHT_M / voxel_size()).floor() as usize;
        for _ in 0..steps {
            let wet = immersion(self.water_height, eye[1]);
            let resistance = 1. + 2.3 * wet;
            let mut tangent = DVec3::ZERO;
            for (axis, velocity) in [(0, horizontal[0]), (2, horizontal[1])] {
                // A wader keeps footing in shallow water. At full immersion
                // sustained flow carries a swimmer through the same solid sweeps.
                let drift = self.current[axis / 2] * wet * wet;
                // Seat momentum persists in air. Drag acts relative to
                // the surrounding current, and foot contact brakes drift.
                let coast = &mut self.inherited[axis / 2];
                // A supported walker accelerates via sole friction. Do not
                // prescribe ground-relative speed on top of a moving deck.
                let commanded = if on_deck { 0. } else { velocity / resistance };
                let delta = (commanded + drift + *coast) * sub_dt;
                if *coast != 0. {
                    let drag = if self.grounded && !on_deck { 12. } else { 5.2 * wet };
                    *coast /= 1. + drag * sub_dt;
                    if coast.abs() < 1e-6 {
                        *coast = 0.;
                    }
                }
                let (allowed, hit) = sweep_hit(eye, self.crouch, axis, delta, &mut solid);
                post[axis / 2] = None;
                if (allowed - delta).abs() > EPS && self.grounded {
                    let mut stepped = false;
                    for cells in 1..=step_cells {
                        let rise = cells as f64 * voxel_size();
                        if (sweep(eye, self.crouch, 1, rise, &mut solid) - rise).abs() > EPS {
                            break;
                        }
                        let mut raised = eye;
                        raised[1] += rise;
                        if (sweep(raised, self.crouch, axis, delta, &mut solid) - delta).abs()
                            <= EPS
                        {
                            raised[axis] += delta;
                            eye = raised;
                            self.vertical_velocity = 0.;
                            stepped = true;
                            break;
                        }
                    }
                    if stepped {
                        continue;
                    }
                }
                if (allowed - delta).abs() > EPS {
                    let speed = delta / sub_dt;
                    if let Some(change) = contact(hit, axis, speed, DVec3::ZERO) {
                        // Retain the velocity correction alongside the
                        // commanded stroke so later substeps do not charge
                        // another full impact for a held control.
                        *coast += change[axis];
                        post[axis / 2] = Some(speed + change[axis]);
                    } else {
                        *coast = 0.;
                    }
                }
                tangent[axis] = post[axis / 2].unwrap_or(allowed / sub_dt);
                eye[axis] += allowed;
            }
            let swim = ((wet - 0.37) / 0.33).clamp(0., 1.);
            let stroke = f64::from(jump_held) - f64::from(self.dive_held);
            let acceleration = GRAVITY * (wet * 1.09 - 1.) + swim * stroke * 10.;
            self.vertical_velocity =
                (self.vertical_velocity + acceleration * sub_dt) / (1. + 5.2 * wet * sub_dt);
            let vertical = self.vertical_velocity * sub_dt;
            let (allowed, hit) = sweep_hit(eye, self.crouch, 1, vertical, &mut solid);
            eye[1] += allowed;
            self.grounded = vertical < 0. && (allowed - vertical).abs() > EPS;
            if (allowed - vertical).abs() > EPS {
                let drive = if on_deck && vertical < 0. {
                    DVec3::new(horizontal[0], 0., horizontal[1]) / resistance
                } else { DVec3::ZERO };
                // A flat deck supports the centre of the foot. Resolving
                // every standing load at the first swept corner produces
                // a spurious heel torque. At edges keep the real contact.
                let support = if vertical < 0. && supports(hit) {
                    let mut center = Cell::from_meters(eye);
                    center.y = hit.unwrap().y;
                    if supports(Some(center)) { Some(center) } else { hit }
                } else { hit };
                if let Some(change) = contact(support, 1, self.vertical_velocity, tangent - drive) {
                    for i in [0, 2] {
                        self.inherited[i / 2] += change[i];
                        post[i / 2] = Some(tangent[i] + change[i]);
                    }
                    self.vertical_velocity += change.y;
                    if self.vertical_velocity.abs() < EPS { self.vertical_velocity = 0.; }
                    if self.grounded && !on_deck {
                        self.inherited = [tangent.x + change.x, tangent.z + change.z];
                    }
                    self.grounded &= self.vertical_velocity <= 0.;
                } else {
                    self.vertical_velocity = 0.;
                }
            }
            on_deck = self.grounded && supports(hit);
        }
        self.wet_fraction = immersion(self.water_height, eye[1]);
        self.velocity = [
            post[0].unwrap_or((eye[0] - start[0]) / elapsed),
            self.vertical_velocity,
            post[1].unwrap_or((eye[2] - start[2]) / elapsed),
        ];
        eye[1] -= self.crouch;
        self.last_eye = Some(eye);
        eye
    }
}

fn immersion(surface: Option<f64>, eye: f64) -> f64 {
    surface.map_or(0., |y| ((y - eye + EYE_HEIGHT) / BODY_HEIGHT).clamp(0., 1.))
}

fn ease_step(previous: Option<[f64; 3]>, actual: [f64; 3], dt: f64, enabled: bool) -> [f64; 3] {
    let mut shown = actual;
    if let Some(old) = previous.filter(|p| {
        enabled && dt.is_finite() && dt > 0. && (p[1] - actual[1]).abs() <= 3. * voxel_size() + EPS
    }) {
        // Only ascending steps need easing: the view never lags above a fall.
        if actual[1] > old[1] {
            shown[1] = actual[1] + (old[1] - actual[1]) * (-dt / 0.055).exp();
            if actual[1] - shown[1] < 0.0005 {
                shown[1] = actual[1];
            }
        }
    }
    shown
}

fn bounds(eye: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (
        [
            eye[0] - HALF_WIDTH,
            eye[1] - EYE_HEIGHT,
            eye[2] - HALF_WIDTH,
        ],
        [
            eye[0] + HALF_WIDTH,
            eye[1] - EYE_HEIGHT + BODY_HEIGHT,
            eye[2] + HALF_WIDTH,
        ],
    )
}
fn indices(min: [f64; 3], max: [f64; 3]) -> ([i64; 3], [i64; 3]) {
    (
        min.map(|p| ((p + EPS) / voxel_size()).floor() as i64),
        max.map(|p| ((p - EPS) / voxel_size()).floor() as i64),
    )
}
fn cell(p: [i64; 3]) -> Cell {
    Cell {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}
fn overlaps(eye: [f64; 3], solid: &mut impl FnMut(Cell) -> bool) -> bool {
    let (min, max) = bounds(eye);
    let (lo, hi) = indices(min, max);
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if solid(Cell { x, y, z }) {
                    return true;
                }
            }
        }
    }
    false
}
/// Tests exact body overlap; touching a voxel face does not count as penetration.
pub(crate) fn aabb_blocked(eye: [f64; 3], mut material: impl FnMut(Cell) -> Material) -> bool {
    overlaps(eye, &mut |c| material(c).is_blocking())
}
fn sweep(
    eye: [f64; 3],
    crouch: f64,
    axis: usize,
    delta: f64,
    solid: &mut impl FnMut(Cell) -> bool,
) -> f64 {
    sweep_hit(eye, crouch, axis, delta, solid).0
}

fn sweep_hit(
    eye: [f64; 3],
    crouch: f64,
    axis: usize,
    delta: f64,
    solid: &mut impl FnMut(Cell) -> bool,
) -> (f64, Option<Cell>) {
    if delta == 0. {
        return (0., None);
    }
    let (min, mut max) = bounds(eye);
    max[1] -= crouch;
    let (lo, hi) = indices(min, max);
    let a = (axis + 1) % 3;
    let b = (axis + 2) % 3;
    let positive = delta > 0.;
    let mut plane = if positive { hi[axis] + 1 } else { lo[axis] - 1 };
    let last = if positive {
        ((max[axis] + delta - EPS) / voxel_size()).floor() as i64
    } else {
        ((min[axis] + delta + EPS) / voxel_size()).floor() as i64
    };
    while if positive {
        plane <= last
    } else {
        plane >= last
    } {
        for v in lo[b]..=hi[b] {
            for u in lo[a]..=hi[a] {
                let mut p = [0; 3];
                p[axis] = plane;
                p[a] = u;
                p[b] = v;
                if solid(cell(p)) {
                    let allowed = if positive {
                        (plane as f64 * voxel_size() - max[axis] - EPS)
                            .max(0.)
                            .min(delta)
                    } else {
                        (((plane + 1) as f64 * voxel_size() - min[axis]) + EPS)
                            .min(0.)
                            .max(delta)
                    };
                    return (allowed, Some(cell(p)));
                }
            }
        }
        plane += if positive { 1 } else { -1 };
    }
    (delta, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn floor(c: Cell) -> Material {
        if c.y < 0 {
            Material::Stone
        } else {
            Material::Air
        }
    }
    #[test]
    fn leaving_a_moving_seat_preserves_velocity_until_water_contact() {
        let mut w = WalkingCamera::default();
        let eye = [0., 4., 0.];
        w.leave_seat(eye, [1., 0., -2.]);
        let next = w.advance_sampled(eye, [0.; 2], false, 0.1, |_| Material::Air);
        assert!((next[0] - 0.1).abs() < 1e-8 && (next[2] + 0.2).abs() < 1e-8);
        assert!(w.velocity()[1] < 0.);
        w.water_input(Some(5.), false, [0.; 2]);
        let pos = w.advance_sampled(next, [0.; 2], false, 0.1, |_| Material::Air);
        assert!(w.velocity()[0] > 0. && w.velocity()[0] < 1.);
        let stop = w.advance_sampled(pos, [0.; 2], false, 0.25, |c| {
            if c.x >= 7 { Material::Stone } else { Material::Air }
        });
        assert!(stop[0] <= 7. * voxel_size() - HALF_WIDTH + EPS);
        assert_eq!(w.inherited[0], 0.);
        w.reset();
        assert_eq!(w.velocity(), [0.; 3]);
    }

    #[test]
    fn dry_ctrl_preserves_feet_and_requires_headroom_to_stand() {
        let room = |c: Cell| {
            if c.y < 0 || (c.y == 20 && (0..16).contains(&c.z)) {
                Material::Stone
            } else {
                Material::Air
            }
        };
        let mut walk = WalkingCamera::default();
        let mut eye = [0., EYE_HEIGHT, -0.5];
        for _ in 0..30 {
            eye = walk.advance_presented_sampled(eye, [0., 1.5], false, 1. / 60., false, room);
        }
        assert!((eye[2] + HALF_WIDTH).abs() < 1e-6);
        walk.water_input(None, true, [0.; 2]);
        for _ in 0..44 {
            let prior = eye;
            eye = walk.advance_presented_sampled(eye, [0., 1.5], false, 1. / 60., false, room);
            assert!((eye[1] - prior[1]).abs() < CROUCH_SPEED / 60. + 1e-6);
            assert!((walk.physical_eye().unwrap()[1] - EYE_HEIGHT).abs() < 1e-6);
        }
        if !crate::physics::enabled() {
            assert_eq!(walk.crouch_offset(), 0.);
            assert!((eye[2] + HALF_WIDTH).abs() < 1e-6);
            return;
        }
        assert!(eye[2] > 0. && eye[2] < 1.);
        assert_eq!(walk.crouch_offset(), CROUCH_DEPTH);
        walk.water_input(None, false, [0.; 2]);
        for _ in 0..30 {
            eye = walk.advance_presented_sampled(eye, [0.; 2], false, 1. / 60., false, room);
            assert!(eye[1] + BODY_HEIGHT - EYE_HEIGHT <= 20. * voxel_size() + EPS);
        }
        for _ in 0..75 {
            eye = walk.advance_presented_sampled(eye, [0., 1.5], false, 1. / 60., false, room);
        }
        assert!(eye[2] > 1.5);
        assert_eq!(walk.crouch_offset(), 0.);
        assert!((eye[1] - EYE_HEIGHT).abs() < 1e-6);
    }

    #[test]
    fn eased_camera_uses_exact_physical_path_and_resets_on_external_motion() {
        let solid = |c: Cell| {
            if c.y < if c.x >= 2 { 1 } else { 0 } {
                Material::Stone
            } else {
                Material::Air
            }
        };
        let mut physical = WalkingCamera::default();
        let mut view = WalkingCamera::default();
        let mut eye = [-1., EYE_HEIGHT, 0.];
        let mut shown = eye;
        let mut eased = false;
        for _ in 0..120 {
            eye = physical.advance_sampled(eye, [2., 0.], false, 1. / 60., solid);
            shown = view.advance_presented_sampled(shown, [2., 0.], false, 1. / 60., true, solid);
            assert_eq!(view.physical_eye(), Some(eye));
            eased |= shown != eye;
        }
        assert!(eased, "fixture must cross and visually ease a native step");
        let moved =
            view.advance_presented_sampled([100., 50., 0.], [0.; 2], false, 1. / 60., true, solid);
        assert_eq!(
            view.physical_eye(),
            Some(moved),
            "external move snaps presentation to actual airborne eye"
        );
    }
    #[test]
    fn presentation_easing_is_bounded_and_does_not_delay_falls_or_teleports() {
        let start = [0., EYE_HEIGHT, 0.];
        let step = [0., EYE_HEIGHT + voxel_size(), 0.];
        let shown = ease_step(Some(start), step, 1. / 60., true);
        assert!(shown[1] > start[1] && shown[1] < step[1]);
        assert_eq!(ease_step(Some(step), start, 1. / 60., true), start);
        assert_eq!(
            ease_step(Some(start), [0., 10., 0.], 1. / 60., true),
            [0., 10., 0.]
        );
        assert_eq!(ease_step(Some(start), step, 1. / 60., false), step);
        // Exponential easing is frame-rate independent before its snap epsilon.
        let a = ease_step(Some(start), step, 1. / 120., true);
        let b = ease_step(Some(a), step, 1. / 120., true);
        assert!((b[1] - shown[1]).abs() < 1e-12);
    }
    #[test]
    fn thin_wood_wall_stops_sprint_and_slides() {
        let mut walker = WalkingCamera::default();
        let sample = |c: Cell| {
            if c.x == 16 && c.y >= 0 && c.y < 64 {
                Material::Wood
            } else {
                floor(c)
            }
        };
        let mut eye = [0., EYE_HEIGHT, 0.];
        for _ in 0..20 {
            eye = walker.advance_sampled(eye, [18., 3.], false, 1. / 60., sample);
        }
        assert!(eye[0] <= 1. - HALF_WIDTH);
        assert!((eye[2] - 1.).abs() < 1e-6);
        assert!(!aabb_blocked(eye, sample));
    }
    #[test]
    fn leaves_and_flowers_do_not_block_the_body() {
        assert!(!aabb_blocked([0., EYE_HEIGHT, 0.], |_| Material::Leaf));
        assert!(!aabb_blocked([0., EYE_HEIGHT, 0.], |_| Material::Flower));
        assert!(aabb_blocked([0., EYE_HEIGHT, 0.], |_| Material::Wood));
    }
    #[test]
    fn resting_frame_samples_support_only_and_reuses_substep_queries() {
        let mut walker = WalkingCamera::default();
        let eye = walker.advance_sampled([0., EYE_HEIGHT, 0.], [0., 0.], false, 1. / 60., floor);
        let mut queries = 0;
        walker.advance_sampled(eye, [0., 0.], false, 0.1, |c| {
            queries += 1;
            floor(c)
        });
        // The 0.45m footprint spans at most eight cells in each direction.
        // Twelve gravity substeps must not resample the 28-cell-high body.
        assert!(queries <= 64, "resting queries: {queries}");
    }
    #[test]
    fn gravity_lands_and_jump_requires_release() {
        let mut walker = WalkingCamera::default();
        let mut eye = [0., EYE_HEIGHT + 3., 0.];
        for _ in 0..120 {
            eye = walker.advance_sampled(eye, [0., 0.], false, 1. / 60., floor);
        }
        assert!((eye[1] - EYE_HEIGHT).abs() < 1e-6);
        let airborne = walker.advance_sampled(eye, [0., 0.], true, 1. / 60., floor);
        assert!(airborne[1] > eye[1]);
        eye = airborne;
        for _ in 0..180 {
            eye = walker.advance_sampled(eye, [0., 0.], true, 1. / 60., floor);
        }
        assert!((eye[1] - EYE_HEIGHT).abs() < 1e-6);
    }
    #[test]
    fn three_cell_step_climbs_but_four_cell_step_blocks() {
        for height in [3, 4] {
            let sample = |c: Cell| {
                if c.x >= 8 && c.y < height {
                    Material::Stone
                } else {
                    floor(c)
                }
            };
            let mut walker = WalkingCamera::default();
            let mut eye = [0., EYE_HEIGHT, 0.];
            for _ in 0..60 {
                eye = walker.advance_sampled(eye, [2., 0.], false, 1. / 60., sample);
            }
            if height == 3 {
                assert!(eye[0] > 1.);
                assert!((eye[1] - EYE_HEIGHT - 3. * voxel_size()).abs() < 1e-6);
            } else {
                assert!(eye[0] <= 0.5 - HALF_WIDTH);
            }
            assert!(!aabb_blocked(eye, sample));
        }
    }
    #[test]
    fn upward_sweep_blocks_low_ceiling_and_negative_wall() {
        let sample = |c: Cell| {
            if c.y == 30 || c.x == -8 {
                Material::Wood
            } else {
                Material::Air
            }
        };
        let eye = [0., EYE_HEIGHT, 0.];
        let rise = sweep(eye, 0., 1, 4., &mut |c| sample(c).is_blocking());
        assert!((rise - (30. * voxel_size() - BODY_HEIGHT)).abs() < 1e-6);
        let left = sweep(eye, 0., 0, -5., &mut |c| sample(c).is_blocking());
        assert!(left >= -7. * voxel_size() + HALF_WIDTH);
    }
}
