//! Isolated synthetic UI, no production settings/servers/clipboard/native IO.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{services, AppWindow, SettingsModel, Theme};
use slint::ComponentHandle;

#[test]
fn brass_startup_paper_tokens_first_swatch_and_preserved_zinc_both_locales_sizes() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let app = AppWindow::new().unwrap();
    assert_eq!(app.get_app_name(), "BrassMC");
    assert_eq!(app.global::<SettingsModel>().get_theme(), "kanagawa-paper");
    let t = app.global::<Theme>();
    assert_eq!(t.get_theme_id(), "kanagawa-paper");
    let tokens = [
        t.get_surface0(),
        t.get_surface1(),
        t.get_surface2(),
        t.get_surface3(),
        t.get_edge(),
        t.get_fg(),
        t.get_fg_dim(),
        t.get_brand(),
        t.get_accent(),
        t.get_magenta(),
    ]
    .map(|c| format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()));
    assert_eq!(
        tokens,
        services::theme::palette(&services::settings::Settings::default())
    );
    gallery::wire_view_only(&app);
    app.show().unwrap();
    for lang in ["en", "ru"] {
        for (w, h) in [(1280., 820.), (940., 620.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            gallery::show(&app, "settings-interface", lang, false).unwrap();
            gallery::palette_named(&app, "kanagawa-paper");
            let choice = |id| ElementHandle::find_by_element_id(&app, id).next().unwrap();
            let paper = choice("SettingsScreen::theme-kanagawa");
            let zinc = choice("SettingsScreen::theme-zinc");
            let dark = choice("SettingsScreen::theme-dark");
            assert_eq!(paper.accessible_label().as_deref(), Some("Kanagawa Paper"));
            assert!(
                paper.absolute_position().x + paper.size().width
                    <= dark.absolute_position().x + 0.1
            );
            assert!(
                dark.absolute_position().x + dark.size().width <= zinc.absolute_position().x + 0.1
            );
            assert!(paper.absolute_position().y >= 0.);
            assert!(paper.absolute_position().y + paper.size().height <= h);
            assert!(paper.size().width > 80. && paper.size().height < 100.);
        }
    }
    app.hide().unwrap();
}
