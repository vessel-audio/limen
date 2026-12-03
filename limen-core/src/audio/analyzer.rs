//! What each equalizer of a running take hears: its input, the sum of what
//! reaches it, measured after each chunk in a few bands spaced by ratio from
//! 20 Hz to 20 kHz, as its editor's curve is. The editor draws it behind the
//! curve, and adds the curve to it to show what the equalizer makes of it,
//! so the drawing follows a band that is dragged before the take has caught
//! up. When the take ends what was heard is cleared, so no editor shows a
//! voice that is gone.

use parametric_eq::FREQUENCIES;
use plugin_graph::{CompiledGraph, NodeId, Rack};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::PluginChains;
use super::chain::GRAPH_RATE;
use super::fft::Fft;

/// Samples transformed at a time: 85 ms at the graph's rate, so that
/// neighbouring transforms' bins are under 12 Hz apart.
const WINDOW: usize = 4096;
/// How many bands an equalizer's input is measured in.
const BINS: usize = 96;
/// The quietest a band reads, in decibels against a full-scale sine.
const FLOOR: i8 = -96;

/// How loud the input of the equalizer `node` is in each band, lowest
/// first, from 20 Hz to 20 kHz by equal ratios, in whole decibels against a
/// full-scale sine, from [`FLOOR`] to 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spectrum {
    pub node: NodeId,
    pub db: Vec<i8>,
}

/// The input of one equalizer: its last [`WINDOW`] samples, oldest first.
struct Tap {
    node: NodeId,
    recent: Vec<f32>,
}

/// Measures what the equalizers of a running take hear, and tells `out`.
pub(crate) struct Analyzer {
    fft: Fft,
    taps: Vec<Tap>,
    out: watch::Sender<Vec<Spectrum>>,
}

impl Analyzer {
    /// Measure the input of each of `nodes`, told to `out`.
    pub(crate) fn new(
        nodes: impl IntoIterator<Item = NodeId>,
        out: watch::Sender<Vec<Spectrum>>,
    ) -> Self {
        Self {
            fft: Fft::new(WINDOW),
            taps: nodes
                .into_iter()
                .map(|node| Tap {
                    node,
                    recent: vec![0.; WINDOW],
                })
                .collect(),
            out,
        }
    }

    /// Keep what each equalizer took in in the block `graph` processed last.
    /// It allocates nothing.
    pub(crate) fn hear(&mut self, graph: &CompiledGraph) {
        self.taps.iter_mut().for_each(|tap| {
            if let Some(block) = graph.input(tap.node) {
                let fresh = &block[block.len().saturating_sub(WINDOW)..];
                tap.recent.rotate_left(fresh.len());
                tap.recent[WINDOW - fresh.len()..].copy_from_slice(fresh);
            }
        });
    }

    /// Tell what each equalizer heard last, when it differs from what was
    /// told before.
    pub(crate) fn publish(&self) {
        let spectra = self
            .taps
            .iter()
            .map(|tap| Spectrum {
                node: tap.node,
                db: bands(&self.fft.powers(&tap.recent)),
            })
            .collect::<Vec<_>>();
        self.out.send_if_modified(|told| match *told == spectra {
            true => false,
            false => {
                *told = spectra;
                true
            }
        });
    }
}

impl Drop for Analyzer {
    /// The take is over: nothing is heard any more.
    fn drop(&mut self) {
        self.out.send_if_modified(|told| match told.is_empty() {
            true => false,
            false => {
                told.clear();
                true
            }
        });
    }
}

/// `powers`, a transform's bins from 0 Hz up, as [`BINS`] bands in whole
/// decibels. A band reads the loudest bin inside it or, where bands are
/// narrower than bins, low down, what lies between the bins either side of
/// its middle.
fn bands(powers: &[f32]) -> Vec<i8> {
    let (low, high) = (*FREQUENCIES.start(), *FREQUENCIES.end());
    let hertz = GRAPH_RATE as f32 / WINDOW as f32;
    // Where `along` of the way from 20 Hz to 20 kHz falls, in bins.
    let bin = |along: f32| low * (high / low).powf(along) / hertz;
    let last = powers.len() - 1;
    (0..BINS)
        .map(|band| {
            let (from, to) = (
                bin(band as f32 / BINS as f32),
                bin((band + 1) as f32 / BINS as f32),
            );
            let middle = bin((band as f32 + 0.5) / BINS as f32).min(last as f32);
            let below = (middle.floor() as usize).min(last - 1);
            let between =
                powers[below] + (powers[below + 1] - powers[below]) * (middle - below as f32);
            let inside = (from.ceil() as usize..=(to.floor() as usize).min(last))
                .map(|bin| powers[bin])
                .fold(0f32, f32::max);
            let db = 10. * between.max(inside).max(1e-12).log10();
            db.round().clamp(f32::from(FLOOR), 0.) as i8
        })
        .collect()
}

impl PluginChains {
    /// What a running take's equalizers hear, as it changes.
    pub(crate) fn spectra(&self) -> watch::Receiver<Vec<Spectrum>> {
        self.spectra.subscribe()
    }

    /// An analyzer of the equalizers of a take built from `rack`.
    pub(super) fn analyzer(&self, rack: &Rack) -> Analyzer {
        Analyzer::new(
            rack.equalizers().into_iter().map(|(node, _)| node),
            self.spectra.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use parametric_eq::starting_bands;
    use plugin_graph::{CompiledGraph, Rack, Step};
    use tokio::sync::watch;

    use super::{Analyzer, BINS, FLOOR, Spectrum};
    use crate::audio::chain::{Chain, GRAPH_BLOCK, GRAPH_CONFIG, GRAPH_RATE};

    /// A graph of one flat equalizer, 2.
    fn equalizer() -> CompiledGraph {
        let rack = Rack {
            steps: vec![Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands: starting_bands(),
            }],
        };
        CompiledGraph::compile(
            &rack.to_graph(&|_| unreachable!()),
            GRAPH_CONFIG,
            HashMap::new(),
        )
        .unwrap()
    }

    /// A second of a sine at `hertz` and `amplitude`.
    fn tone(hertz: f32, amplitude: f32) -> Vec<f32> {
        (0..GRAPH_RATE as usize)
            .map(|frame| {
                (std::f32::consts::TAU * hertz * frame as f32 / GRAPH_RATE as f32).sin() * amplitude
            })
            .collect()
    }

    /// What equalizer 2 hears of `signal`, run through its graph.
    fn heard(signal: &[f32]) -> Vec<i8> {
        let mut graph = equalizer();
        let (out, spectra) = watch::channel(Vec::new());
        let mut analyzer = Analyzer::new([2], out);
        let mut output = vec![0.; GRAPH_BLOCK];
        signal
            .as_chunks::<GRAPH_BLOCK>()
            .0
            .iter()
            .for_each(|block| {
                graph.process(block, &mut output).unwrap();
                analyzer.hear(&graph);
            });
        analyzer.publish();
        let spectrum = spectra.borrow().clone();
        match spectrum.as_slice() {
            [Spectrum { node: 2, db }] => db.clone(),
            other => panic!("expected equalizer 2's spectrum, got {other:?}"),
        }
    }

    /// The loudest band, and how loud.
    fn loudest(db: &[i8]) -> (usize, i8) {
        db.iter()
            .enumerate()
            .max_by_key(|(_, db)| **db)
            .map(|(band, db)| (band, *db))
            .unwrap()
    }

    #[test]
    fn a_tone_reads_its_level_in_its_own_band_and_silence_reads_nothing() {
        let (kilohertz, at) = loudest(&heard(&tone(1_000., 0.5)));
        let (low, _) = loudest(&heard(&tone(40., 0.5)));
        assert_eq!(
            (
                kilohertz,
                (-8..=-5).contains(&at),
                (8..=10).contains(&low),
                heard(&vec![0.; GRAPH_RATE as usize]),
            ),
            (54, true, true, vec![FLOOR; BINS])
        );
    }

    #[test]
    fn a_take_tells_what_its_equalizer_hears_and_clears_it_once_over() {
        let (out, spectra) = watch::channel(Vec::new());
        let mut chain = Chain::new(equalizer()).with_analyzer(Analyzer::new([2], out));
        chain.feed(&tone(1_000., 0.5)[..4_800]);
        let told = spectra
            .borrow()
            .iter()
            .map(|spectrum| (spectrum.node, spectrum.db.len()))
            .collect::<Vec<_>>();
        drop(chain);
        assert_eq!((told, spectra.borrow().clone()), (vec![(2, BINS)], vec![]));
    }
}
