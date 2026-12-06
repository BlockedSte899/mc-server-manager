//! Presentation/state/input regressions on pinned headless backend. Production
//! filesystem/clipboard/draft guards remain in files_view::tests, not this demo.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    services::theme, AppWindow, DesktopModel, EditorModel, FilesModel, ImageViewerModel,
    SettingsModel, Theme,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
slint::slint! {export component Metrics inherits Window {in property<string> value;in property<length> font:12px;out property<float> measured:sample.preferred-width/1px;sample:=Text{text:root.value;font-size:root.font;}}}
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn c(parent: &ElementHandle, id: &str) -> ElementHandle {
    parent
        .query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn inside(item: &ElementHandle, parent: &ElementHandle) {
    let p = item.absolute_position();
    let s = item.size();
    let q = parent.absolute_position();
    let t = parent.size();
    assert!(
        p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?} {p:?} {s:?} outside {:?} {q:?} {t:?}",
        item.id(),
        parent.id()
    );
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}
fn click(app: &AppWindow, id: &str) {
    wait(600);
    e(app, id).mock_single_click(PointerEventButton::Left);
}
const OPERATIONS: &[&str] = &[
    "new-file",
    "new-folder",
    "upload",
    "copy",
    "cut",
    "paste",
    "rename",
    "zip",
    "unzip",
    "delete",
];

#[test]
fn compact_files_panel_dense_rows_controlled_actions_focus_and_states() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    let metrics = Metrics::new().unwrap();
    for lang in ["en", "ru"] {
        for palette in theme::IDS[..7].iter().copied().chain(["light"]) {
            for (w, h) in [(940., 620.), (1280., 820.), (1142., 833.)] {
                for preset in [
                    "files-reference",
                    "files-reference-nested",
                    "files-reference-grid",
                ] {
                    gallery::show(&app, preset, lang, false).unwrap();
                    gallery::palette_named(&app, palette);
                    app.window().set_size(slint::LogicalSize::new(w, 2400.));
                    wait(0);
                    let rows = ElementHandle::find_by_element_type_name(&app, "FileRow")
                        .collect::<Vec<_>>();
                    let count = app.global::<FilesModel>().get_entries().row_count();
                    assert_eq!(rows.len(), count);
                    let parts = rows
                        .iter()
                        .map(|row| {
                            (
                                ["glyph", "name", "size"]
                                    .map(|id| c(row, &format!("FileRow::{id}"))),
                                row.query_descendants()
                                    .match_id("FileRow::modified")
                                    .find_first(),
                            )
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "FileRow::open-entry").count(),
                        0
                    );
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "FileRow::check").count(),
                        0
                    );
                    app.window().set_size(slint::LogicalSize::new(w, h));
                    wait(0);
                    let panel = ElementHandle::find_by_element_type_name(&app, "FilesTab")
                        .next()
                        .unwrap();
                    assert!(
                        panel.absolute_position().x >= 20.
                            && panel.absolute_position().x + panel.size().width <= w - 19.9
                    );
                    let header = e(&app, "FilesTab::header");
                    inside(&header, &panel);
                    assert_eq!(header.size().height, 44.);
                    assert!(
                        ElementHandle::find_by_element_id(&app, "FilesTab::subtitle")
                            .next()
                            .is_none()
                    );
                    for id in ["title", "select-all", "open-folder", "refresh"] {
                        let item = e(&app, &format!("FilesTab::{id}"));
                        inside(&item, &header);
                        assert!(
                            (item.absolute_position().y + item.size().height / 2.
                                - header.absolute_position().y
                                - 22.)
                                .abs()
                                < 0.1
                        );
                    }
                    let navigation = e(&app, "FilesTab::navigation");
                    inside(&navigation, &panel);
                    assert_eq!(navigation.size().height, 28.);
                    for id in [
                        "root-path",
                        "up",
                        "path",
                        "sort",
                        "sort-direction",
                        "list",
                        "grid",
                    ] {
                        inside(&e(&app, &format!("FilesTab::{id}")), &navigation);
                    }
                    let toolbar = e(&app, "FilesTab::toolbar");
                    inside(&toolbar, &panel);
                    assert!([28., 62.].contains(&toolbar.size().height));
                    for action in OPERATIONS {
                        let button = e(&app, &format!("FilesTab::{action}"));
                        inside(&button, &toolbar);
                        assert_eq!(button.size().height, 28.);
                        let caption = c(&button, "FileAction::caption");
                        let glyph = c(&button, "FileAction::glyph");
                        inside(&caption, &button);
                        inside(&glyph, &button);
                        assert_eq!(glyph.size(), slint::LogicalSize::new(14., 14.));
                        metrics.set_value(button.accessible_label().unwrap());
                        assert!(
                            metrics.get_measured() <= caption.size().width + 0.1,
                            "{lang} {action} full localized text"
                        );
                        assert!(
                            glyph.absolute_position().x + 14. + 5.
                                <= caption.absolute_position().x + 0.1
                        );
                    }
                    let scroll = e(&app, "FilesTab::scroll");
                    inside(&scroll, &panel);
                    assert!(scroll.size().height >= 180., "usable minimum work area");
                    scroll.scroll(0., 100000.);
                    let grid = preset.ends_with("grid");
                    for (row, ([glyph, name, size], modified)) in rows.iter().zip(&parts) {
                        assert_eq!(row.size().height, if grid { 96. } else { 38. });
                        for child in [glyph, name, size] {
                            inside(child, row);
                        }
                        assert_eq!(glyph.size().width, if grid { 28. } else { 16. });
                        assert!(row
                            .accessible_description()
                            .unwrap()
                            .contains(name.accessible_label().unwrap().as_str()));
                        if !grid {
                            let modified = modified.as_ref().unwrap();
                            inside(modified, row);
                            metrics.set_value(modified.accessible_label().unwrap());
                            assert!(
                                metrics.get_measured() <= modified.size().width + 0.1,
                                "full human date not truncated"
                            );
                            assert!(!modified.accessible_label().unwrap().contains('T'));
                            assert_ne!(modified.accessible_label().unwrap(), "—");
                            assert!(
                                name.absolute_position().x + name.size().width + 16.
                                    <= size.absolute_position().x + 0.1
                            );
                        }
                    }
                    scroll.scroll(0., -100000.);
                    inside(rows.last().unwrap(), &scroll);
                    if grid {
                        assert!(
                            rows[1].absolute_position().x > rows[0].absolute_position().x,
                            "actual multi-column grid"
                        );
                    }
                    eprintln!(
                        "files {lang} {palette} {w}x{h} {preset}: toolbar={} rows={} viewport={}",
                        toolbar.size().height,
                        count,
                        scroll.size().height
                    );
                }
            }
        }
    }

    gallery::show(&app, "files-reference", "en", false).unwrap();
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    let rows = ElementHandle::find_by_element_type_name(&app, "FileRow").collect::<Vec<_>>();
    let first = rows[0].clone();
    let selected = Rc::new(RefCell::new(Vec::new()));
    let log = selected.clone();
    app.global::<FilesModel>()
        .on_select(move |name, add| log.borrow_mut().push((name.to_string(), add)));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let log = opened.clone();
    app.global::<FilesModel>()
        .on_open_entry(move |name| log.borrow_mut().push(name.to_string()));
    wait(600);
    first.mock_single_click(PointerEventButton::Left);
    assert_eq!(&*selected.borrow(), &[("bundler".into(), false)]);
    assert!(
        opened.borrow().is_empty(),
        "single click selects, never opens"
    );
    for modifier in [Key::Control, Key::Meta] {
        wait(600);
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: modifier.into(),
        });
        first.mock_single_click(PointerEventButton::Left);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: modifier.into(),
        });
        assert!(selected.borrow().last().unwrap().1);
    }
    key(&app, Key::Return);
    assert_eq!(&*opened.borrow(), &["bundler"]);
    key(&app, " ");
    assert_eq!(
        selected.borrow().last().unwrap(),
        &("bundler".into(), false)
    );
    wait(600);
    first.mock_single_click(PointerEventButton::Left);
    first.mock_single_click(PointerEventButton::Left);
    assert_eq!(
        opened.borrow().len(),
        2,
        "one additional open per double click"
    );
    let old = app
        .global::<FilesModel>()
        .get_entries()
        .row_data(0)
        .unwrap();
    assert!(
        !old.selected,
        "selection remains controller-owned, no direct row model write"
    );

    // Controlled dropdown: rejected intent must not fabricate a new active sort.
    let sorts = Rc::new(RefCell::new(Vec::new()));
    let log = sorts.clone();
    app.global::<FilesModel>()
        .on_sort(move |key| log.borrow_mut().push(key.to_string()));
    click(&app, "FilesTab::sort");
    key(&app, Key::DownArrow);
    key(&app, Key::Escape);
    assert_eq!(&*sorts.borrow(), &["size"]);
    assert_eq!(app.global::<FilesModel>().get_sort_key(), "name");
    assert_eq!(
        e(&app, "FilesTab::sort").accessible_value().unwrap(),
        "Name"
    );
    click(&app, "FilesTab::sort");
    ElementHandle::find_by_accessible_label(&app, "Modified")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(sorts.borrow().last().unwrap(), "modified");

    let calls = Rc::new(RefCell::new(Vec::new()));
    macro_rules! record {
        ($cb:ident,$id:literal) => {{
            let log = calls.clone();
            app.global::<FilesModel>()
                .$cb(move || log.borrow_mut().push($id));
        }};
    }
    record!(on_new_file, "new-file");
    record!(on_new_folder, "new-folder");
    record!(on_upload, "upload");
    record!(on_copy, "copy");
    record!(on_cut, "cut");
    record!(on_paste, "paste");
    record!(on_rename, "rename");
    record!(on_zip, "zip");
    record!(on_unzip, "unzip");
    record!(on_delete, "delete");
    record!(on_select_all, "select-all");
    record!(on_clear_clipboard, "clear-clipboard");
    record!(on_open_folder, "open-folder");
    record!(on_refresh, "refresh");
    record!(on_toggle_sort, "sort-direction");
    record!(on_up, "up");
    let m = app.global::<FilesModel>();
    m.set_path("logs".into());
    m.set_selected_count(2);
    m.set_clipboard_count(2);
    m.set_can_unzip(true);
    for action in OPERATIONS.iter().copied().chain([
        "select-all",
        "clear-clipboard",
        "open-folder",
        "refresh",
        "sort-direction",
        "up",
    ]) {
        e(&app, &format!("FilesTab::{action}")).invoke_accessible_default_action();
        assert_eq!(calls.borrow_mut().pop(), Some(action));
    }
    m.set_selected_count(0);
    m.set_clipboard_count(0);
    m.set_can_unzip(false);
    for action in ["rename", "delete", "copy", "cut", "paste", "unzip"] {
        assert_eq!(
            e(&app, &format!("FilesTab::{action}")).accessible_enabled(),
            Some(false)
        );
    }
    assert_eq!(
        e(&app, "FilesTab::zip").accessible_enabled(),
        Some(true),
        "native archive-whole-folder semantics preserved without selection"
    );
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "FilesTab::clear-clipboard").count(),
        0,
        "strip only when a real clipboard exists"
    );
    let views = Rc::new(RefCell::new(Vec::new()));
    let log = views.clone();
    m.on_set_view(move |view| log.borrow_mut().push(view.to_string()));
    e(&app, "FilesTab::grid").invoke_accessible_default_action();
    assert_eq!(&*views.borrow(), &["grid"]);
    assert_eq!(
        m.get_view(),
        "list",
        "view stays controlled until callback accepts"
    );
    m.set_dragging(true);
    assert!(
        ElementHandle::find_by_accessible_label(&app, "Drop files to upload")
            .next()
            .is_some()
    );
    m.set_dragging(false);

    for state in [
        "loading", "busy", "picking", "dialog", "editor", "image", "quitting",
    ] {
        click(&app, "FilesTab::new-file");
        calls.borrow_mut().clear();
        match state {
            "loading" => m.set_loading(true),
            "busy" => m.set_busy(true),
            "picking" => m.set_picking(true),
            "dialog" => m.set_dialog("delete".into()),
            "editor" => app.global::<EditorModel>().set_open(true),
            "image" => app.global::<ImageViewerModel>().set_open(true),
            _ => app.global::<DesktopModel>().set_quitting(true),
        }
        wait(0);
        for action in OPERATIONS.iter().copied().chain([
            "refresh",
            "open-folder",
            "sort-direction",
            "select-all",
        ]) {
            let b = e(&app, &format!("FilesTab::{action}"));
            assert_eq!(b.accessible_enabled(), Some(false), "{state} {action}");
            b.invoke_accessible_default_action();
        }
        key(&app, Key::Return);
        key(&app, " ");
        assert!(
            calls.borrow().is_empty(),
            "disabled focus cannot activate stale action in {state}"
        );
        m.set_loading(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_dialog("".into());
        app.global::<EditorModel>().set_open(false);
        app.global::<ImageViewerModel>().set_open(false);
        app.global::<DesktopModel>().set_quitting(false);
        wait(0);
    }
    for preset in [
        "files-reference-empty",
        "files-reference-loading",
        "files-reference-busy",
        "files-error",
    ] {
        gallery::show(&app, preset, "en", false).unwrap();
        let panel = ElementHandle::find_by_element_type_name(&app, "FilesTab")
            .next()
            .unwrap();
        match preset {
            "files-reference-empty" => {
                assert!(
                    ElementHandle::find_by_accessible_label(&app, "This folder is empty")
                        .next()
                        .is_some()
                );
                assert_eq!(
                    e(&app, "FilesTab::select-all").accessible_enabled(),
                    Some(false)
                );
                assert_eq!(e(&app, "FilesTab::zip").accessible_enabled(), Some(false));
            }
            "files-reference-loading" => {
                assert!(ElementHandle::find_by_accessible_label(&app, "Loading…")
                    .next()
                    .is_some());
                assert_eq!(
                    e(&app, "FilesTab::refresh").accessible_enabled(),
                    Some(false)
                );
            }
            "files-reference-busy" => {
                assert!(ElementHandle::find_by_accessible_label(&app, "Working…")
                    .next()
                    .is_some());
                assert_eq!(
                    e(&app, "FilesTab::upload").accessible_enabled(),
                    Some(false)
                );
            }
            _ => {
                let message = m.get_error();
                assert!(!message.is_empty());
                assert!(ElementHandle::find_by_accessible_label(&app, &message)
                    .next()
                    .is_some());
            }
        }
        inside(&e(&app, "FilesTab::toolbar"), &panel);
    }
    gallery::show(&app, "files-reference", "en", false).unwrap();
    let row = ElementHandle::find_by_element_type_name(&app, "FileRow")
        .next()
        .unwrap();
    let date = c(&row, "FileRow::modified");
    let en = date.accessible_label().unwrap();
    app.global::<SettingsModel>().set_lang("ru".into());
    let ru = date.accessible_label().unwrap();
    assert_ne!(en, ru);
    assert!(en.contains('/'));
    assert!(ru.contains('.'));
    gallery::wire_files_demo(&app);
    m.invoke_select("bundler".into(), false);
    m.invoke_select("logs".into(), true);
    assert_eq!(m.get_selected_count(), 2);
    m.invoke_copy();
    assert_eq!(m.get_clipboard_count(), 2);
    assert!(
        ElementHandle::find_by_element_id(&app, "FilesTab::clear-clipboard")
            .next()
            .is_some()
    );
    m.invoke_clear_clipboard();
    assert_eq!(m.get_clipboard_count(), 0);
    m.invoke_set_view("grid".into());
    assert_eq!(m.get_view(), "grid");
    assert_eq!(e(&app, "FilesTab::grid").accessible_checked(), Some(true));
    let row = ElementHandle::find_by_element_type_name(&app, "FileRow")
        .next()
        .unwrap();
    let probe = c(&row, "FileRow::probe-paints");
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(5., 5.),
    });
    for base in ["light", "dark"] {
        gallery::palette_named(&app, base);
        for (r, g, b) in [(255, 255, 0), (8, 12, 28), (255, 0, 0), (120, 120, 120)] {
            app.global::<Theme>()
                .set_accent(slint::Color::from_rgb_u8(r, g, b));
            let text = probe.accessible_label().unwrap();
            let bg = text
                .split(',')
                .map(|v| v.parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            let surface = app.global::<Theme>().get_surface2();
            for (actual, (a, s)) in bg.iter().zip([r, g, b].into_iter().zip([
                surface.red(),
                surface.green(),
                surface.blue(),
            ])) {
                assert!(
                    (actual - (a as f64 * 0.12 + s as f64 * 0.88)).abs() <= 1.1,
                    "live custom selected row tone"
                );
            }
        }
    }
    app.hide().unwrap();
}
