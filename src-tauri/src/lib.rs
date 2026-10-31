// Slint migration stage 1b: the old webview shell is gone. This crate is the
// application library — it wires the UI-agnostic service layer (`services/`)
// and the application core (`app_core.rs`) to a minimal Slint window. All
// event delivery goes through the `EventSink` boundary, so nothing here
// depends on a specific GUI runtime beyond this entry point.
pub mod app_core;
mod bridge;
pub mod services;

slint::include_modules!();

use std::sync::Arc;
use std::time::Duration;

/// Application entry point: builds the tokio runtime, boots the background
/// services, then runs the Slint event loop until the window closes. On exit
/// every running server is shut down gracefully.
pub fn run() {
    let settings = services::settings::Settings::load();

    // Slint reads SLINT_SCALE_FACTOR when the window is created, so the
    // variable has to be set before `AppWindow::new()` (same behavior as the
    // old WebKitGTK zoom handling, driven by the ui_scale percent setting).
    if settings.ui_scale != 100 {
        // Clamp to 0.5..=3.0: a corrupt settings.json (0, negative or huge
        // values) must not break window creation via SLINT_SCALE_FACTOR.
        let factor = settings.ui_scale.clamp(50, 300) as f64 / 100.0;
        std::env::set_var("SLINT_SCALE_FACTOR", format!("{factor}"));
    }

    let rt = tokio::runtime::Runtime::new().expect("failed to create tokio runtime");
    // The runtime guard must outlive the Slint event loop: services call
    // tokio::spawn internally, and the stage-2 UI callbacks will rely on the
    // entered context. Do not drop it before run_event_loop returns.
    let _guard = rt.enter();

    let servers_dir = settings.servers_dir();
    let state = Arc::new(app_core::CoreState::new(settings));

    std::fs::create_dir_all(servers_dir).ok();

    let window = AppWindow::new().expect("failed to create AppWindow");
    // The bridge wires the service layer to the UI: its sink carries every
    // background event into the window, and the returned handle keeps the
    // refresh timer alive. It must outlive the event loop (a dropped Slint
    // timer stops firing), hence `_bridge` lives until the end of run().
    let (sink, _bridge) = bridge::connect(&window, state.clone());

    // Background services keep running on the tokio runtime while the Slint
    // event loop drives the UI.
    tokio::spawn(app_core::run_scheduler(state.clone(), sink.clone()));
    tokio::spawn(app_core::run_auto_backups(state.clone(), sink.clone()));
    tokio::spawn({
        let state = state.clone();
        let sink = sink.clone();
        async move {
            // Same 3 s delay as the original setup hook: give the UI a moment
            // to come up before servers start spawning.
            tokio::time::sleep(Duration::from_secs(3)).await;
            app_core::boot_autostart(state, sink).await;
        }
    });

    window.show().expect("failed to show AppWindow");
    slint::run_event_loop().expect("Slint event loop failed");

    // Window closed: leave the runtime context, then gracefully stop every
    // running server before the process exits. The bridge sink stays valid —
    // events into a channel whose receiver already ended are swallowed.
    drop(_guard);
    rt.block_on(app_core::shutdown_all(state, sink));
}
