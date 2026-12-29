//! Cached first visibility for an immutable scene and a continuous line
//! segment of eyes. Orientation, projection and pixel positions are fixed.
//! Every comparison is a line in the pixel and affine in translation.
//! Compile away comparisons with a provably constant sign. Retain BOTH
//! branches wherever a boundary can move across the footprint.
use super::{Camera, DVec2, DVec3, Frame, Pixel, Poly, Scene, SKY};

const LEAF: u32 = 1 << 31;
const BACKGROUND: u32 = u32::MAX;
const LIMIT: usize = 8192;
// Leave space for roots and the dummy edge under a 128 MiB binding limit.
const MAX_EDGES: usize = 4_000_000;

#[derive(Clone, Copy)]
struct Edge {
    first: DVec3,
    last: DVec3,
    children: [u32; 2],
}

#[derive(Clone, Copy)]
enum State {
    Start,
    SignX,
    SignZ(i32),
    Grid([i32; 2], [i32; 2]),
    Column([i32; 2], usize, usize),
    Side([i32; 2], usize, usize),
    Fall([i32; 2], i32, u32),
    First([i32; 2]),
    Z([i32; 2], i32, u32),
    Done(u32),
}
use State::*;

#[derive(Clone, Copy)]
struct Segment {
    cam: Camera,
    shift: DVec3,
}

impl Segment {
    fn pose(self, t: f64) -> Camera {
        assert!((0.0..=1.0).contains(&t));
        Camera {
            eye: self.cam.eye + t * self.shift,
            ..self.cam
        }
    }
}

struct Builder<'a> {
    scene: &'a Scene,
    range: Segment,
    nodes: Vec<Edge>,
    lo: [i32; 2],
    hi: [i32; 2],
    height: i32,
    work: usize,
}

// A convex domain in the pixel, valid over a closed subinterval of time.
struct Domain {
    p: Poly,
    t: [f64; 2],
}

impl Domain {
    fn square() -> Self {
        Self {
            p: Poly::rect(DVec2::ZERO, DVec2::ONE),
            t: [0., 1.],
        }
    }

    // Overestimate the union of the negative sides of the two endpoint
    // cuts. The minimum over a polygon is concave in time, so the chord
    // between its endpoint values gives a lower bound on that minimum.
    fn side(&self, first: DVec3, last: DVec3, sign: f64) -> Option<Self> {
        let line = |t| first.lerp(last, t) * sign;
        let [mut a, mut b] = self.t;
        let min = |l: DVec3| {
            self.p
                .points()
                .iter()
                .map(|v| l.dot(v.extend(1.)))
                .fold(f64::INFINITY, f64::min)
        };
        let slack = 1e-11 * (1. + first.abs().max(last.abs()).max_element());
        let lo = min(line(a)) - slack;
        let hi = min(line(b)) - slack;
        if lo > 0. && hi > 0. {
            return None;
        }
        if lo > 0. {
            a += (b - a) * lo / (lo - hi);
        } else if hi > 0. {
            b -= (b - a) * hi / (hi - lo);
        }
        let mid = line(0.5 * (a + b));
        let width = (line(b) - line(a)) * 0.5;
        let pad = self
            .p
            .points()
            .iter()
            .map(|v| width.dot(v.extend(1.)).abs())
            .fold(0f64, f64::max)
            + slack;
        let p = self.p.clone().take_negative(mid - DVec3::Z * pad)?;
        Some(Self { p, t: [a, b] })
    }
}

impl Builder<'_> {
    fn build(&mut self, domain: Domain, dir: [i32; 2], state: State) -> Option<u32> {
        self.work += 1;
        if self.work > LIMIT || self.nodes.len() >= MAX_EDGES {
            return None;
        }
        let [sx, sz] = dir;
        let cam = self.range.cam;
        let eyes = [cam.eye, cam.eye + self.range.shift];
        let row = [cam.x, cam.z];
        let d = [row[0] * sx as f64, row[1] * sz as f64];
        let edge = |k: usize, grid: i32, y: i32| {
            eyes.map(|o| {
                let gap = (grid as f64 - o[2 * k]) * dir[k] as f64;
                cam.down * gap - d[k] * (o.y - y as f64)
            })
        };
        let side = |k: usize, c: [i32; 2]| {
            let mut next = c;
            next[k] += dir[k];
            Column(next, k, 0)
        };
        let exit = |k: usize, c: [i32; 2]| c[k] + i32::from(dir[k] > 0);
        let mut signs = [dir, dir];
        let (lines, branches) = match state {
            Start => {
                let mut low = DVec3::splat(f64::INFINITY);
                let mut high = -low;
                for eye in eyes {
                    let c = Camera { eye, ..cam };
                    for &v in domain.p.points() {
                        for h in [0., self.scene.height as f64] {
                            let p = c.at(v, h);
                            low = low.min(p);
                            high = high.max(p);
                        }
                    }
                }
                let l = low.floor().as_ivec3();
                let h = high.floor().as_ivec3();
                if l.x < 1 || l.z < 1 || h.x >= self.scene.side - 1 || h.z >= self.scene.side - 1 {
                    return None;
                }
                self.height = 0;
                for z in l.z - 1..=h.z + 1 {
                    for x in l.x - 1..=h.x + 1 {
                        if let Some(r) = self.scene.column(x, z).first() {
                            self.height = self.height.max(r.top);
                        }
                    }
                }
                self.lo = [i32::MAX; 2];
                self.hi = [i32::MIN; 2];
                for eye in eyes {
                    for &v in domain.p.points() {
                        let p = Camera { eye, ..cam }.at(v, self.height as f64);
                        for (k, f) in [p.x, p.z].into_iter().enumerate() {
                            self.lo[k] = self.lo[k].min((f - 1e-9).floor() as i32);
                            self.hi[k] = self.hi[k].max((f + 1e-9).floor() as i32);
                        }
                    }
                }
                return self.build(domain, dir, SignX);
            }
            SignX => ([cam.x; 2], [SignZ(-1), SignZ(1)]),
            SignZ(s) => {
                signs = [[s, -1], [s, 1]];
                ([cam.z; 2], [Grid(self.lo, self.hi); 2])
            }
            Grid(lo, hi) => {
                if lo == hi {
                    return self.build(domain, dir, Column(lo, 2, 0));
                }
                let k = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
                let m = (hi[k] + lo[k] + 1) / 2;
                let mut a = hi;
                let mut b = lo;
                a[k] = m - 1;
                b[k] = m;
                (
                    eyes.map(|o| {
                        row[k] * (o.y - self.height as f64) + cam.down * (o[2 * k] - m as f64)
                    }),
                    [Grid(lo, a), Grid(b, hi)],
                )
            }
            Column(c, k, j) => {
                if c.iter().any(|&v| v < 0 || v >= self.scene.side) {
                    return Some(BACKGROUND);
                }
                let Some(r) = self.scene.column(c[0], c[1]).get(j) else {
                    return self.build(domain, dir, Fall(c, 0, BACKGROUND));
                };
                if k == 2 {
                    return self.build(domain, dir, Fall(c, r.top, LEAF | (r.lit * 5 + 2)));
                }
                let entry = c[k] + i32::from(dir[k] < 0);
                (edge(k, entry, r.lo), [Side(c, k, j), Column(c, k, j + 1)])
            }
            Side(c, k, j) => {
                let r = &self.scene.column(c[0], c[1])[j];
                let entry = c[k] + i32::from(dir[k] < 0);
                let face = 3 * k as u32 + u32::from(dir[k] < 0);
                (
                    edge(k, entry, r.top),
                    [
                        Fall(c, r.top, LEAF | (r.lit * 5 + 2)),
                        Done(LEAF | (r.lit * 5 + face)),
                    ],
                )
            }
            Fall(c, y, col) => (edge(0, exit(0, c), y), [First(c), Z(c, y, col)]),
            First(c) => (
                eyes.map(|o| {
                    d[0] * (exit(1, c) as f64 - o.z) * sz as f64
                        - d[1] * (exit(0, c) as f64 - o.x) * sx as f64
                }),
                [side(1, c), side(0, c)],
            ),
            Z(c, y, col) => (edge(1, exit(1, c), y), [side(1, c), Done(col)]),
            Done(col) => return Some(col),
        };
        let [first, last] = lines;
        let mut child = [None; 2];
        for i in 0..2 {
            if let Some(part) = domain.side(first, last, if i == 0 { 1. } else { -1. }) {
                child[i] = Some(self.build(part, signs[i], branches[i])?);
            }
        }
        match child {
            [Some(a), Some(b)] if a != b => {
                let index = self.nodes.len() as u32;
                self.nodes.push(Edge {
                    first,
                    last,
                    children: [a, b],
                });
                Some(index)
            }
            [a, b] => a.or(b),
        }
    }
}

pub(super) struct Cache<'a> {
    scene: &'a Scene,
    path: Segment,
    n: usize,
    roots: Vec<u32>,
    edges: Vec<Edge>,
    pub work: usize,
}

impl<'a> Cache<'a> {
    pub fn new(scene: &'a Scene, cam: Camera, shift: DVec3, n: usize) -> Option<Self> {
        if n == 0
            || n > 192
            || cam.eye.y.min(cam.eye.y + shift.y) <= scene.height as f64
            || cam.down.z <= n as f64 * 0.5 * (cam.down.x.abs() + cam.down.y.abs())
        {
            return None;
        }
        let path = Segment { cam, shift };
        let mut b = Builder {
            scene,
            range: path,
            nodes: Vec::new(),
            lo: [0; 2],
            hi: [0; 2],
            height: 0,
            work: 0,
        };
        let mut roots = Vec::with_capacity(n * n);
        let mut work = 0;
        for i in 0..n * n {
            let offset = DVec2::new((i % n) as f64, (i / n) as f64) - n as f64 * 0.5;
            let local = |l: DVec3| DVec3::new(l.x, l.y, l.dot(offset.extend(1.)));
            b.range.cam = Camera {
                x: local(cam.x),
                down: local(cam.down),
                z: local(cam.z),
                ..cam
            };
            b.work = 0;
            roots.push(b.build(Domain::square(), [1, 1], Start)?);
            work += b.work;
        }
        Some(Self {
            scene,
            path,
            n,
            roots,
            edges: b.nodes,
            work,
        })
    }

    pub fn pose(&self, t: f64) -> Camera {
        self.path.pose(t)
    }
    pub fn nodes(&self) -> usize {
        self.edges.len()
    }
    pub fn constant_pixels(&self) -> usize {
        self.roots.iter().filter(|&&v| v & LEAF != 0).count()
    }
    fn colour(&self, id: u32) -> DVec3 {
        if id == BACKGROUND {
            return SKY;
        }
        let index = (id & !LEAF) as usize;
        self.scene.palette[index / 5][index % 5]
    }

    fn integrate(&self, id: u32, t: f64, mut p: Poly, out: &mut Pixel) {
        if id & LEAF != 0 {
            let a = p.area();
            out.rgb += self.colour(id) * a;
            out.area += a;
            return;
        }
        let e = &self.edges[id as usize];
        if let Some(q) = p.take_negative(e.first.lerp(e.last, t)) {
            self.integrate(e.children[0], t, q, out);
        }
        if p.live() {
            self.integrate(e.children[1], t, p, out);
        }
    }

    pub fn frame(&self, t: f64, workers: usize) -> Frame {
        assert!((0.0..=1.0).contains(&t));
        let mut f = Frame::empty(self.n, self.n);
        let len = self.roots.len().div_ceil(workers);
        std::thread::scope(|scope| {
            for (roots, chunk) in self.roots.chunks(len).zip(f.pixels.chunks_mut(len)) {
                scope.spawn(move || {
                    for (&id, p) in roots.iter().zip(chunk) {
                        self.integrate(id, t, Domain::square().p, p);
                    }
                });
            }
        });
        f
    }

    #[cfg(feature = "worktree-shaders")]
    pub fn packed(&self) -> (&[u32], Vec<[u32; 8]>) {
        let mut data = Vec::with_capacity(self.nodes().max(1));
        // Postorder lets us minimise stack depth. When splitting, defer
        // the deeper subtree. Only equal ranks increase the stack bound.
        let mut ranks: Vec<u8> = Vec::with_capacity(self.nodes());
        for e in &self.edges {
            let [x, y] = e.children.map(|id| {
                if id & LEAF != 0 {
                    0
                } else {
                    ranks[id as usize]
                }
            });
            ranks.push(x.max(y) + u8::from(x == y));
            let mut children = e.children;
            let sign: f64 = if x > y {
                children.swap(0, 1);
                -1.
            } else {
                1.
            };
            let [a, b, c] = (sign * e.first).as_vec3().to_array().map(f32::to_bits);
            let [d, f, g] = (sign * e.last).as_vec3().to_array().map(f32::to_bits);
            data.push([a, b, c, children[0], d, f, g, children[1]]);
        }
        if data.is_empty() {
            data.push([0; 8]);
        }
        (&self.roots, data)
    }
}
