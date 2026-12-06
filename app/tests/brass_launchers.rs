//! Only compatibility launchers against synthetic adjacent executable fixtures.
#[cfg(unix)]
#[test]
fn both_legacy_launchers_exec_only_adjacent_brass_and_forward_literal_args_exit() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("brassmc");
    fs::write(
        &target,
        b"#!/bin/sh\n[ \"$1\" = 'a b' ] && [ \"$2\" = '$not-shell' ] || exit 98\nexit 37\n",
    )
    .unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
    for (name, source) in [
        ("zincmc", env!("CARGO_BIN_EXE_zincmc")),
        ("mc-server-manager", env!("CARGO_BIN_EXE_mc-server-manager")),
    ] {
        let alias = dir.path().join(name);
        fs::copy(source, &alias).unwrap();
        let result = Command::new(&alias)
            .args(["a b", "$not-shell"])
            .status()
            .unwrap();
        assert_eq!(result.code(), Some(37));
        fs::rename(&target, dir.path().join("not-canonical")).unwrap();
        assert_eq!(Command::new(&alias).status().unwrap().code(), Some(1));
        fs::rename(dir.path().join("not-canonical"), &target).unwrap();
    }
}
