//! Synthetic public input/geometry only. Production name/catalog sequences
//! are exercised in the connected-controller test, not replaced by these probes.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, Nav, ServersModel, SettingsModel, WizardModel};
use slint::{ComponentHandle, Model};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
#[test]
fn persistent_seven_categories_open_cards_loader_disclosure_and_single_world_scroll() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    gallery::wire_display_names_demo(&app);
    app.show().unwrap();
    for lang in ["en", "ru"] {
        for theme in ["kanagawa-paper", "dark", "light"] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                app.window().set_size(slint::LogicalSize::new(w, h));
                gallery::show(&app, "settings-fonts", lang, theme == "light").unwrap();
                gallery::palette_named(&app, theme);
                let sidebar = e(&app, "SettingsScreen::sidebar");
                let scroll = e(&app, "SettingsScreen::scroll");
                assert!(
                    sidebar.absolute_position().x + sidebar.size().width
                        < scroll.absolute_position().x
                );
                let m = app.global::<SettingsModel>();
                let mut last = 0.;
                for category in [
                    "all",
                    "general",
                    "servers",
                    "java",
                    "interface",
                    "notifications",
                    "fonts",
                ] {
                    let action = e(&app, &format!("SettingsScreen::category-{category}"));
                    assert!(action.absolute_position().y > last);
                    last = action.absolute_position().y;
                    assert_eq!(action.size().height, 34.);
                    action.invoke_accessible_default_action();
                    assert_eq!(m.get_category(), category);
                    assert!(last + 34. < h);
                }
                let font = m.get_ui_font();
                m.set_query("no-matches".into());
                m.invoke_filter();
                assert_eq!(m.get_ui_font(), font);
                assert!(
                    ElementHandle::find_by_element_id(&app, "SettingsScreen::font-ui-preview")
                        .next()
                        .is_none()
                );
                assert_eq!(
                    e(&app, "SettingsScreen::sidebar").absolute_position(),
                    sidebar.absolute_position()
                );
                m.set_query("".into());
                m.invoke_filter();
                e(&app, "SettingsScreen::font-ui-preview");
                gallery::show(&app, "backups-many-worlds", lang, theme == "light").unwrap();
                let list = e(&app, "BackupsPage::manual-selection");
                let outer = e(&app, "BackupsPage::content");
                assert_eq!(list.size().height, 80. * 34.);
                let first = e(&app, "BackupsPage::manual-checkbox");
                let initial = list.absolute_position().y;
                let p = first.absolute_position();
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                        position: slint::LogicalPosition::new(p.x + 16., p.y + 16.),
                        delta_x: 0.,
                        delta_y: -180.,
                    });
                assert!(
                    list.absolute_position().y < initial,
                    "wheel over list must move the outer page"
                );
                outer.scroll(0., -100000.);
                assert!(list.absolute_position().y + list.size().height < h);
                outer.scroll(0., 100000.);
                first.invoke_accessible_default_action();
                gallery::show(&app, "wizard-loader", lang, theme == "light").unwrap();
                let wizard = app.global::<WizardModel>();
                assert!(!wizard.get_custom_loader_open());
                let body = e(&app, "WizardScreen::body");
                body.scroll(0., -350.);
                // Reach the disclosure using the one outer viewport.
                let toggle = e(&app, "WizardScreen::custom-loader-toggle");
                toggle.invoke_accessible_default_action();
                assert!(wizard.get_custom_loader_open());
                wizard.set_loader_version("manual-preserved".into());
                toggle.invoke_accessible_default_action();
                assert!(!wizard.get_custom_loader_open());
                assert_eq!(wizard.get_loader_version(), "manual-preserved");
                gallery::show(&app, "servers-name", lang, theme == "light").unwrap();
                let server = app.global::<ServersModel>();
                let ids: Vec<_> = server.get_items().iter().map(|r| r.id).collect();
                assert_eq!(
                    e(&app, "ServersScreen::settings").accessible_enabled(),
                    Some(false)
                );
                e(&app, "ServersScreen::cancel-name").invoke_accessible_default_action();
                assert!(!server.get_rename_open());
                assert_eq!(
                    server.get_items().iter().map(|r| r.id).collect::<Vec<_>>(),
                    ids
                );
                assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
            }
        }
    }
    app.hide().unwrap();
}
