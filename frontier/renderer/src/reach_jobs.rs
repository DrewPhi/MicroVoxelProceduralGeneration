//! Each fixed reach owns its transport arrays. Reserve parcel capacity
//! before launching work so worker completion order cannot change physics.
use super::*;
use std::sync::Mutex;

impl WaterVoxels {
    pub(super) fn transport_pinned(&mut self, first: usize) {
        let workers = self.workers();
        let count = self.sources.len();
        let free = MAX_AIRBORNE - self.airborne.len();
        self.reach_drops.resize_with(count, Vec::new);
        let mut jobs: Vec<_> = self
            .sources
            .iter_mut()
            .zip(&mut self.reach_drops)
            .enumerate()
            .map(|(index, (source, drops))| {
                let rank = (index + count - first) % count;
                let room = free / count + usize::from(rank < free % count);
                drops.clear();
                (source.spillway.as_mut().unwrap(), room, drops)
            })
            .collect();
        // Start long jobs first. Mutations stay local to each bed until
        // the caller commits emissions in rotating source order.
        jobs.sort_unstable_by_key(|(s, _, _)| s.active_columns());
        dispatch(jobs, workers, |(s, room, drops)| {
            s.step(STEP as f32, room, drops)
        });
    }

    fn workers(&self) -> usize {
        #[cfg(test)]
        if self.serial_reaches {
            return 1;
        }
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6)
    }

    pub(super) fn publish_pinned(&mut self) -> bool {
        let workers = self.workers();
        if workers == 1 {
            return false;
        }
        self.reach_columns
            .resize_with(self.sources.len(), Default::default);
        let mut jobs: Vec<_> = self
            .sources
            .iter()
            .zip(&mut self.reach_columns)
            .filter_map(|(source, column)| Some((source.spillway.as_ref()?, column)))
            .collect();
        jobs.sort_unstable_by_key(|(s, _)| s.active_columns());
        dispatch(jobs, workers, |(s, (map, words))| {
            words.clear();
            *map = s.publish_layout(words, true);
        });
        let mut slot = 0;
        for (source, (map, words)) in self.sources.iter().zip(&mut self.reach_columns) {
            let Some(s) = &source.spillway else { continue };
            let base = self.flow_words.len();
            let Some(mut m) = map.filter(|_| base + words.len() <= crate::spillway::MAX_FLOW_WORDS)
            else {
                s.runs(&mut self.runs);
                continue;
            };
            // Rebase each private block table when joining the results in
            // source order. A zero pointer must remain an empty block.
            let len = (m.layout[0] * m.layout[1] / 64 * 3) as usize;
            for header in words[..len].chunks_exact_mut(3) {
                if header[2] != 0 {
                    header[2] += (base as u32) << 7;
                }
            }
            m.layout[3] += base as u32;
            self.flow_maps[slot] = m;
            self.flow_words.extend_from_slice(words);
            slot += 1;
        }
        true
    }
}

// Borrow only disjoint source state. The queue lock covers a single pop.
fn dispatch<T: Send>(jobs: Vec<T>, workers: usize, apply: impl Fn(T) + Sync) {
    let count = jobs.len();
    let jobs = Mutex::new(jobs);
    let run = || loop {
        let job = jobs.lock().unwrap().pop();
        let Some(job) = job else {
            break;
        };
        apply(job);
    };
    std::thread::scope(|scope| {
        for _ in 1..workers.min(count) {
            scope.spawn(run);
        }
        run();
    });
}
