//! Production bridge + real input dispatch, no callback reimplementation.
use super::*;
use crate::services::{settings::Settings, utils::RingBuffer};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Instant};

#[path = "acceptance.rs"]
mod acceptance;
#[path = "dashboard_tests.rs"]
mod dashboard;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../.opencode/tmp")
            .join(format!("stage3-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let java = root.join("fake-java");
        fs::write(&java, "#!/usr/bin/env sh\nprintf 'initial live\\n'\nwhile IFS= read -r line; do\n printf 'echo:%s\\n' \"$line\"\n if [ \"$line\" = stop ]; then exit 0; fi\ndone\n").unwrap();
        fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
        for id in ["alpha", "beta"] {
            let dir = root.join(id);
            fs::create_dir_all(dir.join("logs")).unwrap();
            fs::write(dir.join("server.jar"), "fixture, not Java").unwrap();
            fs::write(dir.join("server.json"), serde_json::to_vec(&serde_json::json!({
                "id": id, "name": id, "java": 21, "core": "vanilla", "mc_version": "fixture",
                "jar": "server.jar", "min_ram": 32, "max_ram": 64, "created_at": "2026-10-31T00:00:00Z",
                "is_proxy": false, "java_path": java, "auto_start_on_boot": false,
                "auto_restart_on_crash": false, "auto_backup_days": 0, "auto_backup_keep": 0, "schedule": []
            })).unwrap()).unwrap();
        }
        fs::write(
            root.join("alpha/logs/latest.log"),
            (0..650).map(|i| format!("line {i}\n")).collect::<String>(),
        )
        .unwrap();
        fs::write(
            root.join("beta/logs/latest.log"),
            "\x1b[31mПривет 🌍<--[HERE]\x1b[0m\nplayers online: noisy\n",
        )
        .unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn production_bridge_headless_server_console_logs() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _entered = rt.enter();
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let shutdown = std::rc::Rc::new(std::cell::RefCell::new(None));
    slint::spawn_local({
        let completed = completed.clone();
        let shutdown = shutdown.clone();
        async move {
            let lifetime = checks().await;
            *shutdown.borrow_mut() = Some(lifetime.2.clone());
            completed.set(true);
            let _lifetime = lifetime;
            std::future::pending::<()>().await;
        }
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(
        completed.get(),
        "event loop exited before all production Console/Logs/Settings checks finished"
    );
    assert_eq!(
        shutdown
            .borrow()
            .as_ref()
            .unwrap()
            .shutdown_phase
            .load(std::sync::atomic::Ordering::Acquire),
        3
    );
}

fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn button(app: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, label)
        .next()
        .unwrap_or_else(|| panic!("missing {label}"))
}
fn click_now(app: &AppWindow, element: ElementHandle) {
    // Same element-relative dispatch as single_click, without advancing mock
    // time (which cannot be mixed with the system-time integration backend).
    let origin = element.absolute_position();
    let size = element.size();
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
fn key(app: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn control(app: &AppWindow, text: impl Into<SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
fn type_command(app: &AppWindow, text: &str) {
    click_now(app, element(app, "Console::command"));
    control(app, "a");
    key(app, Key::Backspace);
    for ch in text.chars() {
        key(app, ch.to_string());
    }
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(message: &str, predicate: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(Instant::now() < deadline, "timeout: {message}");
        turn().await;
    }
}
fn lines(app: &AppWindow) -> Vec<String> {
    app.global::<ConsoleModel>()
        .get_lines()
        .iter()
        .map(|l| l.to_string())
        .collect()
}

async fn checks() -> (AppWindow, crate::desktop::Desktop, Arc<CoreState>) {
    let fixture = Fixture::new();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: fixture.0.to_string_lossy().into_owned(),
        notify_desktop: false,
        notify_on_start: false,
        notify_on_crash: false,
        ..Settings::default()
    }));
    let ring = Arc::new(Mutex::new(RingBuffer::new(8000)));
    {
        let mut r = ring.lock().unwrap();
        for i in 0..200 {
            r.push(format!("snapshot {i}"));
        }
    }
    core.process
        .consoles
        .lock()
        .unwrap()
        .insert("alpha".into(), ring.clone());
    let app = AppWindow::new().unwrap();
    let (sink, bridge) = crate::bridge::connect(&app, core.clone());
    app.show().unwrap();
    until("initial cards", || app.get_server_count() == 2).await;
    // Real card click opens production ServerScreen and asynchronous tail.
    button(&app, "Open server alpha")
        .single_click(PointerEventButton::Left)
        .await;
    until("tail booted", || app.get_console_booted()).await;
    assert_eq!(app.get_selected_server(), "alpha");
    assert_eq!(app.get_console_total(), 200);
    assert_eq!(
        element(&app, "AppWindow::probe-console-visible")
            .accessible_label()
            .as_deref(),
        Some("200")
    );

    // Real keyboard editing, Tab, Control arrows, Escape and suggestion click.
    type_command(&app, "ti");
    assert!(app.get_console_hints());
    control(&app, Key::DownArrow);
    assert_eq!(app.global::<ConsoleModel>().get_suggestion_index(), 1);
    control(&app, Key::UpArrow);
    assert_eq!(app.global::<ConsoleModel>().get_suggestion_index(), 0);
    key(&app, Key::Tab);
    assert_eq!(app.get_console_input(), "time set ");
    assert!(!app.get_console_hints());
    // Regression (stage-3 MCP defect): the model-side text swap must carry the
    // caret along, otherwise the next key press lands mid-command and the
    // input corrupts to "tizme set z".
    key(&app, "z");
    assert_eq!(app.get_console_input(), "time set z");
    type_command(&app, "sa");
    key(&app, Key::Escape);
    assert!(!app.get_console_hints());
    type_command(&app, "sa");
    button(&app, "Suggest say")
        .single_click(PointerEventButton::Left)
        .await;
    assert_eq!(app.get_console_input(), "say ");
    // Click-accept realigns the caret too.
    key(&app, "z");
    assert_eq!(app.get_console_input(), "say z");

    // Search uses the real LineEdit and does not throw away the underlying tail.
    click_now(&app, button(&app, "Search console"));
    key(&app, "SNAPSHOT 199");
    until("search edit", || app.get_console_visible() == 1).await;
    assert_eq!(app.get_console_total(), 200);
    control(&app, "a");
    key(&app, Key::Backspace);
    until("clear search", || app.get_console_visible() == 200).await;

    // Wheel disables autoscroll without holding publication; only the explicit
    // Follow button reenables it. Merely reaching bottom must not toggle it.
    until("coalesced native console projection", || {
        app.global::<ConsoleModel>().get_display_count() == 200
    })
    .await;
    element(&app, "Console::output").scroll(0., 160.);
    turn().await;
    assert!(!app.get_console_following());
    button(&app, "Follow console")
        .single_click(PointerEventButton::Left)
        .await;
    assert!(app.get_console_following());
    element(&app, "Console::output").scroll(0., 160.);
    turn().await;
    element(&app, "Console::output").scroll(0., -100000.);
    turn().await;
    assert!(!app.get_console_following());
    assert!(!app.global::<ConsoleModel>().get_selection_held());

    // Real connected source -> ChannelSink -> ConsoleState -> projection with
    // output focus (no CtrlA) and Follow both ON/OFF. The original native page
    // is immutable, but a new DISPLAY page must receive the current record.
    let output = element(&app, "Console::output");
    let top = output.absolute_position().y;
    let native = ElementHandle::find_by_element_id(&app, "ConsolePageView::input")
        .find(|p| {
            p.absolute_position().y < top + output.size().height
                && p.absolute_position().y + p.size().height > top
        })
        .unwrap();
    let original = native.accessible_value().unwrap();
    let position = slint::LogicalPosition::new(
        output.absolute_position().x + 14.,
        native.absolute_position().y.max(top + 8.) + 10.,
    );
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
    for (i, following) in [(0, false), (1, true)] {
        // Explicit Follow ON releases the prior pin; focus the existing visible
        // page again if needed before delivering the connected event.
        app.global::<ConsoleModel>().set_following(following);
        let record = format!("focused real source {i} Ω");
        let sequence = ring.lock().unwrap().push(record.clone());
        sink.console_record("alpha", sequence, record.clone());
        until("focused connected source publication", || {
            app.global::<ConsoleModel>()
                .get_display_text()
                .ends_with(&record)
        })
        .await;
        assert!(app
            .global::<ConsoleModel>()
            .get_pages()
            .iter()
            .any(|p| p.text.ends_with(&record)));
        if !following {
            assert_eq!(native.accessible_value().unwrap(), original);
        }
    }

    // Hold the source buffer while queuing A→B→A and Clear. This exercises the
    // real worker, generations and Clear FIFO without timing guesses/sleeps.
    {
        let _held = ring.lock().unwrap();
        app.global::<ServersModel>()
            .invoke_open_server("alpha".into());
        app.global::<ServersModel>()
            .invoke_open_server("beta".into());
        app.global::<ServersModel>()
            .invoke_open_server("alpha".into());
        click_now(&app, element(&app, "Console::clear"));
        assert!(app.get_console_loading());
        assert_eq!(app.get_console_total(), 0);
    }
    until("clear after queued tails", || app.get_console_booted()).await;
    assert_eq!(app.get_selected_server(), "alpha");
    assert_eq!(app.get_console_total(), 0);
    assert!(process::console_tail(&core.process, "alpha")
        .await
        .is_empty());
    assert_eq!(
        fs::read_to_string(fixture.0.join("alpha/logs/latest.log"))
            .unwrap()
            .lines()
            .count(),
        650
    );

    // Production live sequence path; same text twice must remain twice.
    {
        let mut r = ring.lock().unwrap();
        for _ in 0..2 {
            let n = r.push("\x1b[31mduplicate\x1b[0m".into());
            sink.console_record("alpha", n, "\x1b[31mduplicate\x1b[0m".into());
        }
    }
    sink.console_line("beta", "wrong server".into());
    until("live batch", || app.get_console_total() == 2).await;
    assert_eq!(lines(&app), ["duplicate", "duplicate"]);
    sink.status("alpha", "running", None);
    sink.status("alpha", "stopped", None);
    sink.status("alpha", "stopped", None);
    until("stopped marker", || app.get_console_total() == 3).await;
    assert_eq!(lines(&app)[2], "=== Server stopped ===");

    // Stopped send reports errors, preserves input, does not add failed history.
    type_command(&app, "failed");
    let toast_before = app.get_toast_count();
    key(&app, Key::Return);
    until("send error toast", || app.get_toast_count() > toast_before).await;
    assert_eq!(app.get_console_input(), "failed");
    key(&app, Key::UpArrow);
    assert_eq!(app.get_console_input(), "failed");

    // Start uses actual process service, a local shell fixture (no Java/network).
    button(&app, "Start")
        .single_click(PointerEventButton::Left)
        .await;
    until("fake child running", || {
        app.get_selected_status() == "running" && lines(&app).iter().any(|l| l == "initial live")
    })
    .await;
    // Full existing metrics payload feeds the selected console, not fabricated
    // card MiB values. Only bars clamp; raw multi-core CPU/RSS remain honest.
    sink.metrics(crate::services::server::metrics::ServerMetrics {
        id: "alpha".into(),
        cpu_percent: Some(240.),
        mem_bytes: Some(5u64 << 30),
        system_cpu_percent: 4.8,
        system_mem_used: 7u64 << 30,
        system_mem_total: 16u64 << 30,
    });
    until("real selected console metrics", || {
        app.global::<crate::ConsoleStats>().get_server_cpu() == "240.0%"
    })
    .await;
    let stats = app.global::<crate::ConsoleStats>();
    assert_eq!(stats.get_server_ram(), "5.0 GiB");
    assert_eq!(stats.get_system_ram(), "7.0 GiB / 16.0 GiB");
    assert_eq!(stats.get_server_cpu_percent(), 100.);
    assert_eq!(stats.get_server_ram_percent(), 100.);
    assert_ne!(stats.get_uptime(), "—");
    type_command(&app, " /say hello ");
    key(&app, Key::Return);
    until("send via Enter", || {
        lines(&app).iter().any(|l| l == "echo:say hello") && app.get_console_input().is_empty()
    })
    .await;
    type_command(&app, "draft");
    key(&app, Key::UpArrow);
    assert_eq!(app.get_console_input(), "/say hello");
    key(&app, Key::DownArrow);
    assert_eq!(app.get_console_input(), "draft");
    type_command(&app, "say button");
    button(&app, "Send")
        .single_click(PointerEventButton::Left)
        .await;
    until("send button", || {
        lines(&app).iter().any(|l| l == "echo:say button") && app.get_console_input().is_empty()
    })
    .await;

    // Deliberately suspend send on process lock, then edit input. Success must
    // not clear the new revision, even if it is on the same server.
    let held = core.process.running.lock().await;
    type_command(&app, "say pending");
    key(&app, Key::Return);
    type_command(&app, "new draft");
    drop(held);
    until("pending send", || {
        lines(&app).iter().any(|l| l == "echo:say pending")
            && bridge.server_view().data.lock().unwrap().sending.is_empty()
    })
    .await;
    assert_eq!(app.get_console_input(), "new draft");
    let held = core.process.running.lock().await;
    type_command(&app, "say switch");
    key(&app, Key::Return);
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    type_command(&app, "beta draft");
    assert!(
        app.global::<ConsoleModel>().get_display_text().is_empty(),
        "production target switch synchronously invalidates old selected snapshot"
    );
    drop(held);
    until("beta snapshot", || app.get_console_booted()).await;
    // A real completion barrier, not a delay or an immediately true input check.
    until("alpha send completed", || {
        bridge.server_view().data.lock().unwrap().sending.is_empty()
    })
    .await;
    assert_eq!(app.get_console_input(), "beta draft");
    assert_eq!(app.get_console_total(), 0);
    assert_eq!(
        app.global::<crate::ConsoleStats>().get_server_ram(),
        "—",
        "A metrics never appear on stopped B"
    );
    assert_eq!(app.global::<crate::ConsoleStats>().get_uptime(), "—");

    // Block the original disk request on the settings mutex, switch servers,
    // request again, and prove the old result cannot populate the new view.
    let settings_held = core.settings.lock().await;
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    click_now(&app, button(&app, "Logs"));
    assert!(bridge.server_view().data.lock().unwrap().logs_inflight);
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    click_now(&app, button(&app, "Logs"));
    for _ in 0..3 {
        app.global::<LogsModel>().invoke_refresh();
    }
    assert!(bridge.server_view().data.lock().unwrap().logs_pending);
    assert_eq!(app.get_logs_count(), 0);
    assert!(app.get_logs_loading());
    drop(settings_held);
    until("coalesced stale log read", || {
        !app.get_logs_loading() && app.get_logs_count() == 1
    })
    .await;
    assert_eq!(app.get_selected_server(), "beta");
    assert_eq!(app.get_logs_total(), "2");
    assert!(app.global::<LogsModel>().get_path().contains("beta"));
    button(&app, "Console")
        .single_click(PointerEventButton::Left)
        .await;

    // Logs cleanup and native clipboard (paste back through actual keyboard).
    button(&app, "Logs")
        .single_click(PointerEventButton::Left)
        .await;
    until("beta logs", || {
        !app.get_logs_loading() && app.get_logs_count() == 1
    })
    .await;
    assert_eq!(app.get_logs_total(), "2");
    assert!(!app.get_logs_truncated());
    button(&app, "Copy logs")
        .single_click(PointerEventButton::Left)
        .await;
    button(&app, "Console")
        .single_click(PointerEventButton::Left)
        .await;
    type_command(&app, "");
    control(&app, "v");
    assert_eq!(app.get_console_input(), "Привет 🌍");

    // Log read errors stay in-tab, do not produce polling toasts.
    fs::write(fixture.0.join("beta/logs/latest.log"), [0xff]).unwrap();
    button(&app, "Logs")
        .single_click(PointerEventButton::Left)
        .await;
    let toast_before = app.get_toast_count();
    until("log error", || {
        !app.get_logs_loading() && !app.get_logs_error().is_empty()
    })
    .await;
    assert_eq!(app.get_logs_count(), 0);
    assert_eq!(app.get_toast_count(), toast_before);
    assert_eq!(button(&app, "Copy logs").accessible_enabled(), Some(false));
    fs::write(fixture.0.join("beta/logs/latest.log"), "recovered\n").unwrap();
    button(&app, "Refresh logs")
        .single_click(PointerEventButton::Left)
        .await;
    until("manual stopped refresh", || {
        !app.get_logs_loading() && app.get_logs_error().is_empty()
    })
    .await;
    assert_eq!(app.get_logs_count(), 1);

    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    button(&app, "Logs")
        .single_click(PointerEventButton::Left)
        .await;
    until("alpha log tail", || {
        !app.get_logs_loading() && app.get_logs_count() == 600
    })
    .await;
    assert_eq!(app.get_logs_total(), "650");
    assert!(app.get_logs_truncated());
    assert!(poll_allowed(&app, &core));
    let _desktop = crate::desktop::tests::connect_ready(&app, core.clone()).await;
    let console_before = lines(&app);
    let console = app.global::<ConsoleModel>();
    let command_before = console.get_command();
    console.set_command("unsent hidden-window fixture".into());
    console.set_following(false);
    console.set_selection_held(true);
    let retained_console_pages = console.get_pages();
    // Hold a completed read across native hide/show. The same server/selection
    // must not accept an old visibility generation on restoration.
    let (read_ready, read_wait) = tokio::sync::oneshot::channel();
    let (read_release, read_resume) = tokio::sync::oneshot::channel();
    fs::write(
        fixture.0.join("alpha/logs/latest.log"),
        "retired-generation\n",
    )
    .unwrap();
    bridge.server_view().data.lock().unwrap().logs_read_gate = Some(LogsReadGate {
        ready: read_ready,
        release: read_resume,
    });
    app.global::<LogsModel>().invoke_refresh();
    tokio::time::timeout(Duration::from_secs(5), read_wait)
        .await
        .unwrap()
        .unwrap();
    app.global::<crate::DesktopModel>().invoke_request_close();
    assert!(!app.get_desktop_window_visible());
    assert!(!poll_allowed(&app, &core));
    assert_eq!(console.get_pages(), retained_console_pages);
    assert!(
        console.get_selection_held(),
        "native selection is not disposable"
    );
    bridge.server_view().event(
        &app,
        &SinkEvent::ConsoleRecord {
            id: "alpha".into(),
            sequence: crate::services::utils::ringbuffer::next_sequence(),
            line: "synthetic-hidden-live".into(),
        },
    );
    bridge.server_view().flush(&app);
    assert_eq!(lines(&app), console_before, "hidden view is not rebuilt");
    fs::write(
        fixture.0.join("alpha/logs/latest.log"),
        "fresh-visible-generation\n",
    )
    .unwrap();
    // Stop the replacement read before publication so the rejected old reply
    // cannot be masked by a later, successful fresh refresh.
    let (fresh_ready, fresh_wait) = tokio::sync::oneshot::channel();
    let (fresh_release, fresh_resume) = tokio::sync::oneshot::channel();
    bridge.server_view().data.lock().unwrap().logs_read_gate = Some(LogsReadGate {
        ready: fresh_ready,
        release: fresh_resume,
    });
    app.global::<crate::DesktopModel>().invoke_show();
    assert_eq!(console.get_command(), "unsent hidden-window fixture");
    assert!(console.get_selection_held());
    console.set_selection_held(false);
    console.set_following(true);
    console.set_command(command_before);
    assert!(lines(&app).iter().any(|l| l == "synthetic-hidden-live"));
    read_release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), fresh_wait)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        app.get_logs_total(),
        "650",
        "stale reply must not replace cached metadata"
    );
    fresh_release.send(()).unwrap();
    until("fresh restored log view", || {
        !app.get_logs_loading() && app.get_logs_total() == "1"
    })
    .await;
    assert_eq!(
        app.global::<LogsModel>().get_lines().row_data(0).unwrap(),
        "fresh-visible-generation"
    );
    // Restore the fixture for the remaining independent viewer scenarios.
    fs::write(
        fixture.0.join("alpha/logs/latest.log"),
        (0..650).map(|i| format!("line {i}\n")).collect::<String>(),
    )
    .unwrap();
    app.global::<LogsModel>().invoke_refresh();
    until("restored large log fixture", || {
        !app.get_logs_loading() && app.get_logs_count() == 600
    })
    .await;
    until("shared log pages", || {
        app.global::<LogsModel>().get_display_count() == 600
    })
    .await;
    element(&app, "SelectableConsole::scroll").scroll(0., 180.);
    turn().await;
    assert!(!app.get_logs_following());
    button(&app, "Follow logs")
        .single_click(PointerEventButton::Left)
        .await;
    assert!(app.get_logs_following());
    let long_line = "🦀長いстрока".repeat(1200);
    fs::write(
        fixture.0.join("alpha/logs/latest.log"),
        format!("{long_line}\nshort\n"),
    )
    .unwrap();
    button(&app, "Refresh logs")
        .single_click(PointerEventButton::Left)
        .await;
    until("long Unicode refresh", || {
        !app.get_logs_loading() && app.get_logs_count() == 2
    })
    .await;
    assert_eq!(
        app.global::<LogsModel>().get_lines().row_data(0).unwrap(),
        long_line
    );
    app.window().set_size(slint::LogicalSize::new(960., 640.));
    turn().await;
    assert!(app.get_logs_following());

    // Restart is confirmation-only; cancel never restarts the child.
    button(&app, "Restart")
        .single_click(PointerEventButton::Left)
        .await;
    assert_eq!(
        element(&app, "ServerScreen::probe-confirm-dialog")
            .accessible_label()
            .as_deref(),
        Some("restart")
    );
    button(&app, "Cancel")
        .single_click(PointerEventButton::Left)
        .await;
    button(&app, "Stop")
        .single_click(PointerEventButton::Left)
        .await;
    until("fake child stopped", || {
        app.get_selected_status() == "stopped"
    })
    .await;
    assert!(!poll_allowed(&app, &core));
    // Scoped console delivery is independent of running status, but queued
    // obsolete/wrong-id records cannot repaint the selected server.
    let id = app.get_selected_server().to_string();
    let scope =
        crate::services::events::ConsoleScope::new(&id, fixture.0.join(&id), Instant::now());
    bridge.server_view().event(
        &app,
        &SinkEvent::ConsoleScoped {
            id: id.clone(),
            sequence: crate::services::utils::ringbuffer::next_sequence(),
            line: "late-scoped-diagnostic".into(),
            scope: scope.clone(),
        },
    );
    bridge.server_view().flush(&app);
    assert!(lines(&app).iter().any(|l| l == "late-scoped-diagnostic"));
    let before = lines(&app);
    scope.invalidate();
    for scope in [
        scope,
        crate::services::events::ConsoleScope::new("wrong-id", fixture.0.clone(), Instant::now()),
    ] {
        bridge.server_view().event(
            &app,
            &SinkEvent::ConsoleScoped {
                id: id.clone(),
                sequence: crate::services::utils::ringbuffer::next_sequence(),
                line: "obsolete-scoped-diagnostic".into(),
                scope,
            },
        );
    }
    bridge.server_view().flush(&app);
    assert_eq!(lines(&app), before);
    button(&app, "Back to Servers")
        .single_click(PointerEventButton::Left)
        .await;
    assert_eq!(app.get_current_screen(), "servers");
    assert!(!app.get_console_loading());
    assert!(!poll_allowed(&app, &core));
    assert!(core.process.running.lock().await.is_empty());
    assert_eq!(app.global::<crate::ConsoleStats>().get_server_cpu(), "—");
    assert_eq!(app.global::<crate::ConsoleStats>().get_uptime(), "—");
    // Real Settings root transaction + same-ID metadata refresh, not only a
    // fabricated cache stamp. Both roots/children belong to this temp fixture.
    until("console stats old admission released", || {
        !core.process.has_operations()
    })
    .await;
    let other = Fixture::new();
    let meta_path = other.0.join("alpha/server.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
    meta["name"] = "Root B alpha".into();
    meta["max_ram"] = 512.into();
    fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    let mut settings = core.settings.lock().await.clone();
    settings.servers_dir = other.0.to_string_lossy().into();
    // refresh_logs deliberately rejects requests from the Servers route. Reopen
    // the old-root target before installing the completion barrier; otherwise
    // no read is admitted and read_ready_rx would wait forever.
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    until("old-root target reopened for stale Logs read", || {
        app.get_console_booted()
    })
    .await;
    // Hold a REAL completed old-root file read before its UI delivery, commit
    // the actual Settings transaction, then release it. Same selected server ID
    // must not let the old path/tail/copied data through the directory epoch.
    let (read_ready_tx, read_ready_rx) = tokio::sync::oneshot::channel();
    let (read_release_tx, read_release_rx) = tokio::sync::oneshot::channel();
    bridge.server_view().data.lock().unwrap().logs_read_gate = Some(LogsReadGate {
        ready: read_ready_tx,
        release: read_release_rx,
    });
    app.global::<LogsModel>().invoke_refresh();
    tokio::time::timeout(Duration::from_secs(5), read_ready_rx)
        .await
        .expect("old-root Logs read must be admitted before the root change")
        .unwrap();
    crate::app_core::save_settings(
        &core,
        fixture.0.join("stats-settings.json"),
        Arc::new(crate::services::autostart::DesktopAutostart {
            config_root: fixture.0.join("stats-xdg"),
            executable: fixture.0.join("unused-app"),
        }),
        settings,
        None,
        false,
    )
    .await
    .unwrap();
    read_release_tx.send(()).unwrap();
    until("old root logs completion discarded", || {
        !bridge.server_view().data.lock().unwrap().logs_inflight
    })
    .await;
    assert!(app.global::<LogsModel>().get_lines().row_count() == 0);
    assert!(app.global::<LogsModel>().get_pages().row_count() == 0);
    assert!(app.global::<LogsModel>().get_path().is_empty());
    assert!(app.global::<LogsModel>().get_source_server().is_empty());
    sink.metrics(crate::services::server::metrics::ServerMetrics {
        id: "alpha".into(),
        cpu_percent: Some(999.),
        mem_bytes: Some(99u64 << 30),
        system_cpu_percent: 99.,
        system_mem_used: 99u64 << 30,
        system_mem_total: 100u64 << 30,
    });
    until("console stats new-root metadata refresh", || {
        app.global::<ServersModel>()
            .get_items()
            .iter()
            .any(|r| r.name == "Root B alpha")
    })
    .await;
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>().invoke_select_tab("logs".into());
    until("same ID new root logs", || {
        !app.get_logs_loading()
            && app
                .global::<LogsModel>()
                .get_path()
                .starts_with(other.0.to_string_lossy().as_ref())
    })
    .await;
    app.global::<ServerView>()
        .invoke_select_tab("console".into());
    assert_eq!(app.global::<crate::ConsoleStats>().get_limit(), "512 MiB");
    assert_eq!(app.global::<crate::ConsoleStats>().get_server_cpu(), "—");
    assert_eq!(app.global::<crate::ConsoleStats>().get_system_ram(), "—");
    assert!(app.global::<ConsoleModel>().get_display_text().is_empty());
    app.global::<ServersModel>().invoke_start("alpha".into());
    until("console stats new-root owned child", || {
        app.get_selected_status() == "running" && lines(&app).iter().any(|l| l == "initial live")
    })
    .await;
    sink.metrics(crate::services::server::metrics::ServerMetrics {
        id: "alpha".into(),
        cpu_percent: Some(12.),
        mem_bytes: Some(8u64 << 20),
        system_cpu_percent: 2.,
        system_mem_used: 2u64 << 30,
        system_mem_total: 16u64 << 30,
    });
    until("console stats current-root reading", || {
        app.global::<crate::ConsoleStats>().get_server_cpu() == "12.0%"
    })
    .await;
    assert_eq!(
        app.global::<crate::ConsoleStats>().get_server_ram(),
        "8 MiB"
    );
    assert_eq!(app.global::<crate::ConsoleStats>().get_limit(), "512 MiB");
    app.global::<ServersModel>().invoke_stop("alpha".into());
    until("console stats new-root stopped", || {
        app.get_selected_status() == "stopped"
    })
    .await;
    assert_eq!(app.global::<crate::ConsoleStats>().get_server_ram(), "—");
    app.global::<ServerView>().invoke_back();
    assert!(core.process.running.lock().await.is_empty());
    // The testing backend can be initialized only once per process. Settings
    // uses a second isolated window on the same production event loop.
    #[cfg(target_os = "linux")]
    crate::core_change_view::tests::checks().await;
    dashboard::checks().await;
    crate::settings_view::tests::checks().await;
    crate::launch_view::tests::checks().await;
    crate::files_view::tests::checks().await;
    crate::worlds_view::tests::checks().await;
    #[cfg(target_os = "linux")]
    crate::backups_view::tests::production_full_backups_own_confirmations_reservations_and_dashboard_replacement().await;
    #[cfg(target_os = "linux")]
    crate::backups_view::tests::applied_cleanup_warning_survives_dashboard_and_reopening_console()
        .await;
    crate::mods_view::tests::checks().await;
    crate::details_view::tests::checks().await;
    crate::details_view::tests::card_settings_routes_use_fresh_identity_and_guard_restore_dirty_and_stale_open().await;
    crate::details_view::tests::committed_icon_dimensions_apply_to_both_routes_previews_and_cards_with_no_rewrite().await;
    crate::provision_view::tests::checks().await;
    #[cfg(target_os = "linux")]
    crate::display_name_view::checks().await;
    crate::provision_view::tests::wizard_picker_uses_current_intent_and_restores_draft_without_provisioning().await;
    acceptance::checks().await;
    hidden_stopped_console_stats_checks().await;
    crate::bridge::card_stats_publication_checks();
    app.hide().unwrap();
    crate::desktop::tests::checks().await
}

/// Synthetic lifecycle only: no child, sampler, scheduler, notification delivery,
/// network or user metadata. Check immediately after Show, before yielding to
/// any asynchronous inventory delivery that could otherwise mask this defect.
async fn hidden_stopped_console_stats_checks() {
    let fixture = tempfile::tempdir().unwrap();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: fixture.path().to_string_lossy().into_owned(),
        tray_enabled: true,
        notify_desktop: false,
        ..Settings::default()
    }));
    let app = AppWindow::new().unwrap();
    let initial_items = app.global::<ServersModel>().get_items();
    let (sink, bridge) = crate::bridge::connect_with_settings(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: fixture.path().join("unused-settings.json"),
            autostart: Arc::new(crate::services::autostart::DesktopAutostart {
                config_root: fixture.path().join("unused-xdg"),
                executable: fixture.path().join("unused-executable"),
            }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            pick_folder: Arc::new(|_| Box::pin(async { None })),
        },
    );
    bridge.stop_card_timer();
    app.show().unwrap();
    until("synthetic stats initial empty inventory delivered", || {
        app.global::<ServersModel>().get_items() != initial_items
    })
    .await;
    let _desktop = crate::desktop::tests::connect_ready(&app, core.clone()).await;

    for exit in [false, true] {
        app.global::<ServersModel>()
            .set_items(ModelRc::new(VecModel::from(vec![crate::ServerItem {
                id: "synthetic".into(),
                name: "Synthetic".into(),
                core: "vanilla".into(),
                status: "running".into(),
                players_online: 3,
                mem_max_mib: 2048,
                ..Default::default()
            }])));
        app.global::<ServersModel>()
            .invoke_open_server("synthetic".into());
        until("synthetic console snapshot ready", || {
            app.get_console_booted()
        })
        .await;
        let console = app.global::<ConsoleModel>();
        let session = || {
            let data = bridge.server_view().data.lock().unwrap();
            (
                data.selection,
                data.console.generation,
                data.console.server.clone(),
            )
        };
        let original_session = session();
        sink.console_line("synthetic", "preserved query fixture record".into());
        sink.console_line("synthetic", "unrelated fixture record".into());
        until("synthetic search source records delivered", || {
            app.get_console_total() == 2
        })
        .await;
        // The production accessibility action writes the two-way-bound text,
        // then emits edited -> search(text), without stealing native focus.
        // Calling search alone does NOT set ConsoleModel.query; the former
        // fixture never established the UI state it later claimed was lost.
        element(&app, "Console::search").set_accessible_value("preserved query");
        until("synthetic real search edit filtered records", || {
            app.get_console_visible() == 1
        })
        .await;
        console.set_command("preserved unsent command".into());
        // Let binding notifications from the actual input action and initial
        // selection settle BEFORE establishing the hide/restore baseline.
        turn().await;
        assert_eq!(console.get_query(), "preserved query");
        assert_eq!(
            bridge.server_view().data.lock().unwrap().console.query,
            "preserved query"
        );
        assert_eq!(
            lines(&app),
            vec!["preserved query fixture record".to_string()]
        );
        assert_eq!(console.get_command(), "preserved unsent command");
        assert_eq!(session(), original_session);
        console.set_following(false);
        console.set_selection_held(true);
        app.global::<crate::EditorModel>()
            .set_content("preserved unsaved editor".into());
        let pages = console.get_pages();
        let stats = app.global::<crate::ConsoleStats>();
        // Known presentation precondition, deliberately without creating a
        // tracked OS process or relying on a real metrics sampling deadline.
        stats.set_uptime("00:10:00".into());
        stats.set_players("3".into());
        stats.set_server_ram("512 MiB".into());
        stats.set_system_ram("2.0 GiB / 8.0 GiB".into());
        stats.set_server_cpu("25.0%".into());
        stats.set_system_cpu("50.0%".into());
        stats.set_server_ram_percent(25.);
        stats.set_system_ram_percent(25.);
        stats.set_server_cpu_percent(25.);
        stats.set_system_cpu_percent(50.);
        assert_eq!(stats.get_limit(), "2.0 GiB");

        app.global::<crate::DesktopModel>().invoke_request_close();
        assert!(!core.ui_visible.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(console.get_query(), "preserved query");
        assert_eq!(session(), original_session);
        if exit {
            sink.exit("synthetic", Some(1));
        } else {
            sink.status("synthetic", "stopped", Some(0));
        }
        until("hidden synthetic lifecycle event consumed", || {
            app.get_selected_status() == "stopped"
        })
        .await;
        assert_eq!(console.get_query(), "preserved query");
        assert_eq!(
            bridge.server_view().data.lock().unwrap().console.query,
            "preserved query"
        );
        assert_eq!(session(), original_session);
        assert_eq!(
            lines(&app),
            vec!["preserved query fixture record".to_string()]
        );
        // Explicit calls remain cheap no-ops hidden, including after stop.
        stats.invoke_refresh();
        assert_eq!(stats.get_server_cpu(), "25.0%");
        assert_eq!(stats.get_players(), "3");
        assert_eq!(stats.get_server_cpu_percent(), 25.);

        app.global::<crate::DesktopModel>().invoke_show();
        // NO await here: only the production restore hook can clear these.
        assert!(app.get_desktop_window_visible());
        assert_eq!(app.get_selected_status(), "stopped");
        assert_eq!(stats.get_uptime(), "—");
        assert_eq!(stats.get_players(), "—");
        assert_eq!(stats.get_server_ram(), "—");
        assert_eq!(stats.get_system_ram(), "—");
        assert_eq!(stats.get_server_cpu(), "—");
        assert_eq!(stats.get_system_cpu(), "—");
        assert_eq!(stats.get_server_ram_percent(), 0.);
        assert_eq!(stats.get_system_ram_percent(), 0.);
        assert_eq!(stats.get_server_cpu_percent(), 0.);
        assert_eq!(stats.get_system_cpu_percent(), 0.);
        assert_eq!(stats.get_limit(), "2.0 GiB");
        assert_eq!(app.get_current_screen(), "server");
        assert_eq!(app.get_selected_server(), "synthetic");
        assert_eq!(app.get_active_tab(), "console");
        assert_eq!(console.get_query(), "preserved query");
        assert_eq!(
            bridge.server_view().data.lock().unwrap().console.query,
            "preserved query"
        );
        assert_eq!(session(), original_session);
        assert_eq!(
            lines(&app),
            vec!["preserved query fixture record".to_string()]
        );
        assert_eq!(console.get_command(), "preserved unsent command");
        assert!(!console.get_following());
        assert!(console.get_selection_held());
        assert_eq!(console.get_pages(), pages);
        assert_eq!(
            app.global::<crate::EditorModel>().get_content(),
            "preserved unsaved editor"
        );
        assert!(core.process.running.lock().await.is_empty());
        // Drain this restore's real empty inventory before the next case seeds
        // synthetic rows; no timer/sleep or filesystem race in the precondition.
        until("synthetic stats restore inventory delivered", || {
            app.get_server_count() == 0
        })
        .await;
        turn().await;
        // Keep the requirement after the accepted async inventory and deferred
        // UI notifications too, not only in the synchronous Show transaction.
        assert_eq!(console.get_query(), "preserved query");
        assert_eq!(
            bridge.server_view().data.lock().unwrap().console.query,
            "preserved query"
        );
        assert_eq!(session(), original_session);
        assert_eq!(
            lines(&app),
            vec!["preserved query fixture record".to_string()]
        );
        assert_eq!(console.get_command(), "preserved unsent command");
        assert!(!console.get_following());
        assert!(console.get_selection_held());
        assert_eq!(
            app.global::<crate::EditorModel>().get_content(),
            "preserved unsaved editor"
        );
    }
    app.hide().unwrap();
}
