//! Normalising a workflow's fan-outs (naru task 2868).
//!
//! An exec output carries one edge; branches run concurrently only through a
//! `parallel` node, whose edges each carry one of its output labels. A graph
//! written before that rule can break it two ways: a `parallel` node whose
//! edges name no label, and any other node with several edges on one exec
//! output. [`plan`] is the one pure function that rewrites both (run by the
//! migration that introduced the rule, by `workflow import` and when a
//! snapshot is put back); [`violations`] lists what still breaks the rule.
//!
//! The rewrite never changes what a target receives: an output that cannot be
//! rewritten without that (its edges leave different pins) is left as it is
//! and reported instead.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use crate::core::types::{WorkflowEdge, WorkflowEdgeKind, WorkflowNode, WorkflowNodeKind};
use crate::core::workflow::{
    FAILURE_EXIT, PARALLEL_OUTPUTS_MAX, parallel_outputs, validate_config,
};

/// A node a plan refers to: one the workflow has, or the n-th of the plan's
/// new ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeRef {
    Old(i64),
    New(usize),
}

/// A `parallel` node the plan adds.
#[derive(Debug, Clone, PartialEq)]
pub struct NewNode {
    pub title: String,
    pub config: Value,
    pub x: f64,
    pub y: f64,
}

/// An exec edge the plan adds.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEdge {
    pub from: NodeRef,
    pub to: NodeRef,
    pub branch: Option<String>,
    pub from_pin: Option<String>,
}

/// An existing exec edge's new source, label and source pin (its target and
/// target pin never change).
#[derive(Debug, Clone, PartialEq)]
pub struct Rewire {
    pub edge_id: i64,
    pub from: NodeRef,
    pub branch: Option<String>,
    pub from_pin: Option<String>,
}

/// A node that breaks the one-edge rule, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub node_id: i64,
    pub reason: String,
}

/// What [`plan`] would change.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Plan {
    /// Existing `parallel` nodes' new configs.
    pub configs: Vec<(i64, Value)>,
    pub new_nodes: Vec<NewNode>,
    pub new_edges: Vec<NewEdge>,
    pub rewires: Vec<Rewire>,
    /// Outputs left as they are, with the reason.
    pub unresolved: Vec<Violation>,
}

impl Plan {
    /// Whether the plan changes nothing.
    pub fn is_empty(&self) -> bool {
        self.configs.is_empty()
            && self.new_nodes.is_empty()
            && self.new_edges.is_empty()
            && self.rewires.is_empty()
    }
}

/// An exec edge as the plan works on it.
#[derive(Clone)]
struct E {
    id: i64,
    from: i64,
    to: i64,
    branch: Option<String>,
    from_pin: Option<String>,
}

/// The exec output an edge leaves by: its branch label, and for a `break`
/// node (whose pins are its handles) the pin too.
type OutputKey = (Option<String>, Option<String>);

fn output_key(is_break: bool, e: &E) -> OutputKey {
    (
        e.branch.clone(),
        is_break.then(|| e.from_pin.clone()).flatten(),
    )
}

fn exec_edges(edges: &[WorkflowEdge]) -> Vec<E> {
    let mut out: Vec<E> = edges
        .iter()
        .filter(|e| e.kind == WorkflowEdgeKind::Exec)
        .map(|e| E {
            id: e.id,
            from: e.from_node,
            to: e.to_node,
            branch: e.branch.clone(),
            from_pin: e.from_pin.clone(),
        })
        .collect();
    out.sort_by_key(|e| e.id);
    out
}

fn label_ok(l: &str) -> bool {
    !l.trim().is_empty() && l.trim() == l && l.chars().count() <= 40 && l != FAILURE_EXIT
}

/// Plans the rewrite of `nodes`/`edges` (one workflow's) so every exec output
/// carries one edge and every edge leaving a `parallel` node names an output.
/// Empty for a graph that already obeys the rule.
pub fn plan(nodes: &[WorkflowNode], edges: &[WorkflowEdge]) -> Plan {
    let mut plan = Plan::default();
    let mut edges = exec_edges(edges);
    let mut ordered: Vec<&WorkflowNode> = nodes.iter().collect();
    ordered.sort_by_key(|n| n.id);
    let mut rewires: BTreeMap<i64, Rewire> = BTreeMap::new();

    // A `parallel` node's edges get labels: those it has, then `1`, `2`, ...
    for p in ordered
        .iter()
        .filter(|n| n.kind == WorkflowNodeKind::Parallel)
    {
        let before = parallel_outputs(&p.config);
        let mut outputs = before.clone();
        let mut used: HashSet<String> = HashSet::new();
        for e in edges.iter().filter(|e| e.from == p.id) {
            let Some(b) = e.branch.as_deref().filter(|b| *b != FAILURE_EXIT) else {
                continue;
            };
            if !outputs.iter().any(|o| o == b) {
                if label_ok(b) && outputs.len() < PARALLEL_OUTPUTS_MAX {
                    outputs.push(b.to_string());
                } else {
                    plan.unresolved.push(Violation {
                        node_id: p.id,
                        reason: format!("edge {} leaves on the unusable label {b:?}", e.id),
                    });
                    continue;
                }
            }
            used.insert(b.to_string());
        }
        for e in edges
            .iter_mut()
            .filter(|e| e.from == p.id && e.branch.is_none())
        {
            let free = outputs.iter().find(|o| !used.contains(*o)).cloned();
            let label = free.or_else(|| {
                if outputs.len() >= PARALLEL_OUTPUTS_MAX {
                    return None;
                }
                let l = (1..)
                    .map(|n| n.to_string())
                    .find(|l| !outputs.contains(l))
                    .expect("an unbounded range");
                outputs.push(l.clone());
                Some(l)
            });
            let Some(label) = label else {
                plan.unresolved.push(Violation {
                    node_id: p.id,
                    reason: format!(
                        "edge {} has no label and the node already has {PARALLEL_OUTPUTS_MAX} outputs",
                        e.id
                    ),
                });
                continue;
            };
            used.insert(label.clone());
            e.branch = Some(label.clone());
            rewires.insert(
                e.id,
                Rewire {
                    edge_id: e.id,
                    from: NodeRef::Old(p.id),
                    branch: Some(label),
                    from_pin: e.from_pin.clone(),
                },
            );
        }
        if outputs != before || p.config.get("outputs").is_none() {
            let mut config = p.config.clone();
            if !config.is_object() {
                config = json!({});
            }
            config["outputs"] = json!(outputs);
            plan.configs.push((p.id, config));
        }
    }

    // Any other output with several edges gets a `parallel` node of its own.
    for n in &ordered {
        let is_break = n.kind == WorkflowNodeKind::Break;
        let mut groups: BTreeMap<OutputKey, Vec<usize>> = BTreeMap::new();
        for (i, e) in edges.iter().enumerate().filter(|(_, e)| e.from == n.id) {
            groups.entry(output_key(is_break, e)).or_default().push(i);
        }
        for ((branch, _), idxs) in groups.into_iter().filter(|(_, v)| v.len() > 1) {
            let name = branch.as_deref().unwrap_or("out");
            let pins: HashSet<Option<&str>> =
                idxs.iter().map(|&i| edges[i].from_pin.as_deref()).collect();
            if pins.len() > 1 {
                plan.unresolved.push(Violation {
                    node_id: n.id,
                    reason: format!(
                        "its {} edges on output {name:?} leave from different pins, so one \
                         pass-through input cannot serve them",
                        idxs.len()
                    ),
                });
                continue;
            }
            if idxs.len() > PARALLEL_OUTPUTS_MAX {
                plan.unresolved.push(Violation {
                    node_id: n.id,
                    reason: format!(
                        "its {} edges on output {name:?} are more than a parallel node's \
                         {PARALLEL_OUTPUTS_MAX} outputs",
                        idxs.len()
                    ),
                });
                continue;
            }
            let labels: Vec<String> = (1..=idxs.len()).map(|i| i.to_string()).collect();
            let config = validate_config(WorkflowNodeKind::Parallel, &json!({"outputs": labels}))
                .expect("a generated parallel config is valid");
            let targets: Vec<&WorkflowNode> = idxs
                .iter()
                .filter_map(|&i| nodes.iter().find(|t| t.id == edges[i].to))
                .collect();
            let (tx, ty) = if targets.is_empty() {
                (n.x, n.y)
            } else {
                let c = targets.len() as f64;
                (
                    targets.iter().map(|t| t.x).sum::<f64>() / c,
                    targets.iter().map(|t| t.y).sum::<f64>() / c,
                )
            };
            let new = NodeRef::New(plan.new_nodes.len());
            plan.new_nodes.push(NewNode {
                title: "Parallel".into(),
                config,
                x: n.x + (tx - n.x) / 2.0,
                y: n.y + (ty - n.y) / 2.0,
            });
            let pin = edges[idxs[0]].from_pin.clone();
            plan.new_edges.push(NewEdge {
                from: NodeRef::Old(n.id),
                to: new,
                branch: branch.clone(),
                from_pin: pin,
            });
            for (label, &i) in labels.iter().zip(&idxs) {
                rewires.insert(
                    edges[i].id,
                    Rewire {
                        edge_id: edges[i].id,
                        from: new,
                        branch: Some(label.clone()),
                        from_pin: None,
                    },
                );
            }
        }
    }
    plan.rewires = rewires.into_values().collect();
    plan
}

/// What still breaks the rule: an edge leaving a `parallel` node on no (or an
/// unknown) label, and an exec output with more than one edge.
pub fn violations(nodes: &[WorkflowNode], edges: &[WorkflowEdge]) -> Vec<Violation> {
    let edges = exec_edges(edges);
    let mut ordered: Vec<&WorkflowNode> = nodes.iter().collect();
    ordered.sort_by_key(|n| n.id);
    let mut out = Vec::new();
    for n in ordered {
        let is_break = n.kind == WorkflowNodeKind::Break;
        let outputs = parallel_outputs(&n.config);
        let mut groups: BTreeMap<OutputKey, Vec<&E>> = BTreeMap::new();
        for e in edges.iter().filter(|e| e.from == n.id) {
            if n.kind == WorkflowNodeKind::Parallel
                && e.branch.as_deref() != Some(FAILURE_EXIT)
                && !e.branch.as_ref().is_some_and(|b| outputs.contains(b))
            {
                out.push(Violation {
                    node_id: n.id,
                    reason: format!(
                        "edge {} leaves this parallel node on {}, not one of its outputs",
                        e.id,
                        e.branch
                            .as_deref()
                            .map_or("no label".to_string(), |b| format!("{b:?}"))
                    ),
                });
            }
            groups.entry(output_key(is_break, e)).or_default().push(e);
        }
        for ((branch, pin), es) in groups.into_iter().filter(|(_, v)| v.len() > 1) {
            let name = pin.or(branch).unwrap_or_else(|| "out".to_string());
            let pins: HashSet<Option<&str>> = es.iter().map(|e| e.from_pin.as_deref()).collect();
            let hint = if pins.len() > 1 {
                ", from different pins"
            } else {
                ""
            };
            out.push(Violation {
                node_id: n.id,
                reason: format!(
                    "{} exec edges ({}) leave output {name:?}{hint}; an exec output carries one",
                    es.len(),
                    es.iter()
                        .map(|e| e.id.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::WorkflowPins;

    fn node(id: i64, kind: WorkflowNodeKind, config: Value) -> WorkflowNode {
        WorkflowNode {
            id,
            workflow_id: 1,
            kind,
            title: format!("n{id}"),
            config,
            x: id as f64 * 100.0,
            y: 0.0,
            created_at: String::new(),
            updated_at: String::new(),
            pins: WorkflowPins::default(),
        }
    }

    fn edge(id: i64, from: i64, to: i64, branch: Option<&str>, pin: Option<&str>) -> WorkflowEdge {
        WorkflowEdge {
            id,
            workflow_id: 1,
            from_node: from,
            to_node: to,
            branch: branch.map(String::from),
            from_pin: pin.map(String::from),
            to_pin: None,
            kind: WorkflowEdgeKind::Exec,
        }
    }

    #[test]
    fn a_parallel_nodes_unlabelled_edges_get_outputs_in_edge_order() {
        // Workflow 398's shape: a "Gather" parallel with six plain edges.
        let nodes = vec![
            node(1, WorkflowNodeKind::Trigger, json!({})),
            node(2, WorkflowNodeKind::Parallel, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
            node(4, WorkflowNodeKind::Cli, json!({})),
            node(5, WorkflowNodeKind::Cli, json!({})),
            node(6, WorkflowNodeKind::Cli, json!({})),
            node(7, WorkflowNodeKind::Cli, json!({})),
            node(8, WorkflowNodeKind::Cli, json!({})),
        ];
        let edges = vec![
            edge(1, 1, 2, None, None),
            edge(2, 2, 3, None, None),
            edge(3, 2, 4, None, None),
            edge(4, 2, 5, None, None),
            edge(5, 2, 6, None, None),
            edge(6, 2, 7, None, None),
            edge(7, 2, 8, None, None),
        ];
        let p = plan(&nodes, &edges);
        assert!(p.new_nodes.is_empty() && p.unresolved.is_empty());
        assert_eq!(
            p.configs[0].1["outputs"],
            json!(["1", "2", "3", "4", "5", "6"])
        );
        let labels: Vec<_> = p
            .rewires
            .iter()
            .map(|r| r.branch.clone().unwrap())
            .collect();
        assert_eq!(labels, ["1", "2", "3", "4", "5", "6"]);
        assert_eq!(p.rewires[0].edge_id, 2);
    }

    #[test]
    fn a_parallel_node_keeps_the_labels_it_has_and_pads_to_two() {
        let nodes = vec![
            node(
                1,
                WorkflowNodeKind::Parallel,
                json!({"outputs": ["a", "b"]}),
            ),
            node(2, WorkflowNodeKind::Cli, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
        ];
        let edges = vec![edge(1, 1, 2, Some("b"), None), edge(2, 1, 3, None, None)];
        let p = plan(&nodes, &edges);
        assert!(p.configs.is_empty(), "the outputs are already right");
        assert_eq!(p.rewires.len(), 1);
        assert_eq!(p.rewires[0].branch.as_deref(), Some("a"));
        // A single edge on a stored config with no outputs key: ["1","2"].
        let one = vec![node(1, WorkflowNodeKind::Parallel, json!({}))];
        let p = plan(&one, &[]);
        assert_eq!(p.configs[0].1["outputs"], json!(["1", "2"]));
    }

    #[test]
    fn a_fan_out_from_another_node_gets_a_parallel_node() {
        let nodes = vec![
            node(1, WorkflowNodeKind::Branch, json!({})),
            node(2, WorkflowNodeKind::Cli, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
            node(4, WorkflowNodeKind::Cli, json!({})),
        ];
        let edges = vec![
            edge(1, 1, 2, Some("true"), Some("stdout")),
            edge(2, 1, 3, Some("true"), Some("stdout")),
            edge(3, 1, 4, Some("false"), None),
        ];
        let p = plan(&nodes, &edges);
        assert_eq!(p.new_nodes.len(), 1);
        assert_eq!(p.new_nodes[0].title, "Parallel");
        assert_eq!(p.new_nodes[0].config["outputs"], json!(["1", "2"]));
        // Between the source (x 100) and the targets (x 200..300).
        assert_eq!(p.new_nodes[0].x, 175.0);
        assert_eq!(
            p.new_edges,
            vec![NewEdge {
                from: NodeRef::Old(1),
                to: NodeRef::New(0),
                branch: Some("true".into()),
                from_pin: Some("stdout".into()),
            }]
        );
        assert_eq!(p.rewires.len(), 2);
        assert!(
            p.rewires
                .iter()
                .all(|r| r.from == NodeRef::New(0) && r.from_pin.is_none())
        );
        assert_eq!(p.rewires[1].branch.as_deref(), Some("2"));
        // The false exit has one edge and is left alone.
        assert!(p.rewires.iter().all(|r| r.edge_id != 3));
    }

    #[test]
    fn differing_source_pins_are_left_alone_and_reported() {
        let nodes = vec![
            node(1, WorkflowNodeKind::Cli, json!({})),
            node(2, WorkflowNodeKind::Cli, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
        ];
        let edges = vec![
            edge(1, 1, 2, None, Some("stdout")),
            edge(2, 1, 3, None, Some("stderr")),
        ];
        let p = plan(&nodes, &edges);
        assert!(p.is_empty());
        assert_eq!(p.unresolved.len(), 1);
        assert_eq!(p.unresolved[0].node_id, 1);
        assert_eq!(violations(&nodes, &edges).len(), 1);
    }

    #[test]
    fn a_break_nodes_pins_are_separate_outputs() {
        let nodes = vec![
            node(1, WorkflowNodeKind::Break, json!({})),
            node(2, WorkflowNodeKind::Cli, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
        ];
        let edges = vec![
            edge(1, 1, 2, None, Some("a")),
            edge(2, 1, 3, None, Some("b")),
        ];
        assert!(plan(&nodes, &edges).is_empty());
        assert!(violations(&nodes, &edges).is_empty());
    }

    #[test]
    fn data_edges_are_never_counted() {
        let nodes = vec![
            node(1, WorkflowNodeKind::Cli, json!({})),
            node(2, WorkflowNodeKind::Cli, json!({})),
            node(3, WorkflowNodeKind::Cli, json!({})),
        ];
        let mut a = edge(1, 1, 2, None, Some("stdout"));
        a.kind = WorkflowEdgeKind::Data;
        let mut b = edge(2, 1, 3, None, Some("stdout"));
        b.kind = WorkflowEdgeKind::Data;
        assert!(plan(&nodes, &[a, b]).is_empty());
    }
}
