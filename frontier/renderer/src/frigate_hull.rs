//! USS Constitution, interpreted ca. 1812. Local metres, +Z forward.
//! Museum dimensions and battery: https://ussconstitutionmuseum.org/uss-constitution-facts/
//! https://ussconstitutionmuseum.org/2017/07/07/finishing-touches/ (1811 paint)
//! https://ussconstitutionmuseum.org/2016/04/27/artwork-i/ (six lights)
//! https://ussconstitutionmuseum.org/2017/02/03/the-quarter-galleries/
//! Stations, fittings and compartments are a gameplay reconstruction.
use super::*;

const CELL: f32 = 0.0625;
const TAR: u32 = 0x211f20;
const COAL: u32 = 0x16191c;
const BLACK: u32 = 0x292a2a;
const PAINT: u32 = 0xeee7cc;
const GOLD: u32 = 0xe7b555;
const TRIM: u32 = 0xf5d492;
const OAK: u32 = 0x905633;
const KNEE: u32 = 0x673921;
const RED: u32 = 0x993826;
const ROPE: u32 = 0xb59662;
const IRON: u32 = 0x393837;
const GREEN: u32 = 0x254239;
const GLASS: u32 = 0x51767e;
const DECK: f32 = 5.5;
const GUN: f32 = 3.1;
const BERTH: f32 = 0.9;

fn p(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}
fn timber(v: &mut Model, c: Vec3, d: Vec3, color: u32) {
    v.block(c - d * 0.5, c + d * 0.5, color);
}

// Longitudinal offsets for bilge, design waterline and tumblehome.
// Bottom runs in to a narrow deadwood apron at the rudder.
const STATIONS: [[f32; 4]; 18] = [
    [-28.6, 0., 0., 4.00],
    [-26.67, 0., 0.21, 4.35],
    [-25., 0.45, 2.35, 4.76],
    [-22., 1.46, 4.21, 5.23],
    [-19., 2.69, 5.24, 5.47],
    [-16., 3.58, 5.89, 5.64],
    [-12., 4.31, 6.32, 5.89],
    [-7., 4.78, 6.55, 6.06],
    [-1., 5.02, 6.63, 6.12],
    [5., 5.08, 6.61, 6.11],
    [10., 4.92, 6.48, 6.04],
    [15., 4.42, 6.22, 5.76],
    [19., 3.64, 5.72, 5.38],
    [22., 2.58, 4.8, 4.84],
    [24., 1.37, 3.57, 3.99],
    [26., 0.21, 1.46, 2.62],
    [26.67, 0., 0.18, 1.85],
    [27.8, 0., 0., 0.2],
];
fn station(z: f32) -> [f32; 3] {
    let i = STATIONS
        .partition_point(|s| s[0] < z)
        .clamp(1, STATIONS.len() - 1);
    let a = STATIONS[i - 1];
    let b = STATIONS[i];
    let f = ((z - a[0]) / (b[0] - a[0])).clamp(0., 1.);
    [1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * f)
}
pub(super) fn width(z: f32) -> f32 {
    station(z)[2]
}

fn half([b, w, d]: [f32; 3], z: f32, y: f32) -> f32 {
    // Soft V through the garboards, turning into the round of the bilge.
    // Calibrate the run below the water by the loaded displacement, as
    // the design has much finer underwater ends than the decks suggest.
    let b = b * 0.616;
    if y < -4. {
        let t = ((y + 7.1) / 3.1).clamp(0., 1.);
        b * t * (0.32 + 0.68 * t)
    } else if y < 0. {
        let t = 1. + y / 4.;
        b + (w - b) * t * (2. - t)
    } else {
        let t = (y / DECK).min(1.);
        let f = if z < -23. { (t * 1.5).min(1.) } else { t * t };
        w + (d - w) * f
    }
}
const LONG: [f32; 15] = [
    -21.7, -18.6, -15.5, -12.4, -9.3, -6.2, -3.1, 0., 3.1, 6.2, 9.3, 12.4, 15.5, 18.6, 21.7,
];
const SHORT: [f32; 12] = [
    -22., -19., -16., -13., -10., -7., -4., -1., 10., 14., 18., 22.,
];
const STAIRS: [(f32, f32, f32); 2] = [(-2.1, GUN, DECK), (2.1, BERTH, GUN)];

fn step(lo: f32, hi: f32, z: f32) -> f32 {
    lo + (hi - lo) * (((z + 10.) * 2.5).floor() / 10.).clamp(0., 1.)
}
fn on_ladder(x: f32, z: f32, center: f32) -> bool {
    (x - center).abs() < 0.65 && (-10.0..=-6.).contains(&z)
}
pub(super) fn floor(x: f32, z: f32, y: f32) -> f32 {
    for (center, lo, hi) in STAIRS {
        if on_ladder(x, z, center) && y >= lo - 0.3 && y <= hi + 0.3 {
            return step(lo, hi, z);
        }
    }
    if y >= DECK - 0.45 {
        DECK
    } else if y >= GUN - 0.45 {
        GUN
    } else {
        BERTH
    }
}
// The bow narrows at different rates on each deck. Share the native
// plank rows and their truncation with the model builder.
fn plank_rows(y: f32) -> std::ops::Range<i32> {
    let (aft, fore) = if y == DECK {
        (-28.5, 27.6)
    } else if y == GUN {
        (-28.3, 26.5)
    } else {
        (-24., 24.)
    };
    (aft / CELL) as i32..(fore / CELL) as i32
}

fn plank_row(y: f32, k: i32) -> (f32, f32, i32) {
    let z = (k as f32 + 0.5) * CELL;
    let edge = half(station(z), z, y);
    (z, edge, (edge / CELL) as i32)
}

const FOOT_CLEARANCE: f32 = 0.45;
fn deck_supports(x: f32, z: f32, y: f32) -> bool {
    let rows = plank_rows(y);
    let first = ((z - FOOT_CLEARANCE) / CELL).floor() as i32;
    let end = ((z + FOOT_CLEARANCE) / CELL).ceil() as i32;
    first >= rows.start
        && end <= rows.end
        && (first..end).all(|k| {
            let (_, _, radius) = plank_row(y, k);
            x.abs() + FOOT_CLEARANCE <= radius as f32 * CELL
        })
}

pub(super) fn blocked(x: f32, z: f32, y: f32) -> bool {
    if !(-27.6..=26.7).contains(&z) || x.abs() > width(z) - FOOT_CLEARANCE {
        return true;
    }
    for (center, lo, hi) in STAIRS {
        if (-10.0..=-6.).contains(&z) && y >= lo - 0.3 && y <= hi + 0.3 {
            if (x - center).abs() < 0.65 {
                return (step(lo, hi, z) - y).abs() > 0.47;
            }
            if (x - center).abs() < 0.95 {
                return true;
            }
        }
    }
    // A ladder supplies its own support through the cutout above.
    if !deck_supports(x, z, floor(x, z, y)) {
        return true;
    }
    if [-16., -1., 15.]
        .iter()
        .any(|&m| x * x + (z - m) * (z - m) < 0.84)
    {
        return true;
    }
    if y > 4.8 {
        (x.abs() < 1.65 && (1.2..12.8).contains(&z))
            || (x.abs() < 1.12 && (21.7..25.8).contains(&z))
            || (x.abs() < 1.1 && (z + 12.25).abs() < 0.46)
            || (x.abs() < 0.94 && (z + 4.).abs() < 0.94)
            || SHORT
                .iter()
                .any(|&c| (z - c).abs() < 0.8 && x.abs() > width(c) - 1.88)
    } else if y > 2.7 {
        ((z + 23.4).abs() < 0.3 && x.abs() > 0.62)
            || ((z + 25.6).abs() < 0.85 && x.abs() < 1.6)
            || LONG
                .iter()
                .any(|&c| (z - c).abs() < 0.85 && x.abs() > width(c) - 2.95)
    } else {
        x.abs() > width(z) - 2.15 || z.abs() > 21. || ((z - 6.).abs() < 2.2 && x.abs() < 1.5)
    }
}

// Narrow seams and occasional staggered butt joints are actual cells.
fn planking(i: i32, k: i32) -> u32 {
    let row = i.div_euclid(4);
    let end = (k + row * 37).rem_euclid(113);
    if end == 0 {
        0x8c6241
    } else if i.rem_euclid(4) == 0 {
        0xad8056
    } else if end == 1 && i.rem_euclid(4) == 1 {
        KNEE
    } else {
        [0xd5ae78, 0xcfa572, 0xdcb985, 0xd2ac7c, 0xc99d6b]
            [(row * 17 + (k + row * 37).div_euclid(113)).rem_euclid(5) as usize]
    }
}
fn decks(v: &mut Model) {
    for y in [DECK, GUN, BERTH] {
        for k in plank_rows(y) {
            let (z, edge, r) = plank_row(y, k);
            for i in -r..r {
                let x = (i as f32 + 0.5) * CELL;
                if STAIRS
                    .iter()
                    .any(|&(c, _, hi)| hi == y && on_ladder(x, z, c))
                {
                    continue;
                }
                let grate = x.abs() < 1.2 && ((z + 19.).abs() < 1.45 || (z - 18.).abs() < 1.3);
                let color = if grate && i % 3 != 0 && k % 3 != 0 {
                    COAL
                } else if grate {
                    OAK
                } else {
                    planking(i, k)
                };
                v.put(p(x, y - 0.03125, z), color);
            }
            if k % 32 == 12 && !(-10.4..-5.6).contains(&z) {
                timber(v, p(0., y - 0.15, z), p(2. * edge - 0.1, 0.16, 0.16), KNEE);
            }
        }
    }
    for (c, lo, hi) in STAIRS {
        for n in 0..10 {
            let z = -9.8 + n as f32 * 0.4;
            let h = step(lo, hi, z);
            timber(v, p(c, h - 0.06, z), p(1.36, 0.11, 0.4), OAK);
            timber(v, p(c, h - 0.13, z + 0.19), p(1.36, 0.26, 0.05), KNEE);
        }
        for side in [-0.74, 0.74] {
            let x = c + side;
            for h in [lo, hi] {
                timber(v, p(x, h + 0.38, -8.), p(0.1, 0.8, 4.), KNEE);
            }
            v.line(p(x, lo + 0.88, -10.), p(x, hi + 0.88, -6.), 0.055, TRIM);
        }
    }
}
fn shell(v: &mut Model) {
    // Fill gaps at steep frames in both axes. Clinker seams shift every
    // other course below the water, as on overlapping copper sheets.
    let mut prior = [0i32; 228];
    for k in -458i32..445 {
        let z = (k as f32 + 0.5) * CELL;
        let s = station(z);
        let at_port = LONG.iter().any(|&c| (z - c).abs() < 0.6);
        let upper = SHORT.iter().any(|&c| (z - c).abs() < 0.55);
        let mut prev = 0;
        for j in -113i32..109 {
            let y = (j as f32 + 0.5) * CELL;
            let w = (16. * half(s, z, y)).round() as i32;
            let old = std::mem::replace(&mut prior[(j + 113) as usize], w);
            let last = std::mem::replace(&mut prev, w);
            let stem = 26.67 + y.max(0.) * 0.38;
            // Close both raked ends with solid stem and sternpost.
            if (z - stem).abs() < CELL && y >= 0. {
                let edge = w as f32 * CELL;
                v.line(p(-edge, y, z), p(edge, y, z), 0.055, TAR);
            }
            if w == 0 || z < -26.67 - y.max(0.) * 0.72 || z > stem {
                continue;
            }
            if (at_port && (3.38..4.54).contains(&y)) || (upper && (5.8..6.65).contains(&y)) {
                continue;
            }
            if z < -24.8 && (3.48..4.92).contains(&y) {
                continue;
            }
            let joint = (k + j.div_euclid(5) * 9).rem_euclid(19);
            let color = match j {
                ..=6 if joint == 0 || j.rem_euclid(5) == 0 => 0x764531,
                ..=6 => [0xbc6d48, 0xaa5b39, 0x995338, 0xb66342]
                    [(j.div_euclid(5) + k.div_euclid(19)).rem_euclid(4) as usize],
                51..=76 => {
                    if j % 4 == 0 {
                        0xdddbc9
                    } else {
                        PAINT
                    }
                }
                106..=108 => OAK,
                42..=45 | 81..=82 | 88..=89 => BLACK,
                _ if j % 4 == 0 => TAR,
                _ => COAL,
            };
            let inner = (w - 2).min(last).min(if old == 0 { w } else { old }).max(0);
            let rail = matches!(j,42..=45|81..=82|88..=89|106..=108);
            for i in inner..w + if rail { 1 } else { 0 } {
                let x = (i as f32 + 0.5) * CELL;
                let c = if i == inner && j >= 88 { GREEN } else { color };
                v.put(p(x, y, z), c);
                v.put(p(-x, y, z), c);
            }
        }
    }
    timber(v, p(0., -7.04, 0.), p(0.5, 0.54, 48.4), 0x80402a);
    v.line(p(0., -7., 24.), p(0., 0., 26.55), 0.2, 0xa05a41);
    v.line(p(0., -7., -24.), p(0., 0., -26.55), 0.2, 0xa05a41);
}

fn muzzle(v: &mut Model, side: f32, w: f32, y: f32, z: f32) {
    let at = |x: f32| p(side * (w - x), y + 0.83, z);
    v.line(at(0.42), at(-0.81), 0.18, COAL);
    v.line(at(-0.74), at(-0.85), 0.22, IRON);
    v.line(at(-0.89), at(-0.99), 0.09, 0x080809);
}

fn ports(v: &mut Model, open: bool) {
    for side in [-1., 1.] {
        for z in LONG {
            let w = half(station(z), z, GUN + 0.9);
            if open {
                muzzle(v, side, w, GUN, z);
                let at = |x: f32, h: f32| p(side * (w - x), GUN + h, z);
                timber(v, at(-0.45, 1.52), p(1.16, 0.105, 1.22), BLACK);
                v.line(at(-0.95, 1.52), at(0.13, 2.23), 0.032, ROPE);
            } else {
                // Follow the tumblehome and the curved waterline even
                // where the forward ports wrap around the bow.
                for k in (16. * (z - 0.61)).floor() as i32..(16. * (z + 0.61)).ceil() as i32 {
                    let zz = (k as f32 + 0.5) * CELL;
                    let section = station(zz);
                    for j in 54..73 {
                        let h = (j as f32 + 0.5) * CELL;
                        let edge = half(section, zz, h);
                        let band = ((zz - z).abs() - 0.4).abs() < 0.056;
                        v.put(
                            p(side * (edge - 0.03), h, zz),
                            if band { IRON } else { BLACK },
                        );
                        v.put(p(side * (edge - 0.095), h, zz), RED);
                    }
                }
            }
        }
    }
}

fn battery(v: &mut Model) {
    for side in [-1., 1.] {
        for (array, y, reach) in [(&LONG[..], GUN, 2.38), (&SHORT[..], DECK, 1.35)] {
            for &z in array {
                let w = half(station(z), z, y + 0.9);
                let at = |x: f32, h: f32| p(side * (w - x), y + h, z);
                timber(v, at(reach / 2., 0.39), p(reach, 0.24, 0.89), RED);
                for offset in [-0.38, 0.38] {
                    let across = p(0., 0., offset);
                    timber(
                        v,
                        at(reach * 0.56, 0.55) + across,
                        p(reach * 0.76, 0.37, 0.14),
                        RED,
                    );
                    if y == GUN {
                        for x in [0.36, reach - 0.26] {
                            let wheel = at(x, 0.19) + across;
                            v.line(wheel, wheel + across * 0.4, 0.185, KNEE);
                            v.ball(wheel + across * 0.45, 0.07, IRON);
                        }
                    }
                    let breech = at(reach + 0.14, 0.68) + across;
                    v.line(at(0.2, 0.67) + across * 2., breech, 0.045, ROPE);
                    v.line(breech, at(reach, 0.83), 0.045, ROPE);
                }
                v.line(at(reach, 0.83), at(0.35, 0.83), 0.18, COAL);
                v.line(at(reach, 0.83), at(reach * 0.48, 0.83), 0.22, BLACK);
                v.ball(at(reach + 0.13, 0.83), 0.125, IRON);
                for x in [0.52, reach * 0.48, reach - 0.1] {
                    v.line(at(x, 0.83), at(x - 0.115, 0.83), 0.22, IRON);
                }
                if y == DECK {
                    muzzle(v, side, w, y, z);
                }
            }
        }
        for &m in &[-16., -1., 15.] {
            let x = side * (width(m) + 0.29);
            timber(v, p(x, 5.24, m - 1.), p(0.92, 0.17, 4.), BLACK);
            for n in 0..7 {
                let z = m + 0.5 - n as f32 * 0.5;
                let end = p(x + side * 0.38, 5.32, z);
                v.ball(end, 0.12, KNEE);
                v.line(end, p(side * width(z), 4.8, z), 0.045, IRON);
            }
        }
    }
    timber(v, p(0., 5.93, 23.55), p(0.94, 0.62, 2.74), RED);
    v.line(p(0., 6.39, 22.25), p(0., 6.39, 26.17), 0.2, COAL);
    v.ball(p(0., 6.39, 22.25), 0.24, IRON);
}

fn stern(v: &mut Model) {
    // Sloped counter and cambered window sills.
    for i in -64i32..64 {
        let x = (i as f32 + 0.5) * CELL;
        let crown = 0.21 - 0.018 * x * x;
        let back = -28.54 + 0.043 * x * x;
        let light = x.abs() < 3.59 && (x + 3.6).rem_euclid(1.2) > 0.11;
        for j in 0..110 {
            let h = j as f32 * CELL;
            let z = back + ((3.24 - h) * 0.67).max(0.);
            if x.abs() > half(station(z), z, h) {
                continue;
            }
            let c = match j {
                49..=51 | 82..=83 | 106..=109 => GOLD,
                55..=78 if light => {
                    if j % 8 == 0 || i.rem_euclid(6) == 0 {
                        PAINT
                    } else {
                        GLASS
                    }
                }
                53..=80 => OAK,
                _ => COAL,
            };
            v.put(p(x, h + crown * h.min(1.), z), c);
        }
    }
    for side in [-1., 1.] {
        for k in -456..-392 {
            let z = (k as f32 + 0.5) * CELL;
            let t = (z + 28.5) / 4.;
            let bulge = (t * (1. - t) * 4.).max(0.);
            for j in 36..91 {
                let h = j as f32 * CELL;
                let x = width(z) + bulge * 0.85 * (h - 2.25).clamp(0., 1.);
                let c = match j {
                    51..=52 | 82..=83 | 89..=90 => GOLD,
                    56..=78 if (0.08..0.92).contains(&t) => {
                        if j % 7 == 0 || k % 6 == 0 {
                            PAINT
                        } else {
                            GLASS
                        }
                    }
                    _ => COAL,
                };
                v.put(p(x * side, h, z), c);
            }
        }
        // Spread wings, a pair of stars and flanking carved scrolls.
        for n in 0..12 {
            let t = n as f32 / 11.;
            v.line(
                p(side * 0.23, 6.31, -28.64),
                p(side * (0.58 + 1.56 * t), 6.05 + 0.71 * t, -28.68 + 0.19 * t),
                0.076,
                if n % 2 == 0 { GOLD } else { TRIM },
            );
        }
        for i in 0..5 {
            let a = i as f32 * std::f32::consts::TAU / 5.;
            let center = p(side * 3., 6.16, -28.27);
            v.line(center, center + p(a.sin(), a.cos(), 0.) * 0.39, 0.07, GOLD);
        }
    }
    v.ball(p(0., 6.27, -28.78), 0.32, 0x993629);
    v.ball(p(0., 6.63, -28.75), 0.19, PAINT);
    v.line(p(0., 6.67, -28.78), p(0.3, 6.6, -28.79), 0.08, GOLD);
}

fn bow(v: &mut Model) {
    for n in 0..134 {
        let t = n as f32 / 133.;
        let y = 0.16 + 6.56 * t;
        let z = 26.38 + 7.88 * t * t;
        let low = 26.2 + 0.22 * y;
        for s in [-1., 1.] {
            v.line(
                p(s * 0.11, y, low),
                p(s * 0.11, y, z),
                0.086,
                if n % 12 < 2 { OAK } else { BLACK },
            );
        }
        v.ball(p(0., y, z), 0.21, GOLD);
    }
    for side in [-1., 1.] {
        for level in [0., 0.56, 1.12] {
            let mut last = p(side * 4.66, 4.68 + level, 22.4);
            for i in 1..=40 {
                let t = i as f32 / 40.;
                let next = p(
                    side * (4.5 * (1. - t) + 0.19),
                    4.68 + level * (1. - t) + 1.81 * t * t,
                    22.4 + 11.68 * t,
                );
                v.line(last, next, 0.095, GOLD);
                if i % 5 == 0 && level == 0. {
                    v.line(next, next + p(0., 1.12 * (1. - t), 0.), 0.09, BLACK);
                }
                last = next;
            }
        }
        let mut last = p(side * 0.23, 6.56, 34.29);
        for n in 1..=64 {
            let a = n as f32 * 0.16;
            let r = 0.55 - a * 0.046;
            let next = p(side * 0.23, 6.56 + a.sin() * r, 33.74 + a.cos() * r);
            v.line(last, next, 0.08, TRIM);
            last = next;
        }
        v.line(
            p(side * 4.7, 6.65, 22.4),
            p(side * 6.5, 6.99, 24.),
            0.19,
            KNEE,
        );
    }
}

fn tender(v: &mut Model, c: Vec3, len: f32, beam: f32) {
    for i in 0..=(len * 16.) as usize {
        let t = i as f32 / (len * 16.);
        let z = len * (t - 0.5);
        let w = beam * 0.5 * (1. - (2. * t - 1.).powi(2)).max(0.).sqrt();
        let high = 0.29 * (2. * t - 1.).powi(2);
        for s in [-1., 1.] {
            v.line(
                c + p(0., high, z),
                c + p(s * w * 0.79, high + 0.4, z),
                0.068,
                0x855136,
            );
            v.line(
                c + p(s * w * 0.79, high + 0.4, z),
                c + p(s * w, high + 0.9, z),
                0.053,
                PAINT,
            );
            v.put(c + p(s * w, high + 0.97, z), OAK);
        }
        if i % 20 < 4 {
            timber(
                v,
                c + p(0., high + 0.72, z),
                p(2. * w * 0.94, 0.064, 0.06),
                OAK,
            );
        }
    }
}
fn equipment(v: &mut Model) {
    // Launch on skids over the waist and a suspended cutter on each quarter.
    for z in [3., 6., 9., 11.] {
        timber(v, p(0., 5.7, z), p(2.7, 0.37, 0.2), KNEE);
    }
    tender(v, p(0., 5.92, 7.), 10.975, 2.61);
    for side in [-1., 1.] {
        let c = p(side * 7.2, 5., -19.1);
        tender(v, c, 8.535, 1.86);
        for dz in [-2.7, 2.7] {
            let high = c + p(0., 3., dz);
            let post = p(side * 5.1, 7.7, c.z + dz);
            v.line(post - p(0., 2.2, 0.), post, 0.095, OAK);
            v.line(post, high, 0.09, OAK);
            v.line(high - p(0., 0.2, 0.), post - p(0., 1.3, 0.), 0.055, KNEE);
            for x in [-0.69, 0.69] {
                v.line(c + p(x, 0.95, dz), high, 0.036, ROPE);
            }
            v.ball(high, 0.13, TAR);
        }
    }
    // Mast heels pass through partners on the gun and berth decks.
    for (z, r) in [(15., 0.45), (-1., 0.5), (-16., 0.34)] {
        v.line(p(0., -4.9, z), p(0., DECK, z), r, OAK);
        for h in [BERTH, GUN, DECK] {
            timber(
                v,
                p(0., h + 0.08, z),
                p(2. * r + 0.29, 0.16, 2. * r + 0.29),
                KNEE,
            );
            v.line(p(0., h + 0.24, z), p(0., h + 0.33, z), r + 0.0625, IRON);
        }
    }
    // Capstan and helm supports.
    for (y, r) in [(5.5, 0.49), (5.72, 0.42), (6.05, 0.32), (6.38, 0.48)] {
        v.line(p(0., y, -4.), p(0., y + 0.2, -4.), r, OAK);
        v.line(p(0., y + 0.17, -4.), p(0., y + 0.21, -4.), r + 0.025, IRON);
    }
    for z in [-12.65, -11.85] {
        timber(v, p(0., 5.94, z), p(0.18, 0.88, 0.16), OAK);
        timber(v, p(0., 5.58, z), p(1.18, 0.17, 0.19), KNEE);
    }
    v.line(p(0., 6.38, -12.79), p(0., 6.38, -11.69), 0.085, IRON);
    // Side rails and paired bitts.
    for side in [-1., 1.] {
        for &z in &[-24., -5., 6., 19.] {
            let x = (width(z) - 0.4) * side;
            for d in [-0.25, 0.25] {
                timber(v, p(x, 6., z + d), p(0.18, 1.04, 0.18), OAK);
            }
            timber(v, p(x, 6.27, z), p(0.15, 0.15, 1.2), TAR);
        }
    }
}
fn quarters(v: &mut Model) {
    // Wardroom bulkhead, captain's table, stern lanterns.
    for side in [-1., 1.] {
        timber(v, p(side * 2.82, 4.27, -23.4), p(4.04, 2.34, 0.09), PAINT);
        for z in [-25.99, -25.1] {
            timber(v, p(side * 1.03, 3.48, z), p(0.12, 0.76, 0.12), KNEE);
        }
        let lamp = p(side * 3.63, 7.06, -27.92);
        v.line(lamp - p(0., 0.48, 0.), lamp, 0.055, IRON);
        v.ball(lamp, 0.18, 0xffcc78);
        v.line(lamp + p(0., 0.13, 0.), lamp + p(0., 0.19, 0.), 0.17, TAR);
        // Rows of lashed stores below the guns.
        for i in -9i32..10 {
            let z = i as f32 * 2.1;
            let x = (width(z) - 1.21) * side;
            for dz in [-0.49, 0.49] {
                let bottom = p(x, BERTH, z + dz);
                v.line(bottom, bottom + Vec3::Y * 0.98, 0.38, OAK);
                for h in [0.18, 0.72, 0.9] {
                    v.line(
                        bottom + Vec3::Y * h,
                        bottom + Vec3::Y * (h + 0.053),
                        0.41,
                        IRON,
                    );
                }
            }
            v.line(p(x, BERTH, z), p(x, 3., z), 0.11, KNEE);
        }
    }
    timber(v, p(0., 3.88, -25.55), p(2.46, 0.12, 1.16), OAK);
    timber(v, p(0., 3.96, -25.57), p(0.9, 0.03, 0.52), PAINT);
    timber(v, p(0., 1.32, 6.), p(2.48, 0.84, 3.91), OAK);
    for z in [4.48, 5.48, 6.48, 7.48] {
        timber(v, p(0., 1.73, z), p(2.48, 0.06, 0.09), KNEE);
    }
}

pub(super) fn build(v: &mut Model) {
    shell(v);
    decks(v);
    bow(v);
    stern(v);
    battery(v);
    quarters(v);
    equipment(v);
    anchor(v, -1., 0.);
}

fn anchor(v: &mut Model, side: f32, drop: f32) {
    let cat = p(side * 6.52, 6.98, 24.);
    let ring = cat + p(0., -0.72 - 16. * drop, 0.);
    let end = ring + p(0., -1.33 - 2.75 * drop, -3.64 * (1. - drop));
    let along = (end - ring).normalize();
    let across = p(0., -along.z, along.y);
    v.line(cat, ring, 0.067, ROPE);
    v.ball(ring, 0.18, IRON);
    v.line(ring, end, 0.125, BLACK);
    let stock = ring + along * 0.54;
    v.line(stock - Vec3::X * 1.27, stock + Vec3::X * 1.27, 0.14, KNEE);
    for s in [-1., 1.] {
        let tip = end + across * (s * 1.22) - along * 0.69;
        v.line(end, tip, 0.11, IRON);
        v.line(tip, tip - along * 0.38, 0.16, BLACK);
    }
}

pub(super) fn moving(v: &mut Model, rudder: f32, anchor_drop: f32, open: bool) {
    ports(v, open);
    let c = p(0., 6.38, -12.25);
    for i in 0..64 {
        let wheel = |j: i32| {
            let angle = rudder * 9.0 + std::f32::consts::TAU * j as f32 / 64.;
            p(angle.cos(), angle.sin(), 0.)
        };
        let d = wheel(i);
        v.line(c + d * 0.60, c + wheel(i + 1) * 0.60, 0.069, OAK);
        if i % 8 == 0 {
            v.line(c, c + d * 0.83, 0.053, 0xaa6535);
            v.ball(c + d * 0.83, 0.07, if i == 0 { GOLD } else { KNEE });
        }
    }
    v.ball(c, 0.15, GOLD);
    v.line(p(0., -6.83, -26.57), p(0., 2.8, -26.57), 0.18, 0x81452c);
    for j in -110..31 {
        let root = p(0., (j as f32 + 0.5) * CELL, -26.57);
        v.line(
            root,
            root - p(rudder.sin(), 0., rudder.cos()) * 1.68,
            0.09,
            if j < 5 { 0xa8613d } else { COAL },
        );
    }
    anchor(v, 1., anchor_drop.clamp(0., 1.));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stations_displace_loaded_mass_at_design_waterline() {
        let mut cells = 0_u64;
        for k in -427..427 {
            let z = (k as f32 + 0.5) * CELL;
            let section = station(z);
            for i in -114..0 {
                let w = half(section, z, (i as f32 + 0.5) * CELL);
                cells += 2 * (w / CELL).round() as u64;
            }
        }
        let volume = cells as f32 * CELL.powi(3);
        assert!((volume - 2200.).abs() < 22., "{volume} cubic metres");
    }

    #[test]
    fn gun_deck_ends_inside_the_spar_deck_bow() {
        for side in [-1., 1.] {
            assert!(blocked(side * 1.25, 26.625, GUN));
            assert!(blocked(side * 1.9, 26., GUN));
        }
        // Keep the front of the stance on timber as the centre approaches the bow.
        assert!(blocked(0., 26.125, GUN));
        assert!(!blocked(0., 26.625, DECK));

        // Leave the stair at z = -10.125 m. Pass the masts and batteries
        // at x = -1 m, then turn inboard at z = 24 m and reach z = 26 m.
        for i in -33..=-16 {
            assert!(!blocked(i as f32 * CELL, -10.125, GUN));
        }
        for k in -162..=384 {
            assert!(!blocked(-1., k as f32 * CELL, GUN));
        }
        for i in -16..=0 {
            assert!(!blocked(i as f32 * CELL, 24., GUN));
        }
        for k in 384..=416 {
            assert!(!blocked(0., k as f32 * CELL, GUN));
        }
    }

    #[test]
    fn flights_can_be_walked_in_both_directions() {
        assert!(!blocked(0., -13., DECK));
        for (x, lo, hi) in STAIRS {
            let mut y = lo;
            for i in (0..=68).chain((0..=68).rev()) {
                let z = -10.125 + i as f32 * CELL;
                assert!(!blocked(x, z, y));
                y = floor(x, z, y);
                if i == 68 {
                    assert_eq!(y, hi);
                }
            }
            assert_eq!(y, lo);
        }
    }
}
