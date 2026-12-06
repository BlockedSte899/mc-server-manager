//! Real production callbacks, pointer/key dispatch, fixture-only filesystem and
//! network/picker seams. Shares server_view's single testing-backend event loop.
use super::*;
use crate::{
    services::server::process,
    services::{autostart::DesktopAutostart, events::StderrSink},
    EditorModel, FilesModel, ServersModel,
};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::{
    fs,
    io::Write,
    sync::{atomic::AtomicUsize, Condvar},
    time::Instant,
};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn label(app: &AppWindow, text: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, text)
        .next()
        .unwrap_or_else(|| panic!("missing label {text}"))
}
fn click_element(app: &AppWindow, e: ElementHandle) {
    let p = e.absolute_position();
    let size = e.size();
    let position = slint::LogicalPosition::new(p.x + size.width / 2., p.y + size.height / 2.);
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
fn edit(app: &AppWindow, id: &str, text: &str) {
    click(app, id);
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(app, "a");
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    key(app, Key::Backspace);
    key(app, text);
}
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timeout: {why}");
        turn().await;
    }
}
async fn settled(app: &AppWindow) {
    until("worlds settled", || {
        !app.get_worlds_loading()
            && !app.global::<WorldsModel>().get_refreshing()
            && !app.global::<WorldsModel>().get_packs_refreshing()
            && !app.get_worlds_busy()
            && !app.get_worlds_settings_loading()
            && !app.get_worlds_installing()
    })
    .await;
    assert!(
        app.get_worlds_error().is_empty(),
        "{}",
        app.get_worlds_error()
    );
}
async fn open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    settled(app).await;
    assert!(app.get_worlds_ready());
}
fn metadata(root: &Path, id: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"core":"vanilla","java":21,"mc_version":"1.20.4","jar":"never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"auto_backup_days":0,"auto_backup_keep":0,"auto_start_on_boot":false,"auto_restart_on_crash":false,"schedule":[],"future":{"preserve":true}})).unwrap()).unwrap();
    for (world, seed) in [("world", i64::MIN + 1), ("second", i64::MAX)] {
        fs::create_dir_all(dir.join(world).join("region")).unwrap();
        fs::write(
            dir.join(world).join("level.dat"),
            world_config::tests::minimal(seed),
        )
        .unwrap();
        fs::write(dir.join(world).join("region/a.mca"), world).unwrap();
    }
    fs::write(dir.join("a.txt"), "original").unwrap();
}
fn pack_zip(path: &Path) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
    z.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
        .unwrap();
    z.write_all(b"{\"pack\":{\"pack_format\":15,\"description\":\"fixture\"}}")
        .unwrap();
    z.finish().unwrap();
}
type FetchRequest = (
    String,
    tokio::sync::oneshot::Sender<Result<tempfile::NamedTempFile, String>>,
);
fn fixture_fetch(tx: tokio::sync::mpsc::UnboundedSender<FetchRequest>) -> Fetch {
    Arc::new(move |url, _| {
        let (reply, rx) = tokio::sync::oneshot::channel();
        tx.send((url, reply)).unwrap();
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
    })
}
#[derive(Default)]
struct Gate {
    entered: AtomicBool,
    released: Mutex<bool>,
    wake: Condvar,
}
impl Gate {
    fn wait(&self) {
        self.entered.store(true, Ordering::Release);
        let mut v = self.released.lock().unwrap();
        while !*v {
            let (next, timeout) = self.wake.wait_timeout(v, Duration::from_secs(30)).unwrap();
            assert!(!timeout.timed_out());
            v = next;
        }
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}
#[tokio::test]
async fn cancellation_keeps_world_admission_inside_blocking_work() {
    let t = tempfile::tempdir().unwrap();
    metadata(t.path(), "alpha");
    let settings = Settings {
        servers_dir: t.path().to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let gate = Arc::new(Gate::default());
    let c = WorldsController {
        weak: Weak::default(),
        core: core.clone(),
        deps: WorldsDependencies {
            before_work: {
                let gate = gate.clone();
                Arc::new(move || gate.wait())
            },
            ..Default::default()
        },
        data: Arc::default(),
    };
    let s = Scope {
        generation: 0,
        world_epoch: 0,
        epoch: 0,
        id: "alpha".into(),
        root: settings.server_folder("alpha"),
        settings: settings.clone(),
        world: "world".into(),
        mc: "1.20.4".into(),
        cancel: Arc::default(),
        catalog_ticket: None,
    };
    let job = tokio::spawn(async move {
        c.mutate(&s, true, |root| worlds::backup(root, "world"))
            .await
    });
    while !gate.entered.load(Ordering::Acquire) {
        tokio::task::yield_now().await;
    }
    assert!(core.process.busy("alpha"));
    assert!(crate::services::server::runtime::apply(
        &core.process,
        &settings,
        "alpha",
        "1.21.1".into(),
        None,
        Arc::new(StderrSink),
        Arc::new(crate::services::server::runtime::NativeVersionBackend)
    )
    .await
    .unwrap_err()
    .contains("being changed"));
    assert!(
        worlds::run(&core.process, &settings, "alpha", true, |root| {
            worlds::delete(root, "world")
        })
        .await
        .is_err()
    );
    assert!(
        crate::services::server::runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .is_err()
    );
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert!(process::start(
        Arc::new(StderrSink),
        core.ui_visible.clone(),
        &core.process,
        core.system.clone(),
        &settings,
        &meta,
        core.players.clone()
    )
    .await
    .unwrap_err()
    .contains("being changed"));
    let mut meta = meta;
    meta.auto_backup_days = 1;
    meta.auto_backup_keep = 1;
    manager::save_meta(&settings.server_folder("alpha"), &meta).unwrap();
    worlds::save_auto(
        &settings.server_folder("alpha"),
        1,
        1,
        worlds::BackupScope::Selected(BTreeSet::from(["second".into()])),
    )
    .unwrap();
    crate::app_core::auto_backup_tick(core.clone(), Arc::new(StderrSink))
        .await
        .unwrap();
    assert!(worlds::list_backups(&settings.server_folder("alpha")).is_empty());
    job.abort();
    let _ = job.await;
    assert!(core.process.busy("alpha"));
    gate.release();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while core.process.busy("alpha") {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::task::yield_now().await;
    }
    assert_eq!(
        worlds::list_backups(&settings.server_folder("alpha")).len(),
        1
    );
    // Running check is service-side too, independent of presentation state.
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "read x"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    core.process.running.lock().await.insert(
        "alpha".into(),
        process::RunningServer {
            pid: child.id().unwrap(),
            child: Arc::new(tokio::sync::Mutex::new(child)),
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            stop_requested: Default::default(),
            console: Arc::new(Mutex::new(crate::services::utils::RingBuffer::new(2))),
            started_at: Instant::now(),
        },
    );
    crate::app_core::auto_backup_tick(core.clone(), Arc::new(StderrSink))
        .await
        .unwrap();
    assert_eq!(
        worlds::list_backups(&settings.server_folder("alpha")).len(),
        1
    );
    assert!(
        worlds::run(&core.process, &settings, "alpha", true, |root| {
            worlds::delete(root, "world")
        })
        .await
        .is_err()
    );
    let running = core.process.running.lock().await.remove("alpha").unwrap();
    running.child.lock().await.kill().await.unwrap();
    running.child.lock().await.wait().await.unwrap();
}
#[cfg(unix)]
async fn stopped_only_settings(
    app: &AppWindow,
    core: &CoreState,
    settings: &Settings,
    alpha: &Path,
) {
    use std::os::unix::fs::PermissionsExt;
    let m = app.global::<WorldsModel>();
    let view = app.global::<ServerView>();
    let old_world = fs::read(alpha.join("world/level.dat")).unwrap();
    let other = fs::read(alpha.join("second/level.dat")).unwrap();
    let mut meta = manager::find_server(settings, "alpha").unwrap();
    let wrapper = alpha.join("java-fixture");
    meta.java_path = Some(wrapper.to_string_lossy().into_owned());
    manager::save_meta(alpha, &meta).unwrap();
    m.invoke_edit_difficulty("easy".into());
    m.invoke_edit_rule(2, "7".into());
    let hardcore = m.get_hardcore();
    assert!(m.get_settings_dirty());

    for instance in 0..2 {
        // Explicit Java wrapper redirects away from the configured world and
        // records every byte of stdin. No Java/Minecraft process is launched.
        let log = format!("stdin-{instance}");
        fs::write(
            &wrapper,
            format!("#!/bin/sh\ncd second || exit 1\ncat > ../{log}\n"),
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = process::java_command(&wrapper, &meta, alpha)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        core.process.running.lock().await.insert(
            "alpha".into(),
            process::RunningServer {
                pid: child.id().unwrap(),
                child: Arc::new(tokio::sync::Mutex::new(child)),
                stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
                stop_requested: Default::default(),
                console: Arc::new(Mutex::new(crate::services::utils::RingBuffer::new(4))),
                started_at: Instant::now(),
            },
        );
        if instance == 0 {
            // Stale stopped UI must still lose to actual process reservation.
            view.set_status("stopped".into());
            m.invoke_save_settings();
            assert!(m.get_settings_saving());
            until("running reservation denies stopped settings write", || {
                !m.get_settings_saving()
            })
            .await;
            assert!(m.get_settings_feedback().contains("Stop"));
        } else {
            // Same configured text path, replaced directory identity, same draft.
            fs::rename(alpha.join("world"), alpha.join("old-world")).unwrap();
            fs::create_dir(alpha.join("world")).unwrap();
            fs::write(alpha.join("world/level.dat"), &other).unwrap();
        }
        let before = fs::read(alpha.join("world/level.dat")).unwrap();
        for state in ["starting", "running", "stopping"] {
            view.set_status(state.into());
            m.invoke_edit_difficulty("peaceful".into());
            m.invoke_edit_rule(2, "8".into());
            m.invoke_edit_flag("hardcore".into(), !hardcore);
            m.invoke_save_settings();
            assert!(!m.get_settings_saving() && !m.get_busy());
            assert!(m.get_settings_feedback().contains("Stop"));
            assert_eq!(m.get_difficulty(), "easy");
            assert_eq!(m.get_gamerules().row_data(2).unwrap().value, "7");
            assert!(m.get_settings_dirty() && !m.get_hardcore_dirty());
            assert_eq!(m.get_hardcore(), hardcore);
        }
        if instance == 1 {
            process::send_input(&core.process, "alpha", "/say manual fixture")
                .await
                .unwrap();
        }
        let child = core.process.running.lock().await.remove("alpha").unwrap();
        drop(child.stdin.lock().await.take()); // drain to EOF before judging zero stdin
        assert!(
            tokio::time::timeout(Duration::from_secs(3), child.child.lock().await.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
        assert_eq!(
            fs::read_to_string(alpha.join(log)).unwrap(),
            if instance == 0 {
                ""
            } else {
                "say manual fixture\n"
            }
        );
        assert_eq!(fs::read(alpha.join("world/level.dat")).unwrap(), before);
        assert_eq!(fs::read(alpha.join("second/level.dat")).unwrap(), other);
    }
    fs::remove_dir_all(alpha.join("world")).unwrap();
    fs::rename(alpha.join("old-world"), alpha.join("world")).unwrap();
    assert_eq!(fs::read(alpha.join("world/level.dat")).unwrap(), old_world);
    view.set_status("running".into());
    m.invoke_discard_settings();
    settled(app).await;
    assert!(!m.get_settings_dirty());
    view.set_status("stopped".into());
    meta.java_path = None;
    manager::save_meta(alpha, &meta).unwrap();
}

fn fixture_world(root: &Path, name: &str, seed: i64) -> Vec<u8> {
    let bytes = world_config::tests::minimal(seed);
    fs::create_dir_all(root.join(name)).unwrap();
    fs::write(root.join(name).join("level.dat"), &bytes).unwrap();
    bytes
}

async fn refresh_fixture_worlds(app: &AppWindow) {
    app.global::<WorldsModel>().invoke_refresh();
    settled(app).await;
}

async fn settings_restore_read_orders(
    app: &AppWindow,
    alpha: &Path,
    snapshot_gate: &Mutex<Option<Arc<Gate>>>,
    completed: &AtomicUsize,
) {
    let m = app.global::<WorldsModel>();
    let view = app.global::<ServerView>();
    let target = "read-order";
    let restored = fixture_world(alpha, target, 710);
    let archive = worlds::backup(alpha, target).unwrap();
    refresh_fixture_worlds(app).await;
    for old_first in [true, false] {
        let old = Arc::new(Gate::default());
        let new = Arc::new(Gate::default());
        let start = completed.load(Ordering::Relaxed);
        fixture_world(alpha, target, 660);
        *snapshot_gate.lock().unwrap() = Some(old.clone());
        m.invoke_select_world(target.into());
        until("old read captured actual NBT", || {
            old.entered.load(Ordering::Acquire)
        })
        .await;
        assert!(m.get_settings_loading() && !m.get_settings_ready());
        view.invoke_select_tab("backups".into());
        until("backup scheduler ready", || m.get_auto_ready()).await;
        m.set_restore_target(target.into());
        m.invoke_restore_backup(archive.as_str().into());
        until("same-world Restore warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "restore");
        *snapshot_gate.lock().unwrap() = Some(new.clone());
        m.invoke_confirm();
        until("new read captured restored NBT", || {
            new.entered.load(Ordering::Acquire)
        })
        .await;
        assert_eq!(
            fs::read(alpha.join(target).join("level.dat")).unwrap(),
            restored
        );
        view.invoke_select_tab("worlds".into());
        if old_first {
            old.release();
            until("old result delivered before fresh read", || {
                completed.load(Ordering::Relaxed) == start + 1
            })
            .await;
            assert!(m.get_settings_loading() && !m.get_settings_ready());
            assert_eq!(m.get_seed(), "unknown");
        }
        new.release();
        settled(app).await;
        assert_eq!(m.get_seed(), "710");
        m.invoke_edit_rule(2, "13".into());
        let draft = m.get_gamerules();
        if !old_first {
            old.release();
            until(
                "old result delivered after newer snapshot and draft",
                || completed.load(Ordering::Relaxed) == start + 2,
            )
            .await;
        }
        assert_eq!(m.get_seed(), "710");
        assert!(m.get_settings_dirty() && !m.get_settings_loading());
        assert!(std::ptr::eq(draft.as_any(), m.get_gamerules().as_any()));
        assert_eq!(m.get_gamerules().row_data(2).unwrap().value, "13");
        m.invoke_save_settings();
        settled(app).await;
        assert!(
            !m.get_settings_dirty(),
            "new baseline should permit real Save: {}",
            m.get_settings_feedback()
        );
        assert_eq!(
            world_config::snapshot(alpha, target)
                .unwrap()
                .settings
                .gamerules[2]
                .value,
            "13"
        );
        m.invoke_select_world(target.into());
        assert!(m.get_selected_world().is_empty());
    }
    worlds::delete(alpha, target).unwrap();
    refresh_fixture_worlds(app).await;
}

async fn archive_draft_guard(app: &AppWindow, alpha: &Path) {
    let m = app.global::<WorldsModel>();
    let view = app.global::<ServerView>();
    let parent = "draft-parent";
    let unrelated = "draft-parent-other";
    let archived = fixture_world(alpha, parent, 170);
    let changed = fixture_world(alpha, unrelated, 172);
    // Archive with no separated dimensions still removes applicable siblings.
    let archive = worlds::backup(alpha, parent).unwrap();
    for dimension in ["draft-parent_nether", "draft-parent_the_end"] {
        let draft_bytes = fixture_world(alpha, dimension, 171);
        refresh_fixture_worlds(app).await;
        m.invoke_select_world(dimension.into());
        settled(app).await;
        m.invoke_edit_rule(2, "11".into());
        assert!(m.get_settings_dirty());
        for target in [dimension, parent] {
            m.invoke_delete_world(target.into());
            until("exact Delete draft check", || !m.get_busy()).await;
            assert!(m.get_confirm_kind().is_empty());
        }
        view.invoke_select_tab("backups".into());
        until("backups while dimension dirty", || m.get_auto_ready()).await;
        for target in [dimension, parent] {
            m.set_restore_target(target.into());
            m.invoke_restore_backup(archive.as_str().into());
            until("exact Restore draft check", || !m.get_busy()).await;
            assert!(m.get_confirm_kind().is_empty());
        }
        assert_eq!(
            fs::read(alpha.join(dimension).join("level.dat")).unwrap(),
            draft_bytes
        );

        // Do not use string-prefix rules: this related-looking target is outside
        // the service's exact write set. Preserve the real selected draft.
        m.set_restore_target(unrelated.into());
        m.invoke_restore_backup(archive.as_str().into());
        until("unrelated restore warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "restore");
        m.set_restore_target(parent.into());
        m.invoke_confirm();
        settled(app).await;
        assert_eq!(
            fs::read(alpha.join(unrelated).join("level.dat")).unwrap(),
            archived
        );
        view.invoke_select_tab("worlds".into());
        m.invoke_delete_world(unrelated.into());
        until("unrelated delete warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "delete-world");
        m.invoke_confirm();
        settled(app).await;
        assert!(!alpha.join(unrelated).exists());
        assert_eq!(m.get_selected_world(), dimension);
        assert!(m.get_settings_dirty());
        assert_eq!(m.get_gamerules().row_data(2).unwrap().value, "11");
        assert_eq!(
            fs::read(alpha.join(dimension).join("level.dat")).unwrap(),
            draft_bytes
        );
        m.invoke_discard_settings();
        settled(app).await;

        // Normal edits are blocked by the modal. Inject the dirty predicate
        // after the warning to exercise Confirm's independent admission check.
        m.invoke_delete_world(parent.into());
        until("affected Delete warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "delete-world");
        m.set_settings_dirty(true);
        m.invoke_confirm();
        until("affected Delete Confirm check", || !m.get_busy()).await;
        assert!(m.get_confirm_error().contains("discard"));
        m.invoke_cancel();
        m.invoke_discard_settings();
        settled(app).await;
        view.invoke_select_tab("backups".into());
        m.set_restore_target(parent.into());
        m.invoke_restore_backup(archive.as_str().into());
        until("affected Restore warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "restore");
        fs::write(alpha.join(dimension).join("level.dat"), &changed).unwrap();
        m.set_restore_target(unrelated.into());
        m.set_settings_dirty(true);
        m.invoke_confirm();
        until("affected Restore Confirm check", || !m.get_busy()).await;
        assert!(m.get_confirm_error().contains("discard"));
        assert_eq!(
            fs::read(alpha.join(dimension).join("level.dat")).unwrap(),
            changed
        );
        m.invoke_cancel();
        view.invoke_select_tab("worlds".into());
        m.invoke_discard_settings();
        settled(app).await;

        if dimension.ends_with("_nether") {
            view.invoke_select_tab("backups".into());
            m.set_restore_target(parent.into());
            m.invoke_restore_backup(archive.as_str().into());
            until("clean affected Restore warning", || !m.get_busy()).await;
            m.invoke_confirm();
            settled(app).await;
            view.invoke_select_tab("worlds".into());
            // Polling can clear the now-missing selected dimension. Either
            // way it cannot keep the old snapshot as an editable draft.
            assert!(!m.get_settings_dirty());
        } else {
            m.invoke_delete_world(parent.into());
            until("clean affected Delete warning", || !m.get_busy()).await;
            m.invoke_confirm();
            settled(app).await;
            assert!(!alpha.join(parent).exists());
            assert!(m.get_selected_world().is_empty());
        }
        assert!(!alpha.join(dimension).exists());
        fixture_world(alpha, unrelated, 172);
    }
    worlds::delete(alpha, unrelated).unwrap();
    refresh_fixture_worlds(app).await;
    m.invoke_select_world("world".into());
    settled(app).await;
}

async fn archive_resolved_draft_guard(
    app: &AppWindow,
    alpha: &Path,
    core: &CoreState,
    gates: &Mutex<Option<Arc<Gate>>>,
    probe: &AtomicUsize,
    snapshot_gate: &Mutex<Option<Arc<Gate>>>,
    reads_completed: &AtomicUsize,
) {
    let m = app.global::<WorldsModel>();
    let view = app.global::<ServerView>();
    let target = "path-guard";
    let original = fixture_world(alpha, target, 100);
    let archive = worlds::backup(alpha, target).unwrap();
    let sibling = fixture_world(alpha, "path-guard_nether", 200);
    // The fixture supplies the identity of the actual sibling for a second
    // spelling. Both spellings are distinct on Linux; preserve test ordering
    // on other hosts where those spellings may already alias for real.
    let selected = if alpha.join("path-guard_NETHER").exists() {
        "path-guard_ALIAS"
    } else {
        "path-guard_NETHER"
    };
    let selected_bytes = fixture_world(alpha, selected, 300);
    refresh_fixture_worlds(app).await;
    m.invoke_select_world(selected.into());
    settled(app).await;
    m.invoke_edit_rule(2, "17".into());
    assert!(m.get_settings_dirty());
    let draft = m.get_gamerules();
    let assert_untouched = || {
        assert_eq!(m.get_selected_world(), selected);
        assert!(m.get_settings_dirty() && m.get_settings_ready());
        assert!(std::ptr::eq(draft.as_any(), m.get_gamerules().as_any()));
        assert_eq!(draft.row_data(2).unwrap().value, "17");
        assert_eq!(
            fs::read(alpha.join(target).join("level.dat")).unwrap(),
            original
        );
        assert_eq!(
            fs::read(alpha.join("path-guard_nether/level.dat")).unwrap(),
            sibling
        );
        assert_eq!(
            fs::read(alpha.join(selected).join("level.dat")).unwrap(),
            selected_bytes
        );
        assert!(alpha.join("backups").join(&archive).is_file());
    };

    // Pending comparison is cancellable before any modal can be opened.
    let request = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(request.clone());
    m.invoke_delete_world(target.into());
    until("pending Delete request", || {
        request.entered.load(Ordering::Acquire)
    })
    .await;
    m.invoke_cancel_work();
    request.release();
    until("Delete request cancelled", || !m.get_busy()).await;
    assert!(m.get_confirm_kind().is_empty());
    assert_untouched();

    // Dirty alias is rejected before either warning even though the archive
    // contains only the main world and the sibling is not the selected label.
    probe.store(1, Ordering::Release);
    m.invoke_delete_world(target.into());
    until("alias Delete request checked", || !m.get_busy()).await;
    assert!(m.get_confirm_kind().is_empty());
    view.invoke_select_tab("backups".into());
    until("path guard backups ready", || m.get_auto_ready()).await;
    m.set_restore_target(target.into());
    m.invoke_restore_backup(archive.as_str().into());
    until("alias Restore request checked", || !m.get_busy()).await;
    assert!(m.get_confirm_kind().is_empty());
    assert_untouched();

    // Confirm doesn't trust the earlier non-overlap or a changed public field.
    probe.store(0, Ordering::Release);
    m.invoke_restore_backup(archive.as_str().into());
    until("distinct Restore warning", || !m.get_busy()).await;
    assert_eq!(m.get_confirm_kind(), "restore");
    m.set_restore_target("second".into());
    for (mode, message) in [
        (1, "request the operation again"),
        (2, "Cannot verify world paths"),
    ] {
        probe.store(mode, Ordering::Release);
        m.invoke_confirm();
        until("Restore Confirm protection", || !m.get_busy()).await;
        assert!(m.get_confirm_error().contains(message));
        assert_untouched();
    }
    m.invoke_cancel();
    view.invoke_select_tab("worlds".into());

    // Stop at the two workers deterministically. Only the second is already
    // under reservation; change overlap there to exercise the authoritative
    // guard for both changes, with a dirty and then a clean selected world.
    for protected in [true, false] {
        let held_read = (!protected).then(|| {
            m.invoke_select_world(selected.into());
            let gate = Arc::new(Gate::default());
            *snapshot_gate.lock().unwrap() = Some(gate.clone());
            m.invoke_select_world(selected.into());
            gate
        });
        if let Some(gate) = &held_read {
            until("selected NBT captured", || {
                gate.entered.load(Ordering::Acquire)
            })
            .await;
        }
        probe.store(0, Ordering::Release);
        m.invoke_delete_world(target.into());
        until("distinct Delete warning", || !m.get_busy()).await;
        assert_eq!(m.get_confirm_kind(), "delete-world");
        let preflight = Arc::new(Gate::default());
        let under_reservation = Arc::new(Gate::default());
        *gates.lock().unwrap() = Some(preflight.clone());
        m.invoke_confirm();
        until("read-only Confirm overlap", || {
            preflight.entered.load(Ordering::Acquire)
        })
        .await;
        assert!(!core.process.busy("alpha"));
        *gates.lock().unwrap() = Some(under_reservation.clone());
        preflight.release();
        until("worker with stopped reservation", || {
            under_reservation.entered.load(Ordering::Acquire)
        })
        .await;
        assert!(core.process.busy("alpha"));
        if let Some(gate) = held_read {
            let count = reads_completed.load(Ordering::Relaxed);
            gate.release();
            until("settings result arrived while reserved", || {
                reads_completed.load(Ordering::Relaxed) == count + 1
            })
            .await;
            assert!(m.get_settings_loading() && !m.get_settings_ready());
        }
        probe.store(1, Ordering::Release);
        under_reservation.release();
        until("changed overlap rejected", || !m.get_busy()).await;
        assert!(m
            .get_confirm_error()
            .contains("request the operation again"));
        assert!(!core.process.busy("alpha"));
        m.invoke_cancel();
        if protected {
            assert_untouched();
            m.invoke_discard_settings();
            m.invoke_refresh(); // cancel only closes the warning; refresh clears its error.
            settled(app).await;
        } else {
            assert_eq!(m.get_selected_world(), selected);
            assert!(m.get_settings_ready() && !m.get_settings_dirty());
            assert_eq!(m.get_seed(), "300");
        }
    }
    assert_eq!(
        fs::read(alpha.join("path-guard_nether/level.dat")).unwrap(),
        sibling
    );
    assert_eq!(
        fs::read(alpha.join(target).join("level.dat")).unwrap(),
        original
    );
    assert!(alpha.join("backups").join(&archive).is_file());

    // A genuinely different directory differing only in spelling is not
    // guarded; the real destructive path can proceed without erasing its draft.
    probe.store(0, Ordering::Release);
    m.invoke_edit_rule(2, "17".into());
    m.invoke_delete_world(target.into());
    until("native distinct Delete warning", || !m.get_busy()).await;
    m.invoke_confirm();
    settled(app).await;
    assert!(!alpha.join(target).exists());
    assert!(!alpha.join("path-guard_nether").exists());
    assert_eq!(
        fs::read(alpha.join(selected).join("level.dat")).unwrap(),
        selected_bytes
    );
    assert!(m.get_settings_dirty());
    assert_eq!(m.get_gamerules().row_data(2).unwrap().value, "17");
    m.invoke_discard_settings();
    settled(app).await;
    m.invoke_select_world("world".into());
    settled(app).await;
    worlds::delete(alpha, selected).unwrap();
    refresh_fixture_worlds(app).await;
}

#[cfg(unix)]
async fn archive_confirmed_swap(
    app: &AppWindow,
    alpha: &Path,
    core: &CoreState,
    gates: &Mutex<Option<Arc<Gate>>>,
) {
    let m = app.global::<WorldsModel>();
    let view = app.global::<ServerView>();
    let (a, b, old) = ("confirmed-A", "confirmed-B", "confirmed-A-old");
    let original_a = fixture_world(alpha, a, 501);
    let original_b = fixture_world(alpha, b, 502);
    let zip = worlds::backup(alpha, a).unwrap();
    refresh_fixture_worlds(app).await;
    m.invoke_select_world(b.into());
    settled(app).await;
    m.invoke_edit_rule(2, "23".into());
    let baseline = m.get_gamerules();
    let mv = |from, to| fs::rename(alpha.join(from), alpha.join(to)).unwrap();
    let bytes = |name: &str| fs::read(alpha.join(name).join("level.dat")).unwrap();
    let swap = || {
        mv(a, old);
        mv(b, a);
        fixture_world(alpha, b, 503)
    };
    let assert_draft = || {
        assert_eq!(m.get_selected_world(), b);
        assert_eq!(m.get_seed(), "502");
        assert!(m.get_settings_ready() && m.get_settings_dirty());
        assert!(std::ptr::eq(baseline.as_any(), m.get_gamerules().as_any()));
        assert_eq!(baseline.row_data(2).unwrap().value, "23");
    };
    let assert_swapped = |new_b: Vec<u8>| {
        assert_eq!(bytes(old), original_a);
        assert_eq!(bytes(a), original_b);
        assert_eq!(bytes(b), new_b);
        assert!(alpha.join("backups").join(&zip).is_file());
        assert_draft();
    };
    let undo_swap = || {
        fs::remove_dir_all(alpha.join(b)).unwrap();
        mv(a, b);
        mv(old, a);
    };

    // Even a replacement that predates Request must not detach a dirty draft
    // from the actual directory that supplied its NBT.
    let new_b = swap();
    m.invoke_delete_world(a.into());
    until("before Request identity rejected", || !m.get_busy()).await;
    assert!(m.get_confirm_kind().is_empty());
    assert!(m.get_error().contains("request the operation again"));
    assert_swapped(new_b);
    undo_swap();
    refresh_fixture_worlds(app).await;

    // A real swap with unchanged non-overlap, first before Confirm, then
    // while the actual Restore worker holds the stopped reservation.
    for restore in [false, true] {
        if restore {
            view.invoke_select_tab("backups".into());
            until("swap fixture backups", || m.get_auto_ready()).await;
            m.set_restore_target(a.into());
            m.invoke_restore_backup(zip.as_str().into());
        } else {
            m.invoke_delete_world(a.into());
        }
        until("immutable warning captured", || !m.get_busy()).await;
        assert!(!m.get_confirm_kind().is_empty());
        let new_b = if restore {
            let confirm = Arc::new(Gate::default());
            let reserved = Arc::new(Gate::default());
            *gates.lock().unwrap() = Some(confirm.clone());
            m.invoke_confirm();
            until("swap Confirm worker before reservation", || {
                confirm.entered.load(Ordering::Acquire)
            })
            .await;
            assert!(!core.process.busy("alpha"));
            *gates.lock().unwrap() = Some(reserved.clone());
            confirm.release();
            until("swap Restore worker under reservation", || {
                reserved.entered.load(Ordering::Acquire)
            })
            .await;
            assert!(core.process.busy("alpha"));
            let new_b = swap();
            reserved.release();
            new_b
        } else {
            let new_b = swap();
            m.invoke_confirm();
            new_b
        };
        until("rename/recreate rejected", || !m.get_busy()).await;
        assert!(m
            .get_confirm_error()
            .contains("request the operation again"));
        assert!(!core.process.busy("alpha"));
        assert_swapped(new_b);
        m.invoke_cancel();
        undo_swap();
    }

    view.invoke_select_tab("worlds".into());
    refresh_fixture_worlds(app).await;
    m.invoke_discard_settings();
    settled(app).await;
    m.invoke_select_world(b.into());
    assert!(m.get_selected_world().is_empty());
    // The no-selection path must capture an existing main before warning and
    // reject its disappearance after warning, even though overlap is false.
    m.invoke_delete_world(a.into());
    until("no-selection Delete warning", || !m.get_busy()).await;
    assert_eq!(m.get_confirm_kind(), "delete-world");
    mv(a, old);
    m.invoke_confirm();
    until("missing main at Confirm", || !m.get_busy()).await;
    assert!(m
        .get_confirm_error()
        .contains("Target world no longer exists"));
    m.invoke_cancel();
    m.invoke_delete_world(a.into());
    until("missing main before warning", || !m.get_busy()).await;
    assert!(m.get_confirm_kind().is_empty());
    assert!(m.get_error().contains("Target world no longer exists"));
    assert_eq!(bytes(old), original_a);
    assert!(alpha.join("backups").join(&zip).is_file());
    mv(old, a);
    worlds::delete(alpha, a).unwrap();
    worlds::delete(alpha, b).unwrap();
    refresh_fixture_worlds(app).await;
    m.invoke_select_world("world".into());
    settled(app).await;
}

pub(crate) async fn checks() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("servers");
    fs::create_dir(&root).unwrap();
    for id in ["alpha", "beta"] {
        metadata(&root, id);
    }
    let settings = Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let zip = t.path().join("fixture.zip");
    pack_zip(&zip);
    let folder = t.path().join("folder-pack");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("pack.mcmeta"), "{}").unwrap();
    let (pick_tx, mut pick_rx) = tokio::sync::mpsc::unbounded_channel::<(
        bool,
        tokio::sync::oneshot::Sender<Option<String>>,
    )>();
    let (fetch_tx, mut fetch_rx) = tokio::sync::mpsc::unbounded_channel::<FetchRequest>();
    let (search_tx, mut search_rx) = tokio::sync::mpsc::unbounded_channel::<(
        String,
        String,
        tokio::sync::oneshot::Sender<Result<Vec<ModrinthProject>, String>>,
    )>();
    let gates = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let catalog_gates = Arc::new(Mutex::new(None::<(CatalogInstallPhase, Arc<Gate>)>));
    let snapshot_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let reads_completed = Arc::new(AtomicUsize::new(0));
    let pack_read_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let pack_read_completions = Arc::new(AtomicUsize::new(0));
    let directory_probe = Arc::new(AtomicUsize::new(0));
    let version_calls = Arc::new(AtomicUsize::new(0));
    use sha1::Digest;
    let cf_digest = format!("{:x}", sha1::Sha1::digest(fs::read(&zip).unwrap()));
    let mr_digest = cf_digest.clone();
    let cf_calls = AtomicUsize::new(0);
    let cf_search_calls = Arc::new(AtomicUsize::new(0));
    let deps = WorldsDependencies {
        pick: Arc::new(move |folder| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            pick_tx.send((folder, tx)).unwrap();
            Box::pin(async move { rx.await.ok().flatten() })
        }),
        fetch: fixture_fetch(fetch_tx.clone()),
        catalog_fetch: fixture_fetch(fetch_tx),
        releases: Arc::new(|| Box::pin(async { Ok(vec!["1.21.4".into(), "1.20.4".into()]) })),
        cf_search: {
            let calls = cf_search_calls.clone();
            Arc::new(move |key, q, mc, retired| {
                calls.fetch_add(1, Ordering::AcqRel);
                assert!(!retired());
                assert_eq!(
                    (key.as_str(), q.as_str(), mc.as_str()),
                    ("synthetic-key", "cedar", "1.20.4")
                );
                Box::pin(async {
                    Ok(vec![serde_json::from_value(serde_json::json!({"id":23,"gameId":432,"classId":6945,"name":"Cedar fixture","allowModDistribution":true})).unwrap()])
                })
            })
        },
        cf_artifact: Arc::new(move |key, class, id, mc| {
            assert_eq!(
                (key.as_str(), class, id, mc.as_str()),
                ("synthetic-key", 6945, 23, "1.20.4")
            );
            let digest = if cf_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                "0".repeat(40)
            } else {
                cf_digest.clone()
            };
            Box::pin(async move {
                Ok(worlds::CatalogFile {
                    name: "cedar.zip".into(),
                    url: "https://fixture.invalid/cedar.zip".into(),
                    size: None,
                    hashes: vec![("sha1".into(), digest)],
                })
            })
        }),
        search: Arc::new(move |q, mc| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            search_tx.send((q, mc, tx)).unwrap();
            Box::pin(async move { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
        }),
        versions: {
            let calls = version_calls.clone();
            Arc::new(move |id, mc| {
                assert_eq!(id, "fixture-id");
                assert_eq!(mc, "1.20.4");
                calls.fetch_add(1, Ordering::SeqCst);
                let digest = mr_digest.clone();
                Box::pin(async move {
                    Ok(serde_json::from_value(serde_json::json!([
                        {"id":"later-mod","project_id":"fixture-id","date_published":"2028","game_versions":["1.20.4"],"loaders":["fabric"],"files":[{"filename":"wrong.jar","url":"https://fixture.invalid/wrong.jar","primary":true}]},
                        {"id":"later-mc","project_id":"fixture-id","date_published":"2027","game_versions":["1.21"],"loaders":["datapack"],"files":[{"filename":"wrong.zip","url":"https://fixture.invalid/wrong.zip","primary":true}]},
                        {"id":"v","project_id":"fixture-id","date_published":"2026","game_versions":["1.20.4"],"loaders":["datapack"],"files":[{"filename":"wrong.jar","url":"https://fixture.invalid/wrong.jar","primary":true},{"filename":"modrinth.zip","url":"https://fixture.invalid/modrinth.zip","hashes":{"sha1":digest}}]}
                    ])).unwrap())
                })
            })
        },
        before_work: {
            let gates = gates.clone();
            Arc::new(move || {
                let gate = gates.lock().unwrap().take();
                if let Some(g) = gate {
                    g.wait();
                }
            })
        },
        catalog_install_phase: {
            let gates = catalog_gates.clone();
            Arc::new(move |phase| {
                let gate = {
                    let mut gates = gates.lock().unwrap();
                    if gates.as_ref().is_some_and(|(target, _)| *target == phase) {
                        gates.take().map(|(_, gate)| gate)
                    } else {
                        None
                    }
                };
                if let Some(g) = gate {
                    g.wait();
                }
            })
        },
        settings_read_phase: {
            let snapshot_gate = snapshot_gate.clone();
            let reads_completed = reads_completed.clone();
            Arc::new(move |phase| match phase {
                SettingsReadPhase::Snapshot => {
                    let gate = snapshot_gate.lock().unwrap().take();
                    if let Some(g) = gate {
                        g.wait();
                    }
                }
                SettingsReadPhase::Completion => {
                    reads_completed.fetch_add(1, Ordering::Relaxed);
                }
            })
        },
        directory_probe: {
            let mode = directory_probe.clone();
            Arc::new(move |path, metadata| {
                if matches!(
                    path.file_name().and_then(|p| p.to_str()),
                    Some("path-guard_NETHER" | "path-guard_ALIAS")
                ) {
                    match mode.load(Ordering::Acquire) {
                        1 => {
                            let sibling = path.with_file_name("path-guard_nether");
                            return worlds::directory_id(
                                &sibling,
                                &fs::symlink_metadata(&sibling).map_err(|e| e.to_string())?,
                            );
                        }
                        2 => return Err("fixture: identity unavailable".into()),
                        _ => {}
                    }
                }
                worlds::directory_id(path, metadata)
            })
        },
        pack_read_phase: {
            let slot = pack_read_gate.clone();
            let completed = pack_read_completions.clone();
            Arc::new(move |phase| match phase {
                PackReadPhase::Snapshot => {
                    let pending = slot.lock().unwrap().take();
                    if let Some(gate) = pending {
                        gate.wait();
                    }
                }
                PackReadPhase::Completion => {
                    completed.fetch_add(1, Ordering::Release);
                }
            })
        },
        ..Default::default()
    };
    let app = AppWindow::new().unwrap();
    let (_sink, bridge) = crate::bridge::connect_with_worlds_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: t.path().join("settings.json"),
            autostart: Arc::new(DesktopAutostart {
                config_root: t.path().join("xdg"),
                executable: t.path().join("app"),
            }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            pick_folder: Arc::new(|_| Box::pin(async { None })),
        },
        crate::launch_view::LaunchDependencies {
            discover: Arc::new(|| Box::pin(async { vec![] })),
            ..Default::default()
        },
        crate::files_view::FilesDependencies {
            pick_files: Arc::new(|| Box::pin(async { None })),
            open_path: Arc::new(|_| Err("must not open OS programs".into())),
            before_work: Arc::new(|| {}),
            before_thumbnail: Arc::new(|| {}),
        },
        deps,
    );
    app.show().unwrap();
    app.window().set_size(slint::LogicalSize::new(1500., 1400.));
    until("world cards", || app.get_server_count() == 2).await;
    // Direct top-level Backups opens without first visiting Worlds.
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<ServerView>()
        .invoke_select_tab("backups".into());
    until("direct backups", || {
        app.global::<WorldsModel>().get_auto_ready()
    })
    .await;
    assert_eq!(app.get_active_tab(), "backups");
    assert_eq!(app.get_worlds_count(), 2);
    assert!(app.get_worlds_selected().is_empty());
    assert!(
        ElementHandle::find_by_element_id(&app, "WorldsTab::refresh")
            .next()
            .is_none()
    );
    app.global::<WorldsModel>()
        .invoke_select_world("world".into());
    assert!(app.get_worlds_selected().is_empty());
    app.global::<ServerView>()
        .invoke_select_tab("console".into());
    app.global::<ServerView>().set_is_proxy(true);
    app.global::<ServerView>()
        .invoke_select_tab("backups".into());
    assert_eq!(app.get_active_tab(), "console");
    app.global::<ServerView>().set_is_proxy(false);
    // Initial load errors must be recoverable through the contextual Retry,
    // without navigating away or silently displaying default settings.
    fs::write(
        root.join("alpha/server.properties"),
        "level-name=../escape\n",
    )
    .unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    until("initial load error", || {
        !app.get_worlds_loading() && !app.get_worlds_error().is_empty()
    })
    .await;
    assert!(!app.get_worlds_ready());
    assert_eq!(
        element(&app, "WorldsTab::retry").accessible_enabled(),
        Some(true)
    );
    fs::write(root.join("alpha/server.properties"), "level-name=world\n").unwrap();
    click(&app, "WorldsTab::retry");
    settled(&app).await;
    assert!(app.get_worlds_ready());
    assert_eq!(app.get_worlds_count(), 2);
    click_element(&app, label(&app, "Manage world"));
    settled(&app).await;
    assert_eq!(app.get_worlds_seed(), (i64::MIN + 1).to_string());
    assert_eq!(app.get_worlds_rule_count(), 3);
    assert_eq!(
        element(&app, "WorldsTab::save-settings").accessible_enabled(),
        Some(false)
    );
    // Pointer keeps a Tab anchor, but must not arm Space repetition.
    key(&app, " ");
    assert_eq!(app.get_worlds_selected(), "world");
    app.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&app, Key::Tab);
    app.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&app, Key::Tab);
    key(&app, " ");
    assert_eq!(app.get_worlds_selected(), "");
    key(&app, Key::Return);
    settled(&app).await;
    assert_eq!(app.get_worlds_selected(), "world");
    let copy = Arc::new(Mutex::new(String::new()));
    app.on_copy_text({
        let copy = copy.clone();
        move |text| *copy.lock().unwrap() = text.to_string()
    });
    click(&app, "WorldsTab::copy-seed");
    assert_eq!(*copy.lock().unwrap(), (i64::MIN + 1).to_string());
    let m = app.global::<WorldsModel>();
    let original_nbt = fs::read(root.join("alpha/world/level.dat")).unwrap();
    let original_second = fs::read(root.join("alpha/second/level.dat")).unwrap();
    let before = m.get_worlds();
    let pending = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(pending.clone());
    m.invoke_refresh();
    until("held background listing", || {
        pending.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(m.get_ready() && m.get_refreshing() && !m.get_loading());
    assert_eq!(
        element(&app, "WorldsTab::install-zip").accessible_enabled(),
        Some(true)
    );
    m.invoke_edit_flag("hardcore".into(), false);
    m.invoke_edit_flag("hardcore".into(), true);
    assert!(!m.get_settings_dirty());
    m.invoke_edit_flag("hardcore".into(), false);
    m.invoke_edit_rule(2, "2147483648".into());
    m.invoke_save_settings();
    assert!(!m.get_settings_feedback().is_empty() && m.get_settings_dirty());
    assert_eq!(
        fs::read(root.join("alpha/world/level.dat")).unwrap(),
        original_nbt
    );
    m.invoke_edit_rule(2, "5".into());
    fs::create_dir_all(root.join("alpha/addition/region")).unwrap();
    pending.release();
    until("changed listing only", || app.get_worlds_count() == 3).await;
    assert!(std::ptr::eq(before.as_any(), m.get_worlds().as_any()));
    let failed = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(failed.clone());
    m.invoke_refresh();
    until("held invalid listing", || {
        failed.entered.load(Ordering::Acquire)
    })
    .await;
    fs::write(
        root.join("alpha/server.properties"),
        "level-name=../escape\n",
    )
    .unwrap();
    failed.release();
    until("listing error", || !m.get_error().is_empty()).await;
    assert!(m.get_ready() && !m.get_loading() && m.get_settings_dirty());
    assert!(std::ptr::eq(before.as_any(), m.get_worlds().as_any()));
    fs::write(root.join("alpha/server.properties"), "level-name=world\n").unwrap();
    fs::remove_dir_all(root.join("alpha/addition")).unwrap();
    m.invoke_refresh();
    until("listing recovers", || {
        m.get_error().is_empty() && app.get_worlds_count() == 2
    })
    .await;
    app.global::<ServerView>()
        .invoke_select_tab("console".into());
    app.global::<ServerView>().invoke_back();
    assert_eq!(app.global::<Nav>().get_current_screen(), "server");
    app.global::<ServerView>()
        .invoke_select_tab("backups".into());
    until("backup scope while draft retained", || m.get_auto_ready()).await;
    m.invoke_save_settings();
    assert_eq!(
        fs::read(root.join("alpha/world/level.dat")).unwrap(),
        original_nbt
    );
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    m.invoke_select_world("second".into());
    assert_eq!(m.get_selected_world(), "world");
    assert!(m.get_settings_dirty());
    let cancel = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(cancel.clone());
    m.invoke_save_settings();
    until("stopped settings reservation", || {
        cancel.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    m.invoke_suspend_settings();
    cancel.release();
    until("settings cancelled with draft", || !m.get_settings_saving()).await;
    assert!(m.get_settings_dirty());
    assert_eq!(
        fs::read(root.join("alpha/world/level.dat")).unwrap(),
        original_nbt
    );
    // Exact directory shape written by Change version, no download/installer.
    let alpha = root.join("alpha");
    let mut meta = manager::find_server(&settings, "alpha").unwrap();
    meta.jar = format!(".runtime-{}/server.jar", uuid::Uuid::new_v4().simple());
    let managed_jar = alpha.join(&meta.jar);
    fs::create_dir(managed_jar.parent().unwrap()).unwrap();
    fs::write(&managed_jar, b"inert runtime fixture").unwrap();
    manager::save_meta(&alpha, &meta).unwrap();
    let managed_meta = fs::read(alpha.join("server.json")).unwrap();
    m.invoke_save_settings();
    until("stopped settings saved", || !m.get_settings_saving()).await;
    assert!(!m.get_settings_dirty() && !m.get_hardcore());
    assert_eq!(m.get_gamerules().row_data(2).unwrap().value, "5");
    assert_eq!(
        fs::read(root.join("alpha/second/level.dat")).unwrap(),
        original_second
    );
    assert_ne!(
        fs::read(root.join("alpha/world/level.dat")).unwrap(),
        original_nbt
    );
    assert_eq!(fs::read(&managed_jar).unwrap(), b"inert runtime fixture");
    assert_eq!(fs::read(alpha.join("server.json")).unwrap(), managed_meta);
    click_element(&app, label(&app, "Backup world"));
    settled(&app).await;
    assert_eq!(app.get_worlds_backup_count(), 1);
    click(&app, "ServerScreen::backups-tab");
    until("backup metadata", || !app.get_worlds_auto_loading()).await;
    assert_eq!(app.get_worlds_active_page(), "backups");
    assert_eq!(app.global::<WorldsModel>().get_restore_target(), "");
    click(&app, "BackupsPage::restore-target");
    let choice = ElementHandle::find_by_element_id(&app, "RestoreWorldPicker::choice")
        .find(|e| e.accessible_label().as_deref() == Some("second"))
        .expect("second world choice");
    choice.single_click(PointerEventButton::Left).await;
    assert_eq!(app.global::<WorldsModel>().get_restore_target(), "second");
    click(&app, "BackupsPage::restore-target");
    let choice = ElementHandle::find_by_element_id(&app, "RestoreWorldPicker::choice")
        .find(|e| e.accessible_label().as_deref() == Some("world"))
        .expect("world choice");
    choice.single_click(PointerEventButton::Left).await;
    let original = fs::read(root.join("alpha/server.json")).unwrap();
    edit(&app, "BackupsPage::auto-days", "bad");
    click(&app, "BackupsPage::save-auto");
    assert!(!app.get_worlds_auto_error().is_empty());
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), original);
    edit(&app, "BackupsPage::auto-days", "0");
    edit(&app, "BackupsPage::auto-keep", "14");
    click(&app, "BackupsPage::scope-selected");
    let selected = ElementHandle::find_by_element_id(&app, "BackupsPage::world-checkbox")
        .find(|e| e.accessible_label().as_deref() == Some("second"))
        .unwrap();
    click_element(&app, selected);
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), original);
    click(&app, "BackupsPage::save-auto");
    assert_eq!(m.get_confirm_kind(), "retention");
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), original);
    click(&app, "WorldConfirmDialog::confirm");
    until("auto saved", || !app.get_worlds_saving_auto()).await;
    assert!(app.get_worlds_auto_error().is_empty());
    let meta = manager::find_server(&settings, "alpha").unwrap();
    assert_eq!((meta.auto_backup_days, meta.auto_backup_keep), (0, 14));
    assert_eq!(
        worlds::load_auto_scope(&root.join("alpha")).unwrap(),
        worlds::BackupScope::Selected(BTreeSet::from(["second".into()]))
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(root.join("alpha/server.json")).unwrap()
        )
        .unwrap()["future"]["preserve"],
        true
    );
    click(&app, "ServerScreen::worlds-tab");
    click(&app, "ServerScreen::backups-tab");
    until("reopened metadata", || !app.get_worlds_auto_loading()).await;
    assert_eq!(app.get_worlds_auto_days(), "0");
    assert_eq!(app.get_worlds_auto_keep(), "14");
    assert!(app.global::<WorldsModel>().get_auto_selected());
    click(&app, "BackupsPage::rename-backup");
    edit(&app, "WorldConfirmDialog::rename-name", "renamed");
    click(&app, "WorldConfirmDialog::cancel");
    assert_eq!(app.get_worlds_confirm_kind(), "");
    assert!(!root.join("alpha/backups/renamed.zip").exists());
    click(&app, "BackupsPage::rename-backup");
    edit(&app, "WorldConfirmDialog::rename-name", "renamed");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(root.join("alpha/backups/renamed.zip").exists());
    fs::write(root.join("alpha/world/region/a.mca"), "changed").unwrap();
    app.global::<WorldsModel>()
        .set_restore_target("world".into());
    click(&app, "BackupsPage::restore-backup");
    until("first captured restore warning", || !m.get_busy()).await;
    assert!(app.get_worlds_confirm_target().contains("world"));
    click(&app, "WorldConfirmDialog::cancel");
    assert_eq!(
        fs::read(root.join("alpha/world/region/a.mca")).unwrap(),
        b"changed"
    );
    click(&app, "BackupsPage::restore-backup");
    until("second captured restore warning", || !m.get_busy()).await;
    app.global::<WorldsModel>()
        .set_restore_target("second".into());
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert_eq!(
        fs::read(root.join("alpha/world/region/a.mca")).unwrap(),
        b"world"
    );
    assert_eq!(
        fs::read(root.join("alpha/second/region/a.mca")).unwrap(),
        b"second"
    );
    assert!(!root.join("alpha/level.dat").exists());
    click(&app, "BackupsPage::delete-backup");
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root.join("alpha/backups/renamed.zip").exists());
    click(&app, "BackupsPage::delete-backup");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/backups/renamed.zip").exists());
    click(&app, "ServerScreen::worlds-tab");
    click(&app, "WorldsTab::install-zip");
    let (folder_flag, reply) = pick_rx.recv().await.unwrap();
    assert!(!folder_flag);
    reply
        .send(Some(zip.to_string_lossy().into_owned()))
        .unwrap();
    until("picker closed", || !app.get_worlds_picking()).await;
    settled(&app).await;
    assert_eq!(app.get_worlds_pack_count(), 1);
    let m = app.global::<WorldsModel>();
    let model = m.get_datapacks();
    let geometry = || {
        [
            "WorldsTab::content",
            "WorldsTab::pack-panel",
            "WorldsTab::settings-panel",
        ]
        .map(|id| {
            let e = element(&app, id);
            (e.absolute_position(), e.size())
        })
    };
    let before = geometry();
    let old_list = Arc::new(Gate::default());
    let previous_pack_completions = pack_read_completions.load(Ordering::Acquire);
    *pack_read_gate.lock().unwrap() = Some(old_list.clone());
    bridge.worlds_view().load_selected(&app, false);
    until("old pack snapshot held", || {
        old_list.entered.load(Ordering::Acquire)
    })
    .await;
    let readback = Arc::new(Gate::default());
    let writing = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(writing.clone());
    *pack_read_gate.lock().unwrap() = Some(readback.clone());
    click(&app, "WorldsTab::download-url");
    key(&app, "synthetic");
    click(&app, "WorldsTab::toggle-pack");
    until("pack write held", || {
        writing.entered.load(Ordering::Acquire)
    })
    .await;
    assert_eq!(geometry(), before);
    assert!(m.get_busy());
    assert_eq!(m.get_pack_toggle_name(), "fixture.zip");
    assert!(element(&app, "WorldsTab::cancel-pack-toggle")
        .accessible_enabled()
        .unwrap());
    assert!(
        ElementHandle::find_by_element_id(&app, "WorldsTab::cancel-work")
            .next()
            .is_none()
    );
    assert!(model.row_data(0).unwrap().enabled);
    key(&app, " draft");
    assert_eq!(
        m.get_download_url(),
        "synthetic draft",
        "pointer switch and local work must not blur the input"
    );
    m.invoke_toggle_pack("fixture.zip".into(), false); // duplicate even through the callback
    writing.release();
    until("pack list held", || {
        readback.entered.load(Ordering::Acquire)
    })
    .await;
    assert_eq!(geometry(), before);
    assert!(model.row_data(0).unwrap().enabled);
    readback.release();
    settled(&app).await;
    assert!(m.get_datapacks() == model && !model.row_data(0).unwrap().enabled);
    assert_eq!(geometry(), before);
    old_list.release();
    until("stale pack completion delivered", || {
        pack_read_completions.load(Ordering::Acquire) > previous_pack_completions
    })
    .await;
    assert!(
        !model.row_data(0).unwrap().enabled,
        "retired list must not overwrite write readback"
    );
    assert!(root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    let pack_dir = root.join("alpha/world/datapacks");
    let distinct = b"separate enabled fixture, never overwritten";
    fs::write(pack_dir.join("fixture.zip"), distinct).unwrap();
    fs::copy(&zip, pack_dir.join("neighbor.zip")).unwrap();
    m.invoke_toggle_pack("fixture.zip".into(), true);
    settled(&app).await;
    assert_eq!(
        model
            .iter()
            .map(|p| (p.name.to_string(), p.enabled))
            .collect::<Vec<_>>(),
        [
            ("fixture.zip".into(), true),
            ("fixture.zip".into(), false),
            ("neighbor.zip".into(), true)
        ]
    );
    assert_eq!(fs::read(pack_dir.join("fixture.zip")).unwrap(), distinct);
    assert_eq!(
        fs::read(pack_dir.join(".disabled/fixture.zip")).unwrap(),
        fs::read(&zip).unwrap()
    );
    // Delete only the exact enabled variant before continuing the legacy flow.
    for name in ["fixture.zip", "neighbor.zip"] {
        m.invoke_delete_pack(name.into(), true);
        m.invoke_confirm();
        settled(&app).await;
    }
    assert_eq!(model.row_count(), 1);
    assert!(!model.row_data(0).unwrap().enabled);
    let pack = element(&app, "WorldsTab::toggle-pack");
    let has_ring = || {
        pack.query_descendants()
            .match_id("ConfigSwitch::focus-ring")
            .find_first()
            .is_some()
    };
    // An empty URL skips Download during Tab navigation. The real keyboard
    // activation admits a temp-fixture write, held before the toggle happens.
    edit(&app, "WorldsTab::download-url", "");
    assert_eq!(m.get_download_url(), "");
    key(&app, Key::Tab);
    assert!(has_ring(), "deliberate Tab focuses the pack switch");
    let keyboard_write = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(keyboard_write.clone());
    key(&app, " ");
    until("keyboard pack write held", || {
        keyboard_write.entered.load(Ordering::Acquire)
    })
    .await;
    assert_eq!(pack.accessible_enabled(), Some(false));
    assert!(!has_ring());
    click(&app, "WorldsTab::download-url");
    key(&app, "keyboard draft");
    assert_eq!(m.get_download_url(), "keyboard draft");
    keyboard_write.release();
    settled(&app).await;
    assert!(m.get_datapacks() == model);
    assert_eq!(pack.accessible_enabled(), Some(true));
    assert_eq!(pack.accessible_checked(), Some(true));
    assert!(
        !has_ring(),
        "reenable must not restore a stale ring after FocusOut"
    );
    key(&app, " ");
    assert_eq!(m.get_download_url(), "keyboard draft ");
    assert!(!m.get_busy());
    assert!(pack_dir.join("fixture.zip").is_file());
    // Now Download is enabled, so it is an intervening Tab stop.
    key(&app, Key::Tab);
    assert!(!has_ring());
    key(&app, Key::Tab);
    assert!(has_ring());
    key(&app, Key::Return);
    settled(&app).await;
    assert_eq!(pack.accessible_checked(), Some(false));
    assert!(pack_dir.join(".disabled/fixture.zip").is_file());

    click(&app, "WorldsTab::delete-pack");
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    click(&app, "WorldsTab::delete-pack");
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root
        .join("alpha/world/datapacks/.disabled/fixture.zip")
        .exists());
    click(&app, "WorldsTab::install-folder");
    let (flag, reply) = pick_rx.recv().await.unwrap();
    assert!(flag);
    reply
        .send(Some(folder.to_string_lossy().into_owned()))
        .unwrap();
    until("folder picker", || !app.get_worlds_picking()).await;
    settled(&app).await;
    assert!(root
        .join("alpha/world/datapacks/folder-pack/pack.mcmeta")
        .exists());
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/url.zip",
    );
    click(&app, "WorldsTab::download");
    let (url, reply) = fetch_rx.recv().await.unwrap();
    assert!(url.ends_with("url.zip"));
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    settled(&app).await;
    assert!(root.join("alpha/world/datapacks/url.zip").exists());
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/cancelled.zip",
    );
    click(&app, "WorldsTab::download");
    let (_, late) = fetch_rx.recv().await.unwrap();
    click(&app, "WorldsTab::cancel-work");
    until("download cancelled", || !app.get_worlds_installing()).await;
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    let _ = late.send(Ok(tmp));
    assert!(!root.join("alpha/world/datapacks/cancelled.zip").exists());
    // A subsequent operation is not poisoned by the cancelled scope token.
    app.global::<WorldsModel>().invoke_refresh();
    settled(&app).await;
    click(&app, "WorldsTab::modrinth");
    let m = app.global::<WorldsModel>();
    assert!(!m.get_search_completed());
    let (q, mc, opening) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((q.as_str(), mc.as_str()), ("", "1.20.4"));
    m.invoke_query_edited(" \t".into());
    assert!(!m.get_search_text());
    opening.send(Ok(vec![])).unwrap();
    until("accepted empty Popular", || m.get_search_completed()).await;
    assert!(!m.get_versions_loading());
    assert!(
        tokio::time::timeout(Duration::from_millis(380), search_rx.recv())
            .await
            .is_err()
    );
    m.invoke_version_selected("1.21.4".into());
    let (query, mc, retired) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((query.as_str(), mc.as_str()), ("", "1.21.4"));
    m.invoke_query_edited("fast text".into());
    m.invoke_version_selected("1.20.4".into());
    let (_, _, superseded) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
        .await
        .unwrap()
        .unwrap();
    m.invoke_query_edited(" ".into());
    let (query, mc, cleared) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((query.as_str(), mc.as_str()), ("", "1.20.4"));
    let _ = retired.send(Ok(vec![]));
    let _ = superseded.send(Ok(vec![]));
    turn().await;
    assert!(!m.get_search_completed());
    m.invoke_cancel_work();
    let _ = cleared.send(Ok(vec![]));
    assert!(
        tokio::time::timeout(Duration::from_millis(380), search_rx.recv())
            .await
            .is_err()
    );
    assert!(!m.get_search_completed());
    edit(&app, "DatapackSearchDialog::query", "fixture");
    click(&app, "DatapackSearchDialog::search");
    let (q, mc, reply) = search_rx.recv().await.unwrap();
    assert_eq!((q.as_str(), mc.as_str()), ("fixture", "1.20.4"));
    reply.send(crate::services::api::modrinth::parse_search_fixture(r#"{"hits":[
        {"project_id":"fixture-id","slug":"terralith","title":"Synthetic Terralith","project_type":"mod","all_project_types":["datapack","mod"],"versions":["1.20.4"],"downloads":123,"icon_url":"https://fixture.invalid/icon.png","gallery":["https://fixture.invalid/screen.png"]},
        {"project_id":"fabric-only","title":"Plain mod","project_type":"mod","all_project_types":["mod"]},
        {"project_id":"missing-type","title":"Ambiguous"}
    ]}"#)).unwrap();
    until("modrinth search", || !app.get_worlds_mr_searching()).await;
    assert_eq!(app.get_worlds_mr_count(), 1);
    assert_eq!(
        m.get_mr_results().row_data(0).unwrap().title,
        "Synthetic Terralith"
    );
    let (icon_url, reply) = fetch_rx.recv().await.unwrap();
    assert!(icon_url.ends_with("icon.png"));
    let mut icon = tempfile::NamedTempFile::new().unwrap();
    let rgba = image::RgbaImage::from_raw(1, 1, vec![255, 0, 0, 255]).unwrap();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(icon.as_file_mut(), image::ImageFormat::Png)
        .unwrap();
    reply.send(Ok(icon)).unwrap();
    until("bounded decoded icon", || {
        app.global::<WorldsModel>()
            .get_mr_results()
            .row_data(0)
            .is_some_and(|r| r.icon.size().width == 1)
    })
    .await;
    click(&app, "DatapackCard::expand");
    let (media_url, screenshot) = fetch_rx.recv().await.unwrap();
    assert!(media_url.ends_with("screen.png"));
    let mut temp = tempfile::NamedTempFile::new().unwrap();
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        32,
        16,
        image::Rgba([31, 73, 197, 255]),
    ))
    .write_to(temp.as_file_mut(), image::ImageFormat::Png)
    .unwrap();
    screenshot.send(Ok(temp)).unwrap();
    until("gallery pixels", || app.get_worlds_gallery_count() == 1).await;
    let image = app
        .global::<WorldsModel>()
        .get_gallery()
        .row_data(0)
        .unwrap()
        .to_rgba8()
        .unwrap();
    assert_eq!(image.as_bytes()[..4], [31, 73, 197, 255]);
    click(&app, "DatapackGallery::close-preview");
    assert_eq!(app.get_worlds_gallery_count(), 0);
    click(&app, "DatapackCard::install");
    let (url, reply) = fetch_rx.recv().await.unwrap();
    assert_eq!(url, "https://fixture.invalid/modrinth.zip");
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    settled(&app).await;
    assert_eq!(version_calls.load(Ordering::SeqCst), 1);
    assert!(root.join("alpha/world/datapacks/modrinth.zip").exists());
    click(&app, "DatapackSearchDialog::close");
    // A late result from an earlier search/dialog cannot replace a newer one.
    click(&app, "WorldsTab::modrinth");
    edit(&app, "DatapackSearchDialog::query", "old");
    click(&app, "DatapackSearchDialog::search");
    let (_, _, old) = search_rx.recv().await.unwrap();
    click(&app, "DatapackSearchDialog::close");
    click(&app, "WorldsTab::modrinth");
    edit(&app, "DatapackSearchDialog::query", "new");
    click(&app, "DatapackSearchDialog::search");
    let (_, _, new) = search_rx.recv().await.unwrap();
    new.send(Ok(vec![])).unwrap();
    until("new search complete", || !app.get_worlds_mr_searching()).await;
    let _ = old.send(Ok(vec![serde_json::from_value(
        serde_json::json!({"project_id":"old","title":"Old result","project_type":"datapack"}),
    )
    .unwrap()]));
    turn().await;
    assert_eq!(app.get_worlds_mr_count(), 0);
    click(&app, "DatapackSearchDialog::close");
    let m = app.global::<WorldsModel>();
    click(&app, "WorldsTab::modrinth");
    until("release choices", || !m.get_versions_loading()).await;
    m.invoke_version_selected("1.21.4".into());
    m.invoke_query_edited("replacement".into());
    let (_, filter, reply) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(filter, "1.21.4");
    reply
        .send(Ok(vec![serde_json::from_value(
            serde_json::json!({"project_id":"fixture-id","title":"Other MC pack","project_type":"datapack"}),
        )
        .unwrap()]))
        .unwrap();
    until("alternate-version browse", || {
        app.get_worlds_mr_count() == 1
    })
    .await;
    assert_eq!(
        element(&app, "DatapackCard::install").accessible_enabled(),
        Some(false)
    );
    m.invoke_install_modrinth("modrinth:fixture-id".into());
    assert_eq!(version_calls.load(Ordering::SeqCst), 1);
    m.invoke_source_selected("curseforge".into());
    until("missing provider key", || {
        app.get_worlds_mr_error().contains("API key")
    })
    .await;
    assert_eq!(app.get_worlds_mr_count(), 0);
    m.invoke_query_edited("".into());
    m.invoke_source_selected("modrinth".into());
    m.invoke_query_edited("debounce cancelled before entry".into());
    assert!(app.get_worlds_mr_searching());
    key(&app, Key::Escape);
    assert!(!app.get_worlds_mr_dialog());
    assert!(
        tokio::time::timeout(Duration::from_millis(400), search_rx.recv())
            .await
            .is_err()
    );
    for (picker_id, option) in [
        ("DatapackSearchDialog::provider", "CurseForge"),
        ("DatapackSearchDialog::version", "1.21.4"),
    ] {
        click(&app, "WorldsTab::modrinth");
        until("picker options ready", || !m.get_versions_loading()).await;
        let picker = element(&app, picker_id);
        click_element(&app, picker.clone());
        assert_eq!(picker.accessible_expanded(), Some(true));
        key(&app, Key::Escape);
        assert_eq!(picker.accessible_expanded(), Some(false));
        assert!(
            m.get_mr_dialog(),
            "Escape with {picker_id} open dismissed the modal"
        );
        key(&app, Key::Return);
        assert_eq!(
            picker.accessible_expanded(),
            Some(true),
            "focus did not return to {picker_id}"
        );
        label(&app, option).invoke_accessible_default_action();
        assert_eq!(picker.accessible_expanded(), Some(false));
        assert_eq!(picker.accessible_value().as_deref(), Some(option));
        // Queue through the real callback without taking focus from the picker.
        // Use Modrinth for the queue so a stray provider call is observable.
        m.invoke_source_selected("modrinth".into());
        m.invoke_query_edited("closed picker queued search".into());
        assert!(m.get_mr_searching());
        key(&app, Key::Escape);
        assert!(!m.get_mr_dialog(), "closed {picker_id} swallowed Escape");
        assert!(!m.get_mr_searching());
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(400), search_rx.recv())
            .await
            .is_err()
    );
    core.settings.lock().await.curseforge_api_key = Some("synthetic-key".into());
    bridge.worlds_view().check_blocked_key_admission(&app).await;
    assert_eq!(cf_search_calls.load(Ordering::Acquire), 0);
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    settled(&app).await;
    m.invoke_select_world("world".into());
    settled(&app).await;
    click(&app, "WorldsTab::modrinth");
    m.invoke_source_selected("curseforge".into());
    m.invoke_query_edited("cedar".into());
    until("authorized CF catalog", || app.get_worlds_mr_count() == 1).await;
    assert_eq!(cf_search_calls.load(Ordering::Acquire), 1);
    click(&app, "DatapackCard::install");
    let (url, reply) = tokio::time::timeout(Duration::from_secs(3), fetch_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(url, "https://fixture.invalid/cedar.zip");
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    until("CF digest rejection", || {
        app.get_worlds_mr_error().contains("digest does not match")
    })
    .await;
    assert!(!root.join("alpha/world/datapacks/cedar.zip").exists());
    assert!(root.join("alpha/world/datapacks/modrinth.zip").exists());
    click(&app, "DatapackCard::install");
    let (_, reply) = tokio::time::timeout(Duration::from_secs(3), fetch_rx.recv())
        .await
        .unwrap()
        .unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    reply.send(Ok(tmp)).unwrap();
    settled(&app).await;
    assert_eq!(
        fs::read(root.join("alpha/world/datapacks/cedar.zip")).unwrap(),
        fs::read(&zip).unwrap()
    );
    assert!(!root.join("alpha/second/datapacks/cedar.zip").exists());
    click(&app, "DatapackSearchDialog::close");
    core.settings.lock().await.curseforge_api_key = None;
    assert_eq!(
        manager::find_server(&settings, "alpha").unwrap().mc_version,
        "1.20.4"
    );
    // Isolate a fresh destination to observe even the first mkdir. Hide retires
    // the ticket (desktop suspend-search), then immediately Show at each barrier.
    m.invoke_select_world("second".into());
    settled(&app).await;
    assert_eq!(m.get_selected_world(), "second");
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Phase {
        BeforeReserve,
        WaitingForWorker,
        Storage(CatalogInstallPhase),
    }
    let destination = root.join("alpha/second/datapacks");
    let installed = destination.join("modrinth.zip");
    for phase in [
        Phase::BeforeReserve,
        Phase::WaitingForWorker,
        Phase::Storage(CatalogInstallPhase::Digest),
        Phase::Storage(CatalogInstallPhase::BeforeWrite),
        Phase::Storage(CatalogInstallPhase::AfterDirectoryWrite),
    ] {
        let after_write = phase == Phase::Storage(CatalogInstallPhase::AfterDirectoryWrite);
        click(&app, "WorldsTab::modrinth");
        m.invoke_query_edited("visibility boundary".into());
        m.invoke_search_modrinth();
        let (_, _, reply) = tokio::time::timeout(Duration::from_secs(3), search_rx.recv())
            .await
            .unwrap()
            .unwrap();
        reply
            .send(Ok(vec![serde_json::from_value(
                serde_json::json!({"project_id":"fixture-id","title":"Visibility fixture","project_type":"datapack"}),
            )
            .unwrap()]))
            .unwrap();
        until("install candidate", || m.get_search_completed()).await;
        click(&app, "DatapackCard::install");
        let (url, reply) = tokio::time::timeout(Duration::from_secs(3), fetch_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(url, "https://fixture.invalid/modrinth.zip");
        let gate = Arc::new(Gate::default());
        let config = match phase {
            Phase::BeforeReserve => Some(core.process.configuration.lock().await),
            Phase::WaitingForWorker => {
                *gates.lock().unwrap() = Some(gate.clone());
                None
            }
            Phase::Storage(at) => {
                *catalog_gates.lock().unwrap() = Some((at, gate.clone()));
                None
            }
        };
        let tmp = tempfile::NamedTempFile::new().unwrap();
        fs::copy(&zip, tmp.path()).unwrap();
        reply.send(Ok(tmp)).unwrap();
        if config.is_some() {
            until("install in settings → reserve wait", || {
                m.get_busy() && core.settings.try_lock().is_err()
            })
            .await;
            assert!(!core.process.busy("alpha"));
        } else {
            until("install reached its reserved barrier", || {
                gate.entered.load(Ordering::Acquire)
            })
            .await;
            assert!(core.process.busy("alpha"));
        }
        assert!(!installed.exists());
        assert_eq!(destination.exists(), after_write, "mkdir at {phase:?}");
        if after_write {
            assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        }
        core.ui_visible.store(false, Ordering::Release);
        m.invoke_suspend_search();
        core.ui_visible.store(true, Ordering::Release);
        if after_write {
            // The admitted catalog transaction also must not be aborted by
            // the ordinary UI cancel flag, which remains effective pre-entry.
            m.invoke_cancel_work();
        }
        assert!(!m.get_mr_dialog());
        if config.is_none() {
            assert!(
                core.process.busy("alpha"),
                "Hide released reservation at {phase:?}"
            );
            assert!(crate::services::server::runtime::reserve(
                &core.process,
                &settings,
                "alpha",
                false
            )
            .await
            .is_err());
        }
        drop(config);
        gate.release();
        until("install completion settled", || {
            !m.get_busy() && !m.get_installing()
        })
        .await;
        assert!(!core.process.busy("alpha"));
        assert!(!m.get_mr_dialog());
        if after_write {
            assert_eq!(fs::read(&installed).unwrap(), fs::read(&zip).unwrap());
            assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
            assert!(m.get_error().is_empty());
            until("admitted install reflected in packs", || {
                m.get_datapacks().iter().any(|p| p.name == "modrinth.zip")
            })
            .await;
        } else {
            assert!(!destination.exists(), "retired ticket wrote at {phase:?}");
            assert_eq!(m.get_error(), "Operation cancelled");
        }
    }
    m.invoke_select_world("world".into());
    settled(&app).await;
    #[cfg(unix)]
    stopped_only_settings(&app, &core, &settings, &alpha).await;
    settings_restore_read_orders(&app, &alpha, &snapshot_gate, &reads_completed).await;
    archive_draft_guard(&app, &alpha).await;
    archive_resolved_draft_guard(
        &app,
        &alpha,
        &core,
        &gates,
        &directory_probe,
        &snapshot_gate,
        &reads_completed,
    )
    .await;
    #[cfg(unix)]
    archive_confirmed_swap(&app, &alpha, &core, &gates).await;
    // Per-world pending read and A->B->A reads cannot repopulate a new target.
    let gate = Arc::new(Gate::default());
    *gates.lock().unwrap() = Some(gate.clone());
    click_element(&app, label(&app, "Manage second"));
    until("held settings", || gate.entered.load(Ordering::Acquire)).await;
    assert!(app.get_worlds_settings_loading());
    assert_eq!(app.get_worlds_seed(), "unknown");
    click_element(&app, label(&app, "Manage world"));
    settled(&app).await;
    gate.release();
    turn().await;
    assert_eq!(app.get_worlds_seed(), (i64::MIN + 1).to_string());
    click(&app, "WorldsTab::install-zip");
    let (_, late) = pick_rx.recv().await.unwrap();
    open(&app, "beta").await;
    open(&app, "alpha").await;
    let _ = late.send(Some(zip.to_string_lossy().into_owned()));
    turn().await;
    assert!(!root.join("alpha/world/datapacks/fixture.zip").exists());
    assert!(!root.join("beta/world/datapacks/fixture.zip").exists());
    click_element(&app, label(&app, "Manage world"));
    settled(&app).await;
    edit(
        &app,
        "WorldsTab::download-url",
        "https://fixture.invalid/late.zip",
    );
    click(&app, "WorldsTab::download");
    let (_, late) = fetch_rx.recv().await.unwrap();
    app.global::<ServerView>().invoke_back();
    open(&app, "alpha").await;
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&zip, tmp.path()).unwrap();
    let _ = late.send(Ok(tmp));
    turn().await;
    assert!(!root.join("alpha/world/datapacks/late.zip").exists());
    // Files' existing dirty-navigation guard also protects the new tab.
    app.global::<ServerView>().invoke_select_tab("files".into());
    until("files load", || !app.get_files_loading()).await;
    app.global::<FilesModel>().invoke_open_entry("a.txt".into());
    until("editor load", || !app.get_editor_loading()).await;
    app.global::<EditorModel>().invoke_edited("draft".into());
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    assert_eq!(app.get_active_tab(), "files");
    assert!(app.get_editor_discard_open());
    app.global::<EditorModel>().invoke_cancel_discard();
    app.global::<EditorModel>().invoke_request_close();
    app.global::<EditorModel>().invoke_confirm_discard();
    app.global::<ServerView>()
        .invoke_select_tab("worlds".into());
    settled(&app).await;
    assert_eq!(fs::read(root.join("alpha/a.txt")).unwrap(), b"original");
    // Directory identity epoch invalidates picker even after A->B->A.
    click_element(&app, label(&app, "Manage world"));
    settled(&app).await;
    click(&app, "WorldsTab::install-zip");
    let (_, late) = pick_rx.recv().await.unwrap();
    let next_root = t.path().join("next-servers");
    fs::create_dir(&next_root).unwrap();
    metadata(&next_root, "alpha");
    let mut next = settings.clone();
    next.servers_dir = next_root.to_string_lossy().into_owned();
    let autostart = Arc::new(DesktopAutostart {
        config_root: t.path().join("epoch-xdg"),
        executable: t.path().join("app"),
    });
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch-settings.json"),
        autostart.clone(),
        next,
        None,
        false,
    )
    .await
    .unwrap();
    crate::app_core::save_settings(
        &core,
        t.path().join("epoch-settings.json"),
        autostart,
        settings.clone(),
        None,
        false,
    )
    .await
    .unwrap();
    let _ = late.send(Some(zip.to_string_lossy().into_owned()));
    until("epoch invalidated", || !app.get_worlds_picking()).await;
    assert!(!app.get_worlds_ready());
    assert!(!next_root.join("alpha/world/datapacks/fixture.zip").exists());
    open(&app, "alpha").await;
    click_element(&app, label(&app, "Manage world"));
    settled(&app).await;
    click_element(&app, label(&app, "Delete world"));
    until("first same-world Delete warning", || !m.get_busy()).await;
    click(&app, "WorldConfirmDialog::cancel");
    assert!(root.join("alpha/world").exists());
    click_element(&app, label(&app, "Delete world"));
    until("second same-world Delete warning", || !m.get_busy()).await;
    click(&app, "WorldConfirmDialog::confirm");
    settled(&app).await;
    assert!(!root.join("alpha/world").exists());
    assert_eq!(app.get_worlds_selected(), "");
    assert!(root.join("alpha/second/level.dat").exists());
    assert!(core.process.running.lock().await.is_empty());
    app.hide().unwrap();
}
