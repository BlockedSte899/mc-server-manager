//! Actual production markup, in-memory Gallery models only: no services,
//! installers, files, native chooser, OS clipboard or native GUI.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    font_view, AppWindow, LaunchModel, PlayersModel, SettingsModel, Typography, WizardModel,
};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize};

slint::slint! {
    export component CaptionMetrics inherits Window {
        in property <string> text;
        in property <float> size: 14;
        in property <int> weight: 400;
        out property <length> advance: sample.preferred-width;
        sample := Text { text: root.text; font-family: "Monocraft"; font-size: root.size * 1px; font-weight: root.weight; }
    }
}
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn child(parent: &ElementHandle, id: &str) -> ElementHandle {
    parent
        .query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("missing child {id}"))
}
fn inside(a: &ElementHandle, b: &ElementHandle) {
    let (p, s, q, t) = (
        a.absolute_position(),
        a.size(),
        b.absolute_position(),
        b.size(),
    );
    assert!(
        s.width > 0.
            && s.height > 0.
            && p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?}: {p:?}/{s:?} outside {:?}: {q:?}/{t:?}",
        a.id(),
        b.id()
    );
}
fn bounded(item: &ElementHandle, w: f32, h: f32) {
    let (p, s) = (item.absolute_position(), item.size());
    assert!(
        s.width > 0.
            && s.height > 0.
            && p.x >= -0.1
            && p.y >= -0.1
            && p.x + s.width <= w + 0.1
            && p.y + s.height <= h + 0.1,
        "{:?} {p:?}/{s:?} outside {w}x{h}",
        item.id()
    );
}
fn before(a: &ElementHandle, b: &ElementHandle) {
    assert!(
        a.absolute_position().x + a.size().width <= b.absolute_position().x + 0.1,
        "{:?} overlaps {:?}",
        a.id(),
        b.id()
    );
}
fn click(app: &AppWindow, item: &ElementHandle) {
    // Same public native pointer sequence as the existing Launch regression.
    // Modal publication intentionally waits for deferred popup-dismissal passes;
    // an immediate a11y action followed by traversal is not an event-loop turn.
    assert_eq!(item.accessible_enabled(), Some(true));
    let (p, s) = (item.absolute_position(), item.size());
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
fn reveal(app: &AppWindow, scroll_id: &str, id: &str) -> ElementHandle {
    let scroll = e(app, scroll_id);
    scroll.scroll(0., 100000.);
    for _ in 0..35 {
        if let Some(item) = ElementHandle::find_by_element_id(app, id).next() {
            let (p, s, q, t) = (
                item.absolute_position(),
                item.size(),
                scroll.absolute_position(),
                scroll.size(),
            );
            if p.y >= q.y && p.y + s.height <= q.y + t.height {
                inside(&item, &scroll);
                return item;
            }
        }
        scroll.scroll(0., -60.);
    }
    panic!("cannot reveal {id} in {scroll_id}");
}

#[test]
fn monocraft_header_java_launch_players_and_truthful_getbukkit_hint_both_sizes_locales() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    for lang in ["en", "ru"] {
        for (w, h) in [(940., 620.), (1280., 820.)] {
            let app = AppWindow::new().unwrap();
            assert!(font_view::apply_startup(&app, "monocraft", "monocraft"));
            gallery::wire_view_only(&app);
            app.window().set_size(LogicalSize::new(w, h));
            app.show().unwrap();
            assert_eq!(app.global::<Typography>().get_ui_family(), "Monocraft");
            let metrics = CaptionMetrics::new().unwrap();
            gallery::show(&app, "servers-empty", lang, false).unwrap();
            let header = e(&app, "ServersScreen::header");
            for id in [
                "brand-logo",
                "brand-name",
                "heading",
                "count",
                "settings",
                "new-server",
            ] {
                inside(&e(&app, &format!("ServersScreen::{id}")), &header);
            }
            bounded(&header, w, h);
            gallery::show(&app, "dashboard-header-long", lang, false).unwrap();
            for id in [
                "name",
                "badge",
                "metadata",
                "status-text",
                "start-stop",
                "restart",
                "kill",
                "delete",
                "navigation",
            ] {
                bounded(&e(&app, &format!("ServerScreen::{id}")), w, h);
            }
            before(
                &e(&app, "ServerScreen::identity"),
                &e(&app, "ServerScreen::start-stop"),
            );
            before(
                &e(&app, "ServerScreen::name"),
                &e(&app, "ServerScreen::badge"),
            );

            gallery::show(&app, "settings-java-long", lang, false).unwrap();
            e(&app, "SettingsScreen::java-disclosure").invoke_accessible_expand_action();
            let list = e(&app, "SettingsScreen::java-results");
            assert_eq!(list.size().height, 180.);
            bounded(&list, w, h);
            inside(&e(&app, "SettingsScreen::java-install"), &list);
            list.scroll(0., -100000.);
            let last = ElementHandle::find_by_element_id(&app, "SettingsScreen::java-install")
                .last()
                .unwrap();
            inside(&last, &list);
            assert!(last
                .accessible_label()
                .unwrap()
                .contains("/synthetic-only/23/"));
            let override_path = reveal(
                &app,
                "SettingsScreen::scroll",
                "SettingsScreen::override-path",
            );
            override_path.set_accessible_value("/synthetic-only/monocraft/java");
            assert_eq!(
                app.global::<SettingsModel>().get_override_path(),
                "/synthetic-only/monocraft/java"
            );

            gallery::show(&app, "launch-compact", lang, false).unwrap();
            let scroll = e(&app, "LaunchTab::scroll");
            bounded(&e(&app, "LaunchTab::save"), w, h);
            for id in ["min-ram", "max-ram", "preset", "command", "view-command"] {
                reveal(&app, "LaunchTab::scroll", &format!("LaunchTab::{id}"));
            }
            let command = app.global::<LaunchModel>().get_command();
            assert!(command.len() > 1000);
            click(
                &app,
                &reveal(&app, "LaunchTab::scroll", "LaunchTab::view-command"),
            );
            let full = e(&app, "ServerScreen::full-command");
            let viewer = e(&app, "ServerScreen::command-scroll");
            assert_eq!(full.accessible_label().unwrap(), command);
            assert!(
                full.size().width <= viewer.size().width + 0.1
                    && full.size().height > viewer.size().height
            );
            click(&app, &e(&app, "ServerScreen::close-command"));
            scroll.scroll(0., -100000.);
            for id in ["rule-action", "rule-day"] {
                let controls = ElementHandle::find_by_element_id(&app, &format!("LaunchTab::{id}"))
                    .collect::<Vec<_>>();
                assert_eq!(controls.len(), 3);
                for control in controls {
                    inside(&control, &scroll);
                    metrics.set_text(control.accessible_value().unwrap());
                    metrics.set_size(14.);
                    assert!(
                        metrics.get_advance() <= control.size().width - 36. + 0.1,
                        "{lang} {id} caption clipped under Monocraft"
                    );
                }
            }

            gallery::show(&app, "launch-java-reference", lang, false).unwrap();
            click(
                &app,
                &reveal(&app, "LaunchTab::scroll", "LaunchTab::rescan-java"),
            );
            let java = e(&app, "ServerScreen::java-results");
            bounded(&java, w, h);
            inside(&e(&app, "ServerScreen::choose-java"), &java);
            bounded(&e(&app, "ServerScreen::close-java"), w, h);
            click(&app, &e(&app, "ServerScreen::close-java"));

            gallery::show(&app, "players-reference", lang, false).unwrap();
            gallery::wire_players_demo(&app);
            let nav = e(&app, "PlayersTab::navigation");
            bounded(&nav, w, h);
            assert!((nav.absolute_position().x + nav.size().width / 2. - w / 2.).abs() < 0.1);
            before(&nav, &e(&app, "PlayersTab::refresh"));
            for (id, page) in [
                ("online", "online"),
                ("ops", "ops"),
                ("whitelist", "whitelist"),
                ("banned", "banned"),
                ("ips", "ips"),
            ] {
                let tab = e(&app, &format!("PlayersTab::{id}-tab"));
                inside(&tab, &nav);
                inside(&child(&tab, "DashboardTab::caption"), &tab);
                tab.invoke_accessible_default_action();
                assert_eq!(app.global::<PlayersModel>().get_active_page(), page);
                bounded(&e(&app, "OnlinePlayerRow::name"), w, h);
                if page != "online" {
                    bounded(&e(&app, "PlayersTab::add"), w, h);
                    bounded(&e(&app, "PlayersTab::from-players"), w, h);
                }
            }

            gallery::show(&app, "wizard", lang, false).unwrap();
            for core in ["spigot", "bukkit"] {
                app.global::<WizardModel>().set_core(core.into());
                let hint = reveal(&app, "WizardScreen::body", "WizardScreen::core-help-text");
                let expected = if lang == "ru" {
                    "Готовый JAR Spigot/CraftBukkit загружается с GetBukkit, а не собирается локально через BuildTools. Доступность зависит от версии."
                } else {
                    "Downloads a prebuilt Spigot/CraftBukkit JAR from GetBukkit, not a local BuildTools build. Availability depends on the version."
                };
                assert_eq!(hint.accessible_label().as_deref(), Some(expected));
                inside(&hint, &e(&app, "WizardScreen::core-help"));
            }
            eprintln!("Monocraft workspace/header/Java/Launch/Players and GetBukkit hint PASS {lang} {w}x{h}");
            app.hide().unwrap();
        }
    }
}
