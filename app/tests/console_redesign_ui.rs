//! Production native read-only input and presentation worker on exact pinned
//! mock backend. Clipboard below is the backend's private in-memory clipboard.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::time::{Duration, Instant};
slint::slint! {export component PasteProbe inherits Window{in-out property<string> text;public function focus-input(){input.focus();}input:=TextInput{text<=>root.text;single-line:false;}}}
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn key(window: &slint::Window, text: impl Into<slint::SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}
fn ctrl(app: &AppWindow, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app.window(), text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
fn click(app: &AppWindow, id: &str) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
    e(app, id).mock_single_click(PointerEventButton::Left);
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(());
    })
    .unwrap();
    rx.await.unwrap();
}
async fn navigation_turn() {
    for _ in 0..4 {
        turn().await;
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
    }
}
fn focused_page(app: &AppWindow, row: usize) -> ElementHandle {
    let probes = ElementHandle::find_by_element_id(app, "ConsolePageView::focus-probe")
        .filter_map(|p| p.accessible_label())
        .collect::<Vec<_>>();
    assert_eq!(
        probes.iter().filter(|p| p.starts_with("true;")).count(),
        1,
        "{probes:?}"
    );
    assert_eq!(
        probes
            .iter()
            .filter(|p| p.split(';').nth(1) == Some("true"))
            .count(),
        1,
        "{probes:?}"
    );
    assert!(
        probes
            .iter()
            .any(|p| p == &format!("true;true;{row};false")),
        "{probes:?}"
    );
    ElementHandle::find_by_element_id(app, "ConsolePageView::input")
        .find(|p| {
            p.accessible_value()
                .is_some_and(|v| v.starts_with(&format!("[WARN] row {row} ")))
        })
        .unwrap()
}
async fn presented(app: &AppWindow, count: i32) {
    let end = Instant::now() + Duration::from_secs(10);
    while app.global::<ConsoleModel>().get_display_count() != count {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(Instant::now() < end, "display projection {count}");
    }
}
fn paste(probe: &PasteProbe) -> String {
    probe.set_text("".into());
    probe.show().unwrap();
    probe.invoke_focus_input();
    probe.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(probe.window(), "v");
    probe.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    let text = probe.get_text().to_string();
    probe.hide().unwrap();
    text
}
async fn published_after(app: &AppWindow, revision: i32) {
    let end = Instant::now() + Duration::from_secs(10);
    while app.global::<ConsoleModel>().get_display_revision() == revision {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(
            Instant::now() < end,
            "publication stalled while native output focused"
        );
    }
}
fn same_bounds(a: &ElementHandle, p: slint::LogicalPosition, s: slint::LogicalSize) {
    assert_eq!(a.absolute_position(), p);
    assert_eq!(a.size(), s);
}
fn focus_visible_page(app: &AppWindow) -> ElementHandle {
    let output = e(app, "Console::output");
    let top = output.absolute_position().y;
    let bottom = top + output.size().height;
    let input = ElementHandle::find_by_element_id(app, "ConsolePageView::input")
        .find(|p| {
            p.absolute_position().y < bottom && p.absolute_position().y + p.size().height > top
        })
        .unwrap();
    let position = slint::LogicalPosition::new(
        output.absolute_position().x + 14.,
        input.absolute_position().y.max(top + 8.) + 10.,
    );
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
    input
}
async fn bounded_console_action_hints() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    for (w, h) in [(1280., 820.), (940., 620.)] {
        for lang in ["en", "ru"] {
            for palette in ["kanagawa", "light"] {
                gallery::show(&app, "console-reference", lang, false).unwrap();
                gallery::palette_named(&app, palette);
                app.window().set_size(slint::LogicalSize::new(w, h));
                let absent = || {
                    assert_eq!(
                        ElementHandle::find_by_element_id(&app, "Console::action-hint").count(),
                        0
                    );
                };
                let check = |id: &str| {
                    let button = e(&app, id);
                    let hint = ElementHandle::find_by_element_id(&app, "Console::action-hint")
                        .next()
                        .unwrap_or_else(|| {
                            panic!(
                                "missing hint {lang}/{palette}/{w} {id}; enabled={:?}, at={:?}",
                                button.accessible_enabled(),
                                button.absolute_position()
                            )
                        });
                    assert_eq!(hint.accessible_label(), button.accessible_description());
                    let p = hint.absolute_position();
                    let s = hint.size();
                    assert!(
                        p.x >= 0. && p.y >= 0. && p.x + s.width <= w && p.y + s.height <= h,
                        "{lang}/{palette}/{w} {id}: {p:?} {s:?}"
                    );
                    let message = e(&app, "LogActionHint::message");
                    assert!(
                        message.absolute_position().y + message.size().height <= p.y + s.height
                    );
                    if id == "Console::send" {
                        assert!(p.y + s.height < button.absolute_position().y);
                    } else {
                        assert!(p.y > button.absolute_position().y + button.size().height);
                    }
                };
                for id in [
                    "Console::follow",
                    "Console::clear",
                    "Console::copy-all",
                    "Console::send",
                ] {
                    click(&app, "Console::command");
                    let button = e(&app, id);
                    let p = button.absolute_position();
                    app.window().dispatch_event(WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(p.x + 17., p.y + 17.),
                    });
                    check(id);
                    if id == "Console::copy-all" {
                        app.global::<ConsoleModel>().set_selection_held(true);
                        check(id);
                        assert!(e(&app, "Console::action-hint")
                            .accessible_label()
                            .unwrap()
                            .contains(if lang == "en" {
                                "latest"
                            } else {
                                "последние"
                            }));
                        app.global::<ConsoleModel>().set_selection_held(false);
                    }
                    app.window().dispatch_event(WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(0., 0.),
                    });
                    absent();
                }
                // Keyboard-only traversal supplies the same complete hints. Escape
                // dismisses without activation; leaving focus retires the overlay.
                click(&app, "Console::search");
                app.window().dispatch_event(WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(0., 0.),
                });
                key(app.window(), Key::Tab);
                check("Console::follow");
                let before = app.global::<ConsoleModel>().get_following();
                key(app.window(), Key::Escape);
                absent();
                key(app.window(), Key::Return);
                assert_ne!(
                    app.global::<ConsoleModel>().get_following(),
                    before,
                    "overlay must not intercept activation"
                );
                key(app.window(), Key::Tab);
                check("Console::clear");
                key(app.window(), Key::Tab);
                check("Console::copy-all");
                click(&app, "Console::command"); // native output pages also participate in traversal
                app.window().dispatch_event(WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(0., 0.),
                });
                absent();
                key(app.window(), Key::Tab);
                check("Console::send");
                app.global::<ServerView>().set_action_open(true); // actual modal disables Console
                absent();
                key(app.window(), Key::Escape);
                app.global::<ServerView>().set_action_open(false);
                click(&app, "Console::command");
                absent();
            }
        }
    }
    app.hide().unwrap();
}
async fn paged_unicode_selection_global_navigation_and_unfiltered_frozen_copy() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    gallery::show(&app, "console-reference", "en", false).unwrap();
    let _projection = console_presentation::connect(&app).unwrap();
    let probe = PasteProbe::new().unwrap();
    app.show().unwrap();
    let m = app.global::<ConsoleModel>();
    let raw = (0..8000)
        .map(|i| slint::SharedString::from(format!("[WARN] row {i} αβ Привет 🦀")))
        .collect::<Vec<_>>();
    m.set_source_row_ids(slint::ModelRc::new(slint::VecModel::from(
        (0..8000)
            .map(|i| slint::SharedString::from(format!("row:{i}")))
            .collect::<Vec<_>>(),
    )));
    m.set_source_lines(slint::ModelRc::new(slint::VecModel::from(raw.clone())));
    m.set_line_count(8000);
    m.set_lines(slint::ModelRc::new(slint::VecModel::from(raw.clone())));
    m.invoke_reset_output();
    presented(&app, 8000).await;
    let last = focus_visible_page(&app);
    assert!(last
        .accessible_value()
        .unwrap()
        .ends_with("row 7999 αβ Привет 🦀"));
    ctrl(&app, Key::Home);
    navigation_turn().await;
    let first = focused_page(&app, 0);
    assert!(first
        .accessible_value()
        .unwrap()
        .starts_with("[WARN] row 0 αβ Привет 🦀"));
    // No pointer refocus: native caret starts at byte 0, Arrow selects the
    // newly visible page, not the old pinned tail. Clipboard is mock-private.
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(app.window(), Key::RightArrow);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    ctrl(&app, "c");
    assert_eq!(paste(&probe), "[");
    focused_page(&app, 0);
    ctrl(&app, Key::End);
    navigation_turn().await;
    focused_page(&app, 7800);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(app.window(), Key::LeftArrow);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    ctrl(&app, "c");
    assert_eq!(paste(&probe), "🦀", "CtrlEnd clamps to actual UTF8 bytes");
    for (key_text, row) in [(Key::PageUp, 7600), (Key::PageDown, 7800), (Key::Home, 0)] {
        if key_text == Key::Home {
            ctrl(&app, key_text);
        } else {
            key(app.window(), key_text);
        }
        navigation_turn().await;
        focused_page(&app, row);
        key(app.window(), Key::RightArrow);
        focused_page(&app, row);
        ctrl(&app, "a");
        ctrl(&app, "c");
        assert_eq!(
            paste(&probe),
            raw[row..row + 200]
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(ElementHandle::find_by_element_id(&app, "ConsolePageView::input").count() <= 3);
    }
    ctrl(&app, Key::Home);
    navigation_turn().await;
    ctrl(&app, "a");
    ctrl(&app, "c");
    assert_eq!(
        paste(&probe),
        raw[..200]
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Native grab remains on first page when pointer crosses its boundary.
    let first = focused_page(&app, 0);
    let at = first.absolute_position();
    let a = slint::LogicalPosition::new(at.x + 0.5, at.y + 10.);
    let b = slint::LogicalPosition::new(at.x + 70., at.y + 4025.);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: a });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: a,
        button: PointerEventButton::Left,
    });
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: b });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: b,
        button: PointerEventButton::Left,
    });
    ctrl(&app, "c");
    let copied = paste(&probe);
    assert!(copied.contains("Привет"));
    assert!(first.accessible_value().unwrap().starts_with(&copied));
    assert!(!copied.contains("row 200 "));
    // Only the selected native page survives ring replacement. Global copy is
    // always current; publication continues without command refocus.
    m.set_source_lines(slint::ModelRc::new(slint::VecModel::from(vec![
        "new ring only".into(),
    ])));
    m.set_lines(m.get_source_lines());
    m.set_source_row_ids(slint::ModelRc::new(slint::VecModel::from(vec![
        "new-ring".into()
    ])));
    m.invoke_present();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
    turn().await;
    presented(&app, 1).await;
    assert_eq!(
        first.accessible_value().unwrap(),
        raw[..200]
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    m.invoke_copy_all();
    assert_eq!(paste(&probe), "new ring only");
    assert!(ElementHandle::find_by_element_id(&app, "ConsolePageView::input").count() <= 4);
    m.set_following(true);
    presented(&app, 1).await;
    m.invoke_copy_all();
    assert_eq!(paste(&probe), "new ring only");
    // Queue a real navigation then invalidate it before its conditional timer.
    // No delayed focus is allowed to escape reset/search/clear or external blur.
    for action in ["reset", "search", "clear", "blur"] {
        m.set_source_lines(slint::ModelRc::new(slint::VecModel::from(raw.clone())));
        m.set_lines(m.get_source_lines());
        m.invoke_reset_output();
        presented(&app, 8000).await;
        focus_visible_page(&app);
        ctrl(&app, Key::Home);
        match action {
            "reset" => m.invoke_reset_output(),
            "search" => m.invoke_search("WARN".into()),
            "clear" => m.invoke_clear(),
            _ => (),
        }
        e(&app, "Console::command").mock_single_click(PointerEventButton::Left);
        navigation_turn().await;
        assert!(
            ElementHandle::find_by_element_id(&app, "ConsolePageView::focus-probe")
                .all(|p| !p.accessible_label().unwrap().starts_with("true;")),
            "stale focus after {action}"
        );
        ctrl(&app, "a");
        key(app.window(), "new command focus");
        assert_eq!(m.get_command(), "new command focus");
    }
    // Filtered output must not redefine whole-buffer CopyAll.
    let raw = vec![
        slint::SharedString::from("same Ω"),
        "same Ω".into(),
        format!("[ERROR] {}", "αЖ🦀".repeat(140_000)).into(),
        "tail".into(),
    ];
    let source = raw
        .iter()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    m.invoke_reset_output();
    navigation_turn().await;
    m.set_source_lines(slint::ModelRc::new(slint::VecModel::from(raw)));
    m.set_lines(slint::ModelRc::new(slint::VecModel::from(vec![
        "tail".into()
    ])));
    presented(&app, 1).await;
    m.invoke_copy_all();
    assert_eq!(paste(&probe), source);
    m.set_lines(m.get_source_lines());
    m.invoke_present();
    presented(&app, 4).await;
    assert!(
        m.get_visual_rows() > 4,
        "long record has honest visual continuations"
    );
    for input in ElementHandle::find_by_element_id(&app, "ConsolePageView::input") {
        assert!(
            input.accessible_value().unwrap().len() <= console_presentation::RECORD_FRAGMENT_BYTES
        );
        assert!(input.size().height <= 4000.);
    }
    let output_height = e(&app, "Console::output").size().height;
    assert!(
        ElementHandle::find_by_element_id(&app, "ConsolePageView::input").count()
            <= (output_height / 20.).ceil() as usize + 7
    );
    // Synchronous reset plus target switch cannot retain an old CopyAll.
    m.invoke_reset_output();
    app.invoke_copy_text("new target sentinel".into());
    app.global::<ServerView>()
        .set_server_id("replacement".into());
    m.invoke_copy_all();
    assert_eq!(
        paste(&probe),
        "new target sentinel",
        "mismatched target cancels copy without touching clipboard"
    );
    app.hide().unwrap();
}
async fn live_fixture_ids_advance_independently_of_frozen_projection() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    gallery::show(&app, "console-reference-long-live", "en", false).unwrap();
    let _demo = gallery::wire_console_demo(&app, true);
    app.show().unwrap();
    presented(&app, 8000).await;
    focus_visible_page(&app);
    ctrl(&app, "a");
    let m = app.global::<ConsoleModel>();
    let pin = m.get_pinned_page() as usize;
    let frozen = m.get_pages().row_data(pin).unwrap().text;
    m.set_following(false);
    let tail = m.get_source_lines().row_data(7999).unwrap();
    let next = tail
        .strip_prefix("[main/INFO]: Synthetic live record ")
        .map(|s| s.split(' ').next().unwrap().parse::<u64>().unwrap() + 1)
        .unwrap_or(8000);
    for id in next..next + 3 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
        turn().await;
        let source = m.get_source_lines();
        assert_eq!(source.row_count(), 8000);
        assert_eq!(
            source.row_data(7999).unwrap(),
            format!("[main/INFO]: Synthetic live record {id} — Ω")
        );
        let end = Instant::now() + Duration::from_secs(10);
        while !m
            .get_display_text()
            .ends_with(source.row_data(7999).unwrap().as_str())
        {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
            turn().await;
            assert!(Instant::now() < end);
        }
        assert_eq!(m.get_pages().row_data(pin).unwrap().text, frozen);
        assert!(m
            .get_pages()
            .iter()
            .any(|p| p.text.ends_with(source.row_data(7999).unwrap().as_str())));
        assert_eq!(
            e(&app, "SelectableConsole::source-tail-probe")
                .accessible_label()
                .unwrap(),
            source.row_data(7999).unwrap()
        );
        assert!(!m.get_following());
    }
    m.set_following(true);
    for _ in 0..8 {
        navigation_turn().await;
    }
    let end = Instant::now() + Duration::from_secs(10);
    while !m
        .get_display_text()
        .contains(&format!("Synthetic live record {} — Ω", next + 2))
    {
        turn().await;
        assert!(Instant::now() < end);
    }
    click(&app, "Console::command");
    m.set_following(false);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
    turn().await;
    let live_tail = m.get_source_lines().row_data(7999).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !m.get_display_text().ends_with(live_tail.as_str()) {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(
            Instant::now() < end,
            "Follow-off display must receive unique live IDs"
        );
    }
    assert!(!m.get_following());
    assert!(!m.get_selection_held());
    app.hide().unwrap();
}
async fn follow_off_is_live_and_preserves_identity_anchor() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    gallery::show(&app, "console-reference", "en", false).unwrap();
    let _projection = console_presentation::connect(&app).unwrap();
    let probe = PasteProbe::new().unwrap();
    app.show().unwrap();
    let m = app.global::<ConsoleModel>();
    let set = |first: usize, last: usize| {
        // Deliberate duplicate contents: anchor must use identities, not text.
        m.set_source_lines(slint::ModelRc::new(slint::VecModel::from(
            (first..last)
                .map(|_| slint::SharedString::from("same Ω"))
                .collect::<Vec<_>>(),
        )));
        m.set_lines(m.get_source_lines());
        m.set_source_row_ids(slint::ModelRc::new(slint::VecModel::from(
            (first..last)
                .map(|i| slint::SharedString::from(i.to_string()))
                .collect::<Vec<_>>(),
        )));
        m.set_line_count((last - first) as i32);
        m.invoke_present();
    };
    let y = || {
        e(&app, "SelectableConsole::probe")
            .accessible_label()
            .unwrap()
            .split(';')
            .nth(2)
            .unwrap()
            .parse::<f32>()
            .unwrap()
    };
    set(0, 400);
    presented(&app, 400).await;
    click(&app, "Console::command");
    click(&app, "Console::follow");
    assert!(!m.get_following());
    assert!(!m.get_selection_held());
    let old_y = y();
    set(0, 401);
    presented(&app, 401).await;
    assert_eq!(y(), old_y, "append must not autoscroll when Follow is off");
    m.invoke_copy_all();
    assert_eq!(
        paste(&probe).split('\n').count(),
        401,
        "CopyAll is latest even with Follow off"
    );
    click(&app, "Console::command");
    m.set_following(true);
    navigation_turn().await;
    e(&app, "SelectableConsole::scroll").scroll(0., 180.);
    assert!(!m.get_following(), "wheel-up disables autoscroll");
    assert!(
        !m.get_selection_held(),
        "wheel alone is not a selection hold"
    );
    let old_y = y();
    set(0, 402);
    presented(&app, 402).await;
    assert_eq!(
        y(),
        old_y,
        "wheel-up browsing remains live without scrolling"
    );
    set(0, 8000);
    presented(&app, 8000).await;
    m.set_following(true);
    navigation_turn().await;
    m.set_following(false);
    let old_y = y();
    let revision = m.get_display_revision();
    set(3, 8003);
    let end = Instant::now() + Duration::from_secs(10);
    while m.get_display_revision() == revision {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(Instant::now() < end);
    }
    assert_eq!(m.get_display_row_ids().row_data(7999).unwrap(), "8002");
    assert_eq!(m.get_removed_visual_rows(), 3);
    assert_eq!(
        y(),
        old_y + 60.,
        "ring eviction keeps the same identified row at the viewport anchor"
    );
    focus_visible_page(&app);
    ctrl(&app, "a");
    assert!(m.get_selection_held());
    let revision = m.get_display_revision();
    set(4, 8004);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
    navigation_turn().await;
    let end = Instant::now() + Duration::from_secs(10);
    while m.get_display_revision() == revision {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(Instant::now() < end);
    }
    assert_eq!(m.get_source_lines().row_count(), 8000);
    click(&app, "Console::command");
    assert!(!m.get_selection_held());
    assert!(
        !m.get_following(),
        "release hold does not enable autoscroll"
    );
    presented(&app, 8000).await; // projection is capped; revision is the observable change
    let end = Instant::now() + Duration::from_secs(10);
    while m.get_display_revision() == revision {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(Instant::now() < end);
    }
    app.hide().unwrap();
}
#[test]
fn stats_overlay_real_multiline_copy_freeze_resume_and_guards() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    slint::spawn_local(async {
        let app = AppWindow::new().unwrap();
        app.global::<Motion>().set_reduced(true);
        gallery::wire_view_only(&app);
        gallery::show(&app, "console-reference", "en", false).unwrap();
        let _demo = gallery::wire_console_demo(&app, false);
        let probe = PasteProbe::new().unwrap();
        app.show().unwrap();
        let m = app.global::<ConsoleModel>();
        presented(&app, 6).await;
        for (lang, palette, w, h) in [("en", "kanagawa", 1280., 820.), ("ru", "light", 940., 620.)]
        {
            gallery::show(&app, "console-reference", lang, false).unwrap();
            gallery::palette_named(&app, palette);
            app.window().set_size(slint::LogicalSize::new(w, h));
            presented(&app, 6).await;
            let stats = e(&app, "Console::overview");
            assert_eq!(stats.size().height, 104.);
            let cards = [
                e(&app, "ConsoleOverview::status"),
                e(&app, "ConsoleOverview::memory"),
                e(&app, "ConsoleOverview::cpu"),
            ];
            for c in &cards {
                assert!(
                    (c.size().width - cards[0].size().width).abs() < 0.01,
                    "equal metric cards"
                );
                assert_eq!(c.size().height, 104.);
                assert_eq!(c.absolute_position().y, cards[0].absolute_position().y);
                assert!(c.absolute_position().x + c.size().width <= w - 19.);
            }
            assert!(e(&app, "Console::output").size().height >= 200.);
            assert_eq!(e(&app, "Console::command-row").size().height, 34.);
            assert_eq!(e(&app, "Console::header").size().height, 34.);
            assert_eq!(e(&app, "Console::search").size().height, 34.);
            assert_eq!(e(&app, "Console::command").size().height, 34.);
            for id in [
                "Console::follow",
                "Console::clear",
                "Console::copy-all",
                "Console::send",
            ] {
                let button = e(&app, id);
                assert_eq!(button.size(), slint::LogicalSize::new(34., 34.));
                assert!(!button.accessible_label().unwrap().is_empty());
            }
            for percent in [-5., 0., 25., 50., 100., 105.] {
                app.global::<ConsoleStats>().set_server_ram_percent(percent);
                app.global::<ConsoleStats>().set_system_ram_percent(percent);
                app.global::<ConsoleStats>().set_server_cpu_percent(percent);
                app.global::<ConsoleStats>().set_system_cpu_percent(percent);
                let tracks =
                    ElementHandle::find_by_element_id(&app, "Meter::track").collect::<Vec<_>>();
                let fills =
                    ElementHandle::find_by_element_id(&app, "Meter::fill").collect::<Vec<_>>();
                assert_eq!(tracks.len(), 4);
                let geometry = ElementHandle::find_by_element_id(&app, "Meter::geometry-probe")
                    .collect::<Vec<_>>();
                assert_eq!(geometry.len(), 4);
                for probe in geometry {
                    let data = probe.accessible_label().unwrap();
                    let values = data.split(';').collect::<Vec<_>>();
                    let number = |i: usize| {
                        values[i]
                            .replace(',', ".")
                            .parse::<f32>()
                            .unwrap_or_else(|err| panic!("metric geometry {i}: {data:?}: {err}"))
                    };
                    assert_eq!(
                        (number(0), number(1), number(3), number(4)),
                        (0., 23., 0., 0.)
                    );
                    assert!((number(5) - number(2) * percent.clamp(0., 100.) / 100.).abs() < 0.01);
                    assert_eq!(values[6], if percent <= 0. { "hidden" } else { "visible" });
                    assert!(
                        number(7) + number(8) + 6. <= number(2),
                        "metric text must fit without clipping: {data}"
                    );
                }
                for (track, fill) in tracks.iter().zip(&fills) {
                    assert_eq!(fill.absolute_position(), track.absolute_position());
                    assert!(
                        (fill.size().width - track.size().width * percent.clamp(0., 100.) / 100.)
                            .abs()
                            < 0.01
                    );
                }
            }
        }
        // Real samples/labels are immediate, while only cosmetic fill moves
        // monotonically between endpoints and settles before the next 1s sample.
        let stats = app.global::<ConsoleStats>();
        let server = app.global::<ServerView>();
        server.set_status("running".into());
        stats.set_server_cpu("20.0%".into());
        stats.set_server_cpu_percent(20.);
        let samples = || {
            ElementHandle::find_by_element_id(&app, "Meter::sample-probe")
                .map(|probe| {
                    let s = probe.accessible_label().unwrap();
                    s.split(';')
                        .take(2)
                        .map(|n| n.replace(',', ".").parse::<f32>().unwrap())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        // Bring every target to20 so the changed CPU meter is unambiguous.
        stats.set_server_ram_percent(20.);
        stats.set_system_ram_percent(20.);
        stats.set_system_cpu_percent(20.);
        let _ = samples();
        app.global::<Motion>().set_reduced(false);
        stats.set_server_cpu("80.0%".into());
        stats.set_server_cpu_percent(80.);
        let start = samples().into_iter().find(|s| s[0] == 80.).unwrap();
        assert!((start[1] - 20.).abs() < 0.1);
        assert_eq!(stats.get_server_cpu(), "80.0%");
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(90));
        turn().await;
        let middle = samples().into_iter().find(|s| s[0] == 80.).unwrap();
        assert!(middle[1] > 20. && middle[1] < 80.);
        assert_eq!(stats.get_server_cpu_percent(), 80.);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
        turn().await;
        let end = samples().into_iter().find(|s| s[0] == 80.).unwrap();
        assert!((end[1] - 80.).abs() < 0.1);
        server.set_status("stopped".into());
        let stopped = samples().into_iter().find(|s| s[0] == 80.).unwrap();
        assert_eq!(
            stopped[1], 0.,
            "stopped bars clear even before a new metrics projection"
        );
        server.set_status("running".into());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
        turn().await;
        let selected = server.get_server_id();
        server.set_server_id("different-metrics-fixture".into());
        let changed = samples().into_iter().find(|s| s[0] == 80.).unwrap();
        assert_eq!(
            changed[1], 0.,
            "an old target must not tween across server identity"
        );
        server.set_server_id(selected);
        stats.set_server_cpu("—".into());
        stats.set_server_cpu_percent(0.);
        assert!(
            ElementHandle::find_by_element_id(&app, "Meter::sample-probe")
                .any(|p| p.accessible_label().unwrap() == "0;0;unknown")
        );
        app.global::<Motion>().set_reduced(true);
        gallery::show(&app, "console-reference", "en", false).unwrap();
        presented(&app, 6).await;
        let original = m.get_display_text();
        let output = e(&app, "Console::output");
        let p = output.absolute_position();
        let s = output.size();
        let cmd = e(&app, "Console::command-row");
        let cp = cmd.absolute_position();
        let cs = cmd.size();
        click(&app, "Console::command");
        key(app.window(), "sa");
        assert!(m.get_hints_visible());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(160));
        let overlay = e(&app, "Console::suggestions");
        assert!(overlay.size().width <= 560.);
        assert!(overlay.absolute_position().y + overlay.size().height < cp.y);
        same_bounds(&e(&app, "Console::output"), p, s);
        same_bounds(&e(&app, "Console::command-row"), cp, cs);
        ctrl(&app, Key::DownArrow);
        assert_eq!(m.get_suggestion_index(), 1);
        key(app.window(), Key::Tab);
        assert_eq!(m.get_command(), "save-all ");
        key(app.window(), "Привет");
        assert_eq!(m.get_command(), "save-all Привет");
        ctrl(&app, "ф");
        key(app.window(), "sa");
        key(app.window(), Key::Escape);
        assert!(!m.get_hints_visible());
        ctrl(&app, "a");
        key(app.window(), "sa");
        let option = ElementHandle::find_by_accessible_label(&app, "Suggest say")
            .next()
            .unwrap();
        option.mock_single_click(PointerEventButton::Left);
        assert_eq!(m.get_command(), "say ");
        key(app.window(), "Ω");
        assert_eq!(m.get_command(), "say Ω");
        ctrl(&app, "a");
        key(app.window(), "sa");
        click(&app, "Console::search");
        assert!(!m.get_hints_visible(), "blur dismisses hints");
        ctrl(&app, "a");
        key(app.window(), Key::Backspace);
        click(&app, "Console::command");
        ctrl(&app, "a");
        key(app.window(), "a");
        assert_eq!(m.get_suggestions().row_count(), 8);
        for _ in 0..7 {
            ctrl(&app, Key::DownArrow);
        }
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
        turn().await;
        let last = m.get_suggestions().row_data(7).unwrap();
        let last = ElementHandle::find_by_accessible_label(&app, &format!("Suggest {}", last.name))
            .next()
            .unwrap();
        let hints = e(&app, "Console::hints");
        assert!(
            last.absolute_position().y + last.size().height
                <= hints.absolute_position().y + hints.size().height + 0.1,
            "keyboard scroll reveals last suggestion"
        );
        key(app.window(), Key::Escape);
        // Actual multi-row pointer drag. Copy is read back through ANOTHER native
        // multiline input, not a fake per-row selection or OS clipboard inspection.
        let input = e(&app, "ConsolePageView::input");
        let at = input.absolute_position();
        let a = slint::LogicalPosition::new(at.x + 0.5, at.y + 10.);
        let b = slint::LogicalPosition::new(at.x + 70., at.y + 50.);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: a });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: a,
            button: PointerEventButton::Left,
        });
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: b });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: b,
            button: PointerEventButton::Left,
        });
        // A native click/selection no longer changes publication or autoscroll.
        ctrl(&app, "с");
        let copied = paste(&probe);
        assert!(copied.contains('\n'));
        assert!(
            original.starts_with(&copied),
            "native drag exact prefix, not synthesized row text: {copied:?}"
        );
        click(&app, "ConsolePageView::input");
        ctrl(&app, "ф");
        ctrl(&app, "с");
        assert_eq!(
            paste(&probe),
            original.as_str(),
            "native whole multi-line/Unicode copy exact, duplicates retained"
        );
        click(&app, "ConsolePageView::input");
        ctrl(&app, "a");
        let frozen = m.get_display_text();
        m.set_lines(slint::ModelRc::new(slint::VecModel::from(vec![
            "[main/WARN]: newer during selection".into(),
        ])));
        m.set_line_count(1);
        m.invoke_present();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
        for _ in 0..4 {
            turn().await;
        }
        presented(&app, 1).await;
        assert_eq!(m.get_display_text(), "[main/WARN]: newer during selection");
        ctrl(&app, "c");
        assert_eq!(
            paste(&probe),
            frozen.as_str(),
            "append cannot reset native selection"
        );
        same_bounds(&e(&app, "Console::output"), p, s);
        let revision = m.get_display_revision();
        m.set_following(false);
        click(&app, "Console::follow");
        published_after(&app, revision).await;
        presented(&app, 1).await;
        assert_eq!(m.get_display_text(), "[main/WARN]: newer during selection");
        assert_eq!(m.get_display_tones().row_data(0).unwrap(), "warn");
        click(&app, "ConsolePageView::input");
        let before = m.get_display_text();
        key(app.window(), "cannot edit");
        key(app.window(), Key::Backspace);
        key(app.window(), Key::Return);
        ctrl(&app, "ч");
        ctrl(&app, "м");
        assert_eq!(
            m.get_display_text(),
            before,
            "read-only output cannot cut/paste/delete/send"
        );
        m.invoke_clear();
        assert!(m.get_display_text().is_empty());
        assert!(m.get_following());
        // Fresh target/search reset invalidates the snapshot/selection immediately.
        m.set_display_text("old target secret".into());
        m.invoke_reset_output();
        assert!(m.get_display_text().is_empty());
        let started = Instant::now();
        gallery::show(&app, "console-reference-long", "en", false).unwrap();
        presented(&app, 8000).await;
        let measured = e(&app, "SelectableConsole::probe")
            .accessible_label()
            .unwrap();
        assert_eq!(
            measured
                .split(';')
                .next_back()
                .unwrap()
                .parse::<f32>()
                .unwrap(),
            160000.
        );
        assert!(ElementHandle::find_by_element_id(&app, "SelectableConsole::tone").count() <= 200);
        let inputs =
            ElementHandle::find_by_element_id(&app, "ConsolePageView::input").collect::<Vec<_>>();
        assert!(
            !inputs.is_empty() && inputs.len() <= 3,
            "only near-viewport native pages exist"
        );
        for input in &inputs {
            assert!(input.size().height <= 4000.);
            assert!(input.accessible_value().unwrap().len() <= console_presentation::PAGE_BYTES);
        }
        assert_eq!(m.get_pages().row_count(), 40);
        assert_eq!(m.get_visual_rows(), 8000);
        eprintln!(
            "8000-line real-font console projection+native preferred layout {:?}; {} UTF8 bytes",
            started.elapsed(),
            m.get_display_text().len()
        );
        app.hide().unwrap();
        bounded_console_action_hints().await;
        paged_unicode_selection_global_navigation_and_unfiltered_frozen_copy().await;
        live_fixture_ids_advance_independently_of_frozen_projection().await;
        follow_off_is_live_and_preserves_identity_anchor().await;
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
