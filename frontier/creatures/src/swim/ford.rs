//! A single waypoint across a flooded cut. The only command is the
//! destination on the other bank. Water occupancy and every foothold
//! remain live while the animal crosses.
use super::{shore_height, Cell, Material, Terrain, V};
use crate::{
    population::{Behavior, Population},
    Animal, Sample, VoxelGrid,
};

const HALF: i64 = 21;
pub fn ford_height(x: i64) -> i64 {
    let distance = x.max(-1 - x);
    shore_height(HALF - distance)
}

struct Ford;
impl Terrain for Ford {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < ford_height(c.x) {
            Material::Sand
        } else if c.y < 16 {
            Material::Water
        } else {
            Material::Air
        }
    }
}

pub fn ford_demo(seed: u32) -> Vec<Sample> {
    let rig = crate::fox(seed);
    let mut group = Population::new(u64::from(seed));
    let at = V::new(-2., 1. + rig.clearance, 0.);
    group.insert(1, Animal::new(rig, at).unwrap()).unwrap();
    group.set_goal(1, Some(V::X * 2.4)).unwrap();
    let mut samples = Vec::new();
    let mut arrived = 0;
    let mut crossed = false;
    for _ in 0..600 {
        for _ in 0..8 {
            group.step_amphibious(&Ford, None, |_, _| V::ZERO, |_, _| {});
        }
        let animal = group.animals().next().unwrap().1;
        let planted = animal.feet().iter().any(|f| f.load > 0.);
        let wet = animal.feet().iter().any(|f| {
            Ford.grid()
                .checked_cell(f.at.to_array())
                .is_some_and(|c| Ford.material(c) == Material::Water)
        });
        let cue = if group.swimming(1) {
            if planted && crossed {
                "Paws find bottom"
            } else if planted {
                "Pushing off"
            } else {
                crossed = true;
                "Paddling"
            }
        } else if wet {
            "Wading"
        } else if group.behavior(1) == Some(Behavior::Arrived) {
            arrived += 1;
            "Across"
        } else {
            "Walking"
        };
        samples.push(Sample {
            poses: animal.poses(),
            loads: animal.feet().iter().map(|foot| foot.load).collect(),
            speed: animal.velocity().length(),
            cue,
        });
        if arrived >= 15 {
            break;
        }
    }
    samples
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_single_waypoint_carries_the_fox_into_water_and_back_onto_dry_land() {
        let frames = ford_demo(68);
        let mut next = 0;
        let sequence = [
            "Walking", "Wading", "Paddling", "Wading", "Walking", "Across",
        ];
        for s in &frames {
            if sequence.get(next) == Some(&s.cue) {
                next += 1;
            }
            assert!(s.speed < 3. && (s.poses[0].orientation * V::Y).y > 0.75);
        }
        let end = frames.last().unwrap();
        assert_eq!(
            next,
            sequence.len(),
            "ended {} at {:?}",
            end.cue,
            end.poses[0].at
        );
        assert!(end.poses[0].at.x > 2. && end.loads.iter().any(|&n| n > 1.));
    }
}
