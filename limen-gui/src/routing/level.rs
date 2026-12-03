//! The levels on the diagram, a gain's, each branch's volume, and each
//! equalizer band's frequency, gain, and Q, as the kit's slider with the
//! value beside it. A slider runs ahead of the rack while it is held (or the
//! point on an equalizer's curve that sets it is) and is saved once, where it
//! is let go; one moved by assistive technology is saved as it moves.
//! Otherwise it shows what the rack holds, so a refused save puts it back. A
//! double click puts a level back where it starts.

use std::collections::HashMap;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::slider::{Slider, SliderScale, SliderState};
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;

use plugin_graph::Step;

use super::diagram::CAPTION;
use super::eq::shown_bands;
use super::setting::{Level, Param};
use crate::app::AppView;
use crate::bridge::AudioRequest;

/// A level's slider, and what follows it.
struct Fader {
    slider: Entity<SliderState>,
    _observing: Subscription,
}

/// The sliders of the levels in the rack, each living as long as its level.
#[derive(Default)]
pub struct Levels(HashMap<Level, Fader>);

impl Levels {
    /// What the slider of `level` is at, ahead of the rack while it is held.
    pub(super) fn value(&self, level: Level, cx: &App) -> Option<f32> {
        let Levels(faders) = self;
        faders
            .get(&level)
            .map(|fader| fader.slider.read(cx).value().end())
    }

    /// Move the slider of `level` to `value`, as the point on an equalizer's
    /// curve does while it is held; nothing is saved.
    pub(super) fn show(&self, level: Level, value: f32, window: &mut Window, cx: &mut App) {
        let Levels(faders) = self;
        if let Some(fader) = faders.get(&level) {
            fader
                .slider
                .update(cx, |slider, cx| slider.set_value(value, window, cx));
        }
    }
}

/// Called as the page is drawn: a slider for each level in the rack, at what
/// the rack holds unless it is held, and none for a level that is gone.
pub(super) fn follow(view: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    let levels = view.routing.levels();
    let Levels(faders) = &mut view.routing_levels;
    faders.retain(|level, _| levels.iter().any(|(kept, _)| kept == level));
    // A slider held as its level went away is let go with it.
    view.routing.turning = view
        .routing
        .turning
        .filter(|held| levels.iter().any(|(level, _)| level == held));
    for (level, db) in levels {
        match faders.get(&level) {
            Some(fader) => {
                let shown = fader.slider.read(cx).value().end();
                if !view.routing.holds(level) && shown != db {
                    fader
                        .slider
                        .update(cx, |slider, cx| slider.set_value(db, window, cx));
                }
            }
            None => {
                let range = level.range();
                // How finely it moves, and along which scale: frequencies and
                // Qs by ratio, as they are heard, and the rest evenly.
                let (step, scale) = match level {
                    Level::Gain(_) | Level::Branch(..) => (1., SliderScale::Linear),
                    Level::Band(_, _, Param::Gain) => (0.5, SliderScale::Linear),
                    Level::Band(_, _, Param::Frequency) => (1., SliderScale::Logarithmic),
                    Level::Band(_, _, Param::Q) => (0.01, SliderScale::Logarithmic),
                };
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(*range.start())
                        .max(*range.end())
                        .scale(scale)
                        .step(step)
                        .default_value(db)
                });
                // Held, a move redraws the value, and a band's retunes its
                // equalizer in a take that is running, saving nothing;
                // otherwise it came from the rack, which saves nothing, or
                // from assistive technology, which is saved.
                let observing = cx.observe(&slider, move |this, slider, cx| {
                    let request = match (this.routing.holds(level), level) {
                        (true, Level::Band(eq, ..)) => {
                            match this.routing.rack.as_ref().and_then(|rack| rack.step(eq)) {
                                Some(Step::Eq {
                                    bands,
                                    enabled: true,
                                    ..
                                }) => Some(AudioRequest::Tune {
                                    node: eq,
                                    bands: shown_bands(this, eq, bands, cx),
                                }),
                                // Switched off, it is not heard, however its
                                // bands are set.
                                Some(
                                    Step::Eq { enabled: false, .. }
                                    | Step::Plugin { .. }
                                    | Step::Gain { .. }
                                    | Step::Parallel { .. },
                                )
                                | None => None,
                            }
                        }
                        (true, Level::Gain(_) | Level::Branch(..)) => None,
                        (false, Level::Gain(_) | Level::Branch(..) | Level::Band(..)) => {
                            this.routing.set_level(level, slider.read(cx).value().end())
                        }
                    };
                    this.send_audio(request);
                    cx.notify();
                });
                faders.insert(
                    level,
                    Fader {
                        slider,
                        _observing: observing,
                    },
                );
            }
        }
    }
}

/// The slider of `level`, called `label` to assistive technology, with the
/// value it is at beside it; a double click on either puts it back where it
/// starts: 0 dB for a new gain, branch, or band, and a band's frequency and Q
/// as a new equalizer has them.
pub(super) fn fader(view: &AppView, level: Level, label: String, cx: &Context<AppView>) -> Div {
    let Levels(faders) = &view.routing_levels;
    let Some(Fader { slider, .. }) = faders.get(&level) else {
        return div();
    };
    let key = match level {
        Level::Gain(id) => format!("gain-{id}"),
        Level::Branch(group, branch) => format!("volume-{group}-{branch}"),
        Level::Band(id, band, Param::Frequency) => format!("band-{id}-{band}-frequency"),
        Level::Band(id, band, Param::Gain) => format!("band-{id}-{band}-gain"),
        Level::Band(id, band, Param::Q) => format!("band-{id}-{band}-q"),
    };
    // As wide as its widest, so the slider keeps its length while it is
    // dragged: "-48 dB", or a band's "12.5 kHz".
    let width = match level {
        Level::Gain(_) | Level::Branch(..) => 48.,
        Level::Band(..) => 64.,
    };
    let shown = level.shown(slider.read(cx).value().end());
    // Let go anywhere: the level is saved where the slider stopped.
    let release = {
        let slider = slider.clone();
        move |this: &mut AppView, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<AppView>| {
            if this.routing.turning == Some(level) {
                this.routing.turning = None;
                let request = this.routing.set_level(level, slider.read(cx).value().end());
                this.send_audio(request);
                cx.notify();
            }
        }
    };
    let (slider_id, level_id) = (
        SharedString::from(format!("{key}-slider")),
        SharedString::from(key),
    );
    let value = div()
        .id(level_id.clone())
        .flex_shrink_0()
        .w(px(width))
        .flex();
    // A gain's next to its slider, the room it leaves going before its
    // card's switch; the rest end their column, as an editor's line up.
    let value = match level {
        Level::Gain(_) => value.justify_start(),
        Level::Branch(..) | Level::Band(..) => value.justify_end(),
    };
    div()
        .h_flex()
        .items_center()
        .gap_2()
        // From the capture, so the slider never takes the second press for a
        // move; the slider follows the rack once it is drawn.
        .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if event.button == MouseButton::Left && event.click_count == 2 {
                cx.stop_propagation();
                this.routing.turning = None;
                let request = this.routing.set_level(level, level.rest());
                this.send_audio(request);
                cx.notify();
            }
        }))
        .child(
            div()
                .id(slider_id.clone())
                .flex_1()
                .min_w_0()
                // Held from the capture, before the slider's thumb keeps the
                // press to itself, so the diagram never takes it for a step
                // being dragged.
                .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    match event.button {
                        MouseButton::Left => {
                            this.routing.turning = Some(level);
                            cx.notify();
                        }
                        MouseButton::Right | MouseButton::Middle | MouseButton::Navigate(_) => {}
                    }
                }))
                .capture_any_mouse_up(cx.listener(release.clone()))
                .on_mouse_up_out(MouseButton::Left, cx.listener(release))
                .child(Slider::new(slider).accessibility_label(label))
                .test_support()
                .accessibility_id(slider_id),
        )
        .child(
            value
                .text_size(rems(CAPTION))
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(shown.clone())
                .test_support()
                .accessibility_id(level_id)
                .role(Role::Label)
                .aria_label(shown),
        )
}
