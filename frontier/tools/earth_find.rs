//! Locate an opening on an arbitrary seed. This file lives in the camera
//! tool only. The world never sees these scores or coordinates.
use super::{field, section, Recipe};
use std::io;

const SIDE: i32 = 56;
const LEVELS: i32 = super::LEVELS as i32;

#[derive(Clone, Copy)]
struct View {
    site: [i32; 3], // 64 m controls, y relative to the rock datum
    out: [i32; 2],
    length: i32,
    back: i32, // distance from site to the far camera, in controls
    score: i32,
}
struct Area {
    start: [i32; 2],
    rock: Vec<i16>,
    top: Vec<i32>,
}
impl Area {
    fn new(recipe: Recipe, x: i32, z: i32) -> Self {
        let rock = section(recipe, x, z, SIDE);
        let top = rock
            .chunks_exact(LEVELS as usize)
            .map(|v| v.iter().rposition(|&d| d > -40).map_or(-1, |y| y as i32))
            .collect();
        Self {
            start: [x - SIDE / 2, z - SIDE / 2],
            rock,
            top,
        }
    }
    fn candidates(&self, mode: &str) -> Vec<View> {
        let mut result = Vec::new();
        let arch = mode == "arch";
        let directions = [
            [0, 1],
            [0, -1],
            [1, 0],
            [-1, 0],
            [1, 1],
            [-1, 1],
            [1, -1],
            [-1, -1],
        ];
        let axes = if arch {
            &directions[..]
        } else {
            &directions[..4]
        };
        for z in 4..SIDE - 4 {
            for x in 4..SIDE - 4 {
                let idx = |dx, dz| (x + dx + (z + dz) * SIDE) as usize;
                let top = self.top[idx(0, 0)];
                let site = |h| [x + self.start[0], h - 1, z + self.start[1]];
                if top < 0 || top >= LEVELS - 5 {
                    continue;
                }
                for &[dx, dz] in axes {
                    let sky = |t| self.top[idx(t * dx, t * dz)];
                    let side = |t: i32| self.top[idx(t * dz, -t * dx)];
                    if mode == "ravine" {
                        // High banks must flank the same short, open reach.
                        let relief = side(2).min(side(-2)) - top;
                        let rim = side(1).min(side(-1)) - top;
                        if relief < 2 || rim < 1 || sky(1) > top + 1 || sky(-1) > top + 1 {
                            continue;
                        }
                        let head = sky(4) - top;
                        let level = (top + 3).max(sky(1) + 2).max(sky(2) + 1);
                        let score = 6 * relief.min(7)
                            + 4 * rim.min(5)
                            + head.clamp(-3, 4)
                            + 2 * (side(3).min(side(-3)) - top).clamp(0, 4)
                            - 2 * (sky(-2) - top).abs()
                            - 2 * (sky(2) - top).abs();
                        result.push(View {
                            site: site(level),
                            out: [dx, dz],
                            length: 2,
                            back: 0,
                            score,
                        });
                        continue;
                    }
                    // The cavern camera needs a second roofed column.
                    // An open arch can span a narrow rib in just one.
                    let end = if arch { top } else { top.min(sky(-1)) };
                    for h in (sky(1) + 1).max(0)..end {
                        let d = |u, v| self.rock[idx(u, v) * LEVELS as usize + h as usize] as i32;
                        let axis = |t| d(t * dx, t * dz);
                        let clear = -axis(-1).max(axis(0)).max(axis(1));
                        if clear < if arch { 35 } else { 58 } {
                            continue;
                        }
                        let strong_roof = |t| {
                            let base = idx(t * dx, t * dz) * LEVELS as usize;
                            self.rock[base + (h + 1) as usize..base + LEVELS as usize]
                                .iter()
                                .any(|&a| a >= 48)
                        };
                        if !strong_roof(0) || (!arch && !strong_roof(-1)) {
                            continue;
                        }
                        let length = if sky(2) < h && axis(2) < -64 { 2 } else { 1 };
                        let depth = (2..=4).take_while(|t| axis(-t) < -55).count() as i32;
                        let through = depth > 0 && sky(-1 - depth) < h;
                        // A high shelf on one side of an open valley also
                        // has a roof. Prefer a passage with rock to both
                        // sides at eye level, including at the far camera.
                        let walls = |t: i32| {
                            let flank = |s: i32| {
                                (1..=2).any(|k| d(t * dx + s * k * dz, t * dz - s * k * dx) > 48)
                            };
                            i32::from(flank(-1)) + i32::from(flank(1))
                        };
                        let enclosure = walls(0) + walls(-1);
                        // An arch needs a second open approach on this same
                        // axis. Look for the first exit before a bend or wall.
                        let back = if arch {
                            let Some(r) = (1..=depth + 1).find(|&r| sky(-r) < h) else {
                                continue;
                            };
                            if walls(0) < 2 && !(strong_roof(-1) && walls(-1) == 2) {
                                continue;
                            }
                            // Leave room to see a small opening on approach.
                            if r < 4 && sky(-r - 1) < h {
                                r + 1
                            } else {
                                r
                            }
                        } else {
                            1
                        };
                        let vista = if arch {
                            3 * (h - sky(-back)).min(5)
                                + 2 * (h - sky(2)).clamp(-3, 5)
                                + h.min(18)
                                + 4 * back
                        } else {
                            0
                        };
                        let score = vista
                            + 7 * length
                            + 15 * i32::from(through && enclosure >= 3)
                            + 8 * enclosure
                            + 5 * i32::from(strong_roof(-2) && depth >= 1)
                            + 3 * depth
                            + clear.min(260) / 22
                            + 2 * (h - sky(1)).min(4)
                            + (top - h).min(3);
                        let view = View {
                            site: site(h),
                            out: [dx, dz],
                            length,
                            back,
                            score,
                        };
                        result.push(view);
                        if arch && back < 3 && sky(-back - 1) < h {
                            result.push(View {
                                back: back + 1,
                                ..view
                            });
                        }
                    }
                }
            }
        }
        result.sort_by_key(|c| -c.score);
        result
    }
}

impl View {
    // A clear line can run so far below a vault that the arch isn't
    // visible at launch. Rank the framing at a few off-axis directions
    // only after checking the full-resolution flight path.
    fn framing(self, field: &mut field::Sampler) -> i32 {
        let [x, y, z] = self.site.map(|v| v * 1024);
        let [dx, dz] = self.out;
        let start = self.back * 1024;
        let distance = start + self.length * 1024;
        let mut hit = |side: i32, rise: i32, end: i32| {
            (32..=end).step_by(32).any(|t| {
                let along = t - start;
                let offset = side * t / 100;
                field.highlands_solid([
                    x + dx * along + dz * offset,
                    y + rise * t / 100,
                    z + dz * along - dx * offset,
                ])
            })
        };
        let up = if dx * dz == 0 { 50 } else { 70 };
        let roof = hit(0, up, distance);
        let flanks = i32::from(hit(-56, 0, distance)) + i32::from(hit(56, 0, distance));
        let beyond = !hit(0, 0, distance + 2048);
        let light = !hit(0, up / 6, distance + 4096);
        45 * i32::from(roof) + 10 * flanks + 25 * i32::from(beyond) + 25 * i32::from(light)
    }

    fn clear(self, field: &mut field::Sampler, mode: &str) -> bool {
        let [x, y, z] = self.site.map(|v| v * 1024);
        let [dx, dz] = self.out;
        let eye = |t, dy| [x + dx * t, y + dy, z + dz * t];
        let back = -1024 * self.back;
        let front = 1024 * self.length;
        if mode == "ravine" {
            // Require an unobstructed view past the centre of the reach
            // before allowing the ray to meet either the floor or a bend.
            for t in 0..=192 * 16 {
                if field.highlands_solid(eye(128 * 16 - t, -t * 126 / 276)) {
                    return false;
                }
            }
        } else {
            // Verify the actual native path from the roofed interior to
            // the open air. This is an inspection ray, not a player hull.
            for t in back..=front {
                let p = eye(t, 0);
                if field.highlands_solid(p) {
                    return false;
                }
                // For a through flight, also check four rays 2 m away.
                if mode == "arch" {
                    for d in [-32_i32, 32] {
                        let lateral = if dx * dz == 0 { d } else { d.signum() * 23 };
                        if field.highlands_solid(eye(t, d))
                            || field.highlands_solid([
                                p[0] + lateral * dz,
                                p[1],
                                p[2] - lateral * dx,
                            ])
                        {
                            return false;
                        }
                    }
                }
            }
            // The section survey stops below the highest possible summit.
            // Check the full column at the exterior camera.
            for t in [front, back] {
                if t == back && mode != "arch" {
                    continue;
                }
                for dy in 1..=(field::earth::TOP * 1024 - y) {
                    if field.highlands_solid(eye(t, dy)) {
                        return false;
                    }
                }
            }
        }
        // Keep the viewpoint above a potential stand of trees. In a
        // cavern test below the eye, not above the highest surface.
        for t in [back, front] {
            for d in (0..=352).step_by(8) {
                if field.highlands_solid(eye(t, -d)) {
                    return false;
                }
            }
        }
        true
    }
    fn report(self, mode: &str) {
        let [x, y, z] = self.site.map(|v| v * 64);
        let [dx, dz] = self.out;
        let position = |d, h| format!("{},{},{}", x + dx * d, y + 90 + h, z + dz * d);
        let (eye, aim) = match mode {
            "ravine" => (position(128, 0), position(-148, -126)),
            "cavern" => (position(-64, 0), position(64, 0)),
            "arch" => (position(-64 * self.back, 0), position(64 * self.length, 0)),
            _ => (position(64 * self.length, 0), position(-32, 0)),
        };
        let azimuth = (dx as f64).atan2(dz as f64).to_degrees() as i32;
        println!(
            "{eye} {aim} {} {}",
            (azimuth + 52).rem_euclid(360),
            if mode == "ravine" { 38 } else { 20 }
        );
    }
}

fn regions(recipe: Recipe, arch: bool) -> Vec<[i32; 2]> {
    let count = if arch { 768 } else { 72 };
    let mut sites: Vec<_> = (0..count)
        .map(|region| {
            let coord = |k| (recipe.site_hash([region, 47, k], 753) % 2801) as i32 - 1400;
            if region == 0 {
                [0, 0]
            } else {
                [coord(0), coord(1)]
            }
        })
        .collect();
    if arch {
        // Through routes need relief on both sides of a narrow ridge.
        // The cheap air bound is only a regional ranking heuristic. Every
        // candidate still goes through the supported field and native rays.
        sites.sort_by_cached_key(|&[x, z]| {
            let mut lo = field::earth::TOP;
            let mut hi = 0;
            for dx in [-20, 0, 20] {
                for dz in [-20, 0, 20] {
                    let ceiling = field::earth::air_from(recipe.seed, x + dx, z + dz);
                    lo = lo.min(ceiling);
                    hi = hi.max(ceiling);
                }
            }
            -(hi.min(42) + 2 * (hi - lo))
        });
        sites.truncate(72);
    }
    sites
}

pub fn locate(seed: u32, mode: &str) -> io::Result<()> {
    if !matches!(mode, "cave" | "cavern" | "ravine" | "arch") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected cave, cavern, ravine or arch",
        ));
    }
    let recipe = Recipe {
        seed,
        highlands: true,
        oblique: true,
        wild: true,
    };
    let (budget, target) = match mode {
        "ravine" => (10, 42),
        "arch" => (28, 193),
        _ => (16, 79),
    };
    let mut best = None;
    for (region, [x, z]) in regions(recipe, mode == "arch").into_iter().enumerate() {
        let areas = Area::new(recipe, x, z);
        let mut sampler = field::Sampler::new(recipe);
        for mut v in areas.candidates(mode).into_iter().take(12) {
            if v.clear(&mut sampler, mode) {
                if mode == "arch" {
                    v.score += v.framing(&mut sampler);
                }
                if best.map_or(true, |b: View| v.score > b.score) {
                    best = Some(v);
                }
                if mode != "arch" {
                    break;
                }
            }
        }
        if let Some(view) = best {
            if region + 1 >= budget || view.score >= target {
                view.report(mode);
                return Ok(());
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No clear approach found in the sampled regions",
    ))
}
