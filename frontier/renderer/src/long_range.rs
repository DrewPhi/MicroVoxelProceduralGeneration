//! Exact flight survey. A page owns a half-open 192 x 192 knot core.
//! The other sixteen knots on each side are for lighting and field stencils.
use super::*;
use glam::{Vec2, Vec3};
const STRIDE: i32 = 192;
// Keep the GPU working set bounded independently of the far plane.
// Larger surveys spill immutable control data to a lossless CPU cache.
const BACKING: usize = 512 << 20;
struct Packed {
    origin: IVec3,
    density: Vec<u8>,
    slots: Vec<u8>,
}
impl Packed {
    fn new(origin: IVec3, grid: &Grid) -> Self {
        let pack = |words: &[u32]| lz4_flex::compress_prepend_size(bytemuck::cast_slice(words));
        Self {
            origin,
            density: pack(&grid.density),
            slots: pack(&grid.map),
        }
    }
    fn retain_in(self, backing: &mut Vec<Self>, needed: &[Job]) {
        let mut bytes = backing.iter().map(Self::size).sum::<usize>() + self.size();
        while bytes > BACKING && !backing.is_empty() {
            let victim = backing
                .iter()
                .position(|old| !needed.iter().any(|j| j.origin == old.origin))
                .unwrap_or(0);
            bytes -= backing.remove(victim).size();
        }
        if self.size() <= BACKING {
            backing.push(self);
        }
    }
    fn size(&self) -> usize {
        self.density.len() + self.slots.len()
    }
    fn restore(&self) -> Grid {
        let words = |src: &[u8]| {
            let n = u32::from_le_bytes(src[..4].try_into().unwrap()) as usize;
            let mut dst = vec![0u32; n / 4];
            lz4_flex::block::decompress_into(&src[4..], bytemuck::cast_slice_mut(&mut dst))
                .unwrap();
            dst
        };
        Grid {
            foundation: None,
            density: words(&self.density),
            map: words(&self.slots),
        }
    }
}
// Immutable flight pages always assign slots in ascending tile order.
// Keep the base rank for each group and put a one-based local rank in
// bits 16..30 of a mixed tile. Bit 31 distinguishes ranks from empty
// ancestors. The crown-only flag is the reserved zero rank.
const GROUP: usize = 1 << 14;
fn directory(mut mixed: Vec<u32>, density: &mut [u32]) -> Vec<u32> {
    // Keep *all* 64 m controls for ridge lighting. Only march and
    // shellBox consume expanded rock. March stops at [11,213), even
    // for a reflected ray. Curved rays own [16,208) and can continue
    // <=4322 cells under water (five 64 m tiles). Allow two additional
    // tiles for adjacent slope stencils and the 448-cell plant shadow.
    // This leaves nine rows on each side used solely for coarse light.
    mixed.retain(|&i| {
        let i = i as usize;
        (9..215).contains(&(i % SIDE)) && (9..215).contains(&(i / SIDE % SIDE))
    });
    let n = SIDE * SIDE * layers();
    let groups = n.div_ceil(GROUP);

    let mut slots = Vec::with_capacity(groups + 2 + mixed.len());
    let mut rank = 0;
    for group in 0..groups {
        let first = rank;
        slots.push(first as u32);
        while rank < mixed.len() && (mixed[rank] as usize) / GROUP == group {
            let i = mixed[rank] as usize;
            debug_assert_eq!(density[i] >> 16, 0);
            rank += 1;
            density[i] |= 0x8000_0000 | (((rank - first) as u32) << 16);
        }
    }
    assert_eq!(rank, mixed.len());
    // No streaming edits to the slot allocation on immutable pages.
    slots.extend([rank as u32, rank as u32]);
    slots.extend(mixed);
    slots
}

fn build_page(origin: IVec3, seed: u64) -> Grid {
    let mut data = build_with_map(origin, highlands::recipe(seed), true, None, directory);
    data.foundation = None;
    let n = SIDE * SIDE * layers();
    // Outside this interval, the *packed* lighting is constant along
    // each column. Keep one representative at either end. Every probe
    // is a convex combination of corners at most four levels away.
    // ±256 saturates both side access and the widest (146000) sun
    // smoothstep. Include another level for the roof interpolation.
    // TOP-2 and higher use a distinct boundary colour in illuminate.
    let planes = data.density[..n].chunks_exact(SIDE * SIDE);
    let low = planes
        .clone()
        .take_while(|a| a.iter().all(|&v| v as i16 >= 256))
        .count()
        .saturating_sub(6);
    let high = layers()
        - planes
            .rev()
            .take_while(|a| a.iter().all(|&v| v as i16 <= -256))
            .count();
    let end = (high + 6).min(layers() - 3);
    assert!(low < end);
    // high is the first of the all-air planes. At and above it the
    // eight controls are <= -256. A 224-cell crown cannot reach the
    // second such plane. Keep that exclusive upper bound with the grid.
    let ceiling = (high + 1).min(layers() - 1);
    data.density
        .push((low | (end << 8) | (ceiling << 16)) as u32);
    // In Earth, raw density at and below -10 is -TREND * y.
    // The seven-point foundation preserves that affine function for
    // y <= -11 and the support rule leaves it untouched. All such
    // tiles are solid. Keep logical tile addresses unchanged.
    if field::earth::enabled() {
        let plane = SIDE * SIDE;
        debug_assert!(data.density[..14 * plane]
            .iter()
            .enumerate()
            .all(|(i, &v)| v == ((24 - i / plane) as u32 * field::TREND as u32)));
        // The two top boundary planes retain their distinct densities.
        // Remove only complete, aligned layers of saturated air. This
        // lets the shader reproduce the original 16-tile skip exactly.
        let end = layers() - 2;
        let skip = data.density[..end * plane]
            .chunks_exact(plane)
            .rev()
            .take_while(|slab| slab.iter().all(|&v| v as i16 == -576))
            .count();
        let first = (end - skip).next_multiple_of(16);
        if first < end {
            debug_assert!(data.density[first * plane..end * plane]
                .iter()
                .all(|&v| matches!(v >> 16, 0 | 5)));
            data.density.drain(first * plane..end * plane);
        }
        data.density.drain(..14 * plane);
    }
    data
}
// The paged illuminate kernel depends on sunlight only through these
// four integer probe offsets. Match WGSL's f32 multiply and truncation
// toward zero for each distance, including the third step at 3072.
// Surface lighting and the sky still use the unmodified frame direction.
fn light_probes(sun: Vec3) -> [IVec3; 4] {
    [1024.0f32, 2048., 3072., 4096.].map(|reach| (sun * reach).as_ivec3())
}

#[test]
fn paged_light_probe_wgsl_is_valid_at_signed_truncation_boundaries() {
    let direction = |shift: f32| Vec3::new(0.6, 0.8, -shift / 4096.).normalize();
    let a = direction(0.);
    let b = direction(0.5);
    assert_ne!(a, b);
    assert_eq!(light_probes(a), light_probes(b));
    let moved = light_probes(direction(1.25));
    assert_eq!(light_probes(a)[..3], moved[..3]);
    assert_eq!(moved[3].z, -1);
    assert_ne!(light_probes(a), moved);

    // The third probe can cross a voxel while the other three stay put.
    let third = light_probes(direction(1.5));
    assert_eq!(moved[..2], third[..2]);
    assert_eq!(moved[3], third[3]);
    assert_ne!(moved[2], third[2]);
}

struct Page {
    origin: IVec3,
    grid: wgpu::Buffer,
    cache: wgpu::Buffer,
    light: [IVec3; 4],
    light_planes: u32,
    ceiling: i32,
    // Rows of 256 mixed control bricks still to expand. A predicted
    // page may be partially prepared, but never partially traced.
    rows: std::ops::Range<u32>,
}
#[derive(Default)]
pub(super) struct Cache {
    pages: Vec<Page>,
    backing: Vec<Packed>,
    // A successful ceiling proof depends only on the source and page
    // coordinates. The entire cache is discarded on a seed change.
    air: std::collections::HashMap<IVec3, i32>,
    previous: Option<(Vec3, Vec3, Vec3)>,
    pending: Option<(IVec3, std::thread::JoinHandle<(Packed, Grid)>)>,
}
impl Cache {
    pub(super) fn resident(&self) -> (usize, u64) {
        (self.pages.len(), self.pages.iter().map(|p| p.grid.size() + p.cache.size()).sum())
    }

    // Only predict requests for immutable page data. We never predict
    // visibility or use another camera's occlusion. If a turn beats the
    // worker, normal demand loading still produces the complete frame.
    fn anticipate(
        &mut self,
        v: View,
        list: &[Job],
        skipped: usize,
        seed: u64,
        peak: i32,
        edits: &crate::highland_edits::Edits,
    ) {
        let eye = Vec3::from_slice(&v.eye);
        let forward = Vec3::from_slice(&v.forward);
        let up = Vec3::from_slice(&v.up).normalize();
        let right = Vec3::from_slice(&v.right);
        let Some((old, old_forward, old_up)) = self.previous.replace((eye, forward, up)) else {
            return;
        };
        let delta = eye - old;
        // Sum the rotation of an orthonormal triad. Half the sum
        // gives sin(angle) times the rotation axis, including roll.
        // Keep the extrapolation small even on sudden camera changes.
        let turn = 0.5
            * (old_forward.cross(forward)
                + old_up.cross(up)
                + old_forward.cross(old_up).cross(forward.cross(up)));
        if self.pending.is_some()
            || (delta.length_squared() < 16. && turn.length_squared() < 0.00000001)
            || forward.dot(old_forward) < 0.98
            || delta.length_squared() > 16384. * 16384.
            || std::env::var_os("FRONTIER_RANGE_NO_PREFETCH").is_some()
            || list.len() > self.pages.len() + skipped
            || list
                .iter()
                .filter(|j| !self.pages.iter().any(|p| p.origin == j.origin))
                .count()
                > skipped
        {
            return;
        }
        let lead = (delta * 24.).clamp_length_max(24576.);
        let arc = (turn * 24.).clamp_length_max(0.3);
        for fraction in [0.25, 0.5, 1.] {
            let mut ahead = v;
            let rotation = glam::Quat::from_scaled_axis(fraction * arc);
            ahead.forward = (rotation * forward).extend(v.forward[3]).to_array();
            ahead.right = (rotation * right).extend(v.right[3]).to_array();
            ahead.up = (rotation * Vec3::from_slice(&v.up))
                .extend(v.up[3])
                .to_array();
            ahead.eye = (eye + lead * fraction).extend(v.eye[3]).to_array();
            for j in jobs(ahead, peak, edits, self) {
                let origin = j.origin;
                if list.iter().any(|j| j.origin == origin)
                    || self.pages.iter().any(|p| p.origin == origin)
                    || self.backing.iter().any(|p| p.origin == origin)
                {
                    continue;
                }
                let worker = std::thread::Builder::new()
                    .name("flight terrain".into())
                    .spawn(move || {
                        let data = build_page(origin, seed);
                        (Packed::new(origin, &data), data)
                    });
                if let Ok(worker) = worker {
                    self.pending = Some((origin, worker));
                }
                return;
            }
        }
    }
}

struct Job {
    origin: IVec3,
    offset: u32,
    groups: [u32; 2],
    distance: f32,
    edit_top: i32,
    placed: bool,
}

// Bits 5..9 carry the batch index only in a directory probe. Normal
// page draws use bit 5 to certify no placed solid belongs to this core.
// Neither path may override the camera's underwater clipping decision.
fn page_flags(opaque: i32, first: bool, placed: bool) -> i32 {
    (opaque & 2) | (i32::from(first) << 3) | (i32::from(!placed) << 5)
}
fn probe_flags(opaque: i32, batch: usize) -> i32 {
    debug_assert!(batch < 32);
    (opaque & 2) | 16 | ((batch as i32) << 5)
}

// Core tiles 16..=207 need knots through 208 and one raw stencil
// neighbour on either side. The 195² columns split into 39² squares.
// A loose regional upper bound falls back to the original 25 point
// bounds. Stop on the first column that cannot be excluded.
fn air_ceiling(
    mut probe: impl FnMut(i32, i32, u32) -> i32,
    excluded: impl Fn(i32) -> bool,
) -> Option<i32> {
    let mut ceiling = 0;
    let mut clear = |x, z, radius| {
        // Saturation at Y and above implies air after smoothing at
        // Y+1. Leave one additional 64 m interval for crown overhang.
        let top = (probe(x, z, radius) + 2) * 1024;
        if top > ceiling {
            if !excluded(top) {
                return false;
            }
            ceiling = top;
        }
        true
    };
    for z in (17..=207).step_by(5) {
        for x in (17..=207).step_by(5) {
            if !clear(x, z, 2) {
                for dz in -2..=2 {
                    for dx in -2..=2 {
                        if !clear(x + dx, z + dz, 0) {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(ceiling)
}

fn above_land(
    seed: u32,
    origin: IVec3,
    air: &mut std::collections::HashMap<IVec3, i32>,
    excluded: impl Fn(i32) -> bool,
) -> bool {
    // Keep the existing threshold of 640 m above the grid datum.
    if !excluded(10 * 1024) {
        return false;
    }
    if air.get(&origin).is_some_and(|&top| excluded(top)) {
        return true;
    }
    let Some(ceiling) = air_ceiling(
        |x, z, r| field::earth::air_from_square(seed, origin.x + x, origin.z + z, r),
        excluded,
    ) else {
        return false;
    };
    if air.len() >= 16384 {
        air.clear();
    }
    // Cache only the immutable source proof. Recheck the current water,
    // journal and camera each time. A tighter view can refine the bound.
    air.insert(origin, ceiling);
    true
}

fn flight_ceiling(land: i32, peak: i32, edit_top: i32) -> i32 {
    land.max(peak - highlands::DATUM + 1).max(edit_top)
}

pub(super) fn curved() -> bool {
    std::env::var_os("FRONTIER_CURVED_FLIGHT").is_some()
}
fn jobs(v: View, crest: i32, edits: &crate::highland_edits::Edits, cache: &mut Cache) -> Vec<Job> {
    let Cache { pages, air, .. } = cache;
    // Mirror the existing underwater extinction bound in trace(). From
    // above the highest crest the last potentially visible bottom is at
    // most 4320 cells of ray travel below the lowest trough. Treat that
    // entire distance as vertical and include rounding plus wake lift.
    let peak = crest + if v.up[3] > 0. { 8 } else { 0 };
    // At an exact plane a downward ray starts one cell below floor(eye).
    let low = if v.origin[3] & 2 != 0 && v.eye[1] > (peak - highlands::DATUM) as f32 {
        -highlands::DATUM - peak - 4 - 4320
    } else {
        -30000
    };
    let high = field::earth::top() * 1024;
    let eye = Vec3::from_slice(&v.eye) / 16.;
    let f = Vec3::from_slice(&v.forward);
    let r = Vec3::from_slice(&v.right);
    let u = Vec3::from_slice(&v.up);
    let size = Vec2::new(v.size[0] as f32, v.size[1] as f32);
    let spherical = curved();
    let mut range = v.forward[3];
    if spherical {
        // A visible chord cannot enter the opaque body below the deepest
        // trough. The longest chord above that body joins the two
        // outer radii via their shared tangent. Allow padding at both
        // half-cell walls and at the page/slant comparisons.
        let inner = 6371000. - f64::from(peak + 2) / 16.;
        let tangent = |y: f64| {
            let r = 6371000. + y + 90. + 2.;
            ((r - inner) * (r + inner)).sqrt()
        };
        range = range.min((tangent(f64::from(eye.y)) + tangent(f64::from(high) / 16.) + 4.) as f32);
    }
    let stride = (64 * STRIDE) as f32;
    let base = (eye / stride).round().as_ivec3();
    let n = (range / stride + 0.5).ceil() as i32;
    let mut out = Vec::new();
    for z in -n..=n {
        for x in -n..=n {
            let center = IVec3::new(base.x + x, 0, base.z + z) * STRIDE;
            let origin = center - IVec3::new(112, 24, 112);
            let first = x == 0 && z == 0;
            let bounds = edits.flight_bounds(
                (origin.x + 16) * 1024,
                (origin.z + 16) * 1024,
                STRIDE * 1024,
            );
            let low = bounds.as_ref().map_or(low, |b| low.min(b.bottom));
            let edit_top = bounds.as_ref().map_or(i32::MIN, |b| b.top);
            let placed = bounds.is_some_and(|b| b.placed);
            let resident = pages.iter().find(|page| page.origin == origin);
            let high = flight_ceiling(resident.map_or(high, |page| page.ceiling), peak, edit_top);
            // Two metres of outward padding for quantization and projection.
            let half = 0.5 * stride + 2.;
            let delta = center.as_vec3() * 64. - eye;
            let mut lo = delta - Vec3::new(half, 2. - low as f32 / 16., half);
            let mut hi = delta + Vec3::new(half, high as f32 / 16. + 4., half);
            if spherical {
                // Project inner and outer shell bounds into the eye tangent
                // frame. Drop increases with horizontal range and decreases
                // with shell radius. Keep the same x/z page ownership.
                let radial = Vec2::new(delta.x, delta.z).abs();
                let near = (radial - Vec2::splat(half)).max(Vec2::ZERO).as_dvec2();
                let far = (radial + Vec2::splat(half)).as_dvec2();
                let drop = |y: i32, r2: f64| {
                    let radius = 6371000. + f64::from(y + highlands::DATUM) / 16.;
                    (radius - (radius * radius - r2).sqrt()) as f32
                };
                lo.y -= drop(low, far.length_squared());
                hi.y -= drop(high, near.length_squared());
            }
            let distance = Vec3::ZERO.clamp(lo, hi).length();
            let mut a = Vec2::ZERO;
            let mut b = size;
            if !first {
                if distance > range {
                    continue;
                }
                let outside = |top: Vec3| {
                    let c = (lo + top) * 0.5;
                    let h = (top - lo) * 0.5;
                    [
                        f,
                        r + f * r.length_squared(),
                        -r + f * r.length_squared(),
                        u + f * u.length_squared(),
                        -u + f * u.length_squared(),
                    ]
                    .iter()
                    .any(|p| p.dot(c) + p.abs().dot(h) < 0.)
                };
                if outside(hi) {
                    continue;
                }
                // A cold flat page may only touch the view through the
                // global sky slab. Repeat the same padded box rejection
                // against a certified upper bound before buying the grid.
                // The camera page and all retained rectangles stay intact.
                if !spherical
                    && resident.is_none()
                    && field::earth::enabled()
                    && v.eye[1] >= (field::earth::TOP * 1024) as f32
                    && above_land(v.size[2], origin, air, |land| {
                        let y = flight_ceiling(land, peak, edit_top);
                        if y >= high {
                            return false;
                        }
                        let top = Vec3::new(hi.x, delta.y + (y as f32 / 16. + 4.), hi.z);
                        Vec3::ZERO.clamp(lo, top).length() > range || outside(top)
                    })
                {
                    continue;
                }
                let c = (lo + hi) * 0.5;
                let h = (hi - lo) * 0.5;
                if f.dot(c) > f.abs().dot(h) + 0.01 {
                    a = size;
                    b = Vec2::ZERO;
                    for i in 0..8 {
                        let p = Vec3::new(
                            if i & 1 == 0 { lo.x } else { hi.x },
                            if i & 2 == 0 { lo.y } else { hi.y },
                            if i & 4 == 0 { lo.z } else { hi.z },
                        );
                        let uv = Vec2::new(
                            r.dot(p) / r.length_squared(),
                            -u.dot(p) / u.length_squared(),
                        ) / f.dot(p);
                        let screen = (uv + 1.) * size * 0.5;
                        a = a.min(screen - 2.);
                        b = b.max(screen + 2.);
                    }
                    a = a.max(Vec2::ZERO).floor();
                    b = b.min(size).ceil();
                    if b.cmple(a).any() {
                        continue;
                    }
                }
            }
            let span = (b - a).as_uvec2();
            out.push(Job {
                origin,
                offset: a.x as u32 | ((a.y as u32) << 16),
                groups: [span.x.div_ceil(8), span.y.div_ceil(8)],
                edit_top,
                placed,
                distance: if first { -1. } else { distance },
            });
        }
    }
    out.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    out
}
impl Highlands {
    pub(super) fn encode_pages(
        &self,
        gpu: &Gpu,
        state: &mut State,
        mut v: View,
        mut timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) -> Result<()> {
        let d = &gpu.device;
        let terrain = self.landscape.as_ref().unwrap();
        let frame = state.frame.as_ref().unwrap();

        if curved()
            && (!field::earth::enabled()
                || v.eye[1] < (field::earth::top() * 1024) as f32
                || v.eye[1] > 32_000. * 16.
                || state.journal.has_flight_edits())
        {
            return Err("Curved flight requires an unedited Earth survey above the terrain slab and below 32 km".into());
        }
        let budget = std::env::var("FRONTIER_RANGE_CACHE_MIB")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1024)
            .clamp(128, 8192)
            << 20;
        let size = |pages: &[Page]| {
            pages
                .iter()
                .map(|p| p.grid.size() + p.cache.size())
                .sum::<u64>()
        };
        let mut restored = 0;
        let layout = self.trace.get_bind_group_layout(0);
        let light = light_probes(Vec3::from_slice(&v.sunlight));
        let profile = std::env::var_os("FRONTIER_RANGE_PROFILE").is_some();
        let start = std::time::Instant::now();
        let mut built = 0;
        let edits = &state.journal;
        let list = jobs(v, terrain.peak.get(), edits, &mut state.pages);
        let Cache {
            pages: cache,
            backing,
            pending: builder,
            air,
            ..
        } = &mut state.pages;
        let mut anticipated = 0;
        let mut staged = None;
        if builder
            .as_ref()
            .is_some_and(|(_, worker)| worker.is_finished())
        {
            let (_, worker) = builder.take().unwrap();
            if let Ok((packed, grid)) = worker.join() {
                anticipated += 1;
                staged = Some((packed.origin, grid));
                packed.retain_in(backing, &list);
            }
        }
        // A later hit can only reduce a pixel's rank. Thus a page
        // rejected before a batch cannot win after any of its peers.
        // In flat high-altitude views whole-page occlusion is rare.
        // Curved views also reject pages beyond the visible limb.
        let probe = (curved() || v.eye[1] < (field::earth::top() * 1024) as f32)
            && list.len() >= 16
            && std::env::var_os("FRONTIER_RANGE_NO_PROBE").is_none();
        let mut pending = u32::MAX;
        let mut demand = [0u32; 32];
        let mut above = 0;
        let mut skipped = 0;
        // Finish a small slice of future work after all visible pages.
        // Never evict a resident page to accommodate a prediction.
        let prewarm = staged
            .as_ref()
            .map(|p| p.0)
            .or_else(|| {
                cache
                    .iter()
                    .find(|p| !p.rows.is_empty() && !list.iter().any(|j| j.origin == p.origin))
                    .map(|p| p.origin)
            })
            .filter(|&origin| !list.iter().any(|j| j.origin == origin))
            .map(|origin| Job {
                origin,
                offset: 0,
                groups: [0, 0],
                distance: f32::INFINITY,
                edit_top: i32::MIN,
                placed: false,
            });
        // Hold the camera binding through the last dispatch, even on
        // scans large enough to evict its page from the resident cache.
        let mut camera_page = None;
        // Queue consecutive resident work in one submission. A probe
        // needs all earlier ranks, so flush before readback. Keep the
        // cold path pipelined so uploads overlap the next CPU build.
        let mut commands = Vec::new();
        let mut uploads = 0;
        for (idx, j) in list.iter().chain(prewarm.iter()).enumerate() {
            let hidden = idx == list.len();
            if profile && list.len() >= 512 && idx % 256 == 0 {
                eprintln!(
                    "flight pages {idx}/{} built={built} skipped={skipped} elapsed={:.1}s",
                    list.len(),
                    start.elapsed().as_secs_f64()
                );
            }
            if probe && idx > 0 && !hidden {
                let bit = (idx - 1) % 32;
                if bit == 0 {
                    let batch = &list[idx..list.len().min(idx + 32)];
                    pending = u32::MAX;
                    demand.fill(0);
                    // An already resident page can check its rank in the
                    // actual trace. Restrict the extra pass to misses.
                    let mut missing = 0u32;
                    for (bit, job) in batch.iter().enumerate() {
                        if !cache.iter().any(|p| p.origin == job.origin) {
                            missing |= 1 << bit;
                        }
                    }
                    if missing != 0 {
                        let page = cache.last().unwrap();
                        let work = frame.work.as_ref().unwrap();
                        let out = buffer(
                            d,
                            132,
                            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        );
                        let mut probe_encoder = d.create_command_encoder(&Default::default());
                        probe_encoder.clear_buffer(work, 0, Some(132));
                        for (k, job) in batch.iter().enumerate() {
                            if missing & (1 << k) == 0 {
                                continue;
                            }
                            let mut view = v;
                            view.origin = job.origin.extend(probe_flags(v.origin[3], k)).to_array();
                            view.size[3] = job.offset;
                            view.right[3] = job.edit_top.max(field::earth::top() * 1024) as f32;
                            let camera = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("Flight demand"),
                                usage: wgpu::BufferUsages::UNIFORM,
                                contents: bytemuck::bytes_of(&view),
                            });
                            let binding = bind(
                                d,
                                &layout,
                                &[
                                    Some(&camera),
                                    Some(&page.grid),
                                    Some(&frame.pixels),
                                    state.edits.as_ref(),
                                    frame.beams.as_ref(),
                                    Some(&page.cache),
                                    Some(&terrain.geometry.borrow()),
                                    Some(work),
                                    Some(&terrain.plants),
                                    Some(&terrain.waves),
                                ],
                            );
                            let mut pass = probe_encoder.begin_compute_pass(&Default::default());
                            pass.set_pipeline(&self.trace);
                            pass.set_bind_group(0, &binding, &[]);
                            pass.dispatch_workgroups(job.groups[0], job.groups[1], 1);
                        }
                        probe_encoder.copy_buffer_to_buffer(work, 0, &out, 0, 132);
                        commands.push(probe_encoder.finish());
                        gpu.queue.submit(commands.drain(..));
                        let (tx, rx) = std::sync::mpsc::channel();
                        out.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                            let _ = tx.send(r);
                        });
                        d.poll(wgpu::Maintain::Wait);
                        rx.recv()??;
                        pending = !missing
                            | u32::from_le_bytes(
                                out.slice(..).get_mapped_range()[..4].try_into().unwrap(),
                            );
                        for (v, bytes) in demand
                            .iter_mut()
                            .zip(out.slice(..).get_mapped_range()[4..].chunks_exact(4))
                        {
                            *v = u32::from_le_bytes(bytes.try_into().unwrap());
                        }
                        out.unmap();
                    }
                }
                if pending & (1 << bit) != 0
                    && demand[bit] != 0
                    && above_land(highlands::recipe(self.seed).seed, j.origin, air, |top| {
                        top <= field::earth::top() * 1024 - demand[bit] as i32
                    })
                {
                    above += 1;
                    pending &= !(1 << bit);
                }
                if pending & (1 << bit) == 0 {
                    skipped += 1;
                    continue;
                }
            }
            let mut encoder = d.create_command_encoder(&Default::default());
            let mut fresh = false;
            let mut page = if let Some(pos) = cache.iter().position(|p| p.origin == j.origin) {
                cache.remove(pos)
            } else {
                if builder
                    .as_ref()
                    .is_some_and(|(origin, _)| *origin == j.origin)
                {
                    let (_, worker) = builder.take().unwrap();
                    if let Ok((packed, grid)) = worker.join() {
                        anticipated += 1;
                        staged = Some((packed.origin, grid));
                        packed.retain_in(backing, &list[idx..]);
                    }
                }
                let data = if staged.as_ref().is_some_and(|p| p.0 == j.origin) {
                    staged.take().unwrap().1
                } else if hidden {
                    // The earlier partial page was evicted by real demand.
                    continue;
                } else if let Some(pos) = backing.iter().position(|p| p.origin == j.origin) {
                    restored += 1;
                    let p = backing.remove(pos);
                    let grid = p.restore();
                    backing.push(p);
                    grid
                } else {
                    built += 1;
                    let grid = build_page(j.origin, self.seed);
                    // With thousands of pages, a one-way survey will
                    // evict compressed copies before a second pass. Avoid
                    // paying the packing cost for the entire horizon.
                    if list.len() <= 128 && list.len() as u64 * (96 << 20) > budget {
                        Packed::new(j.origin, &grid).retain_in(backing, &list[idx..]);
                    }
                    grid
                };
                let n = SIDE * SIDE * layers();
                let header = n.div_ceil(GROUP);
                let limits = *data.density.last().unwrap();
                let light_planes = ((limits >> 8) & 255) - (limits & 255);
                let ceiling = ((limits >> 16) as i32 + j.origin.y) * 1024;
                let bytes = (header
                    + 2
                    + cached_tile_words() * data.map[header + 1] as usize
                    + SIDE * SIDE * (light_planes as usize + 1)) as u64
                    * 4;
                if hidden
                    && (size(cache) + bytes + 4 * data.density.len() as u64 > budget
                        || bytes > u64::from(d.limits().max_storage_buffer_binding_size))
                {
                    continue;
                }
                if bytes > u64::from(d.limits().max_storage_buffer_binding_size) {
                    return Err("Flight page exceeds GPU binding limit".into());
                }
                let upload = data.upload(d);
                // Evict a page outside this view first, then one already drawn.
                while !cache.is_empty() && size(cache) + bytes + upload.grid.size() > budget {
                    let pos = cache
                        .iter()
                        .position(|p| !list[idx..].iter().any(|q| q.origin == p.origin))
                        .unwrap_or(0);
                    cache.remove(pos);
                }
                let slots = upload.slots.unwrap();
                let cache = buffer(
                    d,
                    bytes,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                );
                encoder.copy_buffer_to_buffer(&slots, 0, &cache, 0, slots.size());
                fresh = true;
                Page {
                    rows: 0..data.map[header].div_ceil(256),
                    origin: j.origin,
                    grid: upload.grid,
                    cache,
                    light_planes,
                    ceiling,
                    light,
                }
            };
            let flags = page_flags(v.origin[3], idx == 0, j.placed);
            v.origin = j.origin.extend(flags).to_array();
            // The high bits are only read by the paged expand kernel.
            v.origin[3] |= (page.rows.start as i32) << 10;
            v.size[3] = j.offset;
            // Probes have no page data yet. The main kernel can enter
            // at this page's own sky if no editor objects extend above it.
            v.right[3] = page
                .ceiling
                .max(j.edit_top)
                .max(terrain.peak.get() + 9 - highlands::DATUM) as f32;
            let camera = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Flight page"),
                usage: wgpu::BufferUsages::UNIFORM,
                contents: bytemuck::bytes_of(&v),
            });
            let binding = bind(
                d,
                &layout,
                &[
                    Some(&camera),
                    Some(&page.grid),
                    Some(&frame.pixels),
                    state.edits.as_ref(),
                    frame.beams.as_ref(),
                    Some(&page.cache),
                    Some(&terrain.geometry.borrow()),
                    frame.work.as_ref(),
                    Some(&terrain.plants),
                    Some(&terrain.waves),
                ],
            );
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("Native flight page"),
                    timestamp_writes: timestamps.take(),
                });
                pass.set_bind_group(0, &binding, &[]);
                if fresh {
                    pass.set_pipeline(&terrain.roof);
                    pass.dispatch_workgroups(29, 29, 1);
                }
                let remaining = page.rows.end - page.rows.start;
                let batch = if hidden { remaining.min(64) } else { remaining };
                if batch > 0 {
                    pass.set_pipeline(&terrain.expand);
                    pass.dispatch_workgroups(256, batch, 1);
                    page.rows.start += batch;
                }
                if page.rows.is_empty() && (fresh || batch > 0 || light != page.light) {
                    pass.set_pipeline(&terrain.light);
                    pass.dispatch_workgroups(29, 57, page.light_planes.div_ceil(4));
                    page.light = light;
                }
                if idx == 0 && (v.eye[1] + 1440.).abs() <= 256. {
                    pass.set_pipeline(&terrain.water_tile);
                    pass.dispatch_workgroups(16, 64, 1);
                }
                if !hidden {
                    debug_assert!(page.rows.is_empty());
                    pass.set_pipeline(&self.trace);
                    pass.dispatch_workgroups(j.groups[0], j.groups[1], 1);
                }
            }
            if idx == 0 {
                camera_page = Some(binding);
            }
            cache.push(page);
            commands.push(encoder.finish());
            if fresh {
                gpu.queue.submit(commands.drain(..));
                uploads += 1;
                if uploads % 4 == 0 {
                    d.poll(wgpu::Maintain::Wait);
                }
            }
        }
        if let Some(binding) = camera_page {
            let mut encoder = d.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(terrain.resolve.as_ref().unwrap());
                pass.set_bind_group(0, &binding, &[]);
                pass.dispatch_workgroups(v.size[0].div_ceil(8), v.size[1].div_ceil(8), 1);
            }
            commands.push(encoder.finish());
        }
        gpu.queue.submit(commands);
        if profile {
            d.poll(wgpu::Maintain::Wait);
            eprintln!(
                "flight range={} pages={} skipped={skipped} built={} restored={restored} anticipated={anticipated} gpu_mib={} packed_mib={} above={above} elapsed_ms={:.2}",
                v.forward[3],
                list.len(),
                built,
                size(cache)>>20,
                backing.iter().map(Packed::size).sum::<usize>()>>20,
                start.elapsed().as_secs_f64() * 1000.
            );
        }
        state.pages.anticipate(
            v,
            &list,
            skipped,
            self.seed,
            terrain.peak.get(),
            &state.journal,
        );
        Ok(())
    }
}

impl Highlands {
    /// Copy the diagnostic section after headless capture has finished.
    pub(crate) fn save_hits(&self, gpu: &Gpu, path: &std::path::Path) -> Result<()> {
        self.inspect_hits(gpu, path, None).map(drop)
    }
    pub(crate) fn inspect_hits(
        &self, gpu: &Gpu, path: &std::path::Path, world: Option<&World>,
    ) -> Result<serde_json::Value> {
        if !self.audit_hits {
            return Err("Hit audit requires generated terrain".into());
        }
        let state = self.state.borrow();
        let frame = state.frame.as_ref().ok_or("No frame for hit audit")?;
        let offset = u64::from(frame.size[0]) * u64::from(frame.size[1]) * 8;
        let d = &gpu.device;
        let size = offset * 3 + hit_audit::extra_bytes(self.audit_hits, self.paged);
        let result = buffer(
            d,
            size,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let mut encoder = d.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&frame.pixels, offset, &result, 0, size);
        gpu.queue.submit([encoder.finish()]);
        let (send, recv) = std::sync::mpsc::channel();
        result.slice(..).map_async(wgpu::MapMode::Read, move |v| {
            let _ = send.send(v);
        });
        d.poll(wgpu::Maintain::Wait);
        recv.recv()??;
        let mapped = result.slice(..).get_mapped_range();
        let (hits, directions) = mapped.split_at((offset * 3) as usize);
        let mut data = bytemuck::cast_slice::<u8, [u32; 6]>(hits).to_vec();
        let directions = bytemuck::cast_slice::<u8, [i32; 4]>(directions).to_vec();
        drop(mapped);
        let spatial = (!self.paged).then(|| {
            state.last.map(|key| hit_audit::footprint(&data, key.native.cell))
        }).flatten();
        let mut audit = hit_audit::inspect(&mut data, world, frame.size, self.paged);
        if let (Some(key), Some(world)) = (state.last, world) {
            if !self.paged {
                audit["rays"] = hit_audit::walk(&data, &directions, key, frame.size, world)?;
            }
        }
        if let Some(spatial) = spatial {
            audit["footprint"] = spatial;
        }
        std::fs::write(path, bytemuck::cast_slice(&data))?;
        Ok(audit)
    }
}

#[test]
fn highlands_edits_preserve_flight_probe_clipping_and_flags() {
    for opaque in [0, 2] {
        for first in [false, true] {
            for placed in [false, true] {
                let flags = page_flags(opaque, first, placed);
                assert_eq!(flags & 2, opaque);
                assert_eq!(flags & 8 != 0, first);
                assert_eq!(flags & 32 == 0, placed);
                assert_eq!(flags & (1 | 4 | 16), 0);
                for batch in 0..32 {
                    let probe = probe_flags(flags | (121 << 10), batch);
                    assert_eq!(probe & 31, opaque | 16);
                    assert_eq!(probe >> 5, batch as i32);
                }
            }
        }
    }
}

#[test]
fn highlands_camera_regional_air_matches_raw_column_scan() {
    let mut saved = false;
    for (seed, x0, z0) in [
        (0, -112, -112),
        (71, 848, -304),
        (1718846597, -688, -688),
        (u32::MAX, 7376, -7984),
    ] {
        let mut exact = 0;
        for z in 15..=209 {
            for x in 15..=209 {
                let cap = field::earth::air_from(seed, x0 + x, z0 + z);
                exact = exact.max((cap + 2) * 1024);
            }
        }
        let evaluate = |top| {
            let mut count = 0;
            let value = air_ceiling(
                |x, z, radius| {
                    count += 1;
                    field::earth::air_from_square(seed, x0 + x, z0 + z, radius)
                },
                |y| y <= top,
            );
            (value, count)
        };
        // The old full scan and adaptive proof must agree even at the
        // last admissible native layer on either side of the boundary.
        assert_eq!(evaluate(exact).0, Some(exact));
        assert_eq!(evaluate(exact - 1).0, None);
        let (loose, calls) = evaluate(i32::MAX);
        assert!(loose.unwrap() >= exact);
        assert_eq!(calls, 39 * 39);
        let (excluded, calls) = evaluate((field::earth::TOP - 1) * 1024);
        saved |= excluded.is_some() && calls < 195 * 195;
    }
    assert!(saved);

    // Exercise both ends of the stencil ring, including the last point
    // of the last regional fallback. No unexamined corner can be clear.
    for corner in [(15, 15), (209, 209), (15, 209), (209, 15)] {
        let mut calls = 0;
        let result = air_ceiling(
            |x, z, r| {
                calls += 1;
                if r > 0 || (x, z) == corner {
                    20
                } else {
                    0
                }
            },
            |y| y <= 10 * 1024,
        );
        assert!(result.is_none());
        if corner == (209, 209) {
            assert_eq!(calls, 39 * 39 + 195 * 195);
        }
    }
}

#[test]
fn highlands_edits_preserve_cold_flight_ceiling_after_cached_terrain_proof() {
    use crate::highland_edits::Edits;
    use frontier_world::{Cell, Material};

    let origin = IVec3::new(-112, -24, -112);
    let mut air = std::collections::HashMap::new();
    assert!(above_land(71, origin, &mut air, |_| true));
    let limit = air[&origin].max(10 * 1024);
    let mut clear = |world: &World, peak| {
        let edit = Edits::new(world)
            .flight_bounds(-96 * 1024, -96 * 1024, STRIDE * 1024)
            .map_or(i32::MIN, |b| b.top);
        above_land(71, origin, &mut air, |land| {
            flight_ceiling(land, peak, edit) <= limit
        })
    };
    let world = World::highlands(71);
    assert!(clear(&world, 0));
    assert!(!clear(&world, limit + highlands::DATUM));
    for material in [Material::Water, Material::Stone] {
        let mut edited = world.clone();
        let cell = Cell {
            x: 0,
            y: i64::from(limit + highlands::DATUM),
            z: -1,
        };
        edited.replay_terrain_edits([(cell, material)]);
        assert!(!clear(&edited, 0));
        assert!(clear(&world, 0));
    }
}
