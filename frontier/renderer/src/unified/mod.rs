//! Perspective box-filtered first visibility over a bounded native volume.
//! A tile enters through the top plane. Split its remaining screen area only
//! where a voxel boundary changes the next crossing. No per-distance LOD.
#[cfg(feature = "worktree-shaders")]
mod gpu;
mod overhead;
mod polygon;
mod scene;
#[cfg(feature = "worktree-shaders")]
mod study;
mod sweep;
#[cfg(feature = "worktree-shaders")]
pub(super) use study::run;
#[cfg(test)]
mod tests;

use glam::{DVec2, DVec3};
use polygon::Poly;
use scene::{Scene, SKY};

#[derive(Clone, Copy)]
struct Camera {
    eye: DVec3, // native cells relative to the scene
    // Dot each row with (screen x, screen y, 1) for unnormalised directions.
    x: DVec3,
    down: DVec3,
    z: DVec3,
}

impl Camera {
    fn new(eye: DVec3, yaw: f64, depression: f64, roll: f64, focal: f64) -> Self {
        let (s, c) = yaw.to_radians().sin_cos();
        let (d, h) = depression.to_radians().sin_cos();
        let forward = DVec3::new(s * h, -d, c * h);
        let left = DVec3::new(c, 0., -s);
        let up = DVec3::new(s * d, h, c * d);
        let (a, b) = roll.to_radians().sin_cos();
        let dx = (-left * b + up * a) / focal;
        let dy = (-up * b - left * a) / focal;
        let row = |i: usize| DVec3::new(dx[i], dy[i], forward[i]);
        Self {
            eye,
            x: row(0),
            down: -row(1),
            z: row(2),
        }
    }

    fn ray(self, p: DVec2) -> DVec3 {
        let v = p.extend(1.);
        DVec3::new(self.x.dot(v), -self.down.dot(v), self.z.dot(v))
    }

    fn at(self, p: DVec2, height: f64) -> DVec3 {
        let dir = self.ray(p);
        assert!(dir.y < 0. && self.eye.y > height);
        self.eye + dir * ((height - self.eye.y) / dir.y)
    }
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    rgb: DVec3,
    area: f64,
}

struct Frame {
    pixels: Vec<Pixel>,
    width: usize,
    height: usize,
}

impl Frame {
    fn empty(width: usize, height: usize) -> Self {
        Self {
            pixels: vec![Pixel::default(); width * height],
            width,
            height,
        }
    }

    fn render(scene: &Scene, cam: Camera, size: [usize; 2], tile: usize, workers: usize) -> Self {
        let [w, h] = size;
        let mut frame = Self::empty(w, h);
        let offset = DVec2::new(w as f64, h as f64) * 0.5;
        let rows = h.div_ceil(workers);
        std::thread::scope(|scope| {
            for (i, buffer) in frame.pixels.chunks_mut(rows * w).enumerate() {
                scope.spawn(move || {
                    let start = i * rows;
                    let end = (start + rows).min(h);
                    let mut pass = Pass {
                        scene,
                        cam,
                        buffer,
                        width: w,
                        start,
                        offset,
                        entry: 0.,
                    };
                    for y in (start..end).step_by(tile) {
                        for x in (0..w).step_by(tile) {
                            let lo = DVec2::new(x as f64, y as f64) - offset;
                            let hi =
                                DVec2::new((x + tile).min(w) as f64, (y + tile).min(end) as f64)
                                    - offset;
                            pass.trace(Poly::rect(lo, hi));
                        }
                    }
                });
            }
        });
        frame
    }
}

struct Pass<'a> {
    scene: &'a Scene,
    cam: Camera,
    buffer: &'a mut [Pixel],
    width: usize,
    start: usize,
    entry: f64,
    offset: DVec2,
}

#[derive(Clone, Copy)]
struct March {
    step: [i32; 2],
    // Positive direction magnitudes on this part of the tile.
    d: [DVec3; 2],
    origin: [f64; 2],
}

#[derive(Clone, Copy)]
struct Entry {
    axis: usize, // 0 = x, 1 = z, 2 = top
    distance: f64,
}

impl Pass<'_> {
    fn trace(&mut self, mut p: Poly) {
        // The beam is convex between two depth planes. All traversed
        // columns lie inside the combined XZ bounds of the eight corners.
        // Drop the common empty prefix once for the entire tile.
        self.entry = self.scene.height as f64;
        if self.scene.accelerated {
            let mut min = DVec3::splat(f64::INFINITY);
            let mut max = -min;
            for &v in p.points() {
                for h in [0., self.entry] {
                    let q = self.cam.at(v, h);
                    min = min.min(q);
                    max = max.max(q);
                }
            }
            let low = min.floor().as_ivec3();
            let high = max.floor().as_ivec3();
            let side = self.scene.side;
            if low.x >= 1 && low.z >= 1 && high.x < side - 1 && high.z < side - 1 {
                let mut highest = 0;
                for z in low.z - 1..=high.z + 1 {
                    for x in low.x - 1..=high.x + 1 {
                        if let Some(v) = self.scene.column(x, z).first() {
                            highest = highest.max(v.top);
                        }
                    }
                }
                self.entry = highest as f64;
            }
        }
        let mut lo = [i32::MAX; 2];
        let mut hi = [i32::MIN; 2];
        for &v in p.points() {
            let a = self.cam.at(v, self.entry);
            for (k, f) in [a.x, a.z].into_iter().enumerate() {
                assert!(
                    f >= 0. && f < self.scene.side as f64,
                    "top entry outside volume {a:?}"
                );
                lo[k] = lo[k].min(f.floor() as i32);
                hi[k] = hi[k].max(f.floor() as i32);
            }
        }
        if let Some(q) = p.take_negative(self.cam.x) {
            self.sign_z(q, lo, hi, -1);
        }
        if p.live() {
            self.sign_z(p, lo, hi, 1);
        }
    }

    fn sign_z(&mut self, mut p: Poly, lo: [i32; 2], hi: [i32; 2], sx: i32) {
        for sz in [-1, 1] {
            let q = if sz < 0 {
                let Some(q) = p.take_negative(self.cam.z) else {
                    continue;
                };
                q
            } else if p.live() {
                std::mem::replace(&mut p, Poly::empty())
            } else {
                break;
            };
            let m = March {
                step: [sx, sz],
                d: [self.cam.x * sx as f64, self.cam.z * sz as f64],
                origin: [self.cam.eye.x, self.cam.eye.z],
            };
            self.enter(q, lo, hi, &m);
        }
    }

    // Cut the tile at the projected grid lines of the top plane.
    fn enter(&mut self, mut p: Poly, mut lo: [i32; 2], hi: [i32; 2], m: &March) {
        if lo == hi {
            self.column(
                p,
                lo,
                m,
                Entry {
                    axis: 2,
                    distance: 0.,
                },
            );
            return;
        }
        let k = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
        let mid = (hi[k] + lo[k] + 1) / 2;
        let line = [self.cam.x, self.cam.z][k] * (self.cam.eye.y - self.entry)
            + self.cam.down * (m.origin[k] - mid as f64);
        if let Some(q) = p.take_negative(line) {
            let mut left = hi;
            left[k] = mid - 1;
            self.enter(q, lo, left, m);
        }
        if p.live() {
            lo[k] = mid;
            self.enter(p, lo, hi, m);
        }
    }

    // A side entry has y = eye.y - distance * down / d[axis].
    // Split at *occupied* interval boundaries, skipping all intervening air.
    fn column(&mut self, mut p: Poly, cell: [i32; 2], m: &March, e: Entry) {
        let [x, z] = cell;
        let scene = self.scene;
        if x < 0 || z < 0 || x >= scene.side || z >= scene.side {
            self.paint(p, SKY);
            return;
        }
        let runs = scene.column(x, z);
        let cam = self.cam;
        let entry_line = |y: i32| cam.down * e.distance - m.d[e.axis] * (cam.eye.y - y as f64);
        for run in runs {
            if e.axis == 2 {
                self.fall(p, cell, m, run.top, scene.palette[run.lit as usize][2]);
                return;
            }
            // Portion entering above this run's lower end. Some of it
            // already touches a side. The rest descends through open air.
            if let Some(mut q) = p.take_negative(entry_line(run.lo)) {
                if let Some(above) = q.take_negative(entry_line(run.top)) {
                    self.fall(above, cell, m, run.top, scene.palette[run.lit as usize][2]);
                }
                if q.live() {
                    let face = e.axis * 2 + usize::from(m.step[e.axis] < 0);
                    self.paint(q, scene.palette[run.lit as usize][[0, 1, 3, 4][face]]);
                }
            }
            if !p.live() {
                return;
            }
        }
        self.fall(p, cell, m, 0, SKY);
    }

    fn fall(&mut self, mut p: Poly, cell: [i32; 2], m: &March, y: i32, colour: DVec3) {
        let dist = |k: usize| {
            let face = cell[k] + i32::from(m.step[k] > 0);
            (face as f64 - m.origin[k]) * m.step[k] as f64
        };
        let dx = dist(0);
        let dz = dist(1);
        let drop = self.cam.eye.y - y as f64;
        // Project the two far edges of the column. A point crossing both
        // sides before reaching y goes through the nearer one first.
        if let Some(mut x_first) = p.take_negative(self.cam.down * dx - m.d[0] * drop) {
            if let Some(z_first) = x_first.take_negative(m.d[0] * dz - m.d[1] * dx) {
                self.column(
                    z_first,
                    [cell[0], cell[1] + m.step[1]],
                    m,
                    Entry {
                        axis: 1,
                        distance: dz,
                    },
                );
            }
            if x_first.live() {
                self.column(
                    x_first,
                    [cell[0] + m.step[0], cell[1]],
                    m,
                    Entry {
                        axis: 0,
                        distance: dx,
                    },
                );
            }
        }
        if let Some(z_first) = p.take_negative(self.cam.down * dz - m.d[1] * drop) {
            self.column(
                z_first,
                [cell[0], cell[1] + m.step[1]],
                m,
                Entry {
                    axis: 1,
                    distance: dz,
                },
            );
        }
        if p.live() {
            self.paint(p, colour);
        }
    }

    fn paint(&mut self, mut p: Poly, colour: DVec3) {
        let (min, max) = p.bounds();
        let lo = (min + self.offset).floor().as_uvec2();
        let hi = (max + self.offset).ceil().as_uvec2();
        for y in lo.y as usize..hi.y as usize {
            let mut row = if y + 1 == hi.y as usize {
                std::mem::replace(&mut p, Poly::empty())
            } else if let Some(row) =
                p.take_negative(DVec3::new(0., 1., self.offset.y - (y + 1) as f64))
            {
                row
            } else {
                continue;
            };
            for x in lo.x as usize..hi.x as usize {
                let area = if x + 1 == hi.x as usize {
                    row.area()
                } else if let Some(q) =
                    row.take_negative(DVec3::new(1., 0., self.offset.x - (x + 1) as f64))
                {
                    q.area()
                } else {
                    continue;
                };
                let pixel = &mut self.buffer[(y - self.start) * self.width + x];
                pixel.area += area;
                pixel.rgb += area * colour;
                if !row.live() {
                    break;
                }
            }
            if !p.live() {
                break;
            }
        }
    }
}
