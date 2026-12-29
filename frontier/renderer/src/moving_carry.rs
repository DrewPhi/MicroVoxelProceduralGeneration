//! Group only the participants of applied contacts. Let each small
//! component continue independently when an unrelated stack must stop.
use super::*;

struct Member {
    slot: usize,
    parent: usize,
    rejected: bool,
    begin: f64,
    omitted: DVec3,
}

fn root(members: &mut [Member], mut k: usize) -> usize {
    while members[k].parent != k {
        members[k].parent = members[members[k].parent].parent;
        k = members[k].parent;
    }
    k
}

fn components(bodies: &[FallingBody], events: &[Event]) -> Vec<Member> {
    let mut slots = HashMap::with_capacity(2 * events.len());
    let mut members = Vec::with_capacity(2 * events.len());
    for e in events {
        let late = e.hit.fraction > EARLY_CONTACT;
        let [a, b] = [(e.a.index, e.after_a), (e.b.index, e.after_b)].map(|(slot, end)| {
            let k = *slots.entry(slot).or_insert_with(|| {
                let k = members.len();
                members.push(Member {
                    slot,
                    parent: k,
                    rejected: false,
                    begin: 0.,
                    omitted: DVec3::ZERO,
                });
                k
            });
            let b = &bodies[slot];
            let m = &mut members[k];
            m.rejected |= late || b.resting || !b.anchors.is_empty() || State::from_body(b) == end;
            m.begin = m.begin.max(e.hit.fraction);
            m.omitted = end.center - b.center;
            root(&mut members, k)
        });
        // Roots follow the first applied early event, never map order.
        // A late contact vetoes both components without joining them.
        if !late {
            members[a.max(b)].parent = a.min(b);
        }
    }
    for k in 0..members.len() {
        let r = root(&mut members, k);
        members[k].parent = r;
    }
    members.sort_unstable_by_key(|m| (m.parent, bodies[m.slot].id));
    members
}

struct Span {
    slot: usize,
    travel: usize,
    lo: DVec3,
    hi: DVec3,
    prefix: f64,
}

// Cover every remaining subarc, even when an earlier component has
// already continued or pivoted since the index was built. Both corrections
// move the centre by at most half a cell. The oriented box fits inside its
// furthest corner radius, and swept_bounds adds at most one body radius.
fn envelope(b: &FallingBody, from: DVec3) -> (DVec3, DVec3) {
    let [offset, half] = b.solid_box;
    let radius = (offset.abs() + half).as_dvec3().length();
    let pad = radius * 1.0001 + f64::from(b.radius) + 0.5 * voxel_size() + 0.003;
    (b.center.min(from) - pad, b.center.max(from) + pad)
}

fn obstacles(bodies: &[FallingBody], active: &[Travel], groups: &[Member]) -> Vec<Span> {
    // Filter distant sleepers once. Keep the earliest sweep of an owner
    // even if another contact woke it again in this step.
    let mut starts = vec![active.len(); bodies.len()];
    for (k, t) in active.iter().enumerate().rev() {
        starts[t.index] = k;
    }
    let mut low = DVec3::splat(f64::INFINITY);
    let mut high = DVec3::splat(f64::NEG_INFINITY);
    for m in groups {
        let body = &bodies[m.slot];
        let (lo, hi) = envelope(body, body.center);
        low = low.min(lo);
        high = high.max(hi);
    }
    let mut spans = Vec::new();
    for (slot, (&travel, b)) in starts.iter().zip(bodies).enumerate() {
        let from = active.get(travel).map_or(b.center, |t| t.before.center);
        let (lo, hi) = envelope(b, from);
        if lo.cmpgt(high).any() || hi.cmplt(low).any() {
            continue;
        }
        spans.push(Span {
            slot,
            travel,
            lo,
            hi,
            prefix: hi.x,
        });
    }
    // A prefix maximum also finds a long beam which starts far outside
    // the queried interval. Keep the real native sweeps as the final test.
    spans.sort_unstable_by(|a, b| a.lo.x.total_cmp(&b.lo.x));
    let mut prefix = f64::NEG_INFINITY;
    for span in &mut spans {
        prefix = prefix.max(span.hi.x);
        span.prefix = prefix;
    }
    spans
}

pub(super) fn carry(
    bodies: &mut [FallingBody],
    active: &[Travel],
    events: &[Event],
    world: &World,
    cells: &mut destruction::CollisionCells,
) {
    let members = components(bodies, events);
    let mut index = None;
    for group in members.chunk_by(|a, b| a.parent == b.parent) {
        if group.len() > MAX_MEMBERS || group.iter().any(|m| m.rejected) {
            continue;
        }
        let mut slots = [0; MAX_MEMBERS];
        for (slot, m) in slots.iter_mut().zip(group) {
            *slot = m.slot;
        }
        let slots = &slots[..group.len()];
        let spans: &[Span] = index.get_or_insert_with(|| obstacles(bodies, active, &members));
        let nearby = move |lo: DVec3, hi: DVec3| {
            let end = spans.partition_point(|s| s.lo.x <= hi.x);
            let first = spans[..end].partition_point(|s| s.prefix < lo.x);
            spans[first..end].iter().filter_map(move |s| {
                if s.lo.cmpgt(hi).any() || s.hi.cmplt(lo).any() || slots.contains(&s.slot) {
                    return None;
                }
                Some((s.slot, active.get(s.travel).map(|t| t.before)))
            })
        };
        let begin = group.iter().map(|m| m.begin).fold(0., f64::max);
        carry_group(
            bodies,
            slots,
            begin,
            group.iter().map(|m| m.omitted),
            nearby,
            world,
            cells,
        );
    }
}
