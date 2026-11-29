//! The Audio routing page: a diagram of the rack the microphone goes
//! through, from left to right, on which plugins are added, removed, and
//! dragged between series and parallel; and a test recording to hear the
//! result.

mod card;
mod diagram;
mod drop;
mod group;
mod menu;
mod page;
mod picker;
mod state;

pub(crate) use page::{Playing, follow, page};
pub use state::RoutingState;
