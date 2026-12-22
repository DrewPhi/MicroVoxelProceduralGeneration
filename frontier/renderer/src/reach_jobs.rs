//! Fixed reaches own disjoint beds. Transfer the buffers to persistent
//! helpers for one stage, then commit their results in source order.
use super::*;

#[derive(Default)]
pub(super) struct Scratch {
    room: usize,
    pub(super) drops: Vec<Drop>,
    map: Option<FlowMap>,
    words: Vec<u32>,
}

struct Job {
    index: usize,
    reach: Spillway,
    scratch: Scratch,
}

#[derive(Clone, Copy)]
enum Stage {
    Transport,
    Publish { sparse: bool },
}

impl Stage {
    fn run(self, batch: &mut [Job]) {
        for Job { reach, scratch, .. } in batch {
            match self {
                Self::Transport => {
                    scratch.drops.clear();
                    reach.step(STEP as f32, scratch.room, &mut scratch.drops);
                }
                Self::Publish { sparse } => {
                    scratch.words.clear();
                    scratch.map = reach.publish_layout(&mut scratch.words, sparse);
                }
            }
        }
    }
}

struct Worker {
    send: mpsc::Sender<(Stage, Vec<Job>)>,
    done: Receiver<Vec<Job>>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (send, jobs) = mpsc::channel::<(Stage, Vec<Job>)>();
        let (return_batch, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("spillway".into())
            .spawn(move || {
                for (stage, mut batch) in jobs {
                    stage.run(&mut batch);
                    if return_batch.send(batch).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { send, done })
    }
}

#[derive(Default)]
pub(super) struct Pool {
    helpers: Vec<Worker>,
    batches: Vec<Vec<Job>>,
}

impl Pool {
    fn prepare(&mut self, count: usize) -> bool {
        // The caller always owns one lane. A single-core machine or
        // failed thread creation simply reduces available parallelism.
        if self.batches.is_empty() {
            let lanes = std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(count)
                .min(6);
            for _ in 1..lanes {
                let Some(worker) = Worker::start() else { break };
                self.helpers.push(worker);
            }
            self.batches.resize_with(self.helpers.len() + 1, Vec::new);
        }
        !self.helpers.is_empty()
    }

    fn dispatch(&mut self, stage: Stage, sources: &mut [Source], scratch: &mut [Scratch]) {
        // Assign the largest remaining reach to the least loaded lane.
        // Only small descriptors move. All bed, drop and map allocations
        // stay with the same source even if it changes lanes each tick.
        let mut order = [0usize; MAX_SOURCES];
        let order = &mut order[..sources.len()];
        for (i, index) in order.iter_mut().enumerate() {
            *index = i;
        }
        order.sort_unstable_by_key(|&i| {
            std::cmp::Reverse(sources[i].spillway.as_ref().unwrap().active_columns())
        });
        let mut loads = [0usize; MAX_SOURCES];
        for &index in order.iter() {
            let lane = (0..self.batches.len()).min_by_key(|&n| loads[n]).unwrap();
            let reach = sources[index].spillway.take().unwrap();
            loads[lane] += 1 + reach.active_columns();
            self.batches[lane].push(Job {
                index,
                reach,
                scratch: std::mem::take(&mut scratch[index]),
            });
        }

        let (local, remote) = self.batches.split_first_mut().unwrap();
        for (worker, batch) in self.helpers.iter().zip(remote.iter_mut()) {
            worker
                .send
                .send((stage, std::mem::take(batch)))
                .expect("spillway worker stopped");
        }
        stage.run(local);
        for (worker, batch) in self.helpers.iter().zip(remote) {
            *batch = worker.done.recv().expect("spillway worker panicked");
        }
        for batch in &mut self.batches {
            for job in batch.drain(..) {
                sources[job.index].spillway = Some(job.reach);
                scratch[job.index] = job.scratch;
            }
        }
    }
}

impl WaterVoxels {
    fn parallel_reaches(&mut self) -> bool {
        #[cfg(test)]
        if self.serial_reaches {
            return false;
        }
        self.reach_pool.prepare(self.sources.len())
    }

    pub(super) fn transport_pinned(&mut self, first: usize) {
        let count = self.sources.len();
        let free = MAX_AIRBORNE - self.airborne.len();
        self.reaches.resize_with(count, Scratch::default);
        for (index, scratch) in self.reaches.iter_mut().enumerate() {
            let rank = (index + count - first) % count;
            scratch.room = free / count + usize::from(rank < free % count);
        }
        if self.parallel_reaches() {
            self.reach_pool
                .dispatch(Stage::Transport, &mut self.sources, &mut self.reaches);
        } else {
            for (source, scratch) in self.sources.iter_mut().zip(&mut self.reaches) {
                scratch.drops.clear();
                source.spillway.as_mut().unwrap().step(
                    STEP as f32,
                    scratch.room,
                    &mut scratch.drops,
                );
            }
        }
    }

    pub(super) fn publish_pinned(&mut self, sparse: bool) -> bool {
        if self.sources.len() < 2
            || self.sources.iter().any(|s| s.spillway.is_none())
            || !self.parallel_reaches()
        {
            return false;
        }
        self.reaches
            .resize_with(self.sources.len(), Scratch::default);
        // Let source zero write directly into the eventual upload buffer.
        std::mem::swap(&mut self.flow_words, &mut self.reaches[0].words);
        self.reach_pool.dispatch(
            Stage::Publish { sparse },
            &mut self.sources,
            &mut self.reaches,
        );
        std::mem::swap(&mut self.flow_words, &mut self.reaches[0].words);
        let mut slot = 0;
        for (source, scratch) in self.sources.iter().zip(&mut self.reaches) {
            let base = self.flow_words.len();
            let words = &mut scratch.words;
            let Some(mut m) = scratch
                .map
                .filter(|_| base + words.len() <= crate::spillway::MAX_FLOW_WORDS)
            else {
                source.spillway.as_ref().unwrap().runs(&mut self.runs);
                continue;
            };
            // The first map is already in place. Dense maps store the
            // column base directly. Sparse maps store per-block pointers.
            if !words.is_empty() {
                if sparse {
                    let len = (m.layout[0] * m.layout[1] / 64 * 3) as usize;
                    for header in words[..len].chunks_exact_mut(3) {
                        if header[2] != 0 {
                            header[2] += (base as u32) << 7;
                        }
                    }
                } else {
                    m.layout[2] += base as u32;
                }
                m.layout[3] += base as u32;
                self.flow_words.extend_from_slice(words);
            }
            self.flow_maps[slot] = m;
            slot += 1;
        }
        true
    }
}
