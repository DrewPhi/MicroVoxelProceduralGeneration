// Shared by the standalone viewer and the in-game terrain pass.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    size: [u32; 4],
    origin: [i32; 4],
    sunlight: [f32; 4],
    drift: [f32; 4],
    weather: [f32; 4],
    shadow: [f32; 4],
    crowns: [[i32; 4]; 128],
}

const SIDE: usize = 225;
const LAYERS: usize = 49;
// At multiples of 1024 every coarse contribution is exactly divisible by
// 1024. Dyadic subdivision preserves the affine interpolant on each simplex.
struct Grid {
    foundation: Option<Vec<i16>>,
    density: Vec<u32>,
    // Tile-to-slot lookup, update count, capacity, then tiles needing expansion.
    map: Vec<u32>,
}
fn grid_index(r: IVec3) -> Option<usize> {
    let r = r.as_uvec3();
    if r.x < SIDE as u32 && r.z < SIDE as u32 && r.y < LAYERS as u32 {
        Some(r.x as usize + SIDE * (r.z as usize + SIDE * r.y as usize))
    } else {
        None
    }
}
fn fill_controls<T: Send>(
    origin: IVec3,
    data: &mut [T],
    previous: Option<(IVec3, &Grid)>,
    border: usize,
    reuse: impl Fn(&mut [T], &Grid, usize) + Sync,
    value: impl Fn(IVec3) -> T + Sync,
) {
    let overlap = previous.and_then(|(old, g)| {
        let delta = origin - old;
        let lo = (border as i32 - delta.x).max(0);
        let hi = ((SIDE - border) as i32 - delta.x).min(SIDE as i32);
        (lo < hi).then_some((old, g, lo as usize, hi as usize))
    });
    // Interleave bands of complete rows. The expensive support searches
    // cluster at intermediate elevations, and a streaming shift can put
    // all new columns along a single side of the grid.
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(SIDE);
    const ROWS: usize = 8;
    let mut bands: Vec<Vec<_>> = (0..workers).map(|_| Vec::new()).collect();
    for (i, part) in data.chunks_mut(SIDE * ROWS).enumerate() {
        bands[i % workers].push((i * ROWS, part));
    }
    std::thread::scope(|s| {
        let value = &value;
        let reuse = &reuse;
        for parts in bands {
            s.spawn(move || {
                for (base, part) in parts {
                    for (index, row) in part.chunks_mut(SIDE).enumerate() {
                        let j = base + index;
                        let start = origin + IVec3::new(0, (j / SIDE) as i32, (j % SIDE) as i32);
                        let fill = |dst: &mut [T], x: usize| {
                            let p = start + IVec3::X * x as i32;
                            for (k, v) in dst.iter_mut().enumerate() {
                                *v = value(p + IVec3::X * k as i32);
                            }
                        };
                        if let Some((old, g, lo, hi)) = overlap {
                            let q = start - old + IVec3::X * lo as i32;
                            if (border as i32..(SIDE - border) as i32).contains(&q.z) {
                                if let Some(i) = grid_index(q) {
                                    fill(&mut row[..lo], 0);
                                    reuse(&mut row[lo..hi], g, i);
                                    fill(&mut row[hi..], hi);
                                    continue;
                                }
                            }
                        }
                        fill(row, 0);
                    }
                }
            });
        }
    });
}
fn build(
    origin: IVec3,
    recipe: field::Recipe,
    cached: bool,
    previous: Option<(IVec3, &Grid)>,
) -> Grid {
    // Copy only the density. Acceleration tags depend on local alignment.
    let copy_density = |dst: &mut [u32], g: &Grid, i: usize| {
        for (v, old) in dst.iter_mut().zip(&g.density[i..]) {
            *v = *old & 65535;
        }
    };
    // Climate follows the density buffer on the GPU. Reserve both
    // upfront to avoid a full grid copy when appending the first sample.
    let controls = || {
        let len = SIDE * SIDE * LAYERS;
        let mut v = Vec::with_capacity(
            len + if recipe.wild {
                habitat::CLIMATE_SIDE.pow(2)
            } else {
                0
            },
        );
        v.resize(len, 0u32);
        v
    };
    let mut a = controls();
    // Only the one-cell border of the overlap feeds a new foundation
    // stencil. Its interior stays zero in this temporary raw buffer.
    fill_controls(
        origin,
        &mut a,
        previous,
        usize::from(recipe.highlands),
        |dst, g, i| {
            if !recipe.highlands {
                copy_density(dst, g, i);
            }
        },
        |q| {
            let d = recipe.raw(q.to_array()) - field::TREND * q.y;
            i16::try_from(d).unwrap() as u16 as u32
        },
    );
    let mut foundation = None;
    if recipe.highlands {
        let raw_at = |p: [i32; 3]| {
            if let Some(i) = grid_index(IVec3::from_array(p) - origin) {
                return i32::from(a[i] as i16);
            }
            recipe.raw(p) - field::TREND * p[1]
        };
        let mut smooth = vec![0i16; a.len()];
        fill_controls(
            origin,
            &mut smooth,
            previous,
            0,
            |dst, g, i| {
                dst.copy_from_slice(&g.foundation.as_ref().unwrap()[i..i + dst.len()]);
            },
            |q| field::foundation(q.to_array(), raw_at) as i16,
        );
        let at = |p: [i32; 3]| {
            if let Some(i) = grid_index(IVec3::from_array(p) - origin) {
                return i32::from(smooth[i]);
            }
            // Beyond the current working set use the unbounded function,
            // including when this position was inside the old window.
            field::foundation(p, |v| recipe.raw(v) - field::TREND * v[1])
        };
        let mut result = controls();
        fill_controls(origin, &mut result, previous, 0, copy_density, |q| {
            field::supported(q.to_array(), at) as u16 as u32
        });
        foundation = Some(smooth);
        a = result;
    }

    // Two bits encode whether either sign is possible at a column of
    // four corners. Share each column between the two adjacent tiles.
    let mut mixed = Vec::new();
    let mut signs = [0u8; SIDE];
    let classify = |v: u32| {
        let d = i32::from(v as i16) * 1024;
        u8::from(d > -field::bound(10)) | (u8::from(d <= field::bound(10)) << 1)
    };
    for y in 0..LAYERS - 1 {
        for z in 0..SIDE - 1 {
            let base = SIDE * (z + SIDE * y);
            let block = &a[base..base + SIDE * SIDE + 2 * SIDE];
            for x in 0..SIDE {
                signs[x] = classify(block[x])
                    | classify(block[x + SIDE])
                    | classify(block[x + SIDE * SIDE])
                    | classify(block[x + SIDE * SIDE + SIDE]);
            }
            for x in 0..SIDE - 1 {
                let i = base + x;
                let tag = signs[x] | signs[x + 1];
                if tag == 2 {
                    // An empty tile immediately over a possible root
                    // may still contain its crown. Keep these out of
                    // empty ancestors without allocating a rock brick.
                    let canopy = recipe.highlands
                        && (23..=if field::earth::enabled(){32}else{27}).contains(&y)
                        && a[i - SIDE * SIDE] >> 16 == 0
                        // At the bottom of the highest 16 m layer, the
                        // quarter-knot is a convex combination of these
                        // four values. Octaves 9 and 8 can add at most
                        // 2*31+31, plus the bounded curvature correction.
                        && [0, 1, SIDE, SIDE + 1].into_iter().any(|d| {
                            i32::from(a[i+d-SIDE*SIDE] as i16) + 3*i32::from(a[i+d] as i16) + 93 + field::CURVE > 14
                        });
                    a[i] |= if canopy { 1 << 31 } else { 1 << 16 };
                } else if cached && tag == 3 {
                    mixed.push(i as u32);
                }
            }
        }
    }
    // Store the largest aligned, entirely empty ancestor on every leaf.
    for level in (1..=4).rev() {
        let n = 1usize << level;
        for y in (0..LAYERS - 1).step_by(n) {
            for z in (0..SIDE - 1).step_by(n) {
                for x in (0..SIDE - 1).step_by(n) {
                    let i = x + z * SIDE + y * SIDE * SIDE;
                    // Aligned descendants of a certified ancestor
                    // are already tagged. A solid or crown first
                    // child rules out this entire candidate.
                    if a[i] >> 16 != 1 {
                        continue;
                    }
                    let rows = || {
                        (0..n).flat_map(move |dy| {
                            (0..n).map(move |dz| i + dy * SIDE * SIDE + dz * SIDE)
                        })
                    };
                    if rows().all(|j| a[j..j + n].iter().all(|v| v >> 16 == 1)) {
                        for j in rows() {
                            for v in &mut a[j..j + n] {
                                *v = (*v & 65535) | ((level + 1) << 16);
                            }
                        }
                    }
                }
            }
        }
    }
    let map = if cached {
        cache_map(mixed, origin, previous, recipe.highlands)
    } else {
        vec![]
    };
    if recipe.wild {
        habitat::climate(origin, &mut a, recipe.seed);
    }
    Grid {
        density: a,
        map,
        foundation,
    }
}
// Prepare immutable density and a private copy source on the worker.
// The shared slot map must only change when the new view is committed.
struct Upload {
    grid: wgpu::Buffer,
    slots: Option<wgpu::Buffer>,
}
impl Grid {
    fn upload(&self, device: &wgpu::Device) -> Upload {
        let buffer = |data: &[u32], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                usage,
                contents: bytemuck::cast_slice(data),
            })
        };
        Upload {
            grid: buffer(&self.density, wgpu::BufferUsages::STORAGE),
            slots: (!self.map.is_empty()).then(|| buffer(&self.map, wgpu::BufferUsages::COPY_SRC)),
        }
    }
}
// Keep the active grid bound until its replacement covers both primary
// rays and the sun probes. Only the entering slabs need new noise samples.
#[derive(Default)]
struct Stream {
    data: Option<Grid>,
    pending: Option<std::thread::JoinHandle<(IVec3, Grid, Upload)>>,
}
impl Stream {
    fn update(
        &mut self,
        device: &wgpu::Device,
        base: IVec3,
        origin: IVec3,
        recipe: field::Recipe,
        cached: bool,
    ) -> Result<Option<(IVec3, Upload)>> {
        let desired = IVec3::new(base.x - 112, -24, base.z - 112);
        let shift = |from: IVec3| (desired - from).abs().max_element();
        // Sun and portal lighting need five knots beyond the farthest
        // visible sample, even during a reversal while the worker runs.
        let margin = if recipe.highlands { 12 } else { 16 };
        if let Some(job) = &self.pending {
            if !job.is_finished() && shift(origin) <= margin {
                return Ok(None);
            }
            let (ready, grid, upload) = self
                .pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| "terrain worker failed")?;
            self.data = Some(grid);
            if shift(ready) <= margin {
                return Ok(Some((ready, upload)));
            }
            // A teleport outran the worker. Refill synchronously at the new eye.
            // The abandoned grid has never populated its GPU slots.
            self.data = Some(build(desired, recipe, cached, None));
            return Ok(Some((desired, self.data.as_ref().unwrap().upload(device))));
        }
        if self.data.is_none() || shift(origin) > margin {
            self.data = Some(build(
                desired,
                recipe,
                cached,
                self.data.as_ref().map(|v| (origin, v)),
            ));
            return Ok(Some((desired, self.data.as_ref().unwrap().upload(device))));
        }
        let lead = IVec3::splat(margin / 4);
        if shift(origin) >= margin / 2 {
            let desired = desired + (desired - origin).clamp(-lead, lead);
            let grid = self.data.take().unwrap();
            let device = device.clone();
            self.pending = Some(std::thread::spawn(move || {
                let next = build(desired, recipe, cached, Some((origin, &grid)));
                let upload = next.upload(&device);
                (desired, next, upload)
            }));
        }
        Ok(None)
    }
}
// One 5^3 brick for each ambiguous 64 m tile. The prefix stores
// tile -> brick, followed by the inverse map for the expansion kernel.
fn cache_map(
    mixed: Vec<u32>,
    origin: IVec3,
    previous: Option<(IVec3, &Grid)>,
    curved: bool,
) -> Vec<u32> {
    let len = SIDE * SIDE * LAYERS;
    let mut map = vec![u32::MAX; len];
    let mut occupied = vec![false; previous.map_or(0, |(_, g)| g.map[len + 1] as usize)];
    let mut new = mixed;
    if let Some((old, g)) = previous {
        // The outer ring lacks one horizontal neighbor for the curvature
        // stencil. Regenerate before it can become interior.
        let halo = usize::from(curved);
        new.retain(|&i| {
            let i = i as usize;
            let ox = ((i % SIDE) as i32 + origin.x - old.x) as usize;
            let oz = ((i / SIDE % SIDE) as i32 + origin.z - old.z) as usize;
            if ox >= halo && oz >= halo && ox < SIDE - 1 - halo && oz < SIDE - 1 - halo {
                let y = i / (SIDE * SIDE);
                let slot = g.map[ox + SIDE * (oz + SIDE * y)];
                occupied[slot as usize] = true;
                map[i] = slot;
                return false;
            }
            true
        });
    }
    let count = occupied.iter().filter(|v| **v).count() + new.len();
    let capacity = if count > occupied.len() {
        // A larger allocation has no valid contents. Rebuild every slot.
        if !occupied.is_empty() {
            new.extend(
                map.iter()
                    .enumerate()
                    .filter(|(_, b)| **b != u32::MAX)
                    .map(|(i, _)| i as u32),
            );
        }
        occupied.clear();
        count + count / 8
    } else {
        occupied.len()
    };
    let mut free = (0..capacity).filter(|&i| !occupied.get(i).copied().unwrap_or(false));
    for &tile in &new {
        map[tile as usize] = free.next().unwrap() as u32;
    }
    map.push(new.len() as u32);
    map.push(capacity as u32);
    map.extend(new);
    map
}
