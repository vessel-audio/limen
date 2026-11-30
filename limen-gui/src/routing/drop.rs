//! Dragging steps and plugins onto the diagram: what follows the pointer,
//! the drop targets that show where it would land, and the line that says
//! what letting go would do.

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;
use plugin_graph::{ChainRef, Place, Rack, Step};

use super::setting::decibels;
use super::state::Dragged;
use crate::app::AppView;

/// What follows the pointer while something is dragged: its name, on an
/// ink pill, lifted by the one faint shadow DESIGN.md allows.
pub(super) struct Preview(pub String);

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_full()
            .bg(cx.theme().foreground)
            .text_color(cx.theme().background)
            .text_sm()
            .font_medium()
            .shadow_sm()
            .child(self.0.clone())
    }
}

/// `base` as a drop target for `place`: it lights up while something is
/// dragged over it, tells the page what letting go would do, and does it.
pub(super) fn target(
    base: Stateful<Div>,
    place: Place,
    cx: &mut Context<AppView>,
) -> ObservedElement<Stateful<Div>> {
    let primary = cx.theme().primary;
    base.drag_over::<Dragged>(move |style, _, _, _| style.bg(primary.opacity(0.15)))
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                let over = event.bounds.contains(&event.event.position);
                match (over, this.routing.hovered == Some(place)) {
                    (true, false) => {
                        this.routing.hovered = Some(place);
                        cx.notify();
                    }
                    (false, true) => {
                        this.routing.hovered = None;
                        cx.notify();
                    }
                    (true, true) | (false, false) => {}
                }
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
            let request = this.routing.drop_at(dragged, place);
            this.send_audio(request);
            cx.notify();
        }))
        .test_support()
}

/// What a step goes by: a gain's or an equalizer's name, the one it was
/// given, if any, or else what it is.
pub(super) fn name(step: &Step) -> String {
    match step {
        Step::Plugin { plugin, .. } => plugin.name.clone(),
        Step::Gain { name, .. } => name
            .clone()
            .unwrap_or_else(|| rust_i18n::t!("routing.gain").to_string()),
        Step::Eq { name, .. } => name
            .clone()
            .unwrap_or_else(|| rust_i18n::t!("routing.eq").to_string()),
        Step::Parallel { .. } => rust_i18n::t!("routing.group").to_string(),
    }
}

/// What a step is called where it is told apart from the rest, as by
/// assistive technology: its name, and after a gain's, its level.
pub(super) fn label(step: &Step) -> String {
    match step {
        Step::Gain { db, .. } => format!("{} {}", name(step), decibels(*db)),
        Step::Plugin { .. } | Step::Eq { .. } | Step::Parallel { .. } => name(step),
    }
}

/// What letting go over `place` would do, in words.
pub(super) fn describe(rack: &Rack, place: Place) -> String {
    let named = |id| rack.step(id).map(label).unwrap_or_default();
    match place {
        Place::Series { chain, index } => {
            let series = rack.chain(chain).unwrap_or_default();
            match (
                index.checked_sub(1).and_then(|before| series.get(before)),
                series.get(index),
            ) {
                (Some(before), _) => {
                    rust_i18n::t!("routing.series_after", name = label(before)).to_string()
                }
                (None, Some(after)) => {
                    rust_i18n::t!("routing.series_before", name = label(after)).to_string()
                }
                (None, None) => match chain {
                    ChainRef::Main => rust_i18n::t!("routing.series_only").to_string(),
                    ChainRef::Branch { .. } => rust_i18n::t!("routing.series_dry").to_string(),
                },
            }
        }
        Place::ParallelWith(id) => {
            rust_i18n::t!("routing.parallel_with", name = named(id)).to_string()
        }
        Place::NewBranch(_) => rust_i18n::t!("routing.new_branch").to_string(),
    }
}
