//! Independent display-free presentation contract; production callback tests
//! run in the lib's unified system-time backend event loop.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, LaunchModel, Nav, ServerView};
use slint::ComponentHandle;

#[test]
fn launch_bundled_russian_probes_and_danger_confirmation() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    app.global::<ServerView>().set_active_tab("launch".into());
    let m = app.global::<LaunchModel>();
    m.set_server_id("fixture-alpha".into());
    m.set_ready(true);
    m.set_min_ram("1024".into());
    m.set_java_major(21);
    m.set_command("\"/fixture/java with spaces\" -Xms1024M -Xmx2048M -jar server.jar nogui".into());
    assert_eq!(app.get_launch_server(), "fixture-alpha");
    assert_eq!(label(&app, "AppWindow::probe-launch-min-ram"), "1024");
    assert_dropdown_chevron(&app, "LaunchTab::preset", "ThemedComboBox");
    slint::select_bundled_translation("ru").unwrap();
    assert_eq!(label(&app, "LaunchTab::save"), "Сохранить");
    assert_eq!(label(&app, "ServerScreen::launch-tab"), "Запуск");
    assert_eq!(
        label(&app, "LaunchTab::java-auto"),
        "Автоматически (Java 21)"
    );
    m.set_version_open(true);
    m.set_needs_loader(true);
    m.set_picked_version("1.21.1".into());
    m.set_picked_loader("0.16.0".into());
    m.set_confirm_open(true);
    assert_eq!(label(&app, "AppWindow::probe-launch-confirm-open"), "true");
    assert_eq!(label(&app, "LaunchTab::confirm-apply"), "Сменить версию");
    m.set_confirm_open(false);
    assert_dropdown_chevron(&app, "LaunchTab::version-options", "VersionCombo");
    assert!(
        ElementHandle::find_by_element_id(&app, "LaunchTab::version-input")
            .next()
            .is_none()
    );
    ElementHandle::find_by_element_id(&app, "LaunchTab::custom-version-toggle")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(label(&app, "LaunchTab::version-input"), "Версия Minecraft");
    assert_eq!(label(&app, "LaunchTab::loader-input"), "Версия загрузчика");
    // At the minimum supported size catalog/error content scrolls, but the
    // confirmation/cancel footer must remain inside the actual window.
    app.window().set_size(slint::LogicalSize::new(960., 640.));
    m.set_version_error("Offline fixture catalog error. ".repeat(30).into());
    for id in ["LaunchTab::cancel-version", "LaunchTab::apply-version"] {
        let button = ElementHandle::find_by_element_id(&app, id).next().unwrap();
        assert!(button.absolute_position().y >= 0.);
        assert!(
            button.absolute_position().y + button.size().height <= 640.,
            "{id} is outside window"
        );
    }
    slint::select_bundled_translation("en").unwrap();
    app.hide().unwrap();
}
fn assert_dropdown_chevron(app: &AppWindow, parent_id: &str, component: &str) {
    let parent = ElementHandle::find_by_element_id(app, parent_id)
        .next()
        .unwrap();
    let arrow = parent
        .query_descendants()
        .match_id(format!("{component}::dropdown-chevron"))
        .find_first()
        .unwrap();
    assert_eq!(arrow.size(), slint::LogicalSize::new(16., 16.));
    let p = parent.absolute_position();
    let a = arrow.absolute_position();
    assert!((a.y + 8. - p.y - parent.size().height / 2.).abs() < 0.1);
    assert!(a.x >= p.x && a.x + 16. <= p.x + parent.size().width);
}

#[test]
fn dropdown_arrows_use_bundled_svg_not_font_glyphs() {
    for source in [
        include_str!("../ui/themed-widgets.slint"),
        include_str!("../ui/launch-tab.slint"),
    ] {
        assert!(source.contains("dropdown-chevron := UiIcon"));
        assert!(source.contains("source: Icons.chevron-down"));
        assert!(!source.contains("text: \"▾\""));
    }
}

fn label(app: &AppWindow, id: &str) -> String {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
        .accessible_label()
        .unwrap()
        .into()
}
