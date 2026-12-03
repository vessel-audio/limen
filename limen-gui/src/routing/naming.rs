//! What is named on the Audio routing page: a plugin, a gain, or an
//! equalizer renamed from its wrench or a double click on its name, on its
//! card, which goes by that name on its card and in its menus, and an
//! equalizer in its panel and window; a step added beside one of its name,
//! which is numbered so the two can be told apart; and the name a preset is
//! saved under.

use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use plugin_graph::{EditError, Rack, Step, StepId};

use super::drop::name;
use super::state::RoutingState;
use crate::app::AppView;
use crate::bridge::AudioRequest;

/// The longest name a step is given, in characters.
const LONGEST: usize = 64;

/// The page's text fields, made in the control panel's window.
pub struct Inputs {
    /// The name of the step being renamed, on its card.
    pub(super) rename: Entity<InputState>,
    /// The name of a preset being saved from a panel, which one at a time
    /// is.
    pub(super) preset: Entity<InputState>,
}

impl Inputs {
    /// The fields, and what keeps what is typed in them: a step's name on
    /// Enter or once the field is left, and a preset on Enter.
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> (Self, Vec<Subscription>) {
        let rename = cx.new(|cx| InputState::new(window, cx));
        let preset = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(rust_i18n::t!("routing.preset_name").to_string())
        });
        let renamed = cx.subscribe(
            &rename,
            |this: &mut AppView, input, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    if let Some(id) = this.routing.renaming {
                        let name = input.read(cx).value().to_string();
                        let request = this.routing.rename(id, &name);
                        this.send_audio(request);
                        cx.notify();
                    }
                }
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        let named = cx.subscribe(
            &preset,
            |this: &mut AppView, input, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let name = input.read(cx).value().to_string();
                    super::eq::save_preset(this, &name);
                    cx.notify();
                }
                // The button that saves says whether it replaces a preset.
                InputEvent::Change => cx.notify(),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        (Self { rename, preset }, vec![renamed, named])
    }
}

/// Rename the step `id` on its card, starting from the name it goes by,
/// selected so that typing replaces it. A step being renamed already keeps
/// what was typed for it, as it would once its field is left: the field
/// moves to `id` still focused, so it never is.
pub(super) fn start(
    view: &mut AppView,
    id: StepId,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    if let Some(was) = view.routing.renaming {
        let typed = view.routing_inputs.rename.read(cx).value().to_string();
        let request = view.routing.rename(was, &typed);
        view.send_audio(request);
    }
    let Some(current) = view
        .routing
        .rack
        .as_ref()
        .and_then(|rack| rack.step(id))
        .map(name)
    else {
        return;
    };
    view.routing.renaming = Some(id);
    view.routing_inputs.rename.update(cx, |input, cx| {
        input.set_value(current, window, cx);
        input.focus(window, cx);
        input.select_all(window, cx);
    });
}

impl RoutingState {
    /// `wanted`, or, when a step goes by it already, `wanted` numbered: the
    /// first of `wanted-1`, `wanted-2`, and on that no step goes by.
    pub(super) fn unused_name(&self, wanted: &str) -> String {
        let taken = self
            .rack
            .iter()
            .flat_map(Rack::all_steps)
            .map(name)
            .collect::<HashSet<_>>();
        std::iter::once(wanted.to_string())
            .chain((1..).map(|number| format!("{wanted}-{number}")))
            .find(|candidate| !taken.contains(candidate))
            .unwrap_or_else(|| wanted.to_string())
    }

    /// Name the step `id` `name`, trimmed and kept short. A gain or an
    /// equalizer whose name is cleared, or named what it is called without
    /// one, has none of its own, and so follows the interface's language; a
    /// plugin keeps the name it had. Nothing is saved when the name is as it
    /// was.
    pub fn rename(&mut self, id: StepId, name: &str) -> Option<AudioRequest> {
        self.renaming = None;
        let name = name.trim().chars().take(LONGEST).collect::<String>();
        let step = self.rack.as_ref()?.step(id)?;
        let plain = match step {
            Step::Gain { .. } => rust_i18n::t!("routing.gain").to_string(),
            Step::Eq { .. } => rust_i18n::t!("routing.eq").to_string(),
            Step::Plugin { .. } | Step::Parallel { .. } => String::new(),
        };
        let given = Some(name.clone()).filter(|name| !name.is_empty() && *name != plain);
        let changed = match step {
            Step::Plugin { plugin, .. } => given.as_ref().is_some_and(|name| *name != plugin.name),
            Step::Gain { name: current, .. } | Step::Eq { name: current, .. } => *current != given,
            Step::Parallel { .. } => false,
        };
        match changed {
            false => None,
            true => self.edit(|rack| match rack.step_mut(id) {
                Some(Step::Plugin { plugin, .. }) => {
                    plugin.name = name;
                    Ok(())
                }
                Some(Step::Gain { name: current, .. } | Step::Eq { name: current, .. }) => {
                    *current = given;
                    Ok(())
                }
                Some(Step::Parallel { .. }) | None => Err(EditError::NoStep(id)),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use limen_core::{AudioGraphView, PluginEntry};
    use parametric_eq::starting_bands;
    use plugin_graph::{ChainRef, Place, PluginRef, Rack, Sidechain, Step};

    use crate::bridge::AudioRequest;
    use crate::routing::RoutingState;

    /// A page showing a plugin, 2, and an equalizer, 3, named `eq`.
    fn routed(plugin: &str, eq: Option<&str>) -> Rack {
        Rack {
            steps: vec![
                Step::Plugin {
                    id: 2,
                    plugin: PluginRef {
                        path: "/plugins/Comp.vst3".to_string(),
                        class_id: "00".to_string(),
                        name: plugin.to_string(),
                        enabled: true,
                        sidechain: Sidechain::Off,
                    },
                },
                Step::Eq {
                    id: 3,
                    name: eq.map(str::to_string),
                    enabled: true,
                    bands: starting_bands(),
                },
            ],
        }
    }

    /// `rack`, and after its steps a gain, 4, named `gain`.
    fn and_gain(mut rack: Rack, gain: Option<&str>) -> Rack {
        rack.steps.push(Step::Gain {
            id: 4,
            name: gain.map(str::to_string),
            enabled: true,
            db: 0.,
        });
        rack
    }

    fn showing(rack: Rack) -> RoutingState {
        let mut state = RoutingState::default();
        let Some(AudioRequest::Get { id }) = state.follow(true, None) else {
            panic!("expected a read");
        };
        state.graph_reply(
            id,
            Ok(AudioGraphView {
                rack,
                nodes: vec![],
            }),
        );
        state
    }

    fn saved(request: Option<AudioRequest>) -> Option<Rack> {
        match request {
            Some(AudioRequest::Set { rack, .. }) => Some(rack),
            Some(other) => panic!("expected a save, got {other:?}"),
            None => None,
        }
    }

    #[test]
    fn a_step_is_renamed_trimmed_a_cleared_gain_or_eq_goes_back_and_a_cleared_plugin_keeps_its_name()
     {
        let plugin = saved(showing(routed("Comp", None)).rename(2, "  Vocal comp "));
        let eq = saved(showing(routed("Comp", None)).rename(3, "Air"));
        let cleared = saved(showing(routed("Comp", Some("Air"))).rename(3, " "));
        let gain = saved(showing(and_gain(routed("Comp", None), None)).rename(4, "Level"));
        let gain_cleared =
            saved(showing(and_gain(routed("Comp", None), Some("Level"))).rename(4, ""));
        // An equalizer named "EQ" has no name of its own, as a new one.
        let plain = saved(showing(routed("Comp", Some("Air"))).rename(3, "EQ"));
        let unchanged = [
            showing(routed("Comp", None)).rename(2, ""),
            showing(routed("Comp", Some("Air"))).rename(3, "Air"),
            showing(and_gain(routed("Comp", None), Some("Level"))).rename(4, "Level"),
            showing(and_gain(routed("Comp", None), None)).rename(4, " Gain "),
        ]
        .map(|request| request.is_none());
        assert_eq!(
            (plugin, eq, cleared, plain, gain, gain_cleared, unchanged),
            (
                Some(routed("Vocal comp", None)),
                Some(routed("Comp", Some("Air"))),
                Some(routed("Comp", None)),
                Some(routed("Comp", None)),
                Some(and_gain(routed("Comp", None), Some("Level"))),
                Some(and_gain(routed("Comp", None), None)),
                [true, true, true, true]
            )
        );
    }

    #[test]
    fn a_step_added_beside_one_of_its_name_is_numbered_with_the_first_number_free() {
        // A plugin, 2, called "Comp", and an equalizer, 3, called "EQ".
        let mut state = showing(routed("Comp", None));
        let end = |state: &RoutingState| Place::Series {
            chain: ChainRef::Main,
            index: state.rack.as_ref().map_or(0, |rack| rack.steps.len()),
        };
        let comp = PluginEntry {
            path: "/plugins/Comp.vst3".to_string(),
            class_id: "00".to_string(),
            name: "Comp".to_string(),
            vendor: "Acme".to_string(),
            category: "Fx".to_string(),
            effect: true,
        };
        let names = |state: &mut RoutingState, request: Option<AudioRequest>| {
            let Some(AudioRequest::Set { id, rack }) = request else {
                panic!("expected a save, got {request:?}");
            };
            // Answered, so that the next edit is saved at once.
            state.graph_reply(
                id,
                Ok(AudioGraphView {
                    rack: rack.clone(),
                    nodes: vec![],
                }),
            );
            rack.all_steps()
                .into_iter()
                .map(crate::routing::drop::name)
                .collect::<Vec<_>>()
        };
        let place = end(&state);
        let request = state.insert_eq(place);
        names(&mut state, request);
        let place = end(&state);
        let request = state.insert_eq(place);
        names(&mut state, request);
        let place = end(&state);
        let request = state.insert_plugin(place, &comp);
        names(&mut state, request);
        let place = end(&state);
        let request = state.insert_gain(place);
        names(&mut state, request);
        let place = end(&state);
        let request = state.insert_gain(place);
        let named = names(&mut state, request);
        assert_eq!(
            named,
            ["Comp", "EQ", "EQ-1", "EQ-2", "Comp-1", "Gain", "Gain-1"]
        );
    }
}
