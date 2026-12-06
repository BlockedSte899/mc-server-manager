//! Headless layout/input proof only; no native GUI, portal or remote requests.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ModProject, ModsModel, Nav, ServerView, Theme};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::Cell, rc::Rc};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn inside(a: &ElementHandle, b: &ElementHandle) {
    let p = a.absolute_position();
    let s = a.size();
    let q = b.absolute_position();
    let t = b.size();
    assert!(
        p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?} {p:?}/{s:?} outside {:?} {q:?}/{t:?}",
        a.id(),
        b.id()
    );
}
fn disjoint(a: &ElementHandle, b: &ElementHandle) {
    let p = a.absolute_position();
    let s = a.size();
    let q = b.absolute_position();
    let t = b.size();
    assert!(
        p.x + s.width <= q.x + 0.1
            || q.x + t.width <= p.x + 0.1
            || p.y + s.height <= q.y + 0.1
            || q.y + t.height <= p.y + 0.1,
        "{:?} {p:?}/{s:?} overlaps {:?} {q:?}/{t:?}",
        a.id(),
        b.id()
    );
}
fn key(app: &AppWindow, k: slint::platform::Key) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: k.into() });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: k.into() });
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(());
    })
    .unwrap();
    rx.await.unwrap();
}
#[test]
fn plugins_bounded_artwork_two_column_odd_grid_and_branded_selector_keyboard() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        let app = AppWindow::new().unwrap();
        app.global::<Nav>().set_current_screen("server".into());
        let view = app.global::<ServerView>();
        view.set_active_tab("mods".into());
        view.set_mods_available(true);
        view.set_uses_plugins(true);
        let m = app.global::<ModsModel>();
        m.set_ready(true);
        m.set_installed_snapshot(true);
        m.set_is_plugins(true);
        m.set_folder("plugins".into());
        m.set_mc_version("1.21.1-custom".into());
        m.set_mc_versions(ModelRc::new(VecModel::from(vec![
            "1.21.1-custom".into(),
            "".into(),
            "1.21.2".into(),
        ])));
        let weak = app.as_weak();
        m.on_source_selected(move |v| {
            weak.unwrap().global::<ModsModel>().set_source(v);
        });
        let weak = app.as_weak();
        m.on_version_selected(move |v| {
            weak.unwrap().global::<ModsModel>().set_mc_version(v);
        });
        let weak = app.as_weak();
        m.on_expand(move |key| {
            let app = weak.unwrap();
            let model = app.global::<ModsModel>();
            if model.get_expanded_key() == key {
                model.set_expanded_key("".into());
            } else {
                model.set_expanded_key(key);
            }
        });
        let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(128, 128);
        pixels
            .make_mut_slice()
            .fill(slint::Rgba8Pixel::new(0, 180, 100, 255));
        let icon = slint::Image::from_rgba8(pixels);
        m.set_remote_results(ModelRc::new(VecModel::from(
            (0..3)
                .map(|i| ModProject {
                    key: format!("modrinth:{i}").into(),
                    source: "modrinth".into(),
                    title: "Очень длинное название дополнения 日本語 с полным доступным текстом"
                        .into(),
                    description: "A deliberately long two-line description. "
                        .repeat(20)
                        .into(),
                    downloads: "156.0k".into(),
                    versions: "1.21.1, 1.21, 1.20.1".into(),
                    server_support: "required".into(),
                    installable: true,
                    icon: icon.clone(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )));
        app.show().unwrap();
        for lang in ["en", "ru"] {
            slint::select_bundled_translation(lang).unwrap();
            for light in [false, true] {
                app.global::<Theme>().set_surface1(if light {
                    slint::Color::from_rgb_u8(255, 255, 255)
                } else {
                    slint::Color::from_rgb_u8(17, 26, 46)
                });
                app.global::<Theme>().set_fg(if light {
                    slint::Color::from_rgb_u8(32, 33, 36)
                } else {
                    slint::Color::from_rgb_u8(230, 237, 247)
                });
                for (w, h) in [(1280., 820.), (940., 620.)] {
                    app.window().set_size(slint::LogicalSize::new(w, h));
                    m.set_active_page("installed".into());
                    turn().await;
                    assert!(
                        ElementHandle::find_by_element_id(&app, "ModsTab::restart-note")
                            .next()
                            .is_none()
                    );
                    let panel = element(&app, "ModsTab::installed-panel");
                    let before = (panel.absolute_position(), panel.size());
                    assert!(
                        ElementHandle::find_by_element_id(&app, "ModsTab::refresh-indicator")
                            .next()
                            .is_none()
                    );
                    m.set_refreshing(true);
                    turn().await;
                    let indicator = element(&app, "ModsTab::refresh-indicator");
                    assert_eq!(indicator.size(), slint::LogicalSize::new(34., 34.));
                    let refresh = element(&app, "ModsTab::refresh");
                    assert_eq!(refresh.accessible_enabled(), Some(false));
                    assert!(refresh
                        .accessible_label()
                        .unwrap()
                        .contains(if lang == "ru" {
                            "Обнов"
                        } else {
                            "Refreshing"
                        }));
                    let panel = element(&app, "ModsTab::installed-panel");
                    assert_eq!(
                        before,
                        (panel.absolute_position(), panel.size()),
                        "refresh must not move panel"
                    );
                    m.set_refreshing(false);
                    turn().await;
                    assert!(
                        ElementHandle::find_by_element_id(&app, "ModsTab::refresh-indicator")
                            .next()
                            .is_none()
                    );
                    m.set_active_page("search".into());
                    turn().await;
                    let mut toolbar = Vec::new();
                    for id in ["mc", "query", "clear", "provider", "local"] {
                        let e = element(&app, &format!("ModsTab::{id}"));
                        assert!((e.size().height - 34.).abs() < 0.1);
                        assert!(
                            e.absolute_position().x >= 0.
                                && e.absolute_position().x + e.size().width <= w + 0.1
                        );
                        for previous in &toolbar {
                            disjoint(previous, &e);
                        }
                        toolbar.push(e);
                    }
                    let clear = element(&app, "ModsTab::clear");
                    assert!(!clear.accessible_label().unwrap().is_empty());
                    let clear_caption = clear
                        .query_descendants()
                        .match_id("FileAction::caption")
                        .find_first()
                        .unwrap();
                    assert_eq!(
                        clear_caption.size().width,
                        0.,
                        "Clear is deliberately icon-only, not clipped label text"
                    );
                    let clear_icon = clear
                        .query_descendants()
                        .match_id("FileAction::glyph")
                        .find_first()
                        .unwrap();
                    inside(&clear_icon, &clear);
                    let rows = ElementHandle::find_by_element_id(&app, "ModsTab::project-row")
                        .collect::<Vec<_>>();
                    assert_eq!(rows.len(), 3);
                    let two_columns = w > 1000.;
                    assert_eq!(
                        (rows[0].absolute_position().y - rows[1].absolute_position().y).abs() < 0.1,
                        two_columns,
                        "responsive columns at {w}"
                    );
                    assert!(
                        (rows[0].size().width - rows[2].size().width).abs() < 0.1,
                        "odd final card does not stretch"
                    );
                    if two_columns {
                        assert!(
                            rows[0].absolute_position().x + rows[0].size().width + 11.9
                                <= rows[1].absolute_position().x
                        );
                    }
                    let content = element(&app, "ModsTab::content");
                    for row in &rows {
                        let bottom = content.absolute_position().y + content.size().height;
                        let over = row.absolute_position().y + row.size().height - bottom;
                        if over > 0. {
                            content.scroll(0., -over - 1.);
                            turn().await;
                        }
                        let mut parts = Vec::new();
                        for id in [
                            "artwork",
                            "title",
                            "description",
                            "downloads",
                            "compatibility",
                            "expand",
                            "install",
                        ] {
                            let e = row
                                .query_descendants()
                                .match_id(format!("ModProjectRow::{id}"))
                                .find_first()
                                .unwrap_or_else(|| panic!("{id} not visible at {w}×{h} ({lang})"));
                            inside(&e, row);
                            for previous in &parts {
                                disjoint(previous, &e);
                            }
                            parts.push(e);
                        }
                        let art = row
                            .query_descendants()
                            .match_id("ModProjectRow::artwork")
                            .find_first()
                            .unwrap();
                        assert_eq!(art.size(), slint::LogicalSize::new(40., 40.));
                        let image = art
                            .query_descendants()
                            .match_id("ModIcon::artwork")
                            .find_first()
                            .unwrap();
                        inside(&image, &art);
                        assert_eq!(image.size(), slint::LogicalSize::new(40., 40.));
                        let title = row
                            .query_descendants()
                            .match_id("ModProjectRow::title")
                            .find_first()
                            .unwrap();
                        assert!(title.accessible_label().unwrap().contains("日本語"));
                    }
                    content.scroll(0., 10000.);
                }
            }
        }
        slint::select_bundled_translation("en").unwrap();
        turn().await;
        let expand = element(&app, "ModProjectRow::expand");
        assert!(expand
            .accessible_label()
            .unwrap()
            .contains("Show screenshots"));
        expand.invoke_accessible_default_action();
        turn().await;
        assert_eq!(m.get_expanded_key(), "modrinth:0");
        assert!(expand
            .accessible_label()
            .unwrap()
            .contains("Hide screenshots"));
        key(&app, slint::platform::Key::Return);
        turn().await;
        assert!(m.get_expanded_key().is_empty());
        m.set_remote_results(ModelRc::new(VecModel::default()));
        m.set_query("".into());
        m.set_can_search(false);
        turn().await;
        let grid = element(&app, "ModsTab::results-grid");
        assert_eq!(grid.size().height, 28.);
        m.set_active_page("installed".into());
        let panel = element(&app, "ModsTab::installed-panel");
        let before = (panel.absolute_position(), panel.size());
        m.set_refreshing(true);
        turn().await;
        let panel = element(&app, "ModsTab::installed-panel");
        assert_eq!(
            before,
            (panel.absolute_position(), panel.size()),
            "empty refresh must not move panel"
        );
        m.set_refreshing(false);
        m.set_active_page("search".into());
        let provider = element(&app, "ModsTab::provider");
        provider
            .single_click(slint::platform::PointerEventButton::Left)
            .await;
        assert_eq!(provider.accessible_expanded(), Some(true));
        let logos =
            ElementHandle::find_by_element_id(&app, "ModsSelect::option-logo").collect::<Vec<_>>();
        assert_eq!(logos.len(), 2);
        for logo in logos {
            assert_eq!(logo.size(), slint::LogicalSize::new(16., 16.));
        }
        key(&app, slint::platform::Key::End);
        assert_eq!(m.get_source(), "curseforge");
        key(&app, slint::platform::Key::Escape);
        assert_eq!(provider.accessible_expanded(), Some(false));
        key(&app, slint::platform::Key::Home);
        assert_eq!(m.get_source(), "modrinth");
        turn().await;
        key(&app, slint::platform::Key::DownArrow);
        assert_eq!(
            m.get_source(),
            "curseforge",
            "traversal retains acknowledged row"
        );
        turn().await;
        key(&app, slint::platform::Key::UpArrow);
        assert_eq!(m.get_source(), "modrinth");
        let logo = provider
            .query_descendants()
            .match_id("ModsSelect::selected-logo")
            .find_first()
            .unwrap();
        inside(&logo, &provider);
        let mc = element(&app, "ModsTab::mc");
        mc.single_click(slint::platform::PointerEventButton::Left)
            .await;
        key(&app, slint::platform::Key::Escape);
        key(&app, slint::platform::Key::End);
        assert_eq!(m.get_mc_version(), "1.21.2");
        m.set_busy(true);
        provider.invoke_accessible_expand_action();
        assert_eq!(provider.accessible_expanded(), Some(false));
        assert_eq!(mc.accessible_enabled(), Some(false));
        app.hide().unwrap();
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get(), "all async scenarios completed");
}
