//! What an equalizer hears while a take or a test runs it, drawn behind its
//! curve in its editor: its input faintly, and what it makes of it, the
//! input with the curve added, more strongly, as a filled shape. The second
//! is worked out here from the bands the editor shows, so it follows a band
//! that is dragged at once, before the take has caught up.
//!
//! The daemon measures ten times a second; each trace eases from where it
//! was to the newest measurement over that time, or jumps to it when motion
//! is reduced. The levels lean up by a few decibels an octave, as voices
//! lean down, so a voice reads level across the plot.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;
use limen_core::Spectrum;
use parametric_eq::{Band, response_db};
use plugin_graph::StepId;

use super::curve::frequency_at;
use crate::app::AppView;

/// How long a trace takes to reach a new measurement: the time between two.
const EASE: Duration = Duration::from_millis(100);
/// The levels at the top and the bottom of the plot, in decibels against a
/// full-scale sine, after the lean.
const TOP_DB: f32 = -8.;
const BOTTOM_DB: f32 = -80.;
/// How much the levels lean up each octave, about [`PIVOT`] hertz.
const TILT: f32 = 3.;
const PIVOT: f32 = 1_000.;
/// What the daemon reads for a band that hears nothing.
const SILENT: f32 = -96.;

/// A trace easing from the levels it showed to a new measurement.
#[derive(Debug, Clone, PartialEq)]
struct Trace {
    from: Vec<f32>,
    to: Vec<i8>,
    since: Instant,
}

impl Trace {
    /// How far it has eased by `now`, from 0 to 1.
    fn progress(&self, now: Instant) -> f32 {
        (now.saturating_duration_since(self.since).as_secs_f32() / EASE.as_secs_f32()).clamp(0., 1.)
    }

    /// The levels `progress` of the way from where it was to the newest.
    fn blend(&self, progress: f32) -> Vec<f32> {
        match self.from.len() == self.to.len() {
            true => self
                .from
                .iter()
                .zip(&self.to)
                .map(|(from, to)| from + (f32::from(*to) - from) * progress)
                .collect(),
            false => self.to.iter().map(|db| f32::from(*db)).collect(),
        }
    }
}

/// What each equalizer of a running take hears, as it is shown.
#[derive(Debug, Default)]
pub struct Analyzers(HashMap<StepId, Trace>);

impl Analyzers {
    /// Follow `spectra`, measured by `now`: each equalizer's trace eases to
    /// a measurement that changed from wherever it is, and an equalizer that
    /// hears nothing has none.
    pub fn follow(&mut self, spectra: &[Spectrum], now: Instant) {
        let Analyzers(traces) = self;
        traces.retain(|node, _| spectra.iter().any(|spectrum| spectrum.node == *node));
        spectra.iter().for_each(|Spectrum { node, db }| {
            let next = match traces.get(node) {
                Some(trace) if trace.to == *db => None,
                Some(trace) => Some(Trace {
                    from: trace.blend(trace.progress(now)),
                    to: db.clone(),
                    since: now,
                }),
                None => Some(Trace {
                    from: db.iter().map(|db| f32::from(*db)).collect(),
                    to: db.clone(),
                    since: now,
                }),
            };
            if let Some(next) = next {
                traces.insert(*node, next);
            }
        });
    }
}

/// The levels of `heard`, lowest band first, leaned, and what `bands` make
/// of them: the input, and the output. A band that hears nothing stays
/// below the plot in both, so a raised band does not draw a silent floor.
fn levels(heard: &[f32], bands: &[Band]) -> [Vec<f32>; 2] {
    let rate = limen_core::GRAPH_RATE as f32;
    let count = heard.len() as f32;
    let (input, output) = heard
        .iter()
        .enumerate()
        .map(|(band, db)| {
            let frequency = frequency_at((band as f32 + 0.5) / count);
            match *db <= SILENT {
                true => (f32::NEG_INFINITY, f32::NEG_INFINITY),
                false => {
                    let leaned = db + TILT * (frequency / PIVOT).log2();
                    (leaned, leaned + response_db(bands, frequency, rate))
                }
            }
        })
        .unzip();
    [input, output]
}

/// How far down the plot `db` is, from 0 at the top to 1.
fn down(db: f32) -> f32 {
    (1. - (db - BOTTOM_DB) / (TOP_DB - BOTTOM_DB)).clamp(0., 1.)
}

/// What the equalizer `id` hears, drawn over the whole of its curve's plot
/// as `bands` shape it, while a take or a test runs it.
pub(super) fn analyzer(
    view: &AppView,
    id: StepId,
    bands: &[Band],
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    let Analyzers(traces) = &view.routing_analyzers;
    let trace = traces.get(&id)?;
    let progress = match cx.reduce_motion() {
        true => 1.,
        false => trace.progress(Instant::now()),
    };
    let [input, output] = levels(&trace.blend(progress), bands);
    let ink = cx.theme().muted_foreground;
    let spectrum_id = SharedString::from(format!("eq-{id}-spectrum"));
    let plot = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let at = |along: f32, db: f32| {
                point(
                    bounds.left() + bounds.size.width * along,
                    bounds.top() + bounds.size.height * down(db),
                )
            };
            // Each band at its middle, and the ends at the plot's edges.
            let line = |levels: &[f32]| {
                let count = levels.len() as f32;
                let first = levels.first().copied().unwrap_or(f32::NEG_INFINITY);
                let last = levels.last().copied().unwrap_or(f32::NEG_INFINITY);
                std::iter::once(at(0., first))
                    .chain(
                        levels
                            .iter()
                            .enumerate()
                            .map(|(band, db)| at((band as f32 + 0.5) / count, *db)),
                    )
                    .chain(std::iter::once(at(1., last)))
                    .collect::<Vec<_>>()
            };
            let stroke = |points: &[Point<Pixels>]| {
                let mut path = PathBuilder::stroke(px(1.));
                if let Some((first, rest)) = points.split_first() {
                    path.move_to(*first);
                    rest.iter().for_each(|point| path.line_to(*point));
                }
                path.build()
            };
            let (heard, made) = (line(&input), line(&output));
            let mut area = PathBuilder::fill();
            area.move_to(point(bounds.left(), bounds.bottom()));
            made.iter().for_each(|point| area.line_to(*point));
            area.line_to(point(bounds.right(), bounds.bottom()));
            area.close();
            if let Ok(area) = area.build() {
                window.paint_path(area, ink.opacity(0.22));
            }
            if let Ok(made) = stroke(&made) {
                window.paint_path(made, ink.opacity(0.6));
            }
            if let Ok(heard) = stroke(&heard) {
                window.paint_path(heard, ink.opacity(0.3));
            }
            if progress < 1. {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .inset_0();
    Some(
        div()
            .id(spectrum_id.clone())
            .absolute()
            .inset_0()
            .child(plot)
            .test_support()
            .accessibility_id(spectrum_id),
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use limen_core::Spectrum;
    use parametric_eq::{Band, Shape, starting_bands};

    use super::{Analyzers, Trace, levels};

    #[test]
    fn a_trace_eases_from_where_it_was_to_the_newest_measurement() {
        let trace = Trace {
            from: vec![-60., -40.],
            to: vec![-40, -60],
            since: Instant::now(),
        };
        assert_eq!(
            [0., 0.5, 1.].map(|progress| trace.blend(progress)),
            [vec![-60., -40.], vec![-50., -50.], vec![-40., -60.]]
        );
    }

    #[test]
    fn a_trace_starts_over_only_when_the_measurement_changes() {
        let start = Instant::now();
        let heard = |db: i8| {
            vec![Spectrum {
                node: 2,
                db: vec![db; 2],
            }]
        };
        let mut analyzers = Analyzers::default();
        analyzers.follow(&heard(-40), start);
        analyzers.follow(&heard(-40), start + Duration::from_millis(50));
        let unchanged = analyzers.0.get(&2).map(|trace| trace.since);
        // At -60 when -20 arrives, a whole ease later.
        analyzers.follow(&heard(-60), start + Duration::from_millis(60));
        analyzers.follow(&heard(-20), start + Duration::from_millis(160));
        let moving = analyzers.0.get(&2).cloned();
        analyzers.follow(&[], start + Duration::from_millis(170));
        assert_eq!(
            (unchanged, moving, analyzers.0.is_empty()),
            (
                Some(start),
                Some(Trace {
                    from: vec![-60.; 2],
                    to: vec![-20; 2],
                    since: start + Duration::from_millis(160),
                }),
                true
            )
        );
    }

    #[test]
    fn what_the_equalizer_makes_is_what_it_hears_with_its_curve_added() {
        let heard = vec![-50.; 96];
        let bell = vec![Band {
            shape: Shape::Bell,
            frequency: 1_000.,
            gain_db: 12.,
            q: 1.4,
            enabled: true,
        }];
        let [flat_in, flat_out] = levels(&heard, &starting_bands());
        let [bell_in, bell_out] = levels(&heard, &bell);
        // Band 54 holds 1 kHz.
        let raised = (bell_out[54] - bell_in[54]).round();
        let [silent_in, silent_out] = levels(&[-96.; 3], &bell);
        assert_eq!(
            (flat_in == flat_out, raised, silent_in, silent_out),
            (
                true,
                12.,
                vec![f32::NEG_INFINITY; 3],
                vec![f32::NEG_INFINITY; 3]
            )
        );
    }
}
