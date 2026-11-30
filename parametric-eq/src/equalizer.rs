//! The bands run in series over a signal, and what they do to each frequency.

use crate::band::Band;
use crate::biquad::{Coefficients, Section};

/// An equalizer built for one sample rate: the filters of the bands that act,
/// one after another. It allocates nothing while processing.
#[derive(Debug, Clone)]
pub struct Equalizer {
    sections: Vec<Section>,
}

impl Equalizer {
    /// The equalizer `bands` make at `sample_rate`. Bands that are off or
    /// flat are left out, so with none left it passes its signal on exactly.
    pub fn new(bands: &[Band], sample_rate: f32) -> Self {
        Self {
            sections: bands
                .iter()
                .filter(|band| band.acts())
                .map(|band| Section::new(Coefficients::of(band, sample_rate)))
                .collect(),
        }
    }

    /// Equalize a mono `input` into `output`, which is as long. What the
    /// filters remember carries on into the next call.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        output.copy_from_slice(input);
        self.sections
            .iter_mut()
            .for_each(|section| section.run(output));
    }
}

/// How much `bands` change `frequency` by at `sample_rate`, in decibels:
/// the curve an editor draws.
pub fn response_db(bands: &[Band], frequency: f32, sample_rate: f32) -> f32 {
    bands
        .iter()
        .filter(|band| band.acts())
        .map(|band| Coefficients::of(band, sample_rate).magnitude_db(frequency, sample_rate))
        .sum()
}
