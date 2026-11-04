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
    AppWindow, GalleryImage, InstalledMod, ModProject, ModsModel, Nav, ServerView,
};
use mods::media;
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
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
}
impl Project {
    fn key(&self) -> String {
        format!("{}:{}", self.source, self.id)
    }
}
fn mr(p: modrinth::ModrinthProject) -> Project {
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
    }
}
fn cf(p: curseforge::CfMod) -> Project {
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
    }
}
type Fetch = Arc<dyn Fn(String, u64) -> Job<Result<tempfile::NamedTempFile, String>> + Send + Sync>;
type Pick = Arc<dyn Fn() -> Job<Option<String>> + Send + Sync>;
type ImageFetch = Arc<dyn Fn(String) -> Job<Result<Vec<u8>, String>> + Send + Sync>;
pub(crate) trait Catalog: Send + Sync {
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
    fn gallery(&self, project: Project, key: String) -> Job<Result<Vec<String>, String>>;
}
struct NativeCatalog;
impl Catalog for NativeCatalog {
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
                Ok(curseforge::search(
                    &key,
                    &query,
                    crate::services::server::worlds::game_version_filter(&mc).unwrap_or(""),
                    c.loader,
                    40,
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
    fn gallery(&self, project: Project, key: String) -> Job<Result<Vec<String>, String>> {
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
                                .map(|s| s.url)
                                .filter(|s| !s.is_empty())
                                .take(6)
                                .collect()
                        })
                        .unwrap_or_default(),
                )
            } else {
                Ok(modrinth::projects_bulk(std::slice::from_ref(&project.id))
                    .await?
                    .into_iter()
                    .find(|p| p.project_id == project.id)
                    .map(|p| {
                        p.gallery
                            .into_iter()
                            .map(|g| g.url().to_string())
                            .filter(|s| !s.is_empty())
                            .take(6)
                            .collect()
                    })
                    .unwrap_or_default())
            }
        })
    }
}
#[derive(Clone)]
pub(crate) struct ModsDependencies {
    pub catalog: Arc<dyn Catalog>,
    pub fetch: Fetch,
    pub pick: Pick,
    pub image: ImageFetch,
    pub before_work: Arc<dyn Fn() + Send + Sync>,
    pub after_list: Arc<dyn Fn() + Send + Sync>,
}
impl Default for ModsDependencies {
    fn default() -> Self {
        Self {
            catalog: Arc::new(NativeCatalog),
            fetch: Arc::new(|url, cap| Box::pin(async move { mods::fetch(&url, cap).await })),
            pick: Arc::new(|| {
                Box::pin(async {
                    rfd::AsyncFileDialog::new()
                        .add_filter("JAR or ZIP", &["jar", "zip"])
                        .pick_file()
                        .await
                        .map(|f| f.path().to_string_lossy().into_owned())
                })
            }),
            image: Arc::new(|url| {
                Box::pin(async move {
                    media::bytes(media::response(&url).await?, 4 * 1024 * 1024).await
                })
            }),
            before_work: Arc::new(|| {}),
            after_list: Arc::new(|| {}),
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
#[derive(Default)]
struct Session {
    generation: u64,
    revision: u64,
    gallery: u64,
    scope: Option<Scope>,
    projects: Vec<Project>,
    confirm: Option<(Scope, String)>,
    refreshing: bool,
    listing_revision: u64,
    refresh_pending: bool,
    icon_round: u64,
    remote_icons: Option<IconBatch>,
    work: Option<Arc<AtomicBool>>,
    search_cancel: Option<Arc<AtomicBool>>,
    gallery_cancel: Option<Arc<AtomicBool>>,
}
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
}
impl ModsController {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn scope(&self) -> Option<Scope> {
        self.session().scope.clone()
    }
    fn accepted(&self, app: &AppWindow, s: &Scope) -> bool {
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
            error(app, "Server directory changed; reopen Mods");
            return false;
        }
        true
    }
    fn available(&self, app: &AppWindow) -> bool {
        if self.core.quitting.load(Ordering::Acquire) {
            return false;
        }
        let m = app.global::<ModsModel>();
        m.get_ready()
            && !m.get_busy()
            && !m.get_loading()
            && !m.get_picking()
            && !m.get_delete_confirm()
            && self.scope().is_some_and(|s| self.accepted(app, &s))
    }
    fn close(&self, app: &AppWindow) {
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
            d.revision += 1;
            d.gallery += 1;
            d.scope = None;
            d.projects.clear();
            d.confirm = None;
            d.refreshing = false;
            d.refresh_pending = false;
            d.cancel_icons();
            d.work = None;
        }
        let m = app.global::<ModsModel>();
        m.set_server_id("".into());
        m.set_core("".into());
        m.set_folder("".into());
        m.set_is_plugins(false);
        m.set_mc_version("".into());
        m.set_can_search(false);
        m.set_ready(false);
        m.set_loading(false);
        m.set_refreshing(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_error("".into());
        m.set_search_error("".into());
        m.set_searching(false);
        m.set_remote_results(ModelRc::default());
        m.set_installed(ModelRc::default());
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
        m.set_expanded_key("".into());
        m.set_delete_confirm(false);
        m.set_target("".into());
        m.set_progress("".into());
        m.set_query("".into());
        m.set_source("modrinth".into());
    }
    fn open(&self, app: &AppWindow, id: &str) {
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
                move || mods::Identity::load(&settings, &id)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.session().generation != generation {
                    return;
                }
                let m = app.global::<ModsModel>();
                m.set_loading(false);
                if this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    this.close(&app);
                    error(&app, "Server directory changed; reopen Mods");
                    return;
                }
                match result {
                    Ok(identity) => {
                        m.set_core(identity.core.clone().into());
                        m.set_folder(identity.folder().into());
                        m.set_is_plugins(mods::capability(&identity.core).project_type == "plugin");
                        m.set_mc_version(identity.mc.clone().into());
                        this.session().scope = Some(Scope {
                            generation,
                            epoch,
                            settings,
                            identity,
                            cancel: Arc::new(AtomicBool::new(false)),
                        });
                        m.set_ready(true);
                        this.refresh(&app);
                    }
                    Err(e) => error(&app, &e),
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
        if !self.available(app) {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let listing_revision = {
            let mut d = self.session();
            if d.refreshing {
                d.refresh_pending = true;
                return;
            }
            d.refreshing = true;
            d.refresh_pending = false;
            d.icon_round += 1;
            d.listing_revision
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
                if !this.accepted(&app, &s) {
                    return;
                }
                let (stale, pending) = {
                    let mut d = this.session();
                    d.refreshing = false;
                    (d.listing_revision != listing_revision, d.refresh_pending)
                };
                let m = app.global::<ModsModel>();
                m.set_refreshing(false);
                if stale {
                    // Neither stale rows nor stale errors may replace the last
                    // good state. If a mutation is busy, finish() retries instead.
                    this.refresh(&app);
                    return;
                }
                match result {
                    Ok(items) => {
                        render_installed(&app, &items);
                        let (revision, projects) = {
                            let d = this.session();
                            (d.revision, d.projects.clone())
                        };
                        this.remote_icons(s.clone(), revision, projects);
                        this.local_icons(s, items);
                    }
                    Err(e) => error(&app, &e),
                }
                if pending {
                    this.refresh(&app);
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
                        p=this.media_slots.clone().acquire_owned()=>match p {Ok(p)=>p,Err(_)=>break},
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
    fn search(&self, app: &AppWindow, source: &str) {
        let Some(s) = self.scope().filter(|s| self.accepted(app, s)) else {
            return;
        };
        let m = app.global::<ModsModel>();
        let query = m.get_query().trim().to_string();
        if query.is_empty() || !m.get_ready() {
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
            d.revision
        };
        let search_cancel = self.session().search_cancel.clone().unwrap_or_default();
        m.set_source(source.clone().into());
        m.set_searching(true);
        m.set_search_error("".into());
        m.set_remote_results(ModelRc::new(VecModel::<ModProject>::default()));
        m.set_expanded_key("".into());
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
        let mc = m.get_mc_version().trim().to_string();
        let this = self.clone();
        tokio::spawn(async move {
            let key = this
                .core
                .settings
                .lock()
                .await
                .curseforge_api_key
                .clone()
                .unwrap_or_default();
            let result = if source == "curseforge" && key.trim().is_empty() {
                Err("A CurseForge API key is required. Add it in Settings.".into())
            } else {
                tokio::select! {r=this.deps.catalog.search(source,query,mc,s.identity.core.clone(),key)=>r,_=mods::wait_cancel(s.cancel.clone())=>return,_=mods::wait_cancel(search_cancel)=>return}
            };
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s) || this.session().revision != revision {
                    return;
                }
                let m = app.global::<ModsModel>();
                m.set_searching(false);
                match result {
                    Ok(projects) => {
                        let projects = projects.into_iter().take(40).collect::<Vec<_>>();
                        let rows = projects
                            .iter()
                            .map(|p| ModProject {
                                key: p.key().into(),
                                source: p.source.clone().into(),
                                project_id: p.id.clone().into(),
                                title: p.title.clone().into(),
                                initial: p.title.chars().next().unwrap_or('?').to_string().into(),
                                description: p.description.clone().into(),
                                downloads: format!("{}", p.downloads).into(),
                                versions: p.versions.clone().into(),
                                server_support: p.server_support.clone().into(),
                                installable: p.source == "modrinth"
                                    && p.server_support != "unsupported",
                                ..Default::default()
                            })
                            .collect::<Vec<_>>();
                        this.session().projects = projects.clone();
                        m.set_remote_results(ModelRc::new(VecModel::from(rows)));
                        this.remote_icons(s, revision, projects);
                    }
                    Err(e) => m.set_search_error(crate::settings_view::translate(&app, &e).into()),
                }
            });
        });
    }
    fn edited(&self, app: &AppWindow, value: String) {
        let mut d = self.session();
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
        let m = app.global::<ModsModel>();
        m.set_query(value.clone().into());
        m.set_can_search(!value.trim().is_empty());
        m.set_searching(false);
        m.set_search_error("".into());
        m.set_remote_results(ModelRc::new(VecModel::<ModProject>::default()));
        m.set_expanded_key("".into());
        m.set_gallery(ModelRc::default());
        m.set_gallery_loading(false);
        m.set_gallery_error("".into());
    }
    async fn image(&self, url: String, edge: u32) -> Option<media::Image> {
        let key = format!("remote:{edge}:{url}");
        if let Some(v) = self.cache.get(&key) {
            return v;
        }
        let permit = self.media_slots.clone().acquire_owned().await.ok()?;
        if let Some(v) = self.cache.get(&key) {
            return v;
        }
        let result = async {
            let bytes = (self.deps.image)(url.clone()).await?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                media::thumbnail(&bytes, &url, edge)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        .await
        .ok();
        self.cache.insert(key, result.clone());
        result
    }
    fn remote_icons(&self, s: Scope, revision: u64, projects: Vec<Project>) {
        use futures_util::{stream, StreamExt};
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
                    async move {
                        let image = c.image(url, 128).await;
                        (projects, image)
                    }
                })
                .buffer_unordered(3);
            tokio::pin!(jobs);
            loop {
                let next = tokio::select! {n=jobs.next()=>n,_=mods::wait_cancel(cancel.clone())=>break,_=mods::wait_cancel(s.cancel.clone())=>break};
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
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !c.accepted(&app, &scope) || c.session().revision != revision {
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
            }
        });
    }
    fn expand(&self, app: &AppWindow, key: &str) {
        let Some(s) = self.scope().filter(|s| self.accepted(app, s)) else {
            return;
        };
        let m = app.global::<ModsModel>();
        let (project, revision, gallery) = {
            let mut d = self.session();
            if let Some(c) = &d.gallery_cancel {
                c.store(true, Ordering::Release);
            }
            d.gallery_cancel = Some(Arc::new(AtomicBool::new(false)));
            d.gallery += 1;
            let p = d.projects.iter().find(|p| p.key() == key).cloned();
            (p, d.revision, d.gallery)
        };
        let gallery_cancel = self.session().gallery_cancel.clone().unwrap_or_default();
        m.set_gallery(ModelRc::default());
        m.set_gallery_error("".into());
        m.set_gallery_loading(false);
        if m.get_expanded_key() == key {
            m.set_expanded_key("".into());
            return;
        }
        let Some(project) = project else {
            return;
        };
        m.set_expanded_key(key.into());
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
                let images = stream::iter(urls.into_iter().take(6))
                    .map(|url| {
                        let c = this.clone();
                        async move {
                            let image = c.image(url.clone(), 512).await;
                            (url, image)
                        }
                    })
                    .buffered(3)
                    .collect::<Vec<_>>()
                    .await;
                Ok::<_, String>(images)
            };
            let result = tokio::select! {r=result=>r,_=mods::wait_cancel(s.cancel.clone())=>return,_=mods::wait_cancel(gallery_cancel)=>return};
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s) || {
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
                                failed |= image.is_none();
                                GalleryImage {
                                    key: format!("{key}:{i}").into(),
                                    url: url.into(),
                                    image: image.as_ref().map(to_image).unwrap_or_default(),
                                    failed: image.is_none(),
                                }
                            })
                            .collect::<Vec<_>>();
                        m.set_gallery(ModelRc::new(VecModel::from(rows)));
                        if failed {
                            m.set_gallery_error(
                                crate::settings_view::translate(
                                    &app,
                                    "Some preview images could not be loaded",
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
        if !self.available(app) {
            return None;
        }
        let s = self.scope()?;
        let flag = Arc::new(AtomicBool::new(false));
        {
            let mut d = self.session();
            d.work = Some(flag.clone());
            // Invalidate before work can commit, not merely when its UI
            // completion is delivered (an old listing may already be queued).
            d.listing_revision += 1;
        }
        let m = app.global::<ModsModel>();
        m.set_busy(true);
        m.set_error("".into());
        m.set_progress(crate::settings_view::translate(app, "Preparing artifact…").into());
        Some((s, flag))
    }
    fn finish(&self, s: Scope, result: Result<String, String>) {
        let this = self.clone();
        let weak = this.weak.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            if !this.accepted(&app, &s) {
                return;
            }
            {
                let mut d = this.session();
                d.work = None;
                d.listing_revision += 1;
            }
            let m = app.global::<ModsModel>();
            m.set_busy(false);
            m.set_picking(false);
            match result {
                Ok(name) => {
                    m.set_error("".into());
                    m.set_progress(
                        format!(
                            "{} {name}",
                            crate::settings_view::translate(&app, "Completed:")
                        )
                        .into(),
                    );
                }
                Err(e) => {
                    m.set_progress("".into());
                    error(&app, &e)
                }
            }
            this.refresh(&app);
        });
    }
    fn local(&self, app: &AppWindow) {
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        app.global::<ModsModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result=async{let picked=tokio::select!{p=(this.deps.pick)()=>p,_=mods::wait_cancel(flag.clone())=>return Err("Operation cancelled".into()),_=mods::wait_cancel(s.cancel.clone())=>return Err("Operation cancelled".into())};let Some(source)=picked else{return Ok("".into());};this.validate(&s).await?;mods::cancelled(&flag)?;
                let op=mods::prepare(&this.core.process,s.settings.clone(),s.identity.clone()).await?;this.validate(&s).await?;let c=this.clone();let scope=s.clone();tokio::task::spawn_blocking(move||{let _op=op;(c.deps.before_work)();c.validate_blocking(&scope)?;mods::install_local(&_op,&PathBuf::from(source),&flag)}).await.map_err(|e|e.to_string())?
            }.await;
            this.finish(s, result);
        });
    }
    fn validate_blocking(&self, s: &Scope) -> Result<(), String> {
        mods::cancelled(&s.cancel)?;
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch {
            return Err("Server directory changed; reopen Mods".into());
        }
        s.identity.check(&s.settings)
    }
    fn mutate(&self, app: &AppWindow, name: String, kind: &str, enabled: bool) {
        if !app
            .global::<ModsModel>()
            .get_installed()
            .iter()
            .any(|r| r.name == name)
        {
            return;
        }
        let Some((s, flag)) = self.begin(app) else {
            return;
        };
        let this = self.clone();
        let kind = kind.to_string();
        tokio::spawn(async move {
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
                    _op.check()?;
                    if kind == "delete" {
                        mods::delete(&_op.identity, &name)?;
                        Ok(name)
                    } else {
                        mods::toggle(&_op.identity, &name, enabled)
                    }
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            this.finish(s, result);
        });
    }
    fn install(&self, app: &AppWindow, key: String, update: bool) {
        let project = if update {
            None
        } else {
            self.session()
                .projects
                .iter()
                .find(|p| {
                    p.key() == key && p.source == "modrinth" && p.server_support != "unsupported"
                })
                .cloned()
        };
        if !update && project.is_none() {
            return;
        }
        if update
            && !app
                .global::<ModsModel>()
                .get_installed()
                .iter()
                .any(|p| p.name == key)
        {
            return;
        }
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
                let loader = mods::capability(&op.identity.core).loader.to_string();
                let old = if update {
                    let id = op.identity.clone();
                    let key = key.clone();
                    Some(
                        tokio::task::spawn_blocking(move || mods::original(&id, &key))
                            .await
                            .map_err(|e| e.to_string())??,
                    )
                } else {
                    None
                };
                let mc = if update {
                    s.identity.mc.clone()
                } else {
                    mc_override
                };
                let versions = if let Some(old) = &old {
                    let version = this
                        .deps
                        .catalog
                        .update(old.hash.clone(), s.identity.mc.clone(), loader.clone())
                        .await?;
                    let project = this
                        .deps
                        .catalog
                        .project(version.project_id.clone())
                        .await?;
                    if project.id != version.project_id
                        || project.source != "modrinth"
                        || project.server_support == "unsupported"
                    {
                        return Err("Client-only projects cannot be installed on a server".into());
                    }
                    vec![version]
                } else {
                    let project = project.ok_or("Missing Modrinth project")?;
                    let fresh = this.deps.catalog.project(project.id.clone()).await?;
                    if fresh.id != project.id
                        || fresh.source != "modrinth"
                        || fresh.server_support == "unsupported"
                    {
                        return Err("Client-only projects cannot be installed on a server".into());
                    }
                    this.deps
                        .catalog
                        .versions(project.id, mc.clone(), loader)
                        .await?
                };
                let file = mods::compatible_file(versions, &op.identity, &mc)?;
                let temp = (this.deps.fetch)(file.url.clone(), mods::MAX_ARTIFACT_BYTES).await?;
                this.validate(&s).await?;
                mods::cancelled(&flag)?;
                let c = this.clone();
                let scope = s.clone();
                let flag = flag.clone();
                tokio::task::spawn_blocking(move || {
                    let _op = op;
                    (c.deps.before_work)();
                    c.validate_blocking(&scope)?;
                    mods::publish(&_op, temp.path(), &file, old.as_ref(), &flag)
                })
                .await
                .map_err(|e| e.to_string())?
            };
            let result = tokio::select! {r=work=>r,_=mods::wait_cancel(flag.clone())=>Err("Operation cancelled".into()),_=mods::wait_cancel(s.cancel.clone())=>Err("Operation cancelled".into())};
            this.finish(s, result);
        });
    }
    fn request_delete(&self, app: &AppWindow, name: String) {
        if !self.available(app)
            || !app
                .global::<ModsModel>()
                .get_installed()
                .iter()
                .any(|p| p.name == name)
        {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        self.session().confirm = Some((s, name.clone()));
        let m = app.global::<ModsModel>();
        m.set_target(name.into());
        m.set_delete_confirm(true);
    }
    fn confirm(&self, app: &AppWindow) {
        let Some((s, name)) = self.session().confirm.take() else {
            return;
        };
        let m = app.global::<ModsModel>();
        m.set_delete_confirm(false);
        m.set_target("".into());
        if self.accepted(app, &s) {
            self.mutate(app, name, "delete", false);
        }
    }
    fn cancel_work(&self, app: &AppWindow) {
        if let Some(flag) = &self.session().work {
            flag.store(true, Ordering::Release);
        }
        let mut d = self.session();
        if let Some(c) = &d.search_cancel {
            c.store(true, Ordering::Release);
        }
        if let Some(c) = &d.gallery_cancel {
            c.store(true, Ordering::Release);
        }
        d.cancel_icons();
        d.revision += 1;
        d.gallery += 1;
        let m = app.global::<ModsModel>();
        m.set_searching(false);
        m.set_gallery_loading(false);
    }
}
fn error(app: &AppWindow, s: &str) {
    app.global::<ModsModel>()
        .set_error(crate::settings_view::translate(app, s).into());
}
fn to_image(i: &media::Image) -> slint::Image {
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        i.rgba.as_slice(),
        i.width,
        i.height,
    );
    slint::Image::from_rgba8(buffer)
}
fn render_installed(app: &AppWindow, items: &[mods::Installed]) {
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
        if old.name == item.name
            && old.enabled == item.enabled
            && old.modified == item.modified
            && old.size_bytes == size
        {
            continue;
        }
        v.set_row_data(
            i,
            InstalledMod {
                name: item.name.clone().into(),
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
    let c = ModsController {
        weak: app.as_weak(),
        core,
        deps,
        data: Arc::default(),
        cache: Arc::default(),
        media_slots: Arc::new(tokio::sync::Semaphore::new(3)),
    };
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
    noarg!(on_refresh, refresh);
    noarg!(on_install_local, local);
    noarg!(on_confirm_delete, confirm);
    noarg!(on_cancel_work, cancel_work);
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
                c.install(&a, key.to_string(), false);
            }
        }
    });
    m.on_update({
        let c = c.clone();
        move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.install(&a, name.to_string(), true);
            }
        }
    });
    m.on_toggle({
        let c = c.clone();
        move |name, enabled| {
            if let Some(a) = c.weak.upgrade() {
                c.mutate(&a, name.to_string(), "toggle", enabled);
            }
        }
    });
    m.on_request_delete({
        let c = c.clone();
        move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.request_delete(&a, name.to_string());
            }
        }
    });
    m.on_cancel({
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                c.session().confirm = None;
                let m = a.global::<ModsModel>();
                m.set_delete_confirm(false);
                m.set_target("".into());
            }
        }
    });
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(8), {
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                if a.global::<Nav>().get_current_screen() == "server"
                    && a.global::<ServerView>().get_active_tab() == "mods"
                    && c.core.ui_visible.load(Ordering::Relaxed)
                {
                    c.refresh(&a);
                }
            }
        }
    });
    (c, timer)
}
#[cfg(test)]
pub(crate) mod tests;
