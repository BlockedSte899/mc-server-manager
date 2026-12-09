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
                scenarios(&app, language).await;
            }
        }
        app.hide().unwrap();
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
