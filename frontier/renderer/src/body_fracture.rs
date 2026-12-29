//! A rigid body keeps its original native frame while the player targets or
//! cracks it. Split geometry can be prepared independently of its current pose.
use super::*;
use crate::pickaxe::{Lattice, Motion, Rgb, Voxel};
use frontier_world::RayHit;
use std::{
    collections::VecDeque,
    thread::{self, JoinHandle},
};

#[path = "body_carve.rs"]
mod carve;
pub(crate) use carve::Carve;
#[path = "body_sphere.rs"]
mod sphere;
pub(crate) use sphere::Receipt as VolumeReceipt;

const AXES: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

fn key(a: IVec3, b: IVec3) -> [IVec3; 2] {
    if (b - a).element_sum() < 0 {
        [b, a]
    } else {
        [a, b]
    }
}
fn cell(p: IVec3) -> Cell {
    Cell {
        x: i64::from(p.x),
        y: i64::from(p.y),
        z: i64::from(p.z),
    }
}
pub(crate) fn coord(p: Cell) -> IVec3 {
    IVec3::new(p.x as i32, p.y as i32, p.z as i32)
}

impl FallingBody {
    pub(super) fn word(&self, p: IVec3) -> u32 {
        self.bricks
            .get(&(p >> 4))
            .map_or(0, |&i| self.grids.grid[i].sample(p, &self.grids.cells))
    }

    pub(crate) fn face_pose(&self, p: Cell) -> (DVec3, Quat) {
        let (origin, rotation) = self.model_pose();
        (
            origin + (rotation * (coord(p).as_vec3() * voxel_size() as f32)).as_dvec3(),
            rotation,
        )
    }

    pub(crate) fn within(&self, point: DVec3, reach: f64) -> bool {
        point.distance_squared(self.center) <= (reach + f64::from(self.radius)).powi(2)
    }

    pub(crate) fn overlaps_voxel(&self, cell: Cell) -> bool {
        let center = DVec3::from_array(cell.center_m());
        self.within(center, voxel_size()) && self.lattice_overlap(
            Pose { center, orientation: Quat::IDENTITY },
            voxel_size() as f32,
            std::iter::once(Vec3::ZERO),
        ).is_some()
    }

    pub(crate) fn ray(&self, eye: DVec3, dir: Vec3, limit: f64) -> Option<RayHit> {
        if !self.within(eye, limit) { return None; }
        let (origin, rotation) = self.model_pose();
        let inv = rotation.conjugate();
        let local = (inv * (eye - origin).as_vec3()).as_dvec3() + DVec3::splat(voxel_size() * 0.5);
        frontier_world::raycast_cells(
            local.to_array(),
            (inv * dir).as_dvec3().to_array(),
            limit,
            |c| self.local_material(c),
        )
    }

    pub(crate) fn world_velocity(&self, point: DVec3) -> Vec3 {
        self.velocity + self.angular.cross((point - self.center).as_vec3())
    }

    pub(crate) fn terrain_columns(&self) -> (Cell,i64,i64) {
        let (origin,rotation)=self.model_pose();
        debug_assert_eq!(rotation,Quat::IDENTITY);
        let base=Cell::from_meters(origin.to_array());
        let [center,half]=self.local_box;
        let mid=base.x + ((self.center_local.x + center.x) / voxel_size() as f32).round() as i64;
        let reach=(half.x / voxel_size() as f32).ceil() as i64;
        (base,mid-reach,mid+reach)
    }

    pub(crate) fn inherit_face(&mut self, ends:[Cell;2]) {
        Arc::make_mut(&mut self.cracks).insert(key(coord(ends[0]),coord(ends[1])));
    }

    pub(crate) fn cracked(&self, at: Cell) -> bool {
        let p = coord(at);
        AXES.iter().any(|&d| self.cracks.contains(&key(p, p + d)))
    }

    // Include both translation and spin in the relative contact velocity.
    // A loose chip can accelerate much more easily than an anchored wall.
    pub(crate) fn pick_response(&self, point: DVec3, impulse: Vec3) -> Vec3 {
        let r = (point - self.center).as_vec3();
        let spin = self.inertia.inverse_world(self.rotation, r.cross(impulse));
        (impulse + spin.cross(r)) / self.mass
    }

    /// Keep the instrument's same swept, rotated cube test in the body's
    /// local frame. Returned normal and point are in the stroke anchor frame.
    pub(crate) fn sweep_pick(
        &self,
        motion: Motion,
        anchor: DVec3,
        tool: &Lattice,
        mut limit: f32,
    ) -> Option<(usize, Cell, f32, Vec3, Vec3)> {
        let (pivot, rotation) = self.model_pose();
        let inv = rotation.conjugate();
        let grip = anchor + motion.start.position.as_dvec3();
        let local_motion = Motion {
            start: pickaxe::Pose {
                position: inv * (grip - pivot).as_vec3(),
                rotation: inv * motion.start.rotation,
            },
            linear: inv * (motion.linear - self.world_velocity(grip)),
            angular: inv * (motion.angular - self.angular),
        };
        let edge = voxel_size() as f32;
        let half = glam::Mat3::from_quat(local_motion.start.rotation).abs()
            * Vec3::splat(pickaxe::EDGE * 0.5)
            + Vec3::splat(edge * 0.5);
        // A nearby spinning chip can have very high relative speed at
        // the grip. Only its occupied grid bounds can contain a target.
        let [offset, radius] = self.local_box;
        let middle = self.center_local + offset;
        let first = ((middle - radius) / edge).floor().as_ivec3();
        let last = ((middle + radius) / edge).ceil().as_ivec3();
        let mut nearest = None;
        for (moving, local) in tool.surface_cells() {
            let origin = local_motion.start.transform(local);
            let extent = half + Vec3::splat(local_motion.speed_bound(local) * limit + 0.0003);
            let lo = ((origin - extent) / edge).ceil().as_ivec3().max(first);
            let hi = ((origin + extent) / edge).floor().as_ivec3().min(last);
            for x in lo.x..=hi.x {
                for z in lo.z..=hi.z {
                    for y in lo.y..=hi.y {
                        let at = IVec3::new(x, y, z);
                        if !Material::ALL[(self.word(at) >> 24) as usize].is_blocking() {
                            continue;
                        }
                        if let Some((t, n, p)) = pickaxe::sweep_cube_scaled(
                            local_motion,
                            local,
                            at.as_vec3() * edge,
                            Quat::IDENTITY,
                            limit,
                            edge,
                        ) {
                            let predicted = Quat::from_scaled_axis(self.angular * t) * rotation;
                            let hit = self.center
                                + (self.velocity * t).as_dvec3()
                                + (predicted * (p - self.center_local)).as_dvec3();
                            nearest = Some((
                                moving,
                                cell(at),
                                t,
                                predicted * n,
                                (hit - anchor).as_vec3(),
                            ));
                            limit = t;
                        }
                    }
                }
            }
        }
        nearest
    }

    pub(crate) fn strike(
        &mut self,
        at: Cell,
        point: DVec3,
        impulse: Vec3,
        work: &mut f32,
        patch: i32,
        duration: f32,
        pick: bool,
    ) -> (bool, usize, f32) {
        let faces = self.cracks.len();
        let (center, rotation) = self.face_pose(at);
        let inverse = rotation.conjugate();
        let separated = self.propagate_contact(
            at,
            inverse * (point - center).as_vec3(),
            inverse * impulse / duration,
            work,
            patch,
            pick,
        );
        let after_bonds = *work;
        // The unspent impact can accelerate a free piece even when a bond
        // is too strong to fracture. Bound the impulse by its kinetic energy.
        let torque = (point - self.center).as_vec3().cross(impulse);
        let angular = self.inertia.inverse_world(self.rotation, torque);
        let energy = (impulse.length_squared() + torque.dot(angular)) / (2. * self.mass);
        // Include the velocity at contact. Ignoring this cross term can
        // repeatedly add energy to a chip already moving with the point.
        let linear = impulse.dot(self.world_velocity(point));
        let fraction = if energy + linear <= *work {
            1.
        } else {
            let root = (linear * linear + 4. * energy * *work).sqrt();
            if linear > 0. {
                2. * *work / (root + linear)
            } else {
                (root - linear) / (2. * energy)
            }
        };
        if fraction > 0. && impulse.length_squared() > 1e-10 {
            self.velocity += impulse * (fraction / self.mass);
            self.angular += angular * (fraction / self.mass);
            self.resting = false;
            self.anchors.clear();
            *work = (*work - (linear + energy * fraction) * fraction).max(0.);
        }
        (separated, self.cracks.len() - faces, after_bonds)
    }

    pub(super) fn propagate_impact(
        &mut self,
        at: Cell,
        offset: Vec3,
        load: Vec3,
        work: &mut f32,
        patch: i32,
    ) -> bool {
        self.propagate_contact(at, offset, load, work, patch, false)
    }

    fn propagate_contact(
        &mut self,
        at: Cell,
        offset: Vec3,
        load: Vec3,
        work: &mut f32,
        patch: i32,
        pick: bool,
    ) -> bool {
        let root = coord(at);
        let mut voxels = Vec::new();
        // Include only cells connected to the struck solid within the local
        // patch. Do not transmit force through a previously broken face.
        let mut queue = vec![root];
        let mut seen = HashSet::from([root]);
        while let Some(p) = queue.pop() {
            let word = self.word(p);
            if !Material::ALL[(word >> 24) as usize].is_blocking() {
                continue;
            }
            let local = p - root;
            let mut pinned = false;
            for d in AXES {
                let n = p + d;
                if self.cracks.contains(&key(p, n)) {
                    continue;
                }
                if (n - root).abs().max_element() > patch {
                    pinned |= Material::ALL[(self.word(n) >> 24) as usize].is_blocking();
                } else if seen.insert(n) {
                    queue.push(n);
                }
            }
            voxels.push(Voxel {
                cell: local,
                pinned,
                color: Rgb([word as u8, (word >> 8) as u8, (word >> 16) as u8]),
            });
        }
        if voxels.is_empty() {
            return false;
        }
        // The surrounding mass supplies the reaction. On a small free piece
        // use the most distant occupied cell as the local load reference.
        if voxels.len() > 1 && !voxels.iter().any(|v| v.pinned) {
            voxels
                .iter_mut()
                .max_by_key(|v| v.cell.length_squared())
                .unwrap()
                .pinned = true;
        }
        let mut lattice = Lattice::new(voxels);
        lattice.apply_cracks(|[a, b]| self.cracks.contains(&key(root + a, root + b)));
        let i = lattice.index(IVec3::ZERO).unwrap();
        let result = if pick {
            lattice.fracture_pick(i, offset, load, work, voxel_size() as f32)
        } else {
            lattice.fracture_scaled(i, offset, load, work, voxel_size() as f32)
        };
        if result.severed.is_empty() {
            return false;
        }
        let severed: Vec<_> = result
            .severed
            .iter()
            .map(|&[a, b]| key(a + root, b + root))
            .collect();
        Arc::make_mut(&mut self.cracks).extend(severed.iter().copied());
        // If every newly broken edge can still go around the crack using
        // nearby load-bearing faces, the complete body stays connected.
        severed.into_iter().any(|[a, b]| !self.local_bridge(a, b))
    }

    fn local_bridge(&self, a: IVec3, b: IVec3) -> bool {
        let mut seen = HashSet::from([a]);
        let mut queue = vec![a];
        while let Some(p) = queue.pop() {
            for d in AXES {
                let n = p + d;
                if (n - a).abs().max_element() > 2
                    || self.cracks.contains(&key(p, n))
                    || !seen.insert(n)
                {
                    continue;
                }
                if !Material::ALL[(self.word(n) >> 24) as usize].is_blocking() {
                    continue;
                }
                if n == b {
                    return true;
                }
                queue.push(n);
            }
        }
        false
    }
}

// Built lazily only for loose foliage islands. Preserve traversal order
// as the tie breaker, including equal distances across the split plane.
#[derive(Clone, Copy)]
struct Limb {
    position: IVec3,
    order: usize,
    label: u32,
}

impl Limb {
    fn partition(points: &mut [Self], axis: usize) {
        if points.len() <= 16 {
            return;
        }
        let (left, _, right) = points.select_nth_unstable_by_key(points.len()/2, |p| p.position[axis]);
        Self::partition(left, (axis+1)%3);
        Self::partition(right, (axis+1)%3);
    }

    fn nearest(points: &[Self], p: IVec3, axis: usize, best: &mut (i64,usize,u32)) {
        let cost = |q: &Self| ((q.position.as_i64vec3()-p.as_i64vec3()).length_squared(),q.order,q.label);
        if points.len() <= 16 {
            for q in points { *best = (*best).min(cost(q)); }
            return;
        }
        let (left, tail) = points.split_at(points.len()/2);
        let (split, right) = tail.split_first().unwrap();
        *best = (*best).min(cost(split));
        let d = i64::from(p[axis]) - i64::from(split.position[axis]);
        let (near, far) = if d < 0 { (left,right) } else { (right,left) };
        Self::nearest(near,p,(axis+1)%3,best);
        if d*d <= best.0 { Self::nearest(far,p,(axis+1)%3,best); }
    }
}

#[test]
fn loose_foliage_preserves_exact_nearest_limb_and_ties() {
    let limbs: Vec<_> = (0..513).map(|i| Limb {
        position: IVec3::new((i*7%17) as i32, (i%13) as i32, (i%5) as i32)*2,
        order:i, label:i as u32+1,
    }).collect();
    let mut partitioned = limbs.clone();
    Limb::partition(&mut partitioned,0);
    for i in -60..420 {
        let p = IVec3::new(i%35,i%29,i%11);
        let mut best = (i64::MAX,usize::MAX,0);
        Limb::nearest(&partitioned,p,0,&mut best);
        assert_eq!(best.2, limbs.iter().min_by_key(|l| (l.position-p).length_squared()).unwrap().label);
    }
}

struct Source {
    stone: Option<Arc<[rock_runs::Span]>>,
    grids: Arc<Grids>,
    bricks: Arc<HashMap<IVec3, usize>>,
    cracks: Arc<HashSet<[IVec3; 2]>>,
    direction: Vec3,
}

impl Source {
    fn read(body: &FallingBody) -> Self {
        Self {
            stone: body.stone.clone(),
            grids: body.grids.clone(),
            bricks: body.bricks.clone(),
            cracks: body.cracks.clone(),
            direction: body.direction,
        }
    }
    fn address(&self, p: IVec3) -> Option<usize> {
        self.grids.grid[*self.bricks.get(&(p >> 4))?].address(p)
    }
    fn edges(&self, p: IVec3) -> impl Iterator<Item = (IVec3, usize)> + '_ {
        AXES.into_iter().filter_map(move |d| {
            let n = p + d;
            self.address(n)
                .filter(|&i| self.grids.cells[i] != 0 && !self.cracks.contains(&key(p, n)))
                .map(|i| (n, i))
        })
    }
    fn prepare(&self, joint: Option<rock_runs::Joint>) -> Prepared {
        let priced = joint.and_then(|j|j.price(self.stone.as_deref()?,&self.cracks));
        let mut pieces = self.split(priced);
        FallingBody::share_payloads(&mut pieces);
        Prepared { pieces, joint:priced, exports: Vec::new() }
    }

    fn split(&self, joint: Option<rock_runs::Joint>) -> Vec<FallingBody> {
        self.rebuild(joint, None)
    }

    fn rebuild(
        &self, joint: Option<rock_runs::Joint>, removed: Option<&HashSet<IVec3>>,
    ) -> Vec<FallingBody> {
        if let Some(spans) = &self.stone {
            if let Some(cut) = removed {
                return rock_runs::carve(spans, &self.cracks, self.direction, cut);
            }
            return rock_runs::split(spans, &self.cracks, self.direction, joint);
        }
        let mut occupied = Vec::new();
        for g in &self.grids.grid {
            let (lo, [sx, sy, sz, offset]) = g.block();
            for z in 0..sz {
                for y in 0..sy {
                    for x in 0..sx {
                        let i = (offset + x + sx * (y + sy * z)) as usize;
                        if self.grids.cells[i] != 0 {
                            let p = lo + IVec3::new(x as i32, y as i32, z as i32);
                            if !removed.is_some_and(|cut| cut.contains(&p)) {
                                occupied.push((p, i));
                            }
                        }
                    }
                }
            }
        }
        if occupied.is_empty() { return Vec::new(); }
        let mut labels = vec![0u32; self.grids.cells.len()];
        let mut components = 0;
        let mut queue = Vec::new();
        let blocks = |i: usize| Material::ALL[(self.grids.cells[i] >> 24) as usize].is_blocking();
        // Leaves follow neighboring wood, never joining two pieces of wood
        // across a severed limb. Unattached leaf clusters remain whole bodies.
        let mut propagated = VecDeque::new();
        let mut solid_components = 0;
        let mut limbs = None;
        for solids in [true, false] {
            if !solids {
                // A generated crown contains twigs touching only on edges or
                // through foliage. A remote crack cannot sever those twigs.
                // Only components incident to an actually cut bond can be
                // new structural pieces. Keep the original trunk as owner of
                // uncut islands, retaining every cell and its native color.
                if components > 1
                    && occupied.iter().all(|&(_, i)| {
                        matches!(
                            Material::ALL[(self.grids.cells[i] >> 24) as usize],
                            Material::Wood | Material::Leaf | Material::Flower
                        )
                    })
                {
                    let mut sizes = vec![0usize; components as usize + 1];
                    for &(_, i) in &occupied {
                        sizes[labels[i] as usize] += 1;
                    }
                    let trunk = (1..=components as usize).max_by_key(|&n| sizes[n]).unwrap();
                    let mut owners = vec![0; sizes.len()];
                    owners[trunk] = 1;
                    for &[a, b] in self.cracks.iter() {
                        let (Some(i), Some(j)) = (self.address(a), self.address(b)) else { continue };
                        if labels[i] != 0 && labels[j] != 0 && labels[i] != labels[j] {
                            owners[labels[i] as usize] = 1;
                            owners[labels[j] as usize] = 1;
                        }
                    }
                    // A bore may remove both endpoints of an earlier
                    // crack. Keep the components adjacent to the new cut
                    // distinct, but unrelated crown islands on the trunk.
                    if let Some(removed) = removed {
                        for &p in removed {
                            for n in AXES.map(|dir| p + dir) {
                                // Zero is the unlabelled foliage sentinel.
                                // Marking it would reassign every leaf to
                                // the first fragment before propagation.
                                if let Some(i) = self.address(n).filter(|&i| labels[i] != 0) {
                                    owners[labels[i] as usize] = 1;
                                }
                            }
                        }
                    }
                    components = 0;
                    for owner in &mut owners[1..] {
                        if *owner != 0 {
                            components += 1;
                            *owner = components;
                        }
                    }
                    if components == 1 && removed.is_none() {
                        return Vec::new();
                    }
                    let parent = owners[trunk];
                    for owner in &mut owners[1..] {
                        if *owner == 0 {
                            *owner = parent;
                        }
                    }
                    for &(_, i) in &occupied {
                        labels[i] = owners[labels[i] as usize];
                    }
                    for (_, label) in &mut propagated {
                        *label = owners[*label as usize];
                    }
                }
                solid_components = components;
                if solid_components == 1 && removed.is_none() {
                    return Vec::new();
                }
                while let Some((p, label)) = propagated.pop_front() {
                    for (n, j) in self.edges(p) {
                        if labels[j] == 0 && !blocks(j) && !removed.is_some_and(|set| set.contains(&n)) {
                            labels[j] = label;
                            propagated.push_back((n, label));
                        }
                    }
                }
            }
            for &(p, i) in &occupied {
                if labels[i] != 0 || blocks(i) != solids {
                    continue;
                }
                // A mature crown can include authored islands without a
                // touching leaf face. Keep each such island on its nearest
                // structural limb when that limb and the trunk separate.
                let label = if !solids && solid_components > 0 {
                    let points = limbs.get_or_insert_with(|| {
                        let mut points: Vec<_> = occupied.iter().enumerate()
                            .filter(|(_,(_,j))| blocks(*j))
                            .map(|(order,&(position,j))| Limb {position, order, label:labels[j]})
                            .collect();
                        Limb::partition(&mut points,0);
                        points
                    });
                    let mut best = (i64::MAX,usize::MAX,0);
                    Limb::nearest(points,p,0,&mut best);
                    best.2
                } else {
                    components += 1;
                    components
                };
                labels[i] = label;
                queue.push(p);
                while let Some(p) = queue.pop() {
                    let mut seed = false;
                    for (n, j) in self.edges(p) {
                        if labels[j] != 0 || removed.is_some_and(|set| set.contains(&n)) {
                            continue;
                        }
                        if blocks(j) == solids {
                            labels[j] = label;
                            queue.push(n);
                        } else if solids {
                            seed = true;
                        }
                    }
                    if seed { propagated.push_back((p,label)); }
                }
            }
        }
        if components < 2 && removed.is_none() {
            return Vec::new();
        }
        let mut voxels = vec![Vec::new(); components as usize];
        for (p, i) in occupied {
            let word = self.grids.cells[i];
            static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
            let table = LINEAR.get_or_init(|| std::array::from_fn(|n| {
                let c = n as f32 / 255.;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            }));
            let color = [word as u8, (word >> 8) as u8, (word >> 16) as u8]
                .map(|n| table[n as usize]);
            voxels[labels[i] as usize - 1].push(PlantVoxel {
                cell: cell(p),
                material: Material::ALL[(word >> 24) as usize],
                color,
            });
        }
        let mut pieces: Vec<_> = voxels
            .into_iter()
            .map(|voxels| {
                FallingBody::build(
                    DetachedVoxelBody {
                        pivot: Cell::default(),
                        voxels,
                        module: None,
                    },
                    Vec3::ZERO,
                    0,
                    Some(self.direction),
                )
            })
            .collect();
        for &[a, b] in self.cracks.iter() {
            let (Some(i), Some(j)) = (self.address(a), self.address(b)) else {
                continue;
            };
            if labels[i] != 0 && labels[i] == labels[j] {
                Arc::make_mut(&mut pieces[labels[i] as usize - 1].cracks).insert([a, b]);
            }
        }
        pieces
    }
}

struct Prepared {
    exports: Vec<[u64; Material::ALL.len()]>,
    pieces: Vec<FallingBody>,
    joint: Option<rock_runs::Joint>,
}

struct Pending {
    cut_count: usize,
    joint: Option<rock_runs::Joint>,
    id: u64,
    cracks: Arc<HashSet<[IVec3; 2]>>,
    worker: JoinHandle<Prepared>,
}

#[derive(Default)]
pub(crate) struct Fractures {
    pub(crate) ledger: super::impact::CollisionLedger,
    pending: VecDeque<(u64, Option<rock_runs::Joint>)>,
    worker: Option<Pending>,
    volumes: HashMap<u64, Vec<sphere::Volume>>,
}

impl Fractures {
    pub(crate) fn active(&self) -> bool {
        self.worker.is_some() || !self.pending.is_empty()
    }

    pub(crate) fn enqueue(&mut self, id: u64) {
        self.queue_contact(id, None);
    }
    pub(super) fn queue_contact(&mut self, id: u64, joint: Option<rock_runs::Joint>) {
        if let Some((_, queued)) = self.pending.iter_mut().find(|(old, _)| *old == id) {
            if joint.is_some_and(|j| queued.is_none_or(|q| j.work > q.work)) {
                *queued = joint;
            }
        } else {
            self.pending.push_back((id, joint));
        }
    }

    pub(crate) fn request(&mut self, id: u64, bodies: &mut Vec<FallingBody>) -> bool {
        self.enqueue(id);
        self.drive(bodies, false)
    }

    pub(crate) fn finish(&mut self, bodies: &mut Vec<FallingBody>) {
        while self.worker.is_some() || !self.pending.is_empty() {
            self.drive(bodies, true);
        }
    }

    pub(crate) fn drive(&mut self, bodies: &mut Vec<FallingBody>, wait: bool) -> bool {
        let mut changed = false;
        if self
            .worker
            .as_ref()
            .is_some_and(|j| wait || j.worker.is_finished())
        {
            let job = self.worker.take().unwrap();
            if let Some(i) = bodies.iter().position(|b| b.id == job.id) {
                let prepared = job
                    .worker
                    .join()
                    .unwrap_or_else(|_| Source::read(&bodies[i]).prepare_with_volumes(
                        job.joint, self.volumes.get(&job.id).map_or(&[], Vec::as_slice),
                    ));
                // A later stronger fault may arrive with no new local cracks.
                // Never consume the parent under that pending transaction.
                let superseded = self.pending.iter().any(|(id, joint)| {
                    *id == job.id && joint.is_some_and(|j|job.joint.is_none_or(|q|j.work>q.work))
                });
                let same_cuts = job.cut_count == self.volumes.get(&job.id).map_or(0, Vec::len);
                if same_cuts && !superseded && Arc::ptr_eq(&job.cracks, &bodies[i].cracks) {
                    changed |= self.install(bodies, i, prepared);
                } else {
                    self.queue_contact(job.id, job.joint);
                }
            } else {
                self.volumes.remove(&job.id);
            }
        }
        while self.worker.is_none() {
            let Some((id, joint)) = self.pending.pop_front() else {
                break;
            };
            let Some(i) = bodies.iter().position(|b| b.id == id) else {
                self.volumes.remove(&id);
                continue;
            };
            let source = Source::read(&bodies[i]);
            let cuts: &[sphere::Volume] = self.volumes.get(&id).map_or(&[], Vec::as_slice);
            if (source.stone.is_none() && source.grids.cells.len() <= 2048) || wait {
                let prepared = source.prepare_with_volumes(joint, cuts);
                changed |= self.install(bodies, i, prepared);
            } else {
                let cracks = source.cracks.clone();
                let cut_count = cuts.len();
                let work = cuts.to_vec();
                match thread::Builder::new()
                    .name("frontier-fracture-body".into())
                    .spawn(move || source.prepare_with_volumes(joint, &work))
                {
                    Ok(worker) => {
                        self.worker = Some(Pending {
                            cut_count,
                            id,
                            joint,
                            cracks,
                            worker,
                        })
                    }
                    Err(_) => {
                        let prepared = Source::read(&bodies[i]).prepare_with_volumes(joint, cuts);
                        changed |= self.install(bodies, i, prepared)
                    }
                }
            }
        }
        changed
    }

    // Equal and opposite impulses along the line joining the two large
    // fragments preserve linear and angular momentum. Ignore minor spalls.
    fn separate(pieces: &mut [FallingBody], mass: f32, surplus: f32) -> f64 {
        if pieces.len() < 2 || surplus <= 0. || !surplus.is_finite() {
            return 0.;
        }
        let mut a = 0;
        let mut b = 1;
        if pieces[b].mass > pieces[a].mass {
            std::mem::swap(&mut a, &mut b);
        }
        for i in 2..pieces.len() {
            if pieces[i].mass > pieces[a].mass {
                b = a;
                a = i;
            } else if pieces[i].mass > pieces[b].mass {
                b = i;
            }
        }
        if pieces[b].mass < mass * 0.05 {
            return 0.;
        }
        let Some(axis) = (pieces[a].center - pieces[b].center).try_normalize() else {
            return 0.;
        };
        let reduced = 1. / (1. / f64::from(pieces[a].mass) + 1. / f64::from(pieces[b].mass));
        let speed = (pieces[a].velocity - pieces[b].velocity).as_dvec3().dot(axis);
        // Delta kinetic energy = J * speed + J² / (2 * reduced mass).
        // Return six percent of the mover's remaining dissipated work.
        let energy = f64::from(surplus) * 0.06;
        let impulse = axis * (reduced * ((speed * speed + 2. * energy / reduced).sqrt() - speed));
        for (i, sign) in [(a, 1.), (b, -1.)] {
            let body = &mut pieces[i];
            body.velocity += (impulse * (sign / f64::from(body.mass))).as_vec3();
        }
        energy
    }

    fn install(
        &mut self,
        bodies: &mut Vec<FallingBody>,
        index: usize,
        prepared: Prepared,
    ) -> bool {
        let Prepared {mut pieces, joint, exports}=prepared;
        let cut = !exports.is_empty();
        let parent = &bodies[index];
        if let Some(volumes) = self.volumes.remove(&parent.id) {
            for (volume, counts) in volumes.into_iter().zip(exports) {
                volume.receipt.record(counts);
            }
        }
        if pieces.is_empty() {
            // A fracture with no children kept one connected owner. A cut
            // with positive exports and no children consumed the whole owner.
            if cut { bodies.remove(index); }
            return cut;
        }
        carve::inherit_motion(parent, &mut pieces);
        let mut recoil = 0.;
        if let Some(joint) = joint {
            self.ledger.joint_j += joint.cost;
            if crate::flags::enabled("FRONTIER_JOINT_RECOIL", false) {
                recoil = Self::separate(&mut pieces, parent.mass, (f64::from(joint.work)-joint.cost) as f32);
                self.ledger.recoil_j += recoil;
            }
        }
        // A direct volume export carries its share of mass and motion out
        // of the simulation. Only an ordinary split is a closed system.
        if !cut { self.ledger.split(parent, &pieces, recoil); }
        let mut iter = pieces.into_iter();
        bodies[index] = iter.next().unwrap();
        bodies.extend(iter);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mining::Mining;
    use std::time::{Duration, Instant};

    fn rod(n: i32, base: Cell, material: Material) -> FallingBody {
        FallingBody::new(
            DetachedVoxelBody {
                pivot: base,
                module: None,
                voxels: (0..n)
                    .map(|x| PlantVoxel {
                        cell: Cell {
                            x: base.x + i64::from(x),
                            ..base
                        },
                        material,
                        color: material.color(),
                    })
                    .collect(),
            },
            Vec3::ZERO,
            7,
        )
    }
    #[test]
    fn a_real_cut_does_not_release_distant_unconnected_twigs() {
        let voxels = [0, 1, 2, 3, 4, 7, 11, 17]
            .into_iter()
            .map(|x| PlantVoxel {
                cell: Cell {
                    x,
                    ..Cell::default()
                },
                material: Material::Wood,
                color: Material::Wood.color(),
            })
            .collect();
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        let original = geometry(std::slice::from_ref(&body));
        let cut = [IVec3::X * 2, IVec3::X * 3];
        Arc::make_mut(&mut body.cracks).insert(cut);
        let parts = Source::read(&body).split(None);
        assert_eq!(parts.len(), 2);
        assert_eq!(geometry(&parts), original);
    }

    #[test]
    fn adjacent_cuts_leave_each_crown_on_its_own_limb_through_checkpoint() {
        let voxel = |p, material: Material| PlantVoxel {
            cell: cell(p),
            color: material.color(),
            material,
        };
        let body = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels: (-3i32..=3)
                    .map(|x| voxel(IVec3::X * x, if x.abs() == 3 { Material::Leaf } else { Material::Wood }))
                    .chain([voxel(IVec3::Y, Material::Leaf)])
                    .collect(),
            },
            Vec3::ZERO,
            7,
        );
        // The first cut borders a leaf. The second also borders a
        // removed neighbour. Neither zero label is a solid component.
        for removed in [HashSet::from([IVec3::ZERO]), HashSet::from([IVec3::ZERO, IVec3::X])] {
            let pieces = Source::read(&body).rebuild(None, Some(&removed));
            let mut bytes = Vec::new();
            checkpoint::write(&mut bytes, &pieces, std::iter::empty());
            let (saved, tail) = checkpoint::read(&bytes).unwrap();
            assert!(tail.is_empty());
            for parts in [&pieces, &saved.bodies] {
                assert_eq!(parts.len(), 2);
                assert_eq!(parts.iter().map(FallingBody::native_cells).sum::<usize>(), 8 - removed.len());
                for axis in [IVec3::NEG_X, IVec3::X] {
                    let limb = parts.iter().find(|b| b.word(axis * 2) != 0).unwrap();
                    assert_eq!(limb.word(axis * 3), body.word(axis * 3));
                    assert_eq!(limb.word(-axis * 3), 0);
                }
            }
        }
    }

    #[test]
    fn repeated_contact_cannot_charge_a_severed_face_twice() {
        let mut pair = rod(2, Cell::default(), Material::Stone);
        let load = Vec3::Y * 1_000_000.;
        let mut work = 100.;
        assert!(pair.propagate_impact(Cell::default(), Vec3::ZERO, load, &mut work, 2));
        assert!(work > 0. && work < 100.);
        assert_eq!(pair.cracks.len(), 1);
        // Repeat before the fracture worker has installed the children.
        let after = work;
        assert!(!pair.propagate_impact(Cell::default(), Vec3::ZERO, load, &mut work, 2));
        assert_eq!(work, after);
        assert_eq!(pair.cracks.len(), 1);
    }

    #[test]
    fn moving_chip_cannot_gain_more_than_the_strike_budget() {
        let mut chip = rod(1, Cell::default(), Material::Stone);
        chip.velocity = Vec3::X * 4.;
        let before = chip.kinetic_energy();
        let mut work = 0.1;
        let push = Vec3::X * 10.;
        let point = chip.center;
        assert!(chip.pick_response(point, push).x > 0.);
        chip.strike(Cell::default(), point, push, &mut work, 3, pickaxe::IMPACT_DURATION, true);
        let gain = chip.kinetic_energy() - before;
        assert!(gain > 0. && gain + work <= 0.10001, "gain {gain} work {work}");
    }

    #[test]
    fn joint_recoil_balances_momentum_and_charges_only_remaining_work() {
        let mut pieces = [2, 16, 24].map(|n| rod(n, Cell::default(), Material::Stone));
        let mass = pieces.iter().map(|p| p.mass).sum::<f32>();
        for (i, p) in pieces.iter_mut().enumerate() {
            p.center = DVec3::new(i as f64, 3., 2. * i as f64);
            p.velocity = Vec3::new(i as f32, 2., -0.1);
        }
        let totals = |bodies: &[FallingBody]| {
            let mut linear = DVec3::ZERO;
            let mut angular = DVec3::ZERO;
            let mut energy = 0.;
            for p in bodies {
                let v = p.velocity.as_dvec3();
                let momentum = v * f64::from(p.mass);
                linear += momentum;
                angular += p.center.cross(momentum);
                energy += 0.5 * momentum.dot(v);
            }
            (linear, angular, energy)
        };
        let (p, l, e) = totals(&pieces);
        let chip = pieces[0].velocity;
        let charged = Fractures::separate(&mut pieces, mass, 100.);
        let (q, j, k) = totals(&pieces);
        assert_eq!(chip, pieces[0].velocity);
        assert!((p - q).length() < 1e-5 && (l - j).length() < 1e-4);
        assert_eq!(charged, 6.);
        assert!((k - e - charged).abs() < 1e-5);
        assert_eq!(Fractures::separate(&mut pieces, mass, 0.), 0.);
        assert_eq!(totals(&pieces), (q, j, k));
    }

    fn geometry(bodies: &[FallingBody]) -> Vec<(IVec3, u32)> {
        let mut out = Vec::new();
        for b in bodies {
            for grid in &b.grids.grid {
                let (lo, [sx, sy, sz, off]) = grid.block();
                for x in 0..sx {
                    for y in 0..sy {
                        for z in 0..sz {
                            let w = b.grids.cells[(off + x + sx * (y + sy * z)) as usize];
                            if w != 0 {
                                out.push((lo + IVec3::new(x as i32, y as i32, z as i32), w));
                            }
                        }
                    }
                }
            }
        }
        out.sort_unstable_by_key(|p| p.0.to_array());
        out
    }

    #[test]
    fn actual_hand_and_pick_strike_rotated_voxels_with_world_occlusion() {
        for pick in [false, true] {
            let mut world = World::new(7);
            let base = Cell {
                x: -300,
                y: 900,
                z: -200,
            };
            let mut body = rod(32, base, Material::Snow);
            body.rotation = Quat::from_axis_angle(Vec3::Y.cross(body.direction), 0.45);
            if pick {
                // A terraced support holds this rotated bar while the beak makes its full arc.
                for x in (-2..5).chain(27..34) {
                    let top = Cell::from_meters(
                        (body.face_pose(Cell { x, y: 0, z: 0 }).0 - DVec3::Y * 0.065).to_array(),
                    );
                    for z in -2..=2 {
                        world.set(
                            Cell {
                                z: top.z + z,
                                ..top
                            },
                            Material::Stone,
                        );
                    }
                }
                for _ in 0..240 {
                    body.advance(&world, STEP);
                }
                assert!(body.resting);
            }
            let local = Cell { x: 16, y: 0, z: 0 };
            let (target, _) = body.face_pose(local);
            let eye = target + DVec3::Z * 1.28;
            let mut camera = Camera::fixture();
            camera.set_explicit_pose(Some(eye.to_array()), Some(target.to_array()));
            // Bury the remote half of the same body without exposing the
            // static soil through its near side. A closer wall takes the ray.
            for x in 0..3 {
                world.set(
                    Cell::from_meters(body.face_pose(Cell { x, ..local }).0.to_array()),
                    Material::Soil,
                );
            }
            let wall = Cell::from_meters((target + DVec3::Z * 0.7).to_array());
            world.set(wall, Material::Stone);
            let mut mining = Mining::new(pick);
            let original = geometry(std::slice::from_ref(&body));
            mining.detached.push(body);
            mining.advance(&mut world, camera, true, 0.);
            let now = Instant::now();
            let front = mining
                .overlay(&world, camera, 1., true, now)
                .outline
                .unwrap();
            world.set(wall, Material::Air);
            mining.advance(&mut world, camera, true, 0.);
            let rear = mining
                .overlay(&world, camera, 1., true, now)
                .outline
                .unwrap();
            assert_ne!(front, rear);
            assert!(
                (rear[0][1] - rear[1][1]).abs() > 0.003,
                "native face outline must turn with the body"
            );
            let revision = world.revision();
            mining.press(now);
            mining.release(&mut world, camera, now + Duration::from_millis(720));
            if pick {
                for _ in 0..60 {
                    mining.advance(&mut world, camera, true, 1. / 240.);
                    if mining.detached.len() > 1 {
                        break;
                    }
                }
            }
            assert!(
                mining.impacts >= 1,
                "pick={pick}, pitch={}, center {:?}",
                mining.detached[0].tilt(),
                mining.detached[0].center
            );
            assert!(
                mining.detached.len() > 1,
                "actual {} stroke must release an occupied piece",
                if pick { "pick" } else { "hand" }
            );
            assert_eq!(geometry(&mining.detached), original);
            assert_eq!(world.revision(), revision);
            assert!(mining.detached.iter().any(|b| b.velocity.length() > 0.1));
        }
    }

    #[test]
    fn cracked_save_then_a_second_cut_keeps_native_colors_and_parent_motion() {
        let base = Cell {
            x: 56,
            y: 700,
            z: -318,
        };
        let voxels = (0..4)
            .flat_map(|x| {
                (0..2).map(move |y| PlantVoxel {
                    cell: Cell {
                        x: base.x + x,
                        y: base.y + y,
                        z: base.z,
                    },
                    material: Material::Wood,
                    color: [0.05 + 0.02 * x as f32, 0.18, 0.037],
                })
            })
            .collect();
        let mut body = FallingBody::new(
            DetachedVoxelBody {
                pivot: base,
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        body.rotation = Quat::from_euler(glam::EulerRot::XYZ, 0.45, 0.8, 1.08);
        body.angular = Vec3::new(1.3, -0.7, 0.23);
        body.velocity = Vec3::new(3., -2., 1.);
        let crack = |y| [IVec3::new(1, y, 0), IVec3::new(2, y, 0)];
        Arc::make_mut(&mut body.cracks).insert(crack(0));
        let mut saved = Vec::new();
        checkpoint::write(&mut saved, std::slice::from_ref(&body), std::iter::empty());
        assert!(saved.starts_with(b"FVFALL03"));
        let (state, tail) = checkpoint::read(&saved).unwrap();
        assert!(tail.is_empty());
        let mut bodies = state.bodies;
        assert!(bodies[0].cracked(cell(IVec3::new(1, 0, 0))));
        Arc::make_mut(&mut bodies[0].cracks).insert(crack(1));
        let mut jobs = Fractures::default();
        jobs.request(bodies[0].id, &mut bodies);
        jobs.finish(&mut bodies);
        assert_eq!(bodies.len(), 2);
        assert_eq!(geometry(&bodies), geometry(std::slice::from_ref(&body)));
        assert_eq!(jobs.ledger.splits,1);
        assert!(jobs.ledger.peak_mass_error_kg<1e-6);
        assert!(jobs.ledger.peak_linear_error_ns<1e-5);
        assert!(jobs.ledger.peak_angular_error_nms<1e-5);
        assert!(jobs.ledger.peak_split_error_j<1e-5);
        let mass = bodies.iter().map(|b| b.mass).sum::<f32>();
        let momentum = bodies.iter().map(|b| b.mass * b.velocity).sum::<Vec3>();
        let energy = bodies.iter().map(FallingBody::kinetic_energy).sum::<f32>();
        assert!((mass - body.mass).abs() < 1e-6);
        assert!((momentum - body.velocity * body.mass).length() < 1e-5);
        assert!((energy - body.kinetic_energy()).abs() < 1e-5);
        for child in &bodies {
            assert_eq!(child.rotation, body.rotation);
            assert_eq!(child.angular, body.angular);
            assert!((child.velocity - body.world_velocity(child.center)).length() < 1e-6);
            for (p, _) in geometry(std::slice::from_ref(child)) {
                assert!(
                    child
                        .face_pose(cell(p))
                        .0
                        .distance(body.face_pose(cell(p)).0)
                        < 1e-6
                );
            }
        }
    }
    #[test]
    fn a_hand_strike_pushes_a_resting_support_out_from_under_a_stack() {
        let mut world = World::new(7);
        let base = Cell {
            x: 50,
            y: 800,
            z: 250,
        };
        let mut mining = Mining::new(false);
        for x in -24..=24 {
            for z in -4..=4 {
                world.set(
                    Cell {
                        x: base.x + x,
                        y: base.y - 3,
                        z: base.z + z,
                    },
                    Material::Stone,
                );
            }
        }
        mining.detached.push(rod(1, base, Material::Stone));
        mining.detached.push(rod(
            1,
            Cell {
                y: base.y + 5,
                ..base
            },
            Material::Wood,
        ));
        let mut camera = Camera::fixture();
        for _ in 0..200 {
            mining.advance(&mut world, camera, false, STEP);
        }
        assert!(mining.detached.iter().all(|b| b.resting));
        let old_floor = mining.detached[0].center;
        let upper = mining.detached[1].center;
        camera.set_explicit_pose(
            Some((old_floor + DVec3::X * 1.3).to_array()),
            Some(old_floor.to_array()),
        );
        let now = Instant::now();
        mining.press(now);
        mining.release(&mut world, camera, now + Duration::from_secs(1));
        assert!(!mining.detached[0].resting && mining.detached[0].velocity.x < 0.);
        for _ in 0..180 {
            mining.advance(&mut world, camera, false, STEP);
        }
        assert!(mining.detached[1].resting);
        assert!((mining.detached[1].center.y - old_floor.y).abs() < 0.004);
        assert!(mining.detached[1].center.y < upper.y - 0.8 * voxel_size());
    }

    #[test]
    fn checkpoint_drain_retries_a_large_remined_body_after_another_face_breaks() {
        let base = Cell {
            x: -64,
            y: 1000,
            z: 14,
        };
        let mut voxels = Vec::new();
        for x in 0..24 {
            for y in 0..8 {
                for z in 0..16 {
                    voxels.push(PlantVoxel {
                        cell: Cell {
                            x: base.x + x,
                            y: base.y + y,
                            z: base.z + z,
                        },
                        material: Material::Wood,
                        color: [0.21, 0.12, 0.035],
                    });
                }
            }
        }
        let mut b = FallingBody::new(
            DetachedVoxelBody {
                pivot: base,
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        let cut = |b: &mut FallingBody, x| {
            for y in 0..8 {
                for z in 0..16 {
                    let a = IVec3::new(x, y, z);
                    Arc::make_mut(&mut b.cracks).insert([a, a + IVec3::X]);
                }
            }
        };
        cut(&mut b, 7);
        let id = b.id;
        let original = geometry(std::slice::from_ref(&b));
        let mut bodies = vec![b];
        let mut jobs = Fractures::default();
        jobs.request(id, &mut bodies);
        assert!(jobs.worker.is_some());
        cut(&mut bodies[0], 15);
        bodies[0].velocity = Vec3::X * 2.;
        jobs.request(id, &mut bodies);
        jobs.finish(&mut bodies);
        assert_eq!(bodies.len(), 3);
        assert_eq!(original, geometry(&bodies));
        let mut bytes = Vec::new();
        checkpoint::write(&mut bytes, &bodies, std::iter::empty());
        let (saved, _) = checkpoint::read(&bytes).unwrap();
        assert_eq!(geometry(&saved.bodies), original);
        assert!(saved.bodies.iter().all(|b| b.velocity == Vec3::X * 2.));
    }
    #[test]
    #[ignore = "profile an exact second cut through a fallen mature native alder"]
    fn recutting_a_full_alder_prepares_native_pieces_off_thread() {
        use frontier_world::module_flora;
        let model = &module_flora::templates()[10];
        let voxels: Vec<_> = model
            .voxels
            .iter()
            .filter(|v| v.cell.y >= 39)
            .copied()
            .collect();
        let mut tree = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                voxels,
                module: Some((Cell::default(), 10, 0)),
            },
            Vec3::ZERO,
            7,
        );
        tree.rotation = Quat::from_axis_angle(Vec3::Y.cross(tree.direction), 1.39);
        let n = tree.grids.cells.iter().filter(|&&w| w != 0).count();
        assert!(n > 100000);
        // The earlier test establishes the native hand/pick load path. Time
        // the worker on a complete lower cross-section of this same geometry.
        let mut bridge = None;
        for v in model
            .voxels
            .iter()
            .filter(|v| v.material == Material::Wood && v.cell.y == 47)
        {
            let a = coord(v.cell);
            let b = a + IVec3::Y;
            if tree.word(b) >> 24 == Material::Wood as u32 {
                Arc::make_mut(&mut tree.cracks).insert([a, b]);
                bridge = Some((a, b));
            }
        }
        let (a, b) = bridge.unwrap();
        assert!(!tree.local_bridge(a, b));
        let mut bodies = vec![tree];
        let id = bodies[0].id;
        let mut jobs = Fractures::default();
        let t = Instant::now();
        jobs.request(id, &mut bodies);
        let submit = t.elapsed();
        assert!(jobs.worker.is_some());
        let mut publish = Duration::ZERO;
        while jobs.worker.is_some() {
            let p = Instant::now();
            if jobs.drive(&mut bodies, false) {
                publish = p.elapsed();
            }
            std::thread::yield_now();
        }
        assert!(bodies.len() >= 2);
        assert_eq!(
            bodies
                .iter()
                .map(|b| b.grids.cells.iter().filter(|&&w| w != 0).count())
                .sum::<usize>(),
            n
        );
        eprintln!("remined {n}-cell native alder into {} groups: enqueue {:.3} ms, background total {:.3} ms, publish {:.3} ms",bodies.len(),submit.as_secs_f64()*1000.,t.elapsed().as_secs_f64()*1000.,publish.as_secs_f64()*1000.);
    }
}
