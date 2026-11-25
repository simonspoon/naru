//! Plugin manifests and discovery (`docs/plugins.md` section 2): the rules of
//! `naru-plugin.json`, and where manifests come from (bundled, installed under
//! `<home>/plugins`, and the dev paths of `NARU_PLUGIN_DEV_MANIFESTS`).
//! Whether a valid plugin may run is `approval::gate`, not decided here.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use ts_rs::TS;

use super::{CAPABILITIES, PROTOCOL_MAJORS};

/// The manifest file name inside a plugin directory.
pub const MANIFEST_FILE: &str = "naru-plugin.json";

/// `entry[0]` of a bundled manifest that means "this very executable".
pub const NARU_EXE: &str = "$NARU_EXE";

/// Manifests compiled into the binary, as JSON text: the first-party plugins
/// (task 3025). Each runs as `naru plugin-run <id>`, a separate process of
/// this executable, and serves its UI from files embedded in it
/// ([`bundled_ui_lookup`]).
pub const BUNDLED: &[&str] = &[naru_plugin_cc_dashboard::MANIFEST];

/// One embedded UI file of the bundled plugin `id`: the lookup for its
/// `/plugins/<id>/ui/...` route. `None` when `id` is not bundled.
pub fn bundled_ui_lookup(id: &str) -> Option<super::ui::EmbeddedLookup> {
    match id {
        naru_plugin_cc_dashboard::ID => Some(naru_plugin_cc_dashboard::ui_file),
        _ => None,
    }
}

/// What reading one manifest decided, before any process exists.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Ready,
    /// Unreadable or breaks a rule; never started. Carries the reason.
    Invalid(String),
    /// A protocol major core does not accept; never started.
    Incompatible(String),
}

/// A manifest's `ui.page`: the plugin's page at `#/p/<id>`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct PluginUiPage {
    pub title: String,
    /// A file under `ui.dir`.
    pub path: String,
    /// Whether the nav lists the page (default true).
    pub nav: bool,
}

/// A manifest's `ui.panel`: the plugin's dock panel `plugin:<id>`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct PluginUiPanel {
    pub title: String,
    /// A file under `ui.dir`.
    pub path: String,
}

/// A manifest's `ui` section (`docs/plugins.md` sections 2 and 5).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct PluginUi {
    /// The directory of static files, relative to the plugin directory.
    pub dir: String,
    pub page: Option<PluginUiPage>,
    pub panel: Option<PluginUiPanel>,
    /// How long a `ui.call` may take: 1000 to 120000, default 10000.
    pub rpc_timeout_ms: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluginSpec {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The manifest's parent directory: the plugin's cwd. A bundled plugin
    /// has no directory of its own and runs in Naru's home.
    pub dir: PathBuf,
    pub entry: Vec<String>,
    /// The manifest's capabilities, sorted and without duplicates.
    pub permissions: Vec<String>,
    pub bundled: bool,
    /// The manifest's `ui` section; `None` means the plugin has no UI.
    pub ui: Option<PluginUi>,
    pub verdict: Verdict,
}

impl PluginSpec {
    /// `entry[0]` as the program to run: a `./` path is relative to the
    /// plugin directory, `$NARU_EXE` (bundled only) is this executable,
    /// anything else is looked up on `PATH`.
    pub fn program(&self) -> PathBuf {
        match self.entry.first().map(String::as_str) {
            Some(NARU_EXE) if self.bundled => {
                std::env::current_exe().unwrap_or_else(|_| PathBuf::from("naru"))
            }
            Some(first) => match first.strip_prefix("./") {
                Some(rest) => self.dir.join(rest),
                None => PathBuf::from(first),
            },
            None => PathBuf::new(),
        }
    }
}

/// `[a-z][a-z0-9-]{1,31}`. Ids name files (`<id>.log`, `<id>.pid`), so they
/// are held to a safe set.
pub fn valid_id(id: &str) -> bool {
    let mut cs = id.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase())
        && (2..=32).contains(&id.len())
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `MAJOR.MINOR.PATCH`, digits only.
fn valid_semver(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// A relative path with no `..`, root or drive prefix: it stays inside the
/// directory it is joined to.
fn stays_inside(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn string_field<'a>(v: &'a Value, key: &str, at: &str) -> Result<&'a str, String> {
    match v.get(key) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(format!("`{at}{key}` must be a string")),
        None => Err(format!("`{at}{key}` is missing")),
    }
}

/// `ui.page` or `ui.panel`: `{title, path}` (and `nav` for the page).
/// Returns the surface's `(title, path)`, `None` when the manifest has none.
fn check_surface(
    ui: &Value,
    key: &str,
    with_nav: bool,
) -> Result<Option<(String, String)>, String> {
    let Some(s) = ui.get(key) else {
        return Ok(None);
    };
    if !s.is_object() {
        return Err(format!("`ui.{key}` must be an object (at most one)"));
    }
    let at = format!("ui.{key}.");
    let title = string_field(s, "title", &at)?;
    if title.is_empty() {
        return Err(format!("`ui.{key}.title` must not be empty"));
    }
    let path = string_field(s, "path", &at)?;
    if !stays_inside(path) {
        return Err(format!(
            "`ui.{key}.path` must be a relative path inside `ui.dir`"
        ));
    }
    if with_nav && s.get("nav").is_some_and(|n| !n.is_boolean()) {
        return Err("`ui.page.nav` must be true or false".into());
    }
    Ok(Some((title.to_string(), path.to_string())))
}

fn check_ui(ui: &Value) -> Result<PluginUi, String> {
    if !ui.is_object() {
        return Err("`ui` must be an object".into());
    }
    let dir = string_field(ui, "dir", "ui.")?;
    if !stays_inside(dir) {
        return Err("`ui.dir` must be a relative path inside the plugin directory".into());
    }
    let page = check_surface(ui, "page", true)?.map(|(title, path)| PluginUiPage {
        title,
        path,
        nav: ui["page"]
            .get("nav")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    });
    let panel =
        check_surface(ui, "panel", false)?.map(|(title, path)| PluginUiPanel { title, path });
    if let Some(t) = ui.get("rpc_timeout_ms")
        && !t.as_u64().is_some_and(|t| (1000..=120_000).contains(&t))
    {
        return Err("`ui.rpc_timeout_ms` must be an integer from 1000 to 120000".into());
    }
    Ok(PluginUi {
        dir: dir.to_string(),
        page,
        panel,
        rpc_timeout_ms: ui
            .get("rpc_timeout_ms")
            .and_then(Value::as_u64)
            .map_or(10_000, |t| t as u32),
    })
}

/// Applies every rule of the section 2 table to `v`, filling `spec` as the
/// fields pass so a broken manifest still shows what could be read.
fn check(v: &Value, spec: &mut PluginSpec, dir_name: Option<&str>) -> Result<Verdict, String> {
    let id = string_field(v, "id", "")?;
    if !valid_id(id) {
        return Err(format!(
            "`id` {id:?} must match [a-z][a-z0-9-]{{1,31}} (2 to 32 characters)"
        ));
    }
    if let Some(dir) = dir_name
        && dir != id
    {
        return Err(format!("`id` {id:?} must equal the directory name {dir:?}"));
    }
    spec.id = id.to_string();
    spec.name = id.to_string();
    let name = string_field(v, "name", "")?;
    if !(1..=40).contains(&name.chars().count()) {
        return Err("`name` must be 1 to 40 characters".into());
    }
    spec.name = name.to_string();
    let version = string_field(v, "version", "")?;
    spec.version = version.to_string();
    if !valid_semver(version) {
        return Err(format!("`version` {version:?} must be MAJOR.MINOR.PATCH"));
    }
    let protocol = v
        .get("protocol")
        .and_then(Value::as_u64)
        .ok_or("`protocol` must be an integer")?;
    // Before the rules that a later protocol may change.
    if !PROTOCOL_MAJORS.iter().any(|m| u64::from(*m) == protocol) {
        return Ok(Verdict::Incompatible(format!(
            "protocol {protocol} is not accepted (core speaks {PROTOCOL_MAJORS:?})"
        )));
    }
    let entry: Vec<String> = match v.get("entry") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or("`entry` must be an array of strings")?,
        _ => return Err("`entry` must be a non-empty array of strings".into()),
    };
    if entry.first().is_none_or(String::is_empty) {
        return Err("`entry` must be a non-empty array of strings".into());
    }
    if entry[0] == NARU_EXE && !spec.bundled {
        return Err(format!(
            "`entry[0]` {NARU_EXE} is only allowed in a bundled manifest"
        ));
    }
    spec.entry = entry;
    let Some(Value::Array(perms)) = v.get("permissions") else {
        return Err("`permissions` must be an array (it may be empty)".into());
    };
    for p in perms {
        let Some(p) = p.as_str() else {
            return Err("`permissions` must be an array of strings".into());
        };
        if !CAPABILITIES.contains(&p) {
            return Err(format!("unknown permission {p:?}"));
        }
        spec.permissions.push(p.to_string());
    }
    spec.permissions.sort();
    spec.permissions.dedup();
    if let Some(ui) = v.get("ui") {
        spec.ui = Some(check_ui(ui)?);
    }
    Ok(Verdict::Ready)
}

/// Parses manifest `text`. Never fails: a manifest that cannot be used comes
/// back with an `Invalid` or `Incompatible` verdict. `dir_name` is the
/// directory name the `id` must equal (`None` for a bundled manifest) and the
/// id shown when the manifest has none of its own.
fn parse(text: &str, dir: PathBuf, dir_name: Option<&str>, bundled: bool) -> PluginSpec {
    let fallback = dir_name.unwrap_or("bundled").to_string();
    let mut spec = PluginSpec {
        id: fallback.clone(),
        name: fallback,
        version: String::new(),
        dir,
        entry: vec![],
        permissions: vec![],
        bundled,
        ui: None,
        verdict: Verdict::Ready,
    };
    spec.verdict = match serde_json::from_str::<Value>(text) {
        Ok(v) if v.is_object() => check(&v, &mut spec, dir_name).unwrap_or_else(Verdict::Invalid),
        Ok(_) => Verdict::Invalid("the manifest must be a JSON object".into()),
        Err(e) => Verdict::Invalid(format!("not JSON: {e}")),
    };
    spec
}

/// Reads the installed or dev manifest at `path`; the plugin directory is its
/// parent and its name is the id the manifest must carry.
pub fn read_manifest(path: &Path) -> PluginSpec {
    let dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, dir, Some(&dir_name), false),
        Err(e) => {
            let mut spec = parse("", dir, Some(&dir_name), false);
            spec.verdict = Verdict::Invalid(format!("cannot read {}: {e}", path.display()));
            spec
        }
    }
}

/// A bundled manifest. It has no directory: `home` is its cwd.
pub fn bundled_spec(text: &str, home: &Path) -> PluginSpec {
    parse(text, home.to_path_buf(), None, true)
}

/// Where plugin manifests come from. The host keeps one so a rescan looks in
/// the same places.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub home: PathBuf,
    /// Bundled manifests (JSON text).
    pub bundled: Vec<String>,
    /// Extra manifest paths (`NARU_PLUGIN_DEV_MANIFESTS`).
    pub dev: Vec<PathBuf>,
}

impl Sources {
    /// Naru's home, the compiled-in manifests and the dev paths of this
    /// process. The dev variable is honoured only while the home is not the
    /// real one, so it can never add a plugin to a real install.
    pub fn from_env() -> Sources {
        let dev = if crate::core::notify::sandboxed_home() {
            crate::core::env::var("PLUGIN_DEV_MANIFESTS")
                .map(|raw| split_paths(&raw))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Sources {
            home: super::naru_home(),
            bundled: BUNDLED.iter().map(|t| t.to_string()).collect(),
            dev,
        }
    }

    /// Every plugin found: bundled ones first, then `<home>/plugins/<id>/`
    /// (one level, symlinks to directories followed) by name, then the dev
    /// paths. An installed or dev plugin replaces a bundled one with its id,
    /// even when its manifest is invalid (so there is one record per id);
    /// a second non-bundled one with an id already seen is `Invalid`.
    pub fn discover(&self) -> Vec<PluginSpec> {
        let mut found: Vec<PluginSpec> = self
            .bundled
            .iter()
            .map(|t| bundled_spec(t, &self.home))
            .collect();
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(self.home.join("plugins"))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && p.file_name()
                                .is_some_and(|n| !n.to_string_lossy().starts_with('.'))
                    })
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        paths.extend(dirs.into_iter().map(|d| d.join(MANIFEST_FILE)));
        paths.extend(self.dev.iter().cloned());
        let mut seen: Vec<String> = Vec::new();
        for p in paths {
            let mut spec = read_manifest(&p);
            if seen.contains(&spec.id) {
                spec.verdict = Verdict::Invalid(format!("duplicate plugin id {:?}", spec.id));
            } else {
                seen.push(spec.id.clone());
                found.retain(|b| !(b.bundled && b.id == spec.id));
            }
            found.push(spec);
        }
        found
    }
}

/// The dev manifest paths in `raw` (colon-separated, empty parts dropped).
pub fn split_paths(raw: &str) -> Vec<PathBuf> {
    raw.split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(MANIFEST_FILE);
        std::fs::write(&p, body).unwrap();
        p
    }

    /// A valid manifest for `id`, with `patch` applied on top (a `null`
    /// removes the key).
    fn manifest(id: &str, patch: Value) -> String {
        let mut m = json!({
            "id": id, "name": "A plugin", "version": "1.2.3", "protocol": 1,
            "entry": ["./bin/p", "-x"], "permissions": ["projects.read"], "future": 1
        });
        for (k, v) in patch.as_object().unwrap() {
            if v.is_null() {
                m.as_object_mut().unwrap().remove(k);
            } else {
                m[k] = v.clone();
            }
        }
        m.to_string()
    }

    fn verdict_of(patch: Value) -> Verdict {
        let t = tempfile::tempdir().unwrap();
        read_manifest(&write(t.path(), "plug", &manifest("plug", patch))).verdict
    }

    fn invalid_because(patch: Value, needle: &str) {
        match verdict_of(patch.clone()) {
            Verdict::Invalid(why) => assert!(why.contains(needle), "{patch}: {why}"),
            other => panic!("{patch}: expected invalid, got {other:?}"),
        }
    }

    #[test]
    fn a_valid_manifest_is_ready_and_its_entry_resolves() {
        let t = tempfile::tempdir().unwrap();
        let ui = json!({"dir": "ui", "page": {"title": "P", "path": "index.html"},
            "panel": {"title": "Q", "path": "panel.html"}, "rpc_timeout_ms": 5000});
        let p = write(t.path(), "plug", &manifest("plug", json!({"ui": ui})));
        let s = read_manifest(&p);
        assert_eq!(s.verdict, Verdict::Ready);
        assert_eq!((s.id.as_str(), s.name.as_str()), ("plug", "A plugin"));
        assert_eq!(s.permissions, vec!["projects.read".to_string()]);
        assert!(!s.bundled);
        assert_eq!(s.dir, p.parent().unwrap());
        assert_eq!(s.program(), p.parent().unwrap().join("bin/p"));
        let on_path = PluginSpec {
            entry: vec!["node".into()],
            ..s
        };
        assert_eq!(on_path.program(), PathBuf::from("node"));
    }

    #[test]
    fn every_manifest_rule_rejects_what_it_names() {
        invalid_because(json!({"id": null}), "`id` is missing");
        invalid_because(json!({"id": "Bad"}), "`id`");
        invalid_because(json!({"id": "a"}), "`id`");
        invalid_because(json!({"id": "../x"}), "`id`");
        invalid_because(json!({"id": "other"}), "directory name");
        invalid_because(json!({"name": null}), "`name` is missing");
        invalid_because(json!({"name": ""}), "`name`");
        invalid_because(json!({"name": "x".repeat(41)}), "`name`");
        invalid_because(json!({"version": null}), "`version` is missing");
        for bad in [
            "1",
            "1.2",
            "1.2.x",
            "1.2.3.4",
            "v1.2.3",
            "1..3",
            "1.2.3-rc1",
        ] {
            invalid_because(json!({"version": bad}), "MAJOR.MINOR.PATCH");
        }
        invalid_because(json!({"protocol": "1"}), "`protocol`");
        invalid_because(json!({"entry": null}), "`entry`");
        invalid_because(json!({"entry": []}), "`entry`");
        invalid_because(json!({"entry": [""]}), "`entry`");
        invalid_because(json!({"entry": ["a", 2]}), "`entry`");
        invalid_because(json!({"entry": ["$NARU_EXE", "x"]}), "bundled");
        invalid_because(json!({"permissions": null}), "`permissions`");
        invalid_because(json!({"permissions": "cc.read"}), "`permissions`");
        invalid_because(json!({"permissions": [1]}), "`permissions`");
        invalid_because(json!({"permissions": ["cc.read", "root"]}), "\"root\"");
        invalid_because(json!({"ui": "x"}), "`ui` must be an object");
        invalid_because(json!({"ui": {}}), "`ui.dir` is missing");
        for dir in ["", "/abs", "../up", "a/../../up"] {
            invalid_because(json!({"ui": {"dir": dir}}), "`ui.dir`");
        }
        invalid_because(
            json!({"ui": {"dir": "ui", "page": {"title": "", "path": "a.html"}}}),
            "`ui.page.title`",
        );
        invalid_because(
            json!({"ui": {"dir": "ui", "page": {"title": "T", "path": "../a.html"}}}),
            "`ui.page.path`",
        );
        invalid_because(
            json!({"ui": {"dir": "ui", "page": {"title": "T", "path": "a", "nav": "yes"}}}),
            "`ui.page.nav`",
        );
        invalid_because(
            json!({"ui": {"dir": "ui", "panel": [{"title": "T", "path": "a"}]}}),
            "`ui.panel`",
        );
        for t in [999, 120_001] {
            invalid_because(
                json!({"ui": {"dir": "ui", "rpc_timeout_ms": t}}),
                "rpc_timeout_ms",
            );
        }
        // The edges are fine, and so is an empty permission list.
        for t in [1000, 120_000] {
            let ui = json!({"ui": {"dir": "ui", "rpc_timeout_ms": t}, "permissions": []});
            assert_eq!(verdict_of(ui), Verdict::Ready);
        }
    }

    #[test]
    fn unreadable_and_non_json_manifests_are_invalid_and_keep_the_dir_name() {
        let t = tempfile::tempdir().unwrap();
        let junk = read_manifest(&write(t.path(), "junk", "{nope"));
        assert!(matches!(junk.verdict, Verdict::Invalid(_)));
        assert_eq!(junk.id, "junk");
        let list = read_manifest(&write(t.path(), "list", "[]"));
        assert!(matches!(list.verdict, Verdict::Invalid(_)));
        let gone = read_manifest(&t.path().join("nodir").join(MANIFEST_FILE));
        assert!(matches!(&gone.verdict, Verdict::Invalid(w) if w.contains("cannot read")));
        assert_eq!(gone.id, "nodir");
    }

    #[test]
    fn another_protocol_major_is_incompatible_not_invalid() {
        let t = tempfile::tempdir().unwrap();
        let v2 = read_manifest(&write(
            t.path(),
            "plug",
            &manifest(
                "plug",
                json!({"protocol": 2, "permissions": ["from-the-future"]}),
            ),
        ));
        assert!(matches!(v2.verdict, Verdict::Incompatible(_)));
        assert_eq!(v2.name, "A plugin");
    }

    #[test]
    fn permissions_are_sorted_and_deduplicated() {
        let t = tempfile::tempdir().unwrap();
        let p = write(
            t.path(),
            "plug",
            &manifest(
                "plug",
                json!({"permissions": ["tasks.read", "cc.read", "tasks.read"]}),
            ),
        );
        assert_eq!(
            read_manifest(&p).permissions,
            vec!["cc.read".to_string(), "tasks.read".to_string()]
        );
    }

    #[test]
    fn naru_exe_is_allowed_only_in_a_bundled_manifest() {
        let home = tempfile::tempdir().unwrap();
        let text = manifest(
            "plug",
            json!({"entry": ["$NARU_EXE", "plugin-run", "plug"]}),
        );
        let b = bundled_spec(&text, home.path());
        assert_eq!(b.verdict, Verdict::Ready);
        assert!(b.bundled);
        assert_eq!(b.program(), std::env::current_exe().unwrap());
        assert_eq!(b.dir, home.path());
        let t = tempfile::tempdir().unwrap();
        let installed = read_manifest(&write(t.path(), "plug", &text));
        assert!(matches!(installed.verdict, Verdict::Invalid(_)));
        // A bundled manifest is not held to a directory name.
        assert_eq!(
            bundled_spec(&manifest("other", json!({})), home.path()).verdict,
            Verdict::Ready
        );
    }

    #[test]
    fn colon_separated_paths_split() {
        assert_eq!(
            split_paths("/a/x.json::/b/y.json"),
            vec![PathBuf::from("/a/x.json"), PathBuf::from("/b/y.json")]
        );
    }

    #[test]
    fn discovery_finds_installed_and_dev_plugins_and_an_installed_one_replaces_a_bundled_id() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let plugins = home.join("plugins");
        write(&plugins, "zeta", &manifest("zeta", json!({})));
        write(&plugins, "alpha", &manifest("alpha", json!({})));
        write(&plugins, "broken", "{");
        write(&plugins, ".hidden", &manifest("hidden", json!({})));
        std::fs::write(plugins.join("a-file"), "not a directory").unwrap();
        // A symlink to a directory is followed.
        let outside = write(t.path(), "linked", &manifest("linked", json!({})));
        std::os::unix::fs::symlink(outside.parent().unwrap(), plugins.join("linked")).unwrap();
        // The dev path adds one, and repeats another id.
        let dev = write(t.path(), "devp", &manifest("devp", json!({})));
        let dup = write(&t.path().join("x"), "zeta", &manifest("zeta", json!({})));
        let sources = Sources {
            home: home.clone(),
            bundled: vec![
                manifest("zeta", json!({"name": "Bundled zeta"})),
                manifest("keep", json!({})),
            ],
            dev: vec![dev, dup],
        };
        let found = sources.discover();
        let ids: Vec<(&str, bool, bool)> = found
            .iter()
            .map(|s| (s.id.as_str(), s.bundled, s.verdict == Verdict::Ready))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("keep", true, true),
                ("alpha", false, true),
                ("broken", false, false),
                ("linked", false, true),
                ("zeta", false, true),
                ("devp", false, true),
                ("zeta", false, false),
            ]
        );
        let zeta = found.iter().find(|s| s.id == "zeta" && !s.bundled).unwrap();
        assert_eq!(zeta.name, "A plugin");
    }

    #[test]
    fn a_broken_installed_manifest_still_replaces_the_bundled_one_with_its_id() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        write(&home.join("plugins"), "keep", "{");
        let found = Sources {
            home,
            bundled: vec![manifest("keep", json!({}))],
            dev: vec![],
        }
        .discover();
        assert_eq!(found.len(), 1, "one record per id");
        assert!(!found[0].bundled);
        assert!(matches!(found[0].verdict, Verdict::Invalid(_)));
    }
}
