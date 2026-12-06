//! Real bundled typography and native code metrics on the display-free backend.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{font_view, AppWindow, EditorModel, SettingsModel, Typography};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

slint::slint! {
    export component PlatformFontProbe inherits Window {
        default-font-family: "";
        in property <string> text: "System: Русский Ёжик 0123456789";
        in property <length> sample-width;
        out property <length> system-width: reference.preferred-width;
        out property <length> preview-width: preview.preferred-width;
        out property <length> system-ascent: reference.font-metrics.ascent;
        out property <length> system-descent: reference.font-metrics.descent;
        out property <length> system-height: reference.preferred-height;
        reference := Text { text: root.text; width: root.sample-width; wrap: word-wrap; font-size: 14px; }
        preview := Text { text: root.text; width: root.sample-width; wrap: word-wrap; font-family: "sans-serif"; font-size: 14px; }
    }
}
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
fn ctrl(app: &AppWindow, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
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
async fn analyzed(app: &AppWindow) {
    let end = Instant::now() + Duration::from_secs(10);
    turn().await;
    turn().await;
    while app.global::<EditorModel>().get_analysis_pending() {
        assert!(Instant::now() < end);
        turn().await;
    }
}
fn inside(item: &ElementHandle, viewport: &ElementHandle) {
    let (p, s, q, t) = (
        item.absolute_position(),
        item.size(),
        viewport.absolute_position(),
        viewport.size(),
    );
    assert!(
        p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?}: {p:?}/{s:?} outside {q:?}/{t:?}",
        item.id()
    );
}
fn reveal(app: &AppWindow, id: &str) -> ElementHandle {
    let scroll = e(app, "SettingsScreen::scroll");
    scroll.scroll(0., 100000.);
    for _ in 0..12 {
        if let Some(item) = ElementHandle::find_by_element_id(app, id).next() {
            let p = item.absolute_position();
            let q = scroll.absolute_position();
            if p.y >= q.y && p.y + item.size().height <= q.y + scroll.size().height {
                return item;
            }
        }
        scroll.scroll(0., -90.);
    }
    panic!("unreachable font control {id}");
}
fn metrics(app: &AppWindow) -> Vec<f32> {
    e(app, "CodeEditor::probe-metrics")
        .accessible_label()
        .unwrap()
        .split(';')
        .map(|v| v.parse().unwrap())
        .collect()
}

fn preview_metrics(app: &AppWindow) -> Vec<f32> {
    // Caller reveals the UI sample completely; the code sample is below it.
    let label = e(app, "FontSample::metrics-probe")
        .accessible_label()
        .unwrap();
    eprintln!("actual Settings FontSample metric label: {label}");
    label
        .split(';')
        // Slint 1.18.1 SharedString::from_number uses the bundled locale's
        // decimal separator (string.rs); RU uses comma. Keep every field and
        // the same strict numeric comparison, normalize only that separator.
        .map(|v| v.replace(',', ".").parse().unwrap())
        .collect()
}

fn assert_actual_system_preview(app: &AppWindow, platform: &PlatformFontProbe) {
    let t = app.global::<Typography>();
    assert_eq!(t.get_ui_id(), "monocraft");
    reveal(app, "SettingsScreen::font-ui-system").invoke_accessible_default_action();
    assert_eq!(app.global::<SettingsModel>().get_ui_font(), "system");
    let frame = reveal(app, "SettingsScreen::font-ui-preview");
    let sample = e(app, "FontSample::sample");
    inside(&sample, &frame);
    let text = sample.accessible_label().unwrap();
    assert!(text.contains("Ёжик") && text.contains("0123456789") && text.contains("[]{}"));
    platform.set_text(text);
    platform.set_sample_width(sample.size().width);
    let actual = preview_metrics(app);
    let expected = [
        platform.get_system_ascent(),
        platform.get_system_descent(),
        platform.get_system_width(),
        platform.get_system_height(),
    ];
    assert_eq!(actual.len(), 4);
    assert!(
        actual
            .iter()
            .zip(&expected)
            .all(|(a, b)| (a - b).abs() < 0.01),
        "actual Settings System FontSample differs from platform default: {actual:?}/{expected:?}"
    );
    assert_eq!(
        t.get_ui_id(),
        "monocraft",
        "preview must not change the active UI"
    );
    reveal(app, "SettingsScreen::font-ui-monocraft").invoke_accessible_default_action();
    reveal(app, "SettingsScreen::font-ui-preview");
    let mono = preview_metrics(app);
    assert!(
        actual.iter().zip(&mono).any(|(a, b)| (a - b).abs() > 0.1),
        "actual sample metrics must distinguish System from inherited Monocraft: {actual:?}/{mono:?}"
    );
    eprintln!("actual Settings preview inside Monocraft UI: system={actual:?}, default={expected:?}, monocraft={mono:?}");
}

#[test]
fn independent_restart_fonts_previews_layout_and_actual_editor_metrics() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    slint::spawn_local(async move {
        for ui in ["system","dejavu","monocraft"] {for code in ["dejavu","monocraft"] {
            let app=AppWindow::new().unwrap();
            assert!(font_view::apply_startup(&app,ui,code));
            gallery::wire_view_only(&app);
            app.show().unwrap();
            assert!(!font_view::apply_startup(&app,"monocraft","monocraft"));
            let t=app.global::<Typography>();
            assert_eq!(t.get_ui_id(),ui);assert_eq!(t.get_code_id(),code);
            let platform=PlatformFontProbe::new().unwrap();
            assert_eq!(platform.get_system_width(),platform.get_preview_width(),"explicit platform preview does not inherit the chosen UI face");
            for lang in ["en","ru"] {for(w,h)in[(940.,620.),(1280.,820.)] {
                app.window().set_size(slint::LogicalSize::new(w,h));
                gallery::show(&app,"settings-fonts",lang,false).unwrap();
                gallery::wire_fonts_demo(&app);
                let m=app.global::<SettingsModel>();
                assert_eq!(m.get_ui_font(),ui);assert_eq!(m.get_code_font(),code);
                let scroll=e(&app,"SettingsScreen::scroll");
                for id in ["font-ui-system","font-ui-dejavu","font-ui-monocraft","font-ui-preview","font-code-dejavu","font-code-monocraft","font-code-preview","font-licenses"] {
                    inside(&reveal(&app,&format!("SettingsScreen::{id}")),&scroll);
                }
                if ui == "monocraft" { assert_actual_system_preview(&app,&platform); }
                reveal(&app,"SettingsScreen::font-ui-monocraft").invoke_accessible_default_action();
                assert_eq!(m.get_ui_font(),"monocraft");assert_eq!(m.get_code_font(),code);
                assert_eq!(t.get_ui_id(),ui,"preview never changes the running family");
                assert_eq!(t.get_code_id(),code);
                m.invoke_save();
                assert!(!m.get_dirty());assert_eq!(t.get_ui_id(),ui);
                m.invoke_select_font("code".into(),"monocraft".into());
                m.invoke_back();assert!(m.get_exit_open());
                m.invoke_discard_and_leave();assert_eq!(m.get_code_font(),code);
            }}
            // Actual production editor input: equal advances without fallback,
            // and integral20px rows even for Monocraft's nonzero leading.
            gallery::show(&app,"editor-reference-plain","en",false).unwrap();
            let _analysis=gallery::wire_editor_demo(&app).unwrap();
            let editor=app.global::<EditorModel>();
            let mut widths=Vec::new();
            for text in ["iiiiiiii","WWWWWWWW","00000000","ЖЖЖЖЖЖЖЖ","яяяяяяяя","ЁЁЁЁЁЁЁЁ","->!=<>=="] {
                e(&app,"EditorDialog::content").set_accessible_value(text);
                analyzed(&app).await;
                widths.push(metrics(&app)[0]);
            }
            assert!(widths.iter().all(|w|(*w-widths[0]).abs()<0.01),"{ui}/{code}: {widths:?}");
            let raw=8.*13.*if code=="monocraft"{720./1080.}else{1233./2048.};
            assert!(widths[0]>=raw-0.1 && widths[0]<=raw+2.,"resolved expected bundled advance {code}: {widths:?}/{raw}");
            let content=(0..1000).map(|i|format!("строка-{i:04}=0123456789")).collect::<Vec<_>>().join("\n");
            e(&app,"EditorDialog::content").set_accessible_value(&content);
            analyzed(&app).await;
            // Native public cursor navigation, never a private caret getter.
            e(&app,"CodeEditor::input").mock_single_click(slint::platform::PointerEventButton::Left);
            ctrl(&app,Key::End);turn().await;
            let actual=metrics(&app);
            assert!((actual[1]-20000.).abs()<0.05,"{code}: native1000-row height {}",actual[1]);
            assert!((actual[3]-19980.).abs()<0.05,"{code}: actual final caret Y {}",actual[3]);
            let at=content.find("строка-0001").unwrap();
            e(&app,"EditorDialog::content").set_accessible_selection_offsets(at as i32,(at+"строка-0001".len())as i32);
            key(&app,"Ёжик"); analyzed(&app).await;
            let mut replaced=content.clone();
            replaced.replace_range(at..at+"строка-0001".len(),"Ёжик");
            assert_eq!(editor.get_content(),replaced);
            // Slint 1.18.1 text.rs records selection removal and insertion as
            // two native undo items (delete_selection + TextInsert), including
            // on the unchanged default DejaVu face. Preserve that exact stack,
            // not an invented atomic replacement/alternate history.
            let mut removed=content.clone();
            removed.replace_range(at..at+"строка-0001".len(),"");
            ctrl(&app,"z");analyzed(&app).await;assert_eq!(editor.get_content(),removed);
            ctrl(&app,"z");analyzed(&app).await;assert_eq!(editor.get_content(),content);
            ctrl(&app,"y");analyzed(&app).await;assert_eq!(editor.get_content(),removed);
            ctrl(&app,"y");analyzed(&app).await;assert_eq!(editor.get_content(),replaced);
            eprintln!("font matrix ui={ui} code={code}: widths={widths:?}; native rows/caret20px, undo/selection retained");
            app.hide().unwrap();
        }}
        done.set(true);slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop_until_quit().unwrap();
    assert!(complete.get(), "all typography scenarios must execute");
}
