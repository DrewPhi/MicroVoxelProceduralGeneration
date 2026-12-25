//! Tick-boundary aircraft record. Terrain, weather and detached bodies are
//! external owners. Refuse a snapshot until impact and fragment events have
//! been transferred. Clearance caches and mouse capture are transient.
use super::*;
use crate::flight_feedback::Jolt;
use crate::spillway::checkpoint::{check, fingerprint};
use frontier_runtime::weather::radar::{Controls, Mode};
use std::io::{Read, Result};

const MAGIC: &[u8; 8] = b"FVAIR001";
const LIMIT: usize = 16384;

pub(crate) trait Field: Sized {
    fn write_field(&self, out: &mut Vec<u8>);
    fn read_field(src: &mut &[u8]) -> Result<Self>;
}

macro_rules! number {
    ($($t:ty),+) => {$(
        impl Field for $t {
            fn write_field(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
            fn read_field(src: &mut &[u8]) -> Result<Self> {
                let mut bytes=[0;std::mem::size_of::<Self>()];
                src.read_exact(&mut bytes)?;
                let value=Self::from_le_bytes(bytes);
                check((value as f64).is_finite())?;
                Ok(value)
            }
        }
    )+}
}
number!(f32, f64, u64, u32, i32, u8, i8);

impl Field for bool {
    fn write_field(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn read_field(src: &mut &[u8]) -> Result<Self> {
        let b = u8::read_field(src)?;
        check(b <= 1)?;
        Ok(b == 1)
    }
}

impl<T: Field, const N: usize> Field for [T; N] {
    fn write_field(&self, out: &mut Vec<u8>) {
        for value in self {
            value.write_field(out);
        }
    }
    fn read_field(src: &mut &[u8]) -> Result<Self> {
        let values = (0..N)
            .map(|_| T::read_field(src))
            .collect::<Result<Vec<_>>>()?;
        values
            .try_into()
            .map_err(|_| std::io::ErrorKind::InvalidData.into())
    }
}

impl<T: Field> Field for Option<T> {
    fn write_field(&self, out: &mut Vec<u8>) {
        self.is_some().write_field(out);
        if let Some(v) = self {
            v.write_field(out);
        }
    }
    fn read_field(src: &mut &[u8]) -> Result<Self> {
        bool::read_field(src)?
            .then(|| T::read_field(src))
            .transpose()
    }
}

macro_rules! vector {
    ($t:ty,$write:ident,$read:ident) => {
        impl Field for $t {
            fn write_field(&self, out: &mut Vec<u8>) {
                self.$write().write_field(out);
            }
            fn read_field(src: &mut &[u8]) -> Result<Self> {
                Ok(Self::$read(Field::read_field(src)?))
            }
        }
    };
}
vector!(Vec3, to_array, from_array);
vector!(DVec3, to_array, from_array);
vector!(Quat, to_array, from_array);
impl Field for Mat3 {
    fn write_field(&self, out: &mut Vec<u8>) {
        self.to_cols_array_2d().write_field(out);
    }
    fn read_field(src: &mut &[u8]) -> Result<Self> {
        Ok(Self::from_cols_array_2d(&Field::read_field(src)?))
    }
}

macro_rules! choice {
    ($t:ty,$($value:path),+) => {
        impl Field for $t{
            fn write_field(&self,out:&mut Vec<u8>){
                let choices=[$($value),+];
                out.push(choices.iter().position(|v|v==self).unwrap() as u8);
            }
            fn read_field(src:&mut &[u8])->Result<Self>{
                [$($value),+].get(u8::read_field(src)? as usize).copied().ok_or_else(||std::io::ErrorKind::InvalidData.into())
            }
        }
    }
}
choice!(
    Mode,
    Mode::Datalink,
    Mode::Wind,
    Mode::Onboard,
    Mode::Profile
);
choice!(
    ModelKind,
    ModelKind::Skyhawk,
    ModelKind::Da62,
    ModelKind::Scout,
    ModelKind::Sr71
);
choice!(
    DisplayPage,
    DisplayPage::Flight,
    DisplayPage::Terrain,
    DisplayPage::Weather,
    DisplayPage::Systems
);

// Share a single field order between writer and reader. Field additions to
// a record are compile errors until its serialization has been considered.
macro_rules! record {
    ($t:ty,$($name:ident),+ $(,)?) => {
        impl Field for $t{
            fn write_field(&self,out:&mut Vec<u8>){$(self.$name.write_field(out);)+}
            fn read_field(src:&mut &[u8])->Result<Self>{
                Ok(Self { $($name: Field::read_field(src)?,)+ })
            }
        }
    }
}
record!(Camera, position, yaw, pitch, roll, far, fov_y);
record!(Controls, mode, range_step, elevation, equipped);
record!(FlightHold, yaw, altitude);
record!(crate::physics::Clock, tick, debt, fraction);
record!(Jolt, strength, pan);
record!(
    Feedback,
    camera_motion,
    attitude,
    eye,
    eye_velocity,
    load_average,
    swing_average,
    gust,
    recent_intensity,
    jolt_cooldown,
    pending_jolt,
    jolts
);
record!(Forces, force, moment);
record!(SectionFlow, origin, lift, drag, separation, moment);
record!(dynamics::Loading, mass, center, inertia, inverse_inertia);
record!(
    Dynamics,
    kind,
    engine_loads,
    velocity,
    angular_velocity,
    loading,
    separation,
    wing_separation,
    wing_flex,
    stall_warning,
    stall_sensor_aoa,
    airspeed,
    equivalent_airspeed,
    alpha,
    relative_air,
    flow_samples,
    propwash,
    engine_wash,
    attached
);

pub(crate) fn read_structure(
    src: &mut &[u8],
    kind: ModelKind,
) -> Result<frontier_runtime::structure::Structure<{ aircraft_damage::COUNT }>> {
    let mut structure = frontier_runtime::structure::Structure::default();
    structure.peak_utilization = Field::read_field(src)?;
    let model = aircraft_damage::asset_for(kind);
    for (i, node) in model.structure.iter().enumerate() {
        let work = Field::read_field(src)?;
        let severed = bool::read_field(src)?;
        check(structure.restore_joint(i, node.joint.as_ref(), work, severed))?;
    }
    Ok(structure)
}

pub(crate) fn write_structure(
    structure: &frontier_runtime::structure::Structure<{ aircraft_damage::COUNT }>,
    out: &mut Vec<u8>,
) {
    structure.peak_utilization.write_field(out);
    for i in 0..aircraft_damage::COUNT {
        let (work, severed) = structure.joint_state(i);
        work.write_field(out);
        severed.write_field(out);
    }
}

impl Field for aircraft_damage::Damage {
    fn write_field(&self, out: &mut Vec<u8>) {
        self.kind.write_field(out);
        self.active.write_field(out);
        self.peak_seen.write_field(out);
        write_structure(&self.structure, out);
    }
    fn read_field(src: &mut &[u8]) -> Result<Self> {
        let mut damage = Self {
            kind: Field::read_field(src)?,
            active: Field::read_field(src)?,
            peak_seen: Field::read_field(src)?,
            ..Self::default()
        };
        damage.structure = read_structure(src, damage.kind)?;
        let model = aircraft_damage::asset_for(damage.kind);
        for (i, node) in model.structure.iter().enumerate() {
            let (_, severed) = damage.structure.joint_state(i);
            if aircraft_damage::live(damage.active, i) {
                check(!severed)?;
                if let Some(joint) = node.joint {
                    check(aircraft_damage::live(damage.active, joint.parent))?;
                }
            }
        }
        Ok(damage)
    }
}

// Mouse drag is intentionally released when restoring a cockpit.
macro_rules! plane_record {
    ($($name:ident),+ $(,)?) => {
        impl Field for Aircraft{
            fn write_field(&self,out:&mut Vec<u8>){$(self.$name.write_field(out);)+}
            fn read_field(src:&mut &[u8])->Result<Self>{
                Ok(Self { $($name: Field::read_field(src)?,)+ runtime_id:crate::falling_body::next_body_id(),
                    cockpit_drag:None, parked_support:None, terrain:Default::default() })
            }
        }
    }
}
plane_record!(
    wet_nodes,
    dynamics,
    gear,
    gear_up,
    right_power,
    right_engine_running,
    right_prop_angle,
    timeline,
    time_pending,
    throttle,
    mixture,
    ignition,
    avionics,
    rudder,
    brake_pressure,
    prop_angle,
    engine_running,
    wheel_turn,
    gear_compression,
    grounded,
    flap_detent,
    flaps,
    pitch_trim_steps,
    wind,
    sampled_wind,
    feedback,
    damage,
    radar,
    displays,
    show_airflow,
    pilot,
    controls,
    door,
    door_open,
    look,
    looking,
    cockpit_eye_offset,
    home,
    radio_khz,
    hold
);

impl Aircraft {
    pub(crate) fn encode_checkpoint(&self, camera: Camera, seed: u64) -> crate::Result<Vec<u8>> {
        if self
            .damage
            .as_ref()
            .is_some_and(|d| !d.fragments.is_empty() || !d.impacts.is_empty())
        {
            return Err("Drain aircraft events before saving".into());
        }
        let mut out = MAGIC.to_vec();
        seed.write_field(&mut out);
        voxel_size().write_field(&mut out);
        crate::physics::enabled().write_field(&mut out);
        camera.write_field(&mut out);
        self.write_field(&mut out);
        fingerprint(&out).write_field(&mut out);
        // Fail before the caller replaces an existing save.
        Self::decode_checkpoint(&out, seed)?;
        Ok(out)
    }

    pub(crate) fn decode_checkpoint(bytes: &[u8], seed: u64) -> crate::Result<(Self, Camera)> {
        check((24..=LIMIT).contains(&bytes.len()))?;
        let (record, mut sum) = bytes.split_at(bytes.len() - 8);
        check(fingerprint(record) == u64::read_field(&mut sum)?)?;
        let mut src = record
            .strip_prefix(MAGIC)
            .ok_or("Unsupported aircraft record")?;
        check(
            seed == u64::read_field(&mut src)?
                && voxel_size() == f64::read_field(&mut src)?
                && crate::physics::enabled() == bool::read_field(&mut src)?,
        )?;
        let camera = Camera::read_field(&mut src)?;
        let plane = Self::read_field(&mut src)?;
        check(src.is_empty())?;
        for view in [Some(camera), plane.pilot].into_iter().flatten() {
            check(
                view.position.abs().max_element() < 1e10
                    && view.far > 0.
                    && (0. ..180.).contains(&view.fov_y),
            )?;
        }
        check((0. ..1.).contains(&plane.timeline.fraction) && plane.time_pending >= 0.)?;
        check(
            plane.flap_detent <= 3
                && plane.pitch_trim_steps.unsigned_abs() <= 100
                && plane.radar.range_step <= 3
                && plane.radar.elevation.unsigned_abs() <= 12
                && (118000..137000).contains(&plane.radio_khz),
        )?;
        check(plane.feedback.attitude.is_none_or(|q| q.is_normalized()))?;
        let mask = plane.attached();
        let intact = aircraft_damage::intact(plane.kind());
        check(mask & 1 == 1 && mask & !intact == 0)?;
        check(plane.damage.as_ref().map_or(mask == intact, |d| {
            d.kind == plane.kind() && d.active == mask
        }))?;
        let mut expected = Dynamics::for_kind(plane.kind()).loading;
        if mask != intact {
            expected.remove(plane.kind(), intact & !mask);
        }
        let actual = plane.dynamics.loading;
        check(
            actual.mass > 0.
                && (actual.mass - expected.mass).abs() < 0.05
                && actual.center.abs_diff_eq(expected.center, 1e-3)
                && actual.inertia.determinant() > 0.
                && (actual.inertia * actual.inverse_inertia).abs_diff_eq(Mat3::IDENTITY, 1e-3),
        )?;
        Ok((plane, camera))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aircraft::tests::runway;

    #[test]
    fn checkpoint_rejects_corruption_and_nonfinite_pose() {
        let p = Aircraft::default();
        let camera = Camera::fixture();
        let bytes = p.encode_checkpoint(camera, 7).unwrap();
        assert!(Aircraft::decode_checkpoint(&bytes, 19).is_err());
        for n in [0, 7, 23, bytes.len() / 2, bytes.len() - 1] {
            assert!(Aircraft::decode_checkpoint(&bytes[..n], 7).is_err());
        }
        let mut bad = bytes.clone();
        bad[41] ^= 1;
        assert!(Aircraft::decode_checkpoint(&bad, 7).is_err());
        assert!(p
            .encode_checkpoint(
                Camera {
                    pitch: f32::NAN,
                    ..camera
                },
                7
            )
            .is_err());
        let mut invalid = p;
        invalid.dynamics.attached = 0;
        assert!(invalid.encode_checkpoint(camera, 7).is_err());
    }

    #[test]
    fn aircraft_resume_preserves_irregular_inputs_and_chase_pose() {
        for kind in [ModelKind::Da62, ModelKind::Skyhawk, ModelKind::Scout] {
            let (world, mut view) = runway();
            view.position.y += 500.;
            let mut p = Aircraft::enter_as(&world, &mut view, kind);
            p.enable_damage();
            p.set_wind(Vec3::new(3., 0.2, -1.));
            p.adjust_pitch_trim(3);
            p.select_flap(1);
            p.toggle_view(&mut view, &world);
            let input = FlightInput {
                roll: 0.12,
                pitch: -0.05,
                throttle_rate: 0.1,
                keyboard: true,
                ..Default::default()
            };
            assert!(p.advance(&mut view, &world, input, 0.023));
            let bytes = p.encode_checkpoint(view, world.seed()).unwrap();
            let (mut q, mut other) = Aircraft::decode_checkpoint(&bytes, world.seed()).unwrap();
            assert_eq!(q.encode_checkpoint(other, world.seed()).unwrap(), bytes);
            for i in 0..24 {
                let dt = [0.007, 0.019, 0.011][i % 3];
                assert!(p.advance(&mut view, &world, input, dt));
                assert!(q.advance(&mut other, &world, input, dt));
                assert!(view == other);
                assert_eq!(
                    p.encode_checkpoint(view, world.seed()).unwrap(),
                    q.encode_checkpoint(other, world.seed()).unwrap()
                );
            }
        }
    }

    #[test]
    fn damaged_diamond_resumes_after_transferring_wing_once() {
        let (mut world, mut pose) = runway();
        pose.position.y += 500.;
        let mut plane = Aircraft::enter_as(&world, &mut pose, ModelKind::Da62);
        plane.enable_damage();
        plane.dynamics.angular_velocity = Vec3::new(0.15, 0.25, -0.47);
        let frame = axes(pose);
        let old_loading = plane.dynamics.loading;
        let old_spin = frame * (old_loading.inertia * plane.dynamics.angular_velocity);
        let old_center = pose.position + (frame * old_loading.center).as_dvec3();
        let old_mass = plane.dynamics.loading.mass;
        let old_velocity = plane.dynamics.velocity;
        let asset = aircraft_damage::asset_for(plane.kind());
        let intact = plane.attached();
        for (i, s) in plane.dynamics.flow_samples.iter_mut().take(8).enumerate() {
            s.origin = asset.structure[i + 1].center;
            s.lift = Vec3::Y * 45000.;
        }
        for _ in 0..45 {
            plane.solve_structure(
                pose,
                Vec3::ZERO,
                Vec3::Y * 38.,
                &GearContact::default(),
                None,
            );
            if plane.attached() != intact {
                break;
            }
        }
        let lost = intact & !plane.attached();
        assert_ne!(lost & 0x1fe, 0);
        assert!(plane.encode_checkpoint(pose, world.seed()).is_err());
        let mut scene = destruction::Scene::default();
        scene.receive(&mut world, plane.damage.as_mut().unwrap());
        let mut mass = plane.dynamics.loading.mass;
        let mut momentum = plane.dynamics.velocity * mass;
        for b in &scene.bodies {
            mass += b.shape.mass;
            momentum += b.velocity * b.shape.mass;
        }
        assert!((mass - old_mass).abs() < 0.02);
        assert!(momentum.distance(old_velocity * old_mass) < 1.);
        let mut spin = frame * (plane.dynamics.loading.inertia * plane.dynamics.angular_velocity)
            + (frame * (plane.dynamics.loading.center - old_loading.center))
                .cross((plane.dynamics.velocity - old_velocity) * plane.dynamics.loading.mass);
        for b in &scene.bodies {
            let q = b.pose.orientation;
            spin += q * (b.shape.inverse_inertia.inverse() * (q.conjugate() * b.angular))
                + (b.pose.center - old_center)
                    .as_vec3()
                    .cross((b.velocity - old_velocity) * b.shape.mass);
        }
        eprintln!(
            "airframe split spin residual {:.6} kg m²/s",
            spin.distance(old_spin)
        );
        if crate::physics::enabled() {
            assert!(spin.distance(old_spin) < 0.05);
        }
        let count = scene.bodies.len();
        let combined = plane.encode_flight(pose, &world, &scene).unwrap();
        let (copied, camera, mut replay) = Aircraft::decode_flight(&combined, &world).unwrap();
        assert_eq!(
            copied.encode_flight(camera, &world, &replay).unwrap(),
            combined
        );
        let mut second = world.clone();
        for _ in 0..12 {
            scene.advance(&mut world, pose.position, STEP, |_| Vec3::Z);
            replay.advance(&mut second, camera.position, STEP, |_| Vec3::Z);
        }
        assert_eq!(
            plane.encode_flight(pose, &world, &scene).unwrap(),
            copied.encode_flight(camera, &second, &replay).unwrap()
        );
        second.set(
            frontier_world::Cell::from_meters(camera.position.to_array()),
            frontier_world::Material::Wood,
        );
        assert!(Aircraft::decode_flight(&combined, &second).is_err());
        let mut corrupt = combined.clone();
        let last = corrupt.len() - 9;
        corrupt[last] ^= 1;
        assert!(Aircraft::decode_flight(&corrupt, &world).is_err());
        eprintln!(
            "aircraft plus {count} airborne pieces {} bytes, 12 identical post-restore steps",
            combined.len()
        );
        let bytes = plane.encode_checkpoint(pose, world.seed()).unwrap();
        let (mut restored, mut view) = Aircraft::decode_checkpoint(&bytes, world.seed()).unwrap();
        scene.receive(&mut world, restored.damage.as_mut().unwrap());
        assert_eq!(scene.bodies.len(), count);
        assert_eq!(restored.attached(), plane.attached());
        assert!(plane.advance(&mut pose, &world, FlightInput::default(), STEP));
        assert!(restored.advance(&mut view, &world, FlightInput::default(), STEP));
        assert!(pose == view);
        for i in 0..8 {
            if aircraft_damage::live(lost, i + 1) {
                let s = restored.dynamics.flow_samples[i];
                assert_eq!(
                    (s.lift, s.drag, s.moment),
                    (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO)
                );
            }
        }
        assert_eq!(restored.dynamics.velocity, plane.dynamics.velocity);
        assert_eq!(
            restored.dynamics.angular_velocity,
            plane.dynamics.angular_velocity
        );
        eprintln!(
            "DA62 loss {lost:#x}, {count} pieces, {} kg retained, {} byte airframe",
            plane.dynamics.loading.mass,
            bytes.len()
        );
    }
}

// The world stays external. A detached part may be asleep on a previously
// excavated face, so check the complete terrain and vegetation history first.
pub(crate) fn terrain_key(world: &World) -> u64 {
    let mut data = Vec::new();
    world.seed().write_field(&mut data);
    voxel_size().write_field(&mut data);
    world
        .topology_base_cells()
        .map(|n| n as u64)
        .write_field(&mut data);
    world.vegetation_enabled().write_field(&mut data);
    world.module_flora_enabled().write_field(&mut data);
    world.fbm_terrain().is_some().write_field(&mut data);
    if let Some(t) = world.fbm_terrain() {
        // Flight checkpoints can be restored outside the play archive.
        // Match its Earth revision and preserve legacy Highlands keys.
        if t.is_highlands() && frontier_world::volume_fbm::earth::enabled() {
            data.extend(b"Earth");
            t.source_version().write_field(&mut data);
        }
        let p = t.params();
        (p.recipe as u32).write_field(&mut data);
        p.horizontal_scale.write_field(&mut data);
        p.amplitude.write_field(&mut data);
        p.octaves.write_field(&mut data);
        p.roughness.write_field(&mut data);
        t.native_detail_enabled().write_field(&mut data);
        t.native_lattice_enabled().write_field(&mut data);
        t.physical_waterfalls().write_field(&mut data);
        t.dirt_runway().is_some().write_field(&mut data);
        if let Some(runway) = t.dirt_runway() {
            runway.center_m().write_field(&mut data);
            runway.height_m().write_field(&mut data);
            runway.along_x().write_field(&mut data);
        }
    }
    world.write_tree_history(&mut data);
    crate::grid_checkpoint::write_terrain_edits(&mut data, world.terrain_edits());
    fingerprint(&data)
}

const FLIGHT: &[u8; 8] = b"FVFLT001";

impl Aircraft {
    pub(crate) const FLIGHT_LIMIT: usize = 8 * 1024 * 1024;

    pub(crate) fn encode_flight(
        &self,
        camera: Camera,
        world: &World,
        scene: &destruction::Scene,
    ) -> crate::Result<Vec<u8>> {
        let plane = self.encode_checkpoint(camera, world.seed())?;
        let mut out = FLIGHT.to_vec();
        terrain_key(world).write_field(&mut out);
        (plane.len() as u32).write_field(&mut out);
        out.extend(plane);
        scene.write_scene(world, &mut out)?;
        fingerprint(&out).write_field(&mut out);
        check(out.len() <= Self::FLIGHT_LIMIT)?;
        Ok(out)
    }

    pub(crate) fn decode_flight(
        bytes: &[u8],
        world: &World,
    ) -> crate::Result<(Self, Camera, destruction::Scene)> {
        check((28..=Self::FLIGHT_LIMIT).contains(&bytes.len()))?;
        let (body, mut sum) = bytes.split_at(bytes.len() - 8);
        check(fingerprint(body) == u64::read_field(&mut sum)?)?;
        let mut src = body
            .strip_prefix(FLIGHT)
            .ok_or("Unknown flight checkpoint version")?;
        if u64::read_field(&mut src)? != terrain_key(world) {
            return Err("Flight checkpoint terrain, edits or runway differ".into());
        }
        let n = u32::read_field(&mut src)? as usize;
        let (plane, mut rest) = src
            .split_at_checked(n)
            .ok_or("Truncated flight checkpoint")?;
        let (aircraft, view) = Self::decode_checkpoint(plane, world.seed())?;
        let scene = destruction::Scene::read_scene(&mut rest, world)?;
        check(rest.is_empty())?;
        Ok((aircraft, view, scene))
    }
}
