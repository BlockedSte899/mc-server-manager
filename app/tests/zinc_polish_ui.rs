//! Production markup on the testing backend; only memory fixture callbacks.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use mc_server_manager_lib::{
    AppWindow, LaunchModel, Nav, PlayersModel, ServerView, SettingsModel, WizardModel,
};
use slint::{ComponentHandle, LogicalSize};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn absent(app: &AppWindow, id: &str) -> bool {
    ElementHandle::find_by_element_id(app, id).next().is_none()
}
fn inside(item: &ElementHandle, container: &ElementHandle) {
    let (p, s, q, t) = (
        item.absolute_position(),
        item.size(),
        container.absolute_position(),
        container.size(),
    );
    assert!(
        p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?}: {p:?}/{s:?} outside {q:?}/{t:?}",
        item.id()
    );
}

#[test]
fn zinc_header_java_scroll_manual_versions_and_players_safety_both_sizes_locales() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    for lang in ["en", "ru"] {
        for (w, h) in [(1280., 820.), (940., 620.)] {
            let app = AppWindow::new().unwrap();
            app.show().unwrap();
            gallery::wire_view_only(&app);
            for theme in ["kanagawa-paper", "zinc", "dark", "light", "midnight"] {
                gallery::show(&app, "servers-empty", lang, false).unwrap();
                gallery::palette_named(&app, theme);
                app.window().set_size(LogicalSize::new(w, h));
                let header = e(&app, "ServersScreen::header");
                for id in [
                    "brand-logo",
                    "brand-name",
                    "heading",
                    "count",
                    "settings",
                    "new-server",
                ] {
                    inside(&e(&app, &format!("ServersScreen::{id}")), &header);
                }
                assert_eq!(
                    e(&app, "ServersScreen::brand-logo").size(),
                    LogicalSize::new(40., 40.)
                );
                gallery::show(&app, "settings-interface", lang, false).unwrap();
                gallery::palette_named(&app, theme);
                assert!(absent(&app, "SettingsScreen::theme-midnight"));
                let zinc = e(&app, "SettingsScreen::theme-zinc");
                let dark = e(&app, "SettingsScreen::theme-dark");
                let paper = e(&app, "SettingsScreen::theme-kanagawa");
                assert!(paper.absolute_position().x < dark.absolute_position().x);
                assert!(dark.absolute_position().x < zinc.absolute_position().x);
            }
            gallery::show(&app, "settings-java-long", lang, false).unwrap();
            let settings = app.global::<SettingsModel>();
            assert!(!absent(&app, "SettingsScreen::java-results"));
            assert_eq!(
                e(&app, "SettingsScreen::java-disclosure").accessible_expanded(),
                None
            );
            let list = e(&app, "SettingsScreen::java-results");
            assert_eq!(list.size().height, 180.);
            let toolbar = e(&app, "SettingsScreen::java-toolbar");
            assert!(
                toolbar.absolute_position().y + toolbar.size().height <= list.absolute_position().y
            );
            let first = e(&app, "SettingsScreen::java-install");
            inside(&first, &list);
            assert!(first
                .accessible_label()
                .unwrap()
                .contains("/synthetic-only/00/"));
            let heading_y = e(&app, "SettingsScreen::java-heading")
                .absolute_position()
                .y;
            list.scroll(0., -100000.);
            let last = ElementHandle::find_by_element_id(&app, "SettingsScreen::java-install")
                .last()
                .unwrap();
            inside(&last, &list);
            assert!(last
                .accessible_label()
                .unwrap()
                .contains("/synthetic-only/23/"));
            assert_eq!(
                e(&app, "SettingsScreen::java-heading")
                    .absolute_position()
                    .y,
                heading_y
            );
            let path = e(&app, "SettingsScreen::override-path");
            assert!(path.absolute_position().y >= list.absolute_position().y + list.size().height);
            path.set_accessible_value("/synthetic-only/manual/java");
            assert_eq!(settings.get_override_path(), "/synthetic-only/manual/java");
            settings.set_exit_open(true);
            assert_eq!(path.accessible_enabled(), Some(false));
            settings.set_exit_open(false);

            gallery::show(&app, "launch-version", lang, false).unwrap();
            gallery::wire_launch_version_demo(&app);
            let launch = app.global::<LaunchModel>();
            assert!(absent(&app, "LaunchTab::version-input"));
            e(&app, "LaunchTab::custom-version-toggle").invoke_accessible_default_action();
            e(&app, "LaunchTab::version-input").set_accessible_value("1.21.2");
            assert_eq!(launch.get_picked_version(), "1.21.2");
            e(&app, "LaunchTab::custom-version-toggle").invoke_accessible_default_action();
            assert!(absent(&app, "LaunchTab::version-input"));
            assert_eq!(launch.get_picked_version(), "1.21.2");
            e(&app, "LaunchTab::version-options").invoke_accessible_expand_action();
            ElementHandle::find_by_accessible_label(&app, "1.21.4")
                .find(|row| row.accessible_role() == Some(AccessibleRole::Button))
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(launch.get_picked_version(), "1.21.4");
            slint::platform::update_timers_and_animations();
            e(&app, "LaunchTab::custom-version-toggle").invoke_accessible_default_action();
            slint::platform::update_timers_and_animations();
            assert_eq!(
                e(&app, "LaunchTab::version-input")
                    .accessible_value()
                    .as_deref(),
                Some("1.21.4")
            );
            e(&app, "LaunchTab::loader-options").invoke_accessible_expand_action();
            ElementHandle::find_by_accessible_label(&app, "0.16.10")
                .find(|row| row.accessible_role() == Some(AccessibleRole::Button))
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(launch.get_picked_loader(), "0.16.10");
            e(&app, "LaunchTab::version-input").set_accessible_value("1.21.1");
            assert_eq!(launch.get_picked_version(), "1.21.1");
            assert_eq!(
                launch.get_picked_loader(),
                "",
                "MC edits clear controller loader state"
            );
            slint::platform::update_timers_and_animations();
            assert_eq!(
                e(&app, "LaunchTab::version-options")
                    .accessible_value()
                    .as_deref(),
                Some("1.21.1")
            );
            assert_eq!(
                e(&app, "LaunchTab::loader-options")
                    .accessible_value()
                    .as_deref(),
                Some("")
            );
            assert_eq!(
                e(&app, "LaunchTab::loader-input")
                    .accessible_value()
                    .as_deref(),
                Some(""),
                "manual loader view also clears after MC edits"
            );
            for id in ["cancel-version", "apply-version"] {
                let button = e(&app, &format!("LaunchTab::{id}"));
                assert!(button.absolute_position().y + button.size().height <= h);
            }
            gallery::show(&app, "wizard-loader", lang, false).unwrap();
            let wizard = app.global::<WizardModel>();
            for kind in ["fabric", "quilt", "forge", "neoforge"] {
                wizard.set_core(kind.into());
                let body = e(&app, "WizardScreen::body");
                body.scroll(0., -160.);
                assert!(!absent(&app, "WizardScreen::loader-choice"), "{kind}");
                assert!(
                    absent(&app, "WizardScreen::loader"),
                    "manual loader is opt-in for {kind}"
                );
                e(&app, "WizardScreen::custom-loader-toggle").invoke_accessible_default_action();
                assert!(!absent(&app, "WizardScreen::loader"), "{kind}");
                e(&app, "WizardScreen::custom-loader-toggle").invoke_accessible_default_action();
                assert_eq!(app.global::<Nav>().get_current_screen(), "wizard");
            }
            gallery::show(&app, "players-reference-stopped", lang, false).unwrap();
            gallery::wire_players_demo(&app);
            let players = app.global::<PlayersModel>();
            players.invoke_select_page("ips".into());
            assert_eq!(app.global::<ServerView>().get_status(), "stopped");
            assert_eq!(e(&app, "PlayersTab::add").accessible_enabled(), Some(false));
            // Only the two persistent explanatory blocks disappeared.
            for label in [
                "Disk lists only. When stopped, only selected IP bans can be removed; other actions require a running server.",
                "Vanilla cannot pardon IPv6 through its command parser. Stop the server, then confirm Unban here. The exact stored address is removed; it takes effect on next start.",
            ] {
                assert!(ElementHandle::find_by_accessible_label(&app,label).next().is_none());
            }
            app.hide().unwrap();
        }
    }
}
