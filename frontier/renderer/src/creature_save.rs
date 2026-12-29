//! Optional native play record. The outer play file checksums the entire
//! world, including this section. Older worlds have no section at all.
//! Rebuild immutable per-part voxel grids from the world seed and ID.
//! Bump the version when that generator or any controller field list changes.
use super::*;
use frontier_creatures::{
    checkpoint::{take, Motion},
    swim::{self, Swimmer},
};
const MAGIC: &[u8; 8] = b"FVMOBS01";
const MAX_BYTES: usize = 1024 * 1024;
const BIRD: u64 = 0;
const FISH: u64 = u64::MAX;

impl Trial {
    pub(in crate::mining) fn write(&self, out: &mut Vec<u8>) -> crate::Result<()> {
        let Some(s) = self.scene.as_ref() else {
            return Ok(());
        };
        out.extend(MAGIC);
        let mark = out.len();
        0u64.write_motion(out);
        s.clock.tick.write_motion(out);
        s.clock.debt.write_motion(out);
        s.clock.fraction.write_motion(out);
        s.disturbance.is_some().write_motion(out);
        if let Some((p, t)) = s.disturbance {
            p.write_motion(out);
            t.write_motion(out);
        }
        s.actors.len().write_motion(out);
        for a in &s.actors {
            let id = match a.owner {
                Owner::Flyer => BIRD,
                Owner::Walker(id) => id,
                Owner::Koi => FISH,
            };
            id.write_motion(out);
            a.home.write_motion(out);
            a.returning.write_motion(out);
            match a.owner {
                Owner::Walker(id) => {
                    let tag = WALKERS
                        .iter()
                        .position(|(species, _, _)| *species == a.species)
                        .ok_or("unknown walker rig")?;
                    out.push(tag as u8);
                    s.animal(id).write_motion(out);
                }
                Owner::Flyer => {
                    let f = s.flyer.as_ref().ok_or("missing bird")?;
                    f.heading.write_motion(out);
                    f.floor.write_motion(out);
                    f.alert.write_motion(out);
                    f.bird.write_motion(out);
                }
                Owner::Koi => {
                    let k = s.koi.as_ref().ok_or("missing fish")?;
                    k.birth.write_motion(out);
                    k.center.write_motion(out);
                    k.right.write_motion(out);
                    k.forward.write_motion(out);
                    k.heading.write_motion(out);
                    k.flees.write_motion(out);
                    k.swimmer.write_motion(out);
                }
            }
            a.damage.encode(out);
        }
        s.pack.write_motion(out);
        let len = out.len() - mark - 8;
        if len > MAX_BYTES {
            return Err("creature save too large".into());
        }
        out[mark..mark + 8].copy_from_slice(&(len as u64).to_le_bytes());
        Ok(())
    }

    pub(in crate::mining) fn read(world: &World, bytes: &mut &[u8]) -> crate::Result<Self> {
        let Some(mut src) = bytes.strip_prefix(MAGIC) else {
            return Ok(Self::default());
        };
        let n: usize = take(&mut src)?;
        if n > MAX_BYTES {
            return Err("oversized creature record".into());
        }
        let (mut body, rest) = src.split_at_checked(n).ok_or("short creature record")?;
        let s = Box::new(Scene::read_motion(world, &mut body)?);
        if !body.is_empty() {
            return Err("trailing creature data".into());
        }
        *bytes = rest;
        Ok(Self {
            scene: Some(s),
            retry: 0.,
        })
    }
}
impl Scene {
    fn read_motion(world: &World, src: &mut &[u8]) -> crate::Result<Self> {
        let mut s = Self::empty(world);
        s.clock.tick = take(src)?;
        s.clock.debt = take(src)?;
        s.clock.fraction = take(src)?;
        if s.clock.tick % PERIOD != 0
            || s.clock.tick > u64::MAX / 2
            || s.clock.debt > frontier_physics::HZ * 3600
            || !(0.0..1.0).contains(&s.clock.fraction)
        {
            return Err("invalid creature clock".into());
        }
        if take(src)? {
            s.disturbance = Some((take(src)?, take(src)?));
        }
        let count: usize = take(src)?;
        if !(1..=MAX_WALKERS + 2).contains(&count) {
            return Err("invalid actor count".into());
        }
        for index in 0..count {
            let owner = match take::<u64>(src)? {
                BIRD => Owner::Flyer,
                FISH => Owner::Koi,
                id if id <= MAX_WALKERS as u64 => Owner::Walker(id),
                _ => return Err("invalid walker id".into()),
            };
            if s.actors.iter().any(|a| a.owner == owner) {
                return Err("duplicate actor".into());
            }
            let home = take(src)?;
            let returning = take(src)?;
            let seed = world.seed();
            match owner {
                Owner::Walker(id) => {
                    let (species, _, build) = WALKERS
                        .get(take::<u8>(src)? as usize)
                        .ok_or("unknown walker rig")?;
                    let mut a = Animal::new(build(individual_seed(seed, id)), home)?;
                    a.read_motion(src)?;
                    s.register(owner, *species, a.rig(), home, seed);
                    s.pack.insert(id, a)?;
                }
                Owner::Flyer => {
                    let mut f = Flyer {
                        bird: Bird::new(seed as u32 ^ 0x1de8_97ad, home),
                        heading: take(src)?,
                        floor: take(src)?,
                        alert: take(src)?,
                    };
                    f.bird.read_motion(src)?;
                    s.register(owner, Species::Conure, f.bird.rig(), home, seed);
                    s.flyer = Some(f);
                }
                Owner::Koi => {
                    let mut k = fish::Koi {
                        swimmer: Swimmer::new(swim::rig(individual_seed(seed, 0x6b6f69)), home)?,
                        birth: take(src)?,
                        center: take(src)?,
                        right: take(src)?,
                        forward: take(src)?,
                        heading: take(src)?,
                        flees: take(src)?,
                    };
                    if k.birth > s.ticks()
                        || !k.forward.is_normalized()
                        || !k.right.is_normalized()
                        || k.forward.dot(k.right).abs() > 1e-6
                    {
                        return Err("invalid fish origin".into());
                    }
                    k.swimmer.read_motion(src)?;
                    s.register(owner, Species::Koi, k.swimmer.rig(), home, seed);
                    s.koi = Some(k);
                }
            }
            s.actors[index].returning = returning;
            damage::restore(&mut s, index, src)?;
        }
        s.pack.read_motion(src)?;
        s.publish();
        Ok(s)
    }
}
