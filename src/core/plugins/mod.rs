//! The plugin host (naru task 3022, `docs/plugins.md`): a third thin surface
//! over `core`, beside `cli.rs` and `api.rs`. It starts, watches and restarts
//! out-of-process plugins and speaks length-prefixed MessagePack to them over
//! one local socket. The supervisor (spawn, watch, restart) is core of this
//! surface; what answers a plugin's request, `host::dispatch`, is the thin
//! part and holds no business logic. Manifests, discovery and the approval
//! rule are `manifest` and `approval` (task 3023).

pub mod approval;
pub mod codec;
pub mod host;
pub mod manifest;
pub(crate) mod transport;
pub mod ui;

use std::path::{Path, PathBuf};

pub use approval::PluginApproval;

/// The protocol majors core accepts (`docs/plugins.md`, "Versioning").
pub const PROTOCOL_MAJORS: &[u32] = &[1];

/// Every capability name of the design's section 4 table: what a manifest's
/// `permissions` may name.
pub const CAPABILITIES: &[&str] = &[
    "cc.read",
    "cc.assign",
    "projects.read",
    "tasks.read",
    "tasks.write",
    "kb.read",
    "kb.write",
    "llm.run",
    "agents.read",
    "agents.control",
    "pty.spawn",
    "fs.project",
];

/// Naru's home directory, as `config::dot_dir_in` resolves it for this
/// process (`NARU_HOME` verbatim when set).
pub fn naru_home() -> PathBuf {
    let account = directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    crate::core::config::dot_dir_in(&account)
}

/// `<home>/run/plugins.lock`: held by the one host of this home. While held
/// it contains `{"pid":…,"port":…}`, which is how the CLI finds the serve.
pub fn lock_path(home: &Path) -> PathBuf {
    home.join("run").join("plugins.lock")
}

/// The port of the serve that holds the host lock of `home`, `None` when no
/// host is running there. The CLI's only way to reach a running host.
pub fn running_serve_port(home: &Path) -> Option<u16> {
    let path = lock_path(home);
    let f = std::fs::OpenOptions::new().read(true).open(&path).ok()?;
    match f.try_lock_shared() {
        // Nobody holds it exclusively: no host. Dropping `f` releases ours.
        Ok(()) => None,
        Err(std::fs::TryLockError::WouldBlock) => {
            let text = std::fs::read_to_string(&path).ok()?;
            let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
            u16::try_from(v.get("port")?.as_u64()?).ok()
        }
        Err(std::fs::TryLockError::Error(_)) => None,
    }
}

/// One request to the serve at `127.0.0.1:<port>`: `(status, body)`, or why
/// it could not be made. The CLI's only route to a running host.
pub fn serve_request(method: &str, port: u16, path: &str) -> Result<(u16, String), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .http_status_as_error(false)
        .proxy(None)
        .max_redirects(0)
        .build()
        .into();
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut response = if method == "POST" {
        agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send("{}")
    } else {
        agent.get(&url).call()
    }
    .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    Ok((status, body))
}
