// This crate is the
// application library — it wires the UI-agnostic service layer (`services/`)
// and the application core (`app_core.rs`) to the native Slint screens. All
// event delivery goes through the `EventSink` boundary, so nothing here
// depends on a specific GUI runtime beyond this entry point.
pub mod app_core;
mod backups_view;
mod bridge;
pub mod cli;
pub mod console_presentation;
mod console_stats;
pub mod core_change_view;
mod desktop;
mod details_view;
mod display_name_view;
pub mod editor_analysis;
pub mod file_presentation;
mod files_view;
pub mod font_view;
mod icon_import;
mod launch_view;
mod mods_view;
mod native_events;
mod paged_presentation;
pub mod players_presentation;
mod players_view;
mod provision_view;
mod server_card;
mod server_view;
pub mod services;
mod settings_view;
pub mod shortcuts;
mod startup;
mod translations;
mod tray_backend;
#[cfg(target_os = "linux")]
mod tray_ksni;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod tray_native;
mod ui_worker;
mod worlds_view;

slint::include_modules!();

use std::sync::Arc;
use std::time::Duration;

/// Application entry point: builds the tokio runtime, boots the background
/// services, then runs the Slint event loop until the window closes. On exit
/// every running server is shut down gracefully.
pub fn run() {
    #[cfg(target_os = "linux")]
    if let Err(error) = cli::with_authority(run_gui) {
        eprintln!("{error}");
        // Return/drop ownership first; never exit with a live authority guard.
        std::process::exit(1);
    }
    #[cfg(not(target_os = "linux"))]
    run_other_platforms();
}

#[cfg(target_os = "linux")]
fn run_gui(authority: cli::Authority) -> Result<(), String> {
    // Linux enters this factory ONLY with an acquired authority capability.
    // Forwarded/failed/incompatible second launches never load settings.
    let settings = services::settings::Settings::load();
    let font_choices = (settings.ui_font.clone(), settings.code_font.clone());

    // Startup-only environment defaults, before spawning threads/creating a window.
    startup::apply(settings.ui_scale);

    let rt =
        tokio::runtime::Runtime::new().map_err(|e| format!("Could not create runtime: {e}"))?;
    // The runtime guard must outlive the Slint event loop: services call
    // tokio::spawn internally, and the UI controllers rely on the
    // entered context. Do not drop it before run_event_loop returns.
    let _guard = rt.enter();

    let servers_dir = settings.servers_dir();
    let state = Arc::new(app_core::CoreState::with_notifications(
        settings,
        services::notify::Dispatcher::native(),
    ));

    std::fs::create_dir_all(servers_dir).ok();

    let window = AppWindow::new().map_err(|e| format!("Could not create AppWindow: {e}"))?;
    font_view::apply_startup(&window, &font_choices.0, &font_choices.1);
    // Keep the approved application identity after deleting tauri.conf.json.
    // Set on Slint's initialized platform before the first native show.
    if let Err(error) = slint::set_xdg_app_id("dev.mcsm.manager") {
        eprintln!("Could not set the desktop application identity: {error}");
    }
    // The bridge wires the service layer to the UI: its sink carries every
    // background event into the window, and the returned handle keeps the
    // refresh timer alive. It must outlive the event loop (a dropped Slint
    // timer stops firing), hence `_bridge` lives until the end of run().
    let (sink, _bridge) = bridge::connect(&window, state.clone());
    let _desktop = desktop::connect(&window, state.clone(), sink.clone());
    let _core_change = core_change_view::connect(&window, state.clone());
    #[cfg(target_os = "linux")]
    let service = match authority.start(state.clone(), sink.clone(), _desktop.ipc_show_handler()) {
        Ok(service) => service,
        Err(error) => {
            drop(_guard);
            rt.block_on(app_core::shutdown_all(state, sink));
            return Err(error);
        }
    };

    let result = window
        .show()
        .map_err(|e| format!("Could not show AppWindow: {e}"))
        .and_then(|()| {
            #[cfg(target_os = "linux")]
            slint::invoke_from_event_loop(service.ready_callback())
                .map_err(|e| format!("Could not queue UI readiness: {e}"))?;
            // Bootstrap failure must not start boot/scheduler/auto-backup work.
            // IPC Ready is published only on a subsequent real UI turn.
            tokio::spawn(app_core::run_scheduler(state.clone(), sink.clone()));
            tokio::spawn(app_core::run_auto_backups(state.clone(), sink.clone()));
            tokio::spawn({
                let state = state.clone();
                let sink = sink.clone();
                async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    app_core::boot_autostart(state, sink).await;
                }
            });
            slint::run_event_loop_until_quit().map_err(|e| format!("Slint event loop failed: {e}"))
        });

    // Window closed: leave the runtime context, then gracefully stop every
    // running server before the process exits. The bridge sink stays valid —
    // events into a channel whose receiver already ended are swallowed.
    drop(_guard);
    rt.block_on(async {
        app_core::shutdown_all(state, sink).await;
        #[cfg(target_os = "linux")]
        service.close().await;
    });
    // Parameter `authority` outlives local runtime/controller destruction.
    result
}

/// Unchanged production lifecycle for platforms outside the Linux IPC contract.
#[cfg(not(target_os = "linux"))]
fn run_other_platforms() {
    let settings = services::settings::Settings::load();
    let font_choices = (settings.ui_font.clone(), settings.code_font.clone());
    startup::apply(settings.ui_scale);
    let rt = tokio::runtime::Runtime::new().expect("failed to create tokio runtime");
    let _guard = rt.enter();
    let servers_dir = settings.servers_dir();
    let state = Arc::new(app_core::CoreState::with_notifications(
        settings,
        services::notify::Dispatcher::native(),
    ));
    std::fs::create_dir_all(servers_dir).ok();
    let window = AppWindow::new().expect("failed to create AppWindow");
    font_view::apply_startup(&window, &font_choices.0, &font_choices.1);
    if let Err(error) = slint::set_xdg_app_id("dev.mcsm.manager") {
        eprintln!("Could not set the desktop application identity: {error}");
    }
    let (sink, _bridge) = bridge::connect(&window, state.clone());
    let _desktop = desktop::connect(&window, state.clone(), sink.clone());
    let _core_change = core_change_view::connect(&window, state.clone());
    tokio::spawn(app_core::run_scheduler(state.clone(), sink.clone()));
    tokio::spawn(app_core::run_auto_backups(state.clone(), sink.clone()));
    tokio::spawn({
        let state = state.clone();
        let sink = sink.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            app_core::boot_autostart(state, sink).await;
        }
    });
    window.show().expect("failed to show AppWindow");
    slint::run_event_loop_until_quit().expect("Slint event loop failed");
    drop(_guard);
    rt.block_on(app_core::shutdown_all(state, sink));
}
