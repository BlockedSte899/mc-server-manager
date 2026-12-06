//! Practical, Linux-only Paper <-> Purpur runtime generations.
//! No user artifact is deleted, moved or overwritten except atomic server.json.
//! The final-check/rename race with external writers is explicitly accepted.
#[cfg(target_os = "linux")]
use super::runtime;
use super::{
    manager::{self, ServerMeta},
    process::ProcessManager,
};
use crate::services::{catalog::Job, settings::Settings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
};

const PREFIX: &str = ".zinc-core-";
const MAX_JAR: usize = 256 * 1024 * 1024;
const MAX_META: usize = 2 * 1024 * 1024;
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn supported(core: &str) -> bool {
    matches!(core, "paper" | "purpur")
}
/// Process-local capability, never serialized or reconstructed from dev/inode
/// numbers. Both parent and leaf stay open for every inspection/plan clone.
#[derive(Clone)]
pub struct PinnedDirectory {
    #[cfg(target_os = "linux")]
    directory: Arc<runtime::ExactDirectory>,
    #[cfg(target_os = "linux")]
    mount: u64,
}
impl std::fmt::Debug for PinnedDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinnedDirectory")
    }
}
/// Linearizes UI invalidation against the irreversible publication boundary
/// without holding a UI mutex across filesystem IO.
#[derive(Clone, Debug, Default)]
pub struct PublicationTicket(Arc<AtomicU8>);
impl PublicationTicket {
    /// true: publication was prevented. false: boundary already crossed.
    pub fn invalidate(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            || self.0.load(Ordering::Acquire) == 1
    }
    fn begin(&self) -> Result<(), String> {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| "Core change session expired or publication already began".into())
    }
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub id: String,
    pub expected: String,
    pub identity: PinnedDirectory,
    pub ticket: PublicationTicket,
    pub epoch: u64,
    pub target: String,
    pub mc: String,
    pub restore: bool,
}
pub struct Artifact {
    pub bytes: Vec<u8>,
    pub source: Option<String>,
}
pub trait Fetch: Send + Sync {
    fn fetch(
        &self,
        core: String,
        mc: String,
        cancel: Arc<AtomicBool>,
    ) -> Job<Result<Artifact, String>>;
}
pub struct NativeFetch;
impl Fetch for NativeFetch {
    fn fetch(
        &self,
        core: String,
        mc: String,
        cancel: Arc<AtomicBool>,
    ) -> Job<Result<Artifact, String>> {
        Box::pin(async move {
            use futures_util::StreamExt;
            cancelled(&cancel)?;
            let client = crate::services::api::client();
            let loader = None;
            let resolution = tokio::select! {
                r=manager::resolve_core(&client,&core,&mc,&loader)=>r?,
                _=crate::services::lifecycle::cancelled(&cancel)=>return Err("Core change cancelled".into())
            };
            let manager::Resolution::Direct { url, .. } = resolution else {
                return Err("Only direct JAR cores are supported".into());
            };
            if !url.starts_with("https://") {
                return Err("Core download must use HTTPS".into());
            }
            let response = tokio::select! {
                r=client.get(&url).send()=>r.map_err(|e|e.to_string())?.error_for_status().map_err(|e|e.to_string())?,
                _=crate::services::lifecycle::cancelled(&cancel)=>return Err("Core change cancelled".into())
            };
            if response.url().scheme() != "https" {
                return Err("Core download redirected away from HTTPS".into());
            }
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            loop {
                let next = tokio::select! { r=stream.next()=>r,_=crate::services::lifecycle::cancelled(&cancel)=>return Err("Core change cancelled".into()) };
                let Some(chunk) = next else { break };
                let chunk = chunk.map_err(|e| e.to_string())?;
                if bytes.len().saturating_add(chunk.len()) > MAX_JAR {
                    return Err("Core JAR exceeds 256 MiB".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(Artifact {
                bytes,
                source: Some(url),
            })
        })
    }
}
#[derive(Clone, Debug)]
pub struct Current {
    pub meta: ServerMeta,
    pub expected: String,
    pub identity: PinnedDirectory,
    pub can_restore: bool,
}
#[derive(Clone, Debug)]
pub struct Outcome {
    pub meta: ServerMeta,
    pub generation: String,
    pub uncertain: bool,
    pub warning: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Read,
    Prepared,
    BeforeCommit,
    /// After all expensive rechecks, before ticket/admission/publication.
    FinalCheck,
    /// After the cancellation boundary; faults here cannot claim unchanged.
    Publishing,
    AfterCommit,
    Sync,
}
pub trait Faults: Send + Sync {
    fn at(&self, _: Phase) -> Result<(), String> {
        Ok(())
    }
}
pub struct NoFaults;
impl Faults for NoFaults {}
fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Core change cancelled".into())
    } else {
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    format: u32,
    before: String,
    after: String,
    previous: String,
    target: String,
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs::{DirBuilder, File, OpenOptions},
        io::{Read, Write},
        os::{
            fd::AsRawFd,
            unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };
    pub(super) struct Target {
        pub settings: Settings,
        pub id: String,
        pub identity: runtime::ExactDirectory,
        pub dir: File,
        mount: u64,
    }
    pub(super) fn fd(file: &File) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }
    fn open_dir(path: &Path) -> Result<File, String> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map_err(|e| e.to_string())
    }
    impl Target {
        pub fn open(settings: &Settings, id: &str) -> Result<Self, String> {
            let identity = runtime::ExactDirectory::open(settings, id)?;
            let dir = open_dir(&fd(identity.handle()).join("."))?;
            let mount = super::super::backups::mount_id(&dir).map_err(|e| e.to_string())?;
            let this = Self {
                settings: settings.clone(),
                id: id.into(),
                identity,
                dir,
                mount,
            };
            this.check()?;
            Ok(this)
        }
        pub fn check(&self) -> Result<(), String> {
            self.identity.recheck(&self.settings, &self.id)?;
            if super::super::backups::mount_id(&self.dir).map_err(|e| e.to_string())? != self.mount
            {
                return Err("Core target mount changed".into());
            }
            Ok(())
        }
        pub fn read(&self, relative: &str, limit: usize) -> Result<Vec<u8>, String> {
            manager::safe_relative(relative)?;
            let mut dir = self.dir.try_clone().map_err(|e| e.to_string())?;
            let parts = relative.split('/').collect::<Vec<_>>();
            for part in &parts[..parts.len() - 1] {
                dir = open_dir(&fd(&dir).join(part))?;
                if super::super::backups::mount_id(&dir).map_err(|e| e.to_string())? != self.mount {
                    return Err("Runtime crosses a mount".into());
                }
            }
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(fd(&dir).join(parts[parts.len() - 1]))
                .map_err(|e| e.to_string())?;
            let m = file.metadata().map_err(|e| e.to_string())?;
            if !m.is_file()
                || m.nlink() != 1
                || m.len() > limit as u64
                || super::super::backups::mount_id(&file).map_err(|e| e.to_string())? != self.mount
            {
                return Err("Unsafe core runtime/metadata file".into());
            }
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > limit {
                return Err("Core file exceeds limit".into());
            }
            Ok(bytes)
        }
        pub fn generation(&self) -> Result<(String, File), String> {
            self.check()?;
            let count = std::fs::read_dir(fd(&self.dir))
                .map_err(|e| e.to_string())?
                .try_fold(0usize, |n, e| {
                    e.map(|v| n + usize::from(v.file_name().to_string_lossy().starts_with(PREFIX)))
                })
                .map_err(|e| e.to_string())?;
            if count >= 16 {
                return Err(
                    "Retained core history is full (16 generations); inspect it before continuing"
                        .into(),
                );
            }
            let name = format!("{PREFIX}{}", uuid::Uuid::new_v4().simple());
            DirBuilder::new()
                .mode(0o700)
                .create(fd(&self.dir).join(&name))
                .map_err(|e| e.to_string())?;
            let dir = open_dir(&fd(&self.dir).join(&name))?;
            Ok((name, dir))
        }
        pub fn check_generation(&self, name: &str, dir: &File) -> Result<(), String> {
            let fresh = open_dir(&fd(&self.dir).join(name))?;
            let a = dir.metadata().map_err(|e| e.to_string())?;
            let b = fresh.metadata().map_err(|e| e.to_string())?;
            if (a.dev(), a.ino()) != (b.dev(), b.ino())
                || b.mode() & 0o077 != 0
                || b.uid() != unsafe { libc::geteuid() }
                || super::super::backups::mount_id(&fresh).map_err(|e| e.to_string())? != self.mount
            {
                return Err("Core generation directory changed".into());
            }
            Ok(())
        }
        pub fn publish(&self, dir: &File) -> Result<(), String> {
            use std::ffi::CString;
            let source = CString::new("publish.json").map_err(|e| e.to_string())?;
            let dest = CString::new("server.json").map_err(|e| e.to_string())?;
            // SAFETY: pinned directory handles, fixed NUL-terminated leaf names.
            let rc = unsafe {
                libc::renameat(
                    dir.as_raw_fd(),
                    source.as_ptr(),
                    self.dir.as_raw_fd(),
                    dest.as_ptr(),
                )
            };
            if rc != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(())
        }
    }
    pub(super) fn write(dir: &File, name: &str, bytes: &[u8]) -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(fd(dir).join(name))
            .map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())
    }
    pub(super) fn sync(dir: &File) -> Result<(), String> {
        dir.sync_all().map_err(|e| e.to_string())
    }
    pub(super) fn receipt(
        target: &Target,
        meta: &ServerMeta,
    ) -> Result<(String, Receipt, ServerMeta), String> {
        let parts = meta.jar.split('/').collect::<Vec<_>>();
        if parts.len() != 2 || parts[1] != "target.jar" || !valid_generation(parts[0]) {
            return Err("No retained runtime generation".into());
        }
        let name = parts[0];
        let history = open_dir(&fd(&target.dir).join(name))?;
        target.check_generation(name, &history)?;
        let r: Receipt =
            serde_json::from_slice(&target.read(&format!("{name}/receipt.json"), MAX_META)?)
                .map_err(|e| e.to_string())?;
        if r.format != 1 {
            return Err("Unknown core generation format".into());
        }
        let before = target.read(&format!("{name}/before.json"), MAX_META)?;
        let after = target.read(&format!("{name}/after.json"), MAX_META)?;
        if hash(&before) != r.before || hash(&after) != r.after {
            return Err("Core history metadata changed".into());
        }
        let old: ServerMeta = serde_json::from_slice(&before).map_err(|e| e.to_string())?;
        let next: ServerMeta = serde_json::from_slice(&after).map_err(|e| e.to_string())?;
        if next.id != meta.id
            || next.core != meta.core
            || next.mc_version != meta.mc_version
            || next.jar != meta.jar
            || next.is_proxy()
            || meta.is_proxy()
            || next.loader_version != meta.loader_version
            || old.id != meta.id
            || old.is_proxy()
            || !supported(&old.core)
            || !supported(&next.core)
            || hash(&target.read(&format!("{name}/target.jar"), MAX_JAR)?) != r.target
            || hash(&target.read(&format!("{name}/previous.jar"), MAX_JAR)?) != r.previous
        {
            return Err("Core runtime/history integrity check failed".into());
        }
        Ok((name.into(), r, old))
    }
    fn valid_generation(name: &str) -> bool {
        name.strip_prefix(PREFIX)
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    }
    pub(super) fn parse(raw: &[u8], id: &str) -> Result<ServerMeta, String> {
        let meta: ServerMeta = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
        if meta.id != id
            || meta.is_proxy()
            || !supported(&meta.core)
            || meta.loader_version.is_some()
        {
            return Err("Only Paper/Purpur Minecraft servers without loaders are supported".into());
        }
        manager::safe_relative(&meta.jar)?;
        Ok(meta)
    }
    pub(super) fn inspect(settings: &Settings, id: &str) -> Result<Current, String> {
        let target = Target::open(settings, id)?;
        let raw = target.read("server.json", MAX_META)?;
        let meta = parse(&raw, id)?;
        let can_restore = meta.jar.starts_with(PREFIX) && receipt(&target, &meta).is_ok();
        target.check()?;
        Ok(Current {
            meta,
            expected: hash(&raw),
            identity: PinnedDirectory {
                directory: Arc::new(target.identity),
                mount: target.mount,
            },
            can_restore,
        })
    }
    pub(super) fn check_start(
        settings: &Settings,
        id: &str,
        meta: &ServerMeta,
    ) -> Result<(), String> {
        if meta.jar.starts_with(PREFIX) {
            let target = Target::open(settings, id)?;
            let (name, _, _) = receipt(&target, meta)?;
            let generation = open_dir(&fd(&target.dir).join(&name))?;
            target.check_generation(&name, &generation)?;
            // Reopen/reconcile a fully published generation before any Start.
            // Failed sync is a refusal, not a claim of repaired durability.
            sync(&generation)?;
            sync(&target.dir)?;
            target.check()?;
        }
        Ok(())
    }
    pub(super) fn baseline(
        target: &Target,
        plan: &Plan,
        pm: &ProcessManager,
    ) -> Result<(Vec<u8>, ServerMeta, Vec<u8>), String> {
        target.check()?;
        pm.check_admission()?;
        if target.identity != *plan.identity.directory || target.mount != plan.identity.mount {
            return Err("Core target identity changed; reopen the dialog".into());
        }
        if pm.directory_epoch.load(Ordering::Acquire) != plan.epoch {
            return Err("Core target directory changed; reopen the dialog".into());
        }
        let raw = target.read("server.json", MAX_META)?;
        if hash(&raw) != plan.expected {
            return Err("Core metadata changed; reopen the dialog".into());
        }
        let old = parse(&raw, &plan.id)?;
        if old.jar.starts_with(PREFIX) {
            receipt(target, &old)?;
        }
        if old.mc_version != plan.mc || !supported(&plan.target) || old.core == plan.target {
            return Err("Only Paper ↔ Purpur on the same Minecraft version is supported".into());
        }
        if plan.mc.is_empty()
            || plan.mc.len() > 128
            || !plan
                .mc
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'+'))
        {
            return Err("Invalid Minecraft version".into());
        }
        let previous = target.read(&old.jar, MAX_JAR)?;
        validate_jar(&previous)?;
        Ok((raw, old, previous))
    }
    // The transaction owns all prepared bytes and its reservation until completion.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit(
        target: Target,
        plan: Plan,
        pm: ProcessManager,
        raw: Vec<u8>,
        old: ServerMeta,
        previous: Vec<u8>,
        artifact: Artifact,
        cancel: Arc<AtomicBool>,
        faults: Arc<dyn Faults>,
        lease: runtime::Reservation,
    ) -> Result<Outcome, String> {
        let _lease = lease;
        cancelled(&cancel)?;
        validate_jar(&artifact.bytes)?;
        let (name, dir) = target.generation()?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        value["core"] = plan.target.clone().into();
        value["mc_version"] = plan.mc.clone().into();
        value["loader_version"] = serde_json::Value::Null;
        value["build"] = serde_json::Value::Null;
        value["is_proxy"] = false.into();
        value["jar"] = format!("{name}/target.jar").into();
        value["source_url"] = serde_json::to_value(&artifact.source).map_err(|e| e.to_string())?;
        let next_raw = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
        let next: ServerMeta = serde_json::from_slice(&next_raw).map_err(|e| e.to_string())?;
        let r = Receipt {
            format: 1,
            before: hash(&raw),
            after: hash(&next_raw),
            previous: hash(&previous),
            target: hash(&artifact.bytes),
        };
        for (leaf, bytes) in [
            ("before.json", raw.as_slice()),
            ("after.json", next_raw.as_slice()),
            ("previous.jar", previous.as_slice()),
            ("target.jar", artifact.bytes.as_slice()),
        ] {
            write(&dir, leaf, bytes)?;
            cancelled(&cancel)?;
        }
        write(
            &dir,
            "receipt.json",
            &serde_json::to_vec(&r).map_err(|e| e.to_string())?,
        )?;
        write(&dir, "publish.json", &next_raw)?;
        sync(&dir)?;
        sync(&target.dir)?;
        faults.at(Phase::Prepared)?;
        cancelled(&cancel)?;
        faults.at(Phase::BeforeCommit)?;
        let (fresh, meta, jar) = baseline(&target, &plan, &pm)?;
        if fresh != raw || meta.core != old.core || jar != previous {
            return Err("Core target changed during preparation".into());
        }
        if target.read(&format!("{name}/after.json"), MAX_META)? != next_raw
            || target.read(&format!("{name}/target.jar"), MAX_JAR)? != artifact.bytes
            || target.read(&format!("{name}/previous.jar"), MAX_JAR)? != previous
            || target.read(&format!("{name}/before.json"), MAX_META)? != raw
            || target.read(&format!("{name}/publish.json"), MAX_META)? != next_raw
            || target.read(&format!("{name}/receipt.json"), MAX_META)?
                != serde_json::to_vec(&r).map_err(|e| e.to_string())?
        {
            return Err("Core generation changed during preparation".into());
        }
        cancelled(&cancel)?;
        target.check_generation(&name, &dir)?;
        faults.at(Phase::FinalCheck)?;
        // No heavy reads after this check. Same boundary protects restore.
        pm.check_admission()?;
        cancelled(&cancel)?;
        plan.ticket.begin()?;
        // Accepted residual external-writer window starts here. Do not claim CAS.
        // Once the ticket is Publishing even late cancellation cannot undo IO.
        let publishing = faults.at(Phase::Publishing);
        let publication = target.publish(&dir);
        let after = faults.at(Phase::AfterCommit);
        let fault_sync = faults.at(Phase::Sync);
        let sync_parent = sync(&target.dir);
        let sync_history = sync(&dir);
        let identity = target.check();
        let visible = target.read("server.json", MAX_META).and_then(|b| {
            if b == next_raw {
                Ok(())
            } else {
                Err("Metadata differs after publication attempt".into())
            }
        });
        let warnings = [
            publishing,
            publication,
            after,
            fault_sync,
            sync_parent,
            sync_history,
            identity,
            visible,
        ]
        .into_iter()
        .filter_map(Result::err)
        .collect::<Vec<_>>();
        let uncertain = !warnings.is_empty();
        Ok(Outcome {
            meta: next,
            generation: name,
            uncertain,
            warning: uncertain.then(|| warnings.join("; ")),
        })
    }
}
fn validate_jar(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_JAR {
        return Err("Invalid core JAR size".into());
    }
    let mut jar = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "Core runtime is not a JAR")?;
    if jar.is_empty() || jar.len() > 100000 {
        return Err("Invalid core JAR inventory".into());
    }
    let mut manifest = String::new();
    jar.by_name("META-INF/MANIFEST.MF")
        .map_err(|_| "Core JAR has no manifest")?
        .take(65537)
        .read_to_string(&mut manifest)
        .map_err(|_| "Invalid JAR manifest")?;
    if manifest.len() > 65536 {
        return Err("JAR manifest exceeds limit".into());
    }
    let main = manifest
        .lines()
        .find_map(|line| line.strip_prefix("Main-Class:").map(str::trim))
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
        })
        .ok_or("JAR has no supported Main-Class")?;
    let mut magic = [0u8; 4];
    jar.by_name(&format!("{}.class", main.replace('.', "/")))
        .map_err(|_| "Main-Class is missing from JAR")?
        .read_exact(&mut magic)
        .map_err(|_| "Invalid Main-Class")?;
    if magic != [0xca, 0xfe, 0xba, 0xbe] {
        return Err("Invalid Main-Class header".into());
    }
    let mut total = 0u64;
    for i in 0..jar.len() {
        let mut entry = jar.by_index(i).map_err(|_| "Invalid core JAR entry")?;
        if entry.enclosed_name().is_none()
            || entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
        {
            return Err("Unsafe core JAR entry".into());
        }
        if entry.is_dir() {
            continue;
        }
        let read = std::io::copy(
            &mut std::io::Read::by_ref(&mut entry).take(512 * 1024 * 1024 + 1),
            &mut std::io::sink(),
        )
        .map_err(|_| "Core JAR checksum/stream failed")?;
        total = total.checked_add(read).ok_or("Core JAR size overflow")?;
        if total > 512 * 1024 * 1024 {
            return Err("Core JAR expanded size exceeds limit".into());
        }
    }
    Ok(())
}
pub fn inspect(settings: &Settings, id: &str) -> Result<Current, String> {
    #[cfg(target_os = "linux")]
    {
        linux::inspect(settings, id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (settings, id);
        Err("Core changes currently require Linux".into())
    }
}
pub fn check_start(settings: &Settings, id: &str, meta: &ServerMeta) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::check_start(settings, id, meta)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (settings, id);
        if meta.jar.starts_with(PREFIX) {
            Err("This runtime generation requires Linux verification".into())
        } else {
            Ok(())
        }
    }
}
pub async fn apply(
    pm: ProcessManager,
    settings: Settings,
    plan: Plan,
    fetch: Arc<dyn Fetch>,
    cancel: Arc<AtomicBool>,
    faults: Arc<dyn Faults>,
) -> Result<Outcome, String> {
    // Caller cancellation cannot release a worker's reservation/commit guard.
    tokio::spawn(async move {
        #[cfg(target_os="linux")] {
            let lease=runtime::reserve(&pm,&settings,&plan.id,true).await?;
            let target=linux::Target::open(&settings,&plan.id)?;
            if lease.directory()!=&target.identity {return Err("Core target identity changed".into());}
            let (raw,old,previous)=linux::baseline(&target,&plan,&pm)?;
            faults.at(Phase::Read)?;cancelled(&cancel)?;
            let artifact=if plan.restore {
                let (name,_,before)=linux::receipt(&target,&old)?;
                if before.core!=plan.target || before.mc_version!=plan.mc {return Err("Previous runtime does not match the restoration target".into());}
                Artifact{bytes:target.read(&format!("{name}/previous.jar"),MAX_JAR)?,source:before.source_url}
            } else {tokio::select! {
                result=fetch.fetch(plan.target.clone(),plan.mc.clone(),cancel.clone())=>result?,
                _=crate::services::lifecycle::cancelled(&pm.quitting)=>return Err("Application is shutting down".into()),
                _=crate::services::lifecycle::cancelled(&cancel)=>return Err("Core change cancelled".into())
            }};
            tokio::task::spawn_blocking(move ||linux::commit(target,plan,pm,raw,old,previous,artifact,cancel,faults,lease)).await.map_err(|e|e.to_string())?
        }
        #[cfg(not(target_os="linux"))] {let _=(pm,settings,plan,fetch,cancel,faults);Err("Core changes currently require Linux".into())}
    }).await.map_err(|e|e.to_string())?
}

#[cfg(all(test, target_os = "linux"))]
mod capability_tests {
    use super::*;
    #[test]
    fn inspected_capability_pins_unlinked_parent_and_leaf_until_last_plan_drops() {
        use std::os::unix::fs::MetadataExt;
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("servers");
        let leaf = parent.join("alpha");
        std::fs::create_dir_all(&leaf).unwrap();
        let raw=serde_json::to_vec(&serde_json::json!({"id":"alpha","name":"fixture","core":"paper","mc_version":"1.21.1","java":21,"jar":"original.jar","min_ram":512,"max_ram":2048,"created_at":"fixture","is_proxy":false})).unwrap();
        std::fs::write(leaf.join("server.json"), &raw).unwrap();
        let settings = Settings {
            servers_dir: parent.to_string_lossy().into(),
            ..Default::default()
        };
        let current = inspect(&settings, "alpha").unwrap();
        let weak = Arc::downgrade(&current.identity.directory);
        let plan = Plan {
            id: "alpha".into(),
            expected: current.expected.clone(),
            identity: current.identity.clone(),
            ticket: Default::default(),
            epoch: 0,
            target: "purpur".into(),
            mc: "1.21.1".into(),
            restore: false,
        };
        drop(current);
        // Only owned temp fixtures; no allocator tricks or inode-reuse loop.
        std::fs::remove_file(leaf.join("server.json")).unwrap();
        std::fs::remove_dir(&leaf).unwrap();
        std::fs::remove_dir(&parent).unwrap();
        assert_eq!(
            plan.identity.directory.handle().metadata().unwrap().nlink(),
            0
        );
        assert_eq!(
            plan.identity
                .directory
                .parent_handle()
                .metadata()
                .unwrap()
                .nlink(),
            0
        );
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(leaf.join("server.json"), raw).unwrap();
        let replacement = linux::Target::open(&settings, "alpha").unwrap();
        assert!(linux::baseline(&replacement, &plan, &ProcessManager::default()).is_err());
        let retained = plan.clone();
        drop(plan);
        assert!(
            weak.upgrade().is_some(),
            "worker/clone still holds actual descriptors"
        );
        drop(retained);
        assert!(
            weak.upgrade().is_none(),
            "capability releases only after last owner"
        );
    }
}
