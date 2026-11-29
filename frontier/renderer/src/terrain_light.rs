//! A small world-aligned irradiance input shared by the voxel, mesh and air passes.
use crate::Camera;
use frontier_world::{Cell, Material, World};
use glam::{Vec2, Vec3};
use wgpu::util::DeviceExt;

const SIDE: usize = 13;
const SPACING: f64 = 12.;
const COUNT: usize = SIDE * SIDE;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GroundUniform {
    origin_strength: [f32; 4],
    nodes: [[[f32; 4]; SIDE]; SIDE],
    bounce_settings: [f32; 4],
    reflected: [[[f32; 4]; SIDE]; SIDE],
}

impl GroundUniform {
    pub(crate) fn upload_bytes(&self) -> &[u8] {
        let bytes = bytemuck::bytes_of(self);
        if study_enabled() {
            bytes
        } else {
            &bytes[..size_of::<[f32; 4]>() * (1 + COUNT)]
        }
    }
}

pub(crate) fn buffer(device: &wgpu::Device) -> wgpu::Buffer {
    use bytemuck::Zeroable;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("nearby terrain color and elevation"),
        contents: bytemuck::bytes_of(&GroundUniform::zeroed()),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

pub(crate) struct GroundField {
    start: [i64; 2],
    source: Option<World>,
    nodes: Vec<([f32; 3], f64)>,
    reflected: [[f32; 3]; COUNT],
    lighting: Option<(Vec3, f32, f32)>,
}

impl Default for GroundField {
    fn default() -> Self {
        Self {
            start: [0; 2],
            source: None,
            nodes: Vec::new(),
            reflected: [[0.; 3]; COUNT],
            lighting: None,
        }
    }
}

pub(crate) fn study_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FRONTIER_BOUNCE_STUDY").is_some_and(|v| v == "1"))
}

pub(crate) fn scale_lighting_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        frontier_world::module_flora::scale_cues_enabled()
            || std::env::var_os("FRONTIER_SCALE_CUES").is_some_and(|v| v == "light")
    })
}

pub(crate) fn specialize_shader(mut source: std::borrow::Cow<'_, str>) -> std::borrow::Cow<'_, str> {
    static DEPTH_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let depth_enabled = *DEPTH_ENABLED.get_or_init(|| {
        std::env::var_os("FRONTIER_DEPTH_LIGHTING").is_some_and(|v| v == "1")
    });
    for (enabled, name) in [
        (study_enabled(), "CACHED_GROUND_BOUNCE"),
        (depth_enabled, "DEPTH_LIGHTING"),
        (scale_lighting_enabled(), "SCALE_CUES"),
        (frontier_world::module_flora::scale_cues_enabled(), "SCALE_CUE_FLORA"),
    ] {
        if enabled && source.contains(name) {
            source = source
                .replace(&format!("const {name}:bool=false;"), &format!("const {name}:bool=true;"))
                .into();
        }
    }
    source
}

impl GroundField {
    pub(crate) fn prepare(
        &mut self,
        world: &World,
        camera: Camera,
        settings: &crate::settings::VisualSettings,
    ) -> GroundUniform {
        let eye = camera.position;
        let strength = settings.ground_bounce;
        let enabled = study_enabled() && strength > 0.;
        let start = [eye.x, eye.z].map(|v| (v / SPACING).floor() as i64 - (SIDE / 2) as i64);
        let same_source = self
            .source
            .as_ref()
            .is_some_and(|old| old.shares_source_lineage(world));
        let edited = enabled
            && self
                .source
                .as_ref()
                .is_some_and(|old| old.revision() != world.revision());
        if !same_source || start != self.start || edited {
            let mut nodes = Vec::with_capacity(COUNT);
            for z in start[1]..start[1] + SIDE as i64 {
                for x in start[0]..start[0] + SIDE as i64 {
                    let index = [x - self.start[0], z - self.start[1]];
                    let overlap = index.iter().all(|i| (0..SIDE as i64).contains(i));
                    let sample = if same_source && overlap && !edited {
                        self.nodes[index[0] as usize + SIDE * index[1] as usize]
                    } else {
                        sample_ground(world, x, z)
                    };
                    nodes.push(sample);
                }
            }
            self.start = start;
            self.source = Some(world.clone());
            self.nodes = nodes;
            self.lighting = None;
        }
        let light = (settings.terrain_light_direction(), settings.overcast, settings.light_tints.sunlight);
        if enabled && self.lighting != Some(light) {
            self.bake_reflection(light.0, light.1, light.2);
            self.lighting = Some(light);
        }
        GroundUniform {
            origin_strength: [
                (start[0] as f64 * SPACING - eye.x) as f32,
                (start[1] as f64 * SPACING - eye.z) as f32,
                strength,
                SPACING as f32,
            ],
            bounce_settings: [if enabled { strength } else { 0. }, 0., 0., 0.],
            reflected: if enabled {
                std::array::from_fn(|z| {
                    std::array::from_fn(|x| {
                        let index = x + SIDE * z;
                        let [r, g, b] = self.reflected[index];
                        [r, g, b, (self.nodes[index].1 - eye.y) as f32]
                    })
                })
            } else {
                [[[0.; 4]; SIDE]; SIDE]
            },
            nodes: std::array::from_fn(|z| {
                std::array::from_fn(|x| {
                    let ([r, g, b], y) = self.nodes[x + SIDE * z];
                    [r, g, b, (y - eye.y) as f32]
                })
            }),
        }
    }
    /// Bake one diffuse bounce from the visible ground hemisphere. A short
    /// terrain horizon stencil runs on the cache, never on the render rays.
    fn bake_reflection(&mut self, sun: Vec3, overcast: f32, warmth: f32) {
        let slope_t = ((sun.y - 0.06) / 0.58).clamp(0., 1.);
        let day = slope_t * slope_t * (3. - 2. * slope_t);
        let mut sunlight = Vec3::new(2.12, 1.44, 0.83).lerp(Vec3::new(2., 1.78, 1.46), day);
        if warmth != 1. {
            let neutral = Vec3::splat(sunlight.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
            sunlight = (neutral + (sunlight - neutral) * warmth).max(Vec3::ZERO);
        }
        let direct = sunlight * (1. - 0.76 * overcast);
        let sky = Vec3::new(0.215, 0.26, 0.323).lerp(Vec3::new(0.29, 0.31, 0.34), overcast);
        let heading = Vec2::new(sun.x, sun.z).normalize_or_zero();
        let sun_slope = sun.y / Vec2::new(sun.x, sun.z).length().max(0.0001);
        for z in 0..SIDE {
            for x in 0..SIDE {
                let i = z * SIDE + x;
                let (color, height) = self.nodes[i];
                let lo_x = x.saturating_sub(1);
                let hi_x = (x + 1).min(SIDE - 1);
                let lo_z = z.saturating_sub(1);
                let hi_z = (z + 1).min(SIDE - 1);
                let dx = (self.nodes[z * SIDE + hi_x].1 - self.nodes[z * SIDE + lo_x].1)
                    / ((hi_x - lo_x) as f64 * SPACING);
                let dz = (self.nodes[hi_z * SIDE + x].1 - self.nodes[lo_z * SIDE + x].1)
                    / ((hi_z - lo_z) as f64 * SPACING);
                let normal = Vec3::new(-dx as f32, 1., -dz as f32).normalize();
                let mut visibility: f32 = 0.;
                if sun.y > 0. {
                    visibility = 1.;
                    for radius in [1., 2., 4.] {
                        let p = Vec2::new(x as f32, z as f32) + heading * radius;
                        let last = (SIDE - 1) as f32;
                        if p.min_element() < 0. || p.max_element() > last {
                            break;
                        }
                        let q = p.floor().min(Vec2::splat(last - 1.)).as_uvec2();
                        let f = p - q.as_vec2();
                        let offset = q.y as usize * SIDE + q.x as usize;
                        let h = |offset: usize| (self.nodes[offset].1 - height) as f32;
                        let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;
                        let raised = lerp(
                            lerp(h(offset), h(offset + 1), f.x),
                            lerp(h(offset + SIDE), h(offset + SIDE + 1), f.x),
                            f.y,
                        );
                        let clearance = (radius * SPACING as f32 * sun_slope - raised) / 2.5;
                        visibility = visibility.min((0.5 + 0.5 * clearance).clamp(0., 1.));
                    }
                }
                let incoming =
                    sky * (0.5 + 0.5 * normal.y) + direct * (sun.dot(normal).max(0.) * visibility);
                self.reflected[i] = (incoming * Vec3::from_array(color)).to_array();
            }
        }
    }
}

fn sample_ground(world: &World, x: i64, z: i64) -> ([f32; 3], f64) {
    let cell = Cell::from_meters([x as f64 * SPACING, 0., z as f64 * SPACING]);
    let column = world.column(cell.x, cell.z);
    let height = column.ground_height_m();
    let material = column.canonical_material_without_fluid(column.ground_height_cells() - 1);
    let color = if study_enabled() && column.height_m() > height + 0.12 {
        [0.0; 3]
    } else if material == Material::Air || material == Material::Water {
        [0.27, 0.26, 0.24]
    } else {
        material.color()
    };
    (color, height)
}
