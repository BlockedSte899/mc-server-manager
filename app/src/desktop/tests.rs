use super::*;
use crate::{
    services::{autostart::DesktopAutostart, events::StderrSink, settings::Settings},
    ConfigModel, ConsoleModel, EditorModel, SettingsModel, VelocityModel,
};
use slint::platform::WindowEvent;
use std::cell::Cell;

#[derive(Default)]
struct FakeBackend {
    callbacks: RefCell<Vec<tray_backend::Callback>>,
    drops: Rc<Cell<usize>>,
    fail: Cell<bool>,
}
struct FakeHandle(Rc<Cell<usize>>);
impl tray_backend::Handle for FakeHandle {
    fn shutdown(&self) {
        self.0.set(self.0.get() + 1);
    }
}
impl Backend for FakeBackend {
    fn start(
        &self,
        _: &str,
        callback: tray_backend::Callback,
    ) -> Result<Box<dyn tray_backend::Handle>, String> {
        if self.fail.get() {
            return Err("injected OS failure".into());
        }
        self.callbacks.borrow_mut().push(callback);
        Ok(Box::new(FakeHandle(self.drops.clone())))
    }
}
async fn tick() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(10), move || {
        let _ = tx.send(());
    });
    let _ = rx.await;
}
async fn settle(mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "desktop condition timed out"
        );
        tick().await;
    }
}

#[cfg(target_os = "linux")]
async fn ipc_ui_turn() {
    // FIFO marker after the real IPC callback: explicitly yield to the testing
    // backend's event queue, without relying on the desktop's polling timer.
    let (sent, delivered) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || sent.send(()).unwrap()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), delivered)
        .await
        .expect("IPC UI queue delivery timed out")
        .expect("IPC UI queue marker disappeared");
}

#[cfg(target_os = "linux")]
async fn ipc_show_ack(desktop: &Desktop) -> Result<(), &'static str> {
    let (reply, wait) = tokio::sync::oneshot::channel();
    desktop.ipc_show_handler()(reply).unwrap();
    ipc_ui_turn().await;
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("IPC Show acknowledgement timed out")
        .expect("IPC Show acknowledgement sender disappeared")
}

pub(crate) async fn connect_ready(app: &AppWindow, core: Arc<CoreState>) -> Desktop {
    let backend = Rc::new(FakeBackend::default());
    let desktop = connect_with_backend(app, core, Arc::new(StderrSink), backend.clone());
    app.global::<DesktopModel>().invoke_preferences_changed();
    backend.callbacks.borrow()[0](Event::Ready(true));
    settle(|| app.get_desktop_tray_ready()).await;
    desktop
}

/// Last link of the existing single-backend production chain. The caller
/// retains the returned component/controller until the real quit callback
/// terminates run_event_loop_until_quit, then checks shutdown_phase == 3.
pub(crate) async fn checks() -> (AppWindow, Desktop, Arc<CoreState>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    std::fs::create_dir(&root).unwrap();
    let settings = Settings {
        servers_dir: root.to_string_lossy().into(),
        tray_enabled: true,
        notify_desktop: false,
        ..Default::default()
    };
    struct Capture(Arc<std::sync::atomic::AtomicUsize>);
    impl notify::Backend for Capture {
        fn deliver(&self, m: notify::Message) -> Result<(), String> {
            assert_eq!(m.body, "BrassMC");
            assert!(m.title == "Проверка уведомлений" || m.title == "Test notification");
            self.0.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }
    let delivered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let core = Arc::new(CoreState::with_notifications(
        settings,
        notify::Dispatcher::with_backend(Arc::new(Capture(delivered.clone()))),
    ));
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    let backend = Rc::new(FakeBackend::default());
    let desktop = connect_with_backend(&app, core.clone(), Arc::new(StderrSink), backend.clone());
    let transitions = Rc::new(RefCell::new(Vec::new()));
    app.global::<DesktopModel>()
        .on_presentation_visibility_changed({
            let transitions = transitions.clone();
            move |visible| transitions.borrow_mut().push(visible)
        });
    app.global::<DesktopModel>().invoke_preferences_changed();
    app.global::<SettingsModel>().set_notify_desktop(true);
    app.global::<DesktopModel>().invoke_test_notification();
    tick().await;
    assert_eq!(delivered.load(Ordering::Acquire), 0); // draft cannot bypass master
    assert!(!app.get_desktop_tray_ready());
    let first = backend.callbacks.borrow()[0].clone();
    first(Event::Ready(true));
    settle(|| app.get_desktop_tray_ready()).await;
    app.global::<ConsoleModel>()
        .set_command("preserved console draft".into());
    app.global::<EditorModel>()
        .set_content("preserved editor draft".into());
    app.global::<ConfigModel>().set_raw("motd=preserved".into());
    app.global::<VelocityModel>()
        .set_secret("fixture-draft".into());
    app.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!app.get_desktop_window_visible());
    assert!(!core.ui_visible.load(Ordering::Acquire));
    assert_eq!(*transitions.borrow(), [false]);
    tick().await; // hidden last window must NOT terminate the event loop.
    #[cfg(target_os = "linux")]
    {
        let show = desktop.ipc_show_handler();
        let (cancelled, wait) = tokio::sync::oneshot::channel();
        drop(wait);
        show(cancelled).unwrap();
        ipc_ui_turn().await;
        assert!(
            !app.get_desktop_window_visible(),
            "canceled Show must stay hidden"
        );
        assert!(!core.ui_visible.load(Ordering::Acquire));
        assert_eq!(*transitions.borrow(), [false]);
        assert_eq!(ipc_show_ack(&desktop).await, Ok(()));
    }
    #[cfg(not(target_os = "linux"))]
    first(Event::Show);
    settle(|| app.get_desktop_window_visible()).await;
    assert_eq!(*transitions.borrow(), [false, true]);
    first(Event::Show);
    tick().await;
    assert_eq!(*transitions.borrow(), [false, true], "show is idempotent");
    assert_eq!(
        app.global::<ConsoleModel>().get_command(),
        "preserved console draft"
    );
    assert_eq!(
        app.global::<EditorModel>().get_content(),
        "preserved editor draft"
    );
    assert_eq!(app.global::<ConfigModel>().get_raw(), "motd=preserved");
    assert_eq!(app.global::<VelocityModel>().get_secret(), "fixture-draft");
    app.global::<SettingsModel>().set_tray_enabled(false); // unsaved draft
    app.global::<DesktopModel>().invoke_preferences_changed();
    assert!(app.get_desktop_tray_enabled());
    assert_eq!(backend.callbacks.borrow().len(), 1);
    app.window().dispatch_event(WindowEvent::CloseRequested);
    first(Event::Ready(false));
    settle(|| app.get_desktop_window_visible()).await;
    assert_eq!(*transitions.borrow(), [false, true, false, true]);
    assert!(!app.get_desktop_tray_ready());
    first(Event::Ready(true));
    settle(|| app.get_desktop_tray_ready()).await;
    app.window().dispatch_event(WindowEvent::CloseRequested);
    let mut draft = core.settings.lock().await.clone();
    draft.tray_enabled = false;
    let auto = Arc::new(DesktopAutostart {
        config_root: temp.path().join("xdg"),
        executable: temp.path().join("unused"),
    });
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto.clone(),
        draft,
        None,
        false,
    )
    .await
    .unwrap();
    app.global::<DesktopModel>().invoke_preferences_changed();
    assert!(app.get_desktop_window_visible());
    assert!(!app.get_desktop_tray_enabled());
    assert_eq!(backend.drops.get(), 1);
    first(Event::Ready(true));
    first(Event::Quit);
    tick().await;
    assert!(!app.get_desktop_quitting());
    assert!(!app.get_desktop_tray_ready());
    let mut draft = core.settings.lock().await.clone();
    draft.tray_enabled = true;
    draft.lang = "ru".into();
    draft.notify_desktop = true;
    draft.notify_on_start = false;
    draft.notify_on_stop = false;
    draft.notify_on_crash = false;
    draft.notify_on_backup = false;
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto.clone(),
        draft,
        None,
        false,
    )
    .await
    .unwrap();
    backend.fail.set(true);
    app.global::<DesktopModel>().invoke_preferences_changed();
    app.global::<SettingsModel>().set_notify_desktop(false);
    app.global::<crate::Nav>()
        .set_current_screen("settings".into());
    let settings = app.global::<SettingsModel>();
    settings.set_show_general(false);
    settings.set_show_servers(false);
    settings.set_show_java(false);
    settings.set_show_interface(false);
    settings.set_show_notifications(true);
    let button = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "SettingsScreen::test-notification",
    )
    .next()
    .unwrap();
    button
        .single_click(slint::platform::PointerEventButton::Left)
        .await;
    settle(|| delivered.load(Ordering::Acquire) == 1).await; // test uses committed master only
    assert_eq!(app.get_desktop_tray_status(), "unavailable");
    assert!(!app.get_desktop_tray_ready());
    assert!(app.get_desktop_window_visible());
    // Disable and enable to create a new backend generation after failure.
    let mut draft = core.settings.lock().await.clone();
    draft.tray_enabled = false;
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto.clone(),
        draft,
        None,
        false,
    )
    .await
    .unwrap();
    app.global::<DesktopModel>().invoke_preferences_changed();
    let mut draft = core.settings.lock().await.clone();
    draft.tray_enabled = true;
    app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        auto,
        draft,
        None,
        false,
    )
    .await
    .unwrap();
    backend.fail.set(false);
    app.global::<DesktopModel>().invoke_preferences_changed();
    first(Event::Ready(true));
    first(Event::Show);
    tick().await;
    assert!(!app.get_desktop_tray_ready());
    // Close with pending/not-ready registration is a real graceful quit.
    // A genuine owned blocking job keeps shutdown responsive and observable.
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ownership = core.jobs.register(cancel.clone()).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let worker = tokio::task::spawn_blocking(move || {
        let _ownership = ownership;
        let _ = wait.recv();
    });
    app.window().dispatch_event(WindowEvent::CloseRequested);
    app.global::<DesktopModel>().invoke_quit();
    assert!(app.get_desktop_quitting());
    assert!(cancel.load(Ordering::Acquire));
    settle(|| core.shutdown_phase.load(Ordering::Acquire) == 2).await;
    assert!(!core.jobs.is_empty());
    assert!(!core.begin_quit());
    first(Event::Ready(true));
    first(Event::Show);
    tick().await;
    assert!(!app.get_desktop_tray_ready());
    #[cfg(target_os = "linux")]
    {
        assert_eq!(ipc_show_ack(&desktop).await, Err("shutting_down"));
        assert!(app.get_desktop_quitting());
        assert_eq!(core.shutdown_phase.load(Ordering::Acquire), 2);
    }
    // Marker is set by the caller before cleanup completes and the real
    // quit_event_loop fires; no injected exit handler is used.
    release.send(()).unwrap();
    drop(worker);
    eprintln!("stage6 production desktop controller: checks completed");
    (app, desktop, core)
}
