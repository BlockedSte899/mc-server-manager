//! Review regressions: real Start/Stop/Kill/monitor with barriers exclusively
//! in EventSink, never copied lifecycle handlers. Native delivery is captured.
use super::lifecycle_tests::Fixture;
use super::*;
use std::{
    sync::{atomic::AtomicUsize, mpsc, Mutex},
    time::Duration,
};

#[cfg(target_os = "linux")]
#[tokio::test]
async fn full_restore_retires_prechecked_aba_watchdog_and_console_under_reservation() {
    use crate::services::{
        server::{backups, runtime},
        utils::RingBuffer,
    };
    use std::fs;
    for ops in [
        backups::RestoreOps::NATIVE,
        backups::RestoreOps::FAILED_CLEANUP,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: temp.path().to_string_lossy().into(),
            ..Default::default()
        };
        let alpha = settings.server_folder("alpha");
        fs::create_dir(&alpha).unwrap();
        fs::write(alpha.join("server.json"), br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"auto_restart_on_crash":true}"#).unwrap();
        let t = backups::Target::open(temp.path(), "alpha").unwrap();
        backups::create(&t, std::time::SystemTime::now(), || Ok(())).unwrap();
        let e = backups::load(&t).unwrap().1.remove(0);
        let pm = ProcessManager::default();
        let session = Instant::now();
        for id in ["alpha", "beta"] {
            let buffer = Arc::new(Mutex::new(RingBuffer::new(8)));
            buffer.lock().unwrap().push(format!("old {id}"));
            pm.activate_console(
                id,
                settings
                    .server_folder(id)
                    .canonicalize()
                    .unwrap_or_else(|_| settings.server_folder(id)),
                session,
                buffer,
                0,
            );
        }
        let ticket = RestartTicket {
            session,
            root: alpha.canonicalize().unwrap(),
            epoch: pm.directory_epoch.load(Ordering::Acquire),
        };
        let scope = pm.console_sessions.lock().unwrap()["alpha"].scope.clone();
        assert!(pm.running.lock().await.is_empty());
        assert!(check_restart_ticket(&pm, &settings, "alpha", &ticket).is_ok());
        let lease = runtime::reserve(&pm, &settings, "alpha", true)
            .await
            .unwrap();
        let denied = backups::restore_reserved(
            &t,
            &e,
            std::time::SystemTime::now(),
            || Err("denied".into()),
            &lease,
            &ops,
        );
        assert_eq!(denied.unwrap_err(), "denied");
        assert!(scope.is_current_for("alpha"));
        let applied = backups::restore_reserved(
            &t,
            &e,
            std::time::SystemTime::now(),
            || Ok(()),
            &lease,
            &ops,
        )
        .unwrap();
        assert!(matches!(
            applied,
            backups::RestoreOutcome::Applied | backups::RestoreOutcome::AppliedWarning(_)
        ));
        assert!(pm.busy("alpha"));
        assert!(!scope.is_current_for("alpha"));
        assert!(console_snapshot(&pm, "alpha", false).lines.is_empty());
        assert!(!console_snapshot(&pm, "beta", false).lines.is_empty());
        drop(lease);
        // Same pathname/ID and no running child, even after an earlier valid
        // check. Exercise actual watchdog start admission before any Java I/O.
        assert_eq!(alpha.canonicalize().unwrap(), ticket.root);
        let meta = super::super::manager::find_server(&settings, "alpha").unwrap();
        let result = start_admitted(
            Arc::new(crate::services::events::StderrSink),
            Arc::new(AtomicBool::new(true)),
            &pm,
            Arc::new(tokio::sync::Mutex::new(sysinfo::System::new())),
            &settings,
            &meta,
            Arc::default(),
            Some(&ticket),
            None,
        )
        .await;
        assert_eq!(result.unwrap_err(), "Watchdog instance was superseded");
    }
}
struct PausedSink {
    inner: SharedSink,
    state: &'static str,
    nth: usize,
    count: AtomicUsize,
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl EventSink for PausedSink {
    fn status(&self, id: &str, state: &str, code: Option<i32>) {
        self.inner.status(id, state, code);
        if state == self.state && self.count.fetch_add(1, Ordering::SeqCst) == self.nth {
            if let Some(tx) = self.entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            tokio::task::block_in_place(|| {
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(8))
                    .unwrap()
            });
        }
    }
    fn console_line(&self, id: &str, line: String) {
        self.inner.console_line(id, line);
    }
    fn console_scoped(&self, id: &str, sequence: u64, line: String, scope: ConsoleScope) {
        self.inner.console_scoped(id, sequence, line, scope);
    }
    fn players(&self, id: &str, names: Vec<String>, max: i32) {
        self.inner.players(id, names, max);
    }
    fn players_scoped(
        &self,
        id: &str,
        names: Vec<String>,
        max: i32,
        root: std::path::PathBuf,
        session: Instant,
    ) {
        self.inner.players_scoped(id, names, max, root, session);
    }
    fn exit(&self, id: &str, code: Option<i32>) {
        self.inner.exit(id, code);
    }
    fn metrics(&self, m: crate::services::server::metrics::ServerMetrics) {
        self.inner.metrics(m);
    }
    fn stage(&self, id: &str, stage: &str) {
        self.inner.stage(id, stage);
    }
    fn import_stage(&self, id: &str, stage: &str) {
        self.inner.import_stage(id, stage);
    }
    fn progress(&self, key: &str, received: u64, total: u64, percent: f64) {
        self.inner.progress(key, received, total, percent);
    }
}
fn paused(
    inner: SharedSink,
    state: &'static str,
    nth: usize,
) -> (
    SharedSink,
    tokio::sync::oneshot::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (release, wait) = mpsc::channel();
    (
        Arc::new(PausedSink {
            inner,
            state,
            nth,
            count: AtomicUsize::new(0),
            entered: Mutex::new(Some(tx)),
            release: Mutex::new(wait),
        }),
        rx,
        release,
    )
}
async fn bounded<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(6), future)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn watchdog_rechecks_crashed_ticket_after_queued_configuration_admission() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    let (sink, entered, release) = paused(f.sink.clone(), "running", 1);
    f.sink = sink;
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    send_input(&f.core.process, "alpha", "crash").await.unwrap();
    f.next("Server crashed").await;
    // Manual Start queues before the watchdog's delay expires. Holding its
    // running status callback keeps configuration locked after replacement.
    let configuration = f.core.process.configuration.lock().await;
    let (queued, ready) = tokio::sync::oneshot::channel();
    let manual = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        let alpha = alpha.clone();
        async move {
            let settings = core.settings.lock().await.clone();
            let _ = queued.send(());
            start(
                sink,
                core.ui_visible.clone(),
                &core.process,
                core.system.clone(),
                &settings,
                &alpha,
                core.players.clone(),
            )
            .await
        }
    });
    bounded(ready).await.unwrap();
    tokio::time::sleep(Duration::from_millis(3500)).await;
    drop(configuration);
    bounded(entered).await.unwrap();
    // Watchdog has passed its fast precheck and is queued on configuration.
    // Stop replacement while its Start callback is blocked, then let the old
    // watchdog finally enter its *production* admission path.
    bounded(stop(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    release.send(()).unwrap();
    bounded(manual).await.unwrap().unwrap();
    // Drain already-admitted waiters without a guessed sleep/handler hook.
    {
        let _drain = f.core.process.configuration.lock().await;
    }
    let mut titles = Vec::new();
    for _ in 0..2 {
        titles.push(bounded(f.messages.recv()).await.unwrap().title);
    }
    titles.sort();
    assert_eq!(titles, ["Server started", "Server stopped"]);
    f.quiet().await;
    assert!(f.core.process.running.lock().await.is_empty());
    let s = f.core.settings.lock().await.clone();
    assert_eq!(
        std::fs::read_to_string(s.server_folder("alpha").join("launched"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    eprintln!("review6 watchdog queued admission: launches=2, running_after_explicit_stop=false");
}

#[derive(Clone, Copy)]
enum Retirement {
    Stop,
    Kill,
    Crash,
}
async fn retirement(kind: Retirement, change_root: bool) {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let (sink, entered, release) = paused(f.sink.clone(), "stopped", 0);
    f.sink = sink;
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    let old = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move {
            match kind {
                Retirement::Stop => stop(sink.as_ref(), &core.process, "alpha").await,
                Retirement::Kill => kill(sink.as_ref(), &core.process, "alpha").await,
                Retirement::Crash => send_input(&core.process, "alpha", "crash").await,
            }
        }
    });
    bounded(entered).await.unwrap();
    assert!(f.core.process.running.lock().await.is_empty());
    // This real Start used to overwrite the old id-keyed payload before its
    // stopped callback returned. All three retirement paths must detach first.
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    let mut settings = f.core.settings.lock().await.clone();
    settings.lang = "ru".into();
    f.save(settings).await;
    if change_root {
        stop(f.sink.as_ref(), &f.core.process, "alpha")
            .await
            .unwrap();
        f.next("Сервер остановлен").await;
        let root = f.temp.path().join("another-root");
        std::fs::create_dir(&root).unwrap();
        let mut settings = f.core.settings.lock().await.clone();
        settings.servers_dir = root.to_string_lossy().into();
        f.save(settings).await;
    }
    release.send(()).unwrap();
    bounded(old).await.unwrap().unwrap();
    // Crash is delivered by its detached monitor, not the command sender.
    if change_root {
        f.quiet().await;
    } else {
        f.next(if matches!(kind, Retirement::Crash) {
            "Сервер аварийно завершён"
        } else {
            "Сервер остановлен"
        })
        .await;
        stop(f.sink.as_ref(), &f.core.process, "alpha")
            .await
            .unwrap();
        f.next("Сервер остановлен").await;
        f.quiet().await;
    }
    assert!(f.core.process.lifecycle.lock().unwrap().is_empty());
    assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
    eprintln!("review6 lifecycle retirement: two actual Starts, both retirement payloads retained; changed_root={change_root}");
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_payload_survives_replacement_and_uses_current_language_and_root() {
    retirement(Retirement::Stop, false).await;
    retirement(Retirement::Stop, true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_payload_survives_replacement_and_is_emitted_once() {
    retirement(Retirement::Kill, false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_payload_survives_replacement_and_is_not_reclassified() {
    retirement(Retirement::Crash, false).await;
}

struct ReleaseFile(std::path::PathBuf);
impl Drop for ReleaseFile {
    fn drop(&mut self) {
        // Best-effort release only, NOT a reap guarantee. The child's bounded
        // wait also exits if its owned root/sentinel disappears during unwind.
        let _ = std::fs::write(&self.0, b"release");
    }
}
fn delayed_exit(root: &Path) -> ReleaseFile {
    delayed_exit_with_input_gate(root, false)
}
fn delayed_exit_with_input_gate(root: &Path, input_gate: bool) -> ReleaseFile {
    let before_read = if input_gate {
        "echo INPUT-BLOCKED\nwait_file read-input || exit 0\n"
    } else {
        ""
    };
    std::fs::write(
        root.join("fake-java"),
        format!(
            r#"#!/bin/sh
if [ "$1" = -version ]; then echo 'openjdk version "21.0.4"' >&2; exit 0; fi
printf 'launch\n' >> launched
wait_file() {{
    count=0
    while [ ! -f "$1" ] && [ -f server.json ] && [ "$count" -lt 400 ]; do
        sleep 0.02
        count=$((count+1))
    done
    [ -f "$1" ]
}}
{before_read}while IFS= read -r line; do
    case "$line" in stop|end) echo STOP-WAIT; wait_file allow-exit; exit 0;; esac
done
"#
        ),
    )
    .unwrap();
    ReleaseFile(root.join("allow-exit"))
}
async fn child_waiting(pm: &ProcessManager) {
    bounded(async {
        loop {
            if console_snapshot(pm, "alpha", false)
                .lines
                .iter()
                .any(|(_, line)| line == "STOP-WAIT")
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_child_wait_does_not_block_other_instance_or_release_live_admission() {
    let f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let beta = f.meta("beta", false).await;
    let settings = f.core.settings.lock().await.clone();
    let root = settings.server_folder("alpha");
    // Real production child: stop is received, then exit is controlled by an
    // owned file. Drop requests release; child-side bounds/root-loss checks
    // cover unwind, and the normal/error observation path explicitly reaps.
    let release = delayed_exit(&root);
    f.start(&alpha).await.unwrap();
    let stopping = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move { stop(sink.as_ref(), &core.process, "alpha").await }
    });
    let observed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if console_snapshot(&f.core.process, "alpha", false)
                .lines
                .iter()
                .any(|(_, line)| line == "STOP-WAIT")
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    // Keep cleanup outside the bounded operation: on RED, release A, reap it,
    // and clean up B before asserting that Start(B) was incorrectly blocked.
    let independent = tokio::time::timeout(Duration::from_secs(2), async {
        f.start(&beta).await?;
        if status(&f.core.process, "alpha").await.state != "stopping" {
            return Err("A status lost stopping truth".into());
        }
        if !f.core.process.running.lock().await.contains_key("alpha") {
            return Err("live A was removed early".into());
        }
        if f.start(&alpha).await.is_ok() {
            return Err("duplicate A was admitted".into());
        }
        if super::super::runtime::reserve(&f.core.process, &settings, "alpha", true)
            .await
            .is_ok()
        {
            return Err("stopped-only operation admitted live A".into());
        }
        if super::super::worlds::run(&f.core.process, &settings, "alpha", true, |_| Ok(()))
            .await
            .is_ok()
        {
            return Err("world work admitted live A".into());
        }
        // Delete's documented policy is graceful Stop THEN reserved removal,
        // not an immediate error. It must remain pending without deleting live A.
        if tokio::time::timeout(
            Duration::from_millis(100),
            super::super::manager::delete_server(
                f.sink.as_ref(),
                &f.core.process,
                &settings,
                "alpha",
            ),
        )
        .await
        .is_ok()
        {
            return Err("Delete completed before A exited".into());
        }
        if !root.join("server.json").is_file() {
            return Err("Delete removed live A files".into());
        }
        let mut moved = settings.clone();
        moved.servers_dir = f.temp.path().join("another-root").to_string_lossy().into();
        let auto = Arc::new(crate::services::autostart::DesktopAutostart {
            config_root: f.temp.path().join("xdg"),
            executable: f.temp.path().join("unused"),
        });
        if crate::app_core::save_settings(
            &f.core,
            f.temp.path().join("settings.json"),
            auto,
            moved,
            None,
            false,
        )
        .await
        .is_ok()
        {
            return Err("directory switch admitted live A".into());
        }
        send_input(&f.core.process, "beta", "say responsive").await?;
        if status(&f.core.process, "beta").await.state != "running" {
            return Err("B did not start during A wait".into());
        }
        Ok::<_, String>(())
    })
    .await;
    drop(release);
    bounded(stopping).await.unwrap().unwrap();
    bounded(kill(f.sink.as_ref(), &f.core.process, "beta"))
        .await
        .unwrap();
    assert!(
        observed.is_ok(),
        "A must actually receive stop before the independence check"
    );
    independent
        .expect("Start B blocked by A's actual child wait")
        .unwrap();
    assert!(f.core.process.running.lock().await.is_empty());
    assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
    eprintln!("real-child independence: B running/input/status while A tracked+stopping; duplicate/stopped-only/directory admission rejected; both reaped");
}

struct ReleaseSink(Option<mpsc::Sender<()>>);
impl Drop for ReleaseSink {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_sink_callback_has_no_global_map_or_configuration_guard() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let beta = f.meta("beta", false).await;
    let (sink, entered, release) = paused(f.sink.clone(), "stopping", 0);
    f.sink = sink;
    f.start(&alpha).await.unwrap();
    let stopping = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move { stop(sink.as_ref(), &core.process, "alpha").await }
    });
    let release = ReleaseSink(Some(release));
    bounded(entered).await.unwrap();
    let independent = tokio::time::timeout(Duration::from_secs(2), async {
        f.start(&beta).await?;
        if status(&f.core.process, "alpha").await.state != "stopping" {
            return Err("stopping snapshot lost".into());
        }
        send_input(&f.core.process, "beta", "say independent").await
    })
    .await;
    drop(release);
    bounded(stopping).await.unwrap().unwrap();
    bounded(kill(f.sink.as_ref(), &f.core.process, "beta"))
        .await
        .unwrap();
    independent
        .expect("B blocked inside A's stopping EventSink callback")
        .unwrap();
    assert!(f.core.process.running.lock().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_stop_duplicate_stop_and_force_kill_reap_one_session_once() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    let settings = f.core.settings.lock().await.clone();
    let release = delayed_exit(&settings.server_folder("alpha"));
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    let stopping = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move { stop(sink.as_ref(), &core.process, "alpha").await }
    });
    child_waiting(&f.core.process).await;
    stopping.abort();
    assert!(stopping.await.unwrap_err().is_cancelled());
    assert_eq!(
        bounded(status(&f.core.process, "alpha")).await.state,
        "stopping"
    );
    let duplicate = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move { stop(sink.as_ref(), &core.process, "alpha").await }
    });
    // Must NOT queue behind the abandoned graceful30s wait/instance child lock.
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    bounded(duplicate).await.unwrap().unwrap();
    drop(release);
    f.next("Server stopped").await;
    f.quiet().await;
    assert!(f.core.process.running.lock().await.is_empty());
    assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
    assert!(f.core.process.lifecycle.lock().unwrap().is_empty());
    // A new same-ID session is not retired by any old waiter/monitor.
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    assert_eq!(status(&f.core.process, "alpha").await.state, "running");
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    f.next("Server stopped").await;
    f.quiet().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_all_requests_both_before_wait_and_monitor_finishes_after_caller_cancel() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    let beta = f.meta("beta", true).await;
    let settings = f.core.settings.lock().await.clone();
    let release = delayed_exit(&settings.server_folder("alpha"));
    f.start(&alpha).await.unwrap();
    f.start(&beta).await.unwrap();
    f.next("Server started").await;
    f.next("Server started").await;
    let all = tokio::spawn({
        let core = f.core.clone();
        let sink = f.sink.clone();
        async move { stop_all(sink.as_ref(), &core.process).await }
    });
    child_waiting(&f.core.process).await;
    bounded(async {
        while f.core.process.running.lock().await.contains_key("beta") {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(status(&f.core.process, "alpha").await.state, "stopping");
    all.abort();
    let _ = all.await;
    drop(release);
    bounded(async {
        while f.core.process.running.lock().await.contains_key("alpha") {
            tokio::task::yield_now().await;
        }
    })
    .await;
    f.next("Server stopped").await;
    f.next("Server stopped").await;
    f.quiet().await;
    assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
    assert!(f.core.process.lifecycle.lock().unwrap().is_empty());
}

fn alpha_marked(pm: &ProcessManager, srv: &RunningServer) -> bool {
    pm.expected_stops
        .lock()
        .unwrap()
        .contains(&("alpha".into(), srv.started_at))
}
// Always reap the exact owned child before propagating a failed observation.
// A timeout is recorded as false, not an assertion which skips kill/wait cleanup.
async fn reap_fixture(srv: &RunningServer, budget: Duration) -> bool {
    let natural = matches!(
        tokio::time::timeout(budget, async { srv.child.lock().await.wait().await }).await,
        Ok(Ok(_))
    );
    if !natural {
        let mut child = srv.child.lock().await;
        let _ = child.start_kill();
        tokio::time::timeout(Duration::from_secs(3), child.wait())
            .await
            .expect("owned fixture kill/reap deadline")
            .unwrap();
    }
    assert!(
        srv.child.lock().await.id().is_none(),
        "exact owned child reaped"
    );
    natural
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn successful_console_stop_survives_duplicate_acquisition_timeout_without_crash_or_watchdog()
{
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    let settings = f.core.settings.lock().await.clone();
    let root = settings.server_folder("alpha");
    let release = delayed_exit(&root);
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    let srv = instance(&f.core.process, "alpha", None).await.unwrap();
    let pid = srv.pid;
    let first = send_input(&f.core.process, "alpha", "stop").await;
    child_waiting(&f.core.process).await;
    let before = status(&f.core.process, "alpha").await.state;
    let gate = srv.stdin.lock().await;
    let duplicate = tokio::time::timeout(
        Duration::from_secs(4),
        send_input(&f.core.process, "alpha", "stop"),
    )
    .await;
    let after_acquisition = status(&f.core.process, "alpha").await.state;
    let marker_after_acquisition = alpha_marked(&f.core.process, &srv);
    drop(gate);
    let filled = filled_input_pipe(&srv).await;
    let duplicate_write = send_input(&f.core.process, "alpha", "stop").await;
    let after = status(&f.core.process, "alpha").await.state;
    let marked = alpha_marked(&f.core.process, &srv);
    drop(release);
    let reaped = reap_fixture(&srv, Duration::from_secs(2)).await;
    let notice = tokio::time::timeout(Duration::from_secs(3), f.messages.recv()).await;
    // Only on the already-correct intent path observe the full real watchdog
    // delay (same3s policy as existing tests). On RED, cleanup precedes assertion
    // without deliberately allowing an incorrect watchdog to launch a replacement.
    if marked {
        tokio::time::sleep(Duration::from_millis(3300)).await;
    }
    let extra = f.messages.try_recv().ok();
    let launches = std::fs::read_to_string(root.join("launched"))
        .unwrap()
        .lines()
        .count();
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    eprintln!("P1 owned pid={pid}, FIRST={first:?}, BEFORE={before}, SECOND={duplicate:?}, AFTER_ACQUISITION={after_acquisition}, acquisition_marker={marker_after_acquisition}, DUPLICATE_WRITE={duplicate_write:?}, AFTER={after}, EXPECTED={marked}, REAPED={reaped}, launches={launches}, notification={notice:?}");
    assert!(first.is_ok());
    assert_eq!(before, "stopping");
    assert!(matches!(duplicate, Ok(Err(_))));
    assert!(reaped && filled && duplicate_write.is_err());
    assert!(marker_after_acquisition);
    assert_eq!(after_acquisition, "stopping");
    assert!(
        marked,
        "failed duplicate acquisition erased an earlier successful console Stop intent"
    );
    assert_eq!(after, "stopping");
    assert_eq!(notice.unwrap().unwrap().title, "Server stopped");
    assert!(extra.is_none());
    assert_eq!(
        launches, 1,
        "real watchdog must not restart an intentional console Stop"
    );
    assert!(f.core.process.running.lock().await.is_empty());
    assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
}

async fn line_seen(pm: &ProcessManager, text: &str) -> bool {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !console_snapshot(pm, "alpha", false)
            .lines
            .iter()
            .any(|(_, line)| line == text)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .is_ok()
}
async fn poll_pending<F: std::future::Future>(mut future: std::pin::Pin<&mut F>) {
    std::future::poll_fn(|cx| match future.as_mut().poll(cx) {
        std::task::Poll::Pending => std::task::Poll::Ready(()),
        std::task::Poll::Ready(_) => panic!("fixture expected a gated pending service call"),
    })
    .await;
}
async fn queue_console(
    pm: &ProcessManager,
    session: Option<Instant>,
) -> tokio::task::JoinHandle<Result<(), String>> {
    let (queued, ready) = tokio::sync::oneshot::channel();
    let owned = pm.clone();
    let task = tokio::spawn(async move {
        let mut call = Box::pin(send_input_session(&owned, "alpha", "stop", session));
        poll_pending(call.as_mut()).await;
        let _ = queued.send(());
        call.await
    });
    bounded(ready).await.unwrap();
    // FIFO drain: if the initial instance lookup was itself queued, it captures
    // old handles before this acquisition. The caller task keeps polling it.
    {
        let _drain = pm.running.lock().await;
    }
    task
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_first_acquisition_has_no_intent_and_cancelled_queued_success_owns_its_marker() {
    let f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let s = f.core.settings.lock().await.clone();
    let release = delayed_exit(&s.server_folder("alpha"));
    f.start(&alpha).await.unwrap();
    let srv = instance(&f.core.process, "alpha", None).await.unwrap();
    let gate = srv.stdin.lock().await;
    let failed = send_input(&f.core.process, "alpha", "stop").await;
    let marker_after_failed = alpha_marked(&f.core.process, &srv);
    let status_after_failed = status(&f.core.process, "alpha").await.state;
    let queued = queue_console(&f.core.process, None).await;
    queued.abort();
    let _ = queued.await; // caller cancelled, NOT its owned2s IO task
    drop(gate);
    let received = line_seen(&f.core.process, "STOP-WAIT").await;
    let marker_after_success = alpha_marked(&f.core.process, &srv);
    drop(release);
    let reaped = reap_fixture(&srv, Duration::from_secs(2)).await;
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    assert!(failed.is_err());
    assert!(!marker_after_failed);
    assert_eq!(status_after_failed, "running");
    assert!(received && marker_after_success && reaped);
}

async fn filled_input_pipe(srv: &RunningServer) -> bool {
    // Child's INPUT-BLOCKED barrier guarantees it is not reading. A bounded
    // partial write fills the real kernel pipe; newline-only filler cannot
    // merge a later stop command into a bogus unterminated command.
    let mut pipe = srv.stdin.lock().await;
    tokio::time::timeout(
        Duration::from_millis(50),
        pipe.as_mut()
            .unwrap()
            .write_all(&vec![b'\n'; 8 * 1024 * 1024]),
    )
    .await
    .is_err()
}
async fn marker_seen(pm: &ProcessManager, srv: &RunningServer) -> bool {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !alpha_marked(pm, srv) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_first_write_owns_only_its_rollback_before_queued_success_or_explicit_stop() {
    for mode in ["alone", "queued", "sticky"] {
        let sticky = mode == "sticky";
        let queued = mode == "queued";
        let mut f = Fixture::new();
        let alpha = f.meta("alpha", false).await;
        let s = f.core.settings.lock().await.clone();
        let root = s.server_folder("alpha");
        let release = delayed_exit_with_input_gate(&root, true);
        f.start(&alpha).await.unwrap();
        f.next("Server started").await;
        let srv = instance(&f.core.process, "alpha", None).await.unwrap();
        let blocked = line_seen(&f.core.process, "INPUT-BLOCKED").await;
        let filled = filled_input_pipe(&srv).await;
        let failed = tokio::spawn({
            let pm = f.core.process.clone();
            async move { send_input(&pm, "alpha", "stop").await }
        });
        let inserted = marker_seen(&f.core.process, &srv).await;
        let (explicit, pause) = if sticky {
            let (sink, entered, release) = paused(f.sink.clone(), "stopping", 0);
            let pm = f.core.process.clone();
            let task = tokio::spawn(async move { stop(sink.as_ref(), &pm, "alpha").await });
            let release = ReleaseSink(Some(release));
            bounded(entered).await.unwrap();
            (Some(task), Some(release))
        } else {
            (None, None)
        };
        // Deliberately stagger the TWO production2s deadlines by1s, not a guess
        // about child exit: the successor is queued while the first owns stdin
        // but retains a full second to drain after the first timeout/rollback.
        if queued {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let successor = if queued {
            Some(tokio::spawn({
                let pm = f.core.process.clone();
                async move { send_input(&pm, "alpha", "stop").await }
            }))
        } else {
            None
        };
        let failed_result = bounded(failed).await.unwrap();
        let marker_after_failure = alpha_marked(&f.core.process, &srv);
        std::fs::write(root.join("read-input"), b"release").unwrap();
        drop(pause); // Sticky Stop's write starts only after first rollback.
        let successor_result = if let Some(task) = successor {
            Some(bounded(task).await.unwrap())
        } else if !sticky {
            Some(send_input(&f.core.process, "alpha", "stop").await)
        } else {
            None
        };
        let received = line_seen(&f.core.process, "STOP-WAIT").await;
        let marker_after_success = alpha_marked(&f.core.process, &srv);
        drop(release);
        let reaped = reap_fixture(&srv, Duration::from_secs(2)).await;
        if let Some(task) = explicit {
            bounded(task).await.unwrap().unwrap();
        }
        let notice = tokio::time::timeout(Duration::from_secs(3), f.messages.recv()).await;
        bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
            .await
            .unwrap();
        eprintln!("owned write rollback: mode={mode}, inserted={inserted}, failure={failed_result:?}, marker_after_failure={marker_after_failure}, successor={successor_result:?}, marker_after_success={marker_after_success}, reaped={reaped}");
        assert!(blocked && filled && inserted && received && reaped);
        assert!(failed_result.is_err());
        if !queued {
            assert_eq!(
                marker_after_failure, sticky,
                "only a newly owned nonsticky failed intent is removed"
            );
        }
        // With a queued successor, its own marker can already exist by the
        // time this caller resumes. Assert its successful intent below, not a
        // false expectation that another admitted writer's marker is absent.
        assert!(marker_after_success);
        if let Some(result) = successor_result {
            assert!(result.is_ok());
        }
        assert_eq!(notice.unwrap().unwrap().title, "Server stopped");
        f.quiet().await;
        assert!(f.core.process.expected_stops.lock().unwrap().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_stale_console_session_cannot_pollute_replacement_stop_intent() {
    let f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let s = f.core.settings.lock().await.clone();
    let root = s.server_folder("alpha");
    let release = delayed_exit(&root);
    f.start(&alpha).await.unwrap();
    let old = instance(&f.core.process, "alpha", None).await.unwrap();
    let gate = old.stdin.lock().await;
    // Real service is polled/initial lookup FIFO-drained before replacing A;
    // holding old stdin keeps its worker pending on the captured old handles.
    let stale = queue_console(&f.core.process, Some(old.started_at)).await;
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    f.start(&alpha).await.unwrap();
    let new = instance(&f.core.process, "alpha", None).await.unwrap();
    let first = send_input(&f.core.process, "alpha", "stop").await;
    let received = line_seen(&f.core.process, "STOP-WAIT").await;
    drop(gate);
    let stale_result = bounded(stale).await.unwrap();
    let marker = alpha_marked(&f.core.process, &new);
    let state = status(&f.core.process, "alpha").await.state;
    drop(release);
    let reaped = reap_fixture(&new, Duration::from_secs(2)).await;
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    assert!(old.child.lock().await.id().is_none());
    assert_ne!(old.started_at, new.started_at);
    assert!(stale_result.is_err());
    assert!(first.is_ok() && received && reaped && marker);
    assert_eq!(state, "stopping");
    assert!(!alpha_marked(&f.core.process, &old));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delayed_fixture_reaps_when_release_is_lost_to_root_removal_after_barrier_failure() {
    for remove_first in [false, true] {
        let f = Fixture::new();
        let alpha = f.meta("alpha", false).await;
        let s = f.core.settings.lock().await.clone();
        let root = s.server_folder("alpha");
        let release = delayed_exit(&root);
        f.start(&alpha).await.unwrap();
        let srv = instance(&f.core.process, "alpha", None).await.unwrap();
        let pid = srv.pid;
        let stop = send_input(&f.core.process, "alpha", "stop").await;
        let waiting = line_seen(&f.core.process, "STOP-WAIT").await;
        let injected = if remove_first {
            std::fs::remove_dir_all(&root).unwrap();
            drop(release);
            Err::<(), _>("injected barrier failure: release file cannot be written")
        } else {
            drop(release);
            std::fs::remove_dir_all(&root).unwrap();
            Err::<(), _>("injected barrier failure: release file removed with owned root")
        };
        let reaped = reap_fixture(&srv, Duration::from_secs(3)).await;
        bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
            .await
            .unwrap();
        // Only after exact-child cleanup propagate/check the failed observation.
        assert!(injected.is_err());
        assert!(stop.is_ok() && waiting && reaped);
        #[cfg(target_os = "linux")]
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
        assert!(f.core.process.running.lock().await.is_empty());
        eprintln!("P2 fault injected: remove_first={remove_first}, exact owned pid={pid} naturally exited and reaped before error assertion");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delayed_fixture_self_exits_with_finite_budget_when_release_never_arrives() {
    let f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    let s = f.core.settings.lock().await.clone();
    let root = s.server_folder("alpha");
    let release = delayed_exit(&root);
    f.start(&alpha).await.unwrap();
    let srv = instance(&f.core.process, "alpha", None).await.unwrap();
    let stop = send_input(&f.core.process, "alpha", "stop").await;
    let waiting = line_seen(&f.core.process, "STOP-WAIT").await;
    let reaped = reap_fixture(&srv, Duration::from_secs(12)).await;
    drop(release);
    bounded(kill(f.sink.as_ref(), &f.core.process, "alpha"))
        .await
        .unwrap();
    assert!(
        stop.is_ok() && waiting && reaped,
        "bounded child-side wait must end without any release or kill"
    );
}
