//! The panel an equalizer is edited in inside the control panel, opened from
//! the button on its card: the editor its window holds, under a header that
//! is the bar it is moved by and names the equalizer, with a button that
//! moves it out into a window of its own and one that closes it. It floats
//! over whatever page is shown, which stays usable around it, and shows one
//! equalizer at a time. It and its equalizer's card wear the same coral
//! outline, and the button that opened it stays lit, so it is plain which
//! equalizer it edits.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::StepId;

use super::editor::editor;
use super::presets::refresh;
use crate::a11y;
use crate::app::AppView;
use crate::routing::diagram::CAPTION;
use crate::routing::drop::name;

/// How large the panel is, when the control panel has room for it: low
/// enough that, opened in its corner, the top of the diagram's cards stays
/// in sight, and with it the mark on its equalizer's.
const SIZE: (f32, f32) = (560., 360.);
/// How far it keeps from the control panel's edges.
const MARGIN: f32 = 12.;
/// How tall the control panel's title bar is, which it keeps below.
const TITLE_BAR: f32 = 48.;
/// How tall its header is.
const HEADER: f32 = 36.;

/// Edit the equalizer `id` in the panel, moving it out of its window when
/// one is open: an equalizer is edited in one place at a time.
pub(in crate::routing) fn dock(view: &mut AppView, id: StepId, cx: &mut Context<AppView>) {
    let editors = &mut view.routing_editors;
    if let Some(window) = editors.windows.remove(&id) {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    editors.docked = Some(id);
    editors.grab = None;
    refresh(view);
}

/// The panel, while an equalizer the rack holds is open in it.
pub(crate) fn floating(
    view: &AppView,
    window: &Window,
    cx: &mut Context<AppView>,
) -> Option<impl IntoElement + use<>> {
    let editors = &view.routing_editors;
    let id = editors.docked?;
    let label = view.routing.rack.as_ref()?.step(id).map(name)?;
    let body = editor(view, id, &view.routing_inputs.preset, cx)?;
    let viewport = window.viewport_size();
    let (wide, tall) = (viewport.width.as_f32(), viewport.height.as_f32());
    let (width, height) = (
        SIZE.0.min(wide - 2. * MARGIN),
        SIZE.1.min(tall - TITLE_BAR - 2. * MARGIN),
    );
    // In the bottom right corner until it is moved, and kept inside the
    // control panel however it is resized since.
    let at = editors
        .at
        .unwrap_or_else(|| point(px(wide - width), px(tall - height)));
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
    let (out, close, hint) = (
        rust_i18n::t!("routing.own_window").to_string(),
        rust_i18n::t!("action.close").to_string(),
        rust_i18n::t!("routing.drag_to_move").to_string(),
    );
    // The bar the panel is moved by: a grip, as a step's, then the coral
    // mark its equalizer's card wears and the equalizer's name, with no
    // fill, as it is not a button.
    let header = div()
        .id("eq-panel-header")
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
                .id("eq-panel-grip")
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::GripHorizontal).small())
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx)),
        )
        .child(
            Icon::new(IconName::PictureInPicture2)
                .small()
                .text_color(theme.primary),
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
            a11y::button("eq-panel-out")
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
            a11y::button("eq-panel-close")
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .tooltip(close.clone())
                .accessibility_label(close)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.routing_editors.docked = None;
                    cx.notify();
                })),
        )
        // Held, the panel follows the pointer from where it was taken.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let editors = &mut this.routing_editors;
                editors.at = Some(origin);
                editors.grab = Some(event.position - origin);
                cx.notify();
            }),
        )
        .test_support()
        .accessibility_id("eq-panel-header");
    // Wherever the pointer goes while the header is held, not only over the
    // panel, which may lag a frame behind it.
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
                    let Some(grab) = editors.grab else {
                        return;
                    };
                    match event.pressed_button {
                        Some(MouseButton::Left) => editors.at = Some(event.position - grab),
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
    Some(
        div()
            .id("eq-panel")
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(px(width))
            .h(px(height))
            .v_flex()
            .rounded_xl()
            .border_1()
            .border_color(theme.primary)
            .bg(theme.background)
            .shadow_md()
            .overflow_hidden()
            // Nothing under it is hovered, clicked, or scrolled through it.
            .occlude()
            .child(header)
            .child(div().flex_1().min_h_0().v_flex().p_4().child(body))
            .child(following)
            .test_support()
            .accessibility_id("eq-panel")
            .role(Role::Group)
            .aria_label(label),
    )
}
