//! Invoked on the production headless event loop by server_view::tests.
use super::*;
use crate::services::autostart::DesktopAutostart;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

struct TestAutostart {
    desktop: DesktopAutostart,
    writes: AtomicUsize,
    entered: AtomicBool,
    delay: AtomicBool,
    read_entered: AtomicBool,
    read_gate: (Mutex<bool>, std::sync::Condvar),
}
impl Autostart for TestAutostart {
    fn is_enabled(&self) -> Result<bool, String> {
        self.read_entered.store(true, Ordering::SeqCst);
        let (gate, wake) = &self.read_gate;
        let mut ready = gate.lock().unwrap();
        while !*ready {
            ready = wake.wait(ready).unwrap();
        }
        self.desktop.is_enabled()
    }
    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        if self.delay.load(Ordering::SeqCst) {
            self.entered.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(150));
        }
        self.desktop.set_enabled(enabled)
    }
}
// Always release the blocking baseline worker, including on a failed
// regression assertion (otherwise runtime shutdown would wait forever).
struct ReleaseRead(Arc<TestAutostart>);
impl Drop for ReleaseRead {
    fn drop(&mut self) {
        *self.0.read_gate.0.lock().unwrap() = true;
        self.0.read_gate.1.notify_all();
    }
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn click(app: &AppWindow, id: &str) {
    let e = element(app, id);
    let origin = e.absolute_position();
    let size = e.size();
    let position =
        slint::LogicalPosition::new(origin.x + size.width / 2., origin.y + size.height / 2.);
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
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn edit(app: &AppWindow, label: &str, text: &str) {
    let e = ElementHandle::find_by_accessible_label(app, label)
        .last()
        .unwrap();
    let origin = e.absolute_position();
    let size = e.size();
    let position =
        slint::LogicalPosition::new(origin.x + size.width / 2., origin.y + size.height / 2.);
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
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
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(Instant::now() < deadline, "timeout {message}");
        turn().await;
    }
}
async fn open(app: &AppWindow) {
    app.global::<SettingsModel>().invoke_open();
    until("settings loaded", || !app.get_settings_loading()).await;
}

pub(crate) async fn checks() {
    let root = tempfile::tempdir().unwrap();
    let servers = root.path().join("servers");
    fs::create_dir(&servers).unwrap();
    let java_path = root.path().join("fake java");
    fs::write(
        &java_path,
        "#!/bin/sh\nprintf 'openjdk version \"21.0.4\" Temurin\\n' >&2\n",
    )
    .unwrap();
    fs::set_permissions(&java_path, fs::Permissions::from_mode(0o755)).unwrap();
    let initial = Settings {
        theme: "dark".into(), // Existing-user fixture, not the new-user default.
        servers_dir: servers.to_string_lossy().into(),
        console_max_lines: 7654,
        notify_desktop: false,
        ..Settings::default()
    };
    let core = Arc::new(CoreState::new(initial.clone()));
    let path = root.path().join("config/settings.json");
    initial.save_to(&path).unwrap();
    let auto = Arc::new(TestAutostart {
        desktop: DesktopAutostart {
            config_root: root.path().join("isolated-xdg"),
            executable: root.path().join("app with spaces"),
        },
        writes: AtomicUsize::new(0),
        entered: AtomicBool::new(false),
        delay: AtomicBool::new(false),
        read_entered: AtomicBool::new(false),
        read_gate: (Mutex::new(false), std::sync::Condvar::new()),
    });
    let scan_gate = Arc::new(tokio::sync::Semaphore::new(0));
    let pick_gate = Arc::new(tokio::sync::Semaphore::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let deps = SettingsDependencies {
        path: path.clone(),
        autostart: auto.clone(),
        discover: Arc::new({
            let gate = scan_gate.clone();
            let calls = calls.clone();
            move || {
                let gate = gate.clone();
                let java = java_path.clone();
                calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    gate.acquire().await.unwrap().forget();
                    java::detect_candidates(vec![(java, "Fixture".into())]).await
                })
            }
        }),
        pick_folder: Arc::new({
            let gate = pick_gate.clone();
            let target = root
                .path()
                .join("picked folder")
                .to_string_lossy()
                .into_owned();
            move |_| {
                let gate = gate.clone();
                let target = target.clone();
                Box::pin(async move {
                    gate.acquire().await.unwrap().forget();
                    Some(target)
                })
            }
        }),
    };
    // Saved appearance is applied on connect, not only after opening Settings.
    {
        let startup_app = AppWindow::new().unwrap();
        let startup_core = Arc::new(CoreState::new(Settings {
            theme: "kanagawa-paper".into(),
            lang: "ru".into(),
            ..initial.clone()
        }));
        let (_sink, _bridge) =
            crate::bridge::connect_with_settings(&startup_app, startup_core, deps.clone());
        startup_app.show().unwrap();
        assert_eq!(startup_app.get_theme_id(), "kanagawa-paper");
        assert_eq!(
            startup_app.global::<Theme>().get_surface0(),
            slint::Color::from_rgb_u8(31, 31, 40)
        );
        startup_app
            .global::<Nav>()
            .set_current_screen("settings".into());
        assert_eq!(
            element(&startup_app, "SettingsScreen::heading")
                .accessible_label()
                .as_deref(),
            Some("Настройки")
        );
        startup_app.hide().unwrap();
    }
    let app = AppWindow::new().unwrap();
    let (_sink, _bridge) = crate::bridge::connect_with_settings(&app, core.clone(), deps.clone());
    app.show().unwrap();
    // First open: OS startup is already enabled but its baseline read is
    // blocked. Real RAM keys and programmatic callbacks must not erase it.
    auto.desktop.set_enabled(true).unwrap();
    let release_read = ReleaseRead(auto.clone());
    click(&app, "ServersScreen::settings");
    until("OS baseline entered", || {
        auto.read_entered.load(Ordering::SeqCst)
    })
    .await;
    let pending = app.global::<SettingsModel>();
    assert!(pending.get_loading());
    if ElementHandle::find_by_accessible_label(&app, "Default min RAM (MB)")
        .next()
        .is_some()
    {
        edit(&app, "Default min RAM (MB)", "1024");
    } else {
        key(&app, "1024");
    }
    pending.invoke_edited();
    pending.invoke_select_theme("nord".into());
    pending.invoke_set_autostart(false);
    pending.invoke_add_override();
    pending.invoke_pick_directory();
    pending.invoke_rescan();
    pending.invoke_save();
    assert!(
        !pending.get_dirty(),
        "loading edits cannot suppress baseline initialization"
    );
    assert!(!pending.get_saving() && !pending.get_picking() && !pending.get_scanning());
    drop(release_read);
    until("first baseline loaded", || !pending.get_loading()).await;
    assert!(pending.get_autostart() && pending.get_autostart_known());
    edit(&app, "Default min RAM (MB)", "1024");
    click(&app, "SettingsScreen::save");
    until("unrelated save with startup ON", || !pending.get_saving()).await;
    assert!(auto.desktop.is_enabled().unwrap());
    assert_eq!(auto.writes.load(Ordering::SeqCst), 0);
    pending.invoke_back();
    // Reset only this fixture for the remaining existing scenarios.
    auto.desktop.set_enabled(false).unwrap();
    *core.settings.lock().await = initial.clone();
    initial.save_to(&path).unwrap();
    assert_eq!(app.get_theme_id(), "dark");
    assert_eq!(
        app.global::<Theme>().get_surface0(),
        slint::Color::from_rgb_u8(11, 18, 32)
    );
    // Real navigation/render, no duplicate callback implementation.
    click(&app, "ServersScreen::settings");
    until("open", || {
        app.get_current_screen() == "settings" && !app.get_settings_loading()
    })
    .await;
    let m = app.global::<SettingsModel>();
    assert_eq!(m.get_console_max_lines(), "7654");
    assert!(!m.get_dirty());
    assert!(m.get_autostart_known());
    assert_eq!(
        element(&app, "AppWindow::probe-settings-loading")
            .accessible_label()
            .as_deref(),
        Some("false")
    );
    assert_eq!(
        element(&app, "SettingsScreen::heading")
            .accessible_label()
            .as_deref(),
        Some("Settings")
    );
    // EN/RU search and category intersection are production filter callbacks.
    edit(&app, "Search settings…", "тема");
    assert!(m.get_show_interface());
    assert!(!m.get_show_servers());
    click(&app, "SettingsScreen::category-servers");
    assert!(!m.get_show_interface());
    assert!(!m.get_show_servers());
    m.set_query("RAM".into());
    m.invoke_filter();
    assert!(m.get_show_servers());
    m.set_query("".into());
    m.set_category("all".into());
    m.invoke_filter();
    // Real field key editing, immediate validation and no file/core mutation.
    edit(&app, "Default min RAM (MB)", "64");
    assert_eq!(m.get_min_ram(), "64");
    assert!(app.get_settings_dirty());
    click(&app, "SettingsScreen::save");
    assert!(m.get_error().contains("128"));
    assert_eq!(core.settings.lock().await.min_ram_default, 2048);
    edit(&app, "Default min RAM (MB)", "1024");
    m.set_notify_on_start(false);
    m.set_notify_on_stop(true);
    m.set_notify_on_crash(false);
    m.set_notify_on_backup(true);
    m.set_tray_enabled(false);
    m.set_max_ram("3072".into());
    m.invoke_edited();
    click(&app, "SettingsScreen::save");
    until("saved", || !m.get_saving()).await;
    assert!(m.get_error().is_empty());
    assert!(!m.get_dirty());
    assert_eq!(
        auto.writes.load(Ordering::SeqCst),
        0,
        "unrelated save MUST NOT enable login startup"
    );
    let saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.console_max_lines, 7654);
    assert_eq!(saved.min_ram_default, 1024);
    assert!(
        !saved.notify_desktop
            && !saved.notify_on_start
            && saved.notify_on_stop
            && !saved.notify_on_crash
            && saved.notify_on_backup
    );
    assert!(!saved.tray_enabled);
    click(&app, "SettingsScreen::back");
    open(&app).await;
    assert_eq!(m.get_max_ram(), "3072");
    // Actual translated text (not merely lang property), preview and discard.
    m.invoke_select_theme("nord".into());
    assert_eq!(app.get_theme_id(), "nord");
    m.invoke_select_language("ru".into());
    assert_eq!(
        element(&app, "SettingsScreen::heading")
            .accessible_label()
            .as_deref(),
        Some("Настройки")
    );
    assert_eq!(
        element(&app, "SettingsScreen::save")
            .accessible_label()
            .as_deref(),
        Some("Сохранить")
    );
    assert_eq!(
        element(&app, "SettingsScreen::category-general")
            .accessible_label()
            .as_deref(),
        Some("Общие")
    );
    m.invoke_select_language("en".into());
    assert_eq!(
        element(&app, "SettingsScreen::heading")
            .accessible_label()
            .as_deref(),
        Some("Settings")
    );
    m.invoke_select_language("ru".into());
    m.invoke_back();
    assert!(m.get_exit_open());
    m.invoke_discard_and_leave();
    assert_eq!(app.get_theme_id(), "dark");
    assert_eq!(m.get_lang(), "en");
    assert!(
        ElementHandle::find_by_accessible_label(&app, "0 servers")
            .next()
            .is_some(),
        "plural source works again after EN discard"
    );
    open(&app).await;
    m.invoke_select_theme("custom".into());
    m.set_custom_brand("nope".into());
    m.invoke_edited();
    m.invoke_save();
    assert!(m.get_error().contains("#RGB"));
    assert_eq!(core.settings.lock().await.theme, "dark");
    m.set_custom_brand("#AbC".into());
    m.invoke_edited();
    m.invoke_save();
    until("custom saved", || !m.get_saving()).await;
    assert_eq!(m.get_custom_brand(), "#aabbcc");
    assert_eq!(
        app.global::<Theme>().get_brand(),
        slint::Color::from_rgb_u8(170, 187, 204)
    );
    m.invoke_reset_custom();
    assert_eq!(m.get_custom_brand(), "#27c985");
    m.invoke_back();
    assert!(m.get_exit_open());
    m.invoke_discard_and_leave();
    assert_eq!(
        app.global::<Theme>().get_brand(),
        slint::Color::from_rgb_u8(170, 187, 204)
    );
    open(&app).await;
    m.set_override_major("21".into());
    m.set_override_path(" /fixture/bin/java ".into());
    m.invoke_add_override();
    assert_eq!(app.get_settings_override_count(), 1);
    m.invoke_save();
    until("override save", || !m.get_saving()).await;
    assert_eq!(
        core.settings
            .lock()
            .await
            .java_overrides
            .get(&21)
            .map(String::as_str),
        Some("/fixture/bin/java")
    );
    m.invoke_remove_override("21".into());
    assert_eq!(app.get_settings_override_count(), 0);
    // Production probe of fake Java executable, with late scan generation guard.
    m.invoke_rescan();
    assert!(m.get_scanning());
    scan_gate.add_permits(1);
    until("java scan", || !m.get_scanning()).await;
    let java = m.get_java_installs().row_data(0).unwrap();
    assert_eq!(java.major, 21);
    assert_eq!(java.vendor, "Eclipse Temurin");
    assert_eq!(java.source, "Fixture");
    assert!(java.path.ends_with("fake java"));
    m.invoke_rescan();
    until("scan started", || calls.load(Ordering::SeqCst) == 2).await;
    m.invoke_back();
    m.invoke_discard_and_leave();
    open(&app).await;
    // Start a newer scan. Old result must not clear the new scanning flag.
    m.invoke_rescan();
    until("new scan started", || calls.load(Ordering::SeqCst) == 3).await;
    scan_gate.add_permits(1);
    for _ in 0..15 {
        turn().await;
    }
    assert!(m.get_scanning());
    scan_gate.add_permits(1);
    until("new scan finished", || !m.get_scanning()).await;
    // A late picker cannot overwrite even an unrelated newer draft edit.
    m.invoke_pick_directory();
    m.set_min_ram("1152".into());
    m.invoke_edited();
    pick_gate.add_permits(1);
    until("stale picker complete", || !m.get_picking()).await;
    assert_eq!(m.get_servers_dir(), initial.servers_dir);
    m.invoke_pick_directory();
    pick_gate.add_permits(1);
    until("picker complete", || !m.get_picking()).await;
    assert!(m.get_servers_dir().ends_with("picked folder"));
    m.invoke_back();
    m.invoke_discard_and_leave();
    // Failed settings write rolls back login startup and leaves core unchanged.
    open(&app).await;
    let before = core.settings.lock().await.clone();
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    m.invoke_set_autostart(true);
    m.invoke_save();
    until("save failure", || !m.get_saving()).await;
    assert!(!m.get_error().is_empty());
    assert!(*core.settings.lock().await == before);
    assert!(!auto.is_enabled().unwrap());
    assert_eq!(auto.writes.load(Ordering::SeqCst), 2);
    fs::remove_dir(&path).unwrap();
    fs::write(&path, bytes).unwrap();
    // Late save must commit its snapshot, not erase the newer edited draft.
    auto.delay.store(true, Ordering::SeqCst);
    m.invoke_save();
    until("autostart worker entered", || {
        auto.entered.load(Ordering::SeqCst)
    })
    .await;
    m.set_max_ram("8192".into());
    m.invoke_edited();
    until("slow save complete", || !m.get_saving()).await;
    assert_eq!(m.get_max_ram(), "8192");
    assert!(m.get_dirty());
    assert_eq!(core.settings.lock().await.max_ram_default, 3072);
    assert!(auto.is_enabled().unwrap());
    // No user autostart paths are used; restore isolated state for cleanup.
    auto.delay.store(false, Ordering::SeqCst);
    m.invoke_set_autostart(false);
    m.invoke_save();
    until("save newer draft", || !m.get_saving()).await;
    assert_eq!(core.settings.lock().await.max_ram_default, 8192);
    m.invoke_back();
    app.hide().unwrap();
    exit_regression().await;
}

async fn exit_regression() {
    let root = tempfile::tempdir().unwrap();
    let initial = Settings {
        servers_dir: root.path().join("servers").to_string_lossy().into(),
        ..Settings::default()
    };
    let path = root.path().join("settings.json");
    initial.save_to(&path).unwrap();
    let original_bytes = fs::read(&path).unwrap();
    let core = Arc::new(CoreState::new(initial.clone()));
    let pick_gate = Arc::new(tokio::sync::Semaphore::new(0));
    let app = AppWindow::new().unwrap();
    let session = connect_session(
        &app,
        core.clone(),
        SettingsDependencies {
            path: path.clone(),
            autostart: Arc::new(DesktopAutostart {
                config_root: root.path().join("xdg"),
                executable: root.path().join("app"),
            }),
            discover: Arc::new(|| Box::pin(async { Vec::new() })),
            pick_folder: Arc::new({
                let gate = pick_gate.clone();
                move |_| {
                    let gate = gate.clone();
                    Box::pin(async move {
                        gate.acquire().await.unwrap().forget();
                        Some("/never-apply-fixture".into())
                    })
                }
            }),
        },
    );
    app.show().unwrap();
    open(&app).await;
    let m = app.global::<SettingsModel>();
    m.set_query("RAM".into());
    m.invoke_filter();
    m.set_min_ram("64".into());
    m.invoke_edited();
    m.invoke_select_theme("nord".into());
    m.invoke_select_language("ru".into());
    click(&app, "SettingsScreen::back");
    assert!(m.get_exit_open());
    m.invoke_open(); // Never replace an already-mounted session.
    m.invoke_select_theme("dark".into());
    m.invoke_select_language("en".into());
    m.invoke_pick_directory();
    m.invoke_rescan();
    m.invoke_save();
    assert!(!m.get_picking() && !m.get_scanning() && !m.get_saving());
    key(&app, Key::Return);
    assert!(!m.get_exit_open());
    assert_eq!(m.get_query(), "RAM");
    assert_eq!(m.get_min_ram(), "64");
    assert_eq!(
        (m.get_theme().as_str(), m.get_lang().as_str()),
        ("nord", "ru")
    );
    assert_eq!(fs::read(&path).unwrap(), original_bytes);

    click(&app, "SettingsScreen::back");
    click(&app, "SettingsScreen::save-and-leave");
    assert!(!m.get_exit_open() && m.get_dirty());
    assert!(m.get_error().contains("128"));
    assert_eq!(app.get_current_screen(), "settings");
    assert_eq!(fs::read(&path).unwrap(), original_bytes);

    m.set_min_ram("1024".into());
    m.invoke_edited();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    click(&app, "SettingsScreen::back");
    click(&app, "SettingsScreen::save-and-leave");
    until("exit write error", || !m.get_saving()).await;
    assert!(!m.get_exit_open() && m.get_dirty() && !m.get_error().is_empty());
    assert_eq!(app.get_current_screen(), "settings");
    assert_eq!(*core.settings.lock().await, initial);
    fs::remove_dir(&path).unwrap();
    fs::write(&path, original_bytes).unwrap();

    let held = core.process.configuration.lock().await;
    m.invoke_back();
    m.invoke_save_and_leave();
    assert!(m.get_exit_open() && m.get_saving());
    m.invoke_stay();
    m.invoke_discard_and_leave();
    m.invoke_open();
    assert!(m.get_exit_open() && m.get_dirty());
    // Only test code can inject this revision while the form is blocked.
    // It exercises the completion's defensive revision comparison directly.
    m.set_min_ram("1536".into());
    lock(&session).revision += 1;
    drop(held);
    until("older exit snapshot committed", || !m.get_saving()).await;
    assert_eq!(app.get_current_screen(), "settings");
    assert_eq!(core.settings.lock().await.min_ram_default, 1024);
    assert_eq!(m.get_min_ram(), "1536");
    assert!(!m.get_exit_open() && m.get_dirty());
    m.invoke_back();
    m.invoke_save_and_leave();
    until("latest snapshot saved and left", || {
        app.get_current_screen() == "servers"
    })
    .await;
    let saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.min_ram_default, 1536);
    assert_eq!((saved.theme.as_str(), saved.lang.as_str()), ("nord", "ru"));

    open(&app).await;
    m.invoke_select_theme("dark".into());
    m.invoke_select_language("en".into());
    m.invoke_pick_directory();
    click(&app, "SettingsScreen::back");
    click(&app, "SettingsScreen::discard-and-leave");
    open(&app).await;
    pick_gate.add_permits(1);
    turn().await;
    assert_eq!(m.get_servers_dir(), initial.servers_dir);
    assert_eq!(app.get_theme_id(), "nord");
    assert_eq!(m.get_lang(), "ru");
    assert!(!m.get_dirty());
    assert_eq!(
        serde_json::from_slice::<Settings>(&fs::read(&path).unwrap()).unwrap(),
        saved
    );
    // Font preferences use the real Settings save/discard pipeline. Only their
    // preview samples change in this running app; activation is startup-only.
    m.set_category("fonts".into());
    m.invoke_filter();
    let active_ui = app.global::<crate::Typography>().get_ui_family();
    let active_code = app.global::<crate::Typography>().get_code_family();
    element(&app, "SettingsScreen::font-ui-monocraft").invoke_accessible_default_action();
    element(&app, "SettingsScreen::font-code-monocraft").invoke_accessible_default_action();
    m.set_mods_page_size("50".into());
    m.invoke_edited();
    assert_eq!(m.get_ui_font(), "monocraft");
    assert_eq!(m.get_code_font(), "monocraft");
    assert!(m.get_dirty());
    m.invoke_save();
    until("font settings committed", || !m.get_saving()).await;
    assert!(m.get_error().is_empty());
    let fonts_saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        (fonts_saved.ui_font.as_str(), fonts_saved.code_font.as_str()),
        ("monocraft", "monocraft")
    );
    assert_eq!(fonts_saved.min_ram_default, saved.min_ram_default);
    assert_eq!(fonts_saved.mods_page_size, 50);
    assert_eq!(fonts_saved.theme, saved.theme);
    assert_eq!(app.global::<crate::Typography>().get_ui_family(), active_ui);
    assert_eq!(
        app.global::<crate::Typography>().get_code_family(),
        active_code
    );
    assert!(
        !crate::font_view::apply_startup(&app, "monocraft", "monocraft"),
        "never reshape a visible app"
    );
    m.invoke_select_font("code".into(), "system".into());
    m.invoke_select_font("ui".into(), "../../arbitrary.ttf".into());
    assert!(!m.get_dirty());
    assert_eq!(m.get_code_font(), "monocraft");
    m.invoke_select_font("ui".into(), "dejavu".into());
    m.invoke_select_font("code".into(), "dejavu".into());
    m.set_mods_page_size("10".into());
    m.invoke_edited();
    m.invoke_back();
    assert!(m.get_exit_open());
    m.invoke_discard_and_leave();
    open(&app).await;
    assert_eq!(m.get_ui_font(), "monocraft");
    assert_eq!(m.get_code_font(), "monocraft");
    assert_eq!(m.get_mods_page_size(), "50");
    assert_eq!(
        app.global::<crate::Typography>().get_code_family(),
        active_code
    );
    assert_eq!(
        serde_json::from_slice::<Settings>(&fs::read(&path).unwrap()).unwrap(),
        fonts_saved
    );
    let restarted = AppWindow::new().unwrap();
    assert!(crate::font_view::apply_startup(
        &restarted,
        &fonts_saved.ui_font,
        &fonts_saved.code_font
    ));
    assert_eq!(
        restarted.global::<crate::Typography>().get_ui_family(),
        "Monocraft"
    );
    assert_eq!(
        restarted.global::<crate::Typography>().get_code_family(),
        "Monocraft"
    );
    assert!(
        !crate::font_view::apply_startup(&restarted, "system", "dejavu"),
        "initialization is one-shot"
    );
    restarted.show().unwrap();
    restarted.hide().unwrap();
    app.hide().unwrap();
}

#[tokio::test]
async fn directory_change_refuses_running_and_old_start_snapshot() {
    use crate::services::{
        events::StderrSink,
        server::{
            manager::ServerMeta,
            process::{self, RunningServer},
        },
        utils::RingBuffer,
    };
    let root = tempfile::tempdir().unwrap();
    let core = CoreState::new(Settings {
        servers_dir: root.path().join("old").to_string_lossy().into(),
        ..Settings::default()
    });
    let deps = SettingsDependencies {
        path: root.path().join("settings.json"),
        autostart: Arc::new(DesktopAutostart {
            config_root: root.path().into(),
            executable: "/fixture/app".into(),
        }),
        discover: Arc::new(|| Box::pin(async { Vec::new() })),
        pick_folder: Arc::new(|_| Box::pin(async { None })),
    };
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "read x"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let stdin = child.stdin.take();
    core.process.running.lock().await.insert(
        "fixture".into(),
        RunningServer {
            pid,
            child: Arc::new(tokio::sync::Mutex::new(child)),
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            stop_requested: Default::default(),
            console: Arc::new(Mutex::new(RingBuffer::new(16))),
            started_at: Instant::now(),
        },
    );
    let old = core.settings.lock().await.clone();
    let mut next = old.clone();
    next.servers_dir = root.path().join("new").to_string_lossy().into();
    assert!(save_draft(&core, &deps, next.clone(), Some(false), false)
        .await
        .unwrap_err()
        .contains("Stop all"));
    assert!(*core.settings.lock().await == old);
    assert!(!deps.path.exists());
    let running = core.process.running.lock().await.remove("fixture").unwrap();
    running.child.lock().await.kill().await.unwrap();
    running.child.lock().await.wait().await.unwrap();
    save_draft(&core, &deps, next, Some(false), false)
        .await
        .unwrap();
    let meta:ServerMeta=serde_json::from_value(serde_json::json!({"id":"fixture","name":"fixture","core":"vanilla","java":21,"mc_version":"fixture","jar":"missing.jar","min_ram":128,"max_ram":256,"created_at":"fixture","is_proxy":false})).unwrap();
    let result = process::start(
        Arc::new(StderrSink::new()),
        core.ui_visible.clone(),
        &core.process,
        core.system.clone(),
        &old,
        &meta,
        core.players.clone(),
    )
    .await;
    assert!(result.unwrap_err().contains("Settings changed"));
}
