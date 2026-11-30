//! The "+" that adds to the diagram, and the picker it opens: the kit's
//! search over a list, as the settings page's selects are, of the effect
//! plugins in the library, with the gain and the way to where the library
//! is managed beneath it, which no search hides.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::command::{Command, CommandItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme, IndexPath, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::Place;

use super::diagram::PLUS;
use crate::a11y;
use crate::app::{AppView, Page};
use crate::settings::SettingsPage;

/// How tall the list grows before it scrolls.
const LIST_HEIGHT: f32 = 260.;

/// A "+" that opens the picker of what to add at `place`; `label` says
/// where, for its tooltip and for screen readers. It is DESIGN.md's circular
/// icon button: canvas, a hairline, an ink icon. It is the default button
/// rather than an outline one, whose fill is translucent, because it sits
/// on a wire and on the edge of a card, and neither may show through it.
pub(super) fn add_button(
    view: &AppView,
    id: impl Into<SharedString>,
    label: String,
    place: Place,
    cx: &mut Context<AppView>,
) -> Popover {
    let id = id.into();
    let open = view
        .routing
        .adding
        .as_ref()
        .is_some_and(|(open, _)| open.as_str() == id.as_ref());
    let key = id.to_string();
    let entity = cx.entity();
    let popover = Popover::new(SharedString::from(format!("{id}-menu")))
        .anchor(Anchor::TopLeft)
        .w(px(300.))
        .p_0()
        // What is typed goes to the search as soon as the picker opens.
        .track_focus(&view.routing_picker.focus_handle(cx))
        .open(open)
        .on_open_change(move |open, window, cx| {
            let open = *open;
            entity.update(cx, |this, cx| {
                let mine = this
                    .routing
                    .adding
                    .as_ref()
                    .is_some_and(|(open, _)| *open == key);
                match (open, mine) {
                    (true, _) => {
                        this.routing.adding = Some((key.clone(), place));
                        // Each opening starts with every plugin listed.
                        this.routing_picker
                            .update(cx, |picker, cx| picker.set_query("", window, cx));
                    }
                    (false, true) => this.routing.adding = None,
                    (false, false) => {}
                }
                cx.notify();
            });
        })
        .trigger(
            a11y::button(id)
                .w(px(PLUS))
                .h(px(PLUS))
                .rounded(px(PLUS / 2.))
                .icon(IconName::Plus)
                .tooltip(label.clone())
                .accessibility_label(label),
        );
    match open {
        true => popover.child(picker(view, place, cx)),
        false => popover,
    }
}

/// The effect plugins in the library, each by its name with its vendor
/// beside it, found by either or by its category; then the gain and the way
/// to the library.
fn picker(view: &AppView, place: Place, cx: &mut Context<AppView>) -> Command {
    let theme = cx.theme();
    let (muted, radius) = (theme.muted_foreground, theme.radius);
    let library = &view.plugins.library;
    let effects = library
        .library
        .iter()
        .flat_map(|library| library.plugins.iter().enumerate())
        .filter(|(_, plugin)| plugin.effect)
        .map(|(index, plugin)| (index, plugin.clone()))
        .collect::<Vec<_>>();
    let empty = match (&library.library, &library.error) {
        (Some(library), _) => match library.plugins.iter().any(|plugin| plugin.effect) {
            true => rust_i18n::t!("plugins.no_match").to_string(),
            false => rust_i18n::t!("routing.no_plugins").to_string(),
        },
        (None, Some(error)) => error.clone(),
        (None, None) => rust_i18n::t!("routing.scanning").to_string(),
    };
    let items = effects
        .iter()
        .map(|(index, plugin)| {
            let id = SharedString::from(format!("add-item-{index}"));
            let (name, vendor) = (plugin.name.clone(), plugin.vendor.clone());
            CommandItem::new()
                .label(plugin.name.clone())
                .keywords([plugin.vendor.clone(), plugin.category.clone()])
                .child(move |_, cx| {
                    div()
                        .id(id.clone())
                        .test_support()
                        .accessibility_id(id.clone())
                        .role(Role::Label)
                        .aria_label(format!("{name} · {vendor}"))
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .justify_between()
                        .child(div().min_w_0().truncate().child(name.clone()))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground)
                                .child(vendor.clone()),
                        )
                })
        })
        .collect::<Vec<_>>();
    let entries = effects
        .into_iter()
        .map(|(_, plugin)| plugin)
        .collect::<Vec<_>>();
    // Weak: the palette keeps these for as long as the view keeps it.
    let entity = cx.entity().downgrade();
    let (confirming, cancelling, footing) = (entity.clone(), entity.clone(), entity);
    Command::new(&view.routing_picker)
        .bordered(false)
        .rounded(radius)
        .max_h(px(LIST_HEIGHT))
        .placeholder(rust_i18n::t!("plugins.search").to_string())
        .items(items)
        .empty(move |_, _, _| {
            div()
                .px_3()
                .py_6()
                .text_center()
                .text_sm()
                .text_color(muted)
                .child(empty.clone())
        })
        .on_confirm(move |path: IndexPath, _, cx| {
            if let Some(entry) = entries.get(path.row) {
                _ = confirming.update(cx, |this, cx| {
                    let request = this.routing.insert_plugin(place, entry);
                    this.send_audio(request);
                    cx.notify();
                });
            }
        })
        .on_cancel(move |_, cx| {
            _ = cancelling.update(cx, |this, cx| {
                this.routing.adding = None;
                cx.notify();
            });
        })
        .footer(move |_, _, cx| {
            // Ghost buttons, which Tab reaches, as wide and as inset as the
            // list's items and labelled from the left, so the two read as
            // one menu.
            let row = |id: &'static str, label: String| {
                a11y::button(id)
                    .ghost()
                    .w_full()
                    .px_2()
                    .rounded(radius)
                    .accessibility_label(label.clone())
                    .child(div().flex_1().min_w_0().truncate().child(label))
            };
            let (gain, eq, manage) = (footing.clone(), footing.clone(), footing.clone());
            div()
                .v_flex()
                .p_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    row(
                        "add-gain-item",
                        rust_i18n::t!("routing.add_gain").to_string(),
                    )
                    .on_click(move |_, _, cx| {
                        _ = gain.update(cx, |this, cx| {
                            let request = this.routing.insert_gain(place);
                            this.send_audio(request);
                            cx.notify();
                        });
                    }),
                )
                .child(
                    row("add-eq-item", rust_i18n::t!("routing.add_eq").to_string()).on_click(
                        move |_, _, cx| {
                            _ = eq.update(cx, |this, cx| {
                                let request = this.routing.insert_eq(place);
                                this.send_audio(request);
                                cx.notify();
                            });
                        },
                    ),
                )
                .child(
                    row(
                        "manage-plugins",
                        rust_i18n::t!("routing.manage_plugins").to_string(),
                    )
                    .on_click(move |_, _, cx| {
                        _ = manage.update(cx, |this, cx| {
                            this.routing.adding = None;
                            this.page = Page::Settings(SettingsPage::Plugins);
                            cx.notify();
                        });
                    }),
                )
        })
}
