//! The plugin list of task 3022: the dev manifests named by
//! `NARU_PLUGIN_DEV_MANIFESTS` (colon-separated paths to `naru-plugin.json`).
//! Only `id`, `version`, `protocol` and `entry` are read; discovery, the full
//! manifest rules and approvals are task 3023.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::PROTOCOL_MAJORS;

/// What reading one manifest decided, before any process exists.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Ready,
    /// Unreadable or breaks a rule; never started. Carries the reason.
    Invalid(String),
    /// A protocol major core does not accept; never started.
    Incompatible(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluginSpec {
    pub id: String,
    pub version: String,
    /// The manifest's parent directory: the plugin's cwd.
    pub dir: PathBuf,
    pub entry: Vec<String>,
    pub verdict: Verdict,
}

impl PluginSpec {
    /// `entry[0]` as the program to run: a `./` path is relative to the
    /// plugin directory, anything else is looked up on `PATH`.
    pub fn program(&self) -> PathBuf {
        match self.entry.first().map(String::as_str) {
            Some(first) => match first.strip_prefix("./") {
                Some(rest) => self.dir.join(rest),
                None => PathBuf::from(first),
            },
            None => PathBuf::new(),
        }
    }
}

/// Ids name files (`<id>.log`, `<id>.pid`), so they are held to a safe set.
fn valid_id(id: &str) -> bool {
    let mut cs = id.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase())
        && id.len() <= 32
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Reads the manifest at `path`. Never fails: a manifest that cannot be
/// used comes back with an `Invalid` or `Incompatible` verdict.
pub fn read_manifest(path: &Path) -> PluginSpec {
    let dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let fallback_id = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let invalid = |id: String, version: String, entry: Vec<String>, why: String| PluginSpec {
        id,
        version,
        dir: dir.clone(),
        entry,
        verdict: Verdict::Invalid(why),
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            return invalid(
                fallback_id,
                String::new(),
                vec![],
                format!("cannot read {}: {e}", path.display()),
            );
        }
    };
    let v: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            return invalid(
                fallback_id,
                String::new(),
                vec![],
                format!("{} is not JSON: {e}", path.display()),
            );
        }
    };
    let str_of = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let id = str_of("id").unwrap_or_else(|| fallback_id.clone());
    let version = str_of("version").unwrap_or_default();
    let entry: Vec<String> = v
        .get("entry")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let entry_len = v.get("entry").and_then(Value::as_array).map(Vec::len);
    let problem = if str_of("id").is_none() {
        Some("`id` is missing".to_string())
    } else if !valid_id(&id) {
        Some(format!(
            "`id` {id:?} must match [a-z][a-z0-9-]* and be at most 32 characters"
        ))
    } else if version.is_empty() {
        Some("`version` is missing".to_string())
    } else if entry.is_empty() || entry_len != Some(entry.len()) || entry[0].is_empty() {
        Some("`entry` must be a non-empty array of strings".to_string())
    } else if v.get("protocol").and_then(Value::as_u64).is_none() {
        Some("`protocol` must be an integer".to_string())
    } else {
        None
    };
    // An unusable id must not reach a file name; fall back to the directory.
    let id = if valid_id(&id) { id } else { fallback_id };
    if let Some(why) = problem {
        return invalid(id, version, entry, why);
    }
    let protocol = v.get("protocol").and_then(Value::as_u64).unwrap_or(0);
    let verdict = if PROTOCOL_MAJORS.iter().any(|m| u64::from(*m) == protocol) {
        Verdict::Ready
    } else {
        Verdict::Incompatible(format!(
            "protocol {protocol} is not accepted (core speaks {PROTOCOL_MAJORS:?})"
        ))
    };
    PluginSpec {
        id,
        version,
        dir,
        entry,
        verdict,
    }
}

/// The specs for `paths`; a second manifest with an id already seen is
/// `Invalid` rather than silently replacing the first.
pub fn read_manifests(paths: &[PathBuf]) -> Vec<PluginSpec> {
    let mut out: Vec<PluginSpec> = Vec::new();
    for p in paths {
        let mut spec = read_manifest(p);
        if out.iter().any(|s| s.id == spec.id) {
            spec.verdict = Verdict::Invalid(format!("duplicate plugin id {:?}", spec.id));
        }
        out.push(spec);
    }
    out
}

/// The dev manifest paths in `raw` (colon-separated, empty parts dropped).
pub fn split_paths(raw: &str) -> Vec<PathBuf> {
    raw.split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The dev manifests of this process: `NARU_PLUGIN_DEV_MANIFESTS`, honoured
/// only while the home is not the real one so it can never widen a real
/// install.
pub fn dev_specs() -> Vec<PluginSpec> {
    if !crate::core::notify::sandboxed_home() {
        return Vec::new();
    }
    let Some(raw) = crate::core::env::var("PLUGIN_DEV_MANIFESTS") else {
        return Vec::new();
    };
    read_manifests(&split_paths(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("naru-plugin.json");
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn a_valid_manifest_is_ready_and_its_entry_resolves() {
        let t = tempfile::tempdir().unwrap();
        let p = write(
            t.path(),
            "echo",
            r#"{"id":"echo","version":"1.0.0","protocol":1,"entry":["./bin/echo","-x"],"future":1}"#,
        );
        let s = read_manifest(&p);
        assert_eq!(s.verdict, Verdict::Ready);
        assert_eq!(s.dir, p.parent().unwrap());
        assert_eq!(s.program(), p.parent().unwrap().join("bin/echo"));
        let on_path = PluginSpec {
            entry: vec!["node".into()],
            ..s
        };
        assert_eq!(on_path.program(), PathBuf::from("node"));
    }

    #[test]
    fn bad_manifests_are_invalid_and_other_majors_incompatible() {
        let t = tempfile::tempdir().unwrap();
        let junk = read_manifest(&write(t.path(), "junk", "{nope"));
        assert!(matches!(junk.verdict, Verdict::Invalid(_)));
        assert_eq!(junk.id, "junk");
        let no_entry = read_manifest(&write(
            t.path(),
            "ne",
            r#"{"id":"ne","version":"1.0.0","protocol":1,"entry":[]}"#,
        ));
        assert!(matches!(no_entry.verdict, Verdict::Invalid(_)));
        let evil = read_manifest(&write(
            t.path(),
            "evil",
            r#"{"id":"../x","version":"1.0.0","protocol":1,"entry":["a"]}"#,
        ));
        assert!(matches!(evil.verdict, Verdict::Invalid(_)));
        assert_eq!(evil.id, "evil");
        let v2 = read_manifest(&write(
            t.path(),
            "v2",
            r#"{"id":"v2","version":"1.0.0","protocol":2,"entry":["./a"]}"#,
        ));
        assert!(matches!(v2.verdict, Verdict::Incompatible(_)));
    }

    #[test]
    fn colon_separated_paths_split_and_duplicates_are_flagged() {
        assert_eq!(
            split_paths("/a/x.json::/b/y.json"),
            vec![PathBuf::from("/a/x.json"), PathBuf::from("/b/y.json")]
        );
        let t = tempfile::tempdir().unwrap();
        let body = r#"{"id":"same","version":"1.0.0","protocol":1,"entry":["./a"]}"#;
        let a = write(t.path(), "one", body);
        let b = write(t.path(), "two", body);
        let specs = read_manifests(&[a, b]);
        assert_eq!(specs[0].verdict, Verdict::Ready);
        assert!(matches!(specs[1].verdict, Verdict::Invalid(_)));
    }
}
