//! How loud the voice is in a few bands, for the brand mark's bars to follow
//! while a take is recorded. Each chunk's last [`WINDOW`] samples are
//! transformed; each band's power, in decibels, is placed between a floor and
//! full scale; and a rise above the band's last few values is pushed up, the
//! more after a quiet stretch, so that each syllable shows. That last stage
//! follows apple-like-waves' capsule spectrum
//! (<https://github.com/kmgcc/apple-like-waves>, MIT, see `LICENSE` here).

mod fft;

use fft::Fft;

use super::{Level, SAMPLE_RATE};

/// How many bands the voice is measured in.
pub const BANDS: usize = 5;
/// How loud each band is, from 0 to 1, lowest first.
pub type Bands = [f32; BANDS];

/// Samples transformed at a time: 128 ms, more than a chunk.
const WINDOW: usize = 2048;
/// The bands' edges, in hertz, each about 2.5 times the last: from the
/// lowest voices to the hiss of an s, below the 8 kHz the recognizer hears.
const EDGES: [f32; BANDS + 1] = [80., 200., 500., 1250., 3100., 7600.];
/// How quiet each band is, in decibels against a full-scale sine, to show
/// nothing: lower at the ends, where a voice has less, so that speech near
/// −25 dBFS reaches about four fifths of the way at its loudest syllables.
const FLOORS: Bands = [-69., -60., -57.5, -62.5, -67.5];
/// And how much louder than its floor a band shows in full.
const SPAN: f32 = 48.;
/// The weights of a band's last three values a rise is measured from,
/// newest first.
const KERNEL: [f32; 3] = [0.5, 0.3, 0.2];
/// A rise is added on multiplied by this,
const BOOST: f32 = 1.05;
/// and by up to this much more after a quiet stretch.
const QUIET_BOOST: f32 = 2.;
/// A band's slow average follows it with this time constant, in seconds,
const SLOW: f32 = 0.8;
/// and the band is no longer quiet once that average reaches this.
const QUIET: f32 = 0.35;
/// Rises below the first are left out, so that noise does not twitch, and
/// rises above the second counted in full.
const COUNTED: (f32, f32) = (0.01, 0.06);

/// Measures captured chunks one after another: their loudness, and the
/// voice's bands.
pub(crate) struct Meter {
    /// The last [`WINDOW`] samples, oldest first.
    recent: Vec<f32>,
    fft: Fft,
    /// The bands' last three values before their rise, newest first.
    history: [Bands; 3],
    /// The bands' slow averages.
    slow: Bands,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            recent: vec![0.; WINDOW],
            fft: Fft::new(WINDOW),
            history: [[0.; BANDS]; 3],
            slow: [0.; BANDS],
        }
    }
}

impl Meter {
    /// Measure the next chunk of 16 kHz signed 16-bit PCM.
    pub(crate) fn measure(&mut self, pcm: &[i16]) -> Level {
        let fresh = &pcm[pcm.len().saturating_sub(WINDOW)..];
        self.recent.rotate_left(fresh.len());
        self.recent[WINDOW - fresh.len()..]
            .iter_mut()
            .zip(fresh)
            .for_each(|(kept, sample)| *kept = f32::from(*sample) / 32768.);
        let powers = self.fft.powers(&self.recent);
        let hertz = SAMPLE_RATE as f32 / WINDOW as f32;
        let value: Bands = std::array::from_fn(|band| {
            let power = powers
                .iter()
                .enumerate()
                .filter(|(bin, _)| (EDGES[band]..EDGES[band + 1]).contains(&(*bin as f32 * hertz)))
                .map(|(_, power)| power)
                .sum::<f32>();
            ((10. * power.max(f32::MIN_POSITIVE).log10() - FLOORS[band]) / SPAN).clamp(0., 1.)
        });
        let seconds = pcm.len() as f32 / SAMPLE_RATE as f32;
        let follow = 1. - (-seconds.clamp(0.001, 0.2) / SLOW).exp();
        self.slow =
            std::array::from_fn(|band| self.slow[band] + (value[band] - self.slow[band]) * follow);
        let bands = std::array::from_fn(|band| {
            let reference = KERNEL
                .iter()
                .zip(&self.history)
                .map(|(weight, past)| weight * past[band])
                .sum::<f32>();
            let rise = (value[band] - reference).max(0.);
            let counted = ((rise - COUNTED.0) / (COUNTED.1 - COUNTED.0)).clamp(0., 1.);
            let quiet = (1. - self.slow[band] / QUIET).clamp(0., 1.);
            (value[band] + (QUIET_BOOST * quiet + BOOST) * rise * counted).clamp(0., 1.)
        });
        self.history = [value, self.history[0], self.history[1]];
        Level {
            bands,
            ..Level::from_s16(pcm)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BANDS, Bands, EDGES, Meter};
    use crate::audio::SAMPLE_RATE;

    /// A chunk's worth, 100 ms, of a sine at `hertz` and `amplitude`,
    /// continuing from `start` samples in.
    fn tone(hertz: f32, amplitude: f32, start: usize) -> Vec<i16> {
        (start..start + SAMPLE_RATE as usize / 10)
            .map(|index| {
                let angle = std::f32::consts::TAU * hertz * index as f32 / SAMPLE_RATE as f32;
                (angle.sin() * amplitude * 32767.) as i16
            })
            .collect()
    }

    /// The bands after `chunks` of `hertz` at `amplitude`.
    fn after(chunks: usize, hertz: f32, amplitude: f32) -> Bands {
        let mut meter = Meter::default();
        (0..chunks)
            .map(|chunk| meter.measure(&tone(hertz, amplitude, chunk * 1600)).bands)
            .last()
            .unwrap_or([0.; BANDS])
    }

    #[test]
    fn a_tone_shows_most_in_its_own_band() {
        let loudest = std::array::from_fn::<_, BANDS, _>(|band| {
            let centre = (EDGES[band] * EDGES[band + 1]).sqrt();
            let bands = after(10, centre, 0.05);
            (0..BANDS).max_by(|a, b| bands[*a].total_cmp(&bands[*b]))
        });
        assert_eq!(loudest, [0, 1, 2, 3, 4].map(Some));
    }

    #[test]
    fn silence_shows_nothing_and_a_voice_shows_more_as_it_starts_than_once_it_holds() {
        let silent = after(5, 300., 0.);
        let starting = after(1, 300., 0.03)[1];
        let holding = after(30, 300., 0.03)[1];
        assert_eq!(
            (silent, starting > holding, holding > 0.),
            ([0.; BANDS], true, true)
        );
    }
}
