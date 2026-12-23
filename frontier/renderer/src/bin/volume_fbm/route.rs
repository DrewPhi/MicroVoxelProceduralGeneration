//! Timed camera knots for repeatable flights through a single world.
//! Each line gives relative time, eye XYZ and look-at XYZ in metres.
use glam::DVec3;

struct Knot {
    at: f64,
    eye: DVec3,
    target: DVec3,
}

pub struct Route(Vec<Knot>);
impl Route {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut points = Vec::new();
        for (line, text) in input.lines().enumerate() {
            let data = text.split('#').next().unwrap().trim();
            if data.is_empty() {
                continue;
            }
            let bad = || {
                format!(
                    "route line {} expects time and six finite coordinates",
                    line + 1
                )
            };
            let v = data
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| bad())?;
            if v.len() != 7 || !v.iter().all(|x| x.is_finite()) {
                return Err(bad());
            }
            let point = Knot {
                at: v[0],
                eye: DVec3::from_slice(&v[1..4]),
                target: DVec3::from_slice(&v[4..]),
            };
            if points.last().is_some_and(|p: &Knot| point.at <= p.at) {
                return Err(format!("route times must increase at line {}", line + 1));
            }
            if point.eye.x == point.target.x && point.eye.z == point.target.z {
                return Err(format!(
                    "route needs a horizontal direction at line {}",
                    line + 1
                ));
            }
            points.push(point);
        }
        if points.len() < 2 {
            return Err("a route needs at least two points".into());
        }
        let span = points.last().unwrap().at - points[0].at;
        if !span.is_normal() {
            return Err("invalid route duration".into());
        }
        Ok(Self(points))
    }
    pub fn pose(&self, progress: f64) -> (DVec3, DVec3) {
        let p = &self.0;
        let last = p.len() - 1;
        let t = p[0].at + progress.clamp(0., 1.) * (p[last].at - p[0].at);
        let j = p.partition_point(|k| k.at < t).clamp(1, last);
        let i = j - 1;
        let dt = p[j].at - p[i].at;
        let u = ((t - p[i].at) / dt).clamp(0., 1.);
        // Cubic Hermite with a shared velocity on each side of a knot.
        // Scale tangents by the local duration to allow unequal spacing.
        let curve = |value: fn(&Knot) -> DVec3| {
            let speed = |index: usize| {
                let a = &p[index.saturating_sub(1)];
                let b = &p[(index + 1).min(last)];
                (value(b) - value(a)) / (b.at - a.at)
            };
            let chord = value(&p[i]).lerp(value(&p[j]), u * u * (3. - 2. * u));
            chord + dt * u * (1. - u) * ((1. - u) * speed(i) - u * speed(j))
        };
        (curve(|k| k.eye), curve(|k| k.target))
    }
}
#[test]
fn timed_knots_have_continuous_velocity() {
    let route = Route::parse("# camera\n0 0 0 0 1 0 0\n1 4 0 0 5 0 0\n4 2 3 0 3 3 0").unwrap();
    let (eye, target) = route.pose(0.25);
    assert_eq!(eye, DVec3::X * 4.);
    assert_eq!(target, DVec3::X * 5.);
    let h = 1e-7;
    let left = (eye - route.pose(0.25 - h).0) / h;
    let right = (route.pose(0.25 + h).0 - eye) / h;
    assert!((left - right).length() < 0.0001);
    assert!(Route::parse("1 0 0 1 1 0 2\n1 1 0 1 2 0 2").is_err());
}
