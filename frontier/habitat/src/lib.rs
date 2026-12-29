//! Native Highlands and Earth vegetation shared by gameplay and rendering.
//!
//! Use [`world`] or [`airfield`] for a playable [`frontier_world::World`].
//! Both install the same procedural flora for material queries, collision and
//! destruction. The field chooses the generator once per process.
//!
//! The lower-level site, atlas and shoot functions operate in field coordinates
//! (game Y minus [`frontier_world::highlands::DATUM`]). They let the renderer
//! and CPU surveys inspect unedited source geometry without a graphics device.

use frontier_world::volume_fbm as field;

mod gameplay;
mod habitat;
mod highlands_shoots;

pub use gameplay::{airfield, atlas, edited_crowns, forest_slices, world, EditedCrown};
pub use habitat::climate::climate;
pub use habitat::{
    earth_climate, models, models_with, shadow_maps, Audit, Cursor, ModelSource, NativeModels, Site,
    ATLAS_VARIANTS, CLIMATE_SIDE,
};
pub use highlands_shoots::shoot;
