//! Production Settings wiring. No ticks refresh a draft. All filesystem,
//! discovery and portal work runs on the runtime, never in a UI callback.
use crate::{
    app_core::CoreState,
    services::{
        autostart::{Autostart, NativeAutostart},
        server::java::{self, JavaInstall},
        settings::{CustomTheme, Settings},
        theme,
    },
    AppWindow, JavaInstallItem, JavaOverrideItem, Nav, SettingsModel, Theme, ToastsModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
};

pub(crate) type Job<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// Reusable discovery/picker seams for Launch and isolated production tests.
#[derive(Clone)]
pub(crate) struct SettingsDependencies {
    pub path: PathBuf,
    pub autostart: Arc<dyn Autostart>,
    pub discover: Arc<dyn Fn() -> Job<Vec<JavaInstall>> + Send + Sync>,
    pub pick_folder: Arc<dyn Fn(String) -> Job<Option<String>> + Send + Sync>,
}
impl Default for SettingsDependencies {
    fn default() -> Self {
        Self {
            path: crate::services::utils::paths::settings_file(),
            autostart: Arc::new(NativeAutostart),
            discover: Arc::new(|| Box::pin(java::detect())),
            pick_folder: Arc::new(|directory| {
                Box::pin(async move {
                    rfd::AsyncFileDialog::new()
                        .set_directory(directory)
                        .pick_folder()
                        .await
                        .map(|f| f.path().to_string_lossy().into_owned())
                })
            }),
        }
    }
}
struct Session {
    committed: Settings,
    generation: u64,
    revision: u64,
    autostart: Option<bool>,
    ready: bool,
}
type Shared = Arc<Mutex<Session>>;
fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Session> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn connect(app: &AppWindow, core: Arc<CoreState>, deps: SettingsDependencies) {
    // Initial core is unlocked in run(); an asynchronous fallback also handles
    // callers attaching a window while another operation owns the lock.
    let initial = core.settings.try_lock().ok().map(|s| s.clone());
    let shared = Arc::new(Mutex::new(Session {
        committed: initial.clone().unwrap_or_default(),
        generation: 0,
        revision: 0,
        autostart: None,
        ready: false,
    }));
    if let Some(settings) = initial {
        populate(app, &settings);
        preview(app, &settings);
    } else {
        let core = core.clone();
        let weak = app.as_weak();
        let shared = shared.clone();
        tokio::spawn(async move {
            let settings = core.settings.lock().await.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                let mut session = lock(&shared);
                if session.generation == 0 && session.revision == 0 {
                    session.committed = settings.clone();
                    populate(&app, &settings);
                    preview(&app, &settings);
                }
            });
        });
    }
    app.global::<SettingsModel>().on_open({
        let weak = app.as_weak();
        let shared = shared.clone();
        let core = core.clone();
        let deps = deps.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            if crate::provision_view::busy(&app) {
                return;
            }
            let m = app.global::<SettingsModel>();
            if m.get_saving() {
                return;
            }
            let generation = {
                let mut s = lock(&shared);
                s.generation += 1;
                s.revision = 0;
                s.autostart = None;
                s.ready = false;
                s.generation
            };
            m.set_loading(true);
            m.set_error("".into());
            m.set_dirty(false);
            m.set_scanning(false);
            m.set_picking(false);
            m.set_autostart_known(false);
            m.set_query("".into());
            m.set_category("all".into());
            filter(&app);
            app.global::<Nav>().set_current_screen("settings".into());
            let core = core.clone();
            let deps = deps.clone();
            let weak = weak.clone();
            let shared = shared.clone();
            tokio::spawn(async move {
                let settings = core.settings.lock().await.clone();
                let autostart = tokio::task::spawn_blocking(move || deps.autostart.is_enabled())
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut session = lock(&shared);
                    if session.generation != generation {
                        return;
                    }
                    session.committed = settings.clone();
                    session.autostart = autostart.as_ref().ok().copied();
                    let m = app.global::<SettingsModel>();
                    // No draft callbacks are admitted before this baseline.
                    // Always initialize OS state independently of revision:
                    // an unrelated field must never turn existing startup off.
                    populate(&app, &settings);
                    preview(&app, &settings);
                    m.set_autostart(autostart.as_ref().copied().unwrap_or(false));
                    session.ready = true;
                    m.set_loading(false);
                    m.set_autostart_known(autostart.is_ok());
                    if let Err(error) = autostart {
                        m.set_error(
                            localize_error(&app, "Cannot read login startup state: {0}", &error)
                                .into(),
                        );
                    }
                });
            });
        }
    });
    app.global::<SettingsModel>().on_back({
        let weak = app.as_weak();
        let shared = shared.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            let m = app.global::<SettingsModel>();
            if m.get_saving() {
                return;
            }
            let settings = {
                let mut s = lock(&shared);
                s.generation += 1;
                s.revision = 0;
                s.ready = false;
                s.committed.clone()
            };
            preview(&app, &settings);
            populate(&app, &settings);
            m.set_error("".into());
            m.set_dirty(false);
            m.set_loading(false);
            m.set_scanning(false);
            m.set_picking(false);
            app.global::<Nav>().set_current_screen("servers".into());
        }
    });
    app.global::<SettingsModel>().on_edited({
        let weak = app.as_weak();
        let shared = shared.clone();
        move || {
            if let Some(app) = weak.upgrade() {
                changed(&app, &shared);
            }
        }
    });
    app.global::<SettingsModel>().on_filter({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                filter(&app);
            }
        }
    });
    app.global::<SettingsModel>().on_select_theme({
        let weak = app.as_weak();
        let shared = shared.clone();
        move |id| {
            if let Some(app) = weak.upgrade() {
                if !lock(&shared).ready {
                    return;
                }
                app.global::<SettingsModel>().set_theme(id);
                changed(&app, &shared);
            }
        }
    });
    app.global::<SettingsModel>().on_select_language({
        let weak = app.as_weak();
        let shared = shared.clone();
        move |id| {
            if let Some(app) = weak.upgrade() {
                if !lock(&shared).ready {
                    return;
                }
                app.global::<SettingsModel>().set_lang(id);
                changed(&app, &shared);
            }
        }
    });
    app.global::<SettingsModel>().on_set_autostart({
        let weak = app.as_weak();
        let shared = shared.clone();
        move |enabled| {
            if let Some(app) = weak.upgrade() {
                if lock(&shared).ready && app.global::<SettingsModel>().get_autostart_known() {
                    app.global::<SettingsModel>().set_autostart(enabled);
                    changed(&app, &shared);
                }
            }
        }
    });
    app.global::<SettingsModel>().on_reset_custom({
        let weak = app.as_weak();
        let shared = shared.clone();
        move || {
            if let Some(app) = weak.upgrade() {
                if !lock(&shared).ready {
                    return;
                }
                populate_custom(&app, &CustomTheme::default());
                changed(&app, &shared);
            }
        }
    });
    app.global::<SettingsModel>().on_add_override({
        let weak = app.as_weak();
        let shared = shared.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            let m = app.global::<SettingsModel>();
            if !lock(&shared).ready {
                return;
            }
            let major = m
                .get_override_major()
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=999).contains(n));
            let path = m.get_override_path().trim().to_string();
            let Some(major) =
                major.filter(|_| !path.is_empty() && !path.contains(['\0', '\n', '\r']))
            else {
                m.set_error(
                    translate(
                        &app,
                        "Java override requires a major version (1–999) and executable path",
                    )
                    .into(),
                );
                return;
            };
            let mut rows = m
                .get_java_overrides()
                .iter()
                .filter(|r| r.major.as_str() != major.to_string())
                .collect::<Vec<_>>();
            rows.push(JavaOverrideItem {
                major: major.to_string().into(),
                path: path.into(),
            });
            rows.sort_by_key(|r| r.major.parse::<u32>().unwrap_or(0));
            m.set_java_overrides(ModelRc::new(VecModel::from(rows)));
            m.set_override_path("".into());
            changed(&app, &shared);
        }
    });
    app.global::<SettingsModel>().on_remove_override({
        let weak = app.as_weak();
        let shared = shared.clone();
        move |major| {
            if let Some(app) = weak.upgrade() {
                if !lock(&shared).ready {
                    return;
                }
                let m = app.global::<SettingsModel>();
                let rows = m
                    .get_java_overrides()
                    .iter()
                    .filter(|r| r.major != major)
                    .collect::<Vec<_>>();
                m.set_java_overrides(ModelRc::new(VecModel::from(rows)));
                changed(&app, &shared);
            }
        }
    });
    app.global::<SettingsModel>().on_rescan({
        let weak = app.as_weak();
        let shared = shared.clone();
        let deps = deps.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            let m = app.global::<SettingsModel>();
            if !lock(&shared).ready || m.get_scanning() {
                return;
            }
            m.set_scanning(true);
            let generation = lock(&shared).generation;
            let shared = shared.clone();
            let weak = weak.clone();
            let discover = deps.discover.clone();
            tokio::spawn(async move {
                let rows = discover().await;
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if lock(&shared).generation != generation {
                        return;
                    }
                    let m = app.global::<SettingsModel>();
                    m.set_scanning(false);
                    m.set_java_installs(ModelRc::new(VecModel::from(
                        rows.into_iter()
                            .map(|j| JavaInstallItem {
                                major: i32::try_from(j.major).unwrap_or(i32::MAX),
                                path: j.path.into(),
                                vendor: j.vendor.into(),
                                source: j.source.into(),
                            })
                            .collect::<Vec<_>>(),
                    )));
                });
            });
        }
    });
    app.global::<SettingsModel>().on_pick_directory({
        let weak = app.as_weak();
        let shared = shared.clone();
        let deps = deps.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            let m = app.global::<SettingsModel>();
            if !lock(&shared).ready || m.get_picking() {
                return;
            }
            m.set_picking(true);
            let (generation, revision) = {
                let s = lock(&shared);
                (s.generation, s.revision)
            };
            let directory = m.get_servers_dir().to_string();
            let shared = shared.clone();
            let weak = weak.clone();
            let pick = deps.pick_folder.clone();
            tokio::spawn(async move {
                let path = pick(directory).await;
                let _ = weak.upgrade_in_event_loop(move |app| {
                    {
                        let s = lock(&shared);
                        if s.generation != generation {
                            return;
                        }
                        app.global::<SettingsModel>().set_picking(false);
                        if s.revision != revision {
                            return;
                        }
                    }
                    if let Some(path) = path {
                        app.global::<SettingsModel>().set_servers_dir(path.into());
                        changed(&app, &shared);
                    }
                });
            });
        }
    });
    app.global::<SettingsModel>().on_save({
        let weak = app.as_weak();
        let shared = shared.clone();
        let core = core.clone();
        let deps = deps.clone();
        move || {
            let Some(app) = weak.upgrade() else { return };
            let m = app.global::<SettingsModel>();
            if !lock(&shared).ready || m.get_saving() || m.get_loading() {
                return;
            }
            let (generation, revision, base, old_autostart) = {
                let s = lock(&shared);
                (s.generation, s.revision, s.committed.clone(), s.autostart)
            };
            let draft = match read_draft(&app, base).and_then(Settings::validated) {
                Ok(s) => s,
                Err(error) => {
                    m.set_error(translate(&app, &error).into());
                    return;
                }
            };
            m.set_saving(true);
            m.set_error("".into());
            let desired_autostart = m.get_autostart();
            let core = core.clone();
            let deps = deps.clone();
            let shared = shared.clone();
            let weak = weak.clone();
            tokio::spawn(async move {
                let result =
                    save_draft(&core, &deps, draft, old_autostart, desired_autostart).await;
                // A rollback can itself fail (permissions/OS failure). Re-read
                // the actual state, so the next explicit edit can repair it
                // rather than trusting an obsolete pre-save baseline.
                let observed = if result.is_err() {
                    let autostart = deps.autostart.clone();
                    Some(
                        tokio::task::spawn_blocking(move || autostart.is_enabled())
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r),
                    )
                } else {
                    None
                };
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = lock(&shared);
                    let m = app.global::<SettingsModel>();
                    m.set_saving(false);
                    match result {
                        Ok(settings) => {
                            app.global::<crate::DesktopModel>()
                                .invoke_preferences_changed();
                            s.committed = settings.clone();
                            if old_autostart.is_some() {
                                s.autostart = Some(desired_autostart);
                            }
                            if s.generation == generation && s.revision == revision {
                                populate(&app, &settings);
                                preview(&app, &settings);
                                m.set_dirty(false);
                            }
                            // A newer edit stays on screen and will be the next save.
                            app.global::<ToastsModel>().invoke_push(
                                translate(&app, "Settings saved").into(),
                                "success".into(),
                            );
                        }
                        Err(error) => {
                            if s.generation == generation {
                                if let Some(observed) = observed {
                                    s.autostart = observed.ok();
                                    m.set_autostart_known(s.autostart.is_some());
                                }
                                m.set_error(
                                    localize_error(&app, "Could not save settings: {0}", &error)
                                        .into(),
                                );
                            }
                        }
                    }
                });
            });
        }
    });
    app.global::<SettingsModel>().on_open_curseforge({
        let weak = app.as_weak();
        let shared = shared.clone();
        move || {
            if !lock(&shared).ready {
                return;
            }
            let weak = weak.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(error) = crate::services::platform::open_curseforge() {
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        app.global::<SettingsModel>().set_error(
                            localize_error(&app, "Could not open CurseForge: {0}", &error).into(),
                        );
                    });
                }
            });
        }
    });
}

/// Commit only after successful persistence. Holding settings through the I/O
/// serializes saves. Directory changes are refused while a process is tracked.
async fn save_draft(
    core: &CoreState,
    deps: &SettingsDependencies,
    draft: Settings,
    old_autostart: Option<bool>,
    desired: bool,
) -> Result<Settings, String> {
    crate::app_core::save_settings(
        core,
        deps.path.clone(),
        deps.autostart.clone(),
        draft,
        old_autostart,
        desired,
    )
    .await
}

fn changed(app: &AppWindow, shared: &Shared) {
    let base = {
        let mut s = lock(shared);
        if !s.ready {
            return;
        }
        s.revision += 1;
        s.committed.clone()
    };
    let m = app.global::<SettingsModel>();
    m.set_dirty(true);
    m.set_error("".into());
    // Numeric validation should not prevent live language/theme previews.
    let mut settings = base;
    settings.lang = m.get_lang().into();
    settings.theme = m.get_theme().into();
    settings.custom_theme = Some(read_custom(app));
    preview(app, &settings);
}
fn filter(app: &AppWindow) {
    let m = app.global::<SettingsModel>();
    let cat = m.get_category();
    let query = m.get_query().trim().to_lowercase();
    let show = |id: &str, terms: &str| {
        (cat == "all" || cat == id) && (query.is_empty() || terms.to_lowercase().contains(&query))
    };
    m.set_show_general(show(
        "general",
        "general language english russian язык общий русский английский",
    ));
    m.set_show_servers(show("servers","servers directory folder defaults ram memory curseforge api console папка каталог сервер память ключ консоль"));
    m.set_show_java(show(
        "java",
        "java jvm major overrides executable джава версия путь",
    ));
    m.set_show_interface(show("interface","interface ui scale theme tray palette autostart startup интерфейс тема масштаб трей палитра автозапуск"));
    m.set_show_notifications(show("notifications","notifications notify desktop start stop crash backup уведомления запуск остановка сбой резерв"));
}
fn populate(app: &AppWindow, s: &Settings) {
    let m = app.global::<SettingsModel>();
    m.set_servers_dir(s.servers_dir.clone().into());
    m.set_min_ram(s.min_ram_default.to_string().into());
    m.set_max_ram(s.max_ram_default.to_string().into());
    m.set_console_max_lines(s.console_max_lines.to_string().into());
    m.set_ui_scale(s.ui_scale.to_string().into());
    m.set_api_key(s.curseforge_api_key.clone().unwrap_or_default().into());
    m.set_lang(s.lang.clone().into());
    m.set_theme(s.theme.clone().into());
    m.set_tray_enabled(s.tray_enabled);
    m.set_notify_desktop(s.notify_desktop);
    m.set_notify_on_start(s.notify_on_start);
    m.set_notify_on_stop(s.notify_on_stop);
    m.set_notify_on_crash(s.notify_on_crash);
    m.set_notify_on_backup(s.notify_on_backup);
    m.set_java_overrides(ModelRc::new(VecModel::from(
        s.java_overrides
            .iter()
            .map(|(major, path)| JavaOverrideItem {
                major: major.to_string().into(),
                path: path.clone().into(),
            })
            .collect::<Vec<_>>(),
    )));
    m.set_override_major("21".into());
    m.set_override_path("".into());
    populate_custom(app, &s.custom_theme.clone().unwrap_or_default());
}
fn populate_custom(app: &AppWindow, c: &CustomTheme) {
    let m = app.global::<SettingsModel>();
    m.set_custom_surface0(c.surface0.clone().into());
    m.set_custom_surface1(c.surface1.clone().into());
    m.set_custom_surface2(c.surface2.clone().into());
    m.set_custom_surface3(c.surface3.clone().into());
    m.set_custom_edge(c.edge.clone().into());
    m.set_custom_fg(c.fg.clone().into());
    m.set_custom_fg_dim(c.fg_dim.clone().into());
    m.set_custom_brand(c.brand.clone().into());
    m.set_custom_accent(c.accent.clone().into());
    m.set_custom_magenta(c.magenta.clone().into());
}
fn read_custom(app: &AppWindow) -> CustomTheme {
    let m = app.global::<SettingsModel>();
    CustomTheme {
        surface0: m.get_custom_surface0().into(),
        surface1: m.get_custom_surface1().into(),
        surface2: m.get_custom_surface2().into(),
        surface3: m.get_custom_surface3().into(),
        edge: m.get_custom_edge().into(),
        fg: m.get_custom_fg().into(),
        fg_dim: m.get_custom_fg_dim().into(),
        brand: m.get_custom_brand().into(),
        accent: m.get_custom_accent().into(),
        magenta: m.get_custom_magenta().into(),
    }
}
fn read_draft(app: &AppWindow, mut s: Settings) -> Result<Settings, String> {
    let m = app.global::<SettingsModel>();
    s.servers_dir = m.get_servers_dir().into();
    s.min_ram_default = m
        .get_min_ram()
        .trim()
        .parse()
        .map_err(|_| "RAM must be an integer number of MB")?;
    s.max_ram_default = m
        .get_max_ram()
        .trim()
        .parse()
        .map_err(|_| "RAM must be an integer number of MB")?;
    s.ui_scale = m
        .get_ui_scale()
        .parse()
        .map_err(|_| "UI scale must be between 50 and 300 percent")?;
    s.console_max_lines = m
        .get_console_max_lines()
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("Console buffer lines must be a positive integer")?;
    s.curseforge_api_key = Some(m.get_api_key().into());
    s.lang = m.get_lang().into();
    s.theme = m.get_theme().into();
    s.custom_theme = Some(read_custom(app));
    s.tray_enabled = m.get_tray_enabled();
    s.notify_desktop = m.get_notify_desktop();
    s.notify_on_start = m.get_notify_on_start();
    s.notify_on_stop = m.get_notify_on_stop();
    s.notify_on_crash = m.get_notify_on_crash();
    s.notify_on_backup = m.get_notify_on_backup();
    s.java_overrides.clear();
    for row in m.get_java_overrides().iter() {
        let major = row
            .major
            .parse()
            .map_err(|_| "Java override requires a major version (1–999) and executable path")?;
        s.java_overrides.insert(major, row.path.into());
    }
    Ok(s)
}
fn preview(app: &AppWindow, s: &Settings) {
    let colors = theme::palette(s).map(|hex| {
        u32::from_str_radix(&hex[1..], 16)
            .map(|rgb| slint::Color::from_argb_encoded(0xff000000 | rgb))
            .unwrap_or_default()
    });
    let t = app.global::<Theme>();
    t.set_theme_id(
        if theme::IDS.contains(&s.theme.as_str()) {
            s.theme.clone()
        } else {
            "dark".into()
        }
        .into(),
    );
    t.set_surface0(colors[0]);
    t.set_surface1(colors[1]);
    t.set_surface2(colors[2]);
    t.set_surface3(colors[3]);
    t.set_edge(colors[4]);
    t.set_fg(colors[5]);
    t.set_fg_dim(colors[6]);
    t.set_brand(colors[7]);
    t.set_accent(colors[8]);
    t.set_magenta(colors[9]);
    let _ = slint::select_bundled_translation(if s.lang == "ru" { "ru" } else { "en" });
}

// Backend error details are kept as one placeholder, never assembled from
// translated fragments. Filesystem details remain the OS's own language.
fn localize_error(app: &AppWindow, template: &str, detail: &str) -> String {
    translate(app, template).replace("{0}", &translate(app, detail))
}
pub(crate) fn translate(app: &AppWindow, text: &str) -> String {
    // Rust-side messages share the same checked-in gettext source as @tr.
    // select_bundled_translation covers Slint; Rust uses this generated table
    // because Slint's public Rust API has no arbitrary-domain gettext lookup.
    crate::translations::message(text, app.global::<SettingsModel>().get_lang() == "ru").into()
}

// This production-chain fixture uses a Unix shell and desktop autostart file.
// Keep its platform scope aligned with the server_view::tests caller.
#[cfg(all(test, unix))]
pub(crate) mod tests;
