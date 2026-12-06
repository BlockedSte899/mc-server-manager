use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::services::api;
use crate::services::events::EventSink;
use crate::services::server::process::ProcessManager;
use crate::services::settings::Settings;
#[cfg(test)]
use crate::services::utils::paths::now_iso;

pub const META_FILE: &str = "server.json";
pub(crate) const BACKUP_STORE: &str = ".mcsm-server-backups";
pub(crate) const BACKUP_STORE_MARKER: &str = "mcsm-store-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerMeta {
    pub name: String,
    pub id: String,
    pub java: u32,
    pub core: String,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub build: Option<String>,
    pub jar: String,
    pub min_ram: i64,
    pub max_ram: i64,
    pub created_at: String,
    pub is_proxy: bool,
    pub source_url: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Auto-backup interval in days for all worlds of this server (0 = off).
    #[serde(default)]
    pub auto_backup_days: i64,
    /// Delete backups older than this many days (0 = keep forever).
    #[serde(default)]
    pub auto_backup_keep: i64,
    /// Explicit java executable for this server; falls back to [`ServerMeta::java`] when None.
    #[serde(default)]
    pub java_path: Option<String>,
    /// JVM flags preset for this server: "auto", "aikar", "vanilla", "custom".
    #[serde(default)]
    pub jvm_preset: String,
    /// Custom JVM arguments joined by spaces (when preset == "custom").
    #[serde(default)]
    pub jvm_args: String,
    /// Start this server automatically when the app launches (off by default).
    #[serde(default)]
    pub auto_start_on_boot: bool,
    /// Restart this server automatically if it dies unexpectedly (off by default).
    #[serde(default)]
    pub auto_restart_on_crash: bool,
    /// Time-based start/stop rules.
    #[serde(default)]
    pub schedule: Vec<ScheduleRule>,
}

/// A single "do X at HH:MM on <day>" rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleRule {
    /// Weekday short name (mon..sun) or "every".
    pub day: String,
    pub hour: u32,
    pub minute: u32,
    /// "start" or "stop".
    pub action: String,
}

impl ServerMeta {
    pub fn is_proxy(&self) -> bool {
        self.is_proxy || self.core == "velocity"
    }

    pub fn mod_folder(&self) -> &'static str {
        super::mods::capability(&self.core).folder
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateServerRequest {
    pub name: String,
    pub java: u32,
    #[serde(default)]
    pub java_path: Option<String>,
    pub core: String,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub min_ram: i64,
    pub max_ram: i64,
    pub accept_eula: bool,
    #[serde(default)]
    pub jvm_preset: Option<String>,
    #[serde(default)]
    pub jvm_args: Option<String>,
}

pub fn meta_path(dir: &Path) -> PathBuf {
    dir.join(META_FILE)
}

pub fn load_meta(dir: &Path) -> Option<ServerMeta> {
    let text = std::fs::read_to_string(meta_path(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_meta(dir: &Path, meta: &ServerMeta) -> Result<(), String> {
    use std::io::Write;
    // Preserve forward-compatible extension fields from the current file.
    let mut value = std::fs::read(meta_path(dir))
        .ok()
        .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let fields = serde_json::to_value(meta).map_err(|e| e.to_string())?;
    if let Some(fields) = fields.as_object() {
        value.extend(fields.clone());
    }
    let json = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(&json)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    file.persist(meta_path(dir)).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_servers(settings: &Settings) -> Vec<ServerMeta> {
    inventory(settings)
        .into_iter()
        .map(|entry| entry.meta)
        .collect()
}

/// Displayed rows retain their physical origin. A mismatched directory claiming
/// a sibling's ID disqualifies BOTH entries, not just the malformed one.
pub(crate) struct InventoryEntry {
    pub meta: ServerMeta,
    pub directory: std::sync::Arc<super::runtime::ExactDirectory>,
}
pub(crate) fn inventory(settings: &Settings) -> Vec<InventoryEntry> {
    let dir = settings.servers_dir();
    let mut out = Vec::new();
    let mut counts = std::collections::HashMap::<String, usize>::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            // Hidden staging is not a published server, including the short
            // metadata-last interval just before no-clobber publication.
            if (entry.file_name() == BACKUP_STORE
                && entry.path().join(BACKUP_STORE_MARKER).is_file())
                || entry.file_name().to_string_lossy().starts_with(".new-job-")
            {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(directory) = super::runtime::ExactDirectory::open(settings, &id) else {
                continue;
            };
            if let Ok(Some(meta)) = directory.delete_meta() {
                *counts.entry(meta.id.clone()).or_default() += 1;
                out.push((id, meta, directory));
            }
        }
    }
    let mut out = out
        .into_iter()
        .filter_map(|(id, meta, directory)| {
            (meta.id == id && counts.get(&meta.id) == Some(&1)).then_some(InventoryEntry {
                meta,
                directory: std::sync::Arc::new(directory),
            })
        })
        .collect::<Vec<_>>();
    out.sort_by_key(|a| a.meta.name.to_lowercase());
    out
}

pub fn find_server(settings: &Settings, id: &str) -> Result<ServerMeta, String> {
    let dir = settings.server_folder(id);
    load_meta(&dir).ok_or_else(|| format!("Server '{id}' not found"))
}

/// Deletes a server: when it is still running, it is stopped gracefully
/// first, then the whole server directory is removed. Deleting a server
/// whose folder is already gone is a successful no-op (idempotent), matching
/// the original desktop-shell command.
pub async fn delete_server(
    sink: &dyn EventSink,
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
) -> Result<(), String> {
    super::runtime::valid_id(id).map_err(|_| {
        format!("refusing to delete '{id}': folder is outside the servers directory")
    })?;
    let missing = || {
        std::fs::symlink_metadata(settings.server_folder(id))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    if missing() {
        // Keep the standalone missing-ID path idempotent. Don't retire an
        // existing same-ID session (including a replacement in progress).
        let configuration = pm.configuration.lock().await;
        pm.check_admission()?;
        super::runtime::check_directory(&configuration, settings)?;
        if pm.busy(id) || pm.running.lock().await.contains_key(id) || !missing() {
            return Err("Server configuration is being changed; retry when finished".into());
        }
        pm.forget_console(id);
        return Ok(());
    }
    let target = delete_target(settings, id)?;
    let lease = super::runtime::reserve(pm, settings, id, false).await?;
    delete_server_owned(sink, pm, settings, id, lease, target).await
}

fn delete_target(settings: &Settings, id: &str) -> Result<super::runtime::ExactDirectory, String> {
    let refusal = |why: &str| format!("refusing to delete '{id}': {why}");
    let directory = super::runtime::ExactDirectory::open(settings, id).map_err(|e| refusal(&e))?;
    check_delete_target(&directory, settings, id)?;
    Ok(directory)
}

fn check_delete_target(
    directory: &super::runtime::ExactDirectory,
    settings: &Settings,
    id: &str,
) -> Result<(), String> {
    directory.recheck(settings, id)?;
    let metadata = directory
        .delete_meta()
        .map_err(|why| format!("refusing to delete '{id}': {why}"))?;
    if metadata.is_none_or(|m| m.id != id) {
        return Err(format!(
            "refusing to delete '{id}': folder contains no matching {META_FILE}"
        ));
    }
    directory.recheck(settings, id)
}

/// Header confirmation owns a root/epoch ticket. A per-target reservation (not
/// a held configuration mutex) prevents root switches and same-ID replacement
/// through graceful Stop and the existing reserved filesystem removal.
pub(crate) async fn delete_server_guarded(
    sink: &dyn EventSink,
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    epoch: &std::sync::atomic::AtomicU64,
    expected: u64,
) -> Result<(), String> {
    let target = delete_target(settings, id)?;
    let lease = super::runtime::reserve(pm, settings, id, false).await?;
    if epoch.load(std::sync::atomic::Ordering::Acquire) != expected {
        return Err("Server directory changed; retry".into());
    }
    delete_server_owned(sink, pm, settings, id, lease, target).await
}
async fn delete_server_owned(
    sink: &dyn EventSink,
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    lease: super::runtime::Reservation,
    target: super::runtime::ExactDirectory,
) -> Result<(), String> {
    if lease.directory() != &target {
        return Err("Server directory changed; retry".into());
    }
    check_delete_target(&target, settings, id)?;
    // Best effort: a missing/already-stopped process is not a delete error.
    let _ = crate::services::server::process::stop(sink, pm, id).await;
    if pm.running.lock().await.contains_key(id) {
        return Err("Stop the server before this operation".into());
    }
    let pm = pm.clone();
    let settings = settings.clone();
    let id = id.to_string();
    // Recursive removal can be slow; move both the original directory
    // identity and the reservation into the non-cancellable worker.
    tokio::task::spawn_blocking(move || {
        let _operation = lease;
        check_delete_target(&target, &settings, &id)?;
        target.remove(&settings, &id)?;
        pm.forget_console(&id);
        Ok(())
    })
    .await
    .map_err(|e| format!("delete task failed: {e}"))?
}

/// Raw bytes of the server's `<folder>/server-icon.png`, if it exists and is
/// non-empty. Returns the raw PNG file contents — the UI layer owns decoding.
pub fn server_icon_png(settings: &Settings, id: &str) -> Option<Vec<u8>> {
    let path = settings.server_folder(id).join("server-icon.png");
    if !path.is_file() {
        return None;
    }
    std::fs::read(&path).ok().filter(|bytes| !bytes.is_empty())
}

pub fn default_server_properties(name: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    map.insert(
        "motd".to_string(),
        if name.is_empty() {
            "A Minecraft Server".to_string()
        } else {
            name.to_string()
        },
    );
    map.insert("server-port".to_string(), "25565".to_string());
    map.insert("online-mode".to_string(), "true".to_string());
    map.insert("level-name".to_string(), "world".to_string());
    map.insert("level-seed".to_string(), String::new());
    map.insert("gamemode".to_string(), "survival".to_string());
    map.insert("difficulty".to_string(), "easy".to_string());
    map.insert("max-players".to_string(), "20".to_string());
    map.insert("view-distance".to_string(), "10".to_string());
    map.insert("spawn-protection".to_string(), "16".to_string());
    map.insert("pvp".to_string(), "true".to_string());
    map.insert("allow-nether".to_string(), "true".to_string());
    map.insert("enable-command-block".to_string(), "false".to_string());
    map.insert("white-list".to_string(), "false".to_string());
    map.insert(
        "network-compression-threshold".to_string(),
        "256".to_string(),
    );
    map.insert("max-tick-time".to_string(), "60000".to_string());
    map.insert("require-resource-pack".to_string(), "false".to_string());
    map.insert("enable-query".to_string(), "false".to_string());
    map.insert("query.port".to_string(), "25565".to_string());
    map.insert("enable-rcon".to_string(), "false".to_string());
    map.insert("rcon.port".to_string(), "25575".to_string());
    map.insert("rcon.password".to_string(), String::new());
    map.insert("enable-status".to_string(), "true".to_string());
    map
}

/// Core download resolution.
pub(crate) enum Resolution {
    /// Straight jar download.
    Direct { url: String, filename: String },
    /// Download an installer then run it into the server dir.
    Installer { url: String, filename: String },
}

pub(crate) async fn resolve_core(
    _client: &reqwest::Client,
    core: &str,
    mc: &str,
    loader: &Option<String>,
) -> Result<Resolution, String> {
    // An empty string must be treated like "not selected" — otherwise the
    // installer URL is built with a blank loader ("neoforge--installer.jar").
    let loader = loader
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match core {
        "paper" => {
            let dl = api::paper::latest_build("paper", mc).await?;
            Ok(Resolution::Direct {
                url: dl.url,
                filename: dl.name,
            })
        }
        "velocity" => {
            let dl = api::paper::latest_build("velocity", mc).await?;
            Ok(Resolution::Direct {
                url: dl.url,
                filename: dl.name,
            })
        }
        "vanilla" => {
            let url = api::vanilla::server_url(mc).await?;
            Ok(Resolution::Direct {
                url,
                filename: "server.jar".to_string(),
            })
        }
        "purpur" => {
            let build = api::purpur::latest_build(mc).await?;
            Ok(Resolution::Direct {
                url: api::purpur::download_url(mc, build),
                filename: format!("purpur-{mc}-{build}.jar"),
            })
        }
        "spigot" => Ok(Resolution::Direct {
            url: api::bukkit::spigot_url(mc),
            filename: format!("spigot-{mc}.jar"),
        }),
        "bukkit" => Ok(Resolution::Direct {
            url: api::bukkit::craftbukkit_url(mc),
            filename: format!("craftbukkit-{mc}.jar"),
        }),
        "forge" => {
            let loader = loader.clone().ok_or("forge loader version required")?;
            Ok(Resolution::Installer {
                url: api::forge::installer_url(mc, &loader),
                filename: format!("forge-{mc}-{loader}-installer.jar"),
            })
        }
        "neoforge" => {
            let loader = loader.clone().ok_or("neoforge loader version required")?;
            Ok(Resolution::Installer {
                url: api::forge::neoforge_installer_url(&loader),
                filename: format!("neoforge-{loader}-installer.jar"),
            })
        }
        "fabric" => {
            if loader.is_none() {
                return Err("fabric loader version required".into());
            }
            let iv = api::fabric::fabric_installer_latest().await?;
            Ok(Resolution::Installer {
                url: api::fabric::fabric_installer_url(&iv),
                filename: format!("fabric-installer-{iv}.jar"),
            })
        }
        "quilt" => {
            if loader.is_none() {
                return Err("quilt loader version required".into());
            }
            let iv = api::fabric::quilt_installer_latest().await?;
            Ok(Resolution::Installer {
                url: api::fabric::quilt_installer_url(&iv),
                filename: format!("quilt-installer-{iv}.jar"),
            })
        }
        other => Err(format!("unsupported core: {other}")),
    }
}

/// Runs the Forge/NeoForge installer for a directory and returns the server jar name.
pub async fn install_forge(
    sink: &dyn EventSink,
    java: &Path,
    server_dir: &Path,
    core: &str,
    _mc: &str,
    _loader: &str,
    installer_filename: &str,
) -> Result<Option<String>, String> {
    let installer = server_dir.join(installer_filename);
    if !installer.exists() {
        return Err("installer.jar missing".into());
    }
    sink.stage(
        server_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("install"),
        "installing-loader",
    );
    let mut cmd = tokio::process::Command::new(java);
    cmd.kill_on_drop(true);
    crate::services::utils::console::hide_console(&mut cmd);
    cmd.arg("-jar")
        .arg(&installer)
        .arg("--installServer")
        .current_dir(server_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::services::server::installers::run_installer(&mut cmd, core).await?;
    let _ = std::fs::remove_file(&installer);
    // Modern Forge/NeoForge have no runnable jar: the installer leaves an
    // args file (run.sh does `java @libraries/.../unix_args.txt`). Prefer it;
    // fall back to a plain jar for older installer layouts.
    if let Some(args) = crate::services::server::installers::detect_args_file(server_dir, core) {
        return Ok(Some(args));
    }
    Ok(crate::services::server::installers::detect_server_jar(
        server_dir, core,
    ))
}

/// Swaps a server to a different Minecraft version (and loader build when the
/// core needs one) in place. The world, configs and plugins/mods are left
/// untouched; only the server jar is replaced and the metadata updated.
pub async fn change_version(
    sink: &dyn EventSink,
    settings: &Settings,
    meta: &ServerMeta,
    mc_version: &str,
    loader_version: &Option<String>,
) -> Result<ServerMeta, String> {
    change_version_cancellable(
        sink,
        settings,
        meta,
        mc_version,
        loader_version,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .await
}
pub async fn change_version_cancellable(
    sink: &dyn EventSink,
    settings: &Settings,
    meta: &ServerMeta,
    mc_version: &str,
    loader_version: &Option<String>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ServerMeta, String> {
    validate_version(meta, mc_version, loader_version)?;
    crate::services::provision::check_cancel(cancel)?;
    let client = api::client();
    let core = meta.core.to_lowercase();
    let resolution = tokio::select! {result=resolve_core(
        &client,
        &core,
        mc_version.trim(),
        loader_version,
    )=>result?,_=crate::services::lifecycle::cancelled(cancel)=>return Err("Job cancelled".into())};
    change_version_resolved_with_cancel(
        sink,
        settings,
        meta,
        mc_version,
        loader_version,
        resolution,
        cancel,
    )
    .await
}

// Resolution seam for local HTTP failure/commit tests. The staging and commit
// path below is exactly the one used by production, not a fake write callback.
#[cfg(test)]
async fn change_version_resolved(
    sink: &dyn EventSink,
    settings: &Settings,
    meta: &ServerMeta,
    mc_version: &str,
    loader_version: &Option<String>,
    resolution: Resolution,
) -> Result<ServerMeta, String> {
    change_version_resolved_with_cancel(
        sink,
        settings,
        meta,
        mc_version,
        loader_version,
        resolution,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .await
}
async fn change_version_resolved_with_cancel(
    sink: &dyn EventSink,
    settings: &Settings,
    meta: &ServerMeta,
    mc_version: &str,
    loader_version: &Option<String>,
    resolution: Resolution,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ServerMeta, String> {
    validate_version(meta, mc_version, loader_version)?;
    crate::services::provision::check_cancel(cancel)?;
    let client = api::client();
    let core = meta.core.to_lowercase();
    let mc = mc_version.trim().to_string();

    let dir = settings.server_folder(&meta.id);
    // Resolve and install away from the active runtime. A failed download or
    // installer must never truncate the old vanilla server.jar/libraries.
    let staging = tempfile::Builder::new()
        .prefix(".core-staging-")
        .tempdir_in(&dir)
        .map_err(|e| e.to_string())?;
    let work = staging.path().join(&meta.id);
    std::fs::create_dir(&work).map_err(|e| e.to_string())?;
    let old_jar = meta.jar.clone();
    let stage_key = format!("server:{}:core", meta.id);
    sink.stage(&meta.id, "downloading-core");

    let mut updated = meta.clone();
    let new_jar = match resolution {
        Resolution::Direct { url, filename } => {
            safe_relative(&filename)?;
            let jar = filename;
            crate::services::utils::download::download_cancellable(
                &client,
                &url,
                &work.join(&jar),
                Some(sink),
                &stage_key,
                cancel,
            )
            .await?;
            jar
        }
        Resolution::Installer { url, filename } => {
            safe_relative(&filename)?;
            crate::services::utils::download::download_cancellable(
                &client,
                &url,
                &work.join(&filename),
                Some(sink),
                &stage_key,
                cancel,
            )
            .await?;
            let java = crate::services::server::java::server_java(
                settings,
                meta.java_path.as_deref(),
                meta.java,
            )
            .await?;
            crate::services::provision::check_cancel(cancel)?;
            let loader = loader_version.as_deref().unwrap_or_default();
            let j = match core.as_str() {
                "forge" | "neoforge" => {
                    install_forge(sink, &java, &work, &core, &mc, loader, &filename).await?
                }
                "fabric" => Some(
                    crate::services::server::installers::install_fabric(
                        &java,
                        &work,
                        &work.join(&filename),
                        &mc,
                        loader,
                    )
                    .await?,
                ),
                "quilt" => Some(
                    crate::services::server::installers::install_quilt(
                        &java,
                        &work,
                        &work.join(&filename),
                        &mc,
                        loader,
                    )
                    .await?,
                ),
                _ => None,
            };
            j.ok_or("unable to locate installed server jar")?
        }
    };

    crate::services::provision::check_cancel(cancel)?;

    safe_relative(&new_jar)?;
    if !work.join(&new_jar).is_file() {
        return Err("Installer did not create the server runtime".into());
    }
    if matches!(core.as_str(), "fabric" | "quilt") && !work.join("server.jar").is_file() {
        return Err("Installer did not download the Minecraft game jar".into());
    }
    let runtime = format!(".runtime-{}", uuid::Uuid::new_v4().simple());
    // Forge's argfile references libraries relative to the server cwd. Keep
    // that cwd (worlds/configs), prefix only paths in this new private runtime.
    if new_jar.ends_with("unix_args.txt") {
        let args = std::fs::read_to_string(work.join(&new_jar)).map_err(|e| e.to_string())?;
        std::fs::write(work.join(&new_jar), scope_forge_argfile(&args, &runtime))
            .map_err(|e| e.to_string())?;
    }
    std::fs::rename(&work, dir.join(&runtime)).map_err(|e| e.to_string())?;
    updated.mc_version = mc;
    updated.loader_version = loader_version.clone();
    updated.jar = format!("{runtime}/{new_jar}");
    updated.build = None;
    if let Err(error) = save_meta(&dir, &updated) {
        let _ = std::fs::remove_dir_all(dir.join(&runtime));
        return Err(error);
    }
    // Metadata points at the new runtime before touching the old artifact.
    if !old_jar.is_empty()
        && old_jar != updated.jar
        && !old_jar.starts_with(".zinc-core-")
        && safe_relative(&old_jar).is_ok()
    {
        let old_path = dir.join(&old_jar);
        if old_path.is_file()
            && !old_path.is_symlink()
            && old_path.canonicalize().ok().is_some_and(|p| {
                dir.canonicalize()
                    .ok()
                    .is_some_and(|root| p.starts_with(root))
            })
        {
            let _ = std::fs::remove_file(old_path);
        }
    }
    sink.stage(&meta.id, "done");
    Ok(updated)
}

/// Retain the installer's Java-argfile quoting/comments. Runtime names are
/// relative ASCII UUIDs (not Path::display), so spaces in the server directory
/// and Windows path separators cannot inject an unquoted absolute path.
/// Java property names and the installer's `libraries` directory are case-sensitive.
fn scope_forge_argfile(args: &str, runtime: &str) -> String {
    fn token(value: &str, runtime: &str) -> String {
        if value.replace(['\'', '"'], "") == "-DlibraryDirectory=libraries" {
            return value.replacen("libraries", &format!("{runtime}/libraries"), 1);
        }
        let mut result = String::new();
        let mut tail = value;
        let mut previous = None;
        while !tail.is_empty() {
            let boundary = previous.is_none_or(|c| matches!(c, '=' | ':' | ';' | '\'' | '"'));
            if boundary && (tail.starts_with("libraries/") || tail.starts_with("libraries\\")) {
                let windows_separator = tail.starts_with("libraries\\");
                result.push_str(runtime);
                result.push_str("/libraries/");
                tail = &tail[10..];
                // Java argfiles can encode a Windows separator as `\\\\`.
                if windows_separator {
                    tail = tail.strip_prefix('\\').unwrap_or(tail);
                }
                previous = Some('/');
            } else {
                let Some(c) = tail.chars().next() else { break };
                result.push(c);
                previous = Some(c);
                tail = &tail[c.len_utf8()..];
            }
        }
        result
    }
    let mut result = String::new();
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    for (index, c) in args.char_indices() {
        if comment {
            result.push(c);
            start = index + c.len_utf8();
            comment = c != '\n';
        } else if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() && (c.is_whitespace() || c == '#') {
            result.push_str(&token(&args[start..index], runtime));
            result.push(c);
            start = index + c.len_utf8();
            comment = c == '#';
        }
    }
    result.push_str(&token(&args[start..], runtime));
    result
}

pub fn safe_relative(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.contains(['\\', '\0', '\r', '\n'])
        || !Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err("Unsafe runtime filename".into());
    }
    Ok(())
}
pub fn validate_version(
    meta: &ServerMeta,
    mc: &str,
    loader: &Option<String>,
) -> Result<(), String> {
    super::runtime::valid_id(&meta.id)?;
    let token = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'+'))
            && s != "."
            && s != ".."
    };
    if !token(mc.trim()) || loader.as_ref().is_some_and(|l| !token(l)) {
        return Err("Invalid version identifier".into());
    }
    if crate::services::catalog::needs_loader(&meta.core) && loader.is_none() {
        return Err("Loader version is required".into());
    }
    if mc.trim() == meta.mc_version && loader == &meta.loader_version {
        return Err("The server is already on that version".into());
    }
    safe_relative(&meta.jar)?;
    Ok(())
}

/// Creates a server folder, downloads the core, writes eula/properties/meta.
pub async fn create_server(
    sink: &dyn EventSink,
    settings: &Settings,
    req: CreateServerRequest,
) -> Result<ServerMeta, String> {
    crate::services::provision::legacy(sink, settings, Some(req), None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::events::{ChannelSink, StderrSink};

    const FORGE_ARGS: &str = "# Forge 1.20.1: libraries/comment.jar stays a comment\n-p libraries/cpw/mods/bootstraplauncher.jar:libraries/cpw/mods/securejarhandler.jar\n--add-modules ALL-MODULE-PATH\n-DlibraryDirectory=libraries\n-DlegacyClassPath=\"libraries/net/minecraft/server.jar:libraries/with spaces/dependency.jar\"\ncpw.mods.bootstraplauncher.BootstrapLauncher\n--launchTarget forgeserver\n";

    #[tokio::test]
    async fn spigot_bukkit_resolution_is_prebuilt_getbukkit_not_a_local_installer() {
        // Pure resolution branches only: never download, install, spawn Java,
        // access a server directory or assume that an upstream build exists.
        let client = api::client();
        for mc in ["1.21.1", "1.20.4"] {
            for (core, filename) in [("spigot", "spigot"), ("bukkit", "craftbukkit")] {
                let resolved = resolve_core(&client, core, mc, &None).await.unwrap();
                match resolved {
                    Resolution::Direct { url, filename: jar } => {
                        assert_eq!(
                            url,
                            format!(
                                "https://download.getbukkit.org/{filename}/{filename}-{mc}.jar"
                            )
                        );
                        assert_eq!(jar, format!("{filename}-{mc}.jar"));
                    }
                    Resolution::Installer { .. } => {
                        panic!("{core} must not claim a local BuildTools installer")
                    }
                }
            }
        }
    }

    #[test]
    fn forge_argfile_scopes_directory_modulepath_classpath_and_keeps_quoting() {
        let args = scope_forge_argfile(FORGE_ARGS, ".runtime-test");
        assert_eq!(args, "# Forge 1.20.1: libraries/comment.jar stays a comment\n-p .runtime-test/libraries/cpw/mods/bootstraplauncher.jar:.runtime-test/libraries/cpw/mods/securejarhandler.jar\n--add-modules ALL-MODULE-PATH\n-DlibraryDirectory=.runtime-test/libraries\n-DlegacyClassPath=\".runtime-test/libraries/net/minecraft/server.jar:.runtime-test/libraries/with spaces/dependency.jar\"\ncpw.mods.bootstraplauncher.BootstrapLauncher\n--launchTarget forgeserver\n");
        for original in [
            "-DlibraryDirectory=\"libraries\"",
            "\"-DlibraryDirectory=libraries\"",
            "'-DlibraryDirectory=libraries'",
        ] {
            assert_eq!(
                scope_forge_argfile(original, ".runtime-test"),
                original.replace("libraries", ".runtime-test/libraries")
            );
        }
        assert_eq!(
            scope_forge_argfile(
                r#"-cp "libraries\\with spaces\\a.jar;libraries\\b.jar""#,
                ".runtime-test"
            ),
            r#"-cp ".runtime-test/libraries/with spaces\\a.jar;.runtime-test/libraries/b.jar""#
        );
        let untouched = "-Dlibrarydirectory=libraries -DlibraryDirectory=Libraries /other/libraries/a.jar notlibraries/a.jar";
        assert_eq!(scope_forge_argfile(untouched, ".runtime-test"), untouched);
    }

    /// An isolated settings instance whose servers dir lives in a fresh temp
    /// folder, plus the created folder itself.
    fn test_settings(tag: &str) -> (Settings, std::path::PathBuf) {
        let mut settings = Settings::default();
        let dir = std::env::temp_dir().join(format!(
            "mcsm-manager-test-{tag}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        settings.servers_dir = dir.to_string_lossy().into_owned();
        (settings, dir)
    }

    /// A minimal but valid meta saved into `dir` (folder id "srv").
    fn save_test_meta(settings: &Settings) {
        let dir = settings.server_folder("srv");
        std::fs::create_dir_all(&dir).unwrap();
        let meta = ServerMeta {
            name: "Test".into(),
            id: "srv".into(),
            java: 17,
            core: "vanilla".into(),
            mc_version: "1.20.4".into(),
            loader_version: None,
            build: None,
            jar: "server.jar".into(),
            min_ram: 512,
            max_ram: 1024,
            created_at: now_iso(),
            is_proxy: false,
            source_url: None,
            warnings: Vec::new(),
            auto_backup_days: 0,
            auto_backup_keep: 0,
            java_path: None,
            jvm_preset: "auto".into(),
            jvm_args: String::new(),
            auto_start_on_boot: false,
            auto_restart_on_crash: false,
            schedule: Vec::new(),
        };
        save_meta(&dir, &meta).unwrap();
    }

    #[tokio::test]
    async fn guarded_delete_rejects_stale_epoch_without_touching_files_or_leaking_reservation() {
        let (settings, dir) = test_settings("guarded-delete");
        save_test_meta(&settings);
        let pm = ProcessManager::default();
        let sink = StderrSink::new();
        let epoch = std::sync::atomic::AtomicU64::new(2);
        assert!(
            delete_server_guarded(&sink, &pm, &settings, "srv", &epoch, 1)
                .await
                .is_err()
        );
        assert!(settings.server_folder("srv").join("server.json").is_file());
        assert!(!pm.has_operations());
        delete_server_guarded(&sink, &pm, &settings, "srv", &epoch, 2)
            .await
            .unwrap();
        assert!(!settings.server_folder("srv").exists());
        assert!(!pm.has_operations());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn delete_server_removes_folder_and_is_idempotent() {
        let (settings, dir) = test_settings("delete");
        save_test_meta(&settings);
        let folder = settings.server_folder("srv");
        assert!(folder.is_dir());

        // Not running: delete succeeds and removes the folder.
        let pm = ProcessManager::default();
        let sink = StderrSink::new();
        delete_server(&sink, &pm, &settings, "srv").await.unwrap();
        assert!(!folder.is_dir());

        // Deleting again (folder gone, meta gone) is still Ok.
        delete_server(&sink, &pm, &settings, "srv").await.unwrap();
        assert!(!folder.is_dir());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn delete_and_reservation_reject_sibling_alias_and_mismatched_metadata() {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Settings::default()
        };
        save_test_meta(&settings);
        let server = settings.server_folder("srv");
        let alias = settings.server_folder("alias");
        std::os::unix::fs::symlink(&server, &alias).unwrap();
        let pm = ProcessManager::default();
        assert!(
            crate::services::server::runtime::reserve(&pm, &settings, "alias", false)
                .await
                .is_err()
        );
        assert!(delete_server(&StderrSink, &pm, &settings, "alias")
            .await
            .is_err());
        assert!(delete_server_guarded(
            &StderrSink,
            &pm,
            &settings,
            "alias",
            &std::sync::atomic::AtomicU64::new(0),
            0
        )
        .await
        .is_err());
        std::fs::remove_file(&alias).unwrap();
        std::fs::create_dir(&alias).unwrap();
        std::fs::copy(meta_path(&server), meta_path(&alias)).unwrap();
        assert!(delete_server(&StderrSink, &pm, &settings, "alias")
            .await
            .unwrap_err()
            .contains("no matching"));
        assert!(server.is_dir() && alias.is_dir() && !pm.has_operations());
        delete_server(&StderrSink, &pm, &settings, "srv")
            .await
            .unwrap();
        assert!(!server.exists() && alias.is_dir());
    }

    #[test]
    fn delete_worker_rechecks_the_admitted_directory_after_await() {
        for alias in [false, cfg!(unix)] {
            let root = tempfile::tempdir().unwrap();
            let settings = Settings {
                servers_dir: root.path().to_string_lossy().into(),
                ..Settings::default()
            };
            save_test_meta(&settings);
            let server = settings.server_folder("srv");
            let retired = settings.server_folder("former");
            let other = settings.server_folder("other");
            std::fs::create_dir(&other).unwrap();
            std::fs::copy(meta_path(&server), meta_path(&other)).unwrap();
            let runner = tokio::runtime::Builder::new_current_thread()
                .max_blocking_threads(1)
                .enable_all()
                .build()
                .unwrap();
            runner.block_on(async {
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                let (release_tx, release_rx) = std::sync::mpsc::channel();
                let block = tokio::task::spawn_blocking(move || {
                    ready_tx.send(()).unwrap();
                    let _ = release_rx.recv();
                });
                ready_rx.await.unwrap();
                let pm = ProcessManager::default();
                let delete = tokio::spawn({
                    let pm = pm.clone();
                    let settings = settings.clone();
                    async move { delete_server(&StderrSink, &pm, &settings, "srv").await }
                });
                // On this current-thread runtime the job has run through
                // Stop to the occupied blocking queue before it yields.
                while !pm.busy("srv") {
                    assert!(!delete.is_finished());
                    tokio::task::yield_now().await;
                }
                std::fs::rename(&server, &retired).unwrap();
                match alias {
                    #[cfg(unix)]
                    true => std::os::unix::fs::symlink(&other, &server).unwrap(),
                    _ => {
                        std::fs::create_dir(&server).unwrap();
                        std::fs::copy(meta_path(&retired), meta_path(&server)).unwrap();
                    }
                }
                release_tx.send(()).unwrap();
                block.await.unwrap();
                assert!(delete.await.unwrap().unwrap_err().contains("changed"));
                assert!(
                    meta_path(&server).is_file()
                        && meta_path(&retired).is_file()
                        && meta_path(&other).is_file()
                );
                assert!(!pm.has_operations());
            });
        }
    }

    #[test]
    fn cancelled_queued_delete_retains_reservation_until_blocking_removal() {
        use crate::{
            app_core::CoreState,
            services::server::runtime::{self, VersionBackend},
        };
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        struct Counter(AtomicUsize);
        struct Release(Option<std::sync::mpsc::Sender<()>>);
        impl Drop for Release {
            fn drop(&mut self) {
                if let Some(tx) = self.0.take() {
                    let _ = tx.send(());
                }
            }
        }
        impl VersionBackend for Counter {
            fn change(
                &self,
                _: crate::services::events::SharedSink,
                _: Settings,
                _: ServerMeta,
                _: String,
                _: Option<String>,
            ) -> crate::services::catalog::Job<Result<ServerMeta, String>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Err("unexpected backend".into()) })
            }
        }
        let root = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Settings::default()
        };
        save_test_meta(&settings);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        rt.block_on(async {
            let core = Arc::new(CoreState::new(settings.clone()));
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let release = Release(Some(release_tx));
            let blocker = tokio::task::spawn_blocking(move || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
            entered_rx.await.unwrap();
            let job = tokio::spawn({
                let core = core.clone();
                let settings = settings.clone();
                async move { delete_server(&StderrSink, &core.process, &settings, "srv").await }
            });
            while !core.process.busy("srv") {
                tokio::task::yield_now().await;
            }
            // The single blocking thread is occupied: deletion is queued and
            // cannot finish. Aborting the waiter must not drop its guard.
            job.abort();
            assert!(job.await.unwrap_err().is_cancelled());
            assert!(core.process.busy("srv"));
            assert!(settings.server_folder("srv").exists());
            assert!(runtime::reserve(&core.process, &settings, "srv", false)
                .await
                .is_err());
            let meta = find_server(&settings, "srv").unwrap();
            assert!(crate::services::server::process::start(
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
            let backend = Arc::new(Counter(AtomicUsize::new(0)));
            assert!(runtime::apply(
                &core.process,
                &settings,
                "srv",
                "1.21.1".into(),
                None,
                Arc::new(StderrSink),
                backend.clone()
            )
            .await
            .unwrap_err()
            .contains("being changed"));
            assert_eq!(backend.0.load(Ordering::SeqCst), 0);
            let drained = tokio::task::spawn_blocking(|| ());
            drop(release);
            blocker.await.unwrap();
            drained.await.unwrap();
            assert!(!core.process.busy("srv"));
            assert!(!settings.server_folder("srv").exists());
            delete_server(&StderrSink, &core.process, &settings, "srv")
                .await
                .unwrap();
        });
    }

    #[tokio::test]
    async fn delete_server_of_unknown_id_is_ok() {
        let (settings, dir) = test_settings("delete-unknown");
        let pm = ProcessManager::default();
        let sink = StderrSink::new();
        delete_server(&sink, &pm, &settings, "nope").await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The id from server.json may resolve to another (or outer) directory;
    /// deletion must refuse anything that is not a genuine server folder
    /// inside the servers dir.
    #[tokio::test]
    async fn delete_server_refuses_folder_without_meta() {
        let (settings, dir) = test_settings("delete-no-meta");
        // A directory inside the servers dir but without server.json.
        let bare = settings.server_folder("bare");
        std::fs::create_dir_all(&bare).unwrap();
        let pm = ProcessManager::default();
        let sink = StderrSink::new();
        let err = delete_server(&sink, &pm, &settings, "bare")
            .await
            .unwrap_err();
        assert!(err.contains("refusing to delete"), "err = {err}");
        assert!(bare.is_dir(), "folder must not be removed");

        // A path escaping the servers dir via ../ is refused, even though
        // the (already existing) target is a directory.
        let outside = settings.servers_dir().join("../delete-escape-target");
        std::fs::create_dir_all(&outside).unwrap();
        let err = delete_server(&sink, &pm, &settings, "../delete-escape-target")
            .await
            .unwrap_err();
        assert!(err.contains("outside the servers directory"), "err = {err}");
        assert!(outside.is_dir(), "outer folder must not be removed");

        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn server_icon_png_reads_non_empty_file_only() {
        let (settings, dir) = test_settings("icon");
        let folder = settings.server_folder("srv");
        std::fs::create_dir_all(&folder).unwrap();

        // No icon at all.
        assert!(server_icon_png(&settings, "srv").is_none());
        // Empty icon file is treated as "no icon".
        std::fs::write(folder.join("server-icon.png"), b"").unwrap();
        assert!(server_icon_png(&settings, "srv").is_none());
        // A non-empty file comes back byte-for-byte.
        let payload: Vec<u8> = (0u8..=255).cycle().take(1024).collect();
        std::fs::write(folder.join("server-icon.png"), &payload).unwrap();
        assert_eq!(server_icon_png(&settings, "srv").unwrap(), payload);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn channel_sink_events_are_delivered_during_delete() {
        // delete_server reports through the EventSink boundary; check the
        // stop/status events land on a ChannelSink receiver (not running →
        // stop is a no-op, so nothing must arrive).
        let (sink, mut rx) = ChannelSink::channel();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (settings, dir) = test_settings("delete-sink");
        rt.block_on(delete_server(
            &sink,
            &ProcessManager::default(),
            &settings,
            "x",
        ))
        .unwrap();
        assert!(rx.try_recv().is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    async fn http_fixture(body: &'static [u8], claimed: usize) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req = [0; 2048];
            let _ = stream.read(&mut req).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(header.as_bytes()).await.unwrap();
            stream.write_all(body).await.unwrap();
        });
        format!("http://{address}/server.jar")
    }
    #[tokio::test]
    async fn native_version_staging_preserves_old_jar_and_meta_on_partial_download_then_commits() {
        let (settings, root) = test_settings("staged-version");
        save_test_meta(&settings);
        let folder = settings.server_folder("srv");
        std::fs::write(folder.join("server.jar"), "old jar").unwrap();
        std::fs::write(folder.join("world-marker"), "world unchanged").unwrap();
        let old = std::fs::read(folder.join(META_FILE)).unwrap();
        let meta = find_server(&settings, "srv").unwrap();
        let (sink, mut events) = ChannelSink::channel();
        let result = change_version_resolved(
            &sink,
            &settings,
            &meta,
            "1.21.1",
            &None,
            Resolution::Direct {
                url: http_fixture(b"partial", 1000).await,
                filename: "server.jar".into(),
            },
        )
        .await;
        assert!(result.is_err());
        assert_eq!(
            std::fs::read(folder.join("server.jar")).unwrap(),
            b"old jar"
        );
        assert_eq!(std::fs::read(folder.join(META_FILE)).unwrap(), old);
        assert!(!std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".core-staging")));
        let updated = change_version_resolved(
            &sink,
            &settings,
            &meta,
            "1.21.1",
            &None,
            Resolution::Direct {
                url: http_fixture(b"complete", 8).await,
                filename: "server.jar".into(),
            },
        )
        .await
        .unwrap();
        assert!(updated.jar.starts_with(".runtime-"));
        assert_eq!(
            std::fs::read(folder.join(&updated.jar)).unwrap(),
            b"complete"
        );
        assert!(!folder.join("server.jar").exists());
        assert_eq!(find_server(&settings, "srv").unwrap().mc_version, "1.21.1");
        assert_eq!(
            std::fs::read(folder.join("world-marker")).unwrap(),
            b"world unchanged"
        );
        let mut done = false;
        while let Ok(event) = events.try_recv() {
            match event {
                crate::services::events::SinkEvent::Stage { id, stage } => {
                    assert_eq!(id, "srv");
                    done |= stage == "done";
                }
                crate::services::events::SinkEvent::Progress { key, .. } => {
                    assert_eq!(key, "server:srv:core")
                }
                _ => {}
            }
        }
        assert!(done);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn version_validation_allows_missing_old_loader_but_refuses_traversal_and_missing_new_loader() {
        let (settings, root) = test_settings("version-validation");
        save_test_meta(&settings);
        let mut meta = find_server(&settings, "srv").unwrap();
        meta.core = "fabric".into();
        assert!(validate_version(&meta, &meta.mc_version, &Some("0.16.0".into())).is_ok());
        assert!(validate_version(&meta, "1.21.1", &None).is_err());
        for token in ["../bad", "/bad", "..", "x\\y", "x/y", "x\0y"] {
            assert!(validate_version(&meta, token, &Some("0.16.0".into())).is_err());
        }
        meta.jar = "../../world".into();
        assert!(validate_version(&meta, "1.21.1", &Some("0.16.0".into())).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn quit_cancels_native_version_download_before_commit_and_keeps_admission_until_cleanup()
    {
        use crate::{
            app_core::{self, CoreState},
            services::server::runtime,
        };
        use std::{sync::Arc, time::Duration};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (settings, root) = test_settings("quit-version");
        save_test_meta(&settings);
        let folder = settings.server_folder("srv");
        std::fs::write(folder.join("server.jar"), "old runtime").unwrap();
        std::fs::write(folder.join("world-marker"), "old world").unwrap();
        let metadata = std::fs::read(folder.join("server.json")).unwrap();
        let core = Arc::new(CoreState::new(settings.clone()));
        let sink: crate::services::events::SharedSink = Arc::new(StderrSink);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/fixture", listener.local_addr().unwrap());
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).await;
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\npartial").await.unwrap();
            let _ = entered.send(());
            let _ = wait.await;
        });
        let change = tokio::spawn({
            let core = core.clone();
            let sink = sink.clone();
            let settings = settings.clone();
            async move {
                let _operation = runtime::reserve(&core.process, &settings, "srv", true).await?;
                let meta = find_server(&settings, "srv")?;
                change_version_resolved_with_cancel(
                    sink.as_ref(),
                    &settings,
                    &meta,
                    "1.21.1",
                    &None,
                    Resolution::Direct {
                        url,
                        filename: "server.jar".into(),
                    },
                    &core.quitting,
                )
                .await
            }
        });
        tokio::time::timeout(Duration::from_secs(3), ready)
            .await
            .unwrap()
            .unwrap();
        assert!(core.process.busy("srv"));
        let shutdown = tokio::spawn(app_core::shutdown_all(core.clone(), sink));
        assert!(tokio::time::timeout(Duration::from_secs(3), change)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        tokio::time::timeout(Duration::from_secs(3), shutdown)
            .await
            .unwrap()
            .unwrap();
        let _ = release.send(());
        server.await.unwrap();
        assert!(!core.process.has_operations());
        assert_eq!(std::fs::read(folder.join("server.json")).unwrap(), metadata);
        assert_eq!(
            std::fs::read(folder.join("server.jar")).unwrap(),
            b"old runtime"
        );
        assert_eq!(
            std::fs::read(folder.join("world-marker")).unwrap(),
            b"old world"
        );
        assert!(!std::fs::read_dir(&folder).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".core-staging-")));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn native_loader_staging_keeps_world_cwd_and_scopes_forge_libraries() {
        use std::os::unix::fs::PermissionsExt;
        for core in ["fabric", "quilt", "forge"] {
            let (settings, root) = test_settings(&format!("native {core} with spaces"));
            save_test_meta(&settings);
            let folder = settings.server_folder("srv");
            std::fs::write(folder.join("server.jar"), "old").unwrap();
            std::fs::write(folder.join("world-marker"), "world").unwrap();
            let java = root.join("fake installer java");
            std::fs::write(
                &java,
                r#"#!/bin/sh
dir=
while [ $# -gt 0 ]; do
case "$1" in
-dir) shift; dir="$1";;
--install-dir=*) dir="${1#--install-dir=}";;
--installServer) dir="$PWD";;
esac
shift
done
[ -n "$dir" ] || exit 1
mkdir -p "$dir/libraries/net/minecraftforge/forge/fixture"
cat > "$dir/libraries/net/minecraftforge/forge/fixture/unix_args.txt" <<'ARGS'
FORGE_ARGS_FIXTURE
ARGS
printf 'new game' > "$dir/server.jar"
printf 'fabric launch' > "$dir/fabric-server-launch.jar"
printf 'quilt launch' > "$dir/quilt-server-launch.jar"
"#
                .replace("FORGE_ARGS_FIXTURE\n", FORGE_ARGS),
            )
            .unwrap();
            std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut meta = find_server(&settings, "srv").unwrap();
            meta.core = core.into();
            meta.java_path = Some(java.to_string_lossy().into());
            save_meta(&folder, &meta).unwrap();
            let (sink, mut events) = ChannelSink::channel();
            let updated = change_version_resolved(
                &sink,
                &settings,
                &meta,
                "1.21.1",
                &Some("fixture".into()),
                Resolution::Installer {
                    url: http_fixture(b"installer", 9).await,
                    filename: "installer.jar".into(),
                },
            )
            .await
            .unwrap();
            assert!(folder.join(&updated.jar).is_file());
            assert_eq!(
                std::fs::read(folder.join("world-marker")).unwrap(),
                b"world"
            );
            let runtime = Path::new(&updated.jar)
                .components()
                .next()
                .unwrap()
                .as_os_str()
                .to_string_lossy();
            assert_eq!(
                std::fs::read(folder.join(runtime.as_ref()).join("server.jar")).unwrap(),
                b"new game"
            );
            if core == "forge" {
                let args = std::fs::read_to_string(folder.join(&updated.jar)).unwrap();
                assert_eq!(args, scope_forge_argfile(FORGE_ARGS, &runtime));
                assert!(args.contains(&format!("-DlibraryDirectory={runtime}/libraries\n")));
                let cmd = crate::services::server::process::java_command(&java, &updated, &folder);
                let expected = format!("@{}", folder.join(&updated.jar).display());
                assert!(cmd.as_std().get_args().any(|arg| arg == expected.as_str()));
                let preview = crate::services::server::jvm::full_command(
                    &java.to_string_lossy(),
                    &updated,
                    &folder,
                );
                assert!(preview.contains(&expected));
                assert_eq!(cmd.as_std().get_current_dir(), Some(folder.as_path()));
            } else {
                let args = crate::services::server::jvm::runtime_args(&updated, &folder);
                assert!(args[0].contains(&format!("{runtime}/server.jar")));
            }
            while let Ok(event) = events.try_recv() {
                if let crate::services::events::SinkEvent::Stage { id, .. } = event {
                    assert_eq!(id, "srv");
                }
            }
            let _ = std::fs::remove_dir_all(root);
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn forge_installer_emits_server_scoped_stage() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("alpha");
        std::fs::create_dir(&dir).unwrap();
        let java = root.path().join("fake-java");
        std::fs::write(&java,"#!/bin/sh\nmkdir -p libraries/net/minecraftforge/forge/fixture\nprintf 'libraries/fixture.jar' > libraries/net/minecraftforge/forge/fixture/unix_args.txt\n").unwrap();
        std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("installer.jar"), "fixture").unwrap();
        let (sink, mut events) = ChannelSink::channel();
        let jar = install_forge(
            &sink,
            &java,
            &dir,
            "forge",
            "1.21.1",
            "52.0.0",
            "installer.jar",
        )
        .await
        .unwrap();
        assert!(jar.unwrap().ends_with("unix_args.txt"));
        assert!(
            matches!(events.try_recv(),Ok(crate::services::events::SinkEvent::Stage{id,stage}) if id=="alpha"&&stage=="installing-loader")
        );
    }
}
