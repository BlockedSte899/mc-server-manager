//! Production Worlds controller: immutable confirmation targets, directory and
//! world epochs, cancellable picker/network work, service-level admission.
use crate::services::api::modrinth::{ModrinthProject, ModrinthVersion};
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::{files, manager, process, world_config, worlds},
        settings::Settings,
    },
    AppWindow, BackupItem, DatapackItem, DatapackProject, GameruleItem, Nav, ServerView, WorldItem,
    WorldsModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
type Fetch = Arc<dyn Fn(String, u64) -> Job<Result<tempfile::NamedTempFile, String>> + Send + Sync>;
type Catalog<T> = Arc<dyn Fn(String, String) -> Job<Result<Vec<T>, String>> + Send + Sync>;
#[derive(Clone)]
pub(crate) struct WorldsDependencies {
    pub pick: Arc<dyn Fn(bool) -> Job<Option<String>> + Send + Sync>,
    pub search: Catalog<ModrinthProject>,
    pub versions: Catalog<ModrinthVersion>,
    pub fetch: Fetch,
    pub before_work: Arc<dyn Fn() + Send + Sync>,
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
            before_work: Arc::new(|| {}),
        }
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
}
#[derive(Clone)]
struct Confirmation {
    scope: Scope,
    kind: String,
    name: String,
    enabled: bool,
    target_world: String,
}
#[derive(Default)]
struct Session {
    generation: u64,
    world_epoch: u64,
    scope: Option<Scope>,
    confirm: Option<Confirmation>,
    refreshing: bool,
    search: u64,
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
        if self.core.quitting.load(Ordering::Acquire) {
            return false;
        }
        let m = app.global::<WorldsModel>();
        m.get_ready()
            && !m.get_busy()
            && !m.get_loading()
            && !m.get_picking()
            && !m.get_installing()
            && !m.get_saving_auto()
            && m.get_confirm_kind().is_empty()
            && self.scope().is_some_and(|s| self.accepted(app, &s, false))
    }
    fn close(&self, app: &AppWindow) {
        {
            let mut d = self.session();
            if let Some(s) = &d.scope {
                s.cancel.store(true, Ordering::Release);
            }
            d.generation += 1;
            d.world_epoch += 1;
            d.search += 1;
            d.scope = None;
            d.confirm = None;
            d.refreshing = false;
        }
        let m = app.global::<WorldsModel>();
        m.set_server_id("".into());
        m.set_ready(false);
        m.set_loading(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_installing(false);
        m.set_error("".into());
        m.set_worlds(ModelRc::default());
        m.set_backups(ModelRc::default());
        m.set_backup_count(0);
        m.set_backup_dialog(false);
        m.set_auto_loading(false);
        m.set_saving_auto(false);
        m.set_auto_error("".into());
        m.set_confirm_kind("".into());
        m.set_confirm_target("".into());
        m.set_confirm_error("".into());
        m.set_mr_dialog(false);
        m.set_mr_searching(false);
        m.set_mr_results(ModelRc::default());
        m.set_mr_error("".into());
        m.set_download_url("".into());
        self.clear_selected(app);
    }
    fn clear_selected(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        m.set_selected_world("".into());
        m.set_datapacks(ModelRc::default());
        m.set_settings_loading(false);
        m.set_settings_error("".into());
        m.set_seed("unknown".into());
        m.set_difficulty("unknown".into());
        m.set_hardcore(false);
        m.set_allow_cheats(false);
        m.set_gamerules(ModelRc::default());
    }
    fn open(&self, app: &AppWindow, id: &str) {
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
        };
        self.session().scope = Some(s.clone());
        let m = app.global::<WorldsModel>();
        m.set_server_id(id.into());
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
                        worlds::list_backups_checked(root)?,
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
        self.check_epoch(s).await?;
        let s = s.clone();
        let barrier = self.deps.before_work.clone();
        tokio::task::spawn_blocking(move || {
            barrier();
            validate_scope(&s)?;
            f(&s.root)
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
        let settings = self.core.settings.lock().await;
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
        .await?;
        drop(settings);
        let s = s.clone();
        let barrier = self.deps.before_work.clone();
        tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            barrier();
            if s.cancel.load(Ordering::Acquire) {
                return Err("Operation cancelled".into());
            }
            validate_scope(&s)?;
            f(&s.root)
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
                modified: w.modified.into(),
                has_backup: w.backup,
                selected: selected == w.name,
            })
            .collect();
        let model = m.get_worlds();
        if let Some(v) = model.as_any().downcast_ref::<VecModel<WorldItem>>() {
            if v.row_count() == rows.len() && v.iter().zip(&rows).all(|(a, b)| a.name == b.name) {
                for (i, row) in rows.into_iter().enumerate() {
                    v.set_row_data(i, row);
                }
                return;
            }
        }
        m.set_worlds(ModelRc::new(VecModel::from(rows)));
    }
    fn render_backups(&self, app: &AppWindow, names: Vec<String>) {
        let m = app.global::<WorldsModel>();
        m.set_backup_count(names.len().min(i32::MAX as usize) as i32);
        m.set_backups(ModelRc::new(VecModel::from(
            names
                .into_iter()
                .map(|name| BackupItem { name: name.into() })
                .collect::<Vec<_>>(),
        )));
    }
    fn refresh(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        if !m.get_ready() {
            if !m.get_loading()
                && !m.get_busy()
                && !m.get_picking()
                && !m.get_installing()
                && m.get_confirm_kind().is_empty()
                && !m.get_backup_dialog()
                && !m.get_mr_dialog()
            {
                let id = app.global::<ServerView>().get_server_id();
                if !id.is_empty() {
                    self.close(app);
                    self.open(app, id.as_str());
                }
            }
            return;
        }
        if !self.available(app) || self.session().refreshing {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        self.session().refreshing = true;
        app.global::<WorldsModel>().set_loading(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, |root| {
                    let level = worlds::configured_level(root)?;
                    Ok((
                        worlds::list_checked(root, Some(&level))?,
                        worlds::list_backups_checked(root)?,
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
                    Ok((items, backups)) => {
                        m.set_error("".into());
                        if !items.iter().any(|w| m.get_selected_world() == w.name) {
                            this.clear_selected(&app);
                            if let Some(s) = this.session().scope.as_mut() {
                                s.world.clear();
                            }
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
        if !self.available(app)
            || app.global::<WorldsModel>().get_backup_dialog()
            || app.global::<WorldsModel>().get_mr_dialog()
        {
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
        self.clear_selected(app);
        {
            let mut d = self.session();
            d.world_epoch += 1;
            let epoch = d.world_epoch;
            d.search += 1;
            if let Some(s) = d.scope.as_mut() {
                s.cancel.store(true, Ordering::Release);
                s.cancel = Arc::default();
                s.world_epoch = epoch;
                s.world = if same { String::new() } else { world.into() };
            }
        }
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
                    row.selected = !same && row.name == world;
                    v.set_row_data(i, row);
                }
            }
        }
        if !same {
            self.load_selected(app);
        }
    }
    fn load_selected(&self, app: &AppWindow) {
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        m.set_settings_loading(true);
        m.set_settings_error("".into());
        m.set_gamerules(ModelRc::default());
        m.set_datapacks(ModelRc::default());
        let this = self.clone();
        let world = s.world.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, move |root| {
                    Ok((
                        world_config::read_settings(root, &world),
                        worlds::list_datapacks(root, &world),
                    ))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                m.set_settings_loading(false);
                match result {
                    Ok((settings, packs)) => {
                        match settings {
                            Ok(settings) => {
                                m.set_seed(
                                    settings
                                        .seed
                                        .map(|n| n.to_string())
                                        .unwrap_or_else(|| "unknown".into())
                                        .into(),
                                );
                                m.set_difficulty(settings.difficulty.into());
                                m.set_hardcore(settings.hardcore);
                                m.set_allow_cheats(settings.allow_cheats);
                                m.set_gamerules(ModelRc::new(VecModel::from(
                                    settings
                                        .gamerules
                                        .into_iter()
                                        .map(|r| GameruleItem {
                                            name: r.name.into(),
                                            value: r.value.into(),
                                        })
                                        .collect::<Vec<_>>(),
                                )));
                            }
                            Err(e) => m.set_settings_error(
                                crate::settings_view::translate(&app, &e).into(),
                            ),
                        }
                        match packs {
                            Ok(packs) => m.set_datapacks(ModelRc::new(VecModel::from(
                                packs
                                    .into_iter()
                                    .map(|p| DatapackItem {
                                        name: p.name.into(),
                                        enabled: p.enabled,
                                        kind: p.kind.into(),
                                    })
                                    .collect::<Vec<_>>(),
                            ))),
                            Err(e) => error(&app, &e),
                        }
                    }
                    Err(e) => {
                        m.set_settings_error(crate::settings_view::translate(&app, &e).into())
                    }
                }
            });
        });
    }
    fn finish(&self, app: &AppWindow, s: &Scope, result: Result<(), String>, clear_world: bool) {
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
                if clear_world {
                    self.clear_selected(app);
                    if let Some(s) = self.session().scope.as_mut() {
                        s.world.clear();
                    }
                }
                self.refresh(app);
                if self.accepted(app, s, true) && !clear_world {
                    self.load_selected(app);
                }
            }
            Err(e) => {
                if !m.get_confirm_kind().is_empty() {
                    m.set_confirm_error(e.clone().into());
                }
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
        clear_world: bool,
        f: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        let m = app.global::<WorldsModel>();
        m.set_busy(true);
        m.set_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this.mutate(&s, stopped, f).await;
            let weak = this.weak.clone();
            let _ =
                weak.upgrade_in_event_loop(move |app| this.finish(&app, &s, result, clear_world));
        });
    }
    fn confirmation(&self, app: &AppWindow, kind: &str, name: &str, enabled: bool) {
        if !self.available(app) {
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
        self.session().confirm = Some(Confirmation {
            scope: s,
            kind: kind.into(),
            name: name.into(),
            enabled,
            target_world: target_world.clone(),
        });
        m.set_confirm_kind(kind.into());
        m.set_confirm_target(if kind == "restore" {
            format!("{name} → {target_world}").into()
        } else if kind == "delete-pack" {
            format!(
                "{name} · {} · {target_world}",
                crate::settings_view::translate(app, if enabled { "Enabled" } else { "Disabled" })
            )
            .into()
        } else {
            name.into()
        });
        m.set_rename_name(name.into());
        m.set_confirm_error("".into());
    }
    fn confirm(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        if m.get_busy() {
            return;
        }
        let Some(c) = self.session().confirm.clone() else {
            return;
        };
        if !self.accepted(app, &c.scope, false) {
            return;
        }
        let rename = m.get_rename_name().to_string();
        let clear = c.kind == "delete-world";
        let stopped = matches!(c.kind.as_str(), "restore" | "delete-world");
        let s = c.scope.clone();
        self.operation(app, s, stopped, clear, move |root| match c.kind.as_str() {
            "delete-world" => worlds::delete(root, &c.name),
            "delete-backup" => worlds::delete_backup(root, &c.name),
            "rename-backup" => worlds::rename_backup(root, &c.name, &rename).map(|_| ()),
            "restore" => worlds::restore_to(root, &c.name, &c.target_world),
            "delete-pack" => {
                worlds::delete_datapack_variant(root, &c.target_world, &c.name, c.enabled)
            }
            _ => Err("Unknown confirmation".into()),
        });
    }
    fn open_backups(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let Some(s) = self.scope() else {
            return;
        };
        let m = app.global::<WorldsModel>();
        m.set_backup_dialog(true);
        m.set_restore_target(m.get_selected_world());
        m.set_auto_loading(true);
        m.set_auto_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&s, |root| {
                    let meta = manager::load_meta(root).ok_or("Cannot read server metadata")?;
                    Ok((
                        meta.auto_backup_days,
                        meta.auto_backup_keep,
                        worlds::list_backups_checked(root)?,
                    ))
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, false) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                if !m.get_backup_dialog() {
                    return;
                }
                m.set_auto_loading(false);
                match result {
                    Ok((days, keep, backups)) => {
                        m.set_auto_days(days.to_string().into());
                        m.set_auto_keep(keep.to_string().into());
                        this.render_backups(&app, backups);
                    }
                    Err(e) => m.set_auto_error(crate::settings_view::translate(&app, &e).into()),
                }
            });
        });
    }
    fn save_auto(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        if m.get_auto_loading() || m.get_saving_auto() {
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
        m.set_saving_auto(true);
        m.set_busy(true);
        m.set_auto_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .mutate(&s, false, move |root| worlds::save_auto(root, days, keep))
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
                        m.set_auto_days(days.to_string().into());
                        m.set_auto_keep(keep.to_string().into());
                    }
                    Err(e) => m.set_auto_error(crate::settings_view::translate(&app, &e).into()),
                }
            });
        });
    }
    fn pick(&self, app: &AppWindow, folder: bool) {
        if !self.available(app) {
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
                    this.operation(&app, s, false, false, move |root| {
                        worlds::install_datapack(root, &world, &path).map(|_| ())
                    });
                }
            });
        });
    }
    fn download(&self, app: &AppWindow, project: Option<String>) {
        if !self.available(app) {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        let url = m.get_download_url().to_string();
        if project.is_none() {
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
                let (url, name) = if let Some(project) = project {
                    let versions = (this.deps.versions)(project, s.mc.clone()).await?;
                    let file =
                        worlds::compatible_file(versions, worlds::game_version_filter(&s.mc))?;
                    (file.url, file.filename)
                } else {
                    (url.clone(), worlds::download_name(&url)?)
                };
                let temp = (this.deps.fetch)(url, worlds::MAX_PACK_BYTES).await?;
                this.check_epoch(&s).await?;
                // Returning to UI before admission verifies the selected world too;
                // network completion cannot install into a new world/server.
                Ok::<_, String>((temp, name))
            };
            let result = tokio::select! {r=work=>r,_=cancelled(s.cancel.clone())=>Err("Operation cancelled".into())};
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                let m = app.global::<WorldsModel>();
                m.set_installing(false);
                match result {
                    Ok((temp, name)) => {
                        let world = s.world.clone();
                        let cancelled = s.cancel.clone();
                        m.set_installing(true);
                        this.operation(&app, s, false, false, move |root| {
                            worlds::install_download_checked(
                                root,
                                &world,
                                temp.path(),
                                &name,
                                || cancelled.load(Ordering::Acquire),
                            )
                            .map(|_| ())
                        });
                    }
                    Err(e) => {
                        m.set_mr_error(e.clone().into());
                        this.renew_cancel();
                        error(&app, &e);
                    }
                }
            });
        });
    }
    fn search(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let m = app.global::<WorldsModel>();
        if !m.get_mr_dialog() || m.get_mr_searching() || m.get_mr_query().trim().is_empty() {
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let q = m.get_mr_query().trim().to_string();
        let request = {
            let mut d = self.session();
            d.search += 1;
            d.search
        };
        m.set_mr_searching(true);
        m.set_mr_error("".into());
        m.set_mr_results(ModelRc::default());
        let this = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! {r=(this.deps.search)(q,s.mc.clone())=>r,_=cancelled(s.cancel.clone())=>Err("Operation cancelled".into())};
            let weak = this.weak.clone();
            let icon_projects = result.as_ref().ok().cloned().unwrap_or_default();
            let icon_this = this.clone();
            let icon_scope = s.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) || this.session().search != request {
                    return;
                }
                let m = app.global::<WorldsModel>();
                if !m.get_mr_dialog() {
                    return;
                }
                m.set_mr_searching(false);
                match result {
                    Ok(projects) => m.set_mr_results(ModelRc::new(VecModel::from(
                        projects
                            .into_iter()
                            .take(40)
                            .map(|p| DatapackProject {
                                project_id: p.project_id.into(),
                                title: p.title.into(),
                                description: p.description.unwrap_or_default().into(),
                                downloads: p.downloads.to_string().into(),
                                icon: Default::default(),
                            })
                            .collect::<Vec<_>>(),
                    ))),
                    Err(e) => m.set_mr_error(e.into()),
                }
            });
            // Bounded optional icons, decoded through Files' safe image decoder.
            for project in icon_projects.into_iter().take(40) {
                let Some(url) = project.icon_url else {
                    continue;
                };
                if icon_scope.cancel.load(Ordering::Acquire)
                    || icon_this.session().search != request
                {
                    break;
                }
                let temp = tokio::select! {r=(icon_this.deps.fetch)(url.clone(),2*1024*1024)=>r,_=cancelled(icon_scope.cancel.clone())=>break};
                let Ok(temp) = temp else {
                    continue;
                };
                let image = tokio::task::spawn_blocking(move || {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    temp.reopen()
                        .map_err(|e| e.to_string())?
                        .take(2 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    if bytes.len() > 2 * 1024 * 1024 {
                        return Err("Icon exceeds size limit".into());
                    }
                    files::decode_image(
                        &bytes,
                        if url.split('?').next().is_some_and(|u| u.ends_with(".svg")) {
                            "icon.svg"
                        } else {
                            "icon.png"
                        },
                    )
                })
                .await;
                let Ok(Ok(image)) = image else {
                    continue;
                };
                let c = icon_this.clone();
                let s = icon_scope.clone();
                let weak = c.weak.clone();
                let id = project.project_id;
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !c.accepted(&app, &s, true)
                        || c.session().search != request
                        || !app.global::<WorldsModel>().get_mr_dialog()
                    {
                        return;
                    }
                    let model = app.global::<WorldsModel>().get_mr_results();
                    if let Some(v) = model.as_any().downcast_ref::<VecModel<DatapackProject>>() {
                        for i in 0..v.row_count() {
                            if let Some(mut row) = v.row_data(i) {
                                if row.project_id == id {
                                    row.icon =
                                        slint::Image::from_rgba8(slint::SharedPixelBuffer::<
                                            slint::Rgba8Pixel,
                                        >::clone_from_slice(
                                            &image.rgba,
                                            image.width,
                                            image.height,
                                        ));
                                    v.set_row_data(i, row);
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
    }
    fn command(&self, app: &AppWindow, command: Result<String, String>) {
        if !self.available(app) || app.global::<ServerView>().get_status() != "running" {
            error(app, "World commands require a running server");
            return;
        }
        let Some(s) = self.scope().filter(|s| !s.world.is_empty()) else {
            return;
        };
        let command = match command {
            Ok(c) => c,
            Err(e) => {
                error(app, &e);
                return;
            }
        };
        app.global::<WorldsModel>().set_busy(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = async {
                this.check_epoch(&s).await?;
                let settings = this.core.settings.lock().await;
                if this.core.directory_epoch.load(Ordering::Acquire) != s.epoch
                    || settings.servers_dir() != s.settings.servers_dir()
                {
                    return Err("Server directory changed; reopen Worlds".into());
                }
                let reservation = crate::services::server::runtime::reserve(
                    &this.core.process,
                    &settings,
                    &s.id,
                    false,
                )
                .await?;
                drop(settings);
                let result = process::send_input(&this.core.process, &s.id, &command).await;
                drop(reservation);
                result
            }
            .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                app.global::<WorldsModel>().set_busy(false);
                this.renew_cancel();
                if let Err(e) = result {
                    error(&app, &e);
                }
            });
        });
    }
}
fn validate_scope(s: &Scope) -> Result<(), String> {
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
    let meta = manager::find_server(&s.settings, &s.id)?;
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
                if c.available(&a)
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
                        c.operation(&a, s, true, false, move |root| {
                            worlds::backup_notified(root, &world, &policy).map(|_| ())
                        });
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
    bind!(on_close_backups, |c: &WorldsController, a: &AppWindow| {
        let m = a.global::<WorldsModel>();
        if c.available(a) && !m.get_auto_loading() && !m.get_saving_auto() {
            m.set_backup_dialog(false);
        }
    });
    bind!(on_save_auto, |c: &WorldsController, a: &AppWindow| c
        .save_auto(a));
    bind!(on_confirm, |c: &WorldsController, a: &AppWindow| c
        .confirm(a));
    bind!(on_cancel, |c: &WorldsController, a: &AppWindow| {
        if !a.global::<WorldsModel>().get_busy() {
            c.session().confirm = None;
            a.global::<WorldsModel>().set_confirm_kind("".into());
            a.global::<WorldsModel>().set_confirm_error("".into());
        }
    });
    bind!(on_cancel_work, |c: &WorldsController, _a: &AppWindow| {
        if let Some(s) = c.scope() {
            s.cancel.store(true, Ordering::Release);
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
                if c.available(&a) {
                    if let Some(s) = c.scope().filter(|s| !s.world.is_empty()) {
                        let world = s.world.clone();
                        let name = name.to_string();
                        c.operation(&a, s, false, false, move |root| {
                            worlds::toggle_datapack(root, &world, &name, enabled)
                        });
                    }
                }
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
    bind!(on_open_modrinth, |c: &WorldsController, a: &AppWindow| {
        if c.available(a) && !a.global::<WorldsModel>().get_selected_world().is_empty() {
            a.global::<WorldsModel>().set_mr_dialog(true);
        }
    });
    bind!(on_close_modrinth, |c: &WorldsController, a: &AppWindow| {
        if !a.global::<WorldsModel>().get_installing() {
            c.session().search += 1;
            let m = a.global::<WorldsModel>();
            m.set_mr_dialog(false);
            m.set_mr_searching(false);
        }
    });
    bind!(on_search_modrinth, |c: &WorldsController, a: &AppWindow| c
        .search(a));
    m.on_install_modrinth({
        let c = c.clone();
        move |id| {
            if let Some(a) = c.weak.upgrade() {
                if a.global::<WorldsModel>()
                    .get_mr_results()
                    .iter()
                    .any(|p| p.project_id == id)
                {
                    c.download(&a, Some(id.to_string()));
                }
            }
        }
    });
    m.on_edit_rule({
        let c = c.clone();
        move |index, value| {
            if let Some(a) = c.weak.upgrade() {
                if c.available(&a) && index >= 0 {
                    let model = a.global::<WorldsModel>().get_gamerules();
                    if let Some(v) = model.as_any().downcast_ref::<VecModel<GameruleItem>>() {
                        if let Some(mut row) = v.row_data(index as usize) {
                            row.value = value;
                            v.set_row_data(index as usize, row);
                        }
                    }
                }
            }
        }
    });
    m.on_apply_rule({
        let c = c.clone();
        move |index| {
            if let Some(a) = c.weak.upgrade() {
                if index >= 0 {
                    if let Some(rule) = a
                        .global::<WorldsModel>()
                        .get_gamerules()
                        .row_data(index as usize)
                    {
                        c.command(
                            &a,
                            world_config::gamerule_command(rule.name.as_str(), rule.value.as_str()),
                        );
                    }
                }
            }
        }
    });
    bind!(
        on_apply_difficulty,
        |c: &WorldsController, a: &AppWindow| c.command(
            a,
            world_config::difficulty_command(a.global::<WorldsModel>().get_difficulty().as_str())
        )
    );
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(10), {
        let c = c.clone();
        move || {
            if let Some(a) = c.weak.upgrade() {
                let m = a.global::<WorldsModel>();
                if a.global::<Nav>().get_current_screen() == "server"
                    && a.global::<ServerView>().get_active_tab() == "worlds"
                    && c.core.ui_visible.load(Ordering::Relaxed)
                    && a.window().is_visible()
                    && !m.get_backup_dialog()
                    && !m.get_mr_dialog()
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
