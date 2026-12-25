//! Drainage is a graph of reaches in world space. Cache only the influence
//! of nearby reaches, never occupancy or the height of the terrain surface.
use super::{bands, province, ramp};
use std::sync::{Arc, Mutex, OnceLock};

const SPACING: i32 = 8; // 512 metres
const TILE: i32 = 128;
const REACH: usize = 16;
// Tidal influence only follows receivers on the way to submerged
// terrain. Its dependencies fit inside the wider upstream halo.
const ESTUARY: usize = 9;
// A path may enter from REACH cells away. Allow for meanders and
// junction tangents, the receiver stencil and a two-cell breach search.
const HALO: i32 = REACH as i32 + 10;
const N: i32 = TILE / SPACING + 2 * HALO;
#[derive(Clone, Copy)]
struct Node {
    x: f64,
    z: f64,
    level: f64,
    rain: f64,
    snow: f64,
    next: usize,
}

fn site(seed: u32, a: i32, b: i32, k: usize) -> Node {
    let h = super::super::hash([a, 37, b], seed ^ 0xccb1);
    let jitter = |v: u32| ((v & 255) as f64 - 127.5) / 52.;
    let (u, v) = (
        (a * SPACING) as f64 + jitter(h),
        (b * SPACING) as f64 + jitter(h >> 8),
    );
    // Two samples of the 3D mass keep isolated upper ledges from
    // dictating the route. The graph is independent of camera tiles.
    let foot = province(seed, [u, 1., v]).base;
    let crown = province(seed, [u, foot / 64., v]).base;
    let level = 0.36 * foot + 0.64 * crown;
    let (heat, wet) = bands(seed, u, level / 64., v);
    let rain = 0.18 + 1.35 * ramp(-0.55, 0.45, wet - 0.22 * heat);
    Node {
        x: u,
        z: v,
        level,
        rain,
        // Accumulation above the local equilibrium line. Liquid
        // runoff here includes the meltwater equivalent of snow.
        snow: rain
            * ramp(
                320.,
                850.,
                level - 1100. * (0.51 + heat).clamp(0., 1.) + 175. * wet,
            ),
        next: k,
    }
}
fn precipitation(seed: u32, k: i32, mut level: impl FnMut(i32) -> f64) -> f64 {
    let wind = if seed & 1 == 0 {
        [1 + N, 3 + 2 * N, 4 + 3 * N]
    } else {
        [-1 + N, -2 + 3 * N, -3 + 4 * N]
    };
    let h = level(k).max(0.);
    let [near, mid, far] = wind.map(|d| level(k - d).max(0.));
    let wall = near.max(mid * 0.94).max(far * 0.86);
    let lift = (h - 0.57 * near - 0.43 * mid).max(0.);
    let precip = (1. + 0.00094 * lift - 0.00092 * (wall - h).max(0.)).clamp(0.27, 1.85);

    precip
}
fn scour(seed: u32, node: &mut Node) {
    let ease = ramp(0., 32., node.level) * (1. - ramp(130., 295., node.level));
    if ease > 0. {
        let scour = super::noise(
            seed ^ 0x836b1,
            [node.x / 14., 0.32 + node.level / 1650., node.z / 16.],
        );
        let relief = super::noise(
            seed ^ 0xdcbc9,
            [node.x / 7.3, 0.71 + node.level / 1120., node.z / 6.8],
        );
        node.level = (node.level + ease * (46. * scour + 21. * relief)).max(0.);
    }
}
fn outlet(k: i32, mut at: impl FnMut(i32) -> Node) -> Option<(usize, f64)> {
    let a = at(k);
    if a.level <= 0. || NEIGHBOURS.iter().any(|d| at(k + d).level < a.level) {
        return None;
    }
    let mut cost = f64::INFINITY;
    let mut spill = None;
    for d in NEIGHBOURS {
        let m = (k + d) as usize;
        let wall = at(k + d).level - a.level;
        if wall > 32. + 26. * a.rain {
            continue;
        }
        for e in NEIGHBOURS {
            let drop = a.level - at(k + d + e).level;
            let work = wall - 0.24 * drop.min(90.);
            if drop > 1. && work < cost {
                cost = work;
                spill = Some((m, a.level - (0.35 * drop).min(8.)));
            }
        }
    }

    spill
}
fn receiver(k: usize, mut at: impl FnMut(usize) -> Node) -> usize {
    let mut next = k;
    let a = at(k);
    if a.level <= 0. {
        return k;
    }
    let mut grade = 0.;
    for d in NEIGHBOURS {
        let l = (k as i32 + d) as usize;
        let b = at(l);
        let g = (a.level - b.level) / ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        if g > grade {
            grade = g;
            next = l
        }
    }

    next
}

fn network(seed: u32, x: i32, z: i32) -> Vec<Node> {
    let mut nodes = Vec::with_capacity((N * N) as usize);
    for j in 0..N {
        for i in 0..N {
            let a = x + i - HALO;
            let b = z + j - HALO;
            nodes.push(site(seed, a, b, nodes.len()));
        }
    }
    // The same prevailing flow as the habitat sampler. Evaluate the
    // upwind barrier on the original survey before breaching divides.
    // This pass uses only elevations, so no cumulative weather state can
    // leak across a tile boundary.
    for j in 4..N - 4 {
        for i in 4..N - 4 {
            let k = i + j * N;
            let precip = precipitation(seed, k, |i| nodes[i as usize].level);
            let node = &mut nodes[k as usize];
            node.rain *= precip;
            node.snow *= precip;
        }
    }
    // Soft alluvium, resistant bars and old rock channels deflect lowland
    // runoff. Over shallow regional slopes the local relief between nodes
    // can dominate the regional gradient. Keep the ocean outlet submerged.
    for node in &mut nodes {
        scour(seed, node);
    }
    breach(&mut nodes);
    for j in 1..N - 1 {
        for i in 1..N - 1 {
            let k = (i + j * N) as usize;
            nodes[k].next = receiver(k, |i| nodes[i]);
        }
    }
    nodes
}

const NEIGHBOURS: [i32; 8] = [-N - 1, -N, -N + 1, -1, 1, N - 1, N, N + 1];

// Breach a single shallow divide when there is lower ground beyond it.
// Apply proposals simultaneously, so traversal order and tile edges do
// not determine which basin gets an outlet. Deep closed basins survive.
fn breach(nodes: &mut [Node]) {
    let mut lowered: Vec<_> = nodes.iter().map(|a| a.level).collect();
    for j in 2..N - 2 {
        for i in 2..N - 2 {
            let k = i + j * N;
            let spill = outlet(k, |i| nodes[i as usize]);
            if let Some((m, h)) = spill {
                lowered[m] = lowered[m].min(h);
            }
        }
    }
    for (node, h) in nodes.iter_mut().zip(lowered) {
        node.level = h;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cut {
    ceiling: f32,
    fill: f32,
    // The active thread is much narrower than the moist riparian zone.
    current: f32,
    tidal_bed: f32,
    wet: f32,
    glacier: f32,
    basalt: f32,
    spring: f32,
}
impl Cut {
    pub(super) const CLEAR: Self = Self {
        ceiling: 1e6,
        fill: 0.,
        current: 0.,
        tidal_bed: 1e6,
        wet: 0.,
        glacier: 0.,
        basalt: 0.,
        spring: 0.,
    };

    pub(super) fn fields(self) -> [f32; 4] {
        [self.basalt, self.spring, self.glacier, self.wet]
    }
    fn bank(self, joint: f64) -> f64 {
        // Bounded volumetric irregularities along the bank. The inner
        // channel is protected from lateral noise near the waterline.
        let bank = self.ceiling as f64;
        bank + joint * 24. * ramp(0., 160., bank)
    }
    /// Remaining incision potential after the young-rock and tidal pass.
    /// A catchment can keep eroding even after regional uplift subsides.
    /// Only a real reach below this point can lower the surface. Retain
    /// deposited bars and the broad profile of glacial valleys.
    pub(super) fn inland_incision(self, elevation: f64, joint: f64) -> f64 {
        let depth = (elevation - self.bank(joint)).max(0.);
        let current = f64::from(self.current);
        let transport = 0.12 + 0.20 * f64::from(self.wet) + 0.12 * current;
        let sediment = f64::from(self.fill) * (1. - current);
        depth * transport * (1. - 0.65 * sediment) * (1. - 0.60 * f64::from(self.glacier))
    }
    pub(super) fn erode(self, meters: f64, joint: f64, youth: f64) -> f64 {
        let limit = self.bank(joint);
        let ice = self.glacier as f64;
        // Keep steep rock shoulders on very deep reaches. A rational
        // falloff limits excavation across abrupt geological boundaries.
        let excess = (meters + 90. - limit).max(0.);
        let depth = 165. + 155. * ice;
        let shoulder = (excess - depth).max(0.);
        let cut = excess.min(depth) + shoulder / (1. + shoulder / 430.);
        // Shallow bedrock gradients limit incision. Accumulated sediment
        // plugs depressions in the floodplain, tapering at the active bed.
        let current = self.current as f64;
        let fill = self.fill as f64 * super::FILL * (1. - youth) * (1. - current);
        let deposit = fill * (limit - 90. - meters).clamp(0., 14.);
        // Even an old plain carries a narrow, incised channel. Keep the
        // wider belt of alluvium above water except at the lowest mouths.
        let tidal = (1. - ramp(6., 74., meters + 90.)) * ramp(0.16, 0.93, self.wet as f64);
        let mobile = 0.14 * current + tidal * (0.38 + 0.39 * current);
        let eroded = meters + deposit
            - cut * (0.035 + 0.965 * youth + mobile * (1. - youth)) * (1. - 0.6 * fill);
        // Drown the lower channel where runoff can actually reach the
        // ocean. Preserve any deeper holes and the major rocky headlands.
        let remove = (eroded + 90. - self.tidal_bed as f64).max(0.);
        eroded - remove.min(158.) * (1. - ramp(100., 270., eroded + 90.))
    }
    pub(super) fn moisture(self) -> f64 {
        self.wet as f64
    }
}
type Tile = Vec<Cut>;
// One monotone datum per junction, shared by ALL incoming reaches.
// Discharge controls width and floodplain development independently.
fn bed(level: f64) -> f64 {
    (0.80 * level - 98.).max(0.18 * level - 17.).max(-17.)
}

// Signed outside of a bend. With t measured downstream and lateral
// displacement positive to the left, the second derivative of
// t(1-t)[(1-t)start - t end + 12 bend t(1-t)] points at the inside.
// Taper to symmetry at a junction, where adjacent arcs can disagree.
#[inline]
fn outside_bend(t: f64, arc: f64, start: f64, end: f64, bend: f64) -> f64 {
    let turn = (6. * t - 4.) * start + (6. * t - 2.) * end + 24. * bend * (1. - 6. * arc);
    4. * arc * (-turn / 16.).clamp(-1., 1.)
}

fn build(seed: u32, x: i32, z: i32) -> Tile {
    let nodes = network(seed, x / SPACING, z / SPACING);
    raster::<TILE>(seed, x, z, &nodes)
}
// Use horizontal travel length, not a radial distance to the sea.
// A steep outlet discharges into the sea without flooding upstream.
fn tidal_reach(nodes: &[Node], mut k: usize) -> f64 {
    let mut length = 0.;
    for _ in 0..ESTUARY {
        let a = nodes[k];
        if k == a.next {
            break;
        }
        let b = nodes[a.next];
        length += ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        k = a.next;
        if b.level <= 0. {
            return (1. - ramp(35., 72., length)) * ramp(0., 7., -b.level);
        }
    }
    0.
}

// Tributary heads are attached to the actual flow graph. Coordinates
// are measured upstream and away from the bed in 64 m intervals. Each
// side chooses its own confluence, angle and headward retreat distance.
// A branch and its parent coincide through the lower part of the reach.
#[derive(Clone, Copy)]
struct Gully {
    apex: f64,
    grade: f64,
    split: f64,
    length: f64,
}

impl Gully {
    fn new(hash: u32, len: f64) -> Self {
        let unit = |s: u32| ((hash >> s) & 255) as f64 / 255.;
        Self {
            apex: len * (0.21 + 0.62 * unit(0)),
            grade: 0.19 + 0.76 * unit(8),
            split: 1.38 * (unit(16) - 0.5),
            length: 5.2 + 5.9 * unit(24),
        }
    }

    fn depth(self, along: f64, wall: f64) -> f64 {
        if wall <= 0. || wall >= self.length {
            return 0.;
        }
        let f = wall / self.length;
        let line = along - self.apex + self.grade * wall;
        let fork = line + self.split * (wall - 2.7).max(0.);
        let width = 2.1 - 0.98 * f;
        let primary = (1. - line.abs() / width).max(0.);
        let secondary = (1. - fork.abs() / (width * 0.84)).max(0.);
        let profile = primary.max(secondary * 0.78 * ramp(0.24, 0.58, f));
        // Near the mouth retreat cannot exceed the existing wall.
        // At the divide the unmodified shoulder regains control.
        ramp(0., 0.34, f) * (1. - ramp(0.44, 1., f)) * profile
    }
}

// A subwindow consumes the same graph, accumulated in exactly the same order.
fn raster<const WIDTH: i32>(seed: u32, x: i32, z: i32, nodes: &[Node]) -> Tile {
    let mut flow = vec![0.; nodes.len()];
    let mut sediment = vec![0.; nodes.len()];
    let mut snow = vec![0.; nodes.len()];
    // Sum the same upstream nodes in the same order on both sides of
    // a cache boundary. One extra ring supplies all receiver choices.
    for (mut k, a) in nodes.iter().enumerate() {
        let mut carried = 0.;
        for _ in 0..=REACH {
            flow[k] += a.rain;
            snow[k] += a.snow;
            let drop = (nodes[k].level - nodes[nodes[k].next].level).max(0.);
            let capacity = ramp(0., 115., drop);
            let settled = carried * 0.45 * (1. - capacity);
            sediment[k] += settled;
            carried += a.rain * (0.05 + capacity) - settled;
            if k == nodes[k].next {
                break;
            }
            k = nodes[k].next;
        }
    }
    // Follow the strongest incoming reach through each confluence.
    // The tangent at the far end is taken from the next receiver.
    let mut upstream: Vec<_> = (0..nodes.len()).collect();
    for (i, a) in nodes.iter().enumerate() {
        let j = a.next;
        if i != j && (upstream[j] == j || flow[i] > flow[upstream[j]]) {
            upstream[j] = i;
        }
    }
    let mut out = vec![Cut::CLEAR; (WIDTH * WIDTH) as usize];
    for (k, a) in nodes.iter().enumerate() {
        let b = nodes[a.next];
        // Incoming reaches already terminate at their shared sink. A
        // zero-length outgoing reach would stamp a round pit at every sink.
        if k == a.next || flow[k] < 1.6 || a.level < -80. {
            continue;
        }
        // Reject the full reach before computing tangents for halo nodes.
        let outside = |s: f64, t: f64, c: i32| {
            s.max(t) < (c - 17) as f64 || s.min(t) > (c + WIDTH + 16) as f64
        };
        if outside(a.x, b.x, x) || outside(a.z, b.z, z) {
            continue;
        }
        let dx = b.x - a.x;
        let dz = b.z - a.z;
        let len = (dx * dx + dz * dz).sqrt().max(1.);
        let prev = nodes[upstream[k]];
        let next = nodes[b.next];
        let turn = |u: f64, v: f64| ((dx * v - dz * u) / len).clamp(-5., 5.);
        let start = turn(a.x - prev.x, a.z - prev.z);
        let end = turn(next.x - b.x, next.z - b.z);
        let discharge = ramp(1.6, 16., flow[k]);
        let wide = ramp(8., 35., flow[k]);
        let supply = ramp(1.4, 8., snow[k]);
        let slope = ((a.level - b.level) / (len * 64.)).clamp(0., 1.);
        let steep = ramp(0.018, 0.19, slope);
        let bend = ((super::super::hash([a.x.floor() as i32, 3, a.z.floor() as i32], seed) & 255)
            as f64
            / 255.
            - 0.5)
            * (2.1 + 1.12 * wide)
            * (1. - 0.65 * steep);
        let load = discharge * (1. - ramp(0.2, 0.85, slope));
        let power = load * ramp(0.005, 0.23, slope);
        let settling = (1. - ramp(0.01, 0.14, slope)) * ramp(0., 2.5, sediment[k]);
        // A coherent bend can strand a bar and open a shortcut across
        // its neck. Straight, sediment-starved reaches keep one channel.
        let fork = outside_bend(0.5, 0.25, start, end, bend);
        let branching = (1. - ramp(0.018, 0.12, slope))
            * ramp(0.24, 0.86, load)
            * ramp(0.12, 0.68, fork.abs() + 0.26 * settling);
        let tide = if b.level < 134. && flow[k] > 3. {
            tidal_reach(nodes, k) * ramp(3., 10., flow[k])
        } else {
            0.
        };
        let hillslope = ramp(0.022, 0.21, slope) * ramp(1.6, 6., flow[k]);
        let head = [21, 22].map(|id| {
            Gully::new(
                super::super::hash([a.x.floor() as i32, id, a.z.floor() as i32], seed),
                len,
            )
        });
        let fade = 3900. * (1. - ramp(1.6, 4., flow[k])).powi(2);
        let bounds = |s: f64, t: f64, c: i32| {
            ((s.min(t).floor() as i32 - c - 16).max(0))
                ..((s.max(t).ceil() as i32 - c + 17).min(WIDTH))
        };
        for j in bounds(a.z, b.z, z) {
            for i in bounds(a.x, b.x, x) {
                let u = (x + i) as f64 - a.x;
                let v = (z + j) as f64 - a.z;
                let t = ((u * dx + v * dz) / (len * len)).clamp(0., 1.);
                // Cubic bends meet at the same node. A smaller bar-scale
                // meander vanishes with zero derivative at either end.
                let arc = t * (1. - t);
                let bow = arc * ((1. - t) * start - t * end + 12. * bend * arc) / len;
                let d2 = (u - t * dx + bow * dz).powi(2) + (v - t * dz - bow * dx).powi(2);
                if d2 >= 196. {
                    continue;
                }
                let d = d2.sqrt();
                let h = a.level + (b.level - a.level) * t;
                let mouth = 1. - ramp(-15., 65., h);
                let glacier = supply * ramp(75., 540., h) * (1. - ramp(0.42, 1., slope));
                // Ice discharge can overdeepen the rock long before the
                // tongue retreats. Downstream sea invasion then drowns
                // portions of the trough and leaves hanging tributaries.
                let fjord = supply * (1. - ramp(105., 465., h)) * ramp(0.05, 0.61, load);
                // Do not give an upstream creek the width and submerged
                // depth of a major estuary merely because it is near sea
                // level. Small threads can meet within a salt marsh.
                let tidal = (1. - ramp(48., 172., h)) * (1. - fjord);
                let channel =
                    0.32 + 0.52 * load + 0.42 * wide + 0.72 * mouth + 1.55 * glacier + 1.08 * fjord
                        - tidal * (1. - 0.86 * load) * (0.29 + 0.69 * mouth);
                // The outer bank retreats and steepens. The inner bank
                // accumulates a point bar. Ice erodes both banks together.
                let offset = (v * dx - u * dz) / len - bow * len;
                let stream = (1. - glacier) * (1. - fjord);
                let outside = outside_bend(t, arc, start, end, bend);
                let skew = stream * outside * offset.clamp(-1., 1.);
                let confined = steep * stream;
                let channel = channel * (1. - 0.78 * confined) * (1. + 0.31 * skew);
                let wall = (d - channel).max(0.);
                let grade = 18. + 26. * ramp(45., 650., h) + 12. * slope + 30. * fjord;
                let floor = bed(a.level) + (bed(b.level) - bed(a.level)) * t;
                // Lowland reaches cut into the sea. Talus fans widen with
                // discharge. Fade the influence to zero inside its footprint.
                // A narrow active bed is set in a broad, lower-gradient
                // floodplain. Smaller channels retain exposed gravel bars.
                let levee = (1. - mouth) * (1. - ramp(110., 380., h)) * 9. * ramp(0., 1., wall);
                // Streams cut a steep inner V that relaxes into hillsides.
                // Retain broader, rounded troughs and moraines under ice.
                let rise = wall
                    * (grade * (1. + 0.32 * skew)
                        + (2.4 - 1.8 * confined) * wall
                        + confined * (30. + 19. * power) / (1. + wall));
                let moraine = glacier * (1. - ramp(0., 1.4, (d - channel).abs()));
                let bar = settling * (-skew).max(0.) * (1. - ramp(0.15, 2.7, wall));
                let bank = floor + rise + levee + 12. * bar
                    - fjord * 138. * (1. - ramp(0., 2.2, wall))
                    - (power * (43. - 34. * tidal) + glacier * 82.) * (1. - ramp(0., 3., wall))
                    + 27. * moraine;
                // On depositional reaches the deeper thread keeps its bed.
                // A shallower distributary peels off on the inside of the
                // bend and rejoins at the next node. Let the gap close at
                // both endpoints before crossing a tile or a confluence.
                let flat = branching * (1. - ramp(16., 115., h)) * (1. - fjord);
                let mut current = load * (1. - ramp(0.28 * channel, 0.62 * channel + 0.98, d));
                let side_bank = if flat > 0. {
                    let split = 4. * arc * (4.3 + 2.9 * settling) * fork;
                    let margin = ((offset + split).abs() - 0.44).max(0.);
                    let second = floor + 9. + 13. * margin + 8. * margin * margin;
                    // Avoid extending the branch beyond its endpoints.
                    let blend = flat * ramp(0., 0.14, arc);
                    current = current.max(blend * 0.76 * (1. - ramp(0., 1., margin)));
                    bank - blend * (bank - second).max(0.)
                } else {
                    bank
                };
                let retreat = if hillslope > 0. && wall > 0. {
                    let along = (u * dx + v * dz) / len;
                    let flute = head[usize::from(offset > 0.)]
                        .depth(along, (offset.abs() - channel).max(0.));
                    hillslope * flute * (1. - 0.64 * glacier)
                } else {
                    0.
                };
                let apron = 4. + 5.2 * retreat;
                let cap = side_bank - (0.76 * rise).min(260.) * retreat
                    + 3900. * ramp(apron, 14., d).powi(2)
                    + fade;
                let cut = &mut out[(j * WIDTH + i) as usize];
                cut.ceiling = cut.ceiling.min(cap as f32);
                if tide > 0. && h < 134. {
                    // The two strands share an inlet and mouth. A strong
                    // supply of gravel leaves a central bar. Asymmetry
                    // lets one thread migrate or disappear on the bend.
                    let delta = tide
                        * (1. - ramp(53., 134., h))
                        * (1. - ramp(0.045, 0.24, slope) * (1. - mouth));
                    let fan = 4.
                        * arc
                        * (0.48 + 0.52 * settling)
                        * (1. - ramp(0.015, 0.095, slope))
                        * wide;
                    let branch = (2.8 + 1.1 * fork.abs()) * fan;
                    let drift = if bend < 0. { -1. } else { 1. };
                    let thread = (offset + drift * branch).abs();
                    let radius = 0.69 + 0.58 * wide + 0.42 * mouth;
                    let edge = ((offset - drift * 0.52 * branch).abs() / radius)
                        .min(thread / (radius * 0.71) + 3.2 * (1. - fan));
                    // Fade the projected lateral distance at each end.
                    // A line extension beyond a node must not cut a canal.
                    let edge = edge.max(d - branch - 0.4);
                    let lip =
                        -18. - 9. * wide + 21. * edge.min(1.5) + 20. * (edge - 1.5).max(0.).powi(2);
                    let estuary = lip + 202. * (1. - delta).powi(2);
                    cut.tidal_bed = cut.tidal_bed.min(estuary as f32);
                }
                // Resolve after all reaches meet. A tributary's floodplain
                // otherwise plugs the trunk when the two brushes overlap.
                cut.current = cut.current.max(current as f32);
                let deposit = settling
                    * (1. - 0.72 * skew.max(0.))
                    * ramp(0., 1.6, wall)
                    * (1. - ramp(2., 9., wall));
                cut.fill = cut.fill.max(deposit.max(bar) as f32);
                cut.glacier = cut
                    .glacier
                    .max((glacier * (1. - ramp(0.18 * channel, channel + 1.85, d))) as f32);
                cut.wet = cut.wet.max((load * (1. - ramp(channel, 12., d))) as f32);
            }
        }
    }
    // A deep thermal province supplies basalt. Only intersecting
    // fracture zones with recharge have the potential for hot springs.
    for (k, c) in out.iter_mut().enumerate() {
        let u = (x + k as i32 % WIDTH) as f64;
        let v = (z + k as i32 / WIDTH) as f64;
        let plume = super::noise(seed ^ 0x6131d, [u / 73. + 0.35, -0.23, v / 66. - 0.71]);
        if plume <= 0.14 {
            continue;
        }
        let rift = super::noise(seed ^ 0x36faa, [u / 18., 0.21, v / 24.]);
        let lava = ramp(0.24, 0.62, plume + 0.095 * rift);
        c.basalt = lava as f32;
        if lava > 0. {
            let fault = super::noise(seed ^ 0x9918a, [u / 7.3, -0.12, v / 6.8]);
            let aquifer = 0.34 + 0.66 * c.wet as f64;
            let recharge = aquifer * ramp(0.41, 0.76, plume);
            c.spring = (recharge
                * (1. - ramp(0.035, 0.36, (rift + 0.21 * fault).abs()))
                * ramp(-0.12, 0.48, fault)) as f32;
        }
    }
    out
}

type Key = (u32, i32, i32);
type Entry = (Key, Arc<OnceLock<Tile>>);
fn shared(key: Key) -> Arc<OnceLock<Tile>> {
    static TILES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let mut tiles = TILES.lock().unwrap();
    if let Some((_, t)) = tiles.iter().find(|(k, _)| *k == key) {
        return t.clone();
    }
    if tiles.len() >= 48 {
        tiles.remove(0);
    }
    let t = Arc::new(OnceLock::new());
    tiles.push((key, t.clone()));
    t
}
pub(super) fn at(seed: u32, x: i32, z: i32) -> Cut {
    lookup::<false>(seed, x, z)
}
pub(super) fn point(seed: u32, x: i32, z: i32) -> Cut {
    lookup::<true>(seed, x, z)
}
fn lookup<const POINT: bool>(seed: u32, x: i32, z: i32) -> Cut {
    thread_local! {static LOCAL:std::cell::RefCell<Vec<Entry>>=const{std::cell::RefCell::new(Vec::new())};}
    let key = (seed, x & -TILE, z & -TILE);
    LOCAL.with_borrow_mut(|cache| {
        let i = cache.iter().position(|p| p.0 == key).unwrap_or_else(|| {
            if cache.len() >= 12 {
                cache.remove(0);
            }
            cache.push((key, shared(key)));
            cache.len() - 1
        });
        // Bulk page generation always requests a complete tile. Isolated
        // physics queries share it if ready, otherwise start with a window.
        if POINT && cache[i].1.get().is_none() {
            if let Some(cut) = sparse::point(key, x, z) {
                return cut;
            }
        }
        let t = cache[i].1.get_or_init(|| build(seed, key.1, key.2));
        t[((z - key.2) * TILE + x - key.1) as usize]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn breach_requires_both_an_outlet_and_an_erodible_saddle() {
        let center = ((N / 2) * N + N / 2) as usize;
        for (saddle, outlet, opens) in [(117., 80., true), (280., 80., false), (117., 108., false)]
        {
            let mut nodes = vec![
                Node {
                    x: 0.,
                    z: 0.,
                    rain: 1.,
                    snow: 0.,
                    level: 350.,
                    next: 0
                };
                (N * N) as usize
            ];
            nodes[center].level = 100.;
            nodes[center + 1].level = saddle;
            nodes[center + 2].level = outlet;
            breach(&mut nodes);
            if opens {
                assert!(nodes[center + 1].level < 100. && nodes[center + 1].level > outlet);
            } else {
                // A higher basin may breach in the reverse direction.
                assert!(nodes[center + 1].level >= nodes[center].level);
            }
        }
    }

    #[test]
    fn outlet_path_controls_tidal_reach() {
        let mut nodes: Vec<_> = (0..=ESTUARY + 1)
            .map(|i| Node {
                x: i as f64 * 4.,
                z: 0.,
                rain: 1.,
                snow: 0.,
                level: 23. - i as f64,
                next: (i + 1).min(ESTUARY + 1),
            })
            .collect();
        nodes[ESTUARY + 1].level = -27.;
        assert_eq!(tidal_reach(&nodes, 0), 0.);
        assert!(tidal_reach(&nodes, 1) > 0.);
        nodes[ESTUARY].next = ESTUARY;
        assert_eq!(tidal_reach(&nodes, 1), 0.);
    }

    #[test]
    fn inland_incision_follows_the_bed_and_preserves_sediment() {
        let reach = Cut {
            ceiling: 120., fill: 0., current: 0., tidal_bed: 1e6,
            wet: 1., glacier: 0., basalt: 0., spring: 0.,
        };
        let trunk = Cut { current: 1., ..reach };
        let bar = Cut { fill: 1., ..reach };
        let ice = Cut { glacier: 1., ..reach };
        let outside = Cut { ceiling: 1e6, ..reach };
        for joint in [-1., 0., 1.] {
            assert_eq!(outside.inland_incision(500., joint), 0.);
            assert_eq!(trunk.inland_incision(reach.bank(joint), joint), 0.);
            let channel = trunk.inland_incision(240., joint);
            let wall = reach.inland_incision(240., joint);
            assert!(wall > 0. && wall < channel && channel < 240. - reach.bank(joint));
            assert!(bar.inland_incision(240., joint) < wall);
            assert!(ice.inland_incision(240., joint) < wall);
        }
    }

    #[test]
    fn alluvium_fills_hollows_but_keeps_active_rock_and_channel() {
        let bank = Cut {
            ceiling: 120.,
            fill: 1.,
            current: 0.,
            tidal_bed: 1e6,
            wet: 1.,
            glacier: 0.,
            basalt: 0.,
            spring: 0.,
        };
        let bed = Cut { fill: 0., ..bank };
        let filled = bank.erode(20., 0., 0.);
        assert!(filled > 20. && filled <= 30.);
        assert_eq!(bank.erode(20., 0., 1.), 20.);
        assert_eq!(bed.erode(20., 0., 0.), 20.);
        assert!(bed.erode(40., 0., 0.) < bank.erode(40., 0., 0.));
        let trunk = Cut {
            current: 1.,
            ..bank
        };
        assert_eq!(trunk.erode(20., 0., 0.), 20.);
        assert!(trunk.erode(40., 0., 0.) < bed.erode(40., 0., 0.));
    }

    #[test]
    fn reaches_descend_and_overlapping_windows_agree() {
        for seed in [91, 3278674121] {
            let n = network(seed, -16, 0);
            let mut edges = 0;
            for (k, a) in n.iter().enumerate() {
                if k != a.next {
                    assert!(n[a.next].level < a.level);
                    assert!(bed(n[a.next].level) <= bed(a.level));
                    edges += 1;
                }
            }
            assert!(edges > 100);
            let a = build(seed, -128, 0);
            let b = build(seed, -64, -64);
            for j in 0..64 {
                for i in 0..64 {
                    let cut = a[j * 128 + i + 64];
                    assert!((0. ..=1.).contains(&cut.fill));
                    assert!((0. ..=1.).contains(&cut.current));
                    assert_eq!(cut, b[(j + 64) * 128 + i]);
                    assert!(cut.fields().iter().all(|v| (0.0..=1.0).contains(v)));
                }
            }
        }
    }
}

#[path = "drainage_sparse.rs"]
mod sparse;
