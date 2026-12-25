//! Experimental display reconstruction for local flight. Physics, edits
//! and picking never read this state. A native frame initializes history
//! after a cut, then the sampler visits each pixel once per cycle.
use super::{HitKey, View};
use glam::{IVec3, Vec3};

pub(super) fn requested() -> u32 {
    match std::env::var("FRONTIER_SAMPLING").as_deref() {
        Ok("temporal1") => 1,
        Ok("temporal2") => 2,
        Ok("temporal3") => 3,
        _ => 0,
    }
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
        _ => 1,
    }
}

pub(super) fn name(stride: u32) -> &'static str {
    match stride {
        1 => "temporal1",
        2 => "temporal2",
        3 => "temporal3",
        _ => "native",
    }
}

fn phase(stride: u32, step: u32) -> [u32; 2] {
    let x = step % stride;
    [x, (x + step / stride) % stride]
}

fn continuous(old: HitKey, new: HitKey) -> bool {
    let position = |key: HitKey| IVec3::from_slice(&key.native.cell).as_i64vec3();
    let jump = position(new) - position(old);
    // A teleport, abrupt lens or range change, or large rotation seeds
    // the whole display again. Smaller disocclusions are tested per ray.
    // A fast crossing at 425 m/s travels 21.25 m per 50 ms tick.
    // Cap the coarse translation test at two 16 m terrain stencils.
    // Reject extreme coordinates before squaring the i64 difference.
    const MAX_CELLS: i64 = 32 * 16;
    if jump.abs().max_element() > MAX_CELLS
        || jump.length_squared() > MAX_CELLS * MAX_CELLS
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
    pub(super) stationary_quadrant: Option<[u32; 2]>,
    pub(super) stationary_frames: u64,
    previous_light: Option<[f32; 4]>,
    pub(super) stride: u32,
    pub(super) offset: [u32; 2],
    pub(super) seeded: u64,
    pub(super) sparse: u64,
    pub(super) full: u64,
    pub(super) samples: u64,
}

impl Sequence {
    /// The two unused lanes of the local Q19 camera carry the stride
    /// and the two-dimensional sample phase plus history plane. A zero stride keeps the
    /// existing exact path, including the stationary dry-hit cache.
    pub(super) fn prepare(
        &mut self,
        stride: u32,
        previous: Option<HitKey>,
        key: HitKey,
        unavailable: bool,
        view: &mut View,
    ) -> bool {
        let [width, height, _, _] = view.size;
        self.stride = 1;
        self.offset = [0; 2];
        if stride == 0 || unavailable || width.min(height) < 8 {
            self.previous_light = None;
            self.stationary_quadrant = None;
            return false;
        }
        let coherent = previous.is_some_and(|old| continuous(old, key))
            && self.previous_light.is_some_and(|old| {
                old.iter().zip(view.sunlight).all(|(a, b)| (a - b).abs() < 0.15)
            });
        self.previous_light = Some(view.sunlight);
        if coherent {
            let [x, y] = phase(stride, self.next);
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
            self.samples += u64::from((width - x).div_ceil(stride))
                * u64::from((height - y).div_ceil(stride));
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
