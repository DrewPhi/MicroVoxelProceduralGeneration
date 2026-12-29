use super::*;
use crate::checkpoint::{fields, take, Motion, Result};

// Preserve the interval until the next perception update, including the
// previous steering decision. Do not save the transient broad phase.
const ACTIONS: [Behavior; 7] = [
    Behavior::Forage,
    Behavior::Follow,
    Behavior::Seek,
    Behavior::Arrived,
    Behavior::Flee,
    Behavior::Avoid,
    Behavior::Controlled,
];
impl Motion for Behavior {
    fn write_motion(&self, out: &mut Vec<u8>) {
        out.push(ACTIONS.iter().position(|v| v == self).unwrap() as u8);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = *ACTIONS
            .get(take::<u8>(input)? as usize)
            .ok_or("invalid steering state")?;
        Ok(())
    }
}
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
        self.scene.tick.write_motion(out);
        self.members.len().write_motion(out);
        for m in &self.members {
            m.id.write_motion(out);
            m.write_motion(out);
            m.paddle.is_some().write_motion(out);
            if let Some(p) = &m.paddle {
                p.write_motion(out);
            }
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        self.scene.tick = take(input)?;
        if self.scene.tick >= u64::MAX / 2 || take::<usize>(input)? != self.len() {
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
        }
        Ok(())
    }
}
