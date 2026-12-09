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
type Gallery = (String, Reply<Vec<PreviewSource>>);
type Publication = Box<dyn FnOnce() + Send>;
type PublicationSlot = Arc<
    Mutex<
        Option<(
            &'static str,
            tokio::sync::mpsc::UnboundedSender<Publication>,
        )>,
    >,
>;
fn hold_publication(slot: &PublicationSlot, kind: &str, publish: Publication) {
    let sender = {
        let mut slot = slot.lock().unwrap();
        if slot.as_ref().is_some_and(|(expected, _)| *expected == kind) {
            slot.take().map(|(_, sender)| sender)
        } else {
            None
        }
    };
    if let Some(sender) = sender {
        if let Err(err) = sender.send(publish) {
            (err.0)();
        }
    } else {
        publish();
    }
}
struct Stub {
    browser_fail: AtomicBool,
    opened: Mutex<Vec<String>>,
    pages: Mutex<Vec<(String, usize, usize)>>,
    paging: AtomicBool,
    search: tokio::sync::mpsc::UnboundedSender<Search>,
    gallery: tokio::sync::mpsc::UnboundedSender<Gallery>,
    version: Mutex<modrinth::ModrinthVersion>,
    calls: Mutex<Vec<String>>,
    unknown: AtomicBool,
    update_fixtures: Mutex<HashMap<String, Result<modrinth::ModrinthVersion, String>>>,
    client_only: AtomicBool,
}
struct OfflineCatalog;
impl Catalog for OfflineCatalog {
    fn search(
        &self,
        _: String,
        query: String,
        _: String,
        _: String,
        _: String,
    ) -> Job<Result<Vec<Project>, String>> {
        Box::pin(async move {
            if query == "new revision" {
                let mut p = project("modrinth", "new-revision");
                p.icon = "https://fixture.invalid/new-revision.png".into();
                Ok(vec![p])
            } else {
                Ok(vec![])
            }
        })
    }
    fn project(&self, _: String) -> Job<Result<Project, String>> {
        Box::pin(async { Err("offline fixture".into()) })
    }
    fn versions(
        &self,
        _: String,
        _: String,
        _: String,
    ) -> Job<Result<Vec<modrinth::ModrinthVersion>, String>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn update(
        &self,
        _: String,
        _: String,
        _: String,
    ) -> Job<Result<modrinth::ModrinthVersion, String>> {
        Box::pin(async { Err("offline fixture".into()) })
    }
    fn gallery(&self, _: Project, _: String) -> Job<Result<Vec<PreviewSource>, String>> {
        Box::pin(async { Ok(vec![]) })
    }
}
#[test]
fn compact_downloads_and_version_options_preserve_custom_filter() {
    for (name, query) in [
        ("ПЛАГИН-Ёж.jar", "плагин-ёж"),
        ("Straße.jar", "STRASSE"),
        ("Σς.jar", "σσ"),
    ] {
        assert!(installed_matches(name, query), "{name}/{query}");
    }
    assert!(!installed_matches("alpha.jar", "beta"));
    assert_eq!(short_downloads(156041), "156.0k");
    assert_eq!(short_downloads(1500), "1.5k");
    assert_eq!(short_downloads(-1), "0");
    assert_eq!(short_downloads(2500000), "2.5m");
    let options = version_options(
        "1.21.*",
        vec![
            "1.21.1".into(),
            "26.1".into(),
            "1.21.1".into(),
            "bad\nvalue".into(),
        ],
    );
    let values = options.iter().map(|v| v.to_string()).collect::<Vec<_>>();
    assert_eq!(values, ["1.21.*", "", "26.1", "1.21.1"]);
    assert!(version_options("", vec!["1.21.1".into()])
        .row_data(0)
        .unwrap()
        .is_empty());
}

#[test]
fn modrinth_gallery_wire_variants_keep_safe_bounded_sources_and_real_raster() {
    let parsed = modrinth::parse_full_project_fixture(r#"{
        "id":"wire-id","title":"Wire fixture","versions":["version-id"],"gallery":[
          "https://fixture.invalid/direct.webp",
          {"url":"https://fixture.invalid/optimized.webp","raw_url":"https://fixture.invalid/full.png","featured":true},
          {"raw_url":"https://fixture.invalid/raw-only.png"},
          {"url":"https://some-user@fixture.invalid/not-allowed.png","raw_url":"https://fixture.invalid/fallback.png"},
          {"url":"file:///not-allowed.png"},
          {"url":"https://fixture.invalid/same.png","raw_url":"https://fixture.invalid/same.png"},
          "https://fixture.invalid/six.png","https://fixture.invalid/seven.png"
        ]}"#).unwrap();
    let p = mr_preview(parsed);
    assert_eq!(p.len(), 6);
    assert!(p[0].url.ends_with("direct.webp") && p[0].fallback.is_none());
    assert!(
        p[1].url.ends_with("full.png")
            && p[1]
                .fallback
                .as_deref()
                .unwrap()
                .ends_with("optimized.webp")
    );
    assert!(p[2].url.ends_with("raw-only.png"));
    assert!(p[3].url.ends_with("fallback.png"));
    assert!(p[4].fallback.is_none());
    assert!(p[5].url.ends_with("six.png"));
    let bytes = png();
    let decoded = media::thumbnail(&bytes, &p[1].url, media::SCREENSHOT_EDGE).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 2));
    assert_eq!(decoded.rgba.as_slice(), [255; 16]);
}
fn project(source: &str, id: &str) -> Project {
    Project {
        web_url: if source == "curseforge" {
            format!("https://www.curseforge.com/minecraft/mc-mods/{id}")
        } else {
            format!("https://modrinth.com/project/{id}")
        },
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
    fn page(&self, request: SearchRequest) -> Job<Result<ProjectPage, String>> {
        self.pages
            .lock()
            .unwrap()
            .push((request.source.clone(), request.limit, request.offset));
        let total = self.paging.load(Ordering::Acquire).then_some(45);
        let result = self.search(
            request.source,
            request.query,
            request.mc,
            request.core,
            request.key,
        );
        Box::pin(async move { result.await.map(|items| ProjectPage { items, total }) })
    }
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
        let json = serde_json::json!({"id":id,"title":format!("Fixture {id}"),"versions":["project-version-id"],"game_versions":["1.21.2"],"server_side":"required"});
        let mut p = mr(modrinth::parse_full_project_fixture(&json.to_string()).unwrap());
        assert_eq!(p.versions, "1.21.2");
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
        let result = if let Some(fixture) = self.update_fixtures.lock().unwrap().get(&hash) {
            fixture.clone()
        } else if self.unknown.load(Ordering::Acquire) {
            Err("Installed file is unknown to Modrinth; old file was not changed".into())
        } else {
            Ok(self.version.lock().unwrap().clone())
        };
        Box::pin(async move { result })
    }
    fn gallery(&self, p: Project, _key: String) -> Job<Result<Vec<PreviewSource>, String>> {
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
async fn open_installed(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>().invoke_select_tab("mods".into());
    settled(app).await;
    assert!(app.get_mods_ready(), "{}", app.get_mods_error());
    let m = app.global::<ModsModel>();
    assert_eq!(m.get_active_page(), "installed");
}
async fn open(app: &AppWindow, id: &str, rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>) {
    open_installed(app, id).await;
    assert!(rx.try_recv().is_err(), "Installed does not browse");
    show_search(app);
    accept_browse(app, rx, "1.21.1").await;
}
async fn accept_browse(
    app: &AppWindow,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
    mc: &str,
) {
    let (source, query, version, _, reply) = next_search(rx).await;
    assert_eq!(
        (source.as_str(), query.as_str(), version.as_str()),
        ("modrinth", "", mc)
    );
    reply.send(Ok(vec![])).unwrap();
    until("accepted Popular response", || {
        app.global::<ModsModel>().get_search_completed()
    })
    .await;
}
fn show_installed(app: &AppWindow) {
    app.global::<ModsModel>()
        .invoke_select_page("installed".into());
}
fn show_search(app: &AppWindow) {
    app.global::<ModsModel>()
        .invoke_select_page("search".into());
}
fn fixture_open(app: &AppWindow, id: &str) {
    app.global::<ServerView>().set_server_id(id.into());
    app.global::<ModsModel>().invoke_open(id.into());
}
fn png() -> Vec<u8> {
    png_dimensions(2, 2)
}
fn png_dimensions(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![255; width as usize * height as usize * 4])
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
        let r = self.release.lock().unwrap();
        let (r, timeout) = self
            .cv
            .wait_timeout_while(r, Duration::from_secs(15), |r| !*r)
            .unwrap();
        assert!(!timeout.timed_out() || *r, "worker gate was never released");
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
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<Option<PathBuf>>>();
    let stub = Arc::new(Stub {
        browser_fail: AtomicBool::new(false),
        opened: Mutex::default(),
        pages: Mutex::default(),
        paging: AtomicBool::new(false),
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
        update_fixtures: Mutex::default(),
        client_only: AtomicBool::new(false),
    });
    let gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let fetch_calls = Arc::new(AtomicUsize::new(0));
    let image_calls = Arc::new(AtomicUsize::new(0));
    let (image_tx, mut image_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, Reply<Vec<u8>>)>();
    let block_images = Arc::new(AtomicBool::new(false));
    let publication: PublicationSlot = Arc::default();
    let deps = ModsDependencies {
        browser: Arc::new({
            let stub = stub.clone();
            move |url| {
                stub.opened.lock().unwrap().push(url);
                if stub.browser_fail.load(Ordering::Acquire) {
                    Err("synthetic secret/path/argv must never be exposed".into())
                } else {
                    Ok(())
                }
            }
        }),
        catalog: stub.clone(),
        game_versions: Arc::new(|| Box::pin(async { Ok(vec!["1.21.2".into(), "1.20.1".into()]) })),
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
        before_publish: Arc::new({
            let publication = publication.clone();
            move |kind, publish| hold_publication(&publication, kind, publish)
        }),
        before_native_commit: Arc::new(|| {}),
        media_waiting: Arc::new(|| {}),
        icon_attempt: Arc::new(|| {}),
        before_image_decode: Arc::new(|_, _| {}),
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
    // run() installs this owner after bridge::connect too. Registration alone
    // performs no inspect/download and all fixture settings point at temp data.
    let _core_change = crate::core_change_view::connect(&app, core.clone());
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
    open_installed(&app, "alpha").await;
    assert!(search_rx.try_recv().is_err());
    show_search(&app);
    debounce_checks(&app, &core, &mut search_rx, &mut pick_rx).await;
    pagination_controller_checks(&app, &core, &stub, &mut search_rx, &publication).await;
    open_installed(&app, "alpha").await;
    show_search(&app);
    accept_browse(&app, &mut search_rx, "1.21.1").await;
    assert_eq!(app.get_mods_folder(), "mods");
    assert_eq!(app.global::<ModsModel>().get_mc_version(), "1.21.1");
    assert_eq!(app.get_mods_installed_count(), 0);
    assert!(element(&app, "ModsTab::provider")
        .accessible_enabled()
        .unwrap());
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.clone()))
        .unwrap();
    settled(&app).await;
    assert_eq!(app.get_mods_installed_count(), 1);
    queued_publication_checks(
        &app,
        &core,
        &mut search_rx,
        &mut pick_rx,
        &mut image_rx,
        &block_images,
        &publication,
    )
    .await;
    interrupted_search_checks(&app, &core, &mut search_rx, &mut pick_rx, &gate, &root).await;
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
    show_installed(&app);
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
    show_search(&app);
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.clone()))
        .unwrap();
    settled(&app).await;
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(local.clone()))
        .unwrap();
    settled(&app).await;
    assert!(root.join("alpha/mods/local (1).jar").exists());
    click(&app, "ModsTab::local");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Some(zip.clone()))
        .unwrap();
    settled(&app).await;
    assert!(root.join("alpha/mods/artifact.zip").exists());
    assert!(!root.join("alpha/mods/do-not-extract.txt").exists());
    edit(&app, "ModsTab::query", " ");
    assert!(!app.global::<ModsModel>().get_can_search());
    edit(&app, "ModsTab::query", "fixture");
    key(&app, Key::Return);
    let (source, q, mc, c, reply) = next_search(&mut search_rx).await;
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
    // The real picker starts a modal operation. Neither the card action nor a
    // direct callback may admit a gallery while that work is active.
    m_guarded_gallery(&app, &mut gal_rx, &mut pick_rx, &mut search_rx).await;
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
    click_element(
        &app,
        label(&app, "Show screenshots for Fixture same-project"),
    );
    let (project_key, gallery) = gal_rx.recv().await.unwrap();
    assert_eq!(project_key, "modrinth:same-project");
    gallery
        .send(Ok((0..9)
            .map(|i| PreviewSource::new(&format!("https://fixture.invalid/{i}.png"), None).unwrap())
            .collect()))
        .unwrap();
    until("gallery", || !app.get_mods_gallery_loading()).await;
    assert_eq!(app.get_mods_gallery_count(), 6);
    let m = app.global::<ModsModel>();
    let rgba = m
        .get_gallery()
        .row_data(0)
        .unwrap()
        .image
        .to_rgba8()
        .unwrap();
    assert_eq!((rgba.width(), rgba.height()), (2, 2));
    assert!(rgba
        .as_slice()
        .iter()
        .all(|pixel| *pixel == slint::Rgba8Pixel::new(255, 255, 255, 255)));
    click(&app, "ModGallery::close-preview");
    assert_eq!(app.get_mods_expanded_key(), "");
    assert_eq!(app.get_mods_gallery_count(), 0);
    gallery_workspace_checks(&app, &mut gal_rx, &mut image_rx, &block_images).await;
    // Real bounded production download via loopback, checksums and atomic publish.
    let (url, server) = http_once("200 OK", fs::read(&download).unwrap(), "");
    stub.version.lock().unwrap().files[0].url = url;
    app.global::<ModsModel>()
        .invoke_version_selected("1.21.2".into());
    let (_, _, mc, _, reply) = next_search(&mut search_rx).await;
    assert_eq!(mc, "1.21.2");
    reply
        .send(Ok(vec![project("modrinth", "same-project")]))
        .unwrap();
    until("filter results", || !app.get_mods_searching()).await;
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
    show_installed(&app);
    app.global::<ModsModel>()
        .invoke_toggle("remote.jar".into(), false);
    settled(&app).await;
    let old_hash = mods::sha1(&root.join("alpha/mods/remote.jar.disabled")).unwrap();
    let next = t.path().join("next.jar");
    jar(&next, &[("fixture", b"updated bytes")]);
    let (url, server) = http_once("200 OK", fs::read(&next).unwrap(), "");
    *stub.version.lock().unwrap() = version(&next, "updated.jar", &url, "fabric");
    // Update always uses the real server MC, not the search filter.
    app.global::<ModsModel>().set_mc_version("1.20.1".into());
    app.global::<ModsModel>()
        .invoke_update("remote.jar.disabled".into());
    assert_eq!(app.get_mods_confirm_kind(), "update");
    app.global::<ModsModel>()
        .invoke_confirm_delete(app.global::<ModsModel>().get_confirm_ticket());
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
    app.global::<ModsModel>()
        .invoke_confirm_delete(app.global::<ModsModel>().get_confirm_ticket());
    settled(&app).await;
    assert!(app.get_mods_error().contains("unknown"));
    assert_eq!(
        fs::read(root.join("alpha/mods/updated.jar.disabled")).unwrap(),
        before
    );
    stub.unknown.store(false, Ordering::Release);
    workspace_batch_checks(&app, &core, &stub, &gate, &root, &next).await;
    show_search(&app);
    // CF missing key must never reach even the injected network catalog.
    app.global::<ModsModel>()
        .invoke_source_selected("curseforge".into());
    until("missing key", || !app.get_mods_searching()).await;
    assert!(app.get_mods_search_error().contains("Settings"));
    assert!(search_rx.try_recv().is_err());
    assert_eq!(app.get_mods_result_count(), 0);
    core.settings.lock().await.curseforge_api_key = Some("offline-fixture-not-a-user-key".into());
    // Reselecting an unchanged provider is a no-op; explicitly retry the
    // unchanged intent once the synthetic key is available.
    app.global::<ModsModel>().invoke_search("curseforge".into());
    let (source, _, _, _, reply) = next_search(&mut search_rx).await;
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
    click_element(
        &app,
        label(&app, "Show screenshots for Fixture same-project"),
    );
    let (project_key, reply) = gal_rx.recv().await.unwrap();
    assert_eq!(project_key, "curseforge:same-project");
    reply.send(Ok(vec![])).unwrap();
    until("empty gallery", || !app.get_mods_gallery_loading()).await;
    assert_eq!(app.get_mods_gallery_count(), 0);
    click(&app, "ModGallery::close-preview");
    // Enter explicitly keeps CF once selected; editing/search revision rejects a
    // late response even when the next result would reuse the very same key.
    edit(&app, "ModsTab::query", "old query");
    key(&app, Key::Return);
    let (source, _, _, _, late) = next_search(&mut search_rx).await;
    assert_eq!(source, "curseforge");
    edit(&app, "ModsTab::query", "new query");
    key(&app, Key::Return);
    let (_, _, _, _, now) = next_search(&mut search_rx).await;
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
    let _ = late.send(Ok(vec![PreviewSource::new(
        "https://fixture.invalid/stale.png",
        None,
    )
    .unwrap()]));
    turn().await;
    assert_eq!(app.get_mods_gallery_count(), 0);
    assert_eq!(app.get_mods_expanded_key(), "");
    block_images.store(true, Ordering::Release);
    app.global::<ModsModel>().invoke_search("modrinth".into());
    let (_, _, _, _, reply) = next_search(&mut search_rx).await;
    let mut icon_project = project("modrinth", "stale-image");
    icon_project.icon = "https://fixture.invalid/late-icon.png".into();
    reply.send(Ok(vec![icon_project])).unwrap();
    until("image result", || !app.get_mods_searching()).await;
    let (_, late) = image_rx.recv().await.unwrap();
    app.global::<ModsModel>()
        .invoke_query_edited("replace image row".into());
    app.global::<ModsModel>().invoke_search("modrinth".into());
    let (_, _, _, _, reply) = next_search(&mut search_rx).await;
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
    open_installed(&app, "beta").await;
    assert_eq!(app.get_mods_folder(), "plugins");
    open(&app, "alpha", &mut search_rx).await;
    let _ = late.send(Some(local.clone()));
    turn().await;
    assert!(!root.join("beta/plugins").exists());
    click(&app, "ModsTab::local");
    let late = pick_rx.recv().await.unwrap();
    click(&app, "ModsTab::cancel-work");
    let _ = late.send(Some(local.clone()));
    settled(&app).await;
    assert!(!root.join("alpha/mods/local (2).jar").exists());
    // Admission persists inside an already-running blocking transaction even
    // when the UI cancels it and changes the selected server.
    let barrier = Arc::new(Gate::new());
    *gate.lock().unwrap() = Some(barrier.clone());
    show_installed(&app);
    app.global::<ModsModel>()
        .invoke_toggle("local.jar".into(), false);
    until("blocking admitted", || {
        barrier.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    app.global::<ModsModel>().invoke_cancel_work();
    app.global::<ServerView>().invoke_back();
    open_installed(&app, "beta").await;
    assert!(core.process.busy("alpha"));
    barrier.release();
    until("blocking guard dropped", || !core.process.busy("alpha")).await;
    assert!(root.join("alpha/mods/local.jar").exists());
    assert!(!root.join("beta/plugins/local.jar.disabled").exists());
    open(&app, "alpha", &mut search_rx).await;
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
    let _ = late.send(Some(local.clone()));
    until("epoch picker dismissed", || !app.get_mods_picking()).await;
    assert!(!app.get_mods_ready());
    assert!(!next_root.join("alpha/mods").exists());
    open_installed(&app, "alpha").await;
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
    hidden_work_checks(&app, &core, &root, &publication).await;
    native_drop_checks(&app, &core, &root, &_bridge, &gate, &publication).await;
    assert!(core.process.running.lock().await.is_empty());
    app.hide().unwrap();
    review_regressions().await;
}

// Synthetic WindowEvents through the SOLE production router. Local temporary
// JARs only: this does not test a file manager, OLE/XDND or native Wayland.
async fn native_drop_checks(
    app: &AppWindow,
    core: &CoreState,
    root: &std::path::Path,
    bridge: &crate::bridge::Bridge,
    gate: &Arc<Mutex<Option<Arc<Gate>>>>,
    publication: &PublicationSlot,
) {
    use slint::winit_030::winit::event::WindowEvent as NativeEvent;
    let native = crate::native_events::Router::new(
        bridge.files_view().clone(),
        bridge.details_view().clone(),
        bridge.mods_view().clone(),
    );
    let source_root = root.parent().unwrap().join("native-drop-fixtures");
    fs::create_dir(&source_root).unwrap();
    let source = source_root.join("native.jar");
    jar(&source, &[("fixture", b"native copied, never moved")]);
    let source_bytes = fs::read(&source).unwrap();
    let m = app.global::<ModsModel>();
    let drop = NativeEvent::DroppedFile(source.clone());
    let hover = NativeEvent::HoveredFile(source.clone());
    for (id, folder) in [("alpha", "mods"), ("beta", "plugins")] {
        open_installed(app, id).await;
        native.event(app, &hover);
        assert!(app.get_mods_dragging());
        native.event(app, &NativeEvent::HoveredFileCancelled);
        assert!(!app.get_mods_dragging());
        // Multiple files observed before admission fail closed: nothing copied.
        native.event(app, &drop);
        native.event(app, &drop);
        turn().await;
        assert!(!root.join(id).join(folder).join("native.jar").exists());
        assert!(m.get_error().contains("one JAR"));
        m.invoke_dismiss_error();
        let barrier = Arc::new(Gate::new());
        *gate.lock().unwrap() = Some(barrier.clone());
        native.event(app, &drop);
        until("native single admitted", || {
            barrier.entered.load(Ordering::Acquire)
        })
        .await;
        assert!(app.get_mods_busy());
        assert!(!root.join(id).join(folder).join("native.jar").exists());
        assert!(!app
            .global::<ToastsModel>()
            .get_items()
            .iter()
            .any(|t| { t.kind == "success" && t.message == "Installed native.jar" }));
        barrier.release();
        settled(app).await;
        assert_eq!(
            fs::read(root.join(id).join(folder).join("native.jar")).unwrap(),
            source_bytes
        );
        assert_eq!(fs::read(&source).unwrap(), source_bytes);
        // Existing destination is not overwritten; service supplies a suffix.
        native.event(app, &drop);
        turn().await;
        settled(app).await;
        assert_eq!(
            fs::read(root.join(id).join(folder).join("native (1).jar")).unwrap(),
            source_bytes
        );
        // Avoid a previous actual result confusing the next pending-result check.
        app.global::<ToastsModel>().set_items(ModelRc::default());
    }
    open_installed(app, "alpha").await;
    let blocked = source_root.join("blocked.jar");
    jar(&blocked, &[("fixture", b"must not be published")]);
    let blocked_bytes = fs::read(&blocked).unwrap();
    let blocked_drop = NativeEvent::DroppedFile(blocked.clone());
    // Wrong route, workspace, modal, hidden and busy states never admit IO.
    app.global::<ServerView>()
        .invoke_select_tab("console".into());
    native.event(app, &blocked_drop);
    turn().await;
    open_installed(app, "alpha").await;
    show_search(app);
    native.event(app, &hover);
    assert!(!app.get_mods_dragging());
    native.event(app, &blocked_drop);
    turn().await;
    show_installed(app);
    for flag in ["loading", "picking", "busy", "modal", "viewer", "hidden"] {
        match flag {
            "loading" => m.set_loading(true),
            "picking" => m.set_picking(true),
            "busy" => m.set_busy(true),
            "modal" => m.set_delete_confirm(true),
            "viewer" => m.set_viewer_index(0),
            _ => core.ui_visible.store(false, Ordering::Release),
        }
        native.event(app, &blocked_drop);
        turn().await;
        m.set_loading(false);
        m.set_picking(false);
        m.set_busy(false);
        m.set_delete_confirm(false);
        m.set_viewer_index(-1);
        core.ui_visible.store(true, Ordering::Release);
    }
    assert!(!root.join("alpha/mods/blocked.jar").exists());
    // Queue admission is invalidated before its timer (including scope ABA).
    for retire in ["cancel", "close", "route", "screen", "workspace"] {
        open_installed(app, "alpha").await;
        native.event(app, &blocked_drop);
        match retire {
            "cancel" => native.event(app, &NativeEvent::HoveredFileCancelled),
            "close" => native.event(app, &NativeEvent::CloseRequested),
            "workspace" => {
                show_search(app);
                show_installed(app);
            }
            "screen" => {
                app.global::<Nav>().invoke_show_screen("settings".into());
                app.global::<Nav>().invoke_show_screen("server".into());
            }
            _ => {
                app.global::<ServerView>().invoke_back();
                open_installed(app, "alpha").await;
            }
        }
        turn().await;
        assert!(!root.join("alpha/mods/blocked.jar").exists());
    }
    for name in [
        "invalid.zip",
        "invalid.jar.disabled",
        "not-an-archive.jar",
        "directory.jar",
    ] {
        let path = source_root.join(name);
        if name == "directory.jar" {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, b"invalid archive").unwrap();
        }
        native.event(app, &NativeEvent::DroppedFile(path));
        turn().await;
        settled(app).await;
        assert!(!root.join("alpha/mods").join(name).exists());
        assert!(!m.get_error().is_empty());
    }
    #[cfg(unix)]
    {
        use std::os::unix::{ffi::OsStringExt, fs::symlink};
        let path = source_root.join(std::ffi::OsString::from_vec(b"bad-\xff.jar".to_vec()));
        jar(&path, &[("fixture", b"invalid filename")]);
        native.event(app, &NativeEvent::DroppedFile(path.clone()));
        turn().await;
        assert!(!root
            .join("alpha/mods")
            .join(path.file_name().unwrap())
            .exists());
        let link = source_root.join("symlink-parent");
        symlink(&source_root, &link).unwrap();
        native.event(app, &NativeEvent::DroppedFile(link.join("blocked.jar")));
        turn().await;
        settled(app).await;
        assert!(m.get_error().contains("symlink"));
        assert!(!root.join("alpha/mods/blocked.jar").exists());
    }
    for retire in [
        "workspace",
        "route",
        "screen",
        "epoch",
        "hidden",
        "second-file",
        "cancel-work",
    ] {
        open_installed(app, "alpha").await;
        let barrier = Arc::new(Gate::new());
        *gate.lock().unwrap() = Some(barrier.clone());
        native.event(app, &blocked_drop);
        until("native worker held", || {
            barrier.entered.load(Ordering::Acquire)
        })
        .await;
        match retire {
            "workspace" => show_search(app),
            "route" => app.global::<ServerView>().invoke_back(),
            "screen" => app.global::<Nav>().invoke_show_screen("settings".into()),
            "epoch" => {
                core.directory_epoch.fetch_add(1, Ordering::AcqRel);
            }
            "hidden" => {
                core.ui_visible.store(false, Ordering::Release);
                m.invoke_suspend_search();
            }
            "second-file" => native.event(app, &blocked_drop),
            _ => m.invoke_cancel_work(),
        }
        if retire == "screen" {
            // This fixture now has run()'s real Nav owner, not a no-op callback.
            assert!(bridge.mods_view().session().native_drops.work.is_none());
        }
        barrier.release();
        until("native reservation released", || {
            !core.process.busy("alpha")
        })
        .await;
        turn().await;
        core.ui_visible.store(true, Ordering::Release);
        m.invoke_window_shown();
        assert!(!root.join("alpha/mods/blocked.jar").exists(), "{retire}");
        assert_eq!(fs::read(&blocked).unwrap(), blocked_bytes);
    }
    open_installed(app, "alpha").await;
    // Actual durable success with its UI publication withheld: workspace ABA
    // retires the report, not the already committed file. Never pretend rollback.
    let queued = source_root.join("late-result.jar");
    jar(&queued, &[("fixture", b"durable before UI delivery")]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    *publication.lock().unwrap() = Some(("work", tx));
    native.event(app, &NativeEvent::DroppedFile(queued.clone()));
    let publish = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(root.join("alpha/mods/late-result.jar").exists());
    assert!(queued.exists());
    show_search(app);
    show_installed(app);
    publish();
    settled(app).await;
    assert!(!app
        .global::<ToastsModel>()
        .get_items()
        .iter()
        .any(|t| t.kind == "success" && t.message == "Installed late-result.jar"));
    native_route_snapshot_without_nav_owner_checks().await;
}

// Deliberately *no* core_change/ServerBridge navigation owner here. This is an
// independent fail-closed test, not a substitute for the fully wired router
// fixture above: the actual service precommit must read a fresh UI snapshot.
async fn native_route_snapshot_without_nav_owner_checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    fs::create_dir(&root).unwrap();
    metadata(&root, "alpha", "fabric");
    let core = Arc::new(CoreState::new(Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    }));
    core.ui_visible.store(true, Ordering::Release);
    let app = AppWindow::new().unwrap();
    let commit_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let (controller, timer) = connect(
        &app,
        core.clone(),
        ModsDependencies {
            catalog: Arc::new(OfflineCatalog),
            game_versions: Arc::new(|| Box::pin(async { Ok(vec![]) })),
            image: Arc::new(|_| Box::pin(async { Err("offline fixture".into()) })),
            before_native_commit: Arc::new({
                let gate = commit_gate.clone();
                move || {
                    let current = gate.lock().unwrap().take();
                    if let Some(gate) = current {
                        gate.wait();
                    }
                }
            }),
            ..Default::default()
        },
    );
    for transition in [
        "screen-away",
        "screen-aba",
        "tab-away",
        "tab-aba",
        "raw-screen-away",
        "raw-tab-away",
        "identity-aba",
    ] {
        app.global::<ModsModel>().invoke_close();
        app.global::<Nav>().invoke_show_screen("server".into());
        app.global::<ServerView>().invoke_show_tab("mods".into());
        app.global::<ServerView>()
            .invoke_select_identity("alpha".into());
        app.global::<ModsModel>().invoke_open("alpha".into());
        settled(&app).await;
        assert!(app.get_mods_ready());
        let source = temp.path().join(format!("{transition}.jar"));
        jar(
            &source,
            &[("fixture", b"source retained across rejected publication")],
        );
        let original = fs::read(&source).unwrap();
        let gate = Arc::new(Gate::new());
        *commit_gate.lock().unwrap() = Some(gate.clone());
        controller.dropped_file(&app, source.clone());
        until("native service precommit held after staging", || {
            gate.entered.load(Ordering::Acquire)
        })
        .await;
        let destination = root.join("alpha/mods").join(source.file_name().unwrap());
        assert!(!destination.exists());
        match transition {
            "screen-away" => app.global::<Nav>().invoke_show_screen("settings".into()),
            "screen-aba" => {
                app.global::<Nav>().invoke_show_screen("settings".into());
                app.global::<Nav>().invoke_show_screen("server".into());
            }
            "tab-away" => app.global::<ServerView>().invoke_show_tab("console".into()),
            "tab-aba" => {
                app.global::<ServerView>().invoke_show_tab("console".into());
                app.global::<ServerView>().invoke_show_tab("mods".into());
            }
            "raw-screen-away" => app.global::<Nav>().set_current_screen("settings".into()),
            "raw-tab-away" => app.global::<ServerView>().set_active_tab("console".into()),
            _ => {
                app.global::<ServerView>()
                    .invoke_select_identity("beta".into());
                app.global::<ServerView>()
                    .invoke_select_identity("alpha".into());
            }
        }
        // No external handler has cancelled it: snapshot/revision validation,
        // not an incidental callback, must reject this staged file.
        assert!(!controller
            .session()
            .native_drops
            .work
            .as_ref()
            .unwrap()
            .load(Ordering::Acquire));
        gate.release();
        until("snapshot-rejected reservation released", || {
            !core.process.busy("alpha")
        })
        .await;
        turn().await;
        assert!(!destination.exists(), "{transition}");
        assert_eq!(fs::read(&source).unwrap(), original, "{transition}");
        assert_eq!(fs::read_dir(root.join("alpha/mods")).unwrap().count(), 0);
    }
    timer.stop();
}

async fn gallery_workspace_checks(
    app: &AppWindow,
    galer: &mut tokio::sync::mpsc::UnboundedReceiver<Gallery>,
    images: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Reply<Vec<u8>>)>,
    block: &AtomicBool,
) {
    let m = app.global::<ModsModel>();
    block.store(true, Ordering::Release);
    m.invoke_expand("modrinth:same-project".into());
    let (_, reply) = galer.recv().await.unwrap();
    let json = r#"{"id":"same-project","title":"Fixture","gallery":[
      {"url":"https://fixture.invalid/raw-alt.png","raw_url":"https://fixture.invalid/preferred.webp"},
      "https://fixture.invalid/invalid-preview.png"]}"#;
    reply
        .send(Ok(mr_preview(
            modrinth::parse_full_project_fixture(json).unwrap(),
        )))
        .unwrap();
    for _ in 0..3 {
        let (url, reply) = tokio::time::timeout(Duration::from_secs(5), images.recv())
            .await
            .unwrap()
            .unwrap();
        if url.ends_with("raw-alt.png") {
            reply.send(Ok(png_dimensions(1280, 720))).unwrap();
        } else {
            reply.send(Ok(b"not an image".to_vec())).unwrap();
        }
    }
    until("mixed production gallery", || !m.get_gallery_loading()).await;
    let rows = m.get_gallery().iter().collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].failed && rows[0].url.ends_with("raw-alt.png"));
    assert_eq!(rows[0].image.size().width, 1280);
    assert_eq!(rows[0].image.size().height, 720);
    assert_eq!(rows[0].image.to_rgba8().unwrap().as_slice()[0].a, 255);
    assert!(rows[1].failed && m.get_gallery_error().contains("Some"));
    m.invoke_view_image("modrinth:wrong-project".into(), 0);
    assert_eq!(m.get_viewer_index(), -1);
    m.invoke_view_image("modrinth:same-project".into(), 0);
    assert_eq!(m.get_viewer_index(), 0);
    let size = app.window().size();
    turn().await;
    assert_eq!(
        app.window().size(),
        size,
        "viewer must not resize the native window"
    );
    assert_eq!(
        element(app, "ModImageViewer::enlarged-image")
            .accessible_label()
            .as_deref(),
        Some("Screenshot 1")
    );
    m.invoke_view_image("modrinth:same-project".into(), 1);
    assert_eq!(m.get_viewer_index(), 0, "failed images cannot be opened");
    key(app, Key::Escape);
    assert_eq!(m.get_viewer_index(), -1);
    assert!(
        images.try_recv().is_err(),
        "viewer reuses decoded pixels, no fetch"
    );
    m.invoke_expand("modrinth:client".into());
    let (key, reply) = galer.recv().await.unwrap();
    assert_eq!(key, "modrinth:client");
    reply
        .send(Ok(vec![PreviewSource::new(
            "https://fixture.invalid/invalid-preview.png",
            None,
        )
        .unwrap()]))
        .unwrap();
    until("all preview images failed", || !m.get_gallery_loading()).await;
    assert_eq!(m.get_gallery().row_count(), 0);
    assert_eq!(m.get_gallery_error(), "Screenshots could not be loaded");
    m.invoke_expand("modrinth:same-project".into());
    let (_, late) = galer.recv().await.unwrap();
    assert_eq!(m.get_expanded_index(), 0);
    show_installed(app);
    show_search(app);
    let _ = late.send(Ok(vec![PreviewSource::new(
        "https://fixture.invalid/late.png",
        None,
    )
    .unwrap()]));
    turn().await;
    assert!(m.get_gallery().row_count() == 0 && m.get_expanded_key().is_empty());
    assert_eq!(m.get_expanded_index(), -1);
    assert!(
        m.get_search_completed(),
        "successful results persist on return without restart"
    );
    assert!(images.try_recv().is_err());
    block.store(false, Ordering::Release);
}

async fn workspace_batch_checks(
    app: &AppWindow,
    core: &CoreState,
    stub: &Stub,
    work_gate: &Mutex<Option<Arc<Gate>>>,
    root: &std::path::Path,
    next: &std::path::Path,
) {
    let m = app.global::<ModsModel>();
    let dir = root.join("alpha/mods");
    let a = dir.join("batch-a.jar.disabled");
    let b = dir.join("batch-b.jar");
    let c = dir.join("batch-c.jar");
    let updated = dir.join("batch-new.jar.disabled");
    jar(&a, &[("fixture", b"old a")]);
    fs::copy(next, &b).unwrap();
    jar(&c, &[("fixture", b"unknown c")]);
    let b_before = fs::metadata(&b).unwrap().modified().unwrap();
    m.invoke_refresh();
    settled(app).await;
    let installed = m.get_installed();
    assert!(installed
        .iter()
        .any(|r| r.name == "batch-a.jar.disabled" && r.display_name == "batch-a"));
    assert!(installed
        .iter()
        .any(|r| r.name == "artifact.zip" && r.display_name == "artifact.zip"));
    assert!(!m.get_selecting());
    // Search never mutates the authoritative listing; hidden selections cannot
    // leak into batch confirmation or be activated through stale callbacks.
    m.invoke_toggle_selection();
    m.invoke_select_row("batch-a.jar.disabled".into());
    m.invoke_select_row("batch-b.jar".into());
    m.invoke_installed_query_edited("BATCH-A".into());
    assert_eq!(m.get_selected_count(), 1);
    assert_eq!(m.get_visible_count(), 1);
    assert_eq!(m.get_installed(), installed);
    assert!(
        m.get_installed()
            .iter()
            .find(|r| r.name == "batch-b.jar")
            .unwrap()
            .hidden
    );
    m.invoke_select_row("batch-b.jar".into());
    assert_eq!(m.get_selected_count(), 1);
    m.invoke_request_batch("delete".into());
    assert_eq!(m.get_confirm_count(), 1);
    m.invoke_cancel();
    m.invoke_installed_query_edited("no such installed file".into());
    assert_eq!(m.get_visible_count(), 0);
    assert_eq!(m.get_selected_count(), 0);
    m.invoke_request_delete("batch-b.jar".into());
    assert!(!m.get_delete_confirm());
    m.invoke_request_batch("delete".into());
    assert!(!m.get_delete_confirm());
    m.invoke_installed_query_edited("batch-".into());
    m.invoke_select_visible();
    assert_eq!(m.get_selected_count(), 3);
    m.invoke_select_visible();
    assert_eq!(m.get_selected_count(), 0);
    m.invoke_installed_query_edited("".into());
    assert_eq!(m.get_selected_count(), 0);
    m.invoke_toggle_selection();
    element(app, "ModsTab::multi-select").invoke_accessible_default_action();
    assert!(m.get_selecting());
    // Reverse selection order; service admission is lexical exact filename order.
    for name in ["batch-c.jar", "batch-b.jar", "batch-a.jar.disabled"] {
        let row = label(app, &format!("Select {name}"));
        assert_eq!(row.accessible_checked(), Some(false));
        row.invoke_accessible_default_action();
        assert_eq!(
            label(app, &format!("Select {name}")).accessible_checked(),
            Some(true)
        );
    }
    m.invoke_select_row("not-installed.jar".into());
    m.invoke_toggle("batch-a.jar.disabled".into(), true);
    assert!(!m.get_busy());
    assert_eq!(m.get_selected_count(), 3);
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(m.get_installed(), installed);
    assert_eq!(m.get_selected_count(), 3);
    show_search(app);
    m.invoke_request_batch("delete".into());
    assert!(!m.get_delete_confirm());
    show_installed(app);
    assert_eq!(m.get_selected_count(), 3);
    let update = element(app, "ModsTab::batch-update");
    update.invoke_accessible_default_action();
    assert_eq!(m.get_confirm_kind(), "update");
    assert_eq!(m.get_confirm_count(), 3);
    let stale = m.get_confirm_ticket();
    turn().await;
    key(app, Key::Escape);
    assert!(!m.get_delete_confirm());
    update.invoke_accessible_default_action();
    assert_ne!(m.get_confirm_ticket(), stale);
    m.invoke_confirm_delete(stale);
    assert!(m.get_delete_confirm());
    turn().await;
    key(app, Key::Return);
    assert!(!m.get_delete_confirm(), "Return must default to Cancel");
    assert!(a.exists() && b.exists() && c.exists() && !updated.exists());

    let (url_a, server_a) = http_once("200 OK", fs::read(next).unwrap(), "");
    let (url_b, server_b) = http_once("200 OK", fs::read(next).unwrap(), "");
    let hashes = [&a, &b, &c].map(|p| mods::sha1(p).unwrap());
    *stub.update_fixtures.lock().unwrap() = HashMap::from([
        (
            hashes[0].clone(),
            Ok(version(next, "batch-new.jar", &url_a, "fabric")),
        ),
        (
            hashes[1].clone(),
            Ok(version(next, "do-not-rename.jar", &url_b, "fabric")),
        ),
        (
            hashes[2].clone(),
            Err("Installed file is unknown to Modrinth; old file was not changed".into()),
        ),
    ]);
    let before = stub.calls.lock().unwrap().len();
    m.invoke_request_batch("update".into());
    let ticket = m.get_confirm_ticket();
    m.invoke_confirm_delete(ticket);
    m.invoke_confirm_delete(ticket);
    settled(app).await;
    server_a.join().unwrap();
    server_b.join().unwrap();
    assert_eq!(
        stub.calls.lock().unwrap()[before..]
            .iter()
            .filter(|s| s.starts_with("hash:"))
            .cloned()
            .collect::<Vec<_>>(),
        hashes.map(|h| format!("hash:{h}:1.21.1:fabric"))
    );
    stub.update_fixtures.lock().unwrap().clear();
    assert!(updated.exists() && !a.exists() && c.exists());
    assert!(!dir.join("do-not-rename.jar").exists());
    assert_eq!(fs::metadata(&b).unwrap().modified().unwrap(), b_before);
    assert_eq!(m.get_selected_count(), 2);
    assert!(m.get_error().contains("batch-c.jar") && m.get_error().contains("unknown"));
    assert!(m.get_progress().is_empty());
    assert!(app
        .global::<ToastsModel>()
        .get_items()
        .iter()
        .any(|row| row.message == "Updated: 1 · Up to date: 1 · Failed: 1"));

    let barrier = Arc::new(Gate::new());
    *work_gate.lock().unwrap() = Some(barrier.clone());
    m.invoke_request_batch("delete".into());
    assert_eq!(m.get_confirm_count(), 2);
    m.invoke_confirm_delete(m.get_confirm_ticket());
    until("batch delete guard admitted", || {
        barrier.entered.load(Ordering::Acquire)
    })
    .await;
    m.invoke_cancel_work();
    turn().await;
    assert!(m.get_busy() && core.process.busy("alpha"));
    barrier.release();
    settled(app).await;
    assert!(b.exists() && c.exists());
    assert!(m.get_progress().is_empty());
    assert!(app
        .global::<ToastsModel>()
        .get_items()
        .iter()
        .any(|row| row.message == "Deleted: 0 · Failed: 0 · Cancelled: 2"));

    // Same name, length and mtime before either warning: selection must not
    // transfer to the new file, even with an otherwise identical visible row.
    let prior = dir.join("before-confirm.jar");
    let saved_prior = root.join("alpha/before-saved.jar");
    fs::write(&prior, b"before").unwrap();
    m.invoke_refresh();
    settled(app).await;
    for name in ["batch-b.jar", "batch-c.jar", "before-confirm.jar"] {
        m.invoke_select_row(name.into());
    }
    assert_eq!(m.get_selected_count(), 1);
    replace_equal_metadata(&prior, &saved_prior);
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(m.get_selected_count(), 0);
    assert_eq!(
        label(app, "Select before-confirm.jar").accessible_checked(),
        Some(false)
    );
    let prior_ticket = m.get_confirm_ticket();
    for action in ["update", "delete"] {
        m.invoke_request_batch(action.into());
        assert!(!m.get_delete_confirm());
        assert_eq!(m.get_confirm_ticket(), prior_ticket);
    }
    assert_eq!(fs::read(&prior).unwrap(), b"before");
    fs::remove_file(&prior).unwrap();
    m.invoke_select_row("batch-b.jar".into());
    m.invoke_select_row("batch-c.jar".into());

    // Replacement after the warning is rejected at commit even without
    // another refresh. The other exact target still commits.
    let saved = root.join("alpha/batch-saved.jar");
    m.invoke_request_batch("delete".into());
    replace_equal_metadata(&b, &saved);
    m.invoke_confirm_delete(m.get_confirm_ticket());
    settled(app).await;
    assert!(b.exists() && !c.exists() && saved.exists());
    assert_eq!(m.get_selected_count(), 0);
    assert_eq!(
        label(app, "Select batch-b.jar").accessible_checked(),
        Some(false)
    );
    assert!(app
        .global::<ToastsModel>()
        .get_items()
        .iter()
        .any(|row| row.message == "Deleted: 1 · Failed: 1"));
    fs::remove_file(b).unwrap();
    fs::remove_file(updated).unwrap();
    m.invoke_toggle_selection();
    m.invoke_refresh();
    settled(app).await;
}

async fn pagination_controller_checks(
    app: &AppWindow,
    core: &CoreState,
    stub: &Stub,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
    publication: &PublicationSlot,
) {
    stub.paging.store(true, Ordering::Release);
    let previous_key = core.settings.lock().await.curseforge_api_key.clone();
    core.settings.lock().await.curseforge_api_key = Some("fixture-only".into());
    open_installed(app, "alpha").await;
    show_search(app);
    let m = app.global::<ModsModel>();
    for source in ["modrinth", "curseforge"] {
        if source == "curseforge" {
            m.invoke_source_selected(source.into());
        }
        for page in 0..3 {
            if page > 0 {
                m.invoke_change_page(page);
            }
            let (actual, query, mc, loader, reply) = next_search(rx).await;
            assert_eq!(
                (
                    actual.as_str(),
                    query.as_str(),
                    mc.as_str(),
                    loader.as_str()
                ),
                (source, "", "1.21.1", "fabric")
            );
            assert_eq!(
                stub.pages.lock().unwrap().last().cloned(),
                Some((source.into(), 20, page as usize * 20))
            );
            reply
                .send(Ok((0..if page == 2 { 5 } else { 20 })
                    .map(|i| {
                        let mut p = project(source, &format!("page-{page}-{i}"));
                        p.icon.clear();
                        p
                    })
                    .collect()))
                .unwrap();
            until("paged results", || m.get_search_completed()).await;
            assert_eq!(m.get_page_index(), page);
            assert_eq!(m.get_page_count(), "3");
            assert_eq!(m.get_has_next(), page < 2);
            assert_eq!(
                m.get_remote_results().row_count(),
                if page == 2 { 5 } else { 20 }
            );
            if page == 0 {
                let before = stub.opened.lock().unwrap().len();
                let queued = held_browser(app, publication, &format!("{source}:page-0-0")).await;
                queued();
                turn().await;
                assert_eq!(stub.opened.lock().unwrap().len(), before + 1);
                assert!(
                    m.get_error().is_empty(),
                    "successful opener does not invent an error"
                );
                assert!(crate::services::platform::project_url(
                    stub.opened.lock().unwrap().last().unwrap()
                ));
                m.invoke_open_project("modrinth:not-current".into());
                turn().await;
                assert_eq!(stub.opened.lock().unwrap().len(), before + 1);
                browser_result_checks(app, core, stub, publication, &format!("{source}:page-0-0"))
                    .await;
            }
        }
        m.invoke_change_page(3);
        turn().await;
        assert!(!m.get_searching() && rx.try_recv().is_err());
        m.invoke_change_page(1);
        let (_, _, _, _, old) = next_search(rx).await;
        assert_eq!(m.get_page_index(), 1);
        m.invoke_query_edited("changed".into());
        let opened = stub.opened.lock().unwrap().len();
        m.invoke_open_project(format!("{source}:page-2-0").into());
        turn().await;
        assert_eq!(
            stub.opened.lock().unwrap().len(),
            opened,
            "stale project cannot open a browser"
        );
        assert_eq!(m.get_page_index(), 0);
        let (_, query, _, _, fresh) = next_search(rx).await;
        assert_eq!(query, "changed");
        fresh.send(Ok(vec![project(source, "fresh")])).unwrap();
        until("new query wins", || m.get_search_completed()).await;
        let _ = old.send(Ok(vec![project(source, "stale")]));
        turn().await;
        assert_eq!(
            m.get_remote_results().row_data(0).unwrap().project_id,
            "fresh"
        );
        core.settings.lock().await.mods_page_size = 10;
        m.invoke_search(source.into());
        let (_, query, _, _, reply) = next_search(rx).await;
        assert_eq!(query, "changed");
        assert_eq!(
            stub.pages.lock().unwrap().last().cloned(),
            Some((source.into(), 10, 0))
        );
        reply.send(Ok(vec![])).unwrap();
        until("page size applied", || m.get_search_completed()).await;
        assert_eq!(m.get_page_size(), 10);
        core.settings.lock().await.mods_page_size = 20;
        m.invoke_query_edited("".into());
        let (_, query, _, _, reply) = next_search(rx).await;
        assert_eq!(query, "");
        reply.send(Ok(vec![])).unwrap();
        until("empty query browses", || m.get_search_completed()).await;
    }
    stub.paging.store(false, Ordering::Release);
    // Closed scope, including an eventual new open, cannot receive old errors.
    m.invoke_search(m.get_source());
    let (_, _, _, _, reply) = next_search(rx).await;
    reply
        .send(Ok(vec![project("curseforge", "closed-browser")]))
        .unwrap();
    until("closed browser result fixture", || m.get_search_completed()).await;
    stub.browser_fail.store(true, Ordering::Release);
    let queued = held_browser(app, publication, "curseforge:closed-browser").await;
    m.invoke_close();
    queued();
    turn().await;
    assert!(m.get_error().is_empty());
    stub.browser_fail.store(false, Ordering::Release);
    core.settings.lock().await.curseforge_api_key = previous_key;
}

async fn held_browser(app: &AppWindow, slot: &PublicationSlot, key: &str) -> Publication {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    *slot.lock().unwrap() = Some(("browser", tx));
    app.global::<ModsModel>().invoke_open_project(key.into());
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap()
}
async fn browser_result_checks(
    app: &AppWindow,
    core: &CoreState,
    stub: &Stub,
    slot: &PublicationSlot,
    key: &str,
) {
    let m = app.global::<ModsModel>();
    let settings = app.global::<crate::SettingsModel>();
    let old_lang = settings.get_lang();
    stub.browser_fail.store(true, Ordering::Release);
    for (lang, expected) in [
        ("en", "Could not open project in browser"),
        ("ru", "Не удалось открыть проект в браузере"),
    ] {
        settings.set_lang(lang.into());
        let queued = held_browser(app, slot, key).await;
        queued();
        until("localized browser error", || !m.get_error().is_empty()).await;
        assert_eq!(m.get_error(), expected);
        assert!(!m.get_error().contains("secret"));
        m.invoke_dismiss_error();
    }
    settings.set_lang(old_lang);
    let old = held_browser(app, slot, key).await;
    stub.browser_fail.store(false, Ordering::Release);
    let new = held_browser(app, slot, key).await;
    new();
    turn().await;
    old();
    turn().await;
    assert!(
        m.get_error().is_empty(),
        "new successful browser intent supersedes old failure"
    );
    stub.browser_fail.store(true, Ordering::Release);
    let old = held_browser(app, slot, key).await;
    show_installed(app);
    show_search(app);
    old();
    turn().await;
    assert!(
        m.get_error().is_empty(),
        "workspace ABA retires browser result"
    );
    let old = held_browser(app, slot, key).await;
    core.ui_visible.store(false, Ordering::Release);
    m.invoke_suspend_search();
    core.ui_visible.store(true, Ordering::Release);
    m.invoke_window_shown();
    old();
    turn().await;
    assert!(m.get_error().is_empty(), "hide/show retires browser result");
    stub.browser_fail.store(false, Ordering::Release);
}

fn replace_equal_metadata(path: &std::path::Path, saved: &std::path::Path) {
    let old = fs::metadata(path).unwrap();
    let modified = old.modified().unwrap();
    // Keep the original object alive so even filesystems that quickly reuse
    // freed IDs must give the replacement its own ID.
    fs::rename(path, saved).unwrap();
    fs::copy(saved, path).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let actual = fs::metadata(path).unwrap();
    assert_eq!(actual.len(), old.len());
    assert_eq!(actual.modified().unwrap(), modified);
}

async fn hidden_work_checks(
    app: &AppWindow,
    core: &CoreState,
    root: &std::path::Path,
    slot: &PublicationSlot,
) {
    let m = app.global::<ModsModel>();
    let toasts = app.global::<ToastsModel>();
    // Test the production bridge, including its actual finish callback and
    // ToastsModel insertion, without registering a session tray backend.
    let show = || {
        core.ui_visible.store(true, Ordering::Release);
        m.invoke_window_shown();
    };
    let summaries = || {
        toasts
            .get_items()
            .iter()
            .filter(|item| item.message == "Deleted: 1 · Failed: 1")
            .count()
    };
    for retire in ["keep", "route", "server", "generation", "epoch", "shutdown"] {
        let dir = root.join("alpha/mods");
        let a = dir.join("hidden-a.jar");
        let b = dir.join("hidden-b.jar");
        fs::write(&a, b"remove").unwrap();
        fs::write(&b, b"preserve replacement").unwrap();
        m.invoke_refresh();
        settled(app).await;
        m.invoke_toggle_selection();
        for name in ["hidden-a.jar", "hidden-b.jar"] {
            m.invoke_select_row(name.into());
        }
        m.invoke_request_batch("delete".into());
        assert_eq!(m.get_confirm_count(), 2);
        let saved = tempfile::tempdir_in(root.join("alpha")).unwrap();
        replace_equal_metadata(&b, &saved.path().join("original.jar"));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        *slot.lock().unwrap() = Some(("work", tx));
        m.invoke_confirm_delete(m.get_confirm_ticket());
        let publish = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(m.get_busy() && !a.exists() && b.exists());
        let count = summaries();
        publish(); // queue the real completion, then hide before it is delivered
        core.ui_visible.store(false, Ordering::Release);
        m.invoke_suspend_search();
        m.invoke_window_shown(); // no delivery while hidden, even if invoked
        settled(app).await;
        assert!(!core.ui_visible.load(Ordering::Acquire));
        assert!(m.get_error().is_empty());
        assert_eq!(m.get_selected_count(), 0);
        assert!(!m
            .get_installed()
            .iter()
            .any(|row| row.name == "hidden-a.jar"));
        assert_eq!(
            summaries(),
            count,
            "hidden completion must not post the toast"
        );

        match retire {
            "route" => app
                .global::<ServerView>()
                .invoke_select_tab("console".into()),
            "server" => app
                .global::<ServersModel>()
                .invoke_open_server("beta".into()),
            "generation" => m.invoke_close(),
            "epoch" => {
                core.directory_epoch.fetch_add(1, Ordering::AcqRel);
            }
            "shutdown" => {
                core.quitting.store(true, Ordering::Release);
                m.invoke_cancel_work();
            }
            _ => {}
        }
        show();
        let expected = usize::from(retire == "keep");
        assert_eq!(summaries(), count + expected);
        assert_eq!(m.get_error().contains("hidden-b.jar"), retire == "keep");
        if retire == "keep" {
            assert!(m.get_error().contains("changed"));
            m.invoke_dismiss_error();
        }
        show();
        assert_eq!(summaries(), count + expected);
        assert!(!m.get_error().contains("hidden-b.jar"));
        assert_eq!(fs::read(&b).unwrap(), b"preserve replacement");
        fs::remove_file(b).unwrap();
        if retire == "shutdown" {
            // Don't actually tear down the integration test event loop.
            core.quitting.store(false, Ordering::Release);
            break;
        }
        if retire == "server" {
            app.global::<ServersModel>()
                .invoke_open_server("alpha".into());
        }
        if retire != "keep" {
            app.global::<ServerView>().invoke_select_tab("mods".into());
            if !m.get_ready() && !m.get_loading() {
                m.invoke_open("alpha".into());
            }
        } else {
            m.invoke_toggle_selection();
        }
        settled(app).await;
        assert!(m.get_ready() && !m.get_selecting(), "{retire}");
    }
}

async fn debounce_idle() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(360), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}

async fn next_search(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>) -> Search {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("catalog request deadline")
        .expect("catalog fixture closed")
}

async fn next_pick(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<Option<PathBuf>>>,
) -> tokio::sync::oneshot::Sender<Option<PathBuf>> {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("picker request deadline")
        .expect("picker fixture closed")
}

// The injected hook runs after the real future completes, off the UI thread.
// Calling its continuation on this UI turn queues the actual production
// callback, then changes the lifecycle before the event loop can deliver it.
async fn queued_publication_checks(
    app: &AppWindow,
    core: &CoreState,
    searches: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
    picks: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<Option<PathBuf>>>,
    images: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Reply<Vec<u8>>)>,
    block_images: &AtomicBool,
    slot: &PublicationSlot,
) {
    let m = app.global::<ModsModel>();
    let (tx, mut publications) = tokio::sync::mpsc::unbounded_channel();
    *slot.lock().unwrap() = Some(("search", tx.clone()));
    m.invoke_query_edited("queued search".into());
    m.invoke_search("modrinth".into());
    let (_, _, _, _, reply) = next_search(searches).await;
    reply
        .send(Ok(vec![project("modrinth", "queued-old")]))
        .unwrap();
    let publish = tokio::time::timeout(Duration::from_secs(5), publications.recv())
        .await
        .unwrap()
        .unwrap();
    publish(); // asserts production event was accepted by the UI queue
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    turn().await;
    assert_eq!(
        m.get_remote_results().row_count(),
        0,
        "queued stale search published behind modal"
    );
    picked.send(None).unwrap();
    settled(app).await;
    let (_, q, _, _, retry) = next_search(searches).await;
    assert_eq!(q, "queued search");
    retry.send(Ok(vec![])).unwrap();
    until("queued search retry", || !m.get_searching()).await;

    block_images.store(true, Ordering::Release);
    for action in ["cancel", "hide", "modal"] {
        m.invoke_query_edited(format!("queued icon {action}").into());
        m.invoke_search("modrinth".into());
        let (_, _, _, _, reply) = next_search(searches).await;
        let mut p = project("modrinth", "queued-icon");
        p.icon = format!("https://fixture.invalid/queued-icon-{action}.png");
        reply.send(Ok(vec![p])).unwrap();
        until("queued icon row", || !m.get_searching()).await;
        let (_, image) = tokio::time::timeout(Duration::from_secs(5), images.recv())
            .await
            .unwrap()
            .unwrap();
        *slot.lock().unwrap() = Some(("icon", tx.clone()));
        image.send(Ok(png())).unwrap();
        let publish = tokio::time::timeout(Duration::from_secs(5), publications.recv())
            .await
            .unwrap()
            .unwrap();
        publish();
        match action {
            "cancel" => m.invoke_cancel_work(),
            "hide" => {
                core.ui_visible.store(false, Ordering::Release);
                m.invoke_suspend_search();
            }
            "modal" => m.invoke_install_local(),
            _ => unreachable!(),
        }
        let picked = if action == "modal" {
            Some(next_pick(picks).await)
        } else {
            None
        };
        turn().await;
        assert_eq!(
            m.get_remote_results()
                .row_data(0)
                .unwrap()
                .icon
                .size()
                .width,
            0,
            "queued stale icon published after {action}"
        );
        core.ui_visible.store(true, Ordering::Release);
        if let Some(picked) = picked {
            picked.send(None).unwrap();
            settled(app).await;
        }
    }
    block_images.store(false, Ordering::Release);
    debounce_idle().await;
    assert!(searches.try_recv().is_err());
    eprintln!("queued search and icon publication guards completed");
}

// Run inside the existing bridge test's one backend/event loop. Each provider
// request and chooser is held at the actual injected production boundary.
async fn interrupted_search_checks(
    app: &AppWindow,
    core: &Arc<CoreState>,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
    picks: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<Option<PathBuf>>>,
    work_gate: &Mutex<Option<Arc<Gate>>>,
    root: &std::path::Path,
) {
    let m = app.global::<ModsModel>();
    // The trailing timer has not fired when the chooser opens.
    m.invoke_query_edited("pending debounce".into());
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    picked.send(None).unwrap();
    settled(app).await;
    let (_, q, _, _, resumed) = next_search(rx).await;
    assert_eq!(q, "pending debounce");
    resumed.send(Ok(vec![])).unwrap();
    until("pending debounce resumed", || !m.get_searching()).await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    m.invoke_query_edited("picker A".into());
    let (_, q, _, _, stale) = next_search(rx).await;
    assert_eq!(q, "picker A");
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    picked.send(None).unwrap();
    settled(app).await;
    let (source, q, mc, _, resumed) = next_search(rx).await;
    assert_eq!(
        (source.as_str(), q.as_str(), mc.as_str()),
        ("modrinth", "picker A", "1.21.1")
    );
    m.invoke_query_edited("picker B".into());
    m.invoke_search("modrinth".into());
    let (_, q, _, _, live) = next_search(rx).await;
    assert_eq!(q, "picker B");
    live.send(Ok(vec![project("modrinth", "live-picker")]))
        .unwrap();
    until("live picker search", || !m.get_searching()).await;
    let _ = stale.send(Ok(vec![project("modrinth", "stale-a")]));
    let _ = resumed.send(Ok(vec![project("modrinth", "stale-resume")]));
    debounce_idle().await;
    assert_eq!(
        m.get_remote_results().row_data(0).unwrap().project_id,
        "live-picker"
    );
    assert!(rx.try_recv().is_err(), "Enter/timer must not duplicate");

    m.invoke_query_edited("delete A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    m.invoke_request_delete("local.jar".into());
    assert!(
        !m.get_delete_confirm(),
        "off-page deletion request must be ignored"
    );
    show_installed(app);
    m.invoke_request_delete("local.jar".into());
    assert!(m.get_delete_confirm());
    m.invoke_cancel();
    m.invoke_cancel();
    show_search(app);
    let (_, q, _, _, resumed) = next_search(rx).await;
    assert_eq!(q, "delete A");
    resumed
        .send(Ok(vec![project("modrinth", "live-delete")]))
        .unwrap();
    until("delete resume", || !m.get_searching()).await;
    let _ = stale.send(Ok(vec![project("modrinth", "stale-delete")]));
    debounce_idle().await;
    assert_eq!(
        m.get_remote_results().row_data(0).unwrap().project_id,
        "live-delete"
    );
    assert!(rx.try_recv().is_err(), "confirmation resumes once");

    // A refresh begun before confirmation may remove its target while the
    // dialog is open. Closing it must still release the interrupted intent.
    m.invoke_query_edited("vanished target".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    show_installed(app);
    let file = root.join("alpha/mods/local.jar");
    let saved = root.join("alpha/local-saved.jar");
    fs::rename(&file, &saved).unwrap();
    m.invoke_refresh();
    m.invoke_request_delete("local.jar".into());
    assert!(m.get_delete_confirm());
    settled(app).await;
    assert!(!m.get_installed().iter().any(|row| row.name == "local.jar"));
    m.invoke_confirm_delete(m.get_confirm_ticket());
    assert!(!m.get_busy());
    show_search(app);
    let (_, q, _, _, resumed) = next_search(rx).await;
    assert_eq!(q, "vanished target");
    resumed.send(Ok(vec![])).unwrap();
    until("vanished target resumed", || !m.get_searching()).await;
    let _ = stale.send(Ok(vec![]));
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    fs::rename(saved, file).unwrap();
    m.invoke_refresh();
    settled(app).await;

    let fixture = root.join("alpha/mods/delete-fixture.jar");
    fs::copy(root.join("alpha/mods/local.jar"), &fixture).unwrap();
    m.invoke_refresh();
    settled(app).await;
    m.invoke_query_edited("confirm disk".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    show_installed(app);
    let barrier = Arc::new(Gate::new());
    *work_gate.lock().unwrap() = Some(barrier.clone());
    m.invoke_request_delete("delete-fixture.jar".into());
    m.invoke_confirm_delete(m.get_confirm_ticket());
    until("confirmed delete admitted", || {
        barrier.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    show_search(app);
    debounce_idle().await;
    assert!(
        rx.try_recv().is_err(),
        "delete resumed before disk completion"
    );
    barrier.release();
    settled(app).await;
    assert!(!fixture.exists());
    let (_, q, _, _, resumed) = next_search(rx).await;
    assert_eq!(q, "confirm disk");
    resumed.send(Ok(vec![])).unwrap();
    until("confirmed delete resume", || !m.get_searching()).await;
    let _ = stale.send(Ok(vec![]));
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "confirmed delete resumed twice");

    // A real admitted disk mutation must not be delayed by the held catalog.
    m.invoke_query_edited("disk A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    show_installed(app);
    let barrier = Arc::new(Gate::new());
    *work_gate.lock().unwrap() = Some(barrier.clone());
    m.invoke_toggle("local.jar".into(), false);
    until("disk admitted", || barrier.entered.load(Ordering::Acquire)).await;
    assert!(core.process.busy("alpha"));
    assert!(rx.try_recv().is_err());
    show_search(app);
    barrier.release();
    settled(app).await;
    let (_, q, _, _, resumed) = next_search(rx).await;
    assert_eq!(q, "disk A");
    resumed.send(Ok(vec![])).unwrap();
    until("disk resume", || !m.get_searching()).await;
    let _ = stale.send(Ok(vec![project("modrinth", "stale-disk")]));
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    show_installed(app);
    m.invoke_toggle("local.jar.disabled".into(), true);
    settled(app).await;
    show_search(app);

    // Explicit cancel and clear retire interrupted work, even on picker finish.
    for clear in [false, true] {
        m.invoke_query_edited(
            if clear {
                "retire and clear"
            } else {
                "retire and cancel"
            }
            .into(),
        );
        let (_, _, _, _, stale) = next_search(rx).await;
        m.invoke_install_local();
        let picked = next_pick(picks).await;
        if clear {
            m.invoke_query_edited("".into());
        } else {
            m.invoke_cancel_work();
        }
        let _ = picked.send(None);
        settled(app).await;
        let _ = stale.send(Ok(vec![project("modrinth", "retired")]));
        if clear {
            accept_browse(app, rx, "1.21.1").await;
        }
        debounce_idle().await;
        assert!(rx.try_recv().is_err(), "retired work restarted");
    }

    // Filters while modal wins over the captured intent, including CF gate.
    m.invoke_query_edited("filter A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    m.invoke_query_edited("filter B".into());
    m.invoke_version_selected("1.20.1".into());
    m.invoke_source_selected("curseforge".into());
    picked.send(None).unwrap();
    settled(app).await;
    until("CF key gate after picker", || {
        !m.get_searching() && !m.get_search_error().is_empty()
    })
    .await;
    let _ = stale.send(Ok(vec![project("modrinth", "wrong-source")]));
    debounce_idle().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert!(rx.try_recv().is_err());
    m.invoke_source_selected("modrinth".into());
    let (source, q, mc, _, live) = next_search(rx).await;
    assert_eq!(
        (source.as_str(), q.as_str(), mc.as_str()),
        ("modrinth", "filter B", "1.20.1")
    );
    live.send(Ok(vec![project("modrinth", "live-filter")]))
        .unwrap();
    until("filter live", || !m.get_searching()).await;

    // Hide and server ABA retire both active and deferred work.
    m.invoke_query_edited("hide A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    core.ui_visible.store(false, Ordering::Release);
    m.invoke_suspend_search();
    picked.send(None).unwrap();
    settled(app).await;
    core.ui_visible.store(true, Ordering::Release);
    let _ = stale.send(Ok(vec![project("modrinth", "hidden")]));
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    m.invoke_query_edited("ABA A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    open_installed(app, "beta").await;
    open(app, "alpha", rx).await;
    let _ = picked.send(None);
    let _ = stale.send(Ok(vec![project("modrinth", "old-server")]));
    debounce_idle().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert!(rx.try_recv().is_err());
    m.invoke_query_edited("root ABA A".into());
    let (_, _, _, _, stale) = next_search(rx).await;
    m.invoke_install_local();
    let picked = next_pick(picks).await;
    core.directory_epoch.fetch_add(2, Ordering::AcqRel);
    let _ = picked.send(None);
    until("root epoch retires picker", || !m.get_ready()).await;
    let _ = stale.send(Ok(vec![project("modrinth", "old-root")]));
    open(app, "alpha", rx).await;
    debounce_idle().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert!(rx.try_recv().is_err());
    eprintln!("interrupted search production-boundary checks completed");
}

async fn debounce_checks(
    app: &AppWindow,
    core: &Arc<CoreState>,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
    picks: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<Option<PathBuf>>>,
) {
    let m = app.global::<ModsModel>();
    until("game catalog", || !m.get_versions_loading()).await;
    assert_eq!(m.get_mc_version(), "1.21.1", "never auto-select latest");
    assert_eq!(m.get_mc_versions().row_data(0).unwrap(), "1.21.1");
    assert!(
        m.get_mc_versions().iter().any(|v| v.is_empty()),
        "explicit unfiltered option"
    );
    m.set_error("Filesystem permission denied".into());
    assert!(!m.get_search_completed());
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_none()
    );
    m.invoke_query_edited("   ".into());
    assert!(!m.get_can_search());
    assert!(m.get_search_error().is_empty());
    assert_eq!(m.get_error(), "Filesystem permission denied");
    m.invoke_dismiss_error();
    assert!(m.get_error().is_empty());
    accept_browse(app, rx, "1.21.1").await;
    show_installed(app);
    m.invoke_refresh();
    settled(app).await;
    show_search(app);
    assert!(m.get_search_completed());
    m.invoke_query_edited(" \t".into());
    debounce_idle().await;
    assert!(
        rx.try_recv().is_err(),
        "identical normalized intent must not duplicate Popular"
    );
    edit(app, "ModsTab::query", "empty proof");
    assert!(!m.get_searching());
    assert!(!m.get_search_completed());
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_none()
    );
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::pending-results")
            .next()
            .is_some()
    );
    let (_, _, _, _, empty) = next_search(rx).await;
    assert!(m.get_searching());
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_none()
    );
    empty.send(Ok(vec![])).unwrap();
    until("successful empty", || m.get_search_completed()).await;
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_some()
    );
    m.invoke_query_edited("B".into());
    m.invoke_query_edited("empty proof".into());
    assert!(!m.get_search_completed(), "A→B→A requires a new response");
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_none()
    );
    m.invoke_cancel_work();
    assert!(!m.get_search_completed());
    m.invoke_query_edited("cancel inflight".into());
    let (_, _, _, _, cancelled) = next_search(rx).await;
    m.invoke_cancel_work();
    let _ = cancelled.send(Ok(vec![]));
    turn().await;
    assert!(!m.get_search_completed());
    assert!(
        ElementHandle::find_by_element_id(app, "ModsTab::no-results")
            .next()
            .is_none()
    );
    for q in ["f", "fa", "fast latest"] {
        m.invoke_query_edited(q.into());
    }
    assert!(rx.try_recv().is_err(), "trailing, not leading");
    let (source, q, mc, _, reply) = rx.recv().await.unwrap();
    assert_eq!(
        (source.as_str(), q.as_str(), mc.as_str()),
        ("modrinth", "fast latest", "1.21.1")
    );
    reply
        .send(Ok(vec![project("modrinth", "debounced")]))
        .unwrap();
    until("debounced result", || !m.get_searching()).await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    m.invoke_query_edited("enter now".into());
    m.invoke_search("modrinth".into());
    let (_, q, _, _, reply) = rx.recv().await.unwrap();
    assert_eq!(q, "enter now");
    reply.send(Ok(vec![])).unwrap();
    until("enter complete", || !m.get_searching()).await;
    assert!(m.get_search_completed());
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "Enter retires trailing timer");
    m.invoke_query_edited("clear before fire".into());
    m.invoke_query_edited("  ".into());
    accept_browse(app, rx, "1.21.1").await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    assert!(!m.get_can_search());
    // Observe the fake provider's admissions, not just the last published row.
    // In one UI turn neither the intermediate provider nor the old MC may
    // start, even with a key available and no work blocking the search.
    core.settings.lock().await.curseforge_api_key = Some("offline-fixture-not-a-user-key".into());
    for (provider, mc) in [
        ("curseforge", "1.20.1"),
        ("modrinth", "1.21.1"),
        ("curseforge", " 1.21.2 "),
    ] {
        m.invoke_source_selected(provider.into());
        m.invoke_version_selected(mc.into());
        assert!(
            !m.get_searching(),
            "Popular filters must not launch on the leading edge"
        );
    }
    let (source, q, mc, loader, latest) = next_search(rx).await;
    assert_eq!(
        (source.as_str(), q.as_str(), mc.as_str(), loader.as_str()),
        ("curseforge", "", "1.21.2", "fabric")
    );
    latest.send(Ok(vec![])).unwrap();
    until("final Popular filter settled", || m.get_search_completed()).await;
    debounce_idle().await;
    assert!(
        rx.try_recv().is_err(),
        "only the final Popular intent admitted"
    );
    core.settings.lock().await.curseforge_api_key = None;

    // Explicit Browse/Enter bypasses the Popular timer and cancels its replay.
    m.invoke_source_selected("modrinth".into());
    assert!(!m.get_searching());
    m.invoke_search("modrinth".into());
    assert!(m.get_searching());
    accept_browse(app, rx, "1.21.2").await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err());

    // Pending Popular filters are cancellable both explicitly and on hide.
    m.invoke_version_selected("1.21.1".into());
    m.invoke_cancel_work();
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    m.invoke_source_selected("curseforge".into());
    core.ui_visible.store(false, Ordering::Release);
    m.invoke_suspend_search();
    core.ui_visible.store(true, Ordering::Release);
    m.invoke_window_shown();
    debounce_idle().await;
    assert!(rx.try_recv().is_err() && m.get_search_error().is_empty());
    m.invoke_source_selected("modrinth".into());
    m.invoke_version_selected("1.20.1".into());
    let (_, q, mc, _, old_browse) = next_search(rx).await;
    assert_eq!((q.as_str(), mc.as_str()), ("", "1.20.1"));
    m.invoke_source_selected("curseforge".into());
    until("missing key in Popular", || {
        !m.get_searching() && m.get_search_error().contains("Settings")
    })
    .await;
    let _ = old_browse.send(Ok(vec![project("modrinth", "stale-popular")]));
    turn().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert!(!m.get_search_completed());
    m.invoke_source_selected("modrinth".into());
    let (_, q, _, _, hidden_browse) = next_search(rx).await;
    assert!(q.is_empty());
    core.ui_visible.store(false, Ordering::Release);
    m.invoke_suspend_search();
    core.ui_visible.store(true, Ordering::Release);
    m.invoke_window_shown();
    let _ = hidden_browse.send(Ok(vec![project("modrinth", "hidden-popular")]));
    debounce_idle().await;
    assert!(!m.get_search_completed());
    assert!(rx.try_recv().is_err());
    m.invoke_version_selected("1.21.1".into());
    accept_browse(app, rx, "1.21.1").await;
    m.invoke_query_edited("cancel before fire".into());
    m.invoke_cancel_work();
    assert!(!m.get_search_completed());
    debounce_idle().await;
    assert!(rx.try_recv().is_err());
    m.invoke_query_edited("filter".into());
    m.invoke_version_selected("1.20.1".into());
    assert!(
        m.get_searching(),
        "typed filter changes still launch immediately"
    );
    let (_, q, mc, _, late) = rx.recv().await.unwrap();
    assert_eq!((q.as_str(), mc.as_str()), ("filter", "1.20.1"));
    m.invoke_source_selected("curseforge".into());
    until("key gate", || !m.get_searching()).await;
    assert!(m.get_search_error().contains("Settings"));
    assert!(!m.get_search_completed());
    let _ = late.send(Ok(vec![project("modrinth", "wrong-filter")]));
    turn().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "missing key never calls catalog");
    // Hidden request cannot publish after return; the real lifecycle invokes
    // suspend-search synchronously before hide, without cancelling disk work.
    m.invoke_source_selected("modrinth".into());
    let (_, _, _, _, late) = rx.recv().await.unwrap();
    core.ui_visible.store(false, Ordering::Release);
    m.invoke_suspend_search();
    core.ui_visible.store(true, Ordering::Release);
    let _ = late.send(Ok(vec![project("modrinth", "hidden")]));
    debounce_idle().await;
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert!(rx.try_recv().is_err());
    m.invoke_install_local();
    let picked = picks.recv().await.unwrap();
    assert!(m.get_busy() && m.get_picking());
    m.invoke_query_edited("deferred old".into());
    m.invoke_query_edited("deferred latest".into());
    assert!(!m.get_search_completed());
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "busy has no background catalog");
    picked.send(None).unwrap();
    settled(app).await;
    let (_, q, _, _, reply) = rx.recv().await.unwrap();
    assert_eq!(q, "deferred latest");
    reply.send(Ok(vec![])).unwrap();
    until("deferred resumed", || !m.get_searching()).await;
    assert!(m.get_search_completed());
    debounce_idle().await;
    assert!(
        rx.try_recv().is_err(),
        "picker completion resumes latest exactly once"
    );
    m.invoke_query_edited("quitting queued".into());
    core.quitting.store(true, Ordering::Release);
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "shutdown retires queued intent");
    core.quitting.store(false, Ordering::Release);
    m.invoke_query_edited("old server queued".into());
    open_installed(app, "beta").await;
    open(app, "alpha", rx).await;
    debounce_idle().await;
    assert!(rx.try_recv().is_err(), "server ABA cancels queued search");
    m.invoke_query_edited("root queued".into());
    core.directory_epoch.fetch_add(2, Ordering::AcqRel);
    debounce_idle().await;
    assert!(!m.get_ready(), "directory ABA rejects scheduled callback");
    assert!(rx.try_recv().is_err());
    open(app, "alpha", rx).await;
    eprintln!("plugins redesign production debounce/filter/scope checks completed");
}

async fn m_guarded_gallery(
    app: &AppWindow,
    galleries: &mut tokio::sync::mpsc::UnboundedReceiver<Gallery>,
    picks: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<Option<PathBuf>>>,
    searches: &mut tokio::sync::mpsc::UnboundedReceiver<Search>,
) {
    let m = app.global::<ModsModel>();
    m.invoke_install_local();
    let picked = picks.recv().await.unwrap();
    assert!(m.get_busy() && m.get_picking());
    let action = label(app, "Show screenshots for Fixture same-project");
    assert_eq!(action.accessible_enabled(), Some(false));
    action.invoke_accessible_default_action();
    m.invoke_expand("modrinth:same-project".into());
    turn().await;
    assert!(galleries.try_recv().is_err());
    assert!(m.get_expanded_key().is_empty());
    picked.send(None).unwrap();
    settled(app).await;
    m.invoke_expand("modrinth:same-project".into());
    let (key, reply) = galleries.recv().await.unwrap();
    assert_eq!(key, "modrinth:same-project");
    reply.send(Ok(vec![])).unwrap();
    until("gallery after picker", || !m.get_gallery_loading()).await;
    m.invoke_expand("modrinth:same-project".into());
    assert!(m.get_expanded_key().is_empty());
    m.invoke_search("modrinth".into());
    let (_, _, _, _, reply) = next_search(searches).await;
    m.invoke_expand("modrinth:same-project".into());
    assert!(galleries.try_recv().is_err());
    assert!(m.get_expanded_key().is_empty());
    let mut client = project("modrinth", "client");
    client.server_support = "unsupported".into();
    reply
        .send(Ok(vec![project("modrinth", "same-project"), client]))
        .unwrap();
    until("guarded gallery search", || !m.get_searching()).await;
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
    let publication: PublicationSlot = Arc::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let attempts = Arc::new(AtomicUsize::new(0));
    let (waiting_tx, mut waiting_rx) = tokio::sync::mpsc::unbounded_channel();
    let (images_tx, mut images_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, Reply<Vec<u8>>)>();
    let (versions_tx, mut versions_rx) =
        tokio::sync::mpsc::unbounded_channel::<Reply<Vec<String>>>();
    let deps = ModsDependencies {
        game_versions: Arc::new(move || {
            let (tx, rx) = tokio::sync::oneshot::channel();
            versions_tx.send(tx).unwrap();
            Box::pin(async { rx.await.unwrap_or_else(|_| Err("cancelled fixture".into())) })
        }),
        catalog: Arc::new(OfflineCatalog),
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
        before_publish: Arc::new({
            let publication = publication.clone();
            move |kind, publish| hold_publication(&publication, kind, publish)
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
        media_waiting: Arc::new(move || {
            let _ = waiting_tx.send(());
        }),
        icon_attempt: Arc::new({
            let attempts = attempts.clone();
            move || {
                attempts.fetch_add(1, Ordering::AcqRel);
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
    fixture_open(&app, "alpha");
    settled(&app).await;
    let m = app.global::<ModsModel>();
    assert!(versions_rx.try_recv().is_err());
    show_search(&app);
    let entry = versions_rx.recv().await.unwrap();
    assert_eq!(m.get_mc_versions().row_data(0).unwrap(), "1.21.1");
    m.invoke_version_selected("custom.*".into());
    entry.send(Err("offline".into())).unwrap();
    until("version failure", || !m.get_versions_loading()).await;
    assert_eq!(m.get_mc_version(), "custom.*");
    assert!(!m.get_versions_error().is_empty());
    m.invoke_load_versions();
    let retry = versions_rx.recv().await.unwrap();
    retry
        .send(Ok(vec!["26.1".into(), "1.21.1".into()]))
        .unwrap();
    until("version retry", || !m.get_versions_loading()).await;
    assert_eq!(m.get_mc_version(), "custom.*");
    assert_eq!(m.get_mc_versions().row_data(0).unwrap(), "custom.*");
    assert!(m.get_versions_error().is_empty());
    m.invoke_version_selected("1.21.1".into());
    m.invoke_load_versions();
    let late = versions_rx.recv().await.unwrap();
    fixture_open(&app, "beta");
    settled(&app).await;
    show_search(&app);
    let next = versions_rx.recv().await.unwrap();
    let _ = late.send(Ok(vec!["wrong-old-server".into()]));
    next.send(Ok(vec!["1.21.2".into()])).unwrap();
    until("new server versions", || !m.get_versions_loading()).await;
    assert!(!m.get_mc_versions().iter().any(|v| v == "wrong-old-server"));
    fixture_open(&app, "alpha");
    settled(&app).await;
    show_search(&app);
    versions_rx.recv().await.unwrap().send(Ok(vec![])).unwrap();
    until("final version entry", || !m.get_versions_loading()).await;
    // Later mutation/server-switch tests need no more catalog results; cancelling
    // their queued synthetic senders is safe and never falls back to real HTTP.
    mutation_refresh_regression(&app, &c, &dir, &gates, &listings).await;
    refresh_error_regression(&app, &c, &dir, &gates, &listings, &publication).await;
    remote_icon_singleflight_regression(&app, &c, &mut images_rx, &calls).await;
    retired_refresh_icons(&app, &c, &gates, &calls, &attempts).await;
    media_cancel_regression(&app, &c, &calls, &mut images_rx, &mut waiting_rx).await;
    media_class_fairness_regression(&c).await;
    c.close(&app);
    app.hide().unwrap();
}

// Fresh controller resources/hook/channel, not a purported drain of the previous
// cancellation test. Late workers keep THEIR captured dependencies and permits.
// Only the exact target request can enter the gate; no take-next-worker hook.
async fn media_class_fairness_regression(previous: &ModsController) {
    use std::{
        future::Future,
        task::{Context, Poll},
    };
    const ACTIVE_URL: &str = "https://fixture.invalid/held-gallery-decoder.png";
    const ICON_URL: &str = "https://fixture.invalid/fair-small-icon.png";
    const UNRELATED_URL: &str = "https://fixture.invalid/late-previous-scenario.png";
    // Do not borrow the previous scenario's cancellation token, directory epoch,
    // visibility or shutdown state. These paths are labels, never loaded from disk.
    let settings = Settings {
        servers_dir: "/synthetic-only/media-fairness".into(),
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let scope = Scope {
        generation: 1,
        epoch: core.directory_epoch.load(Ordering::Acquire),
        identity: mods::Identity {
            id: "fairness-fixture".into(),
            root: settings.server_folder("fairness-fixture"),
            core: "fabric".into(),
            mc: "1.21.1".into(),
        },
        settings,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(Gate::new());
    let decode_order = Arc::new(Mutex::new(Vec::new()));
    let (images_tx, mut images) =
        tokio::sync::mpsc::unbounded_channel::<(String, Reply<Vec<u8>>)>();
    let deps = ModsDependencies {
        catalog: Arc::new(OfflineCatalog),
        image: Arc::new(move |url| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            images_tx.send((url, tx)).unwrap();
            Box::pin(async {
                rx.await
                    .unwrap_or_else(|_| Err("isolated fixture cancelled".into()))
            })
        }),
        before_image_decode: Arc::new({
            let gate = gate.clone();
            let order = decode_order.clone();
            move |url, edge| {
                order.lock().unwrap().push((url.to_owned(), edge));
                if url == ACTIVE_URL {
                    gate.wait();
                }
            }
        }),
        ..Default::default()
    };
    // Same production constructor/admission code, but no connect(), callbacks,
    // timer, local-icon refresh or shared Session/cache/semaphore test state.
    let c = ModsController::new(previous.weak.clone(), core, deps);
    {
        let mut session = c.session();
        session.generation = scope.generation;
        session.scope = Some(scope.clone());
    }
    assert!(!Arc::ptr_eq(&c.core, &previous.core));
    assert!(!Arc::ptr_eq(&c.data, &previous.data));
    assert!(!Arc::ptr_eq(
        &c.core.directory_epoch,
        &previous.core.directory_epoch,
    ));
    assert!(!Arc::ptr_eq(&c.core.ui_visible, &previous.core.ui_visible,));
    assert!(!Arc::ptr_eq(&c.core.quitting, &previous.core.quitting));
    assert!(!scope.cancel.load(Ordering::Acquire));
    assert!(!cancel.load(Ordering::Acquire));
    assert!(!Arc::ptr_eq(&scope.cancel, &cancel));
    assert_eq!(scope.epoch, c.core.directory_epoch.load(Ordering::Acquire));
    assert!(c.core.ui_visible.load(Ordering::Acquire));
    assert!(!c.core.quitting.load(Ordering::Acquire));
    let installed = c.scope().unwrap();
    assert_eq!(installed.generation, scope.generation);
    assert_eq!(c.session().generation, scope.generation);
    assert_eq!(installed.epoch, scope.epoch);
    assert_eq!(installed.identity, scope.identity);
    assert_eq!(
        scope.identity.root,
        scope.settings.server_folder(&scope.identity.id),
    );
    assert!(Arc::ptr_eq(&installed.cancel, &scope.cancel));
    assert!(
        tokio::time::timeout(Duration::from_secs(5), c.validate(&scope))
            .await
            .unwrap()
            .is_ok()
    );
    assert!(!Arc::ptr_eq(&c.decode_slots, &previous.decode_slots));
    assert!(!Arc::ptr_eq(&c.image_slots, &previous.image_slots));
    assert!(!Arc::ptr_eq(&c.cache, &previous.cache));
    assert!(!Arc::ptr_eq(
        &c.deps.before_image_decode,
        &previous.deps.before_image_decode,
    ));
    // Adversarial hook call BEFORE the target. It is recorded (not filtered or
    // erased), but cannot steal/consume the gate as a take-next-worker hook did.
    (c.deps.before_image_decode)(UNRELATED_URL, 128);
    assert!(!gate.entered.load(Ordering::Acquire));
    let mut cx = Context::from_waker(futures_util::task::noop_waker_ref());

    // Explicitly cancelled/expired siblings must be rejected without HTTP and
    // must not poison the live scope, installed generation or batch token.
    // image() checks cancellation/epoch; generation ownership is asserted on
    // Session here, not misrepresented as an image-level delivery guard.
    let cancelled_scope = Scope {
        generation: scope.generation + 1,
        cancel: Arc::new(AtomicBool::new(true)),
        ..scope.clone()
    };
    let expired_scope = Scope {
        epoch: scope.epoch + 1,
        cancel: Arc::new(AtomicBool::new(false)),
        ..scope.clone()
    };
    assert!(!Arc::ptr_eq(&cancelled_scope.cancel, &scope.cancel));
    assert!(!Arc::ptr_eq(&expired_scope.cancel, &scope.cancel));
    assert_ne!(cancelled_scope.generation, c.session().generation);
    for invalid in [&cancelled_scope, &expired_scope] {
        let mut rejected = Box::pin(c.image(UNRELATED_URL.into(), 128, invalid, &cancel));
        assert!(matches!(rejected.as_mut().poll(&mut cx), Poll::Ready(None)));
    }
    assert!(images.try_recv().is_err());
    assert!(!scope.cancel.load(Ordering::Acquire));
    assert!(!cancel.load(Ordering::Acquire));
    assert_eq!(c.session().generation, scope.generation);
    assert_eq!(c.scope().unwrap().generation, scope.generation);

    let mut active = Box::pin(c.image(ACTIVE_URL.into(), media::SCREENSHOT_EDGE, &scope, &cancel));
    assert!(matches!(active.as_mut().poll(&mut cx), Poll::Pending));
    let (requested, reply) = images.try_recv().unwrap();
    assert_eq!(requested, ACTIVE_URL);
    reply.send(Ok(png())).unwrap();
    assert!(matches!(active.as_mut().poll(&mut cx), Poll::Pending));
    tokio::time::timeout(
        Duration::from_secs(5),
        until("exact isolated gallery decoder held", || {
            gate.entered.load(Ordering::Acquire)
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        c.media_slots.available_permits(),
        3,
        "decode must not retain transport admission"
    );
    drop(active); // Detached blocking work must STILL own heavy memory/class/body.
    assert_eq!(c.decode_slots.available_permits(), 0);
    assert_eq!(c.gallery_decode_lane.available_permits(), 0);
    assert_eq!(c.image_slots.available_permits(), 5);

    let mut galleries = Vec::new();
    for i in 0..3 {
        let mut job = Box::pin(c.image(
            format!("https://fixture.invalid/fair-gallery-{i}.png"),
            media::SCREENSHOT_EDGE,
            &scope,
            &cancel,
        ));
        assert!(matches!(job.as_mut().poll(&mut cx), Poll::Pending));
        images.try_recv().unwrap().1.send(Ok(png())).unwrap();
        assert!(matches!(job.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(c.media_slots.available_permits(), 3);
        galleries.push(job);
    }
    let mut icon = Box::pin(c.image(ICON_URL.into(), 128, &scope, &cancel));
    assert!(matches!(icon.as_mut().poll(&mut cx), Poll::Pending));
    images.try_recv().unwrap().1.send(Ok(png())).unwrap();
    assert!(matches!(icon.as_mut().poll(&mut cx), Poll::Pending));
    assert_eq!(c.icon_decode_lane.available_permits(), 0);
    assert_eq!(
        c.media_slots.available_permits(),
        3,
        "all completed downloads release their slots"
    );

    // Five bodies resident; the sixth may fetch. The seventh must NOT fetch,
    // even though there are two free network slots (separate byte-residency cap).
    let mut sixth = Box::pin(c.image(
        "https://fixture.invalid/sixth-body.png".into(),
        128,
        &scope,
        &cancel,
    ));
    assert!(matches!(sixth.as_mut().poll(&mut cx), Poll::Pending));
    let sixth_reply = images.try_recv().unwrap().1;
    assert_eq!(c.image_slots.available_permits(), 0);
    assert_eq!(c.media_slots.available_permits(), 2);
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut seventh = Box::pin(c.image(
        "https://fixture.invalid/cancelled-seventh.png".into(),
        128,
        &scope,
        &cancelled,
    ));
    assert!(matches!(seventh.as_mut().poll(&mut cx), Poll::Pending));
    assert!(
        images.try_recv().is_err(),
        "resident-body overflow may not admit HTTP"
    );
    cancelled.store(true, Ordering::Release);
    drop(sixth);
    drop(sixth_reply);
    assert!(matches!(seventh.as_mut().poll(&mut cx), Poll::Ready(None)));
    assert!(
        images.try_recv().is_err(),
        "cancelled residency waiter must not admit HTTP"
    );

    gate.release();
    let image = tokio::time::timeout(Duration::from_secs(5), icon.as_mut())
        .await
        .unwrap();
    assert!(image.is_some());
    assert_eq!(
        &*decode_order.lock().unwrap(),
        &[
            (UNRELATED_URL.to_owned(), 128),
            (ACTIVE_URL.to_owned(), media::SCREENSHOT_EDGE),
            (ICON_URL.to_owned(), 128),
        ],
        "small icon must pass the queued gallery lane; heavy work stays serialized"
    );
    for job in &mut galleries {
        assert!(tokio::time::timeout(Duration::from_secs(5), job.as_mut())
            .await
            .unwrap()
            .is_some());
    }
    assert!(
        c.cache
            .get(&format!("remote:{}:{ACTIVE_URL}", media::SCREENSHOT_EDGE))
            .is_none(),
        "a dropped blocking caller may not publish/cache its abandoned result"
    );
    assert_eq!(c.media_slots.available_permits(), 3);
    assert_eq!(c.image_slots.available_permits(), 6);
    assert_eq!(c.icon_decode_lane.available_permits(), 1);
    assert_eq!(c.gallery_decode_lane.available_permits(), 1);
    assert_eq!(c.decode_slots.available_permits(), 1);
    assert!(!scope.cancel.load(Ordering::Acquire));
    assert_eq!(c.session().generation, scope.generation);
}

async fn retired_refresh_icons(
    app: &AppWindow,
    c: &ModsController,
    gates: &Mutex<std::collections::VecDeque<Arc<Gate>>>,
    calls: &AtomicUsize,
    attempts: &AtomicUsize,
) {
    let m = app.global::<ModsModel>();
    fixture_open(app, "alpha");
    settled(app).await;
    show_search(app);
    until("initial browse before icon retirement fixture", || {
        m.get_search_completed()
    })
    .await;
    // The initial Popular result is genuinely accepted. Retire it before
    // seeding an interrupted revision; otherwise the synthetic projects below
    // inherit its completion flag and are valid retry targets after Show.
    c.invalidate_search(app);
    for action in ["hidden", "quick-show", "cancelled"] {
        let mut p = project("modrinth", action);
        p.icon = format!("https://fixture.invalid/retired-{action}.png");
        {
            let mut d = c.session();
            d.projects = vec![p];
            d.projects_revision = Some(d.revision);
        }
        let before = calls.load(Ordering::Acquire);
        let before_attempts = attempts.load(Ordering::Acquire);
        let gate = Arc::new(Gate::new());
        gates.lock().unwrap().push_back(gate.clone());
        m.invoke_refresh();
        until("retirement listing held", || {
            gate.entered.load(Ordering::Acquire)
        })
        .await;
        if action != "cancelled" {
            c.core.ui_visible.store(false, Ordering::Release);
            m.invoke_suspend_search();
            if action == "quick-show" {
                c.core.ui_visible.store(true, Ordering::Release);
            }
        } else {
            m.invoke_cancel_work();
        }
        assert!(
            !m.get_search_completed(),
            "{action} accepted a retired search"
        );
        gate.release();
        settled(app).await;
        assert_eq!(
            attempts.load(Ordering::Acquire),
            before_attempts,
            "retired listing attempted an icon batch"
        );
        assert_eq!(
            calls.load(Ordering::Acquire),
            before,
            "retired listing fetched icons"
        );
        c.core.ui_visible.store(true, Ordering::Release);
        m.invoke_refresh();
        settled(app).await;
        assert_eq!(
            attempts.load(Ordering::Acquire),
            before_attempts,
            "refresh attempted a retired icon batch"
        );
        assert_eq!(
            calls.load(Ordering::Acquire),
            before,
            "refresh revived retired icons"
        );
        assert!(
            m.get_installed().row_count() > 0,
            "installed refresh was lost"
        );
    }
}

// The manual poll is intentional: the queued semaphore future is proven
// pending, then cancellation, permit release and its next poll happen in one
// turn without giving the 30ms cancellation timer a chance to run.
async fn media_cancel_regression(
    app: &AppWindow,
    c: &ModsController,
    calls: &AtomicUsize,
    images: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Reply<Vec<u8>>)>,
    waiting: &mut tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    use std::{
        future::Future,
        task::{Context, Poll},
    };
    let m = app.global::<ModsModel>();
    for action in ["cancel", "modal", "hide", "route", "epoch"] {
        if !m.get_ready() {
            fixture_open(app, "alpha");
            settled(app).await;
            show_search(app);
            until("initial browse before queued media fixture", || {
                m.get_search_completed()
            })
            .await;
        }
        show_search(app);
        let scope = c.scope().unwrap();
        let holder_cancel = Arc::new(AtomicBool::new(false));
        let mut holders = Vec::new();
        let mut cx = Context::from_waker(futures_util::task::noop_waker_ref());
        for i in 0..3 {
            let url = format!("https://fixture.invalid/holder-{action}-{i}.png");
            let mut worker = Box::pin(c.image(url, 128, &scope, &holder_cancel));
            assert!(matches!(worker.as_mut().poll(&mut cx), Poll::Pending));
            holders.push(worker);
        }
        let mut replies = Vec::new();
        for _ in 0..3 {
            replies.push(images.try_recv().unwrap().1);
        }
        assert_eq!(c.media_slots.available_permits(), 0);
        let token = Arc::new(AtomicBool::new(false));
        let future = c.image(
            format!("https://fixture.invalid/manual-{action}.png"),
            if action == "modal" {
                media::SCREENSHOT_EDGE
            } else {
                128
            },
            &scope,
            &token,
        );
        let mut future = std::pin::pin!(future);
        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
        // This notification is from the actually pending acquisition above.
        waiting.try_recv().unwrap();
        let before = calls.load(Ordering::Acquire);
        token.store(true, Ordering::Release);
        // Give the manual future a permit synchronously, without scheduling any
        // timer or relying on a short absence window.
        drop(holders.remove(0));
        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Ready(None)));
        assert_eq!(
            calls.load(Ordering::Acquire),
            before,
            "cancelled queued image admitted"
        );
        drop(holders);
        drop(replies);

        // Production refresh admits the batch; the hook only fires after its
        // acquire was polled Pending. Keep its actual running flag until Drop.
        while waiting.try_recv().is_ok() {}
        let permits = c.media_slots.clone().acquire_many_owned(3).await.unwrap();
        let mut p = project("modrinth", action);
        p.icon = format!("https://fixture.invalid/queued-{action}.png");
        {
            let mut d = c.session();
            d.projects = vec![p];
            d.projects_revision = Some(d.revision);
        }
        m.invoke_refresh();
        tokio::time::timeout(Duration::from_secs(5), waiting.recv())
            .await
            .unwrap()
            .unwrap();
        let running = c.session().remote_icons.as_ref().unwrap().running.clone();
        let before = calls.load(Ordering::Acquire);
        match action {
            "cancel" => m.invoke_cancel_work(),
            "modal" => {
                show_installed(app);
                m.invoke_request_delete("keep.jar".into());
                assert!(m.get_delete_confirm());
            }
            "hide" => {
                c.core.ui_visible.store(false, Ordering::Release);
                m.invoke_suspend_search();
            }
            "route" => m.invoke_close(),
            "epoch" => {
                c.core.directory_epoch.fetch_add(1, Ordering::AcqRel);
                m.invoke_close();
            }
            _ => unreachable!(),
        }
        drop(permits);
        until("queued icon batch retired", || {
            !running.load(Ordering::Acquire)
        })
        .await;
        assert_eq!(
            calls.load(Ordering::Acquire),
            before,
            "{action} admitted queued request"
        );
        if action == "modal" {
            m.invoke_cancel();
        }
        c.core.ui_visible.store(true, Ordering::Release);
    }
    fixture_open(app, "alpha");
    settled(app).await;
    show_search(app);
    m.invoke_query_edited("new revision".into());
    m.invoke_search("modrinth".into());
    let (url, reply) = tokio::time::timeout(Duration::from_secs(5), images.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(url, "https://fixture.invalid/new-revision.png");
    reply.send(Ok(png())).unwrap();
    until("new revision batch retired", || !icon_batch_running(c)).await;

    // A downloaded full-quality image can also wait for the single decoder.
    // Cancellation must be checked AFTER that wait, before spawn_blocking.
    let scope = c.scope().unwrap();
    let decoder = c.decode_slots.clone().acquire_owned().await.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let url = "https://fixture.invalid/cancelled-decoder-1600.png";
    let mut future = Box::pin(c.image(url.into(), media::SCREENSHOT_EDGE, &scope, &cancel));
    let mut cx = Context::from_waker(futures_util::task::noop_waker_ref());
    assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
    let (requested, reply) = images.try_recv().unwrap();
    assert_eq!(requested, url);
    reply.send(Ok(png())).unwrap();
    assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
    assert_eq!(c.decode_slots.available_permits(), 0);
    cancel.store(true, Ordering::Release);
    drop(decoder);
    assert!(matches!(future.as_mut().poll(&mut cx), Poll::Ready(None)));
    assert!(c
        .cache
        .get(&format!("remote:{}:{url}", media::SCREENSHOT_EDGE))
        .is_none());
    assert_eq!(c.decode_slots.available_permits(), 1);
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
    // Refresh cannot steal search focus before navigating to installed actions.
    m.invoke_refresh();
    settled(app).await;
    key(app, "x");
    assert_eq!(m.get_query(), "focusx", "refresh replaced query focus");
    m.invoke_query_edited("".into());
    show_installed(app);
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
            m.invoke_confirm_delete(m.get_confirm_ticket());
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
        assert!(c.session().refresh_pending.is_none());
    }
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
    m.invoke_confirm_delete(m.get_confirm_ticket());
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
    fixture_open(app, "beta");
    settled(app).await;
    let beta = m.get_installed();
    old.release();
    turn().await;
    assert_eq!(m.get_server_id(), "beta");
    assert_eq!(m.get_installed(), beta);
    assert_eq!(m.get_installed().row_count(), 0);
    assert!(!c.session().refreshing);
    fixture_open(app, "alpha");
    settled(app).await;
}

async fn refresh_error_regression(
    app: &AppWindow,
    c: &ModsController,
    dir: &std::path::Path,
    gates: &Mutex<std::collections::VecDeque<Arc<Gate>>>,
    listings: &AtomicUsize,
    publication: &PublicationSlot,
) {
    let m = app.global::<ModsModel>();
    let saved = dir.with_extension("saved");
    let malformed_row = dir.join("not-a-file.jar");
    let not_dir = "Mods destination is not a directory";
    let not_file = "Mods require regular files, not symlinks or special files";
    let model = m.get_installed();
    let rows = installed_state(app);
    fs::rename(dir, &saved).unwrap();
    fs::write(dir, "not a directory").unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(m.get_error(), not_dir);

    fs::remove_file(dir).unwrap();
    fs::rename(&saved, dir).unwrap();
    fs::create_dir(&malformed_row).unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(
        m.get_error(),
        not_file,
        "second manual failure replaces first"
    );
    assert_eq!(installed_state(app), rows);
    assert_eq!(m.get_installed(), model);
    assert!(m.get_installed_snapshot());

    // A polling snapshot is already in flight when the manual retry queues.
    // A later tick must not downgrade the coalesced request.
    let held = Arc::new(Gate::new());
    gates.lock().unwrap().push_back(held.clone());
    let count = listings.load(Ordering::Acquire);
    c.request_refresh(app, RefreshIntent::Automatic);
    until("automatic listing held", || {
        held.entered.load(Ordering::Acquire)
    })
    .await;
    fs::remove_dir(&malformed_row).unwrap();
    fs::rename(dir, &saved).unwrap();
    fs::write(dir, "not a directory").unwrap();
    m.invoke_refresh();
    c.request_refresh(app, RefreshIntent::Automatic);
    assert_eq!(listings.load(Ordering::Acquire), count + 1);
    held.release();
    settled(app).await;
    assert_eq!(listings.load(Ordering::Acquire), count + 2);
    assert_eq!(
        m.get_error(),
        not_dir,
        "queued manual retry lost its intent"
    );
    assert_eq!(installed_state(app), rows);

    fs::remove_file(dir).unwrap();
    fs::rename(&saved, dir).unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert!(m.get_error().is_empty(), "listing recovered");

    // A manual retry queued behind an old automatic snapshot must not replace
    // a newer partial-delete report, even if reconciliation itself fails.
    let a = dir.join("partial-a.jar");
    let b = dir.join("partial-b.jar");
    fs::write(&a, "delete").unwrap();
    fs::write(&b, "keep replacement").unwrap();
    m.invoke_refresh();
    settled(app).await;
    let before_partial = installed_state(app);
    let old = Arc::new(Gate::new());
    let next = Arc::new(Gate::new());
    gates.lock().unwrap().extend([old.clone(), next.clone()]);
    let count = listings.load(Ordering::Acquire);
    c.request_refresh(app, RefreshIntent::Automatic);
    until("pre-mutation automatic listing held", || {
        old.entered.load(Ordering::Acquire)
    })
    .await;
    m.invoke_refresh();
    assert!(c.session().refresh_pending.is_some());
    assert_eq!(listings.load(Ordering::Acquire), count + 1);

    m.invoke_toggle_selection();
    m.invoke_select_row("partial-a.jar".into());
    m.invoke_select_row("partial-b.jar".into());
    m.invoke_request_batch("delete".into());
    assert_eq!(m.get_confirm_count(), 2);
    let original = tempfile::tempdir_in(dir.parent().unwrap()).unwrap();
    replace_equal_metadata(&b, &original.path().join("original.jar"));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    *publication.lock().unwrap() = Some(("work", tx));
    m.invoke_confirm_delete(m.get_confirm_ticket());
    let publish = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(!a.exists() && b.exists() && m.get_busy());
    fs::create_dir(&malformed_row).unwrap();
    publish();
    until(
        "partial delete reported before old listing released",
        || !m.get_busy(),
    )
    .await;
    let partial = m.get_error();
    assert!(partial.starts_with("partial-b.jar: ") && partial.contains("changed"));
    assert!(m.get_refreshing());
    assert_eq!(listings.load(Ordering::Acquire), count + 1);
    assert_eq!(
        mods::list(&c.scope().unwrap().identity).err().as_deref(),
        Some(not_file)
    );
    old.release();
    until("failed reconciliation listing held", || {
        next.entered.load(Ordering::Acquire)
    })
    .await;
    assert_eq!(m.get_error(), partial);
    next.release();
    settled(app).await;
    assert_eq!(listings.load(Ordering::Acquire), count + 2);
    assert_eq!(
        m.get_error(),
        partial,
        "manual retry from the old revision replaced mutation details"
    );
    assert_eq!(installed_state(app), before_partial);
    assert_eq!(m.get_installed(), model);
    assert!(m.get_installed_snapshot());

    c.request_refresh(app, RefreshIntent::Automatic);
    settled(app).await;
    assert_eq!(listings.load(Ordering::Acquire), count + 3);
    assert_eq!(
        m.get_error(),
        partial,
        "polling failure replaced mutation details"
    );
    fs::remove_dir(&malformed_row).unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(
        m.get_error(),
        partial,
        "successful retry cleared unrelated details"
    );
    assert!(!installed_state(app)
        .iter()
        .any(|(name, _)| name == "partial-a.jar"));
    m.invoke_toggle_selection();
    m.invoke_dismiss_error();
    fs::remove_file(b).unwrap();
    m.invoke_refresh();
    settled(app).await;
    assert_eq!(installed_state(app), rows);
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
    show_search(app);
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
    m.invoke_query_edited("".into());
    click(app, "ModsTab::custom-toggle");
    edit(app, "ModsTab::mc-custom", "1.21.3");
    until("filtered browse before seeded icon result", || {
        m.get_search_completed()
    })
    .await;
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
    c.session().projects_revision = Some(revision);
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
    m.invoke_suspend_search();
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
    c.session().projects_revision = Some(current_revision);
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
    m.invoke_suspend_search();
    c.session().projects = projects.clone();
    let revision = c.session().revision;
    c.session().projects_revision = Some(revision);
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
    fixture_open(app, "beta");
    settled(app).await;
    until("server switch cancels icons", || {
        !running.load(Ordering::Acquire)
    })
    .await;
    assert!(switching.is_closed());
    assert_eq!(m.get_remote_results().row_count(), 0);
    assert_eq!(c.media_slots.available_permits(), 3);
}
