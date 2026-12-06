//! One exact testing backend per binary; real native controls, no GUI/HTTP/Java.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn move_to(app: &AppWindow, x: f32, y: f32) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
}
fn hover(app: &AppWindow, id: &str) {
    let b = e(app, id);
    let p = b.absolute_position();
    let s = b.size();
    move_to(app, p.x + s.width / 2., p.y + s.height / 2.);
}
fn click(app: &AppWindow, id: &str) {
    hover(app, id);
    let b = e(app, id);
    let p = b.absolute_position();
    let s = b.size();
    let position = slint::LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, condition: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < end, "timeout {why}");
        turn().await;
    }
}
fn bounded(app: &AppWindow, id: &str, w: f32, h: f32) {
    let b = e(app, id);
    let p = b.absolute_position();
    let s = b.size();
    assert!(
        p.x >= 0.
            && p.y >= 0.
            && s.width > 0.
            && s.height > 0.
            && p.x + s.width <= w + 0.1
            && p.y + s.height <= h + 0.1,
        "{id}: {p:?} {s:?} in {w}x{h}"
    );
}
async fn players() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    gallery::show(&app, "players-reference", "en", false).unwrap();
    gallery::wire_players_demo(&app);
    for lang in ["en", "ru"] {
        for (w, h) in [(1280., 820.), (940., 620.)] {
            gallery::show(&app, "players-reference", lang, false).unwrap();
            app.window().set_size(slint::LogicalSize::new(w, h));
            for (tab, page) in [
                ("online", "online"),
                ("ops", "ops"),
                ("whitelist", "whitelist"),
                ("banned", "banned"),
                ("ips", "ips"),
            ] {
                let id = format!("PlayersTab::{tab}-tab");
                bounded(&app, &id, w, h);
                click(&app, &id);
                let track = e(&app, "PlayersTab::navigation");
                let refresh = e(&app, "PlayersTab::refresh");
                assert!(
                    (track.absolute_position().x + track.size().width / 2. - w / 2.).abs() < 0.1,
                    "Players track centers on whole interface"
                );
                assert!(
                    track.absolute_position().x + track.size().width + 8.
                        <= refresh.absolute_position().x
                );
                assert_eq!(app.global::<PlayersModel>().get_active_page(), page);
                bounded(&app, "PlayersTab::refresh", w, h);
                assert_eq!(
                    e(&app, "PlayersTab::refresh").size(),
                    slint::LogicalSize::new(34., 34.)
                );
                bounded(&app, "OnlinePlayerRow::name", w, h);
                if page != "online" {
                    bounded(&app, "PlayersTab::add", w, h);
                    bounded(&app, "PlayersTab::from-players", w, h);
                    click(&app, "PlayersTab::from-players");
                    assert!(app.global::<PlayersModel>().get_picker_open());
                    for id in ["picker-search", "picker-close", "picker-list"] {
                        bounded(&app, &format!("PlayersTab::{id}"), w, h);
                    }
                    click(&app, "PlayersTab::picker-search");
                    key(&app, Key::Escape);
                    assert!(
                        !app.global::<PlayersModel>().get_picker_open(),
                        "Escape from native search closes picker"
                    );
                }
            }
        }
    }
    let p = app.global::<PlayersModel>();
    gallery::show(&app, "players-reference-long", "en", false).unwrap();
    click(&app, "PlayersTab::whitelist-tab");
    assert_eq!(p.get_entry_count(), 320);
    assert_eq!(p.get_page_count(), 10);
    for page in 0..10 {
        assert_eq!(p.get_page_index(), page);
        assert_eq!(p.get_page_rows().row_count(), 32);
        if page < 9 {
            click(&app, "PlayersTab::next");
        }
    }
    assert_eq!(p.get_page_rows().row_data(31).unwrap().name, "Gallery0319");
    p.invoke_navigate(1);
    assert_eq!(p.get_page_index(), 9);
    let original_cache = p.get_usercache();
    p.set_usercache(gallery::list(
        (0..10000)
            .map(|i| format!("Known{i:05}").into())
            .chain(["bad/name".into(), "gallery0319".into()])
            .collect(),
    ));
    click(&app, "PlayersTab::from-players");
    let requested = players_presentation::project(&app, |_| None);
    assert!(
        requested.len() <= 64
            && requested
                .iter()
                .all(|n| services::server::players::is_valid_name(n))
    );
    assert_eq!(p.get_picker_count(), 10320);
    assert_eq!(p.get_picker_rows().row_count(), 32);
    p.set_picker_index(i32::MAX);
    players_presentation::project(&app, |_| None);
    assert_eq!(
        p.get_picker_rows().iter().last().unwrap().name,
        "Known09999"
    );
    p.set_usercache(original_cache);
    p.invoke_search_players("0319".into());
    assert_eq!(p.get_picker_count(), 1);
    click(&app, "PlayersTab::choose");
    assert_eq!(p.get_whitelist_name(), "Gallery0319");
    assert!(!p.get_picker_open());
    // Safe fixture acknowledges only in memory; error retains draft.
    p.invoke_input_edited("whitelist".into(), "NewPlayer".into());
    click(&app, "PlayersTab::add");
    assert!(p.get_busy());
    let count = p.get_whitelist().row_count();
    click(&app, "PlayersTab::add");
    until("synthetic add", || !p.get_busy()).await;
    assert_eq!(p.get_whitelist().row_count(), count + 1);
    assert_eq!(p.get_whitelist_name(), "");
    p.invoke_input_edited("whitelist".into(), "FailFixture".into());
    click(&app, "PlayersTab::add");
    until("synthetic failure", || !p.get_busy()).await;
    assert_eq!(p.get_whitelist_name(), "FailFixture");
    assert!(!p.get_error().is_empty());
    p.set_error("".into());
    p.invoke_input_edited("whitelist".into(), "OldEdit".into());
    click(&app, "PlayersTab::add");
    p.invoke_input_edited("whitelist".into(), "NewerEdit".into());
    until("newer draft", || !p.get_busy()).await;
    assert_eq!(p.get_whitelist_name(), "NewerEdit");
    // Refresh retains rows and stable header/list geometry; no Loading label.
    let refresh = e(&app, "PlayersTab::refresh");
    let rp = refresh.absolute_position();
    let rs = refresh.size();
    let body = e(&app, "PlayersTab::body");
    let bp = body.absolute_position();
    let bs = body.size();
    let before = p.get_page_rows().row_count();
    click(&app, "PlayersTab::refresh");
    assert!(p.get_refreshing());
    assert_eq!(p.get_page_rows().row_count(), before);
    assert_eq!(e(&app, "PlayersTab::refresh").absolute_position(), rp);
    assert_eq!(e(&app, "PlayersTab::refresh").size(), rs);
    assert_eq!(e(&app, "PlayersTab::body").absolute_position(), bp);
    assert_eq!(e(&app, "PlayersTab::body").size(), bs);
    until("refresh completion", || !p.get_refreshing()).await;
    // Row action captures target; modal blocks repeat/destructive accidental default.
    click(&app, "OnlinePlayerRow::remove");
    bounded(&app, "ConfirmDialog::cancel", 940., 620.);
    click(&app, "ConfirmDialog::cancel");
    assert!(!p.get_busy());
    click(&app, "OnlinePlayerRow::remove");
    click(&app, "ConfirmDialog::confirm");
    until("synthetic remove", || !p.get_busy()).await;
    click(&app, "PlayersTab::ips-tab");
    assert!(p.get_page_rows().iter().all(|r| r.placeholder));
    p.invoke_input_edited("ip".into(), "::1\nstop".into());
    click(&app, "PlayersTab::add");
    click(&app, "ConfirmDialog::confirm");
    assert!(!p.get_busy());
    assert_eq!(p.get_ip_target(), "::1\nstop");
    p.set_error("".into());
    p.invoke_input_edited("ip".into(), "2001:db8::123".into());
    click(&app, "PlayersTab::add");
    click(&app, "ConfirmDialog::confirm");
    until("synthetic IPv6", || !p.get_busy()).await;
    assert!(p.get_banned_ips().iter().any(|s| s == "2001:db8::123"));
    click(&app, "PlayersTab::from-players");
    assert_eq!(p.get_picker_count(), p.get_online().row_count() as i32);
    p.invoke_search_players("Gallery0000".into());
    click(&app, "PlayersTab::choose");
    click(&app, "ConfirmDialog::confirm");
    until("synthetic online IP", || !p.get_busy()).await;
    assert!(p.get_banned_ips().iter().any(|s| s == "198.51.100.42"));
    for preset in [
        "players-reference-empty",
        "players-reference-stopped",
        "players-reference-proxy",
    ] {
        gallery::show(&app, preset, "ru", false).unwrap();
        for tab in ["online", "ops", "whitelist", "banned", "ips"] {
            let id = format!("PlayersTab::{tab}-tab");
            bounded(&app, &id, 940., 620.);
        }
        if preset.ends_with("stopped") {
            click(&app, "PlayersTab::whitelist-tab");
            assert_eq!(e(&app, "PlayersTab::add").accessible_enabled(), Some(false));
        }
        if preset.ends_with("proxy") {
            assert_eq!(
                e(&app, "PlayersTab::ips-tab").accessible_enabled(),
                Some(false)
            );
            bounded(&app, "PlayersTab::command", 940., 620.);
        }
    }
    app.hide().unwrap();
}
async fn hints() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    for (preset, prefix, actions) in [
        (
            "console-reference",
            "Console",
            &["follow", "copy-all", "clear"][..],
        ),
        (
            "logs-reference",
            "LogsTab",
            &["follow", "copy", "refresh"][..],
        ),
    ] {
        gallery::show(&app, preset, "en", false).unwrap();
        // Production presentation installs the actual transient native Copy bridge.
        let _projection = if prefix == "Console" {
            console_presentation::connect(&app)
        } else {
            None
        };
        let _logs = if prefix == "LogsTab" {
            Some(gallery::wire_logs_demo(&app, false))
        } else {
            None
        };
        let clears = Rc::new(Cell::new(0));
        let cleared = clears.clone();
        let weak = app.as_weak();
        app.global::<ConsoleModel>().on_clear(move || {
            cleared.set(cleared.get() + 1);
            if let Some(app) = weak.upgrade() {
                app.global::<ConsoleModel>().invoke_reset_output();
            }
        });
        let hint = format!("{prefix}::action-hint");
        for action in actions {
            let id = format!("{prefix}::{action}");
            // A pointer leaves and genuinely re-enters: discovery must still work.
            move_to(&app, 0., 0.);
            hover(&app, &id);
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_some(),
                "hover {id}"
            );
            click(&app, &id);
            for _ in 0..4 {
                turn().await;
            }
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_none(),
                "activation must dismiss {id}, even after deferred focus"
            );
            if *action == "follow" {
                app.global::<ServerView>().set_action_open(true);
                turn().await;
                app.global::<ServerView>().set_action_open(false);
                turn().await;
                assert!(
                    ElementHandle::find_by_element_id(&app, &hint)
                        .next()
                        .is_none(),
                    "retained pointer/focus after disabled cycle must not reopen {id}"
                );
            }
            move_to(&app, 0., 0.);
            hover(&app, &id);
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_some(),
                "re-enter {id}"
            );
            e(&app, &id).invoke_accessible_default_action();
            for _ in 0..3 {
                turn().await;
            }
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_none(),
                "a11y {id}"
            );
            move_to(&app, 0., 0.);
            hover(&app, &id);
            key(&app, Key::Return);
            for _ in 0..3 {
                turn().await;
            }
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_none(),
                "Return {id}"
            );
            move_to(&app, 0., 0.);
            hover(&app, &id);
            key(&app, " ");
            for _ in 0..3 {
                turn().await;
            }
            assert!(
                ElementHandle::find_by_element_id(&app, &hint)
                    .next()
                    .is_none(),
                "Space {id}"
            );
        }
        if prefix == "Console" {
            assert_eq!(
                clears.get(),
                4,
                "pointer, accessibility, Return and Space all activate Clear"
            );
        }
    }
    // A new keyboard traversal cycle re-arms hints; Escape still dismisses.
    gallery::show(&app, "console-reference", "ru", false).unwrap();
    click(&app, "Console::search");
    move_to(&app, 0., 0.);
    key(&app, Key::Tab);
    assert!(
        ElementHandle::find_by_element_id(&app, "Console::action-hint")
            .next()
            .is_some()
    );
    key(&app, Key::Escape);
    assert!(
        ElementHandle::find_by_element_id(&app, "Console::action-hint")
            .next()
            .is_none()
    );
    // Causal retained regression: keyboard activation while pointer is ALREADY
    // outside cannot wait for a non-existent future hover=false edge to re-arm.
    key(&app, Key::Return);
    for _ in 0..3 {
        turn().await;
    }
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "Console::action-hint").count(),
        0
    );
    click(&app, "Console::command");
    hover(&app, "Console::follow");
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "Console::action-hint").count(),
        1
    );
    app.hide().unwrap();
}
#[test]
fn players_five_pages_picker_commands_refresh_geometry_and_action_hint_activation() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    slint::spawn_local(async move {
        players().await;
        hints().await;
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(
        complete.get(),
        "async end of scenarios MUST actually execute"
    );
}
