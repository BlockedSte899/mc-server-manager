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
//! server icons keyed by (id, mtime).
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
}

/// Shared between the event dispatcher and the periodic refresh: live metrics
/// per server (`cpu percent, mem MiB`) and decoded server icons keyed by
/// (id, mtime), so unchanged icons are not re-read and re-decoded every tick.
#[derive(Clone, Default)]
struct Caches {
    metrics: Arc<Mutex<HashMap<String, (f32, i32)>>>,
    icons: Arc<Mutex<HashMap<String, (SystemTime, IconEntry)>>>,
}

/// A decoded `server-icon.png` (straight RGBA8).
#[derive(Clone)]
struct IconEntry {
    rgba: Arc<Vec<u8>>,
    width: u32,
    height: u32,
}

impl IconEntry {
    fn to_image(&self) -> slint::Image {
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            self.rgba.as_slice(),
            self.width,
            self.height,
        );
        slint::Image::from_rgba8(buffer)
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
    let (players_view, players_timer) =
        crate::players_view::connect(window, state.clone(), players);
    let caches = Caches::default();
    let (server_view, logs_timer) =
        crate::server_view::ServerBridge::connect(window, state.clone());
    let provision_view =
        crate::provision_view::connect(window, state.clone(), provision_dependencies);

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
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = weak.upgrade() else {
                        return;
                    };
                    for ev in events {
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
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let id = id.to_string();
            tokio::spawn(async move {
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

    window.global::<crate::ServersModel>().on_delete({
        let state = state.clone();
        let weak = weak.clone();
        let sink = sink.clone();
        let caches = caches.clone();
        move |id| {
            let state = state.clone();
            let weak = weak.clone();
            let sink = sink.clone();
            let caches = caches.clone();
            let id = id.to_string();
            tokio::spawn(async move {
                let settings = state.settings.lock().await.clone();
                match manager::delete_server(sink.as_ref(), &state.process, &settings, &id).await {
                    Ok(()) => {
                        // The folder is gone: drop this server's cache
                        // entries (live metrics, decoded icon) which would
                        // otherwise linger until the process ends.
                        if let Ok(mut metrics) = caches.metrics.lock() {
                            metrics.remove(&id);
                        }
                        if let Ok(mut icons) = caches.icons.lock() {
                            icons.remove(&id);
                        }
                        toast_success(&weak, "Server deleted");
                        spawn_refresh(state, weak, caches);
                    }
                    Err(e) => toast_error(&weak, e),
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
            update_row(&app, &id, |item| {
                item.cpu_percent = cpu;
                item.mem_used_mib = mem;
            });
        }
        SinkEvent::Players { id, names, max: _ } | SinkEvent::PlayersScoped { id, names, .. } => {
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
    tokio::spawn(refresh(state, weak, caches));
}

/// Rebuilds the whole card model off the UI thread, then swaps it in on the
/// UI thread.
async fn refresh(state: Arc<CoreState>, weak: Weak<AppWindow>, caches: Caches) {
    if state.quitting.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let settings = state.settings.lock().await.clone();
    let epoch = state
        .directory_epoch
        .load(std::sync::atomic::Ordering::Acquire);
    let revision = state
        .servers_revision
        .load(std::sync::atomic::Ordering::Acquire);

    // Fast fs scan (a couple of server.json reads) — still kept off the
    // async executor for cleanliness.
    let metas = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || manager::list_servers(&settings)
    })
    .await
    .unwrap_or_default();

    let mut statuses: HashMap<String, StatusInfo> = HashMap::new();
    for meta in &metas {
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

    let icons = tokio::task::spawn_blocking({
        let settings = settings.clone();
        let metas = metas.clone();
        move || collect_icons(&settings, &metas, &caches.icons)
    })
    .await
    .unwrap_or_default();

    let metrics: HashMap<String, (f32, i32)> = caches
        .metrics
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();

    let _ = slint::invoke_from_event_loop(move || {
        let Some(app) = weak.upgrade() else { return };
        if state
            .directory_epoch
            .load(std::sync::atomic::Ordering::Acquire)
            != epoch
            || state
                .servers_revision
                .load(std::sync::atomic::Ordering::Acquire)
                != revision
        {
            return;
        }
        let images: HashMap<String, slint::Image> = icons
            .iter()
            .map(|(id, entry)| (id.clone(), entry.to_image()))
            .collect();
        let items = build_items(metas, statuses, players_online, &metrics, &images);
        app.global::<crate::ServersModel>()
            .set_items(slint::ModelRc::from(Rc::new(VecModel::from(items))));
        crate::server_view::sync_header(&app);
    });
}

// ─── Pure model assembly (unit-tested without an event loop) ─────────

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
            let manager::ServerMeta {
                id,
                name,
                core,
                mc_version,
                max_ram,
                ..
            } = meta;
            ServerItem {
                id: id.into(),
                name: name.into(),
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
fn collect_icons(
    settings: &crate::services::settings::Settings,
    metas: &[manager::ServerMeta],
    cache: &Mutex<HashMap<String, (SystemTime, IconEntry)>>,
) -> HashMap<String, IconEntry> {
    let mut out = HashMap::new();
    for meta in metas {
        let path = settings.server_folder(&meta.id).join("server-icon.png");
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > crate::services::server::files::MAX_IMAGE_BYTES
        {
            continue;
        }
        let key = format!(
            "{}:{}:{}",
            settings.server_folder(&meta.id).display(),
            meta.id,
            metadata.len()
        );
        #[cfg(unix)]
        let key = {
            use std::os::unix::fs::MetadataExt;
            format!(
                "{key}:{}:{}:{}",
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec()
            )
        };
        let mtime = metadata.modified().unwrap_or(UNIX_EPOCH);
        let cached = cache
            .lock()
            .ok()
            .and_then(|guard| guard.get(&key).cloned())
            .filter(|(t, _)| *t == mtime)
            .map(|(_, entry)| entry);
        let entry = match cached {
            Some(entry) => entry,
            None => {
                let Ok(Some(bytes)) = crate::services::server::config::read(
                    &settings.server_folder(&meta.id),
                    "server-icon.png",
                    crate::services::server::files::MAX_IMAGE_BYTES,
                ) else {
                    continue;
                };
                let Some((width, height, rgba)) = decode_png(&bytes) else {
                    continue;
                };
                let entry = IconEntry {
                    rgba: Arc::new(rgba),
                    width,
                    height,
                };
                if let Ok(mut guard) = cache.lock() {
                    if guard.len() >= 256 {
                        guard.clear();
                    }
                    guard.insert(key, (mtime, entry.clone()));
                }
                entry
            }
        };
        out.insert(meta.id.clone(), entry);
    }
    out
}

/// Decodes PNG bytes into straight (non-premultiplied) RGBA8.
/// Anything the decoder cannot normalize into plain 8-bit channels is
/// skipped (the card falls back to its placeholder glyph).
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let image = crate::services::server::files::decode_image(bytes, "server-icon.png").ok()?;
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

fn toast_success(weak: &Weak<AppWindow>, message: &str) {
    toast(weak, message, "success");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::settings::Settings;
    use manager::ServerMeta;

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
        let (settings, dir) = test_settings();
        let folder = settings.server_folder("srv");
        std::fs::create_dir_all(&folder).unwrap();
        let icon_path = folder.join("server-icon.png");
        write_test_png(&icon_path, &[[7, 7, 7, 255]; 4]);

        let metas = vec![meta("srv", "Srv", 1024)];
        let cache: Mutex<HashMap<String, (SystemTime, IconEntry)>> = Mutex::new(HashMap::new());

        // First pass decodes.
        let first = collect_icons(&settings, &metas, &cache);
        let first_entry = first.get("srv").expect("icon must be collected");
        assert_eq!((first_entry.width, first_entry.height), (2, 2));

        // Second pass with the same mtime reuses the decoded Arc.
        let second = collect_icons(&settings, &metas, &cache);
        let second_entry = second.get("srv").unwrap();
        assert!(Arc::ptr_eq(&first_entry.rgba, &second_entry.rgba));

        // Rewriting the file changes its mtime → a fresh decode.
        std::thread::sleep(Duration::from_millis(20));
        write_test_png(&icon_path, &[[1, 1, 1, 255]; 4]);
        let third = collect_icons(&settings, &metas, &cache);
        let third_entry = third.get("srv").unwrap();
        assert!(!Arc::ptr_eq(&first_entry.rgba, &third_entry.rgba));

        // A server without an icon file is simply absent.
        let (settings2, dir2) = test_settings();
        std::fs::create_dir_all(settings2.server_folder("bare")).unwrap();
        let metas2 = vec![meta("bare", "Bare", 1024)];
        assert!(collect_icons(&settings2, &metas2, &cache).is_empty());

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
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
