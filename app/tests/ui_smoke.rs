//! Headless smoke tests for the Slint UI layer (stage 2).
//!
//! Runs on the Slint testing backend (`i-slint-backend-testing`), which
//! simulates a windowing system: no display, no tokio runtime, no
//! `run()` — the test only exercises the UI component and its globals,
//! exactly what the embedded Slint MCP server would see from the outside
//! (element ids via debug info + accessible-label values).
//!
//! Note: `init_integration_test_with_system_time()` can only be called
//! once per process, so all checks live in this single test function.

use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use mc_server_manager_lib::{
    AppWindow, ImportModel, Nav, ServerItem, ServersModel, ToastItem, ToastsModel,
};

#[test]
fn ui_smoke() {
    i_slint_backend_testing::init_integration_test_with_system_time();

    slint::spawn_local(app_smoke()).unwrap();
    slint::run_event_loop().unwrap();
}

/// Mirror of the bridge's `ToastsModel.push` handler, UI side only: push
/// into the VecModel and trim past TOAST_LIMIT. The 4.5 s auto-hide timer
/// is bridge work (this test stays tokio/runtime-free) — hiding is
/// imitated by removing the oldest row, which is exactly what the timer
/// does.
async fn smoke_checks() {
    // ── Window creation with empty models must not panic ────────────
    let app = AppWindow::new().expect("AppWindow must instantiate on the testing backend");
    // Stage5e Back is a controller action rather than placeholder Slint logic.
    // This presentation-only test supplies its navigation adapter; the unified
    // lib chain tests the real production controller instead.
    app.global::<ImportModel>().on_back({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                app.global::<Nav>().set_current_screen("servers".into());
            }
        }
    });
    app.show().expect("the testing backend accepts show()");

    assert_eq!(app.get_current_screen().to_string(), "servers");
    assert_eq!(app.get_app_name(), "BrassMC");
    assert_eq!(app.get_server_count(), 0, "empty model → server-count 0");
    assert!(!app.get_has_servers(), "empty model → has-servers false");
    assert_eq!(app.get_toast_count(), 0, "empty model → no toasts");

    // Testable-state probes carry the same values into the accessibility
    // tree — the channel the Slint MCP serves (element id + label).
    for (element_id, expected) in [
        ("AppWindow::probe-app-name", "BrassMC"),
        ("AppWindow::probe-current-screen", "servers"),
        ("AppWindow::probe-server-count", "0"),
        ("AppWindow::probe-has-servers", "false"),
        ("AppWindow::probe-toast-count", "0"),
    ] {
        assert_eq!(
            find_probe(&app, element_id).accessible_label().as_deref(),
            Some(expected),
            "probe {element_id}"
        );
    }

    // The confirm-dialog probe lives with the servers screen (closed).
    assert_eq!(
        find_probe(&app, "ServersScreen::probe-confirm-dialog")
            .accessible_label()
            .as_deref(),
        Some("closed"),
        "no dialog opened yet"
    );

    // ── Server cards: push one item, counters and probes follow ─────
    let items = Rc::new(VecModel::<ServerItem>::default());
    app.global::<ServersModel>()
        .set_items(ModelRc::from(items.clone()));
    items.push(ServerItem {
        id: "alpha".into(),
        name: "Alpha".into(),
        name_initial: "A".into(),
        loader_version: "".into(),
        status: "stopped".into(),
        core: "vanilla".into(),
        mc_version: "1.20.4".into(),
        is_proxy: false,
        players_online: -1,
        cpu_percent: -1.0,
        mem_used_mib: 0,
        mem_max_mib: 4096,
        icon: slint::Image::default(),
    });
    assert_eq!(app.get_server_count(), 1, "model row → server-count 1");
    assert!(app.get_has_servers(), "model row → has-servers true");
    assert_eq!(
        find_probe(&app, "AppWindow::probe-has-servers")
            .accessible_label()
            .as_deref(),
        Some("true"),
        "probe follows the model"
    );

    // Action buttons are clickable by accessible name.
    for label in ["New Server", "Start", "Server configuration"] {
        assert!(
            ElementHandle::find_by_accessible_label(&app, label)
                .next()
                .is_some(),
            "'{label}' must be findable on the servers screen"
        );
    }
    for label in ["Velocity Proxy", "Import", "Restart", "Console"] {
        assert!(ElementHandle::find_by_accessible_label(&app, label)
            .next()
            .is_none());
    }

    // Delete opens the confirmation dialog; its state shows up in the probe.
    let delete = only_button(&app, "Delete");
    delete.single_click(PointerEventButton::Left).await;
    assert_eq!(
        find_probe(&app, "ServersScreen::probe-confirm-dialog")
            .accessible_label()
            .as_deref(),
        Some("delete"),
        "delete confirmation dialog opened"
    );

    // Cancel dismisses the dialog (the delete command itself fires in
    // bridge.rs, which is not wired in this test).
    let cancel = only_button(&app, "Cancel");
    cancel.single_click(PointerEventButton::Left).await;
    assert_eq!(
        find_probe(&app, "ServersScreen::probe-confirm-dialog")
            .accessible_label()
            .as_deref(),
        Some("closed"),
        "dialog closed again"
    );

    // ── Navigation: placeholder screen + "Back to Servers" button ────
    app.global::<Nav>().set_current_screen("import".into());
    assert_eq!(app.get_current_screen().to_string(), "import");

    assert!(
        ElementHandle::find_by_accessible_label(&app, "New Server")
            .next()
            .is_none(),
        "servers screen (and its buttons) is gone while navigated away"
    );
    assert!(
        ElementHandle::find_by_element_id(&app, "ServersScreen::probe-confirm-dialog")
            .next()
            .is_none(),
        "screen-owned probe goes away with the screen"
    );
    let back = only_button(&app, "Back to Servers");
    back.single_click(PointerEventButton::Left).await;
    assert_eq!(
        app.get_current_screen().to_string(),
        "servers",
        "placeholder nav button returns to the servers screen"
    );
    // Screen-owned probes come back with the screen; per-window probes
    // survived the navigation round-trip.
    assert_eq!(
        find_probe(&app, "ServersScreen::probe-confirm-dialog")
            .accessible_label()
            .as_deref(),
        Some("closed"),
        "servers screen (with its dialog probe) is restored"
    );
    assert_eq!(
        find_probe(&app, "AppWindow::probe-current-screen")
            .accessible_label()
            .as_deref(),
        Some("servers"),
        "root probes survive navigation"
    );

    // ── Toasts: the push helper bumps the counter, limited to 5 ──────
    let toasts = app.global::<ToastsModel>();
    let toasts_model = Rc::new(VecModel::<ToastItem>::default());
    toasts.set_items(ModelRc::from(toasts_model.clone()));
    {
        let model = toasts_model.clone();
        toasts.on_push(move |message, kind| {
            model.push(ToastItem { message, kind });
            // TOAST_LIMIT = 5 in bridge.rs: drop the oldest ones.
            while model.row_count() > 5 {
                model.remove(0);
            }
        });
    }
    // Push six toasts, one over the limit (5, TOAST_LIMIT in bridge.rs):
    // exactly five must remain, the oldest ("0") is the one trimmed and the
    // surviving labels stay in push order (no trim desync).
    for i in 0..6 {
        toasts.invoke_push(i.to_string().into(), "info".into());
    }
    assert_eq!(
        app.get_toast_count() as usize,
        5, // TOAST_LIMIT in bridge.rs
        "pushed more than the limit"
    );
    assert_eq!(
        app.get_toast_count() as usize,
        toasts_model.row_count(),
        "counter mirrors the row count"
    );
    // Row 0 ("0") was removed; survivors keep their push order.
    let messages: Vec<String> = (0..toasts_model.row_count())
        .filter_map(|row| toasts_model.row_data(row).map(|t| t.message.to_string()))
        .collect();
    assert_eq!(
        messages,
        ["1", "2", "3", "4", "5"],
        "oldest toast dropped, labels stay in sync"
    );
    assert_eq!(
        find_probe(&app, "AppWindow::probe-toast-count")
            .accessible_label()
            .as_deref(),
        Some("5"),
        "toast probe mirrors the model"
    );

    // Auto-hide imitation: the bridge removes the oldest row when its
    // 4.5 s timer fires; the counters must follow the model change.
    toasts_model.remove(0);
    assert_eq!(app.get_toast_count(), 4);
    assert_eq!(
        find_probe(&app, "AppWindow::probe-toast-count")
            .accessible_label()
            .as_deref(),
        Some("4"),
        "toast probe follows auto-hide"
    );

    slint::quit_event_loop().unwrap();
}

/// All checks in one future; failing assertions abort it and the panic
/// surfaces through `run_event_loop()`, failing the test.
async fn app_smoke() {
    smoke_checks().await;
}

/// The single element with the given accessible-label; a failing lookup
/// is a broken contract expectation.
fn only_button(app: &AppWindow, label: &'static str) -> ElementHandle {
    let mut found = ElementHandle::find_by_accessible_label(app, label);
    let first = found
        .next()
        .expect("button must be findable by accessible-label");
    assert!(found.next().is_none(), "expected exactly one '{label}'");
    first
}

/// The single probe element with the given qualified element id.
fn find_probe(app: &AppWindow, element_id: &'static str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, element_id)
        .next()
        .expect("probe must exist")
}
