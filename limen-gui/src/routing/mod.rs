//! The Audio routing page: a diagram of the rack the microphone goes
//! through, from left to right, on which plugins are added, removed, and
//! dragged between series and parallel; and a test recording to hear the
//! result.

mod card;
mod diagram;
mod drop;
mod flow;
mod group;
mod level;
mod menu;
mod page;
mod picker;
mod state;

pub use level::Levels;
pub(crate) use page::{Playing, follow, page};
pub use state::RoutingState;
