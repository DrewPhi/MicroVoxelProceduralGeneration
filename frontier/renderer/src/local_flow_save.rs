//! A checkpoint waits for the sole in-flight tile step. The tile worker
//! returns ownership at the end of every step, so ordinary frames never
//! serialize water or acquire a lock to make the snapshot possible.
use super::*;
use crate::{spillway::checkpoint::word, Result};

const TIMED: &[u8; 8] = b"FVPOND02";
const MAGIC: &[u8; 8] = b"FVPOND01";

impl Interactions {
    pub(crate) fn finish_local(&mut self, world: &mut World) -> Result<()> {
        if self.busy {
            let value = self
                .worker
                .as_ref()
                .ok_or("Missing active water worker")?
                .1
                .recv()?;
            self.publish_flow(world, value);
        }
        Ok(())
    }

    pub(crate) fn write_local(&mut self, world: &World, out: &mut Vec<u8>) -> Result<()> {
        if self.busy {
            return Err("Pending water tick at checkpoint".into());
        }
        // Commit the exact same observation frontier on the writer and
        // reader. Otherwise undoing an edit before the next local tick
        // cancels it only on the uninterrupted side of a checkpoint.
        let pending=&mut self.deferred;
        if let Some(old) = &self.observed {
            pending.extend(world.changed_terrain_overrides(old));
        }
        self.observed=Some(world.clone());
        pending.sort_unstable();
        pending.dedup();
        if self.local.is_none() && pending.is_empty() {
            return Ok(());
        }
        if crate::physics::enabled() {
            out.extend(TIMED);
            crate::physics::write_clock(self.timeline, out);
        } else {
            out.extend(MAGIC);
            out.extend(u64::from(self.clock.to_bits()).to_le_bytes());
        }
        out.extend((self.flow_transfers as u64).to_le_bytes());
        out.extend(u64::from(self.awake).to_le_bytes());
        let mut cells = |list: &[Cell]| {
            out.extend((list.len() as u64).to_le_bytes());
            for c in list {
                for n in [c.x, c.y, c.z] {
                    out.extend(n.to_le_bytes());
                }
            }
        };
        cells(pending);
        if let Some(local) = &self.local {
            cells(&local.activation.iter().map(|r| r.min).collect::<Vec<_>>());
            let payload = local.fluid.persist_bytes();
            out.extend((payload.len() as u64).to_le_bytes());
            out.extend(payload);
        } else {
            cells(&[]);
            out.extend(0u64.to_le_bytes());
        }
        Ok(())
    }

    pub(crate) fn read_local(&mut self, world: &World, bytes: &mut &[u8]) -> Result<()> {
        self.observed = Some(world.clone());
        self.timeline = Default::default();
        if let Some(rest) = bytes.strip_prefix(TIMED) {
            if !crate::physics::enabled() {
                return Err("A timed tile save requires 6.4 physics".into());
            }
            *bytes = rest;
            self.timeline = crate::physics::read_clock(bytes, FLOW_PERIOD)?;
        } else if let Some(rest) = bytes.strip_prefix(MAGIC) {
            *bytes = rest;
            self.clock = f32::from_bits(word(bytes)?.try_into()?);
            if !(0.0..=FLOW_TICK).contains(&self.clock) {
                return Err("Invalid tile clock".into());
            }
            self.timeline.accrue(self.clock);
        } else {
            return Ok(());
        }
        self.flow_transfers = word(bytes)?.try_into()?;
        self.awake = match word(bytes)? {
            0 => false,
            1 => true,
            _ => return Err("Invalid tile wake flag".into()),
        };
        let mut cells = || -> Result<Vec<Cell>> {
            let n = usize::try_from(word(bytes)?)?;
            if n > bytes.len() / 24 {
                return Err("Truncated tile list".into());
            }
            let mut result = Vec::with_capacity(n);
            for _ in 0..n {
                let c = Cell {
                    x: word(bytes)? as i64,
                    y: word(bytes)? as i64,
                    z: word(bytes)? as i64,
                };
                if [c.x, c.y, c.z]
                    .into_iter()
                    .any(|n| n.unsigned_abs() > 1 << 48)
                {
                    return Err("Invalid tile position".into());
                }
                result.push(c);
            }
            Ok(result)
        };
        self.deferred = cells()?;
        let activation = cells()?.into_iter().map(region_at).collect::<BTreeSet<_>>();
        let count = usize::try_from(word(bytes)?)?;
        let (payload, rest) = bytes
            .split_at_checked(count)
            .ok_or("Truncated tile water")?;
        *bytes = rest;
        if count > 0 {
            let fluid = FluidWorld::from_bytes(payload)?;
            self.local = Some(Box::new(LocalFlow { fluid, activation }));
        } else if self.awake || !activation.is_empty() {
            return Err("Missing active tile state".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_clock_survives_busy_worker_and_round_trips_debt() {
        if !crate::physics::enabled() { return; }
        let mut world = World::new(7);
        let mut live = Interactions::default();
        live.observed = Some(world.clone());
        live.busy = true;
        live.timeline.accrue(FLOW_TICK);
        let (request, _rx) = mpsc::sync_channel(1);
        let (send, done) = mpsc::sync_channel(1);
        live.worker = Some((request, done));
        // The first pending tick has no published awake flag yet.
        live.flow(&mut world, DVec3::ZERO, 0.25);
        assert_eq!(live.timeline.debt, 252);
        send.send(FlowResult {
            state: Default::default(), changed: vec![], awake: true, transfers: 0, retry: None,
        }).unwrap();
        live.finish_local(&mut world).unwrap();
        assert_eq!(live.timeline.tick, 72);
        assert_eq!(live.timeline.debt, 180);
        let mut saved = vec![];
        live.write_local(&world, &mut saved).unwrap();
        let mut next = Interactions::default();
        next.read_local(&world, &mut saved.as_slice()).unwrap();
        assert_eq!(next.timeline.tick, live.timeline.tick);
        assert_eq!(next.timeline.pending_seconds(), live.timeline.pending_seconds());
        assert_eq!(next.timeline.take(FLOW_PERIOD), 1);
        assert_eq!(next.timeline.debt, 108);
        let mut old = MAGIC.to_vec();
        old.extend(u64::from(0.05f32.to_bits()).to_le_bytes());
        old.extend([0; 40]);
        let mut imported = Interactions::default();
        imported.read_local(&world, &mut old.as_slice()).unwrap();
        assert_eq!(imported.timeline.debt, 36);
    }

    #[test]
    fn stale_tile_result_cannot_publish_at_checkpoint() {
        let c = Cell { x: -42, y: 900, z: 100 };
        let mut world = World::new(7);
        let mut water = Interactions::default();
        water.observed = Some(world.clone());
        water.busy = true;
        let (request,_) = mpsc::sync_channel(1);
        let (send,done) = mpsc::sync_channel(1);
        water.worker = Some((request,done));
        send.send(FlowResult {
            state: Default::default(), changed: vec![(c,true)], awake: false, transfers: 12,
            retry: Some(Retry { state: Default::default(), pending: vec![c] }),
        }).unwrap();
        world.set(Cell { y: 899, ..c },Material::Stone);
        water.finish_local(&mut world).unwrap();
        assert_eq!(water.flow_transfers,0);
        assert!(!world.contains_water(c));
        assert_eq!(water.deferred,vec![c]);
        assert!(water.awake && !water.busy);
        assert_eq!(water.clock,FLOW_TICK);
    }

    #[test]
    fn undoing_gate_before_hydraulic_step_keeps_identical_pending_cells() {
        let mut world=World::new(19);
        let c=Cell{x:102,y:1200,z:80};
        let mut live=Interactions::default();
        live.observed=Some(world.clone());
        world.set(c,Material::Stone);
        let mut bytes=Vec::new();
        live.write_local(&world,&mut bytes).unwrap();
        let mut copy=Interactions::default();
        copy.read_local(&world,&mut &bytes[..]).unwrap();
        world.set(c,Material::Air);
        let (mut a,mut b)=(Vec::new(),Vec::new());
        live.write_local(&world,&mut a).unwrap();
        copy.write_local(&world,&mut b).unwrap();
        assert_eq!(a,b);
        assert_eq!(live.deferred,vec![c]);
    }

    #[test]
    fn local_water_worker_preserves_fractional_mass_and_pending_cuts() {
        let c = Cell {
            x: 501,
            y: 500,
            z: 501,
        };
        let mut world = World::new(5);
        world.set(c, Material::Water);
        let mut a = Interactions::default();
        let eye = DVec3::from_array(c.center_m());
        a.flow(&mut world, eye, 0.);
        let bed = Cell { y: c.y - 1, ..c };
        world.set(bed, Material::Stone);
        a.flow(&mut world, eye, FLOW_TICK);
        assert!(a.busy);
        world.set(bed, Material::Air);
        a.finish_local(&mut world).unwrap();
        let mut bytes = Vec::new();
        a.write_local(&world, &mut bytes).unwrap();
        assert!(bytes.len() > 100);
        let mut next = world.clone();
        let mut b = Interactions::default();
        let mut cursor = &bytes[..];
        b.read_local(&next, &mut cursor).unwrap();
        assert!(cursor.is_empty());
        for _ in 0..5 {
            a.flow(&mut world, eye, FLOW_TICK);
            b.flow(&mut next, eye, FLOW_TICK);
            a.finish_local(&mut world).unwrap();
            b.finish_local(&mut next).unwrap();
            let mut left = Vec::new();
            let mut right = Vec::new();
            a.write_local(&world, &mut left).unwrap();
            b.write_local(&next, &mut right).unwrap();
            assert!(left == right);
            assert!(world.fluid_edits().eq(next.fluid_edits()));
        }
    }
}
