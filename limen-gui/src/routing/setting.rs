//! What the diagram's sliders set: a gain's level, a branch's volume, and an
//! equalizer band's frequency, gain, and Q, each kept in its range and shown
//! in its unit. Nothing here touches the window.

use std::ops::RangeInclusive;

use parametric_eq::{FREQUENCIES, GAINS, QS, starting_bands};
use plugin_graph::{EditError, Rack, Step, StepId};

use super::state::RoutingState;
use crate::bridge::AudioRequest;

/// The range a gain step can be set to, in decibels.
const GAIN_RANGE: RangeInclusive<f32> = -24.0..=24.0;
/// The range a branch's volume can be set to, in decibels.
const VOLUME_RANGE: RangeInclusive<f32> = -48.0..=12.0;

/// One of the settings of an equalizer's band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Param {
    Frequency,
    Gain,
    Q,
}

/// A value set on a slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    /// A gain step's.
    Gain(StepId),
    /// The volume of a group's branch: the group's id, and the branch's
    /// place in it.
    Branch(StepId, usize),
    /// A setting of an equalizer's band: the equalizer's id, and the band's
    /// place in it.
    Band(StepId, usize, Param),
}

/// Decibels as the diagram shows a level. A slider rounding up to zero
/// stops at -0, which is shown as +0.
pub(super) fn decibels(db: f32) -> String {
    format!("{:+.0} dB", db + 0.)
}

impl Level {
    /// What it can be set to.
    pub fn range(self) -> RangeInclusive<f32> {
        match self {
            Level::Gain(_) => GAIN_RANGE,
            Level::Branch(..) => VOLUME_RANGE,
            Level::Band(_, _, Param::Frequency) => FREQUENCIES,
            Level::Band(_, _, Param::Gain) => GAINS,
            Level::Band(_, _, Param::Q) => QS,
        }
    }

    /// What a double click puts it back to: 0 dB, or a band's frequency and
    /// Q as a new equalizer has them.
    pub fn rest(self) -> f32 {
        let start = |band: usize| starting_bands().get(band).copied();
        match self {
            Level::Gain(_) | Level::Branch(..) | Level::Band(_, _, Param::Gain) => 0.,
            Level::Band(_, band, Param::Frequency) => start(band).map_or(1_000., |b| b.frequency),
            Level::Band(_, band, Param::Q) => start(band).map_or(1., |b| b.q),
        }
    }

    /// `value` as it is shown beside its slider.
    pub fn shown(self, value: f32) -> String {
        match self {
            Level::Gain(_) | Level::Branch(..) => decibels(value),
            Level::Band(_, _, Param::Gain) => format!("{:+.1} dB", value + 0.),
            // In kilohertz from 1 kHz, with as many decimals as keep it four
            // figures long.
            Level::Band(_, _, Param::Frequency) => match value {
                low if low < 1_000. => format!("{low:.0} Hz"),
                middle if middle < 10_000. => format!("{:.2} kHz", middle / 1_000.),
                high => format!("{:.1} kHz", high / 1_000.),
            },
            Level::Band(_, _, Param::Q) => format!("{value:.2}"),
        }
    }
}

/// Set `level` in `rack` to `value`.
fn set(rack: &mut Rack, level: Level, value: f32) -> Result<(), EditError> {
    match level {
        Level::Gain(id) => match rack.step_mut(id) {
            Some(Step::Gain { db, .. }) => {
                *db = value;
                Ok(())
            }
            Some(Step::Plugin { .. } | Step::Eq { .. } | Step::Parallel { .. }) | None => {
                Err(EditError::NoStep(id))
            }
        },
        Level::Branch(group, branch) => rack.set_volume(group, branch, value),
        Level::Band(id, index, param) => match rack.step_mut(id) {
            Some(Step::Eq { bands, .. }) => bands
                .get_mut(index)
                .map(|band| match param {
                    Param::Frequency => band.frequency = value,
                    Param::Gain => band.gain_db = value,
                    Param::Q => band.q = value,
                })
                .ok_or(EditError::NoStep(id)),
            Some(Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. }) | None => {
                Err(EditError::NoStep(id))
            }
        },
    }
}

impl RoutingState {
    /// Every level in the rack, each gain's, each branch's, and each band's,
    /// with what it is set to.
    pub fn levels(&self) -> Vec<(Level, f32)> {
        self.rack
            .iter()
            .flat_map(Rack::all_steps)
            .flat_map(|step| match step {
                Step::Gain { id, db, .. } => vec![(Level::Gain(*id), *db)],
                Step::Parallel { id, branches } => branches
                    .iter()
                    .enumerate()
                    .map(|(index, branch)| (Level::Branch(*id, index), branch.volume_db))
                    .collect(),
                Step::Eq { id, bands, .. } => bands
                    .iter()
                    .enumerate()
                    .flat_map(|(index, band)| {
                        [
                            (Level::Band(*id, index, Param::Frequency), band.frequency),
                            (Level::Band(*id, index, Param::Gain), band.gain_db),
                            (Level::Band(*id, index, Param::Q), band.q),
                        ]
                    })
                    .collect(),
                Step::Plugin { .. } => Vec::new(),
            })
            .collect()
    }

    /// Whether `level` runs ahead of the rack: its slider is held, or the
    /// point on an equalizer's curve that sets it is.
    pub fn holds(&self, level: Level) -> bool {
        self.turning == Some(level)
            || match level {
                Level::Band(id, band, Param::Frequency | Param::Gain) => {
                    self.pulling == Some((id, band))
                }
                Level::Band(_, _, Param::Q) | Level::Gain(_) | Level::Branch(..) => false,
            }
    }

    /// Set `level` to `value`, kept in its range; nothing is saved when it
    /// is there already.
    pub fn set_level(&mut self, level: Level, value: f32) -> Option<AudioRequest> {
        self.set_levels(&[(level, value)])
    }

    /// Set each level to its value, kept in its range, in one save; nothing
    /// is saved when they are all there already.
    pub fn set_levels(&mut self, changes: &[(Level, f32)]) -> Option<AudioRequest> {
        let changed = self.changed(changes);
        match changed.is_empty() {
            true => None,
            false => self.edit(|rack| {
                changed
                    .iter()
                    .try_for_each(|(level, value)| set(rack, *level, *value))
            }),
        }
    }

    /// Let go of the point of band `band` of the equalizer `id`, its levels
    /// at `changes`, in one save that also turns the band on: a point moved
    /// is a band wanted. A point that did not move changes nothing.
    pub fn place_point(
        &mut self,
        (id, band): (StepId, usize),
        changes: &[(Level, f32)],
    ) -> Option<AudioRequest> {
        let changed = self.changed(changes);
        match changed.is_empty() {
            true => None,
            false => self.edit(|rack| {
                changed
                    .iter()
                    .try_for_each(|(level, value)| set(rack, *level, *value))?;
                match rack.step_mut(id) {
                    Some(Step::Eq { bands, .. }) => bands
                        .get_mut(band)
                        .map(|band| band.enabled = true)
                        .ok_or(EditError::NoStep(id)),
                    Some(Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. })
                    | None => Err(EditError::NoStep(id)),
                }
            }),
        }
    }

    /// Those of `changes` that change their level, each kept in its range.
    fn changed(&self, changes: &[(Level, f32)]) -> Vec<(Level, f32)> {
        let levels = self.levels();
        changes
            .iter()
            .map(|(level, value)| {
                let range = level.range();
                (*level, value.clamp(*range.start(), *range.end()))
            })
            .filter(|(level, value)| {
                levels
                    .iter()
                    .any(|(found, now)| found == level && now != value)
            })
            .collect()
    }
}
