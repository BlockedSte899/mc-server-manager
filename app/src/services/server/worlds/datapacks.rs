use super::*;
use std::{
    fs::File,
    io::{Read, Write},
};
pub const MAX_PACK_BYTES: u64 = 128 * 1024 * 1024;
/// Legacy command semantics: an unknown/any MC version does not add a facet.
pub fn game_version_filter(mc: &str) -> Option<&str> {
    if mc.is_empty() || mc == ".*" {
        None
    } else {
        Some(mc)
    }
}
const DISABLED: &str = ".disabled";
#[derive(Debug, Clone, Serialize)]
pub struct DatapackInfo {
    pub name: String,
    pub enabled: bool,
    pub kind: String,
}
fn packs(root: &Path, world: &str) -> Result<PathBuf, String> {
    valid_world(root, world)?;
    files::resolve(root, &format!("{world}/datapacks"))
}
fn pack_path(root: &Path, world: &str, name: &str, enabled: bool) -> Result<PathBuf, String> {
    files::validate_name(name)?;
    if name.starts_with('.') {
        return Err("Invalid datapack name".into());
    }
    packs(root, world)?;
    files::resolve(
        root,
        &format!(
            "{world}/datapacks/{}{name}",
            if enabled { "" } else { ".disabled/" }
        ),
    )
}
pub fn list_datapacks(root: &Path, world: &str) -> Result<Vec<DatapackInfo>, String> {
    let dir = packs(root, world)?;
    let mut out = vec![];
    for enabled in [true, false] {
        let path = if enabled {
            dir.clone()
        } else {
            files::resolve(root, &format!("{world}/datapacks/{DISABLED}"))?
        };
        if !exists(&path)? {
            continue;
        }
        for e in fs::read_dir(path).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = pack_path(root, world, &name, enabled)?;
            let md = fs::metadata(&p).map_err(|e| e.to_string())?;
            if md.is_file() && !name.to_ascii_lowercase().ends_with(".zip") {
                continue;
            }
            tree(&p)?;
            out.push(DatapackInfo {
                name,
                enabled,
                kind: if md.is_dir() { "dir" } else { "zip" }.into(),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(b.enabled.cmp(&a.enabled)));
    Ok(out)
}
fn unique(root: &Path, world: &str, base: &str) -> Result<PathBuf, String> {
    files::validate_name(base)?;
    let stem = Path::new(base)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack filename")?;
    let ext = Path::new(base)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}"))
        .unwrap_or_default();
    for i in 0..100_000 {
        let name = if i == 0 {
            base.into()
        } else {
            format!("{stem} ({i}){ext}")
        };
        let p = pack_path(root, world, &name, true)?;
        if !exists(&p)? {
            return Ok(p);
        }
    }
    Err("Too many datapack collisions".into())
}
pub fn validate_pack_archive(path: &Path) -> Result<(), String> {
    validate_pack_archive_while(path, || false)
}
fn validate_pack_archive_while(path: &Path, cancelled: impl Fn() -> bool) -> Result<(), String> {
    check_cancelled(&cancelled)?;
    if fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_PACK_BYTES {
        return Err("Datapack exceeds 128 MiB download limit".into());
    }
    let mut archive = files::safe_archive(
        File::open(path).map_err(|e| e.to_string())?,
        10_000,
        16 * 1024 * 1024,
    )?;
    let members = archive_members(&mut archive, files::MAX_EXTRACT_BYTES)?;
    if !members.iter().any(|(n, d, _)| n == "pack.mcmeta" && !*d) {
        return Err("Datapack ZIP must contain pack.mcmeta at its root".into());
    }
    let mut total = 0u64;
    let mut buffer = [0; 64 * 1024];
    for (i, (_, dir, size)) in members.iter().enumerate() {
        if *dir {
            continue;
        }
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let mut actual = 0u64;
        loop {
            check_cancelled(&cancelled)?;
            let n = entry.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            actual += n as u64;
            total += n as u64;
            if actual > *size || total > files::MAX_EXTRACT_BYTES {
                return Err("Datapack exceeds extraction limit".into());
            }
        }
        if actual != *size {
            return Err("Truncated datapack ZIP".into());
        }
    }
    Ok(())
}
pub fn install_datapack(root: &Path, world: &str, source: &str) -> Result<String, String> {
    let src = Path::new(source);
    let md = fs::symlink_metadata(src).map_err(|e| e.to_string())?;
    if md.file_type().is_symlink() {
        return Err("Datapack sources cannot be symlinks".into());
    }
    // Explicit picker sources are allowed outside server root, but every ancestor
    // and descendant must be real; directory sources cannot contain the target.
    for p in src.ancestors() {
        if !p.as_os_str().is_empty()
            && fs::symlink_metadata(p)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
        {
            return Err("Datapack source ancestors cannot be symlinks".into());
        }
    }
    let canonical = src.canonicalize().map_err(|e| e.to_string())?;
    let dir = packs(root, world)?;
    if dir.starts_with(&canonical) {
        return Err("Datapack source contains destination".into());
    }
    let name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack name")?;
    let members = tree(src)?;
    for member in &members {
        if member != src {
            for part in member
                .strip_prefix(src)
                .map_err(|e| e.to_string())?
                .components()
            {
                files::validate_name(
                    part.as_os_str()
                        .to_str()
                        .ok_or("Invalid datapack filename")?,
                )?;
            }
        }
    }
    if md.is_file() {
        if !name.to_ascii_lowercase().ends_with(".zip") {
            return Err("Choose a datapack ZIP or folder".into());
        }
        validate_pack_archive(src)?;
    } else if !src.join("pack.mcmeta").is_file() {
        return Err("Datapack folder must contain pack.mcmeta".into());
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stage = tempfile::tempdir_in(&dir).map_err(|e| e.to_string())?;
    let staged = stage.path().join("pack");
    if md.is_dir() {
        fs::create_dir(&staged).map_err(|e| e.to_string())?;
        for p in members {
            if p == src {
                continue;
            }
            let dest = staged.join(p.strip_prefix(src).map_err(|e| e.to_string())?);
            if p.is_dir() {
                fs::create_dir_all(dest).map_err(|e| e.to_string())?;
            } else {
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                fs::copy(p, dest).map_err(|e| e.to_string())?;
            }
        }
    } else {
        fs::copy(src, &staged).map_err(|e| e.to_string())?;
    }
    let dest = unique(root, world, name)?;
    if exists(&dest)? {
        return Err("Datapack destination already exists".into());
    }
    fs::rename(staged, &dest).map_err(|e| e.to_string())?;
    Ok(dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack name")?
        .into())
}
pub fn toggle_datapack(root: &Path, world: &str, name: &str, enabled: bool) -> Result<(), String> {
    let src = pack_path(root, world, name, !enabled)?;
    let dest = pack_path(root, world, name, enabled)?;
    tree(&src)?;
    if exists(&dest)? {
        return Err("A datapack with that name already exists in the destination".into());
    }
    fs::create_dir_all(dest.parent().ok_or("Missing datapack parent")?)
        .map_err(|e| e.to_string())?;
    fs::rename(src, dest).map_err(|e| e.to_string())
}
pub fn delete_datapack_variant(
    root: &Path,
    world: &str,
    name: &str,
    enabled: bool,
) -> Result<(), String> {
    let p = pack_path(root, world, name, enabled)?;
    tree(&p)?;
    if p.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
    .map_err(|e| e.to_string())
}
pub fn delete_datapack(root: &Path, world: &str, name: &str) -> Result<(), String> {
    let enabled = exists(&pack_path(root, world, name, true)?)?;
    if enabled && exists(&pack_path(root, world, name, false)?)? {
        return Err("Choose enabled or disabled datapack explicitly".into());
    }
    delete_datapack_variant(root, world, name, enabled)
}
pub fn http_url(value: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(value).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Use an HTTP(S) URL without credentials".into());
    }
    Ok(url)
}
pub fn download_name(url: &str) -> Result<String, String> {
    let u = http_url(url)?;
    let name = u
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|s| !s.is_empty())
        .unwrap_or("datapack.zip");
    files::validate_name(name)?;
    if !name.to_ascii_lowercase().ends_with(".zip") {
        return Err("Datapack URL must name a .zip file".into());
    }
    Ok(name.into())
}
/// Streaming, bounded even without Content-Length. Tempfile owns partial bodies
/// and is deleted on timeout/error/cancellation, never truncating an existing pack.
pub async fn fetch_temp(url: &str, limit: u64) -> Result<tempfile::NamedTempFile, String> {
    http_url(url)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5
                || !matches!(attempt.url().scheme(), "http" | "https")
                || !attempt.url().username().is_empty()
                || attempt.url().password().is_some()
            {
                attempt.error("Unsafe redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    if response.content_length().is_some_and(|n| n > limit) {
        return Err("Download exceeds size limit".into());
    }
    let mut temp = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut count = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        count = count
            .checked_add(chunk.len() as u64)
            .ok_or("Download size overflow")?;
        if count > limit {
            return Err("Download exceeds size limit".into());
        }
        temp.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    temp.as_file_mut().flush().map_err(|e| e.to_string())?;
    Ok(temp)
}
use std::time::Duration;
pub fn install_download(
    root: &Path,
    world: &str,
    temp: &Path,
    name: &str,
) -> Result<String, String> {
    install_download_checked(root, world, temp, name, || false)
}
pub fn install_download_checked(
    root: &Path,
    world: &str,
    temp: &Path,
    name: &str,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    check_cancelled(&cancelled)?;
    let dir = download_dir(root, world, temp, name, || false)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    copy_download(
        &mut File::open(temp).map_err(|e| e.to_string())?,
        &mut staged,
    )?;
    let dest = unique(root, world, name)?;
    publish_download(staged, dest, cancelled)
}

pub(crate) fn install_catalog_download(
    root: &Path,
    world: &str,
    temp: &Path,
    name: &str,
    cancelled: impl Fn() -> bool,
    admit: impl FnOnce() -> Result<(), String>,
    #[cfg(test)] after_directory_write: impl FnOnce(),
) -> Result<String, String> {
    check_cancelled(&cancelled)?;
    let dir = download_dir(root, world, temp, name, cancelled)?;
    let dest = unique(root, world, name)?;
    let dest_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack filename")?;
    let mut source = File::open(temp).map_err(|e| e.to_string())?;
    // First target-world write. Admission and the reservation outlive Hide;
    // do not consult cancellation again, including during final publication.
    admit()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(test)]
    after_directory_write();
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    copy_download(&mut source, &mut staged)?;
    // Repeat the confined path check after the copy, as the ordinary URL path
    // does. Keep the preflight filename; a new conflict must not clobber it.
    let dest = pack_path(root, world, dest_name, true)?;
    publish_download(staged, dest, || false)
}

fn download_dir(
    root: &Path,
    world: &str,
    temp: &Path,
    name: &str,
    cancelled: impl Fn() -> bool,
) -> Result<PathBuf, String> {
    files::validate_name(name)?;
    if !name.to_ascii_lowercase().ends_with(".zip") {
        return Err("Datapack filename must end in .zip".into());
    }
    validate_pack_archive_while(temp, cancelled)?;
    packs(root, world)
}
fn copy_download(source: &mut File, staged: &mut tempfile::NamedTempFile) -> Result<(), String> {
    std::io::copy(source, staged.as_file_mut())
        .map(|_| ())
        .map_err(|e| e.to_string())
}
fn check_cancelled(cancelled: impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("Operation cancelled".into());
    }
    Ok(())
}
fn publish_download(
    staged: tempfile::NamedTempFile,
    dest: PathBuf,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack filename")?
        .to_string();
    check_cancelled(cancelled)?;
    staged.persist_noclobber(dest).map_err(|e| e.to_string())?;
    Ok(name)
}
pub async fn download_datapack(root: &Path, world: &str, url: &str) -> Result<String, String> {
    let name = download_name(url)?;
    let temp = fetch_temp(url, MAX_PACK_BYTES).await?;
    install_download(root, world, temp.path(), &name)
}
pub async fn install_modrinth_datapack(
    root: &Path,
    world: &str,
    id: &str,
    mc: Option<&str>,
) -> Result<String, String> {
    let versions =
        crate::services::api::modrinth::project_versions(id, mc, Some("datapack")).await?;
    let file = CatalogFile::from(compatible_file(versions, mc)?);
    let temp = super::super::mods::media::fetch(&file.url, MAX_PACK_BYTES).await?;
    verify_catalog_file(temp.path(), &file, || false)?;
    install_download(root, world, temp.path(), &file.name)
}

pub(crate) struct CatalogFile {
    pub url: String,
    pub name: String,
    pub size: Option<u64>,
    pub hashes: Vec<(String, String)>,
}

impl From<crate::services::api::modrinth::VersionFile> for CatalogFile {
    fn from(f: crate::services::api::modrinth::VersionFile) -> Self {
        Self {
            url: f.url,
            name: f.filename,
            size: u64::try_from(f.size).ok().filter(|&n| n != 0),
            hashes: f.hashes.into_iter().collect(),
        }
    }
}

pub(crate) fn verify_catalog_file(
    path: &Path,
    file: &CatalogFile,
    cancelled: impl Fn() -> bool,
) -> Result<(), String> {
    use sha2::{Digest, Sha512};
    let mut input = File::open(path).map_err(|e| e.to_string())?;
    let bytes = input.metadata().map_err(|e| e.to_string())?.len();
    if bytes > MAX_PACK_BYTES || file.size.is_some_and(|size| size != bytes) {
        return Err("Catalog datapack size does not match".into());
    }
    if file.hashes.is_empty() {
        return Ok(());
    }
    let sha1 = file.hashes.iter().any(|(alg, _)| alg == "sha1");
    let sha512 = file.hashes.iter().any(|(alg, _)| alg == "sha512");
    // CurseForge currently supplies SHA1 and/or MD5. MD5 alone is not
    // supported by the pinned digest dependencies: fail closed, use local ZIP.
    if !sha1 && !sha512 {
        return Err(
            "Datapack digest is unsupported. Use Install ZIP with a compatible file.".into(),
        );
    }
    let (mut one, mut strong) = (sha1::Sha1::new(), Sha512::new());
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancelled() {
            return Err("Operation cancelled".into());
        }
        let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if sha1 {
            one.update(&buffer[..n]);
        }
        if sha512 {
            strong.update(&buffer[..n]);
        }
    }
    let one = format!("{:x}", one.finalize());
    let strong = format!("{:x}", strong.finalize());
    if file
        .hashes
        .iter()
        .any(|(alg, expected)| match alg.as_str() {
            "sha1" => !one.eq_ignore_ascii_case(expected),
            "sha512" => !strong.eq_ignore_ascii_case(expected),
            "md5" => false, // when SHA1/SHA512 is verified, the weaker digest is redundant
            _ => true,
        })
    {
        return Err("Catalog datapack digest does not match".into());
    }
    Ok(())
}
pub fn compatible_file(
    mut versions: Vec<crate::services::api::modrinth::ModrinthVersion>,
    mc: Option<&str>,
) -> Result<crate::services::api::modrinth::VersionFile, String> {
    versions.retain(|v| {
        v.loaders.iter().any(|l| l == "datapack")
            && mc.is_none_or(|g| v.game_versions.iter().any(|s| s == g))
    });
    versions.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    let v = versions.first().ok_or("No compatible datapack version")?;
    let mut zip_files = v
        .files
        .iter()
        .filter(|f| f.filename.to_ascii_lowercase().ends_with(".zip"));
    let f = zip_files
        .clone()
        .find(|f| f.primary)
        .or_else(|| zip_files.next())
        .ok_or("No compatible datapack ZIP in this version")?
        .clone();
    files::validate_name(&f.filename)?;
    http_url(&f.url)?;
    Ok(f)
}

#[cfg(test)]
mod digest_tests {
    use super::*;
    use sha2::{Digest, Sha512};

    #[test]
    fn catalog_download_checks_provided_size_and_digest_without_bypassing_zip_validation() {
        let bytes = b"fixture bytes are not a ZIP";
        let mut temp = tempfile::NamedTempFile::new().unwrap();
        temp.write_all(bytes).unwrap();
        let mut file = CatalogFile {
            name: "fixture.zip".into(),
            url: "https://fixture.invalid/fixture.zip".into(),
            size: Some(bytes.len() as u64),
            hashes: vec![
                ("sha512".into(), format!("{:x}", Sha512::digest(bytes))),
                ("sha1".into(), format!("{:x}", sha1::Sha1::digest(bytes))),
            ],
        };
        assert!(verify_catalog_file(temp.path(), &file, || false).is_ok());
        assert!(verify_catalog_file(temp.path(), &file, || true).is_err());
        assert!(validate_pack_archive(temp.path()).is_err());
        file.hashes[1].1 = "0".repeat(40);
        assert!(verify_catalog_file(temp.path(), &file, || false)
            .unwrap_err()
            .contains("digest does not match"));
        file.hashes.clear();
        file.size = Some(1);
        assert!(verify_catalog_file(temp.path(), &file, || false)
            .unwrap_err()
            .contains("size does not match"));
        file.size = None;
        file.hashes = vec![("md5".into(), "0".repeat(32))];
        assert!(verify_catalog_file(temp.path(), &file, || false)
            .unwrap_err()
            .contains("unsupported"));
    }
}
