//! Optional native play record. The outer play file checksums the entire
//! world, including this section. Older worlds have no section at all.
//! Rebuild immutable per-part voxel grids from the world seed and ID.
//! Bump the version when that generator or any controller field list changes.
use super::*;
use frontier_creatures::{
    checkpoint::{take, Motion},
    swim::{self, Swimmer},
};
const LEGACY: &[u8; 8] = b"FVMOBS01";
const DEFINED: &[u8; 8] = b"FVMOBS04";
const WILD: &[u8; 8] = b"FVMOBS03";
const MAGIC: &[u8; 8] = b"FVMOBS02";
const MAX_BYTES: usize = 1024 * 1024;
const BIRD: u64 = 0;
const FISH: u64 = u64::MAX;
// Reserved wire tags only. Commands and runtime identities always use
// BIRD and FISH, regardless of the model selected for those slots.
const CUSTOM_BIRD: u64 = FISH - 1;
const CUSTOM_FISH: u64 = FISH - 2;

pub(super) fn record_length(bytes: &[u8]) -> crate::Result<usize> {
    let mut after = bytes
        .strip_prefix(WILD)
        .or_else(|| bytes.strip_prefix(DEFINED))
        .ok_or("expected ecological group")?;
    let size: usize = take(&mut after)?;
    if size > MAX_BYTES {
        return Err("invalid group size".into());
    }
    Ok(16 + size)
}

impl Trial {
    /// Pass the saved world for checkpoints. Motion traces have no edit
    /// cursor to restore and serialize the current state verbatim.
    pub(in crate::mining) fn write(
        &self,
        out: &mut Vec<u8>,
        world: Option<&World>,
    ) -> crate::Result<()> {
        if let Some(e) = &self.expedition {
            return e.write(out, world);
        }
        if let Some(s) = &self.scene {
            s.write_record(out, world)?;
        }
        Ok(())
    }
    pub(in crate::mining) fn read(world: &World, bytes: &mut &[u8]) -> crate::Result<Self> {
        if expedition::recognized(bytes) {
            let area = expedition::Expedition::read(world, bytes)?;
            return Ok(Self {
                expedition: Some(Box::new(area)),
                ..Default::default()
            });
        }
        if !bytes.starts_with(DEFINED)
            && !bytes.starts_with(WILD)
            && !bytes.starts_with(MAGIC)
            && !bytes.starts_with(LEGACY)
        {
            return Ok(Self::default());
        }
        Ok(Self {
            scene: Some(Scene::read_record(
                world,
                world.seed(),
                bytes,
                Presentation::Visible,
            )?),
            ..Default::default()
        })
    }
}
impl Scene {
    pub(super) fn write_record(
        &self,
        out: &mut Vec<u8>,
        world: Option<&World>,
    ) -> crate::Result<()> {
        let s = self;
        out.extend(if s.profile.is_some() {
            DEFINED
        } else if s.wild.enabled {
            WILD
        } else {
            MAGIC
        });
        let mark = out.len();
        0u64.write_motion(out);
        if s.profile.is_some() {
            let text = s
                .actors
                .first()
                .and_then(|a| a.definition.as_deref())
                .ok_or("missing wildlife source")?;
            if !s.wild.enabled
                || s.actors
                    .iter()
                    .any(|a| a.definition.as_deref() != Some(text))
            {
                return Err("mixed custom wildlife definitions".into());
            }
            blueprint::write(text, out);
        }
        s.clock.tick.write_motion(out);
        s.clock.debt.write_motion(out);
        s.clock.fraction.write_motion(out);
        s.disturbance.is_some().write_motion(out);
        if let Some((p, t)) = s.disturbance {
            p.write_motion(out);
            t.write_motion(out);
        }
        if s.wild.enabled {
            s.wild.write(out);
        }
        s.actors.len().write_motion(out);
        for a in &s.actors {
            let id = match a.owner {
                Owner::Flock(i) => wildlife::FLOCK_ID + i as u64,
                Owner::School(i) => wildlife::SCHOOL_ID + i as u64,
                Owner::Flyer if a.definition.is_some() => CUSTOM_BIRD,
                Owner::Koi if a.definition.is_some() => CUSTOM_FISH,
                Owner::Flyer => BIRD,
                Owner::Walker(id) => id,
                Owner::Koi => FISH,
            };
            id.write_motion(out);
            a.home.write_motion(out);
            a.returning.write_motion(out);
            if s.wild.enabled {
                a.caught.write_motion(out);
            }
            match a.owner {
                Owner::Flock(_) | Owner::School(_) => {}
                Owner::Walker(id) => {
                    if let Some(text) = &a.definition {
                        out.push(blueprint::CUSTOM);
                        if s.profile.is_none() {
                            blueprint::write(text, out);
                        }
                    } else {
                        let tag = WALKERS
                            .iter()
                            .position(|(species, _, _)| *species == a.species)
                            .ok_or("unknown walker rig")?;
                        out.push(tag as u8);
                    }
                    s.animal(id).write_motion(out);
                }
                Owner::Flyer => {
                    if let Some(text) = &a.definition {
                        blueprint::write(text, out);
                    }
                    let f = s.flyer.as_ref().ok_or("missing bird")?;
                    f.heading.write_motion(out);
                    f.floor.write_motion(out);
                    f.alert.write_motion(out);
                    f.bird.write_motion(out);
                }
                Owner::Koi => {
                    if let Some(text) = &a.definition {
                        blueprint::write(text, out);
                    }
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
            a.damage.encode(out, a.species);
        }
        s.pack.write_motion(out);
        s.burrow.is_some().write_motion(out);
        if let Some(task) = &s.burrow {
            task.encode(out);
        }
        s.orders.write(out, world);
        if s.wild.enabled {
            s.life.write(out);
        }
        let len = out.len() - mark - 8;
        if len > MAX_BYTES {
            return Err("creature save too large".into());
        }
        out[mark..mark + 8].copy_from_slice(&(len as u64).to_le_bytes());
        Ok(())
    }

    pub(super) fn read_record(
        world: &World,
        seed: u64,
        bytes: &mut &[u8],
        presentation: Presentation,
    ) -> crate::Result<Box<Self>> {
        let defined = bytes.starts_with(DEFINED);
        let wild = defined || bytes.starts_with(WILD);
        let extended = wild || bytes.starts_with(MAGIC);
        let Some(mut src) = bytes.strip_prefix(if defined {
            DEFINED
        } else if wild {
            WILD
        } else if extended {
            MAGIC
        } else {
            LEGACY
        }) else {
            return Err("missing creature record".into());
        };
        let n: usize = take(&mut src)?;
        if n > MAX_BYTES {
            return Err("oversized creature record".into());
        }
        let (mut body, rest) = src.split_at_checked(n).ok_or("short creature record")?;
        let definition = if defined {
            Some(species::Definition::read(&mut body)?)
        } else {
            None
        };
        let mut s = Box::new(Scene::read_motion(
            seed,
            &mut body,
            extended,
            wild,
            definition.as_ref(),
            presentation,
        )?);
        if extended && take(&mut body)? {
            let task = burrow::Task::decode(&mut body)?;
            if !task.accepts(&s) {
                return Err("unmatched excavation task".into());
            }
            s.burrow = Some(task);
        }
        if extended {
            s.orders = orders::Orders::read(&s, world, &mut body)?;
        }
        if wild && !body.is_empty() {
            s.life = life::Family::read(&s, &mut body)?;
        }
        if !body.is_empty() {
            return Err("trailing creature data".into());
        }
        *bytes = rest;
        Ok(s)
    }
}
impl Scene {
    fn read_motion(
        seed: u64,
        src: &mut &[u8],
        extended: bool,
        wild: bool,
        definition: Option<&species::Definition>,
        presentation: Presentation,
    ) -> crate::Result<Self> {
        let mut s = Self::seeded(seed);
        s.presentation = presentation;
        s.profile = definition.map(|d| d.spec);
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
        if wild {
            s.wild = wildlife::Wildlife::read(seed, s.ticks(), src, definition)?;
        }
        let (birds, fish) = s.wild.counts();
        let count: usize = take(src)?;
        let limit = if wild {
            MAX_WALKERS + birds + fish
        } else {
            MAX_WALKERS + 2
        };
        if !(1..=limit).contains(&count) {
            return Err("invalid actor count".into());
        }
        for index in 0..count {
            let wire_id = take::<u64>(src)?;
            let owner = match wire_id {
                id if (wildlife::FLOCK_ID..wildlife::FLOCK_ID + birds as u64).contains(&id) => {
                    Owner::Flock((id - wildlife::FLOCK_ID) as usize)
                }
                id if (wildlife::SCHOOL_ID..wildlife::SCHOOL_ID + fish as u64).contains(&id) => {
                    Owner::School((id - wildlife::SCHOOL_ID) as usize)
                }
                BIRD | FISH | CUSTOM_BIRD | CUSTOM_FISH if wild => {
                    return Err("unexpected solitary wildlife".into())
                }
                CUSTOM_BIRD if extended => Owner::Flyer,
                CUSTOM_FISH if extended => Owner::Koi,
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
            let caught = wild && take::<bool>(src)?;

            match owner {
                Owner::Flock(i) => {
                    let rig = s.wild.bird(i).rig().clone();
                    s.bind(owner, Species::Conure, &rig, home, seed, presentation);
                }
                Owner::School(i) => {
                    let rig = s.wild.fish(i).rig().clone();
                    s.bind(owner, Species::Koi, &rig, home, seed, presentation);
                }
                Owner::Walker(id) => {
                    let tag = take::<u8>(src)?;
                    let individual = individual_seed(seed, id);
                    let (species, rig, definition) = if let Some(d) = definition {
                        if tag != blueprint::CUSTOM
                            || d.model.controller() != blueprint::Controller::Walk
                        {
                            return Err("mismatched herd blueprint".into());
                        }
                        (
                            Species::Custom,
                            d.model.build(individual, voxel_size())?,
                            Some(d.text.clone()),
                        )
                    } else if extended && tag == blueprint::CUSTOM {
                        let (rig, definition) =
                            blueprint::read(blueprint::Controller::Walk, src, individual)?;
                        (Species::Custom, rig, definition)
                    } else {
                        let (species, _, build) =
                            WALKERS.get(tag as usize).ok_or("unknown walker rig")?;
                        (*species, build(individual), None)
                    };
                    let mut a = Animal::new(rig, home)?;
                    a.read_motion(src)?;
                    s.bind(owner, species, a.rig(), home, seed, presentation);
                    s.actors[index].definition = definition;
                    s.pack.insert(id, a)?;
                }
                Owner::Flyer => {
                    let key = seed as u32 ^ 0x1de8_97ad;
                    let (bird, definition) = if wire_id == CUSTOM_BIRD {
                        let (rig, text) = blueprint::read(blueprint::Controller::Fly, src, key)?;
                        (Bird::from_rig(rig, home)?, text)
                    } else {
                        (Bird::new(key, home), None)
                    };
                    let mut f = Flyer {
                        bird,
                        heading: take(src)?,
                        floor: take(src)?,
                        alert: take(src)?,
                    };
                    f.bird.read_motion(src)?;
                    s.bind(
                        owner,
                        Species::Conure,
                        f.bird.rig(),
                        home,
                        seed,
                        presentation,
                    );
                    s.actors[index].definition = definition;
                    s.flyer = Some(f);
                }
                Owner::Koi => {
                    let key = individual_seed(seed, 0x6b6f69);
                    let (rig, definition) = if wire_id == CUSTOM_FISH {
                        blueprint::read(blueprint::Controller::Swim, src, key)?
                    } else {
                        (swim::rig(key), None)
                    };
                    let mut k = fish::Koi {
                        swimmer: Swimmer::new(rig, home)?,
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
                    s.bind(
                        owner,
                        Species::Koi,
                        k.swimmer.rig(),
                        home,
                        seed,
                        presentation,
                    );
                    s.actors[index].definition = definition;
                    s.koi = Some(k);
                }
            }
            if owner.grouped() {
                s.actors[index].definition = definition.map(|d| d.text.clone());
            }
            s.actors[index].returning = returning;
            s.actors[index].caught = caught;
            let active = match owner {
                Owner::Flock(i) => Some(s.wild.flock.as_ref().unwrap().active(i)),
                Owner::School(i) => Some(s.wild.school.as_ref().unwrap().active(i)),
                _ => None,
            };
            damage::restore(&mut s, index, src)?;
            if active == Some(s.actors[index].damage.active()) {
                return Err("invalid social controller ownership".into());
            }
        }
        if s.actors.iter().filter(|a| a.owner.grouped()).count() != birds + fish {
            return Err("incomplete wildlife group".into());
        }
        s.pack.read_motion(src)?;
        for a in &s.actors {
            if let Owner::Walker(id) = a.owner {
                let expected = if wild && !a.damage.active() {
                    a.role
                } else {
                    None
                };
                if s.pack.role(id) != expected {
                    return Err("invalid ecological role for saved actor".into());
                }
            }
        }
        if presentation == Presentation::Visible {
            s.publish();
        }
        Ok(s)
    }
}
