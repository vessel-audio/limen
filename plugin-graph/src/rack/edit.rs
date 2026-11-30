//! Rearranging a rack: steps moved into series or parallel, and the rack
//! tidied afterwards, so a branch emptied by a move goes away and a group
//! left with one branch turns back into series.

use super::{Branch, ChainRef, Location, Rack, Step, StepId};

/// Where a step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In series in `chain`, before the step now at `index`; the series'
    /// length means at its end.
    Series { chain: ChainRef, index: usize },
    /// In parallel with the step `with`.
    ParallelWith(StepId),
    /// As a new branch at the end of the group.
    NewBranch(StepId),
}

/// Why an edit was not made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("there is no step {0}")]
    NoStep(StepId),
    #[error("that place is not in the rack")]
    NoPlace,
    #[error("a group cannot go inside itself")]
    IntoItself,
}

/// The step `id` among `steps`, at any depth.
fn find_mut(steps: &mut [Step], id: StepId) -> Option<&mut Step> {
    steps.iter_mut().find_map(|step| match step.id() == id {
        true => Some(step),
        false => match step {
            Step::Parallel { branches, .. } => branches
                .iter_mut()
                .find_map(|branch| find_mut(&mut branch.steps, id)),
            Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => None,
        },
    })
}

/// The largest id in `step`.
fn max_in(step: &Step) -> StepId {
    let mut found = Vec::new();
    super::walk(std::slice::from_ref(step), &mut found);
    found.iter().map(|step| step.id()).max().unwrap_or_default()
}

/// Replace every group of fewer than two branches with the steps of the
/// branch it has left, innermost first.
fn dissolve(steps: &mut Vec<Step>) {
    let mut index = 0;
    while index < steps.len() {
        let lone = match &mut steps[index] {
            Step::Parallel { branches, .. } => {
                branches
                    .iter_mut()
                    .for_each(|branch| dissolve(&mut branch.steps));
                match branches.len() < 2 {
                    true => Some(
                        branches
                            .pop()
                            .map(|branch| branch.steps)
                            .unwrap_or_default(),
                    ),
                    false => None,
                }
            }
            Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => None,
        };
        match lone {
            Some(inner) => {
                let count = inner.len();
                steps.splice(index..=index, inner);
                index += count;
            }
            None => index += 1,
        }
    }
}

impl Rack {
    /// The step with this id, to change in place.
    pub fn step_mut(&mut self, id: StepId) -> Option<&mut Step> {
        find_mut(&mut self.steps, id)
    }

    fn series_mut(&mut self, chain: ChainRef) -> Option<&mut Vec<Step>> {
        match chain {
            ChainRef::Main => Some(&mut self.steps),
            ChainRef::Branch { group, branch } => match self.step_mut(group)? {
                Step::Parallel { branches, .. } => {
                    branches.get_mut(branch).map(|branch| &mut branch.steps)
                }
                Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => None,
            },
        }
    }

    fn branches_mut(&mut self, group: StepId) -> Result<&mut Vec<Branch>, EditError> {
        match self.step_mut(group) {
            Some(Step::Parallel { branches, .. }) => Ok(branches),
            Some(Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. }) | None => {
                Err(EditError::NoStep(group))
            }
        }
    }

    /// Take the step out, tidying nothing yet.
    fn take(&mut self, id: StepId) -> Result<(Step, Location), EditError> {
        let location = self.locate(id).ok_or(EditError::NoStep(id))?;
        let series = self
            .series_mut(location.chain)
            .ok_or(EditError::NoStep(id))?;
        Ok((series.remove(location.index), location))
    }

    /// Put `step` at `place`, tidying nothing yet. `fresh` names a group
    /// made for it. Says where a branch was added, which moves the branches
    /// after it along.
    fn put(
        &mut self,
        step: Step,
        place: Place,
        fresh: StepId,
    ) -> Result<Option<(StepId, usize)>, EditError> {
        match place {
            Place::Series { chain, index } => {
                let series = self.series_mut(chain).ok_or(EditError::NoPlace)?;
                if index > series.len() {
                    return Err(EditError::NoPlace);
                }
                series.insert(index, step);
                Ok(None)
            }
            Place::ParallelWith(with) => {
                let location = self.locate(with).ok_or(EditError::NoStep(with))?;
                let alone = self
                    .chain(location.chain)
                    .is_some_and(|series| series.len() == 1);
                match (location.chain, alone) {
                    // Alone in a branch already: a branch beside it is enough.
                    (ChainRef::Branch { group, branch }, true) => {
                        self.branches_mut(group)?
                            .insert(branch + 1, Branch::of(vec![step]));
                        Ok(Some((group, branch + 1)))
                    }
                    (ChainRef::Branch { .. } | ChainRef::Main, _) => {
                        let series = self
                            .series_mut(location.chain)
                            .ok_or(EditError::NoStep(with))?;
                        let target = series.remove(location.index);
                        series.insert(
                            location.index,
                            Step::Parallel {
                                id: fresh,
                                branches: vec![Branch::of(vec![target]), Branch::of(vec![step])],
                            },
                        );
                        Ok(None)
                    }
                }
            }
            Place::NewBranch(group) => {
                self.branches_mut(group)?.push(Branch::of(vec![step]));
                Ok(None)
            }
        }
    }

    /// Drop the branch a step was taken out of when that left it empty,
    /// then turn every group of one branch back into series.
    fn tidy(&mut self, emptied: ChainRef) {
        if let ChainRef::Branch { group, branch } = emptied
            && let Ok(branches) = self.branches_mut(group)
            && branches
                .get(branch)
                .is_some_and(|branch| branch.steps.is_empty())
        {
            branches.remove(branch);
        }
        dissolve(&mut self.steps);
    }

    /// Add a new step at `place`.
    pub fn insert(&mut self, step: Step, place: Place) -> Result<(), EditError> {
        let fresh = self.max_id().max(max_in(&step)) + 1;
        self.put(step, place, fresh)?;
        dissolve(&mut self.steps);
        Ok(())
    }

    /// Take a step out, with everything in it.
    pub fn remove(&mut self, id: StepId) -> Result<Step, EditError> {
        let (step, location) = self.take(id)?;
        self.tidy(location.chain);
        Ok(step)
    }

    /// Move a step, with everything in it, to `place`.
    pub fn move_step(&mut self, id: StepId, place: Place) -> Result<(), EditError> {
        let moving = self.step(id).ok_or(EditError::NoStep(id))?;
        let inside = match place {
            Place::Series {
                chain: ChainRef::Branch { group, .. },
                ..
            }
            | Place::NewBranch(group) => moving.contains(group),
            Place::ParallelWith(with) => with != id && moving.contains(with),
            Place::Series {
                chain: ChainRef::Main,
                ..
            } => false,
        };
        if inside {
            return Err(EditError::IntoItself);
        }
        let fresh = self.max_id() + 1;
        let from = self.locate(id).ok_or(EditError::NoStep(id))?;
        let place = match place {
            // Beside itself already.
            Place::ParallelWith(with) if with == id => return Ok(()),
            Place::Series { chain, index }
                if chain == from.chain && (index == from.index || index == from.index + 1) =>
            {
                return Ok(());
            }
            // Later in its own series: the step's own place closes up first.
            Place::Series { chain, index } if chain == from.chain && index > from.index => {
                Place::Series {
                    chain,
                    index: index - 1,
                }
            }
            Place::Series { .. } | Place::ParallelWith(_) | Place::NewBranch(_) => place,
        };
        let (step, _) = self.take(id)?;
        let added = self.put(step, place, fresh)?;
        let emptied = match (from.chain, added) {
            (ChainRef::Branch { group, branch }, Some((into, at)))
                if group == into && at <= branch =>
            {
                ChainRef::Branch {
                    group,
                    branch: branch + 1,
                }
            }
            (chain, _) => chain,
        };
        self.tidy(emptied);
        Ok(())
    }

    /// Put a step in parallel with a dry branch, which passes the signal on
    /// untouched, so its effect can be blended in.
    pub fn blend_with_dry(&mut self, id: StepId) -> Result<(), EditError> {
        let fresh = self.max_id() + 1;
        let location = self.locate(id).ok_or(EditError::NoStep(id))?;
        let series = self
            .series_mut(location.chain)
            .ok_or(EditError::NoStep(id))?;
        let target = series.remove(location.index);
        series.insert(
            location.index,
            Step::Parallel {
                id: fresh,
                branches: vec![Branch::of(vec![target]), Branch::of(Vec::new())],
            },
        );
        Ok(())
    }

    /// Take a branch out of a group, with its steps.
    pub fn remove_branch(&mut self, group: StepId, branch: usize) -> Result<(), EditError> {
        let branches = self.branches_mut(group)?;
        if branch >= branches.len() {
            return Err(EditError::NoPlace);
        }
        branches.remove(branch);
        dissolve(&mut self.steps);
        Ok(())
    }

    /// Set a branch's level in its group's mix.
    pub fn set_volume(&mut self, group: StepId, branch: usize, db: f32) -> Result<(), EditError> {
        self.branches_mut(group)?
            .get_mut(branch)
            .map(|branch| branch.volume_db = db)
            .ok_or(EditError::NoPlace)
    }

    /// Where moving a step one place earlier takes it: before the step in
    /// front of it, or out in front of its group when it leads a branch.
    pub fn earlier(&self, id: StepId) -> Option<Place> {
        let location = self.locate(id)?;
        match (location.index, location.chain) {
            (0, ChainRef::Main) => None,
            (0, ChainRef::Branch { group, .. }) => {
                let group = self.locate(group)?;
                Some(Place::Series {
                    chain: group.chain,
                    index: group.index,
                })
            }
            (index, chain) => Some(Place::Series {
                chain,
                index: index - 1,
            }),
        }
    }

    /// Where moving a step one place later takes it: after the step behind
    /// it, or out after its group when it ends a branch.
    pub fn later(&self, id: StepId) -> Option<Place> {
        let location = self.locate(id)?;
        let last = self.chain(location.chain)?.len() - 1;
        match (location.index == last, location.chain) {
            (true, ChainRef::Main) => None,
            (true, ChainRef::Branch { group, .. }) => {
                let group = self.locate(group)?;
                Some(Place::Series {
                    chain: group.chain,
                    index: group.index + 1,
                })
            }
            (false, chain) => Some(Place::Series {
                chain,
                index: location.index + 2,
            }),
        }
    }

    /// Where a step goes to run in parallel with the step before it: a new
    /// branch of that step when it is a group, a group of the two otherwise.
    pub fn parallel_with_previous(&self, id: StepId) -> Option<Place> {
        let location = self.locate(id)?;
        let previous = self
            .chain(location.chain)?
            .get(location.index.checked_sub(1)?)?;
        Some(match previous {
            Step::Parallel { id, .. } => Place::NewBranch(*id),
            Step::Plugin { .. } | Step::Gain { .. } | Step::Eq { .. } => {
                Place::ParallelWith(previous.id())
            }
        })
    }

    /// Where a step in a branch goes to run in series again: just after its
    /// group.
    pub fn out_of_group(&self, id: StepId) -> Option<Place> {
        match self.locate(id)?.chain {
            ChainRef::Main => None,
            ChainRef::Branch { group, .. } => {
                let group = self.locate(group)?;
                Some(Place::Series {
                    chain: group.chain,
                    index: group.index + 1,
                })
            }
        }
    }
}
