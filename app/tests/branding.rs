//! Rebrand contracts, actual asset decoding and synthetic compatibility fixtures.
//! No production settings load, native installer, display or external I/O.
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn png(name: &str) -> image::RgbaImage {
    image::open(root().join("app/icons").join(name))
        .unwrap()
        .into_rgba8()
}

#[test]
fn approved_a_pixel_identity_and_all_transparent_platform_sizes() {
    let approved = fs::read(root().join("app/icons/approved-a.png")).unwrap();
    assert_eq!(
        hash(&approved),
        "c799276f14ffd67a905b8f4866347ff4b90f991f3ec7518a9513d6576aa584f6"
    );
    let source = fs::read(root().join("icons/program-icon2.png")).unwrap();
    assert_eq!(
        hash(&source),
        "aa27b3e72c9b6e71963be2ba53c83eabb4a7276bf711e7b77deebc51c5eb17cb"
    );
    assert_eq!(
        source,
        fs::read(root().join("app/icons/approved-program-icon2.png")).unwrap()
    );
    // Historical originals stay pinned above. Active input is exact approved A.
    let source = fs::read(root().join("app/icons/approved-brass-a.png")).unwrap();
    assert_eq!(
        hash(&source),
        "13886ec3650977e4d565c1d7ed565d295a48211f13c7fe3bb4b7c9f103ed4d90"
    );
    let mut original = image::load_from_memory(&source).unwrap().into_rgba8();
    for p in original.pixels_mut() {
        if p[3] == 0 {
            *p = image::Rgba([0, 0, 0, 0]);
        }
    }
    assert_eq!(
        original,
        png("16x16.png"),
        "exact approved palette/alpha/grid"
    );
    let vector = fs::read(root().join("app/icons/icon.svg")).unwrap();
    let tree = resvg::usvg::Tree::from_data(&vector, &Default::default()).unwrap();
    let mut pixels = resvg::tiny_skia::Pixmap::new(16, 16).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(16. / 256., 16. / 256.),
        &mut pixels.as_mut(),
    );
    assert_eq!(
        pixels.data(),
        original.as_raw(),
        "SVG preserves approved pixels"
    );
    for size in [16, 20, 24, 32, 48, 64, 128, 256, 512, 1024] {
        let image = png(&format!("{size}x{size}.png"));
        assert_eq!(image.dimensions(), (size, size));
        for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
            assert_eq!(
                image.get_pixel(x, y).0,
                [0, 0, 0, 0],
                "no corner fill/matte"
            );
        }
        assert!(image.pixels().any(|p| p[3] == 255));
        assert!(image.pixels().any(|p| p[3] == 0));
        for (x, y, p) in image.enumerate_pixels() {
            if p[3] == 0 {
                assert_eq!(p.0, [0, 0, 0, 0]);
            }
            if size % 16 == 0 {
                assert_eq!(*p, *original.get_pixel(x * 16 / size, y * 16 / size));
            }
        }
    }
    for size in [20, 24] {
        assert!(png(&format!("{size}x{size}.png"))
            .pixels()
            .any(|p| p[3] > 0 && p[3] < 255));
    }
}

#[test]
fn asset_manifest_ico_icns_and_tray_are_real_alpha_images() {
    let dir = root().join("app/icons");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("SHA256SUMS.json")).unwrap()).unwrap();
    for (name, expected) in manifest.as_object().unwrap() {
        let path = if name == "tray.argb" {
            root().join("app/tray.argb")
        } else {
            dir.join(name)
        };
        assert_eq!(hash(&fs::read(path).unwrap()), expected.as_str().unwrap());
    }
    let ico = fs::read(dir.join("icon.ico")).unwrap();
    let u16_at = |i| u16::from_le_bytes(ico[i..i + 2].try_into().unwrap());
    let u32_at = |i| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!((u16_at(0), u16_at(2), u16_at(4)), (0, 1, 7));
    for (index, size) in [16, 24, 32, 48, 64, 128, 256].into_iter().enumerate() {
        let at = 6 + index * 16;
        let (offset, length) = (u32_at(at + 12), u32_at(at + 8));
        let frame = image::load_from_memory(&ico[offset..offset + length])
            .unwrap()
            .into_rgba8();
        assert_eq!(frame, png(&format!("{size}x{size}.png")));
        assert_eq!(u16_at(at + 6), 32);
    }
    let icns = fs::read(dir.join("icon.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    let be = |i| u32::from_be_bytes(icns[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(be(4), icns.len());
    let mut at = 8;
    let mut sizes = BTreeSet::new();
    while at < icns.len() {
        let len = be(at + 4);
        let frame = image::load_from_memory(&icns[at + 8..at + len])
            .unwrap()
            .into_rgba8();
        sizes.insert(frame.width());
        assert_eq!(
            frame,
            png(&format!("{}x{}.png", frame.width(), frame.height()))
        );
        at += len;
    }
    assert_eq!(sizes, BTreeSet::from([16, 32, 64, 128, 256, 512, 1024]));
    let argb = fs::read(root().join("app/tray.argb")).unwrap();
    assert_eq!(argb.len(), 64 * 64 * 4);
    assert_eq!(png("tray.png").dimensions(), (64, 64));
    for (a, p) in argb.as_chunks::<4>().0.iter().zip(png("tray.png").pixels()) {
        assert_eq!(*a, [p[3], p[0], p[1], p[2]]);
    }
    let tray = png("tray.png");
    let occupied: Vec<_> = tray
        .enumerate_pixels()
        .filter(|(_, _, p)| p[3] > 0)
        .collect();
    let x0 = occupied.iter().map(|p| p.0).min().unwrap();
    let x1 = occupied.iter().map(|p| p.0).max().unwrap();
    let y0 = occupied.iter().map(|p| p.1).min().unwrap();
    let y1 = occupied.iter().map(|p| p.1).max().unwrap();
    assert_eq!((x0, y0, x1, y1), (0, 0, 63, 63));
    assert!(x1 - x0 + 1 > 56, "enlarge actual artwork, not its canvas");
    for p in tray.pixels() {
        if p[3] == 0 {
            assert_eq!(p.0, [0, 0, 0, 0]);
        }
        assert_ne!(p.0, [255, 255, 255, 255], "never white-matted");
    }
}

#[test]
fn core_artwork_mapping_hashes_and_small_renders_are_nonempty_distinct() {
    let dir = root().join("app/ui/brands/cores");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.as_object().unwrap().len(), 10);
    let icons = fs::read_to_string(root().join("app/ui/icons.slint")).unwrap();
    let mut fingerprints = BTreeSet::new();
    for core in [
        "vanilla", "fabric", "paper", "purpur", "spigot", "bukkit", "forge", "neoforge", "quilt",
        "velocity",
    ] {
        let bytes = fs::read(dir.join(format!("{core}.svg"))).unwrap();
        assert_eq!(hash(&bytes), manifest[core]["sha256"]);
        assert_eq!(manifest[core]["source"], format!("icons/{core}.svg"));
        let rendered_file = if core == "purpur" {
            "purpur-small.svg".into()
        } else {
            format!("{core}.svg")
        };
        assert!(icons.contains(&format!(
            "kind == \"{core}\" ? @image-url(\"brands/cores/{rendered_file}\")"
        )));
        let tree = resvg::usvg::Tree::from_data(&bytes, &Default::default()).unwrap();
        assert_eq!((tree.size().width(), tree.size().height()), (512., 512.));
        for size in [14, 16, 32] {
            let mut pixels = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(size as f32 / 512., size as f32 / 512.),
                &mut pixels.as_mut(),
            );
            let alpha: Vec<_> = pixels
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect();
            assert!(
                alpha.iter().filter(|a| **a > 0).count() > (size * size / 20) as usize,
                "{core}/{size}: visible alpha coverage"
            );
            assert!(alpha.contains(&0), "{core}/{size}: no opaque background");
            assert!(
                fingerprints.insert((size, hash(&alpha))),
                "duplicate {core}/{size} silhouette"
            );
        }
    }
}

#[test]
fn purpur_small_variant_preserves_paths_and_improves_14_16px_alpha_in_both_themes() {
    let dir = root().join("app/ui/brands/cores");
    let original = fs::read_to_string(dir.join("purpur.svg")).unwrap();
    let adapted = fs::read_to_string(dir.join("purpur-small.svg")).unwrap();
    // The user's original geometry, transforms, viewBox, tile count and source
    // bytes remain authoritative. This is one optical stroke adaptation only.
    assert_eq!(original.matches("stroke-width=\"1.8\"").count(), 1);
    assert_eq!(
        adapted,
        original.replace("stroke-width=\"1.8\"", "stroke-width=\"6.0\"")
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        hash(adapted.as_bytes()),
        manifest["purpur"]["small_variant"]["sha256"]
    );
    assert_eq!(hash(original.as_bytes()), manifest["purpur"]["sha256"]);
    let mut proof = image::RgbaImage::new(384, 160);
    let mut metrics = Vec::new();
    for (row, (background, ink)) in [
        ([17u8, 26, 46], [230u8, 237, 247]),
        ([255u8, 255, 255], [32u8, 33, 36]),
    ]
    .into_iter()
    .enumerate()
    {
        for y in row * 80..(row + 1) * 80 {
            for x in 0..384 {
                proof.put_pixel(
                    x,
                    y as u32,
                    image::Rgba([background[0], background[1], background[2], 255]),
                );
            }
        }
        for (index, size) in [14u32, 16].into_iter().enumerate() {
            let render = |source: &str| {
                let tree =
                    resvg::usvg::Tree::from_data(source.as_bytes(), &Default::default()).unwrap();
                let mut pixels = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
                resvg::render(
                    &tree,
                    resvg::tiny_skia::Transform::from_scale(size as f32 / 512., size as f32 / 512.),
                    &mut pixels.as_mut(),
                );
                pixels
                    .data()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[3])
                    .collect::<Vec<_>>()
            };
            let before = render(&original);
            let after = render(&adapted);
            let sum = |a: &[u8]| a.iter().map(|v| u64::from(*v)).sum::<u64>();
            assert!(
                sum(&after) * 10 > sum(&before) * 18,
                "substantially more stroke coverage at{size}px"
            );
            let strong = after.iter().filter(|a| **a >= 160).count();
            assert!(
                strong >= if size == 14 { 12 } else { 18 },
                "strong ink pixels at{size}: {strong}"
            );
            assert!(
                after.iter().filter(|a| **a == 0).count() > after.len() / 5,
                "retain transparent background and open cells"
            );
            metrics.push(serde_json::json!({"theme":if row==0 {"dark"} else {"light"},"size":size,"before_alpha_sum":sum(&before),"after_alpha_sum":sum(&after),"after_strong_pixels":strong}));
            for (variant, alpha) in [&before, &after].into_iter().enumerate() {
                let column = index * 2 + variant;
                for (i, a) in alpha.iter().enumerate() {
                    let color = std::array::from_fn::<u8, 3, _>(|c| {
                        ((u32::from(ink[c]) * u32::from(*a)
                            + u32::from(background[c]) * (255 - u32::from(*a))
                            + 127)
                            / 255) as u8
                    });
                    if variant == 1 && *a >= 160 {
                        let luminance = |rgb: [u8; 3]| {
                            let linear = rgb.map(|v| {
                                let c = f64::from(v) / 255.;
                                if c <= 0.04045 {
                                    c / 12.92
                                } else {
                                    ((c + 0.055) / 1.055).powf(2.4)
                                }
                            });
                            0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
                        };
                        let a = luminance(color);
                        let b = luminance(background);
                        assert!(
                            (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.,
                            "strong small-size ink remains visible on both tested opaque fills"
                        );
                    }
                    let pixel = image::Rgba([color[0], color[1], color[2], 255]);
                    let x = (i as u32) % size;
                    let y = (i as u32) / size;
                    proof.put_pixel(column as u32 * 96 + 4 + x, row as u32 * 80 + 8 + y, pixel);
                    for dy in 0..4 {
                        for dx in 0..4 {
                            proof.put_pixel(
                                column as u32 * 96 + 24 + x * 4 + dx,
                                row as u32 * 80 + 8 + y * 4 + dy,
                                pixel,
                            );
                        }
                    }
                }
            }
        }
    }
    // Optional raw-asset comparison, never a native GUI screenshot/PASS.
    // Rows dark/light; columns original14, adapted14, original16, adapted16;
    // each cell has actual-size and4x nearest copies, no host clipboard/IO.
    if let Some(output) = std::env::var_os("ZINCMC_ASSET_PROOF_DIR") {
        let output = std::path::PathBuf::from(output);
        fs::create_dir_all(&output).unwrap();
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output.join("purpur-alpha-comparison.png"))
            .unwrap();
        image::DynamicImage::ImageRgba8(proof)
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output.join("purpur-alpha-metrics.json"))
            .unwrap();
        use std::io::Write;
        file.write_all(serde_json::to_string_pretty(&metrics).unwrap().as_bytes())
            .unwrap();
    }
}

#[test]
fn persistent_paths_and_conflicting_namespace_fixture_are_not_migrated() {
    use mc_server_manager_lib::services::{settings::Settings, utils::paths::APP_DIR_NAME};
    assert_eq!(APP_DIR_NAME, "mc-server-manager");
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join(APP_DIR_NAME).join("settings.json");
    let competing = fixture.path().join("zincmc/settings.json");
    fs::create_dir_all(competing.parent().unwrap()).unwrap();
    let canary = b"{\"servers_dir\":\"/different/synthetic\",\"unknown\":\"do not merge\"}";
    fs::write(&competing, canary).unwrap();
    let settings: Settings = serde_json::from_str(
        r#"{"servers_dir":"/legacy/synthetic","console_max_lines":7654,"future":{"preserve":true}}"#,
    )
    .unwrap();
    settings.save_to(&old).unwrap();
    let round_trip: Settings = serde_json::from_slice(&fs::read(&old).unwrap()).unwrap();
    assert_eq!(round_trip, settings);
    assert_eq!(fs::read(&competing).unwrap(), canary);
    let paths = fs::read_to_string(root().join("app/src/services/utils/paths.rs")).unwrap();
    assert!(!paths.contains("zincmc"));
    let startup = fs::read_to_string(root().join("app/src/services/autostart.rs")).unwrap();
    assert!(startup.contains("autostart/mc-server-manager.desktop"));
    assert!(startup.contains("key.set_value(\"MCServerManager\""));
}

#[test]
fn windows_upgrade_inputs_and_desktop_display_name_are_separate() {
    let config: serde_json::Value =
        serde_json::from_slice(&fs::read(root().join("packaging/packager-windows.json")).unwrap())
            .unwrap();
    assert_eq!(config["productName"], "BrassMC");
    assert_eq!(config["identifier"], "dev.mcsm.manager");
    assert_eq!(config["binaries"][0]["path"], "mc-server-manager");
    assert_eq!(config["binaries"][1]["path"], "brassmc");
    assert_eq!(config["binaries"][2]["path"], "zincmc");
    assert_eq!(config["nsis"]["installerIcon"], "app/icons/icon.ico");
    assert_eq!(config["publisher"], "BlockedSte899");
    assert!(config["resources"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["src"] == "app/icons/icon.ico" && r["target"] == "icon.ico"));
    // Pinned cargo-packager 0.11.8 computes UUIDv5(DNS, main_binary_name.app.x64).
    // Test the unchanged UUID bytes without enabling a new uuid feature.
    use sha1::Digest;
    let dns = [
        0x6b, 0xa7, 0xb8, 0x10, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30,
        0xc8,
    ];
    let mut sha = sha1::Sha1::new();
    sha.update(dns);
    sha.update(b"mc-server-manager.app.x64");
    let mut uuid: [u8; 16] = sha.finalize()[..16].try_into().unwrap();
    uuid[6] = (uuid[6] & 15) | 0x50;
    uuid[8] = (uuid[8] & 63) | 0x80;
    assert_eq!(
        uuid::Uuid::from_bytes(uuid).to_string(),
        "ff3152c9-c959-5081-ab91-c1502f03742c"
    );
    let desktop = fs::read_to_string(root().join("packaging/brassmc.desktop")).unwrap();
    for line in [
        "Name=BrassMC",
        "Exec=brassmc",
        "Icon=brassmc",
        "StartupWMClass=dev.mcsm.manager",
    ] {
        assert!(desktop.lines().any(|s| s == line));
    }
    let guard = fs::read_to_string(root().join("packaging/windows/installer.nsi")).unwrap();
    assert!(guard.contains("!define LEGACYPRODUCTNAME \"MC Server Manager\""));
    assert!(guard.contains("\"DisplayIcon\" \"$\\\"$INSTDIR\\icon.ico$\\\"\""));
    assert_eq!(
        guard.matches(".exe\" \"\" \"$INSTDIR\\icon.ico\"").count(),
        2,
        "both NSIS shortcuts use the installed approved icon"
    );
    assert!(guard.contains("StrCmp $R1 \"${MANUFACTURER}\" 0 wix_loop"));
    assert!(guard.contains("StrCmp $R0 \"${LEGACYPRODUCTNAME}\" 0 wix_loop"));
    assert!(guard.contains("!define PREVIOUSPRODUCTNAME \"ZincMC\""));
    assert!(guard.contains("StrCmp $0 \"${PREVIOUSPRODUCTNAME}\" mcsm_display_owned"));
    assert!(guard.contains("StrCmp $R0 \"${PREVIOUSPRODUCTNAME}\" wix_owned"));
    assert!(!guard.contains("Delete \"$DESKTOP\\${LEGACYPRODUCTNAME}.lnk\""));
    assert!(
        !guard.contains("Delete \"$SMPROGRAMS\\$AppStartMenuFolder\\${LEGACYPRODUCTNAME}.lnk\"")
    );
    assert!(guard.contains("nsis_tauri_utils::FindProcess \"zincmc.exe\""));
    assert!(guard.contains("nsis_tauri_utils::FindProcess \"brassmc.exe\""));
    let manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root().join("app/Cargo.toml")).unwrap()).unwrap();
    assert_eq!(manifest["package"]["default-run"].as_str(), Some("brassmc"));
    let bins = manifest["bin"].as_array().unwrap();
    assert!(bins.iter().any(|b| b["name"].as_str() == Some("zincmc")));
    assert!(bins.iter().any(|b| b["name"].as_str() == Some("brassmc")));
    assert!(bins
        .iter()
        .any(|b| b["name"].as_str() == Some("mc-server-manager")));
    let rpm = fs::read_to_string(root().join("packaging/mc-server-manager.spec")).unwrap();
    assert!(rpm.contains("Name: brassmc\n"));
    assert!(rpm.contains("Obsoletes: mc-server-manager <= 2.0.0"));
    assert!(rpm.contains("Obsoletes: zincmc <= 2.0.0"));
    assert_eq!(
        hash(&fs::read(root().join("app/icons/source-logo.svg")).unwrap()),
        "9f20c1849c328d9b4797c3f91d26c53cd002686c3762dcb89bb1c388a37bcc10"
    );
}
