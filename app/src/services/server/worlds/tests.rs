use super::*;
use std::{
    io::Write,
    time::{Duration, SystemTime},
};
fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for name in ["world", "world_nether", "world_the_end", "other"] {
        fs::create_dir_all(t.path().join(name).join("region")).unwrap();
        fs::write(t.path().join(name).join("level.dat"), name).unwrap();
        fs::write(
            t.path().join(name).join("region/r.0.mca"),
            format!("{name} region"),
        )
        .unwrap();
    }
    fs::write(
        t.path().join("server.properties"),
        "level-name=world\nsecret=unchanged\n",
    )
    .unwrap();
    fs::write(t.path().join("server.json"), "metadata bytes").unwrap();
    fs::create_dir(t.path().join("backups")).unwrap();
    t
}
fn zip(root: &Path, name: &str, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(root.join("backups").join(name)).unwrap();
    let mut z = zip::ZipWriter::new(file);
    for (name, body) in entries {
        z.start_file(
            *name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        z.write_all(body).unwrap();
    }
    z.finish().unwrap();
}
fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = tree(root)
        .unwrap()
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            (
                p.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                fs::read(p).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    out.sort();
    out
}
#[test]
fn detection_and_backup_roundtrip_flattened_main_and_dimensions() {
    let t = fixture();
    let root = t.path();
    for dim in ["DIM-1", "DIM1"] {
        fs::create_dir_all(root.join("world").join(dim).join("region")).unwrap();
        fs::write(root.join("world").join(dim).join("region/dim.mca"), dim).unwrap();
    }
    let worlds = list_checked(root, Some("world")).unwrap();
    assert_eq!(worlds.len(), 4);
    assert!(worlds.iter().all(|w| w.size_bytes > 0));
    let name = backup(root, "world").unwrap();
    let again = backup(root, "world").unwrap();
    assert_ne!(name, again);
    let bytes = fs::read(root.join("backups").join(&name)).unwrap();
    let mut archive = files::safe_archive(
        fs::File::open(root.join("backups").join(&name)).unwrap(),
        MAX_WORLD_ENTRIES,
        MAX_WORLD_DIRECTORY,
    )
    .unwrap();
    assert!(archive.by_name("level.dat").is_ok());
    assert!(archive.by_name("world_nether/level.dat").is_ok());
    drop(archive);
    rename_backup(root, &name, "human rename").unwrap();
    fs::write(root.join("world/level.dat"), "changed").unwrap();
    fs::write(root.join("world_nether/level.dat"), "changed nether").unwrap();
    let props = fs::read(root.join("server.properties")).unwrap();
    let other = fs::read(root.join("other/level.dat")).unwrap();
    restore_to(root, "human rename.zip", "world").unwrap();
    assert_eq!(fs::read(root.join("world/level.dat")).unwrap(), b"world");
    assert_eq!(
        fs::read(root.join("world_nether/level.dat")).unwrap(),
        b"world_nether"
    );
    assert_eq!(
        fs::read(root.join("world/DIM-1/region/dim.mca")).unwrap(),
        b"DIM-1"
    );
    assert_eq!(
        fs::read(root.join("world/DIM1/region/dim.mca")).unwrap(),
        b"DIM1"
    );
    assert_eq!(fs::read(root.join("server.properties")).unwrap(), props);
    assert_eq!(fs::read(root.join("other/level.dat")).unwrap(), other);
    assert!(!root.join("level.dat").exists());
    assert_eq!(
        fs::read(root.join("backups/human rename.zip")).unwrap(),
        bytes
    );
}
#[test]
fn own_backup_roundtrip_keeps_suffix_names_and_mod_worlds_inside_main() {
    let t = fixture();
    let root = t.path();
    let custom = [
        "notes_nether/readme.txt",
        "notes_the_end/readme.txt",
        "bare_nether",
        "bare_the_end",
        // A mod can have its own nested world structure. The optional comment
        // makes this unambiguous without reserving any ZIP member name.
        "mod_world/level.dat",
        "mod_world/region/chunk.mca",
        "nested_nether/DIM-1/region/custom.mca",
    ];
    for path in custom {
        let path = root.join("world").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"main-relative custom data").unwrap();
    }
    let original = snapshot(&root.join("world"));
    let name = backup(root, "world").unwrap();
    let name = rename_backup(root, &name, "human rename").unwrap();
    for target in ["world", "other"] {
        fs::write(root.join(target).join("level.dat"), b"changed").unwrap();
        restore_to(root, &name, target).unwrap();
        assert_eq!(snapshot(&root.join(target)), original);
        for suffix in ["_nether", "_the_end"] {
            assert_eq!(
                fs::read(root.join(format!("{target}{suffix}/level.dat"))).unwrap(),
                format!("world{suffix}").as_bytes()
            );
        }
        for name in [
            "notes_nether",
            "notes_the_end",
            "bare_nether",
            "bare_the_end",
            "nested_nether",
        ] {
            assert!(!root.join(name).exists());
        }
    }
}
#[test]
fn legacy_flat_and_prefixed_bukkit_evidence_not_suffix_names_drives_mapping() {
    let t = fixture();
    for (name, prefix) in [("flat.zip", ""), ("prefixed.zip", "old/")] {
        let entries = [
            (format!("{prefix}level.dat"), &b"main"[..]),
            (format!("{prefix}region/chunk.mca"), &b"main region"[..]),
            (format!("{prefix}notes_nether/readme.txt"), &b"notes"[..]),
            (
                format!("{prefix}notes_the_end/readme.txt"),
                &b"notes end"[..],
            ),
            (format!("{prefix}bare_nether"), &b"bare"[..]),
            (format!("{prefix}bare_the_end"), &b"bare end"[..]),
            (format!("{prefix}DIM-1/region/a"), &b"vanilla nether"[..]),
            (format!("{prefix}DIM1/region/a"), &b"vanilla end"[..]),
            ("old_nether/level.dat".into(), &b"nether level"[..]),
            ("old_nether/DIM-1/region/a".into(), &b"bukkit nether"[..]),
            ("old_the_end/level.dat".into(), &b"end level"[..]),
            ("old_the_end/DIM1/region/a".into(), &b"bukkit end"[..]),
        ];
        zip(
            t.path(),
            name,
            &entries
                .iter()
                .map(|(p, b)| (p.as_str(), *b))
                .collect::<Vec<_>>(),
        );
        let renamed = rename_backup(t.path(), name, "human").unwrap();
        for target in ["world", "other"] {
            restore_to(t.path(), &renamed, target).unwrap();
            for (path, body) in &entries {
                let mapped = if let Some(path) = path.strip_prefix("old_nether/") {
                    format!("{target}_nether/{path}")
                } else if let Some(path) = path.strip_prefix("old_the_end/") {
                    format!("{target}_the_end/{path}")
                } else {
                    format!("{target}/{}", path.strip_prefix(prefix).unwrap())
                };
                assert_eq!(fs::read(t.path().join(mapped)).unwrap(), *body);
            }
        }
        delete_backup(t.path(), &renamed).unwrap();
    }
}
#[test]
fn ambiguous_dimension_evidence_and_member_collisions_never_publish() {
    let t = fixture();
    for (i, entries) in [
        vec![
            ("level.dat", &b"main"[..]),
            ("notes_nether/level.dat", &b"ambiguous"[..]),
        ],
        vec![
            ("level.dat", &b"main"[..]),
            ("one_nether/DIM-1/region/a", &b"one"[..]),
            ("two_the_end/DIM1/region/a", &b"two"[..]),
        ],
        vec![
            ("old/level.dat", &b"main"[..]),
            ("foreign_nether/DIM-1/region/a", &b"foreign"[..]),
        ],
    ]
    .iter()
    .enumerate()
    {
        let name = format!("ambiguous{i}.zip");
        zip(t.path(), &name, entries);
        let before = snapshot(t.path());
        assert!(restore_to(t.path(), &name, "world").is_err());
        assert_eq!(snapshot(t.path()), before);
    }
    fs::create_dir_all(t.path().join("world/world_nether")).unwrap();
    fs::write(t.path().join("world/world_nether/readme.txt"), b"collision").unwrap();
    let before = snapshot(t.path());
    assert!(backup(t.path(), "world").unwrap_err().contains("collide"));
    assert_eq!(snapshot(t.path()), before);
}
#[test]
fn optional_layout_comment_is_validated_without_touching_existing_worlds() {
    let t = fixture();
    for (i, comment) in [
        "mcsm-world-layout-v2:{}",
        "mcsm-world-layout-v1:not json",
        r#"mcsm-world-layout-v1:{"source":"../world","dimensions":[]}"#,
        r#"mcsm-world-layout-v1:{"source":"world","dimensions":["other_nether"]}"#,
        r#"mcsm-world-layout-v1:{"source":"world","dimensions":["world_nether"]}"#,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("metadata{i}.zip");
        let file = fs::File::create(t.path().join("backups").join(&name)).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        archive.set_comment(comment);
        archive
            .start_file("level.dat", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"new main").unwrap();
        archive.finish().unwrap();
        let before = snapshot(t.path());
        assert!(restore_to(t.path(), &name, "world").is_err());
        assert_eq!(snapshot(t.path()), before);
    }
}
#[tokio::test]
async fn relative_settings_root_matches_absolute_bukkit_backup_and_restore() {
    // Never change process cwd: other tests and production chains run in parallel.
    let cwd = std::env::current_dir().unwrap();
    let t = tempfile::Builder::new()
        .prefix(".worlds-relative-")
        .tempdir_in(&cwd)
        .unwrap();
    let relative = t.path().strip_prefix(&cwd).unwrap();
    let root = t.path().join("alpha");
    let source = fixture();
    for (path, body) in snapshot(source.path()) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fs::create_dir(root.join("backups")).unwrap();
    fs::write(root.join("server.json"), r#"{"id":"alpha","name":"alpha","core":"paper","java":21,"mc_version":"1.20.4","jar":"never-run.jar","min_ram":512,"max_ram":1024,"is_proxy":false,"created_at":"2026-11-02T00:00:00Z"}"#).unwrap();
    let settings = crate::services::settings::Settings {
        servers_dir: relative.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let pm = super::super::process::ProcessManager::default();
    let from_relative = run(&pm, &settings, "alpha", true, |path| {
        assert!(path.is_absolute());
        backup(path, "world")
    })
    .await
    .unwrap();
    let direct_relative = backup(&relative.join("alpha"), "world").unwrap();
    let absolute = backup(&root, "world").unwrap();
    let read_members = |name: &str| {
        let mut archive =
            zip::ZipArchive::new(fs::File::open(root.join("backups").join(name)).unwrap()).unwrap();
        let mut members = (0..archive.len())
            .map(|i| {
                let mut member = archive.by_index(i).unwrap();
                let name = member.name().to_string();
                let mut body = Vec::new();
                std::io::Read::read_to_end(&mut member, &mut body).unwrap();
                (name, body)
            })
            .collect::<Vec<_>>();
        members.sort();
        members
    };
    assert_eq!(read_members(&from_relative), read_members(&absolute));
    assert_eq!(read_members(&direct_relative), read_members(&absolute));
    let original = snapshot(&root.join("world"));
    fs::write(root.join("world/level.dat"), b"changed").unwrap();
    restore_to(&relative.join("alpha"), &from_relative, "world").unwrap();
    assert_eq!(snapshot(&root.join("world")), original);
    restore_to(&root, &absolute, "other").unwrap();
    assert_eq!(snapshot(&root.join("other")), original);
    assert_eq!(
        fs::read(root.join("other_nether/level.dat")).unwrap(),
        b"world_nether"
    );
}
#[test]
fn prefixed_layout_maps_to_explicit_target_and_removes_old_dimensions() {
    let t = fixture();
    zip(
        t.path(),
        "renamed.zip",
        &[
            ("old/level.dat", b"prefix"),
            ("old/region/a", b"region"),
            ("old_nether/DIM-1/a", b"nether"),
        ],
    );
    restore_to(t.path(), "renamed.zip", "world").unwrap();
    assert_eq!(
        fs::read(t.path().join("world/level.dat")).unwrap(),
        b"prefix"
    );
    assert_eq!(
        fs::read(t.path().join("world_nether/DIM-1/a")).unwrap(),
        b"nether"
    );
    assert!(!t.path().join("world_the_end").exists());
    assert!(!t.path().join("old").exists());
}
#[test]
fn corrupt_unsafe_ambiguous_restore_preserves_every_existing_byte() {
    let t = fixture();
    for (i, entries) in [
        vec![("../server.properties", &b"evil"[..])],
        vec![
            ("level.dat", &b"new"[..]),
            ("foreign/level.dat", &b"evil"[..]),
        ],
        vec![("server.properties", &b"evil"[..])],
        vec![("a/level.dat", &b"one"[..]), ("b/level.dat", &b"two"[..])],
        vec![
            ("level.dat", &b"new"[..]),
            ("foreign_nether/level.dat", &b"dim"[..]),
            ("other_the_end/a", &b"dim2"[..]),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("bad{i}.zip");
        zip(t.path(), &name, &entries);
        let before = snapshot(t.path());
        assert!(restore_to(t.path(), &name, "world").is_err(), "{i}");
        assert_eq!(snapshot(t.path()), before);
    }
    zip(t.path(), "crc.zip", &[("level.dat", b"unique-body")]);
    let p = t.path().join("backups/crc.zip");
    let mut bytes = fs::read(&p).unwrap();
    let at = bytes.windows(11).position(|b| b == b"unique-body").unwrap();
    bytes[at] ^= 1;
    fs::write(&p, &bytes).unwrap();
    let before = snapshot(t.path());
    assert!(restore_to(t.path(), "crc.zip", "world").is_err());
    assert_eq!(snapshot(t.path()), before);
    zip(t.path(), "codec.zip", &[("level.dat", b"unchanged")]);
    let path = t.path().join("backups/codec.zip");
    let mut raw = fs::read(&path).unwrap();
    let central = raw.windows(4).position(|v| v == b"PK\x01\x02").unwrap();
    raw[central + 10..central + 12].copy_from_slice(&93u16.to_le_bytes());
    fs::write(path, raw).unwrap();
    let before = snapshot(t.path());
    assert!(restore_to(t.path(), "codec.zip", "world")
        .unwrap_err()
        .contains("compression"));
    assert_eq!(snapshot(t.path()), before);
    bytes.truncate(bytes.len() - 12);
    fs::write(&p, bytes).unwrap();
    let before = snapshot(t.path());
    assert!(restore_to(t.path(), "crc.zip", "world").is_err());
    assert_eq!(snapshot(t.path()), before);
}
#[test]
fn restore_limit_and_multidirectory_publish_failure_roll_back() {
    let t = fixture();
    zip(
        t.path(),
        "valid.zip",
        &[
            ("level.dat", b"new"),
            ("world_nether/level.dat", b"new nether"),
            // Genuine separated structure, not an ambiguous suffix-only folder.
            ("world_nether/DIM-1/region/a", b"new nether region"),
        ],
    );
    let before = snapshot(t.path());
    assert!(archive::restore_test_limit(t.path(), "valid.zip", "world", 2, false).is_err());
    assert_eq!(snapshot(t.path()), before);
    assert!(
        archive::restore_test_limit(t.path(), "valid.zip", "world", 100, true)
            .unwrap_err()
            .contains("Injected")
    );
    assert_eq!(snapshot(t.path()), before);
}
#[test]
fn rename_backup_basics() {
    let t = fixture();
    fs::write(t.path().join("backups/a.zip"), b"zip").unwrap();
    assert_eq!(
        rename_backup(t.path(), "a.zip", "before launch").unwrap(),
        "before launch.zip"
    );
    assert_eq!(
        rename_backup(t.path(), "before launch.zip", "before launch.zip").unwrap(),
        "before launch.zip"
    );
    fs::write(t.path().join("backups/taken.zip"), b"taken").unwrap();
    for name in ["taken.zip", "   ", "../evil.zip", "x:y.zip", "a\0.zip"] {
        assert!(rename_backup(t.path(), "before launch.zip", name).is_err());
    }
}
#[test]
fn delete_old_backups_respects_retention() {
    let t = fixture();
    for (name, age) in [("old.zip", 8), ("fresh.zip", 1)] {
        let p = t.path().join("backups").join(name);
        fs::write(&p, b"zip").unwrap();
        fs::File::open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(age * 86400))
            .unwrap();
    }
    assert_eq!(delete_old_backups(t.path(), 7).unwrap(), 1);
    assert_eq!(delete_old_backups(t.path(), 0).unwrap(), 0);
    assert!(delete_old_backups(t.path(), i64::MAX).is_err());
    assert!(delete_old_backups(t.path(), -1).is_err());
    assert!(t.path().join("backups/fresh.zip").exists());
}
#[test]
fn newest_backup_picks_latest() {
    let t = fixture();
    for (name, age) in [("a.zip", 9), ("b.zip", 2)] {
        let p = t.path().join("backups").join(name);
        fs::write(&p, b"zip").unwrap();
        fs::File::open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(age * 86400))
            .unwrap();
    }
    assert_eq!(newest_backup(t.path()).unwrap().0, "b.zip");
    assert!(newest_backup(&t.path().join("missing")).is_none());
}
#[test]
fn delete_only_matching_world_timestamp_backups() {
    let t = fixture();
    for name in [
        "world-20240101-000000.zip",
        "world_nether-20240101-000000.zip",
        "world-bar-20240101-000000.zip",
        "world-human.zip",
        "world-20240101-000000 (1).zip",
    ] {
        fs::write(t.path().join("backups").join(name), b"zip").unwrap();
    }
    delete(t.path(), "world").unwrap();
    assert!(!t.path().join("world").exists());
    assert!(!t.path().join("world_nether").exists());
    assert!(!t.path().join("world_the_end").exists());
    assert!(t.path().join("other").exists());
    assert_eq!(
        list_backups(t.path()),
        ["world-bar-20240101-000000.zip", "world-human.zip"]
    );
}
#[cfg(unix)]
#[test]
fn all_links_paths_and_unknown_worlds_rejected_without_cycles() {
    use std::os::unix::fs::symlink;
    let t = fixture();
    let outside = tempfile::tempdir().unwrap();
    symlink(t.path(), outside.path().join("root-alias")).unwrap();
    assert!(backup(&outside.path().join("root-alias"), "world").is_err());
    symlink(outside.path(), t.path().join("linked")).unwrap();
    assert!(!list_checked(t.path(), None)
        .unwrap()
        .iter()
        .any(|w| w.name == "linked"));
    fs::create_dir(t.path().join("arbitrary")).unwrap();
    assert!(backup(t.path(), "arbitrary").is_err());
    for name in ["../other", "C:world", "a/b", "a\\b", "\0", ".", "backups"] {
        assert!(backup(t.path(), name).is_err());
        assert!(delete(t.path(), name).is_err());
    }
    symlink(t.path().join("world"), t.path().join("world/loop")).unwrap();
    assert!(list_checked(t.path(), None).is_err());
    assert!(backup(t.path(), "world").is_err());
    fs::remove_file(t.path().join("world/loop")).unwrap();
    symlink(
        outside.path().join("missing"),
        t.path().join("backups/dangling.zip"),
    )
    .unwrap();
    fs::write(t.path().join("backups/source.zip"), b"source").unwrap();
    assert!(rename_backup(t.path(), "source.zip", "dangling.zip").is_err());
    assert!(list_backups_checked(t.path()).is_err());
    assert!(fs::symlink_metadata(t.path().join("backups/dangling.zip"))
        .unwrap()
        .file_type()
        .is_symlink());
}
#[test]
fn datapack_collision_toggle_variant_and_archive_validation() {
    let t = fixture();
    let source = tempfile::tempdir().unwrap();
    fs::create_dir(source.path().join("pack")).unwrap();
    fs::write(source.path().join("pack/pack.mcmeta"), b"{}").unwrap();
    let p = source.path().join("pack").to_string_lossy().into_owned();
    assert_eq!(install_datapack(t.path(), "world", &p).unwrap(), "pack");
    assert_eq!(install_datapack(t.path(), "world", &p).unwrap(), "pack (1)");
    toggle_datapack(t.path(), "world", "pack", false).unwrap();
    install_datapack(t.path(), "world", &p).unwrap();
    assert_eq!(list_datapacks(t.path(), "world").unwrap().len(), 3);
    assert!(toggle_datapack(t.path(), "world", "pack", true).is_err());
    assert!(delete_datapack(t.path(), "world", "pack").is_err());
    delete_datapack_variant(t.path(), "world", "pack", false).unwrap();
    assert!(t.path().join("world/datapacks/pack/pack.mcmeta").exists());
    assert!(!t.path().join("world/datapacks/.disabled/pack").exists());
    zip(
        t.path(),
        "pack.zip",
        &[("pack.mcmeta", b"{}"), ("data/a/a.json", b"{}")],
    );
    assert_eq!(
        install_datapack(
            t.path(),
            "world",
            t.path().join("backups/pack.zip").to_str().unwrap()
        )
        .unwrap(),
        "pack.zip"
    );
    let before = snapshot(t.path());
    let checks = std::cell::Cell::new(0);
    assert!(install_download_checked(
        t.path(),
        "world",
        &t.path().join("backups/pack.zip"),
        "pack.zip",
        || {
            checks.set(checks.get() + 1);
            checks.get() > 1
        }
    )
    .unwrap_err()
    .contains("cancelled"));
    assert_eq!(snapshot(t.path()), before);
    fs::write(source.path().join("bad.zip"), b"invalid ZIP").unwrap();
    assert!(install_datapack(
        t.path(),
        "world",
        source.path().join("bad.zip").to_str().unwrap()
    )
    .is_err());
    assert!(!t.path().join("world/datapacks/bad.zip").exists());
}
#[cfg(unix)]
#[test]
fn datapack_links_and_self_recursive_source_fail() {
    use std::os::unix::fs::symlink;
    let t = fixture();
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("pack.mcmeta"), b"{}").unwrap();
    symlink(source.path(), source.path().join("loop")).unwrap();
    assert!(install_datapack(t.path(), "world", source.path().to_str().unwrap()).is_err());
    fs::create_dir_all(t.path().join("world/datapacks")).unwrap();
    assert!(install_datapack(t.path(), "world", t.path().to_str().unwrap()).is_err());
    fs::remove_dir(t.path().join("world/datapacks")).unwrap();
    symlink(source.path(), t.path().join("world/datapacks")).unwrap();
    assert!(list_datapacks(t.path(), "world").is_err());
    assert!(toggle_datapack(t.path(), "world", "pack", false).is_err());
}
#[tokio::test]
async fn bounded_http_status_partial_unknown_length_and_scheme() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for response in [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n6\r\nabcdef\r\n0\r\n\r\n".as_slice(),b"HTTP/1.1 500 Nope\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx",b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nx"]{let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let url=format!("http://{}/pack.zip",listener.local_addr().unwrap());let response=response.to_vec();let server=tokio::spawn(async move{let(mut stream,_)=listener.accept().await.unwrap();let mut request=[0;2048];let _=stream.read(&mut request).await;stream.write_all(&response).await.unwrap();});assert!(fetch_temp(&url,4).await.is_err());server.await.unwrap();}
    for url in [
        "file:///etc/passwd",
        "ftp://localhost/a.zip",
        "javascript:x",
        "http://u:p@localhost/a.zip",
    ] {
        assert!(http_url(url).is_err());
    }
    assert!(download_name("https://example.invalid/C:evil.zip").is_err());
    assert_eq!(
        download_name("https://example.invalid/a.zip?download=1").unwrap(),
        "a.zip"
    );
}
#[test]
fn modrinth_compatible_newest_file_no_fallback() {
    assert_eq!(game_version_filter(""), None);
    assert_eq!(game_version_filter(".*"), None);
    assert_eq!(game_version_filter("1.20.4"), Some("1.20.4"));
    let url = crate::services::api::modrinth::search_url(
        "query & ru",
        "datapack",
        &["datapack".into()],
        Some("1.20.4"),
        40,
    )
    .unwrap();
    let parsed = reqwest::Url::parse(&url).unwrap();
    let pairs = parsed
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(pairs["query"], "query & ru");
    let facets: Vec<Vec<String>> = serde_json::from_str(&pairs["facets"]).unwrap();
    assert_eq!(
        facets,
        vec![
            vec!["all_project_types:datapack"],
            vec!["loaders:datapack"],
            vec!["versions:1.20.4"]
        ]
    );
    use crate::services::api::modrinth::ModrinthVersion;
    let make = |id: &str, date: &str, game: &str, loader: &str| {
        serde_json::from_value::<ModrinthVersion>(serde_json::json!({"id":id,"date_published":date,"game_versions":[game],"loaders":[loader],"files":[{"filename":format!("{id}.zip"),"url":"https://example.invalid/a.zip","primary":true}]})).unwrap()
    };
    let versions = vec![
        make("incompatible", "2026", "1.22", "datapack"),
        make("old", "2024", "1.20", "datapack"),
        make("new", "2025", "1.20", "datapack"),
        make("mod", "2027", "1.20", "fabric"),
    ];
    assert_eq!(
        compatible_file(versions.clone(), Some("1.20"))
            .unwrap()
            .filename,
        "new.zip"
    );
    assert_eq!(
        compatible_file(versions.clone(), None).unwrap().filename,
        "incompatible.zip"
    );
    assert!(compatible_file(versions, Some("1.19")).is_err());
}
