//! The Audio routing page's state: the rack being edited, and what to ask of
//! the daemon after each edit. Nothing here touches the window, so the rules
//! of arranging steps are tested without one.

use std::ops::RangeInclusive;

use limen_core::{AudioGraphView, NodeStatus, PluginEntry, TestFiles};
use plugin_graph::{Place, PluginRef, Rack, Sidechain, Step, StepId};

use crate::bridge::AudioRequest;

/// The range a gain step can be set to, in decibels.
const GAIN_RANGE: RangeInclusive<f32> = -24.0..=24.0;
/// The range a branch's volume can be set to, in decibels.
const VOLUME_RANGE: RangeInclusive<f32> = -48.0..=12.0;

/// What the page tells the user about the last thing they did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// The group they moved would have gone inside itself.
    IntoItself,
    /// The daemon refused or failed something.
    Daemon(String),
}

/// The test recording.
#[derive(Debug, Clone, PartialEq)]
pub enum TestState {
    Idle,
    Recording(u64),
    Ready(TestFiles),
}

/// A step of the rack being dragged, with everything in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dragged(pub StepId);

/// A way of moving a step, offered in its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Earlier,
    Later,
    /// In parallel with the step before it.
    ParallelWithPrevious,
    /// Out of its group, in series after it.
    IntoSeries,
    /// In parallel with a dry branch.
    BlendWithDry,
}

/// A level set in decibels on a slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    /// A gain step's.
    Gain(StepId),
    /// The volume of a group's branch: the group's id, and the branch's
    /// place in it.
    Branch(StepId, usize),
}

impl Level {
    /// The decibels it can be set to.
    pub fn range(self) -> RangeInclusive<f32> {
        match self {
            Level::Gain(_) => GAIN_RANGE,
            Level::Branch(..) => VOLUME_RANGE,
        }
    }
}

pub struct RoutingState {
    /// The rack shown and edited, ahead of the daemon's while a save is in
    /// flight.
    pub rack: Option<Rack>,
    saved: Option<AudioGraphView>,
    /// The step last clicked, whose controls stay shown.
    pub selection: Option<StepId>,
    pub notice: Option<Notice>,
    /// The drop target under the pointer while something is dragged.
    pub hovered: Option<Place>,
    /// The "+" whose picker is open, and where it would put what is picked.
    /// Two "+" can name the same place, so the menu belongs to the button.
    pub adding: Option<(String, Place)>,
    /// The step whose menu is open.
    pub menu: Option<StepId>,
    /// The level whose slider is held: it runs ahead of the rack until let
    /// go, and holding it drags no step.
    pub turning: Option<Level>,
    /// The group whose header is under the pointer, which lifts its box.
    pub lifted: Option<StepId>,
    pub test: TestState,
    next_request: u64,
    /// The request about the rack that the daemon has not answered. Only one
    /// goes out at a time, so that saves reach the daemon in the order they
    /// were made.
    in_flight: Option<u64>,
    /// Whether the rack was edited since the request in flight was made.
    dirty: bool,
    /// Whether the rack was asked for since the page was last shown.
    asked: bool,
    /// The take, and whether dictation was idle, when the page last asked: a
    /// plugin may have failed in a take that has ended since.
    seen: Option<(u64, bool)>,
    /// The next step id, which never goes back to one used before.
    next_step: StepId,
}

impl Default for RoutingState {
    fn default() -> Self {
        Self {
            rack: None,
            saved: None,
            selection: None,
            notice: None,
            hovered: None,
            adding: None,
            menu: None,
            turning: None,
            lifted: None,
            test: TestState::Idle,
            next_request: 0,
            in_flight: None,
            dirty: false,
            asked: false,
            seen: None,
            next_step: 0,
        }
    }
}

impl RoutingState {
    fn next_id(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    /// Called as the page is drawn: ask for the rack each time the page is
    /// shown, so what it shows is what the daemon has.
    pub fn follow(
        &mut self,
        visible: bool,
        dictation: Option<(u64, bool)>,
    ) -> Option<AudioRequest> {
        // A take that began or ended may have changed how the plugins are
        // doing, so the page asks again.
        if visible && self.asked && dictation != self.seen {
            self.asked = false;
        }
        if visible && !self.asked {
            self.seen = dictation;
        }
        match (visible, self.asked) {
            // Asked again once the request in flight is answered.
            (true, false) if self.in_flight.is_some() => None,
            (true, false) => {
                self.asked = true;
                let id = self.next_id();
                self.in_flight = Some(id);
                Some(AudioRequest::Get { id })
            }
            (false, true) => {
                self.asked = false;
                self.hovered = None;
                self.adding = None;
                self.menu = None;
                // A slider whose release never came, as off the window.
                self.turning = None;
                self.lifted = None;
                None
            }
            (true, true) | (false, false) => None,
        }
    }

    /// Ask for the rack again after it could not be read.
    pub fn retry(&mut self) {
        self.asked = false;
        self.notice = None;
    }

    /// Start over with an empty rack, as when the saved routing cannot be
    /// read; the daemon keeps the old file beside the new one.
    pub fn reset(&mut self) -> Option<AudioRequest> {
        self.rack = Some(Rack::default());
        self.selection = None;
        self.notice = None;
        self.commit()
    }

    /// What the daemon says of the plugin at `node`.
    pub fn status(&self, node: StepId) -> Option<&NodeStatus> {
        self.saved
            .as_ref()
            .and_then(|view| view.nodes.iter().find(|status| status.node == node))
    }

    /// The daemon's answer to a read or a save of the rack. Returns the save
    /// of what was edited meanwhile, if anything was.
    pub fn graph_reply(
        &mut self,
        id: u64,
        result: Result<AudioGraphView, String>,
    ) -> Option<AudioRequest> {
        if self.in_flight != Some(id) {
            return None;
        }
        self.in_flight = None;
        let edited = std::mem::take(&mut self.dirty);
        match result {
            Ok(view) => {
                // Edits made since go on top of what the daemon has now.
                if !edited {
                    self.rack = Some(view.rack.clone());
                }
                self.saved = Some(view);
                self.notice = None;
                match edited {
                    true => self.commit(),
                    false => None,
                }
            }
            Err(message) => {
                self.notice = Some(Notice::Daemon(message));
                // Show what the daemon has, not the edit it refused, and
                // drop what was piled on top of it.
                if let Some(view) = &self.saved {
                    self.rack = Some(view.rack.clone());
                }
                None
            }
        }
    }

    pub fn tested(&mut self, id: u64, result: Result<TestFiles, String>) {
        if self.test == TestState::Recording(id) {
            self.test = match result {
                Ok(files) => TestState::Ready(files),
                Err(message) => {
                    self.notice = Some(Notice::Daemon(message));
                    TestState::Idle
                }
            };
            // What the daemon says of its plugins may have changed meanwhile.
            self.asked = false;
        }
    }

    pub fn editor_opened(&mut self, result: Result<(), String>) {
        if let Err(message) = result {
            self.notice = Some(Notice::Daemon(message));
        }
        self.asked = false;
    }

    /// Send the edited rack to the daemon, or, while an earlier request is
    /// still out, remember to once it is answered.
    fn commit(&mut self) -> Option<AudioRequest> {
        let rack = self.rack.clone()?;
        if self.in_flight.is_some() {
            self.dirty = true;
            return None;
        }
        let id = self.next_id();
        self.in_flight = Some(id);
        Some(AudioRequest::Set { id, rack })
    }

    /// Change the rack with `edit`, and save it when the edit was made.
    fn edit<T>(
        &mut self,
        edit: impl FnOnce(&mut Rack) -> Result<T, plugin_graph::EditError>,
    ) -> Option<AudioRequest> {
        let rack = self.rack.as_mut()?;
        match edit(rack) {
            Ok(_) => {
                self.notice = None;
                self.commit()
            }
            Err(plugin_graph::EditError::IntoItself) => {
                self.notice = Some(Notice::IntoItself);
                None
            }
            Err(plugin_graph::EditError::NoStep(_) | plugin_graph::EditError::NoPlace) => None,
        }
    }

    /// An id for a new step, never one used before.
    fn fresh_step(&mut self) -> Option<StepId> {
        let id = (self.rack.as_ref()?.max_id() + 1).max(self.next_step);
        self.next_step = id + 1;
        Some(id)
    }

    fn new_plugin(&mut self, entry: &PluginEntry) -> Option<Step> {
        Some(Step::Plugin {
            id: self.fresh_step()?,
            plugin: PluginRef {
                path: entry.path.clone(),
                class_id: entry.class_id.clone(),
                name: entry.name.clone(),
                enabled: true,
                sidechain: Sidechain::Off,
            },
        })
    }

    /// Put a new step at `place`, select it, and close the menu it came from.
    fn put(&mut self, step: Step, place: Place) -> Option<AudioRequest> {
        self.selection = Some(step.id());
        self.adding = None;
        self.edit(|rack| rack.insert(step, place))
    }

    /// Add a plugin from the list at `place`.
    pub fn insert_plugin(&mut self, place: Place, entry: &PluginEntry) -> Option<AudioRequest> {
        let step = self.new_plugin(entry)?;
        self.put(step, place)
    }

    /// Add a gain at `place`.
    pub fn insert_gain(&mut self, place: Place) -> Option<AudioRequest> {
        let step = Step::Gain {
            id: self.fresh_step()?,
            db: 0.,
        };
        self.put(step, place)
    }

    /// Something was let go over the drop target `place`.
    pub fn drop_at(&mut self, dragged: &Dragged, place: Place) -> Option<AudioRequest> {
        let Dragged(id) = *dragged;
        self.hovered = None;
        self.selection = Some(id);
        self.edit(|rack| rack.move_step(id, place))
    }

    /// Where `how` would take the step `id`, if anywhere.
    pub fn place_for(&self, id: StepId, how: Move) -> Option<Place> {
        let rack = self.rack.as_ref()?;
        match how {
            Move::Earlier => rack.earlier(id),
            Move::Later => rack.later(id),
            Move::ParallelWithPrevious => rack.parallel_with_previous(id),
            Move::IntoSeries => rack.out_of_group(id),
            // Any step can be blended; this names the step itself.
            Move::BlendWithDry => rack.step(id).map(|_| Place::ParallelWith(id)),
        }
    }

    /// Move the step `id` as `how` says.
    pub fn move_step(&mut self, id: StepId, how: Move) -> Option<AudioRequest> {
        let place = self.place_for(id, how)?;
        self.selection = Some(id);
        self.menu = None;
        match how {
            Move::BlendWithDry => self.edit(|rack| rack.blend_with_dry(id)),
            Move::Earlier | Move::Later | Move::ParallelWithPrevious | Move::IntoSeries => {
                self.edit(|rack| rack.move_step(id, place))
            }
        }
    }

    /// Take the step `id` out, with everything in it.
    pub fn remove(&mut self, id: StepId) -> Option<AudioRequest> {
        self.selection = self.selection.filter(|selected| *selected != id);
        self.menu = None;
        self.edit(|rack| rack.remove(id))
    }

    fn edit_step(&mut self, id: StepId, edit: impl FnOnce(&mut Step)) -> Option<AudioRequest> {
        self.edit(|rack| {
            rack.step_mut(id)
                .map(edit)
                .ok_or(plugin_graph::EditError::NoStep(id))
        })
    }

    /// Turn a plugin on or off; off passes its signal through.
    pub fn toggle_enabled(&mut self, id: StepId) -> Option<AudioRequest> {
        self.edit_step(id, |step| {
            if let Step::Plugin { plugin, .. } = step {
                plugin.enabled = !plugin.enabled;
            }
        })
    }

    /// Key a plugin's side-chain from the microphone, or stop keying it.
    pub fn toggle_sidechain(&mut self, id: StepId) -> Option<AudioRequest> {
        self.edit_step(id, |step| {
            if let Step::Plugin { plugin, .. } = step {
                plugin.sidechain = match plugin.sidechain {
                    Sidechain::Off => Sidechain::On,
                    Sidechain::On => Sidechain::Off,
                };
            }
        })
    }

    /// Every level in the rack, each gain's and each branch's, with what it
    /// is set to.
    pub fn levels(&self) -> Vec<(Level, f32)> {
        self.rack
            .iter()
            .flat_map(Rack::all_steps)
            .flat_map(|step| match step {
                Step::Gain { id, db } => vec![(Level::Gain(*id), *db)],
                Step::Parallel { id, branches } => branches
                    .iter()
                    .enumerate()
                    .map(|(index, branch)| (Level::Branch(*id, index), branch.volume_db))
                    .collect(),
                Step::Plugin { .. } => Vec::new(),
            })
            .collect()
    }

    /// Set `level` to `decibels`, kept in its range; nothing is saved when
    /// it is there already.
    pub fn set_level(&mut self, level: Level, decibels: f32) -> Option<AudioRequest> {
        let range = level.range();
        let db = decibels.clamp(*range.start(), *range.end());
        let (_, now) = self
            .levels()
            .into_iter()
            .find(|(found, _)| *found == level)?;
        match now == db {
            true => None,
            false => self.edit(|rack| match level {
                Level::Gain(id) => match rack.step_mut(id) {
                    Some(Step::Gain { db: gain, .. }) => {
                        *gain = db;
                        Ok(())
                    }
                    Some(Step::Plugin { .. } | Step::Parallel { .. }) | None => {
                        Err(plugin_graph::EditError::NoStep(id))
                    }
                },
                Level::Branch(group, branch) => rack.set_volume(group, branch, db),
            }),
        }
    }

    /// Take a branch out of its group, with its steps.
    pub fn remove_branch(&mut self, group: StepId, branch: usize) -> Option<AudioRequest> {
        self.selection = None;
        self.edit(|rack| rack.remove_branch(group, branch))
    }

    pub fn record_test(&mut self, seconds: u32) -> Option<AudioRequest> {
        match self.test {
            TestState::Recording(_) => None,
            TestState::Idle | TestState::Ready(_) => {
                let id = self.next_id();
                self.test = TestState::Recording(id);
                self.notice = None;
                Some(AudioRequest::Test { id, seconds })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use limen_core::{AudioGraphView, PluginEntry};
    use plugin_graph::{Branch, ChainRef, Place, PluginRef, Rack, Sidechain, Step};

    use super::{Dragged, Level, Move, Notice, RoutingState};
    use crate::bridge::AudioRequest;

    fn view_of(rack: Rack) -> AudioGraphView {
        AudioGraphView {
            rack,
            nodes: vec![],
        }
    }

    fn entry(name: &str) -> PluginEntry {
        PluginEntry {
            path: format!("/plugins/{name}.vst3"),
            class_id: "00ff".to_string(),
            name: name.to_string(),
            vendor: "Acme".to_string(),
            category: "Fx".to_string(),
            effect: true,
        }
    }

    fn plugin(id: u32, name: &str) -> Step {
        Step::Plugin {
            id,
            plugin: PluginRef {
                path: format!("/plugins/{name}.vst3"),
                class_id: "00ff".to_string(),
                name: name.to_string(),
                enabled: true,
                sidechain: Sidechain::Off,
            },
        }
    }

    /// A state that has read `rack` from the daemon.
    fn loaded(rack: Rack) -> RoutingState {
        let mut state = RoutingState::default();
        let Some(AudioRequest::Get { id }) = state.follow(true, None) else {
            panic!("the page asks for the rack when shown");
        };
        state.graph_reply(id, Ok(view_of(rack)));
        state
    }

    /// In series at the end of the rack.
    fn end(state: &RoutingState) -> Place {
        Place::Series {
            chain: ChainRef::Main,
            index: state.rack.as_ref().map_or(0, |rack| rack.steps.len()),
        }
    }

    /// Let the daemon save what `request` asks, and return the rack.
    fn saved(state: &mut RoutingState, request: Option<AudioRequest>) -> Option<Rack> {
        match request {
            Some(AudioRequest::Set { id, rack }) => {
                state.graph_reply(id, Ok(view_of(rack.clone())));
                Some(rack)
            }
            Some(_) | None => None,
        }
    }

    #[test]
    fn the_rack_is_asked_for_once_each_time_the_page_is_shown() {
        let mut state = RoutingState::default();
        let asked = [
            state.follow(true, None),
            state.follow(true, None),
            state.follow(false, None),
            state.follow(true, None),
        ]
        .map(|request| request.is_some());
        // The second showing waits for the first request's answer.
        assert_eq!(asked, [true, false, false, false]);
        state.graph_reply(1, Ok(view_of(Rack::default())));
        // Once answered, a take that ends makes it ask again, and nothing else.
        let steady = state.follow(true, Some((1, true)));
        let reasked = state.follow(true, Some((1, true)));
        state.graph_reply(2, Ok(view_of(Rack::default())));
        let after_take = state.follow(true, Some((2, true)));
        assert_eq!(
            (steady.is_some(), reasked.is_some(), after_take.is_some()),
            (true, false, true)
        );
    }

    #[test]
    fn plugins_added_from_the_menu_go_where_it_was_opened_under_ids_never_used_again() {
        let mut state = loaded(Rack::default());
        let request = state.insert_plugin(end(&state), &entry("Gate"));
        saved(&mut state, request).unwrap();
        let request = state.remove(2);
        saved(&mut state, request).unwrap();
        let request = state.insert_plugin(end(&state), &entry("Eq"));
        let eq = saved(&mut state, request);
        state.adding = Some(("add-end".to_string(), end(&state)));
        let request = state.insert_plugin(end(&state), &entry("Comp"));
        let both = saved(&mut state, request);
        assert_eq!(
            (eq, both, state.selection, state.adding),
            (
                Some(Rack {
                    steps: vec![plugin(3, "Eq")]
                }),
                Some(Rack {
                    steps: vec![plugin(3, "Eq"), plugin(4, "Comp")]
                }),
                Some(4),
                None
            )
        );
    }

    #[test]
    fn a_plugin_added_beside_another_runs_in_parallel_and_dragged_out_runs_in_series_again() {
        let mut state = loaded(Rack {
            steps: vec![plugin(2, "Gate")],
        });
        let request = state.insert_plugin(Place::ParallelWith(2), &entry("Eq"));
        let grouped = saved(&mut state, request);
        let request = state.drop_at(
            &Dragged(3),
            Place::Series {
                chain: ChainRef::Main,
                index: 1,
            },
        );
        assert_eq!(
            (grouped, saved(&mut state, request)),
            (
                Some(Rack {
                    steps: vec![Step::Parallel {
                        id: 4,
                        branches: vec![
                            Branch::of(vec![plugin(2, "Gate")]),
                            Branch::of(vec![plugin(3, "Eq")])
                        ]
                    }]
                }),
                Some(Rack {
                    steps: vec![plugin(2, "Gate"), plugin(3, "Eq")]
                }),
            )
        );
    }

    #[test]
    fn a_steps_menu_moves_it_and_offers_only_moves_that_go_somewhere() {
        let mut state = loaded(Rack {
            steps: vec![plugin(2, "Gate"), plugin(3, "Eq")],
        });
        let first = [Move::Earlier, Move::ParallelWithPrevious, Move::IntoSeries]
            .map(|how| state.place_for(2, how));
        let request = state.move_step(3, Move::ParallelWithPrevious);
        let grouped = saved(&mut state, request);
        let request = state.move_step(3, Move::IntoSeries);
        let back = saved(&mut state, request);
        let request = state.move_step(3, Move::BlendWithDry);
        let blended = saved(&mut state, request);
        assert_eq!(
            (first, grouped.map(|rack| rack.steps.len()), back, blended),
            (
                [None, None, None],
                Some(1),
                Some(Rack {
                    steps: vec![plugin(2, "Gate"), plugin(3, "Eq")]
                }),
                Some(Rack {
                    steps: vec![
                        plugin(2, "Gate"),
                        Step::Parallel {
                            id: 4,
                            branches: vec![Branch::of(vec![plugin(3, "Eq")]), Branch::of(vec![])]
                        }
                    ]
                }),
            )
        );
    }

    #[test]
    fn a_group_dropped_inside_itself_is_refused_with_a_notice() {
        let nested = Rack {
            steps: vec![Step::Parallel {
                id: 5,
                branches: vec![Branch::of(vec![plugin(2, "Gate")]), Branch::of(vec![])],
            }],
        };
        let mut state = loaded(nested.clone());
        let request = state.drop_at(&Dragged(5), Place::ParallelWith(2));
        assert_eq!(
            (request, state.notice, state.rack),
            (None, Some(Notice::IntoItself), Some(nested))
        );
    }

    #[test]
    fn edits_made_while_a_save_is_out_wait_and_go_as_one_save_after_it() {
        let mut state = loaded(Rack::default());
        let first = state.insert_gain(end(&state));
        let (second, third) = (
            state.set_level(Level::Gain(2), 3.),
            state.set_level(Level::Gain(2), 5.),
        );
        let Some(AudioRequest::Set { id, rack }) = first else {
            panic!("the first edit is saved at once");
        };
        // A reply to a request nobody is waiting for changes nothing.
        let stale = state.graph_reply(id + 100, Err("old".to_string()));
        let follow = state.graph_reply(id, Ok(view_of(rack)));
        assert_eq!(
            (
                second,
                third,
                stale,
                follow.map(|next| match next {
                    AudioRequest::Set { rack, .. } => rack,
                    other => panic!("{other:?}"),
                })
            ),
            (
                None,
                None,
                None,
                Some(Rack {
                    steps: vec![Step::Gain { id: 2, db: 5. }]
                })
            )
        );
    }

    #[test]
    fn a_refused_save_shows_what_the_daemon_has_and_drops_what_was_piled_on_it() {
        let mut state = loaded(Rack::default());
        let Some(AudioRequest::Set { id, .. }) = state.insert_gain(end(&state)) else {
            panic!("an edit is saved with Set");
        };
        state.set_level(Level::Gain(2), 3.);
        let follow = state.graph_reply(id, Err("a plugin did not load".to_string()));
        assert_eq!(
            (follow, state.rack, state.notice),
            (
                None,
                Some(Rack::default()),
                Some(Notice::Daemon("a plugin did not load".to_string()))
            )
        );
    }

    #[test]
    fn a_branch_volume_stays_in_its_range_and_removing_a_branch_turns_the_group_back_into_series() {
        let mut state = loaded(Rack {
            steps: vec![Step::Parallel {
                id: 5,
                branches: vec![Branch::of(vec![plugin(2, "Gate")]), Branch::of(vec![])],
            }],
        });
        let request = state.set_level(Level::Branch(5, 1), 20.);
        let louder = saved(&mut state, request);
        // Already at the top of its range, it has nothing more to save.
        let past_the_top = state.set_level(Level::Branch(5, 1), 30.);
        let request = state.remove_branch(5, 1);
        assert_eq!(
            (louder, past_the_top, saved(&mut state, request)),
            (
                Some(Rack {
                    steps: vec![Step::Parallel {
                        id: 5,
                        branches: vec![
                            Branch::of(vec![plugin(2, "Gate")]),
                            Branch {
                                volume_db: 12.,
                                steps: vec![]
                            }
                        ]
                    }]
                }),
                None,
                Some(Rack {
                    steps: vec![plugin(2, "Gate")]
                })
            )
        );
    }
}
