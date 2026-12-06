//! Development-only presentation host. No production run()/controllers/IO.
#[path = "support/gallery.rs"]
mod gallery;
use mc_server_manager_lib::AppWindow;
use slint::ComponentHandle;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() || args.len() > 5 || !gallery::PRESETS.contains(&args[0].as_str()) {
        return Err(format!(
            "Usage: ui_gallery PRESET [en|ru] [kanagawa-paper|kanagawa|zinc|dark|light|midnight|catppuccin|gruvbox|tokyonight|nord] [normal|small] [anchor-eviction]\nPresets: {}",
            gallery::PRESETS.join(", ")
        )
        .into());
    }
    let lang = args.get(1).map(String::as_str).unwrap_or("ru");
    let theme = args.get(2).map(String::as_str).unwrap_or("kanagawa-paper");
    let size = args.get(3).map(String::as_str).unwrap_or("normal");
    if !["en", "ru"].contains(&lang)
        || !gallery::THEMES.contains(&theme)
        || !["normal", "small"].contains(&size)
    {
        return Err("Invalid language/theme/size; use the documented allowlist".into());
    }
    let anchor_fixture = args.get(4).map(String::as_str);
    if anchor_fixture.is_some()
        && (anchor_fixture != Some("anchor-eviction")
            || !["console-reference-long-live", "logs-reference-long"].contains(&args[0].as_str()))
    {
        return Err(
            "anchor-eviction is only valid for console-reference-long-live or logs-reference-long"
                .into(),
        );
    }
    let app = AppWindow::new()?;
    let (ui_font, code_font) = gallery::font_choices_for_preset(&args[0]);
    mc_server_manager_lib::font_view::apply_startup(&app, ui_font, code_font);
    let preset = gallery::fixture_preset(&args[0]);
    // Native checkpoint actions must not replace the user's OS clipboard.
    // Production Copy is exercised with the testing backend's private clipboard.
    app.on_copy_text(|_| {});
    mc_server_manager_lib::shortcuts::install_for_gallery(app.window());
    gallery::wire_view_only(&app);
    gallery::wire_display_names_demo(&app);
    gallery::show(&app, &args[0], lang, theme == "light")?;
    gallery::palette_named(&app, theme);
    if preset == "settings-fonts" {
        gallery::wire_fonts_demo(&app);
    } else if args[0].starts_with("settings") {
        gallery::wire_settings_exit_demo(&app);
    }
    if matches!(preset, "launch-java-reference" | "launch-compact") {
        gallery::wire_java_detect_demo(&app);
    }
    if matches!(
        args[0].as_str(),
        "launch-version" | "launch-confirm" | "launch-applying"
    ) {
        gallery::wire_launch_version_demo(&app);
    }
    if args[0].starts_with("wizard") || args[0] == "import-wizard-review" {
        gallery::wire_wizard_demo(&app);
    }
    if args[0].starts_with("players") {
        gallery::wire_players_demo(&app);
    }
    if args[0].starts_with("config") {
        gallery::wire_config_demo(&app);
    }
    let _plugins_demo = if args[0].starts_with("plugins-reference") {
        Some(gallery::wire_plugins_demo(&app))
    } else {
        None
    };
    if args[0].starts_with("worlds-reference") || args[0].starts_with("backups") {
        gallery::wire_worlds_demo(&app);
        gallery::wire_backups_demo(&app);
    }
    if args[0] == "servers-stopping" {
        gallery::wire_stopping_demo(&app);
    }
    if args[0].starts_with("dashboard-header") {
        gallery::wire_dashboard_demo(&app);
    }
    if args[0].starts_with("files-reference") {
        gallery::wire_files_demo(&app);
    }
    let _editor_analysis = if preset.starts_with("editor-reference") {
        gallery::wire_editor_demo(&app)
    } else {
        None
    };
    let _console_demo = if preset.starts_with("console-reference") && anchor_fixture.is_none() {
        Some(gallery::wire_console_demo(&app, preset.ends_with("live")))
    } else {
        None
    };
    let _console_static =
        if args[0].starts_with("console") && !args[0].starts_with("console-reference") {
            mc_server_manager_lib::console_presentation::connect(&app)
        } else {
            None
        };
    let _logs_demo = if preset.starts_with("logs") && anchor_fixture.is_none() {
        Some(gallery::wire_logs_demo(
            &app,
            args[0] == "logs-reference-live",
        ))
    } else {
        None
    };
    let _anchor_fixture =
        anchor_fixture.map(|_| gallery::wire_anchor_eviction(&app, args[0].starts_with("logs")));
    let (w, h) = if size == "small" {
        (940., 620.)
    } else {
        (1280., 820.)
    };
    app.window().set_size(slint::LogicalSize::new(w, h));
    app.run()?;
    Ok(())
}
