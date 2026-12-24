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
fn layers() -> usize { (field::earth::top()+25) as usize }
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
    if r.x < SIDE as u32 && r.z < SIDE as u32 && r.y < layers() as u32 {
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
// Cold Earth pages have no overlap to copy. Partition by horizontal
// stripe so a worker can reuse exact x-edge values through the full
// vertical column, while the grid stays in GPU plane order.
type EarthEdge = [i16; field::earth::TOP as usize + 25];
fn fill_earth_columns(origin: IVec3, recipe: field::Recipe, dst: &mut [u32]) -> Vec<EarthEdge> {
    let workers = std::thread::available_parallelism().map_or(1,usize::from).min(SIDE);
    let mut stripes: Vec<Vec<_>> = (0..workers).map(|_|Vec::new()).collect();
    for plane in dst.chunks_exact_mut(SIDE*SIDE) {
        for (z,row) in plane.chunks_exact_mut(SIDE).enumerate() {
            stripes[z%workers].push(row);
        }
    }
    // The stencil needs one more raw control on each side. Compute
    // each of those columns once as well, without padding every plane.
    let mut halo = vec![[0; field::earth::TOP as usize + 25]; 4 * SIDE];
    let batch = halo.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let mut edges = halo.chunks_mut(batch);
        for (worker, mut rows) in stripes.into_iter().enumerate() {
            let edge = edges.next().unwrap_or_default();
            scope.spawn(move || {
                let column = |x,z| field::earth::raw_column(recipe, origin.x+x, origin.z+z);
                for (k, col) in edge.iter_mut().enumerate() {
                    let i = worker*batch + k;
                    let a = (i%SIDE) as i32;
                    let b = if (i/SIDE)%2==0 { -1 } else { SIDE as i32 };
                    *col = if i<2*SIDE {column(b,a)} else {column(a,b)};
                }
                let depth = rows.len()/layers();
                for (j,z) in (worker..SIDE).step_by(workers).enumerate() {
                    for x in 0..SIDE {
                        let col = column(x as i32,z as i32);
                        for (y,v) in col.into_iter().enumerate() {
                            rows[j+y*depth][x] = v as u16 as u32;
                        }
                    }
                }
            });
        }
    });
    halo
}

fn build(
    origin: IVec3,
    recipe: field::Recipe,
    cached: bool,
    previous: Option<(IVec3, &Grid)>,
) -> Grid {
    build_with_map(origin, recipe, cached, previous, |mixed, _| {
        cache_map(mixed, origin, previous, recipe.highlands)
    })
}

// Immutable flight pages have a different directory. Let them consume
// the sorted mixed tile list directly instead of allocating a temporary
// dense map with one entry per control, only to throw it away.
fn build_with_map(
    origin: IVec3,
    recipe: field::Recipe,
    cached: bool,
    previous: Option<(IVec3, &Grid)>,
    directory: impl FnOnce(Vec<u32>, &mut [u32]) -> Vec<u32>,
) -> Grid {
    // Copy only the density. Acceleration tags depend on local alignment.
    let copy_density = |dst: &mut [u32], g: &Grid, i: usize| {
        for (v, old) in dst.iter_mut().zip(&g.density[i..]) {
            *v = *old & 65535;
        }
    };
    // Climate follows the density buffer on the GPU. Reserve both
    // upfront to avoid a full grid copy when appending the first sample.
    let landscape = recipe.wild && recipe.highlands && field::earth::enabled();
    let controls = || {
        let len = SIDE * SIDE * layers();
        let mut v = Vec::with_capacity(
            len + if recipe.wild {
                habitat::CLIMATE_SIDE.pow(2) + if landscape { SIDE * SIDE } else { 0 }
            } else {
                0
            },
        );
        v.resize(len, 0u32);
        v
    };
    let mut a = controls();
    let mut halo = None;
    if landscape && previous.is_none() && origin.y == -24 {
        halo = Some(fill_earth_columns(origin,recipe,&mut a));
    } else {
        // Use the raw grid's overlap policy. Reused columns never need this
        // certificate. The sentinel disables skipping if a column is missing.
        let mut air = Vec::new();
        if landscape {
            air.resize(SIDE * SIDE, field::earth::TOP as u8);
            fill_controls(origin, &mut air, previous, 1, |_,_,_| {}, |q| {
                field::earth::air_from(recipe.seed, q.x, q.z) as u8
            });
        }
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
                if landscape && (0..field::earth::TOP).contains(&q.y) {
                    let local = q - origin;
                    let index = local.x as usize + SIDE * local.z as usize;
                    if q.y >= i32::from(air[index]) {
                        return (-576i16) as u16 as u32;
                    }
                }
                let d = recipe.raw(q.to_array()) - field::TREND * q.y;
                i16::try_from(d).unwrap() as u16 as u32
            },
        );
    }
    let mut foundation = None;
    if recipe.highlands {
        let raw_at = |p: [i32; 3]| {
            if let Some(i) = grid_index(IVec3::from_array(p) - origin) {
                return i32::from(a[i] as i16);
            }
            if let Some(edge) = &halo {
                let q = IVec3::from_array(p) - origin;
                if (0..layers() as i32).contains(&q.y) {
                    // A face neighbour crosses at most one boundary.
                    let i = if q.x < 0 { q.z as usize }
                        else if q.x >= SIDE as i32 { SIDE + q.z as usize }
                        else if q.z < 0 { 2*SIDE + q.x as usize }
                        else { 3*SIDE + q.x as usize };
                    return i32::from(edge[i][q.y as usize]);
                }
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
            |q| {
                let local = q-origin;
                let inner = (local - IVec3::ONE).as_uvec3();
                if inner.x < SIDE as u32-2 && inner.z < SIDE as u32-2 && inner.y < layers() as u32-2 {
                    let i = (local.x as usize)+SIDE*(local.z as usize+SIDE*local.y as usize);
                    let v = |j:usize| i32::from(a[j] as i16);
                    let neighbours = v(i-1)+v(i+1)+v(i-SIDE)+v(i+SIDE)
                        +v(i-SIDE*SIDE)+v(i+SIDE*SIDE);
                    field::foundation_stencil(v(i),neighbours) as i16
                } else {
                    field::foundation(q.to_array(), raw_at) as i16
                }
            },
        );
        let at = |p: [i32; 3]| {
            if let Some(i) = grid_index(IVec3::from_array(p) - origin) {
                return i32::from(smooth[i]);
            }
            // Beyond the current working set use the unbounded function,
            // including when this position was inside the old window.
            field::foundation(p, |v| recipe.raw(v) - field::TREND * v[1])
        };
        // After the foundation pass the raw buffer is dead. Every output
        // word is replaced, including overlap copied from the old grid.
        fill_controls(origin, &mut a, previous, 0, copy_density, |q| {
            recipe.support(q.to_array(), at) as u16 as u32
        });
        foundation = Some(smooth);
    }

    // Two bits encode whether either sign is possible at a column of
    // four corners. Share each column between the two adjacent tiles.
    let mut mixed = Vec::new();
    let mut signs = [0u8; SIDE];
    let tail = field::bound(10);
    let air_limit = -tail - if landscape { 9984 } else { 0 };
    let classify = |v: u32| {
        let d = i32::from(v as i16) * 1024;
        u8::from(d > air_limit) | (u8::from(d <= tail) << 1)
    };
    for y in 0..layers() - 1 {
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
                        && (23..=if field::earth::enabled(){55}else{27}).contains(&y)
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
        for y in (0..layers() - 1).step_by(n) {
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
        directory(mixed, &mut a)
    } else {
        vec![]
    };
    if recipe.wild {
        habitat::climate(origin, &mut a, recipe.seed);
    }
    // The 64 m process field is independent of the supported density.
    // Keep the original 16-bit climate channels for CPU and GPU ecology.
    if landscape {
        for z in 0..SIDE as i32 {
            for x in 0..SIDE as i32 {
                let v = field::earth::landscape(recipe.seed, origin.x + x, origin.z + z);
                a.push(u32::from_le_bytes(v.map(|w| (255. * w).round() as u8)));
            }
        }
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
    let len = SIDE * SIDE * layers();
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
