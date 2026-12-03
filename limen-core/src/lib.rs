//! Core daemon, IPC, configuration, and shortcut operations for Limen.
//!
//! Implementation modules stay private; frontends depend only on the
//! documented re-exports in this module.

mod attempts;
mod audio;
mod backend;
mod config;
mod connection;
mod daemon;
mod dictation;
mod input_method;
mod ipc;
mod models;
mod network;
mod notify;
mod polish;
mod provider;
mod reload;
mod session;
mod shortcut;
mod task;
mod usage;

pub use audio::{BANDS, Bands, GRAPH_RATE, Level, Playback, Spectrum};
pub use backend::{
    Api, BoxFuture, ChatModel, Connection, Exchange, Finish, ModelBackend, PriceList, Reply, Shape,
    SignInPrompt, SignInStep, Subscription, Take, Transcriber, Transcript, Transient, Usage,
};
pub use config::{
    ApiKey, ChatApi, Config, Format, KeyChange, Paths, ProviderOptions, Proxy, ProxyLogin,
    ProxyMode, Service, ShortcutConfig, eq_presets, save_eq_preset,
};
#[cfg(target_os = "macos")]
pub use daemon::EmbeddedDaemon;
pub use daemon::run as run_daemon;
pub use daemon::snapshot::{
    ConfigSummary, DictationStatus, ErrorEntry, HistoryEntry, HistoryOutcome, RequestEntry,
    RequestOutcome, StateSnapshot,
};
pub use daemon::{DaemonHost, DaemonTermination, daemon_peer_pid, terminate_daemon};
pub use dictation::{Control, DictationState, DictationView, MIN_HOLD};
pub use ipc::audio::{
    AudioGraphView, NodeStatus, PluginEntry, PluginLibrary, RemovedPlugin, ScanFailure, TestFiles,
};
pub use ipc::v1::Delivery;
pub use ipc::wire::{Push, WireSnapshot};
pub use ipc::{DaemonNotRunning, SocketIdentity, request, send, subscribe, v1};
pub use models::{
    KeySource, KeyState, ModelRole, Polishing, Provider, check_model, list_models, load_provider,
    save_provider,
};
pub use network::{Network, ProxyPassword, configured_proxy, load_network, save_network};
pub use provider::probe;
pub use reload::ConfigChange;
pub use shortcut::Launch;
#[cfg(target_os = "macos")]
pub use shortcut::carbon::EventPump;
#[cfg(target_os = "linux")]
pub use shortcut::desktop_entry::APP_ID;
pub use shortcut::program::Program;
pub use shortcut::setup::{GnomeBinding, GnomeStatus, configured as shortcut_config};
pub use shortcut::setup::{
    Keys, Note, Report, SetupError, clear, daemon_status as shortcut_status, edit, gnome_status,
    set, setup,
};
pub use shortcut::status::{PerAction, SessionState, ShortcutStatus, Trigger};
pub use shortcut::{Action, Backend, HoldEdge, Shortcut, ShortcutError};
pub use usage::{
    Balance, Ledger, Money, ProviderUsage, Tally, UsageRow, balance, local_day, read_card_order,
    read_usage, save_card_order, today,
};
