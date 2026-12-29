//! Optional display extension for Earth. Native hits, collision, mining,
//! water and the complete paged path never consult these buffers. Every
//! bearing is resident, so rolling or turning does not request data.
use super::{atlas, bind, buffer, field, habitat, highlands, Context, IVec3, NativeEye, Result};
use std::sync::Arc;
use std::thread::JoinHandle;

// The innermost field is already resident in the supported native grid.
// Keep only the five outer height sheets, plus one sparse climate lattice
// per sheet. Climate knots are one quarter as dense along each dimension.
const BANDS: usize = 5;
const TERRAIN: usize = 161;
const CLIMATE: usize = 43;
const HEADER: usize = 4;
const FIELD_WORDS: usize = HEADER + BANDS * (TERRAIN * TERRAIN + CLIMATE * CLIMATE);
const PROFILE_WORDS: usize = 7;
const WORDS: usize = FIELD_WORDS + PROFILE_WORDS * habitat::ATLAS_VARIANTS;
const BEARINGS: u32 = 4096;
const RINGS: u32 = 256;
// The nearest outer sheet is queried to 9216 m (72 of its 80 intervals).
// An eight-knot local shift occupies at most four of the spare intervals.
const MARGIN: i32 = 8;

pub(super) fn requested() -> bool {
    std::env::var("FRONTIER_EARTH_HORIZON").as_deref() == Ok("1")
}

pub(super) struct Pipelines {
    profile: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
    controls: wgpu::Buffer,
    bearings: wgpu::Buffer,
}
impl Pipelines {
    pub(super) fn new(
        d: &wgpu::Device,
        profile: wgpu::ComputePipeline,
        shade: wgpu::ComputePipeline,
    ) -> Self {
        let storage = wgpu::BufferUsages::STORAGE;
        Self {
            profile,
            shade,
            controls: buffer(d, WORDS as u64 * 4, storage | wgpu::BufferUsages::COPY_DST),
            bearings: buffer(d, u64::from(BEARINGS * RINGS) * 8, storage),
        }
    }
    pub(super) fn bytes(&self) -> u64 {
        self.controls.size() + self.bearings.size()
    }
}

type Centre = [i32; 2];
fn centre(eye: NativeEye) -> Centre {
    [eye.cell[0] >> 10, eye.cell[2] >> 10]
}
fn distance([x, z]: Centre, [u, v]: Centre) -> i32 {
    (x - u).abs().max((z - v).abs())
}
fn side(k: usize) -> usize {
    if k < BANDS {
        TERRAIN
    } else {
        CLIMATE
    }
}
fn base(k: usize) -> usize {
    if k < BANDS {
        HEADER + k * TERRAIN * TERRAIN
    } else {
        HEADER + BANDS * TERRAIN * TERRAIN + (k - BANDS) * CLIMATE * CLIMATE
    }
}
fn shift(k: usize) -> usize {
    1 + k % BANDS + if k >= BANDS { 2 } else { 0 }
}
fn origin(c: Centre, k: usize) -> Centre {
    c.map(|v| (v >> shift(k)) - (side(k) as i32 >> 1))
}
fn pack([hot, wet]: [f64; 2]) -> u32 {
    let word = |v: f64| (65535. * v.clamp(0., 1.)).round() as u32;
    word(hot) | (word(wet) << 16)
}

// Orthographic visibility statistics of one unrotated native model.
// The page walk increases along each ray, so the first and last
// pigments are sufficient. Empty rays contribute no area or colour.
const WIDTH: usize = 112;
const HEIGHT: usize = 224;
const TOP: usize = WIDTH * WIDTH;
const SIDE: usize = WIDTH * HEIGHT;
const EMPTY: u32 = u32::MAX;
struct Projection {
    pixels: Vec<u32>,
    canopy: Vec<u8>,
}
impl Projection {
    fn new() -> Self {
        Self {
            pixels: vec![EMPTY; TOP + 4 * SIDE],
            canopy: vec![0; TOP],
        }
    }
    fn add(&mut self, p: IVec3, word: u32) {
        let x = (p.x + 56) as usize;
        let z = (p.z + 56) as usize;
        let y = p.y as usize;
        self.pixels[x + WIDTH * z] = word;
        self.canopy[x + WIDTH * z] = y as u8;
        for j in [TOP + z + WIDTH * y, TOP + 2 * SIDE + x + WIDTH * y] {
            if self.pixels[j] == EMPTY {
                self.pixels[j] = word;
            }
            self.pixels[j + SIDE] = word;
        }
    }
    // Match horizonModel() in horizon.wgsl. Areas in native cells,
    // then exclusive height and radius, mean RGB and leaf fraction,
    // openness and top exposure, then four vertical silhouette bands.
    fn profile(&self, bounds: u32) -> [u32; PROFILE_WORDS] {
        let height = (bounds >> 8) as usize;
        let radius = bounds & 255;
        let mut cover = [0u32; 3];
        let mut totals = [[0u32; 6]; 2];
        let mut bands = [0u32; 4];
        let mut canopy = [0u32; 4];
        for (i, &v) in self.pixels.iter().enumerate() {
            if v == EMPTY {
                continue;
            }
            let side = usize::from(i >= TOP);
            if side == 1 {
                let j = i - TOP;
                cover[1 + j / (2 * SIDE)] += 1;
                let y = j % SIDE / WIDTH;
                bands[4 * y / HEIGHT] += 1;
            } else {
                cover[0] += 1;
                canopy[4 * self.canopy[i] as usize / HEIGHT] += 1;
            }
            let a = &mut totals[side];
            a[0] += v & 255;
            a[1] += (v >> 8) & 255;
            a[2] += (v >> 16) & 255;
            a[3] += (v >> 24) & 1;
            a[4] += (v >> 26) & 7;
            a[5] += (v >> 25) & 1;
        }
        let [top, x, z] = cover;
        let sides = x + z;
        let mean = |a: u32, n: u32| ((a + n / 2) / n.max(1)) as u8;
        let color = |a: [u32; 6], n| {
            u32::from_le_bytes([
                mean(a[0], n), mean(a[1], n), mean(a[2], n), mean(255 * a[3], n),
            ])
        };
        [
            top | ((x / 2) << 16),
            (z / 2) | ((height as u32) << 16) | (radius << 24),
            color(totals[0], top),
            color(totals[1], sides),
            u32::from_le_bytes([
                mean(255 * totals[0][4], 7 * top),
                mean(255 * totals[0][5], top),
                mean(255 * totals[1][4], 7 * sides),
                mean(255 * totals[1][5], sides),
            ]),
            u32::from_le_bytes(bands.map(|n| mean(n * 255, sides))),
            u32::from_le_bytes(canopy.map(|n| mean(n * 255, top))),
        ]
    }
}

// One sparse atlas pass per process, on the existing horizon worker.
// Rotations swap X/Z and mirrors preserve projected area. Only 28 bytes
// per variant accompany a control upload, independent of world area.
fn model_profiles() -> &'static [u32] {
    static PROFILES: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    PROFILES.get_or_init(|| {
        let atlas = atlas();
        let bounds = &atlas[atlas.len() - habitat::ATLAS_VARIANTS..];
        let mut out = Vec::with_capacity(PROFILE_WORDS * bounds.len());
        let mut projection = Projection::new();
        for (kind, &size) in bounds.iter().enumerate() {
            projection.pixels.fill(EMPTY);
            habitat::Site::visit_model(kind, atlas, |p, v| projection.add(p, v));
            out.extend(projection.profile(size));
        }
        out
    })
}

struct Controls {
    centre: Centre,
    words: Vec<u32>,
}

// One contiguous image per band, always snapped to the same world lattice.
// Copy overlapping rows even on diagonal or reversing motion. No new source
// query is needed until a band crosses an actual world knot.
fn build(
    c: Centre,
    old: Option<&Controls>,
    sample: impl Fn(usize, i32, i32) -> u32 + Sync,
) -> Controls {
    let mut words = vec![0u32; WORDS];
    words[0] = c[0] as u32;
    words[1] = c[1] as u32;
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(if old.is_some() { 2 } else { 8 });
    let mut batches: Vec<Vec<(usize, usize, &mut [u32])>> =
        (0..workers).map(|_| Vec::new()).collect();
    let mut remaining = &mut words[HEADER..];
    for k in 0..2 * BANDS {
        let n = side(k);
        let (band, tail) = remaining.split_at_mut(n * n);
        remaining = tail;
        let stride = n.div_ceil(workers);
        for (i, part) in band.chunks_mut(stride * n).enumerate() {
            batches[i].push((k, i * stride, part));
        }
    }
    std::thread::scope(|scope| {
        let sample = &sample;
        for batch in batches {
            scope.spawn(move || {
                for (k, start, part) in batch {
                    let n = side(k);
                    let step = shift(k);
                    let [x, z] = origin(c, k);
                    let [ox, oz] = old.map_or([0, 0], |o| origin(o.centre, k));
                    for (row, output) in part.chunks_exact_mut(n).enumerate() {
                        let y = z + (start + row) as i32;
                        let a = (ox - x).clamp(0, n as i32) as usize;
                        let b = (ox - x + n as i32).clamp(0, n as i32) as usize;
                        if let Some(previous) = old.filter(|_| ((y - oz) as usize) < n && a < b) {
                            let at = base(k) + (y - oz) as usize * n + (x + a as i32 - ox) as usize;
                            output[a..b].copy_from_slice(&previous.words[at..at + b - a]);
                            for j in (0..a).chain(b..n) {
                                output[j] = sample(k, (x + j as i32) << step, y << step);
                            }
                        } else {
                            for (j, value) in output.iter_mut().enumerate() {
                                *value = sample(k, (x + j as i32) << step, y << step);
                            }
                        }
                    }
                }
            });
        }
    });
    Controls { centre: c, words }
}

// Dry heights stay full precision. A submerged crossing is at most
// 550 m below sea (−10 * 64 + 90), so its magnitude fits 17 bits at
// 1/128 m. The remaining 14 bits store the exact signed bracket span,
// at most 8096 + 576. No additional terrain work, planes or transfers.
fn terrain_word((height, span): (f32, u16)) -> u32 {
    if height >= 0. {
        return height.to_bits();
    }
    let depth = (-128. * height).round() as u32;
    debug_assert!(depth < (1 << 17) && span < (1 << 14));
    (1 << 31) | (u32::from(span) << 17) | depth
}

fn generate(seed: u64, c: Centre, old: Option<&Controls>) -> Controls {
    let recipe = highlands::recipe(seed);
    let mut controls = build(c, old, |k, x, z| {
        if k < BANDS {
            terrain_word(field::earth::horizon_control(recipe, x, z, k == 0))
        } else if k == BANDS {
            // Same 512 m world lattice and rounding as the local window.
            pack(field::earth::climate(recipe.seed, x.into(), z.into()))
        } else {
            pack(field::earth::horizon_climate(recipe.seed, x, z))
        }
    });
    controls.words[FIELD_WORDS..].copy_from_slice(model_profiles());
    controls
}
fn launch(seed: u64, c: Centre, old: Option<Arc<Controls>>) -> Option<JoinHandle<Controls>> {
    std::thread::Builder::new()
        .name("Earth horizon".into())
        .spawn(move || generate(seed, c, old.as_deref()))
        .ok()
}

#[derive(Default)]
pub(super) struct Cache {
    data: Option<Arc<Controls>>,
    pending: Option<JoinHandle<Controls>>,
    pub(super) bindings: Option<[wgpu::BindGroup; 2]>,
    pub(super) previous: Option<NativeEye>,
    pub(super) active: bool,
    pub(super) builds: u64,
    pub(super) uploads: u64,
}
impl Cache {
    pub(super) fn start(seed: u64, eye: NativeEye) -> Self {
        Self {
            pending: launch(seed, centre(eye), None),
            ..Self::default()
        }
    }
    // On survey seed switches the camera is known only at encode time.
    // Overlap the new controls with local grid publication in that case.
    pub(super) fn prefetch(&mut self, seed: u64, eye: NativeEye) {
        if self.data.is_none() && self.pending.is_none() {
            self.pending = launch(seed, centre(eye), None);
        }
    }
    fn publish(&mut self, gpu: &Context<'_>, p: &Pipelines, controls: Controls) {
        gpu.queue
            .write_buffer(&p.controls, 0, bytemuck::cast_slice(&controls.words));
        self.data = Some(Arc::new(controls));
        self.previous = None;
        self.uploads += 1;
    }
    pub(super) fn update(
        &mut self,
        gpu: &Context<'_>,
        p: &Pipelines,
        seed: u64,
        eye: NativeEye,
    ) -> Result<bool> {
        let target = centre(eye);
        let shift = |data: &Option<Arc<Controls>>| {
            data.as_ref()
                .map_or(i32::MAX, |q| distance(q.centre, target))
        };
        if self
            .pending
            .as_ref()
            .is_some_and(|h| h.is_finished() || shift(&self.data) > MARGIN)
        {
            let built = self
                .pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| "horizon worker failed")?;
            let delta = distance(built.centre, target);
            if delta <= MARGIN && delta < shift(&self.data) {
                self.publish(gpu, p, built);
            }
        }
        if shift(&self.data) > MARGIN {
            let built = generate(seed, target, self.data.as_deref());
            self.publish(gpu, p, built);
        }
        if shift(&self.data) >= MARGIN / 2 && self.pending.is_none() {
            self.pending = launch(seed, target, self.data.clone());
        }
        let changed = self.previous.replace(eye) != Some(eye);
        self.builds += u64::from(changed);
        Ok(changed)
    }
    pub(super) fn bind(
        &mut self,
        d: &wgpu::Device,
        p: &Pipelines,
        camera: &wgpu::Buffer,
        grid: &wgpu::Buffer,
        pixels: &wgpu::Buffer,
        edits: &wgpu::Buffer,
        cache: &wgpu::Buffer,
        wake: &wgpu::Buffer,
        plants: &wgpu::Buffer,
        waves: &wgpu::Buffer,
        clouds: Option<&super::sky_water::Volume>,
    ) {
        let common = |shade: bool| {
            [
                Some(camera),
                Some(grid),
                shade.then_some(pixels),
                Some(edits),
                None,
                Some(cache),
                shade.then_some(wake),
                None,
                shade.then_some(plants),
                shade.then_some(waves),
                Some(&p.controls),
                Some(&p.bearings),
            ]
        };
        self.bindings = Some([
            bind(d, &p.profile.get_bind_group_layout(0), &common(false)),
            super::bind_sky(d, &p.shade.get_bind_group_layout(0), &common(true), clouds),
        ]);
        self.previous = None;
    }
    pub(super) fn dispatch(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        p: &Pipelines,
        changed: bool,
        [width, height]: [u32; 2],
    ) {
        if !self.active {
            return;
        }
        let bindings = self.bindings.as_ref().unwrap();
        if changed {
            pass.set_pipeline(&p.profile);
            pass.set_bind_group(0, &bindings[0], &[]);
            pass.dispatch_workgroups(BEARINGS, 1, 1);
        }
        pass.set_pipeline(&p.shade);
        pass.set_bind_group(0, &bindings[1], &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
}

#[test]
fn highlands_camera_horizon_controls_do_not_move_with_the_window() {
    let signature = |k: usize, x: i32, z: i32| {
        (x as u32).wrapping_mul(73856093) ^ (z as u32).wrapping_mul(19349663) ^ k as u32
    };
    let mut field = build([-55, 64], None, signature);
    for c in [[-56, 63], [-51, 66], [1, -1], [390, -490]] {
        let shifted = build(c, Some(&field), signature);
        assert_eq!(shifted.words, build(c, None, signature).words);
        field = shifted;
    }
    assert_eq!(pack([0., 1.]), 65535u32 << 16);
    assert_eq!(pack([1., 0.]), 65535);
    // The native grid contains 225 knots, centred on 112. Even a
    // 12-knot window shift and the largest 50 m normal offset keep
    // the two neighbouring controls strictly inside the grid.
    let reach = 6200 + 50;
    let required = (reach + 63) / 64 + 12 + 1;
    assert!(required < 112);
    for k in 0..BANDS {
        let radius = 9216 << k;
        // Directional probes select the next sheet except at the
        // outer edge, where they can reach another six percent.
        let shadow = if k + 1 == BANDS { (6 * radius + 99) / 100 } else { 0 };
        let stride = 128 << k;
        let reach = radius + shadow + MARGIN * 64 + 2 * stride;
        assert!(reach < (TERRAIN as i32 / 2) * stride);
        let climate = radius + MARGIN * 64 + 8 * stride;
        assert!(climate <= (CLIMATE as i32 / 2) * 4 * stride);
    }
}

#[test]
fn highlands_camera_horizon_profile_keeps_only_visible_native_cells() {
    // A bottom red cell and a green cell 3.5 m above it share one
    // top ray. The third blue cell sits alongside the green one.
    let mut projection = Projection::new();
    projection.add(IVec3::ZERO, 255);
    projection.add(IVec3::Y * 56, 0x1f00ff00);
    projection.add(IVec3::Y * 56 + IVec3::X, 0x1fff0000);
    let p = projection.profile(1 | (57 << 8));
    assert_eq!(p[0], 2 | (2 << 16));
    assert_eq!(p[1], 3 | (57 << 16) | (1 << 24));
    assert_eq!(p[2].to_le_bytes(), [0, 128, 128, 255]);
    // Four X-facing samples and six Z-facing, of which four are red.
    assert_eq!(p[3].to_le_bytes(), [102, 77, 77, 153]);
    assert_eq!(p[4].to_le_bytes(), [255, 255, 153, 153]);
    assert_eq!(p[5].to_le_bytes(), [102, 153, 0, 0]);
    assert_eq!(p[6].to_le_bytes(), [0, 255, 0, 0]);
}

#[test]
fn highlands_camera_horizon_keeps_submerged_density_span() {
    for elevation in [0., 0.0003, 0.5, 123.719, 3674.] {
        assert_eq!(terrain_word((elevation, 275)), elevation.to_bits());
    }
    for elevation in [-0.0003, -0.5, -12.972, -38., -550.] {
        for span in [1, 192, 1267, 8672] {
            let word = terrain_word((elevation, span));
            assert_ne!(word >> 31, 0);
            assert_eq!((word >> 17) & 16383, u32::from(span));
            let restored = -((word & 131071) as f32) / 128.;
            assert!((elevation - restored).abs() <= 1. / 256.);
        }
    }
}
