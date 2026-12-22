//! Water storage and face state. Rebuild bed geometry from the world on load,
//! then require the same local domain. Scratch buffers start at a tick boundary.
use super::*;
use std::io::{self, Read};

pub(crate) fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

pub(crate) fn word(input: &mut &[u8]) -> io::Result<u64> {
    let mut bytes = [0; 8];
    input.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

pub(crate) fn check(valid: bool) -> io::Result<()> {
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incompatible waterfall checkpoint",
        ))
    }
}

fn scalar(input: &mut &[u8]) -> io::Result<f32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    let value = f32::from_le_bytes(bytes);
    check(value.is_finite())?;
    Ok(value)
}

impl Spillway {
    fn bed_signature(&self) -> u64 {
        let mut bytes = Vec::new();
        for n in self.origin {
            bytes.extend(n.to_le_bytes());
        }
        for n in self.size {
            bytes.extend((n as u64).to_le_bytes());
        }
        for c in &self.cols {
            bytes.extend(c.bottom.to_le_bytes());
            bytes.extend(c.room.to_le_bytes());
            bytes.extend(c.head.to_le_bytes());
            bytes.extend([c.upstream as u8, c.reservoir as u8]);
        }
        bytes.extend(self.supply_limit.unwrap_or(-1.).to_le_bytes());
        for inlet in &self.inlets {
            bytes.extend((inlet.index as u64).to_le_bytes());
            bytes.extend(inlet.width.to_le_bytes());
            bytes.extend([inlet.dir as u8, inlet.from_pool as u8]);
        }
        fingerprint(&bytes)
    }

    pub(crate) fn encode_state(&self, out: &mut Vec<u8>) {
        for n in [
            self.bed_signature(),
            self.upper,
            self.pool,
            self.supplied,
            self.backwater,
            self.pool_imported,
            self.outflow,
            self.film,
            self.released,
            self.received,
            self.feed_credit.to_bits(),
            self.active.len() as u64,
        ] {
            out.extend(n.to_le_bytes());
        }
        // Transport depends on active order as well as occupied depths.
        for &i in &self.active {
            out.extend((i as u32).to_le_bytes());
            out.extend(self.cells[i].depth.to_le_bytes());
        }
        for f in &self.inlets {
            out.extend(f.credit.to_le_bytes());
        }
        for (i, pair) in self.faces.iter().enumerate() {
            for (axis, f) in pair.iter().enumerate() {
                if f.credit != 0. || f.speed != 0. {
                    out.extend(((i * 2 + axis) as u32).to_le_bytes());
                    out.extend(f.speed.to_le_bytes());
                    out.extend(f.credit.to_le_bytes());
                }
            }
        }
        out.extend(u32::MAX.to_le_bytes());
    }

    pub(crate) fn decode_state(&mut self, input: &mut &[u8]) -> io::Result<()> {
        check(word(input)? == self.bed_signature())?;
        for value in [
            &mut self.upper,
            &mut self.pool,
            &mut self.supplied,
            &mut self.backwater,
            &mut self.pool_imported,
            &mut self.outflow,
            &mut self.film,
            &mut self.released,
            &mut self.received,
        ] {
            *value = word(input)?;
            check(*value < (1 << 60))?;
        }
        self.feed_credit = f64::from_bits(word(input)?);
        check((0.0..1.0).contains(&self.feed_credit))?;
        self.clear_inventory();
        self.active.clear();
        let count = word(input)?;
        check(count <= self.cols.len() as u64)?;
        for _ in 0..count {
            let mut index = [0; 4];
            let mut depth = [0; 2];
            input.read_exact(&mut index)?;
            input.read_exact(&mut depth)?;
            let i = u32::from_le_bytes(index) as usize;
            let d = u16::from_le_bytes(depth);
            check(i < self.cols.len() && self.cells[i].depth == 0 && d > 0 && d <= self.cols[i].room)?;
            self.active.push(i);
            self.cells[i].depth = d;
            self.cells[i].available = d;
        }
        check(self.cells.iter().map(|c| u64::from(c.depth)).sum::<u64>() == self.film)?;
        for f in &mut self.inlets {
            f.credit = scalar(input)?;
            check((0.0..1.0).contains(&f.credit))?;
        }
        self.faces.fill([Face::default(); 2]);
        let mut last = None;
        loop {
            let mut bytes = [0; 4];
            input.read_exact(&mut bytes)?;
            let i = u32::from_le_bytes(bytes);
            if i == u32::MAX {
                break;
            }
            let i = i as usize;
            check(i / 2 < self.faces.len() && last.is_none_or(|n| i > n))?;
            last = Some(i);
            let f = &mut self.faces[i / 2][i % 2];
            f.speed = scalar(input)?;
            f.credit = scalar(input)?;
            check((0.0..1.0).contains(&f.credit))?;
        }
        Ok(())
    }
}
