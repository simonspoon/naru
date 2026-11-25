//! The wire format of `docs/plugins.md` section 1: a `u32` big-endian length,
//! then one MessagePack map with string keys. A receiver ignores keys it does
//! not know, and an unknown `t` is reported as ignorable, not as an error.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest payload either side accepts: 16 MiB.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// `{code, message}`, the API's error shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrBody {
    pub code: String,
    pub message: String,
}

impl ErrBody {
    pub fn new(code: &str, message: impl Into<String>) -> ErrBody {
        ErrBody {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// One frame's content, tagged by `t`. A `res` carries exactly one of `ok`
/// (an `ok` of null is still emitted) or `err`; read it with
/// [`Message::into_result`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Message {
    Hello {
        proto: u32,
        plugin: String,
        version: String,
        token: String,
    },
    Welcome {
        proto: u32,
        core: String,
        granted: Vec<String>,
        max_frame: u32,
    },
    Req {
        id: u64,
        m: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        p: Option<Value>,
    },
    Res {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<ErrBody>,
    },
    Ev {
        topic: String,
        #[serde(default)]
        p: Value,
    },
    Cancel {
        id: u64,
    },
    Ping {
        n: u64,
    },
    Pong {
        n: u64,
    },
    Shutdown {
        reason: String,
    },
}

impl Message {
    pub fn res_ok(id: u64, ok: Value) -> Message {
        Message::Res {
            id,
            ok: Some(ok),
            err: None,
        }
    }

    pub fn res_err(id: u64, err: ErrBody) -> Message {
        Message::Res {
            id,
            ok: None,
            err: Some(err),
        }
    }

    /// The outcome a `res` carries: `err` when present, else `ok` (absent or
    /// null reads as null). `None` for any other kind.
    pub fn into_result(self) -> Option<(u64, Result<Value, ErrBody>)> {
        match self {
            Message::Res { id, ok, err } => Some((
                id,
                match err {
                    Some(e) => Err(e),
                    None => Ok(ok.unwrap_or(Value::Null)),
                },
            )),
            _ => None,
        }
    }
}

/// What a received frame decoded to.
#[derive(Debug, Clone, PartialEq)]
pub enum Decoded {
    Msg(Message),
    /// A well-formed map whose `t` this build does not know: ignore it (and
    /// log once), never close the connection for it.
    UnknownKind(String),
}

#[derive(Debug)]
pub enum CodecError {
    /// The peer closed the stream cleanly between two frames.
    Eof,
    Io(std::io::Error),
    /// A zero or over-limit length prefix; the body was not read.
    BadLength(u32),
    /// Not a map, no string `t`, or a known kind with bad fields.
    Malformed(String),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Eof => write!(f, "connection closed"),
            CodecError::Io(e) => write!(f, "socket error: {e}"),
            CodecError::BadLength(n) => write!(f, "protocol error: frame length {n}"),
            CodecError::Malformed(m) => write!(f, "protocol error: {m}"),
        }
    }
}

/// Reads one frame's payload. A length of 0 or above [`MAX_FRAME`] is
/// [`CodecError::BadLength`], returned before the body is read.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, CodecError> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Err(CodecError::Eof),
        Err(e) => return Err(CodecError::Io(e)),
    }
    let n = u32::from_be_bytes(len);
    if n == 0 || n as usize > MAX_FRAME {
        return Err(CodecError::BadLength(n));
    }
    let mut body = vec![0u8; n as usize];
    r.read_exact(&mut body).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            CodecError::Malformed("connection closed inside a frame".into())
        } else {
            CodecError::Io(e)
        }
    })?;
    Ok(body)
}

/// Writes one frame: the length prefix and `payload`, then flushes.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    payload: &[u8],
) -> Result<(), CodecError> {
    if payload.is_empty() || payload.len() > MAX_FRAME {
        return Err(CodecError::BadLength(payload.len() as u32));
    }
    let mut buf = Vec::with_capacity(4 + payload.len());
    buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    buf.extend_from_slice(payload);
    w.write_all(&buf).await.map_err(CodecError::Io)?;
    w.flush().await.map_err(CodecError::Io)
}

pub fn encode(msg: &Message) -> Result<Vec<u8>, CodecError> {
    rmp_serde::to_vec_named(msg).map_err(|e| CodecError::Malformed(e.to_string()))
}

/// Decodes a payload. The map is read untyped first so an unknown `t` can be
/// told apart from a malformed known one.
pub fn decode(payload: &[u8]) -> Result<Decoded, CodecError> {
    let v: Value =
        rmp_serde::from_slice(payload).map_err(|e| CodecError::Malformed(e.to_string()))?;
    let t = v
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(|| CodecError::Malformed("no string `t` key".into()))?
        .to_string();
    const KINDS: [&str; 9] = [
        "hello", "welcome", "req", "res", "ev", "cancel", "ping", "pong", "shutdown",
    ];
    if !KINDS.contains(&t.as_str()) {
        return Ok(Decoded::UnknownKind(t));
    }
    serde_json::from_value(v)
        .map(Decoded::Msg)
        .map_err(|e| CodecError::Malformed(format!("bad `{t}` frame: {e}")))
}

pub async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> Result<Decoded, CodecError> {
    decode(&read_frame(r).await?)
}

pub async fn write_message<W: AsyncWrite + Unpin>(
    w: &mut W,
    msg: &Message,
) -> Result<(), CodecError> {
    write_frame(w, &encode(msg)?).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round(msg: Message) {
        let bytes = encode(&msg).unwrap();
        assert_eq!(decode(&bytes).unwrap(), Decoded::Msg(msg));
    }

    #[test]
    fn every_kind_round_trips() {
        round(Message::Hello {
            proto: 1,
            plugin: "echo".into(),
            version: "0.1.0".into(),
            token: "ab".into(),
        });
        round(Message::Welcome {
            proto: 1,
            core: "2.32.0".into(),
            granted: vec!["cc.read".into()],
            max_frame: MAX_FRAME as u32,
        });
        round(Message::Req {
            id: 7,
            m: "core.info".into(),
            p: Some(json!({"a": [1, 2, {"b": null}]})),
        });
        round(Message::Req {
            id: 8,
            m: "x".into(),
            p: None,
        });
        round(Message::res_ok(7, json!({"k": "v"})));
        round(Message::res_err(7, ErrBody::new("usage", "nope")));
        round(Message::Ev {
            topic: "cc.changed".into(),
            p: json!({"stamp": 3}),
        });
        round(Message::Cancel { id: 9 });
        round(Message::Ping { n: 1 });
        round(Message::Pong { n: 1 });
        round(Message::Shutdown {
            reason: "serve_exit".into(),
        });
    }

    #[test]
    fn an_ok_of_null_is_emitted_as_nil_and_read_as_ok() {
        let bytes = encode(&Message::res_ok(3, Value::Null)).unwrap();
        let raw: Value = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(raw.get("ok"), Some(&Value::Null), "ok: nil must be present");
        assert!(raw.get("err").is_none());
        let Decoded::Msg(m) = decode(&bytes).unwrap() else {
            panic!("not a message")
        };
        assert_eq!(m.into_result(), Some((3, Ok(Value::Null))));
        // A res without `err` (and without `ok`) is ok.
        let bare = rmp_serde::to_vec_named(&json!({"t": "res", "id": 4})).unwrap();
        let Decoded::Msg(m) = decode(&bare).unwrap() else {
            panic!("not a message")
        };
        assert_eq!(m.into_result(), Some((4, Ok(Value::Null))));
    }

    #[test]
    fn unknown_keys_are_ignored_and_unknown_kinds_are_ignorable() {
        let with_extra =
            rmp_serde::to_vec_named(&json!({"t": "ping", "n": 2, "future": {"x": 1}})).unwrap();
        assert_eq!(
            decode(&with_extra).unwrap(),
            Decoded::Msg(Message::Ping { n: 2 })
        );
        let unknown = rmp_serde::to_vec_named(&json!({"t": "chan", "id": 1})).unwrap();
        assert_eq!(
            decode(&unknown).unwrap(),
            Decoded::UnknownKind("chan".into())
        );
        // Malformed is a different thing: no `t`, a known kind with bad fields.
        assert!(matches!(
            decode(&rmp_serde::to_vec_named(&json!({"n": 1})).unwrap()),
            Err(CodecError::Malformed(_))
        ));
        assert!(matches!(
            decode(&rmp_serde::to_vec_named(&json!({"t": "ping", "n": "x"})).unwrap()),
            Err(CodecError::Malformed(_))
        ));
    }

    #[tokio::test]
    async fn frames_round_trip_and_bad_lengths_are_rejected_before_the_body() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        write_message(&mut a, &Message::Ping { n: 5 })
            .await
            .unwrap();
        assert_eq!(
            read_message(&mut b).await.unwrap(),
            Decoded::Msg(Message::Ping { n: 5 })
        );

        // Over the limit: only the 4 prefix bytes exist, so reading a body
        // would block; the error must come back anyway.
        let over = (MAX_FRAME as u32 + 1).to_be_bytes();
        a.write_all(&over).await.unwrap();
        assert!(matches!(
            read_frame(&mut b).await,
            Err(CodecError::BadLength(n)) if n as usize == MAX_FRAME + 1
        ));
        a.write_all(&0u32.to_be_bytes()).await.unwrap();
        assert!(matches!(
            read_frame(&mut b).await,
            Err(CodecError::BadLength(0))
        ));
        // The limit itself is allowed by the prefix check (the body is then read).
        drop(a);
        assert!(matches!(read_frame(&mut b).await, Err(CodecError::Eof)));
    }
}
