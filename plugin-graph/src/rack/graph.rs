//! A rack as the graph that runs it.

use super::{RESERVED, Rack, Step, StepId};
use crate::processor::PortLayout;
use crate::spec::{Edge, GraphSpec, NodeKind, NodeSpec, Port, Sidechain};

const INPUT: StepId = RESERVED[0];
const OUTPUT: StepId = RESERVED[1];

/// Builds the graph's nodes and wires, one step at a time.
struct Builder<'a> {
    nodes: Vec<NodeSpec>,
    edges: Vec<Edge>,
    /// The next id for a node of the rack's own: a branch's level, or the
    /// sum at the end of a group.
    next: StepId,
    layout_of: &'a dyn Fn(StepId) -> PortLayout,
}

fn node(id: StepId, kind: NodeKind) -> NodeSpec {
    NodeSpec {
        id,
        kind,
        x: 0.,
        y: 0.,
    }
}

fn port(node: StepId, port: usize) -> Port {
    Port {
        node,
        // A plugin's channels fit easily; more would be refused when the
        // graph is compiled, not wrapped.
        port: u16::try_from(port).unwrap_or(u16::MAX),
    }
}

impl Builder<'_> {
    fn wire(&mut self, from: Port, to: Port) {
        self.edges.push(Edge { from, to });
    }

    /// A gain of the rack's own, wired up by the caller.
    fn gain(&mut self, db: f32) -> StepId {
        let id = self.next;
        self.next += 1;
        self.nodes.push(node(id, NodeKind::Gain { db }));
        id
    }

    /// Run `steps` in series from `tap`, and say where the signal leaves.
    fn series(&mut self, steps: &[Step], tap: Port) -> Port {
        steps.iter().fold(tap, |tap, step| self.step(step, tap))
    }

    fn step(&mut self, step: &Step, tap: Port) -> Port {
        match step {
            Step::Plugin { id, plugin } => {
                let layout = (self.layout_of)(*id);
                self.nodes.push(node(*id, NodeKind::Plugin(plugin.clone())));
                // The mono signal goes to every channel of the main input.
                (0..layout.main_inputs).for_each(|channel| self.wire(tap, port(*id, channel)));
                match plugin.sidechain {
                    Sidechain::On => (0..layout.sidechain_inputs).for_each(|channel| {
                        self.wire(port(INPUT, 0), port(*id, layout.main_inputs + channel))
                    }),
                    Sidechain::Off => {}
                }
                // One that only listens, such as an analyzer, leaves the
                // signal as it was.
                match layout.outputs {
                    0 => tap,
                    _ => port(*id, 0),
                }
            }
            // Switched off, it is at 0 dB, which passes the signal on.
            Step::Gain {
                id, enabled, db, ..
            } => {
                self.nodes.push(node(
                    *id,
                    NodeKind::Gain {
                        db: match enabled {
                            true => *db,
                            false => 0.,
                        },
                    },
                ));
                self.wire(tap, port(*id, 0));
                port(*id, 0)
            }
            // Switched off, it has no bands, which pass the signal on exactly.
            Step::Eq {
                id, enabled, bands, ..
            } => {
                self.nodes.push(node(
                    *id,
                    NodeKind::Eq {
                        bands: match enabled {
                            true => bands.clone(),
                            false => Vec::new(),
                        },
                    },
                ));
                self.wire(tap, port(*id, 0));
                port(*id, 0)
            }
            Step::Parallel { branches, .. } => {
                // Averaged: a branch added beside another keeps the level.
                let share = -20. * (branches.len().max(1) as f32).log10();
                let sum = self.gain(0.);
                for branch in branches {
                    let end = self.series(&branch.steps, tap);
                    let level = self.gain(branch.volume_db + share);
                    self.wire(end, port(level, 0));
                    self.wire(port(level, 0), port(sum, 0));
                }
                port(sum, 0)
            }
        }
    }
}

impl Rack {
    /// The graph that runs this rack, given each plugin's channels: the
    /// input's first channel through the steps to the output. An empty rack
    /// gives [`GraphSpec::passthrough`].
    pub fn to_graph(&self, layout_of: &dyn Fn(StepId) -> PortLayout) -> GraphSpec {
        let mut builder = Builder {
            nodes: vec![node(INPUT, NodeKind::Input), node(OUTPUT, NodeKind::Output)],
            edges: Vec::new(),
            next: self.max_id() + 1,
            layout_of,
        };
        let end = builder.series(&self.steps, port(INPUT, 0));
        builder.wire(end, port(OUTPUT, 0));
        GraphSpec {
            nodes: builder.nodes,
            edges: builder.edges,
        }
    }
}
