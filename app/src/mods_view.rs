//! Production Mods controller. All filesystem, ZIP, hashing, HTTP and decoding
//! work is off the UI thread. Completion guards use server+directory epochs,
//! search revisions and source-qualified keys, never row indices.
use crate::services::api::{curseforge, modrinth};
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::{mod_icons, mods},
        settings::Settings,
    },
    AppWindow, GalleryImage, InstalledMod, ModProject, ModsModel, Nav, ServerView, ToastsModel,
};
use mods::media;
mod native_drop;
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
#[derive(Clone, Debug)]
pub(crate) struct Project {
    pub source: String,
    pub id: String,
    pub title: String,
    pub description: String,
    pub downloads: i64,
    pub versions: String,
    pub server_support: String,
    pub icon: String,
    pub web_url: String,
}
impl Project {
    fn key(&self) -> String {
        format!("{}:{}", self.source, self.id)
    }
}
fn mr(p: modrinth::ModrinthProject) -> Project {
    let web_url = format!("https://modrinth.com/project/{}", p.project_id);
    Project {
        source: "modrinth".into(),
        id: p.project_id,
        title: p.title,
        description: p.description.unwrap_or_default(),
        downloads: p.downloads,
        versions: p
            .game_versions
            .into_iter()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .join(", "),
        server_support: p.server_side.unwrap_or_else(|| "unknown".into()),
        icon: p.icon_url.unwrap_or_default(),
        web_url,
    }
}
fn cf(p: curseforge::CfMod) -> Project {
    let web_url = format!("https://www.curseforge.com/minecraft/mc-mods/{}", p.slug);
    Project {
        source: "curseforge".into(),
        id: p.id.to_string(),
        title: p.name,
        description: p.summary,
        downloads: p.downloadCount,
        versions: p
            .latestFilesIndexes
            .into_iter()
            .filter_map(|v| v.gameVersion)
            .take(3)
            .collect::<Vec<_>>()
            .join(", "),
        server_support: "catalog only".into(),
        icon: p.logo.and_then(|l| l.url).unwrap_or_default(),
        web_url,
    }
}
type Fetch = Arc<dyn Fn(String, u64) -> Job<Result<tempfile::NamedTempFile, String>> + Send + Sync>;
type Pick = Arc<dyn Fn() -> Job<Option<PathBuf>> + Send + Sync>;
type ImageFetch = Arc<dyn Fn(String) -> Job<Result<Vec<u8>, String>> + Send + Sync>;
type GameVersions = Arc<dyn Fn() -> Job<Result<Vec<String>, String>> + Send + Sync>;
#[derive(Clone, Debug)]
pub(crate) struct PreviewSource {
    url: String,
    fallback: Option<String>,
}
impl PreviewSource {
    fn new(preferred: &str, alternate: Option<&str>) -> Option<Self> {
        let safe = |s: &str| s.len() <= 4096 && media::http_url(s).is_ok();
        let alternate = alternate.filter(|s| safe(s));
        if safe(preferred) {
            Some(Self {
                url: preferred.into(),
                fallback: alternate.filter(|s| *s != preferred).map(Into::into),
            })
        } else {
            alternate.map(|url| Self {
                url: url.into(),
                fallback: None,
            })
        }
    }
}
fn mr_preview(p: modrinth::ModrinthProject) -> Vec<PreviewSource> {
    p.gallery
        .into_iter()
        // Full source first: an optimized catalog URL may itself be a tiny
        // raster. A larger decode edge cannot restore details lost upstream.
        .filter_map(|g| {
            PreviewSource::new(g.fallback_url().unwrap_or_else(|| g.url()), Some(g.url()))
        })
        .take(media::GALLERY_LIMIT)
        .collect()
}
pub(crate) trait Catalog: Send + Sync {
    fn page(&self, request: SearchRequest) -> Job<Result<ProjectPage, String>> {
        let result = self.search(
            request.source,
            request.query,
            request.mc,
            request.core,
            request.key,
        );
        Box::pin(async move { result.await.map(|items| ProjectPage { items, total: None }) })
    }
    fn search(
        &self,
        source: String,
        query: String,
        mc: String,
        core: String,
        key: String,
    ) -> Job<Result<Vec<Project>, String>>;
    fn project(&self, id: String) -> Job<Result<Project, String>>;
    fn versions(
        &self,
        id: String,
        mc: String,
        loader: String,
    ) -> Job<Result<Vec<modrinth::ModrinthVersion>, String>>;
    fn update(
        &self,
        hash: String,
        mc: String,
        loader: String,
    ) -> Job<Result<modrinth::ModrinthVersion, String>>;
    fn gallery(&self, project: Project, key: String) -> Job<Result<Vec<PreviewSource>, String>>;
}
struct NativeCatalog;
pub(crate) struct SearchRequest {
    source: String,
    query: String,
    mc: String,
    core: String,
    key: String,
    limit: usize,
    offset: usize,
}
pub(crate) struct ProjectPage {
    items: Vec<Project>,
    total: Option<u64>,
}
impl Catalog for NativeCatalog {
    fn page(&self, r: SearchRequest) -> Job<Result<ProjectPage, String>> {
        Box::pin(async move {
            let c = mods::capability(&r.core);
            let (items, total) = if r.source == "curseforge" {
                let class = if c.project_type == "plugin" {
                    curseforge::MinecraftClass::BukkitPlugins
                } else {
                    curseforge::MinecraftClass::Mods
                };
                let (items, total) = curseforge::minecraft_search_page(
                    &r.key,
                    class,
                    &r.query,
                    crate::services::server::worlds::game_version_filter(&r.mc).unwrap_or(""),
                    c.loader,
                    r.limit,
                    r.offset,
                )
                .await?;
                (
                    items
                        .into_iter()
                        .map(|p| {
                            let mut row = cf(p);
                            if c.project_type == "plugin" {
                                row.web_url = row.web_url.replace("/mc-mods/", "/bukkit-plugins/");
                            }
                            row
                        })
                        .collect(),
                    total,
                )
            } else {
                let (items, total) = modrinth::search_page(
                    &r.query,
                    c.project_type,
                    &[c.loader.into()],
                    crate::services::server::worlds::game_version_filter(&r.mc),
                    r.limit,
                    r.offset,
                )
                .await?;
                (items.into_iter().map(mr).collect(), total)
            };
            Ok(ProjectPage { items, total })
        })
    }
    fn search(
        &self,
        source: String,
        query: String,
        mc: String,
        core: String,
        key: String,
    ) -> Job<Result<Vec<Project>, String>> {
        Box::pin(async move {
            let c = mods::capability(&core);
            if source == "curseforge" {
                let class = if c.project_type == "plugin" {
                    curseforge::MinecraftClass::BukkitPlugins
                } else {
                    curseforge::MinecraftClass::Mods
                };
                Ok(curseforge::minecraft_search(
                    &key,
                    class,
                    &query,
                    crate::services::server::worlds::game_version_filter(&mc).unwrap_or(""),
                    c.loader,
                )
                .await?
                .into_iter()
                .take(40)
                .map(cf)
                .collect())
            } else {
                Ok(modrinth::search(
                    &query,
                    c.project_type,
                    &[c.loader.into()],
                    crate::services::server::worlds::game_version_filter(&mc),
                    40,
                )
                .await?
                .into_iter()
                .take(40)
                .map(mr)
                .collect())
            }
        })
    }
    fn project(&self, id: String) -> Job<Result<Project, String>> {
        Box::pin(async move {
            modrinth::projects_bulk(std::slice::from_ref(&id))
                .await?
                .into_iter()
                .find(|p| p.project_id == id)
                .map(mr)
                .ok_or("Modrinth project was not found".into())
        })
    }
    fn versions(
        &self,
        id: String,
        mc: String,
        loader: String,
    ) -> Job<Result<Vec<modrinth::ModrinthVersion>, String>> {
        Box::pin(async move {
            modrinth::project_versions(
                &id,
                crate::services::server::worlds::game_version_filter(&mc),
                Some(&loader),
            )
            .await
        })
    }
    fn update(
        &self,
        hash: String,
        mc: String,
        loader: String,
    ) -> Job<Result<modrinth::ModrinthVersion, String>> {
        Box::pin(async move { modrinth::version_file_update(&hash, &mc, &loader).await })
    }
    fn gallery(&self, project: Project, key: String) -> Job<Result<Vec<PreviewSource>, String>> {
        Box::pin(async move {
            if project.source == "curseforge" {
                Ok(
                    curseforge::mods_bulk(&key, std::slice::from_ref(&project.id))
                        .await?
                        .into_iter()
                        .find(|p| p.id.to_string() == project.id)
                        .map(|p| {
                            p.screenshots
                                .into_iter()
                                .filter_map(|s| {
                                    PreviewSource::new(&s.url, s.thumbnailUrl.as_deref())
                                })
                                .take(media::GALLERY_LIMIT)
                                .collect()
                        })
                        .unwrap_or_default(),
                )
            } else {
                Ok(modrinth::projects_bulk(std::slice::from_ref(&project.id))
                    .await?
                    .into_iter()
                    .find(|p| p.project_id == project.id)
                    .map(mr_preview)
                    .unwrap_or_default())
            }
        })
    }
}
#[derive(Clone)]
pub(crate) struct ModsDependencies {
    pub catalog: Arc<dyn Catalog>,
    pub game_versions: GameVersions,
    pub fetch: Fetch,
    pub pick: Pick,
    pub image: ImageFetch,
    pub browser: Arc<dyn Fn(String) -> Result<(), String> + Send + Sync>,
    pub before_work: Arc<dyn Fn() + Send + Sync>,
    pub after_list: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub before_publish: PublishHook,
    #[cfg(test)]
    pub before_native_commit: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub media_waiting: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub icon_attempt: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    pub before_image_decode: BeforeImageDecodeHook,
}
#[cfg(test)]
type PublishHook = Arc<dyn Fn(&'static str, Box<dyn FnOnce() + Send>) + Send + Sync>;
#[cfg(test)]
type BeforeImageDecodeHook = Arc<dyn Fn(&str, u32) + Send + Sync>;
impl Default for ModsDependencies {
    fn default() -> Self {
        Self {
            browser: Arc::new(crate::services::platform::open_project_url),
            catalog: Arc::new(NativeCatalog),
            // Always Minecraft releases, never proxy software releases.
            game_versions: Arc::new(|| {
                Box::pin(crate::services::catalog::core_versions("vanilla", false))
            }),
            fetch: Arc::new(|url, cap| Box::pin(async move { mods::fetch(&url, cap).await })),
            pick: Arc::new(|| {
                Box::pin(async {
                    rfd::AsyncFileDialog::new()
                        .add_filter("JAR or ZIP", &["jar", "zip"])
                        .pick_file()
                        .await
                        .map(|f| f.path().to_path_buf())
                })
            }),
            image: Arc::new(|url| Box::pin(async move { media::image_bytes(&url).await })),
            before_work: Arc::new(|| {}),
            after_list: Arc::new(|| {}),
            #[cfg(test)]
            before_publish: Arc::new(|_, publish| publish()),
            #[cfg(test)]
            before_native_commit: Arc::new(|| {}),
            #[cfg(test)]
            media_waiting: Arc::new(|| {}),
            #[cfg(test)]
            icon_attempt: Arc::new(|| {}),
            #[cfg(test)]
            before_image_decode: Arc::new(|_, _| {}),
        }
    }
}
#[derive(Clone)]
struct Scope {
    generation: u64,
    epoch: u64,
    settings: Settings,
    identity: mods::Identity,
    cancel: Arc<AtomicBool>,
}
// A manual retry wins when requests share a listing in its admission revision.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RefreshIntent {
    Automatic,
    Manual,
}
#[derive(Default)]
struct Session {
    native_drops: native_drop::Drops,
    browser_request: u64,
    generation: u64,
    revision: u64,
    gallery: u64,
    scope: Option<Scope>,
    projects: Vec<Project>,
    projects_revision: Option<u64>,
    search_page: bool,
    search_visited: bool,
    selecting: bool,
    selected: BTreeSet<String>,
    installed: HashMap<String, mods::Installed>,
    confirm: Option<Confirmation>,
    confirm_ticket: i32,
    refreshing: bool,
    listing_revision: u64,
    refresh_pending: Option<(u64, RefreshIntent)>,
    listing_error: bool,
    icon_round: u64,
    remote_icons: Option<IconBatch>,
    work: Option<Arc<AtomicBool>>,
    pending_report: Option<WorkReport>,
    search_cancel: Option<Arc<AtomicBool>>,
    gallery_cancel: Option<Arc<AtomicBool>>,
    debounce: Option<Arc<AtomicBool>>,
    deferred_search: bool,
    version_request: u64,
    versions_loaded: bool,
    version_cancel: Option<Arc<AtomicBool>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Update,
    Delete,
}
impl Action {
    fn kind(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}
struct Confirmation {
    scope: Scope,
    ticket: i32,
    action: Action,
    targets: Vec<mods::Installed>,
    batch: bool,
}
#[derive(Default)]
struct Outcomes {
    changed: usize,
    current: usize,
    failed: usize,
    cancelled: usize,
    first_error: Option<(String, String)>,
}
type WorkReport = Box<dyn FnOnce(&ModsController, &AppWindow) + Send>;
struct IconBatch {
    revision: u64,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}
impl Session {
    fn cancel_icons(&mut self) {
        if let Some(batch) = self.remote_icons.take() {
            batch.cancel.store(true, Ordering::Release);
        }
    }
}
// Release single-flight admission on every exit, including cancellation/panic.
struct IconBatchGuard(Arc<AtomicBool>);
impl Drop for IconBatchGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
#[derive(Clone)]
pub(crate) struct ModsController {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    deps: ModsDependencies,
    data: Arc<Mutex<Session>>,
    cache: Arc<media::Cache>,
    media_slots: Arc<tokio::sync::Semaphore>,
    // Six bounded encoded bodies (including downloads/detached decoders), not
    // six concurrent decodes. Network permits cover transport ONLY.
    image_slots: Arc<tokio::sync::Semaphore>,
    // Each class may enqueue only one head at the shared heavy-memory gate.
    // Gallery source/copy jobs cannot fill its FIFO ahead of all small icons.
    icon_decode_lane: Arc<tokio::sync::Semaphore>,
    gallery_decode_lane: Arc<tokio::sync::Semaphore>,
    // ONE heavy job across local/remote icons, gallery decode AND pixel copy.
    decode_slots: Arc<tokio::sync::Semaphore>,
}
impl ModsController {
    fn new(weak: Weak<AppWindow>, core: Arc<CoreState>, deps: ModsDependencies) -> Self {
        Self {
            weak,
            core,
            deps,
            data: Arc::default(),
            cache: Arc::default(),
            media_slots: Arc::new(tokio::sync::Semaphore::new(3)),
            image_slots: Arc::new(tokio::sync::Semaphore::new(6)),
            icon_decode_lane: Arc::new(tokio::sync::Semaphore::new(1)),
            gallery_decode_lane: Arc::new(tokio::sync::Semaphore::new(1)),
            decode_slots: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    async fn decode_admission(
        &self,
        gallery: bool,
    ) -> Option<(
        tokio::sync::OwnedSemaphorePermit,
        tokio::sync::OwnedSemaphorePermit,
    )> {
        let lane = if gallery {
            &self.gallery_decode_lane
        } else {
            &self.icon_decode_lane
        };
        // Acquire the class lane BEFORE joining the common FIFO. Both permits
        // must live in the blocking closure, including after caller cancellation.
        let lane = lane.clone().acquire_owned().await.ok()?;
        let memory = self.decode_slots.clone().acquire_owned().await.ok()?;
        Some((lane, memory))
    }
    fn publish(&self, kind: &'static str, publish: impl FnOnce() + Send + 'static) {
        #[cfg(test)]
        (self.deps.before_publish)(kind, Box::new(publish));
        #[cfg(not(test))]
        {
            let _ = kind;
            publish();
        }
    }
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn scope(&self) -> Option<Scope> {
        self.session().scope.clone()
    }
    fn accepted(&self, app: &AppWindow, s: &Scope) -> bool {
        if app.global::<ServerView>().get_server_id() != s.identity.id {
            return false;
        }
        let current = {
            let d = self.session();
            d.generation == s.generation
                && d.scope.as_ref().is_some_and(|n| n.identity == s.identity)
        };
        if !current {
            return false;
        }
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch {
            self.close(app);
            self.error(app, "Server directory changed; reopen Mods");
            return false;
        }
        true
    }
    fn available(&self, app: &AppWindow) -> bool {
        self.available_with_viewer(app, false)
    }
    fn available_with_viewer(&self, app: &AppWindow, viewer: bool) -> bool {
        if self.core.quitting.load(Ordering::Acquire) {
            return false;
        }
        let m = app.global::<ModsModel>();
        self.foreground(app)
            && m.get_ready()
            && !m.get_busy()
            && !m.get_loading()
            && !m.get_picking()
            && !m.get_delete_confirm()
            && (viewer || m.get_viewer_index() < 0)
            && self.scope().is_some_and(|s| self.accepted(app, &s))
    }
    fn close(&self, app: &AppWindow) {
        self.cancel_native_drop(app);
        {
            let mut d = self.session();
            if let Some(s) = &d.scope {
                s.cancel.store(true, Ordering::Release);
            }
            if let Some(c) = &d.work {
                c.store(true, Ordering::Release);
            }
            if let Some(c) = &d.search_cancel {
                c.store(true, Ordering::Release);
            }
            if let Some(c) = &d.gallery_cancel {
                c.store(true, Ordering::Release);
            }
            d.generation += 1;
            if let Some(c) = d.debounce.take() {
                c.store(true, Ordering::Release);
            }
            d.deferred_search = false;
            d.search_page = false;
            d.search_visited = false;
            d.selecting = false;
            d.selected.clear();
            d.installed.clear();
            d.version_request += 1;
            d.versions_loaded = false;
            if let Some(c) = d.version_cancel.take() {
                c.store(true, Ordering::Release);
            }
            d.revision += 1;
            d.gallery += 1;
            d.scope = None;
            d.projects.clear();
            d.projects_revision = None;
            d.confirm = None;
            d.refreshing = false;
            d.refresh_pending = None;
            d.cancel_icons();
            d.work = None;
            d.pending_report = None;
        }
        let m = app.global::<ModsModel>();
        m.set_server_id("".into());
        m.set_active_page("installed".into());
        m.set_selecting(false);
        m.set_selected_count(0);
        m.set_core("".into());
        m.set_folder("".into());
        m.set_is_plugins(false);
        m.set_mc_version("".into());
        m.set_mc_versions(ModelRc::default());
        m.set_versions_loading(false);
        m.set_versions_error("".into());
        m.set_can_search(false);
        m.set_ready(false);
        m.set_loading(false);
        m.set_refreshing(false);
        m.set_installed_snapshot(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_dragging(false);
        self.dismiss_error(app);
        m.set_search_error("".into());
        m.set_searching(false);
        m.set_search_completed(false);
        m.set_remote_results(ModelRc::default());
        m.set_installed(ModelRc::default());
        m.set_installed_query("".into());
        m.set_visible_count(0);
        m.set_viewer_index(-1);
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
        m.set_expanded_key("".into());
        m.set_expanded_index(-1);
        m.set_delete_confirm(false);
        m.set_target("".into());
        m.set_confirm_kind("".into());
        m.set_confirm_count(0);
        m.set_progress("".into());
        m.set_query("".into());
        m.set_source("modrinth".into());
        reset_page(app);
    }
    fn open(&self, app: &AppWindow, id: &str) {
        if !self.foreground(app) || app.global::<ServerView>().get_server_id() != id {
            return;
        }
        self.close(app);
        let generation = self.session().generation;
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        let m = app.global::<ModsModel>();
        m.set_loading(true);
        m.set_server_id(id.into());
        let this = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking({
                let settings = settings.clone();
                let id = id.clone();
                move || mods::Identity::load(&settings, &id)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.active_route(&app)
                    || this.session().generation != generation
                    || app.global::<ServerView>().get_server_id() != id
                {
                    return;
                }
                let m = app.global::<ModsModel>();
                m.set_loading(false);
                if this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    this.close(&app);
                    this.error(&app, "Server directory changed; reopen Mods");
                    return;
                }
                match result {
                    Ok(identity) => {
                        m.set_core(identity.core.clone().into());
                        m.set_folder(identity.folder().into());
                        m.set_is_plugins(mods::capability(&identity.core).project_type == "plugin");
                        m.set_mc_version(identity.mc.clone().into());
                        let scope = Scope {
                            generation,
                            epoch,
                            settings,
                            identity,
                            cancel: Arc::new(AtomicBool::new(false)),
                        };
                        this.session().scope = Some(scope.clone());
                        m.set_ready(true);
                        this.refresh_installed(&app, scope, RefreshIntent::Automatic);
                        if this.session().search_page {
                            this.load_versions(&app);
                        }
                    }
                    Err(e) => this.error(&app, &e),
                }
            });
        });
    }
    async fn validate(&self, s: &Scope) -> Result<(), String> {
        if s.cancel.load(Ordering::Acquire)
            || self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
        {
            return Err("Operation cancelled or server directory changed".into());
        }
        if self.core.settings.lock().await.servers_dir() != s.settings.servers_dir() {
            return Err("Server directory changed; reopen Mods".into());
        }
        Ok(())
    }
    fn refresh(&self, app: &AppWindow) {
        self.request_refresh(app, RefreshIntent::Manual);
    }
    fn request_refresh(&self, app: &AppWindow, intent: RefreshIntent) {
        if !self.available(app) {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        self.refresh_installed(app, s, intent);
    }
    // A previously admitted operation must reconcile the installed snapshot
    // even while the tray window is hidden. Never admit Search work here.
    fn refresh_installed(&self, app: &AppWindow, s: Scope, intent: RefreshIntent) {
        let m = app.global::<ModsModel>();
        if !self.active_route(app) || !self.accepted(app, &s) || m.get_busy() || m.get_picking() {
            return;
        }
        let (listing_revision, search_revision, intent) = {
            let mut d = self.session();
            let listing_revision = d.listing_revision;
            // Old work can still reconcile the snapshot, but cannot carry a
            // manual override across a mutation's revision change.
            let intent = d
                .refresh_pending
                .take()
                .filter(|(revision, _)| *revision == listing_revision)
                .map_or(intent, |(_, pending)| intent.max(pending));
            if d.refreshing {
                d.refresh_pending = Some((listing_revision, intent));
                return;
            }
            d.refreshing = true;
            d.icon_round += 1;
            (listing_revision, d.revision, intent)
        };
        self.cache.clear_failures();
        app.global::<ModsModel>().set_refreshing(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = async {
                this.validate(&s).await?;
                let id = s.identity.clone();
                let settings = s.settings.clone();
                let after_list = this.deps.after_list.clone();
                tokio::task::spawn_blocking(move || {
                    let result = id.check(&settings).and_then(|()| mods::list(&id));
                    after_list();
                    result
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.active_route(&app) || !this.accepted(&app, &s) {
                    return;
                }
                let (stale, has_pending) = {
                    let mut d = this.session();
                    d.refreshing = false;
                    (
                        d.listing_revision != listing_revision,
                        d.refresh_pending.is_some(),
                    )
                };
                let m = app.global::<ModsModel>();
                m.set_refreshing(false);
                if stale {
                    // Neither stale rows nor stale errors may replace the last
                    // good state. If a mutation is busy, finish() retries instead.
                    this.refresh_installed(&app, s, RefreshIntent::Automatic);
                    return;
                }
                match result {
                    Ok(items) => {
                        if this.session().listing_error {
                            this.dismiss_error(&app);
                        }
                        let selected = {
                            let mut d = this.session();
                            let fresh: HashMap<_, _> = items
                                .iter()
                                .map(|item| (item.name.clone(), item.clone()))
                                .collect();
                            let Session {
                                installed,
                                selected,
                                ..
                            } = &mut *d;
                            // Each retained name still denotes the artifact in
                            // the last accepted (and originally selected) row.
                            selected.retain(|name| {
                                installed
                                    .get(name)
                                    .zip(fresh.get(name))
                                    .is_some_and(|(old, new)| old.matches_verified(new))
                            });
                            *installed = fresh;
                            selected.clone()
                        };
                        m.set_selected_count(selected.len() as i32);
                        render_installed(&app, &items, &selected);
                        this.apply_installed_filter(&app);
                        m.set_installed_snapshot(true);
                        let projects = {
                            let d = this.session();
                            if d.revision == search_revision
                                && d.projects_revision == Some(search_revision)
                                && d.search_page
                                && this.foreground(&app)
                            {
                                Some(d.projects.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(projects) = projects {
                            this.remote_icons(s.clone(), search_revision, projects);
                        }
                        this.local_icons(s.clone(), items);
                    }
                    // Background reconciliation may fill an empty notice, but
                    // only an explicit retry may replace a visible error.
                    Err(e) if intent == RefreshIntent::Manual || m.get_error().is_empty() => {
                        this.set_error(&app, localized(&app, &e, &[]).into(), true);
                    }
                    Err(_) => {}
                }
                if has_pending {
                    this.refresh_installed(&app, s, RefreshIntent::Automatic);
                }
            });
        });
    }
    fn local_icons(&self, s: Scope, items: Vec<mods::Installed>) {
        let round = self.session().icon_round;
        let this = self.clone();
        tokio::spawn(async move {
            // Sequential blocking jobs bound local decoder concurrency at one.
            for item in items.into_iter().take(256) {
                if s.cancel.load(Ordering::Acquire) || this.session().icon_round != round {
                    break;
                }
                let key = format!(
                    "local:{:?}:{}:{}:{}",
                    s.identity.root, item.name, item.size, item.modified
                );
                let image = if let Some(hit) = this.cache.get(&key) {
                    hit
                } else {
                    let permit = tokio::select! {
                        p=this.decode_admission(false)=>match p {Some(p)=>p,None=>break},
                        _=mods::wait_cancel(s.cancel.clone())=>break,
                    };
                    if s.cancel.load(Ordering::Acquire) || this.session().icon_round != round {
                        break;
                    }
                    let id = s.identity.clone();
                    let name = item.name.clone();
                    let image = tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        let path = mods::path(&id, &name).ok()?;
                        let bytes = mod_icons::icon_bytes(&path)?;
                        media::thumbnail(&bytes, "icon.png", 128).ok()
                    })
                    .await
                    .ok()
                    .flatten();
                    this.cache.insert(key, image.clone());
                    image
                };
                let Some(image) = image else {
                    continue;
                };
                let weak = this.weak.clone();
                let c = this.clone();
                let scope = s.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !c.accepted(&app, &scope) {
                        return;
                    }
                    let m = app.global::<ModsModel>();
                    let model = m.get_installed();
                    if let Some(v) = model.as_any().downcast_ref::<VecModel<InstalledMod>>() {
                        for i in 0..v.row_count() {
                            if let Some(mut row) = v.row_data(i) {
                                if row.name == item.name
                                    && row.modified == item.modified
                                    && row.size_bytes == item.size.to_string()
                                {
                                    if row.icon.size().width == 0 {
                                        row.icon = to_image(&image);
                                        v.set_row_data(i, row);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    m.set_cache_count(c.cache.len() as i32);
                });
            }
        });
    }
    fn active_route(&self, app: &AppWindow) -> bool {
        !self.core.quitting.load(Ordering::Acquire)
            && app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_active_tab() == "mods"
    }
    fn foreground(&self, app: &AppWindow) -> bool {
        self.active_route(app) && self.core.ui_visible.load(Ordering::Acquire)
    }
    fn window_shown(&self, app: &AppWindow) {
        if !self.core.ui_visible.load(Ordering::Acquire) {
            return;
        }
        // Take first: a second Show (including a re-entrant one) cannot replay
        // a report. The pending report belongs exclusively to Session.scope.
        let report = self.session().pending_report.take();
        if let Some(report) = report {
            if self.active_route(app) && self.scope().is_some_and(|s| self.accepted(app, &s)) {
                report(self, app);
            }
        }
    }
    fn searching_page(&self, app: &AppWindow) -> bool {
        self.foreground(app) && self.session().search_page
    }
    fn select_page(&self, app: &AppWindow, page: &str) {
        let search = match page {
            "search" => true,
            "installed" => false,
            _ => return,
        };
        let m = app.global::<ModsModel>();
        if !self.foreground(app)
            || m.get_delete_confirm()
            || m.get_viewer_index() >= 0
            || !m.get_ready()
            || !self.scope().is_some_and(|s| self.accepted(app, &s))
            || self.session().search_page == search
        {
            return;
        }
        self.cancel_native_drop(app);
        if !search {
            self.suspend_for_modal(app);
            let mut d = self.session();
            d.version_request += 1;
            if let Some(c) = d.version_cancel.take() {
                c.store(true, Ordering::Release);
            }
            m.set_versions_loading(false);
            clear_gallery(app);
        }
        self.session().search_page = search;
        m.set_active_page(page.into());
        if search {
            let (first_visit, deferred) = {
                let mut d = self.session();
                (
                    !std::mem::replace(&mut d.search_visited, true),
                    d.deferred_search,
                )
            };
            if !self.session().versions_loaded {
                self.load_versions(app);
            }
            if first_visit || deferred {
                self.schedule_search(app);
            } else if let Some(s) = self.scope() {
                let (revision, projects) = {
                    let d = self.session();
                    (d.revision, d.projects.clone())
                };
                if !projects.is_empty() && m.get_search_completed() {
                    self.remote_icons(s, revision, projects);
                }
            }
        }
    }
    fn load_versions(&self, app: &AppWindow) {
        if !self.searching_page(app) {
            return;
        }
        let Some(s) = self.scope().filter(|s| self.accepted(app, s)) else {
            return;
        };
        let m = app.global::<ModsModel>();
        if m.get_versions_loading() {
            return;
        }
        let (request, cancel) = {
            let mut d = self.session();
            d.version_request += 1;
            d.versions_loaded = false;
            let cancel = Arc::new(AtomicBool::new(false));
            d.version_cancel = Some(cancel.clone());
            (d.version_request, cancel)
        };
        m.set_versions_loading(true);
        m.set_versions_error("".into());
        // The actual server value and the explicit all-versions option always
        // remain usable, even offline or when the release list omits a custom MC.
        if m.get_mc_versions().row_count() == 0 {
            m.set_mc_versions(version_options(&m.get_mc_version(), vec![]));
        }
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                r = tokio::time::timeout(Duration::from_secs(20), (this.deps.game_versions)()) => r.unwrap_or_else(|_| Err("Version catalog timed out".into())),
                _ = mods::wait_cancel(s.cancel.clone()) => return,
                _ = mods::wait_cancel(cancel) => return,
            };
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s)
                    || this.session().version_request != request
                    || !this.searching_page(&app)
                {
                    return;
                }
                let m = app.global::<ModsModel>();
                m.set_versions_loading(false);
                this.session().versions_loaded = true;
                match result {
                    Ok(values) => m.set_mc_versions(version_options(&m.get_mc_version(), values)),
                    Err(_) => m.set_versions_error(
                        crate::settings_view::translate(
                            &app,
                            "Version catalog unavailable. Retry or use a custom filter.",
                        )
                        .into(),
                    ),
                }
            });
        });
    }
    fn search(&self, app: &AppWindow, source: &str) {
        if app.global::<ModsModel>().get_viewer_index() >= 0 {
            return;
        }
        if !self.session().search_page {
            return;
        }
        if let Some(c) = self.session().debounce.take() {
            c.store(true, Ordering::Release);
        }
        if !self.foreground(app) {
            self.suspend_search(app);
            return;
        }
        if !self.available(app) {
            self.session().deferred_search = true;
            return;
        }
        self.session().deferred_search = false;
        let Some(s) = self.scope().filter(|s| self.accepted(app, s)) else {
            return;
        };
        let m = app.global::<ModsModel>();
        let size = match self.core.settings.try_lock() {
            Ok(settings) => settings.mods_page_size,
            Err(_) => {
                self.schedule_search(app);
                return;
            }
        };
        if !crate::services::settings::MODS_PAGE_SIZES.contains(&size) {
            self.error(app, "Choose 10, 20, 40 or 50 projects per page");
            return;
        }
        if m.get_page_size() != size as i32 {
            reset_page(app);
            m.set_page_size(size as i32);
        }
        let page = m.get_page_index().max(0) as usize;
        let offset = page * size;
        if source == "curseforge" && offset + size > 10000 {
            return;
        }
        m.set_viewer_index(-1);
        m.set_has_next(false);
        let query = m.get_query().trim().to_string();
        if !m.get_ready() {
            return;
        }
        let source = if source == "curseforge" {
            "curseforge"
        } else {
            "modrinth"
        }
        .to_string();
        let revision = {
            let mut d = self.session();
            if let Some(c) = &d.search_cancel {
                c.store(true, Ordering::Release);
            }
            if let Some(c) = &d.gallery_cancel {
                c.store(true, Ordering::Release);
            }
            d.search_cancel = Some(Arc::new(AtomicBool::new(false)));
            d.cancel_icons();
            d.revision += 1;
            d.gallery += 1;
            d.projects.clear();
            d.projects_revision = None;
            d.revision
        };
        let search_cancel = self.session().search_cancel.clone().unwrap_or_default();
        m.set_can_search(!query.is_empty());
        m.set_source(source.clone().into());
        m.set_searching(true);
        m.set_search_completed(false);
        m.set_search_error("".into());
        m.set_remote_results(ModelRc::new(VecModel::<ModProject>::default()));
        m.set_expanded_key("".into());
        m.set_expanded_index(-1);
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
        let mc = m.get_mc_version().trim().to_string();
        let expected = (source.clone(), query.clone(), mc.clone(), page, size);
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! { biased;
                _ = mods::wait_cancel(s.cancel.clone()) => return,
                _ = mods::wait_cancel(search_cancel.clone()) => return,
                result = async {
                    this.validate(&s).await?;
                    let key = if source == "curseforge" {
                        let key = this.core.settings.lock().await.curseforge_api_key.clone().unwrap_or_default();
                        if key.trim().is_empty() {
                            return Err("A CurseForge API key is required. Add it in Settings.".into());
                        }
                        key
                    } else {
                        String::new()
                    };
                    mods::cancelled(&search_cancel)?;
                    mods::cancelled(&s.cancel)?;
                    if this.core.quitting.load(Ordering::Acquire)
                        || !this.core.ui_visible.load(Ordering::Acquire)
                        || this.core.directory_epoch.load(Ordering::Acquire) != s.epoch
                    {
                        return Err("Operation cancelled".into());
                    }
                    this.deps.catalog.page(SearchRequest { source,query,mc,core:s.identity.core.clone(),key,limit:size,offset }).await
                } => result,
            };
            let weak = this.weak.clone();
            let publisher = this.clone();
            publisher.publish("search", move || {
                let queued = weak.upgrade_in_event_loop(move |app| {
                    if !this.accepted(&app, &s)
                        || this.session().revision != revision
                        || !this.searching_page(&app)
                    {
                        return;
                    }
                    let m = app.global::<ModsModel>();
                    if m.get_source() != expected.0
                        || m.get_query().trim() != expected.1
                        || m.get_mc_version().trim() != expected.2
                        || m.get_page_index() != expected.3 as i32
                        || m.get_page_size() != expected.4 as i32
                    {
                        return;
                    }
                    m.set_searching(false);
                    match result {
                        Ok(page) => {
                            let received = page.items.len();
                            let cap = if expected.0 == "curseforge" {
                                10000 / size * size
                            } else {
                                i32::MAX as usize / size * size
                            };
                            let capped = page.total.is_some_and(|total| total > cap as u64);
                            m.set_capped(capped);
                            m.set_page_count(
                                page.total
                                    .map(|total| {
                                        total
                                            .min(cap as u64)
                                            .div_ceil(size as u64)
                                            .max(1)
                                            .to_string()
                                    })
                                    .unwrap_or_else(|| "?".into())
                                    .into(),
                            );
                            m.set_has_next(
                                offset + size < cap
                                    && page.total.map_or(received >= size, |total| {
                                        ((offset + size) as u64) < total
                                    }),
                            );
                            let mut seen = BTreeSet::new();
                            let projects = page
                                .items
                                .into_iter()
                                .take(size)
                                .filter(|p| !p.id.is_empty() && seen.insert(p.key()))
                                .collect::<Vec<_>>();
                            let rows = projects
                                .iter()
                                .map(|p| ModProject {
                                    key: p.key().into(),
                                    source: p.source.clone().into(),
                                    project_id: p.id.clone().into(),
                                    title: p.title.clone().into(),
                                    initial: p
                                        .title
                                        .chars()
                                        .next()
                                        .unwrap_or('?')
                                        .to_string()
                                        .into(),
                                    description: p.description.clone().into(),
                                    downloads: short_downloads(p.downloads).into(),
                                    versions: p.versions.clone().into(),
                                    server_support: p.server_support.clone().into(),
                                    installable: p.source == "modrinth"
                                        && p.server_support != "unsupported",
                                    ..Default::default()
                                })
                                .collect::<Vec<_>>();
                            {
                                let mut d = this.session();
                                d.projects = projects.clone();
                                d.projects_revision = Some(revision);
                            }
                            m.set_remote_results(ModelRc::new(VecModel::from(rows)));
                            m.set_search_completed(true);
                            this.remote_icons(s, revision, projects);
                        }
                        Err(e) => {
                            m.set_search_error(crate::settings_view::translate(&app, &e).into())
                        }
                    }
                });
                #[cfg(test)]
                assert!(queued.is_ok(), "search callback was not queued");
                #[cfg(not(test))]
                let _ = queued;
            });
        });
    }
    fn edited(&self, app: &AppWindow, value: String) {
        if !app.global::<ModsModel>().get_ready()
            || app.global::<ModsModel>().get_viewer_index() >= 0
            || !self.searching_page(app)
            || !self.scope().is_some_and(|s| self.accepted(app, &s))
        {
            return;
        }
        let m = app.global::<ModsModel>();
        let value = value.chars().take(1000).collect::<String>();
        let changed = m.get_query().trim() != value.trim();
        m.set_query(value.as_str().into());
        m.set_can_search(!value.trim().is_empty());
        if changed {
            reset_page(app);
            self.invalidate_search(app);
            self.schedule_search(app);
        }
    }
    fn invalidate_search(&self, app: &AppWindow) {
        app.global::<ModsModel>().set_viewer_index(-1);
        let mut d = self.session();
        if let Some(c) = d.debounce.take() {
            c.store(true, Ordering::Release);
        }
        d.deferred_search = false;
        if let Some(c) = &d.search_cancel {
            c.store(true, Ordering::Release);
        }
        if let Some(c) = &d.gallery_cancel {
            c.store(true, Ordering::Release);
        }
        d.cancel_icons();
        d.revision += 1;
        d.gallery += 1;
        d.projects.clear();
        d.projects_revision = None;
        let m = app.global::<ModsModel>();
        m.set_searching(false);
        m.set_search_completed(false);
        m.set_search_error("".into());
        m.set_remote_results(ModelRc::new(VecModel::<ModProject>::default()));
        m.set_expanded_key("".into());
        m.set_expanded_index(-1);
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
    }
    fn schedule_search(&self, app: &AppWindow) {
        if !self.session().search_page {
            return;
        }
        if !self.foreground(app) {
            self.session().deferred_search = false;
            return;
        }
        if !self.available(app) {
            let pending = app.global::<ModsModel>().get_ready() && self.scope().is_some();
            self.session().deferred_search = pending;
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let (revision, cancel) = {
            let mut d = self.session();
            d.deferred_search = false;
            if let Some(c) = d.debounce.take() {
                c.store(true, Ordering::Release);
            }
            let cancel = Arc::new(AtomicBool::new(false));
            d.debounce = Some(cancel.clone());
            (d.revision, cancel)
        };
        let m = app.global::<ModsModel>();
        let query = m.get_query().trim().to_owned();
        let source = m.get_source();
        let mc = m.get_mc_version();
        let this = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(300)) => {},
                _ = mods::wait_cancel(cancel.clone()) => return,
                _ = mods::wait_cancel(s.cancel.clone()) => return,
            }
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if cancel.load(Ordering::Acquire)
                    || !this.accepted(&app, &s)
                    || this.session().revision != revision
                {
                    return;
                }
                let m = app.global::<ModsModel>();
                if m.get_query().trim() == query
                    && m.get_source() == source
                    && m.get_mc_version() == mc
                {
                    this.search(&app, &source);
                }
            });
        });
    }
    fn filter(&self, app: &AppWindow, value: String, provider: bool) {
        if !app.global::<ModsModel>().get_ready()
            || app.global::<ModsModel>().get_viewer_index() >= 0
            || !self.searching_page(app)
            || !self.scope().is_some_and(|s| self.accepted(app, &s))
        {
            return;
        }
        let m = app.global::<ModsModel>();
        if provider {
            if !matches!(value.as_str(), "modrinth" | "curseforge") || m.get_source() == value {
                return;
            }
            m.set_source(value.into());
        } else {
            if value.len() > 128 || value.chars().any(char::is_control) {
                return;
            }
            if m.get_mc_version().trim() == value.trim() {
                return;
            }
            m.set_mc_version(value.into());
        }
        reset_page(app);
        self.invalidate_search(app);
        // Browsing follows the latest filter selection after the user pauses;
        // a text query retains the immediate filter/selection behavior.
        if m.get_query().trim().is_empty() {
            self.schedule_search(app);
        } else {
            self.search(app, &m.get_source());
        }
    }
    fn suspend_search(&self, app: &AppWindow) {
        let m = app.global::<ModsModel>();
        m.set_viewer_index(-1);
        let mut d = self.session();
        let completed = m.get_search_completed() && d.projects_revision == Some(d.revision);
        if let Some(c) = d.debounce.take() {
            c.store(true, Ordering::Release);
        }
        if let Some(c) = d.search_cancel.take() {
            c.store(true, Ordering::Release);
        }
        if let Some(c) = d.gallery_cancel.take() {
            c.store(true, Ordering::Release);
        }
        d.cancel_icons();
        d.deferred_search = false;
        d.revision += 1;
        d.gallery += 1;
        // Settled results remain actionable, but no pending response from the
        // retired revision (including icons) may repaint the shared row model.
        d.projects_revision = completed.then_some(d.revision);
        m.set_searching(false);
        m.set_search_completed(completed);
        m.set_gallery_loading(false);
    }
    fn change_page(&self, app: &AppWindow, requested: i32) {
        let m = app.global::<ModsModel>();
        if !self.available(app) || !self.searching_page(app) || m.get_searching() || requested < 0 {
            return;
        }
        let current = m.get_page_index();
        if requested != current - 1 && requested != current + 1 {
            return;
        }
        if requested > current && !m.get_has_next() {
            return;
        }
        m.set_page_index(requested);
        self.invalidate_search(app);
        self.search(app, &m.get_source());
    }
    fn open_project(&self, app: &AppWindow, key: &str) {
        if !self.available(app)
            || !self.searching_page(app)
            || app.global::<ModsModel>().get_searching()
            || app.global::<ModsModel>().get_viewer_index() >= 0
        {
            return;
        }
        let project = {
            let d = self.session();
            if d.projects_revision != Some(d.revision) {
                return;
            }
            d.projects.iter().find(|p| p.key() == key).cloned()
        };
        let Some(project) = project else {
            return;
        };
        if !crate::services::platform::project_url(&project.web_url)
            || !(if project.source == "modrinth" {
                project.web_url.starts_with("https://modrinth.com/")
            } else {
                project.source == "curseforge"
                    && (project.web_url.starts_with("https://www.curseforge.com/")
                        || project.web_url.starts_with("https://curseforge.com/"))
            })
        {
            return;
        }
        let opener = self.deps.browser.clone();
        let Some(scope) = self.scope() else {
            return;
        };
        let (revision, request) = {
            let mut d = self.session();
            d.browser_request += 1;
            (d.revision, d.browser_request)
        };
        let key = project.key();
        let this = self.clone();
        // Admission is synchronous on the current project/revision; an opener
        // already admitted cannot be cancelled after the OS consumed its argv.
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || opener(project.web_url)).await;
            let publisher = this.clone();
            publisher.publish("browser", move || {
                let weak = this.weak.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    // Stale result delivery must not itself close a newer scope
                    // or display an unrelated directory/operation error.
                    if this.core.directory_epoch.load(Ordering::Acquire) != scope.epoch
                        || !this.searching_page(&app)
                        || !this.accepted(&app, &scope)
                    {
                        return;
                    }
                    let current = {
                        let d = this.session();
                        d.revision == revision
                            && d.browser_request == request
                            && d.projects_revision == Some(revision)
                            && d.projects.iter().any(|p| p.key() == key)
                    };
                    if current && !matches!(result, Ok(Ok(()))) {
                        // Opener/OS error strings may contain paths or sensitive
                        // argv; expose a fixed localized message, not raw output.
                        this.error(&app, "Could not open project in browser");
                    }
                });
            });
        });
    }
    // Modal work interrupts even a request already sent to the provider. Keep
    // only its intent, never its response: edits/filter changes replace the
    // model state and invalidate revisions while the modal is open.
    fn suspend_for_modal(&self, app: &AppWindow) {
        let m = app.global::<ModsModel>();
        let pending = {
            let d = self.session();
            d.debounce.is_some() || d.deferred_search || m.get_searching()
        };
        if !self.session().search_page {
            return;
        }
        self.suspend_search(app);
        self.session().deferred_search = pending;
    }
    async fn image(
        &self,
        url: String,
        edge: u32,
        scope: &Scope,
        cancel: &AtomicBool,
    ) -> Option<media::Image> {
        let cancelled = || {
            cancel.load(Ordering::Acquire)
                || scope.cancel.load(Ordering::Acquire)
                || self.core.directory_epoch.load(Ordering::Acquire) != scope.epoch
                || !self.core.ui_visible.load(Ordering::Acquire)
                || self.core.quitting.load(Ordering::Acquire)
        };
        if cancelled() || url.len() > 4096 || edge == 0 || edge > media::SCREENSHOT_EDGE {
            return None;
        }
        let key = format!("remote:{edge}:{url}");
        if let Some(v) = self.cache.get(&key) {
            return v;
        }
        let resident = self.image_slots.clone().acquire_owned().await.ok()?;
        if cancelled() {
            return None;
        }
        if let Some(v) = self.cache.get(&key) {
            return v;
        }
        let acquire = self.media_slots.clone().acquire_owned();
        #[cfg(test)]
        let permit = {
            let mut acquire = std::pin::pin!(acquire);
            let mut reported = false;
            std::future::poll_fn(|cx| {
                let result = std::future::Future::poll(acquire.as_mut(), cx);
                if result.is_pending() && !reported {
                    reported = true;
                    (self.deps.media_waiting)();
                }
                result
            })
            .await
            .ok()?
        };
        #[cfg(not(test))]
        let permit = acquire.await.ok()?;
        // A semaphore wake can beat the periodic cancellation future. Check the
        // actual batch and scope after the last await, immediately before admission.
        if cancelled() {
            return None;
        }
        if let Some(v) = self.cache.get(&key) {
            return v;
        }
        let result = async {
            let fetched = (self.deps.image)(url.clone()).await;
            // Do NOT occupy a network slot while waiting for source decoding.
            // The separate resident-body permit still bounds buffered bytes.
            drop(permit);
            let bytes = fetched?;
            if bytes.len() as u64 > media::MAX_REMOTE_BYTES || cancelled() {
                return Err("Catalog image cancelled or exceeds size limit".into());
            }
            let decode_permit = self
                .decode_admission(edge > 128)
                .await
                .ok_or("Image decoder unavailable")?;
            if cancelled() {
                return Err("Catalog image cancelled".into());
            }
            #[cfg(test)]
            let before_decode = self.deps.before_image_decode.clone();
            tokio::task::spawn_blocking(move || {
                let _resident = resident;
                let _decode_permit = decode_permit;
                #[cfg(test)]
                before_decode(&url, edge);
                media::thumbnail(&bytes, &url, edge)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        .await
        .ok();
        if cancelled() {
            return None;
        }
        self.cache.insert(key, result.clone());
        result
    }
    fn remote_icons(&self, s: Scope, revision: u64, projects: Vec<Project>) {
        use futures_util::{stream, StreamExt};
        #[cfg(test)]
        (self.deps.icon_attempt)();
        let (cancel, guard) = {
            let mut d = self.session();
            if d.generation != s.generation || d.revision != revision {
                return;
            }
            if d.remote_icons.as_ref().is_some_and(|batch| {
                batch.revision == revision && batch.running.load(Ordering::Acquire)
            }) {
                return;
            }
            d.cancel_icons();
            let cancel = Arc::new(AtomicBool::new(false));
            let running = Arc::new(AtomicBool::new(true));
            d.remote_icons = Some(IconBatch {
                revision,
                cancel: cancel.clone(),
                running: running.clone(),
            });
            (cancel, IconBatchGuard(running))
        };
        // One bounded batch per query, one request per URL even if several
        // projects use the same image. No poll-created semaphore waiters.
        let mut images = std::collections::BTreeMap::<String, Vec<Project>>::new();
        for p in projects.into_iter().take(40).filter(|p| !p.icon.is_empty()) {
            images.entry(p.icon.clone()).or_default().push(p);
        }
        let this = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let jobs = stream::iter(images)
                .map(|(url, projects)| {
                    let c = this.clone();
                    let cancel = cancel.clone();
                    let scope = s.clone();
                    async move {
                        let image = tokio::select! {
                            biased;
                            _ = mods::wait_cancel(cancel.clone()) => None,
                            image = c.image(url, 128, &scope, &cancel) => image,
                        };
                        (projects, image)
                    }
                })
                .buffer_unordered(3);
            tokio::pin!(jobs);
            loop {
                let next = tokio::select! {biased; _=mods::wait_cancel(cancel.clone())=>break,_=mods::wait_cancel(s.cancel.clone())=>break,n=jobs.next()=>n};
                let Some((projects, image)) = next else {
                    break;
                };
                if s.cancel.load(Ordering::Acquire) {
                    break;
                }
                let Some(image) = image else {
                    continue;
                };
                let c = this.clone();
                let weak = c.weak.clone();
                let scope = s.clone();
                let publisher = c.clone();
                publisher.publish("icon", move || {
                    let queued = weak.upgrade_in_event_loop(move |app| {
                        if !c.accepted(&app, &scope)
                            || c.session().revision != revision
                            || !c.foreground(&app)
                        {
                            return;
                        }
                        let m = app.global::<ModsModel>();
                        let model = m.get_remote_results();
                        if let Some(v) = model.as_any().downcast_ref::<VecModel<ModProject>>() {
                            for i in 0..v.row_count() {
                                if let Some(mut row) = v.row_data(i) {
                                    if projects.iter().any(|p| row.key == p.key()) {
                                        if row.icon.size().width > 0 {
                                            continue;
                                        }
                                        row.icon = to_image(&image);
                                        v.set_row_data(i, row);
                                    }
                                }
                            }
                        }
                        m.set_cache_count(c.cache.len() as i32);
                    });
                    #[cfg(test)]
                    assert!(queued.is_ok(), "icon callback was not queued");
                    #[cfg(not(test))]
                    let _ = queued;
                });
            }
        });
    }
    fn expand(&self, app: &AppWindow, key: &str) {
        if !self.searching_page(app)
            || key.is_empty()
            || app.global::<ModsModel>().get_viewer_index() >= 0
        {
            return;
        }
        let Some(s) = self.scope().filter(|s| self.accepted(app, s)) else {
            return;
        };
        let m = app.global::<ModsModel>();
        m.set_viewer_index(-1);
        let closing = m.get_expanded_key() == key;
        if !closing && (!self.available(app) || m.get_searching()) {
            return;
        }
        let (project, revision, gallery) = {
            let mut d = self.session();
            let target = d.projects.iter().enumerate().find(|(_, p)| p.key() == key);
            let p = target
                .filter(|_| d.projects_revision == Some(d.revision))
                .map(|(i, p)| (i, p.clone()));
            if !closing && p.is_none() {
                return;
            }
            if let Some(c) = &d.gallery_cancel {
                c.store(true, Ordering::Release);
            }
            d.gallery_cancel = Some(Arc::new(AtomicBool::new(false)));
            d.gallery += 1;
            (p, d.revision, d.gallery)
        };
        let gallery_cancel = self.session().gallery_cancel.clone().unwrap_or_default();
        m.set_gallery(ModelRc::default());
        m.set_gallery_error("".into());
        m.set_gallery_loading(false);
        if m.get_expanded_key() == key {
            m.set_expanded_key("".into());
            m.set_expanded_index(-1);
            return;
        }
        let Some((index, project)) = project else {
            return;
        };
        m.set_expanded_key(key.into());
        m.set_expanded_index(index as i32);
        m.set_gallery_loading(true);
        let this = self.clone();
        let key = key.to_string();
        tokio::spawn(async move {
            let api_key = this
                .core
                .settings
                .lock()
                .await
                .curseforge_api_key
                .clone()
                .unwrap_or_default();
            let result = async {
                if project.source == "curseforge" && api_key.trim().is_empty() {
                    return Err("A CurseForge API key is required. Add it in Settings.".into());
                }
                let urls = this.deps.catalog.gallery(project, api_key).await?;
                use futures_util::{stream, StreamExt};
                let images = stream::iter(urls.into_iter().take(media::GALLERY_LIMIT))
                    .map(|source| {
                        let c = this.clone();
                        let scope = s.clone();
                        let cancel = gallery_cancel.clone();
                        async move {
                            let mut url = source.url;
                            let mut image = c
                                .image(url.clone(), media::SCREENSHOT_EDGE, &scope, &cancel)
                                .await;
                            if image.is_none() {
                                if let Some(alt) = source.fallback {
                                    url = alt;
                                    image = c
                                        .image(url.clone(), media::SCREENSHOT_EDGE, &scope, &cancel)
                                        .await;
                                }
                            }
                            // The larger RGBA allocation/copy belongs off UI too.
                            // Only Image::from_rgba8 (cheap ownership transfer) is
                            // performed in the accepted event-loop completion.
                            let pixels = if let Some(image) = image {
                                let permit = c.decode_admission(true).await;
                                let cancelled = cancel.load(Ordering::Acquire)
                                    || scope.cancel.load(Ordering::Acquire)
                                    || c.core.directory_epoch.load(Ordering::Acquire)
                                        != scope.epoch
                                    || !c.core.ui_visible.load(Ordering::Acquire)
                                    || c.core.quitting.load(Ordering::Acquire);
                                if let Some(permit) = permit.filter(|_| !cancelled) {
                                    tokio::task::spawn_blocking(move || {
                                        let _permit = permit;
                                        to_pixels(&image)
                                    })
                                    .await
                                    .ok()
                                } else {
                                    None
                                }
                            } else {
                                None
                            };
                            (url, pixels)
                        }
                    })
                    .buffered(3)
                    .collect::<Vec<_>>()
                    .await;
                Ok::<_, String>(images)
            };
            let result = tokio::select! {r=result=>r,_=mods::wait_cancel(s.cancel.clone())=>return,_=mods::wait_cancel(gallery_cancel.clone())=>return};
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s) || !this.searching_page(&app) || {
                    let d = this.session();
                    d.revision != revision || d.gallery != gallery
                } {
                    return;
                }
                let m = app.global::<ModsModel>();
                if m.get_expanded_key() != key {
                    return;
                }
                m.set_gallery_loading(false);
                match result {
                    Ok(images) => {
                        let mut failed = false;
                        let rows = images
                            .into_iter()
                            .enumerate()
                            .map(|(i, (url, image))| {
                                let missing = image.is_none();
                                failed |= missing;
                                GalleryImage {
                                    key: format!("{key}:{i}").into(),
                                    url: url.into(),
                                    image: image.map(slint::Image::from_rgba8).unwrap_or_default(),
                                    failed: missing,
                                }
                            })
                            .collect::<Vec<_>>();
                        m.set_gallery(ModelRc::new(VecModel::from(rows)));
                        if failed {
                            let all_failed = m.get_gallery().iter().all(|image| image.failed);
                            if all_failed {
                                m.set_gallery(ModelRc::default());
                            }
                            m.set_gallery_error(
                                crate::settings_view::translate(
                                    &app,
                                    if all_failed {
                                        "Screenshots could not be loaded"
                                    } else {
                                        "Some preview images could not be loaded"
                                    },
                                )
                                .into(),
                            );
                        }
                    }
                    Err(e) => m.set_gallery_error(crate::settings_view::translate(&app, &e).into()),
                }
                m.set_cache_count(this.cache.len() as i32);
            });
        });
    }
    fn begin(&self, app: &AppWindow) -> Option<(Scope, Arc<AtomicBool>)> {
        if app.global::<ModsModel>().get_viewer_index() >= 0 {
            return None;
        }
        if !self.available(app) {
            return None;
        }
        let s = self.scope()?;
        self.cancel_native_drop(app);
        self.suspend_for_modal(app);
        let flag = Arc::new(AtomicBool::new(false));
        {
            let mut d = self.session();
            d.work = Some(flag.clone());
            // Invalidate before work can commit, not merely when its UI
            // completion is delivered (an old listing may already be queued).
            d.listing_revision += 1;
        }
        let m = app.global::<ModsModel>();
        m.set_dragging(false);
        m.set_busy(true);
        self.dismiss_error(app);
        m.set_progress(crate::settings_view::translate(app, "Preparing artifact…").into());
        Some((s, flag))
    }
    fn finish(
        &self,
        s: Scope,
        flag: Arc<AtomicBool>,
        result: Result<String, String>,
        message: &'static str,
    ) {
        self.finish_work(s, flag, move |controller, app| match result {
            Ok(name) if !name.is_empty() => toast(app, message, &[&name], "success"),
            Ok(_) => {}
            Err(e) if e == "Operation cancelled" => toast(app, "Operation cancelled", &[], "info"),
            Err(e) => {
                controller.error(app, &e);
                toast(app, "Artifact operation failed", &[], "error");
            }
        });
    }
    fn finish_work(
        &self,
        s: Scope,
        flag: Arc<AtomicBool>,
        report: impl FnOnce(&Self, &AppWindow) + Send + 'static,
    ) {
        let this = self.clone();
        let weak = this.weak.clone();
        self.publish("work", move || {
            let queued = weak.upgrade_in_event_loop(move |app| {
                if !this.active_route(&app) || !this.accepted(&app, &s) {
                    return;
                }
                {
                    let mut d = this.session();
                    if !d.work.as_ref().is_some_and(|f| Arc::ptr_eq(f, &flag)) {
                        return;
                    }
                    d.work = None;
                    if d.native_drops
                        .work
                        .as_ref()
                        .is_some_and(|f| Arc::ptr_eq(f, &flag))
                    {
                        d.native_drops.work = None;
                    }
                    d.listing_revision += 1;
                }
                let m = app.global::<ModsModel>();
                m.set_busy(false);
                m.set_picking(false);
                m.set_progress("".into());
                if this.foreground(&app) {
                    report(&this, &app);
                } else {
                    this.session().pending_report = Some(Box::new(report));
                }
                this.refresh_installed(&app, s, RefreshIntent::Automatic);
                if this.session().deferred_search {
                    this.schedule_search(&app);
                }
            });
            #[cfg(test)]
            assert!(queued.is_ok(), "work callback was not queued");
            #[cfg(not(test))]
            let _ = queued;
        });
    }
    fn local(&self, app: &AppWindow) {
        if !self.foreground(app) {
            return;
        }
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        app.global::<ModsModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let work_flag = flag.clone();
            let result = async {
                let picked = tokio::select! {
                    p = (this.deps.pick)() => p,
                    _ = mods::wait_cancel(flag.clone()) => return Err("Operation cancelled".into()),
                    _ = mods::wait_cancel(s.cancel.clone()) => return Err("Operation cancelled".into()),
                };
                let Some(source) = picked else {
                    return Ok("".into());
                };
                this.validate(&s).await?;
                mods::cancelled(&flag)?;
                let op = mods::prepare(&this.core.process, s.settings.clone(), s.identity.clone())
                    .await?;
                this.validate(&s).await?;
                let c = this.clone();
                let scope = s.clone();
                tokio::task::spawn_blocking(move || {
                    (c.deps.before_work)();
                    c.validate_blocking(&scope)?;
                    mods::install_local(&op, &source, &flag)
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            this.finish(s, work_flag, result, "Installed {0}");
        });
    }
    fn validate_blocking(&self, s: &Scope) -> Result<(), String> {
        mods::cancelled(&s.cancel)?;
        if self.core.quitting.load(Ordering::Acquire) {
            return Err("Operation cancelled".into());
        }
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch {
            return Err("Server directory changed; reopen Mods".into());
        }
        s.identity.check(&s.settings)
    }
    fn toggle(&self, app: &AppWindow, name: String, enabled: bool) {
        if !installed_matches(&name, &app.global::<ModsModel>().get_installed_query()) {
            return;
        }
        let target = {
            let d = self.session();
            if d.search_page || d.selecting {
                return;
            }
            d.installed
                .get(&name)
                .filter(|row| row.enabled != enabled)
                .cloned()
        };
        let Some(target) = target else {
            return;
        };
        if let Err(e) = target.require_identity() {
            self.error(app, &e);
            return;
        }
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        let this = self.clone();
        tokio::spawn(async move {
            let work_flag = flag.clone();
            let result = async {
                this.validate(&s).await?;
                let op = mods::prepare(&this.core.process, s.settings.clone(), s.identity.clone())
                    .await?;
                let c = this.clone();
                let scope = s.clone();
                tokio::task::spawn_blocking(move || {
                    let _op = op;
                    (c.deps.before_work)();
                    c.validate_blocking(&scope)?;
                    mods::cancelled(&flag)?;
                    mods::toggle(&_op.identity, &target, enabled)
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            this.finish(
                s,
                work_flag,
                result,
                if enabled {
                    "Enabled {0}"
                } else {
                    "Disabled {0}"
                },
            );
        });
    }
    fn install(&self, app: &AppWindow, key: String) {
        if !self.searching_page(app) {
            return;
        }
        let project = {
            let d = self.session();
            if d.projects_revision != Some(d.revision) {
                return;
            }
            d.projects
                .iter()
                .find(|p| {
                    p.key() == key && p.source == "modrinth" && p.server_support != "unsupported"
                })
                .cloned()
        };
        let Some(project) = project else {
            return;
        };
        let mc_override = app
            .global::<ModsModel>()
            .get_mc_version()
            .trim()
            .to_string();
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        let this = self.clone();
        tokio::spawn(async move {
            let work = async {
                this.validate(&s).await?;
                let op = mods::prepare(&this.core.process, s.settings.clone(), s.identity.clone())
                    .await?;
                let result = this
                    .download_publish(&s, &flag, Arc::new(op), Some(project.id), None, mc_override)
                    .await?;
                match result {
                    mods::Publication::Changed(name) | mods::Publication::Current(name) => Ok(name),
                }
            }
            .await;
            this.finish(s, flag, work, "Installed {0}");
        });
    }
    async fn cancel_network<T>(
        &self,
        s: &Scope,
        flag: &Arc<AtomicBool>,
        future: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        mods::cancelled(flag)?;
        mods::cancelled(&s.cancel)?;
        tokio::select! { r=future=>r, _=mods::wait_cancel(flag.clone())=>Err("Operation cancelled".into()), _=mods::wait_cancel(s.cancel.clone())=>Err("Operation cancelled".into()) }
    }
    async fn download_publish(
        &self,
        s: &Scope,
        flag: &Arc<AtomicBool>,
        op: Arc<mods::Prepared>,
        project: Option<String>,
        target: Option<mods::Installed>,
        mc: String,
    ) -> Result<mods::Publication, String> {
        let loader = mods::capability(&op.identity.core).loader.to_string();
        let old = if let Some(target) = target.clone() {
            let c = self.clone();
            let scope = s.clone();
            let flag = flag.clone();
            let op = op.clone();
            Some(
                tokio::task::spawn_blocking(move || {
                    c.validate_blocking(&scope)?;
                    mods::cancelled(&flag)?;
                    mods::original(&op.identity, &target)
                })
                .await
                .map_err(|e| e.to_string())??,
            )
        } else {
            None
        };
        let (file, temp) = self
            .cancel_network(s, flag, async {
                let version = if let Some(old) = &old {
                    Some(
                        self.deps
                            .catalog
                            .update(old.hash.clone(), mc.clone(), loader.clone())
                            .await?,
                    )
                } else {
                    None
                };
                let id = version
                    .as_ref()
                    .map(|v| v.project_id.as_str())
                    .or(project.as_deref())
                    .ok_or("Missing Modrinth project")?;
                let fresh = self.deps.catalog.project(id.to_string()).await?;
                if fresh.id != id
                    || fresh.source != "modrinth"
                    || fresh.server_support == "unsupported"
                {
                    return Err("Client-only projects cannot be installed on a server".into());
                }
                let versions = if let Some(version) = version {
                    vec![version]
                } else {
                    self.deps
                        .catalog
                        .versions(id.to_string(), mc.clone(), loader)
                        .await?
                };
                let file = mods::compatible_file(versions, &op.identity, &mc)?;
                let temp = (self.deps.fetch)(file.url.clone(), mods::MAX_ARTIFACT_BYTES).await?;
                Ok((file, temp))
            })
            .await?;
        self.validate(s).await?;
        mods::cancelled(flag)?;
        let c = self.clone();
        let scope = s.clone();
        let flag = flag.clone();
        // No cancellation select around this join: an admitted commit may win.
        tokio::task::spawn_blocking(move || {
            (c.deps.before_work)();
            c.validate_blocking(&scope)?;
            mods::publish_checked(&op, temp.path(), &file, old.as_ref(), &flag, || {
                c.validate_blocking(&scope)
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
    fn toggle_selection(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let mut d = self.session();
        if d.search_page || (!d.selecting && d.installed.is_empty()) {
            return;
        }
        d.selecting = !d.selecting;
        d.selected.clear();
        let m = app.global::<ModsModel>();
        m.set_selecting(d.selecting);
        drop(d);
        sync_selection(app, &BTreeSet::new());
    }
    fn installed_query(&self, app: &AppWindow, value: String) {
        if !self.available(app) || self.session().search_page {
            return;
        }
        app.global::<ModsModel>()
            .set_installed_query(value.chars().take(1000).collect::<String>().into());
        self.apply_installed_filter(app);
    }
    fn apply_installed_filter(&self, app: &AppWindow) {
        let m = app.global::<ModsModel>();
        let query = m.get_installed_query();
        let selected = {
            let mut d = self.session();
            d.selected.retain(|name| installed_matches(name, &query));
            d.selected.clone()
        };
        let model = m.get_installed();
        let mut visible = 0;
        for (index, mut row) in model.iter().enumerate() {
            let hidden = !installed_matches(&row.name, &query);
            visible += i32::from(!hidden);
            let checked = !hidden && selected.contains(row.name.as_str());
            if row.hidden != hidden || row.selected != checked {
                row.hidden = hidden;
                row.selected = checked;
                model.set_row_data(index, row);
            }
        }
        m.set_visible_count(visible);
        m.set_selected_count(selected.len() as i32);
    }
    fn select_visible(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let m = app.global::<ModsModel>();
        let selected = {
            let mut d = self.session();
            if d.search_page || !d.selecting {
                return;
            }
            let visible = d
                .installed
                .values()
                .filter(|row| {
                    installed_matches(&row.name, &m.get_installed_query())
                        && row.require_identity().is_ok()
                })
                .map(|row| row.name.clone())
                .collect::<BTreeSet<_>>();
            if visible == d.selected {
                d.selected.clear();
            } else {
                d.selected = visible;
            }
            d.selected.clone()
        };
        sync_selection(app, &selected);
    }
    fn select_row(&self, app: &AppWindow, name: String) {
        if !self.available(app)
            || !installed_matches(&name, &app.global::<ModsModel>().get_installed_query())
        {
            return;
        }
        let selected = {
            let mut d = self.session();
            if d.search_page || !d.selecting {
                return;
            }
            let Some(row) = d.installed.get(&name) else {
                return;
            };
            if let Err(e) = row.require_identity() {
                drop(d);
                self.error(app, &e);
                return;
            }
            if !d.selected.remove(&name) {
                d.selected.insert(name);
            }
            d.selected.clone()
        };
        sync_selection(app, &selected);
    }
    fn request_action(&self, app: &AppWindow, action: Action, name: Option<String>) {
        if !self.available(app) {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let batch = name.is_none();
        let (ticket, count, target) = {
            let mut d = self.session();
            if d.search_page || d.selecting != batch || d.confirm.is_some() {
                return;
            }
            let targets: Vec<_> = if let Some(name) = name {
                d.installed
                    .get(&name)
                    .filter(|row| {
                        installed_matches(
                            &row.name,
                            &app.global::<ModsModel>().get_installed_query(),
                        )
                    })
                    .cloned()
                    .into_iter()
                    .collect()
            } else {
                d.selected
                    .iter()
                    .filter_map(|name| d.installed.get(name).cloned())
                    .filter(|row| {
                        installed_matches(
                            &row.name,
                            &app.global::<ModsModel>().get_installed_query(),
                        )
                    })
                    .collect()
            };
            if targets.is_empty() {
                return;
            }
            if let Some(e) = targets.iter().find_map(|row| row.require_identity().err()) {
                drop(d);
                self.error(app, &e);
                return;
            }
            let count = targets.len();
            let target = if batch {
                localized(app, "Selected: {0}", &[&count.to_string()])
            } else {
                targets[0].name.clone()
            };
            d.confirm_ticket = d.confirm_ticket.wrapping_add(1);
            let ticket = d.confirm_ticket;
            d.confirm = Some(Confirmation {
                scope: s,
                ticket,
                action,
                targets,
                batch,
            });
            (ticket, count, target)
        };
        self.cancel_native_drop(app);
        let m = app.global::<ModsModel>();
        m.set_target(target.into());
        m.set_confirm_kind(action.kind().into());
        m.set_confirm_count(count as i32);
        m.set_confirm_ticket(ticket);
        m.set_delete_confirm(true);
    }
    fn cancel_confirmation(&self, app: &AppWindow) {
        self.session().confirm = None;
        let m = app.global::<ModsModel>();
        m.set_delete_confirm(false);
        m.set_target("".into());
        m.set_confirm_count(0);
        m.set_confirm_kind("".into());
    }
    fn confirm(&self, app: &AppWindow, ticket: i32) {
        let (request, listed) = {
            let mut d = self.session();
            if d.confirm.as_ref().is_none_or(|c| c.ticket != ticket) {
                return;
            }
            let Some(request) = d.confirm.take() else {
                return;
            };
            let listed = !d.search_page
                && request.targets.iter().all(|t| {
                    d.installed
                        .get(&t.name)
                        .is_some_and(|row| t.matches_verified(row))
                });
            (request, listed)
        };
        self.cancel_confirmation(app);
        if !self.foreground(app) || !self.accepted(app, &request.scope) {
            return;
        }
        if !listed {
            self.error(app, "Installed selection changed; refresh and retry");
            return;
        }
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        let this = self.clone();
        app.global::<ModsModel>().set_progress(
            localized(
                app,
                if request.action == Action::Update {
                    "Updating files…"
                } else {
                    "Deleting files…"
                },
                &[],
            )
            .into(),
        );
        tokio::spawn(async move {
            let outcomes = this.run_actions(&s, &flag, &request).await;
            this.finish_work(s, flag, move |controller, app| {
                report_actions(controller, app, request, outcomes);
            });
        });
    }
    async fn run_actions(
        &self,
        s: &Scope,
        flag: &Arc<AtomicBool>,
        request: &Confirmation,
    ) -> Outcomes {
        let count = request.targets.len();
        let mut out = Outcomes::default();
        let op = async {
            self.validate(s).await?;
            mods::cancelled(flag)?;
            mods::prepare(&self.core.process, s.settings.clone(), s.identity.clone()).await
        }
        .await;
        let op = match op {
            Ok(op) => Arc::new(op),
            Err(e) if e == "Operation cancelled" => {
                out.cancelled = count;
                return out;
            }
            Err(e) => {
                out.failed = count;
                out.first_error = Some((String::new(), e));
                return out;
            }
        };
        let stopped = || {
            flag.load(Ordering::Acquire)
                || s.cancel.load(Ordering::Acquire)
                || self.core.quitting.load(Ordering::Acquire)
                || self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
        };
        for (index, target) in request.targets.iter().enumerate() {
            if stopped() {
                out.cancelled = count - index;
                break;
            }
            let result = if request.action == Action::Update {
                self.download_publish(
                    s,
                    flag,
                    op.clone(),
                    None,
                    Some(target.clone()),
                    s.identity.mc.clone(),
                )
                .await
            } else {
                let c = self.clone();
                let scope = s.clone();
                let flag = flag.clone();
                let target = target.clone();
                let op = op.clone();
                tokio::task::spawn_blocking(move || {
                    (c.deps.before_work)();
                    c.validate_blocking(&scope)?;
                    mods::cancelled(&flag)?;
                    mods::delete(&op.identity, &target)?;
                    Ok(mods::Publication::Changed(target.name))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r)
            };
            match result {
                Ok(mods::Publication::Changed(_)) => out.changed += 1,
                Ok(mods::Publication::Current(_)) => out.current += 1,
                Err(e) if e == "Operation cancelled" => {
                    out.cancelled = count - index;
                    break;
                }
                Err(e) => {
                    out.failed += 1;
                    out.first_error
                        .get_or_insert_with(|| (target.name.clone(), e));
                }
            }
        }
        out
    }
    fn cancel_work(&self, app: &AppWindow) {
        self.cancel_native_drop(app);
        if self.core.quitting.load(Ordering::Acquire) {
            self.session().pending_report = None;
        }
        self.cancel_confirmation(app);
        self.suspend_search(app);
        if let Some(flag) = &self.session().work {
            flag.store(true, Ordering::Release);
        }
        let m = app.global::<ModsModel>();
        if m.get_busy() {
            m.set_progress(localized(app, "Cancelling…", &[]).into());
        }
        clear_gallery(app);
    }
    fn set_error(&self, app: &AppWindow, message: slint::SharedString, listing_error: bool) {
        self.session().listing_error = listing_error;
        app.global::<ModsModel>().set_error(message);
    }
    fn error(&self, app: &AppWindow, message: &str) {
        self.set_error(app, localized(app, message, &[]).into(), false);
    }
    fn dismiss_error(&self, app: &AppWindow) {
        self.set_error(app, "".into(), false);
    }
}
pub(crate) fn version_options(current: &str, values: Vec<String>) -> ModelRc<slint::SharedString> {
    let mut options = vec![current.to_string()];
    if !current.is_empty() {
        options.push(String::new());
    }
    for value in crate::services::utils::mcver::newest_first(
        values
            .into_iter()
            .take(2000)
            .filter(|v| crate::services::provision::token(v))
            .collect(),
    ) {
        if !options.contains(&value) {
            options.push(value);
        }
    }
    ModelRc::new(VecModel::from(
        options.into_iter().map(Into::into).collect::<Vec<_>>(),
    ))
}
pub(crate) fn short_downloads(value: i64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}m", value as f64 / 1_000_000.)
    } else if value >= 1000 {
        format!("{:.1}k", value as f64 / 1000.)
    } else {
        value.max(0).to_string()
    }
}
fn localized(app: &AppWindow, text: &str, args: &[&str]) -> String {
    let mut text = crate::settings_view::translate(app, text);
    for (i, value) in args.iter().enumerate().rev() {
        text = text.replace(&format!("{{{i}}}"), value);
    }
    text
}
fn toast(app: &AppWindow, text: &str, args: &[&str], kind: &str) {
    app.global::<ToastsModel>()
        .invoke_push(localized(app, text, args).into(), kind.into());
}
fn report_actions(
    controller: &ModsController,
    app: &AppWindow,
    request: Confirmation,
    out: Outcomes,
) {
    if let Some((name, e)) = out.first_error {
        let detail = localized(app, &e, &[]);
        controller.set_error(
            app,
            if name.is_empty() {
                detail
            } else {
                format!("{name}: {detail}")
            }
            .into(),
            false,
        );
    }
    let changed = if request.action == Action::Update {
        "Updated {0}"
    } else {
        "Deleted {0}"
    };
    if !request.batch {
        let name = &request.targets[0].name;
        if out.changed > 0 {
            toast(app, changed, &[name], "success");
        } else if out.current > 0 {
            toast(app, "Already up to date: {0}", &[name], "info");
        } else if out.failed > 0 {
            toast(app, "Artifact operation failed", &[], "error");
        } else {
            toast(app, "Operation cancelled", &[], "info");
        }
        return;
    }
    let summary = if request.action == Action::Update {
        "Updated: {0} · Up to date: {1} · Failed: {2}"
    } else {
        "Deleted: {0} · Failed: {2}"
    };
    let mut summary = localized(
        app,
        summary,
        &[
            &out.changed.to_string(),
            &out.current.to_string(),
            &out.failed.to_string(),
        ],
    );
    if out.cancelled > 0 {
        summary += &format!(
            " · {}",
            localized(app, "Cancelled: {0}", &[&out.cancelled.to_string()])
        );
    }
    app.global::<ToastsModel>().invoke_push(
        summary.into(),
        if out.failed > 0 {
            "error"
        } else if out.cancelled > 0 || out.changed == 0 {
            "info"
        } else {
            "success"
        }
        .into(),
    );
}
fn clear_gallery(app: &AppWindow) {
    let m = app.global::<ModsModel>();
    m.set_viewer_index(-1);
    m.set_expanded_key("".into());
    m.set_expanded_index(-1);
    m.set_gallery(ModelRc::default());
    m.set_gallery_error("".into());
    m.set_gallery_loading(false);
}
fn reset_page(app: &AppWindow) {
    let m = app.global::<ModsModel>();
    m.set_page_index(0);
    m.set_page_count("?".into());
    m.set_has_next(false);
    m.set_capped(false);
}
fn to_image(i: &media::Image) -> slint::Image {
    slint::Image::from_rgba8(to_pixels(i))
}
fn to_pixels(i: &media::Image) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        i.rgba.as_slice(),
        i.width,
        i.height,
    )
}
fn installed_display_name(name: &str) -> &str {
    match name
        .strip_suffix(".disabled")
        .unwrap_or(name)
        .rsplit_once('.')
    {
        Some((stem, extension)) if !stem.is_empty() && extension.eq_ignore_ascii_case("jar") => {
            stem
        }
        _ => name,
    }
}
// Unicode lowercase plus common full-fold expansions; no dependency or lossy
// ASCII conversion. Canonical normalization is intentionally not claimed.
fn installed_matches(name: &str, query: &str) -> bool {
    fn fold(value: &str) -> String {
        value.to_lowercase().replace('ß', "ss").replace('ς', "σ")
    }
    fold(name).contains(&fold(query.trim()))
}
fn sync_selection(app: &AppWindow, selected: &BTreeSet<String>) {
    let m = app.global::<ModsModel>();
    m.set_selected_count(selected.len() as i32);
    let model = m.get_installed();
    for (i, mut row) in model.iter().enumerate() {
        let checked = selected.contains(row.name.as_str());
        if row.selected != checked {
            row.selected = checked;
            model.set_row_data(i, row);
        }
    }
}
fn render_installed(app: &AppWindow, items: &[mods::Installed], selected: &BTreeSet<String>) {
    let m = app.global::<ModsModel>();
    let model = m.get_installed();
    if model
        .as_any()
        .downcast_ref::<VecModel<InstalledMod>>()
        .is_none()
    {
        m.set_installed(ModelRc::new(VecModel::<InstalledMod>::default()));
    }
    let model = m.get_installed();
    let Some(v) = model.as_any().downcast_ref::<VecModel<InstalledMod>>() else {
        return;
    };
    // Keyed reconciliation keeps the same VecModel and unchanged rows/focus.
    let keys = items
        .iter()
        .map(|p| p.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    for i in (0..v.row_count()).rev() {
        if v.row_data(i)
            .is_some_and(|r| !keys.contains(r.name.as_str()))
        {
            v.remove(i);
        }
    }
    for (i, item) in items.iter().enumerate() {
        let existing =
            (i..v.row_count()).find(|&j| v.row_data(j).is_some_and(|r| r.name == item.name));
        if let Some(j) = existing {
            if j != i {
                if let Some(row) = v.row_data(j) {
                    v.remove(j);
                    v.insert(i, row);
                }
            }
        } else {
            v.insert(i, InstalledMod::default());
        }
        let old = v.row_data(i).unwrap_or_default();
        let size = item.size.to_string();
        let checked = selected.contains(&item.name);
        if old.name == item.name
            && old.enabled == item.enabled
            && old.modified == item.modified
            && old.size_bytes == size
        {
            if old.selected != checked {
                v.set_row_data(
                    i,
                    InstalledMod {
                        selected: checked,
                        ..old
                    },
                );
            }
            continue;
        }
        v.set_row_data(
            i,
            InstalledMod {
                name: item.name.clone().into(),
                display_name: installed_display_name(&item.name).into(),
                selected: checked,
                hidden: !installed_matches(&item.name, &m.get_installed_query()),
                initial: item.name.chars().next().unwrap_or('?').to_string().into(),
                enabled: item.enabled,
                size_text: format!("{:.1} KiB", item.size as f64 / 1024.).into(),
                size_bytes: size.into(),
                modified: item.modified.clone().into(),
                icon: slint::Image::default(),
            },
        );
    }
}
pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: ModsDependencies,
) -> (ModsController, slint::Timer) {
    let c = ModsController::new(app.as_weak(), core, deps);
    let m = app.global::<ModsModel>();
    macro_rules! noarg {
        ($bind:ident,$method:ident) => {{
            let c = c.clone();
            m.$bind(move || {
                if let Some(app) = c.weak.upgrade() {
                    c.$method(&app);
                }
            });
        }};
    }
    noarg!(on_close, close);
    noarg!(on_cancel_native_drop, cancel_native_drop);
    noarg!(on_refresh, refresh);
    noarg!(on_install_local, local);
    noarg!(on_cancel_work, cancel_work);
    noarg!(on_window_shown, window_shown);
    noarg!(on_load_versions, load_versions);
    noarg!(on_toggle_selection, toggle_selection);
    m.on_change_page({
        let c = c.clone();
        move |page| {
            if let Some(app) = c.weak.upgrade() {
                c.change_page(&app, page);
            }
        }
    });
    m.on_open_project({
        let c = c.clone();
        move |key| {
            if let Some(app) = c.weak.upgrade() {
                c.open_project(&app, &key);
            }
        }
    });
    m.on_close_viewer({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                app.global::<ModsModel>().set_viewer_index(-1);
            }
        }
    });
    m.on_view_image({
        let c = c.clone();
        move |key, index| {
            if let Some(app) = c.weak.upgrade() {
                let m = app.global::<ModsModel>();
                if !c.searching_page(&app)
                    || !c.available_with_viewer(&app, true)
                    || m.get_expanded_key() != key
                {
                    return;
                }
                let valid = {
                    let d = c.session();
                    d.projects_revision == Some(d.revision)
                        && d.projects.iter().any(|p| p.key() == key.as_str())
                };
                if valid && index >= 0 {
                    let direction = if index < m.get_viewer_index() { -1 } else { 1 };
                    let mut target = index;
                    while target >= 0 && (target as usize) < m.get_gallery().row_count() {
                        if m.get_gallery()
                            .row_data(target as usize)
                            .is_some_and(|image| !image.failed && image.image.size().width > 0)
                        {
                            m.set_viewer_index(target);
                            break;
                        }
                        target += direction;
                    }
                }
            }
        }
    });
    noarg!(on_select_visible, select_visible);
    m.on_installed_query_edited({
        let c = c.clone();
        move |value| {
            if let Some(app) = c.weak.upgrade() {
                c.installed_query(&app, value.into());
            }
        }
    });
    m.on_suspend_search({
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                c.cancel_native_drop(&a);
                c.cancel_confirmation(&a);
                c.suspend_search(&a);
                let mut d = c.session();
                d.version_request += 1;
                if let Some(cancel) = d.version_cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                a.global::<ModsModel>().set_versions_loading(false);
                clear_gallery(&a);
            }
        }
    });
    m.on_select_page({
        let c = c.clone();
        move |page| {
            if let Some(a) = c.weak.upgrade() {
                c.select_page(&a, page.as_str());
            }
        }
    });
    m.on_select_row({
        let c = c.clone();
        move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.select_row(&a, name.to_string());
            }
        }
    });
    m.on_request_batch({
        let c = c.clone();
        move |kind| {
            if let Some(a) = c.weak.upgrade() {
                let action = match kind.as_str() {
                    "update" => Action::Update,
                    "delete" => Action::Delete,
                    _ => return,
                };
                c.request_action(&a, action, None);
            }
        }
    });
    m.on_confirm_delete({
        let c = c.clone();
        move |ticket| {
            if let Some(a) = c.weak.upgrade() {
                c.confirm(&a, ticket);
            }
        }
    });
    noarg!(on_dismiss_error, dismiss_error);
    for provider in [false, true] {
        let c = c.clone();
        let select = move |value: slint::SharedString| {
            if let Some(a) = c.weak.upgrade() {
                c.filter(&a, value.to_string(), provider);
            }
        };
        if provider {
            m.on_source_selected(select);
        } else {
            m.on_version_selected(select);
        }
    }
    m.on_open({
        let c = c.clone();
        move |id| {
            if let Some(a) = c.weak.upgrade() {
                c.open(&a, id.as_str());
            }
        }
    });
    m.on_search({
        let c = c.clone();
        move |source| {
            if let Some(a) = c.weak.upgrade() {
                c.search(&a, source.as_str());
            }
        }
    });
    m.on_query_edited({
        let c = c.clone();
        move |value| {
            if let Some(a) = c.weak.upgrade() {
                c.edited(&a, value.to_string());
            }
        }
    });
    m.on_expand({
        let c = c.clone();
        move |key| {
            if let Some(a) = c.weak.upgrade() {
                c.expand(&a, key.as_str());
            }
        }
    });
    m.on_install({
        let c = c.clone();
        move |key| {
            if let Some(a) = c.weak.upgrade() {
                c.install(&a, key.to_string());
            }
        }
    });
    m.on_update({
        let c = c.clone();
        move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.request_action(&a, Action::Update, Some(name.to_string()));
            }
        }
    });
    m.on_toggle({
        let c = c.clone();
        move |name, enabled| {
            if let Some(a) = c.weak.upgrade() {
                c.toggle(&a, name.to_string(), enabled);
            }
        }
    });
    m.on_request_delete({
        let c = c.clone();
        move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.request_action(&a, Action::Delete, Some(name.to_string()));
            }
        }
    });
    noarg!(on_cancel, cancel_confirmation);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(8), {
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                if a.global::<Nav>().get_current_screen() == "server"
                    && a.global::<ServerView>().get_active_tab() == "mods"
                    && c.core.ui_visible.load(Ordering::Relaxed)
                {
                    c.request_refresh(&a, RefreshIntent::Automatic);
                }
            }
        }
    });
    (c, timer)
}
#[cfg(test)]
pub(crate) mod tests;
