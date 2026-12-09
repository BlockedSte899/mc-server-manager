//! Slint ⇄ services bridge (stage 2).
//!
//! One [`connect`] call per window wires the two directions:
//!
//! * **events → UI**: a [`ChannelSink`] (returned as the [`SharedSink`] every
//!   background task receives) is drained by a tokio dispatcher task which
//!   forwards each [`SinkEvent`] onto the Slint UI thread via
//!   [`slint::invoke_from_event_loop`], where it mutates the `ServersModel`
//!   rows / pushes toasts.
//! * **UI → actions**: the `ServersModel` callbacks (`start`, `stop`,
//!   `restart`, `delete`) spawn tokio tasks that call the same service
//!   functions the old Tauri commands used. The tokio context is entered for
//!   the whole event loop (see `run()` in `lib.rs`), so spawning from the UI
//!   thread is safe.
//!
//! A 4 s refresh timer rebuilds the whole card model (statuses, player
//! counts, cached metrics, decoded icons). Between ticks live events patch
//! individual rows. Two caches make the refresh cheap: live metrics per
//! server (so a rebuild never loses the latest cpu/ram reading) and decoded
//! server thumbnails keyed by file stamp, with an aggregate pixel budget.
//!
//! The returned [`Bridge`] keeps the timer alive: a dropped Slint timer
//! stops firing, so `run()` must hold it until after the event loop ends.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, VecModel, Weak};

use crate::app_core::CoreState;
use crate::services::events::{ChannelSink, SharedSink, SinkEvent};
use crate::services::server::manager;
use crate::services::server::process::{self, StatusInfo};
use crate::{AppWindow, ServerItem, ToastItem};

/// Bytes per MiB, for `mem_bytes → mem_used_mib` conversion.
const MIB: u64 = 1_048_576;
/// Toast auto-hide delay (from the UI contract comment on `ToastsModel.push`).
const TOAST_HIDE_AFTER: Duration = Duration::from_millis(4500);
/// Maximum toasts visible at once (older ones are dropped).
const TOAST_LIMIT: usize = 5;
/// How often the card model is rebuilt from scratch.
const REFRESH_INTERVAL: Duration = Duration::from_secs(4);

/// Keeps the stage-2 wiring alive for as long as the Slint event loop runs.
/// The periodic refresh timer stops firing once this is dropped, so `run()`
/// must hold the handle until after `run_event_loop` returns.
pub struct Bridge {
    _console_presentation: Option<crate::console_presentation::Presentation>,
    _logs_presentation: Option<crate::console_presentation::Presentation>,
    _timer: slint::Timer,
    _logs_timer: slint::Timer,
    _server_view: crate::server_view::ServerBridge,
    _files_view: crate::files_view::FilesController,
    _worlds_view: crate::worlds_view::WorldsController,
    _worlds_timer: slint::Timer,
    _mods_view: crate::mods_view::ModsController,
    _mods_timer: slint::Timer,
    _details_view: crate::details_view::DetailsController,
    _players_view: crate::players_view::PlayersController,
    _players_timer: slint::Timer,
    _provision_view: crate::provision_view::Controller,
}

impl Bridge {
    #[cfg(test)]
    pub(crate) fn stop_card_timer(&self) {
        self._timer.stop();
    }
    #[cfg(test)]
    pub(crate) fn details_view(&self) -> &crate::details_view::DetailsController {
        &self._details_view
    }
    #[cfg(test)]
    pub(crate) fn players_view(&self) -> &crate::players_view::PlayersController {
        &self._players_view
    }
    // Observability for the crate-private integration test, not a second set
    // of handlers or a public test API. Production wiring is used unchanged.
    #[cfg(test)]
    pub(crate) fn server_view(&self) -> &crate::server_view::ServerBridge {
        &self._server_view
    }
    #[cfg(test)]
    pub(crate) fn files_view(&self) -> &crate::files_view::FilesController {
        &self._files_view
    }
    #[cfg(test)]
    pub(crate) fn mods_view(&self) -> &crate::mods_view::ModsController {
        &self._mods_view
    }
    #[cfg(test)]
    pub(crate) fn worlds_view(&self) -> &crate::worlds_view::WorldsController {
        &self._worlds_view
    }
}

/// Shared between the event dispatcher and the periodic refresh: live metrics
/// per server (`cpu percent, mem MiB`) and decoded server icons keyed by
/// (id, mtime), so unchanged icons are not re-read and re-decoded every tick.
#[derive(Clone, Default)]
struct Caches {
    console_stats: crate::console_stats::Cache,
    metrics: Arc<Mutex<HashMap<String, (f32, i32)>>>,
    icons: Arc<Mutex<IconCache>>,
    refresh: Arc<Mutex<Refresh>>,
    visibility: Arc<crate::desktop::presentation::Visibility>,
}

#[derive(Default)]
enum Refresh {
    #[default]
    Idle,
    Running,
    Pending,
}

/// Bounded presentation pixels only, never the full relaxed-mode raster.
#[derive(Clone)]
struct IconEntry {
    pixels: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
}
type IconCache = HashMap<String, (String, SystemTime, IconEntry)>;
const CARD_ICON_BYTES: usize = 2 * 1024 * 1024;
const CARD_ICON_COUNT: usize = 256;

impl IconEntry {
    fn to_image(&self) -> slint::Image {
        slint::Image::from_rgba8(self.pixels.clone())
    }
    fn allowed(&self, strict: bool) -> bool {
        crate::services::server::config::icon_dimensions_allowed(
            strict,
            self.pixels.width(),
            self.pixels.height(),
        )
    }
}

/// Wires a freshly created (UI-thread) window to the service layer.
///
/// Returns the sink that background tasks emit into plus the [`Bridge`]
/// handle keeping the refresh timer alive.
pub fn connect(window: &AppWindow, state: Arc<CoreState>) -> (SharedSink, Bridge) {
    connect_with_settings(
        window,
        state,
        crate::settings_view::SettingsDependencies::default(),
    )
}

#[cfg(all(test, target_os = "linux"))]
impl Bridge {
    pub(crate) fn backup_test_dashboard(&self) -> crate::server_view::ServerBridge {
        self._server_view.clone()
    }
}

pub(crate) fn connect_with_settings(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
) -> (SharedSink, Bridge) {
    let launch = crate::launch_view::LaunchDependencies {
        discover: dependencies.discover.clone(),
        ..Default::default()
    };
    connect_with_dependencies(window, state, dependencies, launch)
}

pub(crate) fn connect_with_dependencies(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
    launch: crate::launch_view::LaunchDependencies,
) -> (SharedSink, Bridge) {
    connect_with_files_dependencies(window, state, dependencies, launch, Default::default())
}
pub(crate) fn connect_with_files_dependencies(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
    launch: crate::launch_view::LaunchDependencies,
    files: crate::files_view::FilesDependencies,
) -> (SharedSink, Bridge) {
    connect_with_worlds_dependencies(
        window,
        state,
        dependencies,
        launch,
        files,
        Default::default(),
    )
}
pub(crate) fn connect_with_worlds_dependencies(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
    launch: crate::launch_view::LaunchDependencies,
    files: crate::files_view::FilesDependencies,
    worlds: crate::worlds_view::WorldsDependencies,
) -> (SharedSink, Bridge) {
    connect_with_mods_dependencies(
        window,
        state,
        dependencies,
        launch,
        files,
        worlds,
        Default::default(),
    )
}
pub(crate) fn connect_with_mods_dependencies(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
    launch: crate::launch_view::LaunchDependencies,
    files: crate::files_view::FilesDependencies,
    worlds: crate::worlds_view::WorldsDependencies,
    mods: crate::mods_view::ModsDependencies,
) -> (SharedSink, Bridge) {
    connect_with_stage5d_dependencies(
        window,
        state,
        dependencies,
        launch,
        files,
        worlds,
        mods,
        Default::default(),
        Default::default(),
    )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn connect_with_stage5d_dependencies(
    window: &AppWindow,
    state: Arc<CoreState>,
    dependencies: crate::settings_view::SettingsDependencies,
    launch: crate::launch_view::LaunchDependencies,
    files: crate::files_view::FilesDependencies,
    worlds: crate::worlds_view::WorldsDependencies,
    mods: crate::mods_view::ModsDependencies,
    details: crate::details_view::Dependencies,
    players: crate::players_view::Dependencies,
) -> (SharedSink, Bridge) {
    let provision_dependencies = crate::provision_view::Dependencies {
        discover: dependencies.discover.clone(),
        catalog: launch.catalog.clone(),
        ..Default::default()
    };
    crate::settings_view::connect(window, state.clone(), dependencies);
    let weak = window.as_weak();
    let (channel_sink, mut rx) = ChannelSink::channel();
    let sink: SharedSink = Arc::new(channel_sink);
    crate::launch_view::connect(window, state.clone(), launch, sink.clone());
    let files_view = crate::files_view::connect(window, state.clone(), files);
    let (worlds_view, worlds_timer) = crate::worlds_view::connect(window, state.clone(), worlds);
    let (mods_view, mods_timer) = crate::mods_view::connect(window, state.clone(), mods);
    let details_view = crate::details_view::connect(window, state.clone(), details);
    crate::native_events::connect(
        window,
        files_view.clone(),
        details_view.clone(),
        mods_view.clone(),
    );
    let (players_view, players_timer) =
        crate::players_view::connect(window, state.clone(), players);
    let caches = Caches::default();
    window
        .global::<crate::SettingsModel>()
        .on_server_icon_policy_changed({
            let state = state.clone();
            let weak = weak.clone();
            let caches = caches.clone();
            move || {
                if state.strict_server_icons() {
                    if let Some(app) = weak.upgrade() {
                        let model = app.global::<crate::ServersModel>().get_items();
                        for (index, mut item) in model.iter().enumerate() {
                            let size = item.icon.size();
                            if !crate::services::server::config::icon_dimensions_allowed(
                                true,
                                size.width,
                                size.height,
                            ) && size.width != 0
                            {
                                item.icon = Default::default();
                                model.set_row_data(index, item);
                            }
                        }
                    }
                }
                spawn_refresh(state.clone(), weak.clone(), caches.clone());
            }
        });
    crate::console_stats::connect(window, state.clone(), caches.console_stats.clone());
    let (server_view, logs_timer) =
        crate::server_view::ServerBridge::connect(window, state.clone());
    crate::backups_view::connect(window, state.clone(), server_view.clone());
    let console_presentation = crate::console_presentation::connect(window);
    let logs_presentation = crate::console_presentation::connect_logs(window);
    window
        .global::<crate::DesktopModel>()
        .on_presentation_visibility_changed({
            let state = state.clone();
            let weak = weak.clone();
            let caches = caches.clone();
            let view = server_view.clone();
            let files = files_view.clone();
            move |visible| {
                // This callback is an internal adapter, not authority to change
                // native visibility or pause any service.
                if state.ui_visible.load(std::sync::atomic::Ordering::Acquire) != visible {
                    return;
                }
                caches.visibility.set(visible);
                let Some(app) = weak.upgrade() else { return };
                view.presentation_visibility_changed(&app, visible);
                if visible {
                    // Hidden Exit/stopped events retire readings without
                    // projecting them. Reconcile before any asynchronous card
                    // refresh (or another metrics event) can mask stale values.
                    app.global::<crate::ConsoleStats>().invoke_refresh();
                    spawn_refresh(state.clone(), weak.clone(), caches.clone());
                    files.resume_thumbnails(&app);
                } else {
                    if let Ok(mut icons) = caches.icons.lock() {
                        icons.clear();
                    }
                    let rows = app.global::<crate::ServersModel>().get_items();
                    for (index, mut row) in rows.iter().enumerate() {
                        if row.icon.size().width != 0 {
                            row.icon = Default::default();
                            rows.set_row_data(index, row);
                        }
                    }
                    app.global::<crate::ConsoleModel>().invoke_suspend_output();
                    app.global::<crate::LogsModel>().invoke_suspend_output();
                    files.suspend_thumbnails(&app);
                }
            }
        });
    let provision_view =
        crate::provision_view::connect(window, state.clone(), provision_dependencies);
    crate::display_name_view::connect(window, state.clone());

    // ── Event dispatcher ─────────────────────────────────────────────
    // Drains the channel sink on the tokio runtime and forwards every
    // event onto the Slint UI thread. `invoke_from_event_loop` fails only
    // after the event loop is gone — dropping the event is correct then.
    tokio::spawn({
        let state = state.clone();
        let weak = weak.clone();
        let caches = caches.clone();
        let server_view = server_view.clone();
        let players_view = players_view.clone();
        async move {
            while let Some(ev) = rx.recv().await {
                let mut events = vec![ev];
                while events.len() < 256 {
                    match rx.try_recv() {
                        Ok(ev) => events.push(ev),
                        Err(_) => break,
                    }
                }
                let state = state.clone();
                let weak = weak.clone();
                let caches = caches.clone();
                let server_view = server_view.clone();
                let players_view = players_view.clone();
                let received_epoch = state
                    .directory_epoch
                    .load(std::sync::atomic::Ordering::Acquire);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = weak.upgrade() else {
                        return;
                    };
                    for ev in events {
                        if state
                            .directory_epoch
                            .load(std::sync::atomic::Ordering::Acquire)
                            == received_epoch
                        {
                            caches.console_stats.event(&state, &ev);
                        }
                        server_view.event(&app, &ev);
                        players_view.event(&app, &ev);
                        apply_event(&state, &caches, &weak, ev);
                    }
                    server_view.flush(&app);
                });
            }
        }
    });

    // ── Toast model + auto-hide ──────────────────────────────────────
    let toasts = Rc::new(VecModel::<ToastItem>::default());
    let toast_ids = Rc::new(RefCell::new(Vec::<u64>::new()));
    let next_toast_id = Rc::new(Cell::new(0u64));
    window
        .global::<crate::ToastsModel>()
        .set_items(slint::ModelRc::from(toasts.clone()));
    {
        let toasts = toasts.clone();
        let toast_ids = toast_ids.clone();
        let next_toast_id = next_toast_id.clone();
        window
            .global::<crate::ToastsModel>()
            .on_push(move |message, kind| {
                let id = next_toast_id.get() + 1;
                next_toast_id.set(id);
                toasts.push(ToastItem { message, kind });
                toast_ids.borrow_mut().push(id);
                // Keep at most TOAST_LIMIT toasts: drop the oldest ones.
                while toasts.row_count() > TOAST_LIMIT {
                    toasts.remove(0);
                    toast_ids.borrow_mut().remove(0);
                }
                {
                    // Independent Rc handles for the hide timer: the outer
                    // closure is FnMut and cannot move its captures out.
                    let toasts = toasts.clone();
                    let toast_ids = toast_ids.clone();
                    slint::Timer::single_shot(TOAST_HIDE_AFTER, move || {
                        // Re-resolve this toast's row at fire time: later
                        // pushes (and the trim they may cause) shift row
                        // indices, so a position captured at push time
                        // would hide the wrong toast.
                        let pos = toast_ids.borrow().iter().position(|&it| it == id);
                        if let Some(pos) = pos {
                            if pos < toasts.row_count() {
                                toasts.remove(pos);
                                toast_ids.borrow_mut().remove(pos);
                            }
                        }
                        // No row found (already hidden/trimmed): nothing to do.
                    });
                }
            });
    }

    // ── Command callbacks ────────────────────────────────────────────
    // start/stop are direct actions; restart/delete arrive already
    // confirmed by the UI dialogs.
    window.global::<crate::ServersModel>().on_start({
        let state = state.clone();
        let weak = weak.clone();
        let sink = sink.clone();
        move |id| {
            let Some(app) = weak.upgrade() else { return };
            if crate::backups_view::blocks_server_action(&app, &id)
                || crate::display_name_view::navigation_blocked(&app)
            {
                return;
            }
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let id = id.to_string();
            tokio::spawn(async move {
                let settings = state.settings.lock().await.clone();
                let result = match manager::find_server(&settings, &id) {
                    Ok(meta) => {
                        process::start(
                            sink,
                            state.ui_visible.clone(),
                            &state.process,
                            state.system.clone(),
                            &settings,
                            &meta,
                            state.players.clone(),
                        )
                        .await
                    }
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    toast_error(&weak, e);
                }
                // On success no refresh is needed: the sink status event
                // flips the card to "running" (same as the old UI).
            });
        }
    });

    window.global::<crate::ServersModel>().on_stop({
        let state = state.clone();
        let weak = weak.clone();
        let sink = sink.clone();
        move |id| {
            let Some(app) = weak.upgrade() else { return };
            if crate::display_name_view::navigation_blocked(&app) {
                return;
            }
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let id = id.to_string();
            tokio::spawn(async move {
                if let Err(e) = process::stop(sink.as_ref(), &state.process, &id).await {
                    toast_error(&weak, e);
                }
                // stopping/stopped arrive as status events from the sink.
            });
        }
    });

    // Same order as the old restart_server command: stop → fresh meta → start.
    window.global::<crate::ServersModel>().on_restart({
        let state = state.clone();
        let weak = weak.clone();
        let sink = sink.clone();
        move |id| {
            let Some(app) = weak.upgrade() else { return };
            if crate::backups_view::blocks_server_action(&app, &id)
                || crate::display_name_view::navigation_blocked(&app)
            {
                return;
            }
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let id = id.to_string();
            tokio::spawn(async move {
                // A card may have opened the confirmation before the server
                // stopped. Don't turn that stale Restart into Start.
                if process::status(&state.process, &id).await.state != "running" {
                    return;
                }
                if let Err(e) = process::stop(sink.as_ref(), &state.process, &id).await {
                    toast_error(&weak, e);
                    return;
                }
                let settings = state.settings.lock().await.clone();
                let result = match manager::find_server(&settings, &id) {
                    Ok(meta) => {
                        process::start(
                            sink,
                            state.ui_visible.clone(),
                            &state.process,
                            state.system.clone(),
                            &settings,
                            &meta,
                            state.players.clone(),
                        )
                        .await
                    }
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    toast_error(&weak, e);
                }
            });
        }
    });

    window.global::<crate::ServersModel>().on_kill({
        let view = server_view.clone();
        let sink = sink.clone();
        move |id| view.kill(&id, sink.clone())
    });
    window.global::<crate::ServersModel>().on_delete({
        let state = state.clone();
        let weak = weak.clone();
        let sink = sink.clone();
        let caches = caches.clone();
        let view = server_view.clone();
        move |id| {
            let Some(app) = weak.upgrade() else { return };
            if crate::backups_view::blocks_server_action(&app, &id)
                || crate::display_name_view::navigation_blocked(&app)
            {
                return;
            }
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let caches = caches.clone();
            let id = id.to_string();
            view.delete(&id.clone(), sink, move |success| {
                if success {
                    // The folder is gone: drop this server's cache
                    // entries (live metrics, decoded icon) which would
                    // otherwise linger until the process ends.
                    if let Ok(mut metrics) = caches.metrics.lock() {
                        metrics.remove(&id);
                    }
                    if let Ok(mut icons) = caches.icons.lock() {
                        icons.remove(&id);
                    }
                    spawn_refresh(state, weak, caches);
                }
            });
        }
    });

    // ── Periodic refresh ─────────────────────────────────────────────
    // Rebuilds the whole card model every REFRESH_INTERVAL. The timer is
    // held by the returned Bridge: dropping a Slint timer stops it.
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, REFRESH_INTERVAL, {
        let state = state.clone();
        let weak = weak.clone();
        let caches = caches.clone();
        move || spawn_refresh(state.clone(), weak.clone(), caches.clone())
    });

    // Initial load: kicks off in the background so the first frame is
    // either already populated or fills in moments later.
    spawn_refresh(state, weak, caches);

    (
        sink,
        Bridge {
            _console_presentation: console_presentation,
            _logs_presentation: logs_presentation,
            _provision_view: provision_view,
            _timer: timer,
            _logs_timer: logs_timer,
            _server_view: server_view,
            _files_view: files_view,
            _worlds_view: worlds_view,
            _worlds_timer: worlds_timer,
            _mods_view: mods_view,
            _mods_timer: mods_timer,
            _details_view: details_view,
            _players_view: players_view,
            _players_timer: players_timer,
        },
    )
}

// ─── Event application (UI thread) ───────────────────────────────────

/// Applies one sink event to the UI. Must run on the Slint UI thread.
fn apply_event(state: &Arc<CoreState>, caches: &Caches, weak: &Weak<AppWindow>, ev: SinkEvent) {
    let Some(app) = weak.upgrade() else { return };
    match ev {
        SinkEvent::Status { id, state: st, .. } => {
            let updated = update_row(&app, &id, |item| item.status = st.into());
            if !updated {
                // A server we do not know about (freshly created/imported):
                // rebuild the model to pick it up.
                spawn_refresh(state.clone(), weak.clone(), caches.clone());
            }
        }
        SinkEvent::Exit { id, code: _ } => {
            // Spontaneous exit == crash (process::stop removes the entry from
            // the running map first, so the monitor never reports Exit then).
            let name = row_name(&app, &id).unwrap_or_else(|| id.clone());
            update_row(&app, &id, |item| item.status = "stopped".into());
            app.global::<crate::ToastsModel>().invoke_push(
                slint::SharedString::from(
                    crate::settings_view::translate(&app, "Server {0} crashed")
                        .replace("{0}", &name),
                ),
                slint::SharedString::from("error"),
            );
        }
        SinkEvent::Metrics(m) => {
            let cpu = cpu_field(m.cpu_percent);
            let mem = mem_field(m.mem_bytes);
            if let Ok(mut cache) = caches.metrics.lock() {
                cache.insert(m.id.clone(), (cpu, mem));
            }
            let id = m.id.clone();
            if !state.ui_visible.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            update_row(&app, &id, |item| {
                item.cpu_percent = cpu;
                item.mem_used_mib = mem;
            });
        }
        SinkEvent::Players { id, names, max: _ } | SinkEvent::PlayersScoped { id, names, .. } => {
            if !state.ui_visible.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            let online = names.len() as i32;
            update_row(&app, &id, |item| item.players_online = online);
        }
        // Console/stage/import/download events belong to stages 3/5.
        SinkEvent::ConsoleLine { .. }
        | SinkEvent::ConsoleRecord { .. }
        | SinkEvent::ConsoleScoped { .. }
        | SinkEvent::Stage { .. }
        | SinkEvent::ImportStage { .. }
        | SinkEvent::Progress { .. } => {}
    }
}

/// Patches the `ServersModel` row with the given id (linear search — the
/// server count is small). Returns false when the row is not present or the
/// current model is not the bridge-owned `VecModel`.
fn update_row(app: &AppWindow, id: &str, update: impl FnOnce(&mut ServerItem)) -> bool {
    let model = app.global::<crate::ServersModel>().get_items();
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<ServerItem>>() else {
        return false;
    };
    for row in 0..vec_model.row_count() {
        let Some(mut item) = vec_model.row_data(row) else {
            continue;
        };
        if item.id.as_str() == id {
            update(&mut item);
            vec_model.set_row_data(row, item);
            crate::server_view::sync_header(app);
            return true;
        }
    }
    false
}

/// Display name of the model row with the given id, if any.
fn row_name(app: &AppWindow, id: &str) -> Option<String> {
    let model = app.global::<crate::ServersModel>().get_items();
    let vec_model = model.as_any().downcast_ref::<VecModel<ServerItem>>()?;
    (0..vec_model.row_count()).find_map(|row| {
        vec_model
            .row_data(row)
            .filter(|item| item.id.as_str() == id)
            .map(|item| item.name.to_string())
    })
}

/// `cpu_percent` field value: `None` (no sysinfo data yet) maps to -1.0.
fn cpu_field(cpu_percent: Option<f32>) -> f32 {
    cpu_percent.unwrap_or(-1.0)
}

/// `mem_used_mib` field value: raw bytes floored to whole MiB, `None` → 0.
fn mem_field(mem_bytes: Option<u64>) -> i32 {
    mem_bytes
        .map(|bytes| (bytes / MIB).min(i32::MAX as u64) as i32)
        .unwrap_or(0)
}

// ─── Refresh (tokio side) ────────────────────────────────────────────

/// Spawns [`refresh`] on the tokio runtime (safe from the UI thread: the
/// runtime context is entered for the whole event loop).
fn spawn_refresh(state: Arc<CoreState>, weak: Weak<AppWindow>, caches: Caches) {
    if caches.visibility.ticket().is_none()
        || !state.ui_visible.load(std::sync::atomic::Ordering::Acquire)
        || state.quitting.load(std::sync::atomic::Ordering::Acquire)
    {
        return;
    }
    {
        let Ok(mut phase) = caches.refresh.lock() else {
            return;
        };
        if !matches!(*phase, Refresh::Idle) {
            *phase = Refresh::Pending;
            return;
        }
        *phase = Refresh::Running;
    }
    tokio::spawn(async move {
        loop {
            refresh(&state, &weak, &caches).await;
            let Ok(mut phase) = caches.refresh.lock() else {
                return;
            };
            if matches!(*phase, Refresh::Pending) {
                *phase = Refresh::Running;
            } else {
                *phase = Refresh::Idle;
                return;
            }
        }
    });
}

/// An authoritative inventory and its publication fence travel together.
/// Only this module can construct it; no metadata-only publication bypass.
pub(crate) struct CardInventory {
    settings: crate::services::settings::Settings,
    epoch: u64,
    revision: u64,
    metas: Vec<manager::ServerMeta>,
    origins: HashMap<String, Arc<crate::services::server::runtime::ExactDirectory>>,
}
impl CardInventory {
    fn current(&self, state: &CoreState) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        !state.quitting.load(Acquire)
            && state.directory_epoch.load(Acquire) == self.epoch
            && state.servers_revision.load(Acquire) == self.revision
            && state.strict_server_icons() == self.settings.require_64px_server_icons
    }
}

/// Shared by periodic refresh AND every successful Create/Import callback.
/// Filesystem work never runs on the UI thread. Duplicate/mismatched IDs are
/// filtered by manager::inventory before either rows or origins can be exposed.
pub(crate) async fn scan_cards(state: &Arc<CoreState>) -> Result<CardInventory, String> {
    let (settings, epoch) = {
        let current = state.settings.lock().await;
        (
            current.clone(),
            state
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire),
        )
    };
    let revision = state
        .servers_revision
        .load(std::sync::atomic::Ordering::Acquire);

    let inventory = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || manager::inventory(&settings)
    })
    .await
    .map_err(|_| "Server inventory worker failed".to_string())?;
    let origins = inventory
        .iter()
        .map(|entry| (entry.meta.id.clone(), entry.directory.clone()))
        .collect();
    let metas = inventory
        .into_iter()
        .map(|entry| entry.meta)
        .collect::<Vec<_>>();
    Ok(CardInventory {
        settings,
        epoch,
        revision,
        metas,
        origins,
    })
}

/// The sole full-inventory UI publication point. Check the fence after
/// presentation assembly too; replace origins and rows in one UI turn, with no
/// await/IO or observable callback between the two installations.
fn publish_cards(
    app: &AppWindow,
    state: &CoreState,
    snapshot: CardInventory,
    assemble: impl FnOnce(Vec<manager::ServerMeta>) -> Vec<ServerItem>,
) -> bool {
    if !snapshot.current(state) {
        return false;
    }
    let items = assemble(snapshot.metas.clone());
    let Ok(mut installed) = state.card_origins.lock() else {
        return false;
    };
    if !snapshot.current(state) {
        return false;
    }
    *installed = snapshot.origins;
    drop(installed);
    app.global::<crate::ServersModel>()
        .set_items(slint::ModelRc::new(VecModel::from(items)));
    crate::server_view::sync_header_fields(app);
    // This is AFTER both publication fences and row/header installation.
    // The synchronous restore refresh handles stopped readings immediately,
    // but running player counts need the newly accepted card snapshot too.
    // Do not double-refresh through sync_header, or format hidden/other routes.
    let selected = app.global::<crate::ServerView>().get_server_id();
    if state.ui_visible.load(std::sync::atomic::Ordering::Acquire)
        && app.window().is_visible()
        && app.global::<crate::Nav>().get_current_screen() == "server"
        && !selected.is_empty()
        && app.global::<crate::Nav>().get_server_id() == selected
    {
        app.global::<crate::ConsoleStats>().invoke_refresh();
    }
    true
}

/// Commit presentation preserves live status/icons for existing rows while
/// refreshing metadata; new rows are stopped with unknown metrics as before.
pub(crate) fn publish_created_cards(
    app: &AppWindow,
    state: &CoreState,
    snapshot: CardInventory,
) -> bool {
    publish_cards(app, state, snapshot, |metas| {
        let previous = app.global::<crate::ServersModel>().get_items();
        metas
            .into_iter()
            .map(|meta| {
                let mut row = previous
                    .iter()
                    .find(|r| r.id == meta.id)
                    .unwrap_or_else(|| ServerItem {
                        id: meta.id.clone().into(),
                        status: "stopped".into(),
                        players_online: -1,
                        cpu_percent: -1.,
                        ..Default::default()
                    });
                crate::server_card::apply_metadata(&mut row, &meta);
                row
            })
            .collect()
    })
}

/// Rebuilds the whole card model off the UI thread, then swaps it in on the
/// UI thread through the same fenced publication used by Create/Import.
async fn refresh(state: &Arc<CoreState>, weak: &Weak<AppWindow>, caches: &Caches) {
    let Some(ticket) = caches.visibility.ticket() else {
        return;
    };
    if !state.ui_visible.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Ok(snapshot) = scan_cards(state).await else {
        return;
    };
    if !snapshot.current(state) || !caches.visibility.current(ticket) {
        return;
    }
    let settings = snapshot.settings.clone();
    let metas = snapshot.metas.clone();
    let mut statuses: HashMap<String, StatusInfo> = HashMap::new();
    for meta in &metas {
        if !caches.visibility.current(ticket) {
            return;
        }
        statuses.insert(
            meta.id.clone(),
            process::status(&state.process, &meta.id).await,
        );
    }

    // Known player counts from the live cache (populated while a server
    // runs); a server without a cache entry shows "unknown" (-1).
    let players_online: HashMap<String, i32> = {
        let guard = state.players.lock().await;
        metas
            .iter()
            .map(|meta| {
                let online = guard
                    .get(&meta.id)
                    .map(|(names, _max)| names.len() as i32)
                    .unwrap_or(-1);
                (meta.id.clone(), online)
            })
            .collect()
    };

    let strict = settings.require_64px_server_icons;
    let icons = tokio::task::spawn_blocking({
        let settings = settings.clone();
        let metas = metas.clone();
        let caches = caches.clone();
        move || {
            collect_icons_if_current(&settings, &metas, &caches.icons, || {
                caches.visibility.current(ticket)
            })
        }
    })
    .await
    .unwrap_or_default();
    if !caches.visibility.current(ticket) {
        return;
    }

    let metrics: HashMap<String, (f32, i32)> = caches
        .metrics
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();

    #[cfg(test)]
    state.refresh_delivery.wait().await;
    let (delivered, done) = tokio::sync::oneshot::channel::<()>();
    let state = state.clone();
    let weak = weak.clone();
    let visibility = caches.visibility.clone();
    if slint::invoke_from_event_loop(move || {
        // Release the single-flight worker only after the queued snapshot
        // is consumed or discarded, not just after scheduling this closure.
        let _delivery = delivered;
        let Some(app) = weak.upgrade() else { return };
        if !visibility.current(ticket)
            || !state.ui_visible.load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let images: HashMap<String, slint::Image> = icons
            .iter()
            .filter(|(_, entry)| entry.allowed(strict))
            .map(|(id, entry)| (id.clone(), entry.to_image()))
            .collect();
        publish_cards(&app, &state, snapshot, |metas| {
            build_items(metas, statuses, players_online, &metrics, &images)
        });
    })
    .is_ok()
    {
        let _ = done.await;
    }
}

// ─── Pure model assembly (unit-tested without an event loop) ─────────
#[cfg(test)]
pub(crate) fn refresh_for_test(
    state: Arc<CoreState>,
    weak: Weak<AppWindow>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move { refresh(&state, &weak, &Caches::default()).await })
}

#[cfg(all(test, unix))]
pub(crate) fn card_stats_publication_checks() {
    tests::card_stats_publication_checks();
}

/// Builds the UI card rows from service-side snapshots.
///
/// * status comes from [`StatusInfo`]; an empty/default info means "stopped".
/// * cached metrics are applied only while the server is running (a stopped
///   server must not show stale cpu/ram).
/// * `players_online` values of -1 mean "unknown" (no live cache entry).
/// * servers without a decoded icon get the empty image (UI placeholder).
fn build_items(
    metas: Vec<manager::ServerMeta>,
    statuses: HashMap<String, StatusInfo>,
    players_online: HashMap<String, i32>,
    metrics: &HashMap<String, (f32, i32)>,
    icons: &HashMap<String, slint::Image>,
) -> Vec<ServerItem> {
    metas
        .into_iter()
        .map(|meta| {
            let state = statuses
                .get(&meta.id)
                .map(|info| info.state.clone())
                .unwrap_or_default();
            let status = if state.is_empty() {
                "stopped".to_string()
            } else {
                state
            };
            let running = status == "running";
            let (cpu_percent, mem_used_mib) = match (running, metrics.get(&meta.id)) {
                (true, Some((cpu, mem))) => (*cpu, *mem),
                _ => (-1.0, 0),
            };
            let players = players_online.get(&meta.id).copied().unwrap_or(-1);
            let is_proxy = meta.is_proxy();
            let icon = icons.get(&meta.id).cloned().unwrap_or_default();
            let name_initial = crate::server_card::name_initial(&meta.name);
            let manager::ServerMeta {
                id,
                name,
                core,
                mc_version,
                max_ram,
                loader_version,
                ..
            } = meta;
            ServerItem {
                id: id.into(),
                name: name.into(),
                name_initial,
                loader_version: loader_version.unwrap_or_default().into(),
                status: status.into(),
                core: core.into(),
                mc_version: mc_version.into(),
                is_proxy,
                players_online: players,
                cpu_percent,
                mem_used_mib,
                // i32 is what the UI contract uses; clamp guards against
                // absurd settings.json values overflowing the cast.
                mem_max_mib: max_ram.clamp(0, i32::MAX as i64) as i32,
                icon,
            }
        })
        .collect()
}

// ─── Icon decoding ───────────────────────────────────────────────────

/// Returns the (id → decoded icon) map for all servers, re-decoding a file
/// only when its mtime changed since the last refresh.
#[cfg(test)]
fn collect_icons(
    settings: &crate::services::settings::Settings,
    metas: &[manager::ServerMeta],
    cache: &Mutex<IconCache>,
) -> HashMap<String, IconEntry> {
    collect_icons_if_current(settings, metas, cache, || true)
}

fn collect_icons_if_current(
    settings: &crate::services::settings::Settings,
    metas: &[manager::ServerMeta],
    cache: &Mutex<IconCache>,
    current: impl Fn() -> bool,
) -> HashMap<String, IconEntry> {
    let mut out = HashMap::new();
    let mut next = IconCache::new();
    let mut remaining = CARD_ICON_BYTES;
    let strict = settings.require_64px_server_icons;
    for meta in metas {
        if !current() {
            return HashMap::new();
        }
        if out.len() >= CARD_ICON_COUNT || remaining < 4 {
            break;
        }
        let root = settings.server_folder(&meta.id);
        if !std::fs::symlink_metadata(&root)
            .is_ok_and(|md| md.is_dir() && !crate::services::server::worlds::link_like(&md))
        {
            continue;
        }
        let path = root.join("server-icon.png");
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > crate::services::server::files::MAX_IMAGE_BYTES
        {
            continue;
        }
        let key = format!("{}:{}", root.display(), metadata.len());
        #[cfg(unix)]
        let key = {
            use std::os::unix::fs::MetadataExt;
            format!(
                "{key}:{}:{}:{}:{}",
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec()
            )
        };
        let mtime = metadata.modified().unwrap_or(UNIX_EPOCH);
        let cached = cache
            .lock()
            .ok()
            .and_then(|guard| guard.get(&meta.id).cloned())
            .filter(|(stamp, t, _)| *stamp == key && *t == mtime)
            .map(|(_, _, entry)| entry);
        let entry = match cached {
            Some(entry) if entry.allowed(strict) => entry,
            Some(_) => continue,
            None => {
                let Ok(Some(bytes)) = crate::services::server::config::read(
                    &root,
                    "server-icon.png",
                    crate::services::server::files::MAX_IMAGE_BYTES,
                ) else {
                    continue;
                };
                if !current() {
                    return HashMap::new();
                }
                let Ok(Some(image)) =
                    crate::services::server::config::icon_for_display(&bytes, strict)
                else {
                    continue;
                };
                IconEntry {
                    pixels: slint::SharedPixelBuffer::clone_from_slice(
                        image.rgba.as_slice(),
                        image.width,
                        image.height,
                    ),
                }
            }
        };
        let Some(left) = remaining.checked_sub(entry.pixels.as_bytes().len()) else {
            // Complete the bounded prefix, rather than decode arbitrarily
            // many more large images just to fill a few leftover bytes.
            break;
        };
        remaining = left;
        next.insert(meta.id.clone(), (key, mtime, entry.clone()));
        out.insert(meta.id.clone(), entry);
    }
    if let Ok(mut cache) = cache.lock() {
        // Check while holding the cache lock: hide sets the generation BEFORE
        // clearing this cache, so a cancelled decoder cannot refill it.
        if !current() {
            return HashMap::new();
        }
        *cache = next;
    }
    out
}

/// Decodes PNG bytes into straight (non-premultiplied) RGBA8.
/// Anything the decoder cannot normalize into plain 8-bit channels is
/// skipped (the card falls back to its placeholder glyph).
#[cfg(test)]
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let image = crate::services::server::config::icon_with_policy(bytes, false).ok()?;
    Some((image.width, image.height, image.rgba))
}

// ─── Toast helpers (safe from any thread) ────────────────────────────

/// Shows an info/success/error toast by invoking the UI-side `push` callback.
fn toast(weak: &Weak<AppWindow>, message: &str, kind: &str) {
    let weak = weak.clone();
    let message = message.to_string();
    let kind = kind.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<crate::ToastsModel>().invoke_push(
                slint::SharedString::from(crate::settings_view::translate(&app, &message)),
                slint::SharedString::from(kind),
            );
        }
    });
}

fn toast_error(weak: &Weak<AppWindow>, message: String) {
    toast(weak, &message, "error");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::settings::Settings;
    use manager::ServerMeta;

    /// Runs on the existing single-backend test chain. Only synthetic rows and
    /// inventory fences: no OS process, metrics sampler, disk scan or network.
    #[cfg(unix)]
    pub(super) fn card_stats_publication_checks() {
        use crate::{ConsoleModel, ConsoleStats, EditorModel, Nav, ServerView, ServersModel};
        use std::sync::atomic::Ordering::{AcqRel, Acquire, Release};

        let fixture = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: fixture.path().to_string_lossy().into_owned(),
            notify_desktop: false,
            ..Default::default()
        };
        let state = Arc::new(CoreState::new(settings.clone()));
        let app = AppWindow::new().unwrap();
        crate::console_stats::connect(&app, state.clone(), Default::default());
        app.show().unwrap();
        app.global::<Nav>().set_current_screen("server".into());
        app.global::<Nav>().set_server_id("a".into());
        app.global::<ServerView>()
            .invoke_select_identity("a".into());
        let console = app.global::<ConsoleModel>();
        console.set_command("retained command".into());
        console.set_query("retained query".into());
        console.set_following(false);
        console.set_selection_held(true);
        app.global::<EditorModel>()
            .set_content("retained draft".into());
        let stats = app.global::<ConsoleStats>();
        let inventory = || CardInventory {
            settings: settings.clone(),
            epoch: state.directory_epoch.load(Acquire),
            revision: state.servers_revision.load(Acquire),
            metas: vec![meta("a", "Alpha", 2048), meta("b", "Beta", 1024)],
            origins: HashMap::new(),
        };
        let rows = |metas, counts: [i32; 2]| {
            build_items(
                metas,
                [
                    ("a".into(), status("running")),
                    ("b".into(), status("running")),
                ]
                .into_iter()
                .collect(),
                [("a".into(), counts[0]), ("b".into(), counts[1])]
                    .into_iter()
                    .collect(),
                &HashMap::new(),
                &HashMap::new(),
            )
        };
        let publish =
            |snapshot, counts| publish_cards(&app, &state, snapshot, |metas| rows(metas, counts));
        assert!(publish(inventory(), [1, 10]));
        assert_eq!(stats.get_players(), "1");
        assert_eq!(app.global::<ServerView>().get_status(), "running");

        app.hide().unwrap();
        state.ui_visible.store(false, Release);
        // Commit publication can still install authoritative metadata hidden;
        // the post-publication formatting hook must remain dormant.
        assert!(publish(inventory(), [2, 20]));
        assert_eq!(stats.get_players(), "1");
        state.ui_visible.store(true, Release);
        assert!(publish(inventory(), [3, 30]));
        assert_eq!(
            stats.get_players(),
            "1",
            "native visibility is required too"
        );
        app.show().unwrap();
        // Model the immediate restore refresh before the next accepted
        // inventory, as in the production restore path. No event-loop yield.
        stats.invoke_refresh();
        assert_eq!(stats.get_players(), "3");

        // An accidental refresh even against unchanged rows would erase this
        // sentinel, so rejection tests check absence of formatting, not merely
        // absence of a different count in the rejected inventory.
        stats.set_players("retained across rejection".into());
        let stale = inventory();
        state.directory_epoch.fetch_add(1, AcqRel);
        assert!(!publish(stale, [99, 99]));
        assert_eq!(stats.get_players(), "retained across rejection");
        // Exercise the second fence too, not only admission of an old epoch.
        assert!(!publish_cards(&app, &state, inventory(), |metas| {
            state.servers_revision.fetch_add(1, AcqRel);
            rows(metas, [98, 98])
        }));
        assert_eq!(stats.get_players(), "retained across rejection");
        assert_eq!(
            app.global::<ServersModel>()
                .get_items()
                .row_data(0)
                .unwrap()
                .players_online,
            3
        );
        assert!(publish(inventory(), [4, 40]));
        // Immediate assertion: no timer/metrics event can mask a missing hook.
        assert_eq!(stats.get_players(), "4");

        app.global::<Nav>().set_current_screen("settings".into());
        assert!(publish(inventory(), [5, 50]));
        assert_eq!(stats.get_players(), "4", "other routes do not format stats");
        app.global::<Nav>().set_current_screen("server".into());
        app.global::<Nav>().set_server_id("b".into());
        app.global::<ServerView>()
            .invoke_select_identity("b".into());
        assert!(publish(inventory(), [6, 60]));
        assert_eq!(stats.get_players(), "60", "use the current selected server");
        app.global::<Nav>().set_server_id("a".into());
        assert!(publish(inventory(), [7, 70]));
        assert_eq!(
            stats.get_players(),
            "60",
            "mismatched selection is not projected"
        );
        app.global::<Nav>().set_server_id("b".into());
        assert!(publish(inventory(), [8, -1]));
        assert_eq!(
            stats.get_players(),
            "—",
            "missing current player data clears known count"
        );
        assert_eq!(console.get_command(), "retained command");
        assert_eq!(console.get_query(), "retained query");
        assert!(!console.get_following());
        assert!(console.get_selection_held());
        assert_eq!(app.global::<EditorModel>().get_content(), "retained draft");
        app.global::<Nav>().set_server_id("".into());
        app.global::<ServerView>().invoke_select_identity("".into());
        stats.set_players("no selected server".into());
        assert!(publish(inventory(), [9, 90]));
        assert_eq!(stats.get_players(), "no selected server");
        app.hide().unwrap();
    }

    #[test]
    fn retired_icon_worker_cannot_refill_evicted_cache() {
        let (mut settings, dir) = test_settings();
        settings.require_64px_server_icons = false;
        let folder = settings.server_folder("srv");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("server-icon.png");
        write_test_png(&path, &[[7, 7, 7, 255]; 4]);
        let original = std::fs::read(&path).unwrap();
        let visibility = crate::desktop::presentation::Visibility::default();
        let ticket = visibility.ticket().unwrap();
        let checks = Cell::new(0);
        let cache = Mutex::new(IconCache::new());
        let icons =
            collect_icons_if_current(&settings, &[meta("srv", "Srv", 1024)], &cache, || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    // After decode, just before cache installation under its lock.
                    visibility.set(false);
                    visibility.set(true);
                }
                visibility.current(ticket)
            });
        assert_eq!(checks.get(), 3);
        assert!(icons.is_empty());
        assert!(cache.lock().unwrap().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A minimal valid meta with the given id/name.
    fn meta(id: &str, name: &str, max_ram: i64) -> ServerMeta {
        ServerMeta {
            name: name.into(),
            id: id.into(),
            java: 17,
            core: "vanilla".into(),
            mc_version: "1.20.4".into(),
            loader_version: None,
            build: None,
            jar: "server.jar".into(),
            min_ram: 512,
            max_ram,
            created_at: crate::services::utils::paths::now_iso(),
            is_proxy: false,
            source_url: None,
            warnings: Vec::new(),
            auto_backup_days: 0,
            auto_backup_keep: 0,
            java_path: None,
            jvm_preset: "auto".into(),
            jvm_args: String::new(),
            auto_start_on_boot: false,
            auto_restart_on_crash: false,
            schedule: Vec::new(),
        }
    }

    fn status(state: &str) -> StatusInfo {
        StatusInfo {
            state: state.into(),
            pid: Some(42),
            uptime_secs: Some(60),
        }
    }

    /// `build_items` with empty players/metrics/icons maps.
    fn build_default(
        metas: Vec<ServerMeta>,
        statuses: HashMap<String, StatusInfo>,
    ) -> Vec<ServerItem> {
        build_items(
            metas,
            statuses,
            HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        )
    }

    #[test]
    fn build_items_maps_status_from_status_info() {
        let metas = vec![meta("a", "Alpha", 1024), meta("b", "Beta", 1024)];
        let mut statuses = HashMap::new();
        statuses.insert("a".to_string(), status("running"));
        // "b" has no entry / default StatusInfo (empty state) → stopped.
        statuses.insert("b".to_string(), StatusInfo::default());

        let items = build_default(metas, statuses);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].status, "running");
        assert_eq!(items[1].status, "stopped");
        assert_eq!(items[0].name, "Alpha");
        assert_eq!(items[0].mc_version, "1.20.4");
        assert_eq!(items[0].mem_max_mib, 1024);
    }

    #[test]
    fn build_items_applies_cached_metrics_only_while_running() {
        let metas = vec![meta("run", "Running", 4096), meta("halt", "Stopped", 4096)];
        let mut statuses = HashMap::new();
        statuses.insert("run".to_string(), status("running"));
        statuses.insert("halt".to_string(), status("stopped"));
        let mut metrics = HashMap::new();
        metrics.insert("run".to_string(), (25.5, 1536));
        metrics.insert("halt".to_string(), (99.0, 9999));

        let items = build_items(metas, statuses, HashMap::new(), &metrics, &HashMap::new());
        assert_eq!(items[0].cpu_percent, 25.5);
        assert_eq!(items[0].mem_used_mib, 1536);
        // Stopped server: no live stats, cached values are ignored.
        assert_eq!(items[1].cpu_percent, -1.0);
        assert_eq!(items[1].mem_used_mib, 0);
    }

    #[test]
    fn build_items_maps_player_cache_counts() {
        let metas = vec![meta("a", "Alpha", 1024), meta("b", "Beta", 1024)];
        let mut statuses = HashMap::new();
        statuses.insert("a".to_string(), status("running"));
        statuses.insert("b".to_string(), status("running"));
        let mut players = HashMap::new();
        players.insert("a".to_string(), 3);

        let items = build_items(metas, statuses, players, &HashMap::new(), &HashMap::new());
        assert_eq!(items[0].players_online, 3);
        // No cache entry → unknown.
        assert_eq!(items[1].players_online, -1);
    }

    #[test]
    fn build_items_without_icon_uses_empty_image() {
        let metas = vec![meta("a", "Alpha", 1024)];
        let items = build_default(metas, HashMap::new());
        assert_eq!(items[0].icon.size().width, 0);
        assert_eq!(items[0].icon.size().height, 0);
    }

    #[test]
    fn cpu_and_mem_fields_fall_back_to_sentinels() {
        assert_eq!(cpu_field(None), -1.0);
        assert_eq!(cpu_field(Some(30.5)), 30.5);
        assert_eq!(mem_field(None), 0);
        // Floors to whole MiB.
        assert_eq!(mem_field(Some(3 * MIB)), 3);
        assert_eq!(mem_field(Some(3 * MIB + 123_456)), 3);
    }

    #[test]
    fn build_items_marks_proxies() {
        let mut m = meta("v", "Velocity", 1024);
        m.core = "velocity".into();
        let items = build_default(vec![m], HashMap::new());
        assert!(items[0].is_proxy);
    }

    #[test]
    fn build_items_projects_existing_loader_and_unicode_initial() {
        let mut m = meta("f", "сервер Fabric", 4096);
        m.loader_version = Some("0.16.10".into());
        let rows = build_default(vec![m], HashMap::new());
        assert_eq!(rows[0].name_initial, "С");
        assert_eq!(rows[0].loader_version, "0.16.10");
        let rows = build_default(vec![meta("p", "Paper", 1024)], HashMap::new());
        assert_eq!(rows[0].loader_version, "");
        assert_eq!(rows[0].name_initial, "P");
    }

    /// Encodes a 2×2 RGBA8 PNG with the given pixels.
    fn write_test_png(path: &std::path::Path, pixels: &[[u8; 4]]) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let data: Vec<u8> = pixels.iter().flat_map(|px| px.iter().copied()).collect();
        writer.write_image_data(&data).unwrap();
    }

    #[test]
    fn decode_png_roundtrips_rgba() {
        let dir =
            std::env::temp_dir().join(format!("mcsm-bridge-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("icon.png");
        write_test_png(
            &path,
            &[
                [1, 2, 3, 4],
                [255, 0, 0, 255],
                [0, 255, 0, 128],
                [9, 9, 9, 9],
            ],
        );

        let bytes = std::fs::read(&path).unwrap();
        let (w, h, rgba) = decode_png(&bytes).expect("png must decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[1, 2, 3, 4]);
        // Straight alpha is preserved (no premultiplication).
        assert_eq!(&rgba[8..12], &[0, 255, 0, 128]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn decode_png_rejects_garbage() {
        assert!(decode_png(b"not a png").is_none());
    }

    #[test]
    fn collect_icons_decodes_once_then_uses_mtime_cache() {
        let (mut settings, dir) = test_settings();
        settings.require_64px_server_icons = false;
        let folder = settings.server_folder("srv");
        std::fs::create_dir_all(&folder).unwrap();
        let icon_path = folder.join("server-icon.png");
        write_test_png(&icon_path, &[[7, 7, 7, 255]; 4]);

        let metas = vec![meta("srv", "Srv", 1024)];
        let cache = Mutex::new(IconCache::new());

        // First pass decodes.
        let first = collect_icons(&settings, &metas, &cache);
        let first_entry = first.get("srv").expect("icon must be collected");
        assert_eq!(
            (first_entry.pixels.width(), first_entry.pixels.height()),
            (2, 2)
        );

        // Second pass with the same mtime reuses the decoded Arc.
        let second = collect_icons(&settings, &metas, &cache);
        let second_entry = second.get("srv").unwrap();
        assert_eq!(
            first_entry.pixels.as_bytes().as_ptr(),
            second_entry.pixels.as_bytes().as_ptr()
        );

        // Rewriting the file changes its mtime → a fresh decode.
        std::thread::sleep(Duration::from_millis(20));
        write_test_png(&icon_path, &[[1, 1, 1, 255]; 4]);
        let third = collect_icons(&settings, &metas, &cache);
        let third_entry = third.get("srv").unwrap();
        assert_ne!(
            first_entry.pixels.as_bytes().as_ptr(),
            third_entry.pixels.as_bytes().as_ptr()
        );

        // A server without an icon file is simply absent.
        let (settings2, dir2) = test_settings();
        std::fs::create_dir_all(settings2.server_folder("bare")).unwrap();
        let metas2 = vec![meta("bare", "Bare", 1024)];
        assert!(collect_icons(&settings2, &metas2, &cache).is_empty());

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    #[test]
    fn card_icons_bound_retained_and_published_pixels_under_many_relaxed_pngs() {
        fn png(w: u32, h: u32) -> Vec<u8> {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, w, h);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[9, 180, 42, 71].repeat((w * h) as usize))
                .unwrap();
            writer.finish().unwrap();
            bytes
        }
        let root = tempfile::tempdir().unwrap();
        let mut settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Default::default()
        };
        let exact = png(64, 64);
        let large = png(384, 288);
        let metas = std::iter::once(meta("exact", "Exact", 1024))
            .chain((0..80).map(|i| meta(&format!("large-{i}"), "Large", 1024)))
            .collect::<Vec<_>>();
        for row in &metas {
            let dir = settings.server_folder(&row.id);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(
                dir.join("server-icon.png"),
                if row.id == "exact" { &exact } else { &large },
            )
            .unwrap();
        }
        let cache = Mutex::new(IconCache::new());
        let strict = collect_icons(&settings, &metas, &cache);
        assert_eq!(strict.len(), 1);
        assert_eq!(strict["exact"].pixels.as_bytes().len(), 64 * 64 * 4);
        settings.require_64px_server_icons = false;
        let bounded = collect_icons(&settings, &metas, &cache);
        assert!(bounded.len() < metas.len());
        let retained = cache
            .lock()
            .unwrap()
            .values()
            .map(|(_, _, icon)| icon.pixels.as_bytes().len())
            .sum::<usize>();
        let rendered = bounded
            .values()
            .map(|entry| {
                let image = entry.to_image();
                let pixels = image.to_rgba8().unwrap();
                assert_eq!(
                    pixels.as_bytes().as_ptr(),
                    entry.pixels.as_bytes().as_ptr(),
                    "card shares cached pixels"
                );
                assert!(pixels.width() <= 96 && pixels.height() <= 96);
                pixels.as_bytes().len()
            })
            .sum::<usize>();
        assert_eq!(retained, rendered);
        assert!(rendered <= CARD_ICON_BYTES && rendered > CARD_ICON_BYTES - 96 * 72 * 4);
        assert_eq!(
            &bounded["large-0"].pixels.as_bytes()[..4],
            &[9, 180, 42, 71]
        );
        assert_eq!(bounded["large-0"].to_image().size().width, 96);
        assert_eq!(bounded["large-0"].to_image().size().height, 72);
        settings.require_64px_server_icons = true;
        assert_eq!(collect_icons(&settings, &metas, &cache).len(), 1);
        assert_eq!(
            std::fs::read(settings.server_folder("large-0").join("server-icon.png")).unwrap(),
            large
        );
    }

    /// Isolated temp settings for fs-backed tests.
    fn test_settings() -> (Settings, std::path::PathBuf) {
        let mut settings = Settings::default();
        let dir =
            std::env::temp_dir().join(format!("mcsm-bridge-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        settings.servers_dir = dir.to_string_lossy().into_owned();
        (settings, dir)
    }
}
