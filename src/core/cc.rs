//! CC Dashboard: Claude Code telemetry.
//!
//! Parses Claude Code's own session transcripts — newline-delimited JSON under
//! `~/.claude/projects/**/*.jsonl` (including subagent transcripts in
//! `<session>/subagents/*.jsonl`) — and **ingests** them into the mesa store's
//! `cc_*` tables via [`sync`] (incremental, per-file cursor, idempotent
//! upserts; all SQL lives in `Store`, preserving the single-write-path
//! invariant). The dashboard ([`collect`]) reads **only the db**, never the
//! files, so history survives Claude Code deleting its transcripts. Only
//! [`live`] still parses recent files directly (it reports the last minutes,
//! for which the files are by definition present). Shared by the CLI
//! (`mesa cc`) and the API (`GET /api/cc`) so the two surfaces never diverge.
//!
//! Each transcript line is one event. Only `assistant` events carry a `model`
//! and a `usage` block, so those drive token/cost/model/skill/agent rollups.
//! One other kind of line produces a row of its own: a `user` line that
//! [`human_prompt`] judges to be a real human turn becomes a `cc_prompts` row —
//! a bounded preview and nothing else, no usage, its own table. Every other
//! line with a timestamp merely contributes to the session's start/end span,
//! and lines that don't parse, or aren't telemetry, are skipped.
//!
//! One API response is written as SEVERAL transcript lines — typically a
//! `thinking` line then the `text`/`tool_use` line — and every one of them
//! repeats the *identical* `message.usage` block. `message.id` is what those
//! lines share and what a separate billed call differs on, so it is the
//! billing identity: rows stay per-line (a tool call links to its event uuid,
//! and the session graph draws one response node per line) while every read
//! that sums usage counts each [`dedupe_key`] once. Without that, a single
//! billed response was counted 2-4 times (task 693).
//!
//! A call to the built-in `advisor` tool doesn't get its own transcript line
//! or file the way a Task-tool subagent does — it's a `server_tool_use` block
//! on an ordinary event, and the advisor model's own (often large) usage is
//! nested inside that event's `usage.iterations[]` rather than the event's
//! own top-level `usage` (which stays small — wrapper overhead only). Both
//! are unfolded in [`fold_line`]/[`RawMessage::tool_uses`] so advisor calls
//! and their real token/cost show up under their own model, tagged agent
//! `"advisor"`.
//!
//! Cost is **estimated** from a per-model price table (USD per million
//! tokens), labelled as an estimate in the UI. The table is
//! [`crate::core::config::PriceTable`] — the rates mesa ships, overlaid by the
//! `pricing` section of `~/.mesa/config.json` — so a price change or a new
//! model family is a Settings edit rather than a rebuild. It is built once per
//! request and threaded through the per-message loops below.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::cc_ledger::HEADLESS_ENTRYPOINT;
use super::config::PriceTable;
use super::store::{
    CcAgentRunUpsert, CcFileBatch, CcFileCursor, CcMessageRow, CcNodeFilePair, CcPromptRow,
    CcSessionRecord, CcSessionUpsert, CcTaskLink, CcToolCallRow, CcToolErrorRow, Error, Result,
    Store,
};
use super::types::{
    CcAgentStat, CcAssignment, CcChatAsk, CcChatOption, CcChatQuestion, CcChatTurn, CcChatTurnKind,
    CcDashboard, CcDayPoint, CcDenialKind, CcErrorCommandStat, CcErrorDenial, CcErrorMessageStat,
    CcErrorToolStat, CcErrorTotals, CcErrors, CcGraphEdge, CcGraphNode, CcGraphNodeKind,
    CcInterval, CcLive, CcLiveSession, CcLiveSubagent, CcModelChange, CcModelStat, CcNodeText,
    CcNodeTextFormat, CcOverview, CcProjectStat, CcRepeat, CcScorecard, CcScorecardRow,
    CcSessionBucket, CcSessionChat, CcSessionDetail, CcSessionGraph, CcSessionModelStat,
    CcSessionRow, CcSessionSkillStat, CcSessionThreadStat, CcSessionToolStat, CcSkillStat,
    CcTokens, CcToolStat, CcUsage,
};

// ---- transcript line shape (only the fields we read) ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLine {
    /// Stable per-event id — the idempotency key for persisted message rows.
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    git_branch: Option<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default)]
    is_sidechain: Option<bool>,
    /// Stable id of a subagent run; present only on subagent (sidechain) lines.
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    attribution_skill: Option<String>,
    #[serde(default)]
    attribution_agent: Option<String>,
    /// On the `agent-setting` line (no timestamp): the `--agent` the session
    /// was launched as.
    #[serde(default)]
    agent_setting: Option<String>,
    #[serde(default)]
    message: Option<RawMessage>,
    /// The line's own type tag (`"user"`, `"assistant"`, `"system"`, …). Only
    /// [`human_prompt`] reads it: every other path keys off the shape of
    /// `message` instead, which is why it went unparsed until task 774.
    #[serde(rename = "type", default)]
    kind: Option<String>,
    /// Set by Claude Code on a `user` line it synthesized rather than received:
    /// hook output, an injected skill body, an image stub, a caveat banner.
    #[serde(default)]
    is_meta: Option<bool>,
    /// Present on the `user` line that *carries* a tool's result back into the
    /// conversation — a transport frame, never a human turn.
    #[serde(default)]
    tool_use_result: Option<serde_json::Value>,
    // `userType` is deliberately NOT parsed: the resolved predicate never
    // consults it (`origin.type` is the authority, with a prefix fallback for
    // legacy lines), and a field no code reads is a `dead_code` failure under
    // the `-D warnings` clippy gate.
    /// Where the turn came from (Claude Code ≥ v2.1.187). Authoritative for
    /// [`human_prompt`] when present.
    #[serde(default)]
    origin: Option<RawOrigin>,
}

/// The `origin` block of a `user` line. Only what it calls the turn is read.
///
/// **Upstream has spelled that key both ways** — `type` when the block was
/// introduced (v2.1.187), `kind` on current releases (v2.1.227, task 814) — so
/// both are parsed. Reading only one fails *silent and total*: an `origin`
/// object whose single key mesa doesn't know deserializes to an all-`None`
/// `RawOrigin`, which is not "no origin" (the branch that falls back to the
/// prefix list) but "origin says not-human", so every human turn of every
/// session is rejected and `cc_prompts` quietly stops growing. Found by live
/// QA of the chat view, whose whole left side was missing.
///
/// They are **two fields, not one field with `#[serde(alias)]`**. An alias
/// maps two JSON keys onto one field, which makes a line carrying *both*
/// spellings a serde duplicate-field error — and every parse site here is
/// `let Ok(raw) = … else { continue }`, so that line would be dropped from
/// the ingest entirely, taking its usage, tool calls and session span with
/// it. Emitting both keys through a rename is the most ordinary thing
/// upstream could do next, and it must degrade to "read either", never to a
/// worse failure than the bug this fixes.
#[derive(Deserialize)]
struct RawOrigin {
    #[serde(rename = "type", default)]
    type_key: Option<String>,
    #[serde(rename = "kind", default)]
    kind_key: Option<String>,
}

impl RawOrigin {
    /// What this block calls the turn, under either spelling. `type` wins when
    /// both are present and disagree — it is the original, so a line carrying
    /// both is most likely a compatibility emission led by the old key.
    fn says(&self) -> Option<&str> {
        self.type_key.as_deref().or(self.kind_key.as_deref())
    }
}

/// One tool call's self-description — see [`RawMessage::tool_details`].
struct ToolDetail {
    id: String,
    name: String,
    /// `input.description` (`Bash`, and most tools), or an `Agent` call's
    /// description/prompt.
    description: Option<String>,
    /// A `Bash` call's real command.
    command: Option<String>,
    /// A `TodoWrite`'s in-progress entry (`activeForm`, else `content`).
    active_form: Option<String>,
    /// A `Bash` call's first non-empty command line, sanitized — what
    /// `command` loses by collapsing newlines.
    command_head: Option<String>,
}

/// A `Bash` call dispatched and not yet answered by a `tool_result` — the
/// command a live shell child is running (mesa task 1484). `ps` shows only
/// Claude Code's `zsh -c 'source …snapshot && eval …'` wrapper.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingBash {
    pub description: Option<String>,
    pub command: Option<String>,
    /// When the call was dispatched (epoch seconds, from the transcript
    /// line's `timestamp`) — what lets the session's and its sub-agents'
    /// pending calls be ordered against each other. `None` when the line
    /// carried none.
    pub at: Option<i64>,
}

/// The pending-`Bash` list [`fold_pending`] keeps: `(tool_use id, background
/// task id, call)`. The second slot is set once the call's `tool_result` turns
/// out to be a background launch.
type PendingCalls = Vec<(String, Option<String>, PendingBash)>;

/// What Claude Code answers a `run_in_background` `Bash` call with, right
/// away: `Command running in background with ID: <id>. Output is …`. The same
/// id is the line's `toolUseResult.backgroundTaskId`, which is not parsed —
/// `RawLine` is the ingest's line type and that field is an unbounded blob.
const BACKGROUND_LAUNCH_PREFIX: &str = "Command running in background with ID: ";

/// Folds one transcript line into a pending-`Bash` list: a `Bash` call
/// appends, a `tool_result` for a listed id removes it — unless that result is
/// a **background launch** (mesa task 1505), which only answers "started": the
/// shell lives on, so the entry stays and remembers the background id. It
/// leaves on a completion signal instead — [`fold_notification`], or a
/// `KillShell`/`TaskStop` naming the id. Order is dispatch order.
fn fold_pending(pending: &mut PendingCalls, kind: Option<&str>, at: Option<i64>, msg: &RawMessage) {
    match kind {
        Some("assistant") => {
            for d in msg.tool_details() {
                if d.name == "Bash" {
                    pending.push((
                        d.id,
                        None,
                        PendingBash {
                            description: d.description,
                            command: d.command,
                            at,
                        },
                    ));
                }
            }
            let stopped = msg.stopped_tasks();
            if !stopped.is_empty() {
                pending.retain(|(_, bg, _)| bg.as_ref().is_none_or(|b| !stopped.contains(b)));
            }
        }
        Some("user") => {
            let launches = msg.background_launches();
            for (id, _) in msg.tool_results() {
                match launches.iter().find(|(l, _)| *l == id) {
                    Some((_, bg)) => {
                        if let Some(entry) = pending.iter_mut().find(|(p, _, _)| *p == id) {
                            entry.1 = Some(bg.clone());
                        }
                    }
                    None => pending.retain(|(p, _, _)| *p != id),
                }
            }
        }
        _ => {}
    }
}

/// Drops the pending call a `<task-notification>` names — the background
/// command finished (mesa task 1505). The XML rides in three line shapes, all
/// caught here off the raw text: a `queue-operation` line's `content`, an
/// `attachment` line's `attachment.prompt` (`queued_command`), and a `user`
/// message's text. The notification names the call by `<tool-use-id>` and the
/// background command by `<task-id>`; either matches. The substring guard
/// keeps the JSON parse off every line that is not one.
fn fold_notification(pending: &mut PendingCalls, line: &str) {
    if !line.contains("<task-notification>") {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    let mut texts: Vec<&str> = Vec::new();
    match v.get("type").and_then(|t| t.as_str()) {
        Some("queue-operation") => texts.extend(v.get("content").and_then(|c| c.as_str())),
        Some("attachment") => {
            texts.extend(v.pointer("/attachment/prompt").and_then(|c| c.as_str()))
        }
        Some("user") => match v.pointer("/message/content") {
            Some(serde_json::Value::String(s)) => texts.push(s),
            Some(serde_json::Value::Array(blocks)) => {
                texts.extend(blocks.iter().filter_map(|b| b.get("text")?.as_str()))
            }
            _ => {}
        },
        _ => {}
    }
    for text in texts {
        let task_id = xml_tag(text, "task-id");
        let tool_use_id = xml_tag(text, "tool-use-id");
        pending.retain(|(id, bg, _)| {
            tool_use_id != Some(id.as_str()) && (task_id.is_none() || task_id != bg.as_deref())
        });
    }
}

/// The text of the first `<tag>…</tag>` in `text`, if any.
fn xml_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let from = text.find(&open)? + open.len();
    let len = text[from..].find(&format!("</{tag}>"))?;
    Some(text[from..from + len].trim())
}

#[derive(Deserialize)]
struct RawMessage {
    /// The API response id (`msg_…`). One response is written as SEVERAL
    /// transcript lines (a `thinking` line, then the `text`/`tool_use` line),
    /// each repeating the identical `usage` block under this one id — so it,
    /// not the per-line `uuid`, is the billing identity reads dedupe on
    /// ([`dedupe_key`]).
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<RawUsage>,
    /// Content blocks, parsed leniently: any JSON shape is accepted (user
    /// messages carry a plain string here); only `tool_use` blocks in an array
    /// are read, via [`RawMessage::tool_uses`]. Unused by `collect`/`live`.
    #[serde(default)]
    content: Option<serde_json::Value>,
}

impl RawMessage {
    /// The `tool_use` blocks of this message as `(id, name, caller, target)`.
    /// Blocks missing a string `id`/`name`, and unknown block shapes, are
    /// skipped — the same leniency as malformed lines. `caller` is kept
    /// verbatim: a JSON string as-is, any other non-null value as its compact
    /// JSON text. `server_tool_use` blocks (e.g. the built-in `advisor` tool)
    /// carry the same shape under a distinct `type` tag, so they're read the
    /// same way.
    ///
    /// `input` is read **only** through [`tool_target`], which lifts at most
    /// one short scalar out of it. The payload as a whole is still never
    /// stored: it is untrusted and unbounded (a `Write` carries a whole file,
    /// an `Edit` two copies of a hunk), which is why the narrow extraction is
    /// a named function with its own cap rather than a field grab here.
    fn tool_uses(&self) -> Vec<(String, String, Option<String>, Option<String>)> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| {
                matches!(
                    b.get("type").and_then(|t| t.as_str()),
                    Some("tool_use") | Some("server_tool_use")
                )
            })
            .filter_map(|b| {
                let id = b.get("id")?.as_str()?;
                let name = b.get("name")?.as_str()?;
                let caller = b.get("caller").and_then(|c| match c {
                    serde_json::Value::Null => None,
                    serde_json::Value::String(s) => Some(s.clone()),
                    other => Some(other.to_string()),
                });
                let target = b.get("input").and_then(tool_target);
                Some((id.to_string(), name.to_string(), caller, target))
            })
            .collect()
    }

    /// The `(tool_use_id, result_text)` of every `tool_result` block in this
    /// message that came back **failed**.
    ///
    /// `is_error` is read off the content-array element itself, never off the
    /// line's top-level `toolUseResult`: that key is inconsistently typed
    /// across Claude Code versions (an object on some lines, a bare string on
    /// others), so classifying off it silently misses whole releases' worth of
    /// failures. The block is authoritative and has been on every shape
    /// observed.
    ///
    /// The result line carries neither the tool's name nor its command; both
    /// come from the `tool_use` block this pairs back to by `tool_use_id`.
    fn tool_errors(&self) -> Vec<(String, String)> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
            .filter(|b| b.get("is_error").and_then(|e| e.as_bool()) == Some(true))
            .filter_map(|b| {
                let id = b.get("tool_use_id")?.as_str()?;
                let text = result_text(b.get("content"));
                // A wrapper's nonzero exit (a trailing `pgrep`, a killed
                // background server) does not make a passing run a failure.
                (!is_passing_test_run(&text)).then(|| (id.to_string(), text))
            })
            .collect()
    }

    /// The `(tool_use_id, background id)` of every `tool_result` block that is
    /// a background launch (see [`BACKGROUND_LAUNCH_PREFIX`]) — mesa task 1505.
    fn background_launches(&self) -> Vec<(String, String)> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
            .filter_map(|b| {
                let id = b.get("tool_use_id")?.as_str()?;
                let text = match b.get("content")? {
                    serde_json::Value::String(s) => s.as_str(),
                    serde_json::Value::Array(parts) => parts.first()?.get("text")?.as_str()?,
                    _ => return None,
                };
                let rest = text.strip_prefix(BACKGROUND_LAUNCH_PREFIX)?;
                let bg: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                (!bg.is_empty()).then(|| (id.to_string(), bg))
            })
            .collect()
    }

    /// The background ids a `KillShell` (`shell_id`) or `TaskStop`
    /// (`task_id`, else `shell_id`) call in this message names — mesa task 1505.
    fn stopped_tasks(&self) -> Vec<String> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| {
                matches!(
                    b.get("name").and_then(|n| n.as_str()),
                    Some("KillShell") | Some("TaskStop")
                )
            })
            .filter_map(|b| {
                let input = b.get("input")?;
                let id = input.get("task_id").or_else(|| input.get("shell_id"))?;
                Some(id.as_str()?.to_string())
            })
            .collect()
    }

    /// The `(tool_use_id, result_bytes)` of every `tool_result` block in this
    /// message — the `user` line that carries a tool's output back into the
    /// conversation. `result_bytes` is how long that output is: a string
    /// block's own length, an array of blocks' summed `text` lengths, and any
    /// other shape's compact JSON length.
    ///
    /// Only the **size** is read, never the content. The repeat rule asks one
    /// question of a result — "did this command actually produce anything" —
    /// and a size answers it without a second unbounded payload entering the
    /// process.
    fn tool_results(&self) -> Vec<(String, usize)> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
            .filter_map(|b| {
                let id = b.get("tool_use_id")?.as_str()?;
                Some((id.to_string(), result_len(b.get("content"))))
            })
            .collect()
    }

    /// What each tool call in this message says it is *for* (mesa task 1484):
    /// the human `description` Claude Code puts on `Bash`/`Agent` calls, a
    /// `Bash` call's real `command`, and a `TodoWrite`'s in-progress
    /// `activeForm`. Read for the Agents panel's headline and its shell cards
    /// only — none of it is stored — and every string goes through
    /// [`sanitize_capped`], being model-authored text on a poll.
    ///
    /// Deliberately a separate reader from [`RawMessage::tool_uses`]: that one
    /// feeds the db and lifts at most one scalar by a fixed key list.
    fn tool_details(&self) -> Vec<ToolDetail> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_use"))
            .filter_map(|b| {
                let id = b.get("id")?.as_str()?.to_string();
                let name = b.get("name")?.as_str()?.to_string();
                let input = b.get("input").and_then(|i| i.as_object());
                let text = |key: &str| {
                    input
                        .and_then(|o| o.get(key))
                        .and_then(|v| v.as_str())
                        .and_then(sanitize_capped)
                };
                let command_head = (name == "Bash")
                    .then(|| {
                        input
                            .and_then(|o| o.get("command"))
                            .and_then(|v| v.as_str())
                            .and_then(|c| c.lines().find(|l| !l.trim().is_empty()))
                            .and_then(sanitize_capped)
                    })
                    .flatten();
                let (description, command, active_form) = match name.as_str() {
                    "Bash" => (text("description"), text("command"), None),
                    // A delegated job: its description, else the start of the
                    // prompt it was handed.
                    "Agent" | "Task" => {
                        (text("description").or_else(|| text("prompt")), None, None)
                    }
                    "TodoWrite" => {
                        let active = input
                            .and_then(|o| o.get("todos"))
                            .and_then(|t| t.as_array())
                            .and_then(|todos| {
                                todos.iter().find(|t| {
                                    t.get("status").and_then(|s| s.as_str()) == Some("in_progress")
                                })
                            })
                            .and_then(|t| {
                                t.get("activeForm")
                                    .or_else(|| t.get("content"))
                                    .and_then(|v| v.as_str())
                            })
                            .and_then(sanitize_capped);
                        (None, None, active)
                    }
                    _ => (text("description"), None, None),
                };
                Some(ToolDetail {
                    id,
                    name,
                    description,
                    command,
                    active_form,
                    command_head,
                })
            })
            .collect()
    }

    /// Every tool call in this message as `(tool_use_id, bash_command)`, where
    /// `bash_command` is `Some` only for a `Bash` call carrying a string
    /// `command`. A call to any other tool is present with `None`, because the
    /// repeat rule needs to see it: one `Read` in the middle of a run of
    /// `echo idle` is what ends the run.
    ///
    /// The command is the **full**, unsanitized text, deliberately not
    /// [`tool_target`]'s 200-char copy: the rule compares two commands for
    /// equality, and a cap would call two different long commands the same. It
    /// is compared and counted here, never stored — only the sanitized capped
    /// copy on [`crate::core::types::CcRepeat`] leaves this module.
    fn tool_calls(&self) -> Vec<(String, Option<String>)> {
        let Some(blocks) = self.content.as_ref().and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| {
                matches!(
                    b.get("type").and_then(|t| t.as_str()),
                    Some("tool_use") | Some("server_tool_use")
                )
            })
            .filter_map(|b| {
                let id = b.get("id")?.as_str()?.to_string();
                let command = match b.get("name").and_then(|n| n.as_str()) {
                    Some("Bash") => b
                        .get("input")
                        .and_then(|i| i.as_object())
                        .and_then(|o| o.get("command"))
                        .and_then(|c| c.as_str())
                        .map(str::to_string),
                    _ => None,
                };
                Some((id, command))
            })
            .collect()
    }

    /// This message's prose: the `text` of every `type: "text"` block, in
    /// array order, joined with a single space and then run once through
    /// [`sanitize_capped`]. `None` when `content` is not an array (a user
    /// line carries a plain string), holds no `text` block (a tool-use-only
    /// assistant turn), or when nothing survives sanitization.
    ///
    /// One preview per *message*, never one per block: the graph draws one
    /// response node per message, and joining before sanitizing is what makes
    /// the cap bound the whole message rather than each block separately.
    ///
    /// `thinking` blocks are deliberately excluded. They would land reasoning
    /// prose in the same unlabelled `preview` field with no way for a reader
    /// to tell it from the reply, and thinking routinely dwarfs the response —
    /// it would win the cap and push the actual reply out.
    fn assistant_text(&self) -> Option<String> {
        sanitize_capped(&self.assistant_text_raw()?)
    }

    /// The same prose, **uncapped and unsanitized** — the body
    /// [`node_text`] returns for a `msg:` node. Split out rather than
    /// duplicated so the two can never disagree about *which* blocks count:
    /// the only difference between them is the cap.
    fn assistant_text_raw(&self) -> Option<String> {
        let blocks = self.content.as_ref()?.as_array()?;
        let joined = blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(" ");
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    }
}

/// What a `tool_result` block's `content` actually said, flattened to one
/// string — the sibling of [`result_len`], which asks the same value only how
/// long it is. A string block is itself, an array of blocks is their `text`
/// joined by a newline (any block without one contributing its compact JSON),
/// anything else its compact JSON.
///
/// Read only by [`RawMessage::tool_errors`], and everything it returns passes
/// through [`sanitize_capped`] before it can be stored: a failing tool's
/// output is untrusted and unbounded, so the flattening exists to be *cut*,
/// never to be kept whole.
fn result_text(content: Option<&serde_json::Value>) -> String {
    match content {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(blocks)) => blocks
            .iter()
            .map(|b| match b.get("text").and_then(|t| t.as_str()) {
                Some(text) => text.to_string(),
                None => b.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
    }
}

/// Whether a flagged `tool_result` is really a passing `cargo test` run: it
/// printed at least one `test result: ok` and nothing that says the build or a
/// test failed (naru task 1762). Claude Code sets `is_error` from the whole
/// command's exit status, so `cargo test … ; scripts/x-check.sh; pgrep …` comes
/// back flagged on the last command's status even though every test passed.
fn is_passing_test_run(text: &str) -> bool {
    text.contains("test result: ok")
        && !text.contains("test result: FAILED")
        && !text.contains("error[E")
        && !text.contains("could not compile")
}

/// How many bytes of output a `tool_result` block's `content` carries. `0` for
/// an absent or null content — a command that produced nothing is the
/// *most* trivial case, not an unknown one.
fn result_len(content: Option<&serde_json::Value>) -> usize {
    match content {
        None | Some(serde_json::Value::Null) => 0,
        Some(serde_json::Value::String(s)) => s.len(),
        Some(serde_json::Value::Array(blocks)) => blocks
            .iter()
            .map(|b| match b.get("text").and_then(|t| t.as_str()) {
                Some(text) => text.len(),
                None => b.to_string().len(),
            })
            .sum(),
        Some(other) => other.to_string().len(),
    }
}

/// Cap on a stored [`tool_target`], in characters. A `Bash` command runs past
/// 400 chars in ~10% of real calls and a `Write` input is a whole file, so the
/// cap is what keeps the column bounded; it sits well above the ~40 chars a
/// 210px graph node can show, leaving the rest for the node's hover title.
pub const TARGET_MAX_CHARS: usize = 200;

/// Input keys worth lifting, most specific first — the first one holding a
/// string wins. One ordered list rather than a per-tool `match`: it gets every
/// tool observed across 52k real calls right (`Bash`→`command`,
/// `Read`/`Write`/`Edit`→`file_path`, `Skill`→`skill`, `WebFetch`→`url`,
/// `Agent`→`description`, `EnterWorktree`→`name`) and degrades to `None` for
/// an unknown tool instead of needing an edit for every new one.
///
/// Order carries the decisions. `command` precedes `description` because
/// `Bash` carries both and the command is the point; `subject` precedes
/// `description` for `TaskCreate`'s pair. Bulk-payload keys (`prompt`,
/// `content`, `new_string`, `script`) are absent on purpose — they are the
/// unbounded halves this function exists to avoid.
const TARGET_KEYS: &[&str] = &[
    "skill",
    "command",
    "file_path",
    "url",
    "query",
    "pattern",
    "path",
    "name",
    "subject",
    "title",
    "description",
];

/// The one short scalar worth keeping from a `tool_use.input` payload: what
/// the call acted on. `None` when the input is not an object (a `Read` whose
/// input failed to parse arrives as `{"__unparsedToolInput": "..."}` or worse),
/// when no known key holds a string, or when the value is blank.
///
/// The result is sanitized and capped by [`sanitize_capped`] before it is
/// returned — at ingest, never at a display site — because it is **untrusted
/// model-authored text heading for a database**: whitespace runs (a heredoc's
/// newlines) collapse to single spaces and control characters are dropped, so
/// one row can never span lines or move a terminal cursor when a
/// `mesa cc graph` payload is catted. It stays data, never instructions.
pub fn tool_target(input: &serde_json::Value) -> Option<String> {
    let obj = input.as_object()?;
    let raw = TARGET_KEYS
        .iter()
        .find_map(|k| obj.get(*k).and_then(|v| v.as_str()))?;
    sanitize_capped(raw)
}

/// Sanitize and cap untrusted model-authored text on its way into the db:
/// whitespace runs collapse to a single space, control characters are dropped,
/// and the result is cut at [`TARGET_MAX_CHARS`] **characters** (never bytes)
/// with a trailing `…`. `None` when nothing survives.
///
/// One policy, shared by every transcript-derived string mesa stores —
/// [`tool_target`]'s lifted `tool_use.input` scalar and
/// [`RawMessage::assistant_text`]'s prose preview. Sanitizing here rather than
/// at any display site is what guarantees a stored row can never span lines or
/// move a terminal cursor when a `mesa cc graph` payload is catted. It stays
/// data, never instructions.
pub fn sanitize_capped(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending_space = false;
    let mut chars = 0usize;
    for c in raw.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if c.is_control() {
            continue;
        }
        if pending_space {
            if chars == TARGET_MAX_CHARS {
                break;
            }
            out.push(' ');
            chars += 1;
            pending_space = false;
        }
        if chars == TARGET_MAX_CHARS {
            out.push('…');
            break;
        }
        out.push(c);
        chars += 1;
    }
    if out.is_empty() { None } else { Some(out) }
}

/// What one refusal was, or `None` when this is an ordinary failure.
///
/// A denial is still an error: this only decides whether it is *also* filed
/// under `denials`, never whether it counts.
#[derive(Debug, PartialEq, Eq)]
struct Denial {
    kind: CcDenialKind,
    /// The tool the *message* named. `None` for a classifier verdict, which
    /// names none — the joined call row answers for those.
    tool: Option<String>,
    /// The command the message named, where it named one.
    command: Option<String>,
    reason: Option<String>,
}

/// Reads the two refusal shapes the corpus actually contains, in order.
///
/// **A user-authored `PreToolUse` hook**: ``PreToolUse:<Tool> hook error:
/// Blocked `<cmd>`: <reason>``. Only `Bash` has been observed, but the tool is
/// captured rather than assumed — a hook may guard any tool, and a rule that
/// hard-codes `Bash` would misfile the first one that does not.
///
/// The **blocked command is the one between the backticks**, not the command
/// the call ran. They are routinely different: `git push` is one clause of a
/// longer line, so the containing call's own `target` reports whatever that
/// line happened to start with (`set`, `mesa task`, `cd`) and three refusals
/// of the same rule look like three unrelated things. What the hook named is
/// what the hook refused. Not every refusal names one — some spell the
/// command into their prose instead (``Blocked a no-op command (`echo
/// done`), which …``). Those fall through with the whole remainder as the
/// reason and no command, which is right: such a message is per-invocation
/// unique and groups with nothing.
///
/// **Claude Code's own auto mode classifier**: "Permission for this action was
/// denied by the Claude Code auto mode classifier. Reason: <reason>". It names
/// neither tool nor command, so both come from the joined call row. The two
/// are kept apart by [`CcDenialKind`] rather than merged into one "denied"
/// bucket: one is the user's configuration refusing them, the other is Claude
/// Code's, and a reader can act on only one of those.
fn parse_denial(text: &str) -> Option<Denial> {
    const HOOK_PREFIX: &str = "PreToolUse:";
    const HOOK_MID: &str = " hook error: Blocked ";
    const CLASSIFIER: &str =
        "Permission for this action was denied by the Claude Code auto mode classifier.";
    const CLASSIFIER_REASON: &str = "Reason:";

    let text = text.trim_start();
    if let Some(rest) = text.strip_prefix(CLASSIFIER) {
        let rest = rest.trim_start();
        // `Reason:` is how every observed verdict introduces itself; a future
        // one that does not still counts, with the whole message as its
        // reason — the same fallback the prose-shaped hook refusals take.
        let reason = rest.strip_prefix(CLASSIFIER_REASON).unwrap_or(rest);
        return Some(Denial {
            kind: CcDenialKind::Classifier,
            tool: None,
            command: None,
            reason: sanitize_capped(reason),
        });
    }

    let rest = text.strip_prefix(HOOK_PREFIX)?;
    let at = rest.find(HOOK_MID)?;
    let tool = &rest[..at];
    // The `\w+` of the shape: anything else means this is a message that
    // merely begins the same way, not a refusal mesa can attribute.
    if tool.is_empty() || !tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let after = &rest[at + HOOK_MID.len()..];
    let (command, reason) = match after.strip_prefix('`').and_then(|r| r.split_once("`:")) {
        Some((command, reason)) => (sanitize_capped(command), reason),
        None => (None, after),
    };
    Some(Denial {
        kind: CcDenialKind::Hook,
        tool: Some(tool.to_string()),
        command,
        reason: sanitize_capped(reason),
    })
}

/// The stored name of a denial kind, and its inverse. Kept next to each other
/// so the column and the enum cannot drift; an unrecognised stored value reads
/// as `Hook`, the shape that shipped first.
fn denial_kind_name(kind: CcDenialKind) -> &'static str {
    match kind {
        CcDenialKind::Hook => "hook",
        CcDenialKind::Classifier => "classifier",
    }
}

fn denial_kind_from(name: &str) -> CcDenialKind {
    match name {
        "classifier" => CcDenialKind::Classifier,
        _ => CcDenialKind::Hook,
    }
}

/// How many distinct command prefixes one denial reason reports.
///
/// A bound, not a policy — the same job [`REPEAT_ID_MEMORY`] does. A rule
/// guards a handful of shapes; anything past this is a reason so generic that
/// listing more commands says nothing, and the `count` still counts them all.
const DENIAL_PREFIX_LIMIT: usize = 8;

/// How many distinct sessions one error row reports (mesa task 1255).
///
/// [`DENIAL_PREFIX_LIMIT`]'s job on the same terms: the list is there so a
/// reader can go and open one of them, and a row seen in more sessions than
/// this is a recurring class whose `errors` count already says so.
const ERROR_SESSION_LIMIT: usize = 8;

/// How many distinct failure signatures one `by_command` row reports in
/// `said` — enough to name a command's causes without repeating `by_message`.
const COMMAND_SAID_LIMIT: usize = 3;

/// Records one row's session against a group, deduped by the set and bounded
/// by [`ERROR_SESSION_LIMIT`] — the cap the denial accumulator applies to its
/// own collected-alongside sets.
fn note_session(sessions: &mut BTreeSet<String>, session_id: &str) {
    if sessions.len() < ERROR_SESSION_LIMIT {
        sessions.insert(session_id.to_string());
    }
}

/// Shell words that are a family of commands rather than a command, so the
/// second word is what says what actually ran. `git push` and `git status`
/// fail for unrelated reasons; grouping both under `git` says nothing.
const COMMAND_MULTIPLEXERS: &[&str] = &[
    "git",
    "cargo",
    "npm",
    "mesa",
    "naru",
    "python3",
    "gh",
    "docker",
    "xcodebuild",
];

/// A chain segment without its leading `NAME=value` words and the `export` in
/// front of them; `""` when no command is left. A value holding a quote, a
/// backtick, a backslash, `(` (`$(…)`, an array), an unclosed `${`, a pipe or
/// a redirect leaves the whole segment as it is: finding where such a value
/// ends would take a shell parser.
fn without_assignments(segment: &str) -> &str {
    let mut rest = segment;
    loop {
        let mut words = rest.split_whitespace();
        let Some(word) = words.next() else { break };
        let assignment = if word == "export" {
            words.next()
        } else {
            Some(word)
        };
        let Some((name, value)) = assignment.and_then(|w| w.split_once('=')) else {
            break;
        };
        if name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            break;
        }
        if value.contains(['\'', '"', '`', '\\', '(', '|', '<', '>'])
            || (value.contains("${") && !value.contains('}'))
        {
            return segment;
        }
        rest = rest[word.len()..].trim_start();
    }
    // `A=1 > log`: only a redirect is left, which is no command either.
    if rest.len() < segment.len() && rest.starts_with(['|', '<', '>']) {
        return "";
    }
    rest
}

/// The normalized head of a `Bash` command — what `by_command` groups on.
///
/// A whole command line is unique per invocation, so counting them verbatim
/// produces one group per failure and no view at all. The head is the part
/// that repeats. The rules, in order and each one validated against the real
/// corpus:
///
/// * split on `&&` and `;`, because a chain's *first real* command is the one
///   the line is about;
/// * strip each segment's leading `NAME=value` and `export NAME=value` words
///   ([`without_assignments`]), skipping a segment that is nothing else;
/// * drop leading `cd …` segments — every agent's command line starts with
///   one and it is never what failed. A bare `cd` with nothing after it is
///   **not** dropped: then the `cd` is the command;
/// * cut at the first `|`, `<` or `>`, so a redirect is not read as an
///   argument;
/// * lowercase, then take the first whitespace token;
/// * keep a second token for a [multiplexer](COMMAND_MULTIPLEXERS).
///
/// `None` when nothing survives — an empty or whitespace-only command.
pub fn command_prefix(command: &str) -> Option<String> {
    // `&&` folded onto `;` first: a two-character separator is not a `split`
    // pattern, and the two mean the same thing to this rule.
    let chained = command.replace("&&", ";");
    let segments: Vec<&str> = chained
        .split(';')
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect();
    let segment = segments
        .iter()
        .copied()
        .map(without_assignments)
        .find(|seg| !(seg.is_empty() || seg.starts_with("cd ") || seg.starts_with("cd\t")))
        // Nothing but `cd`s and assignments. The first segment, as written, is
        // what ran, and it gets its own group
        // rather than none: a stored command has had its whitespace collapsed
        // (`sanitize_capped`), so a multi-line `cd …\n<command>` reaches here
        // as one segment with no separator to split on, and answering `None`
        // would drop ~3% of real Bash failures out of `by_command` silently.
        .unwrap_or(*segments.first()?);
    let head = segment
        .split(['|', '<', '>'])
        .next()
        .unwrap_or(segment)
        .to_lowercase();
    let mut words = head.split_whitespace();
    let first = words.next()?;
    if COMMAND_MULTIPLEXERS.contains(&first)
        && let Some(second) = words.next()
    {
        return Some(format!("{first} {second}"));
    }
    Some(first.to_string())
}

/// How many `by_message` groups the view returns.
///
/// A bound, not a policy — [`DENIAL_PREFIX_LIMIT`]'s job. Signatures have a
/// long tail by construction (the author's own corpus yields ~860 distinct
/// ones over 2,118 failures, most seen once), and a recurring cause is by
/// definition near the top; `total.errors` still counts every failure.
const MESSAGE_GROUP_LIMIT: usize = 20;

/// Where the *shell* said something, as opposed to what it said. Stripped so
/// `(eval):1: no matches found: …` and `zsh: no matches found: …` are one
/// signature rather than two.
const SHELL_LOCATIONS: &[&str] = &["(eval):", "zsh:", "bash: line ", "sh: line "];

/// The normalized failure signature of a tool's output — what `by_message`
/// groups on, and the only reason a failure message is worth storing at all.
///
/// Computed at **ingest**, off the full result text, and not derivable from
/// the stored `excerpt`: `sanitize_capped` collapses newlines, so by the time
/// text reaches that column the line structure this rule reads is gone and
/// the whole of a stack trace has been concatenated onto its first line.
/// Frozen once written, like every other derived `cc_*` column — changing the
/// rule means `cc sync --rebuild`.
///
/// The rule, in order:
///
/// * if the **last non-blank line** is a Naru error envelope
///   (`{"error":{"code":…`), take it: in a compound command the earlier
///   commands' stdout comes first and would be signed instead of the cause.
///   Otherwise, for a Python traceback, take its
///   [exception line](traceback_exception): the header is the same for every
///   cause. Otherwise take the **first meaningful line** — the first non-blank one that is not
///   a bare `Exit code <n>` header, which is what Claude Code puts on line 1
///   of every failed `Bash` result and which says nothing about the cause, nor
///   a line that is only volatile tokens when a later line is worded. A
///   body that is *only* that header signs as it, rather than as nothing;
/// * strip a [shell location](SHELL_LOCATIONS) prefix;
/// * mask every volatile token — anything holding a path separator, a glob
///   character or a long hex run becomes `<arg>`, and runs of them collapse to
///   one — then mask digit runs to `N`;
/// * `sanitize_capped`, the same 200-character policy every stored
///   transcript-derived string gets.
///
/// It errs toward **under-merging**: two causes wrongly merged is a wrong
/// answer, while one cause split across two adjacent rows is merely a less
/// useful one. So only tokens that are visibly per-invocation are masked, and
/// the words of the message are left alone.
///
/// Beyond the traceback case, it deliberately does not scan the interior
/// lines. A
/// failure whose output *mentions* a recurring complaint further down —
/// a 28-minute timeout whose stderr also holds four glob complaints — signs
/// as the timeout, because that is what went wrong. Signing an error under
/// every line it contains was measured and rejected: it fills the ranking
/// with the interior lines of Python tracebacks.
pub fn failure_signature(text: &str) -> Option<String> {
    let line = trailing_envelope(text)
        .or_else(|| traceback_exception(text))
        .or_else(|| first_meaningful_line(text))?;
    let mut out: Vec<String> = Vec::new();
    for token in strip_shell_location(line).split_whitespace() {
        let masked = if is_volatile(token) {
            "<arg>".to_string()
        } else {
            mask_digits(token)
        };
        // A path followed by a glob followed by another path says nothing
        // more than one `<arg>` does.
        if masked == "<arg>" && out.last().map(String::as_str) == Some("<arg>") {
            continue;
        }
        out.push(masked);
    }
    sanitize_capped(&out.join(" "))
}

/// The last non-blank line, if it is the Naru CLI's error envelope.
fn trailing_envelope(text: &str) -> Option<&str> {
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    last.starts_with(r#"{"error":{"code":"#).then_some(last)
}

/// The exception line of a Python traceback that opens the output: the first
/// non-indented line after its `File "` frames. `None` without a frame right
/// under the header, or when the output stops before the exception.
fn traceback_exception(text: &str) -> Option<&str> {
    let mut lines = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .skip_while(|l| is_exit_code_line(l.trim()));
    if lines.next()?.trim() != "Traceback (most recent call last):" {
        return None;
    }
    let frame = lines.next()?;
    if !(frame.starts_with(char::is_whitespace) && frame.trim_start().starts_with("File \"")) {
        return None;
    }
    lines
        .find(|l| !l.starts_with(char::is_whitespace))
        .map(str::trim)
}

/// The first line worth signing: non-blank, not the bare `Exit code <n>`
/// header, and not a line that is only volatile tokens (it would mask to a
/// bare `<arg>`, which names no cause, so a later line that says something
/// wins). A body made of nothing else falls back to the first non-blank line
/// (the `Exit code <n>` header), since "it exited 2 and said nothing" is a real
/// and recognisable failure.
fn first_meaningful_line(text: &str) -> Option<&str> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let meaningful = || lines.iter().copied().filter(|l| !is_exit_code_line(l));
    meaningful()
        .find(|l| !is_only_volatile(l))
        .or_else(|| meaningful().next())
        .or_else(|| lines.first().copied())
}

/// A line whose every token is volatile, so it signs as `<arg>` alone.
fn is_only_volatile(line: &str) -> bool {
    let mut tokens = strip_shell_location(line).split_whitespace().peekable();
    tokens.peek().is_some() && tokens.all(is_volatile)
}

/// `Exit code 137` and nothing else.
fn is_exit_code_line(line: &str) -> bool {
    line.strip_prefix("Exit code ")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn strip_shell_location(line: &str) -> &str {
    for prefix in SHELL_LOCATIONS {
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            if let Some(tail) = rest[digits..].strip_prefix(':') {
                return tail.trim_start();
            }
        } else if prefix.ends_with(':') {
            // `zsh: no matches found: …` — the prefix carried its own colon.
            return rest.trim_start();
        }
    }
    line
}

/// A token that is per-invocation rather than part of the message: a path, a
/// glob, or a long hex run (a sha, a uuid, an address).
fn is_volatile(token: &str) -> bool {
    if token.contains('/') || token.contains('\\') || token.contains('*') || token.contains('?') {
        return true;
    }
    let mut hex = 0usize;
    for c in token.chars() {
        hex = if c.is_ascii_hexdigit() { hex + 1 } else { 0 };
        if hex >= 8 {
            return true;
        }
    }
    false
}

/// Every run of digits in `token` collapsed to a single `N`, so a line number,
/// a byte count and a duration stop being part of the identity.
fn mask_digits(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    let mut in_digits = false;
    for c in token.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('N');
                in_digits = true;
            }
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    out
}

/// Text prefixes that mark a `user` line as machinery rather than a human
/// turn. **The pre-`origin` fallback only**: Claude Code ≥ v2.1.187 stamps
/// every user line with an `origin` block, which is authoritative and skips
/// this list entirely. Older transcripts have nothing but the text to go on,
/// and these are the shapes observed carrying injected content — command
/// echoes, local command output, caveat banners, interrupt markers, image
/// stubs, notifications, hook feedback, skill preambles and cross-session
/// messages.
const NON_HUMAN_PREFIXES: &[&str] = &[
    "<command-message>",
    "<local-command-stdout>",
    "<local-command-caveat>",
    "Caveat: The messages below were generated",
    "<system-reminder>",
    // Both the bare marker and the `… for tool use]` variant, so the entry
    // deliberately stops before the closing bracket.
    "[Request interrupted by user",
    // Ctrl-B bash mode writes the command the user typed AND its output back
    // as `user` lines. The command is human input and is kept; its captured
    // output is not. (Found by ingesting the real corpus: 4 rows in 2,312.)
    "<bash-stdout>",
    "<bash-stderr>",
    "[Image:",
    "[SYSTEM NOTIFICATION",
    "Stop hook feedback:",
    "Base directory for this skill:",
    "<teammate-message",
    "Another Claude session sent a message:",
];

/// The preview of a real human turn, or `None` for every other `user` line.
///
/// Claude Code writes far more `user` lines than the user ever typed: tool
/// results ride back in on one, so do hook output, injected skill bodies,
/// system reminders and image stubs, and a subagent's task prompt is a `user`
/// line on a sidechain. This is the single place that decides which of them a
/// human actually authored — pure, so the decision is unit-testable against a
/// synthetic line rather than only through a whole `sync`.
///
/// Two things are worth spelling out:
///
/// * **Slash commands count.** A `/execute-todo 774` turn is what the user
///   typed, even though Claude Code rewrites it into a command envelope before
///   the model sees it; the envelope is unwrapped back to `name args`. In
///   skill-driven use, free-typed turns are ~1% of user lines and whole
///   sessions have none, so dropping these would leave the feature showing
///   almost nothing.
/// * **`origin.type` is the authority, `promptSource` is not** —
///   `claude-desktop` human turns carry `promptSource: "sdk"`. Lines predating
///   `origin` fall back to [`NON_HUMAN_PREFIXES`].
///
/// The result is sanitized and capped by the shared [`sanitize_capped`], the
/// same policy every other transcript-derived string mesa stores goes through:
/// what lands in the db is a bounded preview, never the prompt body.
fn human_prompt(line: &RawLine) -> Option<String> {
    sanitize_capped(&human_prompt_raw(line, true)?)
}

/// The same human turn, **uncapped and unsanitized** — the body
/// [`node_text`] returns for a `prompt:` node. Split out rather than
/// duplicated so the two can never disagree about which `user` lines count as
/// a human turn at all; the only difference between them is the cap.
///
/// `skip_sidechain` is [`chat_turns`]' own flag reaching the one other place
/// that drops a sidechain line (mesa task 1278). It is `true` everywhere but
/// the subagent reader, whose transcript's opening `user` line is the task
/// its parent handed it — not a human's typing, but the only turn in that
/// file saying what the run was *for*, and the one [`subagent_chat`]'s pane
/// labels `<parent> → <subagent>`. Every other rule below still applies to
/// it: an `isMeta` injection, a tool-result carrier and a non-human prefix
/// are no more a turn in a subagent's file than in a session's.
fn human_prompt_raw(line: &RawLine, skip_sidechain: bool) -> Option<String> {
    if line.kind.as_deref() != Some("user") {
        return None;
    }
    if line.is_meta == Some(true) {
        return None;
    }
    // A sidechain user line is a *subagent's task prompt*, already carried by
    // the agent node's `description`. Main thread only — except for the
    // reader of that subagent's own transcript, where it is the opening turn.
    if skip_sidechain && line.is_sidechain == Some(true) {
        return None;
    }
    if line.tool_use_result.is_some() {
        return None;
    }

    let content = line.message.as_ref()?.content.as_ref()?;
    let text = match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(blocks) => {
            // ~794 tool-result carriers in the real corpus lack
            // `toolUseResult`, so the guard above is not enough on its own:
            // one `tool_result` block condemns the whole line.
            if blocks
                .iter()
                .any(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
            {
                return None;
            }
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .filter(|t| !t.trim_start().starts_with("<system-reminder>"))
                .collect::<Vec<_>>()
                .join(" ")
        }
        _ => return None,
    };

    if let Some(cmd) = slash_command(&text) {
        return Some(cmd);
    }
    let accepted = match line.origin.as_ref() {
        Some(o) => o.says() == Some("human"),
        None => {
            let trimmed = text.trim_start();
            !NON_HUMAN_PREFIXES.iter().any(|p| trimmed.starts_with(p))
        }
    };
    if !accepted {
        return None;
    }
    if text.is_empty() { None } else { Some(text) }
}

/// The `/name args` a `<command-name>` envelope stands for, or `None` when the
/// text is not one. Claude Code rewrites a typed slash command into this
/// envelope, so reconstructing it is what keeps a skill-driven session's human
/// turns visible at all.
fn slash_command(text: &str) -> Option<String> {
    let name = tagged(text, "command-name")?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    match tagged(text, "command-args").map(|a| a.trim().to_string()) {
        Some(args) if !args.is_empty() => Some(format!("{name} {args}")),
        _ => Some(name.to_string()),
    }
}

/// The body of the first `<tag>…</tag>` pair in `text`.
fn tagged<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = text.find(&open)? + open.len();
    let rest = &text[start..];
    let end = rest.find(&format!("</{tag}>"))?;
    Some(&rest[..end])
}

#[derive(Deserialize, Default)]
struct RawUsage {
    #[serde(default)]
    input_tokens: i64,
    #[serde(default)]
    output_tokens: i64,
    #[serde(default)]
    cache_read_input_tokens: i64,
    #[serde(default)]
    cache_creation_input_tokens: i64,
    /// The TTL split of `cache_creation_input_tokens`; absent on older
    /// transcripts, which then price every write at the 5-minute rate.
    #[serde(default)]
    cache_creation: Option<RawCacheCreation>,
    /// A `server_tool_use` call to a tool that itself runs its own model turn
    /// (currently only `advisor`) records that turn's real usage here rather
    /// than in the top-level fields above, which stay small (wrapper
    /// overhead only). Each entry's own `type` tags what kind of turn it was
    /// (`"advisor_message"` for advisor); only those are read.
    #[serde(default)]
    iterations: Vec<RawIteration>,
}

#[derive(Deserialize, Default)]
struct RawIteration {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    input_tokens: i64,
    #[serde(default)]
    output_tokens: i64,
    #[serde(default)]
    cache_read_input_tokens: i64,
    #[serde(default)]
    cache_creation_input_tokens: i64,
    #[serde(default)]
    cache_creation: Option<RawCacheCreation>,
}

/// `usage.cache_creation`: the cache-write tokens by TTL. Only the 1-hour
/// count is read; the rest of the total is the 5-minute writes.
#[derive(Deserialize, Default, Clone, Copy)]
struct RawCacheCreation {
    #[serde(default)]
    ephemeral_1h_input_tokens: i64,
}

impl RawUsage {
    /// The 1-hour part of the cache writes, `None` when the split is absent.
    fn cache_creation_1h(&self) -> Option<i64> {
        self.cache_creation.map(|c| c.ephemeral_1h_input_tokens)
    }
}

impl RawIteration {
    /// As [`RawUsage::cache_creation_1h`], for an advisor turn.
    fn cache_creation_1h(&self) -> Option<i64> {
        self.cache_creation.map(|c| c.ephemeral_1h_input_tokens)
    }
}

// ---- pricing (USD per 1M tokens) ----
//
// The table lives in `~/.mesa/config.json` over the built-in defaults
// (`core::config::PriceTable`, mesa task 692), matched on a model-family
// prefix. It is loaded ONCE per request and threaded down: these are
// per-message loops, so a per-row file read would be a real cost.

/// The failure view for `window` — `mesa cc errors`.
///
/// Db-backed like [`collect`] rather than a live transcript read like
/// [`live`]: the question is what has been going wrong *over a window*, and a
/// transcript Claude Code has since deleted still counts.
///
/// `cli_only` (`mesa cc errors --cli`, mesa task 1513) keeps only the failures
/// of `Bash` calls whose command invokes `naru`/`mesa` ([`invokes_naru`]).
pub fn errors(
    store: &Store,
    window: &str,
    session: Option<&str>,
    cli_only: bool,
) -> Result<CcErrors> {
    errors_inner(store, window, None, session, cli_only)
}

/// [`errors`] with a caller-supplied cutoff, for the reason [`collect_since`]
/// has one: a subscription window's start comes from the live usage endpoint,
/// not the clock.
pub fn errors_since(
    store: &Store,
    window: &str,
    since: i64,
    session: Option<&str>,
    cli_only: bool,
) -> Result<CcErrors> {
    errors_inner(store, window, Some(since), session, cli_only)
}

/// Whether any command segment of a shell line starts with `naru` or `mesa`
/// (bare or as a path ending in them), after leading `VAR=value` words and the
/// wrappers `sudo`, `time`, `env`, `timeout <n>`, `nohup` and `xargs`.
/// Quoted spans are blanked first, so `git commit -m "fix; naru x"` and
/// `grep 'a|mesa' .` do not match. Segments split on `;`, `&`, `|`, newlines,
/// and `(`/`{`/backtick openers.
pub fn invokes_naru(command: &str) -> bool {
    let mut bare = String::with_capacity(command.len());
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None => bare.push(c),
        }
    }
    bare.split([';', '&', '|', '\n', '(', '{', '`']).any(|seg| {
        let mut words = seg.split_whitespace().peekable();
        while let Some(w) = words.next() {
            match w {
                "sudo" | "time" | "env" | "nohup" | "xargs" => continue,
                "timeout" => {
                    // `timeout [-flags] <duration> cmd`
                    while words.next_if(|w| w.starts_with('-')).is_some() {}
                    words.next();
                    continue;
                }
                _ if w.contains('=') && !w.starts_with('/') => continue,
                _ if w.starts_with('-') => continue,
                _ => {
                    let base = w.rsplit('/').next().unwrap_or("");
                    return base == "naru" || base == "mesa";
                }
            }
        }
        false
    })
}

fn errors_inner(
    store: &Store,
    window: &str,
    since: Option<i64>,
    session: Option<&str>,
    cli_only: bool,
) -> Result<CcErrors> {
    let now = now_unix();
    if since.is_none() {
        reject_usage_window(window)?;
    }
    let cutoff = since.or_else(|| window_cutoff(window, now));

    let mut rows = store.cc_read_tool_errors(cutoff, session)?;
    if cli_only {
        rows.retain(|r| {
            r.name.as_deref() == Some("Bash") && r.target.as_deref().is_some_and(invokes_naru)
        });
    }
    let mut total = CcErrorTotals {
        errors: 0,
        sidechain: 0,
        top_level: 0,
        denials: 0,
    };
    // `(errors, sidechain, sessions)` per group; `top_level` is the
    // difference of the first two, so the three counts can never disagree.
    // The sessions are a `BTreeSet` capped on insert, the denial accumulator's
    // own rule below: sorted for free, and the cap is a bound rather than a
    // ranking.
    type GroupAcc = (i64, i64, BTreeSet<String>);
    let mut by_tool: HashMap<String, GroupAcc> = HashMap::new();
    let mut by_command: HashMap<String, GroupAcc> = HashMap::new();
    // Per command, how often each signature came back — `said`'s ranking.
    let mut command_said: HashMap<String, HashMap<String, i64>> = HashMap::new();
    let mut by_message: HashMap<String, GroupAcc> = HashMap::new();
    // Keyed on `(kind, reason)` and on neither the command nor the tool: one
    // rule refusing the same thing repeatedly is the news this view exists to
    // carry, and both of those vary underneath it — a hook fires from
    // different containing command lines, a classifier verdict blocks four
    // different tools. Each is collected alongside instead, deduped and
    // ordered by its `BTreeSet` — and, since mesa task 1255, the sessions it
    // was refused in.
    type DenialAcc = (i64, BTreeSet<String>, BTreeSet<String>, BTreeSet<String>);
    let mut denials: HashMap<(CcDenialKind, String), DenialAcc> = HashMap::new();

    for r in &rows {
        total.errors += 1;
        if r.sidechain {
            total.sidechain += 1;
        } else {
            total.top_level += 1;
        }
        // An error whose `tool_use` line has not been ingested is counted, not
        // dropped: the two rows come off two transcript lines a batch
        // boundary can fall between, and a silently missing failure is worse
        // than an unattributed one.
        let name = r.name.clone().unwrap_or_else(|| "unknown".to_string());
        let is_bash = name == "Bash";
        let e = by_tool.entry(name).or_default();
        e.0 += 1;
        e.1 += i64::from(r.sidechain);
        note_session(&mut e.2, &r.session_id);

        // `target` for a `Bash` call *is* its command — `tool_target` lifts
        // `input.command` — so the prefixes are derived at read time and no
        // command of mesa's own is stored a second time.
        let prefix = if is_bash {
            r.target.as_deref().and_then(command_prefix)
        } else {
            None
        };
        if let Some(prefix) = prefix.clone() {
            if let Some(signature) = r.signature.clone() {
                *command_said
                    .entry(prefix.clone())
                    .or_default()
                    .entry(signature)
                    .or_default() += 1;
            }
            let e = by_command.entry(prefix).or_default();
            e.0 += 1;
            e.1 += i64::from(r.sidechain);
            note_session(&mut e.2, &r.session_id);
        }
        if let Some(signature) = r.signature.clone() {
            let e = by_message.entry(signature).or_default();
            e.0 += 1;
            e.1 += i64::from(r.sidechain);
            note_session(&mut e.2, &r.session_id);
        }
        if let Some(kind) = r.denial_kind.as_deref().map(denial_kind_from) {
            total.denials += 1;
            let reason = r.denial_reason.clone().unwrap_or_default();
            let d = denials.entry((kind, reason)).or_default();
            d.0 += 1;
            note_session(&mut d.3, &r.session_id);
            // What the message named, else what the call ran. A refusal that
            // spelled its command into its prose, and every classifier
            // verdict, still has a real call behind it.
            if let Some(prefix) = r
                .denial_command
                .as_deref()
                .and_then(command_prefix)
                .or(prefix)
                && d.1.len() < DENIAL_PREFIX_LIMIT
            {
                d.1.insert(prefix);
            }
            if let Some(tool) = r.denial_tool.clone().or_else(|| r.name.clone())
                && d.2.len() < DENIAL_PREFIX_LIMIT
            {
                d.2.insert(tool);
            }
        }
    }

    let mut by_tool: Vec<CcErrorToolStat> = by_tool
        .into_iter()
        .map(|(name, (errors, sidechain, sessions))| CcErrorToolStat {
            name,
            errors,
            sidechain,
            top_level: errors - sidechain,
            sessions: sessions.into_iter().collect(),
        })
        .collect();
    // Most failures first, ties broken by name so the output is stable across
    // runs — a `HashMap` has no order of its own.
    by_tool.sort_by(|a, b| b.errors.cmp(&a.errors).then_with(|| a.name.cmp(&b.name)));

    let mut by_command: Vec<CcErrorCommandStat> = by_command
        .into_iter()
        .map(|(prefix, (errors, sidechain, sessions))| {
            let mut said: Vec<(String, i64)> = command_said
                .remove(&prefix)
                .unwrap_or_default()
                .into_iter()
                .collect();
            said.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            said.truncate(COMMAND_SAID_LIMIT);
            CcErrorCommandStat {
                prefix,
                errors,
                sidechain,
                top_level: errors - sidechain,
                sessions: sessions.into_iter().collect(),
                said: said.into_iter().map(|(s, _)| s).collect(),
            }
        })
        .collect();
    by_command.sort_by(|a, b| {
        b.errors
            .cmp(&a.errors)
            .then_with(|| a.prefix.cmp(&b.prefix))
    });

    let mut by_message: Vec<CcErrorMessageStat> = by_message
        .into_iter()
        .map(
            |(signature, (errors, sidechain, sessions))| CcErrorMessageStat {
                signature,
                errors,
                sidechain,
                top_level: errors - sidechain,
                sessions: sessions.into_iter().collect(),
            },
        )
        .collect();
    by_message.sort_by(|a, b| {
        b.errors
            .cmp(&a.errors)
            .then_with(|| a.signature.cmp(&b.signature))
    });
    // Unlike the two groupings above, this one has a long tail by
    // construction — most signatures are seen once — so it is the only one
    // that is cut. A recurring cause is near the top by definition.
    by_message.truncate(MESSAGE_GROUP_LIMIT);

    let mut denials: Vec<CcErrorDenial> = denials
        .into_iter()
        .map(
            |((kind, reason), (count, prefixes, tools, sessions))| CcErrorDenial {
                kind,
                reason,
                command_prefixes: prefixes.into_iter().collect(),
                tools: tools.into_iter().collect(),
                sessions: sessions.into_iter().collect(),
                count,
            },
        )
        .collect();
    denials.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.reason.cmp(&b.reason))
    });

    Ok(CcErrors {
        generated_at_unix: now,
        window: window.to_string(),
        since: cutoff.map(fmt_date),
        session: session.map(str::to_string),
        total,
        by_tool,
        by_command,
        by_message,
        denials,
    })
}

/// The merged price table, or the store's error type — a config file that
/// exists but can't be read is surfaced, never silently priced at the
/// built-ins (`docs/config.md`).
fn load_prices() -> Result<PriceTable> {
    PriceTable::load().map_err(|e| super::store::Error::Io(std::io::Error::other(e)))
}

fn estimate_cost(prices: &PriceTable, model: &str, u: &RawUsage) -> f64 {
    prices.for_model(model).cost(
        u.input_tokens,
        u.output_tokens,
        u.cache_read_input_tokens,
        u.cache_creation_input_tokens,
        u.cache_creation_1h(),
    )
}

/// The cost of one stored message row — the db-side twin of [`estimate_cost`],
/// shared by the two per-session rollups so the formula exists once.
fn row_cost(prices: &PriceTable, m: &CcMessageRow) -> f64 {
    // A headless ledger row stores the cost Claude reported; it is authoritative.
    if let Some(c) = m.cost_micro_usd {
        return c as f64 / 1e6;
    }
    prices.for_model(&m.model).cost(
        m.input_tokens,
        m.output_tokens,
        m.cache_read_tokens,
        m.cache_creation_tokens,
        m.cache_creation_1h_tokens,
    )
}

// ---- accumulators ----

#[derive(Default)]
struct Tok {
    input: i64,
    output: i64,
    cache_read: i64,
    cache_creation: i64,
}

impl Tok {
    fn add(&mut self, u: &RawUsage) {
        self.input += u.input_tokens;
        self.output += u.output_tokens;
        self.cache_read += u.cache_read_input_tokens;
        self.cache_creation += u.cache_creation_input_tokens;
    }
    fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_creation
    }
    fn to_cc(&self) -> CcTokens {
        CcTokens {
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_creation: self.cache_creation,
        }
    }
}

#[derive(Default)]
struct SessionAcc {
    has_ts: bool,
    start_ts: i64,
    end_ts: i64,
    start_str: String,
    end_str: String,
    models: BTreeSet<String>,
    messages: i64,
    tokens: Tok,
    cost: f64,
    cwd: Option<String>,
    git_branch: Option<String>,
    entrypoint: Option<String>,
    main_agent: Option<String>,
    sidechain: bool,
    /// A ledger-only headless session: headless entrypoint and no transcript
    /// message. A session with transcript messages is counted from them.
    headless: bool,
}

#[derive(Default)]
struct DayAcc {
    sessions: HashSet<String>,
    messages: i64,
    tokens: Tok,
    cost: f64,
    headless_cost: f64,
}

/// Generic "rolled up by some key" bucket (models, skills, agents).
#[derive(Default)]
struct GroupAcc {
    messages: i64,
    sessions: HashSet<String>,
    tokens: Tok,
    cost: f64,
}

#[derive(Default)]
struct ProjAcc {
    path: String,
    sessions: HashSet<String>,
    messages: i64,
    tokens: Tok,
    cost: f64,
}

/// Per-`(name, caller)` tool-call bucket.
#[derive(Default)]
struct ToolAcc {
    calls: i64,
    sessions: HashSet<String>,
}

#[derive(Default)]
struct Agg {
    sessions: HashMap<String, SessionAcc>,
    days: BTreeMap<String, DayAcc>,
    models: HashMap<String, GroupAcc>,
    skills: HashMap<String, GroupAcc>,
    agents: HashMap<String, GroupAcc>,
    projects: HashMap<String, ProjAcc>,
    tools: HashMap<(String, Option<String>), ToolAcc>,
    /// In-window tool calls per session (for the session rows).
    session_tool_calls: HashMap<String, i64>,
    /// Subagent runs per session (all-time — runs carry no timestamp).
    agent_runs: HashMap<String, i64>,
}

/// Cap the *web/API* dashboard applies to its session rows (newest first);
/// `overview.sessions` still reports the true total. The CLI `cc sessions`
/// command returns the full list (see `collect`), so this lives at the API
/// boundary, not in `collect`.
pub const MAX_SESSION_ROWS: usize = 250;

/// Default recency window (minutes) for [`live`] when a caller doesn't specify.
pub const DEFAULT_LIVE_MINUTES: i64 = 15;
/// Upper bound on the live window, so an over-large `minutes` can't blow up the
/// per-session spark vectors (one bucket per minute).
pub const MAX_LIVE_MINUTES: i64 = 1440;
/// Within this gap since its newest event, a live session is "active" (working);
/// beyond it the session is merely "idle" but still live.
pub(crate) const ACTIVE_SECS: i64 = 90;
/// Width of one `spark` bucket — one bar per minute.
const LIVE_BUCKET_SECS: i64 = 60;

/// Build the dashboard for `window` (`7d`/`30d`/`90d`/`all`/`<n>d`) from the
/// **persisted** `cc_*` rows — no transcript file is opened, so history
/// survives Claude Code deleting its transcripts, and nothing can be counted
/// twice against live files. Callers must run [`sync`] first to fold new
/// transcript lines in. Returns **all** session rows (newest first); callers
/// that need a bounded payload cap `sessions` themselves ([`MAX_SESSION_ROWS`]).
pub fn collect(store: &Store, window: &str) -> Result<CcDashboard> {
    collect_inner(store, window, None, None)
}

/// [`collect`] with the cutoff supplied by the caller instead of derived from
/// the clock — the one case mesa cannot derive: a [`USAGE_WINDOWS`] token,
/// whose start is the live usage endpoint's `resets_at` minus the window's
/// length ([`usage_window_start`]). The fetch and its cache stay with the
/// caller, so this module still reads nothing but the db.
pub fn collect_since(store: &Store, window: &str, since: i64) -> Result<CcDashboard> {
    collect_inner(store, window, None, Some(since))
}

/// Project-scoped variant of [`collect`]: aggregation is restricted to
/// sessions whose `cc_sessions.cwd` **exactly equals** one of `paths`. The
/// equality is per path and total — a session in a subdirectory of one of
/// them does not match, because a cwd is a session's whole identity here and
/// a prefix rule would sweep in every sibling project nested under a shared
/// parent folder.
///
/// `paths` is the project's current `local_path` *and* its `previous_paths`
/// (task 1262), so a project whose folder moved keeps the sessions it ran
/// before the move. An **empty** slice (a project with no `local_path` and no
/// history) returns a zero-valued dashboard directly, rather than falling
/// through to `collect_inner(store, window, None)` — that `None` means
/// "unfiltered" there and would silently return the *global* dashboard
/// instead.
pub fn collect_for_project(store: &Store, window: &str, paths: &[&str]) -> Result<CcDashboard> {
    // Same rule `collect_inner` enforces, applied before the zero-state
    // shortcut can hand back a 30-day cutoff wearing a `cc-5h` label.
    reject_usage_window(window)?;
    if paths.is_empty() {
        return Ok(empty_dashboard(window, None));
    }
    collect_inner(store, window, Some(paths), None)
}

/// [`collect_for_project`] with a caller-supplied cutoff, for the same reason
/// [`collect_since`] has one.
pub fn collect_for_project_since(
    store: &Store,
    window: &str,
    since: i64,
    paths: &[&str],
) -> Result<CcDashboard> {
    if paths.is_empty() {
        return Ok(empty_dashboard(window, Some(since)));
    }
    collect_inner(store, window, Some(paths), Some(since))
}

/// Zero-valued dashboard for `window`, built by running the same cutoff/now
/// computation `collect` uses over an empty [`Agg`] — guarantees the
/// zero-state has exactly the same shape (overview zeros, empty vecs, correct
/// `window`/`since`/`generated_at_unix`) as a real dashboard that happens to
/// match nothing, with no hand-maintained "empty CcDashboard" literal to
/// drift out of sync.
fn empty_dashboard(window: &str, since: Option<i64>) -> CcDashboard {
    let now = now_unix();
    Agg::default().finish(window, since.or_else(|| window_cutoff(window, now)), now)
}

/// Shared body of [`collect`] and [`collect_for_project`]. `cwd_filter: None`
/// is unfiltered (the global dashboard); `Some(paths)` restricts every
/// aggregation loop to sessions whose `cwd` exactly equals one of `paths`.
fn collect_inner(
    store: &Store,
    window: &str,
    cwd_filter: Option<&[&str]>,
    since: Option<i64>,
) -> Result<CcDashboard> {
    let prices = load_prices()?;
    let now = now_unix();
    // A subscription window has no clock-derived cutoff: it starts when the
    // live usage endpoint says the open window started. Reaching here without
    // one would silently serve the 30-day fallback under a `cc-5h` label, so
    // it is an error rather than a quiet substitution.
    if since.is_none() {
        reject_usage_window(window)?;
    }
    let cutoff = since.or_else(|| window_cutoff(window, now));

    let mut agg = Agg::default();

    // Sessions first: they carry the span and the metadata (cwd/branch/…)
    // every other rollup keys off. A session is in-window iff its span reaches
    // the cutoff (`end_ts >= cutoff` — an in-window message implies this).
    // The filter guard here is also how the allow-list forms for the loops
    // below: a filtered-out session's id is simply never inserted into
    // `agg.sessions`, so the messages/tool_calls loops can key off its
    // presence there instead of maintaining a separate set.
    //
    // Messages are read first: a session with any transcript message (a uuid
    // that is not a ledger `headless:` one) is counted from the transcript, so
    // its ledger rows are skipped below and it is not a headless session.
    let messages = store.cc_read_messages(cutoff)?;
    let transcript_sessions: HashSet<String> = messages
        .iter()
        .filter(|m| !m.uuid.starts_with("headless:"))
        .map(|m| m.session_id.clone())
        .collect();
    // Ledger sessions have no cwd; the source label (`headless:<source>` in
    // git_branch) names a project, whose local_path they are attributed to.
    let mut source_paths: HashMap<String, String> = HashMap::new();
    // Manual assignments (task 2890): each project resolves to its local_path,
    // which then stands in for the cwd — whole sessions replace `rec.cwd`, a
    // run replaces its own messages' cwd. A project with no path is ignored.
    let mut session_paths: HashMap<String, String> = HashMap::new();
    let mut run_paths: HashMap<(String, String), String> = HashMap::new();
    let assignments = store.cc_assignments(None)?;
    if !assignments.is_empty() {
        let project_paths: HashMap<i64, String> = store
            .list_projects_all()?
            .into_iter()
            .filter_map(|p| Some((p.id, p.local_path?)))
            .collect();
        for a in assignments {
            let Some(path) = project_paths.get(&a.project_id) else {
                continue;
            };
            if a.agent_id.is_empty() {
                session_paths.insert(a.session_id, path.clone());
            } else {
                run_paths.insert((a.session_id, a.agent_id), path.clone());
            }
        }
    }
    // Sessions kept only because an assigned run matches the project filter:
    // their rollups and span come from the matching messages alone.
    let mut run_only: HashSet<String> = HashSet::new();
    for mut rec in store.cc_read_sessions(cutoff)? {
        let ledger = rec.entrypoint.as_deref() == Some(HEADLESS_ENTRYPOINT);
        if ledger && rec.cwd.is_none() {
            let source = rec
                .git_branch
                .as_deref()
                .and_then(|b| b.strip_prefix("headless:"))
                .unwrap_or("")
                .to_string();
            let path = source_paths.entry(source).or_insert_with_key(|source| {
                // By project name first; failing that, the one project whose
                // local_path ends in the source (a source is usually a repo
                // folder name, a project name often is not). Two such
                // projects is ambiguous, so unresolved.
                store
                    .find_project_by_name(source)
                    .ok()
                    .and_then(|p| p.local_path)
                    .or_else(|| {
                        let mut hits =
                            store.list_projects_all().ok()?.into_iter().filter_map(|p| {
                                let path = p.local_path?;
                                let last = path.rsplit(['/', '\\']).find(|c| !c.is_empty())?;
                                last.eq_ignore_ascii_case(source).then(|| path.clone())
                            });
                        let first = hits.next()?;
                        hits.next().is_none().then_some(first)
                    })
                    .unwrap_or_else(|| HEADLESS_ENTRYPOINT.to_string())
            });
            rec.cwd = Some(path.clone());
        }
        if let Some(path) = session_paths.get(&rec.session_id) {
            rec.cwd = Some(path.clone());
        }
        let mut via_run = false;
        if let Some(paths) = cwd_filter
            && !rec.cwd.as_deref().is_some_and(|cwd| paths.contains(&cwd))
        {
            via_run = run_paths
                .iter()
                .any(|((sid, _), p)| *sid == rec.session_id && paths.contains(&p.as_str()));
            if !via_run {
                continue;
            }
        }
        // Any assigned run under a project filter: some of the session's
        // messages are excluded or included on their own, so its span is the
        // included messages' too.
        via_run |= cwd_filter.is_some() && run_paths.keys().any(|(sid, _)| *sid == rec.session_id);
        if via_run {
            run_only.insert(rec.session_id.clone());
        }
        let headless = ledger && !transcript_sessions.contains(&rec.session_id);
        let s = agg.sessions.entry(rec.session_id).or_default();
        s.headless = headless;
        s.cwd = rec.cwd;
        s.git_branch = rec.git_branch;
        s.entrypoint = rec.entrypoint;
        s.main_agent = rec.main_agent;
        s.sidechain = rec.used_subagent;
        if via_run {
            // Span comes from the included messages (message loop below).
        } else if let (Some(start), Some(end)) = (rec.start_ts, rec.end_ts) {
            // Windowed duration = the stored span clamped to the window
            // (`max(start, cutoff) .. end`); `all` = the full span.
            let start = cutoff.map_or(start, |c| start.max(c));
            let end = end.max(start);
            s.has_ts = true;
            s.start_ts = start;
            s.end_ts = end;
            s.start_str = fmt_ts(start);
            s.end_str = fmt_ts(end);
        }
    }

    // One billed API response spans several transcript lines that repeat its
    // usage; rows arrive in a deterministic order (`ORDER BY ts, uuid`), so the
    // first line of a response contributes everything and its repeats nothing
    // — including the `messages` counts, which count responses, not lines.
    let mut seen: HashSet<String> = HashSet::new();
    let mut unpriced: BTreeSet<String> = BTreeSet::new();
    for m in messages {
        if m.uuid.starts_with("headless:") && transcript_sessions.contains(&m.session_id) {
            continue;
        }
        if !seen.insert(dedupe_key(&m).to_string()) {
            continue;
        }
        let usage = RawUsage {
            input_tokens: m.input_tokens,
            output_tokens: m.output_tokens,
            cache_read_input_tokens: m.cache_read_tokens,
            cache_creation_input_tokens: m.cache_creation_tokens,
            ..Default::default()
        };
        let cost = row_cost(&prices, &m);
        // The message's session is always present above (its ts bounds the
        // session span) unless the sessions loop filtered it out for cwd —
        // so a missing session here means either a corrupt db (unfiltered
        // path, not a real path today) or a filtered-out session
        // (project-scoped path). Either way, drop the whole message rather
        // than defaulting a blank session in, so a filtered-out session
        // never re-enters aggregation via the messages loop. Projects group
        // by the *session's* keep-first cwd.
        let Some(s) = agg.sessions.get_mut(&m.session_id) else {
            continue;
        };
        // A run assigned to a project carries that project's path instead of
        // the session's cwd.
        let cwd = match m.agent_id.as_ref() {
            Some(a) => run_paths
                .get(&(m.session_id.clone(), a.clone()))
                .cloned()
                .or_else(|| s.cwd.clone()),
            None => s.cwd.clone(),
        };
        if let Some(paths) = cwd_filter
            && !cwd.as_deref().is_some_and(|c| paths.contains(&c))
        {
            continue;
        }
        if run_only.contains(&m.session_id) {
            if s.has_ts {
                s.start_ts = s.start_ts.min(m.ts);
                s.end_ts = s.end_ts.max(m.ts);
            } else {
                s.has_ts = true;
                s.start_ts = m.ts;
                s.end_ts = m.ts;
            }
            s.start_str = fmt_ts(s.start_ts);
            s.end_str = fmt_ts(s.end_ts);
        }
        // A row with tokens but no price row and no reported cost counted
        // $0: name its model rather than under-report silently.
        let tokens =
            m.input_tokens + m.output_tokens + m.cache_read_tokens + m.cache_creation_tokens;
        if m.cost_micro_usd.is_none() && tokens > 0 && !prices.is_priced(&m.model) {
            unpriced.insert(m.model.clone());
        }
        s.models.insert(m.model.clone());
        s.messages += 1;
        s.tokens.add(&usage);
        s.cost += cost;
        let headless = s.headless;

        let d = agg.days.entry(fmt_date(m.ts)).or_default();
        d.sessions.insert(m.session_id.clone());
        d.messages += 1;
        d.tokens.add(&usage);
        d.cost += cost;
        if headless {
            d.headless_cost += cost;
        }

        let g = agg.models.entry(m.model).or_default();
        g.messages += 1;
        g.sessions.insert(m.session_id.clone());
        g.tokens.add(&usage);
        g.cost += cost;

        if let Some(skill) = m.skill {
            let g = agg.skills.entry(skill).or_default();
            g.messages += 1;
            g.sessions.insert(m.session_id.clone());
            g.tokens.add(&usage);
            g.cost += cost;
        }
        if let Some(agent) = m.agent {
            let g = agg.agents.entry(agent).or_default();
            g.messages += 1;
            g.sessions.insert(m.session_id.clone());
            g.tokens.add(&usage);
            g.cost += cost;
        }
        if let Some(cwd) = cwd {
            let p = agg.projects.entry(cwd.clone()).or_default();
            p.path = cwd;
            p.sessions.insert(m.session_id.clone());
            p.messages += 1;
            p.tokens.add(&usage);
            p.cost += cost;
        }
    }

    if cwd_filter.is_some() {
        // A session kept only through its runs with none in the window.
        agg.sessions
            .retain(|id, s| !run_only.contains(id) || s.messages > 0);
    }
    for t in store.cc_read_tool_calls(cutoff)? {
        if let Some(paths) = cwd_filter {
            let Some(s) = agg.sessions.get(&t.session_id) else {
                continue;
            };
            let cwd = t
                .agent_id
                .as_ref()
                .and_then(|a| run_paths.get(&(t.session_id.clone(), a.clone())))
                .map(String::as_str)
                .or(s.cwd.as_deref());
            if !cwd.is_some_and(|c| paths.contains(&c)) {
                continue;
            }
        }
        let g = agg.tools.entry((t.name, t.caller)).or_default();
        g.calls += 1;
        g.sessions.insert(t.session_id.clone());
        *agg.session_tool_calls.entry(t.session_id).or_default() += 1;
    }
    agg.agent_runs = store.cc_agent_run_counts()?;

    let mut dashboard = agg.finish(window, cutoff, now);
    dashboard.overview.unpriced_models = unpriced.into_iter().collect();
    apply_live_links(store, &mut dashboard.sessions)?;
    Ok(dashboard)
}

/// Fills in [`CcSessionRow::live_session_id`]/`live_board_count` on every row
/// that has one (mesa task 1448) — two small queries regardless of how many
/// sessions are in `sessions`, never one query per row.
fn apply_live_links(store: &Store, sessions: &mut [CcSessionRow]) -> Result<()> {
    let links = store.cc_live_session_links()?;
    if links.is_empty() {
        return Ok(());
    }
    let counts = store.live_board_counts()?;
    for row in sessions.iter_mut() {
        if let Some(&live_id) = links.get(&row.session_id) {
            row.live_session_id = Some(live_id);
            row.live_board_count = Some(*counts.get(&live_id).unwrap_or(&0));
        }
    }
    Ok(())
}

// ---- incremental ingest (transcripts → cc_* tables via Store) ----

/// What one [`sync`] run did. Serialized for the CLI (`mesa cc sync`, story
/// 250); never sent to the web UI, so deliberately not a ts-rs export.
#[derive(Debug, Default, Serialize)]
pub struct CcSyncReport {
    /// `.jsonl` files seen under the transcript root.
    pub files_scanned: i64,
    /// Files actually parsed (cursor miss, growth, or rewrite).
    pub files_ingested: i64,
    /// Distinct sessions touched by the ingested files.
    pub sessions: i64,
    /// Message rows actually inserted (conflict no-ops excluded).
    pub messages_added: i64,
    /// Tool-call rows actually inserted (conflict no-ops excluded).
    pub tool_calls_added: i64,
}

/// Incrementally ingest every transcript under [`projects_dir`] into the
/// `cc_*` tables. Never window-limited — windowing is read-time only.
///
/// Per file, against its `cc_files` cursor: no cursor → parse from byte 0;
/// mtime AND size both unchanged → skip without reading; size grew → resume
/// from `byte_offset` (transcripts are append-only); size shrank (rewrite /
/// rotation — abnormal) → re-parse from 0, safe because every row upserts on
/// a stable key. The cursor is purely an optimization: correctness comes from
/// the upsert keys, so a lost or stale cursor can only cost re-parsing, never
/// duplicates. Each file commits in its own transaction (batch + cursor
/// together), so a crash mid-sync loses at most "this file not yet ingested".
///
/// `rebuild` clears every `cc_files` cursor first (`Store::cc_clear_cursors`),
/// so this walk re-parses every transcript from byte 0 regardless of its
/// mtime/size. Safe to call any time — never truncates `cc_*` data — but it
/// is additive, not corrective: `cc_messages`/`cc_tool_calls` rows insert on
/// `DO NOTHING`, so a row that already exists keeps its stored values. A
/// `cc.rs` fix retroactively applies via rebuild only when it makes the
/// parser emit a row (a new stable key) it previously missed entirely — the
/// motivating case, mesa task 340's advisor-accounting fix. A fix that needs
/// to *change* an already-ingested row's values still needs that row deleted
/// by hand first.
pub fn sync(store: &mut Store, rebuild: bool) -> Result<CcSyncReport> {
    sync_via(store, rebuild)
}

/// [`sync`] for a store shared behind a mutex (the API's `AppState.store`):
/// the lock is taken only around each db step — the cursor snapshot, the
/// ledger fold, and one file's `cc_ingest_file` — and released between them,
/// so the directory walk, the `stat`s, the file reads and the parsing (the
/// slow, db-free part) never hold it. The worst single hold is therefore one
/// file's ingest transaction. Same rows as [`sync`]: every row upserts on a
/// stable key, so concurrent writers can only cost re-parsing.
pub fn sync_shared(store: &std::sync::Mutex<Store>, rebuild: bool) -> Result<CcSyncReport> {
    sync_via(store, rebuild)
}

/// How [`sync_via`] reaches the store: directly (`&mut Store`, held for the
/// whole run) or through a mutex locked per step.
trait SyncStore {
    fn with<R>(&mut self, f: impl FnOnce(&mut Store) -> R) -> R;
}

impl SyncStore for &mut Store {
    fn with<R>(&mut self, f: impl FnOnce(&mut Store) -> R) -> R {
        f(self)
    }
}

impl SyncStore for &std::sync::Mutex<Store> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Store) -> R) -> R {
        f(&mut self.lock().unwrap())
    }
}

fn sync_via(mut store: impl SyncStore, rebuild: bool) -> Result<CcSyncReport> {
    let mut report = CcSyncReport::default();
    let cursors = store.with(|s| -> Result<_> {
        if rebuild {
            s.cc_clear_cursors()?;
        }
        s.cc_cursors()
    })?;
    let mut sessions_touched: HashSet<String> = HashSet::new();
    // The headless usage ledger needs no transcript root, so it is folded in
    // before the early return below.
    store.with(|s| super::cc_ledger::ingest(s, &cursors, &mut report, &mut sessions_touched))?;
    let Some(root) = projects_dir() else {
        report.sessions = sessions_touched.len() as i64;
        return Ok(report);
    };
    for f in collect_files(&root) {
        report.files_scanned += 1;
        let path = f.to_string_lossy().to_string();
        let start = match (cursors.get(&path), file_mtime(&f), file_size(&f)) {
            (_, None, _) | (_, _, None) => continue, // vanished mid-walk
            (Some(c), Some(m), Some(s)) if c.mtime == m && c.size == s => continue, // unchanged
            (Some(c), _, Some(s)) if s >= c.size => c.byte_offset.max(0) as usize, // grew: resume
            _ => 0, // no cursor, or shrank: (re-)parse from the top
        };
        let Ok(bytes) = fs::read(&f) else { continue };
        let start = start.min(bytes.len());
        let (mut batch, consumed) = parse_batch(&bytes[start..]);
        apply_sidecar(&f, &mut batch);
        for s in &batch.sessions {
            sessions_touched.insert(s.session_id.clone());
        }
        // Cursor = the bytes we actually parsed (not a re-stat, which could
        // already include lines appended after our read).
        let cursor = CcFileCursor {
            mtime: file_mtime(&f).unwrap_or(0),
            size: bytes.len() as i64,
            byte_offset: (start + consumed) as i64,
        };
        let counts = store.with(|s| s.cc_ingest_file(&path, &cursor, &batch))?;
        report.files_ingested += 1;
        report.messages_added += counts.messages_added;
        report.tool_calls_added += counts.tool_calls_added;
    }
    report.sessions = sessions_touched.len() as i64;
    Ok(report)
}

/// Purge the persisted `cc_*` telemetry and re-ingest every transcript still
/// on disk — the *corrective* counterpart to `sync(store, true)`'s additive
/// re-walk. A rebuild can only add rows a parser previously missed; only a
/// purge can fix rows whose stored values are wrong (task 693: Claude Code
/// repeats one API response's `usage` across several transcript lines, so
/// pre-fix rows double-count cost and tokens).
///
/// Destructive of history: a session whose transcript file Claude Code has
/// since deleted cannot be re-read, so its rows are gone permanently. Shared
/// verbatim by `mesa cc reset` and `POST /api/cc/reset` so the two cannot
/// diverge; no read path may call it.
pub fn reset_and_sync(store: &mut Store) -> Result<CcSyncReport> {
    store.cc_reset()?;
    // Cursors went with the reset, so a plain sync already re-walks from 0.
    sync(store, false)
}

/// The `.meta.json` sidecar Claude Code writes beside each subagent
/// transcript: how the run was spawned. Not telemetry — none of it appears on
/// the transcript lines, so without this the `Task` call that started a
/// subagent and the subagent itself are two unrelated rows.
#[derive(Deserialize)]
struct RawSidecar {
    #[serde(rename = "toolUseId")]
    tool_use_id: Option<String>,
    description: Option<String>,
    #[serde(rename = "spawnDepth")]
    spawn_depth: Option<i64>,
    #[serde(rename = "parentAgentId")]
    parent_agent_id: Option<String>,
}

/// Fold `<transcript>.meta.json` into the batch's agent runs, when the file is
/// a subagent transcript that has one.
///
/// Applied to *every* run in the batch rather than matched by `agent_id`: a
/// subagent transcript is one run's transcript (its lines all carry the same
/// `agentId`), and the sidecar's own name encodes that same id, so there is
/// nothing to disambiguate. An ordinary session transcript has no sidecar and
/// no `agentId` lines, so this is a no-op there twice over.
///
/// Missing, unreadable, or unparseable sidecar → leave the fields `None`. The
/// spawn edge is an enrichment; a run without it still ingests and still shows
/// up in the graph (reparented onto the root).
fn apply_sidecar(transcript: &Path, batch: &mut CcFileBatch) {
    if batch.agent_runs.is_empty() {
        return;
    }
    let meta = transcript.with_extension("meta.json");
    let Ok(bytes) = fs::read(&meta) else { return };
    let Ok(raw) = serde_json::from_slice::<RawSidecar>(&bytes) else {
        return;
    };
    for r in &mut batch.agent_runs {
        if r.tool_use_id.is_none() {
            r.tool_use_id.clone_from(&raw.tool_use_id);
        }
        if r.description.is_none() {
            r.description.clone_from(&raw.description);
        }
        if r.spawn_depth.is_none() {
            r.spawn_depth = raw.spawn_depth;
        }
        if r.parent_agent_id.is_none() {
            r.parent_agent_id.clone_from(&raw.parent_agent_id);
        }
    }
}

/// Fold the complete (`\n`-terminated) lines of `bytes` into a [`CcFileBatch`],
/// returning it with the count of bytes consumed — the offset just past the
/// last complete line. A trailing partial line (a writer mid-append) is left
/// for the next sync.
fn parse_batch(bytes: &[u8]) -> (CcFileBatch, usize) {
    // BTreeMaps so the batch order is deterministic for a given input.
    let mut sessions: BTreeMap<String, CcSessionUpsert> = BTreeMap::new();
    let mut agent_runs: BTreeMap<(String, String), CcAgentRunUpsert> = BTreeMap::new();
    // Every `(sessionId, agentId)` pair whose lines are in this file — the
    // pointer back to the transcript. A BTreeSet, so it is deduped and
    // deterministic like the two maps above.
    let mut node_files: BTreeSet<(String, String)> = BTreeSet::new();
    let mut batch = CcFileBatch::default();
    // `agent-setting` lines carry no timestamp, so they cannot open a session
    // entry; they are applied to the sessions the file's other lines made.
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    let mut pos = 0usize;
    let mut consumed = 0usize;
    while let Some(nl) = bytes[pos..].iter().position(|&b| b == b'\n') {
        let line = &bytes[pos..pos + nl];
        pos += nl + 1;
        consumed = pos;
        if let Ok(line) = std::str::from_utf8(line) {
            fold_line(
                line,
                &mut sessions,
                &mut agent_runs,
                &mut node_files,
                &mut batch,
                &mut settings,
            );
        }
    }
    for (sid, agent) in settings {
        if let Some(s) = sessions.get_mut(&sid) {
            s.main_agent.get_or_insert(agent);
        }
    }
    batch.sessions = sessions.into_values().collect();
    batch.agent_runs = agent_runs.into_values().collect();
    batch.node_files = node_files
        .into_iter()
        .map(|(session_id, agent_id)| CcNodeFilePair {
            session_id,
            agent_id,
        })
        .collect();
    (batch, consumed)
}

/// Fold one transcript line into the per-file accumulators. Mirrors
/// `parse_file`'s rules: a line needs a session id + parseable timestamp to
/// count at all; every such line widens the session span and fills metadata
/// keep-first; only lines with an event `uuid` yield message/tool-call rows
/// (pinned in `.scratch/arch.md` — no synthetic keys for a *line* lacking its
/// own uuid). Parent-session linkage is the line's own `sessionId` (subagent
/// lines carry the parent's id), with `agentId` attributing the row to its
/// subagent run. One exception to "no synthetic keys": an advisor call's
/// nested `usage.iterations` turn has no uuid of its own (it isn't a
/// separate line), so its message row is keyed off the *real* parent uuid
/// plus a deterministic suffix — still idempotent, since re-ingesting the
/// same line always derives the same key.
fn fold_line(
    line: &str,
    sessions: &mut BTreeMap<String, CcSessionUpsert>,
    agent_runs: &mut BTreeMap<(String, String), CcAgentRunUpsert>,
    node_files: &mut BTreeSet<(String, String)>,
    batch: &mut CcFileBatch,
    settings: &mut BTreeMap<String, String>,
) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let raw: RawLine = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(_) => return,
    };
    if let (Some(sid), Some(agent)) = (raw.session_id.as_ref(), raw.agent_setting.as_ref()) {
        let agent = agent.trim();
        if !agent.is_empty() {
            settings
                .entry(sid.clone())
                .or_insert_with(|| agent.to_string());
        }
    }
    let (Some(sid), Some(ts_str)) = (raw.session_id.as_ref(), raw.timestamp.as_ref()) else {
        return;
    };
    let Some(ts) = parse_ts(ts_str) else {
        return;
    };

    // This line's thread → this file. Recorded from the line's own ids rather
    // than from the accumulators below, because a subagent transcript's lines
    // carry the *parent's* `sessionId`: deriving the main-thread pair from
    // `sessions` would point every session at a subagent's file.
    node_files.insert((sid.clone(), raw.agent_id.clone().unwrap_or_default()));

    let s = sessions
        .entry(sid.clone())
        .or_insert_with(|| CcSessionUpsert {
            session_id: sid.clone(),
            cwd: None,
            git_branch: None,
            entrypoint: None,
            used_subagent: false,
            start_ts: None,
            end_ts: None,
            main_agent: None,
        });
    if s.cwd.is_none() {
        s.cwd = raw.cwd.clone();
    }
    if s.git_branch.is_none() {
        s.git_branch = raw.git_branch.clone().filter(|g| !g.is_empty());
    }
    if s.entrypoint.is_none() {
        s.entrypoint = raw.entrypoint.clone();
    }
    if raw.is_sidechain == Some(true) {
        s.used_subagent = true;
    }
    s.start_ts = Some(s.start_ts.map_or(ts, |t| t.min(ts)));
    s.end_ts = Some(s.end_ts.map_or(ts, |t| t.max(ts)));

    if let Some(aid) = raw.agent_id.as_ref() {
        let r = agent_runs
            .entry((sid.clone(), aid.clone()))
            .or_insert_with(|| CcAgentRunUpsert {
                session_id: sid.clone(),
                agent_id: aid.clone(),
                agent: None,
                skill: None,
                // Spawn provenance is not on the transcript lines at all — it
                // lives in the run's `.meta.json` sidecar, which `sync` folds
                // in after parsing (see `apply_sidecar`).
                tool_use_id: None,
                description: None,
                spawn_depth: None,
                parent_agent_id: None,
            });
        if r.agent.is_none() {
            r.agent = raw.attribution_agent.clone();
        }
        if r.skill.is_none() {
            r.skill = raw.attribution_skill.clone();
        }
    }

    // Without an event uuid there is no stable row identity: the line stays
    // span-only (no message row, and no tool-call rows — `message_uuid` is
    // how a call links back to its event).
    let (Some(uuid), Some(msg)) = (raw.uuid.as_ref(), raw.message.as_ref()) else {
        return;
    };
    // A human turn is a `user` line, so it carries neither a model nor a usage
    // block and produces none of the rows below — it gets its own row, in its
    // own table, and leaves every other path untouched.
    if let Some(preview) = human_prompt(&raw) {
        batch.prompts.push(CcPromptRow {
            uuid: uuid.clone(),
            session_id: sid.clone(),
            ts,
            preview,
        });
    }
    // Failures are read off the *result* line, so they are their own rows in
    // their own table — see the `cc_tool_errors` migration. `sidechain` is
    // taken from this line because it is the only place it appears.
    for (tool_use_id, text) in msg.tool_errors() {
        let denial = parse_denial(&text);
        batch.tool_errors.push(CcToolErrorRow {
            tool_use_id,
            session_id: sid.clone(),
            ts,
            sidechain: raw.is_sidechain == Some(true),
            denial_kind: denial
                .as_ref()
                .map(|d| denial_kind_name(d.kind).to_string()),
            denial_tool: denial.as_ref().and_then(|d| d.tool.clone()),
            denial_command: denial.as_ref().and_then(|d| d.command.clone()),
            denial_reason: denial.and_then(|d| d.reason),
            signature: failure_signature(&text),
            excerpt: sanitize_capped(&text),
        });
    }
    for (tool_use_id, name, caller, target) in msg.tool_uses() {
        batch.tool_calls.push(CcToolCallRow {
            tool_use_id,
            message_uuid: uuid.clone(),
            session_id: sid.clone(),
            agent_id: raw.agent_id.clone(),
            name,
            caller,
            ts,
            target,
        });
    }
    if let (Some(model), Some(usage)) = (msg.model.as_ref(), msg.usage.as_ref()) {
        batch.messages.push(CcMessageRow {
            uuid: uuid.clone(),
            message_id: msg.id.clone(),
            cost_micro_usd: None,
            session_id: sid.clone(),
            agent_id: raw.agent_id.clone(),
            ts,
            model: model.clone(),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_input_tokens,
            cache_creation_tokens: usage.cache_creation_input_tokens,
            cache_creation_1h_tokens: usage.cache_creation_1h(),
            skill: raw.attribution_skill.clone(),
            agent: raw.attribution_agent.clone(),
            // The prose this assistant turn emitted, already sanitized and
            // capped. `None` for a tool-use-only turn — indistinguishable
            // from a row that predates the column, by design: both mean
            // "no response node".
            preview: msg.assistant_text(),
        });
        // An advisor call's own model turn is nested inside this event's
        // usage.iterations rather than being its own transcript line (unlike
        // a Task-tool subagent, which gets a separate subagents/*.jsonl
        // file). Surface it as its own message row — keyed off this event's
        // uuid since it has none of its own — so its real tokens/cost land
        // under its own model and it shows up as agent "advisor", not folded
        // invisibly into the caller's tiny wrapper usage above.
        for (i, it) in usage
            .iterations
            .iter()
            .filter(|it| it.kind.as_deref() == Some("advisor_message"))
            .enumerate()
        {
            let Some(advisor_model) = it.model.as_ref() else {
                continue;
            };
            batch.messages.push(CcMessageRow {
                uuid: format!("{uuid}:advisor:{i}"),
                // Its OWN key, never the parent's bare `message.id` — that
                // would make these real advisor tokens read as a duplicate of
                // the wrapper turn and be discarded. Built from the parent's
                // `message.id` when there is one so that the iterations
                // repeated on every line of one response still collapse to
                // one, and from the per-line uuid otherwise.
                message_id: Some(format!(
                    "{}:advisor:{i}",
                    msg.id.as_deref().unwrap_or(uuid.as_str())
                )),
                cost_micro_usd: None,
                session_id: sid.clone(),
                agent_id: None,
                ts,
                model: advisor_model.clone(),
                input_tokens: it.input_tokens,
                output_tokens: it.output_tokens,
                cache_read_tokens: it.cache_read_input_tokens,
                cache_creation_tokens: it.cache_creation_input_tokens,
                cache_creation_1h_tokens: it.cache_creation_1h(),
                skill: raw.attribution_skill.clone(),
                agent: Some("advisor".to_string()),
                // A synthesized row for a nested advisor turn — it has no
                // `content[]` of its own to preview.
                preview: None,
            });
        }
    }
}

// ---- live sessions ----

#[derive(Default)]
struct LiveAcc {
    has_ts: bool,
    start_ts: i64,
    end_ts: i64,
    start_str: String,
    end_str: String,
    models: BTreeSet<String>,
    messages: i64,
    tokens: Tok,
    /// `tokens` restricted to main-thread (non-sidechain) lines — the spin
    /// rule's input, so a subagent's cache reads never reach its parent's verdict.
    main_tokens: Tok,
    cost: f64,
    cwd: Option<String>,
    git_branch: Option<String>,
    sidechain: bool,
    /// Subagents seen under this session, keyed by `agentId`.
    subagents: HashMap<String, SubAcc>,
    /// One total-token bucket per window minute (oldest→newest).
    spark: Vec<i64>,
    /// Rolling state for the repeat rule.
    repeat: RepeatAcc,
    /// The newest main-thread assistant turn's input side, with its timestamp
    /// (for the context rule). Sidechain turns never update it.
    context: Option<(i64, i64)>,
}

/// How long a `tool_result` may be and still count as **trivial**, in bytes.
///
/// Sixteen, because the incident this rule exists for ran `echo idle`
/// (`"idle\n"`, 5 bytes) and `echo ok` (3) thousands of times in a row. A real
/// command — a build, a test run, a `git status`, even an `ls` — clears this
/// in its first line. The point of the floor is that a *loop* is only worth
/// reporting when the loop is doing nothing: an agent legitimately re-running
/// one long-output command is making progress, or at least producing something
/// a person can read.
pub const REPEAT_TRIVIAL_OUTPUT_BYTES: usize = 16;

/// The trailing run of identical trivial `Bash` calls in one session, tracked
/// as the transcript is read.
///
/// Everything that is not "the same trivial command again" ends the run: a
/// different command, a call to any other tool, or a result too long to be
/// trivial. Only the tail matters, so the run itself is three fields — the
/// command, its length so far, and the calls whose results have not landed
/// yet.
///
/// One assistant message may carry **several** `tool_use` blocks, dispatched
/// in parallel, so the in-flight calls are a list and not one slot. Holding
/// only the newest id let an earlier block's real output go unmatched: the
/// run kept climbing through a command that was plainly doing something, and
/// under the built-in `stop` action that is a working session stopped for
/// nothing.
#[derive(Default)]
struct RepeatAcc {
    /// The command the current run is made of; `None` when there is no run.
    command: Option<String>,
    /// How many times it has been run in a row.
    count: u64,
    /// The `tool_use_id`s dispatched but not yet answered, so each result
    /// pairs back to its own call.
    pending: Vec<String>,
    /// Every `tool_use_id` already counted. One API response is written as
    /// several transcript lines, and re-reading a block must not count the
    /// call twice — kept separately from `pending` because a call stops being
    /// in flight the moment its result lands but never stops being counted.
    seen: Vec<String>,
}

/// How many ids [`RepeatAcc`] remembers on each of its two lists.
///
/// A bound, not a policy: a call whose result never arrives inside the guard
/// window would otherwise sit on `pending` forever. Real parallel batches are
/// a handful of blocks and a duplicated line follows within one or two, so
/// this is orders of magnitude more history than either job needs.
const REPEAT_ID_MEMORY: usize = 64;

impl RepeatAcc {
    /// One tool call, in transcript order.
    fn call(&mut self, id: &str, command: Option<&str>) {
        if self.seen.iter().any(|s| s == id) {
            // The same block, re-emitted on a second line of one response.
            return;
        }
        match command {
            Some(cmd) if self.command.as_deref() == Some(cmd) => self.count += 1,
            Some(cmd) => {
                self.command = Some(cmd.to_string());
                self.count = 1;
            }
            // Any other tool ends the run.
            None => {
                self.command = None;
                self.count = 0;
            }
        }
        remember(&mut self.seen, id);
        remember(&mut self.pending, id);
    }

    /// One tool result, paired by `tool_use_id`. A result too long to be
    /// trivial ends the run: the command was doing something.
    ///
    /// A result for a call this session never saw dispatched is ignored — it
    /// belongs to a block outside the window, and nothing can be concluded
    /// from it.
    fn result(&mut self, id: &str, bytes: usize) {
        let Some(at) = self.pending.iter().position(|p| p == id) else {
            return;
        };
        self.pending.remove(at);
        if bytes >= REPEAT_TRIVIAL_OUTPUT_BYTES {
            self.command = None;
            self.count = 0;
        }
    }

    /// What the session reports, `None` when it is not in a run.
    fn finish(self) -> Option<CcRepeat> {
        let command = self.command?;
        if self.count == 0 {
            return None;
        }
        Some(CcRepeat {
            command: sanitize_capped(&command).unwrap_or_default(),
            count: self.count,
        })
    }
}

/// Pushes `id` onto a bounded most-recent-last list, dropping the oldest entry
/// once it is full.
fn remember(ids: &mut Vec<String>, id: &str) {
    if ids.len() >= REPEAT_ID_MEMORY {
        ids.remove(0);
    }
    ids.push(id.to_string());
}

/// Per-subagent accumulator within a live session (keyed by `agentId`).
#[derive(Default)]
struct SubAcc {
    agent: Option<String>,
    skill: Option<String>,
    models: BTreeSet<String>,
    last_ts: i64,
    last_str: String,
    messages: i64,
    tokens: Tok,
}

/// Build the live-sessions view over the last `window_minutes` (clamped to
/// `[1, MAX_LIVE_MINUTES]`). Like [`collect`] it skips whole files whose mtime
/// predates the window, so it stays cheap enough to poll on a short interval —
/// only sessions with a *recent* event are parsed at all.
pub fn live(window_minutes: i64) -> CcLive {
    // `live` cannot fail — it returns a view, not a Result — so an unreadable
    // config falls back to the shipped rates here rather than blanking the
    // panel. The verbs that *edit* the table (`/api/config/pricing`) are where
    // a malformed file is reported, as 502.
    let prices = PriceTable::load().unwrap_or_else(|_| PriceTable::builtin());
    let now = now_unix();
    let win = window_minutes.clamp(1, MAX_LIVE_MINUTES);
    let n_buckets = win as usize;
    // Bucket 0 covers the oldest in-window minute; the cutoff is its start.
    let first_min = now.div_euclid(60) - (win - 1);
    let cutoff = first_min * 60;

    let mut sessions: HashMap<String, LiveAcc> = HashMap::new();
    if let Some(root) = projects_dir() {
        for f in collect_files(&root) {
            if file_mtime(&f).is_some_and(|m| m < cutoff) {
                continue;
            }
            parse_live_file(&f, &prices, cutoff, first_min, n_buckets, &mut sessions);
        }
    }

    let mut total_tokens = 0i64;
    let mut total_cost = 0.0;
    let mut active_count = 0i64;
    let mut rows: Vec<CcLiveSession> = sessions
        .into_iter()
        .map(|(session_id, s)| {
            let idle = (now - s.end_ts).max(0);
            let active = idle <= ACTIVE_SECS;
            if active {
                active_count += 1;
            }
            let total = s.tokens.total();
            total_tokens += total;
            total_cost += s.cost;
            // Only subagents active within the live gap are "currently running".
            let mut subagents: Vec<CcLiveSubagent> = s
                .subagents
                .into_iter()
                .filter_map(|(agent_id, sub)| {
                    let idle = (now - sub.last_ts).max(0);
                    (idle <= ACTIVE_SECS).then(|| CcLiveSubagent {
                        agent_id,
                        agent: sub.agent,
                        skill: sub.skill,
                        models: sub.models.into_iter().collect(),
                        last_activity: sub.last_str,
                        idle_seconds: idle,
                        messages: sub.messages,
                        total_tokens: sub.tokens.total(),
                    })
                })
                .collect();
            // Tiebreak on agent_id so ties don't flicker between polls (HashMap
            // iteration order is otherwise non-deterministic).
            subagents.sort_by(|a, b| {
                a.idle_seconds
                    .cmp(&b.idle_seconds)
                    .then_with(|| a.agent_id.cmp(&b.agent_id))
            });
            CcLiveSession {
                session_id,
                project: s.cwd.as_deref().map(short_project),
                cwd: s.cwd,
                git_branch: s.git_branch,
                models: s.models.into_iter().collect(),
                started: s.start_str,
                last_activity: s.end_str,
                idle_seconds: idle,
                status: if active { "active" } else { "idle" }.to_string(),
                messages: s.messages,
                total_tokens: total,
                tokens: s.tokens.to_cc(),
                main_tokens: s.main_tokens.to_cc(),
                est_cost_usd: round4(s.cost),
                used_subagent: s.sidechain,
                subagents,
                spark: s.spark,
                repeat: s.repeat.finish(),
                context_tokens: s.context.map(|(_, c)| c as u64),
            }
        })
        .collect();
    // Active sessions first, then the most recently active (smallest idle gap).
    rows.sort_by(|a, b| {
        (a.status != "active", a.idle_seconds).cmp(&(b.status != "active", b.idle_seconds))
    });

    CcLive {
        generated_at_unix: now,
        window_minutes: win,
        bucket_seconds: LIVE_BUCKET_SECS,
        active_seconds: ACTIVE_SECS,
        active_count,
        live_count: rows.len() as i64,
        total_tokens,
        est_cost_usd: round4(total_cost),
        tokens_per_min: round2(total_tokens as f64 / win as f64),
        sessions: rows,
    }
}

fn parse_live_file(
    path: &Path,
    prices: &PriceTable,
    cutoff: i64,
    first_min: i64,
    n_buckets: usize,
    sessions: &mut HashMap<String, LiveAcc>,
) {
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return,
    };
    // The same per-response duplication the persisted path dedupes: the lines
    // of one API response repeat its usage, and they are always in one file,
    // so a per-file set is enough. Keyed on `message.id`, falling back to the
    // line uuid; a line with neither is never deduped, so it still counts.
    let mut seen: HashSet<String> = HashSet::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let raw: RawLine = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let (Some(sid), Some(ts_str)) = (raw.session_id.as_ref(), raw.timestamp.as_ref()) else {
            continue;
        };
        let ts = match parse_ts(ts_str) {
            Some(t) => t,
            None => continue,
        };
        if ts < cutoff {
            continue;
        }

        let s = sessions.entry(sid.clone()).or_insert_with(|| LiveAcc {
            spark: vec![0; n_buckets],
            ..Default::default()
        });
        if !s.has_ts || ts < s.start_ts {
            s.start_ts = ts;
            s.start_str = ts_str.clone();
        }
        if !s.has_ts || ts > s.end_ts {
            s.end_ts = ts;
            s.end_str = ts_str.clone();
        }
        s.has_ts = true;
        if s.cwd.is_none() {
            s.cwd = raw.cwd.clone();
        }
        if s.git_branch.is_none() {
            s.git_branch = raw.git_branch.clone().filter(|g| !g.is_empty());
        }
        if raw.is_sidechain == Some(true) {
            s.sidechain = true;
        }
        // Subagent lines carry an `agentId`; track each subagent's recency and
        // attribution so the UI can list the ones currently running. Recency is
        // updated for every line (including the user/attachment lines that have
        // no usage), so a just-spawned subagent shows as running immediately.
        if let Some(aid) = raw.agent_id.as_ref() {
            let sub = s.subagents.entry(aid.clone()).or_default();
            if ts >= sub.last_ts {
                sub.last_ts = ts;
                sub.last_str = ts_str.clone();
            }
            if sub.agent.is_none() {
                sub.agent = raw.attribution_agent.clone();
            }
            if sub.skill.is_none() {
                sub.skill = raw.attribution_skill.clone();
            }
        }

        // The repeat rule, tracked before the usage gate below: a tool
        // *result* arrives on a `user` line, which carries no usage at all.
        // Sidechain lines are skipped — a subagent's own loop is its own
        // transcript, and interleaving it here would break a main-thread run
        // that is genuinely unbroken.
        if raw.is_sidechain != Some(true)
            && let Some(message) = raw.message.as_ref()
        {
            for (id, command) in message.tool_calls() {
                s.repeat.call(&id, command.as_deref());
            }
            for (id, bytes) in message.tool_results() {
                s.repeat.result(&id, bytes);
            }
        }

        let Some(usage) = raw.message.as_ref().and_then(|m| m.usage.as_ref()) else {
            continue;
        };
        let Some(model) = raw.message.as_ref().and_then(|m| m.model.clone()) else {
            continue;
        };
        let key = raw
            .message
            .as_ref()
            .and_then(|m| m.id.as_deref())
            .or(raw.uuid.as_deref());
        if let Some(key) = key
            && !seen.insert(key.to_string())
        {
            continue;
        }
        s.models.insert(model.clone());
        s.messages += 1;
        s.tokens.add(usage);
        if raw.is_sidechain != Some(true) {
            s.main_tokens.add(usage);
        }
        // The input side of the newest main-thread turn — `session_pulse`'s
        // measure. `>=` so a later line of equal timestamp wins.
        if raw.is_sidechain != Some(true) && s.context.is_none_or(|(t, _)| ts >= t) {
            s.context = Some((
                ts,
                usage.input_tokens
                    + usage.cache_read_input_tokens
                    + usage.cache_creation_input_tokens,
            ));
        }
        s.cost += estimate_cost(prices, &model, usage);
        // The entry was already created above for any line carrying an `agentId`,
        // so reuse it by mutable handle (no second insert, no clone).
        if let Some(aid) = raw.agent_id.as_ref()
            && let Some(sub) = s.subagents.get_mut(aid)
        {
            sub.models.insert(model);
            sub.messages += 1;
            sub.tokens.add(usage);
        }
        let idx = (ts.div_euclid(60) - first_min).clamp(0, n_buckets as i64 - 1) as usize;
        s.spark[idx] += usage.input_tokens
            + usage.output_tokens
            + usage.cache_read_input_tokens
            + usage.cache_creation_input_tokens;
    }
}

impl Agg {
    fn finish(self, window: &str, cutoff: Option<i64>, now: i64) -> CcDashboard {
        // ---- overview (over ALL sessions, before the row cap) ----
        let total_sessions = self.sessions.len() as i64;
        let mut tok = Tok::default();
        let mut total_cost = 0.0;
        let mut headless_cost = 0.0;
        let mut total_messages = 0i64;
        let mut durations: Vec<f64> = Vec::new();
        let mut first: Option<String> = None;
        let mut last: Option<String> = None;
        // Summed in session_id order: float addition is order-sensitive and a
        // `HashMap` has no order of its own.
        let mut by_id: Vec<(&String, &SessionAcc)> = self.sessions.iter().collect();
        by_id.sort_unstable_by_key(|(id, _)| *id);
        for (_, s) in by_id {
            tok.input += s.tokens.input;
            tok.output += s.tokens.output;
            tok.cache_read += s.tokens.cache_read;
            tok.cache_creation += s.tokens.cache_creation;
            total_cost += s.cost;
            total_messages += s.messages;
            let headless = s.headless;
            if headless {
                headless_cost += s.cost;
            }
            // Every session contributes a duration (0 for a single-event
            // session) so the average/median denominator equals the session
            // count reported in the overview — except headless calls, which
            // have no span and would only drag the average toward zero.
            if s.has_ts && !headless {
                durations.push(((s.end_ts - s.start_ts).max(0)) as f64 / 60.0);
            }
            if s.has_ts {
                if first.as_ref().is_none_or(|f| &s.start_str < f) {
                    first = Some(s.start_str.clone());
                }
                if last.as_ref().is_none_or(|l| &s.end_str > l) {
                    last = Some(s.end_str.clone());
                }
            }
        }
        let total_tokens = tok.total();
        let avg_minutes = if durations.is_empty() {
            0.0
        } else {
            durations.iter().sum::<f64>() / durations.len() as f64
        };
        let overview = CcOverview {
            sessions: total_sessions,
            active_days: self.days.len() as i64,
            messages: total_messages,
            total_tokens,
            est_cost_usd: round4(total_cost),
            headless_cost_usd: round4(headless_cost),
            avg_session_minutes: round2(avg_minutes),
            median_session_minutes: round2(median(&mut durations)),
            avg_tokens_per_session: if total_sessions > 0 {
                round2(total_tokens as f64 / total_sessions as f64)
            } else {
                0.0
            },
            cache_hit_ratio: if tok.cache_read + tok.input > 0 {
                round4(tok.cache_read as f64 / (tok.cache_read + tok.input) as f64)
            } else {
                0.0
            },
            tokens: tok.to_cc(),
            first_activity: first,
            last_activity: last,
            unpriced_models: Vec::new(),
        };

        // ---- daily series (chronological) ----
        let daily = self
            .days
            .into_iter()
            .map(|(date, d)| CcDayPoint {
                date,
                sessions: d.sessions.len() as i64,
                messages: d.messages,
                total_tokens: d.tokens.total(),
                tokens: d.tokens.to_cc(),
                est_cost_usd: round4(d.cost),
                headless_cost_usd: round4(d.headless_cost),
            })
            .collect();

        // ---- breakdowns (by total tokens, descending; name/path tiebreak) ----
        let mut models: Vec<CcModelStat> = self
            .models
            .into_iter()
            .map(|(model, g)| CcModelStat {
                model,
                messages: g.messages,
                sessions: g.sessions.len() as i64,
                total_tokens: g.tokens.total(),
                tokens: g.tokens.to_cc(),
                est_cost_usd: round4(g.cost),
            })
            .collect();
        models.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.model.cmp(&b.model))
        });

        let mut skills: Vec<CcSkillStat> = self
            .skills
            .into_iter()
            .map(|(skill, g)| CcSkillStat {
                skill,
                messages: g.messages,
                sessions: g.sessions.len() as i64,
                total_tokens: g.tokens.total(),
                tokens: g.tokens.to_cc(),
                est_cost_usd: round4(g.cost),
            })
            .collect();
        skills.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.skill.cmp(&b.skill))
        });

        let mut agents: Vec<CcAgentStat> = self
            .agents
            .into_iter()
            .map(|(agent, g)| CcAgentStat {
                agent,
                messages: g.messages,
                sessions: g.sessions.len() as i64,
                total_tokens: g.tokens.total(),
                tokens: g.tokens.to_cc(),
                est_cost_usd: round4(g.cost),
            })
            .collect();
        agents.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.agent.cmp(&b.agent))
        });

        let mut projects: Vec<CcProjectStat> = self
            .projects
            .into_values()
            .map(|p| CcProjectStat {
                project: short_project(&p.path),
                path: p.path,
                sessions: p.sessions.len() as i64,
                messages: p.messages,
                total_tokens: p.tokens.total(),
                est_cost_usd: round4(p.cost),
            })
            .collect();
        projects.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.path.cmp(&b.path))
        });

        // ---- tool calls (most calls first; name/caller tiebreak for stability) ----
        let mut tools: Vec<CcToolStat> = self
            .tools
            .into_iter()
            .map(|((name, caller), t)| CcToolStat {
                name,
                caller,
                calls: t.calls,
                sessions: t.sessions.len() as i64,
            })
            .collect();
        tools.sort_by(|a, b| {
            b.calls
                .cmp(&a.calls)
                .then_with(|| (&a.name, &a.caller).cmp(&(&b.name, &b.caller)))
        });

        // ---- session rows (newest first, then session_id; ISO strings sort chronologically) ----
        let tool_counts = self.session_tool_calls;
        let run_counts = self.agent_runs;
        let mut sessions: Vec<CcSessionRow> = self
            .sessions
            .into_iter()
            .map(|(session_id, s)| {
                let dur = if s.end_ts > s.start_ts {
                    (s.end_ts - s.start_ts) as f64 / 60.0
                } else {
                    0.0
                };
                CcSessionRow {
                    duration_minutes: round2(dur),
                    models: s.models.into_iter().collect(),
                    messages: s.messages,
                    total_tokens: s.tokens.total(),
                    tokens: s.tokens.to_cc(),
                    est_cost_usd: round4(s.cost),
                    tool_calls: tool_counts.get(&session_id).copied().unwrap_or(0),
                    agent_runs: run_counts.get(&session_id).copied().unwrap_or(0),
                    project: s.cwd.as_deref().map(short_project),
                    cwd: s.cwd,
                    git_branch: s.git_branch,
                    entrypoint: s.entrypoint,
                    main_agent: s.main_agent,
                    used_subagent: s.sidechain,
                    start: s.start_str,
                    end: s.end_str,
                    session_id,
                    // Filled in by `apply_live_links` below, once every row
                    // exists — deriving it per row here would mean re-running
                    // `Store::cc_live_session_links`'s query once per session.
                    live_session_id: None,
                    live_board_count: None,
                }
            })
            .collect();
        sessions.sort_by(|a, b| {
            b.start
                .cmp(&a.start)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });

        CcDashboard {
            generated_at_unix: now,
            window: window.to_string(),
            since: cutoff.map(fmt_date),
            overview,
            daily,
            models,
            skills,
            agents,
            projects,
            tools,
            sessions,
        }
    }
}

// ---- session call tree (`mesa cc graph`, `GET /api/cc/sessions/{id}/graph`) ----

/// Default cap on `tool` nodes in one graph. The largest real session observed
/// carries ~6.6k tool calls, which is a useless picture and a slow canvas;
/// subagent nodes and the calls that spawned them are never counted against
/// this, so the tree stays connected however low it goes. `response` nodes are
/// the second unbounded population and get this same cap as their own,
/// separately counted budget.
pub const GRAPH_NODE_LIMIT: usize = 600;

/// Build one session's call tree from the persisted `cc_*` rows. `Ok(None)`
/// when the session was never ingested.
///
/// The tree is `session → tool → agent → tool → …`: a subagent hangs off the
/// `Task` call that spawned it (`cc_agent_runs.tool_use_id`, from the run's
/// `.meta.json` sidecar). A run whose sidecar was missing falls back to its
/// `parent_agent_id`, then to the root — so a pre-sidecar row still renders,
/// just flattened.
///
/// A message that emitted prose also gets a `response` node (`msg:<uuid>`),
/// hung off the same parent as that message's tool nodes and emitted before
/// them when they share a timestamp.
///
/// Each ingested human turn gets a `prompt` node (`prompt:<uuid>`), always a
/// direct child of the root, and sorts ahead of both at an equal timestamp —
/// it is the cause of what follows it.
pub fn session_graph(
    store: &Store,
    session_id: &str,
    limit: usize,
) -> Result<Option<CcSessionGraph>> {
    let prices = load_prices()?;
    let Some(sess) = store.cc_session(session_id)? else {
        return Ok(None);
    };
    let messages = store.cc_session_messages(session_id)?;
    let tool_calls = store.cc_session_tool_calls(session_id)?;
    let runs = store.cc_session_agent_runs(session_id)?;
    let prompts = store.cc_session_prompts(session_id)?;

    // ---- per-thread rollups, keyed by agent_id (None = the main thread) ----
    #[derive(Default)]
    struct Thread {
        tok: Tok,
        cost: f64,
        messages: i64,
        tool_calls: i64,
        /// model -> message count, for "the model this thread mostly ran on".
        models: BTreeMap<String, i64>,
    }
    let mut threads: HashMap<Option<String>, Thread> = HashMap::new();
    // tool_use_id -> its issuing message's (model, tokens, cost). A tool_use
    // can sit on an event carrying no usage, so this is a lookup, not a join.
    let mut by_uuid: HashMap<&str, (&str, Tok, f64)> = HashMap::new();

    // Nodes stay per transcript line (`by_uuid` below, and one response node
    // per prose line), but the thread ROLLUP the session/agent nodes show is
    // usage — so it counts one API response once, exactly as the detail page
    // does. Otherwise a session's own KPIs and its call tree would disagree.
    let mut seen: HashSet<&str> = HashSet::new();
    for m in &messages {
        let cost = row_cost(&prices, m);
        if seen.insert(dedupe_key(m)) {
            let t = threads.entry(m.agent_id.clone()).or_default();
            t.tok.input += m.input_tokens;
            t.tok.output += m.output_tokens;
            t.tok.cache_read += m.cache_read_tokens;
            t.tok.cache_creation += m.cache_creation_tokens;
            t.cost += cost;
            t.messages += 1;
            *t.models.entry(m.model.clone()).or_insert(0) += 1;
        }
        by_uuid.insert(
            &m.uuid,
            (
                &m.model,
                Tok {
                    input: m.input_tokens,
                    output: m.output_tokens,
                    cache_read: m.cache_read_tokens,
                    cache_creation: m.cache_creation_tokens,
                },
                cost,
            ),
        );
    }
    for c in &tool_calls {
        threads.entry(c.agent_id.clone()).or_default().tool_calls += 1;
    }

    // ---- which tool calls are structural (spawned a subagent) ----
    let spawning: HashSet<&str> = runs
        .iter()
        .filter_map(|r| r.tool_use_id.as_deref())
        .collect();

    // ---- truncation: keep every spawning call, fill the rest oldest-first ----
    let plain = tool_calls
        .iter()
        .filter(|c| !spawning.contains(c.tool_use_id.as_str()))
        .count();
    let keep_plain = limit.saturating_sub(spawning.len());
    let omitted = plain.saturating_sub(keep_plain) as i64;
    let mut budget = keep_plain;

    let mut nodes: Vec<CcGraphNode> = Vec::new();
    let mut edges: Vec<CcGraphEdge> = Vec::new();

    // ---- root ----
    let main = threads.get(&None);
    nodes.push(CcGraphNode {
        id: "session".into(),
        kind: CcGraphNodeKind::Session,
        name: short_session(session_id),
        target: None,
        model: main.and_then(|t| top_model(&t.models)),
        tokens: main
            .map(|t| t.tok.to_cc())
            .unwrap_or_else(|| Tok::default().to_cc()),
        total_tokens: main.map_or(0, |t| t.tok.total()),
        tokens_are_rollup: true,
        est_cost_usd: round4(main.map_or(0.0, |t| t.cost)),
        ts: sess.start_ts.map(fmt_ts),
        skill: None,
        description: None,
        spawn_depth: None,
        messages: main.map_or(0, |t| t.messages),
        tool_calls: main.map_or(0, |t| t.tool_calls),
        caller: None,
    });

    // ---- response budget: its own `limit`, oldest-first, its own counter ----
    //
    // Response nodes are a second unbounded population. Riding the tool budget
    // would make `omitted_tool_calls` count non-tools, so the same limit is
    // applied to them independently and what it drops is reported separately.
    // `messages` is already ordered by (ts, uuid), so `take` keeps the oldest.
    let prose = messages.iter().filter(|m| m.preview.is_some());
    let prose_total = prose.clone().count();
    let omitted_responses = prose_total.saturating_sub(limit) as i64;

    // ---- prompt budget: the same again, a third time ----
    //
    // Human turns are a third unbounded population, and the same reasoning
    // applies: sharing either budget above would make its counter report
    // something other than what it names. `prompts` is ordered by (ts, uuid),
    // so `take` keeps the oldest.
    let omitted_prompts = prompts.len().saturating_sub(limit) as i64;

    // Prompt, tool and response nodes are emitted in ONE merged, ts-ordered
    // pass. They routinely share a `ts` (one assistant message emits prose and
    // its calls at the same instant; a prompt is stamped the same second the
    // reply to it starts) and the frontend tie-breaks equal `ts` by server
    // order, so the ordering must be deterministic here, not an artifact of
    // which loop happened to push first: sort by (ts, kind_rank, id) with
    // prompt = 0, response = 1, tool = 2. A prompt causes what follows it, so
    // it sorts first; response-before-tool is unchanged, just shifted up.
    // Emitting all responses in a pass of their own would instead break
    // `nodes`' documented "oldest first" for every reader.
    struct Pending {
        ts: i64,
        rank: u8,
        node: CcGraphNode,
        edge: CcGraphEdge,
    }
    let mut pending: Vec<Pending> = Vec::new();

    // ---- tool nodes, oldest first ----
    let mut kept_tools: HashSet<&str> = HashSet::new();
    for c in &tool_calls {
        let structural = spawning.contains(c.tool_use_id.as_str());
        if !structural {
            if budget == 0 {
                continue;
            }
            budget -= 1;
        }
        kept_tools.insert(&c.tool_use_id);
        let issuing = by_uuid.get(c.message_uuid.as_str());
        // A `Skill` call is promoted to its own kind and labelled with the
        // skill itself — `Skill`/`Skill`/`Skill` down a column says nothing.
        // The promotion needs the target (that *is* the skill name), so a row
        // ingested before migration 22 stays a plain tool node rather than
        // becoming a `skill` node with nothing to call itself.
        let is_skill = c.name == "Skill" && c.target.is_some();
        let (kind, name, target) = if is_skill {
            (CcGraphNodeKind::Skill, c.target.clone().unwrap(), None)
        } else {
            (CcGraphNodeKind::Tool, c.name.clone(), c.target.clone())
        };
        let node = CcGraphNode {
            id: format!("tool:{}", c.tool_use_id),
            kind,
            name,
            target,
            model: issuing.map(|(m, _, _)| (*m).to_string()),
            tokens: issuing
                .map(|(_, t, _)| t.to_cc())
                .unwrap_or_else(|| Tok::default().to_cc()),
            total_tokens: issuing.map_or(0, |(_, t, _)| t.total()),
            // The issuing message's usage, not this call's own — see
            // `CcGraphNode`. Never sum these.
            tokens_are_rollup: false,
            est_cost_usd: round4(issuing.map_or(0.0, |(_, _, c)| *c)),
            ts: Some(fmt_ts(c.ts)),
            skill: None,
            description: None,
            spawn_depth: None,
            messages: 0,
            tool_calls: 0,
            caller: c.caller.clone(),
        };
        let edge = CcGraphEdge {
            from: match c.agent_id.as_deref() {
                Some(a) => format!("agent:{a}"),
                None => "session".into(),
            },
            to: format!("tool:{}", c.tool_use_id),
        };
        pending.push(Pending {
            ts: c.ts,
            rank: 2,
            node,
            edge,
        });
    }

    // ---- response nodes: one per message that emitted prose ----
    //
    // A flat sibling of that message's tool nodes — same parent, never their
    // parent — carrying the message's own usage, the same numbers those
    // siblings carry. `tokens_are_rollup: false` is what says so; nothing here
    // is summable and no aggregate changes.
    for m in prose.take(limit) {
        let issuing = by_uuid.get(m.uuid.as_str());
        let node = CcGraphNode {
            id: format!("msg:{}", m.uuid),
            kind: CcGraphNodeKind::Response,
            name: "Response".into(),
            target: m.preview.clone(),
            model: Some(m.model.clone()),
            tokens: issuing
                .map(|(_, t, _)| t.to_cc())
                .unwrap_or_else(|| Tok::default().to_cc()),
            total_tokens: issuing.map_or(0, |(_, t, _)| t.total()),
            tokens_are_rollup: false,
            est_cost_usd: round4(issuing.map_or(0.0, |(_, _, c)| *c)),
            ts: Some(fmt_ts(m.ts)),
            skill: None,
            description: None,
            spawn_depth: None,
            messages: 0,
            tool_calls: 0,
            caller: None,
        };
        let edge = CcGraphEdge {
            from: match m.agent_id.as_deref() {
                Some(a) => format!("agent:{a}"),
                None => "session".into(),
            },
            to: format!("msg:{}", m.uuid),
        };
        pending.push(Pending {
            ts: m.ts,
            rank: 1,
            node,
            edge,
        });
    }

    // ---- prompt nodes: one per ingested human turn ----
    //
    // Always a direct child of the root — `cc_prompts` holds main-thread lines
    // only. No model and no usage: a user turn is billed as part of the reply
    // it provokes, so any number here would be invented. `tokens_are_rollup`
    // is nonetheless `true`, which is the flag the UI reads as "this is not
    // one message's usage shared with siblings" and so never prefixes `≈`.
    for p in prompts.iter().take(limit) {
        let node = CcGraphNode {
            id: format!("prompt:{}", p.uuid),
            kind: CcGraphNodeKind::Prompt,
            name: "Prompt".into(),
            target: Some(p.preview.clone()),
            model: None,
            tokens: Tok::default().to_cc(),
            total_tokens: 0,
            tokens_are_rollup: true,
            est_cost_usd: 0.0,
            ts: Some(fmt_ts(p.ts)),
            skill: None,
            description: None,
            spawn_depth: None,
            messages: 0,
            tool_calls: 0,
            caller: None,
        };
        let edge = CcGraphEdge {
            from: "session".into(),
            to: format!("prompt:{}", p.uuid),
        };
        pending.push(Pending {
            ts: p.ts,
            rank: 0,
            node,
            edge,
        });
    }

    pending.sort_by(|a, b| {
        a.ts.cmp(&b.ts)
            .then_with(|| a.rank.cmp(&b.rank))
            .then_with(|| a.node.id.cmp(&b.node.id))
    });
    for p in pending {
        nodes.push(p.node);
        edges.push(p.edge);
    }

    // ---- agent nodes ----
    for r in &runs {
        let t = threads.get(&Some(r.agent_id.clone()));
        let first_ts = messages
            .iter()
            .find(|m| m.agent_id.as_deref() == Some(r.agent_id.as_str()))
            .map(|m| fmt_ts(m.ts));
        nodes.push(CcGraphNode {
            id: format!("agent:{}", r.agent_id),
            kind: CcGraphNodeKind::Agent,
            name: r
                .agent
                .clone()
                .or_else(|| r.skill.clone())
                .unwrap_or_else(|| "subagent".into()),
            target: None,
            model: t.and_then(|t| top_model(&t.models)),
            tokens: t
                .map(|t| t.tok.to_cc())
                .unwrap_or_else(|| Tok::default().to_cc()),
            total_tokens: t.map_or(0, |t| t.tok.total()),
            tokens_are_rollup: true,
            est_cost_usd: round4(t.map_or(0.0, |t| t.cost)),
            ts: first_ts,
            skill: r.skill.clone(),
            description: r.description.clone(),
            spawn_depth: r.spawn_depth,
            messages: t.map_or(0, |t| t.messages),
            tool_calls: t.map_or(0, |t| t.tool_calls),
            caller: None,
        });
        // Parent, in descending order of exactness. `kept_tools` matters:
        // a spawning call is never truncated, so the first arm only misses
        // when the call itself was never ingested.
        let from = match r.tool_use_id.as_deref() {
            Some(tid) if kept_tools.contains(tid) => format!("tool:{tid}"),
            _ => match r.parent_agent_id.as_deref() {
                Some(p) if runs.iter().any(|o| o.agent_id == p) => format!("agent:{p}"),
                _ => "session".into(),
            },
        };
        edges.push(CcGraphEdge {
            from,
            to: format!("agent:{}", r.agent_id),
        });
    }

    // ---- whole-session totals (the only additive numbers here) ----
    let mut all = Tok::default();
    let mut cost = 0.0;
    for t in threads.values() {
        all.input += t.tok.input;
        all.output += t.tok.output;
        all.cache_read += t.tok.cache_read;
        all.cache_creation += t.tok.cache_creation;
        cost += t.cost;
    }

    let assigned = store
        .cc_session_assignments(session_id)?
        .into_iter()
        .find(|a| a.agent_id.is_empty())
        .map(|a| a.project_id);
    Ok(Some(CcSessionGraph {
        session_id: session_id.to_string(),
        project: assigned_project_label(store, assigned)
            .or_else(|| sess.cwd.as_deref().map(short_project)),
        cwd: sess.cwd,
        git_branch: sess.git_branch,
        start: sess.start_ts.map(fmt_ts),
        end: sess.end_ts.map(fmt_ts),
        total_tokens: all.total(),
        tokens: all.to_cc(),
        est_cost_usd: round4(cost),
        nodes,
        edges,
        truncated: omitted > 0 || omitted_responses > 0 || omitted_prompts > 0,
        omitted_tool_calls: omitted,
        omitted_responses,
        omitted_prompts,
    }))
}

/// The short label of the project a session is manually assigned to — its
/// `local_path`'s last component, like [`short_project`] of a cwd. `None` when
/// unassigned or the project has no path.
fn assigned_project_label(store: &Store, project_id: Option<i64>) -> Option<String> {
    let p = store.get_project(project_id?).ok()?;
    p.local_path.as_deref().map(short_project)
}

// ---- manual project assignment (`naru cc assign`, task 2890) ----

/// Assigns one session (`agent_id = ""`) or one subagent run to `project_id`.
/// An unknown session / run is `not_found`.
pub fn assign_one(
    store: &mut Store,
    project_id: i64,
    session_id: &str,
    agent_id: &str,
) -> Result<Vec<CcAssignment>> {
    if !store.cc_target_exists(session_id, agent_id)? {
        return Err(Error::NotFound(if agent_id.is_empty() {
            format!("no ingested session {session_id}")
        } else {
            format!("no subagent run {agent_id} in session {session_id}")
        }));
    }
    store.cc_assign(
        project_id,
        &[(session_id.to_string(), agent_id.to_string())],
    )
}

/// Assigns, in one transaction, every subagent run whose description contains
/// `text` and every session whose first prompt does (both ASCII
/// case-insensitive), bounded by `since`/`until` on the run's / session's
/// start (the scorecard's bound syntax). No match is `not_found`.
pub fn assign_matching(
    store: &mut Store,
    project_id: i64,
    text: &str,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<Vec<CcAssignment>> {
    if text.trim().is_empty() {
        return Err(Error::Validation("--match text must not be empty".into()));
    }
    let since_ts = since
        .map(|s| parse_scorecard_bound("since", s))
        .transpose()?;
    let until_ts = until
        .map(|s| parse_scorecard_bound("until", s))
        .transpose()?;
    let targets: Vec<(String, String)> = store
        .cc_match_candidates(text)?
        .into_iter()
        .filter(|c| {
            if since_ts.is_none() && until_ts.is_none() {
                return true;
            }
            c.start_ts
                .is_some_and(|t| since_ts.is_none_or(|s| t >= s) && until_ts.is_none_or(|u| t < u))
        })
        .map(|c| (c.session_id, c.agent_id))
        .collect();
    if targets.is_empty() {
        return Err(Error::NotFound(format!(
            "no subagent run description or session prompt matches {text:?}"
        )));
    }
    store.cc_assign(project_id, &targets)
}

// ---- session detail (`mesa cc session`, `GET /api/cc/sessions/{id}`) ----

/// Buckets in [`CcSessionDetail::activity`]. Fixed rather than derived from the
/// span so the series is the same width for a 2-minute session and an 8-hour
/// one, which is what lets the frontend draw it without a scale of its own.
pub const ACTIVITY_BUCKETS: usize = 60;

/// A gap this long or longer between two consecutive events of one thread is
/// time that thread spent *waiting* rather than working — for the main thread,
/// waiting on a subagent it spawned.
///
/// The split is derived from the thread's **own** timestamps rather than by
/// subtracting the subagents' spans from main's, because those spans are not
/// idle time: measured across real sessions, 47–77% of main-thread events fall
/// strictly inside an open subagent span (main spawns a delegate and carries on
/// working), so subtraction erases real work. Gaps past a minute, by contrast,
/// carry nearly all the true idle time — a thread that is working leaves a
/// trace far more often than that.
pub const THREAD_IDLE_GAP_SECS: i64 = 60;

/// The stretches of `ts` a thread was working: consecutive timestamps coalesced
/// into one interval until a gap of at least [`THREAD_IDLE_GAP_SECS`] closes it.
///
/// `ts` need not be sorted (a thread's messages and tool calls arrive as two
/// ordered streams). A thread with no events yields no intervals; a thread with
/// one yields one zero-length interval, which is the honest answer — it was
/// there for an instant.
fn active_intervals(ts: &[i64]) -> Vec<CcInterval> {
    coalesce_runs(ts)
        .into_iter()
        .map(|(start, end)| CcInterval {
            start: fmt_ts(start),
            end: fmt_ts(end),
        })
        .collect()
}

/// [`active_intervals`]' arithmetic on Unix seconds: sorted `ts` coalesced
/// into `(start, end)` runs until a gap of [`THREAD_IDLE_GAP_SECS`] closes one.
/// Shared with [`watch_thread`] (the agent watcher, naru task 1909).
fn coalesce_runs(ts: &[i64]) -> Vec<(i64, i64)> {
    let mut ts: Vec<i64> = ts.to_vec();
    ts.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for t in ts {
        match out.last_mut() {
            Some(last) if t - last.1 < THREAD_IDLE_GAP_SECS => last.1 = t,
            _ => out.push((t, t)),
        }
    }
    out
}

/// One session's exact aggregates. `Ok(None)` when the session was never
/// ingested (mirrors [`session_graph`]).
///
/// Every persisted row is counted — no cap, no truncation flag. That is the
/// point of this being a separate read: the graph's tool nodes are capped, and
/// its tool/response nodes repeat their issuing message's usage, so neither an
/// exact per-tool count nor a token-over-time series can be derived from it.
pub fn session_detail(store: &Store, session_id: &str) -> Result<Option<CcSessionDetail>> {
    let prices = load_prices()?;
    let Some(sess) = store.cc_session(session_id)? else {
        return Ok(None);
    };
    // Usage is per API response, not per transcript line: keep the first row
    // of each response (rows come back `ORDER BY ts, uuid`) and drop its
    // repeats, so every rollup below — threads, models, whole-session totals
    // and the activity series — counts one response once. The call tree
    // (`session_graph`) deliberately does NOT do this: its response nodes are
    // per line.
    let mut seen: HashSet<String> = HashSet::new();
    let messages: Vec<CcMessageRow> = store
        .cc_session_messages(session_id)?
        .into_iter()
        .filter(|m| seen.insert(dedupe_key(m).to_string()))
        .collect();
    let tool_calls = store.cc_session_tool_calls(session_id)?;
    let runs = store.cc_session_agent_runs(session_id)?;
    let live_session_id = store.cc_live_session_link(session_id)?;
    let assignments = store.cc_session_assignments(session_id)?;
    let assigned_project_id = assignments
        .iter()
        .find(|a| a.agent_id.is_empty())
        .map(|a| a.project_id);
    let live_board_count = match live_session_id {
        Some(id) => Some(store.count_live_boards(id)?),
        None => None,
    };

    // ---- per-thread rollups, keyed by agent_id (None = the main thread), the
    // same keying `session_graph` uses ----
    #[derive(Default)]
    struct Thread {
        tok: Tok,
        cost: f64,
        messages: i64,
        tool_calls: i64,
        models: BTreeMap<String, i64>,
        first_ts: Option<i64>,
        last_ts: Option<i64>,
        /// Every event of this thread, for the active/waiting split. Not
        /// sorted — `active_intervals` sorts.
        event_ts: Vec<i64>,
    }
    impl Thread {
        fn touch(&mut self, ts: i64) {
            self.first_ts = Some(self.first_ts.map_or(ts, |t| t.min(ts)));
            self.last_ts = Some(self.last_ts.map_or(ts, |t| t.max(ts)));
            self.event_ts.push(ts);
        }
    }
    #[derive(Default)]
    struct ModelAcc {
        tok: Tok,
        cost: f64,
        messages: i64,
    }

    let mut threads: BTreeMap<Option<String>, Thread> = BTreeMap::new();
    let mut models: BTreeMap<String, ModelAcc> = BTreeMap::new();
    // name -> (calls, subagent_calls); keyed on the tool NAME alone, never the
    // target, so one Bash row means "Bash", not one row per command.
    let mut tools: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    let mut skills: BTreeMap<String, i64> = BTreeMap::new();

    for m in &messages {
        let cost = row_cost(&prices, m);
        let t = threads.entry(m.agent_id.clone()).or_default();
        t.tok.input += m.input_tokens;
        t.tok.output += m.output_tokens;
        t.tok.cache_read += m.cache_read_tokens;
        t.tok.cache_creation += m.cache_creation_tokens;
        t.cost += cost;
        t.messages += 1;
        *t.models.entry(m.model.clone()).or_insert(0) += 1;
        t.touch(m.ts);

        let a = models.entry(m.model.clone()).or_default();
        a.tok.input += m.input_tokens;
        a.tok.output += m.output_tokens;
        a.tok.cache_read += m.cache_read_tokens;
        a.tok.cache_creation += m.cache_creation_tokens;
        a.cost += cost;
        a.messages += 1;
    }
    for c in &tool_calls {
        let t = threads.entry(c.agent_id.clone()).or_default();
        t.tool_calls += 1;
        t.touch(c.ts);
        let e = tools.entry(c.name.clone()).or_insert((0, 0));
        e.0 += 1;
        if c.agent_id.is_some() {
            e.1 += 1;
        }
        // Same promotion the call tree does: a `Skill` call is named for the
        // skill it ran. A row ingested before migration 22 has no target and so
        // has no name to report — it stays a plain tool row only.
        if c.name == "Skill"
            && let Some(skill) = c.target.as_deref()
        {
            *skills.entry(skill.to_string()).or_insert(0) += 1;
        }
    }

    // A run row supplies a thread's identity; a thread seen only in messages or
    // tool calls still gets an entry, with those fields left None.
    let run_by_id: BTreeMap<&str, &CcAgentRunUpsert> =
        runs.iter().map(|r| (r.agent_id.as_str(), r)).collect();
    for r in &runs {
        threads.entry(Some(r.agent_id.clone())).or_default();
    }

    let stat = |agent_id: Option<&str>, t: Option<&Thread>| {
        let run = agent_id.and_then(|a| run_by_id.get(a));
        CcSessionThreadStat {
            agent_id: agent_id.map(str::to_string),
            agent: run.and_then(|r| r.agent.clone()),
            skill: run.and_then(|r| r.skill.clone()),
            description: run.and_then(|r| r.description.clone()),
            spawn_depth: run.and_then(|r| r.spawn_depth),
            assigned_project_id: agent_id.and_then(|a| {
                assignments
                    .iter()
                    .find(|x| x.agent_id == a)
                    .map(|x| x.project_id)
            }),
            model: t.and_then(|t| top_model(&t.models)),
            messages: t.map_or(0, |t| t.messages),
            tool_calls: t.map_or(0, |t| t.tool_calls),
            tokens: t
                .map(|t| t.tok.to_cc())
                .unwrap_or_else(|| Tok::default().to_cc()),
            total_tokens: t.map_or(0, |t| t.tok.total()),
            est_cost_usd: round4(t.map_or(0.0, |t| t.cost)),
            start: t.and_then(|t| t.first_ts).map(fmt_ts),
            end: t.and_then(|t| t.last_ts).map(fmt_ts),
            // Every thread, not just main: it is the same loop, and a
            // special case for main would be more code, not less.
            active: t.map_or_else(Vec::new, |t| active_intervals(&t.event_ts)),
        }
    };

    let main = stat(None, threads.get(&None));
    let mut agents: Vec<CcSessionThreadStat> = threads
        .iter()
        .filter_map(|(k, t)| k.as_deref().map(|a| stat(Some(a), Some(t))))
        .collect();
    agents.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.agent_id.cmp(&b.agent_id))
    });

    let mut model_stats: Vec<CcSessionModelStat> = models
        .into_iter()
        .map(|(model, a)| CcSessionModelStat {
            model,
            messages: a.messages,
            tokens: a.tok.to_cc(),
            total_tokens: a.tok.total(),
            est_cost_usd: round4(a.cost),
        })
        .collect();
    model_stats.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.model.cmp(&b.model))
    });

    let mut tool_stats: Vec<CcSessionToolStat> = tools
        .into_iter()
        .map(|(name, (calls, subagent_calls))| CcSessionToolStat {
            name,
            calls,
            subagent_calls,
        })
        .collect();
    tool_stats.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));

    let mut skill_stats: Vec<CcSessionSkillStat> = skills
        .into_iter()
        .map(|(name, calls)| CcSessionSkillStat { name, calls })
        .collect();
    skill_stats.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));

    // ---- whole-session totals: every thread, the only additive numbers ----
    let mut all = Tok::default();
    let mut cost = 0.0;
    let mut msg_count = 0;
    for t in threads.values() {
        all.input += t.tok.input;
        all.output += t.tok.output;
        all.cache_read += t.tok.cache_read;
        all.cache_creation += t.tok.cache_creation;
        cost += t.cost;
        msg_count += t.messages;
    }

    let activity = activity_series(&sess, &messages, &tool_calls);
    let dur = match (sess.start_ts, sess.end_ts) {
        (Some(s), Some(e)) if e > s => (e - s) as f64 / 60.0,
        _ => 0.0,
    };

    Ok(Some(CcSessionDetail {
        session_id: session_id.to_string(),
        project: assigned_project_label(store, assigned_project_id)
            .or_else(|| sess.cwd.as_deref().map(short_project)),
        assigned_project_id,
        cwd: sess.cwd,
        git_branch: sess.git_branch,
        entrypoint: sess.entrypoint,
        live_session_id,
        live_board_count,
        start: sess.start_ts.map(fmt_ts),
        end: sess.end_ts.map(fmt_ts),
        duration_minutes: round2(dur),
        used_subagent: sess.used_subagent,
        tokens: all.to_cc(),
        total_tokens: all.total(),
        est_cost_usd: round4(cost),
        messages: msg_count,
        tool_calls: tool_calls.len() as i64,
        agent_runs: runs.len() as i64,
        main,
        agents,
        models: model_stats,
        tools: tool_stats,
        skills: skill_stats,
        activity,
    }))
}

/// [`ACTIVITY_BUCKETS`] evenly-sized buckets over `start_ts..=end_ts`, the last
/// one inclusive of `end_ts` so no event is dropped. Zero-activity buckets are
/// still emitted — a flat gap is signal. A session with no known span, or one
/// whose span is a single instant, is exactly one bucket holding everything.
fn activity_series(
    sess: &CcSessionRecord,
    messages: &[CcMessageRow],
    tool_calls: &[CcToolCallRow],
) -> Vec<CcSessionBucket> {
    let span = match (sess.start_ts, sess.end_ts) {
        (Some(s), Some(e)) if e > s => Some((s, e)),
        _ => None,
    };
    let n = if span.is_some() { ACTIVITY_BUCKETS } else { 1 };
    let idx = |ts: i64| match span {
        // Clamped both ways: an event outside the recorded span (a session row
        // whose start/end predates a later ingest) lands in an end bucket
        // rather than being dropped or panicking.
        Some((s, e)) => (((ts - s).max(0) as i128 * n as i128) / (e - s) as i128)
            .clamp(0, n as i128 - 1) as usize,
        None => 0,
    };
    let mut out: Vec<CcSessionBucket> = (0..n)
        .map(|i| CcSessionBucket {
            start: fmt_ts(match span {
                Some((s, e)) => s + ((e - s) * i as i64) / n as i64,
                None => sess.start_ts.or(sess.end_ts).unwrap_or(0),
            }),
            messages: 0,
            tool_calls: 0,
            total_tokens: 0,
            output_tokens: 0,
        })
        .collect();
    for m in messages {
        let b = &mut out[idx(m.ts)];
        b.messages += 1;
        b.total_tokens +=
            m.input_tokens + m.output_tokens + m.cache_read_tokens + m.cache_creation_tokens;
        b.output_tokens += m.output_tokens;
    }
    for c in tool_calls {
        out[idx(c.ts)].tool_calls += 1;
    }
    out
}

/// The model a thread mostly ran on: most messages, ties broken by name so the
/// answer is stable across runs.
fn top_model(models: &BTreeMap<String, i64>) -> Option<String> {
    models
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(m, _)| m.clone())
}

/// A `--since`/`--until` bound: `YYYY-MM-DD` (midnight UTC) or a full
/// `YYYY-MM-DD[T ]HH:MM:SS` timestamp, to Unix seconds — the unit every cc
/// window compares `ts` in. Anything else is `validation`.
fn parse_scorecard_bound(label: &str, s: &str) -> Result<i64> {
    let bad = || {
        Error::Validation(format!(
            "--{label} must be YYYY-MM-DD or a full timestamp, got {s:?}"
        ))
    };
    let s = s.trim();
    let ok_shape = |t: &str| t.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    let date = s.get(..10).ok_or_else(bad)?;
    if !ok_shape(date) || date.as_bytes()[4] != b'-' || date.as_bytes()[7] != b'-' {
        return Err(bad());
    }
    let ts = if s.len() == 10 {
        parse_ts(&format!("{s}T00:00:00Z"))
    } else if matches!(s.as_bytes()[10], b'T' | b' ') {
        // `parse_ts` reads any offset as UTC; only UTC is honest here.
        if s[11..].contains(['+', '-']) {
            return Err(bad());
        }
        parse_ts(s)
    } else {
        None
    }
    .ok_or_else(bad)?;
    // `parse_ts` is lenient about out-of-range parts (2026-13-45 rolls over);
    // a date that does not round-trip is not a date.
    if fmt_date(ts) != date {
        return Err(bad());
    }
    Ok(ts)
}

/// The `model:` and `effort:` values of a markdown body's YAML frontmatter
/// (surrounding quotes stripped), or `None` when it has no frontmatter.
fn frontmatter_model_effort(body: &str) -> Option<(Option<String>, Option<String>)> {
    let rest = body
        .strip_prefix("---")?
        .strip_prefix('\n')
        .or_else(|| body.strip_prefix("---")?.strip_prefix("\r\n"))?;
    let mut model = None;
    let mut effort = None;
    for line in rest.lines() {
        if line.trim_end() == "---" {
            return Some((model, effort));
        }
        // Top-level keys only: an indented `model:` belongs to a nested map.
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.split(" #").next().unwrap_or(v);
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if v.is_empty() {
            continue;
        }
        match k.trim() {
            "model" => model = Some(v.to_string()),
            "effort" => effort = Some(v.to_string()),
            _ => {}
        }
    }
    // No closing fence: not frontmatter.
    None
}

/// How long after a router decision its session may start and still be
/// joined to it (naru task 2687): the spawn runs right after the decision is
/// logged, and a `claude --bg` session's first transcript line follows within
/// seconds.
pub const ROUTER_JOIN_WINDOW_SECS: i64 = 600;
/// Clock slack before a decision: a session starting this many seconds
/// earlier still joins (both clocks are whole seconds).
const ROUTER_JOIN_SLACK_SECS: i64 = 5;

/// `naru cc router` (naru task 2687): one row per model-router decision.
#[derive(Debug, Clone, Serialize)]
pub struct RouterReport {
    pub rows: Vec<RouterRow>,
    /// Decisions in the window (= rows without `--limit`; counted before it).
    pub decisions: usize,
    /// Decisions in the window joined to a cc session (before `--limit`).
    pub joined: usize,
    /// Decisions in the window whose source is `escalation` (naru task 2692;
    /// before `--limit`): retries one level up, not rubric picks.
    pub escalations: usize,
    /// `parked` lines in the window: retries spent, no session started.
    pub parked: usize,
    pub since: Option<String>,
    pub until: Option<String>,
}

/// One routed dispatch: the decision, its logged outcome, and (when joined)
/// the session it started and how its task went. Session fields are `null`
/// when no session joined. `review_rounds` and `verifier_verdict` are always
/// `null`: no structured verdict is stored anywhere (`docs/model-router.md`
/// "Telemetry").
#[derive(Debug, Clone, Serialize)]
pub struct RouterRow {
    pub task_id: i64,
    pub project_id: Option<i64>,
    pub decided_at: String,
    pub model: Option<String>,
    pub reason: Option<String>,
    pub source: Option<String>,
    pub router_latency_ms: Option<i64>,
    pub costly: bool,
    /// The decision line's `experiment` / `rubric_model` (controlled
    /// exploration, naru task 2688), passed through as logged: `null` on a
    /// line that has none.
    pub experiment: Option<bool>,
    pub rubric_model: Option<String>,
    /// The line's logged `attempt`, so a relay or failed-spawn reuse keeps
    /// its attempt (naru task 2692); a line from before attempts were logged
    /// counts in log order: 1 for the task's first decision, 2 for the next...
    pub attempt: usize,
    /// This session's model came from an escalation, not the rubric (naru
    /// task 2692): an `escalation` line, or a `reused` line carrying one on.
    /// Pick accuracy leaves these rows out.
    pub escalated: bool,
    /// The escalation retried an experiment attempt (naru task 2688): set on
    /// an escalated row whose escalation followed an `experiment: true` line.
    pub after_experiment: bool,
    /// This session's model came from the author's size hint, not the rubric
    /// (naru task 2685): a `hint` line, or a `reused` line carrying one on.
    /// Pick accuracy leaves these rows out too.
    pub hinted: bool,
    /// The log's outcome line for this decision (`done`|`bounced`|`failed`).
    pub outcome: Option<String>,
    pub outcome_status: Option<String>,
    pub outcome_detail: Option<String>,
    pub session_id: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub duration_minutes: Option<f64>,
    pub tokens: Option<CcTokens>,
    pub total_tokens: Option<i64>,
    pub est_cost_usd: Option<f64>,
    pub models_used: Option<Vec<String>>,
    pub agent_runs: Option<i64>,
    /// The scorecard's two task facts for this session ([`Store::cc_task_links`]).
    pub task_done: Option<bool>,
    pub task_requeued: Option<bool>,
    /// Re-queues (`in_progress` -> `todo`/`backlog`) at or after the start
    /// and before the task's next decision.
    pub requeues: Option<i64>,
    /// `attempt == 1`, the task is done and nothing re-queued it.
    pub landed_first_try: Option<bool>,
    /// Moved out of `done` after the session ended.
    pub reopened: Option<bool>,
    /// Later tasks that say they follow this one up ([`Store::cc_follow_up_tasks`]).
    pub follow_up_tasks: Option<Vec<i64>>,
    pub review_rounds: Option<i64>,
    pub verifier_verdict: Option<String>,
}

/// The routed-session outcome record (naru task 2687), derived on every read
/// from the model-router log's `lines` and the cc tables; nothing is stored.
/// A decision for task T at time t joins the earliest unused session whose
/// first prompt links to T ([`Store::cc_task_links`]) and that starts in
/// `[t - 5 s, t + ROUTER_JOIN_WINDOW_SECS)` and before T's next decision; its
/// outcome is T's first outcome line in the same span. `since`/`until` bound
/// the decision time, as the scorecard's bound a run's start. `limit` keeps
/// only the newest N rows (still oldest first); the totals count the whole
/// window, before it.
pub fn router(
    store: &Store,
    lines: &[serde_json::Value],
    since: Option<&str>,
    until: Option<&str>,
    limit: Option<usize>,
) -> Result<RouterReport> {
    let since_ts = since
        .map(|s| parse_scorecard_bound("since", s))
        .transpose()?;
    let until_ts = until
        .map(|s| parse_scorecard_bound("until", s))
        .transpose()?;
    let line_at = |l: &serde_json::Value| l["time"].as_str().and_then(parse_ts);

    // Decisions in log order, each with its attempt, whether its model came
    // from an escalation, and the time of the same task's next decision.
    struct Dec<'a> {
        line: &'a serde_json::Value,
        task_id: i64,
        at: i64,
        attempt: usize,
        escalated: bool,
        after_experiment: bool,
        hinted: bool,
        next_at: Option<i64>,
    }
    let mut decisions: Vec<Dec> = Vec::new();
    let mut last_of_task: HashMap<i64, usize> = HashMap::new();
    for line in lines.iter().filter(|l| l["kind"] == "decision") {
        let (Some(task_id), Some(at)) = (line["task_id"].as_i64(), line_at(line)) else {
            continue;
        };
        let prev = last_of_task.get(&task_id).copied();
        if let Some(i) = prev {
            decisions[i].next_at = Some(at);
        }
        let prev = prev.map(|i| &decisions[i]);
        let attempt = line["attempt"]
            .as_u64()
            .map(|a| a as usize)
            .unwrap_or_else(|| prev.map_or(1, |p| p.attempt + 1));
        let (escalated, after_experiment) = match (line["source"].as_str(), prev) {
            (Some("escalation"), p) => (true, p.is_some_and(|p| p.line["experiment"] == true)),
            (Some("reused"), Some(p)) => (p.escalated, p.after_experiment),
            _ => (false, false),
        };
        let hinted = match (line["source"].as_str(), prev) {
            (Some("hint"), _) => true,
            (Some("reused"), Some(p)) => p.hinted,
            _ => false,
        };
        last_of_task.insert(task_id, decisions.len());
        decisions.push(Dec {
            line,
            task_id,
            at,
            attempt,
            escalated,
            after_experiment,
            hinted,
            next_at: None,
        });
    }

    // Candidate sessions per routed task, oldest start first.
    struct Cand {
        start: i64,
        sid: String,
        link: CcTaskLink,
        end_ts: Option<i64>,
    }
    let mut sessions: HashMap<i64, Vec<Cand>> = HashMap::new();
    for (sid, link) in store.cc_task_links()? {
        if !last_of_task.contains_key(&link.task_id) {
            continue;
        }
        if let Some(s) = store.cc_session(&sid)?
            && let Some(start) = s.start_ts
        {
            sessions.entry(link.task_id).or_default().push(Cand {
                start,
                sid,
                link,
                end_ts: s.end_ts,
            });
        }
    }
    for v in sessions.values_mut() {
        v.sort_by(|a, b| (a.start, &a.sid).cmp(&(b.start, &b.sid)));
    }

    let mut used: HashSet<String> = HashSet::new();
    let mut rows = Vec::new();
    for d in &decisions {
        let end = (d.at + ROUTER_JOIN_WINDOW_SECS).min(d.next_at.unwrap_or(i64::MAX));
        let joined = sessions.get(&d.task_id).and_then(|v| {
            v.iter().find(|c| {
                c.start >= d.at - ROUTER_JOIN_SLACK_SECS && c.start < end && !used.contains(&c.sid)
            })
        });
        if let Some(c) = joined {
            used.insert(c.sid.clone());
        }
        if since_ts.is_some_and(|s| d.at < s) || until_ts.is_some_and(|u| d.at >= u) {
            continue;
        }
        let outcome = lines.iter().find(|l| {
            l["kind"] == "outcome"
                && l["task_id"].as_i64() == Some(d.task_id)
                && line_at(l).is_some_and(|t| t >= d.at && d.next_at.is_none_or(|n| t < n))
        });
        let text = |l: Option<&serde_json::Value>, k: &str| {
            l.and_then(|l| l[k].as_str()).map(str::to_string)
        };
        let mut row = RouterRow {
            task_id: d.task_id,
            project_id: d.line["project_id"].as_i64(),
            decided_at: fmt_store_ts(d.at),
            model: text(Some(d.line), "model"),
            reason: text(Some(d.line), "reason"),
            source: text(Some(d.line), "source"),
            router_latency_ms: d.line["latency_ms"].as_i64(),
            costly: d.line["costly"] == true,
            experiment: d.line["experiment"].as_bool(),
            rubric_model: text(Some(d.line), "rubric_model"),
            attempt: d.attempt,
            escalated: d.escalated,
            after_experiment: d.after_experiment,
            hinted: d.hinted,
            outcome: text(outcome, "outcome"),
            outcome_status: text(outcome, "status"),
            outcome_detail: text(outcome, "detail"),
            session_id: None,
            start: None,
            end: None,
            duration_minutes: None,
            tokens: None,
            total_tokens: None,
            est_cost_usd: None,
            models_used: None,
            agent_runs: None,
            task_done: None,
            task_requeued: None,
            requeues: None,
            landed_first_try: None,
            reopened: None,
            follow_up_tasks: None,
            review_rounds: None,
            verifier_verdict: None,
        };
        if let Some(c) = joined {
            // `naru cc session <id>`'s own figures, so they match it exactly.
            if let Some(detail) = session_detail(store, &c.sid)? {
                let (requeues, reopened) =
                    store.cc_router_task_facts(d.task_id, c.start, d.next_at, c.end_ts)?;
                row.session_id = Some(c.sid.clone());
                row.start = detail.start;
                row.end = detail.end;
                row.duration_minutes = Some(detail.duration_minutes);
                row.tokens = Some(detail.tokens);
                row.total_tokens = Some(detail.total_tokens);
                row.est_cost_usd = Some(detail.est_cost_usd);
                row.models_used = Some(detail.models.into_iter().map(|m| m.model).collect());
                row.agent_runs = Some(detail.agent_runs);
                row.task_done = Some(c.link.done);
                row.task_requeued = Some(c.link.requeued);
                row.requeues = Some(requeues);
                row.landed_first_try = Some(d.attempt == 1 && c.link.done && requeues == 0);
                row.reopened = Some(reopened);
                row.follow_up_tasks = Some(store.cc_follow_up_tasks(d.task_id, c.start)?);
            }
        }
        rows.push(row);
    }
    let joined = rows.iter().filter(|r| r.session_id.is_some()).count();
    let escalations = rows
        .iter()
        .filter(|r| r.source.as_deref() == Some("escalation"))
        .count();
    let parked = lines
        .iter()
        .filter(|l| l["kind"] == "parked")
        .filter_map(line_at)
        .filter(|&t| since_ts.is_none_or(|s| t >= s) && until_ts.is_none_or(|u| t < u))
        .count();
    let decisions = rows.len();
    if let Some(n) = limit {
        rows.drain(..decisions.saturating_sub(n));
    }
    Ok(RouterReport {
        decisions,
        joined,
        escalations,
        parked,
        rows,
        since: since.map(str::to_string),
        until: until.map(str::to_string),
    })
}

/// The model scorecard (mesa task 1514): every subagent run with an
/// attributed agent, plus every session launched as a top-level agent
/// (`cc_sessions.main_agent`, naru task 1773) counted as one run of it, costed and timed from its own messages, grouped by
/// `(agent, model)`, plus the points where an agent definition's `model:` /
/// `effort:` changed. `since`/`until` bound a run's **start** (inclusive /
/// exclusive). Reasoning effort is in no transcript, so it appears only on the
/// change markers, never as a column.
pub fn scorecard(
    store: &Store,
    since: Option<&str>,
    until: Option<&str>,
    agent: Option<&str>,
) -> Result<CcScorecard> {
    let since_ts = since
        .map(|s| parse_scorecard_bound("since", s))
        .transpose()?;
    let until_ts = until
        .map(|s| parse_scorecard_bound("until", s))
        .transpose()?;
    let prices = load_prices()?;

    #[derive(Default)]
    struct Run {
        models: BTreeMap<String, i64>,
        turns: i64,
        tokens: i64,
        cost: f64,
        min_ts: Option<i64>,
        max_ts: Option<i64>,
        link: Option<CcTaskLink>,
    }
    impl Run {
        fn touch(&mut self, ts: i64) {
            self.min_ts = Some(self.min_ts.map_or(ts, |m| m.min(ts)));
            self.max_ts = Some(self.max_ts.map_or(ts, |m| m.max(ts)));
        }
    }

    let task_links = store.cc_task_links()?;
    let mut runs: HashMap<(String, String), (String, Run)> = HashMap::new();
    for (session, agent_id, name) in store.cc_read_attributed_runs()? {
        if agent.is_some_and(|a| a != name) {
            continue;
        }
        let r = Run {
            link: task_links.get(&session).copied(),
            ..Run::default()
        };
        runs.insert((session, agent_id), (name, r));
    }
    // A session launched as a top-level agent (`--agent <name>`, naru task
    // 1773) is one run of that agent: keyed with an empty agent id, which no
    // subagent run has, so the subagent counts above are untouched.
    for (session, name) in store.cc_read_main_agent_sessions(agent)? {
        let r = Run {
            link: task_links.get(&session).copied(),
            ..Run::default()
        };
        runs.insert((session, String::new()), (name, r));
    }

    // Billed responses deduped exactly as `collect_inner` does.
    let mut seen: HashSet<String> = HashSet::new();
    let all_messages = store
        .cc_read_scorecard_messages(agent)?
        .into_iter()
        .chain(store.cc_read_main_agent_messages(agent)?);
    for m in all_messages {
        let agent_id = m.agent_id.clone().unwrap_or_default();
        let Some((_, r)) = runs.get_mut(&(m.session_id.clone(), agent_id)) else {
            continue;
        };
        r.touch(m.ts);
        if !seen.insert(dedupe_key(&m).to_string()) {
            continue;
        }
        *r.models.entry(m.model.clone()).or_default() += 1;
        r.turns += 1;
        r.tokens +=
            m.input_tokens + m.output_tokens + m.cache_read_tokens + m.cache_creation_tokens;
        r.cost += row_cost(&prices, &m);
    }
    let all_tool_ts = store.cc_read_scorecard_tool_ts(agent)?.into_iter().chain(
        store
            .cc_read_main_agent_tool_ts(agent)?
            .into_iter()
            .map(|(session, ts)| (session, String::new(), ts)),
    );
    for (session, agent_id, ts) in all_tool_ts {
        if let Some((_, r)) = runs.get_mut(&(session, agent_id)) {
            r.touch(ts);
        }
    }

    #[derive(Default)]
    struct Group {
        runs: i64,
        cost: f64,
        turns: i64,
        tokens: i64,
        walls: Vec<f64>,
        task_runs: i64,
        task_done: i64,
        task_requeued: i64,
        first: i64,
        last: i64,
    }
    let mut groups: BTreeMap<(String, String), Group> = BTreeMap::new();
    for (_, (name, r)) in runs {
        // A run with no billed response has no model to group under.
        let (Some(model), Some(start), Some(end)) = (top_model(&r.models), r.min_ts, r.max_ts)
        else {
            continue;
        };
        if since_ts.is_some_and(|s| start < s) || until_ts.is_some_and(|u| start >= u) {
            continue;
        }
        let g = groups.entry((name, model)).or_default();
        if g.runs == 0 {
            g.first = start;
            g.last = start;
        }
        g.runs += 1;
        g.cost += r.cost;
        g.turns += r.turns;
        g.tokens += r.tokens;
        g.walls.push((end - start) as f64);
        if let Some(l) = r.link {
            g.task_runs += 1;
            g.task_done += l.done as i64;
            g.task_requeued += l.requeued as i64;
        }
        g.first = g.first.min(start);
        g.last = g.last.max(start);
    }
    let mut rows: Vec<CcScorecardRow> = groups
        .into_iter()
        .map(|((agent, model), mut g)| {
            let n = g.runs as f64;
            g.walls.sort_by(|a, b| a.total_cmp(b));
            let mid = g.walls.len() / 2;
            let median = if g.walls.len() % 2 == 1 {
                g.walls[mid]
            } else {
                (g.walls[mid - 1] + g.walls[mid]) / 2.0
            };
            CcScorecardRow {
                agent,
                model,
                runs: g.runs,
                total_cost: g.cost,
                cost_per_run: g.cost / n,
                turns_per_run: g.turns as f64 / n,
                tokens_per_run: g.tokens as f64 / n,
                wall_secs_per_run: g.walls.iter().sum::<f64>() / n,
                wall_secs_median: median,
                first_run: fmt_store_ts(g.first),
                last_run: fmt_store_ts(g.last),
                task_runs: g.task_runs,
                task_done: g.task_done,
                task_requeued: g.task_requeued,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.agent.cmp(&b.agent).then(b.runs.cmp(&a.runs)));

    // Change markers: walk each agent item's versions oldest to newest.
    let mut model_changes: Vec<CcModelChange> = Vec::new();
    type ModelEffort = (Option<String>, Option<String>);
    let mut prev: Option<(String, ModelEffort)> = None;
    for (name, at, body) in store.library_agent_versions()? {
        if agent.is_some_and(|a| a != name) {
            continue;
        }
        if prev.as_ref().is_some_and(|(n, _)| *n != name) {
            prev = None;
        }
        let Some(cur) = frontmatter_model_effort(&body) else {
            continue;
        };
        let (from_model, from_effort) = match &prev {
            Some((_, p)) => p.clone(),
            None => (None, None),
        };
        // The first version is a marker only when it sets something.
        let first = prev.is_none() && (cur.0.is_some() || cur.1.is_some());
        if first || (prev.is_some() && (from_model != cur.0 || from_effort != cur.1)) {
            model_changes.push(CcModelChange {
                agent: name.clone(),
                at,
                from_model,
                to_model: cur.0.clone(),
                from_effort,
                to_effort: cur.1.clone(),
            });
        }
        prev = Some((name, cur));
    }
    model_changes.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.agent.cmp(&b.agent)));

    Ok(CcScorecard {
        rows,
        model_changes,
        since: since.map(str::to_string),
        until: until.map(str::to_string),
    })
}

/// First dash-group of a session UUID — enough to recognise, short enough to
/// sit in a graph node.
fn short_session(session_id: &str) -> String {
    session_id
        .split('-')
        .next()
        .unwrap_or(session_id)
        .to_string()
}

// ---- node full text (`mesa cc text`,
//      `GET /api/cc/sessions/{id}/nodes/{node}/text`) ----

/// One graph node's full, uncapped body, read on demand from the transcript
/// the node came from (task 803).
///
/// **The one read that leaves the db.** Every other dashboard surface answers
/// from `cc_*` alone, and the previews stored there are deliberately bounded
/// and sanitized (`sanitize_capped`, [`TARGET_MAX_CHARS`]) — the whole Bash
/// command, the whole `Write` content, the whole subagent prompt are not in
/// the database and never were. So "show me all of it" has to reopen the
/// `.jsonl`, exactly the carve-out [`live`] already takes.
///
/// The pointer that makes it one file read instead of a scan of thousands is
/// `cc_node_files`, written at ingest from the path the walker already had.
///
/// Errors, deliberately distinct:
/// * `validation` — `"session"` (a thread, not a turn: nothing to show), or an
///   id whose prefix is not one this graph mints.
/// * `not_found` — the id parses but no row in this session backs it.
/// * `unavailable` — the row is there but its transcript is not: no
///   `cc_node_files` pointer, a file since deleted, or a line no longer in it.
///   The code scoped to "depends on something outside mesa".
///
/// The returned `text` is **untrusted model-authored text**, uncapped and
/// unsanitized because raw is the entire point here. Every caller must render
/// it as data, never as instructions and never as markup.
pub fn node_text(store: &Store, session_id: &str, node_id: &str) -> Result<CcNodeText> {
    let target = resolve_node(store, session_id, node_id)?;
    let body = read_node_body(store, session_id, &target)?;
    Ok(CcNodeText {
        node_id: node_id.to_string(),
        kind: target.kind,
        name: target.name,
        model: target.model,
        ts: target.ts,
        text: body,
        format: match target.kind {
            CcGraphNodeKind::Response | CcGraphNodeKind::Prompt => CcNodeTextFormat::Text,
            _ => CcNodeTextFormat::Json,
        },
    })
}

/// What a node id resolved to: which thread's transcript holds it, which
/// identifier to scan that file for, and the metadata the graph would have
/// shown beside it.
struct NodeTarget {
    kind: CcGraphNodeKind,
    name: String,
    model: Option<String>,
    ts: Option<String>,
    /// `""` for the main thread — the `cc_node_files` key.
    agent_id: String,
    /// What to look for in the transcript.
    ident: NodeIdent,
}

/// The identifier [`read_node_body`] scans a transcript line for.
enum NodeIdent {
    /// A line `uuid`, whose assistant prose is the body.
    Message(String),
    /// A line `uuid`, whose human turn is the body.
    Prompt(String),
    /// A `tool_use` block id, whose whole `input` is the body.
    ToolUse(String),
}

/// Parse `node_id` and find the row backing it. Session-scoped reads only —
/// an id from another session is `not_found` here, so a node id can never be
/// used to read across sessions.
fn resolve_node(store: &Store, session_id: &str, node_id: &str) -> Result<NodeTarget> {
    // `session` is a real node kind and a real id — it just has no turn of its
    // own to show, which is a different answer from "no such node".
    if node_id == "session" {
        return Err(Error::Validation(
            "the session node has no text of its own; pick a prompt, response, tool or agent node"
                .into(),
        ));
    }
    let Some((prefix, rest)) = node_id.split_once(':') else {
        return Err(Error::Validation(format!(
            "unknown node id {node_id}: expected one of session, prompt:<uuid>, \
             msg:<uuid>, tool:<tool_use_id>, agent:<agent_id>"
        )));
    };
    match prefix {
        "msg" => {
            let m = store
                .cc_session_messages(session_id)?
                .into_iter()
                .find(|m| m.uuid == rest)
                .ok_or_else(|| {
                    Error::NotFound(format!("no node {node_id} in session {session_id}"))
                })?;
            Ok(NodeTarget {
                kind: CcGraphNodeKind::Response,
                name: "Response".into(),
                model: Some(m.model.clone()),
                ts: Some(fmt_ts(m.ts)),
                agent_id: m.agent_id.clone().unwrap_or_default(),
                ident: NodeIdent::Message(m.uuid),
            })
        }
        "prompt" => {
            let p = store
                .cc_session_prompts(session_id)?
                .into_iter()
                .find(|p| p.uuid == rest)
                .ok_or_else(|| {
                    Error::NotFound(format!("no node {node_id} in session {session_id}"))
                })?;
            Ok(NodeTarget {
                kind: CcGraphNodeKind::Prompt,
                name: "Prompt".into(),
                model: None,
                ts: Some(fmt_ts(p.ts)),
                // `cc_prompts` is main-thread only, by construction.
                agent_id: String::new(),
                ident: NodeIdent::Prompt(p.uuid),
            })
        }
        "tool" => tool_target_node(store, session_id, node_id, rest),
        "agent" => {
            // A subagent's body is the `Task` call that spawned it: the whole
            // prompt it was given. That call is a tool row in the *parent*
            // thread, so this hands off to the tool path rather than opening
            // the subagent's own transcript.
            let run = store
                .cc_session_agent_runs(session_id)?
                .into_iter()
                .find(|r| r.agent_id == rest)
                .ok_or_else(|| {
                    Error::NotFound(format!("no node {node_id} in session {session_id}"))
                })?;
            let tool_use_id = run.tool_use_id.ok_or_else(|| {
                Error::Unavailable(format!(
                    "subagent {rest} has no recorded spawning tool call \
                     (its `.meta.json` sidecar was missing or unreadable)"
                ))
            })?;
            let mut t = tool_target_node(store, session_id, node_id, &tool_use_id)?;
            // Keep the *agent's* identity on the answer — the body is the
            // spawn call, but the node the caller asked about is the run.
            t.kind = CcGraphNodeKind::Agent;
            t.name = run
                .agent
                .or(run.skill)
                .unwrap_or_else(|| format!("agent {rest}"));
            Ok(t)
        }
        _ => Err(Error::Validation(format!(
            "unknown node id {node_id}: expected one of session, prompt:<uuid>, \
             msg:<uuid>, tool:<tool_use_id>, agent:<agent_id>"
        ))),
    }
}

/// The `tool:`-backed half of [`resolve_node`], shared by a tool/skill node
/// and by the agent node that borrows its spawning call.
fn tool_target_node(
    store: &Store,
    session_id: &str,
    node_id: &str,
    tool_use_id: &str,
) -> Result<NodeTarget> {
    let c = store
        .cc_session_tool_calls(session_id)?
        .into_iter()
        .find(|c| c.tool_use_id == tool_use_id)
        .ok_or_else(|| Error::NotFound(format!("no node {node_id} in session {session_id}")))?;
    // Same promotion rule as the graph: a `Skill` call is its own kind,
    // labelled with the skill rather than the word "Skill".
    let is_skill = c.name == "Skill" && c.target.is_some();
    Ok(NodeTarget {
        kind: if is_skill {
            CcGraphNodeKind::Skill
        } else {
            CcGraphNodeKind::Tool
        },
        name: if is_skill {
            c.target.clone().unwrap_or_default()
        } else {
            c.name.clone()
        },
        model: None,
        ts: Some(fmt_ts(c.ts)),
        agent_id: c.agent_id.clone().unwrap_or_default(),
        ident: NodeIdent::ToolUse(c.tool_use_id),
    })
}

/// Open the transcript this thread was read from and pull the full body out.
///
/// Two files may be tried: the thread's own pointer, then the session's
/// main-thread pointer. The fallback covers a row whose thread predates
/// `cc_node_files` (or whose file moved) while the session's main transcript
/// is still on disk — cheap, bounded at two reads, and it can only ever widen
/// what resolves, never what is allowed.
fn read_node_body(store: &Store, session_id: &str, target: &NodeTarget) -> Result<String> {
    let mut tried: Vec<String> = Vec::new();
    for agent_id in [target.agent_id.as_str(), ""] {
        if tried.iter().any(|a| a == agent_id) {
            continue;
        }
        tried.push(agent_id.to_string());
        let Some(path) = store.cc_node_file(session_id, agent_id)? else {
            continue;
        };
        let path = transcript_path(&path)?;
        let Ok(bytes) = fs::read(&path) else { continue };
        if let Some(body) = scan_for_body(&bytes, &target.ident) {
            return Ok(body);
        }
    }
    Err(Error::Unavailable(format!(
        "the transcript backing this node is no longer readable \
         (session {session_id}); Claude Code may have deleted it"
    )))
}

/// The sole chokepoint for turning a stored `cc_node_files.path` into a file
/// mesa will open. A path is a *cursor-era observation*, not a capability: it
/// is whatever the walker recorded, under whatever `MESA_CC_PROJECTS_DIR` /
/// `CLAUDE_CONFIG_DIR` was set at the time. Anything that does not canonicalize
/// to a descendant of the CURRENT [`projects_dir`] is refused rather than read
/// — the same posture as `files::safe_path`, and the reason this route cannot
/// be turned into an arbitrary-file reader by a doctored row.
fn transcript_path(stored: &str) -> Result<PathBuf> {
    let root = projects_dir()
        .and_then(|r| fs::canonicalize(r).ok())
        .ok_or_else(|| Error::Unavailable("no readable Claude Code transcript directory".into()))?;
    let candidate = fs::canonicalize(stored)
        .map_err(|_| Error::Unavailable(format!("transcript {stored} is no longer on disk")))?;
    if !candidate.starts_with(&root) {
        return Err(Error::Validation(format!(
            "refusing to read {stored}: outside the transcript directory"
        )));
    }
    Ok(candidate)
}

/// Scan a transcript's bytes line by line for `ident` and return the full
/// body. Line-at-a-time and short-circuiting: a transcript runs to tens of
/// megabytes, and only one of its lines matters.
fn scan_for_body(bytes: &[u8], ident: &NodeIdent) -> Option<String> {
    for line in bytes.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Cheap pre-filter: the identifier is a literal substring of any line
        // that could match, so the JSON parse (the expensive half) only runs
        // on the handful of lines that mention it.
        let needle = match ident {
            NodeIdent::Message(u) | NodeIdent::Prompt(u) => u,
            NodeIdent::ToolUse(t) => t,
        };
        if !line.contains(needle.as_str()) {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawLine>(line) else {
            continue;
        };
        match ident {
            NodeIdent::Message(uuid) => {
                if raw.uuid.as_deref() != Some(uuid.as_str()) {
                    continue;
                }
                if let Some(t) = raw.message.as_ref().and_then(|m| m.assistant_text_raw()) {
                    return Some(t);
                }
            }
            NodeIdent::Prompt(uuid) => {
                if raw.uuid.as_deref() != Some(uuid.as_str()) {
                    continue;
                }
                if let Some(t) = human_prompt_raw(&raw, true) {
                    return Some(t);
                }
            }
            NodeIdent::ToolUse(id) => {
                let Some(content) = raw.message.as_ref().and_then(|m| m.content.as_ref()) else {
                    continue;
                };
                let Some(blocks) = content.as_array() else {
                    continue;
                };
                for b in blocks {
                    if b.get("id").and_then(|i| i.as_str()) != Some(id.as_str()) {
                        continue;
                    }
                    let input = b.get("input")?;
                    // The whole payload, pretty-printed: this is the payoff —
                    // the entire Bash command, the entire `Write` content, the
                    // entire `Task` prompt, none of which is in the db.
                    return serde_json::to_string_pretty(input).ok();
                }
            }
        }
    }
    None
}

// ---- session chat (the Agent sidebar's rendered view, task 814) ----

/// Default cap on the turns one [`session_chat`] call returns, newest kept.
pub const CHAT_TURN_LIMIT: usize = 200;

/// How much of a transcript's **tail** [`session_chat`] parses. A transcript
/// reaches tens of megabytes (21 MB, measured on the real corpus) and this
/// read is a 3-second poll behind an open chat pane, so parsing whole files
/// would burn CPU proportional to session age on every tick. A window bounds
/// that cost by *bytes read* — which is the cost — where the turn limit alone
/// could not: dropping turns after parsing them saves nothing.
///
/// **On a long session this, not `CHAT_TURN_LIMIT`, is the operative bound**,
/// and by a wide margin: transcript bytes are dominated by tool *results*,
/// which produce no turn at all. Measured over the six largest real
/// transcripts (21.2 down to 8.2 MB), 2 MiB yielded 18-84 turns — never
/// close to 200. So the chat view shows roughly the last few dozen exchanges
/// of a long session whatever `limit` says, and `truncated` is how it admits
/// that. Reading back by turn count instead would mean reading most of a 21 MB
/// file on every 3-second tick, which is the cost this exists to avoid.
/// A transcript smaller than this is read whole and `truncated` is false.
const CHAT_TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// The ceiling [`read_tail`] will grow its window to when the window lands
/// *inside a single line*. One transcript line can itself be megabytes (a
/// large tool result; the real corpus holds a 2.59 MB one), and a window
/// holding no complete line yields no turns at all — a blank chat pane for a
/// session that is talking perfectly well. Above every transcript observed
/// (21.2 MB), so in practice this means "read the whole file rather than
/// answer nothing"; it is a bound, not a budget, and only a pathological tail
/// ever reaches it.
const CHAT_TAIL_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// One session's conversation, read **live from its transcript file** rather
/// than from the `cc_*` tables (task 814) — one of the four reads to do so,
/// beside [`live`], [`node_text`] and [`session_pulse`], and for two of their
/// reasons at once:
/// the newest turns of a running session are younger than any ingest, and the
/// bodies a chat window renders were deliberately never stored (a stored
/// preview is 200 sanitized characters).
///
/// Consequently it takes no [`Store`] and runs no [`sync`] — a full tree walk
/// under the API's store lock is not something a poll may do — and it answers
/// for a session mesa spawned moments ago that has never been ingested.
///
/// `session_id` is caller input and is used to *build* a path, so it is
/// validated to the id charset first ([`Error::Validation`]) and the result
/// still goes through [`transcript_path`]. A session with no transcript on
/// disk is [`Error::Unavailable`] — the code already scoped to "the row is
/// fine, the Claude-Code-managed file is not".
///
/// Turns come out in **file order**, which is chronological: a transcript is
/// append-only. Within one assistant line the prose is emitted before that
/// line's tool calls — the same `response`-before-`tool` rule
/// [`session_graph`] applies at an equal timestamp.
pub fn session_chat(session_id: &str, limit: usize) -> Result<CcSessionChat> {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(Error::Validation(format!("not a session id: {session_id}")));
    }
    let path = find_transcript(session_id).ok_or_else(|| {
        Error::Unavailable(format!("no transcript on disk for session {session_id}"))
    })?;
    let path = transcript_path(&path.to_string_lossy())?;
    let (text, windowed) = read_tail(&path, CHAT_TAIL_BYTES)?;

    let mut turns = chat_turns(&text, true);
    let pending_question = pending_ask(&text);
    let dropped = turns.len().saturating_sub(limit);
    if dropped > 0 {
        turns.drain(..dropped);
    }
    Ok(CcSessionChat {
        session_id: session_id.to_string(),
        turns,
        truncated: windowed || dropped > 0,
        pending_question,
    })
}

/// One **subagent**'s conversation, read live off its own transcript — the
/// read-only child pane the Agents panel opens when a subagent card is tapped
/// (mesa task 1278). The sibling of [`session_chat`], and deliberately the
/// same [`CcSessionChat`] shape: a child pane renders through the main chat's
/// own renderer, so a second type would buy the page nothing and cost it a
/// second code path.
///
/// Like [`session_chat`] it takes no [`Store`] and runs no [`sync`]: a
/// subagent's newest turns are younger than any ingest, and this backs a poll.
/// The route it serves echoes that gate exactly.
///
/// **The read is session-scoped.** `agent_id` is looked for only under
/// `<slug>/<session_id>/subagents/`, so a subagent id belonging to a
/// *different* session does not resolve here — the `resolve_node` posture,
/// and the reason this is not a "read any transcript by name" route.
///
/// Both ids are caller input used to *build* a path, so both are validated to
/// the id charset before any filesystem call ([`Error::Validation`]) and the
/// result still goes through [`transcript_path`], the traversal chokepoint.
///
/// Unlike [`session_chat`] this passes `skip_sidechain: false` to
/// [`chat_turns`]: **every** line of a subagent transcript is a sidechain
/// line, so filtering them is what would empty the pane.
///
/// `pending_question` is always `None`: a subagent has no chooser a reader
/// could answer and no PTY to answer it through — this pane is read-only.
pub fn subagent_chat(session_id: &str, agent_id: &str, limit: usize) -> Result<CcSessionChat> {
    for (what, id) in [("session id", session_id), ("subagent id", agent_id)] {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(Error::Validation(format!("not a {what}: {id}")));
        }
    }
    let path = find_subagent_transcript(session_id, agent_id).ok_or_else(|| {
        Error::Unavailable(format!(
            "no transcript on disk for subagent {agent_id} of session {session_id}"
        ))
    })?;
    let path = transcript_path(&path.to_string_lossy())?;
    let (text, windowed) = read_tail(&path, CHAT_TAIL_BYTES)?;

    let mut turns = chat_turns(&text, false);
    let dropped = turns.len().saturating_sub(limit);
    if dropped > 0 {
        turns.drain(..dropped);
    }
    Ok(CcSessionChat {
        session_id: session_id.to_string(),
        turns,
        truncated: windowed || dropped > 0,
        pending_question: None,
    })
}

/// One subagent run's transcript:
/// `<projects_dir>/*/<session_id>/subagents/<agent_id>.jsonl`.
///
/// The project slug is unknown here for [`find_transcript`]'s reason — it
/// encodes the session's cwd, which the caller does not hold — so every slug
/// directory is probed, the same shape `agents::subagent_children` walks. The
/// session id is part of the probed path rather than something checked
/// afterwards, which is what makes the read session-scoped.
fn find_subagent_transcript(session_id: &str, agent_id: &str) -> Option<PathBuf> {
    let root = projects_dir()?;
    let file = format!("{agent_id}.jsonl");
    for entry in fs::read_dir(&root).ok()?.flatten() {
        let candidate = entry.path().join(session_id).join("subagents").join(&file);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The `AskUserQuestion` call this window ends on **unanswered**, if any (task
/// 866) — the one thing in a chat pane a reader can act on rather than watch.
///
/// A call is answered when a later line carries a `tool_result` for its
/// `tool_use_id`; the *last* unanswered one wins, because a session asks one
/// question at a time and everything before it is history. Read from the same
/// window the turns are, so a question older than the window is not offered —
/// which is right: a client that answered it would be typing at a chooser
/// that closed long ago.
///
/// Both the labels and the questions are model-authored text bound for a
/// button, so each goes through [`sanitize_capped`] exactly as a tool target
/// does. The tool's `preview` is dropped: it is unbounded, and this payload is
/// a 3-second poll.
fn pending_ask(text: &str) -> Option<CcChatAsk> {
    let mut asked: Vec<CcChatAsk> = Vec::new();
    let mut answered: HashSet<String> = HashSet::new();
    for line in text.lines() {
        let Ok(raw) = serde_json::from_str::<RawLine>(line.trim()) else {
            continue;
        };
        if raw.is_sidechain == Some(true) {
            continue;
        }
        let Some(blocks) = raw
            .message
            .as_ref()
            .and_then(|m| m.content.as_ref())
            .and_then(|c| c.as_array())
        else {
            continue;
        };
        for b in blocks {
            match b.get("type").and_then(|t| t.as_str()) {
                Some("tool_result") => {
                    if let Some(id) = b.get("tool_use_id").and_then(|i| i.as_str()) {
                        answered.insert(id.to_string());
                    }
                }
                Some("tool_use") if b.get("name").and_then(|n| n.as_str()) == Some(ASK_TOOL) => {
                    let (Some(id), Some(questions)) = (
                        b.get("id").and_then(|i| i.as_str()),
                        b.get("input")
                            .and_then(|i| i.get("questions"))
                            .and_then(|q| q.as_array()),
                    ) else {
                        continue;
                    };
                    asked.push(CcChatAsk {
                        id: id.to_string(),
                        questions: questions.iter().map(chat_question).collect(),
                    });
                }
                _ => {}
            }
        }
    }
    asked
        .into_iter()
        .filter(|a| !answered.contains(&a.id))
        // A call with nothing to click is not something a reader can answer.
        .rfind(|a| a.questions.iter().any(|q| !q.options.is_empty()))
}

/// The tool a session asks its multiple-choice questions with. Named once:
/// the name is Claude Code's, not mesa's, and this is the only place mesa
/// reads one tool by name.
const ASK_TOOL: &str = "AskUserQuestion";

/// One `questions[]` entry of an [`ASK_TOOL`] input, leniently — a field this
/// build does not find becomes empty rather than dropping the question, the
/// same rule the rest of this parser follows.
fn chat_question(raw: &serde_json::Value) -> CcChatQuestion {
    let field = |key: &str| {
        raw.get(key)
            .and_then(|v| v.as_str())
            .and_then(sanitize_capped)
            .unwrap_or_default()
    };
    CcChatQuestion {
        question: field("question"),
        header: field("header"),
        multi_select: raw
            .get("multiSelect")
            .and_then(|m| m.as_bool())
            .unwrap_or(false),
        options: raw
            .get("options")
            .and_then(|o| o.as_array())
            .map(|options| {
                options
                    .iter()
                    .filter_map(|o| {
                        let label = o.get("label").and_then(|l| l.as_str())?;
                        Some(CcChatOption {
                            // An option with no label is nothing a reader
                            // could recognise, so it is dropped rather than
                            // rendered as a blank button.
                            label: sanitize_capped(label)?,
                            description: o
                                .get("description")
                                .and_then(|d| d.as_str())
                                .and_then(sanitize_capped)
                                .unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// Fold one transcript's text into ordered chat turns. Split out from
/// [`session_chat`] so the whole line-classification policy — which lines are
/// a human turn, which are the assistant's, which are neither — is unit
/// testable against literal transcript lines rather than only through a file.
///
/// `skip_sidechain` is the one thing the two callers disagree on, and it is
/// the whole difference between them (mesa task 1278): a **session**'s
/// transcript may carry a sidechain line that belongs to a subagent's own
/// file, while in a **subagent**'s transcript every line is one — so reading
/// one of those with the filter on yields an empty conversation, not a short
/// one. Same posture as [`subagent_from_text`] beside [`pulse_from_text`].
fn chat_turns(text: &str, skip_sidechain: bool) -> Vec<CcChatTurn> {
    let mut turns: Vec<CcChatTurn> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawLine>(line) else {
            continue;
        };
        // A subagent's turns belong to its own transcript and its own reader;
        // the same main-thread-only rule `cc_prompts` keeps. (Sidechain lines
        // are not written to this file, so this is a guard, not a filter.)
        // That reader is `subagent_chat`, and it passes `false`.
        if skip_sidechain && raw.is_sidechain == Some(true) {
            continue;
        }
        let Some(uuid) = raw.uuid.clone() else {
            continue;
        };
        if let Some(text) = human_prompt_raw(&raw, skip_sidechain) {
            turns.push(CcChatTurn {
                id: uuid,
                kind: CcChatTurnKind::Prompt,
                ts: raw.timestamp.clone(),
                model: None,
                name: None,
                text,
            });
            continue;
        }
        // Assistant turns are read off `type` rather than off the shape of
        // `message`, which is not enough on its own: Claude Code writes its
        // own injections (a skill body, hook output, a caveat banner) as
        // `user` lines whose content is an array of `text` blocks — exactly
        // what `assistant_text_raw` reads — so a shape test alone renders an
        // injected skill body as something the assistant said.
        if raw.kind.as_deref() != Some("assistant") {
            continue;
        }
        let Some(msg) = raw.message.as_ref() else {
            continue;
        };
        if let Some(text) = msg.assistant_text_raw() {
            turns.push(CcChatTurn {
                id: uuid,
                kind: CcChatTurnKind::Response,
                ts: raw.timestamp.clone(),
                model: msg.model.clone(),
                name: None,
                text,
            });
        }
        for (id, name, _caller, target) in msg.tool_uses() {
            turns.push(CcChatTurn {
                id,
                kind: CcChatTurnKind::Tool,
                ts: raw.timestamp.clone(),
                model: None,
                name: Some(name),
                // Bounded on purpose: a chat row says *that* a call happened
                // and what it acted on. The whole input is `cc text`'s job.
                text: target.unwrap_or_default(),
            });
        }
    }
    turns
}

/// The tail [`session_pulse`] reads — two orders of magnitude under
/// [`CHAT_TAIL_BYTES`] on purpose. The chat window backs **one** open pane;
/// the pulse runs for **every** session in the agents list on every poll of
/// it, so its cost is multiplied by the session count and paid again every
/// couple of seconds. All it has to find is the newest assistant line, which
/// on a live session is within a few KB of EOF; 256 KiB is slack for a tail
/// full of large tool results, not a budget it expects to spend.
const PULSE_TAIL_BYTES: u64 = 256 * 1024;

/// What one running session is saying and how full its context is — the two
/// mesa-derived fields the Agents sidebar row shows (task 869).
#[derive(Debug, Default, PartialEq)]
pub struct SessionPulse {
    /// The assistant's newest prose, sanitized and capped by
    /// [`sanitize_capped`].
    pub last_response: Option<String>,
    /// The newest assistant message's occupied context window.
    pub context_tokens: Option<i64>,
    /// The model the newest assistant message that names one ran on — the
    /// model this session is running on **now**, not a list: a session may
    /// switch models mid-conversation, and the card reports the current one.
    pub model: Option<String>,
    /// The in-progress entry of the newest `TodoWrite` call (its
    /// `activeForm`) — what the session says it is doing. `None` when the
    /// newest `TodoWrite` had nothing in progress, or there is none in the
    /// window (mesa task 1484).
    pub todo_active: Option<String>,
    /// The newest `description` any non-`TodoWrite` tool call carried
    /// (`Bash`, `Agent`, …).
    pub tool_doing: Option<String>,
    /// `Bash` calls dispatched and not yet answered, oldest first.
    pub pending_bash: Vec<PendingBash>,
    /// When the line that set `todo_active` was written, in Naru's stored
    /// timestamp text (`YYYY-MM-DD HH:MM:SS` UTC). `None` without a timestamp.
    pub todo_active_at: Option<String>,
    /// Likewise for the line that set `tool_doing`.
    pub tool_doing_at: Option<String>,
    /// The newest [`PULSE_STEPS`] main-thread tool calls, oldest first.
    pub recent_steps: Vec<PulseStep>,
}

/// How many recent steps a [`SessionPulse`] keeps.
const PULSE_STEPS: usize = 5;
/// Character cap on one recent step's text (tighter than
/// [`TARGET_MAX_CHARS`]: it is a trail, not a preview).
const PULSE_STEP_CHARS: usize = 120;

/// One tool call in a session's recent trail.
#[derive(Debug, Default, PartialEq, Clone)]
pub struct PulseStep {
    pub text: String,
    pub at: Option<String>,
}

/// A transcript timestamp (`2026-09-01T07:00:00.123Z`) as Naru's stored text
/// (`2026-09-01 07:00:00`). `None` when it does not have that shape.
fn naru_ts(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    parse_ts(s)?;
    Some(format!("{} {}", s.get(0..10)?, s.get(11..19)?))
}

/// Cut already-sanitized text to [`PULSE_STEP_CHARS`] characters, `…` marking
/// the cut.
fn cap_step(text: String) -> String {
    if text.chars().count() <= PULSE_STEP_CHARS {
        return text;
    }
    let mut out: String = text.chars().take(PULSE_STEP_CHARS - 1).collect();
    out.push('…');
    out
}

/// One session's pulse, read **live off its transcript** — the fourth read to
/// go to the files rather than the `cc_*` tables, beside [`live`],
/// [`node_text`] and [`session_chat`], and for [`live`]'s reason: what a
/// session said seconds ago is younger than any ingest, and this backs a
/// 3-second poll on a *running* session.
///
/// **Fails open in every direction** — an unknown session, no transcript on
/// disk, an unreadable file, a window holding no assistant line and a session
/// that has never carried usage all answer an all-`None` [`SessionPulse`],
/// never an error. It hangs off the agents endpoints and off the list the
/// queue watcher reads: neither may be turned into a failure by a missing file.
pub fn session_pulse(session_id: &str) -> SessionPulse {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return SessionPulse::default();
    }
    let Some(path) = find_transcript(session_id) else {
        return SessionPulse::default();
    };
    let Ok((text, _)) = read_tail(&path, PULSE_TAIL_BYTES) else {
        return SessionPulse::default();
    };
    pulse_from_text(&text)
}

/// Pure half of [`session_pulse`]: fold a transcript window into the newest
/// assistant prose and the newest occupied context. Split out so the
/// line-classification rule is unit-testable against literal lines, like
/// [`chat_turns`].
///
/// The two answers come from **independently** chosen lines: a session's
/// newest message is routinely a tool call, which carries usage but no prose,
/// while the reply before it carries the prose. Taking both off one line would
/// blank whichever half that line lacks.
///
/// "Assistant" is [`chat_turns`]' rule exactly — `type == "assistant"` plus
/// [`RawMessage::assistant_text_raw`] — because Claude Code writes its own
/// injections (hook output, a skill body, a caveat banner) as `user` lines
/// whose content is an array of `text` blocks, and a shape test alone would
/// report one of those as something the agent said.
fn pulse_from_text(text: &str) -> SessionPulse {
    let mut pulse = SessionPulse::default();
    let mut pending: PendingCalls = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        fold_notification(&mut pending, line);
        let Ok(raw) = serde_json::from_str::<RawLine>(line) else {
            continue;
        };
        // A subagent's turns are its own; the same main-thread-only rule
        // `chat_turns` keeps.
        if raw.is_sidechain == Some(true) {
            continue;
        }
        let Some(msg) = raw.message.as_ref() else {
            continue;
        };
        fold_pending(
            &mut pending,
            raw.kind.as_deref(),
            raw.timestamp.as_deref().and_then(parse_ts),
            msg,
        );
        if raw.kind.as_deref() != Some("assistant") {
            continue;
        }
        if let Some(prose) = msg.assistant_text() {
            pulse.last_response = Some(prose);
        }
        let at = naru_ts(raw.timestamp.as_deref());
        for d in msg.tool_details() {
            let step = d
                .description
                .clone()
                .or_else(|| d.active_form.clone())
                .or_else(|| d.command_head.clone())
                .unwrap_or_else(|| d.name.clone());
            pulse.recent_steps.push(PulseStep {
                text: cap_step(step),
                at: at.clone(),
            });
            if d.name == "TodoWrite" {
                pulse.todo_active = d.active_form;
                pulse.todo_active_at = at.clone();
            } else if d.description.is_some() {
                pulse.tool_doing = d.description;
                pulse.tool_doing_at = at.clone();
            }
        }
        if let Some(u) = msg.usage.as_ref() {
            // Input side only: the context window is the size of the newest
            // request, not of the whole conversation and not of the reply.
            pulse.context_tokens =
                Some(u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens);
        }
        if let Some(model) = msg.model.as_ref() {
            pulse.model = Some(model.clone());
        }
    }
    pulse.pending_bash = pending.into_iter().map(|(_, _, p)| p).collect();
    let excess = pulse.recent_steps.len().saturating_sub(PULSE_STEPS);
    pulse.recent_steps.drain(..excess);
    pulse
}

/// The head [`subagent_pulse`] reads to find a run's start: its first line.
/// Generous only because that line is the prompt the subagent was given,
/// which can itself be long — the loop stops at the first line that parses.
const SUBAGENT_HEAD_BYTES: u64 = 64 * 1024;

/// What one **subagent** run is doing — the sidechain twin of
/// [`SessionPulse`] (mesa task 1277), read off a single
/// `subagents/agent-*.jsonl` file rather than off a session's main
/// transcript.
///
/// It is a separate reader rather than [`pulse_from_text`] with a flag
/// because that one skips `is_sidechain` lines on purpose (a subagent's turns
/// are not the session's), and every line in one of these files is a
/// sidechain line — reusing it would read every subagent as silent.
#[derive(Debug, Default, PartialEq)]
pub struct SubagentPulse {
    /// The newest assistant line's prose, else the tool that message called
    /// (`Bash`, `Read`, …) — the last thing this subagent did. Sanitized and
    /// capped by [`sanitize_capped`] like any other transcript-derived string.
    pub detail: Option<String>,
    /// The newest assistant message's occupied context window, the same
    /// `input + cache_read + cache_creation` figure [`SessionPulse`] reports.
    pub context_tokens: Option<i64>,
    /// When the run started, as mesa's own stored timestamp text: the first
    /// line's `timestamp`, else the file's birth time.
    pub started_at: Option<String>,
    /// The model the newest assistant message that names one ran on, the same
    /// "what it is running on now" figure [`SessionPulse`] reports.
    pub model: Option<String>,
    /// `Bash` calls this run dispatched and has not seen answered, oldest
    /// first (mesa task 1484) — the fallback source of a live shell's command
    /// when the parent session has none pending.
    pub pending_bash: Vec<PendingBash>,
}

/// One subagent transcript's pulse. **Fails open in every direction** — an
/// unreadable, truncated or empty file answers an all-`None` pulse and never
/// an error, for [`session_pulse`]'s reason: this hangs off the agents
/// endpoints' poll and must not turn a missing file into a failed request.
pub(crate) fn subagent_pulse(path: &Path) -> SubagentPulse {
    let mut pulse = match read_tail(path, PULSE_TAIL_BYTES) {
        Ok((text, _)) => subagent_from_text(&text),
        Err(_) => SubagentPulse::default(),
    };
    pulse.started_at = subagent_started_at(path);
    pulse
}

/// Pure half of [`subagent_pulse`]: fold a transcript window into what the
/// run last did and the context it holds. Split out so the line rule is
/// unit-testable against literal lines, like [`pulse_from_text`].
///
/// Unlike that one the two answers come from the **same** line where it has
/// both, because "the last thing it did" is one event: the newest assistant
/// message's prose if it said anything, otherwise the tool it called.
fn subagent_from_text(text: &str) -> SubagentPulse {
    let mut pulse = SubagentPulse::default();
    let mut pending: PendingCalls = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        fold_notification(&mut pending, line);
        let Ok(raw) = serde_json::from_str::<RawLine>(line) else {
            continue;
        };
        let Some(msg) = raw.message.as_ref() else {
            continue;
        };
        // No `is_sidechain` filter, deliberately: every line here is one.
        fold_pending(
            &mut pending,
            raw.kind.as_deref(),
            raw.timestamp.as_deref().and_then(parse_ts),
            msg,
        );
        if raw.kind.as_deref() != Some("assistant") {
            continue;
        }
        let calls = msg.tool_uses();
        if let Some(prose) = msg.assistant_text() {
            pulse.detail = Some(prose);
        } else if let Some(call) = calls.first() {
            // What the call says it is for; the tool's name only when it
            // said nothing (mesa task 1484).
            pulse.detail = msg
                .tool_details()
                .into_iter()
                .find_map(|d| d.description.or(d.active_form))
                .or_else(|| sanitize_capped(&call.1));
        }
        if let Some(u) = msg.usage.as_ref() {
            pulse.context_tokens =
                Some(u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens);
        }
        if let Some(model) = msg.model.as_ref() {
            pulse.model = Some(model.clone());
        }
    }
    pulse.pending_bash = pending.into_iter().map(|(_, _, p)| p).collect();
    pulse
}

/// When a subagent run started: the first line of its transcript that carries
/// a `timestamp`, else the file's birth time, else nothing. Only the head is
/// read — a run's first line is written when it begins, and the tail
/// [`subagent_pulse`] already holds may not reach back that far.
pub(crate) fn subagent_started_at(path: &Path) -> Option<String> {
    let started = || -> Option<i64> {
        let f = fs::File::open(path).ok()?;
        let mut buf = Vec::new();
        f.take(SUBAGENT_HEAD_BYTES).read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf);
        // A head cut mid-line simply fails to parse and is skipped, like any
        // other malformed line.
        text.lines()
            .find_map(|line| serde_json::from_str::<RawLine>(line.trim()).ok()?.timestamp)
            .as_deref()
            .and_then(parse_ts)
    };
    let epoch = started().or_else(|| {
        fs::metadata(path)
            .ok()?
            .created()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64)
    })?;
    Some(fmt_store_ts(epoch))
}

/// The tail the agent watcher reads per transcript (naru task 1909): wide
/// enough for an hour of a busy thread, far below the chat view's budget
/// because it runs for every row on a 5s poll.
const WATCH_TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// What the agent watcher knows of one transcript (naru task 1909).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct WatchThread {
    /// Working stretches inside the window, Unix seconds, coalesced by
    /// [`THREAD_IDLE_GAP_SECS`].
    pub runs: Vec<(i64, i64)>,
    /// The newest event, whatever the window.
    pub last_event_at: Option<i64>,
    /// First timestamp read, only when the tail read cut the file: nothing
    /// before it is known, so the page must not paint it as quiet.
    pub history_from: Option<i64>,
    /// The model of the newest assistant message that names one.
    pub model: Option<String>,
    /// Other tool calls (not a subagent launch, not a background shell) as
    /// `(start, end, tool name, summary, error)`, `tool_use` timestamp to its
    /// paired `tool_result` timestamp. `end` is [`WATCH_TOOL_OPEN`] while no
    /// result has arrived; `error` is the result's `is_error` (a failure or a
    /// denial), `false` while open. Only calls overlapping the window; newest
    /// [`WATCH_MAX_TOOLS`] kept. `summary` is [`watch_tool_summary`] of the
    /// call's input, empty when there is none.
    pub tools: Vec<(i64, i64, String, String, bool)>,
}

/// `end` of a tool call whose result has not been seen yet.
pub(crate) const WATCH_TOOL_OPEN: i64 = -1;

/// Most tool calls kept per transcript (the payload rides a 5s poll).
const WATCH_MAX_TOOLS: usize = 300;

/// A one-line summary of what a tool call acted on, from its `input`: the same
/// sanitized, capped text as [`tool_target`], with `Agent`/`Task` showing
/// `subagent_type: description`, and, failing every known key, the first
/// string value of the input. Empty when the input holds nothing usable.
fn watch_tool_summary(name: &str, input: Option<&serde_json::Value>) -> String {
    let Some(input) = input else {
        return String::new();
    };
    let field = |k: &str| input.get(k).and_then(|v| v.as_str());
    let raw = if matches!(name, "Agent" | "Task") {
        match (field("subagent_type"), field("description")) {
            (Some(a), Some(d)) => Some(format!("{a}: {d}")),
            (a, d) => a.or(d).map(str::to_string),
        }
    } else {
        None
    };
    raw.as_deref()
        .and_then(sanitize_capped)
        .or_else(|| tool_target(input))
        .or_else(|| {
            input
                .as_object()?
                .values()
                .find_map(|v| v.as_str().and_then(sanitize_capped))
        })
        .unwrap_or_default()
}

/// The `(id, name, summary)` of each `tool_use` block in `content` that the watcher
/// draws as a plain tool call: a subagent launch (`Agent`/`Task`) and a
/// background `Bash` already have their own row, so they are left out.
fn watch_tool_uses(content: &serde_json::Value) -> Vec<(String, String, String)> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|b| {
            matches!(
                b.get("type").and_then(|t| t.as_str()),
                Some("tool_use") | Some("server_tool_use")
            )
        })
        .filter_map(|b| {
            let id = b.get("id")?.as_str()?;
            let name = b.get("name")?.as_str()?;
            if matches!(name, "Agent" | "Task") {
                return None;
            }
            let input = b.get("input");
            let background = input
                .and_then(|i| i.get("run_in_background"))
                .and_then(|v| v.as_bool())
                == Some(true);
            if background {
                return None;
            }
            let name = sanitize_capped(name)?;
            let summary = watch_tool_summary(&name, input);
            Some((id.to_string(), name, summary))
        })
        .collect()
}

/// The `tool_use_id` of each `tool_result` block in `content`.
fn watch_tool_results(content: &serde_json::Value) -> Vec<(String, bool)> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
        .filter_map(|b| {
            let error = b.get("is_error").and_then(|e| e.as_bool()) == Some(true);
            Some((b.get("tool_use_id")?.as_str()?.to_string(), error))
        })
        .collect()
}

/// One transcript's [`WatchThread`]. `main_only` skips sidechain lines (the
/// session's own file); a subagent file passes `false`. **Fails open**: an
/// unreadable or missing file answers the default.
pub(crate) fn watch_thread(path: &Path, since: i64, main_only: bool) -> WatchThread {
    match read_tail(path, WATCH_TAIL_BYTES) {
        Ok((text, truncated)) => watch_from_text(&text, since, main_only, truncated),
        Err(_) => WatchThread::default(),
    }
}

/// Pure half of [`watch_thread`]. Every parseable `assistant`/`user` line with
/// a timestamp is an event.
fn watch_from_text(text: &str, since: i64, main_only: bool, truncated: bool) -> WatchThread {
    let mut out = WatchThread::default();
    let mut events: Vec<i64> = Vec::new();
    let mut first: Option<i64> = None;
    // tool_use id -> index into out.tools, for pairing with its result.
    let mut open: HashMap<String, usize> = HashMap::new();
    let mut tools: Vec<(i64, i64, String, String, bool)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawLine>(line) else {
            continue;
        };
        if main_only && raw.is_sidechain == Some(true) {
            continue;
        }
        if !matches!(raw.kind.as_deref(), Some("assistant" | "user")) {
            continue;
        }
        let Some(t) = raw.timestamp.as_deref().and_then(parse_ts) else {
            continue;
        };
        first.get_or_insert(t);
        out.last_event_at = Some(out.last_event_at.map_or(t, |m| m.max(t)));
        if t >= since {
            events.push(t);
        }
        if let Some(content) = raw.message.as_ref().and_then(|m| m.content.as_ref()) {
            if raw.kind.as_deref() == Some("assistant") {
                for (id, name, summary) in watch_tool_uses(content) {
                    open.insert(id, tools.len());
                    tools.push((t, WATCH_TOOL_OPEN, name, summary, false));
                }
            } else {
                for (id, error) in watch_tool_results(content) {
                    if let Some(i) = open.remove(&id) {
                        tools[i].1 = t.max(tools[i].0);
                        tools[i].4 = error;
                    }
                }
            }
        }
        if raw.kind.as_deref() == Some("assistant")
            && let Some(model) = raw.message.as_ref().and_then(|m| m.model.as_ref())
        {
            out.model = sanitize_capped(model);
        }
    }
    out.runs = coalesce_runs(&events);
    tools.retain(|(_, end, ..)| *end == WATCH_TOOL_OPEN || *end >= since);
    if tools.len() > WATCH_MAX_TOOLS {
        tools.drain(..tools.len() - WATCH_MAX_TOOLS);
    }
    out.tools = tools;
    if truncated {
        out.history_from = first;
    }
    out
}

/// The main-thread transcript of `session_id`: `<projects_dir>/*/<id>.jsonl`.
///
/// The project slug is unknown here — it encodes the session's cwd, which the
/// caller does not hold — so every slug directory is probed for the file, the
/// same shape `agents::live_subagents` uses for the same reason. It is one
/// `stat` per slug directory (98 on the real corpus), not a tree walk.
pub(crate) fn find_transcript(session_id: &str) -> Option<PathBuf> {
    let root = projects_dir()?;
    let file = format!("{session_id}.jsonl");
    for entry in fs::read_dir(&root).ok()?.flatten() {
        let candidate = entry.path().join(&file);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The last write to `session_id`'s transcript, which is the agent's last API
/// request (naru task 2682). `None` when the transcript is not found or has no
/// readable mtime.
pub fn transcript_modified(session_id: &str) -> Option<std::time::SystemTime> {
    fs::metadata(find_transcript(session_id)?)
        .ok()?
        .modified()
        .ok()
}

/// The last `window` bytes of `path` as text, plus whether the window
/// actually cut anything. A cut lands mid-line, so the first (partial) line is
/// dropped — losing at most one turn that a caller was told is truncated
/// anyway. Lossy UTF-8 for the same reason the parsers elsewhere are lenient:
/// one bad byte must not blank a whole conversation.
///
/// The window is a parameter because its two callers have opposite budgets:
/// [`session_chat`] backs one open pane and asks for [`CHAT_TAIL_BYTES`],
/// while [`session_pulse`] runs for every listed session on every poll and
/// asks for [`PULSE_TAIL_BYTES`].
fn read_tail(path: &Path, mut window: u64) -> Result<(String, bool)> {
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let read_all = |f: &mut fs::File| -> Result<(String, bool)> {
        let mut buf = Vec::with_capacity(len as usize);
        f.seek(SeekFrom::Start(0))?;
        f.read_to_end(&mut buf)?;
        Ok((String::from_utf8_lossy(&buf).into_owned(), false))
    };
    // `buf` holds the bytes from `have_from` to EOF, and **grows downward**:
    // widening reads only the newly exposed prefix and prepends it, never the
    // whole window again. This is a poll, and the widening case is by
    // definition the one with megabyte lines in it — re-reading from scratch
    // would make 2+8+32 MiB of I/O out of what should be 32.
    let mut buf: Vec<u8> = Vec::new();
    let mut have_from = len;
    loop {
        if len <= window + 1 {
            return read_all(&mut f);
        }
        // Start one byte EARLY, so the buffer opens with the byte preceding
        // the window. That byte is the whole difference between "the cut
        // landed mid-line" and "the cut landed exactly on a line start":
        // without it a boundary that happens to fall on a newline discards a
        // line that was complete, which `truncated` then reports as if it were
        // the ordinary partial-line loss.
        let from = len - window - 1;
        let mut head = Vec::with_capacity((have_from - from) as usize);
        f.seek(SeekFrom::Start(from))?;
        // `take` rather than an exact read: a transcript only ever grows, but
        // a rotation between the `metadata` above and this read must degrade
        // to a short answer, not to a 500.
        std::io::Read::by_ref(&mut f)
            .take(have_from - from)
            .read_to_end(&mut head)?;
        head.extend_from_slice(&buf);
        buf = head;
        have_from = from;

        let start = buf
            .iter()
            .position(|&b| b == b'\n')
            .map_or(buf.len(), |i| i + 1);
        if start < buf.len() || window >= CHAT_TAIL_MAX_BYTES {
            return Ok((String::from_utf8_lossy(&buf[start..]).into_owned(), true));
        }
        // The window fell entirely inside one line, so it holds no complete
        // line and parsing it would answer "this session has said nothing".
        // Widen and retry rather than return that.
        window = window.saturating_mul(4).min(CHAT_TAIL_MAX_BYTES);
    }
}

// ---- small helpers ----

/// What a persisted message row is counted *under* when summing usage: its
/// `message.id` (one billed API response, however many transcript lines it was
/// written as), falling back to the per-line `uuid` for a row ingested before
/// migration 29 or a line that genuinely carries no `message.id`. The fallback
/// is what makes the rule lossless — such a row is counted exactly once, never
/// dropped.
fn dedupe_key(m: &CcMessageRow) -> &str {
    m.message_id.as_deref().unwrap_or(&m.uuid)
}

/// The two windows whose start mesa cannot compute from the clock: the
/// currently-open Claude Code **subscription** windows, the same 5-hour and
/// 7-day limits the Subscription card reports. Their cutoff is that window's
/// `resets_at` minus its fixed length, which only the live usage endpoint
/// knows — so a caller resolves it with [`usage_window_start`] and hands it to
/// [`collect_since`]. Nothing else about the dashboard changes: the cutoff is
/// still one Unix second, merely not a midnight.
pub const USAGE_WINDOWS: [&str; 2] = ["cc-5h", "cc-7d"];

/// Refuse a [`USAGE_WINDOWS`] token on an entry point that derives its own
/// cutoff: there is nothing to derive it from, and falling through would serve
/// the 30-day default under a `cc-5h` label. Callers with a snapshot use
/// [`collect_since`] / [`collect_for_project_since`] instead.
fn reject_usage_window(window: &str) -> Result<()> {
    if is_usage_window(window) {
        return Err(Error::Validation(format!(
            "window {window} needs a live usage snapshot; use collect_since"
        )));
    }
    Ok(())
}

/// True iff `window` names one of [`USAGE_WINDOWS`].
pub fn is_usage_window(window: &str) -> bool {
    USAGE_WINDOWS.iter().any(|w| window.eq_ignore_ascii_case(w))
}

/// Start (Unix seconds) of the open subscription window `window` names, read
/// off a usage snapshot: `resets_at` minus the window's fixed length. `None`
/// when `window` is not one of [`USAGE_WINDOWS`], or the snapshot carries no
/// such window / no reset time — there is then no open window to scope to, and
/// the caller reports `unavailable` rather than inventing a cutoff. Pure: the
/// fetch, and the cache in front of it, belong to the caller.
pub fn usage_window_start(window: &str, usage: &CcUsage) -> Option<i64> {
    let w = if window.eq_ignore_ascii_case("cc-5h") {
        usage.five_hour.as_ref()
    } else {
        usage.seven_day.as_ref()
    };
    let len = usage_window_len(window)?;
    let resets_at = w?.resets_at.as_deref()?;
    // [`parse_ts`] reads the civil fields and ignores the zone — it was written
    // for transcript stamps, which are always `Z`. This one comes from an
    // endpoint mesa does not own, and today reads `…+00:00`; an offset zone
    // would be silently misread by exactly that offset, so anything but UTC is
    // refused and the caller reports `unavailable` rather than a window shifted
    // by hours.
    if !(resets_at.ends_with('Z') || resets_at.ends_with("+00:00")) {
        return None;
    }
    parse_ts(resets_at).map(|resets| resets - len)
}

/// The fixed length (seconds) of the window `window` names — 5 hours or 7 days,
/// set by the plan rather than by anything mesa reads. `None` for every other
/// token. Public because a caller holding an older snapshot needs it to ask
/// whether the window that snapshot names has since closed.
pub fn usage_window_len(window: &str) -> Option<i64> {
    if window.eq_ignore_ascii_case("cc-5h") {
        Some(5 * 3_600)
    } else if window.eq_ignore_ascii_case("cc-7d") {
        Some(7 * 86_400)
    } else {
        None
    }
}

/// UTC-midnight cutoff for `window`: `<n>d` is **n calendar days ending
/// today**, i.e. midnight of `today - (n - 1)`, so `since` is the true
/// inclusive first day and `active_days <= n`. (Subtracting n days would make
/// `7d` span 8 dates.) `all` has no cutoff.
pub(super) fn window_cutoff(window: &str, now: i64) -> Option<i64> {
    window_days(window).map(|d| (now.div_euclid(86_400) - (d - 1)) * 86_400)
}

/// `all` => no cutoff; `<n>d` => n days; anything else falls back to 30 days.
fn window_days(window: &str) -> Option<i64> {
    if window.eq_ignore_ascii_case("all") {
        return None;
    }
    let digits = window.strip_suffix(['d', 'D']).unwrap_or(window);
    Some(digits.parse::<i64>().unwrap_or(30).max(1))
}

fn short_project(cwd: &str) -> String {
    cwd.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}
fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn file_mtime(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

fn file_size(path: &Path) -> Option<i64> {
    fs::metadata(path).ok().map(|m| m.len() as i64)
}

/// Where Claude Code stores transcripts. `MESA_CC_PROJECTS_DIR` overrides it
/// (used by tests); otherwise `$CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`.
pub(crate) fn projects_dir() -> Option<PathBuf> {
    if let Some(p) = crate::core::env::var("CC_PROJECTS_DIR") {
        return Some(PathBuf::from(p));
    }
    if let Ok(d) = std::env::var("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(d).join("projects"));
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".claude").join("projects"))
}

fn collect_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "jsonl") {
                out.push(p);
            }
        }
    }
    out
}

/// Parse `2026-06-15T01:44:23.655Z` (and any RFC-3339-ish prefix) to Unix
/// seconds, UTC. Fractional seconds and the timezone suffix are ignored — every
/// transcript timestamp is `Z`.
pub(crate) fn parse_ts(s: &str) -> Option<i64> {
    if s.len() < 19 {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> { s.get(a..z)?.parse::<i64>().ok() };
    let y = num(0, 4)?;
    let mo = num(5, 7)?;
    let d = num(8, 10)?;
    let h = num(11, 13)?;
    let mi = num(14, 16)?;
    let se = num(17, 19)?;
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + se)
}

/// Days since 1970-01-01 for a proleptic-Gregorian date (Howard Hinnant's
/// algorithm). Avoids pulling in a date crate for one conversion.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: format Unix seconds as `YYYY-MM-DD` (UTC).
fn fmt_date(epoch: i64) -> String {
    let z = epoch.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Formats Unix seconds as mesa's own *stored* timestamp text (`YYYY-MM-DD
/// HH:MM:SS`, UTC) — the shape SQLite's `datetime('now')` writes for every
/// timestamp in the db, so a date derived outside it (a file's mtime, in
/// `core::library::sync_status`) reads exactly like one that came out of a
/// column. The civil-date math has one implementation, [`fmt_date`].
pub(crate) fn fmt_store_ts(epoch: i64) -> String {
    let tod = epoch.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02}",
        fmt_date(epoch),
        tod / 3_600,
        (tod % 3_600) / 60,
        tod % 60
    )
}

/// Inverse of [`parse_ts`]: format Unix seconds as ISO-8601 UTC
/// (`YYYY-MM-DDTHH:MM:SSZ`). Fractional seconds are not reconstructed — the
/// stored integer is the truth, and the loss is cosmetic (see `.scratch/arch.md`).
pub(crate) fn fmt_ts(epoch: i64) -> String {
    let tod = epoch.rem_euclid(86_400);
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        fmt_date(epoch),
        tod / 3_600,
        (tod % 3_600) / 60,
        tod % 60
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    // `collect()` reads the global MESA_CC_PROJECTS_DIR env var, and cargo runs
    // tests in parallel — so every test that points it at a temp dir must hold
    // this lock for the set→collect→unset window, or one test's dir leaks into
    // another's `collect()`. Recover from poison so a panic in one test fails
    // only that test, not every other test queued on the lock.
    //
    // It is the **crate-wide** lock, not one of this module's own: the pricing
    // tests below also move `MESA_CONFIG_FILE`, which `src/api.rs`'s watcher
    // tests hold constant for their duration — two separate mutexes exclude
    // each other's module but not each other, and a config file swapped out
    // from under a running `queue_watcher_tick` reads as an unconfigured
    // concurrency limit.
    use crate::core::attachments::ENV_LOCK;

    fn write_jsonl(dir: &Path, name: &str, lines: &[&str]) {
        let path = dir.join(name);
        let mut f = fs::File::create(path).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    #[test]
    fn date_round_trips() {
        // 2026-06-15 → days → back to the same date.
        let ts = parse_ts("2026-06-15T01:44:23.655Z").unwrap();
        assert_eq!(fmt_date(ts), "2026-06-15");
        // Epoch sanity: 1970-01-01T00:00:00Z is 0.
        assert_eq!(parse_ts("1970-01-01T00:00:00Z").unwrap(), 0);
    }

    #[test]
    fn cost_estimate_matches_price_table() {
        let u = RawUsage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            cache_read_input_tokens: 0,
            cache_creation_input_tokens: 0,
            ..Default::default()
        };
        let builtin = PriceTable::builtin();
        // Opus: $5 in + $25 out per Mtok = $30.
        assert!((estimate_cost(&builtin, "claude-opus-4-8", &u) - 30.0).abs() < 1e-9);
        // Haiku 5.5 tiers on prompt length: 100000 is base, 100001 is the
        // tier, with the output priced at the tier too.
        let h = |prompt: i64| RawUsage {
            input_tokens: prompt,
            output_tokens: 1_000_000,
            ..Default::default()
        };
        assert!((estimate_cost(&builtin, "claude-haiku-5-5", &h(100_000)) - 0.51).abs() < 1e-9);
        let over = estimate_cost(&builtin, "claude-haiku-5-5", &h(100_001));
        assert!((over - (100_001.0 * 0.50 / 1e6 + 2.50)).abs() < 1e-9);
        // Unknown / synthetic: zero.
        assert_eq!(estimate_cost(&builtin, "<synthetic>", &u), 0.0);

        // …and a configured override moves the number, with no rebuild — the
        // whole point of mesa task 692.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(
            &path,
            r#"{"pricing": {"claude-opus": {"input": 1, "output": 2,
                                            "cache_read": 0, "cache_write": 0}}}"#,
        )
        .unwrap();
        unsafe { std::env::set_var("MESA_CONFIG_FILE", &path) };
        let configured = PriceTable::load().unwrap();
        // Point the seam back at a path that doesn't exist rather than unsetting
        // it: the api tests rely on MESA_CONFIG_FILE staying set to "no file".
        unsafe { std::env::set_var("MESA_CONFIG_FILE", dir.path().join("gone.json")) };
        assert!((estimate_cost(&configured, "claude-opus-4-8", &u) - 3.0).abs() < 1e-9);
    }

    /// Naru task 2603: the transcript's TTL split prices 1-hour writes at
    /// their own rate; without it every write pays the 5-minute rate.
    #[test]
    fn one_hour_cache_writes_price_from_the_usage_split() {
        let builtin = PriceTable::builtin();
        let split: RawUsage = serde_json::from_str(
            r#"{"cache_creation_input_tokens":3000000,
                "cache_creation":{"ephemeral_5m_input_tokens":2000000,"ephemeral_1h_input_tokens":1000000}}"#,
        )
        .unwrap();
        assert_eq!(split.cache_creation_1h(), Some(1_000_000));
        // Opus 5.5: 2M x $5 + 1M x $8.
        assert!((estimate_cost(&builtin, "claude-opus-5-5", &split) - 18.0).abs() < 1e-9);
        let flat: RawUsage =
            serde_json::from_str(r#"{"cache_creation_input_tokens":3000000}"#).unwrap();
        assert_eq!(flat.cache_creation_1h(), None);
        assert!((estimate_cost(&builtin, "claude-opus-5-5", &flat) - 15.0).abs() < 1e-9);
    }

    /// Naru task 2603, end to end: the split survives ingest into the db and
    /// prices the dashboard, and a model with tokens but no price row is
    /// named in `unpriced_models` (a zero-token `<synthetic>` line is not).
    #[test]
    fn dashboard_prices_one_hour_writes_and_names_unpriced_models() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "sess.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","cwd":"/w","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":3000000,"cache_creation":{"ephemeral_5m_input_tokens":2000000,"ephemeral_1h_input_tokens":1000000}}}}"#,
                r#"{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:06:00.000Z","cwd":"/w","message":{"id":"m2","model":"claude-opus-9","usage":{"input_tokens":10,"output_tokens":20}}}"#,
                r#"{"type":"assistant","uuid":"u3","sessionId":"s1","timestamp":"2026-06-15T01:07:00.000Z","cwd":"/w","message":{"id":"m3","model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let rows = store.cc_session_messages("s1").unwrap();
        let opus = rows.iter().find(|m| m.uuid == "u1").unwrap();
        assert_eq!(opus.cache_creation_1h_tokens, Some(1_000_000));
        assert_eq!(
            rows.iter()
                .find(|m| m.uuid == "u2")
                .unwrap()
                .cache_creation_1h_tokens,
            None
        );
        let d = collect(&store, "all").unwrap();
        assert!(
            (d.overview.est_cost_usd - 18.0).abs() < 1e-9,
            "{}",
            d.overview.est_cost_usd
        );
        assert_eq!(
            d.overview.unpriced_models,
            vec!["claude-opus-9".to_string()]
        );
    }

    #[test]
    fn folds_ingested_rows_into_dashboard() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        // Two assistant turns in one session, plus a non-telemetry user line;
        // one turn carries a tool_use block.
        write_jsonl(
            &proj,
            "sess.jsonl",
            &[
                r#"{"type":"user","uuid":"u0","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/work/widget","gitBranch":"main","entrypoint":"cli","message":{"role":"user","content":"hi"}}"#,
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","cwd":"/home/me/work/widget","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls"},"caller":{"type":"direct"}}],"usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":50,"cache_creation_input_tokens":0}}}"#,
                r#"{"type":"assistant","uuid":"u2","isSidechain":true,"sessionId":"s1","timestamp":"2026-06-15T01:10:00.000Z","attributionAgent":"Explore","message":{"model":"claude-haiku-4-5","usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let d = collect(&store, "all").unwrap();

        assert_eq!(d.overview.sessions, 1);
        assert_eq!(d.overview.messages, 2);
        assert_eq!(d.overview.tokens.input, 110);
        assert_eq!(d.overview.tokens.output, 220);
        assert_eq!(d.overview.total_tokens, 110 + 220 + 50);
        assert_eq!(d.overview.active_days, 1);
        // Span is 01:00 → 01:10 = 10 minutes.
        assert!((d.overview.avg_session_minutes - 10.0).abs() < 1e-6);
        assert_eq!(d.models.len(), 2);
        assert_eq!(
            d.skills
                .iter()
                .find(|s| s.skill == "build")
                .unwrap()
                .messages,
            1
        );
        assert_eq!(
            d.agents
                .iter()
                .find(|a| a.agent == "Explore")
                .unwrap()
                .messages,
            1
        );
        // Tool breakdown: one Bash call, caller verbatim.
        assert_eq!(d.tools.len(), 1);
        assert_eq!(d.tools[0].name, "Bash");
        assert_eq!(d.tools[0].caller.as_deref(), Some(r#"{"type":"direct"}"#));
        assert_eq!(d.tools[0].calls, 1);
        assert_eq!(d.tools[0].sessions, 1);
        let row = &d.sessions[0];
        assert_eq!(row.project.as_deref(), Some("widget"));
        assert!(row.used_subagent);
        assert_eq!(row.tool_calls, 1);
        assert_eq!(row.agent_runs, 0); // no agentId lines in this transcript
        assert_eq!(row.start, "2026-06-15T01:00:00Z");
        assert_eq!(row.end, "2026-06-15T01:10:00Z");
    }

    #[test]
    fn collect_for_project_filters_all_three_loops_by_cwd() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        // Two sessions in one transcript file, distinguished only by cwd:
        // s1 (the project we'll scope to) has a skill-attributed message and
        // a Bash tool call; s2 (a different project's session) has an
        // agent-attributed message and a Read tool call. If the filter leaks
        // anywhere, s2's data will surface in the scoped dashboard.
        write_jsonl(
            &proj,
            "sess.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/work/widget","gitBranch":"main","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":50,"cache_creation_input_tokens":0}}}"#,
                r#"{"type":"assistant","uuid":"u2","sessionId":"s2","timestamp":"2026-06-15T02:00:00.000Z","cwd":"/home/me/work/other","attributionAgent":"Explore","message":{"model":"claude-haiku-4-5","content":[{"type":"tool_use","id":"tu2","name":"Read","caller":{"type":"direct"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        // Sanity: the unscoped dashboard sees both sessions.
        let global = collect(&store, "all").unwrap();
        assert_eq!(global.overview.sessions, 2);
        assert_eq!(global.overview.messages, 2);

        // Scoped to s1's cwd: only s1 contributes, across every rollup.
        let scoped = collect_for_project(&store, "all", &["/home/me/work/widget"]).unwrap();
        assert_eq!(scoped.overview.sessions, 1);
        assert_eq!(scoped.overview.messages, 1);
        assert_eq!(scoped.overview.tokens.input, 100);
        assert_eq!(scoped.overview.tokens.output, 200);
        assert_eq!(scoped.sessions.len(), 1);
        assert_eq!(scoped.sessions[0].session_id, "s1");
        // models/skills/agents/tools breakdowns: only s1's data is present.
        assert_eq!(scoped.models.len(), 1);
        assert_eq!(scoped.models[0].model, "claude-opus-4-8");
        assert_eq!(scoped.skills.len(), 1);
        assert_eq!(scoped.skills[0].skill, "build");
        assert!(scoped.agents.is_empty()); // s2's "Explore" must not leak in
        assert_eq!(scoped.tools.len(), 1);
        assert_eq!(scoped.tools[0].name, "Bash");
        assert_eq!(scoped.tools[0].calls, 1);
        // daily series: only s1's day/message counts into 2026-06-15.
        assert_eq!(scoped.daily.len(), 1);
        assert_eq!(scoped.daily[0].messages, 1);
        // project breakdown: only s1's cwd appears.
        assert_eq!(scoped.projects.len(), 1);
        assert_eq!(scoped.projects[0].path, "/home/me/work/widget");

        // Scoped to s2's cwd: symmetric check, only s2 contributes.
        let scoped2 = collect_for_project(&store, "all", &["/home/me/work/other"]).unwrap();
        assert_eq!(scoped2.overview.sessions, 1);
        assert_eq!(scoped2.sessions[0].session_id, "s2");
        assert_eq!(scoped2.tools.len(), 1);
        assert_eq!(scoped2.tools[0].name, "Read");
        assert!(scoped2.skills.is_empty());
        assert_eq!(scoped2.agents.len(), 1);
        assert_eq!(scoped2.agents[0].agent, "Explore");

        // A project with no paths at all short-circuits to a zero-valued
        // dashboard — not the global one — with the same shape a real
        // dashboard would have for this window.
        let unset = collect_for_project(&store, "all", &[]).unwrap();
        assert_eq!(unset.overview.sessions, 0);
        assert_eq!(unset.overview.messages, 0);
        assert!(unset.sessions.is_empty());
        assert!(unset.models.is_empty());
        assert!(unset.skills.is_empty());
        assert!(unset.agents.is_empty());
        assert!(unset.tools.is_empty());
        assert!(unset.daily.is_empty());
        assert_eq!(unset.window, "all");
        assert!(unset.since.is_none());

        // A path that matches no session's cwd is likewise a zero-valued
        // dashboard, not an error.
        let no_match = collect_for_project(&store, "all", &["/nope"]).unwrap();
        assert_eq!(no_match.overview.sessions, 0);
        assert!(no_match.sessions.is_empty());
    }

    /// Task 2890 fixture: session `s1` in `/w/live` (main thread 100 input,
    /// run `ag1` 10 input + a Read call) and `s2` in `/w/other` (1 input),
    /// plus projects `game` (`/w/game`) and `pathless`.
    fn assignment_fixture() -> (Store, i64, i64, tempfile::TempDir) {
        use crate::core::store::CcFileBatch;
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let game = store
            .create_project("game", None, None, Some("/w/game"), None)
            .unwrap();
        let pathless = store
            .create_project("pathless", None, None, None, None)
            .unwrap();
        let sess = |id: &str, cwd: &str| CcSessionUpsert {
            session_id: id.into(),
            cwd: Some(cwd.into()),
            git_branch: None,
            entrypoint: None,
            used_subagent: false,
            start_ts: Some(1_000),
            end_ts: Some(9_000),
            main_agent: None,
        };
        let msg = |uuid: &str, sid: &str, agent: Option<&str>, ts: i64, input: i64| CcMessageRow {
            uuid: uuid.into(),
            message_id: None,
            session_id: sid.into(),
            agent_id: agent.map(str::to_string),
            ts,
            model: "claude-opus-4-8".into(),
            input_tokens: input,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cache_creation_1h_tokens: None,
            skill: None,
            agent: None,
            preview: None,
            cost_micro_usd: None,
        };
        let batch = CcFileBatch {
            sessions: vec![sess("s1", "/w/live"), sess("s2", "/w/other")],
            agent_runs: vec![CcAgentRunUpsert {
                session_id: "s1".into(),
                agent_id: "ag1".into(),
                agent: None,
                skill: None,
                tool_use_id: None,
                description: Some("Game stint 1 overnight".into()),
                spawn_depth: None,
                parent_agent_id: None,
            }],
            messages: vec![
                msg("m1", "s1", None, 1_000, 100),
                msg("m2", "s1", Some("ag1"), 5_000, 10),
                msg("m3", "s1", Some("ag1"), 6_000, 20),
                msg("m4", "s2", None, 2_000, 1),
            ],
            tool_calls: vec![CcToolCallRow {
                tool_use_id: "t1".into(),
                message_uuid: "m2".into(),
                session_id: "s1".into(),
                agent_id: Some("ag1".into()),
                name: "Read".into(),
                caller: None,
                ts: 5_000,
                target: None,
            }],
            ..Default::default()
        };
        let cursor = CcFileCursor {
            mtime: 1,
            size: 1,
            byte_offset: 1,
        };
        store.cc_ingest_file("/t/a.jsonl", &cursor, &batch).unwrap();
        (store, game.id, pathless.id, tmp)
    }

    #[test]
    fn a_run_assignment_moves_only_that_runs_usage_to_the_project() {
        let (mut store, game, _, _tmp) = assignment_fixture();
        let before = collect(&store, "all").unwrap();
        store
            .cc_assign(game, &[("s1".into(), "ag1".into())])
            .unwrap();
        let after = collect(&store, "all").unwrap();
        // Global totals are untouched; only the projects breakdown moves.
        assert_eq!(after.overview.total_tokens, before.overview.total_tokens);
        assert_eq!(after.overview.messages, before.overview.messages);
        assert_eq!(after.overview.est_cost_usd, before.overview.est_cost_usd);
        assert_eq!(after.overview.sessions, before.overview.sessions);
        assert_eq!(after.tools[0].calls, 1);
        let tokens_of = |d: &CcDashboard, path: &str| {
            d.projects
                .iter()
                .find(|p| p.path == path)
                .map_or(0, |p| p.total_tokens)
        };
        assert_eq!(tokens_of(&after, "/w/game"), 30);
        assert_eq!(tokens_of(&after, "/w/live"), 100);

        // The assigned project sees exactly the run, with a span from it.
        let g = collect_for_project(&store, "all", &["/w/game"]).unwrap();
        assert_eq!(g.overview.total_tokens, 30);
        assert_eq!(g.overview.messages, 2);
        assert_eq!(g.sessions.len(), 1);
        assert_eq!(g.sessions[0].session_id, "s1");
        assert_eq!(g.sessions[0].start, fmt_ts(5_000));
        assert_eq!(g.sessions[0].end, fmt_ts(6_000));
        assert_eq!(g.sessions[0].tool_calls, 1);
        assert_eq!(g.tools[0].calls, 1);

        // The session's own project loses exactly that run, and its span
        // shrinks to the messages it kept (only m1, at 1000).
        let l = collect_for_project(&store, "all", &["/w/live"]).unwrap();
        assert_eq!(l.overview.total_tokens, 100);
        assert_eq!(l.overview.messages, 1);
        assert!(l.tools.is_empty());
        assert_eq!(l.sessions[0].start, fmt_ts(1_000));
        assert_eq!(l.sessions[0].end, fmt_ts(1_000));
    }

    #[test]
    fn a_whole_session_assignment_replaces_its_cwd() {
        let (mut store, game, _, _tmp) = assignment_fixture();
        store
            .cc_assign(game, &[("s1".into(), String::new())])
            .unwrap();
        let g = collect_for_project(&store, "all", &["/w/game"]).unwrap();
        assert_eq!(g.overview.total_tokens, 130);
        assert_eq!(g.sessions[0].project.as_deref(), Some("game"));
        let l = collect_for_project(&store, "all", &["/w/live"]).unwrap();
        assert_eq!(l.overview.sessions, 0);
        assert_eq!(collect(&store, "all").unwrap().overview.total_tokens, 131);
        let d = session_detail(&store, "s1").unwrap().unwrap();
        assert_eq!(d.assigned_project_id, Some(game));
        assert_eq!(d.project.as_deref(), Some("game"));
        assert!(d.agents[0].assigned_project_id.is_none());
    }

    #[test]
    fn an_assignment_to_a_project_without_a_path_is_ignored() {
        let (mut store, _, pathless, _tmp) = assignment_fixture();
        store
            .cc_assign(pathless, &[("s1".into(), "ag1".into())])
            .unwrap();
        let l = collect_for_project(&store, "all", &["/w/live"]).unwrap();
        assert_eq!(l.overview.total_tokens, 130);
        let d = session_detail(&store, "s1").unwrap().unwrap();
        assert_eq!(d.agents[0].assigned_project_id, Some(pathless));
    }

    #[test]
    fn assign_matching_picks_runs_by_description_and_bounds_by_start() {
        let (mut store, game, _, _tmp) = assignment_fixture();
        assert!(matches!(
            assign_matching(&mut store, game, "  ", None, None),
            Err(Error::Validation(_))
        ));
        let hit = assign_matching(&mut store, game, "GAME STINT", None, None).unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].agent_id, "ag1");
        assert_eq!(
            hit[0].description.as_deref(),
            Some("Game stint 1 overnight")
        );
        // The run starts at unix 5000 (1970-01-01): bounded out by --since.
        let err = assign_matching(&mut store, game, "game stint", Some("1971-01-01"), None);
        assert!(matches!(err, Err(Error::NotFound(_))));
        assert!(matches!(
            assign_one(&mut store, game, "nope", ""),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn collect_for_project_counts_a_session_under_a_previous_path() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-moved-project");
        fs::create_dir_all(&proj).unwrap();
        // The same project before and after a move: `old` ran under the
        // folder the project used to live in, `new` under the one it lives
        // in now, `other` under somebody else's entirely.
        write_jsonl(
            &proj,
            "sess.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"old","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/old/widget","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                r#"{"type":"assistant","uuid":"u2","sessionId":"new","timestamp":"2026-06-16T01:00:00.000Z","cwd":"/home/me/work/widget","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu2","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                r#"{"type":"assistant","uuid":"u3","sessionId":"other","timestamp":"2026-06-17T01:00:00.000Z","cwd":"/home/me/work/other","attributionAgent":"Explore","message":{"model":"claude-haiku-4-5","content":[{"type":"tool_use","id":"tu3","name":"Read","caller":{"type":"direct"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        // Current path alone: the pre-move session is invisible, which is the
        // bug task 1262 fixes.
        let current_only = collect_for_project(&store, "all", &["/home/me/work/widget"]).unwrap();
        assert_eq!(current_only.overview.sessions, 1);
        assert_eq!(current_only.sessions[0].session_id, "new");

        // Current path plus the previous one: the pre-move session counts in
        // every rollup exactly as the post-move one does, and the third
        // project's session is still excluded.
        let both = collect_for_project(
            &store,
            "all",
            &["/home/me/old/widget", "/home/me/work/widget"],
        )
        .unwrap();
        assert_eq!(both.overview.sessions, 2);
        assert_eq!(both.overview.messages, 2);
        assert_eq!(both.overview.tokens.input, 101);
        assert_eq!(both.overview.tokens.output, 202);
        let mut ids: Vec<&str> = both
            .sessions
            .iter()
            .map(|s| s.session_id.as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, ["new", "old"]);
        // models/skills/tools roll the two up together; the other project's
        // haiku, its `Explore` agent and its `Read` call must not leak in.
        assert_eq!(both.models.len(), 1);
        assert_eq!(both.models[0].model, "claude-opus-4-8");
        assert_eq!(both.skills.len(), 1);
        assert_eq!(both.skills[0].skill, "build");
        assert_eq!(both.skills[0].sessions, 2);
        assert!(both.agents.is_empty());
        assert_eq!(both.tools.len(), 1);
        assert_eq!(both.tools[0].name, "Bash");
        assert_eq!(both.tools[0].calls, 2);
        // daily series: one message on each of the two days.
        assert_eq!(both.daily.len(), 2);
        assert!(both.daily.iter().all(|d| d.messages == 1));
        // project breakdown: both folders, and only those two.
        let mut paths: Vec<&str> = both.projects.iter().map(|p| p.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, ["/home/me/old/widget", "/home/me/work/widget"]);

        // A previous path alone still matches exactly — and matching is per
        // path, never a prefix: the parent folder the two share matches
        // nothing.
        let old_only = collect_for_project(&store, "all", &["/home/me/old/widget"]).unwrap();
        assert_eq!(old_only.overview.sessions, 1);
        assert_eq!(old_only.sessions[0].session_id, "old");
        let parent = collect_for_project(&store, "all", &["/home/me"]).unwrap();
        assert_eq!(parent.overview.sessions, 0);
    }

    #[test]
    fn dashboard_survives_transcript_deletion() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let proj = root.join("-proj");
        let subs = proj.join("s1").join("subagents");
        fs::create_dir_all(&subs).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/work/widget","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":50,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        // Subagent run under the same session: its usage and tool call must
        // stay attributed to the parent session after the files are gone.
        write_jsonl(
            &subs,
            "agent-aaa.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u2","isSidechain":true,"sessionId":"s1","agentId":"agent-aaa","attributionAgent":"Explore","timestamp":"2026-06-15T01:10:00.000Z","message":{"model":"claude-haiku-4-5","content":[{"type":"tool_use","id":"tu2","name":"Read","caller":{"type":"direct"}}],"usage":{"input_tokens":10,"output_tokens":20}}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", &root);
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        let before = collect(&store, "all").unwrap();

        // Claude Code cleans up its transcripts: every file disappears.
        fs::remove_dir_all(&root).unwrap();
        let after = collect(&store, "all").unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        // Totals are identical before and after the deletion (only the
        // generated-at stamp may differ).
        let norm = |d: &CcDashboard| {
            let mut v = serde_json::to_value(d).unwrap();
            v["generated_at_unix"] = 0.into();
            v
        };
        assert_eq!(norm(&before), norm(&after));

        // The deleted session is still fully reported.
        assert_eq!(after.overview.sessions, 1);
        assert_eq!(after.overview.messages, 2);
        let row = &after.sessions[0];
        assert_eq!(row.session_id, "s1");
        assert!(row.used_subagent);
        // Subagent usage is attributed to the parent session…
        assert_eq!(row.total_tokens, 100 + 200 + 50 + 10 + 20);
        assert_eq!(row.agent_runs, 1);
        // …tool-call data is present…
        assert_eq!(row.tool_calls, 2);
        assert_eq!(after.tools.iter().map(|t| t.calls).sum::<i64>(), 2);
        // …and the agent/skill breakdowns survive.
        assert_eq!(
            after
                .agents
                .iter()
                .find(|a| a.agent == "Explore")
                .unwrap()
                .messages,
            1
        );
        assert_eq!(
            after
                .skills
                .iter()
                .find(|s| s.skill == "build")
                .unwrap()
                .messages,
            1
        );
    }

    // Build an ISO-8601 UTC timestamp `secs_ago` seconds before now, so a test
    // transcript can land inside (or outside) the live window deterministically.
    fn iso_at(secs_ago: i64) -> String {
        let e = now_unix() - secs_ago;
        let tod = e.rem_euclid(86_400);
        format!(
            "{}T{:02}:{:02}:{:02}.000Z",
            fmt_date(e),
            tod / 3600,
            (tod % 3600) / 60,
            tod % 60
        )
    }

    #[test]
    fn live_picks_up_recent_sessions() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-live-project");
        fs::create_dir_all(&proj).unwrap();
        let recent = format!(
            r#"{{"type":"assistant","sessionId":"live1","timestamp":"{}","cwd":"/home/me/work/widget","gitBranch":"main","message":{{"model":"claude-opus-4-8","usage":{{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#,
            iso_at(30)
        );
        let stale = format!(
            r#"{{"type":"assistant","sessionId":"old1","timestamp":"{}","message":{{"model":"claude-opus-4-8","usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#,
            iso_at(20 * 60)
        );
        write_jsonl(&proj, "live.jsonl", &[recent.as_str()]);
        write_jsonl(&proj, "old.jsonl", &[stale.as_str()]);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        // Only the 30-s-old session is inside the 15-minute window.
        assert_eq!(l.live_count, 1);
        assert_eq!(l.active_count, 1);
        assert_eq!(l.window_minutes, 15);
        let s = &l.sessions[0];
        assert_eq!(s.session_id, "live1");
        assert_eq!(s.status, "active");
        assert_eq!(s.total_tokens, 150);
        assert!(s.idle_seconds <= ACTIVE_SECS);
        assert_eq!(s.project.as_deref(), Some("widget"));
        // One bucket per window minute; the 30-s-old event lands in one of the
        // last two minute buckets (depending on where "now" sits in its minute).
        assert_eq!(s.spark.len(), 15);
        assert_eq!(s.spark.iter().sum::<i64>(), 150);
        assert_eq!(s.spark[13] + s.spark[14], 150);
    }

    /// One `assistant` line carrying a single tool call, and the `user` line
    /// that carries its result back — the exact pair a real transcript writes.
    fn tool_pair(session: &str, id: &str, tool: &str, command: &str, result: &str) -> Vec<String> {
        let input = if tool == "Bash" {
            format!(r#"{{"command":{}}}"#, json_str(command))
        } else {
            format!(r#"{{"file_path":{}}}"#, json_str(command))
        };
        vec![
            format!(
                r#"{{"type":"assistant","sessionId":"{session}","timestamp":"{ts}","cwd":"/home/me/work/widget","message":{{"model":"claude-opus-4-8","content":[{{"type":"tool_use","id":"{id}","name":"{tool}","input":{input}}}],"usage":{{"input_tokens":5,"output_tokens":5}}}}}}"#,
                ts = iso_at(30)
            ),
            format!(
                r#"{{"type":"user","sessionId":"{session}","timestamp":"{ts}","message":{{"role":"user","content":[{{"tool_use_id":"{id}","type":"tool_result","content":{result}}}]}}}}"#,
                ts = iso_at(29),
                result = json_str(result)
            ),
        ]
    }

    fn json_str(raw: &str) -> String {
        serde_json::Value::String(raw.to_string()).to_string()
    }

    #[test]
    fn a_run_of_trivial_bash_calls_is_counted_and_everything_else_ends_it() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-repeat-project");
        fs::create_dir_all(&proj).unwrap();

        let mut lines: Vec<String> = Vec::new();
        // A plain run of three.
        for i in 0..3 {
            lines.extend(tool_pair(
                "loop",
                &format!("t{i}"),
                "Bash",
                "echo idle",
                "idle\n",
            ));
        }
        // A different *tool* in the middle resets the run.
        for i in 0..2 {
            lines.extend(tool_pair(
                "mixed",
                &format!("m{i}"),
                "Bash",
                "echo idle",
                "idle\n",
            ));
        }
        lines.extend(tool_pair("mixed", "mr", "Read", "/etc/hosts", "ok\n"));
        lines.extend(tool_pair("mixed", "m9", "Bash", "echo idle", "idle\n"));
        // A different *command* starts a new run.
        for i in 0..2 {
            lines.extend(tool_pair(
                "switch",
                &format!("s{i}"),
                "Bash",
                "echo idle",
                "idle\n",
            ));
        }
        lines.extend(tool_pair("switch", "s9", "Bash", "echo ok", "ok\n"));
        // A result too long to be trivial ends the run outright.
        for i in 0..2 {
            lines.extend(tool_pair(
                "noisy",
                &format!("n{i}"),
                "Bash",
                "echo idle",
                "idle\n",
            ));
        }
        lines.extend(tool_pair(
            "noisy",
            "n9",
            "Bash",
            "echo idle",
            "this line is comfortably past sixteen bytes\n",
        ));
        // The same block re-emitted on a second transcript line counts once.
        let dupe = tool_pair("dupe", "d0", "Bash", "echo idle", "idle\n");
        lines.push(dupe[0].clone());
        lines.push(dupe[0].clone());
        lines.push(dupe[1].clone());
        // A subagent's own loop is not the main thread's.
        for i in 0..5 {
            let pair = tool_pair("sidechain", &format!("x{i}"), "Bash", "echo idle", "idle\n");
            for line in pair {
                lines.push(line.replace(
                    r#""type":"assistant""#,
                    r#""type":"assistant","isSidechain":true"#,
                ));
            }
        }

        let refs: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
        write_jsonl(&proj, "repeat.jsonl", &refs);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let repeat = |id: &str| {
            l.sessions
                .iter()
                .find(|s| s.session_id == id)
                .unwrap_or_else(|| panic!("no session {id}"))
                .repeat
                .clone()
        };

        let run = repeat("loop").expect("a run of three trivial echoes");
        assert_eq!(run.count, 3);
        assert_eq!(run.command, "echo idle");

        assert_eq!(repeat("mixed").unwrap().count, 1, "a Read ends the run");
        let switched = repeat("switch").unwrap();
        assert_eq!(switched.count, 1);
        assert_eq!(switched.command, "echo ok");
        assert!(repeat("noisy").is_none(), "a real output ends the run");
        assert_eq!(repeat("dupe").unwrap().count, 1, "one block, counted once");
        assert!(
            repeat("sidechain").is_none(),
            "a subagent's loop is its own"
        );
    }

    /// One assistant message carrying SEVERAL `tool_use` blocks, and the one
    /// user message that carries all their results back — the parallel-batch
    /// shape, as opposed to [`tool_pair`]'s one-at-a-time one.
    fn parallel_batch(session: &str, calls: &[(&str, &str, &str)]) -> Vec<String> {
        let uses: Vec<String> = calls
            .iter()
            .map(|(id, command, _)| {
                format!(
                    r#"{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":{}}}}}"#,
                    json_str(command)
                )
            })
            .collect();
        let results: Vec<String> = calls
            .iter()
            .map(|(id, _, result)| {
                format!(
                    r#"{{"tool_use_id":"{id}","type":"tool_result","content":{}}}"#,
                    json_str(result)
                )
            })
            .collect();
        vec![
            format!(
                r#"{{"type":"assistant","sessionId":"{session}","timestamp":"{ts}","cwd":"/home/me/work/widget","message":{{"model":"claude-opus-4-8","content":[{}],"usage":{{"input_tokens":5,"output_tokens":5}}}}}}"#,
                uses.join(","),
                ts = iso_at(28)
            ),
            format!(
                r#"{{"type":"user","sessionId":"{session}","timestamp":"{ts}","message":{{"role":"user","content":[{}]}}}}"#,
                results.join(","),
                ts = iso_at(27)
            ),
        ]
    }

    #[test]
    fn one_real_result_in_a_parallel_batch_still_ends_the_run() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-parallel-project");
        fs::create_dir_all(&proj).unwrap();

        // 66 bytes: an ordinary command's first line of output, far past the
        // 16-byte triviality floor.
        let real = "warning: 3 targets rebuilt; 1 test failed in crates/widget-core-xy";
        assert_eq!(real.len(), 66);
        assert!(real.len() > REPEAT_TRIVIAL_OUTPUT_BYTES);

        let mut lines: Vec<String> = Vec::new();
        // Five serial trivial calls build a run…
        for (session, order) in [("first-real", true), ("last-real", false)] {
            for i in 0..5 {
                lines.extend(tool_pair(
                    session,
                    &format!("{session}-s{i}"),
                    "Bash",
                    "echo idle",
                    "idle\n",
                ));
            }
            // …then one message dispatches two blocks at once, and only ONE of
            // them comes back with real output. Whichever order the results
            // land in, the run is over: that command was doing something.
            let a = (
                format!("{session}-pa"),
                "echo idle".to_string(),
                real.to_string(),
            );
            let b = (
                format!("{session}-pb"),
                "echo idle".to_string(),
                "idle\n".to_string(),
            );
            let pair = if order { [&a, &b] } else { [&b, &a] };
            let calls: Vec<(&str, &str, &str)> = pair
                .iter()
                .map(|(id, cmd, res)| (id.as_str(), cmd.as_str(), res.as_str()))
                .collect();
            lines.extend(parallel_batch(session, &calls));
        }
        // A parallel batch re-emitted on a second transcript line counts once,
        // not twice — the duplicate guard has to cover every block, not just
        // the last one in the message.
        let batch = parallel_batch(
            "dupe-batch",
            &[
                ("db-a", "echo idle", "idle\n"),
                ("db-b", "echo idle", "idle\n"),
            ],
        );
        lines.push(batch[0].clone());
        lines.push(batch[0].clone());
        lines.push(batch[1].clone());

        let refs: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
        write_jsonl(&proj, "parallel.jsonl", &refs);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let repeat = |id: &str| {
            l.sessions
                .iter()
                .find(|s| s.session_id == id)
                .unwrap_or_else(|| panic!("no session {id}"))
                .repeat
                .clone()
        };

        assert!(
            repeat("first-real").is_none(),
            "a real result on the earlier of two parallel blocks ends the run, got {:?}",
            repeat("first-real")
        );
        assert!(
            repeat("last-real").is_none(),
            "…and so does one on the later block, got {:?}",
            repeat("last-real")
        );
        assert_eq!(
            repeat("dupe-batch").unwrap().count,
            2,
            "two blocks in one message, re-emitted on a second line, count twice and no more"
        );
    }

    #[test]
    fn live_lists_running_subagents() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-live-project");
        let subs = proj.join("sess").join("subagents");
        fs::create_dir_all(&subs).unwrap();
        // Parent session: one recent assistant turn.
        let parent = format!(
            r#"{{"type":"assistant","sessionId":"sess","timestamp":"{}","cwd":"/home/me/work/widget","message":{{"model":"claude-opus-4-8","usage":{{"input_tokens":100,"output_tokens":50}}}}}}"#,
            iso_at(20)
        );
        write_jsonl(&proj, "sess.jsonl", &[parent.as_str()]);
        // A subagent under the same session: recent (running) + attributed.
        let running = format!(
            r#"{{"type":"assistant","isSidechain":true,"sessionId":"sess","agentId":"agent-aaa","attributionAgent":"Explore","attributionSkill":"code-review","timestamp":"{}","message":{{"model":"claude-haiku-4-5","usage":{{"input_tokens":10,"output_tokens":20}}}}}}"#,
            iso_at(15)
        );
        // A second subagent that finished long ago — must NOT be listed.
        let stale = format!(
            r#"{{"type":"assistant","isSidechain":true,"sessionId":"sess","agentId":"agent-bbb","attributionAgent":"Plan","timestamp":"{}","message":{{"model":"claude-haiku-4-5","usage":{{"input_tokens":5,"output_tokens":5}}}}}}"#,
            iso_at(10 * 60)
        );
        write_jsonl(&subs, "agent-aaa.jsonl", &[running.as_str()]);
        write_jsonl(&subs, "agent-bbb.jsonl", &[stale.as_str()]);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let s = l.sessions.iter().find(|s| s.session_id == "sess").unwrap();
        assert!(s.used_subagent);
        // Only the running subagent is surfaced; the stale one is filtered out.
        assert_eq!(s.subagents.len(), 1);
        let sub = &s.subagents[0];
        assert_eq!(sub.agent_id, "agent-aaa");
        assert_eq!(sub.agent.as_deref(), Some("Explore"));
        assert_eq!(sub.skill.as_deref(), Some("code-review"));
        assert_eq!(sub.total_tokens, 30);
        assert_eq!(sub.messages, 1);
        assert!(sub.idle_seconds <= ACTIVE_SECS);
    }

    #[test]
    fn live_context_tokens_is_the_newest_main_thread_turn() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-live-project");
        let subs = proj.join("ctx").join("subagents");
        fs::create_dir_all(&subs).unwrap();
        let turn = |id: &str, side: bool, secs_ago: i64, input: i64, read: i64, create: i64| {
            format!(
                r#"{{"type":"assistant","isSidechain":{side},"sessionId":"ctx","timestamp":"{ts}","cwd":"/home/me/work/widget","message":{{"id":"{id}","model":"claude-opus-4-8","usage":{{"input_tokens":{input},"output_tokens":7,"cache_read_input_tokens":{read},"cache_creation_input_tokens":{create}}}}}}}"#,
                ts = iso_at(secs_ago)
            )
        };
        // Written out of order on purpose: "latest" is by timestamp.
        let newest = turn("m3", false, 10, 5, 1_000, 200);
        let older = turn("m1", false, 50, 1, 900_000, 0);
        let side = turn("s1", true, 5, 1, 9_000_000, 0);
        write_jsonl(&proj, "ctx.jsonl", &[newest.as_str(), older.as_str()]);
        write_jsonl(&subs, "agent-x.jsonl", &[side.as_str()]);
        // A session with only sidechain usage has no main-thread context.
        let only_side = format!(
            r#"{{"type":"assistant","isSidechain":true,"sessionId":"side","timestamp":"{}","message":{{"id":"z","model":"claude-opus-4-8","usage":{{"input_tokens":3,"output_tokens":1}}}}}}"#,
            iso_at(10)
        );
        write_jsonl(&proj, "side.jsonl", &[only_side.as_str()]);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let get = |id: &str| l.sessions.iter().find(|s| s.session_id == id).unwrap();
        assert_eq!(get("ctx").context_tokens, Some(5 + 1_000 + 200));
        assert_eq!(get("side").context_tokens, None);
    }

    #[test]
    fn live_main_tokens_exclude_subagent_transcripts() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("-live-project");
        let subs = proj.join("sup").join("subagents");
        fs::create_dir_all(&subs).unwrap();
        let turn = |sid: &str, id: &str, side: bool, read: i64| {
            let agent = if side { r#""agentId":"a1","# } else { "" };
            format!(
                r#"{{"type":"assistant","isSidechain":{side},{agent}"sessionId":"{sid}","timestamp":"{ts}","cwd":"/home/me/work/widget","message":{{"id":"{id}","model":"claude-opus-4-8","usage":{{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":{read},"cache_creation_input_tokens":0}}}}}}"#,
                ts = iso_at(30)
            )
        };
        // Parent: tiny. Its subagent: 30M cache reads, ~100% of the total.
        let p = turn("sup", "m1", false, 1_000);
        let sub = turn("sup", "s1", true, 30_000_000);
        write_jsonl(&proj, "sup.jsonl", &[p.as_str()]);
        write_jsonl(&subs, "agent-a1.jsonl", &[sub.as_str()]);
        // A genuine main-thread loop in another session.
        let l1 = turn("loop", "m1", false, 30_000_000);
        write_jsonl(&proj, "loop.jsonl", &[l1.as_str()]);
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path());
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let l = live(15);
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let get = |id: &str| l.sessions.iter().find(|s| s.session_id == id).unwrap();
        let sup = get("sup");
        // Whole-session meter still counts the subagent (cost/tokens rules)…
        assert_eq!(sup.tokens.cache_read, 30_001_000);
        // …but the spin input is the parent's own transcript alone.
        assert_eq!(sup.main_tokens.cache_read, 1_000);
        assert_eq!(sup.main_tokens.input, 10);
        let t = crate::core::guard::GuardThresholds {
            cost_usd: 25.0,
            total_tokens: 100_000_000,
            cache_read_share: 0.98,
            cache_read_min_tokens: 20_000_000,
            repeat_count: 30,
            context_tokens: 120_000,
            action: crate::core::guard::GuardAction::Stop,
        };
        let kinds = |s: &CcLiveSession| -> Vec<&'static str> {
            crate::core::guard::breaches(s, &t)
                .into_iter()
                .map(|b| b.threshold)
                .collect()
        };
        assert!(!kinds(sup).contains(&"spin"), "{:?}", kinds(sup));
        assert!(
            kinds(get("loop")).contains(&"spin"),
            "{:?}",
            kinds(get("loop"))
        );
    }

    #[test]
    fn tool_uses_parses_blocks_leniently() {
        // Mixed content: a real tool_use (object caller), a text block, a
        // malformed tool_use (no id), and a string-caller tool_use.
        let m: RawMessage = serde_json::from_str(
            r#"{"content":[
                {"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls"},"caller":{"type":"direct"}},
                {"type":"text","text":"hi"},
                {"type":"tool_use","name":"NoId"},
                {"type":"tool_use","id":"tu2","name":"Skill","caller":"direct"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            m.tool_uses(),
            vec![
                (
                    "tu1".to_string(),
                    "Bash".to_string(),
                    Some(r#"{"type":"direct"}"#.to_string()),
                    // The one scalar lifted out of `input`.
                    Some("ls".to_string()),
                ),
                (
                    "tu2".to_string(),
                    "Skill".to_string(),
                    Some("direct".to_string()),
                    // No `input` at all: absent, not an error.
                    None,
                ),
            ]
        );
        // A plain-string content (user turns) yields nothing and doesn't error.
        let m: RawMessage = serde_json::from_str(r#"{"content":"just text"}"#).unwrap();
        assert!(m.tool_uses().is_empty());
    }

    /// One-value SQL query against the ingest db (test-side read only; all
    /// writes still go through `Store`).
    fn q<T: rusqlite::types::FromSql>(db: &Path, sql: &str) -> T {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn sync_ingests_tool_calls_and_subagent_linkage() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        let subs = proj.join("s1").join("subagents");
        fs::create_dir_all(&subs).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                r#"{"type":"user","uuid":"u0","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/work/widget","gitBranch":"main","entrypoint":"cli","message":{"role":"user","content":"hi"}}"#,
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","cwd":"/home/me/work/widget","attributionSkill":"build","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls"},"caller":{"type":"direct"}}],"usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":50,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        // Subagent transcript: same sessionId as the parent (the linkage),
        // plus an agentId attributing its rows to the run.
        write_jsonl(
            &subs,
            "agent-aaa.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u2","isSidechain":true,"sessionId":"s1","agentId":"agent-aaa","attributionAgent":"Explore","timestamp":"2026-06-15T01:10:00.000Z","message":{"model":"claude-haiku-4-5","content":[{"type":"tool_use","id":"tu2","name":"Read","caller":{"type":"direct"}}],"usage":{"input_tokens":10,"output_tokens":20}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let rep = sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        assert_eq!(rep.files_scanned, 2);
        assert_eq!(rep.files_ingested, 2);
        assert_eq!(rep.sessions, 1);
        assert_eq!(rep.messages_added, 2);
        assert_eq!(rep.tool_calls_added, 2);

        // One session, span over ALL lines, subagent flag OR-merged in from
        // the sidechain file, metadata keep-first.
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_sessions"), 1);
        assert_eq!(
            q::<String>(&db, "SELECT cwd FROM cc_sessions"),
            "/home/me/work/widget"
        );
        assert_eq!(q::<i64>(&db, "SELECT used_subagent FROM cc_sessions"), 1);
        assert_eq!(
            q::<i64>(&db, "SELECT end_ts - start_ts FROM cc_sessions"),
            600
        );
        // Messages keyed by event uuid; the subagent's row carries agent_id.
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 2);
        assert_eq!(
            q::<String>(&db, "SELECT agent_id FROM cc_messages WHERE uuid = 'u2'"),
            "agent-aaa"
        );
        // Tool calls linked to session + message uuid; caller kept verbatim.
        assert_eq!(
            q::<String>(
                &db,
                "SELECT session_id || '/' || message_uuid || '/' || name || '/' || caller \
                 FROM cc_tool_calls WHERE tool_use_id = 'tu1' AND agent_id IS NULL"
            ),
            r#"s1/u1/Bash/{"type":"direct"}"#
        );
        assert_eq!(
            q::<String>(
                &db,
                "SELECT agent_id FROM cc_tool_calls WHERE tool_use_id = 'tu2'"
            ),
            "agent-aaa"
        );
        // The subagent run row links the run to its parent session.
        assert_eq!(
            q::<String>(
                &db,
                "SELECT session_id || '/' || agent FROM cc_agent_runs WHERE agent_id = 'agent-aaa'"
            ),
            "s1/Explore"
        );
    }

    #[test]
    fn one_api_response_written_as_several_lines_is_counted_once() {
        // task 693: Claude Code writes one API response as several transcript
        // lines (thinking, then text/tool_use), each repeating the identical
        // `message.usage`. Rows stay per line; usage is summed once per
        // `message.id`. The advisor turn nested in that usage is NOT a
        // duplicate — it is real, separately billed tokens and must survive.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        let usage = r#""usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":30,"cache_creation_input_tokens":40,"iterations":[{"type":"advisor_message","model":"claude-opus-4-8","input_tokens":1000,"output_tokens":2000}]}"#;
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                &format!(
                    r#"{{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/w","message":{{"id":"msg_A","model":"claude-sonnet-5","content":[{{"type":"text","text":"thinking out loud"}}],{usage}}}}}"#
                ),
                &format!(
                    r#"{{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","cwd":"/w","message":{{"id":"msg_A","model":"claude-sonnet-5","content":[{{"type":"text","text":"hi"}}],{usage}}}}}"#
                ),
                // A second, genuinely distinct response.
                r#"{"type":"assistant","uuid":"u3","sessionId":"s1","timestamp":"2026-06-15T01:00:02.000Z","cwd":"/w","message":{"id":"msg_B","model":"claude-sonnet-5","usage":{"input_tokens":1,"output_tokens":2}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        // Rows are per line and untouched: 3 events + 2 advisor rows.
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 5);
        assert_eq!(
            q::<String>(&db, "SELECT message_id FROM cc_messages WHERE uuid = 'u2'"),
            "msg_A"
        );
        // The advisor row's key is its own, derived from the parent's
        // `message.id` — so the copy on each line collapses to one, but it is
        // never mistaken for the wrapper turn.
        assert_eq!(
            q::<String>(
                &db,
                "SELECT message_id FROM cc_messages WHERE uuid = 'u1:advisor:0'"
            ),
            "msg_A:advisor:0"
        );

        let d = collect(&store, "all").unwrap();
        // msg_A once + msg_B once + the advisor turn once = 3 messages.
        assert_eq!(d.overview.messages, 3);
        assert_eq!(d.overview.tokens.input, 10 + 1 + 1000);
        assert_eq!(d.overview.tokens.output, 20 + 2 + 2000);
        assert_eq!(d.overview.tokens.cache_read, 30);
        assert_eq!(d.overview.tokens.cache_creation, 40);
        assert_eq!(d.sessions[0].messages, 3);
        assert_eq!(
            d.agents
                .iter()
                .find(|a| a.agent == "advisor")
                .unwrap()
                .tokens
                .output,
            2000
        );

        // The session detail page sums the same way.
        let det = session_detail(&store, "s1").unwrap().unwrap();
        assert_eq!(det.messages, 3);
        assert_eq!(det.tokens.input, 10 + 1 + 1000);
        assert_eq!(det.total_tokens, d.overview.total_tokens);
        // …while the call tree still draws one response node per line.
        let g = session_graph(&store, "s1", 100).unwrap().unwrap();
        assert_eq!(
            g.nodes
                .iter()
                .filter(|n| n.kind == CcGraphNodeKind::Response)
                .count(),
            2
        );
    }

    #[test]
    fn window_of_n_days_covers_n_calendar_days_ending_today() {
        // task 693: `7d` used to floor `now - 7*86400` to midnight, i.e. days
        // t-7..t inclusive = EIGHT dates.
        let day: i64 = 86_400;
        let now: i64 = 1_800_000_000; // arbitrary; only the date floor matters
        let today = now.div_euclid(day) * day;
        assert_eq!(window_cutoff("7d", now), Some(today - 6 * day));
        assert_eq!(window_cutoff("1d", now), Some(today));
        assert_eq!(window_cutoff("30d", now), Some(today - 29 * day));
        assert_eq!(window_cutoff("all", now), None);
    }

    #[test]
    fn sync_ingests_advisor_calls() {
        // task 340: an advisor call is one `assistant` event with a
        // `server_tool_use` block naming "advisor" and its own (large) model
        // usage nested in `usage.iterations`, NOT a separate transcript line
        // the way a Task-tool subagent gets one. Both the tool call and the
        // advisor model's real usage must still be ingested.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","cwd":"/home/me/work/widget","attributionSkill":"build","message":{"model":"claude-sonnet-5","content":[{"type":"server_tool_use","id":"srv1","name":"advisor","input":{}}],"usage":{"input_tokens":4,"output_tokens":683,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"iterations":[{"type":"message","input_tokens":2,"output_tokens":85},{"type":"advisor_message","model":"claude-opus-4-8","input_tokens":91627,"output_tokens":18716,"cache_read_input_tokens":100,"cache_creation_input_tokens":50},{"type":"message","input_tokens":2,"output_tokens":598}]}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let rep = sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        assert_eq!(rep.files_ingested, 1);
        // The caller's wrapper turn AND the advisor's own turn each yield a
        // message row.
        assert_eq!(rep.messages_added, 2);
        assert_eq!(rep.tool_calls_added, 1);

        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 2);
        assert_eq!(
            q::<String>(&db, "SELECT model FROM cc_messages WHERE uuid = 'u1'"),
            "claude-sonnet-5"
        );
        // The advisor row is keyed off the parent event's uuid (no uuid of
        // its own), carries the advisor's real model + tokens, and is
        // tagged agent "advisor" so it surfaces distinctly from its caller.
        let advisor_uuid = q::<String>(&db, "SELECT uuid FROM cc_messages WHERE uuid != 'u1'");
        assert_eq!(advisor_uuid, "u1:advisor:0");
        assert_eq!(
            q::<String>(
                &db,
                "SELECT model || '/' || agent || '/' || skill || '/' \
                 || input_tokens || '/' || output_tokens \
                 || '/' || cache_read_tokens || '/' || cache_creation_tokens \
                 FROM cc_messages WHERE uuid = 'u1:advisor:0'"
            ),
            "claude-opus-4-8/advisor/build/91627/18716/100/50"
        );
        assert_eq!(
            q::<i64>(
                &db,
                "SELECT COUNT(*) FROM cc_messages \
                 WHERE uuid = 'u1:advisor:0' AND agent_id IS NULL"
            ),
            1
        );
        // The advisor tool call itself is linked back to the parent event.
        assert_eq!(
            q::<String>(
                &db,
                "SELECT session_id || '/' || message_uuid || '/' || name \
                 FROM cc_tool_calls WHERE tool_use_id = 'srv1'"
            ),
            "s1/u1/advisor"
        );
    }

    #[test]
    fn sync_is_idempotent_and_resumes_incrementally() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        let l1 = r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":1,"output_tokens":2}}}"#;
        let l2 = r#"{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":3,"output_tokens":4}}}"#;
        let l3 = r#"{"type":"assistant","uuid":"u3","sessionId":"s1","timestamp":"2026-06-15T01:10:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu3","name":"Read","caller":{"type":"direct"}}],"usage":{"input_tokens":5,"output_tokens":6}}}"#;
        write_jsonl(&proj, "s1.jsonl", &[l1, l2]);
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let first = sync(&mut store, false).unwrap();
        assert_eq!(first.files_ingested, 1);
        assert_eq!(first.messages_added, 2);
        assert_eq!(first.tool_calls_added, 1);

        // Unchanged tree: the cursor (mtime + size) skips the file unread.
        let second = sync(&mut store, false).unwrap();
        assert_eq!(second.files_scanned, 1);
        assert_eq!(second.files_ingested, 0);
        assert_eq!(second.sessions, 0);
        assert_eq!(second.messages_added, 0);
        assert_eq!(second.tool_calls_added, 0);

        // Append one event: only the new line ingests (cursor resume), no dupes.
        {
            let mut f = fs::OpenOptions::new()
                .append(true)
                .open(proj.join("s1.jsonl"))
                .unwrap();
            writeln!(f, "{l3}").unwrap();
        }
        let third = sync(&mut store, false).unwrap();
        assert_eq!(third.files_ingested, 1);
        assert_eq!(third.messages_added, 1);
        assert_eq!(third.tool_calls_added, 1);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 3);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_tool_calls"), 2);

        // Shrunk file (rewrite/rotation — abnormal): full re-parse from 0,
        // upsert keys keep it duplicate-free.
        write_jsonl(&proj, "s1.jsonl", &[l1]);
        let fourth = sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        assert_eq!(fourth.files_ingested, 1);
        assert_eq!(fourth.messages_added, 0);
        assert_eq!(fourth.tool_calls_added, 0);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 3);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_tool_calls"), 2);
    }

    #[test]
    fn rebuild_reparses_unchanged_files_without_duplicating_rows() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        let l1 = r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","caller":{"type":"direct"}}],"usage":{"input_tokens":1,"output_tokens":2}}}"#;
        write_jsonl(&proj, "s1.jsonl", &[l1]);
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let first = sync(&mut store, false).unwrap();
        assert_eq!(first.files_ingested, 1);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_files"), 1);

        // Unchanged tree, no rebuild: cursor skips the file unread.
        let plain = sync(&mut store, false).unwrap();
        assert_eq!(plain.files_ingested, 0);

        // Simulate the mesa-task-340 scenario: a row later versions of the
        // parser would emit is missing from an older ingest (here, deleted
        // directly to stand in for "never ingested by the old parser").
        // A rebuild re-walks the same bytes and backfills it — the actual
        // value-add over a plain sync, which the cursor would have skipped.
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute("DELETE FROM cc_tool_calls WHERE tool_use_id = 'tu1'", [])
                .unwrap();
        }
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_tool_calls"), 0);

        // Also stand in for the *unsupported* case: a fix that would change
        // an already-present row's stored values. `cc_messages` inserts on
        // `DO NOTHING`, so this corrupted value must NOT be corrected by a
        // rebuild — proving rebuild is additive-only, never corrective.
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE cc_messages SET input_tokens = 999 WHERE uuid = 'u1'",
                [],
            )
            .unwrap();
        }

        // Unchanged tree, rebuild: the cursor is cleared first, so the file
        // is re-walked from byte 0 regardless of mtime/size.
        let rebuilt = sync(&mut store, true).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        assert_eq!(rebuilt.files_scanned, 1);
        assert_eq!(rebuilt.files_ingested, 1);
        // The missing tool-call row is backfilled...
        assert_eq!(rebuilt.tool_calls_added, 1);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_tool_calls"), 1);
        // ...no duplicate cc_files cursor or cc_messages row is created...
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_files"), 1);
        assert_eq!(q::<i64>(&db, "SELECT COUNT(*) FROM cc_messages"), 1);
        assert_eq!(rebuilt.messages_added, 0);
        // ...and the already-present (corrupted) message row is left as-is —
        // rebuild backfills missing rows, it does not correct existing ones.
        assert_eq!(
            q::<i64>(
                &db,
                "SELECT input_tokens FROM cc_messages WHERE uuid = 'u1'"
            ),
            999
        );
    }

    #[test]
    fn window_filters_persisted_rows() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-p");
        fs::create_dir_all(&proj).unwrap();
        // One session entirely in the past; one spanning past → now.
        write_jsonl(
            &proj,
            "old.jsonl",
            &[
                r#"{"type":"assistant","uuid":"uo","sessionId":"old","timestamp":"2000-01-01T00:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":1,"output_tokens":1}}}"#,
            ],
        );
        let recent = format!(
            r#"{{"type":"assistant","uuid":"m2","sessionId":"mix","timestamp":"{}","message":{{"model":"claude-opus-4-8","usage":{{"input_tokens":5,"output_tokens":6}}}}}}"#,
            iso_at(60)
        );
        write_jsonl(
            &proj,
            "mix.jsonl",
            &[
                r#"{"type":"assistant","uuid":"m1","sessionId":"mix","timestamp":"2000-01-01T00:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":7,"output_tokens":0}}}"#,
                recent.as_str(),
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        // `all`: everything persisted is reported.
        let all = collect(&store, "all").unwrap();
        assert_eq!(all.overview.sessions, 2);
        assert_eq!(all.overview.messages, 3);
        assert!(all.since.is_none());

        // `7d`: the year-2000 session drops out; the spanning session stays
        // but only its in-window message counts, and its duration is clamped
        // to the window rather than the 26-year stored span.
        let d7 = collect(&store, "7d").unwrap();
        assert_eq!(d7.window, "7d");
        assert!(d7.since.is_some());
        assert_eq!(d7.overview.sessions, 1);
        assert_eq!(d7.overview.messages, 1);
        assert_eq!(d7.overview.total_tokens, 11);
        let row = &d7.sessions[0];
        assert_eq!(row.session_id, "mix");
        assert_eq!(row.messages, 1);
        assert!(row.duration_minutes <= 8.0 * 24.0 * 60.0);

        // `<n>d` free-form windows share the same path/shape.
        let d2 = collect(&store, "2d").unwrap();
        assert_eq!(d2.overview.sessions, 1);
        assert_eq!(d2.overview.total_tokens, 11);

        // A subscription window is the same aggregation over a caller-supplied
        // cutoff: two minutes ago keeps only the recent message, and asking for
        // one without that cutoff is an error rather than a silent 30-day
        // dashboard wearing a `cc-5h` label.
        let open = collect_since(&store, "cc-5h", now_unix() - 120).unwrap();
        assert_eq!(open.window, "cc-5h");
        assert_eq!(open.overview.sessions, 1);
        assert_eq!(open.overview.messages, 1);
        assert_eq!(open.overview.total_tokens, 11);
        assert!(matches!(
            collect(&store, "cc-5h"),
            Err(Error::Validation(_))
        ));
        // Including the project-scoped zero-state shortcut, which returns
        // before `collect_inner` would have caught it.
        assert!(matches!(
            collect_for_project(&store, "cc-7d", &[]),
            Err(Error::Validation(_))
        ));
    }

    #[test]
    fn a_subscription_window_starts_its_reset_time_minus_its_length() {
        use super::super::types::CcUsageWindow;
        let win = |resets: &str| CcUsageWindow {
            utilization: 0.0,
            resets_at: Some(resets.to_string()),
        };
        let usage = CcUsage {
            five_hour: Some(win("2026-08-19T17:20:00.468279+00:00")),
            seven_day: Some(win("2026-08-21T13:00:00.468304+00:00")),
            seven_day_opus: None,
            seven_day_sonnet: None,
            extra_usage: None,
            plan_tier: None,
            fetched_at_unix: 0,
        };
        // The endpoint reports when the window closes; its length is fixed by
        // the plan, so the open window started that much earlier.
        assert_eq!(
            usage_window_start("cc-5h", &usage),
            parse_ts("2026-08-19T12:20:00Z")
        );
        assert_eq!(
            usage_window_start("cc-7d", &usage),
            parse_ts("2026-08-14T13:00:00Z")
        );
        // Not a subscription token, and a snapshot with nothing open: both
        // `None`, which is what makes the caller say `unavailable` instead of
        // inventing a cutoff.
        assert_eq!(usage_window_start("30d", &usage), None);
        assert!(is_usage_window("cc-5h") && is_usage_window("CC-7D"));
        assert!(!is_usage_window("7d"));
        let empty = CcUsage {
            five_hour: None,
            seven_day: Some(CcUsageWindow {
                utilization: 0.0,
                resets_at: None,
            }),
            seven_day_opus: None,
            seven_day_sonnet: None,
            extra_usage: None,
            plan_tier: None,
            fetched_at_unix: 0,
        };
        assert_eq!(usage_window_start("cc-5h", &empty), None);
        assert_eq!(usage_window_start("cc-7d", &empty), None);
        // A zone `parse_ts` would ignore is refused outright: reading it would
        // put the window's start seven hours out with nothing to show for it.
        let offset = CcUsage {
            five_hour: Some(win("2026-08-19T10:20:00.468279-07:00")),
            seven_day: None,
            seven_day_opus: None,
            seven_day_sonnet: None,
            extra_usage: None,
            plan_tier: None,
            fetched_at_unix: 0,
        };
        assert_eq!(usage_window_start("cc-5h", &offset), None);
    }

    // ---- tool targets (task 583) ----

    fn target(json: &str) -> Option<String> {
        tool_target(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn tool_target_picks_the_key_that_says_what_the_call_did() {
        // The shapes actually observed across 52k real calls.
        // `command` beats `description`: Bash carries both.
        assert_eq!(
            target(r#"{"command":"git status","description":"check"}"#).as_deref(),
            Some("git status")
        );
        assert_eq!(
            target(r#"{"file_path":"/a/b/cc.rs","limit":20}"#).as_deref(),
            Some("/a/b/cc.rs")
        );
        assert_eq!(
            target(r#"{"skill":"inaros-swe:refine","args":"583"}"#).as_deref(),
            Some("inaros-swe:refine")
        );
        assert_eq!(
            target(r#"{"url":"https://x.dev","prompt":"summarize"}"#).as_deref(),
            Some("https://x.dev")
        );
        // Agent: the one-line description, never the prompt.
        assert_eq!(
            target(r#"{"description":"hunt bugs","prompt":"...","subagent_type":"guru"}"#)
                .as_deref(),
            Some("hunt bugs")
        );
        // TaskCreate's pair.
        assert_eq!(
            target(r#"{"subject":"ship it","description":"longer"}"#).as_deref(),
            Some("ship it")
        );

        // No known key -> None, rather than an arbitrary field. `advisor`
        // sends `{}`; StructuredOutput sends a caller-defined payload.
        assert_eq!(target(r#"{}"#), None);
        assert_eq!(target(r#"{"refuted":true,"evidence":"..."}"#), None);
        // Bulk payloads are not keys, so a Write is its path, never its file.
        assert_eq!(
            target(r#"{"file_path":"/a/b.txt","content":"...500KB..."}"#).as_deref(),
            Some("/a/b.txt")
        );
        assert_eq!(target(r#"{"prompt":"a very long prompt"}"#), None);

        // Non-object inputs: unparsed, a bare string, a list, null. The first
        // of these is a shape real `Read` calls actually arrive in.
        assert_eq!(
            target(r#"{"__unparsedToolInput":"Read(file_path: \"/a\")"}"#),
            None
        );
        assert_eq!(target(r#""just a string""#), None);
        assert_eq!(target(r#"[1,2]"#), None);
        assert_eq!(target("null"), None);
        // A non-string value under a known key is skipped, not stringified.
        assert_eq!(target(r#"{"command":42}"#), None);
        // Blank/whitespace-only collapses to nothing, and nothing is `None`.
        assert_eq!(target(r#"{"command":"   \n  "}"#), None);
    }

    #[test]
    fn tool_target_sanitizes_and_caps() {
        // A heredoc is one row: newlines and tabs collapse so a stored target
        // can never span lines or move a cursor when the JSON is catted.
        assert_eq!(
            target("{\"command\":\"python3 - <<'PY'\\n\\tprint(1)\\nPY\"}").as_deref(),
            Some("python3 - <<'PY' print(1) PY")
        );
        // Control characters are dropped outright (here: a bare ESC).
        assert_eq!(
            target("{\"command\":\"echo \\u001b[31mred\"}").as_deref(),
            Some("echo [31mred")
        );

        // Over the cap: exactly TARGET_MAX_CHARS kept, plus one ellipsis.
        let long = "x".repeat(TARGET_MAX_CHARS + 50);
        let got = target(&format!(r#"{{"command":"{long}"}}"#)).unwrap();
        assert_eq!(got.chars().count(), TARGET_MAX_CHARS + 1);
        assert!(got.ends_with('…'));
        // At the cap exactly: kept whole, no ellipsis.
        let exact = "y".repeat(TARGET_MAX_CHARS);
        let got = target(&format!(r#"{{"command":"{exact}"}}"#)).unwrap();
        assert_eq!(got.chars().count(), TARGET_MAX_CHARS);
        assert!(!got.ends_with('…'));

        // Multi-byte input is counted and cut by CHARACTER, so the cap can
        // never split a code point and produce invalid UTF-8.
        let wide = "é".repeat(TARGET_MAX_CHARS + 10);
        let got = target(&format!(r#"{{"command":"{wide}"}}"#)).unwrap();
        assert_eq!(got.chars().count(), TARGET_MAX_CHARS + 1);
    }

    /// `RawMessage::assistant_text` over a raw `message` object.
    fn prose(json: &str) -> Option<String> {
        let msg: RawMessage = serde_json::from_str(json).unwrap();
        msg.assistant_text()
    }

    #[test]
    fn assistant_text_lifts_prose_and_ignores_everything_else() {
        // The common real shape: a sentence, then the calls it introduced.
        // The prose is the preview; the tool blocks contribute nothing.
        assert_eq!(
            prose(
                r#"{"content":[{"type":"text","text":"Let me read the file."},
                    {"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/a"}}]}"#
            )
            .as_deref(),
            Some("Let me read the file.")
        );
        // Tool-use only -> nothing stored, so no response node.
        assert_eq!(
            prose(r#"{"content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{}}]}"#),
            None
        );
        // Prose that sanitizes to empty is the same as no prose.
        assert_eq!(
            prose(r#"{"content":[{"type":"text","text":"  \n\t "}]}"#),
            None
        );
        assert_eq!(prose(r#"{"content":[{"type":"text","text":""}]}"#), None);
        // Non-array content (a user line carries a bare string), absent
        // content, and a `text` block whose `text` is missing or non-string.
        assert_eq!(prose(r#"{"content":"just a string"}"#), None);
        assert_eq!(prose(r#"{}"#), None);
        assert_eq!(prose(r#"{"content":[{"type":"text"}]}"#), None);
        assert_eq!(prose(r#"{"content":[{"type":"text","text":42}]}"#), None);
        // `thinking` blocks are excluded: reasoning prose would be
        // indistinguishable from the reply in the same field, and would win
        // the cap over it.
        assert_eq!(
            prose(
                r#"{"content":[{"type":"thinking","thinking":"weighing options"},
                    {"type":"text","text":"Done."}]}"#
            )
            .as_deref(),
            Some("Done.")
        );
        assert_eq!(
            prose(r#"{"content":[{"type":"thinking","thinking":"weighing options"}]}"#),
            None
        );
    }

    #[test]
    fn assistant_text_joins_blocks_in_order_then_sanitizes_once() {
        // Several text blocks are ONE preview, in array order.
        assert_eq!(
            prose(
                r#"{"content":[{"type":"text","text":"First."},
                    {"type":"tool_use","id":"tu1","name":"Bash","input":{}},
                    {"type":"text","text":"Second."},
                    {"type":"text","text":"Third."}]}"#
            )
            .as_deref(),
            Some("First. Second. Third.")
        );
        // Same sanitizer as `tool_target`: newline/tab runs collapse to one
        // space and control characters are dropped, so a stored preview can
        // never span lines or move a terminal cursor.
        assert_eq!(
            prose("{\"content\":[{\"type\":\"text\",\"text\":\"line one\\n\\n\\tline two\"}]}")
                .as_deref(),
            Some("line one line two")
        );
        assert_eq!(
            prose("{\"content\":[{\"type\":\"text\",\"text\":\"red \\u001b[31malert\"}]}")
                .as_deref(),
            Some("red [31malert")
        );

        // A long paragraph is capped in CHARACTERS, not bytes — the cap is
        // shared with `tool_target`, there is no second constant.
        let long = "é".repeat(10_000);
        let got = prose(&format!(
            r#"{{"content":[{{"type":"text","text":"{long}"}}]}}"#
        ))
        .unwrap();
        assert_eq!(got.chars().count(), TARGET_MAX_CHARS + 1);
        assert!(got.ends_with('…'));
        assert!(got.len() < 10_000);

        // The cap bounds the MESSAGE, not each block: two blocks each at the
        // cap yield one capped preview, not two. (Here the cut lands on the
        // joining space, which the shipped sanitizer drops without an
        // ellipsis — `tool_target`'s behaviour, reused verbatim.)
        let half = "z".repeat(TARGET_MAX_CHARS);
        let got = prose(&format!(
            r#"{{"content":[{{"type":"text","text":"{half}"}},{{"type":"text","text":"{half}"}}]}}"#
        ))
        .unwrap();
        assert_eq!(got.chars().count(), TARGET_MAX_CHARS);
    }

    #[test]
    fn ingest_stores_a_preview_for_a_prose_bearing_message_only() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                // Prose + a tool call in one message.
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"text","text":"Reading\nthe file."},{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/a"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                // Tool-use only.
                r#"{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu2","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let msgs = store.cc_session_messages("s1").unwrap();
        let by = |u: &str| msgs.iter().find(|m| m.uuid == u).unwrap().preview.clone();
        assert_eq!(by("u1").as_deref(), Some("Reading the file."));
        assert_eq!(by("u2"), None);
    }

    /// One transcript line, as `human_prompt` sees it.
    fn prompt_of(json: &str) -> Option<String> {
        human_prompt(&serde_json::from_str::<RawLine>(json).unwrap())
    }

    #[test]
    fn human_prompt_accepts_a_typed_turn_and_a_slash_command() {
        // The authoritative modern shape: `origin.type == "human"`.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"type":"human"},
                    "message":{"content":"add a prompts row to the timeline"}}"#
            )
            .as_deref(),
            Some("add a prompts row to the timeline")
        );
        // …and the key upstream renamed it to. Both spellings are live in the
        // corpus, and reading only one rejects every human turn written by the
        // other (task 814) — not "no origin", which would fall back to the
        // prefix list and accept this.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"kind":"human"},
                    "message":{"content":"add a prompts row to the timeline"}}"#
            )
            .as_deref(),
            Some("add a prompts row to the timeline")
        );
        // A line carrying BOTH spellings must still parse. This is why
        // `RawOrigin` has two fields rather than one `#[serde(alias)]`: an
        // alias makes this a duplicate-field error, and every parse site skips
        // an unparseable line — so emitting both keys (the ordinary way to ship
        // a rename) would drop the whole line from the ingest, which is worse
        // than the bug the second spelling fixes.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"type":"human","kind":"human"},
                    "message":{"content":"both keys"}}"#
            )
            .as_deref(),
            Some("both keys")
        );
        // Either key order, same answer.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"kind":"human","type":"human"},
                    "message":{"content":"both keys, other order"}}"#
            )
            .as_deref(),
            Some("both keys, other order")
        );
        // An array of text blocks flattens the same way, in order.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"type":"human"},
                    "message":{"content":[{"type":"text","text":"first"},
                                          {"type":"text","text":"second"}]}}"#
            )
            .as_deref(),
            Some("first second")
        );
        // A typed slash command: Claude Code rewrites it into a command
        // envelope, and the envelope is unwrapped back to what was typed.
        // Accepted whatever `origin` says — this IS human input.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"<command-message>execute-refine</command-message><command-name>/execute-refine</command-name><command-args>774</command-args>"}}"#
            )
            .as_deref(),
            Some("/execute-refine 774")
        );
        // No args, or blank args: the bare command name.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"<command-name>/clear</command-name><command-args></command-args>"}}"#
            )
            .as_deref(),
            Some("/clear")
        );
        // Legacy line — no `origin` at all — whose text hits nothing on the
        // fallback list.
        assert_eq!(
            prompt_of(r#"{"type":"user","message":{"content":"ship it"}}"#).as_deref(),
            Some("ship it")
        );
        // The shared cap, not a second one: 250 chars in, 200 + `…` out.
        let long = "x".repeat(250);
        let capped = prompt_of(&format!(
            r#"{{"type":"user","origin":{{"type":"human"}},"message":{{"content":"{long}"}}}}"#
        ))
        .unwrap();
        assert_eq!(capped.chars().count(), TARGET_MAX_CHARS + 1);
        assert!(capped.ends_with('…'));
    }

    #[test]
    fn human_prompt_rejects_every_machine_authored_user_line() {
        // Not a user line at all.
        assert_eq!(
            prompt_of(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}"#
            ),
            None
        );
        // Claude Code's own injections are flagged `isMeta`.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","isMeta":true,"origin":{"type":"human"},
                    "message":{"content":"Caveat: …"}}"#
            ),
            None
        );
        // A sidechain user line is a subagent's task prompt — already the
        // agent node's `description`, and not the main thread.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","isSidechain":true,"origin":{"type":"human"},
                    "message":{"content":"Research the store layer"}}"#
            ),
            None
        );
        // A tool result riding back in, flagged.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","toolUseResult":{"stdout":"ok"},
                    "message":{"content":"ok"}}"#
            ),
            None
        );
        // …and the ~794 carriers in the real corpus that have no
        // `toolUseResult` — one `tool_result` block condemns the line, even
        // alongside a `text` block.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"ok"},
                                                        {"type":"text","text":"and some prose"}]}}"#
            ),
            None
        );
        // Legacy prefix fallback, one per shape that matters.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"<local-command-stdout>total 8</local-command-stdout>"}}"#
            ),
            None
        );
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"<system-reminder>be brief</system-reminder>"}}"#
            ),
            None
        );
        assert_eq!(
            prompt_of(r#"{"type":"user","message":{"content":"[Image: screenshot.png]"}}"#),
            None
        );
        // Both interrupt variants — the entry stops before the `]` for this.
        assert_eq!(
            prompt_of(r#"{"type":"user","message":{"content":"[Request interrupted by user]"}}"#),
            None
        );
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"[Request interrupted by user for tool use]"}}"#
            ),
            None
        );
        // Ctrl-B bash mode: the captured output is machine text, the command
        // above it is what the user typed and is kept.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","message":{"content":"<bash-stdout>total 8</bash-stdout><bash-stderr></bash-stderr>"}}"#
            ),
            None
        );
        // A `<system-reminder>` block inside an array is dropped rather than
        // condemning the line — the human's own text beside it survives.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"type":"human"},
                    "message":{"content":[{"type":"text","text":"<system-reminder>ctx</system-reminder>"},
                                          {"type":"text","text":"do the thing"}]}}"#
            )
            .as_deref(),
            Some("do the thing")
        );
        // With `origin` present it is authoritative: a non-human origin is
        // rejected however innocuous the text reads.
        assert_eq!(
            prompt_of(
                r#"{"type":"user","origin":{"type":"hook"},"message":{"content":"plain text"}}"#
            ),
            None
        );
        // Nothing to preview.
        assert_eq!(
            prompt_of(r#"{"type":"user","message":{"content":"   "}}"#),
            None
        );
        assert_eq!(
            prompt_of(r#"{"type":"user","message":{"content":42}}"#),
            None
        );
        assert_eq!(prompt_of(r#"{"type":"user"}"#), None);
    }

    #[test]
    fn ingest_stores_main_thread_prompts_only_and_is_idempotent() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                r#"{"type":"user","uuid":"p1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","origin":{"type":"human"},"message":{"content":"read\tthe file"}}"#,
                r#"{"type":"user","uuid":"p2","sessionId":"s1","timestamp":"2026-06-15T01:00:05.000Z","message":{"content":"<command-name>/execute-todo</command-name><command-args>774</command-args>"}}"#,
                // Rejected: meta, sidechain, tool-result carrier — and a line
                // with no uuid, which the existing guard already drops.
                r#"{"type":"user","uuid":"p3","sessionId":"s1","timestamp":"2026-06-15T01:00:06.000Z","isMeta":true,"message":{"content":"hook fired"}}"#,
                r#"{"type":"user","uuid":"p4","sessionId":"s1","timestamp":"2026-06-15T01:00:07.000Z","isSidechain":true,"origin":{"type":"human"},"message":{"content":"subagent task"}}"#,
                r#"{"type":"user","uuid":"p5","sessionId":"s1","timestamp":"2026-06-15T01:00:08.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"ok"}]}}"#,
                r#"{"type":"user","sessionId":"s1","timestamp":"2026-06-15T01:00:09.000Z","origin":{"type":"human"},"message":{"content":"no uuid, no row"}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        // A second walk from byte 0 must change nothing.
        sync(&mut store, true).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let rows = store.cc_session_prompts("s1").unwrap();
        let got: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.uuid.as_str(), r.preview.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![("p1", "read the file"), ("p2", "/execute-todo 774")]
        );
        // Prompts are their own table: no message row was invented for them.
        assert!(store.cc_session_messages("s1").unwrap().is_empty());
    }

    #[test]
    fn session_graph_emits_prompt_nodes_first_at_an_equal_ts() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                // Prompt, response and tool call all stamped the same second:
                // the tie the rank must break, prompt → response → tool.
                r#"{"type":"user","uuid":"p1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","origin":{"type":"human"},"message":{"content":"read the file"}}"#,
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"text","text":"Reading it."},{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/a"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                r#"{"type":"user","uuid":"p2","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","origin":{"type":"human"},"message":{"content":"now commit"}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let g = session_graph(&store, "s1", GRAPH_NODE_LIMIT)
            .unwrap()
            .unwrap();
        let ids: Vec<&str> = g.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["session", "prompt:p1", "msg:u1", "tool:tu1", "prompt:p2"]
        );

        let p = g.nodes.iter().find(|n| n.id == "prompt:p1").unwrap();
        assert_eq!(p.kind, CcGraphNodeKind::Prompt);
        assert_eq!(p.name, "Prompt");
        assert_eq!(p.target.as_deref(), Some("read the file"));
        // No model, no usage of its own — a user turn is billed as part of the
        // reply it provokes, so any number here would be invented.
        assert_eq!(p.model, None);
        assert_eq!(p.total_tokens, 0);
        assert_eq!(p.est_cost_usd, 0.0);
        assert!(p.tokens_are_rollup);

        // Always a direct child of the root, and never a parent itself.
        let parent = |to: &str| {
            g.edges
                .iter()
                .find(|e| e.to == to)
                .map(|e| e.from.as_str())
                .unwrap()
        };
        assert_eq!(parent("prompt:p1"), "session");
        assert_eq!(parent("prompt:p2"), "session");
        assert!(!g.edges.iter().any(|e| e.from.starts_with("prompt:")));

        assert!(!g.truncated);
        assert_eq!(g.omitted_prompts, 0);

        // A third budget, peer to the other two: room for one node of each
        // population, and each counter reports only its own drops.
        let g1 = session_graph(&store, "s1", 1).unwrap().unwrap();
        let ids1: Vec<&str> = g1.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids1, vec!["session", "prompt:p1", "msg:u1", "tool:tu1"]);
        assert!(g1.truncated);
        assert_eq!(g1.omitted_prompts, 1);
        assert_eq!(g1.omitted_responses, 0);
        assert_eq!(g1.omitted_tool_calls, 0);
    }

    #[test]
    fn session_graph_labels_calls_and_promotes_skills() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/home/me/work/widget","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"cargo test"}},{"type":"tool_use","id":"tu2","name":"Read","input":{"file_path":"/home/me/work/widget/src/core/cc.rs"}},{"type":"tool_use","id":"tu3","name":"Skill","input":{"skill":"inaros-swe:refine","args":"583"}},{"type":"tool_use","id":"tu4","name":"AskUserQuestion","input":{"questions":[]}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let g = session_graph(&store, "s1", GRAPH_NODE_LIMIT)
            .unwrap()
            .unwrap();
        let node = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap();

        // A plain tool keeps its tool name and carries what it acted on.
        assert_eq!(node("tool:tu1").kind, CcGraphNodeKind::Tool);
        assert_eq!(node("tool:tu1").name, "Bash");
        assert_eq!(node("tool:tu1").target.as_deref(), Some("cargo test"));
        // A file tool stores the FULL path; shortening to a basename is the
        // frontend's job (`shortTarget`), so the payload stays unambiguous.
        assert_eq!(
            node("tool:tu2").target.as_deref(),
            Some("/home/me/work/widget/src/core/cc.rs")
        );
        // A Skill call is promoted: own kind, skill name as the node name,
        // and no redundant target.
        assert_eq!(node("tool:tu3").kind, CcGraphNodeKind::Skill);
        assert_eq!(node("tool:tu3").name, "inaros-swe:refine");
        assert_eq!(node("tool:tu3").target, None);
        // A tool with no target-bearing key renders as it always did.
        assert_eq!(node("tool:tu4").kind, CcGraphNodeKind::Tool);
        assert_eq!(node("tool:tu4").name, "AskUserQuestion");
        assert_eq!(node("tool:tu4").target, None);
        // Non-tool kinds never carry one.
        assert_eq!(node("session").kind, CcGraphNodeKind::Session);
        assert_eq!(node("session").target, None);
    }

    #[test]
    fn session_graph_emits_response_nodes_as_ordered_flat_siblings() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-proj");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                // Prose + two tool calls in ONE message: all three nodes share
                // the message's ts, which is the tie the ordering must break.
                r#"{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"text","text":"Reading the file."},{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/a"}},{"type":"tool_use","id":"tu2","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                // Prose only, later.
                r#"{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"text","text":"Done."}],"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
                // Tool-use only: no prose, so no response node.
                r#"{"type":"assistant","uuid":"u3","sessionId":"s1","timestamp":"2026-06-15T01:00:02.000Z","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu3","name":"Bash","input":{"command":"pwd"}}],"usage":{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let db = tmp.path().join("mesa.db");
        let mut store = Store::open(&db).unwrap();
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let g = session_graph(&store, "s1", GRAPH_NODE_LIMIT)
            .unwrap()
            .unwrap();
        let ids: Vec<&str> = g.nodes.iter().map(|n| n.id.as_str()).collect();
        // Root first, then oldest-first — and at the equal ts of message u1 the
        // response comes before the two tool nodes it issued.
        assert_eq!(
            ids,
            vec![
                "session", "msg:u1", "tool:tu1", "tool:tu2", "msg:u2", "tool:tu3",
            ]
        );

        let r = g.nodes.iter().find(|n| n.id == "msg:u1").unwrap();
        assert_eq!(r.kind, CcGraphNodeKind::Response);
        assert_eq!(r.name, "Response");
        assert_eq!(r.target.as_deref(), Some("Reading the file."));
        assert_eq!(r.model.as_deref(), Some("claude-opus-4-8"));
        // The issuing message's own usage — the same numbers its sibling tool
        // nodes carry, so it must declare itself non-summable.
        assert!(!r.tokens_are_rollup);
        assert_eq!(r.total_tokens, 30);
        assert_eq!(r.total_tokens, node_total(&g, "tool:tu1"));
        // A prose-free message contributes no response node.
        assert!(!ids.contains(&"msg:u3"));

        // Flat sibling: same parent as the message's tool nodes, and never
        // their parent.
        let parent = |to: &str| {
            g.edges
                .iter()
                .find(|e| e.to == to)
                .map(|e| e.from.as_str())
                .unwrap()
        };
        assert_eq!(parent("msg:u1"), "session");
        assert_eq!(parent("tool:tu1"), "session");
        assert_eq!(parent("tool:tu2"), "session");
        assert!(!g.edges.iter().any(|e| e.from == "msg:u1"));

        assert!(!g.truncated);
        assert_eq!(g.omitted_responses, 0);

        // The response budget is the tool budget's peer, not its tenant: with
        // room for one node of each population, each counter reports only its
        // own drops.
        let g1 = session_graph(&store, "s1", 1).unwrap().unwrap();
        let ids1: Vec<&str> = g1.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids1, vec!["session", "msg:u1", "tool:tu1"]);
        assert!(g1.truncated);
        assert_eq!(g1.omitted_responses, 1);
        assert_eq!(g1.omitted_tool_calls, 2);
    }

    fn node_total(g: &CcSessionGraph, id: &str) -> i64 {
        g.nodes.iter().find(|n| n.id == id).unwrap().total_tokens
    }

    /// A session bigger than the graph's node cap: 700 Bash calls (main +
    /// subagent), a `Skill` call, and one message per thread. Ingested straight
    /// into the store so the fixture stays a few lines rather than 700 of JSON.
    pub(crate) fn seed_big_session(store: &mut Store) {
        let mut tool_calls: Vec<CcToolCallRow> = Vec::new();
        for i in 0..700 {
            tool_calls.push(CcToolCallRow {
                tool_use_id: format!("tu{i}"),
                message_uuid: "u1".into(),
                session_id: "big".into(),
                // Every 10th call is the subagent's, so `subagent_calls` is a
                // real subset rather than 0 or everything.
                agent_id: if i % 10 == 0 { Some("a1".into()) } else { None },
                name: "Bash".into(),
                caller: None,
                // Spread over the whole span so the buckets are not one spike.
                ts: 1000 + i,
                target: Some(format!("echo {i}")),
            });
        }
        tool_calls.push(CcToolCallRow {
            tool_use_id: "tu-skill".into(),
            message_uuid: "u1".into(),
            session_id: "big".into(),
            agent_id: None,
            name: "Skill".into(),
            caller: None,
            ts: 1200,
            target: Some("inaros-swe:refine".into()),
        });
        let msg = |uuid: &str, agent: Option<&str>, ts: i64, out: i64| CcMessageRow {
            message_id: None,
            cost_micro_usd: None,
            uuid: uuid.into(),
            session_id: "big".into(),
            agent_id: agent.map(str::to_string),
            ts,
            model: "claude-opus-4-8".into(),
            input_tokens: 100,
            output_tokens: out,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cache_creation_1h_tokens: None,
            skill: None,
            agent: None,
            preview: None,
        };
        store
            .cc_ingest_file(
                "/t/big.jsonl",
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: "big".into(),
                        cwd: Some("/home/me/work/widget".into()),
                        git_branch: Some("main".into()),
                        entrypoint: Some("cli".into()),
                        used_subagent: true,
                        start_ts: Some(1000),
                        end_ts: Some(1699),
                        main_agent: None,
                    }],
                    agent_runs: vec![CcAgentRunUpsert {
                        session_id: "big".into(),
                        agent_id: "a1".into(),
                        agent: Some("Explore".into()),
                        skill: None,
                        tool_use_id: Some("tu0".into()),
                        description: Some("look around".into()),
                        spawn_depth: Some(1),
                        parent_agent_id: None,
                    }],
                    messages: vec![msg("u1", None, 1000, 200), msg("u2", Some("a1"), 1400, 20)],
                    tool_calls,
                    tool_errors: Vec::new(),
                    prompts: Vec::new(),
                    node_files: Vec::new(),
                },
            )
            .unwrap();
    }

    /// Two sessions' worth of subagent runs for the scorecard. `t0` is
    /// 2026-09-01 00:00 UTC. Runs: `a1` Explore (two lines of one response +
    /// a second response, tool call 100s after the start), `a2` Explore on a
    /// different model a day later, `a3` Explore with a model tie, `a4` with
    /// no agent name.
    fn seed_scorecard(store: &mut Store) -> i64 {
        let t0 = parse_ts("2026-09-01T00:00:00Z").unwrap();
        let msg = |uuid: &str, mid: Option<&str>, run: &str, ts: i64, model: &str| CcMessageRow {
            message_id: mid.map(str::to_string),
            cost_micro_usd: None,
            uuid: uuid.into(),
            session_id: "s".into(),
            agent_id: Some(run.into()),
            ts,
            model: model.into(),
            input_tokens: 1000,
            output_tokens: 500,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cache_creation_1h_tokens: None,
            skill: None,
            agent: None,
            preview: None,
        };
        let run = |id: &str, agent: Option<&str>| CcAgentRunUpsert {
            session_id: "s".into(),
            agent_id: id.into(),
            agent: agent.map(str::to_string),
            skill: None,
            tool_use_id: None,
            description: None,
            spawn_depth: Some(1),
            parent_agent_id: None,
        };
        let day = 86_400;
        store
            .cc_ingest_file(
                "/t/s.jsonl",
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: "s".into(),
                        cwd: None,
                        git_branch: None,
                        entrypoint: None,
                        used_subagent: true,
                        start_ts: Some(t0),
                        end_ts: Some(t0 + 3 * day),
                        main_agent: None,
                    }],
                    agent_runs: vec![
                        run("a1", Some("Explore")),
                        run("a2", Some("Explore")),
                        run("a3", Some("Explore")),
                        run("a4", None),
                    ],
                    messages: vec![
                        // a1: one response on two lines + one more → 2 turns.
                        msg("u1", Some("m1"), "a1", t0 + 10, "claude-haiku-4-5"),
                        msg("u2", Some("m1"), "a1", t0 + 11, "claude-haiku-4-5"),
                        msg("u3", Some("m2"), "a1", t0 + 40, "claude-haiku-4-5"),
                        // a2: a day later, another model.
                        msg("u4", Some("m3"), "a2", t0 + day, "claude-sonnet-4-6"),
                        // a3: one turn each on two models → tie → lower name.
                        msg("u5", Some("m4"), "a3", t0 + 2 * day, "claude-sonnet-4-6"),
                        msg("u6", Some("m5"), "a3", t0 + 2 * day + 4, "claude-haiku-4-5"),
                        msg("u7", Some("m6"), "a4", t0 + 5, "claude-haiku-4-5"),
                    ],
                    tool_calls: vec![CcToolCallRow {
                        tool_use_id: "tu1".into(),
                        message_uuid: "u3".into(),
                        session_id: "s".into(),
                        agent_id: Some("a1".into()),
                        name: "Bash".into(),
                        caller: None,
                        ts: t0 + 110,
                        target: None,
                    }],
                    tool_errors: Vec::new(),
                    prompts: Vec::new(),
                    node_files: Vec::new(),
                },
            )
            .unwrap();
        t0
    }

    #[test]
    fn agent_setting_line_sets_main_agent_only_on_sessions_with_lines() {
        let bytes = concat!(
            r#"{"type":"agent-setting","agentSetting":"supervisor","sessionId":"s1"}"#,
            "\n",
            r#"{"type":"user","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z"}"#,
            "\n",
            r#"{"type":"agent-setting","agentSetting":"ghost","sessionId":"s2"}"#,
            "\n",
        );
        let (batch, _) = parse_batch(bytes.as_bytes());
        assert_eq!(batch.sessions.len(), 1);
        assert_eq!(batch.sessions[0].main_agent.as_deref(), Some("supervisor"));
    }

    #[test]
    fn scorecard_dedupes_picks_model_and_measures_wall_time() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        seed_scorecard(&mut store);

        let sc = scorecard(&store, None, None, None).unwrap();
        // a4 has no agent name → not a run. a1 + a3 are haiku, a2 is sonnet.
        assert_eq!(sc.rows.len(), 2);
        let haiku = &sc.rows[0];
        assert_eq!(
            (haiku.agent.as_str(), haiku.model.as_str()),
            ("Explore", "claude-haiku-4-5")
        );
        assert_eq!(haiku.runs, 2);
        // a1 = 2 deduped turns (m1 once), a3 = 2 turns on a tie → haiku (lower name).
        assert_eq!(haiku.turns_per_run, 2.0);
        assert_eq!(haiku.tokens_per_run, 3000.0);
        // wall: a1 spans t0+10 .. tool call t0+110 = 100s; a3 = 4s.
        assert_eq!(haiku.wall_secs_per_run, 52.0);
        assert_eq!(haiku.wall_secs_median, 52.0);
        assert!(haiku.total_cost > 0.0);
        assert!((haiku.cost_per_run * 2.0 - haiku.total_cost).abs() < 1e-12);
        assert_eq!(haiku.first_run, "2026-09-01 00:00:10");
        assert_eq!(sc.rows[1].model, "claude-sonnet-4-6");
        assert_eq!(sc.rows[1].runs, 1);
    }

    #[test]
    fn router_joins_each_decision_to_its_session_and_task_outcome() {
        use crate::core::store::TaskPatch;
        use crate::core::types::{Priority, Status};
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("naru.db")).unwrap();
        let p = store.create_project("p", None, None, None, None).unwrap();
        let mk = |s: &mut Store, d: &str| {
            s.create_task(p.id, d, Priority::Medium, &[], None, None, None, None)
                .unwrap()
                .id
        };
        let a = mk(&mut store, "routed task a");
        let b = mk(&mut store, "routed task b, spawn failed");
        let follow = mk(
            &mut store,
            &format!("Fix the gap\n\nFollow-up to naru task {a}."),
        );
        let _cites = mk(
            &mut store,
            &format!("Unrelated\n\nBackground: see task {a}."),
        );
        let set = |store: &mut Store, status| {
            store
                .update_task(
                    a,
                    &TaskPatch {
                        description: None,
                        status: Some(status),
                        priority: None,
                        tags: None,
                        parent_id: None,
                        acceptance: None,
                        artifact: None,
                        result: None,
                        sort_order: None,
                        append: false,
                    },
                )
                .unwrap();
        };
        // Bounced once, landed, reopened, landed again. The events are stamped
        // "now", so the timeline is anchored on it: they fall inside the first
        // attempt (t0+3 .. t0+1000) and after its session ended (t0+123).
        for s in [
            Status::InProgress,
            Status::Todo,
            Status::InProgress,
            Status::Done,
            Status::Todo,
            Status::Done,
        ] {
            set(&mut store, s);
        }
        let t0 = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            - 600;
        let ingest = |store: &mut Store, sess: &str, start: i64, prompt: &str| {
            store
                .cc_ingest_file(
                    &format!("/t/{sess}.jsonl"),
                    &CcFileCursor {
                        mtime: 1,
                        size: 1,
                        byte_offset: 1,
                    },
                    &CcFileBatch {
                        sessions: vec![CcSessionUpsert {
                            session_id: sess.into(),
                            cwd: None,
                            git_branch: None,
                            entrypoint: None,
                            used_subagent: false,
                            start_ts: Some(start),
                            end_ts: Some(start + 120),
                            main_agent: None,
                        }],
                        agent_runs: Vec::new(),
                        messages: vec![CcMessageRow {
                            message_id: Some(format!("m-{sess}")),
                            cost_micro_usd: None,
                            uuid: format!("u-{sess}"),
                            session_id: sess.into(),
                            agent_id: None,
                            ts: start + 120,
                            model: "claude-sonnet-4-6".into(),
                            input_tokens: 1000,
                            output_tokens: 500,
                            cache_read_tokens: 0,
                            cache_creation_tokens: 0,
                            cache_creation_1h_tokens: None,
                            skill: None,
                            agent: None,
                            preview: None,
                        }],
                        tool_calls: Vec::new(),
                        tool_errors: Vec::new(),
                        prompts: vec![CcPromptRow {
                            uuid: format!("p-{sess}"),
                            session_id: sess.into(),
                            ts: start,
                            preview: prompt.into(),
                        }],
                        node_files: Vec::new(),
                    },
                )
                .unwrap();
        };
        let prompt = format!("/execute-naru-task {a}");
        ingest(&mut store, "sa1", t0 + 3, &prompt);
        ingest(&mut store, "sa2", t0 + 1003, &prompt);
        // A later hand-started session on the same task is not routed.
        ingest(&mut store, "sa-manual", t0 + 5000, &prompt);
        let at = |d: i64| fmt_store_ts(t0 + d);
        let lines = vec![
            json!({"kind":"decision","time":at(0),"task_id":a,"project_id":p.id,"model":"sonnet","reason":"Task: one file","source":"haiku","latency_ms":2100}),
            json!({"kind":"decision","time":at(1),"task_id":b,"project_id":p.id,"model":"fable","reason":"Task: large","source":"haiku","latency_ms":3000,"costly":true,"experiment":false,"rubric_model":"fable"}),
            json!({"kind":"outcome","time":at(2),"task_id":b,"outcome":"failed","status":"todo","detail":"spawn failed"}),
            // A subagent spawn's decision (naru task 2684) is not a task pick: no row.
            json!({"kind":"subagent","time":at(3),"session_id":"sa1","subagent_type":"verifier","model":"sonnet","reason":"Role verifier: the role table","source":"rule","latency_ms":0}),
            json!({"kind":"outcome","time":at(500),"task_id":a,"outcome":"bounced","status":"todo","detail":"session sa1 ended"}),
            json!({"kind":"decision","time":at(1000),"task_id":a,"project_id":p.id,"model":"sonnet","reason":"Task: one file","source":"reused","latency_ms":0}),
            json!({"kind":"outcome","time":at(1500),"task_id":a,"outcome":"done","status":"done","detail":"session sa2 ended"}),
            json!("not an object"),
        ];
        let r = router(&store, &lines, None, None, None).unwrap();
        assert_eq!((r.decisions, r.joined), (3, 2));
        let (a1, b1, a2) = (&r.rows[0], &r.rows[1], &r.rows[2]);

        assert_eq!(a1.session_id.as_deref(), Some("sa1"));
        assert_eq!((a1.attempt, a1.outcome.as_deref()), (1, Some("bounced")));
        let detail = session_detail(&store, "sa1").unwrap().unwrap();
        assert_eq!(a1.est_cost_usd, Some(detail.est_cost_usd));
        assert_eq!(a1.duration_minutes, Some(detail.duration_minutes));
        assert_eq!(a1.total_tokens, Some(1500));
        assert_eq!(a1.models_used, Some(vec!["claude-sonnet-4-6".to_string()]));
        assert_eq!(a1.task_done, Some(true));
        assert_eq!(a1.task_requeued, Some(true));
        assert_eq!(a1.requeues, Some(1));
        assert_eq!(a1.landed_first_try, Some(false));
        assert_eq!(a1.reopened, Some(true));
        assert_eq!(a1.follow_up_tasks, Some(vec![follow]));
        assert_eq!(
            (a1.review_rounds, a1.verifier_verdict.clone()),
            (None, None)
        );

        // No session: decision and outcome only, session fields null.
        assert_eq!((b1.task_id, b1.costly), (b, true));
        assert_eq!(
            (b1.experiment, b1.rubric_model.as_deref()),
            (Some(false), Some("fable"))
        );
        assert_eq!((a1.experiment, a1.rubric_model.clone()), (None, None));
        assert_eq!(b1.outcome.as_deref(), Some("failed"));
        assert!(b1.session_id.is_none() && b1.est_cost_usd.is_none() && b1.requeues.is_none());

        // The re-dispatch joins its own session, not the manual one.
        assert_eq!(a2.session_id.as_deref(), Some("sa2"));
        assert_eq!((a2.attempt, a2.source.as_deref()), (2, Some("reused")));
        assert_eq!(a2.outcome.as_deref(), Some("done"));
        // The first attempt's bounce is not this attempt's requeue.
        assert_eq!(a2.requeues, Some(0));
        assert_eq!(a2.landed_first_try, Some(false));

        // `since` bounds the decision time and does not shift the join.
        let since = format!("{}Z", at(900).replace(' ', "T"));
        let r = router(&store, &lines, Some(&since), None, None).unwrap();
        assert_eq!((r.decisions, r.joined), (1, 1));
        assert_eq!(r.rows[0].session_id.as_deref(), Some("sa2"));
        assert!(
            router(
                &store,
                &lines,
                Some("2026-09-01T00:00:00+01:00"),
                None,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn router_labels_escalations_and_keys_attempts_on_the_logged_attempt() {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("naru.db")).unwrap();
        let at = |d: i64| fmt_store_ts(1_700_000_000 + d);
        let dec = |d: i64, task: i64, model: &str, source: &str, attempt: u64, exp: bool| {
            json!({"kind":"decision","time":at(d),"task_id":task,"project_id":1,"model":model,
                "reason":"r","source":source,"attempt":attempt,"experiment":exp,"rubric_model":"opus"})
        };
        let lines = vec![
            // Task 1: a rubric pick that bounces, then an escalation and its relay.
            dec(0, 1, "sonnet", "haiku", 1, false),
            json!({"kind":"outcome","time":at(10),"task_id":1,"outcome":"bounced"}),
            dec(20, 1, "opus", "escalation", 2, false),
            dec(30, 1, "opus", "reused", 2, false),
            // Task 1's retries are spent: parked, no session.
            json!({"kind":"parked","time":at(40),"task_id":1,"model":"opus","attempt":2,"reason":"r"}),
            // Task 2: an experiment, its relay, then the escalation back to the pick.
            dec(50, 2, "sonnet", "haiku", 1, true),
            dec(60, 2, "sonnet", "reused", 1, true),
            json!({"kind":"outcome","time":at(70),"task_id":2,"outcome":"failed"}),
            dec(80, 2, "opus", "escalation", 2, false),
        ];
        let r = router(&store, &lines, None, None, None).unwrap();
        assert_eq!((r.decisions, r.escalations, r.parked), (6, 2, 1));
        let got: Vec<_> = r
            .rows
            .iter()
            .map(|r| (r.task_id, r.attempt, r.escalated, r.after_experiment))
            .collect();
        assert_eq!(
            got,
            vec![
                (1, 1, false, false),
                (1, 2, true, false),
                (1, 2, true, false),
                (2, 1, false, false),
                // The relay keeps its attempt: one experiment attempt, not two.
                (2, 1, false, false),
                (2, 2, true, true),
            ]
        );
        // The experiment attempt's outcome lands on its relay row.
        assert_eq!(r.rows[4].outcome.as_deref(), Some("failed"));
        // `since` bounds the parked count too.
        let since = format!("{}Z", at(45).replace(' ', "T"));
        let r = router(&store, &lines, Some(&since), None, None).unwrap();
        assert_eq!((r.decisions, r.escalations, r.parked), (3, 1, 0));
    }

    #[test]
    fn router_labels_hinted_rows_and_their_relays_but_not_their_escalations() {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("naru.db")).unwrap();
        let at = |d: i64| fmt_store_ts(1_700_000_000 + d);
        let dec = |d: i64, task: i64, model: &str, source: &str, attempt: u64| {
            json!({"kind":"decision","time":at(d),"task_id":task,"project_id":1,"model":model,
                "reason":"r","source":source,"attempt":attempt,"experiment":false})
        };
        let lines = vec![
            dec(0, 1, "sonnet", "hint", 1),
            dec(10, 1, "sonnet", "reused", 1),
            json!({"kind":"outcome","time":at(20),"task_id":1,"outcome":"bounced"}),
            dec(30, 1, "opus", "escalation", 2),
            dec(40, 2, "sonnet", "haiku", 1),
            dec(50, 2, "sonnet", "reused", 1),
        ];
        let r = router(&store, &lines, None, None, None).unwrap();
        let got: Vec<_> = r
            .rows
            .iter()
            .map(|r| (r.task_id, r.hinted, r.escalated))
            .collect();
        assert_eq!(
            got,
            vec![
                (1, true, false),
                (1, true, false),
                (1, false, true),
                (2, false, false),
                (2, false, false)
            ]
        );
    }

    #[test]
    fn router_limit_keeps_the_newest_rows_and_counts_the_whole_window() {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("naru.db")).unwrap();
        let at = |d: i64| fmt_store_ts(1_700_000_000 + d);
        let dec = |d: i64, task: i64, source: &str| {
            json!({"kind":"decision","time":at(d),"task_id":task,"project_id":1,"model":"sonnet",
                "reason":"r","source":source,"attempt":1})
        };
        let lines = vec![
            dec(0, 1, "escalation"),
            dec(10, 2, "haiku"),
            dec(20, 3, "haiku"),
            dec(30, 4, "haiku"),
        ];
        let all = router(&store, &lines, None, None, None).unwrap();
        let r = router(&store, &lines, None, None, Some(2)).unwrap();
        let tasks: Vec<_> = r.rows.iter().map(|r| r.task_id).collect();
        assert_eq!(tasks, vec![3, 4]);
        // Totals count the whole window, before the limit.
        assert_eq!((r.decisions, r.escalations), (4, 1));
        assert_eq!((all.decisions, all.escalations), (4, 1));
        // No limit (or one past the row count) leaves the report unchanged.
        let full = serde_json::to_string(&all).unwrap();
        assert_eq!(all.rows.len(), 4);
        assert_eq!(
            serde_json::to_string(&router(&store, &lines, None, None, Some(9)).unwrap()).unwrap(),
            full
        );
    }

    #[test]
    fn scorecard_counts_task_outcomes_of_linked_runs_only() {
        use crate::core::store::TaskPatch;
        use crate::core::types::{Priority, Status};
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let t0 = seed_scorecard(&mut store);
        let p = store.create_project("p", None, None, None, None).unwrap();
        let task = store
            .create_task(p.id, "t", Priority::Medium, &[], None, None, None, None)
            .unwrap();
        let set = |store: &mut Store, status| {
            store
                .update_task(
                    task.id,
                    &TaskPatch {
                        description: None,
                        status: Some(status),
                        priority: None,
                        tags: None,
                        parent_id: None,
                        acceptance: None,
                        artifact: None,
                        result: None,
                        sort_order: None,
                        append: false,
                    },
                )
                .unwrap();
        };
        // In progress, sent back to todo, then done: requeued AND done.
        set(&mut store, Status::InProgress);
        set(&mut store, Status::Todo);
        set(&mut store, Status::Done);
        let ingest = |store: &mut Store, sess: &str, run: Option<&str>, prompt: &str| {
            store
                .cc_ingest_file(
                    &format!("/t/{sess}.jsonl"),
                    &CcFileCursor {
                        mtime: 1,
                        size: 1,
                        byte_offset: 1,
                    },
                    &CcFileBatch {
                        sessions: vec![CcSessionUpsert {
                            session_id: sess.into(),
                            cwd: None,
                            git_branch: None,
                            entrypoint: None,
                            used_subagent: true,
                            start_ts: Some(t0),
                            end_ts: Some(t0 + 100),
                            main_agent: None,
                        }],
                        agent_runs: run
                            .map(|id| CcAgentRunUpsert {
                                session_id: sess.into(),
                                agent_id: id.into(),
                                agent: Some("Explore".into()),
                                skill: None,
                                tool_use_id: None,
                                description: None,
                                spawn_depth: Some(1),
                                parent_agent_id: None,
                            })
                            .into_iter()
                            .collect(),
                        messages: run
                            .map(|id| CcMessageRow {
                                message_id: Some(format!("m-{id}")),
                                cost_micro_usd: None,
                                uuid: format!("u-{id}"),
                                session_id: sess.into(),
                                agent_id: Some(id.into()),
                                ts: t0 + 5,
                                model: "claude-haiku-4-5".into(),
                                input_tokens: 1,
                                output_tokens: 1,
                                cache_read_tokens: 0,
                                cache_creation_tokens: 0,
                                cache_creation_1h_tokens: None,
                                skill: None,
                                agent: None,
                                preview: None,
                            })
                            .into_iter()
                            .collect(),
                        tool_calls: Vec::new(),
                        tool_errors: Vec::new(),
                        prompts: vec![CcPromptRow {
                            uuid: format!("p-{sess}"),
                            session_id: sess.into(),
                            ts: t0,
                            preview: prompt.into(),
                        }],
                        node_files: Vec::new(),
                    },
                )
                .unwrap();
        };
        // "s" (a1, a2, a3) executes the task; "s2" has one unlinked run.
        ingest(
            &mut store,
            "s",
            None,
            &format!("Execte this task: {}", task.id),
        );
        ingest(&mut store, "s2", Some("b1"), "just poke around");

        let sc = scorecard(&store, None, None, None).unwrap();
        let haiku = sc
            .rows
            .iter()
            .find(|r| r.model == "claude-haiku-4-5")
            .unwrap();
        let sonnet = sc
            .rows
            .iter()
            .find(|r| r.model == "claude-sonnet-4-6")
            .unwrap();
        // haiku: a1, a3 (linked) + b1 (unlinked, in runs only).
        assert_eq!(haiku.runs, 3);
        assert_eq!(
            (haiku.task_runs, haiku.task_done, haiku.task_requeued),
            (2, 2, 2)
        );
        assert_eq!(
            (sonnet.task_runs, sonnet.task_done, sonnet.task_requeued),
            (1, 1, 1)
        );
        // The run filters narrow these counts too: only a2 starts on 09-02.
        let sc = scorecard(&store, Some("2026-09-02"), Some("2026-09-03"), None).unwrap();
        assert_eq!(sc.rows.len(), 1);
        assert_eq!(sc.rows[0].task_runs, 1);
    }

    #[test]
    fn scorecard_since_until_bound_the_run_start() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        seed_scorecard(&mut store);

        // since is inclusive: a2 starts exactly at 2026-09-02 00:00:00.
        let sc = scorecard(&store, Some("2026-09-02"), None, None).unwrap();
        assert_eq!(sc.rows.iter().map(|r| r.runs).sum::<i64>(), 2);
        // until is exclusive: a2 is out, a1 is in.
        let sc = scorecard(&store, None, Some("2026-09-02"), None).unwrap();
        assert_eq!(sc.rows.len(), 1);
        assert_eq!(sc.rows[0].runs, 1);
        assert_eq!(sc.until.as_deref(), Some("2026-09-02"));
        // A full timestamp works.
        let sc = scorecard(
            &store,
            Some("2026-09-01T00:00:11Z"),
            Some("2026-09-01 12:00:00"),
            None,
        )
        .unwrap();
        assert!(sc.rows.is_empty());
        // The agent filter.
        assert!(
            scorecard(&store, None, None, Some("Nope"))
                .unwrap()
                .rows
                .is_empty()
        );
        for bad in ["yesterday", "2026-13-01", "2026-09-31", "2026-9-1"] {
            assert!(
                matches!(
                    scorecard(&store, Some(bad), None, None),
                    Err(Error::Validation(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn scorecard_bounds_reject_non_utc_offsets() {
        for ok in ["2026-09-01T00:00:00Z", "2026-09-01 00:00:00", "2026-09-01"] {
            assert!(parse_scorecard_bound("since", ok).is_ok(), "{ok}");
        }
        for bad in [
            "2026-09-01T00:00:00+02:00",
            "2026-09-01T00:00:00-05:00",
            "2026-09-01T00:00:00+0000",
        ] {
            assert!(
                matches!(
                    parse_scorecard_bound("since", bad),
                    Err(Error::Validation(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn frontmatter_model_effort_reads_top_level_keys_and_strips_comments() {
        let fm = |b: &str| frontmatter_model_effort(b).unwrap();
        // Nested keys are not the definition's own.
        assert_eq!(
            fm("---\nname: a\nmeta:\n  model: haiku\n  effort: low\nmodel: opus\n---\n"),
            (Some("opus".into()), None)
        );
        // A trailing comment is not part of the value.
        assert_eq!(
            fm("---\nmodel: opus # the big one\neffort: \"high\" # why\n---\n"),
            (Some("opus".into()), Some("high".into()))
        );
        // A `#` inside a value (no space before it) survives.
        assert_eq!(fm("---\nmodel: a#b\n---\n").0, Some("a#b".into()));
    }

    #[test]
    fn scorecard_first_version_without_model_or_effort_is_no_marker() {
        use super::super::store::LibraryPatch;
        use super::super::types::{LibraryKind, LibraryScope};
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let item = store
            .create_library_item(
                LibraryKind::Agent,
                LibraryScope::User,
                None,
                "plain",
                "---\nname: plain\n---\nbody\n",
                None,
                false,
            )
            .unwrap();
        assert!(
            scorecard(&store, None, None, None)
                .unwrap()
                .model_changes
                .is_empty()
        );
        store
            .update_library_item(
                item.id.unwrap(),
                LibraryPatch {
                    body: Some("---\nname: plain\nmodel: opus\n---\nbody\n".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let ch = scorecard(&store, None, None, None).unwrap().model_changes;
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].from_model, None);
        assert_eq!(ch[0].to_model.as_deref(), Some("opus"));
    }

    #[test]
    fn scorecard_marks_model_and_effort_changes_between_versions() {
        use super::super::store::LibraryPatch;
        use super::super::types::{LibraryKind, LibraryScope};
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let item = store
            .create_library_item(
                LibraryKind::Agent,
                LibraryScope::User,
                None,
                "implementer",
                "---\nname: implementer\nmodel: opus\n---\nbody\n",
                None,
                false,
            )
            .unwrap();
        let id = item.id.unwrap();
        for body in [
            // Same keys, different prose: no marker.
            "---\nname: implementer\nmodel: opus\n---\nbody two\n",
            "---\nname: implementer\nmodel: \"sonnet\"\neffort: high\n---\nbody two\n",
            // No frontmatter: skipped, and does not reset the previous state.
            "just prose\n",
            "---\nname: implementer\nmodel: sonnet\neffort: high\n---\nx\n",
            "---\nname: implementer\nmodel: sonnet\neffort: low\n---\nx\n",
        ] {
            store
                .update_library_item(
                    id,
                    LibraryPatch {
                        body: Some(body.into()),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let ch = scorecard(&store, None, None, None).unwrap().model_changes;
        let got: Vec<_> = ch
            .iter()
            .map(|c| {
                (
                    c.from_model.as_deref(),
                    c.to_model.as_deref(),
                    c.from_effort.as_deref(),
                    c.to_effort.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (None, Some("opus"), None, None),
                (Some("opus"), Some("sonnet"), None, Some("high")),
                (Some("sonnet"), Some("sonnet"), Some("high"), Some("low")),
            ]
        );
        assert!(ch.iter().all(|c| c.agent == "implementer"));
        assert!(
            scorecard(&store, None, None, Some("other"))
                .unwrap()
                .model_changes
                .is_empty()
        );
    }

    #[test]
    fn session_detail_counts_every_row_past_the_graph_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        seed_big_session(&mut store);

        let d = session_detail(&store, "big").unwrap().unwrap();
        // Exact, not a prefix: the graph would keep at most GRAPH_NODE_LIMIT
        // tool nodes, which is the whole reason this is its own read.
        assert!(d.tool_calls > GRAPH_NODE_LIMIT as i64);
        assert_eq!(d.tool_calls, 701);
        let bash = d.tools.iter().find(|t| t.name == "Bash").unwrap();
        assert_eq!(bash.calls, 700);
        assert_eq!(bash.subagent_calls, 70);
        // Tools are keyed on the name alone — 700 distinct targets, one row.
        assert_eq!(d.tools.len(), 2);
        // `Skill` is promoted to the skill it ran, as in the call tree.
        assert_eq!(d.skills.len(), 1);
        assert_eq!(d.skills[0].name, "inaros-swe:refine");
        assert_eq!(d.skills[0].calls, 1);

        // Main vs subagent split: main 100+200, subagent 100+20 — and the
        // whole-session rollup is their sum.
        assert_eq!(d.main.agent_id, None);
        assert_eq!(d.main.total_tokens, 300);
        assert_eq!(d.main.tool_calls, 631);
        assert_eq!(d.agents.len(), 1);
        assert_eq!(d.agents[0].agent_id.as_deref(), Some("a1"));
        assert_eq!(d.agents[0].agent.as_deref(), Some("Explore"));
        assert_eq!(d.agents[0].description.as_deref(), Some("look around"));
        assert_eq!(d.agents[0].spawn_depth, Some(1));
        assert_eq!(d.agents[0].total_tokens, 120);
        assert_eq!(d.agents[0].tool_calls, 70);
        assert_eq!(d.total_tokens, 420);
        assert_eq!(d.messages, 2);
        assert_eq!(d.agent_runs, 1);
        assert!((d.est_cost_usd - (d.main.est_cost_usd + d.agents[0].est_cost_usd)).abs() < 1e-9);
        assert_eq!(d.project.as_deref(), Some("widget"));

        // The activity series is a partition of the session: every message and
        // every tool call lands in exactly one bucket, none dropped.
        assert_eq!(d.activity.len(), ACTIVITY_BUCKETS);
        assert_eq!(
            d.activity.iter().map(|b| b.messages).sum::<i64>(),
            d.messages
        );
        assert_eq!(
            d.activity.iter().map(|b| b.tool_calls).sum::<i64>(),
            d.tool_calls
        );
        assert_eq!(
            d.activity.iter().map(|b| b.total_tokens).sum::<i64>(),
            d.total_tokens
        );
        assert_eq!(d.activity.iter().map(|b| b.output_tokens).sum::<i64>(), 220);
        // The last event sits exactly on `end_ts` and belongs to the last
        // bucket, not to a 61st one.
        assert!(d.activity.last().unwrap().tool_calls > 0);

        // The active/waiting split. Both threads tick at least every 10s
        // across the whole span, so neither ever waits THREAD_IDLE_GAP_SECS:
        // one interval each, spanning exactly that thread's own start..end.
        assert_eq!(d.main.active.len(), 1);
        assert_eq!(d.main.active[0].start, d.main.start.clone().unwrap());
        assert_eq!(d.main.active[0].end, d.main.end.clone().unwrap());
        assert_eq!(d.agents[0].active.len(), 1);
        assert_eq!(
            d.agents[0].active[0].start,
            d.agents[0].start.clone().unwrap()
        );
        assert_eq!(d.agents[0].active[0].end, d.agents[0].end.clone().unwrap());

        // A session that was never ingested is None, not an empty detail.
        assert!(session_detail(&store, "nope").unwrap().is_none());
    }

    #[test]
    fn session_detail_collapses_to_one_bucket_without_a_span() {
        // No usable span (start == end): one bucket holding everything, rather
        // than 60 buckets 59 of which are a lie.
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        store
            .cc_ingest_file(
                "/t/flat.jsonl",
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: "flat".into(),
                        cwd: None,
                        git_branch: None,
                        entrypoint: None,
                        used_subagent: false,
                        start_ts: Some(500),
                        end_ts: Some(500),
                        main_agent: None,
                    }],
                    messages: vec![CcMessageRow {
                        uuid: "m1".into(),
                        message_id: None,
                        cost_micro_usd: None,
                        session_id: "flat".into(),
                        agent_id: None,
                        ts: 500,
                        model: "claude-opus-4-8".into(),
                        input_tokens: 1,
                        output_tokens: 2,
                        cache_read_tokens: 0,
                        cache_creation_tokens: 0,
                        cache_creation_1h_tokens: None,
                        skill: None,
                        agent: None,
                        preview: None,
                    }],
                    ..Default::default()
                },
            )
            .unwrap();

        let d = session_detail(&store, "flat").unwrap().unwrap();
        assert_eq!(d.activity.len(), 1);
        assert_eq!(d.activity[0].messages, 1);
        assert_eq!(d.activity[0].total_tokens, 3);
        assert_eq!(d.duration_minutes, 0.0);
        // No tool calls and no subagents: quiet empties, never an error.
        assert!(d.tools.is_empty() && d.skills.is_empty() && d.agents.is_empty());
        assert_eq!(d.main.messages, 1);
        assert_eq!(d.models.len(), 1);
        // One event is one instant-long active interval — the honest answer,
        // not an empty vec that would read as "this thread never ran".
        assert_eq!(d.main.active.len(), 1);
        assert_eq!(d.main.active[0].start, d.main.active[0].end);
        assert_eq!(d.main.active[0].start, d.main.start.clone().unwrap());
    }

    #[test]
    fn session_detail_splits_a_thread_at_a_long_gap() {
        // The main thread works, falls quiet past THREAD_IDLE_GAP_SECS while a
        // subagent runs, then works again: two active stretches with the wait
        // between them, rather than one bar covering the whole span.
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let msg = |uuid: &str, agent: Option<&str>, ts: i64| CcMessageRow {
            uuid: uuid.into(),
            message_id: None,
            cost_micro_usd: None,
            session_id: "gappy".into(),
            agent_id: agent.map(str::to_string),
            ts,
            model: "claude-opus-4-8".into(),
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cache_creation_1h_tokens: None,
            skill: None,
            agent: None,
            preview: None,
        };
        store
            .cc_ingest_file(
                "/t/gappy.jsonl",
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: "gappy".into(),
                        cwd: None,
                        git_branch: None,
                        entrypoint: None,
                        used_subagent: true,
                        start_ts: Some(0),
                        end_ts: Some(700),
                        main_agent: None,
                    }],
                    messages: vec![
                        // Main: 0, 30 (a 30s gap — still working), then a 570s
                        // wait, then 600 and 700 (a 100s gap — a second wait).
                        msg("m1", None, 0),
                        msg("m2", None, 30),
                        msg("m3", None, 600),
                        msg("m4", None, 700),
                        // The subagent that ran through main's first wait.
                        msg("m5", Some("a1"), 100),
                        msg("m6", Some("a1"), 500),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();

        let d = session_detail(&store, "gappy").unwrap().unwrap();
        let spans: Vec<(String, String)> = d
            .main
            .active
            .iter()
            .map(|i| (i.start.clone(), i.end.clone()))
            .collect();
        assert_eq!(
            spans,
            vec![
                (fmt_ts(0), fmt_ts(30)),
                (fmt_ts(600), fmt_ts(600)),
                (fmt_ts(700), fmt_ts(700)),
            ]
        );
        // The subagent's own two events are 400s apart, so it waits too — the
        // split is per thread, never derived from anybody else's span.
        assert_eq!(d.agents[0].active.len(), 2);
    }

    #[test]
    fn session_graph_leaves_a_pre_migration_skill_call_alone() {
        // A row ingested before migration 22 has `target IS NULL`. The skill
        // promotion keys on the target (that IS the name), so such a row must
        // stay a plain `tool` node rather than become a `skill` node labelled
        // "Skill" — the graph degrades to its old picture instead of lying.
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        store
            .cc_ingest_file(
                "/t/a.jsonl",
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: "s".into(),
                        cwd: None,
                        git_branch: None,
                        entrypoint: None,
                        used_subagent: false,
                        start_ts: Some(10),
                        end_ts: Some(20),
                        main_agent: None,
                    }],
                    tool_calls: vec![CcToolCallRow {
                        tool_use_id: "tu1".into(),
                        message_uuid: "u1".into(),
                        session_id: "s".into(),
                        agent_id: None,
                        name: "Skill".into(),
                        caller: None,
                        ts: 10,
                        target: None, // the pre-migration state
                    }],
                    ..Default::default()
                },
            )
            .unwrap();

        let g = session_graph(&store, "s", GRAPH_NODE_LIMIT)
            .unwrap()
            .unwrap();
        let n = g.nodes.iter().find(|n| n.id == "tool:tu1").unwrap();
        assert_eq!(n.kind, CcGraphNodeKind::Tool);
        assert_eq!(n.name, "Skill");
        assert_eq!(n.target, None);
    }

    // ---- node_text: the one read that leaves the db (task 803) ----

    /// A body far past `TARGET_MAX_CHARS`, so "uncapped" is provable rather
    /// than merely plausible: an assertion against a short string would pass
    /// whether or not the cap was applied.
    fn long_body(tag: &str) -> String {
        format!("{tag} {}", "x".repeat(400))
    }

    /// A projects tree with one session: a human turn, an assistant turn that
    /// emits prose *and* a Bash call, the `Task` call that spawns a subagent,
    /// a `Skill` call, and the subagent's own transcript (+ its sidecar, which
    /// is what links the run back to its spawning tool call).
    ///
    /// Returns `(tempdir, projects_root, store)` — the tempdir must outlive
    /// the store, and the caller keeps `MESA_CC_PROJECTS_DIR` pointed at the
    /// root for as long as it wants reads to resolve.
    fn seed_transcripts() -> (tempfile::TempDir, PathBuf, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let proj = root.join("-demo");
        fs::create_dir_all(proj.join("s1").join("subagents")).unwrap();

        let prompt = long_body("please");
        let prose = long_body("here is the answer");
        let command = long_body("echo");
        let task_prompt = long_body("go and look at");
        let sub_prose = long_body("subagent says");

        write_jsonl(
            &proj,
            "s1.jsonl",
            &[
                &format!(
                    r#"{{"type":"user","uuid":"u0","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/w","origin":{{"type":"human"}},"message":{{"role":"user","content":[{{"type":"text","text":{}}}]}}}}"#,
                    serde_json::to_string(&prompt).unwrap()
                ),
                &format!(
                    r#"{{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:01:00.000Z","cwd":"/w","message":{{"model":"claude-opus-4-8","content":[{{"type":"text","text":{}}},{{"type":"tool_use","id":"tu1","name":"Bash","input":{{"command":{},"description":"list"}}}}],"usage":{{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#,
                    serde_json::to_string(&prose).unwrap(),
                    serde_json::to_string(&command).unwrap()
                ),
                &format!(
                    r#"{{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:02:00.000Z","cwd":"/w","message":{{"model":"claude-opus-4-8","content":[{{"type":"tool_use","id":"tu2","name":"Task","input":{{"description":"look around","prompt":{}}}}}],"usage":{{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#,
                    serde_json::to_string(&task_prompt).unwrap()
                ),
                r#"{"type":"assistant","uuid":"u3","sessionId":"s1","timestamp":"2026-06-15T01:03:00.000Z","cwd":"/w","message":{"model":"claude-opus-4-8","content":[{"type":"tool_use","id":"tu3","name":"Skill","input":{"skill":"inaros-swe:refine","args":"803"}}],"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        write_jsonl(
            &proj.join("s1").join("subagents"),
            "agent-a1.jsonl",
            &[&format!(
                r#"{{"type":"assistant","uuid":"u5","sessionId":"s1","agentId":"a1","isSidechain":true,"timestamp":"2026-06-15T01:04:00.000Z","cwd":"/w","attributionAgent":"Explore","message":{{"model":"claude-opus-4-8","content":[{{"type":"text","text":{}}}],"usage":{{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#,
                serde_json::to_string(&sub_prose).unwrap()
            )],
        );
        fs::write(
            proj.join("s1").join("subagents").join("agent-a1.meta.json"),
            r#"{"toolUseId":"tu2","description":"look around","spawnDepth":1}"#,
        )
        .unwrap();

        // SAFETY: every caller holds ENV_LOCK for this window.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", &root);
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        sync(&mut store, false).unwrap();
        (tmp, root, store)
    }

    /// The pointer table, which is what makes any of this one file read: the
    /// main thread points at the session transcript and the subagent at its
    /// own — *not* both at whichever file the walker happened to reach last.
    /// A subagent's lines carry the parent's `sessionId`, so deriving the pair
    /// from the session upsert rather than from the line would get exactly
    /// this wrong.
    #[test]
    fn ingest_points_each_thread_at_its_own_transcript() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_tmp, _root, store) = seed_transcripts();

        let main = store.cc_node_file("s1", "").unwrap().unwrap();
        assert!(main.ends_with("-demo/s1.jsonl"), "{main}");
        let sub = store.cc_node_file("s1", "a1").unwrap().unwrap();
        assert!(sub.ends_with("subagents/agent-a1.jsonl"), "{sub}");
    }

    #[test]
    fn node_text_returns_the_uncapped_body_for_every_kind() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_tmp, _root, store) = seed_transcripts();

        // A human turn: the whole prompt, not the 200-char preview.
        let p = node_text(&store, "s1", "prompt:u0").unwrap();
        assert_eq!(p.kind, CcGraphNodeKind::Prompt);
        assert_eq!(p.format, CcNodeTextFormat::Text);
        assert_eq!(p.text, long_body("please"));
        assert!(p.text.chars().count() > TARGET_MAX_CHARS);

        // Assistant prose, likewise uncapped and with no trailing ellipsis.
        let m = node_text(&store, "s1", "msg:u1").unwrap();
        assert_eq!(m.kind, CcGraphNodeKind::Response);
        assert_eq!(m.format, CcNodeTextFormat::Text);
        assert_eq!(m.text, long_body("here is the answer"));
        assert!(!m.text.ends_with('…'));
        assert_eq!(m.model.as_deref(), Some("claude-opus-4-8"));

        // A tool call: the WHOLE input as pretty JSON, including the bulk
        // keys `TARGET_KEYS` deliberately never lifts.
        let t = node_text(&store, "s1", "tool:tu1").unwrap();
        assert_eq!(t.kind, CcGraphNodeKind::Tool);
        assert_eq!(t.name, "Bash");
        assert_eq!(t.format, CcNodeTextFormat::Json);
        let parsed: serde_json::Value = serde_json::from_str(&t.text).unwrap();
        assert_eq!(parsed["command"], serde_json::json!(long_body("echo")));
        assert_eq!(parsed["description"], serde_json::json!("list"));
        assert!(t.text.contains('\n'), "pretty-printed, not compact");

        // A `Skill` call keeps the graph's promotion: its own kind, named for
        // the skill rather than the word "Skill".
        let s = node_text(&store, "s1", "tool:tu3").unwrap();
        assert_eq!(s.kind, CcGraphNodeKind::Skill);
        assert_eq!(s.name, "inaros-swe:refine");
        assert_eq!(s.format, CcNodeTextFormat::Json);

        // A subagent's body is the `Task` call that spawned it — the whole
        // prompt it was handed, which lives in the PARENT's transcript.
        let a = node_text(&store, "s1", "agent:a1").unwrap();
        assert_eq!(a.kind, CcGraphNodeKind::Agent);
        assert_eq!(a.name, "Explore");
        assert_eq!(a.format, CcNodeTextFormat::Json);
        let parsed: serde_json::Value = serde_json::from_str(&a.text).unwrap();
        assert_eq!(
            parsed["prompt"],
            serde_json::json!(long_body("go and look at"))
        );

        // A message inside the subagent's own transcript resolves through the
        // subagent's pointer, not the session's.
        let sub = node_text(&store, "s1", "msg:u5").unwrap();
        assert_eq!(sub.text, long_body("subagent says"));
    }

    /// The three failure modes are deliberately distinct codes, and the CLI
    /// and the API both key off them.
    #[test]
    fn node_text_separates_validation_not_found_and_unavailable() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, root, store) = seed_transcripts();

        // The session node is a thread, not a turn: nothing to show, which is
        // a different answer from "no such node".
        assert!(matches!(
            node_text(&store, "s1", "session"),
            Err(Error::Validation(_))
        ));
        // A prefix this graph never mints, and a bare id with no prefix.
        assert!(matches!(
            node_text(&store, "s1", "file:/etc/passwd"),
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            node_text(&store, "s1", "u1"),
            Err(Error::Validation(_))
        ));
        // Parses, but nothing backs it.
        assert!(matches!(
            node_text(&store, "s1", "msg:nope"),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            node_text(&store, "s1", "tool:nope"),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            node_text(&store, "s1", "agent:nope"),
            Err(Error::NotFound(_))
        ));
        // A node id cannot be used to read across sessions.
        assert!(matches!(
            node_text(&store, "other", "msg:u1"),
            Err(Error::NotFound(_))
        ));

        // The row survives, the transcript does not: `unavailable`, the code
        // scoped to "depends on something outside mesa". Both files go, so
        // the main-thread fallback cannot rescue it either.
        fs::remove_file(root.join("-demo").join("s1.jsonl")).unwrap();
        fs::remove_file(
            root.join("-demo")
                .join("s1")
                .join("subagents")
                .join("agent-a1.jsonl"),
        )
        .unwrap();
        assert!(matches!(
            node_text(&store, "s1", "msg:u1"),
            Err(Error::Unavailable(_))
        ));
        drop(tmp);
    }

    /// The path guard. A stored path is a cursor-era observation, not a
    /// capability: once `projects_dir()` moves, yesterday's path is outside
    /// the tree mesa is willing to open, and is refused rather than read.
    #[test]
    fn node_text_refuses_a_path_outside_the_projects_dir() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (tmp, _root, store) = seed_transcripts();

        // Same db, same rows, different transcript root — the stored paths
        // now escape it.
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe { std::env::set_var("MESA_CC_PROJECTS_DIR", &elsewhere) };
        let refused = node_text(&store, "s1", "msg:u1");
        // SAFETY: same window, same lock.
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        assert!(
            matches!(refused, Err(Error::Validation(_))),
            "a path outside the transcript root must be refused, not read"
        );
    }

    // ---- session chat (task 814) ----

    /// One transcript, exercising every classification the chat read makes:
    /// a human turn, an assistant turn carrying prose *and* two calls, one
    /// injected `user` line that must not read as an assistant turn, one
    /// `tool_result` carrier, and a sidechain line from a subagent.
    const CHAT_LINES: &str = concat!(
        r#"{"type":"user","uuid":"p1","sessionId":"s","timestamp":"2026-08-01T10:00:00.000Z","origin":{"type":"human"},"message":{"role":"user","content":"ship it"}}"#,
        "\n",
        r#"{"type":"user","uuid":"m1","sessionId":"s","timestamp":"2026-08-01T10:00:01.000Z","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"an injected skill body"}]}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"a1","sessionId":"s","timestamp":"2026-08-01T10:00:02.000Z","message":{"id":"msg_1","model":"claude-opus-5","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"On it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}},{"type":"tool_use","id":"t2","name":"advisor","input":{}}]}}"#,
        "\n",
        r#"{"type":"user","uuid":"r1","sessionId":"s","timestamp":"2026-08-01T10:00:03.000Z","toolUseResult":{"stdout":"ok"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"sa1","isSidechain":true,"agentId":"g1","sessionId":"s","timestamp":"2026-08-01T10:00:04.000Z","message":{"model":"claude-opus-5","content":[{"type":"text","text":"subagent prose"}]}}"#,
        "\n",
        "not json at all\n",
    );

    #[test]
    fn chat_turns_classify_a_transcript() {
        let turns = chat_turns(CHAT_LINES, true);
        let shape: Vec<(CcChatTurnKind, &str)> =
            turns.iter().map(|t| (t.kind, t.id.as_str())).collect();
        assert_eq!(
            shape,
            vec![
                (CcChatTurnKind::Prompt, "p1"),
                (CcChatTurnKind::Response, "a1"),
                (CcChatTurnKind::Tool, "t1"),
                (CcChatTurnKind::Tool, "t2"),
            ],
            "an injected `user` line, a tool_result carrier, a sidechain line \
             and an unparseable line all produce no turn — and one assistant \
             line emits its prose BEFORE its own calls"
        );

        assert_eq!(turns[0].text, "ship it");
        assert_eq!(turns[0].model, None, "a human turn has no model");

        // The response body is the prose only: `thinking` is excluded exactly
        // as it is from a stored preview.
        assert_eq!(turns[1].text, "On it.");
        assert_eq!(turns[1].model.as_deref(), Some("claude-opus-5"));
        assert_eq!(turns[1].ts.as_deref(), Some("2026-08-01T10:00:02.000Z"));

        // A tool turn carries the tool's name and the bounded target; a call
        // whose input has no summarizable key still appears, with none.
        assert_eq!(turns[2].name.as_deref(), Some("Bash"));
        assert_eq!(turns[2].text, "cargo test");
        assert_eq!(turns[3].name.as_deref(), Some("advisor"));
        assert_eq!(turns[3].text, "");
    }

    /// A subagent's own transcript: every line carries `isSidechain`, and the
    /// opening `user` line is the parent's task prompt rather than typing.
    const SUBAGENT_LINES: &str = concat!(
        r#"{"type":"user","uuid":"sp1","isSidechain":true,"sessionId":"s","agentId":"g1","timestamp":"2026-08-01T10:00:00.000Z","message":{"role":"user","content":"go and look"}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"sa1","isSidechain":true,"sessionId":"s","agentId":"g1","timestamp":"2026-08-01T10:00:01.000Z","message":{"model":"claude-haiku-4-5","content":[{"type":"text","text":"looking"},{"type":"tool_use","id":"st1","name":"Read","input":{"file_path":"/x/y.rs"}}]}}"#,
        "\n",
        r#"{"type":"user","uuid":"sm1","isSidechain":true,"sessionId":"s","timestamp":"2026-08-01T10:00:02.000Z","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"an injected skill body"}]}}"#,
        "\n",
        r#"{"type":"user","uuid":"sr1","isSidechain":true,"sessionId":"s","timestamp":"2026-08-01T10:00:03.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"st1","content":"ok"}]}}"#,
        "\n",
    );

    #[test]
    fn a_subagent_transcript_keeps_its_sidechain_lines() {
        // The regression `subagent_chat` exists to avoid (mesa task 1278):
        // every line of a subagent's own transcript is a sidechain line, so
        // the session reader's filter renders one as a silent run.
        let kept = chat_turns(SUBAGENT_LINES, false);
        assert_eq!(
            kept.iter()
                .map(|t| (t.kind, t.id.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (CcChatTurnKind::Prompt, "sp1"),
                (CcChatTurnKind::Response, "sa1"),
                (CcChatTurnKind::Tool, "st1"),
            ],
            "with the filter off a subagent's whole transcript is a conversation \
             — the opening PROMPT included, which is the task its parent handed \
             it and the only line saying what the run was for"
        );
        assert_eq!(kept[0].text, "go and look");
        // The session reader is unchanged: none of it is its conversation.
        assert!(chat_turns(SUBAGENT_LINES, true).is_empty());
    }

    #[test]
    fn chat_bodies_are_uncapped_but_a_tool_target_is_not() {
        let long = "x".repeat(TARGET_MAX_CHARS * 3);
        let line = format!(
            r#"{{"type":"assistant","uuid":"a1","sessionId":"s","timestamp":"2026-08-01T10:00:00.000Z","message":{{"model":"m","content":[{{"type":"text","text":"{long}"}},{{"type":"tool_use","id":"t1","name":"Bash","input":{{"command":"{long}"}}}}]}}}}"#
        );
        let turns = chat_turns(&line, true);
        assert_eq!(
            turns[0].text.chars().count(),
            TARGET_MAX_CHARS * 3,
            "prose is the product here: no cap, no sanitizing"
        );
        assert_eq!(
            turns[1].text.chars().count(),
            TARGET_MAX_CHARS + 1,
            "a tool target stays the same bounded summary the call tree shows              — 200 chars plus the ellipsis marking the cut"
        );
    }

    /// One `AskUserQuestion` call, as Claude Code writes it: two questions,
    /// the second `multiSelect`, an unbounded `preview` on one option and an
    /// option with no label at all.
    fn ask_line(id: &str) -> String {
        format!(
            r#"{{"type":"assistant","uuid":"a-{id}","sessionId":"s","timestamp":"2026-08-01T10:00:05.000Z","message":{{"model":"m","content":[{{"type":"tool_use","id":"{id}","name":"AskUserQuestion","input":{{"questions":[{{"question":"Redis or in-memory?","header":"Cache","multiSelect":false,"options":[{{"label":"Redis","description":"shared","preview":"a very long preview"}},{{"label":"In memory","description":""}},{{"description":"no label"}}]}},{{"question":"Which suites?","header":"Tests","multiSelect":true,"options":[{{"label":"unit"}},{{"label":"e2e"}}]}}]}}}}]}}}}"#
        )
    }

    #[test]
    fn pending_ask_reads_the_question_a_session_is_waiting_on() {
        let ask = pending_ask(&ask_line("q1")).expect("an unanswered ask is pending");
        assert_eq!(ask.id, "q1", "the tool_use_id is what a client answers by");
        assert_eq!(ask.questions.len(), 2);

        let first = &ask.questions[0];
        assert_eq!(first.question, "Redis or in-memory?");
        assert_eq!(first.header, "Cache");
        assert!(!first.multi_select);
        assert_eq!(
            first
                .options
                .iter()
                .map(|o| (o.label.as_str(), o.description.as_str()))
                .collect::<Vec<_>>(),
            vec![("Redis", "shared"), ("In memory", "")],
            "options keep their order, an absent description is empty, and an \
             option with no label is dropped rather than rendered blank"
        );
        assert!(
            ask.questions[1].multi_select,
            "multiSelect rides along — a chooser that takes several answers is \
             not answered the way one that takes one is"
        );
    }

    #[test]
    fn pending_ask_is_none_once_the_question_is_answered() {
        let answered = format!(
            "{}\n{}",
            ask_line("q1"),
            r#"{"type":"user","uuid":"r9","sessionId":"s","timestamp":"2026-08-01T10:00:06.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"q1","content":"answered"}]}}"#
        );
        assert_eq!(
            pending_ask(&answered),
            None,
            "a call with a result is history, not something to click"
        );
        assert_eq!(
            pending_ask(CHAT_LINES),
            None,
            "a session that never asked is not waiting on an answer"
        );
    }

    #[test]
    fn pending_ask_takes_the_newest_unanswered_question() {
        let two = format!("{}\n{}", ask_line("q1"), ask_line("q2"));
        assert_eq!(
            pending_ask(&two).map(|a| a.id),
            Some("q2".to_string()),
            "a session asks one thing at a time: the last one is the open one"
        );
        let sidechain = ask_line("q3").replace(
            r#""type":"assistant""#,
            r#""type":"assistant","isSidechain":true"#,
        );
        assert_eq!(
            pending_ask(&sidechain),
            None,
            "a subagent's question belongs to its own transcript, the same \
             main-thread-only rule the turns follow"
        );
    }

    #[test]
    fn session_chat_refuses_an_id_that_is_not_a_session_id() {
        // The id is used to BUILD a path, so it is validated before any
        // filesystem access — no transcript root needs to exist for this.
        for bogus in ["../../etc/passwd", "a/b", "", "sess id", "s.jsonl"] {
            assert!(
                matches!(session_chat(bogus, 10), Err(Error::Validation(_))),
                "{bogus:?} must be refused as a session id"
            );
        }
    }

    #[test]
    fn session_chat_reads_a_transcript_and_keeps_the_newest_turns() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let proj = root.join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("sess-1.jsonl"), CHAT_LINES).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe { std::env::set_var("MESA_CC_PROJECTS_DIR", &root) };
        let all = session_chat("sess-1", 100);
        let tail = session_chat("sess-1", 2);
        let missing = session_chat("sess-2", 100);
        // SAFETY: same window, same lock.
        unsafe { std::env::remove_var("MESA_CC_PROJECTS_DIR") };

        let all = all.unwrap();
        assert_eq!(all.session_id, "sess-1");
        assert_eq!(all.turns.len(), 4);
        assert!(!all.truncated);

        let tail = tail.unwrap();
        assert_eq!(
            tail.turns.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["t1", "t2"],
            "the limit keeps the NEWEST turns — a chat window is read at its end"
        );
        assert!(tail.truncated);

        assert!(
            matches!(missing, Err(Error::Unavailable(_))),
            "a session with no transcript on disk is unavailable, not not_found"
        );
    }

    /// Writes one transcript under a throwaway root and returns what
    /// `session_chat` makes of it — the tail-window tests below control the
    /// exact byte layout, so they need the file verbatim.
    fn chat_of_file(body: &str) -> Result<CcSessionChat> {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let proj = root.join("-big-project");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("sess-big.jsonl"), body).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe { std::env::set_var("MESA_CC_PROJECTS_DIR", &root) };
        let out = session_chat("sess-big", 100);
        // SAFETY: same window, same lock.
        unsafe { std::env::remove_var("MESA_CC_PROJECTS_DIR") };
        out
    }

    /// One assistant line saying `text`, padded to exactly `len` bytes when
    /// that is possible — the padding rides inside the prose so the line stays
    /// valid JSON and the turn stays identifiable by `uuid`.
    fn assistant_line(uuid: &str, text: &str, len: Option<usize>) -> String {
        let line = |body: &str| {
            format!(
                r#"{{"type":"assistant","uuid":"{uuid}","sessionId":"s","timestamp":"2026-08-01T10:00:00.000Z","message":{{"model":"m","content":[{{"type":"text","text":"{body}"}}]}}}}"#
            )
        };
        match len {
            None => line(text),
            Some(want) => {
                let base = line(text).len();
                assert!(want >= base, "cannot pad below the line's own length");
                line(&format!("{text}{}", "y".repeat(want - base)))
            }
        }
    }

    #[test]
    fn a_single_line_larger_than_the_tail_window_does_not_blank_the_chat() {
        // A multi-megabyte transcript line is ordinary — the real corpus holds
        // a 2.59 MB one (a large tool result). If the window lands entirely
        // inside one, a naive tail read finds no complete line at all and the
        // pane renders "this session has not said anything yet" for a session
        // that is talking perfectly well.
        let body = format!(
            "{}\n{}\n",
            assistant_line("a1", "still here", None),
            assistant_line("huge", "big", Some(CHAT_TAIL_BYTES as usize + 4096)),
        );
        let chat = chat_of_file(&body).unwrap();
        assert_eq!(
            chat.turns.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a1", "huge"],
            "the window must widen past an oversized line rather than answer nothing"
        );
    }

    #[test]
    fn a_window_boundary_on_a_line_start_keeps_that_whole_line() {
        // Lay the file out so `len - CHAT_TAIL_BYTES` falls EXACTLY on `keep`'s
        // first byte: nothing there is partial, so nothing may be dropped.
        // Without the one-byte lookbehind the first newline the buffer finds is
        // `keep`'s own terminator, and a complete turn is silently discarded —
        // and because `last` is still there the read looks successful.
        let last = assistant_line("last", "the newest turn", None);
        let keep_len = CHAT_TAIL_BYTES as usize - (last.len() + 1) - 1;
        let keep = assistant_line("keep", "on the boundary", Some(keep_len));
        let head = format!("{}\n", assistant_line("old", "before the window", None));
        let body = format!("{head}{keep}\n{last}\n");
        assert_eq!(
            body.len() as u64 - CHAT_TAIL_BYTES,
            head.len() as u64,
            "the fixture must put the boundary exactly on `keep`'s first byte"
        );

        let chat = chat_of_file(&body).unwrap();
        assert_eq!(
            chat.turns.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["keep", "last"],
            "a line wholly inside the window is not a partial line and must survive"
        );
        assert!(chat.truncated, "`old` really was dropped, so say so");
    }

    // ---- session pulse (task 869) ----

    /// One transcript ending the way a working session's does: prose, then a
    /// tool call that carries usage but no prose. Also holds an *older*
    /// assistant turn, an injected `user` line whose content is text blocks,
    /// and a sidechain line — none of which may become the pulse.
    const PULSE_LINES: &str = concat!(
        r#"{"type":"assistant","uuid":"a1","sessionId":"s","timestamp":"2026-08-01T10:00:00.000Z","message":{"id":"m1","model":"claude-opus-5","content":[{"type":"text","text":"an earlier reply"}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":30,"cache_creation_input_tokens":40}}}"#,
        "\n",
        r#"{"type":"user","uuid":"i1","sessionId":"s","timestamp":"2026-08-01T10:00:01.000Z","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"an injected skill body"}]}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"sa1","isSidechain":true,"agentId":"g1","sessionId":"s","timestamp":"2026-08-01T10:00:02.000Z","message":{"model":"claude-opus-5","content":[{"type":"text","text":"subagent prose"}],"usage":{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":1,"cache_creation_input_tokens":1}}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"a2","sessionId":"s","timestamp":"2026-08-01T10:00:03.000Z","message":{"id":"m2","model":"claude-opus-5","content":[{"type":"text","text":"the newest reply"}],"usage":{"input_tokens":100,"output_tokens":9000,"cache_read_input_tokens":200,"cache_creation_input_tokens":300}}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"a3","sessionId":"s","timestamp":"2026-08-01T10:00:04.000Z","message":{"id":"m3","model":"claude-opus-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}],"usage":{"input_tokens":1000,"output_tokens":5,"cache_read_input_tokens":2000,"cache_creation_input_tokens":3000}}}"#,
        "\n",
        "not json at all\n",
    );

    #[test]
    fn pulse_takes_the_newest_prose_and_the_newest_context_independently() {
        let pulse = pulse_from_text(PULSE_LINES);
        assert_eq!(
            pulse.last_response.as_deref(),
            Some("the newest reply"),
            "the newest assistant prose wins over an earlier one — and the \
             newest line of all is a tool call, which has no prose to offer"
        );
        assert_eq!(
            pulse.context_tokens,
            Some(1000 + 2000 + 3000),
            "context is the newest message's input + cache_read + \
             cache_creation — never output, never a sum across messages"
        );
    }

    /// The model a card shows is the one the session is running on **now**
    /// (mesa task 1291) — the newest assistant message that names one, never
    /// a list of every model the conversation has used.
    #[test]
    fn pulse_takes_the_model_from_the_newest_message_that_names_one() {
        assert_eq!(
            pulse_from_text(PULSE_LINES).model.as_deref(),
            Some("claude-opus-5")
        );
        // A session that switched models mid-conversation reports the model
        // it switched *to*, and a newer line naming none (an API error, a
        // shape mesa has not seen) leaves the last known one standing rather
        // than blanking the pill.
        let switched = concat!(
            r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"text","text":"before"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"model":"claude-sonnet-5","content":[{"type":"text","text":"after"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"no model named"}]}}"#,
            "\n",
        );
        assert_eq!(
            pulse_from_text(switched).model.as_deref(),
            Some("claude-sonnet-5")
        );
        // The subagent reader answers the same question off its own lines.
        assert_eq!(
            subagent_from_text(PULSE_LINES).model.as_deref(),
            Some("claude-opus-5")
        );
    }

    #[test]
    fn pulse_ignores_a_synthesized_user_line_and_a_subagent() {
        // Claude Code writes its own injections (a skill body, hook output, a
        // caveat banner) as `user` lines whose content is an array of `text`
        // blocks — exactly the shape assistant prose has.
        let injected = r#"{"type":"user","uuid":"i1","sessionId":"s","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"an injected skill body"}],"usage":{"input_tokens":7,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#;
        let sidechain = r#"{"type":"assistant","uuid":"sa1","isSidechain":true,"sessionId":"s","message":{"model":"m","content":[{"type":"text","text":"subagent prose"}],"usage":{"input_tokens":9,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#;
        assert_eq!(
            pulse_from_text(&format!("{injected}\n{sidechain}\n")),
            SessionPulse::default(),
            "neither an injected user line nor a subagent is this session \
             speaking"
        );
    }

    /// The subagent reader (mesa task 1277) is [`pulse_from_text`]'s mirror
    /// image on exactly one point: every line in a `subagents/agent-*.jsonl`
    /// is a sidechain line, so the filter that makes the session pulse right
    /// would make this one silent.
    #[test]
    fn subagent_pulse_reads_sidechain_lines_and_falls_back_to_the_tool_name() {
        let pulse = subagent_from_text(PULSE_LINES);
        assert_eq!(
            pulse.detail.as_deref(),
            Some("Bash"),
            "the newest assistant line is a tool call with no prose, so what \
             it last did is the tool it called"
        );
        assert_eq!(pulse.context_tokens, Some(1000 + 2000 + 3000));

        // Prose on the newest line wins over its tool blocks.
        let both = r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"reading the store"},{"type":"tool_use","id":"t1","name":"Read","input":{}}]}}"#;
        assert_eq!(
            subagent_from_text(both).detail.as_deref(),
            Some("reading the store")
        );
        // A transcript with nothing but the prompt in it says nothing, rather
        // than reporting an empty string or zero tokens.
        let prompt = r#"{"type":"user","message":{"role":"user","content":"go"}}"#;
        assert_eq!(subagent_from_text(prompt), SubagentPulse::default());
        assert_eq!(subagent_from_text("not json\n"), SubagentPulse::default());
    }

    /// [`subagent_pulse`] fails open the way [`session_pulse`] does: a file
    /// that is not there is an all-`None` pulse, never an error.
    #[test]
    fn subagent_pulse_on_a_missing_file_is_silent() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            subagent_pulse(&dir.path().join("agent-nope.jsonl")),
            SubagentPulse::default()
        );
    }

    /// Mesa task 1484: the pulse lifts what a tool call says it is *for* —
    /// a `Bash` description, an `Agent` description (else its prompt), a
    /// `TodoWrite`'s in-progress `activeForm` — and the `Bash` calls not yet
    /// answered by a `tool_result`.
    const DOING_LINES: &str = concat!(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"TodoWrite","input":{"todos":[{"content":"Fix it","status":"completed","activeForm":"Fixing it"},{"content":"Add tests","status":"in_progress","activeForm":"Adding tests"}]}}]}}"#,
        "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test\n--all","description":"Run the unit tests"}}]}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]}}"#,
        "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"npx vitest run","description":"Running frontend tests"}},{"type":"tool_use","id":"t4","name":"Agent","input":{"prompt":"Review the diff","subagent_type":"x"}},{"type":"tool_use","id":"t5","name":"Bash","input":{"command":"sleep 5"}}]}}"#,
        "\n",
    );

    #[test]
    fn pulse_captures_what_a_tool_call_is_for() {
        let pulse = pulse_from_text(DOING_LINES);
        assert_eq!(pulse.todo_active.as_deref(), Some("Adding tests"));
        // The newest description, and an `Agent` call with no description
        // falls back to its prompt.
        assert_eq!(pulse.tool_doing.as_deref(), Some("Review the diff"));
    }

    fn tool_line(ts: &str, id: &str, input: &str, side: bool) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","isSidechain":{side},"message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{input}}}]}}}}"#
        )
    }

    #[test]
    fn pulse_activity_since_and_steps_use_description_then_command_head() {
        let long = "set -e\n\ncargo test --all && echo done";
        let l1 = tool_line(
            "2026-09-01T07:00:05.250Z",
            "a",
            &format!(r#"{{"command":{long:?},"description":"Run all tests"}}"#),
            false,
        );
        let l2 = tool_line(
            "2026-09-01T07:00:09Z",
            "b",
            r#"{"command":"\n  make build\nmake more"}"#,
            false,
        );
        let only_first = pulse_from_text(&l1);
        assert_eq!(only_first.tool_doing.as_deref(), Some("Run all tests"));
        assert_eq!(
            only_first.tool_doing_at.as_deref(),
            Some("2026-09-01 07:00:05")
        );
        assert_eq!(
            only_first.recent_steps.last().unwrap().text,
            "Run all tests"
        );
        let both = pulse_from_text(&format!("{l1}\n{l2}"));
        let last = both.recent_steps.last().unwrap();
        assert_eq!(last.text, "make build");
        assert_eq!(last.at.as_deref(), Some("2026-09-01 07:00:09"));
        // The newer call has no description, so the activity stays with the
        // older one that had it.
        assert_eq!(both.tool_doing_at.as_deref(), Some("2026-09-01 07:00:05"));
    }

    #[test]
    fn pulse_keeps_only_the_newest_five_steps_and_skips_sidechains() {
        let mut text = String::new();
        for i in 0..7 {
            let side = i == 6;
            text.push_str(&tool_line(
                &format!("2026-09-01T07:00:0{i}Z"),
                &format!("t{i}"),
                &format!(r#"{{"command":"step {i}"}}"#),
                side,
            ));
            text.push('\n');
        }
        let pulse = pulse_from_text(&text);
        let texts: Vec<&str> = pulse.recent_steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["step 1", "step 2", "step 3", "step 4", "step 5"]);
    }

    #[test]
    fn pulse_lists_bash_calls_still_unanswered_oldest_first() {
        let pulse = pulse_from_text(DOING_LINES);
        assert_eq!(
            pulse.pending_bash,
            vec![
                PendingBash {
                    description: Some("Running frontend tests".into()),
                    command: Some("npx vitest run".into()),
                    at: None,
                },
                PendingBash {
                    description: None,
                    command: Some("sleep 5".into()),
                    at: None,
                },
            ],
            "t2 was answered so it is gone; t3 and t5 are in flight, in dispatch order"
        );
    }

    /// Mesa task 1505: the real shapes of a `run_in_background` launch, its
    /// immediate `tool_result`, and the three ways a completion is written.
    const BG_CALL: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_bg1","name":"Bash","input":{"command":"sleep 1200","description":"Arm alarm","run_in_background":true}}]}}"#;
    const BG_RESULT: &str = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_bg1","type":"tool_result","content":"Command running in background with ID: beme75mvw. Output is being written to: /tmp/x/tasks/beme75mvw.output. You will be notified when it completes.","is_error":false}]},"toolUseResult":{"stdout":"","backgroundTaskId":"beme75mvw"}}"#;
    const BG_NOTIFICATION: &str = "<task-notification>\n<task-id>beme75mvw</task-id>\n<tool-use-id>toolu_bg1</tool-use-id>\n<status>failed</status>\n</task-notification>";

    fn transcript(lines: &[&str]) -> String {
        lines.join("\n") + "\n"
    }

    #[test]
    fn a_background_launch_result_keeps_the_call_pending() {
        let pulse = pulse_from_text(&transcript(&[BG_CALL, BG_RESULT]));
        assert_eq!(pulse.pending_bash.len(), 1);
        assert_eq!(pulse.pending_bash[0].command.as_deref(), Some("sleep 1200"));
        // The subagent reader folds the same way.
        assert_eq!(
            subagent_from_text(&transcript(&[BG_CALL, BG_RESULT]))
                .pending_bash
                .len(),
            1
        );
    }

    #[test]
    fn a_foreground_result_still_removes_the_call() {
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"fg1","name":"Bash","input":{"command":"ls"}}]}}"#;
        let result = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"fg1","type":"tool_result","content":"a\nb"}]}}"#;
        assert!(
            pulse_from_text(&transcript(&[call, result]))
                .pending_bash
                .is_empty()
        );
    }

    #[test]
    fn a_task_notification_in_any_shape_ends_a_background_call() {
        let queue = serde_json::json!({
            "type": "queue-operation", "operation": "enqueue", "content": BG_NOTIFICATION
        })
        .to_string();
        let attachment = serde_json::json!({
            "type": "attachment",
            "attachment": {"type": "queued_command", "prompt": BG_NOTIFICATION}
        })
        .to_string();
        let user_text = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "text", "text": BG_NOTIFICATION}]}
        })
        .to_string();
        let user_string = serde_json::json!({
            "type": "user", "message": {"role": "user", "content": BG_NOTIFICATION}
        })
        .to_string();
        for done in [queue, attachment, user_text, user_string] {
            let text = transcript(&[BG_CALL, BG_RESULT, &done]);
            assert!(pulse_from_text(&text).pending_bash.is_empty(), "{done}");
            assert!(subagent_from_text(&text).pending_bash.is_empty(), "{done}");
        }
        // A notification naming only the task id (no tool-use id) also matches.
        let by_task = serde_json::json!({
            "type": "queue-operation", "operation": "enqueue",
            "content": "<task-notification>\n<task-id>beme75mvw</task-id>\n</task-notification>"
        })
        .to_string();
        assert!(
            pulse_from_text(&transcript(&[BG_CALL, BG_RESULT, &by_task]))
                .pending_bash
                .is_empty()
        );
        // Someone else's notification leaves it alone.
        let other = queue_for("zzz", "toolu_other");
        assert_eq!(
            pulse_from_text(&transcript(&[BG_CALL, BG_RESULT, &other]))
                .pending_bash
                .len(),
            1
        );
    }

    fn queue_for(task: &str, tool: &str) -> String {
        serde_json::json!({
            "type": "queue-operation", "operation": "enqueue",
            "content": format!("<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{tool}</tool-use-id>\n</task-notification>")
        })
        .to_string()
    }

    #[test]
    fn killshell_and_taskstop_end_a_background_call() {
        for (tool, key) in [("TaskStop", "task_id"), ("KillShell", "shell_id")] {
            let stop = serde_json::json!({
                "type": "assistant",
                "message": {"content": [{"type": "tool_use", "id": "k1", "name": tool,
                    "input": {key: "beme75mvw"}}]}
            })
            .to_string();
            assert!(
                pulse_from_text(&transcript(&[BG_CALL, BG_RESULT, &stop]))
                    .pending_bash
                    .is_empty(),
                "{tool}"
            );
        }
    }

    #[test]
    fn a_pending_bash_call_carries_its_dispatch_time() {
        let line = r#"{"type":"assistant","timestamp":"2026-08-01T10:00:04.000Z","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]}}"#;
        let at = pulse_from_text(line).pending_bash[0].at;
        assert_eq!(at, parse_ts("2026-08-01T10:00:04.000Z"));
        assert!(at.is_some());
    }

    #[test]
    fn a_todowrite_with_nothing_in_progress_clears_the_activity() {
        let cleared = format!(
            "{DOING_LINES}{}\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"TodoWrite","input":{"todos":[{"content":"x","status":"completed","activeForm":"Xing"}]}}]}}"#
        );
        assert_eq!(pulse_from_text(&cleared).todo_active, None);
    }

    #[test]
    fn a_subagent_pulse_names_a_tool_call_by_its_description() {
        let described = r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls","description":"List the files"}}]}}"#;
        let pulse = subagent_from_text(described);
        assert_eq!(pulse.detail.as_deref(), Some("List the files"));
        assert_eq!(pulse.pending_bash.len(), 1);
        assert_eq!(pulse.pending_bash[0].command.as_deref(), Some("ls"));
    }

    #[test]
    fn pulse_prose_is_bounded_and_a_usageless_session_has_no_context() {
        let long = "z".repeat(TARGET_MAX_CHARS + 500);
        let line = assistant_line("a1", &long, None);
        let pulse = pulse_from_text(&line);
        let got = pulse.last_response.unwrap();
        assert_eq!(
            got.chars().count(),
            TARGET_MAX_CHARS + 1,
            "model-authored text on a 3-second poll is capped, with the `…` \
             that marks the cut"
        );
        assert!(got.ends_with('…'));
        assert_eq!(
            pulse.context_tokens, None,
            "a line with no usage block leaves the context unknown, not zero"
        );
    }

    #[test]
    fn coalesce_runs_splits_on_the_idle_gap() {
        assert_eq!(coalesce_runs(&[]), vec![]);
        assert_eq!(coalesce_runs(&[5]), vec![(5, 5)]);
        // Unsorted input, a gap of exactly THREAD_IDLE_GAP_SECS closes a run.
        assert_eq!(
            coalesce_runs(&[100, 10, 40, 150]),
            vec![(10, 40), (100, 150)]
        );
    }

    fn watch_line(kind: &str, ts: &str, sidechain: bool, model: Option<&str>) -> String {
        let model = model.map_or(String::new(), |m| format!(r#","model":"{m}""#));
        format!(
            r#"{{"type":"{kind}","timestamp":"{ts}","isSidechain":{sidechain},"message":{{"role":"x"{model}}}}}"#
        )
    }

    #[test]
    fn watch_from_text_skips_sidechain_and_cuts_the_window() {
        let t0 = parse_ts("2026-06-15T01:00:00Z").unwrap();
        let text = [
            watch_line("user", "2026-06-15T01:00:00Z", false, None),
            watch_line("assistant", "2026-06-15T01:10:00Z", false, Some("opus")),
            watch_line("assistant", "2026-06-15T01:10:05Z", true, Some("haiku")),
            watch_line("summary", "2026-06-15T01:11:00Z", false, None),
            "not json".to_string(),
            watch_line("assistant", "2026-06-15T01:10:30Z", false, None),
        ]
        .join("\n");
        let w = watch_from_text(&text, t0 + 300, true, false);
        // The 01:00 event is before the window; the sidechain line is skipped.
        assert_eq!(w.runs, vec![(t0 + 600, t0 + 630)]);
        // last_event_at ignores the window.
        assert_eq!(w.last_event_at, Some(t0 + 630));
        assert_eq!(w.model.as_deref(), Some("opus"));
        assert_eq!(w.history_from, None);
        // A subagent file keeps its sidechain lines.
        let w = watch_from_text(&text, t0 + 300, false, false);
        assert_eq!(w.runs, vec![(t0 + 600, t0 + 630)]);
        assert_eq!(w.model.as_deref(), Some("haiku"));
    }

    #[test]
    fn watch_tool_summary_picks_the_input_and_stays_one_line() {
        let s = |name: &str, v: serde_json::Value| watch_tool_summary(name, Some(&v));
        assert_eq!(
            s(
                "Bash",
                serde_json::json!({"command":"ls\n  -la","description":"d"})
            ),
            "ls -la"
        );
        assert_eq!(
            s("Grep", serde_json::json!({"pattern":"fn x","path":"src"})),
            "fn x"
        );
        assert_eq!(
            s(
                "Agent",
                serde_json::json!({"subagent_type":"recon","description":"find it"})
            ),
            "recon: find it"
        );
        assert_eq!(
            s("Custom", serde_json::json!({"n":1,"other":"first string"})),
            "first string"
        );
        assert_eq!(s("Custom", serde_json::json!({"n":1})), "");
        assert_eq!(watch_tool_summary("Read", None), "");
        let long = "x".repeat(500);
        assert_eq!(
            s("Bash", serde_json::json!({"command":long}))
                .chars()
                .count(),
            TARGET_MAX_CHARS + 1
        );
    }

    #[test]
    fn watch_from_text_pairs_tool_calls_and_skips_agents_and_background() {
        let t0 = parse_ts("2026-06-15T01:00:00Z").unwrap();
        let asst = |ts: &str, blocks: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{ts}","message":{{"content":[{blocks}]}}}}"#
            )
        };
        let user = |ts: &str, id: &str| {
            format!(
                r#"{{"type":"user","timestamp":"{ts}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}}}}"#
            )
        };
        let text = [
            asst("2026-06-15T01:00:00Z", r#"{"type":"tool_use","id":"old","name":"Read","input":{}}"#),
            user("2026-06-15T01:00:01Z", "old"),
            asst(
                "2026-06-15T01:10:00Z",
                r#"{"type":"tool_use","id":"a","name":"Read","input":{"file_path":"/x/y.rs"}},{"type":"tool_use","id":"b","name":"Agent","input":{}},{"type":"tool_use","id":"c","name":"Bash","input":{"run_in_background":true}}"#,
            ),
            user("2026-06-15T01:10:03Z", "a"),
            asst("2026-06-15T01:10:10Z", r#"{"type":"tool_use","id":"d","name":"Grep","input":{}}"#),
            asst("2026-06-15T01:10:20Z", r#"{"type":"tool_use","id":"e","name":"Write","input":{"file_path":"/x/z.rs"}}"#),
            r#"{"type":"user","timestamp":"2026-06-15T01:10:21Z","message":{"content":[{"type":"tool_result","tool_use_id":"e","is_error":true,"content":"denied"}]}}"#.to_string(),
            "not json".to_string(),
        ]
        .join("\n");
        let w = watch_from_text(&text, t0 + 300, true, false);
        assert_eq!(
            w.tools,
            vec![
                (
                    t0 + 600,
                    t0 + 603,
                    "Read".to_string(),
                    "/x/y.rs".to_string(),
                    false
                ),
                (
                    t0 + 610,
                    WATCH_TOOL_OPEN,
                    "Grep".to_string(),
                    String::new(),
                    false
                ),
                // An `is_error` result (a failure or a denial) is flagged.
                (
                    t0 + 620,
                    t0 + 621,
                    "Write".to_string(),
                    "/x/z.rs".to_string(),
                    true
                ),
            ]
        );
        // A bare-string user message and a missing message are harmless.
        let w = watch_from_text(
            r#"{"type":"user","timestamp":"2026-06-15T01:10:00Z","message":{"content":"hi"}}"#,
            0,
            true,
            false,
        );
        assert!(w.tools.is_empty());
    }

    #[test]
    fn watch_from_text_reports_history_from_only_when_truncated() {
        let text = watch_line("user", "2026-06-15T01:00:00Z", false, None);
        let t0 = parse_ts("2026-06-15T01:00:00Z").unwrap();
        assert_eq!(watch_from_text(&text, 0, true, true).history_from, Some(t0));
        assert_eq!(watch_from_text(&text, 0, true, false).history_from, None);
    }

    #[test]
    fn session_pulse_fails_open_on_a_missing_transcript() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let proj = root.join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("sess-1.jsonl"), PULSE_LINES).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe { std::env::set_var("MESA_CC_PROJECTS_DIR", &root) };
        let found = session_pulse("sess-1");
        let missing = session_pulse("sess-2");
        let bogus = session_pulse("../../etc/passwd");
        // SAFETY: same window, same lock.
        unsafe { std::env::remove_var("MESA_CC_PROJECTS_DIR") };

        assert_eq!(found.last_response.as_deref(), Some("the newest reply"));
        assert_eq!(found.context_tokens, Some(6000));
        assert_eq!(
            missing,
            SessionPulse::default(),
            "a session with no transcript on disk is silent, not an error"
        );
        assert_eq!(bogus, SessionPulse::default());
    }

    #[test]
    fn invokes_naru_reads_the_first_word_of_each_segment() {
        for (command, want) in [
            ("naru task list", true),
            ("mesa task list | jq .", true),
            ("cd /repo && naru task show 3", true),
            ("FOO=1 ~/.local/bin/naru inbox add x", true),
            ("echo hi; /usr/local/bin/mesa cc errors", true),
            ("echo naru", false),
            ("git commit -m \"fix; naru thing\"", false),
            ("grep -r 'a|mesa' .", false),
            ("sudo naru task list", true),
            ("time mesa task list", true),
            ("env FOO=1 naru task list", true),
            ("timeout 5 naru task list", true),
            ("nohup naru serve", true),
            ("ls | xargs naru task show", true),
            ("sudo echo naru", false),
            ("git log mesa", false),
            ("cat naru.txt", false),
            ("", false),
        ] {
            assert_eq!(invokes_naru(command), want, "invokes_naru({command:?})");
        }
    }

    #[test]
    fn command_prefix_groups_the_head_of_a_command() {
        // Each case is a rule of `command_prefix`, in the order it applies.
        for (command, want) in [
            ("sed -n '1,20p' src/core/cc.rs", Some("sed")),
            // A chain: the first real command is what the line is about.
            ("cargo fmt && cargo clippy", Some("cargo fmt")),
            ("mkdir -p x; cd x; ls", Some("mkdir")),
            // Leading `cd` segments are dropped, however many.
            ("cd /repo && cd frontend && npm run build", Some("npm run")),
            // ...but a line that is nothing *but* `cd`s groups under `cd`,
            // rather than dropping out of the view altogether. A stored
            // command has had its newlines collapsed to spaces, so this is
            // also where a multi-line `cd …` script lands.
            ("cd", Some("cd")),
            ("cd -", Some("cd")),
            ("cd /repo cat > out.txt <<'EOF'", Some("cd")),
            // A redirect or a pipe is not an argument.
            ("grep -rn foo | head -5", Some("grep")),
            ("cat <<'EOF' > /tmp/x", Some("cat")),
            // Leading env assignments are skipped, `export` with them...
            ("GIT_PAGER=cat git push origin main", Some("git push")),
            ("export A=1 && cargo test", Some("cargo test")),
            ("export A=1 naru task list", Some("naru task")),
            ("A=1 B_2=$HOME/x export C= ls", Some("ls")),
            ("PY=~/.venv/bin/python; $PY run.py", Some("$py")),
            ("A=1 cd /repo && ls", Some("ls")),
            ("A=1 > log && ls", Some("ls")),
            // ...but a line with no command besides still gets a group.
            ("A=1", Some("a=1")),
            ("export A=1", Some("export")),
            ("A=1 >log", Some("a=1")),
            // A value that is not simple leaves the segment as written, and
            // so does a word that is not an assignment.
            ("s=$(cat f) ls", Some("s=$(cat")),
            ("A=1 B=\"x y\" ls", Some("a=1")),
            ("A=`id` ls", Some("a=`id`")),
            ("export PATH ls", Some("export")),
            ("1A=2 ls", Some("1a=2")),
            ("f=(a.rs b.rs); wc -l x", Some("f=(a.rs")),
            ("D=/tmp/a\\ b/x ls", Some("d=/tmp/a\\")),
            ("A=${X:-a b} ls", Some("a=${x:-a")),
            ("A=${HOME}/x ls", Some("ls")),
            // Multiplexers keep their second word; everything else does not.
            ("git push origin main", Some("git push")),
            ("mesa live say hello", Some("mesa live")),
            ("Ls -LA", Some("ls")),
            ("git", Some("git")),
            ("", None),
            ("   ", None),
        ] {
            assert_eq!(
                command_prefix(command).as_deref(),
                want,
                "command_prefix({command:?})"
            );
        }
    }

    #[test]
    fn failure_signature_folds_the_volatile_parts_of_the_first_real_line() {
        // The line-1 `Exit code <n>` header Claude Code writes on every failed
        // Bash result is skipped, the shell's own location prefix is stripped,
        // and the glob that varied is masked — so these are ONE signature.
        let glob = failure_signature("Exit code 1\n(eval):1: no matches found: --include=*.rs");
        assert_eq!(glob.as_deref(), Some("no matches found: <arg>"));
        assert_eq!(
            failure_signature("zsh: no matches found: src/**/*.md"),
            glob,
            "the same complaint from a differently-spelled shell prefix"
        );
        assert_eq!(
            failure_signature("Exit code 2\n(eval):14: no matches found: /tmp/x-9f2a/*.json"),
            glob
        );

        // A traceback cut before its exception line signs as the header.
        assert_eq!(
            failure_signature(
                "Exit code 1\nTraceback (most recent call last):\n  File \"/a/b.py\", line 7\n    boom()"
            )
            .as_deref(),
            Some("Traceback (most recent call last):")
        );
        // Line numbers, durations and shas are not identity.
        assert_eq!(
            failure_signature("Exit code 143\nCommand timed out after 28m 20s").as_deref(),
            Some("Command timed out after Nm Ns")
        );
        assert_eq!(
            failure_signature("fatal: bad object 4f9a2c1e8b7d6503").as_deref(),
            Some("fatal: bad object <arg>")
        );
        // A body that is nothing BUT the header still signs as something:
        // "exited 2 and said nothing" is a recognisable failure.
        assert_eq!(
            failure_signature("Exit code 2").as_deref(),
            Some("Exit code N")
        );
        assert_eq!(failure_signature(""), None);
        assert_eq!(failure_signature("   \n\n  "), None);

        // Under-merging is the safe direction: two genuinely different
        // complaints stay apart, even sharing most of their words.
        assert_ne!(
            failure_signature("error: unexpected argument '--quiet' found"),
            failure_signature("error: unexpected argument '--window' found"),
        );
        assert_ne!(
            failure_signature("Exit code 1\nNo such file or directory"),
            failure_signature("Exit code 1\nPermission denied"),
        );
    }

    #[test]
    fn failure_signature_signs_a_traceback_by_its_exception() {
        let trace = |tail: &str| {
            format!(
                "Exit code 1\nTraceback (most recent call last):\n  File \"/a/b.py\", line 7, in <module>\n    boom()\n    ^^^^^^\n\n  File \"/a/c.py\", line 2, in boom\n{tail}"
            )
        };
        let boom = failure_signature(&trace("ValueError: boom"));
        assert_eq!(boom.as_deref(), Some("ValueError: boom"));
        assert_eq!(
            failure_signature(&trace("ValueError: boom\nmore output\n")),
            boom
        );
        assert_ne!(failure_signature(&trace("KeyError: 'id'")), boom);
        // Masked like any other line.
        assert_eq!(
            failure_signature(&trace("OSError: [Errno 2] missing: /tmp/x")).as_deref(),
            Some("OSError: [Errno N] missing: <arg>")
        );
    }

    #[test]
    fn failure_signature_skips_a_path_only_line_for_a_worded_one() {
        // A path printed by an earlier command in a compound call is not the
        // cause: the worded line after it signs.
        let worded = failure_signature("Exit code 1\nls: /x: No such file or directory");
        assert_eq!(
            failure_signature(
                "Exit code 1\n/tmp/x-9f2a/out.json\nls: /x: No such file or directory"
            ),
            worded
        );
        assert_eq!(
            worded.as_deref(),
            Some("ls: <arg> No such file or directory")
        );
        // Only path lines: nothing worded to prefer, so the first one signs as `<arg>`.
        assert_eq!(
            failure_signature("Exit code 1\n/tmp/a.json\n/tmp/b.json").as_deref(),
            Some("<arg>")
        );
    }

    #[test]
    fn failure_signature_takes_a_trailing_error_envelope() {
        let envelope = r#"{"error":{"code":"not_found","message":"task 42 not found"}}"#;
        let alone = failure_signature(envelope);
        assert_eq!(
            failure_signature(&format!(
                "Exit code 1\nahead: 3\n M README.md\n{envelope}\n\n"
            )),
            alone
        );
        // An interior envelope is not the cause: the first line still signs.
        assert_eq!(
            failure_signature(&format!(
                "Exit code 143\nCommand timed out after 28m 20s\n{envelope}\nstill running"
            ))
            .as_deref(),
            Some("Command timed out after Nm Ns")
        );
        assert_eq!(
            failure_signature(&format!(
                "Traceback (most recent call last):\n{envelope}\nValueError: boom"
            ))
            .as_deref(),
            Some("Traceback (most recent call last):")
        );
    }

    #[test]
    fn parse_denial_reads_both_refusal_shapes_and_nothing_else() {
        let hook =
            parse_denial("PreToolUse:Bash hook error: Blocked `git push`: pushes are manual")
                .expect("the observed hook shape");
        assert_eq!(hook.kind, CcDenialKind::Hook);
        assert_eq!(hook.tool.as_deref(), Some("Bash"));
        // The command the HOOK named, which is not what the call ran.
        assert_eq!(hook.command.as_deref(), Some("git push"));
        assert_eq!(hook.reason.as_deref(), Some("pushes are manual"));

        // The tool is captured, not assumed to be Bash.
        assert_eq!(
            parse_denial("PreToolUse:Write hook error: Blocked `x`: nope").and_then(|d| d.tool),
            Some("Write".to_string())
        );
        // No backticked command: the whole remainder is the reason, and there
        // is no command to report.
        let prose = parse_denial(
            "PreToolUse:Bash hook error: Blocked a no-op command (`echo done`), which wastes a turn",
        )
        .expect("a refusal that spells its command into its prose");
        assert_eq!(prose.command, None);
        assert!(prose.reason.unwrap().starts_with("a no-op command"));
        assert_eq!(
            parse_denial("PreToolUse:Bash hook error: Blocked outright")
                .and_then(|d| d.reason)
                .as_deref(),
            Some("outright")
        );

        // The classifier shape: a different mechanism, so a different kind. It
        // names neither tool nor command — the joined call row answers for
        // both — and `Reason:` introduces what it said.
        let classifier = parse_denial(
            "Permission for this action was denied by the Claude Code auto mode classifier. \
             Reason: Blocked by classifier. If you have other tasks, continue on those.",
        )
        .expect("the observed classifier shape");
        assert_eq!(classifier.kind, CcDenialKind::Classifier);
        assert_eq!(classifier.tool, None);
        assert_eq!(classifier.command, None);
        assert_eq!(
            classifier.reason.as_deref(),
            Some("Blocked by classifier. If you have other tasks, continue on those.")
        );
        // A verdict that introduces itself some other way still counts, with
        // the whole message as its reason.
        assert_eq!(
            parse_denial(
                "Permission for this action was denied by the Claude Code auto mode \
                 classifier. it just said this"
            )
            .and_then(|d| d.reason)
            .as_deref(),
            Some("it just said this")
        );

        // An ordinary failure, and a message that merely begins the same way.
        assert_eq!(parse_denial("sed: no such file"), None);
        assert_eq!(
            parse_denial("PreToolUse:two words hook error: Blocked `x`: y"),
            None
        );
        assert_eq!(
            parse_denial("The user doesn't want to proceed with this tool use"),
            None,
            "an interactive rejection is a person, not a hook"
        );
    }

    #[test]
    fn folds_failed_tool_results_into_the_errors_view() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-some-project");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(
            &proj,
            "sess.jsonl",
            &[
                // Three calls dispatched in one turn, so the results below can
                // only pair back by `tool_use_id` — `parentUuid` cannot tell
                // them apart.
                r#"{"type":"assistant","uuid":"a1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/w","message":{"model":"claude-opus-5","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"cd /repo && sed -n 1p missing"}},{"type":"tool_use","id":"tu2","name":"Read","input":{"file_path":"/gone"}},{"type":"tool_use","id":"tu3","name":"Bash","input":{"command":"git push origin main"}}]}}"#,
                // The successful one, and prose, in between — the failing
                // results are several lines away from their call.
                r#"{"type":"user","uuid":"r0","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu2","content":"ok"}]}}"#,
                r#"{"type":"assistant","uuid":"a2","sessionId":"s1","timestamp":"2026-06-15T01:00:02.000Z","message":{"model":"claude-opus-5","content":[{"type":"text","text":"thinking"}]}}"#,
                r#"{"type":"user","uuid":"r1","sessionId":"s1","timestamp":"2026-06-15T01:00:03.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","is_error":true,"content":"sed: missing: No such file"}]},"toolUseResult":"a bare string, deliberately not read"}"#,
                r#"{"type":"user","uuid":"r3","sessionId":"s1","timestamp":"2026-06-15T01:00:04.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu3","is_error":true,"content":"PreToolUse:Bash hook error: Blocked `git push origin main`: pushes are manual"}]}}"#,
                // A subagent's own failure, on the same session.
                r#"{"type":"assistant","uuid":"a3","isSidechain":true,"agentId":"ag1","sessionId":"s1","timestamp":"2026-06-15T01:01:00.000Z","message":{"model":"claude-haiku-4-5","content":[{"type":"tool_use","id":"tu4","name":"Bash","input":{"command":"sed -e bad"}}]}}"#,
                r#"{"type":"user","uuid":"r4","isSidechain":true,"agentId":"ag1","sessionId":"s1","timestamp":"2026-06-15T01:01:01.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu4","is_error":true,"content":[{"type":"text","text":"sed: -e expression #1"}]}]}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
        let e = errors(&store, "all", None, false).unwrap();

        assert_eq!(e.total.errors, 3, "the successful tu2 result is not one");
        assert_eq!(e.total.sidechain, 1);
        assert_eq!(e.total.top_level, 2);
        assert_eq!(e.total.denials, 1);

        assert_eq!(
            e.by_tool
                .iter()
                .map(|t| (t.name.as_str(), t.errors, t.sidechain, t.top_level))
                .collect::<Vec<_>>(),
            vec![("Bash", 3, 1, 2)],
            "Read succeeded, so it is absent rather than zero"
        );
        assert_eq!(
            e.by_command
                .iter()
                .map(|c| (c.prefix.as_str(), c.errors, c.sidechain))
                .collect::<Vec<_>>(),
            vec![("sed", 2, 1), ("git push", 1, 0)],
            "the leading `cd` is dropped and `git` keeps its second word"
        );
        // Each command carries what its own failures said, so a retro digest
        // names a cause next to the count (task 2340).
        assert_eq!(
            e.by_command
                .iter()
                .map(|c| (c.prefix.as_str(), c.said.clone()))
                .collect::<Vec<_>>(),
            vec![
                (
                    "sed",
                    vec![
                        "sed: -e expression #N".to_string(),
                        "sed: missing: No such file".to_string()
                    ]
                ),
                (
                    "git push",
                    vec![
                        "PreToolUse:Bash hook error: Blocked `git push origin main`: pushes are manual"
                            .to_string()
                    ]
                ),
            ]
        );
        // Every failure carries a signature: the `Exit code` header is gone,
        // the digit in `#1` is masked, and the sidechain flag rides along.
        // These three said genuinely different things, so they stay three.
        assert_eq!(
            e.by_message
                .iter()
                .map(|m| (m.signature.as_str(), m.errors, m.sidechain))
                .collect::<Vec<_>>(),
            vec![
                (
                    "PreToolUse:Bash hook error: Blocked `git push origin main`: pushes are manual",
                    1,
                    0
                ),
                ("sed: -e expression #N", 1, 1),
                ("sed: missing: No such file", 1, 0),
            ]
        );

        assert_eq!(e.denials.len(), 1);
        assert_eq!(e.denials[0].kind, CcDenialKind::Hook);
        assert_eq!(e.denials[0].reason, "pushes are manual");
        assert_eq!(e.denials[0].command_prefixes, vec!["git push".to_string()]);
        assert_eq!(e.denials[0].tools, vec!["Bash".to_string()]);
        assert_eq!(e.denials[0].count, 1);

        // Re-ingesting the same file adds nothing: the rows insert on their
        // `tool_use_id`, like every other cc row.
        let again = errors(&store, "all", None, false).unwrap();
        assert_eq!(again.total.errors, e.total.errors);
    }

    /// naru task 1762: an `is_error` result whose output holds a passing
    /// `cargo test` is the wrapper's exit status, not a tool failure.
    #[test]
    fn a_passing_cargo_test_is_not_a_tool_failure() {
        let flagged = |text: &str| -> usize {
            let msg: RawMessage = serde_json::from_value(serde_json::json!({
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu1",
                    "is_error": true,
                    "content": text,
                }]
            }))
            .unwrap();
            msg.tool_errors().len()
        };
        // Passing, with warnings and a nonzero wrapper exit.
        assert_eq!(
            flagged(
                "Exit code 1\nwarning: unused variable: `x`\ntest result: ok. 8 passed; 0 failed; 0 ignored\nrunner-check: 10 checks passed"
            ),
            0
        );
        // A genuine test failure, even beside an ok result from another binary.
        assert_eq!(
            flagged(
                "Exit code 101\ntest result: ok. 8 passed\ntest result: FAILED. 1 passed; 1 failed"
            ),
            1
        );
        // A compile error.
        assert_eq!(
            flagged(
                "Exit code 101\nerror[E0425]: cannot find value `y`\nerror: could not compile `naru`"
            ),
            1
        );
        // A nonzero exit with no ok result at all.
        assert_eq!(flagged("Exit code 1\nsed: missing: No such file"), 1);
    }

    /// mesa task 1255: which sessions a row's failures came from, and the
    /// `--session` narrowing that lets a reader open one of them.
    #[test]
    fn the_errors_view_names_its_sessions_and_narrows_to_one() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-two-sessions");
        fs::create_dir_all(&proj).unwrap();
        // The same command failing the same way in two sessions: one row in
        // every grouping, and the two sessions reported alongside.
        write_jsonl(
            &proj,
            "one.jsonl",
            &[
                r#"{"type":"assistant","uuid":"a1","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/w","message":{"model":"claude-opus-5","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"sed -n p missing"}},{"type":"tool_use","id":"tu2","name":"Bash","input":{"command":"sed -n p gone"}}]}}"#,
                r#"{"type":"user","uuid":"r1","sessionId":"s1","timestamp":"2026-06-15T01:00:01.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","is_error":true,"content":"sed: no such file"}]}}"#,
                r#"{"type":"user","uuid":"r2","sessionId":"s1","timestamp":"2026-06-15T01:00:02.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu2","is_error":true,"content":"sed: no such file"}]}}"#,
            ],
        );
        write_jsonl(
            &proj,
            "two.jsonl",
            &[
                r#"{"type":"assistant","uuid":"b1","sessionId":"s2","timestamp":"2026-06-15T01:10:00.000Z","cwd":"/w","message":{"model":"claude-opus-5","content":[{"type":"tool_use","id":"tu3","name":"Bash","input":{"command":"sed -n p absent"}}]}}"#,
                r#"{"type":"user","uuid":"r3","sessionId":"s2","timestamp":"2026-06-15T01:10:01.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu3","is_error":true,"content":"sed: no such file"}]}}"#,
            ],
        );
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // SAFETY: ENV_LOCK gives this test exclusive access to the env var.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", tmp.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        sync(&mut store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }

        let e = errors(&store, "all", None, false).unwrap();
        assert_eq!(e.session, None, "unfiltered echoes no session");
        assert_eq!(e.total.errors, 3);
        let both = vec!["s1".to_string(), "s2".to_string()];
        // Deduped — s1 contributed twice — and sorted, in all three groupings.
        assert_eq!(e.by_tool[0].sessions, both, "{:?}", e.by_tool);
        assert_eq!(e.by_command[0].sessions, both, "{:?}", e.by_command);
        assert_eq!(e.by_message[0].sessions, both, "{:?}", e.by_message);

        let one = errors(&store, "all", Some("s1"), false).unwrap();
        assert_eq!(one.session.as_deref(), Some("s1"), "the filter echoes back");
        assert_eq!(one.total.errors, 2, "narrowed to the one session");
        assert_eq!(one.by_command[0].sessions, vec!["s1".to_string()]);
        // An unknown session is an empty view, not an error.
        let none = errors(&store, "all", Some("nope"), false).unwrap();
        assert_eq!(none.total.errors, 0);
        assert!(none.by_tool.is_empty());
    }

    /// The acceptance criterion the first cut missed: one rule refusing the
    /// same thing repeatedly must rank as one row of three, not three of one.
    /// The three refusals below reach mesa from three unrelated command lines,
    /// which is exactly what keying on the command got wrong.
    #[test]
    fn one_denial_reason_is_one_row_however_many_commands_tripped_it() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        let calls = [
            "set -e; git push origin main",
            "mesa task update 1 && git push",
            "git push",
        ];
        let mut batch = CcFileBatch::default();
        for (i, command) in calls.iter().enumerate() {
            let id = format!("d{i}");
            batch.tool_calls.push(CcToolCallRow {
                tool_use_id: id.clone(),
                message_uuid: format!("m{i}"),
                session_id: "s1".into(),
                agent_id: None,
                name: "Bash".into(),
                caller: None,
                ts: 1_781_000_000,
                target: Some((*command).to_string()),
            });
            let text = "PreToolUse:Bash hook error: Blocked `git push`: pushes are manual";
            let denial = parse_denial(text).unwrap();
            batch.tool_errors.push(CcToolErrorRow {
                tool_use_id: id,
                session_id: "s1".into(),
                ts: 1_781_000_000,
                sidechain: false,
                denial_kind: Some(denial_kind_name(denial.kind).to_string()),
                denial_tool: denial.tool,
                denial_command: denial.command,
                denial_reason: denial.reason,
                signature: failure_signature(text),
                excerpt: sanitize_capped(text),
            });
        }
        store
            .cc_ingest_file(
                "/nowhere.jsonl",
                &CcFileCursor {
                    mtime: 0,
                    size: 0,
                    byte_offset: 0,
                },
                &batch,
            )
            .unwrap();

        let e = errors(&store, "all", None, false).unwrap();
        assert_eq!(e.total.denials, 3);
        assert_eq!(e.denials.len(), 1, "one reason is one row: {:?}", e.denials);
        assert_eq!(e.denials[0].count, 3);
        assert_eq!(
            e.denials[0].command_prefixes,
            vec!["git push".to_string()],
            "the hook named `git push` every time; the containing lines \
             (`set`, `mesa task`, `git push`) are not what it refused"
        );
        // `by_command` still groups on what actually ran, and is unaffected.
        assert_eq!(
            e.by_command
                .iter()
                .map(|c| (c.prefix.as_str(), c.errors))
                .collect::<Vec<_>>(),
            vec![("git push", 1), ("mesa task", 1), ("set", 1)]
        );
    }

    #[test]
    fn an_error_whose_call_line_is_missing_is_counted_unattributed() {
        // The batch boundary case the separate table exists for: only the
        // result line has been ingested, so there is no tool name and no
        // command — and the failure must still count.
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        store
            .cc_ingest_file(
                "/nowhere.jsonl",
                &CcFileCursor {
                    mtime: 0,
                    size: 0,
                    byte_offset: 0,
                },
                &CcFileBatch {
                    tool_errors: vec![CcToolErrorRow {
                        tool_use_id: "orphan".into(),
                        session_id: "s1".into(),
                        ts: 1_781_000_000,
                        sidechain: false,
                        denial_kind: None,
                        denial_tool: None,
                        denial_command: None,
                        denial_reason: None,
                        signature: Some("boom".into()),
                        excerpt: Some("boom".into()),
                    }],
                    ..CcFileBatch::default()
                },
            )
            .unwrap();
        let e = errors(&store, "all", None, false).unwrap();
        assert_eq!(e.total.errors, 1);
        assert_eq!(e.by_tool.len(), 1);
        assert_eq!(e.by_tool[0].name, "unknown");
        assert!(
            e.by_command.is_empty(),
            "no call row means no command to group on"
        );
    }

    fn ledger_line(id: &str, source: &str, session: &str, input: i64, cost: f64) -> String {
        format!(
            r#"{{"v":1,"id":"{id}","at":"2026-06-15T01:00:00Z","source":"{source}","session_id":"{session}","model":"claude-haiku-5-5","input_tokens":{input},"output_tokens":0,"cache_read_tokens":0,"cache_creation_tokens":0,"cost_usd":{cost}}}"#
        )
    }

    const TRANSCRIPT_LINE: &str = r#"{"type":"assistant","uuid":"t1","sessionId":"s1","timestamp":"2026-06-15T01:05:00.000Z","cwd":"/home/me/work/widget","entrypoint":"cli","message":{"model":"claude-opus-4-8","usage":{"input_tokens":100,"output_tokens":200,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#;

    /// Sync the ledger at `ledger` and the transcripts under `projects`.
    fn sync_with(store: &mut Store, projects: &Path, ledger: &Path) {
        // SAFETY: callers hold ENV_LOCK.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", projects);
            std::env::set_var("MESA_CC_LEDGER", ledger);
        }
        sync(store, false).unwrap();
        unsafe {
            std::env::remove_var("MESA_CC_PROJECTS_DIR");
            std::env::remove_var("MESA_CC_LEDGER");
        }
    }

    #[test]
    fn cc_headless_ledger_only_attributed_by_source() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        fs::create_dir_all(&projects).unwrap();
        let ledger = tmp.path().join("headless.jsonl");
        fs::write(
            &ledger,
            [
                ledger_line("a:m", "model-rubric", "h1", 1000, 0.5),
                ledger_line("b:m", "mystery", "h2", 400, 0.25),
                ledger_line("c:m", "rubric-two", "h3", 200, 0.1),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        store
            .create_project("model-rubric", None, None, Some("/work/model-rubric"), None)
            .unwrap();
        // Name differs from the source: matched by the path's last component.
        store
            .create_project("Other Name", None, None, Some("/work/Rubric-Two"), None)
            .unwrap();
        sync_with(&mut store, &projects, &ledger);
        let d = collect(&store, "all").unwrap();

        assert_eq!(d.overview.total_tokens, 1600);
        assert_eq!(d.overview.headless_cost_usd, 0.85);
        assert_eq!(
            d.projects
                .iter()
                .find(|s| s.path == "/work/Rubric-Two")
                .map(|s| s.total_tokens),
            Some(200)
        );
        let by_path = |p: &str| d.projects.iter().find(|s| s.path == p).unwrap();
        let rubric = by_path("/work/model-rubric");
        assert_eq!((rubric.total_tokens, rubric.est_cost_usd), (1000, 0.5));
        assert_eq!(rubric.project, "model-rubric");
        let bucket = by_path("headless");
        assert_eq!((bucket.total_tokens, bucket.est_cost_usd), (400, 0.25));
        assert_eq!(
            d.projects.iter().map(|s| s.total_tokens).sum::<i64>(),
            d.overview.total_tokens
        );
        // A project-scoped dashboard picks up its own ledger rows.
        let scoped = collect_for_project(&store, "all", &["/work/model-rubric"]).unwrap();
        assert_eq!(scoped.overview.total_tokens, 1000);
    }

    /// A ledger line with `output` tokens and no `cost_usd` key at all.
    fn ledger_line_uncosted(id: &str, session: &str, input: i64, output: i64) -> String {
        format!(
            r#"{{"v":1,"id":"{id}","at":"2026-06-15T01:00:00Z","source":"model-rubric","session_id":"{session}","model":"claude-haiku-5-5","input_tokens":{input},"output_tokens":{output},"cache_read_tokens":0,"cache_creation_tokens":0}}"#
        )
    }

    #[test]
    fn cc_headless_reported_cost_beats_price_table() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        fs::create_dir_all(&projects).unwrap();
        let ledger = tmp.path().join("headless.jsonl");
        // 1M output tokens of haiku 5.5 would price at $2.50 from the table;
        // Claude reported $0.123456, which must be counted exactly.
        let line = ledger_line("a:m", "model-rubric", "h1", 1000, 0.123456)
            .replace(r#""output_tokens":0"#, r#""output_tokens":1000000"#);
        fs::write(&ledger, line + "\n").unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        store
            .create_project("model-rubric", None, None, Some("/work/model-rubric"), None)
            .unwrap();
        sync_with(&mut store, &projects, &ledger);
        let d = collect(&store, "all").unwrap();

        assert_eq!(d.overview.est_cost_usd, 0.1235);
        assert_eq!(d.overview.headless_cost_usd, 0.1235);
        assert_eq!(d.daily.len(), 1);
        assert_eq!(d.daily[0].est_cost_usd, 0.1235);
        assert_eq!(d.daily[0].headless_cost_usd, 0.1235);
        assert_eq!(d.models.len(), 1);
        assert_eq!(d.models[0].est_cost_usd, 0.1235);
        assert_eq!(d.projects.len(), 1);
        assert_eq!(d.projects[0].est_cost_usd, 0.1235);
        let scoped = collect_for_project(&store, "all", &["/work/model-rubric"]).unwrap();
        assert_eq!(scoped.overview.est_cost_usd, 0.1235);
    }

    #[test]
    fn cc_headless_unreported_cost_uses_price_table_with_tiers() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        fs::create_dir_all(&projects).unwrap();
        let ledger = tmp.path().join("headless.jsonl");
        // Haiku 5.5: a 100000-token prompt is the base tier ($0.51 with 1M
        // output), 100001 the long-prompt tier. One row has a reported cost.
        fs::write(
            &ledger,
            [
                ledger_line_uncosted("a:m", "h1", 100_000, 1_000_000),
                ledger_line_uncosted("b:m", "h2", 100_001, 1_000_000),
                ledger_line("c:m", "model-rubric", "h3", 100_001, 0.01),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        sync_with(&mut store, &projects, &ledger);
        let d = collect(&store, "all").unwrap();

        let tier = 100_001.0 * 0.50 / 1e6 + 2.50;
        let want = round4(0.51 + tier + 0.01);
        assert_eq!(d.overview.est_cost_usd, want);
        assert_eq!(d.overview.headless_cost_usd, want);
        assert_eq!(d.daily[0].est_cost_usd, want);
        assert_eq!(d.models[0].est_cost_usd, want);
        assert_eq!(d.projects[0].est_cost_usd, want);
    }

    #[test]
    fn cc_summary_ties_come_out_in_a_stated_order() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-p");
        fs::create_dir_all(&proj).unwrap();
        // Eight sessions with one start and one token count, each with its own
        // model, skill, agent and cwd, so every row ties on the sort key.
        let ids = ["e", "b", "h", "a", "g", "c", "f", "d"];
        let lines: Vec<String> = ids
            .iter()
            .map(|id| {
                TRANSCRIPT_LINE
                    .replace(r#""uuid":"t1""#, &format!(r#""uuid":"t-{id}""#))
                    .replace(
                        r#""sessionId":"s1""#,
                        &format!(
                            r#""sessionId":"s-{id}","attributionSkill":"k-{id}","attributionAgent":"a-{id}""#
                        ),
                    )
                    .replace("claude-opus-4-8", &format!("m-{id}"))
                    .replace("/work/widget", &format!("/work/{id}"))
            })
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        write_jsonl(&proj, "s.jsonl", &lines);
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        sync_with(
            &mut store,
            &tmp.path().join("projects"),
            Path::new("/nonexistent/headless.jsonl"),
        );
        let d = collect(&store, "all").unwrap();

        let want = |prefix: &str| -> Vec<String> {
            ["a", "b", "c", "d", "e", "f", "g", "h"]
                .iter()
                .map(|id| format!("{prefix}{id}"))
                .collect()
        };
        let sessions: Vec<&str> = d.sessions.iter().map(|r| r.session_id.as_str()).collect();
        assert_eq!(sessions, want("s-"));
        let models: Vec<&str> = d.models.iter().map(|r| r.model.as_str()).collect();
        assert_eq!(models, want("m-"));
        let skills: Vec<&str> = d.skills.iter().map(|r| r.skill.as_str()).collect();
        assert_eq!(skills, want("k-"));
        let agents: Vec<&str> = d.agents.iter().map(|r| r.agent.as_str()).collect();
        assert_eq!(agents, want("a-"));
        let projects: Vec<&str> = d.projects.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(projects, want("/home/me/work/"));
    }

    #[test]
    fn cc_transcript_only_unchanged() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-p");
        fs::create_dir_all(&proj).unwrap();
        write_jsonl(&proj, "s.jsonl", &[TRANSCRIPT_LINE]);
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        sync_with(
            &mut store,
            &tmp.path().join("projects"),
            Path::new("/nonexistent/headless.jsonl"),
        );
        let d = collect(&store, "all").unwrap();

        assert_eq!(d.overview.sessions, 1);
        assert_eq!(d.overview.total_tokens, 300);
        assert_eq!(d.overview.headless_cost_usd, 0.0);
        assert_eq!(d.daily.len(), 1);
        assert_eq!(d.daily[0].headless_cost_usd, 0.0);
        assert_eq!(d.models.len(), 1);
        assert_eq!(d.models[0].total_tokens, 300);
        assert_eq!(d.projects.len(), 1);
        assert_eq!(d.projects[0].path, "/home/me/work/widget");
        assert_eq!(d.projects[0].total_tokens, 300);
    }

    #[test]
    fn cc_headless_overlap_counts_once() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let proj = projects.join("-p");
        fs::create_dir_all(&proj).unwrap();
        let ledger = tmp.path().join("headless.jsonl");
        fs::write(
            &ledger,
            ledger_line("a:m", "model-rubric", "s1", 1000, 0.5) + "\n",
        )
        .unwrap();
        let mut store = Store::open(&tmp.path().join("mesa.db")).unwrap();
        // The ledger row lands first, the transcript for the same session after.
        sync_with(&mut store, &projects, &ledger);
        write_jsonl(&proj, "s.jsonl", &[TRANSCRIPT_LINE]);
        sync_with(&mut store, &projects, &ledger);
        let d = collect(&store, "all").unwrap();

        assert_eq!(d.overview.sessions, 1);
        assert_eq!(d.overview.total_tokens, 300);
        assert_eq!(d.overview.headless_cost_usd, 0.0);
        assert_eq!(d.models.len(), 1);
        assert_eq!(d.models[0].model, "claude-opus-4-8");
        assert_eq!(d.models[0].messages, 1);
        assert_eq!(d.daily[0].headless_cost_usd, 0.0);
        // Not headless, so its duration is counted.
        assert_eq!(d.overview.avg_session_minutes, 5.0);
    }
}
