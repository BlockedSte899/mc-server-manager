//! Shared synthetic presentation data for the example and headless tests.
//! No filesystem, settings load, runtime/service/controller, Java or HTTP calls.
use mc_server_manager_lib::*;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

// Generated, opaque screenshot-like color blocks. Local bytes only; use the
// same guarded decode/thumbnail path as production, not a model-count mock.
fn mods_preview_image(theme: usize) -> slint::Image {
    use mc_server_manager_lib::services::server::mods::media;
    let width = 384u32;
    let height = 216u32;
    let rgba: Vec<u8> = (0..height)
        .flat_map(|y| {
            (0..width).flat_map(move |x| {
                let ridge = 94 + (x / 32 % 3) * 9;
                if y < ridge {
                    if theme == 0 {
                        [38, 144, 201, 255]
                    } else {
                        [149, 74, 178, 255]
                    }
                } else if (x / 24 + y / 20) % 2 == 0 {
                    [44, 161, 96, 255]
                } else {
                    [139, 103, 48, 255]
                }
            })
        })
        .collect();
    let mut encoded = vec![];
    let mut writer = png::Encoder::new(&mut encoded, width, height);
    writer.set_color(png::ColorType::Rgba);
    writer.set_depth(png::BitDepth::Eight);
    writer
        .write_header()
        .unwrap()
        .write_image_data(&rgba)
        .unwrap();
    let decoded = media::thumbnail(&encoded, "fixture.png", 512).unwrap();
    slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
        &decoded.rgba,
        decoded.width,
        decoded.height,
    ))
}

fn set_fixture_preview(m: &ModsModel, key: &str, index: usize) {
    m.set_expanded_key(key.into());
    m.set_expanded_index(index as i32);
    m.set_gallery(list(
        (0..6)
            .map(|i| GalleryImage {
                key: format!("{key}:{i}").into(),
                image: mods_preview_image(i % 2),
                ..Default::default()
            })
            .collect(),
    ));
}

pub const THEMES: &[&str] = &[
    "kanagawa-paper",
    "zinc",
    "dark",
    "light",
    "kanagawa",
    "midnight",
    "catppuccin",
    "gruvbox",
    "tokyonight",
    "nord",
];

fn plugin_fixture(
    source: &str,
    query: &str,
    icon: slint::Image,
    long: bool,
) -> ModelRc<ModProject> {
    let query = if query.trim().is_empty() {
        "Community"
    } else {
        query
    };
    list((0..if long { 3 } else { 2 }).map(|i| ModProject {
        source: source.into(), key: format!("{source}:fixture-{i}").into(), project_id: format!("fixture-{i}").into(),
        title: if long { format!("{query} — Длинное название дополнения 日本語 {}", "community ".repeat(5)) } else { format!("{query} {}", if i == 0 { "Essentials" } else { "Tools" }) }.into(),
        description: "Synthetic catalog preview — no network, portal or filesystem. A compact two-line description with deliberately long text for containment checks. Синтетические данные каталога.".into(),
        initial: if i == 0 { "E" } else { "T" }.into(),
        icon: icon.clone(), downloads: if i == 0 { "156.0k" } else { "1.5k" }.into(),
        versions: "1.21.1, 1.21, 1.20.1".into(), server_support: "required".into(), installable: source == "modrinth",
    }).collect())
}

/// Memory-only interaction checkpoint. No production dependencies connected.
#[allow(dead_code)] // Shared fixture module is also imported by unrelated screen tests.
pub fn wire_plugins_demo(app: &AppWindow) -> std::rc::Rc<slint::Timer> {
    use std::{cell::Cell, rc::Rc, time::Duration};
    let timer = Rc::new(slint::Timer::default());
    let revision = Rc::new(Cell::new(0u64));
    app.global::<ModsModel>()
        .set_server_id(app.global::<ServerView>().get_server_id());
    app.global::<ModsModel>().set_viewer_index(-1);
    app.global::<ModsModel>().set_page_count("3".into());
    app.global::<ModsModel>().set_has_next(true);
    let weak = app.as_weak();
    app.global::<ModsModel>()
        .on_installed_query_edited(move |query| {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<ModsModel>();
                m.set_installed_query(query.clone());
                let rows = m.get_installed();
                let mut visible = 0;
                let mut selected = 0;
                for (index, mut row) in rows.iter().enumerate() {
                    row.hidden = !row
                        .name
                        .to_lowercase()
                        .contains(&query.trim().to_lowercase());
                    if row.hidden {
                        row.selected = false;
                    } else {
                        visible += 1;
                    }
                    selected += i32::from(row.selected);
                    rows.set_row_data(index, row);
                }
                m.set_visible_count(visible);
                m.set_selected_count(selected);
            }
        });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_select_visible(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            let rows = m.get_installed();
            let all = rows
                .iter()
                .filter(|row| !row.hidden)
                .all(|row| row.selected);
            let mut count = 0;
            for (index, mut row) in rows.iter().enumerate() {
                row.selected = !row.hidden && !all;
                count += i32::from(row.selected);
                rows.set_row_data(index, row);
            }
            m.set_selected_count(count);
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_change_page(move |page| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            if !(0..3).contains(&page) || m.get_viewer_index() >= 0 {
                return;
            }
            m.set_page_index(page);
            m.set_has_next(page < 2);
            m.set_viewer_index(-1);
            m.set_expanded_key("".into());
            m.set_expanded_index(-1);
            m.set_gallery(list(vec![]));
            let rows = plugin_fixture(
                &m.get_source(),
                &m.get_query(),
                slint::Image::default(),
                false,
            );
            for (index, mut row) in rows.iter().enumerate() {
                row.key = format!("{}:fixture-page-{page}-{index}", m.get_source()).into();
                row.project_id = format!("fixture-page-{page}-{index}").into();
                row.title = format!("Synthetic page {} · {}", page + 1, row.title).into();
                rows.set_row_data(index, row);
            }
            m.set_remote_results(rows);
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_view_image(move |key, index| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            if m.get_expanded_key() == key
                && index >= 0
                && m.get_gallery()
                    .row_data(index as usize)
                    .is_some_and(|row| !row.failed && row.image.size().width > 0)
            {
                m.set_viewer_index(index);
            }
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_close_viewer(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_viewer_index(-1);
        }
    });
    let weak = app.as_weak();
    let toast_revision = Rc::new(Cell::new(0u64));
    app.global::<ToastsModel>().on_push(move |message, kind| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        toast_revision.set(toast_revision.get() + 1);
        let ticket = toast_revision.get();
        let rev = toast_revision.clone();
        app.global::<ToastsModel>()
            .set_items(list(vec![ToastItem { message, kind }]));
        let weak = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(4500), move || {
            if rev.get() == ticket {
                if let Some(app) = weak.upgrade() {
                    app.global::<ToastsModel>().set_items(list(vec![]));
                }
            }
        });
    });
    let icon = {
        let mut p = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(128, 128);
        for (i, pixel) in p.make_mut_slice().iter_mut().enumerate() {
            *pixel = if (i / 128 / 16 + i % 128 / 16) % 2 == 0 {
                slint::Rgba8Pixel::new(39, 160, 114, 255)
            } else {
                slint::Rgba8Pixel::new(25, 75, 100, 255)
            };
        }
        slint::Image::from_rgba8(p)
    };
    if app.global::<ModsModel>().get_remote_results().row_count() > 0 {
        let m = app.global::<ModsModel>();
        m.set_remote_results(plugin_fixture(
            &m.get_source(),
            &m.get_query(),
            icon.clone(),
            m.get_remote_results().row_count() == 3,
        ));
    }
    for action in 0..4 {
        let weak = app.as_weak();
        let timer = timer.clone();
        let rev = revision.clone();
        let icon = icon.clone();
        let search = move |value: SharedString| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            timer.stop();
            rev.set(rev.get() + 1);
            let m = app.global::<ModsModel>();
            if m.get_active_page() != "search" {
                return;
            }
            match action {
                0 => m.set_query(value),
                1 => m.set_source(value),
                2 => m.set_mc_version(value),
                _ => {}
            }
            m.set_page_index(0);
            m.set_has_next(true);
            m.set_page_count("3".into());
            m.set_viewer_index(-1);
            m.set_can_search(!m.get_query().trim().is_empty());
            m.set_searching(true);
            m.set_search_completed(false);
            m.set_remote_results(list(vec![]));
            m.set_expanded_key("".into());
            m.set_expanded_index(-1);
            m.set_gallery(list(vec![]));
            m.set_search_error("".into());
            let generation = rev.get();
            let rev = rev.clone();
            let weak = app.as_weak();
            let icon = icon.clone();
            timer.start(slint::TimerMode::SingleShot,Duration::from_millis(if action == 0 { 300 } else { 1 }),move || {
                if let Some(app) = weak.upgrade() {
                    if generation != rev.get() { return; }
                    let m = app.global::<ModsModel>(); m.set_searching(false);
                    if m.get_source() == "curseforge" { m.set_search_error(if app.global::<SettingsModel>().get_lang() == "ru" { "Для CurseForge нужен API-ключ в настройках. Синтетический пример без сети.".into() } else { "A CurseForge API key is required in Settings. Synthetic example, no network.".into() }); }
                    else { m.set_remote_results(if m.get_query() == "no-results" { list(vec![]) } else { plugin_fixture(&m.get_source(),&m.get_query(),icon.clone(),false) }); m.set_search_completed(true); }
                }
            });
        };
        match action {
            0 => app.global::<ModsModel>().on_query_edited(search),
            1 => app.global::<ModsModel>().on_source_selected(search),
            2 => app.global::<ModsModel>().on_version_selected(search),
            _ => app.global::<ModsModel>().on_search(search),
        }
    }
    let weak = app.as_weak();
    app.global::<ModsModel>().on_dismiss_error(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_error("".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_refresh(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_refreshing(true);
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_millis(750), move || {
                if let Some(app) = weak.upgrade() {
                    app.global::<ModsModel>().set_refreshing(false);
                }
            });
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_expand(move |key| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            if m.get_expanded_key() == key {
                m.set_expanded_key("".into());
                m.set_expanded_index(-1);
                m.set_gallery(list(vec![]));
            } else if let Some(index) = m.get_remote_results().iter().position(|r| r.key == key) {
                set_fixture_preview(&m, &key, index);
            }
        }
    });
    let weak = app.as_weak();
    let stop = timer.clone();
    let rev = revision.clone();
    let resume = Rc::new(Cell::new(false));
    app.global::<ModsModel>().on_select_page(move |page| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            if m.get_active_page() == page || m.get_delete_confirm() {
                return;
            }
            if page == "installed" {
                resume.set(stop.running() || m.get_searching());
                stop.stop();
                rev.set(rev.get() + 1);
                m.set_searching(false);
                m.set_expanded_key("".into());
                m.set_expanded_index(-1);
                m.set_gallery(list(vec![]));
            }
            let search = page == "search";
            m.set_active_page(page);
            if search && (resume.replace(false) || !m.get_search_completed()) {
                m.invoke_search(m.get_source());
            }
        }
    });
    for kind in ["update", "delete", "batch"] {
        let weak = app.as_weak();
        let request = move |arg: SharedString| {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<ModsModel>();
                if m.get_delete_confirm() || m.get_active_page() != "installed" {
                    return;
                }
                let count = if kind == "batch" {
                    m.get_selected_count()
                } else {
                    1
                };
                if count == 0 {
                    return;
                }
                let action = if kind == "batch" {
                    arg.clone()
                } else {
                    kind.into()
                };
                let ru = app.global::<SettingsModel>().get_lang() == "ru";
                m.set_target(if kind == "batch" {
                    format!("{}: {count}", if ru { "Выбрано" } else { "Selected" }).into()
                } else {
                    arg
                });
                m.set_confirm_kind(action);
                m.set_confirm_count(count);
                m.set_confirm_ticket(m.get_confirm_ticket() + 1);
                m.set_delete_confirm(true);
            }
        };
        match kind {
            "update" => app.global::<ModsModel>().on_update(request),
            "delete" => app.global::<ModsModel>().on_request_delete(request),
            _ => app.global::<ModsModel>().on_request_batch(request),
        }
    }
    let weak = app.as_weak();
    app.global::<ModsModel>().on_toggle_selection(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            m.set_selecting(!m.get_selecting());
            m.set_selected_count(0);
            m.set_installed(list(
                m.get_installed()
                    .iter()
                    .map(|mut row| {
                        row.selected = false;
                        row
                    })
                    .collect(),
            ));
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_select_row(move |name| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            let model = m.get_installed();
            for (i, mut row) in model.iter().enumerate() {
                if row.name == name {
                    row.selected = !row.selected;
                    m.set_selected_count(
                        m.get_selected_count() + if row.selected { 1 } else { -1 },
                    );
                    model.set_row_data(i, row);
                    break;
                }
            }
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_cancel(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            m.set_delete_confirm(false);
            m.set_target("".into());
            m.set_confirm_count(0);
            m.set_confirm_kind("".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_confirm_delete(move |ticket| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            if !m.get_delete_confirm() || ticket != m.get_confirm_ticket() {
                return;
            }
            let message = if app.global::<SettingsModel>().get_lang() == "ru" {
                "Синтетическое подтверждение — файлы не затронуты"
            } else {
                "Synthetic confirmation — no files touched"
            };
            m.invoke_cancel();
            app.global::<ToastsModel>()
                .invoke_push(message.into(), "info".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ModsModel>().on_toggle(move |name, enabled| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ModsModel>();
            m.set_installed(list(
                m.get_installed()
                    .iter()
                    .map(|mut r| {
                        if r.name == name {
                            r.enabled = enabled;
                            let base = r.name.strip_suffix(".disabled").unwrap_or(&r.name);
                            r.name = if enabled {
                                base.into()
                            } else {
                                format!("{base}.disabled").into()
                            };
                        }
                        r
                    })
                    .collect(),
            ));
        }
    });
    let weak = app.as_weak();
    let stop = timer.clone();
    let rev = revision;
    app.global::<ModsModel>().on_cancel_work(move || {
        stop.stop();
        rev.set(rev.get() + 1);
        if let Some(app) = weak.upgrade() {
            app.global::<ModsModel>().set_searching(false);
            app.global::<ModsModel>().set_search_completed(false);
        }
    });
    for local in [false, true] {
        let weak = app.as_weak();
        let job = move || {
            if let Some(app) = weak.upgrade() {
                app.global::<ToastsModel>().invoke_push(
                    if local {
                        "Synthetic local-file action only — no portal or filesystem"
                    } else {
                        "Synthetic install action only — no download or filesystem"
                    }
                    .into(),
                    "info".into(),
                );
            }
        };
        if local {
            app.global::<ModsModel>().on_install_local(job);
        } else {
            app.global::<ModsModel>().on_install(move |_| job());
        }
    }
    timer
}

pub const PRESETS: &[&str] = &[
    "servers-empty",
    "servers",
    "servers-reference",
    "servers-reference-stopped",
    "servers-stopping",
    "servers-name",
    "servers-name-error",
    "servers-name-loading",
    "servers-name-saving",
    "dashboard-header",
    "dashboard-header-running",
    "dashboard-header-stopping",
    "dashboard-header-loader",
    "dashboard-header-purpur",
    "dashboard-header-vanilla",
    "dashboard-header-proxy",
    "dashboard-header-long",
    "settings",
    "settings-compact",
    "settings-general",
    "settings-servers",
    "settings-servers-relaxed",
    "settings-java",
    "settings-java-long",
    "settings-interface",
    "settings-fonts",
    "fonts-ui-monocraft",
    "fonts-ui-dejavu",
    "fonts-both-monocraft",
    "fonts-code-monocraft",
    "fonts-logs-monocraft",
    "fonts-editor-monocraft",
    "settings-notifications",
    "settings-custom",
    "settings-search",
    "settings-empty-search",
    "settings-long",
    "settings-loading",
    "settings-saving",
    "settings-error",
    "wizard",
    "wizard-custom",
    "wizard-loader",
    "wizard-custom-loader",
    "wizard-forge",
    "wizard-neoforge",
    "wizard-quilt",
    "wizard-purpur",
    "wizard-velocity",
    "wizard-no-java",
    "wizard-loading",
    "wizard-busy",
    "wizard-error",
    "import",
    "import-summary",
    "import-wizard-review",
    "import-busy",
    "import-error",
    "console",
    "console-hints",
    "console-reference",
    "console-reference-stopped",
    "console-reference-unknown",
    "console-reference-long",
    "console-reference-long-live",
    "console-reference-suggestions",
    "console-reference-severity",
    "console-reference-live",
    "launch-java-reference",
    "console-running",
    "logs",
    "logs-loading",
    "logs-error",
    "logs-reference",
    "logs-reference-live",
    "logs-reference-long",
    "launch",
    "core-change",
    "core-change-uncertain",
    "launch-compact",
    "launch-loading",
    "launch-error",
    "launch-version",
    "launch-confirm",
    "launch-applying",
    "files",
    "files-grid",
    "files-reference",
    "files-reference-grid",
    "files-reference-nested",
    "files-reference-empty",
    "files-reference-loading",
    "files-reference-busy",
    "files-reference-clipboard",
    "files-error",
    "file-new",
    "file-rename",
    "file-delete",
    "file-zip",
    "file-busy",
    "editor",
    "editor-discard",
    "editor-error",
    "editor-reference",
    "editor-reference-properties",
    "editor-reference-json",
    "editor-reference-plain",
    "editor-reference-dirty",
    "editor-reference-large",
    "editor-reference-loading",
    "editor-reference-error",
    "editor-reference-discard",
    "thumbnail-list",
    "thumbnail-grid",
    "thumbnail-fallback",
    "image",
    "image-error",
    "worlds",
    "worlds-empty",
    "worlds-running",
    "worlds-error",
    "worlds-reference",
    "worlds-reference-manage",
    "worlds-reference-dirty",
    "worlds-reference-running",
    "worlds-reference-backups",
    "worlds-reference-search",
    "worlds-reference-preview",
    "worlds-reference-popular",
    "worlds-reference-popular-empty",
    "worlds-reference-popular-loading",
    "worlds-reference-toggle",
    "worlds-reference-restore",
    "backups",
    "backups-many-worlds",
    "backups-many-worlds-running",
    "backups-many-worlds-selected",
    "fonts-launch-monocraft",
    "backups-server",
    "backups-server-restore",
    "backups-server-delete",
    "backups-server-retention",
    "backups-server-empty",
    "backups-server-running",
    "backups-server-restore-warning",
    "backups-server-cleanup-warning",
    "restore",
    "rename-backup",
    "delete-world",
    "datapack-search",
    "datapack-searching",
    "mods",
    "plugins",
    "mods-remote",
    "mods-preview",
    "mods-delete",
    "mods-searching",
    "mods-error",
    "mods-busy",
    "plugins-reference",
    "plugins-reference-empty",
    "plugins-reference-error",
    "plugins-reference-loading",
    "plugins-reference-long",
    "plugins-reference-preview",
    "plugins-reference-popular",
    "plugins-reference-popular-empty",
    "plugins-reference-popular-loading",
    "players",
    "players-proxy",
    "players-running",
    "players-loading",
    "players-reference",
    "players-reference-long",
    "players-reference-empty",
    "players-reference-stopped",
    "players-reference-proxy",
    "players-reference-loading",
    "players-reference-ip-recovery",
    "config",
    "config-raw",
    "config-discard",
    "config-error",
    "config-loading",
    "config-reference",
    "config-reference-long",
    "config-reference-error",
    "config-reference-loading",
    "config-reference-dirty",
    "config-reference-relaxed",
    "velocity",
    "velocity-add",
    "velocity-discard",
    "velocity-loading",
    "toast",
    "shutdown",
    "fallback",
];

pub fn list<T: Clone + 'static>(values: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(values))
}
fn strings(values: &[&str]) -> ModelRc<SharedString> {
    list(values.iter().map(|v| (*v).into()).collect())
}
fn error(lang: &str) -> SharedString {
    if lang == "ru" {
        "Операция не выполнена. Проверьте параметры и повторите. Данные сохранены. "
            .repeat(14)
            .into()
    } else {
        "Operation failed. Check the parameters and try again. Draft values are retained. "
            .repeat(14)
            .into()
    }
}

pub fn palette(app: &AppWindow, light: bool) {
    palette_named(app, if light { "light" } else { "dark" });
}
pub fn palette_named(app: &AppWindow, name: &str) {
    let name = if THEMES.contains(&name) || name == "kanagawa-paper" {
        name
    } else {
        "dark"
    };
    let light = name == "light";
    let dark = [
        (11, 18, 32),
        (17, 26, 46),
        (24, 35, 56),
        (34, 48, 74),
        (42, 58, 88),
        (230, 237, 247),
        (143, 163, 191),
        (39, 201, 133),
        (56, 189, 248),
        (192, 132, 252),
    ];
    let bright = [
        (246, 246, 244),
        (255, 255, 255),
        (255, 255, 255),
        (232, 237, 245),
        (198, 201, 207),
        (32, 33, 36),
        (91, 97, 107),
        (24, 115, 75),
        (40, 91, 181),
        (116, 69, 163),
    ];
    let kanagawa = [
        (31, 31, 40),
        (42, 42, 55),
        (54, 54, 70),
        (63, 63, 77),
        (67, 89, 101),
        (220, 215, 186),
        (200, 192, 147),
        (142, 164, 158),
        (196, 178, 138),
        (147, 138, 169),
    ];
    let builtin = services::theme::supported(name) && name != "custom";
    let colors = if builtin {
        services::theme::palette(&services::settings::Settings {
            theme: name.into(),
            ..Default::default()
        })
        .map(|hex| {
            let n = u32::from_str_radix(&hex[1..], 16).unwrap();
            ((n >> 16) as u8, (n >> 8) as u8, n as u8)
        })
    } else if name == "kanagawa" {
        kanagawa
    } else if light {
        bright
    } else {
        dark
    };
    let identity = if name == "kanagawa" {
        "kanagawa-paper"
    } else if light {
        "custom"
    } else if builtin {
        name
    } else {
        "dark"
    };
    let p = colors.map(|(r, g, b)| slint::Color::from_rgb_u8(r, g, b));
    let t = app.global::<Theme>();
    t.set_theme_id(identity.into());
    app.global::<SettingsModel>().set_theme(identity.into());
    t.set_surface0(p[0]);
    t.set_surface1(p[1]);
    t.set_surface2(p[2]);
    t.set_surface3(p[3]);
    t.set_edge(p[4]);
    t.set_fg(p[5]);
    t.set_fg_dim(p[6]);
    t.set_brand(p[7]);
    t.set_accent(p[8]);
    t.set_magenta(p[9]);
    let h = colors.map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"));
    let s = app.global::<SettingsModel>();
    s.set_custom_surface0(h[0].clone().into());
    s.set_custom_surface1(h[1].clone().into());
    s.set_custom_surface2(h[2].clone().into());
    s.set_custom_surface3(h[3].clone().into());
    s.set_custom_edge(h[4].clone().into());
    s.set_custom_fg(h[5].clone().into());
    s.set_custom_fg_dim(h[6].clone().into());
    s.set_custom_brand(h[7].clone().into());
    s.set_custom_accent(h[8].clone().into());
    s.set_custom_magenta(h[9].clone().into());
}

// A few callbacks permit safe navigation/draft changes in the gallery. All
// destructive/service/network actions remain unconnected (inert callbacks).
pub fn wire_view_only(app: &AppWindow) {
    let weak = app.as_weak();
    app.global::<ServerView>().on_select_tab(move |tab| {
        let app = weak.unwrap();
        app.global::<WorldsModel>()
            .set_backup_dialog(tab == "backups");
        app.global::<ServerView>().invoke_show_tab(tab);
    });
    // Presentation-only captured confirmations. Service callbacks remain inert;
    // production has its own root/epoch/selection-ticket controller.
    let pending = std::rc::Rc::new(std::cell::RefCell::new(None::<(String, SharedString)>));
    let weak = app.as_weak();
    let ticket = pending.clone();
    app.global::<ServerView>().on_request_action(move |kind| {
        let app = weak.unwrap();
        let v = app.global::<ServerView>();
        *ticket.borrow_mut() = Some((kind.to_string(), v.get_server_id()));
        v.set_action_name(v.get_name());
        v.set_action_kind(kind);
        v.set_action_open(true);
    });
    let weak = app.as_weak();
    let ticket = pending.clone();
    app.global::<ServerView>().on_cancel_action(move || {
        *ticket.borrow_mut() = None;
        let app = weak.unwrap();
        app.global::<ServerView>().set_action_kind("".into());
        app.global::<ServerView>().set_action_open(false);
    });
    let weak = app.as_weak();
    app.global::<ServerView>().on_confirm_action(move || {
        let app = weak.unwrap();
        app.global::<ServerView>().set_action_open(false);
        app.global::<ServerView>().set_action_kind("".into());
        if let Some((kind, id)) = pending.borrow_mut().take() {
            match kind.as_str() {
                "kill" => app.global::<ServersModel>().invoke_kill(id),
                "delete" => app.global::<ServersModel>().invoke_delete(id),
                "restart" => app.global::<ServersModel>().invoke_restart(id),
                _ => {}
            }
        }
    });
    let weak = app.as_weak();
    app.global::<SettingsModel>().on_filter(move || {
        let app = weak.unwrap();
        let m = app.global::<SettingsModel>();
        let c = m.get_category();
        let q = m.get_query().trim().to_lowercase();
        let show =
            |id: &str, terms: &str| (c == "all" || c == id) && (q.is_empty() || terms.contains(&q));
        m.set_show_general(show("general", "language english russian язык русский"));
        m.set_show_servers(show(
            "servers",
            "servers directory ram curseforge api icons сервер каталог память ключ",
        ));
        m.set_show_java(show("java", "java jvm override path версия путь"));
        m.set_show_interface(show(
            "interface",
            "theme interface tray scale тема интерфейс трей масштаб",
        ));
        m.set_show_notifications(show(
            "notifications",
            "notifications backup desktop уведомления резерв",
        ));
        m.set_show_fonts(show(
            "fonts",
            "fonts typography monospace шрифт шрифты моноширинный",
        ));
    });
}

#[allow(dead_code)]
pub fn font_choices_for_preset(preset: &str) -> (&'static str, &'static str) {
    match preset {
        "fonts-ui-monocraft" | "settings-long" => ("monocraft", "dejavu"),
        "fonts-ui-dejavu" => ("dejavu", "dejavu"),
        "fonts-both-monocraft" | "fonts-launch-monocraft" => ("monocraft", "monocraft"),
        "fonts-code-monocraft" | "fonts-logs-monocraft" | "fonts-editor-monocraft" => {
            ("system", "monocraft")
        }
        _ => ("system", "dejavu"),
    }
}
pub fn fixture_preset(preset: &str) -> &str {
    match preset {
        "fonts-ui-monocraft" | "fonts-ui-dejavu" | "fonts-both-monocraft" => "settings-fonts",
        "fonts-code-monocraft" => "console-reference",
        "fonts-logs-monocraft" => "logs-reference",
        "fonts-editor-monocraft" => "editor-reference-properties",
        "fonts-launch-monocraft" => "launch-compact",
        _ => preset,
    }
}

/// Font drafts/commit/cancel are memory-only; actual font activation is startup.
#[allow(dead_code)]
pub fn wire_fonts_demo(app: &AppWindow) {
    wire_settings_exit_demo(app);
    let m = app.global::<SettingsModel>();
    let saved = std::rc::Rc::new(std::cell::RefCell::new((
        m.get_ui_font(),
        m.get_code_font(),
    )));
    let weak = app.as_weak();
    m.on_select_font(move |kind, id| {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<SettingsModel>();
        if m.get_exit_open() {
            return;
        }
        match kind.as_str() {
            "ui" if services::fonts::UI_IDS.contains(&id.as_str()) => m.set_ui_font(id),
            "code" if services::fonts::CODE_IDS.contains(&id.as_str()) => m.set_code_font(id),
            _ => return,
        }
        m.set_dirty(true);
    });
    let weak = app.as_weak();
    let baseline = saved.clone();
    m.on_save(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<SettingsModel>();
        *baseline.borrow_mut() = (m.get_ui_font(), m.get_code_font());
        m.set_dirty(false);
    });
    let weak = app.as_weak();
    let baseline = saved.clone();
    m.on_discard_and_leave(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<SettingsModel>();
        let (ui, code) = baseline.borrow().clone();
        m.set_ui_font(ui);
        m.set_code_font(code);
        m.set_dirty(false);
        m.set_exit_open(false);
        app.global::<Nav>().set_current_screen("servers".into());
    });
    let weak = app.as_weak();
    m.on_save_and_leave(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<SettingsModel>();
        *saved.borrow_mut() = (m.get_ui_font(), m.get_code_font());
        m.set_dirty(false);
        m.set_exit_open(false);
        app.global::<Nav>().set_current_screen("servers".into());
    });
}

/// Memory-only catalog controls. Apply/Confirm never installs or writes.
#[allow(dead_code)]
pub fn wire_launch_version_demo(app: &AppWindow) {
    let weak = app.as_weak();
    app.global::<LaunchModel>()
        .on_select_version(move |version| {
            let app = weak.unwrap();
            let m = app.global::<LaunchModel>();
            if m.get_applying() {
                return;
            }
            m.set_picked_version(version);
            m.set_picked_loader("".into());
            m.set_confirm_open(false);
        });
    let weak = app.as_weak();
    app.global::<LaunchModel>().on_select_loader(move |loader| {
        let app = weak.unwrap();
        if !app.global::<LaunchModel>().get_applying() {
            app.global::<LaunchModel>().set_picked_loader(loader);
            app.global::<LaunchModel>().set_confirm_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<LaunchModel>().on_cancel(move || {
        let app = weak.unwrap();
        let m = app.global::<LaunchModel>();
        if !m.get_applying() {
            m.set_version_open(false);
            m.set_confirm_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<LaunchModel>().on_request_apply(move || {
        let app = weak.unwrap();
        let m = app.global::<LaunchModel>();
        if !m.get_applying()
            && !m.get_picked_version().is_empty()
            && (!m.get_needs_loader() || !m.get_picked_loader().is_empty())
        {
            m.set_confirm_open(true);
        }
    });
    app.global::<LaunchModel>().on_confirm(|| {
        eprintln!(
            "VIEW-ONLY version confirmation: no download, installer, metadata or server operation"
        );
    });
}

/// Only the explicit scan action publishes synthetic rows.
#[allow(dead_code)]
pub fn wire_java_detect_demo(app: &AppWindow) {
    let m = app.global::<LaunchModel>();
    m.set_java_installs(ModelRc::default());
    let weak = app.as_weak();
    m.on_rescan_java(move || {
        let app = weak.unwrap();
        let m = app.global::<LaunchModel>();
        if m.get_scanning() {
            return;
        }
        let repeat = m.get_java_scanned();
        let rows = list(
            (0..18)
                .map(|i| JavaInstallItem {
                    major: [25, 21, 17, 8][i % 4],
                    vendor: ["Eclipse Temurin", "Amazon Corretto", "Microsoft", "OpenJDK"][i % 4]
                        .into(),
                    source: ["JAVA_HOME", "PATH", "System", "SDKMAN"][i % 4].into(),
                    path: format!(
                        "/synthetic-only/jdks/{}/{i:02}/bin/java",
                        if repeat { "refreshed" } else { "runtime" }
                    )
                    .into(),
                })
                .collect(),
        );
        let publish = move |app: &AppWindow| {
            let m = app.global::<LaunchModel>();
            m.set_java_installs(rows);
            m.set_java_scanned(true);
            m.set_scanning(false);
        };
        if repeat {
            // Give the GUI checkpoint time to Shift+Tab from Close to an old
            // Choose while retaining the exact rows until the fake reply.
            m.set_scanning(true);
            let weak = app.as_weak();
            slint::Timer::single_shot(std::time::Duration::from_secs(10), move || {
                if let Some(app) = weak.upgrade() {
                    publish(&app);
                }
            });
        } else {
            publish(&app);
        }
    });
    let weak = app.as_weak();
    m.on_choose_detected_java(move |path, _| {
        let app = weak.unwrap();
        let m = app.global::<LaunchModel>();
        m.set_java_choice("manual".into());
        m.set_java_path(path.clone());
        m.set_resolved_path(path.clone());
        m.set_command(format!("\"{path}\" -Xms1024M -Xmx4096M -jar server.jar nogui").into());
        m.set_dirty(true);
        true
    });
}

/// Screen-local callbacks only. No persistence, desktop or picker hooks.
#[allow(dead_code)]
pub fn wire_settings_exit_demo(app: &AppWindow) {
    let m = app.global::<SettingsModel>();
    let weak = app.as_weak();
    m.on_back(move || {
        let app = weak.unwrap();
        let m = app.global::<SettingsModel>();
        if m.get_dirty() {
            m.set_exit_open(true);
            m.set_exit_request(m.get_exit_request().wrapping_add(1));
        } else {
            app.global::<Nav>().set_current_screen("servers".into());
        }
    });
    let weak = app.as_weak();
    m.on_stay(move || weak.unwrap().global::<SettingsModel>().set_exit_open(false));
    let leave = {
        let weak = app.as_weak();
        move || {
            let app = weak.unwrap();
            app.global::<Nav>().set_current_screen("servers".into());
            app.global::<SettingsModel>().set_exit_open(false);
            app.global::<SettingsModel>().set_dirty(false);
        }
    };
    m.on_discard_and_leave(leave.clone());
    m.on_save_and_leave(leave);
    let weak = app.as_weak();
    m.on_select_theme(move |id| {
        let app = weak.unwrap();
        palette_named(&app, &id);
        app.global::<SettingsModel>().set_theme(id);
        app.global::<SettingsModel>().set_dirty(true);
    });
    let weak = app.as_weak();
    m.on_edited(move || weak.unwrap().global::<SettingsModel>().set_dirty(true));
    let weak = app.as_weak();
    m.on_save(move || weak.unwrap().global::<SettingsModel>().set_dirty(false));
    let weak = app.as_weak();
    m.on_select_language(move |lang| {
        let app = weak.unwrap();
        let _ = slint::select_bundled_translation(&lang);
        app.global::<SettingsModel>().set_lang(lang);
        app.global::<SettingsModel>().set_dirty(true);
    });
}

/// Memory-only card modal; never a production metadata transaction.
#[allow(dead_code)]
pub fn wire_display_names_demo(app: &AppWindow) {
    let weak = app.as_weak();
    app.global::<ServersModel>().on_rename(move |id| {
        let app = weak.unwrap();
        let m = app.global::<ServersModel>();
        if m.get_rename_open() || m.get_items().iter().filter(|r| r.id == id).count() != 1 {
            return;
        }
        if let Some(row) = m.get_items().iter().find(|r| r.id == id) {
            m.set_rename_id(id);
            m.set_rename_draft(row.name.clone());
            m.set_rename_original(row.name);
            m.set_rename_loading(false);
            m.set_rename_ready(true);
            m.set_rename_saving(false);
            m.set_rename_error("".into());
            m.set_rename_open(true);
        }
    });
    let weak = app.as_weak();
    app.global::<ServersModel>().on_cancel_name(move || {
        let app = weak.unwrap();
        if !app.global::<ServersModel>().get_rename_saving() {
            app.global::<ServersModel>().set_rename_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<ServersModel>().on_save_name(move || {
        let app = weak.unwrap();
        let m = app.global::<ServersModel>();
        if !m.get_rename_open()
            || !m.get_rename_ready()
            || m.get_rename_loading()
            || m.get_rename_saving()
        {
            return;
        }
        match services::server::display_name::validate(&m.get_rename_draft()) {
            Ok(name) => {
                let id = m.get_rename_id();
                let original = m.get_rename_original();
                let revision = app.global::<Nav>().get_screen_revision();
                m.set_rename_saving(true);
                m.set_rename_error("".into());
                let weak = app.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(250), move || {
                    let Some(app) = weak.upgrade() else { return };
                    let m = app.global::<ServersModel>();
                    m.set_rename_saving(false);
                    if !m.get_rename_open()
                        || m.get_rename_id() != id
                        || app.global::<Nav>().get_screen_revision() != revision
                    {
                        return;
                    }
                    let rows = m.get_items();
                    if rows.iter().filter(|r| r.id == id).count() != 1
                        || !rows.iter().any(|r| r.id == id && r.name == original)
                    {
                        m.set_rename_error("Synthetic card changed; close and retry".into());
                        return;
                    }
                    m.set_items(list(
                        m.get_items()
                            .iter()
                            .map(|mut r| {
                                if r.id == m.get_rename_id() {
                                    r.name = name.clone().into();
                                    r.name_initial = name
                                        .chars()
                                        .next()
                                        .map(|c| c.to_uppercase().to_string())
                                        .unwrap_or_else(|| "?".into())
                                        .into();
                                }
                                r
                            })
                            .collect(),
                    ));
                    m.set_rename_open(false);
                });
            }
            Err(e) => m.set_rename_error(e.into()),
        }
    });
}

/// Wizard checkpoint only: canned catalogs and memory-only job/cancellation.
/// No production controller, IO, Java process, downloader or external URL.
#[allow(dead_code)]
pub fn wire_wizard_demo(app: &AppWindow) {
    use std::{cell::Cell, rc::Rc, time::Duration};
    let revision = Rc::new(Cell::new(0u64));
    let versions_revision = Rc::new(Cell::new(0u64));
    let version_edit = Rc::new(Cell::new(0u64));
    let loader_edit = Rc::new(Cell::new(0u64));
    let catalog_requests = Rc::new(Cell::new(0u32));
    let weak = app.as_weak();
    app.global::<WizardModel>().on_pick_import(move || {
        let app = weak.unwrap();
        let m = app.global::<ImportModel>();
        m.set_from_wizard(true);
        m.set_ready(true);
        m.set_accept_eula(false);
        m.set_summary("".into());
        app.global::<Nav>().set_current_screen("import".into());
    });
    let weak = app.as_weak();
    app.global::<ImportModel>().on_back(move || {
        let app = weak.unwrap();
        app.global::<Nav>().set_current_screen("wizard".into());
    });
    let weak = app.as_weak();
    let rev = revision.clone();
    let versions = versions_revision.clone();
    app.global::<WizardModel>().on_core_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WizardModel>();
            if m.get_busy() || m.get_core() == value {
                return;
            }
            rev.set(rev.get() + 1);
            versions.set(versions.get() + 1);
            m.set_core(value);
            m.set_custom_version_open(false);
            m.set_custom_loader_open(false);
            m.set_mc_version("".into());
            m.set_loader_version("".into());
            m.set_versions(strings(&[]));
            m.set_loaders(strings(&[]));
            m.set_loading_versions(false);
            m.set_loading_loaders(false);
            m.set_error("".into());
            m.invoke_load_versions();
        }
    });
    let weak = app.as_weak();
    let rev = revision.clone();
    let edits = version_edit.clone();
    app.global::<WizardModel>().on_version_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WizardModel>();
            if m.get_busy() {
                return;
            }
            if m.get_mc_version() == value {
                return;
            }
            rev.set(rev.get() + 1);
            edits.set(edits.get() + 1);
            m.set_mc_version(value);
            m.set_loader_version("".into());
            m.set_loaders(strings(&[]));
            m.set_loading_loaders(false);
            if !m.get_java_touched() {
                m.set_java_major(
                    (if m.get_mc_version().starts_with("26") {
                        "25"
                    } else if m.get_mc_version() == "1.20.4" {
                        "17"
                    } else {
                        "21"
                    })
                    .into(),
                );
            }
            m.set_error("".into());
            if matches!(
                m.get_core().as_str(),
                "fabric" | "quilt" | "forge" | "neoforge"
            ) && !m.get_mc_version().is_empty()
            {
                m.invoke_load_loaders();
            }
        }
    });
    let weak = app.as_weak();
    let edits = loader_edit.clone();
    app.global::<WizardModel>().on_loader_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            if !app.global::<WizardModel>().get_busy() {
                edits.set(edits.get() + 1);
                app.global::<WizardModel>().set_loader_version(value);
            }
        }
    });
    let weak = app.as_weak();
    app.global::<WizardModel>().on_java_edited(move |value| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WizardModel>();
            if !m.get_busy() {
                m.set_java_major(value);
                m.set_java_touched(true);
            }
        }
    });
    let weak = app.as_weak();
    app.global::<WizardModel>()
        .on_snapshots_edited(move |value| {
            if let Some(app) = weak.upgrade() {
                if !app.global::<WizardModel>().get_busy() {
                    app.global::<WizardModel>().set_include_snapshots(value);
                    app.global::<WizardModel>().set_loading_versions(false);
                    app.global::<WizardModel>().invoke_load_versions();
                }
            }
        });
    for loaders in [false, true] {
        let weak = app.as_weak();
        let rev = if loaders {
            revision.clone()
        } else {
            versions_revision.clone()
        };
        let edits = if loaders {
            loader_edit.clone()
        } else {
            version_edit.clone()
        };
        let count = catalog_requests.clone();
        let load = move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let m = app.global::<WizardModel>();
            if m.get_busy()
                || if loaders {
                    m.get_loading_loaders()
                } else {
                    m.get_loading_versions()
                }
            {
                return;
            }
            if loaders {
                m.set_loading_loaders(true);
            } else {
                rev.set(rev.get() + 1);
                m.set_loading_versions(true);
                count.set(count.get() + 1);
                m.set_stage(
                    format!(
                        "Synthetic entry/manual version catalog requests: {}",
                        count.get()
                    )
                    .into(),
                );
            }
            let generation = rev.get();
            let edit = edits.get();
            let edits = edits.clone();
            let snapshots = m.get_include_snapshots();
            let rev = rev.clone();
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_millis(600), move || {
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<WizardModel>();
                    if generation != rev.get() || m.get_busy() {
                        return;
                    }
                    if loaders {
                        m.set_loaders(match m.get_core().as_str() {
                            "forge" => strings(&["52.0.1", "52.0.0"]),
                            "neoforge" => strings(&["21.1.1", "21.1.0"]),
                            "quilt" => strings(&["0.27.0", "0.26.0"]),
                            _ => strings(&["0.16.10", "0.16.9"]),
                        });
                        m.set_loading_loaders(false);
                        if edits.get() == edit && m.get_loader_version().is_empty() {
                            if let Some(first) = m.get_loaders().row_data(0) {
                                m.set_loader_version(first);
                            }
                        }
                    } else {
                        m.set_versions(if m.get_core() == "velocity" {
                            strings(&["3.4.0", "3.3.0"])
                        } else if snapshots {
                            strings(&["26.1-snapshot", "1.21.1", "1.20.4"])
                        } else {
                            strings(&["1.21.1", "1.20.4"])
                        });
                        m.set_loading_versions(false);
                        if edits.get() == edit && m.get_mc_version().is_empty() {
                            if let Some(first) = m.get_versions().row_data(0) {
                                m.invoke_version_edited(first);
                            }
                        }
                    }
                }
            });
        };
        if loaders {
            app.global::<WizardModel>().on_load_loaders(load);
        } else {
            app.global::<WizardModel>().on_load_versions(load);
        }
    }
    // Canned entry/core/version catalogs; no production service or HTTP.
    let m = app.global::<WizardModel>();
    if !m.get_busy() && !m.get_loading_versions() && m.get_error().is_empty() {
        m.invoke_load_versions();
    }
    let weak = app.as_weak();
    let rev = revision.clone();
    let versions = versions_revision.clone();
    app.global::<WizardModel>().on_submit(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WizardModel>();
            if m.get_busy() || !m.get_ready() {
                return;
            }
            if !m.get_accept_eula() {
                m.set_error(
                    "Synthetic preview: accept the Minecraft EULA first. / Сначала примите EULA."
                        .into(),
                );
                return;
            }
            m.set_error("".into());
            rev.set(rev.get() + 1);
            versions.set(versions.get() + 1);
            m.set_loading_versions(false);
            m.set_loading_loaders(false);
            m.set_stage("Synthetic preview only / Только демонстрация".into());
            m.set_percent(42);
            m.set_indeterminate(false);
            m.set_busy(true);
        }
    });
    let weak = app.as_weak();
    app.global::<WizardModel>().on_cancel_job(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WizardModel>();
            if !m.get_busy() || m.get_cancelling() {
                return;
            }
            m.set_cancelling(true);
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_millis(700), move || {
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<WizardModel>();
                    m.set_busy(false);
                    m.set_cancelling(false);
                    m.set_stage("".into());
                }
            });
        }
    });
    let weak = app.as_weak();
    app.global::<WizardModel>().on_back(move || {
        if let Some(app) = weak.upgrade() {
            if !app.global::<WizardModel>().get_busy() {
                app.global::<Nav>().set_current_screen("servers".into());
            }
        }
    });
}

/// Explicitly opt-in development presentation, never called by production or
/// other presets. Only changes synthetic rows; no IO/process/service callback.
#[allow(dead_code)] // Shared fixture module: only the explicit demo host/test opts in.
pub fn wire_stopping_demo(app: &AppWindow) {
    for (stop, state) in [(true, "stopping"), (false, "starting")] {
        let weak = app.as_weak();
        let update = move |id: SharedString| {
            let app = weak.unwrap();
            let rows = app.global::<ServersModel>().get_items();
            for i in 0..rows.row_count() {
                let mut row = rows.row_data(i).unwrap();
                if row.id == id {
                    row.status = state.into();
                    rows.set_row_data(i, row);
                    break;
                }
            }
            eprintln!("VIEW-ONLY fixture {id}: {state}; no process/IO operation");
        };
        if stop {
            app.global::<ServersModel>().on_stop(update);
        } else {
            app.global::<ServersModel>().on_start(update);
        }
    }
}

#[allow(dead_code)] // Opt-in CLI/new-header regression only, no services or IO.
pub fn wire_dashboard_demo(app: &AppWindow) {
    for (start, state) in [(true, "starting"), (false, "stopping")] {
        let weak = app.as_weak();
        let update = move |id: SharedString| {
            let app = weak.unwrap();
            let view = app.global::<ServerView>();
            if view.get_server_id() == id {
                view.set_status(state.into());
            }
            eprintln!("VIEW-ONLY dashboard {id}: {state}; no process/IO");
        };
        if start {
            app.global::<ServersModel>().on_start(update);
        } else {
            app.global::<ServersModel>().on_stop(update);
        }
    }
}

fn files_reference_entries() -> Vec<FileItem> {
    [
        "bundler",
        "logs",
        "plugins",
        "world",
        "world_nether",
        "world_the_end",
        "banned-ips.json",
        "banned-players.json",
        "bukkit.yml",
        "commands.yml",
        "craftbukkit-1.20.4.jar",
        "eula.txt",
        "help.yml",
        "ops.json",
        "permissions.yml",
        "server.json",
    ]
    .iter()
    .enumerate()
    .map(|(i, name)| {
        let raw = "2026-10-20T16:47:15.123Z";
        let (en, ru) = mc_server_manager_lib::file_presentation::modified_labels(raw);
        FileItem {
            name: (*name).into(),
            relative_path: (*name).into(),
            is_dir: i < 6,
            size_text: if i < 6 {
                "—".into()
            } else {
                format!("{} B", (i + 1) * 128).into()
            },
            modified: raw.into(),
            modified_text: en.into(),
            modified_text_ru: ru.into(),
            selected: false,
            thumbnail: slint::Image::default(),
            has_thumbnail: false,
        }
    })
    .collect()
}

fn files_demo_path(app: &AppWindow, path: &str) {
    let m = app.global::<FilesModel>();
    m.set_path(path.into());
    let mut partial = String::new();
    m.set_breadcrumbs(list(
        path.split('/')
            .filter(|s| !s.is_empty())
            .map(|name| {
                if !partial.is_empty() {
                    partial.push('/');
                }
                partial.push_str(name);
                Breadcrumb {
                    name: name.into(),
                    path: partial.clone().into(),
                }
            })
            .collect(),
    ));
    if path.is_empty() {
        m.set_entries(list(files_reference_entries()));
    } else {
        let mut rows = files_reference_entries();
        rows.truncate(4);
        rows[0].name =
            "community configuration with a deliberately long descriptive filename.properties"
                .into();
        rows[0].is_dir = false;
        for row in &mut rows {
            row.relative_path = format!("{path}/{}", row.name).into();
        }
        m.set_entries(list(rows));
    }
    m.set_selected_count(0);
    m.set_can_unzip(false);
}

/// Explicit opt-in UI preview: synthetic model updates ONLY, no service/IO.
#[allow(dead_code)]
pub fn wire_files_demo(app: &AppWindow) {
    let weak = app.as_weak();
    app.global::<FilesModel>()
        .on_set_view(move |view| weak.unwrap().global::<FilesModel>().set_view(view));
    let weak = app.as_weak();
    app.global::<FilesModel>().on_select(move |name, additive| {
        let app = weak.unwrap();
        let m = app.global::<FilesModel>();
        let rows = m.get_entries();
        let was = rows.iter().any(|row| row.name == name && row.selected);
        for (i, mut row) in rows.iter().enumerate() {
            row.selected = if row.name == name {
                !was
            } else {
                (additive || was) && row.selected
            };
            rows.set_row_data(i, row);
        }
        m.set_selected_count(rows.iter().filter(|r| r.selected).count() as i32);
    });
    let weak = app.as_weak();
    app.global::<FilesModel>().on_select_all(move || {
        let app = weak.unwrap();
        let m = app.global::<FilesModel>();
        let rows = m.get_entries();
        let select = m.get_selected_count() != rows.row_count() as i32;
        for (i, mut row) in rows.iter().enumerate() {
            row.selected = select;
            rows.set_row_data(i, row);
        }
        m.set_selected_count(if select { rows.row_count() as i32 } else { 0 });
    });
    let sort = |app: &AppWindow| {
        let m = app.global::<FilesModel>();
        let mut rows = m.get_entries().iter().collect::<Vec<_>>();
        rows.sort_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let order = match m.get_sort_key().as_str() {
                    "modified" => a.modified.cmp(&b.modified),
                    "size" => {
                        let size = |s: &slint::SharedString| {
                            s.strip_suffix(" B")
                                .and_then(|s| s.parse::<u64>().ok())
                                .unwrap_or(0)
                        };
                        size(&a.size_text).cmp(&size(&b.size_text))
                    }
                    _ => a.name.cmp(&b.name),
                };
                if m.get_sort_desc() {
                    order.reverse()
                } else {
                    order
                }
            })
        });
        m.set_entries(list(rows));
    };
    let weak = app.as_weak();
    app.global::<FilesModel>().on_sort(move |key| {
        let app = weak.unwrap();
        app.global::<FilesModel>().set_sort_key(key);
        sort(&app);
    });
    let weak = app.as_weak();
    app.global::<FilesModel>().on_toggle_sort(move || {
        let app = weak.unwrap();
        let m = app.global::<FilesModel>();
        m.set_sort_desc(!m.get_sort_desc());
        sort(&app);
    });
    let weak = app.as_weak();
    app.global::<FilesModel>()
        .on_navigate(move |path| files_demo_path(&weak.unwrap(), &path));
    let weak = app.as_weak();
    app.global::<FilesModel>().on_up(move || {
        let app = weak.unwrap();
        let path = app.global::<FilesModel>().get_path().to_string();
        files_demo_path(&app, path.rsplit_once('/').map(|(p, _)| p).unwrap_or(""));
    });
    let weak = app.as_weak();
    app.global::<FilesModel>().on_open_entry(move |name| {
        let app = weak.unwrap();
        let m = app.global::<FilesModel>();
        if m.get_entries().iter().any(|r| r.name == name && r.is_dir) {
            let path = if m.get_path().is_empty() {
                name.to_string()
            } else {
                format!("{}/{}", m.get_path(), name)
            };
            files_demo_path(&app, &path);
        } else {
            eprintln!("VIEW-ONLY open {name}: inert, no file/IO");
        }
    });
    for cut in [false, true] {
        let weak = app.as_weak();
        let clip = move || {
            let app = weak.unwrap();
            let m = app.global::<FilesModel>();
            m.set_clipboard_count(m.get_selected_count());
            m.set_clipboard_mode(if cut { "cut" } else { "copy" }.into());
        };
        if cut {
            app.global::<FilesModel>().on_cut(clip);
        } else {
            app.global::<FilesModel>().on_copy(clip);
        }
    }
    let weak = app.as_weak();
    app.global::<FilesModel>().on_clear_clipboard(move || {
        let app = weak.unwrap();
        app.global::<FilesModel>().set_clipboard_count(0);
        app.global::<FilesModel>().set_clipboard_mode("".into());
    });
    macro_rules! dialog {
        ($callback:ident,$kind:literal) => {{
            let weak = app.as_weak();
            app.global::<FilesModel>().$callback(move || {
                weak.unwrap()
                    .global::<FilesModel>()
                    .set_dialog($kind.into())
            });
        }};
    }
    dialog!(on_new_file, "new-file");
    dialog!(on_new_folder, "new-folder");
    dialog!(on_rename, "rename");
    dialog!(on_delete, "delete");
    dialog!(on_zip, "zip");
    let weak = app.as_weak();
    app.global::<FilesModel>()
        .on_cancel(move || weak.unwrap().global::<FilesModel>().set_dialog("".into()));
    // confirm/paste/upload/unzip/open-folder remain INERT. No OS picker/process.
}

/// View-only editor backend: real native history lives in CodeEditor. Save only
/// rebases the synthetic baseline, never filesystem; same pure analysis worker.
#[allow(dead_code)]
pub fn wire_editor_demo(app: &AppWindow) -> Option<editor_analysis::AnalysisHandle> {
    let handle = editor_analysis::connect(app);
    let weak = app.as_weak();
    app.global::<EditorModel>().on_edited(move |text| {
        let app = weak.unwrap();
        let m = app.global::<EditorModel>();
        if !m.get_ready() || m.get_loading() || m.get_discard_open() {
            return;
        }
        if m.get_content() != text {
            m.set_content(text.clone());
        }
        m.set_dirty(text != m.get_saved_content());
        m.set_line_count(text.bytes().filter(|b| *b == b'\n').count() as i32 + 1);
        m.invoke_analyze();
    });
    let weak = app.as_weak();
    app.global::<EditorModel>().on_save(move || {
        let app = weak.unwrap();
        let m = app.global::<EditorModel>();
        if m.get_ready() && !m.get_loading() && !m.get_saving() && !m.get_discard_open() {
            m.set_saved_content(m.get_content());
            m.set_dirty(false);
            m.invoke_analyze();
            eprintln!("VIEW-ONLY editor Save: baseline only, no filesystem");
        }
    });
    let weak = app.as_weak();
    app.global::<EditorModel>().on_request_close(move || {
        let app = weak.unwrap();
        let m = app.global::<EditorModel>();
        if m.get_dirty() {
            m.set_discard_open(true);
        } else {
            m.set_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<EditorModel>().on_cancel_discard(move || {
        weak.unwrap()
            .global::<EditorModel>()
            .set_discard_open(false)
    });
    let weak = app.as_weak();
    app.global::<EditorModel>().on_confirm_discard(move || {
        let app = weak.unwrap();
        let m = app.global::<EditorModel>();
        m.set_discard_open(false);
        m.set_open(false);
        m.set_ready(false);
        m.invoke_analyze();
    });
    app.global::<EditorModel>().invoke_analyze();
    handle
}

#[allow(dead_code)]
pub struct ConsoleDemo {
    _presentation: Option<console_presentation::Presentation>,
    _timer: slint::Timer,
}
#[allow(dead_code)]
pub fn wire_console_demo(app: &AppWindow, live: bool) -> ConsoleDemo {
    use std::{cell::RefCell, rc::Rc};
    let history = Rc::new(RefCell::new(services::console::History::default()));
    let source = Rc::new(RefCell::new(
        app.global::<ConsoleModel>()
            .get_lines()
            .iter()
            .collect::<Vec<_>>(),
    ));
    let identities = Rc::new(RefCell::new(
        (0..source.borrow().len())
            .map(|i| SharedString::from(format!("demo-{i}")))
            .collect::<Vec<_>>(),
    ));
    app.global::<ConsoleModel>()
        .set_source_row_ids(list(identities.borrow().clone()));
    let weak = app.as_weak();
    app.global::<ConsoleModel>().on_input_edited(move |text| {
        let app = weak.unwrap();
        demo_command(&app, text, true);
    });
    let weak = app.as_weak();
    app.global::<ConsoleModel>()
        .on_accept_suggestion(move |index| {
            let app = weak.unwrap();
            if let Some(row) = app
                .global::<ConsoleModel>()
                .get_suggestions()
                .row_data(index.max(0) as usize)
            {
                demo_command(&app, format!("{} ", row.name).into(), false);
            }
        });
    let weak = app.as_weak();
    app.global::<ConsoleModel>().on_dismiss_hints(move || {
        weak.unwrap()
            .global::<ConsoleModel>()
            .set_hints_visible(false)
    });
    for up in [true, false] {
        let weak = app.as_weak();
        let history = history.clone();
        let callback = move || {
            let app = weak.unwrap();
            let text = if up {
                history
                    .borrow_mut()
                    .up(app.global::<ConsoleModel>().get_command().as_str())
            } else {
                history.borrow_mut().down()
            };
            demo_command(&app, text.into(), false);
        };
        if up {
            app.global::<ConsoleModel>().on_history_up(callback);
        } else {
            app.global::<ConsoleModel>().on_history_down(callback);
        }
    }
    for delta in [-1, 1] {
        let weak = app.as_weak();
        let callback = move || {
            let app = weak.unwrap();
            let m = app.global::<ConsoleModel>();
            let count = m.get_suggestions().row_count() as i32;
            if count > 0 {
                m.set_suggestion_index((m.get_suggestion_index() + delta).rem_euclid(count));
            }
        };
        if delta < 0 {
            app.global::<ConsoleModel>().on_suggest_previous(callback);
        } else {
            app.global::<ConsoleModel>().on_suggest_next(callback);
        }
    }
    let weak = app.as_weak();
    app.global::<ConsoleModel>().on_send(move || {
        let app = weak.unwrap();
        let text = app.global::<ConsoleModel>().get_command().to_string();
        if !text.trim().is_empty() {
            history.borrow_mut().record(text);
            demo_command(&app, "".into(), false);
            eprintln!("VIEW-ONLY console Send: recorded synthetic history, no process IO");
        }
    });
    let weak = app.as_weak();
    let rows = source.clone();
    let ids = identities.clone();
    app.global::<ConsoleModel>().on_search(move |query| {
        let app = weak.unwrap();
        app.global::<ConsoleModel>().set_query(query.clone());
        app.global::<ConsoleModel>().invoke_reset_output();
        let q = query.to_lowercase();
        app.global::<ConsoleModel>().set_source_row_ids(list(
            rows.borrow()
                .iter()
                .zip(ids.borrow().iter())
                .filter(|(s, _)| s.to_lowercase().contains(&q))
                .map(|(_, id)| id.clone())
                .collect::<Vec<_>>(),
        ));
        app.global::<ConsoleModel>().set_lines(list(
            rows.borrow()
                .iter()
                .filter(|s| s.to_lowercase().contains(&q))
                .cloned()
                .collect::<Vec<_>>(),
        ));
        app.global::<ConsoleModel>().invoke_present();
    });
    let weak = app.as_weak();
    let rows = source.clone();
    let ids = identities.clone();
    app.global::<ConsoleModel>().on_clear(move || {
        rows.borrow_mut().clear();
        ids.borrow_mut().clear();
        let app = weak.unwrap();
        let m = app.global::<ConsoleModel>();
        m.set_lines(Default::default());
        m.set_source_lines(Default::default());
        m.set_source_row_ids(Default::default());
        m.set_line_count(0);
        m.invoke_reset_output();
    });
    let timer = slint::Timer::default();
    if live {
        let weak = app.as_weak();
        // Independent of the capped ring length, including while paused.
        let mut next_record = app.global::<ConsoleModel>().get_line_count() as u64;
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || {
                let app = weak.unwrap();
                let m = app.global::<ConsoleModel>();
                let mut rows = source.borrow_mut();
                let mut ids = identities.borrow_mut();
                ids.push(format!("demo-{next_record}").into());
                rows.push(format!("[main/INFO]: Synthetic live record {next_record} — Ω").into());
                next_record += 1;
                if rows.len() > 8000 {
                    rows.remove(0);
                    ids.remove(0);
                }
                m.set_line_count(rows.len() as i32);
                m.set_source_lines(list(rows.clone()));
                let q = m.get_query().to_lowercase();
                m.set_source_row_ids(list(
                    rows.iter()
                        .zip(ids.iter())
                        .filter(|(s, _)| s.to_lowercase().contains(&q))
                        .map(|(_, id)| id.clone())
                        .collect::<Vec<_>>(),
                ));
                m.set_lines(list(
                    rows.iter()
                        .filter(|s| s.to_lowercase().contains(&q))
                        .cloned()
                        .collect::<Vec<_>>(),
                ));
                m.invoke_present();
            },
        );
    }
    ConsoleDemo {
        _presentation: console_presentation::connect(app),
        _timer: timer,
    }
}
fn demo_command(app: &AppWindow, text: SharedString, show: bool) {
    let m = app.global::<ConsoleModel>();
    m.set_command_bytes(text.len() as i32);
    let rows = services::console::suggestions(&text)
        .into_iter()
        .map(|(name, hint)| CommandSuggestion {
            name: name.into(),
            hint: hint.into(),
        })
        .collect::<Vec<_>>();
    m.set_hints_visible(show && !rows.is_empty());
    m.set_suggestion_index(0);
    m.set_suggestions(list(rows));
    m.set_command(text);
}

pub fn show(app: &AppWindow, preset: &str, lang: &str, light: bool) -> Result<(), String> {
    if !PRESETS.contains(&preset) || !["ru", "en"].contains(&lang) {
        return Err("Unknown gallery preset/language".into());
    }
    let preset = fixture_preset(preset);
    slint::select_bundled_translation(lang).map_err(|e| e.to_string())?;
    // Reset the route draft before selecting the scene. Native gallery runs
    // select exactly one preset; headless reuse resets the tested viewports.
    app.global::<Nav>()
        .set_current_screen("gallery-reset".into());
    palette(app, light);
    app.global::<ToastsModel>().set_items(list(vec![]));
    app.global::<ServersModel>().set_rename_open(false);
    app.global::<ServersModel>().set_rename_loading(false);
    app.global::<ServersModel>().set_rename_ready(false);
    app.global::<ServersModel>().set_rename_saving(false);
    app.global::<ServersModel>().set_rename_error("".into());
    app.global::<ServerBackupsModel>()
        .set_restore_warning("".into());
    app.global::<DesktopModel>().set_quitting(false);
    app.global::<DesktopModel>().set_notifications_enabled(true);
    let view = app.global::<ServerView>();
    view.set_server_id("gallery-only".into());
    view.set_name("Community server — Исследования 日本語 🧱".into());
    view.set_status("stopped".into());
    let stats = app.global::<ConsoleStats>();
    stats.set_limit("—".into());
    stats.set_uptime("—".into());
    stats.set_players("—".into());
    stats.set_server_ram("—".into());
    stats.set_system_ram("—".into());
    stats.set_server_cpu("—".into());
    stats.set_system_cpu("—".into());
    stats.set_server_ram_percent(0.);
    stats.set_system_ram_percent(0.);
    stats.set_server_cpu_percent(0.);
    stats.set_system_cpu_percent(0.);
    let console = app.global::<ConsoleModel>();
    console.set_display_text("".into());
    console.set_display_count(0);
    console.set_display_tones(Default::default());
    console.set_pages(Default::default());
    console.set_visual_rows(0);
    console.set_frozen_source(Default::default());
    console.set_command_bytes(0);
    view.set_action_open(false);
    view.set_action_kind("".into());
    view.set_action_name("".into());
    view.set_is_proxy(false);
    view.set_type_resolved(false);
    view.set_mods_available(true);
    view.set_uses_plugins(false);
    view.set_active_tab("console".into());
    let settings = app.global::<SettingsModel>();
    app.global::<CoreChangeModel>().set_open(false);
    settings.set_ui_font(app.global::<Typography>().get_ui_id());
    settings.set_code_font(app.global::<Typography>().get_code_id());
    settings.set_font_licenses(services::fonts::licenses().into());
    settings.set_show_fonts(false);
    settings.set_loading(false);
    settings.set_saving(false);
    settings.set_error("".into());
    settings.set_dirty(true);
    settings.set_lang(lang.into());
    settings.set_require_64px_server_icons(!preset.ends_with("-relaxed"));
    settings.set_committed_require_64px_server_icons(!preset.ends_with("-relaxed"));
    settings.set_theme(if light { "custom" } else { "dark" }.into());
    settings.set_query("".into());
    settings.set_category("all".into());
    settings.set_ui_scale("100".into());
    settings.set_override_major("21".into());
    settings.set_show_general(true);
    settings.set_show_servers(true);
    settings.set_show_java(true);
    settings.set_show_interface(true);
    settings.set_show_notifications(true);
    settings.set_servers_dir("/synthetic-only/community/servers/long directory name".into());
    settings.set_api_key("".into());
    settings.set_override_path("/synthetic-only/java/bin/java".into());
    settings.set_autostart_known(true);
    settings.set_java_installs(list(vec![JavaInstallItem {
        major: 21,
        path: "/synthetic-only/Java 21/bin/java".into(),
        vendor: "Fixture JVM".into(),
        source: "gallery".into(),
    }]));
    settings.set_java_overrides(list(vec![JavaOverrideItem {
        major: "25".into(),
        path: "/synthetic-only/Java 25/bin/java".into(),
    }]));
    let wizard = app.global::<WizardModel>();
    wizard.set_ready(true);
    wizard.set_core("paper".into());
    wizard.set_name("Community — Сервер 日本語 🧱".into());
    wizard.set_mc_version("1.21.1-custom-offline".into());
    wizard.set_loader_version("0.16.10".into());
    wizard.set_java_major("21".into());
    wizard.set_java_touched(false);
    wizard.set_custom_version_open(preset == "wizard-custom");
    wizard.set_custom_loader_open(preset == "wizard-custom-loader");
    wizard.set_manual_java_open(false);
    wizard.set_min_ram("2048".into());
    wizard.set_max_ram("4096".into());
    wizard.set_accept_eula(false);
    wizard.set_busy(false);
    wizard.set_cancelling(false);
    wizard.set_error("".into());
    wizard.set_loading_java(false);
    wizard.set_import_picking(false);
    wizard.set_loading_versions(false);
    wizard.set_loading_loaders(false);
    wizard.set_javas(strings(&["8", "17", "21", "25"]));
    wizard.set_versions(strings(&[]));
    wizard.set_loaders(strings(&[]));
    let import = app.global::<ImportModel>();
    import.set_from_wizard(preset == "import-wizard-review");
    import.set_ready(true);
    import.set_busy(false);
    import.set_cancelling(false);
    import.set_error("".into());
    import.set_inspecting(false);
    import.set_picking(false);
    import.set_warnings(strings(&[]));
    import.set_summary("".into());
    import.set_path("/synthetic-only/packs/Community exploration — 日本語.mrpack".into());
    import.set_name("Community pack".into());
    import.set_min_ram("2048".into());
    import.set_max_ram("4096".into());
    import.set_accept_eula(false);
    let export = app.global::<ExportModel>();
    export.set_busy(false);
    export.set_error("".into());
    export.set_result_name("community (2).mrpack".into());
    export.set_result_path("/synthetic-only/exports/community (2).mrpack".into());
    export.set_files(12);
    export.set_warnings(strings(&[]));
    let launch = app.global::<LaunchModel>();
    launch.set_server_id(view.get_server_id());
    launch.set_ready(true);
    launch.set_loading(false);
    launch.set_saving(false);
    launch.set_dirty(false);
    launch.set_watchdog(false);
    launch.set_preset("auto".into());
    launch.set_args("".into());
    launch.set_resolved_path("".into());
    launch.set_error("".into());
    launch.set_preview_error("".into());
    launch.set_version_error("".into());
    launch.set_version_open(false);
    launch.set_custom_version_open(false);
    launch.set_confirm_open(false);
    launch.set_applying(false);
    launch.set_java_major(21);
    launch.set_java_installs(settings.get_java_installs());
    launch.set_java_path("/synthetic-only/Java 21/bin/java".into());
    launch.set_current_version("1.21.1".into());
    launch.set_current_loader("0.16.10".into());
    launch.set_picked_version("1.21.4".into());
    launch.set_picked_loader("0.16.10".into());
    launch.set_needs_loader(true);
    launch.set_command(
        "\"/synthetic-only/Java 21/bin/java\" -Xms2048M -Xmx4096M -jar server.jar nogui".into(),
    );
    launch.set_schedule(list(vec![ScheduleItem {
        day: "every".into(),
        hour: "09".into(),
        minute: "30".into(),
        action: "start".into(),
    }]));
    launch.set_versions(strings(&["1.21.4", "1.21.1"]));
    launch.set_loaders(strings(&["0.16.10", "0.16.9"]));
    let files = app.global::<FilesModel>();
    files.set_server_id("gallery-only".into());
    files.set_sort_key("name".into());
    files.set_sort_desc(false);
    files.set_dragging(false);
    files.set_ready(true);
    files.set_loading(false);
    files.set_busy(false);
    files.set_picking(false);
    files.set_error("".into());
    files.set_dialog("".into());
    files.set_dialog_error("".into());
    files.set_path("plugins/community configuration".into());
    files.set_breadcrumbs(list(vec![
        Breadcrumb {
            name: "plugins".into(),
            path: "plugins".into(),
        },
        Breadcrumb {
            name: "community configuration".into(),
            path: "plugins/community configuration".into(),
        },
    ]));
    files.set_view("list".into());
    files.set_selected_count(1);
    files.set_can_unzip(true);
    files.set_clipboard_count(2);
    files.set_clipboard_mode("copy".into());
    files.set_entries(list(
        (0..8)
            .map(|i| {
                let raw = "2026-11-06T09:30:00Z";
                let (en, ru) = mc_server_manager_lib::file_presentation::modified_labels(raw);
                FileItem {
                    name: format!("community-config-{i}.properties").into(),
                    relative_path: format!("plugins/community-config-{i}.properties").into(),
                    size_text: "12 KiB".into(),
                    modified: raw.into(),
                    modified_text: en.into(),
                    modified_text_ru: ru.into(),
                    selected: i == 0,
                    ..Default::default()
                }
            })
            .collect(),
    ));
    let editor = app.global::<EditorModel>();
    editor.set_open(false);
    editor.set_discard_open(false);
    editor.set_ready(true);
    editor.set_loading(false);
    editor.set_saving(false);
    editor.set_error("".into());
    editor.set_dirty(true);
    editor.set_changed_count(0);
    editor.set_added_count(0);
    editor.set_deleted_count(0);
    editor.set_analysis_pending(false);
    editor.set_diff_approximate(false);
    editor.set_name("community.properties".into());
    editor.set_path("plugins/community/community.properties".into());
    editor.set_content("# Synthetic gallery content only\nmotd=Community — 日本語\nmax-players=40\nonline-mode=true\n".into());
    editor.set_saved_content(editor.get_content());
    editor.set_line_count(5); // trailing LF is the fifth editable logical line
    let image = app.global::<ImageViewerModel>();
    image.set_open(false);
    image.set_loading(false);
    image.set_error("".into());
    image.set_name("synthetic-checker.png".into());
    image.set_size("64 × 64".into());
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(64, 64);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let on = (i / 64 / 8 + i % 64 / 8) % 2 == 0;
        *pixel = if on {
            slint::Rgba8Pixel::new(40, 91, 181, 255)
        } else {
            slint::Rgba8Pixel::new(230, 237, 247, 255)
        };
    }
    image.set_image(slint::Image::from_rgba8(pixels));
    let worlds = app.global::<WorldsModel>();
    worlds.set_ready(true);
    worlds.set_loading(false);
    worlds.set_busy(false);
    worlds.set_picking(false);
    worlds.set_installing(false);
    worlds.set_error("".into());
    worlds.set_settings_loading(false);
    worlds.set_settings_error("".into());
    worlds.set_backup_dialog(false);
    worlds.set_auto_ready(true);
    worlds.set_auto_loading(false);
    worlds.set_auto_selected(false);
    worlds.set_mr_dialog(false);
    worlds.set_search_completed(false);
    worlds.set_search_source("modrinth".into());
    worlds.set_search_version("1.21.4".into());
    worlds.set_search_versions(strings(&["1.21.4", "1.20.4", ""]));
    worlds.set_mr_query("".into());
    worlds.set_expanded_project("".into());
    worlds.set_gallery(list(vec![]));
    worlds.set_confirm_kind("".into());
    worlds.set_confirm_error("".into());
    worlds.set_auto_error("".into());
    worlds.set_mr_error("".into());
    worlds.set_mr_searching(false);
    worlds.set_selected_world("community_world".into());
    worlds.set_worlds(list(vec![WorldItem {
        name: "community_world".into(),
        size_text: "1.8 GiB".into(),
        modified: "2026-11-06 09:30".into(),
        selected: true,
        has_backup: true,
    }]));
    worlds.set_seed("123456789".into());
    worlds.set_difficulty("normal".into());
    worlds.set_settings_ready(true);
    worlds.set_gamerules(list(vec![GameruleItem {
        name: "keepInventory".into(),
        value: "true".into(),
        boolean_rule: true,
        editable: true,
        dirty: false,
    }]));
    worlds.set_datapacks(list(vec![DatapackItem {
        name: "community-pack.zip".into(),
        enabled: true,
        kind: "zip".into(),
    }]));
    worlds.set_backups(list(vec![BackupItem {
        name: "community — safe fixture backup.zip".into(),
    }]));
    worlds.set_backup_count(1);
    worlds.set_restore_target("community_world".into());
    worlds.set_mr_results(list(vec![DatapackProject {
        project_id: "fixture-only".into(),
        title: "Community exploration".into(),
        description: "A synthetic datapack description. No catalog is contacted.".into(),
        downloads: "12 400".into(),
        ..Default::default()
    }]));
    let mods = app.global::<ModsModel>();
    mods.set_ready(true);
    mods.set_installed_snapshot(true);
    mods.set_loading(false);
    mods.set_busy(false);
    mods.set_picking(false);
    mods.set_error("".into());
    mods.set_search_error("".into());
    mods.set_searching(false);
    mods.set_search_completed(false);
    mods.set_gallery_loading(false);
    mods.set_gallery_error("".into());
    mods.set_delete_confirm(false);
    mods.set_expanded_key("".into());
    mods.set_progress("".into());
    mods.set_is_plugins(false);
    mods.set_source("modrinth".into());
    mods.set_can_search(true);
    mods.set_query("".into());
    mods.set_mc_version("1.21.1".into());
    mods.set_mc_versions(strings(&["1.21.1", "", "1.21.2", "1.20.1"]));
    mods.set_versions_loading(false);
    mods.set_versions_error("".into());
    mods.set_folder("mods".into());
    mods.set_active_page("installed".into());
    mods.set_selecting(false);
    mods.set_selected_count(0);
    mods.set_expanded_index(-1);
    mods.set_confirm_kind("".into());
    mods.set_confirm_count(0);
    mods.set_remote_results(list(vec![]));
    mods.set_installed(list(vec![
        InstalledMod {
            name: "community-exploration-1.21.1.jar".into(),
            display_name: "community-exploration-1.21.1".into(),
            initial: "C".into(),
            enabled: true,
            size_text: "1.2 MiB".into(),
            modified: "2026-11-06 09:30".into(),
            ..Default::default()
        },
        InstalledMod {
            name: "optional-community-tools.jar.disabled".into(),
            display_name: "optional-community-tools".into(),
            initial: "O".into(),
            enabled: false,
            size_text: "512 KiB".into(),
            ..Default::default()
        },
    ]));
    let players = app.global::<PlayersModel>();
    players.set_ready(true);
    players.set_loading(false);
    players.set_busy(false);
    players.set_error("".into());
    players.set_is_proxy(false);
    players.set_active_page("online".into());
    players.set_page_index(0);
    players.set_picker_open(false);
    players.set_picker_query("".into());
    players.set_picker_index(0);
    players.set_whitelist_name("".into());
    players.set_op_name("".into());
    players.set_ban_target("".into());
    players.set_ip_target("".into());
    players.set_refreshing(false);
    players.set_online(list(vec![OnlinePlayer {
        name: "CommunityPlayer".into(),
        placeholder: true,
        ..Default::default()
    }]));
    players.set_max_online(40);
    players.set_whitelist(strings(&["CommunityPlayer"]));
    players.set_ops(strings(&["CommunityAdmin"]));
    players.set_banned(strings(&["FixturePlayer"]));
    players.set_banned_ips(strings(&["192.0.2.10"]));
    let config = app.global::<ConfigModel>();
    config.set_has_icon(false);
    config.set_icon(Default::default());
    config.set_ready(true);
    config.set_loading(false);
    config.set_saving(false);
    config.set_picking(false);
    config.set_icon_choosing(false);
    config.set_icon_status("".into());
    config.set_icon_path_open(false);
    config.set_icon_path("".into());
    config.set_error("".into());
    config.set_discard_open(false);
    config.set_raw_mode(false);
    config.set_dirty(true);
    config.set_motd_editable(true);
    config.set_quick_valid(true);
    config.set_motd("Welcome to &bCommunity".into());
    config.set_preview("Welcome to Community".into());
    config.set_raw("motd=Community\nserver-port=25565\nonline-mode=true\nmax-players=40".into());
    config.set_quick(list(vec![
        QuickProperty {
            key: "server-port".into(),
            value: "25565".into(),
            boolean: false,
            editable: true,
        },
        QuickProperty {
            key: "max-players".into(),
            value: "40".into(),
            boolean: false,
            editable: true,
        },
        QuickProperty {
            key: "online-mode".into(),
            value: "true".into(),
            boolean: true,
            editable: true,
        },
    ]));
    if preset.starts_with("config") {
        config_fixture(app, CONFIG_FIXTURE);
    }
    let velocity = app.global::<VelocityModel>();
    velocity.set_ready(true);
    velocity.set_loading(false);
    velocity.set_saving(false);
    velocity.set_error("".into());
    velocity.set_discard_open(false);
    velocity.set_add_dialog(false);
    velocity.set_native_format(true);
    velocity.set_bind("[::]:25577".into());
    velocity.set_motd("Community proxy".into());
    velocity.set_show_max_players("100".into());
    velocity.set_has_secret(false);
    velocity.set_secret("".into());
    velocity.set_servers(list(vec![VelocityBackend {
        key: "community_lobby".into(),
        address: "127.0.0.1:25565".into(),
        enabled: true,
    }]));
    velocity.set_candidates(list(vec![VelocityCandidate {
        id: "gallery-only".into(),
        name: "Community lobby".into(),
        address: "127.0.0.1:25565".into(),
    }]));
    app.global::<ConsoleModel>().set_lines(strings(&[
        "[09:30:00 INFO] Synthetic UI gallery — no server is running",
        "[09:30:01 INFO] 日本語 / Русский / English",
        "[09:30:02 INFO] Ready for presentation review",
    ]));
    app.global::<ConsoleModel>().set_line_count(3);
    app.global::<ConsoleModel>()
        .set_source_lines(app.global::<ConsoleModel>().get_lines());
    app.global::<ConsoleModel>()
        .set_source_server(app.global::<ServerView>().get_server_id());
    app.global::<ConsoleModel>().set_hints_visible(false);
    app.global::<LogsModel>()
        .set_lines(app.global::<ConsoleModel>().get_lines());
    app.global::<LogsModel>().set_loading(false);
    app.global::<LogsModel>()
        .set_path("/synthetic-only/logs/latest.log".into());
    app.global::<LogsModel>().set_total_lines("600".into());
    app.global::<LogsModel>().set_error("".into());
    app.global::<LogsModel>()
        .set_source_server(app.global::<ServerView>().get_server_id());
    app.global::<LogsModel>()
        .set_source_lines(app.global::<LogsModel>().get_lines());
    let tab = match preset {
        "worlds-reference-backups"
        | "worlds-reference-restore"
        | "backups"
        | "restore"
        | "rename-backup" => "backups",
        p if p.starts_with("backups-") => "backups",
        "launch-java-reference" => "launch",
        p if p.starts_with("thumbnail-") => "files",
        p if p.starts_with("launch") || p.starts_with("core-change") => "launch",
        p if p.starts_with("file") || p.starts_with("editor") || p.starts_with("image") => "files",
        p if p.starts_with("world")
            || [
                "backups",
                "restore",
                "rename-backup",
                "delete-world",
                "datapack-search",
                "datapack-searching",
            ]
            .contains(&p) =>
        {
            "worlds"
        }
        p if p.starts_with("mods") || p.starts_with("plugins") => "mods",
        p if p.starts_with("players") => "players",
        p if p.starts_with("config") => "config",
        p if p.starts_with("velocity") => "velocity",
        p if p.starts_with("logs") => "logs",
        _ => "console",
    };
    view.set_active_tab(tab.into());
    if preset.starts_with("core-change") {
        let m = app.global::<CoreChangeModel>();
        m.set_open(true);
        m.set_loading(false);
        m.set_busy(false);
        m.set_current("".into()); // Filled from the actual dashboard identity below.
        m.set_target("purpur".into());
        m.set_minecraft("1.21.1".into());
        m.set_acknowledged(false);
        m.set_external_acknowledged(false);
        m.set_error("".into());
        m.set_details("".into());
        m.set_restoring(false);
        m.set_can_restore(false);
        m.set_applied(preset.ends_with("uncertain"));
        m.set_uncertain(preset.ends_with("uncertain"));
        m.set_cancellation_late(false);
        m.set_generation(
            if preset.ends_with("uncertain") {
                "synthetic-history-not-on-disk"
            } else {
                ""
            }
            .into(),
        );
        let weak = app.as_weak();
        m.on_cancel(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<CoreChangeModel>().set_open(false);
            }
        });
        let weak = app.as_weak();
        m.on_select_core(move |id| {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<CoreChangeModel>();
                if ["paper", "purpur"].contains(&id.as_str()) {
                    m.set_target(id);
                    m.set_acknowledged(false);
                    m.set_external_acknowledged(false);
                }
            }
        });
        let weak = app.as_weak();
        m.on_confirm(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<CoreChangeModel>().set_error(
                    "Gallery presentation only: no files, downloads or core changes are performed."
                        .into(),
                );
            }
        });
    }
    let screen = if preset.starts_with("servers")
        || preset == "toast"
        || matches!(
            preset,
            "backups-server-restore-warning" | "backups-server-cleanup-warning"
        ) {
        "servers"
    } else if preset.starts_with("settings") {
        "settings"
    } else if preset.starts_with("wizard") {
        "wizard"
    } else if preset.starts_with("import") {
        "import"
    } else if preset == "fallback" {
        "gallery-unknown-route"
    } else {
        "server"
    };
    app.global::<ServersModel>()
        .set_items(if preset == "servers-empty" {
            list(vec![])
        } else {
            list(
                ["stopped", "running", "starting", "stopping"]
                    .iter()
                    .enumerate()
                    .map(|(i, status)| ServerItem {
                        id: format!("gallery-{i}").into(),
                        name: format!("Community {i} — Мир исследований 日本語").into(),
                        name_initial: "C".into(),
                        status: (*status).into(),
                        core: "paper".into(),
                        mc_version: "1.21.1".into(),
                        players_online: 12,
                        cpu_percent: 8.,
                        mem_used_mib: 1024,
                        mem_max_mib: 4096,
                        ..Default::default()
                    })
                    .collect(),
            )
        });
    if preset.starts_with("settings-") && preset != "settings-compact" {
        let category = preset
            .trim_start_matches("settings-")
            .trim_end_matches("-relaxed")
            .trim_end_matches("-long");
        settings.set_category(category.into());
        settings.set_show_general(category == "general");
        settings.set_show_servers(category == "servers");
        settings.set_show_java(category == "java");
        settings.set_show_interface(category == "interface" || category == "custom");
        settings.set_show_notifications(category == "notifications");
        settings.set_show_fonts(category == "fonts");
        if ["loading", "saving", "error", "search"].contains(&category) {
            settings.set_show_servers(true);
        }
    }
    match preset {
        "settings-java-long" => settings.set_java_installs(list(
            (0..24)
                .map(|i| JavaInstallItem {
                    major: [25, 21, 17, 8][i % 4],
                    vendor: "Synthetic Temurin / длинное имя поставщика".into(),
                    source: "Fixture only".into(),
                    path: format!(
                        "/synthetic-only/{i:02}/{}/bin/java",
                        "long directory/".repeat(12)
                    )
                    .into(),
                })
                .collect(),
        )),
        "console-running" | "players-running" | "worlds-running" => {
            view.set_status("running".into())
        }
        "players-loading" => {
            players.set_loading(true);
            players.set_ready(false);
        }
        "logs-loading" => app.global::<LogsModel>().set_loading(true),
        "logs-error" => app.global::<LogsModel>().set_error(error(lang)),
        "config-loading" => {
            config.set_loading(true);
            config.set_ready(false);
        }
        "velocity-loading" => {
            view.set_is_proxy(true);
            velocity.set_loading(true);
            velocity.set_ready(false);
        }
        "settings-loading" => settings.set_loading(true),
        "settings-saving" => settings.set_saving(true),
        "settings-error" => settings.set_error(error(lang)),
        "settings-search" => {
            settings.set_category("all".into());
            settings.set_query("java".into());
            settings.invoke_filter();
        }
        "settings-empty-search" => {
            settings.set_query("zz-no-results".into());
            settings.set_category("all".into());
            settings.invoke_filter();
        }
        "settings-long" => {
            settings.set_category("all".into());
            settings.set_servers_dir(
                format!("/synthetic-only/{}", "длинный каталог/".repeat(16)).into(),
            );
            settings.invoke_filter();
        }
        "settings-custom" => settings.set_theme("custom".into()),
        "settings-compact" => settings.set_api_key("SYNTHETIC-NOT-A-REAL-API-KEY".into()),
        "wizard-loader" | "wizard-custom-loader" => wizard.set_core("fabric".into()),
        "wizard-forge" => wizard.set_core("forge".into()),
        "wizard-neoforge" => wizard.set_core("neoforge".into()),
        "wizard-quilt" => wizard.set_core("quilt".into()),
        "wizard-purpur" => wizard.set_core("purpur".into()),
        "wizard-velocity" => wizard.set_core("velocity".into()),
        "wizard-no-java" => wizard.set_javas(strings(&[])),
        "wizard-loading" => {
            wizard.set_core("fabric".into());
            wizard.set_loading_java(true);
            wizard.set_loading_versions(true);
            wizard.set_loading_loaders(true);
        }
        "wizard-busy" => {
            wizard.set_busy(true);
            wizard.set_cancelling(true);
            wizard.set_stage("Synthetic pending operation".into());
        }
        "wizard-error" => wizard.set_error(
            format!(
                "{}\n{}\nEND / КОНЕЦ",
                error(lang),
                "Synthetic catalog failure. Введите точную версию вручную. ".repeat(24)
            )
            .into(),
        ),
        "import-summary" => {
            import.set_summary("Modrinth · Fabric 1.21.1 / 0.16.10 · 12 files".into());
            import.set_warnings(strings(&["Synthetic optional file warning"]));
        }
        "import-busy" => {
            import.set_busy(true);
            import.set_stage("Synthetic pending operation".into());
        }
        "import-error" => import.set_error(error(lang)),
        "console-hints" => {
            app.global::<ConsoleModel>().set_hints_visible(true);
            app.global::<ConsoleModel>().set_suggestions(list(vec![
                CommandSuggestion {
                    name: "help".into(),
                    hint: "Synthetic suggestion".into(),
                },
                CommandSuggestion {
                    name: "list".into(),
                    hint: "Synthetic suggestion".into(),
                },
            ]));
        }
        "launch-loading" => launch.set_loading(true),
        "launch-error" => launch.set_error(error(lang)),
        "launch-compact" => {
            launch.set_dirty(true);
            launch.set_watchdog(true);
            launch.set_preset("custom".into());
            launch.set_args("-XX:+UseG1GC -XX:MaxGCPauseMillis=120".into());
            launch.set_resolved_path(launch.get_java_path());
            launch.set_command(format!(
                "\"/synthetic-only/Java 21/bin/java\" -Xms2048M -Xmx4096M {} -Dfixture.not-a-real-path={} -jar server.jar nogui",
                launch.get_args(),
                "synthetic-segment-".repeat(160)
            ).into());
            launch.set_schedule(list(
                [
                    ("every", "09", "30", "start"),
                    ("fri", "23", "45", "stop"),
                    ("sun", "12", "00", "start"),
                ]
                .into_iter()
                .map(|(day, hour, minute, action)| ScheduleItem {
                    day: day.into(),
                    hour: hour.into(),
                    minute: minute.into(),
                    action: action.into(),
                })
                .collect(),
            ));
        }
        "launch-version" => launch.set_version_open(true),
        "launch-confirm" => {
            launch.set_version_open(true);
            launch.set_confirm_open(true);
        }
        "launch-applying" => {
            launch.set_version_open(true);
            launch.set_applying(true);
            launch.set_stage("Synthetic pending operation".into());
        }
        "files-grid" => files.set_view("grid".into()),
        "files-error" => files.set_error(error(lang)),
        "file-new" => files.set_dialog("new-file".into()),
        "file-rename" => {
            files.set_dialog("rename".into());
            files.set_dialog_name("community.properties".into());
        }
        "file-delete" => files.set_dialog("delete".into()),
        "file-zip" => files.set_dialog("zip".into()),
        "file-busy" => {
            files.set_dialog("zip".into());
            files.set_busy(true);
        }
        "editor" => editor.set_open(true),
        "editor-discard" => {
            editor.set_open(true);
            editor.set_discard_open(true);
        }
        "editor-error" => {
            editor.set_open(true);
            editor.set_ready(false);
            editor.set_error(error(lang));
        }
        "image" => image.set_open(true),
        "image-error" => {
            image.set_open(true);
            image.set_error(error(lang));
        }
        "worlds-empty" => {
            worlds.set_worlds(list(vec![]));
            worlds.set_selected_world("".into());
        }
        "worlds-error" => worlds.set_settings_error(error(lang)),
        "backups" => worlds.set_backup_dialog(true),
        "restore" => {
            worlds.set_backup_dialog(true);
            worlds.set_confirm_kind("restore".into());
            worlds.set_confirm_target("community backup.zip → community_world".into());
        }
        "rename-backup" => {
            worlds.set_backup_dialog(true);
            worlds.set_confirm_kind("rename-backup".into());
            worlds.set_rename_name("community backup.zip".into());
        }
        "delete-world" => {
            worlds.set_confirm_kind("delete-world".into());
            worlds.set_confirm_target("community_world".into());
        }
        "datapack-search" => {
            worlds.set_mr_dialog(true);
            worlds.set_mr_query("community".into());
            worlds.set_search_completed(true);
        }
        "datapack-searching" => {
            worlds.set_mr_dialog(true);
            worlds.set_mr_searching(true);
        }
        "plugins" => {
            mods.set_is_plugins(true);
            view.set_uses_plugins(true);
        }
        p if p.starts_with("plugins-reference") => {
            mods.set_is_plugins(true);
            mods.set_folder("plugins".into());
            view.set_uses_plugins(true);
            mods.set_query("community".into());
            mods.set_remote_results(plugin_fixture(
                "modrinth",
                "community",
                image.get_image(),
                p.ends_with("long") || p.ends_with("preview"),
            ));
            mods.set_search_completed(p.ends_with("long") || p.ends_with("preview"));
            if p == "plugins-reference" {
                mods.set_query("".into());
                mods.set_can_search(false);
                mods.set_remote_results(list(vec![]));
            }
            if p.starts_with("plugins-reference-popular") {
                mods.set_active_page("search".into());
                mods.set_query("".into());
                mods.set_can_search(false);
                mods.set_search_completed(!p.ends_with("loading"));
                if p.ends_with("loading") || p.ends_with("empty") {
                    mods.set_remote_results(list(vec![]));
                }
            }
            if p.ends_with("preview") {
                mods.set_active_page("search".into());
                set_fixture_preview(&mods, "modrinth:fixture-0", 0);
            }
            if p.ends_with("empty") {
                mods.set_query("".into());
                mods.set_can_search(false);
                mods.set_remote_results(list(vec![]));
                mods.set_installed(list(vec![]));
            }
            if p.ends_with("error") {
                mods.set_active_page("search".into());
                mods.set_remote_results(list(vec![]));
                mods.set_search_error(if lang == "ru" {
                    "Синтетическая ошибка каталога. Измените запрос, чтобы повторить поиск.".into()
                } else {
                    "Synthetic catalog error. Edit the query to retry.".into()
                });
            }
            if p.ends_with("loading") {
                mods.set_active_page("search".into());
                mods.set_searching(true);
                mods.set_remote_results(list(vec![]));
            }
        }
        "mods-remote" | "mods-preview" | "mods-searching" => {
            mods.set_active_page("search".into());
            mods.set_query("community".into());
            mods.set_remote_results(list(vec![ModProject {
                key: "modrinth:fixture".into(),
                source: "modrinth".into(),
                project_id: "fixture".into(),
                title: "Community exploration".into(),
                description: "Synthetic catalog item — no network request".into(),
                versions: "1.21.1".into(),
                server_support: "required".into(),
                installable: true,
                ..Default::default()
            }]));
            if preset == "mods-preview" {
                let mut rows = mods.get_remote_results().iter().collect::<Vec<_>>();
                rows.extend((1..7).map(|i| ModProject {
                    key: format!("modrinth:fixture-{i}").into(),
                    source: "modrinth".into(),
                    title: format!("Fixture {i}").into(),
                    ..Default::default()
                }));
                mods.set_remote_results(list(rows));
                set_fixture_preview(&mods, "modrinth:fixture", 0);
            }
            if preset == "mods-searching" {
                mods.set_searching(true);
            }
        }
        "mods-delete" => {
            mods.set_delete_confirm(true);
            mods.set_confirm_kind("delete".into());
            mods.set_confirm_count(1);
            mods.set_target("community-exploration-1.21.1.jar".into());
        }
        "mods-error" => mods.set_error(error(lang)),
        "mods-busy" => {
            mods.set_busy(true);
            mods.set_progress("Synthetic pending operation".into());
        }
        "players-proxy" => {
            view.set_is_proxy(true);
            players.set_is_proxy(true);
            players.set_command("velocity list".into());
            players.set_can_send(true);
        }
        "config-raw" => config.set_raw_mode(true),
        "config-discard" => config.set_discard_open(true),
        "config-error" => config.set_error(error(lang)),
        "velocity" => view.set_is_proxy(true),
        "velocity-add" => {
            view.set_is_proxy(true);
            velocity.set_add_dialog(true);
        }
        "velocity-discard" => {
            view.set_is_proxy(true);
            velocity.set_discard_open(true);
        }
        "toast" => app.global::<ToastsModel>().set_items(list(vec![
            ToastItem {
                kind: "error".into(),
                message: error(lang),
            },
            ToastItem {
                kind: "success".into(),
                message: "Synthetic local presentation — no operation was executed".into(),
            },
        ])),
        "shutdown" => {
            app.global::<DesktopModel>().set_quitting(true);
            app.global::<DesktopModel>()
                .set_shutdown_state("waiting-for-jobs".into());
        }
        _ => {}
    }
    if ["backups", "restore", "rename-backup"].contains(&preset) {
        worlds.set_worlds(list(vec![
            WorldItem {
                name: "community_world".into(),
                size_text: "1.8 GiB".into(),
                selected: true,
                has_backup: true,
                ..Default::default()
            },
            WorldItem {
                name: "community_creative".into(),
                size_text: "420 MiB".into(),
                ..Default::default()
            },
        ]));
    }
    if preset.starts_with("worlds-reference") {
        worlds_reference(app, preset);
    }
    if tab == "backups" {
        if preset.starts_with("backups-many-worlds") {
            worlds.set_worlds(list(
                (0..80)
                    .map(|i| WorldItem {
                        name: format!("World {i:02} — Длинное имя мира 日本語").into(),
                        size_text: "4.2 GiB".into(),
                        ..Default::default()
                    })
                    .collect(),
            ));
            if preset.ends_with("-running") {
                view.set_status("running".into());
            }
        }
        fixture_backups(app, preset, lang);
    }
    if preset.starts_with("servers-name") {
        let m = app.global::<ServersModel>();
        m.set_rename_open(true);
        m.set_rename_id("gallery-0".into());
        m.set_rename_draft("Community 0 — Мир исследований 日本語".into());
        m.set_rename_original(m.get_rename_draft());
        m.set_rename_loading(preset.ends_with("-loading"));
        m.set_rename_ready(!preset.ends_with("-loading"));
        m.set_rename_saving(preset.ends_with("-saving"));
        if preset.ends_with("-error") {
            m.set_rename_error(error(lang));
        }
    }
    if preset == "servers-reference" || preset == "servers-stopping" {
        let cores = [
            "bukkit", "fabric", "neoforge", "paper", "purpur", "quilt", "spigot", "vanilla",
            "forge", "velocity",
        ];
        app.global::<ServersModel>().set_items(list(
            (0..20)
                .map(|i| {
                    let core = cores[i % cores.len()];
                    let name = if i == 18 {
                        "Сервер с очень длинным названием — community research 日本語".to_string()
                    } else {
                        format!("{} server {}", core, i + 1)
                    };
                    ServerItem {
                        id: format!("gallery-{i}").into(),
                        name_initial: name
                            .chars()
                            .next()
                            .unwrap()
                            .to_uppercase()
                            .collect::<String>()
                            .into(),
                        name: name.into(),
                        core: core.into(),
                        mc_version: if core == "velocity" { "" } else { "1.21.1" }.into(),
                        loader_version: match core {
                            "fabric" => "0.16.10",
                            "quilt" => "0.27.1",
                            "neoforge" => "21.1.80",
                            "forge" => "52.0.28",
                            "velocity" => "3.4.0",
                            _ => "",
                        }
                        .into(),
                        is_proxy: core == "velocity",
                        status: match i {
                            1 | 4 | 8 => "running",
                            2 => "starting",
                            3 => "stopping",
                            _ => "stopped",
                        }
                        .into(),
                        players_online: if i == 8 { -1 } else { 12 },
                        cpu_percent: if i == 8 { -1. } else { 8.25 },
                        mem_used_mib: if i == 8 { 0 } else { 1536 },
                        mem_max_mib: 4096,
                        icon: if i == 4 {
                            image.get_image()
                        } else {
                            slint::Image::default()
                        },
                    }
                })
                .collect(),
        ));
    }
    if preset == "servers-reference-stopped" {
        // Synthetic comparison labels transcribed by the parent, NOT valid
        // catalog recommendations or real/user-installed server metadata.
        // The final three rows are supplemental demo entries, not a claim
        // that their names were read from the unavailable attachment.
        let samples = [
            ("Bukkit1.20.4", "bukkit", "1.20.4", ""),
            ("Bukkit26.2", "bukkit", "26.2", ""),
            ("Fabric1.20.4", "fabric", "1.20.4", "0.20.1"),
            ("Fabric26.2", "fabric", "26.2", "0.20.1"),
            ("NF26.3", "neoforge", "1.26.3", "26.3.0.92"),
            ("NF1.20.4", "neoforge", "1.20.4", "20.4.253"),
            ("Paper1.20.4", "paper", "1.20.4", ""),
            ("Paper26.2", "paper", "26.2", ""),
            ("Purpur1.20.4", "purpur", "1.20.4", ""),
            ("Purpur26.2", "purpur", "26.2", ""),
            ("Quilt1.20.4", "quilt", "1.20.4", "0.20.0-beta.9"),
            ("Quilt26.1.2", "quilt", "26.1.2", "0.20.0-beta.9"),
            ("server", "fabric", "1.21.4", "0.19.5"),
            ("Spigot1.20.4", "spigot", "1.20.4", ""),
            ("Spigot26.2", "spigot", "26.2", ""),
            ("Vanilla1.20.4", "vanilla", "1.20.4", ""),
            ("Vanilla26.1.2", "vanilla", "26.1.2", ""),
            ("Forge demo A", "forge", "1.20.4", "49.0.0"),
            ("Forge demo B", "forge", "1.21.1", "52.0.28"),
            ("Velocity demo", "velocity", "", "3.4.0"),
        ];
        app.global::<ServersModel>().set_items(list(
            samples
                .into_iter()
                .enumerate()
                .map(|(i, (name, core, mc, loader))| ServerItem {
                    id: format!("comparison-{i}").into(),
                    name: name.into(),
                    name_initial: name
                        .chars()
                        .next()
                        .unwrap()
                        .to_uppercase()
                        .collect::<String>()
                        .into(),
                    core: core.into(),
                    mc_version: mc.into(),
                    loader_version: loader.into(),
                    is_proxy: core == "velocity",
                    status: "stopped".into(),
                    players_online: 0,
                    cpu_percent: -1.,
                    mem_used_mib: 0,
                    mem_max_mib: 4096,
                    icon: slint::Image::default(),
                })
                .collect(),
        ));
    }
    if preset == "servers-stopping" {
        let rows = app.global::<ServersModel>().get_items();
        for (index, status, name) in [(0, "running", "Demo Alpha"), (1, "stopped", "Demo Beta")] {
            let mut row = rows.row_data(index).unwrap();
            row.status = status.into();
            row.name = name.into();
            row.name_initial = if index == 0 { "A" } else { "B" }.into();
            rows.set_row_data(index, row);
        }
    }
    if preset.starts_with("files-reference") {
        files.set_path("".into());
        files.set_breadcrumbs(list(vec![]));
        files.set_entries(list(files_reference_entries()));
        files.set_selected_count(0);
        files.set_clipboard_count(0);
        files.set_clipboard_mode("".into());
        files.set_can_unzip(false);
        if preset.ends_with("grid") {
            files.set_view("grid".into());
        }
        if preset.ends_with("nested") {
            files_demo_path(
                app,
                "plugins/community configuration/a deeply nested folder with a long readable name",
            );
        }
        if preset.ends_with("empty") {
            files.set_entries(list(vec![]));
        }
        if preset.ends_with("loading") {
            files.set_loading(true);
            files.set_ready(false);
        }
        if preset.ends_with("busy") {
            files.set_busy(true);
        }
        if preset.ends_with("clipboard") {
            files.set_clipboard_count(3);
            files.set_clipboard_mode("copy".into());
        }
    }
    if preset.starts_with("console-reference") {
        view.set_status(
            if preset.ends_with("stopped") {
                "stopped"
            } else {
                "running"
            }
            .into(),
        );
        let stats = app.global::<ConsoleStats>();
        stats.set_limit("4.0 GiB".into());
        stats.set_uptime("00:34:12".into());
        stats.set_players("0".into());
        stats.set_server_ram("2.2 GiB".into());
        stats.set_system_ram("7.1 GiB / 15.3 GiB".into());
        stats.set_server_cpu("9.0%".into());
        stats.set_system_cpu("4.8%".into());
        stats.set_server_ram_percent(55.);
        stats.set_system_ram_percent(46.4);
        stats.set_server_cpu_percent(9.);
        stats.set_system_cpu_percent(4.8);
        if preset.ends_with("unknown") || preset.ends_with("stopped") {
            stats.set_uptime("—".into());
            stats.set_players("—".into());
            stats.set_server_ram("—".into());
            stats.set_system_ram("—".into());
            stats.set_server_cpu("—".into());
            stats.set_system_cpu("—".into());
            stats.set_server_ram_percent(0.);
            stats.set_system_ram_percent(0.);
            stats.set_server_cpu_percent(0.);
            stats.set_system_cpu_percent(0.);
        }
        let lines = if preset.contains("-long") {
            (0..8000)
                .map(|i| {
                    format!(
                        "[12:00:00] [Server thread/INFO]: Synthetic row {i}: {}",
                        if i == 6000 {
                            "long_native_line_".repeat(70)
                        } else {
                            "Привет Ω 世界".into()
                        }
                    )
                })
                .collect::<Vec<_>>()
        } else {
            vec![
                "[12:00:00] [Server thread/INFO]: Synthetic console only — no server".into(),
                "[12:00:01 WARN]: Проверка Ω / slow tick".into(),
                "[main/ERROR]: Example error (fixture)".into(),
                "[Server thread/INFO]: Repeated record".into(),
                "[Server thread/INFO]: Repeated record".into(),
                "Plain text mentioning ERROR is neutral".into(),
            ]
        };
        let console = app.global::<ConsoleModel>();
        console.set_lines(list(
            lines
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        ));
        console.set_line_count(console.get_lines().row_count() as i32);
        console.set_source_lines(console.get_lines());
        console.set_source_row_ids(list(
            (0..console.get_lines().row_count())
                .map(|i| SharedString::from(format!("demo-{i}")))
                .collect::<Vec<_>>(),
        ));
        console.set_source_server(app.global::<ServerView>().get_server_id());
        console.set_command("".into());
        console.set_command_bytes(0);
        console.set_query("".into());
        console.set_following(true);
        console.set_loading(false);
        console.set_booted(true);
        console.set_hints_visible(false);
        console.invoke_reset_output();
        if preset.ends_with("suggestions") {
            console.set_command("sa".into());
            console.set_command_bytes(2);
            console.set_hints_visible(true);
            console.set_suggestion_index(0);
            console.set_suggestions(list(
                services::console::suggestions("sa")
                    .into_iter()
                    .map(|(name, hint)| CommandSuggestion {
                        name: name.into(),
                        hint: hint.into(),
                    })
                    .collect::<Vec<_>>(),
            ));
        }
    }
    if preset == "launch-java-reference" {
        launch.set_ready(true);
        launch.set_java_choice("auto".into());
        launch.set_java_major(21);
        launch.set_resolved_path("/synthetic/java-21/bin/java — next start only".into());
        launch.set_resolving(false);
    }
    if preset.starts_with("editor-reference") {
        let (name, text) = if preset.ends_with("properties") {
            (
                "server.properties",
                "# Synthetic only\nmotd=Community — 世界\nmax-players=40\nonline-mode=true\n",
            )
        } else if preset.ends_with("json") {
            (
                "config.json",
                "{\n  \"enabled\": true,\n  \"message\": \"Hello 世界\"\n}\n",
            )
        } else if preset.ends_with("plain") {
            (
                "notes.txt",
                "Native plain text — no syntax coloring\nSecond line\n",
            )
        } else {
            ("bukkit.yml","# Synthetic Bukkit configuration\nsettings:\n  allow-end: true\n  warn-on-overload: true\n  permissions-file: permissions.yml\n  update-folder: update\n  plugin-profiling: false\n  connection-throttle: 4000\n  query-plugins: true\n  deprecated-verbose: default\n  shutdown-message: Server closed\nspawn-limits:\n  monsters: 70\n  animals: 10\n  water-animals: 5\nticks-per:\n  animal-spawns: 400\n  monster-spawns: 1\n")
        };
        let text = if preset.ends_with("large") {
            (0..10_000)
                .map(|i| {
                    format!(
                        "setting-{i}: {}\n",
                        if i == 5000 {
                            "a long logical line ".repeat(40)
                        } else {
                            "value".into()
                        }
                    )
                })
                .collect::<String>()
        } else {
            text.into()
        };
        editor.set_name(name.into());
        editor.set_path(format!("plugins/community configuration/{name}").into());
        editor.set_content(text.clone().into());
        editor.set_saved_content(text.clone().into());
        editor.set_line_count(text.bytes().filter(|b| *b == b'\n').count() as i32 + 1);
        editor.set_dirty(false);
        editor.set_open(true);
        if preset.ends_with("dirty") || preset.ends_with("discard") {
            let changed = text.replace("water-animals: 5", "water-animals: 8");
            editor.set_content(changed.into());
            editor.set_dirty(true);
        }
        if preset.ends_with("discard") {
            editor.set_discard_open(true);
        }
        if preset.ends_with("loading") {
            editor.set_ready(false);
            editor.set_loading(true);
        }
        if preset.ends_with("error") {
            editor.set_ready(false);
            editor.set_error(error(lang));
        }
    }
    if preset.starts_with("thumbnail-") {
        files_demo_path(app, "");
        files.set_clipboard_count(0);
        files.set_clipboard_mode("".into());
        let mut entries = files_reference_entries();
        entries.truncate(5);
        for (i, row) in entries.iter_mut().enumerate() {
            row.is_dir = i == 3;
            row.name = [
                "checker.png",
                "transparent.svg",
                "corrupt.png",
                "images",
                "notes.txt",
            ][i]
                .into();
            row.relative_path = row.name.clone();
            if i < 2 && preset != "thumbnail-fallback" {
                let (w, h) = if i == 0 { (96, 48) } else { (48, 96) };
                let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
                for (n, p) in pixels.make_mut_slice().iter_mut().enumerate() {
                    *p = if i == 1 && n % (w as usize) < w as usize / 2 {
                        slint::Rgba8Pixel::new(180, 60, 120, 70)
                    } else if (n / w as usize / 8 + n % w as usize / 8).is_multiple_of(2) {
                        slint::Rgba8Pixel::new(40, 91, 181, 255)
                    } else {
                        slint::Rgba8Pixel::new(230, 190, 80, 255)
                    };
                }
                row.thumbnail = slint::Image::from_rgba8(pixels);
                row.has_thumbnail = true;
            }
        }
        files.set_entries(list(entries));
        files.set_view(
            if preset == "thumbnail-grid" {
                "grid"
            } else {
                "list"
            }
            .into(),
        );
    }
    let core = if preset.starts_with("core-change") {
        view.set_is_proxy(false);
        view.set_type_resolved(true);
        view.set_mods_available(true);
        view.set_uses_plugins(true);
        launch.set_current_loader("".into());
        launch.set_needs_loader(false);
        "paper"
    } else if preset == "dashboard-header-proxy" {
        view.set_is_proxy(true);
        "velocity"
    } else if preset == "dashboard-header-vanilla" {
        view.set_mods_available(false);
        "vanilla"
    } else if preset == "dashboard-header-loader" {
        view.set_mods_available(true);
        view.set_uses_plugins(false);
        "fabric"
    } else if preset == "dashboard-header-purpur" {
        view.set_mods_available(true);
        view.set_uses_plugins(true);
        "purpur"
    } else if preset.starts_with("dashboard-header") {
        view.set_mods_available(true);
        view.set_uses_plugins(true);
        "bukkit"
    } else if view.get_is_proxy() {
        "velocity"
    } else if view.get_uses_plugins() {
        "paper"
    } else {
        "fabric"
    };
    view.set_core(core.into());
    view.set_core_label(core.to_uppercase().into());
    view.set_version(
        if view.get_is_proxy() {
            ""
        } else if preset.starts_with("dashboard-header") && core == "bukkit" {
            "1.20.4"
        } else {
            "1.21.1"
        }
        .into(),
    );
    view.set_loader(
        if view.get_is_proxy() {
            "3.4.0"
        } else if core == "fabric" {
            "0.16.0"
        } else {
            ""
        }
        .into(),
    );
    if preset.starts_with("core-change") {
        let m = app.global::<CoreChangeModel>();
        m.set_current(view.get_core());
        m.set_minecraft(view.get_version());
    }
    if preset.starts_with("dashboard-header") {
        view.set_name(if preset=="dashboard-header-long" {"Исследовательский сервер сообщества — очень длинное полное имя, сохранённое для подсказки".into()}else{format!("{}{}",view.get_core_label(),view.get_version()).into()});
        if preset == "dashboard-header-running" {
            view.set_status("running".into());
        }
        if preset == "dashboard-header-stopping" {
            view.set_status("stopping".into());
        }
    }
    app.global::<Nav>().set_current_screen(screen.into());
    if preset.starts_with("logs-reference") {
        let rows = (0..if preset.ends_with("long") { 600 } else { 210 })
            .map(|i| {
                SharedString::from(match i {
                    0..=3 => format!("Preamble {i}: synthetic view-only Ω Привет"),
                    7 | 199 => format!("[WARN] row {i}: deliberate amber strip"),
                    8 | 200 => format!("[ERROR] row {i}: deliberate red strip"),
                    _ => format!("[main/INFO]: row {i}: same base as plain preamble"),
                })
            })
            .collect::<Vec<_>>();
        let m = app.global::<LogsModel>();
        m.set_lines(list(rows.clone()));
        m.set_source_lines(list(rows.clone()));
        m.set_source_row_ids(list(
            (0..rows.len())
                .map(|i| format!("logs-demo:{i}").into())
                .collect(),
        ));
        m.set_total_lines(rows.len().to_string().into());
        m.set_truncated(rows.len() >= 600);
        m.set_following(true);
        m.invoke_reset_output();
    }
    if preset.starts_with("players-reference") {
        view.set_status(
            if preset.ends_with("stopped") || preset.ends_with("ip-recovery") {
                "stopped"
            } else {
                "running"
            }
            .into(),
        );
        let empty = preset.ends_with("empty");
        let names = if empty {
            vec![]
        } else if preset.ends_with("long") {
            (0..320)
                .map(|i| format!("Gallery{i:04}"))
                .collect::<Vec<_>>()
        } else {
            vec![
                "BlockedSte899".into(),
                "GalleryGuest".into(),
                "Player1234567890".into(),
            ]
        };
        players.set_online(list(if preset.ends_with("stopped") {
            vec![]
        } else {
            names
                .iter()
                .take(24)
                .map(|n| OnlinePlayer {
                    name: n.into(),
                    avatar: player_fixture_head(),
                    placeholder: false,
                })
                .collect()
        }));
        players.set_max_online(40);
        let rows = list(names.iter().map(SharedString::from).collect());
        players.set_whitelist(rows.clone());
        players.set_ops(rows.clone());
        players.set_banned(rows.clone());
        players.set_usercache(rows);
        players.set_banned_ips(if empty {
            list(vec![])
        } else {
            strings(&["192.0.2.10", "2001:db8::42"])
        });
        players.set_is_proxy(preset.ends_with("proxy"));
        view.set_is_proxy(preset.ends_with("proxy"));
        players.set_loading(preset.ends_with("loading"));
        players.set_ready(!preset.ends_with("loading"));
        if preset.ends_with("ip-recovery") {
            players.set_banned_ips(strings(&["::1", "192.0.2.10", "2001:db8::42"]));
            players.set_active_page("ips".into());
        }
        project_players(app);
    }
    if preset.starts_with("config-reference") {
        let export = app.global::<ExportModel>();
        export.set_result_path("".into());
        export.set_cancelling(false);
        export.set_stage("".into());
        config_fixture(app, CONFIG_FIXTURE);
        config.set_dirty(preset.ends_with("dirty"));
        if preset.ends_with("long") {
            config_fixture(
                app,
                &format!(
                    "{}{}",
                    CONFIG_FIXTURE,
                    "# Synthetic raw scrolling row\n".repeat(2000)
                ),
            );
            config.set_dirty(false);
        }
        if preset.ends_with("error") {
            config_fixture(app, "motd=\\uD800");
        }
        if preset.ends_with("relaxed") {
            config.set_icon_path_open(true);
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &[36u8, 137, 117, 255].repeat(80 * 42),
                80,
                42,
            );
            config.set_icon(slint::Image::from_rgba8(buffer));
            config.set_has_icon(true);
        }
        if preset.ends_with("loading") {
            config.set_loading(true);
            config.set_ready(false);
        }
    }
    Ok(())
}

fn worlds_reference(app: &AppWindow, preset: &str) {
    let m = app.global::<WorldsModel>();
    let managed = matches!(
        preset,
        "worlds-reference-manage"
            | "worlds-reference-dirty"
            | "worlds-reference-running"
            | "worlds-reference-search"
            | "worlds-reference-preview"
            | "worlds-reference-popular"
            | "worlds-reference-popular-empty"
            | "worlds-reference-popular-loading"
            | "worlds-reference-toggle"
    );
    let names = ["Cedar Valley", "Sandbox", "Sky Islands"];
    m.set_worlds(list(
        names
            .into_iter()
            .zip(["1.8 GiB", "420 MiB", "96 MiB"])
            .enumerate()
            .map(|(i, (name, size))| WorldItem {
                name: name.into(),
                size_text: size.into(),
                selected: managed && i == 0,
                ..Default::default()
            })
            .collect(),
    ));
    m.set_selected_world(if managed { names[0] } else { "" }.into());
    let dirty = matches!(
        preset,
        "worlds-reference-dirty" | "worlds-reference-running"
    );
    m.set_seed(i64::MIN.to_string().into());
    m.set_difficulty(if dirty { "hard" } else { "normal" }.into());
    m.set_hardcore(dirty);
    m.set_settings_ready(true);
    m.set_hardcore_editable(true);
    m.set_allow_cheats_editable(true);
    m.set_difficulty_editable(true);
    m.set_hardcore_dirty(dirty);
    m.set_difficulty_dirty(dirty);
    m.set_settings_dirty(dirty);
    m.set_auto_days("3".into());
    m.set_auto_keep("21".into());
    m.set_auto_selected(true);
    m.set_auto_worlds(list(
        names
            .into_iter()
            .enumerate()
            .map(|(i, name)| BackupWorldChoice {
                name: name.into(),
                present: true,
                selected: i != 1,
            })
            .collect(),
    ));
    m.set_backup_dialog(matches!(
        preset,
        "worlds-reference-backups" | "worlds-reference-restore"
    ));
    m.set_restore_target("".into());
    m.set_backups(list(
        [
            "Cedar Valley — before expansion.zip",
            "Sandbox — terrain trial.zip",
            "Sky Islands — checkpoint.zip",
        ]
        .into_iter()
        .map(|name| BackupItem { name: name.into() })
        .collect(),
    ));
    m.set_backup_count(3);
    m.set_datapacks(list(
        [
            ("cedar-trails.zip", true, "zip"),
            ("Quiet nights", false, "dir"),
        ]
        .into_iter()
        .map(|(name, enabled, kind)| DatapackItem {
            name: name.into(),
            enabled,
            kind: kind.into(),
        })
        .collect(),
    ));
    m.set_gamerules(list(
        [
            ("keepInventory", "true"),
            ("doDaylightCycle", "false"),
            ("randomTickSpeed", if dirty { "5" } else { "3" }),
            ("spawnRadius", "10"),
        ]
        .into_iter()
        .map(|(name, value)| GameruleItem {
            name: name.into(),
            value: value.into(),
            boolean_rule: matches!(value, "true" | "false"),
            editable: true,
            dirty: dirty && name == "randomTickSpeed",
        })
        .collect(),
    ));
    if preset == "worlds-reference-running" {
        app.global::<ServerView>().set_status("running".into());
    }
    if preset == "worlds-reference-restore" {
        m.set_restore_target(names[0].into());
        m.set_confirm_target("Cedar Valley — before expansion.zip → Cedar Valley".into());
        m.set_confirm_kind("restore".into());
    }
    if matches!(
        preset,
        "worlds-reference-search" | "worlds-reference-preview"
    ) {
        m.set_mr_dialog(true);
        m.set_mr_query("trails".into());
        fixture_datapacks(&m);
        if preset == "worlds-reference-preview" {
            fixture_world_preview(&m, "modrinth:cedar");
        }
    }
    if preset.starts_with("worlds-reference-popular") {
        m.set_mr_dialog(true);
        match preset {
            "worlds-reference-popular-empty" => m.set_search_completed(true),
            "worlds-reference-popular-loading" => m.set_mr_searching(true),
            _ => fixture_datapacks(&m),
        }
    }
}
fn fixture_datapacks(m: &WorldsModel) {
    let ids = ["cedar", "ridges", "camps", "paths"];
    let titles = [
        "Cedar Trails",
        "Hidden Ridges",
        "Wayfarer Camps",
        "River Paths",
    ];
    let descriptions = ["Discover signposted woodland trails and quiet shelters, from the valley floor to the ridge.", "Adds small lookouts and mountain paths while keeping the original terrain.", "Explore new camps and trading posts between villages.", "Follow longer paths along winding rivers and farmland."];
    let source = m.get_search_source();
    let compatible = matches!(m.get_search_version().as_str(), "1.21.4" | "");
    m.set_mr_results(list(
        (0..titles.len())
            .map(|i| DatapackProject {
                project_id: format!("{source}:{}", ids[i]).into(),
                title: titles[i].into(),
                description: descriptions[i].into(),
                downloads: ["14.1k", "8.2k", "894", "1.1k"][i].into(),
                icon: mods_preview_image(i % 2),
                installable: compatible,
                blocked_reason: if compatible {
                    ""
                } else {
                    "Synthetic result for a different version"
                }
                .into(),
            })
            .collect(),
    ));
    m.set_search_completed(true);
}
fn fixture_world_preview(m: &WorldsModel, id: &str) {
    m.set_expanded_project(id.into());
    m.set_gallery(list(vec![
        mods_preview_image(0),
        mods_preview_image(1),
        mods_preview_image(0),
        mods_preview_image(1),
    ]));
}

fn fixture_backups(app: &AppWindow, preset: &str, lang: &str) {
    let w = app.global::<WorldsModel>();
    w.set_manual_count(0);
    w.set_manual_worlds(list(
        w.get_worlds()
            .iter()
            .map(|r| BackupWorldChoice {
                selected: preset == "backups-many-worlds-selected"
                    && r.name.starts_with("World 79 "),
                name: r.name,
                present: true,
            })
            .collect(),
    ));
    w.set_manual_count(w.get_manual_worlds().iter().filter(|r| r.selected).count() as i32);
    w.set_auto_days("3".into());
    w.set_auto_keep("21".into());
    w.set_auto_worlds(list(
        w.get_worlds()
            .iter()
            .enumerate()
            .map(|(i, r)| BackupWorldChoice {
                name: r.name,
                selected: i == 0,
                present: true,
            })
            .collect(),
    ));
    w.set_backups(list(
        (0..3)
            .map(|i| BackupItem {
                name: format!("fixture-world-history-{i:02}.zip").into(),
            })
            .collect(),
    ));
    w.set_backup_count(3);
    w.set_restore_target(
        w.get_worlds()
            .row_data(0)
            .map(|r| r.name)
            .unwrap_or_default(),
    );
    let s = app.global::<ServerBackupsModel>();
    s.set_ready(true);
    s.set_server_track(preset.starts_with("backups-server"));
    s.set_days("7".into());
    s.set_keep("30".into());
    let rows = [
        (
            "20261122-103005-548dad33e4204c298678e343cd3097cc.mrpack",
            "Manual copy",
            "Ручная копия",
        ),
        (
            "20261116-063010-23b36532080645a3aa52b3647cc79db1.mrpack",
            "Automatic copy",
            "Автокопия",
        ),
        (
            "20261114-111500-8ce98f3a077e4febb11b585ba320a3af.mrpack",
            "Recovery copy",
            "Копия перед восстановлением",
        ),
    ];
    if preset != "backups-server-empty" {
        s.set_history(list(
            rows.into_iter()
                .map(|(name, en, ru)| ServerBackupRow {
                    name: name.into(),
                    kind: (if lang == "ru" { ru } else { en }).into(),
                })
                .collect(),
        ));
    }
    if preset == "backups-server-running" {
        app.global::<ServerView>().set_status("running".into());
    }
    if matches!(
        preset,
        "backups-server-restore-warning" | "backups-server-cleanup-warning"
    ) {
        let cleanup = preset == "backups-server-cleanup-warning";
        let (lead, archive, old) = match (lang, cleanup) {
            ("ru", true) => ("Данные восстановлены, но не удалось удалить прежний каталог. В нём могла остаться только часть файлов.", "Копия перед восстановлением", "Прежний каталог"),
            ("ru", false) => ("Данные восстановлены, но файловая система не подтвердила запись изменений на диск. Прежний каталог сохранён.", "Копия перед восстановлением", "Прежний каталог"),
            (_, true) => ("Restore applied, but cleanup of the previous tree failed. Remaining files may be incomplete.", "Recovery backup", "Previous tree"),
            (_, false) => ("Restore applied, but the filesystem did not confirm durable replacement. The previous tree was kept.", "Recovery backup", "Previous tree"),
        };
        s.set_restore_warning(format!("{lead}\n{archive}: /fixture/.mcsm-server-backups/s/8ce98f3a077e4febb11b585ba320a3af/{}\n{old}: /fixture/.mcsm-server-backups/s/.restore-Gallery/live", rows[2].0).into());
    }
    if let Some(kind) = match preset {
        "backups-server-restore" => Some("restore"),
        "backups-server-delete" => Some("delete"),
        "backups-server-retention" => Some("save"),
        _ => None,
    } {
        s.set_confirm_target(format!("{} → Cedar Valley [fixture]", rows[0].0).into());
        s.set_confirm_age("14".into());
        s.set_confirm_kind(kind.into());
    }
}

/// Interactivity is presentation-only; neither track binds product controllers.
#[allow(dead_code)]
pub fn wire_backups_demo(app: &AppWindow) {
    let s = app.global::<ServerBackupsModel>();
    let weak = app.as_weak();
    s.on_select_track(move |server| {
        if let Some(app) = weak.upgrade() {
            app.global::<ServerBackupsModel>().set_server_track(server);
        }
    });
    let weak = app.as_weak();
    s.on_request(move |kind, archive| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ServerBackupsModel>();
            m.set_confirm_target(format!("{archive} → Cedar Valley [fixture]").into());
            m.set_confirm_kind(kind);
        }
    });
    let weak = app.as_weak();
    s.on_save(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ServerBackupsModel>();
            if m.get_keep() != "0" {
                m.set_confirm_age(m.get_keep());
                m.set_confirm_target("Cedar Valley [fixture]".into());
                m.set_confirm_kind("save".into());
            }
        }
    });
    for confirm in [true, false] {
        let weak = app.as_weak();
        let close = move || {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<ServerBackupsModel>();
                if confirm && m.get_confirm_kind() == "delete" {
                    let target = m.get_confirm_target();
                    m.set_history(list(
                        m.get_history()
                            .iter()
                            .filter(|r| !target.starts_with(r.name.as_str()))
                            .collect(),
                    ));
                }
                m.set_confirm_kind("".into());
            }
        };
        if confirm {
            s.on_confirm(close);
        } else {
            s.on_cancel(close);
        }
    }
    let weak = app.as_weak();
    s.on_create(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<ServerBackupsModel>();
            let mut rows: Vec<_> = m.get_history().iter().collect();
            let n = rows.len();
            let ru = app.global::<SettingsModel>().get_lang() == "ru";
            rows.insert(
                0,
                ServerBackupRow {
                    name: format!("fixture-manual-{n}.mrpack").into(),
                    kind: (if ru {
                        "Ручная копия"
                    } else {
                        "Manual copy"
                    })
                    .into(),
                },
            );
            m.set_history(list(rows));
        }
    });
    let w = app.global::<WorldsModel>();
    let weak = app.as_weak();
    w.on_select_manual_world(move |name, on| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            let choices = m.get_manual_worlds();
            for (i, mut row) in choices.iter().enumerate() {
                if row.name == name {
                    row.selected = on;
                    choices.set_row_data(i, row);
                    break;
                }
            }
            m.set_manual_count(choices.iter().filter(|r| r.selected).count() as i32);
        }
    });
    let weak = app.as_weak();
    w.on_create_manual(move || {
        if let Some(app) = weak.upgrade() {
            if app.global::<ServerView>().get_status() != "stopped" {
                return;
            }
            let m = app.global::<WorldsModel>();
            let mut rows: Vec<_> = m.get_backups().iter().collect();
            for choice in m.get_manual_worlds().iter().filter(|r| r.selected) {
                rows.insert(
                    0,
                    BackupItem {
                        name: format!("{} — fixture-{}.zip", choice.name, rows.len()).into(),
                    },
                );
            }
            m.set_backup_count(rows.len() as i32);
            m.set_backups(list(rows));
        }
    });
    let weak = app.as_weak();
    w.on_save_auto(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            if m.get_auto_keep() != "0" {
                m.set_confirm_target("Cedar Valley [fixture]".into());
                m.set_confirm_age(m.get_auto_keep());
                m.set_confirm_kind("retention".into());
            }
        }
    });
}

/// No CoreState, picker, networking, local file I/O or native notifications.
#[allow(dead_code)] // Called by the example host; integration tests share static fixtures.
pub fn wire_worlds_demo(app: &AppWindow) {
    use std::{rc::Rc, time::Duration};
    let m = app.global::<WorldsModel>();
    let timer = Rc::new(slint::Timer::default());
    let demo = Rc::downgrade(&timer);
    let weak = app.as_weak();
    m.on_query_edited(move |text| {
        let (Some(app), Some(timer)) = (weak.upgrade(), demo.upgrade()) else {
            return;
        };
        timer.stop();
        let m = app.global::<WorldsModel>();
        m.set_mr_query(text.clone());
        m.set_search_text(!text.trim().is_empty());
        m.set_mr_results(list(vec![]));
        m.set_search_completed(false);
        m.set_mr_error("".into());
        m.set_expanded_project("".into());
        m.set_gallery(list(vec![]));
        m.set_mr_searching(true);
        let weak = app.as_weak();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(300),
            move || {
                if let Some(app) = weak.upgrade() {
                    let m = app.global::<WorldsModel>();
                    m.set_mr_searching(false);
                    if m.get_mr_dialog() && m.get_mr_query() == text {
                        if m.get_search_source() == "curseforge" {
                            m.set_mr_error(if app.global::<SettingsModel>().get_lang() == "ru" { "Для CurseForge нужен API-ключ в настройках. Синтетический пример без сети.".into() } else { "A CurseForge API key is required in Settings. Synthetic example, no network.".into() });
                            return;
                        }
                        m.set_search_completed(true);
                        if !text.contains("no-match") {
                            fixture_datapacks(&m);
                        }
                    }
                }
            },
        );
    });
    // Hold a strong timer owner in the dialog close callback. Query/edit uses
    // weak timer ownership, and the timer callback only keeps a weak window.
    let weak = app.as_weak();
    let stop = timer.clone();
    m.on_close_modrinth(move || {
        stop.stop();
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.set_mr_dialog(false);
            m.set_mr_searching(false);
            m.set_mr_query("".into());
            m.set_search_completed(false);
            m.set_mr_results(list(vec![]));
            m.set_expanded_project("".into());
            m.set_gallery(list(vec![]));
        }
    });
    let weak = app.as_weak();
    m.on_open_modrinth(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.set_mr_dialog(true);
            m.invoke_query_edited("".into());
        }
    });
    let weak = app.as_weak();
    m.on_search_modrinth(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.invoke_query_edited(m.get_mr_query());
        }
    });
    let weak = app.as_weak();
    m.on_source_selected(move |s| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.set_search_source(s);
            m.invoke_query_edited(m.get_mr_query());
        }
    });
    let weak = app.as_weak();
    m.on_version_selected(move |v| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.set_search_version(v);
            m.invoke_query_edited(m.get_mr_query());
        }
    });
    let weak = app.as_weak();
    m.on_preview_project(move |id| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            if id.is_empty() || m.get_expanded_project() == id {
                m.set_expanded_project("".into());
                m.set_gallery(list(vec![]));
            } else {
                fixture_world_preview(&m, &id);
            }
        }
    });
    let weak = app.as_weak();
    m.on_select_world(move |name| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            let name = if m.get_selected_world() == name {
                "".into()
            } else {
                name
            };
            let worlds = m.get_worlds();
            for (i, mut row) in worlds.iter().enumerate() {
                row.selected = row.name == name;
                worlds.set_row_data(i, row);
            }
            m.set_selected_world(name);
        }
    });
    let weak = app.as_weak();
    m.on_copy_seed(move || {
        if let Some(app) = weak.upgrade() {
            // ui_gallery overrides copy-text with a no-op.
            app.invoke_copy_text(app.global::<WorldsModel>().get_seed());
        }
    });
    let weak = app.as_weak();
    m.on_select_auto_world(move |name, on| {
        if let Some(app) = weak.upgrade() {
            let choices = app.global::<WorldsModel>().get_auto_worlds();
            for (i, mut row) in choices.iter().enumerate() {
                if row.name == name {
                    row.selected = on;
                    choices.set_row_data(i, row);
                    break;
                }
            }
        }
    });
    for kind in ["restore", "rename-backup", "delete-backup", "delete-world"] {
        let weak = app.as_weak();
        let show = move |name: SharedString| {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<WorldsModel>();
                m.set_confirm_target(if kind == "restore" {
                    format!("{name} → {}", m.get_restore_target()).into()
                } else {
                    name.clone()
                });
                m.set_rename_name(name);
                m.set_confirm_kind(kind.into());
            }
        };
        match kind {
            "restore" => m.on_restore_backup(show),
            "rename-backup" => m.on_rename_backup(show),
            "delete-world" => m.on_delete_world(show),
            _ => m.on_delete_backup(show),
        }
    }
    let weak = app.as_weak();
    m.on_cancel(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<WorldsModel>().set_confirm_kind("".into());
        }
    });
    let weak = app.as_weak();
    m.on_confirm(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            let target = m.get_confirm_target();
            let kind = m.get_confirm_kind();
            if kind == "rename-backup" || kind == "delete-backup" {
                let name = m.get_rename_name();
                let rows = m
                    .get_backups()
                    .iter()
                    .filter_map(|mut row| {
                        if row.name == target {
                            if kind == "delete-backup" {
                                return None;
                            }
                            if !name.trim().is_empty() {
                                row.name = name.clone();
                            }
                        }
                        Some(row)
                    })
                    .collect::<Vec<_>>();
                m.set_backup_count(rows.len() as i32);
                m.set_backups(list(rows));
            }
            m.set_confirm_kind("".into());
        }
    });
    let weak = app.as_weak();
    m.on_edit_flag(move |name, on| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            if name == "hardcore" {
                m.set_hardcore(on);
                m.set_hardcore_dirty(on);
            } else if name == "allowCommands" {
                m.set_allow_cheats(on);
                m.set_allow_cheats_dirty(on);
            }
            fixture_world_dirty(&m);
        }
    });
    let weak = app.as_weak();
    m.on_edit_difficulty(move |value| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            m.set_difficulty_dirty(value != "normal");
            m.set_difficulty(value);
            fixture_world_dirty(&m);
        }
    });
    let weak = app.as_weak();
    m.on_edit_rule(move |index, value| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            let model = m.get_gamerules();
            if let Some(mut row) = model.row_data(index as usize) {
                row.dirty = row.value != value;
                row.value = value;
                model.set_row_data(index as usize, row);
                fixture_world_dirty(&m);
            }
        }
    });
    let weak = app.as_weak();
    m.on_cancel_work(move || {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            if !m.get_pack_toggle_name().is_empty() {
                m.set_busy(false);
                m.set_pack_toggle_name("".into());
            } else if m.get_mr_dialog() {
                timer.stop();
                m.set_mr_searching(false);
            }
        }
    });
    let weak = app.as_weak();
    let revision = std::rc::Rc::new(std::cell::Cell::new(0u64));
    m.on_toggle_pack(move |name, on| {
        if let Some(app) = weak.upgrade() {
            let m = app.global::<WorldsModel>();
            if m.get_busy() {
                return;
            }
            m.set_pack_toggle_name(name.clone());
            m.set_pack_toggle_enabled(!on);
            m.set_busy(true);
            revision.set(revision.get() + 1);
            let ticket = revision.get();
            let revision = revision.clone();
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_secs(6), move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let m = app.global::<WorldsModel>();
                if revision.get() != ticket || m.get_pack_toggle_name() != name {
                    return;
                }
                let model = m.get_datapacks();
                if !model
                    .iter()
                    .any(|row| row.name == name && row.enabled == on)
                {
                    for (i, mut row) in model.iter().enumerate() {
                        if row.name == name && row.enabled != on {
                            row.enabled = on;
                            model.set_row_data(i, row);
                            break;
                        }
                    }
                }
                m.set_busy(false);
                m.set_pack_toggle_name("".into());
            });
        }
    });
}

fn fixture_world_dirty(m: &WorldsModel<'_>) {
    m.set_settings_dirty(
        m.get_hardcore_dirty()
            || m.get_allow_cheats_dirty()
            || m.get_difficulty_dirty()
            || m.get_gamerules().iter().any(|row| row.dirty),
    );
}

#[allow(dead_code)]
const CONFIG_FIXTURE: &str = "# Synthetic settings only\nmotd=Welcome &bGallery 😀\nserver-port=25565\nonline-mode=true\nmax-players=20\nwhite-list=false\nview-distance=10\nsimulation-distance=8\ndifficulty=normal\ngamemode=survival\npvp=true\nhardcore=false\nspawn-protection=16\nenable-command-block=false\nspawn-monsters=true\nspawn-animals=true\nallow-nether=true\nenforce-secure-profile=true\nsync-chunk-writes=true\nprevent-proxy-connections=false\nmax-tick-time=60000\nunknown-extension=preserve\n";

// Synthetic draft projection. Reconcile existing rows so native input owners
// survive typing; no controller/settings/filesystem dependency.
#[allow(dead_code)]
fn config_fixture(app: &AppWindow, text: &str) {
    let c = app.global::<ConfigModel>();
    c.set_raw(text.into());
    match services::utils::props::parse(text) {
        Ok(values) => {
            c.set_quick_valid(true);
            c.set_error("".into());
            let rows = services::server::config::QUICK
                .iter()
                .filter(|k| **k != "motd")
                .map(|k| QuickProperty {
                    key: (*k).into(),
                    value: values.get(*k).map_or("", String::as_str).into(),
                    boolean: services::server::config::BOOLS.contains(k),
                    editable: true,
                })
                .collect::<Vec<_>>();
            if let Some(model) = c
                .get_quick()
                .as_any()
                .downcast_ref::<VecModel<QuickProperty>>()
            {
                while model.row_count() > rows.len() {
                    model.remove(model.row_count() - 1);
                }
                for (i, row) in rows.into_iter().enumerate() {
                    if i >= model.row_count() {
                        model.push(row);
                    } else if model.row_data(i).as_ref() != Some(&row) {
                        model.set_row_data(i, row);
                    }
                }
            } else {
                c.set_quick(list(rows));
            }
            let motd = values.get("motd").cloned().unwrap_or_default();
            c.set_motd(motd.clone().into());
            c.set_motd_editable(true);
            c.set_preview(services::server::config::motd_preview(&motd).into());
        }
        Err(e) => {
            c.set_quick_valid(false);
            c.set_error(e.into());
        }
    }
}

/// All actions affect synthetic memory only, including export/cancel results.
#[allow(dead_code)]
pub fn wire_config_demo(app: &AppWindow) {
    use std::{cell::RefCell, rc::Rc, time::Duration};
    let baseline = Rc::new(RefCell::new(app.global::<ConfigModel>().get_raw()));
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_raw_edited(move |text| {
        if let Some(a) = weak.upgrade() {
            config_fixture(&a, &text);
            a.global::<ConfigModel>().set_dirty(true);
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>()
        .on_quick_edited(move |key, value| {
            if let Some(a) = weak.upgrade() {
                let c = a.global::<ConfigModel>();
                match services::utils::props::set(c.get_raw().as_str(), &key, &value) {
                    Ok(text) => {
                        config_fixture(&a, &text);
                        c.set_dirty(true);
                    }
                    Err(e) => c.set_error(e.into()),
                }
            }
        });
    let weak = app.as_weak();
    app.global::<ConfigModel>()
        .on_format(move |code, start, end| {
            if let Some(a) = weak.upgrade() {
                let c = a.global::<ConfigModel>();
                let value = services::server::config::insert_format(
                    c.get_motd().as_str(),
                    start,
                    end,
                    &code,
                );
                c.invoke_quick_edited("motd".into(), value.into());
            }
        });
    let saved = baseline.clone();
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_save(move || {
        if let Some(a) = weak.upgrade() {
            let c = a.global::<ConfigModel>();
            if let Err(e) = services::server::config::validate(c.get_raw().as_str()) {
                c.set_error(e.into());
                return;
            }
            *saved.borrow_mut() = c.get_raw();
            c.set_dirty(false);
        }
    });
    let saved = baseline.clone();
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_reload(move || {
        if let Some(a) = weak.upgrade() {
            let c = a.global::<ConfigModel>();
            if c.get_dirty() {
                c.set_discard_open(true);
            } else {
                config_fixture(&a, &saved.borrow());
            }
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_confirm_discard(move || {
        if let Some(a) = weak.upgrade() {
            config_fixture(&a, &baseline.borrow());
            let c = a.global::<ConfigModel>();
            c.set_dirty(false);
            c.set_discard_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_cancel_discard(move || {
        if let Some(a) = weak.upgrade() {
            a.global::<ConfigModel>().set_discard_open(false);
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_pick_icon(move || {
        if let Some(a) = weak.upgrade() {
            a.global::<ConfigModel>()
                .set_error("Synthetic gallery: no file chooser is opened".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_cancel_icon(move || {
        if let Some(a) = weak.upgrade() {
            let c = a.global::<ConfigModel>();
            c.set_picking(false);
            c.set_icon_choosing(false);
            c.set_icon_status("".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ConfigModel>().on_import_icon_path(move || {
        if let Some(a) = weak.upgrade() {
            a.global::<ConfigModel>()
                .set_error("Synthetic gallery: no file is read or imported".into());
        }
    });
    let weak = app.as_weak();
    app.global::<ExportModel>().on_export(move |_| {
        if let Some(a) = weak.upgrade() {
            let e = a.global::<ExportModel>();
            if e.get_busy() {
                return;
            }
            e.set_busy(true);
            e.set_cancelling(false);
            e.set_stage("Synthetic artifact export".into());
            e.set_result_path("".into());
            let weak = a.as_weak();
            slint::Timer::single_shot(Duration::from_millis(250), move || {
                if let Some(a) = weak.upgrade() {
                    let e = a.global::<ExportModel>();
                    e.set_busy(false);
                    if e.get_cancelling() {
                        e.set_cancelling(false);
                        e.set_stage("Cancelled".into());
                    } else {
                        e.set_result_path("/synthetic-only/gallery.mrpack".into());
                        e.set_result_name("gallery.mrpack".into());
                    }
                }
            });
        }
    });
    let weak = app.as_weak();
    app.global::<ExportModel>().on_cancel_job(move || {
        if let Some(a) = weak.upgrade() {
            a.global::<ExportModel>().set_cancelling(true);
        }
    });
    let weak = app.as_weak();
    app.global::<ExportModel>().on_clear_result(move || {
        if let Some(a) = weak.upgrade() {
            let e = a.global::<ExportModel>();
            e.set_result_path("".into());
            e.set_error("".into());
            e.set_warnings(list(vec![]));
        }
    });
}

// Original synthetic pixel head, not fetched/copied from a remote player skin.
#[allow(dead_code)]
pub fn player_fixture_head() -> slint::Image {
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(8, 8);
    for (i, p) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % 8, i / 8);
        let color = if y < 2 || x == 0 || x == 7 {
            [63, 45, 40, 255]
        } else if y == 4 && (x == 2 || x == 5) {
            [27, 42, 70, 255]
        } else if y == 6 && (3..=4).contains(&x) {
            [112, 63, 49, 255]
        } else {
            [210, 156, 113, 255]
        };
        *p = slint::Rgba8Pixel::new(color[0], color[1], color[2], color[3]);
    }
    slint::Image::from_rgba8(pixels)
}
#[allow(dead_code)]
fn project_players(app: &AppWindow) {
    players_presentation::project(app, |_| Some(player_fixture_head()));
}
/// UI-only fixture callbacks: no controller, disk, HTTP, server or clipboard.
#[allow(dead_code)]
pub fn wire_players_demo(app: &AppWindow) {
    use std::{cell::Cell, rc::Rc, time::Duration};
    let revision = Rc::new(Cell::new(0u64));
    macro_rules! callback {
        ($name:ident, |$a:ident $(,$arg:ident)*| $body:block) => {{
            let weak = app.as_weak();
            app.global::<PlayersModel>().$name(move |$($arg),*| { if let Some($a) = weak.upgrade() { $body } });
        }};
    }
    callback!(on_select_page, |a, page| {
        if players_presentation::select_page(&a, &page) {
            project_players(&a);
        }
    });
    callback!(on_navigate, |a, delta| {
        let m = a.global::<PlayersModel>();
        m.set_page_index(m.get_page_index().saturating_add(delta.clamp(-1, 1)));
        project_players(&a);
    });
    callback!(on_navigate_picker, |a, delta| {
        let m = a.global::<PlayersModel>();
        m.set_picker_index(m.get_picker_index().saturating_add(delta.clamp(-1, 1)));
        project_players(&a);
    });
    callback!(on_search_players, |a, query| {
        let m = a.global::<PlayersModel>();
        m.set_picker_query(query.chars().take(64).collect::<String>().into());
        m.set_picker_index(0);
        project_players(&a);
    });
    callback!(on_toggle_picker, |a| {
        let m = a.global::<PlayersModel>();
        if !m.get_busy() && m.get_ready() && a.global::<ServerView>().get_status() == "running" {
            m.set_picker_open(!m.get_picker_open());
            m.set_picker_query("".into());
            m.set_picker_index(0);
            project_players(&a);
        }
    });
    let rev = revision.clone();
    callback!(on_choose_player, |a, name| {
        if players_presentation::choose_player(&a, &name) {
            rev.set(rev.get() + 1);
            project_players(&a);
        }
    });
    let rev = revision.clone();
    callback!(on_input_edited, |a, field, text| {
        rev.set(rev.get() + 1);
        let m = a.global::<PlayersModel>();
        match field.as_str() {
            "op" => m.set_op_name(text),
            "whitelist" => m.set_whitelist_name(text),
            "ban" => m.set_ban_target(text),
            "ip" => m.set_ip_target(text),
            "command" => {
                m.set_can_send(services::server::players::action("command", &text, true).is_ok());
                m.set_command(text);
            }
            _ => {}
        }
    });
    callback!(on_refresh, |a| {
        let m = a.global::<PlayersModel>();
        if m.get_refreshing() || m.get_busy() {
            return;
        }
        m.set_refreshing(true);
        let weak = a.as_weak();
        slint::Timer::single_shot(Duration::from_millis(750), move || {
            if let Some(a) = weak.upgrade() {
                let m = a.global::<PlayersModel>();
                m.set_loading(false);
                m.set_ready(true);
                m.set_refreshing(false);
                m.set_error("".into());
                if a.global::<ServerView>().get_status() == "running"
                    && !m.get_online().iter().any(|r| r.name == "RefreshGuest")
                {
                    let mut rows = m.get_online().iter().collect::<Vec<_>>();
                    rows.push(OnlinePlayer {
                        name: "RefreshGuest".into(),
                        avatar: player_fixture_head(),
                        placeholder: false,
                    });
                    m.set_online(list(rows));
                }
                project_players(&a);
            }
        });
    });
    let rev = revision.clone();
    callback!(on_action, |a, kind, target| {
        let m = a.global::<PlayersModel>();
        if kind == "recover-ip"
            && m.get_ready()
            && !m.get_busy()
            && !m.get_is_proxy()
            && a.global::<ServerView>().get_status() == "stopped"
            && target.parse::<std::net::IpAddr>().is_ok()
        {
            m.set_banned_ips(list(
                m.get_banned_ips().iter().filter(|s| *s != target).collect(),
            ));
            project_players(&a);
            return;
        }
        if m.get_busy() || !m.get_ready() || a.global::<ServerView>().get_status() != "running" {
            return;
        }
        if kind == "pardon-ip" && target.parse::<std::net::Ipv6Addr>().is_ok() {
            m.set_error("Stop the server, then use Unban on the selected IP entry. Vanilla's command parser cannot pardon IPv6.".into());
            return;
        }
        if let Err(e) = services::server::players::action(&kind, &target, m.get_is_proxy()) {
            m.set_error(e.into());
            return;
        }
        let existing = match kind.as_str() {
            "op" => Some(m.get_ops()),
            "whitelist-add" => Some(m.get_whitelist()),
            "ban" => Some(m.get_banned()),
            "ban-ip" => Some(m.get_banned_ips()),
            _ => None,
        };
        if existing.is_some_and(|rows| rows.iter().any(|n| n.eq_ignore_ascii_case(&target))) {
            m.set_error("Player or address is already in this list".into());
            return;
        }
        if kind == "ban-ip-player" && !m.get_online().iter().any(|r| r.name == target) {
            m.set_error("Choose a currently online player".into());
            return;
        }
        m.set_busy(true);
        m.set_error("".into());
        let weak = a.as_weak();
        let revision = rev.clone();
        let captured = rev.get();
        slint::Timer::single_shot(Duration::from_millis(180), move || {
            if let Some(a) = weak.upgrade() {
                let m = a.global::<PlayersModel>();
                m.set_busy(false);
                if target == "FailFixture" {
                    m.set_error("Synthetic failure; input retained".into());
                    return;
                }
                let (model, add) = match kind.as_str() {
                    "op" => (m.get_ops(), true),
                    "deop" => (m.get_ops(), false),
                    "whitelist-add" => (m.get_whitelist(), true),
                    "whitelist-remove" => (m.get_whitelist(), false),
                    "ban" => (m.get_banned(), true),
                    "pardon" => (m.get_banned(), false),
                    "ban-ip" | "ban-ip-player" => (m.get_banned_ips(), true),
                    "pardon-ip" => (m.get_banned_ips(), false),
                    _ => (list(vec![]), false),
                };
                // This reserved documentation address is an explicit SYNTHETIC
                // fixture result, never a claimed association in production data.
                let value = if kind == "ban-ip-player" {
                    SharedString::from("198.51.100.42")
                } else {
                    target.clone()
                };
                let mut rows = model.iter().collect::<Vec<_>>();
                if add && !rows.iter().any(|n| n.eq_ignore_ascii_case(&value)) {
                    rows.push(value.clone());
                }
                if !add {
                    rows.retain(|n| !n.eq_ignore_ascii_case(&value));
                }
                let rows = list(rows);
                match kind.as_str() {
                    "op" | "deop" => m.set_ops(rows),
                    "whitelist-add" | "whitelist-remove" => m.set_whitelist(rows),
                    "ban" | "pardon" => m.set_banned(rows),
                    "ban-ip" | "ban-ip-player" | "pardon-ip" => m.set_banned_ips(rows),
                    _ => {}
                }
                if kind == "kick" || kind == "ban" {
                    m.set_online(list(
                        m.get_online().iter().filter(|r| r.name != target).collect(),
                    ));
                }
                if revision.get() == captured {
                    if m.get_op_name() == target {
                        m.set_op_name("".into());
                    }
                    if m.get_whitelist_name() == target {
                        m.set_whitelist_name("".into());
                    }
                    if m.get_ban_target() == target {
                        m.set_ban_target("".into());
                    }
                    if m.get_ip_target() == target {
                        m.set_ip_target("".into());
                    }
                }
                m.set_picker_open(false);
                project_players(&a);
            }
        });
    });
    callback!(on_send_command, |a| {
        let m = a.global::<PlayersModel>();
        if m.get_is_proxy()
            && m.get_ready()
            && !m.get_busy()
            && a.global::<ServerView>().get_status() == "running"
            && services::server::players::action("command", &m.get_command(), true).is_ok()
        {
            m.set_command("".into());
            m.set_can_send(false);
        }
    });
    if app.global::<PlayersModel>().get_loading() {
        let weak = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(1200), move || {
            if let Some(a) = weak.upgrade() {
                let m = a.global::<PlayersModel>();
                m.set_loading(false);
                m.set_ready(true);
                project_players(&a);
            }
        });
    }
}

#[allow(dead_code)]
pub struct LogsDemo {
    _presentation: Option<console_presentation::Presentation>,
    _timer: slint::Timer,
}
// Explicit opt-in native checkpoint fixture: pure memory, no server/file IO or
// clipboard. Twenty seconds to select page0; then evict200 at once and one/sec.
// The counter is deterministic, independent of wall-clock source timestamps.
#[allow(dead_code)]
pub fn wire_anchor_eviction(app: &AppWindow, logs: bool) -> LogsDemo {
    let publish = move |app: &AppWindow, first: usize| {
        let count = if logs { 600 } else { 8000 };
        let rows = (first..first + count)
            .map(|i| SharedString::from(format!("[INFO] anchor record {i} Ω")))
            .collect::<Vec<_>>();
        let ids = (first..first + count)
            .map(|i| SharedString::from(format!("anchor:{i}")))
            .collect::<Vec<_>>();
        macro_rules! set {
            ($model:ty) => {{
                let m = app.global::<$model>();
                m.set_source_row_ids(list(ids));
                m.set_source_lines(list(rows.clone()));
                m.set_lines(list(rows));
                m.invoke_present();
            }};
        }
        if logs {
            set!(LogsModel);
        } else {
            set!(ConsoleModel);
        }
    };
    publish(app, 0);
    let presentation = if logs {
        console_presentation::connect_logs(app)
    } else {
        console_presentation::connect(app)
    };
    let weak = app.as_weak();
    let timer = slint::Timer::default();
    let mut tick = 0;
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            tick += 1;
            if tick >= 20 {
                if let Some(app) = weak.upgrade() {
                    publish(&app, 200 + tick - 20);
                }
            }
        },
    );
    LogsDemo {
        _presentation: presentation,
        _timer: timer,
    }
}
#[allow(dead_code)]
pub fn wire_logs_demo(app: &AppWindow, live: bool) -> LogsDemo {
    use std::{cell::Cell, rc::Rc};
    let next = Rc::new(Cell::new(app.global::<LogsModel>().get_lines().row_count()));
    let append = {
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let m = app.global::<LogsModel>();
                let n = next.get();
                next.set(n + 1);
                let mut rows = m.get_source_lines().iter().collect::<Vec<_>>();
                let mut ids = m.get_source_row_ids().iter().collect::<Vec<_>>();
                rows.push(format!("[main/INFO]: Synthetic logs live record {n} — Ω").into());
                ids.push(format!("logs-demo:{n}").into());
                if rows.len() > 600 {
                    rows.remove(0);
                    ids.remove(0);
                }
                m.set_source_row_ids(list(ids));
                m.set_source_lines(list(rows.clone()));
                m.set_lines(list(rows));
                m.set_total_lines((n + 1).to_string().into());
                m.set_truncated(n >= 600);
            }
        }
    };
    let append = Rc::new(append);
    let refresh = append.clone();
    app.global::<LogsModel>().on_refresh(move || refresh());
    let weak = app.as_weak();
    app.global::<LogsModel>().on_copy(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<LogsModel>().invoke_copy_all();
        }
    });
    let timer = slint::Timer::default();
    if live {
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || append(),
        );
    }
    LogsDemo {
        _presentation: console_presentation::connect_logs(app),
        _timer: timer,
    }
}
