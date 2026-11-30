//! The diagram that is the routing page: the microphone, the rack's steps
//! from left to right, and the recognizer, wired together with the signal
//! flowing along the wires. Steps in series sit side by side; a parallel
//! group stacks its branches between the bus that splits the signal into
//! them and the one that merges it again, each branch ending in its volume.
//!
//! Everything is done on the diagram itself. Each step always shows a wrench
//! for its menu and a "×" to remove it. Hovering a step darkens its outline,
//! under a grabbing hand, and shows a "+" on each side where a plugin can go
//! (and under a card, to add one in parallel); a clicked step keeps them
//! shown. Steps are dragged to move them: a gap takes a step in series, the
//! strip under a step takes it in parallel, and the foot of a group adds a
//! branch, which a line at the top of the diagram says while dragging.
//!
//! The look follows DESIGN.md: the diagram is a soft cream card; the
//! microphone, the recognizer, the steps, and each branch's volume are
//! hairline-bordered canvas tiles like its connector tiles, never the
//! surface-card tone, which in dark mode is the diagram's own, and so is a
//! group's box; a selected step wears the coral focus ring, and a "+" is its
//! circular icon button, at 24px rather than 36px, as there are many.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme, Icon, StyledExt};
use gpui_kit::*;
use plugin_graph::{ChainRef, Place, Rack, Step, StepId};

use super::card::card;
use super::drop::{describe, target};
use super::flow::{flowing, wire};
use super::group::group;
use super::picker::add_button;
use crate::a11y;
use crate::app::AppView;

/// Wide enough for a name between a plugin's switch and the corner's wrench
/// and "×".
pub(super) const CARD_WIDTH: f32 = 196.;
pub(super) const CARD_HEIGHT: f32 = 76.;
/// How wide the gap between two steps in series is: room for half a "+" from
/// each side.
pub(super) const GAP: f32 = 48.;
/// How tall the strip under a step or a group is.
pub(super) const STRIP: f32 = 18.;
/// The diameter of a "+", DESIGN.md's circular icon button.
pub(super) const PLUS: f32 = 24.;
/// DESIGN.md's caption size, 13px.
pub(super) const CAPTION: f32 = 0.8125;

/// What a series is called in element ids.
pub(super) fn chain_key(chain: ChainRef) -> String {
    match chain {
        ChainRef::Main => "main".to_string(),
        ChainRef::Branch { group, branch } => format!("{group}-{branch}"),
    }
}

/// Whether a step's controls show without the pointer over it: when it is
/// selected, or one of its menus is open.
pub(super) fn shown(view: &AppView, id: StepId, places: &[Place]) -> bool {
    let routing = &view.routing;
    routing.selection == Some(id)
        || routing.menu == Some(id)
        || routing
            .adding
            .as_ref()
            .is_some_and(|(_, open)| places.contains(open))
}

/// `control`, laid over its step, seen when the step is hovered or `shown`.
pub(super) fn reveal(hover: &SharedString, shown: bool, control: Div) -> Div {
    match shown {
        true => control,
        false => control
            .opacity(0.)
            .group_hover(hover.clone(), |style| style.opacity(1.)),
    }
}

pub(super) fn diagram(view: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let rack = view.routing.rack.clone().unwrap_or_default();
    // A slider's thumb and an equalizer's point are dragged too, but they
    // move no step.
    let dragging =
        cx.has_active_drag() && view.routing.turning.is_none() && view.routing.pulling.is_none();
    let theme = cx.theme();
    // What letting go would do, over the diagram rather than above it, so
    // nothing moves while it changes: a small ink pill.
    let hint = match (dragging, view.routing.hovered) {
        (true, Some(place)) => {
            let text = describe(&rack, place);
            Some(
                a11y::status("routing-hint", text.clone())
                    .absolute()
                    .top(px(12.))
                    .left(px(24.))
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(theme.foreground)
                    .text_color(theme.background)
                    .text_size(rems(CAPTION))
                    .font_medium()
                    .child(text),
            )
        }
        (true, None) | (false, _) => None,
    };
    let end = Place::Series {
        chain: ChainRef::Main,
        index: rack.steps.len(),
    };
    let area = div()
        .id("routing-diagram")
        .relative()
        // A flex row, so the rack keeps its own width and a long one
        // scrolls sideways instead of being cut off at the diagram's edge.
        // Only a sideways wheel scrolls it: a vertical one is the page's.
        .flex()
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(&view.routing_diagram)
        .rounded_2xl()
        .bg(theme.muted)
        .p_8()
        // A click on the diagram itself lets go of the selected step.
        .on_click(cx.listener(|this, _, _, cx| {
            this.routing.selection = None;
            cx.notify();
        }))
        .child(flowing(
            div()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .child(endpoint(
                    view,
                    End::Microphone,
                    Place::Series {
                        chain: ChainRef::Main,
                        index: 0,
                    },
                    dragging,
                    cx,
                ))
                .child(series(view, &rack.steps, ChainRef::Main, dragging, cx))
                .child(endpoint(view, End::Recognizer, end, dragging, cx)),
        ))
        .children(hint)
        .test_support();
    // The kit's scrollbar laid over it, as the pages lay theirs, which says
    // there is more of a long rack to the side.
    div().relative().w_full().min_w_0().child(area).child(
        div().absolute().inset_0().child(
            Scrollbar::horizontal(&view.routing_diagram)
                .mode(ScrollbarMode::Always)
                .viewport_from_layout(),
        ),
    )
}

/// Where the signal comes from and where it goes, at the diagram's ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Microphone,
    Recognizer,
}

/// The microphone or the recognizer, at either end: a tile like a step's,
/// with its icon beside its name and what it is, and the "+" on its inner edge
/// that adds a plugin next to it. The microphone's is always shown while
/// the rack is empty, which makes it the way to start.
fn endpoint(
    view: &AppView,
    end: End,
    place: Place,
    dragging: bool,
    cx: &mut Context<AppView>,
) -> Div {
    let (id, add, icon, name, caption, words) = match end {
        End::Microphone => (
            "routing-microphone",
            "add-start",
            IconName::Mic,
            rust_i18n::t!("routing.input"),
            rust_i18n::t!("routing.input_caption"),
            rust_i18n::t!("routing.add_start"),
        ),
        End::Recognizer => (
            "routing-recognizer",
            "add-end",
            IconName::Captions,
            rust_i18n::t!("routing.output"),
            rust_i18n::t!("routing.output_caption"),
            rust_i18n::t!("routing.add_end"),
        ),
    };
    let empty = view.routing.rack.as_ref().is_none_or(Rack::is_empty);
    let always = end == End::Microphone && empty;
    let hover = SharedString::from(format!("{id}-hover"));
    let plus = match dragging {
        true => None,
        false => {
            let at = div()
                .absolute()
                .top(px(STRIP + (CARD_HEIGHT - PLUS) / 2.))
                .child(add_button(view, add, words.to_string(), place, cx));
            let at = match end {
                End::Microphone => at.right(px(-PLUS / 2.)),
                End::Recognizer => at.left(px(-PLUS / 2.)),
            };
            let open = view
                .routing
                .adding
                .as_ref()
                .is_some_and(|(open, _)| open == add);
            Some(reveal(&hover, always || open, at))
        }
    };
    let theme = cx.theme();
    let tile = div()
        .id(id)
        .test_support()
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(name.to_string())
        .h(px(CARD_HEIGHT))
        .h_flex()
        .items_center()
        .gap_2()
        // The same on both sides and at both ends, as a step's card has, and
        // clear of the "+" laid over the inner edge.
        .px_6()
        .rounded_xl()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            Icon::new(icon)
                .size_5()
                .flex_shrink_0()
                .text_color(theme.muted_foreground),
        )
        .child(
            div()
                .v_flex()
                .child(
                    div()
                        .text_base()
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(name.to_string()),
                )
                .child(
                    div()
                        .text_size(rems(CAPTION))
                        .text_color(theme.muted_foreground)
                        .child(caption.to_string()),
                ),
        );
    div()
        .relative()
        .group(hover)
        .flex_shrink_0()
        .py(px(STRIP))
        .child(tile)
        .children(plus)
}

/// `steps` side by side, with a gap before, between, and after them.
pub(super) fn series(
    view: &AppView,
    steps: &[Step],
    chain: ChainRef,
    dragging: bool,
    cx: &mut Context<AppView>,
) -> Div {
    let mut row = div().h_flex().items_center().flex_shrink_0();
    for index in 0..=steps.len() {
        row = row.child(gap(view, chain, index, steps.is_empty(), dragging, cx));
        if let Some(step) = steps.get(index) {
            row = row.child(match step {
                Step::Parallel { id, branches } => {
                    group(view, *id, branches, (chain, index), dragging, cx).into_any_element()
                }
                Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => {
                    card(view, step, (chain, index), dragging, cx).into_any_element()
                }
            });
        }
    }
    row
}

/// The wire between two steps, which takes a dragged step in series there.
/// In a branch with no steps it is the dry branch itself, with a "+" to put
/// a plugin in it.
fn gap(
    view: &AppView,
    chain: ChainRef,
    index: usize,
    empty: bool,
    dragging: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let theme = cx.theme();
    let (muted, line) = (theme.muted_foreground, theme.muted_foreground.opacity(0.45));
    let place = Place::Series { chain, index };
    let marker = match dragging {
        true => Some(div().w(px(2.)).h(px(36.)).rounded_full().bg(line)),
        false => None,
    };
    let dry = match (empty, chain, dragging) {
        (true, ChainRef::Branch { group, branch }, false) => Some(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .px_2()
                .child(
                    div()
                        .text_size(rems(CAPTION))
                        .font_medium()
                        .text_color(muted)
                        .child(rust_i18n::t!("routing.dry").to_string()),
                )
                .child(add_button(
                    view,
                    format!("add-into-{group}-{branch}"),
                    rust_i18n::t!("routing.add_dry").to_string(),
                    place,
                    cx,
                )),
        ),
        (true, ChainRef::Branch { .. }, true) | (true, ChainRef::Main, _) | (false, _, _) => None,
    };
    let width = match (empty, chain) {
        (true, ChainRef::Branch { .. }) => px(GAP * 3.),
        (true, ChainRef::Main) => px(GAP * 2.),
        (false, _) => px(GAP),
    };
    let base = div()
        .id(SharedString::from(format!(
            "gap-{}-{index}",
            chain_key(chain)
        )))
        .flex_shrink_0()
        .w(width)
        .h(px(CARD_HEIGHT))
        .rounded_lg()
        .h_flex()
        .items_center()
        .child(wire(view, cx))
        .children(marker)
        .children(dry)
        .child(wire(view, cx));
    target(base, place, cx)
}
