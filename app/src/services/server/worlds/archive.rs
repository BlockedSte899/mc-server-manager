use super::*;
use std::{
    collections::{BTreeSet, HashSet},
    fs::File,
    io::{Read, Write},
    time::{Duration, SystemTime},
};
use zip::write::SimpleFileOptions;
mod identity;
pub(crate) use identity::{directory_id, link_like, DirectoryId};
pub const MAX_WORLD_ENTRIES: usize = 100_000;
pub const MAX_WORLD_BYTES: u64 = 32 * 1024 * 1024 * 1024;
pub const MAX_WORLD_DIRECTORY: u64 = 64 * 1024 * 1024;
const LAYOUT_COMMENT: &str = "mcsm-world-layout-v1:";
/// Optional ZIP comment, not a member or a changed legacy directory layout.
/// Explicitly separates main-relative custom folders from Bukkit siblings;
/// their paths can otherwise be indistinguishable in a flattened archive.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupLayout {
    source: String,
    dimensions: BTreeSet<String>,
}
pub fn backup_dir(root: &Path) -> PathBuf {
    root.join(BACKUP_DIR)
}
fn backups_path(root: &Path) -> Result<PathBuf, String> {
    files::resolve(root, BACKUP_DIR)
}
fn backup_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    files::validate_name(name)?;
    if !name.to_ascii_lowercase().ends_with(".zip") {
        return Err("Backup name must end in .zip".into());
    }
    files::resolve(root, &format!("backups/{name}"))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchiveIdentity {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    native: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: SystemTime,
}
pub(crate) fn archive_identity(root: &Path, name: &str) -> Result<ArchiveIdentity, String> {
    let path = backup_path(root, name)?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if identity::link_like(&m) || !m.is_file() {
        return Err("Backup is not a regular file".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(ArchiveIdentity {
        len: m.len(),
        modified: m.modified().map_err(|e| e.to_string())?,
        #[cfg(unix)]
        native: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        #[cfg(not(unix))]
        created: m.created().map_err(|e| e.to_string())?,
    })
}
pub(crate) fn backup_inventory(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, ArchiveIdentity>, String> {
    list_backups_checked(root)?
        .into_iter()
        .map(|name| {
            let id = archive_identity(root, &name)?;
            Ok((name, id))
        })
        .collect()
}
pub fn list_backups_checked(root: &Path) -> Result<Vec<String>, String> {
    let p = backups_path(root)?;
    let mut out = Vec::new();
    if !exists(&p)? {
        return Ok(out);
    }
    for e in fs::read_dir(p).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".zip") {
            let p = backup_path(root, &name)?;
            if !p.is_file() {
                return Err("Backup is not a regular file".into());
            }
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}
pub fn list_backups(root: &Path) -> Vec<String> {
    list_backups_checked(root).unwrap_or_default()
}
pub fn backup_dir_name(world: &str) -> String {
    format!(
        "{}-{}.zip",
        crate::services::utils::paths::sane_filename(world),
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    )
}
/// Delimited timestamp matching, not starts_with(world): foo never matches foo-bar.
pub(crate) fn backup_matches(name: &str, world: &str) -> bool {
    let prefix = format!("{}-", crate::services::utils::paths::sane_filename(world));
    let Some(rest) = name
        .strip_prefix(&prefix)
        .and_then(|s| s.strip_suffix(".zip"))
    else {
        return false;
    };
    let timestamp = rest.get(..15).unwrap_or(rest);
    let suffix = rest.get(15..).unwrap_or_default();
    if !suffix.is_empty()
        && !suffix
            .strip_prefix(" (")
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    timestamp.len() == 15
        && timestamp.as_bytes()[8] == b'-'
        && timestamp
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 8 || b.is_ascii_digit())
}
fn unique_backup(root: &Path, base: &str) -> Result<PathBuf, String> {
    for i in 0..100_000 {
        let name = if i == 0 {
            base.to_string()
        } else {
            format!("{} ({i}).zip", base.strip_suffix(".zip").unwrap_or(base))
        };
        let p = backup_path(root, &name)?;
        if !exists(&p)? {
            return Ok(p);
        }
    }
    Err("Too many backup name collisions".into())
}
pub fn backup(root: &Path, world: &str) -> Result<String, String> {
    let root = canonical_root(root)?;
    let root = root.as_path();
    let main = valid_world(root, world)?;
    let mut inputs = vec![(main.clone(), main)];
    let mut layout = BackupLayout {
        source: world.to_string(),
        dimensions: BTreeSet::new(),
    };
    for suffix in ["_nether", "_the_end"] {
        let p = files::resolve(root, &format!("{world}{suffix}"))?;
        if exists(&p)? {
            if !p.is_dir() {
                return Err("World dimension is not a directory".into());
            }
            inputs.push((root.to_path_buf(), p));
            layout.dimensions.insert(format!("{world}{suffix}"));
        }
    }
    let mut members = Vec::new();
    let mut bytes = 0u64;
    for (base, p) in inputs {
        for member in tree(&p)? {
            if member == base {
                continue;
            }
            bytes = bytes
                .checked_add(fs::metadata(&member).map_err(|e| e.to_string())?.len())
                .ok_or("World size overflow")?;
            if bytes > MAX_WORLD_BYTES || members.len() >= MAX_WORLD_ENTRIES {
                return Err("World exceeds backup policy".into());
            }
            members.push((base.clone(), member));
        }
    }
    let dir = backups_path(root)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    {
        let mut zip = zip::ZipWriter::new(temp.as_file_mut());
        zip.set_comment(format!(
            "{LAYOUT_COMMENT}{}",
            serde_json::to_string(&layout).map_err(|e| e.to_string())?
        ));
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        let mut seen = HashSet::new();
        for (base, p) in members {
            let rel = p
                .strip_prefix(base)
                .map_err(|e| e.to_string())?
                .to_str()
                .ok_or("Invalid world filename")?
                .replace('\\', "/");
            for part in rel.split('/') {
                files::validate_name(part)?;
            }
            if !seen.insert(rel.clone()) {
                return Err("Main world paths collide with separated dimensions".into());
            }
            if p.is_dir() {
                zip.add_directory(format!("{rel}/"), opts)
                    .map_err(|e| e.to_string())?;
            } else {
                zip.start_file(rel, opts).map_err(|e| e.to_string())?;
                std::io::copy(&mut File::open(p).map_err(|e| e.to_string())?, &mut zip)
                    .map_err(|e| e.to_string())?;
            }
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    let dest = unique_backup(root, &backup_dir_name(world))?;
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid backup filename")?
        .to_string();
    temp.persist_noclobber(dest).map_err(|e| e.to_string())?;
    Ok(name)
}
pub fn delete_backup(root: &Path, name: &str) -> Result<(), String> {
    fs::remove_file(backup_path(root, name)?).map_err(|e| e.to_string())
}
pub fn rename_backup(root: &Path, from: &str, to: &str) -> Result<String, String> {
    let src = backup_path(root, from)?;
    let mut name = to.trim().to_string();
    files::validate_name(&name)?;
    if !name.to_ascii_lowercase().ends_with(".zip") {
        name.push_str(".zip");
    }
    let dest = backup_path(root, &name)?;
    if !src.is_file() {
        return Err("Backup not found".into());
    }
    if src == dest {
        return Ok(name);
    }
    // Atomic no-clobber, including dangling destinations.
    fs::hard_link(&src, &dest).map_err(|e| e.to_string())?;
    if let Err(e) = fs::remove_file(&src) {
        let _ = fs::remove_file(dest);
        return Err(e.to_string());
    }
    Ok(name)
}
pub fn newest_backup(root: &Path) -> Option<(String, SystemTime)> {
    list_backups_checked(root)
        .ok()?
        .into_iter()
        .filter_map(|n| {
            let mt = fs::metadata(backup_path(root, &n).ok()?)
                .ok()?
                .modified()
                .ok()?;
            Some((n, mt))
        })
        .max_by_key(|(_, t)| *t)
}
pub fn delete_old_backups(root: &Path, days: i64) -> Result<usize, String> {
    delete_old_backups_at(root, days, SystemTime::now())
}
pub(super) fn delete_old_backups_at(
    root: &Path,
    days: i64,
    now: SystemTime,
) -> Result<usize, String> {
    let secs = day_seconds(days)?;
    if secs == 0 {
        return Ok(0);
    }
    let cutoff = now
        .checked_sub(Duration::from_secs(secs))
        .ok_or("Invalid retention period")?;
    let mut count = 0;
    for n in list_backups_checked(root)? {
        let p = backup_path(root, &n)?;
        if fs::metadata(&p)
            .and_then(|m| m.modified())
            .map_err(|e| e.to_string())?
            < cutoff
        {
            fs::remove_file(p).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    Ok(count)
}

/// Filename spelling (including an apparent legacy timestamp) is not proof
/// of origin after Rename. Only accepted layout metadata of managed ZIPs
/// drives the opt-in per-world due clock; legacy archives still restore normally.
pub(super) fn attributed_backup(
    root: &Path,
    name: &str,
    groups: &std::collections::BTreeMap<&str, BTreeSet<&str>>,
) -> Option<(String, SystemTime)> {
    let file = File::open(backup_path(root, name).ok()?).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    let mut archive = files::safe_archive(file, MAX_WORLD_ENTRIES, MAX_WORLD_DIRECTORY).ok()?;
    let comment = archive.comment().strip_prefix(LAYOUT_COMMENT.as_bytes())?;
    let layout: BackupLayout = serde_json::from_slice(comment).ok()?;
    let required_dimensions = groups.get(layout.source.as_str())?;
    let members: Vec<_> = archive_members(&mut archive, MAX_WORLD_BYTES)
        .ok()?
        .into_iter()
        .map(|(name, dir, size)| Member { name, dir, size })
        .collect();
    let validated = classify_layout(&members, archive.comment()).ok()?;
    if members.is_empty()
        || !required_dimensions.iter().all(|&name| {
            validated.dimensions.contains(name)
                && archived_sibling_is_world(&mut archive, &members, name)
        })
    {
        return None;
    }
    Some((layout.source, modified))
}

fn archived_sibling_is_world(
    archive: &mut zip::ZipArchive<files::MetadataBudget>,
    members: &[Member],
    sibling: &str,
) -> bool {
    // Managed backups include explicit directory members. An empty real marker
    // directory counts, exactly as in discovery. The sibling root alone, a
    // document, a wrong-type marker or a synthetic prefix does not establish
    // that the archived sibling was a world. No decompression or restore changes.
    members.iter().enumerate().any(|(index, m)| {
        let Some((parent, marker)) = m.name.rsplit_once('/') else {
            return false;
        };
        parent == sibling
            && WORLD_MARKERS.contains(&(marker, m.dir))
            && archive.by_index_raw(index).is_ok_and(|entry| {
                let expected = if m.dir { 0o040000 } else { 0o100000 };
                entry.unix_mode().is_none_or(|mode| {
                    let kind = mode & 0o170000;
                    kind == 0 || kind == expected
                })
            })
    })
}
#[derive(Clone)]
struct Member {
    name: String,
    dir: bool,
    size: u64,
}
struct RestoreLayout {
    base: Option<String>,
    dimensions: BTreeSet<String>,
}
fn classify_layout(members: &[Member], comment: &[u8]) -> Result<RestoreLayout, String> {
    if let Some(json) = comment.strip_prefix(LAYOUT_COMMENT.as_bytes()) {
        let layout: BackupLayout = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        files::validate_name(&layout.source)?;
        for name in &layout.dimensions {
            if !["_nether", "_the_end"]
                .iter()
                .any(|suffix| name == &format!("{}{suffix}", layout.source))
                || !members
                    .iter()
                    .any(|m| (m.dir && m.name == *name) || m.name.starts_with(&format!("{name}/")))
            {
                return Err("Invalid backup dimension metadata".into());
            }
        }
        return Ok(RestoreLayout {
            base: None,
            dimensions: layout.dimensions,
        });
    }
    if comment.starts_with(b"mcsm-world-layout-") {
        return Err("Unsupported backup layout metadata".into());
    }
    // Index implicit directory ancestors too: ZIPs need not contain explicit
    // directory entries. Do not rescan up to 100k members for every root name.
    let mut filenames = HashSet::new();
    let mut directories = HashSet::new();
    for member in members {
        if member.dir {
            directories.insert(member.name.as_str());
        } else {
            filenames.insert(member.name.as_str());
        }
        let mut path = member.name.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            directories.insert(parent);
            path = parent;
        }
    }
    let has_file = |path: &str| filenames.contains(path);
    let has_dir = |path: &str| directories.contains(path);
    let world_evidence = |prefix: &str| {
        has_file(&format!("{prefix}level.dat"))
            || has_file(&format!("{prefix}level.dat_old"))
            || ["region", "DIM-1", "DIM1"]
                .iter()
                .any(|dir| has_dir(&format!("{prefix}{dir}")))
    };
    let flat = world_evidence("");
    let roots: BTreeSet<_> = members
        .iter()
        .map(|m| m.name.split('/').next().unwrap_or_default())
        .collect();
    let candidates: BTreeSet<_> = roots
        .iter()
        .filter(|first| {
            !matches!(**first, "DIM-1" | "DIM1")
                && !first.ends_with("_nether")
                && !first.ends_with("_the_end")
                && world_evidence(&format!("{first}/"))
        })
        .map(|first| first.to_string())
        .collect();
    if (flat && !candidates.is_empty()) || candidates.len() > 1 || (!flat && candidates.len() != 1)
    {
        return Err("Ambiguous or unrecognized world archive layout".into());
    }
    let base = candidates.first().cloned();
    let mut dimension_base = None;
    let mut dimensions = BTreeSet::new();
    for first in roots {
        let Some((source, dim)) = first
            .strip_suffix("_nether")
            .map(|source| (source, "DIM-1"))
            .or_else(|| {
                first
                    .strip_suffix("_the_end")
                    .map(|source| (source, "DIM1"))
            })
        else {
            continue;
        };
        let level =
            has_file(&format!("{first}/level.dat")) || has_file(&format!("{first}/level.dat_old"));
        // A suffix alone NEVER identifies a dimension. A legacy flattened
        // level.dat-only folder is genuinely ambiguous; do not relocate it.
        let strong =
            has_dir(&format!("{first}/{dim}")) || (level && has_dir(&format!("{first}/region")));
        if !strong && !level {
            continue;
        }
        if (!strong && base.as_deref() != Some(source))
            || source.is_empty()
            || dimension_base.as_ref().is_some_and(|old| old != source)
            || base.as_ref().is_some_and(|old| old != source)
        {
            return Err("Ambiguous or foreign dimension in world archive".into());
        }
        dimension_base = Some(source.to_string());
        dimensions.insert(first.to_string());
    }
    Ok(RestoreLayout { base, dimensions })
}
pub(crate) fn archive_members(
    archive: &mut zip::ZipArchive<files::MetadataBudget>,
    cap: u64,
) -> Result<Vec<(String, bool, u64)>, String> {
    let mut seen = HashSet::new();
    let mut members = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        // Metadata inspection must not instantiate an attacker-controlled
        // LZMA/Zstd dictionary before enforcing our memory policy. Historical
        // mcsm archives and ordinary datapacks use Stored/Deflated only.
        let e = archive.by_index_raw(i).map_err(|e| e.to_string())?;
        if !matches!(
            e.compression(),
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        ) {
            return Err("World/datapack ZIP supports only Stored or Deflated compression".into());
        }
        let name = e.name().strip_suffix('/').unwrap_or(e.name()).to_string();
        for p in name.split('/') {
            files::validate_name(p)?;
        }
        if e.unix_mode().is_some_and(|m| {
            m & 0o170000 != 0 && m & 0o170000 != 0o100000 && m & 0o170000 != 0o040000
        }) {
            return Err("Archive links/special files are not supported".into());
        }
        if !seen.insert(name.clone()) {
            return Err("Duplicate archive member".into());
        }
        if e.is_dir() && e.size() != 0 {
            return Err("Archive directory contains unexpected data".into());
        }
        total = total.checked_add(e.size()).ok_or("Archive size overflow")?;
        if total > cap {
            return Err("Archive exceeds extraction limit".into());
        }
        members.push((name, e.is_dir(), e.size()));
    }
    let files: HashSet<_> = members
        .iter()
        .filter(|(_, d, _)| !*d)
        .map(|(n, _, _)| n.as_str())
        .collect();
    for (name, _, _) in &members {
        let mut rest = name.as_str();
        while let Some((parent, _)) = rest.rsplit_once('/') {
            if files.contains(parent) {
                return Err("Archive file/directory conflict".into());
            }
            rest = parent;
        }
    }
    Ok(members)
}
/// Legacy entry point only infers a target from an unrenamed timestamp name.
/// The UI always calls restore_to with an explicit selected target.
pub fn restore(root: &Path, name: &str) -> Result<(), String> {
    let worlds = list_checked(root, Some(&configured_level(root)?))?;
    let candidates: Vec<_> = worlds
        .iter()
        .filter(|w| backup_matches(name, &w.name))
        .collect();
    if candidates.len() != 1 {
        return Err("Choose an explicit target world for this backup".into());
    }
    restore_to(root, name, &candidates[0].name)
}
pub fn restore_to(root: &Path, name: &str, target: &str) -> Result<(), String> {
    restore_guarded(root, name, target, |_| Ok(()))
}
pub(crate) fn restore_guarded(
    root: &Path,
    name: &str,
    target: &str,
    guard: impl Fn(&WorldTargets) -> Result<(), String>,
) -> Result<(), String> {
    restore_with_limit(
        root,
        name,
        target,
        MAX_WORLD_BYTES,
        &|_, _, _| Ok(()),
        guard,
    )
}

fn restore_with_limit(
    root: &Path,
    name: &str,
    target: &str,
    cap: u64,
    before_publish: &dyn Fn(usize, &Path, &Path) -> Result<(), String>,
    guard: impl Fn(&WorldTargets) -> Result<(), String>,
) -> Result<(), String> {
    let targets = WorldTargets::resolve(root, target)?;
    guard(&targets)?;
    let root = targets.root.as_path();
    valid_world(root, target)?;
    let mut archive = files::safe_archive(
        File::open(backup_path(root, name)?).map_err(|e| e.to_string())?,
        MAX_WORLD_ENTRIES,
        MAX_WORLD_DIRECTORY,
    )?;
    let members: Vec<_> = archive_members(&mut archive, cap)?
        .into_iter()
        .map(|(name, dir, size)| Member { name, dir, size })
        .collect();
    if members.is_empty() {
        return Err("Empty world archive".into());
    }
    let RestoreLayout { base, dimensions } = classify_layout(&members, archive.comment())?;
    let mut mapped = Vec::new();
    let mut seen = HashSet::new();
    for m in &members {
        let (first, rest) = m.name.split_once('/').unwrap_or((&m.name, ""));
        let dimension = dimensions.get(first).and_then(|name| {
            ["_nether", "_the_end"]
                .into_iter()
                .find(|s| name.ends_with(s))
        });
        let rel = if let Some(suffix) = dimension {
            if rest.is_empty() {
                format!("{target}{suffix}")
            } else {
                format!("{target}{suffix}/{rest}")
            }
        } else if let Some(base) = &base {
            if first != base {
                return Err(
                    "Unexpected archive root; only one world and its dimensions are allowed".into(),
                );
            }
            if rest.is_empty() {
                target.to_string()
            } else {
                format!("{target}/{rest}")
            }
        } else {
            format!("{target}/{}", m.name)
        };
        if !seen.insert(rel.clone()) {
            return Err("Archive paths collide after world mapping".into());
        }
        mapped.push(rel);
    }
    // Every destination is preflighted, including unused separated dimensions.
    targets.check_trees()?;
    guard(&targets)?;
    let stage = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    fs::create_dir(stage.path().join(target)).map_err(|e| e.to_string())?;
    let mut observed = 0u64;
    for (i, (member, rel)) in members.iter().zip(&mapped).enumerate() {
        let path = stage.path().join(rel);
        if member.dir {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let mut buffer = [0; 64 * 1024];
        let mut actual = 0u64;
        loop {
            let n = entry.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            observed = observed
                .checked_add(n as u64)
                .ok_or("Archive size overflow")?;
            actual = actual
                .checked_add(n as u64)
                .ok_or("Archive size overflow")?;
            if observed > cap || actual > member.size {
                return Err("Archive exceeds extraction limit/declared size".into());
            }
            out.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
        if actual != member.size {
            return Err("Truncated archive member".into());
        }
        out.sync_all().map_err(|e| e.to_string())?;
    }
    replace_worlds(stage, &targets, before_publish, || guard(&targets))
}
// Restore can remove an existing sibling even when the ZIP has no matching
// dimension, or create a missing one. Always include all three destinations.
fn world_target_names(world: &str) -> [String; 3] {
    ["", "_nether", "_the_end"].map(|suffix| format!("{world}{suffix}"))
}

pub(crate) struct WorldTargets {
    original_root: PathBuf,
    root: PathBuf,
    paths: [PathBuf; 3],
}

#[derive(PartialEq, Eq)]
pub(crate) struct WorldPathSnapshot {
    root: DirectoryId,
    main: DirectoryId,
    siblings: [Option<DirectoryId>; 2],
    pub(crate) selected: Option<DirectoryId>,
}

impl WorldPathSnapshot {
    pub(crate) fn affects_selected(&self) -> bool {
        self.selected.as_ref().is_some_and(|selected| {
            selected == &self.main || self.siblings.iter().flatten().any(|id| id == selected)
        })
    }
}

fn checked_root(root: &Path) -> Result<PathBuf, String> {
    if identity::link_like(&fs::symlink_metadata(root).map_err(|e| e.to_string())?) {
        return Err("Symlink server directories are not supported in Worlds".into());
    }
    canonical_root(root)
}

pub(crate) fn selected_directory(root: &Path, selected: &str) -> Result<DirectoryId, String> {
    let targets = WorldTargets::resolve(root, selected)?;
    targets.selected_id(selected, &directory_id)
}

impl WorldTargets {
    pub(crate) fn resolve(root: &Path, world: &str) -> Result<Self, String> {
        files::validate_name(world)?;
        let original_root = root.to_owned();
        let root = checked_root(root)?;
        let paths = world_target_names(world).map(|name| root.join(name));
        Ok(Self {
            original_root,
            root,
            paths,
        })
    }

    fn metadata(&self, path: &Path) -> Result<Option<fs::Metadata>, String> {
        let md = match fs::symlink_metadata(path) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        if identity::link_like(&md) || !md.is_dir() {
            return Err("World target must be a directory, not a symlink or reparse point".into());
        }
        if path.canonicalize().map_err(|e| e.to_string())?.parent() != Some(self.root.as_path()) {
            return Err("Path escapes server folder".into());
        }
        Ok(Some(md))
    }

    pub(crate) fn snapshot(
        &self,
        selected: &str,
        probe: impl Fn(&Path, &fs::Metadata) -> Result<DirectoryId, String>,
    ) -> Result<WorldPathSnapshot, String> {
        if checked_root(&self.original_root)? != self.root {
            return Err("Server directory moved".into());
        }
        let root_md = fs::symlink_metadata(&self.root).map_err(|e| e.to_string())?;
        if identity::link_like(&root_md) || !root_md.is_dir() {
            return Err("Server directory moved".into());
        }
        let lookup = |path: &Path| -> Result<_, String> {
            self.metadata(path)?.map(|md| probe(path, &md)).transpose()
        };
        let [main, nether, end] = &self.paths;
        Ok(WorldPathSnapshot {
            root: directory_id(&self.root, &root_md)?,
            main: lookup(main)?.ok_or("Target world no longer exists")?,
            siblings: [lookup(nether)?, lookup(end)?],
            selected: (!selected.is_empty())
                .then(|| self.selected_id(selected, &probe))
                .transpose()?,
        })
    }

    fn selected_id(
        &self,
        selected: &str,
        probe: &impl Fn(&Path, &fs::Metadata) -> Result<DirectoryId, String>,
    ) -> Result<DirectoryId, String> {
        files::validate_name(selected)?;
        let path = self.root.join(selected);
        let metadata = self
            .metadata(&path)?
            .ok_or("Selected world no longer exists")?;
        probe(&path, &metadata)
    }

    fn check_trees(&self) -> Result<(), String> {
        for path in &self.paths {
            if self.metadata(path)?.is_some() {
                tree(path)?;
            }
        }
        Ok(())
    }

    fn present_leaves(&self) -> Result<[bool; 3], String> {
        let [main, nether, end] = &self.paths;
        self.metadata(main)?
            .ok_or("Target world no longer exists")?;
        Ok([
            true,
            self.metadata(nether)?.is_some(),
            self.metadata(end)?.is_some(),
        ])
    }
}
/// Rename old directories into an owned rollback container, then publish all
/// staged directories. I/O failure reverses BOTH phases. Rollback failures keep
/// the owned old container and return its recovery path instead of deleting it.
fn replace_worlds(
    stage: tempfile::TempDir,
    targets: &WorldTargets,
    hook: &dyn Fn(usize, &Path, &Path) -> Result<(), String>,
    admit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let old = tempfile::tempdir_in(&targets.root).map_err(|e| e.to_string())?;
    let present = targets.present_leaves();
    admit()?;
    let present = present?;
    let mut saved = Vec::new();
    let mut published = Vec::new();
    let result = (|| {
        for (dest, present) in targets.paths.iter().zip(present) {
            let name = dest.file_name().ok_or("Missing world name")?;
            if present {
                let backup = old.path().join(name);
                fs::rename(dest, &backup).map_err(|e| e.to_string())?;
                saved.push((backup, dest.clone()));
            }
        }
        for (i, dest) in targets.paths.iter().enumerate() {
            let src = stage
                .path()
                .join(dest.file_name().ok_or("Missing world name")?);
            hook(i, &src, dest)?;
            if exists(&src)? {
                fs::rename(&src, dest).map_err(|e| e.to_string())?;
                published.push((dest.clone(), src));
            }
        }
        Ok::<_, String>(())
    })();
    if let Err(e) = result {
        let mut rollback_error = None;
        for (dest, src) in published.into_iter().rev() {
            if let Err(err) = fs::rename(dest, src) {
                rollback_error = Some(err.to_string());
            }
        }
        for (backup, dest) in saved.into_iter().rev() {
            if let Err(err) = fs::rename(backup, dest) {
                rollback_error = Some(err.to_string());
            }
        }
        if let Some(err) = rollback_error {
            let recovery = old.keep();
            let staged = stage.keep();
            return Err(format!(
                "{e}; rollback failed: {err}; recover old data from {}, staged {}",
                recovery.display(),
                staged.display()
            ));
        }
        return Err(e);
    }
    Ok(())
}
pub fn delete(root: &Path, world: &str) -> Result<(), String> {
    delete_guarded(root, world, |_| Ok(()))
}

pub(crate) fn delete_guarded(
    root: &Path,
    world: &str,
    guard: impl Fn(&WorldTargets) -> Result<(), String>,
) -> Result<(), String> {
    let targets = WorldTargets::resolve(root, world)?;
    guard(&targets)?;
    let root = targets.root.as_path();
    valid_world(root, world)?;
    targets.check_trees()?;
    let mut backups = Vec::new();
    for n in list_backups_checked(root)? {
        if ["", "_nether", "_the_end"]
            .iter()
            .any(|s| backup_matches(&n, &format!("{world}{s}")))
        {
            backups.push(backup_path(root, &n)?);
        }
    }
    let trash = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    let present = targets.present_leaves();
    guard(&targets)?;
    let present = present?;
    let worlds = targets
        .paths
        .into_iter()
        .zip(present)
        .filter_map(|(p, exists)| exists.then_some(p));
    let mut moved = Vec::new();
    for (i, p) in worlds.chain(backups).enumerate() {
        let dest = trash.path().join(i.to_string());
        if let Err(e) = fs::rename(&p, &dest) {
            for (src, old) in moved.into_iter().rev() {
                if let Err(err) = fs::rename(src, old) {
                    let kept = trash.keep();
                    return Err(format!(
                        "{e}; rollback failed: {err}; recovery {}",
                        kept.display()
                    ));
                }
            }
            return Err(e.to_string());
        }
        moved.push((dest, p));
    }
    Ok(())
}
#[cfg(test)]
pub(crate) fn restore_test_limit(
    root: &Path,
    name: &str,
    target: &str,
    cap: u64,
    fail: bool,
) -> Result<(), String> {
    restore_with_limit(
        root,
        name,
        target,
        cap,
        &|i, _, _| {
            if fail && i == 1 {
                Err("Injected publish failure".into())
            } else {
                Ok(())
            }
        },
        |_| Ok(()),
    )
}

#[cfg(all(test, any(unix, windows)))]
mod identity_tests {
    use super::*;

    #[test]
    fn archive_overlap_uses_native_identity_or_distinct_names_on_temp_volume() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for name in ["world", "world_nether"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let targets = WorldTargets::resolve(root, "world").unwrap();
        let affects = |selected| {
            targets
                .snapshot(selected, directory_id)
                .unwrap()
                .affects_selected()
        };
        assert!(affects("world"));
        assert!(affects("world_nether"));
        assert!(!affects(""));
        assert!(targets.snapshot("world_the_end", directory_id).is_err());
        if root.join("world_NETHER").try_exists().unwrap() {
            assert!(affects("world_NETHER"));
            assert!(affects("WORLD"));
        } else {
            fs::create_dir(root.join("world_NETHER")).unwrap();
            assert!(!affects("world_NETHER"));
        }
        assert!(targets.snapshot("not-present", directory_id).is_err());
        assert!(targets
            .snapshot("world_NETHER", |_, _| Err("unavailable identity".into()))
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn archive_overlap_rejects_both_selected_and_destination_links_before_probing_them() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for name in ["world", "other"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        symlink(root.join("world"), root.join("alias")).unwrap();
        symlink(root.join("other"), root.join("world_nether")).unwrap();
        let targets = WorldTargets::resolve(root, "world").unwrap();
        for selected in ["alias", "other"] {
            assert!(targets
                .snapshot(selected, |path, metadata| {
                    assert!(!identity::link_like(metadata), "probed {path:?}");
                    directory_id(path, metadata)
                })
                .err()
                .unwrap()
                .contains("symlink"));
        }
    }

    #[test]
    fn archive_confirmation_accepts_unchanged_snapshot_and_cleans_owned_containers() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (name, bytes) in [("world", b"original"), ("other", b"selected")] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("level.dat"), bytes).unwrap();
        }
        let zip = backup(root, "world").unwrap();
        let targets = WorldTargets::resolve(root, "world").unwrap();
        let before = || targets.snapshot("other", directory_id).unwrap();
        let guard = |confirmed: WorldPathSnapshot| {
            move |live: &WorldTargets| {
                assert!(live.snapshot("other", directory_id)? == confirmed);
                Ok(())
            }
        };
        fs::write(root.join("world/level.dat"), b"changed content").unwrap();
        restore_guarded(root, &zip, "world", guard(before())).unwrap();
        assert_eq!(fs::read(root.join("world/level.dat")).unwrap(), b"original");
        delete_guarded(root, "world", guard(before())).unwrap();
        assert!(!root.join("world").exists());
        assert_eq!(fs::read(root.join("other/level.dat")).unwrap(), b"selected");
        assert_eq!(fs::read_dir(root).unwrap().count(), 2); // other and backups, no trash/stage
    }

    #[cfg(unix)]
    #[test]
    fn archive_confirmation_rejects_real_changes_at_each_service_write_admission() {
        use std::cell::Cell;
        for (restore, last_check) in [(true, 3), (false, 2)] {
            for change in [
                "swap",
                "missing-main",
                "new-sibling",
                "replaced-sibling",
                "selected-only",
            ] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path();
                let put = |name: &str, tag: &str| {
                    fs::create_dir(root.join(name)).unwrap();
                    fs::write(root.join(name).join("level.dat"), tag).unwrap();
                };
                let mv = |from, to| fs::rename(root.join(from), root.join(to)).unwrap();
                put("A", "confirmed target");
                put("B", "original selected");
                put("A_nether", "original sibling");
                let zip = backup(root, "A").unwrap();
                let targets = WorldTargets::resolve(root, "A").unwrap();
                let confirmed = targets.snapshot("B", directory_id).unwrap();
                assert!(!confirmed.affects_selected());
                let calls = Cell::new(0);
                let guard = |live: &WorldTargets| {
                    calls.set(calls.get() + 1);
                    if calls.get() == last_check {
                        match change {
                            "swap" => {
                                mv("A", "A-old");
                                mv("B", "A");
                                put("B", "replacement selected");
                            }
                            "missing-main" => mv("A", "A-old"),
                            "new-sibling" => put("A_the_end", "new sibling"),
                            "replaced-sibling" => {
                                mv("A_nether", "sibling-old");
                                put("A_nether", "new sibling");
                            }
                            "selected-only" => {
                                mv("B", "B-old");
                                put("B", "replacement selected");
                            }
                            _ => unreachable!(),
                        }
                    }
                    let snapshot = live.snapshot("B", directory_id)?;
                    assert!(!snapshot.affects_selected(), "overlap never changed");
                    (snapshot == confirmed)
                        .then_some(())
                        .ok_or("identity or presence changed".into())
                };
                let result = if restore {
                    restore_guarded(root, &zip, "A", guard)
                } else {
                    delete_guarded(root, "A", guard)
                };
                assert_eq!(calls.get(), last_check);
                assert_eq!(
                    result.unwrap_err(),
                    if change == "missing-main" {
                        "Target world no longer exists"
                    } else {
                        "identity or presence changed"
                    }
                );
                let get =
                    |name: &str| fs::read_to_string(root.join(name).join("level.dat")).unwrap();
                assert!(root.join("backups").join(&zip).is_file());
                match change {
                    "swap" => {
                        assert_eq!(get("A-old"), "confirmed target");
                        assert_eq!(get("A"), "original selected");
                        assert_eq!(get("B"), "replacement selected");
                    }
                    "missing-main" => {
                        assert!(!root.join("A").exists());
                        assert_eq!(get("A-old"), "confirmed target");
                    }
                    "new-sibling" => assert_eq!(get("A_the_end"), "new sibling"),
                    "replaced-sibling" => {
                        assert_eq!(get("sibling-old"), "original sibling");
                        assert_eq!(get("A_nether"), "new sibling");
                    }
                    "selected-only" => {
                        assert_eq!(get("B-old"), "original selected");
                        assert_eq!(get("B"), "replacement selected");
                    }
                    _ => unreachable!(),
                }
                assert!(fs::read_dir(root).unwrap().all(|e| !e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')));
            }
        }
    }
}
