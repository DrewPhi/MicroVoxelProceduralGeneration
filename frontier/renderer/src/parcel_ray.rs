//! A spillway emits along a cardinal direction. Gravity and face-aligned
//! deflections leave the other horizontal component zero. Use the known
//! start cell and walk only the two active axes in this common case.
//! Arbitrary jets and slide rays still use the world's canonical DDA.
use super::*;
use frontier_world::RayHit;

#[inline]
pub(super) fn cast(
    initial: Cell,
    start: DVec3,
    delta: DVec3,
    distance: f64,
    sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<RayHit> {
    if !crate::physics::enabled() || (delta.x != 0. && delta.z != 0.) {
        return raycast_cells(start.to_array(), delta.to_array(), distance, sample);
    }
    if delta.z == 0. {
        plane::<0>(initial, start, delta, distance, sample)
    } else {
        plane::<2>(initial, start, delta, distance, sample)
    }
}

#[inline]
fn plane<const H: usize>(
    initial: Cell,
    start: DVec3,
    delta: DVec3,
    distance: f64,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Option<RayHit> {
    // Same normalization and plane distances as world::raycast_cells.
    // Normalizing directly by distance would change some near ties.
    let scale = delta[H].abs().max(delta.y.abs());
    if scale == 0. || !distance.is_finite() || distance < 0. {
        return None;
    }
    let (x, y) = (delta[H] / scale, delta.y / scale);
    let len = (x * x + y * y).sqrt();
    let edge = voxel_size();
    let axis = |mut c: i64, p: f64, d: f64| {
        if d == 0. {
            return Some((c, 0i64, f64::INFINITY, f64::INFINITY));
        }
        let step = if d > 0. { 1 } else { -1 };
        if step < 0 && p == c as f64 * edge {
            c = c.checked_sub(1)?;
        }
        let boundary = if step > 0 { c.checked_add(1)? } else { c };
        let t = ((boundary as f64 * edge - p) / d).max(0.);
        Some((c, step, t, edge / d.abs()))
    };
    let horizontal = if H == 0 { initial.x } else { initial.z };
    let (mut u, du, mut next_u, dt_u) = axis(horizontal, start[H], x / len)?;
    let (mut v, dv, mut next_v, dt_v) = axis(initial.y, start.y, y / len)?;
    let mut t = 0.;
    let mut normal = [0; 3];
    loop {
        let cell = if H == 0 {
            Cell {
                x: u,
                y: v,
                z: initial.z,
            }
        } else {
            Cell {
                x: initial.x,
                y: v,
                z: u,
            }
        };
        if let Some(material) = sample(cell) {
            return Some(RayHit {
                cell,
                material,
                distance: t,
                normal,
            });
        }
        t = next_u.min(next_v);
        if t > distance || !t.is_finite() {
            return None;
        }
        normal = [0; 3];
        // Advance both coordinates on an exact tie. The lower index
        // owns the face normal (X before Y, Y before Z).
        let cross_u = next_u == t;
        if cross_u {
            u = u.checked_add(du)?;
            next_u += dt_u;
            normal[H] = -du as i32;
        }
        if next_v == t {
            v = v.checked_add(dv)?;
            next_v += dt_v;
            if H == 2 || !cross_u {
                normal = [0; 3];
                normal[1] = -dv as i32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cardinal_parcel_sweeps_match_every_cell_distance_and_normal() {
        let edge = voxel_size();
        for base in [-11., -0.5, 0., 4.5, 30842.5] {
            let start = DVec3::new(base, base - 1., -base) * edge;
            for axis in [0, 2] {
                for x in [-4., -1., 0., 0.125, 1., 4.] {
                    for y in [-7., -1.000000000001, -1., 0., 1., 4., 9.] {
                        let mut delta = DVec3::Y * y;
                        delta[axis] = x;
                        delta *= edge;
                        let d = delta.length();
                        let mut expected = vec![];
                        raycast_cells(start.to_array(), delta.to_array(), d, |c| {
                            expected.push(c);
                            None
                        });
                        for stop in 0..=expected.len() {
                            let mut seen = vec![];
                            let hit =
                                cast(Cell::from_meters(start.to_array()), start, delta, d, |c| {
                                    seen.push(c);
                                    (seen.len() == stop + 1).then_some(Material::Stone)
                                });
                            let target = expected.get(stop);
                            let reference =
                                raycast_cells(start.to_array(), delta.to_array(), d, |c| {
                                    (Some(&c) == target).then_some(Material::Stone)
                                });
                            assert_eq!(seen, expected[..(stop + 1).min(expected.len())]);
                            assert_eq!(hit, reference, "{start:?} + {delta:?}");
                        }
                    }
                }
            }
        }
    }
}
