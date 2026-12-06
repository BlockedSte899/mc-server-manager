//! Real production navigation callbacks + controller/transaction, fake temp IO.
use super::*;
use crate::{
    services::server::core_change::{Artifact, Phase},
    ServersModel,
};
use std::{
    io::Write,
    sync::{atomic::AtomicUsize, Condvar},
    time::{Duration, Instant},
};

fn jar() -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    for (name, bytes) in [
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\nMain-Class: fixture.Main\n\n".as_slice(),
        ),
        ("fixture/Main.class", &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65]),
    ] {
        z.start_file(name, options).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}
struct Fake;
impl Fetch for Fake {
    fn fetch(&self, _: String, _: String, _: Arc<AtomicBool>) -> Job<Result<Artifact, String>> {
        Box::pin(async {
            Ok(Artifact {
                bytes: jar(),
                source: None,
            })
        })
    }
}
#[derive(Default)]
struct Gate {
    phase: Mutex<Option<Phase>>,
    entered: AtomicBool,
    released: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn arm(&self, phase: Phase) {
        *self.phase.lock().unwrap() = Some(phase);
        *self.released.lock().unwrap() = false;
        self.entered.store(false, Ordering::Release);
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}
impl Faults for Gate {
    fn at(&self, phase: Phase) -> Result<(), String> {
        if *self.phase.lock().unwrap() != Some(phase) {
            return Ok(());
        }
        self.entered.store(true, Ordering::Release);
        let (_guard, timeout) = self
            .wake
            .wait_timeout_while(
                self.released.lock().unwrap(),
                Duration::from_secs(10),
                |released| !*released,
            )
            .unwrap();
        if timeout.timed_out() {
            Err("fixture gate timed out".into())
        } else {
            Ok(())
        }
    }
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timeout {why}");
        turn().await;
    }
}
// Slint1.18.1 permits only one testing-platform initialization per process.
// Run on the existing production bridge test host; all assertions stay here.
pub(crate) async fn checks() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("alpha");
    std::fs::create_dir(&dir).unwrap();
    let mut meta = serde_json::json!({"id":"alpha","name":"fixture","core":"paper","mc_version":"1.21.1","java":21,"jar":"original.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false});
    std::fs::write(dir.join("server.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
    std::fs::write(dir.join("original.jar"), jar()).unwrap();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.path().to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    let _details = crate::details_view::connect(
        &app,
        core.clone(),
        crate::details_view::Dependencies {
            picker: Arc::new(|_| Box::pin(async { Ok(None) })),
            before_work: Arc::new(|| {}),
            chooser_timeout: Duration::from_secs(1),
        },
    );
    let (dashboard, _timer) = crate::server_view::ServerBridge::connect(&app, core.clone());
    let permit = Arc::new(tokio::sync::Semaphore::new(0));
    let inspected = Arc::new(AtomicUsize::new(0));
    let count = inspected.clone();
    let p = permit.clone();
    let inspector: Inspector = Arc::new(move |settings, id| {
        let count = count.clone();
        let p = p.clone();
        Box::pin(async move {
            let result = tokio::task::spawn_blocking(move || core_change::inspect(&settings, &id))
                .await
                .unwrap();
            let call = count.fetch_add(1, Ordering::AcqRel);
            if call == 0 {
                let _permit = p.acquire().await.unwrap();
            }
            result
        })
    });
    let gate = Arc::new(Gate::default());
    let controller = connect_impl(&app, core.clone(), Arc::new(Fake), inspector, gate.clone());
    app.show().unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("launch".into());
    let m = app.global::<CoreChangeModel>();
    let launch = app.global::<LaunchModel>();
    launch.set_loading(false);
    launch.set_ready(true);
    launch.set_dirty(false);
    m.invoke_show();
    until("inspection result held with pin", || {
        inspected.load(Ordering::Acquire) == 1
    })
    .await;
    // Re-entering Launch also replaces its draft session, even at same tab.
    app.global::<ServerView>()
        .invoke_select_tab("launch".into());
    assert!(
        !m.get_open(),
        "accepted same-page session restart retires consent"
    );
    // The actual callbacks run twice in this very UI turn, with no timer.
    app.global::<ServerView>().invoke_select_tab("logs".into());
    app.global::<ServerView>()
        .invoke_select_tab("launch".into());
    assert!(!m.get_open());
    meta["mc_version"] = "1.21.2".into();
    std::fs::write(dir.join("server.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
    m.invoke_show();
    until("new inspection accepted", || {
        m.get_minecraft() == "1.21.2" && !m.get_loading()
    })
    .await;
    permit.add_permits(1);
    until("old callback actually delivered", || {
        controller.replies.load(Ordering::Acquire) == 2
    })
    .await;
    assert_eq!(
        m.get_minecraft(),
        "1.21.2",
        "late old inspection cannot replace new source"
    );

    gate.arm(Phase::FinalCheck);
    m.set_acknowledged(true);
    m.set_external_acknowledged(true);
    m.invoke_confirm();
    until("worker at final boundary", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    app.global::<ServerView>().invoke_select_tab("logs".into());
    app.global::<ServerView>()
        .invoke_select_tab("launch".into());
    assert!(!m.get_open());
    gate.release();
    until("old worker released", || {
        !m.get_busy() && !core.process.has_operations()
    })
    .await;
    assert_eq!(
        crate::services::server::manager::load_meta(&dir)
            .unwrap()
            .core,
        "paper"
    );

    m.invoke_show();
    until("reopened", || !m.get_loading()).await;
    gate.arm(Phase::AfterCommit);
    m.set_acknowledged(true);
    m.set_external_acknowledged(true);
    m.invoke_confirm();
    until("publication happened, UI completion still delayed", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    assert_eq!(
        crate::services::server::manager::load_meta(&dir)
            .unwrap()
            .core,
        "purpur"
    );
    m.invoke_cancel();
    assert!(
        m.get_cancellation_late(),
        "never claim late cancellation undid commit"
    );
    app.global::<ServerView>().invoke_back();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("launch".into());
    app.global::<ServerView>()
        .set_core("new-selection-sentinel".into());
    gate.release();
    until("delayed old completion delivered", || {
        !m.get_busy() && !core.process.has_operations()
    })
    .await;
    assert_eq!(
        app.global::<ServerView>().get_core(),
        "new-selection-sentinel"
    );
    assert!(!m.get_open());
    assert!(!m.get_applied());
    assert_eq!(core.servers_revision.load(Ordering::Acquire), 1);
    let replies = controller.replies.clone();
    let delivered = replies.load(Ordering::Acquire);
    drop(controller);
    m.invoke_show();
    assert!(!m.get_open(), "disposed callbacks cannot resurrect a scope");
    assert_eq!(replies.load(Ordering::Acquire), delivered);
    drop(dashboard);
    app.hide().unwrap();
    println!("core-change: production swift ABA/same-session, delayed inspection/completion, final-boundary invalidation, late cancellation and disposal assertions passed");
}
