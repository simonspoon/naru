//! The test plugin of naru task 3022 (`docs/plugins.md`, "Test plugin"): never
//! shipped, only built by `cargo test` so the host's tests have a real
//! process to run. It connects with the `NARU_PLUGIN_*` variables, answers
//! `ui.call` with its params, asks core for `core.info`, `projects.list` and
//! `tasks.list` once after the welcome (the outcomes go to stdout, so into
//! its log: `projects.list: ok`, `tasks.list: err forbidden: ...`; the tests
//! grant it `projects.read` and not `tasks.read`), answers pings and leaves on
//! EOF or `shutdown`.
//!
//! A `ui.call` whose `method` is `exit`, `hang` or `oversize` makes it exit
//! with code 1, stop reading and answering for good, or write a length
//! prefix above the 16 MiB limit. `crash-on-start` (argument or
//! `ECHO_CRASH_ON_START=1`) exits right after the welcome; `bad-proto`
//! (argument or `ECHO_BAD_PROTO=1`) says `proto: 99` in the hello.

#[cfg(unix)]
use naru::core::plugins::codec::{
    Decoded, ErrBody, MAX_FRAME, Message, read_message, write_message,
};
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use tokio::io::AsyncWriteExt;

#[cfg(unix)]
fn flag(name: &str, env: &str) -> bool {
    std::env::args().any(|a| a == name) || std::env::var(env).is_ok_and(|v| v == "1")
}

#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"));
    let (socket, token, id) = (
        var("NARU_PLUGIN_SOCKET"),
        var("NARU_PLUGIN_TOKEN"),
        var("NARU_PLUGIN_ID"),
    );
    let mut stream = tokio::net::UnixStream::connect(&socket)
        .await
        .expect("connect");
    let proto = if flag("bad-proto", "ECHO_BAD_PROTO") {
        99
    } else {
        1
    };
    let hello = Message::Hello {
        proto,
        plugin: id,
        version: "0.0.1".into(),
        token,
    };
    write_message(&mut stream, &hello).await.expect("hello");
    match read_message(&mut stream).await {
        Ok(Decoded::Msg(Message::Welcome { .. })) => {}
        other => {
            eprintln!("echo: handshake refused: {other:?}");
            std::process::exit(1);
        }
    }
    if flag("crash-on-start", "ECHO_CRASH_ON_START") {
        std::process::exit(1);
    }
    for (id, m) in [(1, "core.info"), (2, "projects.list"), (3, "tasks.list")] {
        let ask = Message::Req {
            id,
            m: m.into(),
            p: None,
        };
        write_message(&mut stream, &ask).await.expect(m);
    }
    loop {
        let msg = match read_message(&mut stream).await {
            Ok(Decoded::Msg(m)) => m,
            Ok(Decoded::UnknownKind(_)) => continue,
            // EOF or a broken stream: core is gone, leave at once.
            Err(_) => std::process::exit(0),
        };
        match msg {
            Message::Ping { n } => {
                write_message(&mut stream, &Message::Pong { n })
                    .await
                    .expect("pong");
            }
            Message::Shutdown { .. } => std::process::exit(0),
            Message::Res { id: 1, .. } => {
                if let Some((_, result)) = msg.into_result() {
                    println!("core.info: {}", json!(result.unwrap_or(Value::Null)));
                }
            }
            Message::Res {
                id: id @ (2 | 3), ..
            } => {
                let m = if id == 2 {
                    "projects.list"
                } else {
                    "tasks.list"
                };
                match msg.into_result() {
                    Some((_, Ok(_))) => println!("{m}: ok"),
                    Some((_, Err(e))) => println!("{m}: err {}: {}", e.code, e.message),
                    None => {}
                }
            }
            Message::Req { id, m, p } if m == "ui.call" => {
                let p = p.unwrap_or(Value::Null);
                match p.get("method").and_then(Value::as_str) {
                    Some("exit") => std::process::exit(1),
                    Some("hang") => loop {
                        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                    },
                    Some("oversize") => {
                        let len = (MAX_FRAME as u32 + 1).to_be_bytes();
                        stream.write_all(&len).await.expect("oversize");
                        stream.flush().await.expect("oversize");
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                        }
                    }
                    _ => {}
                }
                let params = p.get("params").cloned().unwrap_or(Value::Null);
                write_message(&mut stream, &Message::res_ok(id, params))
                    .await
                    .expect("res");
            }
            Message::Req { id, m, .. } => {
                let err = ErrBody::new("usage", format!("unknown method {m:?}"));
                write_message(&mut stream, &Message::res_err(id, err))
                    .await
                    .expect("res");
            }
            _ => {}
        }
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("the echo plugin only has a Unix socket client");
}
