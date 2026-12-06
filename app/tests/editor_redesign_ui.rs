//! Actual native TextInput history/selection/clipboard on the pinned mock backend.
//! Synthetic Save is baseline-only; production bytes/races are tested separately.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, EditorModel, FilesModel};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model,
};
use std::time::{Duration, Instant};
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
fn command(app: &AppWindow, modifier: Key, text: impl Into<slint::SharedString>, shift: bool) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: modifier.into(),
    });
    if shift {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
    }
    key(app, text);
    if shift {
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
    }
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: modifier.into(),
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
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..2 {
        turn().await;
    }
    while app.global::<EditorModel>().get_analysis_pending() {
        assert!(Instant::now() < deadline, "analysis completion");
        turn().await;
    }
}
fn click(app: &AppWindow, id: &str) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
    e(app, id).mock_single_click(PointerEventButton::Left);
}
fn inside(item: &ElementHandle, parent: &ElementHandle) {
    let p = item.absolute_position();
    let q = parent.absolute_position();
    let s = item.size();
    let t = parent.size();
    assert!(
        p.x >= q.x - 0.1
            && p.y >= q.y - 0.1
            && p.x + s.width <= q.x + t.width + 0.1
            && p.y + s.height <= q.y + t.height + 0.1,
        "{:?} {p:?} {s:?} outside {q:?} {t:?}",
        item.id()
    );
}

fn measurements(app: &AppWindow) -> Vec<f32> {
    e(app, "CodeEditor::probe-metrics")
        .accessible_label()
        .unwrap()
        .split(';')
        .map(|s| s.parse().unwrap())
        .collect()
}
fn assert_native_row(app: &AppWindow, line: usize) {
    let probe = e(app, "CodeEditor::probe-scroll")
        .accessible_label()
        .unwrap();
    let parts = probe.split(';').collect::<Vec<_>>();
    let pitch = parts[1].parse::<f32>().unwrap();
    assert_eq!(
        parts[3].parse::<usize>().unwrap(),
        line,
        "active row follows actual native cursor, not floor at a fractional boundary"
    );
    assert!(
        (pitch - 20.).abs() < 0.0001,
        "actual shaped integral line box: {pitch}"
    );
    let metrics = measurements(app);
    assert!(
        (metrics[3] - (line - 1) as f32 * pitch).abs() < 0.05,
        "native cursor Y {}, gutter Y {} at {line}: no cumulative drift",
        metrics[3],
        (line - 1) as f32 * pitch
    );
    let number = ElementHandle::find_by_element_id(app, "CodeEditor::number")
        .find(|n| {
            n.accessible_label()
                .unwrap()
                .split('·')
                .next()
                .unwrap()
                .trim()
                == format!("Line {line}")
        })
        .unwrap_or_else(|| panic!("missing revealed row {line}"));
    inside(&number, &e(app, "CodeEditor::gutter"));
    inside(&number, &e(app, "EditorDialog::content"));
    let scroll = e(app, "CodeEditor::scroll");
    assert!(
        number.absolute_position().y + number.size().height
            <= scroll.absolute_position().y + metrics[4] + 0.05,
        "whole row/marker must fit actual visible viewport, including EOF"
    );
    let xy = parts[0]
        .split(',')
        .map(|s| s.parse::<f32>().unwrap())
        .collect::<Vec<_>>();
    assert!(
        (number.absolute_position().y - (scroll.absolute_position().y + 8. + xy[1] + metrics[3]))
            .abs()
            < 0.05,
        "native row and visible gutter origin agree"
    );
}

#[test]
fn real_history_gutter_changes_shortcuts_save_and_disabled_lifetimes() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    slint::spawn_local(async {
        let app=AppWindow::new().unwrap();gallery::wire_view_only(&app);gallery::show(&app,"editor-reference","en",false).unwrap();let _analysis=gallery::wire_editor_demo(&app).unwrap();app.show().unwrap();
        let m=app.global::<EditorModel>();
        // Unlike the old fixed-string assertion, this measures the REAL input's
        // preferred width on the backend's parley font shaping path. Named
        // embedded family is not the testing backend's synthetic fixed font.
        gallery::show(&app,"editor-reference-plain","en",false).unwrap();click(&app,"CodeEditor::input");
        let mut advances=Vec::new();
        for text in ["iiiiiiii","WWWWWWWW","00000000","........","ЖЖЖЖЖЖЖЖ","яяяяяяяя","ΩΩΩΩΩΩΩΩ","λλλλλλλλ"] {
            command(&app,Key::Control,"a",false);key(&app,text);turn().await;assert_eq!(m.get_content(),text);let measured=measurements(&app);assert!(measured[0]>50.);advances.push(measured[0]);
        }
        assert!(advances.iter().all(|w|(*w-advances[0]).abs()<0.01),"resolved Latin/Cyrillic/Greek native equal advances: {advances:?}");
        eprintln!("embedded DejaVu Sans Mono: actual input 8-character preferred-widths {advances:?}");
        for lang in ["en","ru"]{for palette in ["kanagawa","light","catppuccin"]{for(w,h)in[(940.,620.),(1280.,820.)]{
            gallery::show(&app,"editor-reference-dirty",lang,false).unwrap();gallery::palette_named(&app,palette);app.window().set_size(slint::LogicalSize::new(w,h));m.invoke_analyze();analyzed(&app).await;
            let code=e(&app,"EditorDialog::content");assert!(code.size().width>=700.&&code.size().height>=300.);
            let toolbar=e(&app,"EditorDialog::toolbar");assert_eq!(toolbar.size().height,28.);
            for id in ["path","status","undo","redo","save","close"]{inside(&e(&app,&format!("EditorDialog::{id}")),&toolbar);}
            assert_eq!(m.get_changed_count(),1);assert_eq!(m.invoke_line_kind(15,m.get_analysis_revision()),"changed");
            let number=ElementHandle::find_by_element_id(&app,"CodeEditor::number").find(|n|n.accessible_label().unwrap().contains(if lang=="ru"{"Строка 15"}else{"Line 15"})).unwrap();
            let marker=number.query_descendants().match_id("CodeEditor::marker").find_first().unwrap();assert_eq!(marker.size().width,3.);inside(&marker,&number);
        }}}
        gallery::show(&app,"editor-reference-properties","en",false).unwrap();app.window().set_size(slint::LogicalSize::new(940.,620.));m.invoke_analyze();analyzed(&app).await;
        let baseline=m.get_content();click(&app,"CodeEditor::input");command(&app,Key::Control,Key::End,false);key(&app,"extra=世界\n");analyzed(&app).await;
        let typed=m.get_content();assert_eq!(typed,format!("{baseline}extra=世界\n"));assert!(m.get_dirty());assert!(m.get_changed_count()>0);
        click(&app,"EditorDialog::undo");analyzed(&app).await;assert_eq!(m.get_content(),baseline,"button uses native history");assert!(!m.get_dirty());assert_eq!(m.get_changed_count(),0);
        command(&app,Key::Control,"y",false);analyzed(&app).await;assert_eq!(m.get_content(),typed,"CtrlY uses same native redo");
        command(&app,Key::Control,"z",false);assert_eq!(m.get_content(),baseline);command(&app,Key::Control,"z",true);assert_eq!(m.get_content(),typed);
        command(&app,Key::Meta,"z",false);assert_eq!(m.get_content(),baseline);command(&app,Key::Meta,"z",true);assert_eq!(m.get_content(),typed,"Meta history aliases native operations");
        key(&app,"!");let keyboard_caret=m.get_content();command(&app,Key::Control,"z",false);assert_eq!(m.get_content(),typed);
        click(&app,"EditorDialog::undo");click(&app,"EditorDialog::redo");assert_eq!(m.get_content(),typed);
        key(&app,"!");assert_eq!(m.get_content(),keyboard_caret,"toolbar history refocus preserves SAME native caret as keyboard redo (not an invented EOF position)");
        click(&app,"EditorDialog::save");analyzed(&app).await;let saved=m.get_content();assert_eq!(m.get_saved_content(),saved);assert!(!m.get_dirty());assert_eq!(m.get_changed_count(),0);
        command(&app,Key::Control,"z",false);analyzed(&app).await;assert_ne!(m.get_content(),saved,"Save never resets native undo");assert!(m.get_dirty());assert!(m.get_changed_count()>0);
        command(&app,Key::Control,"y",false);analyzed(&app).await;assert_eq!(m.get_content(),saved);assert_eq!(m.get_changed_count(),0);

        // Unicode selection replacement and native clipboard, using public UTF8
        // selection API (never internal cursor/anchor/preedit properties).
        let at=saved.find("世界").unwrap();let code=e(&app,"EditorDialog::content");code.set_accessible_selection_offsets(at as i32,(at+"世界".len())as i32);command(&app,Key::Control,"c",false);command(&app,Key::Control,Key::End,false);command(&app,Key::Control,"v",false);assert!(m.get_content().ends_with("世界"));
        command(&app,Key::Control,"z",false);assert_eq!(m.get_content(),saved);
        code.set_accessible_selection_offsets(at as i32,(at+"世界".len())as i32);key(&app,Key::Delete);let deleted=m.get_content();assert_eq!(deleted,format!("{}{}",&saved[..at],&saved[at+"世界".len()..]));click(&app,"EditorDialog::undo");assert_eq!(m.get_content(),saved);

        // History functions ignore enabled/read-only internally, so wrapper and
        // shortcut admission must guard them explicitly under discard/saving.
        key(&app,"dirty");analyzed(&app).await;let before=m.get_content();key(&app,Key::Escape);assert!(m.get_discard_open());
        for id in ["undo","redo","save"]{let button=e(&app,&format!("EditorDialog::{id}"));assert_eq!(button.accessible_enabled(),Some(false));button.invoke_accessible_default_action();}
        command(&app,Key::Control,"s",false);command(&app,Key::Control,"z",false);command(&app,Key::Control,"y",false);assert_eq!(m.get_content(),before);assert_ne!(m.get_saved_content(),before);
        command(&app,Key::Control,"ы",false);command(&app,Key::Control,"я",false);command(&app,Key::Control,"н",false);assert_eq!(m.get_content(),before);assert_ne!(m.get_saved_content(),before);
        click(&app,"EditorDialog::cancel-discard");assert!(!m.get_discard_open());assert_eq!(m.get_content(),before);
        click(&app,"CodeEditor::input");m.set_saving(true);command(&app,Key::Control,"z",false);e(&app,"EditorDialog::undo").invoke_accessible_default_action();assert_eq!(m.get_content(),before);key(&app,"during-save");assert!(m.get_content().contains("during-save"),"typing during save remains allowed");m.set_saving(false);

        gallery::show(&app,"editor-reference-large","en",false).unwrap();m.invoke_analyze();analyzed(&app).await;click(&app,"EditorDialog::content");command(&app,Key::Control,Key::End,false);turn().await;
        let original=m.get_content();assert_eq!(original.split('\n').count(),10001);assert_native_row(&app,10001);
        let actual=measurements(&app);assert!((actual[1]-200020.).abs()<0.05,"actual native paragraph extent includes trailing empty row without drift: {}",actual[1]);
        key(&app,"ENDCHECK");analyzed(&app).await;assert_eq!(m.get_content(),format!("{original}ENDCHECK"));assert_eq!(m.get_changed_count(),1);assert_eq!(m.invoke_line_kind(10001,m.get_analysis_revision()),"changed");assert_native_row(&app,10001);
        let last=ElementHandle::find_by_element_id(&app,"CodeEditor::number").find(|n|n.accessible_label().unwrap()=="Line 10001 · Changed").unwrap();let marker=last.query_descendants().match_id("CodeEditor::marker").find_first().unwrap();inside(&marker,&last);inside(&marker,&e(&app,"CodeEditor::gutter"));
        // Native cursor-position-changed precedes edited/line-count projection:
        // Enter must reveal the NEW trailing row, never cap to the old model.
        key(&app,"\n");analyzed(&app).await;assert_eq!(m.get_content(),format!("{original}ENDCHECK\n"));assert_native_row(&app,10002);
        command(&app,Key::Control,"z",false);analyzed(&app).await;assert_eq!(m.get_content(),format!("{original}ENDCHECK"));assert_native_row(&app,10001);
        command(&app,Key::Control,"z",false);analyzed(&app).await;assert_eq!(m.get_content(),original);
        for(w,h)in[(940.,620.),(1280.,820.)]{app.window().set_size(slint::LogicalSize::new(w,h));for line in [100usize,1000,5001,10001]{
            let offset=original.split_inclusive('\n').take(line-1).map(str::len).sum::<usize>();
            e(&app,"EditorDialog::content").set_accessible_selection_offsets(offset as i32,offset as i32);key(&app,Key::End);turn().await;assert_native_row(&app,line);
            let x_before=e(&app,"CodeEditor::gutter").absolute_position().x;key(&app,"X");analyzed(&app).await;assert_native_row(&app,line);assert_eq!(m.get_changed_count(),1);assert_eq!(m.invoke_line_kind(line as i32,m.get_analysis_revision()),"changed");
            let edited=m.get_content();let changed=original.split('\n').zip(edited.split('\n')).enumerate().filter_map(|(i,(a,b))|(a!=b).then_some(i+1)).collect::<Vec<_>>();assert_eq!(changed,vec![line]);assert_eq!(e(&app,"CodeEditor::gutter").absolute_position().x,x_before);
            command(&app,Key::Control,"z",false);analyzed(&app).await;assert_eq!(m.get_content(),original,"history/raw text unchanged by geometry repair");
        }}
        command(&app,Key::Control,Key::End,false);turn().await;
        let probe=e(&app,"CodeEditor::probe-scroll").accessible_label().unwrap();let segments=probe.split(';').collect::<Vec<_>>();let xy=segments[0].split(',').map(|s|s.parse::<f32>().unwrap()).collect::<Vec<_>>();assert!(xy[1]<0.);assert!(segments[2].parse::<i32>().unwrap()>9900);
        let height=e(&app,"CodeEditor::input").size().height;let line=segments[1].parse::<f32>().unwrap();assert!((height/m.get_line_count() as f32-line).abs()<0.1,"gutter and native line metrics agree");
        command(&app,Key::Control,Key::Home,false);
        let text=m.get_content();let at=text.find("setting-5000:").unwrap();let end=at+text[at..].find('\n').unwrap();e(&app,"EditorDialog::content").set_accessible_selection_offsets(end as i32,end as i32);turn().await;
        let scrolled=e(&app,"CodeEditor::probe-scroll").accessible_label().unwrap();assert!(scrolled.split(';').next().unwrap().split(',').next().unwrap().parse::<f32>().unwrap()<0.,"native long-line caret reveal horizontal");
        // New document lifecycle, including the SAME path/text: no carried history.
        m.set_open(false);m.set_ready(false);turn().await;gallery::show(&app,"editor-reference-properties","en",false).unwrap();turn().await;let fresh=m.get_content();click(&app,"CodeEditor::input");command(&app,Key::Control,"z",false);assert_eq!(m.get_content(),fresh);
        command(&app,Key::Control,Key::End,false);key(&app,"Русский Ω");let ru=m.get_content();command(&app,Key::Control,"я",false);assert_eq!(m.get_content(),fresh);command(&app,Key::Control,"н",false);assert_eq!(m.get_content(),ru);command(&app,Key::Control,"ы",false);analyzed(&app).await;assert_eq!(m.get_saved_content(),ru);command(&app,Key::Control,"я",false);assert!(m.get_dirty());command(&app,Key::Control,"Я",true);assert_eq!(m.get_content(),ru);command(&app,Key::Control,"ф",false);command(&app,Key::Control,"с",false);command(&app,Key::Control,"ч",false);assert!(m.get_content().is_empty());command(&app,Key::Control,"я",false);assert_eq!(m.get_content(),ru);command(&app,Key::Control,Key::End,false);command(&app,Key::Control,"м",false);assert_eq!(m.get_content(),format!("{ru}{ru}"));command(&app,Key::Control,"я",false);assert_eq!(m.get_content(),fresh,"native history coalesces contiguous insertion/paste, no alternate RU history");command(&app,Key::Control,"y",false);assert_eq!(m.get_content(),format!("{ru}{ru}"));
        for preset in ["editor-reference-loading","editor-reference-error"]{gallery::show(&app,preset,"en",false).unwrap();turn().await;assert_eq!(ElementHandle::find_by_element_id(&app,"EditorDialog::content").count(),0);let text=m.get_content();command(&app,Key::Control,"s",false);command(&app,Key::Control,"z",false);assert_eq!(m.get_content(),text);}
        // In-memory RGBA previews preserve accepted row/cell geometry and fallback.
        for preset in ["thumbnail-list","thumbnail-grid","thumbnail-fallback"]{gallery::show(&app,preset,"en",false).unwrap();let rows=ElementHandle::find_by_element_type_name(&app,"FileRow").collect::<Vec<_>>();assert_eq!(rows.len(),5);for row in rows{assert_eq!(row.size().height,if preset=="thumbnail-grid"{96.}else{38.});}let count=app.global::<FilesModel>().get_entries().iter().filter(|r|r.has_thumbnail).count();assert_eq!(count,if preset=="thumbnail-fallback"{0}else{2});}
        app.hide().unwrap();slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop().unwrap();
}
