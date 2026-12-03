//! The curve an equalizer's bands make: how much each frequency is raised or
//! lowered, from 20 Hz to 20 kHz by ratio, as the ear hears them. Drawn small
//! on its card and large in its editor, where a point for each band is
//! dragged across it, sideways for the band's frequency and up and down for
//! its gain.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;
use parametric_eq::{Band, FREQUENCIES, GAINS, response_db};
use plugin_graph::StepId;

use crate::app::AppView;
use crate::routing::setting::{Level, Param};

/// How many straight pieces the curve is drawn with.
const PIECES: usize = 160;
/// How short the editor's curve may get as its window is made smaller.
const MIN_HEIGHT: f32 = 120.;
/// How wide a band's point is.
const POINT: f32 = 18.;
/// The frequencies a line is drawn at in the editor, and those of them
/// named under it.
const LINES: [f32; 9] = [
    50., 100., 200., 500., 1_000., 2_000., 5_000., 10_000., 20_000.,
];
const NAMED: [(f32, &str); 3] = [(100., "100"), (1_000., "1k"), (10_000., "10k")];
/// The gains a line is drawn at in the editor, either side of 0 dB.
const STEPS: [f32; 3] = [6., 12., 18.];

/// Whether an equalizer is switched on. Off, it changes nothing that is
/// heard, and its curve is drawn faded, its bands kept for when it is on
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Power {
    On,
    Off,
}

/// How large the curve is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::routing) enum Look {
    /// On a card: the curve alone, its gains magnified, as a glance at what
    /// the equalizer does.
    Card,
    /// In the editor: over lines at each octave or so and every 6 dB, the
    /// whole range of a band's gain.
    Editor,
}

impl Look {
    /// The gain at the top of the curve, and minus it at the bottom.
    fn span(self) -> f32 {
        match self {
            Look::Card => 12.,
            Look::Editor => *GAINS.end(),
        }
    }
}

/// How far along the curve `frequency` is, from 0 at its lowest to 1.
fn along(frequency: f32) -> f32 {
    let (low, high) = (*FREQUENCIES.start(), *FREQUENCIES.end());
    ((frequency / low).ln() / (high / low).ln()).clamp(0., 1.)
}

/// The frequency `along` the curve.
pub(super) fn frequency_at(along: f32) -> f32 {
    let (low, high) = (*FREQUENCIES.start(), *FREQUENCIES.end());
    low * (high / low).powf(along.clamp(0., 1.))
}

/// How far down the curve `gain_db` is, from 0 at the top to 1.
fn down(gain_db: f32, look: Look) -> f32 {
    (0.5 - gain_db / (2. * look.span())).clamp(0., 1.)
}

/// The bands of the equalizer `id` as its sliders have them, which run ahead
/// of `bands`, the rack's, while one is held or a point is dragged.
pub(in crate::routing) fn shown_bands(
    view: &AppView,
    id: StepId,
    bands: &[Band],
    cx: &App,
) -> Vec<Band> {
    bands
        .iter()
        .enumerate()
        .map(|(index, band)| {
            let at = |param, saved| {
                view.routing_levels
                    .value(Level::Band(id, index, param), cx)
                    .unwrap_or(saved)
            };
            Band {
                frequency: at(Param::Frequency, band.frequency),
                gain_db: at(Param::Gain, band.gain_db),
                q: at(Param::Q, band.q),
                ..*band
            }
        })
        .collect()
}

/// The curve `bands` make at the graph's rate, filling what it raises and
/// lowers faintly, drawn as `look` says over the whole of its parent. The
/// editor draws it on the diagram's soft cream, with hairlines across it.
pub(in crate::routing) fn response(
    bands: Vec<Band>,
    look: Look,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (ink, faint, zero) = (
        theme.foreground,
        theme.border,
        theme.muted_foreground.opacity(0.5),
    );
    let rate = limen_core::GRAPH_RATE as f32;
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let at = |along: f32, down: f32| {
                point(
                    bounds.left() + bounds.size.width * along,
                    bounds.top() + bounds.size.height * down,
                )
            };
            if look == Look::Editor {
                let mut line = |from: Point<Pixels>, to: Point<Pixels>, color: Hsla| {
                    let size = size((to.x - from.x).max(px(1.)), (to.y - from.y).max(px(1.)));
                    window.paint_quad(fill(Bounds::new(from, size), color));
                };
                LINES.iter().for_each(|frequency| {
                    line(at(along(*frequency), 0.), at(along(*frequency), 1.), faint)
                });
                STEPS
                    .iter()
                    .flat_map(|gain| [*gain, -gain])
                    .for_each(|gain| {
                        line(at(0., down(gain, look)), at(1., down(gain, look)), faint)
                    });
                line(at(0., 0.5), at(1., 0.5), zero);
            }
            let curve = (0..=PIECES)
                .map(|piece| {
                    let along = piece as f32 / PIECES as f32;
                    let gain = response_db(&bands, frequency_at(along), rate);
                    at(along, down(gain, look))
                })
                .collect::<Vec<_>>();
            // What the bands raise and lower, between the curve and 0 dB.
            let mut area = PathBuilder::fill();
            area.move_to(at(0., 0.5));
            curve.iter().for_each(|point| area.line_to(*point));
            area.line_to(at(1., 0.5));
            area.close();
            let mut stroke = PathBuilder::stroke(px(1.5));
            if let Some((first, rest)) = curve.split_first() {
                stroke.move_to(*first);
                rest.iter().for_each(|point| stroke.line_to(*point));
            }
            if let Ok(area) = area.build() {
                window.paint_path(area, ink.opacity(0.06));
            }
            if let Ok(stroke) = stroke.build() {
                window.paint_path(stroke, ink);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// What follows the pointer while a band's point is dragged: nothing, as
/// the point itself moves.
struct Held;

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A band's point being dragged: the equalizer's id, and the band's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pulled(StepId, usize);

/// The editor's curve of the equalizer `id`, as tall as its window leaves
/// room for, faded when its `power` is off, over `spectrum`, what the
/// equalizer hears while a take runs it, with a point for each of `bands` (as
/// its sliders have them), the picked one, `picked`, in the coral of a
/// selection. Pressing a point picks its
/// band; dragging it moves the band's frequency, and its gain when it has
/// one, which are saved once, where it is let go, with the band turned on if
/// it was off.
pub(super) fn editor_curve<Heard: IntoElement>(
    id: StepId,
    bands: &[Band],
    picked: usize,
    power: Power,
    spectrum: Option<Heard>,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<Heard> {
    let theme = cx.theme();
    let (muted, plot) = (theme.muted_foreground, theme.muted);
    let names = NAMED.map(|(frequency, name)| {
        div()
            .absolute()
            .bottom(px(4.))
            .left(relative(along(frequency)))
            .ml(px(4.))
            .text_xs()
            .text_color(muted)
            .child(name)
    });
    let points = bands
        .iter()
        .enumerate()
        .map(|(index, band)| point_of(id, index, band, index == picked, cx))
        .collect::<Vec<_>>();
    let release =
        move |this: &mut AppView, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<AppView>| {
            let Some((eq, band)) = this.routing.pulling.filter(|(eq, _)| *eq == id) else {
                return;
            };
            this.routing.pulling = None;
            let changes = [Param::Frequency, Param::Gain]
                .map(|param| Level::Band(eq, band, param))
                .into_iter()
                .filter_map(|level| {
                    this.routing_levels
                        .value(level, cx)
                        .map(|value| (level, value))
                })
                .collect::<Vec<_>>();
            let request = this.routing.place_point((eq, band), &changes);
            this.send_audio(request);
            cx.notify();
        };
    let shapes = bands.iter().map(|band| band.shape).collect::<Vec<_>>();
    div()
        .id(SharedString::from(format!("eq-{id}-curve")))
        .relative()
        .w_full()
        .flex_1()
        .min_h(px(MIN_HEIGHT))
        .rounded_lg()
        .bg(plot)
        .children(spectrum)
        .child(
            div()
                .absolute()
                .inset_0()
                .opacity(match power {
                    Power::On => 1.,
                    Power::Off => 0.5,
                })
                .child(response(bands.to_vec(), Look::Editor, cx)),
        )
        .children(names)
        .children(points)
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<Pulled>, window, cx| {
                let Pulled(eq, band) = *event.drag(cx);
                if eq != id {
                    return;
                }
                let (bounds, at) = (event.bounds, event.event.position);
                let frequency = frequency_at((at.x - bounds.left()) / bounds.size.width).round();
                // The gain that far down, to the half decibel its slider
                // moves by.
                let down = ((at.y - bounds.top()) / bounds.size.height).clamp(0., 1.);
                let gain = ((0.5 - down) * 2. * Look::Editor.span() * 2.).round() / 2.;
                let levels = &this.routing_levels;
                levels.show(
                    Level::Band(eq, band, Param::Frequency),
                    frequency,
                    window,
                    cx,
                );
                // A cut or a notch only takes out: its point keeps to 0 dB.
                if shapes.get(band).is_some_and(|shape| shape.has_gain()) {
                    levels.show(Level::Band(eq, band, Param::Gain), gain, window, cx);
                }
                cx.notify();
            }),
        )
        .capture_any_mouse_up(cx.listener(release))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .test_support()
        .accessibility_id(SharedString::from(format!("eq-{id}-curve")))
}

/// The point of band `index` of the equalizer `id`, at its frequency and,
/// for a band with one, its gain: numbered as the band's picker is, darker
/// rimmed under the pointer, under a grabbing hand; faded while the band is
/// off.
fn point_of(
    id: StepId,
    index: usize,
    band: &Band,
    picked: bool,
    cx: &mut Context<AppView>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (fill, text, rim) = match picked {
        true => (theme.primary, theme.primary_foreground, theme.primary),
        false => (theme.background, theme.foreground, theme.muted_foreground),
    };
    let hovered = theme.foreground;
    let gain = match band.shape.has_gain() {
        true => band.gain_db,
        false => 0.,
    };
    let point_id = SharedString::from(format!("eq-{id}-point-{index}"));
    div()
        .id(point_id.clone())
        .absolute()
        .left(relative(along(band.frequency)))
        .top(relative(down(gain, Look::Editor)))
        .ml(px(-POINT / 2.))
        .mt(px(-POINT / 2.))
        .size(px(POINT))
        .rounded_full()
        .border_1()
        .border_color(rim)
        .hover(move |style| style.border_color(hovered))
        .bg(fill)
        .opacity(match band.enabled {
            true => 1.,
            false => 0.5,
        })
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_medium()
        .text_color(text)
        .cursor_grab()
        .child(format!("{}", index + 1))
        // From the capture, so the band is held before the drag begins and
        // the diagram never takes it for a step being moved.
        .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            match event.button {
                MouseButton::Left => {
                    this.routing.pick_band(id, index);
                    this.routing.pulling = Some((id, index));
                    cx.notify();
                }
                MouseButton::Right | MouseButton::Middle | MouseButton::Navigate(_) => {}
            }
        }))
        .on_drag(Pulled(id, index), |_, _, _, cx| cx.new(|_| Held))
        .test_support()
        .accessibility_id(point_id)
}
