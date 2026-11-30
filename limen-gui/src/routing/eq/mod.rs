//! The equalizer, Limen's own: its card shows the curve its bands make, and
//! a double click on it, or its wrench's "Edit", opens its editor in a window
//! of its own, as a plugin's opens; the button on its card opens it instead
//! in a panel floating inside the control panel, one for each equalizer, the
//! one in front marked alike with its card. In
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
/// its window or its panel: the two would share its sliders, which can only
/// follow the pointer in one of them.
#[derive(Default)]
pub struct Editors {
    /// The windows opened for equalizers, by the equalizer's id. One closed
    /// since is found to be when its equalizer is next opened.
    windows: HashMap<StepId, AnyWindowHandle>,
    /// The equalizers open in panels, from the one at the back to the one in
    /// front.
    docked: Vec<Docked>,
    /// Where panels were moved to, by equalizer, kept while they are closed.
    at: HashMap<StepId, Point<Pixels>>,
    /// While a panel's header is held, its equalizer and where on the panel
    /// it was taken.
    grab: Option<(StepId, Point<Pixels>)>,
    /// The presets saved, and what is asked about them.
    presets: presets::Presets,
}

/// An equalizer open in a panel, and its panel's place among those opened
/// along the bottom of the control panel, which it keeps until it is moved.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Docked {
    id: StepId,
    slot: usize,
}

/// Where an equalizer's panel is, as its card shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    /// In front of the others, the one its card's coral outline goes with.
    Front,
    /// Open behind another.
    Behind,
    Closed,
}

impl Editors {
    /// Where the panel of the equalizer `id` is.
    pub(super) fn panel(&self, id: StepId) -> Panel {
        match self.docked.iter().rposition(|docked| docked.id == id) {
            Some(place) if place + 1 == self.docked.len() => Panel::Front,
            Some(_) => Panel::Behind,
            None => Panel::Closed,
        }
    }

    /// Bring the panel of the equalizer `id` in front of the others, opening
    /// it when it is closed: where it was moved to before, or else in the
    /// first place along the bottom no other panel holds.
    fn raise(&mut self, id: StepId) {
        let opened = match self.docked.iter().position(|docked| docked.id == id) {
            Some(place) => self.docked.remove(place),
            None => {
                let held = self
                    .docked
                    .iter()
                    .filter(|docked| !self.at.contains_key(&docked.id))
                    .map(|docked| docked.slot)
                    .collect::<Vec<_>>();
                Docked {
                    id,
                    slot: (0..).find(|slot| !held.contains(slot)).unwrap_or_default(),
                }
            }
        };
        self.docked.push(opened);
    }

    /// Close the panel of the equalizer `id`, letting go of it if it is held.
    fn close(&mut self, id: StepId) {
        self.docked.retain(|docked| docked.id != id);
        self.grab = self.grab.filter(|(held, _)| *held != id);
    }
}
