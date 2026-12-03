//! Routing as a rack: plugins in series from the input to the output, where
//! any step may instead be a parallel group whose branches are series of
//! their own, to any depth. Unlike a [`GraphSpec`], a rack can only describe
//! what a person arranging effects means, so an editor can show it plainly
//! and move steps between series and parallel; [`Rack::to_graph`] turns it
//! into the graph that runs.

use parametric_eq::Band;
use serde::{Deserialize, Serialize};

use crate::spec::{NodeId, PluginRef};

mod edit;
mod graph;
#[cfg(test)]
mod tests;

pub use edit::{EditError, Place};

/// A step's identity: a device's node id, or a parallel group's. Both come
/// from one counter, so no two steps of a rack share one.
pub type StepId = NodeId;

/// The node ids a compiled rack gives its input and its output, which no
/// step may take.
const RESERVED: [StepId; 2] = [0, 1];

/// The steps between the input and the output, in series.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rack {
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// One step of a series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// A hosted plugin. Its side-chain, when on, is fed by the input.
    Plugin { id: StepId, plugin: PluginRef },
    /// A mono level change, and the name it was given, if any. Switched
    /// off, it passes its signal on at 0 dB, its level kept for when it is
    /// switched on again.
    Gain {
        id: StepId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default = "crate::spec::enabled")]
        enabled: bool,
        db: f32,
    },
    /// A mono equalizer, its bands in series, and the name it was given,
    /// if any. Switched off, it passes its signal on untouched, its bands
    /// kept for when it is switched on again.
    Eq {
        id: StepId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default = "crate::spec::enabled")]
        enabled: bool,
        bands: Vec<Band>,
    },
    /// Branches that each process the signal coming in, averaged back into
    /// one at their end.
    Parallel { id: StepId, branches: Vec<Branch> },
}

/// One branch of a parallel group: a series, which passes the signal on
/// untouched (a dry branch) when it has no steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    /// The branch's level in the mix, on top of the averaging.
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Branch {
    pub fn of(steps: Vec<Step>) -> Self {
        Self {
            volume_db: 0.,
            steps,
        }
    }
}

/// A series within a rack: the rack's own, or a branch of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChainRef {
    Main,
    Branch { group: StepId, branch: usize },
}

/// Where a step sits: in which series, and at which position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub chain: ChainRef,
    pub index: usize,
}

/// Why a rack cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RackError {
    #[error("step {0} appears twice")]
    DuplicateStep(StepId),
    #[error("step id {0} is kept for the input and output")]
    ReservedId(StepId),
    #[error("parallel group {0} has fewer than two branches")]
    LoneBranch(StepId),
    #[error("step {0} has a level that is not a number")]
    NotFinite(StepId),
    #[error("equalizer {0} has a band whose frequency or Q is not a positive number")]
    InvalidBand(StepId),
}

impl Step {
    pub fn id(&self) -> StepId {
        match self {
            Self::Plugin { id, .. }
            | Self::Gain { id, .. }
            | Self::Eq { id, .. }
            | Self::Parallel { id, .. } => *id,
        }
    }

    /// The steps inside it, when it is a group.
    fn branches(&self) -> &[Branch] {
        match self {
            Self::Parallel { branches, .. } => branches,
            Self::Plugin { .. } | Self::Gain { .. } | Self::Eq { .. } => &[],
        }
    }

    /// Whether `id` is this step or one inside it.
    pub fn contains(&self, id: StepId) -> bool {
        self.id() == id
            || self
                .branches()
                .iter()
                .any(|branch| branch.steps.iter().any(|step| step.contains(id)))
    }
}

/// Every step of `steps`, groups before what they hold.
fn walk<'a>(steps: &'a [Step], found: &mut Vec<&'a Step>) {
    for step in steps {
        found.push(step);
        step.branches()
            .iter()
            .for_each(|branch| walk(&branch.steps, found));
    }
}

/// Where `id` is among `steps`, in the series `chain`.
fn locate(steps: &[Step], chain: ChainRef, id: StepId) -> Option<Location> {
    steps
        .iter()
        .enumerate()
        .find_map(|(index, step)| match step.id() == id {
            true => Some(Location { chain, index }),
            false => step
                .branches()
                .iter()
                .enumerate()
                .find_map(|(branch, inner)| {
                    locate(
                        &inner.steps,
                        ChainRef::Branch {
                            group: step.id(),
                            branch,
                        },
                        id,
                    )
                }),
        })
}

impl Rack {
    /// Nothing between the input and the output.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Every step, at any depth, each group before the steps it holds.
    pub fn all_steps(&self) -> Vec<&Step> {
        let mut found = Vec::new();
        walk(&self.steps, &mut found);
        found
    }

    /// The plugins, at any depth, by node id.
    pub fn plugins(&self) -> Vec<(StepId, &PluginRef)> {
        self.all_steps()
            .into_iter()
            .filter_map(|step| match step {
                Step::Plugin { id, plugin } => Some((*id, plugin)),
                Step::Gain { .. } | Step::Eq { .. } | Step::Parallel { .. } => None,
            })
            .collect()
    }

    /// The equalizers, at any depth, by node id, with the bands each applies:
    /// none while it is switched off.
    pub fn equalizers(&self) -> Vec<(StepId, &[Band])> {
        self.all_steps()
            .into_iter()
            .filter_map(|step| match step {
                Step::Eq {
                    id, enabled, bands, ..
                } => Some((
                    *id,
                    match enabled {
                        true => bands.as_slice(),
                        false => &[],
                    },
                )),
                Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. } => None,
            })
            .collect()
    }

    /// The step with this id.
    pub fn step(&self, id: StepId) -> Option<&Step> {
        self.all_steps().into_iter().find(|step| step.id() == id)
    }

    /// The largest id in use, counting the input's and the output's.
    pub fn max_id(&self) -> StepId {
        self.all_steps()
            .iter()
            .map(|step| step.id())
            .chain(RESERVED)
            .max()
            .unwrap_or_default()
    }

    /// Where the step `id` sits.
    pub fn locate(&self, id: StepId) -> Option<Location> {
        locate(&self.steps, ChainRef::Main, id)
    }

    /// The steps of a series.
    pub fn chain(&self, chain: ChainRef) -> Option<&[Step]> {
        match chain {
            ChainRef::Main => Some(&self.steps),
            ChainRef::Branch { group, branch } => self
                .step(group)?
                .branches()
                .get(branch)
                .map(|branch| branch.steps.as_slice()),
        }
    }

    /// Check what a rack must hold to: ids unique and not the input's or the
    /// output's, at least two branches to a group, finite levels, and bands
    /// a filter can be built from.
    pub fn validate(&self) -> Result<(), RackError> {
        let mut seen = std::collections::HashSet::new();
        for step in self.all_steps() {
            let id = step.id();
            if RESERVED.contains(&id) {
                return Err(RackError::ReservedId(id));
            }
            if !seen.insert(id) {
                return Err(RackError::DuplicateStep(id));
            }
            let finite = match step {
                Step::Gain { db, .. } => db.is_finite(),
                Step::Parallel { branches, .. } => {
                    branches.iter().all(|branch| branch.volume_db.is_finite())
                }
                Step::Plugin { .. } | Step::Eq { .. } => true,
            };
            if !finite {
                return Err(RackError::NotFinite(id));
            }
            if let Step::Eq { bands, .. } = step
                && !bands.iter().all(Band::is_valid)
            {
                return Err(RackError::InvalidBand(id));
            }
            if let Step::Parallel { branches, .. } = step
                && branches.len() < 2
            {
                return Err(RackError::LoneBranch(id));
            }
        }
        Ok(())
    }
}
