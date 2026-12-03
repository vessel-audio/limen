//! Retuning the equalizer of a running take while one of its bands is
//! dragged. Only the latest bands matter, so they are sent one request at a
//! time, each once the last has been answered and a short while has passed;
//! whatever the drag moved to meanwhile is sent next, and the bands it ends
//! at are sent last.

use std::time::Duration;

use limen_core::{Paths, request, v1};
use parametric_eq::Band;
use plugin_graph::NodeId;
use tokio::sync::watch;

/// The bands an equalizer is dragged to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tune {
    pub(super) node: NodeId,
    pub(super) bands: Vec<Band>,
}

/// How soon after one retune the next is sent: about thirty a second, which
/// the ear takes for a sweep.
const INTERVAL: Duration = Duration::from_millis(30);

/// Send the bands `tunes` holds to the daemon, the latest each time, until
/// its sender is gone. A daemon that refuses them, or is too old to know the
/// request, leaves the take as it was; the save where the drag ends still
/// reaches it.
pub(super) async fn follow(paths: Paths, mut tunes: watch::Receiver<Option<Tune>>) {
    while tunes.changed().await.is_ok() {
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
        tokio::time::sleep(INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, Write};

    use limen_core::{Paths, v1};
    use parametric_eq::{Band, Shape};
    use tokio::sync::watch;

    use super::{Tune, follow};

    fn bell(gain_db: f32) -> Vec<Band> {
        vec![Band {
            shape: Shape::Bell,
            frequency: 1_000.,
            gain_db,
            q: 1.4,
            enabled: true,
        }]
    }

    #[tokio::test]
    async fn retunes_go_one_at_a_time_in_order_and_the_last_bands_are_sent_last() {
        let root = std::env::temp_dir().join(format!("limen-bridge-tune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths {
            config_file: root.join("config.toml"),
            socket: root.join("limen.sock"),
            log_file: root.join("daemon.log"),
            cache_dir: root.join("cache"),
        };
        let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
        // The gains the daemon is asked for, until the last one.
        let server = std::thread::spawn(move || {
            let mut heard = Vec::new();
            while heard.last() != Some(&3.) {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                std::io::BufReader::new(&mut stream)
                    .read_line(&mut line)
                    .unwrap();
                match serde_json::from_str::<v1::Request>(&line).unwrap() {
                    v1::Request::AudioEqTune { node: 2, bands } => heard.push(bands[0].gain_db),
                    other => panic!("expected a retune of equalizer 2, got {other:?}"),
                }
                stream.write_all(b"{\"type\":\"ok\"}\n").unwrap();
            }
            heard
        });
        let (tunes, tuned) = watch::channel(None);
        let following = tokio::spawn(follow(paths, tuned));
        for gain in [1., 2., 3.] {
            tunes.send_replace(Some(Tune {
                node: 2,
                bands: bell(gain),
            }));
            tokio::task::yield_now().await;
        }
        let heard = tokio::task::spawn_blocking(move || server.join().unwrap())
            .await
            .unwrap();
        following.abort();
        std::fs::remove_dir_all(root).unwrap();
        let mut in_order = heard.clone();
        in_order.sort_by(f32::total_cmp);
        in_order.dedup();
        assert_eq!(
            (heard.first(), heard.last(), in_order == heard),
            (Some(&1.), Some(&3.), true)
        );
    }
}
