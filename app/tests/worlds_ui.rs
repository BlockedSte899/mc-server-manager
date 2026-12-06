//! Public Worlds contract, translations, concrete disabled children and geometry.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, BackupItem, DatapackItem, DatapackProject, GameruleItem, Nav, ServerView, WorldItem,
    WorldsModel,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, ModelRc, VecModel,
};
use std::time::Duration;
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
fn scroll_worlds_down(app: &AppWindow) {
    let p = element(app, "WorldsTab::content").absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + 20., p.y + 80.),
        delta_x: 0.,
        delta_y: -700.,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(500));
}
fn dirty_gutters(app: &AppWindow, width: f32, height: f32, language: &str) {
    let dots: Vec<_> = ElementHandle::find_by_element_id(app, "SettingLabel::dirty-dot").collect();
    let captions: Vec<_> =
        ElementHandle::find_by_element_id(app, "SettingLabel::caption").collect();
    let flag_rows = ["hardcore-row", "allow-commands-row", "difficulty-row"]
        .map(|id| bounded(app, &format!("WorldsTab::{id}"), width, height));
    for adjacent in flag_rows.windows(2) {
        assert!(
            adjacent[0].absolute_position().y + adjacent[0].size().height
                < adjacent[1].absolute_position().y
        );
    }
    let controls = ["hardcore", "allow-commands", "difficulty"]
        .map(|id| bounded(app, &format!("WorldsTab::{id}"), width, height));
    for (row, control) in flag_rows.iter().zip(&controls) {
        assert!(
            (row.absolute_position().x + row.size().width
                - control.absolute_position().x
                - control.size().width)
                .abs()
                < 0.1
        );
    }
    let rule_rows: Vec<_> =
        ElementHandle::find_by_element_id(app, "WorldsTab::rule-controls").collect();
    let viewport = bounded(app, "WorldsTab::content", width, height);
    let vp = viewport.absolute_position();
    assert_eq!(dots.len(), 3);
    assert_eq!(captions.len(), 7);
    assert_eq!(rule_rows.len(), 4);
    let flag_names = if language == "ru" {
        [
            "Хардкор (изменено)",
            "Разрешить команды",
            "Сложность (изменено)",
        ]
    } else {
        [
            "Hardcore (modified)",
            "Allow commands",
            "Difficulty (modified)",
        ]
    };
    for (i, caption) in captions.iter().enumerate() {
        let p = caption.absolute_position();
        let s = caption.size();
        let row = if i < 3 {
            &flag_rows[i]
        } else {
            &rule_rows[i - 3]
        };
        let r = row.absolute_position();
        let center = p.y + s.height / 2.;
        assert!((center - r.y - row.size().height / 2.).abs() < 0.1);
        assert!(p.x - 11. >= r.x - 0.1 && p.x + s.width <= r.x + row.size().width + 0.1);
        assert!(p.x - 11. >= vp.x - 0.1 && p.x + s.width <= vp.x + viewport.size().width + 0.1);
        assert!(
            p.y >= vp.y - 0.1 && p.y + s.height <= vp.y + viewport.size().height + 0.1,
            "caption {i} y={} bottom={} viewport={vp:?}+{:?}",
            p.y,
            p.y + s.height,
            viewport.size()
        );
        if i < 3 {
            assert_eq!(caption.accessible_label().as_deref(), Some(flag_names[i]));
        }
        let marker = dots.iter().find(|dot| {
            let d = dot.absolute_position();
            (p.x - 11. - d.x).abs() < 0.1 && (center - d.y - 3.).abs() < 0.1
        });
        if matches!(i, 0 | 2 | 5) {
            let dot = marker.expect("dirty dot centered to caption and row");
            assert_eq!((dot.size().width, dot.size().height), (6., 6.));
            // Actual gap between the painted dot and the text rectangle.
            assert!((p.x - dot.absolute_position().x - dot.size().width - 5.).abs() < 0.1);
        } else {
            assert!(marker.is_none(), "clean caption {i}");
        }
    }
}
fn click(app: &AppWindow, element: &ElementHandle) {
    let p = element.absolute_position();
    let s = element.size();
    let position = slint::LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
#[test]
fn worlds_probes_russian_modals_geometry_and_disabled_native_inputs() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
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
    assert_eq!(label(&app, "WorldsTab::save-settings"), "Сохранить");
    assert_eq!(
        element(&app, "WorldsTab::save-settings").accessible_enabled(),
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
    app.global::<ServerView>().set_active_tab("backups".into());
    m.set_auto_ready(true);
    m.set_auto_loading(true);
    assert_eq!(
        element(&app, "BackupsPage::auto-days").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "BackupsPage::save-auto").accessible_enabled(),
        Some(false)
    );
    m.set_auto_loading(false);
    assert_eq!(
        element(&app, "BackupsPage::auto-days").accessible_enabled(),
        Some(true)
    );
    m.set_busy(true);
    assert_eq!(
        element(&app, "BackupsPage::auto-keep").accessible_enabled(),
        Some(false)
    );
    m.set_busy(false);
    m.set_confirm_kind("restore".into());
    m.set_confirm_target("world.zip → world".into());
    assert_eq!(label(&app, "WorldConfirmDialog::confirm"), "Подтвердить");
    assert_eq!(
        element(&app, "BackupsPage::auto-days").accessible_enabled(),
        Some(false)
    );
    for (width, height) in [(940., 620.), (1280., 820.)] {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        for id in [
            "WorldConfirmDialog::confirm",
            "WorldConfirmDialog::cancel",
            "ServerScreen::worlds-tab",
            "BackupsPage::auto-days",
            "BackupsPage::auto-keep",
            "BackupsPage::save-auto",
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
    app.global::<ServerView>().set_active_tab("worlds".into());
    m.set_mr_dialog(true);
    assert_eq!(label(&app, "DatapackSearchDialog::search"), "Обзор");
    m.set_mr_query("fixture".into());
    assert_eq!(label(&app, "DatapackSearchDialog::search"), "Поиск");
    m.set_mr_searching(true);
    assert_eq!(
        element(&app, "DatapackSearchDialog::query").accessible_enabled(),
        Some(true)
    );
    m.set_installing(true);
    assert_eq!(
        element(&app, "DatapackSearchDialog::query").accessible_enabled(),
        Some(false)
    );
    m.set_installing(false);
    m.set_mr_dialog(false);
    let world = format!("Очень_длинное_имя_мира_{}", "custom_".repeat(30));
    let backup = format!("{}human-renamed-backup.zip", "long_backup_".repeat(30));
    m.set_worlds(ModelRc::new(VecModel::from(
        [world.as_str(), "city", "wilds"]
            .map(|n| WorldItem {
                name: n.into(),
                selected: n == world,
                size_text: "1 GiB".into(),
                modified: "2026-11-02T00:00:00Z".into(),
                ..Default::default()
            })
            .to_vec(),
    )));
    m.set_selected_world(world.clone().into());
    m.set_restore_target(world.clone().into());
    m.set_backups(ModelRc::new(VecModel::from(vec![BackupItem {
        name: backup.clone().into(),
    }])));
    // Long names remain exact in accessibility; the two panels span the grid.
    let metrics = LabelMetrics::new().unwrap();
    for language in ["ru", "en"] {
        slint::select_bundled_translation(language).unwrap();
        for (width, height) in [(940., 620.), (1280., 820.)] {
            app.window()
                .set_size(slint::LogicalSize::new(width, height));
            app.global::<ServerView>().set_mods_available(true);
            app.global::<ServerView>().set_uses_plugins(true);
            m.set_backup_dialog(false);
            app.global::<ServerView>().set_active_tab("worlds".into());
            let track = bounded(&app, "ServerScreen::navigation", width, height);
            let top_worlds = bounded(&app, "ServerScreen::worlds-tab", width, height);
            let top_backups = bounded(&app, "ServerScreen::backups-tab", width, height);
            let top_files = bounded(&app, "ServerScreen::files-tab", width, height);
            no_horizontal_overlap(&top_worlds, &top_backups);
            no_horizontal_overlap(&top_backups, &top_files);
            assert_eq!(
                top_worlds.absolute_position().y,
                top_backups.absolute_position().y
            );
            assert!(
                top_files.absolute_position().x + top_files.size().width
                    < track.absolute_position().x + track.size().width
            );
            for removed in [
                "WorldsTab::navigation",
                "WorldsTab::refresh",
                "WorldsTab::apply-difficulty",
                "WorldsTab::apply-rule",
            ] {
                assert!(ElementHandle::find_by_element_id(&app, removed)
                    .next()
                    .is_none());
            }
            let select = bounded(&app, "WorldRow::select-world", width, height);
            assert!(select.accessible_label().unwrap().contains(&world));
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
                &select,
                if language == "ru" {
                    "Управление"
                } else {
                    "Manage"
                },
                &metrics,
            );
            assert_eq!(delete.size().width, 30.);
            no_horizontal_overlap(&make, &select);
            no_horizontal_overlap(&select, &delete);
            let cards: Vec<_> =
                ElementHandle::find_by_element_id(&app, "WorldsTab::world-row").collect();
            assert_eq!(cards.len(), 3);
            assert_eq!(
                cards[0].absolute_position().y,
                cards[1].absolute_position().y
            );
            assert_eq!(cards[0].size().width, cards[1].size().width);
            no_horizontal_overlap(&cards[0], &cards[1]);
            if width > 1000. {
                assert_eq!(
                    cards[0].absolute_position().y,
                    cards[2].absolute_position().y
                );
                no_horizontal_overlap(&cards[1], &cards[2]);
            } else {
                assert!(cards[2].absolute_position().y > cards[0].absolute_position().y);
            }
            let pack_panel = element(&app, "WorldsTab::pack-panel");
            let settings_panel = element(&app, "WorldsTab::settings-panel");
            assert!(
                pack_panel.absolute_position().y
                    > cards[2].absolute_position().y + cards[2].size().height
            );
            assert!(
                settings_panel.absolute_position().y
                    > pack_panel.absolute_position().y + pack_panel.size().height
            );
            assert_eq!(pack_panel.size().width, settings_panel.size().width);
            for id in [
                "WorldsTab::install-zip",
                "WorldsTab::install-folder",
                "WorldsTab::modrinth",
            ] {
                bounded(&app, id, width, height);
            }
            m.set_seed(i64::MIN.to_string().into());
            m.set_difficulty("normal".into());
            m.set_settings_ready(true);
            m.set_difficulty_editable(true);
            m.set_hardcore_editable(true);
            m.set_allow_cheats_editable(true);
            m.set_hardcore_dirty(true);
            m.set_difficulty_dirty(true);
            m.set_settings_dirty(true);
            m.set_gamerules(ModelRc::new(VecModel::from(
                [
                    ("keepInventory", "true"),
                    ("doDaylightCycle", "false"),
                    ("randomTickSpeed", "5"),
                    ("spawnRadius", "10"),
                ]
                .map(|(name, value)| GameruleItem {
                    name: name.into(),
                    value: value.into(),
                    boolean_rule: matches!(value, "true" | "false"),
                    editable: true,
                    dirty: name == "randomTickSpeed",
                })
                .to_vec(),
            )));
            {
                let before = element(&app, "WorldsTab::settings-title")
                    .absolute_position()
                    .y;
                scroll_worlds_down(&app);
                if height < 700. {
                    assert!(
                        element(&app, "WorldsTab::settings-title")
                            .absolute_position()
                            .y
                            < before
                    );
                }
            }
            dirty_gutters(&app, width, height, language);
            let seed = bounded(&app, "WorldsTab::seed", width, height);
            let copy = bounded(&app, "WorldsTab::copy-seed", width, height);
            no_horizontal_overlap(&seed, &copy);
            assert_eq!(copy.size().width, 34.);
            assert!(
                (seed.absolute_position().y + seed.size().height / 2.
                    - copy.absolute_position().y
                    - copy.size().height / 2.)
                    .abs()
                    < 1.
            );
            let settings = element(&app, "WorldsTab::settings-panel");
            let rules = element(&app, "WorldsTab::game-rules-panel");
            assert_eq!(settings.size().width, rules.size().width);
            assert!(
                settings.absolute_position().y + settings.size().height
                    < rules.absolute_position().y
            );
            assert_eq!(
                ElementHandle::find_by_element_id(&app, "WorldsTab::save-settings").count(),
                1
            );
            let save = element(&app, "WorldsTab::save-settings");
            let icon = save
                .query_descendants()
                .match_id("ActionButton::action-glyph")
                .find_first()
                .unwrap();
            let text = button_text(&save);
            no_horizontal_overlap(&icon, &text);
            assert_eq!(icon.size().width, 16.);
            assert!(
                (icon.absolute_position().y + icon.size().height / 2.
                    - text.absolute_position().y
                    - text.size().height / 2.)
                    .abs()
                    < 0.1
            );
            assert_eq!(
                element(&app, "WorldsTab::save-settings").accessible_enabled(),
                Some(true)
            );
            assert_eq!(
                label(&app, "WorldsTab::hardcore"),
                if language == "ru" {
                    "Хардкор (изменено)"
                } else {
                    "Hardcore (modified)"
                }
            );
            let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let observed = calls.clone();
            m.on_edit_flag(move |name, on| observed.borrow_mut().push((name, on)));
            let hardcore = element(&app, "WorldsTab::hardcore");
            click(&app, &hardcore);
            key(&app, " ");
            assert_eq!(
                calls.borrow().len(),
                1,
                "pointer must not acquire key focus"
            );
            // Start the deliberate traversal at the copy button just above the switch.
            click(&app, &copy);
            key(&app, Key::Tab);
            key(&app, " ");
            key(&app, Key::Return);
            assert_eq!(calls.borrow().len(), 3, "deliberate Tab+Space/Return");
            click(&app, &hardcore);
            key(&app, " ");
            assert_eq!(
                calls.borrow().len(),
                4,
                "pointer must clear existing activation focus"
            );
            hardcore.invoke_accessible_default_action();
            assert_eq!(calls.borrow().len(), 5);
            assert!(calls.borrow().iter().all(|(name, _)| name == "hardcore"));
            let difficulty = element(&app, "WorldsTab::difficulty");
            click(&app, &difficulty);
            let surface = bounded(&app, "ThemedComboBox::popup-surface", width, height);
            assert_eq!(surface.size().width, difficulty.size().width);
            assert!(surface.size().height > 128.);
            key(&app, Key::Escape);
            assert!(
                ElementHandle::find_by_element_id(&app, "ThemedComboBox::popup-surface")
                    .next()
                    .is_none()
            );
            key(&app, Key::DownArrow);
            assert_eq!(m.get_difficulty(), "hard");
            key(&app, Key::Return);
            assert!(
                ElementHandle::find_by_element_id(&app, "ThemedComboBox::popup-surface")
                    .next()
                    .is_some()
            );
            ElementHandle::find_by_accessible_label(&app, "easy")
                .next()
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(m.get_difficulty(), "easy");
            app.global::<ServerView>().set_status("running".into());
            hardcore.invoke_accessible_default_action();
            assert_eq!(calls.borrow().len(), 5, "disabled a11y activation");
            for control in [
                "hardcore",
                "allow-commands",
                "difficulty",
                "rule-value",
                "rule-switch",
                "save-settings",
            ] {
                assert_eq!(
                    element(&app, &format!("WorldsTab::{control}")).accessible_enabled(),
                    Some(false),
                    "{control}"
                );
            }
            assert_eq!(
                element(&app, "WorldsTab::discard-settings").accessible_enabled(),
                Some(true)
            );
            // The running-only hint adds a line above Game rules. Bring the
            // final row fully into view with the same outer scroll before
            // checking every caption and gutter again.
            scroll_worlds_down(&app);
            dirty_gutters(&app, width, height, language);
            app.global::<ServerView>().set_status("stopped".into());
            m.set_hardcore_dirty(false);
            m.set_difficulty_dirty(false);
            m.set_settings_dirty(false);
            m.set_gamerules(ModelRc::default());
            m.set_backup_dialog(true);
            app.global::<ServerView>().set_active_tab("backups".into());
            let name = bounded(&app, "BackupsPage::backup-name", width, height);
            let rename = bounded(&app, "BackupsPage::rename-backup", width, height);
            let restore = bounded(&app, "BackupsPage::restore-backup", width, height);
            let delete = bounded(&app, "BackupsPage::delete-backup", width, height);
            assert!(rename.accessible_label().unwrap().contains(&backup));
            assert_eq!(rename.size(), slint::LogicalSize::new(30., 30.));
            let caption = rename
                .query_descendants()
                .match_id("FileAction::caption")
                .find_first()
                .unwrap();
            assert_eq!(caption.size().width, 0., "rename is deliberately icon-only");
            let glyph = rename
                .query_descendants()
                .match_id("FileAction::glyph")
                .find_first()
                .unwrap();
            assert_eq!(glyph.size(), slint::LogicalSize::new(14., 14.));
            assert!(restore.accessible_label().unwrap().contains(&backup));
            assert_eq!(
                restore.accessible_description().as_deref(),
                Some(if language == "ru" {
                    "Восстановить"
                } else {
                    "Restore"
                })
            );
            assert!(restore.size().width <= 32.);
            no_horizontal_overlap(&name, &rename);
            no_horizontal_overlap(&rename, &restore);
            no_horizontal_overlap(&restore, &delete);
            assert!(delete.accessible_label().unwrap().contains(&backup));
            let hint_id = "BackupsPage::delete-hint";
            let hint_text = if language == "ru" {
                "Удалить"
            } else {
                "Delete"
            };
            assert_eq!(delete.accessible_description().as_deref(), Some(hint_text));
            let move_to = |x, y| {
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(x, y),
                    })
            };
            let pos = delete.absolute_position();
            let size = delete.size();
            move_to(pos.x + size.width - 1., pos.y + size.height / 2.);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
            assert!(ElementHandle::find_by_element_id(&app, hint_id)
                .next()
                .is_none());
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(501));
            let hint = bounded(&app, hint_id, width, height);
            let h = hint.absolute_position();
            let viewport = element(&app, "BackupsPage::content");
            let vp = viewport.absolute_position();
            assert_eq!(hint.accessible_label().as_deref(), Some(hint_text));
            assert!(h.x >= vp.x && h.x + hint.size().width <= pos.x + size.width + 0.1);
            assert!(h.y >= vp.y && h.y + hint.size().height <= vp.y + viewport.size().height + 0.1);
            assert!(h.y + hint.size().height <= pos.y - 3.9);
            move_to(1., 1.);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
            assert!(ElementHandle::find_by_element_id(&app, hint_id)
                .next()
                .is_none());
            assert_eq!(delete.size().width, 30.);
            assert_eq!(
                element(&app, "ServerScreen::worlds-tab").accessible_enabled(),
                Some(true)
            );
            m.set_backup_dialog(false);
            app.global::<ServerView>().set_active_tab("worlds".into());
            m.set_mr_query("fixture".into());
            m.set_mr_searching(false);
            m.set_mr_results(ModelRc::new(VecModel::from(vec![DatapackProject {
                project_id: "modrinth:synthetic".into(),
                title: world.clone().into(),
                installable: true,
                ..Default::default()
            }])));
            m.set_gallery(ModelRc::new(VecModel::from(vec![
                slint::Image::from_rgba8(slint::SharedPixelBuffer::new(32, 16)),
            ])));
            m.set_expanded_project("modrinth:synthetic".into());
            m.set_mr_dialog(true);
            let modal = bounded(&app, "DatapackSearchDialog::panel", width, height);
            assert_eq!(modal.size().width, 768.);
            assert!((modal.absolute_position().x - (width - 768.) / 2.).abs() < 0.2);
            let card = bounded(&app, "DatapackSearchDialog::project-row", width, height);
            let close = bounded(&app, "DatapackGallery::close-preview", width, height);
            let image = bounded(&app, "DatapackGallery::preview-image", width, height);
            assert!(close.absolute_position().y > card.absolute_position().y + card.size().height);
            assert!(
                image.absolute_position().y > close.absolute_position().y + close.size().height
            );
            assert_eq!(
                element(&app, "ServerScreen::worlds-tab").accessible_enabled(),
                Some(false)
            );
            m.set_mr_dialog(false);
        }
    }
    m.set_backup_dialog(false);
    app.global::<ServerView>().set_is_proxy(true);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::worlds-tab")
            .next()
            .is_none()
    );
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::backups-tab")
            .next()
            .is_none()
    );
    slint::select_bundled_translation("en").unwrap();
    app.hide().unwrap();
}
