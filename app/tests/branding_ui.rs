//! Actual Slint hierarchy/geometry; no production controllers or native desktop.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ServerView, WizardModel};
use slint::ComponentHandle;

fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}

#[test]
fn zincmc_brand_and_all_core_glyphs_keep_compact_geometry_both_sizes_languages_themes() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    for lang in ["en", "ru"] {
        for theme in ["kanagawa-paper", "dark", "light"] {
            let light = theme == "light";
            for (w, h) in [(1280., 820.), (940., 620.)] {
                app.window().set_size(slint::LogicalSize::new(w, h));
                gallery::show(&app, "servers-empty", lang, light).unwrap();
                gallery::palette_named(&app, theme);
                assert_eq!(app.get_app_name(), "BrassMC");
                assert_eq!(
                    element(&app, "AppWindow::probe-app-name")
                        .accessible_label()
                        .as_deref(),
                    Some("BrassMC")
                );
                let logo = element(&app, "ServersScreen::brand-logo");
                assert_eq!(logo.size(), slint::LogicalSize::new(40., 40.));
                assert_eq!(
                    logo.accessible_label().as_deref(),
                    Some(if lang == "ru" {
                        "Логотип BrassMC"
                    } else {
                        "BrassMC logo"
                    })
                );
                let header = element(&app, "ServersScreen::header");
                let p = logo.absolute_position();
                let b = header.absolute_position();
                assert!(p.x >= b.x && p.y >= b.y && p.y + 40. <= b.y + header.size().height);
                let heading = element(&app, "ServersScreen::heading");
                let wordmark = element(&app, "ServersScreen::brand-name");
                assert_eq!(wordmark.accessible_label().as_deref(), Some("BrassMC"));
                assert!(p.x + 40. <= wordmark.absolute_position().x);
                assert!(
                    wordmark.absolute_position().x + wordmark.size().width
                        < heading.absolute_position().x
                );
                gallery::show(&app, "wizard", lang, light).unwrap();
                gallery::palette_named(&app, theme);
                for core in [
                    "vanilla", "fabric", "paper", "purpur", "spigot", "bukkit", "forge",
                    "neoforge", "quilt", "velocity",
                ] {
                    app.global::<WizardModel>().set_core(core.into());
                    let glyph = element(&app, "WizardCombo::core-glyph");
                    assert_eq!(glyph.size(), slint::LogicalSize::new(16., 16.));
                    assert_eq!(app.get_wizard_core(), core);
                }
                for preset in [
                    "dashboard-header-loader",
                    "dashboard-header-proxy",
                    "dashboard-header-vanilla",
                    "dashboard-header-running",
                    "dashboard-header-purpur",
                ] {
                    gallery::show(&app, preset, lang, light).unwrap();
                    gallery::palette_named(&app, theme);
                    assert_eq!(
                        element(&app, "ServerScreen::badge-icon").size(),
                        slint::LogicalSize::new(14., 14.)
                    );
                    if preset == "dashboard-header-purpur" {
                        assert_eq!(app.global::<ServerView>().get_core(), "purpur");
                        assert_eq!(
                            element(&app, "ServerScreen::badge-label")
                                .accessible_label()
                                .as_deref(),
                            Some("PURPUR")
                        );
                    }
                }
                gallery::show(&app, "wizard-purpur", lang, light).unwrap();
                gallery::palette_named(&app, theme);
                assert_eq!(app.get_wizard_core(), "purpur");
                assert_eq!(
                    element(&app, "WizardCombo::core-glyph").size(),
                    slint::LogicalSize::new(16., 16.)
                );
            }
        }
    }
}
