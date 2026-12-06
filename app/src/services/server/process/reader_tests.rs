//! Real production readers/cache/sink/Stop. No Java, sleeps, network or
//! substituted handlers; receive/EOF barriers bound all waits.
use super::*;
use crate::services::events::{ChannelSink, SinkEvent};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::io::{AsyncWriteExt, DuplexStream};
type Events = tokio::sync::mpsc::UnboundedReceiver<SinkEvent>;
fn child(script: &str) -> Child {
    tokio::process::Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}
async fn install(
    pm: &ProcessManager,
    players: &PlayersCache,
    id: &str,
    root: &Path,
    session: Instant,
    mut child: Child,
    reader_capacity: (usize, usize),
) -> Arc<std::sync::Mutex<RingBuffer>> {
    let stdin = child.stdin.take();
    let console = Arc::new(std::sync::Mutex::new(RingBuffer::new(reader_capacity.1)));
    let mut running = pm.running.lock().await;
    pm.activate_players(id, root.to_path_buf(), session, players)
        .await;
    pm.activate_console(
        id,
        root.to_path_buf(),
        session,
        console.clone(),
        reader_capacity.0,
    );
    running.insert(
        id.into(),
        RunningServer {
            pid: child.id().unwrap(),
            child: Arc::new(tokio::sync::Mutex::new(child)),
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            stop_requested: Arc::new(AtomicBool::new(false)),
            console: console.clone(),
            started_at: session,
        },
    );
    console
}
async fn update(rx: &mut Events) -> (String, Vec<String>, i32, PathBuf, Instant) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let SinkEvent::PlayersScoped {
                id,
                names,
                max,
                root,
                session,
            } = rx.recv().await.unwrap()
            {
                return (id, names, max, root, session);
            }
        }
    })
    .await
    .expect("current reader must publish despite another server's running lock")
}
async fn finish(writer: &mut DuplexStream, reader: tokio::task::JoinHandle<()>) {
    writer.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), reader)
        .await
        .unwrap()
        .unwrap();
}
fn assert_tail(pm: &ProcessManager, rx: &mut Events, diagnostics: &[&str], expected: usize) {
    let snapshot = console_snapshot(pm, "alpha", false);
    let scope = pm.console_sessions.lock().unwrap()["alpha"].scope.clone();
    assert_eq!(snapshot.lines.len(), expected);
    for text in diagnostics {
        assert!(
            snapshot.lines.iter().any(|(_, s)| s.as_str() == *text),
            "missing tail diagnostic {text}"
        );
    }
    assert_eq!(
        snapshot
            .lines
            .iter()
            .filter(|(_, s)| s.ends_with("-- EOF --"))
            .count(),
        1
    );
    assert!(
        snapshot.lines.last().unwrap().1.ends_with("-- EOF --"),
        "EOF follows BOTH pipe tails"
    );
    let mut forwarded = vec![];
    while let Ok(event) = rx.try_recv() {
        match event {
            SinkEvent::ConsoleScoped {
                id,
                sequence,
                line,
                scope: record_scope,
            } => {
                assert_eq!(id, "alpha");
                assert_eq!(record_scope.root, scope.root);
                assert_eq!(record_scope.session, scope.session);
                assert!(record_scope.is_current_for(&id));
                assert!(!record_scope.is_current_for("wrong-id"));
                forwarded.push((sequence, line));
            }
            SinkEvent::PlayersScoped { .. } => {
                panic!("retired player session must not publish late online updates")
            }
            _ => {}
        }
    }
    assert_eq!(
        forwarded, snapshot.lines,
        "actual forwarded records equal the retained snapshot, including final diagnostics and EOF"
    );
}

// Delay only external readiness; neither the reader nor lifecycle handler is
// replaced. In particular the child has really exited before either read starts.
struct PausedPipe<R> {
    source: R,
    permit: Option<tokio::sync::oneshot::Receiver<()>>,
}
impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for PausedPipe<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::future::Future;
        if let Some(permit) = self.permit.as_mut() {
            if std::pin::Pin::new(permit).poll(cx).is_pending() {
                return std::task::Poll::Pending;
            }
            self.permit = None;
        }
        std::pin::Pin::new(&mut self.source).poll_read(cx, buf)
    }
}
fn paused<R>(source: R) -> (tokio::sync::oneshot::Sender<()>, PausedPipe<R>) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    (
        tx,
        PausedPipe {
            source,
            permit: Some(rx),
        },
    )
}

async fn delayed_tail(natural_exit: bool) {
    let temp = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: temp.path().to_string_lossy().into(),
        notify_desktop: false,
        notify_on_crash: false,
        ..Default::default()
    };
    let root = settings.server_folder("alpha");
    std::fs::create_dir(&root).unwrap();
    let pm = ProcessManager::default();
    let cache = PlayersCache::default();
    let session = Instant::now();
    let final_script =
        "printf 'FINAL-STDOUT\\n[INFO]: Late joined the game\\n'; printf 'FINAL-STDERR\\n' >&2";
    let script = if natural_exit {
        final_script.to_string()
    } else {
        format!("read command; {final_script}")
    };
    let mut child = child(&script);
    let (stdout_release, stdout) = paused(child.stdout.take().unwrap());
    let (stderr_release, stderr) = paused(child.stderr.take().unwrap());
    let console = install(&pm, &cache, "alpha", &root, session, child, (2, 8)).await;
    cache
        .lock()
        .await
        .insert("alpha".into(), (vec!["LiveBefore".into()], 20));
    let (sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(sink);
    let out = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stdout,
        console.clone(),
        cache.clone(),
        false,
        root.clone(),
        session,
        pm.clone(),
    );
    let err = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stderr,
        console,
        cache.clone(),
        false,
        root.clone(),
        session,
        pm.clone(),
    );
    if natural_exit {
        let meta:ServerMeta=serde_json::from_value(serde_json::json!({"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"fixture","jar":"absent-never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"auto_restart_on_crash":false})).unwrap();
        super::super::manager::save_meta(&root, &meta).unwrap();
        let context = RestartContext {
            settings,
            meta,
            pm: pm.clone(),
            system: Arc::new(tokio::sync::Mutex::new(sysinfo::System::new())),
            players: cache.clone(),
            sink: sink.clone(),
            ui_visible: Arc::new(AtomicBool::new(true)),
        };
        spawn_monitor(sink.clone(), "alpha".into(), pm.clone(), context, session);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if matches!(rx.recv().await.unwrap(),SinkEvent::Exit{id,..}if id=="alpha") {
                    break;
                }
            }
        })
        .await
        .unwrap();
    } else {
        tokio::time::timeout(Duration::from_secs(3), stop(sink.as_ref(), &pm, "alpha"))
            .await
            .unwrap()
            .unwrap();
    }
    assert!(pm.running.lock().await.is_empty());
    assert!(pm.player_sessions.lock().await.is_empty());
    assert!(console_snapshot(&pm, "alpha", false).lines.is_empty());
    // Stdout EOF must not preempt deliberately later stderr diagnostics.
    stdout_release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), out)
        .await
        .unwrap()
        .unwrap();
    let partial = console_snapshot(&pm, "alpha", false);
    assert!(partial.lines.iter().any(|(_, s)| s == "FINAL-STDOUT"));
    assert!(!partial.lines.iter().any(|(_, s)| s.ends_with("-- EOF --")));
    stderr_release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), err)
        .await
        .unwrap()
        .unwrap();
    assert_tail(
        &pm,
        &mut rx,
        &[
            "FINAL-STDOUT",
            "FINAL-STDERR",
            "[INFO]: Late joined the game",
        ],
        4,
    );
    assert_eq!(cache.lock().await["alpha"], (vec!["LiveBefore".into()], 20));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopped_current_process_keeps_delayed_stdout_stderr_and_one_final_eof() {
    delayed_tail(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn normally_exited_current_process_keeps_delayed_stdout_stderr_and_one_final_eof() {
    delayed_tail(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn directory_root_aba_revokes_queued_events_and_delayed_old_pipes() {
    use crate::{
        app_core::{self, CoreState},
        services::autostart::DesktopAutostart,
    };
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    std::fs::create_dir_all(a.join("alpha")).unwrap();
    std::fs::create_dir_all(b.join("alpha")).unwrap();
    let settings = Settings {
        servers_dir: a.to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = CoreState::new(settings.clone());
    let pm = &core.process;
    let session = Instant::now();
    let mut child =
        child("read command; printf 'OLD-ROOT-STDOUT\\n'; printf 'OLD-ROOT-STDERR\\n' >&2");
    let (tx_out, stdout) = paused(child.stdout.take().unwrap());
    let (tx_err, stderr) = paused(child.stderr.take().unwrap());
    let root = a.join("alpha");
    let console = install(pm, &core.players, "alpha", &root, session, child, (2, 8)).await;
    let (sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(sink);
    let out = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stdout,
        console.clone(),
        core.players.clone(),
        false,
        root.clone(),
        session,
        pm.clone(),
    );
    let err = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stderr,
        console.clone(),
        core.players.clone(),
        false,
        root.clone(),
        session,
        pm.clone(),
    );
    pm.publish_console(
        "alpha",
        &root,
        session,
        &console,
        "QUEUED-BEFORE-ROOT-CHANGE".into(),
        sink.as_ref(),
    );
    let queued = rx.recv().await.unwrap();
    let scope = match &queued {
        SinkEvent::ConsoleScoped { scope, .. } => scope.clone(),
        _ => panic!("expected actual production console publication"),
    };
    assert!(scope.is_current_for("alpha"));
    stop(sink.as_ref(), pm, "alpha").await.unwrap();
    assert!(
        scope.is_current_for("alpha"),
        "normal Stop retains the current console tail identity"
    );
    let auto = Arc::new(DesktopAutostart {
        config_root: temp.path().join("autostart"),
        executable: temp.path().join("not-executed"),
    });
    let mut next = settings.clone();
    next.servers_dir = b.to_string_lossy().into();
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto.clone(),
        next,
        None,
        false,
    )
    .await
    .unwrap();
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto,
        settings,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        core.directory_epoch
            .load(std::sync::atomic::Ordering::Acquire),
        2
    );
    assert!(
        !scope.is_current_for("alpha"),
        "queued pre-change records cannot become valid after root A B A"
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        out.await.unwrap();
        err.await.unwrap();
    })
    .await
    .expect("obsolete idle pipes must cancel without needing external readiness");
    assert!(tx_out.send(()).is_err());
    assert!(tx_err.send(()).is_err());
    assert!(console_snapshot(pm, "alpha", false).lines.is_empty());
    while let Ok(event) = rx.try_recv() {
        assert!(
            !matches!(
                event,
                SinkEvent::ConsoleScoped { .. } | SinkEvent::PlayersScoped { .. }
            ),
            "obsolete pipe produced a new event"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_server_running_lock_does_not_drop_join_list_or_leave() {
    let root = tempfile::tempdir().unwrap();
    let pm = ProcessManager::default();
    let cache = PlayersCache::default();
    let session = Instant::now();
    let console = install(
        &pm,
        &cache,
        "beta",
        root.path(),
        session,
        child("read value"),
        (2, 8),
    )
    .await;
    cache
        .lock()
        .await
        .insert("beta".into(), (vec!["Alice".into()], 20));
    let (sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(sink);
    let (mut out, out_read) = tokio::io::duplex(64);
    let (mut err, err_read) = tokio::io::duplex(64);
    let out_task = spawn_console_reader(
        sink.clone(),
        "beta".into(),
        out_read,
        console.clone(),
        cache.clone(),
        false,
        root.path().into(),
        session,
        pm.clone(),
    );
    let err_task = spawn_console_reader(
        sink.clone(),
        "beta".into(),
        err_read,
        console.clone(),
        cache.clone(),
        false,
        root.path().into(),
        session,
        pm.clone(),
    );
    // Same lock held by Alpha's Stop/child.wait. Retain it until publication
    // AND both EOFs, not just until the pipe accepts the bytes.
    let running = pm.running.lock().await;
    out.write_all(b"[INFO]: Bob joined the game\n")
        .await
        .unwrap();
    assert_eq!(
        update(&mut rx).await,
        (
            "beta".into(),
            vec!["Alice".into(), "Bob".into()],
            20,
            root.path().into(),
            session
        )
    );
    out.write_all(b"There are 2 of a max of 40 players online: Bob, Carol\n")
        .await
        .unwrap();
    assert_eq!(update(&mut rx).await.1, vec!["Bob", "Carol"]);
    err.write_all(b"[INFO]: Bob left the game\n").await.unwrap();
    assert_eq!(
        update(&mut rx).await,
        (
            "beta".into(),
            vec!["Carol".into()],
            40,
            root.path().into(),
            session
        )
    );
    assert_eq!(cache.lock().await["beta"], (vec!["Carol".into()], 40));
    finish(&mut out, out_task).await;
    finish(&mut err, err_task).await;
    assert_eq!(
        console.lock().unwrap().len(),
        4,
        "three lines and one EOF marker"
    );
    drop(running);
    kill(sink.as_ref(), &pm, "beta").await.unwrap();
    assert!(pm.player_sessions.lock().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn obsolete_reader_cannot_publish_after_same_id_same_root_restart() {
    let root = tempfile::tempdir().unwrap();
    let pm = ProcessManager::default();
    let cache = PlayersCache::default();
    let old = Instant::now();
    let current = old + Duration::from_nanos(1);
    let old_console = install(
        &pm,
        &cache,
        "alpha",
        root.path(),
        old,
        child("read value"),
        (1, 8),
    )
    .await;
    let (sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(sink);
    let (mut stale, stale_read) = tokio::io::duplex(64);
    let stale_task = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stale_read,
        old_console.clone(),
        cache.clone(),
        false,
        root.path().into(),
        old,
        pm.clone(),
    );
    stale
        .write_all(b"[INFO]: Old joined the game\n")
        .await
        .unwrap();
    assert_eq!(update(&mut rx).await.4, old);
    let old_scope = pm.console_sessions.lock().unwrap()["alpha"].scope.clone();
    let console = install(
        &pm,
        &cache,
        "alpha",
        root.path(),
        current,
        child("read value"),
        (1, 8),
    )
    .await;
    assert!(
        !old_scope.is_current_for("alpha"),
        "already queued old events are revoked too"
    );
    cache
        .lock()
        .await
        .insert("alpha".into(), (vec!["NewOwner".into()], 20));
    let running = pm.running.lock().await;
    // Supersession may already have closed the obsolete read end; otherwise
    // buffered late bytes must never be published into the new scope.
    let _ = stale
        .write_all(b"There are 1 of a max of 99 players online: Obsolete\n")
        .await;
    finish(&mut stale, stale_task).await;
    assert_eq!(cache.lock().await["alpha"], (vec!["NewOwner".into()], 20));
    assert!(
        rx.try_recv().is_err(),
        "no old console/player/EOF after restart"
    );
    assert!(console_snapshot(&pm, "alpha", false).lines.is_empty());
    assert_eq!(
        old_console.lock().unwrap().to_vec(),
        vec!["[INFO]: Old joined the game"]
    );
    let (mut out, reader) = tokio::io::duplex(64);
    let task = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        reader,
        console,
        cache.clone(),
        false,
        root.path().into(),
        current,
        pm.clone(),
    );
    out.write_all(b"[INFO]: Charlie joined the game\n")
        .await
        .unwrap();
    assert_eq!(
        update(&mut rx).await,
        (
            "alpha".into(),
            vec!["NewOwner".into(), "Charlie".into()],
            20,
            root.path().into(),
            current
        )
    );
    finish(&mut out, task).await;
    drop(running);
    kill(sink.as_ref(), &pm, "alpha").await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_stop_drains_both_real_child_pipes_without_running_lock_deadlock() {
    let root = tempfile::tempdir().unwrap();
    let pm = ProcessManager::default();
    let cache = PlayersCache::default();
    let session = Instant::now();
    // Both pipes exceed kernel capacity. A blocked reader would take Stop's
    // 30-second fallback, not the bounded timeout below.
    let mut child=child("read command; i=0; while [ \"$i\" -lt 2048 ]; do printf 'stdout-abcdefghijklmnopqrstuvwxyz-012345678901234567890123456789\\n'; printf 'stderr-abcdefghijklmnopqrstuvwxyz-012345678901234567890123456789\\n' >&2; i=$((i+1)); done; printf 'FINAL-STDOUT\\n'; printf 'FINAL-STDERR\\n' >&2");
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let console = install(&pm, &cache, "alpha", root.path(), session, child, (2, 8000)).await;
    let (sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(sink);
    let out = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stdout,
        console.clone(),
        cache.clone(),
        false,
        root.path().into(),
        session,
        pm.clone(),
    );
    let err = spawn_console_reader(
        sink.clone(),
        "alpha".into(),
        stderr,
        console.clone(),
        cache,
        false,
        root.path().into(),
        session,
        pm.clone(),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        stop(sink.as_ref(), &pm, "alpha").await.unwrap();
        out.await.unwrap();
        err.await.unwrap();
    })
    .await
    .expect("Stop must drain stdout AND stderr before child.wait finishes");
    assert!(pm.running.lock().await.is_empty());
    assert!(pm.player_sessions.lock().await.is_empty());
    assert!(console.lock().unwrap().len() <= 8000);
    assert_tail(&pm, &mut rx, &["FINAL-STDOUT", "FINAL-STDERR"], 4099);
}
