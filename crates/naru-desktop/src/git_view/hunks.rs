//! Hunk and line staging in the Git tab's diff pane (task 2930): stage,
//! unstage or discard one hunk of the picked file's diff, or stage / unstage
//! the lines picked in the diff's line-number gutter. See `docs/desktop.md`,
//! "Git (phase 9)", and the web's `docs/git-tab.md`, "Hunk and line staging".
//!
//! The rules are pure and ported from `gitHunks.ts` (`parseHunks`,
//! `picksFor`, `hunkLostLines`, `picksSubject`) and `gitActions.ts`
//! (`discardHunkPlan`, `hunkFailurePrefix`), covered by `tests/git_hunks.rs`.
//! The write is the route's steps (`git_write_hunks` in `api.rs`) on a fresh
//! `view_of`, all core functions: `check_picks_shape`, `pick_entry`,
//! `check_write`, the per-file rules, `diff_bytes_of_file`, `hunk_digest`
//! against the digest the pane was drawn from (a mismatch refuses, nothing
//! applied), `build_partial_patch`, then `apply_hunks`.

use super::status::{DiscardPlan, Section, plural};
use super::{Handler, Pending, ProjectGit, Then, button};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::diff::{DiffLineRange, DiffSide};
use gpui_component::{ActiveTheme, ElementExt as _};
use naru::core::git::{
    HunkPick, WriteOp, apply_hunks, build_partial_patch, check_picks_shape, check_write,
    diff_bytes_of_file, hunk_digest, pick_entry, view_of,
};

/// Lines the hunk-discard dialog lists before "and N more" (`HUNK_LIST_MAX`).
pub const HUNK_LIST_MAX: usize = 200;

/// The route's 409 for a digest that no longer matches (`GIT_DIFF_CHANGED`).
pub const DIFF_CHANGED: &str =
    "The diff changed since it was shown. It was reloaded; nothing was applied.";

/// The note for a tracked file whose diff has hunks but takes no hunk
/// operations (new, deleted, renamed, binary, truncated, submodule).
pub const NOT_AVAILABLE: &str =
    "Hunk and line staging is not available for this file; stage the whole file from the list.";

/// The lines bar with nothing picked.
pub const LINES_HINT: &str = "Drag line numbers to select lines";

/// One hunk body line, numbered as `parseHunks` numbers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyLine {
    /// `' '`, `'+'` or `'-'`.
    pub kind: char,
    /// The line's number in the old / new version; `None` on the side it is not in.
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
    /// 0-based index among the hunk's body lines (the contract's).
    pub idx: usize,
    /// The line without its marker.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub index: usize,
    /// The `@@` line as read.
    pub header: String,
    pub lines: Vec<BodyLine>,
}

/// A changed line a person can pick: `(hunk, idx)` is its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickLine {
    pub hunk: usize,
    pub idx: usize,
    pub kind: char,
    /// Number in the line's own version: old for `-`, new for `+`.
    pub no: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HunkModel {
    pub hunks: Vec<Hunk>,
    /// Every changed line in diff order, across hunks.
    pub selectable: Vec<PickLine>,
}

/// `parseHunks`: the diff's hunks with the server's 0-based indices.
pub fn parse_hunks(diff: &str) -> HunkModel {
    let mut model = HunkModel::default();
    let mut lines: Vec<&str> = diff.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let (mut old_no, mut new_no) = (0usize, 0usize);
    for line in lines {
        if line.starts_with("@@") {
            if let Some((o, n)) = hunk_starts(line) {
                old_no = o;
                new_no = n;
            }
            model.hunks.push(Hunk {
                index: model.hunks.len(),
                header: line.to_string(),
                lines: Vec::new(),
            });
            continue;
        }
        // Before the first hunk nothing is a body line; the marker is no line.
        let Some(cur) = model.hunks.last_mut() else {
            continue;
        };
        if line.starts_with('\\') {
            continue;
        }
        let kind = match line.chars().next() {
            Some('+') => '+',
            Some('-') => '-',
            None | Some(' ') => ' ',
            _ => continue,
        };
        let body = BodyLine {
            kind,
            old_no: (kind != '+').then(|| {
                old_no += 1;
                old_no - 1
            }),
            new_no: (kind != '-').then(|| {
                new_no += 1;
                new_no - 1
            }),
            idx: cur.lines.len(),
            text: line.get(1..).unwrap_or("").to_string(),
        };
        if kind != ' ' {
            model.selectable.push(PickLine {
                hunk: cur.index,
                idx: body.idx,
                kind,
                no: if kind == '-' {
                    body.old_no.unwrap_or(0)
                } else {
                    body.new_no.unwrap_or(0)
                },
            });
        }
        cur.lines.push(body);
    }
    model
}

/// `@@ -a[,b] +c[,d] @@` → `(a, c)`.
fn hunk_starts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let first = |s: &str| s.split(',').next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

/// The changed lines a gutter selection covers, as `(hunk, idx)` keys in diff
/// order. On one side (split mode) only that side's changed lines (`-` on
/// the original, `+` on the modified) numbered within the range; across the
/// two sides (inline mode) every changed line from the range's start to its
/// end in diff order.
pub fn lines_in_range(model: &HunkModel, range: &DiffLineRange) -> Vec<(usize, usize)> {
    let kind_of = |side: DiffSide| if side == DiffSide::Original { '-' } else { '+' };
    if range.side() == range.end_side() {
        let (lo, hi) = (
            range.start().min(range.end()),
            range.start().max(range.end()),
        );
        let kind = kind_of(range.side());
        return model
            .selectable
            .iter()
            .filter(|l| l.kind == kind && (lo..=hi).contains(&l.no))
            .map(|l| (l.hunk, l.idx))
            .collect();
    }
    // Diff order of every body line, and where each endpoint sits in it.
    let order: Vec<(usize, &BodyLine)> = model
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter().map(move |l| (h.index, l)))
        .collect();
    let at = |side: DiffSide, no: usize| {
        order.iter().position(|(_, l)| match side {
            DiffSide::Original => l.old_no == Some(no),
            DiffSide::Modified => l.new_no == Some(no),
        })
    };
    let (Some(a), Some(b)) = (
        at(range.side(), range.start()),
        at(range.end_side(), range.end()),
    ) else {
        return Vec::new();
    };
    let (lo, hi) = (a.min(b), a.max(b));
    order[lo..=hi]
        .iter()
        .filter(|(_, l)| l.kind != ' ')
        .map(|(h, l)| (*h, l.idx))
        .collect()
}

/// `picksFor`: the request's hunks for picked keys, grouped by hunk, hunks
/// and lines sorted; keys that are no changed line of the model are dropped.
pub fn picks_for(model: &HunkModel, keys: &[(usize, usize)]) -> Vec<HunkPick> {
    let mut out: Vec<HunkPick> = Vec::new();
    for l in &model.selectable {
        if !keys.contains(&(l.hunk, l.idx)) {
            continue;
        }
        match out.iter_mut().find(|p| p.index == l.hunk) {
            Some(p) => p.lines.get_or_insert_with(Vec::new).push(l.idx),
            None => out.push(HunkPick {
                index: l.hunk,
                lines: Some(vec![l.idx]),
            }),
        }
    }
    out.sort_by_key(|p| p.index);
    for p in &mut out {
        if let Some(lines) = &mut p.lines {
            lines.sort_unstable();
            lines.dedup();
        }
    }
    out
}

/// `wholeHunk`.
pub fn whole_hunk(index: usize) -> Vec<HunkPick> {
    vec![HunkPick { index, lines: None }]
}

/// `hunkLostLines`: each added / removed line of the hunk, marker included.
pub fn hunk_lost_lines(model: &HunkModel, index: usize) -> Vec<String> {
    model
        .hunks
        .get(index)
        .map(|h| {
            h.lines
                .iter()
                .filter(|l| l.kind != ' ')
                .map(|l| format!("{}{}", l.kind, l.text.strip_suffix('\r').unwrap_or(&l.text)))
                .collect()
        })
        .unwrap_or_default()
}

/// `picksSubject`: "hunk 2 of a.ts", "3 hunks of a.ts", "3 selected lines of a.ts".
pub fn picks_subject(path: &str, picks: &[HunkPick]) -> String {
    if picks.iter().any(|p| p.lines.is_some()) {
        let n: usize = picks
            .iter()
            .map(|p| p.lines.as_ref().map_or(0, Vec::len))
            .sum();
        let word = if n == 1 { "line" } else { "lines" };
        return format!("{n} selected {word} of {path}");
    }
    if let [one] = picks {
        return format!("hunk {} of {path}", one.index + 1);
    }
    format!("{} of {path}", plural(picks.len(), "hunk"))
}

/// `hunkFailurePrefix`: "Could not stage hunk 2 of src/a.ts in /path:".
pub fn failure_prefix(op: WriteOp, path: &str, picks: &[HunkPick], worktree: &str) -> String {
    format!(
        "Could not {} {} in {worktree}:",
        verb(op),
        picks_subject(path, picks)
    )
}

fn verb(op: WriteOp) -> &'static str {
    match op {
        WriteOp::Stage => "stage",
        WriteOp::Unstage => "unstage",
        WriteOp::Discard => "discard",
    }
}

/// `discardHunkPlan`: the dialog lists THE LINES TO BE LOST.
pub fn discard_hunk_plan(path: &str, lost: &[String], worktree: &str, branch: &str) -> DiscardPlan {
    DiscardPlan {
        title: "Discard this hunk?".into(),
        worktree: worktree.into(),
        branch: branch.into(),
        paths: vec![path.into()],
        listed: lost.iter().take(HUNK_LIST_MAX).cloned().collect(),
        more: lost.len().saturating_sub(HUNK_LIST_MAX),
        consequences: vec![
            "The added lines are removed from the working file and the removed lines are restored. Staged changes are kept."
                .into(),
        ],
        confirm_label: "Discard hunk".into(),
        irreversible: "This cannot be undone.".into(),
    }
}

/// One hunk write, as asked.
#[derive(Clone, Debug)]
pub struct Request {
    pub op: WriteOp,
    pub path: String,
    /// The digest of the diff the pane drew.
    pub digest: String,
    pub hunks: Vec<HunkPick>,
}

/// The route's steps (`git_write_hunks` in `api.rs`) on a fresh status; a
/// discard runs only after its dialog said yes, so it is confirmed here.
/// `Err` is the alert's message (git's own text where git failed).
pub fn write(dir: &str, req: &Request) -> Result<(), String> {
    let (op, path) = (req.op, req.path.as_str());
    check_picks_shape(&req.hunks)?;
    let fresh = view_of(dir).ok_or_else(|| format!("not a git repo: {dir}"))?;
    let file = pick_entry(op, &fresh.files, path)
        .ok_or_else(|| format!("path not in git status: {path}"))?;
    check_write(op, std::slice::from_ref(file))?;
    let staged = op == WriteOp::Unstage;
    if file.status == "??" {
        return Err(format!("{path} is untracked; stage the whole file"));
    }
    if file.submodule {
        return Err(format!("{path} is a submodule; it has no hunks"));
    }
    if file.orig_path.is_some() {
        return Err(format!("{path} is renamed; stage the whole file"));
    }
    let mut xy = file.status.chars();
    let (x, y) = (xy.next().unwrap_or('.'), xy.next().unwrap_or('.'));
    if staged && matches!(x, '.' | '?') {
        return Err(format!("{path}: nothing staged"));
    }
    if !staged && matches!(y, '.' | 'A') {
        return Err(format!("{path}: nothing unstaged"));
    }
    let raw = diff_bytes_of_file(dir, file, staged)
        .ok_or_else(|| format!("could not read the diff of {path}"))?;
    let current = hunk_digest(&raw)
        .ok_or_else(|| format!("{path} cannot be staged by hunk; use the whole file"))?;
    if current != req.digest {
        return Err(DIFF_CHANGED.into());
    }
    let patch = build_partial_patch(&raw, &req.hunks, op != WriteOp::Stage)?;
    apply_hunks(dir, op, patch)
}

impl Main {
    /// Stage or unstage `hunks` of the shown diff, or ask before discarding.
    pub(super) fn hunk_write(
        &mut self,
        project: i64,
        op: WriteOp,
        hunks: Vec<HunkPick>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if p.busy || p.pending.is_some() || p.diff.reading {
            return;
        }
        let (Some(sel), Some(digest), Some(model), Some((dir, view))) =
            (&p.diff.sel, p.diff.digest(), p.diff.model(), p.view())
        else {
            return;
        };
        let req = Request {
            op,
            path: sel.path.clone(),
            digest: digest.to_string(),
            hunks,
        };
        if op != WriteOp::Discard {
            self.run_hunk_write(project, req, window, cx);
            return;
        }
        let [one] = req.hunks.as_slice() else {
            // Line-level discard does not exist.
            return;
        };
        let lost = hunk_lost_lines(model, one.index);
        let plan = discard_hunk_plan(&req.path, &lost, dir, &view.status.branch);
        p.pending = Some(Pending {
            plan,
            then: Then::DiscardHunks(req),
        });
        p.alert = None;
        if let Some(f) = &self.git.focus {
            window.focus(f, cx);
        }
        cx.notify();
    }

    /// Runs one hunk write off the UI thread, then clears the line pick and
    /// reads the tab again whatever happened (never retried).
    pub(super) fn run_hunk_write(
        &mut self,
        project: i64,
        req: Request,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some((dir, _)) = p.view() else {
            return;
        };
        let dir = dir.to_string();
        p.busy = true;
        p.alert = None;
        let job = cx.background_executor().spawn({
            let (dir, req) = (dir.clone(), req.clone());
            async move { write(&dir, &req) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = job.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.git.projects.get_mut(&project) {
                    // Busy until the read after it lands, so nothing acts on
                    // the digest from before it.
                    p.reload_after_commit = true;
                    p.alert = done
                        .err()
                        .map(|m| (failure_prefix(req.op, &req.path, &req.hunks, &dir), m));
                    p.diff.clear_lines(cx);
                }
                this.load_git(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// The hunk controls above the diff: one row per hunk with its header and
/// Stage / Discard (unstaged side) or Unstage (staged side), then the lines
/// bar. A tracked file whose diff takes no hunk operations gets the note
/// instead; Conflicts and Untracked get nothing.
pub(super) fn render_controls(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    cx: &App,
) -> Option<AnyElement> {
    let sel = p.diff.sel.as_ref()?;
    if !matches!(sel.section, Section::Staged | Section::Changes) || !p.diff.showing() {
        return None;
    }
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let (Some(_), Some(model)) = (p.diff.digest(), p.diff.model()) else {
        return Some(
            tagged("git-hunk-note".to_string(), NOT_AVAILABLE)
                .role(Role::Label)
                .text_color(muted)
                .child(NOT_AVAILABLE)
                .into_any_element(),
        );
    };
    let staged = sel.section == Section::Staged;
    let off = p.busy || p.pending.is_some() || p.diff.reading;
    let act = |op: WriteOp, hunks: Vec<HunkPick>| -> Option<Handler> {
        if off {
            return None;
        }
        let main = main.clone();
        Some(Box::new(move |window, cx| {
            let hunks = hunks.clone();
            main.update(cx, |m, cx| m.hunk_write(project, op, hunks, window, cx))
                .ok();
        }))
    };
    let path = &sel.path;
    let mut list = div()
        .id("git-hunks")
        .max_h(px(140.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1();
    for h in &model.hunks {
        let i = h.index;
        let n = i + 1;
        let mut row = tagged(format!("git-hunk-{i}"), format!("Hunk {n}: {}", h.header))
            .role(Role::Group)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(muted)
                    .font_family(theme.mono_font_family.clone())
                    .child(h.header.clone()),
            );
        if staged {
            row = row.child(button(
                format!("git-hunk-unstage-{i}"),
                format!("Unstage hunk {n} of {path}"),
                "Unstage hunk",
                false,
                act(WriteOp::Unstage, whole_hunk(i)),
                cx,
            ));
        } else {
            row = row
                .child(button(
                    format!("git-hunk-stage-{i}"),
                    format!("Stage hunk {n} of {path}"),
                    "Stage hunk",
                    false,
                    act(WriteOp::Stage, whole_hunk(i)),
                    cx,
                ))
                .child(button(
                    format!("git-hunk-discard-{i}"),
                    format!("Discard hunk {n} of {path}"),
                    "Discard hunk",
                    true,
                    act(WriteOp::Discard, whole_hunk(i)),
                    cx,
                ));
        }
        list = list.child(row);
    }
    // The bar is always there while lines can be picked, so it never shifts
    // the lines under a drag.
    let keys = p.diff.picked_lines(cx);
    let picks = picks_for(model, &keys);
    let n = keys.len();
    let words = if n == 0 {
        LINES_HINT.to_string()
    } else {
        format!("{} selected", plural(n, "line"))
    };
    let (op, word) = if staged {
        (WriteOp::Unstage, "Unstage")
    } else {
        (WriteOp::Stage, "Stage")
    };
    let on = if n == 0 { None } else { act(op, picks) };
    let clear = (n > 0).then(|| {
        let main = main.clone();
        Box::new(move |_: &mut Window, cx: &mut App| {
            main.update(cx, |m, cx| {
                if let Some(p) = m.git.projects.get_mut(&project) {
                    p.diff.clear_lines(cx);
                }
                cx.notify();
            })
            .ok();
        }) as Handler
    });
    let bar = tagged("git-lines-bar".to_string(), words.clone())
        .role(Role::Group)
        .relative()
        .flex()
        .items_center()
        .gap_2()
        .child(
            tagged("git-lines-count".to_string(), words.clone())
                .role(Role::Label)
                .flex_1()
                .text_color(muted)
                .child(words),
        )
        .child(button(
            format!("git-lines-{}", verb(op)),
            format!("{word} selected lines of {path}"),
            &format!("{word} selected lines"),
            false,
            on,
            cx,
        ))
        .child(button(
            "git-lines-clear".into(),
            "Clear the line selection".into(),
            "Clear",
            false,
            clear,
            cx,
        ))
        // A press on its buttons must not drop the pick they act on.
        .keep_text_selection("git-lines-keep");
    Some(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(list)
            .when(!model.selectable.is_empty(), |d| d.child(bar))
            .into_any_element(),
    )
}
