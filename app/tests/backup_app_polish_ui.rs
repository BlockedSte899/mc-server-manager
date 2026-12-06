#[path = "../examples/support/gallery.rs"]
mod gallery;

use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, ConfigModel, ServerBackupsModel, ServerView, SettingsModel, WizardModel,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle,
};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}

fn config_icon_hints_stay_in_scrollport_on_hover_and_keyboard_navigation(app: &AppWindow) {
    for (preset, lang, dark, w, h, message) in [
        (
            "config-reference",
            "en",
            false,
            1280.,
            820.,
            "Requires a 64×64 PNG",
        ),
        (
            "config-reference-relaxed",
            "ru",
            true,
            940.,
            620.,
            "Minecraft: используйте PNG 64×64",
        ),
    ] {
        app.window().set_size(slint::LogicalSize::new(w, h));
        gallery::show(app, preset, lang, dark).unwrap();
        let pointer = |position| {
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position })
        };
        let move_off = || pointer(slint::LogicalPosition::new(1., 1.));
        move_off();
        let config = app.global::<ConfigModel>();
        // The relaxed gallery preset opens the path controls initially; test
        // the same actual closed → open interaction in both policies.
        config.set_icon_path_open(false);
        let viewport = e(app, "ConfigTab::body");
        let columns = e(app, "ConfigTab::columns");
        let panel = e(app, "ConfigTab::identity-panel");
        let closed_y = columns.absolute_position().y;
        e(app, "ConfigTab::enter-icon-path").mock_single_click(PointerEventButton::Left);
        assert!(config.get_icon_path_open(), "{preset}");
        let field = e(app, "ConfigTab::icon-path");
        let choose = e(app, "ConfigTab::pick-icon");
        let import = e(app, "ConfigTab::import-icon");
        let open_height = panel.size().height;
        assert!(columns.absolute_position().y > closed_y, "{preset}");
        assert!(field.absolute_position().y + field.size().height < columns.absolute_position().y);
        assert!(field.absolute_position().x + field.size().width < import.absolute_position().x);
        let observe = |target: &ElementHandle| {
            let tip = e(app, "ConfigTab::icon-action-hint");
            let port = viewport.absolute_position();
            let rect = tip.absolute_position();
            let (tw, th) = (tip.size().width, tip.size().height);
            let action = target.absolute_position();
            assert_eq!(tip.accessible_label().unwrap(), message);
            assert_eq!(target.accessible_description().unwrap(), message);
            assert!(rect.x >= port.x && rect.x + tw <= port.x + viewport.size().width);
            assert!(rect.y >= port.y && rect.y + th <= port.y + viewport.size().height);
            assert!(rect.x >= 0. && rect.x + tw <= w && rect.y >= 0. && rect.y + th <= h);
            assert!(rect.x < action.x + target.size().width && rect.x + tw > action.x);
            assert!(rect.y + th <= action.y || rect.y >= action.y + target.size().height);
            assert_eq!(panel.size().height, open_height);
        };
        for button in [&choose, &import] {
            pointer(slint::LogicalPosition::new(
                button.absolute_position().x + button.size().width / 2.,
                center_y(button),
            ));
            observe(button);
        }
        field.mock_single_click(PointerEventButton::Left);
        move_off();
        key(app, Key::Tab);
        observe(&import);
        key(app, Key::Escape);
        assert!(
            ElementHandle::find_by_element_id(app, "ConfigTab::icon-action-hint")
                .next()
                .is_none()
        );
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(app, Key::Tab);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        key(app, Key::Tab);
        observe(&import);
        config.set_icon_path_open(false);
        assert_eq!(columns.absolute_position().y, closed_y);
        assert!(
            ElementHandle::find_by_element_id(app, "ConfigTab::icon-action-hint")
                .next()
                .is_none()
        );
    }
}
fn center_y(e: &ElementHandle) -> f32 {
    e.absolute_position().y + e.size().height / 2.
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn absent(app: &AppWindow, text: &str) {
    assert!(
        ElementHandle::find_by_accessible_label(app, text)
            .next()
            .is_none(),
        "{text}"
    );
}

#[test]
fn polished_primary_states_have_centered_compact_icon_controls_and_preserve_warnings() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    gallery::wire_backups_demo(&app);
    gallery::wire_worlds_demo(&app);
    gallery::wire_wizard_demo(&app);
    gallery::wire_config_demo(&app);
    app.show().unwrap();
    for (w, h) in [(940., 620.), (1280., 820.)] {
        app.window().set_size(slint::LogicalSize::new(w, h));
        for lang in ["en", "ru"] {
            gallery::show(&app, "worlds-reference-backups", lang, false).unwrap();
            let track = e(&app, "BackupTracks::track");
            let worlds = e(&app, "BackupTracks::worlds");
            let server = e(&app, "BackupTracks::server");
            assert_eq!(track.size().height, 42.);
            assert!((track.absolute_position().x + track.size().width / 2. - w / 2.).abs() < 0.1);
            for tab in [worlds, server.clone()] {
                assert_eq!(tab.size().height, 34.);
                let glyph = tab
                    .query_descendants()
                    .match_id("DashboardTab::glyph")
                    .find_first()
                    .unwrap();
                assert_eq!(glyph.size(), slint::LogicalSize::new(15., 15.));
                assert!((center_y(&glyph) - center_y(&tab)).abs() < 0.1);
            }
            for (check, label) in [
                ("manual-checkbox", "manual-world-label"),
                ("world-checkbox", "auto-world-label"),
            ] {
                let check = e(&app, &format!("BackupsPage::{check}"));
                let glyph = check
                    .query_descendants()
                    .match_id("ThemedCheckBox::box")
                    .find_first()
                    .unwrap();
                let text = e(&app, &format!("BackupsPage::{label}"));
                assert!(
                    (center_y(&glyph) - center_y(&text)).abs() < 0.1,
                    "{lang} {w}×{h} {label}: glyph {:?}, label {:?}",
                    glyph.absolute_position(),
                    text.absolute_position()
                );
                assert_eq!(glyph.size(), slint::LogicalSize::new(20., 20.));
            }
            server.mock_single_click(PointerEventButton::Left);
            assert!(app.global::<ServerBackupsModel>().get_server_track());
            absent(&app, "Includes worlds, configuration, runtime and logs. May contain credentials or other private data; keep these copies local.");
            e(&app, "BackupTracks::worlds").invoke_accessible_default_action();
            assert!(!app.global::<ServerBackupsModel>().get_server_track());

            gallery::show(&app, "wizard-loader", lang, true).unwrap();
            let core = e(&app, "WizardScreen::core");
            let glyph = e(&app, "WizardCombo::core-glyph");
            let caption = core
                .query_descendants()
                .match_id("WizardCombo::value-label")
                .find_first()
                .unwrap();
            assert_eq!(glyph.size(), slint::LogicalSize::new(16., 16.));
            assert!(
                glyph.absolute_position().x + glyph.size().width < caption.absolute_position().x
            );
            assert_eq!(center_y(&glyph), center_y(&caption));
            let import = e(&app, "WizardScreen::import-server");
            let back = e(&app, "WizardScreen::back");
            assert!(
                import.absolute_position().x + import.size().width < back.absolute_position().x
            );
            core.mock_single_click(PointerEventButton::Left);
            key(&app, Key::Escape);
            key(&app, Key::Home);
            assert_eq!(app.global::<WizardModel>().get_core(), "velocity");
            import.invoke_accessible_default_action();
            assert_eq!(app.get_current_screen(), "import");
            e(&app, "ImportScreen::back").invoke_accessible_default_action();
            assert_eq!(app.get_current_screen(), "wizard");

            gallery::show(&app, "dashboard-header-proxy", lang, false).unwrap();
            let badge = e(&app, "ServerScreen::badge-icon");
            let caption = e(&app, "ServerScreen::badge-label");
            assert_eq!(app.global::<ServerView>().get_core(), "velocity");
            assert_eq!(badge.size(), slint::LogicalSize::new(14., 14.));
            assert!(
                badge.absolute_position().x + badge.size().width < caption.absolute_position().x
            );
            assert_eq!(center_y(&badge), center_y(&caption));

            gallery::show(&app, "settings-servers-relaxed", lang, false).unwrap();
            let toggle = e(&app, "SettingsScreen::strict-server-icons");
            assert!(toggle.size().height <= 36.);
            assert!(!app
                .global::<SettingsModel>()
                .get_require_64px_server_icons());
            toggle.invoke_accessible_default_action();
            assert!(app
                .global::<SettingsModel>()
                .get_require_64px_server_icons());
            assert!(!app
                .global::<SettingsModel>()
                .get_committed_require_64px_server_icons());

            gallery::show(&app, "config-reference-relaxed", lang, false).unwrap();
            assert_eq!(
                e(&app, "ConfigTab::icon-preview").size(),
                slint::LogicalSize::new(64., 64.)
            );
            assert!(app.get_config_has_icon());
            absent(&app, "Complete document · scroll inside to read more");
            absent(&app, "Common properties · synchronized with raw text");
            gallery::show(&app, "logs-reference-long", lang, false).unwrap();
            absent(&app, "Showing the last 600 source lines");
            assert!(e(&app, "LogsTab::copy").accessible_description().is_some());
        }
    }
    config_icon_hints_stay_in_scrollport_on_hover_and_keyboard_navigation(&app);
    app.hide().unwrap();
}
