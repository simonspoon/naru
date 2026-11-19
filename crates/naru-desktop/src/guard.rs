//! The dev guard (task 2892): a debug build never opens the person's real
//! data. Same rule as the `dev-env-guard` hook (`naru::core::dev_guard`,
//! `docs/dev-env.md`), applied to the paths this process would really open
//! rather than to a command line: the db and the naru home must both sit
//! outside the real data locations, and serve must not be the real install's
//! port. A release build is the real app and is never guarded.

use std::path::{Path, PathBuf};

/// The port of the real install's `naru serve` (launchd `com.naru.serve`).
pub const REAL_SERVE_PORT: u16 = 7777;

/// `p` resolved and lower-cased. Symlinks are resolved through the deepest
/// ancestor that exists, so a db file that has not been created yet still
/// compares equal under a symlinked parent (`/var` → `/private/var`, or a
/// link pointing into the real data); a dangling link is followed by hand,
/// since SQLite would create the file where it points. The default macOS
/// filesystem ignores case and the real data dir is spelled `Application
/// Support/Naru` on some installs, so the comparison ignores case too;
/// refusing a path that differs from a real one only by case costs nothing.
/// `/System/Volumes/Data/Users/…` is the same directory as `/Users/…`.
fn canon(p: &Path) -> PathBuf {
    let lower = resolve(p, 0).to_string_lossy().to_lowercase();
    PathBuf::from(
        lower
            .strip_prefix("/system/volumes/data/")
            .map_or(lower.clone(), |rest| format!("/{rest}")),
    )
}

fn resolve(p: &Path, depth: u8) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut missing = Vec::new();
    let mut at = abs.as_path();
    loop {
        let rest = |base: PathBuf| {
            missing
                .iter()
                .rev()
                .fold(base, |path, name| path.join(name))
        };
        if let Ok(real) = at.canonicalize() {
            return rest(real);
        }
        // Does not resolve but is a link: dangling. Follow it one step.
        if depth < 16
            && let Ok(target) = at.read_link()
        {
            let target = at.parent().map_or(target.clone(), |dir| dir.join(&target));
            return resolve(&rest(target), depth + 1);
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                at = parent;
            }
            _ => return abs.clone(),
        }
    }
}

/// Whether `path` is, or is inside, one of the real data locations under the
/// account home `home`.
pub fn real_location(path: &Path, home: &Path) -> bool {
    let path = canon(path);
    let home = canon(home);
    [
        home.join("library/application support/naru"),
        home.join("library/application support/mesa"),
        home.join(".naru"),
        home.join(".mesa"),
    ]
    .iter()
    .any(|real| path.starts_with(real))
}

/// Why a dev build must not start with this db, naru home and serve URL, or
/// `None` when all three are safe.
pub fn problem(db: &Path, naru_home: &Path, serve_url: &str, home: &Path) -> Option<String> {
    if real_location(db, home) {
        return Some(format!(
            "the database {} is a real data location",
            db.display()
        ));
    }
    if real_location(naru_home, home) {
        return Some(format!(
            "the naru home {} is a real data location",
            naru_home.display()
        ));
    }
    if serve_port(serve_url) == Some(REAL_SERVE_PORT) {
        return Some(format!("{serve_url} is the real install's serve"));
    }
    None
}

/// The port an `http://host:port/…` URL names, if it names one.
fn serve_port(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host_port.rsplit_once(':')?.1.parse().ok()
}

/// `Err(why)` when this process is a debug build whose environment resolves
/// to the real data or the real serve. Reads the same variables `naru` does.
pub fn check() -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    let home = std::env::home_dir().ok_or("no home directory")?;
    match problem(
        &naru::core::default_db_path(),
        &naru::core::config::dot_dir_in(&home),
        &crate::serve::base_url(),
        &home,
    ) {
        Some(why) => Err(format!(
            "{why}; a dev build never touches the real install. Run scripts/dev-desktop.sh (docs/dev-env.md)"
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_under_a_symlinked_real_dir_is_still_real() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join(".naru")).unwrap();
        // The db does not exist yet, and `link` reaches the real dir.
        std::os::unix::fs::symlink(home.join(".naru"), tmp.path().join("link")).unwrap();
        assert!(real_location(&tmp.path().join("link/new/naru.db"), &home));
        assert!(real_location(&home.join(".naru/naru.db"), &home));
        assert!(!real_location(&tmp.path().join("dev/naru.db"), &home));
        // A dangling link: SQLite would create the db where it points.
        std::os::unix::fs::symlink(home.join(".naru/later.db"), tmp.path().join("dangling.db"))
            .unwrap();
        assert!(real_location(&tmp.path().join("dangling.db"), &home));
        std::os::unix::fs::symlink("home/.naru/rel.db", tmp.path().join("relative.db")).unwrap();
        assert!(real_location(&tmp.path().join("relative.db"), &home));
        // The home itself reached through a link.
        std::os::unix::fs::symlink(&home, tmp.path().join("h2")).unwrap();
        assert!(real_location(
            &home.join(".naru/naru.db"),
            &tmp.path().join("h2")
        ));
    }

    #[test]
    fn real_locations_are_refused_and_dev_ones_pass() {
        let h = Path::new("/h");
        let dev = "http://127.0.0.1:7771";
        // (db, naru home, serve url, refused)
        let cases = [
            ("/h/.naru-dev/naru.db", "/h/.naru-dev", dev, false),
            ("/tmp/x/naru.db", "/tmp/x", dev, false),
            ("/tmp/x/naru.db", "/tmp/x", "http://127.0.0.1:17777/", false),
            // The acceptance case: NARU_HOME=~/.naru.
            ("/h/.naru-dev/naru.db", "/h/.naru", dev, true),
            ("/h/.naru-dev/naru.db", "/h/.mesa", dev, true),
            ("/h/.naru-dev/naru.db", "/h/.naru/sub", dev, true),
            // Nothing set: both resolve to the real install.
            (
                "/h/Library/Application Support/naru/naru.db",
                "/h/.naru",
                dev,
                true,
            ),
            (
                "/h/Library/Application Support/mesa/mesa.db",
                "/tmp/x",
                dev,
                true,
            ),
            ("/h/.naru/naru.db", "/tmp/x", dev, true),
            // However the directory is spelled on disk.
            (
                "/h/Library/Application Support/Naru/naru.db",
                "/tmp/x",
                dev,
                true,
            ),
            ("/tmp/x/naru.db", "/h/.Naru", dev, true),
            ("/tmp/x/naru.db", "/tmp/x", "http://127.0.0.1:7777", true),
            ("/tmp/x/naru.db", "/tmp/x", "http://localhost:7777/", true),
            ("/tmp/x/naru.db", "/tmp/x", "http://127.0.0.1:7777?x", true),
            ("/tmp/x/naru.db", "/tmp/x", "http://127.0.0.1:7777#x", true),
            ("/tmp/x/naru.db", "/tmp/x", "http://127.0.0.1:07777", true),
            (
                "/tmp/x/naru.db",
                "/tmp/x",
                "http://u:p@[::1]:7777/api",
                true,
            ),
            ("/tmp/x/naru.db", "/tmp/x", "127.0.0.1:7777", true),
            ("/tmp/x/naru.db", "/tmp/x", "http://[::1]:7771/", false),
            // The firmlink spelling of the same directory.
            ("/System/Volumes/Data/h/.naru/naru.db", "/tmp/x", dev, true),
        ];
        for (db, home, url, refused) in cases {
            assert_eq!(
                problem(Path::new(db), Path::new(home), url, h).is_some(),
                refused,
                "{db} {home} {url}"
            );
        }
    }
}
