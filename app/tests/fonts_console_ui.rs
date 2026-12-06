//! The same retained native selection/scroll/eviction/clipboard regression,
//! now on the real bundled Monocraft face, never on the OS clipboard.
#[path = "support/logs_console_scenarios.rs"]
mod scenarios;

#[test]
fn monocraft_native_console_logs_selection_after_offscreen_wheel_and_eviction() {
    scenarios::original_native_selection_with_font("monocraft");
}
