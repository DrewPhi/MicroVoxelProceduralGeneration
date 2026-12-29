//! Flat waypoint tunnels with native-cell clearance and guarded turns.
use super::*;

fn horizontal(p: Cell) -> V {
    V::new(p.x as f64, 0., p.z as f64)
}

/// A route of floor vertices for the body origin. Each straight run
/// includes room beyond its end for the muzzle. At heading changes the
/// tool must clear a turning chamber fitting the whole rig including
/// the tail. Leave space around the vertices for a short-reach digger.
/// The caller supplies the route. This planner does not reroute, dig
/// grades, or extend the tool to make an impossible turn succeed.
pub struct TunnelPath {
    points: Vec<Cell>,
    index: usize,
    speed: f64,
    fit: Fit,
    pitch: f64,
    limbs: usize,
    tool: Excavator,
    turning: bool,
    // Distances along this segment in cells. Cleared is the last safe
    // body centre. Pending is the end of the next tested half-cell.
    cleared: f64,
    pending: f64,
    targets: Vec<Cell>,
    digging_paw: Option<usize>,
    revision: Option<u64>,
    halt: Option<&'static str>,
    cue: &'static str,
}

impl TunnelPath {
    pub fn new(
        rig: &Rig,
        points: &[Cell],
        speed: f64,
        tool: Excavator,
    ) -> Result<Self, &'static str> {
        if points.len() < 2
            || points.windows(2).any(|w| w[0] == w[1] || w[0].y != w[1].y)
            || points.iter().any(|p| {
                [p.x, p.y, p.z]
                    .into_iter()
                    .any(|c| c.unsigned_abs() >= 1 << 48)
            })
            || !speed.is_finite()
            || speed <= 0.
        {
            return Err(
                "expected distinct consecutive floor vertices on one level and positive speed",
            );
        }
        let fit = Fit::new(rig)?;
        // Bound a single probe independently of route length.
        if fit.rear.max(fit.nose) > 64. * rig.pitch {
            return Err("unsupported turning envelope");
        }
        Ok(Self {
            points: points.to_vec(),
            index: 0,
            speed,
            fit,
            pitch: rig.pitch,
            limbs: rig.limbs.len(),
            tool,
            turning: true,
            cleared: 0.,
            pending: 0.,
            targets: vec![],
            digging_paw: None,
            revision: None,
            halt: None,
            cue: "Approach",
        })
    }
    pub fn cue(&self) -> &'static str {
        self.cue
    }
    pub fn finished(&self) -> bool {
        self.index + 1 == self.points.len()
    }
    /// Index of the most recently reached waypoint.
    pub fn waypoint(&self) -> usize {
        self.index
    }
    pub fn opening_cells(&self) -> [i64; 2] {
        [self.fit.half_width * 2, self.fit.height]
    }
    pub fn turn_radius_cells(&self) -> f64 {
        (self.fit.rear.max(self.fit.nose) / self.pitch).hypot(self.fit.half_width as f64) + 0.5
    }

    // Rasterize the swept rectangle or circular chamber. For oblique
    // runs include any native square intersecting the swept rectangle.
    // Axis bounds plus the two local-axis projections are the four SAT
    // axes. Half-open boundaries avoid widening grid-aligned galleries.
    fn probe(&mut self, world: &World, front: V, whole: bool) {
        self.digging_paw = None;
        let start = self.points[self.index];
        let side = front.cross(V::Y);
        let width = self.fit.half_width as f64;
        let radius = self.turn_radius_cells();
        let nose = self.fit.nose / self.pitch;
        let min = self.cleared
            + if whole {
                -self.fit.rear / self.pitch
            } else {
                nose
            };
        let max = self.pending + nose;
        let (mid, half) = if self.turning {
            (V::ZERO, V::splat(radius))
        } else {
            (
                front * (0.5 * (max + min)),
                front.abs() * (0.5 * (max - min)) + side.abs() * width,
            )
        };
        let pad = 0.5 * front.abs().element_sum();
        let x0 = (mid.x - half.x).floor() as i64;
        let x1 = (mid.x + half.x).ceil() as i64;
        let z0 = (mid.z - half.z).floor() as i64;
        let z1 = (mid.z + half.z).ceil() as i64;
        for x in x0..x1 {
            for z in z0..z1 {
                let p = V::new(x as f64 + 0.5, 0., z as f64 + 0.5);
                if self.turning {
                    if (p.abs() - V::splat(0.5)).max(V::ZERO).length_squared() >= radius * radius {
                        continue;
                    }
                } else if p.dot(front) + pad <= min
                    || p.dot(front) - pad >= max
                    || p.dot(side).abs() >= width + pad
                {
                    continue;
                }
                let mut cell = Cell {
                    x: start.x + x,
                    y: start.y - 1,
                    z: start.z + z,
                };
                if !world.material(cell).is_blocking() {
                    self.halt = Some("No floor");
                    return;
                }
                for _ in 0..self.fit.height {
                    cell.y += 1;
                    let m = world.material(cell);
                    if m == Material::Air {
                        continue;
                    }
                    if self.tool.resistance_at(world, cell, m).is_none() {
                        self.halt = Some("Blocked");
                        return;
                    }
                    self.targets.push(cell);
                }
            }
        }
        // Clear the near columns on each paw's side before reaching
        // outward. Alternating on each symmetric column repeatedly
        // unloads the leg that just caught the body's forward momentum.
        let center = horizontal(start) + front * self.cleared;
        let offset = |c: Cell| horizontal(c) + V::new(0.5, 0., 0.5) - center;
        let paw = |c| offset(c).dot(side) < 0.;
        let distance = |c| offset(c).length_squared();
        self.targets.sort_unstable_by(|a, b| {
            paw(*a)
                .cmp(&paw(*b))
                .then_with(|| distance(*b).total_cmp(&distance(*a)))
                .then(a.x.cmp(&b.x))
                .then(a.z.cmp(&b.z))
                .then(a.y.cmp(&b.y))
        });
    }

    fn dig(
        &mut self,
        world: &mut World,
        a: &mut Animal,
        mut drive: Drive,
        front: V,
    ) -> Option<(Cell, Material)> {
        let c = *self.targets.last()?;
        let center = V::from_array(c.center_m());
        let offset = center - a.body().at;
        // Keep the chosen paw stable while the torso rocks under load.
        let base = horizontal(self.points[self.index]) * self.pitch;
        let leg = self.fit.fore[usize::from((center - base).dot(front.cross(V::Y)) < 0.)];
        // Brake on the existing supports and return the other forepaw
        // to the ground before unloading this one. A positive normal
        // reaction alone can also occur in the middle of a hard landing.
        // A long sequence of cuts on one side can tip the torso over
        // its remaining supports. Project lateral drift over the time
        // it takes to plant the paw and interrupt the reach early.
        let up = a.body().orientation * V::Y;
        let horizon = a.rig().swing_seconds;
        let head = a.body().at + up * a.rig().clearance;
        let velocity = a.velocity() + a.spin().cross(head - a.body().at);
        let drift = (head - a.body().at + velocity * horizon).dot(front.cross(V::Y));
        if drift.abs() > self.pitch * 0.6 {
            self.digging_paw = None;
        }
        if self.digging_paw != Some(leg) {
            if a.velocity().length() > 0.065
                || a.spin().length() > 0.8
                || a.feet().iter().any(|f| !f.grounded || f.swinging())
            {
                self.cue = "Brace";
                drive.velocity = V::ZERO;
                a.step(world, drive);
                return None;
            }
            self.digging_paw = Some(leg);
        }
        let inward = (center - a.feet()[leg].at).with_y(0.);
        let aim = center - inward * (0.49 * self.pitch / inward.abs().max_element().max(1e-9));
        drive.gaze = drive.gaze.lerp(offset.normalize_or_zero(), 0.5);
        if !a.step_reaching(world, drive, leg, aim) {
            self.cue = "Brace";
            return None;
        }
        self.cue = "Dig";
        match self.tool.rake(world, a, leg, aim) {
            Dig::Removed(c, m) => {
                self.targets.pop();
                self.revision = Some(world.revision());
                return Some((c, m));
            }
            Dig::Occluded(hit) => {
                // Only retarget obstructions already authorized by this
                // exact probe. Never remove a side wall or a floor.
                if let Some(i) = self.targets.iter().position(|&x| x == hit) {
                    let last = self.targets.len() - 1;
                    self.targets.swap(i, last);
                }
                self.cue = "Occluded";
            }
            Dig::TooFar => self.cue = "Reach",
            Dig::Unbraced => self.cue = "Brace",
            Dig::Hard(_) => self.cue = "Blocked",
            Dig::Empty => self.revision = None,
            _ => {}
        }
        None
    }

    /// One physics tick, returning at most one authoritative excavation.
    /// The animal should start above the first vertex. External edits
    /// invalidate both the whole local footprint and all partial work.
    pub fn step(&mut self, world: &mut World, a: &mut Animal) -> Option<(Cell, Material)> {
        let s = self.pitch;
        let current = (a.body().orientation * V::X)
            .with_y(0.)
            .try_normalize()
            .unwrap_or(V::X);
        let mut drive = Drive {
            heading: (-current.z).atan2(current.x),
            gaze: current,
            ..Drive::default()
        };
        if self.finished()
            || a.feet().len() != self.limbs
            || a.rig().pitch != s
            || world.grid().size_m() != s
        {
            self.cue = if self.finished() {
                "Through"
            } else {
                "Wrong rig or scale"
            };
            a.step(world, drive);
            return None;
        }
        let origin = horizontal(self.points[self.index]);
        let line = horizontal(self.points[self.index + 1]) - origin;
        let length = line.length();
        let front = line / length;
        let side = front.cross(V::Y);
        let p = a.body().at.with_y(0.) / s - origin;
        let along = p.dot(front);
        let turn = current.cross(front).y.atan2(current.dot(front));
        if self.turning
            && self.halt.is_none()
            && self.targets.is_empty()
            && turn.abs() < 0.055
            && a.spin().y.abs() < 0.8
        {
            self.turning = false;
            self.revision = None;
        }
        if self.revision != Some(world.revision()) {
            self.revision = Some(world.revision());
            self.targets.clear();
            self.halt = None;
            self.tool.progress = None;
            self.cleared = if self.turning {
                0.
            } else {
                along.clamp(0., length)
            };
            self.pending = self.cleared;
            self.probe(world, front, true);
        } else if !self.turning && self.halt.is_none() && self.targets.is_empty() {
            self.cleared = self.pending;
            // Accelerate only into checked volume. Bounded lookahead and
            // a half-cell step avoid allocating or scanning the whole route.
            if self.cleared < length && self.cleared - along < 1. + self.speed * 0.25 / s {
                self.pending = (self.cleared + 0.5).min(length);
                self.probe(world, front, false);
                if self.targets.is_empty() && self.halt.is_none() {
                    self.cleared = self.pending;
                }
            }
        }
        let gap = self.cleared - along;
        let lateral = p.dot(side);
        if !self.turning {
            // Hold the tunnel's axis even while an off-centre reach
            // is loading the opposite legs. Following the instantaneous
            // yaw here would accumulate drift into a side wall.
            drive.heading = (-front.z).atan2(front.x);
            drive.gaze = front - side * (0.32 * lateral).clamp(-0.55, 0.55);
        }
        // A new approach, turn or pause ends the previous reach. Even if
        // the same paw is needed next, brake and check its supports again.
        if self.halt.is_some() || self.targets.is_empty() || (!self.turning && gap >= 0.18) {
            self.digging_paw = None;
        }
        if let Some(reason) = self.halt {
            self.cue = reason;
        } else if !self.targets.is_empty() && (self.turning || gap < 0.18) {
            if self.turning {
                return self.dig(world, a, drive, current);
            }
            if lateral.abs() > 0.55 || turn.abs() > 0.15 || gap < -0.6 {
                self.cue = "Brace";
                self.digging_paw = None;
                drive.velocity = (front * gap - side * lateral).clamp_length_max(0.8) * (s * 4.);
            } else {
                drive.velocity = -side * (lateral * s * 3.);
                return self.dig(world, a, drive, front);
            }
        } else if self.turning {
            self.cue = "Turn";
            drive.heading += turn.clamp(-0.16, 0.16);
            drive.gaze = front;
            drive.velocity = (-p * (s * 3.)).clamp_length_max(0.15);
        } else if self.cleared >= length
            && (line - p).length() < 0.28
            && a.velocity().length() < 0.06
        {
            self.index += 1;
            self.revision = None;
            self.turning = true;
            self.cue = if self.finished() { "Through" } else { "Turn" };
        } else {
            self.cue = "Advance";
            // Brake before the leading edge. At full speed the leg's
            // velocity response needs several ticks of supported stance.
            drive.velocity = front * (gap * s * 4.).clamp(-self.speed, self.speed)
                - side * (lateral * s * 3.).clamp(-0.2, 0.2);
        }
        a.step(world, drive);
        None
    }
}

fn at(x: i64, z: i64) -> Cell {
    Cell { x, y: 0, z }
}

/// The lab's two banks, native roof, partially filled turning chamber
/// and oblique exit. All above-ground cells are in bank for cutaways.
pub struct BentBurrow {
    pub world: World,
    pub animal: Animal,
    pub path: TunnelPath,
    pub bank: Vec<(Cell, Material)>,
}
impl BentBurrow {
    pub fn new(seed: u32) -> Self {
        let r = meerkat::rig(seed);
        let s = r.pitch;
        let tool = Excavator::new(5.5 * s, s.powi(3) / TICK).unwrap();
        // Two intact banks, a partly obstructed turning chamber below
        // one roof, and an oblique exit.
        let path = TunnelPath::new(
            &r,
            &[at(0, 0), at(32, 0), at(32, 38), at(14, 56)],
            0.53,
            tool,
        )
        .unwrap();
        let mut w = World::empty(seed as u64);
        w.set_batch(
            (-20..68).flat_map(|x| (-20..76).map(move |z| (Cell { x, y: -1, z }, Material::Sand))),
        );
        let mut bank: Vec<_> = (13..16)
            .flat_map(|d| {
                (-10..10).flat_map(move |u| {
                    (0..12).flat_map(move |y| {
                        [
                            (Cell { x: d, y, z: u }, Material::Sand),
                            (
                                Cell {
                                    x: 32 + u,
                                    y,
                                    z: d + 3,
                                },
                                Material::Soil,
                            ),
                        ]
                    })
                })
            })
            .collect();
        // The column is outside the first straight run and inside the
        // swept turn. A digger must clear it before rotating its tail.
        bank.extend((0..path.fit.height).map(|y| (Cell { x: 35, y, z: 3 }, Material::Snow)));
        let radius = path.turn_radius_cells() + 1.25;
        let half = path.fit.half_width + 1;
        for x in 16..48 {
            for z in -16..16 {
                if (x < 32 && (-half..half).contains(&z))
                    || (z >= 0 && (-half..half).contains(&(x - 32)))
                    || (x as f64 - 31.5).hypot(z as f64 + 0.5) <= radius
                {
                    continue;
                }
                bank.extend((0..12).map(|y| (Cell { x, y, z }, Material::Stone)));
            }
        }
        bank.extend(
            (13..48).flat_map(|x| (-16..20).map(move |z| (Cell { x, y: 12, z }, Material::Stone))),
        );
        let a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
        w.set_batch(bank.iter().copied());
        Self {
            world: w,
            animal: a,
            path,
            bank,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route() -> (World, Animal, TunnelPath) {
        let b = BentBurrow::new(68);
        (b.world, b.animal, b.path)
    }

    fn traverse(rebuild: bool) {
        let (mut w, mut a, mut path) = route();
        let [width, height] = path.opening_cells();
        let mut changed = [0_i64; 3];
        let mut rebuilt = !rebuild;
        let mut turned = false;
        let mut crossed = false;
        let s = a.rig().pitch;
        for tick in 0..6900 {
            let rev = w.revision();
            let removed = path.step(&mut w, &mut a);
            assert_eq!(w.revision() - rev, u64::from(removed.is_some()));
            turned |= path.cue() == "Turn";
            crossed |= a.body().at.z > 24. * s && (a.body().at.x - 32. * s).abs() < s;
            if let Some((c, m)) = removed {
                assert!((0..height).contains(&c.y));
                assert_eq!(w.material(c), Material::Air);
                assert_eq!(w.material(Cell { y: -1, ..c }), Material::Sand);
                let in_width = -width / 2..width / 2;
                if m == Material::Sand {
                    assert!((13..16).contains(&c.x) && in_width.contains(&c.z));
                    changed[0] += 1;
                } else if m == Material::Snow {
                    assert_eq!((c.x, c.z), (35, 3));
                    assert_eq!(path.waypoint(), 1);
                    changed[2] += 1;
                } else {
                    assert_eq!(m, Material::Soil);
                    assert!((16..19).contains(&c.z) && in_width.contains(&(c.x - 32)));
                    changed[1] += 1;
                    if !rebuilt {
                        w.set(c, Material::Wood);
                        for _ in 0..96 {
                            assert!(path.step(&mut w, &mut a).is_none());
                        }
                        assert_eq!(path.cue(), "Blocked");
                        assert_eq!(w.material(c), Material::Wood);
                        assert!(a.body().at.z < 16. * s);
                        w.set(c, Material::Air);
                        rebuilt = true;
                    }
                }
            }
            if tick % 8 == 0 {
                for (part, p) in a.rig().parts().zip(a.poses()) {
                    for b in &part.cells {
                        let c = Cell::from_meters(p.point(b.center).to_array());
                        if c.y >= 0 {
                            assert!(!w.material(c).is_blocking(),
                                "tick {tick} {} in {c:?}, cue {} wp {} pose {:.3?} current {:?} removed {changed:?}",
                                part.name,path.cue(),path.waypoint(),a.body(),path.targets.last());
                        }
                    }
                }
            }
            if path.finished() {
                break;
            }
        }
        assert!(
            path.finished() && rebuilt && turned && crossed,
            "leg {} cue {} pose {:?} removed {changed:?} target {:?} safe {:.3} pending {:.3}",
            path.waypoint(),
            path.cue(),
            a.body(),
            path.targets.last(),
            path.cleared,
            path.pending
        );
        assert_eq!(changed, [3 * width * height, 3 * width * height, height]);
        assert_eq!(w.material(Cell { x: 35, y: 12, z: 3 }), Material::Stone);
        assert!((a.body().at.with_y(0.) / s).distance(horizontal(at(14, 56))) < 0.5);
        assert!((a.body().orientation * V::X).dot((V::Z - V::X).normalize()) > 0.97);
    }

    #[test]
    fn waypoint_excavation_turns_walks_and_respects_construction() {
        traverse(true);
    }

    #[test]
    fn uninterrupted_waypoint_route_does_not_need_an_external_pause_to_brace() {
        traverse(false);
    }

    #[test]
    fn oblique_sweep_covers_each_intersecting_cell_without_breaching_walls() {
        let (mut w, _, mut path) = route();
        path.index = 2;
        path.turning = false;
        path.pending = 20.;
        let front = (V::Z - V::X).normalize();
        let cols = (12..32)
            .map(|x| Cell { x, y: 2, z: x + 29 })
            .collect::<Vec<_>>();
        w.set_batch(cols.iter().map(|&c| (c, Material::Soil)));
        path.probe(&w, front, false);
        assert!(path.halt.is_none());
        for c in cols {
            let width = (c.x + c.z + 1 - 70).abs() as f64 / 2_f64.sqrt();
            assert_eq!(
                path.targets.contains(&c),
                width < path.fit.half_width as f64 + 0.5 * 2_f64.sqrt()
            );
        }
    }

    #[test]
    fn paths_reject_degenerate_or_sloped_runs_and_do_not_dig_over_a_pit() {
        let (mut w, mut a, mut path) = route();
        for points in [[at(0, 0); 2], [at(0, 0), Cell { y: 1, ..at(1, 1) }]] {
            assert!(
                TunnelPath::new(a.rig(), &points, 0.4, Excavator::new(0.2, 0.1).unwrap()).is_err()
            );
        }
        w.set(Cell { y: -1, ..at(10, 0) }, Material::Air);
        for _ in 0..180 {
            assert!(path.step(&mut w, &mut a).is_none());
        }
        assert_eq!(path.cue(), "No floor");
        assert!(a.body().at.x < 0.3);
    }
}
