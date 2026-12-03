//! A test recording: the microphone for a few seconds, kept before and after
//! the routing graph so the user can hear what the plugins do to their
//! voice. The graph runs as the microphone is read, as it does in a take, so
//! an equalizer's editor shows and follows the voice while the test records.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use anyhow::{Context, Result, bail};

use super::FloatCapture;
use super::chain::{GRAPH_RATE, to_speech};
use super::plugins::PluginChains;
use crate::ipc::audio::TestFiles;

/// The longest test, in seconds.
pub(crate) const MAX_TEST_SECONDS: u32 = 30;

/// Why a test stops when a dictation starts.
const CANCELLED: &str = "the test was cancelled because a dictation started";

impl PluginChains {
    fn test_dir(&self) -> PathBuf {
        self.paths.cache_dir.join("audio-test")
    }

    /// Stop the test recording in progress, if there is one; a take that is
    /// starting needs the microphone.
    pub(crate) fn cancel_test(&self) {
        let running = self.test.lock().ok().and_then(|slot| slot.clone());
        if let Some(cancel) = running {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Claim the microphone for a test of `seconds`: from now until the test
    /// is over, a dictation that starts cancels it through the flag this
    /// returns. Fails when the length is out of range or a test is already
    /// under way. The claim is made before the test's task is spawned, so a
    /// take cannot start in between and find nothing to cancel.
    pub(crate) fn begin_test(&self, seconds: u32) -> Result<Arc<AtomicBool>, String> {
        if !(1..=MAX_TEST_SECONDS).contains(&seconds) {
            return Err(format!("a test lasts 1 to {MAX_TEST_SECONDS} seconds"));
        }
        let mut slot = self
            .test
            .lock()
            .map_err(|_| "test state poisoned".to_string())?;
        if slot.is_some() {
            return Err("a test is already recording".to_string());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(cancel.clone());
        Ok(cancel)
    }

    /// Record `seconds` of the microphone, and process it through the saved
    /// graph on a thread of its own as it is recorded. Both come out as
    /// 16 kHz mono WAV files. The claim made by [`Self::begin_test`] is kept
    /// until both are done.
    pub(crate) async fn record_test(
        self: &Arc<Self>,
        cancel: Arc<AtomicBool>,
        seconds: u32,
        device: Option<String>,
    ) -> Result<TestFiles> {
        let result = async {
            // Unbounded: at most a chunk every 100 ms for 30 s, and the
            // graph is not to hold the microphone up while plugins load.
            let (feed, work) = mpsc::channel();
            let wet = tokio::task::spawn_blocking({
                let (chains, cancel) = (self.clone(), cancel.clone());
                move || chains.run_test(&work, &cancel)
            });
            let recorded = self.record(seconds, device, &cancel, feed).await;
            let wet = wet.await.context("the test processing stopped")?;
            let (samples, wet) = (recorded?, wet?);
            let chains = self.clone();
            tokio::task::spawn_blocking(move || chains.save_test(&samples, wet))
                .await
                .context("the test processing stopped")?
        }
        .await;
        if let Ok(mut slot) = self.test.lock() {
            *slot = None;
        }
        result
    }

    /// Record `seconds` of the microphone, handing each chunk to `feed` as
    /// it comes; closing it, by returning, tells the graph the test is over.
    async fn record(
        &self,
        seconds: u32,
        device: Option<String>,
        cancel: &AtomicBool,
        feed: mpsc::Sender<Vec<f32>>,
    ) -> Result<Vec<f32>> {
        let wanted = (GRAPH_RATE * seconds) as usize;
        let mut capture = FloatCapture::start(device.as_deref())?;
        let mut samples = Vec::with_capacity(wanted);
        while samples.len() < wanted {
            if cancel.load(Ordering::Relaxed) {
                bail!(CANCELLED);
            }
            match capture.read_chunk(GRAPH_RATE as usize / 10).await? {
                Some(chunk) => {
                    // A rack with nothing in it has no graph to hear it.
                    let _ = feed.send(chunk.clone());
                    samples.extend(chunk);
                }
                None => bail!("microphone capture ended"),
            }
        }
        Ok(samples)
    }

    /// Run what `work` delivers through the saved graph until it is closed:
    /// the test as the recognizer would hear it, or `None` when the rack is
    /// empty and there is no graph. Slow while plugins load: call it off the
    /// async runtime.
    fn run_test(
        &self,
        work: &mpsc::Receiver<Vec<f32>>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<i16>>> {
        let Some(mut chain) = self.build() else {
            return Ok(None);
        };
        let mut wet = Vec::new();
        for chunk in work.iter() {
            // Let go of the plugins at once if a take wants them.
            if cancel.load(Ordering::Relaxed) {
                bail!(CANCELLED);
            }
            wet.extend(chain.feed(&chunk));
        }
        if cancel.load(Ordering::Relaxed) {
            bail!(CANCELLED);
        }
        wet.extend(chain.finish());
        Ok(Some(wet))
    }

    /// Write the test before the graph, `samples`, and after it, `wet`, or
    /// as it was where there is no graph.
    fn save_test(&self, samples: &[f32], wet: Option<Vec<i16>>) -> Result<TestFiles> {
        let dry = to_speech(samples);
        let wet = wet.unwrap_or_else(|| dry.clone());
        let dir = self.test_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        let write = |name: &str, pcm: &[i16]| -> Result<String> {
            let path = dir.join(name);
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: super::SAMPLE_RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec)
                .with_context(|| format!("failed to write {}", path.display()))?;
            pcm.iter()
                .try_for_each(|sample| writer.write_sample(*sample))?;
            writer.finalize()?;
            Ok(path.display().to_string())
        };
        Ok(TestFiles {
            dry: write("dry.wav", &dry)?,
            wet: write("wet.wav", &wet)?,
        })
    }
}

impl Drop for PluginChains {
    /// The recordings are of the user's voice: they do not outlive the daemon.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.test_dir());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use parametric_eq::starting_bands;
    use plugin_graph::{Rack, Step};

    use super::super::chain::to_speech;
    use super::super::plugins::tests::{registry, scratch};
    use super::CANCELLED;
    use crate::config::save_rack;

    /// A rack of one flat equalizer, 2.
    fn flat() -> Rack {
        Rack {
            steps: vec![Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands: starting_bands(),
            }],
        }
    }

    /// A queue of `samples` in 100 ms chunks, closed, as a finished test
    /// leaves it.
    fn recorded(samples: &[f32]) -> mpsc::Receiver<Vec<f32>> {
        let (feed, work) = mpsc::channel();
        samples
            .chunks(4_800)
            .for_each(|chunk| feed.send(chunk.to_vec()).unwrap());
        work
    }

    #[test]
    fn a_test_runs_through_the_graph_as_it_is_recorded_and_comes_out_as_long_as_it_went_in() {
        let paths = scratch("chains-test-live");
        let chains = registry(paths.clone());
        save_rack(&paths, &flat()).unwrap();
        let samples = (0..48_000 + 1_234)
            .map(|frame| (frame as f32 * 0.05).sin() * 0.3)
            .collect::<Vec<_>>();
        let wet = chains.run_test(&recorded(&samples), &AtomicBool::new(false));
        let cancelled = chains.run_test(&recorded(&samples), &AtomicBool::new(true));
        save_rack(&paths, &Rack::default()).unwrap();
        let empty = chains.run_test(&recorded(&samples), &AtomicBool::new(false));
        // A flat equalizer changes nothing: what comes out is the recording
        // as the recognizer hears it without a graph.
        assert_eq!(
            (
                wet.unwrap(),
                cancelled.map_err(|error| error.to_string()),
                empty.unwrap()
            ),
            (Some(to_speech(&samples)), Err(CANCELLED.to_string()), None)
        );
    }

    #[tokio::test]
    async fn a_running_test_shows_what_its_equalizer_hears_and_lets_go_once_it_ends_or_is_cancelled()
     {
        let paths = scratch("chains-test-heard");
        let chains = registry(paths.clone());
        save_rack(&paths, &flat()).unwrap();
        let mut heard = chains.spectra();
        let chunk = (0..4_800)
            .map(|frame| (frame as f32 * 0.05).sin() * 0.3)
            .collect::<Vec<_>>();
        // A test the microphone finishes, by closing the queue.
        let (feed, work) = mpsc::channel();
        let running = tokio::task::spawn_blocking({
            let chains = chains.clone();
            move || chains.run_test(&work, &AtomicBool::new(false))
        });
        feed.send(chunk.clone()).unwrap();
        let during = heard
            .wait_for(|eqs| !eqs.is_empty())
            .await
            .unwrap()
            .iter()
            .map(|spectrum| spectrum.node)
            .collect::<Vec<_>>();
        drop(feed);
        let ended = running.await.unwrap().is_ok();
        let after_end = heard.borrow().clone();
        // A test a dictation cancels, with the queue still open: the graph
        // lets go at its next chunk.
        let cancel = Arc::new(AtomicBool::new(false));
        let (feed, work) = mpsc::channel();
        let running = tokio::task::spawn_blocking({
            let (chains, cancel) = (chains.clone(), cancel.clone());
            move || chains.run_test(&work, &cancel)
        });
        feed.send(chunk.clone()).unwrap();
        heard.wait_for(|eqs| !eqs.is_empty()).await.unwrap();
        cancel.store(true, Ordering::Relaxed);
        feed.send(chunk).unwrap();
        let cancelled = running.await.unwrap().map_err(|error| error.to_string());
        let after_cancel = heard.borrow().clone();
        drop(feed);
        assert_eq!(
            (during, ended, after_end, cancelled, after_cancel),
            (vec![2], true, vec![], Err(CANCELLED.to_string()), vec![])
        );
    }
}
