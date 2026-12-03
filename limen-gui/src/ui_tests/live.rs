//! An equalizer in a take that is running: its editor shows what it hears
//! behind its curve, and dragging one of its bands retunes it as the drag
//! goes, saving nothing until the band is let go.

use gpui_kit::{TestAppContext, point};
use parametric_eq::{Band, starting_bands};
use plugin_graph::Rack;

use limen_core::Spectrum;

use super::eq::{editing, eq, presets_read};
use super::routing::{open_with, rack, saved};
use super::{Daemon, Ui};
use crate::app::Page;
use crate::bridge::{BridgeEvent, Tune};
use crate::model::Msg;

/// The daemon telling what equalizer `node` hears, as a take runs it.
fn hearing(ui: &mut Ui, nodes: &[u32]) {
    let spectra = nodes
        .iter()
        .map(|node| Spectrum {
            node: *node,
            db: vec![-40; 96],
        })
        .collect();
    ui.receive(BridgeEvent::Msg(Msg::Spectra(spectra)));
}

/// Whether the spectrum shows behind equalizer 2's curve before anything is
/// heard, then once only equalizer 3 is, once 2 is too, and once the take is
/// over.
fn shown_as_takes_run(ui: &mut Ui) -> [bool; 4] {
    let before = ui.try_find("eq-2-spectrum").is_some();
    let shown = |ui: &mut Ui, nodes: &[u32]| {
        hearing(ui, nodes);
        ui.try_find("eq-2-spectrum").is_some()
    };
    [before, shown(ui, &[3]), shown(ui, &[3, 2]), shown(ui, &[])]
}

#[gpui_kit::test]
fn what_an_equalizer_hears_shows_behind_its_curve_in_its_panel_while_a_take_runs_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![eq(2, starting_bands()), eq(3, starting_bands())]),
        vec![],
    );
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    assert_eq!(shown_as_takes_run(&mut ui), [false, false, true, false]);
}

#[gpui_kit::test]
fn what_an_equalizer_hears_shows_behind_its_curve_in_its_window_too(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    editing(&mut ui);
    assert_eq!(shown_as_takes_run(&mut ui), [false, false, true, false]);
}

#[gpui_kit::test]
fn a_bands_point_retunes_its_equalizer_as_it_is_dragged_and_is_saved_where_it_is_let_go(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let curve = ui.find("eq-2-curve").bounds();
    let from = ui.find("eq-2-point-1").bounds().center();
    // Halfway along is 20 Hz × 1000^½, 632 Hz; a quarter of the way down,
    // half of the +24 dB at the top.
    let to = point(
        curve.left() + curve.size.width * 0.5,
        curve.top() + curve.size.height * 0.25,
    );
    // While held, nothing waits in the bridge's queue of commands: each
    // move retunes with every band, as the curve draws them, in place of
    // the last.
    let held = ui.drag_by_hand(from, to);
    let tuned = ui.tuned();
    let mut moved = starting_bands();
    moved[1] = Band {
        frequency: 632.,
        gain_db: 12.,
        ..moved[1]
    };
    let (_, saved) = saved(ui.sent());
    assert_eq!(
        (held, tuned, saved),
        (
            Vec::new(),
            Some(Tune {
                node: 2,
                bands: moved.clone(),
            }),
            Rack {
                steps: vec![eq(2, moved)],
            }
        )
    );
}

#[gpui_kit::test]
fn a_band_held_as_the_page_is_left_is_not_saved_and_its_take_goes_back_to_the_saved_bands(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let curve = ui.find("eq-2-curve").bounds();
    let from = ui.find("eq-2-point-1").bounds().center();
    let to = point(
        curve.left() + curve.size.width * 0.5,
        curve.top() + curve.size.height * 0.25,
    );
    // Let go off the window: the release never comes.
    ui.hold_and_drag(from, to);
    let dragged = ui
        .tuned()
        .is_some_and(|tune| tune.bands != starting_bands());
    // Another page, reached without the pointer, as from the keyboard.
    ui.view.update(ui.cx, |view, cx| {
        view.page = Page::Dictation;
        cx.notify();
    });
    ui.settle();
    assert_eq!(
        (dragged, ui.tuned(), ui.sent()),
        (
            true,
            Some(Tune {
                node: 2,
                bands: starting_bands(),
            }),
            Vec::new()
        )
    );
}
