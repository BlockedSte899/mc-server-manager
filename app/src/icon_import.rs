//! One bounded, byte-preserving import path for chooser and explicit path recovery.
use crate::services::server::worlds::{directory_id, link_like, DirectoryId};
use crate::services::server::{config, files, runtime};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const CHANGED: &str = "Server icon directory changed; reopen the configuration tab";
const EXPIRED: &str = "Icon selection expired; choose it again";

/// Opened at Config admission and retained across the entire selection and
/// reservation. Canonical spelling and matching server.json are not identity.
#[derive(Clone)]
pub(crate) struct Target {
    root: PathBuf,
    directory: DirectoryId,
}
impl Target {
    pub(crate) fn open(root: &Path) -> Result<Self, String> {
        let md = fs::symlink_metadata(root).map_err(|_| CHANGED)?;
        if !md.is_dir() || link_like(&md) {
            return Err(CHANGED.into());
        }
        Ok(Self {
            root: root.into(),
            directory: directory_id(root, &md).map_err(|_| CHANGED)?,
        })
    }

    pub(crate) fn check(&self, configured: &Path) -> Result<(), String> {
        if [configured, self.root.as_path()]
            .into_iter()
            .all(|path| Self::open(path).is_ok_and(|actual| actual.directory == self.directory))
        {
            Ok(())
        } else {
            Err(CHANGED.into())
        }
    }

    pub(crate) fn admit(
        settings: &crate::services::settings::Settings,
        id: &str,
    ) -> Result<Self, String> {
        runtime::valid_id(id)?;
        let configured = settings.server_folder(id);
        let mut target = Self::open(&configured)?;
        // Store canonical spelling for reservation comparison, but never adopt
        // the handle from resolving/checking that second path.
        target.root = settings
            .servers_dir()
            .canonicalize()
            .map_err(|_| CHANGED)?
            .join(id);
        target.check(&configured)?;
        Ok(target)
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn read(&self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
        files::validate_name(name)?;
        #[cfg(unix)]
        {
            use std::{ffi::CString, os::unix::fs::MetadataExt};
            let name = CString::new(name).map_err(|e| e.to_string())?;
            let file = match self.open_leaf(&name, libc::O_RDONLY | libc::O_NONBLOCK) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.to_string()),
            };
            let md = file.metadata().map_err(|e| e.to_string())?;
            if !md.is_file() || md.nlink() != 1 {
                return Err("Configuration requires regular files without hard links".into());
            }
            read_bounded(file, md.len(), limit).map(Some)
        }
        #[cfg(windows)]
        {
            let _pins = self.pin_path()?;
            self.check(&self.root)?;
            let path = self.root.join(name);
            if fs::symlink_metadata(path).is_ok_and(|md| link_like(&md)) {
                return Err("Configuration requires regular files".into());
            }
            config::read(&self.root, name, limit)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = limit;
            Err(CHANGED.into())
        }
    }

    pub(crate) fn check_reservation(
        &self,
        reservation: &runtime::Reservation,
    ) -> Result<(), String> {
        if reservation.directory().is_leaf(&self.root, &self.directory) {
            Ok(())
        } else {
            Err(CHANGED.into())
        }
    }

    #[cfg(unix)]
    fn open_leaf(&self, name: &std::ffi::CStr, flags: libc::c_int) -> std::io::Result<fs::File> {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: the held directory descriptor and single C string are live.
        let fd = unsafe {
            libc::openat(
                self.directory.handle().as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::mode_t,
            )
        };
        if fd < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            // SAFETY: openat returned a new owned descriptor.
            Ok(unsafe { fs::File::from_raw_fd(fd) })
        }
    }

    #[cfg(unix)]
    fn replace(&self, bytes: &[u8], check: impl Fn() -> Result<(), String>) -> Result<(), String> {
        use std::{ffi::CString, io::Write, os::fd::AsRawFd, os::unix::fs::MetadataExt};
        const LEAF: &std::ffi::CStr = c"server-icon.png";
        let read = || {
            let file = match self.open_leaf(LEAF, libc::O_RDONLY | libc::O_NONBLOCK) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.to_string()),
            };
            let md = file.metadata().map_err(|e| e.to_string())?;
            if !md.is_file() || md.nlink() != 1 || md.permissions().readonly() {
                return Err(
                    "Icon destination must be a writable regular file without hard links".into(),
                );
            }
            let bytes = read_bounded(file, md.len(), files::MAX_IMAGE_BYTES)?;
            Ok(Some((md.dev(), md.ino(), bytes)))
        };
        struct Staged<'a> {
            target: &'a Target,
            name: CString,
            file: fs::File,
            published: bool,
        }
        impl Staged<'_> {
            fn matches(&self) -> bool {
                let actual = self
                    .target
                    .open_leaf(&self.name, libc::O_RDONLY | libc::O_NONBLOCK)
                    .and_then(|f| f.metadata());
                matches!((self.file.metadata(), actual), (Ok(a), Ok(b))
                    if b.is_file() && b.nlink() == 1 && (a.dev(), a.ino()) == (b.dev(), b.ino()))
            }
        }
        impl Drop for Staged<'_> {
            fn drop(&mut self) {
                if !self.published && self.matches() {
                    // SAFETY: same live descriptor and checked temporary leaf.
                    unsafe {
                        libc::unlinkat(
                            self.target.directory.handle().as_raw_fd(),
                            self.name.as_ptr(),
                            0,
                        );
                    }
                }
            }
        }
        check()?;
        let before = read()?;
        let name = CString::new(format!(".new-job-icon-{}", uuid::Uuid::new_v4()))
            .map_err(|e| e.to_string())?;
        let file = self
            .open_leaf(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .map_err(|e| e.to_string())?;
        let mut staged = Staged {
            target: self,
            name,
            file,
            published: false,
        };
        staged.file.write_all(bytes).map_err(|e| e.to_string())?;
        staged.file.sync_all().map_err(|e| e.to_string())?;
        if before != read()? || !staged.matches() {
            return Err("Configuration changed externally; reload before saving".into());
        }
        check()?;
        let fd = self.directory.handle().as_raw_fd();
        // SAFETY: both names stay relative to the same authenticated dirfd.
        if unsafe { libc::renameat(fd, staged.name.as_ptr(), fd, LEAF.as_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        staged.published = true;
        Ok(())
    }

    #[cfg(windows)]
    fn pin_path(&self) -> Result<Vec<fs::File>, String> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_LIST_DIRECTORY: u32 = 0x1;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        // Hold non-delete-sharing handles from the volume root down to the
        // canonical server directory throughout staging and publication.
        // An attributes-only open is not a data/delete-access open and does
        // not enforce this sharing exclusion on Windows. LIST_DIRECTORY is
        // the directory equivalent of FILE_READ_DATA: it makes the no-DELETE
        // share mode effective. If an ancestor denies it, fail closed; never
        // fall back to an attributes-only "pin".
        let mut ancestors: Vec<_> = self.root.ancestors().filter(|p| p.has_root()).collect();
        ancestors.reverse();
        ancestors
            .into_iter()
            .map(|path| -> Result<fs::File, String> {
                let handle = fs::OpenOptions::new()
                    .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
                    .share_mode(0x1 | 0x2) // FILE_SHARE_READ | FILE_SHARE_WRITE
                    .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
                    .open(path)
                    .map_err(|_| CHANGED)?;
                let md = handle.metadata().map_err(|_| CHANGED)?;
                if !md.is_dir() || link_like(&md) {
                    return Err(CHANGED.into());
                }
                Ok(handle)
            })
            .collect()
    }

    #[cfg(windows)]
    fn replace(&self, bytes: &[u8], check: impl Fn() -> Result<(), String>) -> Result<(), String> {
        let _pins = self.pin_path()?;
        check()?;
        let name = "server-icon.png";
        let path = self.root.join(name);
        let read = || {
            if fs::symlink_metadata(&path).is_ok_and(|md| link_like(&md)) {
                return Err("Icon destination must be a writable regular file".into());
            }
            config::read(&self.root, name, files::MAX_IMAGE_BYTES)
        };
        let before = read()?;
        let staged = config::stage(&self.root, name, bytes)?;
        if before != read()? {
            return Err("Configuration changed externally; reload before saving".into());
        }
        check()?;
        staged.persist(path).map_err(|e| e.error.to_string())?;
        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    fn replace(&self, _: &[u8], _: impl Fn() -> Result<(), String>) -> Result<(), String> {
        Err(CHANGED.into())
    }
}

pub(crate) fn install(
    target: &Target,
    configured: &Path,
    source: &Path,
    strict: bool,
    current: impl Fn() -> bool,
) -> Result<files::DecodedImage, String> {
    target.check(configured)?;
    let md = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if !md.is_file() || link_like(&md) || md.len() > files::MAX_IMAGE_BYTES {
        return Err("Choose a bounded regular PNG file".into());
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::{fs::MetadataExt, fs::OpenOptionsExt};
        if md.nlink() != 1 {
            return Err("Hard-linked icon sources are not supported".into());
        }
        // Prevent a source swapped to a symlink/FIFO between stat and open.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(source)
            .map_err(|e| e.to_string())?;
        let actual = file.metadata().map_err(|e| e.to_string())?;
        if !actual.is_file()
            || actual.nlink() != 1
            || actual.ino() != md.ino()
            || actual.dev() != md.dev()
        {
            return Err("Icon source changed; choose it again".into());
        }
        file
    };
    #[cfg(not(unix))]
    let file = fs::File::open(source).map_err(|e| e.to_string())?;
    let bytes = read_bounded(file, md.len(), files::MAX_IMAGE_BYTES)?;
    let image = config::icon_with_policy(&bytes, strict)?;
    target.replace(&bytes, || {
        if !current() {
            return Err(EXPIRED.into());
        }
        target.check(configured)
    })?;
    Ok(config::icon_preview(image))
}

fn read_bounded(file: fs::File, len: u64, limit: u64) -> Result<Vec<u8>, String> {
    const LIMIT: &str = "Configuration file exceeds size limit";
    if len > limit {
        return Err(LIMIT.into());
    }
    let mut bytes = vec![];
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(LIMIT.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    fn windows_delete_access(path: &Path) -> std::io::Result<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .access_mode(0x0001_0000) // DELETE: probe the actual sharing exclusion.
            .share_mode(0x1 | 0x2 | 0x4) // READ | WRITE | DELETE
            .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
            .open(path)
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_hold_directories_until_handles_are_released() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("servers").join("server");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let parent = root.parent().unwrap();
        let target = Target::open(&root).unwrap();
        // Probe sharing directly, separately at each level. DELETE-open success
        // is NOT a promise that rename succeeds with a descendant handle open:
        // Target retains the leaf identity handle even outside the pin lifetime.
        for (level, path) in [("leaf", root.as_path()), ("ancestor", parent)] {
            eprintln!("Windows icon pins: {level}: baseline DELETE access");
            drop(
                windows_delete_access(path).unwrap_or_else(|error| {
                    panic!("{level}: baseline DELETE access failed: {error}")
                }),
            );
        }
        let pins = target.pin_path().unwrap();
        assert!(!pins.is_empty());
        for (level, path) in [("leaf", root.as_path()), ("ancestor", parent)] {
            eprintln!("Windows icon pins: {level}: pinned DELETE exclusion");
            let error = windows_delete_access(path).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(32), "{level}: {error}"); // SHARING_VIOLATION
                                                                            // Namespace rejection is additional coverage, not a substitute for
                                                                            // the exact sharing-violation assertion above.
            let moved = path.with_file_name("moved");
            assert!(
                fs::rename(path, &moved).is_err(),
                "{level}: pinned directory was renamed"
            );
            assert!(path.is_dir());
            assert!(!moved.exists());
        }
        drop(pins);
        // Retain the SAME Target to isolate pin release from identity release.
        for (level, path) in [("leaf", root.as_path()), ("ancestor", parent)] {
            eprintln!("Windows icon pins: {level}: released DELETE access");
            drop(windows_delete_access(path).unwrap_or_else(|error| {
                panic!("{level}: DELETE access after pin release failed: {error}")
            }));
        }
        drop(target);
        temp.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_rename_controls_without_retained_handles() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("servers").join("server");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let parent = root.parent().unwrap();
        // Independent positive namespace controls: no Target, pins, probe or
        // descendant file handles are retained during either set of renames.
        let rename_without_handles = |phase: &str| {
            for (level, path) in [("leaf", root.as_path()), ("ancestor", parent)] {
                eprintln!("Windows icon pins: {level}: closed-handle rename {phase}");
                let moved = path.with_file_name("moved");
                assert!(!moved.exists());
                fs::rename(path, &moved)
                    .unwrap_or_else(|error| panic!("{level}: rename {phase} failed: {error}"));
                fs::rename(&moved, path)
                    .unwrap_or_else(|error| panic!("{level}: restore {phase} failed: {error}"));
            }
        };
        rename_without_handles("before pin acquisition");
        {
            let target = Target::open(&root).unwrap();
            let pins = target.pin_path().unwrap();
            drop(pins);
            drop(target);
        }
        rename_without_handles("after all handles released");
        temp.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_allow_child_icon_io_while_held() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("servers").join("server");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let original = png(32, 64);
        let bytes = png(64, 64);
        assert_ne!(original, bytes);
        fs::write(root.join("server-icon.png"), &original).unwrap();
        let source = temp.path().join("source.png");
        fs::write(&source, &bytes).unwrap();
        let target = Target::open(&root).unwrap();
        let pins = target.pin_path().unwrap();
        // Separate test: a failure in the namespace/sharing tests cannot
        // short-circuit nested pins, real staging/publication and reread here.
        eprintln!("Windows icon pins: child IO: import while pins held");
        super::install(&target, &root, &source, true, || true).unwrap();
        assert_eq!(
            target
                .read("server-icon.png", files::MAX_IMAGE_BYTES)
                .unwrap(),
            Some(bytes)
        );
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            1,
            "no staged leftovers"
        );
        target.check(&root).unwrap();
        eprintln!("Windows icon pins: child IO: publication and reread completed");
        drop(pins);
        drop(target);
        temp.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_reject_a_directory_replaced_by_a_regular_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("server");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let target = Target::open(&root).unwrap();
        fs::rename(&root, root.with_file_name("original")).unwrap();
        fs::write(&root, b"not a directory").unwrap();
        assert_eq!(target.pin_path().unwrap_err(), CHANGED);
        // The failed collection must release every already-opened ancestor.
        fs::remove_file(&root).unwrap();
        drop(target);
        temp.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_reject_preexisting_delete_access_before_io() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("server");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let target = Target::open(&root).unwrap();
        let original = png(64, 64);
        fs::write(root.join("server-icon.png"), &original).unwrap();
        let delete = windows_delete_access(&root).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = target.replace(&png(32, 64), || {
            checks.set(checks.get() + 1);
            target.check(&root)
        });
        assert_eq!(result.unwrap_err(), CHANGED);
        assert_eq!(
            checks.get(),
            0,
            "pin failure must precede staging/check callbacks"
        );
        assert_eq!(
            target
                .read("server-icon.png", files::MAX_IMAGE_BYTES)
                .unwrap_err(),
            CHANGED
        );
        assert_eq!(fs::read(root.join("server-icon.png")).unwrap(), original);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        drop(delete);
        // Failed collection must also release the pins it opened on ancestors.
        drop(windows_delete_access(root.parent().unwrap()).unwrap());
        let pins = target.pin_path().unwrap();
        drop(pins);
        drop(target);
        temp.close().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_pins_do_not_adopt_a_substituted_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("server");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let old = root.with_file_name("original");
        let target = Target::open(&root).unwrap();
        fs::write(root.join("server-icon.png"), b"admitted directory canary").unwrap();
        fs::rename(&root, &old).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("server-icon.png"), b"substitute directory canary").unwrap();
        assert_eq!(
            target
                .read("server-icon.png", files::MAX_IMAGE_BYTES)
                .unwrap_err(),
            CHANGED
        );
        let result = target.replace(&png(64, 64), || target.check(&root));
        assert_eq!(result.unwrap_err(), CHANGED);
        assert_eq!(
            fs::read(old.join("server-icon.png")).unwrap(),
            b"admitted directory canary"
        );
        assert_eq!(
            fs::read(root.join("server-icon.png")).unwrap(),
            b"substitute directory canary"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&old).unwrap().count(), 1);
        drop(target);
        temp.close().unwrap();
    }

    fn install(
        root: &Path,
        source: &Path,
        current: impl Fn() -> bool,
    ) -> Result<files::DecodedImage, String> {
        install_with_policy(root, source, true, current)
    }
    fn install_with_policy(
        root: &Path,
        source: &Path,
        strict: bool,
        current: impl Fn() -> bool,
    ) -> Result<files::DecodedImage, String> {
        super::install(&Target::open(root)?, root, source, strict, current)
    }
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = vec![];
        {
            let mut e = png::Encoder::new(&mut bytes, w, h);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header()
                .unwrap()
                .write_image_data(&[17, 43, 99, 71].repeat((w * h) as usize))
                .unwrap();
        }
        bytes
    }
    #[test]
    fn icon_import_preserves_original_png_bytes_alpha_and_ignores_extension() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        std::fs::create_dir(&root).unwrap();
        let source = t.path().join("source.not-an-extension-promise");
        let bytes = png(64, 64);
        std::fs::write(&source, &bytes).unwrap();
        let decoded = install(&root, &source, || true).unwrap();
        assert_eq!(&decoded.rgba[..4], &[17, 43, 99, 71]);
        assert_eq!(std::fs::read(root.join("server-icon.png")).unwrap(), bytes);
        // Choosing the already-installed icon is legitimate: read first, then
        // atomically replace against that same file's checked snapshot.
        install(&root, &root.join("server-icon.png"), || true).unwrap();
        assert_eq!(std::fs::read(root.join("server-icon.png")).unwrap(), bytes);
    }
    #[test]
    fn icon_import_rejects_invalid_size_corruption_budget_and_expired_selection() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        std::fs::create_dir(&root).unwrap();
        let dest = root.join("server-icon.png");
        let original = png(64, 64);
        std::fs::write(&dest, &original).unwrap();
        let source = t.path().join("source.png");
        for bytes in [
            png(32, 64),
            b"not a PNG".to_vec(),
            png(64, 64)[..32].to_vec(),
        ] {
            std::fs::write(&source, bytes).unwrap();
            assert!(install(&root, &source, || true).is_err());
            assert_eq!(std::fs::read(&dest).unwrap(), original);
        }
        std::fs::File::create(&source)
            .unwrap()
            .set_len(files::MAX_IMAGE_BYTES + 1)
            .unwrap();
        assert!(install(&root, &source, || true).is_err());
        std::fs::write(&source, &original).unwrap();
        assert!(install(&root, &source, || false).is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), original);
    }
    #[test]
    fn relaxed_icon_import_keeps_signature_container_byte_and_dimension_limits() {
        let t = tempfile::tempdir().unwrap();
        let source = t.path().join("candidate.png");
        let root = t.path().join("server");
        std::fs::create_dir(&root).unwrap();
        let exact = png(64, 64);
        let dest = root.join("server-icon.png");
        std::fs::write(&dest, &exact).unwrap();
        let bounded = png(32, 64);
        let mut invalid_pixels = bounded.clone();
        invalid_pixels[16..20].copy_from_slice(&6000u32.to_be_bytes());
        invalid_pixels[20..24].copy_from_slice(&6000u32.to_be_bytes());
        let mut wide = Vec::new();
        let mut encoder = png::Encoder::new(&mut wide, 8193, 1);
        encoder.set_color(png::ColorType::Grayscale);
        let mut dimension_writer = encoder.write_header().unwrap();
        dimension_writer.write_image_data(&[255; 8193]).unwrap();
        dimension_writer.finish().unwrap();
        for bytes in [
            b"GIF89a".as_slice(),
            &bounded[..bounded.len() - 12],
            &invalid_pixels,
            &wide,
        ] {
            std::fs::write(&source, bytes).unwrap();
            assert!(install_with_policy(&root, &source, false, || true).is_err());
            assert_eq!(std::fs::read(&dest).unwrap(), exact);
        }
        std::fs::File::create(&source)
            .unwrap()
            .set_len(files::MAX_IMAGE_BYTES + 1)
            .unwrap();
        assert!(install_with_policy(&root, &source, false, || true).is_err());
        std::fs::write(&source, &bounded).unwrap();
        assert!(install_with_policy(&root, &source, false, || false).is_err());
        let image = install_with_policy(&root, &source, false, || true).unwrap();
        assert_eq!((image.width, image.height), (32, 64));
        assert_eq!(std::fs::read(&dest).unwrap(), bounded);
    }
    #[test]
    fn both_policies_require_ancillary_checksums_and_exact_end_before_replacement() {
        let t = tempfile::tempdir().unwrap();
        let source = t.path().join("candidate.png");
        let root = t.path().join("server");
        fs::create_dir(&root).unwrap();
        let dest = root.join("server-icon.png");
        let unchanged = png(64, 64);
        let mut fixture = Vec::new();
        let mut encoder = png::Encoder::new(&mut fixture, 64, 64);
        encoder
            .add_text_chunk("Title".into(), "A benign fixture".into())
            .unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[2; 64 * 64]).unwrap();
        writer.finish().unwrap();
        let text = fixture
            .windows(4)
            .position(|chunk| chunk == b"tEXt")
            .unwrap();
        let len = u32::from_be_bytes(fixture[text - 4..text].try_into().unwrap()) as usize;
        let mut bad_text = fixture.clone();
        bad_text[text + 4 + len] ^= 1; // accidental CRC corruption
        let mut bad_end = fixture.clone();
        *bad_end.last_mut().unwrap() ^= 1;
        let mut trailer = fixture.clone();
        trailer.extend_from_slice(b"accidental trailer");
        for strict in [true, false] {
            fs::write(&dest, &unchanged).unwrap();
            for damaged in [
                &bad_text[..],
                &bad_end,
                &trailer,
                &fixture[..fixture.len() - 1],
            ] {
                fs::write(&source, damaged).unwrap();
                assert!(install_with_policy(&root, &source, strict, || true).is_err());
                assert_eq!(fs::read(&dest).unwrap(), unchanged);
            }
            fs::write(&source, &fixture).unwrap();
            install_with_policy(&root, &source, strict, || true).unwrap();
            assert_eq!(fs::read(&dest).unwrap(), fixture);
        }
    }
    #[test]
    fn both_icon_policies_enforce_palette_order_and_physical_metadata() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        fs::create_dir(&root).unwrap();
        let dest = root.join("server-icon.png");
        let source = t.path().join("candidate.png");
        let original = png(64, 64);
        let fixture = |phys: &[u8], late_palette: bool| {
            let mut data = vec![];
            let mut e = png::Encoder::new(&mut data, 64, 64);
            e.set_color(png::ColorType::Rgb);
            e.add_text_chunk("Title".into(), "A garden".into()).unwrap();
            e.add_ztxt_chunk("Comment".into(), "Fixture notes".into())
                .unwrap();
            e.add_itxt_chunk("Description".into(), "Растения".into())
                .unwrap();
            let mut w = e.write_header().unwrap();
            w.write_chunk(png::chunk::pHYs, phys).unwrap();
            if !late_palette {
                w.write_chunk(png::chunk::PLTE, &[60, 80, 100]).unwrap();
            }
            w.write_image_data(&[60, 80, 100].repeat(64 * 64)).unwrap();
            if late_palette {
                // Valid CRC, but even an optional palette must precede IDAT.
                w.write_chunk(png::chunk::PLTE, &[60, 80, 100]).unwrap();
            }
            w.write_chunk(png::chunk::tIME, &[7, 232, 6, 12, 10, 0, 0])
                .unwrap();
            w.finish().unwrap();
            data
        };
        let density = [0, 0, 14, 196, 0, 0, 14, 196, 1];
        let mut invalid_unit = density;
        invalid_unit[8] = 2;
        let valid = fixture(&density, false);
        let invalid = [
            (fixture(&density, true), "chunk order"),
            (fixture(&invalid_unit, false), "chunk data"),
            (fixture(&density[..8], false), "chunk data"),
        ];
        for strict in [true, false] {
            fs::write(&dest, &original).unwrap();
            for (candidate, message) in &invalid {
                fs::write(&source, candidate).unwrap();
                let error = install_with_policy(&root, &source, strict, || true)
                    .err()
                    .unwrap();
                assert!(error.contains(message), "{error}");
                assert_eq!(fs::read(&dest).unwrap(), original);
            }
            fs::write(&source, &valid).unwrap();
            install_with_policy(&root, &source, strict, || true).unwrap();
            assert_eq!(fs::read(&dest).unwrap(), valid);
        }
    }
    #[test]
    fn both_icon_policies_ignore_itxt_method_only_for_uncompressed_text() {
        use std::io::Write;

        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        fs::create_dir(&root).unwrap();
        let dest = root.join("server-icon.png");
        let source = t.path().join("candidate.png");
        let pixels = [17, 43, 99, 71].repeat(64 * 64);
        let text = "Растения".as_bytes();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        zlib.write_all(text).unwrap();
        let compressed = zlib.finish().unwrap();
        let fixture = |flag, method, data: &[u8]| {
            let mut payload = b"Title\0".to_vec();
            payload.extend_from_slice(&[flag, method]);
            payload.extend_from_slice("ru\0Название\0".as_bytes());
            payload.extend_from_slice(data);
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_chunk(png::chunk::iTXt, &payload).unwrap();
            writer.write_image_data(&pixels).unwrap();
            writer.finish().unwrap();
            bytes
        };
        let uncompressed = fixture(0, 1, text);
        let deflated = fixture(1, 0, &compressed);
        let invalid = [fixture(1, 1, &compressed), fixture(2, 0, text)];
        let assert_preview = |preview: files::DecodedImage| {
            assert_eq!((preview.width, preview.height), (64, 64));
            assert_eq!(preview.rgba, pixels);
        };

        for strict in [true, false] {
            for valid in [&deflated, &uncompressed] {
                fs::write(&source, valid).unwrap();
                assert_preview(install_with_policy(&root, &source, strict, || true).unwrap());
                assert_eq!(fs::read(&source).unwrap(), *valid);
                assert_eq!(fs::read(&dest).unwrap(), *valid);
            }
            for damaged in &invalid {
                fs::write(&source, damaged).unwrap();
                let result = install_with_policy(&root, &source, strict, || true);
                assert!(result.err().unwrap().contains("chunk data"));
                assert_eq!(fs::read(&source).unwrap(), *damaged);
                let installed = fs::read(&dest).unwrap();
                assert_eq!(installed, uncompressed);
                assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
                assert_preview(
                    config::icon_for_display(&installed, strict)
                        .unwrap()
                        .unwrap(),
                );
            }
        }
    }
    #[cfg(unix)]
    #[test]
    fn staged_icon_rechecks_held_directory_at_publication_and_cleans_up_there() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        let old = t.path().join("original-directory");
        fs::create_dir(&root).unwrap();
        let target = Target::open(&root).unwrap();
        let calls = std::cell::Cell::new(0);
        let result = target.replace(&png(64, 64), || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                fs::rename(&root, &old).unwrap();
                fs::create_dir(&root).unwrap();
            }
            target.check(&root)
        });
        assert_eq!(calls.get(), 2);
        assert_eq!(result.unwrap_err(), CHANGED);
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        assert_eq!(fs::read_dir(old).unwrap().count(), 0);
    }
    #[cfg(unix)]
    #[test]
    fn icon_import_refuses_source_and_destination_links_without_touching_targets() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("server");
        std::fs::create_dir(&root).unwrap();
        let source = t.path().join("source.png");
        let bytes = png(64, 64);
        std::fs::write(&source, &bytes).unwrap();
        let link = t.path().join("link.png");
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert!(install(&root, &link, || true).is_err());
        std::fs::remove_file(&link).unwrap();
        std::fs::hard_link(&source, &link).unwrap();
        assert!(install(&root, &source, || true).is_err());
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&source, root.join("server-icon.png")).unwrap();
        assert!(install(&root, &source, || true).is_err());
        std::fs::remove_file(root.join("server-icon.png")).unwrap();
        let other = t.path().join("destination-target.png");
        std::fs::write(&other, &bytes).unwrap();
        std::fs::hard_link(&other, root.join("server-icon.png")).unwrap();
        assert!(install(&root, &source, || true).is_err());
        assert_eq!(std::fs::read(&other).unwrap(), bytes);
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
    }
}
