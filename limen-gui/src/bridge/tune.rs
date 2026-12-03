//! Retuning the equalizer of a running take while one of its bands is
//! dragged. Only the latest bands matter, so they are sent one request at a
//! time, each once the last has been answered and a short while has passed;
//! whatever the drag moved to meanwhile is sent next, and the bands it ends
//! at are sent last.
//!
//! The window hands the bands over through [`Retunes`], which keeps only the
//! latest, rather than through the bridge's queue of commands: a drag moves
//! many times a second, and would fill that queue while the bridge waits on
//! something slow, until the save where it ends was dropped.
//!
//! A save also sets the take's bands, so a retune from before a save must
//! never reach the daemon after it: that would put back bands the save
//! replaced, or, with the equalizer switched off, filter again what is
//! drawn as passed through. A save drops the retune still waiting, waits
//! for the one being sent to be answered, and holds the rest off until it is
//! answered itself. A save that is refused also drops what was dragged while
//! it was out: the editor drops that edit with the refused one, and the
//! daemon has put the saved bands back.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use limen_core::{Paths, request, v1};
use parametric_eq::Band;
use plugin_graph::NodeId;
use tokio::sync::{Mutex, OwnedMutexGuard, watch};

/// The bands an equalizer is dragged to.
#[derive(Debug, Clone, PartialEq)]
pub struct Tune {
    pub node: NodeId,
    pub bands: Vec<Band>,
}

/// Where the window puts the bands an equalizer is dragged to, for the
/// bridge to send to a running take: only the latest is kept.
#[derive(Clone)]
pub struct Retunes(watch::Sender<Option<Tune>>);

impl Retunes {
    /// Retune the equalizer `node` of a running take to `bands`, in place of
    /// any bands not sent yet.
    pub fn tune(&self, node: NodeId, bands: Vec<Band>) {
        let Retunes(latest) = self;
        latest.send_replace(Some(Tune { node, bands }));
    }
}

#[cfg(test)]
impl Retunes {
    /// Retunes no bridge sends, and what reads the latest of them.
    pub(crate) fn watched() -> (Self, watch::Receiver<Option<Tune>>) {
        let (latest, tunes) = watch::channel(None);
        (Self(latest), tunes)
    }
}

/// How soon after one retune the next is sent: about thirty a second, which
/// the ear takes for a sweep.
const INTERVAL: Duration = Duration::from_millis(30);

/// What a save holds retunes off with.
#[derive(Clone)]
pub(super) struct Tuner {
    /// The bands waiting to be sent, if any.
    latest: watch::Sender<Option<Tune>>,
    /// Held while a retune is sent, and while a save is.
    sending: Arc<Mutex<()>>,
}

impl Tuner {
    /// A tuner for the daemon at `paths`, where the window puts its
    /// retunes, and what sends them, to run until both are gone.
    pub(super) fn new(paths: Paths) -> (Self, Retunes, impl Future<Output = ()>) {
        let (latest, tunes) = watch::channel(None);
        let sending = Arc::new(Mutex::new(()));
        (
            Self {
                latest: latest.clone(),
                sending: sending.clone(),
            },
            Retunes(latest),
            follow(paths, tunes, sending),
        )
    }

    /// Make way for a save: drop the retune waiting, and wait for the one
    /// being sent to be answered. No retune is sent until what this returns
    /// is dropped, once the save is answered.
    pub(super) async fn hush(&self) -> OwnedMutexGuard<()> {
        self.drop_waiting();
        self.sending.clone().lock_owned().await
    }

    /// Drop the retune waiting to be sent, if any.
    pub(super) fn drop_waiting(&self) {
        self.latest.send_replace(None);
    }
}

/// Send the bands `tunes` holds to the daemon, the latest each time, until
/// its sender is gone. A daemon that refuses them, or is too old to know the
/// request, leaves the take as it was; the save where the drag ends still
/// reaches it.
async fn follow(paths: Paths, mut tunes: watch::Receiver<Option<Tune>>, sending: Arc<Mutex<()>>) {
    while tunes.changed().await.is_ok() {
        {
            // Read under the lock, so a save that dropped them meanwhile
            // leaves nothing to send.
            let _sending = sending.lock().await;
            let latest = tunes.borrow_and_update().clone();
            if let Some(Tune { node, bands }) = latest {
                match request(&paths, &v1::Request::AudioEqTune { node, bands }).await {
                    Ok(v1::Reply::Ok) => {}
                    Ok(reply) => tracing::debug!(?reply, "an equalizer was not retuned"),
                    Err(error) => {
                        tracing::debug!(error = %format!("{error:#}"), "an equalizer was not retuned");
                    }
                }
            }
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use limen_core::{Paths, v1};
    use parametric_eq::{Band, Shape};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    use tokio::sync::mpsc;
    use tokio::task::JoinHandle;

    use super::{INTERVAL, Tuner};

    /// One bell at `gain_db`.
    fn bell(gain_db: f32) -> Vec<Band> {
        vec![Band {
            shape: Shape::Bell,
            frequency: 1_000.,
            gain_db,
            q: 1.4,
            enabled: true,
        }]
    }

    /// A daemon at paths of its own, `name`d, that answers each retune of
    /// equalizer 2 `after` it arrives, telling `heard` each gain as it
    /// arrives, and writing in `log` what it heard and what it answered.
    fn daemon(
        name: &str,
        after: Duration,
        log: Arc<Mutex<Vec<String>>>,
    ) -> (Paths, mpsc::UnboundedReceiver<f32>, JoinHandle<()>) {
        let root = std::env::temp_dir().join(format!("limen-bridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths {
            config_file: root.join("config.toml"),
            socket: root.join("limen.sock"),
            log_file: root.join("daemon.log"),
            cache_dir: root.join("cache"),
        };
        let listener = UnixListener::bind(&paths.socket).unwrap();
        let (told, heard) = mpsc::unbounded_channel();
        let serving = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let gain = match serde_json::from_str::<v1::Request>(&line).unwrap() {
                    v1::Request::AudioEqTune { node: 2, bands } => bands[0].gain_db,
                    other => panic!("expected a retune of equalizer 2, got {other:?}"),
                };
                log.lock().unwrap().push(format!("heard {gain}"));
                told.send(gain).unwrap();
                tokio::time::sleep(after).await;
                log.lock().unwrap().push(format!("answered {gain}"));
                stream.write_all(b"{\"type\":\"ok\"}\n").await.unwrap();
            }
        });
        (paths, heard, serving)
    }

    #[tokio::test]
    async fn retunes_go_one_at_a_time_in_order_and_the_last_bands_are_sent_last() {
        let (paths, mut heard, serving) = daemon(
            "tune-order",
            Duration::ZERO,
            Arc::new(Mutex::new(Vec::new())),
        );
        let (_tuner, retunes, following) = Tuner::new(paths.clone());
        let following = tokio::spawn(following);
        for gain in [1., 2., 3.] {
            retunes.tune(2, bell(gain));
            tokio::task::yield_now().await;
        }
        let mut gains = Vec::new();
        while gains.last() != Some(&3.) {
            gains.push(heard.recv().await.unwrap());
        }
        following.abort();
        serving.abort();
        std::fs::remove_dir_all(paths.socket.parent().unwrap()).unwrap();
        let mut in_order = gains.clone();
        in_order.sort_by(f32::total_cmp);
        in_order.dedup();
        assert_eq!((gains.first(), in_order == gains), (Some(&1.), true));
    }

    #[tokio::test]
    async fn a_save_waits_for_the_retune_being_sent_and_no_retune_from_before_it_follows() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let (paths, mut heard, serving) =
            daemon("tune-hush", Duration::from_millis(100), log.clone());
        let (tuner, retunes, following) = Tuner::new(paths.clone());
        let following = tokio::spawn(following);
        retunes.tune(2, bell(1.));
        // The first is being sent, slowly answered, and the second waits.
        heard.recv().await.unwrap();
        retunes.tune(2, bell(2.));
        let hushed = tuner.hush().await;
        log.lock().unwrap().push("saved".to_string());
        drop(hushed);
        // Time enough for a retune that was waiting to go out, if it would.
        tokio::time::sleep(INTERVAL * 4).await;
        following.abort();
        serving.abort();
        std::fs::remove_dir_all(paths.socket.parent().unwrap()).unwrap();
        assert_eq!(
            log.lock().unwrap().clone(),
            ["heard 1", "answered 1", "saved"]
        );
    }
}
