//! New-server jobs. Hidden staging, worker-owned admission, metadata-last and
//! atomic no-replace publication. External I/O is the only injectable boundary.
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        events::SharedSink,
        importer::{self, pack},
        server::{
            manager::{self, CreateServerRequest, ServerMeta},
            runtime,
        },
        settings::Settings,
        utils::{download, paths::now_iso, slug::slugify},
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub const CORES: [&str; 10] = [
    "velocity", "paper", "purpur", "spigot", "bukkit", "vanilla", "fabric", "quilt", "forge",
    "neoforge",
];
pub fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        && value != "."
        && value != ".."
        && !value.starts_with('-')
}
pub fn name(value: &str) -> Result<(), String> {
    let s = value.trim();
    if s.is_empty() || s.chars().count() > 128 || s.len() > 512 || s.chars().any(char::is_control) {
        return Err("Server name requires 1–128 characters without control characters".into());
    }
    Ok(())
}
pub fn resources(java: u32, min: i64, max: i64, eula: bool) -> Result<(), String> {
    if !eula {
        return Err("You must accept the Minecraft EULA first".into());
    }
    if !(8..=99).contains(&java) {
        return Err("Java major must be between 8 and 99".into());
    }
    if !(128..=1_048_576).contains(&min) || !(256..=1_048_576).contains(&max) || max < min {
        return Err("RAM requires min ≥128, max ≥256 and max ≥min (up to 1048576 MB)".into());
    }
    Ok(())
}
pub fn validate_create(req: &CreateServerRequest) -> Result<(), String> {
    resources(req.java, req.min_ram, req.max_ram, req.accept_eula)?;
    name(&req.name)?;
    if !CORES.contains(&req.core.as_str()) {
        return Err("Unknown server core".into());
    }
    if !token(&req.mc_version) || req.loader_version.as_ref().is_some_and(|v| !token(v)) {
        return Err("Invalid version identifier".into());
    }
    if crate::services::catalog::needs_loader(&req.core) && req.loader_version.is_none() {
        return Err("Loader version is required".into());
    }
    if req
        .java_path
        .as_ref()
        .is_some_and(|v| v.contains(['\0', '\n', '\r']))
    {
        return Err("Invalid Java path".into());
    }
    Ok(())
}
pub fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Job cancelled".into())
    } else {
        Ok(())
    }
}

/// Compatibility adapters keep the old service entry points safe without
/// retaining a borrowed sink in a worker that outlives the caller.
pub async fn legacy(
    sink: &dyn crate::services::events::EventSink,
    settings: &Settings,
    create_req: Option<CreateServerRequest>,
    import_req: Option<importer::ImportRequest>,
) -> Result<ServerMeta, String> {
    use crate::services::events::{ChannelSink, SinkEvent};
    let (channel, mut receiver) = ChannelSink::channel();
    let c = Context {
        id: uuid::Uuid::new_v4().to_string(),
        cancel: Arc::new(AtomicBool::new(false)),
        sink: Arc::new(channel),
        expected_epoch: None,
    };
    let core = Arc::new(CoreState::new(settings.clone()));
    let work = async move {
        match (create_req, import_req) {
            (Some(req), _) => create(core, req, Dependencies::default(), c).await,
            (_, Some(req)) => import(core, req, Dependencies::default(), c).await,
            _ => Err("Missing job request".into()),
        }
    };
    tokio::pin!(work);
    loop {
        tokio::select! {
            result=&mut work=>return result,
            event=receiver.recv()=>if let Some(event)=event {match event{
                SinkEvent::Stage{id,stage}=>sink.stage(&id,&stage),SinkEvent::ImportStage{id,stage}=>sink.import_stage(&id,&stage),SinkEvent::Progress{key,received,total,percent}=>sink.progress(&key,received,total,percent),_=>{}
            }}
        }
    }
}

#[derive(Clone)]
pub struct Context {
    pub id: String,
    pub cancel: Arc<AtomicBool>,
    pub sink: SharedSink,
    pub expected_epoch: Option<u64>,
}
#[derive(Clone)]
pub struct Artifact {
    pub url: String,
    pub filename: String,
    pub installer: bool,
}
pub trait CoreIo: Send + Sync {
    fn resolve(&self, req: CreateServerRequest) -> Job<Result<Artifact, String>>;
    fn download(
        &self,
        artifact: Artifact,
        dest: PathBuf,
        context: Context,
    ) -> Job<Result<(), String>>;
    fn install(
        &self,
        req: CreateServerRequest,
        settings: Settings,
        dir: PathBuf,
        artifact: Artifact,
        context: Context,
    ) -> Job<Result<String, String>>;
}
pub struct NativeCoreIo;
impl CoreIo for NativeCoreIo {
    fn resolve(&self, req: CreateServerRequest) -> Job<Result<Artifact, String>> {
        Box::pin(async move {
            let r = manager::resolve_core(
                &crate::services::api::client(),
                &req.core,
                &req.mc_version,
                &req.loader_version,
            )
            .await?;
            let (url, filename, installer) = match r {
                manager::Resolution::Direct { url, filename } => (url, filename, false),
                manager::Resolution::Installer { url, filename } => (url, filename, true),
            };
            pack::https(&url)?;
            pack::relative(&filename)?;
            if filename.contains('/') {
                return Err("Invalid core filename".into());
            }
            Ok(Artifact {
                url,
                filename,
                installer,
            })
        })
    }
    fn download(&self, a: Artifact, dest: PathBuf, c: Context) -> Job<Result<(), String>> {
        Box::pin(async move {
            download::download_cancellable(
                &crate::services::api::client(),
                &a.url,
                &dest,
                Some(c.sink.as_ref()),
                &format!("job:{}:core", c.id),
                &c.cancel,
            )
            .await
            .map(|_| ())
        })
    }
    fn install(
        &self,
        r: CreateServerRequest,
        s: Settings,
        dir: PathBuf,
        a: Artifact,
        c: Context,
    ) -> Job<Result<String, String>> {
        Box::pin(async move {
            if !a.installer {
                return Ok(a.filename);
            }
            // Cancellation must wait for this awaited child; admission/staging stay
            // owned by the detached worker, never by the UI future.
            c.sink.stage(&c.id, "installing-loader");
            let java =
                crate::services::server::java::server_java(&s, r.java_path.as_deref(), r.java)
                    .await?;
            check_cancel(&c.cancel)?;
            let loader = r.loader_version.as_deref().unwrap_or_default();
            match r.core.as_str() {
                "forge" | "neoforge" => manager::install_forge(
                    c.sink.as_ref(),
                    &java,
                    &dir,
                    &r.core,
                    &r.mc_version,
                    loader,
                    &a.filename,
                )
                .await?
                .ok_or_else(|| "Unable to locate installed server runtime".into()),
                "fabric" => {
                    crate::services::server::installers::install_fabric(
                        &java,
                        &dir,
                        &dir.join(a.filename),
                        &r.mc_version,
                        loader,
                    )
                    .await
                }
                "quilt" => {
                    crate::services::server::installers::install_quilt(
                        &java,
                        &dir,
                        &dir.join(a.filename),
                        &r.mc_version,
                        loader,
                    )
                    .await
                }
                _ => Err("Unsupported installer".into()),
            }
        })
    }
}
#[derive(Clone)]
pub struct Dependencies {
    pub core: Arc<dyn CoreIo>,
    pub pack: Arc<dyn pack::PackIo>,
}
impl Default for Dependencies {
    fn default() -> Self {
        Self {
            core: Arc::new(NativeCoreIo),
            pack: Arc::new(pack::NativePackIo),
        }
    }
}

struct Admission {
    core: Arc<CoreState>,
    id: String,
}
impl Drop for Admission {
    fn drop(&mut self) {
        self.core
            .process
            .operations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}
async fn admission(
    core: Arc<CoreState>,
    id: &str,
    expected_epoch: Option<u64>,
) -> Result<(Settings, u64, Admission), String> {
    let settings = core.settings.lock().await;
    let configuration = core.process.configuration.lock().await;
    core.process.check_admission()?;
    runtime::check_directory(&configuration, &settings)?;
    if expected_epoch.is_some_and(|e| e != core.directory_epoch.load(Ordering::Acquire)) {
        return Err("Settings changed; reopen the form".into());
    }
    let key = format!("new-job:{id}");
    if !core
        .process
        .operations
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.clone())
    {
        return Err("Job is already running".into());
    }
    let result = (
        settings.clone(),
        core.directory_epoch.load(Ordering::Acquire),
        Admission {
            core: core.clone(),
            id: key,
        },
    );
    Ok(result)
}

/// Linux atomic no-clobber directory rename; other platforms claim an empty
/// owned destination, move children with metadata last, and never overwrite.
pub fn publish_directory(source: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let src = std::ffi::CString::new(source.as_os_str().as_bytes())?;
        let dst = std::ffi::CString::new(dest.as_os_str().as_bytes())?;
        // SAFETY: live NUL-terminated paths, no borrowed pointers retained.
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Portable no-clobber claim: metadata-last keeps incomplete claims out
        // of list_servers, and cleanup is restricted to our owned claim.
        std::fs::create_dir(dest)?;
        let result = (|| {
            for entry in std::fs::read_dir(source)? {
                let e = entry?;
                if e.file_name() != manager::META_FILE {
                    std::fs::rename(e.path(), dest.join(e.file_name()))?;
                }
            }
            std::fs::rename(
                source.join(manager::META_FILE),
                dest.join(manager::META_FILE),
            )
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dest);
        }
        result
    }
}

pub async fn create(
    core: Arc<CoreState>,
    req: CreateServerRequest,
    deps: Dependencies,
    context: Context,
) -> Result<ServerMeta, String> {
    validate_create(&req)?;
    let lifetime = core.jobs.register(context.cancel.clone())?;
    // Spawn owns the complete lifetime: aborting the caller does not drop a
    // blocking extractor or installer's guard while it is still writing.
    tokio::spawn(async move {
        let _lifetime = lifetime;
        worker(core, req, deps, context, None).await
    })
    .await
    .map_err(|_| "Creation worker failed".to_string())?
}
pub async fn import(
    core: Arc<CoreState>,
    req: importer::ImportRequest,
    deps: Dependencies,
    context: Context,
) -> Result<ServerMeta, String> {
    resources(req.java, req.min_ram, req.max_ram, req.accept_eula)?;
    let lifetime = core.jobs.register(context.cancel.clone())?;
    if let Some(n) = req.name.as_ref().filter(|n| !n.trim().is_empty()) {
        name(n)?;
    }
    tokio::spawn(async move {
        let _lifetime = lifetime;
        let (settings, epoch, guard) =
            admission(core.clone(), &context.id, context.expected_epoch).await?;
        check_cancel(&context.cancel)?;
        context.sink.stage(&context.id, "inspecting-pack");
        let path = PathBuf::from(&req.path);
        let s = settings.clone();
        let cancel = context.cancel.clone();
        let prepared =
            tokio::task::spawn_blocking(move || pack::prepare_cancellable(&path, &s, &cancel))
                .await
                .map_err(|_| "Pack inspection worker failed")??;
        let info = &prepared.inspection;
        let request = CreateServerRequest {
            name: req
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| info.name.clone()),
            java: req.java,
            java_path: None,
            core: info.core.clone(),
            mc_version: info.mc_version.clone(),
            loader_version: info.loader_version.clone(),
            min_ram: req.min_ram,
            max_ram: req.max_ram,
            accept_eula: req.accept_eula,
            jvm_preset: None,
            jvm_args: None,
        };
        validate_create(&request)?;
        finish(
            core,
            request,
            deps,
            context,
            settings,
            epoch,
            guard,
            Some((prepared, req.path)),
        )
        .await
    })
    .await
    .map_err(|_| "Import worker failed".to_string())?
}
async fn worker(
    core: Arc<CoreState>,
    req: CreateServerRequest,
    deps: Dependencies,
    context: Context,
    pack: Option<(pack::PreparedPack, String)>,
) -> Result<ServerMeta, String> {
    let (settings, epoch, guard) =
        admission(core.clone(), &context.id, context.expected_epoch).await?;
    finish(core, req, deps, context, settings, epoch, guard, pack).await
}
#[allow(clippy::too_many_arguments)]
async fn finish(
    core: Arc<CoreState>,
    req: CreateServerRequest,
    deps: Dependencies,
    c: Context,
    settings: Settings,
    epoch: u64,
    guard: Admission,
    pack: Option<(pack::PreparedPack, String)>,
) -> Result<ServerMeta, String> {
    check_cancel(&c.cancel)?;
    let root = settings.servers_dir();
    let staging = tokio::task::spawn_blocking({
        let root = root.clone();
        move || {
            std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            if std::fs::symlink_metadata(&root)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
            {
                return Err("Servers directory cannot be a symlink".into());
            }
            tempfile::Builder::new()
                .prefix(".new-job-")
                .tempdir_in(root)
                .map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|_| "Staging worker failed")??;
    let dir = staging.path().to_path_buf();
    let mut warnings = Vec::new();
    let mut source = None;
    if let Some((prepared, path)) = pack {
        c.sink.stage(&c.id, "extracting-pack");
        warnings = pack::materialize(
            prepared,
            dir.clone(),
            settings.clone(),
            deps.pack.clone(),
            c.cancel.clone(),
            c.sink.clone(),
            c.id.clone(),
        )
        .await?;
        source = Some(path);
    }
    check_cancel(&c.cancel)?;
    c.sink.stage(&c.id, "resolving-core");
    let artifact = tokio::select! {result=deps.core.resolve(req.clone())=>result?,_=super::lifecycle::cancelled(&c.cancel)=>return Err("Job cancelled".into())};
    pack::relative(&artifact.filename)?;
    if artifact.filename.contains('/') {
        return Err("Invalid core filename".into());
    }
    check_cancel(&c.cancel)?;
    c.sink.stage(&c.id, "downloading-core");
    deps.core
        .download(artifact.clone(), dir.join(&artifact.filename), c.clone())
        .await?;
    check_cancel(&c.cancel)?;
    let jar = deps
        .core
        .install(
            req.clone(),
            settings.clone(),
            dir.clone(),
            artifact,
            c.clone(),
        )
        .await?;
    check_cancel(&c.cancel)?;
    let c2 = c.clone();
    let s = settings.clone();
    let req2 = req.clone();
    let (mut meta, staging) = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let runtime = jar.strip_prefix('@').unwrap_or(&jar);
        pack::relative(runtime)?;
        let artifact = dir.join(runtime);
        let m = std::fs::symlink_metadata(&artifact)
            .map_err(|_| "Installed server runtime is missing")?;
        if !m.file_type().is_file() || m.len() == 0 {
            return Err("Installed server runtime is not a regular nonempty file".into());
        }
        // Runtime paths are relative. Forge libraries remain inside staging and
        // survive publication without rewriting absolute temporary prefixes.
        if jar.starts_with('@') || jar.ends_with("unix_args.txt") {
            if m.len() > 2 * 1024 * 1024 {
                return Err("Runtime argument file exceeds limit".into());
            }
            let text =
                std::fs::read_to_string(&artifact).map_err(|_| "Invalid runtime arguments")?;
            if text.contains(&dir.to_string_lossy().to_string()) {
                return Err("Installer produced temporary absolute runtime paths".into());
            }
            if !text.contains("libraries/") {
                return Err("Runtime argument file does not reference loader libraries".into());
            }
            validate_tree(&dir.join("libraries"), 0, &mut 0)?;
        } else {
            let f = std::fs::File::open(&artifact).map_err(|e| e.to_string())?;
            let mut archive =
                crate::services::server::files::safe_archive(f, 100000, 32 * 1024 * 1024)
                    .map_err(|_| "Installed runtime is not a valid JAR archive")?;
            let mut expanded = 0u64;
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|_| "Invalid runtime JAR entry")?;
                if entry.is_dir() {
                    continue;
                }
                if !matches!(
                    entry.compression(),
                    zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
                ) {
                    return Err("Unsupported runtime JAR compression".into());
                }
                let bytes = pack::stream(&mut entry, &mut std::io::sink(), &c2.cancel)
                    .map_err(|_| {
                        if c2.cancel.load(Ordering::Acquire) {
                            "Job cancelled"
                        } else {
                            "Invalid runtime JAR checksum or expanded size"
                        }
                    })?
                    .size
                    .unwrap_or(0);
                expanded = expanded
                    .checked_add(bytes)
                    .ok_or("Runtime JAR size overflow")?;
                if expanded > 8 * 1024 * 1024 * 1024 {
                    return Err("Runtime JAR exceeds expanded size limit".into());
                }
            }
            if matches!(req2.core.as_str(), "fabric" | "quilt") {
                let server = std::fs::symlink_metadata(dir.join("server.jar"))
                    .map_err(|_| "Installer did not produce the Minecraft server.jar")?;
                if !server.file_type().is_file() || server.len() == 0 {
                    return Err("Missing Minecraft runtime artifact".into());
                }
            }
        }
        std::fs::write(dir.join("eula.txt"), "eula=true\n").map_err(|e| e.to_string())?;
        if req2.core == "velocity" {
            let config = crate::services::server::velocity::VelocityConfig {
                forwarding_secret: crate::services::server::velocity::generate_secret(),
                ..Default::default()
            };
            crate::services::server::velocity::write(&dir, &config)?;
        } else if !dir.join("server.properties").exists() {
            crate::services::utils::props::write_properties(
                &dir.join("server.properties"),
                &manager::default_server_properties(&req2.name),
            )?;
        }
        let base = slugify(&req2.name)
            .chars()
            .take(96)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string();
        let mut meta = ServerMeta {
            name: req2.name.trim().into(),
            id: base,
            java: req2.java,
            core: req2.core.clone(),
            mc_version: req2.mc_version.clone(),
            loader_version: req2.loader_version.clone(),
            build: None,
            jar,
            min_ram: req2.min_ram,
            max_ram: req2.max_ram,
            created_at: now_iso(),
            is_proxy: req2.core == "velocity",
            source_url: source,
            warnings,
            auto_backup_days: 0,
            auto_backup_keep: 0,
            java_path: req2.java_path,
            jvm_preset: req2.jvm_preset.unwrap_or_else(|| "auto".into()),
            jvm_args: req2.jvm_args.unwrap_or_default(),
            auto_start_on_boot: false,
            auto_restart_on_crash: false,
            schedule: Vec::new(),
        };
        // Guard must survive the blocking work AND commit. Return it alongside
        // staging rather than dropping while waiting for the config lock.
        meta.id = if meta.id == "exports" {
            "exports-server".into()
        } else if meta.id.is_empty() {
            "server".into()
        } else {
            meta.id
        };
        check_cancel(&c2.cancel)?;
        Ok::<_, String>((meta, (staging, _guard, s)))
    })
    .await
    .map_err(|_| "Finalization worker failed")??;
    let (staging, guard, _) = staging;
    let committed = core.settings.lock().await;
    let configuration = core.process.configuration.lock().await;
    runtime::check_directory(&configuration, &settings)?;
    core.process.check_admission()?;
    if committed.servers_dir() != settings.servers_dir()
        || core.directory_epoch.load(Ordering::Acquire) != epoch
    {
        return Err("Settings changed; reopen the form".into());
    }
    check_cancel(&c.cancel)?;
    c.sink.stage(&c.id, "publishing");
    // The config lock excludes root changes until no-clobber publication. No
    // network/installer or slow extraction occurs under it.
    let cancel = c.cancel.clone();
    meta = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let base = meta.id.clone();
        for suffix in 0..10000 {
            check_cancel(&cancel)?;
            meta.id = if suffix == 0 {
                base.clone()
            } else {
                format!("{base}-{suffix}")
            };
            manager::save_meta(staging.path(), &meta)?;
            match publish_directory(staging.path(), &root.join(&meta.id)) {
                Ok(()) => {
                    // After rename this temporary pathname no longer belongs
                    // to us; Drop must not remove a later foreign occupant.
                    #[cfg(target_os = "linux")]
                    let _published_source = staging.keep();
                    return Ok(meta);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::DirectoryNotEmpty
                    ) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Too many servers with this name".into())
    })
    .await
    .map_err(|_| "Publication worker failed")??;
    core.servers_revision.fetch_add(1, Ordering::AcqRel);
    c.sink.stage(&c.id, "done");
    Ok(meta)
}

fn validate_tree(path: &Path, depth: usize, count: &mut usize) -> Result<(), String> {
    if depth > 32 || *count > 100000 {
        return Err("Runtime library tree exceeds limits".into());
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "Missing runtime libraries")?;
    if !metadata.file_type().is_dir() {
        return Err("Invalid runtime library directory".into());
    }
    for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        *count += 1;
        if *count > 100000 {
            return Err("Runtime library tree exceeds limits".into());
        }
        let m = std::fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if m.file_type().is_dir() {
            validate_tree(&entry.path(), depth + 1, count)?;
        } else if !m.file_type().is_file() || m.len() == 0 {
            return Err("Invalid runtime library artifact".into());
        }
    }
    if *count == 0 {
        return Err("Missing runtime library artifacts".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
