//! Artifact-only MR export, not a server backup. Standard server-overrides
//! carry embedded artifacts; a namespaced extension records core and integrity.
use crate::services::{
    importer::pack::{self, Hashes},
    provision::check_cancel,
    server::manager::ServerMeta,
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportResult {
    pub path: String,
    pub name: String,
    pub files: usize,
    pub warnings: Vec<String>,
}
pub fn export_mrpack(
    root: &Path,
    meta: &ServerMeta,
    servers_dir: &Path,
) -> Result<ExportResult, String> {
    export_mrpack_cancellable(root, meta, servers_dir, &AtomicBool::new(false))
}
fn regular(path: &Path) -> Result<std::fs::Metadata, String> {
    let m = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.file_type().is_file() {
        return Err("Export artifacts must be regular files, not links".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if m.nlink() > 1 {
            return Err("Hard-linked artifacts cannot be exported".into());
        }
    }
    if m.len() > pack::MAX_FILE {
        return Err("Export artifact exceeds 1 GiB limit".into());
    }
    Ok(m)
}
fn identity(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    let same = a.len() == b.len() && a.modified().ok() == b.modified().ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        same && a.ino() == b.ino()
            && a.dev() == b.dev()
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        same
    }
}
/// The production enumeration algorithm is independently parameterized by a
/// smaller test limit. It never stats/retains the first excess eligible entry
/// or visits subsequent entries; irrelevant names still observe cancellation.
fn collect_artifacts(
    entries: impl IntoIterator<Item = std::io::Result<std::fs::DirEntry>>,
    cancel: &AtomicBool,
    limit: usize,
) -> Result<Vec<(String, PathBuf)>, String> {
    let mut paths = Vec::new();
    for entry in entries {
        check_cancel(cancel)?;
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Invalid artifact filename")?;
        let lower = name.to_lowercase();
        if [
            ".jar",
            ".jar.disabled",
            ".zip",
            ".jar.disabled.zip",
            ".zip.disabled",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext))
        {
            if paths.len() >= limit {
                return Err("Too many export artifacts".into());
            }
            pack::relative(&name)?;
            let path = entry.path();
            regular(&path)?;
            paths.push((name, path));
        }
    }
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(paths)
}
pub fn export_mrpack_cancellable(
    root: &Path,
    meta: &ServerMeta,
    servers_dir: &Path,
    cancel: &AtomicBool,
) -> Result<ExportResult, String> {
    export_mrpack_with_progress(root, meta, servers_dir, cancel, &|_, _| {})
}
pub fn export_mrpack_with_progress(
    root: &Path,
    meta: &ServerMeta,
    servers_dir: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<ExportResult, String> {
    check_cancel(cancel)?;
    if !std::fs::symlink_metadata(root)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("Export source must be a real server directory".into());
    }
    if !crate::services::provision::CORES.contains(&meta.core.as_str()) || meta.is_proxy() {
        return Err("Proxy export is not a portable Minecraft pack".into());
    }
    if !crate::services::provision::token(&meta.mc_version) {
        return Err("Invalid Minecraft version".into());
    }
    let exports = servers_dir.join("exports");
    match std::fs::create_dir(&exports) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    let m = std::fs::symlink_metadata(&exports).map_err(|e| e.to_string())?;
    if !m.file_type().is_dir() || exports.join("server.json").exists() {
        return Err("Exports directory must be a real non-server directory".into());
    }
    let source = root.join(meta.mod_folder());
    let mut paths = Vec::new();
    match std::fs::symlink_metadata(&source) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
        Ok(m) => {
            if !m.file_type().is_dir() {
                return Err("Artifact directory cannot be a symlink".into());
            }
            paths = collect_artifacts(
                std::fs::read_dir(&source).map_err(|e| e.to_string())?,
                cancel,
                20000,
            )?;
        }
    }
    let expected_total = paths.iter().try_fold(0u64, |sum, (_, path)| {
        check_cancel(cancel)?;
        regular(path).map(|m| sum.saturating_add(m.len()))
    })?;
    if expected_total > 8 * 1024 * 1024 * 1024 {
        return Err("Export exceeds 8 GiB expanded limit".into());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(&exports).map_err(|e| e.to_string())?;
    let mut writer = zip::ZipWriter::new(temporary.as_file_mut());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut artifacts = Vec::new();
    let mut total = 0u64;
    let mut reported = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut seen = std::collections::HashSet::new();
    for (name, path) in paths {
        check_cancel(cancel)?;
        if !seen.insert(name.to_lowercase()) {
            return Err("Case-colliding artifacts cannot be exported".into());
        }
        let baseline = regular(&path)?;
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        if !identity(&baseline, &file.metadata().map_err(|e| e.to_string())?) {
            return Err("Artifact changed during export".into());
        }
        let relative = format!("{}/{name}", meta.mod_folder());
        writer
            .start_file(format!("server-overrides/{relative}"), options)
            .map_err(|e| e.to_string())?;
        let mut hash = Hashes::default();
        let mut buf = [0; 65536];
        loop {
            check_cancel(cancel)?;
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > 8 * 1024 * 1024 * 1024 || hash.size + n as u64 > pack::MAX_FILE {
                return Err("Export exceeds byte limits".into());
            }
            hash.update(&buf[..n]);
            writer.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            if reported.elapsed() >= std::time::Duration::from_millis(100)
                || hash.size == baseline.len()
            {
                progress(total, expected_total);
                reported = std::time::Instant::now();
            }
        }
        if hash.size != baseline.len()
            || !identity(&baseline, &regular(&path)?)
            || !identity(&baseline, &file.metadata().map_err(|e| e.to_string())?)
        {
            return Err("Artifact changed during export; retry".into());
        }
        let integrity = hash.finish();
        artifacts.push(serde_json::json!({"path":relative,"hashes":integrity.hashes,"fileSize":integrity.size,"env":{"client":"unsupported","server":"required"}}));
    }
    let mut dependencies = serde_json::Map::new();
    dependencies.insert("minecraft".into(), meta.mc_version.clone().into());
    let key = match meta.core.as_str() {
        "forge" => Some("forge"),
        "neoforge" => Some("neoforge"),
        "fabric" => Some("fabric-loader"),
        "quilt" => Some("quilt-loader"),
        _ => None,
    };
    if let Some(key) = key {
        let loader = meta
            .loader_version
            .as_ref()
            .filter(|v| crate::services::provision::token(v))
            .ok_or("Export requires an exact loader version")?;
        dependencies.insert(key.into(), loader.clone().into());
    }
    let index = serde_json::json!({"formatVersion":1,"game":"minecraft","versionId":meta.mc_version,"name":meta.name,"summary":"Artifacts only; not a full server backup","files":[],"dependencies":dependencies,"mcsm":{"core":meta.core,"artifacts":artifacts}});
    writer
        .start_file("modrinth.index.json", options)
        .map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(&index).map_err(|e| e.to_string())?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Export manifest exceeds 2 MiB limit".into());
    }
    writer.write_all(&bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    if temporary
        .as_file()
        .metadata()
        .map_err(|e| e.to_string())?
        .len()
        > pack::MAX_ARCHIVE
    {
        return Err("Export exceeds 4 GiB archive limit".into());
    }
    check_cancel(cancel)?;
    let mut base = crate::services::utils::paths::sane_filename(&meta.name);
    while base.len() > 180 {
        base.pop();
    }
    let base = if base.is_empty() { "server" } else { &base };
    for suffix in 0..10000 {
        check_cancel(cancel)?;
        let name = if suffix == 0 {
            format!("{base}.mrpack")
        } else {
            format!("{base} ({}).mrpack", suffix + 1)
        };
        let destination = exports.join(&name);
        match temporary.persist_noclobber(&destination) {
            Ok(_) => {
                return Ok(ExportResult {
                    path: destination.to_string_lossy().into(),
                    name,
                    files: artifacts.len(),
                    warnings: vec![
                        "Artifacts only: worlds, configuration and secrets are not included".into(),
                    ],
                })
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => temporary = e.file,
            Err(e) => return Err(e.error.to_string()),
        }
    }
    Err("Too many exports with this name".into())
}

#[cfg(test)]
mod tests;
