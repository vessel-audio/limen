//! The bands a running take's equalizers follow. Saving the routing sets
//! them all; an editor sets one equalizer's as a band is dragged, before
//! anything is saved. The chain picks them up between chunks, so an edit is
//! heard in the take that is running rather than only in the next one.

use std::collections::HashMap;

use parametric_eq::Band;
use plugin_graph::{NodeId, Rack, RackError};
use tokio::sync::watch;

use super::PluginChains;

/// The bands each equalizer has now, by node.
pub(crate) type Tuning = HashMap<NodeId, Vec<Band>>;

impl PluginChains {
    /// Retune the equalizer `node` of a running take to `bands`, saving
    /// nothing. Refused when a band cannot make a filter, which would leave
    /// the equalizer passed through for the rest of the take.
    pub(crate) fn tune(&self, node: NodeId, bands: Vec<Band>) -> Result<(), String> {
        match bands.iter().all(Band::is_valid) {
            true => {
                self.live.send_modify(|live| {
                    live.insert(node, bands);
                });
                Ok(())
            }
            false => Err(RackError::InvalidBand(node).to_string()),
        }
    }

    /// Retune every equalizer of a running take to `rack`'s, as it is saved.
    pub(super) fn retune(&self, rack: &Rack) {
        self.live.send_replace(
            rack.equalizers()
                .into_iter()
                .map(|(node, bands)| (node, bands.to_vec()))
                .collect(),
        );
    }

    /// What a take built from `rack` follows: its equalizers' bands, as they
    /// are retuned from now on.
    pub(super) fn tuning(&self, rack: &Rack) -> watch::Receiver<Tuning> {
        self.retune(rack);
        self.live.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use parametric_eq::{Band, Shape};
    use plugin_graph::{Rack, RackError, Step};

    use super::super::plugins::tests::{registry, scratch};
    use crate::config::save_rack;

    fn bell(gain_db: f32) -> Vec<Band> {
        vec![Band {
            shape: Shape::Bell,
            frequency: 1_000.,
            gain_db,
            q: 1.4,
            enabled: true,
        }]
    }

    fn equalized(gain_db: f32) -> Rack {
        Rack {
            steps: vec![Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands: bell(gain_db),
            }],
        }
    }

    #[test]
    fn a_take_follows_its_equalizers_as_they_are_tuned_and_saved() {
        let chains = registry(scratch("chains-tuning"));
        let mut tuning = chains.tuning(&equalized(0.));
        let fresh = tuning.has_changed().unwrap();
        chains.tune(2, bell(6.)).unwrap();
        let tuned = tuning.borrow_and_update().clone();
        chains.set_graph(equalized(3.)).unwrap();
        let saved = tuning.borrow_and_update().clone();
        let refused = chains
            .tune(
                2,
                vec![Band {
                    q: 0.,
                    ..bell(0.)[0]
                }],
            )
            .err();
        assert_eq!(
            (fresh, tuned, saved, refused, tuning.has_changed().unwrap()),
            (
                false,
                HashMap::from([(2, bell(6.))]),
                HashMap::from([(2, bell(3.))]),
                Some(RackError::InvalidBand(2).to_string()),
                false
            )
        );
    }

    #[test]
    fn a_take_built_from_the_saved_rack_is_louder_from_the_chunk_after_its_equalizer_is_tuned() {
        let paths = scratch("chains-tuned-take");
        let chains = registry(paths.clone());
        save_rack(&paths, &equalized(0.)).unwrap();
        let mut take = chains.build().expect("a chain");
        let amplitude = 0.1;
        let tone = (0..48_000)
            .map(|frame| {
                (std::f32::consts::TAU * 1_000. * frame as f32 / 48_000.).sin() * amplitude
            })
            .collect::<Vec<_>>();
        let mut chunks = tone.chunks(4_800);
        // A chunk's level in whole decibels against the tone's, over its
        // second half, past what the resampler still holds of the last one.
        let level = |pcm: Vec<i16>| {
            let heard = &pcm[pcm.len() / 2..];
            let rms = (heard
                .iter()
                .map(|sample| (f32::from(*sample) / 32_767.).powi(2))
                .sum::<f32>()
                / heard.len() as f32)
                .sqrt();
            (20. * (rms / (amplitude / std::f32::consts::SQRT_2)).log10()).round()
        };
        let flat = chunks
            .by_ref()
            .take(5)
            .map(|chunk| take.feed(chunk))
            .last()
            .map(level);
        chains.tune(2, bell(12.)).unwrap();
        let next = chunks.next().map(|chunk| level(take.feed(chunk)));
        assert_eq!((flat, next), (Some(0.), Some(12.)));
    }

    #[test]
    fn a_refused_save_puts_a_running_takes_equalizers_back_as_saved() {
        let paths = scratch("chains-refused-tuning");
        let chains = registry(paths.clone());
        save_rack(&paths, &equalized(3.)).unwrap();
        let mut tuning = chains.tuning(&equalized(3.));
        // A drag retunes it on the way to a rack that is then refused.
        chains.tune(2, bell(9.)).unwrap();
        let mut repeated = equalized(9.);
        repeated.steps.extend(equalized(9.).steps);
        let refused = chains.set_graph(repeated).err();
        assert_eq!(
            (refused, tuning.borrow_and_update().clone()),
            (
                Some(RackError::DuplicateStep(2).to_string()),
                HashMap::from([(2, bell(3.))])
            )
        );
    }
}
