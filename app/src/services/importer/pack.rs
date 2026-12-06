//! Content-based, offline pack inspection. Every decoder uses the shared ZIP64
//! preflight; the immutable bounded snapshot is also used for installation.
use crate::services::{
    catalog::Job,
    events::SharedSink,
    provision::{self, check_cancel},
    server::files,
    settings::Settings,
    utils::download,
};
use serde::{Deserialize, Serialize};
use sha1::Digest;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};
pub const MAX_ARCHIVE: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024;
const MAX_JSON: u64 = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 20000;

pub fn relative(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.len() > 1024
        || path.contains(['\\', ':', '\0'])
        || path.starts_with('/')
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err("Unsafe archive path".into());
    }
    Ok(())
}
pub fn https(raw: &str) -> Result<(), String> {
    if raw.len() > 8192 {
        return Err("Invalid download URL".into());
    }
    let u = reqwest::Url::parse(raw).map_err(|_| "Invalid download URL")?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("Downloads require HTTPS without credentials".into());
    }
    Ok(())
}
fn allowed(path: &str) -> Result<(), String> {
    relative(path)?;
    let first = path
        .split('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let lower = path.to_ascii_lowercase();
    if first == "server.json"
        || first == "eula.txt"
        || first == "libraries"
        || first.starts_with('.')
        || first == "velocity.toml"
        || first == "forwarding.secret"
        || first == "user_jvm_args.txt"
        || first == "fabric-server-launcher.properties"
        || first == "quilt-server-launcher.properties"
        || (!path.contains('/')
            && (lower.ends_with(".jar")
                || lower.ends_with(".sh")
                || lower.ends_with(".bat")
                || lower.ends_with(".cmd")
                || lower.ends_with(".exe")
                || lower.ends_with("args.txt")))
    {
        return Err("Pack cannot replace manager metadata or server runtime".into());
    }
    Ok(())
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Integrity {
    #[serde(default)]
    pub hashes: HashMap<String, String>,
    #[serde(default, rename = "fileSize")]
    pub size: Option<u64>,
}
impl Integrity {
    fn validate(&self, required: bool) -> Result<(), String> {
        if required && !self.hashes.contains_key("sha1") && !self.hashes.contains_key("sha512") {
            return Err("Required pack file has no SHA1/SHA512 checksum".into());
        }
        for (key, n) in [("sha1", 40), ("sha512", 128)] {
            if self
                .hashes
                .get(key)
                .is_some_and(|v| v.len() != n || !v.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                return Err("Invalid pack checksum".into());
            }
        }
        if self.size.is_some_and(|s| s > MAX_FILE) {
            return Err("Pack file exceeds 1 GiB limit".into());
        }
        Ok(())
    }
    /// Independent declarations constrain the same final bytes. Neither source
    /// may replace a stronger checksum or a declared size with weaker metadata.
    fn merged(&self, other: &Self) -> Result<Self, String> {
        self.validate(false)?;
        other.validate(false)?;
        if self.size.zip(other.size).is_some_and(|(a, b)| a != b) {
            return Err("Conflicting pack file size declarations".into());
        }
        let mut result = self.clone();
        result.size = result.size.or(other.size);
        for (algorithm, hash) in &other.hashes {
            if result
                .hashes
                .get(algorithm)
                .is_some_and(|old| !old.eq_ignore_ascii_case(hash))
            {
                return Err("Conflicting pack checksum declarations".into());
            }
            result
                .hashes
                .entry(algorithm.clone())
                .or_insert_with(|| hash.clone());
        }
        Ok(result)
    }
}
pub struct Hashes {
    sha1: sha1::Sha1,
    sha512: sha2::Sha512,
    pub size: u64,
}
impl Default for Hashes {
    fn default() -> Self {
        Self {
            sha1: sha1::Sha1::new(),
            sha512: sha2::Sha512::new(),
            size: 0,
        }
    }
}
impl Hashes {
    pub fn update(&mut self, bytes: &[u8]) {
        self.sha1.update(bytes);
        self.sha512.update(bytes);
        self.size += bytes.len() as u64;
    }
    pub fn finish(self) -> Integrity {
        Integrity {
            hashes: HashMap::from([
                ("sha1".into(), format!("{:x}", self.sha1.finalize())),
                ("sha512".into(), format!("{:x}", self.sha512.finalize())),
            ]),
            size: Some(self.size),
        }
    }
}
fn verify(actual: &Integrity, expected: &Integrity) -> Result<(), String> {
    if expected.size.is_some() && actual.size != expected.size {
        return Err("Pack file size mismatch".into());
    }
    for key in ["sha1", "sha512"] {
        if let Some(hash) = expected.hashes.get(key) {
            if !actual
                .hashes
                .get(key)
                .is_some_and(|a| a.eq_ignore_ascii_case(hash))
            {
                return Err("Pack file checksum mismatch".into());
            }
        }
    }
    Ok(())
}
pub fn stream(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &AtomicBool,
) -> Result<Integrity, String> {
    stream_limited(reader, writer, cancel, MAX_FILE)
}
fn stream_limited(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &AtomicBool,
    limit: u64,
) -> Result<Integrity, String> {
    let mut hash = Hashes::default();
    let mut buf = [0; 65536];
    loop {
        check_cancel(cancel)?;
        let n = reader
            .read(&mut buf)
            .map_err(|_| "Invalid or truncated pack file")?;
        if n == 0 {
            break;
        }
        if hash.size + n as u64 > limit {
            return Err("Pack entry exceeds expanded byte budget".into());
        }
        writer.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
    }
    Ok(hash.finish())
}
#[derive(Clone, Debug)]
pub struct Inspection {
    pub pack_type: String,
    pub name: String,
    pub core: String,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub files: usize,
    pub warnings: Vec<String>,
}
#[derive(Clone)]
struct Plan {
    target: String,
    entry: Option<String>,
    urls: Vec<String>,
    integrity: Integrity,
    optional: bool,
    priority: u8,
}
#[derive(Clone, Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project: i64,
    #[serde(rename = "fileID")]
    file: i64,
    #[serde(default = "yes")]
    required: bool,
}
fn yes() -> bool {
    true
}
pub struct PreparedPack {
    pub inspection: Inspection,
    snapshot: tempfile::NamedTempFile,
    plans: Vec<Plan>,
    cf: Vec<CfFile>,
}
#[derive(Deserialize)]
struct MrIndex {
    #[serde(rename = "formatVersion")]
    format: i64,
    #[serde(default)]
    game: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    dependencies: HashMap<String, String>,
    #[serde(default)]
    files: Vec<MrFile>,
    #[serde(default)]
    overrides: Option<HashMap<String, String>>,
    #[serde(default)]
    mcsm: Option<Extension>,
    #[serde(default)]
    mcsm_full_server_backup: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct Extension {
    core: String,
    #[serde(default)]
    artifacts: Vec<ExtendedFile>,
}
#[derive(Deserialize)]
struct ExtendedFile {
    path: String,
    #[serde(flatten)]
    integrity: Integrity,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
}
#[derive(Deserialize)]
struct MrFile {
    path: String,
    #[serde(flatten)]
    integrity: Integrity,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
}
#[derive(Deserialize)]
struct CfManifest {
    minecraft: CfMinecraft,
    #[serde(default, rename = "modLoaders")]
    legacy: Vec<String>,
    #[serde(default)]
    files: Vec<CfFile>,
    #[serde(default)]
    overrides: Option<String>,
    #[serde(default)]
    name: Option<String>,
}
#[derive(Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(default, rename = "modLoaders")]
    loaders: Vec<CfLoader>,
}
#[derive(Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}
fn loader(raw: &str, mc: &str) -> Result<(String, String), String> {
    let (kind, version) = raw.split_once('-').ok_or("Invalid pack loader")?;
    if !matches!(kind, "forge" | "neoforge" | "fabric" | "quilt") {
        return Err("Unsupported pack loader".into());
    }
    let version = if kind == "forge" {
        version.strip_prefix(&format!("{mc}-")).unwrap_or(version)
    } else {
        version
    };
    if !provision::token(version) {
        return Err("Unsupported loader version constraint; choose an exact version".into());
    }
    Ok((kind.into(), version.into()))
}
fn warning(list: &mut Vec<String>, text: &str) {
    if list.len() < 64 {
        list.push(text.chars().take(300).collect());
    }
}
fn insert(plans: &mut BTreeMap<String, Plan>, plan: Plan) -> Result<(), String> {
    allowed(&plan.target)?;
    let key = plan.target.to_lowercase();
    if let Some(old) = plans.get(&key) {
        if plan.priority > old.priority && plan.target == old.target {
            plans.insert(key, plan);
            return Ok(());
        }
        return Err("Pack has duplicate or case-colliding targets".into());
    }
    // Bound generated targets, not only ZIP/index records. Nested legacy
    // override prefixes can project one member to many distinct destinations.
    check_plan_count(plans.len(), 1)?;
    for (at, _) in key.match_indices('/') {
        if plans.contains_key(&key[..at]) {
            return Err("Pack has file/directory path collisions".into());
        }
    }
    let prefix = format!("{key}/");
    if plans
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(path, _)| path.starts_with(&prefix))
    {
        return Err("Pack has file/directory path collisions".into());
    }
    plans.insert(key, plan);
    Ok(())
}
fn check_plan_count(existing: usize, additional: usize) -> Result<(), String> {
    if existing
        .checked_add(additional)
        .is_none_or(|n| n > MAX_ENTRIES)
    {
        return Err("Too many planned pack targets (limit 20000)".into());
    }
    Ok(())
}
fn final_target(path: &str) -> Result<String, String> {
    allowed(path)?;
    let target = path.strip_prefix("minecraft/").unwrap_or(path);
    allowed(target)?;
    Ok(target.to_string())
}
fn copy_bounded(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &AtomicBool,
    limit: u64,
) -> Result<u64, String> {
    let mut count = 0u64;
    let mut buffer = [0; 65536];
    loop {
        check_cancel(cancel)?;
        let n = reader
            .read(&mut buffer)
            .map_err(|_| "Cannot read pack snapshot or manifest")?;
        check_cancel(cancel)?;
        if n == 0 {
            return Ok(count);
        }
        count = count
            .checked_add(n as u64)
            .ok_or("Pack byte count overflow")?;
        if count > limit {
            return Err("Pack exceeds read byte budget".into());
        }
        writer.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
}
pub fn prepare(path: &Path, settings: &Settings) -> Result<PreparedPack, String> {
    prepare_cancellable(path, settings, &AtomicBool::new(false))
}
/// Same offline inspector, with cooperative cancellation during snapshot copy,
/// CRC reads and target planning. Production UI/import jobs pass their token.
pub fn prepare_cancellable(
    path: &Path,
    _settings: &Settings,
    cancel: &AtomicBool,
) -> Result<PreparedPack, String> {
    check_cancel(cancel)?;
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "Pack file not found")?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_ARCHIVE {
        return Err("Pack must be a regular file, at most 4 GiB".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() > 1 {
            return Err("Hard-linked pack files are not supported".into());
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut source = options.open(path).map_err(|_| "Cannot read pack file")?;
    let opened = source
        .metadata()
        .map_err(|_| "Cannot inspect open pack file")?;
    if !opened.is_file() || opened.len() != metadata.len() {
        return Err("Pack changed before inspection".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.ino() != metadata.ino() || opened.dev() != metadata.dev() {
            return Err("Pack changed before inspection".into());
        }
    }
    let mut magic = [0; 4];
    source
        .read_exact(&mut magic)
        .map_err(|_| "Invalid ZIP header")?;
    if magic != *b"PK\x03\x04" {
        return Err(
            "Pack must be an ordinary ZIP archive, not a self-extracting executable".into(),
        );
    }
    // Reject hostile ZIP64 metadata before copying even a sparse multi-GiB
    // input. The snapshot is checked again to close source-mutation races.
    files::distinct_archive(
        source.try_clone().map_err(|e| e.to_string())?,
        MAX_ENTRIES,
        16 * 1024 * 1024,
    )
    .map_err(|_| "Invalid ZIP or archive metadata exceeds limits")?;
    check_cancel(cancel)?;
    source.rewind().map_err(|e| e.to_string())?;
    let mut snapshot = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let count = copy_bounded(&mut source, snapshot.as_file_mut(), cancel, MAX_ARCHIVE)?;
    if count > MAX_ARCHIVE || count != metadata.len() {
        return Err("Pack changed or exceeds archive limit".into());
    }
    snapshot.as_file_mut().rewind().map_err(|e| e.to_string())?;
    let mut zip = files::distinct_archive(
        snapshot.reopen().map_err(|e| e.to_string())?,
        MAX_ENTRIES,
        16 * 1024 * 1024,
    )
    .map_err(|_| "Invalid ZIP or archive metadata exceeds limits")?;
    check_cancel(cancel)?;
    let mut names = HashSet::new();
    let mut file_names = BTreeSet::new();
    let mut all = BTreeMap::new();
    let mut json = HashMap::new();
    let mut total = 0u64;
    let mut actual_hashes = HashMap::new();
    // Fully read entries even on Inspect: CRC/truncation and expanded budgets
    // fail offline before any server folder or network request is created.
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let mut e = zip.by_index(i).map_err(|_| "Invalid ZIP entry")?;
        let name = e.name().to_string();
        let rel = name.strip_suffix('/').unwrap_or(&name);
        if rel.split('/').next() == Some("mcsm-server-v1") {
            return Err("Full server backups must be restored from Backups → Server".into());
        }
        relative(rel)?;
        if !names.insert(rel.to_lowercase()) {
            return Err("Duplicate or case-colliding ZIP entry".into());
        }
        let mode = e.unix_mode().unwrap_or(0) & 0o170000;
        if (e.is_dir() && mode != 0 && mode != 0o040000)
            || (!e.is_dir() && mode != 0 && mode != 0o100000)
        {
            return Err("ZIP links and special files are forbidden".into());
        }
        if !matches!(
            e.compression(),
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        ) {
            return Err("Unsupported ZIP compression".into());
        }
        if e.size() > MAX_FILE {
            return Err("ZIP entry exceeds 1 GiB limit".into());
        }
        if e.is_dir() {
            all.insert(rel.to_lowercase(), true);
            continue;
        }
        all.insert(rel.to_lowercase(), false);
        let mut data = Vec::new();
        let hash = if name == "modrinth.index.json" || name == "manifest.json" {
            if e.size() > MAX_JSON {
                return Err("Pack manifest exceeds 2 MiB limit".into());
            }
            copy_bounded(&mut e, &mut data, cancel, MAX_JSON)?;
            if data.len() as u64 > MAX_JSON {
                return Err("Pack manifest exceeds 2 MiB limit".into());
            }
            let mut h = Hashes::default();
            h.update(&data);
            json.insert(name.clone(), data);
            h.finish()
        } else {
            stream_limited(
                &mut e,
                &mut std::io::sink(),
                cancel,
                MAX_FILE.min(MAX_TOTAL - total),
            )?
        };
        total = total
            .checked_add(hash.size.unwrap_or(0))
            .ok_or("Archive size overflow")?;
        if total > MAX_TOTAL {
            return Err("Pack expanded size exceeds 8 GiB limit".into());
        }
        actual_hashes.insert(name.clone(), hash);
        file_names.insert(name);
    }
    for (path, is_dir) in &all {
        check_cancel(cancel)?;
        let prefix = format!("{path}/");
        if !is_dir
            && all
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(other, _)| other.starts_with(&prefix))
        {
            return Err("ZIP file/directory collision".into());
        }
    }
    let mut plans = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut cf = Vec::new();
    let (pack_type, pack_name, core, mc, loader_version) =
        if let Some(bytes) = json.get("modrinth.index.json") {
            if json.contains_key("manifest.json") {
                return Err("Ambiguous pack contains two manifests".into());
            }
            let index: MrIndex =
                serde_json::from_slice(bytes).map_err(|_| "Invalid Modrinth pack manifest")?;
            if index.mcsm_full_server_backup.is_some() {
                return Err("Full server backups must be restored from Backups → Server".into());
            }
            if index.format != 1 || index.game.as_deref().is_some_and(|v| v != "minecraft") {
                return Err("Unsupported Modrinth pack format/game".into());
            }
            let mc = index
                .dependencies
                .get("minecraft")
                .cloned()
                .ok_or("Pack does not declare Minecraft version")?;
            if !provision::token(&mc) {
                return Err("Minecraft dependency must be an exact version".into());
            }
            let known = [
                "minecraft",
                "forge",
                "neoforge",
                "fabric-loader",
                "quilt-loader",
            ];
            if index
                .dependencies
                .keys()
                .any(|k| !known.contains(&k.as_str()))
            {
                return Err("Unsupported required pack dependency".into());
            }
            let mut loaders = Vec::new();
            for (key, kind) in [
                ("forge", "forge"),
                ("neoforge", "neoforge"),
                ("fabric-loader", "fabric"),
                ("quilt-loader", "quilt"),
            ] {
                if let Some(v) = index.dependencies.get(key) {
                    loaders.push(loader(&format!("{kind}-{v}"), &mc)?);
                }
            }
            if loaders.len() > 1 {
                return Err("Ambiguous pack loader dependencies".into());
            }
            let (mut core, lv) = loaders
                .pop()
                .map(|(k, v)| (k, Some(v)))
                .unwrap_or_else(|| ("vanilla".into(), None));
            let mut extension_hashes = BTreeMap::new();
            if let Some(ext) = index.mcsm {
                if !provision::CORES.contains(&ext.core.as_str())
                    || ext.core == "velocity"
                    || (crate::services::catalog::needs_loader(&ext.core) && ext.core != core)
                    || (lv.is_some() && ext.core != core)
                {
                    return Err("Incompatible mcsm core extension".into());
                }
                core = ext.core;
                check_plan_count(0, ext.artifacts.len())?;
                for item in ext.artifacts {
                    check_cancel(cancel)?;
                    let target = final_target(&item.path)?;
                    item.integrity.validate(true)?;
                    let optional = match item
                        .env
                        .as_ref()
                        .and_then(|env| env.get("server"))
                        .map(String::as_str)
                        .unwrap_or("required")
                    {
                        "required" => false,
                        "optional" => true,
                        _ => return Err("Invalid mcsm artifact server environment".into()),
                    };
                    if extension_hashes
                        .insert(target.to_lowercase(), (target, item.integrity, optional))
                        .is_some()
                    {
                        return Err("Duplicate mcsm artifact".into());
                    }
                }
            }
            if index.files.len() > MAX_ENTRIES {
                return Err("Too many manifest files".into());
            }
            let mut skipped = 0;
            for f in index.files {
                check_cancel(cancel)?;
                allowed(&f.path)?;
                let env = f
                    .env
                    .as_ref()
                    .and_then(|e| e.get("server"))
                    .map(String::as_str)
                    .unwrap_or("required");
                if env == "unsupported" {
                    skipped += 1;
                    continue;
                }
                if !matches!(env, "required" | "optional") {
                    return Err("Invalid server environment".into());
                }
                f.integrity.validate(true)?;
                if f.downloads.len() > 16 {
                    return Err("Too many file download URLs".into());
                }
                for url in &f.downloads {
                    https(url)?;
                }
                let embedded = [f.path.clone(), format!("minecraft/{}", f.path)]
                    .into_iter()
                    .find(|p| file_names.contains(p));
                let target = final_target(&f.path)?;
                insert(
                    &mut plans,
                    Plan {
                        target,
                        entry: embedded,
                        urls: f.downloads,
                        integrity: f.integrity,
                        optional: env == "optional",
                        priority: 0,
                    },
                )?;
            }
            if skipped > 0 {
                warning(
                    &mut warnings,
                    &format!("Skipped {skipped} client-only files"),
                );
            }
            let mut overrides = vec![
                ("overrides".to_string(), String::new(), 1),
                ("server-overrides".to_string(), String::new(), 2),
            ];
            for (folder, dest) in index.overrides.unwrap_or_default() {
                check_cancel(cancel)?;
                relative(&folder)?;
                let dest = if matches!(dest.as_str(), "" | "." | "minecraft" | "instance") {
                    String::new()
                } else {
                    relative(&dest)?;
                    dest
                };
                if folder != "overrides" && folder != "server-overrides" {
                    overrides.push((folder, dest, 1));
                }
            }
            for (folder, dest, priority) in overrides {
                check_cancel(cancel)?;
                let prefix = format!("{folder}/");
                for name in file_names
                    .range(prefix.clone()..)
                    .take_while(|name| name.starts_with(&prefix))
                {
                    check_cancel(cancel)?;
                    let rel = &name[prefix.len()..];
                    let target = if dest.is_empty() {
                        rel.to_string()
                    } else {
                        format!("{dest}/{rel}")
                    };
                    insert(
                        &mut plans,
                        Plan {
                            target,
                            entry: Some(name.clone()),
                            urls: Vec::new(),
                            integrity: Integrity::default(),
                            optional: false,
                            priority,
                        },
                    )?;
                }
            }
            // The extension constrains every FINAL target, not only override
            // sources. This includes root/legacy embedded and remote index files.
            // Explicit source priority is resolved first; namespace integrity
            // cannot be removed by choosing a different source representation.
            for (key, (target, integrity, optional)) in extension_hashes {
                check_cancel(cancel)?;
                let plan = plans.get_mut(&key).ok_or("Missing mcsm artifact target")?;
                if plan.target != target {
                    return Err("Case-colliding mcsm artifact target".into());
                }
                plan.integrity = plan.integrity.merged(&integrity)?;
                plan.optional &= optional;
            }
            ("Modrinth".into(), index.name, core, mc, lv)
        } else if let Some(bytes) = json.get("manifest.json") {
            let manifest: CfManifest =
                serde_json::from_slice(bytes).map_err(|_| "Invalid CurseForge pack manifest")?;
            let mc = manifest.minecraft.version;
            if !provision::token(&mc) {
                return Err("Minecraft dependency must be an exact version".into());
            }
            let loaders = manifest.minecraft.loaders;
            let raw = if loaders.is_empty() {
                if manifest.legacy.len() > 1 {
                    return Err("Ambiguous legacy pack loaders".into());
                }
                manifest.legacy.into_iter().next()
            } else {
                let primary: Vec<_> = loaders.iter().filter(|l| l.primary).collect();
                if primary.len() > 1 || (primary.is_empty() && loaders.len() > 1) {
                    return Err("Ambiguous primary pack loader".into());
                }
                Some(primary.first().copied().unwrap_or(&loaders[0]).id.clone())
            };
            let (core, lv) = if let Some(raw) = raw {
                let (k, v) = loader(&raw, &mc)?;
                (k, Some(v))
            } else {
                ("vanilla".into(), None)
            };
            let folder = manifest.overrides.unwrap_or_else(|| "overrides".into());
            relative(&folder)?;
            let prefix = format!("{folder}/");
            for name in file_names
                .range(prefix.clone()..)
                .take_while(|name| name.starts_with(&prefix))
            {
                check_cancel(cancel)?;
                let target = &name[prefix.len()..];
                insert(
                    &mut plans,
                    Plan {
                        target: target.into(),
                        entry: Some(name.clone()),
                        urls: Vec::new(),
                        integrity: Integrity::default(),
                        optional: false,
                        priority: 1,
                    },
                )?;
            }
            cf = manifest.files;
            if cf.len() > MAX_ENTRIES || cf.iter().any(|f| f.project <= 0 || f.file <= 0) {
                return Err("Invalid CurseForge file IDs/count".into());
            }
            // Reserve remote-file slots before any authenticated metadata I/O;
            // each successful CF record must name one distinct final target.
            check_plan_count(plans.len(), cf.len())?;
            if !cf.is_empty() {
                warning(
                    &mut warnings,
                    "CurseForge files require an API key; restricted downloads are not bypassed",
                );
            }
            (
                "CurseForge".into(),
                manifest.name.unwrap_or_default(),
                core,
                mc,
                lv,
            )
        } else {
            return Err("Unrecognized pack: expected modrinth.index.json or manifest.json".into());
        };
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Server");
    let pack_name = if pack_name.trim().is_empty() {
        fallback.to_string()
    } else {
        pack_name
    };
    provision::name(&pack_name)?;
    for plan in plans.values() {
        check_cancel(cancel)?;
        if let Some(entry) = &plan.entry {
            if let Some(actual) = actual_hashes.get(entry) {
                if let Err(e) = verify(actual, &plan.integrity) {
                    if !plan.optional {
                        return Err(e);
                    }
                    warning(&mut warnings,"Optional embedded artifact has an invalid checksum/size and will be skipped");
                }
            }
        }
    }
    check_cancel(cancel)?;
    let inspection = Inspection {
        pack_type,
        name: pack_name,
        core,
        mc_version: mc,
        loader_version,
        files: plans.len() + cf.len(),
        warnings,
    };
    Ok(PreparedPack {
        inspection,
        snapshot,
        plans: plans.into_values().collect(),
        cf,
    })
}
pub struct CfArtifact {
    pub filename: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha1: Option<String>,
}
pub trait PackIo: Send + Sync {
    fn download(
        &self,
        url: String,
        dest: PathBuf,
        cancel: Arc<AtomicBool>,
        sink: SharedSink,
        key: String,
        limit: u64,
    ) -> Job<Result<(), String>>;
    fn curseforge_file(
        &self,
        key: String,
        project: i64,
        file: i64,
    ) -> Job<Result<CfArtifact, String>>;
}
pub struct NativePackIo;
impl PackIo for NativePackIo {
    fn download(
        &self,
        url: String,
        dest: PathBuf,
        cancel: Arc<AtomicBool>,
        sink: SharedSink,
        key: String,
        limit: u64,
    ) -> Job<Result<(), String>> {
        Box::pin(async move {
            https(&url)?;
            download::download_limited(
                &crate::services::api::client(),
                &url,
                &dest,
                Some(sink.as_ref()),
                &key,
                &cancel,
                limit,
            )
            .await
            .map(|_| ())
        })
    }
    fn curseforge_file(
        &self,
        key: String,
        project: i64,
        file: i64,
    ) -> Job<Result<CfArtifact, String>> {
        Box::pin(async move {
            if key.trim().is_empty() {
                return Err("A CurseForge API key is required. Add it in Settings.".into());
            }
            curseforge_metadata("https://api.curseforge.com", key, project, file, false).await
        })
    }
}
async fn curseforge_metadata(
    base: &str,
    key: String,
    project: i64,
    file: i64,
    allow_loopback: bool,
) -> Result<CfArtifact, String> {
    if allow_loopback {
        let url = reqwest::Url::parse(base).map_err(|_| "Invalid test API endpoint")?;
        if url.scheme() != "http"
            || !url
                .host_str()
                .and_then(|v| v.parse::<std::net::IpAddr>().ok())
                .is_some_and(|v| v.is_loopback())
        {
            return Err("Test API requires an explicit loopback endpoint".into());
        }
    } else {
        https(base)?;
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(45))
        .build()
        .map_err(|_| "Cannot initialize CurseForge client")?;
    let response = client
        .get(format!("{base}/v1/mods/{project}/files/{file}"))
        .header("x-api-key", key)
        .send()
        .await
        .map_err(|_| "CurseForge metadata request failed")?;
    if !response.status().is_success() {
        return Err(format!("CurseForge metadata HTTP {}", response.status()));
    }
    let value: serde_json::Value = crate::services::api::modrinth::bounded_json(response)
        .await
        .map_err(|_| "Invalid CurseForge metadata")?;
    parse_cf_artifact(&value, file)
}
fn parse_cf_artifact(value: &serde_json::Value, file: i64) -> Result<CfArtifact, String> {
    let data = &value["data"];
    if data["id"].as_i64() != Some(file) {
        return Err("CurseForge returned a different file ID".into());
    }
    let filename = data["fileName"]
        .as_str()
        .ok_or("Missing CurseForge filename")?
        .to_string();
    relative(&filename)?;
    if filename.contains('/') || !filename.to_lowercase().ends_with(".jar") {
        return Err("Invalid CurseForge artifact filename".into());
    }
    let url = data["downloadUrl"]
        .as_str()
        .ok_or("CurseForge download is restricted or unavailable")?
        .to_string();
    https(&url)?;
    let size = data["fileLength"]
        .as_u64()
        .or_else(|| data["length"].as_u64());
    let sha1 = data["hashes"]
        .as_array()
        .and_then(|h| h.iter().find(|h| h["algo"].as_i64() == Some(1)))
        .and_then(|h| h["value"].as_str())
        .map(str::to_string);
    let integrity = Integrity {
        hashes: sha1
            .clone()
            .map(|s| HashMap::from([("sha1".into(), s)]))
            .unwrap_or_default(),
        size,
    };
    integrity.validate(false)?;
    Ok(CfArtifact {
        filename,
        url,
        size,
        sha1,
    })
}
pub async fn materialize(
    pack: PreparedPack,
    dest: PathBuf,
    settings: Settings,
    io: Arc<dyn PackIo>,
    cancel: Arc<AtomicBool>,
    sink: SharedSink,
    job_id: String,
) -> Result<Vec<String>, String> {
    check_cancel(&cancel)?;
    let key = settings.curseforge_api_key.unwrap_or_default();
    if key.trim().is_empty() && pack.cf.iter().any(|f| f.required) {
        return Err("A CurseForge API key is required. Add it in Settings.".into());
    }
    let mut warnings = pack.inspection.warnings.clone();
    check_plan_count(pack.plans.len(), pack.cf.len())?;
    let mut plans = BTreeMap::new();
    for plan in pack.plans {
        check_cancel(&cancel)?;
        insert(&mut plans, plan)?;
    }
    for f in &pack.cf {
        check_cancel(&cancel)?;
        let artifact = if key.trim().is_empty() {
            Err("CurseForge API key missing".into())
        } else {
            io.curseforge_file(key.clone(), f.project, f.file).await
        };
        match artifact {
            Ok(a) => {
                relative(&a.filename)?;
                if a.filename.contains('/') {
                    return Err("Invalid CurseForge filename".into());
                }
                let target = format!("mods/{}", a.filename);
                allowed(&target)?;
                let integrity = Integrity {
                    hashes: a
                        .sha1
                        .map(|v| HashMap::from([("sha1".into(), v)]))
                        .unwrap_or_default(),
                    size: a.size,
                };
                integrity.validate(false)?;
                insert(
                    &mut plans,
                    Plan {
                        target,
                        entry: None,
                        urls: vec![a.url],
                        integrity,
                        optional: !f.required,
                        priority: 0,
                    },
                )?;
            }
            Err(_) if !f.required => warning(
                &mut warnings,
                "Skipped optional CurseForge file: unavailable/key missing",
            ),
            Err(e) => return Err(e),
        }
    }
    let snapshot = pack.snapshot;
    let mut total = 0u64;
    for (index, plan) in plans.into_values().enumerate() {
        check_cancel(&cancel)?;
        sink.stage(&job_id, "installing-pack-files");
        let target = dest.join(&plan.target);
        let remaining = MAX_FILE.min(MAX_TOTAL - total);
        let result = if let Some(entry) = plan.entry {
            let source = snapshot.reopen().map_err(|e| e.to_string())?;
            let c = cancel.clone();
            let t = target.clone();
            let expected = plan.integrity.clone();
            tokio::task::spawn_blocking(move || {
                let mut zip = files::distinct_archive(source, MAX_ENTRIES, 16 * 1024 * 1024)?;
                let mut reader = zip
                    .by_name(&entry)
                    .map_err(|_| "Missing embedded pack file")?;
                if let Some(p) = t.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&t)
                    .map_err(|e| e.to_string())?;
                let actual = stream_limited(&mut reader, &mut out, &c, remaining)?;
                verify(&actual, &expected)?;
                out.sync_all().map_err(|e| e.to_string())?;
                Ok::<_, String>(actual.size.unwrap_or(0))
            })
            .await
            .map_err(|_| "Pack extraction worker failed")?
        } else if let Some(url) = plan.urls.first() {
            let result = io
                .download(
                    url.clone(),
                    target.clone(),
                    cancel.clone(),
                    sink.clone(),
                    format!("job:{job_id}:pack:{index}"),
                    remaining,
                )
                .await;
            match result {
                Err(_) => Err("Pack artifact download failed".into()),
                Ok(()) => {
                    let t = target.clone();
                    let expected = plan.integrity.clone();
                    let c = cancel.clone();
                    tokio::task::spawn_blocking(move || {
                        let m = std::fs::symlink_metadata(&t).map_err(|e| e.to_string())?;
                        if !m.file_type().is_file() || m.len() == 0 || m.len() > MAX_FILE {
                            return Err("Invalid downloaded pack artifact".into());
                        }
                        let mut f = File::open(t).map_err(|e| e.to_string())?;
                        let actual = stream(&mut f, &mut std::io::sink(), &c)?;
                        verify(&actual, &expected)?;
                        Ok(actual.size.unwrap_or(0))
                    })
                    .await
                    .map_err(|_| "Checksum worker failed")?
                }
            }
        } else {
            Err("Required pack file has no embedded copy or download URL".into())
        };
        match result {
            Ok(size) => {
                total = total.checked_add(size).ok_or("Pack size overflow")?;
                if total > MAX_TOTAL {
                    return Err("Pack exceeds 8 GiB staged limit".into());
                }
            }
            Err(_) if plan.optional => {
                let _ = std::fs::remove_file(&target);
                warning(
                    &mut warnings,
                    "Skipped optional pack artifact: missing, corrupt or unavailable",
                );
            }
            Err(e) => return Err(e),
        }
    }
    check_cancel(&cancel)?;
    Ok(warnings)
}

#[cfg(test)]
mod tests;
