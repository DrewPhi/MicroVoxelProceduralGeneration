//! Preserve the support worker's native representation until the host
//! decides how to integrate the body. One entry still means one body.
use frontier_world::{
    mechanics::density, tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, voxel_size, Cell,
    TerrainPiece,
};

pub struct ReleasedBody {
    pub pivot: Cell,
    pub module: Option<(Cell, usize, u8)>,
    pub voxels: BodyVoxels,
}

pub enum BodyVoxels {
    Detailed(Vec<PlantVoxel>),
    Terrain(TerrainPiece),
}

impl From<DetachedVoxelBody> for ReleasedBody {
    fn from(body: DetachedVoxelBody) -> Self {
        Self {
            pivot: body.pivot,
            module: body.module,
            voxels: BodyVoxels::Detailed(body.voxels),
        }
    }
}

impl From<TerrainPiece> for ReleasedBody {
    fn from(piece: TerrainPiece) -> Self {
        Self {
            pivot: piece.pivot(),
            module: None,
            voxels: BodyVoxels::Terrain(piece),
        }
    }
}

impl BodyVoxels {
    pub fn len(&self) -> usize {
        match self {
            Self::Detailed(cells) => cells.len(),
            Self::Terrain(piece) => piece.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Kilograms from the exact material counts. Terrain cost is
    /// proportional to the number of runs, independent of their length.
    pub fn mass_kg(&self) -> f64 {
        let weight = match self {
            Self::Detailed(cells) => cells.iter().map(|v| density(v.material)).sum::<f64>(),
            Self::Terrain(piece) => piece
                .runs()
                .iter()
                .map(|&(base, top, material)| (top - base.y + 1) as f64 * density(material))
                .sum(),
        };
        weight * voxel_size().powi(3)
    }

    /// For tools that require individual native cells. Production hosts
    /// consume the Terrain variant directly without expanding its runs.
    pub fn iter(&self) -> Box<dyn Iterator<Item = PlantVoxel> + '_> {
        match self {
            Self::Detailed(cells) => Box::new(cells.iter().copied()),
            Self::Terrain(piece) => Box::new(piece.cells()),
        }
    }
}

impl<'a> IntoIterator for &'a BodyVoxels {
    type Item = PlantVoxel;
    type IntoIter = Box<dyn Iterator<Item = PlantVoxel> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
