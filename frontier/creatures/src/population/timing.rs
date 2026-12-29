//! Stage timings for `./eval perf --creatures`. This exercises the same
//! serial 128-fox route as the main lab. Timing stays outside normal steps.
use super::{herd, integrate, Batch, Terrain, V};
use std::{hint::black_box, time::Instant};

/// Print per-frame CPU time in milliseconds. Pose generation is measured
/// separately, once per presented frame, and excluded from solver times.
pub fn profile_serial(seed: u32, terrain: &impl Terrain, ticks: usize, frame_count: usize) {
    const WARMUP: usize = 12;
    const N: usize = 128;
    assert!(frame_count > 0 && ticks > 0);
    let mut group = herd(seed, N);
    let mut samples: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::with_capacity(frame_count));
    let mut scratch = Vec::new();
    let mut pairs = 0;
    let mut contacts = 0;
    for i in 0..frame_count + WARMUP {
        let threat = (20..55).contains(&i).then_some(V::new(2., 0.5, 1.));
        let mut ms = [0.; 4];
        let mut batch = Batch {
            size: N,
            groups: &mut [&mut group.members],
        };
        for _ in 0..ticks {
            let t0 = Instant::now();
            group.scene.prepare(&mut batch, terrain, threat);
            let t1 = Instant::now();
            integrate(batch.groups[0], terrain);
            let t2 = Instant::now();
            group.scene.contact(&mut batch);
            let t3 = Instant::now();
            ms[0] += (t1 - t0).as_secs_f64() * 1e3;
            ms[1] += (t2 - t1).as_secs_f64() * 1e3;
            ms[2] += (t3 - t2).as_secs_f64() * 1e3;
            if i >= WARMUP {
                pairs += group.scene.candidates;
                contacts += group.scene.contacts;
            }
        }
        let t = Instant::now();
        for m in batch.iter() {
            m.animal.poses_into(&mut scratch);
            black_box(&scratch);
        }
        ms[3] = t.elapsed().as_secs_f64() * 1e3;
        if i >= WARMUP {
            for (v, value) in samples.iter_mut().zip(ms) {
                v.push(value);
            }
        }
    }
    let total = frame_count * ticks;
    println!("128 foxes, serial stage timings. {:.1} candidate pairs/tick, {contacts} contacting pairs across {total} ticks.",pairs as f64/total as f64);
    for (label, mut times) in [
        "  steering and sensing",
        "  Animal::step",
        "  broad phase and contacts",
        "  poses (outside simulation)",
    ]
    .into_iter()
    .zip(samples)
    {
        times.sort_by(f64::total_cmp);
        println!(
            "{label:<31} {:7.3} {:8.3} {:8.3} ms   mean {:.3}",
            times[frame_count / 2],
            times[(frame_count * 95).div_ceil(100) - 1],
            times[frame_count - 1],
            times.iter().sum::<f64>() / frame_count as f64
        );
    }
    // Count native material probes on a complete sensor period *after*
    // the timing window. The wrapper uses the trait's default floor scan.
    use crate::{Cell, Material, VoxelGrid};
    struct Counter<'a, T>(&'a T, std::cell::Cell<usize>);
    impl<T: Terrain> Terrain for Counter<'_, T> {
        fn grid(&self) -> VoxelGrid {
            self.0.grid()
        }
        fn may_block(&self, lo: V, hi: V) -> bool {
            self.0.may_block(lo, hi)
        }
        fn material(&self, c: Cell) -> Material {
            self.1.set(self.1.get() + 1);
            self.0.material(c)
        }
    }
    let counter = Counter(terrain, std::cell::Cell::new(0));
    let mut metadata = [0; 2];
    for _ in 0..super::SENSE_PERIOD {
        let mut batch = Batch {
            size: N,
            groups: &mut [&mut group.members],
        };
        group.scene.prepare(&mut batch, &counter, None);
        metadata[0] += counter.1.replace(0);
        integrate(batch.groups[0], &counter);
        metadata[1] += counter.1.replace(0);
        group.scene.contact(&mut batch);
    }
    let rates = metadata.map(|n| n as f64 / (N * super::SENSE_PERIOD as usize) as f64);
    println!(
        "Mean occupancy queries per fox per tick, after timing: {:.1} sensing, {:.1} locomotion.",
        rates[0], rates[1]
    );
}
