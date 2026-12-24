//! Query small regions of the same watershed used in the full page.
//! Unused CPU solver windows never force an entire 8 km drainage tile.
use super::*;
use std::collections::VecDeque;
const SIZE: usize = (N * N) as usize;
struct Sparse {
    seed: u32,
    x: i32,
    z: i32,
    raw: Vec<Option<Node>>,
    bed: Vec<Option<Node>>,
    spills: Vec<Option<Option<(usize, f64)>>>,
    breached: Vec<Option<Node>>,
    routed: Vec<Option<Node>>,
}
fn interior(k: i32, border: i32) -> bool {
    (border..N - border).contains(&(k % N)) && (border..N - border).contains(&(k / N))
}
impl Sparse {
    fn new(seed: u32, x: i32, z: i32) -> Self {
        Self {
            seed,
            x,
            z,
            raw: vec![None; SIZE],
            bed: vec![None; SIZE],
            spills: vec![None; SIZE],
            breached: vec![None; SIZE],
            routed: vec![None; SIZE],
        }
    }
    fn raw(&mut self, k: i32) -> Node {
        *self.raw[k as usize].get_or_insert_with(|| {
            site(
                self.seed,
                self.x / SPACING + k % N - HALO,
                self.z / SPACING + k / N - HALO,
                k as usize,
            )
        })
    }
    fn bed(&mut self, k: i32) -> Node {
        if let Some(node) = self.bed[k as usize] {
            return node;
        }
        let mut node = self.raw(k);
        if interior(k, 4) {
            let p = precipitation(self.seed, k, |i| self.raw(i).level);
            node.rain *= p;
            node.snow *= p;
        }
        scour(self.seed, &mut node);
        self.bed[k as usize] = Some(node);
        node
    }
    fn breached(&mut self, k: usize) -> Node {
        if let Some(node) = self.breached[k] {
            return node;
        }
        let mut node = self.bed(k as i32);
        for d in NEIGHBOURS {
            let i = k as i32 + d;
            if !interior(i, 2) {
                continue;
            }
            if self.spills[i as usize].is_none() {
                self.spills[i as usize] = Some(outlet(i, |j| self.bed(j)));
            }
            if let Some((target, h)) = self.spills[i as usize].unwrap() {
                if target == k {
                    node.level = node.level.min(h);
                }
            }
        }
        self.breached[k] = Some(node);
        node
    }
    fn routed(&mut self, k: usize) -> Node {
        if let Some(node) = self.routed[k] {
            return node;
        }
        let mut node = self.breached(k);
        if interior(k as i32, 1) {
            node.next = receiver(k, |i| self.breached(i));
        }
        self.routed[k] = Some(node);
        node
    }
    fn query<const W: i32>(&mut self, x: i32, z: i32) -> Tile {
        assert!(
            W > 0 && x >= self.x && z >= self.z && x + W <= self.x + TILE && z + W <= self.z + TILE
        );
        let mut queue = VecDeque::new();
        let mut needed = vec![false; SIZE];
        // A starter can reach one adjacent graph node. Add its jitter
        // (<2.46), the 16-cell brush and strict floor/ceil padding.
        let bounds =
            |a: i32| (a - 28).div_euclid(SPACING) + HALO..=(a + W - 1 + 28) / SPACING + HALO;
        for j in bounds(z - self.z) {
            for i in bounds(x - self.x) {
                let k = (i + j * N) as usize;
                let a = self.routed(k);
                if a.level < -80. {
                    continue;
                }
                let b = self.breached(a.next);
                let outside = |p: f64, q: f64, c: i32| {
                    p.max(q) < (c - 17) as f64 || p.min(q) > (c + W + 16) as f64
                };
                if outside(a.x, b.x, x) || outside(a.z, b.z, z) {
                    continue;
                }
                // Resolve the downstream tangent and the same bounded
                // receiver chain that supplies the tidal test in raster.
                let mut down = a.next;
                for step in 1..=ESTUARY {
                    let node = self.routed(down);
                    if node.next == down || (step >= 2 && b.level >= 134.) {
                        break;
                    }
                    down = node.next;
                }
                needed[k] = true;
                queue.push_back((k, 0));
            }
        }
        // Incoming tangent ties depend on immediate donors' full flow,
        // requiring an extra step. Replay in source order, never BFS order.
        while let Some((k, depth)) = queue.pop_front() {
            if depth > REACH {
                continue;
            }
            for d in NEIGHBOURS {
                let i = (k as i32 + d) as usize;
                if !needed[i] && self.routed(i).next == k {
                    needed[i] = true;
                    queue.push_back((i, depth + 1));
                }
            }
        }
        let nodes: Vec<_> = self
            .routed
            .iter()
            .enumerate()
            .map(|(k, node)| {
                // Retain endpoint positions for outer receivers. A zero position
                // would draw phantom reaches from the halo to the origin.
                node.or(self.breached[k]).unwrap_or(Node {
                    x: 0.,
                    z: 0.,
                    level: -1e6,
                    rain: 0.,
                    snow: 0.,
                    next: k,
                })
            })
            .collect();
        raster::<W>(self.seed, x, z, &nodes)
    }
}
// Retain only finished cut values, never the temporary graph. Promote
// spatially broad workloads to the shared full tile on the fourth miss.
pub(super) fn point(key: Key, x: i32, z: i32) -> Option<Cut> {
    const W: i32 = 24;
    struct Window {
        owner: Key,
        x: i32,
        z: i32,
        cuts: Tile,
    }
    thread_local! {static WINDOWS:std::cell::RefCell<Vec<Window>>=const{std::cell::RefCell::new(Vec::new())};}
    WINDOWS.with_borrow_mut(|windows| {
        for w in windows.iter().rev().filter(|w| w.owner == key) {
            if (0..W).contains(&(x - w.x)) && (0..W).contains(&(z - w.z)) {
                return Some(w.cuts[((z - w.z) * W + x - w.x) as usize]);
            }
        }
        if windows.iter().filter(|w| w.owner == key).count() >= 3 {
            return None;
        }
        let lo = |a: i32, b: i32| (a - W / 2).clamp(b, b + TILE - W);
        let i = lo(x, key.1);
        let j = lo(z, key.2);
        let cuts = Sparse::new(key.0, key.1, key.2).query::<W>(i, j);
        let result = cuts[((z - j) * W + x - i) as usize];
        if windows.len() >= 12 {
            windows.remove(0);
        }
        windows.push(Window {
            owner: key,
            x: i,
            z: j,
            cuts,
        });
        Some(result)
    })
}
#[cfg(test)]
fn trial<const W: i32>(count: i32) {
    use std::time::Instant;
    let mut timings = [0u128; 3];
    let mut sites = 0;
    for k in 0..count {
        let seed = (k as u32).wrapping_mul(0xa9cc1309);
        let x = (k - 12) * TILE;
        let z = (18 - 3 * k) * TILE;
        let offset = |a: i32| match k % 5 {
            0 => 0,
            1 => TILE - W,
            _ => (a * k) % (TILE - W + 1),
        };
        let i = offset(41);
        let j = offset(77);
        let t = Instant::now();
        let full = build(seed, x, z);
        timings[0] += t.elapsed().as_nanos();
        let t = Instant::now();
        let network = network(seed, x / SPACING, z / SPACING);
        let cropped = raster::<W>(seed, x + i, z + j, &network);
        timings[1] += t.elapsed().as_nanos();
        let t = Instant::now();
        let mut sparse = Sparse::new(seed, x, z);
        let inverse = sparse.query::<W>(x + i, z + j);
        timings[2] += t.elapsed().as_nanos();
        sites += sparse.raw.iter().flatten().count();
        for q in 0..W * W {
            let expected = full[((j + q / W) * TILE + i + q % W) as usize];
            assert_eq!(expected, cropped[q as usize]);
            assert_eq!(
                expected, inverse[q as usize],
                "seed={seed}, local=({i},{j}) q={q}"
            );
        }
    }
    println!(
        "width={W} trials={count} mean_sites={} mean_us={:?}",
        sites / count as usize,
        timings.map(|t| t / (1000 * count as u128))
    );
}
#[test]
fn exact_drainage_window() {
    trial::<24>(8);
}
#[test]
#[ignore = "cold drainage microbenchmark"]
fn cold_queries() {
    trial::<1>(128);
    trial::<8>(128);
    trial::<24>(128);
    trial::<64>(128);
}
