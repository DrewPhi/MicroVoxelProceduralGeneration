use super::ecology::{Activity, Event, Mind, Role};
use super::*;
use crate::checkpoint::{fields, take, Motion, Result};

// Preserve the interval until the next perception update, including the
// previous steering decision. Do not save the transient broad phase.
macro_rules! choices {
    ($ty:ident, $($choice:ident),+) => {
        impl Motion for $ty {
            fn write_motion(&self, out: &mut Vec<u8>) {
                out.push([$(Self::$choice),+].iter().position(|v| v == self).unwrap() as u8);
            }
            fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
                *self = *[$(Self::$choice),+]
                    .get(take::<u8>(input)? as usize)
                    .ok_or("invalid steering state")?;
                Ok(())
            }
        }
    }
}
choices!(Behavior, Forage, Follow, Seek, Arrived, Flee, Avoid, Controlled);
choices!(Role, Grazer, Prey, Hunter);
choices!(Activity, Roam, Herd, Graze, Flee, Stalk, Chase, Rest);
fields!(Mind => |m: &Mind| {
    if !(0.0..=1.0).contains(&m.hunger) || !(-0.15..=1.25).contains(&m.pitch)
        || m.attention.abs() > 0.75 || m.glance.abs() > 0.8
        || m.until >= u64::MAX / 2 || m.scan_after >= u64::MAX / 2
        || (m.activity == Activity::Graze && m.role != Role::Grazer)
        || (matches!(m.activity, Activity::Chase | Activity::Stalk) && m.role != Role::Hunter)
        || (m.quarry.is_some() && !matches!(m.activity, Activity::Chase | Activity::Stalk))
    {
        return Err("invalid ecology state");
    }
    Ok(())
}; role, herd, home, hunger, activity, until, scan_after, quarry, pitch, attention, glance);

// The previous format reserved the high tick bit. Emit identical bytes
// for ordinary packs. Only flagged records contain minds and events.
const ECOLOGY: u64 = 1 << 63;
// The count fits far below 2^63. Only records with an in-flight
// browsing target or a cross-territory signal need the extra payload.
const TARGETS: u64 = 1 << 63;
fields!(
    Member,
    drive,
    manual,
    goal,
    pass_side,
    behavior,
    destination,
    pace,
    fleeing_until,
    escape
);
impl Motion for Population {
    /// Save after writing each animal separately. Restore with the exact
    /// same live IDs. Severed bodies have already left the population.
    fn write_motion(&self, out: &mut Vec<u8>) {
        let ecology = self.members.iter().any(|m| m.mind.is_some());
        let targets = self
            .members
            .iter()
            .filter_map(|m| m.mind.as_ref())
            .any(|mind| mind.leaf.is_some() || mind.foreign.is_some());
        (self.scene.tick | if ecology { ECOLOGY } else { 0 }).write_motion(out);
        (self.members.len() as u64 | if targets { TARGETS } else { 0 }).write_motion(out);
        for m in &self.members {
            m.id.write_motion(out);
            m.write_motion(out);
            m.paddle.is_some().write_motion(out);
            if let Some(p) = &m.paddle {
                p.write_motion(out);
            }
            if ecology {
                m.mind.write_motion(out);
                if targets {
                    if let Some(mind) = &m.mind {
                        mind.leaf
                            .map(|c| [c.x as u64, c.y as u64, c.z as u64])
                            .write_motion(out);
                        mind.foreign.is_some().write_motion(out);
                        if let Some((role, at)) = mind.foreign {
                            role.write_motion(out);
                            at.write_motion(out);
                        }
                    }
                }
            }
        }
        if ecology {
            self.scene.events.len().write_motion(out);
            for &event in &self.scene.events {
                event.actor().write_motion(out);
                match event {
                    Event::Bite { cell, .. } => {
                        false.write_motion(out);
                        [cell.x as u64, cell.y as u64, cell.z as u64].write_motion(out);
                    }
                    Event::Capture { prey, .. } => {
                        true.write_motion(out);
                        prey.write_motion(out);
                    }
                }
            }
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        let tick = take::<u64>(input)?;
        self.scene.tick = tick & !ECOLOGY;
        let ecology = tick & ECOLOGY != 0;
        let count = take::<u64>(input)?;
        let targets = count & TARGETS != 0;
        if self.scene.tick >= u64::MAX / 2
            || count & !TARGETS != self.len() as u64
            || targets && !ecology
        {
            return Err("invalid population");
        }
        self.amphibious = false;
        for m in &mut self.members {
            if take::<u64>(input)? != m.id {
                return Err("unrecognized member");
            }
            m.read_motion(input)?;
            m.paddle = if take(input)? {
                self.amphibious = true;
                let mut p = crate::swim::Paddling::new(&m.animal)?;
                p.read_motion(input)?;
                Some(Box::new(p))
            } else {
                None
            };
            m.mind = if ecology { take(input)? } else { None };
            if targets {
                if let Some(mind) = &mut m.mind {
                    if let Some([x, y, z]) = take::<Option<[u64; 3]>>(input)? {
                        if mind.role != Role::Grazer
                            || !matches!(mind.activity, Activity::Roam | Activity::Graze)
                        {
                            return Err("invalid browsing target");
                        }
                        mind.leaf = Some(crate::Cell {
                            x: x as i64,
                            y: y as i64,
                            z: z as i64,
                        });
                    }
                    if take::<bool>(input)? {
                        mind.foreign = Some((take(input)?, take(input)?));
                    }
                }
            }
        }
        self.scene.events.clear();
        if ecology {
            let count = take::<usize>(input)?;
            if count > self.len() {
                return Err("too many ecology events");
            }
            let mut events = std::collections::VecDeque::new();
            let mut actors = std::collections::HashSet::new();
            let mut cells = std::collections::HashSet::new();
            for _ in 0..count {
                let actor = take(input)?;
                if !actors.insert(actor) {
                    return Err("duplicate ecology event");
                }
                let event = match (self.role(actor), take::<bool>(input)?) {
                    (Some(Role::Hunter), true) => {
                        let prey = take(input)?;
                        if self.role(prey) != Some(Role::Prey) || !actors.insert(prey) {
                            return Err("invalid capture target");
                        }
                        Event::Capture {
                            hunter: actor,
                            prey,
                        }
                    }
                    (Some(Role::Grazer), false) => {
                        let [x, y, z] = take::<[u64; 3]>(input)?.map(|v| v as i64);
                        let cell = crate::Cell { x, y, z };
                        if !cells.insert(cell) {
                            return Err("duplicate forage cell");
                        }
                        Event::Bite { actor, cell }
                    }
                    _ => return Err("invalid ecology event"),
                };
                events.push_back(event);
            }
            self.scene.events = events;
        }
        Ok(())
    }
}
