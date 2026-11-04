//! Display-free public contract + localization + minimum-size geometry.
//! Production callback/FS tests share the lib's single system-time event loop.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, EditorModel, FileItem, FilesModel, Nav, ServerView};
use slint::ComponentHandle;

#[test]
fn files_editor_probes_translations_and_geometry() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    app.global::<ServerView>().set_active_tab("files".into());
    let files = app.global::<FilesModel>();
    files.set_ready(true);
    files.set_server_id("fixture".into());
    files.set_path("nested".into());
    assert_eq!(app.get_files_path(), "nested");
    assert_eq!(label(&app, "AppWindow::probe-files-server"), "fixture");
    slint::select_bundled_translation("ru").unwrap();
    assert_eq!(label(&app, "ServerScreen::files-tab"), "Файлы");
    assert_eq!(label(&app, "FilesTab::select-all"), "Выбрать всё");
    assert_eq!(label(&app, "FilesTab::grid"), "Сетка");
    files.set_entries(slint::ModelRc::new(slint::VecModel::from(
        (0..3)
            .map(|i| FileItem {
                name: format!("{i}.txt").into(),
                relative_path: format!("{i}.txt").into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    files.set_view("grid".into());
    let rows = ElementHandle::find_by_element_id(&app, "FilesTab::grid-row").collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert!(
        rows[1].absolute_position().x > rows[0].absolute_position().x,
        "grid must have multiple columns at default width"
    );
    files.set_view("list".into());
    let editor = app.global::<EditorModel>();
    editor.set_open(true);
    editor.set_ready(true);
    editor.set_name("a.txt".into());
    editor.set_dirty(true);
    editor.set_content("fixture".into());
    assert_eq!(label(&app, "AppWindow::probe-editor-dirty"), "true");
    assert_eq!(label(&app, "EditorDialog::save"), "Сохранить");
    for (width, height) in [(940., 620.), (1280., 820.)] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        let content = element(&app, "EditorDialog::content");
        assert!(content.size().width > 700.);
        assert!(
            content.size().height > 300.,
            "editor height {} at {width}x{height}",
            content.size().height
        );
        for id in ["EditorDialog::save", "EditorDialog::close"] {
            let e = element(&app, id);
            assert!(e.absolute_position().y + e.size().height <= height);
            assert!(e.absolute_position().x + e.size().width <= width);
        }
    }
    editor.set_discard_open(true);
    assert_eq!(label(&app, "EditorDialog::confirm-discard"), "Отбросить");
    assert_eq!(label(&app, "AppWindow::probe-editor-discard-open"), "true");
    editor.set_open(false);
    files.set_loading(true);
    assert_eq!(
        element(&app, "FilesTab::new-file").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "FilesTab::upload").accessible_enabled(),
        Some(false)
    );
    slint::select_bundled_translation("en").unwrap();
    app.hide().unwrap();
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, id: &str) -> String {
    element(app, id).accessible_label().unwrap().into()
}
