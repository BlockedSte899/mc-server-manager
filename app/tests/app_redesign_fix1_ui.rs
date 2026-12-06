//! Consolidated native-checkpoint regressions on the real presentation tree.
//! No production controller/IO or native GUI; geometry is not a visual verdict.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{cell::RefCell, future::Future, pin::Pin, rc::Rc};

fn run(test: impl FnOnce(AppWindow) -> Pin<Box<dyn Future<Output = ()>>> + 'static) {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    slint::spawn_local(async move {
        let cleanup = app.clone_strong();
        test(app).await;
        cleanup.hide().unwrap();
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn key(app: &AppWindow, key: Key) {
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
}
fn inside(e: &ElementHandle, viewport: &ElementHandle) {
    let p = e.absolute_position();
    let s = e.size();
    let b = viewport.absolute_position();
    let bs = viewport.size();
    assert!(
        s.width > 0.
            && s.height > 0.
            && p.x >= b.x - 0.1
            && p.y >= b.y - 0.1
            && p.x + s.width <= b.x + bs.width + 0.1
            && p.y + s.height <= b.y + bs.height + 0.1,
        "{:?} {p:?} {s:?} outside viewport {b:?} {bs:?}",
        e.id()
    );
}
slint::slint! {
    export component FixMetrics inherits Window {
        in property<string> value;
        out property<float> short-width: short.preferred-width / 1px;
        out property<float> caption-height: caption.preferred-height / 1px;
        short := Text { text: root.value; font-size: 13px; }
        caption := Text { width: 220px; text: root.value; font-size: 14px; wrap: word-wrap; }
    }
}

#[test]
fn checkpoint_fixes_real_tree_regressions() {
    run(|app| {
        Box::pin(async move {
            files_last_row_real_wheel_and_tab_reveal(app.clone_strong()).await;
            files_short_open_glyphs_fit_list_and_grid(app.clone_strong()).await;
            velocity_full_wrapped_caption_keeps_secret_compact_and_masked(app.clone_strong()).await;
            settings_shell_stays_fixed_while_loading_destroys_drafts(app.clone_strong()).await;
            restore_picker_full_focus_explicit_multiworld_navigation_and_busy_guard(
                app.clone_strong(),
            )
            .await;
            config_actual_bundled_hint_is_localized(app).await;
        })
    });
}
async fn files_short_open_glyphs_fit_list_and_grid(app: AppWindow) {
    let metrics = FixMetrics::new().unwrap();
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                for preset in ["files", "files-grid"] {
                    gallery::show(&app, preset, lang, light).unwrap();
                    app.window().set_size(slint::LogicalSize::new(1280., 1000.));
                    element(&app, "FilesTab::scroll").scroll(0., 10000.);
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "FileRow::open-entry").count(),
                        0,
                        "no persistent Open button"
                    );
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "FileRow::check").count(),
                        0,
                        "no per-row checkbox"
                    );
                    let rows = ElementHandle::find_by_element_type_name(&app, "FileRow")
                        .collect::<Vec<_>>();
                    assert_eq!(rows.len(), 8);
                    let parts = rows
                        .iter()
                        .map(|row| {
                            ["glyph", "name", "size"].map(|id| {
                                row.query_descendants()
                                    .match_id(format!("FileRow::{id}"))
                                    .find_first()
                                    .unwrap()
                            })
                        })
                        .collect::<Vec<_>>();
                    app.window().set_size(slint::LogicalSize::new(w, h));
                    let viewport = element(&app, "FilesTab::scroll");
                    viewport.scroll(0., 10000.);
                    for (row, [glyph, name, size]) in rows.iter().zip(&parts) {
                        inside(glyph, row);
                        inside(name, row);
                        inside(size, row);
                        assert_eq!(
                            glyph.size().width,
                            if preset == "files" { 16. } else { 28. }
                        );
                        assert!(name
                            .accessible_label()
                            .unwrap()
                            .contains("community-config-"));
                        assert!(row
                            .accessible_description()
                            .unwrap()
                            .contains(if lang == "ru" {
                                "Enter — открыть"
                            } else {
                                "Enter to open"
                            }));
                        metrics.set_value(size.accessible_label().unwrap());
                        assert!(
                            metrics.get_short_width() <= size.size().width + 0.1,
                            "size caption remains readable"
                        );
                        if preset == "files" {
                            assert!(
                                glyph.absolute_position().x + glyph.size().width
                                    < name.absolute_position().x
                            );
                            assert_eq!(row.size().height, 38.);
                        }
                    }
                    viewport.scroll(0., -10000.);
                    inside(&rows[7], &viewport);
                }
            }
        }
    }
}

async fn velocity_full_wrapped_caption_keeps_secret_compact_and_masked(app: AppWindow) {
    // Geometry alone cannot distinguish a clipped single line from a
    // two-line caption sharing the same34px row. Assert wrap explicitly,
    // then independently measure the full localized paragraph below.
    let source = include_str!("../ui/velocity-tab.slint");
    let caption_line = source
        .lines()
        .find(|line| line.contains("Text {") && line.contains("@tr(\"Forwarding secret\")"))
        .unwrap();
    assert!(
        caption_line.contains("wrap: word-wrap"),
        "secret caption must wrap, not just have a tall rectangle"
    );
    let metrics = FixMetrics::new().unwrap();
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                gallery::show(&app, "velocity", lang, light).unwrap();
                app.window().set_size(slint::LogicalSize::new(w, h));
                let text = if lang == "ru" {
                    "Секрет передачи данных игрока"
                } else {
                    "Forwarding secret"
                };
                let caption = ElementHandle::find_by_accessible_label(&app, text)
                    .find(|e| e.type_name().as_deref() == Some("Text"))
                    .unwrap();
                metrics.set_value(text.into());
                assert!(
                    caption.size().height + 0.1 >= metrics.get_caption_height(),
                    "caption {:?}, needs {}px",
                    caption.size(),
                    metrics.get_caption_height()
                );
                let input = element(&app, "VelocityTab::secret");
                assert!((input.size().height - 34.).abs() < 0.1 && input.size().width > 300.);
                app.global::<VelocityModel>()
                    .set_secret("synthetic secret never exposed".into());
                assert_eq!(input.accessible_value().unwrap(), "");
            }
        }
    }
}

async fn config_actual_bundled_hint_is_localized(app: AppWindow) {
    for lang in ["ru", "en"] {
        gallery::show(&app, "config", lang, false).unwrap();
        let expected = if lang == "ru" {
            "Изменения — после перезапуска. Иконка PNG: строго 64×64."
        } else {
            "Changes apply after restart. PNG icon: exactly 64×64."
        };
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, expected).count(),
            0,
            "no persistent Config header hint {lang}"
        );
        let expected = if lang == "ru" {
            "Требуется PNG 64×64"
        } else {
            "Requires a 64×64 PNG"
        };
        assert_eq!(
            element(&app, "ConfigTab::pick-icon")
                .accessible_description()
                .as_deref(),
            Some(expected)
        );
    }
}

async fn settings_shell_stays_fixed_while_loading_destroys_drafts(app: AppWindow) {
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                gallery::show(&app, "settings-servers", lang, light).unwrap();
                app.window().set_size(slint::LogicalSize::new(w, h));
                let ids = [
                    "SettingsScreen::back",
                    "SettingsScreen::heading",
                    "SettingsScreen::save",
                    "SettingsScreen::search",
                    "SettingsScreen::category-all",
                    "SettingsScreen::category-notifications",
                ];
                let baseline = ids.map(|id| {
                    let e = element(&app, id);
                    (e.absolute_position().y, e.size().height)
                });
                for (loading, saving, error) in [
                    (false, true, false),
                    (false, false, true),
                    (true, false, false),
                    (true, false, true),
                    (false, false, false),
                ] {
                    let m = app.global::<SettingsModel>();
                    m.set_loading(loading);
                    m.set_saving(saving);
                    m.set_error(if error {
                        "Synthetic error. ".repeat(50).into()
                    } else {
                        "".into()
                    });
                    for (id, (y, height)) in ids.iter().zip(baseline) {
                        let e = element(&app, id);
                        assert!((e.absolute_position().y-y).abs()<0.1 && (e.size().height-height).abs()<0.1,"{id} jumps {lang} {w} loading={loading} saving={saving} error={error}: {:?} vs y={y}",e.absolute_position());
                    }
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "SettingsScreen::servers-dir")
                            .count(),
                        usize::from(!loading)
                    );
                    assert!(element(&app, "SettingsScreen::search")
                        .accessible_enabled()
                        .unwrap());
                    assert_eq!(
                        element(&app, "SettingsScreen::save")
                            .accessible_enabled()
                            .unwrap(),
                        !loading && !saving
                    );
                }
            }
        }
    }
}

async fn restore_picker_full_focus_explicit_multiworld_navigation_and_busy_guard(app: AppWindow) {
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                gallery::show(&app, "backups", lang, light).unwrap();
                app.window().set_size(slint::LogicalSize::new(w, h));
                let worlds = app.global::<WorldsModel>().get_worlds();
                assert!(worlds.row_count() >= 2);
                app.global::<WorldsModel>().set_restore_target("".into());
                let picker = element(&app, "BackupsPage::restore-target");
                let source = include_str!("../ui/worlds-tab.slint");
                let picker_source = source
                    .split("component RestoreWorldPicker")
                    .nth(1)
                    .unwrap()
                    .split("export component BackupsPage")
                    .next()
                    .unwrap();
                assert!(
                    picker_source.contains(
                        "border-color: focus.has-focus ? Theme.accent : Theme.control-border"
                    ),
                    "focus ring follows the actual picker scope"
                );
                let focus = picker
                    .query_descendants()
                    .match_id("RestoreWorldPicker::focus")
                    .find_first()
                    .unwrap();
                assert_eq!(focus.size(), picker.size(), "full34px focus frame");
                assert_eq!(
                    app.global::<WorldsModel>().get_restore_target(),
                    "",
                    "no automatic selection on open"
                );
                let restores = Rc::new(RefCell::new(0));
                let record = restores.clone();
                app.global::<WorldsModel>()
                    .on_restore_backup(move |_| *record.borrow_mut() += 1);
                let record = restores.clone();
                app.global::<WorldsModel>()
                    .on_confirm(move || *record.borrow_mut() += 1);
                picker.single_click(PointerEventButton::Left).await;
                key(&app, Key::Escape);
                assert_eq!(app.global::<WorldsModel>().get_restore_target(), "");
                for (k, index) in [
                    (Key::Home, 0),
                    (Key::End, 1),
                    (Key::UpArrow, 0),
                    (Key::DownArrow, 1),
                ] {
                    key(&app, k);
                    assert_eq!(
                        picker.accessible_value().unwrap(),
                        worlds.row_data(index).unwrap().name
                    );
                    inside(&focus, &picker);
                }
                key(&app, Key::Return);
                key(&app, Key::Escape);
                assert_eq!(*restores.borrow(), 0, "opening/choosing is not restore");
                let before = picker.accessible_value().unwrap();
                app.global::<WorldsModel>().set_busy(true);
                picker.single_click(PointerEventButton::Left).await;
                key(&app, Key::Home);
                assert_eq!(picker.accessible_value().unwrap(), before);
                assert!(!picker.accessible_enabled().unwrap());
                assert_eq!(*restores.borrow(), 0);
            }
        }
    }
}

async fn files_last_row_real_wheel_and_tab_reveal(app: AppWindow) {
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                gallery::show(&app, "files", lang, light).unwrap();
                assert_eq!(app.global::<FilesModel>().get_breadcrumbs().row_count(), 2);
                let navigation = Rc::new(RefCell::new(String::new()));
                let record = navigation.clone();
                app.global::<FilesModel>()
                    .on_navigate(move |path| *record.borrow_mut() = path.to_string());
                ElementHandle::find_by_accessible_label(&app, "community configuration")
                    .next()
                    .unwrap()
                    .invoke_accessible_default_action();
                assert_eq!(&*navigation.borrow(), "plugins/community configuration");
                // Acquire stable handles while all eight fit; the testing search
                // API intentionally omits fully clipped items (as does native MCP).
                app.window().set_size(slint::LogicalSize::new(1280., 1000.));
                element(&app, "FilesTab::scroll").scroll(0., 10000.);
                let rows =
                    ElementHandle::find_by_element_type_name(&app, "FileRow").collect::<Vec<_>>();
                assert_eq!(rows.len(), 8);
                app.window().set_size(slint::LogicalSize::new(w, h));
                let viewport = element(&app, "FilesTab::scroll");
                viewport.scroll(0., 10000.);
                let before = rows[7].absolute_position().y;
                // ElementHandle::scroll dispatches an actual PointerScrolled event
                // at the viewport center (over the row TouchArea), not content-y.
                viewport.scroll(0., -10000.);
                eprintln!(
                    "wheel {lang} {w}x{h}: last y {before} -> {}, viewport {:?} {:?}",
                    rows[7].absolute_position().y,
                    viewport.absolute_position(),
                    viewport.size()
                );
                inside(&rows[7], &viewport);
                assert_eq!(app.global::<FilesModel>().get_entries().row_count(), 8);
                assert_eq!(app.global::<FilesModel>().get_clipboard_count(), 2);
                assert_eq!(
                    app.global::<FilesModel>().get_path(),
                    "plugins/community configuration"
                );
                if before + 38. > viewport.absolute_position().y + viewport.size().height {
                    assert!(
                        rows[7].absolute_position().y < before,
                        "wheel must move content"
                    );
                }
                // Reset with wheel, focus only the first visible row by pointer,
                // then walk normal Tab order, proving the actual last-row target.
                viewport.scroll(0., 10000.);
                let selected = Rc::new(RefCell::new(String::new()));
                let record = selected.clone();
                app.global::<FilesModel>()
                    .on_select(move |name, _| *record.borrow_mut() = name.to_string());
                let opened = Rc::new(RefCell::new(String::new()));
                let record = opened.clone();
                app.global::<FilesModel>()
                    .on_open_entry(move |name| *record.borrow_mut() = name.to_string());
                let p = rows[0].absolute_position();
                app.window().dispatch_event(WindowEvent::PointerPressed {
                    position: slint::LogicalPosition::new(p.x + 55., p.y + 20.),
                    button: PointerEventButton::Left,
                });
                app.window().dispatch_event(WindowEvent::PointerReleased {
                    position: slint::LogicalPosition::new(p.x + 55., p.y + 20.),
                    button: PointerEventButton::Left,
                });
                assert_eq!(&*selected.borrow(), "community-config-0.properties");
                // Dense rows have ONE keyboard target: Space selects, Enter opens.
                for _ in 0..7 {
                    key(&app, Key::Tab);
                }
                key(&app, Key::Return);
                assert_eq!(
                    &*opened.borrow(),
                    "community-config-7.properties",
                    "real last-row keyboard focus"
                );
                inside(&rows[7], &viewport);
            }
        }
    }
}

// Source catalog guard complements the actual bundled runtime assertion above.
// It checks only production @tr keys, not synthetic gallery English or technical
// labels deliberately outside @tr. Gettext contexts remain distinct.
fn quoted(input: &str) -> (String, &str) {
    let input = input.trim_start();
    assert!(input.starts_with('"'));
    let mut escaped = false;
    for (i, c) in input.char_indices().skip(1) {
        if !escaped && c == '"' {
            return (serde_json::from_str(&input[..=i]).unwrap(), &input[i + 1..]);
        }
        escaped = !escaped && c == '\\';
    }
    panic!("unterminated catalog string");
}
#[test]
fn every_production_translation_key_has_nonempty_matching_ru_catalog_entry() {
    use std::collections::BTreeMap;
    let po = include_str!("../translations/ru/LC_MESSAGES/mc-server-manager.po");
    let mut catalog = BTreeMap::new();
    for block in po.split("\n\n") {
        let (mut context, mut id, mut value) = (String::new(), String::new(), String::new());
        let mut field = "";
        for line in block.lines() {
            if let Some(s) = line.strip_prefix("msgctxt ") {
                context = quoted(s).0;
                field = "context";
            } else if let Some(s) = line.strip_prefix("msgid ") {
                id = quoted(s).0;
                field = "id";
            } else if let Some(s) = line
                .strip_prefix("msgstr ")
                .or_else(|| line.strip_prefix("msgstr[0] "))
            {
                value = quoted(s).0;
                field = "value";
            } else if line.starts_with('"') {
                let part = quoted(line).0;
                match field {
                    "context" => context.push_str(&part),
                    "id" => id.push_str(&part),
                    "value" => value.push_str(&part),
                    _ => {}
                }
            } else if line.starts_with("msg") {
                field = "";
            }
        }
        if !block.contains("#, fuzzy") {
            catalog.insert((context, id), value);
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut checked = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("slint") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for call in source.split("@tr(").skip(1) {
            let (first, rest) = quoted(call);
            let (context, id) = if let Some(rest) = rest.trim_start().strip_prefix("=>") {
                (first, quoted(rest).0)
            } else {
                (String::new(), first)
            };
            assert!(
                catalog
                    .get(&(context.clone(), id.clone()))
                    .is_some_and(|v| !v.is_empty()),
                "missing/empty RU @tr key in {}: context={context:?} id={id:?}",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked > 400,
        "production string audit must not silently lose scope"
    );
    eprintln!(
        "Audited {checked} production @tr uses (including contexts), all nonempty RU entries"
    );
}
