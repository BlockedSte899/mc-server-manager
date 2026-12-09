use super::*;
use std::io::{Read, Write};
pub(crate) fn metadata(root: &Path, id: &str, core: &str) {
    fs::create_dir_all(root.join(id)).unwrap();
    fs::write(root.join(id).join("server.json"),serde_json::to_vec(&serde_json::json!({"id":id,"name":id,"java":21,"core":core,"mc_version":"1.21.1","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":core=="velocity"})).unwrap()).unwrap();
}
pub(crate) fn jar(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(
            *name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}
fn fixture(core: &str) -> (tempfile::TempDir, Settings, Identity, ProcessManager) {
    let t = tempfile::tempdir().unwrap();
    metadata(t.path(), "alpha", core);
    let s = Settings {
        servers_dir: t.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    let id = Identity::load(&s, "alpha").unwrap();
    (t, s, id, ProcessManager::default())
}
pub(crate) fn version(path: &Path, name: &str, url: &str, loader: &str) -> ModrinthVersion {
    serde_json::from_value(serde_json::json!({"id":"version","project_id":"same-project","game_versions":["1.21.1"],"loaders":[loader],"files":[{"filename":name,"url":url,"size":fs::metadata(path).unwrap().len(),"primary":true,"hashes":{"sha1":sha1(path).unwrap()}}]})).unwrap()
}
fn file(path: &Path, name: &str) -> VersionFile {
    version(path, name, "http://127.0.0.1/file", "fabric")
        .files
        .remove(0)
}
fn delete(id: &Identity, name: &str) -> Result<(), String> {
    super::delete(id, &Installed::read(id, name)?)
}
fn toggle(id: &Identity, name: &str, enabled: bool) -> Result<String, String> {
    super::toggle(id, &Installed::read(id, name)?, enabled)
}
fn original(id: &Identity, name: &str) -> Result<Original, String> {
    super::original(id, &Installed::read(id, name)?)
}

#[test]
fn unavailable_file_identity_cannot_authorize_existing_target_mutations() {
    let (_temp, _, id, _) = fixture("fabric");
    let folder = id.root.join(id.folder());
    fs::create_dir(&folder).unwrap();
    let name = "unknown.jar";
    fs::write(folder.join(name), b"preserve").unwrap();
    let verified = Installed::read(&id, name).unwrap();
    let mut unknown = verified.clone();
    unknown.file_id = None;
    assert!(!unknown.matches_verified(&unknown));
    assert!(!verified.matches_verified(&unknown));
    let expected = "Cannot verify installed file identity; refresh and retry";
    assert_eq!(super::delete(&id, &unknown).unwrap_err(), expected);
    assert_eq!(super::toggle(&id, &unknown, false).unwrap_err(), expected);
    assert_eq!(super::original(&id, &unknown).unwrap_err(), expected);
    assert_eq!(fs::read(folder.join(name)).unwrap(), b"preserve");
    assert!(!folder.join("unknown.jar.disabled").exists());
}
#[test]
fn core_capabilities() {
    for core in ["paper", "purpur", "spigot", "bukkit", "folia"] {
        assert_eq!(capability(core).folder, "plugins");
        assert_eq!(
            crate::services::api::modrinth::loader_for_core(core),
            ("paper", "plugin")
        );
    }
    assert_eq!(capability("velocity").loader, "velocity");
    assert!(!capability("velocity").visible);
    assert!(!capability("vanilla").visible);
    for core in ["fabric", "forge", "neoforge", "quilt"] {
        assert!(capability(core).visible);
        assert_eq!(capability(core).folder, "mods");
    }
}
#[tokio::test]
async fn local_copy_suffix_list_toggle_delete_preserve_foreign_files() {
    for core in ["fabric", "paper", "folia"] {
        let (t, s, id, pm) = fixture(core);
        assert!(list(&id).unwrap().is_empty());
        let source = t.path().join("fixture.jar");
        jar(&source, &[("example.txt", b"fixture")]);
        let op = prepare(&pm, s, id.clone()).await.unwrap();
        let flag = AtomicBool::new(false);
        assert_eq!(install_local(&op, &source, &flag).unwrap(), "fixture.jar");
        assert_eq!(
            install_local(&op, &source, &flag).unwrap(),
            "fixture (1).jar"
        );
        let folder = id.root.join(id.folder());
        fs::write(folder.join("config.yml"), "preserve").unwrap();
        fs::create_dir(folder.join("other.jar")).unwrap();
        assert!(list(&id).is_err());
        fs::remove_dir(folder.join("other.jar")).unwrap();
        let bytes = fs::read(&source).unwrap();
        assert_eq!(
            toggle(&id, "fixture.jar", false).unwrap(),
            "fixture.jar.disabled"
        );
        assert_eq!(list(&id).unwrap().len(), 2);
        assert!(!list(&id).unwrap()[1].enabled);
        fs::write(folder.join("fixture.jar"), "collision").unwrap();
        assert!(toggle(&id, "fixture.jar.disabled", true).is_err());
        assert_eq!(
            fs::read(folder.join("fixture.jar.disabled")).unwrap(),
            bytes
        );
        assert_eq!(fs::read(folder.join("fixture.jar")).unwrap(), b"collision");
        delete(&id, "fixture.jar.disabled").unwrap();
        assert_eq!(fs::read(folder.join("config.yml")).unwrap(), b"preserve");
        assert!(delete(&id, "config.yml").is_err());
        assert!(delete(&id, "../server.json").is_err());
    }
}
#[cfg(unix)]
#[test]
fn symlink_folder_file_and_dangling_destinations_rejected() {
    use std::os::unix::fs::symlink;
    let (t, _, id, _) = fixture("fabric");
    let outside = t.path().join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, id.root.join("mods")).unwrap();
    assert!(list(&id).is_err());
    fs::remove_file(id.root.join("mods")).unwrap();
    fs::create_dir(id.root.join("mods")).unwrap();
    let real = id.root.join("mods/fixture.jar");
    fs::write(&real, b"real").unwrap();
    symlink(
        t.path().join("missing"),
        id.root.join("mods/fixture.jar.disabled"),
    )
    .unwrap();
    assert!(toggle(&id, "fixture.jar", false).is_err());
    assert_eq!(fs::read(&real).unwrap(), b"real");
    assert!(list(&id).is_err());
    assert!(delete(&id, "fixture.jar.disabled").is_err());
}
#[tokio::test]
async fn local_copy_precommit_scope_fence_and_collision_keep_source_and_existing_files() {
    let (t, s, id, pm) = fixture("fabric");
    let op = prepare(&pm, s, id.clone()).await.unwrap();
    let source = t.path().join("guarded.jar");
    jar(&source, &[("fixture", b"retained source")]);
    let bytes = fs::read(&source).unwrap();
    let flag = AtomicBool::new(false);
    assert_eq!(
        install_local_checked(&op, &source, &flag, || Err("stale scope".into())).unwrap_err(),
        "stale scope"
    );
    assert!(list(&id).unwrap().is_empty());
    assert_eq!(fs::read(&source).unwrap(), bytes);
    let destination = id.root.join("mods/guarded.jar");
    assert!(install_local_checked(&op, &source, &flag, || {
        fs::write(&destination, b"concurrent collision").unwrap();
        Ok(())
    })
    .is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"concurrent collision");
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read_dir(id.root.join("mods")).unwrap().count(), 1);
}
#[tokio::test]
async fn cancel_and_invalid_archives_never_publish_and_zip_is_copied() {
    let (t, s, id, pm) = fixture("fabric");
    let op = prepare(&pm, s, id.clone()).await.unwrap();
    let source = t.path().join("fixture.zip");
    jar(&source, &[("fixture", b"not a datapack")]);
    let flag = AtomicBool::new(true);
    assert!(install_local(&op, &source, &flag).is_err());
    assert!(list(&id).unwrap().is_empty());
    flag.store(false, Ordering::Release);
    assert_eq!(install_local(&op, &source, &flag).unwrap(), "fixture.zip");
    assert_eq!(
        fs::read(source).unwrap(),
        fs::read(id.root.join("mods/fixture.zip")).unwrap()
    );
    let source = t.path().join("bad.jar");
    fs::write(&source, b"not a zip").unwrap();
    assert!(install_local(&op, &source, &flag).is_err());
    assert!(!id.root.join("mods/bad.jar").exists());
}
#[tokio::test]
async fn update_identity_checksum_disabled_and_same_path_atomic_replace() {
    let (t, s, id, pm) = fixture("fabric");
    fs::create_dir(id.root.join("mods")).unwrap();
    let oldpath = id.root.join("mods/old.jar.disabled");
    jar(&oldpath, &[("v", b"old")]);
    let old = original(&id, "old.jar.disabled").unwrap();
    let downloaded = t.path().join("next.jar");
    jar(&downloaded, &[("v", b"new")]);
    let op = prepare(&pm, s, id.clone()).await.unwrap();
    let flag = AtomicBool::new(false);
    let f = file(&downloaded, "new.jar");
    assert_eq!(
        publish(&op, &downloaded, &f, Some(&old), &flag).unwrap(),
        "new.jar.disabled"
    );
    assert!(!oldpath.exists());
    assert_eq!(
        fs::read(id.root.join("mods/new.jar.disabled")).unwrap(),
        fs::read(&downloaded).unwrap()
    );
    let old = original(&id, "new.jar.disabled").unwrap();
    assert_eq!(
        publish(&op, &downloaded, &f, Some(&old), &flag).unwrap(),
        "new.jar.disabled"
    );
    let next = t.path().join("next2.jar");
    jar(&next, &[("v", b"newer")]);
    let f = file(&next, "new.jar");
    publish(&op, &next, &f, Some(&old), &flag).unwrap();
    assert_eq!(
        sha1(&id.root.join("mods/new.jar.disabled")).unwrap(),
        sha1(&next).unwrap()
    );
}
#[tokio::test]
async fn update_failures_and_rollback_preserve_old_bytes() {
    let (t, s, id, pm) = fixture("fabric");
    fs::create_dir(id.root.join("mods")).unwrap();
    let oldpath = id.root.join("mods/old.jar");
    jar(&oldpath, &[("v", b"old")]);
    let oldbytes = fs::read(&oldpath).unwrap();
    let old = original(&id, "old.jar").unwrap();
    let downloaded = t.path().join("next.jar");
    jar(&downloaded, &[("v", b"new")]);
    let op = prepare(&pm, s, id.clone()).await.unwrap();
    let flag = AtomicBool::new(false);
    let original_file = file(&downloaded, "new.jar");
    for fault in [
        "hash",
        "hash-shape",
        "no-hash",
        "size",
        "filename",
        "cancel",
        "collision",
    ] {
        let mut f = original_file.clone();
        match fault {
            "hash" => {
                f.hashes.insert("sha1".into(), "0".repeat(40));
            }
            "hash-shape" => {
                f.hashes.insert("sha1".into(), "bad".into());
            }
            "no-hash" => f.hashes.clear(),
            "size" => f.size += 1,
            "filename" => f.filename = "../bad.jar".into(),
            "cancel" => flag.store(true, Ordering::Release),
            _ => fs::write(id.root.join("mods/new.jar"), b"other installed").unwrap(),
        };
        assert!(
            publish(&op, &downloaded, &f, Some(&old), &flag).is_err(),
            "{fault}"
        );
        flag.store(false, Ordering::Release);
        assert_eq!(fs::read(&oldpath).unwrap(), oldbytes);
    }
    assert_eq!(
        fs::read(id.root.join("mods/new.jar")).unwrap(),
        b"other installed"
    );
    fs::remove_file(id.root.join("mods/new.jar")).unwrap();
    assert!(publish_with_remove(
        &op,
        &downloaded,
        &original_file,
        Some(&old),
        &flag,
        |_| Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "injected old unlink failure"
        ))
    )
    .is_err());
    assert_eq!(fs::read(&oldpath).unwrap(), oldbytes);
    assert!(!id.root.join("mods/new.jar").exists());
    assert_eq!(fs::read_dir(id.root.join("mods")).unwrap().count(), 1);
    jar(&oldpath, &[("v", b"external")]);
    let changed = fs::read(&oldpath).unwrap();
    assert!(publish(&op, &downloaded, &original_file, Some(&old), &flag)
        .unwrap_err()
        .contains("changed"));
    assert_eq!(fs::read(&oldpath).unwrap(), changed);
    assert!(!id.root.join("mods/new.jar").exists());
}
#[tokio::test]
async fn fresh_metadata_and_reservation_exclude_competing_operations() {
    let (_t, s, id, pm) = fixture("paper");
    let op = prepare(&pm, s.clone(), id.clone()).await.unwrap();
    assert!(runtime::reserve(&pm, &s, "alpha", false).await.is_err());
    let mut meta = manager::find_server(&s, "alpha").unwrap();
    meta.mc_version = "1.21.2".into();
    manager::save_meta(&id.root, &meta).unwrap();
    let source = id.root.join("local.jar");
    jar(&source, &[("v", b"new")]);
    assert!(install_local(&op, &source, &AtomicBool::new(false)).is_err());
    assert!(!id.root.join("plugins").exists());
    drop(op);
    assert!(!pm.busy("alpha"));
    assert!(prepare(&pm, s, id).await.is_err());
}
#[test]
fn compatible_server_file_mc_loader_and_primary_rules() {
    let (t, _, id, _) = fixture("paper");
    let source = t.path().join("f.jar");
    jar(&source, &[("v", b"x")]);
    let mut version = version(
        &source,
        "server.jar",
        "https://cdn.modrinth.com/f.jar",
        "paper",
    );
    let mut client = version.files[0].clone();
    client.filename = "client.jar".into();
    client.env = Some(modrinth_env("unsupported"));
    version.files.insert(0, client);
    assert_eq!(
        compatible_file(vec![version.clone()], &id, "1.21.1")
            .unwrap()
            .filename,
        "server.jar"
    );
    assert!(compatible_file(vec![version.clone()], &id, "1.20.1").is_err());
    assert!(compatible_file(
        vec![version.clone()],
        &Identity {
            core: "fabric".into(),
            ..id.clone()
        },
        "1.21.1"
    )
    .is_err());
    assert!(compatible_file(vec![version.clone()], &id, ".*").is_ok());
    version.environment = "client_only".into();
    assert!(compatible_file(vec![version], &id, "").is_err());
}
fn modrinth_env(server: &str) -> crate::services::api::modrinth::FileEnv {
    crate::services::api::modrinth::FileEnv {
        server: Some(server.into()),
        client: None,
    }
}
#[test]
fn bounded_jar_icons_fabric_quilt_forge_and_malformed() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("icon.jar");
    let icon = b"icon fixture bytes";
    for (name, metadata) in [
        ("fabric.mod.json", r#"{"icon":"assets/icon.png"}"#),
        (
            "fabric.mod.json",
            r#"{"icon":{"16":"small.png","128":"assets/icon.png","512":"large.png"}}"#,
        ),
        (
            "quilt.mod.json",
            r#"{"quilt_loader":{"metadata":{"icon":"assets/icon.png"}}}"#,
        ),
        (
            "META-INF/mods.toml",
            "[[mods]]\nlogoFile = 'assets/icon.png'",
        ),
        (
            "META-INF/neoforge.mods.toml",
            "[[mods]]\nlogoFile = 'assets/icon.png'",
        ),
    ] {
        jar(
            &p,
            &[(name, metadata.as_bytes()), ("assets/icon.png", icon)],
        );
        assert_eq!(
            super::super::mod_icons::icon_bytes(&p).unwrap(),
            icon,
            "{name}"
        );
    }
    jar(
        &p,
        &[
            ("META-INF/mods.toml", b"[[mods]]\nmodId='fixture'"),
            ("logo.png", icon),
        ],
    );
    assert!(super::super::mod_icons::icon_bytes(&p).is_some());
    jar(&p, &[("fabric.mod.json", b"{bad json"), ("logo.png", icon)]);
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    jar(
        &p,
        &[
            ("fabric.mod.json", br#"{"icon":"icon.png"}"#),
            ("icon.png", &vec![0; 256 * 1024 + 1]),
        ],
    );
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    jar(&p, &[("fabric.mod.json", &vec![b' '; 1024 * 1024 + 1])]);
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
}
#[test]
fn unsupported_compression_and_corrupt_crc_are_placeholders() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("invalid.jar");
    jar(
        &p,
        &[
            ("fabric.mod.json", br#"{"icon":"icon.png"}"#),
            ("icon.png", b"fixture"),
        ],
    );
    let valid = fs::read(&p).unwrap();
    let mut bytes = valid.clone();
    for i in 0..bytes.len() - 12 {
        if &bytes[i..i + 4] == b"PK\x03\x04" {
            bytes[i + 8..i + 10].copy_from_slice(&93u16.to_le_bytes());
        } else if &bytes[i..i + 4] == b"PK\x01\x02" {
            bytes[i + 10..i + 12].copy_from_slice(&93u16.to_le_bytes());
        }
    }
    fs::write(&p, &bytes).unwrap();
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    assert!(validate_archive(&p).unwrap_err().contains("compression"));
    let mut bytes = valid;
    let at = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    bytes[at + 16..at + 20].copy_from_slice(&0u32.to_le_bytes());
    fs::write(&p, &bytes).unwrap();
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    assert!(validate_archive(&p).is_err());
}
pub(crate) fn http_once(
    status: &str,
    body: Vec<u8>,
    extra: &str,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let status = status.to_string();
    let extra = extra.to_string();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 4096];
        let mut length = None;
        loop {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let text = String::from_utf8_lossy(&request[..end]);
                let len = *length.get_or_insert_with(|| {
                    text.lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0)
                });
                if request.len() >= end + 4 + len {
                    break;
                }
            }
        }
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
            body.len()
        );
        let _ = stream.write_all(&body);
        String::from_utf8_lossy(&request).into_owned()
    });
    (format!("http://{addr}"), thread)
}
#[tokio::test]
async fn exact_hash_update_endpoint_body_unknown_hash_and_wildcard() {
    let hash = "a".repeat(40);
    let body = serde_json::to_vec(
        &serde_json::json!({"id":"exact-version","project_id":"exact-project","files":[]}),
    )
    .unwrap();
    let (url, thread) = http_once("200 OK", body, "");
    let version = crate::services::api::modrinth::version_file_update_at(
        &reqwest::Client::new(),
        &url,
        &hash,
        "1.21.1",
        "paper",
    )
    .await
    .unwrap();
    assert_eq!(version.project_id, "exact-project");
    let request = thread.join().unwrap();
    assert!(request.starts_with(&format!("POST /version_file/{hash}/update?algorithm=sha1 ")));
    let body: serde_json::Value =
        serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"loaders":["paper"],"game_versions":["1.21.1"]})
    );
    let (url, thread) = http_once("404 Not Found", vec![], "");
    let err = crate::services::api::modrinth::version_file_update_at(
        &reqwest::Client::new(),
        &url,
        &hash,
        "1.21.1",
        "fabric",
    )
    .await
    .unwrap_err();
    assert!(err.contains("unknown"));
    thread.join().unwrap();
    let search = crate::services::api::modrinth::search_url(
        "name",
        "plugin",
        &["paper".into()],
        Some(".*"),
        40,
    )
    .unwrap();
    assert!(!search.contains("versions"));
}
#[tokio::test]
async fn download_status_partial_body_size_limits_and_staged_no_publish() {
    let (url, thread) = http_once("403 Forbidden", b"denied".to_vec(), "");
    assert!(fetch(&url, 256).await.is_err());
    thread.join().unwrap();
    let (url, thread) = http_once("200 OK", vec![0; 257], "");
    assert!(fetch(&url, 256).await.is_err());
    thread.join().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0; 1024];
        let _ = s.read(&mut b);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial")
            .unwrap();
    });
    assert!(fetch(&url, 256).await.is_err());
    thread.join().unwrap();
}
#[test]
fn cache_limits_count_bytes_and_failure_retry() {
    let cache = media::Cache::default();
    for i in 0..400 {
        cache.insert(format!("{i}"), None);
    }
    assert_eq!(cache.len(), 256);
    cache.clear_failures();
    assert!(cache.is_empty());
    let image = media::Image {
        width: 512,
        height: 512,
        rgba: Arc::new(vec![0; 1024 * 1024]),
    };
    for i in 0..100 {
        cache.insert(format!("{i}"), Some(image.clone()));
    }
    assert_eq!(cache.len(), 64);
}
#[cfg(unix)]
#[test]
fn jar_zip64_hostility_only_memory_limited_child() {
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new("timeout")
        .args([
            "20s",
            "bash",
            "-c",
            "ulimit -c 0; ulimit -v 524288; ulimit -t 10; exec \"$1\" --exact \"$2\" --nocapture",
            "jar-limit",
        ])
        .arg(exe)
        .arg("services::server::mods::tests::jar_zip64_child")
        .env("MCSM_JAR_HOSTILE_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("bounded mods icon placeholder"));
}
#[cfg(unix)]
#[test]
fn jar_zip64_child() {
    if std::env::var_os("MCSM_JAR_HOSTILE_CHILD").is_none() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("hostile.jar");
    let mut file = File::create(&p).unwrap();
    let mut record = vec![];
    record.extend(b"PK\x06\x06");
    record.extend((44u64 + 1024 * 1024 * 1024).to_le_bytes());
    record.extend([0; 44]);
    file.write_all(&record).unwrap();
    // First exercise the shared preflight with a small actual archive and a
    // gigantic declared extensible sector, not merely the file-size cap.
    let mut ending = vec![];
    ending.extend(b"PK\x06\x07");
    ending.extend(0u32.to_le_bytes());
    ending.extend(0u64.to_le_bytes());
    ending.extend(1u32.to_le_bytes());
    ending.extend(b"PK\x05\x06");
    ending.extend([0; 18]);
    file.write_all(&ending).unwrap();
    file.flush().unwrap();
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    assert!(validate_archive(&p).is_err());
    file.set_len(56 + 1024 * 1024 * 1024).unwrap();
    use std::io::Seek;
    file.seek(std::io::SeekFrom::End(0)).unwrap();
    let mut ending = vec![];
    ending.extend(b"PK\x06\x07");
    ending.extend(0u32.to_le_bytes());
    ending.extend(0u64.to_le_bytes());
    ending.extend(1u32.to_le_bytes());
    ending.extend(b"PK\x05\x06");
    ending.extend([0; 18]);
    file.write_all(&ending).unwrap();
    drop(file);
    assert!(super::super::mod_icons::icon_bytes(&p).is_none());
    assert!(validate_archive(&p).is_err());
    println!("bounded mods icon placeholder");
}
