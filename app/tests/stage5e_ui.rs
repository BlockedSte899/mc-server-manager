//! Public stage5e presentation contract; production handlers and transactions
//! run in the single unified library event loop, not fake handlers here.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, ConfigModel, ExportModel, ImportModel, Nav, ServerView, WizardModel,
};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::Cell, rc::Rc};
slint::slint! {export component Metrics inherits Window{in property<string> value;out property<float> text-width:sample.preferred-width/1px;sample:=Text{text:root.value;font-size:13px;}}}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    let _ = ElementHandle::find_by_element_id(app, "WizardScreen::lookup-sentinel").count();
    if let Some(handle) = ElementHandle::find_by_element_id(app, id).next() {
        return handle;
    }
    assert!(id.starts_with("WizardScreen::"), "missing {id}");
    let body = ElementHandle::find_by_element_id(app, "WizardScreen::body")
        .next()
        .unwrap();
    let work = ElementHandle::find_by_element_id(app, "WizardScreen::work")
        .next()
        .unwrap();
    // Core/size changes can leave the previous offset beyond the new extent.
    // Restoring means the previous offset clamped to CURRENT content bounds.
    let top = body.absolute_position().y + 20.;
    let bottom = top + (body.size().height - work.size().height - 40.).min(0.);
    let original = work.absolute_position().y.clamp(bottom, top);
    wizard_scroll(app, &body, 10000.);
    let mut found = None;
    for _ in 0..32 {
        found = ElementHandle::find_by_element_id(app, id).next();
        if found.is_some() {
            break;
        }
        wizard_scroll(app, &body, -300.);
    }
    wizard_scroll(app, &body, original - work.absolute_position().y);
    assert!(
        (original - work.absolute_position().y).abs() < 0.1,
        "lookup restores viewport"
    );
    found.unwrap_or_else(|| panic!("missing {id}"))
}
fn wizard_scroll(app: &AppWindow, body: &ElementHandle, delta_y: f32) {
    let p = body.absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + 8., p.y + body.size().height / 2.),
        delta_x: 0.,
        delta_y,
    });
}
fn button(app: &AppWindow, metrics: &Metrics, id: &str, w: f32, h: f32) {
    let e = element(app, id);
    if id.starts_with("WizardScreen::") {
        let body = element(app, "WizardScreen::body");
        wizard_scroll(
            app,
            &body,
            body.absolute_position().y + 8. - e.absolute_position().y,
        );
    }
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= 0. && p.y >= 0. && p.x + s.width <= w + 0.1 && p.y + s.height <= h + 0.1,
        "{id}: {p:?} {s:?}"
    );
    metrics.set_value(e.accessible_description().unwrap());
    if matches!(id, "WizardScreen::back" | "WizardScreen::load-versions") {
        assert!(
            !e.accessible_label().unwrap().is_empty(),
            "icon action retains a localized accessible name"
        );
        assert!((s.width - 34.).abs() < 0.1);
        return;
    }
    assert!(
        metrics.get_text_width() <= s.width - 16. + 0.1,
        "clipped label {id}: {} > {}",
        metrics.get_text_width(),
        s.width - 16.
    );
}
#[test]
fn stage5e_ru_en_geometry_forms_progress_paths_and_editable_eula() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        let app = AppWindow::new().unwrap();
        let metrics = Metrics::new().unwrap();
        app.show().unwrap();
        for lang in ["en", "ru"] {
            slint::select_bundled_translation(lang).unwrap();
            for (w, h) in [(940., 620.), (1280., 820.)] {
                app.window().set_size(slint::LogicalSize::new(w, h));
                let wizard = app.global::<WizardModel>();
                wizard.set_ready(true);
                wizard.set_custom_version_open(true);
                wizard.set_custom_loader_open(true);
                wizard.set_name("Очень длинное Unicode имя 🧱 / long name".into());
                wizard.set_mc_version("1.21.1-custom-prerelease-with-a-very-long-version".into());
                wizard.set_min_ram("2048".into());
                wizard.set_max_ram("4096".into());
                app.global::<Nav>().set_current_screen("wizard".into());
                for core in [
                    "velocity", "paper", "purpur", "spigot", "bukkit", "vanilla", "fabric",
                    "quilt", "forge", "neoforge",
                ] {
                    wizard.set_core(core.into());
                    assert_eq!(app.get_wizard_core(), core);
                    button(&app, &metrics, "WizardScreen::back", w, h);
                    button(&app, &metrics, "WizardScreen::submit", w, h);
                    button(&app, &metrics, "WizardScreen::load-versions", w, h);
                    assert!(element(&app, "WizardScreen::version").size().width > 100.);
                    let snapshots =
                        ElementHandle::find_by_element_id(&app, "WizardScreen::snapshots")
                            .next()
                            .is_some();
                    assert_eq!(snapshots, matches!(core, "vanilla" | "fabric" | "quilt"));
                    let loaders = ElementHandle::find_by_element_id(&app, "WizardScreen::loader")
                        .next()
                        .is_some();
                    assert_eq!(
                        loaders,
                        matches!(core, "fabric" | "quilt" | "forge" | "neoforge")
                    );
                }
                let body = element(&app, "WizardScreen::body");
                body.scroll(0., -10000.);
                let java = element(&app, "WizardScreen::java");
                let jp = java.absolute_position();
                let bp = body.absolute_position();
                assert!(
                    jp.y >= bp.y - 0.1
                        && jp.y + java.size().height <= bp.y + body.size().height + 0.1,
                    "lower Java/RAM row must be scroll-reachable"
                );
                body.scroll(0., -10000.);
                wizard.set_accept_eula(false);
                element(&app, "WizardScreen::eula")
                    .single_click(PointerEventButton::Left)
                    .await;
                assert!(app.get_wizard_eula());
                element(&app, "WizardScreen::eula")
                    .single_click(PointerEventButton::Left)
                    .await;
                assert!(!app.get_wizard_eula());
                wizard.set_busy(true);
                wizard.set_cancelling(true);
                wizard.set_stage("installing-loader".into());
                button(&app, &metrics, "WizardScreen::cancel", w, h);
                assert!(!element(&app, "WizardScreen::back")
                    .accessible_enabled()
                    .unwrap());
                wizard.set_busy(false);
                wizard.set_cancelling(false);
                let import = app.global::<ImportModel>();
                import.set_ready(true);
                import.set_path(
                    format!(
                        "/fixture/{}/ordinary-pack.mrpack",
                        "very-long-directory/".repeat(25)
                    )
                    .into(),
                );
                import.set_min_ram("2048".into());
                import.set_max_ram("4096".into());
                import.set_summary("Modrinth · fabric · 1.21.1 / 0.16.10-beta.2 · 2 files".into());
                import.set_warnings(ModelRc::new(VecModel::from(vec![
                    "Optional file unavailable".into(),
                ])));
                app.global::<Nav>().set_current_screen("import".into());
                for id in [
                    "ImportScreen::back",
                    "ImportScreen::choose",
                    "ImportScreen::inspect",
                    "ImportScreen::submit",
                ] {
                    button(&app, &metrics, id, w, h);
                }
                assert_eq!(
                    element(&app, "ImportScreen::path")
                        .accessible_value()
                        .unwrap(),
                    import.get_path()
                );
                assert!(!app.get_import_eula());
                element(&app, "ImportScreen::eula")
                    .single_click(PointerEventButton::Left)
                    .await;
                assert!(app.get_import_eula());
                import.set_accept_eula(false);
                assert_eq!(
                    element(&app, "AppWindow::probe-import-eula")
                        .accessible_label()
                        .as_deref(),
                    Some("false")
                );
                app.global::<Nav>().set_current_screen("server".into());
                app.global::<ServerView>().set_server_id("fixture".into());
                app.global::<ServerView>().set_active_tab("config".into());
                app.global::<ConfigModel>().set_ready(true);
                app.global::<ConfigModel>().set_server_id("fixture".into());
                let export = app.global::<ExportModel>();
                export.set_result_path(
                    format!("/fixture/{}/Pack (2).mrpack", "long-path/".repeat(25)).into(),
                );
                export.set_result_name("Pack (2).mrpack".into());
                export.set_files(2);
                button(&app, &metrics, "ExportPanel::export", w, h);
                button(&app, &metrics, "ExportPanel::clear", w, h);
                assert_eq!(
                    element(&app, "ExportPanel::result")
                        .accessible_label()
                        .unwrap(),
                    export.get_result_path()
                );
                assert_eq!(app.get_export_files(), 2);
            }
        }
        app.hide().unwrap();
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get(), "all stage5e async scenarios must finish");
}
