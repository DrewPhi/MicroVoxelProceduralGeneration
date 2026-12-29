//! Optional cache preparation for project edits and structural collapse.
//! The worker receives a cheap immutable snapshot. Only the live owner may
//! publish the result after world and window validation.
use frontier_world::World;

pub(crate) trait Builder: Clone + Send + 'static {
    type Edit: Send + 'static;
    fn build(self, world: &World) -> Self::Edit;
}

pub(crate) trait EditStage {
    type Edit: Send + 'static;
    fn prepare_edit(&self) -> Option<impl Builder<Edit = Self::Edit>>;
    fn stage_edit(&mut self, edit: Self::Edit);
}

// Only the classic rolling window needs a prepared overlay. Earth consumes
// world revisions directly and leaves the builder absent.
type Active = crate::native_lattice::EditBuilder;
type Payload = <Active as Builder>::Edit;
pub(crate) type ProjectHost = crate::project_host::Host<Payload>;
pub(crate) type Session = crate::simulation::Session<Payload>;
pub(crate) type Support = crate::impact_support::ImpactSupport<Active>;
