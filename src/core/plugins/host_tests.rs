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
    let host = Host::start(sources(&home), 1, "9.9.9", store).await;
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
    let host = Host::start_with(sources(&home), 7771, "9.9.9", store.clone(), timing).await;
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
        store,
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
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone()).await;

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
    let host = Host::start(sources(&home), 7771, "9.9.9", store_in(t.path())).await;
    host.approve("echo").await.unwrap();
    let pid = running_pid(&host, "echo").await;
    host.shutdown().await;
    gone(pid).await;
    // A new serve: new Store on the same file, no approve call.
    let host = Host::start(sources(&home), 7771, "9.9.9", store_in(t.path())).await;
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
    let host = Host::start(sources(&home), 7771, "9.9.9", store.clone()).await;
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
    let host = Host::start(sources, 7771, "9.9.9", store.clone()).await;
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
        store,
        timing: Timing::default(),
        log: Arc::new(LogFile::new(dir.join("p.log"), 1000)),
    }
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
        "cc.dashboard",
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
    let host = Host::start(srcs, 7771, "9.9.9", store).await;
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
    let host = Host::start_with(sources(&home), 7771, "9.9.9", store, Timing::default()).await;
    wait_for(&host, "echo", Duration::from_secs(8), "running", |s| {
        s.status == Status::Running
    })
    .await;

    let src = host.ui_source("echo").unwrap();
    assert_eq!(src.root, home.join("plugins/echo").join("ui"));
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
