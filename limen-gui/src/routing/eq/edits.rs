//! What is done to an equalizer on the page, besides its sliders: adding
//! one, picking a band, and setting a band's shape or turning it off.
//! Nothing here touches the window.

use parametric_eq::{Band, Shape, starting_bands};
use plugin_graph::{EditError, Place, Step, StepId};

use crate::bridge::AudioRequest;
use crate::routing::RoutingState;

impl RoutingState {
    /// Add an equalizer at `place`, its bands flat, so that it changes
    /// nothing until one is moved. It goes by "EQ", or, beside one that does,
    /// by the first of "EQ-1", "EQ-2", and on that no step goes by.
    pub fn insert_eq(&mut self, place: Place) -> Option<AudioRequest> {
        let plain = rust_i18n::t!("routing.eq").to_string();
        let name = self.unused_name(&plain);
        let step = Step::Eq {
            id: self.fresh_step()?,
            name: (name != plain).then_some(name),
            enabled: true,
            bands: starting_bands(),
        };
        self.put(step, place)
    }

    /// The band picked in the window of the equalizer `id`: the first,
    /// until another is.
    pub fn band_of(&self, id: StepId) -> usize {
        self.picked.get(&id).copied().unwrap_or_default()
    }

    /// Pick band `band` in the window of the equalizer `id`.
    pub fn pick_band(&mut self, id: StepId, band: usize) {
        self.picked.insert(id, band);
    }

    /// The bands of the equalizer `id`, as the rack holds them.
    pub fn bands(&self, id: StepId) -> Option<&[Band]> {
        match self.rack.as_ref()?.step(id)? {
            Step::Eq { bands, .. } => Some(bands),
            Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. } => None,
        }
    }

    /// Give band `band` of the equalizer `id` the shape `shape`; nothing is
    /// saved when it has it already.
    pub fn set_shape(&mut self, id: StepId, band: usize, shape: Shape) -> Option<AudioRequest> {
        match self.bands(id)?.get(band)?.shape == shape {
            true => None,
            false => self.edit_band(id, band, |band| band.shape = shape),
        }
    }

    /// Turn band `band` of the equalizer `id` off, or back on.
    pub fn toggle_band(&mut self, id: StepId, band: usize) -> Option<AudioRequest> {
        self.edit_band(id, band, |band| band.enabled = !band.enabled)
    }

    fn edit_band(
        &mut self,
        id: StepId,
        band: usize,
        edit: impl FnOnce(&mut Band),
    ) -> Option<AudioRequest> {
        self.edit(|rack| match rack.step_mut(id) {
            Some(Step::Eq { bands, .. }) => {
                bands.get_mut(band).map(edit).ok_or(EditError::NoStep(id))
            }
            Some(Step::Plugin { .. } | Step::Gain { .. } | Step::Parallel { .. }) | None => {
                Err(EditError::NoStep(id))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use limen_core::AudioGraphView;
    use parametric_eq::{Band, Shape, starting_bands};
    use plugin_graph::{ChainRef, Place, Rack, Step};

    use crate::bridge::AudioRequest;
    use crate::routing::RoutingState;
    use crate::routing::setting::{Level, Param};

    /// A page showing a rack of one flat equalizer, 2, with nothing in flight.
    fn equalized() -> RoutingState {
        let mut state = RoutingState::default();
        let read = state.follow(true, None);
        let Some(AudioRequest::Get { id }) = read else {
            panic!("expected a read, got {read:?}");
        };
        let rack = Rack {
            steps: vec![Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands: starting_bands(),
            }],
        };
        state.graph_reply(
            id,
            Ok(AudioGraphView {
                rack,
                nodes: vec![],
            }),
        );
        state
    }

    fn saved(request: Option<AudioRequest>) -> Rack {
        match request {
            Some(AudioRequest::Set { rack, .. }) => rack,
            other => panic!("expected a save, got {other:?}"),
        }
    }

    #[test]
    fn a_new_equalizer_beside_another_is_flat_picked_and_numbered() {
        let mut state = equalized();
        let request = state.insert_eq(Place::Series {
            chain: ChainRef::Main,
            index: 1,
        });
        assert_eq!(
            (saved(request).steps.get(1).cloned(), state.selection),
            (
                Some(Step::Eq {
                    id: 3,
                    name: Some("EQ-1".to_string()),
                    enabled: true,
                    bands: starting_bands(),
                }),
                Some(3)
            )
        );
    }

    #[test]
    fn a_bands_frequency_and_gain_go_in_one_save_kept_in_their_ranges() {
        let mut state = equalized();
        let request = state.set_levels(&[
            (Level::Band(2, 1, Param::Frequency), 30_000.),
            (Level::Band(2, 1, Param::Gain), 6.),
        ]);
        let expected = Band {
            frequency: 20_000.,
            gain_db: 6.,
            ..starting_bands()[1]
        };
        let mut bands = starting_bands();
        bands[1] = expected;
        assert_eq!(
            saved(request).steps,
            vec![Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands,
            }]
        );
    }

    #[test]
    fn a_disabled_bands_point_moved_turns_it_on_in_the_same_save_and_one_left_in_place_saves_nothing()
     {
        let mut state = equalized();
        // Band 6, a bell at 1 kHz, starts off.
        let at = |frequency, gain| {
            [
                (Level::Band(2, 5, Param::Frequency), frequency),
                (Level::Band(2, 5, Param::Gain), gain),
            ]
        };
        let still = state.place_point((2, 5), &at(1_000., 0.));
        let moved = state.place_point((2, 5), &at(700., -3.));
        let mut bands = starting_bands();
        bands[5] = Band {
            frequency: 700.,
            gain_db: -3.,
            enabled: true,
            ..bands[5]
        };
        assert_eq!(
            (still, saved(moved).steps),
            (
                None,
                vec![Step::Eq {
                    id: 2,
                    name: None,
                    enabled: true,
                    bands,
                }]
            )
        );
    }

    #[test]
    fn new_bands_go_in_one_save_and_the_same_bands_save_nothing() {
        let mut state = equalized();
        let same = state.set_bands(2, starting_bands());
        let mut louder = starting_bands();
        louder[0].gain_db = 6.;
        let changed = state.set_bands(2, louder.clone());
        assert_eq!(
            (same, saved(changed).steps),
            (
                None,
                vec![Step::Eq {
                    id: 2,
                    name: None,
                    enabled: true,
                    bands: louder,
                }]
            )
        );
    }

    #[test]
    fn a_bands_shape_is_saved_only_when_it_changes() {
        let mut state = equalized();
        let same = state.set_shape(2, 1, Shape::Bell);
        let changed = state.set_shape(2, 1, Shape::Notch);
        assert_eq!(
            (same, state.bands(2).map(|bands| bands[1].shape)),
            (None, Some(Shape::Notch))
        );
        saved(changed);
    }
}
