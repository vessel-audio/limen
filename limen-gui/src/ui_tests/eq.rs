//! The equalizer on the Audio routing page: added from a "+" like any step,
//! and edited in a window of its own, opened as a plugin's editor is, or in a
//! panel floating over the page, opened from its card's button, one for each
//! equalizer, by
//! dragging its bands' points across its curve and by the picked band's
//! shape, switch, and sliders, and from its presets. As with a gain, each
//! edit is saved once, where it is let go. An editor reads the presets as it
//! opens, which the tests answer as the bridge would.

use gpui_kit::{AnyWindowHandle, TestAppContext, point, px};
use parametric_eq::{Band, Preset, Shape, starting_bands};
use plugin_graph::{PluginRef, Rack, Step};

use super::routing::{
    add, from_menu, into_sight, open_with, plugin, rack, save_answered, saved, slide,
};
use super::{Daemon, Ui};
use crate::bridge::{AudioRequest, BridgeCommand, BridgeEvent, PresetRequest};

pub(super) fn eq(id: u32, bands: Vec<Band>) -> Step {
    Step::Eq {
        id,
        name: None,
        enabled: true,
        bands,
    }
}

/// A gain, 4, at -3 dB, named `name`.
fn gain(name: Option<&str>) -> Step {
    Step::Gain {
        id: 4,
        name: name.map(str::to_string),
        enabled: true,
        db: -3.,
    }
}

/// A rack of one equalizer, 2, whose band `index` is `band` and whose other
/// bands are as a new one's.
fn with_band(index: usize, band: Band) -> Rack {
    let mut bands = starting_bands();
    bands[index] = band;
    rack(vec![eq(2, bands)])
}

/// Answer the read of the presets an editor asks for as it opens, as the
/// bridge would, with `saved`.
pub(super) fn presets_read(ui: &mut Ui, saved: Vec<Preset>) {
    let sent = ui.sent();
    match sent.as_slice() {
        [
            BridgeCommand::Audio(AudioRequest::Presets {
                id,
                request: PresetRequest::List,
            }),
        ] => ui.receive(BridgeEvent::AudioPresets {
            id: *id,
            result: Ok(saved),
        }),
        other => panic!("expected the presets to be read, got {other:?}"),
    }
}

/// The one window open besides the control panel's.
fn other(ui: &mut Ui) -> AnyWindowHandle {
    match ui.others().as_slice() {
        [window] => *window,
        other => panic!("expected one window besides the control panel, got {other:?}"),
    }
}

/// Open the page on a rack of one flat equalizer, 2, open it with a double
/// click on its card, and turn to its window.
pub(super) fn editing(ui: &mut Ui) {
    open_with(ui, rack(vec![eq(2, starting_bands())]), vec![]);
    ui.double_click("step-2");
    presets_read(ui, vec![]);
    let window = other(ui);
    ui.turn_to(window);
}

#[gpui_kit::test]
fn an_eq_from_the_plus_starts_flat_and_a_double_click_opens_it_in_a_window_of_its_own(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![plugin(2, "Gate")]), vec![]);
    let added = add(&mut ui, "add-after-2", "add-eq-item");
    // Added, it opens nothing, as a plugin does not; nor is it edited on the
    // page.
    let (closed, on_page) = (ui.others().is_empty(), ui.try_find("eq-3-curve").is_some());
    ui.double_click("step-3");
    let window = other(&mut ui);
    ui.turn_to(window);
    let points = (0..starting_bands().len())
        .map(|band| ui.try_find(&format!("eq-3-point-{band}")).is_some())
        .collect::<Vec<_>>();
    assert_eq!(
        (
            added,
            closed,
            on_page,
            points,
            ui.label("band-3-0-frequency")
        ),
        (
            rack(vec![plugin(2, "Gate"), eq(3, starting_bands())]),
            true,
            false,
            vec![true; 8],
            "100 Hz".to_string()
        )
    );
}

#[gpui_kit::test]
fn an_eqs_window_opened_again_comes_forward_and_closes_when_the_eq_is_removed(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    ui.double_click("step-2");
    presets_read(&mut ui, vec![]);
    let opened = other(&mut ui);
    // Its wrench's "Edit" opens the same window, as a second double click
    // would.
    ui.click("more-2");
    ui.click("menu-edit-2");
    presets_read(&mut ui, vec![]);
    let again = ui.others();
    ui.click("remove-2");
    let removed = save_answered(&mut ui);
    assert_eq!(
        (again, removed, ui.others()),
        (vec![opened], rack(vec![]), vec![])
    );
}

#[gpui_kit::test]
fn a_bands_point_dragged_across_the_curve_sets_its_frequency_and_gain_in_one_save_whatever_page_the_panel_shows(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    editing(&mut ui);
    // The control panel turned to another page, as it may be while the
    // window is open.
    let panel = other(&mut ui);
    let window = ui.turn_to(panel);
    ui.click("shortcuts-page");
    ui.turn_to(window);
    let curve = ui.find("eq-2-curve").bounds();
    let from = ui.find("eq-2-point-1").bounds().center();
    // Halfway along is 20 Hz × 1000^½, 632 Hz; a quarter of the way down,
    // half of the +24 dB at the top.
    let to = point(
        curve.left() + curve.size.width * 0.5,
        curve.top() + curve.size.height * 0.25,
    );
    ui.drag(from, to);
    let (_, moved) = saved(ui.sent());
    assert_eq!(
        (
            moved,
            ui.label("band-2-1-frequency"),
            ui.label("band-2-1-gain")
        ),
        (
            with_band(
                1,
                Band {
                    frequency: 632.,
                    gain_db: 12.,
                    ..starting_bands()[1]
                }
            ),
            "632 Hz".to_string(),
            "+12.0 dB".to_string()
        )
    );
}

#[gpui_kit::test]
fn the_picked_bands_shape_switch_and_q_are_each_saved_and_a_notch_has_no_gain(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    editing(&mut ui);
    ui.click("eq-2-band-2");
    ui.click("eq-2-shape");
    ui.click("eq-2-shape-notch");
    let notched = save_answered(&mut ui);
    let gain_gone = ui.try_find("band-2-2-gain-slider").is_none();
    ui.click("eq-2-band-2-on");
    let off = save_answered(&mut ui);
    // Past the end of its track: as narrow as a band goes.
    slide(&mut ui, "band-2-2-q", 1.5);
    let narrow = save_answered(&mut ui);
    let notch = Band {
        shape: Shape::Notch,
        ..starting_bands()[2]
    };
    let silenced = Band {
        enabled: false,
        ..notch
    };
    assert_eq!(
        (notched, gain_gone, off, narrow),
        (
            with_band(2, notch),
            true,
            with_band(2, silenced),
            with_band(2, Band { q: 18., ..silenced })
        )
    );
}

#[gpui_kit::test]
fn an_eqs_card_button_edits_it_in_a_panel_moved_by_its_header_that_keeps_clicks_from_the_page_and_saves_a_point_once(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    ui.click("step-2");
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let alone = ui.others().is_empty();
    let lit = ui.find("edit-here-2").checked();
    let before = ui.find("eq-2-panel").bounds().origin;
    let grab = ui.find("eq-2-panel-header").bounds().center();
    ui.drag(grab, point(grab.x - px(100.), grab.y - px(60.)));
    let moved = ui.find("eq-2-panel").bounds().origin - before;
    let unsaved = ui.sent().is_empty();
    // Moved over the diagram, a click on it does not reach the diagram,
    // which would let go of the selected step.
    let over = ui
        .find("routing-diagram")
        .bounds()
        .contains(&ui.find("eq-2-panel-header").bounds().center());
    ui.click("eq-2-panel-header");
    let kept = (over, ui.find("step-2").checked());
    // Band 6, which starts off: moved, it is turned on in the same save.
    let curve = ui.find("eq-2-curve").bounds();
    let from = ui.find("eq-2-point-5").bounds().center();
    ui.drag(
        from,
        point(
            curve.left() + curve.size.width * 0.5,
            curve.top() + curve.size.height * 0.25,
        ),
    );
    let (_, edited) = saved(ui.sent());
    ui.click("eq-2-panel-close");
    assert_eq!(
        (
            alone,
            lit,
            moved,
            unsaved,
            kept,
            edited,
            ui.try_find("eq-2-panel").is_some(),
            ui.find("edit-here-2").checked()
        ),
        (
            true,
            Some(true),
            point(px(-100.), px(-60.)),
            true,
            (true, Some(true)),
            with_band(
                5,
                Band {
                    frequency: 632.,
                    gain_db: 12.,
                    enabled: true,
                    ..starting_bands()[5]
                }
            ),
            false,
            Some(false)
        )
    );
}

#[gpui_kit::test]
fn eqs_in_panels_at_once_open_along_the_bottom_and_only_the_selected_ones_card_and_panel_are_lit(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![eq(2, starting_bands()), eq(3, starting_bands())]),
        vec![],
    );
    // For each equalizer: whether its panel is lit, whether its card is
    // selected, and whether its card's button is pressed.
    let shown = |ui: &mut Ui| {
        [2, 3].map(|id| {
            (
                ui.try_find(&format!("eq-{id}-panel"))
                    .and_then(|panel| panel.selected()),
                ui.find(&format!("step-{id}")).checked(),
                ui.find(&format!("edit-here-{id}")).checked(),
            )
        })
    };
    // A card's button opens its panel and selects it.
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    ui.click("edit-here-3");
    presets_read(&mut ui, vec![]);
    // The control panel is too narrow for two side by side: the second
    // opens a step to the left of the first, no higher.
    let apart = ui.find("eq-2-panel").bounds().origin - ui.find("eq-3-panel").bounds().origin;
    let opened = shown(&mut ui);
    // Selecting a card brings its panel in front, lit: here by its name,
    // above the panels.
    ui.click("name-2");
    let picked = shown(&mut ui);
    // In front: the middle of the other is under it, and a press there
    // reaches it.
    ui.click("eq-3-panel");
    let on_top = shown(&mut ui);
    // So does pressing a panel anywhere: here its grip, which the other
    // leaves in sight.
    ui.click("eq-3-panel-grip");
    let pressed = shown(&mut ui);
    // Where they overlap, a press reaches only the one in front: the middle
    // of the one behind is under it.
    ui.click("eq-2-panel");
    let covered = shown(&mut ui);
    // And its card's button, its panel open already.
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let raised = shown(&mut ui);
    // Its panel closed, its card stays selected, and no panel is lit.
    ui.click("eq-2-panel-close");
    let closed = shown(&mut ui);
    let (lit, open) = (
        (Some(true), Some(true), Some(true)),
        (Some(false), Some(false), Some(true)),
    );
    assert_eq!(
        (
            apart, opened, picked, on_top, pressed, covered, raised, closed
        ),
        (
            point(px(36.), px(0.)),
            [open, lit],
            [lit, open],
            [lit, open],
            [open, lit],
            [open, lit],
            [lit, open],
            [(None, Some(true), Some(false)), open]
        )
    );
}

#[gpui_kit::test]
fn a_panel_keeps_its_place_until_dragged_alone_and_a_closed_ones_place_is_free_again(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![eq(2, starting_bands()), eq(3, starting_bands())]),
        vec![],
    );
    let at = |ui: &mut Ui, id: u32| ui.find(&format!("eq-{id}-panel")).bounds().origin;
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let first = at(&mut ui, 2);
    // Pressed without moving, it keeps its place, which the next opened
    // does not take.
    ui.click("eq-2-panel-grip");
    ui.click("edit-here-3");
    presets_read(&mut ui, vec![]);
    let apart = first - at(&mut ui, 3);
    // Closed, its place is the next one opened's: here its own again.
    ui.click("eq-2-panel-close");
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let back = at(&mut ui, 2) == first;
    // Dragged, only it moves.
    let other = at(&mut ui, 3);
    let grab = ui.find("eq-2-panel-header").bounds().center();
    ui.drag(grab, point(grab.x - px(100.), grab.y));
    let dragged = (at(&mut ui, 2) - first, at(&mut ui, 3) == other);
    assert_eq!(
        (apart, back, dragged),
        (
            point(px(36.), px(0.)),
            true,
            (point(px(-100.), px(0.)), true)
        )
    );
}

#[gpui_kit::test]
fn an_eq_is_edited_in_the_panel_or_its_window_never_both_and_its_panel_closes_when_it_is_removed(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![eq(2, starting_bands())]), vec![]);
    // How many windows it has, and whether the panel is open.
    let where_ = |ui: &mut Ui| (ui.others().len(), ui.try_find("eq-2-panel").is_some());
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    ui.click("eq-2-panel-out");
    presets_read(&mut ui, vec![]);
    let out = where_(&mut ui);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let back = where_(&mut ui);
    // Its wrench's "Edit", as a double click, takes it out of the panel.
    ui.click("more-2");
    ui.click("menu-edit-2");
    presets_read(&mut ui, vec![]);
    let edited = where_(&mut ui);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    ui.click("remove-2");
    let removed = save_answered(&mut ui);
    assert_eq!(
        (out, back, edited, removed, where_(&mut ui)),
        ((1, false), (0, true), (1, false), rack(vec![]), (0, false))
    );
}

/// A preset named `name`: a new equalizer's bands, band `index` raised by
/// `gain_db`.
fn raised(name: &str, index: usize, gain_db: f32) -> Preset {
    let mut bands = starting_bands();
    bands[index].gain_db = gain_db;
    Preset {
        name: name.to_string(),
        bands,
    }
}

/// The preset the one request among `sent` saves, and the request's id.
fn preset_saved(sent: Vec<BridgeCommand>) -> (u64, Preset) {
    match sent.as_slice() {
        [
            BridgeCommand::Audio(AudioRequest::Presets {
                id,
                request: PresetRequest::Save(preset),
            }),
        ] => (*id, preset.clone()),
        other => panic!("expected a preset saved, got {other:?}"),
    }
}

#[gpui_kit::test]
fn a_preset_is_saved_under_a_typed_name_loaded_from_the_menu_and_new_starts_the_eq_blank(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    let warm = raised("Warm", 0, 6.);
    open_with(&mut ui, rack(vec![eq(2, warm.bands.clone())]), vec![]);
    ui.click("edit-here-2");
    presets_read(&mut ui, vec![]);
    let nothing_to_load = ui.find("eq-2-load").disabled();
    ui.click("eq-2-save");
    ui.retype("eq-preset-name", " Warm ");
    ui.press("enter");
    let (id, asked) = preset_saved(ui.sent());
    let bright = raised("Bright", 3, 4.);
    ui.receive(BridgeEvent::AudioPresets {
        id,
        result: Ok(vec![bright.clone(), warm.clone()]),
    });
    // A name already saved is replaced, which its button says.
    ui.click("eq-2-save");
    ui.retype("eq-preset-name", "Warm");
    let replacing = ui.label("eq-preset-confirm");
    ui.press("escape");
    ui.click("eq-2-new");
    let blank = save_answered(&mut ui);
    ui.click("eq-2-new");
    let still_blank = ui.sent().is_empty();
    ui.click("eq-2-load");
    ui.click("eq-2-preset-0");
    let loaded = save_answered(&mut ui);
    assert_eq!(
        (
            nothing_to_load,
            asked,
            replacing,
            blank,
            still_blank,
            loaded
        ),
        (
            Some(true),
            warm,
            rust_i18n::t!("routing.preset_replace").to_string(),
            rack(vec![eq(2, starting_bands())]),
            true,
            rack(vec![eq(2, bright.bands)])
        )
    );
}

#[gpui_kit::test]
fn a_preset_is_named_and_saved_in_an_eqs_own_window(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    editing(&mut ui);
    ui.click("eq-2-save");
    ui.retype("eq-preset-name", "Air");
    ui.press("enter");
    let (_, asked) = preset_saved(ui.sent());
    assert_eq!(
        asked,
        Preset {
            name: "Air".to_string(),
            bands: starting_bands(),
        }
    );
}

#[gpui_kit::test]
fn a_plugin_an_eq_and_a_gain_renamed_from_their_wrench_go_by_their_new_names(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Comp"), eq(3, starting_bands()), gain(None)]),
        vec![],
    );
    from_menu(&mut ui, 2, "menu-rename");
    ui.retype("rename-2", "Vocal comp");
    ui.press("enter");
    let plugin_renamed = save_answered(&mut ui);
    from_menu(&mut ui, 3, "menu-rename");
    ui.retype("rename-3", "Air");
    ui.press("enter");
    let eq_renamed = save_answered(&mut ui);
    // The third card is past the diagram's edge.
    into_sight(&mut ui, "more-4");
    from_menu(&mut ui, 4, "menu-rename");
    ui.retype("rename-4", "Level");
    ui.press("enter");
    let gain_renamed = save_answered(&mut ui);
    ui.click("edit-here-3");
    presets_read(&mut ui, vec![]);
    let named = Step::Eq {
        id: 3,
        name: Some("Air".to_string()),
        enabled: true,
        bands: starting_bands(),
    };
    // Only its name changes; it is the same plugin, at the same path.
    let comp = match plugin(2, "Comp") {
        Step::Plugin { id, plugin } => Step::Plugin {
            id,
            plugin: PluginRef {
                name: "Vocal comp".to_string(),
                ..plugin
            },
        },
        other => other,
    };
    // A gain's card says its level after its name.
    assert_eq!(
        (
            plugin_renamed,
            eq_renamed,
            gain_renamed,
            ui.label("step-3"),
            ui.label("eq-3-panel"),
            ui.label("step-4")
        ),
        (
            rack(vec![comp.clone(), eq(3, starting_bands()), gain(None)]),
            rack(vec![comp.clone(), named.clone(), gain(None)]),
            rack(vec![comp, named, gain(Some("Level"))]),
            "Air".to_string(),
            "Air".to_string(),
            "Level -3 dB".to_string()
        )
    );
}

#[gpui_kit::test]
fn a_double_click_on_a_cards_name_renames_it_rather_than_opening_it(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Comp"), eq(3, starting_bands()), gain(None)]),
        vec![],
    );
    ui.double_click("name-3");
    // Its name is selected, so typing replaces it.
    ui.input("Air");
    // Another's name double-clicked keeps what was typed, as leaving the
    // field does.
    ui.double_click("name-2");
    let eq_renamed = save_answered(&mut ui);
    ui.input("Vocal comp");
    ui.press("enter");
    let plugin_renamed = save_answered(&mut ui);
    // The third card is past the diagram's edge. A gain's field starts from
    // its name alone, not its level: kept as it is, nothing is saved.
    into_sight(&mut ui, "name-4");
    ui.double_click("name-4");
    ui.press("enter");
    let gain_kept = ui.sent().is_empty();
    ui.double_click("name-4");
    ui.input("Level");
    ui.press("enter");
    let gain_renamed = save_answered(&mut ui);
    let named = Step::Eq {
        id: 3,
        name: Some("Air".to_string()),
        enabled: true,
        bands: starting_bands(),
    };
    let comp = match plugin(2, "Comp") {
        Step::Plugin { id, plugin } => Step::Plugin {
            id,
            plugin: PluginRef {
                name: "Vocal comp".to_string(),
                ..plugin
            },
        },
        other => other,
    };
    assert_eq!(
        (
            gain_kept,
            eq_renamed,
            plugin_renamed,
            gain_renamed,
            ui.others().is_empty()
        ),
        (
            true,
            rack(vec![plugin(2, "Comp"), named.clone(), gain(None)]),
            rack(vec![comp.clone(), named.clone(), gain(None)]),
            rack(vec![comp, named, gain(Some("Level"))]),
            true
        )
    );
}
