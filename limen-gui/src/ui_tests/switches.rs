//! The on/off switch of a plugin, an equalizer, and a gain, at the end of
//! the line under its card's name, under the "×": switched off, each passes
//! its signal on untouched, and an equalizer that is off is not retuned while
//! its band is dragged.

use gpui_kit::{TestAppContext, point, px};
use parametric_eq::{Band, starting_bands};
use plugin_graph::Step;

use super::eq::{eq, presets_read};
use super::routing::{from_menu, open_with, plugin, rack, save_answered, saved};
use super::{Daemon, Ui};

/// A gain, 4, at -3 dB, switched on.
fn gain() -> Step {
    Step::Gain {
        id: 4,
        name: None,
        enabled: true,
        db: -3.,
    }
}

/// Equalizer 2, switched off, its bands `bands`.
fn off(bands: Vec<Band>) -> Step {
    Step::Eq {
        id: 2,
        name: None,
        enabled: false,
        bands,
    }
}

#[gpui_kit::test]
fn a_plugins_an_eqs_and_a_gains_switch_sit_under_the_remove_button_at_the_end_of_the_second_line(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Comp"), eq(3, starting_bands()), gain()]),
        vec![],
    );
    let placed = |ui: &mut Ui, id: u32| {
        let switch = ui.find(&format!("enabled-{id}")).bounds();
        let remove = ui.find(&format!("remove-{id}")).bounds();
        let card = ui.find(&format!("step-{id}")).bounds();
        (
            // Below the "×", reaching under it,
            switch.top() >= remove.bottom(),
            switch.left() < remove.right() && remove.left() < switch.right(),
            // clear of the "+" on the card's right edge,
            card.right() - switch.right() >= px(12.),
            // and within the card.
            switch.bottom() <= card.bottom(),
        )
    };
    assert_eq!(
        [placed(&mut ui, 2), placed(&mut ui, 3), placed(&mut ui, 4)],
        [(true, true, true, true); 3]
    );
}

#[gpui_kit::test]
fn an_eqs_switch_and_its_wrenchs_enabled_turn_it_off_and_back_on(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    let shown_on = ui.find("enabled-2").checked();
    ui.click("enabled-2");
    let turned_off = save_answered(&mut ui);
    let shown_off = ui.find("enabled-2").checked();
    from_menu(&mut ui, 2, "menu-enabled");
    assert_eq!(
        (shown_on, turned_off, shown_off, save_answered(&mut ui)),
        (
            Some(true),
            rack(vec![off(starting_bands())]),
            Some(false),
            rack(vec![eq(2, starting_bands())])
        )
    );
}

#[gpui_kit::test]
fn an_eq_that_is_off_is_not_retuned_as_its_band_is_dragged_but_is_saved_where_it_is_let_go(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![off(starting_bands())]), vec![]);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let curve = ui.find("eq-2-curve").bounds();
    let from = ui.find("eq-2-point-1").bounds().center();
    // Halfway along is 632 Hz; a quarter of the way down, +12 dB.
    let to = point(
        curve.left() + curve.size.width * 0.5,
        curve.top() + curve.size.height * 0.25,
    );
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
        (Vec::new(), None, rack(vec![off(moved)]))
    );
}

#[gpui_kit::test]
fn a_gains_switch_and_its_wrenchs_enabled_turn_it_off_and_back_on(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![gain()]), vec![]);
    let shown_on = ui.find("enabled-4").checked();
    ui.click("enabled-4");
    let turned_off = save_answered(&mut ui);
    let shown_off = ui.find("enabled-4").checked();
    from_menu(&mut ui, 4, "menu-enabled");
    assert_eq!(
        (shown_on, turned_off, shown_off, save_answered(&mut ui)),
        (
            Some(true),
            rack(vec![Step::Gain {
                id: 4,
                name: None,
                enabled: false,
                db: -3.,
            }]),
            Some(false),
            rack(vec![gain()])
        )
    );
}
