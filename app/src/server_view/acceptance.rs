//! Final cross-screen workflow on the EXISTING production bridge event loop.
//! External discovery/resolution, game catalog and OS startup paths are isolated.
use super::{until, *};
use crate::{
    services::{autostart::DesktopAutostart, server::manager, utils::props},
    ConfigModel, EditorModel, ExportModel, FilesModel, LaunchModel, SettingsModel, Theme,
    VelocityModel, WorldsModel,
};
use std::io::{Read, Write};

fn legacy_meta(id: &str, core: &str) -> serde_json::Value {
    serde_json::json!({"id":id,"name":id,"core":core,"mc_version":"1.21.1",
        "java":21,"jar":"never-run.jar","min_ram":512,"max_ram":1024,
        "created_at":"2026-11-04T00:00:00Z","is_proxy":core=="velocity",
        "future_extension":{"keep":[1,"данные"]}})
}

#[test]
fn legacy_json_defaults_and_narrow_roundtrip_preserve_extensions() {
    let temp = tempfile::tempdir().unwrap();
    // Late settings fields really are absent, not populated with new defaults.
    let old = serde_json::json!({"servers_dir":temp.path(),"future_setting":{"v":7}});
    let settings: Settings = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(settings.ui_scale, 100);
    assert_eq!(settings.lang, "en");
    assert_eq!(settings.theme, "dark", "missing-field legacy compatibility");
    assert!(settings.tray_enabled && settings.notify_desktop);
    settings
        .save_to(&temp.path().join("settings.json"))
        .unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["future_setting"], old["future_setting"]);
    let original = legacy_meta("legacy", "paper");
    fs::write(temp.path().join("server.json"), original.to_string()).unwrap();
    let mut meta = manager::load_meta(temp.path()).unwrap();
    assert!(!meta.auto_start_on_boot && !meta.auto_restart_on_crash);
    assert_eq!(meta.auto_backup_days, 0);
    assert!(meta.schedule.is_empty() && meta.java_path.is_none());
    meta.max_ram = 2048;
    manager::save_meta(temp.path(), &meta).unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("server.json")).unwrap()).unwrap();
    for (key, value) in original.as_object().unwrap() {
        if key != "max_ram" {
            assert_eq!(&saved[key], value, "legacy field {key}");
        }
    }
    assert_eq!(saved["max_ram"], 2048);
}

pub(super) async fn checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    fs::create_dir(&root).unwrap();
    for (id, core) in [
        ("paper", "paper"),
        ("fabric", "fabric"),
        ("proxy", "velocity"),
        ("vanilla", "vanilla"),
    ] {
        let dir = root.join(id);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("server.json"), legacy_meta(id, core).to_string()).unwrap();
        fs::write(
            dir.join("server.properties"),
            "# canary comment\nmotd=old\nunknown=keep\nlevel-name=world\n",
        )
        .unwrap();
    }
    fs::write(temp.path().join("outside-canary"), "outside remains intact").unwrap();
    fs::create_dir_all(root.join("paper/world/region")).unwrap();
    fs::write(root.join("paper/world/region/canary.mca"), "world bytes").unwrap();
    fs::create_dir(root.join("paper/plugins")).unwrap();
    let jar = root.join("paper/plugins/safe.jar.disabled");
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    zip.start_file(
        "META-INF/MANIFEST.MF",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
    zip.finish().unwrap();
    let jar_bytes = fs::read(&jar).unwrap();
    let native = "config-version='2.7'\nbind='[::]:25577'\nmotd='before'\nonline-mode=true\nplayer-info-forwarding-mode='modern'\nforwarding-secret-file='forwarding.secret'\n[servers]\nlobby='localhost:25565'\ntry=['lobby']\n[advanced]\nfuture=42\n";
    fs::write(root.join("proxy/velocity.toml"), native).unwrap();
    let secret = b"constant-disposable-acceptance-fixture";
    fs::write(root.join("proxy/forwarding.secret"), secret).unwrap();
    let settings = Settings {
        servers_dir: root.to_string_lossy().into_owned(),
        tray_enabled: false,
        notify_desktop: false,
        ..Default::default()
    };
    assert_eq!(settings.theme, "kanagawa-paper", "new synthetic profile");
    let settings_path = temp.path().join("settings.json");
    settings.save_to(&settings_path).unwrap();
    let settings_bytes = fs::read(&settings_path).unwrap();
    let core = Arc::new(CoreState::new(settings));
    let app = AppWindow::new().unwrap();
    let (_sink, _bridge) = crate::bridge::connect_with_mods_dependencies(
        &app,
        core.clone(),
        crate::settings_view::SettingsDependencies {
            path: settings_path.clone(),
            autostart: Arc::new(DesktopAutostart {
                config_root: temp.path().join("xdg"),
                executable: temp.path().join("absent-app"),
            }),
            discover: Arc::new(|| Box::pin(async { vec![] })),
            pick_folder: Arc::new(|_| Box::pin(async { None })),
        },
        crate::launch_view::LaunchDependencies {
            resolve: Arc::new(|_, _, _| {
                Box::pin(async { Err("offline fixture: Java deliberately absent".into()) })
            }),
            ..Default::default()
        },
        Default::default(),
        Default::default(),
        crate::mods_view::ModsDependencies {
            // Opening Mods now loads this catalog once. This unrelated workflow
            // must remain offline rather than inheriting native HTTP defaults.
            game_versions: Arc::new(|| Box::pin(async { Ok(vec!["1.21.1".into()]) })),
            ..Default::default()
        },
    );
    app.show().unwrap();
    until("final workflow cards", || app.get_server_count() == 4).await;
    let servers = app.global::<ServersModel>();
    let view = app.global::<ServerView>();
    for (id, mods, plugins, proxy) in [
        ("paper", true, true, false),
        ("fabric", true, false, false),
        ("vanilla", false, false, false),
        // Velocity retains plugin capability metadata but has no Mods UI route.
        ("proxy", false, true, true),
    ] {
        servers.invoke_open_server(id.into());
        assert_eq!(view.get_mods_available(), mods);
        assert_eq!(view.get_uses_plugins(), plugins, "core {id}");
        assert_eq!(view.get_is_proxy(), proxy);
        for tab in [
            "console",
            "logs",
            "launch",
            "files",
            "players",
            if proxy { "velocity" } else { "config" },
        ] {
            view.invoke_select_tab(tab.into());
            assert_eq!(app.get_active_tab(), tab);
            until("routed production tab ready", || match tab {
                "logs" => !app.get_logs_loading(),
                "launch" => app.get_launch_ready(),
                "files" => app.get_files_ready(),
                "players" => app.get_players_ready(),
                "config" => app.get_config_ready(),
                "velocity" => app.get_velocity_ready(),
                _ => app.get_console_booted(),
            })
            .await;
        }
        let before = app.get_active_tab();
        view.invoke_select_tab(if proxy { "config" } else { "velocity" }.into());
        assert_eq!(app.get_active_tab(), before);
        if !mods {
            view.invoke_select_tab("mods".into());
            assert_eq!(app.get_active_tab(), before);
        }
        if proxy {
            view.invoke_select_tab("worlds".into());
            assert_eq!(app.get_active_tab(), before);
        } else {
            view.invoke_select_tab("worlds".into());
            until("routed Worlds ready", || app.get_worlds_ready()).await;
            assert_eq!(app.get_active_tab(), "worlds");
        }
        if mods {
            view.invoke_select_tab("mods".into());
            until("routed installed Mods/Plugins ready", || {
                app.get_mods_ready()
            })
            .await;
            assert_eq!(app.get_active_tab(), "mods");
        }
    }
    servers.invoke_open_server("paper".into());
    view.invoke_select_tab("launch".into());
    until("launch workflow baseline", || app.get_launch_ready()).await;
    let launch = app.global::<LaunchModel>();
    launch.set_max_ram("1536".into());
    launch.invoke_edited();
    view.invoke_select_tab("config".into());
    until("config workflow baseline", || app.get_config_ready()).await;
    let config = app.global::<ConfigModel>();
    config.invoke_quick_edited("motd".into(), "Привет 😀 §aAcceptance".into());
    view.invoke_select_tab("files".into());
    assert!(app.get_config_discard_open());
    // Pending navigation is immutable; this later server request cannot replace Files.
    servers.invoke_open_server("proxy".into());
    config.invoke_cancel_discard();
    assert_eq!(app.get_selected_server(), "paper");
    config.invoke_save();
    until("cross-feature properties save", || !app.get_config_saving()).await;
    assert!(!app.get_config_dirty(), "{}", app.get_config_error());
    assert_eq!(
        props::read_properties(&root.join("paper/server.properties")).unwrap()["motd"],
        "Привет 😀 §aAcceptance"
    );
    view.invoke_select_tab("files".into());
    until("files workflow baseline", || app.get_files_ready()).await;
    let files = app.global::<FilesModel>();
    files.invoke_open_entry("server.properties".into());
    until("real properties editor load", || app.get_editor_ready()).await;
    let editor = app.global::<EditorModel>();
    assert!(editor.get_content().contains("\\uD83D\\uDE00"));
    let edited = format!("{}acceptance=files-saved\n", editor.get_content());
    editor.invoke_edited(edited.into());
    view.invoke_select_tab("worlds".into());
    assert!(app.get_editor_discard_open());
    editor.invoke_cancel_discard();
    editor.invoke_save();
    until("properties through Files saved", || {
        !app.get_editor_saving()
    })
    .await;
    assert!(!app.get_editor_dirty(), "{}", app.get_editor_error());
    editor.invoke_request_close();
    view.invoke_select_tab("config".into());
    until("cached Config ready", || app.get_config_ready()).await;
    // Config owns its snapshot until explicit Reload. A Files save must cause
    // a conflict, not a silent overwrite from this cached baseline.
    config.invoke_quick_edited("motd".into(), "stale Config edit".into());
    config.invoke_save();
    until("cross-editor conflict", || !app.get_config_saving()).await;
    assert!(app.get_config_dirty());
    assert!(app.get_config_error().contains("externally"));
    assert!(fs::read_to_string(root.join("paper/server.properties"))
        .unwrap()
        .contains("acceptance=files-saved"));
    config.invoke_reload();
    assert!(app.get_config_discard_open());
    config.invoke_confirm_discard();
    until("Config explicitly reloads Files bytes", || {
        app.get_config_ready()
    })
    .await;
    assert!(config.get_raw().contains("acceptance=files-saved"));
    view.invoke_select_tab("launch".into());
    assert!(app.get_launch_dirty());
    assert_eq!(launch.get_max_ram(), "1536");
    view.invoke_select_tab("worlds".into());
    until("worlds workflow baseline", || app.get_worlds_ready()).await;
    app.global::<WorldsModel>().invoke_backup("world".into());
    until("workflow backup finished", || !app.get_worlds_busy()).await;
    assert!(
        app.get_worlds_error().is_empty(),
        "{}",
        app.get_worlds_error()
    );
    assert_eq!(fs::read_dir(root.join("paper/backups")).unwrap().count(), 1);
    assert_eq!(
        fs::read(root.join("paper/world/region/canary.mca")).unwrap(),
        b"world bytes"
    );
    view.invoke_select_tab("config".into());
    until("export Config ready", || app.get_config_ready()).await;
    app.global::<ExportModel>().invoke_export("paper".into());
    until("artifact export workflow", || !app.get_export_busy()).await;
    assert_eq!(app.get_export_files(), 1, "{}", app.get_export_error());
    let mut archive =
        zip::ZipArchive::new(fs::File::open(app.get_export_result_path().as_str()).unwrap())
            .unwrap();
    assert_eq!(archive.len(), 2); // index + artifact; no properties/world/secret.
    let mut exported = Vec::new();
    archive
        .by_name("server-overrides/plugins/safe.jar.disabled")
        .unwrap()
        .read_to_end(&mut exported)
        .unwrap();
    assert_eq!(exported, jar_bytes);
    assert_eq!(fs::read(&jar).unwrap(), jar_bytes);
    // New selection intentionally discards Launch (unlike tab switching).
    servers.invoke_open_server("proxy".into());
    assert!(!app.get_launch_dirty());
    view.invoke_select_tab("velocity".into());
    until("native proxy baseline", || app.get_velocity_ready()).await;
    let velocity = app.global::<VelocityModel>();
    velocity.invoke_edit("motd".into(), "Прокси 😀".into());
    view.invoke_back();
    assert!(app.get_velocity_discard_open());
    velocity.invoke_cancel_discard();
    velocity.invoke_save();
    until("native proxy save", || !app.get_velocity_saving()).await;
    assert!(!app.get_velocity_dirty(), "{}", app.get_velocity_error());
    assert_eq!(
        fs::read(root.join("proxy/forwarding.secret")).unwrap(),
        secret
    );
    let toml: toml::Value = fs::read_to_string(root.join("proxy/velocity.toml"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(toml["advanced"]["future"].as_integer(), Some(42));
    assert_eq!(toml["motd"].as_str(), Some("Прокси 😀"));
    // Queue obsolete loads behind a real boundary, then observe only Fabric.
    let held = core.settings.lock().await;
    servers.invoke_open_server("paper".into());
    view.invoke_select_tab("config".into());
    servers.invoke_open_server("fabric".into());
    view.invoke_select_tab("config".into());
    drop(held);
    until("cross-server stale Config isolation", || {
        app.get_config_ready()
    })
    .await;
    assert_eq!(app.get_config_server(), "fabric");
    assert_eq!(config.get_motd(), "old");
    view.invoke_back();
    let settings = app.global::<SettingsModel>();
    settings.invoke_open();
    until("final Settings baseline", || !app.get_settings_loading()).await;
    settings.invoke_select_theme("nord".into());
    settings.invoke_select_language("ru".into());
    assert!(app.get_settings_dirty());
    assert_eq!(app.global::<Theme>().get_theme_id(), "nord");
    settings.invoke_back();
    assert!(settings.get_exit_open());
    settings.invoke_discard_and_leave();
    assert_eq!(app.get_current_screen(), "servers");
    assert_eq!(app.global::<Theme>().get_theme_id(), "kanagawa-paper");
    assert_eq!(settings.get_lang(), "en");
    assert_eq!(fs::read(settings_path).unwrap(), settings_bytes);
    assert_eq!(
        fs::read(temp.path().join("outside-canary")).unwrap(),
        b"outside remains intact"
    );
    for id in ["paper", "fabric", "proxy", "vanilla"] {
        assert!(!root.join(id).join("never-run.jar").exists());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(root.join(id).join("server.json")).unwrap()
            )
            .unwrap(),
            legacy_meta(id, if id == "proxy" { "velocity" } else { id })
        );
    }
    assert!(core.process.running.lock().await.is_empty());
    app.hide().unwrap();
}
