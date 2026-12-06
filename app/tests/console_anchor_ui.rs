//! Separate binary from logs_console_ui: backend initialization is process-global.
#[path = "support/logs_console_scenarios.rs"]
mod scenarios;

#[test]
fn viewport_identity_anchor_below_detached_pin_console_and_logs() {
    scenarios::viewport_identity_anchor_below_detached_pin_console_and_logs();
}
