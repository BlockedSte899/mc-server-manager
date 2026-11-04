//! Public Mods contract, source-qualified keys, all native controls, real text
//! geometry in both languages. Not a substitute for controller/FS tests.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, GalleryImage, InstalledMod, ModProject, ModsModel, Nav, ServerView,
};
use slint::{ComponentHandle, ModelRc, VecModel};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn bounded(app: &AppWindow, id: &str, w: f32, h: f32) -> ElementHandle {
    let e = element(app, id);
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= 0. && p.x + s.width <= w + 0.1,
        "{id} x {} width {} viewport {w}",
        p.x,
        s.width
    );
    assert!(
        p.y >= 0. && p.y + s.height <= h + 0.1,
        "{id} y {} height {} viewport {h}",
        p.y,
        s.height
    );
    assert!(s.width > 0. && s.height > 0.);
    e
}
fn no_overlap(a: &ElementHandle, b: &ElementHandle) {
    assert!(a.absolute_position().x + a.size().width <= b.absolute_position().x + 0.1);
}
slint::slint! {export component LabelMetrics inherits Window {in property <string> value;out property <float> text-width: sample.preferred-width / 1px;sample:=Text{text:root.value;font-size:13px;}}}
#[test]
fn mods_ru_en_geometry_probes_and_catalog_only_controls() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    let view = app.global::<ServerView>();
    view.set_active_tab("mods".into());
    view.set_mods_available(true);
    let m = app.global::<ModsModel>();
    m.set_ready(true);
    m.set_server_id("alpha".into());
    m.set_folder("mods".into());
    m.set_mc_version("1.21.1".into());
    assert_eq!(app.get_mods_folder(), "mods");
    assert_eq!(
        element(&app, "AppWindow::probe-mods-server")
            .accessible_label()
            .as_deref(),
        Some("alpha")
    );
    assert_eq!(
        element(&app, "ModsTab::modrinth").accessible_enabled(),
        Some(false)
    );
    m.set_query("fixture".into());
    m.set_can_search(true);
    assert_eq!(
        element(&app, "ModsTab::modrinth").accessible_enabled(),
        Some(true)
    );
    m.set_busy(true);
    assert_eq!(
        element(&app, "ModsTab::mc").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "ModsTab::local").accessible_enabled(),
        Some(false)
    );
    m.set_busy(false);
    let name = format!(
        "Очень_длинное_имя_артефакта_{}.jar.disabled",
        "long_".repeat(30)
    );
    m.set_installed(ModelRc::new(VecModel::from(vec![InstalledMod {
        name: name.clone().into(),
        initial: "О".into(),
        size_text: "256 MiB".into(),
        modified: "2026-11-02T00:00:00Z".into(),
        ..Default::default()
    }])));
    let metrics = LabelMetrics::new().unwrap();
    for language in ["ru", "en"] {
        slint::select_bundled_translation(language).unwrap();
        for (w, h) in [(940., 620.), (1280., 820.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            for id in [
                "ServerScreen::mods-tab",
                "ModsTab::mc",
                "ModsTab::query",
                "ModsTab::modrinth",
                "ModsTab::curseforge",
                "ModsTab::clear",
                "ModsTab::local",
            ] {
                bounded(&app, id, w, h);
            }
            let toggle = bounded(&app, "InstalledModRow::toggle", w, h);
            let update = bounded(&app, "InstalledModRow::update", w, h);
            let delete = bounded(&app, "InstalledModRow::delete", w, h);
            no_overlap(&toggle, &update);
            no_overlap(&update, &delete);
            for (button, text) in [
                (
                    &toggle,
                    if language == "ru" {
                        "Включить"
                    } else {
                        "Enable"
                    },
                ),
                (
                    &update,
                    if language == "ru" {
                        "Обновить"
                    } else {
                        "Update"
                    },
                ),
                (
                    &delete,
                    if language == "ru" {
                        "Удалить"
                    } else {
                        "Delete"
                    },
                ),
            ] {
                assert!(button.accessible_label().unwrap().contains(&name));
                assert_eq!(button.accessible_description().as_deref(), Some(text));
                let text_element = button
                    .query_descendants()
                    .match_id("ActionButton::button-text")
                    .find_first()
                    .unwrap();
                metrics.set_value(text.into());
                assert!(
                    metrics.get_text_width() <= text_element.size().width + 0.1,
                    "{language} {text}"
                );
            }
            m.set_delete_confirm(true);
            m.set_target(name.clone().into());
            bounded(&app, "ModDeleteDialog::confirm", w, h);
            bounded(&app, "ModDeleteDialog::cancel", w, h);
            assert_eq!(app.get_mods_target(), name);
            m.set_delete_confirm(false);
        }
    }
    slint::select_bundled_translation("en").unwrap();
    m.set_remote_results(ModelRc::new(VecModel::from(vec![ModProject {
        source: "curseforge".into(),
        project_id: "same".into(),
        key: "curseforge:same".into(),
        title: "Catalog only".into(),
        ..Default::default()
    }])));
    assert!(
        ElementHandle::find_by_element_id(&app, "ModProjectRow::install")
            .next()
            .is_none()
    );
    assert_eq!(app.get_mods_result_count(), 1);
    m.set_remote_results(ModelRc::new(VecModel::from(vec![ModProject {
        source: "modrinth".into(),
        key: "modrinth:same".into(),
        title: "Client only".into(),
        installable: false,
        ..Default::default()
    }])));
    assert_eq!(
        element(&app, "ModProjectRow::install").accessible_enabled(),
        Some(false)
    );
    m.set_expanded_key("modrinth:same".into());
    m.set_gallery(ModelRc::new(VecModel::from(vec![GalleryImage {
        key: "modrinth:same:0".into(),
        failed: true,
        ..Default::default()
    }])));
    assert_eq!(app.get_mods_gallery_count(), 1);
    assert_eq!(
        element(&app, "AppWindow::probe-mods-expanded-key")
            .accessible_label()
            .as_deref(),
        Some("modrinth:same")
    );
    m.set_is_plugins(true);
    view.set_uses_plugins(true);
    assert_eq!(
        element(&app, "ServerScreen::mods-tab")
            .accessible_label()
            .as_deref(),
        Some("Plugins")
    );
    view.set_is_proxy(true);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::mods-tab")
            .next()
            .is_none()
    );
    view.set_is_proxy(false);
    view.set_mods_available(false);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::mods-tab")
            .next()
            .is_none()
    );
    app.hide().unwrap();
}
