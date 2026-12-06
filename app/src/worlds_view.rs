//! Production Worlds controller: immutable confirmation targets, directory and
//! world epochs, cancellable picker/network work, service-level admission.
use crate::services::api::curseforge::datapacks as cf;
use crate::services::api::modrinth::{ModrinthProject, ModrinthVersion};
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::{files, manager, world_config, worlds},
        settings::Settings,
    },
    AppWindow, BackupItem, BackupWorldChoice, DatapackItem, GameruleItem, Nav, ServerView,
    WorldItem, WorldsModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
mod search;
mod settings;
type Fetch = Arc<dyn Fn(String, u64) -> Job<Result<tempfile::NamedTempFile, String>> + Send + Sync>;
type Catalog<T> = Arc<dyn Fn(String, String) -> Job<Result<Vec<T>, String>> + Send + Sync>;
#[cfg(test)]
type DirectoryProbe =
    Arc<dyn Fn(&Path, &std::fs::Metadata) -> Result<worlds::DirectoryId, String> + Send + Sync>;
#[derive(Clone)]
pub(crate) struct WorldsDependencies {
    pub pick: Arc<dyn Fn(bool) -> Job<Option<String>> + Send + Sync>,
    pub search: Catalog<ModrinthProject>,
    pub versions: Catalog<ModrinthVersion>,
    pub fetch: Fetch,
    pub catalog_fetch: Fetch,
    pub cf_search: search::CfSearch,
    pub cf_artifact: search::CfArtifact,
    gallery_urls: search::GalleryUrls,
    pub releases: Arc<dyn Fn() -> Job<Result<Vec<String>, String>> + Send + Sync>,
    pub before_work: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    catalog_install_phase: Arc<dyn Fn(CatalogInstallPhase) + Send + Sync>,
    #[cfg(test)]
    settings_read_phase: Arc<dyn Fn(SettingsReadPhase) + Send + Sync>,
    #[cfg(test)]
    directory_probe: DirectoryProbe,
    #[cfg(test)]
    pack_read_phase: Arc<dyn Fn(PackReadPhase) + Send + Sync>,
}
#[cfg(test)]
#[derive(Clone, Copy)]
enum PackReadPhase {
    Snapshot,
    Completion,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SettingsReadPhase {
    Snapshot,
    Completion,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CatalogInstallPhase {
    Digest,
    BeforeWrite,
    AfterDirectoryWrite,
}
impl Default for WorldsDependencies {
    fn default() -> Self {
        Self {
            pick: Arc::new(|folder| {
                Box::pin(async move {
                    let dialog = rfd::AsyncFileDialog::new();
                    let file = if folder {
                        dialog.pick_folder().await
                    } else {
                        dialog
                            .add_filter("Datapack ZIP", &["zip"])
                            .pick_file()
                            .await
                    };
                    file.map(|f| f.path().to_string_lossy().into_owned())
                })
            }),
            search: Arc::new(|q, mc| {
                Box::pin(async move {
                    crate::services::api::modrinth::search(
                        &q,
                        "datapack",
                        &["datapack".into()],
                        worlds::game_version_filter(&mc),
                        40,
                    )
                    .await
                })
            }),
            versions: Arc::new(|id, mc| {
                Box::pin(async move {
                    crate::services::api::modrinth::project_versions(
                        &id,
                        worlds::game_version_filter(&mc),
                        Some("datapack"),
                    )
                    .await
                })
            }),
            fetch: Arc::new(|url, cap| {
                Box::pin(async move { worlds::fetch_temp(&url, cap).await })
            }),
            catalog_fetch: Arc::new(|url, cap| {
                Box::pin(
                    async move { crate::services::server::mods::media::fetch(&url, cap).await },
                )
            }),
            cf_search: Arc::new(|key, q, mc, retired| {
                Box::pin(async move { cf::search(&key, &q, &mc, retired).await })
            }),
            cf_artifact: Arc::new(|key, class, id, mc| {
                Box::pin(async move { cf::artifact(&key, class, id, &mc).await })
            }),
            gallery_urls: Arc::new(|key, project| {
                Box::pin(async move { project.gallery_urls(&key).await })
            }),
            releases: Arc::new(|| {
                Box::pin(crate::services::catalog::core_versions("vanilla", false))
            }),
            before_work: Arc::new(|| {}),
            #[cfg(test)]
            catalog_install_phase: Arc::new(|_| {}),
            #[cfg(test)]
            settings_read_phase: Arc::new(|_| {}),
            #[cfg(test)]
            directory_probe: Arc::new(worlds::directory_id),
            #[cfg(test)]
            pack_read_phase: Arc::new(|_| {}),
        }
    }
}
impl WorldsDependencies {
    fn archive_paths(
        &self,
        targets: &worlds::WorldTargets,
        selected: &str,
    ) -> Result<worlds::WorldPathSnapshot, String> {
        #[cfg(not(test))]
        let probe = worlds::directory_id;
        #[cfg(test)]
        let probe = self.directory_probe.as_ref();
        targets
            .snapshot(selected, probe)
            .map_err(archive_identity_error)
    }
}
#[derive(Clone)]
struct Scope {
    generation: u64,
    epoch: u64,
    world_epoch: u64,
    id: String,
    root: PathBuf,
    settings: Settings,
    world: String,
    mc: String,
    cancel: Arc<AtomicBool>,
    // Set only on the individual catalog install operation, not the session.
    catalog_ticket: Option<search::Token>,
}
impl Scope {
    fn check_catalog_ticket(&self) -> Result<(), String> {
        if self.catalog_ticket.as_ref().is_some_and(|t| !t.valid()) {
            return Err("Operation cancelled".into());
        }
        Ok(())
    }

    fn check_write_scope(&self, core: &CoreState) -> Result<(), String> {
        if core.directory_epoch.load(Ordering::Acquire) != self.epoch {
            return Err("Server directory changed; reopen Worlds".into());
        }
        if self.cancel.load(Ordering::Acquire) {
            return Err("Operation cancelled".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Confirmation {
    scope: Scope,
    kind: String,
    name: String,
    enabled: bool,
    target_world: String,
    archive_paths: Option<Arc<worlds::WorldPathSnapshot>>,
    archive_identity: Option<worlds::ArchiveIdentity>,
}
#[derive(Clone)]
struct AutoDraft {
    scope: Scope,
    directory: worlds::DirectoryId,
    baseline: i64,
    days: i64,
    keep: i64,
    selection: worlds::BackupScope,
}
impl Confirmation {
    fn archive_target(&self) -> Option<&str> {
        match self.kind.as_str() {
            "restore" => Some(&self.target_world),
            "delete-world" => Some(&self.name),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionUpdate {
    Keep,
    Clear,
    Reread,
}
const DRAFT_GUARD: &str = "Save or discard the draft in Worlds first";
const ARCHIVE_RETRY: &str =
    "World paths changed; cancel, refresh Worlds and request the operation again";
type SettingsRead = Result<settings::LoadedSettings, String>;

#[derive(Default)]
struct Session {
    generation: u64,
    world_epoch: u64,
    scope: Option<Scope>,
    confirm: Option<Confirmation>,
    refreshing: bool,
    list_revision: u64,
    pack_revision: u64,
    settings_revision: u64,
    refresh_again: bool,
    settings: Option<settings::LoadedSettings>,
    // Hold a pending read until a confirmed write is known to have affected
    // the selection. Rejected/unrelated operations do not retire its revision.
    archive_read: Option<Option<SettingsRead>>,
    catalog: search::CatalogSession,
    backup_page: u64,
    auto_selected: BTreeSet<String>,
    manual_selected: BTreeSet<String>,
    archive_inventory: std::collections::BTreeMap<String, worlds::ArchiveIdentity>,
    auto_baseline: Option<(worlds::DirectoryId, i64)>,
    auto_confirm: Option<AutoDraft>,
}
#[derive(Clone)]
pub(crate) struct WorldsController {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    deps: WorldsDependencies,
    data: Arc<Mutex<Session>>,
}
impl WorldsController {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn scope(&self) -> Option<Scope> {
        self.session().scope.clone()
    }
    fn accepted(&self, app: &AppWindow, s: &Scope, world: bool) -> bool {
        let current = {
            let d = self.session();
            d.generation == s.generation
                && d.scope.as_ref().is_some_and(|now| {
                    now.id == s.id
                        && now.root == s.root
                        && (!world || now.world_epoch == s.world_epoch && now.world == s.world)
                })
        };
        if !current {
            return false;
        }
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
            || self
                .core
                .settings
                .try_lock()
                .is_ok_and(|v| v.servers_dir() != s.settings.servers_dir())
        {
            self.close(app);
            error(app, "Server directory changed; reopen Worlds");
            return false;
        }
        true
    }
    fn available(&self, app: &AppWindow) -> bool {
        self.available_for(app, false)
    }
    fn available_for(&self, app: &AppWindow, draft_edit: bool) -> bool {
        if !self.active(app) {
            return false;
        }
        let m = app.global::<WorldsModel>();
        m.get_ready()
            && !crate::backups_view::blocked(app)
            && !app.global::<ServerView>().get_action_open()
            && (!m.get_busy() || draft_edit && !m.get_pack_toggle_name().is_empty())
            && !m.get_loading()
            && !m.get_picking()
            && !m.get_installing()
            && !m.get_saving_auto()
            && m.get_confirm_kind().is_empty()
            && self.scope().is_some_and(|s| self.accepted(app, &s, false))
    }
    fn active(&self, app: &AppWindow) -> bool {
        self.core.ui_visible.load(Ordering::Acquire)
            && !self.core.quitting.load(Ordering::Acquire)
            && app.global::<Nav>().get_current_screen() == "server"
            && matches!(
                app.global::<ServerView>().get_active_tab().as_str(),
                "worlds" | "backups"
            )
            && !app.global::<ServerView>().get_is_proxy()
    }
    fn backups_route(app: &AppWindow) -> bool {
        app.global::<ServerView>().get_active_tab() == "backups"
    }
    fn world_backups(app: &AppWindow) -> bool {
        Self::backups_route(app) && !app.global::<crate::ServerBackupsModel>().get_server_track()
    }
    fn world_page(&self, app: &AppWindow) -> bool {
        let m = app.global::<WorldsModel>();
        self.available(app) && !Self::backups_route(app) && !m.get_mr_dialog()
    }
    fn enter(&self, app: &AppWindow) {
        if !self.active(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        let id = app.global::<ServerView>().get_server_id();
        self.open(app, &id);
        m.set_backup_dialog(Self::backups_route(app));
        if Self::backups_route(app) {
            self.open_backups(app);
        } else if m.get_auto_loading() {
            self.session().backup_page += 1;
            m.set_auto_loading(false);
        }
    }
    fn leave_tab(&self, app: &AppWindow) {
        if !app.global::<WorldsModel>().get_settings_dirty() {
            self.close(app);
            return;
        }
        let mut d = self.session();
        d.generation += 1;
        let generation = d.generation;
        if let Some(s) = &mut d.scope {
            s.cancel.store(true, Ordering::Release);
            s.cancel = Arc::default();
            s.generation = generation;
        }
        d.refreshing = false;
        d.refresh_again = false;
        d.backup_page += 1;
        d.catalog.retire_dialog();
        drop(d);
        let m = app.global::<WorldsModel>();
        m.set_auto_loading(false);
        m.set_refreshing(false);
        m.set_packs_refreshing(false);
        self.clear_catalog_ui(app);
    }
    fn close(&self, app: &AppWindow) {
        {
            let mut d = self.session();
            if let Some(s) = &d.scope {
                s.cancel.store(true, Ordering::Release);
            }
            d.generation += 1;
            d.world_epoch += 1;
            d.catalog.retire_dialog();
            d.backup_page += 1;
            d.auto_selected.clear();
            d.manual_selected.clear();
            d.archive_inventory.clear();
            d.auto_confirm = None;
            d.scope = None;
            d.confirm = None;
            d.refreshing = false;
            d.refresh_again = false;
            d.settings = None;
            d.archive_read = None;
        }
        let m = app.global::<WorldsModel>();
        m.set_server_id("".into());
        m.set_ready(false);
        m.set_loading(false);
        m.set_refreshing(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_installing(false);
        m.set_error("".into());
        m.set_worlds(ModelRc::default());
        m.set_backups(ModelRc::default());
        m.set_backup_count(0);
        m.set_backup_dialog(false);
        m.set_restore_target("".into());
        m.set_auto_loading(false);
        m.set_auto_ready(false);
        m.set_auto_selected(false);
        m.set_auto_worlds(ModelRc::default());
        m.set_manual_worlds(ModelRc::default());
        m.set_manual_count(0);
        m.set_saving_auto(false);
        m.set_auto_error("".into());
        m.set_confirm_kind("".into());
        m.set_confirm_target("".into());
        m.set_confirm_error("".into());
        self.clear_catalog_ui(app);
        m.set_download_url("".into());
        self.clear_selected(app);
    }
    fn clear_selected(&self, app: &AppWindow) {
        self.session().settings = None;
        let m = app.global::<WorldsModel>();
        m.set_selected_world("".into());
        m.set_datapacks(ModelRc::default());
        m.set_pack_toggle_name("".into());
        m.set_pack_toggle_enabled(false);
        m.set_packs_refreshing(false);
        m.set_settings_loading(false);
        m.set_settings_error("".into());
        m.set_seed("unknown".into());
        m.set_difficulty("unknown".into());
        m.set_hardcore(false);
        m.set_allow_cheats(false);
        m.set_gamerules(ModelRc::default());
        self.reset_settings_state(app);
    }
    fn open(&self, app: &AppWindow, id: &str) {
        if !self.active(app) || app.global::<ServerView>().get_server_id() != id {
            return;
        }
        if self
            .scope()
            .is_some_and(|s| s.id == id && self.accepted(app, &s, false))
        {
            return;
        }
        self.close(app);
        let settings = match self.core.settings.try_lock() {
            Ok(s) => s.clone(),
            Err(_) => {
                error(app, "Settings are busy; retry");
                return;
            }
        };
        if let Err(e) = crate::services::server::runtime::valid_id(id) {
            error(app, &e);
            return;
        }
        let (generation, world_epoch) = {
            let d = self.session();
            (d.generation, d.world_epoch)
        };
        let s = Scope {
            generation,
            epoch: self.core.directory_epoch.load(Ordering::Acquire),
            world_epoch,
            id: id.into(),
            root: settings.server_folder(id),
            settings,
            world: String::new(),
            mc: String::new(),
            cancel: Arc::default(),
            catalog_ticket: None,
        };
        self.session().scope = Some(s.clone());
        let m = app.global::<WorldsModel>();
        m.set_server_id(id.into());
        m.set_backup_dialog(Self::backups_route(app));
        m.set_loading(true);
        self.session().refreshing = true;
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, |root| {
                    let meta = manager::load_meta(root).ok_or("Cannot read server metadata")?;
                    if meta.is_proxy {
                        return Err("Worlds are not supported for proxy servers".into());
                    }
                    let level = worlds::configured_level(root)?;
                    Ok((
                        meta,
                        worlds::list_checked(root, Some(&level))?,
                        worlds::backup_inventory(root)?,
                    ))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, false) {
                    return;
                }
                this.session().refreshing = false;
                let m = app.global::<WorldsModel>();
                m.set_loading(false);
                match result {
                    Ok((meta, items, backups)) => {
                        if meta.id != s.id {
                            error(&app, "Server metadata ID does not match requested server");
                            return;
                        }
                        if let Some(scope) = this.session().scope.as_mut() {
                            scope.mc = meta.mc_version;
                        }
                        m.set_ready(true);
                        m.set_auto_days(meta.auto_backup_days.to_string().into());
                        m.set_auto_keep(meta.auto_backup_keep.to_string().into());
                        this.render_worlds(&app, items);
                        this.render_backups(&app, backups);
                        if Self::backups_route(&app) {
                            this.open_backups(&app);
                        }
                    }
                    Err(e) => error(&app, &e),
                }
            });
        });
    }
    async fn read<T: Send + 'static>(
        &self,
        s: &Scope,
        f: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.read_at_root(s, move |s| {
            validate_meta(s, &manager::find_server(&s.settings, &s.id)?)?;
            f(&s.root)
        })
        .await
    }
    async fn read_at_root<T: Send + 'static>(
        &self,
        s: &Scope,
        f: impl FnOnce(&Scope) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.check_epoch(s).await?;
        let s = s.clone();
        let barrier = self.deps.before_work.clone();
        tokio::task::spawn_blocking(move || {
            barrier();
            validate_root(&s)?;
            f(&s)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    async fn check_epoch(&self, s: &Scope) -> Result<(), String> {
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
            || self.core.settings.lock().await.servers_dir() != s.settings.servers_dir()
        {
            return Err("Server directory changed; reopen Worlds".into());
        }
        Ok(())
    }
    async fn mutate<T: Send + 'static>(
        &self,
        s: &Scope,
        stopped: bool,
        f: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.mutate_scoped(s, stopped, |s, _| f(&s.root)).await
    }
    async fn mutate_scoped<T: Send + 'static>(
        &self,
        s: &Scope,
        stopped: bool,
        f: impl FnOnce(&Scope, &CoreState) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        s.check_catalog_ticket()?;
        let settings = self.core.settings.lock().await;
        s.check_catalog_ticket()?;
        if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
            || settings.servers_dir() != s.settings.servers_dir()
        {
            return Err("Server directory changed; reopen Worlds".into());
        }
        let reservation = crate::services::server::runtime::reserve(
            &self.core.process,
            &settings,
            &s.id,
            stopped,
        )
        .await;
        s.check_catalog_ticket()?;
        let reservation = reservation?;
        drop(settings);
        let s = s.clone();
        let barrier = self.deps.before_work.clone();
        let core = self.core.clone();
        tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            barrier();
            s.check_write_scope(&core)?;
            s.check_catalog_ticket()?;
            validate_scope(&s)?;
            f(&s, &core)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    fn render_worlds(&self, app: &AppWindow, items: Vec<worlds::WorldInfo>) {
        let m = app.global::<WorldsModel>();
        let selected = m.get_selected_world();
        let rows: Vec<_> = items
            .into_iter()
            .map(|w| WorldItem {
                name: w.name.clone().into(),
                size_text: files::size_text(w.size_bytes).into(),
                modified: "".into(),
                has_backup: w.backup,
                selected: selected == w.name,
            })
            .collect();
        if let Some(model) = reconcile(m.get_worlds(), rows, |r| r.name.clone()) {
            m.set_worlds(model);
        }
        self.render_auto_worlds(app);
        self.render_manual_worlds(app);
    }
    fn render_backups(
        &self,
        app: &AppWindow,
        names: std::collections::BTreeMap<String, worlds::ArchiveIdentity>,
    ) {
        let m = app.global::<WorldsModel>();
        let count = names.len().min(i32::MAX as usize) as i32;
        if m.get_backup_count() != count {
            m.set_backup_count(count);
        }
        if let Some(model) = reconcile(
            m.get_backups(),
            names
                .keys()
                .map(|name| BackupItem {
                    name: name.as_str().into(),
                })
                .collect(),
            |r| r.name.clone(),
        ) {
            m.set_backups(model);
        }
        self.session().archive_inventory = names;
    }
    fn refresh(&self, app: &AppWindow) {
        if !self.active(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        if !m.get_ready() {
            if !m.get_loading()
                && !m.get_busy()
                && !m.get_picking()
                && !m.get_installing()
                && m.get_confirm_kind().is_empty()
                && !m.get_mr_dialog()
            {
                let id = app.global::<ServerView>().get_server_id();
                if !id.is_empty() {
                    self.close(app);
                    self.enter(app);
                }
            }
            return;
        }
        if !self.available(app) || self.session().refreshing || m.get_mr_dialog() {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let revision = {
            let mut d = self.session();
            d.refreshing = true;
            d.list_revision
        };
        m.set_refreshing(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, |root| {
                    let level = worlds::configured_level(root)?;
                    Ok((
                        worlds::list_checked(root, Some(&level))?,
                        worlds::backup_inventory(root)?,
                    ))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, false) {
                    return;
                }
                let (stale, again) = {
                    let mut d = this.session();
                    d.refreshing = false;
                    (
                        d.list_revision != revision,
                        std::mem::take(&mut d.refresh_again),
                    )
                };
                let m = app.global::<WorldsModel>();
                m.set_refreshing(false);
                if stale {
                    if again {
                        this.refresh(&app);
                    }
                    return;
                }
                match result {
                    Ok((items, backups)) => {
                        m.set_error("".into());
                        if m.get_confirm_kind().is_empty()
                            && !items.iter().any(|w| m.get_restore_target() == w.name)
                        {
                            m.set_restore_target("".into());
                        }
                        if !m.get_selected_world().is_empty()
                            && !items.iter().any(|w| m.get_selected_world() == w.name)
                            && !m.get_settings_dirty()
                            && this.accepted(&app, &s, true)
                            && this.available(&app)
                            && !m.get_mr_dialog()
                        {
                            this.clear_selected(&app);
                            this.select_scope(None);
                        }
                        this.render_worlds(&app, items);
                        this.render_backups(&app, backups);
                    }
                    Err(e) => error(&app, &e),
                }
            });
        });
    }
    fn select(&self, app: &AppWindow, world: &str) {
        if !self.world_page(app) {
            return;
        }
        if !app
            .global::<WorldsModel>()
            .get_worlds()
            .iter()
            .any(|w| w.name == world)
        {
            return;
        }
        let same = app.global::<WorldsModel>().get_selected_world() == world;
        if !allow_discard_navigation(app) {
            return;
        }
        self.clear_selected(app);
        self.clear_catalog_ui(app);
        self.select_scope((!same).then_some(world));
        let m = app.global::<WorldsModel>();
        if !same {
            m.set_selected_world(world.into());
        }
        if let Some(v) = m
            .get_worlds()
            .as_any()
            .downcast_ref::<VecModel<WorldItem>>()
        {
            for i in 0..v.row_count() {
                if let Some(mut row) = v.row_data(i) {
                    let selected = !same && row.name == world;
                    if row.selected != selected {
                        row.selected = selected;
                        v.set_row_data(i, row);
                    }
                }
            }
        }
        if !same {
            self.load_selected(app, true);
        }
    }
    fn select_scope(&self, world: Option<&str>) {
        {
            let mut d = self.session();
            d.world_epoch += 1;
            let epoch = d.world_epoch;
            d.catalog.retire_dialog();
            if let Some(s) = d.scope.as_mut() {
                s.cancel.store(true, Ordering::Release);
                s.cancel = Arc::default();
                s.world_epoch = epoch;
                s.world = world.unwrap_or_default().into();
            }
        }
    }
    fn load_selected(&self, app: &AppWindow, settings_read: bool) {
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        let (pack_revision, settings_revision) = {
            let mut d = self.session();
            d.pack_revision += 1;
            let settings_revision = settings_read.then(|| {
                d.settings_revision += 1;
                d.settings_revision
            });
            (d.pack_revision, settings_revision)
        };
        if settings_read {
            m.set_settings_loading(true);
            m.set_settings_error("".into());
        }
        m.set_packs_refreshing(true);
        let this = self.clone();
        let world = s.world.clone();
        #[cfg(test)]
        let read_phase = this.deps.settings_read_phase.clone();
        #[cfg(test)]
        let pack_read = this.deps.pack_read_phase.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, move |root| {
                    let settings = settings_read.then(|| {
                        let snapshot = settings::LoadedSettings::read(root, &world);
                        #[cfg(test)]
                        read_phase(SettingsReadPhase::Snapshot);
                        snapshot
                    });
                    let packs = worlds::list_datapacks(root, &world);
                    #[cfg(test)]
                    pack_read(PackReadPhase::Snapshot);
                    Ok((settings, packs))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                #[cfg(test)]
                (this.deps.pack_read_phase)(PackReadPhase::Completion);
                #[cfg(test)]
                if settings_read {
                    (this.deps.settings_read_phase)(SettingsReadPhase::Completion);
                }
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                let (latest_settings, latest_packs) = {
                    let d = this.session();
                    (
                        settings_revision == Some(d.settings_revision),
                        pack_revision == d.pack_revision,
                    )
                };
                if latest_packs {
                    m.set_packs_refreshing(false);
                }
                match result {
                    Ok((settings, packs)) => {
                        if let Some(settings) = settings.filter(|_| latest_settings) {
                            this.receive_settings(&app, settings);
                        }
                        if !latest_packs {
                            return;
                        }
                        match packs {
                            Ok(packs) => render_packs(&m, packs),
                            Err(e) => error(&app, &e),
                        }
                    }
                    Err(e) => {
                        if latest_settings {
                            this.receive_settings(&app, Err(e));
                        } else if latest_packs {
                            error(&app, &e);
                        }
                    }
                }
            });
        });
    }
    fn receive_settings(&self, app: &AppWindow, result: SettingsRead) {
        if let Some(deferred) = &mut self.session().archive_read {
            *deferred = Some(result);
            return;
        }
        self.publish_settings(app, result);
    }
    fn publish_settings(&self, app: &AppWindow, result: SettingsRead) {
        let m = app.global::<WorldsModel>();
        m.set_settings_loading(false);
        match result {
            Ok(snapshot) => self.install_settings(app, snapshot),
            Err(e) => m.set_settings_error(crate::settings_view::translate(app, &e).into()),
        }
    }
    fn finish(
        &self,
        app: &AppWindow,
        s: &Scope,
        result: Result<(), String>,
        selection: SelectionUpdate,
        outcome: &'static str,
    ) {
        if !self.accepted(app, s, false) {
            return;
        }
        self.renew_cancel();
        let m = app.global::<WorldsModel>();
        m.set_busy(false);
        m.set_installing(false);
        m.set_saving_auto(false);
        match result {
            Ok(()) => {
                m.set_confirm_kind("".into());
                m.set_confirm_error("".into());
                self.session().confirm = None;
                m.set_error("".into());
                self.toast(app, outcome, "success");
                if selection == SelectionUpdate::Clear {
                    self.clear_selected(app);
                    self.select_scope(None);
                }
                self.refresh_after_write(app);
                if self.accepted(app, s, true) && selection != SelectionUpdate::Clear {
                    if selection == SelectionUpdate::Reread {
                        // The previous baseline is not an editable snapshot of
                        // the restored world, even if its new NBT cannot be read.
                        self.session().settings = None;
                        self.reset_settings_state(app);
                    }
                    self.load_selected(app, selection == SelectionUpdate::Reread);
                }
            }
            Err(e) => {
                if e
                    == "Some world backups were created, but not all selected worlds were backed up"
                {
                    self.refresh_after_write(app);
                }
                if !m.get_confirm_kind().is_empty() {
                    m.set_confirm_error(crate::settings_view::translate(app, &e).into());
                }
                if m.get_mr_dialog() {
                    m.set_mr_error(crate::settings_view::translate(app, &e).into());
                }
                self.operation_failed(app, &e);
                error(app, &e);
            }
        }
    }
    fn renew_cancel(&self) {
        if let Some(s) = self.session().scope.as_mut() {
            if s.cancel.load(Ordering::Acquire) {
                s.cancel = Arc::default();
            }
        }
    }
    fn operation(
        &self,
        app: &AppWindow,
        s: Scope,
        stopped: bool,
        selection: SelectionUpdate,
        outcome: &'static str,
        f: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        self.operation_scoped(app, s, stopped, selection, outcome, |s, _| f(&s.root));
    }
    fn operation_scoped(
        &self,
        app: &AppWindow,
        s: Scope,
        stopped: bool,
        selection: SelectionUpdate,
        outcome: &'static str,
        f: impl FnOnce(&Scope, &CoreState) -> Result<(), String> + Send + 'static,
    ) {
        {
            let mut d = self.session();
            d.list_revision += 1;
            d.pack_revision += 1;
        }
        let m = app.global::<WorldsModel>();
        m.set_busy(true);
        m.set_packs_refreshing(false);
        m.set_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this.mutate_scoped(&s, stopped, f).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                this.finish(&app, &s, result, selection, outcome)
            });
        });
    }
    fn refresh_after_write(&self, app: &AppWindow) {
        if self.session().refreshing {
            self.session().refresh_again = true;
        } else {
            self.refresh(app);
        }
    }
    fn toggle_pack(&self, app: &AppWindow, name: String, enabled: bool) {
        let m = app.global::<WorldsModel>();
        if !self.world_page(app)
            || m.get_settings_loading()
            || !m
                .get_datapacks()
                .iter()
                .any(|p| p.name == name && p.enabled != enabled)
        {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        // Retire any pack listing started before admission. Keep the old rows,
        // draft and outer viewport while the real write and its readback run.
        self.session().pack_revision += 1;
        m.set_pack_toggle_name(name.as_str().into());
        m.set_pack_toggle_enabled(!enabled);
        m.set_busy(true);
        m.set_packs_refreshing(true);
        let this = self.clone();
        tokio::spawn(async move {
            let world = s.world.clone();
            #[cfg(test)]
            let pack_read = this.deps.pack_read_phase.clone();
            let result = this
                .mutate(&s, false, move |root| {
                    let write = worlds::toggle_datapack(root, &world, &name, enabled);
                    // Still under the same reservation, including on collision.
                    let packs = worlds::list_datapacks(root, &world);
                    #[cfg(test)]
                    pack_read(PackReadPhase::Snapshot);
                    Ok((write, packs))
                })
                .await;
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                let report = match result {
                    Ok((write, packs)) => {
                        let listed = packs.map(|packs| render_packs(&m, packs));
                        write.and(listed)
                    }
                    Err(e) => Err(e),
                };
                this.renew_cancel();
                m.set_packs_refreshing(false);
                m.set_busy(false);
                m.set_pack_toggle_name("".into());
                m.set_pack_toggle_enabled(false);
                match report {
                    Ok(()) => this.toast(&app, "Datapack updated", "success"),
                    Err(e) => this.toast(
                        &app,
                        &e.chars().take(280).collect::<String>(),
                        if e == "Operation cancelled" {
                            "info"
                        } else {
                            "error"
                        },
                    ),
                }
            });
        });
    }
    fn confirmation(&self, app: &AppWindow, kind: &str, name: &str, enabled: bool) {
        let backups = matches!(kind, "restore" | "rename-backup" | "delete-backup");
        let model = app.global::<WorldsModel>();
        if !self.available(app)
            || model.get_mr_dialog()
            || Self::backups_route(app) != backups
            || (backups && !Self::world_backups(app))
        {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let target_world = if kind == "restore" {
            app.global::<WorldsModel>().get_restore_target().to_string()
        } else {
            s.world.clone()
        };
        let valid = match kind {
            "delete-world" => app
                .global::<WorldsModel>()
                .get_worlds()
                .iter()
                .any(|w| w.name == name),
            "restore" | "rename-backup" | "delete-backup" => app
                .global::<WorldsModel>()
                .get_backups()
                .iter()
                .any(|b| b.name == name),
            "delete-pack" => app
                .global::<WorldsModel>()
                .get_datapacks()
                .iter()
                .any(|p| p.name == name && p.enabled == enabled),
            _ => false,
        };
        if !valid {
            return;
        }
        let m = app.global::<WorldsModel>();
        if matches!(kind, "restore" | "delete-world")
            && app.global::<ServerView>().get_status() != "stopped"
        {
            error(app, "Stop the server before backup, restore or deletion");
            return;
        }
        if kind == "restore" && !m.get_worlds().iter().any(|w| w.name == target_world) {
            error(app, "Choose an existing target world explicitly");
            return;
        }
        let mut confirmation = Confirmation {
            scope: s,
            kind: kind.into(),
            name: name.into(),
            enabled,
            target_world: target_world.clone(),
            archive_paths: None,
            archive_identity: self
                .session()
                .archive_inventory
                .get(name)
                .cloned()
                .filter(|_| backups),
        };
        if backups && confirmation.archive_identity.is_none() {
            error(app, ARCHIVE_RETRY);
            return;
        }
        if confirmation.archive_target().is_some() {
            let protected = protect_draft(&m);
            m.set_busy(true);
            let this = self.clone();
            tokio::spawn(async move {
                let result = this.capture_archive_paths(&confirmation).await;
                let weak = this.weak.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let s = &confirmation.scope;
                    if !this.accepted(&app, s, true) {
                        return;
                    }
                    let m = app.global::<WorldsModel>();
                    m.set_busy(false);
                    if s.cancel.load(Ordering::Acquire) {
                        this.renew_cancel();
                        return;
                    }
                    if !this.active(&app)
                        || Self::backups_route(&app) != backups
                        || !m.get_confirm_kind().is_empty()
                    {
                        return;
                    }
                    match result {
                        Ok(paths)
                            if paths.affects_selected() && (protected || protect_draft(&m)) =>
                        {
                            this.toast(&app, DRAFT_GUARD, "info");
                        }
                        Ok(paths) if this.matches_loaded_directory(&paths) => {
                            confirmation.archive_paths = Some(Arc::new(paths));
                            this.show_confirmation(&app, confirmation);
                        }
                        Ok(_) => error(&app, ARCHIVE_RETRY),
                        Err(e) => error(&app, &e),
                    }
                });
            });
            return;
        }
        self.show_confirmation(app, confirmation);
    }
    fn matches_loaded_directory(&self, paths: &worlds::WorldPathSnapshot) -> bool {
        self.session()
            .settings
            .as_ref()
            .is_none_or(|loaded| paths.selected.as_ref() == Some(&loaded.directory))
    }
    fn show_confirmation(&self, app: &AppWindow, confirmation: Confirmation) {
        let m = app.global::<WorldsModel>();
        let Confirmation {
            kind,
            name,
            enabled,
            target_world,
            ..
        } = &confirmation;
        m.set_confirm_target(if kind == "restore" {
            format!("{name} → {target_world} [{}]", confirmation.scope.id).into()
        } else if kind == "delete-pack" {
            format!(
                "{name} · {} · {target_world}",
                crate::settings_view::translate(app, if *enabled { "Enabled" } else { "Disabled" })
            )
            .into()
        } else if kind == "delete-backup" {
            format!("{name} [{}]", confirmation.scope.id).into()
        } else {
            name.as_str().into()
        });
        m.set_rename_name(name.as_str().into());
        m.set_confirm_error("".into());
        let kind = kind.as_str().into();
        self.session().confirm = Some(confirmation);
        m.set_confirm_kind(kind);
    }
    async fn capture_archive_paths(
        &self,
        c: &Confirmation,
    ) -> Result<worlds::WorldPathSnapshot, String> {
        let target = c
            .archive_target()
            .ok_or("Unknown archive operation")?
            .to_owned();
        let selected = c.scope.world.clone();
        let deps = self.deps.clone();
        let s = c.scope.clone();
        let core = self.core.clone();
        let archive = c.archive_identity.clone().map(|id| (c.name.clone(), id));
        self.read(&c.scope, move |root| {
            s.check_write_scope(&core)?;
            if let Some((name, id)) = archive {
                if worlds::archive_identity(root, &name).ok().as_ref() != Some(&id) {
                    return Err(ARCHIVE_RETRY.into());
                }
            }
            let targets =
                worlds::WorldTargets::resolve(root, &target).map_err(archive_identity_error)?;
            deps.archive_paths(&targets, &selected)
        })
        .await
    }
    fn confirm_archive(&self, app: &AppWindow, c: Confirmation, outcome: &'static str) {
        let m = app.global::<WorldsModel>();
        let protected = protect_draft(&m);
        self.session().archive_read = Some(None);
        m.set_busy(true);
        m.set_error("".into());
        m.set_confirm_error("".into());
        let this = self.clone();
        let s = c.scope.clone();
        tokio::spawn(async move {
            let result = this.apply_archive(&c, protected).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let selection = result.as_ref().copied().unwrap_or(SelectionUpdate::Keep);
                let deferred = {
                    let mut d = this.session();
                    if result.is_ok() {
                        d.list_revision += 1;
                        d.pack_revision += 1;
                    }
                    if selection != SelectionUpdate::Keep {
                        d.settings_revision += 1;
                    }
                    d.archive_read.take().flatten()
                };
                if let Some(read) = deferred.filter(|_| selection == SelectionUpdate::Keep) {
                    this.publish_settings(&app, read);
                }
                if result.as_ref().is_err_and(|e| e == DRAFT_GUARD) {
                    // A draft guard is guidance in the warning, not a lasting
                    // world error after Cancel or Discard.
                    this.renew_cancel();
                    let m = app.global::<WorldsModel>();
                    m.set_busy(false);
                    m.set_confirm_error(crate::settings_view::translate(&app, DRAFT_GUARD).into());
                    this.toast(&app, DRAFT_GUARD, "info");
                    return;
                }
                this.finish(&app, &s, result.map(|_| ()), selection, outcome);
            });
        });
    }
    async fn apply_archive(
        &self,
        c: &Confirmation,
        protected: bool,
    ) -> Result<SelectionUpdate, String> {
        let expected = c.archive_paths.as_ref().ok_or(ARCHIVE_RETRY)?;
        if &self.capture_archive_paths(c).await? != expected.as_ref()
            || !self.matches_loaded_directory(expected)
        {
            return Err(ARCHIVE_RETRY.into());
        }
        let affected = expected.affects_selected();
        if affected && protected {
            return Err(DRAFT_GUARD.into());
        }
        let deps = self.deps.clone();
        let expected = expected.clone();
        let job = c.clone();
        self.mutate_scoped(&c.scope, true, move |s, core| {
            let guard = |targets: &worlds::WorldTargets| {
                s.check_write_scope(core)?;
                if let Some(id) = &job.archive_identity {
                    if worlds::archive_identity(&s.root, &job.name).ok().as_ref() != Some(id) {
                        return Err(ARCHIVE_RETRY.into());
                    }
                }
                if deps.archive_paths(targets, &s.world)? != *expected {
                    return Err(ARCHIVE_RETRY.into());
                }
                s.check_write_scope(core)
            };
            if job.kind == "restore" {
                worlds::restore_guarded(&s.root, &job.name, &job.target_world, guard)?;
                Ok(if affected {
                    SelectionUpdate::Reread
                } else {
                    SelectionUpdate::Keep
                })
            } else {
                worlds::delete_guarded(&s.root, &job.name, guard)?;
                Ok(if affected {
                    SelectionUpdate::Clear
                } else {
                    SelectionUpdate::Keep
                })
            }
        })
        .await
    }
    fn confirm(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        if m.get_busy()
            || !self.active(app)
            || crate::backups_view::blocked(app)
            || app.global::<ServerView>().get_action_open()
        {
            return;
        }
        if m.get_confirm_kind() == "retention" {
            let draft = self.session().auto_confirm.take();
            m.set_confirm_kind("".into());
            if let Some(draft) =
                draft.filter(|d| Self::world_backups(app) && self.accepted(app, &d.scope, false))
            {
                self.apply_auto(app, draft);
            }
            return;
        }
        let Some(c) = self.session().confirm.clone() else {
            return;
        };
        if !self.accepted(app, &c.scope, true)
            || Self::backups_route(app)
                != matches!(
                    c.kind.as_str(),
                    "restore" | "rename-backup" | "delete-backup"
                )
            || (Self::backups_route(app) && !Self::world_backups(app))
        {
            return;
        }
        let rename = m.get_rename_name().to_string();
        if m.get_confirm_kind() != c.kind {
            return;
        }
        let outcome = match c.kind.as_str() {
            "restore" => "Backup restored",
            "rename-backup" => "Backup renamed",
            "delete-backup" => "Backup deleted",
            "delete-world" => "World deleted",
            "delete-pack" => "Datapack deleted",
            _ => return,
        };
        if c.archive_target().is_some() {
            self.confirm_archive(app, c, outcome);
            return;
        }
        let s = c.scope.clone();
        self.operation(app, s, false, SelectionUpdate::Keep, outcome, move |root| {
            if let Some(id) = &c.archive_identity {
                if worlds::archive_identity(root, &c.name).ok().as_ref() != Some(id) {
                    return Err(ARCHIVE_RETRY.into());
                }
            }
            match c.kind.as_str() {
                "delete-backup" => worlds::delete_backup(root, &c.name),
                "rename-backup" => worlds::rename_backup(root, &c.name, &rename).map(|_| ()),
                "delete-pack" => {
                    worlds::delete_datapack_variant(root, &c.target_world, &c.name, c.enabled)
                }
                _ => Err("Unknown confirmation".into()),
            }
        });
    }
    fn open_backups(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        if !self.available(app)
            || !Self::backups_route(app)
            || m.get_mr_dialog()
            || m.get_auto_loading()
            || m.get_auto_ready()
        {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let page = {
            let mut d = self.session();
            d.backup_page += 1;
            d.backup_page
        };
        m.set_auto_ready(false);
        m.set_auto_loading(true);
        m.set_auto_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read_at_root(&s, |s| {
                    let (directory, meta, scope) = worlds::load_auto_policy(&s.root)?;
                    validate_meta(s, &meta)?;
                    Ok((
                        directory,
                        meta.auto_backup_days,
                        meta.auto_backup_keep,
                        scope,
                    ))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, false) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                if !Self::backups_route(&app) || this.session().backup_page != page {
                    return;
                }
                m.set_auto_loading(false);
                match result {
                    Ok((directory, days, keep, scope)) => {
                        this.session().auto_baseline = Some((directory, keep));
                        m.set_auto_days(days.to_string().into());
                        m.set_auto_keep(keep.to_string().into());
                        m.set_auto_selected(matches!(scope, worlds::BackupScope::Selected(_)));
                        this.session().auto_selected = match scope {
                            worlds::BackupScope::All => BTreeSet::new(),
                            worlds::BackupScope::Selected(names) => names,
                        };
                        this.render_auto_worlds(&app);
                        m.set_auto_ready(true);
                    }
                    Err(e) => m.set_auto_error(crate::settings_view::translate(&app, &e).into()),
                }
            });
        });
    }
    fn render_auto_worlds(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        let selected = &self.session().auto_selected;
        let present: BTreeSet<_> = m.get_worlds().iter().map(|w| w.name.to_string()).collect();
        let rows = present
            .union(selected)
            .map(|name| BackupWorldChoice {
                name: name.as_str().into(),
                selected: selected.contains(name),
                present: present.contains(name),
            })
            .collect::<Vec<_>>();
        if let Some(model) = reconcile(m.get_auto_worlds(), rows, |r| r.name.clone()) {
            m.set_auto_worlds(model);
        }
    }
    fn select_auto_world(&self, app: &AppWindow, name: &str, selected: bool) {
        let m = app.global::<WorldsModel>();
        if !self.available(app)
            || !Self::world_backups(app)
            || !m.get_auto_ready()
            || !m.get_auto_selected()
        {
            return;
        }
        if selected {
            if m.get_worlds().iter().any(|w| w.name == name) {
                self.session().auto_selected.insert(name.into());
            }
        } else {
            self.session().auto_selected.remove(name);
        }
        self.render_auto_worlds(app);
    }
    fn render_manual_worlds(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        let mut d = self.session();
        let present: BTreeSet<_> = m.get_worlds().iter().map(|w| w.name.to_string()).collect();
        d.manual_selected.retain(|name| present.contains(name));
        let choices = present
            .into_iter()
            .map(|name| BackupWorldChoice {
                selected: d.manual_selected.contains(&name),
                name: name.into(),
                present: true,
            })
            .collect::<Vec<_>>();
        let count = d.manual_selected.len().min(i32::MAX as usize) as i32;
        drop(d);
        m.set_manual_count(count);
        if let Some(model) = reconcile(m.get_manual_worlds(), choices, |r| r.name.clone()) {
            m.set_manual_worlds(model);
        }
    }
    fn select_manual_world(&self, app: &AppWindow, name: &str, selected: bool) {
        if self.available(app)
            && Self::world_backups(app)
            && app
                .global::<WorldsModel>()
                .get_worlds()
                .iter()
                .any(|w| w.name == name)
        {
            if selected {
                self.session().manual_selected.insert(name.into());
            } else {
                self.session().manual_selected.remove(name);
            }
            self.render_manual_worlds(app);
        }
    }
    fn create_manual(&self, app: &AppWindow) {
        if !self.available(app)
            || !Self::world_backups(app)
            || app.global::<ServerView>().get_status() != "stopped"
        {
            return;
        }
        let Some(s) = self.scope() else { return };
        let selected = self.session().manual_selected.clone();
        let policy = crate::services::notify::Policy {
            settings: self.core.committed.clone(),
            dispatcher: self.core.notifications.clone(),
        };
        if selected.is_empty() {
            return;
        }
        self.operation(
            app,
            s,
            true,
            SelectionUpdate::Keep,
            "Backup created",
            move |root| worlds::backup_selected(root, &selected, &policy),
        );
    }
    fn save_auto(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        if !Self::world_backups(app)
            || !m.get_auto_ready()
            || m.get_auto_loading()
            || m.get_saving_auto()
        {
            return;
        }
        let values = worlds::parse_days(m.get_auto_days().as_str())
            .and_then(|d| worlds::parse_days(m.get_auto_keep().as_str()).map(|k| (d, k)));
        let (days, keep) = match values {
            Ok(v) => v,
            Err(e) => {
                m.set_auto_error(crate::settings_view::translate(app, &e).into());
                return;
            }
        };
        let Some(s) = self.scope() else {
            return;
        };
        let selection = if m.get_auto_selected() {
            worlds::BackupScope::Selected(self.session().auto_selected.clone())
        } else {
            worlds::BackupScope::All
        };
        let Some((directory, baseline)) = self.session().auto_baseline.clone() else {
            return;
        };
        let draft = AutoDraft {
            scope: s,
            directory,
            baseline,
            days,
            keep,
            selection,
        };
        if keep > 0 && (baseline <= 0 || keep < baseline) {
            m.set_confirm_target(
                format!(
                    "{} [{}]",
                    app.global::<ServerView>().get_name(),
                    draft.scope.id
                )
                .into(),
            );
            m.set_confirm_age(keep.to_string().into());
            m.set_confirm_error("".into());
            self.session().auto_confirm = Some(draft);
            m.set_confirm_kind("retention".into());
        } else {
            self.apply_auto(app, draft);
        }
    }
    fn apply_auto(&self, app: &AppWindow, draft: AutoDraft) {
        let AutoDraft {
            scope: s,
            directory,
            baseline,
            days,
            keep,
            selection,
        } = draft;
        let m = app.global::<WorldsModel>();
        m.set_saving_auto(true);
        m.set_busy(true);
        m.set_auto_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let expected = directory.clone();
            let result = this
                .mutate(&s, true, move |root| {
                    worlds::save_auto_checked(root, &expected, baseline, days, keep, selection)
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, false) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                m.set_saving_auto(false);
                m.set_busy(false);
                this.renew_cancel();
                match result {
                    Ok(()) => {
                        this.session().auto_baseline = Some((directory, keep));
                        m.set_auto_days(days.to_string().into());
                        m.set_auto_keep(keep.to_string().into());
                        this.toast(&app, "Backup schedule saved", "success");
                    }
                    Err(e) => {
                        if e == worlds::AUTO_TARGET_CHANGED
                            || e == "Backup schedule changed; refresh and try again"
                        {
                            this.session().auto_baseline = None;
                            m.set_auto_ready(false);
                        }
                        m.set_auto_error(crate::settings_view::translate(&app, &e).into());
                        this.operation_failed(&app, &e);
                    }
                }
            });
        });
    }
    fn pick(&self, app: &AppWindow, folder: bool) {
        if !self.world_page(app) {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        app.global::<WorldsModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let picked = tokio::select! {result=(this.deps.pick)(folder)=>result,_=cancelled(s.cancel.clone())=>None};
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                app.global::<WorldsModel>().set_picking(false);
                if s.cancel.load(Ordering::Acquire) {
                    this.renew_cancel();
                    return;
                }
                if let Some(path) = picked {
                    let world = s.world.clone();
                    this.operation(
                        &app,
                        s,
                        false,
                        SelectionUpdate::Keep,
                        "Datapack installed",
                        move |root| worlds::install_datapack(root, &world, &path).map(|_| ()),
                    );
                }
            });
        });
    }
    fn toast(&self, app: &AppWindow, message: &str, kind: &str) {
        if self.active(app) {
            app.global::<crate::ToastsModel>().invoke_push(
                crate::settings_view::translate(app, message).into(),
                kind.into(),
            );
        }
    }
    fn operation_failed(&self, app: &AppWindow, e: &str) {
        if e == "Operation cancelled" {
            self.toast(app, e, "info");
        } else {
            self.toast(app, "World operation failed", "error");
        }
    }
}
fn protect_draft(m: &WorldsModel<'_>) -> bool {
    m.get_settings_dirty() || m.get_settings_saving()
}
fn archive_identity_error(e: String) -> String {
    format!(
        "Cannot verify world paths; cancel, refresh Worlds and request the operation again: {e}"
    )
}
fn validate_scope(s: &Scope) -> Result<(), String> {
    validate_root(s)?;
    validate_meta(s, &manager::find_server(&s.settings, &s.id)?)
}
fn validate_root(s: &Scope) -> Result<(), String> {
    files::resolve(&s.root, "server.json")?;
    if std::fs::symlink_metadata(&s.root)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Symlink server directories are not supported in Worlds".into());
    }
    let root = s.root.canonicalize().map_err(|e| e.to_string())?;
    let parent = s
        .settings
        .servers_dir()
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if root.parent() != Some(parent.as_path()) {
        return Err("Invalid server directory".into());
    }
    Ok(())
}
fn validate_meta(s: &Scope, meta: &manager::ServerMeta) -> Result<(), String> {
    if meta.id != s.id {
        return Err("Server metadata ID does not match requested server".into());
    }
    if meta.is_proxy {
        return Err("Worlds are not supported for proxy servers".into());
    }
    Ok(())
}
async fn cancelled(flag: Arc<AtomicBool>) {
    while !flag.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}
fn error(app: &AppWindow, message: &str) {
    app.global::<WorldsModel>()
        .set_error(crate::settings_view::translate(app, message).into());
}
pub(crate) fn allow_discard_navigation(app: &AppWindow) -> bool {
    let m = app.global::<WorldsModel>();
    if !protect_draft(&m) {
        return true;
    }
    app.global::<crate::ToastsModel>().invoke_push(
        crate::settings_view::translate(app, DRAFT_GUARD).into(),
        "info".into(),
    );
    false
}

// Keep the delegate/model alive for unchanged identities. Insertion/removal
// preserves the other delegates in Slint; a genuinely reordered row moves.
fn render_packs(m: &WorldsModel<'_>, packs: Vec<worlds::DatapackInfo>) {
    let model = m.get_datapacks();
    let rows = packs
        .into_iter()
        .map(|p| DatapackItem {
            name: p.name.into(),
            enabled: p.enabled,
            kind: p.kind.into(),
        })
        .collect::<Vec<_>>();
    let mut ambiguous = BTreeSet::new();
    // Match a unique name across an enabled flip without remounting it. If
    // either snapshot contains both real variants, match exact identities only.
    for snapshot in [model.iter().collect::<Vec<_>>(), rows.clone()] {
        let mut seen = BTreeSet::new();
        for row in snapshot {
            if !seen.insert(row.name.clone()) {
                ambiguous.insert(row.name);
            }
        }
    }
    if let Some(model) = reconcile(model, rows, |r| {
        (
            r.name.clone(),
            ambiguous.contains(&r.name).then_some(r.enabled),
        )
    }) {
        m.set_datapacks(model);
    }
}

fn reconcile<T: Clone + PartialEq + 'static, K: Ord>(
    model: ModelRc<T>,
    rows: Vec<T>,
    key: impl Fn(&T) -> K,
) -> Option<ModelRc<T>> {
    let Some(v) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return Some(ModelRc::new(VecModel::from(rows)));
    };
    let desired: BTreeSet<_> = rows.iter().map(&key).collect();
    let mut present: BTreeSet<_> = v.iter().map(|r| key(&r)).collect();
    for (i, row) in rows.into_iter().enumerate() {
        while v.row_data(i).is_some_and(|r| !desired.contains(&key(&r))) {
            if let Some(old) = v.row_data(i) {
                present.remove(&key(&old));
            }
            v.remove(i);
        }
        match v.row_data(i) {
            Some(old) if key(&old) == key(&row) => {
                if old != row {
                    v.set_row_data(i, row);
                }
            }
            _ => {
                if present.contains(&key(&row)) {
                    if let Some(index) = (i + 1..v.row_count())
                        .find(|j| v.row_data(*j).is_some_and(|r| key(&r) == key(&row)))
                    {
                        v.remove(index);
                    }
                } else {
                    present.insert(key(&row));
                }
                v.insert(i, row);
            }
        }
    }
    while v.row_count() > desired.len() {
        v.remove(v.row_count() - 1);
    }
    None
}
pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: WorldsDependencies,
) -> (WorldsController, slint::Timer) {
    let c = WorldsController {
        weak: app.as_weak(),
        core,
        deps,
        data: Arc::default(),
    };
    let m = app.global::<WorldsModel>();
    macro_rules! bind {
        ($method:ident,$body:expr) => {{
            let c = c.clone();
            m.$method(move || {
                if let Some(a) = c.weak.upgrade() {
                    ($body)(&c, &a);
                }
            });
        }};
    }
    m.on_open({
        let c = c.clone();
        move |id| {
            if let Some(a) = c.weak.upgrade() {
                c.open(&a, id.as_str());
            }
        }
    });
    bind!(on_close, |c: &WorldsController, a: &AppWindow| c.close(a));
    bind!(on_enter_route, |c: &WorldsController, a: &AppWindow| c
        .enter(a));
    bind!(on_leave_route, |c: &WorldsController, a: &AppWindow| c
        .leave_tab(a));
    bind!(on_refresh, |c: &WorldsController, a: &AppWindow| c
        .refresh(a));
    m.on_select_world({
        let c = c.clone();
        move |world| {
            if let Some(a) = c.weak.upgrade() {
                c.select(&a, world.as_str());
            }
        }
    });
    m.on_backup({
        let c = c.clone();
        move |world| {
            if let Some(a) = c.weak.upgrade() {
                if c.world_page(&a)
                    && a.global::<WorldsModel>()
                        .get_worlds()
                        .iter()
                        .any(|w| w.name == world)
                {
                    if let Some(s) = c.scope() {
                        let world = world.to_string();
                        let policy = crate::services::notify::Policy {
                            settings: c.core.committed.clone(),
                            dispatcher: c.core.notifications.clone(),
                        };
                        c.operation(
                            &a,
                            s,
                            true,
                            SelectionUpdate::Keep,
                            "Backup created",
                            move |root| worlds::backup_notified(root, &world, &policy).map(|_| ()),
                        );
                    }
                }
            }
        }
    });
    for (kind, bind_callback) in [
        ("delete-world", 0),
        ("rename-backup", 1),
        ("restore", 2),
        ("delete-backup", 3),
    ] {
        let c = c.clone();
        let callback = move |name: slint::SharedString| {
            if let Some(a) = c.weak.upgrade() {
                c.confirmation(&a, kind, name.as_str(), false);
            }
        };
        match bind_callback {
            0 => m.on_delete_world(callback),
            1 => m.on_rename_backup(callback),
            2 => m.on_restore_backup(callback),
            _ => m.on_delete_backup(callback),
        }
    }
    bind!(on_open_backups, |c: &WorldsController, a: &AppWindow| c
        .open_backups(a));
    m.on_select_auto_world({
        let c = c.clone();
        move |name, on| {
            if let Some(a) = c.weak.upgrade() {
                c.select_auto_world(&a, &name, on);
            }
        }
    });
    m.on_select_manual_world({
        let c = c.clone();
        move |name, on| {
            if let Some(a) = c.weak.upgrade() {
                c.select_manual_world(&a, &name, on);
            }
        }
    });
    bind!(on_create_manual, |c: &WorldsController, a: &AppWindow| c
        .create_manual(a));
    bind!(on_save_auto, |c: &WorldsController, a: &AppWindow| c
        .save_auto(a));
    bind!(on_confirm, |c: &WorldsController, a: &AppWindow| c
        .confirm(a));
    bind!(on_cancel, |c: &WorldsController, a: &AppWindow| {
        if !a.global::<WorldsModel>().get_busy() {
            c.session().confirm = None;
            c.session().auto_confirm = None;
            a.global::<WorldsModel>().set_confirm_kind("".into());
            a.global::<WorldsModel>().set_confirm_error("".into());
        }
    });
    bind!(on_cancel_work, |c: &WorldsController, a: &AppWindow| {
        let m = a.global::<WorldsModel>();
        if m.get_busy() || m.get_installing() || m.get_picking() {
            if let Some(s) = c.scope() {
                s.cancel.store(true, Ordering::Release);
            }
        } else if m.get_mr_dialog() {
            c.retire_search(a);
        }
    });
    m.on_pick_install({
        let c = c.clone();
        move |folder| {
            if let Some(a) = c.weak.upgrade() {
                c.pick(&a, folder);
            }
        }
    });
    bind!(on_download, |c: &WorldsController, a: &AppWindow| c
        .download(a, None));
    m.on_toggle_pack({
        let c = c.clone();
        move |name, enabled| {
            if let Some(a) = c.weak.upgrade() {
                c.toggle_pack(&a, name.into(), enabled);
            }
        }
    });
    m.on_delete_pack({
        let c = c.clone();
        move |name, enabled| {
            if let Some(a) = c.weak.upgrade() {
                c.confirmation(&a, "delete-pack", name.as_str(), enabled);
            }
        }
    });
    search::bind(&c, app);
    settings::bind(&c, app);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(10), {
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                let m = a.global::<WorldsModel>();
                if c.active(&a) && a.window().is_visible() && m.get_ready() && !m.get_mr_dialog() {
                    c.refresh(&a);
                }
            }
        }
    });
    (c, timer)
}
#[cfg(test)]
pub(crate) mod tests;
