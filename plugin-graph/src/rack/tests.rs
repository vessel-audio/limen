use std::collections::HashMap;

use parametric_eq::{Band, Shape, response_db, starting_bands};

use super::{Branch, ChainRef, EditError, Place, Rack, RackError, Step, StepId};
use crate::delay::DelayLine;
use crate::{
    CompiledGraph, GraphConfig, GraphSpec, PluginRef, PortLayout, ProcessError, Processor,
    Sidechain,
};

const BLOCK: usize = 4;
const RAMP: [f32; 8] = [1., 2., 3., 4., 5., 6., 7., 8.];

fn plugin(id: StepId) -> Step {
    Step::Plugin {
        id,
        plugin: PluginRef {
            path: format!("/plugins/{id}.vst3"),
            class_id: String::new(),
            name: format!("P{id}"),
            enabled: true,
            sidechain: Sidechain::Off,
        },
    }
}

fn keyed(id: StepId) -> Step {
    match plugin(id) {
        Step::Plugin { id, plugin } => Step::Plugin {
            id,
            plugin: PluginRef {
                sidechain: Sidechain::On,
                ..plugin
            },
        },
        other => other,
    }
}

fn group(id: StepId, branches: Vec<Vec<Step>>) -> Step {
    Step::Parallel {
        id,
        branches: branches.into_iter().map(Branch::of).collect(),
    }
}

fn rack(steps: Vec<Step>) -> Rack {
    Rack { steps }
}

/// Scales its main input, after `delay` frames, and multiplies in its
/// side-chain when it has one; it sums a main input of several channels.
struct Fake {
    scale: f32,
    layout: PortLayout,
    line: DelayLine,
    delay: usize,
}

impl Fake {
    fn scaling(scale: f32) -> Box<dyn Processor> {
        Self::with(scale, 1, 0, 1, 0)
    }

    fn with(
        scale: f32,
        main_inputs: usize,
        sidechain_inputs: usize,
        outputs: usize,
        delay: usize,
    ) -> Box<dyn Processor> {
        Box::new(Self {
            scale,
            layout: PortLayout {
                main_inputs,
                sidechain_inputs,
                outputs,
            },
            line: DelayLine::new(delay),
            delay,
        })
    }
}

impl Processor for Fake {
    fn layout(&self) -> PortLayout {
        self.layout
    }

    fn latency(&self) -> usize {
        self.delay
    }

    fn process(
        &mut self,
        frames: usize,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), ProcessError> {
        let mut main = vec![0.; frames];
        input
            .chunks_exact(frames)
            .take(self.layout.main_inputs)
            .for_each(|channel| {
                main.iter_mut()
                    .zip(channel)
                    .for_each(|(sum, sample)| *sum += sample)
            });
        let key = input.chunks_exact(frames).nth(self.layout.main_inputs);
        let mut delayed = vec![0.; frames];
        self.line.add_into(&main, &mut delayed);
        for (index, out) in output.iter_mut().take(frames).enumerate() {
            *out = delayed[index] * self.scale * key.map_or(1., |key| key[index]);
        }
        Ok(())
    }
}

/// The ramp through `rack`, with these processors for its plugins.
fn run(rack: &Rack, processors: Vec<(StepId, Box<dyn Processor>)>) -> (Vec<f32>, usize) {
    let layouts = processors
        .iter()
        .map(|(id, processor)| (*id, processor.layout()))
        .collect::<HashMap<_, _>>();
    let spec = rack.to_graph(&|id| layouts[&id]);
    let mut graph = CompiledGraph::compile(
        &spec,
        GraphConfig {
            input_channels: 1,
            output_channels: 1,
            block: BLOCK,
            sample_rate: 48_000,
        },
        processors.into_iter().collect(),
    )
    .unwrap();
    let out = RAMP
        .chunks(BLOCK)
        .flat_map(|chunk| {
            let mut output = vec![0.; BLOCK];
            graph.process(chunk, &mut output).unwrap();
            output
        })
        .collect::<Vec<_>>();
    (out, graph.latency())
}

fn scaled(factor: f32) -> Vec<f32> {
    RAMP.iter().map(|sample| sample * factor).collect()
}

fn close(actual: &[f32], expected: &[f32]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() < 1e-4)
}

#[test]
fn an_empty_rack_is_the_graph_that_changes_nothing() {
    let spec = Rack::default().to_graph(&|_| unreachable!());
    assert_eq!(
        (spec.is_passthrough(), spec.edges),
        (true, GraphSpec::passthrough().edges)
    );
}

#[test]
fn steps_in_series_run_one_after_another() {
    let (out, _) = run(
        &rack(vec![
            plugin(2),
            Step::Gain {
                id: 3,
                name: None,
                enabled: true,
                db: 0.,
            },
            plugin(4),
        ]),
        vec![(2, Fake::scaling(2.)), (4, Fake::scaling(3.))],
    );
    assert!(close(&out, &scaled(6.)), "{out:?}");
}

#[test]
fn parallel_branches_are_averaged_each_at_its_own_volume() {
    let even = rack(vec![group(5, vec![vec![plugin(2)], vec![plugin(3)]])]);
    let mut louder = even.clone();
    louder.set_volume(5, 0, 20. * 2f32.log10()).unwrap();
    let processors = || vec![(2, Fake::scaling(2.)), (3, Fake::scaling(4.))];
    let (even, _) = run(&even, processors());
    let (louder, _) = run(&louder, processors());
    // (2 + 4) / 2, then (2·2 + 4) / 2.
    assert_eq!(
        (close(&even, &scaled(3.)), close(&louder, &scaled(4.))),
        (true, true),
        "{even:?} {louder:?}"
    );
}

#[test]
fn a_dry_branch_and_nested_groups_mix_as_they_read() {
    // ((P2 → (P3 ∥ dry)) ∥ dry): inner (3 + 1) / 2 after ×2 is 4, outer
    // (4 + 1) / 2 is 2.5.
    let nested = rack(vec![group(
        9,
        vec![
            vec![plugin(2), group(8, vec![vec![plugin(3)], vec![]])],
            vec![],
        ],
    )]);
    let (out, _) = run(
        &nested,
        vec![(2, Fake::scaling(2.)), (3, Fake::scaling(3.))],
    );
    assert!(close(&out, &scaled(2.5)), "{out:?}");
}

#[test]
fn a_branch_beside_a_slower_one_is_delayed_to_match() {
    let blend = rack(vec![group(5, vec![vec![plugin(2)], vec![]])]);
    let (out, latency) = run(&blend, vec![(2, Fake::with(1., 1, 0, 1, 2))]);
    assert_eq!(
        (close(&out, &[0., 0., 1., 2., 3., 4., 5., 6.]), latency),
        (true, 2),
        "{out:?}"
    );
}

#[test]
fn a_keyed_plugin_hears_the_input_on_its_sidechain() {
    // P2 doubles; P3 multiplies what reaches it by the input: 2x · x.
    let (out, _) = run(
        &rack(vec![plugin(2), keyed(3)]),
        vec![(2, Fake::scaling(2.)), (3, Fake::with(1., 1, 1, 1, 0))],
    );
    let expected = RAMP.iter().map(|x| 2. * x * x).collect::<Vec<_>>();
    assert!(close(&out, &expected), "{out:?}");
}

#[test]
fn a_plugin_of_two_input_channels_gets_the_signal_on_both_and_one_that_only_listens_passes_it_on() {
    let (out, _) = run(
        &rack(vec![plugin(2), plugin(3)]),
        vec![
            (2, Fake::with(1., 2, 0, 1, 0)),
            (3, Fake::with(1., 1, 0, 0, 0)),
        ],
    );
    assert!(close(&out, &scaled(2.)), "{out:?}");
}

#[test]
fn a_rack_with_repeated_reserved_or_lone_steps_is_refused() {
    let lone = Step::Parallel {
        id: 5,
        branches: vec![Branch::of(vec![plugin(2)])],
    };
    assert_eq!(
        [
            rack(vec![plugin(2), plugin(2)]).validate(),
            rack(vec![plugin(1)]).validate(),
            rack(vec![lone]).validate(),
            rack(vec![Step::Gain {
                id: 2,
                name: None,
                enabled: true,
                db: f32::NAN
            }])
            .validate(),
            rack(vec![Step::Eq {
                id: 3,
                name: None,
                enabled: true,
                bands: vec![Band {
                    q: 0.,
                    ..starting_bands()[0]
                }],
            }])
            .validate(),
            rack(vec![group(5, vec![vec![plugin(2)], vec![]])]).validate(),
        ],
        [
            Err(RackError::DuplicateStep(2)),
            Err(RackError::ReservedId(1)),
            Err(RackError::LoneBranch(5)),
            Err(RackError::NotFinite(2)),
            Err(RackError::InvalidBand(3)),
            Ok(()),
        ]
    );
}

#[test]
fn a_step_moved_beside_another_forms_a_group_that_dissolves_when_it_leaves() {
    let mut edited = rack(vec![plugin(2), plugin(3)]);
    edited.move_step(3, Place::ParallelWith(2)).unwrap();
    let grouped = edited.clone();
    edited
        .move_step(
            3,
            Place::Series {
                chain: ChainRef::Main,
                index: 1,
            },
        )
        .unwrap();
    assert_eq!(
        (grouped, edited),
        (
            rack(vec![group(4, vec![vec![plugin(2)], vec![plugin(3)]])]),
            rack(vec![plugin(2), plugin(3)]),
        )
    );
}

#[test]
fn a_step_beside_one_alone_in_a_branch_becomes_a_branch_next_to_it() {
    let mut edited = rack(vec![group(5, vec![vec![plugin(2)], vec![plugin(3)]])]);
    edited.insert(plugin(4), Place::ParallelWith(2)).unwrap();
    // Moving the last branch's step beside the first: its old branch,
    // pushed along by the new one, is the one that goes.
    let mut moved = edited.clone();
    moved.move_step(3, Place::ParallelWith(2)).unwrap();
    assert_eq!(
        (edited, moved),
        (
            rack(vec![group(
                5,
                vec![vec![plugin(2)], vec![plugin(4)], vec![plugin(3)]]
            )]),
            rack(vec![group(
                5,
                vec![vec![plugin(2)], vec![plugin(3)], vec![plugin(4)]]
            )]),
        )
    );
}

#[test]
fn a_step_beside_one_in_a_longer_branch_nests_a_group() {
    let mut edited = rack(vec![group(
        5,
        vec![vec![plugin(2), plugin(3)], vec![plugin(4)]],
    )]);
    edited.insert(plugin(6), Place::ParallelWith(3)).unwrap();
    assert_eq!(
        edited,
        rack(vec![group(
            5,
            vec![
                vec![plugin(2), group(7, vec![vec![plugin(3)], vec![plugin(6)]])],
                vec![plugin(4)]
            ]
        )])
    );
}

#[test]
fn a_move_within_its_own_series_or_onto_itself_lands_where_it_was_aimed() {
    let original = rack(vec![plugin(2), plugin(3), plugin(4)]);
    let moved = |place| {
        let mut edited = original.clone();
        edited.move_step(2, place).map(|()| edited)
    };
    let series = |index| Place::Series {
        chain: ChainRef::Main,
        index,
    };
    assert_eq!(
        [
            moved(series(3)),
            moved(series(2)),
            moved(series(0)),
            moved(series(1))
        ],
        [
            Ok(rack(vec![plugin(3), plugin(4), plugin(2)])),
            Ok(rack(vec![plugin(3), plugin(2), plugin(4)])),
            Ok(original.clone()),
            Ok(original.clone()),
        ]
    );
}

#[test]
fn a_group_cannot_go_inside_itself() {
    let mut nested = rack(vec![group(
        5,
        vec![
            vec![plugin(2), group(8, vec![vec![plugin(3)], vec![]])],
            vec![],
        ],
    )]);
    let before = nested.clone();
    assert_eq!(
        (
            nested.move_step(5, Place::ParallelWith(3)),
            nested.move_step(5, Place::NewBranch(8)),
            nested.move_step(
                5,
                Place::Series {
                    chain: ChainRef::Branch {
                        group: 5,
                        branch: 1
                    },
                    index: 0
                }
            ),
            nested == before,
        ),
        (
            Err(EditError::IntoItself),
            Err(EditError::IntoItself),
            Err(EditError::IntoItself),
            true
        )
    );
}

#[test]
fn removing_a_branchs_last_step_takes_the_branch_and_a_lone_branch_turns_back_into_series() {
    let mut edited = rack(vec![group(
        5,
        vec![vec![plugin(2)], vec![plugin(3), plugin(4)]],
    )]);
    edited.remove(2).unwrap();
    let mut blended = rack(vec![plugin(2)]);
    blended.blend_with_dry(2).unwrap();
    let with_dry = blended.clone();
    blended.remove_branch(3, 1).unwrap();
    assert_eq!(
        (edited, with_dry, blended),
        (
            rack(vec![plugin(3), plugin(4)]),
            rack(vec![group(3, vec![vec![plugin(2)], vec![]])]),
            rack(vec![plugin(2)]),
        )
    );
}

#[test]
fn the_toolbar_places_step_through_series_and_groups() {
    let arranged = rack(vec![
        plugin(2),
        group(5, vec![vec![plugin(3), plugin(4)], vec![plugin(6)]]),
        plugin(7),
    ]);
    let main = |index| Place::Series {
        chain: ChainRef::Main,
        index,
    };
    let branch = |index| Place::Series {
        chain: ChainRef::Branch {
            group: 5,
            branch: 0,
        },
        index,
    };
    assert_eq!(
        (
            [2, 3, 4, 7].map(|id| arranged.earlier(id)),
            [2, 3, 4, 7].map(|id| arranged.later(id)),
            [2, 4, 7].map(|id| arranged.parallel_with_previous(id)),
            [2, 4].map(|id| arranged.out_of_group(id)),
        ),
        (
            [None, Some(main(1)), Some(branch(0)), Some(main(1))],
            [Some(main(2)), Some(branch(2)), Some(main(2)), None],
            [
                None,
                Some(Place::ParallelWith(3)),
                Some(Place::NewBranch(5))
            ],
            [None, Some(main(2))],
        )
    );
}

#[test]
fn a_nested_rack_keeps_its_shape_through_toml() {
    let nested = rack(vec![
        keyed(2),
        group(
            9,
            vec![
                vec![
                    plugin(3),
                    group(
                        8,
                        vec![
                            vec![Step::Gain {
                                id: 4,
                                name: None,
                                enabled: true,
                                db: -3.,
                            }],
                            vec![Step::Eq {
                                id: 5,
                                name: Some("Voice".to_string()),
                                enabled: true,
                                bands: starting_bands(),
                            }],
                        ],
                    ),
                ],
                vec![],
            ],
        ),
    ]);
    let text = toml::to_string_pretty(&nested).unwrap();
    assert_eq!(toml::from_str::<Rack>(&text).unwrap(), nested, "{text}");
}

#[test]
fn an_equalizer_in_the_rack_changes_a_tone_as_its_response_says_at_the_graphs_rate() {
    // Narrow, and heard on its slope, where a filter designed for another
    // rate, and so at another frequency, would be several decibels off.
    let bands = vec![Band {
        shape: Shape::Bell,
        frequency: 1_000.,
        gain_db: 12.,
        q: 4.,
        enabled: true,
    }];
    let heard = 1_100.;
    let sample_rate = 44_100;
    let block = 441;
    let spec = rack(vec![Step::Eq {
        id: 2,
        name: None,
        enabled: true,
        bands: bands.clone(),
    }])
    .to_graph(&|_| unreachable!());
    let mut graph = CompiledGraph::compile(
        &spec,
        GraphConfig {
            input_channels: 1,
            output_channels: 1,
            block,
            sample_rate,
        },
        HashMap::new(),
    )
    .unwrap();
    let rate = sample_rate as f32;
    let tone = (0..sample_rate as usize)
        .map(|frame| (2. * std::f32::consts::PI * heard * frame as f32 / rate).sin() * 0.25)
        .collect::<Vec<_>>();
    let out = tone
        .chunks(block)
        .flat_map(|chunk| {
            let mut output = vec![0.; block];
            graph.process(chunk, &mut output).unwrap();
            output
        })
        .collect::<Vec<_>>();
    let rms = |samples: &[f32]| {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    };
    let half = tone.len() / 2;
    let measured = 20. * (rms(&out[half..]) / rms(&tone[half..])).log10();
    let expected = response_db(&bands, heard, rate);
    assert!(
        (measured - expected).abs() < 0.05,
        "measured {measured} dB, response says {expected} dB"
    );
}

/// `tone` through `graph` a block at a time, and `tune` between the first
/// half and the second.
fn tuned_halfway(
    graph: &mut CompiledGraph,
    tone: &[f32],
    block: usize,
    tune: impl FnOnce(&mut CompiledGraph),
) -> Vec<f32> {
    let run = |graph: &mut CompiledGraph, samples: &[f32]| {
        samples
            .chunks(block)
            .flat_map(|chunk| {
                let mut output = vec![0.; block];
                graph.process(chunk, &mut output).unwrap();
                output
            })
            .collect::<Vec<_>>()
    };
    let (first, second) = tone.split_at(tone.len() / 2);
    let mut out = run(graph, first);
    tune(graph);
    out.extend(run(graph, second));
    out
}

fn bell(gain_db: f32) -> Vec<Band> {
    vec![Band {
        shape: Shape::Bell,
        frequency: 1_000.,
        gain_db,
        q: 1.4,
        enabled: true,
    }]
}

fn equalized(bands: Vec<Band>) -> CompiledGraph {
    let spec = rack(vec![
        Step::Gain {
            id: 2,
            name: None,
            enabled: true,
            db: 0.,
        },
        Step::Eq {
            id: 3,
            name: None,
            enabled: true,
            bands,
        },
    ])
    .to_graph(&|_| unreachable!());
    CompiledGraph::compile(
        &spec,
        GraphConfig {
            input_channels: 1,
            output_channels: 1,
            block: 480,
            sample_rate: 48_000,
        },
        HashMap::new(),
    )
    .unwrap()
}

fn tone_at(frequency: f32) -> Vec<f32> {
    (0..48_000)
        .map(|frame| (2. * std::f32::consts::PI * frequency * frame as f32 / 48_000.).sin() * 0.25)
        .collect()
}

#[test]
fn a_running_equalizer_retuned_between_blocks_settles_to_a_graph_built_with_its_new_bands() {
    let tone = tone_at(1_000.);
    let retuned = tuned_halfway(&mut equalized(bell(0.)), &tone, 480, |graph| {
        graph.tune(3, &bell(12.))
    });
    let built = tuned_halfway(&mut equalized(bell(12.)), &tone, 480, |_| {});
    // Over the last quarter, once the bell that started to act has settled.
    let quarter = tone.len() * 3 / 4;
    assert!(close(&retuned[quarter..], &built[quarter..]));
}

#[test]
fn tuning_a_node_that_is_not_an_equalizer_changes_nothing() {
    let tone = tone_at(1_000.);
    let untouched = tuned_halfway(&mut equalized(bell(6.)), &tone, 480, |_| {});
    let tuned = tuned_halfway(&mut equalized(bell(6.)), &tone, 480, |graph| {
        graph.tune(2, &bell(12.));
        graph.tune(9, &bell(12.));
    });
    assert_eq!(tuned, untouched);
}

#[test]
fn equalizers_are_found_at_any_depth() {
    let eq = |id| Step::Eq {
        id,
        name: None,
        enabled: true,
        bands: bell(id as f32),
    };
    let nested = rack(vec![
        eq(2),
        plugin(3),
        group(
            4,
            vec![vec![eq(5)], vec![group(6, vec![vec![eq(7)], vec![]])]],
        ),
    ]);
    let (two, five, seven) = (bell(2.), bell(5.), bell(7.));
    assert_eq!(
        nested.equalizers(),
        vec![
            (2, two.as_slice()),
            (5, five.as_slice()),
            (7, seven.as_slice())
        ]
    );
}

#[test]
fn a_gain_and_an_equalizer_saved_before_they_could_be_switched_off_are_on() {
    let saved: Rack = toml::from_str(
        r#"
[[steps]]
type = "gain"
id = 3
db = -3.0

[[steps]]
type = "eq"
id = 2

[[steps.bands]]
shape = "bell"
frequency = 1000.0
gain_db = 12.0
q = 1.4
"#,
    )
    .unwrap();
    assert_eq!(
        saved,
        rack(vec![
            Step::Gain {
                id: 3,
                name: None,
                enabled: true,
                db: -3.,
            },
            Step::Eq {
                id: 2,
                name: None,
                enabled: true,
                bands: bell(12.),
            }
        ])
    );
}

#[test]
fn a_gain_switched_off_passes_its_signal_on_exactly() {
    let off = rack(vec![Step::Gain {
        id: 2,
        name: None,
        enabled: false,
        db: -20.,
    }]);
    assert_eq!(run(&off, vec![]), (RAMP.to_vec(), 0));
}

#[test]
fn an_equalizer_switched_off_passes_its_signal_on_exactly_and_applies_no_bands() {
    let off = rack(vec![Step::Eq {
        id: 2,
        name: None,
        enabled: false,
        bands: bell(12.),
    }]);
    let mut graph = CompiledGraph::compile(
        &off.to_graph(&|_| unreachable!()),
        GraphConfig {
            input_channels: 1,
            output_channels: 1,
            block: 480,
            sample_rate: 48_000,
        },
        HashMap::new(),
    )
    .unwrap();
    let tone = tone_at(1_000.);
    let out = tuned_halfway(&mut graph, &tone, 480, |_| {});
    assert_eq!((out, off.equalizers()), (tone, vec![(2, [].as_slice())]));
}
