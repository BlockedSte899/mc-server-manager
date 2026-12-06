//! OS login startup (NOT per-server auto_start_on_boot). All filesystem
//! operations can be tested with an explicit root; no tests use real HOME.
use std::path::{Path, PathBuf};

pub trait Autostart: Send + Sync {
    fn is_enabled(&self) -> Result<bool, String>;
    fn set_enabled(&self, enabled: bool) -> Result<(), String>;
}

pub struct NativeAutostart;
pub struct DesktopAutostart {
    pub config_root: PathBuf,
    pub executable: PathBuf,
}
impl DesktopAutostart {
    fn path(&self) -> PathBuf {
        self.config_root.join("autostart/mc-server-manager.desktop")
    }
}
/// Freedesktop Exec quoting has two escaping layers. Percent field codes
/// must be doubled; reserved characters are quoted, then desktop escapes
/// (not shell escaping) are applied. Newlines/NUL cannot form an Exec arg.
pub fn desktop_exec(executable: &Path) -> Result<String, String> {
    let text = executable.to_str().ok_or("Executable path is not UTF-8")?;
    if text.contains(['\n', '\r', '\0']) {
        return Err("Invalid executable path".into());
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '$' | '`' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}
pub fn desktop_enabled(text: &str) -> bool {
    let mut section = false;
    let mut entry = false;
    let mut disabled = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line == "[Desktop Entry]";
            entry |= section;
        }
        if !section || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            if (key.trim() == "Hidden" && value.eq_ignore_ascii_case("true"))
                || (key.trim() == "X-GNOME-Autostart-enabled"
                    && value.eq_ignore_ascii_case("false"))
            {
                disabled = true;
            }
        }
    }
    entry && !disabled
}
impl Autostart for DesktopAutostart {
    fn is_enabled(&self) -> Result<bool, String> {
        match std::fs::read_to_string(self.path()) {
            Ok(text) => Ok(desktop_enabled(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            return remove_if_exists(&self.path());
        }
        let exec = desktop_exec(&self.executable)?;
        let text = format!("[Desktop Entry]\nType=Application\nName=BrassMC\nExec={exec}\nTerminal=false\nHidden=false\nX-GNOME-Autostart-enabled=true\n");
        super::settings::atomic_write(&self.path(), text.as_bytes())
    }
}
fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
#[cfg(target_os = "linux")]
fn desktop() -> Result<DesktopAutostart, String> {
    let root = dirs::config_dir().ok_or("Cannot locate the configuration directory")?;
    Ok(DesktopAutostart {
        config_root: root,
        executable: std::env::current_exe().map_err(|e| e.to_string())?,
    })
}
impl Autostart for NativeAutostart {
    fn is_enabled(&self) -> Result<bool, String> {
        #[cfg(target_os = "linux")]
        {
            desktop()?.is_enabled()
        }
        #[cfg(windows)]
        {
            use winreg::{enums::*, RegKey};
            let key = match RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
            {
                Ok(key) => key,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            match key.get_value::<String, _>("MCServerManager") {
                Ok(v) => Ok(!v.is_empty()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e.to_string()),
            }
        }
        #[cfg(target_os = "macos")]
        {
            Err("Login startup is not implemented on macOS yet".into())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            Err("Login startup is unsupported on this platform".into())
        }
    }
    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            desktop()?.set_enabled(enabled)
        }
        #[cfg(windows)]
        {
            use winreg::{enums::*, RegKey};
            let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
                .map_err(|e| e.to_string())?;
            if enabled {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                let exe = exe.to_str().ok_or("Executable path is not UTF-8")?;
                if exe.contains(['"', '\0', '\r', '\n']) {
                    return Err("Invalid executable path".into());
                }
                key.set_value("MCServerManager", &format!("\"{exe}\""))
                    .map_err(|e| e.to_string())
            } else {
                match key.delete_value("MCServerManager") {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                }
            }
        }
        // Explicitly unsupported until launchctl lifecycle/disabled-state can
        // be verified on macOS. Never claim that writing a plist enabled it.
        #[cfg(target_os = "macos")]
        {
            let _ = enabled;
            Err("Login startup is not implemented on macOS yet".into())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = enabled;
            Err("Login startup is unsupported on this platform".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_and_disabled_entries() {
        assert_eq!(
            desktop_exec(Path::new("/a b/te\"$`%\\st")).unwrap(),
            "\"/a b/te\\\\\"\\\\$\\\\`%%\\\\\\\\st\""
        );
        assert!(desktop_exec(Path::new("/a\nb")).is_err());
        assert!(desktop_enabled("[Desktop Entry]\nHidden=false\n"));
        assert!(!desktop_enabled("[Desktop Entry]\nHidden=true\n"));
        assert!(!desktop_enabled(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"
        ));
        assert!(desktop_enabled("[Desktop Entry]\n[Other]\nHidden=true\n"));
    }
    #[test]
    fn isolated_idempotent_and_errors() {
        let root = tempfile::tempdir().unwrap();
        let a = DesktopAutostart {
            config_root: root.path().into(),
            executable: "/fixture/a b".into(),
        };
        assert!(!a.is_enabled().unwrap());
        a.set_enabled(true).unwrap();
        a.set_enabled(true).unwrap();
        assert!(a.is_enabled().unwrap());
        let entry = root.path().join("autostart/mc-server-manager.desktop");
        assert!(std::fs::read_to_string(&entry)
            .unwrap()
            .contains("Name=BrassMC\n"));
        assert!(!root.path().join("autostart/zincmc.desktop").exists());
        a.set_enabled(false).unwrap();
        a.set_enabled(false).unwrap();
        assert!(!a.is_enabled().unwrap());
        std::fs::write(root.path().join("autostart"), "blocker").unwrap_err();
        std::fs::remove_dir(root.path().join("autostart")).unwrap();
        std::fs::write(root.path().join("autostart"), "blocker").unwrap();
        assert!(a.set_enabled(true).is_err());
    }
}
