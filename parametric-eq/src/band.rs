//! What a band is set to, as it is saved.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// The frequencies a band is set between, in hertz: what can be heard.
pub const FREQUENCIES: RangeInclusive<f32> = 20.0..=20_000.0;
/// The gains a band is set between, in decibels.
pub const GAINS: RangeInclusive<f32> = -24.0..=24.0;
/// The Qs a band is set between: from a slope across the whole range to a
/// narrow notch.
pub const QS: RangeInclusive<f32> = 0.1..=18.0;

/// What a band's filter does around its frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Takes out what is below, at 12 dB an octave: a high-pass.
    LowCut,
    /// Raises or lowers everything below.
    LowShelf,
    /// Raises or lowers around it, as wide as its Q says.
    Bell,
    /// Takes out a narrow band around it.
    Notch,
    /// Raises or lowers everything above.
    HighShelf,
    /// Takes out what is above, at 12 dB an octave: a low-pass.
    HighCut,
}

impl Shape {
    /// Whether the band's gain means anything to it: a cut or a notch only
    /// takes out, however its gain is set.
    pub fn has_gain(self) -> bool {
        match self {
            Shape::LowShelf | Shape::Bell | Shape::HighShelf => true,
            Shape::LowCut | Shape::Notch | Shape::HighCut => false,
        }
    }
}

/// One band of an equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub shape: Shape,
    /// Where it acts, in hertz.
    pub frequency: f32,
    /// How much it raises (or, negative, lowers), in decibels.
    #[serde(default)]
    pub gain_db: f32,
    /// How narrowly: higher is narrower.
    pub q: f32,
    /// A band that is off does nothing.
    #[serde(default = "on")]
    pub enabled: bool,
}

fn on() -> bool {
    true
}

impl Band {
    /// Whether a filter can be built from it: a frequency and a Q above
    /// zero, and a gain that is a number.
    pub fn is_valid(&self) -> bool {
        self.frequency.is_finite()
            && self.frequency > 0.
            && self.q.is_finite()
            && self.q > 0.
            && self.gain_db.is_finite()
    }

    /// Whether it changes the signal at all: on, and either a cut or a notch,
    /// or raising or lowering something. A flat band is left out, so a flat
    /// equalizer passes its signal on exactly.
    pub(crate) fn acts(&self) -> bool {
        self.enabled && (!self.shape.has_gain() || self.gain_db != 0.)
    }
}

/// The bands a new equalizer starts with, all flat. The first four are on: a
/// shelf at each end and two bells between, at the lows, the body, the
/// presence, and the air of a voice. Four more are off until they are wanted,
/// each at a frequency of its own: a cut at each end and two bells between
/// the first four's.
pub fn starting_bands() -> Vec<Band> {
    let band = |shape, frequency, q, enabled| Band {
        shape,
        frequency,
        gain_db: 0.,
        q,
        enabled,
    };
    vec![
        band(Shape::LowShelf, 100., 0.71, true),
        band(Shape::Bell, 400., 1., true),
        band(Shape::Bell, 2_500., 1., true),
        band(Shape::HighShelf, 8_000., 0.71, true),
        band(Shape::LowCut, 60., 0.71, false),
        band(Shape::Bell, 1_000., 1., false),
        band(Shape::Bell, 5_000., 1., false),
        band(Shape::HighCut, 16_000., 0.71, false),
    ]
}

/// Bands saved under a name, to be put on any equalizer again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub bands: Vec<Band>,
}
