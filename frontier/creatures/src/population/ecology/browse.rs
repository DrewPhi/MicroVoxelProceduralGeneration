//! Native browsing. The sensor samples a bounded fan in the actual
//! rig's reach envelope. An acquired leaf stays fixed in world space
//! while the animal brakes and moves its head. Neither sensing nor an IK
//! solution constitutes a bite. Test the moving tip against the voxel.
use super::*;

impl Population {
    /// An elevated leaf selected for browsing, including an explicit
    /// request waiting for the next perception tick.
    pub fn browse_target(&self, id: u64) -> Option<Cell> {
        self.members[self.index(id).ok()?].mind.as_ref()?.leaf
    }

    /// Ask a grazer to try a specific nearby leaf. The same live reach,
    /// material, safety and collision checks apply as for natural feeding.
    /// Clear with None. This does not route the animal to a distant tree.
    pub fn set_browse_target(&mut self, id: u64, cell: Option<Cell>) -> Result<(), &'static str> {
        let i = self.index(id).map_err(|_| "unknown creature ID")?;
        let mind = self.members[i]
            .mind
            .as_mut()
            .filter(|m| m.role == Role::Grazer)
            .ok_or("not a grazer")?;
        if mind.leaf.is_some() || cell.is_some() {
            mind.leaf = cell;
            mind.activity = Activity::Roam;
            mind.scan_after = self.scene.tick;
        }
        Ok(())
    }
}

pub(super) fn center(c: Cell, terrain: &impl Terrain) -> V {
    (V::new(c.x as f64, c.y as f64, c.z as f64) + V::splat(0.5)) * terrain.grid().size_m()
}

struct Reach {
    shoulder: V,
    length: f64,
}
impl Reach {
    fn new(m: &Member) -> Option<Self> {
        let (neck, _, tip) = m.animal.neck()?;
        if tip.x <= 0. || neck.links.len() < 2 {
            return None;
        }
        Some(Self {
            shoulder: neck.socket,
            length: neck.links.iter().map(|(_, l)| l.length()).sum::<f64>() + tip.length(),
        })
    }
}

fn edible(m: &Member, terrain: &impl Terrain, cell: Cell, reach: &Reach) -> bool {
    let body = m.animal.body();
    let p = center(cell, terrain);
    let delta = body.orientation.inverse() * (p - body.at) - reach.shoulder;
    let distance = delta.length();
    distance >= 0.77 * reach.length
        && distance <= reach.length + 0.52 * terrain.grid().size_m()
        && delta.z.abs() <= 0.95 * delta.x
        && (-0.75..=0.925).contains(&(delta.y / distance))
        && terrain.forage(cell) == Material::Leaf
        && visible(terrain, body.at, p)
        && visible(terrain, body.point(reach.shoulder), p)
}

/// Cover the middle pitch on every scan, stagger the sides and heights
/// across animals. A bounded number of full flora queries, even beside
/// a giant tree or on a finer world grid.
pub(super) fn survey(m: &Member, terrain: &impl Terrain, noise: f64) -> Option<Cell> {
    let reach = Reach::new(m)?;
    let body = m.animal.body();
    let sign = if noise < 0.5 { -1. } else { 1. };
    for v in [
        V::new(0.88, 0.475, 0.),
        V::new(0.55, 0.835, 0.),
        V::new(0.94, -0.34, 0.),
        V::new(1., 0., 0.),
        V::new(0.82, 0.37, 0.43 * sign),
        V::new(0.75, -0.50, -0.42 * sign),
    ] {
        let p = body.point(reach.shoulder + 0.99 * reach.length * v);
        if let Some(cell) = terrain.grid().checked_cell(p.to_array()) {
            if edible(m, terrain, cell, &reach) {
                return Some(cell);
            }
        }
    }
    None
}

pub(super) fn accessible(m: &Member, terrain: &impl Terrain, cell: Cell) -> bool {
    Reach::new(m).is_some_and(|r| edible(m, terrain, cell, &r))
}

pub(super) fn touching(m: &Member, terrain: &impl Terrain, cell: Cell) -> bool {
    let Some(tip) = m.animal.muzzle() else {
        return false;
    };
    let p = center(cell, terrain);
    let h = V::splat(0.5 * terrain.grid().size_m());
    let nearest = tip.clamp(p - h, p + h);
    tip.distance_squared(nearest) <= (0.5 * m.animal.rig().pitch).powi(2)
        && visible(terrain, m.animal.body().at, tip)
        && visible(terrain, tip, p)
}
