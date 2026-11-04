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
pub(crate) async fn checks() {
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
    let w = app.global::<WizardModel>();
    w.invoke_open("velocity".into());
    until("wizard settings", || w.get_ready()).await;
    assert_eq!(app.get_wizard_core(), "velocity");
    assert!(!app.get_wizard_eula());
    assert_eq!(w.get_min_ram(), "512");
    assert!(rx.try_recv().is_err(), "opening must not fetch catalog");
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
    for core_name in provision::CORES {
        w.invoke_core_edited(core_name.into());
        assert_eq!(app.get_wizard_core(), core_name);
        w.invoke_version_edited("custom-offline-pre3".into());
        assert_eq!(w.get_mc_version(), "custom-offline-pre3");
        assert_eq!(w.get_java_major(), "25");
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
    w.invoke_snapshots_edited(true);
    w.invoke_load_versions();
    let current = rx.recv().await.unwrap();
    assert!(current.snapshots);
    assert_eq!(current.core, "vanilla");
    w.invoke_version_edited("26.1-custom".into());
    current
        .reply
        .send(Ok(vec!["1.9".into(), "26.1".into(), "1.21.1".into()]))
        .unwrap();
    until("catalog", || !w.get_loading_versions()).await;
    assert_eq!(w.get_mc_version(), "26.1-custom");
    assert_eq!(w.get_versions().row_data(0).unwrap(), "26.1");
    obsolete.reply.send(Ok(vec!["obsolete".into()])).unwrap();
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
    w.invoke_version_edited("1.21.1".into());
    w.invoke_load_loaders();
    let old_loader = rx.recv().await.unwrap();
    assert_eq!(old_loader.mc.as_deref(), Some("1.21.1"));
    w.invoke_version_edited("1.20.1".into());
    w.invoke_load_loaders();
    let new_loader = rx.recv().await.unwrap();
    new_loader.reply.send(Ok(vec!["0.16.10".into()])).unwrap();
    until("loaders", || !w.get_loading_loaders()).await;
    old_loader.reply.send(Ok(vec!["wrong-mc".into()])).unwrap();
    turn().await;
    assert_eq!(w.get_loader_version(), "0.16.10");
    let gate = Gate::new();
    *fake.gate.lock().unwrap() = Some(gate.clone());
    w.invoke_core_edited("paper".into());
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
    import.invoke_submit();
    until("import success", || app.get_current_screen() == "server").await;
    let imported = import.get_result_id();
    assert!(app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .any(|r| r.id == imported));
    assert_eq!(
        std::fs::read_to_string(root.join(imported.as_str()).join("server.properties")).unwrap(),
        "motd=provided-by-pack\n"
    );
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
    eprintln!("stage5e production controllers: checks completed");
}
