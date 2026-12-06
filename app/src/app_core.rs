//! UI-agnostic application core.
//!
//! Everything that used to live behind the old desktop-shell app state and
//! its setup hook: the shared runtime state ([`CoreState`]) and the
//! background loops (scheduler, auto-backups, boot auto-start, graceful
//! shutdown). None of this knows about Slint — event delivery goes through
//! the [`crate::services::events::EventSink`] boundary, so the UI layer only
//! has to hand in a sink and an [`Arc<CoreState>`].

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::services::events::SharedSink;

/// Shared application state, handed to the background loops and (later) to
/// the Slint command layer. Identical to the pre-migration desktop-shell
/// state, minus the tray handle.
pub struct CoreState {
    pub process: crate::services::server::process::ProcessManager,
    pub settings: tokio::sync::Mutex<crate::services::settings::Settings>,
    /// Directory identity epoch, including A→B→A changes. UI completions can
    /// validate without holding an async settings guard across any UI call.
    pub directory_epoch: Arc<AtomicU64>,
    /// Reject scans/gear replies queued before inventory or display-name
    /// publication. Independent from root identity; consoles stay valid.
    pub servers_revision: AtomicU64,
    /// Installed with the displayed rows; this lock only protects memory, no IO.
    pub(crate) card_origins:
        std::sync::Mutex<HashMap<String, Arc<crate::services::server::runtime::ExactDirectory>>>,
    #[cfg(test)]
    pub(crate) refresh_delivery: TestDelivery,
    #[cfg(test)]
    pub(crate) gear_delivery: TestDelivery,
    #[cfg(test)]
    pub(crate) provision_delivery: TestDelivery,
    pub system: Arc<tokio::sync::Mutex<sysinfo::System>>,
    pub players: crate::services::server::process::PlayersCache,
    pub icons: tokio::sync::Mutex<HashMap<String, String>>,
    pub quitting: Arc<AtomicBool>,
    /// Set once the tray icon is actually running (restored in stage 6).
    /// Window close only hides to the tray when this is true — otherwise the
    /// app would become unreachable.
    pub tray_ok: Arc<AtomicBool>,
    /// Whether the main window is currently visible. When it is hidden
    /// (trayed out) the live metrics polling is throttled — nobody is looking
    /// at it.
    pub ui_visible: Arc<AtomicBool>,
    /// Snapshot updated only after persistence, never from UI previews.
    pub committed: Arc<std::sync::RwLock<crate::services::settings::Settings>>,
    pub notifications: crate::services::notify::Dispatcher,
    pub jobs: crate::services::lifecycle::Jobs,
    /// 0 idle, 1 stopping children, 2 waiting owned workers, 3 complete.
    pub shutdown_phase: AtomicU8,
    pub shutdown_signal: tokio::sync::watch::Sender<bool>,
}

impl CoreState {
    pub(crate) fn strict_server_icons(&self) -> bool {
        self.committed
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .require_64px_server_icons
    }
    /// Builds the state with freshly loaded `settings`.
    pub fn new(settings: crate::services::settings::Settings) -> Self {
        Self::with_notifications(settings, Default::default())
    }
    pub fn with_notifications(
        settings: crate::services::settings::Settings,
        notifications: crate::services::notify::Dispatcher,
    ) -> Self {
        let quitting = Arc::new(AtomicBool::new(false));
        let directory_epoch = Arc::new(AtomicU64::new(0));
        let committed = Arc::new(std::sync::RwLock::new(settings.clone()));
        Self {
            jobs: crate::services::lifecycle::Jobs::new(quitting.clone()),
            shutdown_phase: AtomicU8::new(0),
            shutdown_signal: tokio::sync::watch::channel(false).0,
            process: crate::services::server::process::ProcessManager {
                quitting: quitting.clone(),
                directory_epoch: directory_epoch.clone(),
                notification_policy: Some(crate::services::notify::Policy {
                    settings: committed.clone(),
                    dispatcher: notifications.clone(),
                }),
                configuration: Arc::new(tokio::sync::Mutex::new(Some(settings.servers_dir()))),
                ..Default::default()
            },
            settings: tokio::sync::Mutex::new(settings),
            directory_epoch,
            servers_revision: AtomicU64::new(0),
            card_origins: Default::default(),
            #[cfg(test)]
            refresh_delivery: Default::default(),
            #[cfg(test)]
            gear_delivery: Default::default(),
            #[cfg(test)]
            provision_delivery: Default::default(),
            system: Arc::new(tokio::sync::Mutex::new(sysinfo::System::new_all())),
            players: Default::default(),
            icons: Default::default(),
            quitting,
            tray_ok: Arc::new(AtomicBool::new(false)),
            ui_visible: Arc::new(AtomicBool::new(true)),
            committed,
            notifications,
        }
    }
    /// All quit paths share exactly one transition. Register/cancel and process
    /// admission recheck the same flag, so work cannot escape the snapshot.
    pub fn begin_quit(&self) -> bool {
        let first = self
            .quitting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        self.jobs.cancel_all();
        self.shutdown_signal.send_replace(true);
        first
    }
}

/// Per-core deterministic barriers at the real production delivery boundaries.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestDelivery(
    std::sync::Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    AtomicU64,
);
#[cfg(test)]
impl TestDelivery {
    pub(crate) fn completed(&self) -> u64 {
        self.1.load(Ordering::Acquire)
    }
    pub(crate) fn arm(
        &self,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (arrived, observed) = tokio::sync::oneshot::channel();
        let (release, wait) = tokio::sync::oneshot::channel();
        assert!(self.0.lock().unwrap().replace((arrived, wait)).is_none());
        (observed, release)
    }
    pub(crate) async fn wait(&self) {
        let gate = self.0.lock().unwrap().take();
        if let Some((arrived, wait)) = gate {
            let _ = arrived.send(());
            let _ = wait.await;
        }
        self.1.fetch_add(1, Ordering::AcqRel);
    }
}

/// Validated transaction, shared by all frontends. No core mutation until
/// the atomic settings replacement succeeds. Login startup is changed only
/// when explicitly edited, with rollback on a settings write failure.
pub async fn save_settings(
    core: &CoreState,
    path: std::path::PathBuf,
    autostart: Arc<dyn crate::services::autostart::Autostart>,
    draft: crate::services::settings::Settings,
    old_autostart: Option<bool>,
    desired_autostart: bool,
) -> Result<crate::services::settings::Settings, String> {
    let draft = draft.validated()?;
    let mut committed = core.settings.lock().await;
    let mut configuration = core.process.configuration.lock().await;
    core.process.check_admission()?;
    let running = core.process.running.lock().await;
    if draft.servers_dir != committed.servers_dir && !running.is_empty() {
        return Err("Stop all servers before changing the servers directory".into());
    }
    if draft.servers_dir != committed.servers_dir && core.process.has_operations() {
        return Err(
            "Wait for server configuration changes before changing the servers directory".into(),
        );
    }
    let next = draft.clone();
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(next.servers_dir()).map_err(|e| e.to_string())?;
        let change = old_autostart.is_some_and(|old| old != desired_autostart);
        if change {
            autostart.set_enabled(desired_autostart)?;
        }
        if let Err(error) = next.save_to(&path) {
            if let Some(old) = old_autostart.filter(|_| change) {
                if let Err(rollback) = autostart.set_enabled(old) {
                    return Err(format!(
                        "{error}; login startup rollback failed: {rollback}"
                    ));
                }
            }
            return Err(error);
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    *configuration = Some(draft.servers_dir());
    if committed.servers_dir != draft.servers_dir {
        core.process.invalidate_consoles();
        core.directory_epoch.fetch_add(1, Ordering::AcqRel);
    }
    *committed = draft.clone();
    *core
        .committed
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = draft.clone();
    Ok(draft)
}

/// Starts every server that opted into "launch with the app". Runs once,
/// shortly after startup, and is a no-op unless a server enabled the flag.
pub async fn boot_autostart(state: Arc<CoreState>, sink: SharedSink) {
    let settings = state.settings.lock().await.clone();
    for meta in crate::services::server::manager::list_servers(&settings) {
        if state.quitting.load(Ordering::Acquire) {
            return;
        }
        if !meta.auto_start_on_boot {
            continue;
        }
        match crate::services::server::process::start(
            sink.clone(),
            state.ui_visible.clone(),
            &state.process,
            state.system.clone(),
            &settings,
            &meta,
            state.players.clone(),
        )
        .await
        {
            Ok(()) => eprintln!("[boot] auto-started {}", meta.id),
            Err(e) => eprintln!("[boot] auto-start {} failed: {e}", meta.id),
        }
    }
}

/// Evaluates every server's schedule rules against the current local time.
/// `fired` guards against a rule firing twice inside the same minute.
pub async fn scheduler_tick(
    state: Arc<CoreState>,
    sink: &SharedSink,
    now: &chrono::DateTime<chrono::Local>,
    fired: &mut HashSet<String>,
) -> Result<(), String> {
    state.process.check_admission()?;
    use chrono::Datelike;
    use chrono::Timelike;
    let settings = state.settings.lock().await.clone();
    let today = now.weekday().number_from_monday(); // 1=mon .. 7=sun
    let today_name = match today {
        1 => "mon",
        2 => "tue",
        3 => "wed",
        4 => "thu",
        5 => "fri",
        6 => "sat",
        _ => "sun",
    };
    let (hour, minute) = (now.hour(), now.minute());

    for meta in crate::services::server::manager::list_servers(&settings) {
        state.process.check_admission()?;
        for (idx, rule) in meta.schedule.iter().enumerate() {
            if rule.hour != hour || rule.minute != minute {
                continue;
            }
            if rule.day != "every" && rule.day != today_name {
                continue;
            }
            let key = format!("{}:{}:{}", meta.id, idx, hour * 60 + minute);
            if !fired.insert(key) {
                continue;
            }
            let running = crate::services::server::process::status(&state.process, &meta.id)
                .await
                .state
                == "running";
            match rule.action.as_str() {
                "start" if !running => {
                    eprintln!("[scheduler] starting {}", meta.id);
                    if let Err(e) = crate::services::server::process::start(
                        sink.clone(),
                        state.ui_visible.clone(),
                        &state.process,
                        state.system.clone(),
                        &settings,
                        &meta,
                        state.players.clone(),
                    )
                    .await
                    {
                        eprintln!("[scheduler] start {} failed: {e}", meta.id);
                    }
                }
                "stop" if running => {
                    eprintln!("[scheduler] stopping {}", meta.id);
                    if let Err(e) = crate::services::server::process::stop(
                        sink.as_ref(),
                        &state.process,
                        &meta.id,
                    )
                    .await
                    {
                        eprintln!("[scheduler] stop {} failed: {e}", meta.id);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Scheduler loop: fires each server's start/stop rules. The loop runs every
/// 20 s (the first tick deliberately comes after the delay, like the original
/// setup hook) and remembers which (server, minute, rule) triples already
/// fired so a slow tick cannot trigger a rule twice.
pub async fn run_scheduler(state: Arc<CoreState>, sink: SharedSink) {
    let mut shutdown = state.shutdown_signal.subscribe();
    let mut fired: HashSet<String> = HashSet::new();
    let mut last_minute = String::new();
    loop {
        if *shutdown.borrow() {
            return;
        }
        tokio::select! {biased;_=shutdown.changed()=>return,_=tokio::time::sleep(Duration::from_secs(20))=>{}}
        if state.quitting.load(Ordering::Acquire) {
            return;
        }
        let now = chrono::Local::now();
        let minute_key = now.format("%Y-%m-%dT%H:%M").to_string();
        if minute_key != last_minute {
            last_minute = minute_key;
            fired.clear();
        }
        if let Err(e) = scheduler_tick(state.clone(), &sink, &now, &mut fired).await {
            eprintln!("[scheduler] {e}");
        }
    }
}

/// Periodic auto-backup pass: creates backups for worlds whose newest archive
/// is older than the server's configured interval, and prunes backups past
/// their retention period. Servers that are currently running are skipped (a
/// live world cannot be zipped consistently).
///
/// The sink is part of the signature for symmetry with the other background
/// loops; the backup pipeline itself is silent today — progress events will
/// flow through it once the stage-2 event bus lands.
pub async fn auto_backup_tick(state: Arc<CoreState>, sink: SharedSink) -> Result<(), String> {
    state.process.check_admission()?;
    let _ = sink;
    use crate::services::server::{manager, runtime, worlds};
    let (settings, epoch) = {
        let current = state.settings.lock().await;
        (
            current.clone(),
            state.directory_epoch.load(Ordering::Acquire),
        )
    };
    let metas = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || manager::list_servers(&settings)
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut first_error = None;
    for meta in metas {
        if meta.is_proxy() || (meta.auto_backup_days == 0 && meta.auto_backup_keep == 0) {
            continue;
        }
        // Settings lock through admission prevents redirection while reserving.
        let current = state.settings.lock().await;
        if current.servers_dir() != settings.servers_dir()
            || state.directory_epoch.load(Ordering::Acquire) != epoch
        {
            break;
        }
        let reservation = match runtime::reserve(&state.process, &current, &meta.id, true).await {
            Ok(r) => r,
            Err(_) => continue,
        };
        drop(current);
        let folder = settings.server_folder(&meta.id);
        let id = meta.id.clone();
        let notification_policy = crate::services::notify::Policy {
            settings: state.committed.clone(),
            dispatcher: state.notifications.clone(),
        };
        let core = state.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            if core.directory_epoch.load(Ordering::Acquire) != epoch
                || core.quitting.load(Ordering::Acquire)
            {
                return Ok(());
            }
            if std::fs::symlink_metadata(&folder)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
            {
                return Err("Symlink server directory".to_string());
            }
            crate::services::server::files::resolve(&folder, "server.json")?;
            let fresh = manager::load_meta(&folder).ok_or("Cannot read server metadata")?;
            if fresh.id != id || fresh.is_proxy() {
                return Err("Invalid auto-backup target".into());
            }
            worlds::run_auto_policy(
                &folder,
                fresh.auto_backup_days,
                fresh.auto_backup_keep,
                std::time::SystemTime::now(),
                |root, world| worlds::backup_notified(root, world, &notification_policy),
            )
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        if let Err(e) = result {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Separate stopped-server policy pass. World intervals/retention are not
/// consulted and errors from one track do not suppress the other.
#[cfg(target_os = "linux")]
async fn full_backup_tick(state: Arc<CoreState>, now: std::time::SystemTime) -> Result<(), String> {
    use crate::services::server::{backups, manager, runtime};
    state.process.check_admission()?;
    let (settings, epoch) = {
        let current = state.settings.lock().await;
        (
            current.clone(),
            state.directory_epoch.load(Ordering::Acquire),
        )
    };
    let targets = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || {
            manager::list_servers(&settings)
                .into_iter()
                .filter(|m| !m.is_proxy())
                .map(|m| m.id)
                .collect::<Vec<_>>()
        }
    })
    .await
    .map_err(|_| "Could not read full server backup data")?;
    let mut first = None;
    for id in targets {
        let current = state.settings.lock().await;
        if current.servers_dir() != settings.servers_dir()
            || state.directory_epoch.load(Ordering::Acquire) != epoch
            || state.quitting.load(Ordering::Acquire)
        {
            break;
        }
        let Ok(lease) = runtime::reserve(&state.process, &current, &id, true).await else {
            continue;
        };
        drop(current);
        let core = state.clone();
        let parent = settings.servers_dir();
        let result = tokio::task::spawn_blocking(move || {
            let _lease = lease;
            let target = backups::Target::open(&parent, &id)?;
            backups::maintain(
                &target,
                now,
                || {
                    if core.directory_epoch.load(Ordering::Acquire) != epoch
                        || core.quitting.load(Ordering::Acquire)
                    {
                        return Err("Operation cancelled".into());
                    }
                    Ok(())
                },
                || {
                    crate::services::notify::Policy {
                        settings: core.committed.clone(),
                        dispatcher: core.notifications.clone(),
                    }
                    .submit(
                        &parent,
                        &target.name,
                        crate::services::notify::Event::Backup,
                    );
                },
            )
        })
        .await
        .map_err(|_| "Could not read or write full server backup data".to_string())
        .and_then(|r| r);
        if let Err(e) = result {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// Hourly sweep. `interval` ticks immediately, preserving the first sweep at
/// manager startup (distinct from starting or stopping a game server).
pub async fn run_auto_backups(state: Arc<CoreState>, sink: SharedSink) {
    let mut shutdown = state.shutdown_signal.subscribe();
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        if *shutdown.borrow() {
            return;
        }
        tokio::select! {biased;_=shutdown.changed()=>return,_=interval.tick()=>{}}
        if state.quitting.load(Ordering::Acquire) {
            return;
        }
        if let Err(e) = auto_backup_tick(state.clone(), sink.clone()).await {
            eprintln!("[autobackup] {e}");
        }
        #[cfg(target_os = "linux")]
        if !state.quitting.load(Ordering::Acquire) {
            if let Err(e) = full_backup_tick(state.clone(), std::time::SystemTime::now()).await {
                eprintln!("[full-backup] {e}");
            }
        }
    }
}

/// Gracefully stops all running servers. Used on app exit (after the Slint
/// event loop returns) so servers shut down cleanly instead of being
/// orphaned/killed.
pub async fn shutdown_all(state: Arc<CoreState>, sink: SharedSink) {
    state.begin_quit();
    if state
        .shutdown_phase
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        while state.shutdown_phase.load(Ordering::Acquire) != 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        return;
    }
    // Drain any Start/settings admission already in progress before snapshot.
    {
        let _admission = state.process.configuration.lock().await;
    }
    crate::services::server::process::stop_all(sink.as_ref(), &state.process).await;
    while !state.process.running.lock().await.is_empty() {
        crate::services::server::process::stop_all(sink.as_ref(), &state.process).await;
    }
    state.shutdown_phase.store(2, Ordering::Release);
    // Do not abort a worker or drop its reservation while it can still write.
    // Installer has its existing 900s kill+wait deadline; ordinary atomic FS
    // transactions finish. Keeping the UI loop alive is intentional.
    while state.process.has_operations() || !state.jobs.is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    state.shutdown_phase.store(3, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::events::StderrSink;
    use crate::services::settings::Settings;

    /// A [`CoreState`] pointed at an isolated, empty servers directory so the
    /// file-scanning ticks never touch the developer's real data.
    fn test_state() -> Arc<CoreState> {
        let mut settings = Settings::default();
        let dir = std::env::temp_dir().join(format!(
            "mcsm-app-core-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        settings.servers_dir = dir.to_string_lossy().into_owned();
        Arc::new(CoreState::new(settings))
    }

    fn sink() -> SharedSink {
        Arc::new(StderrSink::new())
    }

    #[test]
    fn core_state_new_initializes_defaults() {
        let state = test_state();
        assert!(!state.quitting.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!state.tray_ok.load(std::sync::atomic::Ordering::Relaxed));
        // The window starts visible so the metrics poller runs at full rate.
        assert!(state.ui_visible.load(std::sync::atomic::Ordering::Relaxed));
        // No servers are running on a fresh state...
        assert!(state.process.running.try_lock().unwrap().is_empty());
        // ...and the settings landed in the state untouched.
        let settings = state.settings.try_lock().unwrap();
        assert_eq!(settings.min_ram_default, 2048);
        assert!(settings.servers_dir.contains("mcsm-app-core-test-"));
    }

    #[tokio::test]
    async fn shutdown_all_without_running_servers_is_a_no_op() {
        let state = test_state();
        shutdown_all(state.clone(), sink()).await;
        assert!(state.process.running.try_lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn scheduler_tick_with_no_servers_is_ok_and_fires_nothing() {
        let state = test_state();
        let mut fired = HashSet::new();
        let now = chrono::Local::now();
        scheduler_tick(state.clone(), &sink(), &now, &mut fired)
            .await
            .unwrap();
        assert!(fired.is_empty());
        assert!(state.process.running.try_lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn scheduler_guard_fires_once_per_minute() {
        // Fixed point in time (a Saturday, but the rules are "every") so the
        // assertions never depend on the hour of day the test runs at.
        use chrono::TimeZone;
        use chrono::Timelike;
        let now = chrono::Local
            .with_ymd_and_hms(2024, 6, 15, 12, 34, 0)
            .unwrap();

        let state = test_state();
        let servers_dir = state.settings.try_lock().unwrap().servers_dir();
        let server_dir = servers_dir.join("guard-test");
        std::fs::create_dir_all(&server_dir).unwrap();

        // Minimal valid meta with two rules: one for the test minute and one
        // for the minute after it (used for the simulated minute rollover).
        // The jar does not exist, so `process::start` fails fast ("jar not
        // found") before resolving java. That is fine: `fired.insert` happens
        // BEFORE the start attempt in `scheduler_tick`, so the guard marks a
        // fire regardless of whether the start succeeds.
        let meta = crate::services::server::manager::ServerMeta {
            name: "Guard Test".into(),
            id: "guard-test".into(),
            java: 17,
            core: "vanilla".into(),
            mc_version: "1.20.4".into(),
            loader_version: None,
            build: None,
            jar: "missing-server.jar".into(),
            min_ram: 512,
            max_ram: 1024,
            created_at: crate::services::utils::paths::now_iso(),
            is_proxy: false,
            source_url: None,
            warnings: Vec::new(),
            auto_backup_days: 0,
            auto_backup_keep: 0,
            java_path: None,
            jvm_preset: "auto".into(),
            jvm_args: String::new(),
            auto_start_on_boot: false,
            auto_restart_on_crash: false,
            schedule: vec![
                crate::services::server::manager::ScheduleRule {
                    day: "every".into(),
                    hour: now.hour(),
                    minute: now.minute(),
                    action: "start".into(),
                },
                crate::services::server::manager::ScheduleRule {
                    day: "every".into(),
                    hour: now.hour(),
                    minute: now.minute() + 1,
                    action: "start".into(),
                },
            ],
        };
        crate::services::server::manager::save_meta(&server_dir, &meta).unwrap();

        let key_rule0 = format!("guard-test:0:{}", now.hour() * 60 + now.minute());
        let key_rule1 = format!("guard-test:1:{}", now.hour() * 60 + now.minute() + 1);

        // Tick 1: empty `fired` — the matching rule is marked as fired...
        let mut fired = HashSet::new();
        scheduler_tick(state.clone(), &sink(), &now, &mut fired)
            .await
            .unwrap();
        assert_eq!(fired, HashSet::from([key_rule0.clone()]));
        // ...even though the start itself failed (no jar on disk): nothing is
        // running, the guard does not depend on start success.
        assert!(state.process.running.try_lock().unwrap().is_empty());

        // Tick 2: same minute, same `fired` — the guard suppresses a second
        // fire, so the set stays exactly as it was.
        let before = fired.clone();
        let now_plus_10s = now + chrono::Duration::seconds(10);
        scheduler_tick(state.clone(), &sink(), &now_plus_10s, &mut fired)
            .await
            .unwrap();
        assert_eq!(fired, before);

        // Tick 3: next minute. `run_scheduler` clears `fired` on the minute
        // rollover; emulate that here and tick directly — the rule scheduled
        // for the new minute fires again and gets its own (different) key.
        fired.clear();
        let next_minute = now + chrono::Duration::minutes(1);
        scheduler_tick(state.clone(), &sink(), &next_minute, &mut fired)
            .await
            .unwrap();
        assert_eq!(fired, HashSet::from([key_rule1]));
    }

    #[tokio::test]
    async fn auto_backup_tick_with_no_servers_is_ok() {
        let state = test_state();
        auto_backup_tick(state.clone(), sink()).await.unwrap();
        assert!(state.process.running.try_lock().unwrap().is_empty());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn full_backup_tick_skips_busy_and_quitting_and_keeps_world_plan_independent() {
        use crate::services::server::{backups, runtime};
        let root = tempfile::tempdir().unwrap();
        let settings = crate::services::settings::Settings {
            servers_dir: root.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let dir = settings.server_folder("alpha");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("server.json"), br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false}"#).unwrap();
        let target = backups::Target::open(root.path(), "alpha").unwrap();
        backups::save_policy(
            &target,
            backups::Policy::default(),
            backups::Policy { days: 1, keep: 0 },
            || Ok(()),
        )
        .unwrap();
        let now = std::time::SystemTime::now();
        let state = Arc::new(CoreState::new(settings.clone()));
        let lease = runtime::reserve(&state.process, &settings, "alpha", false)
            .await
            .unwrap();
        full_backup_tick(state.clone(), now).await.unwrap();
        assert!(backups::load(&target).unwrap().1.is_empty());
        drop(lease);
        auto_backup_tick(state.clone(), sink()).await.unwrap();
        assert!(backups::load(&target).unwrap().1.is_empty());
        full_backup_tick(state.clone(), now).await.unwrap();
        assert_eq!(backups::load(&target).unwrap().1.len(), 1);
        assert!(!dir.join("backups").exists());
        state.begin_quit();
        assert!(full_backup_tick(state, now + Duration::from_secs(86_401))
            .await
            .is_err());
        assert_eq!(backups::load(&target).unwrap().1.len(), 1);
    }
}
