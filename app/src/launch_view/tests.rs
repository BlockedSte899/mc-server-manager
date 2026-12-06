//! Same production controllers, guarded services and event path; no network,
//! real discovery, portal, scheduler or startup side effects.
use super::*;
use crate::{
    services::autostart::DesktopAutostart, settings_view::SettingsDependencies, ServerView,
    SettingsModel,
};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

struct Request {
    core: String,
    mc: Option<String>,
    reply: tokio::sync::oneshot::Sender<Result<Vec<String>, String>>,
}
struct ControlledCatalog {
    tx: tokio::sync::mpsc::UnboundedSender<Request>,
}
impl Catalog for ControlledCatalog {
    fn versions(&self, core: String) -> Job<Result<Vec<String>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(Request {
                core,
                mc: None,
                reply: tx,
            })
            .unwrap();
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err("cancelled fixture request".into()))
        })
    }
    fn loaders(&self, core: String, mc: String) -> Job<Result<Vec<String>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(Request {
                core,
                mc: Some(mc),
                reply: tx,
            })
            .unwrap();
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err("cancelled fixture request".into()))
        })
    }
}
struct ControlledVersion {
    calls: AtomicUsize,
    entered: AtomicBool,
    fail: AtomicBool,
    gate: Arc<tokio::sync::Semaphore>,
}
impl VersionBackend for ControlledVersion {
    fn change(
        &self,
        sink: SharedSink,
        settings: Settings,
        mut meta: ServerMeta,
        mc: String,
        loader: Option<String>,
    ) -> Job<Result<ServerMeta, String>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.store(true, Ordering::SeqCst);
        sink.stage(&meta.id, "installing-loader");
        sink.progress(&format!("server:{}:core", meta.id), 4, 0, f64::NAN);
        // Only the version IO is mocked: admission, stopped check, reservation,
        // actual metadata commit, event routing and UI completion stay real.
        let fail = self.fail.load(Ordering::SeqCst);
        let gate = self.gate.clone();
        Box::pin(async move {
            gate.acquire().await.unwrap().forget();
            sink.progress("server:unrelated:core", 900, 100, 900.);
            sink.stage("unrelated", "done");
            sink.progress(&format!("server:{}:core", meta.id), 200, 100, 200.);
            if fail {
                return Err("fixture download failed; old runtime kept".into());
            }
            meta.mc_version = mc;
            meta.loader_version = loader;
            manager::save_meta(&settings.server_folder(&meta.id), &meta)?;
            sink.stage(&meta.id, "done");
            Ok(meta)
        })
    }
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn click(app: &AppWindow, id: &str) {
    let e = element(app, id);
    let p = e.absolute_position();
    let size = e.size();
    let position = slint::LogicalPosition::new(p.x + size.width / 2., p.y + size.height / 2.);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}
fn set(app: &AppWindow, id: &str, value: &str) {
    element(app, id).set_accessible_value(value);
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn backtab(app: &AppWindow) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(app, Key::Tab);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}
fn detect_open(app: &AppWindow) -> bool {
    ElementHandle::find_by_element_id(app, "ServerScreen::java-overlay")
        .next()
        .is_some()
}
fn keyboard_edit(app: &AppWindow, id: &str, text: &str) {
    click(app, id);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, "a");
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    key(app, Key::Backspace);
    key(app, text);
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(message: &str, predicate: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while !predicate() {
        assert!(Instant::now() < deadline, "timeout {message}");
        turn().await;
    }
}
async fn request(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Request>) -> Request {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if let Ok(r) = rx.try_recv() {
            return r;
        }
        assert!(Instant::now() < deadline, "catalog request timeout");
        turn().await;
    }
}
async fn open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    click(app, "ServerScreen::launch-tab");
    until("launch loaded", || !app.get_launch_loading()).await;
    assert_eq!(app.get_launch_server(), id);
}
async fn saved(app: &AppWindow) {
    click(app, "LaunchTab::save");
    until("launch save", || !app.get_launch_saving()).await;
    assert!(
        app.get_launch_error().is_empty(),
        "{}",
        app.get_launch_error()
    );
}

pub(crate) async fn checks() {
    let parent = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.opencode/tmp");
    fs::create_dir_all(&parent).unwrap();
    let root = tempfile::tempdir_in(parent).unwrap();
    let java = root.path().join("fake jdk/bin/java");
    fs::create_dir_all(java.parent().unwrap()).unwrap();
    fs::write(&java,"#!/bin/sh\nif [ \"$1\" = -version ]; then printf 'openjdk version \"21.0.4\" Temurin\\n' >&2; exit 0; fi\nprintf 'never launch this fixture' >&2; exit 1\n").unwrap();
    fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = Settings {
        servers_dir: root.path().join("servers").to_string_lossy().into(),
        java_overrides: std::collections::BTreeMap::from([(21, java.to_string_lossy().into())]),
        notify_desktop: false,
        notify_on_crash: false,
        notify_on_start: false,
        lang: "ru".into(),
        ..Default::default()
    };
    for id in ["alpha", "beta"] {
        let dir = settings.server_folder(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("server.jar"), "old jar").unwrap();
        fs::write(dir.join("world-marker"), "unchanged").unwrap();
        fs::write(dir.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"java":21,"java_path":java,"core":if id=="alpha"{"fabric"}else{"vanilla"},"mc_version":"1.20.4","loader_version":if id=="alpha"{Some("0.15.0")}else{None},"jar":"server.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false,"future_field":{"preserve":true},"auto_backup_days":7})).unwrap()).unwrap();
    }
    let core = Arc::new(CoreState::new(settings.clone()));
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let scan = Arc::new(tokio::sync::Semaphore::new(0));
    let scan_calls = Arc::new(AtomicUsize::new(0));
    let scan_completions = Arc::new(AtomicUsize::new(0));
    let picker = Arc::new(tokio::sync::Semaphore::new(0));
    let picker_calls = Arc::new(AtomicUsize::new(0));
    let discover: Arc<dyn Fn() -> Job<Vec<JavaInstall>> + Send + Sync> = Arc::new({
        let java = java.clone();
        let scan = scan.clone();
        let scan_calls = scan_calls.clone();
        let scan_completions = scan_completions.clone();
        move || {
            let java = java.clone();
            let scan = scan.clone();
            let scan_completions = scan_completions.clone();
            let call = scan_calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                scan.acquire().await.unwrap().forget();
                let rows = match call {
                    0 => java::detect_candidates(vec![(java, "Fixture".into())]).await,
                    2 => Vec::new(),
                    _ => vec![JavaInstall {
                        major: 21,
                        path: if matches!(call, 1 | 3) {
                            "/synthetic-only/other/bin/java".into()
                        } else {
                            java.to_string_lossy().into_owned()
                        },
                        vendor: "Fixture".into(),
                        source: "Fixture".into(),
                    }],
                };
                scan_completions.fetch_add(1, Ordering::SeqCst);
                rows
            })
        }
    });
    let version = Arc::new(ControlledVersion {
        calls: AtomicUsize::new(0),
        entered: AtomicBool::new(false),
        fail: AtomicBool::new(false),
        gate: Arc::new(tokio::sync::Semaphore::new(0)),
    });
    let delay_preview = Arc::new(AtomicBool::new(false));
    let preview_entered = Arc::new(AtomicBool::new(false));
    let preview_done = Arc::new(AtomicBool::new(false));
    let preview_gate = Arc::new(tokio::sync::Semaphore::new(0));
    let launch = LaunchDependencies {
        discover: discover.clone(),
        catalog: Arc::new(ControlledCatalog { tx }),
        version: version.clone(),
        resolve: Arc::new({
            let delay = delay_preview.clone();
            let entered = preview_entered.clone();
            let done = preview_done.clone();
            let gate = preview_gate.clone();
            move |settings, path, major| {
                let delayed = delay.swap(false, Ordering::SeqCst);
                let gate = gate.clone();
                let entered = entered.clone();
                let done = done.clone();
                Box::pin(async move {
                    if delayed {
                        entered.store(true, Ordering::SeqCst);
                        gate.acquire().await.unwrap().forget();
                    }
                    let result = java::server_java(&settings, path.as_deref(), major).await;
                    if delayed {
                        done.store(true, Ordering::SeqCst);
                    }
                    result
                })
            }
        }),
        pick_file: Arc::new({
            let picker = picker.clone();
            let calls = picker_calls.clone();
            let java = java.to_string_lossy().into_owned();
            move |_| {
                let picker = picker.clone();
                // First pick cancels without a path; the stale-result case
                // below still receives the fake executable path.
                let path = (calls.fetch_add(1, Ordering::SeqCst) != 0).then(|| java.clone());
                Box::pin(async move {
                    picker.acquire().await.unwrap().forget();
                    path
                })
            }
        }),
    };
    let settings_deps = SettingsDependencies {
        path: root.path().join("settings.json"),
        autostart: Arc::new(DesktopAutostart {
            config_root: root.path().join("xdg"),
            executable: root.path().join("app"),
        }),
        discover,
        pick_folder: Arc::new(|_| Box::pin(async { None })),
    };
    let app = AppWindow::new().unwrap();
    let (sink, _bridge) =
        crate::bridge::connect_with_dependencies(&app, core.clone(), settings_deps, launch);
    app.show().unwrap();
    app.window().set_size(slint::LogicalSize::new(1280., 1600.));
    until("cards", || app.get_server_count() == 2).await;
    open(&app, "alpha").await;
    assert_eq!(
        element(&app, "LaunchTab::save").accessible_label().unwrap(),
        "Сохранить"
    );
    assert_eq!(
        element(&app, "LaunchTab::java-auto")
            .accessible_label()
            .unwrap(),
        "Автоматически (Java 21)"
    );
    app.global::<SettingsModel>().set_lang("en".into());
    slint::select_bundled_translation("en").unwrap();
    until("preview", || {
        !app.get_launch_resolving() && !app.get_launch_command().is_empty()
    })
    .await;
    let m = app.global::<LaunchModel>();
    let pick_before = m.get_java_pick_sequence();
    let viewer_is_open = || {
        ElementHandle::find_by_element_id(&app, "ServerScreen::command-overlay")
            .next()
            .is_some()
    };
    element(&app, "LaunchTab::view-command").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert!(viewer_is_open());
    // Drive the real controller callback directly (the viewer blocks the
    // underlying button). The injected picker waits on a semaphore, not IO.
    m.invoke_pick_java();
    let admitted = pick_before.wrapping_add(1);
    assert_eq!(m.get_java_pick_sequence(), admitted);
    assert!(m.get_picking());
    m.invoke_pick_java();
    assert_eq!(m.get_java_pick_sequence(), admitted, "duplicate rejected");
    assert!(!viewer_is_open());
    picker.add_permits(1);
    until("cancelled fake picker", || !m.get_picking()).await;
    assert_eq!(picker_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        m.get_java_pick_sequence(),
        admitted,
        "completion is not admission"
    );
    assert!(
        !viewer_is_open(),
        "picker completion must not reopen viewer"
    );
    element(&app, "LaunchTab::view-command").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert!(
        viewer_is_open(),
        "a fresh request can open after completion"
    );
    key(&app, Key::Escape);
    assert!(!viewer_is_open());

    // Hold the real baseline read, not a timer. A focused Alpha field must
    // not accept keys or callback edits while Beta's snapshot is pending.
    let beta_dir = settings.server_folder("beta");
    let mut beta = manager::find_server(&settings, "beta").unwrap();
    beta.max_ram = 4096;
    manager::save_meta(&beta_dir, &beta).unwrap();
    keyboard_edit(&app, "LaunchTab::min-ram", "512");
    let baseline_gate = core.settings.lock().await;
    m.invoke_open("beta".into());
    assert!(m.get_loading());
    assert!(!m.get_ready());
    // On the old UI this is an actual visible, keyboard-editable input.
    if ElementHandle::find_by_element_id(&app, "LaunchTab::min-ram")
        .next()
        .is_some()
    {
        keyboard_edit(&app, "LaunchTab::min-ram", "768");
    } else {
        key(&app, "768");
    }
    m.invoke_edited();
    m.invoke_select_java("/must-not-be-used".into());
    m.invoke_add_rule();
    m.invoke_save();
    m.invoke_pick_java();
    assert_eq!(
        m.get_java_pick_sequence(),
        admitted,
        "close/open and a pick without a baseline do not change the token"
    );
    assert!(
        !m.get_dirty(),
        "loading callbacks cannot bump draft revision"
    );
    assert!(!m.get_saving());
    assert!(!m.get_picking() && !m.get_scanning());
    assert!(
        ElementHandle::find_by_element_id(&app, "LaunchTab::max-ram")
            .next()
            .is_none(),
        "no stale Alpha values while Beta loads"
    );
    drop(baseline_gate);
    until("Beta baseline", || !m.get_loading()).await;
    assert!(m.get_ready());
    assert_eq!(m.get_max_ram(), "4096");
    keyboard_edit(&app, "LaunchTab::min-ram", "768");
    saved(&app).await;
    assert_eq!(
        manager::find_server(&settings, "beta").unwrap().max_ram,
        4096
    );
    open(&app, "alpha").await;
    until("Alpha preview after baseline regression", || {
        !m.get_resolving() && !m.get_command().is_empty()
    })
    .await;
    assert!(app.get_launch_command().contains("\""));
    let old = fs::read(settings.server_folder("alpha").join("server.json")).unwrap();
    keyboard_edit(&app, "LaunchTab::min-ram", "garbage");
    click(&app, "LaunchTab::save");
    assert!(!app.get_launch_error().is_empty());
    assert_eq!(
        old,
        fs::read(settings.server_folder("alpha").join("server.json")).unwrap()
    );
    keyboard_edit(&app, "LaunchTab::min-ram", "768");
    set(&app, "LaunchTab::max-ram", "3072");
    assert_eq!(app.get_launch_min_ram(), "768");
    // Real popup selection invokes the production preset callback.
    click(&app, "LaunchTab::preset");
    ElementHandle::find_by_accessible_label(&app, "Custom")
        .next()
        .unwrap()
        .single_click(PointerEventButton::Left)
        .await;
    assert_eq!(app.get_launch_preset(), "custom");
    set(&app, "LaunchTab::args", "-Dfixture=true");
    click(&app, "LaunchTab::auto-start");
    click(&app, "LaunchTab::watchdog");
    assert!(app.get_launch_auto_start() && app.get_launch_watchdog());
    assert_eq!(
        old,
        fs::read(settings.server_folder("alpha").join("server.json")).unwrap()
    );
    click(&app, "LaunchTab::add-rule");
    assert_eq!(app.get_launch_rule_count(), 1);
    set(&app, "LaunchTab::rule-hour", "25");
    click(&app, "LaunchTab::save");
    assert!(!app.get_launch_error().is_empty());
    set(&app, "LaunchTab::rule-hour", "4");
    set(&app, "LaunchTab::rule-minute", "30");
    click(&app, "LaunchTab::java-auto");
    assert_eq!(app.get_launch_java_choice(), "auto");
    saved(&app).await;
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert_eq!((meta.min_ram, meta.max_ram), (768, 3072));
    assert_eq!(meta.java, 21);
    assert!(meta.java_path.is_none());
    assert_eq!(meta.schedule[0].minute, 30);
    assert_eq!(meta.auto_backup_days, 7);
    open(&app, "beta").await;
    open(&app, "alpha").await;
    assert_eq!(app.get_launch_min_ram(), "768");
    assert_eq!(app.get_launch_rule_count(), 1);
    click(&app, "LaunchTab::remove-rule");
    saved(&app).await;
    assert!(manager::find_server(&settings, "alpha")
        .unwrap()
        .schedule
        .is_empty());
    set(&app, "LaunchTab::java-path", "/nonexistent/fixture/java");
    until("bad Java visible", || {
        !app.get_launch_resolving() && !app.get_launch_preview_error().is_empty()
    })
    .await;
    assert!(app.get_launch_command().is_empty());
    set(&app, "LaunchTab::java-path", &java.to_string_lossy());
    saved(&app).await;
    until("manual Java preview", || {
        !app.get_launch_resolving() && !app.get_launch_command().is_empty()
    })
    .await;
    assert_eq!(app.get_launch_resolved_path(), java.to_string_lossy());
    delay_preview.store(true, Ordering::SeqCst);
    set(&app, "LaunchTab::java-path", "/late/old/java");
    until("old resolver barrier", || {
        preview_entered.load(Ordering::SeqCst)
    })
    .await;
    click(&app, "LaunchTab::java-auto");
    until("new resolver wins", || {
        !app.get_launch_resolving() && !app.get_launch_command().is_empty()
    })
    .await;
    preview_gate.add_permits(1);
    until("old resolver released", || {
        preview_done.load(Ordering::SeqCst)
    })
    .await;
    turn().await;
    assert!(app.get_launch_preview_error().is_empty());
    assert_eq!(app.get_launch_resolved_path(), java.to_string_lossy());
    // A late real scanner result cannot change the currently edited choice.
    let persisted = fs::read(settings.server_folder("alpha").join("server.json")).unwrap();
    click(&app, "LaunchTab::rescan-java");
    turn().await;
    assert!(!app.get_launch_scanning());
    assert_eq!(scan_calls.load(Ordering::SeqCst), 0);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::java-overlay")
            .next()
            .is_some()
    );
    click(&app, "ServerScreen::discover-java");
    until("explicit discovery began", || {
        scan_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    click(&app, "ServerScreen::close-java");
    click(&app, "LaunchTab::java-auto");
    scan.add_permits(1);
    until("scan", || !app.get_launch_scanning()).await;
    assert_eq!(app.get_launch_java_count(), 1);
    assert_eq!(app.get_launch_java_choice(), "auto");

    click(&app, "LaunchTab::rescan-java");
    turn().await;
    // Close receives focus when Scan again is activated. Shift+Tab focuses
    // the old Choose, still enabled until the deferred reply arrives.
    // Exercise both a disjoint result and the complete removal of all rows.
    for (remaining, expected_path) in [(1, Some("/synthetic-only/other/bin/java")), (0, None)] {
        key(&app, Key::Return);
        assert!(m.get_scanning(), "Scan again should have initial focus");
        assert_eq!(app.get_launch_java_count(), 1, "retain the pending list");
        assert_eq!(
            element(&app, "ServerScreen::choose-java").accessible_enabled(),
            Some(true)
        );
        assert_eq!(
            element(&app, "LaunchTab::java-auto").accessible_enabled(),
            Some(false)
        );
        backtab(&app);
        if remaining == 0 {
            // The same row owns logical focus while the host window is inactive.
            app.window()
                .dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        scan.add_permits(1);
        until("replace focused Java result", || !m.get_scanning()).await;
        turn().await;
        if remaining == 0 {
            app.window()
                .dispatch_event(WindowEvent::WindowActiveChanged(true));
        }
        assert_eq!(app.get_launch_java_count(), remaining);
        assert_eq!(
            m.get_java_installs()
                .row_data(0)
                .as_ref()
                .map(|r| r.path.as_str()),
            expected_path
        );
        key(&app, Key::Escape);
        assert!(
            !detect_open(&app),
            "first Escape must dismiss Detect after replacement"
        );
        assert_eq!(m.get_java_choice(), "auto", "Escape never selected Java");
        key(&app, Key::Return);
        turn().await;
        assert!(detect_open(&app), "Detect opener must regain focus");
    }

    // Programmatic scan admission does not move focus off Discover. Its
    // subsequent activation proves the result did not steal stable focus.
    m.invoke_rescan_java();
    turn().await;
    scan.add_permits(1);
    until("publish results from stable focus", || !m.get_scanning()).await;
    turn().await;
    key(&app, Key::Return);
    assert!(m.get_scanning(), "result stole focus from Discover");
    key(&app, Key::Escape);
    assert!(!detect_open(&app));
    click(&app, "LaunchTab::min-ram");
    key(&app, Key::Home);
    let before = m.get_min_ram();
    scan.add_permits(1);
    until("publish with Detect closed", || !m.get_scanning()).await;
    turn().await;
    assert!(!detect_open(&app), "scan completion must not reopen Detect");
    key(&app, "1");
    assert_eq!(m.get_min_ram(), format!("1{before}").as_str());
    set(&app, "LaunchTab::min-ram", &before);

    click(&app, "LaunchTab::rescan-java");
    click(&app, "ServerScreen::choose-java");
    assert_eq!(app.get_launch_java_choice(), "manual");
    assert_eq!(m.get_java_path(), java.to_string_lossy());
    assert!(app.get_launch_dirty());
    assert_eq!(
        fs::read(settings.server_folder("alpha").join("server.json")).unwrap(),
        persisted
    );
    until("selected runtime preview", || !app.get_launch_resolving()).await;
    assert_eq!(app.get_launch_resolved_path(), java.to_string_lossy());
    click(&app, "LaunchTab::pick-java");
    assert_eq!(m.get_java_pick_sequence(), admitted.wrapping_add(1));
    set(&app, "LaunchTab::java-path", "/newer/manual/java");
    picker.add_permits(1);
    until("stale picker", || !app.get_launch_picking()).await;
    assert_eq!(
        app.global::<LaunchModel>().get_java_path(),
        "/newer/manual/java"
    );
    click(&app, "LaunchTab::java-auto");
    // Save snapshot is admitted through the real configuration lock. An edit
    // made while blocked remains dirty; the persisted snapshot is not newer.
    set(&app, "LaunchTab::min-ram", "1024");
    let config = core.process.configuration.lock().await;
    click(&app, "LaunchTab::save");
    assert!(app.get_launch_saving());
    set(&app, "LaunchTab::min-ram", "1536");
    drop(config);
    until("late save", || !app.get_launch_saving()).await;
    assert_eq!(app.get_launch_min_ram(), "1536");
    assert!(app.get_launch_dirty());
    assert_eq!(
        manager::find_server(&settings, "alpha").unwrap().min_ram,
        1024
    );
    saved(&app).await;
    // Merely switching tabs and processing live card/status events keeps draft.
    set(&app, "LaunchTab::min-ram", "1792");
    click(&app, "ServerScreen::console-tab");
    sink.status("alpha", "stopped", None);
    click(&app, "ServerScreen::launch-tab");
    assert_eq!(app.get_launch_min_ram(), "1792");
    // Hold initial metadata loads, then rapidly A -> B -> A. Only the final
    // generation can populate after the filesystem jobs finish.
    let settings_lock = core.settings.lock().await;
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    click(&app, "ServerScreen::launch-tab");
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    click(&app, "ServerScreen::launch-tab");
    drop(settings_lock);
    until("rapid reopen", || !app.get_launch_loading()).await;
    assert_eq!(app.get_launch_server(), "alpha");
    click(&app, "LaunchTab::rescan-java");
    click(&app, "ServerScreen::discover-java");
    until("old server discovery admitted", || {
        scan_calls.load(Ordering::SeqCst) == 6
    })
    .await;
    let old_sequence = m.get_session_sequence();
    open(&app, "beta").await;
    open(&app, "alpha").await;
    scan.add_permits(1);
    until("old discovery resolved", || {
        scan_completions.load(Ordering::SeqCst) == 6
    })
    .await;
    turn().await;
    assert_eq!(app.get_launch_java_count(), 0);
    assert!(!m.invoke_choose_detected_java(java.to_string_lossy().as_ref().into(), old_sequence));
    assert_eq!(app.get_launch_min_ram(), "1536");
    // Catalog is selected-core aware, numerically sorted, and read-only.
    click(&app, "LaunchTab::change-version");
    let versions = request(&mut requests).await;
    assert_eq!(versions.core, "fabric");
    assert!(versions.mc.is_none());
    versions
        .reply
        .send(Ok(vec!["1.9".into(), "1.21.1".into(), "1.20.4".into()]))
        .unwrap();
    let initial = request(&mut requests).await;
    assert_eq!(initial.mc.as_deref(), Some("1.20.4"));
    until("versions", || !app.get_launch_versions_loading()).await;
    assert_eq!(
        app.global::<LaunchModel>()
            .get_versions()
            .row_data(0)
            .unwrap(),
        "1.21.1"
    );
    assert_eq!(app.get_launch_picked_loader(), "0.15.0");
    assert!(!m.get_custom_version_open());
    element(&app, "LaunchTab::version-options").invoke_accessible_expand_action();
    ElementHandle::find_by_accessible_label(&app, "1.21.1")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    let newer = request(&mut requests).await;
    assert_eq!(newer.mc.as_deref(), Some("1.21.1"));
    newer.reply.send(Ok(vec!["0.16.0".into()])).unwrap();
    until("loaders", || !app.get_launch_loaders_loading()).await;
    initial.reply.send(Ok(vec!["old-loader".into()])).unwrap();
    turn().await;
    assert_eq!(
        app.global::<LaunchModel>()
            .get_loaders()
            .row_data(0)
            .unwrap(),
        "0.16.0"
    );
    element(&app, "LaunchTab::loader-options").invoke_accessible_expand_action();
    ElementHandle::find_by_accessible_label(&app, "0.16.0")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    click(&app, "LaunchTab::apply-version");
    assert!(app.get_launch_confirm_open());
    click(&app, "LaunchTab::cancel-confirm");
    assert!(!app.get_launch_confirm_open());
    assert_eq!(version.calls.load(Ordering::SeqCst), 0);
    click(&app, "LaunchTab::cancel-version");
    assert_eq!(version.calls.load(Ordering::SeqCst), 0);
    // Stale catalog completion after A -> B -> A cannot reopen a dialog.
    click(&app, "LaunchTab::change-version");
    let stale_versions = request(&mut requests).await;
    let stale_loaders = request(&mut requests).await;
    open(&app, "beta").await;
    open(&app, "alpha").await;
    let _ = stale_versions.reply.send(Ok(vec!["stale".into()]));
    let _ = stale_loaders.reply.send(Ok(vec!["stale".into()]));
    turn().await;
    assert!(!app.get_launch_version_open());
    assert_eq!(app.get_launch_server(), "alpha");
    click(&app, "LaunchTab::change-version");
    let versions = request(&mut requests).await;
    versions
        .reply
        .send(Err("offline fixture catalog".into()))
        .unwrap();
    let loaders = request(&mut requests).await;
    loaders.reply.send(Ok(vec![])).unwrap();
    until("offline error", || !app.get_launch_versions_loading()).await;
    assert!(!app.get_launch_version_error().is_empty());
    element(&app, "LaunchTab::custom-version-toggle").invoke_accessible_default_action();
    set(&app, "LaunchTab::version-input", "1.21.1");
    let loaders = request(&mut requests).await;
    loaders.reply.send(Ok(vec!["0.16.0".into()])).unwrap();
    set(&app, "LaunchTab::loader-input", "0.16.0");
    let before = fs::read(settings.server_folder("alpha").join("server.json")).unwrap();
    version.fail.store(true, Ordering::SeqCst);
    click(&app, "LaunchTab::apply-version");
    click(&app, "LaunchTab::confirm-apply");
    until("apply backend", || version.entered.load(Ordering::SeqCst)).await;
    assert_eq!(version.calls.load(Ordering::SeqCst), 1);
    until("scoped stage", || {
        app.get_launch_stage() == "Installing loader…"
    })
    .await;
    assert_eq!(app.get_launch_progress(), -1.);
    // Neither the card callback nor direct services may start/save during apply.
    let toast_before = app.get_toast_count();
    app.global::<ServersModel>().invoke_start("alpha".into());
    until("card start refused", || {
        app.get_toast_count() > toast_before
    })
    .await;
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert!(runtime::save(
        &core.process,
        &settings,
        "alpha",
        &read_draft(&app).unwrap()
    )
    .await
    .is_err());
    assert!(core.process.running.lock().await.is_empty());
    assert_eq!(meta.mc_version, "1.20.4");
    set(&app, "LaunchTab::min-ram", "2048"); // real input action while IO is pending
    version.gate.add_permits(1);
    until("failed apply", || !app.get_launch_applying()).await;
    assert!(app.get_launch_version_open());
    assert!(!app.get_launch_version_error().is_empty());
    assert_eq!(
        fs::read(settings.server_folder("alpha").join("server.json")).unwrap(),
        before
    );
    assert_eq!(
        fs::read(settings.server_folder("alpha").join("server.jar")).unwrap(),
        b"old jar"
    );
    // Retry on the same open dialog, successful metadata + header patch.
    version.fail.store(false, Ordering::SeqCst);
    version.entered.store(false, Ordering::SeqCst);
    click(&app, "LaunchTab::apply-version");
    click(&app, "LaunchTab::confirm-apply");
    until("retry backend", || version.entered.load(Ordering::SeqCst)).await;
    version.gate.add_permits(1);
    until("successful apply", || !app.get_launch_applying()).await;
    assert!(!app.get_launch_version_open());
    assert_eq!(version.calls.load(Ordering::SeqCst), 2);
    assert_eq!(app.get_launch_version(), "1.21.1");
    assert_eq!(app.get_launch_progress(), 100.);
    let patched_card = app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .find(|r| r.id == "alpha")
        .unwrap();
    assert_eq!(patched_card.loader_version, "0.16.0");
    assert_eq!(
        patched_card.name_initial,
        crate::server_card::name_initial(patched_card.name.as_str())
    );
    assert_eq!(
        app.global::<ServersModel>()
            .get_items()
            .iter()
            .find(|r| r.id == "alpha")
            .unwrap()
            .mc_version,
        "1.21.1"
    );
    assert_eq!(
        fs::read(settings.server_folder("alpha").join("world-marker")).unwrap(),
        b"unchanged"
    );
    // Command/Java survives explicit persistence; no actual process ran.
    click(&app, "LaunchTab::java-auto");
    saved(&app).await;
    open(&app, "beta").await;
    open(&app, "alpha").await;
    assert_eq!(app.get_launch_java_choice(), "auto");
    until("updated command", || {
        !app.get_launch_resolving() && !app.get_launch_command().is_empty()
    })
    .await;
    assert!(app.get_launch_command().contains("-Xms2048M"));
    let json: serde_json::Value = serde_json::from_slice(
        &fs::read(settings.server_folder("alpha").join("server.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(json["future_field"]["preserve"], true);
    assert!(core.process.running.lock().await.is_empty());
    assert_eq!(app.global::<ServerView>().get_active_tab(), "launch");
    // Exact same-core MC/loader selections for every supported loader family.
    // Only fixture metadata is changed; the injected backend never installs Java.
    for (kind, loader) in [
        ("forge", "52.0.1"),
        ("neoforge", "21.1.1"),
        ("quilt", "0.27.0"),
    ] {
        let mut fixture = manager::find_server(&settings, "beta").unwrap();
        fixture.core = kind.into();
        fixture.mc_version = "1.21".into();
        fixture.loader_version = Some("fixture-old".into());
        manager::save_meta(&settings.server_folder("beta"), &fixture).unwrap();
        m.invoke_close();
        open(&app, "beta").await;
        m.invoke_open_versions();
        assert!(!m.get_custom_version_open());
        let versions = request(&mut requests).await;
        assert_eq!(versions.core, kind);
        versions.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
        let initial = request(&mut requests).await;
        assert_eq!(initial.core, kind);
        initial.reply.send(Ok(vec!["fixture-old".into()])).unwrap();
        until("initial family loader", || !m.get_loaders_loading()).await;
        m.invoke_select_version("1.21.1".into());
        assert!(m.get_picked_loader().is_empty());
        let loaders = request(&mut requests).await;
        assert_eq!(loaders.core, kind);
        assert_eq!(loaders.mc.as_deref(), Some("1.21.1"));
        loaders.reply.send(Ok(vec![loader.into()])).unwrap();
        until("selected family loader", || !m.get_loaders_loading()).await;
        m.invoke_select_loader(loader.into());
        m.invoke_request_apply();
        assert!(m.get_confirm_open());
        version.entered.store(false, Ordering::SeqCst);
        m.invoke_confirm();
        until("family fake apply", || {
            version.entered.load(Ordering::SeqCst)
        })
        .await;
        version.gate.add_permits(1);
        until("family commit", || !m.get_applying()).await;
        assert!(!m.get_version_open(), "{}", m.get_version_error());
        let saved = manager::find_server(&settings, "beta").unwrap();
        assert_eq!(saved.core, kind);
        assert_eq!(saved.mc_version, "1.21.1");
        assert_eq!(saved.loader_version.as_deref(), Some(loader));
    }
    // A failed load is not a baseline either: no stale editable form or Save.
    let m = app.global::<LaunchModel>();
    m.invoke_open("missing-fixture".into());
    until("failed baseline", || !m.get_loading()).await;
    assert!(!m.get_ready());
    assert!(!m.get_error().is_empty());
    assert!(
        ElementHandle::find_by_element_id(&app, "LaunchTab::min-ram")
            .next()
            .is_none()
    );
    m.invoke_edited();
    m.invoke_save();
    assert!(!m.get_dirty() && !m.get_saving());
    assert_eq!(
        element(&app, "AppWindow::probe-launch-ready")
            .accessible_label()
            .as_deref(),
        Some("false")
    );
    app.hide().unwrap();
    slint::select_bundled_translation("en").unwrap();
}
