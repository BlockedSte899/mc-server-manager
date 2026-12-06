//! Servers-only web reference density/identity/dispatch regression; no services.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, ImportModel, Nav, ServersModel, SettingsModel, WizardModel,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn element(app: &AppWindow, id: &str) -> ElementHandle {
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
fn key(app: &AppWindow, k: impl Into<slint::SharedString>) {
    let text = k.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn inside(e: &ElementHandle, parent: &ElementHandle) {
    let p = e.absolute_position();
    let b = parent.absolute_position();
    let s = e.size();
    let bs = parent.size();
    assert!(
        s.width > 0.
            && s.height > 0.
            && p.x >= b.x - 0.1
            && p.y >= b.y - 0.1
            && p.x + s.width <= b.x + bs.width + 0.1
            && p.y + s.height <= b.y + bs.height + 0.1,
        "{:?} {p:?} {s:?} outside {b:?} {bs:?}",
        e.id()
    );
}
fn pointer(app: &AppWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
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
async fn settle_tooltip() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(850), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}

struct Card {
    root: ElementHandle,
    body: ElementHandle,
    footer: ElementHandle,
    stats: ElementHandle,
    metrics: [ElementHandle; 3],
    actions: [ElementHandle; 3],
    pencil: ElementHandle,
    restart: Option<ElementHandle>,
    status: ElementHandle,
}
fn cards(app: &AppWindow) -> Vec<Card> {
    ElementHandle::find_by_element_type_name(app, "ServerCard")
        .map(|root| Card {
            pencil: child(&root, "ServerCard::edit-name"),
            body: child(&root, "ServerCard::body"),
            footer: child(&root, "ServerCard::footer"),
            stats: child(&root, "ServerCard::stats"),
            metrics: ["players", "cpu", "memory"]
                .map(|n| child(&root, &format!("ServerCard::{n}"))),
            actions: ["start-stop", "manage", "delete"]
                .map(|n| child(&root, &format!("ServerCard::{n}"))),
            restart: root
                .query_descendants()
                .match_id("ServerCard::restart")
                .find_first(),
            status: child(&root, "ServerCard::status-text"),
            root,
        })
        .collect()
}
fn scene(app: &AppWindow, preset: &str, lang: &str, theme: &str) {
    app.global::<Nav>().set_current_screen("import".into());
    element(app, "ImportScreen::back").size();
    assert_eq!(
        ElementHandle::find_by_element_type_name(app, "ServerCard").count(),
        0
    );
    gallery::show(app, preset, lang, theme == "light").unwrap();
    gallery::palette_named(app, theme);
}

#[test]
fn servers_web_cards_geometry_metrics_icons_tooltips_and_safe_dispatch() {
    assert!(
        include_str!("../ui/icons.slint").contains("root.primary-color.mix(#000000,0.85)"),
        "Slint mix weights self; preserve15% primary darkening, with theme opt-in"
    );
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app=AppWindow::new().unwrap();gallery::wire_view_only(&app);app.show().unwrap();
        for lang in ["en","ru"] {for theme in ["dark","light","kanagawa"] {for (w,h,columns) in [(940.,620.,2),(1280.,820.,3),(1291.,975.,3),(1536.,820.,4)] {
            scene(&app,"servers-reference",lang,theme);
            // Acquire stable handles before clipping; searches intentionally
            // omit fully clipped rows. No offscreen focus/activation shortcut.
            app.window().set_size(slint::LogicalSize::new(w,2400.));
            let rows=cards(&app);assert_eq!(rows.len(),20);
            for (index,row) in rows.iter().enumerate() {
                let model=app.global::<ServersModel>().get_items().row_data(index).unwrap();
                let meta=(if model.is_proxy {"velocity".to_string()} else {format!("mc {}",model.mc_version)})+&if model.loader_version.is_empty(){String::new()}else{format!(" · {}",model.loader_version)};
                assert_eq!(child(&row.root,"ServerCard::metadata").accessible_label().unwrap(),meta);
                if model.icon.size().width==0 {assert_eq!(child(&row.root,"ServerCard::initial").accessible_label().unwrap(),model.name_initial);}
                else {assert_eq!(child(&row.root,"ServerCard::avatar").size(),slint::LogicalSize::new(36.,36.));}
                assert!(row.root.query_descendants().match_id("ServerCard::console").find_first().is_none());
                assert_eq!(row.restart.is_some(), model.status == "running");
                for (action,size) in row.actions.iter().zip([13.,15.,14.]).chain(row.restart.iter().map(|r|(r,14.))) {assert_eq!(child(action,"IconButton::glyph").size(),slint::LogicalSize::new(size,size));}
            }
            app.window().set_size(slint::LogicalSize::new(w,h));
            for id in ["ServersScreen::settings","ServersScreen::new-server"] {let e=element(&app,id);assert!(e.absolute_position().x>=20. && e.absolute_position().x+e.size().width<=w-20.+0.1);assert_eq!(e.size().height,if id.ends_with("new-server") {38.}else{34.});}
            for id in ["ServersScreen::import","ServersScreen::new-proxy"] {assert!(ElementHandle::find_by_element_id(&app,id).next().is_none());}
            let grid=element(&app,"ServersScreen::grid");grid.scroll(0.,10000.);
            let reference_width=(w-40.-16.*(columns-1) as f32)/columns as f32;
            assert!((rows[0].root.size().width-reference_width).abs()<0.1,"card width must match legacy page20px/gap16px, not sacrifice another gutter: {:?} vs {reference_width}",rows[0].root.size());
            assert!((rows[columns].root.absolute_position().y-rows[0].root.absolute_position().y-166.).abs()<0.1);
            for i in 1..columns {assert!((rows[i].root.absolute_position().y-rows[0].root.absolute_position().y).abs()<0.1);assert!((rows[i].root.absolute_position().x-rows[i-1].root.absolute_position().x-rows[i-1].root.size().width-16.).abs()<0.1);}
            for (i,row) in rows.iter().enumerate(){
                assert_eq!(row.root.size().height,150.);assert_eq!(row.footer.size().height,50.);assert_eq!(row.body.size().height,100.);
                assert!((row.footer.absolute_position().y-row.root.absolute_position().y-100.).abs()<0.1);
                inside(&row.footer,&row.root);inside(&row.stats,&row.body);inside(&row.status,&row.body);
                for metric in &row.metrics {inside(metric,&row.stats);assert_eq!(metric.size().height,18.);}
                for action in row.actions.iter().chain(&row.restart) {inside(action,&row.footer);assert_eq!(action.size().height,34.);}
                for ghost in row.actions[1..].iter().chain(&row.restart) {assert_eq!(ghost.size().width,36.);assert!(ghost.accessible_description().unwrap().contains("server") || ghost.accessible_description().unwrap().contains("Сервер"));}
                assert!(row.actions[1].absolute_position().x>row.actions[0].absolute_position().x+row.actions[0].size().width);
                let running=[1,4,8].contains(&i);
                assert_eq!(row.metrics[1].accessible_value().unwrap(),if running && i!=8 {"8.3%"} else {"—"});
                assert_eq!(row.metrics[2].accessible_value().unwrap(),if running && i!=8 {"1.5 GB / 4.0 GB"} else {"—"});
                assert_eq!(row.metrics[0].accessible_value().unwrap(),if i==8 {"—"} else if running {if lang=="en" {"12 online"} else {"12 онлайн"}} else if lang=="en" {"0 online"} else {"0 онлайн"});
                assert_eq!(row.actions[0].accessible_enabled().unwrap(),i!=2 && i!=3);
            }
            let model = app.global::<ServersModel>().get_items();
            let original = model.row_data(1).unwrap();
            let mut small = original.clone();
            small.cpu_percent = 0.; small.mem_used_mib = 512; small.mem_max_mib = 0;
            model.set_row_data(1,small);
            assert_eq!(rows[1].metrics[1].accessible_value().unwrap(),"0.0%");
            assert_eq!(rows[1].metrics[2].accessible_value().unwrap(),"512.0 MB / —");
            let mut unknown_status = original.clone(); unknown_status.status = "unknown-status".into();
            model.set_row_data(1,unknown_status);
            assert!(!rows[1].actions[0].accessible_enabled().unwrap(),"retain explicit stopped/running admission, not just !transition");
            model.set_row_data(1,original);
            // Actual embedded icon render items have useful, not zero, bounds.
            for icon in ElementHandle::find_by_element_type_name(&app,"UiIcon") {assert!((13. ..=16.).contains(&icon.size().width));}
            grid.scroll(0.,-100000.);inside(&rows[19].root,&grid);
            grid.scroll(0.,100000.);inside(&rows[0].root,&grid);
            let open=Rc::new(RefCell::new(String::new()));let record=open.clone();app.global::<ServersModel>().on_open_server(move|id|*record.borrow_mut()=id.to_string());
            let p=rows[0].body.absolute_position();pointer(&app,p.x+60.,p.y+20.);assert_eq!(&*open.borrow(),"gallery-0");
             let steps=rows[..19].iter().map(|row|1+row.actions.iter().chain(&row.restart).chain(std::iter::once(&row.pencil)).filter(|e|e.accessible_enabled()==Some(true)).count()).sum::<usize>();
            for _ in 0..steps {key(&app,Key::Tab);}key(&app,Key::Return);
            assert_eq!(&*open.borrow(),"gallery-19","last card reached by real Tab");inside(&rows[19].root,&grid);
            eprintln!("{lang} {theme} {w}x{h}: {columns} cols, 20x150px, wheel/Tab last full card");
        }}}
        // Record every footer/header dispatch; no services/controllers wired.
        scene(&app,"servers-reference","en","kanagawa");app.window().set_size(slint::LogicalSize::new(940.,620.));
        let log=Rc::new(RefCell::new(Vec::<String>::new()));
        macro_rules! record {($method:ident,$name:literal)=>{{let log=log.clone();app.global::<ServersModel>().$method(move|id|log.borrow_mut().push(format!("{}:{id}",$name)));}};}
         record!(on_open_server,"open");record!(on_open_server_settings,"manage");record!(on_start,"start");record!(on_stop,"stop");record!(on_restart,"restart");record!(on_delete,"delete");record!(on_rename,"rename");
        let routing=Rc::new(RefCell::new(Vec::<String>::new()));
        let c=routing.clone();app.global::<WizardModel>().on_open(move|core|c.borrow_mut().push(core.to_string()));
        let c=routing.clone();app.global::<SettingsModel>().on_open(move||c.borrow_mut().push("settings".into()));
        let c=routing.clone();app.global::<ImportModel>().on_open(move||c.borrow_mut().push("import".into()));
        app.window().set_size(slint::LogicalSize::new(940.,2400.));
        let rows=cards(&app);
        app.window().set_size(slint::LogicalSize::new(940.,620.));
         for (action,expected) in [(&rows[0].actions[0],"start:gallery-0"),(&rows[1].actions[0],"stop:gallery-1"),(&rows[0].pencil,"rename:gallery-0"),(&rows[0].actions[1],"manage:gallery-0")] {
            log.borrow_mut().clear();action.single_click(PointerEventButton::Left).await;assert_eq!(*log.borrow(),[expected]);
        }
        for index in [2,3] {log.borrow_mut().clear();rows[index].actions[0].invoke_accessible_default_action();assert!(rows[index].restart.is_none());assert!(log.borrow().is_empty());}
        // Hover must produce the built-in Tooltip overlay on this backend.
        let restart=rows[1].restart.as_ref().unwrap();let p=restart.absolute_position();let s=restart.size();app.window().dispatch_event(WindowEvent::PointerMoved{position:slint::LogicalPosition::new(p.x+s.width/2.,p.y+s.height/2.)});
        settle_tooltip().await;
        assert!(ElementHandle::find_by_element_type_name(&app,"IconHint").any(|e|e.accessible_label().unwrap_or_default().contains("Restart")),"real hover tooltip content");
        // Icon-only keyboard focus gives a readable hint too, with no activation.
        let p=rows[1].body.absolute_position();pointer(&app,p.x+60.,p.y+20.);log.borrow_mut().clear();key(&app,Key::Tab);key(&app,Key::Tab);
        assert!(ElementHandle::find_by_element_id(&app,"IconButton::focus-hint").any(|e|e.accessible_label().unwrap_or_default().contains("Restart")));
        key(&app,Key::Return);assert!(log.borrow().is_empty());
        assert_eq!(element(&app,"ServersScreen::probe-confirm-dialog").accessible_label().unwrap(),"restart");
        key(&app,Key::Return);assert!(log.borrow().is_empty()); // initial safe Cancel
        rows[0].actions[2].single_click(PointerEventButton::Left).await;assert!(log.borrow().is_empty());
        // Backdrop click must not bubble into the underlying footer Start.
        let p=rows[0].actions[0].absolute_position();pointer(&app,p.x+10.,p.y+10.);assert!(log.borrow().is_empty());
        rows[0].actions[2].single_click(PointerEventButton::Left).await;
        let model=app.global::<ServersModel>().get_items();let mut replacement=model.row_data(0).unwrap();replacement.id="replacement".into();model.set_row_data(0,replacement);
        element(&app,"ConfirmDialog::confirm").invoke_accessible_default_action();assert_eq!(*log.borrow(),["delete:gallery-0"],"captured target survives row update");
        scene(&app,"servers-reference","en","kanagawa");log.borrow_mut().clear();
        element(&app,"ServerCard::restart").single_click(PointerEventButton::Left).await;
        for _ in 0..40 {key(&app,Key::Tab);}key(&app,Key::Return);
        assert!(log.borrow().iter().all(|s|s=="restart:gallery-1"),"modal Tab never opens/starts an obscured server");
        assert!(routing.borrow().is_empty(),"modal Tab never opens header routes");
        scene(&app,"servers-reference","en","kanagawa");log.borrow_mut().clear();
        element(&app,"ServerCard::restart").single_click(PointerEventButton::Left).await;
        assert!(log.borrow().is_empty());element(&app,"ConfirmDialog::confirm").invoke_accessible_default_action();assert_eq!(*log.borrow(),["restart:gallery-1"]);
         log.borrow_mut().clear();let p=element(&app,"ServerCard::body").absolute_position();pointer(&app,p.x+60.,p.y+20.);log.borrow_mut().clear();for _ in 0..2 {key(&app,Key::Tab);}key(&app," ");
         assert_eq!(*log.borrow(),["rename:gallery-0"],"Space on pencil never bubbles to Console");
         log.borrow_mut().clear();key(&app,Key::Tab);key(&app," ");
        assert_eq!(*log.borrow(),["manage:gallery-0"],"Space on settings must not bubble-open Console");
        // Existing routes and Wizard core requests remain exact and inert.
        scene(&app,"servers-empty","ru","light");
        assert_eq!(element(&app,"ServersScreen::empty").size().height,184.);
        let calls=Rc::new(RefCell::new(Vec::<String>::new()));let c=calls.clone();app.global::<WizardModel>().on_open(move|core|c.borrow_mut().push(core.to_string()));
        element(&app,"ServersScreen::new-server").invoke_accessible_default_action();element(&app,"ServersScreen::empty-new-server").invoke_accessible_default_action();assert_eq!(*calls.borrow(),["paper","paper"]);
        let c=calls.clone();app.global::<SettingsModel>().on_open(move||c.borrow_mut().push("settings".into()));let c=calls.clone();app.global::<ImportModel>().on_open(move||c.borrow_mut().push("import".into()));
        element(&app,"ServersScreen::settings").invoke_accessible_default_action();app.global::<ImportModel>().invoke_open();assert_eq!(&calls.borrow()[2..],["settings","import"]);
        assert_eq!(app.global::<Nav>().get_current_screen(),"servers");
        app.hide().unwrap();slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop().unwrap();
}
