//! A band as a second-order filter, after Robert Bristow-Johnson's "Audio EQ
//! Cookbook", worked in double precision so that low bands stay accurate.

use std::f64::consts::PI;

use crate::band::{Band, Shape};

/// A filter's coefficients, divided by `a0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Coefficients {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coefficients {
    /// The filter `band` makes at `sample_rate`. A frequency at or past the
    /// Nyquist frequency is kept just below it, where the filter is still
    /// stable.
    pub fn of(band: &Band, sample_rate: f32) -> Self {
        let rate = f64::from(sample_rate);
        let frequency = f64::from(band.frequency).clamp(1., rate * 0.49);
        let w0 = 2. * PI * frequency / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2. * f64::from(band.q));
        // The amplitude: the square root of the gain, for bells and shelves.
        let a = 10f64.powf(f64::from(band.gain_db) / 40.);
        let root = 2. * a.sqrt() * alpha;
        let [b0, b1, b2, a0, a1, a2] = match band.shape {
            Shape::LowCut => [
                (1. + cos) / 2.,
                -(1. + cos),
                (1. + cos) / 2.,
                1. + alpha,
                -2. * cos,
                1. - alpha,
            ],
            Shape::HighCut => [
                (1. - cos) / 2.,
                1. - cos,
                (1. - cos) / 2.,
                1. + alpha,
                -2. * cos,
                1. - alpha,
            ],
            Shape::Bell => [
                1. + alpha * a,
                -2. * cos,
                1. - alpha * a,
                1. + alpha / a,
                -2. * cos,
                1. - alpha / a,
            ],
            Shape::Notch => [1., -2. * cos, 1., 1. + alpha, -2. * cos, 1. - alpha],
            Shape::LowShelf => [
                a * ((a + 1.) - (a - 1.) * cos + root),
                2. * a * ((a - 1.) - (a + 1.) * cos),
                a * ((a + 1.) - (a - 1.) * cos - root),
                (a + 1.) + (a - 1.) * cos + root,
                -2. * ((a - 1.) + (a + 1.) * cos),
                (a + 1.) + (a - 1.) * cos - root,
            ],
            Shape::HighShelf => [
                a * ((a + 1.) + (a - 1.) * cos + root),
                -2. * a * ((a - 1.) + (a + 1.) * cos),
                a * ((a + 1.) + (a - 1.) * cos - root),
                (a + 1.) - (a - 1.) * cos + root,
                2. * ((a - 1.) - (a + 1.) * cos),
                (a + 1.) - (a - 1.) * cos - root,
            ],
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// How much the filter changes `frequency` by, in decibels.
    pub fn magnitude_db(&self, frequency: f32, sample_rate: f32) -> f32 {
        let w = 2. * PI * f64::from(frequency) / f64::from(sample_rate);
        let (sin, cos) = w.sin_cos();
        let (sin2, cos2) = (2. * w).sin_cos();
        // |b0 + b1 z⁻¹ + b2 z⁻²|² over |1 + a1 z⁻¹ + a2 z⁻²|², at z = e^jw.
        let squared = |zero: f64, one: f64, two: f64| {
            (zero + one * cos + two * cos2).powi(2) + (one * sin + two * sin2).powi(2)
        };
        let numerator = squared(self.b0, self.b1, self.b2);
        let denominator = squared(1., self.a1, self.a2);
        // A notch takes its own frequency out entirely, which is shown as a
        // deep dip rather than minus infinity.
        (10. * (numerator.max(1e-12) / denominator).log10()) as f32
    }
}

/// A filter and what it remembers between samples, in the transposed direct
/// form II.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    coefficients: Coefficients,
    s1: f64,
    s2: f64,
}

impl Section {
    pub fn new(coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            s1: 0.,
            s2: 0.,
        }
    }

    /// The same filter state under `coefficients`, so that a band that is
    /// changed goes on from where its signal was.
    pub fn retuned(self, coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            ..self
        }
    }

    /// Filter `samples` where they are.
    pub fn run(&mut self, samples: &mut [f32]) {
        let Coefficients { b0, b1, b2, a1, a2 } = self.coefficients;
        samples.iter_mut().for_each(|sample| {
            let x = f64::from(*sample);
            let y = b0 * x + self.s1;
            self.s1 = b1 * x - a1 * y + self.s2;
            self.s2 = b2 * x - a2 * y;
            *sample = y as f32;
        });
    }
}
