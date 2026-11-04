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
    let mut out = vec![];
    {
        let mut encoder = png::Encoder::new(&mut out, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&vec![255; 64 * 64 * 4])
            .unwrap();
    }
    out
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
            child,
            stdin,
            console: Arc::new(Mutex::new(RingBuffer::new(20))),
            started_at,
        },
    );
    started_at
}
async fn kill(core: &CoreState, id: &str) {
    if let Some(mut child) = core.process.running.lock().await.remove(id) {
        child.child.kill().await.unwrap();
        child.child.wait().await.unwrap();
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
    let (pick_tx, mut pick_rx) =
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<Option<PathBuf>>>();
    let avatar_calls = Arc::new(AtomicUsize::new(0));
    let (image_tx, mut image_rx) = tokio::sync::mpsc::unbounded_channel::<
        tokio::sync::oneshot::Sender<Result<Vec<u8>, String>>,
    >();
    let block_avatar = Arc::new(AtomicBool::new(false));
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
            picker: Arc::new(move || {
                let (tx, rx) = tokio::sync::oneshot::channel();
                pick_tx.send(tx).unwrap();
                Box::pin(async { rx.await.ok().flatten() })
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
            avatar: Arc::new({
                let count = avatar_calls.clone();
                let block = block_avatar.clone();
                move |_| {
                    count.fetch_add(1, Ordering::AcqRel);
                    if block.load(Ordering::Acquire) {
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
    reply.send(Some(icon)).unwrap();
    until("icon saved", || !app.get_config_picking()).await;
    assert!(app.get_config_has_icon());
    assert_eq!(
        config::icon(&fs::read(root.join("alpha/server-icon.png")).unwrap())
            .unwrap()
            .width,
        64
    );
    // Stopped list reads never resurrect historical log players or fetch avatars.
    app.global::<ServerView>()
        .invoke_select_tab("players".into());
    until("players ready", || !app.get_players_loading()).await;
    assert!(app.get_players_ready(), "{}", app.get_players_error());
    assert_eq!(app.get_players_online_count(), 0);
    assert_eq!(app.get_players_whitelist_count(), 1);
    assert_eq!(avatar_calls.load(Ordering::Acquire), 0);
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
    for (kind, target, expected) in [
        ("kick", "Alice", "kick Alice Bye!"),
        ("ban", "Alice", "ban Alice"),
        ("op", "Alice", "op Alice"),
        ("deop", "Alice", "deop Alice"),
        ("whitelist-add", "Alice", "whitelist add Alice"),
        ("whitelist-remove", "Alice", "whitelist remove Alice"),
        ("ban-target", "127.0.0.1", "ban-ip 127.0.0.1"),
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
    kill(&core, "alpha").await;
    fake(&core, "alpha", &command_file).await;
    let before = fs::read(&command_file).unwrap();
    app.global::<PlayersModel>()
        .invoke_action("op".into(), "Alice".into());
    until("stale instance rejected", || !app.get_players_busy()).await;
    assert!(app.get_players_error().contains("instance"));
    assert_eq!(fs::read(&command_file).unwrap(), before);
    kill(&core, "alpha").await;
    sink.status("alpha", "stopped", None);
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
    late.send(Some(temp.path().join("icon.png"))).unwrap();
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
