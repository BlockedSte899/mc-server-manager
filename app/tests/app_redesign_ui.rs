//! All-surface presentation regression. Synthetic globals, real AppWindow and
//! real components. This is not production-service or native-pixel evidence.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{
    AppWindow, ConfigModel, EditorModel, ExportModel, ImportModel, JavaInstallItem, ModsModel,
    ServersModel, SettingsModel, WorldsModel,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::ComponentHandle;
use std::{cell::Cell, rc::Rc};

slint::slint! {
    export component LabelMetrics inherits Window {
        in property<string> value;
        in property<length> text-size: 13px;
        out property<float> text-width: sample.preferred-width / 1px;
        sample := Text { text: root.value; font-size: root.text-size; }
    }
}
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    let _ = ElementHandle::find_by_element_id(app, "WizardScreen::lookup-sentinel").count();
    if let Some(handle) = ElementHandle::find_by_element_id(app, id).next() {
        return handle;
    }
    if id.starts_with("ModsTab::") {
        return with_mods_revealed(app, id, |handle, _| handle.clone());
    }
    assert!(id.starts_with("WizardScreen::"), "missing {id}");
    let body = ElementHandle::find_by_element_id(app, "WizardScreen::body")
        .next()
        .unwrap();
    let work = ElementHandle::find_by_element_id(app, "WizardScreen::work")
        .next()
        .unwrap();
    // A new fixture/core may have shortened the card since the last wheel.
    // Restore the old offset clamped to the NEW extent, not an impossible
    // stale offset below its bottom. Public PointerScrolled clamps immediately
    // (1.18.1 uses TouchPhase::Cancelled, not smooth-wheel animation).
    let top = body.absolute_position().y + 20.;
    let bottom = top + (body.size().height - work.size().height - 40.).min(0.);
    let original = work.absolute_position().y.clamp(bottom, top);
    wizard_scroll(app, &body, 10000.);
    let mut found = None;
    for _ in 0..32 {
        found = ElementHandle::find_by_element_id(app, id).next();
        if found.is_some() {
            break;
        }
        wizard_scroll(app, &body, -300.);
    }
    wizard_scroll(app, &body, original - work.absolute_position().y);
    assert!(
        (original - work.absolute_position().y).abs() < 0.1,
        "lookup restores viewport"
    );
    found.unwrap_or_else(|| panic!("missing {id}"))
}
fn wizard_scroll(app: &AppWindow, body: &ElementHandle, delta_y: f32) {
    let p = body.absolute_position();
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + 8., p.y + body.size().height / 2.),
        delta_x: 0.,
        delta_y,
    });
}
fn mods_scroll(app: &AppWindow, viewport: &ElementHandle, delta_y: f32) {
    let p = viewport.absolute_position();
    let s = viewport.size();
    assert!(s.width > 36. && s.height > 40.);
    // 18px empty padding: not the inner gallery or the 14px scrollbar.
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(p.x + s.width - 17., p.y + s.height / 2.),
        delta_x: 0.,
        delta_y,
    });
}
// Search in 1.18.1 omits fully Flickable-clipped controls. Acquire/reveal using
// genuine wheel input, assert while visible, then restore the prior LEGAL offset.
// This helper is for reachability/geometry, never keyboard/modal focus proofs.
fn with_mods_revealed<T>(
    app: &AppWindow,
    id: &str,
    check: impl FnOnce(&ElementHandle, &ElementHandle) -> T,
) -> T {
    let content = ElementHandle::find_by_element_id(app, "ModsTab::content")
        .next()
        .unwrap();
    let viewport = content
        .query_descendants()
        .match_id("ScrollView::flickable")
        .find_first()
        .unwrap();
    // Any intersecting content anchor works, including when a previous fixture
    // left the results fully clipped. A retained handle still reports its real
    // geometry after scrolling it out of view.
    let anchor = [
        "results-grid",
        "installed-panel",
        "gallery",
        "close-preview",
    ]
    .into_iter()
    .find_map(|name| ElementHandle::find_by_element_id(app, &format!("ModsTab::{name}")).next())
    .expect("a visible Mods content anchor");
    let previous = anchor.absolute_position().y;
    // The 18px empty right padding is outside the nested preview/gallery. Do
    // NOT wheel at content.absolute_center(): the inner gallery can consume it.
    let wheel = |delta_y| mods_scroll(app, &viewport, delta_y);
    // Measure the actual current extent rather than assuming the previous
    // fixture's height. PointerScrolled clamps synchronously in this backend.
    wheel(100000.);
    let top = anchor.absolute_position().y;
    wheel(-100000.);
    let bottom = anchor.absolute_position().y;
    assert!(bottom <= top + 0.1);
    let original = previous.clamp(bottom, top);
    wheel(100000.);
    let mut found = None;
    for _ in 0..32 {
        if let Some(handle) = ElementHandle::find_by_element_id(app, id).next() {
            let p = handle.absolute_position();
            let s = handle.size();
            let v = viewport.absolute_position();
            if p.y >= v.y && p.y + s.height <= v.y + viewport.size().height {
                found = Some(handle);
                break;
            }
            wheel(v.y + 8. - p.y);
            inside(&handle, &viewport);
            found = Some(handle);
            break;
        }
        wheel(-viewport.size().height / 2.);
    }
    let handle = found.unwrap_or_else(|| panic!("scroll cannot reveal {id}"));
    inside(&handle, &viewport);
    let result = check(&handle, &viewport);
    wheel(original - anchor.absolute_position().y);
    assert!(
        (original - anchor.absolute_position().y).abs() < 0.1,
        "Mods lookup/check restores viewport, clamped only to current bounds"
    );
    eprintln!(
        "Mods reachability {id}: frame={:?} restored={} previous={} legal={}..{}",
        handle.size(),
        original,
        previous,
        bottom,
        top
    );
    result
}
fn mods_shrinking_preview(app: &AppWindow, lang: &str, light: bool, w: f32, h: f32) {
    gallery::show(app, "mods-preview", lang, light).unwrap();
    let content = element(app, "ModsTab::content");
    let viewport = content
        .query_descendants()
        .match_id("ScrollView::flickable")
        .find_first()
        .unwrap();
    mods_scroll(app, &viewport, 100000.);
    let grid = element(app, "ModsTab::results-grid");
    let top = grid.absolute_position().y;
    // Capture then keep a real handle across clipping and the extent change.
    // This tests the lookup's restoration, NOT keyboard focus or pointer input.
    mods_scroll(app, &viewport, -100000.);
    let expanded_bottom = grid.absolute_position().y;
    assert!(
        expanded_bottom < top,
        "expanded preview really scrolls at {w}x{h}"
    );
    let m = app.global::<ModsModel>();
    // wire_view_only deliberately has no Plugins demo/controller callbacks.
    // Replace just the synthetic preview fixture, not the production wiring.
    m.set_expanded_key("".into());
    m.set_expanded_index(-1);
    m.set_gallery(gallery::list(vec![]));
    mods_scroll(app, &viewport, -100000.);
    let restored = grid.absolute_position().y;
    mods_scroll(app, &viewport, -100000.);
    assert!((restored - grid.absolute_position().y).abs() < 0.1);
    assert!(
        restored > expanded_bottom,
        "shorter content clamps the old bottom"
    );
    eprintln!("Mods preview shrink {lang} light={light} {w}x{h}: old={expanded_bottom} clamped={restored}");
}
fn bounded(e: &ElementHandle, w: f32, h: f32) {
    let p = e.absolute_position();
    let s = e.size();
    assert!(
        p.x >= -0.1 && p.y >= -0.1 && p.x + s.width <= w + 0.1 && p.y + s.height <= h + 0.1,
        "{:?}: {p:?} {s:?} outside {w}x{h}",
        e.id()
    );
    assert!(s.width > 0. && s.height > 0.);
}
fn button(app: &AppWindow, id: &str, w: f32, h: f32) {
    if id == "ModsTab::refresh" {
        let refresh = element(app, id);
        let header = element(app, "ModsTab::installed-header");
        let e = &refresh;
        {
            bounded(&header, w, h);
            bounded(e, w, h);
            assert_eq!(e.size(), slint::LogicalSize::new(34., 34.));
            assert!(!e.accessible_label().unwrap().is_empty());
            let panel = element(app, "ModsTab::installed-panel");
            inside(e, &panel);
            let title = panel
                .query_descendants()
                .match_inherits("SectionTitle")
                .find_first()
                .unwrap();
            inside(&title, &header);
            assert!(title.absolute_position().x + title.size().width <= e.absolute_position().x);
            let glyph = e
                .query_descendants()
                .match_id("FileAction::glyph")
                .find_first()
                .unwrap();
            inside(&glyph, e);
            assert_eq!(glyph.size(), slint::LogicalSize::new(14., 14.));
            let caption = e
                .query_descendants()
                .match_id("FileAction::caption")
                .find_first()
                .unwrap();
            assert_eq!(caption.size(), slint::LogicalSize::new(0., 34.));
        }
        return;
    }
    let e = element(app, id);
    // Wizard actions intentionally moved from the fixed window footer into
    // the content-height card. Test their scroll reachability, not old y.
    if id.starts_with("WizardScreen::") {
        let body = element(app, "WizardScreen::body");
        wizard_scroll(
            app,
            &body,
            body.absolute_position().y + 8. - e.absolute_position().y,
        );
        inside(&e, &body);
    }
    bounded(&e, w, h);
    assert!(
        (28. ..=40.).contains(&e.size().height),
        "noncompact {id}: {:?}",
        e.size()
    );
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn replace_text(app: &AppWindow, value: &str) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, "a");
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    key(app, value);
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(std::time::Duration::from_millis(2), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
fn inside(e: &ElementHandle, body: &ElementHandle) {
    let p = e.absolute_position();
    let b = body.absolute_position();
    let s = e.size();
    let bs = body.size();
    assert!(
        p.x >= b.x - 0.1
            && p.y >= b.y - 0.1
            && p.x + s.width <= b.x + bs.width + 0.1
            && p.y + s.height <= b.y + bs.height + 0.1,
        "full focus frame {:?}: {p:?} {s:?} outside {b:?} {bs:?}",
        e.id()
    );
}
fn edit_key(app: &AppWindow) {
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "9".into() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "9".into() });
}
async fn shared_focus(app: &AppWindow, lang: &str, light: bool, w: f32, h: f32) {
    gallery::show(app, "settings-java", lang, light).unwrap();
    app.window().set_size(slint::LogicalSize::new(w, h));
    app.global::<SettingsModel>()
        .set_java_installs(gallery::list(
            (0..16)
                .map(|i| JavaInstallItem {
                    major: 21,
                    path: format!("/synthetic-only/runtime-{i}/bin/java").into(),
                    vendor: "Fixture".into(),
                    source: "gallery".into(),
                })
                .collect(),
        ));
    let body = element(app, "SettingsScreen::scroll");
    // Retain the long scrolled-list focus regression with the new disclosure.
    element(app, "SettingsScreen::java-disclosure").invoke_accessible_expand_action();
    body.scroll(0., 10000.);
    element(app, "SettingsScreen::search")
        .single_click(PointerEventButton::Left)
        .await;
    for _ in 0..9 {
        key(app, Key::Tab);
    }
    for id in [
        "SettingsScreen::override-major",
        "SettingsScreen::override-path",
    ] {
        let field = element(app, id);
        let input = field
            .query_descendants()
            .match_id("Field::input")
            .find_first()
            .unwrap();
        assert!((input.size().height - 34.).abs() < 0.1);
        inside(&input, &body);
        if id.ends_with("major") {
            assert!(
                input.size().width <= 120.1,
                "major overrides remain compact, not forced to160px"
            );
        }
        let old = input.accessible_value().unwrap();
        edit_key(app);
        assert_ne!(
            input.accessible_value().unwrap(),
            old,
            "real Tab text focus {id}"
        );
        inside(&input, &body);
        input.set_accessible_value(old);
        key(app, Key::Tab);
    }
    gallery::show(app, "settings-interface", lang, light).unwrap();
    element(app, "SettingsScreen::scroll").scroll(0., 10000.);
    element(app, "SettingsScreen::ui-scale")
        .single_click(PointerEventButton::Left)
        .await;
    key(app, Key::Escape);
    key(app, Key::Home);
    assert_eq!(app.global::<SettingsModel>().get_ui_scale(), "75");
    key(app, Key::End);
    assert_eq!(
        app.global::<SettingsModel>().get_ui_scale(),
        "200",
        "combo sets current-index before its existing callback"
    );
    gallery::show(app, "import-summary", lang, light).unwrap();
    app.global::<ImportModel>()
        .set_summary("Synthetic multiline inspection detail.\n".repeat(20).into());
    let body = element(app, "ImportScreen::body");
    body.scroll(0., 10000.);
    element(app, "ImportScreen::inspect")
        .single_click(PointerEventButton::Left)
        .await;
    for id in ["ImportScreen::name", "ImportScreen::java"] {
        key(app, Key::Tab);
        let input = element(app, id);
        inside(&input, &body);
    }
    // RAM is now TWO native Tab stops: MB text, then its preset arrow.
    // The old one-stop-per-field loop typed "9" into min's arrow while
    // inspecting max's unchanged "4096". Do not click/refocus the inputs here:
    // exact text replacement and model assertions must prove real Tab focus.
    for (id, arbitrary, other_id, other_value, minimum) in [
        (
            "ImportScreen::min-ram",
            "2304",
            "ImportScreen::max-ram",
            "4096",
            true,
        ),
        (
            "ImportScreen::max-ram",
            "5632",
            "ImportScreen::min-ram",
            "2048",
            false,
        ),
    ] {
        key(app, Key::Tab);
        let input = element(app, id);
        let other = element(app, other_id);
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
        let context = format!("{id} {lang} light={light} {w}x{h}");
        assert_eq!(input.accessible_enabled(), Some(true), "{context}");
        assert_eq!(input.accessible_read_only(), Some(false), "{context}");
        assert_eq!(native.size().height, 34., "{context}");
        assert_eq!(presets.size(), slint::LogicalSize::new(34., 34.));
        inside(&native, &input);
        inside(&presets, &input);
        assert!(
            native.absolute_position().x + native.size().width <= presets.absolute_position().x,
            "native text and preset hitboxes must not overlap: {context}"
        );
        let check = |value: &str| {
            assert_eq!(
                input.accessible_value().as_deref(),
                Some(value),
                "{context}"
            );
            assert_eq!(
                other.accessible_value().as_deref(),
                Some(other_value),
                "editing one RAM field must not change its peer: {context}"
            );
            let m = app.global::<ImportModel>();
            let (min, max) = if minimum {
                (value, other_value)
            } else {
                (other_value, value)
            };
            assert_eq!(m.get_min_ram(), min, "{context}");
            assert_eq!(m.get_max_ram(), max, "{context}");
            inside(&input, &body);
            inside(&native, &body);
            inside(&presets, &body);
        };
        let old = input.accessible_value().unwrap();
        replace_text(app, arbitrary); // Ctrl+A and text, not an accessibility setter.
        check(arbitrary);
        key(app, Key::Tab); // Native text -> this field's preset arrow.
        key(app, Key::Return);
        turn().await;
        assert_eq!(presets.accessible_expanded(), Some(true), "{context}");
        key(app, Key::Home);
        key(app, Key::DownArrow);
        key(app, Key::Return);
        turn().await;
        assert_eq!(presets.accessible_expanded(), Some(false), "{context}");
        check("1024"); // Real keyboard selection, separate from arbitrary editing.
        key(app, Key::Backtab); // Closed popup anchor -> its prior native MB input.
        replace_text(app, arbitrary);
        check(arbitrary); // Presets must not make arbitrary values uneditable.
        key(app, Key::Tab);
        // SetValue is a distinct accessibility action, not proof of keyboard
        // focus. Test it separately and restore the fixture before the peer.
        input.set_accessible_value(old.clone());
        check(old.as_str());
        key(app, Key::Return);
        turn().await;
        assert_eq!(presets.accessible_expanded(), Some(true), "{context}");
        key(app, Key::Escape);
        turn().await;
        assert_eq!(presets.accessible_expanded(), Some(false), "{context}");
        check(old.as_str());
        // Leave the preset anchor focused: the next Tab must reach the NEXT
        // MB input (or the footer EULA after max), without a pointer shortcut.
    }
    key(app, Key::Tab);
    let eula = element(app, "ImportScreen::eula");
    inside(&eula, &element(app, "ImportScreen::footer"));
    assert!(!app.global::<ImportModel>().get_accept_eula());
    key(app, " ");
    assert!(
        app.global::<ImportModel>().get_accept_eula(),
        "Tab from max RAM preset must reach EULA: {lang} light={light} {w}x{h}"
    );
}
fn scene(app: &AppWindow, preset: &str, w: f32, h: f32) {
    let prefix = app.get_current_screen();
    let ids: &[&str] = match prefix.as_str() {
        "servers" => &["ServersScreen::settings", "ServersScreen::new-server"],
        "settings" => &[
            "SettingsScreen::back",
            "SettingsScreen::save",
            "SettingsScreen::category-all",
            "SettingsScreen::category-general",
            "SettingsScreen::category-servers",
            "SettingsScreen::category-java",
            "SettingsScreen::category-interface",
            "SettingsScreen::category-notifications",
        ],
        "wizard" => &[
            "WizardScreen::back",
            "WizardScreen::submit",
            "WizardScreen::import-server",
        ],
        "import" => &["ImportScreen::back", "ImportScreen::submit"],
        "server" => &[
            "ServerScreen::back",
            "ServerScreen::start-stop",
            "ServerScreen::restart",
            "ServerScreen::console-tab",
            "ServerScreen::logs-tab",
            "ServerScreen::launch-tab",
            "ServerScreen::files-tab",
            "ServerScreen::players-tab",
        ],
        _ => &[],
    };
    for id in ids {
        button(app, id, w, h);
    }
    let targets: &[&str] = match preset {
        "console" | "console-hints" | "console-running" => {
            &["Console::send", "Console::follow", "Console::clear"]
        }
        p if p.starts_with("logs") => &["LogsTab::follow", "LogsTab::copy", "LogsTab::refresh"],
        p if p.starts_with("launch") => &["LaunchTab::save"],
        "files" | "files-grid" | "files-error" => &[
            "FilesTab::root-path",
            "FilesTab::open-folder",
            "FilesTab::new-file",
            "FilesTab::new-folder",
            "FilesTab::upload",
            "FilesTab::unzip",
            "FilesTab::paste",
            "FilesTab::clear-clipboard",
            "FilesTab::sort-direction",
            "FilesTab::grid",
        ],
        p if p.starts_with("file-") => &[
            "FileOperationDialog::cancel",
            "FileOperationDialog::confirm",
        ],
        "editor" => &["EditorDialog::save", "EditorDialog::close"],
        "editor-error" => &["EditorDialog::close-title"],
        "editor-discard" => &[
            "EditorDialog::cancel-discard",
            "EditorDialog::confirm-discard",
        ],
        "image" | "image-error" => &["ImageViewerDialog::close-image"],
        p if p.starts_with("worlds") => &["ServerScreen::worlds-tab", "ServerScreen::backups-tab"],
        "backups" => &[
            "ServerScreen::worlds-tab",
            "BackupsPage::save-auto",
            "BackupsPage::rename-backup",
            "BackupsPage::restore-backup",
            "BackupsPage::delete-backup",
        ],
        "restore" | "rename-backup" | "delete-world" => {
            &["WorldConfirmDialog::cancel", "WorldConfirmDialog::confirm"]
        }
        "datapack-search" | "datapack-searching" => &[
            "DatapackSearchDialog::search",
            "DatapackSearchDialog::close",
        ],
        "mods-delete" => &["ModDeleteDialog::cancel", "ModDeleteDialog::confirm"],
        p if p.starts_with("mods") || p.starts_with("plugins") => {
            if app.global::<ModsModel>().get_active_page() == "search" {
                &["ModsTab::local", "ModsTab::provider", "ModsTab::clear"]
            } else {
                &["ModsTab::refresh", "ModsTab::multi-select"]
            }
        }
        p if p.starts_with("players") => &["PlayersTab::refresh"],
        "config-discard" | "velocity-discard" => {
            &["ServerScreen::cancel-discard", "ServerScreen::discard"]
        }
        "config" | "config-raw" | "config-error" | "config-loading" => &[
            "ConfigTab::save",
            "ConfigTab::reload",
            "ExportPanel::export",
            "ExportPanel::clear",
        ],
        "velocity-add" => &["VelocityAddDialog::close", "VelocityAddDialog::candidate"],
        "velocity" | "velocity-loading" => &[
            "VelocityTab::save",
            "VelocityTab::reload",
            "VelocityTab::add",
        ],
        _ => &[],
    };
    for id in targets {
        button(app, id, w, h);
    }
    for id in match preset {
        "launch-version" | "launch-applying" => {
            &["LaunchTab::cancel-version", "LaunchTab::apply-version"][..]
        }
        "launch-confirm" => &["LaunchTab::cancel-confirm", "LaunchTab::confirm-apply"][..],
        _ => &[],
    } {
        button(app, id, w, h);
    }
    for frame in ElementHandle::find_by_element_type_name(app, "ModalFrame") {
        bounded(&frame, w, h);
        assert!(
            frame.size().width <= w - 40. && frame.size().height <= h - 20.,
            "modal frame needs margins"
        );
    }
    if prefix == "settings" && !app.global::<SettingsModel>().get_loading() {
        let body = element(app, "SettingsScreen::scroll");
        bounded(&body, w, h);
        assert!(
            body.size().height >= 200.,
            "settings body must remain useful"
        );
        body.scroll(0., -10000.);
        // Every category's lower controls remain reachable, not stretched.
        let last = match preset {
            "settings-java" => Some("SettingsScreen::add-override"),
            "settings-custom" => Some("SettingsScreen::reset-custom"),
            "settings-notifications" => Some("SettingsScreen::test-notification"),
            _ => None,
        };
        if let Some(id) = last {
            button(app, id, w, h);
        }
    }
    if prefix == "import" {
        let footer = element(app, "ImportScreen::footer");
        bounded(&footer, w, h);
        let body = element(app, "ImportScreen::body");
        assert!(body.absolute_position().y + body.size().height <= footer.absolute_position().y);
        body.scroll(0., -10000.);
        for id in [
            "ImportScreen::java",
            "ImportScreen::min-ram",
            "ImportScreen::max-ram",
            "ImportScreen::eula",
        ] {
            bounded(&element(app, id), w, h);
        }
    }
    if preset == "config-raw" {
        // Raw now shares a content-height column with Quick below the MOTD
        // panel. Reach that genuine scrolled viewport instead of assuming the
        // old exclusive Raw mode was always at the top of the page.
        element(app, "ConfigTab::body").scroll(0., -10000.);
        assert!(element(app, "ConfigTab::raw").size().height >= 200.);
        assert!(element(app, "ConfigTab::quick-panel").size().height >= 200.);
        let quick = element(app, "ConfigTab::quick-panel");
        let raw = element(app, "ConfigTab::raw-panel");
        assert_eq!(quick.size().height, raw.size().height);
        assert_eq!(
            quick.absolute_position().y + quick.size().height,
            raw.absolute_position().y + raw.size().height
        );
        element(app, "ConfigTab::body").scroll(0., 10000.);
    }
    if preset == "editor" {
        assert!(element(app, "EditorDialog::content").size().height > 300.);
    }
    if preset == "editor-error" {
        assert!(!app.global::<EditorModel>().get_ready());
        assert_eq!(
            ElementHandle::find_by_element_id(app, "EditorDialog::content").count(),
            0,
            "failed load never creates editable input"
        );
        assert_eq!(
            ElementHandle::find_by_element_id(app, "EditorDialog::save").count(),
            0,
            "no actionable Save/history toolbar before ready"
        );
        assert!(!app.global::<EditorModel>().get_error().is_empty());
    }
    if preset == "shutdown" {
        for id in [
            "AppWindow::shutdown-overlay",
            "AppWindow::shutdown-heading",
            "AppWindow::shutdown-detail",
        ] {
            bounded(&element(app, id), w, h);
        }
    }
    if preset == "toast" {
        bounded(&element(app, "AppWindow::toast-stack"), w, h);
    }
    if preset == "fallback" {
        let back = ElementHandle::find_by_element_type_name(app, "GhostButton")
            .next()
            .unwrap();
        bounded(&back, w, h);
        assert!((back.size().height - 34.).abs() < 0.1);
    }
    // Inspect real nested viewport movement, not just a full accessible label.
    for notice in ElementHandle::find_by_element_type_name(app, "Notice") {
        let full = notice.accessible_label().unwrap_or_default();
        if full.len() > 500 {
            let message = notice
                .query_descendants()
                .match_id("Notice::message")
                .find_first()
                .unwrap();
            assert!(
                message.size().height > notice.size().height,
                "long notices must have scrollable content"
            );
            notice.scroll(0., -10000.);
            assert!(
                message.absolute_position().y + message.size().height
                    <= notice.absolute_position().y + notice.size().height + 0.1,
                "full notice end must be scroll-reachable"
            );
            assert_eq!(notice.accessible_label().unwrap(), full);
        }
    }
}

#[test]
fn all_surfaces_ru_en_dark_light_geometry_and_modal_keyboard_guards() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    slint::spawn_local(async move {
        check_all().await;
        done.set(true);
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(completed.get(), "all presentation scenarios must finish");
}
async fn check_all() {
    let app = AppWindow::new().unwrap();
    gallery::wire_view_only(&app);
    app.show().unwrap();
    let metrics = LabelMetrics::new().unwrap();
    for lang in ["ru", "en"] {
        for light in [false, true] {
            for (w, h) in [(940., 620.), (1280., 820.)] {
                app.window().set_size(slint::LogicalSize::new(w, h));
                for preset in gallery::PRESETS {
                    gallery::show(&app, preset, lang, light).unwrap();
                    eprintln!("scene {preset} {lang} light={light} {w}x{h}");
                    scene(&app, preset, w, h);
                    // Visible operational captions must fit. Icon-only Save instead
                    // presents the full action via its accessible name and tooltip.
                    for id in [
                        "ServerScreen::console-tab",
                        "ServerScreen::files-tab",
                        "SettingsScreen::save",
                        "FilesTab::clear-clipboard",
                        "ModsTab::local",
                        "ImportScreen::submit",
                    ] {
                        if let Some(e) = ElementHandle::find_by_element_id(&app, id).next() {
                            if id == "SettingsScreen::save" {
                                assert_eq!(e.size(), slint::LogicalSize::new(34., 34.));
                                let glyph = e
                                    .query_descendants()
                                    .match_id("FileAction::glyph")
                                    .find_first()
                                    .unwrap();
                                assert_eq!(glyph.size(), slint::LogicalSize::new(14., 14.));
                                inside(&glyph, &e);
                                let name = e.accessible_label().unwrap();
                                assert_eq!(name, e.accessible_description().unwrap());
                                assert!(!name.is_empty());
                                metrics.set_value(name);
                                metrics.set_text_size(12.);
                                assert!(
                                    metrics.get_text_width() <= 304.,
                                    "Save tooltip label must fit"
                                );
                                continue;
                            }
                            metrics.set_value(if id == "ModsTab::local" {
                                e.accessible_label().unwrap()
                            } else {
                                e.accessible_description().unwrap()
                            });
                            metrics.set_text_size(
                                if matches!(id, "FilesTab::clear-clipboard" | "ModsTab::local") {
                                    12.
                                } else {
                                    13.
                                },
                            );
                            let text_width = if id.ends_with("-tab") {
                                e.query_descendants()
                                    .match_id("DashboardTab::caption")
                                    .find_first()
                                    .unwrap()
                                    .size()
                                    .width
                            } else if matches!(id, "FilesTab::clear-clipboard" | "ModsTab::local") {
                                e.query_descendants()
                                    .match_id("FileAction::caption")
                                    .find_first()
                                    .unwrap()
                                    .size()
                                    .width
                            } else {
                                e.size().width - 16.
                            };
                            assert!(
                                metrics.get_text_width() <= text_width + 0.1,
                                "clipped operational label {id}"
                            );
                        }
                    }
                }
                mods_shrinking_preview(&app, lang, light, w, h);
                shared_focus(&app, lang, light, w, h).await;
            }
        }
    }
    // Pointer and keyboard must not escape a genuine shared confirmation to
    // fire an underlying server action. Initial Enter is the safe Cancel.
    gallery::show(&app, "servers", "en", false).unwrap();
    let escaped = Rc::new(Cell::new(0));
    let count = escaped.clone();
    app.global::<ServersModel>()
        .on_start(move |_| count.set(count.get() + 1));
    let count = escaped.clone();
    app.global::<ServersModel>()
        .on_open_server(move |_| count.set(count.get() + 1));
    let deleted = Rc::new(Cell::new(0));
    let count = deleted.clone();
    app.global::<ServersModel>()
        .on_delete(move |_| count.set(count.get() + 1));
    ElementHandle::find_by_accessible_label(&app, "Delete")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    key(&app, Key::Return);
    assert_eq!(deleted.get(), 0, "initial Enter may not delete");
    assert_eq!(escaped.get(), 0);
    ElementHandle::find_by_accessible_label(&app, "Delete")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    for _ in 0..40 {
        key(&app, Key::Tab);
    }
    key(&app, Key::Return);
    assert_eq!(
        escaped.get(),
        0,
        "Tab may not escape confirmation to underlying server actions"
    );
    // The mods confirmation previously lacked a backdrop pointer blocker.
    gallery::show(&app, "mods-delete", "en", true).unwrap();
    // Mount an otherwise interactive search control beneath the synthetic
    // warning to test the backdrop, not merely a button's disabled binding.
    app.global::<ModsModel>().set_active_page("search".into());
    let queries = Rc::new(Cell::new(0));
    let count = queries.clone();
    app.global::<ModsModel>()
        .on_query_edited(move |_| count.set(count.get() + 1));
    element(&app, "ModsTab::clear")
        .single_click(PointerEventButton::Left)
        .await;
    assert_eq!(
        queries.get(),
        0,
        "modal blocks underlying clear-search click"
    );
    // Dirty/loading guards remain unchanged, with full accessible error text.
    gallery::show(&app, "config-discard", "ru", false).unwrap();
    assert!(!element(&app, "ServerScreen::back")
        .accessible_enabled()
        .unwrap());
    assert!(!element(&app, "ConfigTab::save")
        .accessible_enabled()
        .unwrap());
    assert!(app.global::<ConfigModel>().get_dirty());
    gallery::show(&app, "editor-error", "ru", false).unwrap();
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "EditorDialog::save").count(),
        0,
        "unready error has no Save/history workspace"
    );
    assert_eq!(
        ElementHandle::find_by_element_id(&app, "EditorDialog::content").count(),
        0
    );
    assert!(element(&app, "EditorDialog::close-title")
        .accessible_enabled()
        .unwrap());
    let saves = Rc::new(Cell::new(0));
    let count = saves.clone();
    app.global::<EditorModel>()
        .on_save(move || count.set(count.get() + 1));
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "s".into() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "s".into() });
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    assert_eq!(saves.get(), 0, "unready CtrlS cannot bypass absent Save");
    assert!(app.global::<EditorModel>().get_error().len() > 500);
    gallery::show(&app, "worlds", "en", false).unwrap();
    assert!(!element(&app, "WorldsTab::save-settings")
        .accessible_enabled()
        .unwrap());
    assert!(app.global::<WorldsModel>().get_ready());
    // Many long export warnings share a bounded details viewport, rather than
    // accumulating twenty individually bounded notices above the Config form.
    gallery::show(&app, "config", "ru", true).unwrap();
    app.window().set_size(slint::LogicalSize::new(940., 620.));
    let warnings = (0..20)
        .map(|i| {
            format!("Warning {i}: synthetic optional file unavailable. ")
                .repeat(4)
                .into()
        })
        .collect::<Vec<slint::SharedString>>();
    let last = warnings.last().unwrap().clone();
    app.global::<ExportModel>()
        .set_warnings(gallery::list(warnings));
    app.global::<ExportModel>()
        .set_error("Synthetic export error. ".repeat(40).into());
    let details = element(&app, "ExportPanel::details");
    assert!(details.size().height <= 96.1);
    assert!(element(&app, "ConfigTab::body").size().height >= 200.);
    button(&app, "ConfigTab::save", 940., 620.);
    button(&app, "ExportPanel::export", 940., 620.);
    details.scroll(0., -100000.);
    let last = ElementHandle::find_by_accessible_label(&app, &last)
        .next()
        .unwrap();
    inside(&last, &details);
    app.hide().unwrap();
}
