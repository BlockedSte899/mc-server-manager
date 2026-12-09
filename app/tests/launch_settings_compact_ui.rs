use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, JavaInstallItem, LaunchModel, Nav, ScheduleItem, ServerView, ServersModel,
    SettingsModel,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::slint! {
    export component ScheduleMetrics inherits Window {
        in property <string> value;
        out property <float> advance: sample.preferred-width / 1px;
        sample := Text { text: root.value; font-size: 14px; }
    }
}

fn find(app: &AppWindow, id: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_element_id(app, id).next()
}

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    find(app, id).unwrap_or_else(|| panic!("missing {id}"))
}

fn click(app: &AppWindow, element: &ElementHandle) {
    let p = element.absolute_position();
    let s = element.size();
    let position = LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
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

fn chord(app: &AppWindow, modifier: Key, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: modifier.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: modifier.into(),
    });
}

fn inside(child: &ElementHandle, viewport: &ElementHandle) {
    let p = child.absolute_position();
    let s = child.size();
    let b = viewport.absolute_position();
    let v = viewport.size();
    assert!(
        p.x >= b.x - 0.1
            && p.y >= b.y - 0.1
            && p.x + s.width <= b.x + v.width + 0.1
            && p.y + s.height <= b.y + v.height + 0.1,
        "{:?} {p:?} {s:?} outside {:?} {b:?} {v:?}",
        child.id(),
        viewport.id()
    );
}

fn side_by_side(left: &ElementHandle, right: &ElementHandle) {
    let p = left.absolute_position();
    let q = right.absolute_position();
    assert!(
        p.x + left.size().width + 3. <= q.x,
        "{:?} overlaps {:?}",
        left.id(),
        right.id()
    );
    assert!(
        (p.y - q.y).abs() < 1.,
        "{:?} not aligned to {:?}",
        left.id(),
        right.id()
    );
}

fn counter(register: impl FnOnce(Box<dyn Fn()>)) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0));
    let c = count.clone();
    register(Box::new(move || c.set(c.get() + 1)));
    count
}

fn settings(app: &AppWindow) {
    app.global::<Nav>().set_current_screen("settings".into());
    let m = app.global::<SettingsModel>();
    m.set_show_general(false);
    m.set_show_java(false);
    m.set_show_interface(false);
    m.set_show_notifications(false);
    let saved = counter(|f| m.on_save(f));
    let picked = counter(|f| m.on_pick_directory(f));
    let filtered = counter(|f| m.on_filter(f));
    let sidebar = e(app, "SettingsScreen::sidebar");
    let navigation = [
        "all",
        "general",
        "servers",
        "java",
        "interface",
        "notifications",
        "fonts",
    ];
    for (index, category) in navigation.iter().enumerate() {
        let current = e(app, &format!("SettingsScreen::category-{category}"));
        inside(&current, &sidebar);
        if index > 0 {
            let previous = e(
                app,
                &format!("SettingsScreen::category-{}", navigation[index - 1]),
            );
            assert_eq!(
                current.absolute_position().x,
                previous.absolute_position().x
            );
            assert!(
                current.absolute_position().y
                    >= previous.absolute_position().y + previous.size().height + 4.
            );
        }
    }
    for ids in [
        [
            "SettingsScreen::servers-dir",
            "SettingsScreen::pick-directory",
        ],
        ["SettingsScreen::min-ram", "SettingsScreen::max-ram"],
        ["SettingsScreen::api-key", "SettingsScreen::curseforge-link"],
    ] {
        side_by_side(&e(app, ids[0]), &e(app, ids[1]));
    }
    let search = e(app, "SettingsScreen::search");
    let glyph = e(app, "ThemedLineEdit::leading-glyph");
    let name = |id| {
        search
            .query_descendants()
            .match_id(id)
            .find_first()
            .unwrap()
    };
    let placeholder = name("ThemedLineEdit::placeholder");
    let edit = name("ThemedLineEdit::input");
    inside(&glyph, &search);
    inside(&edit, &search);
    assert_eq!(mid_y(&glyph), mid_y(&search));
    assert!(glyph.absolute_position().x + glyph.size().width < edit.absolute_position().x);
    assert_eq!(
        edit.absolute_position().x,
        placeholder.absolute_position().x
    );
    assert_eq!(
        ElementHandle::find_by_element_id(app, "ThemedLineEdit::leading-glyph").count(),
        1
    );
    click(app, &search);
    key(app, "j");
    assert_eq!(m.get_query(), "j");
    key(app, Key::Tab);
    key(app, " ");
    assert_eq!(
        filtered.get(),
        2,
        "native edit then keyboard category activation"
    );

    let secret = e(app, "SettingsScreen::api-key");
    m.set_saving(true);
    m.set_picking(true);
    secret.set_accessible_value("fixture-not-a-key");
    assert_eq!(m.get_api_key(), "fixture-not-a-key");
    assert!(secret.accessible_value().unwrap_or_default().is_empty());
    assert!(secret
        .query_descendants()
        .match_id("Field::input")
        .find_first()
        .unwrap()
        .accessible_value()
        .unwrap_or_default()
        .is_empty());
    assert!(find(app, "AppWindow::probe-settings-api-key").is_none());
    if let Some(presets) = secret
        .query_descendants()
        .match_id("ThemedRamEdit::presets")
        .find_first()
    {
        assert!(
            presets.accessible_value().unwrap_or_default().is_empty(),
            "a hidden RAM preset must never copy a password field's text"
        );
    }
    e(app, "SettingsScreen::pick-directory").invoke_accessible_default_action();
    let save = e(app, "SettingsScreen::save");
    save.invoke_accessible_default_action();
    assert_eq!((saved.get(), picked.get()), (0, 0));
    m.set_saving(false);
    m.set_picking(false);
    click(app, &save);
    click(app, &e(app, "SettingsScreen::pick-directory"));
    assert_eq!((saved.get(), picked.get()), (1, 1));
}

fn launch(app: &AppWindow) {
    app.global::<Nav>().set_current_screen("server".into());
    let server = app.global::<ServerView>();
    server.set_active_tab("launch".into());
    server.set_status("stopped".into());
    let m = app.global::<LaunchModel>();
    m.set_ready(true);
    m.set_schedule(ModelRc::new(VecModel::from(vec![
        ScheduleItem {
            day: "mon".into(),
            hour: "19".into(),
            minute: "30".into(),
            action: "stop".into(),
        },
        ScheduleItem {
            day: "sun".into(),
            hour: "12".into(),
            minute: "00".into(),
            action: "start".into(),
        },
    ])));
    let full = format!(
        "/fixture/java -Xms1024M -Dfixture={} -jar server.jar nogui",
        "long-word".repeat(350)
    );
    m.set_command(full.clone().into());
    let save_count = counter(|f| m.on_save(f));
    let add_count = counter(|f| m.on_add_rule(f));
    let version_count = counter(|f| m.on_open_versions(f));
    let body = e(app, "LaunchTab::scroll");
    let min = e(app, "LaunchTab::min-ram");
    let max = e(app, "LaunchTab::max-ram");
    inside(&min, &body);
    inside(&max, &body);
    side_by_side(&min, &max);
    m.set_min_ram("1792".into());
    m.set_max_ram("5632".into());
    assert_eq!(min.accessible_value().as_deref(), Some("1792"));
    let ram = min
        .query_descendants()
        .match_id("LaunchField::input")
        .find_first()
        .unwrap();
    let presets = ram
        .query_descendants()
        .match_id("ThemedRamEdit::presets")
        .find_first()
        .unwrap();
    inside(&presets, &min);
    assert_eq!(presets.size().width, 34.);
    click(app, &presets);
    key(app, Key::Home);
    key(app, Key::DownArrow);
    key(app, Key::Return);
    assert_eq!(m.get_min_ram(), "1024");
    assert_eq!(
        m.get_max_ram(),
        "5632",
        "choosing min must not normalize max"
    );
    let native = ram
        .query_descendants()
        .match_id("ThemedLineEdit::input")
        .find_first()
        .unwrap();
    click(app, &native);
    chord(app, Key::Control, "a");
    key(app, "2304");
    assert_eq!(
        m.get_min_ram(),
        "2304",
        "arbitrary MB remains editable after a preset"
    );
    let section = body
        .query_descendants()
        .match_type_name("LaunchSection")
        .find_first()
        .unwrap();
    let save = e(app, "LaunchTab::save");
    assert!(
        (save.absolute_position().x + save.size().width
            - section.absolute_position().x
            - section.size().width)
            .abs()
            < 1.,
        "Save must align with the content card edge, not the scrollbar gutter"
    );
    let preview = e(app, "LaunchTab::command");
    let view = e(app, "LaunchTab::view-command");
    side_by_side(&preview, &view);
    assert_eq!(preview.size().height, 34.);
    assert_eq!(preview.accessible_read_only(), Some(true));
    assert_eq!(preview.accessible_value().unwrap(), full);
    preview.set_accessible_value("invalid replacement");
    assert_eq!(preview.accessible_value().unwrap(), full);
    click(app, &view);
    let scroll = e(app, "ServerScreen::command-scroll");
    let text = e(app, "ServerScreen::full-command");
    assert_eq!(text.accessible_label().unwrap(), full);
    assert!(text.size().height > scroll.size().height && text.size().width <= scroll.size().width);
    scroll.scroll(0., -10000.);
    assert!(
        text.absolute_position().y + text.size().height
            <= scroll.absolute_position().y + scroll.size().height + 0.1
    );
    key(app, Key::Escape);
    assert!(find(app, "ServerScreen::command-scroll").is_none());
    key(app, Key::Return);
    assert!(
        find(app, "ServerScreen::command-scroll").is_some(),
        "closing restores opener keyboard focus"
    );
    e(app, "ServerScreen::close-command").invoke_accessible_default_action();

    click(app, &e(app, "LaunchTab::save"));
    body.scroll(0., -10000.);
    let add = e(app, "LaunchTab::add-rule");
    let actions: Vec<_> =
        ElementHandle::find_by_element_id(app, "LaunchTab::rule-action").collect();
    let days: Vec<_> = ElementHandle::find_by_element_id(app, "LaunchTab::rule-day").collect();
    let rule_hour = e(app, "LaunchTab::rule-hour");
    let rule_minute = e(app, "LaunchTab::rule-minute");
    let remove = e(app, "LaunchTab::remove-rule");
    for item in [&add, &rule_hour, &rule_minute, &remove] {
        inside(item, &body);
    }
    assert_eq!((actions.len(), days.len()), (2, 2));
    let metrics = ScheduleMetrics::new().unwrap();
    for (action, day) in actions.iter().zip(&days) {
        inside(action, &body);
        inside(day, &body);
        side_by_side(action, day);
        // ThemedComboBox: x=10, caption width=control−36, arrow x=control−24.
        // Guard the larger caption budget and common columns in EN and RU.
        assert_eq!(action.size().width - 36., 104.);
        assert_eq!(day.size().width - 36., 124.);
        for combo in [action, day] {
            let value = combo.accessible_value().unwrap();
            metrics.set_value(value.clone());
            let advance = metrics.get_advance();
            assert!(
                advance <= combo.size().width - 36.,
                "{value}: {advance} exceeds caption budget"
            );
            assert!(
                combo.size().width - 24. - 10. - advance >= 12.,
                "{value} crowds the arrow"
            );
        }
        assert_eq!(
            action.absolute_position().x,
            actions[0].absolute_position().x
        );
        assert_eq!(day.absolute_position().x, days[0].absolute_position().x);
    }
    side_by_side(&days[0], &rule_hour);
    side_by_side(&rule_hour, &rule_minute);
    side_by_side(&rule_minute, &remove);
    assert_eq!(rule_hour.size().width, 52.);
    click(app, &add);
    assert_eq!(add_count.get(), 1);
    let schedule_save = e(app, "LaunchTab::save-schedule");
    schedule_save.invoke_accessible_default_action();
    assert_eq!(
        save_count.get(),
        2,
        "both controls share the same whole-draft Save"
    );
    m.set_saving(true);
    schedule_save.invoke_accessible_default_action();
    assert_eq!(save_count.get(), 2);
    m.set_saving(false);
    let version = e(app, "LaunchTab::change-version");
    let title = e(app, "LaunchTab::version-caption");
    assert!(find(app, "LaunchTab::version-value").is_none());
    assert_eq!(mid_y(&title), mid_y(&version));
    let x = version.absolute_position().x;
    m.set_current_loader("0.16.10".into());
    let value = e(app, "LaunchTab::version-value");
    assert_eq!(value.accessible_label().unwrap(), "0.16.10");
    assert_eq!(mid_y(&title), mid_y(&value));
    m.set_current_version("long-version-string".repeat(60).into());
    assert_eq!(version.absolute_position().x, x);
    assert_eq!(mid_y(&value), mid_y(&version));
    side_by_side(&title, &value);
    side_by_side(&value, &version);
    server.set_status("running".into());
    version.invoke_accessible_default_action();
    assert_eq!(version_count.get(), 0);
    server.set_status("stopped".into());
    version.invoke_accessible_default_action();
    assert_eq!(version_count.get(), 1);
}

#[test]
fn compact_forms_fit_and_keep_native_and_accessible_actions() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    for lang in ["en", "ru"] {
        for (w, h) in [(940., 620.), (1280., 820.)] {
            let app = AppWindow::new().unwrap();
            slint::select_bundled_translation(lang).unwrap();
            app.show().unwrap();
            app.window().set_size(LogicalSize::new(w, h));
            settings(&app);
            launch(&app);
            app.hide().unwrap();
        }
    }
    full_command_is_modal_to_dashboard_and_retires_on_context_change();
    full_command_dismisses_open_launch_dropdowns_before_first_input();
    java_picking_blocks_and_retires_command_viewer_without_restoring_focus();
    settings_exit_controls_and_java_detection_are_modal_at_both_sizes();
}

fn mid_y(e: &ElementHandle) -> f32 {
    e.absolute_position().y + e.size().height / 2.
}

fn popups(e: &ElementHandle) -> usize {
    e.query_descendants()
        .match_id("ThemedComboBox::popup-surface")
        .find_all()
        .len()
}

fn settings_exit_controls_and_java_detection_are_modal_at_both_sizes() {
    for (lang, w, h) in [("en", 1280., 820.), ("ru", 940., 620.)] {
        let app = AppWindow::new().unwrap();
        slint::select_bundled_translation(lang).unwrap();
        app.show().unwrap();
        app.window().set_size(LogicalSize::new(w, h));
        settings_exit(&app);
        java_detect(&app);
        app.hide().unwrap();
    }
}

fn installs() -> ModelRc<JavaInstallItem> {
    ModelRc::new(VecModel::from(
        (0..16)
            .map(|i| JavaInstallItem {
                major: 21,
                path: format!("/fixture/{i}/bin/java").into(),
                vendor: "Fixture vendor".into(),
                source: "Fixture source".into(),
            })
            .collect::<Vec<_>>(),
    ))
}

fn settings_exit(app: &AppWindow) {
    app.global::<Nav>().set_current_screen("settings".into());
    let m = app.global::<SettingsModel>();
    m.set_dirty(true);
    m.set_java_installs(installs());
    m.set_show_general(false);
    m.set_show_servers(false);
    m.set_show_interface(false);
    m.set_show_notifications(false);
    let disclosure = e(app, "SettingsScreen::java-disclosure");
    assert!(disclosure.accessible_label().unwrap().contains("16"));
    e(app, "SettingsScreen::java-install");
    let scans = counter(|f| m.on_rescan(f));
    click(app, &e(app, "SettingsScreen::rescan"));
    assert_eq!(scans.get(), 1);
    disclosure.invoke_accessible_expand_action();
    e(app, "SettingsScreen::java-install");
    assert_eq!(
        disclosure.accessible_expanded(),
        None,
        "runtime group is fixed open, not collapsible"
    );
    e(app, "SettingsScreen::override-path").set_accessible_value("/fixture/manual");
    assert_eq!(m.get_override_path(), "/fixture/manual");

    m.set_show_java(false);
    m.set_show_interface(true);
    let tiles: Vec<_> = [
        "kanagawa",
        "dark",
        "zinc",
        "catppuccin",
        "gruvbox",
        "tokyonight",
        "nord",
        "custom",
    ]
    .map(|id| e(app, &format!("SettingsScreen::theme-{id}")))
    .into();
    let scroll = e(app, "SettingsScreen::scroll");
    for (index, tile) in tiles.iter().enumerate() {
        inside(tile, &scroll);
        assert_eq!(tile.size(), tiles[0].size());
        assert_eq!(
            tile.absolute_position().x,
            tiles[index % 4].absolute_position().x
        );
        assert_eq!(mid_y(tile), mid_y(&tiles[index / 4 * 4]));
        assert_eq!(tile.accessible_checked(), Some(index == 0));
    }
    let weak = app.as_weak();
    m.on_select_theme(move |value| weak.unwrap().global::<SettingsModel>().set_theme(value));
    tiles[1].invoke_accessible_default_action();
    assert_eq!(tiles[1].accessible_checked(), Some(true));
    assert_eq!(tiles[0].accessible_checked(), Some(false));

    let weak = app.as_weak();
    m.on_back(move || {
        let app = weak.unwrap();
        let m = app.global::<SettingsModel>();
        m.set_exit_open(true);
        m.set_exit_request(m.get_exit_request().wrapping_add(1));
    });
    let actions = Rc::new(RefCell::new(Vec::new()));
    let close = |action| {
        let weak = app.as_weak();
        let actions = actions.clone();
        move || {
            actions.borrow_mut().push(action);
            weak.unwrap().global::<SettingsModel>().set_exit_open(false);
        }
    };
    m.on_stay(close("stay"));
    m.on_discard_and_leave(close("discard"));
    m.on_save_and_leave(close("save"));
    let combo = e(app, "SettingsScreen::ui-scale");
    let back = e(app, "SettingsScreen::back");
    combo.invoke_accessible_expand_action();
    assert_eq!(popups(&combo), 1);
    back.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    assert_eq!(popups(&combo), 0);
    click(app, &e(app, "SettingsScreen::stay")); // First click, without dismissing anything else.
    assert!(find(app, "SettingsScreen::exit-overlay").is_none());
    key(app, Key::Return); // Back regained focus.
    e(app, "SettingsScreen::exit-overlay");
    key(app, Key::Return); // Default is Stay.
    assert!(find(app, "SettingsScreen::exit-overlay").is_none());

    let tray = e(app, "SettingsScreen::tray-enabled");
    m.set_show_servers(true);
    let field = e(app, "SettingsScreen::min-ram");
    let search = e(app, "SettingsScreen::search");
    let filter_calls = counter(|f| m.on_filter(f));
    let save_calls = counter(|f| m.on_save(f));
    scroll.scroll(0., -32.);
    let before = field.absolute_position();
    back.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    let overlay = e(app, "SettingsScreen::exit-overlay");
    for item in [&back, &tray, &combo, &field, &search] {
        assert_eq!(item.accessible_enabled(), Some(false));
        item.invoke_accessible_default_action();
    }
    search.set_accessible_value("blocked query");
    field.set_accessible_value("blocked field");
    click(app, &search);
    key(app, "ab");
    chord(app, Key::Control, "s");
    overlay.scroll(0., -100.);
    assert_eq!(field.absolute_position(), before);
    assert_eq!(
        (m.get_query().as_str(), m.get_min_ram().as_str()),
        ("", "2048")
    );
    assert_eq!((filter_calls.get(), save_calls.get()), (0, 0));
    key(app, Key::Escape);
    assert!(find(app, "SettingsScreen::exit-overlay").is_none());
    assert_eq!(field.absolute_position(), before);
    key(app, Key::Return);
    e(app, "SettingsScreen::discard-and-leave").invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    key(app, Key::Return);
    click(app, &e(app, "SettingsScreen::save-and-leave"));
    assert_eq!(
        *actions.borrow(),
        ["stay", "stay", "stay", "discard", "save"]
    );
}

fn java_detect(app: &AppWindow) {
    app.global::<Nav>().set_current_screen("server".into());
    let view = app.global::<ServerView>();
    view.set_active_tab("launch".into());
    view.set_status("stopped".into());
    let m = app.global::<LaunchModel>();
    m.set_ready(true);
    m.set_command("fixture".into());
    let scans = counter(|f| m.on_rescan_java(f));
    let selections = Rc::new(RefCell::new(Vec::new()));
    let values = selections.clone();
    m.on_choose_detected_java(move |value, _| {
        values.borrow_mut().push(value);
        true
    });
    let opener = e(app, "LaunchTab::rescan-java");
    let combo = e(app, "LaunchTab::preset");
    let min = e(app, "LaunchTab::min-ram");
    let body = e(app, "LaunchTab::scroll");
    let before = min.absolute_position();
    combo.invoke_accessible_expand_action();
    assert_eq!(popups(&combo), 1);
    opener.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    let overlay = e(app, "ServerScreen::java-overlay");
    assert_eq!(popups(&combo), 0);
    assert_eq!(scans.get(), 0);
    assert!(find(app, "ServerScreen::command-overlay").is_none());
    for id in [
        "ServerScreen::back",
        "ServerScreen::logs-tab",
        "LaunchTab::view-command",
        "LaunchTab::pick-java",
    ] {
        let item = e(app, id);
        assert_eq!(item.accessible_enabled(), Some(false));
        item.invoke_accessible_default_action();
    }
    min.set_accessible_value("blocked");
    assert_eq!(m.get_min_ram(), "2048");
    body.scroll(0., -100.);
    assert_eq!(min.absolute_position(), before);
    click(app, &e(app, "ServerScreen::discover-java"));
    assert_eq!(scans.get(), 1);
    m.set_scanning(true);
    m.set_java_scanned(true);
    m.set_java_installs(installs());
    m.set_java_choice("manual".into());
    m.set_java_path("/fixture/0/bin/java".into());
    // Let the modal hand off any old focus before it publishes the new rows.
    slint::platform::update_timers_and_animations();
    assert_eq!(
        e(app, "ServerScreen::choose-java").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        e(app, "ServerScreen::discover-java").accessible_enabled(),
        Some(false)
    );
    let results = e(app, "ServerScreen::java-results");
    inside(&results, &overlay);
    results.scroll(0., -10000.);
    let last = ElementHandle::find_by_element_id(app, "ServerScreen::choose-java")
        .last()
        .unwrap();
    inside(&last, &results);
    click(app, &last);
    assert_eq!(selections.borrow()[0], "/fixture/15/bin/java");
    assert!(find(app, "ServerScreen::java-overlay").is_none());
    key(app, Key::Return);
    e(app, "ServerScreen::java-overlay");
    key(app, Key::Escape);
    assert!(find(app, "ServerScreen::java-overlay").is_none());
    assert_eq!(selections.borrow().len(), 1);
    key(app, Key::Return);
    e(app, "ServerScreen::java-overlay");
    m.set_java_pick_sequence(1);
    assert!(find(app, "ServerScreen::java-overlay").is_none());
    key(app, Key::Return);
    assert!(find(app, "ServerScreen::java-overlay").is_none());
    opener.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    e(app, "ServerScreen::java-overlay");
    m.set_session_sequence(1);
    assert!(find(app, "ServerScreen::java-overlay").is_none());
}

fn full_command_is_modal_to_dashboard_and_retires_on_context_change() {
    for (lang, w, h) in [("ru", 940., 620.), ("en", 1280., 820.)] {
        let app = AppWindow::new().unwrap();
        slint::select_bundled_translation(lang).unwrap();
        app.show().unwrap();
        app.window().set_size(LogicalSize::new(w, h));
        let nav = app.global::<Nav>();
        let server = app.global::<ServerView>();
        let launch = app.global::<LaunchModel>();
        nav.set_current_screen("server".into());
        server.set_active_tab("launch".into());
        server.set_status("stopped".into());
        server.set_server_id("fixture-server".into());
        launch.set_server_id("fixture-server".into());
        launch.set_ready(true);
        let command = format!(
            "/synthetic/java -Dfixture={} -jar server.jar nogui",
            "Long".repeat(1000)
        );
        launch.set_command(command.clone().into());
        let start_count = counter(|f| {
            app.global::<ServersModel>().on_start(move |id| {
                assert_eq!(id, "fixture-server");
                f();
            })
        });
        let back_count = counter(|f| server.on_back(f));
        let tab_count = counter(|f| {
            server.on_select_tab(move |id| {
                assert_eq!(id, "logs");
                f();
            })
        });
        let saves = Rc::new(Cell::new(0));
        let saved_min = Rc::new(RefCell::new(slint::SharedString::new()));
        let weak = app.as_weak();
        let (count, value) = (saves.clone(), saved_min.clone());
        launch.on_save(move || {
            let app = weak.unwrap();
            *value.borrow_mut() = app.global::<LaunchModel>().get_min_ram();
            count.set(count.get() + 1);
        });
        let edit_count = counter(|f| launch.on_edited(f));

        let background = [
            e(&app, "ServerScreen::start-stop"),
            e(&app, "ServerScreen::back"),
            e(&app, "ServerScreen::logs-tab"),
            e(&app, "LaunchTab::save"),
        ];
        let body = e(&app, "LaunchTab::scroll");
        let min = e(&app, "LaunchTab::min-ram");
        let min_input = min
            .query_descendants()
            .match_id("LaunchField::input")
            .find_first()
            .unwrap();
        let preset = e(&app, "LaunchTab::preset");
        min.set_accessible_value("768");
        assert_eq!(edit_count.get(), 1);
        let top = min.absolute_position().y;
        body.scroll(0., -22.);
        let scrolled = min.absolute_position().y;
        assert!(
            scrolled < top,
            "fixture must begin at a nonzero form offset"
        );
        let opener = e(&app, "LaunchTab::view-command");
        click(&app, &opener);

        const OVERLAY: &str = "ServerScreen::command-overlay";
        let overlay = e(&app, OVERLAY);
        for el in &background {
            inside(el, &overlay);
            assert_eq!(el.accessible_enabled(), Some(false));
            click(&app, el);
            el.invoke_accessible_default_action();
        }
        assert_eq!(overlay.absolute_position(), LogicalPosition::new(0., 0.));
        assert_eq!(overlay.size(), LogicalSize::new(w, h));
        assert_eq!(
            (
                start_count.get(),
                back_count.get(),
                tab_count.get(),
                saves.get()
            ),
            (0, 0, 0, 0)
        );
        for el in [&min, &min_input] {
            assert_eq!(el.accessible_enabled(), Some(false));
            click(&app, el);
            el.set_accessible_value("8192");
        }
        assert_eq!(preset.accessible_enabled(), Some(false));
        preset.invoke_accessible_expand_action();
        key(&app, "1");
        chord(&app, Key::Control, "s");
        assert_eq!(launch.get_min_ram(), "768");
        assert_eq!((edit_count.get(), saves.get()), (1, 0));

        let p = body.absolute_position();
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(p.x + body.size().width - 5., p.y + 40.),
            delta_x: 0.,
            delta_y: -120.,
        });
        assert_eq!(min.absolute_position().y, scrolled);

        let scroll = e(&app, "ServerScreen::command-scroll");
        let text = e(&app, "ServerScreen::full-command");
        assert_eq!(text.accessible_label().unwrap(), command);
        let y = || text.absolute_position().y;
        let top = y();
        key(&app, Key::Tab);
        chord(&app, Key::Shift, Key::Tab);
        key(&app, Key::PageDown);
        assert!(y() < top);
        let page = y();
        key(&app, Key::PageUp);
        assert_eq!(y(), top);
        key(&app, Key::End);
        assert!(y() < page);
        let end = y() + text.size().height;
        assert!(
            end > scroll.absolute_position().y
                && end <= scroll.absolute_position().y + scroll.size().height + 0.1
        );
        key(&app, Key::Home);
        assert_eq!(y(), top);
        key(&app, Key::Escape);
        assert!(find(&app, OVERLAY).is_none());
        assert_eq!(min.absolute_position().y, scrolled);
        key(&app, Key::Return);
        assert!(
            find(&app, OVERLAY).is_some(),
            "Escape restores the opener after blocked actions"
        );
        key(&app, Key::Tab);
        chord(&app, Key::Shift, Key::Tab);
        key(&app, Key::Return);
        assert!(
            find(&app, OVERLAY).is_none(),
            "Tab in either direction stays on Close"
        );
        assert_eq!(min.absolute_position().y, scrolled);

        for el in &background {
            assert_eq!(el.accessible_enabled(), Some(true));
            click(&app, el);
            el.invoke_accessible_default_action();
        }
        assert_eq!(
            (
                start_count.get(),
                back_count.get(),
                tab_count.get(),
                saves.get()
            ),
            (2, 2, 2, 2)
        );
        assert_eq!(saved_min.borrow().as_str(), "768");
        assert_eq!(launch.get_command(), command);

        let open = || {
            e(&app, "LaunchTab::view-command").invoke_accessible_default_action();
            slint::platform::update_timers_and_animations();
            assert!(find(&app, OVERLAY).is_some());
        };
        let assert_closed = || {
            // Tick as on an input frame so pending changed handlers are run.
            key(&app, Key::Shift);
            assert!(find(&app, OVERLAY).is_none());
        };
        open();
        launch.set_ready(false);
        assert_closed();
        launch.set_ready(true);
        assert_closed();
        open();
        launch.set_version_open(true);
        assert_closed();
        assert!(find(&app, "LaunchTab::version-scroll").is_some());
        launch.set_version_open(false);
        assert_closed();
        open();
        server.set_active_tab("logs".into());
        assert_closed();
        server.set_active_tab("launch".into());
        assert_closed();
        open();
        server.set_server_id("other-fixture-server".into());
        assert_closed();
        server.set_server_id("fixture-server".into());
        assert_closed();
        open();
        launch.set_server_id("other-draft".into());
        assert_closed();
        launch.set_server_id("fixture-server".into());
        assert_closed();
        open();
        nav.set_current_screen("servers".into());
        assert_closed();
        nav.set_current_screen("server".into());
        assert_closed();
        open();
        e(&app, "ServerScreen::close-command").invoke_accessible_default_action();
        assert_closed();
        app.hide().unwrap();
    }
}

const COMMAND_OVERLAY: &str = "ServerScreen::command-overlay";

fn command_fixture(w: f32, h: f32) -> AppWindow {
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.window().set_size(LogicalSize::new(w, h));
    app.global::<Nav>().set_current_screen("server".into());
    let server = app.global::<ServerView>();
    server.set_active_tab("launch".into());
    server.set_status("stopped".into());
    server.set_server_id("fixture-server".into());
    let launch = app.global::<LaunchModel>();
    launch.set_server_id("fixture-server".into());
    launch.set_ready(true);
    launch.set_command("/synthetic/java -jar server.jar nogui".into());
    app
}

fn full_command_dismisses_open_launch_dropdowns_before_first_input() {
    let app = command_fixture(940., 620.);
    let launch = app.global::<LaunchModel>();
    launch.set_preset("aikar".into());
    launch.set_schedule(ModelRc::new(VecModel::from(vec![
        ScheduleItem {
            day: "mon".into(),
            hour: "19".into(),
            minute: "30".into(),
            action: "stop".into(),
        },
        ScheduleItem {
            day: "sun".into(),
            hour: "12".into(),
            minute: "00".into(),
            action: "start".into(),
        },
    ])));
    let edits = counter(|f| launch.on_edited(f));
    let updates = counter(|f| launch.on_update_rule(move |_, _, _| f()));
    let body = e(&app, "LaunchTab::scroll");
    let marker = e(&app, "LaunchTab::min-ram");
    // Keep the opener we located before opening any PopupWindow. A fresh
    // pointer hit test would just dismiss a popup rather than exercise Default_.
    let opener = e(&app, "LaunchTab::view-command");
    let preset = e(&app, "LaunchTab::preset");
    let popup_count = |combo: &ElementHandle| {
        // search_api visits attached popup item trees from active_popups(),
        // not the inert PopupWindow declaration in the parent component.
        combo
            .query_descendants()
            .match_id("ThemedComboBox::popup-surface")
            .find_all()
            .len()
    };
    let exercise = |combos: &[&ElementHandle], pointer_close| {
        let before = marker.absolute_position();
        let values: Vec<_> = combos
            .iter()
            .map(|combo| combo.accessible_value())
            .collect();
        for combo in combos {
            assert_eq!(popup_count(combo), 0);
            combo.invoke_accessible_expand_action();
            assert_eq!(popup_count(combo), 1, "Expand opened a real popup");
        }
        for combo in combos {
            assert_eq!(popup_count(combo), 1, "each dropdown remained open");
        }

        opener.invoke_accessible_default_action();
        // Slint's update pass (no pointer/key input to consume a stale popup).
        slint::platform::update_timers_and_animations();
        e(&app, COMMAND_OVERLAY);
        assert_eq!(marker.absolute_position(), before);
        for combo in combos {
            assert_eq!(
                popup_count(combo),
                0,
                "popup gone before first viewer input"
            );
            assert_eq!(combo.accessible_enabled(), Some(false));
            combo.invoke_accessible_expand_action();
            assert_eq!(popup_count(combo), 0, "background cannot expand");
        }
        if pointer_close {
            click(&app, &e(&app, "ServerScreen::close-command"));
        } else {
            key(&app, Key::Escape);
        }
        assert!(find(&app, COMMAND_OVERLAY).is_none(), "first Close/Escape");
        assert_eq!(marker.absolute_position(), before);
        key(&app, Key::Return);
        e(&app, COMMAND_OVERLAY);
        key(&app, Key::Escape);
        assert!(find(&app, COMMAND_OVERLAY).is_none());
        assert_eq!(marker.absolute_position(), before);
        for (combo, value) in combos.iter().zip(values) {
            assert_eq!(combo.accessible_enabled(), Some(true));
            assert_eq!(combo.accessible_value(), value);
        }
    };

    body.scroll(0., -22.);
    exercise(&[&preset], true);
    // At the normal size, both the opener and the lower schedule row are
    // visible together so keyboard focus restoration can be exercised.
    app.window().set_size(LogicalSize::new(1280., 820.));
    body.scroll(0., -10000.);
    inside(&opener, &body);
    let action = ElementHandle::find_by_element_id(&app, "LaunchTab::rule-action")
        .nth(1)
        .expect("second action");
    let day = ElementHandle::find_by_element_id(&app, "LaunchTab::rule-day")
        .nth(1)
        .expect("second day");
    exercise(&[&action, &day], false);
    assert_eq!(launch.get_preset(), "aikar");
    assert_eq!((edits.get(), updates.get()), (0, 0));
    app.hide().unwrap();
}

fn java_picking_blocks_and_retires_command_viewer_without_restoring_focus() {
    let app = command_fixture(940., 620.);
    let launch = app.global::<LaunchModel>();
    let picker_calls = counter(|f| launch.on_pick_java(f));
    let save_calls = counter(|f| launch.on_save(f));
    let opener = e(&app, "LaunchTab::view-command");
    let pick_java = e(&app, "LaunchTab::pick-java");
    let save = e(&app, "LaunchTab::save");
    let dashboard_back = e(&app, "ServerScreen::back");
    // Synthesize the controller's durable admission plus its in-flight flag,
    // without calling the native picker or relying on a bool change handler.
    let admit_pick = || {
        launch.set_java_pick_sequence(launch.get_java_pick_sequence().wrapping_add(1));
        launch.set_picking(true);
    };
    let assert_blocked = || {
        assert_eq!(opener.accessible_enabled(), Some(false));
        assert_eq!(pick_java.accessible_enabled(), Some(false));
        assert_eq!(save.accessible_enabled(), Some(true));
        assert_eq!(dashboard_back.accessible_enabled(), Some(true));
        opener.invoke_accessible_default_action();
        click(&app, &opener);
        pick_java.invoke_accessible_default_action();
        assert!(find(&app, COMMAND_OVERLAY).is_none());
    };

    // The raw bool alone is enough to gate the opener while in flight.
    launch.set_picking(true);
    assert_blocked();
    launch.set_picking(false);
    slint::platform::update_timers_and_animations();
    assert!(find(&app, COMMAND_OVERLAY).is_none());
    assert_eq!(opener.accessible_enabled(), Some(true));
    click(&app, &opener);
    e(&app, COMMAND_OVERLAY);

    // Fast completion: no tick, input, or tree query between the writes.
    admit_pick();
    launch.set_picking(false);
    slint::platform::update_timers_and_animations();
    assert!(
        find(&app, COMMAND_OVERLAY).is_none(),
        "a pick admitted and completed before the tick retires the viewer"
    );
    // No explicit Close; Enter must not find the opener focused.
    key(&app, Key::Return);
    assert!(
        find(&app, COMMAND_OVERLAY).is_none(),
        "no focus restoration"
    );

    opener.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    e(&app, COMMAND_OVERLAY);
    admit_pick();
    assert_blocked();
    // Incoming fixture focus is an ordinary field, not a real system dialog.
    let incoming = e(&app, "LaunchTab::min-ram");
    click(&app, &incoming);
    key(&app, Key::End);
    let original = launch.get_min_ram();
    key(&app, "1");
    assert_eq!(launch.get_min_ram(), format!("{original}1"));
    launch.set_picking(false);
    key(&app, "2");
    assert_eq!(launch.get_min_ram(), format!("{original}12"));
    assert!(find(&app, COMMAND_OVERLAY).is_none());
    assert_eq!(opener.accessible_enabled(), Some(true));
    assert_eq!(pick_java.accessible_enabled(), Some(true));
    assert_eq!((picker_calls.get(), save_calls.get()), (0, 0));
    opener.invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    e(&app, COMMAND_OVERLAY);
    key(&app, Key::Escape);
    assert!(find(&app, COMMAND_OVERLAY).is_none());
    app.hide().unwrap();
}
