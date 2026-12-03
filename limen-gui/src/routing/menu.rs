//! A step's wrench: the kit's dropdown menu of what can be done with the step.
//! A plugin's or an equalizer's editor, renaming it or a gain, and a
//! plugin's switches, checked while on; the moves that would go somewhere,
//! leaving out the rest as a contextual menu leaves out what does not apply;
//! and removing it.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::{Sidechain, Step};

use super::state::Move;
use crate::a11y;
use crate::app::AppView;

/// What an entry of a step's menu does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Edit,
    Rename,
    Enabled,
    Sidechain,
    Move(Move),
    Remove,
}

/// An entry of a step's menu: its id, which ends in the step's, what it
/// says, whether it is checked, and what it does.
#[derive(Debug, Clone)]
struct Entry {
    id: SharedString,
    label: SharedString,
    checked: bool,
    act: Act,
}

/// A wrench that opens what can be done with `step`, in sections apart.
pub(super) fn step_menu(
    view: &AppView,
    step: &Step,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let id = step.id();
    let entry = |slug: &str, label: String, checked: bool, act: Act| Entry {
        id: format!("menu-{slug}-{id}").into(),
        label: label.into(),
        checked,
        act,
    };
    let own = match step {
        Step::Plugin { plugin, .. } => vec![
            entry(
                "edit",
                rust_i18n::t!("routing.edit").to_string(),
                false,
                Act::Edit,
            ),
            entry(
                "rename",
                rust_i18n::t!("routing.rename").to_string(),
                false,
                Act::Rename,
            ),
            entry(
                "enabled",
                rust_i18n::t!("routing.enabled").to_string(),
                plugin.enabled,
                Act::Enabled,
            ),
            entry(
                "sidechain",
                rust_i18n::t!("routing.sidechain").to_string(),
                plugin.sidechain == Sidechain::On,
                Act::Sidechain,
            ),
        ],
        // Opened in a window of its own, and switched off, as a plugin is.
        Step::Eq { enabled, .. } => vec![
            entry(
                "edit",
                rust_i18n::t!("routing.edit").to_string(),
                false,
                Act::Edit,
            ),
            entry(
                "rename",
                rust_i18n::t!("routing.rename").to_string(),
                false,
                Act::Rename,
            ),
            entry(
                "enabled",
                rust_i18n::t!("routing.enabled").to_string(),
                *enabled,
                Act::Enabled,
            ),
        ],
        Step::Gain { enabled, .. } => vec![
            entry(
                "rename",
                rust_i18n::t!("routing.rename").to_string(),
                false,
                Act::Rename,
            ),
            entry(
                "enabled",
                rust_i18n::t!("routing.enabled").to_string(),
                *enabled,
                Act::Enabled,
            ),
        ],
        Step::Parallel { .. } => Vec::new(),
    };
    let moves = [
        ("earlier", "routing.move_earlier", Move::Earlier),
        ("later", "routing.move_later", Move::Later),
        (
            "parallel-previous",
            "routing.parallel_previous",
            Move::ParallelWithPrevious,
        ),
        ("into-series", "routing.into_series", Move::IntoSeries),
        ("blend-dry", "routing.blend_dry", Move::BlendWithDry),
    ]
    .into_iter()
    .filter(|(_, _, how)| view.routing.place_for(id, *how).is_some())
    .map(|(slug, key, how)| entry(slug, rust_i18n::t!(key).to_string(), false, Act::Move(how)))
    .collect::<Vec<_>>();
    let remove = vec![entry(
        "remove",
        rust_i18n::t!("routing.remove").to_string(),
        false,
        Act::Remove,
    )];
    let sections = [own, moves, remove]
        .into_iter()
        .filter(|section| !section.is_empty())
        .collect::<Vec<_>>();
    let (acting, opening) = (cx.entity().downgrade(), cx.entity().downgrade());
    let label = rust_i18n::t!("routing.more").to_string();
    a11y::button(format!("more-{id}"))
        .ghost()
        .xsmall()
        .icon(IconName::Wrench)
        .tooltip(label.clone())
        .accessibility_label(label)
        .dropdown_menu(move |menu, _, _| {
            sections
                .iter()
                .enumerate()
                .fold(menu.min_w(px(200.)), |menu, (index, section)| {
                    let menu = match index > 0 {
                        true => menu.separator(),
                        false => menu,
                    };
                    section.iter().fold(menu, |menu, entry| {
                        let (key, label, act) = (entry.id.clone(), entry.label.clone(), entry.act);
                        let acting = acting.clone();
                        menu.item(
                            // The kit's row, around a label the tests and
                            // assistive technology can find by the entry's id.
                            PopupMenuItem::element(move |_, _| {
                                div()
                                    .id(key.clone())
                                    .test_support()
                                    .accessibility_id(key.clone())
                                    .role(Role::Label)
                                    .aria_label(label.clone())
                                    .child(label.clone())
                            })
                            .checked(entry.checked)
                            .on_click(move |_, window, cx| {
                                _ = acting.update(cx, |this, cx| {
                                    let request = match act {
                                        Act::Edit => this.open_editor(id, cx),
                                        Act::Rename => {
                                            super::naming::start(this, id, window, cx);
                                            None
                                        }
                                        Act::Enabled => this.routing.toggle_enabled(id),
                                        Act::Sidechain => this.routing.toggle_sidechain(id),
                                        Act::Move(how) => this.routing.move_step(id, how),
                                        Act::Remove => this.routing.remove(id),
                                    };
                                    this.routing.menu = None;
                                    this.send_audio(request);
                                    cx.notify();
                                });
                            }),
                        )
                    })
                })
        })
        .on_open_change(move |open, _, cx| {
            let open = *open;
            _ = opening.update(cx, |this, cx| {
                match (open, this.routing.menu == Some(id)) {
                    (true, _) => this.routing.menu = Some(id),
                    (false, true) => this.routing.menu = None,
                    (false, false) => {}
                }
                cx.notify();
            });
        })
}
