//! A plugin, a gain, or an equalizer on the diagram, drawn as DESIGN.md's
//! connector tile, on canvas behind a hairline, the coral focus ring when
//! selected. Along its top, on one line: the grip, the one place it is
//! dragged from; a plugin's on/off switch, as a device's activator leads its
//! title; its name; and the wrench and "×" in the corner, all always there.
//! Under the name, and starting where it does, a plugin's status pills, a
//! gain's slider, or the curve an equalizer's bands make. Hovered, a darker
//! hairline and the "+" on its sides and under it.

use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme, Icon, Selectable, Sizable, StyledExt, button::ButtonVariants,
};
use gpui_kit::*;
use plugin_graph::{ChainRef, Place, Sidechain, Step, StepId};

use super::diagram::{CAPTION, CARD_HEIGHT, CARD_WIDTH, PLUS, STRIP, reveal, shown};
use super::drop::{Preview, label, name, target};
use super::eq::{Look, Panel, response, shown_bands};
use super::level::fader;
use super::menu::step_menu;
use super::picker::add_button;
use super::setting::Level;
use super::state::Dragged;
use crate::a11y;
use crate::app::AppView;

/// How far the corners' controls sit in from the card's edges.
const INSET: f32 = 6.;
/// How wide and tall a grip is, and the corner's buttons.
const GRIP: f32 = 20.;
/// How wide each of the corner's buttons is.
const BUTTON: f32 = 20.;
/// How tall the line of the name is, centred on the grip's: a little taller
/// than the grip, for the name's own line and the field it is renamed in.
const LINE: f32 = 24.;
/// Where what follows the grip starts: a plugin's switch, or the name.
const LEAD: f32 = INSET + GRIP + 4.;
/// How wide and tall a small switch is.
const SWITCH: (f32, f32) = (28., 16.);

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
        Step::Gain { .. } | Step::Eq { .. } | Step::Parallel { .. } => Vec::new(),
    };
    div()
        .h_flex()
        .gap_1()
        .min_w_0()
        .overflow_hidden()
        .children(badges)
}

/// The wrench and "×" in a step's top right corner, always there; before
/// them, on an equalizer, the button that edits it in a panel over the page,
/// or brings its panel in front of the others.
pub(super) fn corner(view: &AppView, step: &Step, cx: &mut Context<AppView>) -> Div {
    let id = step.id();
    let remove = rust_i18n::t!("routing.remove_step", name = label(step)).to_string();
    let here = match step {
        Step::Eq { .. } => {
            let words = rust_i18n::t!("routing.edit_here").to_string();
            // Pressed while its equalizer is in a panel, and lit while that
            // panel is in front.
            let button = a11y::button(format!("edit-here-{id}"));
            let button = match view.routing_editors.panel(id) {
                Panel::Front => button.primary().selected(true).toggled(true),
                Panel::Behind => button.ghost().selected(true).toggled(true),
                Panel::Closed => button.ghost().toggled(false),
            };
            Some(
                button
                    .xsmall()
                    .icon(IconName::PictureInPicture2)
                    .tooltip(words.clone())
                    .accessibility_label(words)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        super::eq::dock(this, id, cx);
                        cx.notify();
                    })),
            )
        }
        Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. } => None,
    };
    div()
        .h_flex()
        .children(here)
        .child(step_menu(view, step, cx))
        .child(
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

/// The grip a step called `label` is dragged by, the one place it is picked
/// up from: its dots and the grabbing hand over them say so, as its tooltip
/// does in words. Hovered, the dots darken; it has no fill, as it is not a
/// button.
pub(super) fn grip(id: StepId, label: String, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (rest, hovered) = (theme.muted_foreground, theme.foreground);
    let grip_id = SharedString::from(format!("grip-{id}"));
    let hint = rust_i18n::t!("routing.drag_to_move").to_string();
    div()
        .id(grip_id.clone())
        .flex_shrink_0()
        .size(px(GRIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_grab()
        .text_color(rest)
        .hover(move |style| style.text_color(hovered))
        .child(Icon::new(IconName::GripVertical).small())
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        .on_drag(Dragged(id), move |_, _, _, cx| {
            cx.new(|_| Preview(label.clone()))
        })
        .test_support()
        .accessibility_id(grip_id)
}

/// The hairline of a step under the pointer, darker than at rest.
pub(super) fn lifted(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.6)
}

/// A selected step's border: coral, with a soft coral ring outside it, as
/// DESIGN.md marks a focused field.
pub(super) fn ring(selected: bool, cx: &App) -> Vec<BoxShadow> {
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

/// A plugin, a gain, or an equalizer, as a connector tile: a plugin's name
/// and status, a gain's slider, or an equalizer's curve, selected by a click,
/// a plugin or an equalizer opened by a double click, and any of them renamed
/// by one on its name; the "+" on its sides and under it, its corner, and
/// the strip under it that takes a dragged step in parallel with it.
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
    // An equalizer whose panel is in front wears the panel's coral outline.
    let docked = match view.routing_editors.panel(id) {
        Panel::Front => true,
        Panel::Behind | Panel::Closed => false,
    };
    // Hovered, the hairline of a card neither selected, docked, nor failed
    // darkens, as a tile's that can be picked up: no fill or shadow, which
    // would make it read as a button.
    let (border, hovered) = match (selected || docked, failed) {
        (true, _) => (theme.primary, theme.primary),
        (false, true) => (theme.danger, theme.danger),
        (false, false) => (theme.border, lifted(cx)),
    };
    // What it goes by on its card, and, as assistive technology tells it
    // apart, with a gain's level.
    let (called, label) = (name(step), label(step));
    // How many buttons its corner holds: an equalizer's has one more.
    let buttons = match step {
        Step::Eq { .. } => 3.,
        Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. } => 2.,
    };
    // A plugin that is off keeps its place, its name faded.
    let ink = match step {
        Step::Plugin { plugin, .. } if !plugin.enabled => theme.muted_foreground,
        Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } | Step::Parallel { .. } => {
            theme.foreground
        }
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
                    // On the line of the grip and the name.
                    .top(px(STRIP + INSET + (GRIP - SWITCH.1) / 2.))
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
        Step::Gain { .. } | Step::Eq { .. } | Step::Parallel { .. } => None,
    };
    // The name, and what is under it, start after the switch, or, with none,
    // after the grip.
    let lead = match switch {
        Some(_) => LEAD + SWITCH.0 + 6.,
        None => LEAD,
    };
    // Under the name, a gain's slider, kept as clear of the "+" on the right
    // edge as of the one on the left, and above the one under the card, so
    // that pressing its thumb never reaches them; or a plugin's status.
    let detail = match step {
        // Past the card's own 16px on the right, as far in as it starts on
        // the left.
        Step::Gain { id, .. } => {
            fader(view, Level::Gain(*id), called.clone(), cx).pr(px(LEAD - 16.))
        }
        // What its bands do at a glance; it is edited in its window or panel.
        Step::Eq { id, bands, .. } => div().relative().h(px(20.)).mr_2().child(response(
            shown_bands(view, *id, bands, cx),
            Look::Card,
            cx,
        )),
        Step::Plugin { .. } | Step::Parallel { .. } => badges(view, step, cx),
    };
    // Only as wide as its text, which is all a double click renames from.
    let named = SharedString::from(format!("name-{id}"));
    let title = div()
        .id(named.clone())
        .min_w_0()
        // Capitals sit low in their line: lifted 1px, they centre on the
        // grip and the corner's icons.
        .relative()
        .top(px(-1.))
        .text_base()
        .font_medium()
        .text_color(ink)
        .truncate()
        .child(called.clone());
    // A plugin's, a gain's, or an equalizer's name, double-clicked, is
    // renamed in place rather than opening it, as a double click on the rest
    // of its card does.
    let title = match step {
        Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => {
            title.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    cx.stop_propagation();
                    this.routing.selection = Some(id);
                    super::naming::start(this, id, window, cx);
                    cx.notify();
                }
            }))
        }
        Step::Parallel { .. } => title,
    }
    .test_support()
    .accessibility_id(named)
    .role(Role::Label)
    .aria_label(called);
    let element_id = SharedString::from(format!("step-{id}"));
    let body = div()
        .id(element_id.clone())
        .w(px(CARD_WIDTH))
        .h(px(CARD_HEIGHT))
        .v_flex()
        .gap_2()
        .pl(px(lead))
        .pr_4()
        // The name's line centred on the grip's.
        .pt(px(INSET + (GRIP - LINE) / 2.))
        .rounded_xl()
        .border_1()
        .border_color(border)
        .hover(move |style| style.border_color(hovered))
        .shadow(ring(selected, cx))
        .bg(theme.background)
        .child(
            div()
                .h(px(LINE))
                .flex()
                .items_center()
                // Clear of the corner's controls by 4px, past the card's
                // own 16px padding.
                .pr(px(INSET + BUTTON * buttons - 12.))
                .child(match view.routing.renaming == Some(id) {
                    // Renamed in place, from its wrench or its name.
                    true => Input::new(&view.routing_inputs.rename)
                        .xsmall()
                        .id(SharedString::from(format!("rename-{id}")))
                        .accessibility_id(SharedString::from(format!("rename-{id}")))
                        .aria_label(rust_i18n::t!("routing.rename").to_string())
                        .into_any_element(),
                    false => title.into_any_element(),
                }),
        )
        .child(detail)
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // Not the diagram's click, which would let go of it again.
            cx.stop_propagation();
            this.routing.selection = Some(id);
            if event.click_count() == 2 {
                let request = this.open_editor(id, cx);
                this.send_audio(request);
            }
            cx.notify();
        }))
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
            ]
            .into_iter()
            .map(|control| reveal(&hover, show, control))
            .collect()
        }
    };
    let corner = div()
        .absolute()
        .right(px(INSET))
        .top(px(STRIP + INSET))
        .child(corner(view, step, cx));
    let handle = div()
        .absolute()
        .left(px(INSET))
        .top(px(STRIP + INSET))
        .child(grip(id, label.clone(), cx));
    div()
        .relative()
        .group(hover.clone())
        .v_flex()
        .flex_shrink_0()
        .pt(px(STRIP))
        .child(body)
        .child(strip)
        .children(controls)
        .child(corner)
        .child(handle)
        .children(switch)
}
