//! The equalizer, Limen's own: its card shows the curve its bands make, and
//! a double click on it, or its wrench's "Edit", opens its editor in a window
//! of its own, as a plugin's opens; the button on its card opens it instead
//! in a panel floating inside the control panel, the two marked alike. In
//! either its presets are along the top and the curve is drawn large, with a
//! point for each band that is dragged to set the band's frequency and gain,
//! and under it the picked band's shape, its switch, and its frequency, gain,
//! and Q on sliders.
//!
//! The filtering itself is the `parametric-eq` crate's, which knows nothing
//! of Limen, so the editor draws the same response the audio runs through.

mod curve;
mod editor;
mod edits;
mod panel;
mod presets;
mod window;

use std::collections::HashMap;

use gpui_kit::{AnyWindowHandle, Pixels, Point};
use plugin_graph::StepId;

pub(super) use curve::{Look, response, shown_bands};
pub(super) use panel::dock;
pub(crate) use panel::floating;
pub(crate) use presets::{answered as presets_answered, save_preset};
pub(super) use window::{follow, open};

/// Where equalizers are being edited. Each is edited in one place at a time,
/// its window or the panel: the two would share its sliders, which can only
/// follow the pointer in one of them.
#[derive(Default)]
pub struct Editors {
    /// The windows opened for equalizers, by the equalizer's id. One closed
    /// since is found to be when its equalizer is next opened.
    windows: HashMap<StepId, AnyWindowHandle>,
    /// The equalizer open in the panel.
    docked: Option<StepId>,
    /// Where the panel was moved to, kept while it is closed.
    at: Option<Point<Pixels>>,
    /// While the panel's header is held, where on the panel it was taken.
    grab: Option<Point<Pixels>>,
    /// The presets saved, and what is asked about them.
    presets: presets::Presets,
}

impl Editors {
    /// The equalizer open in the panel, which its card marks.
    pub(super) fn docked(&self) -> Option<StepId> {
        self.docked
    }
}
