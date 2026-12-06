//! Production Wizard / Import / Export controllers. Wizard loads its version
//! catalogs on accepted core/version intent; installation remains explicit.
use crate::{
    app_core::CoreState,
    services::{
        catalog::{self, Catalog, Job},
        events::EventSink,
        importer::{self, pack},
        provision::{self, Context},
        server::{
            java::{self, JavaInstall},
            manager::{self, CreateServerRequest},
            runtime,
        },
    },
    AppWindow, ExportModel, ImportModel, Nav, ServersModel, ToastsModel, WizardModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
#[derive(Clone)]
pub(crate) struct Dependencies {
    pub discover: Arc<dyn Fn() -> Job<Vec<JavaInstall>> + Send + Sync>,
    pub picker: Arc<dyn Fn() -> Job<Option<PathBuf>> + Send + Sync>,
    pub catalog: Arc<dyn Catalog>,
    pub provision: provision::Dependencies,
}
impl Default for Dependencies {
    fn default() -> Self {
        Self {
            discover: Arc::new(|| Box::pin(java::detect())),
            picker: Arc::new(|| {
                Box::pin(async {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Modpacks", &["mrpack", "zip"])
                        .pick_file()
                        .await
                        .map(|f| f.path().to_path_buf())
                })
            }),
            catalog: Arc::new(catalog::NativeCatalog),
            provision: Default::default(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Wizard,
    Import,
    Export,
}
#[derive(Clone)]
struct Active {
    id: String,
    cancel: Arc<AtomicBool>,
    kind: Kind,
}
struct InspectionRequest {
    generation: u64,
    request: u64,
    path_revision: u64,
    epoch: u64,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
}
struct InspectionLifetime {
    cancel: Arc<AtomicBool>,
    armed: bool,
}
impl Drop for InspectionLifetime {
    fn drop(&mut self) {
        if self.armed {
            self.cancel.store(true, Ordering::Release);
        }
    }
}
#[derive(Default)]
struct Session {
    wizard: u64,
    import: u64,
    wizard_epoch: u64,
    import_epoch: u64,
    export_epoch: u64,
    versions: u64,
    loaders: u64,
    version_edit: u64,
    loader_edit: u64,
    versions_job: Option<tokio::task::AbortHandle>,
    loaders_job: Option<tokio::task::AbortHandle>,
    catalog_disposed: bool,
    path: u64,
    pick: u64,
    wizard_pick: u64,
    #[cfg(test)]
    wizard_pick_replies: usize,
    wizard_import_origin: Option<(u64, u64)>,
    inspect: u64,
    inspection_cancel: Option<Arc<AtomicBool>>,
    pending_inspection: Option<InspectionRequest>,
    inspection_worker: bool,
    active: Option<Active>,
}
impl Session {
    fn cancel_catalog(&mut self, loaders: bool) {
        let job = if loaders {
            self.loaders += 1;
            &mut self.loaders_job
        } else {
            self.versions += 1;
            &mut self.versions_job
        };
        if let Some(job) = job.take() {
            job.abort();
        }
    }
    fn cancel_inspection(&mut self) {
        if let Some(cancel) = self.inspection_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.pending_inspection = None;
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel_catalog(false);
        self.cancel_catalog(true);
    }
}
pub(crate) struct Controller {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    deps: Dependencies,
    data: Arc<Mutex<Session>>,
    owner: bool,
}
impl Clone for Controller {
    fn clone(&self) -> Self {
        Self {
            weak: self.weak.clone(),
            core: self.core.clone(),
            deps: self.deps.clone(),
            data: self.data.clone(),
            owner: false,
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        if self.owner {
            let mut s = self.session();
            s.catalog_disposed = true;
            s.cancel_catalog(false);
            s.cancel_catalog(true);
        }
    }
}
fn strings(values: Vec<String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        values.into_iter().map(Into::into).collect::<Vec<_>>(),
    ))
}
fn localized_strings(app: &AppWindow, values: Vec<String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        values.iter().map(|v| message(app, v)).collect::<Vec<_>>(),
    ))
}
pub(crate) fn busy(app: &AppWindow) -> bool {
    app.global::<WizardModel>().get_busy()
        || app.global::<ImportModel>().get_busy()
        || app.global::<ExportModel>().get_busy()
}
fn message(app: &AppWindow, text: &str) -> slint::SharedString {
    crate::translations::message(
        text,
        app.global::<crate::SettingsModel>().get_lang() == "ru",
    )
    .into()
}
fn recommend(core: &str, mc: &str) -> u32 {
    if core == "velocity" {
        return 21;
    }
    let mut p = mc.split('.');
    let major = p.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let minor = p.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let patch = p.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    if major >= 26 || mc.starts_with("26w") {
        25
    } else if major == 1 && (minor > 20 || (minor == 20 && patch >= 5)) {
        21
    } else if major == 1 && minor >= 17 {
        17
    } else if major == 1 {
        8
    } else {
        21
    }
}
impl Controller {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn ui(&self, f: impl FnOnce(&AppWindow, &Self) + Send + 'static) {
        let this = self.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = this.weak.upgrade() {
                f(&app, &this);
            }
        });
    }
    fn available(&self, app: &AppWindow) -> bool {
        !busy(app)
            && !crate::display_name_view::navigation_blocked(app)
            && !self.core.quitting.load(Ordering::Acquire)
            && !crate::backups_view::navigation_blocked(app)
    }
    fn wizard_draft_active(&self, app: &AppWindow, generation: u64, epoch: u64) -> bool {
        let screen = app.global::<Nav>().get_current_screen();
        screen == "wizard"
            || (screen == "import"
                && self.session().wizard_import_origin == Some((generation, epoch)))
    }
    fn open(&self, app: &AppWindow, kind: Kind, default_core: &str) {
        if !self.available(app)
            || app.global::<crate::SettingsModel>().get_saving()
            || app.global::<Nav>().get_current_screen() == "settings"
            || !crate::worlds_view::allow_discard_navigation(app)
            || !crate::details_view::request_navigation(app, "back", "")
            || !crate::files_view::request_navigation(app, "back", "")
        {
            return;
        }
        self.open_form(app, kind, default_core, None);
    }

    fn open_form(
        &self,
        app: &AppWindow,
        kind: Kind,
        default_core: &str,
        selected: Option<((u64, u64), PathBuf)>,
    ) {
        let generation = {
            let mut s = self.session();
            s.cancel_inspection();
            s.wizard_pick += 1;
            s.wizard_import_origin = selected.as_ref().map(|(origin, _)| *origin);
            if kind == Kind::Wizard {
                s.wizard += 1;
                s.cancel_catalog(false);
                s.cancel_catalog(true);
                s.wizard
            } else {
                s.import += 1;
                s.path += 1;
                s.pick += 1;
                s.inspect += 1;
                s.import
            }
        };
        app.global::<WizardModel>().set_import_picking(false);
        app.global::<ImportModel>().set_inspecting(false);
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        if kind == Kind::Wizard {
            self.session().wizard_epoch = epoch;
        } else {
            self.session().import_epoch = epoch;
        }
        if kind == Kind::Wizard {
            let m = app.global::<WizardModel>();
            m.set_ready(false);
            m.set_name("".into());
            m.set_core(if provision::CORES.contains(&default_core) {
                default_core.into()
            } else {
                "paper".into()
            });
            m.set_mc_version("".into());
            m.set_loader_version("".into());
            m.set_java_major("21".into());
            m.set_java_touched(false);
            m.set_custom_version_open(false);
            m.set_custom_loader_open(false);
            m.set_manual_java_open(false);
            m.set_accept_eula(false);
            m.set_include_snapshots(false);
            m.set_error("".into());
            m.set_stage("".into());
            m.set_result_id("".into());
            m.set_job_id("".into());
            m.set_percent(0);
            m.set_loading_versions(false);
            m.set_loading_loaders(false);
            m.set_loading_java(true);
            m.set_versions(ModelRc::default());
            m.set_loaders(ModelRc::default());
            m.set_javas(ModelRc::default());
            app.global::<Nav>().invoke_show_screen("wizard".into());
        } else {
            let m = app.global::<ImportModel>();
            m.set_from_wizard(selected.is_some());
            m.set_ready(false);
            m.set_path(
                selected
                    .map(|(_, p)| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .into(),
            );
            m.set_name("".into());
            m.set_java_major("21".into());
            m.set_accept_eula(false);
            m.set_error("".into());
            m.set_summary("".into());
            m.set_warnings(ModelRc::default());
            m.set_result_id("".into());
            m.set_stage("".into());
            m.set_job_id("".into());
            m.set_percent(0);
            m.set_inspecting(false);
            m.set_picking(false);
            app.global::<Nav>().invoke_show_screen("import".into());
        }
        let this = self.clone();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let settings2 = settings.clone();
            this.ui(move |app, this| {
                if this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    return;
                }
                if kind == Kind::Wizard
                    && this.session().wizard == generation
                    && app.global::<Nav>().get_current_screen() == "wizard"
                {
                    let m = app.global::<WizardModel>();
                    m.set_min_ram(settings2.min_ram_default.to_string().into());
                    m.set_max_ram(settings2.max_ram_default.to_string().into());
                    m.set_ready(true);
                    this.catalog(app, false);
                } else if kind == Kind::Import
                    && this.session().import == generation
                    && app.global::<Nav>().get_current_screen() == "import"
                {
                    let m = app.global::<ImportModel>();
                    m.set_min_ram(settings2.min_ram_default.to_string().into());
                    m.set_max_ram(settings2.max_ram_default.to_string().into());
                    m.set_ready(true);
                }
            });
            if kind == Kind::Wizard {
                let mut installs = (this.deps.discover)().await;
                installs.extend(settings.java_overrides.keys().map(|major| JavaInstall {
                    major: *major,
                    path: String::new(),
                    vendor: String::new(),
                    source: String::new(),
                }));
                let mut majors = installs.into_iter().map(|j| j.major).collect::<Vec<_>>();
                majors.sort_unstable_by(|a, b| b.cmp(a));
                majors.dedup();
                this.ui(move |app, this| {
                    let current_generation = this.session().wizard;
                    if current_generation != generation
                        || this.core.directory_epoch.load(Ordering::Acquire) != epoch
                        || !this.wizard_draft_active(app, generation, epoch)
                    {
                        return;
                    }
                    let m = app.global::<WizardModel>();
                    m.set_loading_java(false);
                    m.set_javas(strings(majors.into_iter().map(|v| v.to_string()).collect()));
                    if !m.get_java_touched() {
                        m.set_java_major(
                            recommend(&m.get_core(), &m.get_mc_version())
                                .to_string()
                                .into(),
                        );
                    }
                });
            }
        });
    }
    fn back(&self, app: &AppWindow, kind: Kind) {
        if !self.available(app)
            || app.global::<Nav>().get_current_screen()
                != if kind == Kind::Wizard {
                    "wizard"
                } else {
                    "import"
                }
        {
            return;
        }
        let mut s = self.session();
        s.cancel_inspection();
        app.global::<ImportModel>().set_inspecting(false);
        if kind == Kind::Wizard {
            s.wizard += 1;
            s.cancel_catalog(false);
            s.cancel_catalog(true);
            s.wizard_pick += 1;
            app.global::<WizardModel>().set_import_picking(false);
        } else {
            s.import += 1;
            s.path += 1;
            s.pick += 1;
            s.inspect += 1;
            app.global::<ImportModel>().set_picking(false);
        }
        let resume = kind == Kind::Import
            && s.wizard_import_origin
                .take()
                .is_some_and(|(generation, epoch)| {
                    s.wizard == generation
                        && self.core.directory_epoch.load(Ordering::Acquire) == epoch
                });
        drop(s);
        app.global::<ImportModel>().set_from_wizard(false);
        app.global::<Nav>()
            .invoke_show_screen(if resume { "wizard" } else { "servers" }.into());
    }
    fn suspend_wizard_pick(&self, app: &AppWindow) {
        self.session().wizard_pick += 1;
        app.global::<WizardModel>().set_import_picking(false);
        self.suspend_catalogs(app);
    }
    fn suspend_catalogs(&self, app: &AppWindow) {
        let mut s = self.session();
        s.cancel_catalog(false);
        s.cancel_catalog(true);
        let m = app.global::<WizardModel>();
        m.set_loading_versions(false);
        m.set_loading_loaders(false);
    }
    fn wizard_picker_available(&self, app: &AppWindow) -> bool {
        self.available(app)
            && self.core.ui_visible.load(Ordering::Acquire)
            && app.global::<crate::DesktopModel>().get_window_visible()
            && !app.global::<crate::DesktopModel>().get_quitting()
            && app.global::<Nav>().get_current_screen() == "wizard"
            && app.global::<WizardModel>().get_ready()
    }
    fn wizard_pick(&self, app: &AppWindow) {
        let nav = app.global::<Nav>();
        let m = app.global::<WizardModel>();
        if !self.wizard_picker_available(app) {
            return;
        }
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        let screen_revision = nav.get_screen_revision();
        let (generation, request) = {
            let mut s = self.session();
            if s.wizard_epoch != epoch || m.get_import_picking() {
                return;
            }
            s.wizard_pick += 1;
            (s.wizard, s.wizard_pick)
        };
        m.set_import_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = (this.deps.picker)().await;
            this.ui(move |app, this| {
                #[cfg(test)]
                {
                    this.session().wizard_pick_replies += 1;
                }
                let s = this.session();
                if s.wizard != generation || s.wizard_pick != request {
                    return;
                }
                drop(s);
                app.global::<WizardModel>().set_import_picking(false);
                let nav = app.global::<Nav>();
                if !this.wizard_picker_available(app)
                    || nav.get_screen_revision() != screen_revision
                    || this.core.directory_epoch.load(Ordering::Acquire) != epoch
                {
                    return;
                }
                if let Some(path) = result {
                    this.open_form(app, Kind::Import, "", Some(((generation, epoch), path)));
                }
            });
        });
    }
    fn core(&self, app: &AppWindow, value: &str) {
        if busy(app) || !provision::CORES.contains(&value) {
            return;
        }
        let m = app.global::<WizardModel>();
        let old = m.get_core();
        if old == value {
            return;
        }
        {
            let mut s = self.session();
            s.cancel_catalog(false);
            s.cancel_catalog(true);
        }
        let family = |s: &str| {
            if matches!(s, "vanilla" | "fabric" | "quilt") {
                1
            } else if matches!(s, "paper" | "purpur" | "spigot" | "bukkit") {
                2
            } else {
                0
            }
        };
        if family(value) == 0 || family(value) != family(&old) {
            m.set_mc_version("".into());
        }
        m.set_core(value.into());
        m.set_custom_version_open(false);
        m.set_custom_loader_open(false);
        m.set_loader_version("".into());
        m.set_versions(ModelRc::default());
        m.set_loaders(ModelRc::default());
        m.set_loading_versions(false);
        m.set_loading_loaders(false);
        m.set_error("".into());
        if !matches!(value, "vanilla" | "fabric" | "quilt") {
            m.set_include_snapshots(false);
        }
        if !m.get_java_touched() {
            m.set_java_major(recommend(value, &m.get_mc_version()).to_string().into());
        }
        self.catalog(app, false);
        if catalog::needs_loader(value) && provision::token(&m.get_mc_version()) {
            self.catalog(app, true);
        }
    }
    fn version(&self, app: &AppWindow, value: &str) {
        if busy(app) {
            return;
        }
        let m = app.global::<WizardModel>();
        self.session().version_edit += 1;
        let changed = m.get_mc_version() != value;
        if changed {
            self.session().cancel_catalog(true);
            m.set_loaders(ModelRc::default());
            m.set_loader_version("".into());
            m.set_loading_loaders(false);
        }
        m.set_mc_version(value.into());
        if !m.get_java_touched() {
            m.set_java_major(recommend(&m.get_core(), value).to_string().into());
        }
        if changed {
            m.set_error("".into());
            if catalog::needs_loader(&m.get_core()) && provision::token(value) {
                self.catalog(app, true);
            }
        }
    }
    fn catalog(&self, app: &AppWindow, loaders: bool) {
        if busy(app)
            || self.session().catalog_disposed
            || !app.global::<WizardModel>().get_ready()
            || app.global::<Nav>().get_current_screen() != "wizard"
            || !self.core.ui_visible.load(Ordering::Acquire)
        {
            return;
        }
        let m = app.global::<WizardModel>();
        let core = m.get_core().to_string();
        let mc = m.get_mc_version().to_string();
        let snapshots = m.get_include_snapshots();
        if if loaders {
            m.get_loading_loaders()
        } else {
            m.get_loading_versions()
        } {
            return;
        }
        if loaders && (!catalog::needs_loader(&core) || !provision::token(&mc)) {
            m.set_error(message(
                app,
                "Enter an exact Minecraft version before loading loaders",
            ));
            return;
        }
        let (generation, request, edit) = {
            let mut s = self.session();
            s.cancel_catalog(loaders);
            let generation = s.wizard;
            let request = if loaders {
                s.loaders += 1;
                s.loaders
            } else {
                s.versions += 1;
                s.versions
            };
            (
                generation,
                request,
                if loaders {
                    s.loader_edit
                } else {
                    s.version_edit
                },
            )
        };
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        if loaders {
            m.set_loading_loaders(true);
        } else {
            m.set_loading_versions(true);
        }
        m.set_error("".into());
        // The task must not own Session: dropping the last controller/window
        // cancels these futures rather than retaining a catalog/controller cycle.
        let data = Arc::downgrade(&self.data);
        let weak = self.weak.clone();
        let state = self.core.clone();
        let deps = self.deps.clone();
        let screen_revision = app.global::<Nav>().get_screen_revision();
        let job = tokio::spawn(async move {
            // Coalesce a burst of native typing/selection into the final MC
            // intent. Core catalogs start immediately; neither path blocks UI.
            if loaders {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
            }
            let result = if loaders {
                deps.catalog.loaders(core.clone(), mc.clone()).await
            } else {
                deps.catalog
                    .versions_with_snapshots(core.clone(), snapshots)
                    .await
            };
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(data)) = (weak.upgrade(), data.upgrade()) else {
                    return;
                };
                let this = Controller {
                    weak,
                    core: state,
                    deps,
                    data,
                    owner: false,
                };
                let app = &app;
                {
                    let s = this.session();
                    if s.wizard != generation
                        || (if loaders { s.loaders } else { s.versions }) != request
                        || this.core.directory_epoch.load(Ordering::Acquire) != epoch
                        || !this.core.ui_visible.load(Ordering::Acquire)
                        || this.core.quitting.load(Ordering::Acquire)
                        || app.global::<Nav>().get_screen_revision() != screen_revision
                    {
                        return;
                    }
                }
                let m = app.global::<WizardModel>();
                if m.get_core() != core
                    || app.global::<Nav>().get_current_screen() != "wizard"
                    || (!loaders && m.get_include_snapshots() != snapshots)
                    || (loaders && m.get_mc_version() != mc)
                {
                    return;
                }
                if loaders {
                    this.session().loaders_job = None;
                    m.set_loading_loaders(false);
                } else {
                    this.session().versions_job = None;
                    m.set_loading_versions(false);
                }
                match result {
                    Ok(mut values) => {
                        values.retain(|v| provision::token(v));
                        values.truncate(2000);
                        if !loaders {
                            values = crate::services::utils::mcver::newest_first(values);
                        }
                        let chosen = if loaders {
                            m.get_loader_version()
                        } else {
                            m.get_mc_version()
                        };
                        // Never replace a custom/selected value, including edits
                        // made after this request began.
                        let unchanged = {
                            let s = this.session();
                            (if loaders {
                                s.loader_edit
                            } else {
                                s.version_edit
                            }) == edit
                        };
                        if chosen.is_empty() && unchanged {
                            if let Some(first) = values.first() {
                                if loaders {
                                    m.set_loader_version(first.into());
                                } else {
                                    this.version(app, first);
                                }
                            }
                        }
                        if loaders {
                            m.set_loaders(strings(values));
                        } else {
                            m.set_versions(strings(values));
                        }
                    }
                    Err(_) => m.set_error(message(
                        app,
                        "Catalog unavailable. Enter an exact custom version.",
                    )),
                }
            });
        });
        if loaders {
            self.session().loaders_job = Some(job.abort_handle());
        } else {
            self.session().versions_job = Some(job.abort_handle());
        }
    }
    fn path(&self, app: &AppWindow, value: &str) {
        if busy(app) {
            return;
        }
        let mut s = self.session();
        s.cancel_inspection();
        s.path += 1;
        s.inspect += 1;
        s.pick += 1;
        let m = app.global::<ImportModel>();
        m.set_path(value.into());
        m.set_summary("".into());
        m.set_warnings(ModelRc::default());
        m.set_error("".into());
        m.set_inspecting(false);
        m.set_picking(false);
    }
    fn pick(&self, app: &AppWindow) {
        if !self.available(app)
            || app.global::<ImportModel>().get_picking()
            || app.global::<Nav>().get_current_screen() != "import"
        {
            return;
        }
        let (generation, request, path) = {
            let mut s = self.session();
            s.pick += 1;
            (s.import, s.pick, s.path)
        };
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        app.global::<ImportModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let result = (this.deps.picker)().await;
            this.ui(move |app, this| {
                let s = this.session();
                if s.import != generation
                    || s.pick != request
                    || s.path != path
                    || this.core.directory_epoch.load(Ordering::Acquire) != epoch
                    || app.global::<Nav>().get_current_screen() != "import"
                {
                    return;
                }
                drop(s);
                app.global::<ImportModel>().set_picking(false);
                if let Some(path) = result.filter(|_| this.available(app)) {
                    this.path(app, &path.to_string_lossy());
                }
            });
        });
    }
    fn inspect(&self, app: &AppWindow) {
        if !self.available(app)
            || app.global::<ImportModel>().get_inspecting()
            || app.global::<Nav>().get_current_screen() != "import"
        {
            return;
        }
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        let m = app.global::<ImportModel>();
        let path = PathBuf::from(m.get_path().as_str());
        let start_worker = {
            let mut s = self.session();
            s.cancel_inspection();
            s.inspect += 1;
            let cancel = Arc::new(AtomicBool::new(false));
            s.inspection_cancel = Some(cancel.clone());
            s.pending_inspection = Some(InspectionRequest {
                generation: s.import,
                request: s.inspect,
                path_revision: s.path,
                epoch,
                path,
                cancel,
            });
            if s.inspection_worker {
                false
            } else {
                s.inspection_worker = true;
                true
            }
        };
        m.set_inspecting(true);
        m.set_error("".into());
        m.set_summary("".into());
        if start_worker {
            let this = self.clone();
            tokio::spawn(async move {
                this.inspect_worker().await;
            });
        }
    }
    async fn inspect_worker(&self) {
        loop {
            let job = {
                let mut s = self.session();
                match s.pending_inspection.take() {
                    Some(job) => job,
                    None => {
                        s.inspection_worker = false;
                        return;
                    }
                }
            };
            if job.cancel.load(Ordering::Acquire) {
                continue;
            }
            let settings = self.core.settings.lock().await.clone();
            if job.cancel.load(Ordering::Acquire) {
                continue;
            }
            let path = job.path.clone();
            let cancel = job.cancel.clone();
            let Ok(ownership) = self.core.jobs.register(cancel.clone()) else {
                continue;
            };
            if self.core.directory_epoch.load(Ordering::Acquire) != job.epoch
                || self.core.quitting.load(Ordering::Acquire)
            {
                cancel.store(true, Ordering::Release);
            }
            // Runtime/window shutdown may drop the async driver while the
            // blocking reader is still alive. Its token, not its task/folder,
            // must be cancelled in that case.
            let mut lifetime = InspectionLifetime {
                cancel: job.cancel.clone(),
                armed: true,
            };
            let mut worker = tokio::task::spawn_blocking(move || {
                let _ownership = ownership;
                pack::prepare_cancellable(&path, &settings, &cancel).map(|p| p.inspection)
            });
            // Never abort a blocking reader: cancel its bounded chunk/planning
            // loops and retain single admission until it has actually stopped.
            let mut poll = tokio::time::interval(std::time::Duration::from_millis(50));
            let result = loop {
                tokio::select! {
                    result=&mut worker=>break result.unwrap_or_else(|_|Err("Pack inspection worker failed".into())),
                    _=poll.tick()=>if self.core.directory_epoch.load(Ordering::Acquire)!=job.epoch || self.core.quitting.load(Ordering::Acquire){job.cancel.store(true,Ordering::Release);}
                }
            };
            lifetime.armed = false;
            let this = self.clone();
            this.ui(move |app, this| {
                let mut s = this.session();
                if s.import != job.generation
                    || s.inspect != job.request
                    || s.path != job.path_revision
                    || !s
                        .inspection_cancel
                        .as_ref()
                        .is_some_and(|c| Arc::ptr_eq(c, &job.cancel))
                    || app.global::<Nav>().get_current_screen() != "import"
                {
                    return;
                }
                s.inspection_cancel = None;
                drop(s);
                let m = app.global::<ImportModel>();
                m.set_inspecting(false);
                if this.core.directory_epoch.load(Ordering::Acquire) != job.epoch {
                    m.set_error(message(app, "Settings changed; reopen the form"));
                    return;
                }
                match result {
                    Ok(info) => {
                        m.set_summary(
                            format!(
                                "{} · {} · {}{} · {} files",
                                info.pack_type,
                                info.core,
                                info.mc_version,
                                info.loader_version
                                    .map(|v| format!(" / {v}"))
                                    .unwrap_or_default(),
                                info.files
                            )
                            .into(),
                        );
                        m.set_warnings(localized_strings(app, info.warnings));
                    }
                    Err(e) => m.set_error(message(app, &e)),
                }
            });
        }
    }
    fn active(&self, app: &AppWindow, kind: Kind) -> Context {
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        self.session().active = Some(Active {
            id: id.clone(),
            cancel: cancel.clone(),
            kind,
        });
        match kind {
            Kind::Wizard => {
                let m = app.global::<WizardModel>();
                m.set_busy(true);
                m.set_cancelling(false);
                m.set_error("".into());
                m.set_job_id(id.clone().into());
                m.set_stage(message(app, "Preparing…"));
                m.set_percent(0);
                m.set_indeterminate(true);
            }
            Kind::Import => {
                let m = app.global::<ImportModel>();
                m.set_busy(true);
                m.set_cancelling(false);
                m.set_error("".into());
                m.set_job_id(id.clone().into());
                m.set_stage(message(app, "Preparing…"));
                m.set_percent(0);
                m.set_indeterminate(true);
            }
            Kind::Export => {
                let m = app.global::<ExportModel>();
                m.set_busy(true);
                m.set_cancelling(false);
                m.set_error("".into());
                m.set_job_id(id.clone().into());
                m.set_stage(message(app, "Exporting artifacts…"));
                m.set_percent(0);
                m.set_indeterminate(true);
            }
        }
        Context {
            id: id.clone(),
            cancel,
            expected_epoch: Some(self.core.directory_epoch.load(Ordering::Acquire)),
            sink: Arc::new(JobSink {
                controller: self.clone(),
                id,
                last_stage: Mutex::new(String::new()),
            }),
        }
    }
    fn accepted(&self, id: &str) -> bool {
        self.session().active.as_ref().is_some_and(|a| a.id == id)
    }
    fn submit(&self, app: &AppWindow, kind: Kind) {
        if !self.available(app) {
            return;
        }
        let error = |text: &str| {
            if kind == Kind::Wizard {
                app.global::<WizardModel>().set_error(message(app, text));
            } else {
                app.global::<ImportModel>().set_error(message(app, text));
            }
        };
        if app.global::<Nav>().get_current_screen()
            != if kind == Kind::Wizard {
                "wizard"
            } else {
                "import"
            }
        {
            return;
        }
        let opened_epoch = {
            let s = self.session();
            if kind == Kind::Wizard {
                s.wizard_epoch
            } else {
                s.import_epoch
            }
        };
        if self.core.directory_epoch.load(Ordering::Acquire) != opened_epoch {
            error("Settings changed; reopen the form");
            return;
        }
        let req = if kind == Kind::Wizard {
            let m = app.global::<WizardModel>();
            if !m.get_ready() || m.get_import_picking() {
                return;
            }
            let java = m.get_java_major().trim().parse();
            let min = m.get_min_ram().trim().parse();
            let max = m.get_max_ram().trim().parse();
            let (Ok(java), Ok(min), Ok(max)) = (java, min, max) else {
                error("Java and RAM must be integers");
                return;
            };
            let loader = m.get_loader_version().trim().to_string();
            let request = CreateServerRequest {
                name: m.get_name().to_string(),
                core: m.get_core().to_string(),
                mc_version: m.get_mc_version().trim().to_string(),
                loader_version: if catalog::needs_loader(&m.get_core()) {
                    Some(loader)
                } else {
                    None
                },
                java,
                java_path: None,
                min_ram: min,
                max_ram: max,
                accept_eula: m.get_accept_eula(),
                jvm_preset: None,
                jvm_args: None,
            };
            if let Err(e) = provision::validate_create(&request) {
                error(&e);
                return;
            }
            Ok(request)
        } else {
            let m = app.global::<ImportModel>();
            if !m.get_ready() || m.get_inspecting() || m.get_picking() {
                return;
            }
            let (Ok(java), Ok(min), Ok(max)) = (
                m.get_java_major().parse(),
                m.get_min_ram().trim().parse(),
                m.get_max_ram().trim().parse(),
            ) else {
                error("Java and RAM must be integers");
                return;
            };
            if ![8, 17, 21].contains(&java) {
                error("Import supports Java 21, 17 or 8");
                return;
            }
            if let Err(e) = provision::resources(java, min, max, m.get_accept_eula()) {
                error(&e);
                return;
            }
            Err(importer::ImportRequest {
                path: m.get_path().to_string(),
                name: Some(m.get_name().to_string()),
                java,
                min_ram: min,
                max_ram: max,
                accept_eula: m.get_accept_eula(),
            })
        };
        if kind == Kind::Wizard {
            self.suspend_catalogs(app);
        }
        let mut context = self.active(app, kind);
        context.expected_epoch = Some(opened_epoch);
        let id = context.id.clone();
        let this = self.clone();
        let epoch = opened_epoch;
        tokio::spawn(async move {
            let result = match req {
                Ok(req) => {
                    provision::create(this.core.clone(), req, this.deps.provision.clone(), context)
                        .await
                }
                Err(req) => {
                    provision::import(this.core.clone(), req, this.deps.provision.clone(), context)
                        .await
                }
            };
            // Refresh disk metadata before routing. The completed row must be
            // in ServersModel when the normal open-server handler runs.
            let inventory = if result.is_ok() {
                crate::bridge::scan_cards(&this.core).await.ok()
            } else {
                None
            };
            #[cfg(test)]
            this.core.provision_delivery.wait().await;
            this.ui(move |app, this| {
                if !this.accepted(&id) {
                    return;
                }
                if this.core.quitting.load(Ordering::Acquire) {
                    this.session().active = None;
                    return;
                }
                this.session().active = None;
                if kind == Kind::Wizard {
                    let m = app.global::<WizardModel>();
                    m.set_busy(false);
                    m.set_cancelling(false);
                    m.set_indeterminate(false);
                } else {
                    let m = app.global::<ImportModel>();
                    m.set_busy(false);
                    m.set_cancelling(false);
                    m.set_indeterminate(false);
                }
                match result {
                    Ok(meta) => {
                        if this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                            return;
                        }
                        if kind == Kind::Wizard {
                            let m = app.global::<WizardModel>();
                            m.set_result_id(meta.id.clone().into());
                            m.set_percent(100);
                            m.set_stage(message(app, "Done"));
                        } else {
                            let m = app.global::<ImportModel>();
                            m.set_result_id(meta.id.clone().into());
                            m.set_percent(100);
                            m.set_stage(message(app, "Done"));
                            m.set_warnings(localized_strings(app, meta.warnings.clone()));
                        }
                        let published = inventory.is_some_and(|snapshot| {
                            crate::bridge::publish_created_cards(app, &this.core, snapshot)
                        });
                        if published
                            && app
                                .global::<ServersModel>()
                                .get_items()
                                .iter()
                                .any(|r| r.id == meta.id)
                        {
                            for warning in meta.warnings.iter().take(3) {
                                app.global::<ToastsModel>()
                                    .invoke_push(message(app, warning), "info".into());
                            }
                            app.global::<ServersModel>()
                                .invoke_open_server(meta.id.into());
                        }
                    }
                    Err(e) => error_for(app, kind, &e),
                }
            });
        });
    }
    fn cancel(&self, app: &AppWindow, kind: Kind) {
        if let Some(active) = self.session().active.as_ref().filter(|a| a.kind == kind) {
            active.cancel.store(true, Ordering::Release);
            match kind {
                Kind::Wizard => app.global::<WizardModel>().set_cancelling(true),
                Kind::Import => app.global::<ImportModel>().set_cancelling(true),
                Kind::Export => app.global::<ExportModel>().set_cancelling(true),
            }
        }
    }
    fn export(&self, app: &AppWindow, id: &str) {
        if !self.available(app)
            || app.global::<Nav>().get_current_screen() != "server"
            || app.global::<crate::ServerView>().get_active_tab() != "config"
            || app.global::<crate::ConfigModel>().get_server_id() != id
            || !app.global::<crate::ConfigModel>().get_ready()
        {
            return;
        }
        if let Err(e) = runtime::valid_id(id) {
            error_for(app, Kind::Export, &e);
            return;
        }
        if self.core.directory_epoch.load(Ordering::Acquire) != self.session().export_epoch {
            error_for(app, Kind::Export, "Settings changed; reopen the form");
            return;
        }
        let m = app.global::<ExportModel>();
        m.set_server_id(id.into());
        m.set_result_path("".into());
        m.set_result_name("".into());
        m.set_files(0);
        m.set_warnings(ModelRc::default());
        let mut context = self.active(app, Kind::Export);
        context.expected_epoch = Some(self.session().export_epoch);
        let job_id = context.id.clone();
        let id = id.to_string();
        let this = self.clone();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let epoch = context
                .expected_epoch
                .unwrap_or_else(|| this.core.directory_epoch.load(Ordering::Acquire));
            let result = async {
                let ownership=this.core.jobs.register(context.cancel.clone())?;
                let operation = runtime::reserve(&this.core.process, &settings, &id, false).await?;
                let running=this.core.process.running.lock().await.contains_key(&id);
                let core = this.core.clone();
                let id2 = id.clone();
                tokio::task::spawn_blocking(move || {
                    let _ownership=ownership;
                    let _operation = operation;
                    if core.directory_epoch.load(Ordering::Acquire) != epoch {
                        return Err("Settings changed; retry export".into());
                    }
                    let meta = manager::find_server(&settings, &id2)?;
                    if meta.id != id2 {
                        return Err("Server identity changed".into());
                    }
                    let mut result=crate::services::server::export::export_mrpack_with_progress(
                        &settings.server_folder(&id2),
                        &meta,
                        &settings.servers_dir(),
                        &context.cancel,
                        &|received,total|{context.sink.progress(&format!("job:{}:export",context.id),received,total,if total>0{received as f64/total as f64*100.}else{0.});},
                    )?;
                    if running{result.warnings.push("Running server: export fails if an artifact changes; stop it for a consistent snapshot".into());}
                    Ok::<_,String>(result)
                })
                .await
                .map_err(|_| "Export worker failed".to_string())?
            }
            .await;
            this.ui(move |app, this| {
                if !this.accepted(&job_id) {
                    return;
                }
                this.session().active = None;
                let m = app.global::<ExportModel>();
                m.set_busy(false);
                m.set_cancelling(false);
                m.set_indeterminate(false);
                if this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    m.set_error(message(app, "Settings changed; reopen the form"));
                    return;
                }
                match result {
                    Ok(r) => {
                        m.set_stage(message(app, "Done"));
                        m.set_percent(100);
                        m.set_result_path(r.path.into());
                        m.set_result_name(r.name.into());
                        m.set_files(r.files.min(i32::MAX as usize) as i32);
                        m.set_warnings(localized_strings(app, r.warnings));
                    }
                    Err(e) => m.set_error(message(app, &e)),
                }
            });
        });
    }
    fn progress(&self, id: &str, stage: Option<String>, progress: Option<(u64, u64, f64)>) {
        if !self.accepted(id) {
            return;
        }
        let id = id.to_string();
        self.ui(move |app, this| {
            let active = this.session().active.clone();
            let Some(active) = active.filter(|a| a.id == id) else {
                return;
            };
            let (percent, indeterminate) = progress
                .map(|(_, total, p)| {
                    (
                        (if p.is_finite() { p.clamp(0., 100.) } else { 0. }) as i32,
                        total == 0,
                    )
                })
                .unwrap_or((0, true));
            match active.kind {
                Kind::Wizard => {
                    let m = app.global::<WizardModel>();
                    if let Some(s) = stage {
                        m.set_stage(message(app, &s));
                    }
                    m.set_percent(percent);
                    m.set_indeterminate(indeterminate);
                }
                Kind::Import => {
                    let m = app.global::<ImportModel>();
                    if let Some(s) = stage {
                        m.set_stage(message(app, &s));
                    }
                    m.set_percent(percent);
                    m.set_indeterminate(indeterminate);
                }
                Kind::Export => {
                    let m = app.global::<ExportModel>();
                    if let Some(s) = stage {
                        m.set_stage(message(app, &s));
                    }
                    m.set_percent(percent);
                    m.set_indeterminate(indeterminate);
                }
            }
        });
    }
}
fn error_for(app: &AppWindow, kind: Kind, text: &str) {
    match kind {
        Kind::Wizard => app.global::<WizardModel>().set_error(message(app, text)),
        Kind::Import => app.global::<ImportModel>().set_error(message(app, text)),
        Kind::Export => app.global::<ExportModel>().set_error(message(app, text)),
    }
}
struct JobSink {
    controller: Controller,
    id: String,
    last_stage: Mutex<String>,
}
impl EventSink for JobSink {
    fn status(&self, _: &str, _: &str, _: Option<i32>) {}
    fn console_line(&self, _: &str, _: String) {}
    fn players(&self, _: &str, _: Vec<String>, _: i32) {}
    fn exit(&self, _: &str, _: Option<i32>) {}
    fn metrics(&self, _: crate::services::server::metrics::ServerMetrics) {}
    fn stage(&self, id: &str, stage: &str) {
        if id == self.id {
            let mut last = self
                .last_stage
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *last == stage {
                return;
            }
            *last = stage.to_string();
            drop(last);
            self.controller.progress(&self.id, Some(stage.into()), None);
        }
    }
    fn import_stage(&self, id: &str, stage: &str) {
        self.stage(id, stage);
    }
    fn progress(&self, key: &str, received: u64, total: u64, percent: f64) {
        if key.starts_with(&format!("job:{}:", self.id)) {
            self.controller
                .progress(&self.id, None, Some((received, total, percent)));
        }
    }
}
pub(crate) fn connect(app: &AppWindow, core: Arc<CoreState>, deps: Dependencies) -> Controller {
    let this = Controller {
        weak: app.as_weak(),
        core,
        deps,
        data: Default::default(),
        owner: true,
    };
    app.global::<Nav>().on_wizard_suspended({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.suspend_catalogs(&app);
            }
        }
    });
    app.global::<WizardModel>().on_suspend_catalogs({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.suspend_catalogs(&app);
            }
        }
    });
    app.global::<WizardModel>().on_open({
        let c = this.clone();
        move |core| {
            if let Some(app) = c.weak.upgrade() {
                c.open(&app, Kind::Wizard, &core);
            }
        }
    });
    app.global::<ImportModel>().on_open({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.open(&app, Kind::Import, "");
            }
        }
    });
    app.global::<WizardModel>().on_back({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.back(&app, Kind::Wizard);
            }
        }
    });
    app.global::<WizardModel>().on_pick_import({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.wizard_pick(&app);
            }
        }
    });
    app.global::<WizardModel>().on_suspend_import_picker({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.suspend_wizard_pick(&app);
            }
        }
    });
    app.global::<ImportModel>().on_back({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.back(&app, Kind::Import);
            }
        }
    });
    app.global::<WizardModel>().on_core_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                c.core(&app, &v);
            }
        }
    });
    app.global::<WizardModel>().on_version_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                c.version(&app, &v);
            }
        }
    });
    app.global::<WizardModel>().on_loader_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                if !busy(&app) {
                    c.session().loader_edit += 1;
                    app.global::<WizardModel>().set_loader_version(v);
                }
            }
        }
    });
    app.global::<WizardModel>().on_java_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                if !busy(&app) {
                    let m = app.global::<WizardModel>();
                    m.set_java_major(v);
                    m.set_java_touched(true);
                }
            }
        }
    });
    app.global::<WizardModel>().on_snapshots_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                let m = app.global::<WizardModel>();
                if !busy(&app) && matches!(m.get_core().as_str(), "vanilla" | "fabric" | "quilt") {
                    if m.get_include_snapshots() == v {
                        return;
                    }
                    c.suspend_catalogs(&app);
                    m.set_include_snapshots(v);
                    m.set_versions(ModelRc::default());
                    m.set_loaders(ModelRc::default());
                    m.set_error("".into());
                    c.catalog(&app, false);
                    if catalog::needs_loader(&m.get_core()) && provision::token(&m.get_mc_version())
                    {
                        c.catalog(&app, true);
                    }
                }
            }
        }
    });
    app.global::<WizardModel>().on_load_versions({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.catalog(&app, false);
            }
        }
    });
    app.global::<WizardModel>().on_load_loaders({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.catalog(&app, true);
            }
        }
    });
    app.global::<ImportModel>().on_path_edited({
        let c = this.clone();
        move |v| {
            if let Some(app) = c.weak.upgrade() {
                c.path(&app, &v);
            }
        }
    });
    app.global::<ImportModel>().on_pick_file({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.pick(&app);
            }
        }
    });
    app.global::<ImportModel>().on_inspect({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.inspect(&app);
            }
        }
    });
    app.global::<WizardModel>().on_submit({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.submit(&app, Kind::Wizard);
            }
        }
    });
    app.global::<ImportModel>().on_submit({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.submit(&app, Kind::Import);
            }
        }
    });
    app.global::<WizardModel>().on_cancel_job({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.cancel(&app, Kind::Wizard);
            }
        }
    });
    app.global::<ImportModel>().on_cancel_job({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.cancel(&app, Kind::Import);
            }
        }
    });
    app.global::<ExportModel>().on_open({
        let c = this.clone();
        move |id| {
            if let Some(app) = c.weak.upgrade() {
                if !busy(&app) {
                    let old_epoch = c.session().export_epoch;
                    let epoch = c.core.directory_epoch.load(Ordering::Acquire);
                    c.session().export_epoch = epoch;
                    let m = app.global::<ExportModel>();
                    if m.get_server_id() != id || old_epoch != epoch {
                        m.set_server_id(id);
                        m.set_result_path("".into());
                        m.set_result_name("".into());
                        m.set_error("".into());
                        m.set_stage("".into());
                        m.set_files(0);
                        m.set_warnings(ModelRc::default());
                    }
                }
            }
        }
    });
    app.global::<ExportModel>().on_export({
        let c = this.clone();
        move |id| {
            if let Some(app) = c.weak.upgrade() {
                c.export(&app, &id);
            }
        }
    });
    app.global::<ExportModel>().on_cancel_job({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.cancel(&app, Kind::Export);
            }
        }
    });
    app.global::<ExportModel>().on_clear_result({
        let c = this.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                if !busy(&app) {
                    let m = app.global::<ExportModel>();
                    m.set_result_path("".into());
                    m.set_result_name("".into());
                    m.set_error("".into());
                    m.set_files(0);
                    m.set_warnings(ModelRc::default());
                }
            }
        }
    });
    this
}

#[cfg(test)]
pub(crate) mod tests;
