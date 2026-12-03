//! A radix-2 fast Fourier transform of a fixed size, for the
//! [`super::Meter`]'s bands and the equalizers' [`super::Spectrum`].

use std::f32::consts::TAU;

pub(super) struct Fft {
    /// The Hann window, scaled so that a sine's bin reads its amplitude.
    window: Vec<f32>,
    /// `e^(-2πik/N)` for each `k` below half the size, as (re, im).
    twiddles: Vec<(f32, f32)>,
    /// Where each sample goes in bit-reversed order.
    reversed: Vec<usize>,
}

impl Fft {
    /// A transform of `size` samples, a power of two above one.
    pub(super) fn new(size: usize) -> Self {
        let bits = size.trailing_zeros();
        let turn = |index: usize| TAU * index as f32 / size as f32;
        Self {
            window: (0..size)
                .map(|index| (0.5 - 0.5 * turn(index).cos()) * 4. / size as f32)
                .collect(),
            twiddles: (0..size / 2)
                .map(|index| (turn(index).cos(), -turn(index).sin()))
                .collect(),
            reversed: (0..size)
                .map(|index| index.reverse_bits() >> (usize::BITS - bits))
                .collect(),
        }
    }

    /// The squared amplitude of `samples`, windowed, at each frequency from
    /// 0 Hz up to half their rate, in steps of the rate over the size: a sine
    /// of amplitude `a` reads `a²` at its own, and a quarter of that at each
    /// side.
    pub(super) fn powers(&self, samples: &[f32]) -> Vec<f32> {
        let size = self.window.len();
        let mut bins = vec![(0., 0.); size];
        self.reversed
            .iter()
            .zip(samples.iter().zip(&self.window))
            .for_each(|(to, (sample, weight))| bins[*to] = (sample * weight, 0.));
        let spans =
            std::iter::successors(Some(2), |span| Some(span * 2)).take_while(|span| *span <= size);
        for span in spans {
            let half = span / 2;
            let stride = size / span;
            for start in (0..size).step_by(span) {
                for offset in 0..half {
                    let (wr, wi) = self.twiddles[offset * stride];
                    let (ar, ai) = bins[start + offset];
                    let (br, bi) = bins[start + offset + half];
                    let (tr, ti) = (wr * br - wi * bi, wr * bi + wi * br);
                    bins[start + offset] = (ar + tr, ai + ti);
                    bins[start + offset + half] = (ar - tr, ai - ti);
                }
            }
        }
        bins[..size / 2]
            .iter()
            .map(|(re, im)| re * re + im * im)
            .collect()
    }
}
