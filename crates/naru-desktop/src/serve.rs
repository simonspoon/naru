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

/// How often [`Serve::stream_lines`] looks at its stop check while idle.
pub const STOP_POLL: Duration = Duration::from_millis(250);

/// Where a chunked body's decoder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChunkState {
    /// Expecting a chunk-size line.
    Size,
    /// This many bytes of chunk data left, then its CRLF.
    Data(usize),
    /// The CRLF after a chunk's data.
    DataEnd,
    Done,
}

impl ChunkState {
    /// Moves what `raw` holds of a chunked body into `out`, keeping a partial
    /// chunk header or terminator in `raw` for the next read.
    fn feed(&mut self, raw: &mut Vec<u8>, out: &mut Vec<u8>) {
        loop {
            match *self {
                ChunkState::Done => return,
                ChunkState::Size => {
                    let Some(at) = raw.windows(2).position(|w| w == b"\r\n") else {
                        return;
                    };
                    let line = String::from_utf8_lossy(&raw[..at]).to_string();
                    raw.drain(..at + 2);
                    let size = line.split(';').next().unwrap_or("").trim();
                    *self = match usize::from_str_radix(size, 16) {
                        Ok(0) | Err(_) => ChunkState::Done,
                        Ok(n) => ChunkState::Data(n),
                    };
                }
                ChunkState::Data(n) => {
                    let take = n.min(raw.len());
                    if take == 0 {
                        return;
                    }
                    out.extend(raw.drain(..take));
                    *self = if take == n {
                        ChunkState::DataEnd
                    } else {
                        ChunkState::Data(n - take)
                    };
                }
                ChunkState::DataEnd => {
                    if raw.len() < 2 {
                        return;
                    }
                    raw.drain(..2);
                    *self = ChunkState::Size;
                }
            }
        }
    }
}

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

    /// `GET <base><path>` as raw bytes (a turn's PNG, say); a non-2xx status
    /// is an error naming the URL.
    pub fn get_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let url = format!("{}{path}", self.base);
        let mut response = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| format!("{url}: {e}"))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("{url}: HTTP {status}"));
        }
        response
            .body_mut()
            .with_config()
            .limit(BODY_CAP)
            .read_to_vec()
            .map_err(|e| format!("{url}: {e}"))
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

    /// `POST <base><path>` with a JSON body, giving up after `timeout` instead
    /// of the global one (a plugin's `ui.call` may run for minutes), and
    /// keeping serve's `error.code` beside its message: `(code, message)`. A
    /// transport failure is `unavailable`; a refusal with no `error` object is
    /// `error`.
    pub fn post_coded(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, (String, String)> {
        let url = format!("{}{path}", self.base);
        let down = |e: String| ("unavailable".to_string(), format!("{url}: {e}"));
        let mut response = self
            .agent
            .post(&url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| down(e.to_string()))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(BODY_CAP)
            .read_to_string()
            .map_err(|e| down(e.to_string()))?;
        let json = serde_json::from_str::<Value>(&text);
        if (200..300).contains(&status) {
            return match json {
                Ok(v) => Ok(v),
                Err(_) if text.trim().is_empty() => Ok(Value::Null),
                Err(e) => Err(("error".to_string(), format!("{url}: not JSON: {e}"))),
            };
        }
        let error = json.ok().map(|v| v["error"].clone());
        let field = |k: &str| {
            error
                .as_ref()
                .and_then(|e| e[k].as_str())
                .map(str::to_string)
        };
        Err((
            field("code").unwrap_or_else(|| "error".to_string()),
            field("message").unwrap_or_else(|| format!("{url}: HTTP {status}: {text}")),
        ))
    }

    /// `PUT <base><path>` with a JSON body, parsed as JSON (a board's ink
    /// state, task 2984).
    pub fn put(&self, path: &str, body: &Value) -> Result<Value, String> {
        let url = format!("{}{path}", self.base);
        answer(
            &url,
            self.agent
                .put(&url)
                .header("Content-Type", "application/json")
                .send(body.to_string()),
        )
    }

    /// `GET <base><path>` read line by line as it arrives (an NDJSON body that
    /// may stay open): `on_line` gets each non-blank line and answers whether
    /// to go on. Returns when the body ends, `on_line` says stop, or
    /// `should_stop` turns true, which is checked at least every
    /// [`STOP_POLL`] even while no data arrives (so a quiet run's reader
    /// does not outlive the screen that wanted it). A non-2xx status is an
    /// error as in [`Serve::get`]. Blocks, so run it on its own thread.
    ///
    /// A small HTTP/1.1 client over a `TcpStream` with a read timeout, since
    /// `ureq` has no per-read one: serve is plain http on loopback, the
    /// request is `Connection: close`, and the body may be chunked.
    pub fn stream_lines(
        &self,
        path: &str,
        should_stop: impl Fn() -> bool,
        mut on_line: impl FnMut(&str) -> bool,
    ) -> Result<(), String> {
        use std::io::{ErrorKind, Read, Write};
        use std::net::ToSocketAddrs;
        let url = format!("{}{path}", self.base);
        let host = self
            .base
            .strip_prefix("http://")
            .ok_or_else(|| format!("{url}: only http:// is supported"))?;
        let addr = host
            .to_socket_addrs()
            .map_err(|e| format!("{url}: {e}"))?
            .next()
            .ok_or_else(|| format!("{url}: no address"))?;
        let mut conn = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("{url}: {e}"))?;
        conn.set_read_timeout(Some(STOP_POLL))
            .map_err(|e| format!("{url}: {e}"))?;
        write!(
            conn,
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/x-ndjson\r\nConnection: close\r\n\r\n"
        )
        .map_err(|e| format!("{url}: {e}"))?;
        let mut raw: Vec<u8> = Vec::new();
        let mut head: Option<(u16, bool)> = None;
        let mut chunks = ChunkState::Size;
        let mut body: Vec<u8> = Vec::new();
        let mut eof = false;
        let mut buf = [0u8; 8192];
        loop {
            if should_stop() {
                return Ok(());
            }
            match conn.read(&mut buf) {
                Ok(0) => eof = true,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("{url}: {e}")),
            }
            if head.is_none()
                && let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let text = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                let status = text
                    .lines()
                    .next()
                    .and_then(|l| l.split(' ').nth(1))
                    .and_then(|c| c.parse::<u16>().ok())
                    .ok_or_else(|| format!("{url}: not an HTTP response"))?;
                let chunked = text
                    .lines()
                    .any(|l| l.starts_with("transfer-encoding:") && l.contains("chunked"));
                raw.drain(..at + 4);
                head = Some((status, chunked));
            }
            let Some((status, chunked)) = head else {
                if eof {
                    return Err(format!("{url}: connection closed before a response"));
                }
                continue;
            };
            if chunked {
                chunks.feed(&mut raw, &mut body);
            } else {
                body.append(&mut raw);
            }
            if !(200..300).contains(&status) {
                // An error body is read whole, then reported like `get` does.
                if eof || chunks == ChunkState::Done {
                    let text = String::from_utf8_lossy(&body).to_string();
                    let message = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                        .unwrap_or(text);
                    return Err(format!("{url}: HTTP {status}: {message}"));
                }
                continue;
            }
            while let Some(at) = body.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = body.drain(..=at).collect();
                let line = String::from_utf8_lossy(&line);
                let text = line.trim_end_matches(['\r', '\n']);
                if !text.trim().is_empty() && !on_line(text) {
                    return Ok(());
                }
            }
            if eof || chunks == ChunkState::Done {
                // A last line the server did not terminate.
                let rest = String::from_utf8_lossy(&body).to_string();
                if !rest.trim().is_empty() {
                    on_line(rest.trim_end_matches(['\r', '\n']));
                }
                return Ok(());
            }
        }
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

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

    /// A server that answers `head` then each of `parts` (pausing between),
    /// then holds the socket open until the returned flag is set.
    fn open_stub(
        head: &'static str,
        parts: Vec<&'static str>,
    ) -> (String, Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let release = Arc::new(AtomicBool::new(false));
        let r = release.clone();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = stream.read(&mut req);
            stream.write_all(head.as_bytes()).unwrap();
            for part in parts {
                stream.write_all(part.as_bytes()).unwrap();
                stream.flush().unwrap();
                std::thread::sleep(Duration::from_millis(30));
            }
            while !r.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        (base, release, handle)
    }

    #[test]
    fn an_idle_open_body_returns_within_a_second_of_the_stop() {
        let (base, release, server) = open_stub(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            vec!["6\r\n{\"a\"}\n\r\n"],
        );
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, seen) = (stop.clone(), Arc::new(Mutex::new(Vec::new())));
        let sink = seen.clone();
        let reader = std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let out = Serve::new(&base).stream_lines(
                "/stream",
                || flag.load(Ordering::SeqCst),
                |l| {
                    sink.lock().unwrap().push(l.to_string());
                    true
                },
            );
            (out, started.elapsed())
        });
        // The line arrives, then the body goes quiet; the reader is still blocked.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "no line");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(!reader.is_finished());
        let cancelled = std::time::Instant::now();
        stop.store(true, Ordering::SeqCst);
        let (out, _) = reader.join().unwrap();
        assert!(cancelled.elapsed() < Duration::from_secs(1));
        assert_eq!(out, Ok(()));
        assert_eq!(*seen.lock().unwrap(), ["{\"a\"}"]);
        release.store(true, Ordering::SeqCst);
        server.join().unwrap();
    }

    #[test]
    fn a_chunked_body_split_anywhere_is_read_whole() {
        let (base, release, server) = open_stub(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            vec!["4\r\nab", "c\n\r\n", "2\r\nde", "\r\n0\r\n\r\n"],
        );
        let mut got = Vec::new();
        Serve::new(&base)
            .stream_lines(
                "/s",
                || false,
                |l| {
                    got.push(l.to_string());
                    true
                },
            )
            .unwrap();
        assert_eq!(got, ["abc", "de"]);
        release.store(true, Ordering::SeqCst);
        server.join().unwrap();
    }

    #[test]
    fn stream_lines_hands_over_each_line_and_stops_when_told() {
        let (base, server) = stub("200 OK", "{\"a\":1}\n\n{\"a\":2}\r\n{\"a\":3}");
        let mut got = Vec::new();
        Serve::new(&base)
            .stream_lines(
                "/stream",
                || false,
                |l| {
                    got.push(l.to_string());
                    true
                },
            )
            .unwrap();
        server.join().unwrap();
        // Blank lines are skipped, a final unterminated line still arrives.
        assert_eq!(got, ["{\"a\":1}", "{\"a\":2}", "{\"a\":3}"]);

        let (base, server) = stub("200 OK", "x\ny\nz\n");
        let mut got = Vec::new();
        Serve::new(&base)
            .stream_lines(
                "/stream",
                || false,
                |l| {
                    got.push(l.to_string());
                    got.len() < 2
                },
            )
            .unwrap();
        server.join().unwrap();
        assert_eq!(got, ["x", "y"]);

        let (base, server) = stub(
            "404 Not Found",
            r#"{"error":{"code":"not_found","message":"no such run"}}"#,
        );
        let err = Serve::new(&base)
            .stream_lines("/stream", || false, |_| true)
            .unwrap_err();
        server.join().unwrap();
        assert!(
            err.contains("HTTP 404") && err.contains("no such run"),
            "{err}"
        );
    }
}
