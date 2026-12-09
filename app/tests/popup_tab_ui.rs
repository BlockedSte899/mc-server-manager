//! Actual production components, pinned headless backend, synthetic models only.
//! Written under the OOM restriction; execution is deliberately NOT claimed.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, LogicalSize, ModelRc, VecModel,
};
use std::{cell::Cell, rc::Rc, time::Duration};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn chord(app: &AppWindow, modifier: Key, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: modifier.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: modifier.into(),
    });
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn expand(app: &AppWindow, combo: &ElementHandle) {
    combo.invoke_accessible_expand_action();
    turn().await;
    assert_eq!(combo.accessible_expanded(), Some(true));
    chord(app, Key::Control, Key::Tab);
    assert_eq!(
        combo.accessible_expanded(),
        Some(true),
        "Ctrl+Tab is NOT a plain traversal dismissal"
    );
}
async fn traverse(app: &AppWindow, combo: &ElementHandle, direction: u8) {
    match direction {
        0 => key(app, Key::Tab),
        1 => chord(app, Key::Shift, Key::Tab),
        2 => key(app, Key::Backtab),
        _ => unreachable!(),
    }
    turn().await;
    assert_eq!(
        combo.accessible_expanded(),
        Some(false),
        "traversal must close the popup"
    );
}
fn replace(app: &AppWindow, value: &str) {
    chord(app, Key::Control, "a");
    key(app, value);
}

fn popup_row_inside(app: &AppWindow, scroll_id: &str, row_id: &str, value: &str) -> ElementHandle {
    let view = e(app, scroll_id)
        .query_descendants()
        .match_type_name("Flickable")
        .find_first()
        .unwrap();
    let row = ElementHandle::find_by_element_id(app, row_id)
        .find(|row| row.accessible_label().as_deref() == Some(value))
        .unwrap_or_else(|| panic!("missing popup row {row_id}/{value}"));
    let p = row.absolute_position();
    let s = row.size();
    let v = view.absolute_position();
    let vs = view.size();
    assert_eq!(s.height, 32.);
    assert!(
        p.x >= v.x - 0.1
            && p.y >= v.y - 0.1
            && p.x + s.width <= v.x + vs.width + 0.1
            && p.y + s.height <= v.y + vs.height + 0.1,
        "{row_id}/{value}: {p:?}/{s:?} outside popup viewport {v:?}/{vs:?}"
    );
    view
}

async fn scroll_keys(
    app: &AppWindow,
    combo: &ElementHandle,
    scroll_id: &str,
    row_id: &str,
    first: &str,
    last: &str,
) {
    expand(app, combo).await;
    for (pressed, expected) in [
        (Key::End, last),
        (Key::DownArrow, last),
        (Key::Home, first),
        (Key::UpArrow, first),
    ] {
        key(app, pressed);
        turn().await;
        assert_eq!(combo.accessible_value().as_deref(), Some(expected));
        popup_row_inside(app, scroll_id, row_id, expected);
    }
    // Same selected index, DIFFERENT scroll offset: a repeated Home must reveal
    // the first row too, not depend solely on a changed selected-value binding.
    let view = popup_row_inside(app, scroll_id, row_id, first);
    view.scroll(0., -10000.);
    turn().await;
    popup_row_inside(app, scroll_id, row_id, last);
    key(app, Key::Home);
    turn().await;
    popup_row_inside(app, scroll_id, row_id, first);
    key(app, Key::End);
    turn().await;
    key(app, Key::Escape);
    expand(app, combo).await;
    assert_eq!(combo.accessible_value().as_deref(), Some(last));
    popup_row_inside(app, scroll_id, row_id, last);
    key(app, Key::Escape);
}

fn long_options() -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        (0..18)
            .map(|i| format!("fixture-{i:02}").into())
            .collect::<Vec<_>>(),
    ))
}

async fn scroll_scenarios(app: &AppWindow, language: &str) {
    gallery::show(app, "launch", language, false).unwrap();
    let preset = e(app, "LaunchTab::min-ram")
        .query_descendants()
        .match_id("ThemedRamEdit::presets")
        .find_first()
        .unwrap();
    assert_eq!(preset.size(), LogicalSize::new(34., 34.));
    scroll_keys(
        app,
        &preset,
        "ThemedComboBox::options",
        "ThemedComboBox::option-row",
        "512",
        "16384",
    )
    .await;

    gallery::show(app, "plugins-reference-popular", language, false).unwrap();
    app.global::<ModsModel>().set_mc_versions(long_options());
    let weak = app.as_weak();
    app.global::<ModsModel>().on_version_selected(move |value| {
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_mc_version(value);
        }
    });
    scroll_keys(
        app,
        &e(app, "ModsTab::mc"),
        "ModsSelect::options",
        "ModsSelect::option-row",
        "fixture-00",
        "fixture-17",
    )
    .await;

    gallery::show(app, "wizard", language, false).unwrap();
    app.global::<WizardModel>().set_versions(long_options());
    let weak = app.as_weak();
    app.global::<WizardModel>().on_version_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            app.global::<WizardModel>().set_mc_version(value);
        }
    });
    scroll_keys(
        app,
        &e(app, "WizardScreen::version-choice"),
        "WizardCombo::option-scroll",
        "WizardCombo::option-row",
        "fixture-00",
        "fixture-17",
    )
    .await;

    gallery::show(app, "launch-version", language, false).unwrap();
    app.global::<LaunchModel>().set_versions(long_options());
    let weak = app.as_weak();
    app.global::<LaunchModel>().on_select_version(move |value| {
        if let Some(app) = weak.upgrade() {
            app.global::<LaunchModel>().set_picked_version(value);
        }
    });
    scroll_keys(
        app,
        &e(app, "LaunchTab::version-options"),
        "VersionCombo::options",
        "VersionCombo::option-row",
        "fixture-00",
        "fixture-17",
    )
    .await;
}

async fn scenarios(app: &AppWindow, language: &str) {
    gallery::show(app, "launch", language, false).unwrap();
    let launch = app.global::<LaunchModel>();
    launch.set_min_ram("1792".into());
    launch.set_max_ram("5632".into());
    let preset = e(app, "LaunchTab::min-ram")
        .query_descendants()
        .match_id("ThemedRamEdit::presets")
        .find_first()
        .unwrap();
    for direction in 0..3 {
        expand(app, &preset).await;
        traverse(app, &preset, direction).await;
        replace(app, if direction == 0 { "7777" } else { "2304" });
        if direction == 0 {
            assert_eq!(
                launch.get_max_ram(),
                "7777",
                "Tab must focus the next MB input ONCE"
            );
            assert_eq!(launch.get_min_ram(), "1792");
        } else {
            assert_eq!(
                launch.get_min_ram(),
                "2304",
                "Shift+Tab/Backtab must focus the prior native input"
            );
            assert_eq!(launch.get_max_ram(), "7777");
        }
    }

    gallery::show(app, "plugins-reference-popular", language, false).unwrap();
    let mods = app.global::<ModsModel>();
    let weak = app.as_weak();
    mods.on_query_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_query(value);
        }
    });
    let mc = e(app, "ModsTab::mc");
    expand(app, &mc).await;
    traverse(app, &mc, 0).await;
    replace(app, "tab-only-fixture");
    assert_eq!(
        mods.get_query(),
        "tab-only-fixture",
        "ModsSelect Tab must reach the real query input"
    );
    for direction in [1, 2] {
        // The previous focusable action is the custom-filter disclosure.
        // Close it again after proving the actual focused button activates.
        expand(app, &mc).await;
        traverse(app, &mc, direction).await;
        key(app, " ");
        assert!(ElementHandle::find_by_element_id(app, "ModsTab::mc-custom")
            .next()
            .is_some());
        e(app, "ModsTab::custom-toggle").invoke_accessible_default_action();
    }

    gallery::show(app, "wizard", language, false).unwrap();
    let wizard = app.global::<WizardModel>();
    wizard.set_versions(ModelRc::new(VecModel::from(vec![
        "1.21.1".into(),
        "1.21.2".into(),
    ])));
    let loads = Rc::new(Cell::new(0));
    let count = loads.clone();
    wizard.on_load_versions(move || count.set(count.get() + 1)); // no real catalog
    let versions = e(app, "WizardScreen::version-choice");
    expand(app, &versions).await;
    traverse(app, &versions, 0).await;
    key(app, " ");
    assert!(
        wizard.get_custom_version_open(),
        "WizardCombo Tab must reach its disclosure"
    );
    wizard.set_custom_version_open(false);
    for direction in [1, 2] {
        let before = loads.get();
        expand(app, &versions).await;
        traverse(app, &versions, direction).await;
        key(app, " ");
        assert_eq!(
            loads.get(),
            before + 1,
            "reverse traversal must reach Load versions, not a hidden popup"
        );
    }

    gallery::show(app, "launch-version", language, false).unwrap();
    let launch = app.global::<LaunchModel>();
    let versions = e(app, "LaunchTab::version-options");
    expand(app, &versions).await;
    traverse(app, &versions, 0).await;
    key(app, " ");
    assert!(
        launch.get_custom_version_open(),
        "VersionCombo Tab must focus the next disclosure"
    );
    launch.set_custom_version_open(false);
    let loaders = e(app, "LaunchTab::loader-options");
    for direction in [1, 2] {
        expand(app, &loaders).await;
        traverse(app, &loaders, direction).await;
        key(app, " ");
        assert!(
            launch.get_custom_version_open(),
            "VersionCombo reverse traversal must reach the prior disclosure"
        );
        launch.set_custom_version_open(false);
    }
    // Escape retains anchor focus instead of performing a Tab traversal.
    expand(app, &loaders).await;
    key(app, Key::Escape);
    assert_eq!(loaders.accessible_expanded(), Some(false));
    key(app, Key::Return);
    assert_eq!(loaders.accessible_expanded(), Some(true));
    key(app, Key::Escape);
}

#[test]
fn popup_tab_shift_tab_and_backtab_reach_real_adjacent_controls() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app = AppWindow::new().unwrap();
        app.global::<Motion>().set_reduced(true);
        gallery::wire_view_only(&app);
        app.show().unwrap();
        for (width, height) in [(1280., 820.), (940., 620.)] {
            app.window().set_size(LogicalSize::new(width, height));
            for language in ["en", "ru"] {
                scroll_scenarios(&app, language).await;
                scenarios(&app, language).await;
            }
        }
        app.hide().unwrap();
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
