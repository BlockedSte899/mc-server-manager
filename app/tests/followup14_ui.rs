//! Synthetic presentation/input only, no production IO or native GUI.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ModsModel, SettingsModel};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize};
use std::{cell::Cell, rc::Rc};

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
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(());
    })
    .unwrap();
    rx.await.unwrap();
}
fn focused(button: &ElementHandle, kind: &str) -> bool {
    button
        .query_descendants()
        .match_id(format!("{kind}::probe-focus"))
        .find_first()
        .unwrap()
        .accessible_label()
        .as_deref()
        == Some("focused")
}
fn tab_to(app: &AppWindow, button: &ElementHandle, kind: &str) {
    for _ in 0..120 {
        key(app, Key::Tab);
        if focused(button, kind) {
            return;
        }
    }
    panic!("Tab did not reach {:?}", button.id());
}
#[test]
fn wide_settings_full_row_gallery_viewer_and_pointer_keyboard_activation_matrix() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        for font in ["system", "monocraft"] {
            let app = AppWindow::new().unwrap();
            gallery::wire_view_only(&app);
            assert!(mc_server_manager_lib::font_view::apply_startup(
                &app, font, "dejavu"
            ));
            app.show().unwrap();
            for lang in ["en", "ru"] {
                for light in [false, true] {
                    for (w, h) in [(940., 620.), (1280., 820.), (1600., 1030.)] {
                        app.window().set_size(LogicalSize::new(w, h));
                        gallery::show(&app, "settings-fonts", lang, light).unwrap();
                        turn().await;
                        let side = e(&app, "SettingsScreen::sidebar");
                        let scroll = e(&app, "SettingsScreen::scroll");
                        assert_eq!(side.absolute_position().x, 16.);
                        assert!(
                            (scroll.absolute_position().x + scroll.size().width - (w - 16.)).abs()
                                < 1.
                        );
                        for id in ["font-ui-system", "font-ui-dejavu", "font-ui-monocraft"] {
                            let button = e(&app, &format!("SettingsScreen::{id}"));
                            assert_eq!(button.size().height, 28.);
                            let caption = button
                                .query_descendants()
                                .match_id("FileAction::caption")
                                .find_first()
                                .unwrap();
                            assert!(
                                (caption.absolute_position().x + caption.size().width / 2.
                                    - button.absolute_position().x
                                    - button.size().width / 2.)
                                    .abs()
                                    < 1.
                            );
                        }
                        gallery::show(&app, "plugins-reference-long", lang, light).unwrap();
                        let _fixture = gallery::wire_plugins_demo(&app);
                        app.global::<ModsModel>()
                            .invoke_select_page("search".into());
                        turn().await;
                        let cards = ElementHandle::find_by_element_id(&app, "ModsTab::project-row")
                            .collect::<Vec<_>>();
                        assert_eq!(cards.len(), 3);
                        let index = if w > 1000. { 1 } else { 0 };
                        let row_y = cards[index].absolute_position().y;
                        ElementHandle::find_by_element_id(&app, "ModProjectRow::expand")
                            .nth(index)
                            .unwrap()
                            .invoke_accessible_default_action();
                        turn().await;
                        let grid = e(&app, "ModsTab::results-grid");
                        let preview = e(&app, "ModsTab::inline-preview");
                        assert_eq!(preview.size().width, grid.size().width);
                        assert_eq!(preview.absolute_position().x, grid.absolute_position().x);
                        assert!((preview.absolute_position().y - row_y - 140.).abs() < 1.);
                        assert!(
                            cards[2].absolute_position().y
                                >= preview.absolute_position().y + preview.size().height
                        );
                        let size = app.window().size();
                        let m = app.global::<ModsModel>();
                        m.invoke_view_image(m.get_expanded_key(), 0);
                        turn().await;
                        assert_eq!(m.get_viewer_index(), 0);
                        assert_eq!(app.window().size(), size);
                        let image = e(&app, "ModImageViewer::enlarged-image");
                        assert!(image.size().width > 800. && image.size().height > 400.);
                        key(&app, Key::RightArrow);
                        assert_eq!(m.get_viewer_index(), 1);
                        key(&app, Key::LeftArrow);
                        assert_eq!(m.get_viewer_index(), 0);
                        key(&app, Key::Escape);
                        assert_eq!(m.get_viewer_index(), -1);
                    }
                }
            }
            gallery::show(&app, "settings-fonts", "en", false).unwrap();
            let calls = Rc::new(Cell::new(0));
            let record = calls.clone();
            app.global::<SettingsModel>()
                .on_select_font(move |_, _| record.set(record.get() + 1));
            let button = e(&app, "SettingsScreen::font-ui-monocraft");
            button.single_click(PointerEventButton::Left).await;
            assert_eq!(calls.get(), 1);
            assert!(!focused(&button, "FileAction"));
            key(&app, " ");
            assert_eq!(calls.get(), 1, "pointer does not arm Space repeat");
            tab_to(&app, &button, "FileAction");
            key(&app, " ");
            assert_eq!(calls.get(), 2, "real Tab + Space still activates");
            app.global::<ModsModel>().set_delete_confirm(true);
            let calls = Rc::new(Cell::new(0));
            let record = calls.clone();
            app.global::<ModsModel>()
                .on_confirm_delete(move |_| record.set(record.get() + 1));
            turn().await;
            // Model dialog is under ServerScreen, not Settings.
            gallery::show(&app, "plugins-reference-long", "en", false).unwrap();
            app.global::<ModsModel>().set_delete_confirm(true);
            turn().await;
            let confirm = e(&app, "ModDeleteDialog::confirm");
            confirm.single_click(PointerEventButton::Left).await;
            assert_eq!(calls.get(), 1);
            key(&app, " ");
            assert_eq!(calls.get(), 1);
            tab_to(&app, &confirm, "ActionButton");
            key(&app, " ");
            assert_eq!(calls.get(), 2);
            app.hide().unwrap();
        }
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    // Hiding the first font fixture must not terminate the async matrix before
    // the second window's first awaited click/turn. Completion quits explicitly.
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get());
}
