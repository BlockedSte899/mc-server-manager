//! R1: local Config/Velocity discard focus order, real keys and inert recorders.
//! Testing backend only; no production controllers/services or native GUI.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ConfigModel, Nav, ServerView, ServersModel, VelocityModel};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle,
};
use std::{cell::Cell, rc::Rc};

fn key(app: &AppWindow, key: Key) {
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
}
fn tab(app: &AppWindow, reverse: bool) {
    if reverse {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
    }
    key(app, Key::Tab);
    if reverse {
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
    }
}
fn fresh_dialog(app: &AppWindow, preset: &str, lang: &str, light: bool) {
    // Force lazy conditional-tree teardown, not just two route assignments in
    // one evaluation. Otherwise the old modal can retain focus across fixtures.
    app.global::<Nav>().set_current_screen("servers".into());
    ElementHandle::find_by_element_id(app, "ServersScreen::settings")
        .next()
        .unwrap()
        .size();
    assert_eq!(
        ElementHandle::find_by_element_id(app, "ServerScreen::back").count(),
        0
    );
    assert_eq!(
        ElementHandle::find_by_element_id(app, "ServerScreen::discard").count(),
        0
    );
    gallery::show(app, preset, lang, light).unwrap();
    let actions = ["ServerScreen::cancel-discard", "ServerScreen::discard"].map(|id| {
        let e = ElementHandle::find_by_element_id(app, id).next().unwrap();
        assert!(e.accessible_enabled().unwrap());
        assert!((e.size().height - 34.).abs() < 0.1);
        e
    });
    assert_ne!(actions[0].accessible_label(), actions[1].accessible_label());
}

#[test]
fn config_velocity_safe_initial_enter_and_bidirectional_two_action_tab_ring() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app=AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        app.show().unwrap();
        let counts: [Rc<Cell<u32>>;4]=std::array::from_fn(|_|Rc::new(Cell::new(0)));
        let c=counts[0].clone(); app.global::<ConfigModel>().on_cancel_discard(move ||c.set(c.get()+1));
        let c=counts[1].clone(); app.global::<ConfigModel>().on_confirm_discard(move ||c.set(c.get()+1));
        let c=counts[2].clone(); app.global::<VelocityModel>().on_cancel_discard(move ||c.set(c.get()+1));
        let c=counts[3].clone(); app.global::<VelocityModel>().on_confirm_discard(move ||c.set(c.get()+1));
        let behind=Rc::new(Cell::new(0));
        macro_rules! watch {
            ($model:ty, $method:ident, ($($arg:pat_param),*)) => {{
                let c=behind.clone();
                app.global::<$model>().$method(move |$($arg),*|c.set(c.get()+1));
            }};
        }
        watch!(ServerView,on_back,());
        watch!(ServerView,on_select_tab,(_));
        watch!(ServersModel,on_start,(_));
        watch!(ServersModel,on_stop,(_));
        watch!(ServersModel,on_restart,(_));
        watch!(ConfigModel,on_save,());
        watch!(ConfigModel,on_reload,());
        watch!(ConfigModel,on_pick_icon,());
        watch!(ConfigModel,on_quick_edited,(_,_));
        watch!(ConfigModel,on_format,(_,_,_));
        watch!(VelocityModel,on_save,());
        watch!(VelocityModel,on_reload,());
        watch!(VelocityModel,on_open_add,());
        watch!(VelocityModel,on_edit,(_,_));
        watch!(VelocityModel,on_generate_secret,());
        watch!(VelocityModel,on_address,(_,_));
        watch!(VelocityModel,on_enable,(_,_));
        watch!(VelocityModel,on_remove,(_));

        for (preset,base) in [("config-discard",0),("velocity-discard",2)] {
            for lang in ["ru","en"] { for light in [false,true] { for (w,h) in [(940.,620.),(1280.,820.)] {
                app.window().set_size(slint::LogicalSize::new(w,h));
                for reverse in [false,true] { for steps in [0,1,2,3,4,5,6,40] {
                    fresh_dialog(&app,preset,lang,light);
                    for count in &counts { count.set(0); }
                    for _ in 0..steps { tab(&app,reverse); }
                    key(&app,Key::Return);
                    let expected=base+steps%2;
                    for (index,count) in counts.iter().enumerate() {
                        assert_eq!(count.get(),u32::from(index==expected),"{preset} {lang} light={light} {w}x{h} reverse={reverse} tabs={steps}: callback {index}, expected only {expected}");
                    }
                    assert_eq!(behind.get(),0,"Tab/Enter must never activate obscured controls");
                    assert_eq!(app.global::<Nav>().get_current_screen(),"server");
                    assert_eq!(app.global::<ServerView>().get_active_tab(),if base==0 {"config"} else {"velocity"});
                    // Inert callbacks deliberately do not complete/discard any
                    // transaction or mutate the underlying draft.
                    if base==0 { assert!(app.global::<ConfigModel>().get_dirty()); }
                }}
            }}}
            eprintln!("{preset}: safe initial Enter, Tab/Shift+Tab both actions + wraps/40, zero behind callbacks");
        }
        app.hide().unwrap();
        slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop().unwrap();
}
