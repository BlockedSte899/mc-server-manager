use super::*;
use crate::services::importer;
use crate::services::{
    events::StderrSink,
    provision::{
        self,
        tests::{context, jar, FakeCore},
    },
    server::{export, manager},
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn archive(entries: Vec<(&str, Vec<u8>)>) -> tempfile::NamedTempFile {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    {
        let mut w = zip::ZipWriter::new(tmp.as_file_mut());
        for (name, bytes) in entries {
            w.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            w.write_all(&bytes).unwrap();
        }
        w.finish().unwrap();
    }
    tmp
}
fn index(files: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"formatVersion":1,"game":"minecraft","name":"Pack","dependencies":{"minecraft":"1.21-pre3","fabric-loader":"0.16.10-beta.2"},"files":files})).unwrap()
}
fn file(path: &str, bytes: &[u8], env: &str) -> serde_json::Value {
    let mut h = Hashes::default();
    h.update(bytes);
    let h = h.finish();
    serde_json::json!({"path":path,"hashes":h.hashes,"fileSize":h.size,"downloads":[],"env":{"server":env}})
}
pub(crate) struct FakePack {
    pub calls: AtomicUsize,
    pub bytes: Vec<u8>,
    pub cf_fail: bool,
}
impl Default for FakePack {
    fn default() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            bytes: b"artifact".to_vec(),
            cf_fail: false,
        }
    }
}
impl PackIo for FakePack {
    fn download(
        &self,
        _: String,
        dest: PathBuf,
        _: Arc<AtomicBool>,
        _: SharedSink,
        _: String,
        _: u64,
    ) -> Job<Result<(), String>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let bytes = self.bytes.clone();
        Box::pin(async move {
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::write(dest, bytes).unwrap();
            Ok(())
        })
    }
    fn curseforge_file(&self, _: String, _: i64, file: i64) -> Job<Result<CfArtifact, String>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let fail = self.cf_fail;
        let mut h = Hashes::default();
        h.update(&self.bytes);
        let integrity = h.finish();
        Box::pin(async move {
            if fail {
                Err("Restricted download".into())
            } else {
                Ok(CfArtifact {
                    filename: format!("exact-{file}.jar"),
                    url: "https://fixture.invalid/file.jar?opaque=query".into(),
                    size: integrity.size,
                    sha1: integrity.hashes.get("sha1").cloned(),
                })
            }
        })
    }
}
async fn extract(
    pack: PreparedPack,
    dest: &Path,
    io: Arc<dyn PackIo>,
) -> Result<Vec<String>, String> {
    materialize(
        pack,
        dest.into(),
        Settings::default(),
        io,
        Arc::new(AtomicBool::new(false)),
        Arc::new(StderrSink),
        "fixture".into(),
    )
    .await
}
#[test]
fn independent_known_sha1_sha512_streaming_fixture() {
    let mut source = &b"abc"[..];
    let h = stream(&mut source, &mut std::io::sink(), &AtomicBool::new(false)).unwrap();
    assert_eq!(h.size, Some(3));
    assert_eq!(h.hashes["sha1"], "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(h.hashes["sha512"],"ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f");
}
#[test]
fn rejects_traversal_absolute_drive_backslash_and_runtime_overrides() {
    for path in [
        "../escape",
        "/escape",
        "C:/escape",
        "mods\\escape",
        "mods/../escape",
        "overrides/server.json",
        "overrides/run.sh",
        "server-overrides/libraries/a.jar",
        "overrides/.fabric/hijack.jar",
    ] {
        let a = archive(vec![
            ("modrinth.index.json", index(serde_json::json!([]))),
            (path, b"x".to_vec()),
        ]);
        assert!(
            prepare(a.path(), &Settings::default()).is_err(),
            "accepted {path}"
        );
    }
    for target in ["../x", "/x", "C:/x", "a\\b"] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&index(serde_json::json!([]))).unwrap();
        value["overrides"] = serde_json::json!({"safe":target});
        let a = archive(vec![
            ("modrinth.index.json", serde_json::to_vec(&value).unwrap()),
            ("safe/a.txt", b"a".to_vec()),
        ]);
        assert!(prepare(a.path(), &Settings::default()).is_err());
    }
}
#[test]
fn rejects_case_duplicates_and_file_directory_prefix_conflicts() {
    for names in [["mods/A.jar", "mods/a.jar"], ["mods", "mods/a.jar"]] {
        let a = archive(vec![
            ("modrinth.index.json", index(serde_json::json!([]))),
            (names[0], b"a".to_vec()),
            (names[1], b"b".to_vec()),
        ]);
        assert!(prepare(a.path(), &Settings::default()).is_err());
    }
}
#[test]
fn invalid_json_oversized_manifest_crc_and_ambiguous_manifests_fail_offline() {
    for data in [b"invalid JSON".to_vec(), vec![b' '; 2 * 1024 * 1024 + 1]] {
        let a = archive(vec![("modrinth.index.json", data)]);
        assert!(prepare(a.path(), &Settings::default()).is_err());
    }
    let a = archive(vec![
        ("modrinth.index.json", index(serde_json::json!([]))),
        ("overrides/a.txt", b"unique-payload".to_vec()),
    ]);
    let mut bytes = std::fs::read(a.path()).unwrap();
    let p = bytes
        .windows(14)
        .position(|w| w == b"unique-payload")
        .unwrap();
    bytes[p] = b'X';
    std::fs::write(a.path(), bytes).unwrap();
    assert!(prepare(a.path(), &Settings::default()).is_err());
    let a = archive(vec![
        ("modrinth.index.json", index(serde_json::json!([]))),
        ("manifest.json", b"{}".to_vec()),
    ]);
    assert!(prepare(a.path(), &Settings::default()).is_err());
}
#[test]
fn exact_snapshot_alpha_forge_composite_and_unknown_constraints() {
    for mc in ["24w05a", "1.21-pre3", "1.20.1"] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&index(serde_json::json!([]))).unwrap();
        value["dependencies"] = serde_json::json!({"minecraft":mc,"forge":"1.20.1-47.2.0-beta.1"});
        if mc != "1.20.1" {
            value["dependencies"]["forge"] = "47.2.0-beta.1".into();
        }
        let a = archive(vec![(
            "modrinth.index.json",
            serde_json::to_vec(&value).unwrap(),
        )]);
        let p = prepare(a.path(), &Settings::default()).unwrap();
        assert_eq!(p.inspection.mc_version, mc);
        assert_eq!(
            p.inspection.loader_version.as_deref(),
            Some("47.2.0-beta.1")
        );
    }
    for dep in ["*", ">=47.2.0", "[47,48)"] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&index(serde_json::json!([]))).unwrap();
        value["dependencies"]["fabric-loader"] = dep.into();
        let a = archive(vec![(
            "modrinth.index.json",
            serde_json::to_vec(&value).unwrap(),
        )]);
        assert!(prepare(a.path(), &Settings::default()).is_err());
    }
}
#[tokio::test]
async fn standard_overrides_priority_legacy_embedded_snapshot_and_properties_preserved() {
    let data = b"embedded fixture";
    let a = archive(vec![
        (
            "modrinth.index.json",
            index(serde_json::json!([file(
                "mods/example.jar",
                data,
                "required"
            )])),
        ),
        ("minecraft/mods/example.jar", data.to_vec()),
        ("overrides/config/test.txt", b"generic".to_vec()),
        ("server-overrides/config/test.txt", b"server".to_vec()),
        ("client-overrides/ignored.txt", b"client".to_vec()),
        ("overrides/server.properties", b"motd=pack\n".to_vec()),
    ]);
    let pack = prepare(a.path(), &Settings::default()).unwrap();
    std::fs::write(a.path(), "source changed after snapshot").unwrap();
    let dest = tempfile::tempdir().unwrap();
    let io = Arc::new(FakePack::default());
    extract(pack, dest.path(), io.clone()).await.unwrap();
    assert_eq!(
        std::fs::read(dest.path().join("mods/example.jar")).unwrap(),
        data
    );
    assert_eq!(
        std::fs::read_to_string(dest.path().join("config/test.txt")).unwrap(),
        "server"
    );
    assert_eq!(
        std::fs::read_to_string(dest.path().join("server.properties")).unwrap(),
        "motd=pack\n"
    );
    assert!(!dest.path().join("ignored.txt").exists());
    assert_eq!(io.calls.load(Ordering::Acquire), 0);
}
#[tokio::test]
async fn required_missing_fails_optional_warns_client_unsupported_never_downloads() {
    let io = Arc::new(FakePack::default());
    let dest = tempfile::tempdir().unwrap();
    let a = archive(vec![(
        "modrinth.index.json",
        index(serde_json::json!([file(
            "mods/missing.jar",
            b"x",
            "required"
        )])),
    )]);
    assert!(extract(
        prepare(a.path(), &Settings::default()).unwrap(),
        dest.path(),
        io.clone()
    )
    .await
    .is_err());
    let mut skipped = file("mods/client.jar", b"x", "unsupported");
    skipped["downloads"] = serde_json::json!(["file:///must-not-read"]);
    let a = archive(vec![(
        "modrinth.index.json",
        index(serde_json::json!([
            file("mods/optional.jar", b"x", "optional"),
            skipped
        ])),
    )]);
    let warnings = extract(
        prepare(a.path(), &Settings::default()).unwrap(),
        dest.path(),
        io.clone(),
    )
    .await
    .unwrap();
    assert_eq!(warnings.len(), 2);
    assert_eq!(io.calls.load(Ordering::Acquire), 0);
    assert!(!dest.path().join("mods/client.jar").exists());
}
#[tokio::test]
async fn embedded_and_downloaded_checksums_sizes_are_enforced() {
    for property in ["sha1", "sha512", "fileSize"] {
        let mut f = file("mods/a.jar", b"expected", "required");
        if property == "fileSize" {
            f[property] = 999.into();
        } else {
            f["hashes"][property] = "0".repeat(if property == "sha1" { 40 } else { 128 }).into();
        }
        let a = archive(vec![
            ("modrinth.index.json", index(serde_json::json!([f]))),
            ("mods/a.jar", b"expected".to_vec()),
        ]);
        assert!(prepare(a.path(), &Settings::default()).is_err());
    }
    let mut f = file("mods/a.jar", b"expected", "required");
    f["downloads"] = serde_json::json!(["https://fixture.invalid/a.jar"]);
    let a = archive(vec![("modrinth.index.json", index(serde_json::json!([f])))]);
    let dest = tempfile::tempdir().unwrap();
    assert!(extract(
        prepare(a.path(), &Settings::default()).unwrap(),
        dest.path(),
        Arc::new(FakePack::default())
    )
    .await
    .is_err());
}
#[test]
fn cf_nested_primary_legacy_default_required_and_metadata_exact_file() {
    for loaders in [
        serde_json::json!({"minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-1.20.1-47.2.0","primary":true},{"id":"fabric-0.15.0","primary":false}]},"files":[{"projectID":1,"fileID":42}]}),
        serde_json::json!({"minecraft":{"version":"1.20.1"},"modLoaders":["forge-47.2.0"],"files":[{"projectID":1,"fileID":42}]}),
    ] {
        let a = archive(vec![(
            "manifest.json",
            serde_json::to_vec(&loaders).unwrap(),
        )]);
        let p = prepare(a.path(), &Settings::default()).unwrap();
        assert_eq!(p.inspection.core, "forge");
        assert_eq!(p.inspection.loader_version.as_deref(), Some("47.2.0"));
        assert!(p.cf[0].required);
    }
    let value = serde_json::json!({"data":{"id":42,"fileName":"exact.jar","downloadUrl":"https://cdn.invalid/exact.jar?opaque=foo","fileLength":3,"hashes":[{"algo":1,"value":"a9993e364706816aba3e25717850c26c9cd0d89d"}]}});
    let a = parse_cf_artifact(&value, 42).unwrap();
    assert_eq!(a.filename, "exact.jar");
    assert_eq!(a.size, Some(3));
    assert!(parse_cf_artifact(&value, 43).is_err());
    let mut v = value.clone();
    v["data"]["downloadUrl"] = serde_json::Value::Null;
    assert!(parse_cf_artifact(&v, 42).is_err());
    v = value;
    v["data"]["fileName"] = "../escape.jar".into();
    assert!(parse_cf_artifact(&v, 42).is_err());
}
#[tokio::test]
async fn cf_missing_key_required_fails_before_any_core_or_remote_io() {
    let temp = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: temp.path().join("servers").to_string_lossy().into(),
        ..Default::default()
    };
    let core = Arc::new(crate::app_core::CoreState::new(settings));
    let core_io = Arc::new(FakeCore::default());
    let pack_io = Arc::new(FakePack::default());
    let value =
        serde_json::json!({"minecraft":{"version":"1.21.1"},"files":[{"projectID":1,"fileID":2}]});
    let a = archive(vec![("manifest.json", serde_json::to_vec(&value).unwrap())]);
    let req = crate::services::importer::ImportRequest {
        path: a.path().to_string_lossy().into(),
        name: None,
        java: 21,
        min_ram: 512,
        max_ram: 1024,
        accept_eula: true,
    };
    let result = provision::import(
        core.clone(),
        req,
        provision::Dependencies {
            core: core_io.clone(),
            pack: pack_io.clone(),
        },
        context(),
    )
    .await;
    assert!(result.unwrap_err().contains("CurseForge API key"));
    assert_eq!(core_io.calls.load(Ordering::Acquire), 0);
    assert_eq!(pack_io.calls.load(Ordering::Acquire), 0);
    assert!(manager::list_servers(&core.settings.lock().await.clone()).is_empty());
}
#[tokio::test]
async fn export_standard_index_independent_parser_core_and_disabled_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: temp.path().join("servers").to_string_lossy().into(),
        ..Default::default()
    };
    std::fs::create_dir_all(settings.server_folder("source/plugins")).unwrap();
    let core = Arc::new(crate::app_core::CoreState::new(settings.clone()));
    let io = Arc::new(FakeCore::default());
    let deps = provision::Dependencies {
        core: io,
        pack: Arc::new(FakePack::default()),
    };
    let mut meta = provision::create(
        core.clone(),
        provision::tests::request("paper"),
        deps.clone(),
        context(),
    )
    .await
    .unwrap();
    meta.name = "Roundtrip".into();
    manager::save_meta(&settings.server_folder(&meta.id), &meta).unwrap();
    let root = settings.server_folder(&meta.id);
    std::fs::create_dir(root.join("plugins")).unwrap();
    for name in [
        "a.jar",
        "b.jar.disabled",
        "c.zip",
        "d.jar.disabled.zip",
        "e.zip.disabled",
    ] {
        std::fs::write(root.join("plugins").join(name), jar()).unwrap();
    }
    std::fs::write(root.join("server.properties"), "secret=do-not-export").unwrap();
    let result = export::export_mrpack(&root, &meta, &settings.servers_dir()).unwrap();
    let second = export::export_mrpack(&root, &meta, &settings.servers_dir()).unwrap();
    assert_ne!(result.path, second.path);
    assert_eq!(result.files, 5);
    let mut zip = zip::ZipArchive::new(File::open(&result.path).unwrap()).unwrap();
    let names = zip.file_names().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(names.len(), 6);
    assert!(names
        .iter()
        .all(|n| n == "modrinth.index.json" || n.starts_with("server-overrides/plugins/")));
    let mut text = String::new();
    zip.by_name("modrinth.index.json")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let index: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(index["formatVersion"], 1);
    assert_eq!(index["files"], serde_json::json!([]));
    assert_eq!(index["mcsm"]["core"], "paper");
    assert_eq!(index["mcsm"]["artifacts"].as_array().unwrap().len(), 5);
    for f in index["mcsm"]["artifacts"].as_array().unwrap() {
        assert_eq!(f["hashes"]["sha512"].as_str().unwrap().len(), 128);
        assert!(f["fileSize"].as_u64().unwrap() > 0);
    }
    let req = importer::ImportRequest {
        path: result.path,
        name: Some("Reimport".into()),
        java: 21,
        min_ram: 512,
        max_ram: 1024,
        accept_eula: true,
    };
    let imported = provision::import(core, req, deps, context()).await.unwrap();
    assert_eq!(imported.core, "paper");
    for name in [
        "a.jar",
        "b.jar.disabled",
        "c.zip",
        "d.jar.disabled.zip",
        "e.zip.disabled",
    ] {
        assert_eq!(
            std::fs::read(
                settings
                    .server_folder(&imported.id)
                    .join("plugins")
                    .join(name)
            )
            .unwrap(),
            jar()
        );
    }
}
#[test]
fn empty_export_does_not_create_source_folder_and_cancel_has_no_published_partial() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("server");
    std::fs::create_dir(&root).unwrap();
    let meta:manager::ServerMeta=serde_json::from_value(serde_json::json!({"name":"Empty","id":"server","java":21,"core":"paper","mc_version":"1.21.1","loader_version":null,"build":null,"jar":"never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"source_url":null})).unwrap();
    let result = export::export_mrpack(&root, &meta, temp.path()).unwrap();
    assert_eq!(result.files, 0);
    assert!(!root.join("plugins").exists());
    let baseline = std::fs::read(&result.path).unwrap();
    assert!(
        export::export_mrpack_cancellable(&root, &meta, temp.path(), &AtomicBool::new(true))
            .is_err()
    );
    assert_eq!(std::fs::read(result.path).unwrap(), baseline);
    assert_eq!(
        std::fs::read_dir(temp.path().join("exports"))
            .unwrap()
            .count(),
        1
    );
}
#[cfg(unix)]
#[test]
fn export_rejects_symlink_and_hardlink_artifacts_without_leaking() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("server");
    std::fs::create_dir_all(root.join("plugins")).unwrap();
    let target = temp.path().join("outside");
    std::fs::write(&target, b"protected").unwrap();
    let meta:manager::ServerMeta=serde_json::from_value(serde_json::json!({"name":"Links","id":"server","java":21,"core":"paper","mc_version":"1.21.1","loader_version":null,"build":null,"jar":"never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"source_url":null})).unwrap();
    symlink(&target, root.join("plugins/leak.jar")).unwrap();
    assert!(export::export_mrpack(&root, &meta, temp.path()).is_err());
    std::fs::remove_file(root.join("plugins/leak.jar")).unwrap();
    std::fs::hard_link(&target, root.join("plugins/leak.jar")).unwrap();
    assert!(export::export_mrpack(&root, &meta, temp.path()).is_err());
    assert_eq!(std::fs::read(target).unwrap(), b"protected");
}

#[test]
fn streaming_budget_links_duplicates_and_sfx_are_rejected() {
    let mut out = Vec::new();
    assert!(stream_limited(&mut &b"123456789"[..], &mut out, &AtomicBool::new(false), 8).is_err());
    assert!(out.is_empty());
    let a = archive(vec![
        ("modrinth.index.json", index(serde_json::json!([]))),
        ("one.txt", b"1".to_vec()),
        ("two.txt", b"2".to_vec()),
    ]);
    let mut bytes = std::fs::read(a.path()).unwrap();
    for i in 0..bytes.len() - 6 {
        if &bytes[i..i + 7] == b"two.txt" {
            bytes[i..i + 7].copy_from_slice(b"one.txt");
        }
    }
    std::fs::write(a.path(), bytes).unwrap();
    assert!(prepare(a.path(), &Settings::default()).is_err());
    let a = archive(vec![("modrinth.index.json", index(serde_json::json!([])))]);
    let mut bytes = b"SFX!".to_vec();
    bytes.extend(std::fs::read(a.path()).unwrap());
    std::fs::write(a.path(), bytes).unwrap();
    assert!(prepare(a.path(), &Settings::default()).is_err());
    let mut a = tempfile::NamedTempFile::new().unwrap();
    {
        let mut zip = zip::ZipWriter::new(a.as_file_mut());
        zip.start_file(
            "modrinth.index.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&index(serde_json::json!([]))).unwrap();
        zip.add_symlink(
            "overrides/link",
            "/outside",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.finish().unwrap();
    }
    assert!(prepare(a.path(), &Settings::default()).is_err());
}

#[tokio::test]
async fn cf_exact_native_endpoint_header_redaction_and_redirect_denial() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for redirect in [false, true] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut buffer).await.unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buffer[..n]);
                assert!(request.len() < 8192);
            }
            let body=serde_json::to_string(&serde_json::json!({"data":{"id":42,"fileName":"exact.jar","downloadUrl":"https://cdn.invalid/exact.jar?opaque=query","fileLength":3,"hashes":[{"algo":1,"value":"a9993e364706816aba3e25717850c26c9cd0d89d"}]}})).unwrap();
            let response = if redirect {
                "HTTP/1.1 302 Found\r\nLocation: https://must-not-contact.invalid/\r\nContent-Length: 0\r\n\r\n".to_string()
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            };
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        let result = curseforge_metadata(&base, "fixture-only-key".into(), 9, 42, true).await;
        if redirect {
            let error = result.err().unwrap();
            assert!(!error.contains("fixture-only-key"));
            assert!(!error.contains("must-not-contact"));
        } else {
            let artifact = result.unwrap();
            assert_eq!(artifact.filename, "exact.jar");
            assert_eq!(
                artifact.sha1.as_deref(),
                Some("a9993e364706816aba3e25717850c26c9cd0d89d")
            );
        }
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /v1/mods/9/files/42 HTTP/1.1\r\n"));
        assert!(!request.lines().next().unwrap().contains("fixture-only-key"));
        assert!(request
            .to_lowercase()
            .contains("x-api-key: fixture-only-key\r\n"));
    }
}

#[tokio::test]
async fn native_stream_download_partial_budget_cancellation_and_secret_errors() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let temp = tempfile::tempdir().unwrap();
    for (header, payload, limit) in [
        ("Content-Length: 100", b"ab".as_slice(), 1024),
        (
            "Transfer-Encoding: chunked",
            b"9\r\n123456789\r\n0\r\n\r\n".as_slice(),
            8,
        ),
        ("Content-Length: 0", b"".as_slice(), 1024),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/file?credential=fixture-secret",
            listener.local_addr().unwrap()
        );
        let header = header.to_string();
        let payload = payload.to_vec();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req = [0; 4096];
            let _ = stream.read(&mut req).await.unwrap();
            stream
                .write_all(format!("HTTP/1.1 200 OK\r\n{header}\r\n\r\n").as_bytes())
                .await
                .unwrap();
            stream.write_all(&payload).await.unwrap();
        });
        let dest = temp.path().join("artifact.jar");
        std::fs::write(&dest, b"existing").unwrap();
        let error = download::download_limited(
            &crate::services::api::client(),
            &url,
            &dest,
            None,
            "job:fixture:core",
            &AtomicBool::new(false),
            limit,
        )
        .await
        .unwrap_err();
        assert!(!error.contains("fixture-secret"));
        assert_eq!(std::fs::read(dest).unwrap(), b"existing");
        server.await.unwrap();
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/slow", listener.local_addr().unwrap());
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut req = [0; 4096];
        let _ = stream.read(&mut req).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\na")
            .await
            .unwrap();
        entered_tx.send(()).unwrap();
        let _ = release_rx.await;
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let dest = temp.path().join("cancelled.jar");
    let target = dest.clone();
    let work = tokio::spawn(async move {
        download::download_cancellable(
            &crate::services::api::client(),
            &url,
            &target,
            None,
            "job:fixture:core",
            &c,
        )
        .await
    });
    entered_rx.await.unwrap();
    cancel.store(true, Ordering::Release);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), work)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    let _ = release_tx.send(());
    server.await.unwrap();
    assert!(!dest.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn pack_zip64_memory_limited_child() {
    let output = std::process::Command::new("timeout")
        .args([
            "20s",
            "bash",
            "-c",
            "ulimit -c 0; ulimit -v 524288; ulimit -t 10; exec \"$1\" --exact \"$2\" --nocapture",
            "pack-limit",
        ])
        .arg(std::env::current_exe().unwrap())
        .arg("services::importer::pack::tests::pack_zip64_child_worker")
        .env("MCSM_PACK_ZIP64_CHILD_5E", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("bounded pack ZIP64 error"));
}
#[cfg(target_os = "linux")]
#[test]
fn pack_zip64_child_worker() {
    if std::env::var_os("MCSM_PACK_ZIP64_CHILD_5E").is_none() {
        return;
    }
    use std::io::{Seek, SeekFrom};
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let mut header = b"PK\x03\x04".to_vec();
    header.resize(30, 0);
    file.write_all(&header).unwrap();
    let offset = 30u64;
    let extension = 1024 * 1024 * 1024u64;
    let mut record = b"PK\x06\x06".to_vec();
    record.extend((44 + extension).to_le_bytes());
    record.extend(45u16.to_le_bytes());
    record.extend(45u16.to_le_bytes());
    record.extend([0; 8]);
    record.extend(0u64.to_le_bytes());
    record.extend(0u64.to_le_bytes());
    record.extend(0u64.to_le_bytes());
    record.extend(0u64.to_le_bytes());
    file.write_all(&record).unwrap();
    file.seek(SeekFrom::Start(offset + 56 + extension)).unwrap();
    let mut end = b"PK\x06\x07".to_vec();
    end.extend(0u32.to_le_bytes());
    end.extend(offset.to_le_bytes());
    end.extend(1u32.to_le_bytes());
    end.extend(b"PK\x05\x06");
    end.extend([0; 4]);
    end.extend([255; 12]);
    end.extend([0; 2]);
    file.write_all(&end).unwrap();
    let error = prepare(file.path(), &Settings::default()).err().unwrap();
    assert!(error.contains("archive metadata exceeds limits"));
    println!("bounded pack ZIP64 error: {error}");
}

#[test]
fn export_change_and_cooperative_cancel_discard_staging_without_source_writes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("server");
    std::fs::create_dir_all(root.join("plugins")).unwrap();
    let source = root.join("plugins/a.jar");
    let bytes = jar();
    std::fs::write(&source, &bytes).unwrap();
    let meta:manager::ServerMeta=serde_json::from_value(serde_json::json!({"name":"Changes","id":"server","java":21,"core":"paper","mc_version":"1.21.1","loader_version":null,"build":null,"jar":"never-run.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"source_url":null})).unwrap();
    let cancel = AtomicBool::new(false);
    let changed = AtomicBool::new(false);
    let result =
        export::export_mrpack_with_progress(&root, &meta, temp.path(), &cancel, &|_, _| {
            if !changed.swap(true, Ordering::AcqRel) {
                std::fs::write(&source, b"external concurrent mutation").unwrap();
            }
        });
    assert!(result.unwrap_err().contains("changed"));
    assert_eq!(
        std::fs::read_dir(temp.path().join("exports"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        std::fs::read(&source).unwrap(),
        b"external concurrent mutation"
    );
    std::fs::write(&source, &bytes).unwrap();
    let result =
        export::export_mrpack_with_progress(&root, &meta, temp.path(), &cancel, &|_, _| {
            cancel.store(true, Ordering::Release);
        });
    assert!(result.is_err());
    assert_eq!(
        std::fs::read_dir(temp.path().join("exports"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(std::fs::read(source).unwrap(), bytes);
}

fn with_extension(files: serde_json::Value, artifacts: serde_json::Value) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_slice(&index(files)).unwrap();
    value["mcsm"] = serde_json::json!({"core":"fabric","artifacts":artifacts});
    serde_json::to_vec(&value).unwrap()
}
fn extension_file(path: &str, bytes: &[u8]) -> serde_json::Value {
    let mut value = file(path, bytes, "required");
    value.as_object_mut().unwrap().remove("downloads");
    value
}
#[test]
fn nested_legacy_override_amplification_is_bounded_at_final_targets() {
    let mut overrides = serde_json::Map::new();
    let mut prefix = String::new();
    for n in 0..100 {
        if n > 0 {
            prefix.push('/');
        }
        prefix.push('a');
        overrides.insert(prefix.clone(), format!("alias{n}").into());
    }
    let mut value: serde_json::Value =
        serde_json::from_slice(&index(serde_json::json!([]))).unwrap();
    value["overrides"] = overrides.into();
    let mut records = vec![(
        "modrinth.index.json".to_string(),
        serde_json::to_vec(&value).unwrap(),
    )];
    for n in 0..201 {
        records.push((format!("{prefix}/{n}.txt"), Vec::new()));
    }
    let input = archive(
        records
            .iter()
            .map(|(name, data)| (name.as_str(), data.clone()))
            .collect(),
    );
    assert!(input.as_file().metadata().unwrap().len() < 200_000);
    let start = std::time::Instant::now();
    let error = prepare(input.path(), &Settings::default()).err().unwrap();
    assert!(error.contains("Too many planned pack targets"), "{error}");
    eprintln!(
        "bounded nested overrides: 202 ZIP entries / 20100 projected targets rejected in {:?}",
        start.elapsed()
    );
}
#[test]
fn final_target_limit_accepts_exact_boundary_replacement_and_rejects_prefix_case_aliases() {
    let mut plans = BTreeMap::new();
    for n in 0..MAX_ENTRIES {
        insert(
            &mut plans,
            Plan {
                target: format!("mods/p{n:05}.jar"),
                entry: None,
                urls: Vec::new(),
                integrity: Integrity::default(),
                optional: false,
                priority: 0,
            },
        )
        .unwrap();
    }
    let mut replacement = plans["mods/p00000.jar"].clone();
    replacement.priority = 2;
    replacement.entry = Some("server-overrides/mods/p00000.jar".into());
    insert(&mut plans, replacement).unwrap();
    assert_eq!(plans.len(), MAX_ENTRIES);
    let mut excess = plans["mods/p00000.jar"].clone();
    excess.target = "mods/extra.jar".into();
    assert!(insert(&mut plans, excess)
        .unwrap_err()
        .contains("Too many planned pack targets"));
    let mut case = plans["mods/p00000.jar"].clone();
    case.target = "mods/P00000.jar".into();
    case.priority = 3;
    assert!(insert(&mut plans, case).is_err());
    let mut small = BTreeMap::new();
    let plan = plans["mods/p00000.jar"].clone();
    insert(&mut small, plan.clone()).unwrap();
    for target in ["mods", "mods/p00000.jar/child"] {
        let mut colliding = plan.clone();
        colliding.target = target.into();
        assert!(insert(&mut small, colliding)
            .unwrap_err()
            .contains("file/directory"));
    }
}
#[tokio::test]
async fn cf_combined_override_remote_limit_is_checked_before_remote_io_or_publication() {
    let manifest = |count: usize| {
        serde_json::to_vec(&serde_json::json!({"name":"CF boundary","minecraft":{"version":"1.21.1"},"files":(0..count).map(|n|serde_json::json!({"projectID":1,"fileID":n+1})).collect::<Vec<_>>()})).unwrap()
    };
    let paths = (0..MAX_ENTRIES - 1)
        .map(|n| format!("overrides/config/f{n:05}.txt"))
        .collect::<Vec<_>>();
    let make = |count| {
        let mut records = vec![("manifest.json", manifest(count))];
        records.extend(paths.iter().map(|name| (name.as_str(), Vec::new())));
        archive(records)
    };
    let valid = make(1);
    let prepared = prepare(valid.path(), &Settings::default()).unwrap();
    assert_eq!(prepared.inspection.files, MAX_ENTRIES);
    assert_eq!(prepared.plans.len(), MAX_ENTRIES - 1);
    assert_eq!(prepared.cf.len(), 1);
    let excess = make(2);
    assert!(prepare(excess.path(), &Settings::default())
        .err()
        .unwrap()
        .contains("Too many planned pack targets"));
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("servers");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("protected.txt"), b"unchanged").unwrap();
    let settings = Settings {
        servers_dir: root.to_string_lossy().into(),
        curseforge_api_key: Some("fixture-key-not-sent".into()),
        ..Default::default()
    };
    let core = Arc::new(crate::app_core::CoreState::new(settings.clone()));
    let core_io = Arc::new(FakeCore::default());
    let pack_io = Arc::new(FakePack::default());
    let request = importer::ImportRequest {
        path: excess.path().to_string_lossy().into(),
        name: None,
        java: 21,
        min_ram: 512,
        max_ram: 1024,
        accept_eula: true,
    };
    let error = provision::import(
        core.clone(),
        request,
        provision::Dependencies {
            core: core_io.clone(),
            pack: pack_io.clone(),
        },
        context(),
    )
    .await
    .unwrap_err();
    assert!(error.contains("Too many planned pack targets"));
    assert_eq!(core_io.calls.load(Ordering::Acquire), 0);
    assert_eq!(pack_io.calls.load(Ordering::Acquire), 0);
    assert!(!core.process.has_operations());
    assert!(manager::list_servers(&settings).is_empty());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    assert_eq!(
        std::fs::read(root.join("protected.txt")).unwrap(),
        b"unchanged"
    );
}
#[test]
fn namespace_integrity_conflicts_rejected_for_root_legacy_and_remote_index_sources() {
    for source in [Some("mods/a.jar"), Some("minecraft/mods/a.jar"), None] {
        for field in ["sha1", "fileSize"] {
            let mut standard = file("mods/a.jar", b"abc", "required");
            if source.is_none() {
                standard["downloads"] = serde_json::json!(["https://fixture.invalid/a.jar"]);
            }
            let mut extension = extension_file("mods/a.jar", b"abc");
            if field == "sha1" {
                extension["hashes"]["sha1"] = "0".repeat(40).into();
            } else {
                extension["fileSize"] = 999.into();
            }
            let json = with_extension(
                serde_json::json!([standard]),
                serde_json::json!([extension]),
            );
            let mut records = vec![("modrinth.index.json", json)];
            if let Some(source) = source {
                records.push((source, b"abc".to_vec()));
            }
            let input = archive(records);
            let error = prepare(input.path(), &Settings::default()).err().unwrap();
            assert!(
                error.contains("Conflicting pack"),
                "{source:?} {field}: {error}"
            );
        }
    }
}
#[tokio::test]
async fn namespace_integrity_merges_sha1_sha512_and_case_insensitive_hex_for_all_sources() {
    for source in [Some("mods/a.jar"), Some("minecraft/mods/a.jar"), None] {
        let mut standard = file("mods/a.jar", b"abc", "required");
        let sha1 = standard["hashes"]["sha1"]
            .as_str()
            .unwrap()
            .to_ascii_uppercase();
        standard["hashes"] = serde_json::json!({"sha1":sha1});
        if source.is_none() {
            standard["downloads"] = serde_json::json!(["https://fixture.invalid/a.jar"]);
        }
        let mut extension = extension_file("mods/a.jar", b"abc");
        let sha512 = extension["hashes"]["sha512"].clone();
        extension["hashes"] = serde_json::json!({"sha1":sha1.to_ascii_lowercase(),"sha512":sha512});
        let json = with_extension(
            serde_json::json!([standard]),
            serde_json::json!([extension]),
        );
        let mut records = vec![("modrinth.index.json", json)];
        if let Some(source) = source {
            records.push((source, b"abc".to_vec()));
        }
        let input = archive(records);
        let prepared = prepare(input.path(), &Settings::default()).unwrap();
        assert_eq!(prepared.plans[0].integrity.hashes.len(), 2);
        let dest = tempfile::tempdir().unwrap();
        let io = Arc::new(FakePack {
            bytes: b"abc".to_vec(),
            ..Default::default()
        });
        extract(prepared, dest.path(), io).await.unwrap();
        assert_eq!(
            std::fs::read(dest.path().join("mods/a.jar")).unwrap(),
            b"abc"
        );
        if let Some(source) = source {
            let mut standard = file("mods/a.jar", b"abc", "required");
            let sha1 = standard["hashes"]["sha1"].clone();
            standard["hashes"] = serde_json::json!({"sha1":sha1});
            let extension = serde_json::json!({"path":"mods/a.jar","hashes":{"sha512":"0".repeat(128)},"fileSize":3});
            let input = archive(vec![
                (
                    "modrinth.index.json",
                    with_extension(
                        serde_json::json!([standard]),
                        serde_json::json!([extension]),
                    ),
                ),
                (source, b"abc".to_vec()),
            ]);
            assert!(prepare(input.path(), &Settings::default())
                .err()
                .unwrap()
                .contains("checksum mismatch"));
        }
    }
}
#[tokio::test]
async fn disjoint_namespace_hashes_both_verify_and_bad_remote_bytes_never_publish() {
    for (standard_key, extension_key, bad_key) in
        [("sha1", "sha512", "sha512"), ("sha512", "sha1", "sha512")]
    {
        let mut standard = file("mods/a.jar", b"abc", "required");
        standard["downloads"] = serde_json::json!(["https://fixture.invalid/a.jar"]);
        let hash = standard["hashes"][standard_key].clone();
        let mut hashes = serde_json::Map::new();
        hashes.insert(standard_key.into(), hash);
        standard["hashes"] = hashes.into();
        let mut extension = extension_file("mods/a.jar", b"abc");
        let hash = extension["hashes"][extension_key].clone();
        let mut hashes = serde_json::Map::new();
        hashes.insert(extension_key.into(), hash);
        extension["hashes"] = hashes.into();
        if bad_key == standard_key {
            standard["hashes"][bad_key] = "0".repeat(128).into();
        } else {
            extension["hashes"][bad_key] = "0".repeat(128).into();
        }
        let input = archive(vec![(
            "modrinth.index.json",
            with_extension(
                serde_json::json!([standard]),
                serde_json::json!([extension]),
            ),
        )]);
        let prepared = prepare(input.path(), &Settings::default()).unwrap();
        assert_eq!(prepared.plans[0].integrity.hashes.len(), 2);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("servers");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("protected.txt"), b"unchanged").unwrap();
        let settings = Settings {
            servers_dir: root.to_string_lossy().into(),
            ..Default::default()
        };
        let core = Arc::new(crate::app_core::CoreState::new(settings.clone()));
        let core_io = Arc::new(FakeCore::default());
        let io = Arc::new(FakePack {
            bytes: b"abc".to_vec(),
            ..Default::default()
        });
        let request = importer::ImportRequest {
            path: input.path().to_string_lossy().into(),
            name: None,
            java: 21,
            min_ram: 512,
            max_ram: 1024,
            accept_eula: true,
        };
        let error = provision::import(
            core.clone(),
            request,
            provision::Dependencies {
                core: core_io.clone(),
                pack: io.clone(),
            },
            context(),
        )
        .await
        .unwrap_err();
        assert!(error.contains("checksum mismatch"), "{error}");
        assert_eq!(core_io.calls.load(Ordering::Acquire), 0);
        assert_eq!(io.calls.load(Ordering::Acquire), 1);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(
            std::fs::read(root.join("protected.txt")).unwrap(),
            b"unchanged"
        );
        assert!(manager::list_servers(&settings).is_empty());
        assert!(!core.process.has_operations());
    }
}
#[tokio::test]
async fn namespace_required_cannot_be_weakened_by_optional_and_override_priority_is_preserved() {
    let standard = file("mods/a.jar", b"abc", "optional");
    let extension = extension_file("mods/a.jar", b"abc");
    let input = archive(vec![(
        "modrinth.index.json",
        with_extension(
            serde_json::json!([standard]),
            serde_json::json!([extension]),
        ),
    )]);
    let prepared = prepare(input.path(), &Settings::default()).unwrap();
    assert!(!prepared.plans[0].optional);
    let dest = tempfile::tempdir().unwrap();
    assert!(
        extract(prepared, dest.path(), Arc::new(FakePack::default()))
            .await
            .unwrap_err()
            .contains("Required pack file")
    );
    for files in [
        serde_json::json!([]),
        serde_json::json!([file(
            "config/test.txt",
            b"superseded index bytes",
            "required"
        )]),
    ] {
        let extension = extension_file("config/test.txt", b"server");
        let input = archive(vec![
            (
                "modrinth.index.json",
                with_extension(files, serde_json::json!([extension])),
            ),
            ("overrides/config/test.txt", b"generic".to_vec()),
            ("server-overrides/config/test.txt", b"server".to_vec()),
        ]);
        let prepared = prepare(input.path(), &Settings::default()).unwrap();
        assert_eq!(prepared.inspection.files, 1);
        let dest = tempfile::tempdir().unwrap();
        extract(prepared, dest.path(), Arc::new(FakePack::default()))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(dest.path().join("config/test.txt")).unwrap(),
            b"server"
        );
    }
    let mut standard = file("mods/a.jar", b"abc", "optional");
    let sha1 = standard["hashes"]["sha1"].clone();
    standard["hashes"] = serde_json::json!({"sha1":sha1});
    let extension = serde_json::json!({"path":"mods/a.jar","hashes":{"sha512":"0".repeat(128)},"fileSize":3,"env":{"server":"optional"}});
    let input = archive(vec![
        (
            "modrinth.index.json",
            with_extension(
                serde_json::json!([standard]),
                serde_json::json!([extension]),
            ),
        ),
        ("minecraft/mods/a.jar", b"abc".to_vec()),
    ]);
    let prepared = prepare(input.path(), &Settings::default()).unwrap();
    assert!(prepared.plans[0].optional);
    assert!(!prepared.inspection.warnings.is_empty());
    let dest = tempfile::tempdir().unwrap();
    let warnings = extract(prepared, dest.path(), Arc::new(FakePack::default()))
        .await
        .unwrap();
    assert!(!warnings.is_empty());
    assert!(!dest.path().join("mods/a.jar").exists());
    for aliases in [
        ["mods/a.jar", "minecraft/mods/a.jar"],
        ["mods/a.jar", "mods/A.jar"],
    ] {
        let artifacts = aliases
            .into_iter()
            .map(|path| extension_file(path, b"abc"))
            .collect::<Vec<_>>();
        let input = archive(vec![
            (
                "modrinth.index.json",
                with_extension(
                    serde_json::json!([file("mods/a.jar", b"abc", "required")]),
                    serde_json::json!(artifacts),
                ),
            ),
            ("mods/a.jar", b"abc".to_vec()),
        ]);
        assert!(prepare(input.path(), &Settings::default())
            .err()
            .unwrap()
            .contains("Duplicate mcsm artifact"));
    }
    let input = archive(vec![
        (
            "modrinth.index.json",
            with_extension(
                serde_json::json!([file("mods/a.jar", b"abc", "required")]),
                serde_json::json!([extension_file("mods/A.jar", b"abc")]),
            ),
        ),
        ("mods/a.jar", b"abc".to_vec()),
    ]);
    assert!(prepare(input.path(), &Settings::default())
        .err()
        .unwrap()
        .contains("Case-colliding mcsm artifact target"));
    let input = archive(vec![(
        "modrinth.index.json",
        with_extension(
            serde_json::json!([]),
            serde_json::json!([extension_file("mods/missing.jar", b"abc")]),
        ),
    )]);
    assert!(prepare(input.path(), &Settings::default())
        .err()
        .unwrap()
        .contains("Missing mcsm artifact target"));
}
#[test]
fn snapshot_and_crc_streaming_observe_the_supplied_cancellation_token() {
    struct CancelRead<'a> {
        cancel: &'a AtomicBool,
        reads: usize,
    }
    impl Read for CancelRead<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.reads += 1;
            buffer[..3].copy_from_slice(b"abc");
            self.cancel.store(true, Ordering::Release);
            Ok(3)
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(true);
    assert_eq!(
        prepare_cancellable(
            &temp.path().join("absent.zip"),
            &Settings::default(),
            &cancel
        )
        .err()
        .unwrap(),
        "Job cancelled"
    );
    cancel.store(false, Ordering::Release);
    let mut reader = CancelRead {
        cancel: &cancel,
        reads: 0,
    };
    let mut copied = Vec::new();
    assert_eq!(
        copy_bounded(&mut reader, &mut copied, &cancel, MAX_ARCHIVE).unwrap_err(),
        "Job cancelled"
    );
    assert_eq!(reader.reads, 1);
    assert!(copied.is_empty());
    cancel.store(false, Ordering::Release);
    let mut reader = CancelRead {
        cancel: &cancel,
        reads: 0,
    };
    assert_eq!(
        stream(&mut reader, &mut std::io::sink(), &cancel).unwrap_err(),
        "Job cancelled"
    );
    assert_eq!(reader.reads, 1);
}
