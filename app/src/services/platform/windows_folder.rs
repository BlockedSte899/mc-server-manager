//! Windows folder handoff, not Explorer process supervision.
//! SDK references: ShellExecuteExW / SHELLEXECUTEINFOW (shellapi.h).
use std::{
    ffi::{c_void, OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};

const SEE_MASK_NOASYNC: u32 = 0x100;
const SEE_MASK_FLAG_NO_UI: u32 = 0x400;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const SW_SHOWNORMAL: i32 = 1;

// No process handle is requested or waited on. The unused hIcon/hMonitor union
// has pointer size/alignment for either member.
// Keep x86 packing: the cached Microsoft-metadata windows-sys 0.61.2 binding
// declares repr(C, packed(1)) on x86, repr(C) on x86_64/aarch64.
#[cfg_attr(target_arch = "x86", repr(C, packed(1)))]
#[cfg_attr(not(target_arch = "x86"), repr(C))]
struct ShellExecuteInfo {
    cb_size: u32,
    mask: u32,
    hwnd: *mut c_void,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    instance: *mut c_void,
    id_list: *mut c_void,
    class: *const u16,
    class_key: *mut c_void,
    hot_key: u32,
    icon_or_monitor: *mut c_void,
    process: *mut c_void,
}

// Checked at compile time on the supported SDK layouts, before any native call.
#[cfg(target_arch = "x86")]
const _: [(); 60] = [(); std::mem::size_of::<ShellExecuteInfo>()];
#[cfg(target_arch = "x86")]
const _: [(); 1] = [(); std::mem::align_of::<ShellExecuteInfo>()];
#[cfg(target_pointer_width = "64")]
const _: [(); 112] = [(); std::mem::size_of::<ShellExecuteInfo>()];

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
}

struct ComApartment;
impl ComApartment {
    fn initialize() -> Result<Self, String> {
        // SAFETY: reserved is null and flags specify a valid STA apartment.
        let result = unsafe {
            CoInitializeEx(
                null_mut(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        if result < 0 {
            // Includes an incompatible pre-existing apartment: do not pretend
            // the requested STA was established or uninitialize someone else's.
            return Err(format!(
                "Could not initialize Windows folder opener (HRESULT 0x{:08X})",
                result as u32
            ));
        }
        Ok(Self)
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: balances our successful CoInitializeEx (including S_FALSE)
        // on this same worker thread, after synchronous ShellExecuteExW.
        unsafe { CoUninitialize() };
    }
}

/// Convert only recognized filesystem prefixes, never a shell namespace/URL.
/// The caller must verify the resulting spelling still resolves to the target.
fn shell_spelling(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("Folder opener requires an absolute filesystem path".into());
    }
    let wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("Folder path contains NUL".into());
    }
    for component in path.components() {
        if let Component::Normal(name) = component {
            check_component(name, true)?;
        }
    }
    let converted = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(_) => wide[4..].to_vec(),
            Prefix::VerbatimUNC(host, share) => {
                check_component(host, false)?;
                check_component(share, false)?;
                let mut unc: Vec<_> = r"\\".encode_utf16().collect();
                unc.extend_from_slice(&wide[8..]);
                unc
            }
            Prefix::UNC(host, share) => {
                check_component(host, false)?;
                check_component(share, false)?;
                wide
            }
            Prefix::Disk(_) => wide,
            _ => return Err("Unsupported Windows folder namespace".into()),
        },
        _ => return Err("Unsupported Windows folder namespace".into()),
    };
    Ok(PathBuf::from(OsString::from_wide(&converted)))
}

fn check_component(name: &OsStr, reject_devices: bool) -> Result<(), String> {
    // Conservative rejection, not rewriting. Rust filesystem calls can
    // themselves use verbatim paths, so a canonical round-trip alone does not
    // prove that the Shell's ordinary Win32 spelling has the same semantics.
    // Lossy text is used only to reject reserved ASCII names, never as a path.
    let text = name.to_string_lossy();
    let stem = text
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered_device = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if text.ends_with(['.', ' '])
        || text.contains([':', '/', '\\'])
        || (reject_devices
            && (matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
            ) || numbered_device))
    {
        return Err("Folder name is ambiguous outside the Windows verbatim namespace".into());
    }
    Ok(())
}

fn folder_path(path: &Path) -> Result<Vec<u16>, String> {
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !std::fs::metadata(&canonical)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("Folder opener requires a directory".into());
    }
    // Files::resolve uses canonical paths, which on Windows normally have a
    // verbatim prefix. Do not feed that Win32-only spelling to the Shell.
    let shell = shell_spelling(&canonical)?;
    // Removing a verbatim prefix must not redirect trailing-dot/space or DOS
    // device names to a different object. Fail closed on spelling differences.
    if shell.canonicalize().map_err(|e| e.to_string())? != canonical {
        return Err("Folder path changes meaning outside the Windows verbatim namespace".into());
    }
    let mut wide: Vec<_> = shell.as_os_str().encode_wide().collect();
    wide.push(0);
    Ok(wide)
}

fn request(file: &[u16], verb: &[u16]) -> ShellExecuteInfo {
    ShellExecuteInfo {
        cb_size: std::mem::size_of::<ShellExecuteInfo>() as u32,
        // Complete the handoff before releasing COM/buffers; report errors in
        // Files, not an additional native dialog. No environment substitution.
        mask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: null_mut(),
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        parameters: null(),
        directory: null(),
        show: SW_SHOWNORMAL,
        instance: null_mut(),
        id_list: null_mut(),
        class: null(),
        class_key: null_mut(),
        hot_key: 0,
        icon_or_monitor: null_mut(),
        process: null_mut(),
    }
}

fn handoff_result(
    result: i32,
    instance: isize,
    last_error: impl FnOnce() -> std::io::Error,
) -> Result<(), String> {
    if result != 0 {
        Ok(())
    } else {
        let error = last_error();
        // BOOL is authoritative. hInstApp is a legacy SE_ERR value, NOT a
        // process handle or Win32 last-error code. Preserve both diagnostics,
        // including FALSE + GetLastError=0, without reporting false success.
        Err(format!(
            "Windows folder opener failed (ShellExecuteExW=FALSE, hInstApp/SE_ERR={instance}): {error}"
        ))
    }
}

pub(super) fn open(path: &Path) -> Result<(), String> {
    let path = path.to_path_buf();
    super::folder_handoff::run(move || open_on_sta(&path))
}

fn open_on_sta(path: &Path) -> Result<(), String> {
    let file = folder_path(path)?;
    let verb: Vec<_> = "open\0".encode_utf16().collect();
    let mut info = request(&file, &verb);
    let _apartment = ComApartment::initialize()?;
    // SEE_MASK_NOASYNC is required by the SDK documentation for a caller with
    // no message loop; omitting it is not a safe "nonblocking" substitute.
    // A separate bounded waiter handles a stalled Shell/extension, not a pump
    // or unsafe cancellation of this native thread.
    // SAFETY: SDK-compatible layout, initialized fields, NUL-terminated UTF-16
    // buffers live through this synchronous call. No process handle requested.
    let result = unsafe { ShellExecuteExW(&mut info) };
    // Capture the actual thread-local failure before COM cleanup can change it.
    // Success means Shell accepted the request, NOT that Explorer stayed alive.
    handoff_result(
        result,
        info.instance as isize,
        std::io::Error::last_os_error,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_paths_preserve_unicode_unc_and_literal_metacharacters() {
        for (input, expected) in [
            (
                r"\\?\C:\Серверы\世界 & 100% (,)",
                r"C:\Серверы\世界 & 100% (,)",
            ),
            (r"\\?\UNC\host\share\a & b", r"\\host\share\a & b"),
            (r"C:\servers\a,b", r"C:\servers\a,b"),
        ] {
            assert_eq!(
                shell_spelling(Path::new(input)).unwrap(),
                Path::new(expected)
            );
        }
        for input in [
            r"relative",
            r"C:relative",
            r"\rooted",
            r"\\.\C:\folder",
            r"\\?\GLOBALROOT\Device",
            r"\\?\C:\trailing.",
            r"\\?\C:\trailing ",
            r"\\?\C:\NUL",
            r"\\?\C:\com1.txt",
            r"\\?\C:\LPT²",
            r"\\?\C:\CON .txt",
            r"\\?\C:\folder:stream",
        ] {
            assert!(shell_spelling(Path::new(input)).is_err(), "{input}");
        }
        assert!(shell_spelling(Path::new("C:\\folder\0other")).is_err());
        // Preserve even unpaired UTF-16 code units without lossy Unicode casts.
        let mut wide: Vec<_> = r"\\?\C:\server\".encode_utf16().collect();
        wide.push(0xD800);
        let result = shell_spelling(Path::new(&OsString::from_wide(&wide))).unwrap();
        assert_eq!(
            result.as_os_str().encode_wide().collect::<Vec<_>>(),
            wide[4..]
        );
    }

    #[test]
    fn request_is_a_literal_folder_handoff_not_a_process_launch() {
        let file: Vec<_> = "C:\\a & %b%,c\0".encode_utf16().collect();
        let verb: Vec<_> = "open\0".encode_utf16().collect();
        let ShellExecuteInfo {
            file: actual_file,
            verb: actual_verb,
            parameters,
            process,
            mask,
            ..
        } = request(&file, &verb);
        assert_eq!(actual_file, file.as_ptr());
        assert_eq!(actual_verb, verb.as_ptr());
        assert!(parameters.is_null());
        assert!(process.is_null());
        assert_eq!(mask, SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI);
        assert_eq!(
            std::mem::size_of::<ShellExecuteInfo>(),
            if cfg!(target_pointer_width = "64") {
                112
            } else {
                60
            }
        );
        assert_eq!(
            std::mem::align_of::<ShellExecuteInfo>(),
            if cfg!(target_arch = "x86") {
                1
            } else {
                std::mem::align_of::<*mut c_void>()
            }
        );
        // This 1 is Win32 BOOL TRUE, not explorer.exe's process exit code.
        for instance in [0, 33] {
            assert!(handoff_result(1, instance, || panic!("no last error on success")).is_ok());
        }
        // Even native failure code 0 or 1 must not become "benign delegation".
        for code in [0, 1, 2, 5, 1155, 1223] {
            for instance in [0, 2, 5, 28, 29, 30, 31, 32] {
                let error = std::io::Error::from_raw_os_error(code);
                let expected = format!("Windows folder opener failed (ShellExecuteExW=FALSE, hInstApp/SE_ERR={instance}): {error}");
                assert_eq!(handoff_result(0, instance, || error), Err(expected));
            }
        }
    }

    #[test]
    fn preparation_checks_directory_without_opening_native_programs() {
        let fixture = tempfile::tempdir().unwrap();
        let folder = fixture.path().join("Сервер & 100% (,)");
        std::fs::create_dir(&folder).unwrap();
        let wide = folder_path(&folder).unwrap();
        assert_eq!(wide.last(), Some(&0));
        assert!(!wide[..wide.len() - 1].contains(&0));
        let prepared = PathBuf::from(OsString::from_wide(&wide[..wide.len() - 1]));
        assert_eq!(
            prepared.canonicalize().unwrap(),
            folder.canonicalize().unwrap()
        );
        let file = fixture.path().join("not-a-folder.exe");
        std::fs::write(&file, []).unwrap();
        assert!(folder_path(&file).is_err());
        assert!(folder_path(&fixture.path().join("missing")).is_err());
    }
}
