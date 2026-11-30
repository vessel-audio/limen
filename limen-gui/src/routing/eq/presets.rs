//! An equalizer's presets, along the top of its editor: New starts it again
//! from a new equalizer's bands, Load puts a saved preset's bands on it, and
//! Save keeps its bands under a name, replacing a preset of that name. Each
//! changes the rack in one save. The presets are read again whenever an
//! editor opens, and the bridge reads and writes them.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use parametric_eq::{Band, Preset, starting_bands};
use plugin_graph::{EditError, Step, StepId};

use crate::a11y;
use crate::app::AppView;
use crate::bridge::{AudioRequest, PresetRequest};
use crate::routing::RoutingState;
use crate::routing::diagram::CAPTION;
use crate::routing::setting::Level;

/// The presets saved, as last read, and what is asked about them.
#[derive(Default)]
pub(super) struct Presets {
    saved: Vec<Preset>,
    /// The request whose answer is wanted; a later one's replaces it.
    asked: Option<u64>,
    next: u64,
    /// Why the last request about them failed.
    problem: Option<String>,
    /// The equalizer whose bands are being saved, while its Save is open.
    naming: Option<StepId>,
}

impl Presets {
    fn ask(&mut self, request: PresetRequest) -> AudioRequest {
        self.next += 1;
        self.asked = Some(self.next);
        AudioRequest::Presets {
            id: self.next,
            request,
        }
    }
}

impl RoutingState {
    /// Put `bands` on the equalizer `id` in one save, letting go of any of its
    /// sliders or points that are held; nothing is saved when it has them.
    pub fn set_bands(&mut self, id: StepId, bands: Vec<Band>) -> Option<AudioRequest> {
        if self.bands(id)? == bands.as_slice() {
            return None;
        }
        self.turning = self
            .turning
            .filter(|level| !matches!(level, Level::Band(eq, ..) if *eq == id));
        self.pulling = self.pulling.filter(|(eq, _)| *eq != id);
        self.edit(|rack| match rack.step_mut(id) {
            Some(Step::Eq { bands: kept, .. }) => {
                *kept = bands;
                Ok(())
            }
            Some(Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. }) | None => {
                Err(EditError::NoStep(id))
            }
        })
    }
}

/// Read the presets again, as an editor opens.
pub(super) fn refresh(view: &mut AppView) {
    let request = view.routing_editors.presets.ask(PresetRequest::List);
    view.send_audio(Some(request));
}

/// The bridge's answer to the request `id` about presets.
pub(crate) fn answered(view: &mut AppView, id: u64, result: Result<Vec<Preset>, String>) {
    let presets = &mut view.routing_editors.presets;
    if presets.asked != Some(id) {
        return;
    }
    presets.asked = None;
    match result {
        Ok(saved) => {
            presets.saved = saved;
            presets.problem = None;
        }
        Err(message) => presets.problem = Some(message),
    }
}

/// Save the bands of the equalizer whose Save is open as the preset `name`,
/// trimmed; nothing without a name.
pub(crate) fn save_preset(view: &mut AppView, name: &str) {
    let name = name.trim();
    let Some(id) = view.routing_editors.presets.naming else {
        return;
    };
    let Some(bands) = view.routing.bands(id).map(<[Band]>::to_vec) else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let presets = &mut view.routing_editors.presets;
    presets.naming = None;
    let request = presets.ask(PresetRequest::Save(Preset {
        name: name.to_string(),
        bands,
    }));
    view.send_audio(Some(request));
}

/// The presets of the equalizer `id`, along the top of its editor, with
/// `naming` the field a preset is named in, of the window it is drawn in;
/// and why the last request about them failed, under them.
pub(super) fn toolbar(
    view: &AppView,
    id: StepId,
    naming: &Entity<InputState>,
    cx: &mut Context<AppView>,
) -> Div {
    let presets = &view.routing_editors.presets;
    let (fresh, load, save) = (
        rust_i18n::t!("routing.preset_new").to_string(),
        rust_i18n::t!("routing.preset_load").to_string(),
        rust_i18n::t!("routing.preset_save").to_string(),
    );
    let blank = a11y::button(format!("eq-{id}-new"))
        .small()
        .icon(IconName::FilePlus)
        .label(fresh.clone())
        .tooltip(rust_i18n::t!("routing.preset_new_hint").to_string())
        .accessibility_label(fresh)
        .on_click(cx.listener(move |this, _, _, cx| {
            let request = this.routing.set_bands(id, starting_bands());
            this.send_audio(request);
            cx.notify();
        }));
    let saved = presets.saved.clone();
    let acting = cx.entity().downgrade();
    let loading = a11y::button(format!("eq-{id}-load"))
        .small()
        .icon(IconName::FolderOpen)
        .label(load.clone())
        .dropdown_caret(true)
        .accessibility_label(load)
        .disabled(saved.is_empty())
        .dropdown_menu(move |menu, _, _| {
            saved
                .iter()
                .enumerate()
                .fold(menu.min_w(px(200.)), |menu, (index, preset)| {
                    let key = SharedString::from(format!("eq-{id}-preset-{index}"));
                    let (label, bands, acting) = (
                        SharedString::from(preset.name.clone()),
                        preset.bands.clone(),
                        acting.clone(),
                    );
                    menu.item(
                        // The kit's row, around a label the tests and
                        // assistive technology can find by the preset's place.
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .id(key.clone())
                                .test_support()
                                .accessibility_id(key.clone())
                                .role(Role::Label)
                                .aria_label(label.clone())
                                .child(label.clone())
                        })
                        .on_click(move |_, _, cx| {
                            _ = acting.update(cx, |this, cx| {
                                let request = this.routing.set_bands(id, bands.clone());
                                this.send_audio(request);
                                cx.notify();
                            });
                        }),
                    )
                })
        });
    let open = presets.naming == Some(id);
    let typed = naming.read(cx).value().trim().to_string();
    // Saving over a preset of the same name says so.
    let confirm = match presets.saved.iter().any(|preset| preset.name == typed) {
        true => rust_i18n::t!("routing.preset_replace").to_string(),
        false => save.clone(),
    };
    let entity = cx.entity();
    let field = naming.clone();
    let saving = Popover::new(SharedString::from(format!("eq-{id}-save-menu")))
        .anchor(Anchor::TopLeft)
        .w(px(260.))
        .track_focus(&naming.focus_handle(cx))
        .open(open)
        .on_open_change(move |open, _, cx| {
            let open = *open;
            entity.update(cx, |this, cx| {
                let presets = &mut this.routing_editors.presets;
                match (open, presets.naming == Some(id)) {
                    (true, _) => presets.naming = Some(id),
                    (false, true) => presets.naming = None,
                    (false, false) => {}
                }
                cx.notify();
            });
        })
        .trigger(
            a11y::button(format!("eq-{id}-save"))
                .small()
                .icon(IconName::Save)
                .label(save.clone())
                .tooltip(rust_i18n::t!("routing.preset_save_hint").to_string())
                .accessibility_label(save),
        );
    let saving = match open {
        true => saving.child(
            div()
                .v_flex()
                .gap_2()
                .child(
                    Input::new(naming)
                        .small()
                        .id("eq-preset-name")
                        .accessibility_id("eq-preset-name")
                        .aria_label(rust_i18n::t!("routing.preset_name").to_string()),
                )
                .child(
                    a11y::button("eq-preset-confirm")
                        .primary()
                        .small()
                        .label(confirm.clone())
                        .accessibility_label(confirm)
                        .disabled(typed.is_empty())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let name = field.read(cx).value().to_string();
                            save_preset(this, &name);
                            cx.notify();
                        })),
                ),
        ),
        false => saving,
    };
    let problem = presets.problem.clone().map(|problem| {
        a11y::alert("eq-preset-problem", problem.clone())
            .text_size(rems(CAPTION))
            .text_color(cx.theme().danger)
            .child(problem)
    });
    div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .h_flex()
                .gap_2()
                .child(blank)
                .child(loading)
                .child(saving),
        )
        .children(problem)
}
