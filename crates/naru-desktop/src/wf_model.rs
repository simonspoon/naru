//! The workflow builder canvas's pure rules (task 2912): a side-effect-free
//! Rust port of the web's `workflowTypes.ts`, `workflowConfig.ts`,
//! `workflowLayout.ts` and `layout.ts` (the auto layout), so the native canvas
//! and the web decide the same things about the same graph: which handles a
//! node has, which two handles a saved edge joins, whether a dragged wire may
//! be made and as which edge, what a card says, and where cards go.
//!
//! The server stays the authority (`core::workflow`, `core::wftypes`); these
//! checks exist so the canvas can refuse a wire with a reason before the round
//! trip. A node's effective pins are never re-derived here: they are the
//! `WorkflowNode.pins` core returned, read through [`pins_of`].
//!
//! The inspector is typed per kind ([`inspector_fields`], [`build_config`]);
//! [`config_fields`] / [`apply_text`] stay as the fallback row of a key no
//! spec names.
//!
//! Left out on purpose: the palette's
//! collapsed-groups storage, the drag MIME, and the Break/Make type-editor
//! helpers that only the web's type panel uses beyond [`shape_plan`] and
//! [`type_usages`].

use naru::core::{
    WorkflowEdge, WorkflowEdgeKind, WorkflowNode, WorkflowNodeKind, WorkflowRun,
    WorkflowStepStatus, WorkflowType, WorkflowTypeField,
};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

type Kind = WorkflowNodeKind;

// ---------------------------------------------------------------------------
// Kinds and the palette
// ---------------------------------------------------------------------------

/// One palette entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindInfo {
    pub kind: Kind,
    pub label: &'static str,
    /// The default title a node dropped from the palette gets.
    pub title: &'static str,
}

const fn ki(kind: Kind, label: &'static str, title: &'static str) -> KindInfo {
    KindInfo { kind, label, title }
}

/// Palette order.
pub const NODE_KINDS: &[KindInfo] = &[
    ki(Kind::Trigger, "Trigger", "Start"),
    ki(Kind::Schedule, "Schedule", "Schedule"),
    ki(Kind::Webhook, "Webhook", "Webhook"),
    ki(Kind::TaskEvent, "Task event", "Task event"),
    ki(Kind::FileWatch, "File watch", "File watch"),
    ki(Kind::Prompt, "Prompt", "Prompt"),
    ki(Kind::Agent, "Agent", "Agent"),
    ki(Kind::Cli, "CLI tool", "Command"),
    ki(Kind::Script, "Script", "Script"),
    ki(Kind::Branch, "Branch", "Gate"),
    ki(Kind::Decide, "Decide", "Decide"),
    ki(Kind::Switch, "Switch", "Switch"),
    ki(Kind::Output, "Output", "Output"),
    ki(Kind::ParseJson, "Parse JSON", "Parse JSON"),
    ki(Kind::Variable, "Variable", "Variable"),
    ki(Kind::MapFilter, "Map / Filter", "Map / Filter"),
    ki(Kind::ForEach, "For Each", "For Each"),
    ki(Kind::Parallel, "Parallel", "Parallel"),
    ki(Kind::Join, "Join", "Join"),
    ki(Kind::Retry, "Retry", "Retry / Timeout"),
    ki(Kind::Delay, "Delay", "Delay"),
    ki(Kind::Gate, "Gate", "Approval gate"),
    ki(Kind::Trycatch, "Try / Catch", "Try / Catch"),
    ki(Kind::Subworkflow, "Sub-workflow", "Run workflow"),
    ki(Kind::Task, "Naru task", "Naru task"),
    ki(Kind::Http, "HTTP request", "HTTP request"),
    ki(Kind::Notify, "Notify", "Notify"),
    ki(Kind::Git, "Git", "Git"),
    ki(Kind::File, "Read / Write File", "File"),
    ki(Kind::Memory, "Memory Add / Search", "Memory"),
    ki(Kind::Verify, "Verify", "Verify"),
    ki(Kind::Board, "Whiteboard", "Whiteboard"),
    ki(Kind::Comment, "Comment", "Comment"),
];

/// Kinds a pin's context menu makes, not the palette.
const SHAPE_KINDS: &[KindInfo] = &[
    ki(Kind::Break, "Break", "Break"),
    ki(Kind::Make, "Make", "Make"),
];

/// The palette's groups, in palette order. Every [`NODE_KINDS`] kind is in
/// exactly one (a test holds that).
pub const PALETTE_GROUPS: &[(&str, &[Kind])] = &[
    (
        "Triggers",
        &[
            Kind::Trigger,
            Kind::Schedule,
            Kind::Webhook,
            Kind::TaskEvent,
            Kind::FileWatch,
        ],
    ),
    ("AI", &[Kind::Prompt, Kind::Agent]),
    ("Run", &[Kind::Cli, Kind::Script, Kind::Subworkflow]),
    (
        "Logic",
        &[
            Kind::Branch,
            Kind::Decide,
            Kind::Switch,
            Kind::ForEach,
            Kind::MapFilter,
            Kind::Parallel,
            Kind::Join,
        ],
    ),
    (
        "Control",
        &[Kind::Retry, Kind::Trycatch, Kind::Delay, Kind::Gate],
    ),
    ("Data", &[Kind::ParseJson, Kind::Variable, Kind::Output]),
    (
        "Actions",
        &[
            Kind::Task,
            Kind::Http,
            Kind::Notify,
            Kind::Git,
            Kind::File,
            Kind::Memory,
            Kind::Verify,
            Kind::Board,
        ],
    ),
    ("Notes", &[Kind::Comment]),
];

/// The palette entry of a kind (a break or make included).
pub fn kind_info(kind: Kind) -> KindInfo {
    NODE_KINDS
        .iter()
        .chain(SHAPE_KINDS)
        .find(|k| k.kind == kind)
        .copied()
        .expect("every kind is listed")
}

pub const PROMPT_MODELS: &[&str] = &["haiku", "sonnet", "opus"];
pub const BRANCH_OPS: &[&str] = &["contains", "regex", "score_above", "score_below", "equals"];
pub const OUTPUT_TARGETS: &[&str] = &["log", "task", "inbox", "board", "reply"];
pub const REPLY_DECISIONS: &[&str] = &["block", "allow", "context"];
pub const TRIGGER_MODES: &[&str] = &["manual", "time", "voice", "ambient", "hook"];
/// The label of a decide node's catch-all edge; no option may be it.
pub const DECIDE_FALLBACK: &str = "fallback";
/// The label of a switch node's catch-all edge; no case may be labelled it.
pub const SWITCH_DEFAULT: &str = "default";
pub const SWITCH_OPS: &[&str] = &["equals", "contains", "regex"];
pub const DEFAULT_DECIDE_THRESHOLD: f64 = 0.5;
pub const AMBIENT_EVENTS: &[&str] = &["idea", "can-help", "wake"];
pub const INBOX_KINDS: &[&str] = &["task-summary", "change-request"];
pub const GATE_DEFAULT_TIMEOUT: i64 = 3600;
pub const VERIFY_MODES: &[&str] = &["test", "browser"];
pub const FILE_OPS: &[&str] = &["read", "write"];
pub const MEMORY_OPS: &[&str] = &["add", "search"];
pub const GIT_OPS: &[&str] = &["commit", "branch", "diff"];
pub const HTTP_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE"];
pub const COMMENT_COLORS: &[&str] = &["accent", "accent2", "good", "warn", "bad", "muted"];
/// The kinds a retry or try / catch node can wrap.
pub const RETRY_WRAPPABLE: &[&str] = &["cli", "script", "prompt", "agent"];

/// The theme colour variable a kind's header is tinted with.
pub fn kind_color_var(kind: Kind) -> &'static str {
    use WorkflowNodeKind::*;
    match kind {
        Trigger | Schedule | Webhook | TaskEvent | FileWatch => "--red",
        Output => "--green",
        Branch | Decide => "--violet",
        Agent => "--magenta",
        Comment => "--muted",
        Switch | Task | Http | Notify | Board | Git | File | Memory | Verify => "--green",
        ParseJson | Variable | MapFilter | ForEach => "--amber",
        Parallel | Join | Retry | Delay | Gate | Trycatch | Subworkflow => "--amber",
        _ => "--cyan",
    }
}

/// The config a node of `kind` is created with, one the server accepts as it
/// is, so a palette drop never fails on an empty field. A script node has no
/// honest default: it gets `script` or the placeholder `unset`; an agent node
/// likewise gets `agent` or `unset`. A sub-workflow has no placeholder: the store
/// resolves its `workflow` at creation, so the caller must pass an existing
/// workflow's name (without one it gets `unset`, which the store refuses).
pub fn default_config(
    kind: Kind,
    script: Option<&str>,
    agent: Option<&str>,
    workflow: Option<&str>,
) -> Value {
    use serde_json::json;
    match kind {
        Kind::Trigger => json!({"mode": "manual"}),
        Kind::Schedule => json!({"every_minutes": 60}),
        Kind::Webhook | Kind::ParseJson => json!({}),
        Kind::TaskEvent => json!({"event": "created"}),
        Kind::FileWatch => json!({"path": "unset", "event": "any"}),
        Kind::Prompt => {
            json!({"model": "haiku", "thinking": false, "prompt": "Summarise the input in one line."})
        }
        Kind::Agent => json!({"agent": agent.unwrap_or("unset"), "prompt": "Review the input."}),
        Kind::Cli => json!({"command": "cat"}),
        Kind::Script => json!({"script": script.unwrap_or("unset"), "values": {}}),
        Kind::Branch => json!({"op": "contains", "value": "yes"}),
        Kind::Decide => json!({
            "question": "Which one fits? {input}",
            "options": ["yes", "no"],
            "threshold": DEFAULT_DECIDE_THRESHOLD,
        }),
        Kind::Switch => json!({
            "op": "equals",
            "cases": [{"match": "a", "label": "a"}, {"match": "b", "label": "b"}],
        }),
        Kind::Output => json!({"target": "log", "log": "default"}),
        Kind::Break | Kind::Make => json!({"struct": ""}),
        Kind::Variable => json!({"op": "set", "name": "var"}),
        Kind::MapFilter => json!({"mode": "map", "expr": "{item}"}),
        Kind::ForEach => json!({"body": "echo \"$1\""}),
        Kind::Parallel => json!({"outputs": PARALLEL_DEFAULT}),
        Kind::Join => json!({"inputs": JOIN_DEFAULT}),
        Kind::Delay => json!({"seconds": 5}),
        Kind::Gate => json!({"timeout_secs": GATE_DEFAULT_TIMEOUT}),
        Kind::Subworkflow => json!({"workflow": workflow.unwrap_or("unset")}),
        Kind::Task => json!({"action": "create", "project": "unset"}),
        Kind::Http => json!({"method": "GET", "url": "http://127.0.0.1/"}),
        Kind::Notify => json!({"mode": "phone"}),
        Kind::Git => json!({"op": "commit", "message": "Update"}),
        Kind::File => json!({"op": "read", "path": "notes.txt"}),
        Kind::Memory => json!({"op": "add"}),
        Kind::Verify => json!({"mode": "test", "command": "true"}),
        Kind::Comment => json!({"color": "accent"}),
        Kind::Board => json!({"kind": "markdown"}),
        Kind::Trycatch => json!({"wrap": {"kind": "cli", "config": {"command": "cat"}}}),
        Kind::Retry => json!({
            "wrap": {"kind": "cli", "config": {"command": "cat"}},
            "attempts": 3,
            "backoff_ms": 1000,
            "backoff_factor": 2,
            "timeout_secs": 60,
        }),
    }
}

// ---------------------------------------------------------------------------
// Config reading and the card's summary line
// ---------------------------------------------------------------------------

/// JavaScript's `String(v)` for a config value (`undefined`/`null` is empty).
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// `str(config, key)`: the value as text, empty when absent.
fn cstr(config: &Value, key: &str) -> String {
    config.get(key).map(js_string).unwrap_or_default()
}

/// `a || b` over strings.
fn or(a: String, b: &str) -> String {
    if a.is_empty() { b.to_string() } else { a }
}

/// Whether a config value is JS-truthy.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(_) => true,
    }
}

/// One line, whitespace collapsed, cut to `max` characters with an ellipsis.
fn clip(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        let mut s: String = one.chars().take(max - 1).collect();
        s.push('…');
        s
    }
}

/// The strings in a config list, whatever else it holds.
fn option_list(raw: Option<&Value>) -> Vec<String> {
    match raw {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|o| o.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// A switch case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchCase {
    pub match_: String,
    pub label: String,
}

/// A switch node's cases, whatever else its config holds.
pub fn case_list(config: &Value) -> Vec<SwitchCase> {
    match config.get("cases") {
        Some(Value::Array(a)) => a
            .iter()
            .filter(|c| c.is_object())
            .map(|c| SwitchCase {
                match_: c.get("match").and_then(Value::as_str).unwrap_or("").into(),
                label: c.get("label").and_then(Value::as_str).unwrap_or("").into(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn op_text(op: &str) -> &str {
    match op {
        "contains" => "contains",
        "regex" => "matches",
        "score_above" => "score >",
        "score_below" => "score <",
        "equals" => "=",
        other => other,
    }
}

fn wrap_kind(config: &Value) -> String {
    config
        .get("wrap")
        .and_then(|w| w.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_string()
}

/// The muted one-line summary under a card's title ("Haiku · prompt",
/// "score > 0.8"). Total: a malformed config summarises as what it has.
pub fn summarize(kind: Kind, config: &Value) -> String {
    let s = |k: &str| cstr(config, k);
    match kind {
        Kind::Trigger => {
            let mode = or(s("mode"), "manual");
            if mode == "time" {
                return format!("every {} min", or(s("every_minutes"), "?"));
            }
            if mode == "ambient" {
                let events = option_list(config.get("events"));
                let list = if events.is_empty() {
                    "?".to_string()
                } else {
                    events.join(", ")
                };
                return format!("ambient · {list}");
            }
            let phrase = s("phrase");
            if phrase.is_empty() {
                mode
            } else {
                format!("{mode} · “{}”", clip(&phrase, 24))
            }
        }
        Kind::Schedule => {
            let cron = s("cron");
            if cron.is_empty() {
                format!("every {} min", or(s("every_minutes"), "?"))
            } else {
                format!("cron {} UTC", clip(&cron, 24))
            }
        }
        Kind::Webhook => format!("POST → {}", or(s("type"), "any")),
        Kind::FileWatch => format!(
            "{} · {}",
            or(s("event"), "any"),
            or(clip(&s("path"), 28), "no path")
        ),
        Kind::TaskEvent => {
            let event = or(s("event"), "created");
            let wher = or(s("project"), "any project");
            if event == "created" {
                return format!("created · {wher}");
            }
            let status = s("status");
            let what = if event == "status" {
                if status.is_empty() {
                    "status change".to_string()
                } else {
                    format!("status → {status}")
                }
            } else if status.is_empty() {
                "any change".to_string()
            } else {
                format!("any → {status}")
            };
            format!("{what} · {wher}")
        }
        Kind::Prompt => {
            let model = or(s("model"), "?");
            let name = if model.starts_with("local:") {
                model
            } else {
                let mut c = model.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => model,
                }
            };
            let thinking = if config.get("thinking") == Some(&Value::Bool(true)) {
                " · thinking"
            } else {
                ""
            };
            format!("{name}{thinking} · prompt")
        }
        Kind::Agent => format!(
            "{} · {}",
            or(clip(&s("agent"), 20), "unset"),
            or(s("model"), "default")
        ),
        Kind::Cli => or(clip(&s("command"), 34), "no command"),
        Kind::Script => format!("script {}", or(clip(&s("script"), 28), "unset")),
        Kind::Branch => {
            let op = or(s("op"), "contains");
            format!("{} {}", op_text(&op), clip(&s("value"), 24))
                .trim()
                .to_string()
        }
        Kind::Decide => {
            let options = option_list(config.get("options"));
            let t = or(s("threshold"), &DEFAULT_DECIDE_THRESHOLD.to_string());
            format!(
                "{} · ≥ {t}",
                or(clip(&options.join(" | "), 28), "no options")
            )
        }
        Kind::Switch => {
            let labels: Vec<String> = case_list(config)
                .into_iter()
                .map(|k| {
                    if k.label.is_empty() {
                        k.match_
                    } else {
                        k.label
                    }
                })
                .collect();
            let op = or(s("op"), "equals");
            if labels.is_empty() {
                "no cases".to_string()
            } else {
                format!("{op} {}", clip(&labels.join(" | "), 28))
            }
        }
        Kind::Output => {
            let target = or(s("target"), "log");
            match target.as_str() {
                "log" => format!("log · {}", or(s("log"), "default")),
                "task" => format!("task · {}", or(s("project"), "?")),
                "inbox" => format!("inbox · task {}", or(s("task_id"), "?")),
                "reply" => format!("reply · {}", or(s("decision"), "?")),
                _ => {
                    let title = s("title");
                    if title.is_empty() {
                        "board".to_string()
                    } else {
                        format!("board · {}", clip(&title, 24))
                    }
                }
            }
        }
        Kind::Break => format!("splits {}", or(s("struct"), "?")),
        Kind::Make => format!("builds {}", or(s("struct"), "?")),
        Kind::ParseJson => format!("JSON → {}", or(s("type"), "any")),
        Kind::Variable => format!("{} {}", or(s("op"), "set"), or(s("name"), "?")),
        Kind::MapFilter => format!("{} · {}", or(s("mode"), "map"), or(s("expr"), "?")),
        Kind::ForEach => {
            let body = s("body");
            let line = body
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string())
                .unwrap_or_default();
            format!("for each · {}", or(line, "?"))
        }
        Kind::Parallel => "fan out".into(),
        Kind::Join => "wait for all".into(),
        Kind::Delay => match (config.get("until"), config.get("seconds")) {
            (Some(Value::String(u)), _) if !u.is_empty() => format!("until {u}"),
            (_, Some(Value::Number(n))) => {
                format!("wait {}s", js_string(&Value::Number(n.clone())))
            }
            _ => "unset".into(),
        },
        Kind::Gate => format!(
            "{} · {}s",
            or(s("message"), "approval"),
            or(s("timeout_secs"), &GATE_DEFAULT_TIMEOUT.to_string())
        ),
        Kind::Subworkflow => or(s("workflow"), "pick a workflow"),
        Kind::Task => {
            let action = or(s("action"), "create");
            let target = if action == "create" {
                s("project")
            } else {
                format!("#{}", s("task"))
            };
            format!("{action} · {}", or(target, "?"))
        }
        Kind::Http => http_summary(config),
        Kind::Notify => {
            let mode = if s("mode") == "speak" {
                "speak"
            } else {
                "phone"
            };
            let msg: String = s("message").chars().take(30).collect();
            format!("{mode} · {}", or(msg, "the input"))
        }
        Kind::File => file_summary(config),
        Kind::Memory => memory_summary(config),
        Kind::Verify => verify_summary(config),
        Kind::Comment => clip(&s("text"), 60),
        Kind::Board => {
            let k = if s("kind") == "html" {
                "html"
            } else {
                "markdown"
            };
            let what = or(s("title"), &s("body"));
            format!("{k} · {}", or(clip(&what, 30), "the input"))
        }
        Kind::Git => {
            let op = or(s("op"), "commit");
            format!("{op} · {}", or(clip(&s("cwd"), 24), "the project"))
        }
        Kind::Trycatch => format!("try {} · ok / caught", wrap_kind(config)),
        Kind::Retry => {
            let mut parts = vec![format!("retry ×{}", or(s("attempts"), "1"))];
            if truthy(config.get("backoff_ms")) {
                parts.push(format!(
                    "{}ms ×{}",
                    s("backoff_ms"),
                    or(s("backoff_factor"), "1")
                ));
            }
            if truthy(config.get("timeout_secs")) {
                parts.push(format!("{}s timeout", s("timeout_secs")));
            }
            format!("{} · {}", parts.join(" · "), wrap_kind(config))
        }
    }
}

/// `GET host/path` for an http node's card.
pub fn http_summary(config: &Value) -> String {
    let method = or(cstr(config, "method"), "GET");
    let url = cstr(config, "url");
    let lower = url.to_ascii_lowercase();
    let url = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        &url[..]
    };
    format!("{method} {}", or(url.to_string(), "unset"))
}

/// A file node's card line: `read · path`, `write · path · append`.
pub fn file_summary(config: &Value) -> String {
    let op = if cstr(config, "op") == "write" {
        "write"
    } else {
        "read"
    };
    let path = or(clip(&cstr(config, "path"), 28), "unset");
    let append = if op == "write" && config.get("append") == Some(&Value::Bool(true)) {
        " · append"
    } else {
        ""
    };
    format!("{op} · {path}{append}")
}

/// A memory node's card line: `add · text`, `search · query`.
pub fn memory_summary(config: &Value) -> String {
    let search = cstr(config, "op") == "search";
    let body = or(
        clip(&cstr(config, if search { "query" } else { "text" }), 28),
        "(empty)",
    );
    format!("{} · {body}", if search { "search" } else { "add" })
}

/// A verify node's card line: `test · command`.
pub fn verify_summary(config: &Value) -> String {
    let mode = if cstr(config, "mode") == "browser" {
        "browser"
    } else {
        "test"
    };
    format!(
        "{mode} · {}",
        or(clip(&cstr(config, "command"), 28), "unset")
    )
}

// ---------------------------------------------------------------------------
// Which handles a node has (config rules)
// ---------------------------------------------------------------------------

/// The `branch` of a failure exit: an edge any node may leave on, active only
/// when that node fails.
pub const FAILURE_BRANCH: &str = "failure";
const GATE_HANDLES: [&str; 2] = ["approved", "rejected"];
const TRYCATCH_HANDLES: [&str; 2] = ["ok", "caught"];
/// A parallel node's output labels when its config names none.
pub const PARALLEL_DEFAULT: [&str; 2] = ["1", "2"];
/// A join node's input labels when its config names none.
pub const JOIN_DEFAULT: [&str; 2] = ["1", "2"];

/// Whether an edge leaving a node of `kind` must carry a label.
pub fn edge_needs_branch(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Branch | Kind::Decide | Kind::Switch | Kind::Gate | Kind::Trycatch
    )
}

/// Whether a node of `kind` draws a failure exit: every node with flow
/// handles, not a comment box nor a break/make (data only).
pub fn has_failure_exit(kind: Kind) -> bool {
    !matches!(kind, Kind::Comment | Kind::Break | Kind::Make)
}

/// Whether a node of `kind` takes incoming connections.
pub fn has_input(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::Comment
            | Kind::Trigger
            | Kind::Schedule
            | Kind::Webhook
            | Kind::TaskEvent
            | Kind::FileWatch
    )
}

/// Whether a node of `kind` offers outgoing connections.
pub fn has_output(kind: Kind) -> bool {
    !matches!(kind, Kind::Output | Kind::Comment)
}

/// A parallel node's output labels, in the order they are drawn.
pub fn parallel_outputs(config: &Value) -> Vec<String> {
    match config.get("outputs") {
        Some(Value::Array(_)) => option_list(config.get("outputs")),
        _ => PARALLEL_DEFAULT.iter().map(|s| s.to_string()).collect(),
    }
}

/// A join node's input labels, in the order they are drawn.
pub fn join_inputs(config: &Value) -> Vec<String> {
    match config.get("inputs") {
        Some(Value::Array(_)) => option_list(config.get("inputs")),
        _ => JOIN_DEFAULT.iter().map(|s| s.to_string()).collect(),
    }
}

/// The input an exec edge into a join lands on: its `to_pin`, else the first
/// input. `None` when the join has no inputs.
pub fn join_input_of(inputs: &[String], to_pin: Option<&str>) -> Option<String> {
    match to_pin {
        Some(p) if inputs.iter().any(|i| i == p) => Some(p.to_string()),
        _ => inputs.first().cloned(),
    }
}

/// The layout order of an edge into a join: its input's place among the inputs.
pub fn join_edge_order(kind: Kind, config: &Value, to_pin: Option<&str>) -> Option<i64> {
    if kind != Kind::Join {
        return None;
    }
    let inputs = join_inputs(config);
    let want = join_input_of(&inputs, to_pin)?;
    inputs.iter().position(|i| *i == want).map(|i| i as i64)
}

/// The inputs of the join `id` an exec edge enters.
pub fn used_input_labels(edges: &[WorkflowEdge], id: i64, labels: &[String]) -> HashSet<String> {
    edges
        .iter()
        .filter(|e| e.to_node == id && e.kind == WorkflowEdgeKind::Exec)
        .filter_map(|e| join_input_of(labels, e.to_pin.as_deref()))
        .collect()
}

/// The layout order of an edge leaving a parallel node on `branch` (a failure
/// edge last).
pub fn parallel_edge_order(kind: Kind, config: &Value, branch: Option<&str>) -> Option<i64> {
    if kind != Kind::Parallel {
        return None;
    }
    let branch = branch?;
    let labels = parallel_outputs(config);
    Some(
        labels
            .iter()
            .position(|l| l == branch)
            .unwrap_or(labels.len()) as i64,
    )
}

/// The labels of the parallel node `id` an exec edge leaves on; a legacy edge
/// with no branch uses the first.
pub fn used_output_labels(edges: &[WorkflowEdge], id: i64, labels: &[String]) -> HashSet<String> {
    let mut used = HashSet::new();
    for e in edges {
        if e.from_node != id || e.kind != WorkflowEdgeKind::Exec {
            continue;
        }
        match &e.branch {
            Some(b) => {
                used.insert(b.clone());
            }
            None => {
                if let Some(first) = labels.first() {
                    used.insert(first.clone());
                }
            }
        }
    }
    used
}

/// The label "add output" appends: the lowest positive integer not in use.
pub fn next_output_label(labels: &[String]) -> String {
    let mut n = 1;
    while labels.iter().any(|l| *l == n.to_string()) {
        n += 1;
    }
    n.to_string()
}

/// Whether `label` may be removed from a parallel or join node: at least two
/// must remain, and one an edge still uses is refused by the server.
pub fn can_remove_output(labels: &[String], used: &HashSet<String>, label: &str) -> bool {
    labels.len() > 2 && !used.contains(label)
}

/// The labelled source handles a node offers, in the order they are drawn:
/// `true`/`false` on a branch, one per option plus `fallback` on a decide,
/// one per case plus `default` on a switch, `approved`/`rejected` on a gate,
/// `ok`/`caught` on a try / catch, the outputs of a parallel, none elsewhere.
pub fn source_handles(kind: Kind, config: &Value) -> Vec<String> {
    match kind {
        Kind::Branch => vec!["true".into(), "false".into()],
        Kind::Decide => {
            let mut v = option_list(config.get("options"));
            v.push(DECIDE_FALLBACK.into());
            v
        }
        Kind::Switch => {
            let mut v: Vec<String> = case_list(config)
                .into_iter()
                .map(|k| {
                    if k.label.is_empty() {
                        k.match_
                    } else {
                        k.label
                    }
                })
                .collect();
            v.push(SWITCH_DEFAULT.into());
            v
        }
        Kind::Gate => GATE_HANDLES.iter().map(|s| s.to_string()).collect(),
        Kind::Trycatch => TRYCATCH_HANDLES.iter().map(|s| s.to_string()).collect(),
        Kind::Parallel => parallel_outputs(config),
        _ => Vec::new(),
    }
}

/// The `branch` an edge dragged from `handle` of a node of `kind` carries:
/// `failure` from any node's failure exit, else the handle's own id on a
/// branch/decide/switch/gate/trycatch/parallel node (with that kind's default),
/// nothing anywhere else.
pub fn branch_for_handle(kind: Kind, handle: Option<&str>) -> Option<String> {
    if handle == Some(FAILURE_BRANCH) {
        return Some(FAILURE_BRANCH.into());
    }
    let h = handle.filter(|h| !h.is_empty());
    match kind {
        Kind::Branch => Some(if h == Some("false") { "false" } else { "true" }.into()),
        Kind::Decide => Some(h.unwrap_or(DECIDE_FALLBACK).into()),
        Kind::Switch => Some(h.unwrap_or(SWITCH_DEFAULT).into()),
        Kind::Gate => Some(
            if h == Some("rejected") {
                "rejected"
            } else {
                "approved"
            }
            .into(),
        ),
        Kind::Trycatch => Some(if h == Some("caught") { "caught" } else { "ok" }.into()),
        Kind::Parallel => Some(h.unwrap_or(PARALLEL_DEFAULT[0]).into()),
        _ => None,
    }
}

/// The CSS-class-like tag an edge label colours with: only the two branch
/// verdicts and the failure exit have one (`wf-edge-<branch>`), else empty.
pub fn edge_label_class(branch: Option<&str>) -> String {
    match branch {
        Some(b @ ("true" | "false" | FAILURE_BRANCH)) => format!("wf-edge-{b}"),
        _ => String::new(),
    }
}

/// A sample JSON body for a webhook node's `curl` line, by its body type.
pub fn webhook_sample(ty: &str) -> &'static str {
    if ty.starts_with("list<") {
        return "[]";
    }
    match ty {
        "string" => "\"text\"",
        "number" => "1",
        "bool" => "true",
        "any" | "" => "{\"hello\":\"world\"}",
        _ => "{}",
    }
}

/// The values a key of a kind's config may take, where the web offers a fixed
/// list (a `<select>`); `None` for free text.
pub fn choices(kind: Kind, key: &str) -> Option<&'static [&'static str]> {
    Some(match (kind, key) {
        (Kind::Trigger, "mode") => TRIGGER_MODES,
        (Kind::Prompt | Kind::Agent, "model") => PROMPT_MODELS,
        (Kind::Branch, "op") => BRANCH_OPS,
        (Kind::Switch, "op") => SWITCH_OPS,
        (Kind::Output, "target") => OUTPUT_TARGETS,
        (Kind::Output, "decision") => REPLY_DECISIONS,
        (Kind::Output, "kind") => INBOX_KINDS,
        (Kind::Variable, "op") => &["set", "get"],
        (Kind::MapFilter, "mode") => &["map", "filter"],
        (Kind::FileWatch, "event") => &["any", "created", "modified", "deleted"],
        (Kind::TaskEvent, "event") => &["created", "status", "any"],
        (Kind::Http, "method") => HTTP_METHODS,
        (Kind::Notify, "mode") => &["phone", "speak"],
        (Kind::Board, "kind") => &["markdown", "html"],
        (Kind::Git, "op") => GIT_OPS,
        (Kind::File, "op") => FILE_OPS,
        (Kind::Memory, "op") => MEMORY_OPS,
        (Kind::Verify, "mode") => VERIFY_MODES,
        (Kind::Comment, "color") => COMMENT_COLORS,
        (Kind::Task, "action") => &["create", "update", "read"],
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// The generic inspector: config fields and applying an edit
// ---------------------------------------------------------------------------

/// How an inspector field is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Number,
    Bool,
    /// An array, object or null, edited as JSON text.
    Json,
}

/// One top-level key of a node's config, as the inspector shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: String,
    pub kind: FieldKind,
    /// The text a control holds (a [`FieldKind::Bool`] holds `flag` instead).
    pub text: String,
    pub flag: bool,
}

/// The inspector's rows for a config: one per top-level key, in key order.
/// An object-less config has none.
pub fn config_fields(config: &Value) -> Vec<Field> {
    let Some(map) = config.as_object() else {
        return Vec::new();
    };
    map.iter()
        .map(|(key, v)| {
            let (kind, text, flag) = match v {
                Value::String(s) => (FieldKind::Text, s.clone(), false),
                Value::Number(_) => (FieldKind::Number, js_string(v), false),
                Value::Bool(b) => (FieldKind::Bool, String::new(), *b),
                other => (
                    FieldKind::Json,
                    serde_json::to_string_pretty(other).unwrap_or_default(),
                    false,
                ),
            };
            Field {
                key: key.clone(),
                kind,
                text,
                flag,
            }
        })
        .collect()
}

fn object_of(config: &Value) -> Map<String, Value> {
    config.as_object().cloned().unwrap_or_default()
}

/// The config with `key` set from edited text. A number that does not parse
/// and JSON that does not read are an error naming the key; the server checks
/// the rest when the config is saved.
pub fn apply_text(config: &Value, key: &str, kind: FieldKind, text: &str) -> Result<Value, String> {
    let value = match kind {
        FieldKind::Text => Value::String(text.to_string()),
        FieldKind::Bool => Value::Bool(matches!(text.trim(), "true" | "yes" | "on" | "1")),
        FieldKind::Number => {
            let t = text.trim();
            if let Ok(i) = t.parse::<i64>() {
                Value::from(i)
            } else {
                match t.parse::<f64>().ok().filter(|f| f.is_finite()) {
                    Some(f) => Value::from(f),
                    None => return Err(format!("{key} must be a number")),
                }
            }
        }
        FieldKind::Json => {
            serde_json::from_str(text).map_err(|e| format!("{key} is not valid JSON: {e}"))?
        }
    };
    let mut map = object_of(config);
    map.insert(key.to_string(), value);
    Ok(Value::Object(map))
}

// ---------------------------------------------------------------------------
// The typed inspector: per-kind field specs (WorkflowCanvas.tsx `NodeInspector`,
// workflowConfig.ts `draftFromConfig` / `buildConfig`)
// ---------------------------------------------------------------------------

/// Where a [`Control::Picker`] gets its options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Script,
    Agent,
    /// Every workflow but this one.
    Workflow,
    /// `any`, the primitives, lists of them, and the workflow's types (and
    /// lists of those).
    BodyType,
    /// `text` and the workflow's types.
    ResultType,
}

/// A button row whose chosen value is computed from the config (and whose
/// click rewrites several keys), as the web's schedule "repeat", delay "wait"
/// and prompt "model" selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Derived {
    /// `interval` / `cron`.
    Repeat,
    /// `duration` / `until`.
    Wait,
    /// A model name, or `local` (`local:<name>`).
    Model,
}

/// How a field is edited.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    /// One line, trimmed; blank removes the key (unless required).
    Text,
    /// One line, kept as typed; only an empty box removes the key.
    Raw,
    /// One line, kept as typed; blank (only whitespace) removes the key.
    Loose,
    /// A text area, kept as typed; only an empty box removes the key.
    Verbatim,
    /// A text area, kept as typed; blank (only whitespace) removes the key.
    Multiline,
    /// A whole number in `min..=max`; blank removes the key (unless required).
    Int(i64, i64),
    /// A number in `min..=max`; blank removes the key.
    Float(f64, f64),
    /// A switch. The key is written only when it differs from `default`,
    /// unless `always`.
    Toggle {
        default: bool,
        always: bool,
    },
    /// Buttons; `""` is the "none" button (it removes the key).
    Choice(&'static [&'static str]),
    /// Check boxes over a vocabulary (a string array, in vocabulary order).
    Checks(&'static [&'static str]),
    /// A string array, one item per line.
    Lines,
    /// A string array, split on whitespace.
    Words,
    /// An object of strings as `Name: value` lines.
    Headers,
    /// An object of strings as `name=value` lines (always written).
    Values,
    /// Any JSON value, as text: the fallback for a structure the web edits
    /// with a widget that is not ported.
    Json,
    /// A JSON object, as text.
    JsonObject,
    /// Buttons over live data; an unknown current value shows as
    /// `<x> (missing)`.
    Picker(Source),
    Derived(Derived),
    /// The name after `local:` in a `model`.
    LocalName,
    /// A read-only paragraph (the spec's hint; `{workflow}` and `{struct}`
    /// are filled in).
    Note,
}

/// A condition on the config that decides whether a field shows. Reads the
/// structural config (not unsaved text), so typing never moves a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    /// The key's string (or the default when it has none) is one of these.
    Is(&'static str, &'static str, &'static [&'static str]),
    /// ...is none of these.
    IsNot(&'static str, &'static str, &'static [&'static str]),
    Has(&'static str),
    Lacks(&'static str),
    /// The key's string starts with this.
    Prefix(&'static str, &'static str),
}

/// One control of a kind's inspector. A field is addressed by `id` (the AX
/// id suffix, unique among the visible fields of a kind) and edits the config
/// at `key` (a dotted path; empty for a field that edits none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldSpec {
    pub id: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub control: Control,
    /// All must hold for the field to show; a hidden field's key is dropped
    /// from the saved config (as the web's `buildConfig` does).
    pub vis: &'static [Cond],
    pub required: bool,
    /// The message for a blank required field or a number that does not fit.
    pub err: &'static str,
    /// What a missing key reads as, and what a choice or picker holds when
    /// the key is absent (a number box shows it as its text).
    pub def: &'static str,
    /// A value equal to `def` removes the key.
    pub omit: bool,
}

const fn f(
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    control: Control,
) -> FieldSpec {
    FieldSpec {
        id,
        key: id,
        label,
        hint,
        control,
        vis: &[],
        required: false,
        err: "",
        def: "",
        omit: false,
    }
}

impl FieldSpec {
    const fn key(self, key: &'static str) -> Self {
        FieldSpec { key, ..self }
    }
    const fn when(self, vis: &'static [Cond]) -> Self {
        FieldSpec { vis, ..self }
    }
    const fn req(self, err: &'static str) -> Self {
        FieldSpec {
            required: true,
            err,
            ..self
        }
    }
    const fn err(self, err: &'static str) -> Self {
        FieldSpec { err, ..self }
    }
    const fn def(self, def: &'static str) -> Self {
        FieldSpec { def, ..self }
    }
    const fn omit(self) -> Self {
        FieldSpec { omit: true, ..self }
    }
}

const TASK_STATUSES: &[&str] = &["", "backlog", "todo", "in_progress", "done", "cancelled"];
const TASK_PRIORITIES: &[&str] = &["", "low", "medium", "high"];
const TASK_EVENTS: &[&str] = &["created", "status", "any"];
const FILE_EVENTS: &[&str] = &["any", "created", "modified", "deleted"];
const AGENT_MODELS: &[&str] = &["", "haiku", "sonnet", "opus"];

const ERR_EVERY: &str = "every minutes must be a whole number from 1 to 10080";
const ERR_T3600: &str = "timeout must be a whole number of seconds from 1 to 3600";
const ERR_CRON_EMPTY: &str =
    "cron needs 5 fields (minute hour day-of-month month day-of-week), got 0";
const ERR_UNTIL: &str = "until must be HH:MM or 2026-10-17T14:30:00Z (UTC)";

const V_TIME: &[Cond] = &[Cond::Is("mode", "manual", &["time"])];
const V_AMBIENT: &[Cond] = &[Cond::Is("mode", "manual", &["ambient"])];
const V_HOOK: &[Cond] = &[Cond::Is("mode", "manual", &["hook"])];
const V_EVENT_STATUS: &[Cond] = &[Cond::IsNot("event", "created", &["created"])];
const V_NO_CRON: &[Cond] = &[Cond::Lacks("cron")];
const V_CRON: &[Cond] = &[Cond::Has("cron")];
const V_LOCAL: &[Cond] = &[Cond::Prefix("model", "local:")];
const V_RESULT_TYPED: &[Cond] = &[Cond::IsNot("result_type", "text", &["text"])];
const V_OP_SCORE: &[Cond] = &[Cond::Is("op", "contains", &["score_above", "score_below"])];
const V_OP_REGEX: &[Cond] = &[Cond::Is("op", "contains", &["regex"])];
const V_OP_PLAIN: &[Cond] = &[Cond::IsNot(
    "op",
    "contains",
    &["score_above", "score_below", "regex"],
)];
const V_TARGET_LOG: &[Cond] = &[Cond::Is("target", "log", &["log"])];
const V_TARGET_TASK: &[Cond] = &[Cond::Is("target", "log", &["task"])];
const V_TARGET_INBOX: &[Cond] = &[Cond::Is("target", "log", &["inbox"])];
const V_TARGET_REPLY: &[Cond] = &[Cond::Is("target", "log", &["reply"])];
const V_TARGET_BOARD: &[Cond] = &[Cond::Is("target", "log", &["board"])];
const V_VAR_GET: &[Cond] = &[Cond::Is("op", "set", &["get"])];
const V_VAR_SET: &[Cond] = &[Cond::IsNot("op", "set", &["get"])];
const V_FILTER: &[Cond] = &[Cond::Is("mode", "map", &["filter"])];
const V_MAP: &[Cond] = &[Cond::IsNot("mode", "map", &["filter"])];
const V_UNTIL: &[Cond] = &[Cond::Has("until")];
const V_NO_UNTIL: &[Cond] = &[Cond::Lacks("until")];
const V_ACT_CREATE: &[Cond] = &[Cond::Is("action", "create", &["create"])];
const V_ACT_TASK: &[Cond] = &[Cond::IsNot("action", "create", &["create"])];
const V_ACT_WRITES: &[Cond] = &[Cond::IsNot("action", "create", &["read"])];
const V_ACT_UPDATE: &[Cond] = &[Cond::Is("action", "create", &["update"])];
const V_HTTP_BODY: &[Cond] = &[Cond::Is("method", "GET", &["POST", "PUT", "PATCH"])];
const V_PHONE: &[Cond] = &[Cond::IsNot("mode", "phone", &["speak"])];
const V_GIT_COMMIT: &[Cond] = &[Cond::Is("op", "commit", &["commit"])];
const V_GIT_BRANCH: &[Cond] = &[Cond::Is("op", "commit", &["branch"])];
const V_GIT_DIFF: &[Cond] = &[Cond::Is("op", "commit", &["diff"])];
const V_FILE_WRITE: &[Cond] = &[Cond::Is("op", "read", &["write"])];
const V_MEM_ADD: &[Cond] = &[Cond::Is("op", "add", &["add"])];
const V_MEM_SEARCH: &[Cond] = &[Cond::Is("op", "add", &["search"])];
const V_BROWSER: &[Cond] = &[Cond::Is("mode", "test", &["browser"])];

const TRIGGER_FIELDS: &[FieldSpec] = &[
    f("mode", "mode", "", Control::Choice(TRIGGER_MODES)).def("manual"),
    f(
        "every_minutes",
        "every (minutes)",
        "1 to 10080; run by serve --watch-workflows",
        Control::Int(1, 10080),
    )
    .when(V_TIME)
    .req(ERR_EVERY),
    f(
        "events",
        "events",
        "which ambient-engine events run this workflow",
        Control::Checks(AMBIENT_EVENTS),
    )
    .when(V_AMBIENT)
    .req("an ambient trigger needs at least one event"),
    f(
        "hook",
        "",
        "Claude Code hook: put `naru workflow run {workflow} --hook` in its settings.",
        Control::Note,
    )
    .key("")
    .when(V_HOOK),
    f(
        "phrase",
        "phrase",
        "what a spoken request says to run it (optional)",
        Control::Text,
    ),
];

const TASK_EVENT_FIELDS: &[FieldSpec] = &[
    f(
        "event",
        "event",
        "a task being created, changing status, or either",
        Control::Choice(TASK_EVENTS),
    )
    .def("created"),
    f(
        "status",
        "status",
        "Only fire when the task lands in this status.",
        Control::Choice(TASK_STATUSES),
    )
    .when(V_EVENT_STATUS),
    f(
        "project",
        "project",
        "id or name; blank = every project",
        Control::Text,
    ),
];

const FILE_WATCH_FIELDS: &[FieldSpec] = &[
    f(
        "path",
        "path",
        "file or folder; checked on each workflow tick, so a create-and-delete between ticks is missed",
        Control::Text,
    )
    .req("path required"),
    f(
        "event",
        "event",
        "what counts as a change",
        Control::Choice(FILE_EVENTS),
    )
    .def("any"),
];

const SCHEDULE_FIELDS: &[FieldSpec] = &[
    f(
        "repeat",
        "repeat",
        "UTC; run by serve --watch-workflows",
        Control::Derived(Derived::Repeat),
    )
    .key(""),
    f(
        "every_minutes",
        "every (minutes)",
        "1 to 10080",
        Control::Int(1, 10080),
    )
    .when(V_NO_CRON)
    .req(ERR_EVERY),
    f(
        "cron",
        "cron",
        "UTC, 5 fields: minute hour day-of-month month day-of-week",
        Control::Text,
    )
    .when(V_CRON)
    .req(ERR_CRON_EMPTY),
];

const PROMPT_FIELDS: &[FieldSpec] = &[
    f("model", "model", "", Control::Derived(Derived::Model)).def("haiku"),
    f(
        "model-name",
        "local model name",
        "run with ollama; thinking is ignored",
        Control::LocalName,
    )
    .key("model")
    .when(V_LOCAL),
    f(
        "thinking",
        "thinking",
        "",
        Control::Toggle {
            default: false,
            always: true,
        },
    ),
    f(
        "prompt",
        "prompt",
        "the node's input follows it after a blank line",
        Control::Multiline,
    )
    .req("the prompt cannot be empty"),
    f(
        "timeout_secs",
        "timeout (seconds)",
        "1 to 3600, default 600",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

const AGENT_FIELDS: &[FieldSpec] = &[
    f("agent", "agent", "", Control::Picker(Source::Agent)).req("pick an agent"),
    f(
        "prompt",
        "prompt",
        "{input} is replaced by the node's input; else it follows after a blank line",
        Control::Multiline,
    )
    .req("the prompt cannot be empty"),
    f("model", "model", "", Control::Choice(AGENT_MODELS)),
    f(
        "timeout_secs",
        "timeout (seconds)",
        "1 to 3600, default 600",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
    f(
        "result_type",
        "result type",
        "text, or a type from the Types card; a reply that does not fit fails the node",
        Control::Picker(Source::ResultType),
    )
    .def("text")
    .omit(),
    f(
        "retry",
        "retry once on an invalid reply",
        "",
        Control::Toggle {
            default: true,
            always: false,
        },
    )
    .when(V_RESULT_TYPED),
];

const CLI_FIELDS: &[FieldSpec] = &[
    f(
        "command",
        "command",
        "bash -c, verbatim; the input is on stdin and $NARU_INPUT",
        Control::Multiline,
    )
    .req("the command cannot be empty"),
    f(
        "timeout_secs",
        "timeout (seconds)",
        "1 to 86400, default 600",
        Control::Int(1, 86400),
    )
    .err("timeout must be a whole number of seconds from 1 to 86400"),
];

const SCRIPT_FIELDS: &[FieldSpec] = &[
    f("script", "script", "", Control::Picker(Source::Script)).req("pick a script"),
    f(
        "values",
        "values",
        "A value may contain `{input}`, replaced by this node's input text.",
        Control::Values,
    ),
];

const BRANCH_FIELDS: &[FieldSpec] = &[
    f("op", "operator", "", Control::Choice(BRANCH_OPS)).def("contains"),
    f(
        "value",
        "value",
        "a number; compared with the first number in the input",
        Control::Raw,
    )
    .when(V_OP_SCORE),
    f(
        "value",
        "value",
        "POSIX extended regex (grep -E)",
        Control::Raw,
    )
    .when(V_OP_REGEX)
    .req("the value cannot be empty"),
    f("value", "value", "", Control::Raw)
        .when(V_OP_PLAIN)
        .req("the value cannot be empty"),
    f(
        "wire-hint",
        "",
        "Drag the true or false handle to wire each way.",
        Control::Note,
    )
    .key(""),
];

const DECIDE_FIELDS: &[FieldSpec] = &[
    f(
        "question",
        "question",
        "may contain {input}, replaced by this node's input text",
        Control::Multiline,
    )
    .req("the question cannot be empty"),
    f(
        "options",
        "options",
        "",
        Control::Lines,
    )
    .req("a decide node needs at least two options"),
    f(
        "threshold",
        "threshold",
        "0 to 1; below it the fallback edge is taken (default 0.5)",
        Control::Float(0.0, 1.0),
    )
    .err("threshold must be a number from 0 to 1"),
    f(
        "wire-hint",
        "",
        "Drag an option's handle to wire it; the fallback handle is taken on no decision, low confidence or an error. Save the node first after changing its options.",
        Control::Note,
    )
    .key(""),
];

const SWITCH_FIELDS: &[FieldSpec] = &[
    f(
        "op",
        "match",
        "how the input is compared with each case",
        Control::Choice(SWITCH_OPS),
    )
    .def("equals"),
    f(
        "cases",
        "cases (first match wins)",
        "",
        Control::Json,
    )
    .req("a switch node needs at least two cases"),
    f(
        "wire-hint",
        "",
        "Drag a case's handle to wire it; the default handle is taken when nothing matches (with no default edge, everything downstream is skipped). Save the node first after changing its cases.",
        Control::Note,
    )
    .key(""),
];

const OUTPUT_FIELDS: &[FieldSpec] = &[
    f("target", "target", "", Control::Choice(OUTPUT_TARGETS)).def("log"),
    f("log", "log name", "blank = default", Control::Text).when(V_TARGET_LOG),
    f(
        "project",
        "project",
        "id or name; the input becomes the task's description",
        Control::Text,
    )
    .when(V_TARGET_TASK)
    .req("a task target needs a project (id or name)"),
    f(
        "task_id",
        "task id",
        "an inbox item names the task it came from",
        Control::Int(1, 9_007_199_254_740_991),
    )
    .when(V_TARGET_INBOX)
    .req("an inbox target needs the task id the item names"),
    f("kind", "kind", "", Control::Choice(INBOX_KINDS))
        .def("task-summary")
        .when(V_TARGET_INBOX),
    f(
        "decision",
        "decision",
        "answers Claude Code when the workflow runs with --hook",
        Control::Choice(REPLY_DECISIONS),
    )
    .def("block")
    .when(V_TARGET_REPLY),
    f(
        "message",
        "message",
        "optional; {input} is the node's input, which is the default",
        Control::Loose,
    )
    .when(V_TARGET_REPLY),
    f(
        "title",
        "title",
        "pushed onto the live session's whiteboard",
        Control::Text,
    )
    .when(V_TARGET_BOARD),
];

const PARSE_JSON_FIELDS: &[FieldSpec] = &[f(
    "type",
    "output type",
    "any, string, number, bool, a list, or a type from the Types card; invalid JSON, or JSON that does not fit, fails the node",
    Control::Picker(Source::BodyType),
)
.def("any")
.omit()];

const WEBHOOK_FIELDS: &[FieldSpec] = &[
    f(
        "type",
        "body type",
        "any, string, number, bool, a list, or a type from the Types card; a body that does not fit fails the node",
        Control::Picker(Source::BodyType),
    )
    .def("any")
    .omit(),
    f(
        "endpoint",
        "",
        "endpoint: POST /api/workflows/{workflow}/webhook with a JSON body; the response is the finished run",
        Control::Note,
    )
    .key(""),
];

const VARIABLE_FIELDS: &[FieldSpec] = &[
    f("op", "operation", "", Control::Choice(&["set", "get"])).def("set"),
    f(
        "name",
        "name",
        "identifier, e.g. count; a get must be wired downstream of its set",
        Control::Text,
    )
    .req("name required"),
    f(
        "type",
        "type",
        "the type of the stored value",
        Control::Picker(Source::BodyType),
    )
    .def("any")
    .omit()
    .when(V_VAR_GET),
    f(
        "type",
        "type",
        "the input is parsed as JSON and must fit this type",
        Control::Picker(Source::BodyType),
    )
    .def("any")
    .omit()
    .when(V_VAR_SET),
];

const SHAPE_NOTE_BREAK: &[FieldSpec] = &[f(
    "struct",
    "",
    "Splits a {struct}. Its pins come from the type; edit the type in the Types card.",
    Control::Note,
)];

const SHAPE_NOTE_MAKE: &[FieldSpec] = &[f(
    "struct",
    "",
    "Builds a {struct}. Its pins come from the type; edit the type in the Types card.",
    Control::Note,
)];

const MAPFILTER_FIELDS: &[FieldSpec] = &[
    f("mode", "mode", "", Control::Choice(&["map", "filter"])).def("map"),
    f(
        "expr",
        "expression",
        "contains:X · not-contains:X · eq:X · nonempty · regex:RE",
        Control::Text,
    )
    .req("expression required")
    .when(V_FILTER),
    f(
        "expr",
        "expression",
        "template; {item} is each element",
        Control::Text,
    )
    .req("expression required")
    .when(V_MAP),
];

const FOREACH_FIELDS: &[FieldSpec] = &[
    f(
        "body",
        "body",
        "bash script, run once per item; the item is $1 (also $NARU_INPUT and stdin)",
        Control::Multiline,
    )
    .req("body required"),
    f(
        "timeout_secs",
        "timeout (s)",
        "seconds per item; blank = the default",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

const DELAY_FIELDS: &[FieldSpec] = &[
    f("wait", "wait", "", Control::Derived(Derived::Wait)).key(""),
    f(
        "until",
        "until",
        "HH:MM or 2026-10-17T14:30:00Z, UTC; at most an hour ahead. Passes its input through unchanged.",
        Control::Text,
    )
    .when(V_UNTIL)
    .req(ERR_UNTIL),
    f(
        "seconds",
        "seconds",
        "0 to 3600. Passes its input through unchanged.",
        Control::Int(0, 3600),
    )
    .when(V_NO_UNTIL)
    .req("seconds must be a whole number from 0 to 3600")
    .def("5"),
];

const GATE_FIELDS: &[FieldSpec] = &[
    f(
        "message",
        "message",
        "Shown on the card and in the phone notification.",
        Control::Text,
    ),
    f(
        "timeout_secs",
        "timeout (seconds)",
        "1 to 86400. When it runs out the gate rejects.",
        Control::Int(1, 86400),
    )
    .req("timeout must be a whole number of seconds from 1 to 86400")
    .def("3600"),
    f("on-timeout", "", "on timeout: reject", Control::Note).key(""),
];

const SUBWORKFLOW_FIELDS: &[FieldSpec] = &[f(
    "workflow",
    "workflow",
    "Runs this workflow with the node's input; its last step's output comes out. A loop or a chain over 8 workflows is refused on save.",
    Control::Picker(Source::Workflow),
)
.req("pick a workflow to run")];

const TASK_FIELDS: &[FieldSpec] = &[
    f(
        "action",
        "action",
        "Create a task, update one, or read one. Its output is the task as JSON.",
        Control::Choice(&["create", "update", "read"]),
    )
    .def("create"),
    f(
        "project",
        "project",
        "A project id or name. May hold {input}.",
        Control::Text,
    )
    .when(V_ACT_CREATE)
    .req("a create action needs a project (id or name)"),
    f(
        "task",
        "task id",
        "A task id. May hold {input}, so an upstream node can pick the task.",
        Control::Text,
    )
    .when(V_ACT_TASK)
    .req("this action needs a task id"),
    f(
        "description",
        "description",
        "May hold {input}. A create with none uses the node's input.",
        Control::Multiline,
    )
    .when(V_ACT_WRITES),
    f(
        "status",
        "status",
        "Blank leaves it alone (create: the default).",
        Control::Choice(TASK_STATUSES),
    )
    .when(V_ACT_WRITES),
    f("priority", "priority", "", Control::Choice(TASK_PRIORITIES)).when(V_ACT_WRITES),
    f("result", "result", "May hold {input}.", Control::Multiline).when(V_ACT_UPDATE),
];

const HTTP_FIELDS: &[FieldSpec] = &[
    f(
        "method",
        "method",
        "The request method.",
        Control::Choice(HTTP_METHODS),
    )
    .def("GET"),
    f(
        "url",
        "url",
        "An http:// URL (this build has no TLS). May hold {input}.",
        Control::Text,
    )
    .req("an HTTP node needs a URL"),
    f(
        "headers",
        "headers",
        "One Name: value per line. Values may hold {input}.",
        Control::Headers,
    ),
    f(
        "body",
        "body",
        "Sent as is. May hold {input}.",
        Control::Verbatim,
    )
    .when(V_HTTP_BODY),
    f(
        "timeout_secs",
        "timeout (s)",
        "The whole call; the node fails past it. A non-2xx status is data, not a failure.",
        Control::Int(1, 600),
    )
    .err("timeout must be a whole number of seconds from 1 to 600"),
];

const NOTIFY_FIELDS: &[FieldSpec] = &[
    f(
        "mode",
        "mode",
        "Phone sends through vox; speak says it in the live conversation.",
        Control::Choice(&["phone", "speak"]),
    )
    .def("phone"),
    f(
        "message",
        "message",
        "May hold {input}. Empty sends the node's input.",
        Control::Multiline,
    ),
    f("title", "title", "The notification's title.", Control::Text).when(V_PHONE),
    f(
        "open",
        "open route",
        "Adds an Open Naru button to this route (e.g. live).",
        Control::Text,
    )
    .when(V_PHONE),
];

const BOARD_FIELDS: &[FieldSpec] = &[
    f(
        "kind",
        "format",
        "Markdown or HTML page shown on the whiteboard.",
        Control::Choice(&["markdown", "html"]),
    )
    .def("markdown"),
    f("title", "title", "Optional caption.", Control::Text),
    f(
        "body",
        "body",
        "May hold {input}. Empty pushes the node's input.",
        Control::Multiline,
    ),
];

const GIT_FIELDS: &[FieldSpec] = &[
    f("op", "operation", "", Control::Choice(GIT_OPS)).def("commit"),
    f(
        "cwd",
        "folder",
        "Blank = the project's folder.",
        Control::Text,
    ),
    f(
        "message",
        "message",
        "May hold {input}. Passed as one argument, never shell-parsed.",
        Control::Multiline,
    )
    .when(V_GIT_COMMIT)
    .req("the commit message cannot be empty"),
    f(
        "paths",
        "paths",
        "Blank = all changes. Separate with spaces.",
        Control::Words,
    )
    .when(V_GIT_COMMIT),
    f(
        "name",
        "name",
        "An existing branch is switched to; a new one is created. May hold {input}.",
        Control::Text,
    )
    .when(V_GIT_BRANCH)
    .req("name cannot be empty"),
    f(
        "base",
        "base",
        "Blank = working tree vs HEAD.",
        Control::Text,
    )
    .when(V_GIT_DIFF),
    f(
        "stat",
        "summary only (--stat)",
        "",
        Control::Toggle {
            default: false,
            always: false,
        },
    )
    .when(V_GIT_DIFF),
    f(
        "timeout_secs",
        "timeout (s)",
        "The whole git call; the node fails past it.",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

const FILE_FIELDS: &[FieldSpec] = &[
    f("op", "operation", "", Control::Choice(FILE_OPS)).def("read"),
    f(
        "path",
        "path",
        "Relative paths resolve against the project folder.",
        Control::Text,
    )
    .req("the path cannot be empty"),
    f(
        "content",
        "content",
        "May hold {input}. Leave empty to write the incoming input.",
        Control::Verbatim,
    )
    .when(V_FILE_WRITE),
    f(
        "append",
        "append",
        "",
        Control::Toggle {
            default: false,
            always: false,
        },
    )
    .when(V_FILE_WRITE),
];

const MEMORY_FIELDS: &[FieldSpec] = &[
    f("op", "operation", "", Control::Choice(MEMORY_OPS)).def("add"),
    f(
        "text",
        "text",
        "May hold {input}. Leave empty to add the incoming input.",
        Control::Multiline,
    )
    .when(V_MEM_ADD),
    f(
        "query",
        "query",
        "May hold {input}. Leave empty to search the incoming input.",
        Control::Loose,
    )
    .when(V_MEM_SEARCH),
    f(
        "limit",
        "limit",
        "1 to 50; blank = 10.",
        Control::Int(1, 50),
    )
    .err("limit must be a whole number from 1 to 50")
    .when(V_MEM_SEARCH),
    f(
        "project",
        "project",
        "Id or name; blank = the workflow's project.",
        Control::Text,
    ),
];

const VERIFY_FIELDS: &[FieldSpec] = &[
    f("mode", "mode", "", Control::Choice(VERIFY_MODES)).def("test"),
    f(
        "command",
        "command",
        "Runs under bash in the project folder. Exit 0 = pass.",
        Control::Multiline,
    )
    .req("the command cannot be empty"),
    f(
        "url",
        "url",
        "Reaches the command as $NARU_VERIFY_URL. May hold {input}.",
        Control::Text,
    )
    .when(V_BROWSER),
    f(
        "expect",
        "expect",
        "Text that must appear in the output.",
        Control::Raw,
    ),
    f(
        "timeout_secs",
        "timeout (s)",
        "The whole check; the node fails past it.",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

const COMMENT_FIELDS: &[FieldSpec] = &[
    f(
        "text",
        "text",
        "Shown under the title. Editor-only: a comment never runs.",
        Control::Verbatim,
    ),
    f("color", "colour", "", Control::Choice(COMMENT_COLORS)).def("accent"),
];

const TRYCATCH_FIELDS: &[FieldSpec] = &[
    f(
        "wrap",
        "wrap",
        "the node to try; a failure takes the caught edge and the run keeps going",
        Control::Choice(RETRY_WRAPPABLE),
    )
    .key("wrap.kind")
    .def("cli"),
    f(
        "wrap-config",
        "wrapped config",
        "the wrapped node's config as JSON, e.g. {\"command\": \"…\"} for cli",
        Control::JsonObject,
    )
    .key("wrap.config"),
    f(
        "timeout_secs",
        "timeout (s)",
        "1 to 3600; blank = the wrapped node's own",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

const RETRY_FIELDS: &[FieldSpec] = &[
    f(
        "wrap",
        "wrap",
        "the node to run; control kinds cannot be wrapped",
        Control::Choice(RETRY_WRAPPABLE),
    )
    .key("wrap.kind")
    .def("cli"),
    f(
        "wrap-config",
        "wrapped config",
        "the wrapped node's config as JSON, e.g. {\"command\": \"…\"} for cli",
        Control::JsonObject,
    )
    .key("wrap.config"),
    f(
        "attempts",
        "attempts",
        "1 to 10 tries before the node fails",
        Control::Int(1, 10),
    )
    .err("attempts must be a whole number from 1 to 10")
    .def("3"),
    f(
        "backoff_ms",
        "backoff (ms)",
        "wait before the second try, 0 to 60000",
        Control::Int(0, 60000),
    )
    .err("backoff must be a whole number of milliseconds from 0 to 60000"),
    f(
        "backoff_factor",
        "factor",
        "each wait is this many times the last, 1 to 10",
        Control::Int(1, 10),
    )
    .err("factor must be a whole number from 1 to 10"),
    f(
        "timeout_secs",
        "timeout (s)",
        "seconds per attempt, 1 to 3600; blank = the wrapped node's own",
        Control::Int(1, 3600),
    )
    .err(ERR_T3600),
];

/// A kind's inspector fields, in the web's order. A parallel's outputs and a
/// join's inputs have no spec (the inspector's add / remove rows are theirs).
pub fn inspector_fields(kind: Kind) -> &'static [FieldSpec] {
    match kind {
        Kind::Trigger => TRIGGER_FIELDS,
        Kind::TaskEvent => TASK_EVENT_FIELDS,
        Kind::FileWatch => FILE_WATCH_FIELDS,
        Kind::Schedule => SCHEDULE_FIELDS,
        Kind::Prompt => PROMPT_FIELDS,
        Kind::Agent => AGENT_FIELDS,
        Kind::Cli => CLI_FIELDS,
        Kind::Script => SCRIPT_FIELDS,
        Kind::Branch => BRANCH_FIELDS,
        Kind::Decide => DECIDE_FIELDS,
        Kind::Switch => SWITCH_FIELDS,
        Kind::Output => OUTPUT_FIELDS,
        Kind::ParseJson => PARSE_JSON_FIELDS,
        Kind::Webhook => WEBHOOK_FIELDS,
        Kind::Variable => VARIABLE_FIELDS,
        Kind::Break => SHAPE_NOTE_BREAK,
        Kind::Make => SHAPE_NOTE_MAKE,
        Kind::MapFilter => MAPFILTER_FIELDS,
        Kind::ForEach => FOREACH_FIELDS,
        Kind::Parallel | Kind::Join => &[],
        Kind::Delay => DELAY_FIELDS,
        Kind::Gate => GATE_FIELDS,
        Kind::Subworkflow => SUBWORKFLOW_FIELDS,
        Kind::Task => TASK_FIELDS,
        Kind::Http => HTTP_FIELDS,
        Kind::Notify => NOTIFY_FIELDS,
        Kind::Board => BOARD_FIELDS,
        Kind::Git => GIT_FIELDS,
        Kind::File => FILE_FIELDS,
        Kind::Memory => MEMORY_FIELDS,
        Kind::Verify => VERIFY_FIELDS,
        Kind::Comment => COMMENT_FIELDS,
        Kind::Trycatch => TRYCATCH_FIELDS,
        Kind::Retry => RETRY_FIELDS,
    }
}

// --- reading and writing a config by dotted key ---

/// The config's value at a dotted key.
pub fn config_at<'a>(cfg: &'a Value, key: &str) -> Option<&'a Value> {
    get_path(cfg, key)
}

fn get_path<'a>(cfg: &'a Value, key: &str) -> Option<&'a Value> {
    let mut cur = cfg;
    for part in key.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

fn set_path(cfg: &mut Value, key: &str, val: Value) {
    let mut cur = cfg;
    let mut parts = key.split('.').peekable();
    while let Some(p) = parts.next() {
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        let map = cur.as_object_mut().expect("just made an object");
        if parts.peek().is_none() {
            map.insert(p.to_string(), val);
            return;
        }
        cur = map
            .entry(p.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

fn remove_path(cfg: &mut Value, key: &str) {
    let (parent, last) = match key.rsplit_once('.') {
        Some((p, l)) => (Some(p), l),
        None => (None, key),
    };
    let mut cur = cfg;
    if let Some(parent) = parent {
        for part in parent.split('.') {
            let Some(next) = cur.get_mut(part) else {
                return;
            };
            cur = next;
        }
    }
    if let Some(map) = cur.as_object_mut() {
        map.remove(last);
    }
}

/// The key's string, or `default` when it has none (or an empty one).
fn str_or(cfg: &Value, key: &str, default: &str) -> String {
    get_path(cfg, key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}

fn cond_holds(c: &Cond, cfg: &Value) -> bool {
    match *c {
        Cond::Is(key, def, any) => any.contains(&str_or(cfg, key, def).as_str()),
        Cond::IsNot(key, def, none) => !none.contains(&str_or(cfg, key, def).as_str()),
        Cond::Has(key) => get_path(cfg, key).is_some_and(|v| !v.is_null()),
        Cond::Lacks(key) => get_path(cfg, key).is_none_or(Value::is_null),
        Cond::Prefix(key, p) => str_or(cfg, key, "").starts_with(p),
    }
}

/// Whether `spec` shows for `cfg`.
pub fn visible(spec: &FieldSpec, cfg: &Value) -> bool {
    spec.vis.iter().all(|c| cond_holds(c, cfg))
}

/// The visible fields of `kind` for `cfg`, in order.
pub fn visible_fields(kind: Kind, cfg: &Value) -> Vec<&'static FieldSpec> {
    inspector_fields(kind)
        .iter()
        .filter(|s| visible(s, cfg))
        .collect()
}

/// Whether the control is edited as typed text (it has an entry box).
pub fn is_text(control: Control) -> bool {
    matches!(
        control,
        Control::Text
            | Control::Raw
            | Control::Loose
            | Control::Verbatim
            | Control::Multiline
            | Control::Int(..)
            | Control::Float(..)
            | Control::Lines
            | Control::Words
            | Control::Headers
            | Control::Values
            | Control::Json
            | Control::JsonObject
            | Control::LocalName
    )
}

/// Whether the text control wants a multi-line box.
pub fn is_area(control: Control) -> bool {
    matches!(
        control,
        Control::Multiline
            | Control::Verbatim
            | Control::Lines
            | Control::Headers
            | Control::Values
            | Control::Json
            | Control::JsonObject
    )
}

/// The top-level config keys some spec of `kind` edits; a key outside them
/// still gets the generic row.
pub fn spec_keys(kind: Kind) -> HashSet<&'static str> {
    inspector_fields(kind)
        .iter()
        .filter(|s| !s.key.is_empty())
        .map(|s| s.key.split('.').next().unwrap_or(s.key))
        .collect()
}

/// The text a text control starts with, from the config.
pub fn spec_text(spec: &FieldSpec, cfg: &Value) -> String {
    let v = get_path(cfg, spec.key).filter(|v| !v.is_null());
    let scalar = |v: Option<&Value>| match v {
        Some(v) => js_string(v),
        None => spec.def.to_string(),
    };
    let join = |sep: &str| {
        v.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().map_or_else(|| js_string(x), String::from))
                    .collect::<Vec<_>>()
                    .join(sep)
            })
            .unwrap_or_default()
    };
    let pairs = |sep: &str| {
        v.and_then(Value::as_object)
            .map(|o| {
                // What a line cannot hold is shown (and edited) as JSON.
                let sc = sep.trim().chars().next().unwrap_or('=');
                let lossy = o
                    .iter()
                    .any(|(k, x)| k.contains(['\n', sc]) || js_string(x).contains('\n'));
                if lossy {
                    return serde_json::to_string_pretty(&Value::Object(o.clone()))
                        .unwrap_or_default();
                }
                o.iter()
                    .map(|(k, x)| format!("{k}{sep}{}", js_string(x)))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    };
    match spec.control {
        Control::Text
        | Control::Raw
        | Control::Loose
        | Control::Verbatim
        | Control::Multiline
        | Control::Int(..)
        | Control::Float(..) => scalar(v),
        Control::Lines => join("\n"),
        Control::Words => join(" "),
        Control::Headers => pairs(": "),
        Control::Values => pairs("="),
        Control::Json => v
            .map(|v| serde_json::to_string_pretty(v).unwrap_or_default())
            .unwrap_or_default(),
        Control::JsonObject => {
            serde_json::to_string_pretty(v.unwrap_or(&Value::Object(Map::new())))
                .unwrap_or_default()
        }
        Control::LocalName => v
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("local:"))
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

fn fits_message(spec: &FieldSpec, fallback: String) -> String {
    if spec.err.is_empty() {
        fallback
    } else {
        spec.err.to_string()
    }
}

/// The value typed text stands for: `Ok(None)` is "remove the key".
pub fn parse_text(spec: &FieldSpec, text: &str) -> Result<Option<Value>, String> {
    let blank = text.trim().is_empty();
    let missing = |spec: &FieldSpec| {
        if spec.required {
            Err(fits_message(
                spec,
                format!("{} cannot be empty", spec.label),
            ))
        } else {
            Ok(None)
        }
    };
    match spec.control {
        Control::Text => {
            if blank {
                return missing(spec);
            }
            Ok(Some(Value::String(text.trim().to_string())))
        }
        Control::Raw | Control::Verbatim => {
            if text.is_empty() {
                return missing(spec);
            }
            Ok(Some(Value::String(text.to_string())))
        }
        Control::Loose | Control::Multiline => {
            if blank {
                return missing(spec);
            }
            Ok(Some(Value::String(text.to_string())))
        }
        Control::Int(lo, hi) => {
            if blank {
                return missing(spec);
            }
            let t = text.trim();
            let n = (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
                .then(|| t.parse::<i64>().ok())
                .flatten()
                .filter(|n| (lo..=hi).contains(n));
            match n {
                Some(n) => Ok(Some(Value::from(n))),
                None => Err(fits_message(
                    spec,
                    format!("{} must be a whole number from {lo} to {hi}", spec.label),
                )),
            }
        }
        Control::Float(lo, hi) => {
            if blank {
                return missing(spec);
            }
            match text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && (lo..=hi).contains(n))
            {
                Some(n) => Ok(Some(Value::from(n))),
                None => Err(fits_message(
                    spec,
                    format!("{} must be a number from {lo} to {hi}", spec.label),
                )),
            }
        }
        Control::Lines | Control::Words => {
            let items: Vec<Value> = if spec.control == Control::Lines {
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_string()))
                    .collect()
            } else {
                text.split_whitespace()
                    .map(|w| Value::String(w.to_string()))
                    .collect()
            };
            if items.is_empty() {
                return missing(spec);
            }
            Ok(Some(Value::Array(items)))
        }
        // A value with a newline cannot be a line: such an object is edited as
        // JSON (spec_text shows it so), and a box starting with `{` reads as it.
        Control::Headers | Control::Values if text.trim_start().starts_with('{') => {
            let v: Value = serde_json::from_str(text)
                .map_err(|e| format!("{} is not valid JSON: {e}", spec.label))?;
            let all_text = v
                .as_object()
                .is_some_and(|o| o.values().all(Value::is_string));
            if !all_text {
                return Err(format!("{} must be a JSON object of strings", spec.label));
            }
            Ok(Some(v))
        }
        Control::Headers => {
            let mut map = Map::new();
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                match line.split_once(':') {
                    Some((k, v)) if !k.trim().is_empty() => {
                        map.insert(k.trim().to_string(), Value::String(v.trim().to_string()));
                    }
                    _ => {
                        return Err(format!(
                            "header \"{}\" needs a \"Name: value\" form",
                            line.trim()
                        ));
                    }
                }
            }
            Ok((!map.is_empty()).then_some(Value::Object(map)))
        }
        Control::Values => {
            let mut map = Map::new();
            for line in text.lines() {
                let (k, v) = line.split_once('=').unwrap_or((line, ""));
                if !k.trim().is_empty() {
                    map.insert(k.trim().to_string(), Value::String(v.to_string()));
                }
            }
            Ok(Some(Value::Object(map)))
        }
        Control::Json | Control::JsonObject => {
            if blank {
                return missing(spec).and_then(|v| match v {
                    None if spec.control == Control::JsonObject => {
                        Err(format!("{} is not valid JSON", spec.label))
                    }
                    other => Ok(other),
                });
            }
            let v: Value = serde_json::from_str(text).map_err(|e| {
                if spec.control == Control::JsonObject {
                    format!("{} is not valid JSON", spec.label)
                } else {
                    format!("{} is not valid JSON: {e}", spec.label)
                }
            })?;
            if spec.control == Control::JsonObject && !v.is_object() {
                return Err(format!("{} must be a JSON object", spec.label));
            }
            Ok(Some(v))
        }
        Control::LocalName => Ok(Some(Value::String(format!("local:{}", text.trim())))),
        _ => Ok(None),
    }
}

// --- the structural controls (kept in the working config) ---

/// The values a derived control offers.
pub fn derived_options(d: Derived) -> Vec<&'static str> {
    match d {
        Derived::Repeat => vec!["interval", "cron"],
        Derived::Wait => vec!["duration", "until"],
        Derived::Model => PROMPT_MODELS
            .iter()
            .copied()
            .chain(std::iter::once("local"))
            .collect(),
    }
}

/// The button text of a derived control's value.
pub fn derived_label(d: Derived, value: &str) -> String {
    match (d, value) {
        (Derived::Repeat, "interval") => "Every N minutes".into(),
        (Derived::Repeat, "cron") => "Cron".into(),
        (Derived::Wait, "duration") => "Duration".into(),
        (Derived::Wait, "until") => "Until".into(),
        (Derived::Model, "local") => "local:<name>".into(),
        _ => value.to_string(),
    }
}

/// The value of a derived control for `cfg`.
pub fn derived_read(d: Derived, cfg: &Value) -> String {
    match d {
        Derived::Repeat => if cond_holds(&Cond::Has("cron"), cfg) {
            "cron"
        } else {
            "interval"
        }
        .into(),
        Derived::Wait => if cond_holds(&Cond::Has("until"), cfg) {
            "until"
        } else {
            "duration"
        }
        .into(),
        Derived::Model => {
            let m = str_or(cfg, "model", "haiku");
            if m.starts_with("local:") {
                "local".into()
            } else {
                m
            }
        }
    }
}

/// `cfg` after picking `value` on a derived control.
pub fn derived_write(d: Derived, cfg: &Value, value: &str) -> Value {
    let mut c = if cfg.is_object() {
        cfg.clone()
    } else {
        Value::Object(Map::new())
    };
    match (d, value) {
        (Derived::Repeat, "cron") => {
            if !cond_holds(&Cond::Has("cron"), &c) {
                set_path(&mut c, "cron", Value::String("* * * * *".into()));
            }
            remove_path(&mut c, "every_minutes");
        }
        (Derived::Repeat, _) => {
            remove_path(&mut c, "cron");
            if !cond_holds(&Cond::Has("every_minutes"), &c) {
                set_path(&mut c, "every_minutes", Value::from(60));
            }
        }
        (Derived::Wait, "until") => {
            if !cond_holds(&Cond::Has("until"), &c) {
                set_path(&mut c, "until", Value::String("12:00".into()));
            }
            remove_path(&mut c, "seconds");
        }
        (Derived::Wait, _) => {
            remove_path(&mut c, "until");
            if !cond_holds(&Cond::Has("seconds"), &c) {
                set_path(&mut c, "seconds", Value::from(5));
            }
        }
        (Derived::Model, "local") => {
            if !str_or(&c, "model", "").starts_with("local:") {
                set_path(&mut c, "model", Value::String("local:".into()));
            }
        }
        (Derived::Model, v) => set_path(&mut c, "model", Value::String(v.to_string())),
    }
    c
}

/// `cfg` with `key` set to the string `value` (a choice or picker click).
pub fn apply_choice(cfg: &Value, key: &str, value: &str) -> Value {
    let mut c = if cfg.is_object() {
        cfg.clone()
    } else {
        Value::Object(Map::new())
    };
    set_path(&mut c, key, Value::String(value.to_string()));
    c
}

/// `cfg` with the boolean at `key` set.
pub fn apply_flag(cfg: &Value, key: &str, flag: bool) -> Value {
    let mut c = if cfg.is_object() {
        cfg.clone()
    } else {
        Value::Object(Map::new())
    };
    set_path(&mut c, key, Value::Bool(flag));
    c
}

/// `cfg` with `option` ticked or unticked in the array at `key`.
pub fn toggle_check(cfg: &Value, key: &str, option: &str) -> Value {
    let mut c = if cfg.is_object() {
        cfg.clone()
    } else {
        Value::Object(Map::new())
    };
    let mut list = checked(&c, key);
    if let Some(at) = list.iter().position(|x| x == option) {
        list.remove(at);
    } else {
        list.push(option.to_string());
    }
    set_path(
        &mut c,
        key,
        Value::Array(list.into_iter().map(Value::String).collect()),
    );
    c
}

/// The strings in the array at `key`.
pub fn checked(cfg: &Value, key: &str) -> Vec<String> {
    option_list(get_path(cfg, key))
}

/// The current value of a choice or picker: the key's string, else the default.
pub fn choice_value(spec: &FieldSpec, cfg: &Value) -> String {
    str_or(cfg, spec.key, spec.def)
}

/// The current value of a toggle.
pub fn flag_value(spec: &FieldSpec, cfg: &Value) -> bool {
    let default = matches!(spec.control, Control::Toggle { default: true, .. });
    get_path(cfg, spec.key)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

/// A script a picker offers, with its declared argument names.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RefScript {
    pub name: String,
    pub args: Vec<String>,
}

/// The live data the pickers offer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Refs {
    pub scripts: Vec<RefScript>,
    pub agents: Vec<String>,
    /// Every workflow but this one.
    pub workflows: Vec<String>,
}

/// A picker's options.
pub fn picker_options(source: Source, refs: &Refs, types: &[WorkflowType]) -> Vec<String> {
    let user = |lists: bool| {
        types.iter().flat_map(move |t| {
            let mut v = vec![t.name.clone()];
            if lists {
                v.push(format!("list<{}>", t.name));
            }
            v
        })
    };
    match source {
        Source::Script => refs.scripts.iter().map(|s| s.name.clone()).collect(),
        Source::Agent => refs.agents.clone(),
        Source::Workflow => refs.workflows.clone(),
        Source::BodyType => [
            "any",
            "string",
            "number",
            "bool",
            "list<string>",
            "list<number>",
            "list<bool>",
        ]
        .into_iter()
        .map(String::from)
        .chain(user(true))
        .collect(),
        Source::ResultType => std::iter::once("text".to_string())
            .chain(user(false))
            .collect(),
    }
}

/// The text of a [`Control::Note`], with `{workflow}` and `{struct}` filled in.
pub fn note_text(spec: &FieldSpec, workflow: i64, cfg: &Value) -> String {
    spec.hint
        .replace("{workflow}", &workflow.to_string())
        .replace("{struct}", &str_or(cfg, "struct", "?"))
}

/// The config rows the specs of the kind do not name: the generic fallback.
/// A parallel's outputs and a join's inputs have their own rows.
pub fn generic_fields(kind: Kind, config: &Value) -> Vec<Field> {
    let named = spec_keys(kind);
    config_fields(config)
        .into_iter()
        .filter(|f| {
            !named.contains(f.key.as_str())
                && !(kind == Kind::Parallel && f.key == "outputs")
                && !(kind == Kind::Join && f.key == "inputs")
        })
        .collect()
}

// --- the cheap client-side checks of buildConfig ---

const CRON_FIELDS: [(&str, i64, i64); 5] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day-of-month", 1, 31),
    ("month", 1, 12),
    ("day-of-week", 0, 7),
];

/// The first thing wrong with a 5-field UTC cron expression (a port of
/// `cronError`; the server is authoritative).
pub fn cron_error(expr: &str) -> Option<String> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Some(format!(
            "cron needs 5 fields (minute hour day-of-month month day-of-week), got {}",
            parts.len()
        ));
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    for (part, (what, lo, hi)) in parts.iter().zip(CRON_FIELDS) {
        for item in part.split(',') {
            let mut it = item.split('/');
            let range = it.next().unwrap_or("");
            let (step, extra) = (it.next(), it.next());
            if extra.is_some() || step.is_some_and(|s| !digits(s)) || step == Some("0") {
                return Some(format!("cron {what} field \"{part}\" has a bad step"));
            }
            let nums: Vec<&str> = if range == "*" {
                vec![]
            } else {
                range.split('-').collect()
            };
            if nums.len() > 2 || !nums.iter().all(|n| digits(n)) {
                return Some(format!(
                    "cron {what} field \"{part}\" is not a number or range"
                ));
            }
            let vals: Vec<i64> = nums.iter().map(|n| n.parse().unwrap_or(i64::MAX)).collect();
            if vals.iter().any(|&v| v < lo || v > hi) {
                return Some(format!(
                    "cron {what} field \"{part}\" is out of range {lo} to {hi}"
                ));
            }
            if vals.len() == 2 && vals[0] > vals[1] {
                return Some(format!("cron {what} field \"{part}\" runs backwards"));
            }
        }
    }
    None
}

/// A branch name or diff base is one argv word to git (a port of
/// `gitRefError`).
pub fn git_ref_error(key: &str, value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() {
        return Some(format!("{key} cannot be empty"));
    }
    if v.starts_with('-') {
        return Some(format!("{key} cannot start with -"));
    }
    if v.chars().any(|c| c.is_whitespace() || (c as u32) < 32) {
        return Some(format!("{key} cannot contain whitespace"));
    }
    None
}

/// `HH:MM` or `YYYY-MM-DDTHH:MM:SSZ`.
fn delay_until_ok(s: &str) -> bool {
    let hm = |s: &str| {
        s.split_once(':').is_some_and(|(h, m)| {
            (1..=2).contains(&h.len())
                && m.len() == 2
                && h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
                && h.parse::<u32>().is_ok_and(|h| h < 24)
                && m.parse::<u32>().is_ok_and(|m| m < 60)
        })
    };
    if s.len() <= 5 {
        return hm(s);
    }
    let b = s.as_bytes();
    let d = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    b.len() == 20
        && (0..4).all(d)
        && b[4] == b'-'
        && (5..7).all(d)
        && b[7] == b'-'
        && (8..10).all(d)
        && b[10] == b'T'
        && (11..13).all(d)
        && b[13] == b':'
        && (14..16).all(d)
        && b[16] == b':'
        && (17..19).all(d)
        && b[19] == b'Z'
}

fn cfg_str(cfg: &Value, key: &str) -> String {
    get_path(cfg, key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The kind-wide checks and rewrites after every field is applied (the parts
/// of `buildConfig` that look across fields).
fn finish(kind: Kind, c: &mut Value) -> Result<(), String> {
    match kind {
        Kind::Schedule => {
            if let Some(cron) = get_path(c, "cron")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if let Some(e) = cron_error(&cron) {
                    return Err(e);
                }
                let one = cron.split_whitespace().collect::<Vec<_>>().join(" ");
                set_path(c, "cron", Value::String(one));
            }
        }
        Kind::Prompt => {
            let model = cfg_str(c, "model");
            let local = model.strip_prefix("local:");
            let ok = PROMPT_MODELS.contains(&model.as_str())
                || local.is_some_and(|n| {
                    !n.is_empty()
                        && n.chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || "._:/-".contains(ch))
                });
            if !ok {
                return Err("model must be haiku, sonnet, opus or local:<name>".into());
            }
        }
        Kind::Branch => {
            let op = cfg_str(c, "op");
            if op.starts_with("score_") {
                let v = cfg_str(c, "value");
                match v.trim().parse::<f64>().ok().filter(|n| n.is_finite()) {
                    Some(n) => set_path(c, "value", Value::from(n)),
                    None => return Err(format!("{op} needs a numeric value")),
                }
            }
        }
        Kind::Decide => {
            let options = checked(c, "options");
            let mut seen = HashSet::new();
            if options.len() < 2 {
                return Err("a decide node needs at least two options".into());
            }
            if !options.iter().all(|o| seen.insert(o.clone())) {
                return Err("options must be distinct".into());
            }
            if options.iter().any(|o| o == DECIDE_FALLBACK) {
                return Err(format!(
                    "an option cannot be \"{DECIDE_FALLBACK}\"; that is the catch-all edge"
                ));
            }
            if get_path(c, "threshold").is_none() {
                set_path(c, "threshold", Value::from(DEFAULT_DECIDE_THRESHOLD));
            }
        }
        Kind::Switch => {
            let cases = get_path(c, "cases").cloned().unwrap_or(Value::Null);
            let Some(list) = cases.as_array() else {
                return Err("cases must be a JSON list".into());
            };
            let mut out = Vec::new();
            for k in list {
                let m = k.get("match").and_then(Value::as_str).unwrap_or("").trim();
                if m.is_empty() {
                    return Err("every case needs a match".into());
                }
                let l = k.get("label").and_then(Value::as_str).unwrap_or("").trim();
                out.push(
                    serde_json::json!({"match": m, "label": if l.is_empty() { m } else { l }}),
                );
            }
            if out.len() < 2 {
                return Err("a switch node needs at least two cases".into());
            }
            let labels: HashSet<&str> = out.iter().filter_map(|k| k["label"].as_str()).collect();
            if labels.len() != out.len() {
                return Err("case labels must be distinct".into());
            }
            if labels.contains(SWITCH_DEFAULT) {
                return Err(format!(
                    "a case cannot be labelled \"{SWITCH_DEFAULT}\"; that is the catch-all edge"
                ));
            }
            set_path(c, "cases", Value::Array(out));
        }
        Kind::Output => {
            if cfg_str(c, "target") == "log" && cfg_str(c, "log").is_empty() {
                set_path(c, "log", Value::String("default".into()));
            }
        }
        Kind::Delay => {
            if let Some(u) = get_path(c, "until").and_then(Value::as_str)
                && !delay_until_ok(u)
            {
                return Err(ERR_UNTIL.into());
            }
        }
        Kind::MapFilter => {
            if cfg_str(c, "mode") == "filter" {
                let e = cfg_str(c, "expr");
                let known = ["contains:", "not-contains:", "eq:", "regex:"]
                    .iter()
                    .any(|p| e.strip_prefix(p).is_some_and(|r| !r.is_empty()));
                if e != "nonempty" && !known {
                    return Err("unknown predicate: use contains:X, not-contains:X, eq:X, regex:RE or nonempty".into());
                }
            }
        }
        Kind::Task => {
            for k in [
                "project",
                "task",
                "description",
                "status",
                "priority",
                "result",
            ] {
                if let Some(s) = get_path(c, k)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .map(str::to_string)
                {
                    if s.is_empty() {
                        remove_path(c, k);
                    } else {
                        set_path(c, k, Value::String(s));
                    }
                }
            }
            let action = str_or(c, "action", "create");
            if action != "create" {
                let t = cfg_str(c, "task");
                if !t.contains("{input}") && !t.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("task must be a whole number id".into());
                }
            }
            if action == "update"
                && !["description", "status", "priority", "result"]
                    .iter()
                    .any(|k| get_path(c, k).is_some())
            {
                return Err(
                    "an update needs at least one of description, status, priority, result".into(),
                );
            }
        }
        Kind::Http => {
            let url = cfg_str(c, "url");
            let low = url.to_lowercase();
            if low.starts_with("https://") {
                return Err("https is not supported in this build; use an http:// URL".into());
            }
            if !low.starts_with("http://") && !low.starts_with("{input}") {
                return Err("the URL must start with http://".into());
            }
        }
        Kind::Notify => {
            let msg = cfg_str(c, "message");
            if msg.trim().chars().count() > 4096 {
                return Err("message must be at most 4096 characters".into());
            }
            if let Some(open) = get_path(c, "open").and_then(Value::as_str) {
                let ok = !open.is_empty()
                    && open
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || "_-./".contains(ch))
                    && !open.split('/').any(|p| p == "..");
                if !ok {
                    return Err("open must be a route like live or workflows/3".into());
                }
            }
        }
        Kind::Board => {
            if cfg_str(c, "title").chars().count() > 200 {
                return Err("title must be at most 200 characters".into());
            }
        }
        Kind::Git => {
            let probe = |k: &str| cfg_str(c, k).replace("{input}", "x");
            match cfg_str(c, "op").as_str() {
                "branch" => {
                    if let Some(e) = git_ref_error("name", &probe("name")) {
                        return Err(e);
                    }
                }
                "diff" if get_path(c, "base").is_some() => {
                    if let Some(e) = git_ref_error("base", &probe("base")) {
                        return Err(e);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}

/// The whole config a draft saves as, or the first thing wrong with it.
///
/// `cfg` is the working config (every non-text control lives in it);
/// `texts` holds each text field's typed text by field id, `generic` each
/// generic row's `(key, kind, text)`. Fields hidden by their condition drop
/// their key; a key no spec names is kept as it is unless a generic row
/// edits it.
pub fn build_config(
    kind: Kind,
    cfg: &Value,
    texts: &HashMap<String, String>,
    generic: &[(String, FieldKind, String)],
) -> Result<Value, String> {
    let specs = inspector_fields(kind);
    let mut c = if cfg.is_object() {
        cfg.clone()
    } else {
        Value::Object(Map::new())
    };
    let mut first: Option<String> = None;
    let mut fail = |e: String| {
        first.get_or_insert(e);
    };
    for spec in specs.iter().filter(|s| visible(s, cfg)) {
        if spec.key.is_empty() {
            continue;
        }
        match spec.control {
            ctl if is_text(ctl) => {
                let text = texts
                    .get(spec.id)
                    .cloned()
                    .unwrap_or_else(|| spec_text(spec, cfg));
                match parse_text(spec, &text) {
                    Ok(Some(v)) => set_path(&mut c, spec.key, v),
                    Ok(None) => remove_path(&mut c, spec.key),
                    Err(e) => fail(e),
                }
            }
            Control::Choice(_) | Control::Picker(_) => {
                let cur = choice_value(spec, &c);
                if spec.required && cur.trim().is_empty() {
                    fail(spec.err.to_string());
                } else if cur.is_empty() || (spec.omit && cur == spec.def) {
                    remove_path(&mut c, spec.key);
                } else {
                    set_path(&mut c, spec.key, Value::String(cur.trim().to_string()));
                }
            }
            Control::Toggle { default, always } => {
                let on = flag_value(spec, &c);
                if on == default && !always {
                    remove_path(&mut c, spec.key);
                } else {
                    set_path(&mut c, spec.key, Value::Bool(on));
                }
            }
            Control::Checks(vocab) => {
                let ticked = checked(&c, spec.key);
                let ordered: Vec<Value> = vocab
                    .iter()
                    .filter(|v| ticked.iter().any(|t| t == **v))
                    .map(|v| Value::String((*v).to_string()))
                    .collect();
                if ordered.is_empty() {
                    if spec.required {
                        fail(spec.err.to_string());
                    }
                    remove_path(&mut c, spec.key);
                } else {
                    set_path(&mut c, spec.key, Value::Array(ordered));
                }
            }
            _ => {}
        }
    }
    for spec in specs {
        let keyed =
            !spec.key.is_empty() && !matches!(spec.control, Control::Note | Control::Derived(_));
        if keyed && !specs.iter().any(|s| s.key == spec.key && visible(s, cfg)) {
            remove_path(&mut c, spec.key);
        }
    }
    for (key, fk, text) in generic {
        match apply_text(&c, key, *fk, text) {
            Ok(next) => c = next,
            Err(e) => fail(e),
        }
    }
    if let Some(e) = first {
        return Err(e);
    }
    finish(kind, &mut c)?;
    Ok(c)
}

/// The config as the fields show it, ignoring text that does not parse (for
/// asking what a draft would look like to a condition).
pub fn initial_texts(kind: Kind, cfg: &Value) -> HashMap<String, String> {
    inspector_fields(kind)
        .iter()
        .filter(|s| is_text(s.control))
        .map(|s| (s.id.to_string(), spec_text(s, cfg)))
        .collect()
}

// --- row editors: script values, decide options, switch cases ---

/// The three fields the web edits as rows (name/value pairs, one input per
/// option, match/label pairs) rather than as one text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Values,
    Options,
    Cases,
}

/// Which row editor a control is edited with, if any.
pub fn row_kind(control: Control) -> Option<RowKind> {
    match control {
        Control::Values => Some(RowKind::Values),
        Control::Lines => Some(RowKind::Options),
        Control::Json => Some(RowKind::Cases),
        _ => None,
    }
}

/// How many input boxes a row of `kind` has.
pub fn row_cols(kind: RowKind) -> usize {
    match kind {
        RowKind::Options => 1,
        RowKind::Values | RowKind::Cases => 2,
    }
}

/// The rows a field starts with, from the config (one `Vec` of cells each).
pub fn initial_rows(kind: RowKind, key: &str, cfg: &Value) -> Vec<Vec<String>> {
    let v = get_path(cfg, key).filter(|v| !v.is_null());
    let text = |x: &Value| x.as_str().map_or_else(|| js_string(x), String::from);
    match kind {
        RowKind::Values => v
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, x)| vec![k.clone(), text(x)]).collect())
            .unwrap_or_default(),
        RowKind::Options => v
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|x| vec![text(x)]).collect())
            .unwrap_or_default(),
        RowKind::Cases => v
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|c| {
                        let cell = |k: &str| c.get(k).map(text).unwrap_or_default();
                        vec![cell("match"), cell("label")]
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The text [`parse_text`] reads the rows back from: an object of strings
/// (a blank name is dropped), a line per option, or a JSON list of cases.
pub fn rows_text(kind: RowKind, rows: &[Vec<String>]) -> String {
    let cell = |r: &Vec<String>, i: usize| r.get(i).cloned().unwrap_or_default();
    match kind {
        RowKind::Values => {
            let mut map = Map::new();
            for r in rows {
                let name = cell(r, 0);
                if !name.trim().is_empty() {
                    map.insert(name.trim().to_string(), Value::String(cell(r, 1)));
                }
            }
            Value::Object(map).to_string()
        }
        RowKind::Options => rows
            .iter()
            .map(|r| cell(r, 0))
            .collect::<Vec<_>>()
            .join("\n"),
        RowKind::Cases => Value::Array(
            rows.iter()
                .map(|r| serde_json::json!({"match": cell(r, 0), "label": cell(r, 1)}))
                .collect(),
        )
        .to_string(),
    }
}

/// The argument names of a script that no values row names yet (picking a
/// script adds a row for each, as the web does).
pub fn missing_value_names(args: &[String], rows: &[Vec<String>]) -> Vec<String> {
    args.iter()
        .filter(|a| {
            !rows
                .iter()
                .any(|r| r.first().is_some_and(|n| n.trim() == *a))
        })
        .cloned()
        .collect()
}

/// A row with every cell blank, for a `+` button.
pub fn blank_row(kind: RowKind) -> Vec<String> {
    vec![String::new(); row_cols(kind)]
}

/// The node kinds whose card offers an output panel (naru task 2531).
pub fn has_output_panel(kind: Kind) -> bool {
    matches!(kind, Kind::Cli | Kind::Script)
}

/// What a node's output panel shows for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutput {
    pub status: WorkflowStepStatus,
    pub text: String,
}

/// A node's step in `run`: its status and its log so far (a step written
/// before logs existed falls back to its output then its error), or `None`
/// when the run has no step for it.
pub fn step_output(run: Option<&WorkflowRun>, node: i64) -> Option<StepOutput> {
    let step = run?.steps.iter().find(|s| s.node_id == node)?;
    let text = step.log.clone().unwrap_or_else(|| {
        [step.output.as_str(), step.error.as_deref().unwrap_or("")]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    });
    Some(StepOutput {
        status: step.status,
        text,
    })
}

/// What the log shows when it has no text.
pub fn output_empty_text(out: Option<&StepOutput>) -> &'static str {
    if out.is_some_and(|o| o.status == WorkflowStepStatus::Running) {
        "waiting for output\u{2026}"
    } else {
        "no output"
    }
}

/// Whether a log scrolled to `top` still follows its tail (within 24px).
pub fn follows_tail(scroll_height: f32, top: f32, client_height: f32) -> bool {
    scroll_height - top - client_height < 24.0
}

/// The node kinds whose editor has one long text field, with its field id and
/// label (what the expanded editor makes big).
pub fn big_field(kind: Kind) -> Option<(&'static str, &'static str)> {
    match kind {
        Kind::Prompt | Kind::Agent => Some(("prompt", "prompt")),
        Kind::Cli => Some(("command", "command")),
        Kind::Decide => Some(("question", "question")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Typed pins (workflowTypes.ts)
// ---------------------------------------------------------------------------

/// The names a struct may not take.
pub const RESERVED: &[&str] = &["string", "number", "bool", "any", "list"];
pub const PRIMITIVES: &[&str] = &["any", "string", "number", "bool"];
/// The one pin on a struct-valued side of a break (in) or make (out).
pub const VALUE_PIN: &str = "value";

/// Which side of a node a pin is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinSide {
    In,
    Out,
}

/// A node's pins, both sides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodePinSet {
    pub inputs: Vec<WorkflowTypeField>,
    pub outputs: Vec<WorkflowTypeField>,
}

/// `list<T>` gives `T`.
pub fn list_elem(ty: &str) -> Option<&str> {
    ty.strip_prefix("list<").and_then(|t| t.strip_suffix('>'))
}

/// The type a `list<…>` chain finally wraps.
pub fn base_of(ty: &str) -> &str {
    match list_elem(ty) {
        Some(e) => base_of(e),
        None => ty,
    }
}

pub fn is_list(ty: &str) -> bool {
    list_elem(ty).is_some()
}

/// Whether `ty` is exactly a defined struct (not a list of one).
pub fn is_struct(ty: &str, types: &[WorkflowType]) -> bool {
    types.iter().any(|t| t.name == ty)
}

pub fn fields_of(ty: &str, types: &[WorkflowType]) -> Vec<WorkflowTypeField> {
    types
        .iter()
        .find(|t| t.name == ty)
        .map(|t| t.fields.clone())
        .unwrap_or_default()
}

/// Two pins may be wired iff either is `any` or they are the same type.
pub fn types_match(a: &str, b: &str) -> bool {
    a == "any" || b == "any" || a == b
}

/// The theme variable a type's pin is drawn with: primitives keep one colour
/// each, a struct hashes its name onto a fixed palette, a list takes its
/// element's colour.
pub fn pin_color_var(ty: &str) -> &'static str {
    match base_of(ty) {
        "string" => "--cyan",
        "number" => "--amber",
        "bool" => "--red",
        "any" => "--muted",
        base => {
            const PALETTE: [&str; 4] = ["--violet", "--magenta", "--green", "--cyan"];
            let mut h: u32 = 0;
            for c in base.encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(c as u32);
            }
            PALETTE[h as usize % PALETTE.len()]
        }
    }
}

fn is_shape(node: &WorkflowNode) -> bool {
    matches!(node.kind, Kind::Break | Kind::Make)
}

/// The struct a break/make node splits or builds.
pub fn struct_of(node: &WorkflowNode) -> String {
    node.config
        .get("struct")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn declared(node: &WorkflowNode, side: PinSide) -> Vec<WorkflowTypeField> {
    let key = if side == PinSide::In { "in" } else { "out" };
    let Some(Value::Array(raw)) = node.config.get("pins").and_then(|p| p.get(key)) else {
        return Vec::new();
    };
    raw.iter()
        .filter_map(|p| {
            let name = p.get("name")?.as_str()?.to_string();
            let ty = p
                .get("ty")
                .and_then(Value::as_str)
                .unwrap_or("any")
                .to_string();
            Some(WorkflowTypeField { name, ty })
        })
        .collect()
}

/// The pins a node's own config makes: a break has one struct input and an
/// output per field, a make the reverse, any other node what its
/// `config.pins` declares.
pub fn declared_pins_of(node: &WorkflowNode, types: &[WorkflowType]) -> NodePinSet {
    let field = |f: &WorkflowTypeField| WorkflowTypeField {
        name: f.name.clone(),
        ty: f.ty.clone(),
    };
    let value = || WorkflowTypeField {
        name: VALUE_PIN.into(),
        ty: struct_of(node),
    };
    match node.kind {
        Kind::Break => NodePinSet {
            inputs: vec![value()],
            outputs: fields_of(&struct_of(node), types)
                .iter()
                .map(field)
                .collect(),
        },
        Kind::Make => NodePinSet {
            inputs: fields_of(&struct_of(node), types)
                .iter()
                .map(field)
                .collect(),
            outputs: vec![value()],
        },
        _ => NodePinSet {
            inputs: declared(node, PinSide::In),
            outputs: declared(node, PinSide::Out),
        },
    }
}

/// The pins a node shows and a wire may name: the declared pins, then each of
/// the server's default pins for the kind (`node.pins`) they do not name.
pub fn pins_of(node: &WorkflowNode, types: &[WorkflowType]) -> NodePinSet {
    let own = declared_pins_of(node, types);
    let add = |mut mine: Vec<WorkflowTypeField>, server: &[WorkflowTypeField]| {
        for p in server {
            if !mine.iter().any(|m| m.name == p.name) {
                mine.push(p.clone());
            }
        }
        mine
    };
    NodePinSet {
        inputs: add(own.inputs, &node.pins.inputs),
        outputs: add(own.outputs, &node.pins.out),
    }
}

/// The type of one pin; a `None`/empty `pin` is the node's default (first
/// declared, else `any`), a named one any pin the node shows. `None` when the
/// node has no such pin.
pub fn pin_type(
    node: &WorkflowNode,
    side: PinSide,
    pin: Option<&str>,
    types: &[WorkflowType],
) -> Option<String> {
    match pin.filter(|p| !p.is_empty()) {
        None => {
            let own = declared_pins_of(node, types);
            let list = if side == PinSide::In {
                own.inputs
            } else {
                own.outputs
            };
            if is_shape(node) {
                return if list.len() == 1 {
                    Some(list[0].ty.clone())
                } else {
                    None
                };
            }
            Some(
                list.first()
                    .map(|p| p.ty.clone())
                    .unwrap_or_else(|| "any".into()),
            )
        }
        Some(name) => {
            let set = pins_of(node, types);
            let list = if side == PinSide::In {
                set.inputs
            } else {
                set.outputs
            };
            list.into_iter().find(|p| p.name == name).map(|p| p.ty)
        }
    }
}

/// Why a wire `from.from_pin -> to.to_pin` may not be made, in words naming
/// both types, or `None` when it may.
pub fn refusal_reason(
    from: &WorkflowNode,
    from_pin: Option<&str>,
    to: &WorkflowNode,
    to_pin: Option<&str>,
    types: &[WorkflowType],
) -> Option<String> {
    let a = pin_type(from, PinSide::Out, from_pin, types);
    let b = pin_type(to, PinSide::In, to_pin, types);
    let (Some(a), Some(b)) = (a, b) else {
        let who = if pin_type(from, PinSide::Out, from_pin, types).is_none() {
            &from.title
        } else {
            &to.title
        };
        return Some(format!("Can't connect: that pin does not exist on {who}"));
    };
    if types_match(&a, &b) {
        None
    } else {
        Some(format!(
            "Can't connect {a} to {b}: the pin types do not match"
        ))
    }
}

/// What a right-click on a pin offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapePlan {
    /// The node kind the action creates: `Break` or `Make`.
    pub kind: Kind,
    pub struct_name: String,
    pub title: String,
    pub label: &'static str,
}

/// Break on a struct output, Make on a struct input; `None` for anything else.
pub fn shape_plan(side: PinSide, ty: &str, types: &[WorkflowType]) -> Option<ShapePlan> {
    if !is_struct(ty, types) {
        return None;
    }
    Some(if side == PinSide::Out {
        ShapePlan {
            kind: Kind::Break,
            struct_name: ty.into(),
            title: format!("Break {ty}"),
            label: "Break into fields",
        }
    } else {
        ShapePlan {
            kind: Kind::Make,
            struct_name: ty.into(),
            title: format!("Make {ty}"),
            label: "Make from fields",
        }
    })
}

/// A struct's usage in a graph, as "Node · pin" strings: what blocks deleting it.
pub fn type_usages(name: &str, nodes: &[WorkflowNode], types: &[WorkflowType]) -> Vec<String> {
    let mut out = Vec::new();
    for n in nodes {
        if is_shape(n) && struct_of(n) == name {
            out.push(n.title.clone());
        } else {
            let set = pins_of(n, types);
            for p in set.inputs.iter().chain(&set.outputs) {
                if base_of(&p.ty) == name {
                    out.push(format!("{} · {}", n.title, p.name));
                }
            }
        }
    }
    for t in types {
        if t.name == name {
            continue;
        }
        for f in &t.fields {
            if base_of(&f.ty) == name {
                out.push(format!("type {} · {}", t.name, f.name));
            }
        }
    }
    out
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f.is_ascii_alphabetic() || f == '_')
        && s.chars().count() <= 40
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The first thing wrong with a draft type list, or `None`.
pub fn validate_type_draft(types: &[WorkflowType]) -> Option<String> {
    let mut seen = HashSet::new();
    for t in types {
        if !is_ident(&t.name) || RESERVED.contains(&t.name.to_lowercase().as_str()) {
            return Some(format!(
                "\"{}\" is not a valid type name (letters, digits and _, not string/number/bool/any/list)",
                t.name
            ));
        }
        if !seen.insert(t.name.to_lowercase()) {
            return Some(format!("type {} is defined twice", t.name));
        }
        let mut fields = HashSet::new();
        for f in &t.fields {
            if !is_ident(&f.name) {
                return Some(format!(
                    "{}: \"{}\" is not a valid field name",
                    t.name, f.name
                ));
            }
            if !fields.insert(f.name.clone()) {
                return Some(format!("{}: field {} is defined twice", t.name, f.name));
            }
            let b = base_of(&f.ty);
            if !PRIMITIVES.contains(&b) && !types.iter().any(|o| o.name == b) {
                return Some(format!("{}.{} has unknown type {}", t.name, f.name, f.ty));
            }
            if b == t.name {
                return Some(format!("type {} cannot contain itself", t.name));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Handle ids, edge handles, wires
// ---------------------------------------------------------------------------

/// Handle ids of a card's unlabelled exec-in and success exec-out arrows.
pub const FLOW_IN: &str = "flow-in";
pub const FLOW_OUT: &str = "flow-out";

/// The handle id of a typed pin.
pub fn pin_handle_id(side: PinSide, name: &str) -> String {
    format!("{}:{name}", if side == PinSide::In { "in" } else { "out" })
}

/// The pin name inside a typed handle id, or `None` for any other handle.
pub fn pin_of_handle(side: PinSide, handle: Option<&str>) -> Option<String> {
    let prefix = if side == PinSide::In { "in:" } else { "out:" };
    handle
        .and_then(|h| h.strip_prefix(prefix))
        .map(str::to_string)
}

/// The handle id of a join card's exec-in row for input `label`.
pub fn join_in_handle_id(label: &str) -> String {
    format!("join-in:{label}")
}

/// The input label inside a join-input handle id.
pub fn join_input_of_handle(handle: Option<&str>) -> Option<String> {
    handle
        .and_then(|h| h.strip_prefix("join-in:"))
        .map(str::to_string)
}

/// Kinds whose exits are all labelled handles.
fn labelled_exits(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Branch | Kind::Decide | Kind::Switch | Kind::Gate | Kind::Trycatch | Kind::Parallel
    )
}

/// The pin an edge end really names: an explicit pin, else the node's default.
/// `None` for an untyped node's default, which has no name.
pub fn effective_pin(
    node: &WorkflowNode,
    side: PinSide,
    pin: Option<&str>,
    types: &[WorkflowType],
) -> Option<String> {
    if let Some(p) = pin.filter(|p| !p.is_empty()) {
        return Some(p.to_string());
    }
    let set = declared_pins_of(node, types);
    let list = if side == PinSide::In {
        set.inputs
    } else {
        set.outputs
    };
    if is_shape(node) {
        return if list.len() == 1 {
            Some(list[0].name.clone())
        } else {
            None
        };
    }
    list.first().map(|p| p.name.clone())
}

/// The kind of edge a drag makes: pin to pin is a `data` wire; anything
/// touching a flow handle is `exec`, and so is every wire on a break/make.
pub fn wire_kind(
    from: &WorkflowNode,
    from_pin: Option<&str>,
    to: &WorkflowNode,
    to_pin: Option<&str>,
) -> WorkflowEdgeKind {
    if from_pin.is_some() && to_pin.is_some() && !is_shape(from) && !is_shape(to) {
        WorkflowEdgeKind::Data
    } else {
        WorkflowEdgeKind::Exec
    }
}

/// Why a drag may not be made because it joins a data pin to an exec arrow, or
/// `None`. A break/make is exempt.
pub fn mixed_wire_reason(
    from: &WorkflowNode,
    from_pin: Option<&str>,
    to: &WorkflowNode,
    to_pin: Option<&str>,
) -> Option<&'static str> {
    if is_shape(from) || is_shape(to) || from_pin.is_none() == to_pin.is_none() {
        return None;
    }
    Some(if from_pin.is_none() {
        "Can't connect an exec arrow to a data pin: exec only connects to exec"
    } else {
        "Can't connect a data pin to an exec arrow: data only connects to data"
    })
}

/// The handles a saved edge's two ends attach to (`None` = no named handle: a
/// labelled-exit card's legacy edge with no branch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeHandles {
    pub source_handle: Option<String>,
    pub target_handle: Option<String>,
}

/// The handles a saved edge's two ends attach to. A data edge joins its two
/// pins. An exec edge joins the source's exec-out arrow (or its labelled exit
/// when `branch` is set) to the target's exec-in arrow (a join's input row),
/// whatever `from_pin`/`to_pin` hold, except on a break/make, whose pins are
/// its only handles.
pub fn edge_handles(
    edge: &WorkflowEdge,
    from: Option<&WorkflowNode>,
    to: Option<&WorkflowNode>,
    types: &[WorkflowType],
) -> EdgeHandles {
    let data = edge.kind == WorkflowEdgeKind::Data;
    let shape = from.is_some_and(is_shape) || to.is_some_and(is_shape);
    let on_pin = |n: Option<&WorkflowNode>, pin: &Option<String>| {
        data || n.is_some_and(is_shape) || (shape && pin.is_some())
    };
    let failure_into_pin = edge.branch.as_deref() == Some(FAILURE_BRANCH) && edge.to_pin.is_some();
    let labelled = from.is_some_and(|f| labelled_exits(f.kind));
    let pin_handle = |n: Option<&WorkflowNode>, side: PinSide, pin: &Option<String>| {
        n.and_then(|n| effective_pin(n, side, pin.as_deref(), types))
            .map(|p| pin_handle_id(side, &p))
    };
    let join_handle = match to {
        Some(t) if edge.kind == WorkflowEdgeKind::Exec && t.kind == Kind::Join => {
            let inputs = join_inputs(&t.config);
            Some(join_in_handle_id(
                &join_input_of(&inputs, edge.to_pin.as_deref()).unwrap_or_default(),
            ))
        }
        _ => None,
    };
    let source_handle = if on_pin(from, &edge.from_pin) {
        pin_handle(from, PinSide::Out, &edge.from_pin)
    } else {
        edge.branch.clone().or_else(|| {
            if labelled {
                None
            } else {
                Some(FLOW_OUT.into())
            }
        })
    };
    let target_handle = join_handle.or_else(|| {
        if on_pin(to, &edge.to_pin) || failure_into_pin {
            pin_handle(to, PinSide::In, &edge.to_pin)
        } else {
            Some(FLOW_IN.into())
        }
    });
    EdgeHandles {
        source_handle,
        target_handle,
    }
}

/// Whether an exec edge already leaves the exec output a new exec wire would
/// leave from: one per `(from_node, branch)`, or on a break `(from_node,
/// from_pin)`. Data edges never count.
pub fn exec_output_taken(
    edges: &[WorkflowEdge],
    from: &WorkflowNode,
    branch: Option<&str>,
    from_pin: Option<&str>,
) -> bool {
    edges.iter().any(|e| {
        e.kind == WorkflowEdgeKind::Exec
            && e.from_node == from.id
            && if from.kind == Kind::Break {
                e.from_pin.as_deref() == from_pin
            } else {
                e.branch.as_deref() == branch
            }
    })
}

/// Whether an exec edge already enters the join input a new exec wire would
/// land on (a legacy edge with no `to_pin` counts against the first).
pub fn join_input_taken(
    edges: &[WorkflowEdge],
    target: &WorkflowNode,
    to_pin: Option<&str>,
) -> bool {
    if target.kind != Kind::Join {
        return false;
    }
    let inputs = join_inputs(&target.config);
    let want = join_input_of(&inputs, to_pin);
    edges.iter().any(|e| {
        e.kind == WorkflowEdgeKind::Exec
            && e.to_node == target.id
            && join_input_of(&inputs, e.to_pin.as_deref()) == want
    })
}

pub const INPUT_TAKEN_MESSAGE: &str =
    "This input already has a connection. Add an input to the Join.";
pub const OUTPUT_TAKEN_MESSAGE: &str =
    "This output already has a connection. Add a Parallel node to fan out.";

/// A wire a drag makes, ready for `Store::create_workflow_edge_kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wire {
    pub from_node: i64,
    pub to_node: i64,
    pub branch: Option<String>,
    pub from_pin: Option<String>,
    pub to_pin: Option<String>,
    pub kind: WorkflowEdgeKind,
}

/// May a wire dragged from `from_handle` of `from` be dropped on `to_handle`
/// of `to`, and as which edge? The refusal is the message to show. Mirrors the
/// web canvas's `onConnect`: self-edges, a data pin joined to an exec arrow,
/// pin types (a failure exit carries a `string`), a taken exec output, a taken
/// join input.
pub fn plan_wire(
    from: &WorkflowNode,
    from_handle: &str,
    to: &WorkflowNode,
    to_handle: &str,
    edges: &[WorkflowEdge],
    types: &[WorkflowType],
) -> Result<Wire, String> {
    if from.id == to.id {
        return Err("Can't connect a node to itself".into());
    }
    let from_pin = pin_of_handle(PinSide::Out, Some(from_handle));
    let to_pin = pin_of_handle(PinSide::In, Some(to_handle));
    let failure = from_handle == FAILURE_BRANCH;
    if !failure
        && let Some(why) = mixed_wire_reason(from, from_pin.as_deref(), to, to_pin.as_deref())
    {
        return Err(why.into());
    }
    let why = if failure {
        match pin_type(to, PinSide::In, to_pin.as_deref(), types) {
            None => Some(format!(
                "Can't connect: that pin does not exist on {}",
                to.title
            )),
            Some(t) if types_match("string", &t) => None,
            Some(t) => Some(format!(
                "Can't connect string to {t}: the pin types do not match"
            )),
        }
    } else {
        refusal_reason(from, from_pin.as_deref(), to, to_pin.as_deref(), types)
    };
    if let Some(why) = why {
        return Err(why);
    }
    let kind = wire_kind(from, from_pin.as_deref(), to, to_pin.as_deref());
    let branch = if from_pin.is_some() {
        None
    } else {
        branch_for_handle(from.kind, Some(from_handle))
    };
    if kind == WorkflowEdgeKind::Exec
        && exec_output_taken(edges, from, branch.as_deref(), from_pin.as_deref())
    {
        return Err(OUTPUT_TAKEN_MESSAGE.into());
    }
    let join_in = if to.kind == Kind::Join && kind == WorkflowEdgeKind::Exec {
        join_input_of_handle(Some(to_handle))
    } else {
        None
    };
    if let Some(label) = &join_in
        && join_input_taken(edges, to, Some(label))
    {
        return Err(INPUT_TAKEN_MESSAGE.into());
    }
    Ok(Wire {
        from_node: from.id,
        to_node: to.id,
        branch,
        from_pin,
        to_pin: join_in.or(to_pin),
        kind,
    })
}

/// One data wire into a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataInput {
    /// The input pin the wire fills.
    pub pin: String,
    /// The source node's title and pin.
    pub from: String,
    pub from_pin: String,
    /// Whether the wire replaces the node's `{input}` text: every data edge but
    /// one into a prompt's `model` or a make's field.
    pub feeds_input: bool,
    /// A later wire into a pin already filled is ignored (first by id wins).
    pub shadowed: bool,
}

/// The data wires into a node, in id order.
pub fn data_inputs(
    node: &WorkflowNode,
    edges: &[WorkflowEdge],
    nodes: &[WorkflowNode],
) -> Vec<DataInput> {
    let mut seen = HashSet::new();
    let mut input = false;
    let mut mine: Vec<&WorkflowEdge> = edges
        .iter()
        .filter(|e| e.kind == WorkflowEdgeKind::Data && e.to_node == node.id)
        .filter(|e| e.to_pin.as_deref().is_some_and(|p| !p.is_empty()))
        .collect();
    mine.sort_by_key(|e| e.id);
    mine.into_iter()
        .map(|e| {
            let pin = e.to_pin.clone().unwrap_or_default();
            let feeds_input =
                node.kind != Kind::Make && !(node.kind == Kind::Prompt && pin == "model");
            let shadowed = if feeds_input {
                input
            } else {
                seen.contains(&pin)
            };
            if feeds_input {
                input = true;
            }
            seen.insert(pin.clone());
            DataInput {
                pin,
                from: nodes
                    .iter()
                    .find(|n| n.id == e.from_node)
                    .map(|n| n.title.clone())
                    .unwrap_or_else(|| format!("node {}", e.from_node)),
                from_pin: e.from_pin.clone().unwrap_or_default(),
                feeds_input,
                shadowed,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Card geometry
// ---------------------------------------------------------------------------

/// A card's width, in canvas pixels.
pub const CARD_W: f32 = 220.0;
/// A comment box's size (it has no handles).
pub const COMMENT_SIZE: (f32, f32) = (260.0, 120.0);
const HEAD_H: f32 = 30.0;
const SUM_H: f32 = 24.0;
const ROW_H: f32 = 22.0;
const FLOW_Y: f32 = 16.0;
const PAD_BOTTOM: f32 = 8.0;

/// What a handle is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleRole {
    /// The unlabelled exec-in arrow.
    FlowIn,
    /// The unlabelled success exec-out arrow.
    FlowOut,
    /// A typed data pin (input on the left, output on the right).
    DataIn,
    DataOut,
    /// A join's exec-in row for one input.
    JoinIn,
    /// A labelled exit (`true`, an option, `approved`, an output label…).
    Exit,
    /// The failure exit.
    Failure,
}

/// One connection point on a card, positioned relative to the card's top-left.
#[derive(Debug, Clone, PartialEq)]
pub struct Handle {
    /// The handle id an edge names (see [`edge_handles`]); target and source
    /// handles live in separate namespaces ([`Handle::source`]).
    pub id: String,
    /// True for a source (output) handle, on the right edge.
    pub source: bool,
    pub role: HandleRole,
    pub x: f32,
    pub y: f32,
    /// The text drawn beside it (a pin name, an exit label, an input label).
    pub label: String,
    /// A data pin's type.
    pub ty: Option<String>,
}

/// A card's size and where each handle sits. Row order, top to bottom: the
/// head with the exec-in and exec-out arrows beside it, the summary, the data
/// pin rows (inputs left, outputs right), a join's input rows, the labelled
/// exit rows (then the failure exit under them), and, on a card with no
/// labelled exits, the failure exit in a row at the foot.
#[derive(Debug, Clone, PartialEq)]
pub struct CardGeometry {
    pub w: f32,
    pub h: f32,
    pub handles: Vec<Handle>,
    /// Y of the first data pin row's top.
    pub pins_top: f32,
    /// Y of the centre of the "+ input" / "+ output" row of a join / parallel.
    pub add_row_y: Option<f32>,
}

impl CardGeometry {
    /// The handle with this id on the source (`true`) or target side.
    pub fn handle(&self, id: &str, source: bool) -> Option<&Handle> {
        self.handles
            .iter()
            .find(|h| h.id == id && h.source == source)
    }

    /// The handle nearest `(x, y)` (card-relative) within `radius`, optionally
    /// only of one side: what a drag's hit test uses.
    pub fn handle_at(&self, x: f32, y: f32, radius: f32, source: Option<bool>) -> Option<&Handle> {
        self.handles
            .iter()
            .filter(|h| source.is_none_or(|s| h.source == s))
            .map(|h| (h, (h.x - x).hypot(h.y - y)))
            .filter(|(_, d)| *d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }
}

/// The geometry of a node's card.
pub fn card_geometry(node: &WorkflowNode, types: &[WorkflowType]) -> CardGeometry {
    if node.kind == Kind::Comment {
        return CardGeometry {
            w: COMMENT_SIZE.0,
            h: COMMENT_SIZE.1,
            handles: Vec::new(),
            pins_top: HEAD_H + SUM_H,
            add_row_y: None,
        };
    }
    let w = CARD_W;
    let mut handles = Vec::new();
    let shape = is_shape(node);
    let join = node.kind == Kind::Join;
    if has_input(node.kind) && !shape && !join {
        handles.push(Handle {
            id: FLOW_IN.into(),
            source: false,
            role: HandleRole::FlowIn,
            x: 0.0,
            y: FLOW_Y,
            label: String::new(),
            ty: None,
        });
    }
    let labelled = labelled_exits(node.kind);
    if has_output(node.kind) && !shape && !labelled {
        handles.push(Handle {
            id: FLOW_OUT.into(),
            source: true,
            role: HandleRole::FlowOut,
            x: w,
            y: FLOW_Y,
            label: String::new(),
            ty: None,
        });
    }
    let pins_top = HEAD_H + SUM_H;
    let mut set = pins_of(node, types);
    if join {
        set.inputs.clear();
    }
    let rows = set.inputs.len().max(set.outputs.len());
    for i in 0..rows {
        let y = pins_top + i as f32 * ROW_H + ROW_H / 2.0;
        if let Some(p) = set.inputs.get(i) {
            handles.push(Handle {
                id: pin_handle_id(PinSide::In, &p.name),
                source: false,
                role: HandleRole::DataIn,
                x: 0.0,
                y,
                label: p.name.clone(),
                ty: Some(p.ty.clone()),
            });
        }
        if let Some(p) = set.outputs.get(i) {
            handles.push(Handle {
                id: pin_handle_id(PinSide::Out, &p.name),
                source: true,
                role: HandleRole::DataOut,
                x: w,
                y,
                label: p.name.clone(),
                ty: Some(p.ty.clone()),
            });
        }
    }
    let mut top = pins_top + rows as f32 * ROW_H;
    let mut add_row_y = None;
    if join {
        for label in join_inputs(&node.config) {
            handles.push(Handle {
                id: join_in_handle_id(&label),
                source: false,
                role: HandleRole::JoinIn,
                x: 0.0,
                y: top + ROW_H / 2.0,
                label,
                ty: None,
            });
            top += ROW_H;
        }
        add_row_y = Some(top + ROW_H / 2.0);
        top += ROW_H;
    }
    let failure = has_failure_exit(node.kind);
    if labelled {
        for label in source_handles(node.kind, &node.config) {
            handles.push(Handle {
                id: label.clone(),
                source: true,
                role: HandleRole::Exit,
                x: w,
                y: top + ROW_H / 2.0,
                label,
                ty: None,
            });
            top += ROW_H;
        }
        if node.kind == Kind::Parallel {
            add_row_y = Some(top + ROW_H / 2.0);
            top += ROW_H;
        }
    }
    if failure {
        handles.push(Handle {
            id: FAILURE_BRANCH.into(),
            source: true,
            role: HandleRole::Failure,
            x: w,
            y: top + ROW_H / 2.0,
            label: FAILURE_BRANCH.into(),
            ty: Some("string".into()),
        });
        top += ROW_H;
    }
    CardGeometry {
        w,
        h: top + PAD_BOTTOM,
        handles,
        pins_top,
        add_row_y,
    }
}

/// An edge's two endpoints in canvas coordinates (the node `x`/`y` plus the
/// handle's offset). A handle the card does not draw (an exec wire into a
/// break/make, a legacy edge on a labelled-exit card) falls back to the middle
/// of the card's right (source) or left (target) side, so every edge draws.
pub fn edge_endpoints(
    edge: &WorkflowEdge,
    from: &WorkflowNode,
    to: &WorkflowNode,
    types: &[WorkflowType],
) -> ((f32, f32), (f32, f32)) {
    let h = edge_handles(edge, Some(from), Some(to), types);
    let (gf, gt) = (card_geometry(from, types), card_geometry(to, types));
    let a = h
        .source_handle
        .as_deref()
        .and_then(|id| gf.handle(id, true))
        .map(|p| (p.x, p.y))
        .unwrap_or_else(|| {
            // A labelled-exit card's first exit, else the side's middle.
            gf.handles
                .iter()
                .find(|p| p.source && matches!(p.role, HandleRole::Exit))
                .map(|p| (p.x, p.y))
                .unwrap_or((gf.w, gf.h / 2.0))
        });
    let b = h
        .target_handle
        .as_deref()
        .and_then(|id| gt.handle(id, false))
        .map(|p| (p.x, p.y))
        .unwrap_or((0.0, gt.h / 2.0));
    (
        (from.x as f32 + a.0, from.y as f32 + a.1),
        (to.x as f32 + b.0, to.y as f32 + b.1),
    )
}

// ---------------------------------------------------------------------------
// Auto layout (layout.ts) and the edit panel's placement (workflowLayout.ts)
// ---------------------------------------------------------------------------

/// A card to lay out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutNode {
    pub id: i64,
    pub w: f64,
    pub h: f64,
}

/// An edge for the layout. `order` ranks it among its source's out-edges (a
/// parallel node's output order); `in_order` among its target's in-edges (a
/// join's input order).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutEdge {
    pub from: i64,
    pub to: i64,
    pub order: Option<i64>,
    pub in_order: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutDirection {
    Vertical,
    Horizontal,
}

const GAP_LAYER: f64 = 80.0;
const GAP_NODE: f64 = 40.0;
const ORIGIN: f64 = 48.0;

/// Longest-path rank per id, after discarding cycle-forming (DFS back) edges.
fn rank_frames(ids: &[i64], edges: &[LayoutEdge]) -> HashMap<i64, usize> {
    let known: HashSet<i64> = ids.iter().copied().collect();
    let mut adj: HashMap<i64, Vec<i64>> = ids.iter().map(|&i| (i, Vec::new())).collect();
    for e in edges {
        if e.from == e.to || !known.contains(&e.from) || !known.contains(&e.to) {
            continue;
        }
        adj.get_mut(&e.from).unwrap().push(e.to);
    }
    let mut forward: HashMap<i64, Vec<i64>> = ids.iter().map(|&i| (i, Vec::new())).collect();
    let mut color: HashMap<i64, u8> = ids.iter().map(|&i| (i, 0)).collect();
    fn dfs(
        u: i64,
        adj: &HashMap<i64, Vec<i64>>,
        forward: &mut HashMap<i64, Vec<i64>>,
        color: &mut HashMap<i64, u8>,
    ) {
        color.insert(u, 1);
        for &v in &adj[&u] {
            if color[&v] == 1 {
                continue; // back edge: breaks a cycle, drop it
            }
            forward.get_mut(&u).unwrap().push(v);
            if color[&v] == 0 {
                dfs(v, adj, forward, color);
            }
        }
        color.insert(u, 2);
    }
    for &id in ids {
        if color[&id] == 0 {
            dfs(id, &adj, &mut forward, &mut color);
        }
    }
    let mut indegree: HashMap<i64, usize> = ids.iter().map(|&i| (i, 0)).collect();
    for id in ids {
        for v in &forward[id] {
            *indegree.get_mut(v).unwrap() += 1;
        }
    }
    let mut rank: HashMap<i64, usize> = ids.iter().map(|&i| (i, 0)).collect();
    let mut queue: Vec<i64> = ids.iter().copied().filter(|i| indegree[i] == 0).collect();
    let mut i = 0;
    while i < queue.len() {
        let u = queue[i];
        i += 1;
        for &v in &forward[&u] {
            let r = rank[&v].max(rank[&u] + 1);
            rank.insert(v, r);
            let d = indegree[&v] - 1;
            indegree.insert(v, d);
            if d == 0 {
                queue.push(v);
            }
        }
    }
    rank
}

/// Top-left positions that lay `frames` out in ranked layers flowing in
/// `direction`: a small layered (Sugiyama-style) layout. An edge spanning more
/// than one layer gets a zero-size dummy in each layer it crosses (so a clear
/// channel opens beside the nodes between its ends); dummies are ordered like
/// any member of their layer and dropped from the result. Order within a layer
/// follows a barycenter of the predecessors' order in the previous layer.
pub fn layout_nodes(
    frames: &[LayoutNode],
    edges: &[LayoutEdge],
    direction: LayoutDirection,
) -> HashMap<i64, (f64, f64)> {
    let ids: Vec<i64> = frames.iter().map(|f| f.id).collect();
    let by_id: HashMap<i64, LayoutNode> = frames.iter().map(|f| (f.id, *f)).collect();
    let rank = rank_frames(&ids, edges);

    let max_rank = ids.iter().map(|i| rank[i] as i64).max().unwrap_or(-1);
    let mut layers: Vec<Vec<i64>> = (0..(max_rank + 1)).map(|_| Vec::new()).collect();
    let mut input_order: HashMap<i64, f64> = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i as f64))
        .collect();
    for &id in &ids {
        layers[rank[&id]].push(id);
    }

    let mut predecessors: HashMap<i64, Vec<i64>> = ids.iter().map(|&i| (i, Vec::new())).collect();
    let mut edge_order: HashMap<i64, i64> = HashMap::new();
    let note_order = |m: &mut HashMap<i64, i64>, id: i64, order: Option<i64>| {
        if let Some(o) = order {
            let cur = m.get(&id).copied().unwrap_or(o);
            m.insert(id, cur.min(o));
        }
    };
    let mut join_order: HashMap<i64, i64> = HashMap::new();
    let mut next_dummy: i64 = -1;
    for e in edges {
        if e.from == e.to {
            continue;
        }
        let (Some(&ru), Some(&rv)) = (rank.get(&e.from), rank.get(&e.to)) else {
            continue;
        };
        if rv <= ru {
            continue; // a back edge or a same-layer edge: nothing to reserve
        }
        let mut prev = e.from;
        for layer in &mut layers[(ru + 1)..rv] {
            let dummy = next_dummy;
            next_dummy -= 1;
            layer.push(dummy);
            // Past every real frame's slot, so a barycenter tie resolves in the
            // frame's favour.
            input_order.insert(dummy, (ids.len() as i64 - next_dummy) as f64);
            predecessors.entry(dummy).or_default().push(prev);
            note_order(&mut edge_order, dummy, e.order);
            prev = dummy;
        }
        if let Some(io) = e.in_order {
            let cur = join_order.get(&prev).copied().unwrap_or(io);
            join_order.insert(prev, cur.min(io));
        }
        predecessors.entry(e.to).or_default().push(prev);
        if rv == ru + 1 {
            note_order(&mut edge_order, e.to, e.order);
        }
    }

    // A dummy is a point: it takes no cross-axis size of its own.
    let size_of = |id: i64| {
        by_id
            .get(&id)
            .copied()
            .unwrap_or(LayoutNode { id, w: 0.0, h: 0.0 })
    };

    let mut prev_order: HashMap<i64, usize> = HashMap::new();
    for layer in layers.iter_mut() {
        let mut keyed: Vec<(i64, f64)> = layer
            .iter()
            .map(|&id| {
                let preds = predecessors.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                let key = if preds.is_empty() {
                    input_order[&id]
                } else {
                    preds
                        .iter()
                        .map(|p| prev_order.get(p).copied().unwrap_or(0) as f64)
                        .sum::<f64>()
                        / preds.len() as f64
                };
                (id, key)
            })
            .collect();
        let big =
            |m: &HashMap<i64, i64>, id: i64| m.get(&id).map(|&v| v as f64).unwrap_or(f64::INFINITY);
        keyed.sort_by(|a, b| {
            a.1.total_cmp(&b.1)
                .then(big(&edge_order, a.0).total_cmp(&big(&edge_order, b.0)))
                .then(big(&join_order, a.0).total_cmp(&big(&join_order, b.0)))
                .then(input_order[&a.0].total_cmp(&input_order[&b.0]))
        });
        let mut order = HashMap::new();
        for (i, (id, _)) in keyed.iter().enumerate() {
            layer[i] = *id;
            order.insert(*id, i);
        }
        prev_order = order;
    }

    let vertical = direction == LayoutDirection::Vertical;
    let mut primary_offset = ORIGIN;
    let mut layer_primary = Vec::new();
    for layer in &layers {
        layer_primary.push(primary_offset);
        let max_size = layer
            .iter()
            .map(|&id| {
                if vertical {
                    size_of(id).h
                } else {
                    size_of(id).w
                }
            })
            .fold(0.0, f64::max);
        primary_offset += max_size + GAP_LAYER;
    }

    // Each layer's own cross-axis extent, so layers centre on each other.
    let cross_extent = |layer: &[i64]| -> f64 {
        layer
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                (if vertical {
                    size_of(id).w
                } else {
                    size_of(id).h
                }) + if i > 0 { GAP_NODE } else { 0.0 }
            })
            .sum()
    };
    let widest = layers.iter().map(|l| cross_extent(l)).fold(0.0, f64::max);

    let mut positions = HashMap::new();
    for (li, layer) in layers.iter().enumerate() {
        let mut cross = ORIGIN + ((widest - cross_extent(layer)) / 2.0).round();
        for &id in layer {
            let f = size_of(id);
            let size = if vertical { f.w } else { f.h };
            if id >= 0 {
                positions.insert(
                    id,
                    if vertical {
                        (cross, layer_primary[li])
                    } else {
                        (layer_primary[li], cross)
                    },
                );
            }
            cross += size + GAP_NODE;
        }
    }
    positions
}

/// The auto layout of a workflow's graph, left to right in ranked layers, with
/// each card's measured [`card_geometry`] size, a parallel's outputs and a
/// join's inputs keeping their order, positions rounded: node id to `(x, y)`.
pub fn auto_layout(
    nodes: &[WorkflowNode],
    edges: &[WorkflowEdge],
    types: &[WorkflowType],
) -> HashMap<i64, (f64, f64)> {
    let frames: Vec<LayoutNode> = nodes
        .iter()
        .map(|n| {
            let g = card_geometry(n, types);
            LayoutNode {
                id: n.id,
                w: g.w as f64,
                h: g.h as f64,
            }
        })
        .collect();
    let find = |id: i64| nodes.iter().find(|n| n.id == id);
    let ledges: Vec<LayoutEdge> = edges
        .iter()
        .map(|e| LayoutEdge {
            from: e.from_node,
            to: e.to_node,
            order: find(e.from_node)
                .and_then(|f| parallel_edge_order(f.kind, &f.config, e.branch.as_deref())),
            in_order: find(e.to_node)
                .filter(|_| e.kind == WorkflowEdgeKind::Exec)
                .and_then(|t| join_edge_order(t.kind, &t.config, e.to_pin.as_deref())),
        })
        .collect();
    layout_nodes(&frames, &ledges, LayoutDirection::Horizontal)
        .into_iter()
        .map(|(id, (x, y))| (id, (x.round(), y.round())))
        .collect()
}

pub const PANEL_W: f64 = 340.0;
pub const PANEL_H: f64 = 330.0;
pub const PANEL_GAP: f64 = 16.0;
const EDGE_MARGIN: f64 = 8.0;

/// A rectangle in viewport pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the floating edit panel sits beside its node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub right_side: bool,
    pub left: f64,
    pub top: f64,
    /// The dashed wire from the panel's near edge...
    pub from: (f64, f64),
    /// ...to the node's.
    pub to: (f64, f64),
}

/// Places a panel beside `node` on the side with more room, vertically
/// centred on it, kept fully inside the viewport.
pub fn place_panel(node: Rect, viewport: (f64, f64), panel: (f64, f64)) -> Placement {
    let room_right = viewport.0 - (node.left + node.width);
    let right_side = room_right >= node.left;
    let raw_left = if right_side {
        node.left + node.width + PANEL_GAP
    } else {
        node.left - PANEL_GAP - panel.0
    };
    let left = raw_left.clamp(
        EDGE_MARGIN,
        (viewport.0 - panel.0 - EDGE_MARGIN).max(EDGE_MARGIN),
    );
    let raw_top = node.top + node.height / 2.0 - panel.1 / 2.0;
    let top = raw_top.clamp(
        EDGE_MARGIN,
        (viewport.1 - panel.1 - EDGE_MARGIN).max(EDGE_MARGIN),
    );
    let node_y = node.top + node.height / 2.0;
    Placement {
        right_side,
        left,
        top,
        from: (
            if right_side { left } else { left + panel.0 },
            node_y.clamp(top, top + panel.1),
        ),
        to: (
            if right_side {
                node.left + node.width
            } else {
                node.left
            },
            node_y,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::Store;
    use serde_json::json;

    fn tf(name: &str, ty: &str) -> WorkflowTypeField {
        WorkflowTypeField {
            name: name.into(),
            ty: ty.into(),
        }
    }

    fn review() -> WorkflowType {
        WorkflowType {
            name: "Review".into(),
            fields: vec![tf("score", "number"), tf("ok", "bool")],
        }
    }

    fn node(id: i64, kind: Kind, config: Value) -> WorkflowNode {
        WorkflowNode {
            id,
            workflow_id: 1,
            kind,
            title: format!("n{id}"),
            config,
            x: 0.0,
            y: 0.0,
            created_at: String::new(),
            updated_at: String::new(),
            pins: Default::default(),
        }
    }

    fn server_cli(id: i64, title: &str) -> WorkflowNode {
        let mut n = node(id, Kind::Cli, json!({"command": "x"}));
        n.title = title.into();
        // `WorkflowPins` is not exported from core: build it through serde.
        n.pins = serde_json::from_value(json!({
            "in": [{"name": "stdin", "ty": "string"}],
            "out": [
                {"name": "stdout", "ty": "string"},
                {"name": "stderr", "ty": "string"},
                {"name": "exit_code", "ty": "number"},
            ],
        }))
        .unwrap();
        n
    }

    fn edge(
        id: i64,
        from: i64,
        to: i64,
        kind: WorkflowEdgeKind,
        from_pin: Option<&str>,
        to_pin: Option<&str>,
    ) -> WorkflowEdge {
        WorkflowEdge {
            id,
            workflow_id: 1,
            from_node: from,
            to_node: to,
            branch: None,
            from_pin: from_pin.map(String::from),
            to_pin: to_pin.map(String::from),
            kind,
        }
    }

    const EXEC: WorkflowEdgeKind = WorkflowEdgeKind::Exec;
    const DATA: WorkflowEdgeKind = WorkflowEdgeKind::Data;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    // --- workflowTypes.test.ts ---

    #[test]
    fn types_match_any_or_equal() {
        assert!(types_match("any", "number"));
        assert!(types_match("Review", "any"));
        assert!(types_match("Review", "Review"));
        assert!(!types_match("number", "Review"));
        assert!(!types_match("list<string>", "string"));
    }

    #[test]
    fn pin_colours() {
        assert_eq!(pin_color_var("string"), "--cyan");
        assert_eq!(pin_color_var("number"), "--amber");
        assert_eq!(pin_color_var("bool"), "--red");
        assert_eq!(pin_color_var("list<number>"), "--amber");
        assert_eq!(pin_color_var("Review"), pin_color_var("Review"));
        assert!(pin_color_var("Review").starts_with("--"));
    }

    #[test]
    fn pins_of_and_pin_type() {
        let types = [review()];
        let b = node(1, Kind::Break, json!({"struct": "Review"}));
        assert_eq!(pins_of(&b, &types).inputs, vec![tf("value", "Review")]);
        let names: Vec<_> = pins_of(&b, &types)
            .outputs
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["score", "ok"]);
        let m = node(2, Kind::Make, json!({"struct": "Review"}));
        assert_eq!(pins_of(&m, &types).outputs, vec![tf("value", "Review")]);
        let c = node(
            3,
            Kind::Cli,
            json!({"command": "x", "pins": {"out": [{"name": "result", "ty": "Review"}]}}),
        );
        assert_eq!(
            pin_type(&c, PinSide::Out, None, &types).as_deref(),
            Some("Review")
        );
        assert_eq!(
            pin_type(&c, PinSide::In, None, &types).as_deref(),
            Some("any")
        );
        assert_eq!(pin_type(&c, PinSide::Out, Some("nope"), &types), None);
    }

    #[test]
    fn refusal_names_both_types() {
        let types = [review()];
        let num = node(
            1,
            Kind::Cli,
            json!({"command": "x", "pins": {"out": [{"name": "result", "ty": "number"}]}}),
        );
        let rev = node(
            2,
            Kind::Cli,
            json!({"command": "x", "pins": {"in": [{"name": "input", "ty": "Review"}]}}),
        );
        let plain = node(3, Kind::Cli, json!({"command": "x"}));
        let why = refusal_reason(&num, None, &rev, None, &types).unwrap();
        assert!(why.contains("number") && why.contains("Review"));
        assert_eq!(refusal_reason(&num, None, &plain, None, &types), None);
        let brk = node(4, Kind::Break, json!({"struct": "Review"}));
        assert_eq!(
            refusal_reason(&brk, Some("score"), &num, None, &types),
            None
        );
        assert!(
            refusal_reason(&brk, Some("ok"), &rev, None, &types)
                .unwrap()
                .contains("bool")
        );
        assert!(
            refusal_reason(&brk, Some("nope"), &rev, None, &types)
                .unwrap()
                .contains("n4")
        );
    }

    #[test]
    fn shape_plans() {
        let types = [review()];
        assert_eq!(
            shape_plan(PinSide::Out, "Review", &types).unwrap().kind,
            Kind::Break
        );
        assert_eq!(
            shape_plan(PinSide::In, "Review", &types).unwrap().title,
            "Make Review"
        );
        assert!(shape_plan(PinSide::Out, "number", &types).is_none());
        assert!(shape_plan(PinSide::Out, "list<Review>", &types).is_none());
    }

    #[test]
    fn type_draft_validation() {
        let r = review();
        assert_eq!(validate_type_draft(std::slice::from_ref(&r)), None);
        let dup = WorkflowType {
            name: "review".into(),
            ..r.clone()
        };
        assert!(
            validate_type_draft(&[r.clone(), dup])
                .unwrap()
                .contains("twice")
        );
        let reserved = WorkflowType {
            name: "string".into(),
            fields: vec![],
        };
        assert!(
            validate_type_draft(&[reserved])
                .unwrap()
                .contains("valid type name")
        );
        let unknown = WorkflowType {
            name: "A".into(),
            fields: vec![tf("x", "Nope")],
        };
        assert!(validate_type_draft(&[unknown]).unwrap().contains("unknown"));
        let itself = WorkflowType {
            name: "A".into(),
            fields: vec![tf("x", "list<A>")],
        };
        assert!(validate_type_draft(&[itself]).unwrap().contains("itself"));
    }

    #[test]
    fn type_usages_lists_blockers() {
        let types = [review()];
        let mut c = node(
            3,
            Kind::Cli,
            json!({"command": "x", "pins": {"out": [{"name": "result", "ty": "Review"}]}}),
        );
        c.title = "Src".into();
        let mut b = node(4, Kind::Break, json!({"struct": "Review"}));
        b.title = "Brk".into();
        assert_eq!(
            type_usages("Review", &[c, b], &types),
            ["Src · result", "Brk"]
        );
        assert!(type_usages("Review", &[], &types).is_empty());
    }

    #[test]
    fn handle_ids_and_default_pin() {
        let types = [review()];
        let id = pin_handle_id(PinSide::Out, "score");
        assert_eq!(
            pin_of_handle(PinSide::Out, Some(&id)).as_deref(),
            Some("score")
        );
        assert_eq!(pin_of_handle(PinSide::In, Some(&id)), None);
        assert_eq!(pin_of_handle(PinSide::Out, Some("true")), None);
        let c = node(
            3,
            Kind::Cli,
            json!({"command": "x", "pins": {"out": [{"name": "result", "ty": "Review"}]}}),
        );
        assert_eq!(
            effective_pin(&c, PinSide::Out, None, &types).as_deref(),
            Some("result")
        );
        assert_eq!(effective_pin(&c, PinSide::In, None, &types), None);
        let b = node(4, Kind::Break, json!({"struct": "Review"}));
        assert_eq!(
            effective_pin(&b, PinSide::In, None, &types).as_deref(),
            Some("value")
        );
    }

    #[test]
    fn server_pins_follow_declared_ones() {
        let types = [review()];
        let a = server_cli(1, "A");
        let outs: Vec<_> = pins_of(&a, &types)
            .outputs
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(outs, ["stdout", "stderr", "exit_code"]);
        assert_eq!(
            pin_type(&a, PinSide::Out, Some("exit_code"), &types).as_deref(),
            Some("number")
        );
        assert_eq!(
            pin_type(&a, PinSide::Out, None, &types).as_deref(),
            Some("any")
        );
        assert_eq!(effective_pin(&a, PinSide::Out, None, &types), None);
        let mut d = a.clone();
        d.config = json!({"command": "x", "pins": {"out": [{"name": "stderr", "ty": "Review"}]}});
        assert_eq!(
            pins_of(&d, &types).outputs,
            vec![
                tf("stderr", "Review"),
                tf("stdout", "string"),
                tf("exit_code", "number")
            ]
        );
    }

    #[test]
    fn wire_kinds() {
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        let brk = node(3, Kind::Break, json!({"struct": "Review"}));
        let mk = node(4, Kind::Make, json!({"struct": "Review"}));
        assert_eq!(wire_kind(&a, Some("stderr"), &b, Some("stdin")), DATA);
        assert_eq!(wire_kind(&a, Some("stderr"), &b, None), EXEC);
        assert_eq!(wire_kind(&a, None, &b, Some("stdin")), EXEC);
        assert_eq!(wire_kind(&a, Some("stdout"), &brk, Some("value")), EXEC);
        assert_eq!(wire_kind(&mk, Some("value"), &b, Some("stdin")), EXEC);
    }

    fn handles(
        e: &WorkflowEdge,
        from: &WorkflowNode,
        to: &WorkflowNode,
    ) -> (Option<String>, Option<String>) {
        let h = edge_handles(e, Some(from), Some(to), &[review()]);
        (h.source_handle, h.target_handle)
    }

    fn some(a: &str, b: &str) -> (Option<String>, Option<String>) {
        (Some(a.into()), Some(b.into()))
    }

    #[test]
    fn exec_edges_attach_to_arrows_and_data_edges_to_pins() {
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        let mut t = node(
            3,
            Kind::Trigger,
            json!({"pins": {"out": [{"name": "event", "ty": "string"}]}}),
        );
        t.pins =
            serde_json::from_value(json!({"in": [], "out": [{"name": "event", "ty": "string"}]}))
                .unwrap();
        let flow = some(FLOW_OUT, FLOW_IN);
        assert_eq!(handles(&edge(1, 1, 2, EXEC, None, None), &a, &b), flow);
        assert_eq!(handles(&edge(1, 3, 1, EXEC, None, None), &t, &a), flow);
        // Pins named on an exec edge between ordinary nodes are ignored.
        assert_eq!(
            handles(&edge(1, 1, 2, EXEC, Some("stderr"), Some("stdin")), &a, &b),
            flow
        );
        // A labelled exit (failure) is its own handle.
        let mut f = edge(1, 1, 2, EXEC, None, None);
        f.branch = Some("failure".into());
        assert_eq!(handles(&f, &a, &b), some("failure", FLOW_IN));
        // A failure exit may feed its error text into a named pin.
        let mut fp = edge(1, 1, 2, EXEC, None, Some("stdin"));
        fp.branch = Some("failure".into());
        assert_eq!(handles(&fp, &a, &b), some("failure", "in:stdin"));
        // A labelled-exit card has no exec-out arrow: no branch keeps the fallback.
        let br = node(5, Kind::Branch, json!({}));
        assert_eq!(handles(&edge(1, 5, 2, EXEC, None, None), &br, &b).0, None);
        // A data edge joins its pins.
        assert_eq!(
            handles(&edge(1, 1, 2, DATA, Some("stderr"), Some("stdin")), &a, &b),
            some("out:stderr", "in:stdin")
        );
        // A break/make has only pins, and the wire into it keeps its named pin.
        let brk = node(4, Kind::Break, json!({"struct": "Review"}));
        assert_eq!(
            handles(
                &edge(1, 1, 4, EXEC, Some("stdout"), Some("value")),
                &a,
                &brk
            ),
            some("out:stdout", "in:value")
        );
        assert_eq!(
            handles(&edge(1, 1, 4, EXEC, None, None), &a, &brk),
            some(FLOW_OUT, "in:value")
        );
        assert_eq!(
            handles(&edge(1, 4, 2, EXEC, Some("score"), None), &brk, &b),
            some("out:score", FLOW_IN)
        );
    }

    #[test]
    fn mixed_wires_are_refused() {
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        assert!(
            mixed_wire_reason(&a, Some("stderr"), &b, None)
                .unwrap()
                .contains("data pin to an exec arrow")
        );
        assert!(
            mixed_wire_reason(&a, None, &b, Some("stdin"))
                .unwrap()
                .contains("exec arrow to a data pin")
        );
        assert_eq!(mixed_wire_reason(&a, None, &b, None), None);
        assert_eq!(
            mixed_wire_reason(&a, Some("stderr"), &b, Some("stdin")),
            None
        );
        let brk = node(4, Kind::Break, json!({"struct": "Review"}));
        assert_eq!(
            mixed_wire_reason(&a, Some("stdout"), &brk, Some("value")),
            None
        );
        let mk = node(5, Kind::Make, json!({"struct": "Review"}));
        assert_eq!(mixed_wire_reason(&mk, Some("value"), &b, None), None);
    }

    #[test]
    fn data_inputs_in_id_order() {
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        let mut p = node(3, Kind::Prompt, json!({"prompt": "x"}));
        p.title = "P".into();
        let nodes = [a.clone(), b.clone(), p.clone()];
        let edges = [
            edge(10, 1, 2, EXEC, None, None),
            edge(12, 1, 2, DATA, Some("stdout"), Some("stdin")),
            edge(11, 1, 2, DATA, Some("stderr"), Some("stdin")),
            edge(13, 1, 3, DATA, Some("stdout"), Some("model")),
            edge(14, 2, 3, DATA, Some("stdout"), Some("input")),
        ];
        let di = |pin: &str, from_pin: &str, shadowed: bool| DataInput {
            pin: pin.into(),
            from: "A".into(),
            from_pin: from_pin.into(),
            feeds_input: true,
            shadowed,
        };
        assert_eq!(
            data_inputs(&b, &edges, &nodes),
            vec![di("stdin", "stderr", false), di("stdin", "stdout", true)]
        );
        let got: Vec<_> = data_inputs(&p, &edges, &nodes)
            .into_iter()
            .map(|d| (d.pin, d.feeds_input, d.shadowed))
            .collect();
        assert_eq!(
            got,
            [
                ("model".to_string(), false, false),
                ("input".to_string(), true, false)
            ]
        );
        assert!(data_inputs(&a, &edges, &nodes).is_empty());
    }

    fn out_edge(
        from: i64,
        kind: WorkflowEdgeKind,
        branch: Option<&str>,
        from_pin: Option<&str>,
    ) -> WorkflowEdge {
        let mut e = edge(1, from, 99, kind, from_pin, None);
        e.branch = branch.map(String::from);
        e
    }

    #[test]
    fn exec_output_taken_rules() {
        let cli = node(1, Kind::Cli, json!({}));
        let par = node(2, Kind::Parallel, json!({"outputs": ["1", "2"]}));
        let brk = node(3, Kind::Break, json!({"struct": "Review"}));
        assert!(exec_output_taken(
            &[out_edge(1, EXEC, None, None)],
            &cli,
            None,
            None
        ));
        assert!(!exec_output_taken(&[], &cli, None, None));
        let edges = [out_edge(2, EXEC, Some("1"), None)];
        assert!(exec_output_taken(&edges, &par, Some("1"), None));
        assert!(!exec_output_taken(&edges, &par, Some("2"), None));
        // The failure exit is its own output.
        let f = [out_edge(1, EXEC, Some("failure"), None)];
        assert!(!exec_output_taken(&f, &cli, None, None));
        assert!(exec_output_taken(&f, &cli, Some("failure"), None));
        assert!(!exec_output_taken(
            &[out_edge(1, EXEC, None, None)],
            &cli,
            Some("failure"),
            None
        ));
        // A break node is keyed by its pin; a make by branch.
        let b = [out_edge(3, EXEC, None, Some("score"))];
        assert!(exec_output_taken(&b, &brk, None, Some("score")));
        assert!(!exec_output_taken(&b, &brk, None, Some("ok")));
        let make = node(4, Kind::Make, json!({"struct": "Review"}));
        assert!(exec_output_taken(
            &[out_edge(4, EXEC, None, Some("score"))],
            &make,
            None,
            Some("ok")
        ));
        // Data edges never count; other nodes' edges are ignored.
        assert!(!exec_output_taken(
            &[out_edge(1, DATA, None, Some("out"))],
            &cli,
            None,
            None
        ));
        assert!(!exec_output_taken(
            &[out_edge(9, EXEC, None, None)],
            &cli,
            None,
            None
        ));
    }

    #[test]
    fn parallel_exit_edge_leaves_on_its_label() {
        let par = node(2, Kind::Parallel, json!({"outputs": ["1", "2"]}));
        let to = node(5, Kind::Cli, json!({}));
        let mut e = edge(1, 2, 5, EXEC, None, None);
        e.branch = Some("2".into());
        assert_eq!(
            edge_handles(&e, Some(&par), Some(&to), &[])
                .source_handle
                .as_deref(),
            Some("2")
        );
    }

    #[test]
    fn join_inputs_attach_and_are_taken() {
        let join = node(9, Kind::Join, json!({"inputs": ["a", "b", "c"]}));
        let cli = node(1, Kind::Cli, json!({}));
        let exec = |to_pin: Option<&str>, branch: Option<&str>| {
            let mut e = edge(1, 1, 9, EXEC, None, to_pin);
            e.branch = branch.map(String::from);
            e
        };
        let tgt = |e: &WorkflowEdge| edge_handles(e, Some(&cli), Some(&join), &[]).target_handle;
        assert_eq!(tgt(&exec(Some("b"), None)).as_deref(), Some("join-in:b"));
        assert_eq!(tgt(&exec(None, None)).as_deref(), Some("join-in:a"));
        assert_eq!(tgt(&exec(Some("zz"), None)).as_deref(), Some("join-in:a"));
        assert_eq!(
            tgt(&exec(Some("c"), Some("failure"))).as_deref(),
            Some("join-in:c")
        );
        // Any other target keeps its single exec-in arrow.
        let from_join = edge(1, 9, 1, EXEC, None, None);
        assert_eq!(
            edge_handles(&from_join, Some(&join), Some(&cli), &[])
                .target_handle
                .as_deref(),
            Some("flow-in")
        );
        assert_eq!(
            join_input_of_handle(Some(&join_in_handle_id("x:y"))).as_deref(),
            Some("x:y")
        );
        assert_eq!(join_input_of_handle(Some("flow-in")), None);
        assert_eq!(join_input_of_handle(None), None);
        // One exec edge per input; a legacy null to_pin takes the first.
        let taken = [edge(1, 1, 9, EXEC, None, Some("a"))];
        assert!(join_input_taken(&taken, &join, Some("a")));
        assert!(!join_input_taken(&taken, &join, Some("b")));
        let legacy = [edge(1, 1, 9, EXEC, None, None)];
        assert!(join_input_taken(&legacy, &join, Some("a")));
        assert!(!join_input_taken(&legacy, &join, Some("b")));
        // Data edges, other targets and non-join targets do not count.
        assert!(!join_input_taken(
            &[edge(1, 1, 9, DATA, None, Some("a"))],
            &join,
            Some("a")
        ));
        assert!(!join_input_taken(
            &[edge(1, 1, 8, EXEC, None, Some("a"))],
            &join,
            Some("a")
        ));
        assert!(!join_input_taken(
            &[edge(1, 1, 1, EXEC, None, None)],
            &cli,
            None
        ));
        // A wire onto a join input is exec; a data pin onto it is refused.
        assert_eq!(wire_kind(&cli, None, &join, None), EXEC);
        assert_eq!(mixed_wire_reason(&cli, None, &join, None), None);
        assert!(
            mixed_wire_reason(&cli, Some("out"), &join, None)
                .unwrap()
                .contains("data pin to an exec arrow")
        );
    }

    // --- plan_wire (the canvas's onConnect) ---

    #[test]
    fn plan_wire_decides_the_edge() {
        let types = [review()];
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        let w = plan_wire(&a, FLOW_OUT, &b, FLOW_IN, &[], &types).unwrap();
        assert_eq!(
            w,
            Wire {
                from_node: 1,
                to_node: 2,
                branch: None,
                from_pin: None,
                to_pin: None,
                kind: EXEC
            }
        );
        let w = plan_wire(&a, "out:stderr", &b, "in:stdin", &[], &types).unwrap();
        assert_eq!(
            (w.kind, w.from_pin.as_deref(), w.to_pin.as_deref()),
            (DATA, Some("stderr"), Some("stdin"))
        );
        assert!(
            plan_wire(&a, "out:stderr", &b, FLOW_IN, &[], &types)
                .unwrap_err()
                .contains("data pin to an exec arrow")
        );
        assert!(
            plan_wire(&a, "out:exit_code", &b, "in:stdin", &[], &types)
                .unwrap_err()
                .contains("number to string")
        );
        assert!(plan_wire(&a, FLOW_OUT, &a, FLOW_IN, &[], &types).is_err());
        // A branch's verdict is the edge's branch.
        let br = node(5, Kind::Branch, json!({"op": "contains", "value": "x"}));
        let w = plan_wire(&br, "false", &b, FLOW_IN, &[], &types).unwrap();
        assert_eq!(w.branch.as_deref(), Some("false"));
        // One exec edge per output.
        let taken = [edge(1, 1, 2, EXEC, None, None)];
        assert_eq!(
            plan_wire(&a, FLOW_OUT, &b, FLOW_IN, &taken, &types).unwrap_err(),
            OUTPUT_TAKEN_MESSAGE
        );
        // The failure exit is its own output and carries a string.
        let w = plan_wire(&a, "failure", &b, FLOW_IN, &taken, &types).unwrap();
        assert_eq!(w.branch.as_deref(), Some("failure"));
        let w = plan_wire(&a, "failure", &b, "in:stdin", &taken, &types).unwrap();
        assert_eq!(w.to_pin.as_deref(), Some("stdin"));
        let num = node(
            6,
            Kind::Cli,
            json!({"pins": {"in": [{"name": "n", "ty": "number"}]}}),
        );
        assert!(
            plan_wire(&a, "failure", &num, "in:n", &[], &types)
                .unwrap_err()
                .contains("string to number")
        );
        // A join input is named, and taken once.
        let join = node(9, Kind::Join, json!({"inputs": ["a", "b"]}));
        let w = plan_wire(&a, FLOW_OUT, &join, "join-in:b", &[], &types).unwrap();
        assert_eq!(w.to_pin.as_deref(), Some("b"));
        let used = [edge(1, 5, 9, EXEC, None, Some("b"))];
        assert_eq!(
            plan_wire(&a, FLOW_OUT, &join, "join-in:b", &used, &types).unwrap_err(),
            INPUT_TAKEN_MESSAGE
        );
    }

    // --- workflowConfig.test.ts ---

    #[test]
    fn palette_covers_every_kind_once() {
        let listed: Vec<Kind> = NODE_KINDS.iter().map(|k| k.kind).collect();
        let mut grouped: Vec<Kind> = PALETTE_GROUPS
            .iter()
            .flat_map(|(_, ks)| ks.iter().copied())
            .collect();
        assert_eq!(grouped.len(), listed.len());
        grouped.sort_by_key(|k| k.as_str());
        let mut sorted = listed.clone();
        sorted.sort_by_key(|k| k.as_str());
        assert_eq!(grouped, sorted);
        // Every core kind is a palette kind or a break/make.
        for k in Kind::ALL {
            assert_eq!(kind_info(*k).kind, *k);
            assert!(listed.contains(k) || matches!(k, Kind::Break | Kind::Make));
        }
    }

    #[test]
    fn default_configs() {
        assert_eq!(
            default_config(Kind::Script, Some("notes"), None, None),
            json!({"script": "notes", "values": {}})
        );
        assert_eq!(
            default_config(Kind::Script, None, None, None),
            json!({"script": "unset", "values": {}})
        );
        assert_eq!(
            default_config(Kind::Parallel, None, None, None),
            json!({"outputs": ["1", "2"]})
        );
        assert_eq!(
            default_config(Kind::Join, None, None, None),
            json!({"inputs": ["1", "2"]})
        );
    }

    #[test]
    fn every_palette_kind_is_created_by_the_store_with_its_default_config() {
        use naru::core::WorkflowNodeNew;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("t.db")).unwrap();
        store.create_workflow(None, "defaults-child", None).unwrap();
        for info in NODE_KINDS {
            // A workflow holds at most one trigger node, so one workflow per kind.
            let wf = store
                .create_workflow(None, info.kind.as_str(), None)
                .unwrap();
            // A sub-workflow names a workflow that exists.
            let child = (info.kind == Kind::Subworkflow).then_some("defaults-child");
            let created = store.create_workflow_node(
                wf.id,
                &WorkflowNodeNew {
                    kind: info.kind,
                    title: info.title.into(),
                    config: Some(default_config(info.kind, None, None, child)),
                    x: Some(0.0),
                    y: Some(0.0),
                },
            );
            let created = created.unwrap_or_else(|e| panic!("{}: {e:?}", info.kind.as_str()));
            // The card geometry of what the store returned is well formed.
            let g = card_geometry(&created, &[]);
            assert!(g.w > 0.0 && g.h > 0.0, "{}", info.kind.as_str());
        }
    }

    #[test]
    fn summaries_read_like_the_mockup() {
        let sum = |k, c: Value| summarize(k, &c);
        assert_eq!(
            sum(
                Kind::Prompt,
                json!({"model": "haiku", "thinking": false, "prompt": "x"})
            ),
            "Haiku · prompt"
        );
        assert_eq!(
            sum(
                Kind::Prompt,
                json!({"model": "local:llama3", "thinking": true, "prompt": "x"})
            ),
            "local:llama3 · thinking · prompt"
        );
        assert_eq!(
            sum(Kind::Branch, json!({"op": "score_above", "value": 0.8})),
            "score > 0.8"
        );
        assert_eq!(
            sum(
                Kind::Decide,
                json!({"question": "q", "options": ["a", "b"], "threshold": 0.7})
            ),
            "a | b · ≥ 0.7"
        );
        assert_eq!(sum(Kind::Trigger, json!({"mode": "manual"})), "manual");
        assert_eq!(
            sum(Kind::Trigger, json!({"mode": "time", "every_minutes": 10})),
            "every 10 min"
        );
        assert_eq!(
            sum(
                Kind::Trigger,
                json!({"mode": "ambient", "events": ["idea", "wake"]})
            ),
            "ambient · idea, wake"
        );
        assert_eq!(
            sum(
                Kind::Trigger,
                json!({"mode": "voice", "phrase": "capture a thought"})
            ),
            "voice · “capture a thought”"
        );
        assert_eq!(
            sum(Kind::Output, json!({"target": "log", "log": "ambient"})),
            "log · ambient"
        );
        assert_eq!(
            sum(
                Kind::Output,
                json!({"target": "inbox", "task_id": 7, "kind": "task-summary"})
            ),
            "inbox · task 7"
        );
        assert_eq!(sum(Kind::Parallel, json!({})), "fan out");
        assert_eq!(sum(Kind::Join, json!({})), "wait for all");
        assert_eq!(sum(Kind::Delay, json!({"seconds": 5})), "wait 5s");
        assert_eq!(
            sum(Kind::Gate, json!({"timeout_secs": 3600})),
            "approval · 3600s"
        );
        assert_eq!(
            sum(
                Kind::Http,
                json!({"method": "GET", "url": "http://127.0.0.1/"})
            ),
            "GET 127.0.0.1/"
        );
        assert_eq!(
            sum(
                Kind::Retry,
                json!({"wrap": {"kind": "cli"}, "attempts": 3, "backoff_ms": 1000, "backoff_factor": 2, "timeout_secs": 60})
            ),
            "retry ×3 · 1000ms ×2 · 60s timeout · cli"
        );
        assert_eq!(
            sum(Kind::Task, json!({"action": "update", "task": 4})),
            "update · #4"
        );
    }

    #[test]
    fn long_command_clips_to_one_line() {
        let line = summarize(
            Kind::Cli,
            &json!({"command": format!("echo {}\nsecond line", "a".repeat(100))}),
        );
        assert!(line.chars().count() <= 34);
        assert!(line.ends_with('…'));
        assert!(!line.contains('\n'));
    }

    #[test]
    fn summaries_never_panic_on_a_malformed_config() {
        for k in Kind::ALL {
            summarize(*k, &json!({}));
            summarize(*k, &json!(null));
            summarize(
                *k,
                &json!({"wrap": 3, "options": 4, "cases": "x", "seconds": "a"}),
            );
        }
    }

    #[test]
    fn graph_rules() {
        assert_eq!(branch_for_handle(Kind::Cli, Some("false")), None);
        assert_eq!(
            branch_for_handle(Kind::Branch, Some("false")).as_deref(),
            Some("false")
        );
        assert_eq!(
            branch_for_handle(Kind::Branch, Some("true")).as_deref(),
            Some("true")
        );
        assert_eq!(
            branch_for_handle(Kind::Branch, None).as_deref(),
            Some("true")
        );
        assert_eq!(
            branch_for_handle(Kind::Decide, Some("ship")).as_deref(),
            Some("ship")
        );
        assert_eq!(
            branch_for_handle(Kind::Decide, None).as_deref(),
            Some("fallback")
        );
        assert_eq!(
            branch_for_handle(Kind::Decide, Some("")).as_deref(),
            Some("fallback")
        );
        assert_eq!(
            sourceh(Kind::Decide, json!({"options": ["a", "b"]})),
            ["a", "b", "fallback"]
        );
        assert_eq!(sourceh(Kind::Decide, json!({})), ["fallback"]);
        assert_eq!(sourceh(Kind::Branch, json!({})), ["true", "false"]);
        assert!(sourceh(Kind::Cli, json!({})).is_empty());
        assert_eq!(sourceh(Kind::Gate, json!({})), ["approved", "rejected"]);
        assert_eq!(sourceh(Kind::Trycatch, json!({})), ["ok", "caught"]);
        for k in [
            Kind::Cli,
            Kind::Branch,
            Kind::Decide,
            Kind::Switch,
            Kind::Gate,
            Kind::Trycatch,
            Kind::Trigger,
        ] {
            assert_eq!(
                branch_for_handle(k, Some("failure")).as_deref(),
                Some("failure")
            );
        }
        assert!(has_failure_exit(Kind::Cli) && has_failure_exit(Kind::Decide));
        assert!(
            !has_failure_exit(Kind::Comment)
                && !has_failure_exit(Kind::Break)
                && !has_failure_exit(Kind::Make)
        );
        assert_eq!(edge_label_class(Some("failure")), "wf-edge-failure");
        assert_eq!(edge_label_class(Some("true")), "wf-edge-true");
        assert_eq!(edge_label_class(Some("a b\"c")), "");
        assert_eq!(edge_label_class(None), "");
        assert!(!has_input(Kind::Trigger) && has_input(Kind::Cli));
        assert!(!has_output(Kind::Output) && has_output(Kind::Branch));
        assert!(edge_needs_branch(Kind::Switch) && !edge_needs_branch(Kind::Cli));
    }

    fn sourceh(k: Kind, c: Value) -> Vec<String> {
        source_handles(k, &c)
    }

    #[test]
    fn switch_handles_and_defaults() {
        let cases = json!({"op": "contains", "cases": [{"match": "red", "label": "r"}, {"match": "blue", "label": ""}]});
        assert_eq!(sourceh(Kind::Switch, cases), ["r", "blue", "default"]);
        assert_eq!(sourceh(Kind::Switch, json!({})), ["default"]);
        assert_eq!(
            branch_for_handle(Kind::Switch, Some("r")).as_deref(),
            Some("r")
        );
        assert_eq!(
            branch_for_handle(Kind::Switch, None).as_deref(),
            Some("default")
        );
        assert_eq!(
            branch_for_handle(Kind::Switch, Some("")).as_deref(),
            Some("default")
        );
        assert_eq!(
            branch_for_handle(Kind::Gate, Some("rejected")).as_deref(),
            Some("rejected")
        );
        assert_eq!(
            branch_for_handle(Kind::Gate, None).as_deref(),
            Some("approved")
        );
        assert_eq!(
            branch_for_handle(Kind::Trycatch, Some("caught")).as_deref(),
            Some("caught")
        );
    }

    #[test]
    fn parallel_outputs_and_join_inputs() {
        assert_eq!(
            parallel_outputs(&json!({"outputs": ["a", "b", "c"]})),
            ["a", "b", "c"]
        );
        assert_eq!(parallel_outputs(&json!({})), ["1", "2"]);
        assert_eq!(
            sourceh(Kind::Parallel, json!({"outputs": ["x", "y"]})),
            ["x", "y"]
        );
        assert_eq!(
            join_inputs(&json!({"inputs": ["a", "b", "c"]})),
            ["a", "b", "c"]
        );
        assert_eq!(join_inputs(&json!({})), ["1", "2"]);
        assert_eq!(next_output_label(&s(&["1", "2"])), "3");
        assert_eq!(next_output_label(&s(&["1", "3"])), "2");
        assert_eq!(next_output_label(&s(&["a", "b"])), "1");
        let none = HashSet::new();
        let used3: HashSet<String> = ["3".to_string()].into();
        assert!(can_remove_output(&s(&["1", "2", "3"]), &none, "3"));
        assert!(!can_remove_output(&s(&["1", "2", "3"]), &used3, "3"));
        assert!(!can_remove_output(&s(&["1", "2"]), &none, "2"));
        assert_eq!(
            branch_for_handle(Kind::Parallel, Some("2")).as_deref(),
            Some("2")
        );
        assert_eq!(
            branch_for_handle(Kind::Parallel, Some("failure")).as_deref(),
            Some("failure")
        );
    }

    #[test]
    fn used_labels() {
        let mut e = edge(1, 7, 8, EXEC, None, None);
        let labels = s(&["a", "b", "c"]);
        let used = |edges: &[WorkflowEdge]| {
            let mut v: Vec<_> = used_output_labels(edges, 7, &labels).into_iter().collect();
            v.sort();
            v
        };
        assert_eq!(used(&[e.clone()]), ["a"]);
        e.branch = Some("b".into());
        let data = edge(2, 7, 8, DATA, None, None);
        let other = edge(3, 8, 9, EXEC, None, None);
        assert_eq!(used(&[e, data, other]), ["b"]);
        let into = |kind, to_pin: Option<&str>, to_node| edge(1, 1, to_node, kind, None, to_pin);
        let inputs = |edges: &[WorkflowEdge]| {
            let mut v: Vec<_> = used_input_labels(edges, 7, &labels).into_iter().collect();
            v.sort();
            v
        };
        assert_eq!(inputs(&[into(EXEC, None, 7)]), ["a"]);
        assert_eq!(
            inputs(&[
                into(EXEC, Some("b"), 7),
                into(DATA, Some("c"), 7),
                into(EXEC, Some("c"), 8)
            ]),
            ["b"]
        );
    }

    #[test]
    fn join_input_and_edge_orders() {
        let ab = s(&["a", "b"]);
        assert_eq!(join_input_of(&ab, Some("b")).as_deref(), Some("b"));
        assert_eq!(join_input_of(&ab, None).as_deref(), Some("a"));
        assert_eq!(join_input_of(&ab, Some("zz")).as_deref(), Some("a"));
        assert_eq!(join_input_of(&[], None), None);
        assert_eq!(
            join_edge_order(Kind::Join, &json!({"inputs": ["a", "b"]}), Some("b")),
            Some(1)
        );
        assert_eq!(
            join_edge_order(Kind::Join, &json!({"inputs": ["a", "b"]}), None),
            Some(0)
        );
        assert_eq!(join_edge_order(Kind::Cli, &json!({}), Some("b")), None);
        let cfg = json!({"outputs": ["a", "b"]});
        assert_eq!(
            parallel_edge_order(Kind::Parallel, &cfg, Some("b")),
            Some(1)
        );
        assert_eq!(
            parallel_edge_order(Kind::Parallel, &cfg, Some("failure")),
            Some(2)
        );
        assert_eq!(parallel_edge_order(Kind::Parallel, &cfg, None), None);
        assert_eq!(parallel_edge_order(Kind::Switch, &cfg, Some("b")), None);
    }

    #[test]
    fn kind_colours() {
        assert_eq!(kind_color_var(Kind::Trigger), "--red");
        for k in [
            Kind::Schedule,
            Kind::Webhook,
            Kind::TaskEvent,
            Kind::FileWatch,
        ] {
            assert_eq!(kind_color_var(k), "--red");
        }
        assert_eq!(kind_color_var(Kind::Output), "--green");
        for k in [Kind::File, Kind::Memory, Kind::Verify, Kind::Board] {
            assert_eq!(kind_color_var(k), "--green");
        }
        assert_eq!(kind_color_var(Kind::Decide), "--violet");
        assert_eq!(kind_color_var(Kind::Script), "--cyan");
        for k in [
            Kind::ParseJson,
            Kind::Variable,
            Kind::MapFilter,
            Kind::ForEach,
            Kind::Gate,
            Kind::Subworkflow,
        ] {
            assert_eq!(kind_color_var(k), "--amber");
        }
        assert_eq!(kind_color_var(Kind::Parallel), kind_color_var(Kind::Join));
        assert_eq!(kind_color_var(Kind::Comment), "--muted");
    }

    #[test]
    fn webhook_samples() {
        assert_eq!(webhook_sample("list<number>"), "[]");
        assert_eq!(webhook_sample("string"), "\"text\"");
        assert_eq!(webhook_sample(""), "{\"hello\":\"world\"}");
        assert_eq!(webhook_sample("Review"), "{}");
    }

    // --- the generic inspector ---

    #[test]
    fn config_fields_and_edits() {
        let cfg = json!({"model": "haiku", "thinking": false, "attempts": 3, "values": {"a": "b"}});
        let f = config_fields(&cfg);
        let by = |k: &str| f.iter().find(|x| x.key == k).unwrap().clone();
        assert_eq!(by("model").kind, FieldKind::Text);
        assert_eq!(by("model").text, "haiku");
        assert_eq!(by("thinking").kind, FieldKind::Bool);
        assert!(!by("thinking").flag);
        assert_eq!(
            (by("attempts").kind, by("attempts").text.as_str()),
            (FieldKind::Number, "3")
        );
        assert_eq!(by("values").kind, FieldKind::Json);
        assert!(config_fields(&json!(3)).is_empty());

        let c = apply_text(&cfg, "attempts", FieldKind::Number, " 5 ").unwrap();
        assert_eq!(c["attempts"], json!(5));
        assert_eq!(
            apply_text(&cfg, "attempts", FieldKind::Number, "0.5").unwrap()["attempts"],
            json!(0.5)
        );
        assert_eq!(
            apply_text(&cfg, "attempts", FieldKind::Number, "x").unwrap_err(),
            "attempts must be a number"
        );
        assert_eq!(
            apply_text(&cfg, "attempts", FieldKind::Number, "").unwrap_err(),
            "attempts must be a number"
        );
        let c = apply_text(&cfg, "values", FieldKind::Json, "{\"k\": 1}").unwrap();
        assert_eq!(c["values"], json!({"k": 1}));
        assert!(
            apply_text(&cfg, "values", FieldKind::Json, "{")
                .unwrap_err()
                .starts_with("values is not valid JSON")
        );
        let c = apply_text(&cfg, "model", FieldKind::Text, "opus").unwrap();
        assert_eq!(c["model"], json!("opus"));
        // The rest of the config is untouched.
        assert_eq!(c["attempts"], json!(3));
        // A new key on an empty config.
        assert_eq!(
            apply_text(&json!({}), "x", FieldKind::Text, "y").unwrap(),
            json!({"x": "y"})
        );
    }

    #[test]
    fn fixed_choices() {
        assert_eq!(choices(Kind::Trigger, "mode"), Some(TRIGGER_MODES));
        assert_eq!(choices(Kind::Branch, "op"), Some(BRANCH_OPS));
        assert_eq!(choices(Kind::Output, "target"), Some(OUTPUT_TARGETS));
        assert_eq!(choices(Kind::Http, "method"), Some(HTTP_METHODS));
        assert_eq!(choices(Kind::Cli, "command"), None);
        // Every default value that has a fixed list is in it.
        for info in NODE_KINDS {
            let cfg = default_config(info.kind, None, None, None);
            for (k, v) in cfg.as_object().unwrap() {
                if let (Some(list), Some(v)) = (choices(info.kind, k), v.as_str()) {
                    assert!(list.contains(&v), "{} {k}={v}", info.kind.as_str());
                }
            }
        }
    }

    // --- card geometry ---

    fn at<'a>(g: &'a CardGeometry, id: &str, source: bool) -> &'a Handle {
        g.handle(id, source)
            .unwrap_or_else(|| panic!("no handle {id}"))
    }

    #[test]
    fn plain_card_has_arrows_pins_and_a_foot_failure() {
        let types = [review()];
        let a = server_cli(1, "A");
        let g = card_geometry(&a, &types);
        let flow_in = at(&g, FLOW_IN, false);
        let flow_out = at(&g, FLOW_OUT, true);
        assert_eq!((flow_in.x, flow_out.x), (0.0, g.w));
        assert_eq!(flow_in.y, flow_out.y);
        // Pin rows: three outputs, one input, the input on the first row.
        assert_eq!(at(&g, "in:stdin", false).y, at(&g, "out:stdout", true).y);
        assert!(at(&g, "out:stderr", true).y > at(&g, "out:stdout", true).y);
        assert!(at(&g, "out:exit_code", true).y > at(&g, "out:stderr", true).y);
        // The failure exit is the lowest row, inside the card.
        let f = at(&g, "failure", true);
        assert!(f.y > at(&g, "out:exit_code", true).y && f.y < g.h);
        assert_eq!(f.role, HandleRole::Failure);
        // Hit testing finds it, only on the asked side.
        assert_eq!(
            g.handle_at(g.w - 1.0, f.y + 2.0, 8.0, Some(true))
                .map(|h| h.id.as_str()),
            Some("failure")
        );
        assert!(g.handle_at(g.w, f.y, 4.0, Some(false)).is_none());
        assert!(g.handle_at(100.0, 3.0, 8.0, None).is_none());
    }

    #[test]
    fn labelled_cards_draw_exits_in_rows_then_failure() {
        let d = node(1, Kind::Decide, json!({"options": ["a", "b"]}));
        let g = card_geometry(&d, &[]);
        assert!(g.handle(FLOW_OUT, true).is_none());
        let ys: Vec<f32> = ["a", "b", "fallback", "failure"]
            .iter()
            .map(|l| at(&g, l, true).y)
            .collect();
        assert!(ys.windows(2).all(|w| w[1] > w[0]));
        assert!(*ys.last().unwrap() < g.h);
        assert!(g.handle(FLOW_IN, false).is_some());
        // Branch: true / false then failure.
        let br = card_geometry(&node(2, Kind::Branch, json!({})), &[]);
        assert!(at(&br, "true", true).y < at(&br, "false", true).y);
        assert!(at(&br, "false", true).y < at(&br, "failure", true).y);
        // A parallel has an "add output" row after its exits.
        let p = card_geometry(
            &node(3, Kind::Parallel, json!({"outputs": ["1", "2", "3"]})),
            &[],
        );
        assert!(p.add_row_y.unwrap() > at(&p, "3", true).y);
    }

    #[test]
    fn join_card_has_one_input_row_per_label_and_no_flow_in() {
        let j = node(9, Kind::Join, json!({"inputs": ["a", "b", "c"]}));
        let g = card_geometry(&j, &[]);
        assert!(g.handle(FLOW_IN, false).is_none());
        let ys: Vec<f32> = ["a", "b", "c"]
            .iter()
            .map(|l| at(&g, &join_in_handle_id(l), false).y)
            .collect();
        assert!(ys.windows(2).all(|w| w[1] > w[0]));
        assert!(g.add_row_y.unwrap() > ys[2]);
        assert!(g.handle(FLOW_OUT, true).is_some());
        // The handle an edge names is a handle the card draws.
        let cli = node(1, Kind::Cli, json!({}));
        let e = edge(1, 1, 9, EXEC, None, Some("b"));
        let h = edge_handles(&e, Some(&cli), Some(&j), &[]);
        assert!(
            g.handle(h.target_handle.as_deref().unwrap(), false)
                .is_some()
        );
    }

    #[test]
    fn shapes_and_comments_have_no_flow_handles() {
        let types = [review()];
        let b = card_geometry(&node(1, Kind::Break, json!({"struct": "Review"})), &types);
        assert!(
            b.handles
                .iter()
                .all(|h| matches!(h.role, HandleRole::DataIn | HandleRole::DataOut))
        );
        assert_eq!(b.handles.len(), 3);
        let c = card_geometry(&node(2, Kind::Comment, json!({"color": "accent"})), &types);
        assert!(c.handles.is_empty());
    }

    #[test]
    fn every_saved_edge_handle_exists_on_its_card() {
        let types = [review()];
        let a = server_cli(1, "A");
        let b = server_cli(2, "B");
        let br = node(3, Kind::Branch, json!({}));
        let brk = node(4, Kind::Break, json!({"struct": "Review"}));
        let mut taken = edge(1, 3, 2, EXEC, None, None);
        taken.branch = Some("true".into());
        let cases: Vec<(WorkflowEdge, &WorkflowNode, &WorkflowNode)> = vec![
            (edge(1, 1, 2, EXEC, None, None), &a, &b),
            (edge(1, 1, 2, DATA, Some("stderr"), Some("stdin")), &a, &b),
            (taken, &br, &b),
            (edge(1, 1, 4, EXEC, Some("stdout"), Some("value")), &a, &brk),
            (edge(1, 4, 2, EXEC, Some("score"), None), &brk, &b),
        ];
        for (e, from, to) in cases {
            let h = edge_handles(&e, Some(from), Some(to), &types);
            let (gf, gt) = (card_geometry(from, &types), card_geometry(to, &types));
            assert!(
                gf.handle(h.source_handle.as_deref().unwrap(), true)
                    .is_some(),
                "{e:?}"
            );
            assert!(
                gt.handle(h.target_handle.as_deref().unwrap(), false)
                    .is_some(),
                "{e:?}"
            );
        }
    }

    #[test]
    fn endpoints_add_the_node_position_and_fall_back_to_the_card_side() {
        let types = [review()];
        let mut a = server_cli(1, "A");
        a.x = 100.0;
        a.y = 50.0;
        let mut b = server_cli(2, "B");
        b.x = 400.0;
        b.y = 10.0;
        let e = edge(1, 1, 2, EXEC, None, None);
        let ((x1, y1), (x2, y2)) = edge_endpoints(&e, &a, &b, &types);
        assert_eq!((x1, y1), (100.0 + CARD_W, 50.0 + FLOW_Y));
        assert_eq!((x2, y2), (400.0, 10.0 + FLOW_Y));
        // An exec wire into a make with no pin falls back to its left middle.
        let m = node(5, Kind::Make, json!({"struct": "Review"}));
        let e = edge(2, 1, 5, EXEC, None, None);
        let (_, (_, ty)) = edge_endpoints(&e, &a, &m, &types);
        let g = card_geometry(&m, &types);
        assert!(ty > 0.0 && ty <= g.h);
    }

    // --- layout.test.ts ---

    const W: f64 = 100.0;
    const H: f64 = 50.0;

    fn fr(id: i64) -> LayoutNode {
        LayoutNode { id, w: W, h: H }
    }

    fn le(from: i64, to: i64) -> LayoutEdge {
        LayoutEdge {
            from,
            to,
            order: None,
            in_order: None,
        }
    }

    fn pos(m: &HashMap<i64, (f64, f64)>, id: i64) -> (f64, f64) {
        m[&id]
    }

    use LayoutDirection::{Horizontal, Vertical};

    #[test]
    fn layout_basics() {
        assert!(layout_nodes(&[], &[], Vertical).is_empty());
        assert_eq!(
            pos(&layout_nodes(&[fr(1)], &[], Vertical), 1),
            (ORIGIN, ORIGIN)
        );
        let p = layout_nodes(&[fr(1), fr(2)], &[], Vertical);
        assert_eq!(pos(&p, 2), (ORIGIN + W + GAP_NODE, ORIGIN));
        let p = layout_nodes(&[fr(1), fr(2)], &[le(1, 2)], Vertical);
        assert_eq!(pos(&p, 2), (ORIGIN, ORIGIN + H + GAP_LAYER));
        let p = layout_nodes(&[fr(1), fr(2)], &[le(1, 2)], Horizontal);
        assert_eq!(pos(&p, 2), (ORIGIN + W + GAP_LAYER, ORIGIN));
    }

    #[test]
    fn layout_offsets_by_the_tallest_frame() {
        let tall = LayoutNode {
            id: 2,
            w: W,
            h: 120.0,
        };
        let p = layout_nodes(
            &[
                LayoutNode {
                    id: 1,
                    w: W,
                    h: 50.0,
                },
                tall,
                fr(3),
            ],
            &[le(1, 3)],
            Vertical,
        );
        assert_eq!(pos(&p, 3).1, ORIGIN + 120.0 + GAP_LAYER);
    }

    #[test]
    fn layout_ranks_by_longest_path_and_survives_cycles() {
        let p = layout_nodes(
            &[fr(1), fr(2), fr(3)],
            &[le(1, 2), le(2, 3), le(1, 3)],
            Vertical,
        );
        assert_eq!(pos(&p, 1).1, ORIGIN);
        assert_eq!(pos(&p, 2).1, ORIGIN + H + GAP_LAYER);
        assert_eq!(pos(&p, 3).1, ORIGIN + 2.0 * (H + GAP_LAYER));
        let p = layout_nodes(
            &[fr(1), fr(2), fr(3)],
            &[le(1, 2), le(2, 3), le(3, 1)],
            Vertical,
        );
        assert_eq!(p.len(), 3);
        assert_eq!(pos(&p, 1).1, ORIGIN);
        assert_eq!(pos(&p, 3).1, ORIGIN + 2.0 * (H + GAP_LAYER));
        // A self-edge and an edge to a frame not laid out are ignored.
        assert_eq!(
            pos(&layout_nodes(&[fr(1)], &[le(1, 1)], Vertical), 1),
            (ORIGIN, ORIGIN)
        );
        let p = layout_nodes(&[fr(1), fr(2)], &[le(1, 99)], Vertical);
        assert_eq!(pos(&p, 2), (ORIGIN + W + GAP_NODE, ORIGIN));
        assert!(!p.contains_key(&99));
    }

    #[test]
    fn layout_centres_a_thin_layer_and_reserves_a_channel() {
        let fork = [le(1, 2), le(1, 3), le(2, 4), le(3, 4)];
        let p = layout_nodes(&[fr(1), fr(2), fr(3), fr(4)], &fork, Vertical);
        let fork_width = 2.0 * W + GAP_NODE;
        let centred = ORIGIN + ((fork_width - W) / 2.0).round();
        assert_eq!(pos(&p, 1).0, centred);
        assert_eq!(pos(&p, 4).0, centred);
        assert_eq!(pos(&p, 2).0, ORIGIN);
        assert_eq!(pos(&p, 3).0, ORIGIN + W + GAP_NODE);
        let p = layout_nodes(&[fr(1), fr(2), fr(3), fr(4)], &fork, Horizontal);
        let fork_h = 2.0 * H + GAP_NODE;
        assert_eq!(pos(&p, 1).1, ORIGIN + ((fork_h - H) / 2.0).round());
        assert_eq!(pos(&p, 1).1, pos(&p, 4).1);
        // 1 -> 2 -> 3 and 1 -> 3: the long edge's dummy opens a channel beside 2.
        let p = layout_nodes(
            &[fr(1), fr(2), fr(3)],
            &[le(1, 2), le(2, 3), le(1, 3)],
            Vertical,
        );
        let mut ids: Vec<_> = p.keys().copied().collect();
        ids.sort();
        assert_eq!(ids, [1, 2, 3]);
        let centred = ORIGIN + (GAP_NODE / 2.0).round();
        assert_eq!(pos(&p, 2).0, ORIGIN);
        assert_eq!(pos(&p, 1).0, centred);
        assert_eq!(pos(&p, 3).0, centred);
        // A plain chain has no channel.
        let p = layout_nodes(&[fr(1), fr(2), fr(3)], &[le(1, 2), le(2, 3)], Vertical);
        assert_eq!(pos(&p, 3), (ORIGIN, ORIGIN + 2.0 * (H + GAP_LAYER)));
        // The barycenter uncrosses 2 -> 3 and 1 -> 4.
        let p = layout_nodes(
            &[fr(1), fr(2), fr(3), fr(4)],
            &[le(2, 3), le(1, 4)],
            Vertical,
        );
        assert_eq!(pos(&p, 4).0, ORIGIN);
        assert_eq!(pos(&p, 3).0, ORIGIN + W + GAP_NODE);
    }

    #[test]
    fn layout_keeps_a_parallel_fan_out_in_output_order() {
        let frames: Vec<_> = [1, 8, 6, 7, 4, 5, 2, 3].into_iter().map(fr).collect();
        let ord = |from, to, order| LayoutEdge {
            from,
            to,
            order: Some(order),
            in_order: None,
        };
        let edges = [
            ord(1, 2, 0),
            ord(1, 4, 1),
            ord(1, 6, 2),
            le(2, 3),
            le(4, 5),
            le(6, 7),
            le(3, 8),
            le(5, 8),
            le(7, 8),
        ];
        let p = layout_nodes(&frames, &edges, Horizontal);
        for (a, b) in [(2, 4), (4, 6), (3, 5), (5, 7)] {
            assert!(pos(&p, b).1 >= pos(&p, a).1 + H);
        }
        for (a, b) in [(2, 3), (4, 5), (6, 7)] {
            assert_eq!(pos(&p, b).1, pos(&p, a).1);
        }
        for id in [2, 3, 4, 5, 6, 7] {
            assert!(pos(&p, 8).0 > pos(&p, id).0);
        }
        assert!(pos(&p, 3).0 > pos(&p, 2).0);
        let plain = layout_nodes(&[fr(1), fr(2), fr(3)], &[le(1, 2), le(1, 3)], Horizontal);
        let x1 = ORIGIN + W + GAP_LAYER;
        assert_eq!(pos(&plain, 1), (ORIGIN, ORIGIN + (H + GAP_NODE) / 2.0));
        assert_eq!(pos(&plain, 2), (x1, ORIGIN));
        assert_eq!(pos(&plain, 3), (x1, ORIGIN + H + GAP_NODE));
    }

    #[test]
    fn layout_lines_branches_up_with_join_inputs() {
        let frames: Vec<_> = (1..=4).map(fr).collect();
        let inn = |from, to, i| LayoutEdge {
            from,
            to,
            order: None,
            in_order: Some(i),
        };
        let flipped = layout_nodes(
            &frames,
            &[le(1, 2), le(1, 3), inn(2, 4, 1), inn(3, 4, 0)],
            Horizontal,
        );
        assert!(pos(&flipped, 3).1 < pos(&flipped, 2).1);
        let straight = layout_nodes(
            &frames,
            &[le(1, 2), le(1, 3), inn(2, 4, 0), inn(3, 4, 1)],
            Horizontal,
        );
        assert!(pos(&straight, 2).1 < pos(&straight, 3).1);
        // A parallel's output order wins over the join's input order.
        let ord = |from, to, order| LayoutEdge {
            from,
            to,
            order: Some(order),
            in_order: None,
        };
        let p = layout_nodes(
            &frames,
            &[ord(1, 2, 0), ord(1, 3, 1), inn(2, 4, 1), inn(3, 4, 0)],
            Horizontal,
        );
        assert!(pos(&p, 2).1 < pos(&p, 3).1);
        // With no join order the graph lays out as ever.
        let base = layout_nodes(
            &frames,
            &[le(1, 2), le(1, 3), le(2, 4), le(3, 4)],
            Horizontal,
        );
        let x1 = ORIGIN + W + GAP_LAYER;
        assert_eq!(pos(&base, 2), (x1, ORIGIN));
        assert_eq!(pos(&base, 3), (x1, ORIGIN + H + GAP_NODE));
    }

    #[test]
    fn auto_layout_orders_a_graph_left_to_right() {
        let a = node(1, Kind::Trigger, json!({"mode": "manual"}));
        let b = node(2, Kind::Cli, json!({"command": "x"}));
        let c = node(3, Kind::Cli, json!({"command": "y"}));
        let edges = [
            edge(1, 1, 2, EXEC, None, None),
            edge(2, 2, 3, EXEC, None, None),
        ];
        let p = auto_layout(&[a, b, c], &edges, &[]);
        assert!(p[&1].0 < p[&2].0 && p[&2].0 < p[&3].0);
        assert_eq!(p[&1].0, p[&1].0.round());
    }

    // --- workflowLayout.test.ts ---

    const VP: (f64, f64) = (1200.0, 800.0);
    const PANEL: (f64, f64) = (PANEL_W, PANEL_H);

    #[test]
    fn panel_placement() {
        let node = Rect {
            left: 100.0,
            top: 300.0,
            width: 210.0,
            height: 80.0,
        };
        let p = place_panel(node, VP, PANEL);
        assert!(p.right_side);
        assert_eq!(p.left, 100.0 + 210.0 + PANEL_GAP);
        assert_eq!(p.to, (310.0, 340.0));
        assert_eq!(p.from.0, p.left);
        let p = place_panel(
            Rect {
                left: 950.0,
                ..node
            },
            VP,
            PANEL,
        );
        assert!(!p.right_side);
        assert_eq!(p.left, 950.0 - PANEL_GAP - PANEL_W);
        let p = place_panel(
            Rect {
                left: 5.0,
                top: 790.0,
                ..node
            },
            VP,
            PANEL,
        );
        assert!(p.left >= 0.0);
        assert!(p.top + PANEL_H <= VP.1);
        assert!(p.left + PANEL_W <= VP.0);
    }

    // --- the typed inspector ---

    fn built(kind: Kind, cfg: Value) -> Result<Value, String> {
        let texts = initial_texts(kind, &cfg);
        build_config(kind, &cfg, &texts, &[])
    }

    fn typed(kind: Kind, cfg: Value, id: &str, text: &str) -> Result<Value, String> {
        let mut texts = initial_texts(kind, &cfg);
        texts.insert(id.to_string(), text.to_string());
        build_config(kind, &cfg, &texts, &[])
    }

    #[test]
    fn every_kind_has_a_spec_table_unless_its_rows_are_the_labels() {
        for info in NODE_KINDS {
            let specs = inspector_fields(info.kind);
            match info.kind {
                Kind::Parallel | Kind::Join => assert!(specs.is_empty()),
                k => assert!(!specs.is_empty(), "{k:?}"),
            }
            // A field edits one key; ids of fields that can show together differ.
            for (i, a) in specs.iter().enumerate() {
                for b in &specs[i + 1..] {
                    if a.id == b.id {
                        // Same id = the same control with a different hint.
                        assert_eq!(a.control, b.control, "{:?} {}", info.kind, a.id);
                        assert_eq!(a.key, b.key);
                    }
                }
            }
            // The default config of every kind builds as it is.
            let cfg = default_config(info.kind, Some("s"), Some("a"), Some("w"));
            let out = built(info.kind, cfg.clone());
            assert!(out.is_ok(), "{:?}: {out:?}", info.kind);
        }
    }

    #[test]
    fn a_spec_key_that_is_a_choice_matches_the_choices_table() {
        for info in NODE_KINDS {
            for s in inspector_fields(info.kind) {
                if let (Control::Choice(list), Some(old)) = (s.control, choices(info.kind, s.key)) {
                    // The generic table and the spec agree (a spec may add a "none").
                    assert!(
                        old.iter().all(|o| list.contains(o)),
                        "{:?} {}",
                        info.kind,
                        s.id
                    );
                }
            }
        }
    }

    #[test]
    fn a_trigger_shows_every_minutes_only_for_mode_time() {
        let ids = |cfg: &Value| -> Vec<&'static str> {
            visible_fields(Kind::Trigger, cfg)
                .iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(ids(&json!({"mode": "manual"})), ["mode", "phrase"]);
        assert_eq!(
            ids(&json!({"mode": "time"})),
            ["mode", "every_minutes", "phrase"]
        );
        assert_eq!(
            ids(&json!({"mode": "ambient"})),
            ["mode", "events", "phrase"]
        );
        assert_eq!(ids(&json!({"mode": "hook"})), ["mode", "hook", "phrase"]);
        // Saving manual drops a stale number; time writes it as a number.
        let out = built(Kind::Trigger, json!({"mode": "manual", "every_minutes": 5})).unwrap();
        assert_eq!(out, json!({"mode": "manual"}));
        let out = typed(
            Kind::Trigger,
            json!({"mode": "time"}),
            "every_minutes",
            " 15 ",
        )
        .unwrap();
        assert_eq!(out, json!({"mode": "time", "every_minutes": 15}));
        assert_eq!(
            typed(Kind::Trigger, json!({"mode": "time"}), "every_minutes", "0").unwrap_err(),
            "every minutes must be a whole number from 1 to 10080"
        );
        assert_eq!(
            typed(Kind::Trigger, json!({"mode": "time"}), "every_minutes", "").unwrap_err(),
            "every minutes must be a whole number from 1 to 10080"
        );
    }

    #[test]
    fn ambient_events_are_kept_in_vocabulary_order_and_one_is_needed() {
        let cfg = toggle_check(&json!({"mode": "ambient"}), "events", "wake");
        let cfg = toggle_check(&cfg, "events", "idea");
        assert_eq!(
            built(Kind::Trigger, cfg.clone()).unwrap()["events"],
            json!(["idea", "wake"])
        );
        let none = toggle_check(&cfg, "events", "wake");
        let none = toggle_check(&none, "events", "idea");
        assert_eq!(
            built(Kind::Trigger, none).unwrap_err(),
            "an ambient trigger needs at least one event"
        );
    }

    #[test]
    fn a_blank_optional_number_removes_its_key() {
        let cfg = json!({"command": "ls", "timeout_secs": 30});
        assert_eq!(
            typed(Kind::Cli, cfg.clone(), "timeout_secs", "").unwrap(),
            json!({"command": "ls"})
        );
        assert_eq!(
            typed(Kind::Cli, cfg.clone(), "timeout_secs", "90").unwrap()["timeout_secs"],
            90
        );
        assert_eq!(
            typed(Kind::Cli, cfg.clone(), "timeout_secs", "100000").unwrap_err(),
            "timeout must be a whole number of seconds from 1 to 86400"
        );
        assert_eq!(
            typed(Kind::Cli, cfg.clone(), "timeout_secs", "1.5").unwrap_err(),
            "timeout must be a whole number of seconds from 1 to 86400"
        );
        assert_eq!(
            typed(Kind::Cli, cfg, "command", "  ").unwrap_err(),
            "the command cannot be empty"
        );
    }

    #[test]
    fn decide_options_are_lines_and_round_trip() {
        let cfg = json!({"question": "q?", "options": ["yes", "no"], "threshold": 0.5});
        let f = &inspector_fields(Kind::Decide)[1];
        assert_eq!(spec_text(f, &cfg), "yes\nno");
        let out = typed(Kind::Decide, cfg.clone(), "options", " a \n\nb\nc ").unwrap();
        assert_eq!(out["options"], json!(["a", "b", "c"]));
        assert_eq!(
            typed(Kind::Decide, cfg.clone(), "options", "only").unwrap_err(),
            "a decide node needs at least two options"
        );
        assert_eq!(
            typed(Kind::Decide, cfg.clone(), "options", "a\na").unwrap_err(),
            "options must be distinct"
        );
        assert!(typed(Kind::Decide, cfg.clone(), "options", "a\nfallback").is_err());
        assert_eq!(
            typed(Kind::Decide, cfg.clone(), "threshold", "2").unwrap_err(),
            "threshold must be a number from 0 to 1"
        );
        // A blank threshold takes the default.
        assert_eq!(
            typed(Kind::Decide, cfg, "threshold", "").unwrap()["threshold"],
            0.5
        );
    }

    #[test]
    fn cron_and_git_errors_are_the_webs() {
        assert_eq!(cron_error("* * * * *"), None);
        assert_eq!(cron_error("*/5 0-12 1,15 * 1-5"), None);
        assert_eq!(
            cron_error("* * *").unwrap(),
            "cron needs 5 fields (minute hour day-of-month month day-of-week), got 3"
        );
        assert_eq!(
            cron_error("").unwrap(),
            "cron needs 5 fields (minute hour day-of-month month day-of-week), got 0"
        );
        assert_eq!(
            cron_error("61 * * * *").unwrap(),
            "cron minute field \"61\" is out of range 0 to 59"
        );
        assert_eq!(
            cron_error("*/0 * * * *").unwrap(),
            "cron minute field \"*/0\" has a bad step"
        );
        assert_eq!(
            cron_error("5-1 * * * *").unwrap(),
            "cron minute field \"5-1\" runs backwards"
        );
        assert_eq!(
            cron_error("a * * * *").unwrap(),
            "cron minute field \"a\" is not a number or range"
        );
        assert_eq!(
            git_ref_error("name", " "),
            Some("name cannot be empty".into())
        );
        assert_eq!(
            git_ref_error("base", "-x"),
            Some("base cannot start with -".into())
        );
        assert_eq!(
            git_ref_error("name", "a b"),
            Some("name cannot contain whitespace".into())
        );
        assert_eq!(git_ref_error("name", "feature/x"), None);
        // Through the schedule's and the git node's own fields.
        let sched = json!({"cron": "* * * * *"});
        assert_eq!(
            typed(Kind::Schedule, sched.clone(), "cron", "* * *").unwrap_err(),
            "cron needs 5 fields (minute hour day-of-month month day-of-week), got 3"
        );
        assert_eq!(
            typed(Kind::Schedule, sched, "cron", " 0   9 * * 1 ").unwrap(),
            json!({"cron": "0 9 * * 1"})
        );
        let git = json!({"op": "branch", "name": "main"});
        assert_eq!(
            typed(Kind::Git, git.clone(), "name", "a b").unwrap_err(),
            "name cannot contain whitespace"
        );
        assert_eq!(
            typed(Kind::Git, git, "name", "{input}").unwrap()["name"],
            "{input}"
        );
    }

    #[test]
    fn a_schedule_switches_between_interval_and_cron() {
        let every = json!({"every_minutes": 30});
        assert_eq!(derived_read(Derived::Repeat, &every), "interval");
        let cron = derived_write(Derived::Repeat, &every, "cron");
        assert_eq!(cron, json!({"cron": "* * * * *"}));
        assert_eq!(derived_read(Derived::Repeat, &cron), "cron");
        assert_eq!(
            derived_write(Derived::Repeat, &cron, "interval"),
            json!({"every_minutes": 60})
        );
        let ids: Vec<_> = visible_fields(Kind::Schedule, &cron)
            .iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["repeat", "cron"]);
    }

    #[test]
    fn a_delay_switches_between_duration_and_until() {
        let d = json!({"seconds": 9});
        assert_eq!(derived_read(Derived::Wait, &d), "duration");
        let u = derived_write(Derived::Wait, &d, "until");
        assert_eq!(derived_read(Derived::Wait, &u), "until");
        assert_eq!(built(Kind::Delay, u).unwrap(), json!({"until": "12:00"}));
        assert_eq!(
            typed(Kind::Delay, json!({"until": "12:00"}), "until", "25:00").unwrap_err(),
            "until must be HH:MM or 2026-10-17T14:30:00Z (UTC)"
        );
        assert!(
            typed(
                Kind::Delay,
                json!({"until": "12:00"}),
                "until",
                "2026-10-17T14:30:00Z"
            )
            .is_ok()
        );
        assert_eq!(
            typed(Kind::Delay, d, "seconds", "abc").unwrap_err(),
            "seconds must be a whole number from 0 to 3600"
        );
    }

    #[test]
    fn a_prompt_model_may_be_local() {
        let cfg = json!({"model": "haiku", "thinking": false, "prompt": "hi"});
        assert_eq!(derived_read(Derived::Model, &cfg), "haiku");
        let ids: Vec<_> = visible_fields(Kind::Prompt, &cfg)
            .iter()
            .map(|s| s.id)
            .collect();
        assert!(!ids.contains(&"model-name"));
        let local = derived_write(Derived::Model, &cfg, "local");
        assert_eq!(derived_read(Derived::Model, &local), "local");
        assert!(
            visible_fields(Kind::Prompt, &local)
                .iter()
                .any(|s| s.id == "model-name")
        );
        assert_eq!(
            built(Kind::Prompt, local.clone()).unwrap_err(),
            "model must be haiku, sonnet, opus or local:<name>"
        );
        let out = typed(Kind::Prompt, local, "model-name", "llama3.2").unwrap();
        assert_eq!(out["model"], "local:llama3.2");
        // Back to a named model.
        assert_eq!(derived_write(Derived::Model, &out, "opus")["model"], "opus");
        // Thinking is always written.
        assert_eq!(
            built(Kind::Prompt, json!({"model": "opus", "prompt": "x"})).unwrap()["thinking"],
            false
        );
    }

    #[test]
    fn pickers_offer_live_data_and_the_workflows_types() {
        let refs = Refs {
            scripts: vec![RefScript {
                name: "deploy".into(),
                args: vec!["env".into()],
            }],
            agents: vec!["reviewer".into()],
            workflows: vec!["child".into()],
        };
        let types = vec![WorkflowType {
            name: "Pt".into(),
            fields: vec![],
        }];
        assert_eq!(picker_options(Source::Script, &refs, &types), ["deploy"]);
        assert_eq!(picker_options(Source::Agent, &refs, &types), ["reviewer"]);
        assert_eq!(picker_options(Source::Workflow, &refs, &types), ["child"]);
        assert_eq!(
            picker_options(Source::ResultType, &refs, &types),
            ["text", "Pt"]
        );
        let body = picker_options(Source::BodyType, &refs, &types);
        assert_eq!(&body[body.len() - 2..], ["Pt", "list<Pt>"]);
        // A blank pick is refused; a type equal to its default is omitted.
        assert_eq!(
            built(Kind::Script, json!({"script": ""})).unwrap_err(),
            "pick a script"
        );
        assert_eq!(
            built(Kind::ParseJson, json!({"type": "any"})).unwrap(),
            json!({})
        );
        assert_eq!(
            built(Kind::ParseJson, json!({"type": "Pt"})).unwrap(),
            json!({"type": "Pt"})
        );
    }

    #[test]
    fn script_values_and_http_headers_are_lines() {
        let cfg = json!({"script": "s", "values": {"a": "1", "b": "x y"}});
        let spec = &inspector_fields(Kind::Script)[1];
        assert_eq!(spec_text(spec, &cfg), "a=1\nb=x y");
        let out = typed(Kind::Script, cfg, "values", "a=2\nc=\n=skipped").unwrap();
        assert_eq!(out["values"], json!({"a": "2", "c": ""}));
        let http = json!({"method": "POST", "url": "http://x/", "headers": {"A": "b"}});
        let out = typed(Kind::Http, http.clone(), "headers", "A: b\nC:d").unwrap();
        assert_eq!(out["headers"], json!({"A": "b", "C": "d"}));
        assert_eq!(
            typed(Kind::Http, http.clone(), "headers", "nocolon").unwrap_err(),
            "header \"nocolon\" needs a \"Name: value\" form"
        );
        assert_eq!(
            typed(Kind::Http, http, "url", "https://x").unwrap_err(),
            "https is not supported in this build; use an http:// URL"
        );
    }

    #[test]
    fn a_task_node_shows_the_fields_of_its_action() {
        let ids = |a: &str| -> Vec<&'static str> {
            visible_fields(Kind::Task, &json!({"action": a}))
                .iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(
            ids("create"),
            ["action", "project", "description", "status", "priority"]
        );
        assert_eq!(
            ids("update"),
            [
                "action",
                "task",
                "description",
                "status",
                "priority",
                "result"
            ]
        );
        assert_eq!(ids("read"), ["action", "task"]);
        assert_eq!(
            built(Kind::Task, json!({"action": "update", "task": "7"})).unwrap_err(),
            "an update needs at least one of description, status, priority, result"
        );
        assert_eq!(
            built(Kind::Task, json!({"action": "read", "task": "x"})).unwrap_err(),
            "task must be a whole number id"
        );
        // The fields of another action are dropped.
        let out = built(
            Kind::Task,
            json!({"action": "read", "task": "7", "project": "p", "description": "d"}),
        )
        .unwrap();
        assert_eq!(out, json!({"action": "read", "task": "7"}));
    }

    #[test]
    fn a_branch_score_value_is_a_number() {
        let out = built(Kind::Branch, json!({"op": "score_above", "value": "0.7"})).unwrap();
        assert_eq!(out["value"], 0.7);
        assert_eq!(
            built(Kind::Branch, json!({"op": "score_above", "value": "high"})).unwrap_err(),
            "score_above needs a numeric value"
        );
        let hints: Vec<_> = ["contains", "regex", "score_below"]
            .iter()
            .map(|op| visible_fields(Kind::Branch, &json!({"op": op}))[1].hint)
            .collect();
        assert_eq!(hints[0], "");
        assert_eq!(hints[1], "POSIX extended regex (grep -E)");
        assert!(hints[2].starts_with("a number"));
    }

    #[test]
    fn wrap_fields_edit_the_nested_config() {
        let cfg = json!({"wrap": {"kind": "cli", "config": {"command": "cat"}}, "attempts": 3});
        let ids: Vec<_> = inspector_fields(Kind::Retry)
            .iter()
            .map(|s| s.key)
            .collect();
        assert_eq!(&ids[..2], ["wrap.kind", "wrap.config"]);
        let spec = &inspector_fields(Kind::Retry)[1];
        assert!(spec_text(spec, &cfg).contains("\"command\": \"cat\""));
        let out = typed(
            Kind::Retry,
            cfg.clone(),
            "wrap-config",
            "{\"command\": \"ls\"}",
        )
        .unwrap();
        assert_eq!(
            out["wrap"],
            json!({"kind": "cli", "config": {"command": "ls"}})
        );
        assert_eq!(
            typed(Kind::Retry, cfg.clone(), "wrap-config", "[1]").unwrap_err(),
            "wrapped config must be a JSON object"
        );
        assert_eq!(
            typed(Kind::Retry, cfg.clone(), "wrap-config", "{").unwrap_err(),
            "wrapped config is not valid JSON"
        );
        let picked = apply_choice(&cfg, "wrap.kind", "script");
        assert_eq!(
            built(Kind::Retry, picked).unwrap()["wrap"]["kind"],
            "script"
        );
        assert_eq!(
            typed(Kind::Retry, cfg, "attempts", "11").unwrap_err(),
            "attempts must be a whole number from 1 to 10"
        );
    }

    #[test]
    fn a_key_no_spec_names_keeps_its_generic_row_and_survives() {
        let cfg = json!({"command": "ls", "extra": "kept", "pins": {"outputs": []}});
        let rows: Vec<_> = generic_fields(Kind::Cli, &cfg)
            .into_iter()
            .map(|f| f.key)
            .collect();
        assert_eq!(rows, ["extra", "pins"]);
        // A parallel's outputs have their own rows, so no generic one.
        assert!(generic_fields(Kind::Parallel, &json!({"outputs": ["1"]})).is_empty());
        // A break's struct is a note, not an input.
        assert!(generic_fields(Kind::Break, &json!({"struct": "Pt"})).is_empty());
        let out = built(Kind::Cli, cfg.clone()).unwrap();
        assert_eq!(out, cfg);
        let texts = initial_texts(Kind::Cli, &cfg);
        let generic = vec![("extra".to_string(), FieldKind::Text, "changed".to_string())];
        assert_eq!(
            build_config(Kind::Cli, &cfg, &texts, &generic).unwrap()["extra"],
            "changed"
        );
    }

    #[test]
    fn output_fields_follow_the_target() {
        let ids = |t: &str| -> Vec<&'static str> {
            visible_fields(Kind::Output, &json!({"target": t}))
                .iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(ids("log"), ["target", "log"]);
        assert_eq!(ids("task"), ["target", "project"]);
        assert_eq!(ids("inbox"), ["target", "task_id", "kind"]);
        assert_eq!(ids("reply"), ["target", "decision", "message"]);
        assert_eq!(ids("board"), ["target", "title"]);
        assert_eq!(
            built(Kind::Output, json!({"target": "log"})).unwrap(),
            json!({"target": "log", "log": "default"})
        );
        assert_eq!(
            built(Kind::Output, json!({"target": "task"})).unwrap_err(),
            "a task target needs a project (id or name)"
        );
        assert_eq!(
            built(Kind::Output, json!({"target": "inbox", "task_id": 4})).unwrap(),
            json!({"target": "inbox", "task_id": 4, "kind": "task-summary"})
        );
    }

    #[test]
    fn a_value_a_line_cannot_hold_is_edited_as_json() {
        let cfg = json!({"script": "s", "values": {"a": "x\ny", "b": "1"}});
        let spec = &inspector_fields(Kind::Script)[1];
        let text = spec_text(spec, &cfg);
        assert!(text.trim_start().starts_with('{'));
        // The text reads back as it was.
        assert_eq!(
            typed(Kind::Script, cfg.clone(), "values", &text).unwrap(),
            cfg
        );
        assert!(typed(Kind::Script, cfg.clone(), "values", "{\"a\": 1}").is_err());
        let http = json!({"method": "GET", "url": "http://x/", "headers": {"A": "b\nc"}});
        let text = spec_text(&inspector_fields(Kind::Http)[2], &http);
        assert_eq!(
            typed(Kind::Http, http.clone(), "headers", &text).unwrap(),
            http
        );
    }

    #[test]
    fn blank_is_judged_per_field_as_the_web_does() {
        // `=== ''` drops: whitespace is kept.
        let file = json!({"op": "write", "path": "p", "content": "x"});
        assert_eq!(
            typed(Kind::File, file.clone(), "content", "  ").unwrap()["content"],
            "  "
        );
        assert!(
            typed(Kind::File, file, "content", "")
                .unwrap()
                .get("content")
                .is_none()
        );
        let http = json!({"method": "POST", "url": "http://x/", "body": "x"});
        assert_eq!(typed(Kind::Http, http, "body", " ").unwrap()["body"], " ");
        let cm = json!({"text": "x", "color": "accent"});
        assert_eq!(typed(Kind::Comment, cm, "text", " ").unwrap()["text"], " ");
        // `trim() === ''` drops.
        let mem = json!({"op": "search", "query": "q"});
        assert!(
            typed(Kind::Memory, mem, "query", "  ")
                .unwrap()
                .get("query")
                .is_none()
        );
        let rep = json!({"target": "reply", "decision": "block", "message": "m"});
        assert!(
            typed(Kind::Output, rep, "message", " ")
                .unwrap()
                .get("message")
                .is_none()
        );
    }

    #[test]
    fn a_blank_score_value_asks_for_a_number() {
        assert_eq!(
            typed(
                Kind::Branch,
                json!({"op": "score_below", "value": 3}),
                "value",
                ""
            )
            .unwrap_err(),
            "score_below needs a numeric value"
        );
        assert_eq!(
            typed(
                Kind::Branch,
                json!({"op": "contains", "value": "x"}),
                "value",
                ""
            )
            .unwrap_err(),
            "the value cannot be empty"
        );
    }

    // --- row editors and the output panel ---

    #[test]
    fn rows_read_from_and_write_back_to_the_config_shape() {
        let cfg = json!({"values": {"a": "1", "b": "x y"}});
        let rows = initial_rows(RowKind::Values, "values", &cfg);
        assert_eq!(rows, vec![vec!["a", "1"], vec!["b", "x y"]]);
        let back: Value = serde_json::from_str(&rows_text(RowKind::Values, &rows)).unwrap();
        assert_eq!(back, cfg["values"]);
        // A blank name is dropped, a value keeps its spaces.
        let rows = vec![
            vec!["".into(), "v".into()],
            vec![" k ".into(), " v ".into()],
        ];
        let back: Value = serde_json::from_str(&rows_text(RowKind::Values, &rows)).unwrap();
        assert_eq!(back, json!({"k": " v "}));

        let cfg = json!({"options": ["yes", "no"]});
        let rows = initial_rows(RowKind::Options, "options", &cfg);
        assert_eq!(rows, vec![vec!["yes"], vec!["no"]]);
        assert_eq!(rows_text(RowKind::Options, &rows), "yes\nno");

        let cfg = json!({"cases": [{"match": "a", "label": "A"}, {"match": "b", "label": "b"}]});
        let rows = initial_rows(RowKind::Cases, "cases", &cfg);
        assert_eq!(rows, vec![vec!["a", "A"], vec!["b", "b"]]);
        let back: Value = serde_json::from_str(&rows_text(RowKind::Cases, &rows)).unwrap();
        assert_eq!(back, cfg["cases"]);
        assert_eq!(initial_rows(RowKind::Cases, "cases", &json!({})).len(), 0);
    }

    #[test]
    fn the_row_controls_are_the_three_the_web_edits_as_rows() {
        assert_eq!(row_kind(Control::Values), Some(RowKind::Values));
        assert_eq!(row_kind(Control::Lines), Some(RowKind::Options));
        assert_eq!(row_kind(Control::Json), Some(RowKind::Cases));
        assert_eq!(row_kind(Control::Headers), None);
        assert_eq!(blank_row(RowKind::Cases), vec!["", ""]);
        assert_eq!(blank_row(RowKind::Options), vec![""]);
    }

    #[test]
    fn picking_a_script_adds_only_the_arguments_no_row_names() {
        let rows = vec![vec!["env".to_string(), "x".to_string()]];
        let args = vec!["env".to_string(), "tag".to_string()];
        assert_eq!(missing_value_names(&args, &rows), vec!["tag"]);
        assert_eq!(missing_value_names(&args, &[]).len(), 2);
    }

    fn step(
        log: Option<&str>,
        out: &str,
        err: Option<&str>,
        status: WorkflowStepStatus,
    ) -> WorkflowRun {
        let st = naru::core::WorkflowStep {
            node_id: 7,
            title: "t".into(),
            kind: Kind::Cli,
            status,
            output: out.into(),
            error: err.map(String::from),
            duration_ms: 0,
            started_at: None,
            log: log.map(String::from),
        };
        WorkflowRun {
            id: 1,
            workflow_id: 1,
            trigger: naru::core::WorkflowTrigger::Manual,
            input: String::new(),
            status: naru::core::WorkflowRunStatus::Running,
            steps: vec![st],
            error: None,
            started_at: String::new(),
            finished_at: None,
        }
    }

    #[test]
    fn a_steps_output_is_its_log_else_its_output_and_error() {
        let ok = WorkflowStepStatus::Ok;
        let run = step(Some("a\nb"), "x", None, ok);
        assert_eq!(step_output(Some(&run), 7).unwrap().text, "a\nb");
        let run = step(None, "out", Some("err"), ok);
        assert_eq!(step_output(Some(&run), 7).unwrap().text, "out\nerr");
        let run = step(None, "out", None, ok);
        assert_eq!(step_output(Some(&run), 7).unwrap().text, "out");
        assert_eq!(step_output(Some(&run), 8), None);
        assert_eq!(step_output(None, 7), None);
    }

    #[test]
    fn the_output_panel_is_for_cli_and_script_and_says_why_it_is_empty() {
        assert!(has_output_panel(Kind::Cli) && has_output_panel(Kind::Script));
        assert!(!has_output_panel(Kind::Prompt) && !has_output_panel(Kind::Branch));
        let running = step_output(Some(&step(None, "", None, WorkflowStepStatus::Running)), 7);
        assert_eq!(
            output_empty_text(running.as_ref()),
            "waiting for output\u{2026}"
        );
        let done = step_output(Some(&step(None, "", None, WorkflowStepStatus::Ok)), 7);
        assert_eq!(output_empty_text(done.as_ref()), "no output");
        assert_eq!(output_empty_text(None), "no output");
    }

    #[test]
    fn a_log_follows_its_tail_within_24px() {
        assert!(follows_tail(500., 180., 300.));
        assert!(follows_tail(500., 200., 300.));
        assert!(!follows_tail(500., 100., 300.));
    }

    #[test]
    fn the_expanded_editor_makes_one_long_field_big() {
        assert_eq!(big_field(Kind::Cli), Some(("command", "command")));
        assert_eq!(big_field(Kind::Agent), Some(("prompt", "prompt")));
        assert_eq!(big_field(Kind::Decide), Some(("question", "question")));
        assert_eq!(big_field(Kind::Switch), None);
    }
}
