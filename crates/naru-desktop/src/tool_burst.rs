//! The Agent watcher's tool-call bursts (naru tasks 2568, 2974): a port of
//! `frontend/src/toolBurst.ts` plus the hover helpers of
//! `frontend/src/agentOrbit.ts` (`HOVER_TURNS`, `squash`, `subagentRef`,
//! `placeHover`). Each feed carries every node's recent tool calls; this picks
//! the ones not seen before, sorts each into a kind (icon and colour), coalesces
//! a burst into at most [`BURST_MAX`] chips per node and says which way and how
//! far the chips fly. Pure: `watcher.rs` only draws and times them.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use crate::orbit_layout::{Pt, Tool, clip};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Shell,
    Read,
    Write,
    Search,
    Web,
    Naru,
    Agent,
    Other,
}

pub fn kind_icon(k: ToolKind) -> &'static str {
    match k {
        ToolKind::Shell => "$",
        ToolKind::Read => "▤",
        ToolKind::Write => "✎",
        ToolKind::Search => "⌕",
        ToolKind::Web => "◎",
        ToolKind::Naru => "◆",
        ToolKind::Agent => "✦",
        ToolKind::Other => "•",
    }
}

const KINDS: &[(ToolKind, &[&str])] = &[
    (
        ToolKind::Shell,
        &["Bash", "BashOutput", "KillShell", "KillBash", "Monitor"],
    ),
    (ToolKind::Read, &["Read", "NotebookRead", "LS"]),
    (
        ToolKind::Write,
        &["Write", "Edit", "MultiEdit", "NotebookEdit"],
    ),
    (ToolKind::Search, &["Grep", "Glob", "ToolSearch"]),
    (ToolKind::Web, &["WebFetch", "WebSearch"]),
    (
        ToolKind::Agent,
        &["Agent", "Task", "SendMessage", "TaskStop"],
    ),
];

/// A naru (or mesa) command line, possibly behind env assignments or a `cd … &&`.
fn naru_cmd() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|&&\s*|;\s*|\s)(?:naru|mesa)\s+(\S+)").expect("NARU_CMD is valid")
    })
}

/// The kind of a call: by tool name, and a shell call running `naru …` is `Naru`.
pub fn tool_kind(name: &str, summary: &str) -> ToolKind {
    if (name == "Bash" || name == "Monitor") && naru_cmd().is_match(summary) {
        return ToolKind::Naru;
    }
    for (kind, names) in KINDS {
        if names.contains(&name) {
            return *kind;
        }
    }
    if name.starts_with("mcp__") {
        return ToolKind::Web;
    }
    ToolKind::Other
}

/// A tool name as a chip says it: an MCP tool by its last segment.
pub fn tool_label(name: &str) -> String {
    if name.starts_with("mcp__") {
        name.rsplit("__").next().unwrap_or(name).to_string()
    } else {
        name.to_string()
    }
}

const DETAIL_MAX: usize = 14;

/// JS `/^\w+=/`: an `ASCII-word=` env assignment.
fn is_assignment(w: &str) -> bool {
    match w.find('=') {
        Some(i) if i > 0 => w[..i]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        _ => false,
    }
}

/// One word of detail: a file's base name, a command's name (a naru subcommand), else the first word.
pub fn tool_detail(name: &str, summary: &str) -> String {
    let s = summary.trim();
    if s.is_empty() {
        return String::new();
    }
    let naru = if tool_kind(name, s) == ToolKind::Naru {
        naru_cmd().captures(s)
    } else {
        None
    };
    let word: String = if let Some(c) = naru {
        format!("naru {}", &c[1])
    } else if name == "Bash" || name == "Monitor" {
        s.split_whitespace()
            .find(|w| !is_assignment(w))
            .unwrap_or(s)
            .to_string()
    } else if s.starts_with('/') || s.starts_with('~') || s.starts_with("./") {
        s.split('/')
            .rfind(|p| !p.is_empty())
            .unwrap_or(s)
            .to_string()
    } else if s.starts_with("http://") || s.starts_with("https://") {
        let rest = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"));
        rest.unwrap_or(s)
            .split('/')
            .next()
            .unwrap_or("")
            .to_string()
    } else {
        s.split_whitespace().next().unwrap_or("").to_string()
    };
    if word.chars().count() <= DETAIL_MAX {
        word
    } else {
        let cut: String = word.chars().take(DETAIL_MAX - 1).collect();
        format!("{cut}…")
    }
}

/// A stable id per call: node, start, name and input, plus the occurrence
/// count, so two identical calls in the same second stay two.
pub fn call_ids(node: &str, tools: &[Tool]) -> Vec<String> {
    let mut n: HashMap<String, usize> = HashMap::new();
    tools
        .iter()
        .map(|t| {
            let base = format!("{node}|{}|{}|{}", t.at, t.name, t.summary);
            let k = n.entry(base.clone()).or_insert(0);
            *k += 1;
            format!("{base}|{k}")
        })
        .collect()
}

/// At most this many chips leave one node per poll; more coalesce into `+n`.
pub const BURST_MAX: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub kind: ToolKind,
    pub label: String,
    pub count: usize,
    /// One word, shown only for a single call.
    pub detail: String,
    pub error: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub name: String,
    pub summary: String,
    pub error: bool,
}

/// Coalesce one node's new calls (oldest first) into chips: one per tool
/// name, `Read ×5`, in order of first use. Past [`BURST_MAX`], the newest
/// `BURST_MAX - 1` groups stay and the rest fold into one `+n` chip (n = calls)
/// up front; an error anywhere in a chip tints it.
pub fn coalesce(calls: &[Call]) -> Vec<Chip> {
    let mut groups: Vec<Chip> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    for c in calls {
        if let Some(&i) = at.get(c.name.as_str()) {
            let g = &mut groups[i];
            g.count += 1;
            g.detail.clear();
            g.error |= c.error;
            continue;
        }
        at.insert(c.name.as_str(), groups.len());
        groups.push(Chip {
            kind: tool_kind(&c.name, &c.summary),
            label: tool_label(&c.name),
            count: 1,
            detail: tool_detail(&c.name, &c.summary),
            error: c.error,
        });
    }
    if groups.len() <= BURST_MAX {
        return groups;
    }
    let rest_len = groups.len() - (BURST_MAX - 1);
    let keep = groups.split_off(rest_len);
    let more = Chip {
        kind: ToolKind::Other,
        label: format!("+{}", groups.iter().map(|g| g.count).sum::<usize>()),
        count: 1,
        detail: String::new(),
        error: groups.iter().any(|g| g.error),
    };
    let mut out = vec![more];
    out.extend(keep);
    out
}

/// A chip's text: icon, label, `×n` for a coalesced one, else its detail.
pub fn chip_text(c: &Chip) -> String {
    let head = if c.kind == ToolKind::Other && c.label.starts_with('+') {
        c.label.clone()
    } else {
        format!("{} {}", kind_icon(c.kind), c.label)
    };
    if c.count > 1 {
        format!("{head} ×{}", c.count)
    } else if !c.detail.is_empty() {
        format!("{head} {}", c.detail)
    } else {
        head
    }
}

/// One node's tool calls in one feed; `agents` = (key, role) of its sub-agents (empty when none / workflow job).
#[derive(Clone, Debug)]
pub struct NodeTools {
    pub node: String,
    pub tools: Vec<Tool>,
    pub agents: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Burst {
    pub node: String,
    pub chips: Vec<Chip>,
}

/// What changed since the last poll: every call not in `seen`, coalesced per
/// node, plus an `Agent` call for each sub-agent key new under its node (a
/// launch has no tool row of its own — its dot is the row). `seen` is the
/// previous poll's answer, `None` on the first feed, which only records, so a
/// page open does not replay the last half minute. A call seen open that
/// later fails comes out once more, as an error. The new `seen` holds only
/// what this feed carries: a call older than the feed's window never returns.
pub fn new_bursts(
    nodes: &[NodeTools],
    seen: Option<&HashSet<String>>,
) -> (Vec<Burst>, HashSet<String>) {
    let mut next: HashSet<String> = HashSet::new();
    let mut bursts = Vec::new();
    for n in nodes {
        let mut fresh: Vec<Call> = Vec::new();
        for (id, t) in call_ids(&n.node, &n.tools).into_iter().zip(&n.tools) {
            // An error is recorded apart, so a call first seen open bursts again,
            // red, when its result comes back failed.
            let err = format!("{id}|error");
            let is_new = seen.is_some_and(|s| !s.contains(&id) || (t.error && !s.contains(&err)));
            next.insert(id);
            if t.error {
                next.insert(err);
            }
            if is_new {
                fresh.push(Call {
                    name: t.name.clone(),
                    summary: t.summary.clone(),
                    error: t.error,
                });
            }
        }
        for (key, role) in &n.agents {
            let id = format!("{}|agent|{key}", n.node);
            let is_new = seen.is_some_and(|s| !s.contains(&id));
            next.insert(id);
            if is_new {
                fresh.push(Call {
                    name: "Agent".to_string(),
                    summary: role.clone(),
                    error: false,
                });
            }
        }
        if !fresh.is_empty() {
            bursts.push(Burst {
                node: n.node.clone(),
                chips: coalesce(&fresh),
            });
        }
    }
    (bursts, next)
}

/// Which way a node's chips leave: horizontally away from `from` (Naru, or
/// the job a dot hangs off), right (1.0) when level, else left (-1.0).
pub fn chip_side(from: Pt, at: Pt) -> f64 {
    if at.x < from.x - 1e-6 { -1.0 } else { 1.0 }
}

/// Vertical pitch between stacked chips, in chip font sizes.
const CHIP_PITCH: f64 = 1.7;

/// Where chip `i` of `n` ends its flight, relative to the node's edge: `dist`
/// out to `side`, the chips stacked in a column centred on the node.
pub fn chip_offset(side: f64, i: usize, n: usize, dist: f64, px: f64) -> Pt {
    Pt {
        x: side * dist,
        y: (i as f64 - (n as f64 - 1.0) / 2.0) * px * CHIP_PITCH,
    }
}

/// How many messages a hover block shows, and how long each may run.
pub const HOVER_TURNS: usize = 4;
pub const HOVER_CHARS: usize = 280;

/// `text` on one line, cut to `max` characters.
pub fn squash(text: &str, max: usize) -> String {
    let one: Vec<&str> = text.split_whitespace().collect();
    clip(&one.join(" "), max)
}

/// The session and transcript id a watcher sub-agent key (`<session>/<agent id>`) names.
pub fn subagent_ref(key: &str) -> Option<(String, String)> {
    let cut = key.find('/')?;
    if cut == 0 || cut == key.len() - 1 {
        return None;
    }
    Some((key[..cut].to_string(), key[cut + 1..].to_string()))
}

/// Where a `w` x `h` hover block goes beside `anchor` (left, top, right,
/// bottom) inside a `vw` x `vh` window: to the right when it fits, else to the
/// left, else over it; level with the anchor's top; always clamped 8 inside
/// the window. Returns (left, top).
pub fn place_hover(anchor: (f32, f32, f32, f32), w: f32, h: f32, vw: f32, vh: f32) -> (f32, f32) {
    const GAP: f32 = 12.0;
    const MARGIN: f32 = 8.0;
    let clamp = |v: f32, lo: f32, hi: f32| v.min(hi.max(lo)).max(lo);
    let (a_left, a_top, a_right, _) = anchor;
    let mut left = a_right + GAP;
    if left + w > vw - MARGIN {
        left = a_left - GAP - w;
    }
    if left < MARGIN {
        left = a_left;
    }
    (
        clamp(left, MARGIN, vw - MARGIN - w),
        clamp(a_top, MARGIN, vh - MARGIN - h),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, summary: &str, error: bool) -> Call {
        Call {
            name: name.into(),
            summary: summary.into(),
            error,
        }
    }
    fn tool(at: i64, name: &str, summary: &str, error: bool) -> Tool {
        Tool {
            at,
            name: name.into(),
            summary: summary.into(),
            error,
        }
    }
    fn node(n: &str, tools: Vec<Tool>, agents: &[(&str, &str)]) -> NodeTools {
        NodeTools {
            node: n.into(),
            tools,
            agents: agents
                .iter()
                .map(|(k, r)| (k.to_string(), r.to_string()))
                .collect(),
        }
    }
    fn texts(chips: &[Chip]) -> Vec<String> {
        chips.iter().map(chip_text).collect()
    }

    #[test]
    fn sorts_calls_into_kinds() {
        assert_eq!(tool_kind("Bash", "ls -la"), ToolKind::Shell);
        assert_eq!(tool_kind("Bash", "naru task show 1"), ToolKind::Naru);
        assert_eq!(
            tool_kind("Bash", "cd /x && NARU_DB=/t.db naru task list"),
            ToolKind::Naru
        );
        assert_eq!(tool_kind("Bash", "echo mesa"), ToolKind::Shell);
        assert_eq!(tool_kind("Read", ""), ToolKind::Read);
        assert_eq!(tool_kind("Edit", ""), ToolKind::Write);
        assert_eq!(tool_kind("Grep", ""), ToolKind::Search);
        assert_eq!(tool_kind("WebFetch", ""), ToolKind::Web);
        assert_eq!(
            tool_kind("mcp__claude_ai_Gmail__get_thread", ""),
            ToolKind::Web
        );
        assert_eq!(tool_kind("Agent", ""), ToolKind::Agent);
        assert_eq!(tool_kind("Whatever", ""), ToolKind::Other);
    }

    #[test]
    fn labels_an_mcp_tool_by_its_last_segment() {
        assert_eq!(tool_label("mcp__srv__get_thread"), "get_thread");
        assert_eq!(tool_label("Read"), "Read");
    }

    #[test]
    fn picks_one_short_word_of_detail() {
        assert_eq!(tool_detail("Read", "/x/y/store.rs"), "store.rs");
        assert_eq!(tool_detail("Bash", "FOO=1 cargo test --lib"), "cargo");
        assert_eq!(tool_detail("Bash", "naru task show 1"), "naru task");
        assert_eq!(
            tool_detail("WebFetch", "https://docs.rs/serde/latest"),
            "docs.rs"
        );
        assert_eq!(tool_detail("Grep", "fn watch_from_text"), "fn");
        assert_eq!(
            tool_detail("Read", "/x/a_very_long_file_name_indeed.rs"),
            "a_very_long_f…"
        );
        assert_eq!(tool_detail("Read", ""), "");
    }

    #[test]
    fn folds_a_burst_of_one_tool_into_n_and_keeps_a_single_calls_detail() {
        let chips = coalesce(&[
            call("Read", "/a.rs", false),
            call("Read", "/b.rs", false),
            call("Bash", "ls", false),
            call("Read", "/c.rs", false),
        ]);
        assert_eq!(texts(&chips), vec!["▤ Read ×3", "$ Bash ls"]);
    }

    #[test]
    fn never_makes_more_than_burst_max_chips_folding_the_oldest_into_plus_n() {
        let chips = coalesce(&[
            call("Read", "", false),
            call("Read", "", false),
            call("Grep", "", false),
            call("Edit", "/x.rs", false),
            call("Bash", "ls", true),
            call("WebFetch", "", false),
        ]);
        assert_eq!(chips.len(), BURST_MAX);
        assert_eq!(texts(&chips), vec!["+4", "$ Bash ls", "◎ WebFetch"]);
        assert_eq!(
            chips.iter().map(|c| c.error).collect::<Vec<_>>(),
            vec![false, true, false]
        );
        // An error among the folded calls tints the +n chip.
        let c = coalesce(&[
            call("Read", "", true),
            call("Grep", "", false),
            call("Edit", "", false),
            call("Bash", "", false),
        ]);
        assert!(c[0].error);
    }

    #[test]
    fn tints_a_coalesced_chip_red_when_any_call_in_it_failed() {
        let chips = coalesce(&[call("Bash", "a", false), call("Bash", "b", true)]);
        assert_eq!(chips.len(), 1);
        assert!(chips[0].error);
    }

    #[test]
    fn records_the_first_feed_without_bursting_then_bursts_only_new_calls() {
        let feed1 = vec![node(
            "task-1",
            vec![tool(10, "Read", "/a.rs", false)],
            &[("s/a", "build")],
        )];
        let (b1, seen1) = new_bursts(&feed1, None);
        assert!(b1.is_empty());
        let feed2 = vec![node(
            "task-1",
            vec![
                tool(10, "Read", "/a.rs", false),
                tool(12, "Edit", "/a.rs", true),
            ],
            &[("s/a", "build"), ("s/b", "test")],
        )];
        let (b2, seen2) = new_bursts(&feed2, Some(&seen1));
        assert_eq!(b2.len(), 1);
        assert_eq!(b2[0].node, "task-1");
        assert_eq!(texts(&b2[0].chips), vec!["✎ Edit a.rs", "✦ Agent test"]);
        assert!(b2[0].chips[0].error);
        // The same feed again: nothing new.
        assert!(new_bursts(&feed2, Some(&seen2)).0.is_empty());
    }

    #[test]
    fn bursts_a_call_again_red_when_it_fails_after_it_was_first_seen_open() {
        let open = vec![node("n", vec![tool(1, "Bash", "sleep 9", false)], &[])];
        let failed = vec![node("n", vec![tool(1, "Bash", "sleep 9", true)], &[])];
        let (_, s1) = new_bursts(&open, None);
        let (b2, s2) = new_bursts(&open, Some(&s1));
        assert!(b2.is_empty());
        let (b3, s3) = new_bursts(&failed, Some(&s2));
        assert_eq!(b3.len(), 1);
        assert!(b3[0].chips[0].error);
        assert!(new_bursts(&failed, Some(&s3)).0.is_empty());
    }

    #[test]
    fn keeps_two_identical_calls_in_one_second_apart() {
        let ids = call_ids(
            "n",
            &[tool(5, "Read", "/a", false), tool(5, "Read", "/a", false)],
        );
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 2);
    }

    #[test]
    fn forgets_calls_the_feed_no_longer_carries() {
        let (_, s1) = new_bursts(&[node("n", vec![tool(1, "Read", "", false)], &[])], None);
        let (_, s2) = new_bursts(&[node("n", vec![], &[])], Some(&s1));
        assert!(s2.is_empty());
    }

    #[test]
    fn chips_leave_horizontally_away_from_the_centre_right_when_level() {
        let o = Pt { x: 0.0, y: 0.0 };
        assert_eq!(chip_side(o, Pt { x: -5.0, y: 3.0 }), -1.0);
        assert_eq!(chip_side(o, Pt { x: 5.0, y: -3.0 }), 1.0);
        assert_eq!(chip_side(o, Pt { x: 0.0, y: 0.0 }), 1.0);
    }

    #[test]
    fn stacks_a_burst_in_a_column_centred_on_the_node() {
        let at: Vec<Pt> = (0..3)
            .map(|i| chip_offset(-1.0, i, 3, 40.0, 20.0))
            .collect();
        assert!(at.iter().all(|p| p.x == -40.0));
        assert!(at[1].y.abs() < 1e-9);
        assert!((at[0].y + at[2].y).abs() < 1e-9);
        assert!(at[2].y - at[1].y > 20.0);
        let p = chip_offset(1.0, 0, 1, 40.0, 20.0);
        assert_eq!((p.x, p.y), (40.0, 0.0));
    }

    #[test]
    fn squashes_to_one_line_and_clips() {
        assert_eq!(squash("three\n\n  four", HOVER_CHARS), "three four");
        let long = squash(&"x".repeat(400), HOVER_CHARS);
        assert_eq!(long.chars().count(), 280);
        assert!(long.ends_with('…'));
        assert_eq!(HOVER_TURNS, 4);
    }

    #[test]
    fn splits_a_subagent_key_into_its_session_and_transcript_id() {
        let r = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(subagent_ref("abc-1/agent-9f"), r("abc-1", "agent-9f"));
        assert_eq!(subagent_ref("run1/node2"), r("run1", "node2"));
        assert_eq!(subagent_ref("nokey"), None);
        assert_eq!(subagent_ref("/x"), None);
        assert_eq!(subagent_ref("x/"), None);
    }

    #[test]
    fn hover_never_leaves_the_window() {
        let a = (100.0, 100.0, 140.0, 140.0);
        assert_eq!(place_hover(a, 300.0, 200.0, 1000.0, 800.0), (152.0, 100.0));
        // No room on the right: to the left.
        assert_eq!(
            place_hover((800.0, 100.0, 840.0, 140.0), 300.0, 200.0, 1000.0, 800.0),
            (488.0, 100.0)
        );
        // Near the bottom: pulled up.
        assert_eq!(
            place_hover((100.0, 750.0, 140.0, 790.0), 300.0, 200.0, 1000.0, 800.0).1,
            592.0
        );
        // Narrower than the block: pinned to the margin.
        assert_eq!(place_hover(a, 300.0, 200.0, 200.0, 150.0), (8.0, 8.0));
    }
}
