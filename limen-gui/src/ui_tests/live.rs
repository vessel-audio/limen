//! An equalizer in a take that is running: dragging one of its bands retunes
//! it as the drag goes, saving nothing until the band is let go.

use gpui_kit::{TestAppContext, point};
use parametric_eq::{Band, starting_bands};
use plugin_graph::Rack;

use super::eq::{eq, presets_read};
use super::routing::{open_with, rack, saved};
use super::{Daemon, Ui};
use crate::bridge::{AudioRequest, BridgeCommand};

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
    let held = ui.drag_by_hand(from, to);
    let mut moved = starting_bands();
    moved[1] = Band {
        frequency: 632.,
        gain_db: 12.,
        ..moved[1]
    };
    // Each move retunes with every band, as the curve draws them.
    let last = held.last().cloned();
    let retunes_only = held.iter().all(|command| {
        matches!(
            command,
            BridgeCommand::Audio(AudioRequest::Tune { node: 2, bands }) if bands.len() == moved.len()
        )
    });
    let (_, saved) = saved(ui.sent());
    assert_eq!(
        (retunes_only, last, saved),
        (
            true,
            Some(BridgeCommand::Audio(AudioRequest::Tune {
                node: 2,
                bands: moved.clone(),
            })),
            Rack {
                steps: vec![eq(2, moved)],
            }
        )
    );
}
