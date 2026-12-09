//! Validated, narrow runtime patches and service-level operation admission.
//! Lock order: configuration -> reservations -> running. No UI locks here.
use super::{
    manager::{self, ScheduleRule, ServerMeta},
    process::ProcessManager,
    worlds::{directory_id, link_like, DirectoryId},
};
use crate::services::{catalog::Job, events::SharedSink, settings::Settings};
use std::{fs, path::PathBuf, sync::Arc};

#[cfg(target_os = "linux")]
mod delete_linux;

#[derive(Clone, Debug)]
pub struct RuntimeDraft {
    pub min_ram: String,
    pub max_ram: String,
    pub preset: String,
    pub args: String,
    pub auto_start: bool,
    pub watchdog: bool,
    pub schedule: Vec<ScheduleRule>,
    pub java_path: Option<String>,
}
pub fn validate(d: &RuntimeDraft) -> Result<(), String> {
    let min = d
        .min_ram
        .trim()
        .parse::<i64>()
        .map_err(|_| "RAM must be an integer number of MB")?;
    let max = d
        .max_ram
        .trim()
        .parse::<i64>()
        .map_err(|_| "RAM must be an integer number of MB")?;
    if !(128..=1_048_576).contains(&min) || !(256..=1_048_576).contains(&max) || max < min {
        return Err("RAM requires min ≥128, max ≥256 and max ≥min (up to 1048576 MB)".into());
    }
    if !matches!(d.preset.as_str(), "auto" | "aikar" | "vanilla" | "custom") {
        return Err("Unknown JVM preset".into());
    }
    if d.args.contains(['\0', '\r', '\n'])
        || d.java_path
            .as_ref()
            .is_some_and(|p| p.contains(['\0', '\r', '\n']))
    {
        return Err("Arguments and Java path must be single-line text".into());
    }
    for rule in &d.schedule {
        if !matches!(
            rule.day.as_str(),
            "every" | "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun"
        ) || rule.hour > 23
            || rule.minute > 59
            || !matches!(rule.action.as_str(), "start" | "stop")
        {
            return Err("Schedule requires a day, hour 0–23, minute 0–59 and start/stop".into());
        }
    }
    Ok(())
}
pub fn patch(meta: &mut ServerMeta, d: &RuntimeDraft) -> Result<(), String> {
    validate(d)?;
    meta.min_ram = d.min_ram.trim().parse().map_err(|_| "Invalid RAM")?;
    meta.max_ram = d.max_ram.trim().parse().map_err(|_| "Invalid RAM")?;
    meta.jvm_preset = d.preset.clone();
    meta.jvm_args = d.args.clone();
    meta.auto_start_on_boot = d.auto_start;
    meta.auto_restart_on_crash = d.watchdog;
    meta.schedule = d.schedule.clone();
    meta.java_path = d
        .java_path
        .as_ref()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    Ok(())
}
pub fn valid_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id == "." || id == ".." || id.contains(['/', '\\', '\0']) {
        return Err("Invalid server ID".into());
    }
    Ok(())
}
pub fn check_directory(
    pm_dir: &Option<std::path::PathBuf>,
    settings: &Settings,
) -> Result<(), String> {
    if pm_dir
        .as_ref()
        .is_some_and(|dir| *dir != settings.servers_dir())
    {
        return Err("Settings changed; reopen Launch".into());
    }
    Ok(())
}
/// Reservation survives cancellation/panic and is released without async work.
pub struct Reservation {
    pm: ProcessManager,
    id: String,
    directory: ExactDirectory,
    #[cfg(target_os = "linux")]
    stopped: bool,
}
impl Reservation {
    /// A process-local capability, never reconstructed from CLI/wire data.
    pub(crate) fn authorizes_control(&self, pm: &ProcessManager, id: &str) -> bool {
        self.id == id && Arc::ptr_eq(&self.pm.operations, &pm.operations)
    }
    pub(crate) fn directory(&self) -> &ExactDirectory {
        &self.directory
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn authorizes_replacement(&self, id: &str) -> bool {
        self.stopped && self.id == id
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn retire_replaced_console(&self) {
        self.pm.forget_console(&self.id);
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct ExactDirectory {
    path: PathBuf,
    base: DirectoryId,
    leaf: DirectoryId,
}
impl ExactDirectory {
    #[cfg(target_os = "linux")]
    pub(crate) fn handle(&self) -> &std::fs::File {
        self.leaf.handle()
    }
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn parent_handle(&self) -> &std::fs::File {
        self.base.handle()
    }
    pub(crate) fn is_leaf(&self, root: &std::path::Path, leaf: &DirectoryId) -> bool {
        self.path == root && self.leaf == *leaf
    }

    pub(crate) fn open(settings: &Settings, id: &str) -> Result<Self, String> {
        valid_id(id)?;
        let invalid = || "Invalid server directory".to_owned();
        let base = settings
            .servers_dir()
            .canonicalize()
            .map_err(|_| invalid())?;
        let base_meta = fs::symlink_metadata(&base).map_err(|_| invalid())?;
        let base_id = directory_id(&base, &base_meta)?;
        let path = base.join(id);
        let leaf_meta = fs::symlink_metadata(&path).map_err(|_| invalid())?;
        if !leaf_meta.is_dir()
            || link_like(&leaf_meta)
            || settings.server_folder(id).canonicalize().ok().as_ref() != Some(&path)
        {
            return Err(invalid());
        }
        let leaf = directory_id(&path, &leaf_meta)?;
        // Case/short-path aliases on Windows and sibling links on Unix must
        // not turn the operation key for one ID into a lease for another.
        let fresh_base = fs::symlink_metadata(&base).map_err(|_| invalid())?;
        if directory_id(&base, &fresh_base)? != base_id {
            return Err(invalid());
        }
        Ok(Self {
            path,
            base: base_id,
            leaf,
        })
    }

    fn reopen(&self, settings: &Settings, id: &str) -> Result<Self, String> {
        Self::open(settings, id)
            .ok()
            .filter(|fresh| fresh == self)
            .ok_or_else(|| "Server directory changed; retry".into())
    }

    pub(crate) fn recheck(&self, settings: &Settings, id: &str) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        return delete_linux::recheck(self, settings, id, &super::backups::mount_id).map(|_| ());
        #[cfg(not(target_os = "linux"))]
        return self.reopen(settings, id).map(|_| ());
    }

    pub(crate) fn delete_meta(&self) -> Result<Option<ServerMeta>, String> {
        #[cfg(target_os = "linux")]
        return delete_linux::read_meta(self).map_err(|e| e.to_string());
        #[cfg(not(target_os = "linux"))]
        {
            let is_regular = fs::symlink_metadata(manager::meta_path(&self.path))
                .is_ok_and(|m| m.is_file() && !link_like(&m));
            Ok(is_regular.then(|| manager::load_meta(&self.path)).flatten())
        }
    }

    pub(crate) fn remove(&self, settings: &Settings, id: &str) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        return delete_linux::remove_with(self, settings, id, &super::backups::mount_id);
        #[cfg(not(target_os = "linux"))]
        {
            self.recheck(settings, id)?;
            fs::remove_dir_all(&self.path).map_err(|e| e.to_string())
        }
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.pm
            .operations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}
pub async fn reserve(
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    stopped: bool,
) -> Result<Reservation, String> {
    valid_id(id)?;
    let config = pm.configuration.lock().await;
    pm.check_admission()?;
    check_directory(&config, settings)?;
    if pm.busy(id) {
        return Err("Server configuration is being changed; retry when finished".into());
    }
    if stopped && pm.running.lock().await.contains_key(id) {
        return Err("Stop the server before this operation".into());
    }
    let directory = ExactDirectory::open(settings, id)?;
    pm.operations
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id.into());
    Ok(Reservation {
        pm: pm.clone(),
        id: id.into(),
        directory,
        #[cfg(target_os = "linux")]
        stopped,
    })
}
pub async fn save(
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    d: &RuntimeDraft,
) -> Result<ServerMeta, String> {
    validate(d)?;
    let operation = reserve(pm, settings, id, false).await?;
    let settings = settings.clone();
    let id = id.to_string();
    let d = d.clone();
    tokio::task::spawn_blocking(move || {
        // A cancelled async caller must not release admission before this
        // non-cancellable atomic filesystem transaction actually completes.
        let _operation = operation;
        let mut meta = manager::find_server(&settings, &id)?;
        if meta.id != id {
            return Err("Server metadata ID does not match requested server".into());
        }
        patch(&mut meta, &d)?;
        manager::save_meta(&settings.server_folder(&id), &meta)?;
        Ok(meta)
    })
    .await
    .map_err(|e| e.to_string())?
}
pub trait VersionBackend: Send + Sync {
    fn change(
        &self,
        sink: SharedSink,
        settings: Settings,
        meta: ServerMeta,
        mc: String,
        loader: Option<String>,
    ) -> Job<Result<ServerMeta, String>>;
    fn change_cancellable(
        &self,
        sink: SharedSink,
        settings: Settings,
        meta: ServerMeta,
        mc: String,
        loader: Option<String>,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Job<Result<ServerMeta, String>> {
        self.change(sink, settings, meta, mc, loader)
    }
}
pub struct NativeVersionBackend;
impl VersionBackend for NativeVersionBackend {
    fn change_cancellable(
        &self,
        sink: SharedSink,
        settings: Settings,
        meta: ServerMeta,
        mc: String,
        loader: Option<String>,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Job<Result<ServerMeta, String>> {
        Box::pin(async move {
            manager::change_version_cancellable(
                sink.as_ref(),
                &settings,
                &meta,
                &mc,
                &loader,
                &cancel,
            )
            .await
        })
    }
    fn change(
        &self,
        sink: SharedSink,
        settings: Settings,
        meta: ServerMeta,
        mc: String,
        loader: Option<String>,
    ) -> Job<Result<ServerMeta, String>> {
        Box::pin(async move {
            manager::change_version(sink.as_ref(), &settings, &meta, &mc, &loader).await
        })
    }
}
pub async fn apply(
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    mc: String,
    loader: Option<String>,
    sink: SharedSink,
    backend: Arc<dyn VersionBackend>,
) -> Result<ServerMeta, String> {
    let _operation = reserve(pm, settings, id, true).await?;
    let meta = manager::find_server(settings, id)?;
    if meta.id != id {
        return Err("Server metadata ID does not match requested server".into());
    }
    manager::validate_version(&meta, &mc, &loader)?;
    backend
        .change_cancellable(
            sink,
            settings.clone(),
            meta,
            mc,
            loader,
            pm.quitting.clone(),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_core::{self, CoreState},
        services::{autostart::DesktopAutostart, events::StderrSink},
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn fixture() -> (tempfile::TempDir, Settings, ServerMeta) {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let dir = settings.server_folder("alpha");
        std::fs::create_dir(&dir).unwrap();
        let value = serde_json::json!({"id":"alpha","name":"Alpha","java":21,"core":"fabric","mc_version":"1.20.4","loader_version":"0.15.0","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false,"warnings":["preserve"],"auto_backup_days":7,"auto_backup_keep":30,"future_field":{"keep":true}});
        std::fs::write(dir.join("server.json"), serde_json::to_vec(&value).unwrap()).unwrap();
        std::fs::write(dir.join("server.jar"), "old").unwrap();
        let meta = manager::find_server(&settings, "alpha").unwrap();
        (root, settings, meta)
    }
    fn draft() -> RuntimeDraft {
        RuntimeDraft {
            min_ram: "512".into(),
            max_ram: "2048".into(),
            preset: "custom".into(),
            args: "-Dfixture=true".into(),
            auto_start: false,
            watchdog: false,
            schedule: vec![ScheduleRule {
                day: "every".into(),
                hour: 4,
                minute: 0,
                action: "stop".into(),
            }],
            java_path: None,
        }
    }
    #[test]
    fn validation_rejects_garbage_overflow_and_invalid_schedule() {
        let d = draft();
        assert!(validate(&d).is_ok());
        for (min, max) in [
            ("garbage", "2048"),
            ("127", "2048"),
            ("512", "255"),
            ("512", "256"),
            ("9223372036854775808", "2048"),
            ("128", "1048577"),
        ] {
            let mut invalid = d.clone();
            invalid.min_ram = min.into();
            invalid.max_ram = max.into();
            assert!(validate(&invalid).is_err(), "{min}/{max}");
        }
        for field in ["day", "hour", "minute", "action"] {
            let mut invalid = d.clone();
            match field {
                "day" => invalid.schedule[0].day = "tomorrow".into(),
                "hour" => invalid.schedule[0].hour = 24,
                "minute" => invalid.schedule[0].minute = 60,
                _ => invalid.schedule[0].action = "restart".into(),
            };
            assert!(validate(&invalid).is_err());
        }
    }
    #[tokio::test]
    async fn fresh_patch_atomic_save_preserves_version_java_major_and_extensions() {
        let (_root, settings, mut meta) = fixture();
        let pm = ProcessManager::default();
        meta.mc_version = "1.21.1".into();
        meta.loader_version = Some("0.16.0".into());
        meta.java = 22;
        manager::save_meta(&settings.server_folder("alpha"), &meta).unwrap();
        let mut d = draft();
        d.java_path = Some("  /fixture/java  ".into());
        let saved = save(&pm, &settings, "alpha", &d).await.unwrap();
        assert_eq!(saved.mc_version, "1.21.1");
        assert_eq!(saved.java, 22);
        assert_eq!(saved.java_path.as_deref(), Some("/fixture/java"));
        assert_eq!(saved.auto_backup_days, 7);
        assert_eq!(saved.warnings, ["preserve"]);
        let value: serde_json::Value = serde_json::from_slice(
            &std::fs::read(settings.server_folder("alpha").join("server.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(value["future_field"]["keep"], true);
        d.java_path = Some("".into());
        assert!(save(&pm, &settings, "alpha", &d)
            .await
            .unwrap()
            .java_path
            .is_none());
        let before = std::fs::read(settings.server_folder("alpha").join("server.json")).unwrap();
        d.min_ram = "bad".into();
        assert!(save(&pm, &settings, "alpha", &d).await.is_err());
        assert_eq!(
            before,
            std::fs::read(settings.server_folder("alpha").join("server.json")).unwrap()
        );
    }
    struct Blocked {
        entered: AtomicBool,
        calls: AtomicUsize,
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn mismatched_fresh_metadata_cannot_bypass_reserved_or_running_target() {
        use std::os::unix::fs::PermissionsExt;
        struct Counter(AtomicUsize);
        impl VersionBackend for Counter {
            fn change(
                &self,
                _: SharedSink,
                _: Settings,
                _: ServerMeta,
                _: String,
                _: Option<String>,
            ) -> Job<Result<ServerMeta, String>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Err("backend must not be called".into()) })
            }
        }
        let (_root, settings, alpha) = fixture();
        let beta_dir = settings.server_folder("beta");
        std::fs::create_dir(&beta_dir).unwrap();
        let java = beta_dir.join("fake java");
        let marker = beta_dir.join("spawned");
        std::fs::write(&java, format!("#!/bin/sh\nif [ \"$1\" = -version ]; then echo 'openjdk version \"21.0.4\"' >&2; exit 0; fi\nprintf spawned > '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut beta = alpha.clone();
        beta.id = "beta".into();
        beta.java_path = Some(java.to_string_lossy().into());
        manager::save_meta(&beta_dir, &beta).unwrap();
        std::fs::write(beta_dir.join("server.jar"), "beta runtime").unwrap();
        std::fs::write(beta_dir.join("world-marker"), "beta world").unwrap();
        // Moved/hand-edited Alpha folder contains Beta's identity.
        manager::save_meta(&settings.server_folder("alpha"), &beta).unwrap();
        let before = std::fs::read(beta_dir.join("server.json")).unwrap();
        let core = CoreState::new(settings.clone());
        let backend = Arc::new(Counter(AtomicUsize::new(0)));
        for running in [false, true] {
            let reservation = if running {
                let mut child = tokio::process::Command::new("sh")
                    .args(["-c", "read x"])
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                let stdin = child.stdin.take();
                core.process.running.lock().await.insert(
                    "beta".into(),
                    super::super::process::RunningServer {
                        pid: child.id().unwrap(),
                        child: Arc::new(tokio::sync::Mutex::new(child)),
                        stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
                        stop_requested: Arc::new(AtomicBool::new(false)),
                        console: Arc::new(std::sync::Mutex::new(
                            crate::services::utils::RingBuffer::new(2),
                        )),
                        started_at: std::time::Instant::now(),
                    },
                );
                None
            } else {
                Some(
                    reserve(&core.process, &settings, "beta", true)
                        .await
                        .unwrap(),
                )
            };
            assert!(apply(
                &core.process,
                &settings,
                "alpha",
                "1.21.1".into(),
                Some("0.16.0".into()),
                Arc::new(StderrSink),
                backend.clone()
            )
            .await
            .unwrap_err()
            .contains("metadata ID"));
            assert!(save(&core.process, &settings, "alpha", &draft())
                .await
                .unwrap_err()
                .contains("metadata ID"));
            assert!(super::super::process::start(
                Arc::new(StderrSink),
                core.ui_visible.clone(),
                &core.process,
                core.system.clone(),
                &settings,
                &alpha,
                core.players.clone()
            )
            .await
            .unwrap_err()
            .contains("metadata ID"));
            assert_eq!(backend.0.load(Ordering::SeqCst), 0);
            assert!(!marker.exists(), "no Java spawn into Beta");
            assert_eq!(std::fs::read(beta_dir.join("server.json")).unwrap(), before);
            assert_eq!(
                std::fs::read(beta_dir.join("server.jar")).unwrap(),
                b"beta runtime"
            );
            assert_eq!(
                std::fs::read(beta_dir.join("world-marker")).unwrap(),
                b"beta world"
            );
            assert!(!core.process.busy("alpha"));
            drop(reservation);
            if running {
                let child = core
                    .process
                    .running
                    .lock()
                    .await
                    .remove("beta")
                    .unwrap()
                    .child;
                child.lock().await.kill().await.unwrap();
                child.lock().await.wait().await.unwrap();
            }
        }
    }
    impl VersionBackend for Blocked {
        fn change(
            &self,
            _sink: SharedSink,
            _settings: Settings,
            _meta: ServerMeta,
            _mc: String,
            _loader: Option<String>,
        ) -> Job<Result<ServerMeta, String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.entered.store(true, Ordering::SeqCst);
            Box::pin(std::future::pending())
        }
    }
    #[tokio::test]
    async fn apply_admission_blocks_start_save_apply_and_directory_move_but_not_other_servers() {
        let (_root, settings, meta) = fixture();
        let beta = settings.server_folder("beta");
        std::fs::create_dir(&beta).unwrap();
        let mut bm = meta.clone();
        bm.id = "beta".into();
        manager::save_meta(&beta, &bm).unwrap();
        let core = Arc::new(CoreState::new(settings.clone()));
        let sink: SharedSink = Arc::new(StderrSink);
        let backend = Arc::new(Blocked {
            entered: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        let job = tokio::spawn({
            let core = core.clone();
            let settings = settings.clone();
            let backend = backend.clone();
            let sink = sink.clone();
            async move {
                apply(
                    &core.process,
                    &settings,
                    "alpha",
                    "1.21.1".into(),
                    Some("0.16.0".into()),
                    sink,
                    backend,
                )
                .await
            }
        });
        while !backend.entered.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        assert!(save(&core.process, &settings, "alpha", &draft())
            .await
            .is_err());
        assert!(apply(
            &core.process,
            &settings,
            "alpha",
            "1.21.2".into(),
            Some("0.16.0".into()),
            sink.clone(),
            backend.clone()
        )
        .await
        .is_err());
        assert!(super::super::process::start(
            sink,
            core.ui_visible.clone(),
            &core.process,
            core.system.clone(),
            &settings,
            &meta,
            core.players.clone()
        )
        .await
        .unwrap_err()
        .contains("being changed"));
        assert!(save(&core.process, &settings, "beta", &draft())
            .await
            .is_ok());
        let mut next = settings.clone();
        next.servers_dir = settings.servers_dir().join("new").to_string_lossy().into();
        let auto = Arc::new(DesktopAutostart {
            config_root: settings.servers_dir().join("xdg"),
            executable: "fixture".into(),
        });
        assert!(app_core::save_settings(
            &core,
            settings.servers_dir().join("settings.json"),
            auto,
            next,
            None,
            false
        )
        .await
        .unwrap_err()
        .contains("configuration changes"));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
        job.abort();
        let _ = job.await;
        assert!(!core.process.has_operations());
        assert!(save(&core.process, &settings, "alpha", &draft())
            .await
            .is_ok());
        let stale = Settings {
            servers_dir: settings
                .servers_dir()
                .join("elsewhere")
                .to_string_lossy()
                .into(),
            ..settings.clone()
        };
        assert!(save(&core.process, &stale, "alpha", &draft())
            .await
            .unwrap_err()
            .contains("Settings changed"));
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn apply_refuses_tracked_process_and_path_traversal_without_backend_calls() {
        let (_root, settings, _) = fixture();
        let pm = ProcessManager::default();
        let child = tokio::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        pm.running.lock().await.insert(
            "alpha".into(),
            super::super::process::RunningServer {
                pid: 0,
                child: Arc::new(tokio::sync::Mutex::new(child)),
                stdin: Arc::new(tokio::sync::Mutex::new(None)),
                stop_requested: Arc::new(AtomicBool::new(false)),
                console: Arc::new(std::sync::Mutex::new(
                    crate::services::utils::RingBuffer::new(2),
                )),
                started_at: std::time::Instant::now(),
            },
        );
        let backend = Arc::new(Blocked {
            entered: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        assert!(apply(
            &pm,
            &settings,
            "alpha",
            "1.21.1".into(),
            Some("0.16.0".into()),
            Arc::new(StderrSink),
            backend.clone()
        )
        .await
        .unwrap_err()
        .contains("Stop the server"));
        assert!(save(&pm, &settings, "../alpha", &draft()).await.is_err());
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        for (_, process) in pm.running.lock().await.drain() {
            let _ = process.child.lock().await.wait().await;
        }
    }
}
