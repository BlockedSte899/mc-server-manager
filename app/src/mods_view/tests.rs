//! One extension of the unified production-controller event loop. Only external
//! catalog, media bytes and portal are substituted; all mutations/hashes/ZIPs,
//! admission, staging and model wiring below are the real production paths.
use super::*;
use crate::{
    services::{
        autostart::DesktopAutostart,
        server::mods::tests::{http_once, jar, metadata, version},
    },
    ServersModel,
};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    sync::{atomic::AtomicUsize, Condvar},
    time::Instant,
};
type Reply<T> = tokio::sync::oneshot::Sender<Result<T, String>>;
type Search = (String, String, String, String, Reply<Vec<Project>>);
type Gallery = (String, Reply<Vec<String>>);
struct Stub {
    search: tokio::sync::mpsc::UnboundedSender<Search>,
    gallery: tokio::sync::mpsc::UnboundedSender<Gallery>,
    version: Mutex<modrinth::ModrinthVersion>,
    calls: Mutex<Vec<String>>,
    unknown: AtomicBool,
    client_only: AtomicBool,
}
fn project(source: &str, id: &str) -> Project {
    Project {
        source: source.into(),
        id: id.into(),
        title: format!("Fixture {id}"),
        description: "Offline fixture catalog, no actual mod downloads".into(),
        downloads: 100,
        versions: "1.21.1".into(),
        server_support: "required".into(),
        icon: "https://fixture.invalid/icon.png".into(),
    }
}
impl Catalog for Stub {
    fn search(
        &self,
        source: String,
        q: String,
        mc: String,
        core: String,
        _key: String,
    ) -> Job<Result<Vec<Project>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.search.send((source, q, mc, core, tx)).unwrap();
        Box::pin(async { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
    }
    fn project(&self, id: String) -> Job<Result<Project, String>> {
        self.calls.lock().unwrap().push(format!("project:{id}"));
        let mut p = project("modrinth", &id);
        if self.client_only.load(Ordering::Acquire) {
            p.server_support = "unsupported".into();
        }
        Box::pin(async move { Ok(p) })
    }
    fn versions(
        &self,
        id: String,
        mc: String,
        loader: String,
    ) -> Job<Result<Vec<modrinth::ModrinthVersion>, String>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("versions:{id}:{mc}:{loader}"));
        let v = self.version.lock().unwrap().clone();
        Box::pin(async move { Ok(vec![v]) })
    }
    fn update(
        &self,
        hash: String,
        mc: String,
        loader: String,
    ) -> Job<Result<modrinth::ModrinthVersion, String>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("hash:{hash}:{mc}:{loader}"));
        let result = if self.unknown.load(Ordering::Acquire) {
            Err("Installed file is unknown to Modrinth; old file was not changed".into())
        } else {
            Ok(self.version.lock().unwrap().clone())
        };
        Box::pin(async move { result })
    }
    fn gallery(&self, p: Project, _key: String) -> Job<Result<Vec<String>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.gallery.send((p.key(), tx)).unwrap();
        Box::pin(async { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
    }
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn click_element(app: &AppWindow, e: ElementHandle) {
    let p = e.absolute_position();
    let s = e.size();
    let position = slint::LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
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
    slint::Timer::single_shot(Duration::from_millis(5), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(12), "timeout {why}");
        turn().await;
    }
}
async fn settled(app: &AppWindow) {
    until("mods settled", || {
        !app.get_mods_loading() && !app.get_mods_busy() && !app.get_mods_refreshing()
    })
    .await;
    turn().await;
}
async fn open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>().invoke_select_tab("mods".into());
    settled(app).await;
    assert!(app.get_mods_ready(), "{}", app.get_mods_error());
}
fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[255; 16])
            .unwrap();
    }
    bytes
}
struct Gate {
    entered: AtomicBool,
    release: Mutex<bool>,
    cv: Condvar,
}
impl Gate {
    fn new() -> Self {
        Self {
            entered: AtomicBool::new(false),
            release: Mutex::new(false),
            cv: Condvar::new(),
        }
    }
    fn wait(&self) {
        self.entered.store(true, Ordering::Release);
        let mut r = self.release.lock().unwrap();
        while !*r {
            r = self.cv.wait(r).unwrap();
        }
    }
    fn release(&self) {
        *self.release.lock().unwrap() = true;
        self.cv.notify_all();
    }
}
pub(crate) async fn checks() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("servers");
    fs::create_dir(&root).unwrap();
    for (id, core) in [
        ("alpha", "fabric"),
        ("beta", "paper"),
        ("plain", "vanilla"),
        ("proxy", "velocity"),
    ] {
        metadata(&root, id, core);
    }
    fs::write(root.join("alpha/a.txt"), "preserve editor").unwrap();
    fs::create_dir(root.join("alpha/world")).unwrap();
    fs::write(root.join("alpha/world/level.dat"), "unmodified world").unwrap();
    let local = t.path().join("local.jar");
    let icon = png();
    jar(
        &local,
        &[
            ("fabric.mod.json", br#"{"icon":"icon.png"}"#),
            ("icon.png", &icon),
        ],
    );
    let zip = t.path().join("artifact.zip");
    jar(&zip, &[("do-not-extract.txt", b"ZIP preserved")]);
    let download = t.path().join("download.jar");
    jar(&download, &[("fixture", b"remote new bytes")]);
    let (search_tx, mut search_rx) = tokio::sync::mpsc::unbounded_channel();
    let (gal_tx, mut gal_rx) = tokio::sync::mpsc::unbounded_channel();
    let (pick_tx, mut pick_rx) =
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<Option<String>>>();
    let stub = Arc::new(Stub {
        search: search_tx,
        gallery: gal_tx,
        version: Mutex::new(version(
            &download,
            "remote.jar",
            "https://fixture.invalid/mod.jar",
            "fabric",
        )),
        calls: Mutex::new(vec![]),
        unknown: AtomicBool::new(false),
        client_only: AtomicBool::new(false),
    });
    let gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let fetch_calls = Arc::new(AtomicUsize::new(0));
    let image_calls = Arc::new(AtomicUsize::new(0));
    let (image_tx, mut image_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, Reply<Vec<u8>>)>();
    let block_images = Arc::new(AtomicBool::new(false));
    let deps = ModsDependencies {
        catalog: stub.clone(),
        pick: Arc::new(move || {
            let (tx, rx) = tokio::sync::oneshot::channel();
            pick_tx.send(tx).unwrap();
            Box::pin(async { rx.await.ok().flatten() })
        }),
        fetch: Arc::new({
            let count = fetch_calls.clone();
            move |url, cap| {
                count.fetch_add(1, Ordering::AcqRel);
                Box::pin(async move { mods::fetch(&url, cap).await })
            }
        }),
        image: Arc::new({
            let count = image_calls.clone();
            let block = block_images.clone();
            let icon = icon.clone();
            move |url| {
                count.fetch_add(1, Ordering::AcqRel);
                if block.load(Ordering::Acquire) {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    image_tx.send((url, tx)).unwrap();
                    Box::pin(async { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
                } else {
                    let icon = icon.clone();
                    Box::pin(async move { Ok(icon) })
                }
            }
        }),
        before_work: Arc::new({
            let gate = gate.clone();
            move || {
                let current = gate.lock().unwrap().take();
                if let Some(g) = current {
                    g.wait();
                }
            }
        }),
        after_list: Arc::new(|| {}),
    };
    let settings = Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let app = AppWindow::new().unwrap();
    let settings_deps = crate::settings_view::SettingsDependencies {
        path: t.path().join("settings.json"),
        autostart: Arc::new(DesktopAutostart {
            config_root: t.path().join("xdg"),
            executable: t.path().join("app"),
        }),
        ..Default::default()
    };
    let (_sink, _bridge) = crate::bridge::connect_with_mods_dependencies(
        &app,
        core.clone(),
        settings_deps,
        Default::default(),
        Default::default(),
        Default::default(),
        deps,
    );
    app.show().unwrap();
    until("server cards", || app.get_server_count() == 4).await;
    for id in ["plain", "proxy"] {
        app.global::<ServersModel>().invoke_open_server(id.into());
        assert!(
            ElementHandle::find_by_element_id(&app, "ServerScreen::mods-tab")
                .next()
                .is_none()
        );
        app.global::<ServerView>().invoke_select_tab("mods".into());
        assert_eq!(app.get_active_tab(), "console");
    }
    open(&app, "alpha").await;
    assert_eq!(app.get_mods_folder(), "mods");
    assert_eq!(app.global::<ModsModel>().get_mc_version(), "1.21.1");
    assert_eq!(app.get_mods_installed_count(), 0);
    assert!(!element(&app, "ModsTab::modrinth")
        .accessible_enabled()
        .unwrap());
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.to_string_lossy().into_owned()))
        .unwrap();
    settled(&app).await;
    assert_eq!(app.get_mods_installed_count(), 1);
    assert_eq!(
        fs::read(root.join("alpha/mods/local.jar")).unwrap(),
        fs::read(&local).unwrap()
    );
    until("local icon", || {
        app.global::<ModsModel>()
            .get_installed()
            .row_data(0)
            .unwrap()
            .icon
            .size()
            .width
            == 2
    })
    .await;
    let model = app.global::<ModsModel>().get_installed();
    let images_before = image_calls.load(Ordering::Acquire);
    app.global::<ModsModel>().invoke_refresh();
    settled(&app).await;
    assert_eq!(model, app.global::<ModsModel>().get_installed());
    assert_eq!(image_calls.load(Ordering::Acquire), images_before);
    click_element(&app, label(&app, "Disable local.jar"));
    settled(&app).await;
    assert!(root.join("alpha/mods/local.jar.disabled").exists());
    assert!(
        !app.global::<ModsModel>()
            .get_installed()
            .row_data(0)
            .unwrap()
            .enabled
    );
    click_element(&app, label(&app, "Delete local.jar.disabled"));
    assert!(app.get_mods_delete_confirm());
    assert_eq!(app.get_mods_target(), "local.jar.disabled");
    click(&app, "ModDeleteDialog::cancel");
    assert!(root.join("alpha/mods/local.jar.disabled").exists());
    assert!(!app.get_mods_delete_confirm());
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.to_string_lossy().into_owned()))
        .unwrap();
    settled(&app).await;
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.to_string_lossy().into_owned()))
        .unwrap();
    settled(&app).await;
    assert!(root.join("alpha/mods/local (1).jar").exists());
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(zip.to_string_lossy().into_owned()))
        .unwrap();
    settled(&app).await;
    assert!(root.join("alpha/mods/artifact.zip").exists());
    assert!(!root.join("alpha/mods/do-not-extract.txt").exists());
    edit(&app, "ModsTab::query", " ");
    assert!(!element(&app, "ModsTab::modrinth")
        .accessible_enabled()
        .unwrap());
    edit(&app, "ModsTab::query", "fixture");
    key(&app, Key::Return);
    let (source, q, mc, c, reply) = search_rx.recv().await.unwrap();
    assert_eq!(
        (source.as_str(), q.as_str(), mc.as_str(), c.as_str()),
        ("modrinth", "fixture", "1.21.1", "fabric")
    );
    let mut client = project("modrinth", "client");
    client.server_support = "unsupported".into();
    reply
        .send(Ok(vec![project("modrinth", "same-project"), client]))
        .unwrap();
    until("results", || !app.get_mods_searching()).await;
    assert_eq!(app.get_mods_result_count(), 2);
    assert!(
        !app.global::<ModsModel>()
            .get_remote_results()
            .row_data(1)
            .unwrap()
            .installable
    );
    let before = fetch_calls.load(Ordering::Acquire);
    app.global::<ModsModel>()
        .invoke_install("modrinth:client".into());
    turn().await;
    assert_eq!(fetch_calls.load(Ordering::Acquire), before);
    click_element(&app, label(&app, "Preview Fixture same-project"));
    let (project_key, gallery) = gal_rx.recv().await.unwrap();
    assert_eq!(project_key, "modrinth:same-project");
    gallery
        .send(Ok((0..9)
            .map(|i| format!("https://fixture.invalid/{i}.png"))
            .collect()))
        .unwrap();
    until("gallery", || !app.get_mods_gallery_loading()).await;
    assert_eq!(app.get_mods_gallery_count(), 6);
    click(&app, "ModsTab::close-preview");
    assert_eq!(app.get_mods_expanded_key(), "");
    assert_eq!(app.get_mods_gallery_count(), 0);
    // Real bounded production download via loopback, checksums and atomic publish.
    let (url, server) = http_once("200 OK", fs::read(&download).unwrap(), "");
    stub.version.lock().unwrap().files[0].url = url;
    edit(&app, "ModsTab::mc", "1.21.2");
    stub.version.lock().unwrap().game_versions = vec!["1.21.2".into()];
    click_element(&app, label(&app, "Install Fixture same-project"));
    settled(&app).await;
    server.join().unwrap();
    assert!(app.get_mods_error().is_empty(), "{}", app.get_mods_error());
    assert_eq!(
        fs::read(root.join("alpha/mods/remote.jar")).unwrap(),
        fs::read(&download).unwrap()
    );
    assert!(stub
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c == "versions:same-project:1.21.2:fabric"));
    // Service rechecks a project that became client-only after the search.
    stub.client_only.store(true, Ordering::Release);
    click_element(&app, label(&app, "Install Fixture same-project"));
    settled(&app).await;
    assert!(app.get_mods_error().contains("Client-only"));
    stub.client_only.store(false, Ordering::Release);
    app.global::<ModsModel>()
        .invoke_toggle("remote.jar".into(), false);
    settled(&app).await;
    let old_hash = mods::sha1(&root.join("alpha/mods/remote.jar.disabled")).unwrap();
    let next = t.path().join("next.jar");
    jar(&next, &[("fixture", b"updated bytes")]);
    let (url, server) = http_once("200 OK", fs::read(&next).unwrap(), "");
    *stub.version.lock().unwrap() = version(&next, "updated.jar", &url, "fabric");
    edit(&app, "ModsTab::mc", "1.20.1");
    app.global::<ModsModel>()
        .invoke_update("remote.jar.disabled".into());
    settled(&app).await;
    server.join().unwrap();
    assert!(app.get_mods_error().is_empty(), "{}", app.get_mods_error());
    assert!(!root.join("alpha/mods/remote.jar.disabled").exists());
    assert_eq!(
        fs::read(root.join("alpha/mods/updated.jar.disabled")).unwrap(),
        fs::read(&next).unwrap()
    );
    assert!(stub
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c == &format!("hash:{old_hash}:1.21.1:fabric")));
    stub.unknown.store(true, Ordering::Release);
    let before = fs::read(root.join("alpha/mods/updated.jar.disabled")).unwrap();
    app.global::<ModsModel>()
        .invoke_update("updated.jar.disabled".into());
    settled(&app).await;
    assert!(app.get_mods_error().contains("unknown"));
    assert_eq!(
        fs::read(root.join("alpha/mods/updated.jar.disabled")).unwrap(),
        before
    );
    stub.unknown.store(false, Ordering::Release);
    // CF missing key must never reach even the injected network catalog.
    click(&app, "ModsTab::curseforge");
    until("missing key", || !app.get_mods_searching()).await;
    assert!(app.get_mods_search_error().contains("Settings"));
    assert!(search_rx.try_recv().is_err());
    assert_eq!(app.get_mods_result_count(), 0);
    core.settings.lock().await.curseforge_api_key = Some("offline-fixture-not-a-user-key".into());
    click(&app, "ModsTab::curseforge");
    let (source, _, _, _, reply) = search_rx.recv().await.unwrap();
    assert_eq!(source, "curseforge");
    reply
        .send(Ok(vec![project("curseforge", "same-project")]))
        .unwrap();
    until("cf results", || !app.get_mods_searching()).await;
    assert_eq!(
        app.global::<ModsModel>()
            .get_remote_results()
            .row_data(0)
            .unwrap()
            .key,
        "curseforge:same-project"
    );
    assert!(
        ElementHandle::find_by_element_id(&app, "ModProjectRow::install")
            .next()
            .is_none()
    );
    click_element(&app, label(&app, "Preview Fixture same-project"));
    let (project_key, reply) = gal_rx.recv().await.unwrap();
    assert_eq!(project_key, "curseforge:same-project");
    reply.send(Ok(vec![])).unwrap();
    until("empty gallery", || !app.get_mods_gallery_loading()).await;
    assert_eq!(app.get_mods_gallery_count(), 0);
    click(&app, "ModsTab::close-preview");
    // Enter explicitly keeps CF once selected; editing/search revision rejects a
    // late response even when the next result would reuse the very same key.
    edit(&app, "ModsTab::query", "old query");
    key(&app, Key::Return);
    let (source, _, _, _, late) = search_rx.recv().await.unwrap();
    assert_eq!(source, "curseforge");
    edit(&app, "ModsTab::query", "new query");
    key(&app, Key::Return);
    let (_, _, _, _, now) = search_rx.recv().await.unwrap();
    now.send(Ok(vec![project("curseforge", "new")])).unwrap();
    until("new query", || !app.get_mods_searching()).await;
    let _ = late.send(Ok(vec![project("curseforge", "stale")]));
    turn().await;
    assert_eq!(
        app.global::<ModsModel>()
            .get_remote_results()
            .row_data(0)
            .unwrap()
            .project_id,
        "new"
    );
    // Gallery response and icon must not patch another query's same-index row.
    app.global::<ModsModel>()
        .invoke_expand("curseforge:new".into());
    let (_, late) = gal_rx.recv().await.unwrap();
    app.global::<ModsModel>()
        .invoke_query_edited("another".into());
    let _ = late.send(Ok(vec!["https://fixture.invalid/stale.png".into()]));
    turn().await;
    assert_eq!(app.get_mods_gallery_count(), 0);
    assert_eq!(app.get_mods_expanded_key(), "");
    block_images.store(true, Ordering::Release);
    app.global::<ModsModel>().invoke_search("modrinth".into());
    let (_, _, _, _, reply) = search_rx.recv().await.unwrap();
    let mut icon_project = project("modrinth", "stale-image");
    icon_project.icon = "https://fixture.invalid/late-icon.png".into();
    reply.send(Ok(vec![icon_project])).unwrap();
    until("image result", || !app.get_mods_searching()).await;
    let (_, late) = image_rx.recv().await.unwrap();
    app.global::<ModsModel>()
        .invoke_query_edited("replace image row".into());
    app.global::<ModsModel>().invoke_search("modrinth".into());
    let (_, _, _, _, reply) = search_rx.recv().await.unwrap();
    let mut current = project("modrinth", "new-image");
    current.icon = "".into();
    reply.send(Ok(vec![current])).unwrap();
    until("new image result", || !app.get_mods_searching()).await;
    let _ = late.send(Ok(icon.clone()));
    turn().await;
    assert_eq!(
        app.global::<ModsModel>()
            .get_remote_results()
            .row_data(0)
            .unwrap()
            .icon
            .size()
            .width,
        0
    );
    block_images.store(false, Ordering::Release);
    // Picker A -> B -> A, directory ABA, and cancellation never publish into B.
    click(&app, "ModsTab::local");
    let late = pick_rx.recv().await.unwrap();
    app.global::<ServerView>().invoke_back();
    open(&app, "beta").await;
    assert_eq!(app.get_mods_folder(), "plugins");
    open(&app, "alpha").await;
    let _ = late.send(Some(local.to_string_lossy().into_owned()));
    turn().await;
    assert!(!root.join("beta/plugins").exists());
    click(&app, "ModsTab::local");
    let late = pick_rx.recv().await.unwrap();
    click(&app, "ModsTab::cancel-work");
    let _ = late.send(Some(local.to_string_lossy().into_owned()));
    settled(&app).await;
    assert!(!root.join("alpha/mods/local (2).jar").exists());
    // Admission persists inside an already-running blocking transaction even
    // when the UI cancels it and changes the selected server.
    let barrier = Arc::new(Gate::new());
    *gate.lock().unwrap() = Some(barrier.clone());
    app.global::<ModsModel>()
        .invoke_toggle("local.jar".into(), false);
    until("blocking admitted", || {
        barrier.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    app.global::<ModsModel>().invoke_cancel_work();
    app.global::<ServerView>().invoke_back();
    open(&app, "beta").await;
    assert!(core.process.busy("alpha"));
    barrier.release();
    until("blocking guard dropped", || !core.process.busy("alpha")).await;
    assert!(root.join("alpha/mods/local.jar").exists());
    assert!(!root.join("beta/plugins/local.jar.disabled").exists());
    open(&app, "alpha").await;
    click(&app, "ModsTab::local");
    let late = pick_rx.recv().await.unwrap();
    let next_root = t.path().join("next-servers");
    fs::create_dir(&next_root).unwrap();
    metadata(&next_root, "alpha", "fabric");
    let mut next_settings = settings.clone();
    next_settings.servers_dir = next_root.to_string_lossy().into_owned();
    let autostart = Arc::new(DesktopAutostart {
        config_root: t.path().join("epoch-xdg"),
        executable: t.path().join("app"),
    });
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch.json"),
        autostart.clone(),
        next_settings,
        None,
        false,
    )
    .await
    .unwrap();
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch.json"),
        autostart,
        settings,
        None,
        false,
    )
    .await
    .unwrap();
    let _ = late.send(Some(local.to_string_lossy().into_owned()));
    until("epoch picker dismissed", || !app.get_mods_picking()).await;
    assert!(!app.get_mods_ready());
    assert!(!next_root.join("alpha/mods").exists());
    open(&app, "alpha").await;
    app.global::<ModsModel>()
        .invoke_request_delete("updated.jar.disabled".into());
    assert_eq!(app.get_mods_target(), "updated.jar.disabled");
    click(&app, "ModDeleteDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/mods/updated.jar.disabled").exists());
    assert!(root.join("alpha/mods/local.jar.disabled").exists());
    assert_eq!(
        fs::read(root.join("alpha/world/level.dat")).unwrap(),
        b"unmodified world"
    );
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"preserve editor"
    );
    assert!(core.process.running.lock().await.is_empty());
    app.hide().unwrap();
    review_regressions().await;
}

// Run in the existing testing-backend event loop, with the production poll
// explicitly stopped: every recovery below must be completion-driven, not 8 s.
async fn review_regressions() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("servers");
    fs::create_dir(&root).unwrap();
    metadata(&root, "alpha", "fabric");
    metadata(&root, "beta", "paper");
    let dir = root.join("alpha/mods");
    fs::create_dir(&dir).unwrap();
    for name in ["target.jar", "keep.jar"] {
        jar(&dir.join(name), &[("fixture", b"unchanged")]);
    }
    let listings = Arc::new(AtomicUsize::new(0));
    let gates = Arc::new(Mutex::new(std::collections::VecDeque::<Arc<Gate>>::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let (images_tx, mut images_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, Reply<Vec<u8>>)>();
    let deps = ModsDependencies {
        after_list: Arc::new({
            let gates = gates.clone();
            let listings = listings.clone();
            move || {
                listings.fetch_add(1, Ordering::AcqRel);
                let gate = gates.lock().unwrap().pop_front();
                if let Some(gate) = gate {
                    gate.wait();
                }
            }
        }),
        image: Arc::new({
            let calls = calls.clone();
            move |url| {
                calls.fetch_add(1, Ordering::AcqRel);
                let (tx, rx) = tokio::sync::oneshot::channel();
                images_tx.send((url, tx)).unwrap();
                Box::pin(async { rx.await.unwrap_or_else(|_| Err("fixture cancelled".into())) })
            }
        }),
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    let view = app.global::<ServerView>();
    view.set_active_tab("mods".into());
    view.set_mods_available(true);
    let (c, timer) = connect(&app, core, deps);
    timer.stop();
    app.show().unwrap();
    app.global::<ModsModel>().invoke_open("alpha".into());
    settled(&app).await;
    mutation_refresh_regression(&app, &c, &dir, &gates, &listings).await;
    remote_icon_singleflight_regression(&app, &c, &mut images_rx, &calls).await;
    c.close(&app);
    app.hide().unwrap();
}

fn installed_state(app: &AppWindow) -> Vec<(String, bool)> {
    app.global::<ModsModel>()
        .get_installed()
        .iter()
        .map(|r| (r.name.to_string(), r.enabled))
        .collect()
}

async fn mutation_refresh_regression(
    app: &AppWindow,
    c: &ModsController,
    dir: &std::path::Path,
    gates: &Mutex<std::collections::VecDeque<Arc<Gate>>>,
    listings: &AtomicUsize,
) {
    let m = app.global::<ModsModel>();
    let model = m.get_installed();
    edit(app, "ModsTab::query", "focus");
    for (name, delete, success) in [
        ("target.jar", false, true),
        ("target.jar.disabled", true, true),
        ("keep.jar", false, false),
    ] {
        if !success {
            fs::copy(dir.join("keep.jar"), dir.join("keep.jar.disabled")).unwrap();
            m.invoke_refresh();
            settled(app).await;
        }
        let before = installed_state(app);
        // This row exists only in the held snapshot, never in last-good or
        // post-commit disk state. It detects ANY stale snapshot application.
        fs::copy(dir.join("keep.jar"), dir.join("snapshot-only.jar")).unwrap();
        let old = Arc::new(Gate::new());
        let fresh = Arc::new(Gate::new());
        gates.lock().unwrap().extend([old.clone(), fresh.clone()]);
        let count = listings.load(Ordering::Acquire);
        m.invoke_refresh();
        until("old listing snapshot held", || {
            old.entered.load(Ordering::Acquire)
        })
        .await;
        if delete {
            m.invoke_request_delete(name.into());
            m.invoke_confirm_delete();
        } else {
            m.invoke_toggle(name.into(), false);
        }
        until("mutation committed before old listing", || !m.get_busy()).await;
        assert_eq!(m.get_error().is_empty(), success);
        assert!(m.get_refreshing());
        fs::remove_file(dir.join("snapshot-only.jar")).unwrap();
        old.release();
        until("immediate fresh listing held", || {
            fresh.entered.load(Ordering::Acquire)
        })
        .await;
        assert_eq!(listings.load(Ordering::Acquire), count + 2);
        assert_eq!(installed_state(app), before, "stale snapshot applied");
        assert_eq!(m.get_installed(), model);
        fresh.release();
        settled(app).await;
        let disk = mods::list(&c.scope().unwrap().identity).unwrap();
        assert_eq!(
            installed_state(app),
            disk.iter()
                .map(|i| (i.name.clone(), i.enabled))
                .collect::<Vec<_>>()
        );
        assert_eq!(m.get_installed(), model);
        assert!(!c.session().refreshing);
        assert!(!c.session().refresh_pending);
    }
    key(app, "x");
    assert_eq!(m.get_query(), "focusx", "refresh replaced query focus");
    // A failed current listing retains last-good rows and releases admission.
    let before = installed_state(app);
    let saved = dir.with_extension("saved");
    fs::rename(dir, &saved).unwrap();
    fs::write(dir, "not a directory").unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert!(!m.get_error().is_empty());
    assert_eq!(installed_state(app), before);
    assert!(!c.session().refreshing);
    fs::remove_file(dir).unwrap();
    fs::rename(&saved, dir).unwrap();
    // A held failed listing becomes stale after a successful delete. Its error
    // must not overwrite the success, and recovery still starts immediately.
    fs::rename(dir, &saved).unwrap();
    fs::write(dir, "not a directory").unwrap();
    let failed = Arc::new(Gate::new());
    gates.lock().unwrap().push_back(failed.clone());
    m.invoke_refresh();
    until("failed snapshot held", || {
        failed.entered.load(Ordering::Acquire)
    })
    .await;
    fs::remove_file(dir).unwrap();
    fs::rename(&saved, dir).unwrap();
    m.invoke_request_delete("keep.jar.disabled".into());
    m.invoke_confirm_delete();
    until("delete after failed listing", || !m.get_busy()).await;
    failed.release();
    settled(app).await;
    assert!(m.get_error().is_empty(), "stale error replaced success");
    assert_eq!(installed_state(app), vec![("keep.jar".into(), true)]);
    // Old-server completion must not clear/replace a new generation's model.
    let old = Arc::new(Gate::new());
    gates.lock().unwrap().push_back(old.clone());
    m.invoke_refresh();
    until("old server listing", || old.entered.load(Ordering::Acquire)).await;
    m.invoke_open("beta".into());
    settled(app).await;
    let beta = m.get_installed();
    old.release();
    turn().await;
    assert_eq!(m.get_server_id(), "beta");
    assert_eq!(m.get_installed(), beta);
    assert_eq!(m.get_installed().row_count(), 0);
    assert!(!c.session().refreshing);
    m.invoke_open("alpha".into());
    settled(app).await;
}

fn icon_batch_running(c: &ModsController) -> bool {
    c.session()
        .remote_icons
        .as_ref()
        .is_some_and(|b| b.running.load(Ordering::Acquire))
}

async fn remote_icon_singleflight_regression(
    app: &AppWindow,
    c: &ModsController,
    images: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Reply<Vec<u8>>)>,
    calls: &AtomicUsize,
) {
    let m = app.global::<ModsModel>();
    // Trusted encoded 1x1 image; the real thumbnail/Slint conversion still runs.
    let mut pixel = vec![];
    let mut encoder = png::Encoder::new(&mut pixel, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[255; 4])
        .unwrap();
    let s = c.scope().unwrap();
    let mut projects = (0..40)
        .map(|i| {
            let mut p = project("modrinth", &format!("old-{i}"));
            p.icon = format!("https://fixture.invalid/slow-{}.png", i % 4);
            p
        })
        .collect::<Vec<_>>();
    // Seed only the external catalog result; icon scheduling and model patches
    // are production controller methods. The existing suite covers search IO.
    let revision = c.session().revision;
    c.session().projects = projects.clone();
    m.set_remote_results(ModelRc::new(VecModel::from(
        projects
            .iter()
            .map(|p| ModProject {
                key: p.key().into(),
                title: p.title.clone().into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let model = m.get_remote_results();
    edit(app, "ModsTab::mc", "1.21.3");
    c.remote_icons(s.clone(), revision, projects.clone());
    let mut old_requests = vec![];
    for _ in 0..3 {
        old_requests.push(images.recv().await.unwrap());
    }
    let batch = c.session().remote_icons.as_ref().unwrap().running.clone();
    for _ in 0..20 {
        m.invoke_refresh();
        settled(app).await;
        assert!(Arc::ptr_eq(
            &batch,
            &c.session().remote_icons.as_ref().unwrap().running
        ));
        assert_eq!(
            calls.load(Ordering::Acquire),
            3,
            "poll queued duplicate HTTP work"
        );
        assert_eq!(m.get_remote_results(), model);
        assert_eq!(
            m.get_remote_results().row_data(0).unwrap().key,
            "modrinth:old-0"
        );
    }
    // A new query reuses a source-qualified project key, but a different URL.
    // Cancelling the old batch must release all three permits, not make this
    // request wait for the old HTTP futures or its fourth queued URL.
    m.invoke_query_edited("new query".into());
    let mut current = project("modrinth", "old-0");
    current.icon = "https://fixture.invalid/current.png".into();
    c.session().projects = vec![current.clone()];
    m.set_remote_results(ModelRc::new(VecModel::from(vec![ModProject {
        key: current.key().into(),
        title: current.title.clone().into(),
        ..Default::default()
    }])));
    let current_model = m.get_remote_results();
    let current_revision = c.session().revision;
    c.remote_icons(s.clone(), current_revision, vec![current.clone()]);
    let (url, now) = images.recv().await.unwrap();
    assert_eq!(url, current.icon);
    assert_eq!(calls.load(Ordering::Acquire), 4);
    until("old batch admission released", || {
        !batch.load(Ordering::Acquire)
    })
    .await;
    for (_, late) in old_requests {
        assert!(late.is_closed(), "old HTTP future was not cancelled");
        let _ = late.send(Ok(pixel.clone()));
    }
    turn().await;
    assert_eq!(
        m.get_remote_results()
            .row_data(0)
            .unwrap()
            .icon
            .size()
            .width,
        0
    );
    now.send(Ok(pixel.clone())).unwrap();
    until("current icon populated", || {
        m.get_remote_results()
            .row_data(0)
            .unwrap()
            .icon
            .size()
            .width
            == 1
    })
    .await;
    until("batch finished", || !icon_batch_running(c)).await;
    m.invoke_refresh();
    settled(app).await;
    until("cache-only batch finished", || !icon_batch_running(c)).await;
    assert_eq!(
        calls.load(Ordering::Acquire),
        4,
        "cache hit downloaded again"
    );
    assert_eq!(m.get_remote_results(), current_model);
    key(app, "x");
    assert_eq!(
        m.get_mc_version(),
        "1.21.3x",
        "icon/refresh stole field focus"
    );
    // Identical URLs across 40 projects are one request, including after a
    // failure. Retry is at most once per completed listing refresh.
    projects
        .iter_mut()
        .for_each(|p| p.icon = "https://fixture.invalid/retry.png".into());
    m.invoke_query_edited("retry".into());
    c.session().projects = projects.clone();
    let revision = c.session().revision;
    c.remote_icons(s.clone(), revision, projects.clone());
    let (_, failed) = images.recv().await.unwrap();
    failed.send(Err("offline fixture failure".into())).unwrap();
    until("failed batch released", || !icon_batch_running(c)).await;
    assert_eq!(calls.load(Ordering::Acquire), 5);
    // Without a refresh failures stay cached, never a tight retry loop.
    c.remote_icons(s.clone(), revision, projects.clone());
    until("failure-cache batch released", || !icon_batch_running(c)).await;
    assert_eq!(calls.load(Ordering::Acquire), 5);
    m.invoke_refresh();
    settled(app).await;
    let (_, retry) = images.recv().await.unwrap();
    assert_eq!(calls.load(Ordering::Acquire), 6);
    retry.send(Ok(pixel)).unwrap();
    until("retry batch released", || !icon_batch_running(c)).await;
    // Explicit cancel releases the guard even for a held provider; subsequent
    // work must still be admitted. Server switch also cancels via close().
    let mut closing = current;
    closing.icon = "https://fixture.invalid/closing.png".into();
    c.remote_icons(s.clone(), revision, vec![closing]);
    let (_, closing) = images.recv().await.unwrap();
    let running = c.session().remote_icons.as_ref().unwrap().running.clone();
    m.invoke_cancel_work();
    until("explicit cancel releases icons", || {
        !running.load(Ordering::Acquire)
    })
    .await;
    assert!(closing.is_closed());
    assert_eq!(c.media_slots.available_permits(), 3);
    let revision = c.session().revision;
    let mut switching = project("modrinth", "switching");
    switching.icon = "https://fixture.invalid/switching.png".into();
    c.remote_icons(s, revision, vec![switching]);
    let (_, switching) = images.recv().await.unwrap();
    let running = c.session().remote_icons.as_ref().unwrap().running.clone();
    m.invoke_open("beta".into());
    settled(app).await;
    until("server switch cancels icons", || {
        !running.load(Ordering::Acquire)
    })
    .await;
    assert!(switching.is_closed());
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert_eq!(c.media_slots.available_permits(), 3);
}
