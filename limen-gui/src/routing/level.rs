//! The levels on the diagram, a gain's and each branch's volume, as the
//! kit's slider with the decibels beside it. A slider runs ahead of the
//! rack while it is held and is saved once, where it is let go; one moved by
//! assistive technology is saved as it moves. Otherwise it shows what the
//! rack holds, so a refused save puts it back. A double click puts a level
//! back at 0 dB.

use std::collections::HashMap;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;

use super::diagram::CAPTION;
use super::state::Level;
use crate::app::AppView;

/// A level's slider, and what follows it.
struct Fader {
    slider: Entity<SliderState>,
    _observing: Subscription,
}

/// The sliders of the levels in the rack, each living as long as its level.
#[derive(Default)]
pub struct Levels(HashMap<Level, Fader>);

/// Decibels as the diagram shows them. A slider rounding up to zero stops at
/// -0, which is shown as +0.
pub(super) fn decibels(db: f32) -> String {
    format!("{:+.0} dB", db + 0.)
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
                if view.routing.turning != Some(level) && shown != db {
                    fader
                        .slider
                        .update(cx, |slider, cx| slider.set_value(db, window, cx));
                }
            }
            None => {
                let range = level.range();
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(*range.start())
                        .max(*range.end())
                        .step(1.)
                        .default_value(db)
                });
                // Held, a move only redraws the decibels; otherwise it came
                // from the rack, which saves nothing, or from assistive
                // technology, which is saved.
                let observing = cx.observe(&slider, move |this, slider, cx| {
                    if this.routing.turning != Some(level) {
                        let request = this.routing.set_level(level, slider.read(cx).value().end());
                        this.send_audio(request);
                    }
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
/// decibels it is at beside it; a double click on either puts it back at
/// 0 dB, where a new gain and a new branch start.
pub(super) fn fader(view: &AppView, level: Level, label: String, cx: &Context<AppView>) -> Div {
    let Levels(faders) = &view.routing_levels;
    let Some(Fader { slider, .. }) = faders.get(&level) else {
        return div();
    };
    let key = match level {
        Level::Gain(id) => format!("gain-{id}"),
        Level::Branch(group, branch) => format!("volume-{group}-{branch}"),
    };
    let shown = decibels(slider.read(cx).value().end());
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
                let request = this.routing.set_level(level, 0.);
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
            div()
                .id(level_id.clone())
                .flex_shrink_0()
                // As wide as its widest, "-48 dB", so the slider keeps its
                // length while it is dragged.
                .w(px(48.))
                .flex()
                .justify_end()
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
