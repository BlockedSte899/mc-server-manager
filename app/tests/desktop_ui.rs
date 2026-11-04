//! Presentation-only integration test, one testing backend per executable.
use mc_server_manager_lib::{AppWindow, DesktopModel, Nav, SettingsModel};
use slint::ComponentHandle;
slint::slint! {export component LabelMetrics inherits Window {in property <string> value;out property <float> text-width: sample.preferred-width / 1px;sample:=Text{text:root.value;font-size:13px;}}}
#[test]
fn desktop_probes_and_saved_notification_action_are_accessible() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.global::<Nav>().set_current_screen("settings".into());
    app.global::<SettingsModel>().set_show_notifications(true);
    app.global::<SettingsModel>().set_show_general(false);
    app.global::<SettingsModel>().set_show_servers(false);
    app.global::<SettingsModel>().set_show_java(false);
    app.global::<SettingsModel>().set_show_interface(false);
    let metrics = LabelMetrics::new().unwrap();
    for lang in ["en", "ru"] {
        slint::select_bundled_translation(lang).unwrap();
        for (w, h) in [(940., 620.), (1280., 820.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            app.show().unwrap();
            let button = i_slint_backend_testing::ElementHandle::find_by_element_id(
                &app,
                "SettingsScreen::test-notification",
            )
            .next()
            .unwrap();
            let label = button.accessible_label().unwrap();
            assert_eq!(
                label,
                if lang == "ru" {
                    "Проверка уведомлений"
                } else {
                    "Test notification"
                }
            );
            metrics.set_value(label);
            assert!(
                metrics.get_text_width() <= button.size().width - 16.,
                "notification label clipped at {w}x{h} {lang}"
            );
            let position = button.absolute_position();
            let size = button.size();
            assert!(
                position.x >= 0.
                    && position.y >= 0.
                    && position.x + size.width <= w
                    && position.y + size.height <= h
            );
            assert_eq!(button.accessible_enabled(), Some(false));
            assert!(!app.get_desktop_notifications_enabled());
            app.global::<DesktopModel>().set_notifications_enabled(true);
            assert!(app.get_desktop_notifications_enabled());
            assert_eq!(button.accessible_enabled(), Some(true));
            app.global::<DesktopModel>()
                .set_notifications_enabled(false);
            for name in [
                "tray-enabled",
                "tray-ready",
                "tray-status",
                "tray-error",
                "window-visible",
                "quitting",
                "shutdown-state",
                "notifications-enabled",
                "notifications-pending",
                "notification-error",
            ] {
                assert!(i_slint_backend_testing::ElementHandle::find_by_element_id(
                    &app,
                    &format!("AppWindow::probe-desktop-{name}")
                )
                .next()
                .is_some());
            }
            app.global::<DesktopModel>().set_quitting(true);
            app.global::<DesktopModel>()
                .set_shutdown_state("waiting-for-jobs".into());
            for id in [
                "AppWindow::shutdown-overlay",
                "AppWindow::shutdown-heading",
                "AppWindow::shutdown-detail",
            ] {
                let e = i_slint_backend_testing::ElementHandle::find_by_element_id(&app, id)
                    .next()
                    .unwrap();
                let p = e.absolute_position();
                let s = e.size();
                assert!(p.x >= 0. && p.y >= 0. && p.x + s.width <= w && p.y + s.height <= h);
            }
            app.global::<DesktopModel>().set_quitting(false);
            app.hide().unwrap();
        }
    }
}
