//! The plugins a take runs through. Their workers are loaded when a take
//! first needs them (or the graph is saved) and kept between takes, since
//! starting one takes a couple of hundred milliseconds, which dictation
//! should not wait for each time.
//!
//! A worker that died is loaded again once, at the next take; a plugin that
//! cannot be loaded stays out of the graph, passed through, until the graph
//! is saved again.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use plugin_graph::vst3::{
    Channels, LoadOptions, PluginEvent, Vst3Control, Vst3Host, Vst3Processor,
};
use plugin_graph::{
    CompiledGraph, GraphError, NodeId, PluginRef, PortLayout, ProcessError, Processor, Rack,
    Sidechain,
};
use tokio::sync::watch;

use super::analyzer::Spectrum;
use super::chain::{Chain, FailureHook, GRAPH_BLOCK, GRAPH_CONFIG, GRAPH_RATE};
use super::library::Library;
use super::tuning::Tuning;
use crate::config::{
    Paths, delete_plugin_state, load_plugin_state, load_rack, save_plugin_state, save_rack,
};
use crate::ipc::audio::{AudioGraphView, NodeStatus};

mod held;

/// How long a plugin may take to process a block before it counts as failed.
const DEADLINE: Duration = Duration::from_millis(50);

/// How often loaded plugins are asked what happened to them.
const POLL: Duration = Duration::from_millis(250);

/// How long a take waits for a plugin that an earlier take or a test is
/// still finishing with.
const IDLE_WAIT: Duration = Duration::from_secs(1);

/// What identifies a loaded plugin: a different one needs a new worker.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LoadKey {
    path: String,
    class_id: String,
    sidechain: Sidechain,
}

impl LoadKey {
    /// What names the plugin, for the state saved with it: not the
    /// side-chain, which is the same plugin's setting.
    fn identity(&self) -> String {
        format!("{}\n{}", self.path, self.class_id)
    }
}

struct Loaded {
    key: LoadKey,
    /// Owns the worker, which stops when this is dropped.
    control: Vst3Control,
    processor: Arc<Mutex<Vst3Processor>>,
    layout: PortLayout,
}

impl Loaded {
    /// Whether a running take holds the plugin.
    fn in_use(&self) -> bool {
        Arc::strong_count(&self.processor) > 1
    }

    /// Wait for a take that is finishing to let go of the plugin.
    fn wait_until_idle(&self) -> bool {
        let steps = IDLE_WAIT.as_millis() / 10;
        for _ in 0..steps {
            if !self.in_use() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        !self.in_use()
    }
}

/// Why each node's plugin did not do its work, as far as a take saw.
type Failures = Arc<Mutex<HashMap<NodeId, String>>>;

/// A loaded plugin as a graph node, shared with the registry so that it
/// survives the graph.
struct Shared {
    node: NodeId,
    processor: Arc<Mutex<Vst3Processor>>,
    layout: PortLayout,
    latency: usize,
    failures: Failures,
}

impl Processor for Shared {
    fn layout(&self) -> PortLayout {
        self.layout
    }

    fn latency(&self) -> usize {
        self.latency
    }

    fn process(
        &mut self,
        frames: usize,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), ProcessError> {
        let result = self
            .processor
            .lock()
            .map_err(|_| ProcessError("the plugin's processor panicked".to_string()))?
            .process(frames, input, output);
        if let Err(error) = &result
            && let Ok(mut failures) = self.failures.lock()
        {
            failures.insert(self.node, error.0.clone());
        }
        result
    }
}

/// Stands in for a plugin that could not be loaded: a node that is passed
/// through from the first block, with the reason as its failure. It has the
/// channels the rack wires a plugin with, so that the rest still builds.
struct Unavailable {
    reason: String,
    layout: PortLayout,
}

impl Processor for Unavailable {
    fn layout(&self) -> PortLayout {
        self.layout
    }

    fn latency(&self) -> usize {
        0
    }

    fn process(&mut self, _: usize, _: &[f32], _: &mut [f32]) -> Result<(), ProcessError> {
        Err(ProcessError(self.reason.clone()))
    }
}

/// `rack` as a graph of `processors`, one for each of its plugins, whose
/// channels decide how the rack wires them.
fn wire(
    rack: &Rack,
    processors: HashMap<NodeId, Box<dyn Processor>>,
) -> Result<CompiledGraph, GraphError> {
    let layouts = processors
        .iter()
        .map(|(node, processor)| (*node, processor.layout()))
        .collect::<HashMap<_, _>>();
    let spec = rack.to_graph(&|node| {
        layouts.get(&node).copied().unwrap_or(PortLayout {
            main_inputs: 1,
            sidechain_inputs: 0,
            outputs: 1,
        })
    });
    CompiledGraph::compile(&spec, GRAPH_CONFIG, processors)
}

/// What a plugin that is not loaded counts as: one channel in and out, and
/// one side-chain channel when it is keyed, which is what the rack wires.
fn unloaded_layout(plugin: &PluginRef) -> PortLayout {
    PortLayout {
        main_inputs: 1,
        sidechain_inputs: match plugin.sidechain {
            Sidechain::On => 1,
            Sidechain::Off => 0,
        },
        outputs: 1,
    }
}

#[derive(Default)]
pub(super) struct State {
    loaded: HashMap<NodeId, Loaded>,
    /// Why a node's worker failed, as it told the registry.
    problems: HashMap<NodeId, String>,
    /// Plugins that could not be loaded, and why; they stay out until the
    /// graph is saved again.
    disabled: HashMap<NodeId, String>,
    /// Plugins whose latency changed since they loaded, which a new worker
    /// has to pick up.
    stale: HashSet<NodeId>,
    /// How many times each node's worker was found failed and replaced.
    crashes: HashMap<NodeId, u32>,
    /// Workers a compile replaced, kept until it is known to have worked, so
    /// that a graph that is refused leaves the plugins as they were.
    retired: HashMap<NodeId, Loaded>,
    /// Nodes a compile loaded a worker for, which a refused graph takes back.
    fresh: HashSet<NodeId>,
}

/// How many failures a plugin gets: it is loaded again once, and a second
/// failure leaves it out until the graph is saved again.
const MAX_FAILURES: u32 = 2;

/// The routing graph's plugins, and the graphs built from them.
pub(crate) struct PluginChains {
    pub(super) paths: Paths,
    pub(super) host: Option<Vst3Host>,
    /// The plugins the user can add to the graph.
    pub(super) library: Library,
    state: Mutex<State>,
    failures: Failures,
    notify: fn(&str, &str),
    /// Stops the test recording in progress, if any.
    pub(super) test: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    /// The bands a running take's equalizers follow.
    pub(super) live: watch::Sender<Tuning>,
    /// What a running take's equalizers hear.
    pub(super) spectra: watch::Sender<Vec<Spectrum>>,
}

/// The worker executable: named by `LIMEN_VST_WORKER`, else `limen-vst-worker`
/// next to this executable, whether the executable is reached through a
/// symlink (as `bin/limen` is in the macOS app bundle) or not.
fn worker() -> Option<PathBuf> {
    const NAME: &str = "limen-vst-worker";
    std::env::var_os("LIMEN_VST_WORKER")
        .map(PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            [Some(exe.clone()), exe.canonicalize().ok()]
                .into_iter()
                .flatten()
                .filter_map(|exe| Some(exe.parent()?.join(NAME)))
                .find(|path| path.is_file())
        })
        .filter(|path| path.is_file())
}

pub(super) const NO_WORKER: &str = "the plugin worker was not found (set LIMEN_VST_WORKER)";

impl PluginChains {
    /// The registry for the graph saved under `paths`; `notify` tells the
    /// user when a plugin was passed through. A thread of its own watches the
    /// loaded plugins, saving a plugin's state when its editor closes; it
    /// ends with the registry.
    pub(crate) fn new(paths: Paths, notify: fn(&str, &str)) -> Arc<Self> {
        let chains = Arc::new(Self {
            library: Library::new(paths.clone()),
            paths,
            host: worker().map(Vst3Host::new),
            state: Mutex::new(State::default()),
            failures: Failures::default(),
            notify,
            test: Mutex::new(None),
            live: watch::channel(Tuning::new()).0,
            spectra: watch::channel(Vec::new()).0,
        });
        let weak = Arc::downgrade(&chains);
        let spawned = std::thread::Builder::new()
            .name("limen-plugins".into())
            .spawn(move || Self::watch(weak));
        if let Err(error) = spawned {
            tracing::warn!(%error, "cannot watch the plugins' editors");
        }
        chains
    }

    fn watch(chains: Weak<Self>) {
        while let Some(chains) = chains.upgrade() {
            chains.poll();
            drop(chains);
            std::thread::sleep(POLL);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Handle what happened to the plugins since the last poll: save the
    /// state of one whose editor closed, note one that failed, and mark one
    /// whose latency changed.
    fn poll(&self) {
        let mut state = self.lock();
        let State {
            loaded,
            problems,
            stale,
            ..
        } = &mut *state;
        for (node, plugin) in loaded.iter_mut() {
            for event in plugin.control.events() {
                match event {
                    PluginEvent::EditorClosed => {
                        let identity = plugin.key.identity();
                        self.save_state(*node, &identity, &mut plugin.control)
                    }
                    PluginEvent::Failed(reason) => {
                        problems.insert(*node, reason);
                    }
                    PluginEvent::LatencyChanged => {
                        stale.insert(*node);
                    }
                }
            }
        }
    }

    fn save_state(&self, node: NodeId, identity: &str, control: &mut Vst3Control) {
        let saved = control
            .save_state()
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                save_plugin_state(&self.paths, node, identity, &bytes)
                    .map_err(|error| format!("{error:#}"))
            });
        if let Err(error) = saved {
            tracing::warn!(node, %error, "could not save a plugin's state");
        }
    }

    /// The signal path for a take, or `None` when the saved graph is the
    /// default one or cannot be used, in which case the microphone goes
    /// straight to the recognizer as ever. Loads plugins that are not loaded
    /// yet, so it may take a while: call it off the async runtime.
    pub(crate) fn build(&self) -> Option<Chain> {
        let rack = match load_rack(&self.paths) {
            Ok(rack) => rack,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "audio graph unreadable; recording without it");
                return None;
            }
        };
        let mut state = self.lock();
        state
            .loaded
            .retain(|node, _| rack.plugins().iter().any(|(id, _)| id == node));
        if rack.is_empty() {
            return None;
        }
        let compiled = self.compile(&rack, &mut state);
        state.retired.clear();
        state.fresh.clear();
        match compiled {
            Ok(graph) => {
                let names = rack
                    .plugins()
                    .into_iter()
                    .map(|(node, plugin)| (node, plugin.name.clone()))
                    .collect::<HashMap<_, _>>();
                let notify = self.notify;
                let hook: FailureHook = Arc::new(move |failures| {
                    let told = failures
                        .iter()
                        .map(|failure| {
                            let name = names.get(&failure.node).map_or("A plugin", String::as_str);
                            format!("{name}: {}", failure.reason)
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    notify("Limen", &format!("Passed through, not processed. {told}"));
                });
                Some(
                    Chain::new(graph)
                        .with_hook(hook)
                        .with_tuning(self.tuning(&rack))
                        .with_analyzer(self.analyzer(&rack)),
                )
            }
            Err(error) => {
                tracing::warn!(error = %error, "audio graph unusable; recording without it");
                None
            }
        }
    }

    /// Load the saved rack's plugins ahead of any take, as a take loads them,
    /// for a daemon that has just started: their workers run, so an editor
    /// opens at once, and the first take does not wait for them. A plugin that
    /// cannot load shows its problem on the routing page, as after a take.
    /// Slow while plugins load: call it off the async runtime.
    pub(crate) fn start(&self) {
        drop(self.build());
    }

    /// The rack as a graph, with its plugins loaded: their channels decide
    /// how the rack wires them.
    fn compile(&self, rack: &Rack, state: &mut State) -> Result<CompiledGraph, GraphError> {
        let processors = rack
            .plugins()
            .into_iter()
            .map(|(node, plugin)| {
                let stand_in = unloaded_layout(plugin);
                (node, self.processor(state, node, plugin, stand_in))
            })
            .collect::<HashMap<_, _>>();
        wire(rack, processors)
    }

    fn shared(&self, node: NodeId, loaded: &Loaded) -> Option<Shared> {
        let mut processor = loaded.processor.lock().ok()?;
        processor.restart().ok()?;
        Some(Shared {
            node,
            layout: processor.layout(),
            latency: processor.latency(),
            processor: loaded.processor.clone(),
            failures: self.failures.clone(),
        })
    }

    /// The processor for the plugin at `node`: the loaded one, started over,
    /// or a new one. A worker that died or whose latency changed is loaded
    /// again; one that cannot be loaded leaves the node passed through.
    fn processor(
        &self,
        state: &mut State,
        node: NodeId,
        plugin: &PluginRef,
        stand_in: PortLayout,
    ) -> Box<dyn Processor> {
        let unavailable = |reason: String| -> Box<dyn Processor> {
            Box::new(Unavailable {
                reason,
                layout: stand_in,
            })
        };
        let key = LoadKey {
            path: plugin.path.clone(),
            class_id: plugin.class_id.clone(),
            sidechain: plugin.sidechain,
        };
        if let Some(reason) = state.disabled.get(&node) {
            return unavailable(reason.clone());
        }
        let stale = state.stale.contains(&node);
        let same_key = state
            .loaded
            .get(&node)
            .is_some_and(|current| current.key == key);
        // A plugin whose worker died, or that failed in the take just ended,
        // is loaded again once; failing again leaves it out.
        let failed = same_key
            && (state
                .loaded
                .get(&node)
                .is_some_and(|current| !current.control.is_running())
                || self
                    .failures
                    .lock()
                    .is_ok_and(|failures| failures.contains_key(&node)));
        if !same_key {
            state.crashes.remove(&node);
        }
        if failed {
            let crashes = state.crashes.entry(node).or_default();
            *crashes += 1;
            if *crashes >= MAX_FAILURES {
                let reason = format!(
                    "{} keeps failing; save the routing to try it again",
                    plugin.name
                );
                state.disabled.insert(node, reason.clone());
                if let Some(old) = state.loaded.remove(&node) {
                    state.retired.insert(node, old);
                }
                return unavailable(reason);
            }
        }
        let reusable = state
            .loaded
            .get(&node)
            .filter(|current| current.key == key && !failed && !stale);
        if let Some(current) = reusable {
            if !current.wait_until_idle() {
                return unavailable("an earlier take is still using it".to_string());
            }
            if let Some(shared) = self.shared(node, current) {
                if let Ok(mut failures) = self.failures.lock() {
                    failures.remove(&node);
                }
                state.problems.remove(&node);
                return Box::new(shared);
            }
        }
        // A new worker is needed. The old one's settings go on to the new when
        // it is the same plugin and still running; the state saved for a
        // different plugin is never restored into this one. The old worker is
        // kept until the compile is known to have worked, so that a graph that
        // is refused leaves it as it was.
        if let Some(mut old) = state.loaded.remove(&node) {
            let identity = old.key.identity();
            if old.key.identity() == key.identity() && old.control.is_running() {
                self.save_state(node, &identity, &mut old.control);
            }
            state.retired.insert(node, old);
        }
        state.stale.remove(&node);
        let loaded = match &self.host {
            None => Err(NO_WORKER.to_string()),
            Some(host) => {
                let options = LoadOptions {
                    sample_rate: GRAPH_RATE,
                    block: GRAPH_BLOCK,
                    channels: Channels::PreferMono,
                    sidechain: plugin.sidechain,
                    deadline: DEADLINE,
                };
                let saved = load_plugin_state(&self.paths, node, &key.identity())
                    .ok()
                    .flatten();
                host.load(
                    std::path::Path::new(&plugin.path),
                    &plugin.class_id,
                    options,
                    saved.as_deref(),
                )
                .map_err(|error| error.to_string())
            }
        };
        match loaded {
            Ok((control, processor)) => {
                let shared = Shared {
                    node,
                    layout: processor.layout(),
                    latency: processor.latency(),
                    processor: Arc::new(Mutex::new(processor)),
                    failures: self.failures.clone(),
                };
                if let Ok(mut failures) = self.failures.lock() {
                    failures.remove(&node);
                }
                state.problems.remove(&node);
                state.fresh.insert(node);
                state.loaded.insert(
                    node,
                    Loaded {
                        key,
                        control,
                        processor: shared.processor.clone(),
                        layout: shared.layout,
                    },
                );
                Box::new(shared)
            }
            Err(error) => {
                tracing::warn!(plugin = %plugin.name, %error, "plugin did not load");
                let reason = format!("{}: {error}", plugin.name);
                state.disabled.insert(node, reason.clone());
                unavailable(reason)
            }
        }
    }

    /// The saved routing and how each plugin in it is doing.
    pub(crate) fn view(&self) -> Result<AudioGraphView, String> {
        let rack = load_rack(&self.paths).map_err(|error| format!("{error:#}"))?;
        Ok(self.describe(rack, &self.lock()))
    }

    fn describe(&self, rack: Rack, state: &State) -> AudioGraphView {
        let failed = self
            .failures
            .lock()
            .map(|failures| failures.clone())
            .unwrap_or_default();
        let nodes = rack
            .plugins()
            .into_iter()
            .map(|(node, plugin)| {
                let layout = state
                    .loaded
                    .get(&node)
                    .map_or_else(|| unloaded_layout(plugin), |loaded| loaded.layout);
                NodeStatus {
                    node,
                    main_inputs: layout.main_inputs,
                    sidechain_inputs: layout.sidechain_inputs,
                    outputs: layout.outputs,
                    problem: state
                        .disabled
                        .get(&node)
                        .or_else(|| failed.get(&node))
                        .or_else(|| state.problems.get(&node))
                        .cloned(),
                }
            })
            .collect();
        AudioGraphView { rack, nodes }
    }

    /// Save `rack` for the next take on, after checking it, loading its
    /// plugins, and checking that it can be built. Nothing is saved when it
    /// cannot. Saving again is also what lets a plugin that failed to load be
    /// tried again. While a take holds the plugins, only a rack that keeps
    /// them as they are is saved, and their workers are left alone. A rack
    /// that is refused puts a running take's equalizers back as the saved
    /// one has them, undoing what a drag retuned on the way to it, as the
    /// editor shows them once it hears of the refusal.
    pub(crate) fn set_graph(&self, rack: Rack) -> Result<AudioGraphView, String> {
        self.save_graph(rack)
            .inspect_err(|_| self.retune(&load_rack(&self.paths).unwrap_or_default()))
    }

    fn save_graph(&self, rack: Rack) -> Result<AudioGraphView, String> {
        rack.validate().map_err(|error| error.to_string())?;
        let mut state = self.lock();
        if state.loaded.values().any(Loaded::in_use) {
            return self.save_while_held(rack, &state);
        }
        // Saving again is how a plugin that was left out is tried again.
        let (disabled, crashes) = (
            std::mem::take(&mut state.disabled),
            std::mem::take(&mut state.crashes),
        );
        state.retired.clear();
        state.fresh.clear();
        // A graph that is refused, by the compile or by the disk, leaves every
        // plugin as it was: the workers the compile replaced come back.
        let rollback = |state: &mut State| {
            for node in std::mem::take(&mut state.fresh) {
                state.loaded.remove(&node);
            }
            for (node, old) in std::mem::take(&mut state.retired) {
                state.loaded.insert(node, old);
            }
        };
        let trial = match self.compile(&rack, &mut state) {
            Ok(trial) => trial,
            Err(error) => {
                rollback(&mut state);
                (state.disabled, state.crashes) = (disabled, crashes);
                return Err(error.to_string());
            }
        };
        drop(trial);
        let before = load_rack(&self.paths).unwrap_or_default();
        if let Err(error) = save_rack(&self.paths, &rack) {
            rollback(&mut state);
            (state.disabled, state.crashes) = (disabled, crashes);
            return Err(format!("{error:#}"));
        }
        state.retired.clear();
        state.fresh.clear();
        // Only now, with the routing committed, is it safe to write the plugins'
        // settings: a plugin that replaced another under the same node id must
        // not overwrite the old one's settings if the routing could not be saved.
        for (node, loaded) in state.loaded.iter_mut() {
            let identity = loaded.key.identity();
            self.save_state(*node, &identity, &mut loaded.control);
        }
        // A node that is gone takes its settings with it, so that a node
        // added later under the same id does not inherit them.
        let kept = rack
            .plugins()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<HashSet<_>>();
        for (node, _) in before.plugins() {
            if !kept.contains(&node) {
                let _ = delete_plugin_state(&self.paths, node);
            }
        }
        state.loaded.retain(|node, _| kept.contains(node));
        self.retune(&rack);
        Ok(self.describe(rack, &state))
    }

    /// Show the editor of the plugin at `node`, once it has opened.
    pub(crate) fn open_editor(&self, node: NodeId) -> Result<(), String> {
        let mut state = self.lock();
        let plugin = state
            .loaded
            .get_mut(&node)
            .ok_or_else(|| format!("node {node} has no loaded plugin"))?;
        plugin
            .control
            .open_editor()
            .map_err(|error| error.to_string())
    }

    /// The process ids of the loaded plugins' workers, by node.
    #[cfg(test)]
    fn worker_pids(&self) -> Vec<u32> {
        self.lock()
            .loaded
            .values()
            .map(|loaded| loaded.control.worker_pid())
            .collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;

    use plugin_graph::{Branch, PluginRef, Rack, Sidechain, Step};

    use super::PluginChains;
    use crate::config::{Paths, load_rack, save_rack};

    pub(in crate::audio) fn scratch(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!("limen-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Paths {
            socket: dir.join("limen.sock"),
            log_file: dir.join("daemon.log"),
            cache_dir: dir.join("cache"),
            config_file: dir.join("config.toml"),
        }
    }

    pub(in crate::audio) fn registry(paths: Paths) -> std::sync::Arc<PluginChains> {
        PluginChains::new(paths, |_, _| {})
    }

    pub(in crate::audio) fn plugin_of(bundle: String, sidechain: Sidechain) -> Step {
        Step::Plugin {
            id: 2,
            plugin: PluginRef {
                path: bundle,
                class_id: String::new(),
                name: "plugin".to_string(),
                enabled: true,
                sidechain,
            },
        }
    }

    pub(in crate::audio) fn plugin_rack_of(bundle: String) -> Rack {
        Rack {
            steps: vec![plugin_of(bundle, Sidechain::Off)],
        }
    }

    #[test]
    fn a_rack_is_checked_before_it_is_saved() {
        let paths = scratch("chains-set");
        let chains = registry(paths.clone());
        let gain = Rack {
            steps: vec![Step::Gain {
                id: 2,
                name: None,
                enabled: true,
                db: -6.,
            }],
        };
        let mut repeated = gain.clone();
        repeated.steps.push(Step::Gain {
            id: 2,
            name: None,
            enabled: true,
            db: 3.,
        });

        let saved = chains.set_graph(gain.clone());
        let refused = chains.set_graph(repeated).err();
        assert_eq!(
            (
                saved.map(|view| view.rack),
                refused,
                load_rack(&paths).unwrap()
            ),
            (
                Ok(gain.clone()),
                Some("step 2 appears twice".to_string()),
                gain
            )
        );
    }

    #[test]
    fn a_plugin_that_cannot_load_is_passed_through_and_the_rest_of_the_rack_still_builds() {
        // Keyed, so it stands in with the side-chain channel the rack wires.
        let paths = scratch("chains-unavailable");
        let chains = registry(paths.clone());
        let rack = Rack {
            steps: vec![Step::Parallel {
                id: 3,
                branches: vec![
                    Branch::of(vec![plugin_of(
                        "/no/such/plugin.vst3".to_string(),
                        Sidechain::On,
                    )]),
                    Branch::of(Vec::new()),
                ],
            }],
        };
        save_rack(&paths, &rack).unwrap();
        let chain = chains.build();
        let view = chains.view().unwrap();
        let plugin = view.nodes.iter().find(|node| node.node == 2).unwrap();
        assert_eq!(
            (
                chain.is_some(),
                plugin.main_inputs,
                plugin.sidechain_inputs,
                plugin.outputs,
                plugin.problem.is_some()
            ),
            (true, 1, 1, 1, true)
        );
    }

    /// Runs a real plugin, given by `LIMEN_TEST_VST3` with the worker in
    /// `LIMEN_VST_WORKER`, through the saved graph the way takes and the
    /// routing page do.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_real_plugin_is_loaded_saved_run_and_reused() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let chains = registry(scratch("chains-real"));
        let view = chains.set_graph(plugin_rack_of(bundle.clone())).unwrap();
        let plugin = view.nodes.iter().find(|node| node.node == 2).unwrap();
        assert_eq!(
            (
                plugin.main_inputs >= 1,
                plugin.outputs >= 1,
                plugin.problem.clone()
            ),
            (true, true, None)
        );

        // The library finds the plugin in a folder of its own, and takes the
        // bundle when it is added by hand; neither is how a take loads it.
        let folder = std::env::temp_dir().join(format!("limen-real-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let name = std::path::Path::new(&bundle).file_name().unwrap();
        std::os::unix::fs::symlink(&bundle, folder.join(name)).unwrap();
        chains
            .set_library_folders(vec![folder.display().to_string()])
            .unwrap();
        let lists = |library: crate::ipc::audio::PluginLibrary| {
            library
                .plugins
                .iter()
                .any(|entry| std::path::Path::new(&entry.path).file_name() == Some(name))
        };
        let found = (
            lists(chains.scan_library().unwrap()),
            lists(chains.add_library_bundle(&bundle).unwrap()),
        );

        // A graph that uses the plugin keeps working once it is taken off the
        // list: nodes carry their own path.
        for entry in chains.plugin_library().unwrap().plugins {
            chains
                .remove_library_plugin(&entry.path, &entry.class_id)
                .unwrap();
        }

        let (first, failures) = take(&chains, None);
        let (second, _) = take(&chains, None);
        let loud = |pcm: &[i16]| pcm.iter().any(|sample| sample.unsigned_abs() > 300);
        assert_eq!(
            (
                first.len(),
                second.len(),
                loud(&first),
                loud(&second),
                failures,
                found,
            ),
            (16_000, 16_000, true, true, vec![], (true, true))
        );
    }

    /// One second through the saved graph, in 4800-frame chunks. With
    /// `kill`, the plugin's worker is killed after the first half.
    fn take(
        chains: &PluginChains,
        kill: Option<&dyn Fn()>,
    ) -> (Vec<i16>, Vec<plugin_graph::Failure>) {
        let mut chain = chains.build().expect("a chain");
        let signal = (0..48_000)
            .map(|frame| (frame as f32 * 0.05).sin() * 0.3)
            .collect::<Vec<_>>();
        let mut pcm = Vec::new();
        for (index, chunk) in signal.chunks(4800).enumerate() {
            if index == 5
                && let Some(kill) = kill
            {
                kill();
            }
            pcm.extend(chain.feed(chunk));
        }
        pcm.extend(chain.finish());
        (pcm, chain.failures())
    }

    /// A daemon that starts with a rack saved runs its plugins before any
    /// take, as an earlier daemon left them, so their editors can open.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_saved_rack_s_plugins_run_once_the_daemon_starts() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let paths = scratch("chains-start");
        registry(paths.clone())
            .set_graph(plugin_rack_of(bundle))
            .unwrap();
        let restarted = registry(paths);
        let before = restarted.worker_pids().len();
        restarted.start();
        assert_eq!((before, restarted.worker_pids().len()), (0, 1));
    }

    /// A worker that dies in the middle of a take costs that plugin only: the
    /// take still comes out whole, the next one loads the plugin again, and a
    /// plugin that dies again is left out, passed through, from then on.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_worker_killed_mid_take_is_loaded_again_once_and_then_left_out() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let chains = registry(scratch("chains-kill"));
        chains.set_graph(plugin_rack_of(bundle)).unwrap();
        let kill = || {
            for pid in chains.worker_pids() {
                // SAFETY: the pid is a child of this process that is still
                // owned by the registry.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        };
        let (first, first_failures) = take(&chains, Some(&kill));
        let (second, second_failures) = take(&chains, Some(&kill));
        let (third, third_failures) = take(&chains, None);
        let problem = chains
            .view()
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.node == 2)
            .and_then(|node| node.problem.clone());
        assert_eq!(
            (
                [first.len(), second.len(), third.len()],
                [first_failures.len(), second_failures.len()],
                third_failures.len(),
                problem.is_some_and(|problem| problem.contains("keeps failing")),
            ),
            ([16_000; 3], [1, 1], 1, true)
        );
    }

    /// A routing that is refused leaves the plugin's worker as it was.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_refused_rack_leaves_the_running_worker_alone() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let paths = scratch("chains-refused");
        let chains = registry(paths.clone());
        chains.set_graph(plugin_rack_of(bundle.clone())).unwrap();
        let before = chains.worker_pids();
        // Turning the side-chain on replaces the worker; the routing file
        // cannot be written, which refuses the rack after that.
        fs::remove_file(paths.audio_graph_file()).unwrap();
        fs::create_dir_all(paths.audio_graph_file()).unwrap();
        let keyed = Rack {
            steps: vec![plugin_of(bundle, Sidechain::On)],
        };
        let error = chains.set_graph(keyed).err();
        assert_eq!(
            (error.is_some(), chains.worker_pids() == before),
            (true, true)
        );
    }

    /// A real plugin beside a dry branch: the take comes out whole and
    /// audible, with the plugin working, which needs the dry branch held back
    /// by the plugin's latency for the two to be summed at all.
    #[test]
    #[ignore = "needs a worker and a plugin"]
    fn a_real_plugin_beside_a_dry_branch_runs_the_whole_take() {
        let bundle = std::env::var("LIMEN_TEST_VST3").expect("LIMEN_TEST_VST3");
        let chains = registry(scratch("chains-parallel"));
        let rack = Rack {
            steps: vec![Step::Parallel {
                id: 3,
                branches: vec![
                    Branch::of(vec![plugin_of(bundle, Sidechain::Off)]),
                    Branch::of(Vec::new()),
                ],
            }],
        };
        chains.set_graph(rack).unwrap();
        let (pcm, failures) = take(&chains, None);
        let loud = pcm.iter().any(|sample| sample.unsigned_abs() > 300);
        assert_eq!((pcm.len(), loud, failures), (16_000, true, vec![]));
    }
}
