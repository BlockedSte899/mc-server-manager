use super::*;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    time::{Duration, SystemTime},
};

const SCOPE_FIELD: &str = "auto_backup_scope";
pub(crate) const AUTO_TARGET_CHANGED: &str =
    "Backup or server folder changed; refresh and try again";

/// Deliberately independent of the general ServerMeta writer, which preserves
/// extension fields. A missing field is the one and only legacy default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    content = "worlds",
    rename_all = "lowercase",
    deny_unknown_fields
)]
pub enum BackupScope {
    #[default]
    All,
    Selected(BTreeSet<String>),
}

fn metadata_bytes(root: &Path) -> Result<Vec<u8>, String> {
    PolicyDirectory::open(root, None)?.read()
}

/// Unix metadata reads and both names of the atomic rename are relative to
/// the very same authenticated directory descriptor, not to its old pathname.
struct PolicyDirectory<'a> {
    configured: &'a Path,
    #[cfg(not(target_os = "linux"))]
    canonical: PathBuf,
    directory: DirectoryId,
}
impl<'a> PolicyDirectory<'a> {
    fn open(configured: &'a Path, expected: Option<&DirectoryId>) -> Result<Self, String> {
        let directory = auto_directory(configured)?;
        if expected.is_some_and(|id| *id != directory) {
            return Err(AUTO_TARGET_CHANGED.into());
        }
        let canonical = canonical_root(configured)?;
        if auto_directory(&canonical)? != directory {
            return Err(AUTO_TARGET_CHANGED.into());
        }
        Ok(Self {
            configured,
            #[cfg(not(target_os = "linux"))]
            canonical,
            directory,
        })
    }

    fn fresh(&self) -> Result<(), String> {
        if auto_directory(self.configured).is_ok_and(|d| d == self.directory) {
            Ok(())
        } else {
            Err(AUTO_TARGET_CHANGED.into())
        }
    }

    fn world_root(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        return self.directory.fd_path();
        #[cfg(not(target_os = "linux"))]
        return self.canonical.clone();
    }

    #[cfg(unix)]
    fn open_leaf(&self, name: &std::ffi::CStr, flags: libc::c_int) -> std::io::Result<fs::File> {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: live dir fd, NUL-terminated single component, and a mode
        // supplied for O_CREAT. On success the returned descriptor is owned.
        let fd = unsafe {
            libc::openat(
                self.directory.handle().as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600 as libc::mode_t,
            )
        };
        if fd < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(unsafe { fs::File::from_raw_fd(fd) })
        }
    }

    fn read(&self) -> Result<Vec<u8>, String> {
        #[cfg(unix)]
        let file = self.open_leaf(c"server.json", libc::O_RDONLY | libc::O_NONBLOCK);
        #[cfg(not(unix))]
        let file = {
            self.fresh()?;
            fs::File::open(files::resolve(&self.canonical, "server.json")?)
        };
        let mut file = file.map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Cannot read server metadata".into());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        Ok(bytes)
    }

    #[cfg(unix)]
    fn replace(
        &self,
        bytes: &[u8],
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        use std::{ffi::CString, os::fd::AsRawFd, os::unix::fs::MetadataExt};

        struct Temp<'a, 'b> {
            dir: &'a PolicyDirectory<'b>,
            name: CString,
            file: fs::File,
            published: bool,
        }
        impl Temp<'_, '_> {
            fn same_file(&self) -> bool {
                let identity = |m: &fs::Metadata| (m.dev(), m.ino());
                let actual = self
                    .dir
                    .open_leaf(&self.name, libc::O_RDONLY | libc::O_NONBLOCK)
                    .and_then(|f| f.metadata());
                matches!((self.file.metadata(), actual), (Ok(a), Ok(b)) if identity(&a) == identity(&b))
            }
        }
        impl Drop for Temp<'_, '_> {
            fn drop(&mut self) {
                if !self.published && self.same_file() {
                    // SAFETY: both the descriptor and component remain live.
                    unsafe {
                        libc::unlinkat(
                            self.dir.directory.handle().as_raw_fd(),
                            self.name.as_ptr(),
                            0,
                        );
                    }
                }
            }
        }
        let name = CString::new(format!(".new-job-world-policy-{}", uuid::Uuid::new_v4()))
            .map_err(|e| e.to_string())?;
        let file = self
            .open_leaf(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .map_err(|e| e.to_string())?;
        let mut temp = Temp {
            dir: self,
            name,
            file,
            published: false,
        };
        temp.file
            .write_all(bytes)
            .and_then(|_| temp.file.sync_all())
            .map_err(|e| e.to_string())?;
        check()?;
        if !temp.same_file() {
            return Err(AUTO_TARGET_CHANGED.into());
        }
        let fd = self.directory.handle().as_raw_fd();
        // SAFETY: the same live dir fd anchors both NUL-terminated names.
        if unsafe { libc::renameat(fd, temp.name.as_ptr(), fd, c"server.json".as_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        temp.published = true;
        Ok(())
    }

    #[cfg(not(unix))]
    fn replace(
        &self,
        bytes: &[u8],
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut file =
            tempfile::NamedTempFile::new_in(&self.canonical).map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        check()?;
        file.persist(self.canonical.join("server.json"))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn scope_from(bytes: &[u8]) -> Result<BackupScope, String> {
    #[derive(Deserialize)]
    struct ScopeField {
        #[serde(default)]
        auto_backup_scope: BackupScope,
    }
    // Derived structs also accept JSON sequences; server metadata must be an
    // object. Parse the extension directly so missing (default) is distinct
    // from explicit null and duplicate scope keys cannot collapse.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err("Cannot read server metadata".into());
    }
    let ScopeField {
        auto_backup_scope: scope,
    } = serde_json::from_slice(bytes).map_err(|_| "Invalid automatic backup scope".to_string())?;
    if let BackupScope::Selected(names) = &scope {
        for name in names {
            files::validate_name(name)?;
        }
    }
    Ok(scope)
}

pub fn load_auto_scope(root: &Path) -> Result<BackupScope, String> {
    scope_from(&metadata_bytes(root)?)
}

pub(crate) fn load_auto_policy(
    root: &Path,
) -> Result<(DirectoryId, super::super::manager::ServerMeta, BackupScope), String> {
    let root = PolicyDirectory::open(root, None)?;
    let (meta, scope) = auto_policy_snapshot(|| root.read())?;
    root.fresh()?;
    Ok((root.directory, meta, scope))
}

fn auto_policy_snapshot(
    read: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<(super::super::manager::ServerMeta, BackupScope), String> {
    // An atomic Save may replace the path as soon as we open it. Deserialize
    // typed metadata from the raw snapshot: a Value would hide duplicate keys.
    parse_policy(&read()?)
}
fn parse_policy(
    snapshot: &[u8],
) -> Result<(super::super::manager::ServerMeta, BackupScope), String> {
    let meta = serde_json::from_slice(snapshot).map_err(|_| "Cannot read server metadata")?;
    let scope = scope_from(snapshot)?;
    Ok((meta, scope))
}

pub fn save_auto(root: &Path, days: i64, keep: i64, scope: BackupScope) -> Result<(), String> {
    save_auto_with(root, days, keep, scope, None)
}

pub(crate) fn auto_directory(root: &Path) -> Result<DirectoryId, String> {
    let md = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !md.is_dir() || link_like(&md) {
        return Err(AUTO_TARGET_CHANGED.into());
    }
    directory_id(root, &md)
}

pub(crate) fn save_auto_checked(
    root: &Path,
    directory: &DirectoryId,
    expected_keep: i64,
    days: i64,
    keep: i64,
    scope: BackupScope,
) -> Result<(), String> {
    save_auto_with(root, days, keep, scope, Some((directory, expected_keep)))
}

fn save_auto_with(
    configured: &Path,
    days: i64,
    keep: i64,
    scope: BackupScope,
    expected: Option<(&DirectoryId, i64)>,
) -> Result<(), String> {
    let root = PolicyDirectory::open(configured, expected.map(|(directory, _)| directory))?;
    day_seconds(days)?;
    if SystemTime::now()
        .checked_sub(Duration::from_secs(day_seconds(keep)?))
        .is_none()
    {
        return Err("Invalid retention period".into());
    }
    if let BackupScope::Selected(names) = &scope {
        if names.is_empty() && days != 0 {
            return Err("Choose at least one world for automatic backup".into());
        }
        for name in names {
            valid_world(&root.world_root(), name)?;
        }
    }
    // Update only these fields. Do not reserialize ServerMeta defaults or
    // rebuild a stale typed snapshot (unknown/optional settings stay intact).
    let snapshot = root.read()?;
    if let Some((_, expected_keep)) = expected {
        if parse_policy(&snapshot)?.0.auto_backup_keep != expected_keep {
            return Err("Backup schedule changed; refresh and try again".into());
        }
    }
    let mut fresh: serde_json::Value =
        serde_json::from_slice(&snapshot).map_err(|_| "Cannot read server metadata")?;
    let fields = fresh.as_object_mut().ok_or("Cannot read server metadata")?;
    fields.insert("auto_backup_days".into(), days.into());
    fields.insert("auto_backup_keep".into(), keep.into());
    fields.insert(
        SCOPE_FIELD.into(),
        serde_json::to_value(scope).map_err(|e| e.to_string())?,
    );
    let json = serde_json::to_vec_pretty(&fresh).map_err(|e| e.to_string())?;
    root.fresh()?;
    root.replace(&json, || {
        if root.read()? != snapshot {
            return Err("Backup schedule changed; refresh and try again".into());
        }
        root.fresh()
    })
}

fn old_enough(now: SystemTime, last: SystemTime, interval: u64) -> bool {
    now.duration_since(last)
        .is_ok_and(|age| age.as_secs() >= interval)
}

/// Run only inside the existing stopped reservation. The clock seam controls
/// eligibility/retention (archive naming stays the normal wall-clock format).
pub(crate) fn run_auto_policy(
    root: &Path,
    days: i64,
    keep: i64,
    now: SystemTime,
    mut create: impl FnMut(&Path, &str) -> Result<String, String>,
) -> Result<(), String> {
    let scope = load_auto_scope(root)?;
    let interval = day_seconds(days)?;
    day_seconds(keep)?;
    let mut first_error = None;
    if interval > 0 {
        match scope {
            BackupScope::All => {
                // Legacy global clock, including manually renamed ZIPs.
                if newest_backup(root).is_none_or(|(_, mt)| old_enough(now, mt, interval)) {
                    let level = configured_level(root)?;
                    let items = list_checked(root, Some(&level))?;
                    let names: BTreeSet<_> = items.iter().map(|w| w.name.as_str()).collect();
                    for name in &names {
                        if parent_world(name).is_some_and(|p| names.contains(p)) {
                            continue;
                        }
                        create(root, name)?;
                    }
                }
            }
            BackupScope::Selected(names) => {
                // Configured-level fallback is enough for discovery and Save,
                // but not for the Selected clock: a markerless sibling cannot
                // supply the archive evidence that would postpone the group.
                // Defer stale or uninitialized names without changing scope.
                let recognized: BTreeSet<_> = names
                    .iter()
                    .filter(|n| valid_world(root, n).is_ok() && is_world(root, n) == Ok(true))
                    .map(String::as_str)
                    .collect();
                let mut targets: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
                // BTreeSet orders a name before its suffixed siblings. Skip
                // only a world covered by an actual target, not its descendants.
                for name in recognized {
                    if let Some(group) = parent_world(name).and_then(|p| targets.get_mut(p)) {
                        group.insert(name);
                    } else {
                        targets.insert(name, BTreeSet::new());
                    }
                }
                if !targets.is_empty() {
                    let mut newest: BTreeMap<String, SystemTime> = BTreeMap::new();
                    for archive in list_backups_checked(root)? {
                        if let Some((source, modified)) =
                            attributed_backup(root, &archive, &targets)
                        {
                            newest
                                .entry(source)
                                .and_modify(|t| *t = (*t).max(modified))
                                .or_insert(modified);
                        }
                    }
                    for target in targets.into_keys() {
                        if newest
                            .get(target)
                            .is_none_or(|&mt| old_enough(now, mt, interval))
                        {
                            if let Err(e) = create(root, target) {
                                first_error.get_or_insert(e);
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(e) = first_error {
        return Err(e);
    }
    // Same server-wide, modification-time ZIP policy, even with interval=0.
    // Selecting some worlds does not introduce another deletion rule.
    delete_old_backups_at(root, keep, now)?;
    Ok(())
}

fn parent_world(name: &str) -> Option<&str> {
    ["_nether", "_the_end"]
        .into_iter()
        .find_map(|suffix| name.strip_suffix(suffix))
}

pub(crate) fn backup_selected(
    root: &Path,
    selected: &BTreeSet<String>,
    policy: &crate::services::notify::Policy,
) -> Result<(), String> {
    let mut attempted = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut failure = None;
    for name in selected {
        // A sibling is covered only by a successful direct parent target.
        if parent_world(name).is_some_and(|p| attempted.contains(p)) {
            covered.insert(name.clone());
            continue;
        }
        match backup_notified(root, name, policy) {
            Ok(_) => {
                attempted.insert(name.clone());
            }
            Err(e) => {
                failure.get_or_insert(e);
            }
        }
    }
    match failure {
        Some(e) if attempted.is_empty() && covered.is_empty() => Err(e),
        Some(_) => Err(
            "Some world backups were created, but not all selected worlds were backed up".into(),
        ),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_auto_policy(
        root: &Path,
    ) -> Result<(super::super::super::manager::ServerMeta, BackupScope), String> {
        super::load_auto_policy(root).map(|(_, meta, scope)| (meta, scope))
    }

    #[cfg(unix)]
    #[test]
    fn policy_leaf_io_stays_on_the_admitted_handle_after_the_last_path_check() {
        let dir = tempfile::tempdir().unwrap();
        let configured = dir.path().join("alpha");
        let old = dir.path().join("old-alpha");
        fs::create_dir(&configured).unwrap();
        let snapshot = br#"{"auto_backup_keep":5,"unknown":{"x":null}}"#;
        fs::write(configured.join("server.json"), snapshot).unwrap();
        let directory = auto_directory(&configured).unwrap();
        let policy = PolicyDirectory::open(&configured, Some(&directory)).unwrap();
        let published = br#"{"auto_backup_keep":10,"unknown":{"x":null}}"#;
        policy
            .replace(published, || {
                assert_eq!(policy.read()?, snapshot);
                policy.fresh()?;
                fs::rename(&configured, &old).unwrap();
                fs::create_dir(&configured).unwrap();
                fs::write(configured.join("server.json"), snapshot).unwrap();
                Ok(())
            })
            .unwrap();
        assert_eq!(fs::read(old.join("server.json")).unwrap(), published);
        assert_eq!(policy.read().unwrap(), published);
        assert_eq!(fs::read(configured.join("server.json")).unwrap(), snapshot);
        assert_eq!(fs::read_dir(&configured).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&old).unwrap().count(), 1);
        assert!(PolicyDirectory::open(&configured, Some(&directory)).is_err());
        fs::remove_file(old.join("server.json")).unwrap();
        std::os::unix::fs::symlink(configured.join("server.json"), old.join("server.json"))
            .unwrap();
        assert!(policy.read().is_err());
    }

    #[test]
    fn backup_policy_is_projected_from_one_snapshot_across_atomic_save() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("world/region")).unwrap();
        fs::write(root.join("server.json"), serde_json::json!({
            "id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4",
            "jar":"unused.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false
        }).to_string()).unwrap();
        let (meta, scope) = load_auto_policy(root).unwrap();
        assert_eq!(
            (meta.auto_backup_days, meta.auto_backup_keep, scope),
            (0, 0, BackupScope::All)
        );
        save_auto(root, 3, 13, BackupScope::All).unwrap();
        let selected = BackupScope::Selected(BTreeSet::from(["world".into()]));
        let (meta, scope) = auto_policy_snapshot(|| {
            let old = metadata_bytes(root)?;
            save_auto(root, 7, 27, selected.clone())?;
            Ok(old)
        })
        .unwrap();
        assert_eq!(
            (meta.auto_backup_days, meta.auto_backup_keep, scope),
            (3, 13, BackupScope::All)
        );
        let (meta, scope) = load_auto_policy(root).unwrap();
        assert_eq!(
            (meta.auto_backup_days, meta.auto_backup_keep, scope),
            (7, 27, selected)
        );
        let mut invalid: serde_json::Value =
            serde_json::from_slice(&metadata_bytes(root).unwrap()).unwrap();
        invalid[SCOPE_FIELD] = serde_json::Value::Null;
        assert_eq!(
            auto_policy_snapshot(|| Ok(invalid.to_string().into_bytes())).unwrap_err(),
            "Invalid automatic backup scope"
        );
    }

    #[test]
    fn backup_policy_rejects_duplicate_and_wrong_type_controls_from_raw_json() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("server.json");
        let base = r#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"unused.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false"#;
        let valid = format!(r#"{base},"auto_backup_days":7,"auto_backup_keep":27}}"#);
        fs::write(&path, &valid).unwrap();
        let (meta, scope) = load_auto_policy(root).unwrap();
        assert_eq!(
            (meta.auto_backup_days, meta.auto_backup_keep, scope),
            (7, 27, BackupScope::All)
        );
        for (fields, expected) in [
            (
                r#""auto_backup_days":3,"auto_backup_days":7"#,
                "Cannot read server metadata",
            ),
            (
                r#""auto_backup_keep":0,"auto_backup_keep":27"#,
                "Cannot read server metadata",
            ),
            (r#""auto_backup_days":"7"#, "Cannot read server metadata"),
            (r#""auto_backup_keep":null"#, "Cannot read server metadata"),
            (
                r#""auto_backup_scope":null,"auto_backup_scope":{"mode":"all"}"#,
                "Invalid automatic backup scope",
            ),
            (
                r#""auto_backup_scope":{"mode":"all"},"auto_backup_scope":{"mode":"all"}"#,
                "Invalid automatic backup scope",
            ),
            (
                r#""auto_backup_scope":{"mode":"selected","worlds":[12]}"#,
                "Invalid automatic backup scope",
            ),
        ] {
            let raw = format!("{base},{fields}}}");
            fs::write(&path, &raw).unwrap();
            assert_eq!(load_auto_policy(root).unwrap_err(), expected, "{fields}");
            assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        }
    }

    #[test]
    fn selected_configured_sibling_defers_until_it_has_a_world_marker() {
        use std::{fs::File, io::Read};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("server.json"), "{}").unwrap();
        fs::write(root.join("server.properties"), "level-name=city_nether\n").unwrap();
        fs::create_dir_all(root.join("city/region")).unwrap();
        fs::write(root.join("city/region/fixture.mca"), b"city bytes").unwrap();
        let sibling = root.join("city_nether");
        fs::create_dir(&sibling).unwrap();
        assert!(valid_world(root, "city_nether").is_ok());
        assert!(!is_world(root, "city_nether").unwrap());
        let scope = BackupScope::Selected(BTreeSet::from(["city".into(), "city_nether".into()]));
        save_auto(root, 1, 0, scope.clone()).unwrap();

        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let hour = Duration::from_secs(3600);
        let archive = |now| {
            let mut created = Vec::new();
            run_auto_policy(root, 1, 0, now, |root, world| {
                assert_eq!(world, "city");
                let name = backup(root, world)?;
                let path = backup_dir(root).join(&name);
                // Keep the filesystem mtimes and the scheduler on the same clock.
                File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(now)
                    .unwrap();
                created.push(path);
                Ok(name)
            })
            .unwrap();
            let [path] = created.as_slice() else {
                panic!("expected exactly one due backup, got {created:?}");
            };
            zip::ZipArchive::new(File::open(path).unwrap()).unwrap()
        };
        let mut initial = archive(start);
        assert!(initial.by_name("city_nether/").unwrap().is_dir());
        assert!(initial.by_name("city_nether/region/").is_err());
        run_auto_policy(root, 1, 0, start + hour, |_, name| {
            panic!("must not re-archive {name} while the configured sibling is markerless")
        })
        .unwrap();
        assert_eq!(list_backups_checked(root).unwrap().len(), 1);
        assert_eq!(load_auto_scope(root).unwrap(), scope);

        fs::create_dir(sibling.join("region")).unwrap();
        fs::write(sibling.join("region/fixture.mca"), b"nether bytes").unwrap();
        let mut covering = archive(start + hour * 2);
        for (path, expected) in [
            ("region/fixture.mca", b"city bytes".as_slice()),
            ("city_nether/region/fixture.mca", b"nether bytes".as_slice()),
        ] {
            let mut bytes = Vec::new();
            covering
                .by_name(path)
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes, expected);
        }
        run_auto_policy(root, 1, 0, start + hour * 3, |_, name| {
            panic!("one covering archive already postpones {name}")
        })
        .unwrap();
        assert_eq!(list_backups_checked(root).unwrap().len(), 2);
        assert_eq!(load_auto_scope(root).unwrap(), scope);
    }

    #[test]
    fn selected_only_configured_placeholder_makes_no_attempt_and_keeps_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("server.json"), "{}").unwrap();
        fs::write(root.join("server.properties"), "level-name=city_nether\n").unwrap();
        fs::create_dir(root.join("city_nether")).unwrap();
        fs::create_dir_all(root.join("city/region")).unwrap(); // never fall back to All
        let scope = BackupScope::Selected(BTreeSet::from(["city_nether".into()]));
        save_auto(root, 1, 0, scope.clone()).unwrap();
        let saved = metadata_bytes(root).unwrap();
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for elapsed in [0, 3600, 86400] {
            run_auto_policy(
                root,
                1,
                0,
                start + Duration::from_secs(elapsed),
                |_, name| {
                    panic!("must not attempt to back up {name} with only a markerless selection")
                },
            )
            .unwrap();
        }
        assert!(!backup_dir(root).exists());
        assert_eq!(metadata_bytes(root).unwrap(), saved);
        assert_eq!(load_auto_scope(root).unwrap(), scope);
    }

    #[test]
    fn newly_recognized_sibling_is_due_even_after_recent_empty_dimension_archive() {
        use std::{fs::File, io::Read};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("server.json"), "{}").unwrap();
        fs::create_dir_all(root.join("city/region")).unwrap();
        let sibling = root.join("city_nether");
        fs::create_dir(&sibling).unwrap();
        assert!(valid_world(root, "city_nether").is_err());
        let empty = backup(root, "city").unwrap();
        let open =
            |name| zip::ZipArchive::new(File::open(backup_dir(root).join(name)).unwrap()).unwrap();
        assert!(open(&empty).by_name("city_nether/").unwrap().is_dir());
        // Neither unrelated contents, a file named region, nor a world under
        // another prefix is evidence for this sibling. Keep both legacy ZIPs.
        fs::write(sibling.join("readme.txt"), "not world data").unwrap();
        fs::write(sibling.join("region"), "not a directory").unwrap();
        fs::create_dir_all(root.join("city/city_nether-copy/region")).unwrap();
        let noise = backup(root, "city").unwrap();
        assert!(valid_world(root, "city_nether").is_err());
        fs::remove_file(sibling.join("region")).unwrap();
        fs::create_dir(sibling.join("region")).unwrap();
        assert!(
            valid_world(root, "city_nether").is_ok(),
            "an empty region directory is a real discovery marker"
        );
        let empty_region = backup(root, "city").unwrap();
        let groups = BTreeMap::from([("city", BTreeSet::from(["city_nether"]))]);
        assert!(attributed_backup(root, &empty, &groups).is_none());
        assert!(attributed_backup(root, &noise, &groups).is_none());
        assert!(attributed_backup(root, &empty_region, &groups).is_some());
        delete_backup(root, &empty_region).unwrap();

        fs::write(sibling.join("region/fixture.mca"), "now world data").unwrap();
        save_auto(
            root,
            1,
            0,
            BackupScope::Selected(BTreeSet::from(["city".into(), "city_nether".into()])),
        )
        .unwrap();
        let mut created = Vec::new();
        run_auto_policy(root, 1, 0, SystemTime::now(), |root, target| {
            assert_eq!(target, "city");
            let archive = backup(root, target)?;
            created.push(archive.clone());
            Ok(archive)
        })
        .unwrap();
        let [covering] = created.as_slice() else {
            panic!("unexpected new archives: {created:?}")
        };
        let renamed = rename_backup(root, covering, "renamed covering group.zip").unwrap();
        let mut bytes = String::new();
        open(&renamed)
            .by_name("city_nether/region/fixture.mca")
            .unwrap()
            .read_to_string(&mut bytes)
            .unwrap();
        assert_eq!(bytes, "now world data");
        run_auto_policy(root, 1, 0, SystemTime::now(), |_, _| {
            panic!("one covering archive is enough")
        })
        .unwrap();
        assert_eq!(list_backups_checked(root).unwrap().len(), 3);
    }

    #[test]
    fn selected_group_requires_validated_coverage_of_all_current_dimensions() {
        use std::{fs::File, io::Read};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("server.json"), "{}").unwrap();
        let world = |name: &str| {
            fs::create_dir_all(root.join(name).join("region")).unwrap();
            fs::write(root.join(name).join("region/fixture.mca"), name).unwrap();
        };
        world("city");
        backup(root, "city").unwrap();
        world("city_nether");
        backup(root, "city").unwrap();
        world("city_the_end");

        // A flat path with the right spelling and an explicit but false claim
        // for the other dimension are not a valid covering layout.
        let bogus = backup_dir(root).join("claimed group.zip");
        let mut zip = zip::ZipWriter::new(File::create(bogus).unwrap());
        zip.set_comment(
            r#"mcsm-world-layout-v1:{"source":"city","dimensions":["city_nether","city_the_end"]}"#,
        );
        let opts = zip::write::SimpleFileOptions::default();
        for name in [
            "region/fixture.mca",
            "city_nether/region/fixture.mca",
            "city_the_end",
        ] {
            zip.start_file(name, opts).unwrap();
            zip.write_all(b"fixture").unwrap();
        }
        zip.finish().unwrap();
        save_auto(
            root,
            1,
            0,
            BackupScope::Selected(BTreeSet::from([
                "city".into(),
                "city_nether".into(),
                "city_the_end".into(),
            ])),
        )
        .unwrap();

        let mut created = vec![];
        run_auto_policy(root, 1, 0, SystemTime::now(), |root, target| {
            let name = backup(root, target)?;
            created.push((target.to_owned(), name.clone()));
            Ok(name)
        })
        .unwrap();
        let [(target, archive)] = created.as_slice() else {
            panic!("expected exactly one grouped backup: {created:?}")
        };
        assert_eq!(target, "city");
        let renamed = rename_backup(root, archive, "renamed by human.zip").unwrap();
        let mut zip =
            zip::ZipArchive::new(File::open(backup_dir(root).join(renamed)).unwrap()).unwrap();
        for (path, expected) in [
            ("region/fixture.mca", "city"),
            ("city_nether/region/fixture.mca", "city_nether"),
            ("city_the_end/region/fixture.mca", "city_the_end"),
        ] {
            let mut actual = String::new();
            zip.by_name(path)
                .unwrap()
                .read_to_string(&mut actual)
                .unwrap();
            assert_eq!(actual, expected);
        }
        run_auto_policy(root, 1, 0, SystemTime::now(), |_, target| {
            panic!("renamed covering archive must postpone another backup of {target}")
        })
        .unwrap();
        assert_eq!(list_backups_checked(root).unwrap().len(), 4);
    }

    #[test]
    fn selected_schedule_is_per_source_and_patch_preserves_other_values() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let metadata = root.join("server.json");
        let fresh = serde_json::json!({ "java": 24, "schedule": [{"future": 1}], "extensions": {"native": null} });
        fs::write(&metadata, fresh.to_string()).unwrap();
        assert_eq!(load_auto_scope(root).unwrap(), BackupScope::All);
        for name in ["city", "city_nether", "survival", "unselected"] {
            fs::create_dir_all(root.join(name).join("region")).unwrap();
            fs::write(root.join(name).join("region/fixture.mca"), b"synthetic").unwrap();
        }
        let recent = backup(root, "city").unwrap();
        rename_backup(root, &recent, "survival (2024-01-01 00-00-00).zip").unwrap();
        let scope = BackupScope::Selected(BTreeSet::from([
            "city".into(),
            "city_nether".into(),
            "survival".into(),
        ]));
        save_auto(root, 1, 0, scope.clone()).unwrap();
        assert_eq!(load_auto_scope(root).unwrap(), scope);
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
        for (field, value) in fresh.as_object().unwrap() {
            assert_eq!(&saved[field], value);
        }
        assert_eq!(
            saved.as_object().unwrap().len(),
            fresh.as_object().unwrap().len() + 3
        );
        let now = SystemTime::now();
        let mut called = vec![];
        run_auto_policy(root, 1, 0, now, |_, w| {
            called.push(w.to_string());
            Ok("fixture".into())
        })
        .unwrap();
        assert_eq!(called, ["survival"]);
        called.clear();
        run_auto_policy(root, 1, 0, now + Duration::from_secs(86401), |_, w| {
            called.push(w.to_string());
            if w == "city" {
                Err("synthetic fail".into())
            } else {
                Ok("fixture".into())
            }
        })
        .unwrap_err();
        assert_eq!(called, ["city", "survival"]);
        fs::remove_dir_all(root.join("survival")).unwrap();
        fs::remove_dir_all(root.join("city")).unwrap();
        fs::remove_dir_all(root.join("city_nether")).unwrap();
        run_auto_policy(root, 1, 0, now, |_, _| panic!("no fallback to unselected")).unwrap();
        assert!(save_auto(root, 1, 0, BackupScope::Selected(BTreeSet::new())).is_err());
        assert_eq!(load_auto_scope(root).unwrap(), scope);
    }

    #[test]
    fn absent_scope_keeps_global_clock_and_retention_even_with_interval_off() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("server.json"), "{}").unwrap();
        fs::create_dir_all(backup_dir(root)).unwrap();
        fs::write(backup_dir(root).join("human rename.zip"), b"fixture").unwrap();
        let now = SystemTime::now();
        run_auto_policy(root, 1, 0, now, |_, _| panic!("legacy global clock")).unwrap();
        run_auto_policy(root, 0, 0, now + Duration::from_secs(86700), |_, _| {
            panic!("disabled")
        })
        .unwrap();
        assert_eq!(list_backups_checked(root).unwrap().len(), 1);
        run_auto_policy(root, 0, 1, now + Duration::from_secs(86700), |_, _| {
            panic!("disabled")
        })
        .unwrap();
        assert!(list_backups_checked(root).unwrap().is_empty());
        fs::write(root.join("server.json"), r#"{"auto_backup_scope": null}"#).unwrap();
        assert!(run_auto_policy(root, 1, 0, now, |_, _| panic!("malformed scope")).is_err());
    }
}
