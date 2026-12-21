use super::*;
use crate::{spillway::checkpoint::word, Result};

// Optional after the local film and before the persistent reach survey.
// Old saves omit this section. A dormant ocean must stay dormant on load.
const MOTION: &[u8; 8] = b"FVSURF01";

impl Interactions {
    pub(crate) fn replace_motion(&mut self, mut staged: Self) {
        staged.motion.invalidate_uploads(&self.motion);
        staged.motion.shore = self.motion.shore.take();
        self.motion = staged.motion;
        self.wet = staged.wet;
        self.foot_clock = staged.foot_clock;
        self.left_step = staged.left_step;
    }

    pub(crate) fn write_motion(&mut self, world: &World, out: &mut Vec<u8>) -> Result<()> {
        if !crate::physics::enabled() {
            return Ok(());
        }
        let live = self.motion.ocean.field.limit() != 0;
        out.extend(MOTION);
        out.extend(self.wet.to_le_bytes());
        out.extend(self.foot_clock.to_le_bytes());
        out.extend([self.left_step as u8, live as u8]);
        if live {
            self.motion.ocean.write_state(out);
        }
        self.motion.write_wakes(world, out)
    }

    pub(crate) fn read_motion(&mut self, world: &World, bytes: &mut &[u8]) -> Result<()> {
        use std::io::Read;
        let Some(mut input) = bytes.strip_prefix(MOTION) else {
            return Ok(());
        };
        let wet = f64::from_bits(word(&mut input)?);
        let mut clock = [0; 4];
        input.read_exact(&mut clock)?;
        let clock = f32::from_le_bytes(clock);
        let mut flags = [0; 2];
        input.read_exact(&mut flags)?;
        if !wet.is_finite() || !(0.0..=0.44).contains(&clock) || flags.iter().any(|&v| v > 1) {
            return Err("Invalid player water state".into());
        }
        let ocean = if flags[1] == 1 {
            crate::ocean::Ocean::read_state(&mut input, world.seed())?
        } else {
            crate::ocean::Ocean::default()
        };
        let mut motion = crate::voxel_waves::Surface::read_wakes(world, &mut input)?;
        motion.ocean = ocean;
        motion.shore = self.motion.shore.take();
        self.motion = motion;
        self.wet = wet;
        self.foot_clock = clock;
        self.left_step = flags[0] != 0;
        *bytes = input;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
    #[test]
    fn motion_retries_after_edit_and_tracks_feet_ocean_and_both_wakes() {
        if !crate::physics::enabled() {
            return;
        }
        let mut world = World::from_fbm_terrain(
            FbmTerrain::new(
                7,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail(),
        );
        let mut live = Interactions::default();
        let p = DVec3::new(-1., 0., -5500.);
        live.motion
            .ocean
            .advance(p, 7, 1. / 30., |_| glam::Vec2::new(2., 4.));
        live.wet = 0.2;
        live.left_step = true;
        live.foot_clock = 0.17;
        for q in [p, p + DVec3::X * 10.] {
            live.motion.contact(&world, q, 0., 0.85, 0.22);
        }
        world.set(
            Cell {
                x: 0,
                y: 15000,
                z: 0,
            },
            Material::Stone,
        );
        let encode = |w: &mut Interactions| {
            let mut out = Vec::new();
            w.write_motion(&world, &mut out).unwrap();
            out
        };
        let bytes = encode(&mut live);
        let mut copy = Interactions::default();
        let mut input = bytes.as_slice();
        copy.read_motion(&world, &mut input).unwrap();
        assert!(input.is_empty());
        assert!(bytes == encode(&mut copy));
        assert!(copy
            .read_motion(&world, &mut &bytes[..bytes.len() - 1])
            .is_err());
        assert!(bytes == encode(&mut copy));
        // Impulses exist before a whole voxel has moved. The render
        // bounds only become visible after running the pressure solver.
        for _ in 0..22 {
            live.motion.advance(1. / 60.);
            copy.motion.advance(1. / 60.);
        }
        assert_eq!(live.motion.regions().count(), 2);
        assert_eq!(copy.motion.regions().count(), 2);
        for i in 0..30 {
            for w in [&mut live, &mut copy] {
                w.motion
                    .ocean
                    .advance(p, 7, 1. / 30., |_| glam::Vec2::new(i as f32 * 0.1, 4.));
                w.motion.advance(1. / 30.);
            }
        }
        assert!(encode(&mut live) == encode(&mut copy));
    }
}
