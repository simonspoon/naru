//! A small async plugin client (`docs/plugins.md` section 1): hello/welcome,
//! then one reader loop that answers pings, leaves on `shutdown` or on EOF or
//! a socket error, ignores `cancel` and events, hands each inbound `req` to a
//! handler task and routes each `res` to the caller that is waiting on it.
//! Requests to core and inbound requests interleave freely: every request id
//! is allocated here and waits in a pending map.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::codec::{CodecError, Decoded, ErrBody, Message, read_message, write_message};

/// The protocol major this client speaks.
pub const PROTO: u32 = 1;

/// What a request ends in: core's (or the handler's) `ok`, or an `{code, message}`.
pub type HandlerResult = Result<Value, ErrBody>;

#[derive(Debug)]
pub enum ClientError {
    /// A `NARU_PLUGIN_*` variable is missing.
    Env(String),
    /// Connecting or the handshake failed.
    Handshake(String),
    /// The stream broke after the handshake.
    Codec(CodecError),
    /// This platform has no client transport yet.
    Unsupported(&'static str),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Env(v) => write!(f, "{v} is not set"),
            ClientError::Handshake(m) => write!(f, "handshake failed: {m}"),
            ClientError::Codec(e) => write!(f, "{e}"),
            ClientError::Unsupported(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// The `NARU_PLUGIN_*` variables the host sets on a plugin process.
#[derive(Debug, Clone)]
pub struct Env {
    pub socket: String,
    pub token: String,
    pub id: String,
}

impl Env {
    pub fn from_env() -> Result<Env, ClientError> {
        let var = |k: &str| std::env::var(k).map_err(|_| ClientError::Env(k.to_string()));
        Ok(Env {
            socket: var("NARU_PLUGIN_SOCKET")?,
            token: var("NARU_PLUGIN_TOKEN")?,
            id: var("NARU_PLUGIN_ID")?,
        })
    }
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<HandlerResult>>>;

/// A handle for asking core things. Cloneable; any number of calls may be in
/// flight at once.
#[derive(Clone)]
pub struct Core {
    tx: mpsc::UnboundedSender<Message>,
    pending: Arc<Pending>,
    next: Arc<AtomicU64>,
}

impl Core {
    /// Sends `m` with `p` to core and waits for its answer, `ok` or `err`
    /// as core sent it. `unavailable` when the connection is gone.
    pub async fn call(&self, m: &str, p: Option<Value>) -> HandlerResult {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let req = Message::Req {
            id,
            m: m.to_string(),
            p,
        };
        if self.tx.send(req).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(gone());
        }
        rx.await.unwrap_or_else(|_| Err(gone()))
    }
}

fn gone() -> ErrBody {
    ErrBody::new("unavailable", "the connection to core is closed")
}

/// Runs a plugin over an already connected `stream`: handshake, then the
/// reader loop until `shutdown`, EOF or a stream error. `handler(core, m, p)`
/// answers each inbound request on its own task. Returns `Ok` on `shutdown` or
/// a clean EOF, so the caller exits at once; in-flight handler tasks are
/// dropped with it.
pub async fn serve_stream<S, H, Fut>(
    mut stream: S,
    env: &Env,
    version: &str,
    handler: H,
) -> Result<(), ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    H: Fn(Core, String, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HandlerResult> + Send + 'static,
{
    let hello = Message::Hello {
        proto: PROTO,
        plugin: env.id.clone(),
        version: version.to_string(),
        token: env.token.clone(),
    };
    write_message(&mut stream, &hello)
        .await
        .map_err(|e| ClientError::Handshake(e.to_string()))?;
    match read_message(&mut stream).await {
        Ok(Decoded::Msg(Message::Welcome { .. })) => {}
        Ok(Decoded::Msg(Message::Res { err: Some(e), .. })) => {
            return Err(ClientError::Handshake(format!("{}: {}", e.code, e.message)));
        }
        other => return Err(ClientError::Handshake(format!("{other:?}"))),
    }

    let (mut rd, mut wr) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            match write_message(&mut wr, &m).await {
                Ok(()) => {}
                // The stream is gone: nothing more can be sent.
                Err(CodecError::Io(_)) => break,
                // Nothing was written (a frame over the limit, an encode
                // failure): a reply becomes an error reply so its caller does
                // not wait out the timeout; anything else is dropped.
                Err(e) => {
                    if let Message::Res { id, .. } = m {
                        let text = match e {
                            CodecError::BadLength(_) => "reply exceeds the frame limit".to_string(),
                            e => e.to_string(),
                        };
                        let err = Message::res_err(id, ErrBody::new("unavailable", text));
                        if write_message(&mut wr, &err).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });
    let core = Core {
        tx: tx.clone(),
        pending: Arc::new(Mutex::new(HashMap::new())),
        next: Arc::new(AtomicU64::new(1)),
    };
    let handler = Arc::new(handler);
    let mut tasks: JoinSet<()> = JoinSet::new();

    let outcome = loop {
        while tasks.try_join_next().is_some() {}
        let msg = match read_message(&mut rd).await {
            Ok(Decoded::Msg(m)) => m,
            Ok(Decoded::UnknownKind(_)) => continue,
            Err(CodecError::Eof) => break Ok(()),
            Err(e) => break Err(ClientError::Codec(e)),
        };
        match msg {
            Message::Ping { n } => {
                let _ = tx.send(Message::Pong { n });
            }
            Message::Shutdown { .. } => break Ok(()),
            Message::Req { id, m, p } => {
                let (handler, core, tx) = (handler.clone(), core.clone(), tx.clone());
                tasks.spawn(async move {
                    let reply = match handler(core, m, p.unwrap_or(Value::Null)).await {
                        Ok(v) => Message::res_ok(id, v),
                        Err(e) => Message::res_err(id, e),
                    };
                    let _ = tx.send(reply);
                });
            }
            m @ Message::Res { .. } => {
                if let Some((id, result)) = m.into_result() {
                    let waiter = core.pending.lock().unwrap().remove(&id);
                    if let Some(w) = waiter {
                        let _ = w.send(result);
                    }
                }
            }
            // `cancel`, `ev`, a stray hello/welcome/pong: nothing to do.
            _ => {}
        }
    };
    tasks.abort_all();
    writer.abort();
    // Callers still waiting get `unavailable` (their senders drop here).
    core.pending.lock().unwrap().clear();
    outcome
}

/// Connects from the `NARU_PLUGIN_*` variables and serves. Unix socket only.
#[cfg(unix)]
pub async fn run_from_env<H, Fut>(version: &str, handler: H) -> Result<(), ClientError>
where
    H: Fn(Core, String, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HandlerResult> + Send + 'static,
{
    let env = Env::from_env()?;
    let stream = tokio::net::UnixStream::connect(&env.socket)
        .await
        .map_err(|e| ClientError::Handshake(format!("connect {}: {e}", env.socket)))?;
    serve_stream(stream, &env, version, handler).await
}

/// There is no named-pipe client yet: the host's Windows transport is
/// unexercised too (`docs/plugins.md` section 6). Compiles, and says so.
#[cfg(not(unix))]
pub async fn run_from_env<H, Fut>(_version: &str, _handler: H) -> Result<(), ClientError>
where
    H: Fn(Core, String, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HandlerResult> + Send + 'static,
{
    Err(ClientError::Unsupported(
        "the plugin client has no Windows named-pipe transport yet",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn env() -> Env {
        Env {
            socket: String::new(),
            token: "t".into(),
            id: "p".into(),
        }
    }

    /// Core's side of a duplex, past the handshake.
    async fn start() -> (
        tokio::io::DuplexStream,
        tokio::task::JoinHandle<Result<(), ClientError>>,
    ) {
        let (mine, mut core_side) = tokio::io::duplex(1 << 16);
        let h = tokio::spawn(async move {
            serve_stream(mine, &env(), "0.1.0", |core, m, p| async move {
                if m == "ui.call" {
                    // Ask core, relay its answer.
                    core.call("cc.usage", Some(p)).await
                } else if m == "big" {
                    Ok(json!("x".repeat(crate::codec::MAX_FRAME + 1)))
                } else {
                    Err(ErrBody::new("usage", "no"))
                }
            })
            .await
        });
        let Decoded::Msg(Message::Hello { proto, plugin, .. }) =
            read_message(&mut core_side).await.unwrap()
        else {
            panic!("no hello")
        };
        assert_eq!((proto, plugin.as_str()), (1, "p"));
        let welcome = Message::Welcome {
            proto: 1,
            core: "x".into(),
            granted: vec![],
            max_frame: 1 << 20,
        };
        write_message(&mut core_side, &welcome).await.unwrap();
        (core_side, h)
    }

    async fn next(c: &mut tokio::io::DuplexStream) -> Message {
        match read_message(c).await.unwrap() {
            Decoded::Msg(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn ping_pong_cancel_and_interleaved_calls() {
        let (mut c, h) = start().await;
        write_message(&mut c, &Message::Ping { n: 4 })
            .await
            .unwrap();
        assert_eq!(next(&mut c).await, Message::Pong { n: 4 });
        write_message(&mut c, &Message::Cancel { id: 99 })
            .await
            .unwrap();
        // Two inbound requests; each makes one core call. Answer the core
        // calls in reverse order: each inbound answer follows its own call.
        for id in [10, 11] {
            let req = Message::Req {
                id,
                m: "ui.call".into(),
                p: Some(json!({"k": id})),
            };
            write_message(&mut c, &req).await.unwrap();
        }
        let mut asks = Vec::new();
        for _ in 0..2 {
            let Message::Req { id, m, p } = next(&mut c).await else {
                panic!("not a req")
            };
            assert_eq!(m, "cc.usage");
            asks.push((id, p.unwrap()));
        }
        for (id, p) in asks.iter().rev() {
            write_message(&mut c, &Message::res_ok(*id, json!({"echo": p})))
                .await
                .unwrap();
        }
        let mut got = std::collections::HashMap::new();
        for _ in 0..2 {
            let (id, r) = next(&mut c).await.into_result().unwrap();
            got.insert(id, r.unwrap());
        }
        assert_eq!(got[&10]["echo"]["k"], 10);
        assert_eq!(got[&11]["echo"]["k"], 11);
        write_message(&mut c, &Message::Shutdown { reason: "x".into() })
            .await
            .unwrap();
        assert!(h.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn core_errors_are_relayed_and_eof_ends_promptly() {
        let (mut c, h) = start().await;
        let req = Message::Req {
            id: 1,
            m: "ui.call".into(),
            p: None,
        };
        write_message(&mut c, &req).await.unwrap();
        let Message::Req { id, .. } = next(&mut c).await else {
            panic!("not a req")
        };
        let err = ErrBody::new("forbidden", "needs cc.assign");
        write_message(&mut c, &Message::res_err(id, err.clone()))
            .await
            .unwrap();
        let (rid, r) = next(&mut c).await.into_result().unwrap();
        assert_eq!((rid, r), (1, Err(err)));
        // An unknown method is answered by the handler.
        let req = Message::Req {
            id: 2,
            m: "other".into(),
            p: None,
        };
        write_message(&mut c, &req).await.unwrap();
        let (_, r) = next(&mut c).await.into_result().unwrap();
        assert_eq!(r.unwrap_err().code, "usage");
        drop(c);
        let out = tokio::time::timeout(Duration::from_millis(500), h)
            .await
            .expect("exits on EOF")
            .unwrap();
        assert!(out.is_ok());
    }

    #[tokio::test]
    async fn oversize_reply_becomes_an_error_and_the_writer_survives() {
        let (mut c, h) = start().await;
        let req = |id, m: &str| Message::Req {
            id,
            m: m.into(),
            p: None,
        };
        write_message(&mut c, &req(1, "big")).await.unwrap();
        let (id, r) = next(&mut c).await.into_result().unwrap();
        let e = r.unwrap_err();
        assert_eq!(
            (id, e.code.as_str(), e.message.as_str()),
            (1, "unavailable", "reply exceeds the frame limit")
        );
        // The writer still works: a pong and a later reply both arrive.
        write_message(&mut c, &Message::Ping { n: 9 })
            .await
            .unwrap();
        assert_eq!(next(&mut c).await, Message::Pong { n: 9 });
        write_message(&mut c, &req(2, "other")).await.unwrap();
        let (id, r) = next(&mut c).await.into_result().unwrap();
        assert_eq!((id, r.unwrap_err().code.as_str()), (2, "usage"));
        drop(c);
        let _ = h.await;
    }

    #[tokio::test]
    async fn refused_hello_prints_code_and_message() {
        let (mine, mut core_side) = tokio::io::duplex(1 << 16);
        let h = tokio::spawn(async move {
            serve_stream(mine, &env(), "0.1.0", |_, _, _| async { Ok(Value::Null) }).await
        });
        let _ = read_message(&mut core_side).await.unwrap();
        let refuse = Message::res_err(0, ErrBody::new("forbidden", "bad token"));
        write_message(&mut core_side, &refuse).await.unwrap();
        let e = h.await.unwrap().unwrap_err();
        assert_eq!(e.to_string(), "handshake failed: forbidden: bad token");
    }
}
