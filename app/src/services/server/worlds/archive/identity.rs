//! Identity for checked, existing directories. No spelling normalization or
//! creation-time fallback, and no traversal of a leaf symlink/reparse point.
use std::{fs, path::Path, sync::Arc};

#[derive(Clone)]
pub(crate) struct DirectoryId {
    key: (u64, u128),
    // Keep the object alive even if unlinked, so its ID cannot be recycled
    // while a warning or settings baseline still refers to it.
    _handle: Arc<fs::File>,
}

impl DirectoryId {
    #[cfg(unix)]
    pub(crate) fn handle(&self) -> &fs::File {
        &self._handle
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn fd_path(&self) -> std::path::PathBuf {
        use std::os::fd::AsRawFd;
        Path::new("/proc/self/fd").join(self.handle().as_raw_fd().to_string())
    }
}

impl std::fmt::Debug for DirectoryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DirectoryId").field(&self.key).finish()
    }
}

impl PartialEq for DirectoryId {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for DirectoryId {}

pub(crate) fn link_like(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    md.file_type().is_symlink()
}

#[cfg(unix)]
pub(crate) fn directory_id(path: &Path, before: &fs::Metadata) -> Result<DirectoryId, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    #[cfg(target_os = "linux")]
    let flags = flags | libc::O_PATH;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| e.to_string())?;
    let md = file.metadata().map_err(|e| e.to_string())?;
    if !md.is_dir() || (md.dev(), md.ino()) != (before.dev(), before.ino()) {
        return Err("World directory changed while checking its identity".into());
    }
    if md.ino() == 0 {
        return Err("Missing directory identity".into());
    }
    Ok(DirectoryId {
        key: (md.dev(), u128::from(md.ino())),
        _handle: Arc::new(file),
    })
}

#[cfg(windows)]
pub(crate) fn directory_id(path: &Path, _: &fs::Metadata) -> Result<DirectoryId, String> {
    use std::{
        ffi::c_void,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    };

    #[repr(C)] // Windows SDK FILE_ID_INFO (FILE_ID_128 is 16 bytes).
    struct FileIdInfo {
        volume: u64,
        id: [u8; 16],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
    }

    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_ID_INFO_CLASS: i32 = 18;
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(0x1 | 0x2 | 0x4) // FILE_SHARE_READ | WRITE | DELETE
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| e.to_string())?;
    let md = file.metadata().map_err(|e| e.to_string())?;
    if !md.is_dir() || link_like(&md) {
        return Err("World directory changed while checking its identity".into());
    }
    let mut info = FileIdInfo {
        volume: 0,
        id: [0; 16],
    };
    // SAFETY: live owned handle, with a writable SDK-layout buffer and matching size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO_CLASS,
            (&mut info as *mut FileIdInfo).cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if info.id == [0; 16] {
        return Err("Missing directory identity".into());
    }
    Ok(DirectoryId {
        key: (info.volume, u128::from_ne_bytes(info.id)),
        _handle: Arc::new(file),
    })
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn directory_id(_: &Path, _: &fs::Metadata) -> Result<DirectoryId, String> {
    Err("Directory identity is not supported on this platform".into())
}
