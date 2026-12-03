//! The Audio routing page: reading the daemon's rack, adding plugins from the
//! "+" on each side of a step, a step's menu and its "×", dragging steps
//! between series and parallel, the gain and branch volume sliders, and the
//! test recording. The
//! page edits a draft and asks the daemon to save each edit; the tests play
//! the daemon's part by feeding back the replies the bridge would send.
//!
//! The "+" a step shows when hovered are laid over it unseen until then, so
//! a test clicks them by name as a pointer would after hovering; a step's
//! grip, wrench, and "×" are always there.

use gpui_kit::{ScrollDelta, TestAppContext, point, px};
use limen_core::{AudioGraphView, NodeStatus, PluginEntry, PluginLibrary, TestFiles};
use plugin_graph::{Branch, PluginRef, Rack, Sidechain, Step};
use rust_i18n::t;

use super::{Daemon, Ui};
use crate::bridge::{AudioRequest, BridgeCommand, BridgeEvent, LibraryRequest};

fn view_of(rack: Rack) -> AudioGraphView {
    AudioGraphView {
        rack,
        nodes: vec![],
    }
}

fn plugin_ref(name: &str) -> PluginRef {
    PluginRef {
        path: format!("/Library/Audio/Plug-Ins/VST3/{name}.vst3"),
        class_id: "00ff".to_string(),
        name: name.to_string(),
        enabled: true,
        sidechain: Sidechain::Off,
    }
}

pub(super) fn plugin(id: u32, name: &str) -> Step {
    Step::Plugin {
        id,
        plugin: plugin_ref(name),
    }
}

fn group(id: u32, branches: Vec<Vec<Step>>) -> Step {
    Step::Parallel {
        id,
        branches: branches.into_iter().map(Branch::of).collect(),
    }
}

pub(super) fn rack(steps: Vec<Step>) -> Rack {
    Rack { steps }
}

fn entry(name: &str) -> PluginEntry {
    PluginEntry {
        path: format!("/Library/Audio/Plug-Ins/VST3/{name}.vst3"),
        class_id: "00ff".to_string(),
        name: name.to_string(),
        vendor: "Vendor".to_string(),
        category: "Fx|Dynamics".to_string(),
        effect: true,
    }
}

/// Open the page and answer what it reads as the bridge would: the rack,
/// and the plugin library its menus offer, which lists `plugins`. Returns
/// what it asked.
pub(super) fn open_with(ui: &mut Ui, rack: Rack, plugins: Vec<PluginEntry>) -> Vec<BridgeCommand> {
    ui.click("routing-page");
    let sent = ui.sent();
    ui.receive(BridgeEvent::AudioLibrary {
        id: 1,
        result: Ok(PluginLibrary {
            plugins,
            ..PluginLibrary::default()
        }),
    });
    ui.receive(BridgeEvent::AudioGraph {
        id: 1,
        result: Ok(view_of(rack)),
    });
    sent
}

/// The rack of the one `Set` among `sent`, and its id.
pub(super) fn saved(sent: Vec<BridgeCommand>) -> (u64, Rack) {
    match sent.as_slice() {
        [BridgeCommand::Audio(AudioRequest::Set { id, rack })] => (*id, rack.clone()),
        other => panic!("expected one Set, got {other:?}"),
    }
}

/// Take the one save sent, answer it as the daemon would, and return it.
pub(super) fn save_answered(ui: &mut Ui) -> Rack {
    let (id, rack) = saved(ui.sent());
    ui.receive(BridgeEvent::AudioGraph {
        id,
        result: Ok(view_of(rack.clone())),
    });
    rack
}

/// Open the menu of the "+" called `plus` and pick `item` from it.
pub(super) fn add(ui: &mut Ui, plus: &str, item: &str) -> Rack {
    ui.click(plus);
    ui.click(item);
    save_answered(ui)
}

/// Pick `item` from the menu of the step `id`.
pub(super) fn from_menu(ui: &mut Ui, id: u32, item: &str) {
    ui.click(&format!("more-{id}"));
    ui.click(&format!("{item}-{id}"));
}

/// Scroll the diagram sideways, as a user would, until `id` is in sight.
pub(super) fn into_sight(ui: &mut Ui, id: &str) {
    let shown = ui.find("routing-diagram").bounds();
    let past = (ui.find(id).bounds().right() + px(16.) - shown.right()).max(px(0.));
    ui.scroll("routing-diagram", ScrollDelta::Pixels(point(-past, px(0.))));
    assert!(
        ui.find(id).bounds().right() <= ui.find("routing-diagram").bounds().right(),
        "#{id} is still past the diagram's edge"
    );
}

/// Grab the step `id` by its grip, the one place a step is dragged from, and
/// let it go over the middle of `to`, first scrolling the diagram until `to`
/// is in sight.
fn drag(ui: &mut Ui, id: u32, to: &str) {
    into_sight(ui, to);
    let grab = ui.find(&format!("grip-{id}")).bounds().center();
    let to = ui.find(to).bounds().center();
    ui.drag(grab, to);
}

/// Grab the slider of the level `id` in its middle and let it go `fraction`
/// of the way along it, past its end when more than 1.
pub(super) fn slide(ui: &mut Ui, id: &str, fraction: f32) {
    let track = ui.find(&format!("{id}-slider")).bounds();
    let to = point(track.left() + track.size.width * fraction, track.center().y);
    ui.drag(track.center(), to);
}

/// Scroll the page to its end, where the test recording is.
pub(super) fn scroll_down(ui: &mut Ui) {
    ui.scroll(
        "routing-content",
        ScrollDelta::Pixels(point(px(0.), px(-3000.))),
    );
}

#[gpui_kit::test]
fn an_empty_rack_shows_the_microphone_wired_to_the_recognizer_and_a_way_to_start(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    let asked = open_with(&mut ui, Rack::default(), vec![]);
    let microphone = ui.find("routing-microphone").bounds();
    let recognizer = ui.find("routing-recognizer").bounds();
    let gap = ui.find("gap-main-0").bounds();
    assert_eq!(
        (
            asked.len(),
            asked.contains(&BridgeCommand::Audio(AudioRequest::Library {
                id: 1,
                request: LibraryRequest::Get
            })),
            microphone.right() <= gap.left(),
            gap.right() <= recognizer.left(),
            ui.try_find("add-start").is_some(),
        ),
        (2, true, true, true, true)
    );
}

#[gpui_kit::test]
fn the_plus_after_a_plugin_adds_the_one_picked_from_its_menu_right_after_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Gate"), plugin(3, "Comp")]),
        vec![entry("Eq")],
    );
    let added = add(&mut ui, "add-after-2", "add-item-0");
    assert_eq!(
        (added, ui.find("step-4").checked()),
        (
            rack(vec![plugin(2, "Gate"), plugin(4, "Eq"), plugin(3, "Comp")]),
            Some(true)
        )
    );
}

#[gpui_kit::test]
fn the_plus_on_each_side_and_under_a_plugin_adds_before_it_and_in_parallel_with_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![plugin(2, "Gate")]), vec![entry("Eq")]);
    let before = add(&mut ui, "add-before-2", "add-item-0");
    let beside = add(&mut ui, "add-parallel-2", "add-gain-item");
    assert_eq!(
        (before, beside),
        (
            rack(vec![plugin(3, "Eq"), plugin(2, "Gate")]),
            rack(vec![
                plugin(3, "Eq"),
                group(
                    5,
                    vec![
                        vec![plugin(2, "Gate")],
                        vec![Step::Gain {
                            id: 4,
                            name: None,
                            enabled: true,
                            db: 0.,
                        }]
                    ]
                )
            ]),
        )
    );
}

#[gpui_kit::test]
fn a_group_takes_a_new_branch_from_its_plus_and_a_dry_branch_takes_a_plugin_from_its_own(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![group(5, vec![vec![plugin(2, "Gate")], vec![]])]),
        vec![entry("Eq")],
    );
    let into_dry = add(&mut ui, "add-into-5-1", "add-item-0");
    let branch = add(&mut ui, "add-branch-5", "add-gain-item");
    assert_eq!(
        (into_dry, branch),
        (
            rack(vec![group(
                5,
                vec![vec![plugin(2, "Gate")], vec![plugin(6, "Eq")]]
            )]),
            rack(vec![group(
                5,
                vec![
                    vec![plugin(2, "Gate")],
                    vec![plugin(6, "Eq")],
                    vec![Step::Gain {
                        id: 7,
                        name: None,
                        enabled: true,
                        db: 0.,
                    }]
                ]
            )]),
        )
    );
}

#[gpui_kit::test]
fn the_add_menu_is_narrowed_by_what_is_typed_and_points_to_where_plugins_are_managed(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, Rack::default(), vec![entry("Eq"), entry("Comp")]);
    ui.click("add-start");
    let listed = [
        ui.try_find("add-item-0").is_some(),
        ui.try_find("add-item-1").is_some(),
    ];
    // The picker's search has the focus as it opens.
    ui.input("comp");
    let narrowed = [
        ui.try_find("add-item-0").is_some(),
        ui.try_find("add-item-1").is_some(),
    ];
    ui.click("manage-plugins");
    assert_eq!(
        (listed, narrowed, ui.label("current-page"), ui.sent()),
        (
            [true, true],
            [false, true],
            t!("settings.plugins").into(),
            vec![]
        )
    );
}

#[gpui_kit::test]
fn a_step_dragged_into_a_gap_moves_there_in_series(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Gate"), plugin(3, "Eq"), plugin(4, "Comp")]),
        vec![],
    );
    drag(&mut ui, 2, "gap-main-2");
    assert_eq!(
        save_answered(&mut ui),
        rack(vec![plugin(3, "Eq"), plugin(2, "Gate"), plugin(4, "Comp")])
    );
}

#[gpui_kit::test]
fn a_step_dragged_under_another_runs_in_parallel_and_dragged_out_runs_in_series_again(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Gate"), plugin(3, "Eq")]),
        vec![],
    );
    drag(&mut ui, 3, "parallel-2");
    let grouped = save_answered(&mut ui);
    let (gate, eq) = (ui.find("step-2").bounds(), ui.find("step-3").bounds());
    drag(&mut ui, 3, "gap-main-1");
    let unrolled = save_answered(&mut ui);
    assert_eq!(
        (grouped, gate.top() < eq.top(), unrolled),
        (
            rack(vec![group(
                4,
                vec![vec![plugin(2, "Gate")], vec![plugin(3, "Eq")]]
            )]),
            true,
            rack(vec![plugin(2, "Gate"), plugin(3, "Eq")]),
        )
    );
}

#[gpui_kit::test]
fn a_step_dropped_under_one_in_a_longer_branch_nests_a_group_there(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![group(
            5,
            vec![
                vec![plugin(2, "Gate"), plugin(3, "Eq")],
                vec![plugin(4, "Comp"), plugin(6, "Limiter")],
            ],
        )]),
        vec![],
    );
    drag(&mut ui, 6, "parallel-3");
    assert_eq!(
        save_answered(&mut ui),
        rack(vec![group(
            5,
            vec![
                vec![
                    plugin(2, "Gate"),
                    group(7, vec![vec![plugin(3, "Eq")], vec![plugin(6, "Limiter")]])
                ],
                vec![plugin(4, "Comp")]
            ]
        )])
    );
}

#[gpui_kit::test]
fn a_group_dropped_inside_itself_is_refused_with_a_notice(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![group(5, vec![vec![plugin(2, "Gate")], vec![]])]),
        vec![],
    );
    drag(&mut ui, 5, "parallel-2");
    assert_eq!(
        (ui.sent(), ui.label("routing-notice")),
        (vec![], t!("routing.into_itself").to_string())
    );
}

#[gpui_kit::test]
fn a_steps_menu_moves_it_and_offers_only_moves_that_go_somewhere(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![plugin(2, "Gate"), plugin(3, "Eq")]),
        vec![],
    );
    ui.click("more-2");
    let first = [
        "menu-earlier-2",
        "menu-parallel-previous-2",
        "menu-into-series-2",
        "menu-later-2",
    ]
    .map(|id| ui.try_find(id).is_some());
    ui.press("escape");
    from_menu(&mut ui, 3, "menu-parallel-previous");
    let grouped = save_answered(&mut ui);
    from_menu(&mut ui, 3, "menu-into-series");
    let back = save_answered(&mut ui);
    from_menu(&mut ui, 3, "menu-blend-dry");
    let blended = save_answered(&mut ui);
    assert_eq!(
        (first, grouped, back, blended),
        (
            [false, false, false, true],
            rack(vec![group(
                4,
                vec![vec![plugin(2, "Gate")], vec![plugin(3, "Eq")]]
            )]),
            rack(vec![plugin(2, "Gate"), plugin(3, "Eq")]),
            rack(vec![
                plugin(2, "Gate"),
                group(4, vec![vec![plugin(3, "Eq")], vec![]])
            ]),
        )
    );
}

#[gpui_kit::test]
fn a_plugins_menu_switches_it_and_opens_its_editor_and_its_cross_removes_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![plugin(2, "Comp")]), vec![]);
    from_menu(&mut ui, 2, "menu-sidechain");
    let keyed = save_answered(&mut ui);
    from_menu(&mut ui, 2, "menu-enabled");
    let off = save_answered(&mut ui);
    from_menu(&mut ui, 2, "menu-edit");
    let edit = ui.sent();
    ui.double_click("step-2");
    let opened = ui.sent();
    ui.click("remove-2");
    let open_editor = vec![BridgeCommand::Audio(AudioRequest::OpenEditor { node: 2 })];
    assert_eq!(
        (keyed, off, edit, opened, save_answered(&mut ui)),
        (
            rack(vec![Step::Plugin {
                id: 2,
                plugin: PluginRef {
                    sidechain: Sidechain::On,
                    ..plugin_ref("Comp")
                }
            }]),
            rack(vec![Step::Plugin {
                id: 2,
                plugin: PluginRef {
                    sidechain: Sidechain::On,
                    enabled: false,
                    ..plugin_ref("Comp")
                }
            }]),
            open_editor.clone(),
            open_editor,
            Rack::default(),
        )
    );
}

#[gpui_kit::test]
fn a_plugins_switch_in_its_corner_turns_it_off_and_back_on(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, rack(vec![plugin(2, "Comp")]), vec![]);
    let shown_on = ui.find("enabled-2").checked();
    ui.click("enabled-2");
    let off = save_answered(&mut ui);
    let shown_off = ui.find("enabled-2").checked();
    ui.click("enabled-2");
    assert_eq!(
        (shown_on, off, shown_off, save_answered(&mut ui)),
        (
            Some(true),
            rack(vec![Step::Plugin {
                id: 2,
                plugin: PluginRef {
                    enabled: false,
                    ..plugin_ref("Comp")
                }
            }]),
            Some(false),
            rack(vec![plugin(2, "Comp")]),
        )
    );
}

#[gpui_kit::test]
fn a_gain_is_saved_once_where_its_slider_is_let_go_and_goes_back_when_the_save_is_refused(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![Step::Gain {
            id: 2,
            name: None,
            enabled: true,
            db: 0.,
        }]),
        vec![],
    );
    // Its thumb is pressed clear of the "+" laid under the card.
    let clear =
        ui.find("gain-2-slider").bounds().bottom() <= ui.find("add-parallel-2").bounds().top();
    slide(&mut ui, "gain-2", 0.75);
    let (id, louder) = saved(ui.sent());
    let shown = ui.label("gain-2");
    ui.receive(BridgeEvent::AudioGraph {
        id,
        result: Err("a recording is using the plugins".to_string()),
    });
    assert_eq!(
        (clear, louder, shown, ui.label("gain-2")),
        (
            true,
            rack(vec![Step::Gain {
                id: 2,
                name: None,
                enabled: true,
                db: 12.,
            }]),
            "+12 dB".to_string(),
            "+0 dB".to_string()
        )
    );
}

#[gpui_kit::test]
fn a_double_click_on_a_levels_decibels_or_its_slider_puts_it_back_at_0_db(cx: &mut TestAppContext) {
    let routed = |gain: f32, volume: f32| {
        rack(vec![
            Step::Gain {
                id: 2,
                name: None,
                enabled: true,
                db: gain,
            },
            Step::Parallel {
                id: 5,
                branches: vec![
                    Branch::of(vec![plugin(3, "Gate")]),
                    Branch {
                        volume_db: volume,
                        steps: vec![],
                    },
                ],
            },
        ])
    };
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, routed(12., -18.), vec![]);
    ui.double_click("gain-2");
    let gain = save_answered(&mut ui);
    // -18 dB is the middle of a branch's range: the thumb is pressed, which
    // moves nothing until the second press.
    into_sight(&mut ui, "volume-5-1-slider");
    ui.double_click("volume-5-1-slider");
    let volume = save_answered(&mut ui);
    assert_eq!(
        (gain, volume, ui.label("volume-5-1")),
        (routed(0., -18.), routed(0., 0.), "+0 dB".to_string())
    );
}

#[gpui_kit::test]
fn a_branchs_volume_follows_its_slider_and_removing_a_branch_turns_its_group_back_into_series(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(
        &mut ui,
        rack(vec![group(5, vec![vec![plugin(2, "Gate")], vec![]])]),
        vec![],
    );
    // The "×" after the volume, past the diagram's edge.
    into_sight(&mut ui, "remove-branch-5-1");
    slide(&mut ui, "volume-5-1", 1.5);
    let louder = save_answered(&mut ui);
    let shown = ui.label("volume-5-1");
    ui.click("remove-branch-5-1");
    assert_eq!(
        (louder, shown, save_answered(&mut ui)),
        (
            rack(vec![Step::Parallel {
                id: 5,
                branches: vec![
                    Branch::of(vec![plugin(2, "Gate")]),
                    Branch {
                        volume_db: 12.,
                        steps: vec![]
                    }
                ]
            }]),
            "+12 dB".to_string(),
            rack(vec![plugin(2, "Gate")]),
        )
    );
}

#[gpui_kit::test]
fn a_plugin_the_daemon_says_failed_shows_why_on_its_card(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    ui.click("routing-page");
    ui.sent();
    ui.receive(BridgeEvent::AudioGraph {
        id: 1,
        result: Ok(AudioGraphView {
            rack: rack(vec![plugin(2, "Gate")]),
            nodes: vec![NodeStatus {
                node: 2,
                main_inputs: 1,
                sidechain_inputs: 0,
                outputs: 1,
                problem: Some("Gate: did not load".to_string()),
            }],
        }),
    });
    assert_eq!(ui.label("problem-2"), "Gate: did not load".to_string());
}

#[gpui_kit::test]
fn a_refused_save_shows_why_and_goes_back_to_what_the_daemon_has(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, Rack::default(), vec![]);
    ui.click("add-start");
    ui.click("add-gain-item");
    let (id, _) = saved(ui.sent());
    let drawn = ui.try_find("step-2").is_some();
    ui.receive(BridgeEvent::AudioGraph {
        id,
        result: Err("a recording is using the plugins".to_string()),
    });
    assert_eq!(
        (
            drawn,
            ui.label("routing-notice"),
            ui.try_find("step-2").is_none()
        ),
        (true, "a recording is using the plugins".to_string(), true)
    );
}

#[gpui_kit::test]
fn only_one_save_is_out_at_a_time_and_what_was_edited_meanwhile_follows_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, Rack::default(), vec![]);
    ui.click("add-start");
    ui.click("add-gain-item");
    let (id, first) = saved(ui.sent());
    // Edited before the daemon has answered: nothing is sent yet.
    slide(&mut ui, "gain-2", 1.5);
    let waiting = ui.sent();
    ui.receive(BridgeEvent::AudioGraph {
        id,
        result: Ok(view_of(first)),
    });
    let (_, follow) = saved(ui.sent());
    assert_eq!(
        (waiting, follow),
        (
            vec![],
            rack(vec![Step::Gain {
                id: 2,
                name: None,
                enabled: true,
                db: 24.,
            }])
        )
    );
}

#[gpui_kit::test]
fn a_routing_that_cannot_be_read_can_be_reset(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    ui.click("routing-page");
    ui.sent();
    let unreadable = "audio-graph.toml holds routing from an older version".to_string();
    ui.receive(BridgeEvent::AudioGraph {
        id: 1,
        result: Err(unreadable.clone()),
    });
    let notice = ui.label("routing-notice");
    ui.click("routing-reset");
    assert_eq!(
        (notice, save_answered(&mut ui)),
        (unreadable, Rack::default())
    );
}

#[gpui_kit::test]
fn a_test_recording_is_asked_for_and_offers_both_versions_to_play(cx: &mut TestAppContext) {
    let mut ui = Ui::connected(cx, Daemon::default());
    open_with(&mut ui, Rack::default(), vec![]);
    scroll_down(&mut ui);
    ui.click("record-test");
    let asked = ui.sent();
    let busy = ui.find("record-test").disabled();
    let before = ui.try_find("play-processed").is_some();
    ui.receive(BridgeEvent::AudioTest {
        id: 2,
        result: Ok(TestFiles {
            dry: "/tmp/dry.wav".to_string(),
            wet: "/tmp/wet.wav".to_string(),
        }),
    });
    assert_eq!(
        (
            asked,
            busy,
            before,
            ui.try_find("play-original").is_some(),
            ui.try_find("play-processed").is_some(),
            ui.find("record-test").disabled(),
        ),
        (
            vec![BridgeCommand::Audio(AudioRequest::Test {
                id: 2,
                seconds: 5
            })],
            Some(true),
            false,
            true,
            true,
            None,
        )
    );
}
