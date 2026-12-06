use super::*;
use crate::services::{
    autostart::DesktopAutostart,
    provision::tests::{jar, FakeCore, Gate},
    settings::Settings,
};
use std::time::{Duration, Instant};
type Reply = tokio::sync::oneshot::Sender<Result<Vec<String>, String>>;
struct CatalogCall {
    core: String,
    mc: Option<String>,
    snapshots: bool,
    reply: Reply,
}
struct ControlledCatalog {
    sender: tokio::sync::mpsc::UnboundedSender<CatalogCall>,
}
impl Catalog for ControlledCatalog {
    fn versions(&self, core: String) -> Job<Result<Vec<String>, String>> {
        self.versions_with_snapshots(core, false)
    }
    fn versions_with_snapshots(
        &self,
        core: String,
        snapshots: bool,
    ) -> Job<Result<Vec<String>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.sender
            .send(CatalogCall {
                core,
                mc: None,
                snapshots,
                reply: tx,
            })
            .unwrap();
        Box::pin(async { rx.await.map_err(|_| "catalog cancelled".to_string())? })
    }
    fn loaders(&self, core: String, mc: String) -> Job<Result<Vec<String>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.sender
            .send(CatalogCall {
                core,
                mc: Some(mc),
                snapshots: false,
                reply: tx,
            })
            .unwrap();
        Box::pin(async { rx.await.map_err(|_| "catalog cancelled".to_string())? })
    }
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(5), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(reason: &str, test: impl Fn() -> bool) {
    let start = Instant::now();
    while !test() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timeout {reason}"
        );
        turn().await;
    }
}
async fn current_loader(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<CatalogCall>,
    core: &str,
    mc: &str,
) -> CatalogCall {
    loop {
        let call = tokio::time::timeout(Duration::from_secs(15), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("missing automatic loader request for {core}/{mc}"))
            .unwrap();
        if call.reply.is_closed() {
            continue;
        }
        if call.core == core && call.mc.as_deref() == Some(mc) {
            return call;
        }
        // A superseded debounce may have reached the fake before the next
        // intent. Prove its future was dropped; never silently accept it.
        until("superseded burst loader dropped", || call.reply.is_closed()).await;
    }
}

pub(crate) async fn wizard_picker_uses_current_intent_and_restores_draft_without_provisioning() {
    use i_slint_backend_testing::ElementHandle;
    let root = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: root.path().to_string_lossy().into(),
        tray_enabled: true,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings));
    let app = AppWindow::new().unwrap();
    app.global::<crate::ConfigModel>()
        .on_request_navigation(|_, _| true);
    let (tx, mut choices) = tokio::sync::mpsc::unbounded_channel();
    let (catalog, _requests) = tokio::sync::mpsc::unbounded_channel();
    let controller = connect(
        &app,
        core.clone(),
        Dependencies {
            catalog: Arc::new(ControlledCatalog { sender: catalog }),
            discover: Arc::new(|| Box::pin(async { Vec::new() })),
            picker: Arc::new(move || {
                let (reply, choice) = tokio::sync::oneshot::channel::<Option<PathBuf>>();
                tx.send(reply).unwrap();
                Box::pin(async { choice.await.unwrap_or(None) })
            }),
            provision: provision::Dependencies {
                core: Arc::new(FakeCore::default()),
                pack: Arc::new(pack::NativePackIo),
            },
        },
    );
    app.show().unwrap();
    let _desktop = crate::desktop::tests::connect_ready(&app, core.clone()).await;
    let w = app.global::<WizardModel>();
    let i = app.global::<ImportModel>();
    let nav = app.global::<Nav>();
    let backup = app.global::<crate::ServerBackupsModel>();
    w.invoke_open("fabric".into());
    until("wizard ready", || w.get_ready()).await;
    w.set_name("Draft name".into());
    w.invoke_version_edited("1.21.1".into());
    w.invoke_loader_edited("0.16.10".into());
    w.set_accept_eula(true);
    w.set_custom_version_open(true);
    let pick_button = || {
        ElementHandle::find_by_element_id(&app, "WizardScreen::import-server")
            .next()
            .unwrap()
    };
    pick_button().invoke_accessible_default_action();
    let pick = choices.recv().await.unwrap();
    assert_eq!(nav.get_current_screen(), "wizard");
    assert!(!pick_button().accessible_enabled().unwrap());
    pick.send(None).unwrap();
    until("cancel acknowledgement", || !w.get_import_picking()).await;
    assert_eq!(nav.get_current_screen(), "wizard");
    assert_eq!(w.get_name(), "Draft name");
    assert_eq!(w.get_loader_version(), "0.16.10");
    pick_button().invoke_accessible_default_action();
    let hidden_reply = choices.recv().await.unwrap();
    let desktop = app.global::<crate::DesktopModel>();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert!(!desktop.get_window_visible());
    assert!(
        !w.get_import_picking(),
        "successful native close revokes now"
    );
    w.invoke_pick_import();
    assert!(!w.get_import_picking(), "hidden Wizard refuses admission");
    let _ = choices.try_recv().unwrap_err();
    desktop.invoke_show();
    assert!(desktop.get_window_visible());
    w.invoke_pick_import();
    let newer = choices.recv().await.unwrap();
    let expected = controller.session().wizard_pick_replies + 1;
    hidden_reply
        .send(Some(root.path().join("hidden-late.zip")))
        .unwrap();
    until("hidden stale reply delivered", || {
        controller.session().wizard_pick_replies == expected
    })
    .await;
    assert!(
        w.get_import_picking(),
        "old result did not clear the new picker"
    );
    assert_eq!(nav.get_current_screen(), "wizard");
    assert!(w.get_accept_eula() && w.get_custom_version_open());
    newer.send(None).unwrap();
    until("new picker acknowledge", || !w.get_import_picking()).await;
    pick_button().invoke_accessible_default_action();
    let stale = choices.recv().await.unwrap();
    // ABA navigation without a new wizard generation. Wait for the real
    // acknowledgement and then verify the old result cannot route.
    nav.invoke_show_screen("servers".into());
    nav.invoke_show_screen("wizard".into());
    stale
        .send(Some(root.path().join("never-read.zip")))
        .unwrap();
    until("stale completion", || !w.get_import_picking()).await;
    assert_eq!(nav.get_current_screen(), "wizard");
    pick_button().invoke_accessible_default_action();
    let blocked = choices.recv().await.unwrap();
    backup.set_restore_warning("test guard".into());
    blocked
        .send(Some(root.path().join("never-read.zip")))
        .unwrap();
    until("warning at publication", || !w.get_import_picking()).await;
    assert_eq!(nav.get_current_screen(), "wizard");
    i.invoke_open();
    w.invoke_back();
    assert_eq!(nav.get_current_screen(), "wizard");
    backup.set_restore_warning("".into());
    // Path may not even exist yet. No inspector worker, FS access or
    // install is admitted simply by picking a path.
    let path = root.path().join("picked.mrpack");
    pick_button().invoke_accessible_default_action();
    choices
        .recv()
        .await
        .unwrap()
        .send(Some(path.clone()))
        .unwrap();
    until("selected review ready", || {
        nav.get_current_screen() == "import" && i.get_ready()
    })
    .await;
    assert!(i.get_from_wizard());
    assert_eq!(i.get_path(), path.to_string_lossy().as_ref());
    assert!(i.get_summary().is_empty());
    assert!(!controller.session().inspection_worker);
    assert!(!i.get_accept_eula());
    i.invoke_submit();
    assert!(!i.get_busy());
    assert!(i.get_error().contains("EULA"));
    assert!(core.jobs.is_empty());
    {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file(
            "modrinth.index.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(br#"{"formatVersion":1,"game":"minecraft","name":"Picker review","dependencies":{"minecraft":"1.21.1"},"files":[]}"#).unwrap();
        zip.finish().unwrap();
    }
    i.invoke_inspect();
    until("offline inspection of picked file", || !i.get_inspecting()).await;
    assert!(!i.get_summary().is_empty(), "{}", i.get_error());
    assert!(!i.get_accept_eula() && core.jobs.is_empty());
    i.invoke_pick_file();
    let late_review_picker = choices.recv().await.unwrap();
    i.invoke_back();
    late_review_picker
        .send(Some(root.path().join("late.zip")))
        .unwrap();
    assert_eq!(nav.get_current_screen(), "wizard");
    assert_eq!(w.get_core(), "fabric");
    assert_eq!(w.get_name(), "Draft name");
    assert_eq!(w.get_loader_version(), "0.16.10");
    assert!(w.get_accept_eula() && w.get_custom_version_open());
    i.invoke_open();
    until("direct review ready", || i.get_ready()).await;
    assert!(!i.get_from_wizard());
    assert!(i.get_path().is_empty());
    assert_eq!(
        std::fs::read_dir(root.path()).unwrap().count(),
        1,
        "only the picked fixture exists"
    );
    i.invoke_back();
    assert_eq!(nav.get_current_screen(), "servers");
    app.hide().unwrap();
}

fn wizard_key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}

// Only public testing handles/pointer/keyboard. Reveal the actual row, not an
// off-window target; this helper makes no keyboard-focus-reveal assertions.
async fn focus_wizard_row(app: &AppWindow, name: &str) -> i_slint_backend_testing::ElementHandle {
    use i_slint_backend_testing::ElementHandle;
    let body = ElementHandle::find_by_element_id(app, "WizardScreen::body")
        .next()
        .unwrap();
    let wheel = |delta_y| {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(
                    body.absolute_position().x + 8.,
                    body.absolute_position().y + body.size().height / 2.,
                ),
                delta_x: 0.,
                delta_y,
            })
    };
    wheel(10000.);
    for _ in 0..16 {
        if let Some(row) =
            ElementHandle::find_by_element_id(app, &format!("WizardScreen::{name}")).next()
        {
            wheel(body.absolute_position().y + 8. - row.absolute_position().y);
            row.single_click(slint::platform::PointerEventButton::Left)
                .await;
            return row;
        }
        wheel(-250.);
    }
    panic!("missing Wizard row {name}");
}

async fn controlled_wizard_ordering(
    app: &AppWindow,
    controller: &Controller,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<CatalogCall>,
) {
    let w = app.global::<WizardModel>();
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    w.invoke_core_edited("fabric".into());
    let versions = rx.recv().await.unwrap();
    assert_eq!(versions.core, "fabric");
    versions.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
    let stale = rx.recv().await.unwrap();
    assert_eq!(stale.mc.as_deref(), Some("1.21.1"));
    w.set_custom_version_open(true);
    w.set_custom_loader_open(true);
    w.set_manual_java_open(true);
    w.set_java_touched(false);
    let version = focus_wizard_row(app, "version").await;
    let edit = controller.session().version_edit;
    version.set_accessible_value("1.20.1");
    assert_eq!(
        controller.session().version_edit,
        edit + 1,
        "one accessibility intent"
    );
    assert_eq!(w.get_java_major(), "17");
    assert!(!w.get_java_touched());
    let loader = focus_wizard_row(app, "loader").await;
    loader.set_accessible_value("manual-new-loader");
    let current = rx.recv().await.unwrap();
    assert_eq!(current.mc.as_deref(), Some("1.20.1"));
    assert!(w.get_loading_loaders());
    until("obsolete loader future dropped", || stale.reply.is_closed()).await;
    assert!(stale
        .reply
        .send(Ok(vec!["unsafe-old-A-loader".into()]))
        .is_err());
    current
        .reply
        .send(Ok(vec!["catalog-loader".into()]))
        .unwrap();
    until("current catalog settles", || !w.get_loading_loaders()).await;
    assert_eq!(
        w.get_loader_version(),
        "manual-new-loader",
        "late auto result never clobbers manual selection"
    );
    // Native typing, not direct property assignment, sees the old MC value.
    let version = focus_wizard_row(app, "version").await;
    let edit = controller.session().version_edit;
    let loader_edit = controller.session().loader_edit;
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    wizard_key(app, "a");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    wizard_key(app, "1.21.1");
    assert_eq!(w.get_mc_version(), "1.21.1");
    assert_eq!(version.accessible_value().unwrap(), "1.21.1");
    assert_eq!(
        controller.session().version_edit,
        edit + 1,
        "one native intent"
    );
    assert!(
        w.get_loading_loaders(),
        "new intent automatically loads compatible builds"
    );
    assert_eq!(w.get_loaders().row_count(), 0);
    assert_eq!(w.get_loader_version(), "");
    assert_eq!(
        controller.session().loader_edit,
        loader_edit,
        "programmatic loader clearing is not a user edit"
    );
    assert_eq!(
        w.get_java_major(),
        "21",
        "untouched recommendation still follows version"
    );
    until("open cleared loader sync", || {
        loader.accessible_value().as_deref() == Some("")
    })
    .await;
    let java = focus_wizard_row(app, "java").await;
    until("open Java recommendation sync", || {
        java.accessible_value().as_deref() == Some("21")
    })
    .await;
    java.set_accessible_value("99");
    assert!(w.get_java_touched());
    let current = rx.recv().await.unwrap();
    w.invoke_version_edited("1.21.1".into());
    w.invoke_load_loaders();
    current.reply.send(Ok(vec!["new-loader".into()])).unwrap();
    until("deduplicated loader", || !w.get_loading_loaders()).await;
    assert_eq!(w.get_loader_version(), "new-loader");
    assert!(
        rx.try_recv().is_err(),
        "same selection and repeated load do not duplicate in-flight catalogs"
    );
    // Restore native version-choice/Home A→B→A and the retained open editors.
    // Automatic policy now aborts futures, instead of delivering stale results.
    w.invoke_load_loaders();
    let obsolete_a = current_loader(rx, "fabric", "1.21.1").await;
    let version = focus_wizard_row(app, "version").await;
    let request = controller.session().loaders;
    let edit = controller.session().version_edit;
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    wizard_key(app, "a");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    wizard_key(app, "1.20.1");
    assert_eq!(controller.session().version_edit, edit + 1);
    assert_eq!(
        controller.session().loaders,
        request + 3,
        "native intent cancels OLD request, replaces catalog owner, then starts the debounced request"
    );
    assert_eq!(w.get_mc_version(), "1.20.1");
    assert_eq!(w.get_loader_version(), "");
    assert_eq!(w.get_java_major(), "99");
    until("old A future dropped", || obsolete_a.reply.is_closed()).await;
    let loader = focus_wizard_row(app, "loader").await;
    loader.set_accessible_value("manual-B");
    w.set_versions(strings(vec!["1.21.1".into()]));
    focus_wizard_row(app, "version-choice").await;
    wizard_key(app, slint::platform::Key::Escape);
    let request = controller.session().loaders;
    let edit = controller.session().version_edit;
    wizard_key(app, slint::platform::Key::Home);
    assert_eq!(controller.session().version_edit, edit + 1);
    assert_eq!(
        controller.session().loaders,
        request + 3,
        "catalog intent compares OLD version, cancels it and starts a new automatic request"
    );
    assert_eq!(w.get_mc_version(), "1.21.1");
    assert_eq!(w.get_loader_version(), "");
    assert_eq!(
        w.get_java_major(),
        "99",
        "manual override survives recommendation"
    );
    until("catalog sync in original open editor", || {
        version.accessible_value().as_deref() == Some("1.21.1")
    })
    .await;
    assert!(version.is_valid());
    assert!(obsolete_a
        .reply
        .send(Ok(vec!["unsafe-old-A-loader".into()]))
        .is_err());
    let new_a = current_loader(rx, "fabric", "1.21.1").await;
    // Deliberately clearing an already-empty manual editor is still an intent.
    let loader = focus_wizard_row(app, "loader").await;
    loader.set_accessible_value("temporary");
    let edit = controller.session().loader_edit;
    loader.set_accessible_value("");
    assert_eq!(controller.session().loader_edit, edit + 1);
    new_a
        .reply
        .send(Ok(vec!["must-not-fill-cleared".into()]))
        .unwrap();
    until("clear preserved", || !w.get_loading_loaders()).await;
    assert_eq!(w.get_loader_version(), "");
    assert_eq!(loader.accessible_value().as_deref(), Some(""));
    // A short burst is coalesced to one compatible final loader request.
    // No yield between intents: all occur inside the 180ms debounce.
    for mc in ["1.20.2", "1.20.3", "1.21.2"] {
        w.invoke_version_edited(mc.into());
    }
    let burst = current_loader(rx, "fabric", "1.21.2").await;
    assert!(rx.try_recv().is_err(), "short burst has no catalog storm");
    burst.reply.send(Ok(vec!["burst-final".into()])).unwrap();
    until("burst result", || !w.get_loading_loaders()).await;
    assert_eq!(w.get_loader_version(), "burst-final");
    assert_eq!(w.get_java_major(), "99");
    assert!(rx.try_recv().is_err());
    // Restore this chain's explicit Java override; no change to later lifecycle tests.
    w.invoke_java_edited("25".into());
}
#[test]
fn dropping_inspection_driver_lifetime_cancels_the_owned_reader_token() {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let _lifetime = InspectionLifetime {
            cancel: cancel.clone(),
            armed: true,
        };
    }
    assert!(cancel.load(Ordering::Acquire));
    cancel.store(false, Ordering::Release);
    {
        let mut lifetime = InspectionLifetime {
            cancel: cancel.clone(),
            armed: true,
        };
        lifetime.armed = false;
    }
    assert!(!cancel.load(Ordering::Acquire));
}
#[tokio::test]
async fn dropping_catalog_session_aborts_and_drops_controlled_future() {
    struct Dropped(Option<tokio::sync::oneshot::Sender<()>>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }
    let (started, ready) = tokio::sync::oneshot::channel();
    let (dropped, finished) = tokio::sync::oneshot::channel();
    let job = tokio::spawn(async move {
        let _guard = Dropped(Some(dropped));
        started.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let mut session = Session::default();
    assert!(session.versions_job.replace(job.abort_handle()).is_none());
    ready.await.unwrap();
    drop(session);
    finished.await.unwrap();
    assert!(job.await.unwrap_err().is_cancelled());
}
fn assert_card_origins(app: &AppWindow, core: &CoreState, settings: &Settings) {
    let rows = app.global::<ServersModel>().get_items();
    let origins = core.card_origins.lock().unwrap();
    assert_eq!(
        rows.row_count(),
        origins.len(),
        "rows and origins installed together"
    );
    for row in rows.iter() {
        let origin = origins.get(row.id.as_str()).unwrap();
        let exact = runtime::ExactDirectory::open(settings, &row.id).unwrap();
        assert!(
            origin.as_ref() == &exact,
            "exact physical origin for {}",
            row.id
        );
    }
    let values = origins.values().collect::<Vec<_>>();
    for (i, a) in values.iter().enumerate() {
        for b in &values[i + 1..] {
            assert!(
                a.as_ref() != b.as_ref(),
                "different cards never share a physical origin"
            );
        }
    }
}

// Production name mutation deliberately fails closed outside Linux. Keep
// cross-platform publication/fence checks, but never assert unsupported writes.
#[cfg(target_os = "linux")]
async fn rename_just_published(
    app: &AppWindow,
    core: &CoreState,
    settings: &Settings,
    id: &str,
    name: &str,
) {
    use i_slint_backend_testing::ElementHandle;
    let path = settings.server_folder(id);
    fn files(
        root: &std::path::Path,
        dir: &std::path::Path,
        result: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                files(root, &entry.path(), result);
            } else {
                result.insert(
                    entry.path().strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(entry.path()).unwrap(),
                );
            }
        }
    }
    let mut before = std::collections::BTreeMap::new();
    files(&path, &path, &mut before);
    let original = manager::find_server(settings, id).unwrap();
    assert_card_origins(app, core, settings);
    let origin = core.card_origins.lock().unwrap().get(id).unwrap().clone();
    app.global::<crate::ServerView>().invoke_back();
    assert_eq!(app.get_current_screen(), "servers");
    // Native card action, not a replacement rename handler. No periodic refresh
    // is allowed to repair missing origins before this first pencil invocation.
    ElementHandle::find_by_element_id(app, "ServerCard::edit-name")
        .find(|e| {
            e.accessible_description()
                .is_some_and(|d| d.ends_with(original.name.as_str()))
        })
        .unwrap()
        .single_click(slint::platform::PointerEventButton::Left)
        .await;
    let m = app.global::<ServersModel>();
    assert!(
        m.get_rename_open(),
        "pencil must work immediately after commit publication"
    );
    until("fresh committed name baseline", || !m.get_rename_loading()).await;
    assert!(m.get_rename_ready(), "{}", m.get_rename_error());
    assert_eq!(m.get_rename_id(), id);
    m.set_rename_draft(name.into());
    m.invoke_save_name();
    until("immediate rename saved", || !m.get_rename_saving()).await;
    assert!(!m.get_rename_open(), "{}", m.get_rename_error());
    let mut after = std::collections::BTreeMap::new();
    files(&path, &path, &mut after);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (file, bytes) in &before {
        if file == std::path::Path::new("server.json") {
            let mut expected: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(expected["id"], id);
            expected["name"] = name.into();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&after[file]).unwrap(),
                expected
            );
        } else {
            assert_eq!(&after[file], bytes, "prior file preserved: {file:?}");
        }
    }
    assert_card_origins(app, core, settings);
    assert!(core.card_origins.lock().unwrap().get(id).unwrap().as_ref() == origin.as_ref());
    assert_eq!(
        m.get_items().iter().find(|r| r.id == id).unwrap().name,
        name
    );
    m.invoke_open_server(id.into());
    assert_eq!(app.get_current_screen(), "server");
}

pub(crate) async fn checks() {
    catalog_owner_drop_checks().await;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    std::fs::create_dir(&root).unwrap();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.to_string_lossy().into(),
        min_ram_default: 512,
        max_ram_default: 1024,
        notify_desktop: false,
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    let (_sink, _bridge) = crate::bridge::connect_with_settings(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: temp.path().join("settings.json"),
            autostart: Arc::new(DesktopAutostart {
                config_root: temp.path().join("xdg"),
                executable: temp.path().join("app"),
            }),
            discover: Arc::new(|| Box::pin(async { Vec::new() })),
            ..Default::default()
        },
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (jtx, mut jrx) = tokio::sync::mpsc::unbounded_channel();
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel();
    let fake = Arc::new(FakeCore::default());
    let controller = connect(
        &app,
        core.clone(),
        Dependencies {
            catalog: Arc::new(ControlledCatalog { sender: tx }),
            discover: Arc::new(move || {
                let (tx, rx) = tokio::sync::oneshot::channel();
                jtx.send(tx).unwrap();
                Box::pin(async { rx.await.unwrap_or_default() })
            }),
            picker: Arc::new(move || {
                let (tx, rx) = tokio::sync::oneshot::channel();
                ptx.send(tx).unwrap();
                Box::pin(async { rx.await.ok().flatten() })
            }),
            provision: provision::Dependencies {
                core: fake.clone(),
                pack: Arc::new(pack::NativePackIo),
            },
        },
    );
    app.show().unwrap();
    _bridge.stop_card_timer();
    // The startup scan is empty, so row_count cannot acknowledge it. Observe
    // its actual capture-boundary receipt before arming a later held refresh:
    // startup must never steal that barrier or repair origins in the test.
    until("initial empty inventory captured", || {
        core.refresh_delivery.completed() > 0
    })
    .await;
    let w = app.global::<WizardModel>();
    // Automatic intent policy, with deterministic controlled futures.
    // Delay settings readiness so a core edit cannot cause an old-core fetch.
    let settings_guard = core.settings.lock().await;
    w.invoke_open("paper".into());
    w.invoke_core_edited("vanilla".into());
    w.invoke_version_edited("typed-before-ready".into());
    assert!(rx.try_recv().is_err());
    drop(settings_guard);
    until("auto entry ready", || w.get_ready()).await;
    let auto = rx.recv().await.unwrap();
    assert_eq!(auto.core, "vanilla");
    assert!(auto.mc.is_none());
    w.invoke_java_edited("25".into());
    w.invoke_version_edited("typed-while-loading".into());
    auto.reply.send(Ok(vec!["26.1".into()])).unwrap();
    until("late auto result", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "typed-while-loading");
    assert_eq!(w.get_java_major(), "25");
    jrx.recv().await.unwrap().send(vec![]).unwrap();
    until("auto entry Java done", || !w.get_loading_java()).await;
    w.set_custom_version_open(true);
    w.set_manual_java_open(true);
    w.invoke_core_edited("fabric".into());
    let fabric = rx.recv().await.unwrap();
    assert_eq!(fabric.core, "fabric");
    let fabric_loader = rx.recv().await.unwrap();
    assert_eq!(fabric_loader.mc.as_deref(), Some("typed-while-loading"));
    w.invoke_snapshots_edited(true);
    until("snapshot invalidates old futures", || {
        fabric.reply.is_closed() && fabric_loader.reply.is_closed()
    })
    .await;
    let snapshots = rx.recv().await.unwrap();
    assert!(snapshots.snapshots);
    snapshots.reply.send(Ok(vec!["26.1".into()])).unwrap();
    let snapshots_loader = rx.recv().await.unwrap();
    snapshots_loader
        .reply
        .send(Ok(vec!["0.16.10".into()]))
        .unwrap();
    until("snapshots settle", || {
        !w.get_loading_versions() && !w.get_loading_loaders()
    })
    .await;
    assert_eq!(w.get_mc_version(), "typed-while-loading");
    w.invoke_back();
    w.invoke_open("paper".into());
    until("second auto ready", || w.get_ready()).await;
    let auto = rx.recv().await.unwrap();
    auto.reply.send(Err("injected offline".into())).unwrap();
    until("auto failure", || !w.get_loading_versions()).await;
    assert!(!w.get_busy());
    assert!(!w.get_error().is_empty());
    w.invoke_version_edited("manual-retry".into());
    w.invoke_load_versions();
    let retry = rx.recv().await.unwrap();
    retry.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
    until("manual retry", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "manual-retry");
    assert!(
        rx.try_recv().is_err(),
        "manual retry does not overwrite the selected value"
    );
    jrx.recv().await.unwrap().send(vec![]).unwrap();
    w.invoke_back();
    w.invoke_open("velocity".into());
    until("wizard settings", || w.get_ready()).await;
    assert_eq!(app.get_wizard_core(), "velocity");
    assert!(!app.get_wizard_eula());
    assert_eq!(w.get_min_ram(), "512");
    let entry = rx.recv().await.unwrap();
    assert_eq!(entry.core, "velocity");
    assert!(entry.mc.is_none(), "entry fetches versions, not loaders");
    entry.reply.send(Ok(vec!["3.4.0".into()])).unwrap();
    until("entry catalog", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "3.4.0");
    assert!(rx.try_recv().is_err(), "exactly one entry catalog request");
    assert!(!w.get_custom_version_open());
    assert!(!w.get_manual_java_open());
    w.set_custom_version_open(true);
    w.set_manual_java_open(true);
    w.invoke_java_edited("25".into());
    let java_reply = jrx.recv().await.unwrap();
    java_reply
        .send(vec![JavaInstall {
            major: 17,
            path: "fixture-not-run".into(),
            vendor: "fixture".into(),
            source: "injected".into(),
        }])
        .unwrap();
    until("java", || !w.get_loading_java()).await;
    assert_eq!(app.get_wizard_java(), "25");
    assert!(app.get_wizard_java_touched());
    controlled_wizard_ordering(&app, &controller, &mut rx).await;
    for core_name in provision::CORES {
        let changed = w.get_core() != core_name;
        w.invoke_core_edited(core_name.into());
        if changed {
            assert!(!w.get_custom_version_open());
            assert!(!w.get_custom_loader_open());
            let versions = rx.recv().await.unwrap();
            assert_eq!(versions.core, core_name);
            versions.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
            until("core versions", || !w.get_loading_versions()).await;
        }
        assert!(
            w.get_manual_java_open(),
            "core edit doesn't discard a Java override disclosure"
        );
        assert_eq!(app.get_wizard_core(), core_name);
        w.invoke_version_edited("custom-offline-pre3".into());
        assert_eq!(w.get_mc_version(), "custom-offline-pre3");
        assert_eq!(w.get_java_major(), "25");
        if catalog::needs_loader(core_name) {
            let loaders = current_loader(&mut rx, core_name, "custom-offline-pre3").await;
            assert_eq!(loaders.core, core_name);
            assert_eq!(loaders.mc.as_deref(), Some("custom-offline-pre3"));
            loaders
                .reply
                .send(Ok(vec!["manual-loader".into()]))
                .unwrap();
            until("per core loaders", || !w.get_loading_loaders()).await;
        }
    }
    assert!(
        rx.try_recv().is_err(),
        "one catalog for each accepted core/version intent, none left pending"
    );
    for kind in ["fabric", "quilt", "forge", "neoforge"] {
        w.invoke_core_edited(kind.into());
        let versions = rx.recv().await.unwrap();
        assert_eq!(versions.core, kind);
        versions.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
        until("loader core versions", || !w.get_loading_versions()).await;
        w.invoke_version_edited("1.21.1".into());
        w.invoke_load_loaders();
        let selected = current_loader(&mut rx, kind, "1.21.1").await;
        assert_eq!(selected.core, kind);
        assert_eq!(selected.mc.as_deref(), Some("1.21.1"));
        selected
            .reply
            .send(Ok(vec!["fixture-first".into(), "fixture-selected".into()]))
            .unwrap();
        until("each supported loader catalog", || !w.get_loading_loaders()).await;
        w.invoke_loader_edited("fixture-selected".into());
        assert_eq!(w.get_loader_version(), "fixture-selected");
        w.invoke_version_edited("1.21.2".into());
        assert!(
            w.get_loader_version().is_empty(),
            "new game version invalidates {kind} loader"
        );
        let next = current_loader(&mut rx, kind, "1.21.2").await;
        assert_eq!(next.mc.as_deref(), Some("1.21.2"));
        next.reply.send(Ok(vec!["new-compatible".into()])).unwrap();
        until("version change automatic loader", || {
            !w.get_loading_loaders()
        })
        .await;
    }
    w.set_name("UI fixture".into());
    w.invoke_submit();
    assert!(w.get_error().contains("EULA"));
    assert_eq!(fake.calls.load(Ordering::Acquire), 0);
    assert!(!w.get_busy());
    assert_eq!(w.get_name(), "UI fixture");
    w.invoke_core_edited("paper".into());
    w.invoke_load_versions();
    let obsolete = rx.recv().await.unwrap();
    assert_eq!(obsolete.core, "paper");
    w.invoke_core_edited("vanilla".into());
    let no_snapshots = rx.recv().await.unwrap();
    w.invoke_snapshots_edited(true);
    w.invoke_load_versions();
    let current = rx.recv().await.unwrap();
    assert!(current.snapshots);
    assert_eq!(current.core, "vanilla");
    until("snapshot cancels prior versions", || {
        no_snapshots.reply.is_closed()
    })
    .await;
    w.invoke_version_edited("26.1-custom".into());
    current
        .reply
        .send(Ok(vec!["1.9".into(), "26.1".into(), "1.21.1".into()]))
        .unwrap();
    until("catalog", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "26.1-custom");
    assert_eq!(w.get_versions().row_data(0).unwrap(), "26.1");
    until("core switch drops prior catalog", || {
        obsolete.reply.is_closed()
    })
    .await;
    assert!(obsolete.reply.send(Ok(vec!["obsolete".into()])).is_err());
    turn().await;
    assert_eq!(w.get_versions().row_count(), 3);
    w.invoke_load_versions();
    let cleared = rx.recv().await.unwrap();
    w.invoke_version_edited("temporary".into());
    w.invoke_version_edited("".into());
    cleared.reply.send(Ok(vec!["26.1".into()])).unwrap();
    until("cleared custom version", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "");
    w.invoke_core_edited("fabric".into());
    let fabric_versions = rx.recv().await.unwrap();
    fabric_versions
        .reply
        .send(Ok(vec!["1.21.1".into()]))
        .unwrap();
    until("fabric versions before manual", || {
        !w.get_loading_versions()
    })
    .await;
    w.invoke_version_edited("1.21.1".into());
    w.invoke_load_loaders();
    let old_loader = rx.recv().await.unwrap();
    assert_eq!(old_loader.mc.as_deref(), Some("1.21.1"));
    w.invoke_version_edited("1.20.1".into());
    w.invoke_load_loaders();
    let new_loader = rx.recv().await.unwrap();
    new_loader.reply.send(Ok(vec!["0.16.10".into()])).unwrap();
    until("loaders", || !w.get_loading_loaders()).await;
    until("version change drops old loader future", || {
        old_loader.reply.is_closed()
    })
    .await;
    assert!(old_loader.reply.send(Ok(vec!["wrong-mc".into()])).is_err());
    turn().await;
    assert_eq!(w.get_loader_version(), "0.16.10");
    let gate = Gate::new();
    *fake.gate.lock().unwrap() = Some(gate.clone());
    w.invoke_core_edited("paper".into());
    let pending_versions = rx.recv().await.unwrap();
    w.invoke_suspend_catalogs();
    until("hide drops pending catalog", || {
        pending_versions.reply.is_closed()
    })
    .await;
    assert!(!w.get_loading_versions());
    w.invoke_load_versions();
    let resumed = rx.recv().await.unwrap();
    resumed.reply.send(Ok(vec!["1.21.1".into()])).unwrap();
    until("retry after hide", || !w.get_loading_versions()).await;
    w.invoke_version_edited("1.21.1".into());
    w.set_accept_eula(true);
    w.invoke_submit();
    until("installer barrier", || gate.entered.available_permits() > 0).await;
    assert!(w.get_busy());
    assert!(core.process.has_operations());
    let current_job = w.get_job_id().to_string();
    controller.progress("other-job", None, Some((100, 100, 99.)));
    controller.progress(&current_job, None, Some((50, 100, 50.)));
    until("correlated progress", || w.get_percent() == 50).await;
    w.invoke_back();
    app.global::<crate::SettingsModel>().invoke_open();
    app.global::<ServersModel>()
        .invoke_open_server("foreign".into());
    assert_eq!(app.get_current_screen(), "wizard");
    w.invoke_cancel_job();
    assert!(w.get_cancelling());
    assert!(w.get_busy());
    w.invoke_back();
    assert_eq!(app.get_current_screen(), "wizard");
    gate.release.add_permits(1);
    until("cancel finishes", || !w.get_busy()).await;
    assert!(w.get_error().contains("cancelled"));
    assert!(!core.process.has_operations());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    *fake.gate.lock().unwrap() = None;
    let (scanned, release_scan) = core.refresh_delivery.arm();
    let old_scan = crate::bridge::refresh_for_test(core.clone(), app.as_weak());
    scanned.await.unwrap();
    w.invoke_submit();
    until("creation routes after list", || {
        app.get_current_screen() == "server"
    })
    .await;
    let created = w.get_result_id();
    assert!(!created.is_empty());
    assert!(app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .any(|r| r.id == created));
    assert_eq!(app.global::<crate::ServerView>().get_server_id(), created);
    assert_eq!(
        app.global::<crate::ServerView>().get_active_tab(),
        "console"
    );
    let settings = core.settings.lock().await.clone();
    let meta = manager::find_server(&settings, &created).unwrap();
    assert_eq!(meta.java, 25);
    assert_eq!(meta.min_ram, 512);
    assert_eq!(meta.max_ram, 1024);
    let row = app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .find(|r| r.id == created)
        .unwrap();
    assert_eq!(
        row.name_initial,
        crate::server_card::name_initial(&meta.name)
    );
    assert_eq!(
        row.loader_version.as_str(),
        meta.loader_version.as_deref().unwrap_or_default()
    );
    #[cfg(target_os = "linux")]
    rename_just_published(
        &app,
        &core,
        &settings,
        &created,
        "Created renamed immediately",
    )
    .await;
    release_scan.send(()).unwrap();
    old_scan.await.unwrap();
    assert_card_origins(&app, &core, &settings);
    #[cfg(target_os = "linux")]
    assert!(app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .any(|r| r.id == created && r.name == "Created renamed immediately"));
    let meta = manager::find_server(&settings, &created).unwrap();
    // The same creation/import refresh path must also update existing rows
    // (not retain an old name/loader when preserving status/icon caches).
    let mut changed = meta.clone();
    changed.name = "сервер переименован".into();
    changed.loader_version = Some("0.16.10".into());
    manager::save_meta(&settings.server_folder(&created), &changed).unwrap();
    let snapshot = crate::bridge::scan_cards(&core).await.unwrap();
    assert!(crate::bridge::publish_created_cards(&app, &core, snapshot));
    let updated = app
        .global::<ServersModel>()
        .get_items()
        .row_data(0)
        .unwrap();
    assert_eq!(updated.name_initial, "С");
    assert_eq!(updated.name, "сервер переименован");
    assert_eq!(updated.loader_version, "0.16.10");
    assert_eq!(updated.status, row.status);
    manager::save_meta(&settings.server_folder(&created), &meta).unwrap();
    let snapshot = crate::bridge::scan_cards(&core).await.unwrap();
    assert!(crate::bridge::publish_created_cards(&app, &core, snapshot));
    // Offline inspector and chooser completion use genuine ZIP/filesystem work.
    app.global::<crate::ServerView>().invoke_back();
    let import = app.global::<ImportModel>();
    import.invoke_open();
    until("import settings", || import.get_ready()).await;
    assert!(!import.get_accept_eula());
    let archive = temp.path().join("pack.any-extension");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    use std::io::Write;
    zip.start_file(
        "modrinth.index.json",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(br#"{"formatVersion":1,"game":"minecraft","name":"Offline import","dependencies":{"minecraft":"1.21.1"},"files":[]}"#).unwrap();
    zip.start_file(
        "server-overrides/server.properties",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"motd=provided-by-pack\n").unwrap();
    zip.finish().unwrap();
    import.invoke_pick_file();
    let picker = prx.recv().await.unwrap();
    import.invoke_path_edited(archive.to_string_lossy().into_owned().into());
    picker
        .send(Some(temp.path().join("late-wrong.zip")))
        .unwrap();
    turn().await;
    assert_eq!(import.get_path(), archive.to_string_lossy().as_ref());
    // Hold only the genuine settings-read boundary: the first production
    // inspector waits here while edits replace the single pending request.
    // No fake prepare/ZIP handler or alternate planning implementation.
    let settings_guard = core.settings.lock().await;
    import.invoke_inspect();
    until("inspection driver admitted", || {
        let s = controller.session();
        s.inspection_worker && s.pending_inspection.is_none()
    })
    .await;
    let first = controller.session().inspection_cancel.clone().unwrap();
    import.invoke_path_edited(
        temp.path()
            .join("obsolete-never-opened.zip")
            .to_string_lossy()
            .into_owned()
            .into(),
    );
    assert!(first.load(Ordering::Acquire));
    import.invoke_inspect();
    let pending = controller.session().inspection_cancel.clone().unwrap();
    import.invoke_path_edited(archive.to_string_lossy().into_owned().into());
    assert!(pending.load(Ordering::Acquire));
    import.invoke_inspect();
    assert_eq!(
        controller
            .session()
            .pending_inspection
            .as_ref()
            .unwrap()
            .path,
        archive
    );
    assert!(controller.session().inspection_worker);
    drop(settings_guard);
    until("offline inspect", || !import.get_inspecting()).await;
    assert!(import.get_error().is_empty(), "{}", import.get_error());
    assert!(import.get_summary().contains("Modrinth"));
    assert!(!import.get_summary().contains("late-wrong"));
    assert!(!controller.session().inspection_worker);
    // Back/new form cancels the same active token, without releasing worker
    // admission early or allowing an obsolete completion into the new draft.
    let settings_guard = core.settings.lock().await;
    import.invoke_inspect();
    until("second inspector admitted", || {
        let s = controller.session();
        s.inspection_worker && s.pending_inspection.is_none()
    })
    .await;
    let abandoned = controller.session().inspection_cancel.clone().unwrap();
    import.invoke_back();
    assert!(abandoned.load(Ordering::Acquire));
    assert!(!import.get_inspecting());
    assert_eq!(app.get_current_screen(), "servers");
    import.invoke_open();
    assert!(import.get_path().is_empty());
    assert!(!import.get_inspecting());
    drop(settings_guard);
    until("abandoned inspector settled", || {
        import.get_ready() && !controller.session().inspection_worker
    })
    .await;
    import.invoke_path_edited(archive.to_string_lossy().into_owned().into());
    let calls = fake.calls.load(Ordering::Acquire);
    import.invoke_submit();
    assert!(import.get_error().contains("EULA"));
    assert_eq!(fake.calls.load(Ordering::Acquire), calls);
    import.set_accept_eula(true);
    let (scanned, release_scan) = core.refresh_delivery.arm();
    let old_scan = crate::bridge::refresh_for_test(core.clone(), app.as_weak());
    scanned.await.unwrap();
    import.invoke_submit();
    until("import success", || app.get_current_screen() == "server").await;
    let imported = import.get_result_id();
    let imported_meta = manager::find_server(&settings, &imported).unwrap();
    let imported_row = app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .find(|r| r.id == imported)
        .unwrap();
    assert_eq!(
        imported_row.name_initial,
        crate::server_card::name_initial(&imported_meta.name)
    );
    assert_eq!(
        imported_row.loader_version.as_str(),
        imported_meta.loader_version.as_deref().unwrap_or_default()
    );
    assert!(app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .any(|r| r.id == imported));
    assert_eq!(
        std::fs::read_to_string(root.join(imported.as_str()).join("server.properties")).unwrap(),
        "motd=provided-by-pack\n"
    );
    #[cfg(target_os = "linux")]
    rename_just_published(
        &app,
        &core,
        &settings,
        &imported,
        "Imported renamed immediately",
    )
    .await;
    release_scan.send(()).unwrap();
    old_scan.await.unwrap();
    assert_card_origins(&app, &core, &settings);
    #[cfg(target_os = "linux")]
    assert!(app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .any(|r| r.id == imported && r.name == "Imported renamed immediately"));
    // Actual artifact export through its production callback and reservation.
    app.global::<crate::ServerView>()
        .invoke_select_tab("config".into());
    until("config ready", || app.get_config_ready()).await;
    app.global::<crate::ConfigModel>()
        .invoke_raw_edited("motd=unsaved-export-draft\n".into());
    assert!(app.get_config_dirty());
    let artifacts = root.join(imported.as_str()).join("mods");
    std::fs::create_dir(&artifacts).unwrap();
    std::fs::write(artifacts.join("fixture.jar.disabled"), jar()).unwrap();
    app.global::<ExportModel>().invoke_export(imported.clone());
    until("export", || !app.global::<ExportModel>().get_busy()).await;
    assert!(
        app.get_export_error().is_empty(),
        "{}",
        app.get_export_error()
    );
    assert_eq!(app.get_export_files(), 1);
    assert!(
        app.get_config_dirty(),
        "artifact export must not discard Config's draft"
    );
    assert!(PathBuf::from(app.get_export_result_path().as_str()).is_file());
    assert_eq!(app.get_current_screen(), "server");
    let index = pack::prepare(
        PathBuf::from(app.get_export_result_path().as_str()).as_path(),
        &settings,
    )
    .unwrap();
    assert_eq!(index.inspection.files, 1);
    assert!(!root.join(imported.as_str()).join("plugins").exists());
    core.directory_epoch.fetch_add(2, Ordering::AcqRel);
    app.global::<ExportModel>().invoke_export(imported.clone());
    assert!(app.get_export_error().contains("Settings changed"));
    assert!(!app.get_export_busy());
    assert_eq!(std::fs::read_dir(root.join("exports")).unwrap().count(), 1);
    app.hide().unwrap();
    creation_publication_fence_checks().await;
    eprintln!("stage5e production controllers: checks completed");
}

async fn creation_publication_fence_checks() {
    for kind in [Kind::Wizard, Kind::Import] {
        for stale in ["epoch", "revision", "ambiguous"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("servers");
            std::fs::create_dir_all(root.join("anchor")).unwrap();
            let settings = Settings {
                servers_dir: root.to_string_lossy().into(),
                min_ram_default: 512,
                max_ram_default: 1024,
                notify_desktop: false,
                ..Default::default()
            };
            let anchor = serde_json::json!({"id":"anchor","name":"Anchor","core":"vanilla","java":21,"mc_version":"1.21.1","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false});
            std::fs::write(
                root.join("anchor/server.json"),
                serde_json::to_vec(&anchor).unwrap(),
            )
            .unwrap();
            let core = Arc::new(CoreState::new(settings.clone()));
            let app = AppWindow::new().unwrap();
            let (_sink, bridge) = crate::bridge::connect_with_settings(
                &app,
                core.clone(),
                crate::settings_view::SettingsDependencies {
                    path: temp.path().join("unused-settings.json"),
                    autostart: Arc::new(DesktopAutostart {
                        config_root: temp.path().join("xdg"),
                        executable: temp.path().join("app"),
                    }),
                    discover: Arc::new(|| Box::pin(async { Vec::new() })),
                    ..Default::default()
                },
            );
            let (catalog, _rx) = tokio::sync::mpsc::unbounded_channel();
            let controller = connect(
                &app,
                core.clone(),
                Dependencies {
                    catalog: Arc::new(ControlledCatalog { sender: catalog }),
                    discover: Arc::new(|| Box::pin(async { vec![] })),
                    picker: Arc::new(|| Box::pin(async { None })),
                    provision: provision::Dependencies {
                        core: Arc::new(FakeCore::default()),
                        pack: Arc::new(pack::NativePackIo),
                    },
                },
            );
            app.show().unwrap();
            bridge.stop_card_timer();
            until("anchor inventory installed", || {
                app.global::<ServersModel>().get_items().row_count() == 1
            })
            .await;
            assert_card_origins(&app, &core, &settings);
            let origin = core
                .card_origins
                .lock()
                .unwrap()
                .get("anchor")
                .unwrap()
                .clone();
            let id = if kind == Kind::Wizard {
                "fence-create"
            } else {
                "fence-import"
            };
            if stale == "ambiguous" {
                std::fs::create_dir(root.join("shadow")).unwrap();
                let mut claim = anchor.clone();
                claim["id"] = id.into();
                std::fs::write(
                    root.join("shadow/server.json"),
                    serde_json::to_vec(&claim).unwrap(),
                )
                .unwrap();
            }
            let (captured, release) = core.provision_delivery.arm();
            if kind == Kind::Wizard {
                let w = app.global::<WizardModel>();
                w.invoke_open("paper".into());
                until("fenced Create baseline", || w.get_ready()).await;
                w.set_name("Fence Create".into());
                w.invoke_version_edited("1.21.1".into());
                w.set_accept_eula(true);
                w.invoke_submit();
                assert!(w.get_busy(), "{}", w.get_error());
            } else {
                let archive = temp.path().join("pack.zip");
                let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
                use std::io::Write;
                zip.start_file(
                    "modrinth.index.json",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
                zip.write_all(br#"{"formatVersion":1,"game":"minecraft","name":"Fence Import","dependencies":{"minecraft":"1.21.1"},"files":[]}"#).unwrap();
                zip.finish().unwrap();
                let i = app.global::<ImportModel>();
                i.invoke_open();
                until("fenced Import baseline", || i.get_ready()).await;
                i.invoke_path_edited(archive.to_string_lossy().into_owned().into());
                i.set_name("Fence Import".into());
                i.set_accept_eula(true);
                i.invoke_submit();
                assert!(i.get_busy(), "{}", i.get_error());
            }
            tokio::time::timeout(Duration::from_secs(15), captured)
                .await
                .unwrap()
                .unwrap();
            let bytes = std::fs::read(root.join(id).join("server.json")).unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"],
                id
            );
            if stale == "epoch" {
                core.directory_epoch.fetch_add(1, Ordering::AcqRel);
            }
            if stale == "revision" {
                core.servers_revision.fetch_add(1, Ordering::AcqRel);
            }
            release.send(()).unwrap();
            until("fenced commit delivered", || !busy(&app)).await;
            assert_eq!(
                app.get_current_screen(),
                if kind == Kind::Wizard {
                    "wizard"
                } else {
                    "import"
                }
            );
            let rows = app.global::<ServersModel>().get_items();
            assert_eq!(rows.row_count(), 1);
            assert_eq!(rows.row_data(0).unwrap().id, "anchor");
            assert_card_origins(&app, &core, &settings);
            assert!(
                core.card_origins
                    .lock()
                    .unwrap()
                    .get("anchor")
                    .unwrap()
                    .as_ref()
                    == origin.as_ref()
            );
            assert_eq!(
                std::fs::read(root.join(id).join("server.json")).unwrap(),
                bytes
            );
            // A fresh explicit inventory can recover valid rows; ambiguous IDs
            // stay excluded on BOTH commit and periodic publication pathways.
            let snapshot = crate::bridge::scan_cards(&core).await.unwrap();
            assert!(crate::bridge::publish_created_cards(&app, &core, snapshot));
            assert_card_origins(&app, &core, &settings);
            assert_eq!(
                app.global::<ServersModel>()
                    .get_items()
                    .iter()
                    .any(|r| r.id == id),
                stale != "ambiguous"
            );
            if stale == "ambiguous" {
                crate::bridge::refresh_for_test(core.clone(), app.as_weak())
                    .await
                    .unwrap();
                assert_card_origins(&app, &core, &settings);
                assert!(!app
                    .global::<ServersModel>()
                    .get_items()
                    .iter()
                    .any(|r| r.id == id));
            }
            app.hide().unwrap();
            drop(controller);
        }
    }
}

async fn catalog_owner_drop_checks() {
    let root = tempfile::tempdir().unwrap();
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.path().to_string_lossy().into(),
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    app.global::<crate::ConfigModel>()
        .on_request_navigation(|_, _| true);
    let (sender, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let controller = connect(
        &app,
        core,
        Dependencies {
            catalog: Arc::new(ControlledCatalog { sender }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            picker: Arc::new(|| Box::pin(async { None })),
            provision: provision::Dependencies {
                core: Arc::new(FakeCore::default()),
                pack: Arc::new(pack::NativePackIo),
            },
        },
    );
    app.show().unwrap();
    let w = app.global::<WizardModel>();
    w.invoke_open("paper".into());
    until("owner catalog admission", || w.get_ready()).await;
    let pending = rx.recv().await.unwrap();
    drop(controller);
    until("owner Drop cancels catalog while window remains", || {
        pending.reply.is_closed()
    })
    .await;
    assert!(pending.reply.send(Ok(vec!["late".into()])).is_err());
    w.invoke_load_versions();
    assert!(rx.try_recv().is_err());
    app.hide().unwrap();
}
