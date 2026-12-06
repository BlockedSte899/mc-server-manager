//! World-scoped, transient catalog UI. One revision owns the debounce, rows
//! and optional icons. A second token owns the one expanded preview.
use super::*;
use crate::{
    mods_view::{short_downloads, version_options},
    services::server::mods::media,
    DatapackProject,
};
use slint::{Image, SharedString};
use std::{collections::BTreeMap, io::Read, sync::OnceLock};

type SearchRetired = Box<dyn Fn() -> bool + Send + Sync>;
pub(super) type CfSearch = Arc<
    dyn Fn(String, String, String, SearchRetired) -> Job<Result<Vec<cf::Project>, String>>
        + Send
        + Sync,
>;
pub(super) type CfArtifact =
    Arc<dyn Fn(String, u32, u32, String) -> Job<Result<worlds::CatalogFile, String>> + Send + Sync>;
type MediaUrls = Vec<(String, Option<String>)>;
pub(super) type GalleryUrls =
    Arc<dyn Fn(String, Project) -> Job<Result<MediaUrls, String>> + Send + Sync>;
const MISSING_KEY: &str = "A CurseForge API key is required. Add it in Settings.";
const INCOMPATIBLE: &str = "Not compatible with the server’s Minecraft version";

#[derive(Clone)]
enum ProviderProject {
    Modrinth(String),
    CurseForge { id: u32, class: u32 },
}

#[derive(Clone)]
pub(super) struct Project {
    provider: ProviderProject,
    title: String,
    description: String,
    downloads: i64,
    icon: Option<String>,
    gallery: MediaUrls,
    versions: Vec<String>,
    blocked: &'static str,
}
impl Project {
    fn key(&self) -> String {
        match &self.provider {
            ProviderProject::Modrinth(id) => format!("modrinth:{id}"),
            ProviderProject::CurseForge { id, .. } => format!("curseforge:{id}"),
        }
    }
    fn from_mr(p: ModrinthProject) -> Option<Self> {
        if p.project_id.is_empty()
            || p.project_id.len() > 128
            || !(p.project_type == "datapack"
                || p.all_project_types.iter().any(|kind| kind == "datapack"))
        {
            return None;
        }
        Some(Self {
            provider: ProviderProject::Modrinth(p.project_id),
            title: p.title,
            description: p.description.unwrap_or_default(),
            downloads: p.downloads,
            icon: p.icon_url,
            gallery: mr_gallery(p.gallery),
            versions: p.game_versions,
            blocked: "",
        })
    }
    fn from_cf(p: cf::Project) -> Option<Self> {
        let blocked = if p.allows_download() {
            ""
        } else {
            "CurseForge direct download is unavailable. Use Install ZIP with a compatible file."
        };
        Some(Self {
            provider: ProviderProject::CurseForge {
                id: p.id,
                class: p.class_id?,
            },
            title: p.name,
            description: p.summary,
            downloads: p.download_count,
            icon: p.logo.and_then(|l| l.url),
            gallery: cf_gallery(p.screenshots),
            versions: vec![],
            blocked,
        })
    }
    fn blocked_reason(&self, actual: &str, filter: &str) -> &'static str {
        if let Some(actual) = worlds::game_version_filter(actual) {
            if worlds::game_version_filter(filter).is_some_and(|f| f != actual)
                || (!self.versions.is_empty() && !self.versions.iter().any(|v| v == actual))
            {
                return INCOMPATIBLE;
            }
        }
        if matches!(self.provider, ProviderProject::CurseForge { .. })
            && worlds::game_version_filter(actual).is_none()
            && worlds::game_version_filter(filter).is_none()
        {
            return "Select a Minecraft version to install from CurseForge";
        }
        self.blocked
    }
    pub(super) async fn gallery_urls(self, key: &str) -> Result<MediaUrls, String> {
        if !self.gallery.is_empty() {
            return Ok(self.gallery);
        }
        Ok(match self.provider {
            ProviderProject::Modrinth(id) => {
                let projects =
                    crate::services::api::modrinth::projects_bulk(std::slice::from_ref(&id))
                        .await?;
                projects
                    .into_iter()
                    .find(|p| p.project_id == id)
                    .map(|p| mr_gallery(p.gallery))
                    .unwrap_or_default()
            }
            ProviderProject::CurseForge { id, class } => {
                cf_gallery(cf::gallery(key, class, id).await?)
            }
        })
    }
}
fn mr_gallery(assets: Vec<crate::services::api::modrinth::GalleryEntry>) -> MediaUrls {
    assets
        .into_iter()
        .take(6)
        .map(|g| (g.url().into(), g.fallback_url().map(str::to_string)))
        .collect()
}
fn cf_gallery(assets: Vec<crate::services::api::curseforge::CfScreenshot>) -> MediaUrls {
    assets
        .into_iter()
        .take(6)
        .map(|g| match g.thumbnailUrl {
            Some(thumb) if !thumb.is_empty() => (thumb, Some(g.url)),
            _ => (g.url, None),
        })
        .collect()
}

#[derive(Clone, Default)]
pub(super) struct Token(Arc<AtomicBool>);
impl Token {
    fn retire(&mut self) {
        self.0.store(true, Ordering::Release);
        *self = Self::default();
    }
    pub(super) fn valid(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }
    fn admit_write(&self) -> Result<(), String> {
        // An RMW on the original dialog competes with retire's store in this
        // atomic's modification order. No state is reset: the next install in
        // the same dialog may also use the ticket, but Show never revives it.
        // On success the blocking transaction no longer consults this token.
        self.0
            .compare_exchange(false, false, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| "Operation cancelled".into())
    }
    async fn done(&self) {
        cancelled(self.0.clone()).await;
    }
}
#[derive(Default)]
pub(super) struct CatalogSession {
    dialog: Token,
    search: Token,
    preview: Token,
    intent: Option<Intent>,
    results: BTreeMap<String, Project>,
    decode_slots: OnceLock<Arc<tokio::sync::Semaphore>>,
}
impl CatalogSession {
    pub(super) fn retire_dialog(&mut self) {
        self.dialog.retire();
        self.retire_search();
    }
    fn retire_search(&mut self) {
        self.search.retire();
        self.preview.retire();
        self.results.clear();
        self.intent = None;
    }
    fn slots(&self) -> Arc<tokio::sync::Semaphore> {
        self.decode_slots
            .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
            .clone()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Intent {
    query: String,
    source: String,
    version: String,
}
impl Intent {
    fn get(m: &WorldsModel<'_>) -> Self {
        Self {
            query: m.get_mr_query().trim().chars().take(1000).collect(),
            source: m.get_search_source().into(),
            version: m.get_search_version().into(),
        }
    }
}

impl WorldsController {
    pub(super) fn clear_catalog_ui(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        m.set_mr_dialog(false);
        m.set_mr_query("".into());
        m.set_search_text(false);
        m.set_search_source("modrinth".into());
        m.set_search_version("".into());
        m.set_search_versions(ModelRc::default());
        m.set_versions_loading(false);
        m.set_versions_error("".into());
        clear_search_ui(&m);
    }
    fn open_catalog(&self, app: &AppWindow) {
        if !self.world_page(app) {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        self.session().catalog.retire_dialog();
        self.clear_catalog_ui(app);
        let m = app.global::<WorldsModel>();
        let actual = worlds::game_version_filter(&s.mc).unwrap_or_default();
        m.set_search_version(actual.into());
        m.set_search_versions(version_options(actual, vec![]));
        m.set_mr_dialog(true);
        self.load_releases(app);
        self.schedule_search(app, Duration::from_millis(300));
    }
    fn close_catalog(&self, app: &AppWindow) {
        if app.global::<WorldsModel>().get_installing() {
            return;
        }
        self.session().catalog.retire_dialog();
        self.clear_catalog_ui(app);
    }
    fn catalog_available(&self, app: &AppWindow) -> bool {
        let m = app.global::<WorldsModel>();
        self.available(app) && m.get_mr_dialog() && !Self::backups_route(app)
    }
    fn catalog_accepted(&self, app: &AppWindow, s: &Scope, token: &Token) -> bool {
        let m = app.global::<WorldsModel>();
        token.valid()
            && self.active(app)
            && self.accepted(app, s, true)
            && m.get_mr_dialog()
            && !Self::backups_route(app)
    }
    fn load_releases(&self, app: &AppWindow) {
        if !self.catalog_available(app) {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let m = app.global::<WorldsModel>();
        if m.get_versions_loading() {
            return;
        }
        m.set_versions_loading(true);
        m.set_versions_error("".into());
        let dialog = self.session().catalog.dialog.clone();
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! { biased;
                _ = dialog.done() => return,
                r = tokio::time::timeout(Duration::from_secs(20), (this.deps.releases)()) => r.unwrap_or_else(|_| Err("Version catalog timed out".into())),
            };
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                if !this.catalog_accepted(&app, &s, &dialog) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                m.set_versions_loading(false);
                match result {
                    Ok(mut values) => {
                        if let Some(current) = worlds::game_version_filter(&s.mc) {
                            values.insert(0, current.to_string());
                        }
                        m.set_search_versions(version_options(&m.get_search_version(), values));
                    }
                    Err(e) => {
                        m.set_versions_error(crate::settings_view::translate(&app, &e).into())
                    }
                }
            });
        });
    }
    pub(super) fn retire_search(&self, app: &AppWindow) {
        self.session().catalog.retire_search();
        clear_search_ui(&app.global::<WorldsModel>());
    }
    fn schedule_filter(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        self.schedule_search(
            app,
            if m.get_mr_query().trim().is_empty() {
                Duration::from_millis(300)
            } else {
                Duration::ZERO
            },
        );
    }
    fn schedule_search(&self, app: &AppWindow, wait: Duration) {
        if !self.catalog_available(app) {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        let intent = Intent::get(&m);
        m.set_search_text(!intent.query.is_empty());
        self.retire_search(app);
        let search = self.session().catalog.search.clone();
        m.set_mr_searching(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! { biased;
                _ = search.done() => return,
                r = async {
                    if !wait.is_zero() { tokio::time::sleep(wait).await; }
                    if !search.valid() { return Err("Operation cancelled".into()); }
                    this.check_epoch(&s).await?;
                    this.catalog_results(&intent, &search, s.epoch).await
                } => r,
            };
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                if !this.catalog_accepted(&app, &s, &search) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                if Intent::get(&m) != intent {
                    return;
                }
                m.set_mr_searching(false);
                let projects = match result {
                    Ok(p) => p,
                    Err(e) => {
                        m.set_mr_error(crate::settings_view::translate(&app, &e).into());
                        return;
                    }
                };
                let mut accepted = BTreeMap::new();
                let mut icons = vec![];
                let mut rows = vec![];
                for p in projects.into_iter().take(40) {
                    let id = p.key();
                    if accepted.contains_key(&id) {
                        continue;
                    }
                    let blocked = p.blocked_reason(&s.mc, &intent.version);
                    if let Some(url) = &p.icon {
                        icons.push((rows.len(), id.clone(), url.clone()));
                    }
                    rows.push(DatapackProject {
                        project_id: id.clone().into(),
                        title: p.title.chars().take(500).collect::<String>().into(),
                        description: p.description.chars().take(2000).collect::<String>().into(),
                        downloads: short_downloads(p.downloads).into(),
                        icon: Image::default(),
                        installable: blocked.is_empty(),
                        blocked_reason: crate::settings_view::translate(&app, blocked).into(),
                    });
                    accepted.insert(id, p);
                }
                {
                    let mut data = this.session();
                    data.catalog.results = accepted;
                    data.catalog.intent = Some(intent.clone());
                }
                m.set_mr_results(ModelRc::new(VecModel::from(rows)));
                m.set_search_completed(true);
                this.icons(s, intent, search, icons);
            });
        });
    }
    async fn key(&self) -> Result<String, String> {
        self.core
            .settings
            .lock()
            .await
            .curseforge_api_key
            .clone()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| MISSING_KEY.into())
    }
    async fn catalog_results(
        &self,
        i: &Intent,
        search: &Token,
        epoch: u64,
    ) -> Result<Vec<Project>, String> {
        let core = self.core.clone();
        let search = search.clone();
        // The select! cancellation branch polls on a timer. Recheck the
        // captured revision at each admission, including inside CF transport.
        let retired = move || {
            !search.valid()
                || core.directory_epoch.load(Ordering::Acquire) != epoch
                || !core.ui_visible.load(Ordering::Acquire)
                || core.quitting.load(Ordering::Acquire)
        };
        if retired() {
            return Err("Operation cancelled".into());
        }
        match i.source.as_str() {
            "modrinth" => Ok((self.deps.search)(i.query.clone(), i.version.clone())
                .await?
                .into_iter()
                .take(40)
                .filter_map(Project::from_mr)
                .collect()),
            "curseforge" => {
                let key = self.key().await;
                if retired() {
                    return Err("Operation cancelled".into());
                }
                Ok((self.deps.cf_search)(
                    key?,
                    i.query.clone(),
                    i.version.clone(),
                    Box::new(retired),
                )
                .await?
                .into_iter()
                .take(40)
                .filter_map(Project::from_cf)
                .collect())
            }
            _ => Err("Unknown datapack catalog".into()),
        }
    }
    fn result_project(&self, app: &AppWindow, id: &str) -> Option<(Project, Intent)> {
        let m = app.global::<WorldsModel>();
        let d = self.session();
        let intent = d
            .catalog
            .intent
            .as_ref()
            .filter(|i| **i == Intent::get(&m))?;
        Some((d.catalog.results.get(id)?.clone(), intent.clone()))
    }
    fn icons(&self, s: Scope, intent: Intent, search: Token, icons: Vec<(usize, String, String)>) {
        if icons.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            for (index, id, url) in icons {
                let result = tokio::select! { biased;
                    _ = search.done() => return,
                    r = this.decode_media(url, 128, 2 * 1024 * 1024) => r,
                };
                let Some(decoded) = result else {
                    continue;
                };
                let (c, s, token, intent) =
                    (this.clone(), s.clone(), search.clone(), intent.clone());
                let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                    if !c.catalog_accepted(&app, &s, &token) {
                        return;
                    }
                    let m = app.global::<WorldsModel>();
                    if Intent::get(&m) != intent {
                        return;
                    }
                    let list = m.get_mr_results();
                    if let Some(list) = list.as_any().downcast_ref::<VecModel<DatapackProject>>() {
                        if let Some(mut row) = list.row_data(index).filter(|r| r.project_id == id) {
                            row.icon = image(&decoded);
                            list.set_row_data(index, row);
                        }
                    }
                });
            }
        });
    }
    async fn decode_media(&self, url: String, edge: u32, cap: u64) -> Option<media::Image> {
        media::http_url(&url).ok()?;
        let slots = self.session().catalog.slots();
        let permit = slots.acquire_owned().await.ok()?;
        let temp = (self.deps.catalog_fetch)(url.clone(), cap).await.ok()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut bytes = vec![];
            temp.reopen()
                .ok()?
                .take(cap + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() as u64 > cap {
                return None;
            }
            media::thumbnail(&bytes, &url, edge).ok()
        })
        .await
        .ok()
        .flatten()
    }
    fn preview(&self, app: &AppWindow, id: String) {
        if !self.catalog_available(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        if id.is_empty() || m.get_expanded_project() == id {
            self.session().catalog.preview.retire();
            clear_gallery(&m);
            return;
        }
        let Some((p, intent)) = self.result_project(app, &id) else {
            return;
        };
        let Some(s) = self.scope() else {
            return;
        };
        let preview = {
            let mut d = self.session();
            d.catalog.preview.retire();
            d.catalog.preview.clone()
        };
        clear_gallery(&m);
        m.set_expanded_project(id.as_str().into());
        m.set_gallery_loading(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! { biased; _ = preview.done() => return, r = async {
                let key = if intent.source == "curseforge" { this.key().await? } else { String::new() };
                let mut seen = BTreeSet::new();
                let mut pixels = vec![];
                for (url, fallback) in (this.deps.gallery_urls)(key, p).await?.into_iter().take(6) {
                    let mut decoded = None;
                    for candidate in std::iter::once(url).chain(fallback) {
                        if seen.insert(candidate.clone()) { decoded = this.decode_media(candidate, 512, 4 * 1024 * 1024).await; }
                        if decoded.is_some() { break; }
                    }
                    pixels.push(decoded);
                }
                Ok::<_,String>(pixels)
            } => r };
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                if !this.catalog_accepted(&app, &s, &preview) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                if m.get_expanded_project() != id || Intent::get(&m) != intent {
                    return;
                }
                m.set_gallery_loading(false);
                match result {
                    Ok(images) => m.set_gallery(ModelRc::new(VecModel::from(
                        images
                            .iter()
                            .map(|i| i.as_ref().map(image).unwrap_or_default())
                            .collect::<Vec<_>>(),
                    ))),
                    Err(e) => m.set_gallery_error(crate::settings_view::translate(&app, &e).into()),
                }
            });
        });
    }
    pub(super) fn download(&self, app: &AppWindow, project: Option<String>) {
        if if project.is_some() {
            !self.catalog_available(app)
        } else {
            !self.world_page(app)
        } {
            return;
        }
        let Some(mut s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        let catalog = if let Some(project) = project {
            let Some((p, i)) = self.result_project(app, &project) else {
                return;
            };
            if !p.blocked_reason(&s.mc, &i.version).is_empty() {
                return;
            }
            s.catalog_ticket = Some(self.session().catalog.dialog.clone());
            Some((p, i))
        } else {
            None
        };
        let url = m.get_download_url().to_string();
        if catalog.is_none() {
            if let Err(e) = worlds::download_name(&url) {
                error(app, &e);
                return;
            }
        }
        m.set_installing(true);
        m.set_mr_error("".into());
        m.set_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let work = async {
                let file = if let Some((p, i)) = &catalog {
                    // A browse filter may narrow unknown installations, but
                    // cannot replace the actual MC of a known installation.
                    let mc = worlds::game_version_filter(&s.mc)
                        .or_else(|| worlds::game_version_filter(&i.version))
                        .unwrap_or_default();
                    let file = match &p.provider {
                        ProviderProject::Modrinth(id) => {
                            let versions = (this.deps.versions)(id.clone(), mc.into()).await?;
                            let versions = versions
                                .into_iter()
                                .filter(|v| v.project_id.is_empty() || v.project_id == *id)
                                .collect();
                            worlds::CatalogFile::from(worlds::compatible_file(
                                versions,
                                worlds::game_version_filter(mc),
                            )?)
                        }
                        ProviderProject::CurseForge { id, class } => {
                            (this.deps.cf_artifact)(this.key().await?, *class, *id, mc.into())
                                .await?
                        }
                    };
                    media::http_url(&file.url)?;
                    files::validate_name(&file.name)?;
                    if !file.name.to_ascii_lowercase().ends_with(".zip") {
                        return Err("Datapack filename must end in .zip".into());
                    }
                    if file.size.is_some_and(|n| n > worlds::MAX_PACK_BYTES) {
                        return Err("Download exceeds size limit".into());
                    }
                    file
                } else {
                    worlds::CatalogFile {
                        name: worlds::download_name(&url)?,
                        url,
                        size: None,
                        hashes: vec![],
                    }
                };
                let fetch = if catalog.is_some() {
                    &this.deps.catalog_fetch
                } else {
                    &this.deps.fetch
                };
                let temp = fetch(file.url.clone(), worlds::MAX_PACK_BYTES).await?;
                this.check_epoch(&s).await?;
                Ok::<_, String>((temp, file))
            };
            let result = tokio::select! {biased;
                _=cancelled(s.cancel.clone()) => Err("Operation cancelled".into()),
                _=async {
                    if let Some(dialog) = &s.catalog_ticket { dialog.done().await; }
                    else { std::future::pending::<()>().await; }
                } => Err("Operation cancelled".into()),
                r=work => r
            };
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                m.set_installing(false);
                if let Some(((_, i), dialog)) = catalog.as_ref().zip(s.catalog_ticket.as_ref()) {
                    if !this.catalog_accepted(&app, &s, dialog) || Intent::get(&m) != *i {
                        this.renew_cancel();
                        return;
                    }
                }
                if s.cancel.load(Ordering::Acquire) || !this.active(&app) {
                    this.renew_cancel();
                    this.operation_failed(&app, "Operation cancelled");
                    return;
                }
                match result {
                    Ok((temp, file)) => {
                        #[cfg(test)]
                        let phase = this.deps.catalog_install_phase.clone();
                        m.set_installing(true);
                        this.operation_scoped(
                            &app,
                            s,
                            false,
                            SelectionUpdate::Keep,
                            "Datapack installed",
                            move |s, core| {
                                let stopped = || s.cancel.load(Ordering::Acquire);
                                if let Some(dialog) = &s.catalog_ticket {
                                    s.check_catalog_ticket()?;
                                    let meta = manager::load_meta(&s.root)
                                        .ok_or("Cannot read server metadata")?;
                                    if meta.mc_version != s.mc {
                                        return Err(
                                            "Server Minecraft version changed; reopen Worlds"
                                                .into(),
                                        );
                                    }
                                    let cancelled = || stopped() || !dialog.valid();
                                    #[cfg(test)]
                                    let first_chunk = std::cell::Cell::new(true);
                                    worlds::verify_catalog_file(temp.path(), &file, || {
                                        #[cfg(test)]
                                        if !first_chunk.replace(false) {
                                            phase(CatalogInstallPhase::Digest);
                                        }
                                        cancelled()
                                    })?;
                                    return worlds::install_catalog_download(
                                        &s.root,
                                        &s.world,
                                        temp.path(),
                                        &file.name,
                                        cancelled,
                                        || {
                                            #[cfg(test)]
                                            phase(CatalogInstallPhase::BeforeWrite);
                                            s.check_write_scope(core)?;
                                            dialog.admit_write()
                                        },
                                        #[cfg(test)]
                                        || phase(CatalogInstallPhase::AfterDirectoryWrite),
                                    )
                                    .map(|_| ());
                                }
                                worlds::install_download_checked(
                                    &s.root,
                                    &s.world,
                                    temp.path(),
                                    &file.name,
                                    stopped,
                                )
                                .map(|_| ())
                            },
                        );
                    }
                    Err(e) => {
                        if catalog.is_some() {
                            m.set_mr_error(crate::settings_view::translate(&app, &e).into());
                        }
                        this.renew_cancel();
                        this.operation_failed(&app, &e);
                        error(&app, &e);
                    }
                }
            });
        });
    }
}

fn image(pixels: &media::Image) -> Image {
    Image::from_rgba8(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &pixels.rgba,
            pixels.width,
            pixels.height,
        ),
    )
}
fn clear_gallery(m: &WorldsModel<'_>) {
    m.set_expanded_project("".into());
    m.set_gallery_loading(false);
    m.set_gallery_error("".into());
    m.set_gallery(ModelRc::default());
}
fn clear_search_ui(m: &WorldsModel<'_>) {
    m.set_mr_searching(false);
    m.set_search_completed(false);
    m.set_mr_results(ModelRc::default());
    m.set_mr_error("".into());
    clear_gallery(m);
}

#[cfg(test)]
impl WorldsController {
    pub(super) async fn check_blocked_key_admission(&self, app: &AppWindow) {
        // Poll the real post-epoch provider path directly so the outer timer
        // cannot mask a missing admission check. Hold the actual key mutex.
        let m = app.global::<WorldsModel>();
        let scope = self.scope().unwrap();
        self.check_epoch(&scope).await.unwrap();
        let settings = self.core.settings.lock().await;
        m.invoke_open_modrinth();
        m.invoke_source_selected("curseforge".into());
        m.invoke_query_edited("cedar".into());
        let intent = Intent::get(&m);
        let token = self.session().catalog.search.clone();
        let mut pending = std::pin::pin!(self.catalog_results(&intent, &token, scope.epoch));
        std::future::poll_fn(|cx| {
            assert!(
                std::future::Future::poll(pending.as_mut(), cx).is_pending(),
                "must wait for the key"
            );
            std::task::Poll::Ready(())
        })
        .await;
        m.invoke_close_modrinth();
        app.global::<ServerView>()
            .invoke_select_tab("console".into());
        assert_eq!(app.global::<ServerView>().get_active_tab(), "console");
        assert!(!token.valid());
        drop(settings);
        assert_eq!(pending.await.err().as_deref(), Some("Operation cancelled"));
    }
}

pub(super) fn bind(c: &WorldsController, app: &AppWindow) {
    let m = app.global::<WorldsModel>();
    macro_rules! bind {
        ($method:ident, |$c:ident, $app:ident $(,$v:ident)?| $body:expr) => {{
            let $c = c.clone();
            m.$method(move |$($v)?| { if let Some($app) = $c.weak.upgrade() { $body } });
        }};
    }
    bind!(on_open_modrinth, |c, a| c.open_catalog(&a));
    bind!(on_close_modrinth, |c, a| c.close_catalog(&a));
    bind!(on_suspend_search, |c, a| {
        c.session().catalog.retire_dialog();
        c.clear_catalog_ui(&a);
        // A pre-admission install observes the retired dialog; a filesystem
        // transaction already admitted remains under its original reservation.
    });
    bind!(on_load_versions, |c, a| c.load_releases(&a));
    bind!(on_search_modrinth, |c, a| c
        .schedule_search(&a, Duration::ZERO));
    bind!(on_query_edited, |c, a, value| {
        let m = a.global::<WorldsModel>();
        if c.catalog_available(&a) && m.get_mr_query() != value {
            let query: SharedString = value.chars().take(1000).collect::<String>().into();
            let changed = query.trim() != m.get_mr_query().trim();
            m.set_search_text(!query.trim().is_empty());
            m.set_mr_query(query);
            if changed {
                c.schedule_search(&a, Duration::from_millis(300));
            }
        }
    });
    bind!(on_source_selected, |c, a, value| {
        let m = a.global::<WorldsModel>();
        if c.catalog_available(&a)
            && matches!(value.as_str(), "modrinth" | "curseforge")
            && m.get_search_source() != value
        {
            m.set_search_source(value);
            c.schedule_filter(&a);
        }
    });
    bind!(on_version_selected, |c, a, value| {
        let m = a.global::<WorldsModel>();
        if c.catalog_available(&a)
            && m.get_search_version() != value
            && m.get_search_versions().iter().any(|v| v == value)
        {
            m.set_search_version(value);
            c.schedule_filter(&a);
        }
    });
    bind!(on_preview_project, |c, a, id| c.preview(&a, id.into()));
    bind!(on_install_modrinth, |c, a, id| c
        .download(&a, Some(id.into())));
}
