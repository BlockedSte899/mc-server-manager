//! Real harmless shell children through the production Start/Stop/monitor
//! paths. Only the external desktop delivery is replaced.
use super::*;
use crate::{
    app_core::{self, CoreState},
    services::{
        autostart::DesktopAutostart,
        events::{ChannelSink, SinkEvent},
        notify::{Backend, Dispatcher, Message},
        server::worlds,
    },
};
use std::{os::unix::fs::PermissionsExt, time::Duration};
struct Capture(tokio::sync::mpsc::UnboundedSender<Message>);
impl Backend for Capture {
    fn deliver(&self, m: Message) -> Result<(), String> {
        self.0.send(m).map_err(|_| "receiver closed".into())
    }
}
pub(super) struct Fixture {
    pub(super) temp: tempfile::TempDir,
    pub(super) core: Arc<CoreState>,
    pub(super) sink: SharedSink,
    events: tokio::sync::mpsc::UnboundedReceiver<SinkEvent>,
    pub(super) messages: tokio::sync::mpsc::UnboundedReceiver<Message>,
}
impl Fixture {
    pub(super) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("servers");
        std::fs::create_dir(&root).unwrap();
        let s = Settings {
            servers_dir: root.to_string_lossy().into(),
            notify_desktop: true,
            notify_on_start: true,
            notify_on_stop: true,
            notify_on_crash: true,
            notify_on_backup: true,
            ..Default::default()
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let core = Arc::new(CoreState::with_notifications(
            s,
            Dispatcher::with_backend(Arc::new(Capture(tx))),
        ));
        let (sink, events) = ChannelSink::channel();
        Self {
            temp,
            core,
            sink: Arc::new(sink),
            events,
            messages: rx,
        }
    }
    pub(super) async fn meta(&self, id: &str, watchdog: bool) -> ServerMeta {
        let s = self.core.settings.lock().await.clone();
        let dir = s.server_folder(id);
        std::fs::create_dir_all(&dir).unwrap();
        let java = dir.join("fake-java");
        std::fs::write(&java,"#!/bin/sh\nif [ \"$1\" = -version ]; then echo 'openjdk version \"21.0.4\"' >&2; exit 0; fi\nprintf 'launch\\n' >> launched\necho 'ready'\nwhile IFS= read -r line; do case \"$line\" in stop|end) echo 'final stdout'; echo 'final stderr' >&2; exit 0;; crash) exit 42;; esac; done\n").unwrap();
        std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("server.jar"), "never executed").unwrap();
        let value = serde_json::json!({"id":id,"name":"Fixture <&>","java":21,"java_path":java,"core":"vanilla","mc_version":"1.20.4","jar":"server.jar","min_ram":128,"max_ram":256,"created_at":"fixture","is_proxy":false,"auto_restart_on_crash":watchdog});
        std::fs::write(dir.join("server.json"), serde_json::to_vec(&value).unwrap()).unwrap();
        super::super::manager::find_server(&s, id).unwrap()
    }
    pub(super) async fn start(&self, meta: &ServerMeta) -> Result<(), String> {
        let s = self.core.settings.lock().await.clone();
        // Parallel real-child tests can briefly inherit a fixture writer FD
        // before exec closes CLOEXEC descriptors. Retry only that OS-level
        // ETXTBSY race, never a service/validation/launch error or notification.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let result = start(
                self.sink.clone(),
                self.core.ui_visible.clone(),
                &self.core.process,
                self.core.system.clone(),
                &s,
                meta,
                self.core.players.clone(),
            )
            .await;
            if result.as_ref().is_err_and(|e| e.contains("Text file busy"))
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
            return result;
        }
    }
    pub(super) async fn save(&self, s: Settings) {
        app_core::save_settings(
            &self.core,
            self.temp.path().join("settings.json"),
            Arc::new(DesktopAutostart {
                config_root: self.temp.path().join("xdg"),
                executable: self.temp.path().join("unused"),
            }),
            s,
            None,
            false,
        )
        .await
        .unwrap();
    }
    pub(super) async fn next(&mut self, title: &str) {
        let m = tokio::time::timeout(Duration::from_secs(5), self.messages.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(m.title, title);
        assert_eq!(m.body, "Fixture &lt;&amp;&gt;");
    }
    pub(super) async fn quiet(&mut self) {
        assert!(
            tokio::time::timeout(Duration::from_millis(150), self.messages.recv())
                .await
                .is_err()
        );
    }
}
#[tokio::test]
async fn actual_start_stop_crash_backup_use_fresh_committed_policy_and_no_duplicates() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", false).await;
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    let mut s = f.core.settings.lock().await.clone();
    s.lang = "ru".into();
    s.notify_on_start = false;
    f.save(s).await;
    stop(f.sink.as_ref(), &f.core.process, "alpha")
        .await
        .unwrap();
    f.next("Сервер остановлен").await;
    stop(f.sink.as_ref(), &f.core.process, "alpha")
        .await
        .unwrap();
    kill(f.sink.as_ref(), &f.core.process, "absent")
        .await
        .unwrap();
    f.quiet().await;
    f.start(&alpha).await.unwrap();
    f.quiet().await;
    send_input(&f.core.process, "alpha", "stop").await.unwrap();
    f.next("Сервер остановлен").await;
    f.start(&alpha).await.unwrap();
    f.quiet().await;
    send_input(&f.core.process, "alpha", "crash").await.unwrap();
    f.next("Сервер аварийно завершён").await;
    f.quiet().await;
    let s = f.core.settings.lock().await.clone();
    let root = s.server_folder("alpha");
    std::fs::create_dir(root.join("world")).unwrap();
    std::fs::write(root.join("world/level.dat"), "fixture").unwrap();
    let policy = f.core.process.notification_policy.as_ref().unwrap().clone();
    let archive = worlds::backup_notified(&root, "world", &policy).unwrap();
    assert!(worlds::backup_dir(&root).join(archive).is_file());
    f.next("Резервная копия создана").await;
    assert!(worlds::backup_notified(&root, "missing", &policy).is_err());
    f.quiet().await;
    let mut s = f.core.settings.lock().await.clone();
    s.notify_desktop = false;
    f.save(s).await;
    f.start(&alpha).await.unwrap();
    kill(f.sink.as_ref(), &f.core.process, "alpha")
        .await
        .unwrap();
    f.quiet().await;
    let mut bad = alpha.clone();
    bad.id = "missing".into();
    assert!(f.start(&bad).await.is_err());
    f.quiet().await;
}
#[tokio::test]
async fn stop_all_is_expected_once_and_global_quit_cancels_watchdog_and_all_admission() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    let beta = f.meta("beta", true).await;
    f.start(&alpha).await.unwrap();
    f.start(&beta).await.unwrap();
    f.next("Server started").await;
    f.next("Server started").await;
    stop_all(f.sink.as_ref(), &f.core.process).await;
    f.next("Server stopped").await;
    f.next("Server stopped").await;
    tokio::time::sleep(Duration::from_millis(3300)).await;
    f.quiet().await;
    assert!(f.core.process.running.lock().await.is_empty());
    while let Ok(event) = f.events.try_recv() {
        assert!(!matches!(event, SinkEvent::Exit { .. }));
    }
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    send_input(&f.core.process, "alpha", "crash").await.unwrap();
    f.next("Server crashed").await;
    assert!(f.core.begin_quit());
    assert!(!f.core.begin_quit());
    let scheduler = tokio::spawn(app_core::run_scheduler(f.core.clone(), f.sink.clone()));
    let backups = tokio::spawn(app_core::run_auto_backups(f.core.clone(), f.sink.clone()));
    tokio::time::timeout(Duration::from_secs(1), scheduler)
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), backups)
        .await
        .unwrap()
        .unwrap();
    app_core::boot_autostart(f.core.clone(), f.sink.clone()).await;
    assert!(f.start(&alpha).await.unwrap_err().contains("shutting down"));
    let s = f.core.settings.lock().await.clone();
    assert!(
        super::super::runtime::reserve(&f.core.process, &s, "alpha", true)
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_millis(3300)).await;
    assert!(f.core.process.running.lock().await.is_empty());
    f.quiet().await;
    let launches = std::fs::read_to_string(s.server_folder("alpha").join("launched")).unwrap();
    assert_eq!(launches.lines().count(), 2);
    let one = app_core::shutdown_all(f.core.clone(), f.sink.clone());
    let two = app_core::shutdown_all(f.core.clone(), f.sink.clone());
    tokio::join!(one, two);
    assert_eq!(f.core.shutdown_phase.load(Ordering::Acquire), 3);
}
#[tokio::test]
async fn shutdown_waits_for_owned_blocking_work_after_cancel_and_keeps_reservation() {
    let f = Fixture::new();
    f.meta("alpha", false).await;
    let s = f.core.settings.lock().await.clone();
    let reservation = super::super::runtime::reserve(&f.core.process, &s, "alpha", true)
        .await
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let ownership = f.core.jobs.register(cancel.clone()).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let (started, ready) = tokio::sync::oneshot::channel();
    let path = s.server_folder("alpha").join("worker-completed");
    let path2 = path.clone();
    let worker = tokio::task::spawn_blocking(move || {
        let _reservation = reservation;
        let _ownership = ownership;
        let _ = started.send(());
        let _ = wait.recv();
        std::fs::write(path2, "completed before guard drop").unwrap();
    });
    ready.await.unwrap();
    let shutdown = tokio::spawn(app_core::shutdown_all(f.core.clone(), f.sink.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(cancel.load(Ordering::Acquire));
    assert!(f.core.process.busy("alpha"));
    assert!(!shutdown.is_finished());
    assert!(!path.exists());
    release.send(()).unwrap();
    worker.await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), shutdown)
        .await
        .unwrap()
        .unwrap();
    assert!(path.is_file());
    assert!(!f.core.process.has_operations());
    assert!(f.core.jobs.is_empty());
}

#[tokio::test]
async fn old_watchdog_cannot_restart_after_new_instance_was_manually_started_and_stopped() {
    let mut f = Fixture::new();
    let alpha = f.meta("alpha", true).await;
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    send_input(&f.core.process, "alpha", "crash").await.unwrap();
    f.next("Server crashed").await;
    f.start(&alpha).await.unwrap();
    f.next("Server started").await;
    stop(f.sink.as_ref(), &f.core.process, "alpha")
        .await
        .unwrap();
    f.next("Server stopped").await;
    tokio::time::sleep(Duration::from_millis(3300)).await;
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
}
