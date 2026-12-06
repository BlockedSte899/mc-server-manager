//! Real headless native input/clipboard; no OS clipboard or GUI launch.
#[path = "../../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::time::{Duration, Instant};
slint::slint! { export component PasteTarget inherits Window { in-out property<string> text; public function focus-input(){input.focus();} public function seed-clipboard(){input.focus();input.select-all();input.copy();} input:=TextInput {text<=>root.text;single-line:false;} } }
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn ctrl(app: &AppWindow, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn focus_output(app: &AppWindow, output_id: &str) -> ElementHandle {
    let output = e(app, output_id);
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
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(());
    })
    .unwrap();
    rx.await.unwrap();
}
async fn wait(condition: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !condition() {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        turn().await;
        assert!(Instant::now() < end, "publication timeout");
    }
}
fn paste(target: &PasteTarget) -> String {
    target.set_text("".into());
    target.show().unwrap();
    target.invoke_focus_input();
    for (pressed, text) in [
        (true, Key::Control.into()),
        (true, "v".into()),
        (false, "v".into()),
        (false, Key::Control.into()),
    ] {
        target.window().dispatch_event(if pressed {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    }
    let result = target.get_text().to_string();
    target.hide().unwrap();
    result
}
fn set_console(app: &AppWindow, first: usize, end: usize) {
    let m = app.global::<ConsoleModel>();
    let rows = (first..end)
        .map(|i| slint::SharedString::from(format!("[INFO] record {i} Ω Привет 🦀")))
        .collect::<Vec<_>>();
    m.set_source_row_ids(gallery::list(
        (first..end).map(|i| i.to_string().into()).collect(),
    ));
    m.set_source_lines(gallery::list(rows.clone()));
    m.set_lines(gallery::list(rows));
    m.set_line_count((end - first) as i32);
    m.invoke_present();
}
fn wheel_console_to(app: &AppWindow, y: f32) {
    let output = e(app, "Console::output");
    let origin = output.absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(origin.x + 30., origin.y + 30.),
        delta_x: 0.,
        delta_y: y - app.global::<ConsoleModel>().get_viewport_y(),
    });
    assert_eq!(app.global::<ConsoleModel>().get_viewport_y(), y);
}
// Each scenario is called by its own integration binary: Slint's backend is
// process-global, even when Rust's test harness runs on separate threads.
async fn pause() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(200), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}

#[allow(dead_code)]
pub fn original_native_selection_after_offscreen_wheel_and_eviction() {
    original_native_selection_with_font("dejavu");
}

#[allow(dead_code)]
pub fn original_native_selection_with_font(code_font: &str) {
    let code_font = code_font.to_owned();
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = completed.clone();
    slint::spawn_local(async move {
        // Separate fresh windows: Copy/paste legitimately changes focus. Never
        // paste, refocus, reselect or navigate the caret during a tested flow.
        macro_rules! scenario {
            ($model:ty, $preset:literal, $output:literal, $count:expr, $first:expr) => {{
                let app = AppWindow::new().unwrap();
                assert!(font_view::apply_startup(&app, "system", &code_font));
                gallery::wire_view_only(&app);
                gallery::show(&app, $preset, "en", false).unwrap();
                let _console = console_presentation::connect(&app).unwrap();
                let _logs = console_presentation::connect_logs(&app).unwrap();
                let target = PasteTarget::new().unwrap();
                let sentinel = format!("PRIVATE sentinel {} {}", $preset, $first);
                target.set_text(sentinel.clone().into());
                target.show().unwrap();
                target.invoke_seed_clipboard();
                target.hide().unwrap();
                app.show().unwrap();
                app.window().set_size(if $count == 600 {
                    slint::LogicalSize::new(940., 620.)
                } else {
                    slint::LogicalSize::new(1280., 820.)
                });
                let m = app.global::<$model>();
                m.set_source_server(app.global::<ServerView>().get_server_id());
                let publish = |first: usize| {
                    let rows = (first..first + $count)
                        .map(|i| format!("[INFO] anchor record {i} Ω").into())
                        .collect::<Vec<slint::SharedString>>();
                    m.set_source_row_ids(gallery::list(
                        (first..first + $count)
                            .map(|i| i.to_string().into())
                            .collect(),
                    ));
                    m.set_source_lines(gallery::list(rows.clone()));
                    m.set_lines(gallery::list(rows));
                    m.invoke_present();
                };
                publish(0);
                let deadline = Instant::now() + Duration::from_secs(10);
                while m.get_display_count() != $count as i32 {
                    pause().await;
                    assert!(Instant::now() < deadline);
                }
                m.set_following(false);
                let scroll = e(&app, "SelectableConsole::scroll");
                scroll.scroll(0., 200000.);
                pause().await;
                let native = e(&app, "ConsolePageView::input");
                let measured = e(&app, "ConsolePageView::metrics-probe")
                    .accessible_label()
                    .unwrap();
                let parts = measured.split(';').collect::<Vec<_>>();
                let rows = parts[0].parse::<f32>().unwrap();
                let height = parts[1].parse::<f32>().unwrap();
                assert!(
                    (height - rows * 20.).abs() < 0.05,
                    "{code_font}: actual native page height {height}/{rows}"
                );
                assert_eq!(parts[2], services::fonts::code_family(&code_font));
                let original = native.accessible_value().unwrap();
                assert_eq!(original.len(), 5489);
                assert!(original.starts_with("[INFO] anchor record 0 Ω\n"));
                assert!(original.ends_with("[INFO] anchor record 199 Ω"));
                // MCP click_element(output) uses this same public center click,
                // not the offscreen center of the 4000px native page.
                e(&app, $output)
                    .single_click(PointerEventButton::Left)
                    .await;
                ctrl(&app, "a");
                pause().await;
                assert_eq!(m.get_pinned_page(), 0);
                assert!(m.get_viewport_y() < -3000., "CtrlA native caret reveal");
                scroll.scroll(0., -4200.);
                pause().await;
                assert!(m.get_viewport_y() < -7000.);
                let rev = m.get_display_revision();
                publish($first);
                let deadline = Instant::now() + Duration::from_secs(10);
                while m.get_display_revision() == rev {
                    pause().await;
                    assert!(Instant::now() < deadline);
                }
                assert_eq!(m.get_visual_rows(), $count as i32 + 200);
                assert_eq!(native.accessible_value().unwrap(), original);
                scroll.scroll(0., 200000.);
                pause().await;
                assert_eq!(m.get_viewport_y(), 0.);
                // Cached handle must still be alive; no replacement is used for Copy.
                assert_eq!(
                    native.absolute_position().y,
                    e(&app, "ConsolePageView::input").absolute_position().y
                );
                assert_eq!(native.accessible_value().unwrap(), original);
                let rev = m.get_display_revision();
                publish($first + 1);
                let deadline = Instant::now() + Duration::from_secs(10);
                while m.get_display_revision() == rev {
                    pause().await;
                    assert!(Instant::now() < deadline);
                }
                pause().await;
                assert_eq!(m.get_viewport_y(), 0.);
                // FIRST and ONLY Copy in this flow, before any paste-window focus.
                // A lost selection cannot pass via a previous clipboard result.
                ctrl(&app, "c");
                // AFTER the original Copy, explicitly move focus away while the
                // pin is offscreen again. Another publication must not steal it.
                scroll.scroll(0., -4200.);
                pause().await;
                let refreshes = std::rc::Rc::new(std::cell::Cell::new(0));
                if $count == 8000 {
                    e(&app, "Console::command")
                        .single_click(PointerEventButton::Left)
                        .await;
                } else {
                    let calls = refreshes.clone();
                    app.global::<LogsModel>()
                        .on_refresh(move || calls.set(calls.get() + 1));
                    e(&app, "LogsTab::refresh")
                        .single_click(PointerEventButton::Left)
                        .await;
                    assert_eq!(refreshes.get(), 1);
                }
                let rev = m.get_display_revision();
                publish($first + 2);
                let deadline = Instant::now() + Duration::from_secs(10);
                while m.get_display_revision() == rev {
                    pause().await;
                    assert!(Instant::now() < deadline);
                }
                pause().await;
                if $count == 8000 {
                    key(&app, "z");
                    assert_eq!(app.global::<ConsoleModel>().get_command(), "z");
                    assert_eq!(m.get_pinned_page(), -1);
                } else {
                    key(&app, " ");
                    assert_eq!(
                        refreshes.get(),
                        1,
                        "pointer Refresh does not arm Space repetition"
                    );
                    e(&app, "LogsTab::refresh").invoke_accessible_default_action();
                    assert_eq!(
                        refreshes.get(),
                        2,
                        "explicit accessibility activation retains native selection"
                    );
                    key(&app, " ");
                    assert_eq!(
                        refreshes.get(),
                        3,
                        "explicit activation rearms deliberate keyboard use"
                    );
                }
                let copied = paste(&target);
                assert_ne!(copied, sentinel, "original input did not Copy");
                assert_eq!(copied, original.as_str(), "{} first={}", $preset, $first);
                println!(
                    "EXACT_SELECTION_PASS {} first={} bytes={} then_external_focus=PASS",
                    $preset,
                    $first,
                    copied.len()
                );
                app.hide().unwrap();
            }};
        }
        scenario!(
            ConsoleModel,
            "console-reference",
            "Console::output",
            8000,
            200
        );
        scenario!(LogsModel, "logs-reference", "LogsTab::output", 600, 200);
        scenario!(
            ConsoleModel,
            "console-reference",
            "Console::output",
            8000,
            20000
        );
        scenario!(LogsModel, "logs-reference", "LogsTab::output", 600, 20000);
        finished.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get(), "all four selection flows must complete");
}

#[allow(dead_code)]
pub fn viewport_identity_anchor_below_detached_pin_console_and_logs() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = completed.clone();
    slint::spawn_local(async move {
        let app = AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        gallery::show(&app, "console-reference", "en", false).unwrap();
        let _console = console_presentation::connect(&app).unwrap();
        let _logs = console_presentation::connect_logs(&app).unwrap();
        let paste_target = PasteTarget::new().unwrap();
        // Seed a DISTINCT private clipboard value before focusing the app. A
        // later no-op Copy must not pass by re-pasting a prior successful Copy.
        paste_target.set_text("clipboard sentinel, not the selected page".into());
        paste_target.show().unwrap();
        paste_target.invoke_seed_clipboard();
        paste_target.hide().unwrap();
        app.show().unwrap();
        let m = app.global::<ConsoleModel>();
        set_console(&app, 0, 8000);
        wait(|| m.get_display_count() == 8000).await;
        m.set_following(false);
        m.set_viewport_y(0.);
        turn().await;
        let native = focus_output(&app, "Console::output");
        ctrl(&app, "a");
        let original = native.accessible_value().unwrap();
        // Read the original native layout, but deliberately do not flush the
        // deferred revision: a subsequent wheel must own its current position.
        let _ = native.size();
        turn().await;
        assert_eq!(m.get_pinned_page(), 0);
        let rev = m.get_display_revision();
        set_console(&app, 200, 8200);
        wait(|| m.get_display_revision() != rev).await;
        // Pin0..199 stays ahead of live200..8199. Inside the pin: no movement.
        wheel_console_to(&app, -215.);
        turn().await;
        assert_eq!(m.get_viewport_y(), -215., "pin scroll before publication");
        let rev = m.get_display_revision();
        set_console(&app, 201, 8201);
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(
            m.get_viewport_y(),
            -215.,
            "publication={} compensation={}",
            m.get_publication_y(),
            m.get_removed_visual_rows()
        );
        assert_eq!(m.get_removed_visual_rows(), 0);
        // Below pin, visible ID501 at visual row500, 7px within the row.
        m.set_viewport_y(-(8. + 500. * 20. + 7.));
        turn().await;
        let rev = m.get_display_revision();
        set_console(&app, 202, 8202);
        // Move during the worker interval: delivery must use CURRENT viewport.
        wheel_console_to(&app, -(8. + 510. * 20. + 7.));
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(m.get_removed_visual_rows(), 1);
        assert_eq!(m.get_viewport_y(), -(8. + 509. * 20. + 7.));
        assert_eq!(m.get_display_row_ids().row_data(509).unwrap(), "511");
        // Boundary live head is evicted: clamp to successor ID203, not old pin.
        m.set_viewport_y(-(8. + 200. * 20. + 7.));
        turn().await;
        let rev = m.get_display_revision();
        set_console(&app, 203, 8203);
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(m.get_viewport_y(), -(8. + 200. * 20. + 7.));
        assert_eq!(m.get_display_row_ids().row_data(200).unwrap(), "203");
        // Entire old live range disappears: boundary immediately after the pin.
        m.set_viewport_y(-(8. + 500. * 20. + 7.));
        turn().await;
        let rev = m.get_display_revision();
        set_console(&app, 20000, 28000);
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(m.get_viewport_y(), -(8. + 200. * 20. + 7.));
        assert_eq!(native.accessible_value().unwrap(), original);
        assert!(m.get_pages().row_count() <= 41);
        assert_eq!(m.get_visual_rows(), 8200);
        assert!(
            ElementHandle::find_by_element_id(&app, "ConsolePageView::input").any(|p| p
                .accessible_value()
                .is_some_and(|v| v.starts_with("[INFO] record 20000 Ω")))
        );
        let output = e(&app, "Console::output");
        m.set_viewport_y(-(8200. * 20. + 16. - output.size().height + 2.));
        turn().await;
        assert!(
            ElementHandle::find_by_element_id(&app, "ConsolePageView::input").any(|p| p
                .accessible_value()
                .is_some_and(|v| v.ends_with("record 27999 Ω Привет 🦀")))
        );
        // CtrlA's caret was already at this End geometry. An actual Shift+End
        // must nevertheless reveal it after scrolling; Point equality is NOT
        // a valid way to distinguish navigation from layout. Keep the anchor
        // with Shift so this also verifies original CtrlA selection survives.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(&app, Key::End);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        turn().await;
        assert!(
            m.get_viewport_y() > -4008. && m.get_viewport_y() < -3000.,
            "native End y={} pin={} follow={}",
            m.get_viewport_y(),
            m.get_pinned_page(),
            m.get_following()
        );
        assert_eq!(native.accessible_value().unwrap(), original);
        // Copy BEFORE focusing the separate paste window: that window's native
        // focus legitimately blurs the app. No refocus or selection transfer.
        ctrl(&app, "c");
        assert_eq!(paste(&paste_target), original.as_str());
        // Shrinking extent: whether native extent clamping runs before or after
        // revision, an evicted anchor clamps AFTER pin, not to bottom/into pin.
        m.set_viewport_y(-(8. + 500. * 20. + 7.));
        turn().await;
        let rev = m.get_display_revision();
        set_console(&app, 40000, 40200);
        wait(|| m.get_display_revision() != rev && m.get_display_count() == 200).await;
        turn().await;
        assert_eq!(m.get_viewport_y(), -(8. + 200. * 20. + 7.));
        assert_eq!(m.get_display_row_ids().row_data(200).unwrap(), "40000");
        assert_eq!(native.accessible_value().unwrap(), original);
        m.set_following(true);
        wait(|| m.get_pinned_page() == -1).await;
        let rev = m.get_display_revision();
        set_console(&app, 40001, 48001);
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        // The completed scenario reaches this assertion now. Follow's changed
        // bottom handler is deferred; wait for that observable result, not just
        // the worker revision that precedes the Slint change-handler pass.
        wait(|| m.get_viewport_y() < -150000.).await;
        let console_y = m.get_viewport_y();
        assert!(console_y < -150000.);

        app.global::<ServerView>().set_active_tab("logs".into());
        let l = app.global::<LogsModel>();
        l.set_source_server(app.global::<ServerView>().get_server_id());
        let publish = |first: usize| {
            // Duplicate text, unique IDs: matching text would be incorrect.
            let rows = vec![slint::SharedString::from("[INFO] duplicate Ω"); 600];
            l.set_source_row_ids(gallery::list(
                (first..first + 600)
                    .map(|i| format!("log:{i}").into())
                    .collect(),
            ));
            l.set_source_lines(gallery::list(rows.clone()));
            l.set_lines(gallery::list(rows));
            l.invoke_present();
        };
        publish(0);
        wait(|| l.get_display_count() == 600).await;
        l.set_following(false);
        l.set_viewport_y(0.);
        turn().await;
        let logs_native = focus_output(&app, "LogsTab::output");
        let logs_original = logs_native.accessible_value().unwrap();
        let rev = l.get_display_revision();
        publish(200);
        wait(|| l.get_display_revision() != rev).await;
        l.set_viewport_y(-(8. + 300. * 20. + 11.));
        turn().await;
        let rev = l.get_display_revision();
        publish(201);
        wait(|| l.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(l.get_viewport_y(), -(8. + 299. * 20. + 11.));
        assert_eq!(l.get_display_row_ids().row_data(299).unwrap(), "log:300");
        assert_eq!(logs_native.accessible_value().unwrap(), logs_original);
        assert_eq!(m.get_viewport_y(), console_y);
        assert_eq!(m.get_display_count(), 8000);
        // Continuation identity (including a source ID resembling the public
        // display suffix) must not collide. Duplicate messages remain distinct.
        app.global::<ServerView>().set_active_tab("console".into());
        m.invoke_reset_output();
        let rows = vec![
            slint::SharedString::from("pin"),
            "Ж".repeat(2050).into(),
            "duplicate".into(),
            "duplicate".into(),
        ];
        let ids = vec!["pin".into(), "a".into(), "a:fragment:1".into(), "b".into()];
        m.set_source_lines(gallery::list(rows.clone()));
        m.set_lines(gallery::list(rows));
        m.set_source_row_ids(gallery::list(ids));
        m.invoke_present();
        wait(|| m.get_display_count() == 4).await;
        // Enough extent for a fragment to be at viewport top.
        let mut rows = m.get_source_lines().iter().collect::<Vec<_>>();
        let mut ids = m.get_source_row_ids().iter().collect::<Vec<_>>();
        for i in 0..100 {
            rows.push("duplicate".into());
            ids.push(format!("extra:{i}").into());
        }
        m.set_source_lines(gallery::list(rows.clone()));
        m.set_lines(gallery::list(rows.clone()));
        m.set_source_row_ids(gallery::list(ids.clone()));
        m.invoke_present();
        wait(|| m.get_display_count() == 104).await;
        m.set_following(false);
        m.set_viewport_y(0.);
        turn().await;
        focus_output(&app, "Console::output"); // pins only the first normal row
        m.set_viewport_y(-(8. + 4. * 20. + 9.));
        turn().await;
        let rev = m.get_display_revision();
        rows.remove(1);
        ids.remove(1); // remove all three UTF8 fragments of a
        m.set_source_lines(gallery::list(rows.clone()));
        m.set_lines(gallery::list(rows));
        m.set_source_row_ids(gallery::list(ids));
        m.invoke_present();
        wait(|| m.get_display_revision() != rev).await;
        turn().await;
        assert_eq!(m.get_removed_visual_rows(), 3);
        assert_eq!(m.get_viewport_y(), -(8. + 20. + 9.));
        assert_eq!(m.get_display_row_ids().row_data(1).unwrap(), "a:fragment:1");
        app.hide().unwrap();
        finished.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(
        completed.get(),
        "the entire identity-anchor scenario must complete"
    );
}

#[allow(dead_code)]
pub fn focused_live_page_pin_tail_eviction_and_independent_shared_logs() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = completed.clone();
    slint::spawn_local(async move {
        let app = AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        gallery::show(&app, "console-reference", "en", false).unwrap();
        let _console = console_presentation::connect(&app).unwrap();
        let _logs = console_presentation::connect_logs(&app).unwrap();
        let paste_target = PasteTarget::new().unwrap();
        app.show().unwrap();
        let m = app.global::<ConsoleModel>();
        set_console(&app, 0, 199);
        wait(|| m.get_display_count() == 199).await;
        // Mere native click, no CtrlA, with Follow still ON.
        focus_output(&app, "Console::output");
        assert!(m.get_following());
        let pinned = m.get_pinned_page();
        assert!(pinned >= 0);
        let native = e(&app, "ConsolePageView::input");
        let old = native.accessible_value().unwrap();
        set_console(&app, 0, 202);
        wait(|| m.get_display_count() == 202).await;
        assert_eq!(native.accessible_value().unwrap(), old);
        assert!(m
            .get_pages()
            .iter()
            .any(|p| p.text.contains("record 201 Ω")));
        assert!(
            ElementHandle::find_by_element_id(&app, "ConsolePageView::input").any(|p| p
                .accessible_value()
                .is_some_and(|v| v.contains("record 201 Ω")))
        );
        // Native all/copy in original instance remains exact while new data is
        // published elsewhere. No refocus or hidden clone receives selection.
        ctrl(&app, "ф");
        ctrl(&app, "с");
        assert_eq!(paste(&paste_target), old.as_str());
        m.set_following(false);
        let revision = m.get_display_revision();
        set_console(&app, 1, 8001);
        wait(|| m.get_display_revision() != revision).await;
        ctrl(&app, "c");
        assert_eq!(paste(&paste_target), old.as_str());
        let revision = m.get_display_revision();
        set_console(&app, 8000, 16000);
        wait(|| m.get_display_revision() != revision).await;
        assert_eq!(native.accessible_value().unwrap(), old);
        ctrl(&app, "c");
        assert_eq!(paste(&paste_target), old.as_str());
        assert!(m.get_pages().row_count() <= 42);
        assert!(m.get_visual_rows() <= 8200);
        assert!(m
            .get_pages()
            .iter()
            .any(|p| p.text.ends_with("record 15999 Ω Привет 🦀")));
        m.invoke_copy_all();
        let latest = paste(&paste_target);
        assert!(latest.starts_with("[INFO] record 8000 Ω"));
        assert!(latest.ends_with("record 15999 Ω Привет 🦀"));
        assert_eq!(latest.lines().count(), 8000);
        // A selected old page may be offscreen, but the user can scroll to the
        // new tail without command focus and without losing the pin's selection.
        m.set_viewport_y(-1_000_000.);
        turn().await;
        assert!(ElementHandle::find_by_element_id(&app, "ConsolePageView::input").count() <= 4);
        m.set_following(true);
        wait(|| m.get_pinned_page() == -1).await;
        m.set_command("do-not-send Привет".into());
        m.set_query("keep this query".into());
        let command = m.get_command();
        let query = m.get_query();
        let source = m.get_source_lines();
        app.global::<ServerView>().set_active_tab("logs".into());
        let l = app.global::<LogsModel>();
        l.set_source_server(app.global::<ServerView>().get_server_id());
        let rows = (0..600)
            .map(|i| {
                slint::SharedString::from(if i < 4 {
                    format!("plain {i}")
                } else if i == 199 {
                    "[WARN] deliberate".into()
                } else if i == 200 {
                    "[ERROR] deliberate".into()
                } else {
                    format!("[INFO] log {i} Ω")
                })
            })
            .collect::<Vec<_>>();
        l.set_source_row_ids(gallery::list(
            (0..600).map(|i| format!("log:{i}").into()).collect(),
        ));
        l.set_source_lines(gallery::list(rows.clone()));
        l.set_lines(gallery::list(rows));
        wait(|| l.get_display_count() == 600).await;
        for (lang, light, w, h) in [("en", false, 1280., 820.), ("ru", true, 940., 620.)] {
            app.global::<SettingsModel>().set_lang(lang.into());
            gallery::palette(&app, light);
            app.window().set_size(slint::LogicalSize::new(w, h));
            for id in ["LogsTab::follow", "LogsTab::copy", "LogsTab::refresh"] {
                assert_eq!(e(&app, id).size(), slint::LogicalSize::new(34., 34.));
            }
            l.set_following(false);
            l.set_viewport_y(0.);
            turn().await;
            let paints = ElementHandle::find_by_element_id(&app, "SelectableConsole::paint-probe")
                .filter_map(|p| p.accessible_label())
                .collect::<Vec<_>>();
            assert!(paints.iter().any(|p| p.starts_with(';')));
            assert!(paints.iter().any(|p| p.starts_with("info;")));
            for p in paints {
                if p.starts_with(';') || p.starts_with("info;") {
                    assert_eq!(
                        p.split(';').nth(1),
                        Some("0"),
                        "neutral/INFO backgrounds must be identically transparent: {p}"
                    );
                }
            }
        }
        focus_output(&app, "LogsTab::output");
        ctrl(&app, "a");
        let frozen = e(&app, "ConsolePageView::input")
            .accessible_value()
            .unwrap();
        let revision = l.get_display_revision();
        let mut rows = l.get_source_lines().iter().collect::<Vec<_>>();
        rows.push("[INFO] new logs tail".into());
        let mut ids = l.get_source_row_ids().iter().collect::<Vec<_>>();
        ids.push("log:600".into());
        l.set_source_row_ids(gallery::list(ids));
        l.set_source_lines(gallery::list(rows.clone()));
        l.set_lines(gallery::list(rows));
        wait(|| l.get_display_revision() != revision).await;
        ctrl(&app, "c");
        assert_eq!(paste(&paste_target), frozen.as_str());
        l.invoke_copy_all();
        let copied = paste(&paste_target);
        assert!(copied.ends_with("[INFO] new logs tail"));
        assert_eq!(copied.lines().count(), 601);
        assert_eq!(m.get_command(), command);
        assert_eq!(m.get_query(), query);
        assert_eq!(
            m.get_source_lines().iter().collect::<Vec<_>>(),
            source.iter().collect::<Vec<_>>()
        );
        l.invoke_reset_output();
        assert!(l.get_pages().row_count() == 0);
        assert_eq!(m.get_display_count(), 8000);
        app.hide().unwrap();
        finished.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(
        completed.get(),
        "the entire live-pin scenario must complete"
    );
}
