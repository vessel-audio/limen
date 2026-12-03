//! Retuning the equalizer of a running take while one of its bands is
//! dragged. Only the latest bands matter, so they are sent one request at a
//! time, each once the last has been answered and a short while has passed;
//! whatever the drag moved to meanwhile is sent next, and the bands it ends
//! at are sent last.
//!
//! A save also sets the take's bands, so a retune from before a save must
//! never reach the daemon after it: that would put back bands the save
//! replaced, or, with the equalizer switched off, filter again what is
//! drawn as passed through. A save drops the retune still waiting, waits
//! for the one being sent to be answered, and holds the rest off until it is
//! answered itself.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use limen_core::{Paths, request, v1};
use parametric_eq::Band;
use plugin_graph::NodeId;
use tokio::sync::{Mutex, OwnedMutexGuard, watch};

/// The bands an equalizer is dragged to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tune {
    pub(super) node: NodeId,
    pub(super) bands: Vec<Band>,
}

/// How soon after one retune the next is sent: about thirty a second, which
/// the ear takes for a sweep.
const INTERVAL: Duration = Duration::from_millis(30);

/// Where the bridge hands retunes, and what a save holds them off with.
#[derive(Clone)]
pub(super) struct Tuner {
    /// The bands waiting to be sent, if any.
    latest: watch::Sender<Option<Tune>>,
    /// Held while a retune is sent, and while a save is.
    sending: Arc<Mutex<()>>,
}

impl Tuner {
    /// A tuner for the daemon at `paths`, and what sends its retunes, to run
    /// until the tuner is gone.
    pub(super) fn new(paths: Paths) -> (Self, impl Future<Output = ()>) {
        let (latest, tunes) = watch::channel(None);
        let sending = Arc::new(Mutex::new(()));
        (
            Self {
                latest,
                sending: sending.clone(),
            },
            follow(paths, tunes, sending),
        )
    }

    /// Send `tune` once what is being sent is answered, in place of any
    /// waiting.
    pub(super) fn tune(&self, tune: Tune) {
        self.latest.send_replace(Some(tune));
    }

    /// Make way for a save: drop the retune waiting, and wait for the one
    /// being sent to be answered. No retune is sent until what this returns
    /// is dropped, once the save is answered.
    pub(super) async fn hush(&self) -> OwnedMutexGuard<()> {
        self.latest.send_replace(None);
        self.sending.clone().lock_owned().await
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

    use super::{INTERVAL, Tune, Tuner};

    /// Equalizer 2 as one bell at `gain_db`.
    fn tune(gain_db: f32) -> Tune {
        Tune {
            node: 2,
            bands: vec![Band {
                shape: Shape::Bell,
                frequency: 1_000.,
                gain_db,
                q: 1.4,
                enabled: true,
            }],
        }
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
        let (tuner, following) = Tuner::new(paths.clone());
        let following = tokio::spawn(following);
        for gain in [1., 2., 3.] {
            tuner.tune(tune(gain));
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
        let (tuner, following) = Tuner::new(paths.clone());
        let following = tokio::spawn(following);
        tuner.tune(tune(1.));
        // The first is being sent, slowly answered, and the second waits.
        heard.recv().await.unwrap();
        tuner.tune(tune(2.));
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
