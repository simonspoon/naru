use super::*;
use crate::core::plugins::manifest::read_manifest;

// ---- handshake -----------------------------------------------------------------

fn hello(proto: u32, plugin: &str, token: &str) -> Message {
    Message::Hello {
        proto,
        plugin: plugin.into(),
        version: "1.0.0".into(),
        token: token.into(),
    }
}

fn tokens(token: &str) -> (Tokens<()>, oneshot::Receiver<Result<(), String>>) {
    let (tx, rx) = oneshot::channel();
    let map = Mutex::new(HashMap::new());
    map.lock().unwrap().insert(
        token.to_string(),
        Slot {
            plugin: "echo".into(),
            tx: Some(tx),
        },
    );
    (map, rx)
}

async fn shake(client_hello: Message, tokens: &Tokens<()>) -> (bool, Option<Decoded>) {
    let (mut server, mut client) = tokio::io::duplex(1 << 16);
    codec::write_message(&mut client, &client_hello)
        .await
        .unwrap();
    let accepted = handshake(
        &mut server,
        tokens,
        "9.9.9",
        &["cc.read".to_string()],
        Duration::from_secs(2),
    )
    .await
    .is_some();
    // What the plugin sees: one frame, then the close.
    drop(server);
    let reply = codec::read_message(&mut client).await.ok();
    (accepted, reply)
}

#[tokio::test]
async fn a_welcomed_hello_gets_the_granted_list() {
    let (map, _rx) = tokens("tok");
    let (accepted, reply) = shake(hello(1, "echo", "tok"), &map).await;
    assert!(accepted);
    let Some(Decoded::Msg(Message::Welcome {
        proto,
        core,
        granted,
        max_frame,
    })) = reply
    else {
        panic!("expected welcome, got {reply:?}");
    };
    assert_eq!((proto, core.as_str()), (1, "9.9.9"));
    assert_eq!(granted, vec!["cc.read".to_string()]);
    assert_eq!(max_frame as usize, codec::MAX_FRAME);
    // The token is now claimed: a second hello is closed with no answer.
    let (again, reply) = shake(hello(1, "echo", "tok"), &map).await;
    assert!(!again);
    assert_eq!(reply, None);
}

#[tokio::test]
async fn a_wrong_protocol_or_plugin_is_refused_with_a_res_for_id_zero() {
    for (h, why) in [
        (hello(99, "echo", "tok"), "protocol 99"),
        (hello(1, "other", "tok"), "belongs to plugin"),
    ] {
        let (map, rx) = tokens("tok");
        let (accepted, reply) = shake(h, &map).await;
        assert!(!accepted);
        let Some(Decoded::Msg(Message::Res {
            id: 0,
            err: Some(err),
            ..
        })) = reply
        else {
            panic!("expected res id 0 with err, got {reply:?}");
        };
        assert_eq!(err.code, "usage");
        assert!(err.message.contains(why), "{}", err.message);
        // The supervisor is told, so the refusal counts as a crash at once.
        let told = rx.await.unwrap().unwrap_err();
        assert!(told.contains("refused"), "{told}");
    }
}

#[tokio::test]
async fn an_unknown_token_or_a_non_hello_first_frame_is_closed_silently() {
    let (map, _rx) = tokens("tok");
    let (accepted, reply) = shake(hello(1, "echo", "nope"), &map).await;
    assert!(!accepted);
    assert_eq!(reply, None);
    let (accepted, reply) = shake(Message::Ping { n: 1 }, &map).await;
    assert!(!accepted);
    assert_eq!(reply, None);
}

// ---- logs and stale pids -----------------------------------------------------------

#[test]
fn a_log_rotates_to_dot_one_and_keeps_one_generation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.log");
    let log = LogFile::new(path.clone(), 100);
    log.write(&[b'a'; 60]);
    log.write(&[b'b'; 60]);
    let rotated = dir.path().join("p.log.1");
    assert_eq!(std::fs::read(&rotated).unwrap(), vec![b'a'; 60]);
    assert_eq!(std::fs::read(&path).unwrap(), vec![b'b'; 60]);
    log.write(&[b'c'; 60]);
    log.write(&[b'd'; 60]);
    assert_eq!(std::fs::read(&rotated).unwrap(), vec![b'c'; 60]);
    log.host("hello");
    assert!(std::fs::read_to_string(&path).unwrap().contains("[host] "));
}

#[cfg(unix)]
#[test]
fn reap_stale_kills_only_a_pid_whose_command_still_matches() {
    use std::os::unix::process::CommandExt;
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("run/plugins")).unwrap();
    let spawn = |secs: &str| {
        std::process::Command::new("sleep")
            .arg(secs)
            .process_group(0)
            .spawn()
            .unwrap()
    };
    let spec = |arg: &str| PluginSpec {
        id: "stale".into(),
        version: "1.0.0".into(),
        dir: home.path().to_path_buf(),
        entry: vec!["sleep".into(), arg.into()],
        verdict: Verdict::Ready,
    };
    let mut ours = spawn("31");
    let mut other = spawn("32");
    // The recorded pid now runs something else: left alone.
    std::fs::write(pid_file(home.path(), "stale"), other.id().to_string()).unwrap();
    reap_stale(home.path(), &spec("31"));
    assert!(!pid_file(home.path(), "stale").exists());
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        other.try_wait().unwrap().is_none(),
        "recycled pid was killed"
    );
    // A matching command line: its group is killed.
    std::fs::write(pid_file(home.path(), "stale"), ours.id().to_string()).unwrap();
    reap_stale(home.path(), &spec("31"));
    assert!(ours.wait().is_ok_and(|s| !s.success()));
    // A short entry must not match any command line that merely mentions it.
    let mut third = spawn("33");
    std::fs::write(pid_file(home.path(), "stale"), third.id().to_string()).unwrap();
    let short = PluginSpec {
        entry: vec!["33".into()],
        ..spec("33")
    };
    reap_stale(home.path(), &short);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        third.try_wait().unwrap().is_none(),
        "a loose match killed it"
    );
    third.kill().unwrap();
    other.kill().unwrap();
    let _ = third.wait();
    let _ = other.wait();
}

// ---- statuses without a process -------------------------------------------------------

fn write_manifest(dir: &Path, id: &str, protocol: u32, entry: &[&str]) -> PluginSpec {
    let d = dir.join(id);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("naru-plugin.json");
    let manifest = json!({"id": id, "version": "1.0.0", "protocol": protocol, "entry": entry});
    std::fs::write(&p, manifest.to_string()).unwrap();
    read_manifest(&p)
}

#[tokio::test]
async fn unrunnable_plugins_report_why_and_no_host_machinery_starts() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let invalid = {
        let d = t.path().join("bad");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("naru-plugin.json"), "{").unwrap();
        read_manifest(&d.join("naru-plugin.json"))
    };
    let v2 = write_manifest(t.path(), "v2", 2, &["./x"]);
    let host = Host::start(&home, 1, "9.9.9", vec![invalid, v2]).await;
    let st = host.statuses();
    assert_eq!(st[0].status, Status::Invalid);
    assert!(st[0].last_error.is_some());
    assert_eq!(st[1].status, Status::Incompatible);
    assert!(matches!(host.restart("v2"), Restart::NotRunnable(m) if m.contains("incompatible")));
    assert!(matches!(host.restart("bad"), Restart::NotRunnable(m) if m.contains("invalid")));
    assert_eq!(host.restart("nope"), Restart::NotFound);
    assert!(
        !home.exists(),
        "no lock or socket for plugins that cannot run"
    );
    assert_eq!(
        host.call("v2", "ui.call", json!({}), Duration::from_secs(1))
            .await
            .unwrap_err()
            .code,
        "unavailable"
    );
    host.shutdown().await;
}

// ---- real processes ----------------------------------------------------------------------

/// The echo example's path, built here first: a plain `cargo test` builds
/// examples, but `cargo test <filter>` does not (task 3027).
fn echo_exe() -> PathBuf {
    static BUILT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let ok = std::process::Command::new(cargo)
            .args(["build", "--example", "plugin_echo"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "`cargo build --example plugin_echo` failed");
    });
    let exe = std::env::current_exe().unwrap();
    let p = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("examples")
        .join("plugin_echo");
    assert!(
        p.exists(),
        "the echo plugin is not built at {}: run `cargo build --example plugin_echo`",
        p.display()
    );
    p
}

fn echo_spec(dir: &Path, id: &str, args: &[&str]) -> PluginSpec {
    let exe = echo_exe();
    let mut entry = vec![exe.to_str().unwrap()];
    entry.extend_from_slice(args);
    write_manifest(dir, id, 1, &entry)
}

fn signal(sig: &str, pid: u32) -> bool {
    std::process::Command::new("kill")
        .args([sig, &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn alive(pid: u32) -> bool {
    signal("-0", pid)
}

async fn wait_for(
    host: &Host,
    id: &str,
    within: Duration,
    what: &str,
    ok: impl Fn(&PluginStatus) -> bool,
) -> PluginStatus {
    let start = Instant::now();
    loop {
        let st = host.statuses().into_iter().find(|s| s.id == id).unwrap();
        if ok(&st) {
            return st;
        }
        assert!(
            start.elapsed() < within,
            "{id}: {what} did not happen within {within:?}; last status {st:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn ui_call(host: &Host, method: &str, params: Value) -> Result<Value, ErrBody> {
    host.call(
        "echo",
        "ui.call",
        json!({"method": method, "params": params, "surface": "page"}),
        Duration::from_secs(20),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_restart_test() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let log_path = home.join("logs/plugins/echo.log");
    let timing = Timing {
        ping_every: Duration::from_millis(250),
        backoff: vec![Duration::from_millis(500)],
        give_up_crashes: 20,
        ..Timing::default()
    };
    let mut seen: Vec<u32> = Vec::new();
    let host = Host::start_with(
        &home,
        7771,
        "9.9.9",
        vec![echo_spec(t.path(), "echo", &[])],
        timing,
    )
    .await;
    let run = |h: Host, other_than: Option<u32>| async move {
        wait_for(&h, "echo", Duration::from_secs(8), "running", |s| {
            s.status == Status::Running && s.pid != other_than
        })
        .await
        .pid
        .unwrap()
    };

    // Starts and answers; the lock names the serve for the CLI.
    let pid1 = run(host.clone(), None).await;
    seen.push(pid1);
    assert_eq!(crate::core::plugins::running_serve_port(&home), Some(7771));
    assert_eq!(
        ui_call(&host, "echo", json!({"a": [1, 2], "b": null}))
            .await
            .unwrap(),
        json!({"a": [1, 2], "b": null})
    );
    // core.info reached the host and came back (the plugin prints it).
    let start = Instant::now();
    loop {
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        if log.contains(r#""core":"9.9.9""#) && log.contains(r#""plugin":"echo""#) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "core.info: {log}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // A second host on this home is off and leaves the first one alone.
    let second = Host::start_with(
        &home,
        7772,
        "9.9.9",
        vec![echo_spec(t.path(), "echo", &[])],
        Timing::default(),
    )
    .await;
    let st = second.statuses();
    assert_eq!(st[0].status, Status::Unavailable);
    assert!(
        st[0]
            .last_error
            .as_deref()
            .unwrap()
            .contains("another serve")
    );
    second.shutdown().await;
    assert_eq!(ui_call(&host, "echo", json!(1)).await.unwrap(), json!(1));

    // SIGKILL: running again with a new pid within the first backoff (+ margin).
    let killed_at = Instant::now();
    assert!(signal("-KILL", pid1));
    let pid2 = run(host.clone(), Some(pid1)).await;
    seen.push(pid2);
    assert!(killed_at.elapsed() < Duration::from_millis(500 + 2500));
    assert!(!alive(pid1));

    // exit: the in-flight call is answered unavailable, then it restarts.
    let err = ui_call(&host, "exit", json!(null)).await.unwrap_err();
    assert_eq!(err.code, "unavailable", "{err:?}");
    let pid3 = run(host.clone(), Some(pid2)).await;
    seen.push(pid3);

    // hang: no pings answered, so the host kills it.
    let hung = Instant::now();
    let err = ui_call(&host, "hang", json!(null)).await.unwrap_err();
    assert_eq!(err.code, "unavailable", "{err:?}");
    assert!(
        hung.elapsed() < Duration::from_secs(5),
        "{:?}",
        hung.elapsed()
    );
    let pid4 = run(host.clone(), Some(pid3)).await;
    seen.push(pid4);
    assert!(!alive(pid3));
    assert!(
        std::fs::read_to_string(&log_path)
            .unwrap()
            .contains("pings unanswered")
    );

    // oversize: a length prefix over 16 MiB is a protocol error, i.e. a crash.
    let err = ui_call(&host, "oversize", json!(null)).await.unwrap_err();
    assert_eq!(err.code, "unavailable", "{err:?}");
    let pid5 = run(host.clone(), Some(pid4)).await;
    seen.push(pid5);
    assert!(
        std::fs::read_to_string(&log_path)
            .unwrap()
            .contains("protocol error: frame length")
    );
    assert!(!alive(pid4));

    // restart: the clean path, a new pid at once, nothing counted as a crash.
    let restarted = Instant::now();
    assert_eq!(host.restart("echo"), Restart::Restarting);
    let pid6 = run(host.clone(), Some(pid5)).await;
    seen.push(pid6);
    // The `shutdown` frame is what ends it, not the 2 s wait before SIGTERM.
    assert!(
        restarted.elapsed() < Duration::from_millis(1500),
        "{:?}",
        restarted.elapsed()
    );

    // The clean sequence leaves nothing behind.
    let pid_file = pid_file(&home, "echo");
    assert!(pid_file.exists());
    host.shutdown().await;
    let orphan_processes = seen.iter().filter(|p| alive(**p)).count();
    println!("orphan_processes = {orphan_processes}");
    assert_eq!(orphan_processes, 0, "left running: {seen:?}");
    assert!(!pid_file.exists());
    assert!(!super::super::transport::endpoint_for(&home).0.exists());
    // The lock goes with shutdown, not only with the last clone of the host,
    // so a re-exec'd serve can take it.
    assert_eq!(crate::core::plugins::running_serve_port(&home), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plugin_that_keeps_crashing_ends_failed_and_a_bad_hello_counts_as_a_crash() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let host = Host::start_with(
        &home,
        7771,
        "9.9.9",
        vec![
            echo_spec(t.path(), "boom", &["crash-on-start"]),
            echo_spec(t.path(), "badproto", &["bad-proto"]),
        ],
        // The design's real backoff: 0.5 + 1 + 2 + 4 s before the fifth crash.
        Timing::default(),
    )
    .await;
    // Every pid either plugin ever had, sampled while they run.
    let seen = Arc::new(Mutex::new(HashSet::<u32>::new()));
    let sampler = {
        let (host, seen) = (host.clone(), seen.clone());
        tokio::spawn(async move {
            loop {
                for st in host.statuses() {
                    if let Some(p) = st.pid {
                        seen.lock().unwrap().insert(p);
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let failed = wait_for(&host, "boom", Duration::from_secs(20), "failed", |s| {
        s.status == Status::Failed
    })
    .await;
    let why = failed.last_error.unwrap();
    assert!(why.contains("exited"), "boom last_error: {why}");
    let bad = wait_for(&host, "badproto", Duration::from_secs(20), "failed", |s| {
        s.status == Status::Failed
    })
    .await;
    assert!(bad.last_error.unwrap().contains("protocol 99"));
    // A failed plugin stays down until restarted.
    assert_eq!(
        host.statuses()
            .iter()
            .filter(|s| s.status == Status::Failed)
            .count(),
        2
    );
    assert_eq!(host.restart("boom"), Restart::Restarting);
    wait_for(
        &host,
        "boom",
        Duration::from_secs(5),
        "leaving failed",
        |s| s.status != Status::Failed,
    )
    .await;
    host.shutdown().await;
    assert!(
        std::fs::read_to_string(home.join("logs/plugins/boom.log"))
            .unwrap()
            .contains("giving up")
    );
    for s in host.statuses() {
        assert!(s.pid.is_none(), "{s:?}");
    }
    sampler.abort();
    let pids = seen.lock().unwrap().clone();
    assert!(!pids.is_empty());
    let left: Vec<u32> = pids.into_iter().filter(|p| alive(*p)).collect();
    assert!(left.is_empty(), "processes left running: {left:?}");
}
