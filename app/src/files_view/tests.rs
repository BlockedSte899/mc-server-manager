//! Runs on the unified production bridge event loop, no second backend or
//! copied callbacks. All disk effects and native seams are temporary fixtures.
use super::*;
use crate::services::autostart::DesktopAutostart;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        Condvar,
    },
    time::{Duration, Instant},
};
#[path = "preview_tests.rs"]
mod preview_tests;

fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, label)
        .next()
        .unwrap_or_else(|| panic!("missing label {label}"))
}
fn click_element(app: &AppWindow, e: ElementHandle) {
    let p = e.absolute_position();
    let s = e.size();
    let position = slint::LogicalPosition::new(p.x + s.width / 2., p.y + s.height / 2.);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}
fn click(app: &AppWindow, id: &str) {
    click_element(app, element(app, id));
}
fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn control(app: &AppWindow, text: impl Into<slint::SharedString>) {
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, text);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
fn edit(app: &AppWindow, id: &str, text: &str) {
    click(app, id);
    control(app, "a");
    key(app, Key::Backspace);
    key(app, text);
}
async fn turn() {
    after(Duration::from_millis(1)).await;
}
async fn after(duration: Duration) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(duration, move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !f() {
        assert!(Instant::now() < deadline, "timeout {why}");
        turn().await;
    }
}
async fn settled(app: &AppWindow) {
    until("files settled", || {
        !app.get_files_loading() && !app.get_files_busy()
    })
    .await;
    assert!(
        app.get_files_error().is_empty(),
        "{}",
        app.get_files_error()
    );
}
async fn open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>().invoke_select_tab("files".into());
    settled(app).await;
    assert_eq!(app.get_files_server(), id);
}
async fn select(app: &AppWindow, name: &str) {
    after(Duration::from_millis(600)).await; // deliberate single selection, not double-open
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    click_element(app, label(app, &format!("Select {name}")));
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
async fn open_entry(app: &AppWindow, name: &str) {
    after(Duration::from_millis(600)).await;
    click_element(app, label(app, &format!("Select {name}")));
    key(app, Key::Return);
    until("document loaded", || {
        !app.get_editor_loading() && !app.get_image_loading()
    })
    .await;
}

#[derive(Default)]
struct Gate {
    entered: AtomicBool,
    released: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn wait(&self) {
        self.entered.store(true, Ordering::SeqCst);
        let mut released = self.released.lock().unwrap();
        while !*released {
            let (next, timeout) = self
                .wake
                .wait_timeout(released, Duration::from_secs(20))
                .unwrap();
            assert!(!timeout.timed_out(), "fixture barrier not released");
            released = next;
        }
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}

#[tokio::test]
async fn cancelled_mutation_keeps_reservation_and_old_root() {
    let fixture = tempfile::tempdir().unwrap();
    metadata(fixture.path(), "alpha");
    let settings = Settings {
        servers_dir: fixture.path().to_string_lossy().into_owned(),
        ..Settings::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let gate = Arc::new(Gate::default());
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let sender = Arc::new(Mutex::new(Some(entered_tx)));
    let controller = FilesController {
        thumbnails: None,
        _analysis: None,
        weak: Weak::default(),
        core: core.clone(),
        data: Arc::default(),
        deps: FilesDependencies {
            before_work: {
                let gate = gate.clone();
                Arc::new(move || {
                    if let Some(tx) = sender.lock().unwrap().take() {
                        tx.send(()).unwrap();
                    }
                    gate.wait();
                })
            },
            ..Default::default()
        },
    };
    let snapshot = Snapshot {
        directory_epoch: 0,
        generation: 0,
        request: 0,
        id: "alpha".into(),
        path: String::new(),
        root: fixture.path().join("alpha").canonicalize().unwrap(),
        settings: settings.clone(),
    };
    let task = tokio::spawn(async move {
        controller
            .mutate(&snapshot, |root| {
                files::create_entry(root, "admitted.txt", false)
            })
            .await
    });
    entered_rx.await.unwrap();
    task.abort();
    let _ = task.await;
    assert!(core.process.busy("alpha"));
    assert!(runtime::reserve(&core.process, &settings, "alpha", false)
        .await
        .is_err());
    let other = fixture.path().join("other-root");
    fs::create_dir(&other).unwrap();
    metadata(&other, "alpha");
    // Actual Settings Save uses this same reservation check, so it cannot
    // publish a new directory until non-cancellable blocking work finishes.
    assert!(!core.process.operations.lock().unwrap().is_empty());
    gate.release();
    tokio::task::spawn_blocking({
        let core = core.clone();
        move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while core.process.busy("alpha") {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
    })
    .await
    .unwrap();
    assert!(fixture.path().join("alpha/admitted.txt").exists());
    assert!(!other.join("alpha/admitted.txt").exists());
}
fn metadata(root: &std::path::Path, id: &str) {
    fs::create_dir_all(root.join(id).join("nested/empty")).unwrap();
    fs::write(root.join(id).join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"core":"vanilla","java":21,"mc_version":"fixture","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"2026-11-01T00:00:00Z","is_proxy":false,"schedule":[],"auto_backup_days":0})).unwrap()).unwrap();
    fs::write(root.join(id).join("a.txt"), format!("{id} original\n")).unwrap();
    fs::write(root.join(id).join("b.txt"), "beta text").unwrap();
    fs::write(root.join(id).join("binary.bin"), [0, 255]).unwrap();
    image::RgbaImage::from_pixel(2, 3, image::Rgba([10, 20, 30, 255]))
        .save(root.join(id).join("pic.png"))
        .unwrap();
}

pub(crate) async fn checks() {
    preview_tests::checks().await;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("servers");
    fs::create_dir(&root).unwrap();
    for id in ["alpha", "beta"] {
        metadata(&root, id);
    }
    let settings = Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Settings::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let (picker_tx, mut picker_rx) =
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<Option<Vec<String>>>>();
    let gates = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let opened = Arc::new(Mutex::new(Vec::new()));
    let deps = FilesDependencies {
        before_thumbnail: Arc::new(|| {}),
        pick_files: Arc::new(move || {
            let (tx, rx) = tokio::sync::oneshot::channel();
            picker_tx.send(tx).unwrap();
            Box::pin(async move { rx.await.ok().flatten() })
        }),
        open_path: {
            let opened = opened.clone();
            Arc::new(move |p| {
                opened.lock().unwrap().push(p);
                Ok(())
            })
        },
        before_work: {
            let gates = gates.clone();
            Arc::new(move || {
                let gate = gates.lock().unwrap().take();
                if let Some(gate) = gate {
                    gate.wait();
                }
            })
        },
    };
    let settings_deps = crate::settings_view::SettingsDependencies {
        path: fixture.path().join("settings.json"),
        autostart: Arc::new(DesktopAutostart {
            config_root: fixture.path().join("xdg"),
            executable: fixture.path().join("app"),
        }),
        discover: Arc::new(|| Box::pin(async { vec![] })),
        pick_folder: Arc::new(|_| Box::pin(async { None })),
    };
    let app = AppWindow::new().unwrap();
    let (_sink, bridge) = crate::bridge::connect_with_files_dependencies(
        &app,
        core.clone(),
        settings_deps,
        Default::default(),
        deps,
    );
    app.show().unwrap();
    app.window().set_size(slint::LogicalSize::new(1280., 1400.));
    until("fixture cards", || app.get_server_count() == 2).await;
    open(&app, "alpha").await;
    assert_eq!(app.get_files_count(), 6);
    assert_eq!(
        element(&app, "AppWindow::probe-files-count")
            .accessible_label()
            .as_deref(),
        Some("6")
    );
    click(&app, "FilesTab::sort");
    key(&app, Key::DownArrow);
    key(&app, Key::Escape);
    click(&app, "FilesTab::sort-direction");
    assert_eq!(app.get_files_sort_key(), "size");
    assert!(app.get_files_sort_desc());
    let first = app
        .global::<FilesModel>()
        .get_entries()
        .row_data(0)
        .unwrap();
    let (en, ru) = crate::file_presentation::modified_labels(&first.modified);
    assert_eq!(first.modified_text, en);
    assert_eq!(first.modified_text_ru, ru);
    assert!(
        !first.modified_text.contains('T'),
        "raw RFC3339 stays separate from human projection"
    );
    let displayed = ElementHandle::find_by_element_id(&app, "FileRow::modified")
        .next()
        .unwrap();
    let expected_en = displayed.accessible_label().unwrap();
    app.global::<crate::SettingsModel>().set_lang("ru".into());
    assert_ne!(
        displayed.accessible_label().unwrap(),
        expected_en,
        "same production rows update displayed locale without reload"
    );
    app.global::<crate::SettingsModel>().set_lang("en".into());
    assert_eq!(displayed.accessible_label().unwrap(), expected_en);
    assert!(
        app.global::<FilesModel>()
            .get_entries()
            .row_data(0)
            .unwrap()
            .is_dir
    );
    click(&app, "FilesTab::grid");
    assert_eq!(app.get_files_view(), "grid");
    click(&app, "FilesTab::list");
    assert_eq!(app.get_files_view(), "list");
    // Regression F1/F2: real production row clicks must keep the repeated
    // FocusScope/TouchArea instance alive across row-data notifications. Never
    // manually restore focus. Re-query before click #2 as the MCP repro did.
    for view in ["list", "grid"] {
        app.global::<FilesModel>().invoke_set_view(view.into());
        let model = app.global::<FilesModel>().get_entries();
        let old_row = label(&app, "Select a.txt");
        click_element(&app, old_row.clone());
        assert_eq!(app.get_files_selected(), 1, "{view}: click");
        assert_eq!(model, app.global::<FilesModel>().get_entries());
        assert_eq!(old_row.accessible_label().as_deref(), Some("Select a.txt"));
        key(&app, " ");
        assert_eq!(app.get_files_selected(), 0, "{view}: focused Space");
        key(&app, Key::Return);
        until("row Enter opens", || {
            app.get_editor_open() && !app.get_editor_loading()
        })
        .await;
        assert_eq!(app.global::<EditorModel>().get_name(), "a.txt");
        key(&app, Key::Escape);
        assert!(!app.get_editor_open());
        app.global::<FilesModel>().invoke_select_all();
        assert_eq!(model, app.global::<FilesModel>().get_entries());
        assert_eq!(old_row.accessible_label().as_deref(), Some("Select a.txt"));
        app.global::<FilesModel>().invoke_select_all();
        assert_eq!(model, app.global::<FilesModel>().get_entries());
        let folder = label(&app, "Select nested");
        // Event-loop-driven 100ms interval, no thread sleeps. Same-instance
        // state survives, including a fresh MCP-style lookup before click #2.
        click_element(&app, folder.clone());
        assert_eq!(folder.accessible_label().as_deref(), Some("Select nested"));
        after(Duration::from_millis(100)).await;
        click_element(&app, label(&app, "Select nested"));
        settled(&app).await;
        assert_eq!(app.get_files_path(), "nested", "{view}: doubleclick");
        click(&app, "FilesTab::root-path");
        settled(&app).await;
    }
    app.global::<FilesModel>().invoke_set_view("list".into());
    click(&app, "FilesTab::select-all");
    assert_eq!(app.get_files_selected(), app.get_files_count());
    click(&app, "FilesTab::select-all");
    assert_eq!(app.get_files_selected(), 0);
    // Actual row Ctrl-click additive and single-click deselection.
    select(&app, "a.txt").await;
    assert_eq!(app.get_files_selected(), 1);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    click_element(&app, label(&app, "Select b.txt"));
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    assert_eq!(
        app.get_files_selected(),
        2,
        "selected={:?}",
        FilesController::selected(&app)
    );
    // A separate single-click, not the doubleclick now correctly recognized
    // by the stable TouchArea. Wait on the event loop, never thread sleep.
    after(Duration::from_millis(600)).await;
    click_element(&app, label(&app, "Select b.txt"));
    assert_eq!(app.get_files_selected(), 1);
    assert_eq!(FilesController::selected(&app), vec!["a.txt"]);
    select(&app, "b.txt").await;
    assert_eq!(app.get_files_selected(), 2);
    click(&app, "FilesTab::copy");
    assert_eq!(app.get_files_clipboard_count(), 2);
    open_entry(&app, "nested").await;
    settled(&app).await;
    assert_eq!(app.get_files_path(), "nested");
    click_element(&app, label(&app, "nested"));
    settled(&app).await;
    assert_eq!(app.get_files_path(), "nested");
    click(&app, "FilesTab::paste");
    settled(&app).await;
    assert_eq!(
        fs::read(root.join("alpha/nested/a.txt")).unwrap(),
        b"alpha original\n"
    );
    assert_eq!(app.get_files_clipboard_count(), 2);
    click(&app, "FilesTab::paste");
    settled(&app).await;
    assert!(root.join("alpha/nested/a (1).txt").exists());
    select(&app, "b.txt").await;
    click(&app, "FilesTab::cut");
    click(&app, "FilesTab::root-path");
    settled(&app).await;
    click(&app, "FilesTab::paste");
    settled(&app).await;
    assert!(!root.join("alpha/nested/b.txt").exists());
    assert_eq!(app.get_files_clipboard_count(), 0);
    assert!(root.join("alpha/b (1).txt").exists());
    // Name validation, real Enter creates, Cancel is write-free.
    click(&app, "FilesTab::new-file");
    edit(&app, "FileOperationDialog::dialog-name", "../escape");
    key(&app, Key::Return);
    assert!(!app.global::<FilesModel>().get_dialog_error().is_empty());
    assert!(!fixture.path().join("escape").exists());
    edit(&app, "FileOperationDialog::dialog-name", "created.txt");
    key(&app, Key::Return);
    settled(&app).await;
    assert!(root.join("alpha/created.txt").is_file());
    click(&app, "FilesTab::new-folder");
    edit(&app, "FileOperationDialog::dialog-name", "created-folder");
    key(&app, Key::Return);
    settled(&app).await;
    assert!(root.join("alpha/created-folder").is_dir());
    open_entry(&app, "created-folder").await;
    settled(&app).await;
    assert_eq!(app.get_files_count(), 0);
    click(&app, "FilesTab::up");
    settled(&app).await;
    assert_eq!(app.get_files_path(), "");
    select(&app, "created.txt").await;
    click(&app, "FilesTab::rename");
    edit(&app, "FileOperationDialog::dialog-name", "renamed.txt");
    click(&app, "FileOperationDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/created.txt").exists());
    assert!(root.join("alpha/renamed.txt").exists());
    select(&app, "renamed.txt").await;
    click(&app, "FilesTab::delete");
    click(&app, "FileOperationDialog::cancel");
    assert!(root.join("alpha/renamed.txt").exists());
    click(&app, "FilesTab::delete"); // UI callback with changed model cannot change fixed deletion snapshot.
    app.global::<FilesModel>()
        .invoke_select("a.txt".into(), false);
    assert_eq!(app.get_files_selected(), 1);
    click(&app, "FileOperationDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/renamed.txt").exists());
    assert!(root.join("alpha/a.txt").exists());
    // Binary is visible error, not an editable document; images use decoded RGBA.
    open_entry(&app, "binary.bin").await;
    assert!(!app.get_editor_error().is_empty());
    assert!(!app.global::<EditorModel>().get_ready());
    assert!(
        ElementHandle::find_by_element_id(&app, "EditorDialog::content")
            .next()
            .is_none()
    );
    key(&app, Key::Escape);
    assert!(!app.get_editor_open());
    open_entry(&app, "pic.png").await;
    assert_eq!(app.get_image_size(), "2 × 3");
    assert!(app.get_image_error().is_empty());
    click(&app, "ImageViewerDialog::close-image");
    open_entry(&app, "a.txt").await;
    edit(&app, "EditorDialog::content", "edited text\nsecond");
    assert!(app.get_editor_dirty());
    turn().await;
    until("edited line analysis", || {
        !app.global::<EditorModel>().get_analysis_pending()
    })
    .await;
    assert!(app.global::<EditorModel>().get_changed_count() > 0);
    control(&app, "s");
    until("editor saved", || !app.get_editor_saving()).await;
    assert!(!app.get_editor_dirty());
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"edited text\nsecond"
    );
    turn().await;
    until("saved baseline analysis", || {
        !app.global::<EditorModel>().get_analysis_pending()
    })
    .await;
    assert_eq!(app.global::<EditorModel>().get_changed_count(), 0);
    control(&app, "z");
    turn().await;
    until("native undo diff", || {
        !app.global::<EditorModel>().get_analysis_pending()
    })
    .await;
    assert!(app.get_editor_dirty());
    assert_ne!(
        app.global::<EditorModel>().get_content(),
        "edited text\nsecond"
    );
    assert!(app.global::<EditorModel>().get_changed_count() > 0);
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"edited text\nsecond"
    );
    control(&app, "y");
    turn().await;
    until("native redo saved diff", || {
        !app.global::<EditorModel>().get_analysis_pending()
    })
    .await;
    assert!(!app.get_editor_dirty());
    assert_eq!(app.global::<EditorModel>().get_changed_count(), 0);
    app.global::<EditorModel>().invoke_request_close();
    app.global::<FilesModel>().invoke_open_entry("a.txt".into());
    until("same document reload", || {
        app.global::<EditorModel>().get_ready() && !app.get_editor_loading()
    })
    .await;
    click(&app, "EditorDialog::content");
    control(&app, "z");
    assert_eq!(
        app.global::<EditorModel>().get_content(),
        "edited text\nsecond",
        "native history cannot carry through immediate close/reload of identical text"
    );
    edit(&app, "EditorDialog::content", "unsaved");
    key(&app, Key::Escape);
    assert!(app.get_editor_discard_open());
    app.global::<EditorModel>().invoke_save();
    control(&app, "s");
    assert!(!app.get_editor_saving());
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"edited text\nsecond",
        "discard blocks direct controller Save and shortcut"
    );
    click(&app, "EditorDialog::cancel-discard");
    assert!(app.get_editor_open() && app.get_editor_dirty());
    assert_eq!(app.global::<EditorModel>().get_content(), "unsaved");
    app.global::<FilesModel>().invoke_navigate("nested".into());
    assert!(app.get_editor_discard_open());
    assert_eq!(app.get_files_path(), "");
    key(&app, Key::Escape);
    assert!(app.get_editor_open() && !app.get_editor_discard_open());
    assert_eq!(app.global::<EditorModel>().get_content(), "unsaved");
    app.global::<ServerView>().invoke_back();
    assert!(app.get_editor_discard_open());
    assert_eq!(app.get_current_screen(), "server");
    click(&app, "EditorDialog::confirm-discard");
    assert_eq!(app.get_current_screen(), "servers");
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"edited text\nsecond"
    );
    open(&app, "alpha").await;
    // Save conflict preserves newer disk bytes, content and dialog.
    open_entry(&app, "a.txt").await;
    edit(&app, "EditorDialog::content", "my changes");
    let conflict_baseline = app.global::<EditorModel>().get_saved_content();
    fs::write(root.join("alpha/a.txt"), "external change").unwrap();
    click(&app, "EditorDialog::save");
    until("conflict", || !app.get_editor_saving()).await;
    assert!(app.get_editor_error().contains("changed on disk"));
    assert_eq!(
        app.global::<EditorModel>().get_saved_content(),
        conflict_baseline
    );
    assert_eq!(app.global::<EditorModel>().get_content(), "my changes");
    assert_eq!(
        fs::read(root.join("alpha/a.txt")).unwrap(),
        b"external change"
    );
    click(&app, "EditorDialog::close");
    click(&app, "EditorDialog::confirm-discard");
    // Late save: immutable target, reservation survives Back and new server open.
    open_entry(&app, "b.txt").await;
    edit(&app, "EditorDialog::content", "old snapshot saved");
    let gate = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(gate.clone());
    click(&app, "EditorDialog::save");
    until("save admitted", || gate.entered.load(Ordering::SeqCst)).await;
    assert!(core.process.busy("alpha"));
    control(&app, "z");
    assert_eq!(
        app.global::<EditorModel>().get_content(),
        "old snapshot saved",
        "history is disabled while save is pending, typing still works"
    );
    edit(&app, "EditorDialog::content", "newer edits survive");
    gate.release();
    until("late save complete", || !app.get_editor_saving()).await;
    assert!(app.get_editor_dirty());
    turn().await;
    until("late save rebased line diff", || {
        !app.global::<EditorModel>().get_analysis_pending()
    })
    .await;
    assert_eq!(
        app.global::<EditorModel>().get_saved_content(),
        "old snapshot saved"
    );
    assert_eq!(
        app.global::<EditorModel>().get_changed_count(),
        1,
        "newer current revision compared against successful saved revision"
    );
    assert_eq!(
        app.global::<EditorModel>().get_content(),
        "newer edits survive"
    );
    assert_eq!(
        fs::read(root.join("alpha/b.txt")).unwrap(),
        b"old snapshot saved"
    );
    let gate = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(gate.clone());
    click(&app, "EditorDialog::save");
    until("second save admitted", || {
        gate.entered.load(Ordering::SeqCst)
    })
    .await;
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    assert!(app.get_editor_discard_open());
    click(&app, "EditorDialog::confirm-discard");
    app.global::<ServerView>().invoke_select_tab("files".into());
    settled(&app).await;
    open_entry(&app, "b.txt").await;
    assert_eq!(app.global::<EditorModel>().get_content(), "beta text");
    gate.release();
    until("reservation released", || !core.process.busy("alpha")).await;
    turn().await;
    assert_eq!(app.get_editor_name(), "b.txt");
    assert_eq!(app.global::<EditorModel>().get_content(), "beta text");
    assert!(!app.get_editor_dirty());
    click(&app, "EditorDialog::close");
    // Native multi-picker: exact production admission path, fixed destination.
    let source = fixture.path().join("uploaded.txt");
    fs::write(&source, "uploaded fixture").unwrap();
    click(&app, "FilesTab::upload");
    let reply = picker_rx.recv().await.unwrap();
    assert!(app.get_files_picking());
    assert_eq!(
        element(&app, "FilesTab::new-file").accessible_enabled(),
        Some(false)
    );
    reply
        .send(Some(vec![source.to_string_lossy().into_owned()]))
        .unwrap();
    until("picker done", || !app.get_files_picking()).await;
    settled(&app).await;
    assert_eq!(
        fs::read(root.join("beta/uploaded.txt")).unwrap(),
        b"uploaded fixture"
    );
    click(&app, "FilesTab::upload");
    let reply = picker_rx.recv().await.unwrap();
    app.global::<ServerView>().invoke_back();
    open(&app, "alpha").await;
    reply
        .send(Some(vec![source.to_string_lossy().into_owned()]))
        .unwrap();
    turn().await;
    assert!(!root.join("alpha/uploaded.txt").exists());
    // Exact same native DroppedFile handler: batch multi events, wrong tab and
    // late next-turn drop cancellation. No OS/portal success is claimed here.
    let native = crate::native_events::Router::new(
        bridge.files_view().clone(),
        bridge.details_view().clone(),
        bridge.mods_view().clone(),
    );
    let drop_event = slint::winit_030::winit::event::WindowEvent::DroppedFile(source.clone());
    app.global::<ServerView>()
        .invoke_select_tab("console".into());
    native.event(&app, &drop_event);
    turn().await;
    assert!(!root.join("alpha/uploaded.txt").exists());
    app.global::<ServerView>().invoke_select_tab("files".into());
    native.event(&app, &drop_event);
    native.event(&app, &drop_event);
    turn().await;
    settled(&app).await;
    assert!(root.join("alpha/uploaded.txt").exists());
    assert!(root.join("alpha/uploaded (1).txt").exists());
    native.event(&app, &drop_event);
    app.global::<ServerView>().invoke_back();
    turn().await;
    assert!(!root.join("alpha/uploaded (2).txt").exists());
    open(&app, "alpha").await;
    // ZIP all-selected/folder sources, no writes until confirmed; unzip uses
    // explicit no-overwrite conflict policy from the production service.
    select(&app, "nested").await;
    click(&app, "FilesTab::zip");
    edit(&app, "FileOperationDialog::dialog-name", "fixture");
    click(&app, "FileOperationDialog::confirm");
    settled(&app).await;
    assert!(root.join("alpha/fixture.zip").exists());
    select(&app, "fixture.zip").await;
    click(&app, "FilesTab::copy");
    open_entry(&app, "nested").await;
    settled(&app).await;
    click(&app, "FilesTab::paste");
    settled(&app).await;
    select(&app, "fixture.zip").await;
    click(&app, "FilesTab::unzip");
    settled(&app).await;
    assert!(root.join("alpha/nested/nested/empty").is_dir());
    click(&app, "FilesTab::open-folder");
    until("opener seam", || !opened.lock().unwrap().is_empty()).await;
    assert_eq!(opened.lock().unwrap()[0], root.join("alpha/nested"));
    // Stale A→B→A read cannot replace a newer document even with identical IDs.
    click(&app, "FilesTab::root-path");
    settled(&app).await;
    let gate = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(gate.clone());
    click_element(&app, label(&app, "Select a.txt"));
    key(&app, Key::Return);
    until("read pending", || gate.entered.load(Ordering::SeqCst)).await;
    open(&app, "beta").await;
    open(&app, "alpha").await;
    open_entry(&app, "b.txt").await;
    let expected = app.global::<EditorModel>().get_content();
    gate.release();
    turn().await;
    assert_eq!(app.get_editor_name(), "b.txt");
    assert_eq!(app.global::<EditorModel>().get_content(), expected);
    click(&app, "EditorDialog::close");
    // Actual Settings transaction A→B→A changes the directory identity epoch,
    // even though the final string/path is identical to the picker snapshot.
    let epoch_source = fixture.path().join("epoch-only.txt");
    fs::write(&epoch_source, "epoch fixture").unwrap();
    let epoch_root = fixture.path().join("epoch-servers");
    fs::create_dir(&epoch_root).unwrap();
    metadata(&epoch_root, "alpha");
    click(&app, "FilesTab::upload");
    let reply = picker_rx.recv().await.unwrap();
    let startup = Arc::new(DesktopAutostart {
        config_root: fixture.path().join("epoch-xdg"),
        executable: fixture.path().join("app"),
    });
    let mut next = settings.clone();
    next.servers_dir = epoch_root.to_string_lossy().into_owned();
    crate::app_core::save_settings(
        &core,
        fixture.path().join("epoch-settings.json"),
        startup.clone(),
        next,
        None,
        false,
    )
    .await
    .unwrap();
    crate::app_core::save_settings(
        &core,
        fixture.path().join("epoch-settings.json"),
        startup,
        settings.clone(),
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(core.directory_epoch.load(Ordering::Acquire), 2);
    reply
        .send(Some(vec![epoch_source.to_string_lossy().into_owned()]))
        .unwrap();
    until("epoch picker invalidated", || !app.get_files_picking()).await;
    assert!(!app.get_files_ready());
    assert!(!root.join("alpha/epoch-only.txt").exists());
    assert!(!epoch_root.join("alpha/epoch-only.txt").exists());
    app.global::<ServerView>().invoke_select_tab("files".into());
    settled(&app).await;
    // A changed configured root invalidates clipboard and cannot redirect a
    // pending picker/write to an identically-named server in the new root.
    select(&app, "a.txt").await;
    click(&app, "FilesTab::copy");
    click(&app, "FilesTab::upload");
    let reply = picker_rx.recv().await.unwrap();
    let newroot = fixture.path().join("new-servers");
    fs::create_dir(&newroot).unwrap();
    metadata(&newroot, "alpha");
    core.settings.lock().await.servers_dir = newroot.to_string_lossy().into_owned();
    reply
        .send(Some(vec![source.to_string_lossy().into_owned()]))
        .unwrap();
    until("directory invalidation", || !app.get_files_picking()).await;
    assert_eq!(app.get_files_clipboard_count(), 0);
    assert!(!newroot.join("alpha/uploaded.txt").exists());
    assert!(!app.global::<FilesModel>().get_ready());
    app.hide().unwrap();
    assert!(core.process.running.lock().await.is_empty());
}
