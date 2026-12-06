//! Build contracts and real helper regressions, no GUI or external packager.
#[path = "../../packaging/tools.rs"]
mod tools;

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

const ORIGINAL_GPL_BYTES: usize = 34_670;
const ICON_NOTICE_APPENDIX: &str = "\n===============================================================================\nThird-party icon notices (separate from the GNU GPL above)\n===============================================================================\n\nThe following notices apply only to the embedded Lucide/Feather icon artwork.\nThey do not change the application's GPL-3.0-only license.\nCanonical notice block: app/ui/icons/LICENSE (Lucide 0.460.1).\n\n";
const FONT_NOTICE_APPENDIX: &str = "\n===============================================================================\nThird-party editor font notice (separate from the GNU GPL and icon notices above)\n===============================================================================\n\nThe following notice applies only to the embedded DejaVu Sans Mono 2.37 font.\nIt does not change the application's GPL-3.0-only license.\nCanonical notice block: app/ui/fonts/LICENSE.\n\n";
const MONOCRAFT_NOTICE_APPENDIX: &str = "\n===============================================================================\nThird-party Monocraft font notice (separate from the application GNU GPL)\n===============================================================================\n\nMonocraft 4.2.1 Regular and Bold, unmodified official release faces.\nThese font files remain licensed under the SIL Open Font License, Version 1.1,\nnot the application's GPL. Bundling does not relicense the font or the program.\nCanonical notice block: app/ui/fonts/Monocraft-OFL.txt.\n\n";

// Source-text assertions tolerate checkout CRLF, nothing else. In particular,
// bare CR, all other bytes and the complete notice text remain meaningful.
// Never use this normalization for copied payload byte/SHA integrity checks.
fn normalize_notice_newlines(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .enumerate()
        .filter_map(|(index, &byte)| {
            if byte == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                None
            } else {
                Some(byte)
            }
        })
        .collect()
}

fn icon_license_text_matches(license: &[u8], canonical: &[u8]) -> bool {
    let license = normalize_notice_newlines(license);
    let canonical = normalize_notice_newlines(canonical);
    license.len() >= ORIGINAL_GPL_BYTES
        && format!("{:x}", Sha256::digest(&license[..ORIGINAL_GPL_BYTES]))
            == "b6a8bf63ae2c95b0aa256ee774680d7bd18f21f457da75466f7610b3b16acc4e"
        && license[ORIGINAL_GPL_BYTES..]
            == [
                ICON_NOTICE_APPENDIX.as_bytes(),
                canonical.as_slice(),
                FONT_NOTICE_APPENDIX.as_bytes(),
                normalize_notice_newlines(include_bytes!("../ui/fonts/LICENSE")).as_slice(),
                MONOCRAFT_NOTICE_APPENDIX.as_bytes(),
                normalize_notice_newlines(include_bytes!("../ui/fonts/Monocraft-OFL.txt"))
                    .as_slice(),
            ]
            .concat()
        && canonical.starts_with(b"ISC License\n")
        && canonical
            .windows(b"Feather portions".len())
            .any(|w| w == b"Feather portions")
}

#[test]
fn monocraft_notice_requires_full_canonical_copyright_ofl_and_no_trailing_payload() {
    let license = fs::read_to_string(root().join("LICENSE")).unwrap();
    let canonical = fs::read(root().join("app/ui/icons/LICENSE")).unwrap();
    let ofl = fs::read_to_string(root().join("app/ui/fonts/Monocraft-OFL.txt")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(ofl.as_bytes())),
        "f69c147003e052dbc9d96c40a9f73647e72766cfda95a597b94ed827fe25acb1"
    );
    assert!(icon_license_text_matches(license.as_bytes(), &canonical));
    assert!(
        license.ends_with(&ofl),
        "complete canonical OFL is the exact last block"
    );
    let copyright = ofl.lines().next().unwrap();
    let missing_copyright = license.replace(copyright, "");
    let altered_ofl = license.replace("may be sold by itself.", "may be sold separately.");
    let truncated_ofl = license[..license.len() - 40].to_string();
    let trailing_payload = format!("{license}unapproved trailing payload\n");
    let missing_ofl = license.strip_suffix(&ofl).unwrap().to_string();
    for (name, invalid) in [
        ("missing copyright", missing_copyright),
        ("altered OFL", altered_ofl),
        ("truncated OFL", truncated_ofl),
        ("extra tail", trailing_payload),
        ("missing OFL", missing_ofl),
    ] {
        assert_ne!(
            invalid, license,
            "negative fixture actually changed: {name}"
        );
        assert!(
            !icon_license_text_matches(invalid.as_bytes(), &canonical),
            "{name}"
        );
        assert!(
            !icon_license_text_matches(invalid.replace('\n', "\r\n").as_bytes(), &canonical),
            "CRLF {name}"
        );
    }
}

#[test]
fn editor_font_is_unmodified_licensed_and_covers_equal_width_latin_cyrillic_greek() {
    let font = fs::read(root().join("app/ui/fonts/DejaVuSansMono.ttf")).unwrap();
    assert_eq!(font.len(), 343096);
    assert_eq!(
        format!("{:x}", Sha256::digest(&font)),
        "9d9bfebceb1c3f6f4ad383ded568a6926086208f43f7f92f92f7e93a1383fa38"
    );
    // Tiny read-only SFNT inspection, no new font/parser dependency. Tests the
    // distributed bytes, not a guessed family string or availability on the OS.
    fn u16_at(b: &[u8], i: usize) -> u16 {
        u16::from_be_bytes(b[i..i + 2].try_into().unwrap())
    }
    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_be_bytes(b[i..i + 4].try_into().unwrap())
    }
    let table = |tag: &[u8]| {
        let i = (0..usize::from(u16_at(&font, 4)))
            .map(|i| 12 + 16 * i)
            .find(|i| &font[*i..*i + 4] == tag)
            .unwrap();
        let start = u32_at(&font, i + 8) as usize;
        &font[start..start + u32_at(&font, i + 12) as usize]
    };
    let names = table(b"name");
    let mut license = None;
    let mut family = None;
    for i in 0..usize::from(u16_at(names, 2)) {
        let at = 6 + 12 * i;
        if u16_at(names, at) == 3 && u16_at(names, at + 4) == 1033 {
            let id = u16_at(names, at + 6);
            let start = usize::from(u16_at(names, 4)) + usize::from(u16_at(names, at + 10));
            let len = usize::from(u16_at(names, at + 8));
            let words = names[start..start + len]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b))
                .collect::<Vec<_>>();
            let text = String::from_utf16(&words).unwrap();
            if id == 13 {
                license = Some(text);
            } else if id == 1 {
                family = Some(text);
            }
        }
    }
    assert_eq!(family.as_deref(), Some("DejaVu Sans Mono"));
    assert_eq!(
        license.unwrap().trim_end(),
        String::from_utf8(normalize_notice_newlines(
            &fs::read(root().join("app/ui/fonts/LICENSE")).unwrap()
        ))
        .unwrap()
        .trim_end()
    );
    let distributed = fs::read(root().join("LICENSE")).unwrap();
    assert!(icon_license_text_matches(
        &distributed,
        &fs::read(root().join("app/ui/icons/LICENSE")).unwrap()
    ));
    let mut corrupted = distributed.clone();
    *corrupted.last_mut().unwrap() = b'X';
    assert!(
        !icon_license_text_matches(
            &corrupted,
            &fs::read(root().join("app/ui/icons/LICENSE")).unwrap()
        ),
        "font notice corruption is not ignored"
    );
    let hhea = table(b"hhea");
    assert_eq!(
        u16_at(hhea, 8),
        0,
        "embedded face has zero leading for integral line-box calibration"
    );
    let cmap = table(b"cmap");
    let sub = (0..usize::from(u16_at(cmap, 2)))
        .map(|i| 4 + 8 * i)
        .find_map(|i| {
            let start = u32_at(cmap, i + 4) as usize;
            (u16_at(cmap, start) == 4).then_some(&cmap[start..])
        })
        .unwrap();
    let count = usize::from(u16_at(sub, 6)) / 2;
    let glyph = |ch: char| {
        let c = ch as u16;
        let i = (0..count).find(|i| c <= u16_at(sub, 14 + 2 * i)).unwrap();
        let start = u16_at(sub, 16 + 2 * count + 2 * i);
        assert!(c >= start, "missing {ch}");
        let delta = u16_at(sub, 16 + 4 * count + 2 * i);
        let range_at = 16 + 6 * count + 2 * i;
        let range = u16_at(sub, range_at);
        let g = if range == 0 {
            c.wrapping_add(delta)
        } else {
            let g = u16_at(
                sub,
                range_at + usize::from(range) + usize::from(c - start) * 2,
            );
            if g == 0 {
                0
            } else {
                g.wrapping_add(delta)
            }
        };
        assert_ne!(g, 0, "missing {ch}");
        usize::from(g)
    };
    let hmtx = table(b"hmtx");
    let n = usize::from(u16_at(hhea, 34));
    let advances = "iW0.ЖяΩλ"
        .chars()
        .map(|c| u16_at(hmtx, 4 * glyph(c).min(n - 1)))
        .collect::<Vec<_>>();
    assert!(advances.iter().all(|w| *w == advances[0]));
    assert!(advances[0] > 0);
}

#[test]
fn distributed_icon_notices_preserve_original_gpl_and_match_canonical_bytes() {
    let license = fs::read(root().join("LICENSE")).unwrap();
    let canonical = fs::read(root().join("app/ui/icons/LICENSE")).unwrap();
    assert!(
        icon_license_text_matches(&license, &canonical),
        "The original GPL prefix and complete canonical ISC/Feather MIT appendix must match"
    );
    // Reading the current canonical file (not a duplicated test literal) means
    // an upstream-notice edit fails unless the distributed root copy follows.
}

#[test]
fn icon_notice_text_comparison_accepts_checkout_newlines_but_rejects_changes() {
    assert_eq!(normalize_notice_newlines(b"a\r\nb\rc\n"), b"a\nb\rc\n");
    let license = normalize_notice_newlines(&fs::read(root().join("LICENSE")).unwrap());
    let canonical =
        normalize_notice_newlines(&fs::read(root().join("app/ui/icons/LICENSE")).unwrap());
    let as_crlf = |bytes: &[u8]| {
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes()
    };
    let crlf_license = as_crlf(&license);
    let crlf_canonical = as_crlf(&canonical);
    assert!(
        icon_license_text_matches(&license, &canonical),
        "LF originals"
    );
    assert!(
        icon_license_text_matches(&crlf_license, &crlf_canonical),
        "Valid CRLF checkout must preserve the frozen LF GPL length/hash and complete notices"
    );
    assert!(
        icon_license_text_matches(&license, &crlf_canonical),
        "Mixed checkout: LF root/CRLF canonical"
    );
    assert!(
        icon_license_text_matches(&crlf_license, &canonical),
        "Mixed checkout: CRLF root/LF canonical"
    );
    assert_ne!(Sha256::digest(&license), Sha256::digest(&crlf_license));
    let staging = tempfile::tempdir().unwrap();
    for (name, payload) in [("lf", &license), ("crlf", &crlf_license)] {
        let source = staging.path().join(format!("{name}-LICENSE"));
        fs::write(&source, payload).unwrap();
        stage_license(&source, &staging.path().join(name).join("LICENSE"), payload);
    }

    let mut altered_gpl = license.clone();
    altered_gpl[0] = b'X';
    assert!(!icon_license_text_matches(&altered_gpl, &canonical));
    let root_text = String::from_utf8(license.clone()).unwrap();
    let altered_notice =
        root_text.replace("held by Lucide Contributors", "held by Xucide Contributors");
    assert_ne!(altered_notice.as_bytes(), license);
    assert!(!icon_license_text_matches(
        altered_notice.as_bytes(),
        &canonical
    ));
    let missing_permission = root_text.replace(
        "Permission to use, copy, modify, and/or distribute this software for any\n",
        "",
    );
    assert_ne!(missing_permission.as_bytes(), license);
    assert!(!icon_license_text_matches(
        missing_permission.as_bytes(),
        &canonical
    ));
    let bare_cr = root_text.replacen("GNU", "G\rNU", 1);
    assert!(
        !icon_license_text_matches(bare_cr.as_bytes(), &canonical),
        "Bare CR is meaningful, not whitespace to discard"
    );
    for invalid in [
        altered_gpl.as_slice(),
        altered_notice.as_bytes(),
        missing_permission.as_bytes(),
        bare_cr.as_bytes(),
    ] {
        assert!(
            !icon_license_text_matches(&as_crlf(invalid), &crlf_canonical),
            "Invalid contents must also fail under CRLF checkout"
        );
    }
}

fn stage_license(source: &Path, target: &Path, expected: &[u8]) {
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(source, target).unwrap();
    let staged = fs::read(target).unwrap();
    assert_eq!(Sha256::digest(&staged), Sha256::digest(expected));
    assert_eq!(staged, expected);
    let ofl = fs::read(root().join("app/ui/fonts/Monocraft-OFL.txt")).unwrap();
    // LF and CRLF checkout staging retain their exact source bytes above;
    // after newline-only normalization they contain the complete canonical OFL.
    assert!(normalize_notice_newlines(&staged).ends_with(&normalize_notice_newlines(&ofl)));
    assert!(icon_license_text_matches(
        &staged,
        &fs::read(root().join("app/ui/icons/LICENSE")).unwrap()
    ));
}

#[test]
fn all_existing_distribution_paths_reuse_the_complete_root_license_payload() {
    // Mapping/staging/collector regression, NOT a native installer/package build.
    let root = root().canonicalize().unwrap();
    let bytes = fs::read(root.join("LICENSE")).unwrap();
    let staged = tempfile::tempdir().unwrap();
    let license_path = root.join("LICENSE");
    for platform in ["linux", "windows"] {
        let config = tools::config(&root, platform).unwrap();
        assert_eq!(config["licenseFile"], license_path.to_str().unwrap());
        if platform == "linux" {
            for kind in ["appimage", "deb"] {
                let target = config[kind]["files"][license_path.to_str().unwrap()]
                    .as_str()
                    .unwrap();
                assert_eq!(target, "usr/share/licenses/mc-server-manager/LICENSE");
                stage_license(
                    &license_path,
                    &staged.path().join(kind).join(target),
                    &bytes,
                );
            }
        } else {
            assert_eq!(config["formats"], serde_json::json!(["nsis", "wix"]));
            assert_eq!(
                config["wix"]["languages"],
                serde_json::json!(["en-US", "ru-RU"])
            );
            let resources = config["resources"].as_array().unwrap();
            let licenses = resources
                .iter()
                .filter(|r| r["target"] == "LICENSE")
                .collect::<Vec<_>>();
            assert_eq!(licenses.len(), 1);
            let source = Path::new(licenses[0]["src"].as_str().unwrap());
            assert_eq!(source, license_path);
            for format in ["nsis", "wix-en-US", "wix-ru-RU"] {
                stage_license(source, &staged.path().join(format).join("LICENSE"), &bytes);
            }
        }
    }
    let rpm_script = fs::read_to_string(root.join("scripts/build-rpm.sh")).unwrap();
    assert!(rpm_script.contains(
        "install -m644 LICENSE README.md packaging/brassmc.desktop packaging/zincmc.desktop packaging/mc-server-manager.desktop packaging/dev.mcsm.manager.desktop \"$stage/payload/\""
    ));
    let spec = fs::read_to_string(root.join("packaging/mc-server-manager.spec")).unwrap();
    assert!(spec.contains("install -Dm644 %{mcsm_payload}/LICENSE %{buildroot}%{_datadir}/licenses/mc-server-manager/LICENSE"));
    assert!(spec.contains("%license %{_datadir}/licenses/mc-server-manager/LICENSE"));
    stage_license(
        &license_path,
        &staged.path().join("rpm-stage/payload/LICENSE"),
        &bytes,
    );
    stage_license(
        &staged.path().join("rpm-stage/payload/LICENSE"),
        &staged
            .path()
            .join("rpm/usr/share/licenses/mc-server-manager/LICENSE"),
        &bytes,
    );
    let nix = fs::read_to_string(root.join("flake.nix")).unwrap();
    assert!(
        nix.contains("install -Dm644 ${./LICENSE} $out/share/licenses/mc-server-manager/LICENSE")
    );
    stage_license(
        &license_path,
        &staged
            .path()
            .join("nix/share/licenses/mc-server-manager/LICENSE"),
        &bytes,
    );

    // Existing extraction gates remain mandatory byte/SHA checks of the SAME
    // root file, not a separate stale notice or a cargo-packager MIT alias.
    let linux_inspect = fs::read_to_string(root.join("scripts/inspect-linux-packages.sh")).unwrap();
    assert!(linux_inspect
        .contains("cmp LICENSE \"$payload/usr/share/licenses/mc-server-manager/LICENSE\""));
    let win_inspect =
        fs::read_to_string(root.join("scripts/inspect-windows-packages.ps1")).unwrap();
    assert!(win_inspect.contains("@('LICENSE', 'README.md', 'LICENSE_MIT', 'icon.ico')"));
    assert!(win_inspect
        .contains("$expected = (Get-FileHash (Join-Path $root $source) -Algorithm SHA256).Hash"));
    assert!(win_inspect.contains(
        "if ((Get-FileHash $file.FullName -Algorithm SHA256).Hash -ne $expected) { throw"
    ));

    // Exercise the real existing collector with the actual notice-bearing
    // LICENSE, while all installer bodies are explicitly inert fixture bytes.
    for platform in ["linux", "windows"] {
        let fixture = fixture();
        fs::copy(&license_path, fixture.path().join("LICENSE")).unwrap();
        let input = fixture.path().join(format!("target/packages/{platform}"));
        fs::create_dir_all(&input).unwrap();
        let names: &[&str] = if platform == "linux" {
            &[
                "mc_1.1.7_amd64.AppImage",
                "mc_1.1.7_amd64.deb",
                "mc-1.1.7-1.x86_64.rpm",
            ]
        } else {
            &[
                "mc_1.1.7_x64-setup.exe",
                "mc_1.1.7_x64_en-US.msi",
                "mc_1.1.7_x64_ru-RU.msi",
            ]
        };
        for name in names {
            fs::write(
                input.join(name),
                b"Inert packaging-helper test fixture, not a native installer",
            )
            .unwrap();
        }
        let output = tools::collect(fixture.path(), platform).unwrap();
        assert_eq!(
            Sha256::digest(fs::read(output.join("LICENSE")).unwrap()),
            Sha256::digest(&bytes)
        );
        assert_eq!(fs::read(output.join("LICENSE")).unwrap(), bytes);
    }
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
    let license = String::from_utf8(normalize_notice_newlines(
        &fs::read(root.join("LICENSE")).unwrap(),
    ))
    .unwrap();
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
        assert_eq!(config["productName"], "BrassMC");
        assert_eq!(config["name"], "brassmc");
        assert_eq!(
            config["binaries"][0]["path"],
            if platform == "windows" {
                "mc-server-manager"
            } else {
                "brassmc"
            }
        );
        assert_eq!(
            config["binaries"][1]["path"],
            if platform == "windows" {
                "brassmc"
            } else {
                "mc-server-manager"
            }
        );
        assert_eq!(config["binaries"][0]["main"], true);
        assert_eq!(config["binaries"][2]["path"], "zincmc");
        assert_eq!(config["binaries"][2]["main"], false);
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
            for resource in config["resources"].as_array().unwrap() {
                let source = Path::new(resource["src"].as_str().unwrap());
                let destination = Path::new(resource["target"].as_str().unwrap());
                assert!(source.is_absolute() && source.is_file());
                assert_eq!(source.file_name(), destination.file_name());
            }
            assert_eq!(
                config["resources"][0]["src"],
                root.join("LICENSE").to_string_lossy().as_ref()
            );
            assert!(config["nsis"].get("appdataPaths").is_none());
            assert_eq!(config["nsis"]["installMode"], "currentUser");
            assert_eq!(
                config["nsis"]["languages"],
                serde_json::json!(["English", "Russian"])
            );
            assert_eq!(config["nsis"]["displayLanguageSelector"], true);
            assert!(config["nsis"]["customLanguageFiles"]
                .get("English")
                .is_none());
            for path in [
                &config["nsis"]["installerIcon"],
                &config["nsis"]["template"],
                &config["nsis"]["customLanguageFiles"]["Russian"],
            ] {
                let path = Path::new(path.as_str().unwrap());
                assert!(path.is_absolute() && path.is_file());
            }
        }
    }
    assert!(tools::config(&root, "../escape").is_err());
    tools::run(vec!["version".into()]).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn appimage_permission_workaround_regressions_run_offline() {
    // Real helper/real cp in owned fixtures, not a native AppImage build.
    let status = std::process::Command::new("python3")
        .args(["-B", "scripts/test_linux_packager.py"])
        .current_dir(root())
        .status()
        .unwrap();
    assert!(status.success(), "offline AppRun regressions: {status}");
    let driver = fs::read_to_string(root().join("scripts/package-linux.sh")).unwrap();
    assert!(driver.contains("python3 -B scripts/run-linux-packager.py \"$config\""));
    let inspector = fs::read_to_string(root().join("scripts/inspect-linux-packages.sh")).unwrap();
    assert!(inspector.contains("stat -c '%a' \"$stage/appimage/squashfs-root/AppRun\""));
    assert!(inspector.contains("test ! -L \"$stage/appimage/squashfs-root/AppRun\""));
    for file in [
        "scripts/package-linux.sh",
        "scripts/run-linux-packager.py",
        "scripts/inspect-linux-packages.sh",
        "packaging/packager-linux.json",
    ] {
        assert!(
            !fs::read_to_string(root().join(file))
                .unwrap()
                .contains("--no-check-permissions"),
            "permission checks must stay enabled: {file}"
        );
    }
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
    fs::create_dir_all(dir.path().join("packaging/windows")).unwrap();
    fs::write(
        dir.path().join("packaging/windows/LICENSE_MIT"),
        "third-party license fixture",
    )
    .unwrap();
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
        fs::read(out.join("brassmc_1.1.7_amd64.AppImage")).unwrap()
    );
    assert_eq!(
        fs::read(out.join("zincmc_amd64.AppImage")).unwrap(),
        fs::read(out.join("mc-server-manager_amd64.AppImage")).unwrap()
    );
    assert_eq!(
        fs::read(out.join("brassmc_amd64.AppImage")).unwrap(),
        fs::read(out.join("mc-server-manager_amd64.AppImage")).unwrap()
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

fn windows_fixture() -> tempfile::TempDir {
    let dir = fixture();
    fs::copy(
        root().join("packaging/packager-windows.json"),
        dir.path().join("packaging/packager-windows.json"),
    )
    .unwrap();
    for name in ["installer.nsi", "Russian.nsh", "LICENSE_MIT"] {
        fs::copy(
            root().join("packaging/windows").join(name),
            dir.path().join("packaging/windows").join(name),
        )
        .unwrap();
    }
    fs::create_dir_all(dir.path().join("app/icons")).unwrap();
    fs::copy(
        root().join("app/icons/icon.ico"),
        dir.path().join("app/icons/icon.ico"),
    )
    .unwrap();
    dir
}

#[test]
fn generated_config_is_owned_new_and_root_relative() {
    let dir = windows_fixture();
    let path = tools::generate(dir.path(), "windows").unwrap();
    // The generated config lives elsewhere, as does the caller (the real repo
    // cwd, not this fixture). Relative paths would resolve to the wrong tree.
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["version"], "1.1.7");
    let icon = Path::new(value["nsis"]["installerIcon"].as_str().unwrap());
    assert!(icon.is_absolute());
    assert_eq!(icon, dir.path().join("app/icons/icon.ico"));
    assert_eq!(
        fs::read(icon).unwrap(),
        fs::read(root().join("app/icons/icon.ico")).unwrap()
    );
    let license = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|resource| resource["target"] == "LICENSE_MIT")
        .unwrap();
    let source = Path::new(license["src"].as_str().unwrap());
    assert_eq!(source, dir.path().join("packaging/windows/LICENSE_MIT"));
    assert_eq!(
        fs::read(source).unwrap(),
        fs::read(root().join("packaging/windows/LICENSE_MIT")).unwrap()
    );
    for (field, file) in [
        (&value["nsis"]["template"], "installer.nsi"),
        (
            &value["nsis"]["customLanguageFiles"]["Russian"],
            "Russian.nsh",
        ),
    ] {
        let resolved = path.parent().unwrap().join(field.as_str().unwrap());
        let expected = dir.path().join("packaging/windows").join(file);
        assert_eq!(resolved, expected);
        assert_eq!(fs::read(&resolved).unwrap(), fs::read(expected).unwrap());
    }
    assert!(tools::generate(dir.path(), "windows").is_err());
}

#[test]
fn wix_rejects_basename_changes_for_every_resource_before_config_is_written() {
    let template: serde_json::Value =
        serde_json::from_slice(&fs::read(root().join("packaging/packager-windows.json")).unwrap())
            .unwrap();
    for formats in [
        serde_json::json!(["nsis", "wix"]),
        serde_json::json!(["wix"]),
    ] {
        for index in 0..template["resources"].as_array().unwrap().len() {
            let dir = windows_fixture();
            let mut config = template.clone();
            config["formats"] = formats.clone();
            let original = config["resources"][index]["target"].as_str().unwrap();
            let renamed = if original == "LICENSE_MIT" {
                // Reproduce the real CI mismatch as well as arbitrary renames.
                "cargo-packager-LICENSE_MIT".into()
            } else {
                format!("licenses/renamed-{original}")
            };
            config["resources"][index]["target"] = renamed.into();
            fs::write(
                dir.path().join("packaging/packager-windows.json"),
                serde_json::to_vec(&config).unwrap(),
            )
            .unwrap();
            let error = tools::generate(dir.path(), "windows").unwrap_err();
            assert!(error.contains("0.11.8 WiX does not support resource file renames"));
            assert!(!dir.path().join("target/package-config").exists());
        }
    }
}

#[test]
fn wix_directory_relocation_and_nsis_only_file_renames_remain_allowed() {
    let dir = windows_fixture();
    let path = dir.path().join("packaging/packager-windows.json");
    let mut template: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let index = template["resources"]
        .as_array()
        .unwrap()
        .iter()
        .position(|resource| resource["target"] == "LICENSE_MIT")
        .unwrap();
    for formats in [
        serde_json::json!(["nsis", "wix"]),
        serde_json::json!(["wix"]),
        serde_json::json!(["nsis"]),
    ] {
        template["formats"] = formats.clone();
        let target = if formats == serde_json::json!(["nsis"]) {
            "licenses/renamed-mit-notice.txt"
        } else {
            "licenses/LICENSE_MIT"
        };
        template["resources"][index]["target"] = target.into();
        fs::write(&path, serde_json::to_vec(&template).unwrap()).unwrap();
        let config = tools::config(dir.path(), "windows").unwrap();
        assert_eq!(config["resources"][index]["target"], target);
        assert_eq!(
            fs::read(config["resources"][index]["src"].as_str().unwrap()).unwrap(),
            fs::read(root().join("packaging/windows/LICENSE_MIT")).unwrap()
        );
    }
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
    assert!(out.join("brassmc_1.1.7_x64_ru-RU.msi").is_file());
    assert_eq!(
        fs::read(out.join("cargo-packager-LICENSE_MIT")).unwrap(),
        b"third-party license fixture"
    );
}

fn lang_strings(text: &str, language: &str) -> std::collections::BTreeMap<String, String> {
    let mut strings = std::collections::BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("LangString") {
            continue;
        }
        let name = fields.next().unwrap();
        let lang = fields.next().unwrap();
        if lang != format!("${{LANG_{language}}}") {
            continue;
        }
        let value = fields.collect::<Vec<_>>().join(" ");
        assert!(value.starts_with('"') && value.ends_with('"'), "{line}");
        assert!(!value.trim_matches('"').trim().is_empty(), "{name}");
        assert!(strings.insert(name.into(), value).is_none(), "{name}");
    }
    strings
}

#[test]
fn nsis_languages_cover_every_actual_template_reference_and_upstream_supplement() {
    let root = root();
    let template = fs::read_to_string(root.join("packaging/windows/installer.nsi"))
        .unwrap()
        .replace("\r\n", "\n");
    let english = fs::read_to_string(root.join("packaging/windows/tests/English.nsh")).unwrap();
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(english.replace("\r\n", "\n").as_bytes())
        ),
        "1421d5dff3dc4135a7579a33cc09ed7854290c0c9e210e2f42bfa3ebf05f1f52",
        "Translation inventory must remain the pinned upstream supplement"
    );
    let russian = fs::read(root.join("packaging/windows/Russian.nsh")).unwrap();
    assert!(russian.starts_with(&[0xef, 0xbb, 0xbf]), "NSIS UTF-8 BOM");
    let russian = String::from_utf8(russian).unwrap();
    let upstream = lang_strings(&english, "ENGLISH");
    assert_eq!(upstream.len(), 21);
    let supplement = lang_strings(&russian, "RUSSIAN");
    assert_eq!(
        upstream.keys().collect::<Vec<_>>(),
        supplement.keys().collect::<Vec<_>>()
    );
    // This derives requirements from the actual production template, not a
    // second hand-written list that could repeat the missing-key bug.
    let references: std::collections::BTreeSet<_> = template
        .split("$(")
        .skip(1)
        .map(|part| part.split_once(')').unwrap().0)
        .filter(|name| !name.starts_with('^')) // NSIS built-in $(^RTL)
        .collect();
    for (language, mut strings) in [("ENGLISH", upstream), ("RUSSIAN", supplement)] {
        for (name, value) in lang_strings(&template, language) {
            assert!(strings.insert(name, value).is_none());
        }
        for name in &references {
            assert!(strings.contains_key(*name), "missing {language} {name}");
        }
    }
    assert!(references.contains("choowHowToInstall"));
}

#[test]
fn nsis_guard_is_used_by_production_and_native_harness_without_msi_flags_or_deletion() {
    // Structural regression only. Actual NSIS execution is a separate Windows
    // CI harness, not proof that native maintenance UI was exercised here.
    let root = root();
    let template = fs::read_to_string(root.join("packaging/windows/installer.nsi"))
        .unwrap()
        .replace("\r\n", "\n");
    let guard = template
        .split_once("; BEGIN MCSM_UPGRADE_GUARD\n")
        .unwrap()
        .1
        .split_once("; END MCSM_UPGRADE_GUARD")
        .unwrap()
        .0;
    assert!(!guard.contains("Delete ") && !guard.contains("WriteReg"));
    assert!(guard.contains("ExecWait '\"$PreviousUninstaller\" /P _?=$PreviousInstallDir'"));
    assert!(guard.contains(
        "Function RestorePreviousInstallLocation\n  Call ResolvePreviousNsisUninstaller"
    ));
    let resolver = guard
        .split_once("Function ResolvePreviousNsisUninstaller\n")
        .unwrap()
        .1
        .split_once("FunctionEnd")
        .unwrap()
        .0;
    assert!(resolver.contains("StrCmp $0 \"${PRODUCTNAME}\" mcsm_display_owned"));
    assert!(resolver.contains("StrCmp $0 \"${LEGACYPRODUCTNAME}\" 0 mcsm_resolve_done"));
    assert!(template.contains("!define UNINSTKEY \"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${LEGACYPRODUCTNAME}\""));
    assert!(template
        .contains("!define MANUPRODUCTKEY \"Software\\${MANUFACTURER}\\${LEGACYPRODUCTNAME}\""));
    // The executable path itself may normalize successfully at a drive root.
    // Its DERIVED parent must be normalized and rejected if empty, before any
    // existence checks, registry-root comparisons or valid/fallback assignment.
    // This is source-policy coverage, not a native pathological-root execution.
    let parent_validation = resolver
        .find("${GetParent} \"$0\" $2\n  Push $2\n  Call McsmNormalizePath\n  Pop $2\n  StrCmp $2 \"\" mcsm_resolve_done")
        .unwrap();
    for use_after_validation in [
        "IfFileExists \"$0\"",
        "IfFileExists \"$2\\${MAINBINARYNAME}.exe\"",
        "StrCpy $PreviousUninstaller $0",
        "StrCmp $0 $2 mcsm_root_found",
        "StrCpy $0 $2",
        "StrCpy $PreviousUninstallValid 1",
    ] {
        assert!(
            parent_validation < resolver.find(use_after_validation).unwrap(),
            "derived parent must be rejected before {use_after_validation}"
        );
    }
    let page = template
        .split_once("Function PageLeaveReinstall\n")
        .unwrap()
        .1
        .split_once("FunctionEnd")
        .unwrap()
        .0;
    assert!(page.contains("Call ResolvePreviousNsisUninstaller"));
    assert!(page.contains("Call RunPreviousNsisUninstaller"));
    assert!(page.contains("ExecWait '$R1' $0"));
    assert!(!page.contains("ExecWait '$R1 /P"));
    assert!(page.contains("ShowWindow $HWNDPARENT ${SW_SHOW}"));
    assert!(!page.contains("Quit") && !page.contains("RMDir /r"));
    assert!(!page.contains("Delete $R1"));
    let harness =
        fs::read_to_string(root.join("packaging/windows/tests/upgrade-guard.nsi")).unwrap();
    assert!(harness.contains("!include \"upgrade-guard.nsh\""));
    assert!(harness.contains("Call ResolvePreviousNsisUninstaller"));
    assert!(harness.contains("Call RunPreviousNsisUninstaller"));
    let driver = fs::read_to_string(root.join("scripts/test-windows-upgrade-guard.ps1")).unwrap();
    assert!(driver.contains("; BEGIN MCSM_UPGRADE_GUARD"));
    assert!(driver.contains("; END MCSM_UPGRADE_GUARD"));
}

#[test]
fn native_guard_has_phase_diagnostics_and_a_required_fast_isolated_ci_job() {
    // Source-policy assertions only, not PowerShell parsing or native execution.
    let root = root();
    let harness = fs::read_to_string(root.join("packaging/windows/tests/upgrade-guard.nsi"))
        .unwrap()
        .replace("\r\n", "\n");
    for phase in [
        "resolve.valid",
        "resolve.root",
        "resolve.exe",
        "invoke.exit",
        "observed-root.read",
        "case.20.restored-root",
    ] {
        assert!(harness.contains(phase), "missing diagnostic phase {phase}");
    }
    assert!(harness.contains("actual=[${actual}] expected=[${expected}]"));
    assert!(harness.contains("FileWriteUTF16LE /BOM $TestLog"));
    assert!(harness.contains("FileReadUTF16LE $0 $1"));
    assert!(harness.contains("FileWriteUTF16LE $0 \"$INSTDIR\""));
    let created = harness.find("CreateDirectory \"${OLDROOT}\"").unwrap();
    let normalized = harness
        .find("GetFullPathName $TestOldRoot \"${OLDROOT}\"")
        .unwrap();
    let validated = harness.find("\"setup.root.identity\"").unwrap();
    let written = harness
        .find("WriteUninstaller \"$TestOldRoot\\uninstall.exe\"")
        .unwrap();
    assert!(created < normalized && normalized < validated && validated < written);
    assert!(harness.contains("Call TraceOwnedState"));
    assert!(harness.contains("FileOpen $0 \"${STAGEDIR}\\child.log\" w"));
    assert!(harness.contains("SetErrorLevel 91"));

    let driver = fs::read_to_string(root.join("scripts/test-windows-upgrade-guard.ps1")).unwrap();
    assert!(driver.contains("586855a743a6e0ade203d8758af303a48ee0716b"));
    assert!(driver.contains(
        "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.9/nsis-3.09.zip"
    ));
    assert!(
        driver.find("if ($actualHash -ne $nsisSha1)").unwrap()
            < driver.find("Expand-Archive").unwrap()
    );
    assert!(driver.contains("$entryPath.StartsWith($prefix"));
    assert!(driver.contains("RUNNER_ENVIRONMENT -ne 'github-hosted'"));
    assert!(!driver.contains("LOCALAPPDATA"));
    assert!(driver.contains("-Tail 12 -Encoding $Encoding"));
    assert!(driver.contains("-Raw -Encoding Unicode"));
    assert!(driver.contains("::error title=Native NSIS guard::"));
    assert!(driver.contains("$text.Length -gt 2000"));
    assert!(driver.contains("$process.Kill($true)"));
    assert!(driver.contains("Remove-Item -LiteralPath $registryPath"));

    let workflow = fs::read_to_string(root.join(".github/workflows/build.yml"))
        .unwrap()
        .replace("\r\n", "\n");
    let guard_job = workflow
        .split_once("\n  windows-installer-guard:\n")
        .unwrap()
        .1
        .split_once("\n  windows:\n")
        .unwrap()
        .0;
    assert!(!guard_job.contains("needs:") && !guard_job.contains("if: github.event_name"));
    assert!(!guard_job.contains("cargo ") && !guard_job.contains("rust-toolchain"));
    assert!(guard_job.contains("run: ./scripts/test-windows-upgrade-guard.ps1"));
    assert!(guard_job.contains("persist-credentials: false"));
    assert!(guard_job.contains("if: always()"));
    assert!(guard_job.contains("path: .opencode/tmp/windows-upgrade-guard/*/*.log"));
    assert!(!guard_job.contains("continue-on-error"));
    let windows_job = workflow
        .split_once("\n  windows:\n")
        .unwrap()
        .1
        .split_once("\n  nix:\n")
        .unwrap()
        .0;
    assert!(windows_job.contains("needs: [checks, windows-installer-guard]"));
    assert!(!windows_job.contains("test-windows-upgrade-guard.ps1"));
}
