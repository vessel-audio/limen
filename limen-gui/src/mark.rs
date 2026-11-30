//! The brand mark in the title bar: a doorway with a line of voice in it,
//! whose five bars follow the voice while a take is recorded. Each springs to
//! how loud its band is, as apple-like-waves' capsules do (see
//! `limen-core/src/audio/spectrum`), is a dot in silence, and settles back
//! into the mark's own shape once the take ends. With reduced motion the
//! mark stays still.

use gpui_kit::component::{ActiveTheme, Icon};
use gpui_kit::*;
use limen_core::{BANDS, DictationState};

use crate::app::AppView;

/// The mark's side, in pixels.
const SIZE: f32 = 22.;
/// The drawing's side in its own units, as `assets/mark.svg` has it.
const UNITS: f32 = 130.;
/// The bars' centres across from the drawing's left edge, in its units,
const ACROSS: [f32; BANDS] = [46., 55.5, 65., 74.5, 84.];
/// and their common centre down from its top.
const DOWN: f32 = 75.5;
/// A bar's width, and its length as a dot.
const WIDTH: f32 = 5.;
/// The bars' lengths, caps included, as the mark draws them.
const REST: [f32; BANDS] = [19., 39., 63., 39., 19.];
/// The longest each bar grows for a voice at its loudest.
const LOUDEST: [f32; BANDS] = [45., 65., 85., 65., 45.];
/// The band each bar shows: the lowest, usually the loudest, in the middle,
/// and higher ones further out, so that a voice keeps the mark's shape.
const SHOWS: [usize; BANDS] = [3, 1, 0, 2, 4];
/// How a bar follows the voice: settling in about a third of a second with a
/// slight overshoot (ω = 8.95 / 0.325 s, ζ = 0.83),
const FOLLOW: SpringConfig = SpringConfig::new(758.4, 45.7, 1.);
/// and how it returns to rest: in about 0.6 s, without one (ζ = 1).
const SETTLE: SpringConfig = SpringConfig::new(222.5, 29.8, 1.);

/// The mark, in the theme's primary colour.
pub fn mark(view: &AppView, cx: &App) -> impl IntoElement {
    let recording = view.model.snapshot.as_ref().is_some_and(|snapshot| {
        matches!(
            snapshot.state.dictation.state,
            DictationState::Recording { .. }
        )
    });
    let scale = SIZE / UNITS;
    let color = cx.theme().primary;
    let bands = view.model.level.bands;
    div()
        .relative()
        .size(px(SIZE))
        .child(
            Icon::empty()
                .path(crate::assets::DOORWAY)
                .size(px(SIZE))
                .text_color(color),
        )
        .children((0..BANDS).map(|bar| {
            let (length, spring) = match (recording, cx.reduce_motion()) {
                (true, false) => (WIDTH + bands[SHOWS[bar]] * (LOUDEST[bar] - WIDTH), FOLLOW),
                (false, false | true) | (true, true) => (REST[bar], SETTLE),
            };
            div()
                .absolute()
                .left(px((ACROSS[bar] - WIDTH / 2.) * scale))
                .w(px(WIDTH * scale))
                .rounded_full()
                .bg(color)
                .with_spring(
                    ("mark-bar", bar),
                    SpringAnimation::new(spring).to(length),
                    move |bar, length| {
                        bar.top(px((DOWN - length / 2.) * scale))
                            .h(px(length * scale))
                    },
                )
        }))
}
