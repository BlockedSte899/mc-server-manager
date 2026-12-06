//! Exact offscreen-wheel/eviction/wheel-back flow, in its own backend process.
#[path = "support/logs_console_scenarios.rs"]
mod scenarios;

#[test]
fn original_native_selection_after_offscreen_wheel_and_eviction() {
    scenarios::original_native_selection_after_offscreen_wheel_and_eviction();
}
