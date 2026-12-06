//! Synthetic production gallery only; not a native pixel/capture verdict.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, CoreChangeModel, LaunchModel, ServerView, Theme};
use slint::ComponentHandle;
#[test]
fn neutral_zinc_icon2_gallery_servers_settings_and_core_dialog_both_sizes_locales() {
    fn luminance(rgb: &[f64]) -> f64 {
        let v = rgb
            .iter()
            .map(|v| {
                let c = v / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            })
            .collect::<Vec<_>>();
        0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]
    }
    fn contrast(a: &[f64], b: &[f64]) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    let mut observed_fields = 0;
    let mut observed_selectors = 0;
    for lang in ["en", "ru"] {
        for (w, h) in [(940., 620.), (1280., 820.)] {
            app.window().set_size(slint::LogicalSize::new(w, h));
            for preset in [
                "servers",
                "settings-interface",
                "settings-general",
                "launch",
                "core-change",
                "core-change-uncertain",
            ] {
                for theme in ["kanagawa-paper", "zinc", "light", "dark"] {
                    gallery::show(&app, preset, lang, theme == "light").unwrap();
                    gallery::palette_named(&app, theme);
                    if theme == "zinc" {
                        let t = app.global::<Theme>();
                        assert_eq!(
                            (
                                t.get_surface0().red(),
                                t.get_surface0().green(),
                                t.get_surface0().blue()
                            ),
                            (23, 27, 32)
                        );
                        assert_eq!(
                            (
                                t.get_accent().red(),
                                t.get_accent().green(),
                                t.get_accent().blue()
                            ),
                            (171, 192, 200)
                        );
                        let c = t.get_control_border();
                        assert_eq!(
                            format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()),
                            mc_server_manager_lib::services::theme::ZINC_CONTROL_BORDER
                        );
                        assert_eq!((c.red(), c.green(), c.blue()), (127, 137, 151));
                        for surface in [
                            t.get_surface0(),
                            t.get_surface1(),
                            t.get_surface2(),
                            t.get_surface3(),
                        ] {
                            assert!(
                                contrast(
                                    &[127., 137., 151.],
                                    &[
                                        surface.red().into(),
                                        surface.green().into(),
                                        surface.blue().into()
                                    ]
                                ) >= 3.
                            );
                        }
                        for (id, count) in [
                            ("ThemedLineEdit::probe-control-paints", &mut observed_fields),
                            (
                                "ThemedComboBox::probe-control-paints",
                                &mut observed_selectors,
                            ),
                        ] {
                            for p in ElementHandle::find_by_element_id(&app, id) {
                                let label = p.accessible_label().unwrap();
                                let paints = label
                                    .split(';')
                                    .map(|s| {
                                        s.split(',')
                                            .map(|v| v.parse::<f64>().unwrap())
                                            .collect::<Vec<_>>()
                                    })
                                    .collect::<Vec<_>>();
                                assert!(
                                    contrast(&paints[0], &paints[1]) >= 3.,
                                    "actual {id} paints: {label}"
                                );
                                *count += 1;
                            }
                        }
                    } else if theme == "kanagawa-paper" {
                        let t = app.global::<Theme>();
                        let c = t.get_control_border();
                        assert_eq!(
                            format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()),
                            mc_server_manager_lib::services::theme::KANAGAWA_CONTROL_BORDER
                        );
                        for id in [
                            "ThemedLineEdit::probe-control-paints",
                            "ThemedComboBox::probe-control-paints",
                        ] {
                            for p in ElementHandle::find_by_element_id(&app, id) {
                                let label = p.accessible_label().unwrap();
                                let paints = label
                                    .split(';')
                                    .map(|s| {
                                        s.split(',')
                                            .map(|v| v.parse::<f64>().unwrap())
                                            .collect::<Vec<_>>()
                                    })
                                    .collect::<Vec<_>>();
                                assert!(
                                    contrast(&paints[0], &paints[1]) >= 3.,
                                    "Kanagawa actual {id} paints: {label}"
                                );
                            }
                        }
                    } else {
                        assert_eq!(
                            app.global::<Theme>().get_control_border(),
                            app.global::<Theme>().get_edge(),
                            "legacy/light token unchanged"
                        );
                    }
                    if preset.starts_with("core-change") {
                        let v = app.global::<ServerView>();
                        let m = app.global::<CoreChangeModel>();
                        let l = app.global::<LaunchModel>();
                        assert_eq!(v.get_core(), "paper");
                        assert_eq!(v.get_core_label(), "PAPER");
                        assert_eq!(m.get_current(), v.get_core());
                        assert_eq!(m.get_minecraft(), v.get_version());
                        assert!(!v.get_is_proxy());
                        assert!(v.get_uses_plugins());
                        assert!(v.get_loader().is_empty() && l.get_current_loader().is_empty());
                        assert!(!l.get_needs_loader());
                        let apply =
                            ElementHandle::find_by_element_id(&app, "CoreChangeDialog::apply")
                                .next()
                                .unwrap();
                        let p = apply.absolute_position();
                        let s = apply.size();
                        assert!(
                            p.x >= 0.
                                && p.y >= 0.
                                && p.x + s.width <= w + 0.1
                                && p.y + s.height <= h + 0.1
                        );
                    }
                }
            }
        }
    }
    assert!(
        observed_fields > 0 && observed_selectors > 0,
        "actual shared controls, not token-only checks"
    );
    app.hide().unwrap();
}
