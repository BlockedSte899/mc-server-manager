//! Target-bound display-name modal; all disk access is off the UI thread.
use crate::{
    app_core::CoreState,
    services::{
        server::display_name::{self, Target},
        settings::Settings,
    },
    AppWindow, Nav, ServersModel,
};
use slint::{ComponentHandle, Model, VecModel};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{atomic::Ordering, Arc},
};

#[derive(Default)]
struct Session {
    serial: u64,
    target: Option<(Arc<Target>, Settings, u64, i32)>,
}
pub(crate) fn navigation_blocked(app: &AppWindow) -> bool {
    app.global::<ServersModel>().get_rename_open()
}
fn allowed(app: &AppWindow, core: &CoreState) -> bool {
    app.global::<Nav>().get_current_screen() == "servers"
        && !core.quitting.load(Ordering::Acquire)
        && !crate::provision_view::busy(app)
        && !crate::backups_view::navigation_blocked(app)
        && !app.global::<crate::CoreChangeModel>().get_busy()
        && !app.global::<ServersModel>().get_list_confirm_delete()
        && !app.global::<ServersModel>().get_list_confirm_restart()
}
fn message(app: &AppWindow, text: &str) -> slint::SharedString {
    crate::translations::message(
        text,
        app.global::<crate::SettingsModel>().get_lang() == "ru",
    )
    .into()
}
pub(crate) fn connect(app: &AppWindow, core: Arc<CoreState>) {
    let state = Rc::new(RefCell::new(Session::default()));
    let weak = app.as_weak();
    let shared = state.clone();
    let core_open = core.clone();
    app.global::<ServersModel>().on_rename(move |id| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let m = app.global::<ServersModel>();
        if !allowed(&app, &core_open)
            || m.get_rename_open()
            || m.get_items().iter().filter(|r| r.id == id).count() != 1
        {
            return;
        }
        let Some(origin) = core_open
            .card_origins
            .lock()
            .ok()
            .and_then(|origins| origins.get(id.as_str()).cloned())
        else {
            return;
        };
        let revision = app.global::<Nav>().get_screen_revision();
        let epoch = core_open.directory_epoch.load(Ordering::Acquire);
        let serial = {
            let mut s = shared.borrow_mut();
            s.serial += 1;
            s.target = None;
            s.serial
        };
        m.set_rename_id(id.clone());
        m.set_rename_original(
            m.get_items()
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.name)
                .unwrap_or_default(),
        );
        m.set_rename_draft(m.get_rename_original());
        m.set_rename_error("".into());
        m.set_rename_loading(true);
        m.set_rename_ready(false);
        m.set_rename_saving(false);
        m.set_rename_open(true);
        let core = core_open.clone();
        let weak = weak.clone();
        let shared = shared.clone();
        // Rc never crosses threads: upgrade/compare in the UI continuation.
        let future = async move {
            let settings = core.settings.lock().await.clone();
            let copied = settings.clone();
            let key = id.to_string();
            let pm = core.process.clone();
            let admitted = settings.clone();
            let result = tokio::spawn(async move {
                let operation =
                    crate::services::server::runtime::reserve(&pm, &admitted, &key, false).await?;
                tokio::task::spawn_blocking(move || {
                    let _operation = operation;
                    display_name::inspect_origin(&copied, &key, &origin)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            let Some(app) = weak.upgrade() else {
                return;
            };
            if shared.borrow().serial != serial {
                return;
            }
            let m = app.global::<ServersModel>();
            m.set_rename_loading(false);
            if !allowed(&app, &core)
                || app.global::<Nav>().get_screen_revision() != revision
                || core.directory_epoch.load(Ordering::Acquire) != epoch
            {
                m.set_rename_error(message(&app, "Server directory changed; retry"));
                return;
            }
            match result {
                Ok(target) => {
                    m.set_rename_original(target.name().into());
                    m.set_rename_draft(target.name().into());
                    m.set_rename_ready(true);
                    shared.borrow_mut().target =
                        Some((Arc::new(target), settings, epoch, revision));
                }
                Err(e) => m.set_rename_error(message(&app, &e)),
            }
        };
        let _ = slint::spawn_local(future);
    });
    let weak = app.as_weak();
    let shared = state.clone();
    let cancel = move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.global::<ServersModel>().get_rename_saving() {
            return;
        }
        let mut s = shared.borrow_mut();
        s.serial += 1;
        s.target = None;
        app.global::<ServersModel>().set_rename_open(false);
        app.global::<ServersModel>().set_rename_loading(false);
        app.global::<ServersModel>().set_rename_ready(false);
    };
    app.global::<ServersModel>().on_cancel_name(cancel.clone());
    app.global::<Nav>().on_rename_suspended(cancel);
    let weak = app.as_weak();
    app.global::<ServersModel>().on_save_name(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let m = app.global::<ServersModel>();
        if !m.get_rename_open()
            || !m.get_rename_ready()
            || m.get_rename_loading()
            || m.get_rename_saving()
            || !allowed(&app, &core)
        {
            return;
        }
        let Some((target, settings, epoch, revision)) = state.borrow().target.clone() else {
            return;
        };
        if core.directory_epoch.load(Ordering::Acquire) != epoch
            || app.global::<Nav>().get_screen_revision() != revision
        {
            m.set_rename_error(message(&app, "Server directory changed; retry"));
            return;
        }
        let name = match display_name::validate(&m.get_rename_draft()) {
            Ok(v) => v,
            Err(e) => {
                m.set_rename_error(message(&app, &e));
                return;
            }
        };
        let serial = state.borrow().serial;
        m.set_rename_saving(true);
        m.set_rename_error("".into());
        let core = core.clone();
        let state = state.clone();
        let weak = weak.clone();
        let _ = slint::spawn_local(async move {
            let pm = core.process.clone();
            let epochs = core.directory_epoch.clone();
            let committed = core.clone();
            let result = tokio::spawn(async move {
                let result = display_name::save(&pm, settings, target, name, epochs, epoch).await;
                if result.is_ok() {
                    committed.servers_revision.fetch_add(1, Ordering::AcqRel);
                }
                result
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            let Some(app) = weak.upgrade() else {
                return;
            };
            if state.borrow().serial != serial {
                return;
            }
            let m = app.global::<ServersModel>();
            m.set_rename_saving(false);
            if core.directory_epoch.load(Ordering::Acquire) != epoch
                || app.global::<Nav>().get_screen_revision() != revision
            {
                m.set_rename_open(false);
                return;
            }
            match result {
                Ok(meta) => {
                    let rows = m
                        .get_items()
                        .iter()
                        .map(|mut row| {
                            if row.id == meta.id {
                                row.name = meta.name.clone().into();
                                row.name_initial = crate::server_card::name_initial(&meta.name);
                            }
                            row
                        })
                        .collect::<Vec<_>>();
                    m.set_items(slint::ModelRc::new(VecModel::from(rows)));
                    m.set_rename_open(false);
                    state.borrow_mut().target = None;
                }
                Err(e) => m.set_rename_error(message(&app, &e)),
            }
        });
    });
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) async fn checks() {
    use crate::services::server::{manager, process};
    use i_slint_backend_testing::ElementHandle;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    async fn until(test: impl Fn() -> bool) {
        let start = Instant::now();
        while !test() {
            assert!(start.elapsed() < Duration::from_secs(10));
            let (tx, rx) = tokio::sync::oneshot::channel();
            slint::Timer::single_shot(Duration::from_millis(5), move || {
                let _ = tx.send(());
            });
            rx.await.unwrap();
        }
    }
    let root = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: root.path().to_string_lossy().into(),
        ..Default::default()
    };
    for id in ["alpha", "beta"] {
        fs::create_dir(root.path().join(id)).unwrap();
        let value = serde_json::json!({"id":id,"name":id,"core":"vanilla","java":21,"mc_version":"1.21.1","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"future":{"untouched":true}});
        fs::write(
            manager::meta_path(&root.path().join(id)),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(root.path().join(id).join("world/region")).unwrap();
        for (path, bytes) in [
            ("server.properties", b"level-name=world\n".as_slice()),
            (
                "world/region/r.0.0.mca",
                b"synthetic world bytes".as_slice(),
            ),
            ("optional-future.bin", b"\0\x01\xfe".as_slice()),
        ] {
            fs::write(root.path().join(id).join(path), bytes).unwrap();
        }
    }
    let core = Arc::new(CoreState::new(settings.clone()));
    let app = AppWindow::new().unwrap();
    let (_sink, bridge) = crate::bridge::connect_with_settings(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: root.path().join("unused-settings.json"),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            ..Default::default()
        },
    );
    app.show().unwrap();
    until(|| app.global::<ServersModel>().get_items().row_count() == 2).await;
    bridge.stop_card_timer();
    let m = app.global::<ServersModel>();
    // Actual card action does not bubble to Open server.
    ElementHandle::find_by_element_id(&app, "ServerCard::edit-name")
        .next()
        .unwrap()
        .single_click(slint::platform::PointerEventButton::Left)
        .await;
    assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
    until(|| !m.get_rename_loading()).await;
    assert!(m.get_rename_open());
    app.global::<crate::SettingsModel>().invoke_open();
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
    let input = ElementHandle::find_by_element_id(&app, "ServersScreen::name-input")
        .next()
        .unwrap();
    // No pointer or accessibility focus repair after loading: real typing must
    // reach the editable input, and Enter must never submit implicitly.
    slint::platform::update_timers_and_animations();
    let before_typing = m.get_rename_draft();
    for text in [
        slint::SharedString::from("Z"),
        slint::platform::Key::Return.into(),
    ] {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    }
    assert_ne!(
        m.get_rename_draft(),
        before_typing,
        "loading→ready actually focuses input"
    );
    assert!(m.get_rename_draft().contains('Z'));
    assert!(m.get_rename_open() && !m.get_rename_saving());
    input.set_accessible_value("  ");
    m.invoke_save_name();
    assert!(!m.get_rename_error().is_empty());
    assert!(!m.get_rename_saving());
    m.invoke_cancel_name();
    assert_eq!(
        manager::find_server(&settings, "alpha").unwrap().name,
        "alpha"
    );
    slint::platform::update_timers_and_animations();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
    assert!(
        m.get_rename_open(),
        "Cancel restores the same pencil's native keyboard focus"
    );
    until(|| !m.get_rename_loading()).await;
    m.invoke_cancel_name();
    // A delayed baseline after Cancel cannot populate a replacement modal.
    let guard = core.settings.lock().await;
    m.invoke_rename("alpha".into());
    m.invoke_cancel_name();
    m.invoke_rename("beta".into());
    drop(guard);
    until(|| !m.get_rename_loading()).await;
    assert_eq!(m.get_rename_id(), "beta");
    assert_eq!(m.get_rename_draft(), "beta");
    m.invoke_cancel_name();
    // Capture old refresh A and gear replies with real worker barriers, then
    // publish them only AFTER the successful rename closes its modal.
    let (old_scanned, release_scan) = core.refresh_delivery.arm();
    let old_refresh = crate::bridge::refresh_for_test(core.clone(), app.as_weak());
    old_scanned.await.unwrap();
    let gear_replies = bridge.server_view().settings_replies();
    let (gear_loaded, release_gear) = core.gear_delivery.arm();
    m.invoke_open_server_settings("alpha".into());
    gear_loaded.await.unwrap();
    let old_revision = core.servers_revision.load(Ordering::Acquire);
    // Running is explicitly allowed: a name is not a runtime/core/world edit.
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "read command"])
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    let active = process::RunningServer {
        pid: child.id().unwrap(),
        child: Arc::new(tokio::sync::Mutex::new(child)),
        stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
        stop_requested: Default::default(),
        console: Default::default(),
        started_at: Instant::now(),
    };
    core.process
        .running
        .lock()
        .await
        .insert("alpha".into(), active.clone());
    m.invoke_rename("alpha".into());
    until(|| !m.get_rename_loading()).await;
    m.invoke_stop("alpha".into());
    // A real direct lifecycle callback is blocked, not just the card control.
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(10), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
    assert!(active.child.lock().await.id().is_some());
    // Fresh unrelated application update after modal inspection survives.
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(manager::meta_path(&root.path().join("alpha"))).unwrap())
            .unwrap();
    value["auto_backup_days"] = 11.into();
    fs::write(
        manager::meta_path(&root.path().join("alpha")),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    m.set_rename_draft("Мир / visible name".into());
    m.invoke_save_name();
    assert!(m.get_rename_saving());
    m.invoke_cancel_name();
    assert!(m.get_rename_open());
    until(|| !m.get_rename_saving()).await;
    assert!(!m.get_rename_open(), "{}", m.get_rename_error());
    assert_eq!(
        core.servers_revision.load(Ordering::Acquire),
        old_revision + 1
    );
    release_scan.send(()).unwrap();
    old_refresh.await.unwrap();
    release_gear.send(()).unwrap();
    until(|| bridge.server_view().settings_replies() == gear_replies + 1).await;
    assert_eq!(
        app.global::<Nav>().get_current_screen(),
        "servers",
        "stale gear cannot reopen after Save"
    );
    value["name"] = "Мир / visible name".into();
    let actual: serde_json::Value =
        serde_json::from_slice(&fs::read(manager::meta_path(&root.path().join("alpha"))).unwrap())
            .unwrap();
    assert_eq!(actual, value);
    assert!(active.child.lock().await.id().is_some());
    assert_eq!(
        m.get_items().iter().find(|r| r.id == "alpha").unwrap().name,
        "Мир / visible name"
    );
    for id in ["alpha", "beta"] {
        for (path, bytes) in [
            ("server.properties", b"level-name=world\n".as_slice()),
            (
                "world/region/r.0.0.mca",
                b"synthetic world bytes".as_slice(),
            ),
            ("optional-future.bin", b"\0\x01\xfe".as_slice()),
        ] {
            assert_eq!(fs::read(root.path().join(id).join(path)).unwrap(), bytes);
        }
    }
    // Reservation collision produces an in-modal retry error, never a second IO path.
    m.invoke_rename("alpha".into());
    until(|| !m.get_rename_loading()).await;
    let operation =
        crate::services::server::runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .unwrap();
    m.set_rename_draft("Blocked".into());
    m.invoke_save_name();
    until(|| !m.get_rename_saving()).await;
    assert!(m.get_rename_open() && !m.get_rename_error().is_empty());
    drop(operation);
    m.invoke_cancel_name();
    // Out-of-date root/epoch and raw-name conflict fail closed.
    m.invoke_rename("alpha".into());
    until(|| !m.get_rename_loading()).await;
    core.directory_epoch.fetch_add(1, Ordering::AcqRel);
    m.invoke_save_name();
    assert!(!m.get_rename_error().is_empty());
    m.invoke_cancel_name();
    m.invoke_rename("alpha".into());
    until(|| !m.get_rename_loading()).await;
    value["name"] = "External".into();
    fs::write(
        manager::meta_path(&root.path().join("alpha")),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    m.set_rename_draft("Conflict".into());
    m.invoke_save_name();
    until(|| !m.get_rename_saving()).await;
    assert!(m.get_rename_open() && m.get_rename_error().contains("changed"));
    assert_eq!(
        manager::find_server(&settings, "alpha").unwrap().name,
        "External"
    );
    m.invoke_cancel_name();
    active.child.lock().await.start_kill().unwrap();
    active.child.lock().await.wait().await.unwrap();
    core.process.running.lock().await.clear();
    // A deferred refresh cannot make JSON-derived duplicate IDs actionable.
    // Fresh rename admission must reject the conflict even while old rows remain.
    let alpha_path = manager::meta_path(&root.path().join("alpha"));
    let beta_path = manager::meta_path(&root.path().join("beta"));
    let original_alpha = fs::read(&alpha_path).unwrap();
    let original_beta = fs::read(&beta_path).unwrap();
    m.invoke_rename("beta".into());
    until(|| !m.get_rename_loading()).await;
    assert!(m.get_rename_ready());
    let mut corrupt: serde_json::Value = serde_json::from_slice(&original_alpha).unwrap();
    corrupt["id"] = "beta".into();
    fs::write(&alpha_path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
    let corrupt_alpha = fs::read(&alpha_path).unwrap();
    m.set_rename_draft("Ambiguous after baseline".into());
    m.invoke_save_name();
    until(|| !m.get_rename_saving()).await;
    assert!(m.get_rename_open() && !m.get_rename_error().is_empty());
    assert_eq!(fs::read(&beta_path).unwrap(), original_beta);
    m.invoke_cancel_name();
    let (scanned, release) = core.refresh_delivery.arm();
    let refresh = crate::bridge::refresh_for_test(core.clone(), app.as_weak());
    scanned.await.unwrap();
    for id in ["alpha", "beta"] {
        m.invoke_rename(id.into());
        until(|| !m.get_rename_loading()).await;
        assert!(!m.get_rename_ready() && !m.get_rename_error().is_empty());
        m.set_rename_draft("Wrong physical target".into());
        m.invoke_save_name();
        assert!(!m.get_rename_saving());
        m.invoke_cancel_name();
    }
    assert_eq!(fs::read(&alpha_path).unwrap(), corrupt_alpha);
    assert_eq!(fs::read(&beta_path).unwrap(), original_beta);
    release.send(()).unwrap();
    refresh.await.unwrap();
    assert_eq!(
        m.get_items().row_count(),
        0,
        "uniformly exclude both ambiguous IDs"
    );
    // Restore valid JSON, install origins, then physically replace alpha without
    // delivering a new scan: its old displayed card may not edit the replacement.
    fs::write(&alpha_path, &original_alpha).unwrap();
    crate::bridge::refresh_for_test(core.clone(), app.as_weak())
        .await
        .unwrap();
    assert_eq!(m.get_items().row_count(), 2);
    fs::rename(root.path().join("alpha"), root.path().join("retired")).unwrap();
    fs::create_dir(root.path().join("alpha")).unwrap();
    fs::write(&alpha_path, &original_alpha).unwrap();
    m.invoke_rename("alpha".into());
    until(|| !m.get_rename_loading()).await;
    assert!(!m.get_rename_ready() && !m.get_rename_error().is_empty());
    m.invoke_cancel_name();
    assert_eq!(fs::read(&alpha_path).unwrap(), original_alpha);
    assert_eq!(fs::read(&beta_path).unwrap(), original_beta);
    app.hide().unwrap();
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn rename_route_binds_physical_card_and_invalidates_delayed_refresh_and_gear() {
    // Slint 1.18.1 permits only one testing platform initialization per
    // process. Keep this independently selectable test AND the full production
    // controller test: isolate this test in the same binary with an exact
    // filter, rather than poisoning the later production test's platform.
    if std::env::var_os("MCSM_RENAME_TEST_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "display_name_view::rename_route_binds_physical_card_and_invalidates_delayed_refresh_and_gear",
                "--test-threads=1",
            ])
            .env("MCSM_RENAME_TEST_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated rename route failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    i_slint_backend_testing::init_integration_test_with_system_time();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _entered = rt.enter();
    slint::spawn_local(async {
        checks().await;
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
