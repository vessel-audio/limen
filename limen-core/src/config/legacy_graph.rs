//! Routing saved before racks, as a free graph of nodes and wires. The only
//! shape that converts is a plain chain, from the input through each node in
//! turn to the output; anything else is left for the user to reset.

use plugin_graph::{Edge, GraphSpec, NodeId, NodeKind, Port, Rack, Sidechain, Step};

/// The rack that runs the same as `graph`, when the graph is a plain chain.
/// Node ids stay, so the plugins' saved settings stay theirs.
pub(super) fn rack_of(graph: &GraphSpec) -> Option<Rack> {
    let find = |wanted: fn(&NodeKind) -> bool| {
        graph
            .nodes
            .iter()
            .find(|node| wanted(&node.kind))
            .map(|node| node.id)
    };
    let input = find(|kind| matches!(kind, NodeKind::Input))?;
    let output = find(|kind| matches!(kind, NodeKind::Output))?;
    let keyed = |node: NodeId| {
        graph.nodes.iter().any(|candidate| {
            candidate.id == node
                && matches!(&candidate.kind, NodeKind::Plugin(plugin) if plugin.sidechain == Sidechain::On)
        })
    };
    // Every wire is either the chain's, first channel to first channel, or
    // the input keying a plugin's side-chain.
    let (chain, keys): (Vec<&Edge>, Vec<&Edge>) = graph
        .edges
        .iter()
        .partition(|edge| edge.from.port == 0 && edge.to.port == 0);
    let keys_fit = keys.iter().all(|edge| {
        edge.from
            == Port {
                node: input,
                port: 0,
            }
            && keyed(edge.to.node)
    });
    if !keys_fit {
        return None;
    }
    let mut steps = Vec::new();
    let mut at = input;
    while at != output {
        let next = match chain
            .iter()
            .filter(|edge| edge.from.node == at)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [edge] => edge.to.node,
            [] | [_, _, ..] => return None,
        };
        let fed = chain.iter().filter(|edge| edge.to.node == next).count();
        if fed != 1 || steps.len() > graph.nodes.len() {
            return None;
        }
        if next != output {
            let node = graph.nodes.iter().find(|node| node.id == next)?;
            steps.push(match &node.kind {
                NodeKind::Plugin(plugin) => Step::Plugin {
                    id: next,
                    plugin: plugin.clone(),
                },
                NodeKind::Gain { db } => Step::Gain {
                    id: next,
                    name: None,
                    enabled: true,
                    db: *db,
                },
                NodeKind::Eq { bands } => Step::Eq {
                    id: next,
                    name: None,
                    enabled: true,
                    bands: bands.clone(),
                },
                NodeKind::Input | NodeKind::Output => return None,
            });
        }
        at = next;
    }
    // Nothing may hang off the chain.
    match steps.len() + 2 == graph.nodes.len() && chain.len() == steps.len() + 1 {
        true => Some(Rack { steps }),
        false => None,
    }
}

#[cfg(test)]
mod tests {
    use plugin_graph::{
        Edge, GraphSpec, NodeKind, NodeSpec, PluginRef, Port, Rack, Sidechain, Step,
    };

    use super::rack_of;

    fn plugin(sidechain: Sidechain) -> PluginRef {
        PluginRef {
            path: "/plugins/eq.vst3".to_string(),
            class_id: "00ff".to_string(),
            name: "EQ".to_string(),
            enabled: true,
            sidechain,
        }
    }

    fn wire(from: (u32, u16), to: (u32, u16)) -> Edge {
        Edge {
            from: Port {
                node: from.0,
                port: from.1,
            },
            to: Port {
                node: to.0,
                port: to.1,
            },
        }
    }

    fn graph(inner: Vec<(u32, NodeKind)>, edges: Vec<Edge>) -> GraphSpec {
        let mut graph = GraphSpec::passthrough();
        graph
            .nodes
            .extend(inner.into_iter().map(|(id, kind)| NodeSpec {
                id,
                kind,
                x: 0.,
                y: 0.,
            }));
        graph.edges = edges;
        graph
    }

    #[test]
    fn a_plain_chain_becomes_a_rack_with_the_same_ids_and_anything_else_does_not() {
        let chain = graph(
            vec![
                (4, NodeKind::Plugin(plugin(Sidechain::On))),
                (7, NodeKind::Gain { db: -3. }),
            ],
            vec![
                wire((0, 0), (4, 0)),
                wire((0, 0), (4, 1)),
                wire((4, 0), (7, 0)),
                wire((7, 0), (1, 0)),
            ],
        );
        let forked = graph(
            vec![
                (4, NodeKind::Plugin(plugin(Sidechain::Off))),
                (7, NodeKind::Gain { db: -3. }),
            ],
            vec![
                wire((0, 0), (4, 0)),
                wire((0, 0), (7, 0)),
                wire((4, 0), (1, 0)),
                wire((7, 0), (1, 0)),
            ],
        );
        let unwired = graph(
            vec![(4, NodeKind::Gain { db: 0. })],
            vec![wire((0, 0), (1, 0))],
        );
        assert_eq!(
            [
                rack_of(&GraphSpec::passthrough()),
                rack_of(&chain),
                rack_of(&forked),
                rack_of(&unwired)
            ],
            [
                Some(Rack::default()),
                Some(Rack {
                    steps: vec![
                        Step::Plugin {
                            id: 4,
                            plugin: plugin(Sidechain::On)
                        },
                        Step::Gain {
                            id: 7,
                            name: None,
                            enabled: true,
                            db: -3.,
                        },
                    ]
                }),
                None,
                None,
            ]
        );
    }
}
