//! A parametric equalizer: [`Band`]s, each a second-order filter of some
//! [`Shape`] at a frequency, with a gain and a Q, run in series by an
//! [`Equalizer`] over a mono signal; [`response_db`], what they do to each
//! frequency, for drawing the curve they make; and the [`Preset`] they are
//! saved as.
//!
//! The crate depends on no application, audio device, or user interface, so
//! the same equalizer can run inside a routing graph or on its own.

mod band;
mod biquad;
mod equalizer;

#[cfg(test)]
mod tests;

pub use band::{Band, FREQUENCIES, GAINS, Preset, QS, Shape, starting_bands};
pub use equalizer::{Equalizer, response_db};
