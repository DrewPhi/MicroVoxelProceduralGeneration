//! A project checkpoint resumes at the next 60 Hz tick. Keep commands in
//! the manifest so a load cannot introduce commands the developer did not
//! author. Part membership is recorded separately because a removal can fail.
use super::{Action, Dam, Result, Session, World};
use frontier_world::{dam::DIMENSIONS, Cell, Material};
use std::collections::BTreeSet;

const VERSION: &[u8; 8] = b"FVPROJ01";

pub(super) fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (value, rest) = input.split_at_checked(n).ok_or("truncated project state")?;
    *input = rest;
    Ok(value)
}

fn number(input: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into().unwrap()))
}

fn validate_channel(dam: &Dam, world: &World) -> Result<()> {
    let sim = dam.simulation();
    let o = sim.origin();
    let [nx, ny, nz] = DIMENSIONS.map(|n| n as i64);
    for x in o.x..o.x + nx {
        for z in o.z..o.z + nz {
            for y in o.y..o.y + ny {
                let c = Cell { x, y, z };
                let material = world.material(c);
                if sim.water_at(c) != (material == Material::Water)
                    || sim.solid_at(c) != !matches!(material, Material::Water | Material::Air)
                {
                    return Err("project channel disagrees with native occupancy".into());
                }
            }
        }
    }
    Ok(())
}

impl Session {
    /// Companion to a native world checkpoint. Requires the same manifest
    /// bytes, including the original action schedule and camera settings.
    pub fn checkpoint(&self) -> Vec<u8> {
        self.encode_checkpoint(self.channel.as_ref())
    }

    /// A rigid impact may have changed the channel after its last fluid
    /// step. Stage the same geometry update the next tick would perform,
    /// without advancing the solver or changing the live session.
    pub fn checkpoint_for_world(&self, world: &World) -> Result<Vec<u8>> {
        if self.mechanisms.as_ref().is_some_and(|m| m.conflict(world)) {
            return Err("mechanism edit pending a simulation tick".into());
        }
        let mut channel = self.channel.clone();
        if let Some(dam) = &mut channel {
            dam.sync_published_geometry(world)?;
            validate_channel(dam, world)?;
        }
        Ok(self.encode_checkpoint(channel.as_ref()))
    }

    fn encode_checkpoint(&self, channel: Option<&Dam>) -> Vec<u8> {
        let mut out = VERSION.to_vec();
        out.extend(self.tick.to_le_bytes());
        out.extend((self.source.len() as u32).to_le_bytes());
        out.extend(&self.source);
        for n in [self.origin.x, self.origin.y, self.origin.z] {
            out.extend(n.to_le_bytes());
        }
        out.extend((self.parts.len() as u32).to_le_bytes());
        for id in self.parts.keys() {
            out.push(id.len() as u8);
            out.extend(id.as_bytes());
        }
        if let Some(m) = &self.mechanisms {
            m.save(&mut out);
        }
        if let Some(dam) = channel {
            out.extend(dam.snapshot());
        }
        out
    }

    /// Validate against a freshly mounted project and the staged native
    /// checkpoint. No session fields are changed when validation fails.
    pub fn restore(&mut self, mut bytes: &[u8], world: &World) -> Result<()> {
        if self.tick != 0 {
            return Err("project restore requires a fresh mount".into());
        }
        if take(&mut bytes, VERSION.len())? != VERSION {
            return Err("unsupported project checkpoint version".into());
        }
        let tick = number(&mut bytes)?;
        let size = number(&mut bytes)? as usize;
        if take(&mut bytes, size)? != self.source.as_slice() {
            return Err("project manifest differs from checkpoint".into());
        }
        for n in [self.origin.x, self.origin.y, self.origin.z] {
            if take(&mut bytes, 8)? != n.to_le_bytes() {
                return Err("project origin differs from checkpoint".into());
            }
        }
        let count = number(&mut bytes)? as usize;
        if count > self.parts.len() {
            return Err("too many project parts in checkpoint".into());
        }
        let mut present = BTreeSet::new();
        for _ in 0..count {
            let len = take(&mut bytes, 1)?[0] as usize;
            let id = std::str::from_utf8(take(&mut bytes, len)?)
                .map_err(|_| "invalid project part name")?;
            if !self.parts.contains_key(id) || !present.insert(id) {
                return Err("unknown or duplicate saved part".into());
            }
        }
        // Actions sharing a tick are committed together. Never replay a
        // previously rejected removal simply because the part still exists.
        let consumed = self.actions.iter().take_while(|a| a.tick() < tick).count();
        let removable: BTreeSet<_> = self
            .actions
            .iter()
            .take(consumed)
            .filter_map(|a| match a {
                Action::Remove { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        if self
            .parts
            .keys()
            .any(|id| !present.contains(id.as_str()) && !removable.contains(id.as_str()))
        {
            return Err("missing part without a removal command".into());
        }

        let mut mechanisms = self.mechanisms.clone();
        if let Some(m) = &mut mechanisms {
            m.restore(&mut bytes, world)?;
        }
        let channel = if let Some(initial) = &self.channel {
            let restored = Dam::restore(bytes)?;
            let sim = restored.simulation();
            let o = sim.origin();
            if o != initial.simulation().origin() {
                return Err("project channel moved".into());
            }
            validate_channel(&restored, world)?;
            Some(restored)
        } else {
            if !bytes.is_empty() {
                return Err("unexpected project channel data".into());
            }
            None
        };

        self.tick = tick;
        self.channel = channel;
        self.mechanisms = mechanisms;
        self.parts.retain(|id, _| present.contains(id.as_str()));
        self.actions.drain(..consumed);
        Ok(())
    }
}
