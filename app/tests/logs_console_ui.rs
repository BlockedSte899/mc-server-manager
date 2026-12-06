//! Kept test name; one process-global Slint backend per integration binary.
#[path = "support/logs_console_scenarios.rs"]
mod scenarios;

#[test]
fn focused_live_page_pin_tail_eviction_and_independent_shared_logs() {
    scenarios::focused_live_page_pin_tail_eviction_and_independent_shared_logs();
}
