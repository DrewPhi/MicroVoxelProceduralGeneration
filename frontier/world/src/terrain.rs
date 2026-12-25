//! CPU-canonical, seeded mountain heightfield, independent of renderer spacing.
//! Greenfield gradient noise/FBM composition; no external implementation copied.
use crate::{native_lattice, voxel_size, Cell, Material};
use std::sync::atomic::{AtomicU64, Ordering};
#[path = "runway.rs"]
mod runway;
pub use runway::DirtRunway;
#[path = "waterfall.rs"]
mod waterfall;
pub use waterfall::WaterfallMask;
#[path = "seeded_world.rs"]
pub(crate) mod seeded_world;
pub use seeded_world::{
    SeededBiome, SeededFields, SEEDED_WORLD_APPEARANCE_VERSION, SEEDED_WORLD_SOURCE_VERSION,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceFlow {
    /// Positive components follow the downhill direction, in metres per metre.
    pub downhill_grade: [f64; 2],
    pub velocity_mps: [f64; 2],
}

/// A steep, supplied reach from the procedural drainage graph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterfallReach {
    pub upstream: [f64; 3],
    pub downstream: [f64; 3],
    pub half_width: f64,
    /// Perennial discharge from the accumulated procedural runoff.
    pub discharge_m3s: f64,
}

/// Canonical solid and static-water ownership of a heightfield column.
/// For Highlands this is only the upper envelope. Use WorldColumn::material
/// or World::material for occupancy below an overhang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainColumn {
    pub ground_top: i64,
    pub visible_top: i64,
    pub ground_surface: Material,
    pub ground_subsurface: Material,
    /// Thickness in native cells of snow or ice above the mineral bed.
    pub cover_depth: u16,
}
impl TerrainColumn {
    pub fn material(self, y: i64) -> Material {
        if y >= self.visible_top {
            Material::Air
        } else if y >= self.ground_top {
            Material::Water
        } else if y >= self.ground_top - i64::from(self.cover_depth.max(1)) {
            self.ground_surface
        } else if y >= self.ground_top - i64::from(self.cover_depth) - 12 {
            self.ground_subsurface
        } else {
            Material::Stone
        }
    }
    pub fn top_material(self) -> Material {
        if self.visible_top > self.ground_top {
            Material::Water
        } else {
            self.ground_surface
        }
    }
}

/// Noise/composition and material definition version, independent of the fixture.
pub const FBM_SOURCE_VERSION: u32 = 1;
/// Regional composition version; recipe must also be included in source/cache keys.
pub const REGIONAL_FBM_SOURCE_VERSION: u32 = 2;
/// Regional material painting version. Elevation/source v2 remains unchanged.
pub const REGIONAL_APPEARANCE_VERSION: u32 = 3;
/// Authored Austrian meadow and connected mountain backdrop.
pub const ALPINE_FBM_SOURCE_VERSION: u32 = 4;
pub const ALPINE_APPEARANCE_VERSION: u32 = 2;

/// Explicit source identity: the legacy recipe retains existing worlds exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FbmRecipe {
    #[default]
    Legacy,
    /// Regional mountains with a gentle continuous domain warp.
    Regional,
    /// Same regional bands without warp, for matched source comparisons.
    RegionalUnwarped,
    /// Rolling meadow at origin with a connected range several kilometers north.
    Alpine,
    /// Continuous climate, continental relief and globally addressed local drainage.
    SeededWorld,
    /// Accumulated watershed drainage, varied relief and biome cover.
    Watershed,
    /// Watershed drainage with branching ridges and climate-conditioned landforms.
    Landscapes,
    /// Seeded ridges with native rock shoulders, crevices and scree.
    Landforms,
    /// Layered bedrock and bounded runoff erosion within the primary watersheds.
    Eroded,
    /// Fully volumetric native density, including the first surface.
    Highlands,
}
impl FbmRecipe {
    pub fn has_static_water(self) -> bool {
        matches!(
            self,
            Self::SeededWorld | Self::Watershed | Self::Landscapes | Self::Landforms | Self::Eroded | Self::Highlands
        )
    }

    pub fn has_landscape_relief(self) -> bool {
        matches!(self, Self::Landscapes | Self::Landforms | Self::Eroded)
    }

    pub fn has_watershed_drainage(self) -> bool {
        matches!(
            self,
            Self::Watershed | Self::Landscapes | Self::Landforms | Self::Eroded
        )
    }

    pub(crate) fn has_jointed_relief(self) -> bool {
        matches!(self, Self::Landforms | Self::Eroded)
    }
}

/// Physical source settings, not display/LOD settings. Changing them changes the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FbmParams {
    pub recipe: FbmRecipe,
    /// Base horizontal wavelength in meters, in [16, 10_000_000].
    pub horizontal_scale: f64,
    /// Vertical relief scale in meters, in [0, 100_000].
    pub amplitude: f64,
    /// Octaves in [1, 16]: legacy ridge bands or regional fine-detail bands.
    /// Frequency doubles each octave; regional macro/ridge bands each have three.
    pub octaves: u32,
    /// Relative octave amplitude in [0, 1]. Regional gain is 0.8 * roughness,
    /// so default fine-band slope energy decays instead of accumulating.
    pub roughness: f64,
}
impl Default for FbmParams {
    fn default() -> Self {
        Self {
            recipe: FbmRecipe::Legacy,
            horizontal_scale: 1800.0,
            amplitude: 1000.0,
            octaves: 8,
            roughness: 0.5,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbmError(pub &'static str);
impl std::fmt::Display for FbmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for FbmError {}
impl FbmParams {
    pub fn validate(&self) -> Result<(), FbmError> {
        if !self.horizontal_scale.is_finite()
            || !(16.0..=10_000_000.0).contains(&self.horizontal_scale)
        {
            return Err(FbmError(
                "horizontal_scale must be finite and in [16, 10000000] meters",
            ));
        }
        if !self.amplitude.is_finite() || !(0.0..=100_000.0).contains(&self.amplitude) {
            return Err(FbmError(
                "amplitude must be finite and in [0, 100000] meters",
            ));
        }
        if !(1..=16).contains(&self.octaves) {
            return Err(FbmError("octaves must be in [1, 16]"));
        }
        if !self.roughness.is_finite() || !(0.0..=1.0).contains(&self.roughness) {
            return Err(FbmError("roughness must be finite and in [0, 1]"));
        }
        Ok(())
    }
}

/// Immutable terrain columns, including seeded-world static water.
/// No caves, structures, vegetation, or edit overrides.
/// CPU f64 defines the source; GPU consumers upload samples rather than re-run noise.
#[derive(Clone, Debug)]
pub struct FbmTerrain {
    seed: u64,
    params: FbmParams,
    runway: Option<DirtRunway>,
    lattice_identity: u64,
    native_detail: bool,
    karst: bool,
    physical_waterfalls: bool,
}
impl FbmTerrain {
    pub fn new(seed: u64, params: FbmParams) -> Result<Self, FbmError> {
        params.validate()?;
        Ok(Self {
            seed,
            params,
            runway: None,
            lattice_identity: 0,
            native_detail: false,
            karst: false,
            physical_waterfalls: false,
        })
    }
    pub fn with_dirt_runway(mut self, runway: DirtRunway) -> Self {
        self.runway = Some(runway);
        if self.native_lattice_enabled() {
            self.lattice_identity = next_lattice_identity();
        }
        self
    }

    pub(crate) fn highlands_material(&self, c: Cell) -> Material {
        if let Some(r) = self.runway.filter(|r| r.contains_column(c.x, c.z)) {
            return r.grade(c);
        }
        crate::highlands::material(self.seed, c)
    }

    pub fn is_highlands(&self) -> bool {
        self.params.recipe == FbmRecipe::Highlands
    }
    pub fn with_native_lattice(mut self) -> Self {
        assert!(self.params.recipe == FbmRecipe::Eroded || self.is_highlands());
        assert_eq!(voxel_size(), crate::VOXEL_SIZE);
        self.lattice_identity = next_lattice_identity();
        self.native_detail = false;
        self
    }

    pub fn with_native_detail(self) -> Self {
        Self {
            native_detail: true,
            ..self.with_native_lattice()
        }
    }

    pub fn with_karst(mut self) -> Self {
        assert!(self.native_detail && self.params.recipe == FbmRecipe::Eroded);
        self.karst = true;
        self.lattice_identity = next_lattice_identity();
        self
    }

    pub fn karst_enabled(&self) -> bool {
        self.karst && self.native_detail && self.runway.is_none()
    }

    pub fn native_detail_enabled(&self) -> bool {
        self.native_detail
    }

    pub fn with_physical_waterfalls(mut self) -> Self {
        if self.native_detail && !self.is_highlands() && !self.physical_waterfalls {
            self.physical_waterfalls = true;
            self.lattice_identity = next_lattice_identity();
        }
        self
    }

    pub fn physical_waterfalls(&self) -> bool {
        self.native_detail && self.physical_waterfalls
    }

    /// The surveyed head is part of the bedrock formation input. Moving
    /// water changes occupancy without selecting a different formation.
    pub(crate) fn hydraulic_column_cells(&self, x: i64, z: i64) -> TerrainColumn {
        Self {
            physical_waterfalls: false,
            ..self.clone()
        }
        .column_cells(x, z)
    }

    pub fn native_lattice_enabled(&self) -> bool {
        self.lattice_identity != 0
    }

    /// Sample a control vertex of the native-column generator. A runway's
    /// flat grade extends to the first enclosing lattice vertices.
    pub fn lattice_control(&self, point: [i64; 2]) -> TerrainColumn {
        self.lattice_control_ecology(point).0
    }

    /// Column, woodland suitability and arid/cold weights at one control sample.
    pub fn lattice_control_ecology(&self, [x, z]: [i64; 2]) -> (TerrainColumn, i64, [i64; 2]) {
        if self.is_highlands() { return (self.column_cells(x, z), 0, [0; 2]); }
        if let Some(runway) = self.runway.filter(|_| self.native_lattice_enabled()) {
            let center = runway.center_m();
            let extents = runway.half_extents_m();
            let point = [x, z].map(|c| c as f64 * voxel_size());
            let pitch = native_lattice::PITCH_CELLS as f64 * voxel_size();
            if (0..2).all(|i| {
                point[i] >= ((center[i] - extents[i]) / pitch).floor() * pitch
                    && point[i] <= ((center[i] + extents[i]) / pitch).ceil() * pitch
            }) {
                return (TerrainColumn {
                    ground_top: runway.top_cells(),
                    visible_top: runway.top_cells(),
                    ground_surface: Material::Soil,
                    ground_subsurface: Material::Soil,
                    cover_depth: 0,
                }, 0, [0; 2]);
            }
        }
        let (column, cover, fields) = self.raw_column_and_cover(x, z, self.native_detail);
        let climate = if self.native_detail && column.visible_top == column.ground_top {
            fields.map_or([0; 2], Self::lattice_pigment_climate)
        } else {
            [0; 2]
        };
        (column, (cover.clamp(0., 1.) * 255.).round() as i64, climate)
    }

    /// Display-only pigmentation follows the same climate and temperature
    /// lapse as the canonical cover rules.
    fn lattice_pigment_climate(fields: SeededFields) -> [i64; 2] {
        let warm_dry = ((0.46 - fields.moisture) / 0.23).clamp(0., 1.)
            * ((fields.temperature - 0.39) / 0.23).clamp(0., 1.);
        let cold = ((0.418 - fields.temperature - 0.47 * fields.summer_warmth_offset) / 0.19).clamp(0., 1.);
        [warm_dry, cold].map(|v| (v * 127.).round() as i64)
    }

    pub fn lattice_relief_at(&self, origin: [i64; 2]) -> bool {
        let Some(runway) = self.runway else { return true };
        let min = origin.map(|c| c as f64 * voxel_size());
        let max = min.map(|m| m + native_lattice::PITCH_CELLS as f64 * voxel_size());
        !runway.intersects(min, max)
    }

    /// Downhill surface current in metres per second at a wet native column.
    /// Edited pools and flat lakes have no imposed upstream flow. Speed uses
    /// the local hydraulic depth and slope with a bounded rough-channel law.
    pub fn surface_flow(&self, cell: [i64; 2], stage_m: f64) -> SurfaceFlow {
        if self.is_highlands() || !self.native_lattice_enabled() {
            return SurfaceFlow::default();
        }
        let column = self.column_cells(cell[0], cell[1]);
        let edge = crate::voxel_size();
        if column.visible_top <= column.ground_top
            || (column.visible_top as f64 * edge - stage_m).abs() > edge
        {
            return SurfaceFlow::default();
        }
        let downhill_grade = native_lattice::channel_gradient(self, self.lattice_identity, cell);
        let grade = downhill_grade[0].hypot(downhill_grade[1]);
        if grade <= 1e-9 {
            return SurfaceFlow::default();
        }
        let depth = (column.visible_top - column.ground_top) as f64 * edge;
        let speed = (2.1 * (9.80665 * depth * grade).sqrt()).min(5.);
        SurfaceFlow { downhill_grade, velocity_mps: downhill_grade.map(|v| v * speed / grade) }
    }

    pub fn shares_native_lattice_source(&self, other: &Self) -> bool {
        self.lattice_identity != 0 && self.lattice_identity == other.lattice_identity
    }

    pub(crate) fn lattice_identity(&self) -> u64 { self.lattice_identity }

    pub(crate) fn native_flora_ecology(&self, x: i64, z: i64) -> (TerrainColumn, i64, [i64; 2], i64) {
        native_lattice::sample(self, self.lattice_identity, [x, z])
    }

    pub(crate) fn natural_rock_at(&self, x: i64, z: i64) -> Option<crate::rock_formation::NaturalRock> {
        if self.is_highlands() || !self.native_detail || self.params.amplitude < 100. {
            return None;
        }
        crate::rock_formation::NaturalRock::at(self, self.lattice_identity, x, z)
    }

    pub(crate) fn natural_root_is_carved(&self, x: i64, z: i64, ground_top: i64) -> bool {
        if self.gallery(x,z).is_some_and(|r| r.contains(&(ground_top-1))) {return true;}
        self.natural_rock_at(x, z).and_then(|rock| rock.run(x, z))
            .is_some_and(|(span, material)| material == Material::Air && span.contains(&(ground_top-1)))
    }

    pub fn natural_rocks_in_columns(
        &self, lo: [i64; 2], hi: [i64; 2],
    ) -> Vec<crate::rock_formation::NaturalRock> {
        if self.is_highlands() || !self.native_detail || self.params.amplitude < 100. || (0..2).any(|i| lo[i] >= hi[i]) {
            return Vec::new();
        }
        crate::rock_formation::NaturalRock::in_columns(self, self.lattice_identity, lo, hi)
    }

    pub fn dirt_runway(&self) -> Option<DirtRunway> {
        self.runway
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }
    pub fn params(&self) -> FbmParams {
        self.params
    }
    /// Version of the selected canonical composition. Include params (including
    /// recipe), seed, this version and `appearance_version` in any persistent
    /// source/cache identity. Elevation and material recipes evolve separately.
    pub fn source_version(&self) -> u32 {
        if self.karst_enabled() {
            return if self.physical_waterfalls() { 0x1_001d } else { 0x1_001c };
        }
        if self.native_lattice_enabled() && !self.is_highlands() {
            if self.physical_waterfalls() {
                return 0x1_001b;
            }
            return if self.native_detail { 0x1_001a } else { 0x1_0019 };
        }
        match self.params.recipe {
            FbmRecipe::SeededWorld => SEEDED_WORLD_SOURCE_VERSION,
            FbmRecipe::Watershed | FbmRecipe::Landscapes | FbmRecipe::Landforms => 1,
            FbmRecipe::Eroded => 21,
            FbmRecipe::Highlands => crate::highlands::source_version(),
            FbmRecipe::Legacy => FBM_SOURCE_VERSION,
            FbmRecipe::Alpine => ALPINE_FBM_SOURCE_VERSION,
            FbmRecipe::Regional | FbmRecipe::RegionalUnwarped => REGIONAL_FBM_SOURCE_VERSION,
        }
    }
    pub fn appearance_version(&self) -> u32 {
        match self.params.recipe {
            FbmRecipe::SeededWorld => SEEDED_WORLD_APPEARANCE_VERSION,
            FbmRecipe::Watershed => 2,
            FbmRecipe::Landscapes | FbmRecipe::Landforms => 1,
            FbmRecipe::Eroded => 12,
            FbmRecipe::Highlands => 1,
            FbmRecipe::Legacy => 0,
            FbmRecipe::Alpine => ALPINE_APPEARANCE_VERSION,
            FbmRecipe::Regional | FbmRecipe::RegionalUnwarped => REGIONAL_APPEARANCE_VERSION,
        }
    }
    /// Canonical column top plane (meters), excluding edits. Coordinates select
    /// half-open native columns, including at negative boundaries. The smooth
    /// generator is evaluated at that column's center and rounded down to the native voxel grid.
    /// Nonfinite/unaddressable coordinates panic like `Cell::from_meters`.
    /// For reliable meter addressing remain within 2^53 native cells.
    pub fn height_m(&self, x: f64, z: f64) -> f64 {
        let c = Cell::from_meters([x, 0.0, z]);
        self.height_cells(c.x, c.z) as f64 * voxel_size()
    }
    pub fn height_cells(&self, x: i64, z: i64) -> i64 {
        if self.params.recipe.has_static_water() || self.runway.is_some() {
            return self.column_cells(x, z).visible_top;
        }
        self.base_dry_height_cells(x, z)
    }

    fn base_dry_height_cells(&self, x: i64, z: i64) -> i64 {
        let x = (x as f64 + 0.5) * voxel_size() / self.params.horizontal_scale;
        let z = (z as f64 + 0.5) * voxel_size() / self.params.horizontal_scale;
        (self.elevation(x, z) / voxel_size()).floor() as i64
    }
    fn elevation(&self, x: f64, z: f64) -> f64 {
        match self.params.recipe {
            FbmRecipe::SeededWorld
            | FbmRecipe::Watershed
            | FbmRecipe::Landscapes
            | FbmRecipe::Landforms
            | FbmRecipe::Eroded => {
                seeded_world::fields(
                    self.seed,
                    self.params,
                    x * self.params.horizontal_scale,
                    z * self.params.horizontal_scale,
                )
                .ground_height_m
            }
            FbmRecipe::Highlands => self.ground_height_m(x * self.params.horizontal_scale, z * self.params.horizontal_scale),
            FbmRecipe::Legacy => self.legacy_elevation(x, z),
            FbmRecipe::Alpine => crate::alpine::elevation(x, z, self.params, true, |x, z, salt| {
                noise(x, z, self.seed ^ salt)
            }),
            FbmRecipe::Regional | FbmRecipe::RegionalUnwarped => self.regional_elevation(x, z),
        }
    }
    fn legacy_elevation(&self, x: f64, z: f64) -> f64 {
        // Continuous low-frequency domain warp bends ridgelines without a biome map.
        let wx = x + 0.32 * noise(x * 0.55 + 17.3, z * 0.55 - 8.7, self.seed ^ 0x1234);
        let wz = z + 0.32 * noise(x * 0.55 - 31.9, z * 0.55 + 4.2, self.seed ^ 0x5678);
        let broad = noise(wx * 0.42 + 3.1, wz * 0.42 - 7.8, self.seed ^ 0x9abc);
        let (mut sum, mut norm, mut weight, mut freq) = (0.0, 0.0, 1.0, 1.0);
        for octave in 0..self.params.octaves {
            let n = noise(
                wx * freq + 12.7,
                wz * freq - 29.1,
                self.seed.wrapping_add(octave as u64 * 0x9e3779b9),
            );
            let ridge = 1.0 - (n * 1.7).abs().min(1.0);
            sum += weight * (0.75 * ridge * ridge + 0.25 * n);
            norm += weight;
            weight *= self.params.roughness;
            freq *= 2.0;
        }
        self.params.amplitude * (0.85 * sum / norm + 0.4 * broad - 0.12)
    }
    /// B1 experiment only. Keep the warp, broad band and full-source denominator;
    /// dropping octaves must never renormalize the retained terrain into a new world.
    pub(crate) fn visual_legacy_height(&self, cell: [i64; 2], retained: u32) -> f64 {
        if retained == self.params.octaves || self.runway.is_some() {
            return self.height_cells(cell[0], cell[1]) as f64 * voxel_size();
        }
        let x = (cell[0] as f64 + 0.5) * voxel_size() / self.params.horizontal_scale;
        let z = (cell[1] as f64 + 0.5) * voxel_size() / self.params.horizontal_scale;
        let wx = x + 0.32 * noise(x * 0.55 + 17.3, z * 0.55 - 8.7, self.seed ^ 0x1234);
        let wz = z + 0.32 * noise(x * 0.55 - 31.9, z * 0.55 + 4.2, self.seed ^ 0x5678);
        let broad = noise(wx * 0.42 + 3.1, wz * 0.42 - 7.8, self.seed ^ 0x9abc);
        let (mut sum, mut norm, mut weight, mut freq) = (0.0, 0.0, 1.0, 1.0);
        for octave in 0..self.params.octaves {
            if octave < retained {
                let n = noise(
                    wx * freq + 12.7,
                    wz * freq - 29.1,
                    self.seed.wrapping_add(octave as u64 * 0x9e3779b9),
                );
                let ridge = 1.0 - (n * 1.7).abs().min(1.0);
                sum += weight * (0.75 * ridge * ridge + 0.25 * n);
            }
            norm += weight;
            weight *= self.params.roughness;
            freq *= 2.0;
        }
        let h = self.params.amplitude * (0.85 * sum / norm + 0.4 * broad - 0.12);
        (h / voxel_size()).floor() * voxel_size()
    }
    fn regional_elevation(&self, x: f64, z: f64) -> f64 {
        // x/z are canonical meters / horizontal_scale. Constants below correspond
        // to physical wavelengths at the default 1800m scale, never display LOD.
        let sample = |x: f64, z: f64, salt: u64| noise(x, z, self.seed ^ salt);
        let (wx, wz) = if self.params.recipe == FbmRecipe::Regional {
            (
                x + (100.0 / 1800.0) * sample(x * 0.4 + 17.3, z * 0.4 - 8.7, 0x1234),
                z + (100.0 / 1800.0) * sample(x * 0.4 - 31.9, z * 0.4 + 4.2, 0x5678),
            )
        } else {
            (x, z)
        };
        let gain = 0.8 * self.params.roughness;
        let bands = |wavelength: f64, count: u32, salt: u64, ridged: bool| {
            let (mut sum, mut norm, mut weight) = (0.0, 0.0, 1.0);
            let mut frequency = 1800.0 / wavelength;
            for octave in 0..count {
                let n = sample(
                    wx * frequency + 12.7,
                    wz * frequency - 29.1,
                    salt.wrapping_add(octave as u64 * 0x9e3779b9),
                );
                // Smooth absolute value avoids the legacy ridge's derivative cusp.
                let value = if ridged {
                    let ridge = 1.0 - (n * n + 0.04).sqrt();
                    ridge * ridge
                } else {
                    n
                };
                sum += weight * value;
                norm += weight;
                weight *= gain;
                frequency *= 2.0;
            }
            sum / norm
        };
        // A separate 3–6km province field controls where ridges exist. Squared
        // smoothstep gives quiet valley interiors and smooth mountain margins.
        let province = (sample(wx * 0.3 + 3.1, wz * 0.3 - 7.8, 0xa53c)
            + 0.35 * sample(wx * 0.6 - 19.4, wz * 0.6 + 2.6, 0x71b9))
            / 1.35;
        let t = ((province + 0.25) / 0.6).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let mountain = smooth * smooth;
        let macro_relief = 90.0 * bands(2500.0, 3, 0x9abc, false);
        let ridges = 320.0 * mountain * bands(1400.0, 3, 0x24da, true);
        let foothills = 12.0 * (0.3 + 0.7 * mountain) * bands(300.0, 1, 0x83e1, false);
        let detail = 1.5 * (0.2 + 0.8 * mountain) * bands(40.0, self.params.octaves, 0xf13d, false);
        // At defaults: 19 noise evaluations (17 unwarped), no per-voxel slope
        // queries. Raising octaves adds exactly one detail evaluation per band.
        self.params.amplitude / 1000.0 * (macro_relief + ridges + foothills + detail)
    }
    /// Slope of the actual regional macro, ridge and foothill composition.
    /// Fine 40m-and-smaller relief is intentionally excluded from cover: a grass
    /// hummock must not become a rock outcrop just because it contains small bumps.
    /// Analytic derivatives avoid four additional full height queries per column.
    fn regional_cover_landform(&self, x: f64, z: f64) -> Field {
        let sample = |x: Field, z: Field, salt| {
            let [v, dx, dz] = noise_gradient(x.v, z.v, self.seed ^ salt);
            Field {
                v,
                dx: dx * x.dx + dz * z.dx,
                dz: dx * x.dz + dz * z.dz,
            }
        };
        let x = Field {
            v: x / self.params.horizontal_scale,
            dx: 1.0,
            dz: 0.0,
        };
        let z = Field {
            v: z / self.params.horizontal_scale,
            dx: 0.0,
            dz: 1.0,
        };
        let (wx, wz) = if self.params.recipe == FbmRecipe::Regional {
            (
                x.add(
                    sample(x.scale(0.4).offset(17.3), z.scale(0.4).offset(-8.7), 0x1234)
                        .scale(100.0 / 1800.0),
                ),
                z.add(
                    sample(x.scale(0.4).offset(-31.9), z.scale(0.4).offset(4.2), 0x5678)
                        .scale(100.0 / 1800.0),
                ),
            )
        } else {
            (x, z)
        };
        let bands = |wavelength: f64, count: u32, salt: u64, ridged: bool| {
            let (mut sum, mut norm, mut weight) = (Field::constant(0.0), 0.0, 1.0);
            let mut frequency = 1800.0 / wavelength;
            for octave in 0..count {
                let n = sample(
                    wx.scale(frequency).offset(12.7),
                    wz.scale(frequency).offset(-29.1),
                    salt.wrapping_add(octave as u64 * 0x9e3779b9),
                );
                let value = if ridged {
                    let root = (n.v * n.v + 0.04).sqrt();
                    let ridge = Field {
                        v: 1.0 - root,
                        dx: -n.v * n.dx / root,
                        dz: -n.v * n.dz / root,
                    };
                    ridge.mul(ridge)
                } else {
                    n
                };
                sum = sum.add(value.scale(weight));
                norm += weight;
                weight *= 0.8 * self.params.roughness;
                frequency *= 2.0;
            }
            sum.scale(1.0 / norm)
        };
        let province = sample(
            wx.scale(0.3).offset(3.1),
            wz.scale(0.3).offset(-7.8),
            0xa53c,
        )
        .add(
            sample(
                wx.scale(0.6).offset(-19.4),
                wz.scale(0.6).offset(2.6),
                0x71b9,
            )
            .scale(0.35),
        )
        .scale(1.0 / 1.35);
        let t = province.offset(0.25).scale(1.0 / 0.6).unit_clamp();
        let smooth = t.mul(t).mul(t.scale(-2.0).offset(3.0));
        let mountain = smooth.mul(smooth);
        let macro_relief = bands(2500.0, 3, 0x9abc, false).scale(90.0);
        let ridges = mountain.mul(bands(1400.0, 3, 0x24da, true)).scale(320.0);
        let foothills = mountain
            .scale(0.7)
            .offset(0.3)
            .mul(bands(300.0, 1, 0x83e1, false))
            .scale(12.0);
        let relief = macro_relief.add(ridges).add(foothills);
        relief.scale(self.params.amplitude / 1000.0)
    }
    fn regional_cover_slope(&self, x: f64, z: f64) -> f64 {
        let field = self.regional_cover_landform(x, z);
        field.dx.hypot(field.dz) / self.params.horizontal_scale
    }
    /// Same discrete material as the native top voxel. `height` is the canonical
    /// top plane from `height_m`. Cover follows physical landform slope, elevation
    /// and continuous moisture, never a display normal or an independent patch map.
    /// Every face of a voxel retains that voxel's one canonical material.
    pub fn surface_material(&self, x: f64, z: f64, height: f64) -> Material {
        if self.runway.is_some_and(|r| r.weight([x, z]) == 1.) {
            return Material::Soil;
        }
        if self.params.recipe.has_static_water() {
            let c = Cell::from_meters([x, 0.0, z]);
            return self.column_cells(c.x, c.z).top_material();
        }
        if self.params.recipe == FbmRecipe::Alpine {
            let [x, _, z] = Cell::from_meters([x, 0.0, z]).center_m();
            let sx = x * 1800.0 / self.params.horizontal_scale;
            let sz = z * 1800.0 / self.params.horizontal_scale;
            if alpine_path_soil(sx, sz, self.seed) {
                return Material::Soil;
            }
            let f = crate::alpine::elevation(
                Field {
                    v: x / self.params.horizontal_scale,
                    dx: 1.0 / self.params.horizontal_scale,
                    dz: 0.0,
                },
                Field {
                    v: z / self.params.horizontal_scale,
                    dx: 0.0,
                    dz: 1.0 / self.params.horizontal_scale,
                },
                self.params,
                false,
                |x: Field, z: Field, salt| {
                    let [v, dx, dz] = noise_gradient(x.v, z.v, self.seed ^ salt);
                    Field {
                        v,
                        dx: dx * x.dx + dz * z.dx,
                        dz: dx * x.dz + dz * z.dz,
                    }
                },
            );
            let relative = if self.params.amplitude > 0.0 {
                height / self.params.amplitude
            } else {
                0.0
            };
            // Coherent turf retention breaks the constant slope/elevation
            // contour only inside its transition belt. Two meter-scale bands
            // produce connected rock/turf tongues rather than random cells.
            let cover = 0.75 * noise(sx / 120.0 + 3.7, sz / 120.0 - 8.1, self.seed ^ 0xac01)
                + 0.25 * noise(sx / 28.0 - 17.2, sz / 28.0 + 4.8, self.seed ^ 0xac02);
            return alpine_cover_material(f.dx.hypot(f.dz), relative, cover);
        }
        if self.params.recipe != FbmRecipe::Legacy {
            let [x, _, z] = Cell::from_meters([x, 0.0, z]).center_m();
            let slope = self.regional_cover_slope(x, z);
            // Broad rainfall/soil-retention variation moves a cover boundary only
            // where the landform already permits exposed rock or thin dry soil.
            let moisture = noise(x / 900.0 + 13.7, z / 900.0 - 5.9, self.seed ^ 0x8ac1);
            let relative_height = if self.params.amplitude > 0.0 {
                height / self.params.amplitude
            } else {
                0.0
            };
            return regional_cover_material(slope, relative_height, moisture);
        }
        if self.params.amplitude > 0.0 && height > self.params.amplitude * 0.48 {
            Material::Stone
        } else {
            Material::Grass
        }
    }
    pub(crate) fn seeded_reaches(&self, min: [f64; 2], max: [f64; 2]) -> Vec<seeded_world::Reach> {
        seeded_world::reaches_intersecting(self.seed, self.params, min, max)
    }
    /// Find steep river reaches close to a local fluid simulation. This uses
    /// the same surveyed reaches as the generated beds and reservoirs.
    pub fn waterfall_reaches(&self, min: [f64; 2], max: [f64; 2]) -> Vec<WaterfallReach> {
        if !self.params.recipe.has_watershed_drainage() {
            return Vec::new();
        }
        self.seeded_reaches(min, max)
            .into_iter()
            .filter_map(|r| {
                let drop = r.a.stage - r.b.stage;
                let run = (r.b.x - r.a.x).hypot(r.b.z - r.a.z);
                let left = [r.a.x.min(r.b.x), r.a.z.min(r.b.z)];
                let right = [r.a.x.max(r.b.x), r.a.z.max(r.b.z)];
                let width = r.width.max(r.width_b);
                let nearby = (0..2).all(|i| right[i] + width >= min[i] && left[i] - width <= max[i]);
                (r.wet && !r.lake && r.spillway && nearby && run > voxel_size()
                    && drop > 16. * voxel_size() && drop / run > 0.38)
                    .then_some(WaterfallReach {
                        upstream: [r.a.x, r.a.stage, r.a.z],
                        downstream: [r.b.x, r.b.stage, r.b.z],
                        half_width: r.width.min(r.width_b),
                        // The procedural runoff is dimensionless. Use the
                        // same square-root scaling as channel width to set
                        // the perennial boundary discharge in this world.
                        discharge_m3s: 4.5 * r.runoff.sqrt()
                            * (self.params.horizontal_scale / 1800.).powi(2),
                    })
            })
            .collect()
    }

    /// Conservative river/lake core-support spacing hint, in meters. This is
    /// a display sampling rule, not a height certificate or water-area estimate.
    /// Segment endpoint AABBs expanded by maximum width contain every possible
    /// wet core; tiny floating-point padding keeps boundary queries inclusive.
    pub fn seeded_water_feature_spacing(&self, min: [f64; 2], max: [f64; 2]) -> Option<f64> {
        if self.is_highlands() || !self.params.recipe.has_static_water() {
            return None;
        }
        let scale = self.params.horizontal_scale / 1800.;
        let spacing = 2400. * scale;
        if (0..2).any(|a| max[a] - min[a] > spacing * 4.) {
            return Some(0.5 * seeded_world::minimum_radius(self.params) * scale);
        }
        self.seeded_reaches(min, max)
            .into_iter()
            .filter_map(|r| {
                if !r.wet || r.a.stage.max(r.b.stage) < 0. {
                    return None;
                }
                let pad = 1e-8 * (1. + min[0].abs() + min[1].abs() + max[0].abs() + max[1].abs());
                let radius = r.width.max(r.width_b) + pad;
                if r.a.x.min(r.b.x) - radius > max[0]
                    || r.a.x.max(r.b.x) + radius < min[0]
                    || r.a.z.min(r.b.z) - radius > max[1]
                    || r.a.z.max(r.b.z) + radius < min[1]
                {
                    None
                } else {
                    Some(0.5 * r.width.min(r.width_b))
                }
            })
            .reduce(f64::min)
    }

    /// Horizontal visibility debt for unsampled water cores, capped by their
    /// diameter rather than the display grid width. Vertical relief retains its
    /// independent certified bound. This is not a water-area coverage proof.
    pub fn seeded_water_feature_debt(&self, min: [f64; 2], max: [f64; 2], step_m: f64) -> f64 {
        if self.is_highlands() || !self.params.recipe.has_static_water() {
            return 0.;
        }
        let scale = self.params.horizontal_scale / 1800.;
        // Large boxes use source-wide maximum lake diameter, without enumerating
        // an unbounded collection of drainage descriptors.
        if (0..2).any(|a| max[a] - min[a] > 9600. * scale) {
            return if step_m > 0.5 * seeded_world::minimum_radius(self.params) * scale {
                (step_m * std::f64::consts::SQRT_2)
                    .min(2. * seeded_world::maximum_lake_radius(self.params) * scale)
            } else {
                0.
            };
        }
        let pad = 1e-8 * (1. + min[0].abs() + min[1].abs() + max[0].abs() + max[1].abs());
        self.seeded_reaches(min, max)
            .into_iter()
            .filter(|r| r.a.stage.max(r.b.stage) >= 0.)
            .filter(|r| step_m > 0.5 * r.width.min(r.width_b))
            .filter(|r| {
                let radius = r.width.max(r.width_b) + pad;
                r.a.x.min(r.b.x) - radius <= max[0]
                    && r.a.x.max(r.b.x) + radius >= min[0]
                    && r.a.z.min(r.b.z) - radius <= max[1]
                    && r.a.z.max(r.b.z) + radius >= min[1]
            })
            .map(|r| {
                (step_m * std::f64::consts::SQRT_2).min(2. * r.width.max(r.width_b) + 2. * pad)
            })
            .fold(0., f64::max)
    }

    /// Analytical seeded-world range estimate over an axis-aligned meter box.
    /// Includes ground, water, banks and channels, but uses ordinary f64 interval
    /// endpoints. Certified callers must use outward-rounded interval arithmetic.
    /// Quantized tops also need a native voxel of downward rounding allowance.
    pub fn seeded_height_bounds(&self, min: [f64; 2], max: [f64; 2]) -> [f64; 2] {
        if self.is_highlands() { return crate::highlands::height_range(); }
        let mut range = seeded_world::height_bounds(self.seed, self.params, min, max);
        if let Some(runway) = self.runway.filter(|r| r.intersects(min, max)) {
            let h = runway.height_m();
            range = [range[0].min(h), range[1].max(h)];
        }
        range
    }
    /// Sample physical climate and landforms for diagnostics (seeded-world recipe).
    pub fn sample_fields(&self, x: f64, z: f64) -> SeededFields {
        if self.is_highlands() {
            let ground = self.ground_height_m(x, z);
            return seeded_world::highlands_fields(self.seed, self.params, x, z, ground);
        }
        let mut fields = if self.params.recipe == FbmRecipe::Eroded {
            seeded_world::eroded_column(self.seed, self.params, x, z, false).2
        } else {
            seeded_world::fields(self.seed, self.params, x, z)
        };
        if self.native_lattice_enabled() {
            let cell = Cell::from_meters([x, 0., z]);
            let column = self.column_cells(cell.x, cell.z);
            Self::apply_lattice_fields(&mut fields, column);
            return fields;
        }
        if let Some(runway) = self.runway {
            let weight = runway.weight([x, z]);
            let change = (runway.height_m() - fields.ground_height_m) * weight;
            fields.temperature -= 0.00019 * change;
            fields.ground_height_m += change;
            fields.water_height_m = fields
                .water_height_m
                .filter(|&h| weight < 1. && h > fields.ground_height_m);
        }
        fields
    }
    /// Coarse elevation and climate normals without the local drainage graph.
    pub fn sample_climate_surface(&self, x: f64, z: f64) -> [f64; 3] {
        if self.is_highlands() {
            let f = self.sample_fields(x, z);
            return [f.ground_height_m, f.temperature + 0.00019 * f.ground_height_m.max(0.), f.moisture];
        }
        seeded_world::climate_surface(self.seed, self.params, x, z)
    }
    /// Bounded drainage descriptors for the experimental GPU evaluator.
    pub fn eroded_gpu_descriptors(&self, min: [f64; 2], max: [f64; 2]) -> Option<Vec<f64>> {
        let span = (8. * seeded_world::eroded_relief::gpu_tile_dimensions(self.params).0)
            .min(16_000.);
        let valid = min
            .into_iter()
            .zip(max)
            .all(|(lo, hi)| lo.abs() <= 1e8 && hi.abs() <= 1e8 && lo <= hi && hi - lo <= span);
        (valid && self.params.recipe == FbmRecipe::Eroded && self.runway.is_none()).then(|| {
            seeded_world::eroded_gpu_data::bounds_descriptors(self.seed, self.params, min, max)
        })
    }
    pub fn ground_height_m(&self, x: f64, z: f64) -> f64 {
        let c = Cell::from_meters([x, 0.0, z]);
        self.column_cells(c.x, c.z).ground_top as f64 * voxel_size()
    }
    pub fn column_cells(&self, x: i64, z: i64) -> TerrainColumn {
        self.column_and_cover(x, z, false).0
    }

    /// The canonical column and a display-only expected grove density.
    pub fn column_with_tree_cover(&self, x: i64, z: i64) -> (TerrainColumn, f64) {
        let (column, cover) =
            self.column_and_cover(x, z, self.params.recipe.has_landscape_relief());
        // The overstory recipe applies litter when estimating dense groves.
        // Sampling display cover must not change the authoritative substrate.
        if !self.native_lattice_enabled()
            && self.params.recipe == FbmRecipe::Eroded
            && cover > 0.
            && column.ground_surface == Material::Soil
        {
            (self.column_cells(x, z), cover)
        } else {
            (column, cover)
        }
    }

    pub(crate) fn eroded_plant_site(
        &self,
        x: i64,
        z: i64,
        overstory: bool,
    ) -> Option<(TerrainColumn, f64, SeededFields)> {
        let [xm, _, zm] = Cell { x, y: 0, z }.center_m();
        if self
            .runway
            .is_some_and(|runway| runway.weight([xm, zm]) > 0.)
        {
            return None;
        }
        let (mut column, cover, mut fields) = seeded_world::eroded_column(
            self.seed,
            self.params,
            xm,
            zm,
            overstory,
        );
        if self.native_lattice_enabled() {
            column = self.column_cells(x, z);
            Self::apply_lattice_fields(&mut fields, column);
        }
        Some((column, cover, fields))
    }

    fn column_and_cover(&self, x: i64, z: i64, sample_cover: bool) -> (TerrainColumn, f64) {
        if self.is_highlands() {
            if let Some(r) = self.runway.filter(|r| r.contains_column(x, z)) {
                let top = r.top_cells();
                return (TerrainColumn {
                    ground_top: top,
                    visible_top: top,
                    ground_surface: r.grade(Cell { x, y: top - 1, z }),
                    ground_subsurface: Material::Soil,
                    cover_depth: 4,
                }, 0.);
            }
            return (crate::highlands::column(self.seed, x, z), 0.);
        }
        if self.native_lattice_enabled() {
            let column = native_lattice::column(self, self.lattice_identity, [x, z]);
            let cover = if sample_cover
                && column.visible_top == column.ground_top
                && matches!(column.ground_surface, Material::Grass | Material::Soil)
            {
                self.raw_column_and_cover(x, z, true).1
            } else {
                0.
            };
            (column, cover)
        } else {
            let (mut column, cover, _) = self.raw_column_and_cover(x, z, sample_cover);
            if self.params.recipe == FbmRecipe::Eroded {
                native_lattice::streambed_surface(
                    &mut column, [x, z], native_lattice::relief_seed(self.seed),
                );
            }
            (column, cover)
        }
    }

    fn apply_lattice_fields(fields: &mut SeededFields, column: TerrainColumn) {
        let ground = column.ground_top as f64 * voxel_size();
        fields.temperature -= 0.00019 * (ground.max(0.) - fields.ground_height_m.max(0.));
        fields.ground_height_m = ground;
        fields.water_height_m = (column.visible_top > column.ground_top)
            .then(|| column.visible_top as f64 * voxel_size());
        if column.ground_surface == Material::Ice {
            fields.biome = SeededBiome::Glacier;
        } else if fields.biome == SeededBiome::Glacier {
            fields.biome = SeededBiome::RockyAlpine;
        }
    }

    fn raw_column_and_cover(&self, x: i64, z: i64, sample_cover: bool) -> (TerrainColumn, f64, Option<SeededFields>) {
        let xm = (x as f64 + 0.5) * voxel_size();
        let zm = (z as f64 + 0.5) * voxel_size();
        let weight = self.runway.map_or(0., |r| r.weight([xm, zm]));
        if weight == 1. {
            let top = self.runway.unwrap().top_cells();
            return (
                TerrainColumn {
                    ground_top: top,
                    visible_top: top,
                    ground_surface: Material::Soil,
                    ground_subsurface: Material::Soil,
                    cover_depth: 0,
                },
                0.,
                None,
            );
        }
        let mut cover = 0.;
        let mut fields = None;
        let mut column = if self.params.recipe == FbmRecipe::Eroded {
            let (column, density, site) = seeded_world::eroded_column(
                self.seed,
                self.params,
                xm,
                zm,
                sample_cover && weight == 0.,
            );
            cover = density;
            fields = Some(site);
            column
        } else if sample_cover {
            let f = seeded_world::fields(self.seed, self.params, xm, zm);
            let column = seeded_world::column_from_fields(self.seed, self.params, xm, zm, f);
            if weight == 0. && column.ground_surface == Material::Grass {
                cover = seeded_world::landscape_tree_likelihood(self.seed, f, xm, zm);
            }
            column
        } else if self.params.recipe.has_static_water() {
            seeded_world::column(self.seed, self.params, xm, zm)
        } else {
            let top = self.base_dry_height_cells(x, z);
            let ground_surface = self.surface_material(xm, zm, top as f64 * voxel_size());
            TerrainColumn {
                ground_top: top,
                visible_top: top,
                ground_surface,
                ground_subsurface: if self.params.recipe == FbmRecipe::Alpine
                    && ground_surface == Material::Stone
                {
                    Material::Stone
                } else {
                    Material::Soil
                },
                cover_depth: 0,
            }
        };
        if weight > 0. {
            let wet = column.visible_top > column.ground_top;
            let base = column.ground_top as f64;
            let top = self.runway.unwrap().top_cells() as f64;
            column.ground_top = ((top - base).mul_add(weight, base)).floor() as i64;
            if column.cover_depth > 0 {
                column.cover_depth = (f64::from(column.cover_depth) * (1. - weight)).floor() as u16;
                if column.cover_depth == 0 { column.ground_surface = column.ground_subsurface; }
            }
            column.visible_top = if wet {
                column.visible_top.max(column.ground_top)
            } else {
                column.ground_top
            };
        }
        (column, cover, fields)
    }
    pub fn surface_color(&self, x: f64, z: f64, height: f64) -> [f32; 3] {
        self.surface_material(x, z, height).color()
    }
}

fn next_lattice_identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Center of the authored walking path, in default-scale scene meters.
/// Cover is evaluated at native column centers; this is independent of display LOD.
pub fn alpine_path_center_m(z: f64) -> f64 {
    16.0 + 60.0 * (z / 310.0).sin() + 0.055 * z
}

/// Continuous wear fields are classified only at canonical column centers.
/// The core stays connected; sub-meter turf tongues interrupt its shoulders.
/// There is no cell hash/dither, so changing display LOD cannot repaint voxels.
fn alpine_path_soil(x: f64, z: f64, seed: u64) -> bool {
    if !(-550.0..1500.0).contains(&z) {
        return false;
    }
    let offset = x - alpine_path_center_m(z);
    // Bound the footprint before evaluating its finer fields. Broad variation
    // changes the walking width over several paces, rather than every voxel.
    if offset.abs() > 1.3 {
        return false;
    }
    let core = 0.55 + 0.16 * noise(z / 9.0 + 4.7, 1.3, seed ^ 0xac11);
    let margin = 0.10 * noise(z / 1.7 - 2.1, offset.signum() * 3.4, seed ^ 0xac12);
    let distance = offset.abs() - core - margin;
    if distance <= 0.0 {
        return true;
    }
    let shoulder = 0.48;
    if distance >= shoulder {
        return false;
    }
    let turf = noise(x / 0.65 + 5.3, z / 0.85 - 7.1, seed ^ 0xac13);
    turf > 2.0 * distance / shoulder - 1.0
}

impl crate::alpine::Value for Field {
    fn point(v: f64) -> Self {
        Self::constant(v)
    }
    fn add(self, b: Self) -> Self {
        self.add(b)
    }
    fn scale(self, k: f64) -> Self {
        self.scale(k)
    }
    fn mul(self, b: Self) -> Self {
        self.mul(b)
    }
    fn clamp01(self) -> Self {
        self.unit_clamp()
    }
    fn outside(self, lo: f64, hi: f64) -> bool {
        self.v < lo || self.v > hi
    }
    fn is_zero(self) -> bool {
        self.v == 0. && self.dx == 0. && self.dz == 0.
    }
}

// A bounded spatial cover signal changes only the rock transition zone;
// neither gentle lowland nor clearly exposed cliffs depend on that signal.
fn alpine_cover_material(slope: f64, relative_height: f64, cover: f64) -> Material {
    if slope > 0.68 + 0.20 * cover || relative_height > 0.93 + 0.14 * cover {
        Material::Stone
    } else {
        Material::Grass
    }
}

// Regional cover is an authored highland-meadow model, not erosion simulation.
// Rolling ground keeps continuous turf, including high meadows. Only genuinely
// steep faces lose cover; moisture alone never paints lowland patches.
fn regional_cover_material(slope: f64, relative_height: f64, moisture: f64) -> Material {
    let highland = ((relative_height - 0.09) / 0.17).clamp(0.0, 1.0);
    // About 35–39 degrees: elevation changes the threshold only mildly and
    // can never expose a gentle summit solely because of its altitude.
    let rock_limit = 0.78 + 0.035 * moisture - 0.045 * highland;
    if slope > rock_limit {
        Material::Stone
    } else if slope > rock_limit - 0.045 && moisture < -0.15 {
        Material::Soil
    } else {
        Material::Grass
    }
}

/// Value and derivatives for composition of the material-support landform.
#[derive(Clone, Copy)]
struct Field {
    v: f64,
    dx: f64,
    dz: f64,
}
impl Field {
    fn constant(v: f64) -> Self {
        Self {
            v,
            dx: 0.0,
            dz: 0.0,
        }
    }
    fn offset(self, v: f64) -> Self {
        Self {
            v: self.v + v,
            ..self
        }
    }
    fn scale(self, v: f64) -> Self {
        Self {
            v: self.v * v,
            dx: self.dx * v,
            dz: self.dz * v,
        }
    }
    fn add(self, b: Self) -> Self {
        Self {
            v: self.v + b.v,
            dx: self.dx + b.dx,
            dz: self.dz + b.dz,
        }
    }
    fn mul(self, b: Self) -> Self {
        Self {
            v: self.v * b.v,
            dx: self.dx * b.v + self.v * b.dx,
            dz: self.dz * b.v + self.v * b.dz,
        }
    }
    fn unit_clamp(self) -> Self {
        if self.v <= 0.0 {
            Self::constant(0.0)
        } else if self.v >= 1.0 {
            Self::constant(1.0)
        } else {
            self
        }
    }
}

/// Value and derivatives of the canonical clamped gradient noise.
pub(crate) fn noise_gradient(x: f64, z: f64, seed: u64) -> [f64; 3] {
    #[cfg(target_arch = "x86_64")]
    if terrain_noise_simd_enabled() {
        // Safety: the feature check covers the four-lane integer hash and floating-point operations.
        return unsafe { noise_gradient_simd(x, z, seed) };
    }
    noise_gradient_scalar(x, z, seed)
}

fn noise_gradient_scalar(x: f64, z: f64, seed: u64) -> [f64; 3] {
    let (ix, iz) = (x.floor() as i64, z.floor() as i64);
    let u = Field {
        v: x - x.floor(),
        dx: 1.0,
        dz: 0.0,
    };
    let v = Field {
        v: z - z.floor(),
        dx: 0.0,
        dz: 1.0,
    };
    let grad = |dx: i64, dz: i64| {
        let a = u.offset(-(dx as f64));
        let b = v.offset(-(dz as f64));
        match hash(ix.wrapping_add(dx), iz.wrapping_add(dz), seed) & 7 {
            0 => a,
            1 => a.scale(-1.0),
            2 => b,
            3 => b.scale(-1.0),
            4 => a.add(b).scale(std::f64::consts::FRAC_1_SQRT_2),
            5 => a.add(b.scale(-1.0)).scale(std::f64::consts::FRAC_1_SQRT_2),
            6 => b.add(a.scale(-1.0)).scale(std::f64::consts::FRAC_1_SQRT_2),
            _ => a.add(b).scale(-std::f64::consts::FRAC_1_SQRT_2),
        }
    };
    interpolate_gradient(u, v, [grad(0, 0), grad(1, 0), grad(0, 1), grad(1, 1)])
}

fn interpolate_gradient(u: Field, v: Field, corners: [Field; 4]) -> [f64; 3] {
    let fade = |t: Field| {
        let f = t.v * t.v * t.v * (t.v * (t.v * 6.0 - 15.0) + 10.0);
        let d = 30.0 * t.v * t.v * (t.v - 1.0) * (t.v - 1.0);
        Field {
            v: f,
            dx: d * t.dx,
            dz: d * t.dz,
        }
    };
    let lerp = |a: Field, b: Field, t: Field| a.add(b.add(a.scale(-1.0)).mul(t));
    let n = lerp(
        lerp(corners[0], corners[1], fade(u)),
        lerp(corners[2], corners[3], fade(u)),
        fade(v),
    )
    .scale(1.6);
    if n.v <= -1.0 || n.v >= 1.0 {
        [n.v.clamp(-1.0, 1.0), 0.0, 0.0]
    } else {
        [n.v, n.dx, n.dz]
    }
}

pub(crate) fn hash(x: i64, z: i64, seed: u64) -> u64 {
    let mut h = (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (z as u64).wrapping_mul(0xbf58476d1ce4e5b9)
        ^ seed;
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}
pub(crate) fn noise(x: f64, z: f64, seed: u64) -> f64 {
    #[cfg(target_arch = "x86_64")]
    if terrain_noise_simd_enabled() {
        // Safety: the running CPU supports the requested features.
        return unsafe { noise_simd(x, z, seed) };
    }
    noise_scalar(x, z, seed)
}

#[cfg(target_arch = "x86_64")]
fn terrain_noise_simd_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("avx512dq")
            && std::arch::is_x86_feature_detected!("avx512vl")
            && std::env::var_os("FRONTIER_SIMD_TERRAIN_NOISE").is_none_or(|v| v != "0")
    })
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512dq,avx512vl")]
unsafe fn noise_corner_indices(xf: f64, zf: f64, seed: u64) -> std::arch::x86_64::__m256i {
    use std::arch::x86_64::*;

    // Signed coordinates deliberately wrap exactly as they do in the scalar
    // hash, including those in the octave nearest the equator.
    let ix = ((xf as i64) as u64).wrapping_mul(0x9e3779b97f4a7c15);
    let iz = ((zf as i64) as u64).wrapping_mul(0xbf58476d1ce4e5b9);
    let xp = ix.wrapping_add(0x9e3779b97f4a7c15);
    let zp = iz.wrapping_add(0xbf58476d1ce4e5b9);
    let initial = _mm256_setr_epi64x(
        (ix ^ iz ^ seed) as i64,
        (xp ^ iz ^ seed) as i64,
        (ix ^ zp ^ seed) as i64,
        (xp ^ zp ^ seed) as i64,
    );
    let a = _mm256_mullo_epi64(
        _mm256_xor_si256(initial, _mm256_srli_epi64::<30>(initial)),
        _mm256_set1_epi64x(0xbf58476d1ce4e5b9u64 as i64),
    );
    let b = _mm256_mullo_epi64(
        _mm256_xor_si256(a, _mm256_srli_epi64::<27>(a)),
        _mm256_set1_epi64x(0x94d049bb133111ebu64 as i64),
    );
    _mm256_and_si256(
        _mm256_xor_si256(b, _mm256_srli_epi64::<31>(b)),
        _mm256_set1_epi64x(7),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512dq,avx512vl")]
unsafe fn noise_corner_dots(
    g: std::arch::x86_64::__m256i,
    xs: std::arch::x86_64::__m256d,
    zs: std::arch::x86_64::__m256d,
) -> std::arch::x86_64::__m256d {
    use std::arch::x86_64::*;

    let low_sign = _mm256_castsi256_pd(_mm256_slli_epi64::<63>(g));
    let high_sign = _mm256_castsi256_pd(_mm256_slli_epi64::<63>(_mm256_srli_epi64::<1>(g)));
    let diagonal = _mm256_mul_pd(
        _mm256_add_pd(_mm256_xor_pd(xs, high_sign), _mm256_xor_pd(zs, low_sign)),
        _mm256_set1_pd(std::f64::consts::FRAC_1_SQRT_2),
    );
    let swap_axis = _mm256_castsi256_pd(_mm256_cmpgt_epi64(
        _mm256_and_si256(g, _mm256_set1_epi64x(2)),
        _mm256_setzero_si256(),
    ));
    let cardinal = _mm256_xor_pd(_mm256_blendv_pd(xs, zs, swap_axis), low_sign);
    let is_diagonal = _mm256_castsi256_pd(_mm256_cmpgt_epi64(g, _mm256_set1_epi64x(3)));
    _mm256_blendv_pd(cardinal, diagonal, is_diagonal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512dq,avx512vl")]
unsafe fn noise_simd(x: f64, z: f64, seed: u64) -> f64 {
    use std::arch::x86_64::*;

    let xf = x.floor();
    let zf = z.floor();
    let u = x - xf;
    let v = z - zf;
    let g = noise_corner_indices(xf, zf, seed);
    let xs = _mm256_setr_pd(u, u - 1., u, u - 1.);
    let zs = _mm256_setr_pd(v, v, v - 1., v - 1.);
    let values: [f64; 4] = std::mem::transmute(noise_corner_dots(g, xs, zs));
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let fu = fade(u);
    (1.6 * lerp(
        lerp(values[0], values[1], fu),
        lerp(values[2], values[3], fu),
        fade(v),
    ))
    .clamp(-1.0, 1.0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512dq,avx512vl")]
unsafe fn noise_gradient_simd(x: f64, z: f64, seed: u64) -> [f64; 3] {
    use std::arch::x86_64::*;

    let xf = x.floor();
    let zf = z.floor();
    let u = x - xf;
    let v = z - zf;
    let g = noise_corner_indices(xf, zf, seed);
    let xs = _mm256_setr_pd(u, u - 1., u, u - 1.);
    let zs = _mm256_setr_pd(v, v, v - 1., v - 1.);
    // Each corner is a linear function. Evaluating its same gradient along
    // the two unit axes gives its exact derivatives without hashing it again.
    let values: [f64; 4] = std::mem::transmute(noise_corner_dots(g, xs, zs));
    let dx: [f64; 4] = std::mem::transmute(noise_corner_dots(g, _mm256_set1_pd(1.), _mm256_setzero_pd()));
    let dz: [f64; 4] = std::mem::transmute(noise_corner_dots(g, _mm256_setzero_pd(), _mm256_set1_pd(1.)));
    let corners = std::array::from_fn(|i| Field { v: values[i], dx: dx[i], dz: dz[i] });
    interpolate_gradient(
        Field { v: u, dx: 1., dz: 0. },
        Field { v, dx: 0., dz: 1. },
        corners,
    )
}

fn noise_scalar(x: f64, z: f64, seed: u64) -> f64 {
    let ix = x.floor() as i64;
    let iz = z.floor() as i64;
    let u = x - x.floor();
    let v = z - z.floor();
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let grad = |dx: i64, dz: i64| {
        let a = u - dx as f64;
        let b = v - dz as f64;
        match hash(ix.wrapping_add(dx), iz.wrapping_add(dz), seed) & 7 {
            0 => a,
            1 => -a,
            2 => b,
            3 => -b,
            4 => (a + b) * std::f64::consts::FRAC_1_SQRT_2,
            5 => (a - b) * std::f64::consts::FRAC_1_SQRT_2,
            6 => (-a + b) * std::f64::consts::FRAC_1_SQRT_2,
            _ => (-a - b) * std::f64::consts::FRAC_1_SQRT_2,
        }
    };
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    (1.6 * lerp(
        lerp(grad(0, 0), grad(1, 0), fade(u)),
        lerp(grad(0, 1), grad(1, 1), fade(u)),
        fade(v),
    ))
    .clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{raycast, World};

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn simd_gradient_noise_matches_scalar() {
        if !(std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("avx512dq")
            && std::arch::is_x86_feature_detected!("avx512vl"))
        {
            return;
        }
        for seed in [7, 19, 83, u64::MAX] {
            for x in [-16788., -17., -1., 0., 1., 17., 8196.] {
                for z in [-8233., -32., -1., 0., 1., 32., 16372.] {
                    for fraction in [-1e-9, 0., 1e-9, 0.249, 0.499, 0.899] {
                        let (x, z) = (x + fraction, z - fraction);
                        let exact = noise_scalar(x, z, seed);
                        // Safety: the running CPU supports the requested features.
                        assert_eq!(exact, unsafe { noise_simd(x, z, seed) });
                        let gradient = noise_gradient_scalar(x, z, seed);
                        assert_eq!(
                            gradient.map(f64::to_bits),
                            unsafe { noise_gradient_simd(x, z, seed) }.map(f64::to_bits),
                        );
                    }
                }
            }
        }
    }


    #[test]
    fn legacy_frozen_default_samples() {
        // Exact f64 composition bits protect existing source versions, including
        // negative coordinates; regional recipes must never replace this path.
        for (seed, expected) in [
            (
                7,
                [
                    4641019009156913366,
                    4636257216527400564,
                    13864745307180359289,
                ],
            ),
            (
                77,
                [
                    4638551457045119077,
                    4645312551394537888,
                    4627992865413181849,
                ],
            ),
            (
                0xdead_beef,
                [
                    4639859225356663404,
                    13861718415259605412,
                    13848455563250511380,
                ],
            ),
        ] {
            let a = FbmTerrain::new(seed, FbmParams::default()).unwrap();
            assert_eq!(a.params().recipe, FbmRecipe::Legacy);
            assert_eq!(a.source_version(), 1);
            assert_eq!(
                [(-1.3125, 2.75), (0.0, 0.0), (53.375, -74.625)]
                    .map(|(x, z)| a.elevation(x, z).to_bits()),
                expected
            );
        }
    }

    #[test]
    fn alpine_path_has_connected_variable_wear_and_coherent_shoulders() {
        for seed in [0, 7, 91, 997] {
            let mut min_width = f64::INFINITY;
            let mut max_width = 0.0_f64;
            let mut shoulder_soil = 0;
            let mut shoulder_turf = 0;
            let mut shoulder_changes = 0;
            let mut previous = [false; 2];
            for step in 0..1600 {
                let z = -400.0 + step as f64 * voxel_size();
                let center = alpine_path_center_m(z);
                for offset in [-0.25, 0.0, 0.25] {
                    assert!(alpine_path_soil(center + offset, z, seed));
                }
                let mut width = 0.0;
                for ix in -24..=24 {
                    let offset = ix as f64 * voxel_size();
                    width += f64::from(alpine_path_soil(center + offset, z, seed)) * voxel_size();
                    if offset.abs() >= 1.3 {
                        assert!(!alpine_path_soil(center + offset, z, seed));
                    }
                }
                min_width = min_width.min(width);
                max_width = max_width.max(width);
                for (side, offset) in [-0.8, 0.8].into_iter().enumerate() {
                    let soil = alpine_path_soil(center + offset, z, seed);
                    shoulder_soil += usize::from(soil);
                    shoulder_turf += usize::from(!soil);
                    if step > 0 {
                        shoulder_changes += usize::from(soil != previous[side]);
                    }
                    previous[side] = soil;
                }
            }
            assert!(
                max_width - min_width >= 0.3,
                "seed={seed} widths={min_width}..{max_width}"
            );
            assert!(max_width < 2.6);
            assert!(shoulder_soil > 100 && shoulder_turf > 100);
            // A cellwise coin toss changes about half the time. These coherent
            // tongues instead persist for multiple native voxels along the path.
            assert!(
                shoulder_changes < 320,
                "seed={seed} changes={shoulder_changes}"
            );
            for z in [-551.0, 1500.0, 1501.0] {
                assert!(!alpine_path_soil(alpine_path_center_m(z), z, seed));
            }
        }
    }

    #[test]
    fn alpine_path_paint_is_native_and_scaled_with_the_scene() {
        for scale in [900.0, 1800.0, 3600.0] {
            let terrain = FbmTerrain::new(
                7,
                FbmParams {
                    recipe: FbmRecipe::Alpine,
                    horizontal_scale: scale,
                    ..Default::default()
                },
            )
            .unwrap();
            let world = World::fbm(7, terrain.params()).unwrap();
            for z in [-400.0, -250.0, -0.03125, 100.0] {
                for offset in [-1.4, -0.8, 0.0, 0.8, 1.4] {
                    let x = (alpine_path_center_m(z) + offset) * scale / 1800.0;
                    let z = z * scale / 1800.0;
                    let h = terrain.height_m(x, z);
                    let c = Cell::from_meters([x, h - voxel_size(), z]);
                    let [cx, _, cz] = c.center_m();
                    let material = terrain.surface_material(x, z, h);
                    assert_eq!(material, world.material(c));
                    assert_eq!(material, world.column(c.x, c.z).material(c.y));
                    for (dx, dz) in [(-0.03, -0.03), (0.03, 0.03)] {
                        assert_eq!(material, terrain.surface_material(cx + dx, cz + dz, h));
                    }
                    assert_eq!(
                        material == Material::Soil,
                        alpine_path_soil(cx * 1800.0 / scale, cz * 1800.0 / scale, 7)
                    );
                }
            }
        }
    }

    #[test]
    fn regional_columns_and_shared_anchors_are_canonical() {
        for recipe in [FbmRecipe::Regional, FbmRecipe::RegionalUnwarped] {
            let params = FbmParams {
                recipe,
                ..Default::default()
            };
            let world = World::fbm(0x19a3, params).unwrap();
            let a = world.fbm_terrain().unwrap();
            assert_eq!(a.source_version(), 2);
            let coordinates = [-100_000.0, -1800.0625, -0.0625, -0.000001, 0.0, 1800.0];
            let samples: Vec<_> = coordinates
                .iter()
                .map(|&x| a.height_m(x, -x - 0.03125))
                .collect();
            for (&x, &h) in coordinates.iter().zip(&samples).rev() {
                let z = -x - 0.03125;
                assert_eq!(a.height_m(x, z), h);
                assert_eq!(world.height_m(x, z), h);
                let c = Cell::from_meters([x, h - voxel_size(), z]);
                let [cx, _, cz] = c.center_m();
                assert_eq!(a.height_m(cx - 0.02, cz + 0.02), h);
                assert_eq!(world.column(c.x, c.z).height_m(), h);
                assert_eq!(world.material(Cell { y: c.y + 1, ..c }), Material::Air);
                assert_eq!(world.material(c), a.surface_material(cx, cz, h));
            }
            let fine: Vec<_> = (-128..=128)
                .map(|i| a.height_m(i as f64 * 2.0, -48.0))
                .collect();
            for i in (-8..=8).rev() {
                assert_eq!(
                    fine[(i * 16 + 128) as usize],
                    a.height_m(i as f64 * 32.0, -48.0)
                );
            }
        }
    }

    #[test]
    fn gradient_noise_matches_finite_differences() {
        for seed in [7, 113, 0xdead_beef] {
            for (x, z) in [
                (-3.21, 8.76),
                (-0.0001, 0.0001),
                (0.0, 0.0),
                (1.0, -2.0),
                (19.345, 7.891),
            ] {
                let [value, dx, dz] = noise_gradient(x, z, seed);
                let e = 1e-6;
                assert!((value - noise(x, z, seed)).abs() < 1e-14);
                assert!(
                    (dx - (noise(x + e, z, seed) - noise(x - e, z, seed)) / (2.0 * e)).abs() < 1e-7
                );
                assert!(
                    (dz - (noise(x, z + e, seed) - noise(x, z - e, seed)) / (2.0 * e)).abs() < 1e-7
                );
            }
        }
    }

    #[test]
    fn regional_landform_gradient_matches_physical_slopes() {
        for recipe in [FbmRecipe::Regional, FbmRecipe::RegionalUnwarped] {
            for scale in [900.0, 1800.0, 3600.0] {
                let terrain = FbmTerrain::new(
                    113,
                    FbmParams {
                        recipe,
                        horizontal_scale: scale,
                        ..Default::default()
                    },
                )
                .unwrap();
                for (x, z) in [(-3123.4, 8765.4), (-0.01, 0.03), (19345.0, 7891.0)] {
                    let f = terrain.regional_cover_landform(x, z);
                    let e = 0.001;
                    let dx = (terrain.regional_cover_landform(x + e, z).v
                        - terrain.regional_cover_landform(x - e, z).v)
                        / (2.0 * e);
                    let dz = (terrain.regional_cover_landform(x, z + e).v
                        - terrain.regional_cover_landform(x, z - e).v)
                        / (2.0 * e);
                    assert!((f.dx / scale - dx).abs() < 1e-7);
                    assert!((f.dz / scale - dz).abs() < 1e-7);
                    assert!((terrain.regional_cover_slope(x, z) - dx.hypot(dz)).abs() < 1e-7);
                }
            }
        }
    }

    #[test]
    fn regional_cover_requires_landform_exposure() {
        for moisture in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            // Moisture never creates random bare patches on gentle low ground.
            assert_eq!(
                regional_cover_material(0.08, 0.03, moisture),
                Material::Grass
            );
            assert_eq!(
                regional_cover_material(0.9, 0.03, moisture),
                Material::Stone
            );
            assert_eq!(
                regional_cover_material(0.1, 0.30, moisture),
                Material::Grass
            );
        }
        // Rolling hills stay meadow at every altitude/moisture combination.
        for elevation in [0.0, 0.15, 0.30, 1.0] {
            for moisture in [-1.0, 0.0, 1.0] {
                assert_eq!(
                    regional_cover_material(0.6, elevation, moisture),
                    Material::Grass
                );
            }
        }
        assert_eq!(regional_cover_material(0.74, 0.03, -0.5), Material::Soil);
        assert_eq!(regional_cover_material(0.74, 0.03, 0.5), Material::Grass);
        // Zero-amplitude sources cannot contain steep or high cover regions.
        let terrain = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Regional,
                amplitude: 0.0,
                ..Default::default()
            },
        )
        .unwrap();
        for (x, z) in [(-2000.0, 3000.0), (0.0, 0.0), (9000.0, -8000.0)] {
            assert_eq!(terrain.regional_cover_slope(x, z), 0.0);
            assert_eq!(terrain.surface_material(x, z, 0.0), Material::Grass);
        }
    }

    #[test]
    fn regional_paint_is_seeded_coherent_and_native_column_constant() {
        for recipe in [FbmRecipe::Regional, FbmRecipe::RegionalUnwarped] {
            for seed in [7, 113, 997] {
                let params = FbmParams {
                    recipe,
                    ..Default::default()
                };
                let world = World::fbm(seed, params).unwrap();
                let terrain = world.fbm_terrain().unwrap();
                let repeated = FbmTerrain::new(seed, params).unwrap();
                assert_eq!(terrain.source_version(), 2);
                assert_eq!(terrain.appearance_version(), REGIONAL_APPEARANCE_VERSION);
                let mut counts = [0; 3];
                let mut adjacent_changes = 0;
                for ix in -24..24 {
                    for iz in -24..24 {
                        let (x, z) = (ix as f64 * 331.0, iz as f64 * 329.0);
                        let h = terrain.height_m(x, z);
                        let cell = Cell::from_meters([x, h - voxel_size(), z]);
                        let [cx, _, cz] = cell.center_m();
                        let material = terrain.surface_material(x, z, h);
                        counts[match material {
                            Material::Grass => 0,
                            Material::Soil => 1,
                            Material::Stone => 2,
                            other => panic!("unexpected terrain paint: {other:?}"),
                        }] += 1;
                        assert_eq!(material, repeated.surface_material(x, z, h));
                        assert_eq!(material, world.material(cell));
                        assert_eq!(material, world.column(cell.x, cell.z).material(cell.y));
                        assert_eq!(material.color(), terrain.surface_color(x, z, h));
                        // Includes both sides of zero and negative cell edges:
                        // every point in a native column selects one base color.
                        for (dx, dz) in [(-0.03, -0.03), (0.03, 0.03)] {
                            assert_eq!(material, terrain.surface_material(cx + dx, cz + dz, h));
                        }
                        let nx = cx + voxel_size();
                        adjacent_changes += usize::from(
                            material != terrain.surface_material(nx, cz, terrain.height_m(nx, cz)),
                        );
                    }
                }
                assert!(
                    counts[0] * 5 > counts.iter().sum::<usize>() * 4,
                    "seed={seed} {recipe:?}: {counts:?}"
                );
                // Paint is coherent in meters, not a random native-cell mosaic.
                assert!(adjacent_changes < 20, "adjacent changes={adjacent_changes}");
            }
        }
    }

    #[test]
    fn regional_reduces_local_slopes_on_held_out_seeds() {
        // Broad fixed physical survey, independent of any display page size.
        // These seeds differ from the canonical/material fixtures above.
        for seed in [113, 997, 0x6d28, 0xdead_beef] {
            let legacy = FbmTerrain::new(seed, FbmParams::default()).unwrap();
            for recipe in [FbmRecipe::Regional, FbmRecipe::RegionalUnwarped] {
                let regional = FbmTerrain::new(
                    seed,
                    FbmParams {
                        recipe,
                        ..Default::default()
                    },
                )
                .unwrap();
                let mut old_slopes = Vec::new();
                let mut new_slopes = Vec::new();
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                let mut quiet = 0;
                for ix in -24..24 {
                    for iz in -24..24 {
                        let (x, z) = (ix as f64 * 487.0 + 37.0, iz as f64 * 463.0 - 91.0);
                        let slope = |terrain: &FbmTerrain| {
                            let dx =
                                (terrain.height_m(x + 2.0, z) - terrain.height_m(x - 2.0, z)) / 4.0;
                            let dz =
                                (terrain.height_m(x, z + 2.0) - terrain.height_m(x, z - 2.0)) / 4.0;
                            dx.hypot(dz)
                        };
                        old_slopes.push(slope(&legacy));
                        let s = slope(&regional);
                        new_slopes.push(s);
                        quiet += usize::from(s < 0.15);
                        let h = regional.height_m(x, z);
                        lo = lo.min(h);
                        hi = hi.max(h);
                    }
                }
                old_slopes.sort_by(f64::total_cmp);
                new_slopes.sort_by(f64::total_cmp);
                let n = new_slopes.len();
                for percentile in [50, 95, 99] {
                    let i = n * percentile / 100;
                    assert!(
                        new_slopes[i] < old_slopes[i] * 0.5,
                        "seed={seed} recipe={recipe:?} p{percentile}: {} vs {}",
                        new_slopes[i],
                        old_slopes[i]
                    );
                }
                assert!(quiet > n / 2, "quiet fraction={quiet}/{n}");
                assert!(hi - lo > 150.0, "lost regional relief: {lo}..{hi}");
            }
        }
    }

    #[test]
    fn regional_parameters_change_source_without_hidden_clamps() {
        let p = FbmParams {
            recipe: FbmRecipe::Regional,
            ..Default::default()
        };
        let base = FbmTerrain::new(431, p).unwrap();
        for params in [
            FbmParams {
                horizontal_scale: 3600.0,
                ..p
            },
            FbmParams {
                amplitude: 500.0,
                ..p
            },
            FbmParams { octaves: 1, ..p },
            FbmParams {
                roughness: 0.8,
                ..p
            },
            FbmParams {
                recipe: FbmRecipe::RegionalUnwarped,
                ..p
            },
        ] {
            let other = FbmTerrain::new(431, params).unwrap();
            assert_eq!(other.params(), params);
            assert!((0..24).any(|i| base.height_m(i as f64 * 221.0, -1315.8)
                != other.height_m(i as f64 * 221.0, -1315.8)));
        }
        let flat = FbmTerrain::new(
            431,
            FbmParams {
                amplitude: 0.0,
                ..p
            },
        )
        .unwrap();
        assert_eq!(flat.height_m(-431.0, 128.0), 0.0);
    }

    #[test]
    fn rejects_invalid_parameters() {
        let p = FbmParams::default();
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            assert!(FbmTerrain::new(
                7,
                FbmParams {
                    horizontal_scale: value,
                    ..p
                }
            )
            .is_err());
            assert!(FbmTerrain::new(
                7,
                FbmParams {
                    amplitude: value,
                    ..p
                }
            )
            .is_err());
            assert!(FbmTerrain::new(
                7,
                FbmParams {
                    roughness: value,
                    ..p
                }
            )
            .is_err());
        }
        for q in [
            FbmParams {
                horizontal_scale: 0.0,
                ..p
            },
            FbmParams {
                horizontal_scale: 1e8,
                ..p
            },
            FbmParams {
                amplitude: 100001.0,
                ..p
            },
            FbmParams { octaves: 0, ..p },
            FbmParams { octaves: 17, ..p },
            FbmParams {
                roughness: 1.01,
                ..p
            },
        ] {
            assert!(FbmTerrain::new(7, q).is_err());
        }
        assert!(FbmTerrain::new(
            7,
            FbmParams {
                amplitude: 0.0,
                roughness: 0.0,
                octaves: 1,
                ..p
            }
        )
        .is_ok());
    }
    #[test]
    fn seeded_mountains_and_valleys_are_coherent() {
        let a = FbmTerrain::new(7, FbmParams::default()).unwrap();
        let b = FbmTerrain::new(7, FbmParams::default()).unwrap();
        let other = FbmTerrain::new(8, FbmParams::default()).unwrap();
        let (mut lo, mut hi, mut differences) = (f64::INFINITY, f64::NEG_INFINITY, 0);
        let mut low = 0;
        let mut high = 0;
        for x in -32..32 {
            for z in -32..32 {
                let (x, z) = (x as f64 * 300.0, z as f64 * 300.0);
                let h = a.height_m(x, z);
                assert_eq!(h, b.height_m(x, z));
                assert_eq!((h / voxel_size()).fract(), 0.0);
                differences += usize::from(h != other.height_m(x, z));
                lo = lo.min(h);
                hi = hi.max(h);
                low += usize::from(h < 100.0);
                high += usize::from(h > 400.0);
                // Adjacent native columns remain correlated, with no tile boundaries.
                assert!((h - a.height_m(x + voxel_size(), z)).abs() < 2.0);
            }
        }
        assert!(hi - lo > 500.0, "relief={lo}..{hi}");
        assert!(low > 40 && high > 40, "valleys={low} mountains={high}");
        assert!(differences > 4000);
    }
    #[test]
    fn negative_columns_native_material_rays_and_edits_agree() {
        let mut world = World::fbm(7, FbmParams::default()).unwrap();
        for x in [
            -1800.0625, -1800.0, -0.0625, -0.000001, 0.0, 1800.0, 100_000.0,
        ] {
            let z = -x - 0.03125;
            let terrain = world.fbm_terrain().unwrap();
            let h = terrain.height_m(x, z);
            assert_eq!(h, world.height_m(x, z));
            let c = Cell::from_meters([x, h - voxel_size(), z]);
            let [cx, _, cz] = c.center_m();
            assert_eq!(terrain.height_m(cx, cz), h);
            assert_eq!(terrain.height_m(cx - 0.02, cz + 0.02), h);
            assert_eq!(world.material(c), terrain.surface_material(x, z, h));
            assert_eq!(world.material(c).color(), terrain.surface_color(x, z, h));
            assert_eq!(world.material(Cell { y: c.y + 1, ..c }), Material::Air);
            assert_eq!(world.material(Cell { y: c.y - 20, ..c }), Material::Stone);
            let hit = raycast(&world, [cx, h + 1.0, cz], [0.0, -1.0, 0.0], 2.0).unwrap();
            assert_eq!(hit.cell, c);
            assert_eq!(hit.distance, 1.0);
            world.set(c, Material::Air);
            assert_eq!(world.material(c), Material::Air);
            assert_eq!(world.height_m(x, z), h); // unedited source page stays explicit
        }
    }
    #[test]
    fn display_spacing_cannot_reinterpret_world_scale() {
        let a = FbmTerrain::new(77, FbmParams::default()).unwrap();
        // Shared anchors in independent 2m and 32m CPU pages agree exactly.
        let fine: Vec<_> = (-128..=128)
            .map(|i| a.height_m(i as f64 * 2.0, -48.0))
            .collect();
        for i in -8..=8 {
            assert_eq!(
                fine[((i * 16) + 128) as usize],
                a.height_m(i as f64 * 32.0, -48.0)
            );
        }
        let flat = World::fbm(
            7,
            FbmParams {
                amplitude: 0.0,
                ..FbmParams::default()
            },
        )
        .unwrap();
        assert_eq!(flat.height_m(-3.0, 2.0), 0.0);
        assert_eq!(
            flat.material(Cell::from_meters(crate::CAVE_CENTER_M)),
            Material::Air
        );
        assert_eq!(
            flat.material(Cell::from_meters([4.0, 4.1, -1.5])),
            Material::Air
        );
        assert_eq!(
            flat.material(Cell::from_meters([-3.0, -1.0, 2.0])),
            Material::Stone
        );
    }

    #[test]
    fn cached_columns_keep_fixture_volume_and_edit_authority() {
        for mut world in [World::new(7), World::fbm(7, FbmParams::default()).unwrap()] {
            let edited = Cell {
                x: -48,
                y: 48,
                z: 32,
            };
            world.set(edited, Material::Wood);
            for (x, z) in [(-48, 32), (64, -24), (80, -48), (0, 0)] {
                let column = world.column(x, z);
                assert_eq!(
                    column.height_m(),
                    world.height_m(x as f64 * voxel_size(), z as f64 * voxel_size())
                );
                let top = column.height_cells();
                for y in (-32..160).chain(top - 2..=top + 2) {
                    assert_eq!(column.material(y), world.material(Cell { x, y, z }));
                }
            }
        }
    }
}

#[cfg(test)]
mod alpine_derivative_tests {
    use super::*;
    #[test]
    fn alpine_cover_transition_keeps_meadow_and_exposed_cliffs_coherent() {
        for cover in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            assert_eq!(alpine_cover_material(0.25, 0.1, cover), Material::Grass);
            assert_eq!(alpine_cover_material(0.9, 0.6, cover), Material::Stone);
            assert_eq!(alpine_cover_material(0.1, 1.1, cover), Material::Stone);
        }
        assert_eq!(alpine_cover_material(0.68, 0.6, -0.5), Material::Stone);
        assert_eq!(alpine_cover_material(0.68, 0.6, 0.5), Material::Grass);
        assert_eq!(alpine_cover_material(0.1, 0.93, -0.5), Material::Stone);
        assert_eq!(alpine_cover_material(0.1, 0.93, 0.5), Material::Grass);
    }
    #[test]
    fn alpine_analytic_macro_and_full_slopes_match_centered_derivative() {
        let p = FbmParams {
            recipe: FbmRecipe::Alpine,
            ..Default::default()
        };
        let seed = 7;
        for detail in [false, true] {
            let value = |x: f64, z: f64| {
                crate::alpine::elevation(
                    x / p.horizontal_scale,
                    z / p.horizontal_scale,
                    p,
                    detail,
                    |x, z, salt| noise(x, z, seed ^ salt),
                )
            };
            for (x, z) in [
                (0., 0.),
                (-800., 1600.),
                (1200., 2600.),
                (-250., 3300.),
                (1500., 4600.),
            ] {
                let f = crate::alpine::elevation(
                    Field {
                        v: x / p.horizontal_scale,
                        dx: 1.0 / p.horizontal_scale,
                        dz: 0.,
                    },
                    Field {
                        v: z / p.horizontal_scale,
                        dx: 0.,
                        dz: 1.0 / p.horizontal_scale,
                    },
                    p,
                    detail,
                    |x: Field, z: Field, salt| {
                        let [v, dx, dz] = noise_gradient(x.v, z.v, seed ^ salt);
                        Field {
                            v,
                            dx: dx * x.dx + dz * z.dx,
                            dz: dx * x.dz + dz * z.dz,
                        }
                    },
                );
                let e = 0.001;
                assert!((f.dx - (value(x + e, z) - value(x - e, z)) / (2. * e)).abs() < 1e-6);
                assert!((f.dz - (value(x, z + e) - value(x, z - e)) / (2. * e)).abs() < 1e-6);
            }
        }
    }
}

#[cfg(test)]
mod water_feature_spacing_tests {
    use super::*;
    #[test]
    fn water_debt_caps_coarse_spacing_and_clears_resolved_cores() {
        let t = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::SeededWorld,
                ..Default::default()
            },
        )
        .unwrap();
        let min = [-2400.; 2];
        let max = [2400.; 2];
        assert_eq!(t.seeded_water_feature_debt(min, max, 4.), 0.);
        let coarse = t.seeded_water_feature_debt(min, max, 1024.);
        assert!(coarse > 0. && coarse < 201.);
        assert_eq!(
            t.seeded_water_feature_debt([-100_000.; 2], [100_000.; 2], 4096.),
            200.
        );
        let legacy = FbmTerrain::new(19, FbmParams::default()).unwrap();
        assert_eq!(legacy.seeded_water_feature_debt(min, max, 4096.), 0.);
        // Every unresolved descriptor's possible core diameter contributes;
        // the cap must not use the smallest river when a lake is present.
        for r in t.seeded_reaches(min, max) {
            let center = [(r.a.x + r.b.x) * 0.5, (r.a.z + r.b.z) * 0.5];
            let debt =
                t.seeded_water_feature_debt(center.map(|v| v - 1.), center.map(|v| v + 1.), 1024.);
            assert!(debt + 1e-6 >= 2. * r.width.max(r.width_b));
        }
    }

    #[test]
    fn descriptor_core_spacing_is_bounded_and_does_not_need_fine_columns() {
        let t = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::SeededWorld,
                ..Default::default()
            },
        )
        .unwrap();
        let mut checked = 0;
        for r in t.seeded_reaches([-2400.; 2], [2400.; 2]) {
            if r.a.stage.max(r.b.stage) < 0. {
                continue;
            }
            let center = [(r.a.x + r.b.x) * 0.5, (r.a.z + r.b.z) * 0.5];
            let hint = t
                .seeded_water_feature_spacing(center.map(|v| v - 1.), center.map(|v| v + 1.))
                .unwrap();
            assert!(hint > 0. && hint <= 0.5 * r.width.min(r.width_b));
            checked += 1;
        }
        assert!(checked > 0);
        assert_eq!(
            t.seeded_water_feature_spacing([-100_000.; 2], [100_000.; 2]),
            Some(4.)
        );
        let legacy = FbmTerrain::new(19, FbmParams::default()).unwrap();
        assert_eq!(
            legacy.seeded_water_feature_spacing([-100_000.; 2], [100_000.; 2]),
            None
        );
    }
}
