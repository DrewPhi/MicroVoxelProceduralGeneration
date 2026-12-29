//! Decisions for undisturbed ground animals at perception cadence.
//! Navigation and the physical controller still check the chosen course.
use super::{ecology, flat, individual_seed, navigation, Behavior, Member, Terrain, V};

/// Inputs from the same pre-step neighbourhood. Positions and speeds are in SI.
/// Walkers without an ecological role have no home range.
pub struct HerdSense {
    pub seed: u64,
    pub tick: u64,
    pub id: u64,
    pub position: V,
    pub velocity: V,
    pub gaze: V,
    pub cruise: f64,
    pub role: Option<ecology::Role>,
    pub herd: u64,
    pub home: Option<V>,
    pub hunger: f64,
    pub neighbors: usize,
    /// Combined alignment and attraction, already scaled by group size.
    pub social: V,
    pub avoid: V,
    pub foreign_avoid: V,
    /// Stable individual sample in [0, 1] for pace variation.
    pub variation: f64,
}

pub struct HerdCourse {
    direction: V,
    pace: f64,
    follow: bool,
}

impl HerdCourse {
    /// Horizontal travel in metres per second. Set follow for social travel.
    pub fn new(direction: V, pace: f64, follow: bool) -> Option<Self> {
        if !pace.is_finite() || pace < 0. {
            return None;
        }
        Some(Self {
            direction: flat(direction).try_normalize()?,
            pace,
            follow,
        })
    }
}

/// Keep decisions deterministic for replay. Manual drives, threats, explicit
/// goals, feeding, pursuit and rest take precedence over this policy.
pub trait HerdPolicy {
    fn roam(sense: &HerdSense) -> HerdCourse;
}

pub type EngineHerd = NaturalHerd;
pub struct NaturalHerd;

impl HerdPolicy for NaturalHerd {
    fn roam(s: &HerdSense) -> HerdCourse {
        let follow = s.neighbors > 0;
        let Some(home) = s.home else {
            let normal = V::new(1., 0., 0.68 * (s.variation - 0.5));
            return HerdCourse {
                direction: (normal + s.social).try_normalize().unwrap_or(s.gaze),
                pace: s.cruise * (0.90 + s.variation * 0.20),
                follow,
            };
        };
        let home = flat(home - s.position);
        let distance = home.length();
        let epoch = (s.tick + 13 * (s.id % 83)) / ecology::ticks(6.);
        let angle =
            individual_seed(s.seed ^ epoch, s.id) as f64 / u32::MAX as f64 * std::f64::consts::TAU;
        let wander = V::new(angle.cos(), 0., angle.sin());
        let return_home = home.normalize_or_zero() * (0.55 * (distance - 3.).max(0.)).min(2.8);
        let direction = (wander * 0.68 + return_home + s.social + s.avoid + s.foreign_avoid)
            .try_normalize()
            .unwrap_or(wander);
        let pace = if distance > 5. {
            1.
        } else {
            0.69 + s.variation * 0.11
        };
        HerdCourse {
            direction,
            pace: pace * s.cruise,
            follow,
        }
    }
}

pub(super) fn steer<P: HerdPolicy>(
    m: &mut Member,
    terrain: &impl Terrain,
    obs: &ecology::Observation,
    seed: u64,
    tick: u64,
    variation: f64,
    foreign_avoid: V,
) {
    let mind = m.mind.as_deref();
    let course = P::roam(&HerdSense {
        seed,
        tick,
        id: m.id,
        position: m.animal.body().at,
        velocity: m.animal.velocity(),
        gaze: m.drive.gaze,
        cruise: m.cruise,
        role: mind.map(|a| a.role),
        herd: mind.map_or(0, |a| a.herd),
        home: mind.map(|a| a.home),
        hunger: mind.map_or(0., |a| a.hunger),
        neighbors: obs.count as usize,
        social: obs.social / obs.count.max(1.).sqrt(),
        avoid: obs.avoid,
        foreign_avoid,
        variation,
    });
    let (behavior, activity) = if course.follow {
        (Behavior::Follow, ecology::Activity::Herd)
    } else {
        (Behavior::Forage, ecology::Activity::Roam)
    };
    if let Some(mind) = &mut m.mind {
        mind.activity = activity;
    }
    navigation::steer(m, terrain, course.direction, behavior, course.pace);
}
