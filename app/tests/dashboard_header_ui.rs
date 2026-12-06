//! Real presentation, synthetic models/inert service callbacks. Process and
//! delete-controller proof lives in the unified production bridge test.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{services::theme, AppWindow, ServerView, ServersModel, Theme};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle,
};
use std::{cell::RefCell, rc::Rc};
slint::slint! { export component Metrics inherits Window {in property<string> value; in property<float> size:13; in property<int> weight:600;out property<float> text-width:sample.preferred-width/1px;sample:=Text{text:root.value;font-size:root.size*1px;font-weight:root.weight;}} }
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn c(root: &ElementHandle, id: &str) -> ElementHandle {
    root.query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn inside(item: &ElementHandle, parent: &ElementHandle) {
    let a = item.absolute_position();
    let b = parent.absolute_position();
    let s = item.size();
    let p = parent.size();
    assert!(
        a.x >= b.x - 0.1
            && a.y >= b.y - 0.1
            && a.x + s.width <= b.x + p.width + 0.1
            && a.y + s.height <= b.y + p.height + 0.1,
        "{:?} {a:?} {s:?} outside {b:?} {p:?}",
        item.id()
    );
}
fn key(app: &AppWindow, k: impl Into<slint::SharedString>) {
    let text = k.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn colors(text: &str) -> Vec<[f64; 3]> {
    text.split(';')
        .map(|s| {
            s.split(',')
                .map(|n| n.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect()
}
fn lum(c: [f64; 3]) -> f64 {
    let c = c.map(|v| {
        let x = v / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}
fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let a = lum(a);
    let b = lum(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn tick() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
}

fn shift_tab(app: &AppWindow) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(app, Key::Tab);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}
fn hints(app: &AppWindow) -> usize {
    ElementHandle::find_by_element_id(app, "IconButton::focus-hint").count()
}
fn effective_owners(app: &AppWindow) -> usize {
    ["IconButton::probe-focus", "DashboardTab::probe-focus"]
        .into_iter()
        .flat_map(|id| ElementHandle::find_by_element_id(app, id))
        .filter(|e| e.accessible_label().unwrap() == "focused")
        .count()
}
fn modal_focus_replay(app: &AppWindow) {
    gallery::show(app, "dashboard-header-running", "en", false).unwrap();
    app.window().set_size(slint::LogicalSize::new(1280., 820.));
    for action in ["restart", "kill", "delete"] {
        for traversal in [false, true] {
            e(app, &format!("ServerScreen::{action}")).mock_single_click(PointerEventButton::Left);
            tick();
            assert_eq!(hints(app), 0, "modal must remove underlying hints");
            assert_eq!(effective_owners(app), 0, "modal owns focus, not the header");
            if traversal {
                for _ in 0..8 {
                    key(app, Key::Tab);
                }
                for _ in 0..4 {
                    shift_tab(app);
                }
                e(app, "ConfirmDialog::cancel").mock_single_click(PointerEventButton::Left);
            } else {
                key(app, Key::Return);
            }
            tick();
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(5., 5.),
            });
            assert!(
                hints(app) <= 1,
                "cancel {action}: exclusive hint ownership, got {}",
                hints(app)
            );
            assert!(
                effective_owners(app) <= 1,
                "no stale action/tab focus outlines"
            );
        }
    }
    gallery::wire_dashboard_demo(app);
    e(app, "ServerScreen::start-stop").mock_single_click(PointerEventButton::Left);
    e(app, "ServerScreen::console-tab").mock_single_click(PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(350));
    assert_eq!(hints(app), 0, "Console focus must retire all action hints");
    assert_eq!(
        effective_owners(app),
        0,
        "pointer retires keyboard outline without losing Tab anchor"
    );
    shift_tab(app);
    assert_eq!(
        c(&e(app, "ServerScreen::delete"), "IconButton::probe-focus")
            .accessible_label()
            .unwrap(),
        "focused"
    );
    assert_eq!(
        hints(app),
        1,
        "legitimate enabled keyboard hint is retained"
    );
    assert_eq!(effective_owners(app), 1);
    key(app, Key::Tab);
    assert_eq!(hints(app), 0);
    assert_eq!(effective_owners(app), 1);
    eprintln!("F1 exact sequential cancelled-dialog replay: exclusive focus, no hints after Console, enabled ShiftTab Delete hint retained");
}

fn focus_ring_replay(app: &AppWindow) {
    gallery::show(app, "dashboard-header-long", "ru", false).unwrap();
    app.window().set_size(slint::LogicalSize::new(940., 620.));
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(5., 5.),
    });
    e(app, "ServerScreen::console-tab").mock_single_click(PointerEventButton::Left);
    key(app, Key::Tab);
    let launch = e(app, "ServerScreen::launch-tab");
    let geometry = (launch.absolute_position(), launch.size());
    for palette in theme::IDS[..7].iter().copied().chain(["light"]) {
        gallery::palette_named(app, palette);
        for hover in [false, true, false] {
            let p = launch.absolute_position();
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: if hover {
                    slint::LogicalPosition::new(p.x + 10., p.y + 10.)
                } else {
                    slint::LogicalPosition::new(5., 5.)
                },
            });
            for ms in [0, 350] {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
                assert_eq!(app.global::<ServerView>().get_active_tab(), "console");
                assert_eq!(
                    c(&launch, "DashboardTab::probe-focus")
                        .accessible_label()
                        .unwrap(),
                    "focused"
                );
                assert_eq!(effective_owners(app), 1);
                assert_eq!((launch.absolute_position(), launch.size()), geometry);
                let ring = c(&launch, "DashboardTab::focus-ring");
                inside(&ring, &launch);
                assert_eq!(ring.absolute_position(), launch.absolute_position());
                assert_eq!(ring.size(), launch.size());
                let bound = c(&ring, "DashboardTab::probe-ring")
                    .accessible_label()
                    .unwrap();
                let (width, color) = bound.split_once(';').unwrap();
                assert_eq!(width, "2");
                let rgba = color
                    .split(',')
                    .map(|n| n.parse::<f64>().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(rgba[3], 255., "ring is opaque, not merely a focus probe");
                let track = app.global::<Theme>().get_surface1();
                let adjacent = [
                    track.red() as f64,
                    track.green() as f64,
                    track.blue() as f64,
                ];
                assert!(
                    contrast(rgba[..3].try_into().unwrap(), adjacent) >= 3.,
                    "{palette} hover={hover}: actual themed ring/track-gap contrast"
                );
                inside(&c(&launch, "DashboardTab::focus-gap"), &launch);
            }
        }
    }
    e(app, "ServerScreen::delete").mock_single_click(PointerEventButton::Left);
    tick();
    assert_eq!(
        ElementHandle::find_by_element_id(app, "DashboardTab::focus-ring").count(),
        0,
        "no underlying ring during modal"
    );
    key(app, Key::Return);
    tick();
    e(app, "ServerScreen::console-tab").mock_single_click(PointerEventButton::Left);
    key(app, Key::Tab);
    assert_eq!(
        ElementHandle::find_by_element_id(app, "DashboardTab::focus-ring").count(),
        1,
        "ring remounted after modal focus restoration"
    );
    e(app, "ServerScreen::launch-tab").mock_single_click(PointerEventButton::Left);
    assert_eq!(app.global::<ServerView>().get_active_tab(), "launch");
    assert_eq!(
        ElementHandle::find_by_element_id(app, "DashboardTab::focus-ring").count(),
        0,
        "pointer selection has no dark outline"
    );
    key(app, Key::Tab);
    shift_tab(app);
    assert_eq!(
        ElementHandle::find_by_element_id(app, "DashboardTab::focus-ring").count(),
        1,
        "selected focus stays distinct"
    );
    let bound = c(
        &c(&launch, "DashboardTab::focus-ring"),
        "DashboardTab::probe-ring",
    )
    .accessible_label()
    .unwrap();
    let (_, color) = bound.split_once(';').unwrap();
    let rgba = color
        .split(',')
        .map(|n| n.parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    let track = app.global::<Theme>().get_surface1();
    assert!(
        contrast(
            rgba[..3].try_into().unwrap(),
            [
                track.red() as f64,
                track.green() as f64,
                track.blue() as f64
            ]
        ) >= 3.
    );
    eprintln!("F2 RU940 Console→Tab: ring instantiated, fixed2px opaque contrasting paint across8 palettes/hover/settled/modal restoration; native pixels NOT VERIFIED");
}

fn shared_main_focus_replay(app: &AppWindow) {
    gallery::show(app, "servers-reference", "en", false).unwrap();
    let new = e(app, "ServersScreen::new-server");
    new.mock_single_click(PointerEventButton::Left);
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(5., 5.),
    });
    assert_eq!(hints(app), 0, "pointer New Server has no keyboard hint");
    assert_eq!(effective_owners(app), 0);
    key(app, Key::Tab);
    shift_tab(app);
    assert_eq!(hints(app), 1);
    assert_eq!(effective_owners(app), 1);
    for action in ["ServerCard::restart", "ServerCard::delete"] {
        let button = ElementHandle::find_by_element_id(app, action)
            .find(|e| e.accessible_enabled() == Some(true))
            .unwrap();
        button.mock_single_click(PointerEventButton::Left);
        tick();
        assert_eq!(hints(app), 0);
        assert_eq!(effective_owners(app), 0);
        key(app, Key::Return);
        tick();
        new.mock_single_click(PointerEventButton::Left);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(5., 5.),
        });
        assert_eq!(
            c(&new, "IconButton::probe-focus")
                .accessible_label()
                .unwrap(),
            "unfocused"
        );
        assert_eq!(effective_owners(app), 0);
        assert_eq!(hints(app), 0);
        key(app, Key::Tab);
        assert_eq!(
            c(&new, "IconButton::probe-focus")
                .accessible_label()
                .unwrap(),
            "unfocused"
        );
        // New Server is the final header button; the card body is next and
        // has its own focus style, not a toolbar tooltip.
        assert_eq!(effective_owners(app), 0);
        assert_eq!(hints(app), 0);
        key(app, Key::Tab);
        assert_eq!(effective_owners(app), 1);
        assert_eq!(
            hints(app),
            1,
            "next enabled card action retains its keyboard hint"
        );
    }
    eprintln!("Shared IconButton main New Server/cards: modal disable/re-enable retires old owner, Tab transfers legitimate hint");
}

#[test]
fn dashboard_identity_centered_segments_theme_and_safe_header_actions() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    modal_focus_replay(&app);
    focus_ring_replay(&app);
    shared_main_focus_replay(&app);
    let metrics = Metrics::new().unwrap();
    for lang in ["en", "ru"] {
        for palette in theme::IDS[..7].iter().copied().chain(["light"]) {
            gallery::show(&app, "servers-reference-stopped", lang, false).unwrap();
            gallery::palette_named(&app, palette);
            tick();
            let new = colors(
                &e(&app, "ServersScreen::probe-new-server-paints")
                    .accessible_label()
                    .unwrap(),
            );
            let start = colors(
                &e(&app, "ServerCard::probe-paints")
                    .accessible_label()
                    .unwrap(),
            );
            assert_eq!(new[0..2], start[0..2]);
            assert!(contrast(new[0], new[1]) >= 4.5);
            for preset in [
                "dashboard-header",
                "dashboard-header-proxy",
                "dashboard-header-vanilla",
                "dashboard-header-loader",
                "dashboard-header-long",
                "dashboard-header-running",
                "dashboard-header-stopping",
            ] {
                for (w, h) in [(940., 620.), (1280., 820.), (1544., 820.)] {
                    gallery::show(&app, preset, lang, false).unwrap();
                    gallery::palette_named(&app, palette);
                    app.window().set_size(slint::LogicalSize::new(w, h));
                    tick();
                    let header = e(&app, "ServerScreen::header");
                    assert_eq!(header.size().height, 52.);
                    assert_eq!(
                        header.absolute_position(),
                        slint::LogicalPosition::new(20., 24.)
                    );
                    for id in [
                        "back",
                        "identity",
                        "start-stop",
                        "restart",
                        "kill",
                        "delete",
                    ] {
                        inside(&e(&app, &format!("ServerScreen::{id}")), &header);
                    }
                    assert_eq!(
                        e(&app, "ServerScreen::back").size(),
                        slint::LogicalSize::new(36., 36.)
                    );
                    assert_eq!(
                        e(&app, "ServerScreen::name").accessible_label().unwrap(),
                        app.global::<ServerView>().get_name()
                    );
                    assert_eq!(
                        e(&app, "ServerScreen::badge-label")
                            .accessible_label()
                            .unwrap(),
                        app.global::<ServerView>().get_core_label()
                    );
                    for id in ["start-stop", "restart", "kill", "delete"] {
                        let button = e(&app, &format!("ServerScreen::{id}"));
                        let caption = c(&button, "IconButton::caption");
                        let glyph = c(&button, "IconButton::glyph");
                        inside(&caption, &button);
                        inside(&glyph, &button);
                        metrics.set_size(14.);
                        metrics.set_weight(
                            if id == "start-stop"
                                && app.global::<ServerView>().get_status() == "stopped"
                            {
                                600
                            } else {
                                400
                            },
                        );
                        metrics.set_value(button.accessible_label().unwrap());
                        assert!(
                            caption.size().width + 0.1 >= metrics.get_text_width(),
                            "{lang} {id} caption clipped"
                        );
                        assert!(
                            glyph.absolute_position().x + glyph.size().width + 6.
                                <= caption.absolute_position().x + 0.1
                        );
                    }
                    let track = e(&app, "ServerScreen::navigation");
                    assert!(
                        (track.absolute_position().x + track.size().width / 2. - w / 2.).abs()
                            < 0.1
                    );
                    assert!(track.size().width <= w - 40. + 0.1);
                    let tabs: &[&str] = if preset.ends_with("proxy") {
                        &["console", "launch", "logs", "players", "velocity", "files"]
                    } else if preset.ends_with("vanilla") {
                        &[
                            "console", "launch", "logs", "players", "config", "worlds", "backups",
                            "files",
                        ]
                    } else {
                        &[
                            "console", "launch", "logs", "players", "config", "mods", "worlds",
                            "backups", "files",
                        ]
                    };
                    let mut right = track.absolute_position().x;
                    let row_y = e(&app, "ServerScreen::console-tab").absolute_position().y;
                    for tab in tabs {
                        let button = e(&app, &format!("ServerScreen::{tab}-tab"));
                        inside(&button, &track);
                        assert_eq!(button.size().height, 34.);
                        assert!((button.absolute_position().y - row_y).abs() < 0.1);
                        assert!(button.absolute_position().x >= right);
                        right = button.absolute_position().x + button.size().width;
                        let glyph = c(&button, "DashboardTab::glyph");
                        let caption = c(&button, "DashboardTab::caption");
                        inside(&glyph, &button);
                        inside(&caption, &button);
                        assert_eq!(glyph.size(), slint::LogicalSize::new(15., 15.));
                        let icon_inset = if !preset.ends_with("proxy") && w < 1000. {
                            6.
                        } else {
                            10.
                        };
                        assert!(
                            (glyph.absolute_position().x
                                - button.absolute_position().x
                                - icon_inset)
                                .abs()
                                < 0.1
                        );
                        assert!(
                            glyph.absolute_position().x + 15. + 6.
                                <= caption.absolute_position().x + 0.1
                        );
                        metrics.set_size(13.);
                        metrics.set_weight(600);
                        metrics.set_value(button.accessible_label().unwrap());
                        assert!(
                            caption.size().width + 0.1 >= metrics.get_text_width(),
                            "{lang} {tab} full label clipped"
                        );
                        assert_eq!(button.accessible_item_selected(), Some(*tab == "console"));
                    }
                    app.window().dispatch_event(WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(5., 5.),
                    });
                    let paint = colors(
                        &c(
                            &e(&app, "ServerScreen::console-tab"),
                            "DashboardTab::probe-paints",
                        )
                        .accessible_label()
                        .unwrap(),
                    );
                    assert!(contrast(paint[0], paint[1]) >= 4.5);
                    let accent = app.global::<Theme>().get_accent();
                    assert_eq!(
                        paint[0],
                        [
                            accent.red() as f64,
                            accent.green() as f64,
                            accent.blue() as f64
                        ],
                        "selected segment is undimmed Start accent"
                    );
                    if app.global::<ServerView>().get_status() == "stopped" {
                        let start = colors(
                            &e(&app, "ServerScreen::probe-start-paints")
                                .accessible_label()
                                .unwrap(),
                        );
                        assert_eq!(paint, start, "selected fill/ink match Start");
                    }
                    let console = e(&app, "ServerScreen::console-tab");
                    let pos = console.absolute_position();
                    app.window().dispatch_event(WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(pos.x + 10., pos.y + 10.),
                    });
                    e(&app, "ServerScreen::logs-tab").invoke_accessible_default_action();
                    let hover = colors(
                        &c(&console, "DashboardTab::probe-paints")
                            .accessible_label()
                            .unwrap(),
                    );
                    assert!(
                        contrast(hover[0], hover[1]) >= 4.5,
                        "unselected hover contrast"
                    );
                    console.invoke_accessible_default_action();
                }
            }
        }
    }
    // Live custom accent changes, without resetting the component/tree.
    for base in ["light", "dark"] {
        gallery::show(&app, "servers-reference-stopped", "en", false).unwrap();
        gallery::palette_named(&app, base);
        let new_server_paints = e(&app, "ServersScreen::probe-new-server-paints");
        for (r, g, b) in [(255, 255, 0), (8, 12, 28), (120, 120, 120), (255, 0, 0)] {
            app.global::<Theme>()
                .set_accent(slint::Color::from_rgb_u8(r, g, b));
            let paint = colors(&new_server_paints.accessible_label().unwrap());
            assert_eq!(paint[0], [r as f64, g as f64, b as f64]);
            assert!(contrast(paint[0], paint[1]) >= 4.5);
        }
        gallery::show(&app, "dashboard-header", "en", false).unwrap();
        gallery::palette_named(&app, base);
        let start_paints = e(&app, "ServerScreen::probe-start-paints");
        let selected_paints = c(
            &e(&app, "ServerScreen::console-tab"),
            "DashboardTab::probe-paints",
        );
        for (r, g, b) in [(255, 255, 0), (8, 12, 28), (120, 120, 120), (255, 0, 0)] {
            app.global::<Theme>()
                .set_accent(slint::Color::from_rgb_u8(r, g, b));
            let paint = colors(&start_paints.accessible_label().unwrap());
            assert_eq!(paint[0], [r as f64, g as f64, b as f64]);
            assert!(contrast(paint[0], paint[1]) >= 4.5);
            let paint = colors(&selected_paints.accessible_label().unwrap());
            assert!(contrast(paint[0], paint[1]) >= 4.5);
            assert_eq!(
                paint,
                colors(&start_paints.accessible_label().unwrap()),
                "custom selected fill/ink equals Start"
            );
            e(&app, "ServerScreen::console-tab").mock_single_click(PointerEventButton::Left);
            assert_eq!(
                ElementHandle::find_by_element_id(&app, "DashboardTab::focus-ring").count(),
                0
            );
            key(&app, Key::Tab);
            shift_tab(&app);
            let ring = c(
                &e(&app, "ServerScreen::console-tab"),
                "DashboardTab::focus-ring",
            );
            let bound = c(&ring, "DashboardTab::probe-ring")
                .accessible_label()
                .unwrap();
            let (_, rgba) = bound.split_once(';').unwrap();
            let rgba = rgba
                .split(',')
                .map(|n| n.parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            let track = app.global::<Theme>().get_surface1();
            assert!(
                contrast(
                    rgba[..3].try_into().unwrap(),
                    [
                        track.red() as f64,
                        track.green() as f64,
                        track.blue() as f64
                    ]
                ) >= 3.,
                "custom keyboard ring against track gap"
            );
            let ink = app.global::<Theme>().get_accent();
            let fg = app.global::<Theme>().get_fg();
            let color = &rgba[..3];
            assert!(
                color == [ink.red() as f64, ink.green() as f64, ink.blue() as f64]
                    || color == [fg.red() as f64, fg.green() as f64, fg.blue() as f64],
                "focus border is theme-owned, not selected text ink"
            );
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(5., 5.),
            });
        }
    }
    gallery::show(&app, "dashboard-header-running", "en", false).unwrap();
    app.window().set_size(slint::LogicalSize::new(940., 620.));
    tick();
    let routes = Rc::new(RefCell::new(Vec::new()));
    let log = routes.clone();
    app.global::<ServerView>()
        .on_select_tab(move |tab| log.borrow_mut().push(tab.to_string()));
    e(&app, "ServerScreen::logs-tab").mock_single_click(PointerEventButton::Left);
    assert_eq!(*routes.borrow(), ["logs"]);
    assert_eq!(app.global::<ServerView>().get_active_tab(), "console");
    assert_eq!(
        e(&app, "ServerScreen::console-tab").accessible_item_selected(),
        Some(true),
        "denied navigation never highlights unentered route"
    );
    let calls = Rc::new(RefCell::new(Vec::new()));
    macro_rules! record {
        ($method:ident,$name:literal) => {{
            let log = calls.clone();
            app.global::<ServersModel>()
                .$method(move |id| log.borrow_mut().push(format!("{}:{id}", $name)));
        }};
    }
    record!(on_kill, "kill");
    record!(on_delete, "delete");
    record!(on_restart, "restart");
    for action in ["restart", "kill", "delete"] {
        e(&app, &format!("ServerScreen::{action}")).mock_single_click(PointerEventButton::Left);
        tick();
        assert_eq!(
            e(&app, "ServerScreen::probe-confirm-dialog")
                .accessible_label()
                .unwrap(),
            action
        );
        e(&app, "ServerScreen::logs-tab").invoke_accessible_default_action();
        assert_eq!(routes.borrow().len(), 1);
        key(&app, Key::Return);
        tick();
        assert!(calls.borrow().is_empty(), "initial Enter is safe Cancel");
        app.global::<ServerView>().invoke_confirm_action();
        assert!(calls.borrow().is_empty(), "cancel cleared captured intent");
        e(&app, &format!("ServerScreen::{action}")).mock_single_click(PointerEventButton::Left);
        tick();
        e(&app, "ConfirmDialog::confirm").invoke_accessible_default_action();
        assert_eq!(
            calls.borrow_mut().pop().unwrap(),
            format!("{action}:gallery-only")
        );
    }
    app.global::<ServerView>().set_status("stopping".into());
    assert!(!e(&app, "ServerScreen::start-stop")
        .accessible_enabled()
        .unwrap());
    assert_eq!(
        e(&app, "ServerScreen::start-stop")
            .accessible_label()
            .unwrap(),
        "Stopping…"
    );
    assert!(e(&app, "ServerScreen::kill").accessible_enabled().unwrap());
    app.global::<ServerView>().set_status("stopped".into());
    assert!(!e(&app, "ServerScreen::kill").accessible_enabled().unwrap());
    e(&app, "ServerScreen::back").mock_single_click(PointerEventButton::Left);
    let mut reached = std::collections::HashSet::new();
    for _ in 0..20 {
        key(&app, Key::Tab);
        let mut focused = "";
        for tab in [
            "console", "launch", "logs", "players", "config", "mods", "worlds", "backups", "files",
        ] {
            let node = e(&app, &format!("ServerScreen::{tab}-tab"));
            if c(&node, "DashboardTab::probe-focus")
                .accessible_label()
                .unwrap()
                == "focused"
            {
                reached.insert(tab);
                focused = tab;
            }
        }
        if reached.len() == 9 && focused == "files" {
            let before = routes.borrow().len();
            key(&app, " ");
            assert_eq!(routes.borrow().len(), before + 1);
            app.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Shift.into(),
            });
            key(&app, Key::Tab);
            app.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Shift.into(),
            });
            key(&app, Key::Return);
            assert_eq!(routes.borrow().last().unwrap(), "backups");
            break;
        }
    }
    assert_eq!(
        reached.len(),
        9,
        "ordinary Tab reaches every visible segment"
    );
    gallery::wire_dashboard_demo(&app);
    app.global::<ServerView>().set_status("running".into());
    e(&app, "ServerScreen::start-stop").mock_single_click(PointerEventButton::Left);
    assert_eq!(app.global::<ServerView>().get_status(), "stopping");
    assert!(!e(&app, "ServerScreen::start-stop")
        .accessible_enabled()
        .unwrap());
    app.global::<ServerView>().set_status("stopped".into());
    e(&app, "ServerScreen::start-stop").mock_single_click(PointerEventButton::Left);
    assert_eq!(app.global::<ServerView>().get_status(), "starting");
    app.hide().unwrap();
}
