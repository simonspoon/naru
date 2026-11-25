use super::*;
use crate::core::plugins::manifest::MANIFEST_FILE;
use crate::core::types::Priority;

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
            granted: vec!["cc.read".to_string()],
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
    let accepted = handshake(&mut server, tokens, "9.9.9", Duration::from_secs(2))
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
        name: "Stale".into(),
        version: "1.0.0".into(),
        dir: home.path().to_path_buf(),
        entry: vec!["sleep".into(), arg.into()],
        permissions: vec![],
        bundled: false,
        ui: None,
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

// ---- the host's world: a home, a store, plugins on disk ------------------------------

/// The manifest of plugin `id` as `perms` and `entry` say, written to
/// `<home>/plugins/<id>/naru-plugin.json` (the directory is the id).
fn install(home: &Path, id: &str, protocol: u32, entry: &[&str], perms: &[&str]) -> PathBuf {
    let d = home.join("plugins").join(id);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(MANIFEST_FILE);
    let manifest = json!({
        "id": id, "name": id, "version": "1.0.0", "protocol": protocol,
        "entry": entry, "permissions": perms
    });
    std::fs::write(&p, manifest.to_string()).unwrap();
    p
}

fn sources(home: &Path) -> Sources {
    Sources {
        home: home.to_path_buf(),
        ..Sources::default()
    }
}

/// A store on its own db file; `dir` keeps it alive.
fn store_in(dir: &Path) -> Arc<Mutex<Store>> {
    Arc::new(Mutex::new(Store::open(&dir.join("test.db")).unwrap()))
}

/// What the person approves with `naru plugin approve`.
fn approve_in(store: &Arc<Mutex<Store>>, id: &str, perms: &[&str]) {
    let perms: Vec<String> = perms.iter().map(|p| p.to_string()).collect();
    store
        .lock()
        .unwrap()
        .approve_plugin(id, "1.0.0", &perms)
        .unwrap();
}

#[tokio::test]
async fn unrunnable_plugins_report_why_and_nothing_is_spawned() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let bad = home.join("plugins").join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join(MANIFEST_FILE), "{").unwrap();
    install(&home, "v2", 2, &["./x"], &[]);
    install(
        &home,
        "fresh",
        1,
        &["./x"],
        &["tasks.read", "projects.read"],
    );
    install(&home, "off", 1, &["./x"], &[]);
    let store = store_in(t.path());
    approve_in(&store, "off", &[]);
    store
        .lock()
        .unwrap()
        .set_plugin_disabled("off", true)
        .unwrap();
    let host = Host::start(sources(&home), 1, "9.9.9", store.clone(), cc(&store)).await;
    let st: HashMap<String, PluginStatus> = host
        .statuses()
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();
    assert_eq!(st["bad"].status, Status::Invalid);
    assert!(st["bad"].last_error.is_some());
    assert_eq!(st["v2"].status, Status::Incompatible);
    assert_eq!(st["off"].status, Status::Disabled);
    let fresh = &st["fresh"];
    assert_eq!(fresh.status, Status::NeedsApproval);
    assert_eq!(fresh.pid, None);
    assert_eq!(fresh.approved, Approved::No);
    assert_eq!(fresh.new_permissions, vec!["projects.read", "tasks.read"]);
    assert!(matches!(host.restart("v2"), Restart::NotRunnable(m) if m.contains("incompatible")));
    assert!(matches!(host.restart("bad"), Restart::NotRunnable(m) if m.contains("invalid")));
    assert!(
        matches!(host.restart("fresh"), Restart::NotRunnable(m) if m.contains("needs_approval"))
    );
    assert_eq!(host.restart("nope"), Restart::NotFound);
    // A serve with only such plugins is still findable: it holds the lock.
    assert_eq!(crate::core::plugins::running_serve_port(&home), Some(1));
    assert!(!pid_file(&home, "fresh").exists());
    for id in ["v2", "fresh", "off", "bad"] {
        assert_eq!(
            host.call(id, "ui.call", json!({}), Duration::from_secs(1))
                .await
                .unwrap_err()
                .code,
            "unavailable"
        );
    }
    host.shutdown().await;
    assert_eq!(crate::core::plugins::running_serve_port(&home), None);
}

// ---- real processes ----------------------------------------------------------------------

/// An example's path, built here first: a plain `cargo test` builds
/// examples, but `cargo test <filter>` does not (task 3027).
fn example_exe(name: &str) -> PathBuf {
    static BUILT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    if !built.iter().any(|b| b == name) {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let ok = std::process::Command::new(cargo)
            .args(["build", "--example", name])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "`cargo build --example {name}` failed");
        built.push(name.to_string());
    }
    let exe = std::env::current_exe().unwrap();
    let p = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("examples")
        .join(name);
    assert!(
        p.exists(),
        "the {name} plugin is not built at {}: run `cargo build --example {name}`",
        p.display()
    );
    p
}

fn echo_exe() -> PathBuf {
    example_exe("plugin_echo")
}

/// Installs the echo plugin as `id` with `perms`; `args` go after the exe.
fn install_echo(home: &Path, id: &str, perms: &[&str], args: &[&str]) {
    let exe = echo_exe();
    let mut entry = vec![exe.to_str().unwrap()];
    entry.extend_from_slice(args);
    install(home, id, 1, &entry, perms);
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

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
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
    install_echo(&home, "echo", &["projects.read"], &[]);
    let store = store_in(t.path());
    approve_in(&store, "echo", &["projects.read"]);
    let host = Host::start_with(
        sources(&home),
        7771,
        "9.9.9",
        store.clone(),
        cc(&store),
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
    // core.info reached the host and came back (the plugin prints it), and
    // so did the call it is granted and the one it is not.
    let start = Instant::now();
    loop {
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        if log.contains(r#""core":"9.9.9""#)
            && log.contains(r#""plugin":"echo""#)
            && log.contains("tasks.list: err forbidden")
        {
            assert!(log.contains("projects.list: ok"), "{log}");
            assert!(log.contains("tasks.read"), "names the capability: {log}");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "core.info: {log}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // A second host on this home is off and leaves the first one alone.
    let second = Host::start_with(
        sources(&home),
        7772,
        "9.9.9",
        store.clone(),
        cc(&store),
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
    install_echo(&home, "boom", &[], &["crash-on-start"]);
    install_echo(&home, "badproto", &[], &["bad-proto"]);
    let store = store_in(t.path());
    approve_in(&store, "boom", &[]);
    approve_in(&store, "badproto", &[]);
    let host = Host::start_with(
        sources(&home),
        7771,
        "9.9.9",
        store.clone(),
        cc(&store),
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

// ---- approvals, enable/disable, rescan with the real echo process ---------------------------

fn status_of(host: &Host, id: &str) -> Option<PluginStatus> {
    host.statuses().into_iter().find(|s| s.id == id)
}

async fn running_pid(host: &Host, id: &str) -> u32 {
    wait_for(host, id, Duration::from_secs(8), "running", |s| {
        s.status == Status::Running
    })
    .await
    .pid
    .unwrap()
}

async fn log_has(home: &Path, id: &str, needle: &str) {
    let path = home.join(format!("logs/plugins/{id}.log"));
    let start = Instant::now();
    loop {
        let log = std::fs::read_to_string(&path).unwrap_or_default();
        if log.contains(needle) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{needle:?} not in {log}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn gone(pid: u32) {
    let start = Instant::now();
    while alive(pid) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{pid} still alive"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approve_starts_it_revoke_and_disable_stop_it_and_enable_starts_it_again() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_echo(&home, "echo", &["projects.read"], &[]);
    let store = store_in(t.path());
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone(), cc(&store)).await;

    // Never started before approval: no pid, no pid file, no log, and the
    // grace period a plugin needs to connect passes with nothing happening.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let st = status_of(&host, "echo").unwrap();
    assert_eq!((st.status, st.pid), (Status::NeedsApproval, None));
    assert_eq!(st.new_permissions, vec!["projects.read"]);
    assert!(!pid_file(&home, "echo").exists());
    assert!(!home.join("logs/plugins/echo.log").exists());

    // Approve: spawned, running, its granted call works and its other is forbidden.
    let st = host.approve("echo").await.unwrap();
    assert_eq!(st.approved, Approved::Yes);
    let pid1 = running_pid(&host, "echo").await;
    log_has(&home, "echo", "projects.list: ok").await;
    log_has(&home, "echo", "tasks.list: err forbidden").await;
    log_has(&home, "echo", "tasks.read").await;
    // Approving again changes nothing and does not restart it.
    host.approve("echo").await.unwrap();
    assert_eq!(running_pid(&host, "echo").await, pid1);
    assert_eq!(host.approve("nope").await.unwrap_err().code(), "not_found");

    // Disable: stopped with a clean shutdown, status disabled.
    let st = host.disable("echo").await.unwrap();
    assert_eq!(st.status, Status::Disabled);
    gone(pid1).await;
    assert!(!pid_file(&home, "echo").exists());
    log_has(&home, "echo", "stopped (disabled)").await;
    assert_eq!(
        store.lock().unwrap().plugin_disabled_ids().unwrap(),
        vec!["echo"]
    );
    // Enable: approved, so it runs again with a new process.
    host.enable("echo").await.unwrap();
    let pid2 = running_pid(&host, "echo").await;
    assert_ne!(pid1, pid2);

    // Revoke: the row is gone, the process is gone, it needs approval again.
    let st = host.revoke("echo").await.unwrap();
    assert_eq!(st.status, Status::NeedsApproval);
    gone(pid2).await;
    assert!(
        store
            .lock()
            .unwrap()
            .plugin_approval("echo")
            .unwrap()
            .is_none()
    );
    log_has(&home, "echo", "stopped (revoked)").await;
    assert!(
        matches!(host.restart("echo"), Restart::NotRunnable(m) if m.contains("needs_approval"))
    );
    // Enabling a plugin that is not approved does not start it.
    host.enable("echo").await.unwrap();
    assert_eq!(
        status_of(&host, "echo").unwrap().status,
        Status::NeedsApproval
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_survives_a_host_restart_on_the_same_db() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_echo(&home, "echo", &[], &[]);
    let store = store_in(t.path());
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone(), cc(&store)).await;
    host.approve("echo").await.unwrap();
    let pid = running_pid(&host, "echo").await;
    host.shutdown().await;
    gone(pid).await;
    // A new serve: new Store on the same file, no approve call.
    let store = store_in(t.path());
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone(), cc(&store)).await;
    assert_ne!(running_pid(&host, "echo").await, pid);
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rescan_adds_removes_and_reevaluates_a_changed_manifest() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_echo(&home, "first", &[], &[]);
    let store = store_in(t.path());
    approve_in(&store, "first", &[]);
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone(), cc(&store)).await;
    let first = running_pid(&host, "first").await;

    // A new plugin appears, approved beforehand so it runs.
    install_echo(&home, "second", &["projects.read"], &[]);
    approve_in(&store, "second", &["projects.read"]);
    let list = host.rescan().await.unwrap();
    assert_eq!(
        list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["first", "second"]
    );
    let second = running_pid(&host, "second").await;
    // An unchanged one is left alone.
    assert_eq!(running_pid(&host, "first").await, first);

    // A manifest that now asks for more: stopped, needs approval, new perm named.
    install_echo(&home, "second", &["projects.read", "tasks.read"], &[]);
    host.rescan().await.unwrap();
    let st = status_of(&host, "second").unwrap();
    assert_eq!(st.status, Status::NeedsApproval);
    assert_eq!(st.new_permissions, vec!["tasks.read"]);
    gone(second).await;
    // Approve stores the union and it runs, now with both capabilities.
    host.approve("second").await.unwrap();
    let second = running_pid(&host, "second").await;
    // A narrower manifest still runs (restarted: the manifest changed) and
    // the stored list does not shrink.
    install_echo(&home, "second", &["projects.read"], &[]);
    host.rescan().await.unwrap();
    let narrowed = running_pid(&host, "second").await;
    assert_ne!(narrowed, second);
    gone(second).await;
    assert_eq!(
        store
            .lock()
            .unwrap()
            .plugin_approval("second")
            .unwrap()
            .unwrap()
            .permissions,
        vec!["projects.read", "tasks.read"]
    );

    // A removed plugin is stopped and dropped.
    std::fs::remove_dir_all(home.join("plugins/first")).unwrap();
    host.rescan().await.unwrap();
    assert!(status_of(&host, "first").is_none());
    gone(first).await;
    assert_eq!(running_pid(&host, "second").await, narrowed);
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bundled_plugin_runs_unapproved_cannot_be_revoked_but_can_be_disabled() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let exe = echo_exe();
    let text = json!({
        "id": "bundled-echo", "name": "Bundled", "version": "1.0.0", "protocol": 1,
        "entry": [exe.to_str().unwrap()], "permissions": ["projects.read"]
    })
    .to_string();
    let store = store_in(t.path());
    let sources = Sources {
        bundled: vec![text],
        ..sources(&home)
    };
    let host = Host::start(sources, 7771, "9.9.9", store.clone(), cc(&store)).await;
    let pid = running_pid(&host, "bundled-echo").await;
    let st = status_of(&host, "bundled-echo").unwrap();
    assert_eq!((st.approved, st.bundled), (Approved::Bundled, true));
    assert_eq!(serde_json::to_value(&st).unwrap()["approved"], "bundled");
    log_has(&home, "bundled-echo", "projects.list: ok").await;
    let err = host.revoke("bundled-echo").await.unwrap_err();
    assert_eq!(err.code(), "validation");
    assert!(err.to_string().contains("disable"), "{err}");
    assert_eq!(running_pid(&host, "bundled-echo").await, pid);
    assert!(store.lock().unwrap().plugin_approvals().unwrap().is_empty());
    host.disable("bundled-echo").await.unwrap();
    gone(pid).await;
    assert_eq!(
        status_of(&host, "bundled-echo").unwrap().status,
        Status::Disabled
    );
    host.enable("bundled-echo").await.unwrap();
    running_pid(&host, "bundled-echo").await;
    host.shutdown().await;
}

#[tokio::test]
async fn an_off_host_refuses_changes_with_a_conflict() {
    let host = Host::disabled();
    for r in [
        host.approve("x").await,
        host.revoke("x").await,
        host.disable("x").await,
        host.enable("x").await,
    ] {
        assert_eq!(r.unwrap_err().code(), "conflict");
    }
    assert_eq!(host.rescan().await.unwrap_err().code(), "conflict");
}

// ---- enforcement in dispatch ------------------------------------------------------------

fn cx(store: Arc<Mutex<Store>>, granted: &[&str], dir: &Path) -> SessionCx {
    SessionCx {
        plugin: "p".into(),
        core_version: "9.9.9".into(),
        granted: granted.iter().map(|g| g.to_string()).collect(),
        revoked: Arc::new(AtomicBool::new(false)),
        cc_views: cc(&store),
        store,
        timing: Timing::default(),
        log: Arc::new(LogFile::new(dir.join("p.log"), 1000)),
    }
}

fn cc(store: &Arc<Mutex<Store>>) -> CcViews {
    CcViews::new(store.clone())
}

/// `super::dispatch` is async; these tests are plain `#[test]`s.
fn dispatch(cx: &SessionCx, method: &str, p: Option<Value>) -> Result<Value, ErrBody> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(super::dispatch(cx, method, p))
}

#[test]
fn every_capability_in_the_method_table_is_a_real_one() {
    for (m, cap) in METHODS {
        if let Some(cap) = cap {
            assert!(super::super::CAPABILITIES.contains(cap), "{m}: {cap}");
        }
    }
}

#[test]
fn nothing_the_plugin_was_not_granted_is_allowed() {
    let t = tempfile::tempdir().unwrap();
    let store = store_in(t.path());
    let empty = cx(store.clone(), &[], t.path());
    let mut unapproved_calls_allowed = 0;
    let mut checked = 0;
    for (m, cap) in METHODS {
        let Some(cap) = cap else { continue };
        checked += 1;
        match dispatch(&empty, m, Some(json!({"id": 1}))) {
            Err(e) if e.code == "forbidden" && e.message.contains(cap) && e.message.contains(m) => {
            }
            _ => unapproved_calls_allowed += 1,
        }
    }
    assert!(checked >= 4);
    assert_eq!(unapproved_calls_allowed, 0);
    // A capability for one area grants nothing in another, and there is no wildcard.
    for granted in [&["projects.read"][..], &["*"][..], &["tasks"][..]] {
        let c = cx(store.clone(), granted, t.path());
        assert_eq!(
            dispatch(&c, "tasks.list", None).unwrap_err().code,
            "forbidden"
        );
    }
    // core.info needs none; a method with no table entry does not exist.
    assert_eq!(
        dispatch(&empty, "core.info", None).unwrap()["granted"],
        json!([])
    );
    for m in [
        "",
        "cc.nothing",
        "tasks.delete",
        "events.subscribe",
        "projects.list ",
    ] {
        assert_eq!(
            dispatch(&empty, m, None).unwrap_err().code,
            "usage",
            "{m:?}"
        );
    }
}

#[test]
fn granted_reads_return_what_their_api_twins_return() {
    let t = tempfile::tempdir().unwrap();
    let store = store_in(t.path());
    let (project, task) = {
        let mut s = store.lock().unwrap();
        let p = s.create_project("Alpha", None, None, None, None).unwrap();
        let task = s
            .create_task(
                p.id,
                "do the thing",
                Priority::High,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        (p, task)
    };
    let c = cx(store.clone(), &["projects.read", "tasks.read"], t.path());
    // What the API twins would serialise, read from the store first (the
    // dispatch locks the same store).
    let (projects, one_project, one_task, tasks) = {
        let s = store.lock().unwrap();
        let tasks: Vec<TaskSummary> = s
            .list_tasks(Some(project.id))
            .unwrap()
            .iter()
            .map(TaskSummary::from)
            .collect();
        (
            serde_json::to_value(s.list_projects().unwrap()).unwrap(),
            serde_json::to_value(s.get_project(project.id).unwrap()).unwrap(),
            serde_json::to_value(s.get_task(task.id).unwrap()).unwrap(),
            serde_json::to_value(tasks).unwrap(),
        )
    };
    assert_eq!(dispatch(&c, "projects.list", None).unwrap(), projects);
    assert_eq!(
        dispatch(&c, "project.get", Some(json!({"id": project.id}))).unwrap(),
        one_project
    );
    assert_eq!(
        dispatch(&c, "task.get", Some(json!({"id": task.id}))).unwrap(),
        one_task
    );
    let listed = dispatch(&c, "tasks.list", Some(json!({"project": project.id}))).unwrap();
    assert_eq!(listed[0]["id"], json!(task.id));
    assert_eq!(listed, tasks);
    // Core errors map as the API maps them; bad params are `usage`.
    assert_eq!(
        dispatch(&c, "project.get", Some(json!({"id": 999})))
            .unwrap_err()
            .code,
        "not_found"
    );
    for (m, p) in [
        ("project.get", json!({})),
        ("task.get", json!({"id": "x"})),
        ("tasks.list", json!({"status": "done"})),
    ] {
        assert_eq!(dispatch(&c, m, Some(p)).unwrap_err().code, "usage", "{m}");
    }
}

#[test]
fn a_plugin_being_stopped_for_good_is_refused_at_once() {
    let t = tempfile::tempdir().unwrap();
    let c = cx(store_in(t.path()), &["projects.read"], t.path());
    assert!(dispatch(&c, "projects.list", None).is_ok());
    c.revoked.store(true, Ordering::SeqCst);
    let e = dispatch(&c, "projects.list", None).unwrap_err();
    assert_eq!(e.code, "forbidden");
    assert!(e.message.contains("projects.read"), "{}", e.message);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_duplicate_id_in_a_rescan_leaves_the_running_plugin_alone() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_echo(&home, "first", &[], &[]);
    // A dev manifest in another `first/` directory repeats the id: invalid.
    let dup = install(&t.path().join("elsewhere"), "first", 1, &["./x"], &[]);
    let store = store_in(t.path());
    approve_in(&store, "first", &[]);
    let srcs = Sources {
        dev: vec![dup],
        ..sources(&home)
    };
    let host = Host::start(srcs, 7771, "9.9.9", store.clone(), cc(&store)).await;
    let pid = running_pid(&host, "first").await;
    let list = host.rescan().await.unwrap();
    assert_eq!(list.iter().filter(|s| s.id == "first").count(), 2);
    assert!(
        list.iter()
            .any(|s| s.id == "first" && s.status == Status::Invalid)
    );
    assert_eq!(running_pid(&host, "first").await, pid);
    host.rescan().await.unwrap();
    assert_eq!(running_pid(&host, "first").await, pid);
    host.shutdown().await;
}

// ---- ui routes' host side (task 3024) ---------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ui_source_and_log_tail_follow_the_manifest() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_echo(&home, "echo", &["projects.read"], &[]);
    // Give the manifest a ui section with a 3 s rpc timeout.
    let manifest = home.join("plugins/echo").join(MANIFEST_FILE);
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    v["ui"] = json!({"dir": "ui", "rpc_timeout_ms": 3000});
    std::fs::write(&manifest, v.to_string()).unwrap();
    let store = store_in(t.path());
    approve_in(&store, "echo", &["projects.read"]);
    let host = Host::start_with(
        sources(&home),
        7771,
        "9.9.9",
        store.clone(),
        cc(&store),
        Timing::default(),
    )
    .await;
    wait_for(&host, "echo", Duration::from_secs(8), "running", |s| {
        s.status == Status::Running
    })
    .await;

    let src = host.ui_source("echo").unwrap();
    assert!(
        matches!(&src.files, crate::core::plugins::ui::UiFiles::Dir(d) if *d == home.join("plugins/echo").join("ui"))
    );
    assert_eq!(src.rpc_timeout, Duration::from_secs(3));
    assert!(host.ui_source("nobody").is_none());

    // The rpc path the route takes: ui.call with {method, params, surface}.
    let out = host
        .call(
            "echo",
            "ui.call",
            json!({"method": "echo", "params": {"hello": "world"}, "surface": "page"}),
            src.rpc_timeout,
        )
        .await
        .unwrap();
    assert_eq!(out, json!({"hello": "world"}));

    // The host's own lines are in the tail, and `n` bounds it.
    let log = host.log_tail("echo", 200).unwrap();
    assert!(log.contains("[host]") && log.contains("running"), "{log}");
    assert_eq!(host.log_tail("echo", 1).unwrap().lines().count(), 1);
    assert!(host.log_tail("nobody", 5).is_none());
    host.shutdown().await;
}

// ---- cc.* methods and the cc.changed event (task 3025 S2) -------------------------------

use crate::core::cc_views::test_support::{WIDGET_CWD, recent_fixture, seed_session};

fn cc_cx(f: &crate::core::cc_views::test_support::RecentFixture, granted: &[&str]) -> SessionCx {
    SessionCx {
        cc_views: f.views.clone(),
        ..cx(f.store.clone(), granted, f.dir.path())
    }
}

#[test]
fn cc_methods_are_in_the_table_under_the_right_capability() {
    let cap = |m: &str| METHODS.iter().find(|(n, _)| *n == m).map(|(_, c)| *c);
    let reads = [
        "cc.dashboard",
        "cc.project_dashboard",
        "cc.scorecard",
        "cc.live",
        "cc.usage",
        "cc.session",
        "cc.session_graph",
        "cc.node_text",
        "cc.assignments",
    ];
    for m in reads {
        assert_eq!(cap(m), Some(Some("cc.read")), "{m}");
    }
    assert_eq!(cap("cc.assign"), Some(Some("cc.assign")));
    assert_eq!(cap("events.subscribe"), Some(None));
    assert_eq!(cap("events.unsubscribe"), Some(None));
}

#[test]
fn a_plugin_granted_only_cc_read_cannot_assign_and_one_granted_nothing_can_do_nothing() {
    let f = recent_fixture();
    let reader = cc_cx(&f, &["cc.read"]);
    let e = dispatch(
        &reader,
        "cc.assign",
        Some(json!({"session_id": "recent", "project_id": null})),
    )
    .unwrap_err();
    assert_eq!(e.code, "forbidden");
    assert!(e.message.contains("cc.assign"), "{}", e.message);
    assert!(dispatch(&reader, "cc.assignments", None).is_ok());

    let none = cc_cx(&f, &[]);
    for (m, cap) in METHODS.iter().filter(|(m, _)| m.starts_with("cc.")) {
        let e = dispatch(&none, m, Some(json!({}))).unwrap_err();
        assert_eq!(e.code, "forbidden", "{m}");
        assert!(e.message.contains(cap.unwrap()), "{m}: {}", e.message);
    }
    let mut subs = HashSet::new();
    let e = events_call(
        &none,
        &mut subs,
        "events.subscribe",
        Some(json!({"topics": ["cc.changed"]})),
    )
    .unwrap_err();
    assert_eq!(e.code, "forbidden");
    assert!(e.message.contains("cc.read"), "{}", e.message);
    assert!(subs.is_empty());
    // An unknown topic is `usage`, and one bad topic applies none of the batch.
    let ok = cc_cx(&f, &["cc.read"]);
    for topics in [json!(["nope"]), json!(["cc.changed", "nope"])] {
        let e = events_call(
            &ok,
            &mut subs,
            "events.subscribe",
            Some(json!({ "topics": topics })),
        )
        .unwrap_err();
        assert_eq!(e.code, "usage");
        assert!(subs.is_empty());
    }
    let held = events_call(
        &ok,
        &mut subs,
        "events.subscribe",
        Some(json!({"topics": ["cc.changed"]})),
    )
    .unwrap();
    assert_eq!(held, json!({"topics": ["cc.changed"]}));
    let held = events_call(
        &ok,
        &mut subs,
        "events.unsubscribe",
        Some(json!({"topics": ["cc.changed"]})),
    )
    .unwrap();
    assert_eq!(held, json!({"topics": []}));
}

/// The pre-split computation: collect straight off the store, truncated.
fn direct(store: &Arc<Mutex<Store>>, window: &str, paths: Option<&[&str]>) -> Value {
    let store = store.lock().unwrap();
    let mut dash = match paths {
        Some(p) => crate::core::cc::collect_for_project(&store, window, p).unwrap(),
        None => crate::core::cc::collect(&store, window).unwrap(),
    };
    dash.sessions.truncate(crate::core::cc::MAX_SESSION_ROWS);
    sans_clock(serde_json::to_value(&dash).unwrap())
}

/// A dashboard minus the second it was computed in, which two calls can straddle.
fn sans_clock(mut dash: Value) -> Value {
    dash.as_object_mut().unwrap().remove("generated_at_unix");
    dash
}

#[test]
fn dashboards_through_dispatch_equal_the_direct_computation() {
    let f = recent_fixture();
    let c = cc_cx(&f, &["cc.read"]);
    let mut counts = Vec::new();
    for window in ["7d", "30d"] {
        let got =
            sans_clock(dispatch(&c, "cc.dashboard", Some(json!({"window": window}))).unwrap());
        assert_eq!(got, direct(&f.store, window, None), "{window}");
        counts.push(got["sessions"].as_array().unwrap().len());
        let got = sans_clock(
            dispatch(
                &c,
                "cc.project_dashboard",
                Some(json!({"project": f.project_id, "window": window})),
            )
            .unwrap(),
        );
        assert_eq!(
            got,
            direct(&f.store, window, Some(&[WIDGET_CWD])),
            "{window}"
        );
        assert_eq!(
            got["sessions"].as_array().unwrap().len(),
            1,
            "project {window}"
        );
    }
    // Not vacuous: 7d holds the recent session, 30d also the older one.
    assert_eq!(counts, vec![1, 2]);
    // The default window is 30d, as over HTTP.
    let got = sans_clock(dispatch(&c, "cc.dashboard", None).unwrap());
    assert_eq!(got, direct(&f.store, "30d", None));
}

#[test]
fn cc_errors_and_params_follow_the_http_twins() {
    let f = recent_fixture();
    let c = cc_cx(&f, &["cc.read", "cc.assign"]);
    let code = |m: &str, p: Value| dispatch(&c, m, Some(p)).unwrap_err().code;
    assert_eq!(code("cc.session", json!({"id": "nope"})), "not_found");
    assert_eq!(code("cc.session_graph", json!({"id": "nope"})), "not_found");
    assert_eq!(
        code("cc.project_dashboard", json!({"project": 99999})),
        "not_found"
    );
    // Mistyped, missing and unknown params are `usage`.
    assert_eq!(code("cc.dashboard", json!({"window": 7})), "usage");
    assert_eq!(code("cc.dashboard", json!({"windows": "7d"})), "usage");
    assert_eq!(code("cc.project_dashboard", json!({})), "usage");
    assert_eq!(code("cc.session", json!({})), "usage");
    assert_eq!(code("cc.node_text", json!({"session": "recent"})), "usage");
    assert_eq!(code("cc.live", json!({"minutes": "x"})), "usage");
    assert_eq!(code("cc.assignments", json!({"x": 1})), "usage");
    // `project_id` is required: a missing key is `usage`, never a removal.
    assert_eq!(code("cc.assign", json!({"session_id": "recent"})), "usage");
    assert_eq!(
        code(
            "cc.assign",
            json!({"session_id": "recent", "project_id": 1, "x": 1})
        ),
        "usage"
    );
    // A null removes: nothing assigned is `not_found`; after setting, a row comes back.
    assert_eq!(
        code(
            "cc.assign",
            json!({"session_id": "recent", "project_id": null})
        ),
        "not_found"
    );
    let set = dispatch(
        &c,
        "cc.assign",
        Some(json!({"session_id": "recent", "project_id": f.project_id})),
    )
    .unwrap();
    assert_eq!(set.as_array().unwrap().len(), 1);
    assert_eq!(dispatch(&c, "cc.assignments", None).unwrap(), set);
    let removed = dispatch(
        &c,
        "cc.assign",
        Some(json!({"session_id": "recent", "agent_id": null, "project_id": null})),
    )
    .unwrap();
    assert_eq!(removed, set);
}

/// True when nothing arrives for a moment.
async fn no_frame(client: &mut tokio::io::DuplexStream) -> bool {
    tokio::time::timeout(Duration::from_millis(300), codec::read_message(client))
        .await
        .is_err()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subscriber_gets_one_ev_when_the_cc_stamp_moves() {
    let f = recent_fixture();
    let c = Arc::new(cc_cx(&f, &["cc.read"]));
    let (mut client, server) = tokio::io::duplex(1 << 16);
    let (_cmd_tx, cmd_rx) = mpsc::channel(4);
    let task = tokio::spawn(session(server, cmd_rx, c));
    let req = |id, m: &str, topics: Value| Message::Req {
        id,
        m: m.into(),
        p: Some(json!({ "topics": topics })),
    };
    // A move before subscribing is not delivered afterwards.
    seed_session(&mut f.store.lock().unwrap(), "early", WIDGET_CWD, 5, 20);
    f.views.dashboard(Some("7d".into())).await.unwrap();
    codec::write_message(
        &mut client,
        &req(1, "events.subscribe", json!(["cc.changed"])),
    )
    .await
    .unwrap();
    let Ok(Decoded::Msg(res)) = codec::read_message(&mut client).await else {
        panic!("no res")
    };
    let (id, result) = res.into_result().unwrap();
    assert_eq!(
        (id, result.unwrap()),
        (1, json!({"topics": ["cc.changed"]}))
    );
    f.views.dashboard(Some("7d".into())).await.unwrap();
    assert!(no_frame(&mut client).await, "an unmoved stamp sent an ev");

    seed_session(&mut f.store.lock().unwrap(), "late", WIDGET_CWD, 6, 21);
    f.views.dashboard(Some("7d".into())).await.unwrap();
    let want = f.store.lock().unwrap().cc_stamp().unwrap();
    let Ok(Decoded::Msg(Message::Ev { topic, p })) = codec::read_message(&mut client).await else {
        panic!("no ev")
    };
    assert_eq!((topic.as_str(), p), ("cc.changed", json!({"stamp": want})));
    // Seen again with no further move: no second ev.
    f.views.dashboard(Some("7d".into())).await.unwrap();
    assert!(no_frame(&mut client).await, "a second ev for one move");

    // Unsubscribed, a move is not delivered.
    codec::write_message(
        &mut client,
        &req(2, "events.unsubscribe", json!(["cc.changed"])),
    )
    .await
    .unwrap();
    let Ok(Decoded::Msg(_)) = codec::read_message(&mut client).await else {
        panic!("no res")
    };
    seed_session(&mut f.store.lock().unwrap(), "later", WIDGET_CWD, 7, 22);
    f.views.dashboard(Some("7d".into())).await.unwrap();
    assert!(
        no_frame(&mut client).await,
        "an unsubscribed session got an ev"
    );
    drop(client);
    let _ = task.await;
}

// ---- the CC Dashboard plugin, as a real process (task 3025) -------------------------------------

/// Installs the real plugin code (the example binary) as `cc-dashboard` with
/// `perms`, replacing the bundled one (an installed id wins), and approves it.
fn install_cc_dashboard(home: &Path, store: &Arc<Mutex<Store>>, perms: &[&str]) {
    let exe = example_exe("plugin_cc_dashboard");
    install(home, "cc-dashboard", 1, &[exe.to_str().unwrap()], perms);
    approve_in(store, "cc-dashboard", perms);
}

async fn cc_call(host: &Host, method: &str, params: Value) -> Result<Value, ErrBody> {
    host.call(
        "cc-dashboard",
        "ui.call",
        json!({"method": method, "params": params, "surface": "page"}),
        Duration::from_secs(20),
    )
    .await
}

/// How many leaf fields differ between two JSON values (a missing key or a
/// different array length counts each leaf under it as one).
fn field_diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let p = format!("{path}/{k}");
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => field_diff(l, r, &p, out),
                    _ => out.push(p),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                let p = format!("{path}[{i}]");
                match (x.get(i), y.get(i)) {
                    (Some(l), Some(r)) => field_diff(l, r, &p, out),
                    _ => out.push(p),
                }
            }
        }
        _ if a == b => {}
        _ => out.push(path.to_string()),
    }
}

async fn cc_host(
    f: &crate::core::cc_views::test_support::RecentFixture,
    perms: &[&str],
) -> (tempfile::TempDir, Host) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    install_cc_dashboard(&home, &f.store, perms);
    let host = Host::start(sources(&home), 1, "9.9.9", f.store.clone(), f.views.clone()).await;
    running_pid(&host, "cc-dashboard").await;
    (t, host)
}

/// Acceptance `dashboard_json_diff = 0 fields`, through the real plugin
/// process. LOUD: `generated_at_unix` is a wall-clock stamp that the cached
/// view and the direct computation take at different instants, so it is the
/// one field normalised: it must lie in [before, after + 1] of the call (so it
/// is still checked), and is then set equal before the field diff.
#[tokio::test]
async fn cc_dashboard_through_the_plugin_equals_the_direct_computation_except_the_generated_at_stamp()
 {
    use crate::core::cc;
    let f = recent_fixture();
    let (_t, host) = cc_host(&f, &["cc.read", "cc.assign", "projects.read"]).await;
    let widget = [WIDGET_CWD];
    let mut sessions_by_window = Vec::new();
    let mut total_diff = 0;
    for window in ["7d", "30d"] {
        for project in [false, true] {
            let (method, params) = if project {
                (
                    "cc.project_dashboard",
                    json!({"project": f.project_id, "window": window}),
                )
            } else {
                ("cc.dashboard", json!({"window": window}))
            };
            let before = now_secs();
            let mut got = cc_call(&host, method, params).await.unwrap();
            let after = now_secs();
            let want = {
                let store = f.store.lock().unwrap();
                let mut dash = if project {
                    cc::collect_for_project(&store, window, &widget).unwrap()
                } else {
                    cc::collect(&store, window).unwrap()
                };
                dash.sessions.truncate(cc::MAX_SESSION_ROWS);
                let mut v = serde_json::to_value(&dash).unwrap();
                let stamp = got["generated_at_unix"].as_i64().unwrap();
                assert!(
                    (before - 1..=after + 1).contains(&stamp),
                    "{method} {window}: stamp {stamp} outside [{before}, {after}]"
                );
                v["generated_at_unix"] = got["generated_at_unix"].clone();
                v
            };
            got["generated_at_unix"] = want["generated_at_unix"].clone();
            let mut diffs = Vec::new();
            field_diff(&got, &want, "", &mut diffs);
            println!(
                "dashboard_json_diff {method} {window}: {} fields",
                diffs.len()
            );
            assert!(diffs.is_empty(), "{method} {window} differs at {diffs:?}");
            total_diff += diffs.len();
            if !project {
                sessions_by_window.push(got["sessions"].as_array().unwrap().len());
            }
        }
    }
    println!("dashboard_json_diff total: {total_diff} fields");
    // Non-empty and different: 7d sees one session, 30d two.
    assert_eq!(sessions_by_window, vec![1, 2]);
}

#[tokio::test]
async fn cc_dashboard_plugin_refuses_methods_outside_its_allowlist_before_core() {
    let f = recent_fixture();
    let (_t, host) = cc_host(&f, &["cc.read", "cc.assign", "projects.read"]).await;
    for m in ["tasks.list", "project.get", "cc.reset", "core.info", ""] {
        let e = cc_call(&host, m, json!({})).await.unwrap_err();
        assert_eq!(e.code, "usage", "{m}: {e:?}");
        assert!(e.message.contains("not available"), "{m}: {}", e.message);
    }
    // A malformed ui.call (no method) is refused the same way.
    let e = host
        .call(
            "cc-dashboard",
            "ui.call",
            json!({"params": {}}),
            Duration::from_secs(5),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, "usage");
    // The refusals came from the plugin, not core: core would have said
    // `forbidden` (tasks.list, project.get are not granted) or its own unknown
    // method text, never the plugin's wording asserted above. An allowed
    // method still works afterwards.
    cc_call(&host, "projects.list", json!({})).await.unwrap();
}

#[tokio::test]
async fn a_cc_read_only_plugin_gets_forbidden_for_assign_and_still_reads() {
    let f = recent_fixture();
    let (_t, host) = cc_host(&f, &["cc.read"]).await;
    let e = cc_call(
        &host,
        "cc.assign",
        json!({"session_id": "recent", "agent_id": null, "project_id": null}),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "forbidden");
    assert!(e.message.contains("cc.assign"), "{}", e.message);
    let d = cc_call(&host, "cc.dashboard", json!({"window": "7d"}))
        .await
        .unwrap();
    assert_eq!(d["sessions"].as_array().unwrap().len(), 1);
    // projects.read was not granted either.
    let e = cc_call(&host, "projects.list", json!({}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "forbidden");
}

#[test]
fn the_bundled_cc_dashboard_manifest_is_valid_and_asks_for_exactly_its_three_capabilities() {
    let home = tempfile::tempdir().unwrap();
    let found = Sources {
        home: home.path().to_path_buf(),
        bundled: crate::core::plugins::manifest::BUNDLED
            .iter()
            .map(|t| t.to_string())
            .collect(),
        ..Sources::default()
    }
    .discover();
    let s = found.iter().find(|s| s.id == "cc-dashboard").unwrap();
    assert_eq!(s.verdict, Verdict::Ready);
    assert!(s.bundled);
    assert_eq!(s.permissions, vec!["cc.assign", "cc.read", "projects.read"]);
    assert_eq!(s.entry, vec!["$NARU_EXE", "plugin-run", "cc-dashboard"]);
    assert_eq!(s.dir, home.path());
    let ui = s.ui.as_ref().unwrap();
    assert_eq!(ui.rpc_timeout_ms, 120_000);
    assert_eq!(ui.page.as_ref().unwrap().path, "index.html");
    assert!(ui.page.as_ref().unwrap().nav);
}
