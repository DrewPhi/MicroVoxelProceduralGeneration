//! Short-range ground steering. The developer can submit one goal at
//! a time, e.g. from a route planner. There is no pre-baked walkable map.
//! Every sensing tick consults current voxel support, including ceilings
//! and stacked floors. An obstacle on one side can be passed on the other.
use super::{clear, flat, Behavior, Member, Terrain, V};
use crate::{Cell, Material};

/// Check the centre and outer rail of each side. Query the next support
/// near the animal's present *foot* height, not the top of a column.
/// Sweep through head and chest height to catch thin walls and overhangs.
fn corridor(m: &Member, terrain: &impl Terrain, direction: V, reach: f64) -> bool {
    let rig = m.animal.rig();
    let at = m.animal.body().at;
    let lateral = V::Y.cross(direction) * (m.bounds.half.z + 0.9 * rig.pitch);
    let upper = V::Y * (m.bounds.at.y + m.bounds.half.y - 0.35 * rig.pitch);
    let chest = -V::Y * (0.45 * rig.clearance);
    let travel = direction * reach;
    let step = 0.98 * rig.lift;
    let pitch = terrain.grid().size_m();
    let high = ((at.y + upper.y) / pitch).floor() as i64;
    let floor = at.y - rig.clearance;
    let surface = (floor / pitch).round() as i64;
    let blocked = |c: Cell| {
        if terrain.material(c).is_blocking()
            || terrain.material(Cell { y: high, ..c }).is_blocking()
        {
            return true;
        }
        // Most columns match the support plane. Only look for another
        // walkable layer in the step interval on uneven ground.
        if terrain
            .material(Cell {
                y: surface - 1,
                ..c
            })
            .is_blocking()
            && !terrain.material(Cell { y: surface, ..c }).is_blocking()
        {
            return false;
        }
        let p = V::new(
            (c.x as f64 + 0.5) * pitch,
            floor,
            (c.z as f64 + 0.5) * pitch,
        );
        terrain.floor(p, step, 1.3 * step).is_none()
    };
    let bank = m
        .paddle
        .as_ref()
        .map(|_| crate::swim::Shoreline::with_bounds(rig, terrain.grid(), m.bounds));
    for shift in [V::ZERO, lateral, -lateral] {
        let a = at + chest + shift;
        let Some(bank) = bank else {
            if !clear(terrain, a, a + travel, blocked) {
                return false;
            }
            continue;
        };
        // A submerged pathway can rise above the current chest as the
        // animal plants and stands. Follow the connected foot plane from
        // the first wet cell onward, with one independent level per rail.
        let mut level = surface;
        let mut in_water = false;
        if !clear(terrain, a, a + travel, |c| {
            in_water = in_water
                || (surface - 1..=c.y)
                    .any(|y| terrain.material(Cell { y, ..c }) == Material::Water);
            if !in_water {
                return blocked(c);
            }
            let Some(next) = bank.advance(terrain, Cell { y: level, ..c }) else {
                return true;
            };
            level = next.cell.y;
            false
        }) {
            return false;
        }
    }
    true
}

pub(super) fn steer(
    m: &mut Member,
    terrain: &impl Terrain,
    mut direction: V,
    mut state: Behavior,
    mut pace: f64,
) {
    let rig = m.animal.rig();
    let ahead = m.bounds.at.x.abs() + m.bounds.half.x;
    let mut reach = ahead + 2.65 * rig.stride;
    if let Some(target) = m.goal.filter(|_| state != Behavior::Flee) {
        let delta = flat(target - m.animal.body().at);
        let distance = delta.length();
        if distance < rig.stride * 0.68 {
            m.behavior = Behavior::Arrived;
            m.destination = m.drive.gaze;
            m.pace = 0.;
            m.pass_side = None;
            return;
        }
        state = Behavior::Seek;
        direction = delta / distance;
        pace = m.cruise.min(distance * 1.7);
        reach = reach.min(ahead + distance);
    }
    if corridor(m, terrain, direction, reach) {
        m.pass_side = None;
    } else {
        // Keep the passing side until the path clears. Picking the nearest
        // clear angle anew every tick makes walkers oscillate at corners.
        let preferred = m.pass_side.unwrap_or(if m.id % 2 == 0 { 1. } else { -1. });
        let tangent = V::Y.cross(direction) * preferred;
        let mut turn = None;
        for sign in [1., -1.] {
            for angle in [30_f64, 60., 90., 120.] {
                let (sin, cos) = angle.to_radians().sin_cos();
                let probe = direction * cos + tangent * (sign * sin);
                if corridor(m, terrain, probe, reach) {
                    turn = Some((probe, sign, angle));
                    break;
                }
            }
            if turn.is_some() {
                break;
            }
        }
        state = Behavior::Avoid;
        if let Some((probe, sign, angle)) = turn {
            m.pass_side = Some(preferred * sign);
            direction = probe;
            pace *= if angle > 90. { 0.45 } else { 0.76 };
        } else {
            direction = m.drive.gaze;
            pace = 0.;
        }
    }
    m.destination = direction;
    m.pace = pace;
    m.behavior = state;
}
