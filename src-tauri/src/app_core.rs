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
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use crate::services::events::SharedSink;

/// Shared application state, handed to the background loops and (later) to
/// the Slint command layer. Identical to the pre-migration desktop-shell
/// state, minus the tray handle.
pub struct CoreState {
    pub process: crate::services::server::process::ProcessManager,
    pub settings: tokio::sync::Mutex<crate::services::settings::Settings>,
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
}

impl CoreState {
    /// Builds the state with freshly loaded `settings`.
    pub fn new(settings: crate::services::settings::Settings) -> Self {
        Self {
            process: crate::services::server::process::ProcessManager::default(),
            settings: tokio::sync::Mutex::new(settings),
            system: Arc::new(tokio::sync::Mutex::new(sysinfo::System::new_all())),
            players: Default::default(),
            icons: Default::default(),
            quitting: Arc::new(AtomicBool::new(false)),
            tray_ok: Arc::new(AtomicBool::new(false)),
            ui_visible: Arc::new(AtomicBool::new(true)),
        }
    }
}

/// Starts every server that opted into "launch with the app". Runs once,
/// shortly after startup, and is a no-op unless a server enabled the flag.
pub async fn boot_autostart(state: Arc<CoreState>, sink: SharedSink) {
    let settings = state.settings.lock().await.clone();
    for meta in crate::services::server::manager::list_servers(&settings) {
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
    let mut fired: HashSet<String> = HashSet::new();
    let mut last_minute = String::new();
    loop {
        tokio::time::sleep(Duration::from_secs(20)).await;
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
    let _ = sink;
    let settings = state.settings.lock().await.clone();
    for meta in crate::services::server::manager::list_servers(&settings) {
        let folder = settings.server_folder(&meta.id);
        let level_name = crate::services::server::players::read_prop(&folder, "level-name")
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "world".to_string());

        if meta.auto_backup_days > 0 {
            let status = crate::services::server::process::status(&state.process, &meta.id).await;
            if status.state == "running" {
                continue;
            }
            let worlds: Vec<String> =
                crate::services::server::worlds::list(&folder, Some(&level_name))
                    .into_iter()
                    .map(|w| w.name)
                    .collect();
            if worlds.is_empty() {
                continue;
            }
            let recent = crate::services::server::worlds::newest_backup(&folder);
            let due = match recent {
                None => true,
                Some((_, mt)) => std::time::SystemTime::now()
                    .duration_since(mt)
                    .map(|age| age.as_secs() >= meta.auto_backup_days as u64 * 86_400)
                    .unwrap_or(false),
            };
            if due {
                let f = folder.clone();
                let created = tokio::task::spawn_blocking(move || {
                    let mut names = Vec::new();
                    for w in worlds {
                        names.push(crate::services::server::worlds::backup(&f, &w)?);
                    }
                    Ok::<Vec<String>, String>(names)
                })
                .await
                .map_err(|e| e.to_string())??;
                eprintln!("[autobackup] {} created {:?}", meta.id, created);
                crate::services::notify::notify(
                    &settings,
                    &meta.name,
                    crate::services::notify::Event::Backup,
                )
                .await;
            }
        }

        if meta.auto_backup_keep > 0 {
            let f = folder.clone();
            let removed = tokio::task::spawn_blocking(move || {
                crate::services::server::worlds::delete_old_backups(&f, meta.auto_backup_keep)
            })
            .await
            .map_err(|e| e.to_string())??;
            if removed > 0 {
                eprintln!(
                    "[autobackup] {} removed {removed} expired backup(s)",
                    meta.id
                );
            }
        }
    }
    Ok(())
}

/// Auto-backup loop: hourly sweep. `tokio::time::interval` ticks immediately,
/// so an overdue backup is created shortly after startup (original behavior).
pub async fn run_auto_backups(state: Arc<CoreState>, sink: SharedSink) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(e) = auto_backup_tick(state.clone(), sink.clone()).await {
            eprintln!("[autobackup] {e}");
        }
    }
}

/// Gracefully stops all running servers. Used on app exit (after the Slint
/// event loop returns) so servers shut down cleanly instead of being
/// orphaned/killed.
pub async fn shutdown_all(state: Arc<CoreState>, sink: SharedSink) {
    crate::services::server::process::stop_all(sink.as_ref(), &state.process).await;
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
}
