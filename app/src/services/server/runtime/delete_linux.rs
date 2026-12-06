//! Ordinary Server Delete, not the backup subsystem's owned-inventory cleanup.
//! Links are unlinked (never followed), and unknown names are normal content.
use super::{manager, ExactDirectory, ServerMeta, Settings};
use crate::services::server::backups::mount_id;
use std::{
    fs::{self, File, OpenOptions, ReadDir},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    dev: u64,
    ino: u64,
    kind: u32,
}
impl Identity {
    fn of(file: &File) -> io::Result<Self> {
        let m = file.metadata()?;
        if m.ino() == 0 {
            return Err(io::Error::other("Missing entry identity"));
        }
        Ok(Self {
            dev: m.dev(),
            ino: m.ino(),
            kind: m.mode() & libc::S_IFMT,
        })
    }
}

fn fd_path(file: &File) -> PathBuf {
    Path::new("/proc/self/fd").join(file.as_raw_fd().to_string())
}

fn check_mount(
    file: &File,
    expected: u64,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> io::Result<()> {
    if mount(file)? != expected {
        return Err(io::Error::other(
            "Refusing to delete across a mount boundary",
        ));
    }
    Ok(())
}

fn open_entry(
    path: &Path,
    expected_mount: u64,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> io::Result<(File, Identity)> {
    // O_PATH pins the name's object for identity/mount checks without opening
    // it for data access, even for a bind-mounted leaf, symlink, FIFO or device.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    check_mount(&file, expected_mount, mount)?;
    let identity = Identity::of(&file)?;
    Ok((file, identity))
}

fn check_name(
    path: &Path,
    expected: Identity,
    expected_mount: u64,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> io::Result<()> {
    if open_entry(path, expected_mount, mount)?.1 != expected {
        return Err(io::Error::other("Server entry changed; retry"));
    }
    Ok(())
}

pub(super) fn recheck(
    target: &ExactDirectory,
    settings: &Settings,
    id: &str,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> Result<u64, String> {
    let fresh = target.reopen(settings, id)?;
    let check = || -> io::Result<u64> {
        let base = target.base.handle();
        let leaf = target.leaf.handle();
        let expected = mount(base)?;
        for file in [leaf, fresh.base.handle(), fresh.leaf.handle()] {
            check_mount(file, expected, mount)?;
        }
        // Check the exact name we will later unlink, relative to the pinned
        // base. Device/inode equality alone can miss a same-device bind.
        check_name(
            &fd_path(base).join(id),
            Identity::of(leaf)?,
            expected,
            mount,
        )?;
        Ok(expected)
    };
    check().map_err(|e| e.to_string())
}

pub(super) fn read_meta(target: &ExactDirectory) -> io::Result<Option<ServerMeta>> {
    let expected = mount_id(target.base.handle())?;
    let leaf = target.leaf.handle();
    check_mount(leaf, expected, &mount_id)?;
    let path = manager::meta_path(&fd_path(leaf));
    let (entry, key) = match open_entry(&path, expected, &mount_id) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if key.kind != libc::S_IFREG {
        return Ok(None);
    }
    // Read through the checked file handle, not a second pathname lookup.
    let meta = fs::read_to_string(fd_path(&entry))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    check_name(&path, key, expected, &mount_id)?;
    Ok(meta)
}

#[derive(Clone, Copy)]
enum Pass {
    Preflight,
    Remove,
}

struct Frame {
    dir: File,
    entries: ReadDir,
    // Path through the still-pinned parent, and the checked child identity.
    name: Option<(PathBuf, Identity)>,
}
impl Frame {
    fn new(dir: File, name: Option<(PathBuf, Identity)>) -> io::Result<Self> {
        let entries = fs::read_dir(fd_path(&dir))?;
        Ok(Self { dir, entries, name })
    }
}

fn walk(
    root: &File,
    expected: u64,
    mount: &impl Fn(&File) -> io::Result<u64>,
    pass: Pass,
) -> io::Result<()> {
    check_mount(root, expected, mount)?;
    // Iterative DFS keeps the stack/handles proportional to depth, not total
    // entries. Any open/enumeration error aborts; no pathname-recursive fallback.
    let mut parents = Vec::new();
    let mut frame = Frame::new(root.try_clone()?, None)?;
    loop {
        if let Some(entry) = frame.entries.next() {
            let path = fd_path(&frame.dir).join(entry?.file_name());
            let (child, key) = open_entry(&path, expected, mount)?;
            if matches!(pass, Pass::Remove) {
                check_name(&path, key, expected, mount)?;
            }
            if key.kind == libc::S_IFDIR {
                // Enumerate the verified handle, not the mutable child name.
                let next = Frame::new(child, Some((path, key)))?;
                parents.push(std::mem::replace(&mut frame, next));
            } else if matches!(pass, Pass::Remove) {
                fs::remove_file(path)?;
            }
        } else {
            if let (Pass::Remove, Some((path, key))) = (pass, &frame.name) {
                check_name(path, *key, expected, mount)?;
                fs::remove_dir(path)?;
            }
            let Some(parent) = parents.pop() else {
                return Ok(());
            };
            frame = parent;
        }
    }
}

pub(super) fn remove_with(
    target: &ExactDirectory,
    settings: &Settings,
    id: &str,
    mount: &impl Fn(&File) -> io::Result<u64>,
) -> Result<(), String> {
    let expected = recheck(target, settings, id, mount)?;
    let leaf = target.leaf.handle();
    // Finish a read-only scan before making the first change. The destructive
    // pass checks mounts again; the first scan is not a filesystem snapshot.
    walk(leaf, expected, mount, Pass::Preflight).map_err(|e| e.to_string())?;
    recheck(target, settings, id, mount)?;
    walk(leaf, expected, mount, Pass::Remove).map_err(|e| e.to_string())?;
    recheck(target, settings, id, mount)?;
    fs::remove_dir(fd_path(target.base.handle()).join(id)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, os::unix::fs::symlink};

    struct Fixture {
        root: tempfile::TempDir,
        settings: Settings,
        target: ExactDirectory,
        leaf: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let base = root.path().join("servers");
            let leaf = base.join("alpha");
            fs::create_dir_all(&leaf).unwrap();
            let settings = Settings {
                servers_dir: base.to_str().unwrap().into(),
                ..Settings::default()
            };
            let target = ExactDirectory::open(&settings, "alpha").unwrap();
            Self {
                root,
                settings,
                target,
                leaf,
            }
        }

        fn remove(&self, mount: &impl Fn(&File) -> io::Result<u64>) -> Result<(), String> {
            remove_with(&self.target, &self.settings, "alpha", mount)
        }
    }

    #[test]
    fn delete_nested_same_device_mount_leaves_tree_and_siblings_untouched() {
        let f = Fixture::new();
        let foreign = f.leaf.join("world/deep/mounted");
        let sibling = f.leaf.join("ordinary");
        fs::create_dir_all(&foreign).unwrap();
        fs::create_dir(&sibling).unwrap();
        let paths = [
            foreign.join("foreign-region"),
            sibling.join("ordinary-region"),
            f.leaf.join("root-data"),
        ];
        for (p, value) in paths.iter().zip(["foreign", "sibling", "root"]) {
            fs::write(p, value).unwrap();
        }
        let foreign_key = Identity::of(&File::open(&foreign).unwrap()).unwrap();
        let data_key = Identity::of(&File::open(&paths[0]).unwrap()).unwrap();
        let leaf_key = Identity::of(f.target.leaf.handle()).unwrap();
        assert_eq!(foreign_key.dev, leaf_key.dev);
        let err = f
            .remove(&|file| {
                let key = Identity::of(file)?;
                assert!(key != data_key, "traversed the foreign tree");
                Ok(if key == foreign_key { 2 } else { 1 })
            })
            .unwrap_err();
        assert!(err.contains("mount boundary"), "{err}");
        for (p, value) in paths.iter().zip(["foreign", "sibling", "root"]) {
            assert_eq!(fs::read_to_string(p).unwrap(), value);
        }
    }

    #[test]
    fn delete_rechecks_nested_mount_during_destructive_pass() {
        let f = Fixture::new();
        let foreign = f.leaf.join("world/mounted");
        fs::create_dir_all(&foreign).unwrap();
        let data = foreign.join("foreign-region");
        fs::write(&data, "keep").unwrap();
        let foreign_key = Identity::of(&File::open(&foreign).unwrap()).unwrap();
        let visits = Cell::new(0);
        let err = f
            .remove(&|file| {
                if Identity::of(file)? == foreign_key {
                    visits.set(visits.get() + 1);
                    if visits.get() > 1 {
                        return Ok(2);
                    }
                }
                Ok(1)
            })
            .unwrap_err();
        assert_eq!(visits.get(), 2);
        assert!(err.contains("mount boundary"), "{err}");
        assert_eq!(fs::read_to_string(&data).unwrap(), "keep");
    }

    #[test]
    fn delete_refuses_mounted_leaf_before_inspecting_children() {
        let f = Fixture::new();
        let data = f.leaf.join("foreign-region");
        fs::write(&data, "keep").unwrap();
        let file_key = Identity::of(&File::open(&data).unwrap()).unwrap();
        let leaf_key = Identity::of(f.target.leaf.handle()).unwrap();
        let err = f
            .remove(&|file| {
                let key = Identity::of(file)?;
                assert!(key != file_key, "traversed the foreign server");
                Ok(if key == leaf_key { 2 } else { 1 })
            })
            .unwrap_err();
        assert!(err.contains("mount boundary"), "{err}");
        assert_eq!(fs::read_to_string(&data).unwrap(), "keep");
    }

    #[test]
    fn delete_refuses_file_mount_and_fails_closed_on_unreadable_mount_id() {
        let f = Fixture::new();
        let file = f.leaf.join("mounted-file");
        let sibling = f.leaf.join("ordinary");
        fs::write(&file, "keep").unwrap();
        fs::write(&sibling, "ordinary").unwrap();
        let key = Identity::of(&File::open(&file).unwrap()).unwrap();
        for unreadable in [false, true] {
            let err = f
                .remove(&|file| {
                    if Identity::of(file)? == key {
                        if unreadable {
                            Err(io::Error::other("injected missing mount ID"))
                        } else {
                            Ok(2)
                        }
                    } else {
                        Ok(1)
                    }
                })
                .unwrap_err();
            let expected = if unreadable {
                "missing mount ID"
            } else {
                "mount boundary"
            };
            assert!(err.contains(expected), "{err}");
            assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
            assert_eq!(fs::read_to_string(&sibling).unwrap(), "ordinary");
        }
    }

    #[test]
    fn delete_same_mount_unlinks_symlinks_without_touching_targets() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let f = Fixture::new();
        let outside = f.root.path().join("other");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("data"), "keep").unwrap();
        let world = f.leaf.join("world/deep");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join(OsStr::from_bytes(b"data-\xff")), "normal").unwrap();
        symlink(&outside, world.join("directory-link")).unwrap();
        symlink(outside.join("data"), world.join("file-link")).unwrap();
        symlink(outside.join("missing"), f.leaf.join("dangling")).unwrap();
        f.remove(&mount_id).unwrap();
        assert!(!f.leaf.exists());
        assert_eq!(fs::read_to_string(outside.join("data")).unwrap(), "keep");
    }
}
