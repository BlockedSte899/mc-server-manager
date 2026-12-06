//! Stage 5d runs on the same production/testing event loop as stages 3–5c.
use super::*;
use crate::{
    services::{autostart::DesktopAutostart, server::process, utils::RingBuffer},
    PlayersModel,
};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use std::{
    fs,
    sync::atomic::{AtomicBool, AtomicUsize},
    time::{Duration, Instant},
};
fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn click(app: &AppWindow, id: &str) {
    let e = element(app, id);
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
async fn turn() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::Timer::single_shot(Duration::from_millis(5), move || {
        let _ = tx.send(());
    });
    rx.await.unwrap();
}
async fn until(why: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(12), "timeout {why}");
        turn().await;
    }
}
struct Gate {
    entered: AtomicBool,
    release: std::sync::Mutex<bool>,
    cv: std::sync::Condvar,
}
impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: AtomicBool::new(false),
            release: Mutex::new(false),
            cv: Default::default(),
        })
    }
    fn wait(&self) {
        self.entered.store(true, Ordering::Release);
        let mut done = self.release.lock().unwrap();
        while !*done {
            done = self.cv.wait(done).unwrap();
        }
    }
    fn finish(&self) {
        *self.release.lock().unwrap() = true;
        self.cv.notify_all();
    }
}
// New recovery barriers cannot strand a blocking worker if an assertion panics.
struct ReleaseRecoveryOnDrop(Arc<Gate>);
impl Drop for ReleaseRecoveryOnDrop {
    fn drop(&mut self) {
        self.0.finish();
    }
}
fn metadata(root: &std::path::Path, id: &str, proxy: bool) {
    let d = root.join(id);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"java":21,"core":if proxy{"velocity"}else{"fabric"},"mc_version":"1.21.1","jar":"absent-never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":proxy,"auto_start_on_boot":false,"auto_restart_on_crash":false,"auto_backup_days":0,"auto_backup_keep":0,"schedule":[]})).unwrap()).unwrap();
    fs::write(
        d.join("server.properties"),
        "#fixture comment\nserver-port=25565\nmotd=old\nunknown=preserve\nmax-players=20\n",
    )
    .unwrap();
}
fn png() -> Vec<u8> {
    sized_png(64, 64)
}
fn sized_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![];
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![255; (width * height * 4) as usize])
            .unwrap();
    }
    out
}

#[cfg(unix)]
#[test]
fn config_load_does_not_retarget_while_configured_path_is_temporarily_replaced() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().join("servers");
    let other = t.path().join("other");
    let configured = base.join("game");
    let saved = base.join("existing");
    let replacement = other.join("game");
    metadata(&base, "game", false);
    metadata(&other, "game", true);
    fs::write(replacement.join("server.properties"), "motd=other\n").unwrap();
    fs::write(configured.join("server-icon.png"), png()).unwrap();
    fs::write(replacement.join("server-icon.png"), sized_png(32, 64)).unwrap();
    let settings = Settings {
        servers_dir: base.to_string_lossy().into_owned(),
        require_64px_server_icons: false,
        ..Default::default()
    };
    let loaded = load_config(&settings, "game", |phase| match phase {
        ConfigLoadPhase::Admitted => {
            fs::rename(&configured, &saved).unwrap();
            fs::rename(&replacement, &configured).unwrap();
        }
        ConfigLoadPhase::Read => {
            fs::rename(&configured, &replacement).unwrap();
            fs::rename(&saved, &configured).unwrap();
        }
    })
    .unwrap();
    assert_eq!(loaded.identity.core, "fabric");
    assert!(loaded.properties.text.contains("motd=old\n"));
    assert_eq!(loaded.icon.unwrap().unwrap().width, 64);
    assert!(loaded.target.check(&configured).is_ok());
    fs::rename(&configured, &saved).unwrap();
    fs::rename(&replacement, &configured).unwrap();
    assert!(loaded.target.check(&configured).is_err());
}

pub(crate) async fn card_settings_routes_use_fresh_identity_and_guard_restore_dirty_and_stale_open()
{
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    metadata(root, "game", false);
    metadata(root, "proxy", true);
    fs::write(
        root.join("proxy/velocity.toml"),
        "bind = \"0.0.0.0:25577\"\nshow-max-players = 30\n",
    )
    .unwrap();
    let core = Arc::new(CoreState::new(crate::services::settings::Settings {
        servers_dir: root.to_string_lossy().into(),
        ..Default::default()
    }));
    let app = AppWindow::new().unwrap();
    let (bridge, _timer) = crate::server_view::ServerBridge::connect(&app, core.clone());
    let _details = connect(&app, core.clone(), Dependencies::default());
    app.show().unwrap();
    let servers = app.global::<ServersModel>();
    let v = app.global::<ServerView>();
    let config = app.global::<ConfigModel>();
    let velocity = app.global::<VelocityModel>();
    let backup = app.global::<crate::ServerBackupsModel>();
    // No card/status metadata at all. Resolve type/ID over the real FS,
    // and a later card refresh must not unset the proxy flag.
    backup.set_restore_warning("modal fixture".into());
    servers.invoke_open_server_settings("proxy".into());
    assert_eq!(app.get_current_screen(), "servers");
    assert_eq!(app.get_selected_server(), "");
    backup.set_restore_warning("".into());
    servers.set_items(ModelRc::new(VecModel::from(vec![crate::ServerItem {
        id: "game".into(),
        name: "Game fixture".into(),
        status: "running".into(), // Presentation only; no process exists.
        ..Default::default()
    }])));
    let dialog = || {
        element(&app, "ServersScreen::probe-confirm-dialog")
            .accessible_label()
            .unwrap()
    };
    for (button, kind, cancel_early) in [
        ("ServerCard::delete", "delete", false),
        ("ServerCard::restart", "restart", true),
    ] {
        let settings = core.settings.lock().await;
        let expected = bridge.settings_replies() + 1;
        element(&app, "ServerCard::manage").invoke_accessible_default_action();
        element(&app, button).invoke_accessible_default_action();
        assert_eq!(dialog(), kind);
        if cancel_early {
            element(&app, "ConfirmDialog::cancel").invoke_accessible_default_action();
            assert_eq!(dialog(), "closed");
        } else {
            // The Rust admission guard is independent of disabled card UI.
            servers.invoke_open_server_settings("proxy".into());
        }
        drop(settings);
        until("gear metadata reply after newer modal", || {
            bridge.settings_replies() >= expected
        })
        .await;
        assert_eq!(bridge.settings_replies(), expected);
        assert_eq!(app.get_current_screen(), "servers");
        assert_eq!(dialog(), if cancel_early { "closed" } else { kind });
        if !cancel_early {
            element(&app, "ConfirmDialog::cancel").invoke_accessible_default_action();
        }
    }
    {
        let settings = core.settings.lock().await;
        servers.invoke_open_server_settings("proxy".into());
        servers.invoke_open_server("game".into());
        assert_eq!(v.get_server_id(), "game");
        assert_eq!(v.get_active_tab(), "console");
        drop(settings);
    }
    servers.invoke_open_server_settings("game".into());
    until("direct Config", || config.get_ready()).await;
    assert_eq!(v.get_active_tab(), "config");
    assert_eq!(config.get_server_id(), "game");
    assert_eq!(config.get_motd(), "old");
    config.invoke_quick_edited("motd".into(), "unsaved".into());
    servers.invoke_open_server_settings("proxy".into());
    assert!(config.get_discard_open());
    config.invoke_cancel_discard();
    assert_eq!(config.get_motd(), "unsaved");
    servers.invoke_open_server_settings("proxy".into());
    config.invoke_confirm_discard();
    until("direct Velocity", || velocity.get_ready()).await;
    assert_eq!(v.get_active_tab(), "velocity");
    assert_eq!(velocity.get_server_id(), "proxy");
    crate::server_view::sync_header(&app);
    assert!(v.get_is_proxy());
    assert_eq!(v.get_core(), "velocity");
    assert_eq!(velocity.get_bind(), "0.0.0.0:25577");
    assert!(!config.get_dirty());
    v.invoke_back();
    core.begin_quit();
    servers.invoke_open_server_settings("game".into());
    assert_eq!(app.get_current_screen(), "servers");
    app.hide().unwrap();
}

pub(crate) async fn committed_icon_dimensions_apply_to_both_routes_previews_and_cards_with_no_rewrite(
) {
    use crate::services::settings::Settings;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    metadata(&root, "icon-game", false);
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({"servers_dir": root, "extension_field": 7}))
            .unwrap(),
    )
    .unwrap();
    let initial: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(
        initial.require_64px_server_icons,
        "old files default strict"
    );
    let core = Arc::new(CoreState::new(initial));
    let (pick_tx, mut choices) = tokio::sync::mpsc::unbounded_channel();
    let install_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let app = AppWindow::new().unwrap();
    let (_sink, _bridge) = crate::bridge::connect_with_stage5d_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: path.clone(),
            autostart: Arc::new(DesktopAutostart {
                config_root: temp.path().join("xdg"),
                executable: temp.path().join("app"),
            }),
            discover: Arc::new(|| Box::pin(async { Vec::new() })),
            ..Default::default()
        },
        Default::default(),
        Default::default(),
        Default::default(),
        Default::default(),
        Dependencies {
            before_work: {
                let gate = install_gate.clone();
                Arc::new(move || {
                    let pending = gate.lock().unwrap().take();
                    if let Some(pending) = pending {
                        pending.wait();
                    }
                })
            },
            picker: Arc::new(move |_| {
                let (tx, rx) = tokio::sync::oneshot::channel::<IconChoice>();
                pick_tx.send(tx).unwrap();
                Box::pin(async { rx.await.unwrap() })
            }),
            ..Default::default()
        },
        Default::default(),
    );
    app.show().unwrap();
    let servers = app.global::<ServersModel>();
    let v = app.global::<ServerView>();
    let cfg = app.global::<ConfigModel>();
    let settings = app.global::<crate::SettingsModel>();
    let source = temp.path().join("source.png");
    let dest = root.join("icon-game/server-icon.png");
    let original = sized_png(30, 41);
    fs::write(&source, &original).unwrap();
    let width = || {
        servers
            .get_items()
            .row_data(0)
            .map(|i| i.icon.size().width)
            .unwrap_or(0)
    };
    let open = || servers.invoke_open_server_settings("icon-game".into());
    let explicit = || {
        cfg.set_icon_path(source.to_string_lossy().into_owned().into());
        cfg.invoke_import_icon_path();
    };
    open();
    until("Config ready", || cfg.get_ready()).await;
    explicit();
    until("strict rejects", || !cfg.get_picking()).await;
    assert!(cfg.get_error().contains("64×64"));
    assert!(!dest.exists());
    v.invoke_back();
    settings.invoke_open();
    until("settings ready", || !settings.get_loading()).await;
    for term in ["64×64 server icons", "значки серверов"] {
        settings.set_query(term.into());
        settings.invoke_filter();
        assert!(settings.get_show_servers());
    }
    settings.set_require_64px_server_icons(false);
    settings.invoke_edited();
    assert!(core.strict_server_icons() && settings.get_dirty());
    settings.invoke_back();
    settings.invoke_discard_and_leave();
    assert!(settings.get_require_64px_server_icons() && core.strict_server_icons());
    settings.invoke_open();
    until("Settings reopened", || !settings.get_loading()).await;
    settings.set_require_64px_server_icons(false);
    settings.invoke_edited();
    settings.invoke_save();
    until("relaxed policy saved", || !settings.get_saving()).await;
    assert!(!core.strict_server_icons() && !settings.get_dirty());
    let saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(!saved.require_64px_server_icons);
    assert_eq!(saved.extra["extension_field"], 7);
    settings.invoke_back();
    open();
    until("direct Config under new policy", || cfg.get_ready()).await;
    explicit();
    until("path imported under new policy", || !cfg.get_picking()).await;
    assert!(cfg.get_has_icon());
    assert_eq!(cfg.get_icon().size().width, 30);
    assert_eq!(fs::read(&dest).unwrap(), original);
    let next = sized_png(25, 54);
    fs::write(&source, &next).unwrap();
    cfg.invoke_pick_icon();
    choices
        .recv()
        .await
        .unwrap()
        .send(Ok(Some(source.clone())))
        .unwrap();
    until("chooser imported under new policy", || !cfg.get_picking()).await;
    assert_eq!(cfg.get_icon().size().height, 54);
    assert_eq!(fs::read(&dest).unwrap(), next);
    until("card uses bounded arbitrary PNG", || width() == 25).await;
    v.invoke_back();
    settings.invoke_open();
    until("settings reopened", || !settings.get_loading()).await;
    settings.set_require_64px_server_icons(true);
    settings.invoke_edited();
    settings.invoke_save();
    until("strict saved", || !settings.get_saving()).await;
    assert!(core.strict_server_icons());
    assert_eq!(width(), 0, "cached nonstandard icon hidden, not deleted");
    settings.invoke_back();
    open();
    until("strict Config reopened", || cfg.get_ready()).await;
    assert!(!cfg.get_has_icon());
    assert_eq!(cfg.get_icon().size().width, 0);
    cfg.invoke_pick_icon();
    choices
        .recv()
        .await
        .unwrap()
        .send(Ok(Some(source.clone())))
        .unwrap();
    until("strict chooser refused", || !cfg.get_picking()).await;
    assert!(cfg.get_error().contains("64×64"));
    assert_eq!(fs::read(&dest).unwrap(), next);
    for phase in ["picker", "reserved worker"] {
        let source = &source;
        let folder = root.join("icon-game");
        let displaced = temp.path().join("displaced");
        let gate = Gate::new();
        let _release = ReleaseRecoveryOnDrop(gate.clone());
        if phase == "reserved worker" {
            *install_gate.lock().unwrap() = Some(gate.clone());
        }
        // The selected source is valid in strict mode.
        fs::write(source, sized_png(64, 64)).unwrap();
        cfg.invoke_pick_icon();
        let mut reply = Some(choices.recv().await.unwrap());
        if phase == "reserved worker" {
            reply
                .take()
                .unwrap()
                .send(Ok(Some(source.clone())))
                .unwrap();
            until("icon worker owns reservation", || {
                gate.entered.load(Ordering::Acquire)
            })
            .await;
        }
        fs::rename(&folder, &displaced).unwrap();
        metadata(&root, "icon-game", false);
        fs::write(&dest, &original).unwrap();
        if let Some(reply) = reply {
            reply.send(Ok(Some(source.clone()))).unwrap();
        } else {
            gate.finish();
        }
        until("same-ID impostor rejected", || !cfg.get_picking()).await;
        assert!(
            cfg.get_error().contains("directory changed"),
            "{}",
            cfg.get_error()
        );
        assert_eq!(fs::read(&dest).unwrap(), original);
        assert_eq!(fs::read(displaced.join("server-icon.png")).unwrap(), next);
        fs::remove_dir_all(&folder).unwrap();
        fs::rename(&displaced, &folder).unwrap();
    }
    app.hide().unwrap();
}
async fn config_open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>()
        .invoke_select_tab("config".into());
    until("Config ready", || !app.get_config_loading()).await;
    assert!(app.get_config_ready(), "{}", app.get_config_error());
}
async fn velocity_open(app: &AppWindow, id: &str) {
    app.global::<ServersModel>().invoke_open_server(id.into());
    app.global::<ServerView>()
        .invoke_select_tab("velocity".into());
    until("Velocity ready", || !app.get_velocity_loading()).await;
    assert!(app.get_velocity_ready(), "{}", app.get_velocity_error());
}
async fn fake(core: &CoreState, id: &str, path: &std::path::Path) -> Instant {
    let mut child = tokio::process::Command::new("sh")
        .arg("-c")
        .arg("while IFS= read -r line; do printf '%s\\n' \"$line\" >> \"$1\"; done")
        .arg("fixture")
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    let started_at = Instant::now();
    core.process.running.lock().await.insert(
        id.into(),
        process::RunningServer {
            pid: child.id().unwrap(),
            child: Arc::new(tokio::sync::Mutex::new(child)),
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            stop_requested: Default::default(),
            console: Arc::new(Mutex::new(RingBuffer::new(20))),
            started_at,
        },
    );
    started_at
}
async fn kill(core: &CoreState, id: &str) {
    if let Some(child) = core.process.running.lock().await.remove(id) {
        child.child.lock().await.kill().await.unwrap();
        child.child.lock().await.wait().await.unwrap();
    }
}
pub(crate) async fn checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    fs::create_dir(&root).unwrap();
    metadata(&root, "alpha", false);
    metadata(&root, "beta", false);
    metadata(&root, "proxy", true);
    metadata(&root, "legacy", true);
    fs::write(root.join("legacy/velocity.toml"),"config-version='preserved-legacy-extension'\nbind='0.0.0.0:25577'\nonline_mode=false\nforwarding-secret='fixture-inline'\n[servers.lobby]\naddress='localhost:25565'\nenabled=true\nfuture='keep'\n[advanced]\nfuture=42\n").unwrap();
    let native="config-version='2.7'\nbind='[::]:25577'\nonline-mode=true\nforwarding-secret-file='forwarding.secret'\n[servers]\nlobby='localhost:25565'\ntry=['lobby']\n[forced-hosts]\n'foo.example'=['lobby']\n[advanced]\nfuture=42\n";
    fs::write(root.join("proxy/velocity.toml"), native).unwrap();
    fs::write(
        root.join("proxy/forwarding.secret"),
        "fixture-only-not-logged",
    )
    .unwrap();
    for file in [
        "whitelist.json",
        "ops.json",
        "banned-players.json",
        "usercache.json",
    ] {
        fs::write(
            root.join("alpha").join(file),
            r#"[{"name":"Alice","uuid":"12345678123412341234123456781234"}]"#,
        )
        .unwrap();
    }
    fs::write(
        root.join("alpha/usercache.json"),
        r#"[{"name":"Alice","uuid":"12345678123412341234123456781234"},{"name":"BrokenHead","uuid":"12345678123412341234123456781235"}]"#,
    ).unwrap();
    fs::write(
        root.join("alpha/banned-ips.json"),
        r#"[{"ip":"127.0.0.1"}]"#,
    )
    .unwrap();
    fs::create_dir(root.join("alpha/logs")).unwrap();
    fs::write(
        root.join("alpha/logs/latest.log"),
        "There are 1 of a max of 20 players online: Ghost",
    )
    .unwrap();
    let preserved = fs::read(root.join("alpha/server.json")).unwrap();
    let config_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let snapshot_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let recovery_gate = Arc::new(Mutex::new(None::<Arc<Gate>>));
    let (pick_tx, mut pick_rx) = tokio::sync::mpsc::unbounded_channel::<
        tokio::sync::oneshot::Sender<Result<Option<PathBuf>, String>>,
    >();
    let avatar_calls = Arc::new(AtomicUsize::new(0));
    let (image_tx, mut image_rx) = tokio::sync::mpsc::unbounded_channel::<
        tokio::sync::oneshot::Sender<Result<Vec<u8>, String>>,
    >();
    let block_avatar = Arc::new(AtomicBool::new(false));
    let fail_avatar = Arc::new(AtomicBool::new(false));
    let settings = Settings {
        servers_dir: root.to_string_lossy().into(),
        notify_desktop: false,
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings));
    let app = AppWindow::new().unwrap();
    let (sink, bridge) = crate::bridge::connect_with_stage5d_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: temp.path().join("settings.json"),
            autostart: Arc::new(DesktopAutostart {
                config_root: temp.path().join("xdg"),
                executable: temp.path().join("app"),
            }),
            ..Default::default()
        },
        Default::default(),
        Default::default(),
        Default::default(),
        Default::default(),
        Dependencies {
            chooser_timeout: Duration::from_secs(2),
            picker: Arc::new(move |_| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                pick_tx.send(tx).unwrap();
                Box::pin(async {
                    rx.await
                        .unwrap_or_else(|_| Err("injected picker closed".into()))
                })
            }),
            before_work: Arc::new({
                let gate = config_gate.clone();
                move || {
                    let g = gate.lock().unwrap().take();
                    if let Some(g) = g {
                        g.wait();
                    }
                }
            }),
        },
        crate::players_view::Dependencies {
            before_recovery: Arc::new({
                let gate = recovery_gate.clone();
                move || {
                    let g = gate.lock().unwrap().take();
                    if let Some(g) = g {
                        g.wait();
                    }
                }
            }),
            avatar: Arc::new({
                let count = avatar_calls.clone();
                let block = block_avatar.clone();
                let fail = fail_avatar.clone();
                move |_| {
                    count.fetch_add(1, Ordering::AcqRel);
                    if fail.load(Ordering::Acquire) {
                        Box::pin(async { Err("injected avatar failure".into()) })
                    } else if block.load(Ordering::Acquire) {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        image_tx.send(tx).unwrap();
                        Box::pin(async { rx.await.unwrap_or_else(|_| Err("cancelled".into())) })
                    } else {
                        Box::pin(async { Ok(png()) })
                    }
                }
            }),
            after_snapshot: Arc::new({
                let gate = snapshot_gate.clone();
                move || {
                    let g = gate.lock().unwrap().take();
                    if let Some(g) = g {
                        g.wait();
                    }
                }
            }),
        },
    );
    app.show().unwrap();
    until("cards", || app.get_server_count() == 4).await;
    config_open(&app, "alpha").await;
    let c = app.global::<ConfigModel>();
    assert_eq!(c.get_quick().row_count(), 19);
    c.invoke_quick_edited("motd".into(), "Привет 😀 §a &l\\u00A7r<html>".into());
    assert!(c.get_raw().contains("\\uD83D\\uDE00"));
    assert!(app.get_config_dirty());
    app.global::<ServerView>().invoke_back();
    assert!(app.get_config_discard_open());
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    c.invoke_cancel_discard();
    assert_eq!(app.get_selected_server(), "alpha");
    assert!(c.get_motd().contains("😀"));
    app.global::<ServerView>().invoke_select_tab("logs".into());
    assert!(app.get_config_discard_open());
    c.invoke_confirm_discard();
    assert_eq!(app.get_active_tab(), "logs");
    app.global::<ServerView>()
        .invoke_select_tab("config".into());
    until("reopen config", || !app.get_config_loading()).await;
    c.invoke_raw_edited(
        "#keep\nserver-port=25566\nmotd=\\u041F\\uD83D\\uDE00\nunknown=still\n".into(),
    );
    click(&app, "ConfigTab::save");
    until("properties saved", || !app.get_config_saving()).await;
    assert!(!app.get_config_dirty(), "{}", app.get_config_error());
    assert_eq!(
        props::read_properties(&root.join("alpha/server.properties")).unwrap()["motd"],
        "П😀"
    );
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), preserved);
    c.invoke_raw_edited("motd=\\uD800".into());
    assert!(!c.get_quick_valid());
    c.invoke_quick_edited("max-players".into(), "21".into());
    assert_eq!(
        c.get_raw(),
        "motd=\\uD800",
        "quick controls cannot erase invalid raw input"
    );
    assert!(app.get_config_dirty());
    c.invoke_save();
    assert!(!app.get_config_error().is_empty());
    c.invoke_reload();
    assert!(c.get_discard_open());
    c.invoke_cancel_discard();
    assert_eq!(c.get_raw(), "motd=\\uD800");
    c.invoke_reload();
    c.invoke_confirm_discard();
    until("reload", || !app.get_config_loading()).await;
    c.invoke_quick_edited("motd".into(), "conflict".into());
    fs::write(root.join("alpha/server.properties"), "motd=external\n").unwrap();
    c.invoke_save();
    until("conflict", || !app.get_config_saving()).await;
    assert!(app.get_config_error().contains("externally"));
    assert!(app.get_config_dirty());
    assert_eq!(
        fs::read_to_string(root.join("alpha/server.properties")).unwrap(),
        "motd=external\n"
    );
    c.invoke_reload();
    c.invoke_confirm_discard();
    until("reload external", || !app.get_config_loading()).await;
    let gate = Gate::new();
    *config_gate.lock().unwrap() = Some(gate.clone());
    c.invoke_quick_edited("motd".into(), "saved revision".into());
    c.invoke_save();
    until("save barrier", || gate.entered.load(Ordering::Acquire)).await;
    c.invoke_quick_edited("motd".into(), "newer revision".into());
    app.global::<ServerView>().invoke_back();
    assert_eq!(app.get_current_screen(), "server");
    assert!(core.process.busy("alpha"));
    gate.finish();
    until("save released", || !app.get_config_saving()).await;
    assert_eq!(c.get_motd(), "newer revision");
    assert!(app.get_config_dirty());
    c.invoke_save();
    until("newer saved", || !app.get_config_saving()).await;
    assert!(!app.get_config_dirty());
    c.invoke_pick_icon();
    let reply = pick_rx.recv().await.unwrap();
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    assert_eq!(app.get_selected_server(), "alpha");
    let icon = temp.path().join("icon.png");
    fs::write(&icon, png()).unwrap();
    reply.send(Ok(Some(icon))).unwrap();
    until("icon saved", || !app.get_config_picking()).await;
    assert!(app.get_config_has_icon());
    assert_eq!(
        config::icon(&fs::read(root.join("alpha/server-icon.png")).unwrap())
            .unwrap()
            .width,
        64
    );
    // Native activation reaches the real picker dependency even with a dirty
    // properties draft. Cancellation, failures and stale replies are distinct
    // from a successful import, and never rebuild/clear that draft.
    c.invoke_quick_edited("motd".into(), "unsaved while choosing".into());
    let draft = c.get_raw();
    let saved_icon = fs::read(root.join("alpha/server-icon.png")).unwrap();
    click(&app, "ConfigTab::pick-icon");
    let cancel = pick_rx.recv().await.unwrap();
    c.invoke_pick_icon();
    assert!(
        pick_rx.try_recv().is_err(),
        "double activation opens only one picker"
    );
    cancel.send(Ok(None)).unwrap();
    until("picker cancelled", || !c.get_picking()).await;
    assert!(!c.get_icon_status().is_empty());
    assert_eq!(c.get_raw(), draft);
    assert!(c.get_dirty());
    c.invoke_pick_icon();
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Err("injected portal failure".into()))
        .unwrap();
    until("picker failed", || !c.get_picking()).await;
    assert!(c.get_error().contains("injected portal failure"));
    c.invoke_pick_icon();
    let abandoned = pick_rx.recv().await.unwrap();
    c.invoke_cancel_icon();
    c.invoke_pick_icon();
    let next = pick_rx.recv().await.unwrap();
    let _ = abandoned.send(Ok(Some(temp.path().join("icon.png"))));
    turn().await;
    assert!(
        c.get_picking(),
        "old completion cannot clear a newer picker"
    );
    next.send(Ok(None)).unwrap();
    until("new picker cancelled", || !c.get_picking()).await;
    assert_eq!(
        fs::read(root.join("alpha/server-icon.png")).unwrap(),
        saved_icon
    );
    let corrupt = temp.path().join("corrupt.png");
    fs::write(&corrupt, b"bad PNG").unwrap();
    c.invoke_pick_icon();
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Ok(Some(corrupt)))
        .unwrap();
    until("invalid picker PNG", || !c.get_picking()).await;
    assert!(!c.get_error().is_empty());
    let source = temp.path().join("icon.png");
    // Config DnD is deliberately absent in this approved narrow cycle. Keep
    // admission coverage on the actual chooser/path boundary instead.
    c.invoke_pick_icon();
    let timeout = pick_rx.recv().await.unwrap();
    until("picker timeout", || !c.get_picking()).await;
    assert!(c.get_error().contains("timed out"));
    assert!(timeout.is_closed());
    // Real pointer activation + successful production import WHILE dirty.
    let changed = temp.path().join("новая иконка with spaces.png");
    let mut bytes = vec![];
    {
        let mut enc = png::Encoder::new(&mut bytes, 64, 64);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[17, 43, 99, 71].repeat(64 * 64))
            .unwrap();
    }
    fs::write(&changed, &bytes).unwrap();
    click(&app, "ConfigTab::pick-icon");
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Ok(Some(changed.clone())))
        .unwrap();
    until("dirty pointer picker imported", || !c.get_picking()).await;
    assert_eq!(fs::read(root.join("alpha/server-icon.png")).unwrap(), bytes);
    assert_eq!(
        &c.get_icon().to_rgba8().unwrap().as_bytes()[..4],
        &[17, 43, 99, 71]
    );
    assert_eq!(c.get_raw(), draft);
    assert!(c.get_dirty());
    // Explicit path recovery uses the exact same importer, not the chooser.
    c.set_icon_path(source.to_string_lossy().as_ref().into());
    click(&app, "ConfigTab::pick-icon");
    let none = pick_rx.recv().await.unwrap();
    none.send(Ok(None)).unwrap();
    until("retry None", || !c.get_picking()).await;
    c.invoke_import_icon_path();
    until("path recovery", || !c.get_picking()).await;
    assert_eq!(
        fs::read(root.join("alpha/server-icon.png")).unwrap(),
        saved_icon
    );
    assert_eq!(c.get_raw(), draft);
    assert!(c.get_dirty());
    // Late picker results and queued workers must recheck live UI admission,
    // not merely accepted root/generation. No actual user server files exist.
    for phase in ["picker", "worker"] {
        for mode in [
            "hidden",
            "quitting",
            "modal",
            "tab",
            "route",
            "not-ready",
            "loading",
            "discard",
            "proxy",
        ] {
            let gate = Gate::new();
            let _release = ReleaseRecoveryOnDrop(gate.clone());
            if phase == "worker" {
                *config_gate.lock().unwrap() = Some(gate.clone());
            }
            c.invoke_pick_icon();
            let reply = pick_rx.recv().await.unwrap();
            if phase == "worker" {
                reply.send(Ok(Some(changed.clone()))).unwrap();
                until("late icon worker held", || {
                    gate.entered.load(Ordering::Acquire)
                })
                .await;
                assert!(core.process.busy("alpha"));
            } else {
                // Keep the sender until after invalidation below.
                match mode {
                    "hidden" => core.ui_visible.store(false, Ordering::Release),
                    "quitting" => core.quitting.store(true, Ordering::Release),
                    "modal" => app.global::<ServerView>().set_action_open(true),
                    "tab" => app.global::<ServerView>().set_active_tab("logs".into()),
                    "route" => app.global::<Nav>().set_current_screen("servers".into()),
                    "not-ready" => c.set_ready(false),
                    "loading" => c.set_loading(true),
                    "discard" => c.set_discard_open(true),
                    _ => app.global::<ServerView>().set_is_proxy(true),
                }
                reply.send(Ok(Some(changed.clone()))).unwrap();
            }
            if phase == "worker" {
                match mode {
                    "hidden" => core.ui_visible.store(false, Ordering::Release),
                    "quitting" => core.quitting.store(true, Ordering::Release),
                    "modal" => app.global::<ServerView>().set_action_open(true),
                    "tab" => app.global::<ServerView>().set_active_tab("logs".into()),
                    "route" => app.global::<Nav>().set_current_screen("servers".into()),
                    "not-ready" => c.set_ready(false),
                    "loading" => c.set_loading(true),
                    "discard" => c.set_discard_open(true),
                    _ => app.global::<ServerView>().set_is_proxy(true),
                }
                gate.finish();
            }
            until("late icon rejected", || !c.get_picking()).await;
            until("late icon reservation released", || {
                !core.process.busy("alpha")
            })
            .await;
            assert_eq!(
                fs::read(root.join("alpha/server-icon.png")).unwrap(),
                saved_icon,
                "{phase}/{mode}"
            );
            assert_eq!(c.get_raw(), draft);
            assert!(c.get_dirty());
            core.ui_visible.store(true, Ordering::Release);
            core.quitting.store(false, Ordering::Release);
            app.global::<ServerView>().set_action_open(false);
            app.global::<Nav>().set_current_screen("server".into());
            app.global::<ServerView>().set_active_tab("config".into());
            app.global::<ServerView>().set_is_proxy(false);
            c.set_ready(true);
            c.set_loading(false);
            c.set_discard_open(false);
            turn().await;
        }
    }
    // Already admitted atomic IO cannot be cancelled. It owns admission until
    // completion without holding a UI mutex, preserving the properties draft.
    let gate = Gate::new();
    let _release_icon = ReleaseRecoveryOnDrop(gate.clone());
    *config_gate.lock().unwrap() = Some(gate.clone());
    c.invoke_pick_icon();
    pick_rx
        .recv()
        .await
        .unwrap()
        .send(Ok(Some(source)))
        .unwrap();
    until("icon reservation barrier", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    c.invoke_cancel_icon();
    assert!(c.get_picking(), "admitted IO cannot be cancelled mid-write");
    gate.finish();
    // The blocking worker releases the reservation before its Slint callback
    // retires picking. Saving is admitted only after both transitions.
    until("icon reservation and UI picker released", || {
        !core.process.busy("alpha") && !c.get_picking()
    })
    .await;
    assert_eq!(c.get_raw(), draft);
    assert!(c.get_dirty());
    assert_eq!(
        fs::read(root.join("alpha/server-icon.png")).unwrap(),
        saved_icon
    );
    c.invoke_save();
    until("icon draft preserved and saved", || !c.get_saving()).await;
    assert!(!c.get_dirty());
    // Stopped list reads never resurrect historical log players or fetch avatars.
    app.global::<ServerView>()
        .invoke_select_tab("players".into());
    until("players ready", || !app.get_players_loading()).await;
    assert!(app.get_players_ready(), "{}", app.get_players_error());
    assert_eq!(app.get_players_online_count(), 0);
    assert_eq!(app.get_players_whitelist_count(), 1);
    assert_eq!(avatar_calls.load(Ordering::Acquire), 0);
    let p = app.global::<PlayersModel>();
    for page in ["ops", "whitelist", "banned", "ips"] {
        p.invoke_select_page(page.into());
        assert_eq!(p.get_active_page(), page);
        assert_eq!(p.get_page_rows().row_count(), 1);
        if page == "ips" {
            assert!(
                p.get_page_rows().row_data(0).unwrap().placeholder,
                "an IP never inherits a player's cached head"
            );
        } else {
            until("disk list head", || {
                !p.get_page_rows().row_data(0).unwrap().placeholder
            })
            .await;
        }
    }
    p.invoke_toggle_picker();
    assert!(
        !p.get_picker_open(),
        "stopped picker cannot offer mutable actions"
    );
    p.invoke_select_page("online".into());
    app.global::<PlayersModel>()
        .invoke_action("op".into(), "Alice".into());
    assert!(!app.get_players_busy());
    let command_file = temp.path().join("commands");
    let instance = fake(&core, "alpha", &command_file).await;
    core.players
        .lock()
        .await
        .insert("alpha".into(), (vec!["Alice".into()], 20));
    sink.status("alpha", "running", None);
    until("running", || app.get_selected_status() == "running").await;
    app.global::<PlayersModel>().invoke_refresh();
    until("list written", || {
        fs::read_to_string(&command_file).is_ok_and(|s| s.contains("list\n"))
    })
    .await;
    until("command complete", || !app.get_players_busy()).await;
    fail_avatar.store(true, Ordering::Release);
    let failed_before = avatar_calls.load(Ordering::Acquire);
    p.invoke_select_page("whitelist".into());
    p.invoke_toggle_picker();
    until("failed candidate head cached", || {
        p.get_cache_count() >= 2 && avatar_calls.load(Ordering::Acquire) > failed_before
    })
    .await;
    assert!(
        p.get_picker_rows()
            .iter()
            .find(|r| r.name == "BrokenHead")
            .unwrap()
            .placeholder
    );
    let list_before = fs::read_to_string(&command_file)
        .unwrap()
        .lines()
        .filter(|l| *l == "list")
        .count();
    fail_avatar.store(false, Ordering::Release);
    p.invoke_refresh();
    until("manual refresh retries failed head", || {
        p.get_picker_rows()
            .iter()
            .any(|r| r.name == "BrokenHead" && !r.placeholder)
    })
    .await;
    until("retry refresh list completed", || {
        !p.get_busy()
            && !p.get_refreshing()
            && fs::read_to_string(&command_file)
                .is_ok_and(|s| s.lines().filter(|l| *l == "list").count() > list_before)
    })
    .await;
    p.invoke_toggle_picker();
    p.invoke_select_page("online".into());
    // All picker choices populate a draft only; explicit Add sends the command.
    let before_picker = fs::read(&command_file).unwrap();
    for (page, field) in [("ops", "op"), ("whitelist", "whitelist"), ("banned", "ban")] {
        p.invoke_select_page(page.into());
        p.invoke_toggle_picker();
        p.invoke_search_players("ali".into());
        assert_eq!(p.get_picker_count(), 1);
        p.invoke_choose_player("Alice".into());
        assert!(!p.get_picker_open());
        assert_eq!(
            match field {
                "op" => p.get_op_name(),
                "whitelist" => p.get_whitelist_name(),
                _ => p.get_ban_target(),
            },
            "Alice"
        );
    }
    p.invoke_select_page("ips".into());
    p.invoke_toggle_picker();
    assert_eq!(p.get_picker_count(), 1, "IP choice is online-only");
    p.invoke_toggle_picker();
    p.invoke_select_page("online".into());
    assert_eq!(fs::read(&command_file).unwrap(), before_picker);
    // A still-painted online row is insufficient if the latest live cache
    // already retired that player. The server's address is never guessed.
    core.players
        .lock()
        .await
        .insert("alpha".into(), (vec![], 20));
    p.invoke_action("ban-ip-player".into(), "Alice".into());
    until("latest online IP guard", || !p.get_busy()).await;
    assert!(p.get_error().contains("no longer online"));
    assert_eq!(fs::read(&command_file).unwrap(), before_picker);
    core.players
        .lock()
        .await
        .insert("alpha".into(), (vec!["Alice".into()], 20));
    for (kind, target, expected) in [
        ("kick", "Alice", "kick Alice Bye!"),
        ("ban", "Bob", "ban Bob"),
        ("op", "Bob", "op Bob"),
        ("deop", "Alice", "deop Alice"),
        ("whitelist-add", "Bob", "whitelist add Bob"),
        ("whitelist-remove", "Alice", "whitelist remove Alice"),
        ("ban-target", "192.0.2.1", "ban-ip 192.0.2.1"),
        ("ban-ip", "2001:db8::1", "ban-ip 2001:db8::1"),
        ("ban-ip-player", "Alice", "ban-ip Alice"),
        ("pardon-ip", "127.0.0.1", "pardon-ip 127.0.0.1"),
        ("pardon", "Alice", "pardon Alice"),
    ] {
        app.global::<PlayersModel>()
            .invoke_action(kind.into(), target.into());
        until("stdin action", || !app.get_players_busy()).await;
        until(expected, || {
            fs::read_to_string(&command_file).is_ok_and(|s| s.lines().any(|l| l == expected))
        })
        .await;
    }
    let before = fs::read(&command_file).unwrap();
    let ban_bytes = fs::read(root.join("alpha/banned-ips.json")).unwrap();
    p.invoke_action("pardon-ip".into(), "::1".into());
    assert!(!p.get_busy());
    assert!(p.get_error().contains("Stop the server"));
    p.invoke_action("recover-ip".into(), "127.0.0.1".into());
    assert!(!p.get_busy());
    assert_eq!(
        fs::read(root.join("alpha/banned-ips.json")).unwrap(),
        ban_bytes
    );
    assert_eq!(
        fs::read(&command_file).unwrap(),
        before,
        "IPv6 cannot falsely succeed via stdin"
    );
    for (kind, target) in [
        ("op", "Alice"),
        ("whitelist-add", "Alice"),
        ("ban", "Alice"),
        ("ban-ip", "127.0.0.1"),
        ("ban-ip-player", "OfflineName"),
        ("ban-ip", "Alice"),
        ("ban-ip", "::1\nstop"),
        ("pardon-ip", "Alice"),
    ] {
        app.global::<PlayersModel>()
            .invoke_action(kind.into(), target.into());
        assert!(!app.get_players_busy());
        assert!(!app.get_players_error().is_empty());
    }
    app.global::<PlayersModel>()
        .invoke_action("op".into(), "Alice\nstop".into());
    turn().await;
    assert_eq!(fs::read(&command_file).unwrap(), before);
    // A late disk/cache snapshot must not overwrite a newer live event.
    let gate = Gate::new();
    *snapshot_gate.lock().unwrap() = Some(gate.clone());
    bridge.players_view().refresh(&app, false);
    until("snapshot barrier", || gate.entered.load(Ordering::Acquire)).await;
    sink.players_scoped(
        "alpha",
        vec!["Bob".into()],
        40,
        root.join("alpha"),
        instance,
    );
    until("live event", || {
        app.global::<PlayersModel>()
            .get_online()
            .row_data(0)
            .is_some_and(|r| r.name == "Bob")
    })
    .await;
    gate.finish();
    until("snapshot completion", || !app.get_players_refreshing()).await;
    assert_eq!(
        app.global::<PlayersModel>()
            .get_online()
            .row_data(0)
            .unwrap()
            .name,
        "Bob"
    );
    assert_eq!(app.global::<PlayersModel>().get_max_online(), 40);
    // Only four image requests exist at a time, repeated refresh coalesces,
    // and leaving the view cancels the one batch rather than queuing 24 jobs.
    block_avatar.store(true, Ordering::Release);
    let avatar_before = avatar_calls.load(Ordering::Acquire);
    let names = (0..24).map(|n| format!("Player{n}")).collect::<Vec<_>>();
    core.players
        .lock()
        .await
        .insert("alpha".into(), (names.clone(), 100));
    sink.players_scoped("alpha", names, 100, root.join("alpha"), instance);
    until("bounded avatar batch", || {
        avatar_calls.load(Ordering::Acquire) >= avatar_before + 4
    })
    .await;
    let mut replies = vec![];
    for _ in 0..4 {
        replies.push(image_rx.recv().await.unwrap());
    }
    app.global::<PlayersModel>().invoke_refresh();
    app.global::<PlayersModel>().invoke_refresh();
    until("repeated refresh settled", || {
        !app.get_players_refreshing() && !app.get_players_busy()
    })
    .await;
    assert_eq!(avatar_calls.load(Ordering::Acquire), avatar_before + 4);
    core.players
        .lock()
        .await
        .insert("alpha".into(), (vec![], 20));
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("players".into());
    until("A B A reload", || {
        !app.get_players_loading() && !app.get_players_busy()
    })
    .await;
    until("batch cancelled", || replies.iter().all(|r| r.is_closed())).await;
    for reply in replies {
        assert!(reply.send(Ok(png())).is_err());
    }
    assert_eq!(app.get_players_online_count(), 0);
    block_avatar.store(false, Ordering::Release);
    // Hold a snapshot while replacing the fake process. A periodic/old
    // post-command refresh must not legitimately adopt the NEW instance before
    // this specifically stale-scope assertion runs.
    assert!(p.get_ready(), "{}", p.get_error());
    let stale_gate = Gate::new();
    *snapshot_gate.lock().unwrap() = Some(stale_gate.clone());
    bridge.players_view().refresh(&app, false);
    until("stale scope snapshot held", || {
        stale_gate.entered.load(Ordering::Acquire)
    })
    .await;
    kill(&core, "alpha").await;
    fake(&core, "alpha", &command_file).await;
    let before = fs::read(&command_file).unwrap();
    app.global::<PlayersModel>()
        .invoke_action("op".into(), "Bob".into());
    assert!(
        p.get_busy(),
        "stale attempt must reach session validation: ready={} status={} error={}",
        p.get_ready(),
        app.get_selected_status(),
        p.get_error()
    );
    until("stale instance rejected", || !app.get_players_busy()).await;
    assert!(
        app.get_players_error().contains("instance"),
        "{}",
        app.get_players_error()
    );
    assert_eq!(fs::read(&command_file).unwrap(), before);
    stale_gate.finish();
    kill(&core, "alpha").await;
    sink.status("alpha", "stopped", None);
    until("stopped for recovery", || {
        app.get_selected_status() == "stopped"
    })
    .await;
    until("old snapshot released", || !p.get_refreshing()).await;
    let ip_path = root.join("alpha/banned-ips.json");
    let ip_fixture=br#"[{"ip":"::1","reason":"fixture","future":{"keep":42}},{"ip":"192.0.2.10","reason":"keep-v4"},{"ip":"0:0:0:0:0:0:0:1","reason":"keep-spelling"},{"ip":"2001:db8::7","extra":[1,2]}]"#;
    fs::write(&ip_path, ip_fixture).unwrap();
    p.invoke_refresh();
    until("recovery snapshot", || !p.get_refreshing()).await;
    p.invoke_select_page("ips".into());
    for status in ["starting", "stopping"] {
        app.global::<ServerView>().set_status(status.into());
        p.invoke_action("recover-ip".into(), "::1".into());
        assert!(!p.get_busy());
        assert_eq!(fs::read(&ip_path).unwrap(), ip_fixture);
    }
    // UI status lies/stales: actual tracked process admission still rejects IO.
    // Hold the independent periodic/coalesced disk publisher: a later valid
    // snapshot legitimately clears inline errors, and must not race this proof
    // of the COMMAND completion's actual process-map rejection.
    let active_snapshot = Gate::new();
    let _release_active_snapshot = ReleaseRecoveryOnDrop(active_snapshot.clone());
    *snapshot_gate.lock().unwrap() = Some(active_snapshot.clone());
    bridge.players_view().refresh(&app, false);
    until("actual-map snapshot held", || {
        active_snapshot.entered.load(Ordering::Acquire)
    })
    .await;
    fake(&core, "alpha", &command_file).await;
    app.global::<ServerView>().set_status("stopped".into());
    p.invoke_action("recover-ip".into(), "::1".into());
    assert!(
        p.get_busy(),
        "stale stopped UI must reach actual process-map validation"
    );
    until("actual running guard", || !p.get_busy()).await;
    assert!(
        p.get_error().contains("Stop the server"),
        "actual-map completion: {}",
        p.get_error()
    );
    assert_eq!(fs::read(&ip_path).unwrap(), ip_fixture);
    kill(&core, "alpha").await;
    active_snapshot.finish();
    until("actual-map snapshot drained", || !p.get_refreshing()).await;
    // Explicit confirmation owns its target; reservation prevents even a real
    // process::start call from racing this local recovery transaction.
    let before_recovery_stdin = fs::read(&command_file).unwrap();
    let before_recovery_avatars = avatar_calls.load(Ordering::Acquire);
    let gate = Gate::new();
    let _release_recovery = ReleaseRecoveryOnDrop(gate.clone());
    *recovery_gate.lock().unwrap() = Some(gate.clone());
    app.global::<ServerView>().set_status("stopped".into());
    p.invoke_action("recover-ip".into(), "::1".into());
    until("recovery reservation", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    assert!(core.process.busy("alpha"));
    let settings = core.settings.lock().await.clone();
    let meta = manager::find_server(&settings, "alpha").unwrap();
    let error = process::start(
        sink.clone(),
        core.ui_visible.clone(),
        &core.process,
        core.system.clone(),
        &settings,
        &meta,
        core.players.clone(),
    )
    .await
    .unwrap_err();
    assert!(
        error.contains("being changed"),
        "start rejected before spawn: {error}"
    );
    gate.finish();
    until("offline recovery", || !p.get_busy() && !p.get_refreshing()).await;
    let recovered: Vec<serde_json::Value> =
        serde_json::from_slice(&fs::read(&ip_path).unwrap()).unwrap();
    let original: Vec<serde_json::Value> = serde_json::from_slice(ip_fixture).unwrap();
    assert_eq!(recovered, original[1..]);
    assert_eq!(
        fs::read(&command_file).unwrap(),
        before_recovery_stdin,
        "offline recovery never writes stdin"
    );
    assert_eq!(
        avatar_calls.load(Ordering::Acquire),
        before_recovery_avatars,
        "address-only recovery must never request heads"
    );
    assert!(!p.get_banned_ips().iter().any(|ip| ip == "::1"));
    assert!(p.get_banned_ips().iter().any(|ip| ip == "0:0:0:0:0:0:0:1"));
    // External change after the painted snapshot refuses the entire write.
    let conflict_snapshot = Gate::new();
    let _release_conflict_snapshot = ReleaseRecoveryOnDrop(conflict_snapshot.clone());
    *snapshot_gate.lock().unwrap() = Some(conflict_snapshot.clone());
    bridge.players_view().refresh(&app, false);
    until("conflict snapshot held", || {
        conflict_snapshot.entered.load(Ordering::Acquire)
    })
    .await;
    fs::write(&ip_path, ip_fixture).unwrap();
    app.global::<ServerView>().set_status("stopped".into());
    p.invoke_action("recover-ip".into(), "192.0.2.10".into());
    until("stale disk recovery", || !p.get_busy()).await;
    assert!(
        p.get_error().contains("externally"),
        "recovery conflict: {}",
        p.get_error()
    );
    assert_eq!(fs::read(&ip_path).unwrap(), ip_fixture);
    conflict_snapshot.finish();
    until("conflict snapshot drained", || !p.get_refreshing()).await;
    p.invoke_refresh();
    until("fresh root recovery", || !p.get_refreshing()).await;
    let gate = Gate::new();
    let _release_root_recovery = ReleaseRecoveryOnDrop(gate.clone());
    *recovery_gate.lock().unwrap() = Some(gate.clone());
    app.global::<ServerView>().set_status("stopped".into());
    p.invoke_action("recover-ip".into(), "::1".into());
    until("stale recovery held", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    core.directory_epoch.fetch_add(1, Ordering::AcqRel);
    gate.finish();
    until("root changed recovery", || !p.get_busy()).await;
    assert_eq!(fs::read(&ip_path).unwrap(), ip_fixture);
    // Return through a fresh selection, then invalidate during admitted work.
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    app.global::<ServersModel>()
        .invoke_open_server("alpha".into());
    app.global::<ServerView>()
        .invoke_select_tab("players".into());
    until("fresh recovery selection", || !p.get_loading()).await;
    let gate = Gate::new();
    let _release_selection_recovery = ReleaseRecoveryOnDrop(gate.clone());
    *recovery_gate.lock().unwrap() = Some(gate.clone());
    app.global::<ServerView>().set_status("stopped".into());
    p.invoke_action("recover-ip".into(), "::1".into());
    until("selection recovery held", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    app.global::<ServersModel>()
        .invoke_open_server("beta".into());
    gate.finish();
    until("recovery reservation released", || {
        !core.process.busy("alpha")
    })
    .await;
    assert_eq!(fs::read(&ip_path).unwrap(), ip_fixture);
    // Native structured editor, draft-only rotation, native flag limitation.
    velocity_open(&app, "proxy").await;
    let v = app.global::<VelocityModel>();
    assert!(v.get_native_format());
    let old_secret = fs::read(root.join("proxy/forwarding.secret")).unwrap();
    v.invoke_generate_secret();
    assert!(v.get_dirty());
    assert_eq!(
        fs::read(root.join("proxy/forwarding.secret")).unwrap(),
        old_secret
    );
    let secret_element = element(&app, "VelocityTab::secret");
    assert_eq!(secret_element.accessible_value().as_deref(), Some(""));
    app.global::<ServerView>().invoke_back();
    v.invoke_cancel_discard();
    assert_eq!(app.get_current_screen(), "server");
    assert!(v.get_dirty());
    v.invoke_edit("bind".into(), "[::1]:25577".into());
    v.invoke_edit("show-max-players".into(), "42".into());
    v.invoke_edit("motd".into(), "Velocity 😀".into());
    v.invoke_enable("lobby".into(), false);
    assert!(v.get_error().contains("no enabled flag"));
    assert!(v.get_servers().row_data(0).unwrap().enabled);
    v.invoke_open_add();
    until("candidates", || !v.get_candidates_loading()).await;
    assert_eq!(v.get_candidates().row_count(), 2);
    v.invoke_add("beta".into());
    v.invoke_address("beta".into(), "localhost:25566".into());
    v.invoke_save();
    until("velocity save", || !v.get_saving()).await;
    assert!(!v.get_dirty(), "{}", v.get_error());
    assert_ne!(
        fs::read(root.join("proxy/forwarding.secret")).unwrap(),
        old_secret
    );
    let doc = velocity::Document::load(&root.join("proxy")).unwrap();
    assert_eq!(doc.config.bind, "[::1]:25577");
    assert_eq!(
        doc.config.servers.servers["beta"].address,
        "localhost:25566"
    );
    v.invoke_remove("lobby".into());
    v.invoke_save();
    until("referenced backend rejected", || !v.get_saving()).await;
    assert!(!v.get_error().is_empty());
    assert!(v.get_dirty());
    v.invoke_reload();
    v.invoke_confirm_discard();
    until("velocity reload", || !v.get_loading()).await;
    v.invoke_remove("beta".into());
    v.invoke_save();
    until("remove saved", || !v.get_saving()).await;
    assert_eq!(v.get_servers().row_count(), 1);
    let gate = Gate::new();
    *config_gate.lock().unwrap() = Some(gate.clone());
    v.invoke_edit("motd".into(), "first".into());
    v.invoke_save();
    until("velocity save barrier", || {
        gate.entered.load(Ordering::Acquire)
    })
    .await;
    v.invoke_edit("motd".into(), "newer".into());
    gate.finish();
    until("velocity newer", || !v.get_saving()).await;
    assert!(v.get_dirty());
    assert_eq!(v.get_motd(), "newer");
    v.invoke_save();
    until("velocity latest save", || !v.get_saving()).await;
    // Proxy stdin is one-line only, leading slash stripped; no game actions.
    let proxy_file = temp.path().join("proxy-commands");
    fake(&core, "proxy", &proxy_file).await;
    sink.status("proxy", "running", None);
    until("proxy running", || app.get_selected_status() == "running").await;
    app.global::<ServerView>()
        .invoke_select_tab("players".into());
    until("proxy Players", || !app.get_players_loading()).await;
    until("velocity list", || {
        fs::read_to_string(&proxy_file).is_ok_and(|s| s.contains("velocity list\n"))
    })
    .await;
    until("proxy idle", || !app.get_players_busy()).await;
    app.global::<PlayersModel>()
        .invoke_input_edited("command".into(), " /velocity info ".into());
    app.global::<PlayersModel>().invoke_send_command();
    until("proxy send", || !app.get_players_busy()).await;
    until("proxy bytes", || {
        fs::read_to_string(&proxy_file).is_ok_and(|s| s.contains("velocity info\n"))
    })
    .await;
    assert_eq!(app.global::<PlayersModel>().get_command(), "");
    let before = fs::read(&proxy_file).unwrap();
    app.global::<PlayersModel>()
        .invoke_action("kick".into(), "Alice".into());
    turn().await;
    assert_eq!(fs::read(&proxy_file).unwrap(), before);
    kill(&core, "proxy").await;
    velocity_open(&app, "legacy").await;
    assert!(!v.get_native_format());
    v.invoke_enable("lobby".into(), false);
    v.invoke_save();
    until("legacy toggle saved", || !v.get_saving()).await;
    assert!(!v.get_dirty(), "{}", v.get_error());
    assert!(
        !velocity::read(&root.join("legacy"))
            .unwrap()
            .servers
            .servers["lobby"]
            .enabled
    );
    v.invoke_generate_secret();
    v.invoke_save();
    until("legacy secret saved", || !v.get_saving()).await;
    assert!(!root.join("legacy/forwarding.secret").exists());
    v.invoke_remove("lobby".into());
    v.invoke_save();
    until("legacy remove saved", || !v.get_saving()).await;
    assert!(velocity::read(&root.join("legacy"))
        .unwrap()
        .servers
        .servers
        .is_empty());
    // Picker completion after a real settings-directory A→B→A cannot write
    // either root, even though both contain the same metadata ID.
    config_open(&app, "alpha").await;
    let before_icon = fs::read(root.join("alpha/server-icon.png")).unwrap();
    c.invoke_pick_icon();
    let late = pick_rx.recv().await.unwrap();
    let other = temp.path().join("other-servers");
    fs::create_dir(&other).unwrap();
    metadata(&other, "alpha", false);
    let original = core.settings.lock().await.clone();
    let mut next = original.clone();
    next.servers_dir = other.to_string_lossy().into();
    let auto = Arc::new(DesktopAutostart {
        config_root: temp.path().join("isolated-autostart"),
        executable: temp.path().join("app"),
    });
    crate::app_core::save_settings(
        &core,
        temp.path().join("directory-settings.json"),
        auto.clone(),
        next,
        None,
        false,
    )
    .await
    .unwrap();
    crate::app_core::save_settings(
        &core,
        temp.path().join("directory-settings.json"),
        auto,
        original,
        None,
        false,
    )
    .await
    .unwrap();
    late.send(Ok(Some(temp.path().join("icon.png")))).unwrap();
    until("stale picker cleaned up", || !app.get_config_picking()).await;
    assert_eq!(
        fs::read(root.join("alpha/server-icon.png")).unwrap(),
        before_icon
    );
    assert!(!other.join("alpha/server-icon.png").exists());
    assert!(!c.get_ready());
    assert_eq!(fs::read(root.join("alpha/server.json")).unwrap(), preserved);
    assert!(bridge.details_view().state().pending.is_none());
    // Keep all callback/lifetime owners alive until completion.
    let _ = &mut image_rx;
    app.hide().unwrap();
    eprintln!("stage5d production controllers: checks completed");
}
