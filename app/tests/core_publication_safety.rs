//! Linux filesystem counterexamples for the proposed core-switch commit.
//! PASS means the stated limitation was reproduced, NOT migration support.
//! All roots, metadata, worlds and "foreign" replacements are synthetic TempDirs.
//! No production controller, network, JVM, resolver or installer is invoked.
#![cfg(target_os = "linux")]

use mc_server_manager_lib::services::{
    server::{
        manager::{self, ServerMeta},
        process::ProcessManager,
        runtime,
    },
    settings::Settings,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::CString,
    fs::{self, File},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

struct Fixture {
    _root: tempfile::TempDir,
    settings: Settings,
    live: PathBuf,
    stage: tempfile::TempDir,
    old: ServerMeta,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: root.path().join("servers").to_string_lossy().into(),
            ..Settings::default()
        };
        let live = settings.server_folder("synthetic");
        fs::create_dir_all(&live).unwrap();
        let value = serde_json::json!({
            "id":"synthetic","name":"Original fixture","core":"paper","mc_version":"1.21.1",
            "loader_version":null,"java":21,"jar":"original.jar","min_ram":512,"max_ram":1024,
            "created_at":"fixture","is_proxy":false,"extension":{"retained":true}
        });
        fs::write(
            live.join("server.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        for (name, bytes) in [
            ("world/region/r.0.0.mca", "synthetic region"),
            ("world_nether/DIM-1/marker", "synthetic dimension"),
            ("config/user.yml", "user-config"),
            ("mods/user.jar", "user-mod"),
            ("plugins/user.jar", "user-plugin"),
            ("server.properties", "level-name=world\n"),
            ("eula.txt", "eula=false\n"),
            ("original.jar", "old synthetic runtime"),
            ("unknown-user-file", "keep"),
        ] {
            let path = live.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        // Isolated synthetic preparer output. This is not a valid server JAR,
        // and no test claims to run or validate a Minecraft installation.
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        fs::write(stage.path().join("candidate.jar"), b"fake preparer bytes").unwrap();
        let old = manager::find_server(&settings, "synthetic").unwrap();
        Self {
            _root: root,
            settings,
            live,
            stage,
            old,
        }
    }
    fn next(&self) -> ServerMeta {
        let mut next = self.old.clone();
        next.core = "purpur".into();
        next.jar = "candidate.jar".into();
        next
    }
    fn replacement(&self) -> Vec<u8> {
        let mut value = serde_json::to_value(&self.old).unwrap();
        value["name"] = "Externally edited fixture".into();
        value["mc_version"] = "1.21.4".into();
        value["extension"] = serde_json::json!({"external":true});
        serde_json::to_vec(&value).unwrap()
    }
    fn pending(&self) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new_in(self.stage.path()).unwrap();
        file.write_all(&serde_json::to_vec(&self.next()).unwrap())
            .unwrap();
        file.as_file().sync_all().unwrap();
        file
    }
}

// Contents, inode identity, permissions and names of protected fixture files;
// intentionally exclude only server.json, whose publication is under test.
fn protected(root: &Path) -> BTreeMap<PathBuf, (u64, u64, u32, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u64, u64, u32, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            assert!(!meta.is_symlink());
            if meta.is_dir() {
                walk(root, &path, out);
            } else if path != root.join("server.json") {
                out.insert(
                    path.strip_prefix(root).unwrap().into(),
                    (
                        meta.dev(),
                        meta.ino(),
                        meta.mode(),
                        format!("{:x}", Sha256::digest(fs::read(path).unwrap())),
                    ),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[tokio::test]
async fn existing_metadata_save_is_not_conditional_even_under_stopped_reservation() {
    let f = Fixture::new();
    let pm = ProcessManager::default();
    let lease = runtime::reserve(&pm, &f.settings, "synthetic", true)
        .await
        .unwrap();
    assert!(pm.busy("synthetic"));
    let original = fs::read(f.live.join("server.json")).unwrap();
    let inventory = protected(&f.live);
    // Confirmation/last validation read the original file. A different writer
    // does not participate in the ProcessManager's in-memory reservation.
    assert_eq!(fs::read(f.live.join("server.json")).unwrap(), original);
    fs::write(f.live.join("server.json"), f.replacement()).unwrap();
    manager::save_meta(&f.live, &f.next()).unwrap(); // actual production helper
    let reopened = manager::find_server(&f.settings, "synthetic").unwrap();
    assert_eq!(reopened.core, "purpur");
    assert_eq!(
        reopened.name, "Original fixture",
        "the external typed-field edit was overwritten"
    );
    assert_eq!(reopened.mc_version, "1.21.1");
    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(f.live.join("server.json")).unwrap()).unwrap();
    assert_eq!(
        raw["extension"]["external"], true,
        "unknown-field merging is not a typed-field CAS"
    );
    assert_eq!(protected(&f.live), inventory);
    drop(lease);
    assert!(!pm.busy("synthetic"));
    eprintln!("COUNTEREXAMPLE actual save_meta: reservation excludes app operations, not external metadata replacement");
}

#[test]
fn tempfile_atomic_replace_has_no_expected_destination_identity_argument() {
    let f = Fixture::new();
    let inventory = protected(&f.live);
    let path = f.live.join("server.json");
    let mut pinned = File::open(&path).unwrap();
    let pinned_id = (
        pinned.metadata().unwrap().dev(),
        pinned.metadata().unwrap().ino(),
    );
    let original = fs::read(&path).unwrap();
    let prepared = f.pending();
    // This is the last exact hash/inode validation, immediately before the
    // injected writer wins the pathname. No polling or timing-dependent race.
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        (
            fs::metadata(&path).unwrap().dev(),
            fs::metadata(&path).unwrap().ino()
        ),
        pinned_id
    );
    let mut external = tempfile::NamedTempFile::new_in(&f.live).unwrap();
    external.write_all(&f.replacement()).unwrap();
    external.persist(&path).unwrap();
    assert_ne!(fs::metadata(&path).unwrap().ino(), pinned_id.1);
    prepared.persist(&path).unwrap(); // same primitive used by save_meta
    let mut pinned_bytes = Vec::new();
    pinned.read_to_end(&mut pinned_bytes).unwrap();
    assert_eq!(
        pinned_bytes, original,
        "an old handle pins the object, not its directory name"
    );
    assert_eq!(manager::load_meta(&f.live).unwrap().core, "purpur");
    assert_eq!(
        manager::load_meta(&f.live).unwrap().name,
        "Original fixture"
    );
    assert_eq!(protected(&f.live), inventory);
    eprintln!("COUNTEREXAMPLE synced temp + inode/hash recheck + atomic persist: late destination replacement is still clobbered");
}

#[test]
fn no_clobber_publication_preserves_existing_metadata_but_cannot_switch_it() {
    let f = Fixture::new();
    let raw = fs::read(f.live.join("server.json")).unwrap();
    let inventory = protected(&f.live);
    let error = f
        .pending()
        .persist_noclobber(f.live.join("server.json"))
        .unwrap_err();
    assert_eq!(error.error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(f.live.join("server.json")).unwrap(), raw);
    assert_eq!(manager::load_meta(&f.live).unwrap().core, "paper");
    assert_eq!(protected(&f.live), inventory);
    eprintln!("COUNTEREXAMPLE no-clobber: safe refusal is not an existing-server core change");
}

#[test]
fn descriptor_relative_exchange_is_not_compare_and_swap_or_fail_before_commit() {
    let f = Fixture::new();
    let inventory = protected(&f.live);
    let live = File::open(&f.live).unwrap();
    let staging = File::open(f.stage.path()).unwrap();
    let candidate = CString::new("pending.json").unwrap();
    let metadata = CString::new("server.json").unwrap();
    fs::write(
        f.stage.path().join("pending.json"),
        serde_json::to_vec(&f.next()).unwrap(),
    )
    .unwrap();
    let original = fs::read(f.live.join("server.json")).unwrap();
    assert_eq!(manager::load_meta(&f.live).unwrap().core, "paper");
    let replacement = f.replacement();
    fs::write(f.live.join("server.json"), &replacement).unwrap();
    // SAFETY: live directory handles and NUL-terminated relative leaf names.
    let rc = unsafe {
        libc::renameat2(
            staging.as_raw_fd(),
            candidate.as_ptr(),
            live.as_raw_fd(),
            metadata.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    assert_eq!(rc, 0, "{}", io::Error::last_os_error());
    assert_eq!(manager::load_meta(&f.live).unwrap().core, "purpur");
    let exchanged = fs::read(f.stage.path().join("pending.json")).unwrap();
    assert_ne!(
        exchanged, original,
        "staleness is only discovered AFTER changing the active pathname"
    );
    assert_eq!(
        exchanged, replacement,
        "exchange retained bytes but moved an unverified metadata file"
    );
    assert_eq!(protected(&f.live), inventory);
    eprintln!("COUNTEREXAMPLE renameat2 EXCHANGE: pinned parent descriptors do not condition replacement on an expected target inode/hash");
}

#[tokio::test]
async fn path_based_save_can_target_a_replacement_directory_despite_a_live_lease() {
    let f = Fixture::new();
    let pm = ProcessManager::default();
    let lease = runtime::reserve(&pm, &f.settings, "synthetic", true)
        .await
        .unwrap();
    let retired = f._root.path().join("retired-synthetic");
    let original = fs::read(f.live.join("server.json")).unwrap();
    let old_inventory = protected(&f.live);
    fs::rename(&f.live, &retired).unwrap();
    fs::create_dir(&f.live).unwrap();
    fs::write(f.live.join("server.json"), f.replacement()).unwrap();
    fs::write(f.live.join("foreign-canary"), b"foreign synthetic data").unwrap();
    let replacement_inventory = protected(&f.live);
    assert!(runtime::reserve(&pm, &f.settings, "synthetic", true)
        .await
        .is_err());
    manager::save_meta(&f.live, &f.next()).unwrap(); // production helper takes a path, not the lease
    assert_eq!(manager::load_meta(&f.live).unwrap().core, "purpur");
    assert_eq!(fs::read(retired.join("server.json")).unwrap(), original);
    assert_eq!(protected(&retired), old_inventory);
    assert_eq!(protected(&f.live), replacement_inventory);
    drop(lease);
    assert!(!pm.busy("synthetic"));
    eprintln!("COUNTEREXAMPLE path-only save: original leased directory is unchanged, but its replacement receives the metadata");
}

#[test]
fn injected_post_publication_sync_failure_cannot_be_reported_as_unchanged() {
    let f = Fixture::new();
    let inventory = protected(&f.live);
    let prior = fs::read(f.live.join("server.json")).unwrap();
    let pending = f.pending();
    let publication_then_sync = || -> io::Result<()> {
        pending
            .persist(f.live.join("server.json"))
            .map_err(|e| e.error)?;
        // Deterministic injected EIO at directory-fsync boundary, NOT a real
        // device/power-loss experiment and NOT a production migration service.
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    assert!(publication_then_sync().is_err());
    assert_ne!(fs::read(f.live.join("server.json")).unwrap(), prior);
    let reopened = manager::find_server(&f.settings, "synthetic").unwrap();
    assert_eq!(
        reopened.core, "purpur",
        "a generic Err is not evidence of fail-before-commit"
    );
    assert_eq!(protected(&f.live), inventory);
    eprintln!("COUNTEREXAMPLE injected post-rename sync error: visible commit already happened; actual power-loss durability is NOT tested");
}
