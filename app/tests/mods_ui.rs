//! Public Mods contract, source-qualified keys, all native controls, real text
//! geometry in both languages. Not a substitute for controller/FS tests.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, GalleryImage, InstalledMod, ModProject, ModsModel, Nav, ServerView,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model, ModelRc, VecModel,
};
use std::{cell::RefCell, rc::Rc};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn bounded(app: &AppWindow, id: &str, w: f32, h: f32) -> ElementHandle {
    let e = element(app, id);
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= 0. && p.x + s.width <= w + 0.1,
        "{id} x {} width {} viewport {w}",
        p.x,
        s.width
    );
    assert!(
        p.y >= 0. && p.y + s.height <= h + 0.1,
        "{id} y {} height {} viewport {h}",
        p.y,
        s.height
    );
    assert!(s.width > 0. && s.height > 0.);
    e
}
fn no_overlap(a: &ElementHandle, b: &ElementHandle) {
    assert!(a.absolute_position().x + a.size().width <= b.absolute_position().x + 0.1);
}
fn inside(child: &ElementHandle, parent: &ElementHandle) {
    let p = child.absolute_position();
    let s = child.size();
    let v = parent.absolute_position();
    let vs = parent.size();
    assert!(
        p.x >= v.x - 0.1
            && p.y >= v.y - 0.1
            && p.x + s.width <= v.x + vs.width + 0.1
            && p.y + s.height <= v.y + vs.height + 0.1,
        "{:?} {p:?}/{s:?} outside {:?} {v:?}/{vs:?}",
        child.id(),
        parent.id()
    );
}
fn compact_switch(toggle: &ElementHandle) {
    // Shared motion redesign: the compact HITBOX is still 44x34; only the
    // track/thumb changed from 38x20/16 to 40x24/18 (ui-contract §31).
    assert_eq!(toggle.size(), slint::LogicalSize::new(44., 34.));
    let track = toggle
        .query_descendants()
        .match_id("ConfigSwitch::track")
        .find_first()
        .unwrap();
    let knob = track
        .query_descendants()
        .match_id("ConfigSwitch::knob")
        .find_first()
        .unwrap();
    assert_eq!(track.size(), slint::LogicalSize::new(40., 24.));
    assert_eq!(knob.size(), slint::LogicalSize::new(18., 18.));
    inside(&track, toggle);
    inside(&knob, &track);
    let t = track.absolute_position();
    let k = knob.absolute_position();
    let p = toggle.absolute_position();
    assert!((t.x - p.x - 2.).abs() < 0.1);
    assert!((t.y - p.y - 5.).abs() < 0.1);
    assert!((k.y - t.y - 3.).abs() < 0.1);
    // Keep production animations enabled: either endpoint AND all intermediate
    // positions must leave >=3px inside both track edges.
    assert!(k.x >= t.x + 3. - 0.1 && k.x + knob.size().width <= t.x + 40. - 3. + 0.1);
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn click(app: &AppWindow, item: &ElementHandle) {
    let p = item.absolute_position();
    let s = item.size();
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
#[test]
fn mods_ru_en_geometry_probes_and_catalog_only_controls() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.global::<Nav>().set_current_screen("server".into());
    let view = app.global::<ServerView>();
    view.set_active_tab("mods".into());
    view.set_mods_available(true);
    let m = app.global::<ModsModel>();
    m.set_ready(true);
    m.set_server_id("alpha".into());
    m.set_folder("mods".into());
    m.set_mc_version("1.21.1".into());
    assert_eq!(m.get_active_page(), "installed");
    m.set_active_page("search".into());
    assert_eq!(app.get_mods_folder(), "mods");
    assert_eq!(
        element(&app, "AppWindow::probe-mods-server")
            .accessible_label()
            .as_deref(),
        Some("alpha")
    );
    assert_eq!(
        element(&app, "ModsTab::provider").accessible_enabled(),
        Some(true)
    );
    m.set_query("fixture".into());
    m.set_can_search(true);
    assert_eq!(
        element(&app, "ModsTab::provider").accessible_enabled(),
        Some(true)
    );
    m.set_busy(true);
    assert_eq!(
        element(&app, "ModsTab::mc").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        element(&app, "ModsTab::local").accessible_enabled(),
        Some(false)
    );
    m.set_busy(false);
    let name = format!(
        "Очень_длинное_имя_артефакта_{}.jar.disabled",
        "long_".repeat(30)
    );
    m.set_installed(ModelRc::new(VecModel::from(vec![InstalledMod {
        name: name.clone().into(),
        display_name: name.strip_suffix(".jar.disabled").unwrap().into(),
        initial: "О".into(),
        size_text: "256 MiB".into(),
        modified: "2026-11-02T00:00:00Z".into(),
        ..Default::default()
    }])));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let recorded = calls.clone();
    m.on_toggle(move |target, enabled| {
        recorded.borrow_mut().push((target.to_string(), enabled));
    });
    for language in ["ru", "en"] {
        slint::select_bundled_translation(language).unwrap();
        for (w, h) in [(940., 620.), (1280., 820.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            m.set_active_page("search".into());
            for id in [
                "ServerScreen::mods-tab",
                "ModsTab::mc",
                "ModsTab::query",
                "ModsTab::provider",
                "ModsTab::clear",
                "ModsTab::local",
            ] {
                bounded(&app, id, w, h);
            }
            m.set_active_page("installed".into());
            let toggle = bounded(&app, "InstalledModRow::toggle", w, h);
            let update = bounded(&app, "InstalledModRow::update", w, h);
            let delete = bounded(&app, "InstalledModRow::delete", w, h);
            no_overlap(&toggle, &update);
            no_overlap(&update, &delete);
            let row = bounded(&app, "ModsTab::installed-row", w, h);
            assert_eq!(row.size().height, 48., "switch must not expand the row");
            for button in [&toggle, &update, &delete] {
                inside(button, &row);
            }
            let artwork = row
                .query_descendants()
                .match_type_name("ModIcon")
                .find_first()
                .unwrap();
            let title = element(&app, "InstalledModRow::name");
            assert_eq!(artwork.size(), slint::LogicalSize::new(32., 32.));
            inside(&artwork, &row);
            inside(&title, &row);
            no_overlap(&toggle, &artwork);
            no_overlap(&artwork, &title);
            no_overlap(&title, &update);
            assert_eq!(toggle.accessible_checkable(), Some(true));
            assert_eq!(toggle.accessible_enabled(), Some(true));
            assert_eq!(toggle.accessible_checked(), Some(false));
            compact_switch(&toggle);
            for button in [&toggle, &update, &delete] {
                assert!(button.accessible_label().unwrap().contains(&name));
            }
            for button in [&update, &delete] {
                let icon = button
                    .query_descendants()
                    .match_id("FileAction::glyph")
                    .find_first()
                    .unwrap();
                assert_eq!(icon.size().width, 14.);
                let caption = button
                    .query_descendants()
                    .match_id("FileAction::caption")
                    .find_first()
                    .unwrap();
                assert_eq!(caption.size().width, 0.);
            }
            // Controlled intent only: no production controller/filesystem is
            // connected. A callback alone must not commit a local checked bit.
            calls.borrow_mut().clear();
            toggle.invoke_accessible_default_action();
            assert_eq!(*calls.borrow(), vec![(name.clone(), true)]);
            assert_eq!(toggle.accessible_checked(), Some(false));
            let installed = m.get_installed();
            let mut entry = installed.row_data(0).unwrap();
            entry.enabled = true;
            installed.set_row_data(0, entry.clone());
            assert_eq!(toggle.accessible_checked(), Some(true));
            compact_switch(&toggle);
            // Pointer focus on the next real row action, then native reverse
            // traversal must reach this switch and accept Space/Return.
            click(&app, &update);
            key(&app, Key::Backtab);
            key(&app, " ");
            key(&app, Key::Return);
            assert_eq!(
                *calls.borrow(),
                vec![
                    (name.clone(), true),
                    (name.clone(), false),
                    (name.clone(), false)
                ]
            );
            assert_eq!(toggle.accessible_checked(), Some(true));
            let ring = toggle
                .query_descendants()
                .match_id("ConfigSwitch::focus-ring")
                .find_first()
                .unwrap();
            assert_eq!(ring.size(), slint::LogicalSize::new(44., 28.));
            inside(&ring, &toggle);
            for selecting in [true, false] {
                m.set_selecting(selecting);
                m.set_busy(!selecting);
                assert_eq!(toggle.accessible_enabled(), Some(false));
                toggle.invoke_accessible_default_action();
                assert_eq!(
                    calls.borrow().len(),
                    3,
                    "disabled switch cannot emit intent"
                );
                assert_eq!(toggle.accessible_checked(), Some(true));
                compact_switch(&toggle);
            }
            m.set_busy(false);
            entry.enabled = false;
            installed.set_row_data(0, entry);
            assert_eq!(toggle.accessible_enabled(), Some(true));
            assert_eq!(toggle.accessible_checked(), Some(false));
            compact_switch(&toggle);
            m.set_delete_confirm(true);
            m.set_target(name.clone().into());
            bounded(&app, "ModDeleteDialog::confirm", w, h);
            bounded(&app, "ModDeleteDialog::cancel", w, h);
            assert_eq!(app.get_mods_target(), name);
            m.set_delete_confirm(false);
        }
    }
    slint::select_bundled_translation("en").unwrap();
    m.set_active_page("search".into());
    m.set_remote_results(ModelRc::new(VecModel::from(vec![ModProject {
        source: "curseforge".into(),
        project_id: "same".into(),
        key: "curseforge:same".into(),
        title: "Catalog only".into(),
        ..Default::default()
    }])));
    assert!(
        ElementHandle::find_by_element_id(&app, "ModProjectRow::install")
            .next()
            .is_none()
    );
    assert_eq!(app.get_mods_result_count(), 1);
    m.set_remote_results(ModelRc::new(VecModel::from(vec![ModProject {
        source: "modrinth".into(),
        key: "modrinth:same".into(),
        title: "Client only".into(),
        installable: false,
        ..Default::default()
    }])));
    assert_eq!(
        element(&app, "ModProjectRow::install").accessible_enabled(),
        Some(false)
    );
    m.set_expanded_key("modrinth:same".into());
    m.set_gallery(ModelRc::new(VecModel::from(vec![GalleryImage {
        key: "modrinth:same:0".into(),
        failed: true,
        ..Default::default()
    }])));
    assert_eq!(app.get_mods_gallery_count(), 1);
    assert_eq!(
        element(&app, "AppWindow::probe-mods-expanded-key")
            .accessible_label()
            .as_deref(),
        Some("modrinth:same")
    );
    m.set_is_plugins(true);
    view.set_uses_plugins(true);
    assert_eq!(
        element(&app, "ServerScreen::mods-tab")
            .accessible_label()
            .as_deref(),
        Some("Plugins")
    );
    view.set_is_proxy(true);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::mods-tab")
            .next()
            .is_none()
    );
    view.set_is_proxy(false);
    view.set_mods_available(false);
    assert!(
        ElementHandle::find_by_element_id(&app, "ServerScreen::mods-tab")
            .next()
            .is_none()
    );
    app.hide().unwrap();
}
