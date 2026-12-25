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
    native: NativeEye,
    previous_patch: [i32; 4],
    sky_controls: [f32; 4],
    current_patch: [i32; 4],
    solver: [[f32; 4]; 3],
}

// Keep the integer address independent of f32 world-coordinate precision.
// The low part is a Q19 fraction measured from the lower voxel corner.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct NativeEye {
    cell: [i32; 4],
    phase: [i32; 4],
}

const SIDE: usize = 225;
fn layers() -> usize {
    (field::earth::top() + 25) as usize
}
// At multiples of 1024 every coarse contribution is exactly divisible by
// 1024. Dyadic subdivision preserves the affine interpolant on each simplex.
struct Grid {
    foundation: Option<Vec<i16>>,
    density: Vec<u32>,
    // Local windows use a ranked mask directory. Flight pages supply their own.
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
// Partition Earth by horizontal stripe so a worker can reuse exact
// x-edge values through the full column in GPU plane order.
type EarthEdge = [i16; field::earth::TOP as usize + 25];
fn fill_earth_columns(
    origin: IVec3,
    recipe: field::Recipe,
    dst: &mut [u32],
    shift: Option<IVec3>,
) -> Vec<EarthEdge> {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(SIDE);
    let mut stripes: Vec<Vec<_>> = (0..workers).map(|_| Vec::new()).collect();
    for plane in dst.chunks_exact_mut(SIDE * SIDE) {
        for (z, row) in plane.chunks_exact_mut(SIDE).enumerate() {
            stripes[z % workers].push(row);
        }
    }
    // The stencil needs one more raw control on each side. Compute
    // each of those columns once as well, without padding every plane.
    let mut halo = vec![[0; field::earth::TOP as usize + 25]; 4 * SIDE];
    let mut edges: Vec<Vec<_>> = (0..workers).map(|_| Vec::new()).collect();
    for (i, edge) in halo.iter_mut().enumerate() {
        edges[i % workers].push((i, edge));
    }
    // Every foundation in the old horizontal window is already exact.
    // New foundations read one raw neighbour into that window. The
    // exterior halo is needed only alongside *new* foundations.
    let needed = move |x: i32, z: i32| {
        let Some(d) = shift else { return true };
        let last = SIDE as i32 - 1;
        let ox = x + d.x;
        let oz = z + d.z;
        ox < i32::from(x > 0)
            || ox > last - i32::from(x < last)
            || oz < i32::from(z > 0)
            || oz > last - i32::from(z < last)
    };
    std::thread::scope(|scope| {
        for (worker, (mut rows, edge)) in stripes.into_iter().zip(edges).enumerate() {
            scope.spawn(move || {
                let column = |x, z| field::earth::raw_column(recipe, origin.x + x, origin.z + z);
                for (i, col) in edge {
                    let a = (i % SIDE) as i32;
                    let b = if (i / SIDE) % 2 == 0 { -1 } else { SIDE as i32 };
                    let (x, z) = if i < 2 * SIDE { (b, a) } else { (a, b) };
                    let last = SIDE as i32 - 1;
                    if needed(x.clamp(0, last), z.clamp(0, last)) {
                        *col = column(x, z);
                    }
                }
                let depth = rows.len() / layers();
                for (j, z) in (worker..SIDE).step_by(workers).enumerate() {
                    for x in 0..SIDE {
                        if !needed(x as i32, z as i32) {
                            continue;
                        }
                        let col = column(x as i32, z as i32);
                        for (y, v) in col.into_iter().enumerate() {
                            rows[j + y * depth][x] = v as u16 as u32;
                        }
                    }
                }
            });
        }
    });
    halo
}

// The climate and process fields have different world-space lattice
// spacings. Shift each origin separately, including at negative coordinates.
fn append_plane(
    out: &mut Vec<u32>,
    side: usize,
    spacing: u32,
    origin: IVec3,
    previous: Option<(IVec3, &Grid)>,
    sample: impl Fn(i32, i32) -> u32,
) {
    let first = out.len();
    let x0 = origin.x >> spacing;
    let z0 = origin.z >> spacing;
    for z in z0..z0 + side as i32 {
        for x in x0..x0 + side as i32 {
            let old = previous.and_then(|(old, g)| {
                let u = (x - (old.x >> spacing)) as usize;
                let v = (z - (old.z >> spacing)) as usize;
                (u < side && v < side).then(|| g.density[first + u + side * v])
            });
            out.push(old.unwrap_or_else(|| sample(x, z)));
        }
    }
}

fn build(
    origin: IVec3,
    recipe: field::Recipe,
    cached: bool,
    previous: Option<(IVec3, &Grid)>,
) -> Grid {
    build_with_map(origin, recipe, cached, previous, |mixed, _| {
        let halo = if recipe.highlands && field::earth::enabled() {
            CANOPY_HALO
        } else {
            usize::from(recipe.highlands)
        };
        cache_map(mixed, origin, previous, halo)
    })
}

// Immutable flight pages and rolling local windows consume the same
// sorted mixed tile list but assign slots differently.
fn build_with_map(
    origin: IVec3,
    recipe: field::Recipe,
    cached: bool,
    previous: Option<(IVec3, &Grid)>,
    directory: impl FnOnce(Vec<u32>, &mut [u32]) -> Vec<u32>,
) -> Grid {
    // A tile, its empty-leaf certificate and any possible crown are
    // independent of the window. Larger ancestors depend on alignment.
    let shift = previous.map(|(old, _)| origin - old).filter(|d| d.y == 0);
    let copy_density = |dst: &mut [u32], g: &Grid, i: usize| {
        for (v, old) in dst.iter_mut().zip(&g.density[i..]) {
            *v = if shift.is_some() {
                (*old & 0x8000_ffff) | (u32::from(*old & 0x7fff_0000 != 0) << 16)
            } else {
                *old & 65535
            };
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
    if landscape && origin.y == -24 {
        halo = Some(fill_earth_columns(origin, recipe, &mut a, shift));
    } else {
        // Use the raw grid's overlap policy. Reused columns never need this
        // certificate. The sentinel disables skipping if a column is missing.
        let mut air = Vec::new();
        if landscape {
            air.resize(SIDE * SIDE, field::earth::TOP as u8);
            fill_controls(
                origin,
                &mut air,
                previous,
                1,
                |_, _, _| {},
                |q| field::earth::air_from(recipe.seed, q.x, q.z) as u8,
            );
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
                    let i = if q.x < 0 {
                        q.z as usize
                    } else if q.x >= SIDE as i32 {
                        SIDE + q.z as usize
                    } else if q.z < 0 {
                        2 * SIDE + q.x as usize
                    } else {
                        3 * SIDE + q.x as usize
                    };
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
                let local = q - origin;
                let inner = (local - IVec3::ONE).as_uvec3();
                if inner.x < SIDE as u32 - 2
                    && inner.z < SIDE as u32 - 2
                    && inner.y < layers() as u32 - 2
                {
                    let i =
                        (local.x as usize) + SIDE * (local.z as usize + SIDE * local.y as usize);
                    let v = |j: usize| i32::from(a[j] as i16);
                    let neighbours = v(i - 1)
                        + v(i + 1)
                        + v(i - SIDE)
                        + v(i + SIDE)
                        + v(i - SIDE * SIDE)
                        + v(i + SIDE * SIDE);
                    field::foundation_stencil(v(i), neighbours) as i16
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
    let (canopy_top, root_cutoff) = if field::earth::enabled() {
        (55, -14)
    } else {
        (27, 14)
    };
    let classify = |v: u32| {
        let d = i32::from(v as i16) * 1024;
        u8::from(d > air_limit) | (u8::from(d <= tail) << 1)
    };
    let overlap = shift.and_then(|d| {
        let x0 = (-d.x).max(0);
        let x1 = (SIDE as i32 - 1 - d.x).min(SIDE as i32 - 1);
        (x0 < x1).then_some((d, x0 as usize, x1 as usize))
    });
    for y in 0..layers() - 1 {
        // These two guard faces contain controls but no tiles.
        if shift.is_some() {
            let z_edge = SIDE * (SIDE - 1 + SIDE * y);
            for v in &mut a[z_edge..z_edge + SIDE] {
                *v &= 65535;
            }
        }
        for z in 0..SIDE - 1 {
            let base = SIDE * (z + SIDE * y);
            if shift.is_some() {
                a[base + SIDE - 1] &= 65535;
            }
            // Classify only the new slabs. Keep the tile order identical
            // to a fresh build, even when the motion reverses.
            let mut classify_span = |lo: usize, hi: usize, mixed: &mut Vec<u32>| {
                if lo == hi {
                    return;
                }
                let block = &a[base..base + SIDE * SIDE + 2 * SIDE];
                for x in lo..=hi {
                    signs[x] = classify(block[x])
                        | classify(block[x + SIDE])
                        | classify(block[x + SIDE * SIDE])
                        | classify(block[x + SIDE * SIDE + SIDE]);
                }
                for x in lo..hi {
                    let i = base + x;
                    let tag = signs[x] | signs[x + 1];
                    if tag == 2 {
                        // An empty tile immediately over a possible root
                        // may still contain its crown. Keep these out of
                        // empty ancestors without allocating a rock brick.
                        let canopy = recipe.highlands
                            && (23..=canopy_top).contains(&y)
                            && a[i - SIDE * SIDE] >> 16 == 0
                            // At the bottom of the highest 16 m layer, the
                            // quarter-knot is a convex combination of these
                            // four values. Octaves 9 and 8 can add at most
                            // 2*31+31, plus the bounded curvature correction.
                            // Earth resolves the native sign at weak knots.
                            // Keep all roots allowed by sharedSupport.
                            && [0, 1, SIDE, SIDE + 1].into_iter().any(|d| {
                                i32::from(a[i + d - SIDE * SIDE] as i16)
                                    + 3 * i32::from(a[i + d] as i16)
                                    + 93 + field::CURVE > root_cutoff
                            });
                        a[i] |= if canopy { 1 << 31 } else { 1 << 16 };
                    } else if cached && tag == 3 {
                        mixed.push(i as u32);
                    }
                }
            };
            if let Some((d, lo, hi)) = overlap {
                let oz = z as i32 + d.z;
                if (0..SIDE as i32 - 1).contains(&oz) {
                    classify_span(0, lo, &mut mixed);
                    if cached {
                        let ox = (lo as i32 + d.x) as usize;
                        let src = ox + SIDE * (oz as usize + SIDE * y);
                        append_mixed(
                            &previous.unwrap().1.map,
                            src,
                            base + lo,
                            hi - lo,
                            &mut mixed,
                        );
                    }
                    classify_span(hi, SIDE - 1, &mut mixed);
                    continue;
                }
            }
            classify_span(0, SIDE - 1, &mut mixed);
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
    if landscape {
        append_plane(
            &mut a,
            habitat::CLIMATE_SIDE,
            3,
            origin,
            previous,
            |x, z| habitat::earth_climate(recipe.seed, x, z),
        );
        append_plane(&mut a, SIDE, 0, origin, previous, |x, z| {
            let v = field::earth::landscape(recipe.seed, x, z);
            u32::from_le_bytes(v.map(|w| (255. * w).round() as u8))
        });
    } else if recipe.wild {
        habitat::climate(origin, &mut a, recipe.seed);
    }
    Grid {
        density: a,
        map,
        foundation,
    }
}
// The worker can stage a complete flight page or a local window update.
// Only the render thread changes the live cache.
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
include!("window_upload.rs");

// Keep the active grid bound until its replacement covers both primary
// rays and the sun probes. Only the entering slabs need new noise samples.
#[derive(Default)]
struct Stream {
    data: Option<std::sync::Arc<Grid>>,
    pending: Option<std::thread::JoinHandle<(IVec3, Grid, Upload)>>,
}
fn accept_window(ready: i32, active: Option<i32>, margin: i32) -> bool {
    ready <= margin && active.is_none_or(|distance| ready < distance)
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
            // A reversal can invalidate an otherwise finished prediction.
            // Keep the active CPU/GPU pair in that case. The rejected upload
            // never touched the slot pool and cannot be used as a delta base.
            if accept_window(
                shift(ready),
                self.data.as_ref().map(|_| shift(origin)),
                margin,
            ) {
                self.data = Some(grid.into());
                return Ok(Some((ready, upload)));
            }
        }
        if self.data.is_none() || shift(origin) > margin {
            let motion = self.data.as_ref().map(|_| desired - origin);
            let next = build(
                desired,
                recipe,
                cached,
                self.data.as_deref().map(|v| (origin, v)),
            );
            let upload = next.upload_local(device, motion);
            self.data = Some(next.into());
            return Ok(Some((desired, upload)));
        }
        let lead = IVec3::splat(margin / 4);
        if shift(origin) >= margin / 2 {
            let desired = desired + (desired - origin).clamp(-lead, lead);
            let grid = self.data.as_ref().unwrap().clone();
            let device = device.clone();
            self.pending = Some(std::thread::spawn(move || {
                let next = build(desired, recipe, cached, Some((origin, &grid)));
                let upload = next.upload_local(&device, Some(desired - origin));
                (desired, next, upload)
            }));
        }
        Ok(None)
    }
}
// The local directory stores [header index, (mask, slot offset) * groups,
// rank -> slot, update count, capacity, updates...]. Only the final
// counts and updates are copied verbatim into the expanded GPU cache.
fn slot_table() -> usize {
    1 + 2 * (SIDE * SIDE * layers()).div_ceil(32)
}
fn slot_for(map: &[u32], tile: usize) -> Option<u32> {
    let group = 1 + 2 * (tile / 32);
    let mask = map[group];
    let bit = 1 << (tile % 32);
    (mask & bit != 0).then(|| map[(map[group + 1] + (mask & (bit - 1)).count_ones()) as usize])
}

// Append a row of overlapping mixed tiles with their new local indices.
// A mask word can cross a row, so clip both ends before enumerating.
fn append_mixed(map: &[u32], src: usize, dst: usize, n: usize, out: &mut Vec<u32>) {
    let end = src + n;
    for g in src / 32..end.div_ceil(32) {
        let lo = src.saturating_sub(g * 32);
        let hi = (end - g * 32).min(32);
        let mut bits = map[1 + 2 * g] & (u32::MAX << lo) & (u32::MAX >> (32 - hi));
        while bits != 0 {
            let tile = g * 32 + bits.trailing_zeros() as usize;
            out.push((dst + tile - src) as u32);
            bits &= bits - 1;
        }
    }
}

// Curvature needs one complete ring. A retained Earth canopy mask
// also reads the eight adjacent root allocations. Match publishCanopy.
const CANOPY_HALO: usize = 2;

fn cache_map(
    mixed: Vec<u32>,
    origin: IVec3,
    previous: Option<(IVec3, &Grid)>,
    halo: usize,
) -> Vec<u32> {
    let old_cap = previous.map_or(0, |(_, g)| g.local_counts().1 as usize);
    let capacity = if mixed.len() > old_cap {
        mixed.len() + mixed.len() / 8
    } else {
        old_cap
    };
    let start = slot_table();
    let header = start + mixed.len();
    let mut map = Vec::with_capacity(header + 2 + mixed.len());
    map.resize(header + 2, 0);
    map[0] = header as u32;
    map[header + 1] = capacity as u32;
    let mut occupied = vec![false; capacity];
    // Preserve expansion order on growth. The new allocation starts
    // empty, so re-expand previously resident slots after the new tiles.
    let mut rebuild = Vec::new();
    let retain = previous.filter(|(old, _)| old.y == origin.y);
    for (rank, &tile) in mixed.iter().enumerate() {
        let i = tile as usize;
        let group = 1 + 2 * (i / 32);
        if map[group] == 0 {
            map[group + 1] = (start + rank) as u32;
        }
        map[group] |= 1 << (i % 32);
        let mut slot = u32::MAX;
        if let Some((old, grid)) = retain {
            // Never carry truncated stencils into the visible interior.
            // The guard depends on the cached data, not camera motion.
            let ox = ((i % SIDE) as i32 + origin.x - old.x) as usize;
            let oz = ((i / SIDE % SIDE) as i32 + origin.z - old.z) as usize;
            if ox >= halo && oz >= halo && ox < SIDE - 1 - halo && oz < SIDE - 1 - halo {
                let y = i / (SIDE * SIDE);
                slot = slot_for(&grid.map, ox + SIDE * (oz + SIDE * y)).unwrap();
                if capacity == old_cap {
                    occupied[slot as usize] = true;
                } else {
                    rebuild.push(rank);
                }
            }
        }
        map[start + rank] = slot;
    }
    let mut free = (0..capacity).filter(|&i| !occupied[i]);
    for (rank, &tile) in mixed.iter().enumerate() {
        if map[start + rank] == u32::MAX {
            map[start + rank] = free.next().unwrap() as u32;
            map.push(tile);
        }
    }
    for rank in rebuild {
        map[start + rank] = free.next().unwrap() as u32;
        map.push(mixed[rank]);
    }
    map[header] = (map.len() - header - 2) as u32;
    map
}
