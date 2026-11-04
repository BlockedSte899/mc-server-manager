//! Review regressions: real Start/Stop/Kill/monitor with barriers exclusively
//! in EventSink, never copied lifecycle handlers. Native delivery is captured.
use super::lifecycle_tests::Fixture;
use super::*;
use std::{
    sync::{atomic::AtomicUsize, mpsc, Mutex},
    time::Duration,
};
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
