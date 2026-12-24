//! Select cameras in an unfamiliar seed. This runs once before creating the
//! GPU scene. The normal renderer receives only the chosen camera pose.
use super::{build, field, habitat, DVec3, IVec3, layers, SIDE};

#[derive(Clone, Copy, PartialEq)]
enum Feature {
    Gorge,
    Arch,
    Cavern,
    Summit,
    Desert,
    Meadow,
    Forest,
}

const R: i32 = (SIDE / 2) as i32;
const ORIGIN: IVec3 = IVec3::new(-R, -24, -R);

struct Survey {
    density: Vec<u32>,
    top: Vec<i32>,
}
impl Survey {
    fn index(p: IVec3) -> usize {
        (p.x + R) as usize + SIDE * (p.z + R) as usize
    }
    fn at(&self, p: IVec3) -> i32 {
        self.density[Self::index(p) + SIDE * SIDE * (p.y + 24) as usize] as i16 as i32
    }
    fn roof(&self, p: IVec3) -> i32 {
        self.top[Self::index(p)]
    }
    // Score both sides of an open view. Tall, nearby walls score well,
    // and a steep bank on just one side cannot win on its own.
    fn walls(&self, p: IVec3, side: IVec3) -> i32 {
        let wall = |d: IVec3| {
            (1..=5)
                .map(|n| (self.roof(p + n * d) - p.y).max(0) * (7 - n))
                .max()
                .unwrap()
        };
        let a = wall(side);
        let b = wall(-side);
        3 * a.min(b) + a.max(b)
    }
    // Trace a connected band of stone over the opening in a vertical
    // section. Merely finding a roof and two unrelated pillars also
    // picks isolated shelves and one-sided overhangs.
    fn bridge(&self, p: IVec3, side: IVec3, left: i32, right: i32) -> bool {
        let mut seen = [[false; 13]; 13];
        let mut stack = vec![(left, 0)];
        while let Some((x, y)) = stack.pop() {
            if x.abs() > 6 || !(0..=12).contains(&y) || p.y + y >= field::earth::top() {
                continue;
            }
            let marked = &mut seen[y as usize][(x + 6) as usize];
            if *marked {
                continue;
            }
            *marked = true;
            if self.at(p + side * x + IVec3::Y * y) < 32 {
                continue;
            }
            if x == -right && y == 0 {
                return true;
            }
            stack.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
        }
        false
    }
    fn rate(&self, p: IVec3, d: IVec3, f: Feature) -> Option<(i32, IVec3, IVec3)> {
        let side = IVec3::new(-d.z, 0, d.x);
        let top = self.roof(p);
        if f == Feature::Summit {
            if top < 6 || (1..=6).any(|n| self.roof(p - d * n) > top - n.min(3)) {
                return None;
            }
            let drop = |v: IVec3| (top - self.roof(p + v * 4)).min(9);
            let score = 9 * top + 4 * drop(-d) + 3 * drop(side).min(drop(-side));
            return Some((score, p - d * 7 - IVec3::Y, p - IVec3::Y * 2));
        }
        if self.at(p) > -64 {
            return None;
        }
        if f == Feature::Gorge {
            if top >= p.y || self.walls(p, side) < 65 {
                return None;
            }
            let mut score = 0;
            for j in -3..=5 {
                let q = p + d * j;
                if self.at(q) > -32 || self.at(q + IVec3::Y) > -10 {
                    return None;
                }
                if self.roof(q) < p.y {
                    score += self.walls(q, side);
                }
            }
            return Some((score, p - d * 3, p + d * 4 + IVec3::Y));
        }
        let ceiling = ((p.y + 1)..=top).find(|&y| self.at(p.with_y(y)) > 45)?;
        if f == Feature::Arch {
            // Require clear approaches to both sides of a roof.
            // Leave a little more space to see past the opening.
            let reach = |v: IVec3| (1..=9).take_while(|&n| self.at(p + n * v) < -24).count() as i32;
            let near = reach(-d);
            let far = reach(d);
            if near < 4 || far < 3 || near < ceiling - p.y {
                return None;
            }
            let open = |v: IVec3, n: i32| (2..=n).find(|&j| self.roof(p + v * j) < p.y);
            let thickness = open(-d, near)? + open(d, far)?;
            let distance = near.min(6.max(ceiling - p.y + 2));
            let eye = p - distance * d;
            if self.roof(eye) >= p.y || thickness > 8 {
                return None;
            }
            let pier = |v: IVec3| (1..=6).find(|&n| self.at(p + n * v) > 32);
            let left = pier(side)?;
            let right = pier(-side)?;
            if !self.bridge(p, side, left, right) {
                return None;
            }
            let score = 4 * (left + right) + 3 * p.y + 3 * (top - p.y).min(5)
                - 4 * thickness
                - 5 * (left - right).abs()
                + 2 * distance
                + 5 * far
                - 5 * (ceiling - p.y - 2).abs();
            return Some((score, eye, p));
        }
        if ceiling < p.y + 2 {
            return None;
        }
        let eye = p - d * 3;
        let mut cover = 0;
        for j in -3..=5 {
            let q = p + d * j;
            if self.at(q) > -45 {
                return None;
            }
            if self.roof(q) > p.y {
                cover += 1;
            }
        }
        if self.roof(p + d * 5) >= p.y || self.roof(eye) < p.y + 2 || cover < 5 {
            return None;
        }
        let score = cover * 8 + self.walls(p, side) + 3 * (top - p.y);
        Some((score, eye, p + 3 * d + IVec3::Y))
    }
}

pub const BEYOND: f64 = 160.;

// Arch searches only use cardinal or 45-degree horizontal lines.
// Visit every native rock cell on the line, including the two side
// neighbors where a diagonal touches a grid corner. Include vegetation when enabled.
fn open_line(
    sampler: &mut field::Sampler,
    vegetation: Option<&habitat::Audit>,
    eye: DVec3,
    aim: DVec3,
) -> bool {
    let start = (eye * 16.).as_ivec3();
    let delta = ((aim - eye) * 16.).as_ivec3();
    let step = delta.signum();
    let extra = (BEYOND * 16. / step.as_dvec3().length()).ceil() as i32;
    let mut cursor = habitat::Cursor::default();
    let mut air = |p: IVec3| {
        sampler.partial(p.to_array(), field::LAST) <= 0
            && vegetation.is_none_or(|v| v.lookup(p, sampler, &mut cursor).is_none())
    };
    (0..=delta.abs().max_element() + extra).all(|i| {
        let p = start + step * i;
        air(p)
            && (step.x == 0
                || step.z == 0
                || (air(p + IVec3::X * step.x) && air(p + IVec3::Z * step.z)))
    })
}

// Estimate the exposed surface only to rank search neighborhoods. Confirm a
// cluster using the same root selection and plant models as the native audit.
fn plant_view(map: &Survey, v: &habitat::Audit, f: Feature) -> Option<(DVec3, DVec3)> {
    let mut neighborhoods = Vec::new();
    for z in (-96..=96).step_by(2) {
        for x in (-96..=96).step_by(2) {
            let q = IVec3::new(x, 0, z);
            let q = q.with_y(map.roof(q));
            if !(-2..=3).contains(&q.y) {
                continue;
            }
            let a = map.at(q);
            let b = map.at(q + IVec3::Y);
            if a <= 0 || b >= 0 {
                continue;
            }
            let root = q * 1024 + IVec3::Y * (1024 * a / (a - b));
            if !(-1152..=3000).contains(&root.y) {
                continue;
            }
            let wet = v.rainfall(root);
            if (wet < -0.20) != (f == Feature::Desert) {
                continue;
            }
            let roughness = [IVec3::X, -IVec3::X, IVec3::Z, -IVec3::Z]
                .map(|d| (map.roof(q + d) - q.y).abs().min(3))
                .iter()
                .sum::<i32>();
            let (rain, height) = match f {
                Feature::Forest => (wet, 1600),
                Feature::Desert => (-wet, 0),
                _ => (-(wet - 0.02).abs(), 640),
            };
            let score = (rain * 160.) as i32 - roughness * 14 - (root.y - height).abs() / 64;
            neighborhoods.push((score, root));
        }
    }
    neighborhoods.sort_by_key(|n| std::cmp::Reverse(n.0));
    let mut sampler = field::Sampler::new(v.recipe);
    let mut shots = Vec::new();
    for (_, p) in neighborhoods.into_iter().take(48) {
        let base = v.site_key(p);
        let mut patch = Vec::new();
        for dx in -2..=2 {
            for dz in -2..=2 {
                for dy in -1..=1 {
                    if let Some(site) = v.site(base + IVec3::new(dx, dy, dz), &mut sampler) {
                        patch.push(site);
                    }
                }
            }
        }
        let wanted = |s: &&habitat::Site| match f {
            Feature::Forest => s.is_tree(),
            Feature::Desert => s.is_desert(),
            _ => s.is_flower(),
        };
        let count = patch.iter().filter(wanted).count() as i32;
        let trees = patch.iter().filter(|s| s.is_tree()).count() as i32;
        for s in patch.iter().filter(wanted) {
            let mut score = 16 * count - (s.root - p).abs().element_sum() / 64;
            if f == Feature::Meadow {
                score += 7 * patch.iter().filter(|s| s.is_heath()).count() as i32 - trees * 2;
            }
            shots.push((score, s.root, s.height_m(v.atlas)));
        }
    }
    shots.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (_, root, h) in shots.into_iter().take(64) {
        // Frame the full crown in the 60-degree vertical field of view.
        // Allow extra space above the subject for landscape and sky.
        let (range, height, target) = match f {
            Feature::Forest => (22f64.max(1.8 * h), 8., 0.53 * h),
            Feature::Desert => (7f64.max(1.55 * h), 1.60 + 0.2 * h, 0.55 * h),
            _ => (3.5, 1.15, 0.6),
        };
        let subject = root.as_dvec3() / 16.;
        let aim = subject + DVec3::Y * target;
        let q = root >> 10u32;
        let mut dirs = [
            IVec3::X,
            IVec3::Z,
            IVec3::X + IVec3::Z,
            IVec3::X - IVec3::Z,
            -IVec3::X,
            -IVec3::Z,
            -IVec3::X - IVec3::Z,
            IVec3::Z - IVec3::X,
        ];
        dirs.sort_by_key(|&d| map.roof(q + d * 2) + map.roof(q + d * 4));
        for d in dirs {
            let eye = subject + DVec3::Y * height - d.as_dvec3().normalize() * range;
            let mut cursor = habitat::Cursor::default();
            let steps = (range * 16.).ceil() as i32;
            if (0..steps * 4 / 5).all(|i| {
                let p = (eye.lerp(aim, i as f64 / steps as f64) * 16.)
                    .floor()
                    .as_ivec3();
                sampler.partial(p.to_array(), field::LAST) <= 0
                    && v.lookup(p, &mut sampler, &mut cursor).is_none()
            }) {
                return Some((eye, aim));
            }
        }
    }
    None
}

pub fn find(name: &str, seed: u32, atlas: Option<&[u32]>) -> Result<(DVec3, DVec3), String> {
    let feature = match name {
        "forest" => Feature::Forest,
        "meadow" => Feature::Meadow,
        "desert" => Feature::Desert,
        "arch" => Feature::Arch,
        "summit" => Feature::Summit,
        "gorge" => Feature::Gorge,
        "cavern" => Feature::Cavern,
        _ => {
            return Err(
                "choose --find arch, summit, gorge, cavern, forest, meadow or desert".into(),
            )
        }
    };
    let recipe = field::Recipe {
        seed,
        oblique: true,
        wild: true,
        highlands: true,
    };
    // Use the same supported controls as the viewer. The top index
    // is only a camera-search aid and never goes to the GPU.
    let mut map = Survey {
        density: build(ORIGIN, recipe, false, None).density,
        top: vec![-24; SIDE * SIDE],
    };
    for y in -2..field::earth::top() {
        for (i, &v) in map.density[(y + 24) as usize * SIDE * SIDE..]
            .iter()
            .take(SIDE * SIDE)
            .enumerate()
        {
            if v as i16 > 0 {
                map.top[i] = y;
            }
        }
    }
    let vegetation = atlas.map(|atlas| habitat::Audit {
        recipe,
        origin: ORIGIN,
        atlas,
        climate: &map.density[SIDE * SIDE * layers()..],
    });
    if matches!(feature, Feature::Desert | Feature::Meadow | Feature::Forest) {
        return plant_view(
            &map,
            vegetation.as_ref().ok_or("habitat searches need --trees")?,
            feature,
        )
        .ok_or_else(|| format!("no clear {name} view found on seed {seed}"));
    }
    let mut choices = Vec::new();
    // Leave room for the longest scan and the walls on either side.
    for z in -96..=96 {
        for x in -96..=96 {
            let column = IVec3::new(x, 0, z);
            let roof = map.roof(column);
            let heights = match feature {
                Feature::Gorge => -1..=-1,
                Feature::Summit => roof..=roof,
                _ => -1..=roof - 1,
            };
            for y in heights {
                let p = column.with_y(y);
                for d in [IVec3::X, IVec3::Z, IVec3::X + IVec3::Z, IVec3::X - IVec3::Z] {
                    for dir in [d, -d] {
                        if let Some(candidate) = map.rate(p, dir, feature) {
                            choices.push(candidate);
                        }
                    }
                }
            }
        }
    }
    choices.sort_by_key(|c| std::cmp::Reverse(c.0));
    let mut sampler = field::Sampler::new(recipe);
    for (_, a, b) in choices.into_iter().take(512) {
        let eye = a.as_dvec3() * 64.;
        let aim = b.as_dvec3() * 64.;
        let dir = (aim - eye).normalize();
        let steps = if feature == Feature::Arch {
            ((aim - eye).length() / 4.).ceil() as i32 + 46
        } else {
            48
        };
        let clear = (0..=steps).all(|i| {
            let point = eye + dir * (i as f64 * 4.);
            let d = sampler.partial((point * 16.).floor().as_ivec3().to_array(), field::LAST);
            d < if i < 6 { -48000 } else { -5000 }
        });
        let mut cursor = habitat::Cursor::default();
        if clear
            && vegetation.as_ref().is_none_or(|v| {
                v.lookup((eye * 16.).as_ivec3(), &mut sampler, &mut cursor)
                    .is_none()
            })
            && (feature != Feature::Arch || open_line(&mut sampler, vegetation.as_ref(), eye, aim))
        {
            return Ok((eye, aim));
        }
    }
    Err(format!("no clear {name} view found on seed {seed}"))
}

#[test]
fn two_pillars_require_a_continuous_span() {
    let p = IVec3::new(0, -1, 0);
    let mut map = Survey {
        density: vec![0; super::layers() * SIDE * SIDE],
        top: vec![],
    };
    for x in -2i32..=2 {
        for y in -1..=1 {
            if x.abs() == 2 || y == 1 {
                map.density[Survey::index(p + IVec3::X * x) + SIDE * SIDE * ((y + 24) as usize)] =
                    80;
            }
        }
    }
    assert!(map.bridge(p, IVec3::X, 2, 2));
    map.density[Survey::index(p) + 25 * SIDE * SIDE] = 0;
    assert!(!map.bridge(p, IVec3::X, 2, 2));
}
