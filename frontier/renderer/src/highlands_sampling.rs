//! Display reconstruction for local Earth. Physics, edits
//! and picking never read this state. A native frame initializes history
//! after a cut, then the sampler visits each pixel once per cycle.
use super::{HitKey, View};
use glam::{IVec3, Vec3};

// These ids also specialize AA_MODE in the local Earth shader. They
// select display work only. The native tap grid always uses stride 1..3.
pub(super) const STABLE: u32 = 4;
pub(super) const FAST: u32 = 5;
pub(super) const ADAPTIVE: u32 = 6;
pub(super) const CHECKER: u32 = 7;
pub(super) const FLIGHT: u32 = 8;

pub(super) fn paired(mode: u32) -> bool {
    matches!(mode, ADAPTIVE | CHECKER | FLIGHT)
}

fn companion(stride: u32, [x, y]: [u32; 2]) -> [u32; 2] {
    [(x + 1) % stride, (y + stride - 1) % stride]
}

// Shader storage is independent of the display mode. Ordinary local Earth
// sessions use the same defaults in the packaged and worktree builds.
// Explicit sampling modes (including eval's native control) stay independent.
pub(super) fn requested(ordinary: bool) -> (u32, bool) {
    let mode = std::env::var("FRONTIER_SAMPLING").ok();
    let meadow = std::env::var("FRONTIER_EVAL_MEADOW").ok();
    display(mode.as_deref(), meadow.as_deref(), ordinary)
}

fn display(mode: Option<&str>, meadow: Option<&str>, ordinary: bool) -> (u32, bool) {
    if ordinary && mode.is_none() && meadow.is_none() {
        return (ADAPTIVE, true);
    }
    let sampling = match mode {
        Some("temporal1") => 1,
        Some("temporal2") => 2,
        Some("temporal3") => 3,
        Some("stable") => STABLE,
        Some("fast") => FAST,
        Some("adaptive") => ADAPTIVE,
        Some("checker") => CHECKER,
        Some("flight") => FLIGHT,
        _ => 0,
    };
    (sampling, meadow == Some("1"))
}

#[test]
fn highlands_camera_earth_defaults_preserve_explicit_controls() {
    assert_eq!(display(None, None, true), (ADAPTIVE, true));
    assert_eq!(display(None, None, false), (0, false));
    assert_eq!(display(None, Some("0"), true), (0, false));
    assert_eq!(display(Some("native"), None, true), (0, false));
    assert_eq!(display(Some("reference64"), None, true), (0, false));
    assert_eq!(display(Some("adaptive"), None, true), (ADAPTIVE, false));
    assert_eq!(display(Some("adaptive"), Some("1"), true), (ADAPTIVE, true));
    assert_eq!(display(Some("native"), Some("1"), true), (0, true));
    assert_eq!(display(Some("adaptive"), Some("1"), false), (ADAPTIVE, true));
}

/// Fixed subpixel grids are a survey reference only. Each sample traces
/// the same world at the original resolution, light, wave time and pose.
pub(super) fn reference_samples() -> u32 {
    if std::env::var_os("FRONTIER_FLYOVER_PIPE").is_none() {
        return 1;
    }
    match std::env::var("FRONTIER_SAMPLING").as_deref() {
        Ok("reference4") => 4,
        Ok("reference16") => 16,
        Ok("reference64") => 64,
        Ok("reference256") => 256,
        _ => 1,
    }
}

pub(super) fn name(stride: u32) -> &'static str {
    match stride {
        1 => "temporal1",
        2 => "temporal2",
        3 => "temporal3",
        STABLE => "stable",
        FAST => "fast",
        ADAPTIVE => "adaptive",
        CHECKER => "checker",
        FLIGHT => "flight",
        _ => "native",
    }
}

fn phase(stride: u32, step: u32) -> [u32; 2] {
    let x = step % stride;
    [x, (x + step / stride) % stride]
}

pub(super) fn history_limit_m() -> i64 {
    #[cfg(feature = "worktree-shaders")]
    {
        static LIMIT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        return *LIMIT.get_or_init(|| {
            if std::env::var("FRONTIER_EVAL_WIDE_HISTORY").as_deref() == Ok("1") {
                48
            } else {
                32
            }
        });
    }
    #[cfg(not(feature = "worktree-shaders"))]
    32
}

fn continuous(old: HitKey, new: HitKey) -> bool {
    within_history(old, new, history_limit_m())
}

fn within_history(old: HitKey, new: HitKey, limit_m: i64) -> bool {
    let position = |key: HitKey| IVec3::from_slice(&key.native.cell).as_i64vec3();
    let jump = position(new) - position(old);
    // A teleport, abrupt lens or range change, or large rotation seeds
    // the whole display again. Smaller disocclusions are tested per ray.
    // A fast crossing at 425 m/s travels 21.25 m per 50 ms tick.
    // Default to two terrain stencils. Test three at supersonic speeds.
    // Reject extreme coordinates before squaring the i64 difference.
    let max_cells = limit_m * 16;
    if jump.abs().max_element() > max_cells
        || jump.length_squared() > max_cells * max_cells
        || old.projection[0][3] != new.projection[0][3]
        || old.peak.abs_diff(new.peak) > 32
    {
        return false;
    }
    old.projection.iter().zip(&new.projection).all(|(a, b)| {
        let a = Vec3::from_slice(a);
        let b = Vec3::from_slice(b);
        let scale = a.length_squared().min(b.length_squared());
        scale > 0. && (a - b).length_squared() < scale * 0.065
    })
}

#[derive(Default)]
pub(super) struct Sequence {
    next: u32,
    pub(super) bypassed: bool,
    pub(super) stationary_quadrant: Option<[u32; 2]>,
    pub(super) stationary_frames: u64,
    previous_light: Option<[f32; 4]>,
    pub(super) stride: u32,
    pub(super) offset: [u32; 2],
    pub(super) seeded: u64,
    pub(super) sparse: u64,
    pub(super) full: u64,
    pub(super) samples: u64,
    // A conservative count for GPU-selected taps, separate from the
    // exactly known base grid. No synchronization for frame statistics.
    pub(super) optional_samples: u64,
}

impl Sequence {
    /// The two unused lanes of the local Q19 camera carry the stride
    /// and the two-dimensional sample phase plus history plane. A zero stride keeps the
    /// existing exact path, including the stationary dry-hit cache.
    pub(super) fn prepare(
        &mut self,
        mode: u32,
        previous: Option<HitKey>,
        key: HitKey,
        unavailable: bool,
        view: &mut View,
    ) -> bool {
        let stride = match mode {
            STABLE => 1,
            FAST | ADAPTIVE | CHECKER => 2,
            FLIGHT => 3,
            _ => mode,
        };
        let [width, height, _, _] = view.size;
        self.stride = 1;
        self.offset = [0; 2];
        self.bypassed = stride != 0 && (unavailable || width.min(height) < 8);
        if stride == 0 || self.bypassed {
            // Zero selects direct full-rate shading. Stride one would
            // write a seed that requires the reconstruction pass.
            view.native.cell[3] = 0;
            view.native.phase[3] = 0;
            self.previous_light = None;
            self.stationary_quadrant = None;
            return false;
        }
        let coherent = previous.is_some_and(|old| continuous(old, key))
            && self.previous_light.is_some_and(|old| {
                old.iter()
                    .zip(view.sunlight)
                    .all(|(a, b)| (a - b).abs() < 0.15)
            });
        self.previous_light = Some(view.sunlight);
        if coherent {
            // A diagonal pair alternates checkerboard parity every frame.
            // Visit all four base phases even in a tile with no extra rays.
            let [x, y] = if matches!(mode, ADAPTIVE | CHECKER) {
                let q = self.next & 3;
                [(q ^ (q >> 1)) & 1, q >> 1]
            } else {
                phase(stride, self.next)
            };
            self.stride = stride;
            self.offset = [x, y];
            view.native.cell[3] = stride as i32;
            // Every pixel gets the four quadrants in the same order,
            // even if the stop begins halfway through a cycle. Bits
            // 17..20 hold stationary, reset and quadrant, respectively.
            let still = previous == Some(key);
            let mut phase = x | (y << 8) | ((self.next & 1) << 16);
            // A dense temporal frame needs a marker distinct from a
            // one-ray seed. Dither the primary ray through all four
            // quadrants during motion as well as at rest.
            if stride == 1 {
                phase |= (1 << 21) | (self.next << 19);
                self.full += 1;
            } else {
                self.sparse += 1;
            }
            if still {
                phase |= 1 << 17;
                phase |= u32::from(self.stationary_quadrant.is_none()) << 18;
                let quadrant = self.next / (stride * stride);
                phase |= quadrant << 19;
                let u = quadrant & 1;
                self.stationary_quadrant = Some([u, u ^ (quadrant >> 1)]);
                self.stationary_frames += 1;
            } else {
                self.stationary_quadrant = None;
            }
            view.native.phase[3] = phase as i32;
            self.next = (self.next + 1) % (4 * stride * stride);
            if !still && paired(mode) {
                let [u, v] = companion(stride, self.offset);
                let extra = u64::from((width - u).div_ceil(stride))
                    * u64::from((height - v).div_ceil(stride));
                if mode == CHECKER {
                    self.samples += extra;
                } else {
                    self.optional_samples += extra;
                }
            }
            self.samples +=
                u64::from((width - x).div_ceil(stride)) * u64::from((height - y).div_ceil(stride));
        } else {
            view.native.cell[3] = 1;
            self.seeded += 1;
            self.next = 0;
            self.stationary_quadrant = None;
            self.samples += u64::from(width) * u64::from(height);
        }
        true
    }
}

#[test]
fn highlands_camera_adaptive_history_recovers_after_resize() {
    use bytemuck::Zeroable;
    let mut v = View::zeroed();
    v.size = [1920, 1080, 0, 0];
    v.forward = [0., 0., 1., 6000.];
    v.right[0] = 1.5;
    v.up[1] = 1.;
    let mut seq = Sequence::default();
    let key = HitKey::new(&v, 0);
    assert!(seq.prepare(ADAPTIVE, None, key, false, &mut v));
    assert!(seq.prepare(ADAPTIVE, Some(key), key, false, &mut v));
    assert_eq!(v.native.cell[3], 2);
    assert!(!seq.prepare(ADAPTIVE, Some(key), key, true, &mut v));
    assert!(seq.bypassed);
    assert_eq!((v.native.cell[3], v.native.phase[3]), (0, 0));
    assert!(seq.prepare(ADAPTIVE, Some(key), key, false, &mut v));
    assert!(!seq.bypassed);
    assert_eq!(v.native.cell[3], 1);
    assert_eq!(seq.seeded, 2);
}

#[test]
fn highlands_camera_stopping_samples_every_subpixel_and_preserves_history() {
    use bytemuck::Zeroable;
    for stride in [1, 2, 3] {
        let mut base = View::zeroed();
        base.forward = [0., 0., 1., 6000.];
        base.right[0] = 1.5;
        base.up[1] = 1.;
        base.size = [17, 13, 7, 0];
        let mut seq = Sequence::default();
        let mut previous = None;
        let mut coverage = [[0; 4]; 17 * 13];
        for frame in 0..=4 * stride * stride + 4 {
            let mut view = base;
            let resume = frame == 4 * stride * stride + 4;
            view.native.cell[0] = frame.min(3) as i32 + i32::from(resume);
            let key = HitKey::new(&view, 15);
            assert!(seq.prepare(stride, previous, key, false, &mut view));
            previous = Some(key);
            if frame == 0 {
                assert_eq!(view.native.cell[3], 1);
                continue;
            }
            let p = view.native.phase[3] as u32;
            assert_eq!((p >> 16) & 1, (frame - 1) & 1);
            let still = frame >= 4 && frame < 4 * stride * stride + 4;
            assert_eq!(p & (1 << 17) != 0, still);
            assert_eq!(p & (1 << 18) != 0, frame == 4);
            assert_eq!(view.native.cell[3] as u32, stride);
            if still {
                for y in ((p >> 8) & 255..13).step_by(stride as usize) {
                    for x in (p & 255..17).step_by(stride as usize) {
                        coverage[(x + 17 * y) as usize][((p >> 19) & 3) as usize] += 1;
                    }
                }
            }
        }
        assert_eq!(coverage, [[1; 4]; 17 * 13]);
        assert_eq!(seq.seeded, 1);
        assert_eq!(seq.stationary_frames, u64::from(4 * stride * stride));
        assert_eq!(seq.stationary_quadrant, None);
    }
}

#[test]
fn highlands_camera_temporal_one_measures_every_pixel_under_motion() {
    use bytemuck::Zeroable;
    let mut base = View::zeroed();
    base.forward = [0., 0., 1., 6000.];
    base.right[0] = 1.5;
    base.up[1] = 1.;
    base.size = [17, 13, 7, 0];
    let mut seq = Sequence::default();
    let mut previous = None;
    for i in 0..=9 {
        let mut view = base;
        view.native.cell[0] = if i == 9 { 2000 } else { i };
        let key = HitKey::new(&view, 15);
        assert!(seq.prepare(1, previous, key, false, &mut view));
        assert_eq!(view.native.cell[3], 1);
        let code = view.native.phase[3];
        if i == 0 || i == 9 {
            assert_eq!(code, 0);
        } else {
            assert_ne!(code & (1 << 21), 0);
            assert_eq!((code >> 19) & 3, (i - 1) % 4);
            assert_eq!(code & (1 << 17), 0);
            assert_eq!(seq.offset, [0; 2]);
        }
        previous = Some(key);
    }
    assert_eq!((seq.full, seq.sparse, seq.seeded), (8, 0, 2));
    assert_eq!(seq.samples, 10 * 17 * 13);
    let mut view = base;
    assert!(!seq.prepare(0, previous, HitKey::new(&base, 15), false, &mut view));
}

#[test]
fn highlands_camera_sampling_covers_non_multiple_dimensions_and_resets() {
    use bytemuck::Zeroable;
    for stride in [2, 3] {
        let mut base = View::zeroed();
        base.forward = [0., 0., 1., 6000.];
        base.right[0] = 1.5;
        base.up[1] = 1.;
        base.size = [17, 13, 7, 0];
        let mut sequence = Sequence::default();
        let mut previous = None;
        let mut seen = [0; 17 * 13];
        for index in 0..=2 * stride * stride {
            let mut view = base;
            view.native.cell[0] = index as i32 - 4;
            let key = HitKey::new(&view, 15);
            assert!(sequence.prepare(stride, previous, key, false, &mut view));
            previous = Some(key);
            if index == 0 {
                assert_eq!(view.native.cell[3], 1);
                continue;
            }
            let shift = view.native.phase[3] as usize;
            assert_eq!(shift >> 16, (index as usize - 1) % 2);
            for y in ((shift >> 8) & 255..13).step_by(stride as usize) {
                for x in (shift & 255..17).step_by(stride as usize) {
                    seen[x + 17 * y] += 1;
                }
            }
        }
        assert_eq!(seen, [2; 17 * 13]);
        assert_eq!(sequence.samples, 3 * 17 * 13);
        let mut crossing = base;
        crossing.native.cell[2] = 340;
        let key = HitKey::new(&crossing, 15);
        assert!(continuous(previous.unwrap(), key));
        crossing.native.cell[0] = 400;
        assert!(!continuous(previous.unwrap(), HitKey::new(&crossing, 15)));
        for change in 0..5 {
            let mut view = base;
            match change {
                0 => view.native.cell[0] += 600,
                1 => view.right[0] *= -1.,
                2 => view.sunlight[2] = 1.,
                3 => view.forward[3] = 800.,
                _ => previous = None,
            }
            let key = HitKey::new(&view, 15);
            assert!(sequence.prepare(stride, previous, key, false, &mut view));
            assert_eq!(view.native.cell[3], 1);
        }
    }
}

#[test]
fn highlands_camera_wide_history_only_relaxes_translation() {
    use bytemuck::Zeroable;
    let mut view = View::zeroed();
    view.forward[2] = 1.;
    view.right[0] = 1.;
    view.up[1] = 1.;
    let start = HitKey::new(&view, 15);
    view.native.cell[0] = 534;
    let next = HitKey::new(&view, 15);
    assert!(!within_history(start, next, 32));
    assert!(within_history(start, next, 48));
    view.native.cell[2] = 600;
    assert!(!within_history(start, HitKey::new(&view, 15), 48));
    view.native.cell[2] = 0;
    view.forward[2] = -1.;
    assert!(!within_history(start, HitKey::new(&view, 15), 48));
}

#[test]
fn highlands_camera_diagonal_phase_counts_and_stop() {
    use bytemuck::Zeroable;
    for mode in [STABLE, FAST, ADAPTIVE, CHECKER, FLIGHT] {
        let optional = matches!(mode, ADAPTIVE | FLIGHT);
        let mut view = View::zeroed();
        view.size = [17, 13, 0, 0];
        view.forward[2] = 1.;
        view.right[0] = 1.;
        view.up[1] = 1.;
        let mut seq = Sequence::default();
        let mut old = None;
        let mut base = [0; 221];
        let mut extra = [0; 221];
        for step in 0..=if mode == FLIGHT { 9 } else { 4 } {
            view.native.cell[0] = step;
            let key = HitKey::new(&view, 15);
            assert!(seq.prepare(mode, old, key, false, &mut view));
            old = Some(key);
            if step == 0 {
                continue;
            }
            let [x, y] = seq.offset;
            let s = seq.stride;
            if matches!(mode, CHECKER | ADAPTIVE) {
                assert_eq!(x ^ y, (step as u32 - 1) % 2);
            }
            for i in 0..221u32 {
                let tap = [i % 17 % s, i / 17 % s];
                base[i as usize] += u32::from(tap == [x, y]);
                if paired(mode) {
                    let alt = companion(s, [x, y]);
                    assert_ne!(alt, [x, y]);
                    extra[i as usize] += u32::from(tap == alt);
                }
            }
        }
        assert_eq!(base, [if mode == STABLE { 4 } else { 1 }; 221]);
        if paired(mode) {
            assert_eq!(extra, [1; 221]);
        }
        let count = match mode {
            STABLE => 5,
            CHECKER => 3,
            _ => 2,
        };
        assert_eq!(seq.samples, count * 221);
        assert_eq!(seq.optional_samples, if optional { 221 } else { 0 });
        let key = old.unwrap();
        assert!(seq.prepare(mode, old, key, false, &mut view));
        assert!(seq.stationary_quadrant.is_some());
        assert_eq!(seq.optional_samples, if optional { 221 } else { 0 });
    }
}

#[test]
fn highlands_camera_meadow_skip_bounds_reachable_depth() {
    let bits = |i: i32| IVec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1);
    for p in [IVec3::new(-257, -1440, 256), IVec3::new(89, -1, -487)] {
        let base = p & IVec3::splat(-256);
        for i in 0..64 {
            // Off-axis rays and camera forward can have different signs.
            let sg = bits(i) * 2 - IVec3::ONE;
            let eye = p - sg * IVec3::new(89_999, 12_000, 25_000);
            let signs = bits(i >> 3) * 2 - IVec3::ONE;
            let forward = (signs.as_vec3() * Vec3::new(7., 2., 3.)).normalize();
            let far = base + bits(i) * 255;
            let back = IVec3::select((sg * signs).cmplt(IVec3::ZERO), far, p);
            for predict in [false, true] {
                let (test, slack) = if predict {
                    (base + 128, 129.)
                } else {
                    (back, 1.)
                };
                let z = (test - eye).as_vec3().dot(forward) - slack * forward.abs().dot(Vec3::ONE);
                // An affine minimum occurs at a corner. Check every cell
                // box corner against every extreme Q19 camera phase.
                for j in 0..64 {
                    let mut cell = base + bits(j) * 255;
                    if !predict {
                        cell = cell.clamp(p.min(far), p.max(far));
                    }
                    let phase = bits(j >> 3).as_dvec3() * (524_287. / 524_288.);
                    let centre = (cell - eye).as_dvec3() + 0.5 - phase;
                    assert!(f64::from(z) <= centre.dot(forward.as_dvec3()));
                }
            }
        }
    }
}

#[test]
fn highlands_camera_petal_masks_match_nearest_sites_across_zero() {
    // Adjacent centres test distance before hash. Centres at ±1 give
    // four diagonal ties at (0, 0) and axial ties along both axes.
    for gap in [0, 1] {
        let centre = |q: i32| 4 * q + if q & 1 == 0 { gap } else { 3 };
        for layout in 0i32..256 {
            // Each of the four sites may be absent, a spike, a cross or a disc.
            let site = |x: i32, z: i32| {
                let k = ((x & 1) + 2 * (z & 1)) as usize;
                let hash = [0x8000_0000u32, 7, u32::MAX, 0x7fff_ffff][k];
                (hash, centre(x), centre(z), ((layout >> (2 * k)) & 3) - 1)
            };
            for p in 0i32..64 {
                let (x, z) = (p % 8 - 4, p / 8 - 4);
                // Shader gathers four proposals for the entire 3x3 footprint.
                let masks = [0, 1, 2, 3].map(|j| {
                    let (h, cx, cz, radius) = site(((x - 2) >> 2) + j % 2, ((z - 2) >> 2) + j / 2);
                    let (u, v) = (cx - x, cz - z);
                    let dot = if radius >= 0 && u.abs().max(v.abs()) <= 2 {
                        1u32 << (12 + u + 5 * v)
                    } else {
                        0
                    };
                    let wide = if radius >= 1 { dot } else { 0 };
                    let row = (wide << 1) | (wide >> 1);
                    let edge = row | (wide << 5) | (wide >> 5);
                    let rim = if radius == 2 {
                        (row << 5) | (row >> 5)
                    } else {
                        0
                    };
                    (h, [dot, edge, rim])
                });
                let union = |d: usize, before: Option<u32>| {
                    masks
                        .iter()
                        .filter(|(h, _)| before.is_none_or(|key| *h < key))
                        .fold(0, |bits, (_, m)| bits | m[d])
                };
                let dots = union(0, None);
                let closer = dots | union(1, None);
                let winners = masks.map(|(h, [dot, edge, rim])| {
                    (
                        h,
                        [
                            dot,
                            edge & !(dots | union(1, Some(h))),
                            rim & !(closer | union(2, Some(h))),
                        ],
                    )
                });
                for j in 0i32..9 {
                    let (u, v) = (x + j % 3 - 1, z + j / 3 - 1);
                    let bit = 1u32 << (6 + j % 3 + 5 * (j / 3));
                    let mut actual = None;
                    for (hash, ranks) in winners {
                        for (rank, mask) in ranks.into_iter().enumerate() {
                            if bit & mask != 0 {
                                assert!(actual.replace((rank as i32, hash)).is_none());
                            }
                        }
                    }
                    // Independent native query for this one cell, using floor division.
                    let mut expected = None;
                    for sz in (v - 1).div_euclid(4)..=(v + 1).div_euclid(4) {
                        for sx in (u - 1).div_euclid(4)..=(u + 1).div_euclid(4) {
                            let (h, cx, cz, r) = site(sx, sz);
                            let d = (cx - u).pow(2) + (cz - v).pow(2);
                            if d <= r && expected.is_none_or(|old| (d, h) < old) {
                                expected = Some((d, h));
                            }
                        }
                    }
                    assert_eq!(
                        actual, expected,
                        "gap={gap} layout={layout} p={p} cell=({u},{v})"
                    );
                }
            }
        }
    }
}

#[test]
fn highlands_camera_box_support_bounds_a_pixel() {
    use glam::DVec3;
    // Independent slab intersection checks the analytical support lines
    // in cellCoverage. Test all octants and views crossing a cube axis.
    fn edge(c: f64, dx: f64, dy: f64) -> f64 {
        let a = dx.abs().max(dy.abs()).max(1e-10);
        let b = dx.abs().min(dy.abs()).max(1e-10);
        let tail = (0.5 * (a + b) - c.abs()).max(0.);
        let p = if tail < b {
            tail * tail / (2. * a * b)
        } else {
            0.5 - c.abs() / a
        };
        if c < 0. {
            p
        } else {
            1. - p
        }
    }
    assert!((edge(0.25, 1., 0.) - 0.75).abs() < 1e-10);
    assert!((edge(-0.5, 1., 1.) - 0.125).abs() < 1e-10);
    let mut tested = 0;
    for x in [-5., -0.75, -0.1, 0., 0.49, 2.] {
        for y in [-2., -0.25, 0.5, 8.] {
            for z in [-10., 3., 80.] {
                let centre = DVec3::new(x, y, z);
                let signs = centre.map(|v| if v >= 0. { 1. } else { -1. });
                let lo = centre.abs() - 0.5;
                let dx = centre.cross(DVec3::Y).normalize() * 0.85;
                let dy = centre.cross(dx).normalize() * 0.8;
                let dir = centre + dx * 0.38 - dy * 0.27;
                let mut bound = 1f64;
                for i in 0..3 {
                    for j in 0..3 {
                        if i == j {
                            continue;
                        }
                        let b = lo[j] + if lo[i] < 0. { 0. } else { 1. };
                        if b <= 0. {
                            continue;
                        }
                        let f = |v: DVec3| b * v[i] * signs[i] - lo[i] * v[j] * signs[j];
                        bound = bound.min(edge(f(dir), f(dx), f(dy)));
                    }
                }
                const SIDE: usize = 64;
                let offset = |i: usize| (i as f64 + 0.5) / SIDE as f64 - 0.5;
                let mut hits = 0;
                for row in 0..SIDE {
                    for col in 0..SIDE {
                        let ray = dir + dx * offset(col) + dy * offset(row);
                        let a = (centre - 0.5) / ray;
                        let b = (centre + 0.5) / ray;
                        hits +=
                            usize::from(a.min(b).max_element().max(0.) <= a.max(b).min_element());
                    }
                }
                let area = hits as f64 / (SIDE * SIDE) as f64;
                // A straight boundary crosses at most two rows/columns
                // per unit of subpixel spacing in this midpoint estimate.
                assert!(area <= bound + 2. / SIDE as f64);
                tested += usize::from(bound > 0.05 && bound < 0.95);
            }
        }
    }
    assert!(tested > 25);
}
