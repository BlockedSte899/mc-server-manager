//! Narrow, UI-independent mod/plugin transactions. Callers hold admission from
//! prepare through commit; blocking work owns the reservation, including on abort.
use super::{files, manager, process::ProcessManager, runtime};
use crate::services::{
    api::modrinth::{ModrinthVersion, VersionFile},
    settings::Settings,
};
use sha1::{Digest, Sha1};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub mod media;
pub const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;
#[derive(Clone, Copy, Debug)]
pub struct Capability {
    pub folder: &'static str,
    pub loader: &'static str,
    pub project_type: &'static str,
    pub visible: bool,
}
pub fn capability(core: &str) -> Capability {
    let (loader, project_type, visible) = match core {
        "paper" | "purpur" | "spigot" | "bukkit" | "folia" => ("paper", "plugin", true),
        "velocity" => ("velocity", "plugin", false),
        "forge" => ("forge", "mod", true),
        "neoforge" => ("neoforge", "mod", true),
        "fabric" => ("fabric", "mod", true),
        "quilt" => ("quilt", "mod", true),
        _ => ("", "mod", false),
    };
    Capability {
        folder: if project_type == "plugin" {
            "plugins"
        } else {
            "mods"
        },
        loader,
        project_type,
        visible,
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub root: PathBuf,
    pub core: String,
    pub mc: String,
}
impl Identity {
    pub fn load(settings: &Settings, id: &str) -> Result<Self, String> {
        runtime::valid_id(id)?;
        let candidate = settings.server_folder(id);
        if fs::symlink_metadata(&candidate)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Symlink server directories are not supported in Mods".into());
        }
        let root = candidate.canonicalize().map_err(|e| e.to_string())?;
        if root.parent()
            != Some(
                settings
                    .servers_dir()
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                    .as_path(),
            )
        {
            return Err("Invalid server directory".into());
        }
        files::resolve(&root, "server.json")?;
        let meta = manager::find_server(settings, id)?;
        if meta.id != id {
            return Err("Server metadata ID does not match requested server".into());
        }
        if !capability(&meta.core).visible || meta.is_proxy() {
            return Err("Mods are not supported for this server core".into());
        }
        Ok(Self {
            id: id.into(),
            root,
            core: meta.core,
            mc: meta.mc_version,
        })
    }
    pub fn check(&self, settings: &Settings) -> Result<(), String> {
        if Self::load(settings, &self.id)? != *self {
            return Err("Server core, version or directory changed; reopen Mods".into());
        }
        Ok(())
    }
    pub fn folder(&self) -> &'static str {
        capability(&self.core).folder
    }
}
pub struct Prepared {
    pub identity: Identity,
    pub settings: Settings,
    _reservation: runtime::Reservation,
}
pub async fn prepare(
    pm: &ProcessManager,
    settings: Settings,
    expected: Identity,
) -> Result<Prepared, String> {
    let reservation = runtime::reserve(pm, &settings, &expected.id, false).await?;
    tokio::task::spawn_blocking(move || {
        let operation = Prepared {
            identity: expected,
            settings,
            _reservation: reservation,
        };
        operation.check()?;
        Ok(operation)
    })
    .await
    .map_err(|e| e.to_string())?
}
impl Prepared {
    pub fn check(&self) -> Result<(), String> {
        self.identity.check(&self.settings)
    }
}
pub fn cancelled(flag: &AtomicBool) -> Result<(), String> {
    if flag.load(Ordering::Acquire) {
        Err("Operation cancelled".into())
    } else {
        Ok(())
    }
}
fn dir(id: &Identity, create: bool) -> Result<PathBuf, String> {
    let p = files::resolve(&id.root, id.folder())?;
    if create && !p.exists() {
        fs::create_dir(&p).map_err(|e| e.to_string())?;
    }
    if p.exists() && !p.is_dir() {
        return Err("Mods destination is not a directory".into());
    }
    Ok(p)
}
pub fn artifact_name(name: &str) -> Result<(), String> {
    files::validate_name(name)?;
    if name.chars().any(char::is_control) {
        return Err("Artifact filenames cannot contain control characters".into());
    }
    let name = name
        .strip_suffix(".disabled")
        .unwrap_or(name)
        .to_ascii_lowercase();
    if !name.ends_with(".jar") && !name.ends_with(".zip") {
        return Err("Choose a JAR or ZIP artifact".into());
    }
    Ok(())
}
pub fn path(id: &Identity, name: &str) -> Result<PathBuf, String> {
    artifact_name(name)?;
    dir(id, false)?;
    files::resolve(&id.root, &format!("{}/{name}", id.folder()))
}
fn regular(path: &Path) -> Result<fs::Metadata, String> {
    let md = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !md.is_file() || md.file_type().is_symlink() {
        return Err("Mods require regular files, not symlinks or special files".into());
    }
    Ok(md)
}
fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub enabled: bool,
    pub size: u64,
    pub modified: String,
}
pub fn list(id: &Identity) -> Result<Vec<Installed>, String> {
    let folder = dir(id, false)?;
    if !exists(&folder)? {
        return Ok(vec![]);
    }
    let mut rows = vec![];
    for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .file_name()
            .to_str()
            .ok_or("Invalid mod filename")?
            .to_string();
        if artifact_name(&name).is_err() {
            continue;
        }
        let md = regular(&path(id, &name)?)?;
        rows.push(Installed {
            enabled: !name.ends_with(".disabled"),
            name,
            size: md.len(),
            modified: md
                .modified()
                .ok()
                .map(|t| {
                    chrono::DateTime::<chrono::Utc>::from(t)
                        .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
                })
                .unwrap_or_default(),
        });
        if rows.len() > 10_000 {
            return Err("Too many installed mods".into());
        }
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
pub fn delete(id: &Identity, name: &str) -> Result<(), String> {
    let p = path(id, name)?;
    regular(&p)?;
    fs::remove_file(p).map_err(|e| e.to_string())
}
pub fn toggle(id: &Identity, name: &str, enabled: bool) -> Result<String, String> {
    let target = if enabled {
        name.strip_suffix(".disabled")
            .ok_or("Mod is already enabled")?
            .to_string()
    } else {
        if name.ends_with(".disabled") {
            return Err("Mod is already disabled".into());
        }
        format!("{name}.disabled")
    };
    let src = path(id, name)?;
    let dst = path(id, &target)?;
    regular(&src)?;
    // Atomic no-clobber creation, including dangling symlink collisions. Unlike
    // rename(), hard_link never overwrites. Both files are on the same filesystem.
    fs::hard_link(&src, &dst)
        .map_err(|e| format!("Cannot toggle without overwriting destination: {e}"))?;
    if let Err(e) = fs::remove_file(&src) {
        let _ = fs::remove_file(&dst);
        return Err(e.to_string());
    }
    Ok(target)
}
pub fn sha1(path: &Path) -> Result<String, String> {
    if regular(path)?.len() > MAX_ARTIFACT_BYTES {
        return Err("Artifact exceeds 256 MiB limit".into());
    }
    let mut input = File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha1::new();
    let mut buf = [0; 65536];
    let mut count = 0u64;
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > MAX_ARTIFACT_BYTES {
            return Err("Artifact exceeds 256 MiB limit".into());
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn valid_sha1(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn validate_archive(path: &Path) -> Result<(), String> {
    if regular(path)?.len() > MAX_ARTIFACT_BYTES {
        return Err("Artifact exceeds 256 MiB limit".into());
    }
    let mut archive = files::safe_archive(
        File::open(path).map_err(|e| e.to_string())?,
        20_000,
        16 * 1024 * 1024,
    )
    .map_err(|e| format!("Invalid JAR/ZIP: {e}"))?;
    let mut total = 0u64;
    for i in 0..archive.len() {
        // raw entry inspection must precede constructing any compression decoder.
        {
            let raw = archive.by_index_raw(i).map_err(|e| e.to_string())?;
            if !matches!(
                raw.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            ) {
                return Err("Unsupported JAR/ZIP compression".into());
            }
            if raw.size() > 512 * 1024 * 1024 {
                return Err("JAR/ZIP entry exceeds validation limit".into());
            }
        }
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let expected = entry.size();
        let mut actual = 0u64;
        let mut buf = [0; 65536];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| format!("Invalid JAR/ZIP CRC or body: {e}"))?;
            if n == 0 {
                break;
            }
            actual += n as u64;
            total += n as u64;
            if actual > expected || total > 1024 * 1024 * 1024 {
                return Err("JAR/ZIP exceeds validation limit".into());
            }
        }
        if actual != expected {
            return Err("Truncated JAR/ZIP".into());
        }
    }
    Ok(())
}
pub fn compatible_file(
    mut versions: Vec<ModrinthVersion>,
    id: &Identity,
    mc: &str,
) -> Result<VersionFile, String> {
    let c = capability(&id.core);
    let mc = super::worlds::game_version_filter(mc.trim());
    versions.retain(|v| {
        v.loaders.iter().any(|l| l == c.loader)
            && mc.is_none_or(|g| v.game_versions.iter().any(|x| x == g))
    });
    versions.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    for v in versions {
        if matches!(v.environment.as_str(), "client_only" | "singleplayer_only") {
            continue;
        }
        let allowed = |f: &&VersionFile| {
            f.env
                .as_ref()
                .is_none_or(|e| e.server.as_deref() != Some("unsupported"))
        };
        if let Some(f) = v
            .files
            .iter()
            .filter(allowed)
            .find(|f| f.primary)
            .or_else(|| v.files.iter().find(allowed))
        {
            artifact_name(&f.filename)?;
            if f.filename.ends_with(".disabled") {
                return Err("Invalid remote artifact filename".into());
            }
            media::http_url(&f.url)?;
            if f.size < 0 || f.size as u64 > MAX_ARTIFACT_BYTES {
                return Err("Remote artifact exceeds 256 MiB limit".into());
            }
            if f.hashes.get("sha1").is_none_or(|s| !valid_sha1(s)) {
                return Err("Invalid remote SHA1".into());
            }
            return Ok(f.clone());
        }
    }
    Err("No compatible server-side mod/plugin version".into())
}
fn copy_stage(
    src: &Path,
    folder: &Path,
    cancel: &AtomicBool,
) -> Result<tempfile::NamedTempFile, String> {
    let before = regular(src)?;
    let mut input = File::open(src).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    let mut count = 0u64;
    let mut buf = [0; 65536];
    loop {
        cancelled(cancel)?;
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > MAX_ARTIFACT_BYTES {
            return Err("Artifact exceeds 256 MiB limit".into());
        }
        temp.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    let after = regular(src)?;
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || sha1(src)? != sha1(temp.path())?
    {
        return Err("Source artifact changed while staging".into());
    }
    validate_archive(temp.path())?;
    Ok(temp)
}
fn unique(id: &Identity, name: &str) -> Result<String, String> {
    artifact_name(name)?;
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid filename")?;
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Invalid filename")?;
    for i in 0..10000 {
        let n = if i == 0 {
            name.into()
        } else {
            format!("{stem} ({i}).{ext}")
        };
        if !exists(&path(id, &n)?)? {
            return Ok(n);
        }
    }
    Err("Too many filename collisions".into())
}
pub fn install_local(op: &Prepared, source: &Path, cancel: &AtomicBool) -> Result<String, String> {
    op.check()?;
    cancelled(cancel)?;
    for ancestor in source.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if fs::symlink_metadata(ancestor)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Local artifact sources cannot be symlinks".into());
        }
    }
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid local artifact filename")?;
    artifact_name(name)?;
    let folder = dir(&op.identity, true)?;
    let temp = copy_stage(source, &folder, cancel)?;
    let name = unique(&op.identity, name)?;
    op.check()?;
    cancelled(cancel)?;
    temp.persist_noclobber(path(&op.identity, &name)?)
        .map_err(|e| e.to_string())?;
    Ok(name)
}
#[derive(Clone, Debug)]
pub struct Original {
    pub name: String,
    pub hash: String,
}
pub fn original(id: &Identity, name: &str) -> Result<Original, String> {
    Ok(Original {
        name: name.into(),
        hash: sha1(&path(id, name)?)?,
    })
}
pub fn publish(
    op: &Prepared,
    downloaded: &Path,
    file: &VersionFile,
    old: Option<&Original>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    publish_with_remove(op, downloaded, file, old, cancel, |p| fs::remove_file(p))
}
fn publish_with_remove(
    op: &Prepared,
    downloaded: &Path,
    file: &VersionFile,
    old: Option<&Original>,
    cancel: &AtomicBool,
    remove_old: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<String, String> {
    op.check()?;
    cancelled(cancel)?;
    artifact_name(&file.filename)?;
    if file.filename.ends_with(".disabled") {
        return Err("Invalid remote filename".into());
    }
    let folder = dir(&op.identity, true)?;
    let temp = copy_stage(downloaded, &folder, cancel)?;
    if file.size < 0
        || fs::metadata(temp.path()).map_err(|e| e.to_string())?.len() != file.size as u64
    {
        return Err("Downloaded artifact size mismatch".into());
    }
    let newhash = sha1(temp.path())?;
    let hash = file
        .hashes
        .get("sha1")
        .ok_or("Remote artifact has no SHA1 checksum")?;
    if !valid_sha1(hash) || !hash.eq_ignore_ascii_case(&newhash) {
        return Err("Downloaded artifact SHA1 mismatch".into());
    }
    let name = format!(
        "{}{}",
        file.filename,
        if old.is_some_and(|o| o.name.ends_with(".disabled")) {
            ".disabled"
        } else {
            ""
        }
    );
    let dest = path(&op.identity, &name)?;
    op.check()?;
    cancelled(cancel)?;
    if let Some(old) = old {
        let src = path(&op.identity, &old.name)?;
        if sha1(&src)? != old.hash {
            return Err("Installed artifact changed during update; refresh and retry".into());
        }
        if newhash == old.hash {
            return Ok(old.name.clone());
        }
        if src == dest {
            // Same original path only: atomic replace leaves the old file intact
            // on failed rename. No fallible old-file unlink follows this commit.
            temp.persist(&dest).map_err(|e| e.to_string())?;
        } else {
            temp.persist_noclobber(&dest)
                .map_err(|e| format!("Update destination collision: {e}"))?;
            if let Err(e) = remove_old(&src) {
                let rollback = fs::remove_file(&dest);
                return Err(format!(
                    "Old artifact could not be removed; new artifact rollback {}: {e}",
                    if rollback.is_ok() {
                        "completed"
                    } else {
                        "failed; both files retained"
                    }
                ));
            }
        }
    } else {
        temp.persist_noclobber(dest)
            .map_err(|e| format!("Artifact already installed or destination collision: {e}"))?;
    }
    Ok(name)
}
/// Cancellation-aware async download; disk writes use tokio's blocking pool.
pub async fn fetch(url: &str, cap: u64) -> Result<tempfile::NamedTempFile, String> {
    media::fetch(url, cap).await
}
pub async fn wait_cancel(flag: Arc<AtomicBool>) {
    while !flag.load(Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
}

#[cfg(test)]
pub(crate) mod tests;
