//! Actual connected header/controller/service transactions on owned temp data.
use super::*;
use crate::{
    ConfigModel, EditorModel, FilesModel, LaunchModel, ModsModel, PlayersModel, VelocityModel,
    WorldsModel,
};
use slint::platform::Key;
use std::{fs, time::Instant};

async fn save_root(
    core: &CoreState,
    root: &std::path::Path,
    path: &std::path::Path,
) -> Result<(), String> {
    let mut settings = core.settings.lock().await.clone();
    settings.servers_dir = root.to_string_lossy().into();
    crate::app_core::save_settings(
        core,
        path.join("settings.json"),
        Arc::new(crate::services::autostart::DesktopAutostart {
            config_root: path.join("xdg"),
            executable: path.join("unused"),
        }),
        settings,
        None,
        false,
    )
    .await
    .map(|_| ())
}
async fn install(
    core: &CoreState,
    root: &std::path::Path,
    delayed: bool,
) -> process::RunningServer {
    let script = if delayed {
        "read command; printf waiting > stop-waiting; i=0; while [ ! -f release ] && [ -f server.json ] && [ \"$i\" -lt 400 ]; do sleep 0.02; i=$((i+1)); done"
    } else {
        "read command"
    };
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", script])
        .current_dir(root)
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    let srv = process::RunningServer {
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
        .insert("alpha".into(), srv.clone());
    srv
}

pub(super) async fn checks() {
    main_card_settings_contention().await;
    #[cfg(target_os = "linux")]
    root_warning_blocks_pending_and_approved_lifecycle_tickets().await;
    let fixture = Fixture::new();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: fixture.0.to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    let (sink, bridge) = crate::bridge::connect(&app, core.clone());
    app.show().unwrap();
    until("header native metadata rows", || {
        app.global::<ServersModel>().get_items().row_count() == 2
    })
    .await;
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    assert_eq!(app.global::<ServerView>().get_core_label(), "VANILLA");
    assert_eq!(app.global::<ServerView>().get_version(), "fixture");
    let settings = core.settings.lock().await.clone();
    let mut meta = manager::find_server(&settings, "alpha").unwrap();
    meta.name = "Native Fabric header".into();
    meta.core = "fabric".into();
    meta.mc_version = "1.21.4".into();
    meta.loader_version = Some("0.16.10".into());
    manager::save_meta(&settings.server_folder("alpha"), &meta).unwrap();
    until("periodic native header projection", || {
        app.global::<ServerView>().get_loader() == "0.16.10"
    })
    .await;
    assert_eq!(app.global::<ServerView>().get_core_label(), "FABRIC");
    assert_eq!(
        app.global::<ServerView>().get_name(),
        "Native Fabric header"
    );
    assert_eq!(app.global::<ServerView>().get_version(), "1.21.4");
    let owned = install(&core, &settings.server_folder("alpha"), false).await;
    sink.status("alpha", "running", None);
    until("header running event", || {
        app.global::<ServerView>().get_status() == "running"
    })
    .await;
    click_now(&app, element(&app, "ServerScreen::kill"));
    let captured = app.global::<ServerView>().get_action_name();
    app.global::<ServerView>()
        .set_name("Updated visible identity".into());
    assert_eq!(app.global::<ServerView>().get_action_name(), captured);
    key(&app, Key::Return);
    turn().await;
    assert!(
        owned.child.lock().await.id().is_some(),
        "initial Enter safely cancels real Kill"
    );
    app.global::<ServerView>().invoke_confirm_action();
    turn().await;
    assert!(
        owned.child.lock().await.id().is_some(),
        "Cancel invalidates pending ticket"
    );
    click_now(&app, element(&app, "ServerScreen::kill"));
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<ServerView>().invoke_confirm_action();
    turn().await;
    assert!(
        owned.child.lock().await.id().is_some(),
        "old confirmation cannot kill after selection changed"
    );
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ConfigModel>().set_dirty(true);
    app.global::<ConfigModel>()
        .set_raw("retained until actual deletion".into());
    click_now(&app, element(&app, "ServerScreen::kill"));
    click_now(&app, element(&app, "ConfirmDialog::confirm"));
    until("real Force kill retirement", || {
        owned
            .child
            .try_lock()
            .is_ok_and(|child| child.id().is_none())
    })
    .await;
    assert_eq!(app.global::<ServerView>().get_server_id(), "alpha");
    assert!(app.global::<ConfigModel>().get_dirty());
    // Child reap is observable just before the existing Kill task drops its
    // admission lease. Fence that completion before the next fixture reserves it.
    until("real Kill admission released", || {
        !core.process.busy("alpha")
    })
    .await;
    // A real admission error, not a copied/mock deletion callback: preserve UI.
    let reservation = runtime::reserve(&core.process, &settings, "alpha", false)
        .await
        .unwrap();
    let toasts = app.get_toast_count();
    click_now(&app, element(&app, "ServerScreen::delete"));
    click_now(&app, element(&app, "ConfirmDialog::confirm"));
    until("failed delete toast", || app.get_toast_count() > toasts).await;
    assert_eq!(app.global::<Nav>().get_current_screen(), "server");
    assert!(app.global::<ConfigModel>().get_dirty());
    assert_eq!(
        app.global::<ConfigModel>().get_raw(),
        "retained until actual deletion"
    );
    assert!(settings.server_folder("alpha").is_dir());
    drop(reservation);
    // Pending confirmation binds root epoch, not whichever Settings exists later.
    app.global::<ServerView>()
        .invoke_request_action("delete".into());
    let alternate = fixture.0.join("alternate-root");
    fs::create_dir(&alternate).unwrap();
    save_root(&core, &alternate, &fixture.0).await.unwrap();
    app.global::<ServerView>().invoke_confirm_action();
    turn().await;
    assert!(settings.server_folder("alpha").is_dir());
    assert_eq!(app.global::<Nav>().get_current_screen(), "server");
    save_root(&core, &fixture.0, &fixture.0).await.unwrap();
    // Actual successful delete while another server becomes selected. A delayed
    // owned child holds the production Stop transaction, with bounded self-exit.
    app.global::<ConfigModel>().set_dirty(false);
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    let owned = install(&core, &settings.server_folder("alpha"), true).await;
    sink.status("alpha", "running", None);
    until("second live header", || {
        app.global::<ServerView>().get_status() == "running"
    })
    .await;
    let deleted_toasts = app.get_toast_count();
    click_now(&app, element(&app, "ServerScreen::delete"));
    click_now(&app, element(&app, "ConfirmDialog::confirm"));
    until("guarded delete's actual stop barrier", || {
        settings
            .server_folder("alpha")
            .join("stop-waiting")
            .is_file()
    })
    .await;
    let denied = save_root(&core, &alternate, &fixture.0).await;
    assert!(
        denied.is_err(),
        "per-target delete lease prevents directory movement during wait"
    );
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<EditorModel>().set_dirty(true);
    fs::write(settings.server_folder("alpha").join("release"), b"release").unwrap();
    until("alpha actually deleted", || {
        !settings.server_folder("alpha").exists()
    })
    .await;
    until("alpha lease released", || !core.process.busy("alpha")).await;
    until("different-target delete completion", || {
        app.get_toast_count() > deleted_toasts
    })
    .await;
    assert!(owned.child.lock().await.id().is_none());
    assert_eq!(app.global::<ServerView>().get_server_id(), "beta");
    assert_eq!(app.global::<Nav>().get_current_screen(), "server");
    assert!(
        app.global::<EditorModel>().get_dirty(),
        "different target's draft not closed"
    );
    // Real service deletion followed by a deliberately delayed *production*
    // completion helper after root epoch change: no stale async redirection.
    app.global::<EditorModel>().set_dirty(false);
    let b = bridge.server_view().clone();
    // The production card refresh briefly owns Settings, even between two
    // sequential headless actions. Wait for a real capture rather than
    // assuming an uncontended try_lock on this test-only path.
    let capture = || async {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(ticket) = b.capture_action(&app, "delete", "beta", true) {
                    return ticket;
                }
                turn().await;
            }
        })
        .await
        .unwrap()
    };
    let old_selection = capture().await;
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    assert!(
        !b.current_ticket(&app, &old_selection),
        "same-ID reselection has a new completion generation"
    );
    let ticket = capture().await;
    manager::delete_server_guarded(
        sink.as_ref(),
        &core.process,
        &settings,
        "beta",
        &core.directory_epoch,
        ticket.epoch,
    )
    .await
    .unwrap();
    save_root(&core, &alternate, &fixture.0).await.unwrap();
    b.deleted_result(&app, &ticket, Ok(()));
    assert_eq!(app.global::<Nav>().get_current_screen(), "server");
    assert_eq!(app.global::<ServerView>().get_server_id(), "beta");
    // Recreate owned beta and run normal confirmed success with dirty drafts.
    fs::create_dir(settings.server_folder("beta")).unwrap();
    let mut beta = meta.clone();
    beta.id = "beta".into();
    beta.name = "Beta recreated".into();
    manager::save_meta(&settings.server_folder("beta"), &beta).unwrap();
    save_root(&core, &fixture.0, &fixture.0).await.unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<ConfigModel>().set_dirty(true);
    app.global::<ConfigModel>().set_server_id("beta".into());
    app.global::<VelocityModel>().set_server_id("beta".into());
    click_now(&app, element(&app, "ServerScreen::delete"));
    click_now(&app, element(&app, "ConfirmDialog::confirm"));
    until(
        "selected successful delete closes only after success",
        || app.global::<Nav>().get_current_screen() == "servers",
    )
    .await;
    assert!(!settings.server_folder("beta").exists());
    assert!(!app.global::<ConfigModel>().get_dirty());
    assert!(app.global::<ServerView>().get_server_id().is_empty());
    assert!(app.global::<ConfigModel>().get_server_id().is_empty());
    assert!(app.global::<VelocityModel>().get_server_id().is_empty());
    assert!(app.global::<FilesModel>().get_server_id().is_empty());
    assert!(app.global::<LaunchModel>().get_server_id().is_empty());
    assert!(app.global::<WorldsModel>().get_server_id().is_empty());
    assert!(app.global::<ModsModel>().get_server_id().is_empty());
    assert!(app.global::<PlayersModel>().get_server_id().is_empty());
    assert!(!app.global::<ConsoleModel>().get_loading());
    assert!(!app.global::<LogsModel>().get_loading());
    assert!(core.process.running.lock().await.is_empty());
    assert!(!core.process.has_operations());
    app.global::<ServersModel>()
        .invoke_open_server("missing-header-metadata".into());
    assert!(app.global::<ServerView>().get_core().is_empty());
    assert!(app.global::<ServerView>().get_core_label().is_empty());
    assert!(app.global::<ServerView>().get_version().is_empty());
    assert!(app.global::<ServerView>().get_loader().is_empty());
    app.global::<ServerView>().invoke_back();
    eprintln!("dashboard production: native metadata refresh; real Kill safe Cancel/selection guard/reap; Delete failure retains drafts; root-ticket rejection; actual pending Stop/delete different-selection race; delayed root completion guard; selected-success invalidates all controllers");
    app.hide().unwrap();
    drop(bridge);
}

#[cfg(target_os = "linux")]
async fn root_warning_blocks_pending_and_approved_lifecycle_tickets() {
    let fixture = Fixture::new();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: fixture.0.to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    let (sink, bridge) = crate::bridge::connect(&app, core);
    app.show().unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    let b = bridge.backup_test_dashboard();
    let v = app.global::<ServerView>();
    let m = app.global::<crate::ServerBackupsModel>();
    v.invoke_request_action("delete".into());
    assert_eq!(
        b.data.lock().unwrap().pending_action.as_ref().unwrap().id,
        "alpha"
    );
    m.set_restore_warning("synthetic restored warning".into());
    v.invoke_request_action("restart".into());
    v.invoke_confirm_action();
    assert!(v.get_action_open());
    assert_eq!(
        b.data.lock().unwrap().pending_action.as_ref().unwrap().kind,
        "delete"
    );
    let ticket = b.data.lock().unwrap().pending_action.take().unwrap();
    b.data.lock().unwrap().approved_action = Some(ticket);
    app.global::<Nav>().set_current_screen("servers".into());
    assert!(b.take_ticket(&app, "delete", "alpha").is_none());
    assert!(b.take_ticket(&app, "delete", "beta").is_none());
    let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let receipt = completed.clone();
    b.delete("alpha", sink, move |success| {
        assert!(!success);
        receipt.fetch_add(1, std::sync::atomic::Ordering::Release);
    });
    assert_eq!(completed.load(std::sync::atomic::Ordering::Acquire), 1);
    assert_eq!(
        b.data.lock().unwrap().approved_action.as_ref().unwrap().id,
        "alpha"
    );
    i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "ServerRestoreWarning::acknowledge",
    )
    .next()
    .unwrap()
    .invoke_accessible_default_action();
    assert!(m.get_restore_warning().is_empty());
    assert!(b.take_ticket(&app, "delete", "alpha").unwrap().header);
    assert!(fixture.0.join("alpha/server.json").exists());
    app.hide().unwrap();
}

async fn main_card_settings_contention() {
    for (lang, id, expected) in [
        ("en", "alpha", "Settings are busy; retry"),
        ("ru", "beta", "Настройки заняты; повторите попытку"),
    ] {
        let fixture = Fixture::new();
        let core = Arc::new(CoreState::new(Settings {
            servers_dir: fixture.0.to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        }));
        let app = AppWindow::new().unwrap();
        let (sink, bridge) = crate::bridge::connect(&app, core.clone());
        app.show().unwrap();
        until("main-card contention rows", || {
            app.global::<ServersModel>().get_items().row_count() == 2
        })
        .await;
        slint::select_bundled_translation(lang).unwrap();
        app.global::<crate::SettingsModel>().set_lang(lang.into());
        app.global::<ConfigModel>().set_dirty(true);
        app.global::<ConfigModel>()
            .set_raw("unrelated retained draft".into());
        let folder = fixture.0.join(id);
        let before = ["server.json", "server.jar", "logs/latest.log"]
            .map(|name| fs::read(folder.join(name)).unwrap());
        let selection = bridge.server_view().data.lock().unwrap().selection;
        let epoch = core
            .directory_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        let card = ElementHandle::find_by_element_type_name(&app, "ServerCard")
            .find(|card| card.accessible_label().unwrap().ends_with(id))
            .unwrap();
        let delete = card
            .query_descendants()
            .match_id("ServerCard::delete")
            .find_first()
            .unwrap();
        click_now(&app, delete);
        let lock = core.settings.lock().await;
        assert!(bridge
            .server_view()
            .data
            .lock()
            .unwrap()
            .approved_action
            .is_none());
        let count = app.get_toast_count();
        // Real main-card confirmation -> connected ServersModel.on_delete ->
        // production controller fallback, not a gallery/copied transaction.
        click_now(&app, element(&app, "ConfirmDialog::confirm"));
        assert_eq!(
            element(&app, "ServersScreen::probe-confirm-dialog")
                .accessible_label()
                .unwrap(),
            "closed"
        );
        assert_eq!(
            app.get_toast_count(),
            count + 1,
            "confirmed card Delete must visibly reject contention"
        );
        let toast = app
            .global::<ToastsModel>()
            .get_items()
            .row_data(count as usize)
            .unwrap();
        assert_eq!(toast.kind, "error");
        assert_eq!(toast.message, expected);

        // Observe the actual connected controller's completion contract with a
        // real caller closure (the bridge's cache callback has no public probe).
        let completions = Arc::new(Mutex::new(Vec::new()));
        let result = completions.clone();
        bridge
            .server_view()
            .delete(id, sink.clone(), move |success| {
                result.lock().unwrap().push(success)
            });
        assert_eq!(
            *completions.lock().unwrap(),
            [false],
            "capture failure completes exactly once"
        );
        let count = app.get_toast_count();
        app.global::<ServersModel>().invoke_kill(id.into());
        assert_eq!(
            app.get_toast_count(),
            count + 1,
            "analogous Kill fallback is not silently lost"
        );
        assert_eq!(
            app.global::<ToastsModel>()
                .get_items()
                .row_data(count as usize)
                .unwrap()
                .message,
            expected
        );
        turn().await;
        assert_eq!(*completions.lock().unwrap(), [false]);
        assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
        assert!(app.global::<ServerView>().get_server_id().is_empty());
        assert_eq!(
            bridge.server_view().data.lock().unwrap().selection,
            selection
        );
        assert_eq!(
            core.directory_epoch
                .load(std::sync::atomic::Ordering::Acquire),
            epoch
        );
        assert!(app.global::<ConfigModel>().get_dirty());
        assert_eq!(
            app.global::<ConfigModel>().get_raw(),
            "unrelated retained draft"
        );
        assert_eq!(
            before,
            ["server.json", "server.jar", "logs/latest.log"]
                .map(|name| fs::read(folder.join(name)).unwrap())
        );
        assert!(!core.process.has_operations());
        assert!(core.process.running.lock().await.is_empty());
        drop(lock);
        click_now(
            &app,
            card.query_descendants()
                .match_id("ServerCard::delete")
                .find_first()
                .unwrap(),
        );
        click_now(&app, element(&app, "ConfirmDialog::confirm"));
        until("main-card retry actually deletes", || !folder.exists()).await;
        until("successful retry refreshes real model", || {
            !app.global::<ServersModel>()
                .get_items()
                .iter()
                .any(|row| row.id == id)
        })
        .await;
        assert_eq!(
            *completions.lock().unwrap(),
            [false],
            "no queued duplicate after lock release"
        );
        assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
        assert!(app.global::<ConfigModel>().get_dirty());
        assert_eq!(
            app.global::<ConfigModel>().get_raw(),
            "unrelated retained draft"
        );
        app.hide().unwrap();
        drop(bridge);
    }
    slint::select_bundled_translation("en").unwrap();
    eprintln!("R1 connected production: EN/RU main-card confirmed Delete visibly rejects Settings contention; controller failure completes once; Kill fallback errors; blocked bytes/selection/drafts unchanged; released retry actually deletes without redirect");
}
