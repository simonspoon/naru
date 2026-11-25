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
pub const MANIFEST: &str = r#"{"id":"cc-dashboard","name":"Dashboard","version":"1.0.0","protocol":1,"entry":["$NARU_EXE","plugin-run","cc-dashboard"],"permissions":["cc.read","cc.assign","projects.read"],"ui":{"dir":"ui","page":{"title":"Dashboard","path":"index.html","nav":true},"panel":{"title":"Dashboard","path":"index.html"},"rpc_timeout_ms":120000}}"#;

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
    let out = rt.block_on(naru_plugin_client::run_from_env(
        env!("CARGO_PKG_VERSION"),
        relay,
    ));
    // Handler tasks and the writer are already aborted; do not wait on anything else.
    rt.shutdown_background();
    out.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru_plugin_client::client::Env;
    use naru_plugin_client::codec::{Decoded, Message, read_message, write_message};
    use serde_json::json;

    #[test]
    fn manifest_version_is_the_crate_version() {
        let m: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(m["id"], ID);
    }

    #[test]
    fn ui_file_refuses_unsafe_paths() {
        for bad in [
            "",
            "..",
            "../index.html",
            "assets/../index.html",
            "/index.html",
            "./index.html",
            "a//b",
            "assets\\app.js",
            "index.html\0",
        ] {
            assert!(ui_file(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn allowed_is_exactly_the_eleven_methods() {
        assert_eq!(
            ALLOWED,
            [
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
            ]
        );
    }

    #[tokio::test]
    async fn ui_call_forwards_nested_nulls_intact_and_refuses_others() {
        let (mine, mut c) = tokio::io::duplex(1 << 16);
        let env = Env {
            socket: String::new(),
            token: "t".into(),
            id: ID.into(),
        };
        let h =
            tokio::spawn(
                async move { naru_plugin_client::serve_stream(mine, &env, "1", relay).await },
            );
        let Decoded::Msg(Message::Hello { .. }) = read_message(&mut c).await.unwrap() else {
            panic!("no hello")
        };
        let welcome = Message::Welcome {
            proto: 1,
            core: "x".into(),
            granted: vec![],
            max_frame: 1 << 20,
        };
        write_message(&mut c, &welcome).await.unwrap();

        let params = json!({"session_id": "s", "agent_id": null, "project_id": null});
        let call = |id, method: &str| Message::Req {
            id,
            m: "ui.call".into(),
            p: Some(json!({"method": method, "params": params})),
        };
        write_message(&mut c, &call(1, "cc.session")).await.unwrap();
        let Decoded::Msg(Message::Req { id, m, p }) = read_message(&mut c).await.unwrap() else {
            panic!("no forwarded req")
        };
        assert_eq!((m.as_str(), p.as_ref()), ("cc.session", Some(&params)));
        write_message(&mut c, &Message::res_ok(id, json!({"ok": 1})))
            .await
            .unwrap();
        let Decoded::Msg(reply) = read_message(&mut c).await.unwrap() else {
            panic!("no reply")
        };
        assert_eq!(reply.into_result().unwrap(), (1, Ok(json!({"ok": 1}))));

        // A method off the list never reaches core.
        write_message(&mut c, &call(2, "tasks.delete"))
            .await
            .unwrap();
        let Decoded::Msg(reply) = read_message(&mut c).await.unwrap() else {
            panic!("no reply")
        };
        let (rid, r) = reply.into_result().unwrap();
        assert_eq!((rid, r.unwrap_err().code.as_str()), (2, "usage"));
        drop(c);
        let _ = h.await;
    }
}
