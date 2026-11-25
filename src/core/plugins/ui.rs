//! Serving a plugin's UI files (naru task 3024, `docs/plugins.md` section 5):
//! the one path chokepoint, the content type and ETag of a file, the CSP of
//! a response and the tail of a log. `api.rs` only moves the results into a
//! response.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::core::files::safe_path;

/// One file of a plugin's `ui.dir`, read.
#[derive(Debug)]
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// A strong validator, already quoted.
    pub etag: String,
}

/// Where a plugin's UI files are read from: its `ui.dir` on disk, or, for a
/// bundled plugin, files embedded in the binary. Both go through the same
/// rules (`..`, absolute paths and a missing file or directory are `None`)
/// and yield the same [`Asset`], so the route's headers do not differ.
/// Reads one embedded file by its `/`-separated path.
pub type EmbeddedLookup = fn(&str) -> Option<Vec<u8>>;

#[derive(Debug, Clone)]
pub enum UiFiles {
    /// `<plugin dir>/<ui.dir>`, not yet checked to exist.
    Dir(std::path::PathBuf),
    /// A bundled plugin's embedded files, looked up by `/`-separated path.
    Embedded(EmbeddedLookup),
}

impl UiFiles {
    pub fn read(&self, rel: &str) -> Option<Asset> {
        match self {
            UiFiles::Dir(root) => read_asset(root, rel),
            UiFiles::Embedded(lookup) => {
                if rel.is_empty()
                    || rel.contains(['\0', '\\'])
                    || rel
                        .split('/')
                        .any(|p| p.is_empty() || p == "." || p == "..")
                {
                    return None;
                }
                let bytes = lookup(rel)?;
                Some(Asset {
                    mime: mime_for(rel),
                    etag: etag_of(&bytes),
                    bytes,
                })
            }
        }
    }
}

/// A file larger than this is not served (a UI is static code and media).
const MAX_ASSET: u64 = 32 * 1024 * 1024;

/// Reads `rel` from `ui_root`, or `None` when it is not a regular file that
/// stays inside the root: `..`, an absolute path and a symlink leaving the
/// directory all resolve through [`safe_path`] to `None`, as does a missing
/// file or a directory. `rel` of `""` is a directory, so `None`.
pub fn read_asset(ui_root: &Path, rel: &str) -> Option<Asset> {
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let path = safe_path(ui_root.to_str()?, rel)?;
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ASSET {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    Some(Asset {
        mime: mime_for(rel),
        etag: etag_of(&bytes),
        bytes,
    })
}

/// The strong ETag of some bytes: a quoted prefix of their SHA-256.
pub fn etag_of(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Whether an `If-None-Match` value names `etag` (a list, `*` and weak
/// prefixes included).
pub fn etag_matches(if_none_match: &str, etag: &str) -> bool {
    if_none_match.split(',').any(|t| {
        let t = t.trim();
        t == "*" || t.strip_prefix("W/").unwrap_or(t) == etag
    })
}

/// Content type from the final extension. Unknown is `octet-stream`: the CSP
/// `sandbox` and `nosniff` keep an odd file inert.
pub fn mime_for(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// A Host header value that may be written into a CSP source: letters,
/// digits, `.`, `-`, `:` and the brackets of an IPv6 literal. Anything else
/// (a `;`, a space, a quote) could add a directive.
pub fn host_is_csp_safe(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

/// The CSP of every UI file response (`docs/plugins.md` section 5).
pub fn csp(scheme: &str, host: &str, id: &str) -> String {
    let ui = format!("{scheme}://{host}/plugins/{id}/ui/");
    let sdk = format!("{scheme}://{host}/plugins/sdk.js");
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src {ui} {sdk}; \
         style-src {ui} 'unsafe-inline'; img-src {ui} data: blob:; font-src {ui} data:; \
         media-src {ui} data: blob:; connect-src 'none'; form-action 'none'; base-uri 'none'"
    )
}

/// The last `n` lines of `text` as one string (no trailing newline added).
pub fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree() -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("ui");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("index.html"), "<p>hi</p>").unwrap();
        fs::write(root.join("sub/app.js"), "1").unwrap();
        fs::write(t.path().join("secret.txt"), "s").unwrap();
        (t, root)
    }

    #[test]
    fn serves_a_file_and_a_nested_file() {
        let (_t, root) = tree();
        let a = read_asset(&root, "index.html").unwrap();
        assert_eq!(a.bytes, b"<p>hi</p>");
        assert_eq!(a.mime, "text/html; charset=utf-8");
        assert!(a.etag.starts_with('"') && a.etag.ends_with('"'));
        let n = read_asset(&root, "sub/app.js").unwrap();
        assert_eq!(n.mime, "text/javascript; charset=utf-8");
    }

    #[test]
    fn refuses_traversal_absolute_and_missing() {
        let (t, root) = tree();
        assert!(read_asset(&root, "../secret.txt").is_none());
        assert!(read_asset(&root, "sub/../../secret.txt").is_none());
        let abs = t.path().join("secret.txt");
        assert!(read_asset(&root, abs.to_str().unwrap()).is_none());
        assert!(read_asset(&root, "nope.html").is_none());
        assert!(read_asset(&root, "").is_none());
        assert!(read_asset(&root, "sub").is_none(), "a directory");
        assert!(read_asset(&root, "a\0b").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink_leaving_the_dir_and_keeps_one_inside() {
        let (t, root) = tree();
        std::os::unix::fs::symlink(t.path().join("secret.txt"), root.join("out.txt")).unwrap();
        std::os::unix::fs::symlink(t.path(), root.join("outdir")).unwrap();
        std::os::unix::fs::symlink(root.join("index.html"), root.join("in.html")).unwrap();
        assert!(read_asset(&root, "out.txt").is_none());
        assert!(read_asset(&root, "outdir/secret.txt").is_none());
        assert!(read_asset(&root, "in.html").is_some());
    }

    #[test]
    fn embedded_files_follow_the_same_rules_as_disk_ones() {
        fn lookup(rel: &str) -> Option<Vec<u8>> {
            (rel == "index.html" || rel == "assets/a.js").then(|| rel.as_bytes().to_vec())
        }
        let ui = UiFiles::Embedded(lookup);
        let a = ui.read("index.html").unwrap();
        assert_eq!(
            (a.mime, a.etag.clone()),
            ("text/html; charset=utf-8", etag_of(b"index.html"))
        );
        assert_eq!(
            ui.read("assets/a.js").unwrap().mime,
            "text/javascript; charset=utf-8"
        );
        for bad in [
            "",
            "/index.html",
            "../index.html",
            "assets/../index.html",
            "a\\b",
            "x\0y",
            "nope.html",
            "assets",
        ] {
            assert!(ui.read(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn etag_matching() {
        let e = etag_of(b"x");
        assert!(etag_matches(&e, &e));
        assert!(etag_matches(&format!("\"zz\", W/{e}"), &e));
        assert!(etag_matches("*", &e));
        assert!(!etag_matches("\"zz\"", &e));
        assert_ne!(etag_of(b"x"), etag_of(b"y"));
    }

    #[test]
    fn csp_names_the_ui_and_sdk_sources() {
        let c = csp("http", "localhost:7771", "echo");
        assert!(c.starts_with("sandbox allow-scripts; default-src 'none'; "));
        assert!(c.contains(
            "script-src http://localhost:7771/plugins/echo/ui/ http://localhost:7771/plugins/sdk.js;"
        ));
        assert!(c.contains("connect-src 'none'; form-action 'none'; base-uri 'none'"));
    }

    #[test]
    fn host_filter_refuses_directive_injection() {
        assert!(host_is_csp_safe("localhost:7771"));
        assert!(host_is_csp_safe("[::1]:7771"));
        assert!(!host_is_csp_safe("a; script-src *"));
        assert!(!host_is_csp_safe(""));
    }

    #[test]
    fn tail() {
        assert_eq!(tail_lines("a\nb\nc\n", 2), "b\nc");
        assert_eq!(tail_lines("a\nb", 10), "a\nb");
        assert_eq!(tail_lines("", 5), "");
    }
}
