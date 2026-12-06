//! Display-free 5d public presentation contract. Production callbacks run in
//! the unified lib test, rather than initializing a second event loop there.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, ConfigModel, Nav, OnlinePlayer, PlayersModel, QuickProperty, ServerView,
    VelocityBackend, VelocityModel,
};
use slint::{ComponentHandle, ModelRc, VecModel};
slint::slint! {export component Metrics inherits Window{in property<string> value;in property<length> size:14px;out property<float> text-width:sample.preferred-width/1px;sample:=Text{text:root.value;font-size:root.size;}}}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn bounded(app: &AppWindow, id: &str, w: f32, h: f32) {
    let e = element(app, id);
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= 0. && p.x + s.width <= w + 0.1,
        "{id}: x={} width={}",
        p.x,
        s.width
    );
    assert!(
        p.y >= 0. && p.y + s.height <= h + 0.1,
        "{id}: y={} height={}",
        p.y,
        s.height
    );
    assert!(s.width > 0. && s.height > 0.);
}
fn tab_row(app: &AppWindow, metrics: &Metrics, tabs: &[&str], w: f32, h: f32) -> (f32, f32) {
    let mut previous: Option<ElementHandle> = None;
    for tab in tabs {
        let id = format!("ServerScreen::{tab}-tab");
        bounded(app, &id, w, h);
        let e = element(app, &id);
        metrics.set_size(13.);
        metrics.set_value(e.accessible_description().unwrap());
        let caption = e
            .query_descendants()
            .match_id("DashboardTab::caption")
            .find_first()
            .unwrap();
        let glyph = e
            .query_descendants()
            .match_id("DashboardTab::glyph")
            .find_first()
            .unwrap();
        assert!(
            caption.size().width + 0.1 >= metrics.get_text_width(),
            "tab {tab}: actual text width {} exceeds inner width {}",
            metrics.get_text_width(),
            caption.size().width
        );
        assert!(
            glyph.absolute_position().x + glyph.size().width + 6.
                <= caption.absolute_position().x + 0.1
        );
        if let Some(p) = &previous {
            assert!((p.absolute_position().y - e.absolute_position().y).abs() < 0.1);
            assert!(
                p.absolute_position().x + p.size().width <= e.absolute_position().x + 0.1,
                "tabs may not overlap"
            );
        }
        previous = Some(e);
    }
    let e = previous.unwrap();
    (
        e.absolute_position().y,
        e.absolute_position().y + e.size().height,
    )
}
#[test]
fn stage5d_ru_en_tabs_editors_probes_and_secret_mask() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    let view = app.global::<ServerView>();
    view.set_server_id("fixture".into());
    view.set_name("Fixture".into());
    view.set_mods_available(true);
    let c = app.global::<ConfigModel>();
    c.set_ready(true);
    c.set_server_id("fixture".into());
    c.set_quick(ModelRc::new(VecModel::from(
        [
            ("server-port", "25565", false),
            ("max-players", "20", false),
            ("online-mode", "true", true),
            ("white-list", "true", true),
        ]
        .into_iter()
        .map(|(key, value, boolean)| QuickProperty {
            key: key.into(),
            value: value.into(),
            boolean,
            editable: true,
        })
        .collect::<Vec<_>>(),
    )));
    let v = app.global::<VelocityModel>();
    v.set_ready(true);
    v.set_server_id("fixture".into());
    v.set_secret("harmless-fixture-only".into());
    v.set_has_secret(true);
    v.set_native_format(true);
    let long_key = format!("Мир\"{}", "x".repeat(240));
    v.set_servers(ModelRc::new(VecModel::from(vec![VelocityBackend {
        key: long_key.clone().into(),
        address: "[::1]:25565".into(),
        enabled: true,
    }])));
    let p = app.global::<PlayersModel>();
    p.set_ready(true);
    p.set_server_id("fixture".into());
    p.set_online(ModelRc::new(VecModel::from(vec![OnlinePlayer {
        name: "Player1234567890".into(),
        placeholder: true,
        ..Default::default()
    }])));
    let metrics = Metrics::new().unwrap();
    for lang in ["ru", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        for (w, h) in [(940., 620.), (1280., 820.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            for proxy in [false, true] {
                view.set_is_proxy(proxy);
                p.set_is_proxy(proxy);
                tab_row(
                    &app,
                    &metrics,
                    if proxy {
                        &["console", "launch", "logs", "players", "velocity", "files"]
                    } else {
                        &[
                            "console", "launch", "logs", "players", "config", "mods", "worlds",
                            "backups", "files",
                        ]
                    },
                    w,
                    h,
                );
                let track = element(&app, "ServerScreen::navigation");
                assert!(
                    (track.absolute_position().x + track.size().width / 2. - w / 2.).abs() < 0.1,
                    "one shared track centered on the interface"
                );
                if !proxy {
                    view.set_uses_plugins(true);
                    tab_row(
                        &app,
                        &metrics,
                        &[
                            "console", "launch", "logs", "players", "config", "mods", "worlds",
                            "files",
                        ],
                        w,
                        h,
                    );
                    view.set_uses_plugins(false);
                }
                view.set_active_tab("players".into());
                bounded(&app, "PlayersTab::refresh", w, h);
                let name = element(&app, "OnlinePlayerRow::name");
                metrics.set_value("Player1234567890".into());
                metrics.set_size(14.);
                assert!(name.size().width + 0.1 >= metrics.get_text_width());
                if !proxy {
                    for id in ["kick", "ban", "op"] {
                        let id = format!("OnlinePlayerRow::{id}");
                        bounded(&app, &id, w, h);
                        let e = element(&app, &id);
                        assert!(e.accessible_label().unwrap().contains("Player1234567890"));
                        assert_eq!(e.size(), slint::LogicalSize::new(34., 34.));
                        assert!(e
                            .accessible_description()
                            .unwrap()
                            .contains("Player1234567890"));
                    }
                }
                if proxy {
                    view.set_active_tab("velocity".into());
                    element(&app, "VelocityTab::body").scroll(0., 10000.);
                    for id in [
                        "save",
                        "reload",
                        "add",
                        "bind",
                        "motd",
                        "max-players",
                        "online-mode",
                        "key-auth",
                        "prevent",
                        "mode",
                    ] {
                        bounded(&app, &format!("VelocityTab::{id}"), w, h);
                    }
                    let e = element(&app, "VelocityTab::secret");
                    assert_eq!(e.accessible_value().as_deref(), Some(""));
                    assert!(!e
                        .accessible_label()
                        .unwrap_or_default()
                        .contains("harmless"));
                    element(&app, "VelocityTab::body").scroll(0., -10000.);
                    for id in ["name", "address", "enabled", "remove"] {
                        bounded(&app, &format!("VelocityBackendRow::{id}"), w, h);
                    }
                    let name = element(&app, "VelocityBackendRow::name");
                    assert_eq!(name.accessible_label().as_deref(), Some(long_key.as_str()));
                    metrics.set_size(14.);
                    metrics.set_value(long_key.clone().into());
                    assert!(
                        metrics.get_text_width() > name.size().width,
                        "long name uses explicit elision"
                    );
                    let remove = element(&app, "VelocityBackendRow::remove");
                    assert!(remove
                        .accessible_label()
                        .unwrap()
                        .contains(long_key.as_str()));
                    assert_eq!(
                        element(&app, "VelocityBackendRow::enabled").accessible_enabled(),
                        Some(false)
                    );
                } else {
                    view.set_active_tab("config".into());
                    for id in ["save", "reload", "pick-icon", "motd"] {
                        bounded(&app, &format!("ConfigTab::{id}"), w, h);
                    }
                    // Compatibility raw-mode no longer hides either synchronized
                    // editor: both columns must remain mounted in either state.
                    for mode in [false, true] {
                        c.set_raw_mode(mode);
                        assert_eq!(
                            ElementHandle::find_by_element_id(&app, "ConfigTab::raw").count(),
                            1
                        );
                        assert_eq!(
                            ElementHandle::find_by_element_id(&app, "ConfigTab::quick-panel")
                                .count(),
                            1
                        );
                    }
                    element(&app, "ConfigTab::body").scroll(0., -10000.);
                    let (port, max, online, whitelist) = if lang == "ru" {
                        (
                            "Порт сервера",
                            "Максимум игроков",
                            "Онлайн-режим (авторизация)",
                            "Белый список",
                        )
                    } else {
                        (
                            "Server port",
                            "Max players",
                            "Online mode (auth)",
                            "Whitelist",
                        )
                    };
                    let labels = ElementHandle::find_by_element_id(&app, "QuickPropertyRow::label")
                        .map(|e| e.accessible_label().unwrap())
                        .collect::<Vec<_>>();
                    assert_eq!(
                        labels.len(),
                        2,
                        "boolean rows must not duplicate a separate text label"
                    );
                    assert!(labels.iter().any(|v| v == port));
                    assert!(labels.iter().any(|v| v == max));
                    for (label, key) in [
                        (port, "server-port"),
                        (max, "max-players"),
                        (online, "online-mode"),
                        (whitelist, "white-list"),
                    ] {
                        let target = format!("{label} · {key}");
                        assert!(
                            ElementHandle::find_by_accessible_label(&app, &target)
                                .next()
                                .is_some(),
                            "localized human label and stable key required: {target}"
                        );
                    }
                }
            }
        }
    }
    let probes = [
        "players-server",
        "players-ready",
        "players-loading",
        "players-refreshing",
        "players-busy",
        "players-syncing",
        "players-error",
        "players-online-count",
        "players-whitelist-count",
        "players-ops-count",
        "players-banned-count",
        "players-banned-ip-count",
        "players-cache-count",
        "config-server",
        "config-ready",
        "config-loading",
        "config-saving",
        "config-picking",
        "config-dirty",
        "config-discard-open",
        "config-error",
        "config-has-icon",
        "velocity-server",
        "velocity-ready",
        "velocity-loading",
        "velocity-saving",
        "velocity-dirty",
        "velocity-discard-open",
        "velocity-has-secret",
        "velocity-native-format",
        "velocity-error",
        "velocity-server-count",
        "velocity-candidate-count",
        "velocity-add-dialog",
    ];
    assert_eq!(probes.len(), 34);
    for id in probes {
        let e = element(&app, &format!("AppWindow::probe-{id}"));
        assert!(!e
            .accessible_label()
            .unwrap_or_default()
            .contains("harmless-fixture-only"));
    }
    view.set_is_proxy(false);
    view.set_active_tab("config".into());
    c.set_discard_open(true);
    bounded(&app, "ServerScreen::discard", 1280., 820.);
    bounded(&app, "ServerScreen::cancel-discard", 1280., 820.);
    app.hide().unwrap();
}
