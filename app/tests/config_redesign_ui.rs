//! One exact backend, actual asynchronous completion, synthetic data only.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::*;
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
fn e(a: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(a, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn key(a: &AppWindow, t: impl Into<slint::SharedString>) {
    let t = t.into();
    a.window()
        .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    a.window()
        .dispatch_event(WindowEvent::KeyReleased { text: t });
}
fn click(a: &AppWindow, id: &str) {
    click_element(a, &e(a, id));
}
fn click_element(a: &AppWindow, e: &ElementHandle) {
    let p = e.absolute_position();
    let s = e.size();
    let position = slint::LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
    click_at(a, position);
}
fn click_at(a: &AppWindow, position: slint::LogicalPosition) {
    a.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    a.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    a.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end);
        turn().await;
    }
}
fn bounds(a: &AppWindow, id: &str, w: f32, h: f32) {
    let p = e(a, id).absolute_position();
    let s = e(a, id).size();
    assert!(
        p.x >= 0. && p.y >= 0. && p.x + s.width <= w + 0.1 && p.y + s.height <= h + 0.1,
        "{id}: {p:?} {s:?}"
    );
}
fn toggle(a: &AppWindow) -> ElementHandle {
    ElementHandle::find_by_element_id(a, "QuickPropertyRow::toggle")
        .find(|e| e.accessible_label().unwrap().ends_with(" · online-mode"))
        .unwrap()
}
fn scroll_state(a: &AppWindow, id: &str) -> Vec<f32> {
    e(a, id)
        .accessible_label()
        .unwrap()
        .split(';')
        .map(|s| s.replace(',', ".").parse().unwrap())
        .collect()
}
fn config_viewport(a: &AppWindow) -> ElementHandle {
    e(a, "ConfigTab::body")
        .query_descendants()
        .match_id("ScrollView::flickable")
        .find_first()
        .unwrap()
}
fn outer_wheel(a: &AppWindow, viewport: &ElementHandle, delta_y: f32) {
    let v = viewport.absolute_position();
    assert!(viewport.size().width > 4. && viewport.size().height > 4.);
    // Unlike ElementHandle::scroll at the body center, this cannot land in
    // Raw's nested scrollport. It is genuine wheel input, not a property write.
    a.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(v.x + 2., v.y + viewport.size().height / 2.),
        delta_x: 0.,
        delta_y,
    });
}
fn inside_viewport(item: &ElementHandle, viewport: &ElementHandle) {
    let p = item.absolute_position();
    let s = item.size();
    let v = viewport.absolute_position();
    let vs = viewport.size();
    assert!(
        p.x >= v.x - 0.1
            && p.y >= v.y - 0.1
            && p.x + s.width <= v.x + vs.width + 0.1
            && p.y + s.height <= v.y + vs.height + 0.1,
        "{:?}: {p:?}/{s:?} outside Config viewport {v:?}/{vs:?}",
        item.id()
    );
}
async fn outer_top(a: &AppWindow) -> ElementHandle {
    let viewport = config_viewport(a);
    outer_wheel(a, &viewport, 100000.);
    turn().await;
    assert!(
        scroll_state(a, "ConfigTab::scroll-probe")[0].abs() < 0.1,
        "Config phase requires a measured outer top, not an assumed fixture reset"
    );
    viewport
}
async fn reveal_config_control(a: &AppWindow, id: &str, property: Option<&str>) -> ElementHandle {
    let viewport = outer_top(a).await;
    // Searches omit fully clipped items. Discover with bounded real wheel
    // input, then retain the actual handle while aligning its visible top.
    for _ in 0..32 {
        if let Some(item) = ElementHandle::find_by_element_id(a, id).find(|item| {
            property.is_none_or(|key| {
                item.accessible_label()
                    .is_some_and(|label| label.ends_with(&format!(" · {key}")))
            })
        }) {
            outer_wheel(
                a,
                &viewport,
                viewport.absolute_position().y + 8. - item.absolute_position().y,
            );
            turn().await;
            if item.size().height <= viewport.size().height - 16. {
                inside_viewport(&item, &viewport);
            } else {
                // Raw is deliberately taller than the viewport. Its top,
                // paint probe and native click point must still be visible.
                let top = item.absolute_position().y;
                let v = viewport.absolute_position().y;
                assert!(top >= v && top + 40. <= v + viewport.size().height);
            }
            assert!(item.is_valid());
            return item;
        }
        outer_wheel(a, &viewport, -viewport.size().height / 2.);
        turn().await;
    }
    panic!("cannot scroll to required Config control {id}, property {property:?}");
}
fn raw_paint(raw: &ElementHandle, viewport: &ElementHandle) -> (String, bool) {
    // Scope the public id to THIS live editor, not another window/instance or
    // an arbitrary TestProbe alias. Search deliberately requires visibility.
    let probes = raw
        .query_descendants()
        .match_id("ThemedTextEdit::paint-probe")
        .find_all();
    assert_eq!(
        probes.len(),
        1,
        "one visible raw paint probe: editor {:?}/{:?}, viewport {:?}/{:?}",
        raw.absolute_position(),
        raw.size(),
        viewport.absolute_position(),
        viewport.size()
    );
    let probe = &probes[0];
    assert_eq!(probe.size(), slint::LogicalSize::new(1., 1.));
    let p = probe.absolute_position();
    let v = viewport.absolute_position();
    let s = viewport.size();
    assert!(p.x >= v.x && p.y >= v.y && p.x + 1. <= v.x + s.width && p.y + 1. <= v.y + s.height);
    let value = probe.accessible_label().unwrap();
    let (rgb, focus) = value.split_once(';').unwrap();
    let channels: Vec<u8> = rgb.split(',').map(|v| v.parse().unwrap()).collect();
    assert_eq!(channels.len(), 3, "probe contains RGB only, never raw text");
    let focused = match focus {
        "focused" => true,
        "unfocused" => false,
        _ => panic!("invalid paint focus state"),
    };
    (rgb.to_owned(), focused)
}
fn reveal_raw_top(a: &AppWindow, raw: &ElementHandle, viewport: &ElementHandle) {
    // Wheel in the left gutter, never inside Raw's nested ScrollView.
    // This changes visibility, not focus, and leaves the real editor mounted.
    outer_wheel(
        a,
        viewport,
        viewport.absolute_position().y + 8. - raw.absolute_position().y,
    );
}
async fn raw_focus_and_native_edit(a: &AppWindow) {
    assert_eq!(a.get_current_screen(), "server");
    assert_eq!(a.global::<ServerView>().get_active_tab(), "config");
    let c = a.global::<ConfigModel>();
    assert!(c.get_ready() && !c.get_loading());
    let raw = reveal_config_control(a, "ConfigTab::raw", None).await;
    let native = raw
        .query_descendants()
        .match_id("ThemedTextEdit::input")
        .find_first()
        .unwrap();
    let viewport = outer_top(a).await;
    // Deliberately blur first; SetValue does not prove either focus state.
    click(a, "ConfigTab::motd");
    turn().await;
    reveal_raw_top(a, &raw, &viewport);
    turn().await;
    let (fill, focused) = raw_paint(&raw, &viewport);
    assert!(!focused, "MOTD, not Raw, owns native focus");
    let p = raw.absolute_position();
    let point = slint::LogicalPosition::new(p.x + 20., p.y + 20.);
    let v = viewport.absolute_position();
    let s = viewport.size();
    assert!(point.x > v.x && point.y > v.y && point.x < v.x + s.width && point.y < v.y + s.height);
    // The full-height Raw center can be offscreen. Click the visible native
    // input, not that center, and re-reveal after native focus auto-scroll.
    click_at(a, point);
    turn().await;
    reveal_raw_top(a, &raw, &viewport);
    turn().await;
    assert_eq!(raw_paint(&raw, &viewport), (fill.clone(), true));
    a.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(a, "a");
    a.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    let text = "# keep\nmax-players=23\nmotd=Native 😀\nunknown=keep\n";
    key(a, text); // Actual native selection replacement, no SetValue/clipboard.
    assert!(raw.is_valid() && native.is_valid());
    assert_eq!(c.get_raw(), text);
    assert_eq!(raw.accessible_value().as_deref(), Some(text));
    assert_eq!(c.get_motd(), "Native 😀");
    assert!(c.get_dirty());
    // Public selection action targets the same native input, then native
    // typing must update Quick without replacing the editor or leaking text
    // into the paint/focus-only probe.
    let start = text.find("23").unwrap() as i32;
    raw.set_accessible_selection_offsets(start, start + 2);
    key(a, "24");
    assert_eq!(c.get_raw(), text.replacen("23", "24", 1));
    assert!(c
        .get_quick()
        .iter()
        .any(|r| r.key == "max-players" && r.value == "24"));
    assert!(raw.is_valid() && native.is_valid());
    reveal_raw_top(a, &raw, &viewport);
    turn().await;
    assert_eq!(raw_paint(&raw, &viewport), (fill.clone(), true));
    outer_top(a).await;
    click(a, "ConfigTab::motd");
    turn().await;
    reveal_raw_top(a, &raw, &viewport);
    turn().await;
    assert_eq!(raw_paint(&raw, &viewport), (fill, false));
    // Postcondition for callers: the final paint read revealed Raw again,
    // hiding the icon/format controls. Restore TOP without moving focus.
    let viewport = outer_top(a).await;
    inside_viewport(&e(a, "ConfigTab::icon-preview"), &viewport);
    inside_viewport(&e(a, "ConfigTab::motd"), &viewport);
}
fn columns_disjoint(a: &AppWindow) {
    let container = e(a, "ConfigTab::columns");
    let q = e(a, "ConfigTab::quick-panel");
    let r = e(a, "ConfigTab::raw-panel");
    let left = container.absolute_position().x;
    let right = left + container.size().width;
    let viewport = e(a, "ConfigTab::body");
    let clipped_left = viewport.absolute_position().x;
    let clipped_right = clipped_left + viewport.size().width;
    assert!(
        left >= clipped_left - 0.1 && right <= clipped_right + 0.1,
        "columns container must fit the scroll viewport horizontally: {left}..{right} within {clipped_left}..{clipped_right}"
    );
    assert!(
        (q.absolute_position().x - left).abs() < 0.1,
        "Quick must start at page left"
    );
    assert!(
        (r.absolute_position().x - (q.absolute_position().x + q.size().width) - 12.).abs() < 0.1,
        "disjoint panels with exact 12px gap"
    );
    assert!(
        (r.absolute_position().x + r.size().width - right).abs() < 0.1,
        "Raw contained at page right"
    );
    assert!(q.absolute_position().x + q.size().width <= r.absolute_position().x);
}
fn motd_fills_right(a: &AppWindow) {
    let panel = e(a, "ConfigTab::identity-panel");
    let column = e(a, "ConfigTab::motd-column");
    let icon = e(a, "ConfigTab::icon-target");
    let input = e(a, "ConfigTab::motd-frame");
    assert!((icon.absolute_position().x - panel.absolute_position().x - 16.).abs() < 0.1);
    assert_eq!(icon.size().width, 154.);
    assert!(
        (column.absolute_position().x - icon.absolute_position().x - icon.size().width - 20.).abs()
            < 0.1
    );
    assert!(
        (input.absolute_position().x + input.size().width
            - (panel.absolute_position().x + panel.size().width - 16.))
            .abs()
            < 0.1,
        "MOTD must fill right inset, not stop halfway"
    );
}
fn visible_quick_rows_contained(a: &AppWindow) {
    let q = e(a, "ConfigTab::quick-panel");
    let left = q.absolute_position().x + 16.;
    let right = q.absolute_position().x + q.size().width - 16.;
    for id in [
        "QuickPropertyRow::label",
        "QuickPropertyRow::value",
        "QuickPropertyRow::toggle",
    ] {
        for item in ElementHandle::find_by_element_id(a, id) {
            let p = item.absolute_position();
            let s = item.size();
            assert!(
                p.x >= left - 0.1 && p.x + s.width <= right + 0.1,
                "{id} must remain inside Quick: {p:?} {s:?}"
            );
        }
    }
}
async fn scenarios() {
    let a = AppWindow::new().unwrap();
    a.global::<Motion>().set_reduced(true);
    gallery::wire_view_only(&a);
    a.show().unwrap();
    gallery::show(&a, "config-reference", "en", false).unwrap();
    gallery::wire_config_demo(&a);
    let c = a.global::<ConfigModel>();
    let switch = toggle(&a);
    let track = switch
        .query_descendants()
        .match_id("ConfigSwitch::track")
        .find_first()
        .unwrap();
    let thumb = switch
        .query_descendants()
        .match_id("ConfigSwitch::knob")
        .find_first()
        .unwrap();
    assert_eq!(track.size(), slint::LogicalSize::new(40., 24.));
    assert_eq!(thumb.size(), slint::LogicalSize::new(18., 18.));
    let ex = a.global::<ExportModel>();
    for lang in ["en", "ru"] {
        for palette in ["dark", "light"] {
            for (w, h) in [(1280., 820.), (940., 620.)] {
                gallery::show(&a, "config-reference", lang, false).unwrap();
                gallery::palette_named(&a, palette);
                a.window().set_size(slint::LogicalSize::new(w, h));
                ex.set_result_path("".into());
                // gallery-reset -> server can be coalesced before Slint
                // evaluates the conditional. Never assume a remounted body.
                let viewport = outer_top(&a).await;
                assert_eq!(c.get_quick().row_count(), 19);
                for id in [
                    "ConfigTab::save",
                    "ConfigTab::reload",
                    "ExportPanel::export",
                    "ConfigTab::pick-icon",
                    "ConfigTab::motd",
                ] {
                    bounds(&a, id, w, h);
                }
                assert_eq!(
                    e(&a, "ConfigTab::icon-preview").size(),
                    slint::LogicalSize::new(64., 64.)
                );
                inside_viewport(&e(&a, "ConfigTab::icon-preview"), &viewport);
                let save = e(&a, "ConfigTab::save");
                let save_at = save.absolute_position();
                let save_size = save.size();
                for id in [
                    "ConfigTab::save",
                    "ConfigTab::reload",
                    "ExportPanel::export",
                    "ConfigTab::pick-icon",
                ] {
                    let button = e(&a, id);
                    assert_eq!(button.size().height, 34.);
                    assert!(button.size().width < 230.);
                    assert!(
                        button
                            .query_descendants()
                            .match_id("FileAction::glyph")
                            .find_first()
                            .is_some(),
                        "icon required {id}"
                    );
                }
                assert!(e(&a, "ExportPanel::export").absolute_position().x < save_at.x);
                let q = e(&a, "ConfigTab::quick-panel");
                columns_disjoint(&a);
                motd_fills_right(&a);
                visible_quick_rows_contained(&a);
                let r = e(&a, "ConfigTab::raw-panel");
                let size = q.size();
                let top = q.absolute_position().y;
                assert!((size.width - r.size().width).abs() < 0.1 && size.width > 420.);
                assert_eq!(size.height, r.size().height);
                assert_eq!(top, r.absolute_position().y);
                assert_eq!(
                    q.absolute_position().y + size.height,
                    r.absolute_position().y + r.size().height
                );
                let baseline = c.get_raw();
                // Raw document length cannot feed either panel's preferred height.
                for text in [
                    "motd=x".to_owned(),
                    format!("{}{}", baseline, "# synthetic raw line\n".repeat(240)),
                    format!("{}{}", baseline, "# synthetic raw line\n".repeat(2000)),
                ] {
                    c.set_raw(text.into());
                    assert_eq!(e(&a, "ConfigTab::quick-panel").size(), size);
                    assert_eq!(e(&a, "ConfigTab::raw-panel").size().height, size.height);
                    assert_eq!(e(&a, "ConfigTab::raw-panel").absolute_position().y, top);
                    columns_disjoint(&a);
                }
                for mode in [true, false] {
                    c.set_raw_mode(mode);
                    e(&a, "ConfigTab::raw");
                    e(&a, "ConfigTab::quick-panel");
                }
                // The authority is actual Quick CONTENT, not a hard-coded
                // nineteen-row panel height that only happens to fit this data.
                let all_quick = c.get_quick();
                c.set_quick(gallery::list(all_quick.iter().take(4).collect()));
                turn().await;
                let shorter = e(&a, "ConfigTab::quick-panel").size().height;
                assert!(shorter < size.height);
                assert_eq!(e(&a, "ConfigTab::raw-panel").size().height, shorter);
                columns_disjoint(&a);
                c.set_quick(all_quick);
                turn().await;
                assert_eq!(e(&a, "ConfigTab::quick-panel").size(), size);
                outer_wheel(&a, &viewport, -100000.);
                turn().await;
                columns_disjoint(&a);
                visible_quick_rows_contained(&a);
                bounds(&a, "ConfigTab::save", w, h);
                assert_eq!(save.absolute_position(), save_at);
                assert_eq!(save.size(), save_size);
                let bottom = ElementHandle::find_by_element_id(&a, "QuickPropertyRow::value")
                    .find(|p| p.accessible_label().unwrap().ends_with(" · max-tick-time"))
                    .unwrap();
                let bp = bottom.absolute_position();
                assert!(
                    bp.y >= e(&a, "ConfigTab::body").absolute_position().y
                        && bp.y + bottom.size().height <= h,
                    "last form value reachable"
                );
                let before = e(&a, "ConfigTab::raw").size();
                let raw_at = e(&a, "ConfigTab::raw-panel").absolute_position();
                let raw = e(&a, "ConfigTab::raw");
                let outer_before = scroll_state(&a, "ConfigTab::scroll-probe");
                let raw_before = scroll_state(&a, "ConfigTab::raw-scroll-probe");
                assert!(
                    raw_before[1] > raw_before[2],
                    "long raw has genuine overflow"
                );
                // Raw is taller than the outer viewport: aim at its visible
                // intersection, not the offscreen center of the full editor.
                let rp = raw.absolute_position();
                let body_top = e(&a, "ConfigTab::body").absolute_position().y;
                a.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(rp.x + 30., rp.y.max(body_top) + 40.),
                    delta_x: 0.,
                    delta_y: -700.,
                });
                turn().await;
                assert!(
                    scroll_state(&a, "ConfigTab::raw-scroll-probe")[0] < raw_before[0],
                    "inner editor really scrolled"
                );
                assert_eq!(
                    scroll_state(&a, "ConfigTab::scroll-probe"),
                    outer_before,
                    "raw wheel cannot move outer scroll"
                );
                assert_eq!(raw.size(), before);
                assert_eq!(
                    e(&a, "ConfigTab::raw-panel").absolute_position(),
                    raw_at,
                    "raw wheel must not scroll outer form"
                );
                // Outer page returns to the genuine native MOTD/format controls.
                outer_top(&a).await;
                raw_focus_and_native_edit(&a).await;
                c.invoke_raw_edited(baseline.clone());
            }
        }
    }
    gallery::show(&a, "config-reference", "en", false).unwrap();
    ex.set_result_path("".into());
    a.window().set_size(slint::LogicalSize::new(1280., 820.));
    outer_top(&a).await;
    let motd = e(&a, "ConfigTab::motd");
    click(&a, "ConfigTab::motd");
    motd.set_accessible_value("a😀Жz");
    motd.set_accessible_selection_offsets(1, 5);
    click_element(
        &a,
        &ElementHandle::find_by_accessible_label(&a, "&c")
            .next()
            .unwrap(),
    );
    assert_eq!(c.get_motd(), "a&cЖz");
    e(&a, "ConfigTab::motd").set_accessible_selection_offsets(3, 5);
    ElementHandle::find_by_accessible_label(&a, "&l")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(c.get_motd(), "a&c&lz");
    assert_eq!(c.get_preview(), "az");
    e(&a, "ConfigTab::motd").set_accessible_value("M😀z");
    e(&a, "ConfigTab::motd").set_accessible_selection_offsets(1, 5);
    a.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&a, Key::Tab);
    a.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&a, Key::Return); // ShiftTab reaches the final Reset (&r) format control.
    assert_eq!(
        c.get_motd(),
        "M&rz",
        "Tab must retain native pre-blur UTF8 selection, not insert at end"
    );
    assert_eq!(c.get_preview(), "Mz");
    assert!(c.get_raw().contains("unknown-extension=preserve"));
    assert!(c.get_raw().contains("# Synthetic settings only"));
    let port = reveal_config_control(&a, "QuickPropertyRow::value", Some("server-port")).await;
    click_element(&a, &port);
    a.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(&a, "a");
    a.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    key(&a, "255");
    key(&a, "66");
    assert!(
        port.is_valid(),
        "raw synchronization must not recreate the focused quick row"
    );
    assert_eq!(port.accessible_value().unwrap(), "25566");
    assert_eq!(
        services::utils::props::parse(c.get_raw().as_str()).unwrap()["server-port"],
        "25566"
    );
    // Focus auto-scroll may have moved the page while editing the port.
    // Reveal the actual switch instead of assuming a fixed -300px offset.
    let t = reveal_config_control(&a, "QuickPropertyRow::toggle", Some("online-mode")).await;
    let old = t.accessible_checked().unwrap();
    assert_eq!(t.accessible_checkable(), Some(true));
    click_element(&a, &t);
    assert_eq!(t.accessible_checked(), Some(!old));
    key(&a, " ");
    assert_eq!(toggle(&a).accessible_checked(), Some(!old));
    key(&a, Key::Return);
    assert_eq!(toggle(&a).accessible_checked(), Some(!old));
    toggle(&a).invoke_accessible_default_action();
    assert_eq!(toggle(&a).accessible_checked(), Some(old));
    toggle(&a).invoke_accessible_default_action();
    c.set_saving(true);
    assert_eq!(toggle(&a).accessible_enabled(), Some(false));
    toggle(&a).invoke_accessible_default_action();
    assert_eq!(toggle(&a).accessible_checked(), Some(!old));
    c.set_saving(false);
    // Invalid raw input stays authoritative and locks the last valid quick form.
    c.invoke_raw_edited("motd=\\uD800".into());
    assert!(!c.get_quick_valid());
    // The error Notice and invalid-form heading change the viewport/row y.
    reveal_config_control(&a, "QuickPropertyRow::toggle", Some("online-mode")).await;
    assert_eq!(toggle(&a).accessible_enabled(), Some(false));
    c.invoke_quick_edited("online-mode".into(), "false".into());
    assert_eq!(c.get_raw(), "motd=\\uD800");
    assert!(!c.get_error().is_empty());
    c.invoke_raw_edited("# keep\nmax-players=20\nmotd=Gallery\nunknown=keep\n".into());
    reveal_config_control(&a, "ConfigTab::raw", None)
        .await
        .set_accessible_value("# keep\nmax-players=23\nmotd=Native 😀\nunknown=keep\n");
    assert_eq!(c.get_motd(), "Native 😀");
    assert!(c
        .get_quick()
        .iter()
        .any(|r| r.key == "max-players" && r.value == "23"));
    raw_focus_and_native_edit(&a).await;
    click(&a, "ConfigTab::save");
    assert!(!c.get_dirty());
    c.invoke_quick_edited("motd".into(), "discard me".into());
    click(&a, "ConfigTab::reload");
    assert!(c.get_discard_open());
    for id in ["ServerScreen::cancel-discard", "ServerScreen::discard"] {
        assert!(
            e(&a, id)
                .query_descendants()
                .match_type_name("UiIcon")
                .find_first()
                .is_some(),
            "Config dialog action needs icon: {id}"
        );
    }
    c.invoke_cancel_discard();
    assert_eq!(c.get_motd(), "discard me");
    click(&a, "ConfigTab::reload");
    c.invoke_confirm_discard();
    assert_eq!(c.get_motd(), "Native 😀");
    // Full export result batch remains bounded and all controls stay fixed.
    ex.set_warnings(gallery::list(
        (0..180)
            .map(|i| format!("Synthetic artifact warning {i}").into())
            .collect(),
    ));
    ex.set_result_path("/synthetic-only/test.mrpack".into());
    ex.set_error("Synthetic export error".into());
    assert!(e(&a, "ExportPanel::details").size().height <= 96.);
    e(&a, "ExportPanel::details").scroll(0., -10000.);
    turn().await;
    assert!(
        ElementHandle::find_by_accessible_label(&a, "Synthetic artifact warning 179")
            .next()
            .is_some()
    );
    for id in [
        "ConfigTab::save",
        "ExportPanel::clear",
        "ExportPanel::export",
    ] {
        bounds(&a, id, 1280., 820.);
    }
    click(&a, "ExportPanel::clear");
    assert_eq!(ex.get_warnings().row_count(), 0);
    assert_eq!(ex.get_result_path(), "");
    click(&a, "ExportPanel::export");
    assert!(ex.get_busy());
    click(&a, "ExportPanel::cancel");
    assert!(ex.get_cancelling());
    until(|| !ex.get_busy()).await;
    assert_eq!(ex.get_result_path(), "");
    click(&a, "ExportPanel::export");
    until(|| !ex.get_busy()).await;
    assert!(!ex.get_result_path().is_empty());
    gallery::show(&a, "config-reference-loading", "ru", false).unwrap();
    assert_eq!(
        ElementHandle::find_by_element_id(&a, "ConfigTab::body").count(),
        0
    );
    assert_eq!(e(&a, "ConfigTab::save").accessible_enabled(), Some(false));
    // Explicit offline IP confirmation on synthetic memory; no broad Players rework.
    gallery::show(&a, "players-reference-ip-recovery", "en", false).unwrap();
    gallery::wire_players_demo(&a);
    let p = a.global::<PlayersModel>();
    let count = p.get_banned_ips().row_count();
    let target = ElementHandle::find_by_element_id(&a, "OnlinePlayerRow::remove")
        .find(|e| e.accessible_label().unwrap().contains("::1"))
        .unwrap();
    click_element(&a, &target);
    assert_eq!(p.get_banned_ips().row_count(), count);
    e(&a, "ConfirmDialog::confirm").invoke_accessible_default_action();
    assert!(!p.get_banned_ips().iter().any(|s| s == "::1"));
    assert_eq!(e(&a, "PlayersTab::add").accessible_enabled(), Some(false));
    a.hide().unwrap();
}
#[test]
fn config_two_columns_native_sync_switches_format_export_and_offline_ip_confirmation() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    slint::spawn_local(async move {
        scenarios().await;
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(complete.get(), "all async scenarios must complete");
}
