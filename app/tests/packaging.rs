//! Build contracts and real helper regressions, no GUI or external packager.
#[path = "../../packaging/tools.rs"]
mod tools;

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn workspace_layout_license_and_no_legacy_framework() {
    let root = root();
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).unwrap()).unwrap();
    assert_eq!(
        manifest["workspace"]["members"].as_array().unwrap(),
        &[toml::Value::String("app".into())]
    );
    assert_eq!(
        manifest["workspace"]["package"]["license"].as_str(),
        Some("GPL-3.0-only")
    );
    let app: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("app/Cargo.toml")).unwrap()).unwrap();
    assert_eq!(app["package"]["name"].as_str(), Some("mc-server-manager"));
    assert_eq!(app["lib"]["name"].as_str(), Some("mc_server_manager_lib"));
    assert_eq!(app["package"]["license"]["workspace"].as_bool(), Some(true));
    for path in [
        "src-tauri",
        "src",
        "package.json",
        "pnpm-lock.yaml",
        "index.html",
        "vite.config.ts",
        "svelte.config.js",
        "tsconfig.json",
    ] {
        assert!(
            !root.join(path).exists(),
            "Legacy source still exists: {path}"
        );
    }
    let lock: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.lock")).unwrap()).unwrap();
    for package in lock["package"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        // tray-icon's tauri-apps ownership and notify-rust's Windows adapter
        // tauri-winrt-notification are NOT the Tauri GUI/IPC runtime.
        assert!(!matches!(
            name,
            "tauri"
                | "tauri-build"
                | "tauri-runtime"
                | "tauri-runtime-wry"
                | "wry"
                | "webkit2gtk"
                | "javascriptcore-rs"
        ));
    }
    let license = fs::read_to_string(root.join("LICENSE")).unwrap();
    assert!(license.starts_with("GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007"));
    assert!(license.len() > 34_000 && license.contains("END OF TERMS AND CONDITIONS"));
}

#[test]
fn compiled_package_and_lockfile_follow_workspace_version() {
    let root = root();
    let version = tools::workspace_version(&root).unwrap();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    let app: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("app/Cargo.toml")).unwrap()).unwrap();
    assert_eq!(app["package"]["version"]["workspace"].as_bool(), Some(true));
    let lock: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.lock")).unwrap()).unwrap();
    let package = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"].as_str() == Some(env!("CARGO_PKG_NAME")))
        .unwrap();
    assert_eq!(package["version"].as_str(), Some(version.as_str()));
}

#[test]
fn packager_paths_resources_and_runtime_dependencies_are_explicit() {
    let root = root().canonicalize().unwrap();
    assert_eq!(tools::PACKAGER_VERSION, "0.11.8");
    for platform in ["linux", "windows"] {
        let config = tools::config(&root, platform).unwrap();
        assert_eq!(config["version"], tools::workspace_version(&root).unwrap());
        assert_eq!(config["identifier"], "dev.mcsm.manager");
        assert_eq!(config["binaries"][0]["path"], "mc-server-manager");
        assert_eq!(config["binaries"][0]["main"], true);
        for icon in config["icons"].as_array().unwrap() {
            assert!(Path::new(icon.as_str().unwrap()).is_file());
        }
        assert_eq!(
            config["licenseFile"],
            root.join("LICENSE").to_string_lossy().as_ref()
        );
        assert_eq!(
            config["binariesDir"],
            root.join("target/release").to_string_lossy().as_ref()
        );
        if platform == "linux" {
            let libs = config["appimage"]["libs"].as_array().unwrap();
            for library in [
                "libwayland-client.so.0",
                "libxkbcommon.so.0",
                "libEGL.so.1",
                "libfontconfig.so.1",
                "libfreetype.so.6",
                "libX11.so.6",
                "libdbus-1.so.3",
            ] {
                assert!(libs.iter().any(|lib| lib == library));
            }
            assert_eq!(
                config["appimage"]["files"]["/usr/share/X11/xkb"],
                "usr/share/X11/xkb"
            );
            assert!(config["deb"]["depends"]
                .as_array()
                .unwrap()
                .iter()
                .any(|dep| dep == "xkb-data"));
            for kind in ["deb", "appimage"] {
                assert_eq!(
                    config[kind]["files"][root.join("LICENSE").to_str().unwrap()],
                    "usr/share/licenses/mc-server-manager/LICENSE"
                );
            }
        } else {
            assert_eq!(config["formats"], serde_json::json!(["nsis", "wix"]));
            assert_eq!(
                config["resources"][0]["src"],
                root.join("LICENSE").to_string_lossy().as_ref()
            );
            assert!(config["nsis"].get("appdataPaths").is_none());
        }
    }
    assert!(tools::config(&root, "../escape").is_err());
    tools::run(vec!["version".into()]).unwrap();
}

#[test]
fn version_tags_are_exact_and_injection_is_rejected() {
    let version = tools::workspace_version(&root()).unwrap();
    tools::validate_tag(&version, &format!("v{version}")).unwrap();
    for tag in [
        String::new(),
        "v1.1.6".into(),
        format!("v{version};echo x"),
        format!("v{version}\n"),
        format!("../v{version}"),
    ] {
        assert!(tools::validate_tag(&version, &tag).is_err());
    }
    assert!(tools::validate_tag("01.2.3", "v01.2.3").is_err());
    assert!(tools::validate_tag("1.2.3-rc.1", "v1.2.3-rc.1").is_err());
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        "[workspace.package]\nversion = '1.1.7'\n",
    )
    .unwrap();
    fs::write(dir.path().join("LICENSE"), "license fixture").unwrap();
    fs::write(dir.path().join("README.md"), "readme fixture").unwrap();
    fs::create_dir_all(dir.path().join("target/packages/linux")).unwrap();
    dir
}

fn artifact(root: &Path, name: &str) {
    fs::write(
        root.join("target/packages/linux").join(name),
        "fake package payload; helper test only",
    )
    .unwrap();
}

#[test]
fn artifact_collection_requires_all_formats_and_refuses_overwrites() {
    let dir = fixture();
    artifact(dir.path(), "MC Server Manager_1.1.7_amd64.AppImage");
    artifact(dir.path(), "mc-server-manager_1.1.7_amd64.deb");
    assert!(tools::collect(dir.path(), "linux")
        .unwrap_err()
        .contains("rpm"));
    assert!(!dir.path().join("target/release-assets/linux").exists());
    artifact(dir.path(), "mc-server-manager-1.1.7-1.x86_64.rpm");
    let out = tools::collect(dir.path(), "linux").unwrap();
    assert_eq!(
        fs::read(out.join("mc-server-manager_amd64.AppImage")).unwrap(),
        fs::read(out.join("MC-Server-Manager_1.1.7_amd64.AppImage")).unwrap()
    );
    assert_eq!(fs::read(out.join("LICENSE")).unwrap(), b"license fixture");
    assert!(tools::collect(dir.path(), "linux").is_err());
}

#[test]
fn artifacts_reject_stale_empty_unsafe_and_colliding_names() {
    for bad in [
        "old_1.1.70_amd64.deb",
        "bad;_1.1.7_amd64.deb",
        "empty_1.1.7_amd64.deb",
    ] {
        let dir = fixture();
        artifact(dir.path(), bad);
        if bad.starts_with("empty") {
            fs::write(dir.path().join("target/packages/linux").join(bad), "").unwrap();
        }
        assert!(tools::collect(dir.path(), "linux").is_err());
    }
    let dir = fixture();
    for name in [
        "mc_1.1.7_amd64.AppImage",
        "mc-1.1.7-1.rpm",
        "a b_1.1.7_amd64.deb",
        "a-b_1.1.7_amd64.deb",
    ] {
        artifact(dir.path(), name);
    }
    assert!(tools::collect(dir.path(), "linux")
        .unwrap_err()
        .contains("collision"));
}

#[test]
fn generated_config_is_owned_new_and_root_relative() {
    let dir = fixture();
    fs::create_dir(dir.path().join("packaging")).unwrap();
    fs::copy(
        root().join("packaging/packager-windows.json"),
        dir.path().join("packaging/packager-windows.json"),
    )
    .unwrap();
    let path = tools::generate(dir.path(), "windows").unwrap();
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(value["version"], "1.1.7");
    assert!(tools::generate(dir.path(), "windows").is_err());
}

#[test]
fn windows_collection_requires_both_localized_installers() {
    let dir = fixture();
    let input = dir.path().join("target/packages/windows");
    fs::create_dir(&input).unwrap();
    for name in [
        "mc-server-manager_1.1.7_x64-setup.exe",
        "mc-server-manager_1.1.7_x64_en-US.msi",
    ] {
        fs::write(input.join(name), "installer fixture only").unwrap();
    }
    assert!(tools::collect(dir.path(), "windows")
        .unwrap_err()
        .contains("ru-RU"));
    fs::write(
        input.join("mc-server-manager_1.1.7_x64_ru-RU.msi"),
        "installer fixture only",
    )
    .unwrap();
    let out = tools::collect(dir.path(), "windows").unwrap();
    assert!(out.join("mc-server-manager_1.1.7_x64_ru-RU.msi").is_file());
}
