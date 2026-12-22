//! Optional tool state. The template and bond ordering are part of the
//! version. Physical key presses are local input, never replayed on load.
use super::*;

const TOOL: &[u8; 8] = b"FVPICK01";

fn floats(out: &mut Vec<u8>, values: impl IntoIterator<Item = f32>) {
    for f in values {
        out.extend(f.to_le_bytes());
    }
}

fn pose(out: &mut Vec<u8>, p: Pose) {
    floats(out, p.position.to_array());
    floats(out, p.rotation.to_array());
}

pub(super) fn write(out: &mut Vec<u8>, m: &Mining) {
    let Some(tool) = &m.pick else { return };
    if !crate::physics::enabled() {
        return;
    }
    out.extend(TOOL);
    let state = tool.lattice.damage();
    out.extend((state.len() as u64).to_le_bytes());
    out.extend(state);
    floats(out, [m.physics_time]);
    out.push(m.recovery.is_some() as u8);
    if let Some((p, t)) = &m.recovery {
        pose(out, *p);
        floats(out, [*t]);
    }
    out.push(m.stroke.is_some() as u8);
    if let Some(s) = &m.stroke {
        cell(out, s.anchor);
        floats(out, s.basis.to_array());
        for v in [
            s.swing_axis,
            s.grip_travel,
            s.forward_travel,
            s.shoulder,
            s.motion.linear,
            s.motion.angular,
        ] {
            floats(out, v.to_array());
        }
        pose(out, s.motion.start);
        floats(out, [s.angle, s.power, s.elapsed]);
        out.push(s.follow.is_some() as u8);
        if let Some(t) = s.follow {
            floats(out, [t]);
        }
    }
}

impl Reader<'_> {
    fn scalar(&mut self) -> Result<f32> {
        let n = f32::from_le_bytes(self.bytes()?);
        if !n.is_finite() || n.abs() > 1e6 {
            return Err("Invalid saved tool motion".into());
        }
        Ok(n)
    }

    fn vector(&mut self) -> Result<Vec3> {
        Ok(Vec3::new(self.scalar()?, self.scalar()?, self.scalar()?))
    }

    fn rotation(&mut self) -> Result<Quat> {
        let q = Quat::from_xyzw(
            self.scalar()?,
            self.scalar()?,
            self.scalar()?,
            self.scalar()?,
        );
        if !q.is_normalized() {
            return Err("Invalid tool orientation".into());
        }
        Ok(q)
    }

    fn pose(&mut self) -> Result<Pose> {
        Ok(Pose {
            position: self.vector()?,
            rotation: self.rotation()?,
        })
    }

    pub(super) fn tool(&mut self, m: &mut Mining, revision: u64) -> Result<()> {
        let Some(rest) = self.0.strip_prefix(TOOL) else {
            return Ok(());
        };
        if !crate::physics::enabled() {
            return Err("Saved tool requires FRONTIER_PHYSICS_64=1".into());
        }
        self.0 = rest;
        let n = self.count(1)?;
        let mut pick = Pick::reinforced();
        if !pick.lattice.restore_damage(&self.0[..n]) {
            return Err("Invalid saved pick geometry".into());
        }
        pick.refresh_inertia();
        m.pick = Some(pick);
        self.0 = &self.0[n..];
        m.physics_time = self.scalar()?;
        if self.boolean()? {
            let p = self.pose()?;
            let elapsed = self.scalar()?;
            if !(0.0..RECOVERY_SECONDS).contains(&elapsed) {
                return Err("Invalid tool recovery".into());
            }
            m.recovery = Some((p, elapsed));
        }
        if self.boolean()? {
            let anchor = self.cell()?;
            let basis = self.rotation()?;
            let swing_axis = self.vector()?;
            let grip_travel = self.vector()?;
            let forward_travel = self.vector()?;
            let shoulder = self.vector()?;
            let linear = self.vector()?;
            let angular = self.vector()?;
            let start = self.pose()?;
            let angle = self.scalar()?;
            let power = self.scalar()?;
            let elapsed = self.scalar()?;
            let follow = if self.boolean()? {
                Some(self.scalar()?)
            } else {
                None
            };
            if !(0.0..=STROKE_LIMIT).contains(&elapsed)
                || follow.is_some_and(|t| t < 0. || t > elapsed)
                || !swing_axis.is_normalized()
            {
                return Err("Invalid saved swing".into());
            }
            m.stroke = Some(Stroke {
                anchor,
                basis,
                swing_axis,
                grip_travel,
                forward_travel,
                shoulder,
                angle,
                motion: Motion {
                    start,
                    linear,
                    angular,
                },
                power,
                elapsed,
                follow,
                grip_released: false,
                solid: HashMap::new(),
                cursor: None,
                revision,
            });
        }
        // Older repeat swings could round below zero by at most half
        // an f32 ULP at the charge threshold, before their first step.
        if (-0.25 * f32::EPSILON..0.).contains(&m.physics_time)
            && m.stroke
                .as_ref()
                .is_some_and(|s| s.elapsed == 0. && s.follow.is_none())
        {
            m.physics_time = 0.;
        }
        if !(0.0..pickaxe::STEP).contains(&m.physics_time) {
            return Err("Invalid tool time".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_swing_at_exact_charge_boundary_can_resume() {
        if !crate::physics::enabled() {
            return;
        }
        let mut world = World::new(19);
        let mut m = Mining::new(true);
        m.repeat_charge = Some(0.5);
        m.advance(&mut world, Camera::fixture(), true, 0.05);
        assert_eq!(m.stroke.as_ref().unwrap().elapsed, 0.);
        assert_eq!(m.physics_time, 0.);

        let restore = |m: &Mining| -> Result<Mining> {
            let mut bytes = Vec::new();
            write(&mut bytes, m);
            let mut restored = Mining::new(false);
            Reader(&bytes).tool(&mut restored, world.revision())?;
            Ok(restored)
        };
        assert!(restore(&m).unwrap().stroke.is_some());
        // Reproduce the old accumulator and distinguish a bad save.
        m.physics_time = 0.05 - (CHARGE_SECONDS - 0.5);
        assert!(m.physics_time < 0.);
        assert_eq!(restore(&m).unwrap().physics_time, 0.);
        m.physics_time = -0.001;
        assert!(restore(&m).is_err());
    }

    #[test]
    fn mid_swing_resume_preserves_tool_and_first_contact() {
        if !crate::physics::enabled() {
            return;
        }
        let base = World::new(19);
        let mut world = base.clone();
        let at = Cell {
            x: 50,
            y: 640,
            z: -50,
        };
        world.set(at, Material::Stone);
        let camera = Camera {
            position: center(at) - DVec3::Z * 1.2,
            pitch: 0.,
            yaw: 0.,
            roll: 0.,
            fov_y: 60.,
            far: 100.,
        };
        let mut m = Mining::new(true);
        let mut water = Interactions::default();
        let now = Instant::now();
        m.press(now);
        m.release(
            &mut world,
            camera,
            now + std::time::Duration::from_millis(650),
        );
        m.advance(&mut world, camera, true, 0.048);
        assert!(m.stroke.is_some());
        let bytes = encode(&world, &m, &mut water).unwrap();
        let (mut next, mut restored, mut wet) = load(base, false, vec![], Some(&bytes)).unwrap();
        assert_eq!(bytes, encode(&next, &restored, &mut wet).unwrap());
        for _ in 0..90 {
            m.advance(&mut world, camera, true, 1. / 120.);
            restored.advance(&mut next, camera, true, 1. / 120.);
            assert_eq!(m.impacts, restored.impacts);
            assert_eq!(m.mined, restored.mined);
            assert_eq!(
                m.pick.as_ref().unwrap().lattice.damage(),
                restored.pick.as_ref().unwrap().lattice.damage()
            );
        }
        assert!(m.impacts > 0);
        m.finish_pending(&mut world).unwrap();
        restored.finish_pending(&mut next).unwrap();
        assert!(world.terrain_edits().eq(next.terrain_edits()));
    }
}
