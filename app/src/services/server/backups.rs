//! Manager-private stopped-server snapshots. Only published, registered
//! bundles in the per-server store participate in history or maintenance.
//! Linux: no-follow handles and a same-filesystem atomic exchange; no fallback
//! that temporarily removes the live server.
use super::{files, manager, runtime, worlds};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::{CString, OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const INDEX: &str = "modrinth.index.json";
const PAYLOAD: &str = "mcsm-server-v1/";
const RECEIPT: &str = "receipt.json";
const POLICY: &str = "policy.json";
// The index is one additional entry. 0xffff in the legacy EOCD is a ZIP64
// sentinel to the shared reader, even if a writer emits that count literally.
const MAX_ZIP_ENTRIES: usize = u16::MAX as usize - 1;
const MAX_PAYLOAD_ENTRIES: usize = MAX_ZIP_ENTRIES - 1;
const FULL: &str = "Full server backup history is full; delete a backup before creating another";
const MAX_DEPTH: usize = 64;
const MAX_PATH: usize = 1000;
const MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_ARCHIVE: u64 = MAX_BYTES + 256 * 1024 * 1024;
const MAX_DIRECTORY: u64 = 64 * 1024 * 1024;
const MAX_JSON: u64 = 2 * 1024 * 1024;
const CHANGED: &str = "Backup or server folder changed; refresh and try again";
const UNSAFE: &str = "Backup contains an unsafe file or path";
const LIMIT: &str = "Full server backup exceeds size or inventory limits";
const INVALID: &str = "Invalid or damaged full server backup";
const ATOMIC: &str = "Atomic restore is unavailable on this filesystem; the server was not changed";
const IO: &str = "Could not read or write full server backup data";

type Result<T> = std::result::Result<T, String>;
type Rename = fn(&Dir, &OsStr, &Dir, &OsStr, libc::c_uint) -> io::Result<()>;
type OpenWork = fn(&Path) -> Result<Option<Dir>>;
fn io<T>(value: io::Result<T>) -> Result<T> {
    value.map_err(|_| IO.into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    id: (u64, u64),
    mode: u32,
    len: u64,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl From<Metadata> for Stamp {
    fn from(m: Metadata) -> Self {
        Self {
            id: (m.dev(), m.ino()),
            mode: m.mode(),
            len: m.len(),
            links: m.nlink(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}
fn stamp(file: &File) -> Result<Stamp> {
    Ok(io(file.metadata())?.into())
}
fn stat(path: &Path) -> Result<Stamp> {
    Ok(io(fs::symlink_metadata(path))?.into())
}
#[derive(Clone, Debug)]
struct Dir(Arc<File>, (u64, u64), u64);
pub(super) fn mount_id(file: &File) -> io::Result<u64> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    info.lines()
        .find_map(|line| {
            line.strip_prefix("mnt_id:")
                .and_then(|n| n.trim().parse().ok())
        })
        .ok_or_else(|| io::Error::other("Missing mount ID"))
}
impl Dir {
    fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let m = file.metadata()?;
        let mount = mount_id(&file)?;
        Ok(Self(Arc::new(file), (m.dev(), m.ino()), mount))
    }
    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }
    fn fresh(&self, path: &Path) -> Result<()> {
        let current = io(Self::open(path))?;
        (self.1 == current.1 && self.2 == current.2 && stat(path)?.id == self.1)
            .then_some(())
            .ok_or(CHANGED.into())
    }
    fn private(&self) -> Result<()> {
        let m = io(self.0.metadata())?;
        // SAFETY: geteuid has no preconditions.
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err("Full server backup storage must be private".into());
        }
        Ok(())
    }
}
fn private_dir(path: &Path) -> Result<Option<Dir>> {
    match Dir::open(path) {
        Ok(dir) => {
            dir.private()?;
            Ok(Some(dir))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(UNSAFE.into()),
    }
}
fn store_child(parent: &Dir, child: &Dir, live: &Dir, path: &Path) -> Result<()> {
    if child.2 != parent.2 || child.1 == parent.1 || child.1 == live.1 {
        return Err(UNSAFE.into());
    }
    child.fresh(path)?;
    child.private()
}
fn managed_dir(
    parent: &Dir,
    live: &Dir,
    name: &str,
    create: bool,
    marker: &str,
    open: &impl Fn(&Path) -> Result<Option<Dir>>,
    guard_parent: impl Fn() -> Result<()>,
) -> Result<Option<Dir>> {
    let path = parent.path().join(name);
    let check = |dir: &Dir| {
        guard_parent()?;
        store_child(parent, dir, live, &path)?;
        check_marker(dir, marker)
    };
    guard_parent()?;
    if let Some(dir) = open(&path)? {
        check(&dir)?;
        return Ok(Some(dir));
    }
    let mut created = None;
    if create {
        guard_parent()?;
        let mut temp = WorkDir::new(parent, ".new-job-backup-store-", open)?;
        let staging = temp.dir.clone();
        store_child(parent, &staging, live, &temp.location())?;
        guard_parent()?;
        let mut file = temp.file(manager::BACKUP_STORE_MARKER, 0o600)?;
        io(file.write_all(marker.as_bytes()))?;
        io(file.sync_all())?;
        io(staging.0.sync_all())?;
        guard_parent()?;
        temp.fresh()?;
        match rename(
            parent,
            &temp.name,
            parent,
            OsStr::new(name),
            libc::RENAME_NOREPLACE,
        ) {
            Ok(()) => {
                temp.disarm();
                staging.fresh(&path)?;
                created = Some(staging);
                io(parent.0.sync_all())?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(IO.into()),
        }
    }
    guard_parent()?;
    let Some(dir) = open(&path)? else {
        if created.is_some() {
            return Err(CHANGED.into());
        }
        return Ok(None);
    };
    if created.is_some_and(|staging| (staging.1, staging.2) != (dir.1, dir.2)) {
        return Err(CHANGED.into());
    }
    check(&dir)?;
    Ok(Some(dir))
}
fn check_marker(dir: &Dir, marker: &str) -> Result<()> {
    let leaf = dir.path().join(manager::BACKUP_STORE_MARKER);
    if small_on_mount(&leaf, dir.2).is_ok_and(|(raw, _)| raw == marker.as_bytes()) {
        Ok(())
    } else {
        Err("Full server backup storage is not a managed folder".into())
    }
}
fn regular(path: &Path) -> Result<(File, Stamp)> {
    let before = stat(path)?;
    if before.mode & libc::S_IFMT != libc::S_IFREG || before.links != 1 {
        return Err(UNSAFE.into());
    }
    let file = io(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path))?;
    if stamp(&file)? != before {
        return Err(CHANGED.into());
    }
    Ok((file, before))
}
fn small_on_mount(path: &Path, mount: u64) -> Result<(Vec<u8>, Stamp)> {
    let (file, before) = regular(path)?;
    if io(mount_id(&file))? != mount {
        return Err(UNSAFE.into());
    }
    let mut raw = Vec::new();
    io((&file).take(MAX_JSON + 1).read_to_end(&mut raw))?;
    if raw.len() as u64 > MAX_JSON {
        return Err(LIMIT.into());
    }
    if stamp(&file)? != before || stat(path)? != before {
        return Err(CHANGED.into());
    }
    Ok((raw, before))
}
fn server_meta(dir: &Dir, id: &str) -> Result<(manager::ServerMeta, Stamp)> {
    let (raw, state) = small_on_mount(&dir.path().join(manager::META_FILE), dir.2)?;
    Ok((parse_meta(&raw, id)?, state))
}
fn parse_meta(raw: &[u8], id: &str) -> Result<manager::ServerMeta> {
    let m: manager::ServerMeta =
        serde_json::from_slice(raw).map_err(|_| "Cannot read server metadata")?;
    if m.id != id || m.is_proxy() {
        return Err("Invalid full server backup target".into());
    }
    Ok(m)
}

#[derive(Clone, Debug)]
pub(crate) struct Target {
    configured: PathBuf,
    canonical: PathBuf,
    base: Dir,
    live: Dir,
    pub(crate) id: String,
    pub(crate) name: String,
    metadata: Stamp,
    history_limits: HistoryLimits,
}
impl Target {
    pub(crate) fn open(servers: &Path, id: &str) -> Result<Self> {
        runtime::valid_id(id)?;
        if id == manager::BACKUP_STORE || id.starts_with(".new-job-") {
            return Err(UNSAFE.into());
        }
        let canonical = io(servers.canonicalize())?;
        let base = io(Dir::open(&canonical))?;
        let live = io(Dir::open(&base.path().join(id)))?;
        if live.2 != base.2 || live.1 == base.1 {
            return Err(UNSAFE.into());
        }
        let (meta, metadata) = server_meta(&live, id)?;
        let result = Self {
            configured: servers.into(),
            canonical,
            base,
            live,
            id: id.into(),
            name: meta.name,
            metadata,
            history_limits: HistoryLimits {
                published: 10_000,
                physical: 20_016,
            },
        };
        result.fresh()?;
        Ok(result)
    }
    fn fresh(&self) -> Result<()> {
        self.base.fresh(&io(self.configured.canonicalize())?)?;
        self.live.fresh(&self.base.path().join(&self.id))?;
        if server_meta(&self.live, &self.id)?.1 != self.metadata {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    fn store(&self, create: bool) -> Result<Option<Store>> {
        self.store_with(create, private_dir)
    }
    fn store_with(
        &self,
        create: bool,
        open: impl Fn(&Path) -> Result<Option<Dir>>,
    ) -> Result<Option<Store>> {
        let Some(base) = managed_dir(
            &self.base,
            &self.live,
            manager::BACKUP_STORE,
            create,
            "MCSM full server backups v1",
            &open,
            || self.fresh(),
        )?
        else {
            return Ok(None);
        };
        let Some(dir) = managed_dir(&base, &self.live, &self.id, create, &self.id, &open, || {
            self.fresh()?;
            store_child(
                &self.base,
                &base,
                &self.live,
                &self.base.path().join(manager::BACKUP_STORE),
            )?;
            check_marker(&base, "MCSM full server backups v1")
        })?
        else {
            return Ok(None);
        };
        let store = Store { base, dir };
        store.fresh(self)?;
        Ok(Some(store))
    }
    fn store_path(&self) -> PathBuf {
        self.canonical.join(manager::BACKUP_STORE).join(&self.id)
    }
}
struct Store {
    base: Dir,
    dir: Dir,
}
impl Store {
    fn fresh(&self, t: &Target) -> Result<()> {
        t.fresh()?;
        self.fresh_dirs(t)
    }
    fn fresh_dirs(&self, t: &Target) -> Result<()> {
        t.base.fresh(&io(t.configured.canonicalize())?)?;
        store_child(
            &t.base,
            &self.base,
            &t.live,
            &t.base.path().join(manager::BACKUP_STORE),
        )?;
        store_child(
            &self.base,
            &self.dir,
            &t.live,
            &self.base.path().join(&t.id),
        )?;
        check_marker(&self.base, "MCSM full server backups v1")?;
        check_marker(&self.dir, &t.id)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub(crate) days: i64,
    pub(crate) keep: i64,
}
impl Policy {
    fn seconds(self) -> Result<(u64, u64)> {
        Ok((
            worlds::day_seconds(self.days)?,
            worlds::day_seconds(self.keep)?,
        ))
    }
}
pub(crate) fn tightens(old: i64, next: i64) -> bool {
    next > 0 && (old == 0 || next < old)
}
fn load_policy(store: &Store) -> Result<Policy> {
    let path = store.dir.path().join(POLICY);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Policy::default()),
        _ => {
            let policy: Policy = serde_json::from_slice(&small_on_mount(&path, store.dir.2)?.0)
                .map_err(|_| "Invalid full server backup schedule")?;
            policy.seconds()?;
            Ok(policy)
        }
    }
}
pub(crate) fn save_policy(
    t: &Target,
    expected: Policy,
    policy: Policy,
    admit: impl Fn() -> Result<()>,
) -> Result<()> {
    policy.seconds()?;
    admit()?;
    t.fresh()?;
    let store = t.store(true)?.ok_or(IO)?;
    if load_policy(&store)? != expected {
        return Err("Backup schedule changed; refresh and try again".into());
    }
    store.fresh(t)?;
    // Keep the policy's temporary file out of the bounded history inventory.
    let mut temp = WorkDir::new(&store.base, ".pending-policy-", &private_dir)?;
    let mut file = temp.file(POLICY, 0o600)?;
    io(file.write_all(&serde_json::to_vec(&policy).map_err(|_| IO)?))?;
    io(file.sync_all())?;
    let written = stamp(&file)?;
    admit()?;
    store.fresh(t)?;
    temp.fresh()?;
    if regular_on(&temp.dir, POLICY)?.1 != written {
        return Err(CHANGED.into());
    }
    io(rename(
        &temp.dir,
        OsStr::new(POLICY),
        &store.dir,
        OsStr::new(POLICY),
        0,
    ))?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Manual,
    Automatic,
    Recovery,
}
impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual copy",
            Self::Automatic => "Automatic copy",
            Self::Recovery => "Recovery copy",
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    server_id: String,
    snapshot_id: Uuid,
    created: chrono::DateTime<chrono::Utc>,
    kind: Kind,
}
impl Manifest {
    fn name(&self) -> String {
        format!(
            "{}-{}.mrpack",
            self.created.format("%Y%m%d-%H%M%S"),
            self.snapshot_id.simple()
        )
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    manifest: Manifest,
    bytes: u64,
    sha256: [u8; 32],
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    receipt: Receipt,
    bundle: (u64, u64),
    receipt_stamp: Stamp,
    archive: Stamp,
}
impl Entry {
    pub(crate) fn name(&self) -> String {
        self.receipt.manifest.name()
    }
    pub(crate) fn kind(&self) -> Kind {
        self.receipt.manifest.kind
    }
    fn created(&self) -> SystemTime {
        self.receipt.manifest.created.into()
    }
}
fn bundle_path(store: &Store, id: Uuid) -> PathBuf {
    store.dir.path().join(id.simple().to_string())
}
fn entry(t: &Target, store: &Store, id: Uuid) -> Result<Entry> {
    let dir = private_dir(&bundle_path(store, id))?.ok_or(CHANGED)?;
    if dir.2 != store.dir.2 {
        return Err(UNSAFE.into());
    }
    let (json, receipt_stamp) = small_on_mount(&dir.path().join(RECEIPT), dir.2)?;
    let receipt: Receipt = serde_json::from_slice(&json).map_err(|_| INVALID)?;
    if receipt.manifest.version != 1
        || receipt.manifest.snapshot_id != id
        || receipt.manifest.server_id != t.id
        || receipt.bytes > MAX_ARCHIVE
    {
        return Err(INVALID.into());
    }
    let name = receipt.manifest.name();
    // Do not treat arbitrary or partial contents as a registered bundle.
    let mut count = 0;
    for member in io(fs::read_dir(dir.path()))? {
        let member = io(member)?.file_name();
        if member != name.as_str() && member != RECEIPT {
            return Err(INVALID.into());
        }
        count += 1;
    }
    let (file, archive) = regular(&dir.path().join(name))?;
    if io(mount_id(&file))? != dir.2 {
        return Err(UNSAFE.into());
    }
    if count != 2 || receipt.bytes != archive.len {
        return Err(INVALID.into());
    }
    Ok(Entry {
        receipt,
        bundle: dir.1,
        receipt_stamp,
        archive,
    })
}
#[derive(Clone, Copy, Debug)]
struct HistoryLimits {
    published: usize,
    // Bound physical scanning too, including arbitrary files and preserved
    // restore stages. Two fixed names (marker and policy) have reserved slots.
    physical: usize,
}
struct History {
    entries: Vec<Entry>,
    physical: usize,
}
impl History {
    fn room(&self, limits: HistoryLimits, slots: usize) -> Result<()> {
        history_has_room(limits, self.entries.len(), self.physical, slots)
            .then_some(())
            .ok_or(FULL.into())
    }
}
fn history_has_room(limits: HistoryLimits, visible: usize, physical: usize, slots: usize) -> bool {
    visible < limits.published && physical.saturating_add(slots) <= limits.physical
}
fn history(t: &Target, store: &Store) -> Result<History> {
    let mut entries = Vec::new();
    let mut physical = 0;
    for candidate in io(fs::read_dir(store.dir.path()))? {
        let candidate = io(candidate)?;
        let name = candidate.file_name();
        if name == POLICY || name == manager::BACKUP_STORE_MARKER {
            continue;
        }
        physical += 1;
        if physical > t.history_limits.physical {
            return Err(LIMIT.into());
        }
        let Some(id) = name.to_str().and_then(|s| Uuid::parse_str(s).ok()) else {
            continue;
        };
        if name == id.simple().to_string().as_str() {
            if let Ok(e) = entry(t, store, id) {
                entries.push(e);
            }
        }
    }
    entries
        .sort_unstable_by_key(|e| std::cmp::Reverse((e.created(), e.receipt.manifest.snapshot_id)));
    store.fresh(t)?;
    Ok(History { entries, physical })
}
pub(crate) fn load(t: &Target) -> Result<(Policy, Vec<Entry>)> {
    match t.store(false)? {
        Some(store) => Ok((load_policy(&store)?, history(t, &store)?.entries)),
        None => Ok((Policy::default(), Vec::new())),
    }
}

fn path_ok(name: &str) -> Result<()> {
    if name.len() > MAX_PATH || name.split('/').count() > MAX_DEPTH {
        return Err(LIMIT.into());
    }
    for part in name.split('/') {
        files::validate_name(part).map_err(|_| UNSAFE)?;
        if part.chars().any(char::is_control) || part.len() > 255 {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

// Bounded streamed copy (actual bytes, not ZIP sizes) plus per-loop admission.
fn transfer(
    mut from: impl Read,
    mut to: impl Write,
    expected: u64,
    admit: &impl Fn() -> Result<()>,
) -> Result<()> {
    let mut buf = [0; 64 * 1024];
    let mut count = 0;
    loop {
        admit()?;
        let n = io(from.read(&mut buf))?;
        count += n as u64;
        if count > expected {
            return Err(LIMIT.into());
        }
        if n == 0 {
            return (count == expected).then_some(()).ok_or(INVALID.into());
        }
        io(to.write_all(&buf[..n]))?;
    }
}

type Tree = BTreeMap<String, Stamp>;
struct Walk {
    entries: Tree,
    folded: HashSet<String>,
    bytes: u64,
    mount: u64,
}
impl Walk {
    fn new(root: &Dir) -> Self {
        Self {
            entries: Tree::new(),
            folded: HashSet::new(),
            bytes: 0,
            mount: root.2,
        }
    }
    fn visit(
        &mut self,
        dir: &Dir,
        prefix: &str,
        consume: &mut impl FnMut(&str, Option<(&File, &Stamp)>) -> Result<()>,
        admit: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        let start = stamp(&dir.0)?;
        for child in io(fs::read_dir(dir.path()))? {
            admit()?;
            let child = io(child)?;
            let leaf = child.file_name();
            let leaf = leaf.to_str().ok_or(UNSAFE)?;
            let name = format!("{prefix}{leaf}");
            path_ok(&name)?;
            if self.entries.len() >= MAX_PAYLOAD_ENTRIES {
                return Err(LIMIT.into());
            }
            if !self.folded.insert(name.to_lowercase()) {
                return Err(UNSAFE.into());
            }
            let path = child.path();
            let before = stat(&path)?;
            self.entries.insert(name.clone(), before.clone());
            match before.mode & libc::S_IFMT {
                libc::S_IFDIR => {
                    let sub = io(Dir::open(&path))?;
                    if sub.2 != self.mount {
                        return Err(UNSAFE.into());
                    }
                    if stamp(&sub.0)? != before {
                        return Err(CHANGED.into());
                    }
                    consume(&name, None)?;
                    self.visit(&sub, &format!("{name}/"), consume, admit)?;
                }
                libc::S_IFREG => {
                    self.bytes = self
                        .bytes
                        .checked_add(before.len)
                        .filter(|n| *n <= MAX_BYTES)
                        .ok_or(LIMIT)?;
                    let (source, opened) = regular(&path)?;
                    if io(mount_id(&source))? != self.mount {
                        return Err(UNSAFE.into());
                    }
                    if opened != before {
                        return Err(CHANGED.into());
                    }
                    consume(&name, Some((&source, &before)))?;
                    if stamp(&source)? != before {
                        return Err(CHANGED.into());
                    }
                }
                _ => return Err(UNSAFE.into()),
            }
            if stat(&path)? != before {
                return Err(CHANGED.into());
            }
        }
        if stamp(&dir.0)? != start {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}
fn inventory(root: &Dir, admit: &impl Fn() -> Result<()>) -> Result<Tree> {
    let mut walk = Walk::new(root);
    walk.visit(root, "", &mut |_, _| Ok(()), admit)?;
    Ok(walk.entries)
}
fn digest(file: &File, length: u64, admit: &impl Fn() -> Result<()>) -> Result<[u8; 32]> {
    let mut digest = Sha256::new();
    transfer(file, &mut digest, length, admit)?;
    Ok(digest.finalize().into())
}
fn create_file(path: &Path, mode: u32) -> Result<File> {
    io(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path))
}

/// Private working directory, anchored to its parent rather than a TempDir
/// pathname. If creation/open/extent checks fail, leave the suspect name alone.
struct WorkDir {
    parent: Dir,
    name: OsString,
    dir: Dir,
    files: Tree,
    cleanup: bool,
}
impl WorkDir {
    fn new(
        parent: &Dir,
        prefix: &str,
        open: &impl Fn(&Path) -> Result<Option<Dir>>,
    ) -> Result<Self> {
        Self::mkdir(
            parent,
            format!("{prefix}{}", Uuid::new_v4().simple()).into(),
            open,
        )
    }
    fn mkdir(
        parent: &Dir,
        name: OsString,
        open: &impl Fn(&Path) -> Result<Option<Dir>>,
    ) -> Result<Self> {
        let location = parent.path().join(&name);
        io(fs::DirBuilder::new().mode(0o700).create(&location))?;
        let before = stat(&location)?.id;
        let dir = open(&location)?.ok_or(CHANGED)?;
        if dir.2 != parent.2 || dir.1 == parent.1 || dir.1 != before {
            return Err(UNSAFE.into());
        }
        dir.private()?;
        dir.fresh(&location)?;
        Ok(Self {
            parent: parent.clone(),
            name,
            dir,
            files: Tree::new(),
            cleanup: true,
        })
    }
    fn location(&self) -> PathBuf {
        self.parent.path().join(&self.name)
    }
    fn fresh(&self) -> Result<()> {
        self.dir.fresh(&self.location())?;
        self.dir.private()
    }
    fn file(&mut self, name: &str, mode: u32) -> Result<File> {
        self.fresh()?;
        let (file, state) = create_owned_file(&self.dir, name, mode)?;
        self.files.insert(name.to_owned(), state);
        Ok(file)
    }
    fn disarm(&mut self) {
        self.cleanup = false;
    }
}
impl Drop for WorkDir {
    fn drop(&mut self) {
        if self.cleanup && self.fresh().is_ok() {
            // Only directly registered children. Nested extraction and the
            // exchanged live tree have their own separately checked inventory.
            let _ = clean_tree(&self.dir, "", &self.files)
                .and_then(|()| remove_empty(&self.parent, &self.name, &self.dir));
        }
    }
}

fn create_owned_file(dir: &Dir, name: &str, mode: u32) -> Result<(File, Stamp)> {
    let file = create_file(&dir.path().join(name), mode)?;
    let state = stamp(&file)?;
    if io(mount_id(&file))? != dir.2 || stat(&dir.path().join(name))? != state {
        return Err(CHANGED.into());
    }
    Ok((file, state))
}
fn regular_on(dir: &Dir, name: &str) -> Result<(File, Stamp)> {
    let (file, stamp) = regular(&dir.path().join(name))?;
    if io(mount_id(&file))? != dir.2 {
        return Err(UNSAFE.into());
    }
    Ok((file, stamp))
}
fn remove_empty(parent: &Dir, name: &OsStr, dir: &Dir) -> Result<()> {
    let location = parent.path().join(name);
    if dir.2 != parent.2 {
        return Err(UNSAFE.into());
    }
    dir.fresh(&location)?;
    io(fs::remove_dir(location))
}
fn clean_tree(dir: &Dir, prefix: &str, known: &Tree) -> Result<()> {
    clean_tree_with(dir, prefix, known, &mount_id)
}
fn clean_tree_with(
    dir: &Dir,
    prefix: &str,
    known: &Tree,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> Result<()> {
    for child in io(fs::read_dir(dir.path()))? {
        let child = io(child)?;
        let leaf = child.file_name();
        let name = format!("{prefix}{}", leaf.to_str().ok_or(UNSAFE)?);
        let expected = known.get(&name).ok_or(CHANGED)?;
        let path = child.path();
        let before = stat(&path)?;
        let kind = before.mode & libc::S_IFMT;
        if expected.id != before.id || expected.mode & libc::S_IFMT != kind {
            return Err(CHANGED.into());
        }
        match kind {
            libc::S_IFDIR => {
                let sub = io(Dir::open(&path))?;
                if io(mount(&sub.0))? != dir.2 || sub.2 != dir.2 || sub.1 != expected.id {
                    return Err(UNSAFE.into());
                }
                sub.fresh(&path)?;
                clean_tree_with(&sub, &format!("{name}/"), known, mount)?;
                remove_empty(dir, &leaf, &sub)?;
            }
            libc::S_IFREG => {
                let (file, actual) = regular_on(dir, leaf.to_str().ok_or(UNSAFE)?)?;
                if actual.id != expected.id || io(mount(&file))? != dir.2 {
                    return Err(UNSAFE.into());
                }
                if stat(&path)? != actual {
                    return Err(CHANGED.into());
                }
                io(fs::remove_file(&path))?;
            }
            _ => return Err(UNSAFE.into()),
        }
    }
    Ok(())
}
fn rename(from: &Dir, a: &OsStr, to: &Dir, b: &OsStr, flags: libc::c_uint) -> io::Result<()> {
    let a = CString::new(a.as_bytes())?;
    let b = CString::new(b.as_bytes())?;
    // SAFETY: live directory handles and NUL-terminated components.
    let status = unsafe {
        libc::renameat2(
            from.0.as_raw_fd(),
            a.as_ptr(),
            to.0.as_raw_fd(),
            b.as_ptr(),
            flags,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn publish(
    t: &Target,
    store: &Store,
    kind: Kind,
    now: SystemTime,
    admit: &impl Fn() -> Result<()>,
) -> Result<(Manifest, Tree)> {
    publish_with(t, store, kind, now, admit, &private_dir)
}
fn publish_with(
    t: &Target,
    store: &Store,
    kind: Kind,
    now: SystemTime,
    admit: &impl Fn() -> Result<()>,
    open_work: &impl Fn(&Path) -> Result<Option<Dir>>,
) -> Result<(Manifest, Tree)> {
    store.fresh(t)?;
    history(t, store)?.room(t.history_limits, 1)?;
    admit()?;
    store.fresh(t)?;
    let manifest = Manifest {
        version: 1,
        server_id: t.id.clone(),
        snapshot_id: Uuid::new_v4(),
        created: now.into(),
        kind,
    };
    let mut temp = WorkDir::new(&store.dir, ".pending-", open_work)?;
    let name = manifest.name();
    let path = temp.dir.path().join(&name);
    let mut archive = temp.file(&name, 0o600)?;
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let mut writer = ZipWriter::new(&mut archive);
    let (meta, _) = server_meta(&t.live, &t.id)?;
    let envelope = serde_json::json!({
        "formatVersion": 1, "game": "minecraft", "versionId": manifest.snapshot_id.to_string(),
        "name": t.name, "summary": "Private BrassMC full server backup",
        "files": [], "dependencies": { "minecraft": meta.mc_version },
        "mcsm_full_server_backup": &manifest
    });
    let bytes = serde_json::to_vec(&envelope).map_err(|_| INVALID)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(LIMIT.into());
    }
    writer
        .start_file(INDEX, opts.unix_permissions(0o600))
        .map_err(|_| IO)?;
    io(writer.write_all(&bytes))?;
    let mut walk = Walk::new(&t.live);
    walk.visit(
        &t.live,
        "",
        &mut |name, source| {
            let member = format!("{PAYLOAD}{name}");
            if let Some((file, before)) = source {
                writer
                    .start_file(member, opts.unix_permissions(0o600 | (before.mode & 0o100)))
                    .map_err(|_| IO)?;
                transfer(file, &mut writer, before.len, admit)
            } else {
                writer
                    .add_directory(format!("{member}/"), opts.unix_permissions(0o700))
                    .map_err(|_| IO.into())
            }
        },
        admit,
    )?;
    writer.finish().map_err(|_| IO)?;
    io(archive.sync_all())?;
    drop(archive);
    let (archive, state) = regular_on(&temp.dir, &name)?;
    if state.id != temp.files[&name].id {
        return Err(CHANGED.into());
    }
    if state.len > MAX_ARCHIVE {
        return Err(LIMIT.into());
    }
    let receipt = Receipt {
        manifest: manifest.clone(),
        bytes: state.len,
        sha256: digest(&archive, state.len, admit)?,
    };
    // A receipt indicates an archive that has actually passed the same
    // decoder, inventory limits, CRC and metadata checks as a restore.
    let (readback, opened) = regular_on(&temp.dir, &name)?;
    if opened != state {
        return Err(CHANGED.into());
    }
    validate(readback, &manifest, None, admit)?;
    if stat(&path)? != state {
        return Err(CHANGED.into());
    }
    let mut file = temp.file(RECEIPT, 0o600)?;
    io(file.write_all(&serde_json::to_vec(&receipt).map_err(|_| IO)?))?;
    io(file.sync_all())?;
    let receipt_stamp = stamp(&file)?;
    io(temp.dir.0.sync_all())?;
    if inventory(&t.live, admit)? != walk.entries {
        return Err(CHANGED.into());
    }
    store.fresh(t)?;
    // The pending directory is already counted. Its no-clobber rename does
    // not increase the physical count; it adds exactly one visible entry.
    history(t, store)?.room(t.history_limits, 0)?;
    admit()?;
    store.fresh(t)?;
    temp.fresh()?;
    if stat(&path)? != state || stat(&temp.dir.path().join(RECEIPT))? != receipt_stamp {
        return Err(CHANGED.into());
    }
    let published = manifest.snapshot_id.simple().to_string();
    io(rename(
        &store.dir,
        &temp.name,
        &store.dir,
        OsStr::new(&published),
        libc::RENAME_NOREPLACE,
    ))?;
    temp.disarm();
    temp.dir.fresh(&store.dir.path().join(published))?;
    // Require directory durability before a caller can use this as recovery.
    io(store.dir.0.sync_all())?;
    io(store.base.0.sync_all())?;
    io(t.base.0.sync_all())?;
    Ok((manifest, walk.entries))
}

pub(crate) fn create(t: &Target, now: SystemTime, admit: impl Fn() -> Result<()>) -> Result<()> {
    admit()?;
    t.fresh()?;
    let store = t.store(true)?.ok_or(IO)?;
    publish(t, &store, Kind::Manual, now, &admit)?;
    Ok(())
}
fn verify_entry(t: &Target, store: &Store, expected: &Entry) -> Result<Dir> {
    store.fresh(t)?;
    let id = expected.receipt.manifest.snapshot_id;
    let dir = private_dir(&bundle_path(store, id))?.ok_or(CHANGED)?;
    if dir.1 != expected.bundle || entry(t, store, id).map_err(|_| CHANGED)? != *expected {
        return Err(CHANGED.into());
    }
    Ok(dir)
}
fn verify_bytes(dir: &Dir, expected: &Entry, admit: &impl Fn() -> Result<()>) -> Result<File> {
    let (mut file, before) = regular(&dir.path().join(expected.name()))?;
    if before != expected.archive || io(mount_id(&file))? != dir.2 {
        return Err(CHANGED.into());
    }
    if digest(&file, before.len, admit)? != expected.receipt.sha256 || stamp(&file)? != before {
        return Err(INVALID.into());
    }
    use std::io::Seek;
    io(file.rewind())?;
    Ok(file)
}
fn remove(
    t: &Target,
    store: &Store,
    expected: &Entry,
    admit: &impl Fn() -> Result<()>,
) -> Result<()> {
    let dir = verify_entry(t, store, expected)?;
    admit()?;
    // No recursive delete in the archive store. Unmanaged entries are not ours.
    io(fs::remove_file(dir.path().join(expected.name())))?;
    io(fs::remove_file(dir.path().join(RECEIPT)))?;
    io(fs::remove_dir(bundle_path(
        store,
        expected.receipt.manifest.snapshot_id,
    )))?;
    Ok(())
}
pub(crate) fn delete(t: &Target, expected: &Entry, admit: impl Fn() -> Result<()>) -> Result<()> {
    let store = t.store(false)?.ok_or(CHANGED)?;
    // An explicit deletion may clear a CRC/digest-damaged registered archive
    // if it is still the exact file selected in the listing.
    remove(t, &store, expected, &admit)
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "formatVersion")]
    version: u32,
    game: String,
    #[serde(rename = "versionId")]
    id: Uuid,
    files: Vec<serde_json::Value>,
    mcsm_full_server_backup: Manifest,
}

struct StagePayload {
    root: WorkDir,
    tree: Tree,
    open_work: OpenWork,
}
impl StagePayload {
    fn location(&self, relative: &str) -> Result<Dir> {
        let mut dir = self.root.dir.clone();
        let mut prefix = String::new();
        if !relative.is_empty() {
            for component in relative.split('/') {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(component);
                let expected = self.tree.get(&prefix).ok_or(CHANGED)?;
                let location = dir.path().join(component);
                let child = (self.open_work)(&location)?.ok_or(CHANGED)?;
                if child.2 != dir.2 || child.1 != expected.id {
                    return Err(UNSAFE.into());
                }
                child.private()?;
                child.fresh(&location)?;
                dir = child;
            }
        }
        Ok(dir)
    }
    fn parent<'a>(&self, name: &'a str) -> Result<(Dir, &'a str)> {
        let (parent, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        self.root.fresh()?;
        Ok((self.location(parent)?, leaf))
    }
    fn mkdir(&mut self, name: &str) -> Result<()> {
        let (parent, leaf) = self.parent(name)?;
        let mut sub = WorkDir::mkdir(&parent, leaf.into(), &self.open_work)?;
        self.tree.insert(name.into(), stamp(&sub.dir.0)?);
        sub.disarm();
        Ok(())
    }
    fn file(&mut self, name: &str, mode: u32) -> Result<File> {
        let (parent, leaf) = self.parent(name)?;
        let (file, state) = create_owned_file(&parent, leaf, mode)?;
        self.tree.insert(name.into(), state);
        Ok(file)
    }
    fn sync(&self) -> Result<()> {
        self.root.fresh()?;
        for (name, entry) in self.tree.iter().rev() {
            if entry.mode & libc::S_IFMT == libc::S_IFDIR {
                io(self.location(name)?.0.sync_all())?;
            }
        }
        io(self.root.dir.0.sync_all())
    }
}
impl Drop for StagePayload {
    fn drop(&mut self) {
        if self.root.cleanup && self.root.fresh().is_ok() {
            let _ = clean_tree(&self.root.dir, "", &self.tree);
        }
    }
}

fn validate(
    file: File,
    expected: &Manifest,
    mut dest: Option<&mut StagePayload>,
    admit: &impl Fn() -> Result<()>,
) -> Result<()> {
    let mut zip =
        files::distinct_archive(file, MAX_ZIP_ENTRIES, MAX_DIRECTORY).map_err(|_| INVALID)?;
    if zip.offset() != 0 {
        return Err(INVALID.into());
    }
    let mut members = BTreeMap::new();
    let mut folded = HashSet::new();
    let mut total = 0u64;
    let mut index = None;
    let mut ranges = Vec::new();
    for i in 0..zip.len() {
        admit()?;
        let e = zip.by_index_raw(i).map_err(|_| INVALID)?;
        if !matches!(
            e.compression(),
            CompressionMethod::Deflated | CompressionMethod::Stored
        ) || e.name().as_bytes() != e.name_raw()
        {
            return Err(INVALID.into());
        }
        let mode = e.unix_mode().unwrap_or(0);
        if mode & libc::S_IFMT
            != if e.is_dir() {
                libc::S_IFDIR
            } else {
                libc::S_IFREG
            }
        {
            return Err(UNSAFE.into());
        }
        ranges.push((
            e.header_start(),
            e.data_start()
                .checked_add(e.compressed_size())
                .ok_or(INVALID)?,
        ));
        if e.name() == INDEX && !e.is_dir() {
            index = Some((i, e.size()));
            continue;
        }
        let name = e.name().strip_prefix(PAYLOAD).ok_or(INVALID)?;
        let name = name.strip_suffix('/').unwrap_or(name);
        path_ok(name)?;
        if !folded.insert(name.to_lowercase()) || (e.is_dir() && e.size() != 0) {
            return Err(UNSAFE.into());
        }
        total = total
            .checked_add(e.size())
            .filter(|n| *n <= MAX_BYTES)
            .ok_or(LIMIT)?;
        members.insert(name.to_owned(), (i, e.is_dir(), e.size(), mode));
    }
    ranges.sort_unstable();
    if ranges.first().is_none_or(|(start, _)| *start != 0)
        || ranges.windows(2).any(|w| w[0].1 > w[1].0)
    {
        return Err(INVALID.into());
    }
    let (i, bytes) = index.filter(|(_, n)| *n <= MAX_JSON).ok_or(INVALID)?;
    let mut raw = Vec::new();
    transfer(
        zip.by_index(i).map_err(|_| INVALID)?,
        &mut raw,
        bytes,
        admit,
    )?;
    let envelope: Envelope = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
    if envelope.version != 1
        || envelope.game != "minecraft"
        || envelope.id != expected.snapshot_id
        || !envelope.files.is_empty()
        || envelope.mcsm_full_server_backup != *expected
    {
        return Err(INVALID.into());
    }
    if !members
        .get(manager::META_FILE)
        .is_some_and(|(_, dir, bytes, _)| !dir && *bytes <= MAX_JSON)
    {
        return Err(INVALID.into());
    }
    // Explicit directories are required. Sorted iteration creates parents
    // first; no implicit aliases or file/directory collisions are accepted.
    for (name, (i, directory, bytes, mode)) in &members {
        if let Some((parent, _)) = name.rsplit_once('/') {
            if !members.get(parent).is_some_and(|(_, dir, _, _)| *dir) {
                return Err(INVALID.into());
            }
        }
        let source = zip.by_index(*i).map_err(|_| INVALID)?;
        if *directory {
            transfer(source, io::sink(), 0, admit)?;
            if let Some(dest) = dest.as_deref_mut() {
                dest.mkdir(name)?;
            }
            continue;
        }
        if name == manager::META_FILE {
            let mut raw = Vec::new();
            transfer(source, &mut raw, *bytes, admit)?;
            parse_meta(&raw, &expected.server_id)?;
            if let Some(dest) = dest.as_deref_mut() {
                let mut out = dest.file(name, 0o600 | (mode & 0o100))?;
                io(out.write_all(&raw))?;
                io(out.sync_all())?;
            }
        } else if let Some(dest) = dest.as_deref_mut() {
            let mut out = dest.file(name, 0o600 | (mode & 0o100))?;
            transfer(source, &mut out, *bytes, admit)?;
            io(out.sync_all())?;
        } else {
            transfer(source, io::sink(), *bytes, admit)?;
        }
    }
    // Directory entries must be durable before exchanging the root.
    if let Some(dest) = dest {
        dest.sync()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn restore(
    t: &Target,
    expected: &Entry,
    now: SystemTime,
    admit: impl Fn() -> Result<()>,
) -> Result<RestoreOutcome> {
    restore_with(
        t,
        expected,
        now,
        admit,
        |_| Ok(()),
        || {},
        &RestoreOps::NATIVE,
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RestoreOutcome {
    Applied,
    AppliedWarning(RestoreWarning),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RestoreWarning {
    pub(crate) recovery: PathBuf,
    /// After a cleanup failure the old tree can be incomplete.
    pub(crate) old_tree: Option<PathBuf>,
    pub(crate) issue: RestoreIssue,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RestoreIssue {
    Durability,
    Cleanup,
}

pub(crate) fn restore_reserved(
    t: &Target,
    expected: &Entry,
    now: SystemTime,
    admit: impl Fn() -> Result<()>,
    lease: &runtime::Reservation,
    ops: &RestoreOps,
) -> Result<RestoreOutcome> {
    if !lease.authorizes_replacement(&t.id) {
        return Err(CHANGED.into());
    }
    restore_with(
        t,
        expected,
        now,
        admit,
        |_| Ok(()),
        || {
            // The exchange happened. The stopped lease still excludes Start
            // (including watchdog) and deletion, even without a UI.
            lease.retire_replaced_console();
        },
        ops,
    )
}

#[derive(Clone, Copy)]
pub(crate) struct RestoreOps {
    exchange: Rename,
    sync_parent: fn(&File) -> io::Result<()>,
    sync_stage: fn(&File) -> io::Result<()>,
    before_cleanup: fn(&Path) -> io::Result<()>,
    open_work: OpenWork,
}
impl RestoreOps {
    pub(crate) const NATIVE: Self = Self {
        exchange: rename,
        sync_parent: File::sync_all,
        sync_stage: File::sync_all,
        before_cleanup: |_| Ok(()),
        open_work: private_dir,
    };

    #[cfg(test)]
    pub(crate) const FAILED_CLEANUP: Self = Self {
        before_cleanup: |_| Err(io::Error::other("injected cleanup failure")),
        ..Self::NATIVE
    };

    #[cfg(test)]
    pub(crate) const FAILED_EXCHANGE: Self = Self {
        exchange: |_, _, _, _, _| Err(io::Error::other("injected exchange failure")),
        ..Self::NATIVE
    };
}

#[derive(PartialEq, Eq)]
enum RestorePhase {
    Recovery,
    Exchange,
}

fn restore_with(
    t: &Target,
    expected: &Entry,
    now: SystemTime,
    admit: impl Fn() -> Result<()>,
    before: impl Fn(RestorePhase) -> Result<()>,
    exchanged: impl FnOnce(),
    ops: &RestoreOps,
) -> Result<RestoreOutcome> {
    admit()?;
    let store = t.store(false)?.ok_or(CHANGED)?;
    let dir = verify_entry(t, &store, expected)?;
    // Account for the stage as well as the recovery, even if fsync fails
    // and the stage must remain. No write yet on a full history.
    history(t, &store)?.room(t.history_limits, 2)?;
    let archive = verify_bytes(&dir, expected, &admit)?;
    store.fresh(t)?;
    let mut stage = WorkDir::new(&store.dir, ".restore-", &ops.open_work)?;
    stage.fresh()?;
    let mut restored = StagePayload {
        root: WorkDir::mkdir(&stage.dir, "live".into(), &ops.open_work)?,
        tree: Tree::new(),
        open_work: ops.open_work,
    };
    validate(
        archive,
        &expected.receipt.manifest,
        Some(&mut restored),
        &admit,
    )?;
    server_meta(&restored.root.dir, &t.id)?;
    // Seal the fully decoded payload, not the initial stamps of files created
    // before their contents were written. Check it once more before exchange.
    let uploaded = inventory(&restored.root.dir, &admit)?;
    if uploaded.len() != restored.tree.len()
        || uploaded.iter().any(|(name, state)| {
            restored
                .tree
                .get(name)
                .is_none_or(|initial| initial.id != state.id)
        })
    {
        return Err(CHANGED.into());
    }
    // Probe the same directories/filesystems without mutating the live tree.
    // The real exchange can still be refused (mount point, permissions, etc.).
    store.fresh(t)?;
    stage.fresh()?;
    let mut probe = WorkDir::new(&t.base, ".new-job-swap-probe-", &ops.open_work)?;
    let mut stage_probe = WorkDir::mkdir(&stage.dir, "probe".into(), &ops.open_work)?;
    probe.fresh()?;
    stage_probe.fresh()?;
    rename(
        &stage.dir,
        &stage_probe.name,
        &t.base,
        &probe.name,
        libc::RENAME_EXCHANGE,
    )
    .map_err(|_| ATOMIC)?;
    probe.disarm();
    stage_probe.disarm();
    remove_empty(&t.base, &probe.name, &stage_probe.dir)?;
    remove_empty(&stage.dir, &stage_probe.name, &probe.dir)?;
    before(RestorePhase::Recovery)?;
    let (recovery, previous) =
        publish_with(t, &store, Kind::Recovery, now, &admit, &ops.open_work)?;
    let recovery_path = t
        .store_path()
        .join(recovery.snapshot_id.simple().to_string())
        .join(recovery.name());
    let stage_path = t.store_path().join(&stage.name);
    before(RestorePhase::Exchange)?;
    if inventory(&t.live, &admit)? != previous {
        return Err(CHANGED.into());
    }
    if inventory(&restored.root.dir, &admit)? != uploaded {
        return Err(CHANGED.into());
    }
    verify_entry(t, &store, expected)?;
    admit()?;
    store.fresh(t)?;
    restored.root.fresh()?;
    stage.fresh()?;
    (ops.exchange)(
        &stage.dir,
        OsStr::new("live"),
        &t.base,
        OsStr::new(&t.id),
        libc::RENAME_EXCHANGE,
    )
    .map_err(|_| ATOMIC)?;
    // From this point on, only the explicitly pinned old live tree can
    // be cleaned, and only after both exchange parents have synced.
    restored.root.disarm();
    stage.disarm();
    exchanged();
    let issue = if (ops.sync_parent)(&t.base.0)
        .and_then(|_| (ops.sync_stage)(&stage.dir.0))
        .is_err()
    {
        RestoreIssue::Durability
    } else {
        let cleanup = || {
            store.fresh_dirs(t)?;
            stage.fresh()?;
            t.live.fresh(&stage.dir.path().join("live"))?;
            restored.root.dir.fresh(&t.base.path().join(&t.id))?;
            io((ops.before_cleanup)(&stage.location()))?;
            store.fresh_dirs(t)?;
            stage.fresh()?;
            t.live.fresh(&stage.dir.path().join("live"))?;
            clean_tree(&t.live, "", &previous)?;
            remove_empty(&stage.dir, OsStr::new("live"), &t.live)?;
            remove_empty(&store.dir, &stage.name, &stage.dir)
        };
        if cleanup().is_ok() {
            return Ok(RestoreOutcome::Applied);
        }
        RestoreIssue::Cleanup
    };
    Ok(RestoreOutcome::AppliedWarning(RestoreWarning {
        recovery: recovery_path,
        old_tree: stage
            .dir
            .fresh(&stage_path)
            .and_then(|()| t.live.fresh(&stage.dir.path().join("live")))
            .ok()
            .map(|_| stage_path.join("live")),
        issue,
    }))
}

pub(crate) fn maintain(
    t: &Target,
    now: SystemTime,
    admit: impl Fn() -> Result<()>,
    created: impl FnOnce(),
) -> Result<()> {
    admit()?;
    let Some(store) = t.store(false)? else {
        return Ok(());
    };
    let (interval, keep) = load_policy(&store)?.seconds()?;
    if interval == 0 && keep == 0 {
        return Ok(());
    }
    let entries = history(t, &store)?.entries;
    // Find a verified newest copy before using it as a clock or pruning any
    // older files. Recovery copies are deliberately outside this age policy.
    let ordinary = entries.iter().filter(|e| e.kind() != Kind::Recovery);
    let newest = ordinary.clone().find(|entry| {
        verify_entry(t, &store, entry)
            .and_then(|d| verify_bytes(&d, entry, &admit))
            .is_ok()
    });
    admit()?;
    if interval > 0
        && newest.is_none_or(|e| {
            now.duration_since(e.created())
                .is_ok_and(|age| age >= Duration::from_secs(interval))
        })
    {
        publish(t, &store, Kind::Automatic, now, &admit)?;
        created();
    }
    if let Some(newest) = newest.filter(|_| keep > 0) {
        for candidate in ordinary.filter(|e| {
            *e != newest
                && now
                    .duration_since(e.created())
                    .is_ok_and(|age| age > Duration::from_secs(keep))
        }) {
            admit()?;
            if verify_entry(t, &store, candidate)
                .and_then(|d| verify_bytes(&d, candidate, &admit))
                .is_ok()
            {
                remove(t, &store, candidate, &admit)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let server = root.path().join("alpha");
        fs::create_dir(&server).unwrap();
        fs::write(server.join("server.json"), br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"future":{"raw":[ 1, null ]}}"#).unwrap();
        (root, server)
    }
    fn time(day: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_750_000_000 + day * 86_400)
    }
    fn ok() -> Result<()> {
        Ok(())
    }

    #[test]
    fn full_history_stays_readable_and_policy_and_explicit_delete_still_work() {
        let (root, live) = fixture();
        let mut t = Target::open(root.path(), "alpha").unwrap();
        t.history_limits = HistoryLimits {
            published: 3,
            physical: 5,
        };
        create(&t, time(0), ok).unwrap();
        fs::write(live.join("current"), "fixture").unwrap();
        create(&t, time(1), ok).unwrap();
        let first = load(&t).unwrap().1.pop().unwrap();
        restore(&t, &first, time(2), ok).unwrap();
        let mut t = Target::open(root.path(), "alpha").unwrap();
        t.history_limits = HistoryLimits {
            published: 3,
            physical: 5,
        };
        let store_path = t.store_path();
        fs::create_dir(store_path.join(".restore-retained")).unwrap();
        fs::write(store_path.join("foreign"), b"untouched").unwrap();
        let full = load(&t).unwrap().1;
        assert_eq!(full.len(), 3);
        assert_eq!(full[0].kind(), Kind::Recovery);
        let before = fs::read_dir(&store_path).unwrap().count();
        assert_eq!(create(&t, time(3), ok).unwrap_err(), FULL);
        assert_eq!(restore(&t, &first, time(3), ok).unwrap_err(), FULL);
        assert!(!live.join("current").exists());
        assert_eq!(fs::read_dir(&store_path).unwrap().count(), before);
        let policy = Policy { days: 1, keep: 1 };
        save_policy(&t, Policy::default(), policy, ok).unwrap();
        assert_eq!(
            maintain(&t, time(9), ok, || panic!("full")).unwrap_err(),
            FULL
        );
        assert_eq!(load(&t).unwrap(), (policy, full.clone()));
        delete(&t, &first, ok).unwrap();
        create(&t, time(9), ok).unwrap();
        let after = load(&t).unwrap().1;
        assert_eq!(after.len(), 3);
        assert!(after.contains(&full[0]));
        assert_eq!(fs::read(store_path.join("foreign")).unwrap(), b"untouched");
    }

    #[test]
    fn history_capacity_counts_owned_stages_and_stops_at_exact_visible_limit() {
        let limits = HistoryLimits {
            published: 10_000,
            physical: 20_016,
        };
        // Test the production upper bound with structurally representative
        // entries rather than allocating 10,000 real archives.
        assert!(limits.published < limits.physical);
        for visible in [limits.published - 1, limits.published] {
            for physical in [limits.physical - 2, limits.physical - 1, limits.physical] {
                for slots in 0..=2 {
                    assert_eq!(
                        history_has_room(limits, visible, physical, slots),
                        visible < limits.published && physical + slots <= limits.physical
                    );
                }
            }
        }
    }

    #[test]
    fn full_zip_count_excludes_equal_eocd_sentinel() {
        // The production ZIP writer can read back its largest allowed
        // ordinary count through the unchanged shared preflight.
        let mut file = tempfile::tempfile().unwrap();
        let mut zip = ZipWriter::new(&mut file);
        for i in 0..MAX_ZIP_ENTRIES {
            zip.start_file(
                format!("fixture-{i}"),
                SimpleFileOptions::default().large_file(true),
            )
            .unwrap();
        }
        zip.finish().unwrap();
        let archive = files::distinct_archive(file, MAX_ZIP_ENTRIES, MAX_DIRECTORY).unwrap();
        assert_eq!(archive.len(), MAX_PAYLOAD_ENTRIES + 1);
        assert_eq!(MAX_PAYLOAD_ENTRIES + 2, usize::from(u16::MAX));
    }

    #[test]
    fn wrong_store_mount_or_alias_is_rejected_before_traversing_or_writing() {
        let (root, _) = fixture();
        let t = Target::open(root.path(), "alpha").unwrap();
        let base = root.path().join(manager::BACKUP_STORE);
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        fs::write(
            base.join(manager::BACKUP_STORE_MARKER),
            b"MCSM full server backups v1",
        )
        .unwrap();
        let seen = std::cell::Cell::new(0);
        for alias in [false, true] {
            let result = t.store_with(true, |path| {
                seen.set(seen.get() + 1);
                assert_eq!(path.file_name().unwrap(), manager::BACKUP_STORE);
                let mut candidate = private_dir(path)?.unwrap();
                if alias {
                    candidate.1 = t.live.1;
                } else {
                    candidate.2 += 1;
                }
                Ok(Some(candidate))
            });
            assert_eq!(result.err().unwrap(), UNSAFE);
        }
        assert_eq!(seen.get(), 2);
        assert_eq!(fs::read_dir(&base).unwrap().count(), 1);
        fs::remove_file(base.join(manager::BACKUP_STORE_MARKER)).unwrap();
        fs::remove_dir(&base).unwrap();
        // Inject the child changing mounts on the final lookup after our
        // no-clobber create. No temp/child publication can follow it.
        let store = t.store_with(true, |path| {
            let mut dir = private_dir(path)?;
            if path.file_name().unwrap() == t.id.as_str() {
                if let Some(dir) = &mut dir {
                    dir.2 += 1;
                }
            }
            Ok(dir)
        });
        assert!(store.is_err());
        assert_eq!(fs::read_dir(base.join("alpha")).unwrap().count(), 1);
        fs::remove_dir_all(base.join("alpha")).unwrap();
        let race = std::cell::Cell::new(false);
        let store = t.store_with(true, |path| {
            if path.file_name().unwrap() != t.id.as_str() {
                return private_dir(path);
            }
            if !race.replace(true) {
                fs::DirBuilder::new().mode(0o700).create(path).unwrap();
                fs::write(path.join(manager::BACKUP_STORE_MARKER), b"alpha").unwrap();
                fs::write(path.join("foreign"), b"raced directory").unwrap();
                return Ok(None);
            }
            let mut dir = private_dir(path)?.unwrap();
            dir.2 += 1;
            Ok(Some(dir))
        });
        assert_eq!(store.err().unwrap(), UNSAFE);
        assert_eq!(
            fs::read(base.join("alpha/foreign")).unwrap(),
            b"raced directory"
        );
        assert_eq!(fs::read_dir(base).unwrap().count(), 2);
    }

    #[test]
    fn pending_and_store_workdirs_check_mounts_before_creating_files() {
        let (root, _) = fixture();
        let t = Target::open(root.path(), "alpha").unwrap();
        let open = |path: &Path| {
            let mut dir = private_dir(path)?;
            if path
                .file_name()
                .unwrap()
                .as_encoded_bytes()
                .starts_with(b".new-job-backup-store-")
            {
                dir.as_mut().unwrap().2 += 1;
            }
            Ok(dir)
        };
        assert_eq!(t.store_with(true, open).err().unwrap(), UNSAFE);
        let [suspect]: [_; 1] = fs::read_dir(root.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .starts_with(b".new-job-backup-store-")
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(fs::read_dir(suspect).unwrap().count(), 0);
        let store = t.store(true).unwrap().unwrap();
        assert_eq!(
            publish_with(&t, &store, Kind::Manual, time(0), &ok, &|path| {
                let mut dir = private_dir(path)?.unwrap();
                dir.2 += 1;
                Ok(Some(dir))
            })
            .unwrap_err(),
            UNSAFE
        );
        let pending = fs::read_dir(t.store_path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .starts_with(b".pending-")
            })
            .unwrap();
        assert_eq!(fs::read_dir(pending).unwrap().count(), 0);
        assert!(load(&t).unwrap().1.is_empty());
    }

    #[test]
    fn restore_checks_stage_payload_and_probe_mounts_before_using_them() {
        fn wrong_if(path: &Path, filter: impl Fn(&str) -> bool) -> Result<Option<Dir>> {
            let mut d = private_dir(path)?;
            if filter(path.file_name().unwrap().to_str().unwrap()) {
                d.as_mut().unwrap().2 += 1;
            }
            Ok(d)
        }
        for (open_work, role) in [
            (
                (|p| wrong_if(p, |s| s.starts_with(".restore-"))) as OpenWork,
                "stage",
            ),
            ((|p| wrong_if(p, |s| s == "live")) as OpenWork, "live"),
            ((|p| wrong_if(p, |s| s == "nested")) as OpenWork, "nested"),
            (
                (|p| wrong_if(p, |s| s.starts_with(".new-job-swap-probe-"))) as OpenWork,
                "base probe",
            ),
            (
                (|p| wrong_if(p, |s| s == "probe")) as OpenWork,
                "stage probe",
            ),
        ] {
            let (root, live) = fixture();
            fs::create_dir(live.join("nested")).unwrap();
            fs::write(live.join("nested/data"), b"snapshot").unwrap();
            let t = Target::open(root.path(), "alpha").unwrap();
            create(&t, time(0), ok).unwrap();
            let entry = load(&t).unwrap().1.remove(0);
            fs::write(live.join("nested/data"), b"live").unwrap();
            let ops = RestoreOps {
                open_work,
                exchange: |_, _, _, _, _| panic!("unsafe workdir must not reach live exchange"),
                ..RestoreOps::NATIVE
            };
            assert_eq!(
                restore_with(&t, &entry, time(1), ok, |_| Ok(()), || {}, &ops).unwrap_err(),
                UNSAFE,
                "{role}"
            );
            assert_eq!(fs::read(live.join("nested/data")).unwrap(), b"live");
            assert_eq!(load(&t).unwrap().1.len(), 1, "{role}");
            let find = |base: &Path, prefix: &str| {
                fs::read_dir(base)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix))
                    .unwrap()
            };
            let suspect = match role {
                "base probe" => find(root.path(), ".new-job-swap-probe-"),
                _ => {
                    let stage = find(&t.store_path(), ".restore-");
                    match role {
                        "stage" => stage,
                        "live" => stage.join("live"),
                        "nested" => stage.join("live/nested"),
                        _ => stage.join("probe"),
                    }
                }
            };
            assert_eq!(fs::read_dir(suspect).unwrap().count(), 0, "{role}");
        }
    }

    #[test]
    fn pending_name_swap_before_publish_does_not_publish_or_clean_the_substitute() {
        let (root, _) = fixture();
        let t = Target::open(root.path(), "alpha").unwrap();
        let store = t.store(true).unwrap().unwrap();
        let saved = t.store_path().join("former");
        let replacement = std::cell::OnceCell::new();
        let result = publish(&t, &store, Kind::Manual, time(0), &|| {
            if let Some(path) = fs::read_dir(t.store_path())
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .is_some_and(|leaf| leaf.as_encoded_bytes().starts_with(b".pending-"))
                        && p.join(RECEIPT).is_file()
                })
            {
                fs::rename(&path, &saved).unwrap();
                fs::create_dir(&path).unwrap();
                fs::write(path.join("canary"), b"leave alone").unwrap();
                replacement.set(path).unwrap();
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read(replacement.get().unwrap().join("canary")).unwrap(),
            b"leave alone"
        );
        assert!(saved.join(RECEIPT).is_file());
        assert!(load(&t).unwrap().1.is_empty());
    }

    #[test]
    fn exchanged_cleanup_rejects_nested_replacement_and_synthetic_mount() {
        let (root, live) = fixture();
        fs::create_dir(live.join("nested")).unwrap();
        fs::write(live.join("nested/data"), b"initial").unwrap();
        let t = Target::open(root.path(), "alpha").unwrap();
        create(&t, time(0), ok).unwrap();
        let entry = load(&t).unwrap().1.remove(0);
        let raw_meta = fs::read(live.join(manager::META_FILE)).unwrap();
        let old_tree = inventory(&t.live, &ok).unwrap();
        let mounted = Dir::open(&live.join("nested")).unwrap();
        assert_eq!(
            clean_tree_with(&t.live, "", &old_tree, &|f| {
                if stamp(f).ok().is_some_and(|s| s.id == mounted.1) {
                    Ok(mounted.2 + 1)
                } else {
                    mount_id(f)
                }
            })
            .unwrap_err(),
            UNSAFE
        );
        assert_eq!(fs::read(live.join("nested/data")).unwrap(), b"initial");
        // The old live tree just after exchange receives a different real
        // child at the same name. The native cleanup must not descend there.
        let ops = RestoreOps {
            before_cleanup: |stage| {
                fs::rename(stage.join("live/nested"), stage.join("retained"))?;
                fs::create_dir(stage.join("live/nested"))?;
                fs::write(stage.join("live/nested/canary"), b"foreign")
            },
            ..RestoreOps::NATIVE
        };
        // The direct cleanup check above may have removed server.json, since
        // cleanup can be partial before observing an unsafe later entry.
        if !live.join(manager::META_FILE).exists() {
            fs::write(live.join(manager::META_FILE), raw_meta).unwrap();
        }
        let t = Target::open(root.path(), "alpha").unwrap();
        let RestoreOutcome::AppliedWarning(warning) =
            restore_with(&t, &entry, time(1), ok, |_| Ok(()), || {}, &ops).unwrap()
        else {
            panic!("must report cleanup warning");
        };
        assert_eq!(warning.issue, RestoreIssue::Cleanup);
        assert!(warning.recovery.is_file());
        let old = warning.old_tree.unwrap();
        assert_eq!(fs::read(old.join("nested/canary")).unwrap(), b"foreign");
        assert_eq!(
            fs::read(old.parent().unwrap().join("retained/data")).unwrap(),
            b"initial"
        );
        assert_eq!(fs::read(live.join("nested/data")).unwrap(), b"initial");
    }

    #[test]
    fn actual_exchange_sync_and_partial_cleanup_results_distinguish_applied_state() {
        fn fail() -> io::Result<()> {
            Err(io::Error::other("injected syscall result"))
        }
        for (ops, issue) in [
            (
                RestoreOps {
                    exchange: |_, _, _, _, _| fail(),
                    ..RestoreOps::NATIVE
                },
                None,
            ),
            (
                RestoreOps {
                    sync_parent: |_| fail(),
                    before_cleanup: |_| panic!("old tree kept"),
                    ..RestoreOps::NATIVE
                },
                Some(RestoreIssue::Durability),
            ),
            (
                RestoreOps {
                    sync_stage: |_| fail(),
                    before_cleanup: |_| panic!("old tree kept"),
                    ..RestoreOps::NATIVE
                },
                Some(RestoreIssue::Durability),
            ),
            (
                RestoreOps {
                    before_cleanup: |path| {
                        fs::remove_file(path.join("live/partial"))?;
                        fail()
                    },
                    ..RestoreOps::NATIVE
                },
                Some(RestoreIssue::Cleanup),
            ),
        ] {
            let (root, live) = fixture();
            fs::write(live.join("state"), b"copy").unwrap();
            let t = Target::open(root.path(), "alpha").unwrap();
            create(&t, time(0), ok).unwrap();
            let entry = load(&t).unwrap().1.remove(0);
            fs::write(live.join("state"), b"current").unwrap();
            fs::write(live.join("partial"), b"part").unwrap();
            let result = restore_with(&t, &entry, time(1), ok, |_| Ok(()), || {}, &ops);
            if let Some(issue) = issue {
                let RestoreOutcome::AppliedWarning(warning) = result.unwrap() else {
                    panic!("must report degradation");
                };
                assert_eq!(warning.issue, issue);
                assert_eq!(fs::read(live.join("state")).unwrap(), b"copy");
                assert!(warning.recovery.starts_with(root.path()) && warning.recovery.is_file());
                let old = warning.old_tree.unwrap();
                assert!(old.starts_with(root.path()));
                assert_eq!(fs::read(old.join("state")).unwrap(), b"current");
                assert_eq!(
                    old.join("partial").exists(),
                    issue == RestoreIssue::Durability
                );
            } else {
                assert_eq!(result.unwrap_err(), ATOMIC);
                assert_eq!(fs::read(live.join("state")).unwrap(), b"current");
                assert!(!fs::read_dir(t.store_path()).unwrap().any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".restore-")));
            }
            let fresh = Target::open(root.path(), "alpha").unwrap();
            assert_eq!(load(&fresh).unwrap().1[0].kind(), Kind::Recovery);
        }
    }

    #[test]
    fn complete_roundtrip_preserves_private_tree_and_recovery_outside_inventory() {
        let (root, live) = fixture();
        let mut expected = BTreeMap::new();
        for (path, bytes) in [
            ("world/playerdata/player.dat", b"fixture".as_slice()),
            (".runtime-fixture/server.jar", b"not a jar"),
            ("logs/latest.log", b"one synthetic line"),
            ("config/private-token.txt", b"not a real secret"),
            ("backups/legacy.zip", b"opaque historical bytes"),
            ("server.properties", b"level-name=world"),
        ] {
            let file = live.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
            expected.insert(path, bytes.to_vec());
        }
        expected.insert("server.json", fs::read(live.join("server.json")).unwrap());
        fs::create_dir(live.join("empty")).unwrap();
        fs::write(root.path().join("unmanaged"), b"untouched").unwrap();
        let settings = crate::services::settings::Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Default::default()
        };
        let target = Target::open(root.path(), "alpha").unwrap();
        assert_eq!(load(&target).unwrap(), (Policy::default(), vec![]));
        create(&target, time(0), ok).unwrap();
        let entry = load(&target).unwrap().1.remove(0);
        let archive = root
            .path()
            .join(manager::BACKUP_STORE)
            .join("alpha")
            .join(entry.receipt.manifest.snapshot_id.simple().to_string())
            .join(entry.name());
        assert!(crate::services::importer::pack::prepare(&archive, &settings).is_err());
        fs::write(live.join("server.properties"), "later").unwrap();
        fs::write(live.join("later.txt"), "later").unwrap();
        fs::remove_file(live.join("backups/legacy.zip")).unwrap();
        restore(&target, &entry, time(1), ok).unwrap();
        for (path, bytes) in expected {
            assert_eq!(fs::read(live.join(path)).unwrap(), bytes);
        }
        assert!(live.join("empty").is_dir());
        assert!(!live.join("later.txt").exists());
        assert!(!live.join(manager::BACKUP_STORE).exists());
        assert_eq!(
            fs::read(root.path().join("unmanaged")).unwrap(),
            b"untouched"
        );
        let fresh = Target::open(root.path(), "alpha").unwrap();
        let (policy, entries) = load(&fresh).unwrap();
        assert_eq!(policy, Policy::default());
        assert_eq!((entries.len(), entries[0].kind()), (2, Kind::Recovery));
        assert_eq!(manager::list_servers(&settings).len(), 1);
        assert!(archive.is_file());
        restore(&fresh, &entries[0], time(2), ok).unwrap();
        assert_eq!(fs::read(live.join("later.txt")).unwrap(), b"later");
        assert!(!live.join("backups/legacy.zip").exists());
    }

    #[test]
    fn stale_source_and_destination_and_failed_restore_never_touch_live() {
        let (root, live) = fixture();
        let data = live.join("state");
        fs::write(&data, "snapshot").unwrap();
        let target = Target::open(root.path(), "alpha").unwrap();
        create(&target, time(0), ok).unwrap();
        let e = load(&target).unwrap().1.remove(0);
        fs::write(&data, "current").unwrap();
        for (phase, count) in [(RestorePhase::Recovery, 1), (RestorePhase::Exchange, 2)] {
            assert!(restore_with(
                &target,
                &e,
                time(1),
                ok,
                |p| {
                    if p == phase {
                        Err("injected".into())
                    } else {
                        Ok(())
                    }
                },
                || {},
                &RestoreOps::NATIVE
            )
            .is_err());
            assert_eq!(fs::read(&data).unwrap(), b"current");
            assert_eq!(load(&target).unwrap().1.len(), count);
        }
        let store = target.store(false).unwrap().unwrap();
        let archive = bundle_path(&store, e.receipt.manifest.snapshot_id).join(e.name());
        let original = fs::read(&archive).unwrap();
        fs::rename(&archive, root.path().join("former")).unwrap();
        fs::write(&archive, &original).unwrap();
        assert!(delete(&target, &e, ok).is_err());
        assert!(restore(&target, &e, time(2), ok).is_err());
        let fresh_entry = load(&target)
            .unwrap()
            .1
            .into_iter()
            .find(|r| r.kind() == Kind::Manual)
            .unwrap();
        let mut damaged = original;
        damaged[0] = 0;
        fs::write(&archive, damaged).unwrap();
        let corrupt = load(&target)
            .unwrap()
            .1
            .into_iter()
            .find(|r| r.kind() == Kind::Manual)
            .unwrap();
        assert!(restore(&target, &corrupt, time(2), ok).is_err());
        let old_live = root.path().join("old");
        fs::rename(&live, &old_live).unwrap();
        fs::create_dir(&live).unwrap();
        fs::copy(old_live.join("server.json"), live.join("server.json")).unwrap();
        assert!(delete(&target, &fresh_entry, ok).is_err());
        assert!(!data.exists());
        assert_eq!(fs::read(old_live.join("state")).unwrap(), b"current");
    }

    #[test]
    fn automatic_clock_and_expiry_are_independent_and_never_prune_on_failure() {
        let (root, live) = fixture();
        let t = Target::open(root.path(), "alpha").unwrap();
        maintain(&t, time(0), ok, || panic!("off")).unwrap();
        assert!(!root.path().join(manager::BACKUP_STORE).exists());
        let off = Policy::default();
        let daily = Policy { days: 1, keep: 0 };
        save_policy(&t, off, daily, ok).unwrap();
        assert!(load(&t).unwrap().1.is_empty());
        let n = std::cell::Cell::new(0);
        let published = || n.set(n.get() + 1);
        maintain(&t, time(0), ok, published).unwrap();
        maintain(&t, time(0) + Duration::from_secs(60), ok, published).unwrap();
        create(&t, time(2), ok).unwrap();
        maintain(&t, time(3), ok, published).unwrap();
        assert_eq!(n.get(), 2);
        let retention = Policy { days: 1, keep: 1 };
        save_policy(&t, daily, retention, ok).unwrap();
        assert_eq!(load(&t).unwrap().1.len(), 3);
        std::os::unix::fs::symlink(root.path(), live.join("unsafe")).unwrap();
        assert!(maintain(&t, time(6), ok, published).is_err());
        assert_eq!(load(&t).unwrap().1.len(), 3);
        fs::remove_file(live.join("unsafe")).unwrap();
        let only_retention = Policy { days: 0, keep: 1 };
        save_policy(&t, retention, only_retention, ok).unwrap();
        let dir = root.path().join(manager::BACKUP_STORE).join("alpha");
        fs::write(dir.join("not-managed.mrpack"), "foreign").unwrap();
        let world = live.join("backups");
        fs::create_dir(&world).unwrap();
        fs::write(world.join("world.zip"), "world track").unwrap();
        maintain(&t, time(6), ok, published).unwrap();
        assert_eq!(load(&t).unwrap().1.len(), 1);
        assert_eq!(n.get(), 2);
        assert!(dir.join("not-managed.mrpack").exists() && world.join("world.zip").exists());
    }

    #[test]
    fn unsafe_tree_and_cancelled_admissions_do_not_publish() {
        let (root, live) = fixture();
        let t = Target::open(root.path(), "alpha").unwrap();
        let fail = || Err("cancelled".into());
        assert!(create(&t, time(0), fail).is_err());
        assert!(!root.path().join(manager::BACKUP_STORE).exists());
        let unrelated = root.path().join(manager::BACKUP_STORE);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&unrelated)
            .unwrap();
        fs::write(unrelated.join("unmanaged"), b"unrelated files").unwrap();
        assert!(create(&t, time(0), ok).is_err());
        assert_eq!(fs::read_dir(&unrelated).unwrap().count(), 1);
        fs::remove_file(unrelated.join("unmanaged")).unwrap();
        fs::remove_dir(unrelated).unwrap();
        let input = live.join("fixture.txt");
        fs::write(&input, "fixture").unwrap();
        let other = root.path().join("other.txt");
        fs::hard_link(&input, &other).unwrap();
        assert!(create(&t, time(0), ok).is_err());
        fs::remove_file(other).unwrap();
        fs::write(live.join("Fixture.txt"), "case collision").unwrap();
        assert!(create(&t, time(0), ok).is_err());
        assert!(load(&t).unwrap().1.is_empty());
    }

    #[test]
    fn managed_archive_requires_exact_server_and_explicit_registration() {
        let (root, live) = fixture();
        let alpha = Target::open(root.path(), "alpha").unwrap();
        create(&alpha, time(0), ok).unwrap();
        let archive = load(&alpha).unwrap().1.remove(0);
        let alpha_store = alpha.store(false).unwrap().unwrap();
        let alpha_bundle = bundle_path(&alpha_store, archive.receipt.manifest.snapshot_id);
        let beta = root.path().join("beta");
        fs::create_dir(&beta).unwrap();
        let raw = fs::read_to_string(live.join("server.json"))
            .unwrap()
            .replace("\"alpha\"", "\"beta\"");
        fs::write(beta.join("server.json"), &raw).unwrap();
        let beta = Target::open(root.path(), "beta").unwrap();
        assert!(restore(&beta, &archive, time(1), ok).is_err());
        let beta_store = beta.store(true).unwrap().unwrap();
        let bundle = bundle_path(&beta_store, archive.receipt.manifest.snapshot_id);
        fs::DirBuilder::new().mode(0o700).create(&bundle).unwrap();
        for name in [archive.name(), RECEIPT.into()] {
            fs::copy(alpha_bundle.join(&name), bundle.join(name)).unwrap();
        }
        assert!(load(&beta).unwrap().1.is_empty());
        assert!(restore(&beta, &archive, time(1), ok).is_err());
        assert_eq!(
            fs::read_to_string(beta.live.path().join("server.json")).unwrap(),
            raw
        );
        assert!(!beta.live.path().join("backups").exists());
    }
}
