use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};

use crate::services::events::{ConsoleScope, EventSink, SharedSink};
use crate::services::server::manager::ServerMeta;
use crate::services::settings::Settings;
use crate::services::utils::RingBuffer;

// Experimental test-only prototype, not production lifecycle protection.
// Keep Restart disabled until native ownership and every ingress are migrated.
#[cfg(all(test, target_os = "linux"))]
mod intent;

pub type RunningMap = Arc<tokio::sync::Mutex<HashMap<String, RunningServer>>>;
pub type PlayersCache = Arc<tokio::sync::Mutex<HashMap<String, (Vec<String>, i32)>>>;
pub type ConsoleBuffers = Arc<std::sync::Mutex<HashMap<String, Arc<std::sync::Mutex<RingBuffer>>>>>;
pub type PlayerSessions = Arc<tokio::sync::Mutex<HashMap<String, (Instant, std::path::PathBuf)>>>;
pub type ConsoleSessions = Arc<std::sync::Mutex<HashMap<String, ConsoleSession>>>;
pub type LifecycleEntry = (Instant, std::path::PathBuf, String);
pub type LifecycleEntries = Arc<std::sync::Mutex<HashMap<String, LifecycleEntry>>>;
pub struct ConsoleSession {
    scope: ConsoleScope,
    buffer: Arc<std::sync::Mutex<RingBuffer>>,
    readers: usize,
}

#[derive(Clone, Default)]
pub struct ProcessManager {
    /// Shared with CoreState; checked under configuration admission and again
    /// after Java discovery. Shutdown takes the same admission barrier.
    pub quitting: Arc<AtomicBool>,
    pub directory_epoch: Arc<AtomicU64>,
    pub notification_policy: Option<crate::services::notify::Policy>,
    pub lifecycle: LifecycleEntries,
    pub expected_stops: Arc<std::sync::Mutex<std::collections::HashSet<(String, Instant)>>>,
    pub running: RunningMap,
    /// Serializes starts against settings directory changes. A start holding
    /// an old Settings snapshot must not spawn into an abandoned directory.
    pub configuration: Arc<tokio::sync::Mutex<Option<std::path::PathBuf>>>,
    /// Short admission under configuration, long work per server only.
    pub operations: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// Retain bounded console tails after stop, independently of the child lock.
    pub consoles: ConsoleBuffers,
    /// Short player-publication boundary, independent of child/stdin waits.
    /// Lock order: running -> player_sessions -> players. Readers never lock
    /// running: Stop must be able to wait for a child while both pipes drain.
    pub player_sessions: PlayerSessions,
    /// Retained after Stop/exit until replacement/root change; never held
    /// across an await or acquired by a pipe reader through `running`.
    pub console_sessions: ConsoleSessions,
}

impl ProcessManager {
    pub fn check_admission(&self) -> Result<(), String> {
        if self.quitting.load(Ordering::Acquire) {
            Err("Application is shutting down".into())
        } else {
            Ok(())
        }
    }
    /// Called while retiring the instance under `running`, before a new Start
    /// can replace its id-keyed payload. Delivery must happen after unlocking.
    fn detach_lifecycle(&self, id: &str, session: Instant) -> Option<LifecycleEntry> {
        let mut entries = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.get(id).is_some_and(|(s, _, _)| *s == session) {
            entries.remove(id)
        } else {
            None
        }
    }
    fn notify_retired(&self, entry: Option<LifecycleEntry>, event: crate::services::notify::Event) {
        if let (Some((_, root, name)), Some(policy)) = (entry, &self.notification_policy) {
            policy.submit(&root, &name, event);
        }
    }
    fn activate_console(
        &self,
        id: &str,
        root: std::path::PathBuf,
        session: Instant,
        buffer: Arc<std::sync::Mutex<RingBuffer>>,
        readers: usize,
    ) {
        let mut sessions = self
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut consoles = self
            .consoles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = sessions.remove(id) {
            old.scope.invalidate();
        }
        consoles.insert(id.into(), buffer.clone());
        sessions.insert(
            id.into(),
            ConsoleSession {
                scope: ConsoleScope::new(id, root, session),
                buffer,
                readers,
            },
        );
    }
    pub fn invalidate_consoles(&self) {
        let mut sessions = self
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, old) in sessions.drain() {
            old.scope.invalidate();
        }
        self.consoles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    pub fn forget_console(&self, id: &str) {
        let mut sessions = self
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = sessions.remove(id) {
            old.scope.invalidate();
        }
        self.consoles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id);
    }
    fn publish_console(
        &self,
        id: &str,
        root: &Path,
        session: Instant,
        buffer: &Arc<std::sync::Mutex<RingBuffer>>,
        line: String,
        sink: &dyn EventSink,
    ) {
        let sessions = self
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = sessions.get(id).filter(|s| {
            s.scope.session == session && s.scope.root == root && Arc::ptr_eq(&s.buffer, buffer)
        }) {
            if let Ok(mut buffer) = buffer.lock() {
                let sequence = buffer.push(line.clone());
                sink.console_scoped(id, sequence, line, current.scope.clone());
            }
        }
    }
    fn finish_console(
        &self,
        id: &str,
        root: &Path,
        session: Instant,
        buffer: &Arc<std::sync::Mutex<RingBuffer>>,
        sink: &dyn EventSink,
    ) {
        let mut sessions = self
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = sessions.get_mut(id).filter(|s| {
            s.scope.session == session && s.scope.root == root && Arc::ptr_eq(&s.buffer, buffer)
        }) {
            if current.readers == 0 {
                return;
            }
            current.readers -= 1;
            if current.readers == 0 {
                if let Ok(mut buffer) = buffer.lock() {
                    let line = "\u{001b}[2J-- EOF --".to_string();
                    let sequence = buffer.push(line.clone());
                    sink.console_scoped(id, sequence, line, current.scope.clone());
                }
            }
        }
    }
    async fn activate_players(
        &self,
        id: &str,
        root: std::path::PathBuf,
        session: Instant,
        players: &PlayersCache,
    ) {
        let mut sessions = self.player_sessions.lock().await;
        players.lock().await.remove(id);
        sessions.insert(id.into(), (session, root));
    }
    async fn retire_players(&self, id: &str, session: Instant) {
        let mut sessions = self.player_sessions.lock().await;
        if sessions
            .get(id)
            .is_some_and(|(current, _)| *current == session)
        {
            sessions.remove(id);
        }
    }
    pub fn busy(&self, id: &str) -> bool {
        self.operations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(id)
    }
    pub fn has_operations(&self) -> bool {
        !self
            .operations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }
}

#[derive(Clone)]
pub struct RunningServer {
    pub pid: u32,
    /// Short try_wait/start_kill access only. Never hold this guard while
    /// waiting for exit, the map, an EventSink, or stdin IO.
    pub child: Arc<tokio::sync::Mutex<Child>>,
    pub stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    /// Sticky explicit Stop/Kill intent, distinct from a failed console write.
    pub stop_requested: Arc<AtomicBool>,
    pub console: Arc<std::sync::Mutex<RingBuffer>>,
    pub started_at: Instant,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct StatusInfo {
    pub state: String,
    pub pid: Option<u32>,
    pub uptime_secs: Option<u64>,
}

/// Everything the watchdog needs to bring a crashed server back up.
pub struct RestartContext {
    pub settings: Settings,
    pub meta: ServerMeta,
    pub pm: ProcessManager,
    pub system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    pub players: PlayersCache,
    /// Sink + ui visibility for the restarted process (tasks outlive the call).
    pub sink: SharedSink,
    pub ui_visible: Arc<AtomicBool>,
}

/// A crashed instance's right to restart, not an unconditional future Start.
/// Validate under configuration admission and after Java discovery as well.
struct RestartTicket {
    session: Instant,
    root: std::path::PathBuf,
    epoch: u64,
}
fn check_restart_ticket(
    pm: &ProcessManager,
    settings: &Settings,
    id: &str,
    ticket: &RestartTicket,
) -> Result<(), String> {
    let current = pm.directory_epoch.load(Ordering::Acquire) == ticket.epoch
        && settings
            .server_folder(id)
            .canonicalize()
            .is_ok_and(|root| root == ticket.root)
        && pm
            .console_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .is_some_and(|s| {
                s.scope.session == ticket.session
                    && s.scope.root == ticket.root
                    && s.scope.is_current_for(id)
            });
    if current {
        Ok(())
    } else {
        Err("Watchdog instance was superseded".into())
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_console_reader<R>(
    sink: SharedSink,
    id: String,
    reader: R,
    console: Arc<std::sync::Mutex<RingBuffer>>,
    players: PlayersCache,
    is_proxy: bool,
    root: std::path::PathBuf,
    session: Instant,
    pm: ProcessManager,
) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    let scope = pm
        .console_sessions
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&id)
        .filter(|s| {
            s.scope.session == session && s.scope.root == root && Arc::ptr_eq(&s.buffer, &console)
        })
        .map(|s| s.scope.clone());
    tokio::spawn(async move {
        let Some(scope) = scope else {
            return;
        };
        let mut lines = BufReader::new(reader).lines();
        loop {
            let next =
                tokio::select! {biased;_=scope.superseded()=>break,next=lines.next_line()=>next};
            match next {
                Ok(Some(line)) => {
                    pm.publish_console(&id, &root, session, &console, line.clone(), sink.as_ref());
                    let sessions = pm.player_sessions.lock().await;
                    if !sessions.get(&id).is_some_and(|(current, current_root)| {
                        *current == session && current_root == &root
                    }) {
                        continue;
                    }
                    if let Some((names, max)) = crate::services::server::players::update_from_line(
                        &players, &id, &line, is_proxy,
                    )
                    .await
                    {
                        sink.players_scoped(&id, names, max, root.clone(), session);
                    }
                }
                _ => {
                    // Last pipe emits exactly one EOF, after both tails. Live
                    // players may already be retired; current console is not.
                    pm.finish_console(&id, &root, session, &console, sink.as_ref());
                    break;
                }
            }
        }
    })
}

/// Watches a server process and emits its exit. When the process dies on its
/// own (not via [`stop`]/[`kill`], which mark this session expected) the
/// exit counts as a crash: the UI is told, and — if the server opted in — the
/// process is brought back up after a short delay.
fn spawn_monitor(
    sink: SharedSink,
    id: String,
    pm: ProcessManager,
    restart_ctx: RestartContext,
    session: Instant,
) {
    let epoch = pm.directory_epoch.load(Ordering::Acquire);
    let ticket = pm
        .console_sessions
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&id)
        .filter(|s| s.scope.session == session)
        .map(|s| RestartTicket {
            session,
            root: s.scope.root.clone(),
            epoch,
        });
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            interval.tick().await;
            let Some(srv) = instance(&pm, &id, Some(session)).await else {
                break;
            };
            let result = srv.child.lock().await.try_wait();
            match result {
                Ok(Some(status)) => {
                    let code = status.code().or_else(|| {
                        #[cfg(unix)]
                        {
                            use std::os::unix::process::ExitStatusExt;
                            status.signal()
                        }
                        #[cfg(not(unix))]
                        {
                            None
                        }
                    });
                    let Some((payload, expected)) = retire_instance(&pm, &id, &srv).await else {
                        break;
                    };
                    sink.status(&id, "stopped", code);
                    pm.notify_retired(
                        payload,
                        if expected {
                            crate::services::notify::Event::Stop
                        } else {
                            crate::services::notify::Event::Crash
                        },
                    );
                    if expected {
                        break;
                    }
                    sink.exit(&id, code);
                    let ctx = &restart_ctx;
                    // Re-read the meta: the user may have flipped the
                    // watchdog switch while the server was running.
                    {
                        let meta =
                            crate::services::server::manager::find_server(&ctx.settings, &id)
                                .unwrap_or_else(|_| ctx.meta.clone());
                        if meta.auto_restart_on_crash && !pm.quitting.load(Ordering::Acquire) {
                            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                            if pm.quitting.load(Ordering::Acquire)
                                || pm.directory_epoch.load(Ordering::Acquire) != epoch
                            {
                                break;
                            }
                            // A user may have already started/stopped a new
                            // instance during the delay. Its retained console
                            // session invalidates this old watchdog ticket even
                            // if the running map is empty again (ABA).
                            let current = pm
                                .console_sessions
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get(&id)
                                .is_some_and(|s| {
                                    s.scope.session == session && s.scope.is_current_for(&id)
                                });
                            if !current {
                                break;
                            }
                            let st = pm
                                .notification_policy
                                .as_ref()
                                .map(|p| {
                                    p.settings
                                        .read()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .clone()
                                })
                                .unwrap_or_else(|| ctx.settings.clone());
                            let fresh = crate::services::server::manager::find_server(&st, &id)
                                .unwrap_or(meta.clone());
                            if !fresh.auto_restart_on_crash {
                                break;
                            }
                            if st.servers_dir() != ctx.settings.servers_dir() {
                                break;
                            }
                            eprintln!("[watchdog] restarting {id} after crash");
                            let Some(ticket) = ticket.as_ref() else { break };
                            if let Err(e) = start_admitted(
                                ctx.sink.clone(),
                                ctx.ui_visible.clone(),
                                &ctx.pm,
                                ctx.system.clone(),
                                &st,
                                &fresh,
                                ctx.players.clone(),
                                Some(ticket),
                                None,
                            )
                            .await
                            {
                                eprintln!("[watchdog] restart of {id} failed: {e}");
                            }
                        }
                    }
                    break;
                }
                Err(_) => break,
                Ok(None) => {}
            }
        }
    });
}

fn spawn_metrics(
    sink: SharedSink,
    id: String,
    pid: u32,
    pm: ProcessManager,
    system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    ui_visible: Arc<AtomicBool>,
) {
    tokio::spawn(async move {
        loop {
            if pm.quitting.load(Ordering::Acquire) {
                break;
            }
            {
                let guard = pm.running.lock().await;
                if !guard.contains_key(&id) {
                    break;
                }
            }
            // When the window is hidden (trayed out) nobody is watching the
            // charts, so poll far less often to save CPU.
            let hidden = !ui_visible.load(std::sync::atomic::Ordering::Relaxed);
            if hidden {
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                continue;
            }
            let mut sys = system.lock().await;
            // Targeted refresh only: refresh_all() also walks disks/networks
            // every tick, which is wasted work for a couple of counters.
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let proc_pid = sysinfo::Pid::from_u32(pid);
            // The java process was started AFTER the System snapshot was
            // created, so it is not in the process list yet — refresh it
            // explicitly every tick or sys.process(pid) stays None forever
            // (and the UI shows "—" for CPU/RAM).
            let _ = sys.refresh_process(proc_pid);
            let (proc_cpu, proc_mem) = match sys.process(proc_pid) {
                Some(p) => (Some(p.cpu_usage()), Some(p.memory())),
                None => (None, None),
            };
            sink.metrics(crate::services::server::metrics::ServerMetrics {
                id: id.clone(),
                cpu_percent: proc_cpu,
                mem_bytes: proc_mem,
                system_cpu_percent: sys.global_cpu_info().cpu_usage(),
                system_mem_used: sys.used_memory(),
                system_mem_total: sys.total_memory(),
            });
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

/// Builds the java command-line for a server.
pub(crate) fn java_command(
    java: &Path,
    meta: &ServerMeta,
    server_dir: &Path,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(java);
    crate::services::utils::console::hide_console(&mut cmd);
    cmd.arg(format!("-Xms{}M", meta.min_ram))
        .arg(format!("-Xmx{}M", meta.max_ram));
    cmd.args(crate::services::server::jvm::extra_args(meta));
    cmd.args(crate::services::server::jvm::runtime_args(meta, server_dir));
    if meta.jar.ends_with("unix_args.txt") {
        // Modern Forge/NeoForge: launch via the installer's @args file
        // (java @libraries/<core>/<ver>/unix_args.txt) instead of -jar.
        cmd.arg(format!("@{}", server_dir.join(&meta.jar).display()))
            .arg("nogui");
    } else {
        cmd.arg("-jar").arg(server_dir.join(&meta.jar)).arg("nogui");
    }
    cmd.current_dir(server_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    cmd
}

/// Starts a server process. The sink (owned — background tasks outlive this
/// call) receives the console/players/status/metrics events; `ui_visible`
/// throttles the metrics poller while the window is hidden.
pub async fn start(
    sink: SharedSink,
    ui_visible: Arc<AtomicBool>,
    pm: &ProcessManager,
    system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    settings: &Settings,
    meta: &ServerMeta,
    players_cache: PlayersCache,
) -> Result<(), String> {
    start_admitted(
        sink,
        ui_visible,
        pm,
        system,
        settings,
        meta,
        players_cache,
        None,
        None,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
async fn start_admitted(
    sink: SharedSink,
    ui_visible: Arc<AtomicBool>,
    pm: &ProcessManager,
    system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    settings: &Settings,
    meta: &ServerMeta,
    players_cache: PlayersCache,
    restart: Option<&RestartTicket>,
    reservation: Option<&super::runtime::Reservation>,
) -> Result<(), String> {
    let configuration = pm.configuration.lock().await;
    pm.check_admission()?;
    super::runtime::valid_id(&meta.id)?;
    if let Some(ticket) = restart {
        check_restart_ticket(pm, settings, &meta.id, ticket)?;
    }
    if let Some(lease) = reservation {
        if !lease.authorizes_control(pm, &meta.id) {
            return Err("Invalid server operation reservation".into());
        }
        lease.directory().recheck(settings, &meta.id)?;
    }
    if pm.busy(&meta.id) && reservation.is_none() {
        return Err("Server configuration is being changed; retry when finished".into());
    }
    if configuration
        .as_ref()
        .is_some_and(|dir| *dir != settings.servers_dir())
    {
        return Err("Settings changed; retry starting the server".into());
    }
    {
        let guard = pm.running.lock().await;
        if guard.contains_key(&meta.id) {
            return Err("server is already running".into());
        }
    }

    // A card/scheduler may have captured metadata before a version/Java save.
    let requested_id = &meta.id;
    let fresh = super::manager::find_server(settings, requested_id)?;
    if fresh.id != *requested_id {
        return Err("Server metadata ID does not match requested server".into());
    }
    let meta = &fresh;
    super::core_change::check_start(settings, requested_id, meta)?;
    if restart.is_some() && !meta.auto_restart_on_crash {
        return Err("Watchdog was disabled".into());
    }
    let server_dir = settings.server_folder(requested_id);
    let jar = server_dir.join(&meta.jar);
    if !jar.exists() {
        return Err(format!("server jar not found: {}", jar.display()));
    }
    let java =
        crate::services::server::java::server_java(settings, meta.java_path.as_deref(), meta.java)
            .await?;

    pm.check_admission()?;
    if let Some(lease) = reservation {
        lease.directory().recheck(settings, &meta.id)?;
    }
    if let Some(ticket) = restart {
        check_restart_ticket(pm, settings, &meta.id, ticket)?;
        let current = super::manager::find_server(settings, &meta.id)?;
        if current.id != meta.id || !current.auto_restart_on_crash {
            return Err("Watchdog was disabled or target changed".into());
        }
    }

    let mut cmd = java_command(&java, meta, &server_dir);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to start java: {e}"))?;
    let pid = child.id().unwrap_or(0);
    let stdin = child.stdin.take().ok_or("could not take stdin")?;
    let stdout = child.stdout.take().ok_or("could not take stdout")?;
    let stderr = child.stderr.take().ok_or("could not take stderr")?;

    let console = Arc::new(std::sync::Mutex::new(RingBuffer::new(
        settings.console_max_lines.min(8000),
    )));
    let session = Instant::now();
    pm.lifecycle
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            meta.id.clone(),
            (session, settings.servers_dir(), meta.name.clone()),
        );
    let running = RunningServer {
        pid,
        child: Arc::new(tokio::sync::Mutex::new(child)),
        stdin: Arc::new(tokio::sync::Mutex::new(Some(stdin))),
        stop_requested: Arc::new(AtomicBool::new(false)),
        console: console.clone(),
        started_at: session,
    };
    let player_root = server_dir
        .canonicalize()
        .unwrap_or_else(|_| server_dir.clone());
    {
        let mut current = pm.running.lock().await;
        pm.activate_players(&meta.id, player_root.clone(), session, &players_cache)
            .await;
        pm.activate_console(&meta.id, player_root.clone(), session, console.clone(), 2);
        current.insert(meta.id.clone(), running);
    }

    let pm2 = pm.clone();
    let pm3 = pm.clone();
    let restart_ctx = RestartContext {
        settings: settings.clone(),
        meta: meta.clone(),
        pm: pm.clone(),
        system: system.clone(),
        players: players_cache.clone(),
        sink: sink.clone(),
        ui_visible: ui_visible.clone(),
    };
    let _stdout = spawn_console_reader(
        sink.clone(),
        meta.id.clone(),
        stdout,
        console.clone(),
        players_cache.clone(),
        meta.is_proxy(),
        player_root.clone(),
        session,
        pm.clone(),
    );
    let _stderr = spawn_console_reader(
        sink.clone(),
        meta.id.clone(),
        stderr,
        console,
        players_cache.clone(),
        meta.is_proxy(),
        player_root,
        session,
        pm.clone(),
    );
    spawn_monitor(sink.clone(), meta.id.clone(), pm2, restart_ctx, session);
    spawn_metrics(sink.clone(), meta.id.clone(), pid, pm3, system, ui_visible);

    sink.status(&meta.id, "running", None);
    if let Some(policy) = &pm.notification_policy {
        policy.submit(
            &settings.servers_dir(),
            &meta.name,
            crate::services::notify::Event::Start,
        );
    }
    Ok(())
}

pub async fn stop(sink: &dyn EventSink, pm: &ProcessManager, id: &str) -> Result<(), String> {
    stop_instance(sink, pm, id).await
}
async fn stop_instance(sink: &dyn EventSink, pm: &ProcessManager, id: &str) -> Result<(), String> {
    stop_expected(sink, pm, id, None).await
}
async fn stop_expected(
    sink: &dyn EventSink,
    pm: &ProcessManager,
    id: &str,
    expected: Option<Instant>,
) -> Result<(), String> {
    let Some(srv) = request_stop(pm, id, expected).await else {
        if expected.is_some() {
            return Err("Server instance changed; request status again".into());
        }
        return Ok(());
    };
    sink.status(id, "stopping", None);
    // Owned IO survives caller cancellation; the original monitor still owns
    // eventual retirement/publication if this caller goes away. Map membership
    // remains until reap, so admission and directory guards continue to work.
    let work = srv.clone();
    let exited = tokio::spawn(async move {
        write_stop(&work).await;
        terminate(&work, std::time::Duration::from_secs(30), false).await
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some((payload, _)) = retire_instance(pm, id, &srv).await {
        sink.status(id, "stopped", exited.code());
        pm.notify_retired(payload, crate::services::notify::Event::Stop);
    }
    Ok(())
}

/// Local CLI is another frontend, not another process manager. The exact
/// directory lease excludes Start/watchdog/configuration/delete/root switches.
/// Stop is generation-bound, never an id-only command against a replacement.
/// There is intentionally NO Restart variant: reservations alone cannot order
/// it against a later GUI Stop/Kill through Java discovery and spawn publication.
/// Existing stop/reap/escalation and start admission remain authoritative.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
pub(crate) enum ControlAction {
    Start,
    Stop,
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn control_reserved(
    sink: SharedSink,
    ui_visible: Arc<AtomicBool>,
    pm: &ProcessManager,
    system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    settings: &Settings,
    id: &str,
    players: PlayersCache,
    lease: super::runtime::Reservation,
    action: ControlAction,
) -> Result<(), String> {
    pm.check_admission()?;
    if !lease.authorizes_control(pm, id) {
        return Err("Invalid server operation reservation".into());
    }
    lease.directory().recheck(settings, id)?;
    let meta = lease
        .directory()
        .delete_meta()?
        .ok_or("Cannot read server metadata")?;
    if meta.id != id {
        return Err("Server metadata ID does not match requested server".into());
    }
    let current = instance(pm, id, None).await;
    match action {
        ControlAction::Start if current.is_some() => {
            return Err("Server is already running or stopping".into())
        }
        ControlAction::Stop => {
            let current = current.ok_or("Server is not running")?;
            if current.stop_requested.load(Ordering::Acquire) {
                return Err("Server is already stopping".into());
            }
            stop_expected(sink.as_ref(), pm, id, Some(current.started_at)).await?;
        }
        ControlAction::Start => {}
    }
    if !matches!(action, ControlAction::Stop) {
        pm.check_admission()?;
        start_admitted(
            sink,
            ui_visible,
            pm,
            system,
            settings,
            &meta,
            players,
            None,
            Some(&lease),
        )
        .await?;
    }
    Ok(())
}

async fn instance(
    pm: &ProcessManager,
    id: &str,
    expected: Option<Instant>,
) -> Option<RunningServer> {
    pm.running
        .lock()
        .await
        .get(id)
        .filter(|s| expected.is_none_or(|e| e == s.started_at))
        .cloned()
}

/// All global locks are brief metadata boundaries. No map -> IO lock order.
async fn request_stop(
    pm: &ProcessManager,
    id: &str,
    expected: Option<Instant>,
) -> Option<RunningServer> {
    let running = pm.running.lock().await;
    let srv = running
        .get(id)
        .filter(|s| expected.is_none_or(|e| e == s.started_at))?
        .clone();
    srv.stop_requested.store(true, Ordering::Release);
    pm.expected_stops
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((id.into(), srv.started_at));
    Some(srv)
}

/// Exactly one of Stop/Kill/monitor detaches the payload/removes this session.
/// Retiring player publications is session-checked and done BEFORE taking the
/// map, never while holding it across pipe-reader/sink work. ABA replacements
/// retain their metadata, players, expected-stop intent and lifecycle payload.
async fn retire_instance(
    pm: &ProcessManager,
    id: &str,
    srv: &RunningServer,
) -> Option<(Option<LifecycleEntry>, bool)> {
    pm.retire_players(id, srv.started_at).await;
    let mut running = pm.running.lock().await;
    if !running
        .get(id)
        .is_some_and(|s| s.started_at == srv.started_at && Arc::ptr_eq(&s.child, &srv.child))
    {
        return None;
    }
    let payload = pm.detach_lifecycle(id, srv.started_at);
    let expected = pm
        .expected_stops
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(id.into(), srv.started_at))
        || pm.quitting.load(Ordering::Acquire);
    running.remove(id);
    Some((payload, expected))
}

async fn wait_exit(
    srv: &RunningServer,
    budget: std::time::Duration,
) -> Option<std::process::ExitStatus> {
    tokio::time::timeout(budget, async {
        loop {
            if let Some(status) = srv.child.lock().await.try_wait().ok()? {
                return Some(status);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .ok()
    .flatten()
}

async fn terminate(
    srv: &RunningServer,
    budget: std::time::Duration,
    force: bool,
) -> Result<std::process::ExitStatus, String> {
    if !force {
        if let Some(status) = wait_exit(srv, budget).await {
            return Ok(status);
        }
    }
    let _ = srv.child.lock().await.start_kill();
    wait_exit(srv, std::time::Duration::from_secs(10))
        .await
        .ok_or_else(|| "Server has not exited after termination request".into())
}

async fn write_stop(srv: &RunningServer) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        if let Some(stdin) = srv.stdin.lock().await.as_mut() {
            let _ = stdin.write_all(b"stop\n").await;
            let _ = stdin.flush().await;
        }
    })
    .await;
}

/// Gracefully stops every running server: sends `stop` to all of them, waits a
/// generous budget for a clean shutdown, then hard-kills any that linger.
pub async fn stop_all(sink: &dyn EventSink, pm: &ProcessManager) {
    let targets: Vec<(String, RunningServer)> = {
        let guard = pm.running.lock().await;
        let mut expected = pm
            .expected_stops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let targets = guard
            .iter()
            .map(|(id, s)| {
                s.stop_requested.store(true, Ordering::Release);
                (id.clone(), s.clone())
            })
            .collect::<Vec<_>>();
        expected.extend(targets.iter().map(|(id, s)| (id.clone(), s.started_at)));
        targets
    };
    // Mark every observed instance expected BEFORE sending any command. Give
    // all children their stop request before awaiting the first one; a shared
    // grace deadline avoids N × 30s shutdowns. An ABA instance is never touched.
    for (id, _) in &targets {
        sink.status(id, "stopping", None);
    }
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let work = targets.clone();
    // One owned shutdown batch: cancellation cannot strand a child between the
    // request phase and bounded wait/kill escalation. Readers/monitor remain
    // independent and may win retirement while this task finishes reaping.
    let task = tokio::spawn(async move {
        futures_util::future::join_all(work.iter().map(|(_, srv)| write_stop(srv))).await;
        futures_util::future::join_all(work.iter().map(|(_, srv)| {
            terminate(
                srv,
                deadline.saturating_duration_since(Instant::now()),
                false,
            )
        }))
        .await
    });
    if let Ok(results) = task.await {
        for ((id, srv), result) in targets.iter().zip(results) {
            if let Ok(exited) = result {
                if let Some((payload, _)) = retire_instance(pm, id, srv).await {
                    sink.status(id, "stopped", exited.code());
                    pm.notify_retired(payload, crate::services::notify::Event::Stop);
                }
            }
        }
    }
}

pub async fn kill(sink: &dyn EventSink, pm: &ProcessManager, id: &str) -> Result<(), String> {
    let Some(srv) = request_stop(pm, id, None).await else {
        return Ok(());
    };
    sink.status(id, "stopping", None);
    let work = srv.clone();
    let exited =
        tokio::spawn(async move { terminate(&work, std::time::Duration::ZERO, true).await })
            .await
            .map_err(|e| e.to_string())??;
    if let Some((payload, _)) = retire_instance(pm, id, &srv).await {
        sink.status(id, "stopped", exited.code());
        pm.notify_retired(payload, crate::services::notify::Event::Stop);
    }
    Ok(())
}

pub async fn send_input(pm: &ProcessManager, id: &str, line: &str) -> Result<(), String> {
    send_input_session(pm, id, line, None).await
}

/// Admit input only to the instance observed by the caller. The comparison
/// and write use the same instance-owned stdin; revalidate after its short map
/// lookup. No running/configuration lock is held during pipe IO.
pub async fn send_input_session(
    pm: &ProcessManager,
    id: &str,
    line: &str,
    session: Option<std::time::Instant>,
) -> Result<(), String> {
    pm.check_admission()?;
    if line.contains(['\r', '\n', '\0']) {
        return Err("Commands must be a single line".into());
    }
    // server consoles (vanilla/paper/proxy) accept commands without a leading `/`
    let line = line.trim().trim_start_matches('/').trim();
    if line.is_empty() {
        return Ok(());
    }
    let srv = instance(pm, id, None)
        .await
        .ok_or("server is not running")?;
    if session.is_some_and(|s| s != srv.started_at) {
        return Err("Server instance changed; refresh Players".into());
    }
    let expected_stop = matches!(line, "stop" | "end");
    let session = srv.started_at;
    let pm = pm.clone();
    let id = id.to_string();
    let line = line.to_string();
    // Keep the bounded pipe write/expected-stop rollback owned if a UI command
    // task is cancelled. Child/stdin ownership stays with the tracked instance.
    tokio::spawn(async move {
        let started = Instant::now();
        let budget = std::time::Duration::from_secs(2);
        // No acquisition/admission failure owns an intent to roll back. Keep
        // this per-instance guard through write AND rollback: a later successful
        // console writer cannot race cleanup after the failed write times out.
        let mut pipe = tokio::time::timeout(budget, srv.stdin.lock())
            .await
            .map_err(|_| "write timed out".to_string())?;
        let stdin = pipe.as_mut().ok_or("stdin unavailable")?;
        let owned_intent = tokio::time::timeout(budget.saturating_sub(started.elapsed()), async {
            let running = pm.running.lock().await;
            if !running
                .get(&id)
                .is_some_and(|s| s.started_at == session && Arc::ptr_eq(&s.child, &srv.child))
            {
                return Err("Server instance changed; refresh Players".into());
            }
            Ok::<_, String>(
                expected_stop && {
                    pm.expected_stops
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert((id.clone(), session))
                },
            )
        })
        .await
        .map_err(|_| "write timed out".to_string())??;
        let res = tokio::time::timeout(budget.saturating_sub(started.elapsed()), async {
            stdin
                .write_all(format!("{line}\n").as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            stdin.flush().await.map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| "write timed out".to_string())
        .and_then(|r| r);
        if owned_intent && res.is_err() {
            let mut expected = pm
                .expected_stops
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !srv.stop_requested.load(Ordering::Acquire) {
                expected.remove(&(id, session));
            }
        }
        // Explicit drop documents serialization of console intent ownership;
        // global running/expected locks are never held across the actual IO.
        drop(pipe);
        res
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn status(pm: &ProcessManager, id: &str) -> StatusInfo {
    let guard = pm.running.lock().await;
    match guard.get(id) {
        Some(srv) => StatusInfo {
            state: if pm
                .expected_stops
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&(id.into(), srv.started_at))
            {
                "stopping"
            } else {
                "running"
            }
            .into(),
            pid: Some(srv.pid),
            uptime_secs: Some(srv.started_at.elapsed().as_secs()),
        },
        None => StatusInfo::default(),
    }
}

pub async fn console_tail(pm: &ProcessManager, id: &str) -> Vec<String> {
    console_snapshot(pm, id, false)
        .lines
        .into_iter()
        .map(|(_, line)| line)
        .collect()
}

pub async fn clear_console(pm: &ProcessManager, id: &str) {
    console_snapshot(pm, id, true);
}

/// Single atomic boundary for clear/tail versus the stdout/stderr readers.
pub fn console_snapshot(
    pm: &ProcessManager,
    id: &str,
    clear: bool,
) -> crate::services::utils::ringbuffer::ConsoleSnapshot {
    // Establish even an empty snapshot under the map lock. Otherwise a start
    // could insert+emit between observing "missing" and allocating the empty
    // watermark, causing the first live record to be incorrectly discarded.
    let buffer = pm.consoles.lock().ok().map(|mut map| {
        map.entry(id.to_string())
            .or_insert_with(|| Arc::new(std::sync::Mutex::new(RingBuffer::new(8000))))
            .clone()
    });
    if let Some(buffer) = buffer {
        if let Ok(mut buffer) = buffer.lock() {
            if clear {
                buffer.clear();
            }
            return buffer.snapshot();
        }
    }
    crate::services::utils::ringbuffer::ConsoleSnapshot {
        watermark: crate::services::utils::ringbuffer::next_sequence(),
        lines: Vec::new(),
    }
}

#[cfg(all(test, unix))]
mod lifecycle_tests;
#[cfg(all(test, unix))]
mod reader_tests;
#[cfg(all(test, unix))]
mod review_tests;
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn send_reports_broken_pipe_and_ignores_blank_commands() {
        let pm = ProcessManager::default();
        assert!(send_input(&pm, "none", " /  ").await.is_ok());
        assert!(send_input(&pm, "none", "say hi").await.is_err());
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        child.wait().await.unwrap();
        pm.running.lock().await.insert(
            "closed".into(),
            RunningServer {
                pid: 0,
                child: Arc::new(tokio::sync::Mutex::new(child)),
                stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
                stop_requested: Arc::new(AtomicBool::new(false)),
                console: Arc::new(std::sync::Mutex::new(RingBuffer::new(8))),
                started_at: Instant::now(),
            },
        );
        assert!(send_input(&pm, "closed", "say hi").await.is_err());
        assert!(pm
            .running
            .lock()
            .await
            .get("closed")
            .unwrap()
            .stdin
            .lock()
            .await
            .is_some());
    }
    #[test]
    fn empty_snapshot_has_atomic_boundary_and_clear_advances_it() {
        let pm = ProcessManager::default();
        let before = console_snapshot(&pm, "new", false);
        let buffer = pm.consoles.lock().unwrap().get("new").unwrap().clone();
        let sequence = buffer.lock().unwrap().push("first".into());
        assert!(sequence > before.watermark);
        let after = console_snapshot(&pm, "new", true);
        assert!(after.watermark > sequence);
        assert!(after.lines.is_empty());
        assert_eq!(
            console_snapshot(&pm, "new", false).watermark,
            after.watermark
        );
    }
}
