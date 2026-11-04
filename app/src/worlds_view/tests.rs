//! Real production callbacks, pointer/key dispatch, fixture-only filesystem and
//! network/picker seams. Shares server_view's single testing-backend event loop.
use super::*;
use crate::{
    services::{autostart::DesktopAutostart, events::StderrSink},
    EditorModel, FilesModel, ServersModel,
};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    io::Write,
    sync::{atomic::AtomicUsize, Condvar},
    time::Instant,
};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, text: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, text)
        .next()
        .unwrap_or_else(|| panic!("missing label {text}"))
}
fn click_element(app: &AppWindow, e: ElementHandle) {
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
fn click(app: &AppWindow, id: &str) {
    click_element(app, element(app, id));
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn edit(app: &AppWindow, id: &str, text: &str) {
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
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timeout: {why}");
        turn().await;
    }
}
async fn settled(app: &AppWindow) {
    until("worlds settled", || {
        !app.get_worlds_loading()
            && !app.get_worlds_busy()
            && !app.get_worlds_settings_loading()
            && !app.get_worlds_installing()
    })
    .await;
    assert!(
        app.get_worlds_error().is_empty(),
        "{}",
        app.get_worlds_error()
    );
}
async fn open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    settled(app).await;
    assert!(app.get_worlds_ready());
}
fn metadata(root: &Path, id: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"core":"vanilla","java":21,"mc_version":"1.20.4","jar":"never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"auto_backup_days":0,"auto_backup_keep":0,"auto_start_on_boot":false,"auto_restart_on_crash":false,"schedule":[],"future":{"preserve":true}})).unwrap()).unwrap();
    for (world, seed) in [("world", i64::MIN + 1), ("second", i64::MAX)] {
        fs::create_dir_all(dir.join(world).join("region")).unwrap();
        fs::write(
            dir.join(world).join("level.dat"),
            world_config::tests::minimal(seed),
        )
        .unwrap();
        fs::write(dir.join(world).join("region/a.mca"), world).unwrap();
    }
    fs::write(dir.join("a.txt"), "original").unwrap();
}
fn pack_zip(path: &Path) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
    z.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
        .unwrap();
    z.write_all(b"{\"pack\":{\"pack_format\":15,\"description\":\"fixture\"}}")
        .unwrap();
    z.finish().unwrap();
}
#[derive(Default)]
struct Gate {
    entered: AtomicBool,
    released: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn wait(&self) {
        self.entered.store(true, Ordering::Release);
        let mut v = self.released.lock().unwrap();
        while !*v {
            let (next, timeout) = self.wake.wait_timeout(v, Duration::from_secs(30)).unwrap();
            assert!(!timeout.timed_out());
            v = next;
        }
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}
#[tokio::test]
async fn cancellation_keeps_world_admission_inside_blocking_work() {
    let t = tempfile::tempdir().unwrap();
    metadata(t.path(), "alpha");
    let settings = Settings {
        servers_dir: t.path().to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let gate = Arc::new(Gate::default());
    let c = WorldsController {
        weak: Weak::default(),
        core: core.clone(),
        deps: WorldsDependencies {
            before_work: {
                let gate = gate.clone();
                Arc::new(move || gate.wait())
            },
            ..Default::default()
        },
        data: Arc::default(),
    };
    let s = Scope {
        generation: 0,
        world_epoch: 0,
        epoch: 0,
        id: "alpha".into(),
        root: settings.server_folder("alpha"),
        settings: settings.clone(),
        world: "world".into(),
        mc: "1.20.4".into(),
        cancel: Arc::default(),
    };
    let job = tokio::spawn(async move {
        c.mutate(&s, true, |root| worlds::backup(root, "world"))
            .await
    });
    while !gate.entered.load(Ordering::Acquire) {
        tokio::task::yield_now().await;
    }
    assert!(core.process.busy("alpha"));
    assert!(crate::services::server::runtime::apply(
        &core.process,
        &settings,
        "alpha",
        "1.21.1".into(),
        None,
        Arc::new(StderrSink),
        Arc::new(crate::services::server::runtime::NativeVersionBackend)
    )
    .await
    .unwrap_err()
    .contains("being changed"));
    assert!(
        worlds::run(&core.process, &settings, "alpha", true, |root| {
            worlds::delete(root, "world")
        })
        .await
        .is_err()
    );
    assert!(
        crate::services::server::runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .is_err()
    );
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert!(process::start(
        Arc::new(StderrSink),
        core.ui_visible.clone(),
        &core.process,
        core.system.clone(),
        &settings,
        &meta,
        core.players.clone()
    )
    .await
    .unwrap_err()
    .contains("being changed"));
    let mut meta = meta;
    meta.auto_backup_days = 1;
    meta.auto_backup_keep = 1;
    manager::save_meta(&settings.server_folder("alpha"), &meta).unwrap();
    crate::app_core::auto_backup_tick(core.clone(), Arc::new(StderrSink))
        .await
        .unwrap();
    assert!(worlds::list_backups(&settings.server_folder("alpha")).is_empty());
    job.abort();
    let _ = job.await;
    assert!(core.process.busy("alpha"));
    gate.release();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while core.process.busy("alpha") {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::task::yield_now().await;
    }
    assert_eq!(
        worlds::list_backups(&settings.server_folder("alpha")).len(),
        1
    );
    // Running check is service-side too, independent of presentation state.
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "read x"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    core.process.running.lock().await.insert(
        "alpha".into(),
        process::RunningServer {
            pid: child.id().unwrap(),
            child,
            stdin,
            console: Arc::new(Mutex::new(crate::services::utils::RingBuffer::new(2))),
            started_at: Instant::now(),
        },
    );
    assert!(
        worlds::run(&core.process, &settings, "alpha", true, |root| {
            worlds::delete(root, "world")
        })
        .await
        .is_err()
    );
    let mut running = core.process.running.lock().await.remove("alpha").unwrap();
    running.child.kill().await.unwrap();
    running.child.wait().await.unwrap();
}
pub(crate) async fn checks() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("servers");
    fs::create_dir(&root).unwrap();
    for id in ["alpha", "beta"] {
        metadata(&root, id);
    }
    let settings = Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let zip = t.path().join("fixture.zip");
    pack_zip(&zip);
    let folder = t.path().join("folder-pack");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("pack.mcmeta"), "{}").unwrap();
    let (pick_tx, mut pick_rx) = tokio::sync::mpsc::unbounded_channel::<(
        bool,
        tokio::sync::oneshot::Sender<Option<String>>,
    )>();
    let (fetch_tx, mut fetch_rx) = tokio::sync::mpsc::unbounded_channel::<(
        String,
        tokio::sync::oneshot::Sender<Result<tempfile::NamedTempFile, String>>,
    )>();
    let (search_tx, mut search_rx) = tokio::sync::mpsc::unbounded_channel::<(
        String,
        String,
        tokio::sync::oneshot::Sender<Result<Vec<ModrinthProject>, String>>,
    )>();
    let gates = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let version_calls = Arc::new(AtomicUsize::new(0));
    let deps = WorldsDependencies {
        pick: Arc::new(move |folder| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            pick_tx.send((folder, tx)).unwrap();
            Box::pin(async move { rx.await.ok().flatten() })
        }),
        fetch: Arc::new(move |url, _cap| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            fetch_tx.send((url, tx)).unwrap();
            Box::pin(async move { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
        }),
        search: Arc::new(move |q, mc| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            search_tx.send((q, mc, tx)).unwrap();
            Box::pin(async move { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
        }),
        versions: {
            let calls = version_calls.clone();
            Arc::new(move |id, mc| {
                assert_eq!(id, "fixture-id");
                assert_eq!(mc, "1.20.4");
                calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {
                    Ok(vec![serde_json::from_value(serde_json::json!({"id":"v","date_published":"2026","game_versions":["1.20.4"],"loaders":["datapack"],"files":[{"filename":"modrinth.zip","url":"https://fixture.invalid/modrinth.zip","primary":true}]})).unwrap()])
                })
            })
        },
        before_work: {
            let gates = gates.clone();
            Arc::new(move || {
                let gate = gates.lock().unwrap().take();
                if let Some(g) = gate {
                    g.wait();
                }
            })
        },
    };
    let app = AppWindow::new().unwrap();
    let (_sink, _bridge) = crate::bridge::connect_with_worlds_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: t.path().join("settings.json"),
            autostart: Arc::new(DesktopAutostart {
                config_root: t.path().join("xdg"),
                executable: t.path().join("app"),
            }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            pick_folder: Arc::new(|_| Box::pin(async { None })),
        },
        crate::launch_view::LaunchDependencies {
            discover: Arc::new(|| Box::pin(async { vec![] })),
            ..Default::default()
        },
        crate::files_view::FilesDependencies {
            pick_files: Arc::new(|| Box::pin(async { None })),
            open_path: Arc::new(|_| Err("must not open OS programs".into())),
            before_work: Arc::new(|| {}),
        },
        deps,
    );
    app.show().unwrap();
    app.window().set_size(slint::LogicalSize::new(1500., 1400.));
    until("world cards", || app.get_server_count() == 2).await;
    // Initial load errors must be recoverable through the real Refresh button,
    // without navigating away or silently displaying default settings.
    fs::write(
        root.join("alpha/server.properties"),
        "level-name=../escape\n",
    )
    .unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    until("initial load error", || {
        !app.get_worlds_loading() && !app.get_worlds_error().is_empty()
    })
    .await;
    assert!(!app.get_worlds_ready());
    assert_eq!(
        element(&app, "WorldsTab::refresh").accessible_enabled(),
        Some(true)
    );
    fs::write(root.join("alpha/server.properties"), "level-name=world\n").unwrap();
    click(&app, "WorldsTab::refresh");
    settled(&app).await;
    assert!(app.get_worlds_ready());
    assert_eq!(app.get_worlds_count(), 2);
    click_element(&app, label(&app, "world"));
    settled(&app).await;
    assert_eq!(app.get_worlds_seed(), (i64::MIN + 1).to_string());
    assert_eq!(app.get_worlds_rule_count(), 2);
    assert_eq!(
        element(&app, "WorldsTab::apply-difficulty").accessible_enabled(),
        Some(false)
    );
    // Selection updates existing VecModel rows: pointer focus survives both
    // selected->unselected and keyboard->selected transitions.
    key(&app, " ");
    assert_eq!(app.get_worlds_selected(), "");
    key(&app, Key::Return);
    settled(&app).await;
    assert_eq!(app.get_worlds_selected(), "world");
    click_element(&app, label(&app, "Backup world"));
    settled(&app).await;
    assert_eq!(app.get_worlds_backup_count(), 1);
    click(&app, "WorldsTab::backups");
    until("backup metadata", || !app.get_worlds_auto_loading()).await;
    click(&app, "BackupsDialog::restore-target");
    let choice = ElementHandle::find_by_element_id(&app, "RestoreWorldPicker::choice")
        .find(|e| e.accessible_label().as_deref() == Some("second"))
        .expect("second world choice");
    choice.single_click(PointerEventButton::Left).await;
    assert_eq!(app.global::<WorldsModel>().get_restore_target(), "second");
    click(&app, "BackupsDialog::restore-target");
    let choice = ElementHandle::find_by_element_id(&app, "RestoreWorldPicker::choice")
        .find(|e| e.accessible_label().as_deref() == Some("world"))
        .expect("world choice");
    choice.single_click(PointerEventButton::Left).await;
    let original = fs::read(root.join("alpha/server.json")).unwrap();
    edit(&app, "BackupsDialog::auto-days", "bad");
    click(&app, "BackupsDialog::save-auto");
    assert!(!app.get_worlds_auto_error().is_empty());
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), original);
    edit(&app, "BackupsDialog::auto-days", "0");
    edit(&app, "BackupsDialog::auto-keep", "14");
    click(&app, "BackupsDialog::save-auto");
    until("auto saved", || !app.get_worlds_saving_auto()).await;
    assert!(app.get_worlds_auto_error().is_empty());
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert_eq!((meta.auto_backup_days, meta.auto_backup_keep), (0, 14));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(root.join("alpha/server.json")).unwrap()
        )
        .unwrap()["future"]["preserve"],
        true
    );
    click(&app, "BackupsDialog::close");
    click(&app, "WorldsTab::backups");
    until("reopened metadata", || !app.get_worlds_auto_loading()).await;
    assert_eq!(app.get_worlds_auto_days(), "0");
    assert_eq!(app.get_worlds_auto_keep(), "14");
    click(&app, "BackupsDialog::rename-backup");
    edit(&app, "WorldConfirmDialog::rename-name", "renamed");
    click(&app, "WorldConfirmDialog::cancel");
    assert_eq!(app.get_worlds_confirm_kind(), "");
    assert!(!root.join("alpha/backups/renamed.zip").exists());
    click(&app, "BackupsDialog::rename-backup");
    edit(&app, "WorldConfirmDialog::rename-name", "renamed");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(root.join("alpha/backups/renamed.zip").exists());
    fs::write(root.join("alpha/world/region/a.mca"), "changed").unwrap();
    click(&app, "BackupsDialog::restore-backup");
    assert!(app.get_worlds_confirm_target().contains("world"));
    click(&app, "WorldConfirmDialog::cancel");
    assert_eq!(
        fs::read(root.join("alpha/world/region/a.mca")).unwrap(),
        b"changed"
    );
    click(&app, "BackupsDialog::restore-backup");
    app.global::<WorldsModel>()
        .set_restore_target("second".into());
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert_eq!(
        fs::read(root.join("alpha/world/region/a.mca")).unwrap(),
        b"world"
    );
    assert_eq!(
        fs::read(root.join("alpha/second/region/a.mca")).unwrap(),
        b"second"
    );
    assert!(!root.join("alpha/level.dat").exists());
    click(&app, "BackupsDialog::delete-backup");
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root.join("alpha/backups/renamed.zip").exists());
    click(&app, "BackupsDialog::delete-backup");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/backups/renamed.zip").exists());
    click(&app, "BackupsDialog::close");
    click(&app, "WorldsTab::install-zip");
    let (folder_flag, reply) = pick_rx.recv().await.unwrap();
    assert!(!folder_flag);
    reply
        .send(Some(zip.to_string_lossy().into_owned()))
        .unwrap();
    until("picker closed", || !app.get_worlds_picking()).await;
    settled(&app).await;
    assert_eq!(app.get_worlds_pack_count(), 1);
    click(&app, "WorldsTab::toggle-pack");
    settled(&app).await;
    assert!(root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    click(&app, "WorldsTab::delete-pack");
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    click(&app, "WorldsTab::delete-pack");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    click(&app, "WorldsTab::install-folder");
    let (flag, reply) = pick_rx.recv().await.unwrap();
    assert!(flag);
    reply
        .send(Some(folder.to_string_lossy().into_owned()))
        .unwrap();
    until("folder picker", || !app.get_worlds_picking()).await;
    settled(&app).await;
    assert!(root
        .join("alpha/world/datapacks/folder-pack/pack.mcmeta")
        .exists());
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/url.zip",
    );
    click(&app, "WorldsTab::download");
    let (url, reply) = fetch_rx.recv().await.unwrap();
    assert!(url.ends_with("url.zip"));
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    settled(&app).await;
    assert!(root.join("alpha/world/datapacks/url.zip").exists());
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/cancelled.zip",
    );
    click(&app, "WorldsTab::download");
    let (_, late) = fetch_rx.recv().await.unwrap();
    click(&app, "WorldsTab::cancel-work");
    until("download cancelled", || !app.get_worlds_installing()).await;
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    let _ = late.send(Ok(tmp));
    assert!(!root.join("alpha/world/datapacks/cancelled.zip").exists());
    // A subsequent operation is not poisoned by the cancelled scope token.
    app.global::<WorldsModel>().invoke_refresh();
    settled(&app).await;
    click(&app, "WorldsTab::modrinth");
    edit(&app, "DatapackSearchDialog::query", "fixture");
    click(&app, "DatapackSearchDialog::search");
    let (q, mc, reply) = search_rx.recv().await.unwrap();
    assert_eq!((q.as_str(), mc.as_str()), ("fixture", "1.20.4"));
    reply.send(Ok(vec![serde_json::from_value(serde_json::json!({"project_id":"fixture-id","title":"Fixture Pack","description":"offline catalog seam","downloads":123,"icon_url":"https://fixture.invalid/icon.png"})).unwrap()])).unwrap();
    until("modrinth search", || !app.get_worlds_mr_searching()).await;
    assert_eq!(app.get_worlds_mr_count(), 1);
    let (icon_url, reply) = fetch_rx.recv().await.unwrap();
    assert!(icon_url.ends_with("icon.png"));
    let mut icon = tempfile::NamedTempFile::new().unwrap();
    let rgba = image::RgbaImage::from_raw(1, 1, vec![255, 0, 0, 255]).unwrap();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(icon.as_file_mut(), image::ImageFormat::Png)
        .unwrap();
    reply.send(Ok(icon)).unwrap();
    until("bounded decoded icon", || {
        app.global::<WorldsModel>()
            .get_mr_results()
            .row_data(0)
            .is_some_and(|r| r.icon.size().width == 1)
    })
    .await;
    click(&app, "DatapackSearchDialog::install");
    let (_, reply) = fetch_rx.recv().await.unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    settled(&app).await;
    assert_eq!(version_calls.load(Ordering::SeqCst), 1);
    assert!(root.join("alpha/world/datapacks/modrinth.zip").exists());
    click(&app, "DatapackSearchDialog::close");
    // A late result from an earlier search/dialog cannot replace a newer one.
    click(&app, "WorldsTab::modrinth");
    edit(&app, "DatapackSearchDialog::query", "old");
    click(&app, "DatapackSearchDialog::search");
    let (_, _, old) = search_rx.recv().await.unwrap();
    click(&app, "DatapackSearchDialog::close");
    click(&app, "WorldsTab::modrinth");
    edit(&app, "DatapackSearchDialog::query", "new");
    click(&app, "DatapackSearchDialog::search");
    let (_, _, new) = search_rx.recv().await.unwrap();
    new.send(Ok(vec![])).unwrap();
    until("new search complete", || !app.get_worlds_mr_searching()).await;
    old.send(Ok(vec![serde_json::from_value(
        serde_json::json!({"project_id":"old","title":"Old result"}),
    )
    .unwrap()]))
        .unwrap();
    turn().await;
    assert_eq!(app.get_worlds_mr_count(), 0);
    click(&app, "DatapackSearchDialog::close");
    // Actual process stdin path, not a replacement command callback.
    let marker = t.path().join("commands");
    let mut child = tokio::process::Command::new("sh")
        .args([
            "-c",
            "while IFS= read -r line; do printf '%s\\n' \"$line\" >> \"$1\"; done",
            "fixture",
        ])
        .arg(&marker)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    core.process.running.lock().await.insert(
        "alpha".into(),
        process::RunningServer {
            pid: child.id().unwrap(),
            child,
            stdin,
            console: Arc::new(Mutex::new(crate::services::utils::RingBuffer::new(4))),
            started_at: Instant::now(),
        },
    );
    app.global::<ServerView>().set_status("running".into());
    app.global::<WorldsModel>().set_difficulty("easy".into());
    click(&app, "WorldsTab::apply-difficulty");
    until("difficulty command", || {
        fs::read_to_string(&marker).is_ok_and(|s| s.contains("difficulty easy"))
    })
    .await;
    until("command completion", || !app.get_worlds_busy()).await;
    click_element(&app, label(&app, "Apply doDaylightCycle"));
    until("gamerule command", || {
        fs::read_to_string(&marker).is_ok_and(|s| s.contains("gamerule doDaylightCycle true"))
    })
    .await;
    until("rule completion", || !app.get_worlds_busy()).await;
    let mut process = core.process.running.lock().await.remove("alpha").unwrap();
    process.child.kill().await.unwrap();
    process.child.wait().await.unwrap();
    app.global::<ServerView>().set_status("stopped".into());
    // Per-world pending read and A->B->A reads cannot repopulate a new target.
    let gate = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(gate.clone());
    click_element(&app, label(&app, "second"));
    until("held settings", || gate.entered.load(Ordering::Acquire)).await;
    assert!(app.get_worlds_settings_loading());
    assert_eq!(app.get_worlds_seed(), "unknown");
    click_element(&app, label(&app, "world"));
    settled(&app).await;
    gate.release();
    turn().await;
    assert_eq!(app.get_worlds_seed(), (i64::MIN + 1).to_string());
    click(&app, "WorldsTab::install-zip");
    let (_, late) = pick_rx.recv().await.unwrap();
    open(&app, "beta").await;
    open(&app, "alpha").await;
    let _ = late.send(Some(zip.to_string_lossy().into_owned()));
    turn().await;
    assert!(!root.join("alpha/world/datapacks/fixture.zip").exists());
    assert!(!root.join("beta/world/datapacks/fixture.zip").exists());
    click_element(&app, label(&app, "world"));
    settled(&app).await;
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/late.zip",
    );
    click(&app, "WorldsTab::download");
    let (_, late) = fetch_rx.recv().await.unwrap();
    app.global::<ServerView>().invoke_back();
    open(&app, "alpha").await;
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    let _ = late.send(Ok(tmp));
    turn().await;
    assert!(!root.join("alpha/world/datapacks/late.zip").exists());
    // Files' existing dirty-navigation guard also protects the new tab.
    app.global::<ServerView>().invoke_select_tab("files".into());
    until("files load", || !app.get_files_loading()).await;
    app.global::<FilesModel>().invoke_open_entry("a.txt".into());
    until("editor load", || !app.get_editor_loading()).await;
    app.global::<EditorModel>().invoke_edited("draft".into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    assert_eq!(app.get_active_tab(), "files");
    assert!(app.get_editor_discard_open());
    app.global::<EditorModel>().invoke_cancel_discard();
    app.global::<EditorModel>().invoke_request_close();
    app.global::<EditorModel>().invoke_confirm_discard();
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    settled(&app).await;
    assert_eq!(fs::read(root.join("alpha/a.txt")).unwrap(), b"original");
    // Directory identity epoch invalidates picker even after A->B->A.
    click_element(&app, label(&app, "world"));
    settled(&app).await;
    click(&app, "WorldsTab::install-zip");
    let (_, late) = pick_rx.recv().await.unwrap();
    let next_root = t.path().join("next-servers");
    fs::create_dir(&next_root).unwrap();
    metadata(&next_root, "alpha");
    let mut next = settings.clone();
    next.servers_dir = next_root.to_string_lossy().into_owned();
    let autostart = Arc::new(DesktopAutostart {
        config_root: t.path().join("epoch-xdg"),
        executable: t.path().join("app"),
    });
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch-settings.json"),
        autostart.clone(),
        next,
        None,
        false,
    )
    .await
    .unwrap();
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch-settings.json"),
        autostart,
        settings.clone(),
        None,
        false,
    )
    .await
    .unwrap();
    let _ = late.send(Some(zip.to_string_lossy().into_owned()));
    until("epoch invalidated", || !app.get_worlds_picking()).await;
    assert!(!app.get_worlds_ready());
    assert!(!next_root.join("alpha/world/datapacks/fixture.zip").exists());
    open(&app, "alpha").await;
    click_element(&app, label(&app, "world"));
    settled(&app).await;
    click_element(&app, label(&app, "Delete world"));
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root.join("alpha/world").exists());
    click_element(&app, label(&app, "Delete world"));
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/world").exists());
    assert_eq!(app.get_worlds_selected(), "");
    assert!(root.join("alpha/second/level.dat").exists());
    assert!(core.process.running.lock().await.is_empty());
    app.hide().unwrap();
}
