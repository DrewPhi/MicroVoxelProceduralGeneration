//! Platform integration and composition. Simulation methods take physical
//! inputs and borrowed publication adapters, never a window or GPU owner.
use super::*;

mod controls;
mod edits;
mod launch;
mod present;
mod scene;
mod streaming;
mod window;

pub use launch::run;
