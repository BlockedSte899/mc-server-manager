//! Fixed destination only: never pass an arbitrary UI string to a shell.
pub const CURSEFORGE_URL: &str = "https://console.curseforge.com/";
/// Native file manager, argv only, never a shell-interpreted command.
pub fn open_path(path: std::path::PathBuf) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(windows)]
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        let status = command.arg(path).status().map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("File manager exited with {status}"))
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = path;
        Err("Opening folders is unsupported on this platform".into())
    }
}
pub fn open_curseforge() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(windows)]
    let mut command = {
        // rundll32 avoids cmd.exe metacharacter interpretation entirely.
        let mut cmd = std::process::Command::new("rundll32.exe");
        cmd.arg("url.dll,FileProtocolHandler");
        cmd
    };
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        let status = command
            .arg(CURSEFORGE_URL)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("URL opener exited with {status}"))
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Err("Opening URLs is unsupported on this platform".into())
}
