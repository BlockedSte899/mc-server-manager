//! Presentation fixtures only: no production controller, HTTP, Java installer
//! or server creation. Native pixels/focus remain a separate GUI checkpoint.
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, Nav, Theme, WizardModel};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn element(app: &AppWindow, name: &str) -> ElementHandle {
    let id = format!("WizardScreen::{name}");
    // Materialize all conditional rows before measuring/restoring geometry.
    let _ = ElementHandle::find_by_element_id(app, "WizardScreen::lookup-sentinel").count();
    if let Some(handle) = ElementHandle::find_by_element_id(app, &id).next() {
        return handle;
    }
    // 1.18.1 search omits fully flickable-clipped items. Acquire a handle by
    // scrolling, then restore the original viewport (clamped to a changed
    // content extent) before assertions;
    // this must never manufacture a successful keyboard focus-reveal check.
    let body = ElementHandle::find_by_element_id(app, "WizardScreen::body")
        .next()
        .unwrap();
    let work = ElementHandle::find_by_element_id(app, "WizardScreen::work")
        .next()
        .unwrap();
    let top = body.absolute_position().y + 20.;
    let bottom = top + (body.size().height - work.size().height - 40.).min(0.);
    let original = work.absolute_position().y.clamp(bottom, top);
    outer_scroll(app, &body, 10000.);
    let mut found = None;
    for _ in 0..32 {
        found = ElementHandle::find_by_element_id(app, &id).next();
        if found.is_some() {
            break;
        }
        outer_scroll(app, &body, -300.);
    }
    outer_scroll(app, &body, original - work.absolute_position().y);
    assert!(
        (original - work.absolute_position().y).abs() < 0.1,
        "lookup restores viewport"
    );
    found.unwrap_or_else(|| panic!("missing {id}"))
}
// Wheel in the form's empty left margin, not at its center where an inner
// error viewport can intercept it. Actual public input, no private scroll setter.
fn outer_scroll(app: &AppWindow, body: &ElementHandle, delta_y: f32) {
    let p = body.absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + 8., p.y + body.size().height / 2.),
        delta_x: 0.,
        delta_y,
    });
}
// Focus proofs MUST NOT acquire offscreen handles by scrolling. A clipped
// focused frame is a failure, even if a separate reachability lookup could find it.
fn focused_element(app: &AppWindow, name: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, &format!("WizardScreen::{name}"))
        .next()
        .unwrap_or_else(|| panic!("keyboard did not reveal {name}"))
}
fn inside(child: &ElementHandle, container: &ElementHandle) {
    let p = child.absolute_position();
    let s = child.size();
    let cp = container.absolute_position();
    let cs = container.size();
    assert!(
        p.x >= cp.x - 0.1
            && p.y >= cp.y - 0.1
            && p.x + s.width <= cp.x + cs.width + 0.1
            && p.y + s.height <= cp.y + cs.height + 0.1,
        "{:?}: {p:?} {s:?} outside {cp:?} {cs:?}",
        child.id()
    );
}
fn compact(e: &ElementHandle) {
    assert!(
        (28.0..=40.0).contains(&e.size().height),
        "{:?} must remain compact: {:?}",
        e.id(),
        e.size()
    );
}
fn key(app: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn strings(values: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        values
            .iter()
            .map(|value| (*value).into())
            .collect::<Vec<_>>(),
    ))
}
async fn event_turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || tx.send(()).unwrap()).unwrap();
    rx.await.unwrap();
}

fn modifier_key(app: &AppWindow, modifier: Key, text: impl Into<SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: modifier.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: modifier.into(),
    });
}

fn ram_frame(app: &AppWindow, name: &str, body: &ElementHandle) -> (ElementHandle, ElementHandle) {
    // Never use the scrolling reachability lookup to prove keyboard reveal.
    let input = focused_element(app, name);
    let native = input
        .query_descendants()
        .match_id("ThemedLineEdit::input")
        .find_first()
        .unwrap();
    let presets = input
        .query_descendants()
        .match_id("ThemedRamEdit::presets")
        .find_first()
        .unwrap();
    compact(&input);
    assert_eq!(native.size().height, 34.);
    assert_eq!(presets.size(), slint::LogicalSize::new(34., 34.));
    inside(&input, body);
    inside(&native, &input);
    inside(&presets, &input);
    inside(&native, body);
    inside(&presets, body);
    assert!(native.absolute_position().x + native.size().width <= presets.absolute_position().x);
    (input, presets)
}
fn ram_values(app: &AppWindow, min: &str, max: &str) {
    let w = app.global::<WizardModel>();
    assert_eq!(w.get_min_ram(), min);
    assert_eq!(w.get_max_ram(), max);
    assert_eq!(
        focused_element(app, "min-ram")
            .accessible_value()
            .as_deref(),
        Some(min)
    );
    assert_eq!(
        focused_element(app, "max-ram")
            .accessible_value()
            .as_deref(),
        Some(max)
    );
}
fn replace_text(app: &AppWindow, value: &str) {
    modifier_key(app, Key::Control, "a");
    key(app, value);
}
async fn preset_roundtrip(app: &AppWindow, presets: &ElementHandle) {
    // Keyboard opening proves the arrow really owns focus; geometry alone
    // could describe an adjacent but unfocused control.
    key(app, Key::Return);
    event_turn().await;
    assert_eq!(presets.accessible_expanded(), Some(true));
    key(app, Key::Escape);
    event_turn().await;
    assert_eq!(presets.accessible_expanded(), Some(false));
}

// Separate from layout fixtures: prove the native editor's text/caret, not only
// model metadata. Each callback records the OLD authoritative value it receives.
async fn controlled_draft_inputs() {
    let app = AppWindow::new().unwrap();
    let w = app.global::<WizardModel>();
    let edits = Rc::new(RefCell::new(Vec::new()));
    for name in ["version", "loader", "java"] {
        let weak = app.as_weak();
        let edits = edits.clone();
        let edit = move |value: SharedString| {
            let app = weak.unwrap();
            let w = app.global::<WizardModel>();
            let old = match name {
                "version" => w.get_mc_version(),
                "loader" => w.get_loader_version(),
                _ => w.get_java_major(),
            };
            edits.borrow_mut().push((name, old, value.clone()));
            match name {
                "version" => w.set_mc_version(value),
                "loader" => w.set_loader_version(value),
                _ => w.set_java_major(value),
            }
        };
        match name {
            "version" => w.on_version_edited(edit),
            "loader" => w.on_loader_edited(edit),
            _ => w.on_java_edited(edit),
        }
    }
    w.set_ready(true);
    w.set_core("fabric".into());
    w.set_custom_version_open(true);
    w.set_custom_loader_open(true);
    w.set_manual_java_open(true);
    app.global::<Nav>().set_current_screen("wizard".into());
    app.window().set_size(slint::LogicalSize::new(940., 620.));
    app.show().unwrap();
    for name in ["version", "loader", "java"] {
        match name {
            "version" => w.set_mc_version("abcd".into()),
            "loader" => w.set_loader_version("abcd".into()),
            _ => w.set_java_major("abcd".into()),
        }
        for _ in 0..3 {
            event_turn().await;
        }
        let input = element(&app, name);
        let body = element(&app, "body");
        outer_scroll(
            &app,
            &body,
            body.absolute_position().y + 8. - input.absolute_position().y,
        );
        input.single_click(PointerEventButton::Left).await;
        key(&app, Key::Home);
        key(&app, Key::RightArrow);
        let count = edits.borrow().len();
        key(&app, "x");
        assert_eq!(input.accessible_value().unwrap(), "axbcd");
        assert_eq!(edits.borrow().len(), count + 1);
        assert_eq!(
            edits.borrow().last().unwrap().1,
            "abcd",
            "intent sees old {name}"
        );
        for _ in 0..3 {
            event_turn().await;
        }
        key(&app, "y");
        assert_eq!(
            input.accessible_value().unwrap(),
            "axybcd",
            "ack preserves caret in {name}"
        );
        modifier_key(&app, Key::Shift, Key::RightArrow);
        for _ in 0..3 {
            event_turn().await;
        }
        key(&app, "z");
        assert_eq!(
            input.accessible_value().unwrap(),
            "axyzcd",
            "ack preserves native selection in {name}"
        );
        let count = edits.borrow().len();
        input.set_accessible_value("manual");
        assert_eq!(edits.borrow().len(), count + 1, "one a11y intent in {name}");
        assert_eq!(edits.borrow().last().unwrap().1, "axyzcd");
        for _ in 0..3 {
            event_turn().await;
        }
        match name {
            "version" => w.set_mc_version("external".into()),
            "loader" => w.set_loader_version("external".into()),
            _ => w.set_java_major("external".into()),
        }
        for _ in 0..3 {
            event_turn().await;
        }
        assert_eq!(
            edits.borrow().len(),
            count + 1,
            "host reconciliation is not an edit"
        );
        assert!(input.is_valid(), "same {name} instance stays alive");
        assert_eq!(input.accessible_value().unwrap(), "external");
        key(&app, Key::End);
        key(&app, "!");
        assert_eq!(
            input.accessible_value().unwrap(),
            "external!",
            "native text and focus follow host update in {name}"
        );
        assert_eq!(edits.borrow().len(), count + 2);
        assert_eq!(edits.borrow().last().unwrap().1, "external");
    }
    let count = edits.borrow().len();
    w.set_busy(true);
    for name in ["version", "loader", "java"] {
        let input = element(&app, name);
        input.set_accessible_value("forbidden");
        assert_eq!(input.accessible_value().unwrap(), "external!");
    }
    key(&app, "forbidden");
    assert_eq!(
        edits.borrow().len(),
        count,
        "busy has no native/a11y edit bypass"
    );
    assert_eq!(w.get_java_major(), "external!");
    w.set_busy(false);
    w.set_ready(false);
    element(&app, "version").set_accessible_value("not-ready");
    assert_eq!(w.get_mc_version(), "external!");
    assert_eq!(edits.borrow().len(), count);
    app.hide().unwrap();
}

// Reproduce native F1 with actual focus traversal, not manual row scrolling.
// A harmless edit proves that the expected TextInput, rather than its wrapper
// or some other tab stop, really owns keyboard focus. Restore every draft.
async fn keyboard_reveals_outer_inputs(app: &AppWindow, scenario: &str) {
    let wizard = app.global::<WizardModel>();
    let old_javas = wizard.get_javas();
    let old_touched = wizard.get_java_touched();
    let old_manual = wizard.get_manual_java_open();
    let old_java = wizard.get_java_major();
    let old_min = wizard.get_min_ram();
    let old_max = wizard.get_max_ram();
    let old_eula = wizard.get_accept_eula();
    wizard.set_javas(strings(&["8", "17", "21", "25"]));
    wizard.set_manual_java_open(false);
    let body = element(app, "body");
    let footer = element(app, "footer");
    let eula = element(app, "eula");
    let submit = element(app, "submit");
    // Anchor on the explicit manual disclosure. Then ONLY real Tab/Shift+Tab,
    // never pointer focus or scrolling between the complete-frame assertions.
    let toggle = element(app, "java-toggle");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - toggle.absolute_position().y,
    );
    toggle.single_click(PointerEventButton::Left).await;
    assert!(wizard.get_manual_java_open());
    key(app, Key::Tab); // Disclosure -> native Java text, still one stop.
    let java = focused_element(app, "java");
    compact(&java);
    inside(&java, &body);
    replace_text(app, "42");
    assert_eq!(java.accessible_value().as_deref(), Some("42"));
    assert_eq!(wizard.get_java_major(), "42");
    java.set_accessible_value(old_java.clone());
    assert_eq!(wizard.get_java_major(), old_java);
    // Native MB text -> its preset arrow -> next MB text -> its preset arrow.
    // Previously the second single Tab landed on MIN's arrow while the test
    // inspected MAX's unchanged "4096". No pointer/wheel refocusing below.
    for (name, arbitrary) in [("min-ram", "2304"), ("max-ram", "5632")] {
        key(app, Key::Tab);
        let (input, presets) = ram_frame(app, name, &body);
        eprintln!(
            "{scenario} Tab {name}: {:?} {:?}; body {:?} {:?}",
            input.absolute_position(),
            input.size(),
            body.absolute_position(),
            body.size()
        );
        let original = input.accessible_value().unwrap();
        let check = |value: &str| {
            if name == "min-ram" {
                ram_values(app, value, old_max.as_str());
            } else {
                ram_values(app, old_min.as_str(), value);
            }
            ram_frame(app, name, &body);
        };
        replace_text(app, arbitrary);
        check(arbitrary); // Exact non-preset value, not just a changed wrapper.
        key(app, Key::Tab);
        key(app, Key::Return);
        event_turn().await;
        assert_eq!(presets.accessible_expanded(), Some(true));
        key(app, Key::Home);
        key(app, Key::DownArrow);
        key(app, Key::Return);
        event_turn().await;
        assert_eq!(presets.accessible_expanded(), Some(false));
        check("1024");
        key(app, Key::Backtab); // Preset anchor -> this field's native input.
                                // Still editable after a preset selection.
        replace_text(app, arbitrary);
        check(arbitrary);
        // Restore through the same public edit action, including the draft
        // callback, rather than assigning a host value behind an active edit.
        input.set_accessible_value(original.clone());
        check(original.as_str());
        key(app, Key::Tab);
        preset_roundtrip(app, &presets).await; // Leave this arrow focused.
        inside(&eula, &footer);
        inside(&submit, &footer);
    }
    // Reverse every stop: max arrow -> max input -> min arrow -> min input
    // -> Java. Prove text/arrow destinations, not just wrapper visibility.
    modifier_key(app, Key::Shift, Key::Tab);
    let (max, _) = ram_frame(app, "max-ram", &body);
    replace_text(app, "5888");
    ram_values(app, old_min.as_str(), "5888");
    max.set_accessible_value(old_max.clone());
    modifier_key(app, Key::Shift, Key::Tab);
    let (_, min_presets) = ram_frame(app, "min-ram", &body);
    preset_roundtrip(app, &min_presets).await;
    key(app, Key::Backtab);
    let (min, _) = ram_frame(app, "min-ram", &body);
    replace_text(app, "2816");
    ram_values(app, "2816", old_max.as_str());
    min.set_accessible_value(old_min.clone());
    modifier_key(app, Key::Shift, Key::Tab);
    let java = focused_element(app, "java");
    inside(&java, &body);
    replace_text(app, "43");
    assert_eq!(java.accessible_value().as_deref(), Some("43"));
    assert_eq!(wizard.get_java_major(), "43");
    java.set_accessible_value(old_java.clone());
    ram_values(app, old_min.as_str(), old_max.as_str());
    // Forward again, including BOTH arrows before reaching card actions.
    for name in ["min-ram", "max-ram"] {
        key(app, Key::Tab);
        let (_, presets) = ram_frame(app, name, &body);
        key(app, Key::Tab);
        preset_roundtrip(app, &presets).await;
    }
    // Actions now belong to the card, not a fixed window footer. Native focus
    // must reveal their WHOLE frames too, including the full-width primary.
    key(app, Key::Tab);
    inside(&focused_element(app, "eula"), &body);
    inside(&eula, &footer);
    key(app, " ");
    assert_eq!(
        wizard.get_accept_eula(),
        !old_eula,
        "{scenario}: Tab reaches EULA"
    );
    key(app, " ");
    assert_eq!(
        wizard.get_accept_eula(),
        old_eula,
        "restore consent via keyboard"
    );
    key(app, Key::Tab);
    inside(&focused_element(app, "submit"), &body);
    inside(&submit, &footer); // Do not submit a synthetic form in this helper.
    assert_eq!(wizard.get_java_major(), old_java);
    ram_values(app, old_min.as_str(), old_max.as_str());
    wizard.set_javas(old_javas);
    wizard.set_java_touched(old_touched);
    wizard.set_manual_java_open(old_manual);
}

#[test]
fn compact_wizard_reachable_rows_localized_states_and_keyboard_callbacks() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        check_presentation().await;
        controlled_draft_inputs().await;
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(
        completed.get(),
        "all async presentation scenarios must finish"
    );
}

async fn check_presentation() {
    let app = AppWindow::new().unwrap();
    let wizard = app.global::<WizardModel>();
    let version_requests = Rc::new(Cell::new(0));
    let loader_requests = Rc::new(Cell::new(0));
    let submits = Rc::new(Cell::new(0));
    let cancels = Rc::new(Cell::new(0));
    let backs = Rc::new(Cell::new(0));
    for (count, kind) in [
        (version_requests.clone(), "versions"),
        (loader_requests.clone(), "loaders"),
        (submits.clone(), "submit"),
        (cancels.clone(), "cancel"),
        (backs.clone(), "back"),
    ] {
        let increment = move || count.set(count.get() + 1);
        match kind {
            "versions" => wizard.on_load_versions(increment),
            "loaders" => wizard.on_load_loaders(increment),
            "submit" => wizard.on_submit(increment),
            "cancel" => wizard.on_cancel_job(increment),
            _ => wizard.on_back(increment),
        }
    }
    let weak = app.as_weak();
    wizard.on_core_edited(move |value| {
        weak.unwrap().global::<WizardModel>().set_core(value);
    });
    let weak = app.as_weak();
    wizard.on_version_edited(move |value| {
        weak.unwrap().global::<WizardModel>().set_mc_version(value);
    });
    let weak = app.as_weak();
    wizard.on_loader_edited(move |value| {
        weak.unwrap()
            .global::<WizardModel>()
            .set_loader_version(value);
    });
    let weak = app.as_weak();
    wizard.on_java_edited(move |value| {
        let app = weak.unwrap();
        app.global::<WizardModel>().set_java_major(value);
        app.global::<WizardModel>().set_java_touched(true);
    });
    let weak = app.as_weak();
    wizard.on_snapshots_edited(move |value| {
        weak.unwrap()
            .global::<WizardModel>()
            .set_include_snapshots(value);
    });
    wizard.set_ready(true);
    wizard.set_name("Длинное имя сервера / Long server name 🧱".into());
    wizard.set_mc_version("1.21.1-custom-long-prerelease".into());
    wizard.set_loader_version("0.16.10-custom-long-prerelease".into());
    wizard.set_custom_loader_open(true);
    wizard.set_min_ram("2048".into());
    wizard.set_max_ram("4096".into());
    app.global::<Nav>().set_current_screen("wizard".into());
    app.show().unwrap();

    // The card follows the old single-column hierarchy, but retains the
    // application's colors, compact controls and opt-in catalogs.
    wizard.set_javas(strings(&["21", "17"]));
    let card = element(&app, "card");
    let default_height = card.size().height;
    app.window().set_size(slint::LogicalSize::new(1280., 1020.));
    assert!(
        (card.size().height - default_height).abs() < 0.1,
        "no window-height spacer"
    );
    assert!(card.size().width <= 640.1);
    assert!(
        default_height < 800.,
        "bounded default content height: {default_height}"
    );
    assert!(!wizard.get_custom_version_open());
    let draft = wizard.get_mc_version();
    element(&app, "custom-toggle").invoke_accessible_default_action();
    assert!(wizard.get_custom_version_open());
    assert_eq!(element(&app, "version").accessible_value().unwrap(), draft);
    assert!(
        card.size().height > default_height,
        "expanded {} > default {default_height}",
        card.size().height
    );
    element(&app, "custom-toggle").invoke_accessible_default_action();
    assert!(!wizard.get_custom_version_open());
    assert_eq!(
        wizard.get_mc_version(),
        draft,
        "hide retains authoritative draft"
    );
    assert_eq!(
        version_requests.get(),
        0,
        "disclosure does not request HTTP"
    );
    let create_glyph = element(&app, "submit")
        .query_descendants()
        .match_id("WizardButton::server-plus")
        .find_first()
        .expect("Create uses a server-plus composition, never a shield");
    assert_eq!(create_glyph.size(), slint::LogicalSize::new(22., 16.));
    inside(&create_glyph, &element(&app, "submit"));
    let submit = element(&app, "submit");
    assert!(
        (create_glyph.absolute_position().y + create_glyph.size().height / 2.
            - submit.absolute_position().y
            - submit.size().height / 2.)
            .abs()
            < 0.1,
        "actual 16px icon frame is vertically centered in Create"
    );
    let caption = submit
        .query_descendants()
        .match_id("WizardButton::caption")
        .find_first()
        .unwrap();
    assert!(
        (caption.absolute_position().y + caption.size().height / 2.
            - submit.absolute_position().y
            - submit.size().height / 2.)
            .abs()
            < 0.1
    );
    wizard.set_javas(strings(&[]));

    for lang in ["ru", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        for light in [false, true] {
            // A custom light palette is supported without adding a theme.
            let theme = app.global::<Theme>();
            theme.set_surface0(if light {
                slint::Color::from_rgb_u8(246, 246, 244)
            } else {
                slint::Color::from_rgb_u8(11, 18, 32)
            });
            theme.set_surface1(if light {
                slint::Color::from_rgb_u8(255, 255, 255)
            } else {
                slint::Color::from_rgb_u8(17, 26, 46)
            });
            theme.set_fg(if light {
                slint::Color::from_rgb_u8(32, 33, 36)
            } else {
                slint::Color::from_rgb_u8(230, 237, 247)
            });
            theme.set_surface2(if light {
                slint::Color::from_rgb_u8(255, 255, 255)
            } else {
                slint::Color::from_rgb_u8(24, 35, 56)
            });
            theme.set_surface3(if light {
                slint::Color::from_rgb_u8(232, 237, 245)
            } else {
                slint::Color::from_rgb_u8(34, 48, 74)
            });
            theme.set_edge(if light {
                slint::Color::from_rgb_u8(198, 201, 207)
            } else {
                slint::Color::from_rgb_u8(42, 58, 88)
            });
            theme.set_fg_dim(if light {
                slint::Color::from_rgb_u8(91, 97, 107)
            } else {
                slint::Color::from_rgb_u8(143, 163, 191)
            });
            theme.set_accent(if light {
                slint::Color::from_rgb_u8(40, 91, 181)
            } else {
                slint::Color::from_rgb_u8(56, 189, 248)
            });
            theme.set_brand(if light {
                slint::Color::from_rgb_u8(24, 115, 75)
            } else {
                slint::Color::from_rgb_u8(39, 201, 133)
            });
            theme.set_magenta(if light {
                slint::Color::from_rgb_u8(116, 69, 163)
            } else {
                slint::Color::from_rgb_u8(192, 132, 252)
            });
            for (w, h) in [(940., 620.), (1280., 820.)] {
                app.window().set_size(slint::LogicalSize::new(w, h));
                for core in [
                    "velocity", "paper", "purpur", "spigot", "bukkit", "vanilla", "fabric",
                    "quilt", "forge", "neoforge",
                ] {
                    wizard.set_core(core.into());
                    wizard.set_custom_version_open(true);
                    wizard.set_manual_java_open(true);
                    let body = element(&app, "body");
                    body.scroll(0., 10000.);
                    let footer = element(&app, "footer");
                    let card = element(&app, "card");
                    assert!(card.size().width <= 640.1);
                    inside(&footer, &card);
                    for name in ["back", "submit", "load-versions"] {
                        compact(&element(&app, name));
                    }
                    assert!(
                        (element(&app, "submit").size().width - card.size().width + 40.).abs()
                            < 0.1,
                        "Create fills the CARD inset, not the window"
                    );
                    inside(&element(&app, "eula"), &footer);
                    inside(&element(&app, "submit"), &footer);
                    assert_eq!(element(&app, "submit").accessible_enabled(), Some(true), "unchecked EULA is validated by backend, not hidden behind a disabled button");
                    let mut controls = vec![
                        "name",
                        "core",
                        "version",
                        "version-choice",
                        "java",
                        "min-ram",
                        "max-ram",
                    ];
                    if matches!(core, "fabric" | "quilt" | "forge" | "neoforge") {
                        controls.extend(["loader", "loader-choice"]);
                    }
                    let mut handles = Vec::new();
                    for name in &controls {
                        let e = element(&app, name);
                        compact(&e);
                        assert!(e.size().width >= 160., "useful input/catalog width {name}");
                        inside(&e, &card);
                        if !matches!(*name, "min-ram" | "max-ram") {
                            assert!(
                                (e.absolute_position().x - card.absolute_position().x - 20.).abs()
                                    < 0.1,
                                "{name} begins at the actual card inset, never implicit-centered"
                            );
                            assert!(
                                (e.size().width - card.size().width + 40.).abs() < 0.1,
                                "{name} fills the card's inner width"
                            );
                        }
                        // Scroll each control into view, not only the last row.
                        body.scroll(
                            0.,
                            body.absolute_position().y + 8. - e.absolute_position().y,
                        );
                        inside(&e, &body);
                        handles.push(e);
                    }
                    body.scroll(0., -10000.);
                    inside(&element(&app, "submit"), &body);
                    inside(&element(&app, "eula"), &body);
                    for (i, a) in handles.iter().enumerate() {
                        for b in &handles[i + 1..] {
                            let ap = a.absolute_position();
                            let bp = b.absolute_position();
                            assert!(
                                ap.x + a.size().width <= bp.x + 0.1
                                    || bp.x + b.size().width <= ap.x + 0.1
                                    || ap.y + a.size().height <= bp.y + 0.1
                                    || bp.y + b.size().height <= ap.y + 0.1,
                                "overlap {:?} {:?}",
                                a.id(),
                                b.id()
                            );
                        }
                    }
                }
                wizard.set_core("fabric".into());
                let body = element(&app, "body");
                wizard.set_loading_java(true);
                assert_eq!(
                    element(&app, "java-hint").accessible_label().unwrap(),
                    if lang == "ru" {
                        "Поиск Java…"
                    } else {
                        "Discovering Java…"
                    }
                );
                wizard.set_loading_java(false);
                assert!(element(&app, "java-hint")
                    .accessible_label()
                    .unwrap()
                    .contains(if lang == "ru" {
                        "Java не найдена"
                    } else {
                        "No Java detected"
                    }));
                wizard.set_loading_versions(true);
                wizard.set_loading_loaders(true);
                element(&app, "body").scroll(0., 10000.);
                assert_eq!(
                    element(&app, "load-versions").accessible_enabled(),
                    Some(false)
                );
                assert_eq!(
                    element(&app, "load-loaders").accessible_enabled(),
                    Some(false)
                );
                for name in ["version", "loader", "java"] {
                    assert_eq!(element(&app, name).accessible_enabled(), Some(true));
                }
                wizard.set_loading_versions(false);
                wizard.set_loading_loaders(false);

                let long_error = format!(
                    "{}\nEND / КОНЕЦ",
                    "Ошибка каталога. Введите версии вручную. Catalog unavailable. ".repeat(45)
                );
                wizard.set_error(long_error.clone().into());
                let error_body = element(&app, "error-body");
                let error = element(&app, "error");
                assert_eq!(error.accessible_label().unwrap(), long_error);
                assert!(
                    error_body.size().height <= 120.1
                        && error.size().height > error_body.size().height
                );
                // Acquiring a handle restores the outer viewport; its center
                // was y932 OUTSIDE the 620px window in the original failure.
                // First reveal the actual inner target using the outer margin.
                outer_scroll(
                    &app,
                    &body,
                    body.absolute_position().y + 8. - error_body.absolute_position().y,
                );
                inside(&error_body, &body);
                let work = element(&app, "work");
                let outer_y = work.absolute_position().y;
                let inner_y = error.absolute_position().y;
                error_body.scroll(0., -10000.);
                assert!(
                    error.absolute_position().y < inner_y,
                    "wheel moves the inner error text"
                );
                assert!(
                    (work.absolute_position().y - outer_y).abs() < 0.1,
                    "inner wheel does not move the outer form"
                );
                assert!(error.absolute_position().y < error_body.absolute_position().y);
                assert!(
                    error.absolute_position().y + error.size().height
                        <= error_body.absolute_position().y + error_body.size().height + 0.1,
                    "end of error must be scroll-reachable"
                );
                eprintln!("{lang} light={light} {w}x{h} error wheel: text {:?}/{:?}, inner {:?}/{:?}, outer y={outer_y} unchanged", error.absolute_position(), error.size(), error_body.absolute_position(), error_body.size());
                inside(&element(&app, "submit"), &element(&app, "footer"));
                outer_scroll(&app, &body, -10000.);
                inside(&element(&app, "submit"), &body);
                assert!(element(&app, "submit").absolute_position().y + 34. <= h);
                wizard.set_error("".into());
                keyboard_reveals_outer_inputs(&app, &format!("{lang} light={light} {w}x{h}")).await;
            }
        }
    }
    assert_eq!(
        version_requests.get(),
        0,
        "render/core selection never loads catalogs"
    );
    assert_eq!(loader_requests.get(), 0);
    // Many ACTUAL model entries wrap without overlap; a chip selection is an
    // explicit Java edit, not an automatic installation or catalog request.
    wizard.set_javas(ModelRc::new(VecModel::from(
        (8..28)
            .map(|n| SharedString::from(n.to_string()))
            .collect::<Vec<_>>(),
    )));
    let body = element(&app, "body");
    let chips_box = element(&app, "java-choices");
    outer_scroll(
        &app,
        &body,
        body.absolute_position().y + 8. - chips_box.absolute_position().y,
    );
    inside(&chips_box, &body);
    let chips =
        ElementHandle::find_by_element_id(&app, "WizardScreen::java-choice").collect::<Vec<_>>();
    assert_eq!(chips.len(), 20);
    assert!(chips_box.size().height >= 114.);
    for (i, chip) in chips.iter().enumerate() {
        compact(chip);
        inside(chip, &chips_box);
        for other in &chips[i + 1..] {
            let p = chip.absolute_position();
            let q = other.absolute_position();
            assert!(
                p.x + chip.size().width <= q.x + 0.1
                    || q.x + other.size().width <= p.x + 0.1
                    || p.y + chip.size().height <= q.y + 0.1
                    || q.y + other.size().height <= p.y + 0.1
            );
        }
    }
    chips[18].invoke_accessible_default_action();
    assert_eq!(wizard.get_java_major(), "26");
    assert!(wizard.get_java_touched());
    wizard.set_manual_java_open(true);
    for major in ["8", "99", "42"] {
        element(&app, "java").set_accessible_value(major);
        assert_eq!(wizard.get_java_major(), major);
    }
    chips[1].invoke_accessible_default_action();
    for _ in 0..3 {
        event_turn().await;
    }
    assert_eq!(wizard.get_java_major(), "9");
    assert_eq!(
        element(&app, "java").accessible_value().unwrap(),
        "9",
        "chip updates still-open previously edited manual Java"
    );
    let before_hide = wizard.get_java_major();
    element(&app, "java-toggle").invoke_accessible_default_action();
    assert!(!wizard.get_manual_java_open());
    assert_eq!(wizard.get_java_major(), before_hide);
    wizard.set_javas(strings(&[]));
    assert_eq!(
        element(&app, "java").accessible_value().unwrap(),
        before_hide,
        "no detected Java keeps an editable manual major, even if not detected"
    );
    slint::select_bundled_translation("ru").unwrap();
    app.window().set_size(slint::LogicalSize::new(940., 620.));
    let body = element(&app, "body");
    body.scroll(0., 10000.);
    element(&app, "version").set_accessible_value("1.20.1-offline");
    element(&app, "loader").set_accessible_value("0.16.10-offline");
    assert_eq!(wizard.get_mc_version(), "1.20.1-offline");
    assert_eq!(wizard.get_loader_version(), "0.16.10-offline");
    element(&app, "load-versions").invoke_accessible_default_action();
    assert_eq!(version_requests.get(), 1);
    let load = element(&app, "load-versions");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - load.absolute_position().y,
    );
    load.single_click(PointerEventButton::Left).await;
    assert_eq!(version_requests.get(), 2);
    key(&app, Key::Return);
    assert_eq!(
        version_requests.get(),
        2,
        "pointer does not arm Enter repeat"
    );
    key(&app, Key::Tab);
    modifier_key(&app, Key::Shift, Key::Tab);
    key(&app, Key::Return);
    assert_eq!(
        version_requests.get(),
        3,
        "real Tab-focused action supports Enter"
    );
    let version = element(&app, "version");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - version.absolute_position().y,
    );
    version.single_click(PointerEventButton::Left).await;
    let snapshots = element(&app, "snapshots");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - snapshots.absolute_position().y,
    );
    snapshots.single_click(PointerEventButton::Left).await;
    assert!(wizard.get_include_snapshots());
    key(&app, " ");
    assert!(
        wizard.get_include_snapshots(),
        "pointer activation must not give the switch keyboard focus"
    );
    version.set_accessible_value("1.20.1-offline");
    let core = element(&app, "core");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - core.absolute_position().y,
    );
    core.single_click(PointerEventButton::Left).await;
    key(&app, Key::Escape);
    modifier_key(&app, Key::Shift, Key::Tab);
    key(&app, " ");
    assert!(
        !wizard.get_include_snapshots(),
        "Space toggles the deliberately Tab-focused themed switch"
    );
    wizard.set_versions(strings(&["1.21.1", "1.20.1"]));
    wizard.set_loaders(strings(&["0.16.10", "0.16.9"]));
    // Click focuses the combo; Escape dismisses the pointer popup before
    // selecting via keyboard. No catalog request is emitted by selection.
    let choice = element(&app, "version-choice");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - choice.absolute_position().y,
    );
    choice.single_click(PointerEventButton::Left).await;
    key(&app, Key::Escape);
    key(&app, Key::Home);
    assert_eq!(wizard.get_mc_version(), "1.21.1");
    key(&app, Key::DownArrow);
    assert_eq!(wizard.get_mc_version(), "1.20.1");
    assert_eq!(version_requests.get(), 3);
    for turn in 0..3 {
        event_turn().await;
        eprintln!(
            "catalog sync turn={turn}: authoritative={} visible-custom={}",
            wizard.get_mc_version(),
            element(&app, "version").accessible_value().unwrap()
        );
    }
    element(&app, "load-loaders").invoke_accessible_default_action();
    assert_eq!(
        loader_requests.get(),
        1,
        "only the explicit loader action requests its catalog"
    );
    assert_eq!(
        element(&app, "version").accessible_value().unwrap(),
        "1.20.1",
        "catalog choice updates the same visible custom draft"
    );
    let loader_choice = element(&app, "loader-choice");
    outer_scroll(
        &app,
        &body,
        body.absolute_position().y + 8. - loader_choice.absolute_position().y,
    );
    loader_choice.single_click(PointerEventButton::Left).await;
    key(&app, Key::Escape);
    key(&app, Key::Home);
    key(&app, Key::DownArrow);
    for _ in 0..3 {
        event_turn().await;
    }
    assert_eq!(wizard.get_loader_version(), "0.16.9");
    assert_eq!(
        element(&app, "loader").accessible_value().unwrap(),
        "0.16.9",
        "loader catalog updates edited visible manual draft"
    );
    assert_eq!(loader_requests.get(), 1, "selection does not fetch");
    element(&app, "custom-toggle").invoke_accessible_default_action();
    assert!(!wizard.get_custom_version_open());
    assert_eq!(wizard.get_mc_version(), "1.20.1");
    element(&app, "custom-toggle").invoke_accessible_default_action();
    assert_eq!(
        element(&app, "version").accessible_value().unwrap(),
        "1.20.1"
    );
    let disclosure = element(&app, "custom-toggle");
    body.scroll(
        0.,
        body.absolute_position().y + 8. - disclosure.absolute_position().y,
    );
    disclosure.single_click(PointerEventButton::Left).await;
    assert!(!wizard.get_custom_version_open());
    key(&app, Key::Return);
    assert!(
        !wizard.get_custom_version_open(),
        "pointer disclosure does not arm Enter repeat"
    );
    key(&app, Key::Tab);
    modifier_key(&app, Key::Shift, Key::Tab);
    key(&app, Key::Return);
    assert!(
        wizard.get_custom_version_open(),
        "real Tab-focused disclosure supports Enter"
    );
    key(&app, Key::Escape);
    assert_eq!(
        wizard.get_mc_version(),
        "1.20.1",
        "Escape never discards a version draft"
    );
    body.scroll(0., -10000.);
    let max_ram = element(&app, "max-ram");
    inside(&max_ram, &body);
    // Target native MB text explicitly, not the composite wrapper's center.
    let native_max = max_ram
        .query_descendants()
        .match_id("ThemedLineEdit::input")
        .find_first()
        .unwrap();
    inside(&native_max, &body);
    native_max.single_click(PointerEventButton::Left).await;
    let original_max = wizard.get_max_ram();
    element(&app, "eula")
        .single_click(PointerEventButton::Left)
        .await;
    assert!(wizard.get_accept_eula());
    key(&app, " ");
    assert!(wizard.get_accept_eula(), "pointer does not focus consent");
    assert_ne!(
        wizard.get_max_ram(),
        original_max,
        "Space still edits the previously focused native RAM input"
    );
    max_ram.set_accessible_value(original_max.clone());
    assert_eq!(wizard.get_max_ram(), original_max);
    key(&app, Key::Tab); // Max native input -> max preset, NOT EULA yet.
    let (_, presets) = ram_frame(&app, "max-ram", &body);
    preset_roundtrip(&app, &presets).await;
    key(&app, Key::Tab);
    inside(&focused_element(&app, "eula"), &body);
    key(&app, " ");
    assert!(!wizard.get_accept_eula(), "Tab+Space changes consent");
    element(&app, "submit").invoke_accessible_default_action();
    assert_eq!(
        submits.get(),
        1,
        "backend receives unchecked consent for validation"
    );
    wizard.set_busy(true);
    wizard.set_indeterminate(true);
    wizard.set_stage("Установка / Installing".into());
    for name in [
        "name",
        "core",
        "version",
        "version-choice",
        "loader",
        "loader-choice",
        "java",
        "eula",
        "submit",
        "back",
        "load-versions",
        "load-loaders",
    ] {
        assert_eq!(
            element(&app, name).accessible_enabled(),
            Some(false),
            "busy locks {name}"
        );
    }
    body.scroll(0., -10000.);
    for name in ["java", "min-ram", "max-ram"] {
        let input = element(&app, name);
        assert_eq!(input.accessible_enabled(), Some(false), "busy locks {name}");
        if name.ends_with("ram") {
            let presets = input
                .query_descendants()
                .match_id("ThemedRamEdit::presets")
                .find_first()
                .unwrap();
            assert_eq!(presets.accessible_enabled(), Some(false));
            presets.invoke_accessible_expand_action();
            assert_eq!(presets.accessible_expanded(), Some(false));
        }
    }
    assert!(element(&app, "progress")
        .accessible_label()
        .unwrap()
        .contains('…'));
    element(&app, "submit").invoke_accessible_default_action();
    element(&app, "back").invoke_accessible_default_action();
    assert_eq!(submits.get(), 1);
    assert_eq!(backs.get(), 0);
    element(&app, "cancel").invoke_accessible_default_action();
    assert_eq!(cancels.get(), 1);
    wizard.set_cancelling(true);
    assert_eq!(element(&app, "cancel").accessible_enabled(), Some(false));
    element(&app, "cancel").invoke_accessible_default_action();
    assert_eq!(cancels.get(), 1);
    assert!(element(&app, "progress")
        .accessible_label()
        .unwrap()
        .contains("Отмена"));
    wizard.set_busy(false);
    wizard.set_cancelling(false);
    wizard.set_ready(false);
    assert_eq!(element(&app, "submit").accessible_enabled(), Some(false));
    assert_eq!(element(&app, "back").accessible_enabled(), Some(true));
    app.hide().unwrap();
}
