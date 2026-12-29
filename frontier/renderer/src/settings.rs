//! Display and streaming controls; these never change authoritative voxels.
use crate::development_resources::ResourceBudgets;
pub use crate::development_resources::{MemorySnapshot, ResourceProfile};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LightTints {
    pub aerial: f32,
    pub shadow: f32,
    pub sunlight: f32,
}

impl LightTints {
    pub const AERIAL_MAX: f32 = 8.;
    pub const SURFACE_MAX: f32 = 3.;
}

impl Default for LightTints {
    fn default() -> Self {
        Self {
            aerial: 5.,
            shadow: 3.,
            sunlight: 2.1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedTorch {
    pub head: frontier_world::Cell,
    displaced: [frontier_world::Material; 5],
}

// Resolve visibility and every proposed cell against one scene before
// changing either the terrain or the list of light sources.
pub(crate) struct TorchEdit {
    slot: usize,
    next: Option<PlacedTorch>,
    edits: Vec<(frontier_world::Cell, frontier_world::Material)>,
}

impl TorchEdit {
    pub(crate) fn apply(
        self, slots: &mut [Option<PlacedTorch>], world: &mut frontier_world::World,
    ) -> Vec<frontier_world::Cell> {
        let changed = self.edits.iter().map(|&(cell, _)| cell).collect();
        world.set_batch(self.edits);
        slots[self.slot] = self.next;
        changed
    }
}

impl PlacedTorch {
    fn geometry(head: frontier_world::Cell) -> [frontier_world::Cell; 5] {
        [0,1,2,3,4].map(|depth| frontier_world::Cell { y: head.y - depth, ..head })
    }

    pub(crate) fn plan(
        slots: &[Option<Self>], world: &frontier_world::World,
        eye: [f64; 3], direction: [f64; 3],
        mut blocked: impl FnMut(f64, Option<frontier_world::Cell>) -> bool,
    ) -> Option<TorchEdit> {
        use frontier_world::{raycast, raycast_solid, Cell, Material};
        let target = raycast_solid(world, eye, direction, 4.);
        for hit in [raycast(world, eye, direction, 4.), target].into_iter().flatten() {
            if let Some(slot) = slots.iter().position(|slot| slot.is_some_and(|torch| {
                Self::geometry(torch.head).contains(&hit.cell)
            })) {
                if blocked(hit.distance, None) { return None; }
                let torch = slots[slot]?;
                let edits = Self::geometry(torch.head).into_iter().enumerate()
                    .filter_map(|(i, cell)| {
                        let placed = if i == 0 { Material::Flower } else { Material::Wood };
                        (world.material(cell) == placed).then_some((cell, torch.displaced[i]))
                    }).collect();
                return Some(TorchEdit { slot, next: None, edits });
            }
        }
        let hit = target.filter(|h| h.normal == [0,1,0])?;
        let slot = slots.iter().position(Option::is_none)?;
        let head = Cell { y: hit.cell.y + 5, ..hit.cell };
        let cells = Self::geometry(head);
        let displaced = cells.map(|cell| world.material(cell));
        if displaced.iter().any(|m| m.is_blocking() || *m == Material::Water)
            || cells.iter().any(|&c| blocked(hit.distance, Some(c)))
        {
            return None;
        }
        let edits = cells.into_iter().enumerate().map(|(i, cell)| {
            (cell, if i == 0 { Material::Flower } else { Material::Wood })
        }).collect();
        Some(TorchEdit { slot, next: Some(Self { head, displaced }), edits })
    }

    pub fn intact(self, world: &frontier_world::World) -> bool {
        let cells = Self::geometry(self.head);
        world.material(cells[0]) == frontier_world::Material::Flower
            && cells[1..].iter().all(|&c| world.material(c) == frontier_world::Material::Wood)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualSettings {
    pub beauty: bool,
    pub vegetation: bool,
    pub walking: bool,
    pub step_smoothing: bool,
    pub pixel_error: f64,
    pub view_distance: f32,
    pub render_scale: f32,
    pub msaa: u32,
    pub workers: usize,
    pub refinements: usize,
    pub cache_mib: usize,
    pub upload_mib: usize,
    pub resource_profile: ResourceProfile,
    /// Keeps the fixed Alpine baseline independent of the vegetation toggle.
    pub resource_alpine: bool,
    pub memory: MemorySnapshot,
    pub native_radius_m: f64,
    pub naadf_enabled: bool,
    pub naadf_follow: bool,
    pub naadf_gpu_distance: bool,
    pub visibility_benchmark: bool,
    pub naadf_auto_memory: bool,
    pub naadf_radius_voxels: u32,
    pub naadf_budget_mib: usize,
    pub vegetation_near_m: f64,
    pub(crate) vegetation_lod_curve: crate::lod_curve::LodCurve,
    pub(crate) terrain_lod_curve: crate::lod_curve::LodCurve,
    pub build_mib: usize,
    pub terrain_gpu_mib: usize,
    pub plant_cpu_mib: usize,
    pub plant_gpu_mib: usize,
    pub triangle_budget: usize,
    pub voxel_filter: bool,
    pub(crate) native_shading_filter: bool,
    pub terrain_detail: bool,
    pub native_lattice: bool,
    pub native_detail: bool,
    pub exact_vegetation: bool,
    pub module_flora: bool,
    pub terrain_near_spacing: Option<f32>,
    pub terrain_near_cells: u32,
    pub terrain_far_detail: bool,
    pub terrain_depth_occlusion: bool,
    pub terrain_mid_detail: bool,
    pub terrain_mid_spacing: f32,
    pub terrain_mid_cells: Option<u32>,
    pub terrain_mid_strips: bool,
    pub terrain_mid_error_px: f32,
    pub terrain_mid_tile_error_m: f32,
    pub terrain_mid_boundary_ascent: bool,
    pub terrain_gray: bool,
    pub capture_terrain_distance: bool,
    pub atmosphere: bool,
    /// Bounded directional shadow map; enabled only for the Alpine adaptive scene.
    pub terrain_shadows: bool,
    pub natural_terrain_light: bool,
    pub cloud_phase: [f32; 4],
    pub edge_aa: f32,
    pub fog_density: f32,
    pub(crate) light_tints: LightTints,
    pub(crate) torches: [Option<PlacedTorch>; 8],
    pub ground_bounce: f32,
    pub sunbeams: f32,
    pub streaming_haze: f32,
    pub fog_height_falloff: f32,
    /// Degrees above the horizon.
    pub sun_elevation: f32,
    /// Degrees clockwise about world up.
    pub sun_azimuth: f32,
    pub exposure: f32,
    pub cloud_coverage: f32,
    pub cloud_speed: f32,
    pub overcast: f32,
    pub day_night: bool,
    pub clock_start: f64,
    pub day_length: f64,
    pub time_speed: f32,
    pub celestial: Option<crate::celestial::Light>,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            beauty: false,
            vegetation: false,
            walking: false,
            step_smoothing: true,
            pixel_error: 3.,
            view_distance: 20_000.,
            render_scale: 1.,
            msaa: 4,
            workers: std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(2)
                .saturating_sub(2)
                .clamp(1, 16),
            refinements: 8,
            cache_mib: 512,
            upload_mib: 2,
            resource_profile: ResourceProfile::Constrained,
            resource_alpine: false,
            memory: MemorySnapshot::detect(),
            native_radius_m: 0.,
            naadf_enabled: false,
            naadf_follow: true,
            naadf_gpu_distance: false,
            visibility_benchmark: false,
            naadf_auto_memory: true,
            naadf_radius_voxels: 1024,
            naadf_budget_mib: 1024,
            vegetation_near_m: 0.,
            vegetation_lod_curve: Default::default(),
            terrain_lod_curve: Default::default(),
            build_mib: 512,
            terrain_gpu_mib: 512,
            plant_cpu_mib: 160,
            plant_gpu_mib: 256,
            triangle_budget: 1_000_000,
            voxel_filter: true,
            native_shading_filter: false,
            terrain_detail: false,
            native_lattice: false,
            native_detail: false,
            exact_vegetation: false,
            module_flora: false,
            terrain_near_spacing: None,
            terrain_near_cells: 512,
            terrain_far_detail: false,
            terrain_depth_occlusion: false,
            terrain_mid_detail: false,
            terrain_mid_spacing: 1.5,
            terrain_mid_cells: None,
            terrain_mid_strips: false,
            terrain_mid_error_px: 0.,
            terrain_mid_tile_error_m: 0.,
            terrain_mid_boundary_ascent: false,
            terrain_gray: false,
            capture_terrain_distance: false,
            atmosphere: false,
            terrain_shadows: false,
            natural_terrain_light: false,
            cloud_phase: [0.; 4],
            edge_aa: 0.,
            fog_density: 0.000035,
            light_tints: LightTints::default(),
            torches: [None; 8],
            ground_bounce: 0.65,
            sunbeams: 0.8,
            streaming_haze: 0.32,
            fog_height_falloff: 0.0012,
            sun_elevation: 35.,
            sun_azimuth: 135.,
            exposure: 1.,
            cloud_coverage: 0.48,
            cloud_speed: 0.0015,
            overcast: 0.15,
            day_night: false,
            clock_start: 13. * 3600.,
            day_length: frontier_runtime::weather::SOLAR_DAY_SECONDS,
            time_speed: 1.,
            celestial: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SettingsStats {
    pub can_board: bool,
    pub flight: Option<crate::aircraft::Instruments>,
    pub cockpit_pointer: Option<glam::Vec2>,
    pub cockpit_control: Option<crate::aircraft_model::CockpitControl>,
    pub flight_audio: bool,
    pub flight_camera_motion: bool,
    pub cockpit_eye_offset: Option<glam::Vec3>,
    pub available_mib: Option<usize>,
    pub naadf_status: String,
    pub naadf_gpu_mib: f64,
    pub background_paused: bool,
    pub plant_instances: usize,
    pub plant_pending: usize,
    pub plant_gpu_mib: f64,
    pub module_flora_gpu_mib: Option<f64>,
    pub frame_ms: f64,
    pub gpu_ms: Option<f64>,
    pub gpu_full_ms: Option<f64>,
    pub pending: usize,
    pub gpu_mib: f64,
    pub cache_mib: f64,
    /// Resident process memory, when the platform exposes it.
    pub process_mib: Option<f64>,
    pub quality_ready: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SettingsChanges {
    pub visual_changed: bool,
    pub loading_applied: bool,
    pub naadf_rebuild: bool,
    pub toggle_airflow: bool,
    pub toggle_flight_audio: bool,
    pub toggle_flight_camera_motion: bool,
    pub cockpit_eye_offset: Option<glam::Vec3>,
}

impl VisualSettings {
    /// Applied both on launch and when the player changes a quality preset.
    /// The volumetric backend owns the terrain, vegetation and sky.
    pub(crate) fn constrain_highlands(&mut self) {
        self.view_distance = self.view_distance.min(6000.);
        self.msaa = 1;
        self.native_lattice = true;
        self.native_detail = true;
        self.module_flora = false;
        self.vegetation = false;
        self.exact_vegetation = false;
        self.naadf_enabled = false;
        self.atmosphere = false;
        self.voxel_filter = false;
        self.native_shading_filter = false;
    }

    pub fn light_direction(&self) -> glam::Vec3 {
        self.celestial.map_or_else(
            || crate::atmosphere::sun_direction(self.sun_elevation, self.sun_azimuth),
            crate::celestial::Light::terrain_direction,
        )
    }

    pub fn terrain_light_direction(&self) -> glam::Vec3 {
        if self.beauty || self.celestial.is_some() {
            self.light_direction()
        } else {
            glam::Vec3::new(-0.5, 0.8, -0.3).normalize()
        }
    }

    /// Reuse the startup/explicit-refresh snapshot: resident engine memory must
    /// not make repeated profile application shrink its own budgets.
    pub fn apply_resource_profile(&mut self, profile: ResourceProfile, alpine: bool) {
        self.resource_profile = profile;
        self.resource_alpine = alpine;
        if profile == ResourceProfile::Custom {
            return;
        }
        let budgets = if profile == ResourceProfile::Development {
            ResourceBudgets::development(self.memory)
        } else {
            ResourceBudgets::constrained(alpine)
        };
        self.cache_mib = budgets.terrain_cpu_mib;
        self.build_mib = budgets.build_mib;
        self.terrain_gpu_mib = budgets.terrain_gpu_mib;
        self.plant_cpu_mib = budgets.plant_cpu_mib;
        self.plant_gpu_mib = budgets.plant_gpu_mib;
        self.triangle_budget = if profile == ResourceProfile::Development {
            4_000_000
        } else {
            1_000_000
        };
        self.native_radius_m = if profile == ResourceProfile::Development {
            4.
        } else {
            0.
        };
        self.vegetation_near_m = if profile == ResourceProfile::Development {
            12.
        } else {
            0.
        };
        self.upload_mib = if profile == ResourceProfile::Development {
            8
        } else {
            2
        };
    }
    pub fn working_budgets(&self) -> ResourceBudgets {
        ResourceBudgets {
            terrain_cpu_mib: self.cache_mib,
            build_mib: self.build_mib,
            terrain_gpu_mib: self.terrain_gpu_mib,
            plant_cpu_mib: self.plant_cpu_mib,
            plant_gpu_mib: self.plant_gpu_mib,
        }
    }
}

#[cfg(test)]
mod torch_tests {
    use super::PlacedTorch;
    use frontier_world::{Cell, Material, World};

    #[test]
    fn placing_and_collecting_a_torch_restores_displaced_ground_cover() {
        let mut world = World::new(17);
        let base = Cell { x: 0, y: 2000, z: 0 };
        let leaf = Cell { y: base.y + 1, ..base };
        world.set_batch([(base,Material::Stone),(leaf,Material::Leaf)]);
        let mut slots = [None; 8];
        let mut eye = base.center_m();
        eye[1] += 1.5;
        let down = [0.,-1.,0.];
        let toggle = |slots: &mut [Option<PlacedTorch>], world: &mut World| {
            if let Some(edit) = PlacedTorch::plan(slots, world, eye, down, |_, _| false) {
                edit.apply(slots, world);
            }
        };
        toggle(&mut slots, &mut world);
        assert!(slots[0].unwrap().intact(&world));
        assert_eq!(world.material(leaf),Material::Wood);
        toggle(&mut slots, &mut world);
        assert!(slots.iter().all(Option::is_none));
        assert_eq!(world.material(leaf), Material::Leaf);
        assert_eq!(world.material(base), Material::Stone);
        let water = Cell { y: base.y + 3, ..base };
        world.set(water,Material::Water);
        toggle(&mut slots, &mut world);
        assert!(slots.iter().all(Option::is_none));
        assert_eq!(world.material(water), Material::Water);
    }

    #[test]
    fn torch_rejects_detached_cells_on_the_ray_or_anywhere_in_the_stem() {
        use crate::mining::Mining;
        use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size};
        use glam::{DVec3, Vec3};

        let base = Cell { x: -17, y: 6, z: -11 };
        let mut world = World::empty(71);
        world.set(base, Material::Stone);
        let mut slots = [None; 8];
        let floor = DVec3::from_array(base.center_m()) + DVec3::Y * (0.5 * voxel_size());
        let eye = floor + DVec3::new(20., 10., 0.) * voxel_size();
        let dir = Vec3::new(-2., -1., 0.).normalize();
        let plan = |mine: &Mining| PlacedTorch::plan(
            &slots, &world, eye.to_array(), dir.as_dvec3().to_array(),
            |distance, place| mine.blocks_edit(eye, dir, distance, place, &[]),
        );
        // The oblique floor ray passes through (+9,+5) and misses
        // the upper four torch cells. Each candidate must still be clear.
        for (dx, dy) in [(9, 5), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5)] {
            let cell = Cell { x: base.x + dx, y: base.y + dy, ..base };
            let mut mine = Mining::new(false);
            mine.ingest_detached(vec![DetachedVoxelBody {
                pivot: cell, module: None,
                voxels: vec![PlantVoxel { cell, material: Material::Stone, color: Material::Stone.color() }],
            }], Vec3::ZERO, world.seed());
            assert!(plan(&mine).is_none(), "obstruction at {cell:?}");
        }
        let edit = plan(&Mining::new(false)).unwrap();
        assert_eq!(edit.apply(&mut slots, &mut world).len(), 5);
        assert!(slots[0].unwrap().intact(&world));
    }
}
