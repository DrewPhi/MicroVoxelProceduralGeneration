//! Reject complete contiguous ranges of a detached part before native SAT.
//! Coordinates have already been flexed and articulated. Preserve the
//! original cell ordering for coplanar contacts and exact time ties.
use super::*;

const BLOCK: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}

impl Bounds {
    fn of(points: &[Vec3]) -> Self {
        let mut lo = points[0];
        let mut hi = lo;
        for &p in points {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        Self { lo, hi }
    }

    fn intersects(self, other: Self) -> bool {
        self.lo.cmple(other.hi).all() && self.hi.cmpge(other.lo).all()
    }

    fn contains(self, p: Vec3) -> bool {
        p.cmpge(self.lo).all() && p.cmple(self.hi).all()
    }

    // Query in the moving part's rest frame. Each ending transform
    // includes both actors' attitude changes and relative translation.
    fn sweep(group: &CellGroup, body: &FallingBody, old: Pose, from: Pose, to: Pose) -> Option<Self> {
        let (center, rotation) = body.world_pose();
        let [mid, half] = body.contact_centers();
        let edge = frontier_world::voxel_size() as f32;
        let turn = |p: Quat, q: Quat| {
            2.25 * (p - q).length().min((p + q).length()) + 0.002
        };
        let a = turn(from.orientation, to.orientation);
        let b = turn(old.orientation, rotation);
        if a > 0.35 { return None; }
        let bounds = |offset: Vec3, q: Quat, orientation: Quat| {
            let inverse = orientation.conjugate();
            let relative = inverse * q;
            let c = inverse * offset + relative * mid;
            let h = Mat3::from_quat(relative).abs() * half;
            (c - h, c + h)
        };
        let d0 = (old.center - from.center).as_vec3();
        let d1 = (center - to.center).as_vec3();
        let span = body.contact_radius();
        let error_margin = 0.003 + body.contact_roundoff(old.orientation, d0, d1, group.radius);
        let corner = group.edge.length() * 0.5;
        let sag = (group.radius * a * a + span * b * b) * 0.125;
        let curve = (a * a * d0.length().max(d1.length())
            + 2. * a * (d1 - d0).length()) * 0.125;
        if b > 0.35 {
            // A small spinning chip cannot require a full wing scan.
            // The exact sweep first requires its centre chord to pass
            // within span + corner + sag of the part cell chord. Allow
            // one additional sagitta for rotation of the part arm.
            let p = from.orientation.conjugate() * d0;
            let q = to.orientation.conjugate() * d1;
            let r = span + corner + sag + group.radius * a * a * 0.125 + curve + error_margin;
            let extent = Vec3::splat(r);
            return Some(Self { lo: p.min(q) - extent, hi: p.max(q) + extent });
        }
        let (lo0, hi0) = bounds(d0, old.orientation, from.orientation);
        let (lo1, hi1) = bounds(d1, rotation, to.orientation);

        // Bound the departure of Q_a^-1 * (d + Q_b * r) from its chord
        // by 1/8 of the maximum second derivative. The two rotations
        // can add, including when their endpoints cancel.
        let bend = curve + (a + b).powi(2) * span * 0.125;
        let pad = sag + 0.5 * a * corner + 0.434 * b * edge;
        // The SAT's native axes bound the total centre distance. Its
        // part axes tighten each component by the actual scaled half
        // size. Account for their rotation from segment midpoint to hit.
        let distance = 1.733 * (0.5 * edge + corner + pad);
        let error = 0.867 * edge + pad + 0.51 * a * distance + sag + bend + error_margin;
        let extent = group.edge * 0.5 + Vec3::splat(error);
        Some(Self { lo: lo0.min(lo1) - extent, hi: hi0.max(hi1) + extent })
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Index {
    all: Bounds,
    blocks: Box<[Bounds]>,
}

impl Index {
    pub(super) fn new(points: &[Vec3]) -> Self {
        Self {
            all: Bounds::of(points),
            blocks: points.chunks(BLOCK).map(Bounds::of).collect(),
        }
    }
}

impl CellGroup {
    pub(super) fn candidates<const CULL: bool>(
        &self, body: &FallingBody, old: Pose, from: Pose, to: Pose,
    ) -> impl Iterator<Item = Vec3> + Clone + '_ {
        let region = if CULL {
            Bounds::sweep(self, body, old, from, to)
        } else {
            None
        };
        let mut blocks = &self.index.blocks[..];
        if region.is_some_and(|r| !r.intersects(self.index.all)) {
            blocks = &[];
        }
        blocks.iter().zip(self.points.chunks(BLOCK))
            .filter(move |(b, _)| region.is_none_or(|r| r.intersects(**b)))
            .flat_map(|(_, points)| points.iter().copied())
            .filter(move |&p| region.is_none_or(|r| r.contains(p)))
    }
}
