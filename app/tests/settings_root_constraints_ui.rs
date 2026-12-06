//! Actual generated root layout constraints, not merely a mock Window::set_size.
//! Uses the pinned1.18.1 internal re-exports already used by generated Slint;
//! no dependency/API upgrade, real window, screenshot or native event loop.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, JavaInstallItem, JavaOverrideItem, SettingsModel};
use slint::{ComponentHandle, ModelRc, VecModel};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn inside(item: &ElementHandle, frame: &ElementHandle) {
    let p = item.absolute_position();
    let b = frame.absolute_position();
    let s = item.size();
    let bs = frame.size();
    assert!(
        p.x >= b.x - 0.1
            && p.y >= b.y - 0.1
            && p.x + s.width <= b.x + bs.width + 0.1
            && p.y + s.height <= b.y + bs.height + 0.1,
        "{:?} {p:?}/{s:?} outside {b:?}/{bs:?}",
        item.id()
    );
}
fn root_constraints(app: &AppWindow) {
    use slint::private_unstable_api::re_exports::{ItemTreeRc, Orientation, WindowInner};
    let tree = WindowInner::from_pub(app.window()).component();
    let component = ItemTreeRc::borrow_pin(&tree);
    // Exactly the source of WindowProperties::layout_constraints, passed by
    // Slint to native adapters. Headless set_size alone does not enforce it.
    let h = component.as_ref().layout_info(Orientation::Horizontal);
    let v = component.as_ref().layout_info(Orientation::Vertical);
    eprintln!(
        "actual root: min={}x{}, max={}x{}, preferred={}x{}",
        h.min, v.min, h.max, v.max, h.preferred, v.preferred
    );
    assert_eq!(
        (h.min, v.min),
        (940., 620.),
        "content must not raise the native root minimum"
    );
    assert!(h.max >= 1280. && v.max >= 820.);
    assert_eq!(
        (h.preferred, v.preferred),
        (1280., 820.),
        "preferred root size must not follow fixed-open card content"
    );
}

#[test]
fn settings_actual_root_constraints_bound_all_open_cards_and_keep_content_scrollable() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    for font in ["system", "monocraft"] {
        mc_server_manager_lib::font_view::apply_startup(&app, font, "dejavu");
        for lang in ["en", "ru"] {
            for theme in ["kanagawa-paper", "dark", "light"] {
                for (w, h) in [(940., 620.), (1280., 820.)] {
                    gallery::show(&app, "settings-compact", lang, theme == "light").unwrap();
                    gallery::palette_named(&app, theme);
                    app.window().set_size(slint::LogicalSize::new(w, h));
                    let settings = app.global::<SettingsModel>();
                    settings.set_show_fonts(true);
                    let heading = e(&app, "SettingsScreen::heading");
                    let sidebar = e(&app, "SettingsScreen::sidebar");
                    let scroll = e(&app, "SettingsScreen::scroll");
                    heading.size();
                    root_constraints(&app);
                    inside(
                        &heading,
                        &ElementHandle::find_by_element_type_name(&app, "SettingsScreen")
                            .next()
                            .unwrap(),
                    );
                    assert!(
                        scroll.size().height > 300.
                            && scroll.absolute_position().y + scroll.size().height <= h - 16. + 0.1
                    );
                    let side = sidebar.absolute_position();
                    let header = heading.absolute_position();
                    scroll.scroll(0., 100000.);
                    let first = e(&app, "SettingsScreen::language-en");
                    inside(&first, &scroll);
                    // Grow actual fixed-open card content independently of the
                    // root viewport (including bounded Java list and overrides).
                    settings.set_java_installs(ModelRc::new(VecModel::from(
                        (0..24)
                            .map(|i| JavaInstallItem {
                                major: 21,
                                path: format!("/synthetic/java-{i}/bin/java").into(),
                                vendor: "Fixture".into(),
                                source: "Fixture".into(),
                            })
                            .collect::<Vec<_>>(),
                    )));
                    settings.set_java_overrides(ModelRc::new(VecModel::from(
                        (0..32)
                            .map(|i| JavaOverrideItem {
                                major: (i + 1).to_string().into(),
                                path: format!("/synthetic/override-{i}/bin/java").into(),
                            })
                            .collect::<Vec<_>>(),
                    )));
                    slint::platform::update_timers_and_animations();
                    root_constraints(&app);
                    scroll.scroll(0., -100000.);
                    let last = e(&app, "SettingsScreen::font-licenses");
                    inside(&last, &scroll);
                    assert!(first.absolute_position().y < scroll.absolute_position().y);
                    assert_eq!(sidebar.absolute_position(), side);
                    assert_eq!(heading.absolute_position(), header);
                    root_constraints(&app);
                    scroll.scroll(0., 100000.);
                    inside(&first, &scroll);
                    assert_eq!(
                        app.window().size(),
                        slint::PhysicalSize::new(w as u32, h as u32)
                    );
                    eprintln!("{font}/{lang}/{theme} {w}x{h}: root constraints and complete scroll ends verified headlessly");
                }
            }
        }
    }
    app.hide().unwrap();
}
