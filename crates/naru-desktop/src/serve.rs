//! A small HTTP client for `naru serve` (task 2892). Only what stays in
//! serve goes through it: live sessions, leases, pushes, listen and audio.
//! Everything else the app reads and writes through [`crate::data`], the same
//! `core` calls the CLI makes.
//!
//! `ureq` with no default features, as in `naru::core::audio`: plain HTTP to
//! a loopback server, no TLS, no proxy. Calls block, so run them off the main
//! thread (`cx.background_spawn`).

use serde_json::Value;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const BODY_CAP: u64 = 16 * 1024 * 1024;

/// `NARU_SERVE_URL` (or `MESA_SERVE_URL`), else the real install's serve.
/// `scripts/dev-desktop.sh` sets it to the dev serve on :7771.
pub fn base_url() -> String {
    naru::core::env::var("SERVE_URL")
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", crate::guard::REAL_SERVE_PORT))
}

#[derive(Clone)]
pub struct Serve {
    base: String,
    agent: ureq::Agent,
}

impl Serve {
    pub fn new(base: &str) -> Serve {
        Serve {
            base: base.trim_end_matches('/').to_string(),
            agent: ureq::Agent::config_builder()
                .timeout_global(Some(TIMEOUT))
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .build()
                .into(),
        }
    }

    pub fn from_env() -> Serve {
        Serve::new(&base_url())
    }

    /// The base URL, without a trailing slash.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// `GET <base><path>`, parsed as JSON. `path` starts with `/`.
    pub fn get(&self, path: &str) -> Result<Value, String> {
        let url = format!("{}{path}", self.base);
        answer(&url, self.agent.get(&url).call())
    }

    /// `POST <base><path>` with a JSON body (serve refuses a mutating request
    /// without `Content-Type: application/json`), parsed as JSON.
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let url = format!("{}{path}", self.base);
        answer(
            &url,
            self.agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send(body.to_string()),
        )
    }

    /// `DELETE <base><path>`, parsed as JSON (serve's Content-Type gate
    /// covers every mutating method, so it is sent with no body too).
    pub fn delete(&self, path: &str) -> Result<Value, String> {
        let url = format!("{}{path}", self.base);
        answer(
            &url,
            self.agent
                .delete(&url)
                .header("Content-Type", "application/json")
                .call(),
        )
    }
}

/// A 2xx body as JSON (an empty one is `null`); anything else is an error
/// naming the URL, carrying serve's own `error.message` when it sent one.
fn answer(
    url: &str,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, String> {
    let mut response = response.map_err(|e| format!("{url}: {e}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(BODY_CAP)
        .read_to_string()
        .map_err(|e| format!("{url}: {e}"))?;
    let json = if body.trim().is_empty() {
        Ok(Value::Null)
    } else {
        serde_json::from_str::<Value>(&body)
    };
    if !(200..300).contains(&status) {
        let message = json
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
            .unwrap_or(body);
        return Err(format!("{url}: HTTP {status}: {message}"));
    }
    json.map_err(|e| format!("{url}: not JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A one-request HTTP server answering `status` + `body`; returns its
    /// base URL and a handle yielding the request it received.
    fn stub(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            // Headers, then as many body bytes as Content-Length names.
            loop {
                let n = stream.read(&mut buf).unwrap();
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, got)) = text.split_once("\r\n\r\n") {
                    let want = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if got.len() >= want {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request).to_string()
        });
        (base, handle)
    }

    #[test]
    fn get_parses_json_and_post_sends_a_json_body() {
        let (base, server) = stub("200 OK", r#"{"session":null}"#);
        let got = Serve::new(&format!("{base}/")).get("/api/live").unwrap();
        assert_eq!(got, serde_json::json!({"session": null}));
        assert!(server.join().unwrap().starts_with("GET /api/live HTTP/1.1"));

        let (base, server) = stub("200 OK", r#"{"ok":true}"#);
        let got = Serve::new(&base)
            .post(
                "/api/live/speaker",
                &serde_json::json!({"client": "desktop"}),
            )
            .unwrap();
        assert_eq!(got["ok"], true);
        let request = server.join().unwrap().to_ascii_lowercase();
        assert!(
            request.starts_with("post /api/live/speaker http/1.1"),
            "{request}"
        );
        assert!(
            request.contains("content-type: application/json"),
            "{request}"
        );
        assert!(request.ends_with(r#"{"client":"desktop"}"#), "{request}");
    }

    #[test]
    fn an_error_status_carries_serves_message_and_a_dead_server_names_the_url() {
        let (base, server) = stub(
            "409 Conflict",
            r#"{"error":{"code":"conflict","message":"a live session is already active"}}"#,
        );
        let err = Serve::new(&base).get("/api/live").unwrap_err();
        server.join().unwrap();
        assert!(err.contains("HTTP 409"), "{err}");
        assert!(err.contains("a live session is already active"), "{err}");

        // Bound then dropped: nothing listens there.
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let err = Serve::new(&dead).get("/api/live").unwrap_err();
        assert!(err.starts_with(&format!("{dead}/api/live: ")), "{err}");
    }
}
