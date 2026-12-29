use super::*;

const INTERVAL: u64 = 12;

struct Mind {
    active: bool,
    target: V,
    alarm: f64,
    escape: V,
}
checkpoint::fields!(Mind, active, target, alarm, escape);

impl Mind {
    fn notice(&mut self, delta: V, radius: f64) -> bool {
        if !self.active || !delta.is_finite() || !radius.is_finite() || radius <= 0. {
            return false;
        }
        let intensity = 1. - delta.length() / radius;
        let alarm = 0.38 + 0.62 * intensity;
        if intensity <= 0. || alarm <= self.alarm {
            return false;
        }
        self.alarm = alarm;
        self.escape = delta.try_normalize().unwrap_or(-V::X);
        true
    }
}

#[derive(Clone, Copy, Default)]
struct Neighbours {
    centre: V,
    velocity: V,
    weight: f64,
    separation: V,
    alarm: f64,
    escape: V,
}
struct Snapshot {
    index: usize,
    at: V,
    velocity: V,
    nearby: Neighbours,
}
pub(super) struct Steering {
    seed: u64,
    tick: u64,
    home: V,
    habitat: Habitat,
    minds: Vec<Mind>,
    pub(super) commands: Vec<Drive>,
    // Rebuilt from live bodies each perception tick.
    samples: Vec<Snapshot>,
}

impl Motion for Steering {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.seed.write_motion(out);
        self.tick.write_motion(out);
        self.home.write_motion(out);
        self.minds.write_motion(out);
        self.commands.write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> checkpoint::Result<()> {
        if checkpoint::take::<u64>(input)? != self.seed {
            return Err("different group seed");
        }
        self.tick.read_motion(input)?;
        self.home.read_motion(input)?;
        self.minds.read_motion(input)?;
        self.commands.read_motion(input)?;
        if self.tick >= u64::MAX / 2
            || self.minds.iter().zip(&self.commands).any(|(m, d)| {
                m.active != d.enabled
                    || !(0.0..=1.).contains(&m.alarm)
                    // Neighbour velocities after a blast can briefly dwarf
                    // cruise speed. Match the live controllers' safety limit.
                    || m.target.length() > 1e4
                    || d.velocity.length() > 1e4
            })
        {
            return Err("invalid flock state");
        }
        Ok(())
    }
}

impl Steering {
    pub(super) fn elapse_unobserved(&mut self, ticks: u64) {
        self.tick = self.tick.saturating_add(ticks).min(u64::MAX / 4);
        for m in &mut self.minds {
            m.alarm = (m.alarm - ticks as f64 * TICK / 1.7).max(0.);
        }
    }
    pub(super) fn new(seed: u64, count: usize, at: V, heading: f64, habitat: Habitat) -> Self {
        let orientation = Q::from_rotation_y(heading);
        let forward = orientation * V::X;
        let velocity = forward * habitat.cruise;
        let command = Drive {
            velocity,
            heading,
            gaze: forward,
            enabled: true,
        };
        Self {
            seed,
            tick: 0,
            home: at - orientation * V::Z * (habitat.radius * circulation(seed)),
            habitat,
            minds: (0..count)
                .map(|_| Mind {
                    active: true,
                    target: velocity,
                    alarm: 0.,
                    escape: V::ZERO,
                })
                .collect(),
            commands: vec![command; count],
            samples: Vec::with_capacity(count),
        }
    }
    pub(super) fn set_active(&mut self, index: usize, active: bool) {
        let m = &mut self.minds[index];
        if m.active != active {
            m.active = active;
            m.target = V::ZERO;
            m.alarm = 0.;
            let d = &mut self.commands[index];
            d.enabled = active;
            d.velocity = V::ZERO;
        }
    }
    pub(super) fn active(&self, index: usize) -> bool {
        self.minds[index].active
    }
    pub(super) fn fleeing(&self) -> usize {
        self.minds
            .iter()
            .filter(|m| m.active && m.alarm > 0.15)
            .count()
    }
    pub(super) fn notice(&mut self, index: usize, delta: V, radius: f64) -> bool {
        self.minds[index].notice(delta, radius)
    }
    pub(super) fn startle(
        &mut self,
        source: V,
        radius: f64,
        position: impl Fn(usize) -> V,
    ) -> Result<(), &'static str> {
        if !source.is_finite() || !radius.is_finite() || radius <= 0. {
            return Err("invalid disturbance");
        }
        for (i, m) in self.minds.iter_mut().enumerate() {
            if m.active {
                m.notice(position(i) - source, radius);
            }
        }
        Ok(())
    }

    pub(super) fn steer(
        &mut self,
        terrain: &impl Terrain,
        threat: Option<V>,
        sample: impl Fn(usize) -> (V, V),
    ) -> &[Drive] {
        let h = self.habitat;
        if self.tick % INTERVAL == 0 {
            self.samples.clear();
            for (index, m) in self.minds.iter().enumerate() {
                if m.active {
                    let (at, velocity) = sample(index);
                    self.samples.push(Snapshot {
                        index,
                        at,
                        velocity,
                        nearby: Neighbours::default(),
                    });
                }
            }
            // Sweep along X, then check exact distances in 3D. Nearby pairs
            // exchange last interval's alarm, so warnings travel at most one
            // visible social link per interval, independent of processing order.
            self.samples
                .sort_unstable_by(|a, b| a.at.x.total_cmp(&b.at.x).then(a.index.cmp(&b.index)));
            // Sight extends beyond the close formation. A separated bird
            // must still be able to see the group and close the gap.
            let range = 6.5 * h.spacing;
            for i in 0..self.samples.len() {
                let (before, rest) = self.samples.split_at_mut(i + 1);
                let a = &mut before[i];
                for b in rest {
                    let r = b.at - a.at;
                    if r.x >= range {
                        break;
                    }
                    if r.length_squared() < range * range && h.clear(terrain, a.at, r) {
                        pair(a, b, h, &self.minds, r, range);
                    }
                }
            }
            for s in &self.samples {
                let m = &mut self.minds[s.index];
                let n = s.nearby;
                m.alarm = (m.alarm - TICK * INTERVAL as f64 / 1.7).max(0.);
                if n.alarm > m.alarm {
                    m.alarm = n.alarm;
                    m.escape = n.escape;
                }
                if let Some(delta) = threat.map(|p| p - s.at) {
                    // A nearby disturbance can be sensed on both sides of a
                    // waterline. Solid cover occludes it in either medium.
                    if delta.length() < 2.45 * h.spacing
                        && clear_line(terrain, s.at, delta, Material::is_blocking)
                    {
                        m.alarm = 1.;
                        m.escape = (-delta).try_normalize().unwrap_or(-V::X);
                    }
                }
                let time = self.tick as f64 * TICK;
                let roam = h.roam(self.seed, time, s, self.home);
                let social = (n.centre * (h.cruise * 0.39 / h.spacing)
                    + (n.velocity - s.velocity * n.weight) * 0.37)
                    / n.weight.max(0.55);
                let escape = m.escape + V::Y * if h.aquatic { -0.25 } else { 0.52 };
                let mut travel = roam * (1. - 0.78 * m.alarm)
                    + social * (1. - 0.42 * m.alarm)
                    + escape * (1.45 * h.cruise * m.alarm)
                    + n.separation.clamp_length_max(1.55 * h.cruise);
                if !h.aquatic {
                    // Retain lift on an abrupt bank, even if neighbours
                    // below are steering down around a disturbance.
                    travel.y = travel.y.max(1.8 * (self.home.y - h.margin - s.at.y));
                }
                m.target = h.avoid(terrain, s, travel, m.target);
            }
        }
        for (m, d) in self.minds.iter().zip(&mut self.commands) {
            if !m.active {
                continue;
            }
            let flat = m.target.with_y(0.);
            if flat.length_squared() > 1e-6 {
                let delta = (-flat.z).atan2(flat.x) - d.heading;
                let turn = 2.35 * TICK;
                d.heading += delta.sin().atan2(delta.cos()).clamp(-turn, turn);
            }
            d.gaze = Q::from_rotation_y(d.heading) * V::X;
            // Brake through a reversal. Separately limit climb and horizontal
            // speed so an evasive turn never suppresses obstacle clearance.
            let speed = flat
                .dot(d.gaze)
                .clamp(0., h.cruise * (1.38 + m.alarm * 0.35));
            let v = d.gaze * speed + V::Y * m.target.y.clamp(-h.climb, h.climb);
            d.velocity = d.velocity.lerp(v, 14. * TICK);
        }
        self.tick += 1;
        &self.commands
    }
}

/// Preferred turn direction about +Y. Positive bends +X travel toward -Z.
pub fn circulation(seed: u64) -> f64 {
    if seed & 1 == 0 {
        1.
    } else {
        -1.
    }
}

fn pair(a: &mut Snapshot, b: &mut Snapshot, h: Habitat, minds: &[Mind], r: V, range: f64) {
    let w = (1. - r.length_squared() / (range * range)).powi(2);
    // Repel based on predicted closest approach, before the body controllers
    // have to perform a hard reversal. Resolve a head-on tie in opposite ways.
    // Wing stroke velocity reverses several times within the lookahead.
    // Do not extrapolate that instantaneous bob over a whole avoidance turn.
    let mut dv = b.velocity - a.velocity;
    if !h.aquatic {
        dv.y *= 0.2;
    }
    let t = (-dv.dot(r) / dv.length_squared().max(1e-8)).clamp(0., 0.55);
    let closest = r + dv * t;
    let axis = closest.try_normalize().unwrap_or(V::Z);
    let pressure = (1. - closest.length() / (1.32 * h.spacing)).max(0.);
    let push = axis * (pressure * 2.8 * h.cruise);
    for (n, to, velocity, avoid, other) in [
        (&mut a.nearby, r, b.velocity, -push, &minds[b.index]),
        (&mut b.nearby, -r, a.velocity, push, &minds[a.index]),
    ] {
        n.weight += w;
        n.centre += to * w;
        n.velocity += velocity * w;
        n.separation += avoid;
        let warning = other.alarm * (0.52 + 0.32 * w);
        if warning > n.alarm {
            n.alarm = warning;
            n.escape = other.escape;
        }
    }
}

// Native grid traversal, including edited obstacles. The target may be
// visible but unreachable, e.g. a splash seen from the air.
fn clear_line(terrain: &impl Terrain, at: V, delta: V, blocked: impl Fn(Material) -> bool) -> bool {
    let scale = frontier_world::voxel_size() / terrain.grid().size_m();
    frontier_world::raycast_cells(
        (at * scale).to_array(),
        delta.to_array(),
        delta.length() * scale,
        |c| {
            let m = terrain.material(c);
            blocked(m).then_some(m)
        },
    )
    .is_none()
}

impl Habitat {
    // A circulating flow with soft range keeping. Derive the tangent from
    // the animal's actual displacement. There is no clock-driven position,
    // leader transform, or destination fixed to the observer.
    fn roam(self, seed: u64, time: f64, s: &Snapshot, home: V) -> V {
        // A broad turn belongs to the local group. Independently banking
        // every member back to one preferred radius would cross flight paths.
        let centre = s.nearby.centre / s.nearby.weight.max(1.);
        let offset = (s.at + centre * 0.72 - home).with_y(0.);
        let radial = offset.try_normalize().unwrap_or(V::Z);
        let tangent = V::Y.cross(radial) * circulation(seed);
        let individual = variation(seed, s.index);
        let phase = variation(seed, 0) * 3. + time * 0.55;
        let radius = self.radius * (1. + 0.18 * phase.sin() + 0.09 * individual);
        let correction = ((radius - offset.length()) / (1.4 * self.spacing)).clamp(-2.5, 2.5);
        let speed = self.cruise * (1. + 0.07 * individual + 0.11 * (phase + individual).cos());
        let heave = self.margin * (0.5 * individual + 0.32 * (phase + individual * 2.).sin());
        (tangent + radial * correction).normalize_or_zero() * speed
            + V::Y * ((home.y + heave - s.at.y) * 1.28)
    }
    fn clear(self, terrain: &impl Terrain, at: V, delta: V) -> bool {
        clear_line(terrain, at, delta, |m| {
            m.is_blocking() || (m == Material::Water) != self.aquatic
        })
    }
    fn avoid(self, terrain: &impl Terrain, s: &Snapshot, mut v: V, previous: V) -> V {
        let floor = !self.clear(terrain, s.at, -V::Y * self.margin);
        let roof = !self.clear(terrain, s.at, V::Y * self.margin);
        v.y = match (floor, roof) {
            (true, false) => self.climb,
            (false, true) => -self.climb,
            (true, true) => 0.,
            _ => v.y.clamp(-self.climb, self.climb),
        };
        let distance = 0.55 * self.spacing + 0.72 * s.velocity.length().min(2. * self.cruise);
        let forward = v.with_y(0.).normalize_or_zero();
        let course = (v + s.velocity.with_y(0.) * 0.48).normalize_or_zero();
        if self.clear(terrain, s.at, course * distance) {
            return v;
        }
        // Choose a clear detour, retaining the side chosen previously while
        // the obstacle remains in front. In an enclosed space brake instead.
        let old = previous.with_y(0.).normalize_or_zero();
        let mut best = f64::NEG_INFINITY;
        let mut desire = V::ZERO;
        for yaw in [0.74, -0.74, 1.39, -1.39, 2.18, -2.18, std::f64::consts::PI] {
            let way = Q::from_rotation_y(yaw) * forward;
            let score = way.dot(forward) + 0.68 * way.dot(old);
            if score > best && self.clear(terrain, s.at, way * distance) {
                best = score;
                desire = way * (0.8 * self.cruise);
            }
        }
        desire.with_y(v.y)
    }
}
