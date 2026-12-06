use super::*;
use crate::services::events::StderrSink;
use std::{io::Write, sync::atomic::AtomicUsize, time::Duration};
pub(crate) fn jar() -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file(
            "META-INF/MANIFEST.MF",
            zip::write::SimpleFileOptions::default()
                .last_modified_time(zip::DateTime::default())
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    writer.write_all(b"Manifest-Version: 1.0\n").unwrap();
    writer.finish().unwrap().into_inner()
}
pub(crate) struct Gate {
    pub entered: tokio::sync::Semaphore,
    pub release: tokio::sync::Semaphore,
}
impl Gate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: tokio::sync::Semaphore::new(0),
            release: tokio::sync::Semaphore::new(0),
        })
    }
}
pub(crate) struct FakeCore {
    pub calls: AtomicUsize,
    pub fail: AtomicBool,
    pub gate: Mutex<Option<Arc<Gate>>>,
    pub runtime_mode: AtomicUsize,
    pub selected: Mutex<Vec<(String, String, Option<String>)>>,
}
use std::sync::Mutex;
impl Default for FakeCore {
    fn default() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
            gate: Mutex::new(None),
            runtime_mode: AtomicUsize::new(0),
            selected: Mutex::new(Vec::new()),
        }
    }
}
impl CoreIo for FakeCore {
    fn resolve(&self, request: CreateServerRequest) -> Job<Result<Artifact, String>> {
        self.selected.lock().unwrap().push((
            request.core,
            request.mc_version,
            request.loader_version,
        ));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(Artifact {
                url: "https://fixture.invalid/trusted.jar".into(),
                filename: "server.jar".into(),
                installer: false,
            })
        })
    }
    fn download(&self, _: Artifact, d: PathBuf, c: Context) -> Job<Result<(), String>> {
        let fail = self.fail.load(Ordering::Acquire);
        let corrupt = self.runtime_mode.load(Ordering::Acquire) == 5;
        Box::pin(async move {
            c.sink.progress(&format!("job:{}:core", c.id), 3, 6, 50.);
            let mut bytes = jar();
            if corrupt {
                let at = bytes
                    .windows(16)
                    .position(|w| w == b"Manifest-Version")
                    .unwrap();
                bytes[at] = b'X';
            }
            std::fs::write(d, bytes).unwrap();
            if fail {
                Err("Injected core transfer failure".into())
            } else {
                Ok(())
            }
        })
    }
    fn install(
        &self,
        _: CreateServerRequest,
        _: Settings,
        dir: PathBuf,
        a: Artifact,
        _: Context,
    ) -> Job<Result<String, String>> {
        let gate = self.gate.lock().unwrap().clone();
        let mode = self.runtime_mode.load(Ordering::Acquire);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.entered.add_permits(1);
                gate.release.acquire().await.unwrap().forget();
            }
            match mode {
                1 => Ok("missing-runtime.jar".into()),
                2 => Err("Injected installer failure".into()),
                3 | 4 => {
                    std::fs::create_dir_all(dir.join("libraries/fixture")).unwrap();
                    std::fs::write(dir.join("libraries/fixture.jar"), jar()).unwrap();
                    let args = if mode == 4 {
                        format!("-cp {}/libraries/fixture.jar Main", dir.display())
                    } else {
                        "-cp libraries/fixture.jar Main".into()
                    };
                    std::fs::write(dir.join("libraries/fixture/unix_args.txt"), args).unwrap();
                    Ok("libraries/fixture/unix_args.txt".into())
                }
                _ => Ok(a.filename),
            }
        })
    }
}
pub(crate) fn request(core: &str) -> CreateServerRequest {
    CreateServerRequest {
        name: "Тест 🧱".into(),
        java: 21,
        java_path: None,
        core: core.into(),
        mc_version: if core == "velocity" {
            "3.4.0"
        } else {
            "1.21.1"
        }
        .into(),
        loader_version: crate::services::catalog::needs_loader(core)
            .then(|| "0.16.10-beta.2".into()),
        min_ram: 512,
        max_ram: 1024,
        accept_eula: true,
        jvm_preset: None,
        jvm_args: None,
    }
}
pub(crate) fn context() -> Context {
    Context {
        id: uuid::Uuid::new_v4().to_string(),
        cancel: Arc::new(AtomicBool::new(false)),
        sink: Arc::new(StderrSink),
        expected_epoch: None,
    }
}
fn setup() -> (
    tempfile::TempDir,
    Arc<CoreState>,
    Arc<FakeCore>,
    Dependencies,
) {
    let temp = tempfile::tempdir().unwrap();
    let settings = Settings {
        servers_dir: temp.path().join("servers").to_string_lossy().into(),
        ..Default::default()
    };
    let core = Arc::new(CoreState::new(settings));
    let io = Arc::new(FakeCore::default());
    let deps = Dependencies {
        core: io.clone(),
        pack: Arc::new(pack::NativePackIo),
    };
    (temp, core, io, deps)
}
async fn settled(core: &CoreState) {
    for _ in 0..200 {
        if !core.process.has_operations() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("worker did not release admission");
}
#[test]
fn validation_all_cores_unicode_tokens_java25_and_bounds() {
    for core in CORES {
        assert!(validate_create(&request(core)).is_ok());
    }
    let mut r = request("paper");
    r.java = 25;
    assert!(validate_create(&r).is_ok());
    r.accept_eula = false;
    assert!(validate_create(&r).is_err());
    r.accept_eula = true;
    r.mc_version = "1.21;touch pwned".into();
    assert!(validate_create(&r).is_err());
    assert!(token("1.20.1-47.2.0-beta.1"));
    assert!(token("24w05a"));
    assert!(token("1.21-pre3"));
    assert!(!token("../x"));
    for n in ["", "\n", &"a".repeat(129)] {
        assert!(name(n).is_err());
    }
    assert!(resources(21, 512, 256, true).is_err());
    assert!(resources(0, 512, 1024, true).is_err());
    assert!(resources(25, 512, 1024, true).is_ok());
}
#[tokio::test]
async fn every_core_real_staging_publication_defaults_and_unicode_properties() {
    let (_temp, core, io, deps) = setup();
    for kind in CORES {
        let meta = create(core.clone(), request(kind), deps.clone(), context())
            .await
            .unwrap();
        let settings = core.settings.lock().await.clone();
        let root = settings.server_folder(&meta.id);
        let expected = request(kind);
        assert_eq!(
            io.selected.lock().unwrap().last().unwrap(),
            &(
                kind.into(),
                expected.mc_version.clone(),
                expected.loader_version.clone()
            )
        );
        assert_eq!(meta.core, kind);
        assert_eq!(meta.mc_version, expected.mc_version);
        assert_eq!(meta.loader_version, expected.loader_version);
        assert!(root.join("server.jar").is_file());
        assert!(!meta.auto_start_on_boot);
        assert!(!meta.auto_restart_on_crash);
        assert_eq!(meta.jvm_preset, "auto");
        assert_eq!(meta.is_proxy, kind == "velocity");
        assert_eq!(
            std::fs::read_to_string(root.join("eula.txt")).unwrap(),
            "eula=true\n"
        );
        if kind != "velocity" {
            let bytes = std::fs::read(root.join("server.properties")).unwrap();
            assert!(bytes.is_ascii());
            assert!(String::from_utf8(bytes).unwrap().contains("\\u"));
        }
    }
    assert!(!core.process.has_operations());
}
#[tokio::test]
async fn eula_rejection_before_io_and_failed_download_cleans_owned_staging() {
    let (temp, core, io, deps) = setup();
    let mut r = request("paper");
    r.accept_eula = false;
    assert!(create(core.clone(), r, deps.clone(), context())
        .await
        .is_err());
    assert_eq!(io.calls.load(Ordering::Acquire), 0);
    assert!(!temp.path().join("servers").exists());
    io.fail.store(true, Ordering::Release);
    assert!(create(core.clone(), request("paper"), deps, context())
        .await
        .is_err());
    assert_eq!(
        std::fs::read_dir(temp.path().join("servers"))
            .unwrap()
            .count(),
        0
    );
    assert!(!core.process.has_operations());
}
#[tokio::test]
async fn concurrent_collision_never_clobbers_foreign_empty_or_populated_directories() {
    let (temp, core, _, deps) = setup();
    let root = temp.path().join("servers");
    std::fs::create_dir_all(root.join("test")).unwrap();
    std::fs::write(root.join("test/foreign"), "unchanged").unwrap();
    let mut r = request("paper");
    r.name = "test".into();
    let (a, b) = tokio::join!(
        create(core.clone(), r.clone(), deps.clone(), context()),
        create(core.clone(), r, deps, context())
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.id, b.id);
    assert_ne!(a.id, "test");
    assert_ne!(b.id, "test");
    assert_eq!(
        std::fs::read_to_string(root.join("test/foreign")).unwrap(),
        "unchanged"
    );
    assert!(!root.join("test/server.json").exists());
}
#[tokio::test]
async fn cancelled_installer_and_aborted_caller_keep_admission_until_worker_finishes() {
    let (temp, core, io, deps) = setup();
    let gate = Gate::new();
    *io.gate.lock().unwrap() = Some(gate.clone());
    let c = context();
    let cancel = c.cancel.clone();
    let task = tokio::spawn(create(core.clone(), request("forge"), deps, c));
    gate.entered.acquire().await.unwrap().forget();
    assert!(core.process.has_operations());
    cancel.store(true, Ordering::Release);
    task.abort();
    assert!(core.process.has_operations());
    gate.release.add_permits(1);
    settled(&core).await;
    assert_eq!(
        std::fs::read_dir(temp.path().join("servers"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn desktop_shutdown_cancels_owned_installer_but_waits_before_cleanup_and_release() {
    let (temp, core, io, deps) = setup();
    let gate = Gate::new();
    *io.gate.lock().unwrap() = Some(gate.clone());
    let context = context();
    let cancel = context.cancel.clone();
    let create = tokio::spawn(create(core.clone(), request("forge"), deps, context));
    gate.entered.acquire().await.unwrap().forget();
    let shutdown = tokio::spawn(crate::app_core::shutdown_all(
        core.clone(),
        Arc::new(crate::services::events::StderrSink),
    ));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(cancel.load(Ordering::Acquire));
    assert!(core.process.has_operations());
    assert!(!core.jobs.is_empty());
    assert!(!shutdown.is_finished());
    assert!(std::fs::read_dir(temp.path().join("servers"))
        .unwrap()
        .any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".new-job-")));
    gate.release.add_permits(1);
    assert!(create.await.unwrap().is_err());
    tokio::time::timeout(Duration::from_secs(3), shutdown)
        .await
        .unwrap()
        .unwrap();
    assert!(!core.process.has_operations());
    assert!(core.jobs.is_empty());
    assert_eq!(
        std::fs::read_dir(temp.path().join("servers"))
            .unwrap()
            .count(),
        0
    );
}
#[tokio::test]
async fn epoch_aba_rejected_before_publish_and_settings_root_save_blocked() {
    let (temp, core, io, deps) = setup();
    let gate = Gate::new();
    *io.gate.lock().unwrap() = Some(gate.clone());
    let task = tokio::spawn(create(core.clone(), request("paper"), deps, context()));
    gate.entered.acquire().await.unwrap().forget();
    let mut draft = core.settings.lock().await.clone();
    draft.servers_dir = temp.path().join("other").to_string_lossy().into();
    let result = crate::app_core::save_settings(
        &core,
        temp.path().join("settings.json"),
        Arc::new(crate::services::autostart::DesktopAutostart {
            config_root: temp.path().join("xdg"),
            executable: temp.path().join("app"),
        }),
        draft,
        None,
        false,
    )
    .await;
    assert!(result.is_err());
    core.directory_epoch.fetch_add(2, Ordering::AcqRel);
    gate.release.add_permits(1);
    assert!(task.await.unwrap().is_err());
    assert!(manager::list_servers(&core.settings.lock().await.clone()).is_empty());
}

#[tokio::test]
async fn missing_runtime_installer_failure_and_absolute_args_never_publish() {
    let (temp, core, io, deps) = setup();
    for mode in [1, 2, 4, 5] {
        io.runtime_mode.store(mode, Ordering::Release);
        assert!(
            create(core.clone(), request("forge"), deps.clone(), context())
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read_dir(temp.path().join("servers"))
                .unwrap()
                .count(),
            0
        );
        assert!(!core.process.has_operations());
    }
    io.runtime_mode.store(3, Ordering::Release);
    let meta = create(core.clone(), request("forge"), deps, context())
        .await
        .unwrap();
    let root = core.settings.lock().await.server_folder(&meta.id);
    assert!(meta.jar.ends_with("unix_args.txt"));
    assert_eq!(
        std::fs::read_to_string(root.join(&meta.jar)).unwrap(),
        "-cp libraries/fixture.jar Main"
    );
    assert!(root.join("libraries/fixture.jar").is_file());
}

struct CancelStage {
    target: &'static str,
    cancel: Arc<AtomicBool>,
}
impl crate::services::events::EventSink for CancelStage {
    fn status(&self, _: &str, _: &str, _: Option<i32>) {}
    fn console_line(&self, _: &str, _: String) {}
    fn players(&self, _: &str, _: Vec<String>, _: i32) {}
    fn exit(&self, _: &str, _: Option<i32>) {}
    fn metrics(&self, _: crate::services::server::metrics::ServerMetrics) {}
    fn stage(&self, _: &str, stage: &str) {
        if stage == self.target {
            self.cancel.store(true, Ordering::Release);
        }
    }
    fn import_stage(&self, id: &str, stage: &str) {
        self.stage(id, stage);
    }
    fn progress(&self, _: &str, _: u64, _: u64, _: f64) {}
}
#[tokio::test]
async fn cancellation_before_io_before_commit_and_after_commit_has_truthful_result() {
    let (temp, core, io, deps) = setup();
    let before = context();
    before.cancel.store(true, Ordering::Release);
    assert!(create(core.clone(), request("paper"), deps.clone(), before)
        .await
        .is_err());
    assert_eq!(io.calls.load(Ordering::Acquire), 0);
    for stage in ["publishing", "done"] {
        let mut c = context();
        c.sink = Arc::new(CancelStage {
            target: stage,
            cancel: c.cancel.clone(),
        });
        let result = create(core.clone(), request("paper"), deps.clone(), c).await;
        if stage == "publishing" {
            assert!(result.is_err());
            assert_eq!(
                std::fs::read_dir(temp.path().join("servers"))
                    .unwrap()
                    .count(),
                0
            );
        } else {
            let meta = result.unwrap();
            assert!(temp
                .path()
                .join("servers")
                .join(meta.id)
                .join("server.json")
                .is_file());
        }
    }
}

#[tokio::test]
async fn export_directory_id_is_reserved_and_hidden_staging_never_lists() {
    let (temp, core, _, deps) = setup();
    let mut r = request("paper");
    r.name = "exports".into();
    let meta = create(core.clone(), r, deps, context()).await.unwrap();
    assert_ne!(meta.id, "exports");
    let settings = core.settings.lock().await.clone();
    let hidden = temp.path().join("servers/.new-job-fixture");
    std::fs::create_dir(&hidden).unwrap();
    manager::save_meta(&hidden, &meta).unwrap();
    assert_eq!(manager::list_servers(&settings).len(), 1);
}
