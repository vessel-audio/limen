//! Long-lived subscriptions driven directly by daemon watch channels.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Semaphore, watch};

use super::v1::Analysis;
use super::wire::{Push, WireSnapshot};
use crate::audio::{Level, Spectrum};
use crate::daemon::snapshot::{MAX_PUSH_BYTES, StateSnapshot};
use crate::dictation::DictationState;
use crate::shortcut::status::ShortcutStatus;

const MAX_SUBSCRIBERS: usize = 8;
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);

/// Shared watch sources and the process-wide subscriber limit.
#[derive(Clone)]
pub(crate) struct Watchers {
    snapshots: watch::Receiver<StateSnapshot>,
    shortcuts: watch::Receiver<ShortcutStatus>,
    levels: watch::Receiver<Level>,
    spectra: watch::Receiver<Vec<Spectrum>>,
    subscribers: Arc<Semaphore>,
}

impl Watchers {
    pub(crate) fn new(
        snapshots: watch::Receiver<StateSnapshot>,
        shortcuts: watch::Receiver<ShortcutStatus>,
        levels: watch::Receiver<Level>,
        spectra: watch::Receiver<Vec<Spectrum>>,
    ) -> Self {
        Self {
            snapshots,
            shortcuts,
            levels,
            spectra,
            subscribers: Arc::new(Semaphore::new(MAX_SUBSCRIBERS)),
        }
    }
}

#[cfg(test)]
impl Watchers {
    pub(crate) fn idle() -> Self {
        use crate::daemon::snapshot::{ConfigSummary, DictationStatus};
        use crate::dictation::DictationState;
        use crate::shortcut::status::{PerAction, SessionState};
        use crate::shortcut::{Backend, Shortcut};

        let state = StateSnapshot {
            take: 0,
            dictation: DictationStatus {
                state: DictationState::Idle,
                since_ms: None,
            },
            queued: false,
            history: Vec::new(),
            last_error: None,
            requests: Vec::new(),
            config: ConfigSummary {
                input_method: "fcitx5".to_string(),
                provider_model: "test".to_string(),
                provider_url: "http://127.0.0.1".to_string(),
                polish_enabled: false,
            },
        };
        let shortcut = ShortcutStatus {
            backend: Backend::None,
            session: SessionState::Disabled,
            preferred: PerAction {
                toggle: Shortcut::DEFAULT_TOGGLE,
                hold: Shortcut::DEFAULT_HOLD,
            },
            actual: PerAction::default(),
            last_error: None,
        };
        Self::new(
            watch::channel(state).1,
            watch::channel(shortcut).1,
            watch::channel(Level::SILENCE).1,
            watch::channel(Vec::new()).1,
        )
    }
}

/// Own one long-lived connection after its subscribe request was parsed;
/// with `analysis` on, it also carries what the equalizers hear.
pub(super) async fn run(
    mut read: OwnedReadHalf,
    mut write: OwnedWriteHalf,
    watchers: Watchers,
    analysis: Analysis,
) -> Result<()> {
    let _permit = match Arc::clone(&watchers.subscribers).try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            let reply = super::v1::Reply::Error {
                message: "too many subscribers".to_string(),
            };
            write
                .write_all(format!("{}\n", reply.to_line()).as_bytes())
                .await?;
            write.flush().await?;
            return Ok(());
        }
    };
    write_push(&mut write, &Push::hello()).await?;
    let mut snapshots = watchers.snapshots;
    let mut shortcuts = watchers.shortcuts;
    let levels = watchers.levels;
    let mut spectra = watchers.spectra;
    let mut seq = 1;
    push_snapshot(&mut write, &mut snapshots, &mut shortcuts, &mut seq).await?;
    let mut level_tick = tokio::time::interval(LEVEL_INTERVAL);
    level_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_level = Level::SILENCE;
    let mut buffer = [0; 1024];
    loop {
        tokio::select! {
            changed = snapshots.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                push_snapshot(&mut write, &mut snapshots, &mut shortcuts, &mut seq).await?;
            }
            changed = shortcuts.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                push_snapshot(&mut write, &mut snapshots, &mut shortcuts, &mut seq).await?;
            }
            _ = level_tick.tick() => {
                let recording = matches!(snapshots.borrow().dictation.state, DictationState::Recording { .. });
                match recording {
                    false => last_level = Level::SILENCE,
                    true => {
                        let level = *levels.borrow();
                        if level != last_level {
                            write_push(&mut write, &Push::level(level)).await?;
                            last_level = level;
                        }
                    }
                }
                // Whatever the dictation does: a test recording runs the
                // graph too, outside any take.
                match (analysis, spectra.has_changed()) {
                    (Analysis::On, Ok(true)) => {
                        let eqs = spectra.borrow_and_update().clone();
                        write_push(&mut write, &Push::Spectra { eqs }).await?;
                    }
                    (Analysis::On, Ok(false) | Err(_)) | (Analysis::Off, _) => {}
                }
            }
            result = read.read(&mut buffer) => {
                match result {
                    Ok(0) | Err(_) => return Ok(()),
                    Ok(_) => {}
                }
            }
        }
    }
}

async fn push_snapshot(
    write: &mut OwnedWriteHalf,
    snapshots: &mut watch::Receiver<StateSnapshot>,
    shortcuts: &mut watch::Receiver<ShortcutStatus>,
    seq: &mut u64,
) -> Result<()> {
    let state = snapshots.borrow_and_update().clone();
    let shortcut = shortcuts.borrow_and_update().clone();
    write_push(
        write,
        &Push::Snapshot(Box::new(WireSnapshot::new(*seq, state, shortcut))),
    )
    .await?;
    *seq += 1;
    Ok(())
}

async fn write_push(write: &mut OwnedWriteHalf, push: &Push) -> Result<()> {
    let mut line = serde_json::to_vec(push).context("serialize subscription push")?;
    if line.len() > MAX_PUSH_BYTES {
        bail!("subscription push exceeds {MAX_PUSH_BYTES} bytes");
    }
    line.push(b'\n');
    tokio::time::timeout(WRITE_TIMEOUT, async {
        write.write_all(&line).await?;
        write.flush().await
    })
    .await
    .context("subscription write timeout")??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::sync::{mpsc, watch};

    use super::{Level, Spectrum, Watchers};
    use crate::daemon::snapshot::{
        ConfigSummary, DictationStatus, FIELD_CAP, HistoryEntry, HistoryOutcome, StateSnapshot,
    };
    use crate::dictation::{Control, DictationState};
    use crate::ipc::wire::Push;
    use crate::ipc::{Command, handle_conn};
    use crate::shortcut::status::{PerAction, SessionState, ShortcutStatus};
    use crate::shortcut::{Backend, Shortcut};

    fn state() -> StateSnapshot {
        StateSnapshot {
            take: 0,
            dictation: DictationStatus {
                state: DictationState::Idle,
                since_ms: None,
            },
            queued: false,
            history: Vec::new(),
            last_error: None,
            requests: Vec::new(),
            config: ConfigSummary {
                input_method: "fcitx5".to_string(),
                provider_model: "test".to_string(),
                provider_url: "http://127.0.0.1".to_string(),
                polish_enabled: false,
            },
        }
    }

    fn shortcut() -> ShortcutStatus {
        ShortcutStatus {
            backend: Backend::None,
            session: SessionState::Disabled,
            preferred: PerAction {
                toggle: Shortcut::DEFAULT_TOGGLE,
                hold: Shortcut::DEFAULT_HOLD,
            },
            actual: PerAction::default(),
            last_error: None,
        }
    }

    /// The watchers of a daemon, and what feeds each.
    struct Sources {
        watchers: Watchers,
        snapshots: watch::Sender<StateSnapshot>,
        shortcuts: watch::Sender<ShortcutStatus>,
        levels: watch::Sender<Level>,
        spectra: watch::Sender<Vec<Spectrum>>,
    }

    fn sources() -> Sources {
        let (snapshots, snapshots_rx) = watch::channel(state());
        let (shortcuts, shortcuts_rx) = watch::channel(shortcut());
        let (levels, levels_rx) = watch::channel(Level::SILENCE);
        let (spectra, spectra_rx) = watch::channel(Vec::new());
        Sources {
            watchers: Watchers::new(snapshots_rx, shortcuts_rx, levels_rx, spectra_rx),
            snapshots,
            shortcuts,
            levels,
            spectra,
        }
    }

    async fn read_push(reader: &mut BufReader<UnixStream>) -> Push {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[tokio::test]
    async fn hello_snapshot_and_coalesced_changes_arrive_in_order() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let Sources {
            watchers,
            snapshots,
            shortcuts,
            levels: _levels,
            spectra: _spectra,
        } = sources();
        let (commands, _commands) = mpsc::channel(1);
        tokio::spawn(handle_conn(server, commands, watchers));
        client
            .write_all(b"{\"v\":1,\"type\":\"subscribe\"}\n")
            .await
            .unwrap();
        let mut reader = BufReader::new(client);
        assert!(matches!(
            read_push(&mut reader).await,
            Push::Hello { protocol: 1, .. }
        ));
        assert!(matches!(
            read_push(&mut reader).await,
            Push::Snapshot(snapshot) if snapshot.seq == 1
        ));

        snapshots.send_modify(|state| state.take = 2);
        shortcuts.send_modify(|status| {
            status.last_error = Some("x".repeat(5000));
            status.actual.toggle = Some(crate::shortcut::status::Trigger {
                description: "d".repeat(300),
                shortcuts: vec![Shortcut::DEFAULT_TOGGLE; 5],
            });
        });
        let snapshot = match read_push(&mut reader).await {
            Push::Snapshot(snapshot) => snapshot,
            other => panic!("expected snapshot, got {other:?}"),
        };
        assert_eq!(snapshot.seq, 2);
        assert_eq!(snapshot.state.take, 2);
        assert_eq!(snapshot.shortcut.last_error.unwrap().len(), 4096);
        let trigger = snapshot.shortcut.actual.toggle.unwrap();
        assert_eq!(trigger.description.len(), 256);
        assert_eq!(trigger.shortcuts.len(), 4);
    }

    #[tokio::test]
    async fn levels_are_rate_limited_and_only_pushed_while_recording() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let Sources {
            watchers,
            snapshots,
            shortcuts: _shortcuts,
            levels,
            spectra: _spectra,
        } = sources();
        let (commands, _commands) = mpsc::channel(1);
        tokio::spawn(handle_conn(server, commands, watchers));
        client
            .write_all(b"{\"v\":1,\"type\":\"subscribe\"}\n")
            .await
            .unwrap();
        let mut reader = BufReader::new(client);
        let _hello = read_push(&mut reader).await;
        let _snapshot = read_push(&mut reader).await;
        snapshots.send_modify(|state| {
            state.dictation.state = DictationState::Recording {
                control: Control::Toggle,
            };
        });
        levels.send_replace(Level {
            rms: 0.5,
            dbfs: -6.0,
            ..Level::SILENCE
        });
        loop {
            if matches!(read_push(&mut reader).await, Push::Level { .. }) {
                break;
            }
        }
        snapshots.send_modify(|state| {
            state.dictation.state = DictationState::Idle;
        });
        levels.send_replace(Level {
            rms: 0.75,
            dbfs: -2.5,
            ..Level::SILENCE
        });
        loop {
            if matches!(read_push(&mut reader).await, Push::Snapshot(_)) {
                break;
            }
        }
        let mut line = String::new();
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(150),
            reader.read_line(&mut line),
        )
        .await;
        assert!(result.is_err(), "level pushed outside recording: {line}");
    }

    /// A subscription on a fresh connection, past its hello and first
    /// snapshot, asking with `line`.
    async fn subscribed(watchers: Watchers, line: &[u8]) -> BufReader<UnixStream> {
        let (mut client, server) = UnixStream::pair().unwrap();
        let (commands, _commands) = mpsc::channel(1);
        tokio::spawn(handle_conn(server, commands, watchers));
        client.write_all(line).await.unwrap();
        let mut reader = BufReader::new(client);
        let _hello = read_push(&mut reader).await;
        let _snapshot = read_push(&mut reader).await;
        reader
    }

    /// The next push within 250 ms, two ticks and a half.
    async fn next_push(reader: &mut BufReader<UnixStream>) -> Option<Push> {
        let mut line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_millis(250),
            reader.read_line(&mut line),
        )
        .await
        .ok()
        .map(|read| {
            read.unwrap();
            serde_json::from_str(&line).unwrap()
        })
    }

    #[tokio::test]
    async fn what_the_equalizers_hear_reaches_a_subscriber_that_asks_once_per_change_while_idle() {
        let Sources {
            watchers,
            snapshots: _snapshots,
            shortcuts: _shortcuts,
            levels: _levels,
            spectra,
        } = sources();
        let mut asking = subscribed(
            watchers.clone(),
            b"{\"v\":1,\"type\":\"subscribe\",\"analysis\":\"on\"}\n",
        )
        .await;
        let mut not_asking = subscribed(watchers, b"{\"v\":1,\"type\":\"subscribe\"}\n").await;
        let heard = vec![Spectrum {
            node: 2,
            db: vec![-40; 96],
        }];
        spectra.send_replace(heard.clone());
        let told = next_push(&mut asking).await;
        let repeated = next_push(&mut asking).await;
        spectra.send_replace(Vec::new());
        let cleared = next_push(&mut asking).await;
        assert_eq!(
            (told, repeated, cleared, next_push(&mut not_asking).await),
            (
                Some(Push::Spectra { eqs: heard }),
                None,
                Some(Push::Spectra { eqs: Vec::new() }),
                None
            )
        );
    }

    #[tokio::test]
    async fn the_ninth_subscriber_is_rejected() {
        let Sources {
            watchers,
            snapshots: _snapshots,
            shortcuts: _shortcuts,
            levels: _levels,
            spectra: _spectra,
        } = sources();
        let (commands, _commands) = mpsc::channel(8);
        let mut tasks = Vec::new();
        let mut readers = Vec::new();
        for _ in 0..8 {
            let (mut client, server) = UnixStream::pair().unwrap();
            tasks.push(tokio::spawn(handle_conn(
                server,
                commands.clone(),
                watchers.clone(),
            )));
            client
                .write_all(b"{\"v\":1,\"type\":\"subscribe\"}\n")
                .await
                .unwrap();
            let mut reader = BufReader::new(client);
            let _hello = read_push(&mut reader).await;
            let _snapshot = read_push(&mut reader).await;
            readers.push(reader);
        }
        let (mut client, server) = UnixStream::pair().unwrap();
        tasks.push(tokio::spawn(handle_conn(server, commands, watchers)));
        client
            .write_all(b"{\"v\":1,\"type\":\"subscribe\"}\n")
            .await
            .unwrap();
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply).await.unwrap();
        assert_eq!(
            reply,
            "{\"type\":\"error\",\"message\":\"too many subscribers\"}\n"
        );
        drop(readers);
        for task in tasks {
            task.abort();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_reader_is_disconnected_without_blocking_other_clients() {
        let Sources {
            watchers,
            snapshots,
            shortcuts: _shortcuts,
            levels: _levels,
            spectra: _spectra,
        } = sources();
        snapshots.send_modify(|state| {
            state.history = (0..50)
                .map(|id| HistoryEntry {
                    id,
                    take: 1,
                    at_ms: id,
                    original: "x".repeat(FIELD_CAP),
                    text: None,
                    outcome: HistoryOutcome::Committed,
                    truncated: false,
                })
                .collect();
        });
        let (commands, mut received) = mpsc::channel(8);
        tokio::spawn(async move {
            while let Some(command) = received.recv().await {
                if let Command::Toggle(reply) = command {
                    let _ = reply.send("recording".to_string());
                }
            }
        });
        let (mut slow, server) = UnixStream::pair().unwrap();
        let task = tokio::spawn(handle_conn(server, commands.clone(), watchers.clone()));
        slow.write_all(b"{\"v\":1,\"type\":\"subscribe\"}\n")
            .await
            .unwrap();
        let (mut toggle, server) = UnixStream::pair().unwrap();
        tokio::spawn(handle_conn(server, commands, watchers));
        toggle.write_all(b"toggle\n").await.unwrap();
        let mut reply = String::new();
        BufReader::new(toggle).read_line(&mut reply).await.unwrap();
        assert_eq!(reply, "recording\n");

        tokio::time::advance(std::time::Duration::from_secs(3)).await;
        tokio::time::timeout(std::time::Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn closing_the_client_ends_the_subscription() {
        let Sources {
            watchers,
            snapshots: _snapshots,
            shortcuts: _shortcuts,
            levels: _levels,
            spectra: _spectra,
        } = sources();
        let (commands, _commands) = mpsc::channel(1);
        let (client, server) = UnixStream::pair().unwrap();
        let task = tokio::spawn(handle_conn(server, commands, watchers));
        drop(client);
        tokio::time::timeout(std::time::Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
    }
}
