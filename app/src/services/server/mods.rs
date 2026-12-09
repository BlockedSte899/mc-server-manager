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
        if link_like(&fs::symlink_metadata(&candidate).map_err(|e| e.to_string())?) {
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
    match fs::symlink_metadata(&p) {
        Ok(md) if !md.is_dir() || link_like(&md) => {
            return Err("Mods destination is not a directory".into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if create {
                fs::create_dir(&p).map_err(|e| e.to_string())?;
            }
        }
        Err(e) => return Err(e.to_string()),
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
    check_regular(&md)?;
    Ok(md)
}
fn link_like(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    md.file_type().is_symlink()
}
fn check_regular(md: &fs::Metadata) -> Result<(), String> {
    if !md.is_file() || link_like(md) {
        return Err("Mods require regular files, not symlinks or special files".into());
    }
    Ok(())
}
fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
#[cfg(unix)]
type FileId = (u64, u64, i64, i64);
#[cfg(windows)]
mod windows_file_id {
    use std::{
        ffi::c_void,
        fs,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
    };

    // FILE_ID_INFO / FILE_ID_128 are fixed-layout Windows SDK records.
    #[repr(C)]
    #[derive(Debug, PartialEq, Eq, Clone)]
    pub(super) struct FileId {
        volume: u64,
        id: [u8; 16],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileType(file: *mut c_void) -> u32;
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
        fn GetVolumeInformationByHandleW(
            file: *mut c_void,
            volume_name: *mut u16,
            volume_name_len: u32,
            serial: *mut u32,
            max_component_len: *mut u32,
            flags: *mut u32,
            filesystem: *mut u16,
            filesystem_len: u32,
        ) -> i32;
    }

    pub(super) fn read(
        path: &Path,
        fallback: fs::Metadata,
    ) -> Result<(fs::Metadata, Option<FileId>), String> {
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_TYPE_DISK: u32 = 1;
        const FILE_ID_INFO_CLASS: i32 = 18;
        let Ok(file) = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
        else {
            // Display only: a failed open never provides a mutation identity.
            return Ok((fallback, None));
        };
        let handle = file.as_raw_handle();
        // SAFETY: handle is borrowed from the live owned File for both calls.
        if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
            return Err("Mods require regular files, not symlinks or special files".into());
        }
        let md = file.metadata().map_err(|e| e.to_string())?;
        super::check_regular(&md)?;
        // FAT-style location-based IDs can be recycled across a rename. Only
        // admit the known Windows filesystems with stable object IDs.
        let mut filesystem = [0u16; 16];
        // SAFETY: this live handle and writable UTF-16 buffer have the SDK
        // types and length; all unused optional outputs are null.
        let volume_ok = unsafe {
            GetVolumeInformationByHandleW(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            )
        };
        let fs_name_len = filesystem
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(filesystem.len());
        let name = filesystem[..fs_name_len].iter().copied();
        if volume_ok == 0
            || !(name.clone().eq("NTFS".encode_utf16()) || name.eq("ReFS".encode_utf16()))
        {
            return Ok((md, None));
        }
        let mut info = FileId {
            volume: 0,
            id: [0; 16],
        };
        // SAFETY: writable repr(C) FILE_ID_INFO buffer of the requested size;
        // read values only after a successful query, and reject missing IDs.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FILE_ID_INFO_CLASS,
                (&mut info as *mut FileId).cast(),
                std::mem::size_of::<FileId>() as u32,
            )
        };
        let id = (ok != 0 && info.id != [0; 16]).then_some(info);
        Ok((md, id))
    }
}
#[cfg(windows)]
use windows_file_id::FileId;
#[cfg(not(any(unix, windows)))]
type FileId = ();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub enabled: bool,
    pub size: u64,
    pub modified: String,
    file_id: Option<FileId>,
}
impl Installed {
    fn read(id: &Identity, name: &str) -> Result<Self, String> {
        Self::read_path(name, &path(id, name)?)
    }
    fn read_path(name: &str, path: &Path) -> Result<Self, String> {
        let md = regular(path)?;
        #[cfg(windows)]
        let (md, file_id) = windows_file_id::read(path, md)?;
        #[cfg(unix)]
        let file_id = {
            use std::os::unix::fs::MetadataExt;
            Some((md.dev(), md.ino(), md.ctime(), md.ctime_nsec()))
        };
        #[cfg(not(any(unix, windows)))]
        let file_id = None;
        Ok(Self {
            enabled: !name.ends_with(".disabled"),
            name: name.into(),
            size: md.len(),
            modified: md
                .modified()
                .ok()
                .map(|t| {
                    chrono::DateTime::<chrono::Utc>::from(t)
                        .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
                })
                .unwrap_or_default(),
            file_id,
        })
    }
    pub fn require_identity(&self) -> Result<(), String> {
        self.file_id
            .as_ref()
            .map(|_| ())
            .ok_or_else(|| "Cannot verify installed file identity; refresh and retry".into())
    }
    pub fn matches_verified(&self, other: &Self) -> bool {
        self.file_id.is_some() && self == other
    }
    fn checked_path(&self, id: &Identity) -> Result<PathBuf, String> {
        self.require_identity()?;
        let path = path(id, &self.name)?;
        let fresh = Self::read_path(&self.name, &path)?;
        fresh.require_identity()?;
        if !self.matches_verified(&fresh) {
            return Err("Installed artifact changed during update; refresh and retry".into());
        }
        Ok(path)
    }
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
        rows.push(Installed::read(id, &name)?);
        if rows.len() > 10_000 {
            return Err("Too many installed mods".into());
        }
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
pub fn delete(id: &Identity, target: &Installed) -> Result<(), String> {
    let p = target.checked_path(id)?;
    fs::remove_file(p).map_err(|e| e.to_string())
}
pub fn toggle(id: &Identity, source: &Installed, enabled: bool) -> Result<String, String> {
    let name = &source.name;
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
    let dst = path(id, &target)?;
    let src = source.checked_path(id)?;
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
    install_local_checked(op, source, cancel, || Ok(()))
}
/// Same local-copy transaction with a caller scope fence immediately before
/// publication. The fence cannot replace any source/content/destination check.
pub fn install_local_checked(
    op: &Prepared,
    source: &Path,
    cancel: &AtomicBool,
    precommit: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    op.check()?;
    cancelled(cancel)?;
    for ancestor in source.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if link_like(&fs::symlink_metadata(ancestor).map_err(|e| e.to_string())?) {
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
    precommit()?;
    op.check()?;
    cancelled(cancel)?;
    temp.persist_noclobber(path(&op.identity, &name)?)
        .map_err(|e| e.to_string())?;
    Ok(name)
}
#[derive(Clone, Debug)]
pub struct Original {
    pub hash: String,
    target: Installed,
}
pub fn original(id: &Identity, target: &Installed) -> Result<Original, String> {
    Ok(Original {
        hash: sha1(&target.checked_path(id)?)?,
        target: target.clone(),
    })
}
#[derive(Debug, PartialEq, Eq)]
pub enum Publication {
    Changed(String),
    Current(String),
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
    publish_guarded(op, downloaded, file, old, cancel, || Ok(()), remove_old).map(|outcome| {
        match outcome {
            Publication::Changed(name) | Publication::Current(name) => name,
        }
    })
}
pub fn publish_checked(
    op: &Prepared,
    downloaded: &Path,
    file: &VersionFile,
    old: Option<&Original>,
    cancel: &AtomicBool,
    precommit: impl FnOnce() -> Result<(), String>,
) -> Result<Publication, String> {
    publish_guarded(op, downloaded, file, old, cancel, precommit, |p| {
        fs::remove_file(p)
    })
}
fn same_contents(a: &Path, b: &Path, cancel: &AtomicBool) -> Result<bool, String> {
    use std::io::{BufRead, BufReader};
    let open = |p: &Path| -> Result<_, String> {
        Ok(BufReader::new(
            fs::File::open(p).map_err(|e| e.to_string())?,
        ))
    };
    let (mut a, mut b) = (open(a)?, open(b)?);
    loop {
        cancelled(cancel)?;
        let x = a.fill_buf().map_err(|e| e.to_string())?;
        let y = b.fill_buf().map_err(|e| e.to_string())?;
        let len = x.len().min(y.len());
        if len == 0 {
            return Ok(x.is_empty() && y.is_empty());
        }
        if x[..len] != y[..len] {
            return Ok(false);
        }
        a.consume(len);
        b.consume(len);
    }
}
fn publish_guarded(
    op: &Prepared,
    downloaded: &Path,
    file: &VersionFile,
    old: Option<&Original>,
    cancel: &AtomicBool,
    precommit: impl FnOnce() -> Result<(), String>,
    remove_old: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<Publication, String> {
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
        if old.is_some_and(|o| !o.target.enabled) {
            ".disabled"
        } else {
            ""
        }
    );
    let dest = path(&op.identity, &name)?;
    op.check()?;
    cancelled(cancel)?;
    if let Some(old) = old {
        let src = path(&op.identity, &old.target.name)?;
        if sha1(&src)? != old.hash {
            return Err("Installed artifact changed during update; refresh and retry".into());
        }
        if newhash == old.hash {
            if !same_contents(&src, temp.path(), cancel)? {
                return Err(
                    "Matching SHA1 but different artifact contents; old file was not changed"
                        .into(),
                );
            }
            precommit()?;
            old.target.checked_path(&op.identity)?;
            cancelled(cancel)?;
            return Ok(Publication::Current(old.target.name.clone()));
        }
        precommit()?;
        old.target.checked_path(&op.identity)?;
        cancelled(cancel)?;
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
        precommit()?;
        cancelled(cancel)?;
        temp.persist_noclobber(dest)
            .map_err(|e| format!("Artifact already installed or destination collision: {e}"))?;
    }
    Ok(Publication::Changed(name))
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
