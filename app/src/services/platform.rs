//! Fixed destination only: never pass an arbitrary UI string to a shell.
#[cfg(any(windows, test))]
mod folder_handoff;
#[cfg(windows)]
mod windows_folder;

pub const CURSEFORGE_URL: &str = "https://console.curseforge.com/";
/// Native file manager, never a shell-interpreted command.
pub fn open_path(path: std::path::PathBuf) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(windows)]
    {
        // A launcher exit cannot distinguish delegation, failed handoff or a
        // shell failure. Request a Shell acknowledgement instead; this still
        // does not establish that the desktop shell remains alive afterwards.
        windows_folder::open(&path)
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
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
    open_url(CURSEFORGE_URL)
}
/// Exact trusted HTTPS provider routes only. No credentials, query, fragment,
/// port, percent escapes or path traversal; never forward catalog redirect URLs.
pub(crate) fn project_url(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || value.contains(['%', '\\'])
        || value.contains("/../")
        || value.contains("/./")
    {
        return false;
    }
    let segments = url
        .path()
        .strip_prefix('/')
        .unwrap_or_default()
        .split('/')
        .collect::<Vec<_>>();
    let atom = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    match (url.host_str(), segments.as_slice()) {
        (Some("modrinth.com"), ["project" | "mod" | "plugin", id]) => atom(id),
        (
            Some("www.curseforge.com" | "curseforge.com"),
            ["minecraft", "mc-mods" | "bukkit-plugins", slug],
        ) => atom(slug),
        _ => false,
    }
}
pub(crate) fn open_project_url(value: String) -> Result<(), String> {
    if !project_url(&value) {
        return Err("Unsafe project URL".into());
    }
    open_url(&value)
}
fn open_url(value: &str) -> Result<(), String> {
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
        let status = command.arg(value).status().map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("URL opener exited with {status}"))
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Err("Opening URLs is unsupported on this platform".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_browser_destinations_are_exact_https_provider_routes() {
        for url in [
            "https://modrinth.com/project/Ab12",
            "https://modrinth.com/plugin/permission-tool",
            "https://www.curseforge.com/minecraft/mc-mods/tool",
            "https://curseforge.com/minecraft/bukkit-plugins/tool",
        ] {
            assert!(super::project_url(url), "{url}");
        }
        for url in [
            "http://modrinth.com/project/a",
            "file:///project/a",
            "javascript:alert(1)",
            "https://modrinth.com.evil/project/a",
            "https://user@modrinth.com/project/a",
            "https://modrinth.com:444/project/a",
            "https://modrinth.com/project/a?redirect=evil",
            "https://modrinth.com/project/a#evil",
            "https://modrinth.com/project/%2e%2e",
            "https://modrinth.com/project/a/../b",
            "https://modrinth.com/project/a/extra",
            "https://curseforge.com/redirect/a",
            "https://127.0.0.1/project/a",
        ] {
            assert!(!super::project_url(url), "{url}");
        }
    }
}
