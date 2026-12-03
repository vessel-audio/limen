//! The Audio routing page: a diagram of the rack the microphone goes
//! through, from left to right, on which plugins are added, removed, and
//! dragged between series and parallel, renamed, and an equalizer is opened
//! in a window of its own or in one of the panels floating over the page;
//! and a test recording to hear the result.

mod card;
mod diagram;
mod drop;
mod eq;
mod flow;
mod group;
mod level;
mod menu;
mod naming;
mod page;
mod picker;
mod setting;
mod state;

pub use eq::{Analyzers, Editors};
pub(crate) use eq::{floating, presets_answered};
pub use level::Levels;
pub use naming::Inputs;
pub(crate) use page::{Playing, follow, page};
pub use state::RoutingState;
