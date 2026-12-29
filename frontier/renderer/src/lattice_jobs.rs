//! Detect against one immutable snapshot. Restore the input order of
//! successful candidates before the serial time-of-impact and island
//! solvers, independent of the assignment or completion of any worker.
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    OnceLock,
};

pub(crate) fn workers() -> usize {
    static LANES: OnceLock<usize> = OnceLock::new();
    *LANES.get_or_init(|| {
        if crate::flags::enabled("FRONTIER_SERIAL_AIRCRAFT", false) {
            return 1;
        }
        std::thread::available_parallelism()
            .map_or(1, |n| n.get().saturating_sub(1).clamp(1, 5))
    })
}

pub(crate) fn ordered<T: Sync, S: Clone + Sync, H: Send>(
    tasks: &[T],
    mut state: S,
    lanes: usize,
    hit: impl Fn(&mut S, &T) -> Option<H> + Sync,
) -> Vec<H> {
    if lanes <= 1 || tasks.len() < 32 {
        return tasks.iter().filter_map(|task| hit(&mut state, task)).collect();
    }
    // Dense piles combine many cheap rejects with a few expensive
    // overlapping wings. Do not pin an entire wing to a single lane.
    let next = AtomicUsize::new(0);
    let collect = || {
        let mut local = state.clone();
        let mut found = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(task) = tasks.get(i) else { break; };
            if let Some(event) = hit(&mut local, task) {
                found.push((i, event));
            }
        }
        found
    };
    let mut events = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 1..lanes {
            if let Ok(handle) = std::thread::Builder::new().spawn_scoped(scope, collect) {
                handles.push(handle);
            }
        }
        let mut events = collect();
        for handle in handles {
            events.extend(handle.join().expect("native aircraft contact detection"));
        }
        events
    });
    events.sort_unstable_by_key(|&(i, _)| i);
    events.into_iter().map(|(_, event)| event).collect()
}
