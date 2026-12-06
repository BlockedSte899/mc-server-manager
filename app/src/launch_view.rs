//! Production Launch controller. Drafts are never refreshed by card polling.
//! All completions carry selection generation and, where relevant, revision.
use crate::{
    app_core::CoreState,
    services::{
        catalog::{self, Catalog, Job},
        events::{EventSink, SharedSink},
        server::{
            java::{self, JavaInstall},
            jvm,
            manager::{self, ScheduleRule, ServerMeta},
            runtime::{self, RuntimeDraft, VersionBackend},
        },
        settings::Settings,
    },
    AppWindow, JavaInstallItem, LaunchModel, ScheduleItem, ServersModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::sync::{Arc, Mutex};
type JavaResolver =
    dyn Fn(Settings, Option<String>, u32) -> Job<Result<std::path::PathBuf, String>> + Send + Sync;

#[derive(Clone)]
pub(crate) struct LaunchDependencies {
    pub discover: Arc<dyn Fn() -> Job<Vec<JavaInstall>> + Send + Sync>,
    pub pick_file: Arc<dyn Fn(String) -> Job<Option<String>> + Send + Sync>,
    pub catalog: Arc<dyn Catalog>,
    pub version: Arc<dyn VersionBackend>,
    pub resolve: Arc<JavaResolver>,
}
impl Default for LaunchDependencies {
    fn default() -> Self {
        Self {
            discover: Arc::new(|| Box::pin(java::detect())),
            pick_file: Arc::new(|path| {
                Box::pin(async move {
                    let mut dialog = rfd::AsyncFileDialog::new();
                    if let Some(parent) = std::path::Path::new(&path).parent() {
                        dialog = dialog.set_directory(parent);
                    }
                    dialog
                        .pick_file()
                        .await
                        .map(|f| f.path().to_string_lossy().into_owned())
                })
            }),
            catalog: Arc::new(catalog::NativeCatalog),
            version: Arc::new(runtime::NativeVersionBackend),
            resolve: Arc::new(|settings, path, major| {
                Box::pin(async move { java::server_java(&settings, path.as_deref(), major).await })
            }),
        }
    }
}
#[derive(Default)]
struct Session {
    generation: u64,
    revision: u64,
    dialog: u64,
    loader_request: u64,
    apply: u64,
    meta: Option<ServerMeta>,
    settings: Option<Settings>,
}
#[derive(Clone)]
struct Controller {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    deps: LaunchDependencies,
    sink: SharedSink,
    data: Arc<Mutex<Session>>,
}
impl Controller {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn close(&self, app: &AppWindow) {
        let mut s = self.session();
        s.generation += 1;
        s.revision = 0;
        s.dialog += 1;
        s.meta = None;
        s.settings = None;
        let m = app.global::<LaunchModel>();
        m.set_session_sequence(m.get_session_sequence().wrapping_add(1));
        m.set_server_id("".into());
        m.set_loading(false);
        m.set_ready(false);
        m.set_saving(false);
        m.set_dirty(false);
        m.set_applying(false);
        m.set_version_open(false);
        m.set_custom_version_open(false);
        m.set_confirm_open(false);
        m.set_versions_loading(false);
        m.set_loaders_loading(false);
        m.set_scanning(false);
        m.set_java_scanned(false);
        m.set_picking(false);
        m.set_resolving(false);
    }
    fn open(&self, app: &AppWindow, id: &str) {
        let m = app.global::<LaunchModel>();
        if m.get_server_id() == id {
            return;
        }
        self.close(app);
        let generation = self.session().generation;
        m.set_server_id(id.into());
        m.set_loading(true);
        m.set_error("".into());
        m.set_preview_error("".into());
        m.set_command("".into());
        m.set_resolved_path("".into());
        m.set_java_installs(ModelRc::default());
        m.set_schedule(ModelRc::default());
        let this = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking({
                let settings = settings.clone();
                move || {
                    let meta = manager::find_server(&settings, &id)?;
                    if meta.id != id {
                        return Err("Server metadata ID does not match requested server".into());
                    }
                    Ok(meta)
                }
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                {
                    let mut s = this.session();
                    if s.generation != generation {
                        return;
                    }
                    let m = app.global::<LaunchModel>();
                    m.set_loading(false);
                    match result {
                        Ok(meta) => {
                            if s.revision == 0 {
                                populate(&app, &meta);
                            }
                            s.meta = Some(meta);
                            s.settings = Some(settings);
                            m.set_ready(true);
                        }
                        Err(e) => {
                            set_error(&app, &e);
                            return;
                        }
                    }
                }
                this.preview(&app);
            });
        });
    }
    fn edited(&self, app: &AppWindow) {
        if self.session().meta.is_none() {
            return;
        }
        self.session().revision += 1;
        let m = app.global::<LaunchModel>();
        m.set_dirty(true);
        m.set_error("".into());
        self.preview(app);
    }
    fn preview(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        let (generation, revision, meta, directory) = {
            let s = self.session();
            let (Some(meta), Some(settings)) = (&s.meta, &s.settings) else {
                return;
            };
            (
                s.generation,
                s.revision,
                meta.clone(),
                settings.servers_dir(),
            )
        };
        let draft = match read_draft(app) {
            Ok(d) => d,
            Err(e) => {
                m.set_preview_error(tr(app, &e).into());
                m.set_command("".into());
                m.set_resolving(false);
                return;
            }
        };
        let mut meta = meta;
        if let Err(e) = runtime::patch(&mut meta, &draft) {
            m.set_preview_error(tr(app, &e).into());
            m.set_command("".into());
            m.set_resolving(false);
            return;
        }
        m.set_resolving(true);
        m.set_command("".into());
        m.set_resolved_path("".into());
        m.set_preview_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            // Debounce key edits. A late Java resolver cannot replace a newer draft.
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            {
                let s = this.session();
                if s.generation != generation || s.revision != revision {
                    return;
                }
            }
            let settings = this.core.settings.lock().await.clone();
            let result = if settings.servers_dir() != directory {
                Err("Settings changed; reopen Launch".into())
            } else {
                (this.deps.resolve)(settings.clone(), meta.java_path.clone(), meta.java)
                    .await
                    .map(|path| {
                        let command = jvm::full_command(
                            &path.to_string_lossy(),
                            &meta,
                            &settings.server_folder(&meta.id),
                        );
                        (path.to_string_lossy().into_owned(), command)
                    })
            };
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                let s = this.session();
                if s.generation != generation || s.revision != revision {
                    return;
                }
                let m = app.global::<LaunchModel>();
                m.set_resolving(false);
                match result {
                    Ok((path, command)) => {
                        m.set_resolved_path(path.into());
                        m.set_command(command.into());
                    }
                    Err(e) => {
                        m.set_preview_error(
                            format!("{}: {}", tr(&app, "Cannot resolve Java"), e).into(),
                        );
                    }
                }
            });
        });
    }
    fn save(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if m.get_loading() || m.get_saving() || m.get_applying() {
            return;
        }
        let draft = match read_draft(app).and_then(|d| {
            runtime::validate(&d)?;
            Ok(d)
        }) {
            Ok(d) => d,
            Err(e) => {
                set_error(app, &e);
                return;
            }
        };
        let (generation, revision, settings, id) = {
            let s = self.session();
            let (Some(settings), Some(meta)) = (&s.settings, &s.meta) else {
                return;
            };
            (s.generation, s.revision, settings.clone(), meta.id.clone())
        };
        m.set_saving(true);
        m.set_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = runtime::save(&this.core.process, &settings, &id, &draft).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if let Ok(meta) = &result {
                    patch_card(&app, meta, &settings.servers_dir(), &this.core);
                }
                {
                    let mut s = this.session();
                    if s.generation != generation {
                        return;
                    }
                    let m = app.global::<LaunchModel>();
                    m.set_saving(false);
                    match result {
                        Ok(meta) => {
                            if s.revision == revision {
                                populate(&app, &meta);
                                m.set_dirty(false);
                            }
                            s.meta = Some(meta);
                        }
                        Err(e) => {
                            set_error(&app, &e);
                            return;
                        }
                    }
                }
                this.preview(&app);
            });
        });
    }
    fn rescan(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if self.session().meta.is_none() || m.get_scanning() {
            return;
        }
        let generation = self.session().generation;
        m.set_scanning(true);
        let this = self.clone();
        tokio::spawn(async move {
            let rows = (this.deps.discover)().await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.session().generation != generation {
                    return;
                }
                let m = app.global::<LaunchModel>();
                m.set_java_installs(ModelRc::new(VecModel::from(
                    rows.into_iter()
                        .map(|j| JavaInstallItem {
                            major: j.major.min(i32::MAX as u32) as i32,
                            path: j.path.into(),
                            vendor: j.vendor.into(),
                            source: j.source.into(),
                        })
                        .collect::<Vec<_>>(),
                )));
                m.set_java_scanned(true);
                m.set_scanning(false);
            });
        });
    }
    fn pick(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if self.session().meta.is_none() || m.get_picking() {
            return;
        }
        let (generation, revision) = {
            let s = self.session();
            (s.generation, s.revision)
        };
        // A viewer opened before this pick must stay retired even if the
        // picker is already done when Slint next evaluates its bindings.
        m.set_java_pick_sequence(m.get_java_pick_sequence().wrapping_add(1));
        m.set_picking(true);
        let path = m.get_java_path().to_string();
        let this = self.clone();
        tokio::spawn(async move {
            let path = (this.deps.pick_file)(path).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                {
                    let s = this.session();
                    if s.generation != generation {
                        return;
                    }
                    app.global::<LaunchModel>().set_picking(false);
                    if s.revision != revision {
                        return;
                    }
                }
                if let Some(path) = path {
                    this.select_java(&app, path);
                }
            });
        });
    }
    fn select_java(&self, app: &AppWindow, path: String) {
        if self.session().meta.is_none() {
            return;
        }
        let m = app.global::<LaunchModel>();
        m.set_java_choice(
            if path.trim().is_empty() {
                "auto"
            } else {
                "manual"
            }
            .into(),
        );
        m.set_java_path(path.into());
        self.edited(app);
    }
    fn choose_detected_java(
        &self,
        app: &AppWindow,
        path: slint::SharedString,
        sequence: i32,
    ) -> bool {
        let m = app.global::<LaunchModel>();
        let view = app.global::<crate::ServerView>();
        if app.global::<crate::Nav>().get_current_screen() != "server"
            || view.get_active_tab() != "launch"
            || m.get_server_id() != view.get_server_id()
            || m.get_session_sequence() != sequence
            || self.session().meta.is_none()
            || m.get_picking()
            || m.get_version_open()
            || m.get_confirm_open()
            || app.global::<crate::DesktopModel>().get_quitting()
            || path.trim().is_empty()
            || !m.get_java_installs().iter().any(|row| row.path == path)
        {
            return false;
        }
        self.select_java(app, path.into());
        true
    }
    fn open_versions(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if m.get_saving() || m.get_applying() {
            return;
        }
        let (generation, dialog, core, current) = {
            let mut s = self.session();
            let Some(meta) = s.meta.clone() else {
                return;
            };
            s.dialog += 1;
            (s.generation, s.dialog, meta.core, meta.mc_version)
        };
        m.set_version_open(true);
        m.set_custom_version_open(false);
        m.set_confirm_open(false);
        m.set_version_error("".into());
        m.set_progress(-1.);
        m.set_stage("".into());
        m.set_picked_version(current.into());
        m.set_picked_loader(m.get_current_loader());
        m.set_versions(ModelRc::default());
        m.set_loaders(ModelRc::default());
        m.set_versions_loading(true);
        self.load_loaders(app);
        let this = self.clone();
        tokio::spawn(async move {
            let result = this.deps.catalog.versions(core).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                let s = this.session();
                if s.generation != generation || s.dialog != dialog {
                    return;
                }
                let m = app.global::<LaunchModel>();
                m.set_versions_loading(false);
                match result {
                    Ok(rows) => {
                        m.set_versions(strings(crate::services::utils::mcver::newest_first(rows)));
                    }
                    Err(e) => {
                        m.set_version_error(
                            format!("{}: {}", tr(&app, "Cannot load version catalog"), e).into(),
                        );
                    }
                }
            });
        });
    }
    fn load_loaders(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if !m.get_needs_loader() {
            m.set_loaders_loading(false);
            return;
        }
        let (generation, dialog, request, core) = {
            let mut s = self.session();
            let Some(meta) = &s.meta else {
                return;
            };
            let core = meta.core.clone();
            s.loader_request += 1;
            (s.generation, s.dialog, s.loader_request, core)
        };
        let mc = m.get_picked_version().to_string();
        m.set_loaders_loading(true);
        m.set_loaders(ModelRc::default());
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            {
                let s = this.session();
                if s.generation != generation || s.dialog != dialog || s.loader_request != request {
                    return;
                }
            }
            let result = this.deps.catalog.loaders(core, mc).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                let s = this.session();
                if s.generation != generation || s.dialog != dialog || s.loader_request != request {
                    return;
                }
                let m = app.global::<LaunchModel>();
                m.set_loaders_loading(false);
                match result {
                    Ok(rows) => {
                        m.set_loaders(strings(rows));
                    }
                    Err(e) => {
                        m.set_version_error(
                            format!("{}: {}", tr(&app, "Cannot load loader catalog"), e).into(),
                        );
                    }
                }
            });
        });
    }
    fn select_version(&self, app: &AppWindow, version: String) {
        if self.session().meta.is_none() {
            return;
        }
        let m = app.global::<LaunchModel>();
        if m.get_applying() || !m.get_version_open() || m.get_picked_version() == version {
            return;
        }
        m.set_picked_version(version.into());
        m.set_picked_loader("".into());
        m.set_confirm_open(false);
        self.load_loaders(app);
    }
    fn request(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if m.get_applying() || m.get_saving() {
            return;
        }
        let s = self.session();
        let Some(meta) = &s.meta else {
            return;
        };
        let loader = selected_loader(app);
        if let Err(e) = manager::validate_version(meta, &m.get_picked_version(), &loader) {
            m.set_version_error(tr(app, &e).into());
            return;
        }
        m.set_confirm_open(true);
    }
    fn apply(&self, app: &AppWindow) {
        let m = app.global::<LaunchModel>();
        if m.get_applying() || m.get_saving() || !m.get_version_open() || !m.get_confirm_open() {
            return;
        }
        // Only a pending, explicit confirmation may write or download.
        let (generation, revision, apply, settings, id) = {
            let mut s = self.session();
            let (Some(settings), Some(meta)) = (&s.settings, &s.meta) else {
                return;
            };
            let settings = settings.clone();
            let id = meta.id.clone();
            s.apply += 1;
            (s.generation, s.revision, s.apply, settings, id)
        };
        let mc = m.get_picked_version().to_string();
        let loader = selected_loader(app);
        m.set_confirm_open(false);
        m.set_applying(true);
        m.set_version_error("".into());
        m.set_progress(-1.);
        m.set_stage(tr(app, "Downloading…").into());
        let this = self.clone();
        let sink: SharedSink = Arc::new(LaunchSink {
            controller: self.clone(),
            generation,
            apply,
        });
        tokio::spawn(async move {
            let result = runtime::apply(
                &this.core.process,
                &settings,
                &id,
                mc,
                loader,
                sink,
                this.deps.version.clone(),
            )
            .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if let Ok(meta) = &result {
                    patch_card(&app, meta, &settings.servers_dir(), &this.core);
                }
                {
                    let mut s = this.session();
                    if s.generation != generation || s.apply != apply {
                        return;
                    }
                    let m = app.global::<LaunchModel>();
                    m.set_applying(false);
                    match result {
                        Ok(meta) => {
                            m.set_current_version(meta.mc_version.clone().into());
                            m.set_current_loader(
                                meta.loader_version.clone().unwrap_or_default().into(),
                            );
                            if s.revision == revision && !m.get_dirty() {
                                populate(&app, &meta);
                            }
                            s.meta = Some(meta);
                            m.set_version_open(false);
                            m.set_progress(100.);
                        }
                        Err(e) => {
                            m.set_version_error(
                                format!(
                                    "{}: {}",
                                    tr(&app, "Could not change version"),
                                    tr(&app, &e)
                                )
                                .into(),
                            );
                        }
                    }
                }
                this.preview(&app);
            });
        });
    }
}

pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: LaunchDependencies,
    sink: SharedSink,
) {
    let c = Controller {
        weak: app.as_weak(),
        core,
        deps,
        sink,
        data: Arc::default(),
    };
    macro_rules! bind {
        ($callback:ident, $method:ident) => {{
            let c = c.clone();
            app.global::<LaunchModel>().$callback(move || {
                if let Some(app) = c.weak.upgrade() {
                    c.$method(&app);
                }
            });
        }};
    }
    bind!(on_close, close);
    bind!(on_save, save);
    bind!(on_edited, edited);
    bind!(on_rescan_java, rescan);
    bind!(on_pick_java, pick);
    bind!(on_open_versions, open_versions);
    bind!(on_request_apply, request);
    bind!(on_confirm, apply);
    app.global::<LaunchModel>().on_open({
        let c = c.clone();
        move |id| {
            if let Some(app) = c.weak.upgrade() {
                c.open(&app, &id);
            }
        }
    });
    app.global::<LaunchModel>().on_select_java({
        let c = c.clone();
        move |path| {
            if let Some(app) = c.weak.upgrade() {
                c.select_java(&app, path.into());
            }
        }
    });
    app.global::<LaunchModel>().on_choose_detected_java({
        let c = c.clone();
        move |path, sequence| {
            c.weak
                .upgrade()
                .is_some_and(|app| c.choose_detected_java(&app, path, sequence))
        }
    });
    app.global::<LaunchModel>().on_select_version({
        let c = c.clone();
        move |version| {
            if let Some(app) = c.weak.upgrade() {
                c.select_version(&app, version.into());
            }
        }
    });
    app.global::<LaunchModel>().on_select_loader({
        let c = c.clone();
        move |loader| {
            if let Some(app) = c.weak.upgrade() {
                let m = app.global::<LaunchModel>();
                if c.session().meta.is_some() && m.get_version_open() && !m.get_applying() {
                    m.set_picked_loader(loader);
                    m.set_confirm_open(false);
                }
            }
        }
    });
    app.global::<LaunchModel>().on_cancel({
        let c = c.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                let m = app.global::<LaunchModel>();
                if !m.get_applying() {
                    c.session().dialog += 1;
                    m.set_version_open(false);
                    m.set_confirm_open(false);
                    m.set_versions_loading(false);
                    m.set_loaders_loading(false);
                }
            }
        }
    });
    app.global::<LaunchModel>().on_add_rule({
        let c = c.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                if c.session().meta.is_none() {
                    return;
                }
                let m = app.global::<LaunchModel>();
                let mut rows = m.get_schedule().iter().collect::<Vec<_>>();
                rows.push(ScheduleItem {
                    day: "every".into(),
                    hour: "4".into(),
                    minute: "0".into(),
                    action: "stop".into(),
                });
                m.set_schedule(ModelRc::new(VecModel::from(rows)));
                c.edited(&app);
            }
        }
    });
    app.global::<LaunchModel>().on_remove_rule({
        let c = c.clone();
        move |index| {
            if let Some(app) = c.weak.upgrade() {
                if c.session().meta.is_none() {
                    return;
                }
                let m = app.global::<LaunchModel>();
                let mut rows = m.get_schedule().iter().collect::<Vec<_>>();
                if index < 0 || index as usize >= rows.len() {
                    return;
                }
                rows.remove(index as usize);
                m.set_schedule(ModelRc::new(VecModel::from(rows)));
                c.edited(&app);
            }
        }
    });
    app.global::<LaunchModel>().on_update_rule({
        let c = c.clone();
        move |index, field, value| {
            if let Some(app) = c.weak.upgrade() {
                if c.session().meta.is_none() {
                    return;
                }
                let model = app.global::<LaunchModel>().get_schedule();
                if index < 0 {
                    return;
                }
                let Some(mut row) = model.row_data(index as usize) else {
                    return;
                };
                match field.as_str() {
                    "day" => row.day = value,
                    "hour" => row.hour = value,
                    "minute" => row.minute = value,
                    "action" => row.action = value,
                    _ => return,
                }
                model.set_row_data(index as usize, row);
                c.edited(&app);
            }
        }
    });
}
fn strings(rows: Vec<String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        rows.into_iter().map(Into::into).collect::<Vec<_>>(),
    ))
}
fn selected_loader(app: &AppWindow) -> Option<String> {
    let m = app.global::<LaunchModel>();
    m.get_needs_loader()
        .then(|| m.get_picked_loader().trim().to_string())
        .filter(|l| !l.is_empty())
}
fn tr(app: &AppWindow, text: &str) -> String {
    crate::settings_view::translate(app, text)
}
fn set_error(app: &AppWindow, text: &str) {
    app.global::<LaunchModel>().set_error(tr(app, text).into());
}
fn read_draft(app: &AppWindow) -> Result<RuntimeDraft, String> {
    let m = app.global::<LaunchModel>();
    let schedule = m
        .get_schedule()
        .iter()
        .map(|r| {
            Ok(ScheduleRule {
                day: r.day.into(),
                hour: r.hour.trim().parse().map_err(|_| {
                    "Schedule requires a day, hour 0–23, minute 0–59 and start/stop"
                })?,
                minute: r.minute.trim().parse().map_err(|_| {
                    "Schedule requires a day, hour 0–23, minute 0–59 and start/stop"
                })?,
                action: r.action.into(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(RuntimeDraft {
        min_ram: m.get_min_ram().into(),
        max_ram: m.get_max_ram().into(),
        preset: m.get_preset().into(),
        args: m.get_args().into(),
        auto_start: m.get_auto_start(),
        watchdog: m.get_watchdog(),
        schedule,
        java_path: if m.get_java_choice() == "auto" {
            None
        } else {
            Some(m.get_java_path().into())
        },
    })
}
fn populate(app: &AppWindow, meta: &ServerMeta) {
    let m = app.global::<LaunchModel>();
    m.set_min_ram(meta.min_ram.to_string().into());
    m.set_max_ram(meta.max_ram.to_string().into());
    m.set_preset(if meta.jvm_preset.is_empty() {
        "auto".into()
    } else {
        meta.jvm_preset.clone().into()
    });
    m.set_args(meta.jvm_args.clone().into());
    m.set_auto_start(meta.auto_start_on_boot);
    m.set_watchdog(meta.auto_restart_on_crash);
    m.set_schedule(ModelRc::new(VecModel::from(
        meta.schedule
            .iter()
            .map(|r| ScheduleItem {
                day: r.day.clone().into(),
                hour: r.hour.to_string().into(),
                minute: r.minute.to_string().into(),
                action: r.action.clone().into(),
            })
            .collect::<Vec<_>>(),
    )));
    m.set_java_choice(
        if meta
            .java_path
            .as_ref()
            .is_some_and(|p| !p.trim().is_empty())
        {
            "manual"
        } else {
            "auto"
        }
        .into(),
    );
    m.set_java_path(meta.java_path.clone().unwrap_or_default().into());
    m.set_java_major(meta.java.min(i32::MAX as u32) as i32);
    m.set_current_version(meta.mc_version.clone().into());
    m.set_current_loader(meta.loader_version.clone().unwrap_or_default().into());
    m.set_needs_loader(catalog::needs_loader(&meta.core));
}
fn patch_card(app: &AppWindow, meta: &ServerMeta, directory: &std::path::Path, core: &CoreState) {
    // A directory change may finish after the service transaction and before
    // its queued UI completion. Never patch an identically named new row.
    let Ok(configuration) = core.process.configuration.try_lock() else {
        return;
    };
    if configuration
        .as_ref()
        .is_some_and(|current| current != directory)
    {
        return;
    }
    let model = app.global::<ServersModel>().get_items();
    for index in 0..model.row_count() {
        if let Some(mut row) = model.row_data(index) {
            if row.id == meta.id {
                crate::server_card::apply_metadata(&mut row, meta);
                model.set_row_data(index, row);
                break;
            }
        }
    }
    crate::server_view::sync_header(app);
}
/// Per-operation event adapter: preserves the real service event sink and
/// carries the operation identity to the UI, unlike untagged global events.
struct LaunchSink {
    controller: Controller,
    generation: u64,
    apply: u64,
}
impl LaunchSink {
    fn update(&self, id: &str, progress: Option<f32>, stage: Option<String>) {
        let c = self.controller.clone();
        let generation = self.generation;
        let apply = self.apply;
        let id = id.to_string();
        let weak = c.weak.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let s = c.session();
            let m = app.global::<LaunchModel>();
            if s.generation != generation
                || s.apply != apply
                || !m.get_applying()
                || m.get_server_id() != id
            {
                return;
            }
            if let Some(p) = progress {
                m.set_progress(p);
            }
            if let Some(stage) = stage {
                m.set_stage(
                    tr(
                        &app,
                        match stage.as_str() {
                            "downloading-core" => "Downloading…",
                            "installing-loader" => "Installing loader…",
                            "done" => "Done",
                            _ => &stage,
                        },
                    )
                    .into(),
                );
            }
        });
    }
}
impl EventSink for LaunchSink {
    fn status(&self, id: &str, state: &str, code: Option<i32>) {
        self.controller.sink.status(id, state, code);
    }
    fn console_line(&self, id: &str, line: String) {
        self.controller.sink.console_line(id, line);
    }
    fn console_record(&self, id: &str, seq: u64, line: String) {
        self.controller.sink.console_record(id, seq, line);
    }
    fn players(&self, id: &str, names: Vec<String>, max: i32) {
        self.controller.sink.players(id, names, max);
    }
    fn exit(&self, id: &str, code: Option<i32>) {
        self.controller.sink.exit(id, code);
    }
    fn metrics(&self, m: crate::services::server::metrics::ServerMetrics) {
        self.controller.sink.metrics(m);
    }
    fn stage(&self, id: &str, stage: &str) {
        self.controller.sink.stage(id, stage);
        self.update(id, None, Some(stage.into()));
    }
    fn import_stage(&self, id: &str, stage: &str) {
        self.controller.sink.import_stage(id, stage);
    }
    fn progress(&self, key: &str, received: u64, total: u64, percent: f64) {
        self.controller.sink.progress(key, received, total, percent);
        if let Some(id) = key
            .strip_prefix("server:")
            .and_then(|s| s.strip_suffix(":core"))
        {
            self.update(
                id,
                Some(if total == 0 || !percent.is_finite() {
                    -1.
                } else {
                    percent.clamp(0., 100.) as f32
                }),
                None,
            );
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
