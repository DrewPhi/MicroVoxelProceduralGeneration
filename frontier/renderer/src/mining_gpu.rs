use crate::{
    aircraft_shadow::AircraftShadow,
    mining::Mining,
    pickaxe_demo::{data_buffer, Grid, Grids},
    rolling_woodland_shadow::ShadowProjection,
    Camera,
};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec3};
use std::{collections::HashMap, time::Instant};
use wgpu::util::DeviceExt;

#[path = "falling_shadow.rs"]
mod falling_shadow;

// Body cells are immutable. Separate bindings keep detached structures out of
// the small, frequently updated pickaxe and fracture buffers.
struct BodyBuffers {
    ids: Vec<u64>,
    pose: wgpu::Buffer,
    bind: wgpu::BindGroup,
    visible: bool,
    caster: bool,
    poses: Vec<[[f32; 4]; 3]>,
    shadow: Option<wgpu::BindGroup>,
    count: u32,
}

// Ordinary play (zero or one animal scene) retains the original packing,
// including a partially filled debris batch. With several territories,
// start fresh at each boundary so streaming cannot repack its neighbours.
fn model_groups<'a, T>(
    general: impl Iterator<Item = &'a T>,
    groups: impl Iterator<Item = &'a [T]>,
) -> (Vec<&'a T>, usize, Vec<usize>) {
    let mut groups = groups.filter(|s| !s.is_empty());
    let first = groups.next().unwrap_or_default();
    let mut bodies: Vec<_> = general.chain(first).collect();
    let start = bodies.len() - first.len();
    let mut breaks = Vec::new();
    for group in groups {
        if breaks.is_empty() && start != 0 {
            breaks.push(start);
        }
        breaks.push(bodies.len());
        bodies.extend(group);
    }
    (bodies, start, breaks)
}

// On the first shifted slot, save the remaining independent animal batches
// once. Never index the (potentially large) debris prefix. The first body ID
// is only a lookup key. The caller checks every ID before reusing a buffer.
fn displaced_groups<T>(
    old: &mut Vec<T>,
    start: usize,
    slot: usize,
    key: impl Fn(&T) -> u64,
) -> HashMap<u64, T> {
    let reusable = old.drain(start.max(slot)..).map(|b| (key(&b), b)).collect();
    old.truncate(slot);
    reusable
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    clip: [[f32; 4]; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    light: [f32; 4],
    sky: [f32; 4],
    terrain_sun: [f32; 4],
    eye: [[f32; 4]; 2],
}

pub struct Display {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    grid: wgpu::Buffer,
    cells: wgpu::Buffer,
    bind: wgpu::BindGroup,
    grids: Grids,
    bodies: Vec<BodyBuffers>,
    // First batch containing only animals, and whether territories were split.
    creature_batches: Option<(usize, bool)>,
    held_pose: wgpu::Buffer,
    eye: [[f32; 4]; 2],
    receiver: wgpu::BindGroup,
    shadows: Option<falling_shadow::Shadows>,
    pose_revision: u64,
    earth_depth: std::cell::Cell<Option<(u64, DVec3, Vec3)>>,
    pub(crate) shadow_focus: Option<DVec3>,
    pub samples: u32,
}

impl Display {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        receiver: Option<&AircraftShadow>,
    ) -> Self {
        let cuts = crate::woodland_volume::render_option("FRONTIER_CUT_LIGHT", false);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Native held pick and loose voxel grids"),
            source: wgpu::ShaderSource::Wgsl(crate::voxel_shader(
                concat!(
                    "const ROLLING_WATER_GROUP:u32=1u;\n",
                    include_str!("rolling_woodland_shadow.wgsl"),
                    include_str!("outdoor_sun.wgsl"),
                    include_str!("pickaxe_grid.wgsl"),
                    include_str!("falling_pose.wgsl"),
                    include_str!("game_mining.wgsl"),
                )
                .replace(
                    "const FRESH_ROCK=false;",
                    &format!("const FRESH_ROCK={cuts};"),
                ),
            )),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Native mining foreground"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Mining camera"),
            size: size_of::<View>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let grid = data_buffer(device, 16 * size_of::<Grid>() as u64);
        let cells = data_buffer(device, 512 * size_of::<u32>() as u64);
        let held_pose = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Camera-local mining grid mode"),
            contents: &[0; 48],
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bind = Self::bind(device, &pipeline, [&uniform, &grid, &cells, &held_pose]);
        let dummy;
        let lighting = match receiver {
            Some(shadow) => shadow,
            None => {
                dummy = AircraftShadow::with_size(device, 1);
                &dummy
            }
        };
        let receiver = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Detached body woodland illumination"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &lighting.bindings_at(25),
        });
        Self {
            receiver,
            shadows: None,
            pose_revision: 0,
            earth_depth: std::cell::Cell::new(None),
            shadow_focus: None,
            pipeline,
            uniform,
            grid,
            cells,
            bind,
            grids: Grids::default(),
            bodies: Vec::new(),
            creature_batches: None,
            held_pose,
            eye: [[0.; 4]; 2],
            samples,
        }
    }

    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffers: [&wgpu::Buffer; 4],
    ) -> wgpu::BindGroup {
        let entries: [_; 4] = std::array::from_fn(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: buffers[i].as_entire_binding(),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Mining grids and camera"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mining: &Mining,
        vessel: Option<&Mining>,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
        receiver: Option<&AircraftShadow>,
    ) {
        self.eye = split_position(camera.position);
        // Keep stable vessel slots as the number of loose bodies changes.
        let extra = vessel.map_or(&[][..], |v| v.detached.as_slice());
        let (bodies, creature_start, breaks) = model_groups(
            extra
                .iter()
                .chain(&mining.detached)
                .chain(mining.rotor_models()),
            mining.creature_model_groups(),
        );
        let count = bodies.len();
        let separate = !breaks.is_empty();
        let mut old_start = self
            .creature_batches
            .take()
            .filter(|&(_, was_separate)| separate || was_separate)
            .map(|(slot, _)| slot);
        let mut displaced = None;
        let mut breaks = breaks.into_iter();
        let mut boundary = breaks.next().unwrap_or(count);
        if self.shadows.is_none() && (count != 0 || crate::mining::bombs_enabled()
            || crate::mining::demolition::requested()) {
            self.shadows = receiver
                .filter(|r| r.texture.width() > 1)
                .map(|_| falling_shadow::Shadows::new(device));
        }
        // Group small immutable grids into a single draw and one transform
        // upload. Keep large bodies isolated so splitting one twig never
        // causes a large crown or vessel to be uploaded again.
        let mut index = 0;
        let mut first = 0;
        let mut area = 0.;
        let mut offset = DVec3::ZERO;
        while first < count {
            let animal_batch = first >= creature_start;
            if animal_batch {
                self.creature_batches.get_or_insert((index, separate));
            }
            if first == boundary {
                boundary = breaks.next().unwrap_or(count);
            }
            let mut end = first;
            let mut words = 0;
            while end < boundary && end - first < 128 {
                let body = bodies[end];
                let size = body.upload.as_deref().unwrap_or(&body.grids).cells.len();
                if end != first && words + size > 65536 {
                    break;
                }
                words += size;
                end += 1;
            }
            let group = &bodies[first..end];
            first = end;
            let matches = |gpu: &BodyBuffers| {
                gpu.shadow.is_some() == self.shadows.is_some()
                    && gpu.ids.iter().copied().eq(group.iter().map(|b| b.id))
            };
            let resident = self.bodies.get(index).is_some_and(matches);
            if !resident
                && index < self.bodies.len()
                && old_start.is_some_and(|start| animal_batch || index >= start)
            {
                // A former caster may vanish even if every remaining pose
                // is unchanged. Invalidate once for this roster change.
                self.pose_revision = self.pose_revision.wrapping_add(1);
                let start = old_start.take().unwrap();
                displaced = Some(displaced_groups(&mut self.bodies, start, index, |b| {
                    b.ids[0]
                }));
            }
            if let Some(retained) = displaced
                .as_mut()
                .and_then(|pool| pool.remove(&group[0].id))
                .filter(matches)
            {
                self.bodies.push(retained);
            } else if !resident {
                let mut upload = Grids::default();
                let mut offsets = std::collections::HashMap::new();
                for (slot, body) in group.iter().enumerate() {
                    let src = body.upload.as_deref().unwrap_or(&body.grids);
                    // All source bodies stay alive for this upload. Identical
                    // shared allocations need one copy even with distinct poses.
                    let key = (src.cells.as_ptr(), src.cells.len());
                    let offset = *offsets.entry(key).or_insert_with(|| {
                        let offset = upload.cells.len() as u32;
                        upload.cells.extend_from_slice(&src.cells);
                        offset
                    });
                    upload
                        .grid
                        .extend(src.grid.iter().map(|g| g.batched(slot, offset).placed_pigment(body.pigment_frame)));
                }
                let cells = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Detached body native voxel blocks"),
                    contents: bytemuck::cast_slice(&upload.cells),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let count = upload.grid.len();
                let grid = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Immutable detached body native block bounds"),
                    contents: bytemuck::cast_slice(&upload.grid),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let pose = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Detached body world transform"),
                    size: 48 * group.len() as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind = Self::bind(
                    device,
                    &self.pipeline,
                    [&self.uniform, &grid, &cells, &pose],
                );
                let shadow_bind = self.shadows.as_ref().map(|shadow| {
                    Self::bind(
                        device,
                        &shadow.pipeline,
                        [&shadow.uniform, &grid, &cells, &pose],
                    )
                });
                let buffers = BodyBuffers {
                    ids: group.iter().map(|b| b.id).collect(),
                    pose,
                    bind,
                    visible: false,
                    caster: false,
                    poses: vec![[[0.; 4]; 3]; group.len()],
                    shadow: shadow_bind,
                    count: count as u32,
                };
                if let Some(old) = self.bodies.get_mut(index) {
                    if old.caster {
                        self.pose_revision = self.pose_revision.wrapping_add(1);
                    }
                    *old = buffers;
                } else {
                    self.bodies.push(buffers);
                }
            }
            let gpu = &mut self.bodies[index];
            index += 1;
            gpu.visible = false;
            gpu.caster = false;
            let mut dirty = false;
            for (body, previous) in group.iter().zip(&mut gpu.poses) {
                let (visible, caster) = body.visibility(camera);
                // Center Earth's local map on the nearby assembly. Use
                // apparent area so a flying chip cannot lead a large panel
                // out of frame. Accumulate during the existing pose pass.
                // Weight all nearby casters, including those behind the
                // camera. Turning in place must not move the shadow map.
                if caster && mining.has_detached() {
                    let delta = body.world_pose().0 - camera.position;
                    let d2 = delta.length_squared();
                    if d2 < 48. * 48. {
                        let r2 = f64::from(body.contact_radius()).powi(2);
                        let t = ((48. - d2.sqrt()) / 16.).clamp(0., 1.);
                        let weight = r2 * (t * t * (3. - 2. * t)) / (d2.max(1.) + r2);
                        offset += delta * weight;
                        area += weight;
                    }
                }
                gpu.visible |= visible;
                gpu.caster |= caster;
                let (pivot, rotation) = body.model_pose();
                let [mut high, mut low] = split_position(pivot);
                high[3] = 1.;
                low[3] = (visible as u8 + 2 * caster as u8) as f32;
                let pose = [high, low, rotation.conjugate().to_array()];
                if *previous != pose {
                    if caster || previous[1][3] >= 2. {
                        self.pose_revision = self.pose_revision.wrapping_add(1);
                    }
                    *previous = pose;
                    dirty = true;
                }
            }
            if dirty {
                queue.write_buffer(&gpu.pose, 0, bytemuck::cast_slice(&gpu.poses));
            }
        }
        self.shadow_focus = (area > 0.).then(|| camera.position + offset / area.max(0.0001));
        if self.bodies.len() > index {
            self.bodies.truncate(index);
            self.pose_revision = self.pose_revision.wrapping_add(1);
        }
        self.grids.grid.clear();
        self.grids.cells.clear();
        mining.append_grids(camera, aspect, active, now, &mut self.grids);
        let mut resize = false;
        for (buffer, needed) in [
            (&mut self.grid, self.grids.grid.len() * size_of::<Grid>()),
            (&mut self.cells, self.grids.cells.len() * size_of::<u32>()),
        ] {
            if needed as u64 > buffer.size() {
                *buffer = data_buffer(device, needed.next_power_of_two() as u64);
                resize = true;
            }
        }
        if resize {
            self.bind = Self::bind(
                device,
                &self.pipeline,
                [&self.uniform, &self.grid, &self.cells, &self.held_pose],
            );
        }
        if !self.grids.grid.is_empty() {
            queue.write_buffer(&self.grid, 0, bytemuck::cast_slice(&self.grids.grid));
            queue.write_buffer(&self.cells, 0, bytemuck::cast_slice(&self.grids.cells));
        }
    }

    pub(crate) fn clear(&mut self) {
        if self.bodies.iter().any(|body| body.caster) {
            self.pose_revision = self.pose_revision.wrapping_add(1);
        }
        self.bodies.clear();
        self.shadow_focus = None;
        self.creature_batches = None;
        self.grids.grid.clear();
        self.grids.cells.clear();
    }

    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        camera: Camera,
        aspect: f32,
        settings: Option<&crate::settings::VisualSettings>,
        submerged: bool,
    ) {
        if self.grids.grid.is_empty() && !self.bodies.iter().any(|body| body.visible) {
            return;
        }
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward);
        let half = (0.5 * camera.fov_y.to_radians()).tan();
        let uniform = View {
            eye: split_position(camera.position),
            clip: camera.matrix(camera.position, aspect).to_cols_array_2d(),
            forward: forward.extend(f32::from(submerged)).to_array(),
            right: (right * (half * aspect)).extend(0.).to_array(),
            up: (up * half).extend(0.).to_array(),
            light: settings
                .map_or(Vec3::Y, |s| s.light_direction())
                .extend(0.)
                .to_array(),
            terrain_sun: settings
                .map_or(Vec3::Y, |s| s.terrain_light_direction())
                .extend(0.)
                .to_array(),
            sky: settings.map_or([0., 1., 1., 0.], |s| {
                [
                    s.overcast,
                    s.light_tints.sunlight,
                    s.light_tints.shadow,
                    f32::from(s.beauty),
                ]
            }),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    #[cfg(test)]
    pub(crate) fn shadow_samples(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        receiver: &AircraftShadow,
    ) -> usize {
        self.shadows
            .as_ref()
            .map_or(0, |s| s.changed_depth_samples(device, queue, receiver))
    }

    pub(crate) fn needs_static_shadow(&self) -> bool {
        self.shadows
            .as_ref()
            .is_some_and(|s| s.pose_revision.get().is_none())
            && self.bodies.iter().any(|b| b.caster)
    }

    fn casters(&self) -> impl Iterator<Item = (&wgpu::BindGroup, u32)> + Clone {
        self.bodies
            .iter()
            .filter(|b| b.caster)
            .filter_map(|b| b.shadow.as_ref().map(|bind| (bind, b.count)))
    }

    pub(crate) fn earth_shadows(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
    ) -> bool {
        let Some(shadow) = &self.shadows else {
            return false;
        };
        let casters = self.casters();
        if casters.clone().next().is_none() {
            return false;
        }
        // Depth belongs to the world-aligned light frame. A translated eye
        // updates the receiver transform but does not move the stored layer.
        // A replacement receiver creates a new Display (and empty key).
        let key = (self.pose_revision, projection.center, projection.light);
        if self.earth_depth.get() == Some(key) { return true; }
        self.earth_depth.set(Some(key));
        shadow.draw(
            queue,
            encoder,
            projection,
            receiver,
            self.eye,
            casters,
            wgpu::LoadOp::Clear(1.),
        );
        true
    }

    pub(crate) fn encode_shadows(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
        refreshed: bool,
    ) {
        if let Some(shadow) = &self.shadows {
            shadow.compose(
                queue,
                encoder,
                projection,
                receiver,
                refreshed,
                self.pose_revision,
                self.eye,
                self.casters(),
            );
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.grids.grid.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(1, &self.receiver, &[]);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..6, 0..self.grids.grid.len() as u32);
        }
        for body in self.bodies.iter().filter(|body| body.visible) {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(1, &self.receiver, &[]);
            pass.set_bind_group(0, &body.bind, &[]);
            pass.draw(0..6, 0..body.count);
        }
    }
}

// Each component of the high part is exactly representable on the GPU. The
// residual preserves sub-voxel camera motion far from the world origin.
fn split_position(point: DVec3) -> [[f32; 4]; 2] {
    let high = point.as_vec3();
    [
        high.extend(0.).to_array(),
        (point - high.as_dvec3()).as_vec3().extend(0.).to_array(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_territories_without_splitting_an_ordinary_draw() {
        let debris = [1, 2];
        let birds = [7, 8, 9];
        let herd = [11, 12];
        let groups = [&birds[..], &[][..], &herd[..]];
        let (all, start, splits) = model_groups(debris.iter(), groups.into_iter());
        assert_eq!(
            all.into_iter().copied().collect::<Vec<_>>(),
            [1, 2, 7, 8, 9, 11, 12]
        );
        assert_eq!(start, 2);
        assert_eq!(splits, [2, 5]);
        let (_, _, splits) = model_groups(debris.iter(), groups[..2].iter().copied());
        assert!(splits.is_empty());
        let (_, _, splits) = model_groups(std::iter::empty(), groups.into_iter());
        assert_eq!(splits, [3]);
    }

    #[test]
    fn changing_debris_and_roster_keeps_each_surviving_batch_once() {
        // IDs 1 and 2 are debris. 7 and 8 are two batches of the same
        // territory. 11 is an unrelated group.
        for (slot, expected) in [
            (1, &[7, 8, 11][..]),
            (2, &[7, 8, 11][..]),
            (3, &[8, 11][..]),
        ] {
            let mut old = vec![1, 2, 7, 8, 11];
            let mut retained = displaced_groups(&mut old, 2, slot, |&id| id);
            assert_eq!(old, &[1, 2, 7][..slot]);
            for id in expected {
                assert_eq!(retained.remove(id), Some(*id));
            }
            assert!(retained.is_empty());
        }
    }
}
