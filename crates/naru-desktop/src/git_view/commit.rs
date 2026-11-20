//! The Git tab's commit box (task 2931): the rules of the web's
//! `gitCommit.ts` (message composing and splitting, the subject guide, the
//! draft with its amend half, why the button is off, when Amend is offered,
//! the amend confirm plan, the labels) and the write itself, which takes the
//! steps of the web's `POST .../git/commit` route (`api.rs`) on a fresh
//! `core::git::view_of` / `commit_info_of` before the one `core::git::commit`.
//! Pure, no GPUI: `mod.rs` lays it out.

use super::status::{DiscardPlan, plural};
use naru::core::git::{any_staged, commit, commit_info_of, head_of, is_conflicted, view_of};
use naru::core::{GitCommitInfo, GitHeadCommit};

// ---- message ----

/// Subject and body as the two fields hold them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields {
    pub subject: String,
    pub body: String,
}

/// The message git gets: the subject, then a blank line and the body when the
/// body has text (`core::git::normalize_commit_message` does the rest).
pub fn compose_message(subject: &str, body: &str) -> String {
    if body.trim().is_empty() {
        subject.to_string()
    } else {
        format!("{subject}\n\n{body}")
    }
}

/// The fields a whole message loads into: the first line, and what follows
/// the blank separator. CRLF (and a lone CR) reads as LF; trailing whitespace
/// goes.
pub fn split_message(message: &str) -> Fields {
    let text = message.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_end();
    match text.split_once('\n') {
        None => Fields {
            subject: text.to_string(),
            body: String::new(),
        },
        Some((subject, rest)) => Fields {
            subject: subject.to_string(),
            body: rest.strip_prefix('\n').unwrap_or(rest).to_string(),
        },
    }
}

// ---- subject guide ----

pub const SUBJECT_SOFT: usize = 50;
pub const SUBJECT_HARD: usize = 72;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuideLevel {
    Ok,
    Long,
    Over,
}

/// Length in code points against the 50 / 72 convention: `(count, level,
/// "count/50")`. A guide, never a block.
pub fn subject_guide(subject: &str) -> (usize, GuideLevel, String) {
    let count = subject.chars().count();
    let level = if count <= SUBJECT_SOFT {
        GuideLevel::Ok
    } else if count <= SUBJECT_HARD {
        GuideLevel::Long
    } else {
        GuideLevel::Over
    };
    (count, level, format!("{count}/{SUBJECT_SOFT}"))
}

// ---- draft ----

/// An amend draft: the fields typed against HEAD `head`; `on` = the switch is on.
#[derive(Clone, Debug, PartialEq)]
pub struct AmendDraft {
    pub head: String,
    pub subject: String,
    pub body: String,
    pub on: bool,
}

/// One worktree's draft: the ordinary fields and, set aside, the amend ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub subject: String,
    pub body: String,
    pub amend: Option<AmendDraft>,
}

fn blank(subject: &str, body: &str) -> bool {
    subject.trim().is_empty() && body.trim().is_empty()
}

/// Is the amend switch on for this HEAD? An amend draft belongs to the commit
/// it was typed against.
pub fn amending_now(d: &Draft, info: Option<&GitCommitInfo>) -> bool {
    let a = amend_state(info);
    match (&d.amend, info.and_then(|i| i.head.as_ref())) {
        (Some(am), Some(head)) => am.on && a.offered && !a.disabled && am.head == head.hash,
        _ => false,
    }
}

/// The two fields on screen: the amend draft's while amending, else the
/// ordinary ones.
pub fn active_fields(d: &Draft, amending: bool) -> Fields {
    match (&d.amend, amending) {
        (Some(a), true) => Fields {
            subject: a.subject.clone(),
            body: a.body.clone(),
        },
        _ => Fields {
            subject: d.subject.clone(),
            body: d.body.clone(),
        },
    }
}

/// `d` with the on-screen fields set to `f`.
pub fn with_fields(d: &Draft, amending: bool, f: Fields) -> Draft {
    let mut d = d.clone();
    match (&mut d.amend, amending) {
        (Some(a), true) => {
            a.subject = f.subject;
            a.body = f.body;
        }
        _ => {
            d.subject = f.subject;
            d.body = f.body;
        }
    }
    d
}

/// Switch on: the kept amend draft for this HEAD, else HEAD's message. The
/// ordinary fields are untouched.
pub fn start_amend(d: &Draft, head: &GitHeadCommit) -> Draft {
    let mut d = d.clone();
    match &mut d.amend {
        Some(a) if a.head == head.hash => a.on = true,
        _ => {
            let f = split_message(&head.message);
            d.amend = Some(AmendDraft {
                head: head.hash.clone(),
                subject: f.subject,
                body: f.body,
                on: true,
            });
        }
    }
    d
}

/// Switch off: the ordinary draft comes back as it was. The amend text is kept
/// for the same HEAD only when it was edited.
pub fn stop_amend(d: &Draft, head: Option<&GitHeadCommit>) -> Draft {
    let Some(a) = &d.amend else {
        return d.clone();
    };
    let orig = head
        .filter(|h| h.hash == a.head)
        .map(|h| split_message(&h.message));
    let edited = orig.is_none_or(|o| o.subject != a.subject || o.body != a.body);
    Draft {
        subject: d.subject.clone(),
        body: d.body.clone(),
        amend: edited.then(|| AmendDraft {
            on: false,
            ..a.clone()
        }),
    }
}

pub const STALE_AMEND_REASON: &str = "Decide what to do with your earlier amend text first.";

/// The amend draft whose commit is no longer HEAD (it moved while the person
/// was typing), when it is on or holds typed text. While it exists Amend
/// cannot be switched on again.
pub fn stale_amend<'a>(d: &'a Draft, info: Option<&GitCommitInfo>) -> Option<&'a AmendDraft> {
    let a = d.amend.as_ref()?;
    let info = info?;
    if info.head.as_ref().map(|h| h.hash.as_str()) == Some(a.head.as_str()) {
        return None;
    }
    (a.on || !blank(&a.subject, &a.body)).then_some(a)
}

pub fn stale_amend_text(a: &AmendDraft) -> String {
    let short: String = a.head.chars().take(7).collect();
    format!("The last commit changed since you started amending (your text was for {short}).")
}

/// "Use my text for the new commit": the typed text becomes an amend of the
/// current HEAD.
pub fn adopt_stale_amend(d: &Draft, head: &GitHeadCommit) -> Draft {
    let mut d = d.clone();
    if let Some(a) = &mut d.amend {
        a.head = head.hash.clone();
        a.on = true;
    }
    d
}

/// "Discard it": the stale amend text goes; the ordinary draft stays.
pub fn drop_stale_amend(d: &Draft) -> Draft {
    Draft {
        subject: d.subject.clone(),
        body: d.body.clone(),
        amend: None,
    }
}

/// The draft after a commit went through: a plain commit clears everything;
/// an amend keeps the ordinary draft that was set aside.
pub fn after_success(d: &Draft, amended: bool) -> Draft {
    if amended {
        drop_stale_amend(d)
    } else {
        Draft::default()
    }
}

/// Mid merge, cherry-pick or revert the fields start from git's prepared
/// message, once, and only into an empty ordinary draft: typed text wins.
pub fn apply_prepared(d: &Draft, info: &GitCommitInfo) -> Draft {
    match info.prepared_message.as_deref() {
        Some(m) if !m.trim().is_empty() && blank(&d.subject, &d.body) => {
            let f = split_message(m);
            Draft {
                subject: f.subject,
                body: f.body,
                amend: d.amend.clone(),
            }
        }
        _ => d.clone(),
    }
}

// ---- the button ----

pub const IDENTITY_FIX: &str = "git config user.name \"Your Name\" and git config user.email you@example.com (add --global to set it for every repo)";

/// What decides whether the button works.
pub struct StateIn<'a> {
    /// A write (stage, unstage, discard or this commit) is running.
    pub busy: bool,
    /// `None` until the commit info has been read.
    pub info: Option<&'a GitCommitInfo>,
    pub has_conflicts: bool,
    pub staged: usize,
    pub subject: &'a str,
    pub amending: bool,
}

/// Whether the button works, why not (the first reason only), and the lines
/// shown whatever the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct CommitState {
    pub can_commit: bool,
    pub reason: Option<String>,
    pub warnings: Vec<String>,
}

pub fn commit_state(i: &StateIn) -> CommitState {
    let mut warnings = Vec::new();
    if let Some(info) = i.info {
        if info.detached {
            warnings.push("HEAD is detached: this commit will be on no branch.".to_string());
        }
        match info.operation.as_deref() {
            Some(op @ ("merge" | "cherry-pick" | "revert")) => {
                warnings.push(format!("A {op} is in progress: this commit concludes it."))
            }
            Some(op) => warnings.push(format!("A {op} is in progress in this worktree.")),
            None => {}
        }
        if i.amending && info.head_published {
            warnings.push(match info.published_on.as_deref() {
                Some(on) => format!(
                    "The last commit is already on {on}: amending it asks you to confirm first."
                ),
                None => "It could not be checked whether the last commit was pushed: amending it asks you to confirm first.".to_string(),
            });
        }
        if i.amending && info.head.as_ref().is_some_and(|h| h.is_merge) {
            warnings.push(
                "The last commit is a merge commit: amending it asks you to confirm first."
                    .to_string(),
            );
        }
    }
    let no = |reason: String| CommitState {
        can_commit: false,
        reason: Some(reason),
        warnings: warnings.clone(),
    };
    if i.busy {
        return no("Another change is in progress.".into());
    }
    let Some(info) = i.info else {
        return no("Loading commit details…".into());
    };
    if i.has_conflicts {
        return no("Resolve the conflicts first.".into());
    }
    if info.author_name.is_none() || info.author_email.is_none() {
        return no(format!(
            "No git author identity is set. Run {IDENTITY_FIX}."
        ));
    }
    if i.subject.trim().is_empty() {
        return no("Enter a commit message.".into());
    }
    if i.staged == 0 && !i.amending && info.operation.as_deref() != Some("merge") {
        return no("Nothing is staged.".into());
    }
    CommitState {
        can_commit: true,
        reason: None,
        warnings,
    }
}

/// Amend is not offered on an unborn HEAD, is shown but off during an
/// operation, and needs a HEAD commit to start from.
#[derive(Clone, Debug, PartialEq)]
pub struct AmendState {
    pub offered: bool,
    pub disabled: bool,
    pub reason: Option<String>,
}

pub fn amend_state(info: Option<&GitCommitInfo>) -> AmendState {
    let Some(info) = info.filter(|i| !i.unborn && i.head.is_some()) else {
        return AmendState {
            offered: false,
            disabled: true,
            reason: None,
        };
    };
    match info.operation.as_deref() {
        Some(op) => AmendState {
            offered: true,
            disabled: true,
            reason: Some(format!(
                "A {op} is in progress: finish or abort it before amending."
            )),
        },
        None => AmendState {
            offered: true,
            disabled: false,
            reason: None,
        },
    }
}

/// The dialog of an amend that asks first: HEAD is already on a remote
/// branch, it is a merge commit, or both. `None` when neither.
pub fn amend_confirm_plan(
    info: &GitCommitInfo,
    worktree: &str,
    branch: &str,
) -> Option<DiscardPlan> {
    let merge = info.head.as_ref().is_some_and(|h| h.is_merge);
    if !info.head_published && !merge {
        return None;
    }
    let line = info
        .head
        .as_ref()
        .map(|h| format!("{} {}", h.short_hash, split_message(&h.message).subject))
        .unwrap_or_default();
    let mut consequences = Vec::new();
    if info.head_published {
        match info.published_on.as_deref() {
            Some(on) => {
                consequences.push(format!("This commit is already on {on}."));
                consequences.push(format!(
                    "Amending replaces it with a new commit, so {branch} and {on} diverge, and anyone who pulled the old commit keeps it."
                ));
            }
            None => {
                consequences
                    .push("It could not be checked whether this commit was already pushed.".into());
                consequences.push(format!(
                    "If it was, amending replaces it with a new commit, so {branch} and its remote branch diverge, and anyone who pulled the old commit keeps it."
                ));
            }
        }
    }
    if merge {
        consequences.push("This is a merge commit.".into());
        consequences.push(
            "Amending replaces it with a new merge commit of the same parents; anything staged becomes part of the merge itself."
                .into(),
        );
    }
    let title = if !merge {
        "Amend a published commit?"
    } else if info.head_published {
        "Amend a published merge commit?"
    } else {
        "Amend a merge commit?"
    };
    Some(DiscardPlan {
        title: title.into(),
        worktree: worktree.into(),
        branch: branch.into(),
        paths: vec![line.clone()],
        listed: vec![line],
        more: 0,
        consequences,
        confirm_label: "Amend commit".into(),
        irreversible: "This cannot be undone from here.".into(),
    })
}

// ---- labels ----

/// The web's `shortFolder`: a path of more than two segments as `…/a/b`.
pub fn short_folder(path: &str) -> String {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() <= 2 {
        return path.to_string();
    }
    format!("…/{}", segs[segs.len() - 2..].join("/"))
}

/// The button's text: always names what it commits and where.
pub fn button_label(
    worktree: &str,
    amending: bool,
    staged: usize,
    info: Option<&GitCommitInfo>,
) -> String {
    let at = format!("in {}", short_folder(worktree));
    let branch = info
        .and_then(|i| i.branch.as_deref())
        .unwrap_or("detached HEAD");
    if let (true, Some(head)) = (amending, info.and_then(|i| i.head.as_ref())) {
        return format!("Amend last commit {} on {branch} {at}", head.short_hash);
    }
    if staged > 0 {
        format!("Commit {} to {branch} {at}", plural(staged, "file"))
    } else {
        format!("Commit to {branch} {at}")
    }
}

/// "Committed abc1234" / "Amended abc1234".
pub fn success_text(amended: bool, short: &str) -> String {
    format!("{} {short}", if amended { "Amended" } else { "Committed" })
}

/// "Could not commit to main in /path/to/worktree:" (`commitFailurePrefix`).
pub fn failure_prefix(amend: bool, branch: &str, worktree: &str) -> String {
    if amend {
        format!("Could not amend the last commit on {branch} in {worktree}:")
    } else {
        format!("Could not commit to {branch} in {worktree}:")
    }
}

// ---- the write ----

/// The route's 409 for an amend whose HEAD moved (`api.rs` `HEAD_MOVED`).
pub const HEAD_MOVED: &str =
    "HEAD moved since the last commit was loaded. It was reloaded; nothing was committed.";

/// The route's 409 for a changed staged set (`api.rs` `STAGED_CHANGED`).
pub const STAGED_CHANGED: &str =
    "The staged changes changed since they were shown. They were reloaded; nothing was committed.";

/// One commit as the box sends it (the route's body).
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub message: String,
    /// `GitRepoView.staged_digest` of the staged list shown.
    pub staged_digest: String,
    pub amend: bool,
    /// The HEAD shown, required to amend.
    pub expected_head: Option<String>,
    /// The person confirmed amending a published HEAD / a merge commit.
    pub allow_published: bool,
    pub allow_merge: bool,
}

/// The route's steps on a fresh view and commit info of `dir`: the message,
/// conflicts, identity, the amend / nothing-staged rules, a moved HEAD, a
/// changed staged set, an unconfirmed published or merge amend, then the one
/// `git commit`. `Ok` is the new HEAD `(hash, short hash)`; `Err` the message.
pub fn write(dir: &str, req: &Request) -> Result<(String, String), String> {
    let message =
        naru::core::git::normalize_commit_message(&req.message).ok_or("commit message is empty")?;
    if req.amend && req.expected_head.is_none() {
        return Err("expected_head is required to amend".into());
    }
    let (Some(view), Some(info)) = (view_of(dir), commit_info_of(dir)) else {
        return Err(format!("not a git repo: {dir}"));
    };
    if let Some(f) = view.files.iter().find(|f| is_conflicted(f)) {
        return Err(format!(
            "{} has conflicts; resolve it in the terminal, then stage it",
            f.path
        ));
    }
    if info.author_name.is_none() || info.author_email.is_none() {
        return Err("No author identity is set. Run: git config user.name \"Your Name\" and git config user.email you@example.com".into());
    }
    if req.amend {
        if info.head.is_none() {
            return Err("there is no commit to amend".into());
        }
        if let Some(op) = info.operation.as_deref() {
            return Err(format!(
                "A {op} is in progress in this worktree; amend is not available"
            ));
        }
    } else if !any_staged(&view.files) && info.operation.as_deref() != Some("merge") {
        return Err("nothing is staged".into());
    }
    if req.amend && info.head.as_ref().map(|h| &h.hash) != req.expected_head.as_ref() {
        return Err(HEAD_MOVED.into());
    }
    if view.staged_digest != req.staged_digest {
        return Err(STAGED_CHANGED.into());
    }
    if req.amend {
        if info.head_published && !req.allow_published {
            return Err(match info.published_on.as_deref() {
                Some(on) => format!(
                    "The last commit is already on {on}. Amending rewrites published history; confirm to proceed."
                ),
                None => "It could not be checked whether the last commit was pushed. Amending a pushed commit rewrites published history; confirm to proceed.".into(),
            });
        }
        if info.head.as_ref().is_some_and(|h| h.is_merge) && !req.allow_merge {
            return Err("The last commit is a merge commit. Amending replaces it with a new merge commit; confirm to proceed.".into());
        }
    }
    // Check-then-act, as the route does: HEAD and the staged set right
    // before git runs.
    if req.amend && head_of(dir).map(|h| h.0) != req.expected_head {
        return Err(HEAD_MOVED.into());
    }
    if view_of(dir).map(|v| v.staged_digest).as_ref() != Some(&req.staged_digest) {
        return Err(STAGED_CHANGED.into());
    }
    commit(dir, &message, req.amend)?;
    head_of(dir).ok_or_else(|| "the commit ran but HEAD could not be read".into())
}
