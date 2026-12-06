//! Testing-backend geometry and controlled input. Native rendering is a separate checkpoint.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ModsModel, SettingsModel, ToastItem, ToastsModel};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, ModelRc, VecModel};
use std::{cell::Cell, rc::Rc};

fn get(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn absent(app: &AppWindow, id: &str) -> bool {
    ElementHandle::find_by_element_id(app, id).next().is_none()
}
fn key(app: &AppWindow, k: impl Into<slint::SharedString>) {
    let text = k.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn scroll(app: &AppWindow, x: f32, y: f32, delta_x: f32, delta_y: f32) {
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(x, y),
        delta_x,
        delta_y,
    });
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(());
    })
    .unwrap();
    rx.await.unwrap();
}

fn check_close_bounds(
    app: &AppWindow,
    w: f32,
    h: f32,
    content: &ElementHandle,
    lang: &str,
) -> ElementHandle {
    let close = get(app, "ModGallery::close-preview");
    let tray = get(app, "ModsTab::inline-preview");
    let header = get(app, "ModGallery::preview-status");
    let images = get(app, "ModGallery::gallery");
    let first_image = get(app, "ModGallery::preview-image");
    assert_eq!(close.size(), LogicalSize::new(28., 28.));
    assert_eq!(
        close.accessible_label().unwrap(),
        if lang == "ru" {
            "Закрыть предпросмотр"
        } else {
            "Close preview"
        }
    );
    let p = close.absolute_position();
    let t = tray.absolute_position();
    let c = content.absolute_position();
    assert!((p.x + 28. + 8. - t.x - tray.size().width).abs() < 0.1);
    assert!((p.y - t.y - 5.).abs() < 0.1);
    assert!(p.x >= c.x && p.y >= c.y && p.x + 28. <= w && p.y + 28. <= h);
    assert!(p.x + 28. <= c.x + content.size().width && p.y + 28. <= c.y + content.size().height);
    assert!(header.absolute_position().x + header.size().width + 7. <= p.x);
    assert!(p.y + 28. < images.absolute_position().y);
    assert!(p.y + 28. < first_image.absolute_position().y);
    assert!(first_image.absolute_position().y < c.y + content.size().height);
    close
}

#[test]
fn mods_centered_workspaces_inline_scroll_and_controlled_switches() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let done = Rc::new(Cell::new(false));
    let completed = done.clone();
    slint::spawn_local(async move {
        let app = AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        app.show().unwrap();
        for lang in ["en", "ru"] {
            for light in [false, true] {
                for (w, h) in [(1280., 820.), (940., 620.)] {
                    app.window().set_size(LogicalSize::new(w, h));
                    gallery::show(&app, "plugins-reference-long", lang, light).unwrap();
                    let _fixture = gallery::wire_plugins_demo(&app);
                    turn().await;
                    let navigation = get(&app, "ModsTab::navigation");
                    assert!(
                        (navigation.absolute_position().x + navigation.size().width / 2. - w / 2.)
                            .abs()
                            < 1.
                    );
                    assert_eq!(navigation.size().height, 42.);
                    let title = get(&app, "ModsTab::installed-title");
                    let installed_title_x = title.absolute_position().x;
                    let count = get(&app, "ModsTab::installed-count");
                    let position =
                        |e: &ElementHandle| e.absolute_position().y + e.size().height / 2.;
                    assert!((position(&title) - position(&count)).abs() < 1.);
                    assert!(
                        (count.absolute_position().x
                            - title.absolute_position().x
                            - title.size().width
                            - 8.)
                            .abs()
                            < 1.
                    );
                    assert_eq!(
                        count.accessible_label().unwrap(),
                        if lang == "ru" {
                            "Установлено файлов: 2"
                        } else {
                            "2 installed"
                        }
                    );
                    let row = get(&app, "ModsTab::installed-row");
                    assert_eq!(row.size().height, 48.);
                    assert!(
                        absent(&app, "ModsTab::query") && absent(&app, "ModsTab::restart-note")
                    );
                    let toggle = get(&app, "InstalledModRow::toggle");
                    let old = toggle.accessible_checked().unwrap();
                    toggle
                        .single_click(slint::platform::PointerEventButton::Left)
                        .await;
                    assert_eq!(
                        get(&app, "InstalledModRow::toggle").accessible_checked(),
                        Some(!old)
                    );
                    key(&app, " ");
                    let toggle = get(&app, "InstalledModRow::toggle");
                    assert_eq!(toggle.accessible_checked(), Some(!old));
                    let name = get(&app, "InstalledModRow::name");
                    let update = get(&app, "InstalledModRow::update");
                    let delete = get(&app, "InstalledModRow::delete");
                    assert!(
                        toggle.absolute_position().x + toggle.size().width + 32.
                            <= name.absolute_position().x
                    );
                    assert!(
                        name.absolute_position().x + name.size().width
                            <= update.absolute_position().x
                    );
                    assert!(
                        update.absolute_position().x + update.size().width
                            <= delete.absolute_position().x
                    );
                    get(&app, "ModsTab::search-tab").invoke_accessible_default_action();
                    turn().await;
                    assert!(absent(&app, "ModsTab::installed-panel"));
                    let content = get(&app, "ModsTab::content");
                    assert_eq!(
                        installed_title_x,
                        content.absolute_position().x,
                        "no inset around Installed"
                    );
                    let cards = ElementHandle::find_by_element_id(&app, "ModsTab::project-row")
                        .collect::<Vec<_>>();
                    assert!(cards.len() >= 2, "present cards {lang} {light} {w}×{h}");
                    let selected = &cards[0];
                    let below = if w > 1000. { &cards[2] } else { &cards[1] };
                    let rel_before = below.absolute_position().y - selected.absolute_position().y;
                    assert_eq!(rel_before, 144.);
                    get(&app, "ModProjectRow::expand").invoke_accessible_default_action();
                    turn().await;
                    let panel = get(&app, "ModsTab::inline-preview");
                    let grid = get(&app, "ModsTab::results-grid");
                    assert_eq!(panel.size().width, grid.size().width);
                    assert_eq!(panel.absolute_position().x, selected.absolute_position().x);
                    assert_eq!(
                        panel.absolute_position().y,
                        selected.absolute_position().y + selected.size().height + 8.
                    );
                    assert!(
                        (below.absolute_position().y
                            - selected.absolute_position().y
                            - rel_before
                            - 196.)
                            .abs()
                            < 0.1
                    );
                    if w > 1000. {
                        assert_eq!(
                            cards[1].absolute_position().y,
                            selected.absolute_position().y
                        );
                    }
                    let p = content.absolute_position();
                    scroll(
                        &app,
                        p.x + content.size().width - 17.,
                        p.y + content.size().height / 2.,
                        0.,
                        -130.,
                    );
                    let preview = get(&app, "ModGallery::gallery");
                    let image = get(&app, "ModGallery::preview-image");
                    assert_eq!(image.size(), LogicalSize::new(224., 128.));
                    assert!(image.absolute_position().x >= preview.absolute_position().x);
                    let q = preview.absolute_position();
                    let before = image.absolute_position().x;
                    let mid = (q.y + 30.)
                        .max(p.y + 4.)
                        .min(p.y + content.size().height - 4.);
                    scroll(&app, q.x + 20., mid, -160., 0.);
                    if w > 1000. {
                        assert!(
                            image.absolute_position().x < before,
                            "bounded preview scroll"
                        );
                    }
                    scroll(
                        &app,
                        p.x + content.size().width - 17.,
                        p.y + content.size().height / 2.,
                        0.,
                        10000.,
                    );
                    check_close_bounds(&app, w, h, &content, lang)
                        .invoke_accessible_default_action();
                    turn().await;
                    assert!(absent(&app, "ModsTab::inline-preview"));
                    assert_eq!(
                        below.absolute_position().y - selected.absolute_position().y,
                        rel_before
                    );
                    ElementHandle::find_by_element_id(&app, "ModProjectRow::expand")
                        .nth(1)
                        .unwrap()
                        .invoke_accessible_default_action();
                    turn().await;
                    let second_panel = get(&app, "ModsTab::inline-preview");
                    assert_eq!(
                        second_panel.absolute_position().x,
                        grid.absolute_position().x
                    );
                    if w < 1000. {
                        scroll(
                            &app,
                            p.x + content.size().width - 17.,
                            p.y + content.size().height / 2.,
                            0.,
                            -190.,
                        );
                    }
                    check_close_bounds(&app, w, h, &content, lang)
                        .single_click(slint::platform::PointerEventButton::Left)
                        .await;
                    turn().await;
                    assert!(absent(&app, "ModsTab::inline-preview"));
                    let m = app.global::<ModsModel>();
                    assert!(m.get_progress().is_empty());
                }
            }
        }

        gallery::show(&app, "settings-interface", "en", false).unwrap();
        let settings = app.global::<SettingsModel>();
        settings.set_autostart_known(true);
        settings.set_autostart(false);
        let edits = Rc::new(Cell::new(0));
        let calls = edits.clone();
        settings.on_set_autostart(move |desired| {
            assert!(desired);
            calls.set(calls.get() + 1);
        });
        turn().await;
        let switch = get(&app, "SettingsScreen::autostart");
        switch.invoke_accessible_default_action();
        assert_eq!(edits.get(), 1);
        assert_eq!(
            switch.accessible_checked(),
            Some(false),
            "failed request must not change local value"
        );
        settings.set_autostart(true);
        assert_eq!(
            switch.accessible_checked(),
            Some(true),
            "external refresh retains binding"
        );
        settings.set_autostart_known(false);
        switch.invoke_accessible_default_action();
        assert_eq!(edits.get(), 1, "disabled switch consumes no intent");
        let tray = get(&app, "SettingsScreen::tray-enabled");
        tray.single_click(slint::platform::PointerEventButton::Left)
            .await;
        let toggled = settings.get_tray_enabled();
        key(&app, Key::Return);
        assert_eq!(settings.get_tray_enabled(), toggled);
        toast_stack_sizes_to_single_wrapped_and_scrolling_content(&app).await;
        app.hide().unwrap();
        completed.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    assert!(done.get());
}

async fn toast_stack_sizes_to_single_wrapped_and_scrolling_content(app: &AppWindow) {
    app.window().set_size(LogicalSize::new(940., 620.));
    let toasts = app.global::<ToastsModel>();
    let set = |messages: &[&str]| {
        toasts.set_items(ModelRc::new(VecModel::from(
            messages
                .iter()
                .map(|text| ToastItem {
                    message: (*text).into(),
                    kind: "error".into(),
                })
                .collect::<Vec<_>>(),
        )));
    };
    set(&["Deleted: 1"]);
    turn().await;
    let stack = get(app, "AppWindow::toast-stack");
    let card = get(app, "AppWindow::toast-card");
    let text = get(app, "ToastCard::message");
    assert_eq!(card.size().height, 36.);
    assert_eq!(stack.size().height, 36.);
    assert_eq!(card.absolute_position().y + card.size().height, 596.);
    let top = text.absolute_position().y - card.absolute_position().y;
    assert!((top * 2. + text.size().height - card.size().height).abs() <= 1.);
    let short = text.size().height;

    let wrapped = "Не удалось обновить выбранные файлы: сервер не вернул совместимую версию. Вернитесь к списку и взгляните на сведения о файле.";
    set(&["Deleted: 1", wrapped]);
    turn().await;
    let cards = ElementHandle::find_by_element_id(app, "AppWindow::toast-card").collect::<Vec<_>>();
    assert_eq!(cards.len(), 2);
    let views =
        ElementHandle::find_by_element_id(app, "ToastCard::message-view").collect::<Vec<_>>();
    assert_eq!(views[1].accessible_label().unwrap(), wrapped);
    assert!(views[1].size().height > short);
    assert_eq!(
        cards[1].absolute_position().y - cards[0].absolute_position().y,
        44.
    );
    assert_eq!(stack.size().height, 44. + cards[1].size().height);

    // Independently measure four complete lines with the same style. The
    // overflow viewport must have this height rather than an arbitrary cap.
    let four =
        "Не удалось прочитать файл.\nПроверьте параметры.\nСведения сохранены.\nПовторите попытку.";
    set(&[four, "Deleted: 1"]);
    turn().await;
    let view = get(app, "ToastCard::message-view");
    let text = get(app, "ToastCard::message");
    let four_lines = text.size().height;
    assert_eq!(view.size().height, four_lines);
    assert_eq!(text.absolute_position().y, view.absolute_position().y);

    let long = format!(
        "Первое сообщение об ошибке. {}\nПоследняя строка: сведения сохранены.",
        wrapped.repeat(12)
    );
    set(&[&long, "Deleted: 1"]);
    turn().await;
    let view = get(app, "ToastCard::message-view");
    let text = get(app, "ToastCard::message");
    let card = get(app, "AppWindow::toast-card");
    assert_eq!(view.accessible_label().unwrap(), long.as_str());
    assert_eq!(view.size().height, four_lines);
    assert_eq!(text.absolute_position().y, view.absolute_position().y);
    assert_eq!(card.size().height, four_lines + 16.);
    assert_eq!(stack.size().height, card.size().height + 44.);
    assert!(text.size().height > view.size().height);
    let pos = view.absolute_position();
    let before = text.absolute_position().y;
    scroll(app, pos.x + 20., pos.y + 15., 0., -32.);
    assert!(
        text.absolute_position().y < before,
        "long message can scroll within its card"
    );
    scroll(app, pos.x + 20., pos.y + 15., 0., -10_000.);
    turn().await;
    let end = text.absolute_position().y + text.size().height;
    assert!(
        (end - pos.y - four_lines).abs() <= 1.,
        "full text reaches the viewport end"
    );
    assert_eq!(view.accessible_label().unwrap(), long.as_str());
    let cards = ElementHandle::find_by_element_id(app, "AppWindow::toast-card").collect::<Vec<_>>();
    assert_eq!(cards[1].size().height, 36.);
    assert_eq!(
        cards[1].absolute_position().y,
        card.absolute_position().y + card.size().height + 8.
    );

    set(&[&long, &long, &long, &long, &long]);
    turn().await;
    let card = get(app, "AppWindow::toast-card");
    assert_eq!(stack.size().height, 240.);
    let pos = stack.absolute_position();
    let before = card.absolute_position().y;
    scroll(app, pos.x + 8., pos.y + 100., 0., -82.);
    assert!(
        card.absolute_position().y < before,
        "multi-toast stack scrolls independently"
    );
    set(&[]);
    turn().await;
    assert_eq!(stack.size().height, 0.);
}
