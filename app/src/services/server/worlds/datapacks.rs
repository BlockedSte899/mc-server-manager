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
    if cancelled() {
        return Err("Operation cancelled".into());
    }
    files::validate_name(name)?;
    if !name.to_ascii_lowercase().ends_with(".zip") {
        return Err("Datapack filename must end in .zip".into());
    }
    validate_pack_archive(temp)?;
    let dir = packs(root, world)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    std::io::copy(
        &mut File::open(temp).map_err(|e| e.to_string())?,
        staged.as_file_mut(),
    )
    .map_err(|e| e.to_string())?;
    let dest = unique(root, world, name)?;
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid datapack filename")?
        .to_string();
    if cancelled() {
        return Err("Operation cancelled".into());
    }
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
    let file = compatible_file(versions, mc)?;
    let temp = fetch_temp(&file.url, MAX_PACK_BYTES).await?;
    install_download(root, world, temp.path(), &file.filename)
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
    let f = v
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| v.files.first())
        .ok_or("No downloadable file")?
        .clone();
    files::validate_name(&f.filename)?;
    http_url(&f.url)?;
    Ok(f)
}
