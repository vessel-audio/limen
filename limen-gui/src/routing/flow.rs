//! The signal flowing along the diagram's wires: beads that travel from the
//! microphone toward the recognizer, all at one pace. Where a bead is depends
//! only on how far along the rack it is, so the beads keep in step from wire
//! to wire: one that reaches a split goes on into every branch at once, and
//! those that leave the branches meet again as one where they merge. While
//! motion is reduced, as in lightweight mode, the wires are drawn bare.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use crate::app::AppView;

/// How far apart the beads are along a wire.
const SPACING: f64 = 48.;
/// How fast the beads travel, in pixels a second.
const SPEED: f64 = 32.;
/// How wide a bead is.
const BEAD: f32 = 5.;
/// How often the beads move. Each move draws the whole window again, so it
/// stays well below the display's rate.
const FPS: f32 = 30.;
/// How thick a wire is.
pub(super) const LINE: f32 = 1.5;

/// When the beads set off.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The line a signal travels along, with its beads.
pub(super) fn wire(view: &AppView, cx: &App) -> Div {
    let theme = cx.theme();
    let bead = theme.muted_foreground;
    // Measured along the rack, not the window, so that the beads ride with
    // the diagram as it scrolls sideways.
    let scroll = view.routing_diagram.clone();
    div()
        .relative()
        .h(px(LINE))
        .flex_1()
        .bg(theme.muted_foreground.opacity(0.45))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    if cx.reduce_motion() {
                        return;
                    }
                    let travelled = START.elapsed().as_secs_f64() * SPEED;
                    let start = f64::from((bounds.left() - scroll.offset().x).as_f32());
                    let width = f64::from(bounds.size.width.as_f32());
                    // The first bead at or after this wire's start.
                    let first = (travelled - start).rem_euclid(SPACING);
                    let middle = bounds.center().y;
                    std::iter::successors(Some(first), |along| Some(along + SPACING))
                        .take_while(|along| *along <= width)
                        .for_each(|along| {
                            let center = point(bounds.left() + px(along as f32), middle);
                            window.paint_quad(
                                fill(Bounds::centered_at(center, size(px(BEAD), px(BEAD))), bead)
                                    .corner_radii(px(BEAD / 2.)),
                            );
                        });
                },
            )
            .absolute()
            .size_full(),
        )
}

/// `content`, drawn again often enough for the beads on its wires to move;
/// not at all while motion is reduced.
pub(super) fn flowing(content: Div) -> impl IntoElement {
    content.with_animation(
        "routing-flow",
        Animation::new(Duration::from_secs(1))
            .repeat()
            .with_max_fps(FPS),
        |content, _| content,
    )
}
