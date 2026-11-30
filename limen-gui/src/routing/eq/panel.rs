//! The panels equalizers are edited in inside the control panel, each opened
//! from the button on its equalizer's card: the editor its window holds,
//! under a header that is the bar it is moved by and names the equalizer,
//! with a button that moves it out into a window of its own and one that
//! closes it. They float over whatever page is shown, which stays usable
//! around them, one for each equalizer opened, along the bottom from the
//! right: side by side while they fit, and past that each a step to the left
//! of the one it would cover, never higher, so the top of the diagram's
//! cards stays in sight. The selected equalizer's panel comes in front of
//! the others and wears the coral outline its card does, and its card's
//! button is lit, so one card and one panel are marked and it is plain which
//! equalizer it edits. Pressing a panel, or its card's button, selects its
//! equalizer; the button of one whose equalizer is not selected stays
//! pressed.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::StepId;

use super::editor::editor;
use super::presets::refresh;
use super::{Docked, Panel};
use crate::a11y;
use crate::app::AppView;
use crate::routing::diagram::CAPTION;
use crate::routing::drop::name;

/// How large a panel is, when the control panel has room for it: low enough
/// that, opened along the bottom, the top of the diagram's cards stays in
/// sight, and with it the mark on its equalizer's.
const SIZE: (f32, f32) = (560., 360.);
/// How far it keeps from the control panel's edges.
const MARGIN: f32 = 12.;
/// How tall the control panel's title bar is, which it keeps below.
const TITLE_BAR: f32 = 48.;
/// How tall its header is.
const HEADER: f32 = 36.;
/// How far to the left of the panel it would cover one that does not fit
/// beside the others opens: as far as a header is tall, which leaves that
/// one's close button in sight.
const CASCADE: f32 = HEADER;

/// Edit the equalizer `id` in its panel, in front of the others, moving it
/// out of its window when one is open: an equalizer is edited in one place
/// at a time. Its card's button reaches its card too, which selects it.
pub(in crate::routing) fn dock(view: &mut AppView, id: StepId, cx: &mut Context<AppView>) {
    let editors = &mut view.routing_editors;
    if let Some(window) = editors.windows.remove(&id) {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    editors.raise(id);
    refresh(view);
}

/// The panels, from the one at the back to the one in front, which is the
/// selected equalizer's when it has one, each while the rack holds its
/// equalizer; and, while any is open, what moves the one
/// whose header is held, wherever the pointer goes, not only over the
/// panel, which may lag a frame behind it.
pub(crate) fn floating(
    view: &AppView,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Vec<AnyElement> {
    let mut panels = view
        .routing_editors
        .docked
        .iter()
        .filter_map(|docked| {
            let shown = match view.routing.selection == Some(docked.id) {
                true => Panel::Lit,
                false => Panel::Open,
            };
            panel(view, *docked, shown, window, cx)
        })
        .collect::<Vec<_>>();
    if panels.is_empty() {
        return panels;
    }
    let app = cx.entity().downgrade();
    let following = canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let released = app.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                _ = app.update(cx, |this, cx| {
                    let editors = &mut this.routing_editors;
                    let Some((id, grab)) = editors.grab else {
                        return;
                    };
                    match event.pressed_button {
                        Some(MouseButton::Left) => {
                            editors.at.insert(id, event.position - grab);
                        }
                        // Let go where no release reached the window.
                        Some(
                            MouseButton::Right | MouseButton::Middle | MouseButton::Navigate(_),
                        )
                        | None => editors.grab = None,
                    }
                    cx.notify();
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                _ = released.update(cx, |this, cx| {
                    if this.routing_editors.grab.take().is_some() {
                        cx.notify();
                    }
                });
            });
        },
    )
    .absolute()
    .size_0();
    panels.push(following.into_any_element());
    panels
}

/// The panel of the equalizer `docked`, `shown` lit, as the selected
/// equalizer's, or not, while the rack holds it.
fn panel(
    view: &AppView,
    Docked { id, slot }: Docked,
    shown: Panel,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Option<AnyElement> {
    let editors = &view.routing_editors;
    let label = view.routing.rack.as_ref()?.step(id).map(name)?;
    let body = editor(view, id, &view.routing_inputs.preset, cx)?;
    let viewport = window.viewport_size();
    let (wide, tall) = (viewport.width.as_f32(), viewport.height.as_f32());
    let (width, height) = (
        SIZE.0.min(wide - 2. * MARGIN),
        SIZE.1.min(tall - TITLE_BAR - 2. * MARGIN),
    );
    // In its place along the bottom until it is moved, the first in the
    // right corner; and kept inside the control panel however it is resized
    // since.
    let columns = (((wide - MARGIN) / (width + MARGIN)).floor() as usize).max(1);
    let (column, row) = (slot % columns, slot / columns);
    let at = editors.at.get(&id).copied().unwrap_or_else(|| {
        point(
            px(wide - MARGIN - width - column as f32 * (width + MARGIN) - row as f32 * CASCADE),
            px(tall - MARGIN - height),
        )
    });
    let origin = point(
        px(at
            .x
            .as_f32()
            .clamp(MARGIN, (wide - width - MARGIN).max(MARGIN))),
        px(at.y.as_f32().clamp(
            TITLE_BAR + MARGIN,
            (tall - height - MARGIN).max(TITLE_BAR + MARGIN),
        )),
    );
    let theme = cx.theme();
    // Coral, on its outline and its mark, only while its equalizer is
    // selected, as on its card.
    let (outline, mark) = match shown {
        Panel::Lit => (theme.primary, theme.primary),
        Panel::Open | Panel::Closed => (theme.border, theme.muted_foreground),
    };
    let key = |part: &str| SharedString::from(format!("eq-{id}-{part}"));
    let (out, close, hint) = (
        rust_i18n::t!("routing.own_window").to_string(),
        rust_i18n::t!("action.close").to_string(),
        rust_i18n::t!("routing.drag_to_move").to_string(),
    );
    // The bar the panel is moved by: a grip, as a step's, then the mark on
    // its equalizer's card's button, coral while it is selected, and the
    // equalizer's name, with no fill, as it is not a button.
    let header = div()
        .id(key("panel-header"))
        .h_flex()
        .items_center()
        .gap_1()
        .h(px(HEADER))
        .flex_shrink_0()
        .pl_2()
        .pr_1()
        .border_b_1()
        .border_color(theme.border)
        .cursor_grab()
        .child(
            div()
                .id(key("panel-grip"))
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::GripHorizontal).small())
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .test_support()
                .accessibility_id(key("panel-grip")),
        )
        .child(
            Icon::new(IconName::PictureInPicture2)
                .small()
                .text_color(mark),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(rems(CAPTION))
                .font_medium()
                .text_color(theme.foreground)
                .child(label.clone()),
        )
        .child(
            a11y::button(key("panel-out"))
                .ghost()
                .xsmall()
                .icon(IconName::ExternalLink)
                .tooltip(out.clone())
                .accessibility_label(out)
                .on_click(cx.listener(move |this, _, _, cx| {
                    super::window::open(this, id, cx);
                    cx.notify();
                })),
        )
        .child(
            a11y::button(key("panel-close"))
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .tooltip(close.clone())
                .accessibility_label(close)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.routing_editors.close(id);
                    cx.notify();
                })),
        )
        // Held, the panel follows the pointer from where it was taken. Only
        // once it moves is it where it was put rather than in its place
        // along the bottom, which a press alone leaves it holding.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.routing_editors.grab = Some((id, event.position - origin));
                cx.notify();
            }),
        )
        .test_support()
        .accessibility_id(key("panel-header"));
    Some(
        div()
            .id(key("panel"))
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(px(width))
            .h(px(height))
            .v_flex()
            .rounded_xl()
            .border_1()
            .border_color(outline)
            .bg(theme.background)
            .shadow_md()
            .overflow_hidden()
            // Nothing under it, a page or a panel behind, is hovered,
            // clicked, or scrolled through it.
            .occlude()
            // Pressed anywhere, it selects its equalizer, and so comes in
            // front of the others, before what is pressed sees the press.
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                if this.routing.selection != Some(id) {
                    this.routing.selection = Some(id);
                    cx.notify();
                }
            }))
            .child(header)
            .child(div().flex_1().min_h_0().v_flex().p_4().child(body))
            .test_support()
            .accessibility_id(key("panel"))
            .role(Role::Group)
            .aria_label(label)
            .aria_selected(match shown {
                Panel::Lit => true,
                Panel::Open | Panel::Closed => false,
            })
            .into_any_element(),
    )
}
