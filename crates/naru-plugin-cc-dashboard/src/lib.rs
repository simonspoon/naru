//! Naru's first-party CC Dashboard plugin (naru task 3025, `docs/plugins.md`
//! section 8). It computes nothing and holds no state: each `ui.call` from the
//! page whose method is on [`ALLOWED`] is sent to core as that same method
//! with the same params, and core's answer, `ok` or `err`, is relayed
//! unchanged. Core's capability check (`cc.read`, `cc.assign`, `projects.read`
//! from the manifest) is what grants or refuses each one.
//!
//! The crate also carries the manifest text and the page's files
//! (`frontend/dist-plugins/cc-dashboard`, built by `npm --prefix frontend run
//! build`) so the `naru` binary can bundle both.

use naru_plugin_client::client::HandlerResult;
use naru_plugin_client::codec::ErrBody;
use serde_json::Value;

/// The bundled manifest (`docs/plugins.md` section 2). The long rpc timeout is
/// because the first dashboard call syncs the transcript index.
pub const MANIFEST: &str = r#"{"id":"cc-dashboard","name":"CC Dashboard","version":"1.0.0","protocol":1,"entry":["$NARU_EXE","plugin-run","cc-dashboard"],"permissions":["cc.read","cc.assign","projects.read"],"ui":{"dir":"ui","page":{"title":"CC Dashboard","path":"index.html","nav":true},"rpc_timeout_ms":120000}}"#;

/// The plugin's id.
pub const ID: &str = "cc-dashboard";

/// The methods a `ui.call` may relay: the ten the page uses plus
/// `cc.assignments`. Anything else is a `usage` error and never reaches core.
pub const ALLOWED: &[&str] = &[
    "cc.dashboard",
    "cc.project_dashboard",
    "cc.scorecard",
    "cc.live",
    "cc.usage",
    "cc.session",
    "cc.session_graph",
    "cc.node_text",
    "cc.assignments",
    "cc.assign",
    "projects.list",
];

#[derive(rust_embed::RustEmbed)]
#[folder = "../../frontend/dist-plugins/cc-dashboard"]
struct Ui;

/// One file of the page by its `/`-separated path under the UI root (for
/// example `index.html`, `assets/app.js`), or `None`. A path with an empty,
/// `.` or `..` part, a backslash or a NUL is never looked up.
pub fn ui_file(rel: &str) -> Option<Vec<u8>> {
    if rel.is_empty()
        || rel.contains(['\0', '\\'])
        || rel
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return None;
    }
    Ui::get(rel).map(|f| f.data.into_owned())
}

/// What a `ui.call`'s params ask for, relayed to core. `Err(usage)` for a
/// malformed call or a method outside [`ALLOWED`].
async fn relay(core: naru_plugin_client::Core, m: String, p: Value) -> HandlerResult {
    if m != "ui.call" {
        return Err(ErrBody::new("usage", format!("unknown method {m:?}")));
    }
    let method = p
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| ErrBody::new("usage", "ui.call needs a string `method`"))?;
    if !ALLOWED.contains(&method) {
        return Err(ErrBody::new(
            "usage",
            format!("method {method:?} is not available to this plugin"),
        ));
    }
    let params = match p.get("params") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.clone()),
    };
    core.call(method, params).await
}

/// Runs the plugin: connects from the `NARU_PLUGIN_*` variables and serves
/// until core says `shutdown` or the socket closes. Blocks; builds its own
/// runtime. `Err` is the text to print before exiting non-zero.
pub fn run() -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let out = rt.block_on(naru_plugin_client::run_from_env("1.0.0", relay));
    // Handler tasks and the writer are already aborted; do not wait on anything else.
    rt.shutdown_background();
    out.map_err(|e| e.to_string())
}
