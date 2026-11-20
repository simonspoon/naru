//! The dev guard (task 2892): a debug build never opens the person's real
//! data. Same rule as the `dev-env-guard` hook (`naru::core::dev_guard`,
//! `docs/dev-env.md`), applied to the paths this process would really open
//! rather than to a command line: the db and the naru home must both sit
//! outside the real data locations, and serve must not be the real install's
//! port. A release build is the real app and is never guarded.

use std::path::{Path, PathBuf};

/// The port of the real install's `naru serve` (launchd `com.naru.serve`).
pub const REAL_SERVE_PORT: u16 = 7777;

/// The port of the real install's `naru-audio` (launchd `com.naru.audio`).
pub const REAL_AUDIO_PORT: u16 = 7870;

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

/// `Err(why)` when this is a debug build and the config file the Settings
/// screen would read or write (`core::config::config_file`, which
/// `NARU_CONFIG_FILE` can move apart from the naru home that [`check`]
/// guards) is a real data location.
pub fn check_config() -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    let home = std::env::home_dir().ok_or("no home directory")?;
    config_problem(&naru::core::config::config_file(), &home).map_or(Ok(()), Err)
}

/// `Err(why)` when this is a debug build and `url` is the real install's serve
/// (:7777). The Settings screen's serve calls (read the running serve's
/// settings, restart it) check this first, whoever started the process.
pub fn check_serve(url: &str) -> Result<(), String> {
    if cfg!(debug_assertions) && serve_port(url) == Some(REAL_SERVE_PORT) {
        return Err(format!(
            "{url} is the real install's serve; a dev build never touches it. Run scripts/dev-desktop.sh (docs/dev-env.md)"
        ));
    }
    Ok(())
}

/// `Err(why)` when this is a debug build and `url` is the real naru-audio
/// daemon (:7870, `audio::DEFAULT_URL`). `config::audio_url()` falls back to it
/// when neither `NARU_AUDIO_URL` nor the config names another, so every audio
/// call the Settings screen makes (the voice library, the connection test, the
/// loaded-models poll, the speech and listen lists) checks this first.
pub fn check_audio(url: &str) -> Result<(), String> {
    if cfg!(debug_assertions) && serve_port(url) == Some(REAL_AUDIO_PORT) {
        return Err(format!(
            "{url} is the real naru-audio daemon; a dev build never touches it. Run scripts/dev-desktop.sh (docs/dev-env.md)"
        ));
    }
    Ok(())
}

/// [`check_audio`] on the address in force (`config::audio_url()`).
pub fn check_audio_config() -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    check_audio(&naru::core::config::audio_url()?)
}

/// Why a dev build must not touch the config file `file`, or `None`.
pub fn config_problem(file: &Path, home: &Path) -> Option<String> {
    real_location(file, home).then(|| {
        format!(
            "the config file {} is a real data location; a dev build never touches the real install. Run scripts/dev-desktop.sh (docs/dev-env.md)",
            file.display()
        )
    })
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

    #[test]
    fn a_config_file_in_the_real_home_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join(".naru")).unwrap();
        assert!(config_problem(&home.join(".naru/config.json"), &home).is_some());
        assert!(config_problem(&home.join(".mesa/config.json"), &home).is_some());
        // A legacy plain-file config at ~/.mesa is the real one too.
        assert!(config_problem(&home.join(".mesa"), &home).is_some());
        assert!(config_problem(&tmp.path().join("dev/config.json"), &home).is_none());
        assert!(config_problem(&home.join(".naru-dev/config.json"), &home).is_none());
    }

    #[test]
    fn the_real_audio_daemon_is_refused_in_a_debug_build() {
        for url in [
            "http://127.0.0.1:7870",
            "http://127.0.0.1:7870/",
            "127.0.0.1:7870",
            "http://localhost:7870/v1/audio/speaker/people",
            "http://u:p@[::1]:7870",
        ] {
            assert!(check_audio(url).is_err(), "{url}");
        }
        for url in [
            "http://127.0.0.1:7871",
            "http://127.0.0.1:7770",
            "http://x/",
            "",
        ] {
            assert!(check_audio(url).is_ok(), "{url}");
        }
        assert_eq!(naru::core::audio::DEFAULT_URL, "http://127.0.0.1:7870");
        assert!(check_audio(naru::core::audio::DEFAULT_URL).is_err());
        // The serve check still guards its own port only.
        assert!(check_serve("http://127.0.0.1:7870").is_ok());
        assert!(check_serve("http://127.0.0.1:7777").is_err());
    }
}
