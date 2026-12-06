//! Theme/hover/transition presentation only. Real process independence is in
//! process::review_tests with owned harmless children, not this view fixture.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{services::theme, AppWindow, Nav, ServersModel, Theme};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{cell::RefCell, rc::Rc};
fn child(parent: &ElementHandle, id: &str) -> ElementHandle {
    parent
        .query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn move_to(app: &AppWindow, x: f32, y: f32) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
}
async fn wait(ms: u64) {
    // Deterministic pinned-backend time: ticks actual animation bindings,
    // Tooltip timers and conditional popup destruction, not a wall-clock guess.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
}
fn key(app: &AppWindow, k: impl Into<slint::SharedString>) {
    let text = k.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn rgb(text: &str) -> [f64; 3] {
    text.split(',')
        .map(|v| v.parse().unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}
fn paints(card: &ElementHandle) -> Vec<[f64; 3]> {
    child(card, "ServerCard::probe-paints")
        .accessible_label()
        .unwrap()
        .split(';')
        .map(rgb)
        .collect()
}
fn outline(card: &ElementHandle) -> [f64; 3] {
    rgb(&child(card, "ServerCard::probe-outline")
        .accessible_label()
        .unwrap())
}
fn luminance(rgb: [f64; 3]) -> f64 {
    let c = rgb.map(|v| {
        let s = v / 255.;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}
fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn close(a: [f64; 3], b: [f64; 3]) {
    assert!(
        a.into_iter().zip(b).all(|(a, b)| (a - b).abs() <= 2.),
        "color {a:?} vs {b:?}"
    );
}
async fn themes_and_hover(app: &AppWindow) {
    gallery::show(app, "servers-reference-stopped", "en", false).unwrap();
    app.window().set_size(slint::LogicalSize::new(1536., 820.));
    let card = ElementHandle::find_by_element_type_name(app, "ServerCard")
        .next()
        .unwrap();
    let action = child(&card, "ServerCard::start-stop");
    for name in theme::IDS[..7].iter().copied().chain(["light"]) {
        gallery::palette_named(app, name);
        move_to(app, 5., 5.);
        let values = paints(&card);
        let accent = app.global::<Theme>().get_accent();
        close(
            values[0],
            [
                accent.red() as f64,
                accent.green() as f64,
                accent.blue() as f64,
            ],
        );
        assert!(
            contrast(values[0], values[1]) >= 4.5,
            "{name} primary contrast {values:?}"
        );
        assert!(
            contrast(values[2], values[3]) >= 4.5,
            "{name} avatar contrast {values:?}"
        );
        let p = action.absolute_position();
        move_to(app, p.x + 10., p.y + 10.);
        let values = paints(&card);
        assert!(
            contrast(values[0], values[1]) >= 4.5,
            "{name} hover contrast {values:?}"
        );
        eprintln!("live palette {name}: primary/hover/avatar contrast >=4.5");
    }
    for base in ["light", "dark"] {
        gallery::palette_named(app, base);
        for (r, g, b) in [
            (255, 255, 0),
            (12, 10, 28),
            (255, 0, 0),
            (0, 255, 0),
            (112, 112, 112),
            (0, 0, 255),
        ] {
            move_to(app, 5., 5.);
            app.global::<Theme>()
                .set_accent(slint::Color::from_rgb_u8(r, g, b));
            let colors = paints(&card);
            close(colors[0], [r as f64, g as f64, b as f64]);
            assert!(contrast(colors[0], colors[1]) >= 4.5);
            assert!(contrast(colors[2], colors[3]) >= 4.5);
            let p = action.absolute_position();
            move_to(app, p.x + 10., p.y + 10.);
            let colors = paints(&card);
            assert!(contrast(colors[0], colors[1]) >= 4.5);
        }
    }
    gallery::palette_named(app, "kanagawa");
    move_to(app, 5., 5.);
    wait(230).await;
    let idle = outline(&card);
    let p = card.absolute_position();
    move_to(app, p.x + 200., p.y + 45.);
    let immediate = outline(&card);
    wait(70).await;
    let midway = outline(&card);
    wait(160).await;
    let hovered = outline(&card);
    close(immediate, idle);
    assert_ne!(midway, idle);
    assert_ne!(midway, hovered);
    let accent = app.global::<Theme>().get_accent();
    let edge = app.global::<Theme>().get_edge();
    let accent = [
        accent.red() as f64,
        accent.green() as f64,
        accent.blue() as f64,
    ];
    let edge = [edge.red() as f64, edge.green() as f64, edge.blue() as f64];
    close(
        hovered,
        std::array::from_fn(|i| accent[i] * 0.55 + edge[i] * 0.45),
    );
    assert!(card
        .query_descendants()
        .match_id("ServerCard::console")
        .find_first()
        .is_none());
    let gear = child(&card, "ServerCard::manage");
    let p = gear.absolute_position();
    move_to(app, p.x + 10., p.y + 10.);
    wait(230).await;
    close(outline(&card), hovered);
    let opens = Rc::new(RefCell::new(Vec::new()));
    let c = opens.clone();
    app.global::<ServersModel>()
        .on_open_server_settings(move |id| c.borrow_mut().push(id.to_string()));
    let c = opens.clone();
    app.global::<ServersModel>()
        .on_open_server(move |_| c.borrow_mut().push("unexpected body dispatch".into()));
    gear.mock_single_click(PointerEventButton::Left);
    assert_eq!(
        *opens.borrow(),
        ["comparison-0"],
        "footer click must not bubble to body"
    );
    move_to(app, 5., 5.);
    wait(70).await;
    let leaving = outline(&card);
    wait(160).await;
    close(outline(&card), idle);
    assert_ne!(leaving, idle);
    assert_ne!(leaving, hovered);
    child(&card, "ServerCard::body").mock_single_click(PointerEventButton::Left);
    move_to(app, 5., 5.);
    wait(230).await;
    close(outline(&card), idle);
    key(app, Key::Tab);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(app, Key::Tab);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    close(outline(&card), accent);
    eprintln!("180ms actual animated binding, deterministic mock clock: idle={idle:?} immediate={immediate:?} 70ms={midway:?} settled={hovered:?} leaving70ms={leaving:?}; footer observed; pointer has no ring; real Tab body focus accent immediate");
    app.global::<Nav>().set_current_screen("import".into());
    ElementHandle::find_by_element_id(app, "ImportScreen::back")
        .next()
        .unwrap()
        .size();
}

#[test]
fn stopping_button_never_becomes_start_or_retains_hint_and_other_card_stays_independent() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    slint::spawn_local(async {
        let app=AppWindow::new().unwrap();gallery::wire_view_only(&app);app.show().unwrap();
        themes_and_hover(&app).await;
        gallery::show(&app,"servers-reference","en",false).unwrap();
        app.window().set_size(slint::LogicalSize::new(940.,620.));
        let original=app.global::<ServersModel>().get_items();
        let mut a=original.row_data(1).unwrap();a.id="polish-a".into();a.name="Polish Alpha".into();
        let mut b=original.row_data(0).unwrap();b.id="polish-b".into();b.name="Polish Beta".into();
        app.global::<ServersModel>().set_items(gallery::list(vec![a,b]));
        let log=Rc::new(RefCell::new(Vec::new()));let calls=log.clone();let weak=app.as_weak();
        app.global::<ServersModel>().on_stop(move|id|{calls.borrow_mut().push(format!("stop:{id}"));let app=weak.unwrap();let items=app.global::<ServersModel>().get_items();let mut row=items.row_data(0).unwrap();row.status="stopping".into();items.set_row_data(0,row);});
        let calls=log.clone();app.global::<ServersModel>().on_start(move|id|calls.borrow_mut().push(format!("start:{id}")));
        let rows=ElementHandle::find_by_element_type_name(&app,"ServerCard").collect::<Vec<_>>();assert_eq!(rows.len(),2);
        let stop=child(&rows[0],"ServerCard::start-stop");let start=child(&rows[1],"ServerCard::start-stop");
        let p=stop.absolute_position();move_to(&app,p.x+10.,p.y+10.);wait(850).await;
        assert!(ElementHandle::find_by_element_type_name(&app,"IconHint").any(|e|e.accessible_label().unwrap_or_default().contains("Stop · Polish Alpha")),"Stop tooltip genuinely open before transition");
        stop.mock_single_click(PointerEventButton::Left);
        let transition_label=stop.accessible_label().unwrap();assert!(!stop.accessible_enabled().unwrap());
        move_to(&app,5.,5.);key(&app,Key::Return);key(&app," ");stop.invoke_accessible_default_action();
        wait(1000).await;
        let sticky=ElementHandle::find_by_element_type_name(&app,"IconHint").any(|e|e.accessible_label().unwrap_or_default().contains("Polish Alpha"));
        eprintln!("after Stop click + pointer leave +1s mock clock: label={transition_label}, disabled=true, stale hint={sticky}");
        assert_eq!(transition_label,"Stopping…");
        assert!(!sticky,"No already-open tooltip OR sticky focus hint while stopping");
        assert_eq!(*log.borrow(),["stop:polish-a"]);
        start.mock_single_click(PointerEventButton::Left);assert_eq!(*log.borrow(),["stop:polish-a","start:polish-b"]);
        for lang in ["en","ru"] {slint::select_bundled_translation(lang).unwrap();for (w,h) in [(940.,620.),(1280.,820.),(1536.,820.)] {app.window().set_size(slint::LogicalSize::new(w,h));for state in ["starting","stopping"] {
            let items=app.global::<ServersModel>().get_items();let mut row=items.row_data(0).unwrap();row.status="running".into();items.set_row_data(0,row.clone());
            stop.mock_single_click(PointerEventButton::Left); // focus the target, not still-enabled B
            row.status=state.into();items.set_row_data(0,row);
            assert_eq!(stop.accessible_label().unwrap(),match(lang,state){("ru","starting")=>"Запуск…",("ru",_)=>"Остановка…",(_,"starting")=>"Starting…",_=>"Stopping…"});
            assert!(!stop.accessible_enabled().unwrap());assert!(rows[0].query_descendants().match_id("ServerCard::restart").find_first().is_none());let gear=child(&rows[0],"ServerCard::manage");let delete=child(&rows[0],"ServerCard::delete");
            assert!(stop.absolute_position().x+stop.size().width+4.<=gear.absolute_position().x+0.1);assert!(delete.absolute_position().x+delete.size().width<=rows[0].absolute_position().x+rows[0].size().width-12.+0.1);
            let before=log.borrow().len();stop.invoke_accessible_default_action();key(&app,Key::Return);key(&app," ");assert_eq!(log.borrow().len(),before);
        }}}
        // Explicitly opt-in gallery transition demonstration: no real process
        // callbacks, and other presets never install these synthetic handlers.
        gallery::show(&app,"servers-stopping","en",false).unwrap();gallery::wire_stopping_demo(&app);
        let items=app.global::<ServersModel>().get_items();app.global::<ServersModel>().invoke_stop(items.row_data(0).unwrap().id.clone());app.global::<ServersModel>().invoke_start(items.row_data(1).unwrap().id.clone());
        assert_eq!(items.row_data(0).unwrap().status,"stopping");assert_eq!(items.row_data(1).unwrap().status,"starting");
        app.hide().unwrap();slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop().unwrap();
}
