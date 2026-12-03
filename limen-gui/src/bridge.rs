//! Tokio bridge for subscriptions, daemon lifecycle, and shortcut operations.

mod audio;
mod lifecycle;
mod models;
mod network;
mod tune;

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures_util::{Stream, TryStreamExt};
use limen_core::{
    Action as ShortcutAction, Backend, Balance, ConfigChange, DaemonHost, DaemonNotRunning,
    Delivery, KeySource, Keys, Launch, Ledger, ModelBackend, ModelRole, Paths, Provider, Push,
    Report, Service, SetupError, Shortcut, SignInStep, Subscription, clear, daemon_peer_pid, edit,
    set, setup, subscribe, terminate_daemon, v1,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

use crate::model::{Msg, Toast};
pub use audio::{AudioRequest, LibraryRequest, PresetRequest};
use lifecycle::{
    StartError, StartResult, is_outdated, request_with_timeout, restart, wait_for_socket_removal,
    wait_for_termination,
};
pub use models::ModelRequest;
pub use network::NetworkRequest;
pub use tune::Retunes;
#[cfg(test)]
pub(crate) use tune::Tune;

/// Commands sent from the GPUI thread to the bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeCommand {
    Start,
    Stop,
    ClearHistory,
    SpawnDaemon,
    RestartDaemon,
    ShutdownDaemon,
    TerminateDaemon,
    Shortcut(ShortcutRequest),
    Model(ModelRequest),
    Network(NetworkRequest),
    Audio(AudioRequest),
}

/// Shortcut writes executed through the same core operations as the CLI.
#[derive(Debug, Clone, PartialEq)]
pub enum ShortcutRequest {
    Setup {
        backend: Backend,
        keys: Keys,
    },
    Set {
        action: ShortcutAction,
        keys: Shortcut,
    },
    Clear {
        action: ShortcutAction,
    },
    Edit,
}

/// Events sent from the bridge to the GPUI thread.
#[derive(Debug)]
pub enum BridgeEvent {
    Msg(Msg),
    OfferTerminate,
    ShortcutReport(Result<Report, ShortcutFailure>),
    /// A provider's settings as read from the config file.
    ProviderLoaded {
        role: ModelRole,
        id: u64,
        result: Result<(Provider, KeySource), String>,
    },
    /// How saving a provider ended.
    ProviderSaved {
        role: ModelRole,
        id: u64,
        result: Result<ConfigChange, String>,
    },
    /// The models a server offers, or why it listed none.
    Models {
        role: ModelRole,
        request: u64,
        models: Result<Vec<String>, String>,
    },
    /// Whether the model answered, or why it did not.
    ModelChecked {
        role: ModelRole,
        id: u64,
        result: Result<(), String>,
    },
    /// Whether a sign-in to `subscription` is kept.
    SignedIn {
        subscription: Subscription,
        signed_in: bool,
    },
    /// The usage ledger and the providers' card order, or why they could
    /// not be read.
    UsageRead(Result<(Ledger, Vec<Service>), String>),
    /// The provider of each role that reports a balance, and its balance
    /// or why it could not be asked.
    Balances(Vec<(ModelRole, Service, Result<Balance, String>)>),
    /// What the sign-in `id` asks the user to do now.
    SignInStep {
        id: u64,
        step: SignInStep,
    },
    /// How the sign-in `id` ended.
    SignInEnded {
        id: u64,
        result: Result<(), String>,
    },
    /// The proxy settings as read from the config file, and whether its
    /// password is saved.
    NetworkLoaded {
        id: u64,
        result: Result<(limen_core::Network, limen_core::ProxyPassword), String>,
    },
    /// How saving the proxy settings ended.
    NetworkSaved {
        id: u64,
        result: Result<ConfigChange, String>,
    },
    /// The routing graph and the state of its nodes, as the daemon has it.
    AudioGraph {
        id: u64,
        result: Result<limen_core::AudioGraphView, String>,
    },
    /// The plugin library, as the daemon has it after a request about it.
    AudioLibrary {
        id: u64,
        result: Result<limen_core::PluginLibrary, String>,
    },
    /// Whether a plugin's editor opened.
    AudioEditor {
        result: Result<(), String>,
    },
    /// The test recording, before and after the graph.
    AudioTest {
        id: u64,
        result: Result<limen_core::TestFiles, String>,
    },
    /// The equalizer presets saved, after a request about them.
    AudioPresets {
        id: u64,
        result: Result<Vec<parametric_eq::Preset>, String>,
    },
    Toast(Toast),
}

/// A failed shortcut operation and the effects completed before the failure.
#[derive(Debug)]
pub struct ShortcutFailure {
    pub report: Report,
    pub message: String,
}

type ShortcutTasks = JoinSet<Result<Report, ShortcutFailure>>;

/// Start a current-thread Tokio runtime on a dedicated native thread.
/// What the bridge reaches: the user's files and daemon, and the backend
/// that lists the models a provider offers.
pub(crate) struct Env {
    pub(crate) paths: Paths,
    pub(crate) models: Arc<dyn ModelBackend>,
    /// Where the daemon this bridge starts runs.
    pub(crate) host: DaemonHost,
    /// The sign-in under way, which another sign-in or a cancel abandons.
    pub(crate) signing: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
    /// The bands of the equalizer being dragged, for the running take.
    tuner: tune::Tuner,
}

/// The bridge thread, stopped over a line of its own: the command queue
/// may sit unread while the bridge waits for room in the event queue, which
/// the GPUI thread stops draining once it blocks on [`Self::stop`].
pub struct BridgeThread {
    quit: oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl BridgeThread {
    /// Stop the bridge, then the daemon this process hosts; blocks until
    /// both are gone, even if GPUI tasks still hold command senders.
    pub fn stop(self) {
        let _ = self.quit.send(());
        let _ = self.thread.join();
    }
}

pub fn start(
    paths: Paths,
    models: Arc<dyn ModelBackend>,
    host: DaemonHost,
) -> (
    mpsc::Sender<BridgeCommand>,
    Retunes,
    mpsc::Receiver<BridgeEvent>,
    BridgeThread,
) {
    let (commands, command_rx) = mpsc::channel(32);
    let (tuner, retunes, following) = tune::Tuner::new(paths.clone());
    let (events, event_rx) = mpsc::channel(64);
    let (quit, quit_rx) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("limen-bridge".to_string())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("bridge runtime");
            let env = Env {
                paths,
                models,
                host,
                signing: Default::default(),
                tuner,
            };
            runtime.block_on(async {
                let tuning = tokio::spawn(following);
                // Dropping `run` wherever it waits also drops its spawn gate,
                // which aborts a start or restart still under way.
                tokio::select! {
                    () = run(&env, events, command_rx) => {}
                    _ = quit_rx => {}
                }
                tuning.abort();
                // A daemon this process hosts must unlink its socket before
                // the process goes away.
                if let Err(error) = env.host.stop(&env.paths).await {
                    tracing::warn!(error = %format!("{error:#}"), "daemon did not stop");
                }
            });
        })
        .expect("failed to spawn bridge thread");
    (commands, retunes, event_rx, BridgeThread { quit, thread })
}

#[derive(Debug, Clone, Copy)]
struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(Duration::from_millis(500))
    }
}

impl Backoff {
    fn next(&mut self) -> Duration {
        let current = self.0;
        self.0 = (self.0 * 2).min(Duration::from_secs(5));
        current
    }
}

#[derive(Debug, Clone, Copy)]
enum StartMode {
    Spawn,
    Restart,
}

struct SpawnGate {
    task: Option<JoinHandle<StartResult>>,
}

/// A start the bridge no longer waits for must not finish behind its back:
/// it could bring up a daemon after the host was told to stop.
impl Drop for SpawnGate {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl SpawnGate {
    fn start(&mut self, env: &Env, mode: StartMode) -> bool {
        if self.task.is_some() {
            return false;
        }
        let paths = env.paths.clone();
        let host = env.host.clone();
        self.task = Some(tokio::spawn(async move {
            match mode {
                StartMode::Spawn => host
                    .start(&paths)
                    .await
                    .map_err(|error| StartError::Failed(format!("{error:#}"))),
                StartMode::Restart => restart(&paths, &host).await,
            }
        }));
        true
    }

    async fn finish(&mut self) -> Option<StartResult> {
        match &mut self.task {
            Some(task) => Some(
                task.await
                    .unwrap_or_else(|error| Err(StartError::Failed(error.to_string()))),
            ),
            None => std::future::pending().await,
        }
    }
}

#[tracing::instrument(skip_all)]
async fn run(
    env: &Env,
    events: mpsc::Sender<BridgeEvent>,
    mut commands: mpsc::Receiver<BridgeCommand>,
) {
    let mut backoff = Backoff::default();
    let mut spawn = SpawnGate { task: None };
    let mut shortcuts = ShortcutTasks::new();
    let mut stream: Option<Pin<Box<dyn Stream<Item = Result<Push>>>>> = None;
    let mut next_connect = tokio::time::Instant::now();
    let mut stopped = false;
    loop {
        tokio::select! {
            command = commands.recv() => {
                match command {
                    None => return,
                    Some(command) => handle_command(
                        env,
                        &events,
                        command,
                        &mut stream,
                        &mut spawn,
                        &mut stopped,
                        &mut shortcuts,
                    ).await,
                }
            }
            result = shortcuts.join_next(), if !shortcuts.is_empty() => {
                match result {
                    Some(Ok(result)) => {
                        let _ = events.send(BridgeEvent::ShortcutReport(result)).await;
                    }
                    Some(Err(error)) => {
                        let _ = events.send(BridgeEvent::Msg(Msg::CommandError {
                            message: format!("shortcut operation failed: {error}"),
                        })).await;
                    }
                    None => {}
                }
            }
            outcome = spawn.finish() => {
                let Some(outcome) = outcome else { continue; };
                spawn.task = None;
                match outcome {
                    Ok(()) => {
                        stopped = false;
                        next_connect = tokio::time::Instant::now();
                        let _ = events.send(BridgeEvent::Msg(Msg::DaemonReplaced)).await;
                    }
                    Err(StartError::Outdated(message)) => {
                        stopped = true;
                        let _ = events.send(BridgeEvent::Msg(Msg::DaemonError { message })).await;
                        let _ = events.send(BridgeEvent::OfferTerminate).await;
                    }
                    Err(StartError::Failed(log_tail)) => {
                        stopped = true;
                        let _ = events.send(BridgeEvent::Msg(Msg::SpawnFailed { log_tail })).await;
                    }
                }
            }
            _ = tokio::time::sleep_until(next_connect), if stream.is_none() && spawn.task.is_none() && !stopped => {
                match subscribe(&env.paths, v1::Analysis::On).await {
                    Ok(mut candidate) => match tokio::time::timeout(Duration::from_secs(3), candidate.try_next()).await.unwrap_or_else(|_| Err(anyhow::anyhow!("subscription hello timed out"))) {
                        Ok(Some(Push::Hello { protocol, .. })) if protocol != 1 => {
                            stopped = true;
                            let _ = events.send(BridgeEvent::Msg(Msg::DaemonError {
                                message: format!("unsupported protocol {protocol}; supported: 1"),
                            })).await;
                            let _ = events.send(BridgeEvent::OfferTerminate).await;
                        }
                        Ok(Some(Push::Hello { protocol, daemon_version })) => {
                            match daemon_peer_pid(&env.paths).await {
                                Ok(daemon_pid) => {
                                    let _ = events.send(BridgeEvent::Msg(Msg::Hello { protocol, daemon_version, daemon_pid })).await;
                                    backoff = Backoff::default();
                                    stream = Some(Box::pin(candidate));
                                }
                                Err(error) => {
                                    let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: format!("{error:#}") })).await;
                                    next_connect = tokio::time::Instant::now() + backoff.next();
                                }
                            }
                        }
                        Ok(Some(Push::Error { message })) => {
                            if is_outdated(&message) {
                                stopped = true;
                                let _ = events.send(BridgeEvent::Msg(Msg::DaemonError { message: message.clone() })).await;
                                let _ = events.send(BridgeEvent::OfferTerminate).await;
                            } else {
                                let _ = events.send(BridgeEvent::Msg(Msg::CommandError { message })).await;
                            }
                            next_connect = tokio::time::Instant::now() + backoff.next();
                        }
                        Ok(Some(_)) | Ok(None) | Err(_) => {
                            let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: "subscription ended".to_string() })).await;
                            next_connect = tokio::time::Instant::now() + backoff.next();
                        }
                    },
                    Err(error) => {
                        if error.downcast_ref::<DaemonNotRunning>().is_some() && spawn.task.is_none() {
                            let _ = events.send(BridgeEvent::Msg(Msg::NotRunning)).await;
                            spawn.start(env, StartMode::Spawn);
                        } else {
                            let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: format!("{error:#}") })).await;
                            next_connect = tokio::time::Instant::now() + backoff.next();
                        }
                    }
                }
            }
            push = next_push(&mut stream), if stream.is_some() => {
                match push {
                    Some(Ok(Push::Snapshot(snapshot))) => {
                        let _ = events.send(BridgeEvent::Msg(Msg::Snapshot(snapshot))).await;
                    }
                    Some(Ok(Push::Level { rms, dbfs, bands })) => {
                        let _ = events.send(BridgeEvent::Msg(Msg::Level(limen_core::Level { rms, dbfs, bands }))).await;
                    }
                    Some(Ok(Push::Spectra { eqs })) => {
                        let _ = events.send(BridgeEvent::Msg(Msg::Spectra(eqs))).await;
                    }
                    Some(Ok(Push::Hello { .. })) => {}
                    Some(Ok(Push::Error { message })) => {
                        if is_outdated(&message) {
                            stopped = true;
                            let _ = events.send(BridgeEvent::Msg(Msg::DaemonError { message })).await;
                            let _ = events.send(BridgeEvent::OfferTerminate).await;
                        } else {
                            let _ = events.send(BridgeEvent::Msg(Msg::CommandError { message: message.clone() })).await;
                            let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: message })).await;
                            next_connect = tokio::time::Instant::now() + backoff.next();
                        }
                        stream = None;
                    }
                    Some(Err(error)) => {
                        let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: format!("{error:#}") })).await;
                        stream = None;
                        next_connect = tokio::time::Instant::now() + backoff.next();
                    }
                    None => {
                        let _ = events.send(BridgeEvent::Msg(Msg::Disconnected { reason: "daemon closed the connection".to_string() })).await;
                        stream = None;
                        next_connect = tokio::time::Instant::now() + backoff.next();
                    }
                }
            }
        }
    }
}

async fn next_push(
    stream: &mut Option<Pin<Box<dyn Stream<Item = Result<Push>>>>>,
) -> Option<Result<Push>> {
    match stream {
        Some(stream) => match stream.try_next().await {
            Ok(push) => push.map(Ok),
            Err(error) => Some(Err(error)),
        },
        None => std::future::pending().await,
    }
}

async fn handle_command(
    env: &Env,
    events: &mpsc::Sender<BridgeEvent>,
    command: BridgeCommand,
    stream: &mut Option<Pin<Box<dyn Stream<Item = Result<Push>>>>>,
    spawn: &mut SpawnGate,
    stopped: &mut bool,
    shortcuts: &mut ShortcutTasks,
) {
    let paths = &env.paths;
    match command {
        BridgeCommand::Start => match request_with_timeout(paths, &v1::Request::Start).await {
            Ok(v1::Reply::Accepted { .. }) => {}
            Ok(v1::Reply::Error { message }) => {
                let _ = events
                    .send(BridgeEvent::Msg(Msg::CommandError { message }))
                    .await;
            }
            Ok(_) => {
                let _ = events
                    .send(BridgeEvent::Msg(Msg::CommandError {
                        message: "unexpected start reply".to_string(),
                    }))
                    .await;
            }
            Err(error) => {
                let _ = events
                    .send(BridgeEvent::Msg(Msg::CommandError {
                        message: format!("{error:#}"),
                    }))
                    .await;
            }
        },
        BridgeCommand::Stop => {
            match request_with_timeout(
                paths,
                &v1::Request::Stop {
                    delivery: Delivery::Keep,
                },
            )
            .await
            {
                Ok(v1::Reply::Accepted { take }) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::StopAccepted { take }))
                        .await;
                }
                Ok(v1::Reply::Error { message }) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError { message }))
                        .await;
                }
                Ok(_) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: "unexpected stop reply".to_string(),
                        }))
                        .await;
                }
                Err(error) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: format!("{error:#}"),
                        }))
                        .await;
                }
            }
        }
        BridgeCommand::ClearHistory => {
            match request_with_timeout(paths, &v1::Request::ClearHistory).await {
                Ok(v1::Reply::Ok) => {}
                Ok(v1::Reply::Error { message }) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError { message }))
                        .await;
                }
                Ok(_) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: "unexpected clear_history reply".to_string(),
                        }))
                        .await;
                }
                Err(error) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: format!("{error:#}"),
                        }))
                        .await;
                }
            }
        }
        BridgeCommand::SpawnDaemon => {
            *stopped = false;
            spawn.start(env, StartMode::Spawn);
        }
        BridgeCommand::RestartDaemon => {
            *stopped = false;
            spawn.start(env, StartMode::Restart);
        }
        BridgeCommand::ShutdownDaemon => {
            match request_with_timeout(paths, &v1::Request::Shutdown).await {
                Ok(v1::Reply::Ok) => match wait_for_socket_removal(paths).await {
                    Ok(()) => {
                        *stopped = true;
                        *stream = None;
                        let _ = events.send(BridgeEvent::Msg(Msg::DaemonStopped)).await;
                    }
                    Err(StartError::Outdated(message) | StartError::Failed(message)) => {
                        let _ = events
                            .send(BridgeEvent::Msg(Msg::CommandError { message }))
                            .await;
                    }
                },
                Ok(v1::Reply::Error { message }) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::DaemonError { message }))
                        .await;
                    let _ = events.send(BridgeEvent::OfferTerminate).await;
                }
                Ok(_) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: "unexpected shutdown reply".to_string(),
                        }))
                        .await;
                }
                Err(error) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError {
                            message: format!("{error:#}"),
                        }))
                        .await;
                }
            }
        }
        BridgeCommand::TerminateDaemon => match terminate_daemon(paths).await {
            Ok(termination) => match wait_for_termination(paths, termination).await {
                Ok(()) => {
                    *stopped = true;
                    *stream = None;
                    let _ = events.send(BridgeEvent::Msg(Msg::DaemonStopped)).await;
                }
                Err(StartError::Outdated(message) | StartError::Failed(message)) => {
                    let _ = events
                        .send(BridgeEvent::Msg(Msg::CommandError { message }))
                        .await;
                }
            },
            Err(error) => {
                let _ = events
                    .send(BridgeEvent::Msg(Msg::CommandError {
                        message: format!("{error:#}"),
                    }))
                    .await;
            }
        },
        BridgeCommand::Shortcut(request) => {
            let paths = paths.clone();
            shortcuts.spawn(async move { run_shortcut(&paths, request).await });
        }
        BridgeCommand::Model(request) => models::handle(env, events, request),
        BridgeCommand::Network(request) => network::handle(env, events, request),
        BridgeCommand::Audio(request) => audio::handle(env, events, request),
    }
}

async fn run_shortcut(paths: &Paths, request: ShortcutRequest) -> Result<Report, ShortcutFailure> {
    let result = match request {
        ShortcutRequest::Setup { backend, keys } => setup(paths, backend, keys, Launch::Gui).await,
        ShortcutRequest::Set { action, keys } => set(paths, action, keys).await,
        ShortcutRequest::Clear { action } => clear(paths, action).await,
        ShortcutRequest::Edit => edit(paths).await,
    };
    result.map_err(|error| {
        let message = match &error {
            SetupError::Usage { message, .. } => message.clone(),
            SetupError::Runtime { error, .. } => format!("{error:#}"),
        };
        ShortcutFailure {
            report: error.report().clone(),
            message,
        }
    })
}

#[cfg(test)]
mod tests;
