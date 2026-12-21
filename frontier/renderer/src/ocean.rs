//! World-anchored deep-water waves. Only directional energy needs history.
//! Native cell queries share integer phase and rounding rules with WGSL.
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec2};

const N: usize = 16;
const SPACING: i32 = 16384; // 1024 metres between weather samples

// Phase increments in 1/65536 turns per native cell. Four directional
// swell components and four shorter cross seas, with independent periods.
const DX: [i32; 8] = [68, -24, -93, 19, 419, 172, -554, -257];
const DZ: [i32; 8] = [17, 84, -13, -57, -88, 607, 229, -711];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq)]
pub(crate) struct Field {
    pub grid: [i32; 4], // lower left node x,z, maximum excursion, Q16 slope
    phase: [[i32; 4]; 2],
    dx: [[i32; 4]; 2],
    dz: [[i32; 4]; 2],
    amplitude: [[i32; 4]; N * N],
}
impl Default for Field {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// Global run-up is the normal ocean mode. Explicit coordinates still
/// select the isolated finite-volume experiment for A/B comparisons.
pub(crate) fn coastal() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_SURF").map_or(true, |v| v == "1"))
}

impl Field {
    pub fn limit(&self) -> i32 {
        self.grid[2]
    }
    pub fn delta(&self, x: i64, z: i64, depth: i64) -> i32 {
        if self.limit() == 0 || depth < 4 {
            return 0;
        }
        let cap = ((depth - 1) / 3).min(self.limit() as i64) as i32;
        self.displacement(x, z).clamp(-cap, cap)
    }

    // Transmit half the excursion beyond the shoal breaking limit.
    // This lets a crest cross the zero-depth contour and a trough
    // expose the bed. Match coast_head's integer rounding exactly.
    pub fn coast_head(&self, x: i64, z: i64, bed: i32, support: i32, local: i32) -> i32 {
        let raw = self.displacement(x, z);
        let cap = ((-bed - 1) / 3).max(0);
        let offshore = raw.clamp(-cap, cap);
        let height = (raw - offshore) * support;
        let level = offshore + (height + height.signum() * 256) / 512;
        bed.max(level + if bed < 0 { local } else { 0 })
    }

    fn displacement(&self, x: i64, z: i64) -> i32 {
        let x = x as i32;
        let z = z as i32;
        let mut sum = 0;
        let u = x.wrapping_sub(self.grid[0]).clamp(0, 15 * SPACING - 1);
        let v = z.wrapping_sub(self.grid[1]).clamp(0, 15 * SPACING - 1);
        let j = (u / SPACING + 16 * (v / SPACING)) as usize;
        let mix = |a: i32, b: i32, t: i32| a + (((b - a) * (t & 16383)) >> 14);
        for i in 0..4 {
            let row = |j: usize| mix(self.amplitude[j][i], self.amplitude[j + 1][i], u);
            let amp = mix(row(j), row(j + 16), v);
            let wave = |b: usize| {
                let p = x
                    .wrapping_mul(self.dx[b][i])
                    .wrapping_add(z.wrapping_mul(self.dz[b][i]))
                    .wrapping_add(self.phase[b][i]);
                let s = ((p & 65535) >> 4) - 2048;
                (s * (2048 - s.abs())) >> 8
            };
            sum += amp * (wave(0) + (wave(1) >> 2));
        }
        (sum + 524288) >> 20
    }
}

#[derive(Zeroable)]
pub(crate) struct Ocean {
    pub field: Field,
    energy: [[f32; 4]; N * N],
    time: f64,
    elapsed: f32,
}

impl Default for Ocean {
    fn default() -> Self {
        Self::zeroed()
    }
}
impl Ocean {
    pub fn advance(&mut self, eye: DVec3, seed: u64, dt: f32, wind: impl Fn(DVec3) -> Vec2) {
        self.advance_inner(eye, seed, dt, wind, false);
    }
    fn rebuild(&mut self, eye: DVec3, seed: u64) {
        self.advance_inner(eye, seed, 0., |_| Vec2::ZERO, true);
    }
    fn advance_inner(
        &mut self,
        eye: DVec3,
        seed: u64,
        dt: f32,
        wind: impl Fn(DVec3) -> Vec2,
        rebuild: bool,
    ) {
        self.time += dt as f64;
        self.elapsed += dt;
        let base = [eye.x, eye.z].map(|c| ((c / 1024.).floor() as i32 - 7) * SPACING);
        let first = self.field.limit() == 0;
        let shift = [0, 1].map(|i| (base[i] - self.field.grid[i]) / SPACING);
        if rebuild || first || shift != [0, 0] || self.elapsed >= 0.25 {
            let dt = std::mem::take(&mut self.elapsed);
            let old = self.energy;
            let mut peak = 0;
            for j in 0..N * N {
                let x = (j % N) as i32;
                let z = (j / N) as i32;
                let p = DVec3::new(
                    (base[0] + x * SPACING) as f64 / 16.,
                    10.,
                    (base[1] + z * SPACING) as f64 / 16.,
                );
                let air = wind(p).clamp_length_max(36.);
                let prev = |dx: i32, dz: i32| {
                    let a = x + shift[0] + dx;
                    let b = z + shift[1] + dz;
                    (!first && (0..16).contains(&a) && (0..16).contains(&b))
                        .then(|| old[(a + 16 * b) as usize])
                };
                for i in 0..4 {
                    let dir = Vec2::new(DX[i] as f32, DZ[i] as f32).normalize();
                    let drive = air.dot(dir).max(0.);
                    // Amplitude in voxels. Background swell remains in light air.
                    let target = (0.55 + 0.026 * drive * drive).min(14.);
                    let e = prev(0, 0).map_or(target * target, |v| v[i]);
                    let incoming =
                        prev(-(dir.x.round() as i32), -(dir.y.round() as i32)).map_or(e, |v| v[i]);
                    // Upwind transport at deep-water group speed plus wind input
                    // and a longer decay after the wind dies down.
                    let group = 0.5
                        * (9.81 * 4096.
                            / (std::f32::consts::TAU
                                * Vec2::new(DX[i] as f32, DZ[i] as f32).length()))
                        .sqrt();
                    let transported = e + (incoming - e) * (dt * group / 1024.).min(1.);
                    let tau = if target * target > transported {
                        18.
                    } else {
                        120.
                    };
                    let next =
                        transported + (target * target - transported) * (1. - (-dt / tau).exp());
                    self.energy[j][i] = next;
                    self.field.amplitude[j][i] = (next.sqrt() * 256.).round() as i32;
                }
                peak = peak.max(self.field.amplitude[j].iter().sum::<i32>());
            }
            // Linear interpolation cannot exceed the peak sum. Allow for
            // integer rounding and the quarter-amplitude short waves.
            // The parabolic wave has derivative <= 1/8192 per phase
            // unit. Bound motion along both axes plus amplitude changes
            // from bilinear interpolation (4 channels of at most 14 cells).
            let gradient = self
                .field
                .amplitude
                .iter()
                .map(|a| {
                    (0..4)
                        .map(|i| {
                            let rate =
                                4 * (DX[i].abs() + DZ[i].abs()) + DX[i + 4].abs() + DZ[i + 4].abs();
                            a[i] * rate
                        })
                        .sum::<i32>()
                })
                .max()
                .unwrap();
            let slope = (gradient + 127) / 128 + 576;
            self.field.grid = [base[0], base[1], (peak * 5 + 1023) / 1024, slope];
        }
        for i in 0..8 {
            let k = std::f64::consts::TAU * (DX[i] as f64).hypot(DZ[i] as f64) / 4096.;
            let turns = (9.81 * k).sqrt() * self.time / std::f64::consts::TAU;
            let offset =
                (seed.wrapping_add(i as u64).wrapping_mul(0x9e3779b97f4a7c15) >> 48) as i32;
            self.field.phase[i / 4][i % 4] = offset - (turns.fract() * 65536.) as i32;
            self.field.dx[i / 4][i % 4] = DX[i];
            self.field.dz[i / 4][i % 4] = DZ[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain, Material, World};

    #[test]
    fn runup_reaches_both_sides_of_the_old_beach_and_drains() {
        let terrain = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(terrain.clone());
        let mut water = crate::voxel_waves::Surface::default();
        water.observe(&world);
        let mut sites = Vec::new();
        // Includes formerly closed edges, a patch boundary and another bay.
        for (x, z) in [
            (-16976, -15654),
            (-16928, -15654),
            (-16896, -15654),
            (-16816, -15654),
            (-16704, -15654),
            (-16656, -15654),
            (-26592, -14025),
        ] {
            let (z, bed) = (z - 100..=z + 100)
                .find_map(|z| {
                    let bed = world.column(x, z).ground_height_cells();
                    (bed >= 0
                        && bed <= 1
                        && frontier_world::native_lattice::ocean_support(&terrain, [x, z]) > 0)
                        .then_some((z, bed))
                })
                .expect("coastal test column");
            sites.push((Cell { x, y: bed, z }, false, false));
        }
        for _ in 0..240 {
            water
                .ocean
                .advance(DVec3::ZERO, 7, 0.05, |_| Vec2::new(4., 22.));
            for (cell, wet, drained) in &mut sites {
                let stage = water.stage(DVec3::from_array(cell.center_m()), None);
                assert_eq!(water.is_water(&world, *cell), stage.is_some());
                if let Some(h) = stage {
                    let top = (h * 16.) as i64;
                    assert!(top > cell.y);
                    assert!(water.is_water(
                        &world,
                        Cell {
                            y: top - 1,
                            ..*cell
                        }
                    ));
                    assert!(!water.is_water(&world, Cell { y: top, ..*cell }));
                    assert!(!water.is_water(
                        &world,
                        Cell {
                            y: cell.y - 1,
                            ..*cell
                        }
                    ));
                    *wet = true;
                } else if *wet {
                    *drained = true;
                }
            }
        }
        assert!(sites.iter().all(|s| s.2), "{sites:?}");
    }

    #[test]
    fn swash_preserves_deep_waves_and_camera_independence() {
        let mut ocean = Ocean::default();
        let wind = |_: DVec3| Vec2::new(4., 22.);
        ocean.advance(DVec3::ZERO, 7, 3., wind);
        let first = ocean.field;
        ocean.advance(DVec3::new(-6500., 30., -978.), 7, 0., wind);
        for x in -17000..-16600 {
            let z = -15654;
            for bed in -16..=8 {
                let h = first.coast_head(x, z, bed, 256, 0);
                assert!(h >= bed);
                assert_eq!(ocean.field.coast_head(x, z, bed, 256, 0), h);
            }
            assert_eq!(first.coast_head(x, z, -512, 256, 0), first.delta(x, z, 512));
            assert_eq!(first.coast_head(x, z, 0, 0, 0), 0);
        }
    }

    #[test]
    fn ocean_phase_survives_recentring_and_negative_coordinates() {
        let mut ocean = Ocean::default();
        let wind = |p: DVec3| Vec2::new(18. + (p.x / 2000.).sin() as f32, 7.);
        ocean.advance(DVec3::ZERO, 7, 0.5, wind);
        let first = ocean.field;
        ocean.advance(DVec3::new(-1200., 400., 1080.), 7, 0., wind);
        for i in -6000..6001 {
            let x = i * 16;
            let z = i * 7;
            let h = first.delta(x, z, 200);
            assert_eq!(h, ocean.field.delta(x, z, 200));
            assert!(h.abs() <= first.limit());
            assert_eq!(first.delta(x, z, 2), 0);
        }
    }

    #[test]
    fn ocean_wind_builds_and_decays_with_continuous_phase_at_six_km() {
        let mut sea = Ocean::default();
        let eye = DVec3::ZERO;
        sea.advance(eye, 7, 0., |_| Vec2::ZERO);
        let calm = sea.field.limit();
        let mut low = 0;
        let mut high = 0;
        for _ in 0..240 {
            sea.advance(eye, 7, 0.25, |_| Vec2::new(27., 3.));
            let h = sea.field.delta(0, -96000, 1000);
            low = low.min(h);
            high = high.max(h);
        }
        assert!(low < -6 && high > 6);
        let peak = sea.field.limit();
        sea.advance(eye, 7, 0.25, |_| Vec2::ZERO);
        assert!(sea.field.limit() >= peak - 1 && peak > calm);
        for _ in 0..480 {
            sea.advance(eye, 7, 0.25, |_| Vec2::ZERO);
        }
        assert!(sea.field.limit() < peak && sea.field.limit() > calm);
    }

    #[test]
    fn ocean_walker_and_body_agree_away_from_the_interaction_patch() {
        let t = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(t);
        let mut water = crate::voxel_waves::Surface::default();
        water.observe(&world);
        water
            .ocean
            .advance(DVec3::ZERO, 7, 3., |_| Vec2::new(25., 4.));
        let mut moved = 0;
        for x in -48..48 {
            let point = DVec3::new(x as f64, 1., -5500.);
            let top = (water.stage(point, Some(0.)).unwrap() * 16.) as i64;
            moved += usize::from(top != 0);
            assert!(water.is_water(
                &world,
                Cell {
                    x: x * 16,
                    y: top - 1,
                    z: -88000
                }
            ));
            assert!(!water.is_water(
                &world,
                Cell {
                    x: x * 16,
                    y: top,
                    z: -88000
                }
            ));
        }
        assert!(moved > 60);
        let at = Cell {
            x: 0,
            y: 0,
            z: -88000,
        };
        world.set_batch([(at, Material::Stone)]);
        water.observe(&world);
        assert_eq!(water.occupancy(at), None);
    }
}

// The generated field is a function of the energy grid, origin, seed and
// clock. Store the independent values only. Restore the phase without
// giving the wind another opportunity to change the stored energy.
impl Ocean {
    pub(crate) fn write_state(&self, out: &mut Vec<u8>) {
        out.extend(self.time.to_le_bytes());
        out.extend(self.elapsed.to_le_bytes());
        out.extend(self.field.grid[0].to_le_bytes());
        out.extend(self.field.grid[1].to_le_bytes());
        for v in self.energy.iter().flatten() {
            out.extend(v.to_le_bytes());
        }
    }

    pub(crate) fn read_state(data: &mut &[u8], seed: u64) -> crate::Result<Self> {
        use std::io::Read;
        let mut b = [0; 8];
        data.read_exact(&mut b)?;
        let time = f64::from_le_bytes(b);
        let mut next = || -> std::io::Result<[u8; 4]> {
            let mut v = [0; 4];
            data.read_exact(&mut v)?;
            Ok(v)
        };
        let elapsed = f32::from_le_bytes(next()?);
        let x = i32::from_le_bytes(next()?);
        let z = i32::from_le_bytes(next()?);
        if !(0. ..1e10).contains(&time)
            || !(0. ..0.25).contains(&elapsed)
            || [x, z]
                .iter()
                .any(|&n| n % SPACING != 0 || n.unsigned_abs() > 1_000_000_000)
        {
            return Err("Invalid ocean grid or time".into());
        }
        let mut ocean = Self::default();
        for v in ocean.energy.iter_mut().flatten() {
            *v = f32::from_le_bytes(next()?);
            if !(0. ..=196.).contains(v) {
                return Err("Invalid wave energy".into());
            }
        }
        ocean.time = time;
        ocean.field.grid = [x, z, 1, 0];
        let eye = DVec3::new(f64::from(x / SPACING + 7), 0., f64::from(z / SPACING + 7)) * 1024.;
        // Rebuild the field on demand without an energy update.
        ocean.rebuild(eye, seed);
        ocean.elapsed = elapsed;
        Ok(ocean)
    }
}
