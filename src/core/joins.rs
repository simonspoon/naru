//! Giving a workflow's `join` nodes an input per incoming edge (naru task
//! 2882).
//!
//! A `join` node has a list of exec input pins (config `inputs`); each carries
//! one incoming exec edge, and the order of the inputs sets the order of the
//! result. A graph written before that rule has joins whose edges name no
//! input, and whose result was in edge-id order. [`plan`] is the one pure
//! function that gives each such edge an input of its own, in edge-id order, so
//! the result stays exactly as it was (run by the migration that introduced the
//! rule, by `workflow import` and when a snapshot is put back).
//!
//! A join whose edges all hold a valid, distinct input is never touched,
//! whatever the order: that is a join built under the rule.

use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use crate::core::types::{WorkflowEdge, WorkflowEdgeKind, WorkflowNode, WorkflowNodeKind};
use crate::core::workflow::{PARALLEL_OUTPUTS_MAX, join_inputs, validate_config};

/// A join the plan leaves as it is, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub node_id: i64,
    pub reason: String,
}

/// What [`plan`] would change.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Plan {
    /// Existing `join` nodes' new configs.
    pub configs: Vec<(i64, Value)>,
    /// Exec edges' new `to_pin`: `(edge id, input label)`.
    pub to_pins: Vec<(i64, String)>,
    /// Joins left as they are, with the reason.
    pub unresolved: Vec<Violation>,
}

impl Plan {
    /// Whether the plan changes nothing.
    pub fn is_empty(&self) -> bool {
        self.configs.is_empty() && self.to_pins.is_empty()
    }
}

/// The first number, as text, that no label in `used` is.
fn fresh(used: &HashSet<String>) -> String {
    (1..)
        .map(|n| n.to_string())
        .find(|l| !used.contains(l))
        .expect("an unbounded range")
}

/// Plans the rewrite of `nodes`/`edges` (one workflow's) so every join's
/// incoming exec edges each name their own input. Empty for a graph that
/// already obeys the rule.
pub fn plan(nodes: &[WorkflowNode], edges: &[WorkflowEdge]) -> Plan {
    let mut plan = Plan::default();
    let mut joins: Vec<&WorkflowNode> = nodes
        .iter()
        .filter(|n| n.kind == WorkflowNodeKind::Join)
        .collect();
    joins.sort_by_key(|n| n.id);
    for j in joins {
        let mut incoming: Vec<&WorkflowEdge> = edges
            .iter()
            .filter(|e| e.to_node == j.id && e.kind == WorkflowEdgeKind::Exec)
            .collect();
        incoming.sort_by_key(|e| e.id);
        // A join's inputs take exec edges only: a data edge left over is
        // reported, never moved or deleted.
        for e in edges
            .iter()
            .filter(|e| e.to_node == j.id && e.kind == WorkflowEdgeKind::Data)
        {
            plan.unresolved.push(Violation {
                node_id: j.id,
                reason: format!(
                    "a data edge into a join no longer feeds it: delete edge {}",
                    e.id
                ),
            });
        }
        if incoming.len() > PARALLEL_OUTPUTS_MAX {
            plan.unresolved.push(Violation {
                node_id: j.id,
                reason: format!(
                    "its {} incoming edges are more than a join's {PARALLEL_OUTPUTS_MAX} inputs",
                    incoming.len()
                ),
            });
            continue;
        }
        let inputs = join_inputs(&j.config);
        // The edges that already hold an input (the first holder of each).
        let mut held: HashSet<&str> = HashSet::new();
        let keep: Vec<Option<String>> = incoming
            .iter()
            .map(|e| {
                let p = e.to_pin.as_deref()?;
                (inputs.iter().any(|i| i == p) && held.insert(p)).then(|| p.to_string())
            })
            .collect();
        let mut labels = inputs.clone();
        let mut to_pins: Vec<(i64, String)> = Vec::new();
        if keep.iter().any(Option::is_none) {
            // The inputs are rebuilt in edge order (the order the result had),
            // each edge keeping the one it holds.
            let kept: HashSet<&String> = keep.iter().flatten().collect();
            let mut spare: VecDeque<String> = inputs
                .iter()
                .filter(|i| !kept.contains(i))
                .cloned()
                .collect();
            let mut used: HashSet<String> = inputs.iter().cloned().collect();
            labels = Vec::new();
            for (e, k) in incoming.iter().zip(&keep) {
                let label = k
                    .clone()
                    .or_else(|| spare.pop_front())
                    .unwrap_or_else(|| fresh(&used));
                used.insert(label.clone());
                if e.to_pin.as_deref() != Some(label.as_str()) {
                    to_pins.push((e.id, label.clone()));
                }
                labels.push(label);
            }
            // The inputs nothing uses stay, after the used ones.
            for l in spare {
                if labels.len() < PARALLEL_OUTPUTS_MAX {
                    labels.push(l);
                }
            }
            while labels.len() < 2 {
                let l = fresh(&used);
                used.insert(l.clone());
                labels.push(l);
            }
        }
        let config = match validate_config(WorkflowNodeKind::Join, &json!({"inputs": labels})) {
            Ok(c) => c,
            Err(e) => {
                plan.unresolved.push(Violation {
                    node_id: j.id,
                    reason: format!("its inputs cannot be rewritten: {e}"),
                });
                continue;
            }
        };
        plan.to_pins.extend(to_pins);
        if j.config != config {
            plan.configs.push((j.id, config));
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::WorkflowPins;

    fn join(id: i64, config: Value) -> WorkflowNode {
        WorkflowNode {
            id,
            workflow_id: 1,
            kind: WorkflowNodeKind::Join,
            title: format!("j{id}"),
            config,
            x: 0.0,
            y: 0.0,
            created_at: String::new(),
            updated_at: String::new(),
            pins: WorkflowPins::default(),
        }
    }

    fn edge(id: i64, to: i64, pin: Option<&str>) -> WorkflowEdge {
        WorkflowEdge {
            id,
            workflow_id: 1,
            from_node: 100 + id,
            to_node: to,
            branch: None,
            from_pin: None,
            to_pin: pin.map(String::from),
            kind: WorkflowEdgeKind::Exec,
        }
    }

    fn legacy() -> Value {
        // The way a pre-rule join is stored: no `inputs` key.
        json!({"pins": {"in": [{"name": "in", "ty": "any"}], "out": [{"name": "out", "ty": "list<string>"}]}})
    }

    #[test]
    fn a_legacy_joins_edges_get_inputs_in_edge_order() {
        let nodes = vec![join(1, legacy())];
        let edges: Vec<_> = [9, 3, 5, 4, 7].iter().map(|&i| edge(i, 1, None)).collect();
        let p = plan(&nodes, &edges);
        assert_eq!(p.configs[0].1["inputs"], json!(["1", "2", "3", "4", "5"]));
        assert_eq!(p.configs[0].1["pins"]["in"][4]["name"], "5");
        // Edge ids 3, 4, 5, 7, 9 in that order.
        assert_eq!(
            p.to_pins,
            [(3, "1"), (4, "2"), (5, "3"), (7, "4"), (9, "5")]
                .map(|(i, l)| (i, l.to_string()))
                .to_vec()
        );
        assert!(p.unresolved.is_empty());
    }

    #[test]
    fn a_legacy_join_with_fewer_than_two_edges_pads_to_two_inputs() {
        let none = plan(&[join(1, legacy())], &[]);
        assert_eq!(none.configs[0].1["inputs"], json!(["1", "2"]));
        assert!(none.to_pins.is_empty());
        let one = plan(&[join(1, json!({}))], &[edge(1, 1, None)]);
        assert_eq!(one.configs[0].1["inputs"], json!(["1", "2"]));
        assert_eq!(one.to_pins, vec![(1, "1".to_string())]);
    }

    #[test]
    fn a_join_built_under_the_rule_is_left_alone_whatever_its_order() {
        let cfg = validate_config(WorkflowNodeKind::Join, &json!({"inputs": ["a", "b"]})).unwrap();
        let nodes = vec![join(1, cfg)];
        // Edge 1 enters the second input: pin order is not edge order.
        let edges = vec![edge(1, 1, Some("b")), edge(2, 1, Some("a"))];
        assert!(plan(&nodes, &edges).is_empty());
    }

    #[test]
    fn a_partly_normalised_join_keeps_the_inputs_it_has_in_edge_order() {
        let cfg = validate_config(WorkflowNodeKind::Join, &json!({"inputs": ["a", "b"]})).unwrap();
        let nodes = vec![join(1, cfg)];
        // Edge 1 has no input, edge 2 holds "a", edge 3 holds "a" too.
        let edges = vec![
            edge(1, 1, None),
            edge(2, 1, Some("a")),
            edge(3, 1, Some("a")),
        ];
        let p = plan(&nodes, &edges);
        // Edge 2 keeps "a"; edge 1 takes the spare "b"; edge 3, a second
        // holder of "a", a new "1". The inputs follow edge order.
        assert_eq!(p.configs[0].1["inputs"], json!(["b", "a", "1"]));
        assert_eq!(
            p.to_pins,
            [(1, "b"), (3, "1")]
                .map(|(i, l)| (i, l.to_string()))
                .to_vec()
        );
        // A second pass over the result changes nothing.
        let after = vec![
            edge(1, 1, Some("b")),
            edge(2, 1, Some("a")),
            edge(3, 1, Some("1")),
        ];
        assert!(plan(&[join(1, p.configs[0].1.clone())], &after).is_empty());
    }

    #[test]
    fn too_many_edges_leave_the_join_and_report_it() {
        let nodes = vec![join(1, legacy())];
        let edges: Vec<_> = (1..=33).map(|i| edge(i, 1, None)).collect();
        let p = plan(&nodes, &edges);
        assert!(p.is_empty());
        assert_eq!(p.unresolved.len(), 1);
        assert_eq!(p.unresolved[0].node_id, 1);
    }

    #[test]
    fn a_data_edge_into_a_join_is_left_and_reported() {
        let nodes = vec![join(1, legacy())];
        let mut d = edge(5, 1, Some("in"));
        d.kind = WorkflowEdgeKind::Data;
        d.from_pin = Some("stdout".into());
        let p = plan(&nodes, &[d]);
        assert_eq!(p.unresolved.len(), 1);
        assert!(p.unresolved[0].reason.contains("delete edge 5"));
        assert_eq!(p.to_pins.len(), 0);
    }
}
