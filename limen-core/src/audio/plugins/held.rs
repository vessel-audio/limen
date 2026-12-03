//! Saving the routing while a take or a test holds the plugins. A rack that
//! keeps every plugin as the saved one has it is saved without touching
//! their workers, which the take goes on running: a gain, an equalizer, or
//! the way the steps are arranged can change then, for the next take, the
//! equalizers' bands at once. A rack that adds, removes, or changes a plugin
//! waits for the take to end.

use std::collections::HashMap;

use plugin_graph::{Processor, Rack};

use super::{PluginChains, State, Unavailable, unloaded_layout, wire};
use crate::config::{load_rack, save_rack};
use crate::ipc::audio::AudioGraphView;

/// Why a rack that changes the plugins is not saved while a take holds them.
pub(super) const HELD: &str = "a recording is using the plugins; try again once it ends";

impl PluginChains {
    /// Save `rack` while a take holds the plugins: only when its plugins are
    /// the saved rack's, under the same ids and as they were, and once it is
    /// known to build, with stand-ins of the plugins' channels in place of
    /// their workers. Plugins left out stay out: they are tried again by a
    /// save once the take is over.
    pub(super) fn save_while_held(
        &self,
        rack: Rack,
        state: &State,
    ) -> Result<AudioGraphView, String> {
        let saved = load_rack(&self.paths).map_err(|error| format!("{error:#}"))?;
        let plugins = |rack: &Rack| {
            rack.plugins()
                .into_iter()
                .map(|(node, plugin)| (node, plugin.clone()))
                .collect::<HashMap<_, _>>()
        };
        match plugins(&rack) == plugins(&saved) {
            true => {}
            false => return Err(HELD.to_string()),
        }
        let stand_ins = rack
            .plugins()
            .into_iter()
            .map(|(node, plugin)| {
                let layout = match (state.disabled.contains_key(&node), state.loaded.get(&node)) {
                    (false, Some(loaded)) => loaded.layout,
                    (true, _) | (false, None) => unloaded_layout(plugin),
                };
                let stand_in: Box<dyn Processor> = Box::new(Unavailable {
                    reason: String::new(),
                    layout,
                });
                (node, stand_in)
            })
            .collect();
        wire(&rack, stand_ins).map_err(|error| error.to_string())?;
        save_rack(&self.paths, &rack).map_err(|error| format!("{error:#}"))?;
        self.retune(&rack);
        Ok(self.describe(rack, state))
    }
}

#[cfg(test)]
mod tests {
    use parametric_eq::starting_bands;
    use plugin_graph::{Rack, Sidechain, Step};

    use super::super::tests::{plugin_of, plugin_rack_of, registry, scratch};
    use super::HELD;
    use crate::config::{load_rack, save_rack};

    fn equalizer() -> Step {
        Step::Eq {
            id: 3,
            name: None,
            enabled: true,
            bands: starting_bands(),
        }
    }

    #[test]
    fn while_held_a_rack_that_keeps_its_plugins_is_saved_and_one_that_changes_them_is_not() {
        // Never loaded, so it stands in with the channels the rack wires.
        let missing = "/no/such/plugin.vst3".to_string();
        let paths = scratch("chains-held");
        let chains = registry(paths.clone());
        save_rack(&paths, &plugin_rack_of(missing.clone())).unwrap();
        let added = Rack {
            steps: vec![plugin_of(missing.clone(), Sidechain::Off), equalizer()],
        };
        let keyed = Rack {
            steps: vec![plugin_of(missing, Sidechain::On), equalizer()],
        };
        let removed = Rack {
            steps: vec![equalizer()],
        };
        let state = chains.lock();
        let saved = [added.clone(), keyed, removed]
            .map(|rack| chains.save_while_held(rack, &state).map(|view| view.rack));
        assert_eq!(
            (saved, load_rack(&paths).unwrap()),
            (
                [
                    Ok(added.clone()),
                    Err(HELD.to_string()),
                    Err(HELD.to_string())
                ],
                added
            )
        );
    }

    /// A take of a real plugin, given by `LIMEN_TEST_VST3` with the worker in
    /// `LIMEN_VST_WORKER`, goes on with the same worker while an equalizer is
    /// added to the routing; turning the plugin's side-chain on waits.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_real_plugin_s_worker_runs_on_while_an_equalizer_is_added_mid_take() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let chains = registry(scratch("chains-held-real"));
        chains.set_graph(plugin_rack_of(bundle.clone())).unwrap();
        let before = chains.worker_pids();
        let take = chains.build().expect("a chain");
        let added = Rack {
            steps: vec![plugin_of(bundle.clone(), Sidechain::Off), equalizer()],
        };
        let keyed = Rack {
            steps: vec![plugin_of(bundle, Sidechain::On)],
        };
        let saved = (
            chains.set_graph(added.clone()).map(|view| view.rack),
            chains.set_graph(keyed).err(),
        );
        drop(take);
        assert_eq!(
            (saved, chains.worker_pids() == before),
            ((Ok(added), Some(HELD.to_string())), true)
        );
    }
}
