//! Public Worlds contract, translations, concrete disabled children and geometry.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, BackupItem, DatapackItem, Nav, ServerView, WorldItem, WorldsModel,
};
use slint::{ComponentHandle, ModelRc, VecModel};
slint::slint! {
    // Ask the same testing renderer for real glyph metrics, not a character
    // count or just a button rectangle (the old defect had correct buttons).
    export component LabelMetrics inherits Window {
        in property <string> value;
        out property <float> text-width: sample.preferred-width / 1px;
        sample := Text { text: root.value; font-size: 13px; }
    }
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, id: &str) -> String {
    element(app, id).accessible_label().unwrap().into()
}
fn bounded(app: &AppWindow, id: &str, width: f32, height: f32) -> ElementHandle {
    let e = element(app, id);
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= 0. && p.x + s.width <= width + 0.1,
        "{id}: x={}, width={}, viewport={width}",
        p.x,
        s.width
    );
    assert!(
        p.y >= 0. && p.y + s.height <= height + 0.1,
        "{id}: y={}, height={}, viewport={height}",
        p.y,
        s.height
    );
    assert!(s.width > 0. && s.height > 0., "{id}");
    e
}
fn button_text(button: &ElementHandle) -> ElementHandle {
    button
        .query_descendants()
        .match_id("ActionButton::button-text")
        .find_first()
        .expect("production button text")
}
fn short_text_fits(button: &ElementHandle, expected: &str, metrics: &LabelMetrics) {
    let text = button_text(button);
    assert_eq!(button.accessible_description().as_deref(), Some(expected));
    metrics.set_value(expected.into());
    assert!(
        metrics.get_text_width() <= text.size().width + 0.1,
        "{expected}: glyph width {}, text box {}",
        metrics.get_text_width(),
        text.size().width
    );
    let p = text.absolute_position();
    let b = button.absolute_position();
    assert!(p.x >= b.x && p.x + text.size().width <= b.x + button.size().width + 0.1);
    assert!(p.y >= b.y && p.y + text.size().height <= b.y + button.size().height + 0.1);
}
fn no_horizontal_overlap(left: &ElementHandle, right: &ElementHandle) {
    assert!(left.absolute_position().x + left.size().width <= right.absolute_position().x + 0.1);
}
#[test]
fn worlds_probes_russian_modals_geometry_and_disabled_native_inputs() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    app.global::<ServerView>().set_active_tab("worlds".into());
    app.global::<ServerView>().set_status("stopped".into());
    let m = app.global::<WorldsModel>();
    m.set_ready(true);
    m.set_server_id("alpha".into());
    m.set_selected_world("world".into());
    m.set_worlds(ModelRc::new(VecModel::from(vec![WorldItem {
        name: "world".into(),
        size_text: "1 GiB".into(),
        selected: true,
        ..Default::default()
    }])));
    m.set_datapacks(ModelRc::new(VecModel::from(vec![DatapackItem {
        name: "fixture.zip".into(),
        enabled: true,
        kind: "zip".into(),
    }])));
    m.set_backups(ModelRc::new(VecModel::from(vec![BackupItem {
        name: "world.zip".into(),
    }])));
    m.set_backup_count(1);
    assert_eq!(app.get_worlds_count(), 1);
    assert_eq!(label(&app, "AppWindow::probe-worlds-selected"), "world");
    slint::select_bundled_translation("ru").unwrap();
    assert_eq!(label(&app, "ServerScreen::worlds-tab"), "Миры");
    assert_eq!(label(&app, "WorldsTab::install-zip"), "Установить ZIP");
    assert_eq!(
        label(&app, "WorldsTab::apply-difficulty"),
        "Применить сложность"
    );
    assert_eq!(
        element(&app, "WorldsTab::apply-difficulty").accessible_enabled(),
        Some(false)
    );
    m.set_loading(true);
    assert_eq!(
        element(&app, "WorldsTab::download-url").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "WorldsTab::install-zip").accessible_enabled(),
        Some(false)
    );
    m.set_loading(false);
    m.set_backup_dialog(true);
    m.set_auto_loading(true);
    assert_eq!(
        element(&app, "BackupsDialog::auto-days").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "BackupsDialog::save-auto").accessible_enabled(),
        Some(false)
    );
    m.set_auto_loading(false);
    assert_eq!(
        element(&app, "BackupsDialog::auto-days").accessible_enabled(),
        Some(true)
    );
    m.set_busy(true);
    assert_eq!(
        element(&app, "BackupsDialog::auto-keep").accessible_enabled(),
        Some(false)
    );
    m.set_busy(false);
    m.set_confirm_kind("restore".into());
    m.set_confirm_target("world.zip → world".into());
    assert_eq!(label(&app, "WorldConfirmDialog::confirm"), "Подтвердить");
    assert_eq!(
        element(&app, "BackupsDialog::auto-days").accessible_enabled(),
        Some(false)
    );
    for (width, height) in [(940., 620.), (1280., 820.)] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        for id in [
            "WorldConfirmDialog::confirm",
            "WorldConfirmDialog::cancel",
            "BackupsDialog::close",
            "BackupsDialog::auto-days",
            "BackupsDialog::auto-keep",
            "BackupsDialog::save-auto",
        ] {
            let e = element(&app, id);
            assert!(
                e.absolute_position().x + e.size().width <= width + 0.1,
                "{id} x={}",
                e.absolute_position().x
            );
            assert!(
                e.absolute_position().y + e.size().height <= height + 0.1,
                "{id}"
            );
        }
    }
    m.set_confirm_kind("".into());
    m.set_backup_dialog(false);
    m.set_mr_dialog(true);
    assert_eq!(label(&app, "DatapackSearchDialog::search"), "Поиск");
    m.set_mr_searching(true);
    assert_eq!(
        element(&app, "DatapackSearchDialog::query").accessible_enabled(),
        Some(false)
    );
    m.set_mr_dialog(false);
    let world = format!("Очень_длинное_имя_мира_{}", "custom_".repeat(30));
    let backup = format!("{}human-renamed-backup.zip", "long_backup_".repeat(30));
    m.set_worlds(ModelRc::new(VecModel::from(vec![WorldItem {
        name: world.clone().into(),
        selected: true,
        size_text: "1 GiB".into(),
        modified: "2026-11-02T00:00:00Z".into(),
        ..Default::default()
    }])));
    m.set_selected_world(world.clone().into());
    m.set_restore_target(world.clone().into());
    m.set_backups(ModelRc::new(VecModel::from(vec![BackupItem {
        name: backup.clone().into(),
    }])));
    // Keep the selected-world right panel present alongside the long row.
    let metrics = LabelMetrics::new().unwrap();
    for language in ["ru", "en"] {
        slint::select_bundled_translation(language).unwrap();
        for (width, height) in [(940., 620.), (1280., 820.)] {
            app.window()
                .set_size(slint::LogicalSize::new(width, height));
            m.set_backup_dialog(false);
            let select = bounded(&app, "WorldRow::select-world", width, height);
            assert_eq!(select.accessible_label().as_deref(), Some(world.as_str()));
            let make = bounded(&app, "WorldRow::backup", width, height);
            let delete = bounded(&app, "WorldRow::delete-world", width, height);
            assert!(make.accessible_label().unwrap().contains(&world));
            assert!(delete.accessible_label().unwrap().contains(&world));
            short_text_fits(
                &make,
                if language == "ru" {
                    "Бэкап"
                } else {
                    "Backup"
                },
                &metrics,
            );
            short_text_fits(
                &delete,
                if language == "ru" {
                    "Удалить"
                } else {
                    "Delete"
                },
                &metrics,
            );
            no_horizontal_overlap(&make, &delete);
            for id in [
                "WorldsTab::install-zip",
                "WorldsTab::install-folder",
                "WorldsTab::modrinth",
                "WorldsTab::apply-difficulty",
            ] {
                bounded(&app, id, width, height);
            }
            m.set_backup_dialog(true);
            let name = bounded(&app, "BackupsDialog::backup-name", width, height);
            let rename = bounded(&app, "BackupsDialog::rename-backup", width, height);
            let restore = bounded(&app, "BackupsDialog::restore-backup", width, height);
            let delete = bounded(&app, "BackupsDialog::delete-backup", width, height);
            for (button, short) in [
                (
                    &rename,
                    if language == "ru" {
                        "Переименовать"
                    } else {
                        "Rename"
                    },
                ),
                (
                    &restore,
                    if language == "ru" {
                        "Восстановить"
                    } else {
                        "Restore"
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
                assert!(button.accessible_label().unwrap().contains(&backup));
                short_text_fits(button, short, &metrics);
            }
            no_horizontal_overlap(&name, &rename);
            no_horizontal_overlap(&rename, &restore);
            no_horizontal_overlap(&restore, &delete);
        }
    }
    m.set_backup_dialog(false);
    app.global::<ServerView>().set_is_proxy(true);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::worlds-tab")
            .next()
            .is_none()
    );
    slint::select_bundled_translation("en").unwrap();
    app.hide().unwrap();
}
