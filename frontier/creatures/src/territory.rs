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
