//! World operations are confined and run under `runtime::reserve` by the
//! production controller / auto-backup service. No Slint dependency here.
use super::files;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
mod archive;
mod datapacks;
pub use archive::*;
pub use datapacks::*;
pub const BACKUP_DIR: &str = "backups";
pub const PACK_DIR: &str = "server-pack";
/// Normalize once before mixing confined (canonical) paths with tree bases.
/// Check the caller's path first: canonicalization must not hide a root link.
fn canonical_root(root: &Path) -> Result<PathBuf, String> {
    if fs::symlink_metadata(root)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Symlink server directories are not supported in Worlds".into());
    }
    files::resolve(root, "")
}
#[derive(Debug, Clone, Serialize)]
pub struct WorldInfo {
    pub name: String,
    pub size_bytes: u64,
    pub modified: String,
    pub backup: bool,
}
pub(crate) fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
/// Iterative traversal with depth/entry caps. Never follows even internal links.
pub(crate) fn tree(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut todo = vec![(path.to_path_buf(), 0)];
    let mut out = Vec::new();
    while let Some((p, depth)) = todo.pop() {
        let md = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
        if md.file_type().is_symlink() || (!md.is_dir() && !md.is_file()) {
            return Err("Worlds do not support symlinks or special files".into());
        }
        if depth > 128 || out.len() >= MAX_WORLD_ENTRIES {
            return Err("World exceeds depth/entry limit".into());
        }
        if md.is_dir() {
            for e in fs::read_dir(&p).map_err(|e| e.to_string())? {
                if todo.len() + out.len() >= MAX_WORLD_ENTRIES {
                    return Err("World exceeds depth/entry limit".into());
                }
                todo.push((e.map_err(|e| e.to_string())?.path(), depth + 1));
            }
        }
        out.push(p);
    }
    Ok(out)
}
fn is_world(root: &Path, name: &str) -> Result<bool, String> {
    for item in ["level.dat", "level.dat_old", "region", "DIM-1", "DIM1"] {
        let p = files::resolve(root, &format!("{name}/{item}"))?;
        if if item.starts_with("level.dat") {
            p.is_file()
        } else {
            p.is_dir()
        } {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn configured_level(root: &Path) -> Result<String, String> {
    let props_path = files::resolve(root, "server.properties")?;
    let props = if props_path.exists() {
        crate::services::utils::props::read_properties(&props_path)?
    } else {
        Default::default()
    };
    let name = props
        .get("level-name")
        .cloned()
        .unwrap_or_else(|| "world".into());
    files::validate_name(&name)?;
    Ok(name)
}
pub fn list_checked(root: &Path, level: Option<&str>) -> Result<Vec<WorldInfo>, String> {
    if let Some(level) = level {
        files::validate_name(level)?;
    }
    let backups = list_backups_checked(root)?;
    let mut out = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if (name.starts_with('.') && level != Some(name.as_str()))
            || name == BACKUP_DIR
            || name == PACK_DIR
        {
            continue;
        }
        let md = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if md.file_type().is_symlink() || !md.is_dir() {
            continue;
        }
        files::validate_name(&name)?;
        if !is_world(root, &name)? && level != Some(name.as_str()) {
            continue;
        }
        let mut size = 0u64;
        for p in tree(&entry.path())? {
            let md = fs::metadata(p).map_err(|e| e.to_string())?;
            if md.is_file() {
                size = size.checked_add(md.len()).ok_or("World size overflow")?;
            }
        }
        out.push(WorldInfo {
            backup: backups.iter().any(|b| backup_matches(b, &name)),
            name,
            size_bytes: size,
            modified: md
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
                .unwrap_or_default(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}
/// Compatibility wrapper; UI and mutations use the error-reporting variant.
pub fn list(root: &Path, level: Option<&str>) -> Vec<WorldInfo> {
    list_checked(root, level).unwrap_or_default()
}
pub fn valid_world(root: &Path, world: &str) -> Result<PathBuf, String> {
    files::validate_name(world)?;
    if matches!(world, BACKUP_DIR | PACK_DIR) {
        return Err("Invalid world name".into());
    }
    let p = files::resolve(root, world)?;
    if !p.is_dir() || (!is_world(root, world)? && configured_level(root)? != world) {
        return Err("World not found or not recognized".into());
    }
    Ok(p)
}

/// Notification-aware service boundary used by manual and scheduled backups.
/// Only an actually published archive produces an event; failures stay silent.
pub fn backup_notified(
    root: &Path,
    world: &str,
    policy: &crate::services::notify::Policy,
) -> Result<String, String> {
    let meta = super::manager::load_meta(root).ok_or("Cannot read server metadata")?;
    let result = backup(root, world)?;
    if let Some(parent) = root.parent() {
        policy.submit(parent, &meta.name, crate::services::notify::Event::Backup);
    }
    Ok(result)
}
pub fn day_seconds(days: i64) -> Result<u64, String> {
    u64::try_from(days)
        .ok()
        .and_then(|d| d.checked_mul(86_400))
        .ok_or_else(|| "Backup days must be nonnegative and fit in seconds".into())
}
pub fn parse_days(value: &str) -> Result<i64, String> {
    let n = value
        .trim()
        .parse::<i64>()
        .map_err(|_| "Backup days must be an integer")?;
    day_seconds(n)?;
    Ok(n)
}
/// Service admission shared by UI, tests and background operations. The guard
/// is moved INTO non-cancellable blocking work, never held only by its caller.
pub async fn run<T: Send + 'static>(
    pm: &super::process::ProcessManager,
    settings: &crate::services::settings::Settings,
    id: &str,
    stopped: bool,
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let reservation = super::runtime::reserve(pm, settings, id, stopped).await?;
    let settings = settings.clone();
    let id = id.to_string();
    tokio::task::spawn_blocking(move || {
        let _reservation = reservation;
        super::runtime::valid_id(&id)?;
        let folder = canonical_root(&settings.server_folder(&id))?;
        files::resolve(&folder, "server.json")?;
        let meta = super::manager::find_server(&settings, &id)?;
        if meta.id != id {
            return Err("Server metadata ID does not match requested server".into());
        }
        if meta.is_proxy {
            return Err("Worlds are not supported for proxy servers".into());
        }
        work(&folder)
    })
    .await
    .map_err(|e| e.to_string())?
}
pub fn save_auto(root: &Path, days: i64, keep: i64) -> Result<(), String> {
    files::resolve(root, "server.json")?;
    day_seconds(days)?;
    day_seconds(keep)?;
    if keep > 0
        && std::time::SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(day_seconds(keep)?))
            .is_none()
    {
        return Err("Invalid retention period".into());
    }
    let mut meta = super::manager::load_meta(root).ok_or("Cannot read server metadata")?;
    meta.auto_backup_days = days;
    meta.auto_backup_keep = keep;
    super::manager::save_meta(root, &meta)
}
#[cfg(test)]
mod tests;
