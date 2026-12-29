//! Short-range exchange between the flight and population solvers.
//! The same rounded native cells as ground contact, sampled in the current
//! physics tick. Renderer poses may be several ticks behind.
use super::*;
use frontier_creatures::Pose as Segment;
use frontier_physics::contact::Exchange;

struct PartBox {
    center: DVec3,
    half: DVec3,
    radius: f64,
}

pub(super) struct Bounds {
    pub(super) reach: f64,
    parts: Vec<PartBox>,
}

impl Bounds {
    pub(super) fn new(rig: &Rig) -> Self {
        // Bound every rotation, including extended wings, long flexible
        // tails and a paw at full reach. Compute once at registration.
        let origins = std::iter::once(0.)
            .chain(rig.limbs.iter().flat_map(|l| {
                let hip = l.socket.length();
                [hip, hip + l.reach[0], hip + l.reach[0] + l.reach[1]]
            }))
            .chain(rig.chains.iter().flat_map(|c| {
                let mut reach = c.socket.length();
                c.links.iter().map(move |(_, delta)| {
                    reach += delta.length();
                    reach
                })
            }));
        let mut reach = 0_f64;
        let parts = rig
            .parts()
            .zip(origins)
            .map(|(p, at)| {
                let mut lo = p.cells[0].center;
                let mut hi = lo;
                for c in &p.cells {
                    lo = lo.min(c.center);
                    hi = hi.max(c.center);
                    reach = reach.max(at + c.center.length() + rig.pitch * 0.5);
                }
                let half = (hi - lo) * 0.5;
                PartBox {
                    center: (hi + lo) * 0.5,
                    half,
                    radius: half.length(),
                }
            })
            .collect();
        Self { reach, parts }
    }
}

// Compress a patch to its centre of pressure so striking a broad flank
// cannot apply one full impulse per feather. Pose derivatives of the
// massless wing actuators do not supply kinetic energy to the two bases.
#[derive(Default)]
struct Patch {
    origin: DVec3,
    normal: DVec3,
    depth: f64,
    weight: f64,
    pitch: f64,
}

impl Patch {
    fn contact(&self, root: DVec3, fallback: DVec3) -> (DVec3, DVec3, f64) {
        (
            root + self.origin / self.weight,
            self.normal.try_normalize().unwrap_or(fallback),
            ((self.depth - 0.002 * self.pitch) * 0.16 / TICK).clamp(0., 0.35),
        )
    }
    fn merge(&mut self, p: Patch) {
        self.origin += p.origin;
        self.normal += p.normal;
        self.weight += p.weight;
        self.depth = self.depth.max(p.depth);
        self.pitch = p.pitch;
    }
}

fn patches(
    a: (&Rig, &Bounds, &[Segment]),
    b: (&Rig, &Bounds, &[Segment]),
    mut visit: impl FnMut(usize, usize, Patch),
) {
    let (ra, bounds_a, poses_a) = a;
    let (rb, bounds_b, poses_b) = b;
    let sum = 0.5 * (ra.pitch + rb.pitch);
    let root = poses_a[0].at;
    for (ib, ((pb, bb), qb)) in rb.parts().zip(&bounds_b.parts).zip(poses_b).enumerate() {
        let center = qb.point(bb.center);
        let extent = bb.half + DVec3::splat(sum);
        for (ia, ((pa, ba), qa)) in ra.parts().zip(&bounds_a.parts).zip(poses_a).enumerate() {
            if center.distance_squared(qa.point(ba.center)) > (ba.radius + bb.radius + sum).powi(2)
            {
                continue;
            }
            let inverse = qb.orientation.inverse();
            let offset = inverse * (qa.at - qb.at);
            let rotation = inverse * qa.orientation;
            let mut patch = Patch {
                pitch: sum,
                ..Default::default()
            };
            for voxel in &pa.cells {
                let p = offset + rotation * voxel.center;
                if (p - bb.center).abs().cmpgt(extent).any() {
                    continue;
                }
                let mut best = sum * sum;
                let mut hit = None;
                for other in &pb.cells {
                    let d = p.distance_squared(other.center);
                    if d < best {
                        best = d;
                        hit = Some(other.center);
                    }
                }
                let Some(c) = hit else { continue };
                let n = (qb.orientation * (p - c))
                    .try_normalize()
                    .or_else(|| (qa.at - qb.at).try_normalize())
                    .unwrap_or(DVec3::Y);
                let depth = sum - best.sqrt();
                let point = qa.point(voxel.center) - n * (0.5 * (ra.pitch - depth));
                patch.origin += (point - root) * depth;
                patch.normal += n * depth;
                patch.depth = patch.depth.max(depth);
                patch.weight += depth;
            }
            if patch.weight > 0. {
                visit(ia, ib, patch);
            }
        }
    }
}

fn overlap(
    a: (&Rig, &Bounds, &[Segment]),
    b: (&Rig, &Bounds, &[Segment]),
) -> Option<(DVec3, DVec3, f64)> {
    let root = a.2[0].at;
    let fallback = (root - b.2[0].at).try_normalize().unwrap_or(DVec3::Y);
    let mut total = Patch::default();
    patches(a, b, |_, _, p| total.merge(p));
    (total.weight > 0.).then(|| total.contact(root, fallback))
}

pub(super) fn exchange(bird: &mut Bird, pack: &mut Population, actors: &[Actor]) -> bool {
    let Some(flyer) = actors
        .iter()
        .find(|a| a.owner == Owner::Flyer && !a.damage.active())
    else {
        return false;
    };
    let mut bird_pose = None;
    let mut fox_pose = Vec::new();
    let mut response = false;
    for actor in actors {
        if actor.damage.active() {
            continue;
        }
        let Owner::Walker(id) = actor.owner else {
            continue;
        };
        let animal = pack.animal_mut(id).unwrap();
        let reach = flyer.bounds.reach + actor.bounds.reach;
        if animal.body().at.distance_squared(bird.body().at) > reach * reach {
            continue;
        }
        let poses = bird_pose.get_or_insert_with(|| bird.poses());
        animal.poses_into(&mut fox_pose);
        let Some((point, n, bias)) = overlap(
            (bird.rig(), &flyer.bounds, poses),
            (animal.rig(), &actor.bounds, &fox_pose),
        ) else {
            continue;
        };
        let mut a = contact::airborne(bird, point);
        let b = contact::grounded(animal, point);
        // Match Population's bounded correction of residual overlap.
        a.velocity -= n * bias;
        let hit = Exchange::stop(a, b, n, 0.5);
        if hit.impulse != DVec3::ZERO {
            bird.push(hit.impulse);
            animal.push(point, -hit.impulse);
            response = true;
        }
    }
    response
}
// Resolve one patch per pair, reusing the same site response as tools.
// A submerged animal can brush a wading fox or a low-flying bird.
pub(super) fn exchange_fish(
    koi: &mut fish::Koi,
    mut flyer: Option<&mut Flyer>,
    pack: &mut Population,
    actors: &[Actor],
) -> bool {
    if actors.len() < 2 {
        return false;
    }
    let Some(actor) = actors
        .iter()
        .find(|a| a.owner == Owner::Koi && !a.damage.active())
    else {
        return false;
    };
    let mut poses = None;
    let mut reply = false;
    for other in actors {
        if other.damage.active() {
            continue;
        }
        let reach = actor.bounds.reach + other.bounds.reach;
        let swimmer = &koi.swimmer;
        let at = swimmer.body().at;
        let (rig, parts) = match other.owner {
            Owner::Koi | Owner::School(_) | Owner::Flock(_) => continue,
            Owner::Flyer => {
                let a = &flyer.as_ref().unwrap().bird;
                if at.distance_squared(a.body().at) > reach * reach {
                    continue;
                }
                (a.rig(), a.poses())
            }
            Owner::Walker(id) => {
                let a = pack.animal_mut(id).unwrap();
                if at.distance_squared(a.body().at) > reach * reach {
                    continue;
                }
                (a.rig(), a.poses())
            }
        };
        let Some((point, n, bias)) = overlap(
            (
                swimmer.rig(),
                &actor.bounds,
                poses.get_or_insert_with(|| swimmer.poses()),
            ),
            (rig, &other.bounds, &parts),
        ) else {
            continue;
        };
        let mut a = contact::submerged(swimmer, point);
        a.velocity -= n * bias;
        let b = match other.owner {
            Owner::Koi | Owner::School(_) | Owner::Flock(_) => unreachable!(),
            Owner::Flyer => contact::airborne(&flyer.as_ref().unwrap().bird, point),
            Owner::Walker(id) => contact::grounded(pack.animal_mut(id).unwrap(), point),
        };
        let impulse = Exchange::stop(a, b, n, 0.5).impulse;
        if impulse == DVec3::ZERO {
            continue;
        }
        koi.push(point, impulse);
        match other.owner {
            Owner::Koi | Owner::School(_) | Owner::Flock(_) => unreachable!(),
            Owner::Flyer => {
                let f = flyer.as_mut().unwrap();
                f.bird.push(-impulse);
                f.alert = 0.45;
            }
            Owner::Walker(id) => pack.animal_mut(id).unwrap().push(point, -impulse),
        }
        reply = true;
    }
    reply
}

// The population solver already resolves walker pairs. Use the same
// native contact patch and equal/opposite impulse for pairs involving
// a flock or school, with no per-cell work until reach bounds overlap.
enum Member<'a> {
    Bird(&'a Bird),
    Fish(&'a frontier_creatures::swim::Swimmer),
    Walker(&'a Animal),
}
impl Member<'_> {
    fn at(&self) -> DVec3 {
        match self {
            Self::Bird(b) => b.body().at,
            Self::Fish(f) => f.body().at,
            Self::Walker(a) => a.body().at,
        }
    }
    fn site(&self, p: DVec3) -> frontier_physics::contact::Site {
        match self {
            Self::Bird(b) => contact::airborne(b, p),
            Self::Fish(f) => contact::submerged(f, p),
            Self::Walker(a) => contact::grounded(a, p),
        }
    }
    fn grid<'a>(
        &'a self,
        bounds: &'a Bounds,
        poses: &'a mut Vec<Segment>,
    ) -> (&'a Rig, &'a Bounds, &'a [Segment]) {
        let rig = match self {
            Self::Bird(b) => {
                b.poses_into(poses);
                b.rig()
            }
            Self::Fish(f) => {
                f.poses_into(poses);
                f.rig()
            }
            Self::Walker(a) => {
                a.poses_into(poses);
                a.rig()
            }
        };
        (rig, bounds, poses)
    }
}

pub(super) fn exchange_groups(
    actors: &[Actor],
    wild: &mut wildlife::Wildlife,
    pack: &mut Population,
) {
    let (mut pa, mut pb) = (Vec::new(), Vec::new());
    for (i, a) in actors.iter().enumerate() {
        if !a.owner.grouped() || a.damage.active() {
            continue;
        }
        for (j, b) in actors.iter().enumerate() {
            if b.damage.active() || (b.owner.grouped() && j <= i) {
                continue;
            }
            let member = |owner| match owner {
                Owner::Flock(k) => Member::Bird(wild.bird(k)),
                Owner::School(k) => Member::Fish(wild.fish(k)),
                Owner::Walker(id) => {
                    Member::Walker(pack.animals().find(|(k, _)| *k == id).unwrap().1)
                }
                _ => unreachable!("singletons and social groups are separate spawn modes"),
            };
            let (first, other) = (member(a.owner), member(b.owner));
            if first.at().distance_squared(other.at()) > (a.bounds.reach + b.bounds.reach).powi(2) {
                continue;
            }
            let Some((point, n, bias)) = overlap(
                first.grid(&a.bounds, &mut pa),
                other.grid(&b.bounds, &mut pb),
            ) else {
                continue;
            };
            let mut site = first.site(point);
            site.velocity -= n * bias;
            let j = Exchange::stop(site, other.site(point), n, 0.5).impulse;
            if j == DVec3::ZERO {
                continue;
            }
            wild.push(a.owner, point, j);
            if let Owner::Walker(id) = b.owner {
                pack.animal_mut(id).unwrap().push(point, -j);
            } else {
                wild.push(b.owner, point, -j);
            }
        }
    }
}

fn shape<'a>(
    actor: &'a Actor,
    flyer: &'a Option<Flyer>,
    koi: &'a Option<fish::Koi>,
    wild: &'a wildlife::Wildlife,
) -> (&'a Rig, &'a Bounds, Vec<Segment>) {
    let poses = actor.damage.poses();
    let (rig, poses) = match actor.owner {
        Owner::Walker(_) => (actor.damage.walker().unwrap().rig(), poses.unwrap()),
        Owner::Flock(i) => {
            let b = wild.bird(i);
            (b.rig(), poses.unwrap_or_else(|| b.poses()))
        }
        Owner::School(i) => {
            let f = wild.fish(i);
            (f.rig(), poses.unwrap_or_else(|| f.poses()))
        }
        Owner::Flyer => {
            let b = &flyer.as_ref().unwrap().bird;
            (b.rig(), poses.unwrap_or_else(|| b.poses()))
        }
        Owner::Koi => {
            let k = &koi.as_ref().unwrap().swimmer;
            (k.rig(), poses.unwrap_or_else(|| k.poses()))
        }
    };
    (rig, &actor.bounds, poses)
}

fn scene_shape<'a>(scene: &'a Scene, actor: &'a Actor) -> (&'a Rig, &'a Bounds, Vec<Segment>) {
    if let Owner::Walker(id) = actor.owner {
        if !actor.damage.active() {
            let m = scene.animal(id);
            return (m.rig(), &actor.bounds, m.poses());
        }
    }
    shape(actor, &scene.flyer, &scene.koi, &scene.wild)
}

/// Called once per overlapping actor pair after both scenes took their
/// physics tick. Slot and walker IDs are local to their own scene.
pub(super) fn exchange_neighbors(a: &mut Scene, i: usize, b: &mut Scene, j: usize) {
    let (first, second) = (&a.actors[i], &b.actors[j]);
    let (oa, ob) = (first.owner, second.owner);
    let fallen = first.damage.active() || second.damage.active();
    if let (Owner::Walker(x), Owner::Walker(y)) = (oa, ob) {
        if !fallen {
            a.pack.exchange(&mut b.pack, x, y);
            return;
        }
    }
    let (ra, ba, pa) = scene_shape(a, first);
    let (rb, bb, pb) = scene_shape(b, second);
    // Keep the contact geometry fixed through the solve. Only the articulated
    // case needs a buffer. A live pair shares a single centre of pressure.
    let mut links = Vec::new();
    let base = if fallen {
        patches((ra, ba, &pa), (rb, bb, &pb), |ia, ib, p| {
            let n = (pa[ia].at - pb[ib].at).try_normalize().unwrap_or(DVec3::Y);
            links.push((ia, ib, p.contact(pa[0].at, n)));
        });
        None
    } else {
        overlap((ra, ba, &pa), (rb, bb, &pb)).map(|c| (0, 0, c))
    };
    for (ia, ib, (point, n, bias)) in base.into_iter().chain(links) {
        let sa = a.part_site(oa, ia, point);
        let sb = b.part_site(ob, ib, point);
        let mut site = sa.physical;
        site.velocity -= n * bias;
        let impulse = Exchange::stop(site, sb.physical, n, 0.5).impulse;
        if impulse != DVec3::ZERO {
            a.pair_push(sa, impulse);
            b.pair_push(sb, -impulse);
        }
    }
}

/// Active walkers already exchange impulses with every loose link via
/// ContactBridge. For every other pair with at least one articulated body,
/// keep the contact patch per *link*. A distant fragment must never kick
/// the torso through a stale rigid transform.
pub(super) fn exchange_fallen(
    actors: &mut [Actor],
    flyer: &mut Option<Flyer>,
    koi: &mut Option<fish::Koi>,
    wild: &mut wildlife::Wildlife,
) -> bool {
    if actors.len() < 2 || !actors.iter().any(|a| a.damage.active()) {
        return false;
    }
    let mut spans = [None; wildlife::MAX_ACTORS];
    for (slot, a) in spans.iter_mut().zip(actors.iter()) {
        let (lo, hi) = if let Some(span) = a.damage.span() {
            span
        } else {
            let p = match a.owner {
                Owner::Walker(_) => continue,
                Owner::Flock(i) => wild.bird(i).body().at,
                Owner::School(i) => wild.fish(i).body().at,
                Owner::Flyer => flyer.as_ref().unwrap().bird.body().at,
                Owner::Koi => koi.as_ref().unwrap().swimmer.body().at,
            };
            (p, p)
        };
        let pad = DVec3::splat(a.bounds.reach);
        *slot = Some((lo - pad, hi + pad));
    }
    let mut contacts = Vec::new();
    let mut reply = false;
    for i in 0..actors.len() {
        let Some((lo, hi)) = spans[i] else { continue };
        let (left, right) = actors.split_at_mut(i + 1);
        for (other, span) in right.iter_mut().zip(&spans[i + 1..]) {
            let Some(&(min, max)) = span.as_ref() else {
                continue;
            };
            if !lo.cmple(max).all() || !min.cmple(hi).all() {
                continue;
            }
            let (a, b) = if left[i].damage.active() {
                (&mut left[i], other)
            } else if other.damage.active() {
                (other, &mut left[i])
            } else {
                continue;
            };
            let (ra, ba, pa) = shape(a, flyer, koi, wild);
            let (rb, bb, pb) = shape(b, flyer, koi, wild);
            patches((ra, ba, &pa), (rb, bb, &pb), |ia, ib, p| {
                let n = (pa[ia].at - pb[ib].at).try_normalize().unwrap_or(DVec3::Y);
                contacts.push((ia, ib, p.contact(pa[0].at, n)));
            });
            for (ia, ib, (point, n, bias)) in contacts.drain(..) {
                let mut site = a.damage.site(ia, point).unwrap();
                let target = b.damage.site(ib, point).unwrap_or_else(|| match b.owner {
                    Owner::Flyer => contact::airborne(&flyer.as_ref().unwrap().bird, point),
                    Owner::Koi => contact::submerged(&koi.as_ref().unwrap().swimmer, point),
                    Owner::Flock(i) => contact::airborne(wild.bird(i), point),
                    Owner::School(i) => contact::submerged(wild.fish(i), point),
                    Owner::Walker(_) => unreachable!(),
                });
                site.velocity -= n * bias;
                let j = Exchange::stop(site, target, n, 0.5).impulse;
                if j == DVec3::ZERO {
                    continue;
                }
                reply = true;
                a.damage.push(ia, point, j);
                if b.damage.push(ib, point, -j) {
                    continue;
                }
                match b.owner {
                    Owner::Flyer => {
                        let f = flyer.as_mut().unwrap();
                        f.bird.push(-j);
                        f.alert = 0.45;
                    }
                    Owner::Koi => koi.as_mut().unwrap().push(point, -j),
                    Owner::Flock(_) | Owner::School(_) => wild.push(b.owner, point, -j),
                    Owner::Walker(_) => unreachable!(),
                }
            }
        }
    }
    reply
}
