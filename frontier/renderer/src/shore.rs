//! Fixed test beach. Local-inertia shallow water in native cell units.
//! Only faces touching the open ocean can change the total stored volume.
use crate::{
    ocean::Field,
    spillway::{write_span, FlowMap, FLOW_BLOCK},
    water_voxels::MAX_SOURCES,
};
use frontier_world::{voxel_size, Cell, World};

const N: usize = 224;
const DT: f32 = 1. / 120.;
const WALL: i32 = 32;
const SEA: i32 = -16;

pub(crate) struct Shore {
    origin: [i64; 2],
    bed: Vec<i32>,
    depth: Vec<f32>,
    flux: [Vec<f32>; 2],
    momentum: [Vec<f32>; 2],
    runs: [Vec<std::ops::Range<usize>>; 2],
    sea: Vec<usize>,
    active: Vec<usize>,
    seen: Vec<u8>,
    words: Vec<u32>,
    clock: f32,
    version: u64,
    peak: usize,
    roof: i32,
    highest: i32,
    micros: u128,
    frames: u64,
}
impl Shore {
    pub fn new(world: &World, value: &str) -> Result<Self, String> {
        let (x, z) = value
            .split_once(',')
            .ok_or("Expected FRONTIER_SURF=x,z in metres")?;
        let parse = |v: &str| {
            v.parse::<f64>()
                .ok()
                .filter(|v| v.abs() < 1e7)
                .ok_or("Invalid beach coordinate")
        };
        let origin = [parse(x)?, parse(z)?]
            .map(|m| ((m / voxel_size()).floor() as i64 - N as i64 / 2).div_euclid(8) * 8);
        let mut bed = vec![WALL; N * N];
        for (i, b) in bed.iter_mut().enumerate() {
            let c = world.column(origin[0] + (i % N) as i64, origin[1] + (i / N) as i64);
            if let Some(h) = c.terrain_column() {
                if h.visible_top == h.ground_top.max(0) {
                    *b = h.ground_top.clamp(SEA as i64, WALL as i64) as i32;
                }
            }
        }
        let s = Self::from_bed(origin, bed);
        if s.sea.is_empty() {
            return Err("Beach must include a deep ocean boundary".into());
        }
        Ok(s)
    }
    fn from_bed(origin: [i64; 2], bed: Vec<i32>) -> Self {
        let mut sea = vec![];
        let mut active = vec![];
        let mut runs: [Vec<std::ops::Range<usize>>; 2] = Default::default();
        for (a, &h) in bed.iter().enumerate() {
            if h > SEA && h != WALL {
                active.push(a);
            }
            for (axis, b) in [a + 1, a + N].into_iter().enumerate() {
                if h == WALL
                    || b >= bed.len()
                    || (b == a + 1 && b % N == 0)
                    || bed[b] == WALL
                    || (h == SEA && bed[b] == SEA)
                {
                    continue;
                }
                match runs[axis].last_mut() {
                    Some(run) if run.end == a => run.end += 1,
                    _ => runs[axis].push(a..a + 1),
                }
                if h == SEA {
                    sea.push(a);
                }
                if bed[b] == SEA {
                    sea.push(b);
                }
            }
        }
        sea.sort_unstable();
        sea.dedup();
        let depth = bed.iter().map(|h| (-*h).max(0) as f32).collect();
        Self {
            origin,
            bed,
            depth,
            flux: std::array::from_fn(|_| vec![0.; N * N]),
            momentum: std::array::from_fn(|_| vec![0.; N * N]),
            runs,
            sea,
            active,
            seen: vec![0; N * N],
            words: vec![0; N * N + 3 * (N / FLOW_BLOCK).pow(2)],
            clock: 0.,
            version: 0,
            peak: 0,
            roof: 0,
            highest: 0,
            micros: 0,
            frames: 0,
        }
    }
    fn step(&mut self) {
        let g = 9.81 * DT * DT / voxel_size() as f32;
        // Independent east and south face fluxes allow contiguous vector loads.
        // Every face has one owner. A zero sill opening resets old momentum.
        // All bounds here are ordered and finite. Keeping the comparisons
        // explicit lets LLVM vectorize the independent faces without a
        // dynamic clamp assertion inside the loop.
        fn limit(x: f32, lo: f32, hi: f32) -> f32 {
            let x = if x < lo { lo } else { x };
            if x > hi {
                hi
            } else {
                x
            }
        }
        for (axis, stride) in [1, N].into_iter().enumerate() {
            for range in &self.runs[axis] {
                let start = range.start;
                let count = range.len();
                let flow = &mut self.flux[axis][range.clone()];
                let q = &mut self.momentum[axis][range.clone()];
                let bed = &self.bed[start..range.end + stride];
                let d = &self.depth[start..range.end + stride];
                for i in 0..count {
                    let j = i + stride;
                    let (u, v) = (d[i], d[j]);
                    let l = bed[i] as f32 + u;
                    let r = bed[j] as f32 + v;
                    let h = limit(
                        (if l > r { l } else { r }) - bed[i].max(bed[j]) as f32,
                        0.,
                        24.,
                    );
                    // Cap each of the four outlets at a quarter of the
                    // donor depth, including the conservative diffusion term.
                    let next = limit((q[i] + g * h * (l - r)) * 0.993, -0.25 * v, 0.25 * u);
                    q[i] = if h > 0. { next } else { 0. };
                    flow[i] = limit(q[i] + 0.085 * limit(l - r, -h, h), -0.25 * v, 0.25 * u);
                }
            }
        }
        // Preserve the scalar solver's addition order. Closed faces are
        // outside every run and keep their initial zero flux.
        let [east, south] = &self.flux;
        for &i in &self.active {
            let north = if i >= N { south[i - N] } else { 0. };
            let west = if i > 0 { east[i - 1] } else { 0. };
            let change = north + west - east[i] - south[i];
            self.depth[i] = (self.depth[i] + change).max(0.);
        }
    }
    pub fn advance(&mut self, field: &Field, dt: f32) {
        let start = std::time::Instant::now();
        self.clock += dt.min(0.1);
        if self.clock < DT && self.version > 0 {
            return;
        }
        for &i in &self.sea {
            let x = self.origin[0] + (i % N) as i64;
            let z = self.origin[1] + (i / N) as i64;
            self.depth[i] = (field.delta(x, z, -i64::from(SEA)) - SEA) as f32;
        }
        while self.clock >= DT {
            self.step();
            self.clock -= DT;
        }
        self.publish();
        self.frames += 1;
        self.micros += start.elapsed().as_micros();
    }
    fn publish(&mut self) {
        self.words.fill(0);
        self.roof = 0;
        self.version += 1;
        let mut wet = 0;
        for &i in &self.active {
            let d = self.depth[i].round() as u32;
            if d == 0 {
                if self.seen[i] == 1 {
                    self.seen[i] = 2;
                }
                continue;
            }
            if self.bed[i] >= 0 {
                wet += 1;
                self.highest = self.highest.max(self.bed[i]);
                self.seen[i] = self.seen[i].max(1);
            }
            self.roof = self.roof.max(self.bed[i] + d as i32);
            write_span(
                &mut self.words,
                [0, N * N],
                N,
                i % N,
                i / N,
                (self.bed[i] - SEA) as u32,
                d,
            );
        }
        self.peak = self.peak.max(wet);
    }
    pub fn report(&self) {
        eprintln!("Surf: peak dry columns flooded {}, later drained {} unique, highest bed {} cells above sea, mean CPU {} us/frame",self.peak,self.seen.iter().filter(|&&v|v==2).count(),self.highest,self.micros/u128::from(self.frames.max(1)));
    }
    pub fn column(&self, c: Cell) -> Option<(i64, i64)> {
        let x = c.x - self.origin[0];
        let z = c.z - self.origin[1];
        if !(0..N as i64).contains(&x) || !(0..N as i64).contains(&z) {
            return None;
        }
        let i = z as usize * N + x as usize;
        let bed = self.bed[i];
        (bed > SEA && bed < WALL).then(|| {
            (
                i64::from(bed),
                i64::from(bed) + self.depth[i].round() as i64,
            )
        })
    }
    pub fn flow_columns(&self) -> (u64, [FlowMap; MAX_SOURCES], &[u32]) {
        let mut maps = [FlowMap::default(); MAX_SOURCES];
        maps[0] = FlowMap {
            origin: self.origin,
            vertical: [SEA, self.roof],
            layout: [N as u32, N as u32, 0, (N * N) as u32],
        };
        (self.version, maps, &self.words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_runs_do_not_connect_across_walls_or_row_ends() {
        let mut bed = vec![WALL; N * N];
        for i in [N - 1, N, N + 1, N + 3, 2 * N, 2 * N + 1, N * N - 1] {
            bed[i] = 0;
        }
        let mut beach = Shore::from_bed([0; 2], bed);
        beach.depth[N - 1] = 3.;
        beach.depth[N + 3] = 2.;
        beach.depth[N * N - 1] = 1.;
        beach.depth[N] = 4.;
        beach.step();
        assert_eq!(beach.depth[N - 1], 3.);
        assert_eq!(beach.depth[N + 3], 2.);
        assert_eq!(beach.depth[N * N - 1], 1.);
        assert!(beach.depth[N + 1] > 0.);
        assert_eq!(beach.depth[N + 1], beach.depth[2 * N]);
        assert_eq!(beach.depth[2 * N + 1], 0.);
        assert!((beach.depth.iter().sum::<f32>() - 10.).abs() < 1e-5);
    }

    #[test]
    fn closed_beach_conserves_mass_and_respects_steps() {
        let mut bed = vec![WALL; N * N];
        for x in 1..32 {
            bed[x] = if x < 18 { -5 } else { 0 };
        }
        bed[20] = 25;
        let mut beach = Shore::from_bed([0; 2], bed);
        for _ in 0..20 {
            beach.step();
        }
        assert_eq!(beach.depth[17], 5.);
        assert_eq!(beach.depth[18], 0.);
        beach.depth[17] += 12.;
        let mut peak = 0f32;
        for _ in 0..360 {
            beach.step();
            peak = peak.max(beach.depth[18]);
            assert!(beach.depth[..32].iter().all(|&h| h >= 0. && h.is_finite()));
            assert_eq!(beach.depth[21], 0.);
        }
        assert!(peak > 0.5);
        assert!((beach.depth.iter().sum::<f32>() - 97.).abs() < 0.001);
    }

    #[test]
    fn incoming_crest_floods_sand_then_drains_and_clears_packed_columns() {
        let mut bed = vec![WALL; N * N];
        bed[0] = SEA;
        bed[1..8].fill(-3);
        bed[8..15].fill(0);
        let mut beach = Shore::from_bed([-8, 0], bed);
        let c = Cell::from_meters([0.; 3]);
        for level in [4, -4] {
            beach.depth[0] = (level - SEA) as f32;
            for _ in 0..180 {
                beach.step();
            }
            beach.publish();
            let (bed, top) = beach.column(c).unwrap();
            assert_eq!(bed, 0);
            assert_eq!(top > bed, level > 0);
            assert_eq!(beach.words[8] != 0, level > 0);
            if level > 0 {
                assert_eq!((beach.words[8] >> 16) as i64 + i64::from(SEA), top);
            }
        }
        assert_eq!(beach.seen[8], 2);
    }
}
