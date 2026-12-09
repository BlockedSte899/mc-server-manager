//! Real Core popup pointer/keyboard/a11y states on Slint's headless backend.
//! No production controllers, network, chooser, clipboard or native GUI.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, WizardModel};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle,
};
use std::collections::BTreeSet;

#[derive(Debug)]
struct PopupGeometry {
    origin: slint::LogicalPosition,
    size: slint::LogicalSize,
    visible_height: f32,
    content_height: f32,
    content_y: f32,
    above: bool,
}

fn geometry(app: &AppWindow) -> PopupGeometry {
    let label = element(app, "WizardCombo::probe-popup-geometry")
        .accessible_label()
        .unwrap();
    let fields: Vec<_> = label.split('|').collect();
    assert_eq!(fields.len(), 8, "{label}");
    let number = |i: usize| fields[i].parse::<f32>().unwrap();
    PopupGeometry {
        origin: slint::LogicalPosition::new(number(0), number(1)),
        size: slint::LogicalSize::new(number(2), number(3)),
        visible_height: number(4),
        content_height: number(5),
        content_y: number(6),
        above: fields[7] == "above",
    }
}

fn viewport(app: &AppWindow) -> ElementHandle {
    element(app, "WizardCombo::option-scroll")
        .query_descendants()
        .match_type_name("Flickable")
        .find_first()
        .unwrap()
}

fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn row(app: &AppWindow, name: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, "WizardCombo::option-row")
        .find(|r| r.accessible_label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing core {name}"))
}
fn state(app: &AppWindow, name: &str) -> Vec<String> {
    let label = ElementHandle::find_by_element_id(app, "WizardCombo::probe-option-state")
        .filter_map(|p| p.accessible_label())
        .find(|value| value.starts_with(&format!("{name}|")))
        .unwrap();
    label.split('|').map(str::to_owned).collect()
}
fn key(app: &AppWindow, key: Key) {
    let text: slint::SharedString = key.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn hover(app: &AppWindow, target: &ElementHandle) {
    // Slint 1.18.1's public absolute_position() is popup-local. The
    // popup-aware absolute_center() used by single_click() is private.
    // Read the bounded placement and measure the actual scrollport, without
    // reproducing the sizing/side-selection formula in the test.
    let popup = geometry(app);
    let p = target.absolute_position();
    let s = target.size();
    let view = viewport(app);
    let vp = view.absolute_position();
    let vs = view.size();
    let position = slint::LogicalPosition::new(
        popup.origin.x + p.x + s.width / 2.,
        popup.origin.y + p.y + s.height / 2.,
    );
    assert!(p.x + s.width / 2. >= vp.x && p.x + s.width / 2. < vp.x + vs.width);
    assert!(p.y + s.height / 2. >= vp.y && p.y + s.height / 2. < vp.y + vs.height);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
}

fn fully_inside(row: &ElementHandle, view: &ElementHandle) -> bool {
    let p = row.absolute_position();
    let s = row.size();
    let v = view.absolute_position();
    let vs = view.size();
    p.x >= v.x - 0.1
        && p.y >= v.y - 0.1
        && p.x + s.width <= v.x + vs.width + 0.1
        && p.y + s.height <= v.y + vs.height + 0.1
}

fn assert_popup_bounds(app: &AppWindow) -> PopupGeometry {
    let popup = geometry(app);
    let body = element(app, "WizardScreen::body");
    let bp = body.absolute_position();
    let window = app.window().size().to_logical(app.window().scale_factor());
    let frame = element(app, "WizardCombo::popup-frame");
    assert_eq!(frame.size(), popup.size);
    assert_eq!(
        frame.absolute_position(),
        slint::LogicalPosition::new(0., 0.)
    );
    assert!(popup.origin.x >= 0. && popup.origin.x + popup.size.width <= window.width + 0.1);
    assert!(popup.origin.y >= bp.y + 3.9, "{popup:?}");
    assert!(
        popup.origin.y + popup.size.height <= bp.y + body.size().height - 3.9,
        "{popup:?}"
    );
    assert!(popup.origin.y + popup.size.height <= window.height - 3.9);
    assert!((44.0..=268.0).contains(&popup.size.height), "{popup:?}");
    assert!(((popup.size.height - 12.) / 32.).fract().abs() < 0.01);
    let anchor = element(app, "WizardScreen::core");
    let ap = anchor.absolute_position();
    if popup.above {
        assert!(popup.origin.y + popup.size.height <= ap.y + 0.1);
    } else {
        assert!(popup.origin.y >= ap.y + anchor.size().height - 0.1);
    }
    let view = viewport(app);
    assert!(fully_inside(&view, &frame));
    assert!(view.absolute_position().x >= frame.absolute_position().x + 5.9);
    assert!(view.absolute_position().y >= frame.absolute_position().y + 5.9);
    assert!((view.size().height - popup.visible_height).abs() < 0.1);
    assert!((popup.content_height - 320.).abs() < 0.1, "{popup:?}");
    popup
}

// Real wheel input at an empty form margin, not inside a nested viewport.
fn outer_scroll(app: &AppWindow, delta_y: f32) {
    let body = element(app, "WizardScreen::body");
    let p = body.absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + 8., p.y + body.size().height / 2.),
        delta_x: 0.,
        delta_y,
    });
}

fn all_ten_reachable(app: &AppWindow) {
    let scroll = element(app, "WizardCombo::option-scroll");
    scroll.scroll(0., 10000.);
    let mut seen = BTreeSet::new();
    let selected = app.global::<WizardModel>().get_core();
    for _ in 0..12 {
        let view = viewport(app);
        for r in ElementHandle::find_by_element_id(app, "WizardCombo::option-row") {
            if fully_inside(&r, &view) {
                let name = r.accessible_label().unwrap();
                assert_eq!(r.accessible_checkable(), Some(true));
                assert_eq!(r.accessible_checked(), Some(name == selected));
                seen.insert(name.to_string());
            }
        }
        // Not a private content-y setter: dispatches public PointerScrolled
        // at the popup's own center using Slint's popup-aware input mapping.
        scroll.scroll(0., -32.);
    }
    assert_eq!(
        seen,
        [
            "velocity", "paper", "purpur", "spigot", "bukkit", "vanilla", "fabric", "quilt",
            "forge", "neoforge"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    let popup = assert_popup_bounds(app);
    assert!((popup.content_y + popup.content_height - popup.visible_height).abs() < 0.1);
    assert!(
        fully_inside(&row(app, "neoforge"), &viewport(app)),
        "last row must be entirely visible at the actual scroll end"
    );
    assert_eq!(app.global::<WizardModel>().get_core(), selected);
}

async fn geometry_and_scroll_regression(app: &AppWindow) {
    let mut sides = BTreeSet::new();
    let mut heights = BTreeSet::new();
    let mut anchor_positions = BTreeSet::new();
    // 940x500 is deliberately below the production minimum: a headless
    // constrained-scrollport stress case, NOT a newly supported window size.
    for (width, height) in [
        (1280., 820.),
        (940., 620.),
        (1280., 640.),
        (940., 740.),
        (940., 500.),
    ] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        for (language, light) in [("en", false), ("ru", true)] {
            for expanded in [false, true] {
                gallery::show(app, "wizard", language, light).unwrap();
                let model = app.global::<WizardModel>();
                model.set_custom_version_open(expanded);
                model.set_manual_java_open(true);
                let core = element(app, "WizardScreen::core");
                for target_y in [None, Some(12.), Some(height / 2. - 17.)] {
                    outer_scroll(app, 10000.);
                    if let Some(y) = target_y {
                        let body_y = element(app, "WizardScreen::body").absolute_position().y;
                        outer_scroll(app, body_y + y - core.absolute_position().y);
                    }
                    core.single_click(PointerEventButton::Left).await;
                    let popup = assert_popup_bounds(app);
                    sides.insert(popup.above);
                    heights.insert(popup.size.height.round() as i32);
                    anchor_positions.insert(core.absolute_position().y.round() as i32);
                    eprintln!(
                        "popup {width}x{height} {language} expanded={expanded} target={target_y:?} anchor={:?} {popup:?}",
                        core.absolute_position()
                    );
                    all_ten_reachable(app);
                    row(app, "neoforge")
                        .single_click(PointerEventButton::Left)
                        .await;
                    assert_eq!(model.get_core(), "neoforge");
                    core.single_click(PointerEventButton::Left).await;
                    element(app, "WizardCombo::option-scroll").scroll(0., -10000.);
                    assert_eq!(row(app, "neoforge").accessible_checked(), Some(true));
                    assert_eq!(
                        ElementHandle::find_by_element_id(app, "WizardCombo::option-check").count(),
                        1
                    );
                    key(app, Key::Escape);
                    key(app, Key::Home);
                    assert_eq!(model.get_core(), "velocity");
                    key(app, Key::End);
                    assert_eq!(model.get_core(), "neoforge");
                    key(app, Key::Return);
                    element(app, "WizardCombo::option-scroll").scroll(0., 10000.);
                    row(app, "paper").invoke_accessible_default_action();
                    assert_eq!(model.get_core(), "paper");
                }
            }
        }
    }
    assert_eq!(sides.len(), 2, "exercise both above and below placement");
    assert!(heights.len() > 1, "exercise bounded viewport shrinking");
    assert!(anchor_positions.len() > 3, "exercise real form scrolling");
    // Resize with the popup open: re-evaluate bounds, not only the next open.
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    gallery::show(app, "wizard", "ru", true).unwrap();
    outer_scroll(app, 10000.);
    // Isolate resize from pointer-click/focus-reveal timing after the preceding
    // intentionally undersized-window stress case. Use the real a11y action.
    element(app, "WizardScreen::core").invoke_accessible_expand_action();
    assert_popup_bounds(app);
    for (width, height) in [(940., 620.), (1280., 700.), (940., 740.)] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        let (tx, rx) = tokio::sync::oneshot::channel();
        slint::invoke_from_event_loop(move || tx.send(()).unwrap()).unwrap();
        rx.await.unwrap();
        assert_popup_bounds(app);
        all_ten_reachable(app);
    }
    key(app, Key::Escape);
}

#[test]
fn core_popup_selected_hover_are_distinct_and_selection_remains_authoritative() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app = AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        gallery::wire_wizard_demo(&app);
        app.show().unwrap();
        for (width, height) in [(1280., 820.), (940., 620.)] {
            app.window()
                .set_size(slint::LogicalSize::new(width, height));
            for (language, light) in [("en", false), ("ru", true), ("en", true), ("ru", false)] {
                gallery::show(&app, "wizard", language, light).unwrap();
                let model = app.global::<WizardModel>();
                assert_eq!(model.get_core(), "paper");
                let core = element(&app, "WizardScreen::core");
                core.single_click(PointerEventButton::Left).await;
                let paper = row(&app, "paper");
                let purpur = row(&app, "purpur");
                assert_eq!(paper.accessible_checkable(), Some(true));
                assert_eq!(paper.accessible_checked(), Some(true));
                assert_eq!(purpur.accessible_checked(), Some(false));
                let catalog: Vec<_> =
                    ElementHandle::find_by_element_id(&app, "WizardCombo::option-row")
                        .filter_map(|r| r.accessible_label())
                        .collect();
                assert_eq!(
                    ElementHandle::find_by_element_id(&app, "WizardCombo::option-check").count(),
                    1
                );
                let paper_fill = state(&app, "paper")[3].clone();
                hover(&app, &purpur);
                let hovered = state(&app, "purpur");
                assert_eq!(&hovered[1..3], ["unselected", "hover"]);
                assert_eq!(state(&app, "paper")[1], "selected");
                assert_eq!(state(&app, "paper")[2], "rest");
                assert_ne!(
                    paper_fill, hovered[3],
                    "selected fill differs from hovered unselected fill"
                );
                assert_eq!(
                    state(&app, "paper")[3],
                    paper_fill,
                    "hover elsewhere never repaints the selected option"
                );
                assert_eq!(model.get_core(), "paper", "hover must not select");
                assert_eq!(paper.accessible_checked(), Some(true));
                assert_eq!(purpur.accessible_checked(), Some(false));
                assert_eq!(
                    ElementHandle::find_by_element_id(&app, "WizardCombo::option-row")
                        .filter_map(|r| r.accessible_label())
                        .collect::<Vec<_>>(),
                    catalog,
                    "pointer movement preserves catalog order and labels"
                );
                hover(&app, &paper);
                assert_eq!(&state(&app, "paper")[1..3], ["selected", "hover"]);
                assert_eq!(state(&app, "paper")[3], paper_fill);
                assert_eq!(
                    ElementHandle::find_by_element_id(&app, "WizardCombo::option-check").count(),
                    1
                );
                hover(&app, &purpur);
                purpur.invoke_accessible_default_action();
                assert_eq!(
                    model.get_core(),
                    "purpur",
                    "same authoritative callback handles accessibility"
                );
                assert_eq!(core.accessible_value().as_deref(), Some("purpur"));
                core.single_click(PointerEventButton::Left).await;
                assert_eq!(row(&app, "paper").accessible_checked(), Some(false));
                assert_eq!(row(&app, "purpur").accessible_checked(), Some(true));
                let check = element(&app, "WizardCombo::option-check");
                assert!(
                    check.absolute_position().x > row(&app, "purpur").absolute_position().x + 34.
                );
                key(&app, Key::Escape);
                // Existing combo keyboard behavior: Home commits first row;
                // Down commits next. Pointer hover did not take that ownership.
                key(&app, Key::Home);
                assert_eq!(model.get_core(), "velocity");
                key(&app, Key::DownArrow);
                assert_eq!(model.get_core(), "paper");
                key(&app, Key::Return);
                assert_eq!(row(&app, "paper").accessible_checked(), Some(true));
                assert_eq!(row(&app, "purpur").accessible_checked(), Some(false));
                assert_eq!(
                    ElementHandle::find_by_element_id(&app, "WizardCombo::option-check").count(),
                    1
                );
                key(&app, Key::Escape);
            }
        }
        geometry_and_scroll_regression(&app).await;
        app.hide().unwrap();
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
