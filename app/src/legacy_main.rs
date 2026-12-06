//! Compatibility entry point for existing autostart entries and Windows MSI
//! identity. Resolve ONLY the adjacent canonical executable, never PATH/shell.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::{path::Path, process::Command};

fn canonical_sibling(executable: &Path) -> Result<std::path::PathBuf, String> {
    let directory = executable.parent().ok_or("Missing executable directory")?;
    Ok(directory.join(if cfg!(windows) {
        "brassmc.exe"
    } else {
        "brassmc"
    }))
}

fn launch() -> Result<std::process::ExitStatus, String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = canonical_command(&current, std::env::args_os().skip(1))?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Keep existing script/service PIDs and signal delivery intact.
        Err(format!("Cannot launch BrassMC: {}", command.exec()))
    }
    #[cfg(not(unix))]
    {
        command
            .status()
            .map_err(|e| format!("Cannot launch BrassMC: {e}"))
    }
}

fn canonical_command(
    current: &Path,
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Command, String> {
    let mut command = Command::new(canonical_sibling(current)?);
    command.args(args);
    Ok(command)
}

fn main() {
    match launch() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alias_resolves_only_adjacent_canonical_name() {
        let path = canonical_sibling(Path::new("/synthetic/bin/mc-server-manager")).unwrap();
        assert_eq!(path.parent(), Some(Path::new("/synthetic/bin")));
        assert_eq!(path.file_stem().unwrap(), "brassmc");
    }
    #[cfg(unix)]
    #[test]
    fn forwards_literal_arguments_and_exit_status_to_synthetic_sibling_only() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = tempfile::tempdir().unwrap();
        let target = fixture.path().join("brassmc");
        std::fs::write(
            &target,
            b"#!/bin/sh\n[ \"$1\" = 'a b' ] && [ \"$2\" = '$not-a-shell' ] || exit 98\nexit 37\n",
        )
        .unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).unwrap();
        let current = fixture.path().join("mc-server-manager");
        let status = canonical_command(&current, ["a b".into(), "$not-a-shell".into()])
            .unwrap()
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(37));
        std::fs::remove_file(&target).unwrap();
        assert!(canonical_command(&current, Vec::new())
            .unwrap()
            .status()
            .is_err());
    }
}
