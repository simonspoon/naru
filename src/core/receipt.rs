//! Automatic work receipts (task 920): when a claimed task closes into
//! `done`, mesa attaches a frozen record of what actually changed — the
//! commits made during the claim window, a diff summary, and a best-effort
//! link to the Claude Code session transcript. See `TaskReceipt`'s doc
//! comment in `core::types` for the full D1/D2/D5 design reasoning; this
//! module is D3's chokepoint and D4's attribution logic.

use super::git;
use super::store::{Error, Result, Store, TaskPatch};
use super::types::{AcceptanceTick, Priority, Status, Task, TaskNote, TaskReceipt, TickStatus};

/// THE function `cli.rs` and `api.rs` call for a task update (spec D3) — the
/// same "one chokepoint, several call sites" shape `agents::spawn_bg` uses
/// for every agent spawn. `Store::update_task` stays the low-level primitive
/// tests hit directly; this wraps it with the one piece of policy that must
/// never be skipped: on the transition that closes a claimed task, generate
/// and store its receipt.
///
/// The pre-update `owner`/`claimed_at` are read BEFORE `store.update_task`
/// runs, because that same call is what nulls them the moment status leaves
/// `in_progress` (`Store::update_task`, store.rs) — by the time the patched
/// `Task` comes back, the claim this receipt is about is already gone from
/// the row.
///
/// Generation NEVER fails the close (D3): a task must always reach `done`
/// regardless of whether git is installed, the repo is unreadable, or the cc
/// tables are empty. Any failure inside `generate` already resolves to
/// `None`/empty fields rather than an `Err`, and a failure writing the
/// receipt itself (`put_task_receipt`) is swallowed here too — deliberately,
/// because at this point the task update has already committed and there is
/// no correct way to unwind it over a receipt that is, at worst, informational.
pub fn update_task(store: &mut Store, id: i64, patch: &TaskPatch) -> Result<Task> {
    let before = store.get_task(id)?;
    // A task blocked by an open task cannot be closed (naru task 2101): a
    // planning-only run that split its work off must leave its task open.
    if patch.status == Some(Status::Done) && before.status != Status::Done && before.blocked {
        let open: Vec<String> = store
            .list_blockers(id)?
            .iter()
            .filter(|t| !matches!(t.status, Status::Done | Status::Cancelled))
            .map(|t| t.id.to_string())
            .collect();
        return Err(Error::Conflict(format!(
            "task {id} is blocked by open task(s) {}; leave it open (split into {}) until they are done or cancelled",
            open.join(", "),
            open.join(", ")
        )));
    }
    let after = store.update_task(id, patch)?;
    let closed_with_claim = before.status != Status::Done
        && after.status == Status::Done
        && before.owner.is_some()
        && before.claimed_at.is_some();
    if closed_with_claim
        && let Some(receipt) = generate(
            store,
            &after,
            before.owner.as_deref(),
            before.claimed_at.as_deref(),
        )
    {
        let _ = store.put_task_receipt(&receipt);
    }
    // Task-event workflows (naru task 2006): the one place both surfaces'
    // status changes pass through.
    crate::core::workflow::fire_task_event(store, &after, Some(before.status));
    // Landing report (naru task 2081): a close, or a bounce from
    // `in_progress` back to `backlog`, reaches the live agent as a `result`
    // so it need not remember to poll. No live session = a quiet no-op.
    // The digest (naru task 2646) costs a git call or two, so it is only
    // built when there is a live session to hear it.
    let live = matches!(store.current_live_session(), Ok(Some(_)));
    let landing = if !live {
        None
    } else if before.status != Status::Done && after.status == Status::Done {
        let (code, sha) = landing_code(store, &before, &after);
        // Say the commit once (naru task 2657): an artifact naming the code
        // clause's sha is dropped.
        let artifact = match (after.artifact.as_deref(), sha.as_deref()) {
            (Some(a), Some(s)) if same_sha(a.trim(), s) => String::new(),
            (a, _) => format!(
                "Commit/artifact: {}. ",
                a.unwrap_or("none recorded at close")
            ),
        };
        Some(format!(
            "Task {} done: {}. {artifact}Code: {code}. Verification: {}",
            after.id,
            landing_title(&after),
            landing_verification(store, &after, sha.as_deref()),
        ))
    } else if before.status == Status::InProgress && after.status == Status::Backlog {
        Some(format!(
            "Task {} bounced back to backlog: {}.",
            after.id, after.name
        ))
    } else {
        None
    };
    if let Some(text) = landing {
        let _ = store.add_live_result(&text);
    }
    Ok(after)
}

/// Longest verification digest a landing result carries, in characters.
const LANDING_DIGEST_MAX: usize = 300;

/// The landing's code clause (naru task 2646): the newest commit citing
/// `task <id>` since the claim (or creation), else whether the project's tree
/// still holds uncommitted paths (the task loop commits after the close),
/// else "no code change".
/// Also returns the commit's sha, if one was found.
fn landing_code(store: &Store, before: &Task, after: &Task) -> (String, Option<String>) {
    let Some(dir) = store
        .get_project(after.project_id)
        .ok()
        .and_then(|p| p.local_path)
    else {
        return ("no repo bound to check".to_string(), None);
    };
    let since = before.claimed_at.as_deref().unwrap_or(&before.created_at);
    if let Some(sha) = git::commit_citing_task(&dir, since, after.id) {
        return (format!("commit {sha}"), Some(sha));
    }
    let text = match git::status_of(&dir) {
        Some(s) if s.dirty > 0 => format!(
            "no commit cites task {} yet; the working tree has {} uncommitted path(s), possibly unrelated",
            after.id, s.dirty
        ),
        Some(_) => "no code change".to_string(),
        None => "repo unreadable".to_string(),
    };
    (text, None)
}

/// Longest task title a landing result carries, in characters.
const LANDING_TITLE_MAX: usize = 100;

/// The task's full first line (naru task 2657), not the 50-char `name`,
/// cut to [`LANDING_TITLE_MAX`].
fn landing_title(task: &Task) -> String {
    let first = task
        .description
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(&task.name);
    // The landing format adds its own full stop.
    cut_to(first.trim_end_matches('.'), LANDING_TITLE_MAX)
}

/// `text` cut to `max` characters, ending in "…" when cut.
fn cut_to(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Whether two abbreviated or full shas name the same commit: one is a
/// prefix of the other, at least 7 hex digits long.
fn same_sha(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    a.len().min(b.len()) >= 7
        && a.chars().all(|c| c.is_ascii_hexdigit())
        && b.chars().all(|c| c.is_ascii_hexdigit())
        && (a.starts_with(&b) || b.starts_with(&a))
}

/// `text` without a leading "Commit <sha>." or "commit <sha>:" naming `sha`,
/// which the code clause already says (naru task 2657).
fn strip_commit_lead<'a>(text: &'a str, sha: Option<&str>) -> &'a str {
    let Some(sha) = sha else { return text };
    let Some(rest) = text
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("commit "))
        .map(|_| &text[7..])
    else {
        return text;
    };
    let end = rest.find(['.', ':']).unwrap_or(rest.len());
    if end == rest.len() || !same_sha(rest[..end].trim(), sha) {
        return text;
    }
    rest[end + 1..].trim_start()
}

/// Whether a sentence says how the change was proven.
fn says_verification(sentence: &str) -> bool {
    let s = sentence.to_lowercase();
    ["verif", "test", "pass", "checked"]
        .iter()
        .any(|k| s.contains(k))
}

/// The landing's verification digest (naru task 2646): the close's `result`,
/// else the newest note marked as a verification (starting "verif…"), else
/// the newest note — whitespace collapsed, a leading commit already named by
/// the code clause dropped, and, when too long, the sentences saying how it
/// was verified kept over the leading summary (naru task 2657), cut to
/// [`LANDING_DIGEST_MAX`].
fn landing_verification(store: &Store, task: &Task, sha: Option<&str>) -> String {
    let notes = store.list_task_notes(task.id).unwrap_or_default();
    let marked = notes.iter().rev().find(|n| {
        n.body
            .trim_start()
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("verif"))
    });
    let text = task
        .result
        .as_deref()
        .filter(|r| !r.trim().is_empty())
        .or(marked.or(notes.last()).map(|n| n.body.as_str()));
    let Some(text) = text else {
        return "none recorded".to_string();
    };
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = strip_commit_lead(&flat, sha);
    if flat.is_empty() {
        return "none recorded".to_string();
    }
    if flat.chars().count() <= LANDING_DIGEST_MAX {
        return flat.to_string();
    }
    // Sentences end at ".", "!" or "?" before a space, so "receipt.rs" or
    // "v2.28.0" stay whole.
    let mut sentences = Vec::new();
    let mut start = 0;
    for (i, _) in flat.match_indices(' ') {
        if flat[..i].ends_with(['.', '!', '?']) {
            sentences.push(&flat[start..i]);
            start = i + 1;
        }
    }
    sentences.push(&flat[start..]);
    let proof: Vec<&str> = sentences
        .into_iter()
        .filter(|s| says_verification(s))
        .collect();
    if proof.is_empty() {
        cut_to(flat, LANDING_DIGEST_MAX)
    } else {
        cut_to(&proof.join(" "), LANDING_DIGEST_MAX)
    }
}

/// Creates a task and fires the `task-event` workflows listening for a
/// creation — the create-side twin of [`update_task`] (naru task 2006).
#[allow(clippy::too_many_arguments)]
pub fn create_task(
    store: &mut Store,
    project_id: i64,
    description: &str,
    priority: Priority,
    tags: &[String],
    parent_id: Option<i64>,
    acceptance: Option<&str>,
    artifact: Option<&str>,
    status: Option<Status>,
) -> Result<Task> {
    let task = store.create_task(
        project_id,
        description,
        priority,
        tags,
        parent_id,
        acceptance,
        artifact,
        status,
    )?;
    crate::core::workflow::fire_task_event(store, &task, None);
    Ok(task)
}

/// Assembles a receipt for `task` as of right now, attributing to the claim
/// window `[claimed_at, task.updated_at]` (D4) — `task` is expected to be
/// the just-closed row, so its `updated_at` (stamped by the very
/// `UPDATE … SET status = …` that closed it) is the window's end, with no
/// second clock read needed to agree with it. `owner`/`claimed_at` are taken
/// as parameters rather than read off `task` because by the time a caller
/// has a post-close `Task` in hand those fields have already been cleared —
/// see `update_task` above.
///
/// Returns `None` when there is no repo to read: no `claimed_at` (nothing to
/// window against) or the owning project has no `local_path`. Every git/cc
/// step past that point degrades gracefully instead of failing the whole
/// receipt — a repo git can't read yields empty `commits`/`stat` (D4's own
/// contract on `log_between`/`diff_stat`), and an `owner` that doesn't
/// resolve against `cc_sessions` yields `session_id`/`transcript_path: None`
/// while `owner` itself is still stored verbatim (D5) — so "no session
/// link" is never confused with "generation failed".
pub fn generate(
    store: &Store,
    task: &Task,
    owner: Option<&str>,
    claimed_at: Option<&str>,
) -> Option<TaskReceipt> {
    let claimed_at = claimed_at?;
    let project = store.get_project(task.project_id).ok()?;
    let repo_path = project.local_path?;
    let closed_at = task.updated_at.clone();

    let branch = git::status_of(&repo_path).map(|s| s.branch);
    let commits = git::log_between(&repo_path, claimed_at, &closed_at);
    let shas: Vec<String> = commits.iter().map(|c| c.hash.clone()).collect();
    let stat = git::diff_stat(&repo_path, &shas);

    // D5: the link is BEST-EFFORT and must be honest, never guessed. `owner`
    // is stored verbatim regardless of whether it resolves — this repo's own
    // execute-todo skill writes an `owner` like `session_01Jvza…`, which is
    // NOT the transcript UUID `cc_sessions` keys on, so it will legitimately
    // never resolve, and that is not an error. `session_id` is filled in
    // ONLY when `Store::cc_session` actually finds the row (never a filename
    // constructed by convention), and `transcript_path` only then, read from
    // `cc_node_files`' main-thread row (`agent_id = ""`) via
    // `Store::cc_node_file` — a null transcript past that point (no recorded
    // file, or the file has since vanished) is still a legitimate, expected
    // answer, not a second failure to report.
    let (session_id, transcript_path) = match owner {
        Some(o) if store.cc_session(o).ok().flatten().is_some() => (
            Some(o.to_string()),
            store.cc_node_file(o, "").ok().flatten(),
        ),
        _ => (None, None),
    };

    let generated_at = store.now().ok()?;

    Some(TaskReceipt {
        task_id: task.id,
        generated_at,
        owner: owner.map(str::to_string),
        claimed_at: Some(claimed_at.to_string()),
        closed_at,
        branch,
        repo_path: Some(repo_path),
        commits,
        stat,
        session_id,
        transcript_path,
        edited: false,
        note: None,
        acceptance: None,
    })
}

/// THE function `cli.rs` and `api.rs` call for `--regenerate`/`POST
/// .../regenerate` (spec D3, mirroring `update_task` above) — hoisted out of
/// both call sites (mesa task 920 defect 2) because they had drifted into
/// ~35 hand-duplicated lines apiece: the `local_path` validation, the
/// existing-receipt-wins claim-window fallback, the `generate` call and the
/// `put`. `CLAUDE.md`'s "CLI and API share `core` and never diverge"
/// invariant means that duplication was itself the bug waiting to happen —
/// exactly the mechanism that let defect 1 below go unfixed on one call site
/// while looking fixed on the other.
///
/// Regeneration recomputes the MACHINE fields (commits, stat, branch,
/// session/transcript) and must preserve the HUMAN ones (`note`): the
/// machine owns everything `generate` computes fresh from git/cc, the human
/// owns `note`, and recomputing the former must never silently discard the
/// latter (spec D6, "generated fields are not write-only" — before this fix,
/// `generate` always returned `note: None, edited: false`, and `put` is
/// INSERT OR REPLACE, so a `--regenerate` on a hand-annotated receipt threw
/// the annotation away with no warning). `edited` describes the note, not
/// the receipt as a whole, so it survives with it rather than being reset.
pub fn regenerate(store: &mut Store, id: i64) -> Result<TaskReceipt> {
    let task = store.get_task(id)?;
    let project = store.get_project(task.project_id)?;
    if project.local_path.is_none() {
        // Named explicitly rather than left to `generate`'s silent `None`
        // (which the automatic close-time path relies on to degrade
        // quietly) — an explicit regenerate call is a request that deserves
        // a reason when it can't be honoured.
        return Err(Error::Validation(format!(
            "project {} has no local_path bound; \
             a receipt needs a repo to read commits from \
             (see `naru project update --path <dir>`)",
            task.project_id
        )));
    }
    let existing = store.get_task_receipt(id)?;
    // An existing receipt's claim window wins over the task's live one,
    // because closing the task is exactly what clears `Task::owner`/
    // `claimed_at` — the task's own claim is already gone by the time
    // anyone can call `regenerate` on an already-closed task.
    let owner = existing
        .as_ref()
        .and_then(|r| r.owner.clone())
        .or_else(|| task.owner.clone());
    let claimed_at = existing
        .as_ref()
        .and_then(|r| r.claimed_at.clone())
        .or_else(|| task.claimed_at.clone())
        .ok_or_else(|| {
            Error::Validation(format!(
                "task {id} has no claim to regenerate a receipt from \
                 (never claimed, and no existing receipt records one)"
            ))
        })?;
    let mut generated = generate(store, &task, owner.as_deref(), Some(&claimed_at))
        .ok_or_else(|| Error::Validation(format!("could not generate a receipt for task {id}")))?;
    // Defect 1 fix (D6): carry the human's note across regeneration instead
    // of letting `generate`'s fresh `note: None, edited: false` blow it away
    // on the `put_task_receipt` below.
    if let Some(existing) = existing {
        generated.note = existing.note;
        generated.edited = generated.note.is_some();
    }
    store.put_task_receipt(&generated)
}

/// A task's acceptance bullet lines with their latest tick (naru task 3121),
/// the `acceptance` a receipt shows. Lines are the `- ` bullets of
/// `acceptance`, numbered from 1; prose lines are not checks and are skipped.
/// A tick is a note whose body starts `line <n> PASS|FAIL` (any case), the
/// rest of it the proof pointer (docs/task-notes.md); among several for one
/// line the newest wins (`notes` come oldest first). A tick naming no line is
/// ignored. Empty when `acceptance` has no bullet line.
pub fn acceptance_ticks(acceptance: &str, notes: &[TaskNote]) -> Vec<AcceptanceTick> {
    let mut lines: Vec<AcceptanceTick> = acceptance
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- ").map(str::trim))
        .filter(|t| !t.is_empty())
        .zip(1..)
        .map(|(text, line)| AcceptanceTick {
            line,
            text: text.to_string(),
            status: TickStatus::Unticked,
            proof: None,
        })
        .collect();
    for note in notes {
        // The next word of `s` and what follows it, any run of whitespace
        // apart.
        fn word(s: &str) -> (&str, &str) {
            let s = s.trim_start();
            s.split_once(char::is_whitespace).unwrap_or((s, ""))
        }
        let (kw, rest) = word(&note.body);
        let (n, rest) = word(rest);
        let (verdict, proof) = word(rest);
        let status = match verdict.to_ascii_uppercase().as_str() {
            "PASS" => TickStatus::Pass,
            "FAIL" => TickStatus::Fail,
            _ => continue,
        };
        let Some(tick) = kw
            .eq_ignore_ascii_case("line")
            .then(|| n.parse::<i64>().ok())
            .flatten()
            .and_then(|n| lines.iter_mut().find(|t| t.line == n))
        else {
            continue;
        };
        tick.status = status;
        let proof = proof.trim();
        tick.proof = (!proof.is_empty()).then(|| proof.to_string());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::store::TaskPatch;
    use crate::core::types::Priority;
    use std::process::{Command, Stdio};

    /// Same idiom as `git.rs`'s `synthetic_history_repo`: a throwaway repo
    /// with one commit, so `generate`'s git calls have real history to read
    /// instead of stubbing `core::git` (which nothing in this codebase does
    /// — every git-backed test spins up a real repo). Mesa's own db lives
    /// inside the same directory as an untracked file, which `git log`
    /// (history, not working-tree status) never sees.
    fn synthetic_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(["-C", path, "-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .stdout(Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?} failed");
        };
        git(&["init", "-b", "trunk"]);
        std::fs::write(dir.path().join("a.txt"), "line one\n").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-m", "root commit"]);
        dir
    }

    /// A store whose one project's `local_path` is `dir` — `dir` is passed
    /// straight to `create_project` rather than bound afterward, since
    /// `create_project` already takes `local_path` directly.
    fn store_with_project_at(dir: &std::path::Path) -> (Store, i64) {
        let mut store = Store::open(&dir.join("mesa.db")).unwrap();
        let project = store
            .create_project("p", None, None, Some(dir.to_str().unwrap()), None)
            .unwrap();
        (store, project.id)
    }

    #[test]
    fn update_task_generates_a_receipt_on_close_of_a_claimed_task() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "do the thing",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        // `claim_task` moves the task into `in_progress` and stamps
        // `owner`/`claimed_at` itself — no separate status transition needed.
        store.claim_task(task.id, "session_abc", false).unwrap();

        let after = update_task(
            &mut store,
            task.id,
            &TaskPatch {
                status: Some(Status::Done),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(after.status, Status::Done);
        // The claim is cleared on the very row the receipt is about (D1).
        assert!(after.owner.is_none());

        let receipt = store.get_task_receipt(task.id).unwrap().unwrap();
        assert_eq!(receipt.task_id, task.id);
        assert_eq!(receipt.owner.as_deref(), Some("session_abc"));
        assert!(!receipt.edited);
        assert!(receipt.branch.is_some());
        assert_eq!(receipt.repo_path.as_deref(), repo.path().to_str());
        // `session_abc` is not a `cc_sessions` UUID (D5): never resolves.
        assert!(receipt.session_id.is_none());
        assert!(receipt.transcript_path.is_none());
    }

    #[test]
    fn update_task_refuses_to_close_a_task_blocked_by_an_open_task() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let mk = |store: &mut Store, d: &str| {
            store
                .create_task(project_id, d, Priority::Medium, &[], None, None, None, None)
                .unwrap()
        };
        let task = mk(&mut store, "planner");
        let blocker = mk(&mut store, "real fix");
        store.add_dependency(task.id, blocker.id).unwrap();
        let done = TaskPatch {
            status: Some(Status::Done),
            ..Default::default()
        };
        let err = update_task(&mut store, task.id, &done).unwrap_err();
        assert!(matches!(err, Error::Conflict(_)));
        assert_ne!(store.get_task(task.id).unwrap().status, Status::Done);
        // cancelled blocker unblocks
        let cancel = TaskPatch {
            status: Some(Status::Cancelled),
            ..Default::default()
        };
        update_task(&mut store, blocker.id, &cancel).unwrap();
        update_task(&mut store, task.id, &done).unwrap();
        assert_eq!(store.get_task(task.id).unwrap().status, Status::Done);
    }

    #[test]
    fn update_task_writes_no_receipt_without_a_prior_claim() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "unclaimed task",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        update_task(
            &mut store,
            task.id,
            &TaskPatch {
                status: Some(Status::Done),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(store.get_task_receipt(task.id).unwrap().is_none());
    }

    #[test]
    fn update_task_writes_no_receipt_for_a_non_closing_edit() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "task",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        store.claim_task(task.id, "session_abc", false).unwrap();
        update_task(
            &mut store,
            task.id,
            &TaskPatch {
                priority: Some(Priority::High),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(store.get_task_receipt(task.id).unwrap().is_none());
    }

    #[test]
    fn generate_returns_none_without_a_local_path() {
        let db_dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&db_dir.path().join("mesa.db")).unwrap();
        // A project with no repo bound at all — no `local_path`.
        let project = store.create_project("p", None, None, None, None).unwrap();
        let task = store
            .create_task(
                project.id,
                "task",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let task = store
            .update_task(
                task.id,
                &TaskPatch {
                    status: Some(Status::Done),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            generate(
                &store,
                &task,
                Some("session_abc"),
                Some("2024-01-01 00:00:00")
            )
            .is_none()
        );
    }

    /// Regression test for mesa task 920 defect 1: `regenerate` must not let
    /// the freshly-`generate`d `note: None, edited: false` overwrite a
    /// hand-written note via `put_task_receipt`'s INSERT OR REPLACE. Against
    /// the pre-fix code — `generate` followed directly by `put_task_receipt`
    /// with no preservation step — this fails because `note`/`edited` come
    /// back cleared; confirmed by running it against that code before this
    /// commit (`git stash` the `regenerate` fix, `cargo test
    /// regenerate_preserves_a_hand_written_note`, observe the assertion
    /// failure, `git stash pop`).
    #[test]
    fn regenerate_preserves_a_hand_written_note() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "do the thing",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        store.claim_task(task.id, "session_abc", false).unwrap();
        update_task(
            &mut store,
            task.id,
            &TaskPatch {
                status: Some(Status::Done),
                ..Default::default()
            },
        )
        .unwrap();
        let annotated = store
            .update_task_receipt(
                task.id,
                &crate::core::store::ReceiptPatch {
                    note: Some(Some("verified manually".to_string())),
                },
            )
            .unwrap();
        assert!(annotated.edited);

        let regenerated = regenerate(&mut store, task.id).unwrap();
        assert_eq!(regenerated.note.as_deref(), Some("verified manually"));
        assert!(regenerated.edited);
        // The machine fields still got recomputed — this isn't a no-op.
        assert!(regenerated.branch.is_some());
    }

    #[test]
    fn regenerate_without_a_note_leaves_it_unset() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "do the thing",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        store.claim_task(task.id, "session_abc", false).unwrap();
        update_task(
            &mut store,
            task.id,
            &TaskPatch {
                status: Some(Status::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let regenerated = regenerate(&mut store, task.id).unwrap();
        assert!(regenerated.note.is_none());
        assert!(!regenerated.edited);
    }

    #[test]
    fn regenerate_without_any_claim_is_a_validation_error() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let task = store
            .create_task(
                project_id,
                "never claimed",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let err = regenerate(&mut store, task.id).unwrap_err();
        assert!(matches!(err, crate::core::store::Error::Validation(_)));
    }

    #[test]
    fn regenerate_without_a_local_path_names_the_reason() {
        let db_dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&db_dir.path().join("mesa.db")).unwrap();
        // No `local_path` bound at all.
        let project = store.create_project("p", None, None, None, None).unwrap();
        let task = store
            .create_task(
                project.id,
                "task",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let err = regenerate(&mut store, task.id).unwrap_err();
        match err {
            crate::core::store::Error::Validation(msg) => {
                assert!(msg.contains("local_path"), "message was: {msg}");
            }
            other => panic!("expected Validation, got {other:?}"),
        }
    }

    #[test]
    fn landing_writes_a_live_result_only_for_close_or_bounce() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, project_id) = store_with_project_at(dir.path());
        let mk = |store: &mut Store| {
            store
                .create_task(
                    project_id,
                    "ship it",
                    Priority::Medium,
                    &[],
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
        };
        let patch = |status| TaskPatch {
            status: Some(status),
            ..Default::default()
        };
        // No live session: the close still succeeds.
        let t0 = mk(&mut store);
        update_task(&mut store, t0.id, &patch(Status::Done)).unwrap();

        let session = store.start_live_session(None).unwrap();
        let t = mk(&mut store);
        update_task(
            &mut store,
            t.id,
            &TaskPatch {
                tags: Some(vec!["x".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(store.next_live_result(session.id).unwrap().is_none());
        update_task(&mut store, t.id, &patch(Status::InProgress)).unwrap();
        update_task(&mut store, t.id, &patch(Status::Backlog)).unwrap();
        let bounced = store.next_live_result(session.id).unwrap().unwrap();
        assert!(bounced.text.contains(&format!("Task {} bounced", t.id)));
        update_task(&mut store, t.id, &patch(Status::Done)).unwrap();
        let done = store.next_live_result(session.id).unwrap().unwrap();
        assert!(done.text.contains(&format!("Task {} done", t.id)));
        assert!(store.next_live_result(session.id).unwrap().is_none());
    }
    #[test]
    fn landing_carries_code_and_verification_digest() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let session = store.start_live_session(None).unwrap();
        let mk = |store: &mut Store| {
            store
                .create_task(
                    project_id,
                    "ship it",
                    Priority::Medium,
                    &[],
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
        };
        let done = TaskPatch {
            status: Some(Status::Done),
            ..Default::default()
        };
        // No commit, clean tree (the db sits inside the repo, so exclude
        // it): a verify note wins over a later plain one.
        std::fs::write(repo.path().join(".git/info/exclude"), "mesa.db*\n").unwrap();
        let t = mk(&mut store);
        store
            .add_task_note(t.id, "Verified: tests pass, 3/3.", None)
            .unwrap();
        store.add_task_note(t.id, "tidying up", None).unwrap();
        update_task(&mut store, t.id, &done).unwrap();
        let text = store.next_live_result(session.id).unwrap().unwrap().text;
        assert!(
            text.starts_with(&format!(
                "Task {} done: ship it. Commit/artifact: none recorded at close.",
                t.id
            )),
            "{text}"
        );
        assert!(text.contains("Code: no code change."), "{text}");
        assert!(
            text.ends_with("Verification: Verified: tests pass, 3/3."),
            "{text}"
        );

        // Uncommitted work: said so, not "no code change"; no notes at all.
        std::fs::write(repo.path().join("a.txt"), "changed\n").unwrap();
        let t = mk(&mut store);
        update_task(&mut store, t.id, &done).unwrap();
        let text = store.next_live_result(session.id).unwrap().unwrap().text;
        assert!(text.contains("uncommitted path(s)"), "{text}");
        assert!(text.ends_with("Verification: none recorded"), "{text}");

        // A commit citing the task is named; the result beats notes and is cut.
        let t = mk(&mut store);
        let ok = Command::new("git")
            .args([
                "-C",
                repo.path().to_str().unwrap(),
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
            ])
            .args(["commit", "-qam", &format!("task {}: change a", t.id)])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        store
            .add_task_note(t.id, "Verify: ignored, result wins", None)
            .unwrap();
        let long = "word ".repeat(200);
        update_task(
            &mut store,
            t.id,
            &TaskPatch {
                status: Some(Status::Done),
                result: Some(Some(long)),
                ..Default::default()
            },
        )
        .unwrap();
        let text = store.next_live_result(session.id).unwrap().unwrap().text;
        assert!(text.contains("Code: commit "), "{text}");
        let digest = text.split("Verification: ").nth(1).unwrap();
        assert!(digest.starts_with("word word"), "{text}");
        assert!(digest.ends_with('…') && digest.chars().count() <= LANDING_DIGEST_MAX);
    }

    #[test]
    fn landing_says_the_commit_once_and_keeps_the_verification() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        std::fs::write(repo.path().join(".git/info/exclude"), "mesa.db*\n").unwrap();
        let session = store.start_live_session(None).unwrap();
        let title = "Landing results: stop repeating the commit and keep the verification";
        let t = store
            .create_task(
                project_id,
                &format!("{title}\n\nbody"),
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        std::fs::write(repo.path().join("a.txt"), "changed\n").unwrap();
        let ok = Command::new("git")
            .args(["-C", repo.path().to_str().unwrap()])
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(["commit", "-qam", &format!("task {}: change a", t.id)])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let sha =
            git::commit_citing_task(repo.path().to_str().unwrap(), "2000-01-01", t.id).unwrap();
        // A 900-char result: the commit lead, a long summary, then the proof.
        let summary =
            "Changed the landing format in receipt.rs v2.28.0 so it reads better. ".repeat(14);
        let result =
            format!("Commit {sha}. {summary}Verified: cargo test passes, receipts-check.sh green.");
        assert!(result.chars().count() > 900);
        update_task(
            &mut store,
            t.id,
            &TaskPatch {
                status: Some(Status::Done),
                artifact: Some(Some(sha.clone())),
                result: Some(Some(result)),
                ..Default::default()
            },
        )
        .unwrap();
        let text = store.next_live_result(session.id).unwrap().unwrap().text;
        assert_eq!(text.matches(&sha).count(), 1, "{text}");
        assert!(!text.contains("Commit/artifact"), "{text}");
        assert!(
            text.starts_with(&format!("Task {} done: {title}. Code: commit {sha}.", t.id)),
            "{text}"
        );
        let digest = text.split("Verification: ").nth(1).unwrap();
        assert_eq!(
            digest, "Verified: cargo test passes, receipts-check.sh green.",
            "{text}"
        );
        assert!(digest.chars().count() <= LANDING_DIGEST_MAX);
    }

    #[test]
    fn landing_digest_helpers() {
        assert!(same_sha("74e0be8", "74E0BE8a1b2c"));
        assert!(!same_sha("74e0be8", "74e0be9"));
        assert!(!same_sha("abc", "abc"));
        assert!(!same_sha("see PR", "74e0be8"));
        let sha = Some("abc1234");
        assert_eq!(
            strip_commit_lead("Commit abc1234. Tests pass.", sha),
            "Tests pass."
        );
        assert_eq!(
            strip_commit_lead("commit abc1234: tests pass", sha),
            "tests pass"
        );
        assert_eq!(
            strip_commit_lead("Commit def5678. Tests pass.", sha),
            "Commit def5678. Tests pass."
        );
        assert_eq!(
            strip_commit_lead("Commit abc1234. x", None),
            "Commit abc1234. x"
        );
        assert_eq!(strip_commit_lead("Committed. ok", sha), "Committed. ok");
        assert_eq!(strip_commit_lead("Commit abc1234.", sha), "");
        assert_eq!(cut_to("abcdef", 4), "abc…");
        assert_eq!(cut_to("abc", 4), "abc");
    }

    fn tick_note(body: &str) -> TaskNote {
        TaskNote {
            id: 0,
            task_id: 1,
            body: body.to_string(),
            session: None,
            created_at: "2026-11-30 00:00:00".into(),
        }
    }

    fn summary(ticks: &[AcceptanceTick]) -> Vec<(i64, &str, TickStatus, Option<&str>)> {
        ticks
            .iter()
            .map(|t| (t.line, t.text.as_str(), t.status, t.proof.as_deref()))
            .collect()
    }

    const THREE: &str = "- tests pass\nprose, not a check\n  - live check\n- no push\n";

    #[test]
    fn acceptance_ticks_all_lines_ticked() {
        let notes = [
            tick_note("line 1 PASS cargo test exit 0"),
            tick_note("line 2 pass /tmp/shot.png"),
            tick_note("line 3 PASS git log origin/main..main empty"),
        ];
        assert_eq!(
            summary(&acceptance_ticks(THREE, &notes)),
            [
                (1, "tests pass", TickStatus::Pass, Some("cargo test exit 0")),
                (2, "live check", TickStatus::Pass, Some("/tmp/shot.png")),
                (
                    3,
                    "no push",
                    TickStatus::Pass,
                    Some("git log origin/main..main empty")
                ),
            ]
        );
    }

    #[test]
    fn acceptance_ticks_one_fail_and_newest_tick_wins() {
        let notes = [
            tick_note("line 1 PASS abc1234"),
            tick_note("line 2 PASS first try"),
            tick_note("line 2 FAIL cargo test exit 101"),
            tick_note("line 3 PASS"),
            tick_note("line  1\tPASS   abc1234\n"),
        ];
        assert_eq!(
            summary(&acceptance_ticks(THREE, &notes)),
            [
                (1, "tests pass", TickStatus::Pass, Some("abc1234")),
                (
                    2,
                    "live check",
                    TickStatus::Fail,
                    Some("cargo test exit 101")
                ),
                (3, "no push", TickStatus::Pass, None),
            ]
        );
    }

    #[test]
    fn acceptance_ticks_lists_an_unticked_line_and_ignores_other_notes() {
        let notes = [
            tick_note("line 1 PASS abc1234"),
            tick_note("line 3 PASS sha def5678"),
            tick_note("decided to skip the cache"),
            tick_note("line 2 MAYBE later"),
            tick_note("line 9 PASS no such line"),
            tick_note("line two PASS not a number"),
        ];
        assert_eq!(
            summary(&acceptance_ticks(THREE, &notes)),
            [
                (1, "tests pass", TickStatus::Pass, Some("abc1234")),
                (2, "live check", TickStatus::Unticked, None),
                (3, "no push", TickStatus::Pass, Some("sha def5678")),
            ]
        );
    }

    #[test]
    fn acceptance_ticks_empty_without_acceptance_lines() {
        let notes = [tick_note("line 1 PASS abc1234")];
        assert!(acceptance_ticks("", &notes).is_empty());
        assert!(acceptance_ticks("just prose, no bullets", &notes).is_empty());
    }

    /// The read path: a receipt carries the ticks, and a task with no
    /// acceptance gets a receipt whose JSON has no `acceptance` key.
    #[test]
    fn get_task_receipt_derives_acceptance_ticks_on_read() {
        let repo = synthetic_repo();
        let (mut store, project_id) = store_with_project_at(repo.path());
        let close = |store: &mut Store, acceptance: Option<&str>| {
            let task = store
                .create_task(
                    project_id,
                    "do the thing",
                    Priority::Medium,
                    &[],
                    None,
                    acceptance,
                    None,
                    None,
                )
                .unwrap();
            store.claim_task(task.id, "session_abc", false).unwrap();
            update_task(
                store,
                task.id,
                &TaskPatch {
                    status: Some(Status::Done),
                    ..Default::default()
                },
            )
            .unwrap();
            task.id
        };
        let plain = close(&mut store, None);
        store.add_task_note(plain, "line 1 PASS x", None).unwrap();
        let receipt = store.get_task_receipt(plain).unwrap().unwrap();
        assert_eq!(receipt.acceptance, None);
        let json = serde_json::to_value(&receipt).unwrap();
        assert!(json.get("acceptance").is_none());

        let checked = close(&mut store, Some(THREE));
        store
            .add_task_note(checked, "line 1 PASS abc1234", None)
            .unwrap();
        store
            .add_task_note(checked, "line 3 FAIL exit 1", None)
            .unwrap();
        let receipt = store.get_task_receipt(checked).unwrap().unwrap();
        assert_eq!(
            summary(receipt.acceptance.as_deref().unwrap()),
            [
                (1, "tests pass", TickStatus::Pass, Some("abc1234")),
                (2, "live check", TickStatus::Unticked, None),
                (3, "no push", TickStatus::Fail, Some("exit 1")),
            ]
        );
    }
}
