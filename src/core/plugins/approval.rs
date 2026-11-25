//! Approvals (`docs/plugins.md` section 4): what the person allowed an
//! installed plugin, and the one rule that follows from it. A plugin runs iff
//! it is valid, enabled and its manifest permissions are all approved.
//!
//! The functions here are the only logic; the rows live behind `Store`. The
//! host calls them and then moves the process, the CLI calls them directly
//! when no serve is running.

use std::collections::HashMap;

use serde::{Serialize, Serializer};

use super::manifest::{PluginSpec, Verdict};
use crate::core::store::{Error, Result, Store};

/// A row of `plugin_approvals`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginApproval {
    pub plugin_id: String,
    /// Sorted: the union of everything approved so far.
    pub permissions: Vec<String>,
    pub version: String,
    pub approved_at: String,
}

/// What the database says about one plugin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Standing {
    pub approval: Option<PluginApproval>,
    pub disabled: bool,
}

/// The `approved` field of a plugin record: `true`, `false` or `"bundled"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approved {
    No,
    Yes,
    Bundled,
}

impl Serialize for Approved {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Approved::No => s.serialize_bool(false),
            Approved::Yes => s.serialize_bool(true),
            Approved::Bundled => s.serialize_str("bundled"),
        }
    }
}

/// Whether a plugin may be started, and if not why not.
#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    Invalid(String),
    Incompatible(String),
    Disabled,
    /// Carries the permissions the manifest has that were never approved.
    NeedsApproval(Vec<String>),
    Run,
}

impl Standing {
    fn approved_permissions(&self) -> &[String] {
        self.approval.as_ref().map_or(&[], |a| &a.permissions)
    }
}

/// The manifest permissions that are not approved yet. A bundled plugin
/// carries the trust of core itself, so it has none.
pub fn new_permissions(spec: &PluginSpec, standing: &Standing) -> Vec<String> {
    if spec.bundled {
        return Vec::new();
    }
    let approved = standing.approved_permissions();
    spec.permissions
        .iter()
        .filter(|p| !approved.contains(p))
        .cloned()
        .collect()
}

pub fn approved(spec: &PluginSpec, standing: &Standing) -> Approved {
    if spec.bundled {
        Approved::Bundled
    } else if standing.approval.is_some() && new_permissions(spec, standing).is_empty() {
        Approved::Yes
    } else {
        Approved::No
    }
}

/// The running rule. A plugin is never started before this says `Run`.
pub fn gate(spec: &PluginSpec, standing: &Standing) -> Gate {
    match &spec.verdict {
        Verdict::Invalid(why) => return Gate::Invalid(why.clone()),
        Verdict::Incompatible(why) => return Gate::Incompatible(why.clone()),
        Verdict::Ready => {}
    }
    if standing.disabled {
        return Gate::Disabled;
    }
    let new = new_permissions(spec, standing);
    if new.is_empty() && (spec.bundled || standing.approval.is_some()) {
        Gate::Run
    } else {
        Gate::NeedsApproval(new)
    }
}

/// The approval state of every plugin that has any.
pub fn standings(store: &Store) -> Result<HashMap<String, Standing>> {
    let mut out: HashMap<String, Standing> = HashMap::new();
    for a in store.plugin_approvals()? {
        let id = a.plugin_id.clone();
        out.entry(id).or_default().approval = Some(a);
    }
    for id in store.plugin_disabled_ids()? {
        out.entry(id).or_default().disabled = true;
    }
    Ok(out)
}

/// Approves `spec`'s manifest permissions: stored as the union with what was
/// approved before. An invalid or incompatible plugin cannot be approved, and
/// a bundled one has nothing to approve.
pub fn approve(store: &mut Store, spec: &PluginSpec) -> Result<PluginApproval> {
    match &spec.verdict {
        Verdict::Invalid(why) => {
            return Err(Error::Validation(format!(
                "plugin {:?} is invalid and cannot be approved: {why}",
                spec.id
            )));
        }
        Verdict::Incompatible(why) => {
            return Err(Error::Validation(format!(
                "plugin {:?} is incompatible and cannot be approved: {why}",
                spec.id
            )));
        }
        Verdict::Ready => {}
    }
    if spec.bundled {
        return Err(Error::Validation(format!(
            "plugin {:?} is bundled and approved implicitly",
            spec.id
        )));
    }
    store.approve_plugin(&spec.id, &spec.version, &spec.permissions)
}

/// Deletes the approval. A bundled plugin has none, so this is a
/// `validation` error that points at `disable`.
pub fn revoke(store: &mut Store, spec: &PluginSpec) -> Result<()> {
    if spec.bundled {
        return Err(Error::Validation(format!(
            "plugin {:?} is bundled and has no approval to revoke: use `naru plugin disable {}`",
            spec.id, spec.id
        )));
    }
    store.revoke_plugin(&spec.id)?;
    Ok(())
}

pub fn set_disabled(store: &mut Store, spec: &PluginSpec, disabled: bool) -> Result<()> {
    store.set_plugin_disabled(&spec.id, disabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(perms: &[&str], bundled: bool) -> PluginSpec {
        PluginSpec {
            id: "plug".into(),
            name: "Plug".into(),
            version: "1.0.0".into(),
            dir: ".".into(),
            entry: vec!["x".into()],
            permissions: perms.iter().map(|p| p.to_string()).collect(),
            bundled,
            ui: None,
            verdict: Verdict::Ready,
        }
    }

    fn temp_store() -> (Store, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        (store, dir)
    }

    fn standing_of(store: &Store) -> Standing {
        standings(store).unwrap().remove("plug").unwrap_or_default()
    }

    #[test]
    fn a_first_install_needs_approval_and_approval_persists_across_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        let s = spec(&["projects.read", "tasks.read"], false);
        {
            let mut store = Store::open(&db).unwrap();
            assert_eq!(
                gate(&s, &standing_of(&store)),
                Gate::NeedsApproval(vec!["projects.read".into(), "tasks.read".into()])
            );
            approve(&mut store, &s).unwrap();
            assert_eq!(gate(&s, &standing_of(&store)), Gate::Run);
        }
        let store = Store::open(&db).unwrap();
        let st = standing_of(&store);
        assert_eq!(gate(&s, &st), Gate::Run);
        assert_eq!(approved(&s, &st), Approved::Yes);
        assert_eq!(st.approval.unwrap().version, "1.0.0");
    }

    #[test]
    fn an_empty_permission_list_still_needs_one_approval() {
        let (mut store, _d) = temp_store();
        let s = spec(&[], false);
        assert_eq!(gate(&s, &standing_of(&store)), Gate::NeedsApproval(vec![]));
        approve(&mut store, &s).unwrap();
        assert_eq!(gate(&s, &standing_of(&store)), Gate::Run);
    }

    #[test]
    fn widened_permissions_need_approval_and_approve_stores_the_union() {
        let (mut store, _d) = temp_store();
        approve(&mut store, &spec(&["projects.read"], false)).unwrap();
        let wider = spec(&["projects.read", "tasks.read"], false);
        assert_eq!(
            gate(&wider, &standing_of(&store)),
            Gate::NeedsApproval(vec!["tasks.read".into()])
        );
        assert_eq!(approved(&wider, &standing_of(&store)), Approved::No);
        approve(&mut store, &wider).unwrap();
        assert_eq!(gate(&wider, &standing_of(&store)), Gate::Run);
        // A different one entirely: the union keeps both.
        let other = spec(&["cc.read"], false);
        assert_eq!(
            gate(&other, &standing_of(&store)),
            Gate::NeedsApproval(vec!["cc.read".into()])
        );
        approve(&mut store, &other).unwrap();
        assert_eq!(
            standing_of(&store).approval.unwrap().permissions,
            vec!["cc.read", "projects.read", "tasks.read"]
        );
    }

    #[test]
    fn narrowed_permissions_run_without_a_prompt_and_do_not_shrink_the_stored_list() {
        let (mut store, _d) = temp_store();
        approve(&mut store, &spec(&["projects.read", "tasks.read"], false)).unwrap();
        let narrower = spec(&["projects.read"], false);
        assert_eq!(gate(&narrower, &standing_of(&store)), Gate::Run);
        // Approving the narrower manifest again leaves the stored list whole.
        approve(&mut store, &narrower).unwrap();
        assert_eq!(
            standing_of(&store).approval.unwrap().permissions,
            vec!["projects.read", "tasks.read"]
        );
        // Going back to the wider set does not prompt.
        assert_eq!(
            gate(
                &spec(&["projects.read", "tasks.read"], false),
                &standing_of(&store)
            ),
            Gate::Run
        );
    }

    #[test]
    fn bundled_runs_unapproved_cannot_be_revoked_but_can_be_disabled() {
        let (mut store, _d) = temp_store();
        let b = spec(&["cc.read"], true);
        assert_eq!(gate(&b, &Standing::default()), Gate::Run);
        assert_eq!(approved(&b, &Standing::default()), Approved::Bundled);
        let err = revoke(&mut store, &b).unwrap_err();
        assert_eq!(err.code(), "validation");
        assert!(err.to_string().contains("disable"), "{err}");
        assert_eq!(approve(&mut store, &b).unwrap_err().code(), "validation");
        assert!(store.plugin_approvals().unwrap().is_empty());
        set_disabled(&mut store, &b, true).unwrap();
        assert_eq!(gate(&b, &standing_of(&store)), Gate::Disabled);
        set_disabled(&mut store, &b, false).unwrap();
        assert_eq!(gate(&b, &standing_of(&store)), Gate::Run);
    }

    #[test]
    fn revoke_deletes_the_row_and_invalid_or_incompatible_cannot_be_approved() {
        let (mut store, _d) = temp_store();
        let s = spec(&["tasks.read"], false);
        approve(&mut store, &s).unwrap();
        revoke(&mut store, &s).unwrap();
        assert!(matches!(
            gate(&s, &standing_of(&store)),
            Gate::NeedsApproval(_)
        ));
        revoke(&mut store, &s).unwrap();
        for verdict in [
            Verdict::Invalid("x".into()),
            Verdict::Incompatible("y".into()),
        ] {
            let bad = PluginSpec {
                verdict,
                ..s.clone()
            };
            assert_eq!(approve(&mut store, &bad).unwrap_err().code(), "validation");
            assert!(store.plugin_approval("plug").unwrap().is_none());
        }
    }

    #[test]
    fn disabled_wins_over_everything_but_invalid() {
        let s = spec(&["tasks.read"], false);
        let st = Standing {
            approval: None,
            disabled: true,
        };
        assert_eq!(gate(&s, &st), Gate::Disabled);
        let bad = PluginSpec {
            ui: None,
            verdict: Verdict::Invalid("x".into()),
            ..s
        };
        assert_eq!(gate(&bad, &st), Gate::Invalid("x".into()));
    }
}
