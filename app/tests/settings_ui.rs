//! Display-free presentation contract, separate process from the production
//! bridge test. In particular verifies real gettext plural/context/newlines
//! and that the secret is absent from accessibility/probe values.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, JavaInstallItem, Nav, ServerItem, ServersModel, SettingsModel,
};
use slint::{ComponentHandle, ModelRc, VecModel};

#[test]
fn settings_presentation_and_bundled_gettext() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    let settings = app.global::<SettingsModel>();
    app.global::<Nav>().set_current_screen("settings".into());
    // Controls outside the clipped ScrollView viewport are intentionally not
    // traversed by ElementHandle. Show one section, like a category filter.
    settings.set_show_general(false);
    settings.set_show_java(false);
    settings.set_show_interface(false);
    settings.set_show_notifications(false);
    for (width, height) in [(1280., 820.), (940., 620.)] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        let search = ElementHandle::find_by_element_id(&app, "SettingsScreen::search")
            .next()
            .unwrap();
        assert!(
            (34. ..=40.).contains(&search.size().height),
            "search height at {width}x{height}: {:?}",
            search.size()
        );
        let scroll = ElementHandle::find_by_element_id(&app, "SettingsScreen::scroll")
            .next()
            .unwrap();
        assert!(
            scroll.size().height >= height - 240.,
            "content lost usable space: {:?}",
            scroll.size()
        );
        assert!(scroll.absolute_position().y + scroll.size().height <= height);
    }
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    assert_eq!(label(&app, "SettingsScreen::heading"), "Settings");
    assert_eq!(label(&app, "AppWindow::probe-settings-saving"), "false");
    assert!(
        ElementHandle::find_by_element_id(&app, "SettingsScreen::api-key")
            .next()
            .is_some(),
        "fields: {:?}",
        ElementHandle::find_by_element_type_name(&app, "Field")
            .map(|e| (e.id(), e.accessible_label(), e.absolute_position()))
            .collect::<Vec<_>>()
    );
    assert!(
        ElementHandle::find_by_element_id(&app, "AppWindow::probe-settings-api-key")
            .next()
            .is_none()
    );
    slint::select_bundled_translation("ru").unwrap();
    assert_eq!(label(&app, "SettingsScreen::heading"), "Настройки");
    assert_eq!(label(&app, "SettingsScreen::save"), "Сохранить");
    // A real, explicit multiline @tr with formatting arguments.
    settings.set_show_servers(false);
    settings.set_show_java(true);
    settings.set_java_installs(ModelRc::new(VecModel::from(vec![JavaInstallItem {
        major: 21,
        path: "/fixture/java".into(),
        vendor: "FixtureVendor".into(),
        source: "FixtureSource".into(),
    }])));
    let disclosure = ElementHandle::find_by_element_id(&app, "SettingsScreen::java-disclosure")
        .next()
        .unwrap();
    assert_eq!(
        disclosure.accessible_expanded(),
        None,
        "detected runtimes are fixed open"
    );
    assert_eq!(
        disclosure.accessible_label().unwrap(),
        "Найденные версии (1)"
    );
    disclosure.invoke_accessible_expand_action();
    assert!(ElementHandle::find_by_accessible_label(
        &app,
        "Java 21 · FixtureVendor · FixtureSource\n/fixture/java"
    )
    .next()
    .is_some());
    app.global::<Nav>().set_current_screen("servers".into());
    for (count, expected) in [
        (0, "0 серверов"),
        (1, "1 сервер"),
        (2, "2 сервера"),
        (5, "5 серверов"),
        (21, "21 сервер"),
    ] {
        app.global::<ServersModel>()
            .set_items(ModelRc::new(VecModel::from(
                (0..count)
                    .map(|i| ServerItem {
                        id: i.to_string().into(),
                        name: "Fixture".into(),
                        status: "stopped".into(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            )));
        assert!(
            ElementHandle::find_by_accessible_label(&app, expected)
                .next()
                .is_some(),
            "{expected}"
        );
    }
    slint::select_bundled_translation("en").unwrap();
    assert!(ElementHandle::find_by_accessible_label(&app, "21 servers")
        .next()
        .is_some());
    app.hide().unwrap();
}
fn label(app: &AppWindow, id: &str) -> String {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap()
        .accessible_label()
        .unwrap()
        .to_string()
}
