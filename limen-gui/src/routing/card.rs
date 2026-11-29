//! A plugin or a gain on the diagram, drawn as DESIGN.md's connector tile:
//! its name and status pills on canvas behind a hairline, the coral focus
//! ring when selected; a plugin's on/off switch before its name, always
//! there, as a device's activator leads its title; and, hovered, the "+" on
//! its sides and under it and the wrench and "×" in its corner.

use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::{ChainRef, Place, Sidechain, Step};

use super::diagram::{CAPTION, CARD_HEIGHT, CARD_WIDTH, PLUS, STRIP, reveal, shown};
use super::drop::{Preview, name, target};
use super::menu::step_menu;
use super::picker::add_button;
use super::state::Dragged;
use crate::a11y;
use crate::app::AppView;
use crate::bridge::AudioRequest;

/// How far the corner's controls sit in from the card's top right edges.
const INSET: f32 = 6.;
/// How wide the wrench and "×" are side by side.
const CORNER: f32 = 40.;
/// Where a plugin's switch starts, clear of the "+" laid over the card's
/// left edge.
const LEAD: f32 = 28.;
/// How wide a small switch is.
const SWITCH: f32 = 28.;

/// A step's status as DESIGN.md's badge pills: keyed from the microphone;
/// and why it failed, in the error colour. Whether it is on is its switch's
/// to show.
fn badges(view: &AppView, step: &Step, cx: &App) -> Div {
    let theme = cx.theme();
    let pill = |text: String| {
        div()
            .flex_shrink_0()
            .px_2()
            .rounded_full()
            .bg(theme.accent)
            .text_color(theme.foreground)
            .text_size(rems(CAPTION))
            .font_medium()
            .child(text)
            .into_any_element()
    };
    let badges = match step {
        Step::Plugin { id, plugin } => {
            let problem = view
                .routing
                .status(*id)
                .and_then(|status| status.problem.clone());
            (plugin.sidechain == Sidechain::On)
                .then(|| pill(rust_i18n::t!("routing.keyed").to_string()))
                .into_iter()
                .chain(problem.map(|problem| {
                    // Why it failed, which assistive technology reads too.
                    let id = SharedString::from(format!("problem-{id}"));
                    div()
                        .id(id.clone())
                        .test_support()
                        .accessibility_id(id)
                        .role(Role::Label)
                        .aria_label(problem.clone())
                        .min_w_0()
                        .truncate()
                        .text_size(rems(CAPTION))
                        .text_color(theme.danger)
                        .child(problem)
                        .into_any_element()
                }))
                .collect::<Vec<_>>()
        }
        Step::Gain { .. } | Step::Parallel { .. } => Vec::new(),
    };
    div()
        .h_flex()
        .gap_1()
        .min_w_0()
        .overflow_hidden()
        .children(badges)
}

/// The wrench and "×" in a step's top right corner.
pub(super) fn corner(view: &AppView, step: &Step, cx: &mut Context<AppView>) -> Div {
    let id = step.id();
    let remove = rust_i18n::t!("routing.remove_step", name = name(step)).to_string();
    div().h_flex().child(step_menu(view, step, cx)).child(
        a11y::button(format!("remove-{id}"))
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .tooltip(remove.clone())
            .accessibility_label(remove)
            .on_click(cx.listener(move |this, _, _, cx| {
                let request = this.routing.remove(id);
                this.send_audio(request);
                cx.notify();
            })),
    )
}

/// A selected step's border: coral, with a soft coral ring outside it, as
/// DESIGN.md marks a focused field.
fn ring(selected: bool, cx: &App) -> Vec<BoxShadow> {
    match selected {
        true => vec![BoxShadow {
            color: cx.theme().primary.opacity(0.15),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(3.),
            inset: false,
        }],
        false => Vec::new(),
    }
}

/// A plugin or a gain, as a connector tile: its name and status, selected
/// by a click and opened by a double click; the "+" on its sides and under
/// it, its corner, and the strip under it that takes a dragged step in
/// parallel with it.
pub(super) fn card(
    view: &AppView,
    step: &Step,
    (chain, index): (ChainRef, usize),
    dragging: bool,
    cx: &mut Context<AppView>,
) -> Div {
    let id = step.id();
    let theme = cx.theme();
    let selected = view.routing.selection == Some(id);
    let failed = view
        .routing
        .status(id)
        .is_some_and(|status| status.problem.is_some());
    let border = match (selected, failed) {
        (true, _) => theme.primary,
        (false, true) => theme.danger,
        (false, false) => theme.border,
    };
    let label = name(step);
    let plugin = matches!(step, Step::Plugin { .. });
    // A plugin that is off keeps its place, its name faded.
    let ink = match step {
        Step::Plugin { plugin, .. } if !plugin.enabled => theme.muted_foreground,
        Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. } => theme.foreground,
    };
    // A plugin's switch, before its name whether or not the card is hovered,
    // so the corner holds only what hovering brings.
    let switch = match step {
        Step::Plugin { plugin, .. } => {
            let words = rust_i18n::t!("routing.enabled").to_string();
            Some(
                div()
                    .absolute()
                    .left(px(LEAD))
                    .top(px(STRIP + (CARD_HEIGHT - 16.) / 2.))
                    .child(
                        Switch::new(SharedString::from(format!("enabled-{id}")))
                            .xsmall()
                            .checked(plugin.enabled)
                            .tooltip(words.clone())
                            .accessibility_label(words)
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                let request = this.routing.toggle_enabled(id);
                                this.send_audio(request);
                                cx.notify();
                            })),
                    ),
            )
        }
        Step::Gain { .. } | Step::Parallel { .. } => None,
    };
    // The name and pills start after the switch, or, with none, clear of the
    // "+" on the edge.
    let lead = match switch {
        Some(_) => LEAD + SWITCH + 8.,
        None => 24.,
    };
    let element_id = SharedString::from(format!("step-{id}"));
    let body = div()
        .id(element_id.clone())
        .w(px(CARD_WIDTH))
        .h(px(CARD_HEIGHT))
        .v_flex()
        .justify_center()
        .gap_1()
        .pl(px(lead))
        .pr_4()
        .rounded_xl()
        .border_1()
        .border_color(border)
        .shadow(ring(selected, cx))
        .bg(theme.background)
        .cursor_pointer()
        .child(
            div()
                // Clear of the corner's controls by 4px, past the card's
                // own 16px padding.
                .pr(px(INSET + CORNER - 12.))
                .text_base()
                .font_medium()
                .text_color(ink)
                .truncate()
                .child(label.clone()),
        )
        .child(badges(view, step, cx))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // Not the diagram's click, which would let go of it again.
            cx.stop_propagation();
            this.routing.selection = Some(id);
            if plugin && event.click_count() == 2 {
                this.send_audio(Some(AudioRequest::OpenEditor { node: id }));
            }
            cx.notify();
        }))
        .on_drag(Dragged(id), {
            let label = label.clone();
            move |_, _, _, cx| cx.new(|_| Preview(label.clone()))
        })
        .test_support()
        .accessibility_id(element_id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(match selected {
            true => Toggled::True,
            false => Toggled::False,
        });
    let strip = target(
        div()
            .id(SharedString::from(format!("parallel-{id}")))
            .w(px(CARD_WIDTH))
            .h(px(STRIP))
            .rounded_sm()
            .flex()
            .items_center()
            .children(match dragging {
                true => Some(
                    div()
                        .h(px(2.))
                        .w_full()
                        .rounded_full()
                        .bg(cx.theme().muted_foreground.opacity(0.45)),
                ),
                false => None,
            }),
        Place::ParallelWith(id),
        cx,
    );
    let (before, after, beside) = (
        Place::Series { chain, index },
        Place::Series {
            chain,
            index: index + 1,
        },
        Place::ParallelWith(id),
    );
    let hover = SharedString::from(format!("step-{id}-hover"));
    let show = shown(view, id, &[before, after, beside]);
    let controls = match dragging {
        true => Vec::new(),
        false => {
            let middle = STRIP + (CARD_HEIGHT - PLUS) / 2.;
            vec![
                div()
                    .absolute()
                    .left(px(-PLUS / 2.))
                    .top(px(middle))
                    .child(add_button(
                        view,
                        format!("add-before-{id}"),
                        rust_i18n::t!("routing.add_before", name = label.clone()).to_string(),
                        before,
                        cx,
                    )),
                div()
                    .absolute()
                    .right(px(-PLUS / 2.))
                    .top(px(middle))
                    .child(add_button(
                        view,
                        format!("add-after-{id}"),
                        rust_i18n::t!("routing.add_after", name = label.clone()).to_string(),
                        after,
                        cx,
                    )),
                div()
                    .absolute()
                    .left(px((CARD_WIDTH - PLUS) / 2.))
                    .top(px(STRIP + CARD_HEIGHT - PLUS / 2.))
                    .child(add_button(
                        view,
                        format!("add-parallel-{id}"),
                        rust_i18n::t!("routing.add_parallel", name = label.clone()).to_string(),
                        beside,
                        cx,
                    )),
                div()
                    .absolute()
                    .right(px(INSET))
                    .top(px(STRIP + INSET))
                    .child(corner(view, step, cx)),
            ]
            .into_iter()
            .map(|control| reveal(&hover, show, control))
            .collect()
        }
    };
    div()
        .relative()
        .group(hover.clone())
        .v_flex()
        .flex_shrink_0()
        .pt(px(STRIP))
        .child(body)
        .child(strip)
        .children(controls)
        .children(switch)
}
