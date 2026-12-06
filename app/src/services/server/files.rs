//! Confined file operations. All symlinks are deliberately rejected (including
//! internal links). Not a sandbox against an adversarial external rename race.
//! Callers admit mutations with runtime::reserve and run them off the UI thread.
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
pub const MAX_ARCHIVE_ENTRIES: usize = 10_000;
pub const MAX_EXTRACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ZIP_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ZIP64_EXTENSION_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim().is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0', ':'])
    {
        return Err("Invalid name: use a single path component".into());
    }
    Ok(())
}
fn components(rel: &str) -> Result<Vec<&str>, String> {
    if rel.is_empty() {
        return Ok(vec![]);
    }
    let parts: Vec<_> = rel.split('/').collect();
    for part in &parts {
        validate_name(part)?;
    }
    Ok(parts)
}
/// Validate every existing ancestor, not just the complete destination. In
/// particular `outside-symlink/nonexistent` cannot exploit canonicalize failure.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    if !base.is_dir() {
        return Err("Not a server directory".into());
    }
    let mut path = base.clone();
    for part in components(rel)? {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    return Err("Symlinks are not supported in Files".into());
                }
                if !path
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                    .starts_with(&base)
                {
                    return Err("Path escapes server folder".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(path)
}
fn source(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() {
        return Err("The server root cannot be a source".into());
    }
    resolve(root, rel)
}
pub fn rel_display(root: &Path, target: &Path) -> String {
    target
        .strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}
pub fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.into()
    } else {
        format!("{path}/{name}")
    }
}
pub fn list(root: &Path, rel: &str) -> Result<Vec<FileEntry>, String> {
    let path = resolve(root, rel)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        // Show links as entries, but opening or mutating them is explicitly rejected.
        let md = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        items.push(FileEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: md.is_dir(),
            size: md.len(),
            modified: md
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
                .unwrap_or_default(),
        });
    }
    sort_entries(&mut items, "name", false);
    Ok(items)
}
pub fn sort_entries(items: &mut [FileEntry], key: &str, desc: bool) {
    items.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            let order = match key {
                "size" => a.size.cmp(&b.size),
                "modified" => a.modified.cmp(&b.modified),
                _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            }
            .then_with(|| a.name.cmp(&b.name));
            if desc {
                order.reverse()
            } else {
                order
            }
        })
    });
}
pub fn size_text(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GiB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MiB", n as f64 / (1u64 << 20) as f64)
    } else if n >= 1024 {
        format!("{:.0} KiB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    }
}
fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Not a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("File exceeds preview size limit".into());
    }
    Ok(bytes)
}
pub fn read_text(root: &Path, rel: &str) -> Result<String, String> {
    let bytes = bounded_read(&source(root, rel)?, MAX_READ_BYTES)?;
    if bytes.contains(&0) {
        return Err("This looks like a binary file — can't edit as text".into());
    }
    String::from_utf8(bytes)
        .map_err(|_| "This looks like a binary file — can't edit as text".into())
}
pub fn save_document(root: &Path, rel: &str, original: &str, content: &str) -> Result<(), String> {
    if content.len() as u64 > MAX_READ_BYTES || content.contains('\0') {
        return Err("Text exceeds editor limits".into());
    }
    let path = source(root, rel)?;
    if read_text(root, rel)? != original {
        return Err("File changed on disk; reopen before saving".into());
    }
    atomic_text(&path, content)
}
fn atomic_text(path: &Path, content: &str) -> Result<(), String> {
    let permissions = fs::metadata(path).map_err(|e| e.to_string())?.permissions();
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid path")?)
        .map_err(|e| e.to_string())?;
    temp.as_file()
        .set_permissions(permissions)
        .map_err(|e| e.to_string())?;
    temp.write_all(content.as_bytes())
        .map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn write_text(root: &Path, rel: &str, content: &str) -> Result<(), String> {
    let original = read_text(root, rel)?;
    save_document(root, rel, &original, content)
}
pub fn create_entry(root: &Path, rel: &str, is_dir: bool) -> Result<(), String> {
    let path = source(root, rel)?;
    if is_dir {
        fs::create_dir(path).map_err(|e| e.to_string())
    } else {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}
/// Dedupe nested selections before any work, with complete source preflight.
pub fn normalized_sources(root: &Path, rels: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut paths = rels
        .iter()
        .map(|r| source(root, r))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    paths.dedup();
    let mut result: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !result.iter().any(|p| path.starts_with(p)) {
            check_tree(&path)?;
            result.push(path);
        }
    }
    Ok(result)
}
fn check_tree(path: &Path) -> Result<(), String> {
    let md = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if md.file_type().is_symlink() {
        return Err("Symlinks are not supported in Files".into());
    }
    if md.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            check_tree(&entry.map_err(|e| e.to_string())?.path())?;
        }
    } else if !md.is_file() {
        return Err("Not a regular file".into());
    }
    Ok(())
}
pub fn delete_many(root: &Path, rels: &[String]) -> Result<usize, String> {
    let paths = normalized_sources(root, rels)?;
    for path in &paths {
        if path.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
        .map_err(|e| e.to_string())?;
    }
    Ok(paths.len())
}
pub fn rename(root: &Path, rel: &str, new_name: &str) -> Result<(), String> {
    validate_name(new_name)?;
    let src = source(root, rel)?;
    let dest = src.parent().ok_or("Invalid path")?.join(new_name);
    if entry_exists(&dest)? {
        return Err("A file with that name already exists".into());
    }
    fs::rename(src, dest).map_err(|e| e.to_string())
}
/// Unlike try_exists, this includes dangling symlinks and propagates I/O errors.
fn entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn collision(dest: &Path, name: &str) -> Result<PathBuf, String> {
    validate_name(name)?;
    let mut path = dest.join(name);
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut n = 1u64;
    while entry_exists(&path)? {
        path = dest.join(format!("{stem} ({n}){ext}"));
        n = n.checked_add(1).ok_or("Too many collisions")?;
    }
    Ok(path)
}
fn copy_tree(src: &Path, dest: &Path) -> Result<(), String> {
    if fs::symlink_metadata(src)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        fs::create_dir(dest).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else {
        let mut input = File::open(src).map_err(|e| e.to_string())?;
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest)
            .map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut out).map_err(|e| e.to_string())?;
        out.set_permissions(input.metadata().map_err(|e| e.to_string())?.permissions())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub fn copy_move(
    root: &Path,
    rels: &[String],
    dest_dir: &str,
    is_move: bool,
) -> Result<(), String> {
    let sources = normalized_sources(root, rels)?;
    let dest = resolve(root, dest_dir)?;
    if !dest.is_dir() {
        return Err("Destination is not a directory".into());
    }
    for src in &sources {
        if dest.starts_with(src) {
            return Err("Cannot copy a folder into itself".into());
        }
    }
    for src in sources {
        let name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Invalid name")?;
        // Moving into the same parent is a no-op; copying creates a suffix copy.
        if is_move && dest.join(name) == src {
            continue;
        }
        let target = collision(&dest, name)?;
        if is_move {
            fs::rename(&src, target).map_err(|e| e.to_string())?;
        } else {
            copy_tree(&src, &target)?;
        }
    }
    Ok(())
}
pub fn upload_many(root: &Path, rel: &str, sources: &[String]) -> Result<usize, String> {
    let dest = resolve(root, rel)?;
    if !dest.is_dir() {
        return Err("Destination is not a directory".into());
    }
    for src in sources {
        let md = fs::symlink_metadata(src).map_err(|e| e.to_string())?;
        if !md.is_file() || md.file_type().is_symlink() {
            return Err("Upload requires regular files, not symlinks".into());
        }
    }
    for src in sources {
        let src = Path::new(src);
        let name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Invalid name")?;
        copy_tree(src, &collision(&dest, name)?)?;
    }
    Ok(sources.len())
}
pub fn make_archive(
    root: &Path,
    rels: &[String],
    base_dir: &str,
    name: String,
) -> Result<String, String> {
    validate_name(&name)?;
    let name = if name.to_lowercase().ends_with(".zip") {
        name
    } else {
        format!("{name}.zip")
    };
    let sources = normalized_sources(root, rels)?;
    let base = resolve(root, base_dir)?;
    let dest = base.join(name);
    if entry_exists(&dest)? {
        return Err("Archive already exists".into());
    }
    // Snapshot member paths BEFORE creating output, so a containing directory
    // can never include the ZIP or temporary ZIP itself.
    let canonical_root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut members = Vec::new();
    for src in sources {
        collect_members(&src, &mut members)?;
    }
    let mut temp = tempfile::NamedTempFile::new_in(base).map_err(|e| e.to_string())?;
    {
        let mut zip = zip::ZipWriter::new(temp.as_file_mut());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for path in members {
            let name = rel_display(&canonical_root, &path);
            components(&name)?;
            if path.is_dir() {
                zip.add_directory(format!("{name}/"), options)
                    .map_err(|e| e.to_string())?;
            } else {
                zip.start_file(name, options).map_err(|e| e.to_string())?;
                std::io::copy(&mut File::open(path).map_err(|e| e.to_string())?, &mut zip)
                    .map_err(|e| e.to_string())?;
            }
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist_noclobber(&dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().into_owned())
}
fn collect_members(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if out.len() >= MAX_ARCHIVE_ENTRIES {
        return Err("Too many archive entries".into());
    }
    out.push(path.to_owned());
    if path.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            collect_members(&entry.map_err(|e| e.to_string())?.path(), out)?;
        }
    }
    Ok(())
}
/// Reject first, stage and CRC-check everything, then publish. Conflict policy:
/// existing directories may be merged, but existing files are NEVER overwritten.
pub fn extract_archive(root: &Path, rel: &str, dest_dir: &str) -> Result<(), String> {
    extract_with_limits(root, rel, dest_dir, MAX_ARCHIVE_ENTRIES, MAX_EXTRACT_BYTES)
}
fn extract_with_limits(
    root: &Path,
    rel: &str,
    dest_dir: &str,
    max_entries: usize,
    max_bytes: u64,
) -> Result<(), String> {
    let dest = resolve(root, dest_dir)?;
    if !dest.is_dir() {
        return Err("Destination is not a directory".into());
    }
    let input = File::open(source(root, rel)?).map_err(|e| e.to_string())?;
    let mut archive = safe_archive(input, max_entries, MAX_ZIP_DIRECTORY_BYTES)?;
    if archive.len() > max_entries {
        return Err("Too many archive entries".into());
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry
            .name()
            .strip_suffix('/')
            .unwrap_or(entry.name())
            .to_string();
        if name.is_empty() {
            return Err("Invalid archive path".into());
        }
        components(&name)?;
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err("Archive symlinks are not supported".into());
        }
        if !seen.insert(name.clone()) {
            return Err("Duplicate archive path".into());
        }
        total = total
            .checked_add(entry.size())
            .ok_or("Archive size overflow")?;
        if total > max_bytes {
            return Err("Archive exceeds extraction limit".into());
        }
        let target = resolve(&dest, &name)?;
        if target.exists() && !(entry.is_dir() && target.is_dir()) {
            return Err("Archive conflicts with existing files".into());
        }
        // Existing ancestors must be directories, even when target doesn't exist.
        let mut parent = target.parent();
        while let Some(p) = parent {
            if p == dest {
                break;
            }
            if p.exists() && !p.is_dir() {
                return Err("Archive conflicts with existing files".into());
            }
            parent = p.parent();
        }
        names.push((name, entry.is_dir()));
    }
    // Detect file-as-ancestor conflicts within the archive during preflight.
    for (name, is_dir) in &names {
        if !is_dir
            && names
                .iter()
                .any(|(other, _)| other.starts_with(&format!("{name}/")))
        {
            return Err("Conflicting archive paths".into());
        }
    }
    let staging = tempfile::tempdir_in(&dest).map_err(|e| e.to_string())?;
    let mut observed = 0u64;
    for (i, (name, is_dir)) in names.iter().enumerate() {
        let path = staging.path().join(name);
        if *is_dir {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let n = entry.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            observed = observed
                .checked_add(n as u64)
                .ok_or("Archive size overflow")?;
            if observed > max_bytes {
                return Err("Archive exceeds extraction limit".into());
            }
            out.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
    }
    // Staged bytes are validated; publish without overwriting any existing file.
    publish(staging.path(), &dest)
}
fn publish(src: &Path, dest: &Path) -> Result<(), String> {
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = dest.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            if !target.exists() {
                fs::create_dir(&target).map_err(|e| e.to_string())?;
            }
            publish(&entry.path(), &target)?;
        } else {
            // hard_link is atomic no-clobber and same filesystem as staging.
            fs::hard_link(entry.path(), target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Bound central-directory allocation BEFORE ZipArchive collects metadata.
/// ZIP64 is accepted, but multi-disk and trailing-data ZIPs are not supported.
fn preflight_directory(
    file: &mut File,
    max_entries: usize,
    max_directory: u64,
) -> Result<(u64, Vec<u8>), String> {
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let tail_len = length.min(65_557) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; tail_len];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && i + 22 + usize::from(u16::from_le_bytes([tail[i + 20], tail[i + 21]]))
                    == tail.len()
        })
        .ok_or("Invalid ZIP end record")?;
    if tail[at + 4..at + 8] != [0, 0, 0, 0] {
        return Err("Multi-disk ZIP is not supported".into());
    }
    let mut count = u64::from(u16::from_le_bytes([tail[at + 10], tail[at + 11]]));
    if u64::from(u16::from_le_bytes([tail[at + 8], tail[at + 9]])) != count {
        return Err("Inconsistent ZIP entry count".into());
    }
    let mut directory_size = u64::from(u32::from_le_bytes(
        tail[at + 12..at + 16]
            .try_into()
            .map_err(|_| "Invalid ZIP")?,
    ));
    let mut offset = u64::from(u32::from_le_bytes(
        tail[at + 16..at + 20]
            .try_into()
            .map_err(|_| "Invalid ZIP")?,
    ));
    let eocd = length - tail_len as u64 + at as u64;
    let mut directory_end = eocd;
    if count == u64::from(u16::MAX)
        || directory_size == u64::from(u32::MAX)
        || offset == u64::from(u32::MAX)
    {
        let locator_position = eocd.checked_sub(20).ok_or("Invalid ZIP64 locator")?;
        file.seek(SeekFrom::Start(locator_position))
            .map_err(|e| e.to_string())?;
        let mut locator = [0; 20];
        file.read_exact(&mut locator).map_err(|e| e.to_string())?;
        if !locator.starts_with(b"PK\x06\x07")
            || locator[4..8] != [0; 4]
            || locator[16..20] != 1u32.to_le_bytes()
        {
            return Err("Invalid ZIP64 locator".into());
        }
        let position = u64::from_le_bytes(locator[8..16].try_into().map_err(|_| "Invalid ZIP64")?);
        // Only fixed-size reads until ALL sizes and physical offsets are checked.
        if position
            .checked_add(56)
            .is_none_or(|end| end > locator_position)
        {
            return Err("Invalid ZIP64 record bounds".into());
        }
        file.seek(SeekFrom::Start(position))
            .map_err(|e| e.to_string())?;
        let mut record = [0; 56];
        file.read_exact(&mut record).map_err(|e| e.to_string())?;
        if !record.starts_with(b"PK\x06\x06") || record[16..24] != [0; 8] {
            return Err("Invalid or multi-disk ZIP64".into());
        }
        let record_size =
            u64::from_le_bytes(record[4..12].try_into().map_err(|_| "Invalid ZIP64")?);
        let extension_size = record_size
            .checked_sub(44)
            .ok_or("Invalid ZIP64 record size")?;
        if extension_size > MAX_ZIP64_EXTENSION_BYTES {
            return Err("ZIP64 extensible data exceeds metadata limit".into());
        }
        if position
            .checked_add(12)
            .and_then(|p| p.checked_add(record_size))
            != Some(locator_position)
        {
            return Err("Invalid ZIP64 record bounds".into());
        }
        count = u64::from_le_bytes(record[32..40].try_into().map_err(|_| "Invalid ZIP64")?);
        if u64::from_le_bytes(record[24..32].try_into().map_err(|_| "Invalid ZIP64")?) != count {
            return Err("Inconsistent ZIP64 entry count".into());
        }
        directory_size =
            u64::from_le_bytes(record[40..48].try_into().map_err(|_| "Invalid ZIP64")?);
        offset = u64::from_le_bytes(record[48..56].try_into().map_err(|_| "Invalid ZIP64")?);
        directory_end = position;
    }
    if count > max_entries as u64 || directory_size > max_directory {
        return Err("ZIP central directory exceeds preview limits".into());
    }
    if offset.checked_add(directory_size) != Some(directory_end)
        || count
            .checked_mul(46)
            .is_none_or(|minimum| minimum > directory_size)
    {
        return Err("Invalid ZIP central directory bounds".into());
    }
    // zip 2.4 can backtrack to alternative end records after a parse error,
    // including signatures embedded in comments/extra fields. Inspect every
    // possible ZIP64 header in the bounded immutable metadata snapshot, not
    // just the final locator's target, before it can allocate from those fields.
    let metadata_size = length
        .checked_sub(offset)
        .ok_or("Invalid ZIP metadata bounds")?;
    if metadata_size > max_directory + MAX_ZIP64_EXTENSION_BYTES + 65_657 {
        return Err("ZIP metadata exceeds memory limit".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut metadata = vec![0; metadata_size as usize];
    file.read_exact(&mut metadata).map_err(|e| e.to_string())?;
    for header in metadata
        .windows(56)
        .filter(|h| h.starts_with(b"PK\x06\x06"))
    {
        let size = u64::from_le_bytes(header[4..12].try_into().map_err(|_| "Invalid ZIP64")?);
        let entries = u64::from_le_bytes(header[32..40].try_into().map_err(|_| "Invalid ZIP64")?);
        if !(44..=44 + MAX_ZIP64_EXTENSION_BYTES).contains(&size) || entries > max_entries as u64 {
            return Err("ZIP64 candidate exceeds metadata limits".into());
        }
    }
    file.rewind().map_err(|e| e.to_string())?;
    Ok((offset, metadata))
}
/// Shared ZIP64 allocation protection. Disk limits never imply unbounded metadata.
pub(crate) fn safe_archive(
    mut file: File,
    max_entries: usize,
    max_directory: u64,
) -> Result<zip::ZipArchive<MetadataBudget>, String> {
    let (metadata_start, metadata) = preflight_directory(&mut file, max_entries, max_directory)?;
    let budget = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(max_directory * 2));
    let archive = zip::ZipArchive::new(MetadataBudget {
        file,
        budget: budget.clone(),
        metadata_start,
        metadata,
    })
    .map_err(|e| e.to_string())?;
    budget.store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
    if archive.len() > max_entries {
        return Err("Too many archive entries".into());
    }
    Ok(archive)
}
pub(crate) struct MetadataBudget {
    file: File,
    budget: std::sync::Arc<std::sync::atomic::AtomicU64>,
    metadata_start: u64,
    metadata: Vec<u8>,
}

/// zip 2 deduplicates central entries in its internal name map. Pack import
/// must reject those records rather than silently accepting the last file.
/// This uses the same bounded ZIP64 preflight, before the decoder is entered.
pub(crate) fn distinct_archive(
    mut file: File,
    max_entries: usize,
    max_directory: u64,
) -> Result<zip::ZipArchive<MetadataBudget>, String> {
    let (_, metadata) = preflight_directory(&mut file, max_entries, max_directory)?;
    let mut at = 0usize;
    let mut count = 0usize;
    let mut names = HashSet::new();
    while metadata.get(at..at + 4) == Some(b"PK\x01\x02".as_slice()) {
        let header = metadata
            .get(at..at + 46)
            .ok_or("Invalid ZIP central entry")?;
        let length = usize::from(u16::from_le_bytes([header[28], header[29]]));
        let extra = usize::from(u16::from_le_bytes([header[30], header[31]]));
        let comment = usize::from(u16::from_le_bytes([header[32], header[33]]));
        if length == 0 || length > 1024 {
            return Err("ZIP path exceeds name limit".into());
        }
        let name = metadata
            .get(at + 46..at + 46 + length)
            .ok_or("Invalid ZIP central filename")?;
        if !names.insert(name.to_vec()) {
            return Err("Duplicate ZIP central filename".into());
        }
        at = at
            .checked_add(46 + length + extra + comment)
            .ok_or("Invalid ZIP central size")?;
        if at > metadata.len() {
            return Err("Invalid ZIP central bounds".into());
        }
        count += 1;
        if count > max_entries {
            return Err("Too many ZIP central entries".into());
        }
    }
    let archive = safe_archive(file, max_entries, max_directory)?;
    if archive.len() != count {
        return Err("Duplicate or inconsistent ZIP central inventory".into());
    }
    Ok(archive)
}
impl Read for MetadataBudget {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.budget.load(std::sync::atomic::Ordering::Relaxed);
        if remaining == u64::MAX {
            return self.file.read(buffer);
        }
        if remaining == 0 {
            return Err(std::io::Error::other("ZIP metadata exceeds memory limit"));
        }
        let length = buffer.len().min(remaining as usize);
        let position = self.file.stream_position()?;
        // zip 2.4.2 also reads the fixed 30-byte local-file header while
        // collecting central entries (only to calculate data_start). Permit
        // that exact block, never arbitrary payload/search reads. An EOCD64
        // parser asks for 56 bytes and cannot consume an unchecked record here.
        // Local-name/extra lengths are u16 and only skipped, not allocated.
        if position < self.metadata_start
            && buffer.len() == 30
            && length == 30
            && position
                .checked_add(30)
                .is_some_and(|end| end <= self.metadata_start)
        {
            let mut header = [0; 30];
            self.file.read_exact(&mut header)?;
            if header.starts_with(b"PK\x03\x04") {
                buffer.copy_from_slice(&header);
                self.budget
                    .fetch_sub(30, std::sync::atomic::Ordering::Relaxed);
                return Ok(30);
            }
            self.file.seek(SeekFrom::Start(position))?;
        }
        // During metadata parsing the payload is invisible. In particular a
        // failed parse cannot discover an unchecked ZIP64 record in sparse or
        // compressed data. Zeroes also allow zip's fixed-size backwards scans
        // to straddle the beginning of our validated metadata region.
        let n = if position < self.metadata_start {
            let n = length.min((self.metadata_start - position).min(usize::MAX as u64) as usize);
            buffer[..n].fill(0);
            n
        } else {
            let start = usize::try_from(position - self.metadata_start).unwrap_or(usize::MAX);
            let data = self.metadata.get(start..).unwrap_or_default();
            let n = length.min(data.len());
            buffer[..n].copy_from_slice(&data[..n]);
            n
        };
        self.file.seek(SeekFrom::Current(n as i64))?;
        self.budget
            .fetch_sub(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}
impl Seek for MetadataBudget {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }
}

pub struct DecodedImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}
pub fn is_image(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico"
        )
    })
}
fn dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || u64::from(width) * u64::from(height) > 16 * 1024 * 1024
    {
        return Err("Image dimensions exceed preview limit".into());
    }
    Ok(())
}
pub fn read_image(root: &Path, rel: &str) -> Result<DecodedImage, String> {
    let bytes = bounded_read(&source(root, rel)?, MAX_IMAGE_BYTES)?;
    decode_image(&bytes, rel)
}
/// Passive local preview: identical sandbox/decoder limits to the full viewer,
/// then a bounded RGBA downscale. Call off UI; never resolves remote resources.
pub fn read_thumbnail(root: &Path, rel: &str) -> Result<DecodedImage, String> {
    let decoded = read_image(root, rel)?;
    let image = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.rgba)
        .ok_or("Invalid decoded image")?;
    let small = if image.width() > 96 || image.height() > 96 {
        image::DynamicImage::ImageRgba8(image)
            .thumbnail(96, 96)
            .into_rgba8()
    } else {
        image
    };
    Ok(DecodedImage {
        width: small.width(),
        height: small.height(),
        rgba: small.into_raw(),
    })
}
pub fn decode_image(bytes: &[u8], name: &str) -> Result<DecodedImage, String> {
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("File exceeds preview size limit".into());
    }
    if name.to_ascii_lowercase().ends_with(".svg") {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        // No external files, embedded images, filters or unbounded nested SVG.
        // This intentionally supports standalone vector SVG, not browser pages.
        if text.contains("href") || text.contains("<!ENTITY") || text.contains("<filter") {
            return Err("SVG external resources, images and filters are not supported".into());
        }
        let opts = resvg::usvg::Options {
            image_href_resolver: resvg::usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = resvg::usvg::Tree::from_data(bytes, &opts).map_err(|e| e.to_string())?;
        validate_svg_group(tree.root(), 0, &mut 0)?;
        let size = tree.size().to_int_size();
        dimensions(size.width(), size.height())?;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
            .ok_or("Cannot allocate image")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::default(),
            &mut pixmap.as_mut(),
        );
        // tiny-skia is premultiplied; convert once off UI for from_rgba8.
        let mut rgba = pixmap.take();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let a = u32::from(pixel[3]);
            for c in &mut pixel[..3] {
                *c = (u32::from(*c) * 255 + a / 2)
                    .checked_div(a)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
        return Ok(DecodedImage {
            rgba,
            width: size.width(),
            height: size.height(),
        });
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    use image::ImageDecoder;
    let (width, height) = decoder.dimensions();
    dimensions(width, height)?;
    let image = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    Ok(DecodedImage {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn validate_svg_group(
    group: &resvg::usvg::Group,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), String> {
    // Prevent renderer layer/filter allocations independently of encoded XML
    // spelling/namespaces. Simple standalone vectors are supported; layered
    // effects and embedded images deliberately return an explicit error.
    if depth > 32
        || group.should_isolate()
        || group.clip_path().is_some()
        || group.mask().is_some()
        || !group.filters().is_empty()
    {
        return Err("SVG layers, clipping, masks and filters are not supported in previews".into());
    }
    for node in group.children() {
        *nodes += 1;
        if *nodes > 20_000 {
            return Err("SVG exceeds preview complexity limit".into());
        }
        match node {
            resvg::usvg::Node::Group(g) => validate_svg_group(g, depth + 1, nodes)?,
            resvg::usvg::Node::Path(path) => {
                if path
                    .fill()
                    .is_some_and(|f| matches!(f.paint(), resvg::usvg::Paint::Pattern(_)))
                    || path
                        .stroke()
                        .is_some_and(|s| matches!(s.paint(), resvg::usvg::Paint::Pattern(_)))
                {
                    return Err("SVG pattern paints are not supported in previews".into());
                }
            }
            resvg::usvg::Node::Image(_) => {
                return Err("SVG embedded images are not supported".into())
            }
            _ => {}
        }
        // Includes referenced paint/effect trees and flattened text, not only
        // children of Group. Never let resvg discover an unchecked subtree.
        let mut result = Ok(());
        node.subroots(|root| {
            if result.is_ok() {
                result = validate_svg_group(root, depth + 1, nodes);
            }
        });
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
