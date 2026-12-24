//! CPU oracle for radial sightlines over the 6.25 cm Earth rock field.
//! Ignore ecology and edits. Water is opaque at the top of cell -1.
//! FRONTIER_EARTH=1 cargo run -p frontier-world --release --example curved_earth
#[allow(dead_code)]
#[path = "../../tools/curved_demand.rs"]
mod model;
use frontier_world::{
    highlands::{self, DATUM},
    volume_fbm as field,
};
#[path = "../../tools/shell_cursor.rs"]
mod cursor;
use cursor::{Sight, ORIGIN};
#[cfg(test)]
use model::Event;
use model::{EYE, R};
const SKY: i32 = field::earth::TOP * 1024 + DATUM;
type Cell = [i32; 3];

fn empty(s: &mut field::Sampler, p: Cell, k: u32) -> bool {
    let bound = if k == 10 {
        field::bound(k) + 256 * field::CURVE
    } else {
        field::bound(k)
    };
    (0..8).all(|mask| {
        let c = std::array::from_fn(|a| p[a] + (((mask >> a) & 1) << k));
        let d = if k == 10 { s.probe(c) } else { s.partial(c, k) };
        d <= -i64::from(bound)
    })
}
fn cast(s: &mut field::Sampler, ray: &Sight, steps: &mut usize) -> Option<(Cell, bool)> {
    let top = i128::from(2 * SKY - 1);
    if ray.ray.minimum(top) >= 0 {
        return None;
    }
    let mut p = ray.height(top, false);
    let mut up = false;
    while p[1] < SKY {
        *steps += 1;
        let local = [p[0], p[1] - DATUM, p[2]];
        if p[1] < 0 {
            return Some((p, up));
        }
        let mut lo = p;
        let mut hi = p;
        let mut unknown = true;
        for k in [10, 8, 6, 4, 3] {
            let mask = (1 << k) - 1;
            let origin = local.map(|x| x & !mask);
            if empty(s, origin, k) {
                lo = [origin[0], origin[1] + DATUM, origin[2]];
                hi = lo.map(|x| x + mask);
                lo[1] = lo[1].max(0);
                hi[1] = hi[1].min(SKY - 1);
                unknown = false;
                break;
            }
        }
        if unknown && s.partial(local, field::LAST) > 0 {
            return Some((p, up));
        }
        let next = ray.advance(p, lo, hi, up);
        assert_ne!(next, (p, up));
        (p, up) = next;
    }
    None
}
fn main() {
    assert!(field::earth::enabled());
    let n = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(12);
    let width = std::env::args()
        .nth(2)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(3);
    println!("depression_deg,azimuth_deg,x,y,z,range_m,ascending,steps,ms");
    for i in 0..n {
        let down = 4.26 + 1.3 * (i as f64 + 0.5) / n as f64;
        for j in 0..width {
            let az = 22. * ((j as f64 + 0.5) / width as f64 - 0.5);
            let mut s = field::Sampler::new(highlands::recipe(1704218804));
            let (sn, cs) = down.to_radians().sin_cos();
            let (u, w) = az.to_radians().sin_cos();
            let ray = Sight::new([w * cs, -sn, u * cs].map(|x| (x * 4194304.).round() as i128));
            let start = std::time::Instant::now();
            let mut steps = 0;
            let (p, up) = cast(&mut s, &ray, &mut steps).unwrap_or(([0, 0, 0], false));
            let [x, y, z] = p;
            let h = (R + y as i128) as f64;
            let l2 = (x as f64 - ORIGIN[0] as f64).powi(2) + (z as f64 - ORIGIN[1] as f64).powi(2);
            let range = if steps == 0 || p == [0; 3] {
                -1.
            } else {
                (l2 + ((h * h - l2).sqrt() - EYE as f64).powi(2)).sqrt() / 16.
            };
            println!(
                "{down},{az},{x},{y},{z},{range:.3},{up},{steps},{:.1}",
                start.elapsed().as_secs_f64() * 1e3
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skip_matches_native_steps_across_turns() {
        let mut turns = 0;
        for a in 0..72i128 {
            let sight = Sight::new([4180000 - 700 * a, -330000 - 380 * a, (a - 36) * 10947]);
            let wall = 2 * SKY as i128 - 1;
            if sight.ray.minimum(wall) >= 0 {
                continue;
            }
            let mut p = sight.height(wall, false);
            let mut up = false;
            // Check just after entering the shell and on both sides of
            // the turning point without walking millions of empty cells.
            for i in 0..9 {
                if i == 3 {
                    let t = Event {
                        n: -EYE * sight.ray.v,
                        m: sight.ray.norm,
                    };
                    let r2 = (EYE * EYE * (sight.ray.norm - sight.ray.v.pow(2))) as f64
                        / sight.ray.norm as f64;
                    let minimum = r2.sqrt().round() as i128 - R;
                    p = sight.lateral(t, minimum as i32);
                    p[0] -= 3;
                    // Place the test cursor three horizontal crossings
                    // before minimum by using the matching X clock.
                    let t = Event {
                        n: 2 * i128::from(p[0] - ORIGIN[0]) - 1,
                        m: 2 * sight.dx[0],
                    };
                    p = sight.lateral(t, minimum as i32);
                    assert!(!sight.ray.rising(t));
                    assert!(
                        sight.ray.sign(t, 2 * minimum - 1) > 0
                            && sight.ray.sign(t, 2 * minimum + 1) < 0
                    );
                }
                let lo = p.map(|x| (x - 17).div_euclid(64) * 64 + 17);
                let hi = lo.map(|x| x + 63);
                let target = sight.advance(p, lo, hi, up);
                let mut current = (p, up);
                for _ in 0..200 {
                    let (q, rising) = current;
                    if rising != up || (0..3).any(|a| q[a] < lo[a] || q[a] > hi[a]) {
                        break;
                    }
                    current = sight.advance(q, q, q, rising);
                }
                assert_eq!(current, target);
                turns += usize::from(target.1 != up);
                (p, up) = target;
            }
        }
        assert!(turns > 20);
    }
}
