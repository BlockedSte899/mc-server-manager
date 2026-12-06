//! Independent wording regression: remains executable even if another
//! optional-font workspace regression fails. No catalog/download/install IO.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{font_view, AppWindow, WizardModel};
use slint::{ComponentHandle, LogicalSize};

#[test]
fn wizard_spigot_bukkit_actual_getbukkit_hint_en_ru_system_and_monocraft() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    for ui in ["system", "monocraft"] {
        let app = AppWindow::new().unwrap();
        assert!(font_view::apply_startup(&app, ui, "dejavu"));
        gallery::wire_view_only(&app);
        app.show().unwrap();
        for lang in ["en", "ru"] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                app.window().set_size(LogicalSize::new(w, h));
                gallery::show(&app, "wizard", lang, false).unwrap();
                for core in ["spigot", "bukkit"] {
                    app.global::<WizardModel>().set_core(core.into());
                    let scroll = ElementHandle::find_by_element_id(&app, "WizardScreen::body")
                        .next()
                        .unwrap();
                    scroll.scroll(0., 100000.);
                    let mut observed = false;
                    for _ in 0..35 {
                        if let Some(hint) =
                            ElementHandle::find_by_element_id(&app, "WizardScreen::core-help-text")
                                .next()
                        {
                            let (p, s, q, t) = (
                                hint.absolute_position(),
                                hint.size(),
                                scroll.absolute_position(),
                                scroll.size(),
                            );
                            if p.y >= q.y && p.y + s.height <= q.y + t.height {
                                assert!(
                                    p.x >= q.x
                                        && p.x + s.width <= q.x + t.width + 0.1
                                        && s.height > 0.
                                );
                                let expected = if lang == "ru" {
                                    "Готовый JAR Spigot/CraftBukkit загружается с GetBukkit, а не собирается локально через BuildTools. Доступность зависит от версии."
                                } else {
                                    "Downloads a prebuilt Spigot/CraftBukkit JAR from GetBukkit, not a local BuildTools build. Availability depends on the version."
                                };
                                assert_eq!(hint.accessible_label().as_deref(), Some(expected));
                                observed = true;
                                break;
                            }
                        }
                        scroll.scroll(0., -60.);
                    }
                    assert!(
                        observed,
                        "actual hint unreachable {ui} {lang} {w}x{h} {core}"
                    );
                    eprintln!("actual GetBukkit hint PASS {ui} {lang} {w}x{h} {core}");
                }
            }
        }
        app.hide().unwrap();
    }
}
