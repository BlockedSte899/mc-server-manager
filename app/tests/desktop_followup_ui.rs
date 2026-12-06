//! Synthetic gallery contract only: no production IO or runtime callbacks.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, ServersModel, WizardModel, WorldsModel};
use slint::{ComponentHandle, Model};
use std::time::{Duration, Instant};

fn e(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
async fn until(check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(5));
        let (tx, rx) = tokio::sync::oneshot::channel();
        slint::Timer::single_shot(Duration::from_millis(10), move || {
            let _ = tx.send(());
        });
        rx.await.unwrap();
    }
}
fn inside(item: &ElementHandle, frame: &ElementHandle) {
    let p = item.absolute_position();
    let b = frame.absolute_position();
    assert!(p.y >= b.y - 0.1 && p.y + item.size().height <= b.y + frame.size().height + 0.1);
}

#[test]
fn gallery_save_clear_snapshot_and_exact_last_world_policy_history_are_reachable() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app = AppWindow::new().unwrap();
        gallery::wire_view_only(&app);
        gallery::wire_display_names_demo(&app);
        app.show().unwrap();
        gallery::show(&app, "servers-reference", "en", false).unwrap();
        let m = app.global::<ServersModel>();
        let before = m.get_items().iter().collect::<Vec<_>>();
        m.invoke_rename("gallery-0".into());
        e(&app, "ServersScreen::name-input").set_accessible_value(" Changed / Мир ");
        e(&app, "ServersScreen::save-name").invoke_accessible_default_action();
        assert!(m.get_rename_saving());
        m.invoke_cancel_name();
        assert!(m.get_rename_open());
        until(|| !m.get_rename_saving()).await;
        assert!(!m.get_rename_open());
        let after = m.get_items().iter().collect::<Vec<_>>();
        assert_eq!(after[0].name, "Changed / Мир");
        assert_eq!(after[0].name_initial, "C");
        for i in 0..before.len() {
            let mut expected = before[i].clone();
            if i == 0 {
                expected.name = after[0].name.clone();
                expected.name_initial = after[0].name_initial.clone();
            }
            let actual = &after[i];
            // Slint Image(None) is not value-equal even to itself in 1.18.1.
            // Compare every scalar and actual image pixels, not Image PartialEq.
            assert_eq!(
                (
                    &actual.id,
                    &actual.core,
                    &actual.mc_version,
                    &actual.loader_version,
                    &actual.status,
                    &actual.name,
                    &actual.name_initial
                ),
                (
                    &expected.id,
                    &expected.core,
                    &expected.mc_version,
                    &expected.loader_version,
                    &expected.status,
                    &expected.name,
                    &expected.name_initial
                )
            );
            assert_eq!(
                (
                    actual.is_proxy,
                    actual.cpu_percent,
                    actual.mem_max_mib,
                    actual.mem_used_mib,
                    actual.players_online
                ),
                (
                    expected.is_proxy,
                    expected.cpu_percent,
                    expected.mem_max_mib,
                    expected.mem_used_mib,
                    expected.players_online
                )
            );
            assert_eq!(actual.icon.size(), expected.icon.size());
            assert_eq!(
                actual.icon.to_rgba8().map(|p| p.as_bytes().to_vec()),
                expected.icon.to_rgba8().map(|p| p.as_bytes().to_vec())
            );
        }
        gallery::show(&app, "wizard-loader", "en", false).unwrap();
        gallery::wire_wizard_demo(&app);
        let w = app.global::<WizardModel>();
        w.invoke_core_edited("fabric".into());
        w.invoke_version_edited("1.21.1".into());
        assert!(w.get_loading_loaders());
        w.invoke_loader_edited("manual".into());
        w.invoke_loader_edited("".into());
        until(|| !w.get_loading_loaders() && !w.get_loading_versions()).await;
        assert_eq!(
            w.get_loader_version(),
            "",
            "late canned catalog respects deliberate clearing"
        );
        w.invoke_snapshots_edited(true);
        w.invoke_snapshots_edited(false);
        until(|| !w.get_loading_versions()).await;
        assert!(!w.get_versions().iter().any(|v| v.contains("snapshot")));
        assert_eq!(w.get_mc_version(), "1.21.1");

        gallery::wire_worlds_demo(&app);
        gallery::wire_backups_demo(&app);
        for (width, height) in [(940., 620.), (1280., 820.)] {
            for lang in ["en", "ru"] {
                gallery::show(&app, "backups-many-worlds", lang, false).unwrap();
                app.window().set_size(slint::LogicalSize::new(width, 6000.));
                let last = ElementHandle::find_by_element_id(&app, "BackupsPage::manual-checkbox")
                    .last()
                    .unwrap();
                let exact = "World 79 — Длинное имя мира 日本語";
                assert_eq!(last.accessible_label().as_deref(), Some(exact));
                let policy = e(&app, "BackupsPage::scheduler");
                let history = e(&app, "BackupsPage::history");
                app.window()
                    .set_size(slint::LogicalSize::new(width, height));
                let outer = e(&app, "BackupsPage::content");
                outer.scroll(0., -100000.);
                // Reveal the exact last checkbox through the same outer scroll.
                outer.scroll(
                    0.,
                    outer.absolute_position().y + 8. - last.absolute_position().y,
                );
                inside(&last, &outer);
                last.single_click(slint::platform::PointerEventButton::Left)
                    .await;
                let worlds = app.global::<WorldsModel>();
                assert_eq!(worlds.get_manual_count(), 1);
                assert_eq!(
                    worlds
                        .get_manual_worlds()
                        .iter()
                        .filter(|r| r.selected)
                        .map(|r| r.name)
                        .collect::<Vec<_>>(),
                    [exact]
                );
                let choices = worlds.get_manual_worlds().iter().collect::<Vec<_>>();
                outer.scroll(0., -100000.);
                inside(&history, &outer);
                outer.scroll(
                    0.,
                    outer.absolute_position().y + 8. - policy.absolute_position().y,
                );
                inside(&policy, &outer);
                assert_eq!(
                    e(&app, "BackupsPage::auto-days")
                        .accessible_value()
                        .as_deref(),
                    Some("3")
                );
                assert_eq!(
                    e(&app, "BackupsPage::auto-keep")
                        .accessible_value()
                        .as_deref(),
                    Some("21")
                );
                worlds.invoke_create_manual();
                assert!(worlds
                    .get_backups()
                    .row_data(0)
                    .unwrap()
                    .name
                    .starts_with(exact));
                assert_eq!(
                    worlds.get_manual_worlds().iter().collect::<Vec<_>>(),
                    choices
                );
                outer.scroll(0., 100000.);
                assert_eq!(
                    e(&app, "BackupsPage::create-manual").accessible_enabled(),
                    Some(true)
                );
            }
        }
        app.hide().unwrap();
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}
