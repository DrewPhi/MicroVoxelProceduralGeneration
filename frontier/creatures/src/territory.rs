//! Stable, world-space candidates for wildlife streaming.
//!
//! Within a seeded world, keep a group's [Key] for its whole lifetime,
//! including when it leaves its birth territory. A member is identified by
//! (key, original slot). Preserve holes from removals. Local controller and
//! render slots can be reused independently of this identity.
//!
//! A host with a bounded pool can request [nearby] every few simulation
//! ticks, e.g. within 160 m, and reserve a slot for each accepted candidate
//! in the returned order. Before first spawn, check the **current** native
//! support, clearance and wet volume. Keep a group resident while a member
//! is in play, targeted or within a wider retention radius (e.g. 220 m).
//! Checkpoint each evicted group by key and restore that state on return.
//! Persist altered membership even if all slots become empty.

use crate::{
    checkpoint::{self, take, Motion},
    individual_seed, V,
};

const TILE: f64 = 128.;
/// Maximum extent per call, bounding the temporary list to 130² × 3
/// candidates even on malformed input. The centre can be anywhere.
pub const MAX_RADIUS: f64 = 8192.;
/// Maximum distance to either side of a sightline, in metres.
pub const MAX_HALF_WIDTH: f64 = 2. * TILE;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Habitat {
    #[default]
    Herd,
    Flock,
    School,
}
const HABITATS: [Habitat; 3] = [Habitat::Herd, Habitat::Flock, Habitat::School];

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Key {
    pub x: i64,
    pub z: i64,
    pub habitat: Habitat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub key: Key,
    /// Horizontal coordinates in metres. The host resolves elevation.
    pub at: V,
    pub heading: f64,
    /// Pass this into Flock::new or School::new for matching individual rigs.
    pub seed: u64,
    pub count: usize,
}

// SplitMix64 finalizer. Preserve high coordinate and world seed bits.
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

impl Key {
    /// Recreate the spawn proposal with no terrain queries or actor allocation.
    pub fn anchor(self, world_seed: u64) -> Anchor {
        let tile = mix(mix(mix(world_seed) ^ self.x as u64) ^ self.z as u64);
        let seed = mix(tile ^ (self.habitat as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let unit = |channel| f64::from(individual_seed(seed, channel)) / 4294967296.;
        // Leave a margin on each edge so two like groups cannot be born
        // on top of each other across an otherwise invisible tile boundary.
        let coord = |tile: i64, channel| (tile as f64 + 0.125 + 0.75 * unit(channel)) * TILE;
        let minimum = if self.habitat == Habitat::Herd { 3 } else { 4 };
        Anchor {
            key: self,
            at: V::new(coord(self.x, 8), 0., coord(self.z, 9)),
            heading: (unit(10) - 0.5) * std::f64::consts::TAU,
            seed,
            count: minimum + (seed % 3) as usize,
        }
    }
}

impl Anchor {
    pub fn distance(self, eye: V) -> f64 {
        (self.at - eye).with_y(0.).length()
    }
    pub fn member_seed(self, slot: usize) -> u32 {
        individual_seed(self.seed, slot as u64)
    }
}

/// Within the closed horizontal radius in metres, return nearest first.
/// No global scan or visit history. Invalid inputs produce an empty list.
pub fn nearby(seed: u64, eye: V, radius: f64) -> Vec<Anchor> {
    if !eye.is_finite() || !(0.0..=MAX_RADIUS).contains(&radius) {
        return vec![];
    }
    let tiles =
        |p: f64| ((p - radius) / TILE).floor() as i64..=((p + radius) / TILE).floor() as i64;
    let mut out = vec![];
    for x in tiles(eye.x) {
        for z in tiles(eye.z) {
            for habitat in HABITATS {
                let a = Key { x, z, habitat }.anchor(seed);
                if a.distance(eye) <= radius {
                    out.push(a);
                }
            }
        }
    }
    out.sort_unstable_by(|a, b| {
        a.distance(eye)
            .total_cmp(&b.distance(eye))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Plan first visits along a narrow ground-plane viewing corridor.
/// The closed rectangle starts at `eye` and extends `length` metres along
/// the horizontal projection of `direction`, with `half_width` metres on
/// either side. Results are ordered by forward depth, then distance from
/// the centre line, then stable [Key]. Elevation and occlusion are unsolved.
///
/// A host must skip active and previously visited keys. Query those groups
/// separately by their **present member positions**, including groups that
/// entered the corridor after spawning outside it. Birth anchors cannot
/// establish visibility, current occupancy or a hit on an animal.
///
/// Invalid directions and nonfinite inputs return an empty list. Length
/// is bounded by [MAX_RADIUS], half-width by [MAX_HALF_WIDTH]. Horizontal
/// origins must be within 2⁴⁶ m per axis to retain native-cell precision.
pub fn sightline(seed: u64, eye: V, direction: V, length: f64, half_width: f64) -> Vec<Anchor> {
    if !eye.is_finite()
        || !direction.is_finite()
        || eye.x.abs().max(eye.z.abs()) > (1u64 << 46) as f64
        || !(0.0..=MAX_RADIUS).contains(&length)
        || !(0.0..=MAX_HALF_WIDTH).contains(&half_width)
    {
        return vec![];
    }
    let Some(forward) = direction.with_y(0.).try_normalize() else {
        return vec![];
    };
    // Scan one tile strip at a time along the dominant axis. Extending
    // the centre line across each strip grows the perpendicular half-width
    // to w / |du| along the other axis. Since |du| >= 1/sqrt(2), a narrow
    // diagonal corridor still visits only O(1 + length / TILE) tiles.
    let (u, v) = if forward.x.abs() >= forward.z.abs() {
        (0, 2)
    } else {
        (2, 0)
    };
    let slope = forward[v] / forward[u];
    let margin = half_width / forward[u].abs();
    let tip = eye[u] + length * forward[u];
    let pad = half_width * forward[v].abs();
    let tile = |p: f64| (p / TILE).floor() as i64;
    let distances = |a: &Anchor| {
        let d = a.at - eye;
        (forward.dot(d), (forward.x * d.z - forward.z * d.x).abs())
    };
    let mut out = vec![];
    for i in tile(eye[u].min(tip) - pad)..=tile(eye[u].max(tip) + pad) {
        let start = eye[v] + (i as f64 * TILE - eye[u]) * slope;
        let end = start + TILE * slope;
        for j in tile(start.min(end) - margin)..=tile(start.max(end) + margin) {
            let (x, z) = if u == 0 { (i, j) } else { (j, i) };
            for habitat in HABITATS {
                let a = Key { x, z, habitat }.anchor(seed);
                let (depth, across) = distances(&a);
                if (0.0..=length).contains(&depth) && across <= half_width {
                    out.push(a);
                }
            }
        }
    }
    out.sort_unstable_by(|a, b| {
        let (da, wa) = distances(a);
        let (db, wb) = distances(b);
        da.total_cmp(&db)
            .then_with(|| wa.total_cmp(&wb))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

// Keep the signed coordinates intact. A tag or seed alone cannot identify
// a group, even if it happens to give every animal a distinctive appearance.
impl Motion for Key {
    fn write_motion(&self, out: &mut Vec<u8>) {
        (self.x as u64).write_motion(out);
        (self.z as u64).write_motion(out);
        (self.habitat as u8).write_motion(out);
    }

    fn read_motion(&mut self, src: &mut &[u8]) -> checkpoint::Result<()> {
        *self = Self {
            x: take::<u64>(src)? as i64,
            z: take::<u64>(src)? as i64,
            habitat: *HABITATS
                .get(take::<u8>(src)? as usize)
                .ok_or("invalid wildlife habitat")?,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sightline_matches_a_disc_scan_for_both_axes_and_all_quadrants() {
        let eye = V::new(-128.001, 520., 127.999);
        let length: f64 = 1100.;
        for seed in [0, u64::MAX] {
            for (x, z) in [
                (1., 0.),
                (-1., 1.),
                (0., -1.),
                (2., -5.),
                (-3., -1.),
                (5., 2.),
            ] {
                let direction = V::new(x, -212., z);
                let f = direction.with_y(0.).normalize();
                for width in [12., 65., MAX_HALF_WIDTH] {
                    let mut expected = nearby(seed, eye, length.hypot(width));
                    expected.retain(|a| {
                        let d = a.at - eye;
                        (0.0..=length).contains(&d.dot(f)) && d.cross(f).y.abs() <= width
                    });
                    expected.sort_by(|a, b| {
                        let x = a.at - eye;
                        let y = b.at - eye;
                        x.dot(f)
                            .total_cmp(&y.dot(f))
                            .then_with(|| x.cross(f).y.abs().total_cmp(&y.cross(f).y.abs()))
                            .then_with(|| a.key.cmp(&b.key))
                    });
                    assert_eq!(sightline(seed, eye, direction, length, width), expected);
                }
            }
        }
    }

    #[test]
    fn sightline_has_closed_edges_and_bounded_inputs() {
        let a = Key {
            x: -12,
            z: 125,
            habitat: Habitat::Herd,
        }
        .anchor(68);
        let eye = a.at - V::X * 1000. + V::Z * 8.;
        assert!(sightline(68, eye, V::X, 1000., 8.).contains(&a));
        assert!(!sightline(68, eye, V::X, 1000., 7.99).contains(&a));
        assert!(!sightline(68, eye, V::X, 999.99, 8.).contains(&a));
        assert_eq!(sightline(68, a.at, -V::Z, 0., 0.), [a]);
        for (origin, dir, len, width) in [
            (eye, V::Y, 1200., 200.),
            (eye, V::NAN, 1200., 200.),
            (eye, V::X, MAX_RADIUS + 1., 200.),
            (eye, V::X, 1200., MAX_HALF_WIDTH + 1.),
            (eye, V::X, 1200., f64::NAN),
            (eye, V::X, -1., 200.),
            (V::splat(f64::MAX), V::X, 1200., 200.),
        ] {
            assert!(sightline(68, origin, dir, len, width).is_empty());
        }
    }

    #[test]
    fn crossing_a_boundary_preserves_every_group_and_slot_in_common() {
        for seed in [0, 68, u64::MAX] {
            let west = V::new(-128.001, 2800., -0.001);
            let east = V::new(-127.999, -45., 0.001);
            let a = nearby(seed, west, 160.);
            let b = nearby(seed, east, 160.);
            assert!(a
                .windows(2)
                .all(|p| p[0].distance(west) <= p[1].distance(west)));
            assert!(a.iter().any(|g| g.key.x == -2 && g.key.z == -1));
            for group in a.iter().filter(|g| g.distance(east) <= 160.) {
                let other = b.iter().find(|g| g.key == group.key).unwrap();
                assert_eq!(group, other);
                assert_eq!(nearby(seed, group.at, 0.), [*group]);
                assert_eq!(nearby(seed, west, 160.), a);
                for i in 0..group.count {
                    assert_eq!(other.member_seed(i), individual_seed(group.seed, i as u64));
                }
            }
        }
    }

    #[test]
    fn native_coordinates_and_high_seed_bits_survive_revisits() {
        let key = Key {
            x: -27_610,
            z: 9_520,
            habitat: Habitat::Flock,
        };
        let origin = key.anchor(0);
        assert_ne!(origin.seed, key.anchor(1u64 << 63).seed);
        assert_ne!(
            origin.seed,
            Key {
                x: key.x + (1i64 << 32),
                ..key
            }
            .anchor(0)
            .seed
        );
        let mut bytes = vec![];
        key.write_motion(&mut bytes);
        let mut input = bytes.as_slice();
        assert_eq!(take::<Key>(&mut input).unwrap().anchor(0), origin);
        assert!(input.is_empty());
        assert!(take::<Key>(&mut &bytes[..16]).is_err());
        bytes[16] = 255;
        assert!(take::<Key>(&mut &bytes[..]).is_err());
        let eye = origin.at + V::X * 12.;
        assert!(nearby(0, eye, 12.).contains(&origin));
        assert!(!nearby(0, eye, 12. - 0.0625).contains(&origin));
        assert!(nearby(0, V::NAN, 160.).is_empty());
        assert!(nearby(0, eye, f64::MAX).is_empty());
    }
}
