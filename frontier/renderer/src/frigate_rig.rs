//! Constitution's working rig. Metres above the load waterline, bow along +Z.
//! Yard lengths follow the October 1812 refit in Tyrone Martin's notes,
//! https://ussconstitutionmuseum.org/wp-content/uploads/dlm_uploads/2020/01/closeup_martin.pdf
//! Fore lower yard uses the 1803 figure. Elevations, rake, leads and cut of
//! the cloth are reconstructions. The light-air studding sails are omitted.
use super::*;

const TAR: u32 = 0x29211b;
const HEMP: u32 = 0x93724e;
const PAINT: u32 = 0xe3d6b9;
const SPAR: u32 = 0xac7339;
const IRON: u32 = 0x302e28;
const GOLD: u32 = 0xe9ae40;
const FT: f32 = 0.3048;
const D: f32 = 1. / 16.;

#[derive(Clone, Copy)]
struct Mast {
    z: f32,
    radius: f32,
    truck: f32,
    // Lower yard, topsail, topgallant, royal.
    levels: [f32; 4],
    yards_ft: [f32; 4],
    rake: f32,
}
const MASTS: [Mast; 3] = [
    Mast {
        z: 15.,
        radius: 0.45,
        truck: 53.8,
        levels: [24., 37., 45.5, 50.9],
        yards_ft: [84., 59.5, 45., 25.],
        rake: 0.012,
    },
    Mast {
        z: -1.,
        radius: 0.50,
        truck: 5.5 + 172. * FT,
        levels: [26., 40.5, 49.7, 55.3],
        yards_ft: [94., 70.5, 46., 30.],
        rake: 0.032,
    },
    Mast {
        z: -16.,
        radius: 0.34,
        truck: 46.8,
        levels: [20., 32., 39.5, 44.],
        yards_ft: [75., 49., 34., 20.],
        rake: 0.044,
    },
];

impl Mast {
    fn at(self, y: f32) -> Vec3 {
        Vec3::new(0., y, self.z - self.rake * (y - 5.5))
    }
}

fn spar(v: &mut Model, a: Vec3, b: Vec3, r: f32, end: f32, paint: u32) {
    for k in 0..12 {
        let t = k as f32 / 12.;
        v.line(
            a.lerp(b, t),
            a.lerp(b, (k + 1) as f32 / 12.),
            r + (end - r) * t,
            paint,
        );
    }
}

fn shrouds(v: &mut Model, foot: Vec3, head: Vec3, n: i32, breadth: f32) {
    let lower = foot - Vec3::Z * breadth * 0.74;
    let upper = foot + Vec3::Z * breadth * 0.26;
    for j in 0..n {
        let chain = lower.lerp(upper, j as f32 / (n - 1) as f32);
        v.line(chain, head, 0.036, TAR);
        let eye = chain.lerp(head, 0.045);
        v.ball(chain, 0.13, IRON);
        v.ball(eye, 0.11, TAR);
        v.line(chain, eye, 0.043, HEMP);
    }
    let steps = ((head.y - foot.y) / 0.39) as usize;
    for j in 3..steps.saturating_sub(3) {
        let t = j as f32 / steps as f32;
        v.line(lower.lerp(head, t), upper.lerp(head, t), 0.026, TAR);
    }
}

fn bowsprit(z: f32) -> Vec3 {
    Vec3::new(0., 7.4 + (z - 24.) * 0.24, z)
}

pub(super) fn build(v: &mut Model) {
    let bow = bowsprit(39.);
    spar(v, bowsprit(24.), bow, 0.43, 0.34, PAINT);
    spar(
        v,
        bowsprit(36.) + Vec3::Y * 0.48,
        bowsprit(50.),
        0.20,
        0.16,
        SPAR,
    );
    spar(
        v,
        bowsprit(46.) + Vec3::X * 0.25,
        bowsprit(56.8),
        0.15,
        0.09,
        SPAR,
    );
    v.line(bow - Vec3::X * 8., bow + Vec3::X * 8., 0.17, SPAR);
    for z in [27., 30., 32., 34., 36., 38., 46., 48., 50.] {
        let r = if z < 39. { 0.45 } else { 0.23 };
        v.line(bowsprit(z), bowsprit(z + 0.16), r, TAR);
    }
    for s in [-1., 1.] {
        let dolphin = bow + Vec3::new(0.3 * s, -5., 0.);
        v.line(bow, dolphin, 0.11, TAR);
        let stem = Vec3::new(0.35 * s, 2.8, 27.);
        v.line(stem, bow, 0.062, TAR);
        v.line(stem, dolphin, 0.04, TAR);
        v.line(dolphin, bowsprit(56.8), 0.045, TAR);
        let tip = bow + Vec3::X * s * 8.;
        for z in [49., 56.8] {
            v.line(tip, bowsprit(z), 0.034, TAR);
        }
        v.line(tip, Vec3::new(5. * s, 6.6, 19.), 0.04, TAR);
        v.line(tip, MASTS[0].at(21.), 0.03, HEMP);
    }
    for (i, m) in MASTS.into_iter().enumerate() {
        let [lower, top, gallant, _] = m.levels;
        let r = m.radius;
        spar(v, m.at(5.35), m.at(lower + 3.25), r, r * 0.85, PAINT);
        // Overlapping mast heels supported by crosstrees and caps.
        for (j, y) in [lower, top, gallant].into_iter().enumerate() {
            let offset = Vec3::Z * r * if j == 0 { 1.27 } else { 0.73 };
            let high = if j == 2 {
                m.truck
            } else {
                m.levels[j + 1] + 1.85
            };
            let base = r * [0.56, 0.31, 0.18][j];
            spar(
                v,
                m.at(y) - Vec3::Y * 0.25 + offset,
                m.at(high) + offset,
                base,
                base * 0.72,
                if j == 0 { PAINT } else { SPAR },
            );
            let center = m.at(y) + Vec3::Y * 0.6;
            let reach = [2.75, 1.55, 0.72][j] * r * 2.;
            for z in [-0.46, 0.46] {
                let p = center + Vec3::Z * z;
                v.line(p - Vec3::X * reach, p + Vec3::X * reach, 0.11, TAR);
            }
            v.line(
                center + Vec3::Y * 1.2 - Vec3::Z * r,
                center + Vec3::Y * 1.2 + offset,
                0.21,
                TAR,
            );
            if j == 0 {
                // Fighting top, aft rail and diagonal knees.
                for k in -17..=17 {
                    let z = k as f32 * 0.09375;
                    let span = reach * (1. - 0.25 * (z.max(0.) / 1.6).powi(2));
                    let p = center + Vec3::Z * z;
                    v.line(p - Vec3::X * span, p + Vec3::X * span, 0.09, TAR);
                }
                let rail = center - Vec3::Z * 1.5;
                v.line(
                    rail - Vec3::X * reach + Vec3::Y,
                    rail + Vec3::X * reach + Vec3::Y,
                    0.045,
                    TAR,
                );
                for k in -3..=3 {
                    let p = rail + Vec3::X * (reach * k as f32 / 3.);
                    v.line(p, p + Vec3::Y, 0.04, TAR);
                }
            }
            for s in [-1., 1.] {
                let edge = center + Vec3::X * s * reach;
                v.line(edge, center - Vec3::Y * reach, 0.06, TAR);
                if j < 2 {
                    shrouds(
                        v,
                        edge,
                        m.at(high) + offset,
                        if j == 0 { 5 } else { 3 },
                        reach * 0.59,
                    );
                }
            }
        }
        let mut y = 8.;
        while y < lower - 1.6 {
            v.line(
                m.at(y),
                m.at(y + 0.12),
                r * (1.08 - 0.15 * (y - 5.5) / (lower - 5.5)),
                TAR,
            );
            y += 1.72;
        }
        v.line(m.at(lower - 2.2), m.at(lower + 3.4), r * 0.92, TAR);
        v.ball(m.at(m.truck) + Vec3::Z * r * 0.73, 0.16, GOLD);
        for s in [-1., 1.] {
            let x = s * [5.76, 6.12, 5.64][i];
            let chains = Vec3::new(x, 6.85, m.z);
            shrouds(
                v,
                chains,
                m.at(lower + 1.55),
                if i == 2 { 7 } else { 9 },
                4.,
            );
            for (j, level) in [top, gallant, m.truck - 1.].into_iter().enumerate() {
                let chain = chains - Vec3::Z * (3.25 + j as f32 * 0.48);
                v.line(chain, m.at(level) + Vec3::Z * 0.3, 0.042, TAR);
            }
            let rail = Vec3::new(s * 1.2, 6.6, m.z - 1.);
            for k in -2..=2 {
                let p = rail + Vec3::Z * k as f32 * 0.42;
                v.line(p, m.at(lower) + Vec3::X * s * 0.51, 0.027, HEMP);
            }
        }
        if i > 0 {
            for (j, y) in m.levels.into_iter().enumerate() {
                let other = MASTS[i - 1];
                let foot = other.at(if j == 0 {
                    7.
                } else {
                    other.levels[j - 1] - 1.4
                });
                v.line(m.at(y + 1.3), foot, 0.048, TAR);
            }
        } else {
            for (y, z) in [
                (lower + 2., 36.),
                (top + 1., 43.),
                (top + 2., 50.),
                (gallant + 1., 56.8),
            ] {
                v.line(m.at(y), bowsprit(z), 0.053, TAR);
            }
        }
    }
}

// Extrude consecutive analytic cloth samples across every separating cell
// boundary. A projected diagonal in a one-cell sheet otherwise leaves light
// leaks. Native coverage never depends on the viewer or on projected area.
fn stitch(v: &mut Model, a: glam::IVec3, b: glam::IVec3, color: u32) {
    let change = (a - b).abs();
    if change.max_element() <= 1 {
        // a was stored by the preceding sample.
        if change.x != 0 {
            if change.z != 0 {
                v.cell(a.x, b.y, b.z, color);
                v.cell(b.x, b.y, a.z, color);
                if change.y != 0 {
                    v.cell(a.x, a.y, b.z, color);
                    v.cell(b.x, a.y, a.z, color);
                }
            }
            if change.y != 0 {
                v.cell(a.x, b.y, a.z, color);
                v.cell(b.x, a.y, b.z, color);
            }
        } else if change.z != 0 && change.y != 0 {
            v.cell(a.x, b.y, a.z, color);
            v.cell(a.x, a.y, b.z, color);
        }
        v.cell(b.x, b.y, b.z, color);
        return;
    }
    let lo = a.min(b);
    let hi = a.max(b);
    for z in lo.z..=hi.z {
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                v.cell(x, y, z, color);
            }
        }
    }
}

struct Sheet {
    head: [Vec3; 2],
    foot: [Vec3; 2],
    normal: Vec3,
    group: usize,
    seed: usize,
}

impl Sheet {
    fn draw(&self, v: &mut Model, rig: &Rig) {
        let [a, b] = self.head;
        let [c, d] = self.foot;
        let w = a.distance(b).max(c.distance(d));
        let h = a.distance(c).max(b.distance(d));
        if w < D || h < D {
            return;
        }
        let nx = (w / D).ceil() as usize;
        let ny = (h / D).ceil() as usize;
        let load = rig.load[self.group].clamp(-1., 1.);
        let damage = rig.damage[self.group].clamp(0., 1.);
        let draft = h.min(w) * 0.175 * load;
        let motion = rig.wind.length().min(8.) * 0.011 * (1. - load.abs() * 0.9);
        // Canvas made up in vertical cloths. The seam bands follow fabric
        // coordinates through yaw, reefing and changes in wind pressure.
        let strips = (w / 0.62).round().max(1.);
        let columns: Vec<_> = (0..=nx)
            .map(|i| {
                let u = i as f32 / nx as f32;
                let panel = (u * strips + 0.5).floor() as usize;
                let seam = (u * strips + 0.5).fract() < 0.075;
                let loss = ((panel * 19 + self.seed * 7) % 8) as u32 + u32::from(seam) * 19;
                (u, 4. * u * (1. - u), loss)
            })
            .collect();
        let mut previous: Vec<Option<glam::IVec3>> = vec![None; nx + 1];
        for j in 0..=ny {
            let t = j as f32 / ny as f32;
            let start = a.lerp(c, t);
            let end = b.lerp(d, t);
            let round = 4. * t * (1. - t);
            let flutter = (rig.time * 5.5 + t * h * 1.85 + self.seed as f32).sin() * motion;
            let camber = self.normal * (draft * round + flutter * round)
                + Vec3::Y * (t * t * 0.063 * h.min(w).min(12.));
            let reef = self.group < 3
                && h > 5.
                && [0.2, 0.34, 0.48]
                    .iter()
                    .any(|&level| (t - level).abs() * h < 0.058);
            let shade = (19. * (1. - round) + 6. * t) as u32;
            let edge = j == 0 || j == ny;
            let mut left = None;
            // A persistent tear opens from a leech as the corresponding
            // aerodynamic area is lost. Vary the torn edge by cloth row.
            let fray = if damage > 0. {
                (0.065 * (t * 41.).sin() + 0.035 * (t * 103.).sin()) * damage.min(1. - damage)
            } else {
                0.
            };
            for (i, &(u, curve, loss)) in columns.iter().enumerate() {
                let remove = if self.seed % 2 == 0 { u } else { 1. - u };
                if damage > 0. && remove < damage + fray {
                    left = None;
                    previous[i] = None;
                    continue;
                }
                let p = start.lerp(end, u) + camber * curve;
                let q = (p * 16.).floor().as_ivec3();
                let color = if edge || i == 0 || i == nx {
                    0xac956e
                } else if reef {
                    if i % 11 == 0 {
                        0x826c53
                    } else {
                        0xb8a47d
                    }
                } else {
                    0xfff4d9 - (shade + loss) * 0x010101
                };
                if let Some(l) = left {
                    stitch(v, l, q, color);
                } else {
                    v.cell(q.x, q.y, q.z, color);
                }
                if let Some(last) = previous[i] {
                    if last != q && (last - q).abs().element_sum() > 1 {
                        stitch(v, last, q, color);
                    }
                }
                previous[i] = Some(q);
                left = Some(q);
            }
        }
    }
}

fn axes(trim: f32) -> (Vec3, Vec3) {
    let (s, c) = trim.sin_cos();
    (Vec3::new(c, 0., -s), Vec3::new(s, 0., c))
}

// Topsails first. The mizzen lower yard (crossjack) holds the feet of
// the mizzen topsail but carries no course in this sail plan.
fn sets(i: usize, area: f32) -> [f32; 4] {
    let ranges = if i == 2 {
        [0., 0.65, 0.90, 1.]
    } else {
        [0.40, 0.82, 0.95, 1.]
    };
    let part = |a: f32, b: f32| ((area - a) / (b - a)).clamp(0., 1.);
    [
        if i == 2 {
            0.
        } else {
            part(ranges[0], ranges[1])
        },
        part(0., ranges[if i == 2 { 1 } else { 0 }]),
        part(ranges[1], ranges[2]),
        part(ranges[2], ranges[3]),
    ]
}

// Horizontal yards and gaskets are thick compared to a native cell.
// Solve the radial cross section once per (x,z) column, avoiding repeated
// overlapping sphere writes along the tapered shaft.
fn yard(v: &mut Model, start: Vec3, dir: Vec3, len: f32, radius: f32, bundle: bool) {
    let a = start * 16. - Vec3::splat(0.5);
    let length = len * 16.;
    let r = (radius * 16.).max(0.88);
    let swap = dir.z.abs() > dir.x.abs();
    let (ax, az, dx, dz) = if swap {
        (a.z, a.x, dir.z, dir.x)
    } else {
        (a.x, a.z, dir.x, dir.z)
    };
    let end = ax + dx * length;
    let knots = (len * 0.88).ceil() / length;
    let extent = (r / dx).abs();
    for x in (ax.min(end) - r).ceil() as i32..=(ax.max(end) + r).floor() as i32 {
        let u = x as f32 - ax;
        let center = az + u * (dz / dx);
        for z in (center - extent).ceil() as i32..=(center + extent).floor() as i32 {
            let w = z as f32 - az;
            let t = (u * dx + w * dz).clamp(0., length);
            let (size, color) = if bundle {
                let k = (t * knots).fract();
                (
                    r * (0.84 + 0.64 * k * (1. - k)),
                    if k < 0.075 { TAR } else { 0xd6c6a5 },
                )
            } else {
                (r * (1. - 0.56 * t / length), SPAR)
            };
            let h = size.max(0.88).powi(2) - (u - t * dx).powi(2) - (w - t * dz).powi(2);
            if h >= 0. {
                let half = h.sqrt();
                let (x, z) = if swap { (z, x) } else { (x, z) };
                for y in (a.y - half).ceil() as i32..=(a.y + half).floor() as i32 {
                    v.cell(x, y, z, color);
                }
            }
        }
    }
}

fn squares(v: &mut Model, rig: &Rig, i: usize, m: Mast) {
    let (axis, normal) = axes(rig.trim[i]);
    let exposed = sets(i, rig.area[i]);
    let mut lower = m.at(9.) + Vec3::Z;
    let mut width = m.yards_ft[0] * FT * 0.41;
    for tier in 0..4 {
        let fraction = exposed[tier];
        let radius = m.yards_ft[tier] * FT * 0.0095;
        let half = m.yards_ft[tier] * FT * 0.5;
        // Courses are clewed up to a fixed lower yard. The higher yards
        // descend on their mast as the crew takes in or reefs the sail.
        let y = if tier == 0 {
            m.levels[0]
        } else {
            let housed = m.levels[tier - 1] + 2.2;
            housed + (m.levels[tier] - housed) * fraction
        };
        let center = m.at(y) + Vec3::Z * if tier == 0 { 1.12 } else { 1.32 };
        let foot = if tier == 0 {
            center.lerp(lower, fraction)
        } else {
            let span = (m.levels[tier] - m.levels[tier - 1]) * fraction;
            center.lerp(lower, (span / (center.y - lower.y)).clamp(0., 1.))
        };
        let crow = if tier == 0 { 0.91 } else { 0.93 };
        let offset = axis * (half * crow);
        let sail = Sheet {
            head: [center - offset, center + offset],
            foot: [foot - axis * width, foot + axis * width],
            normal,
            group: i,
            seed: i * 4 + tier,
        };
        if fraction > 0.001 {
            sail.draw(v, rig);
        }
        for side in [-1., 1.] {
            let dir = axis * side;
            let tip = center + dir * half;
            yard(v, center, dir, half, radius, false);
            let iron = tip - dir * 0.34;
            v.line(iron, tip, radius * 0.62, IRON);
            // Lifts to the masthead, braces led aft (forward on mizzen).
            let lift = m.at(if tier == 3 {
                m.truck
            } else {
                m.levels[tier] + 2.9
            });
            v.line(iron, lift, 0.028, HEMP);
            let brace = if i < 2 { MASTS[i + 1] } else { MASTS[1] };
            let lead = brace.at(7. + (brace.levels[tier] - 7.) * 0.72) + Vec3::X * side * 0.64;
            v.line(iron, lead, 0.032, HEMP);
            let clew = foot + dir * width;
            if tier == 0 && i != 2 {
                v.line(clew, Vec3::new(side * 5.7, 6.6, m.z - 9.), 0.042, HEMP);
                v.line(clew, Vec3::new(side * 4.9, 6.6, m.z + 7.), 0.039, HEMP);
            } else if tier > 0 {
                v.line(clew, lower + dir * width, 0.032, HEMP);
            }
            if tier < 2 {
                // Footropes and the booms for the auxiliary studding sails.
                let inner = center + dir * (half * 0.28);
                let outer = tip - dir * 0.85;
                let a = inner - Vec3::Y * 0.82 - Vec3::Z * 0.24;
                let b = outer - Vec3::Y * 0.82 - Vec3::Z * 0.24;
                v.line(a, b, 0.026, TAR);
                for k in 0..=4 {
                    v.line(
                        inner.lerp(outer, k as f32 / 4.),
                        a.lerp(b, k as f32 / 4.),
                        0.03,
                        TAR,
                    );
                }
                v.line(
                    inner + Vec3::Y * 0.32,
                    tip + dir * 0.65 + Vec3::Y * 0.32,
                    0.084,
                    SPAR,
                );
            }
            if fraction < 0.98 && !(i == 2 && tier == 0) {
                // Bundled canvas, scalloped between the yard gaskets.
                let bundle = (1. - fraction).sqrt() * (radius + 0.13);
                yard(v, center + Vec3::Y * radius, dir, half * crow, bundle, true);
            }
        }
        width = half * 0.9;
        lower = center;
    }
}

fn headsails(v: &mut Model, rig: &Rig) {
    let m = MASTS[0];
    let (sheet, normal) = axes(rig.trim[3]);
    // Each head runs along its own stay. Clews trail to leeward on
    // the working sheet. Set the inner sail before the flying jib.
    for (i, (high, z, foot)) in [(26., 36., 9.), (39., 50., 10.), (46.5, 56.8, 8.)]
        .into_iter()
        .enumerate()
    {
        let fraction = ((rig.area[3] - [0., 0.2, 0.58][i]) / [0.2, 0.38, 0.42][i]).clamp(0., 1.);
        let tack = bowsprit(z);
        let peak = tack.lerp(m.at(high), fraction);
        let clew = tack + (sheet * foot - Vec3::Y * 1.1) * fraction;
        if fraction > 0.002 {
            Sheet {
                head: [peak; 2],
                foot: [tack, clew],
                normal,
                group: 3,
                seed: 13 + i,
            }
            .draw(v, rig);
        }
        v.line(tack, peak, 0.048, TAR);
        v.line(
            clew,
            Vec3::new(4.5 * sheet.x.signum(), 6.6, 18. - 1.5 * i as f32),
            0.035,
            HEMP,
        );
        if fraction < 0.99 {
            v.line(
                tack,
                tack.lerp(m.at(high), 0.10),
                0.22 * (1. - fraction),
                0xe1d2b4,
            );
        }
    }
}

// The 1795–1818 ensign had fifteen stripes as well as fifteen stars.
// The cloth responds to local apparent flow even at anchor.
fn ensign(v: &mut Model, rig: &Rig, peak: Vec3) {
    let wind = rig.wind.with_y(0.);
    let speed = wind.length();
    let along = wind.try_normalize().unwrap_or(-Vec3::Z);
    let across = Vec3::new(along.z, 0., -along.x);
    let reach = (speed * 0.21).tanh().max(0.12);
    let height = 3.75;
    let width = 6.5;
    let mut prev: Option<Vec3> = None;
    for i in 0..=180 {
        let u = i as f32 / 180.;
        let wave = (u * 10. - rig.time * 4.5).sin() + 0.27 * (u * 22. - rig.time * 8.1).sin();
        let top = peak + along * (width * reach * u) + across * (wave * u * 0.37 * reach)
            - Vec3::Y * (u * (0.5 + (1. - reach) * width) + wave * 0.11 * reach * u);
        for j in 0..60 {
            let p = top - Vec3::Y * (height * j as f32 / 60.);
            let q = (p * 16.).floor().as_ivec3();
            let color = if i < 72 && j < 32 {
                let y = j / 4;
                let x = i / 6;
                if (1..=5).contains(&y)
                    && y % 2 == 1
                    && (1..=9).contains(&(x - (y / 2) % 2))
                    && (x - (y / 2) % 2) % 2 == 1
                {
                    0xfff4d1
                } else {
                    0x203963
                }
            } else if (j / 4) % 2 == 0 {
                0xb52522
            } else {
                0xfff6df
            };
            if let Some(last) = prev {
                stitch(
                    v,
                    ((last - Vec3::Y * (height * j as f32 / 60.)) * 16.)
                        .floor()
                        .as_ivec3(),
                    q,
                    color,
                );
            } else {
                v.cell(q.x, q.y, q.z, color);
            }
        }
        prev = Some(top);
    }
}

fn spanker(v: &mut Model, rig: &Rig) {
    let m = MASTS[2];
    let (dir, normal) = axes(rig.trim[4]);
    let heel = m.at(8.5) - Vec3::Z * 0.45;
    let tip = heel + dir * (66. * FT) + Vec3::Y * 0.7;
    let throat = m.at(20.3) - Vec3::Z * 0.45;
    let peak = throat + (dir + Vec3::Y * 0.36).normalize() * (44. * FT);
    let fraction = rig.area[4].clamp(0., 1.);
    let outer = throat.lerp(peak, fraction * 0.95);
    let clew = heel.lerp(tip, fraction * 0.94);
    if fraction > 0.001 {
        Sheet {
            head: [throat, outer],
            foot: [heel, clew],
            normal,
            group: 4,
            seed: 16,
        }
        .draw(v, rig);
    }
    spar(v, heel, tip, 0.23, 0.145, SPAR);
    spar(v, throat, peak, 0.16, 0.09, SPAR);
    if fraction < 0.99 {
        v.line(heel, throat, 0.28 * (1. - fraction).sqrt(), 0xcbbd9f);
    }
    v.line(tip, m.at(24.), 0.044, TAR);
    v.line(peak, m.at(27.), 0.043, TAR);
    v.line(outer, peak, 0.031, HEMP);
    v.line(clew, tip, 0.031, HEMP);
    v.line(heel.lerp(tip, 0.69), Vec3::new(0., 6.7, -26.5), 0.056, HEMP);
    v.line(peak, tip, 0.027, HEMP);
    ensign(v, rig, peak);
}

pub(super) fn moving(v: &mut Model, rig: &Rig) {
    for (i, m) in MASTS.into_iter().enumerate() {
        squares(v, rig, i, m);
    }
    headsails(v, rig);
    spanker(v, rig);
}

#[test]
fn broadside_rig_keeps_native_coverage_within_volume() {
    let mut v = Model::default();
    let mut rig = Rig {
        area: [1.; 5],
        trim: [
            0.,
            0.,
            0.,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::FRAC_PI_2,
        ],
        load: [1.; 5],
        time: 1.3,
        wind: Vec3::new(24., 0., 6.),
        damage: [0.; 5],
    };
    let mut sample = |rig: &Rig| {
        v.reset();
        let start = std::time::Instant::now();
        moving(&mut v, rig);
        eprintln!(
            "rig {} cells, {} bytes, {:?}",
            v.count,
            v.words.len() * 4,
            start.elapsed()
        );
        assert_eq!(v.clipped, 0);
        assert!(v.words.len() * 4 <= 128 * 1024 * 1024);
        v.count
    };
    let set = sample(&rig);
    assert!(set > 500_000);
    rig.trim = [1.08, 1.08, 1.08, 0.22, 0.22];
    let broadside = sample(&rig);
    rig.damage = [0.6; 5];
    assert!(sample(&rig) < broadside);
    rig.wind.x = -24.;
    rig.load = [-1.; 5];
    rig.damage = [0.; 5];
    rig.trim = [-1.08, -1.08, -1.08, 2.92, 2.92];
    assert!(sample(&rig) > 500_000);
    rig.area = [0.; 5];
    assert!(sample(&rig) < set);
}
