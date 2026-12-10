//! Runs exclusively INSIDE the existing manager, against its authoritative core.
use super::*;
use crate::{
    app_core::CoreState,
    services::{
        events::SharedSink,
        server::{manager, process, runtime},
    },
};
use std::sync::{atomic::Ordering, Arc};

fn control_command(action: &Command) -> Result<Option<process::ControlAction>, Failure> {
    match action {
        Command::Show {} => Err(Failure::new("bad_frame", "Show is handled by the UI authority")),
        Command::List {} | Command::Status { .. } => Ok(None),
        Command::Start { .. } => Ok(Some(process::ControlAction::Start)),
        Command::Stop { .. } => Ok(Some(process::ControlAction::Stop)),
        // Reservations exclude other Starts, not a plain GUI Stop. GUI Kill
        // currently needs its own reservation and may be rejected while busy;
        // it is not an independent interrupt-admission path. Neither supplies a
        // pre-child intent fence across discovery/spawn/publication.
        // See docs/cli-restart-safety.md. Reject BEFORE inventory/lifecycle IO.
        Command::Restart { .. } => Err(Failure::new(
            "not_supported",
            "CLI restart is disabled: shared Stop/Kill intent ordering and spawn ownership are not implemented; no Stop or Start was attempted",
        )),
    }
}

pub(super) async fn execute(
    core: &Arc<CoreState>,
    sink: SharedSink,
    action: &Command,
) -> Result<Vec<Row>, Failure> {
    action.validate()?;
    let control = control_command(action)?;
    core.process
        .check_admission()
        .map_err(|e| Failure::new("shutting_down", e))?;
    let (settings, epoch, revision) = {
        let settings = core.settings.lock().await;
        (
            settings.clone(),
            core.directory_epoch.load(Ordering::Acquire),
            core.servers_revision.load(Ordering::Acquire),
        )
    };
    // Physical, ambiguity-excluding inventory, identical to GUI card admission.
    // Never find an arbitrary path by a user-supplied name or JSON-claimed ID.
    let entries = tokio::task::spawn_blocking({
        let settings = settings.clone();
        move || {
            std::fs::read_dir(settings.servers_dir()).map_err(|_| {
                Failure::new("inventory_unavailable", "Cannot read server inventory")
            })?;
            Ok::<_, Failure>(manager::inventory(&settings))
        }
    })
    .await
    .map_err(|_| Failure::new("internal", "Inventory worker failed"))??;
    if core.directory_epoch.load(Ordering::Acquire) != epoch
        || core.servers_revision.load(Ordering::Acquire) != revision
    {
        return Err(Failure::new(
            "stale",
            "Server inventory changed; request again",
        ));
    }
    let selected = entries
        .into_iter()
        .filter(|e| action.id().is_none_or(|id| e.meta.id == id))
        .collect::<Vec<_>>();
    if action.id().is_some() && selected.len() != 1 {
        return Err(Failure::new(
            "not_found",
            "Server ID not found, invalid or ambiguous",
        ));
    }
    if selected.len() > 1024 {
        return Err(Failure::new(
            "too_large",
            "More than 1024 servers; request status by exact ID",
        ));
    }
    if let Some(control) = control {
        let target = selected
            .first()
            .ok_or_else(|| Failure::new("not_found", "Server not found"))?;
        let current = core.settings.lock().await;
        if core.directory_epoch.load(Ordering::Acquire) != epoch
            || core.servers_revision.load(Ordering::Acquire) != revision
        {
            return Err(Failure::new(
                "stale",
                "Server inventory changed; request again",
            ));
        }
        let lease = runtime::reserve(&core.process, &current, &target.meta.id, false)
            .await
            .map_err(|e| Failure::new("rejected", e))?;
        drop(current);
        if lease.directory() != target.directory.as_ref() {
            return Err(Failure::new(
                "stale",
                "Server directory changed; request again",
            ));
        }
        process::control_reserved(
            sink,
            core.ui_visible.clone(),
            &core.process,
            core.system.clone(),
            &settings,
            &target.meta.id,
            core.players.clone(),
            lease,
            control,
        )
        .await
        .map_err(|e| Failure::new("rejected", e))?;
    }
    let mut rows = Vec::with_capacity(selected.len());
    for entry in selected {
        let status = process::status(&core.process, &entry.meta.id).await;
        rows.push(Row {
            id: entry.meta.id,
            name: entry.meta.name,
            core: entry.meta.core,
            mc_version: entry.meta.mc_version,
            state: if status.state.is_empty() {
                "stopped".into()
            } else {
                status.state
            },
            pid: status.pid,
            uptime_secs: status.uptime_secs,
        });
    }
    if core.directory_epoch.load(Ordering::Acquire) != epoch
        || core.servers_revision.load(Ordering::Acquire) != revision
    {
        return Err(Failure::new(
            "stale",
            "Inventory changed; an action may have completed. Request status again",
        ));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn synthetic_inventory_unknown_id_and_quit_do_not_spawn_or_load_user_settings() {
        let root = tempfile::tempdir().unwrap();
        let core = Arc::new(CoreState::new(crate::services::settings::Settings {
            servers_dir: root.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        }));
        let sink: SharedSink = Arc::new(crate::services::events::StderrSink::new());
        assert!(execute(&core, sink.clone(), &Command::List {})
            .await
            .unwrap()
            .is_empty());
        for action in [
            Command::Status {
                id: Some("missing".into()),
            },
            Command::Start {
                id: "missing".into(),
            },
            Command::Stop {
                id: "missing".into(),
            },
        ] {
            assert_eq!(
                execute(&core, sink.clone(), &action)
                    .await
                    .unwrap_err()
                    .code,
                "not_found"
            );
        }
        assert!(core.process.running.lock().await.is_empty());
        core.begin_quit();
        assert_eq!(
            execute(&core, sink, &Command::List {})
                .await
                .unwrap_err()
                .code,
            "shutting_down"
        );
    }

    #[tokio::test]
    async fn physical_inventory_status_and_control_share_existing_reservations() {
        let root = tempfile::tempdir().unwrap();
        let settings = crate::services::settings::Settings {
            servers_dir: root.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let alpha = root.path().join("alpha");
        std::fs::create_dir(&alpha).unwrap();
        // Missing jar ensures Start fails BEFORE Java discovery or any spawn.
        let meta = br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"fixture","jar":"missing.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false}"#;
        std::fs::write(alpha.join("server.json"), meta).unwrap();
        let core = Arc::new(CoreState::new(settings.clone()));
        let sink: SharedSink = Arc::new(crate::services::events::StderrSink::new());
        let rows = execute(&core, sink.clone(), &Command::List {})
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "stopped");
        assert_eq!(rows[0].pid, None);
        assert!(
            execute(&core, sink.clone(), &Command::Stop { id: "alpha".into() })
                .await
                .unwrap_err()
                .message
                .contains("not running")
        );
        assert!(
            execute(&core, sink.clone(), &Command::Start { id: "alpha".into() })
                .await
                .unwrap_err()
                .message
                .contains("jar not found")
        );
        let lease = runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .unwrap();
        assert!(lease.authorizes_control(&core.process, "alpha"));
        assert!(!lease.authorizes_control(&process::ProcessManager::default(), "alpha"));
        assert!(!lease.authorizes_control(&core.process, "beta"));
        assert!(
            execute(&core, sink.clone(), &Command::Start { id: "alpha".into() })
                .await
                .unwrap_err()
                .message
                .contains("being changed")
        );
        drop(lease);
        assert!(!core.process.has_operations());
        // A sibling falsely claiming Alpha disqualifies both, just as in GUI.
        let beta = root.path().join("beta");
        std::fs::create_dir(&beta).unwrap();
        std::fs::write(beta.join("server.json"), meta).unwrap();
        assert!(execute(&core, sink.clone(), &Command::List {})
            .await
            .unwrap()
            .is_empty());
        std::fs::remove_dir_all(beta).unwrap();
        // Symlink directories never become callable CLI targets.
        std::os::unix::fs::symlink(&alpha, root.path().join("linked")).unwrap();
        assert_eq!(
            execute(
                &core,
                sink,
                &Command::Status {
                    id: Some("linked".into())
                }
            )
            .await
            .unwrap_err()
            .code,
            "not_found"
        );
        assert!(core.process.running.lock().await.is_empty());
        assert_eq!(std::fs::read(alpha.join("server.json")).unwrap(), meta);
    }

    #[tokio::test]
    async fn restart_fails_closed_before_inventory_io_and_during_quit() {
        let root = tempfile::tempdir().unwrap();
        let core = Arc::new(CoreState::new(crate::services::settings::Settings {
            // Not created: any accidental inventory access would report a
            // different error. No metadata, Java, child or GUI is involved.
            servers_dir: root.path().join("not-created").to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        }));
        let sink: SharedSink = Arc::new(crate::services::events::StderrSink::new());
        for quitting in [false, true] {
            if quitting {
                core.begin_quit();
            }
            let error = execute(
                &core,
                sink.clone(),
                &Command::Restart { id: "alpha".into() },
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, "not_supported");
            assert!(core.process.running.lock().await.is_empty());
            assert!(!core.process.has_operations());
        }
    }

    #[tokio::test]
    async fn restart_rejects_valid_reserved_and_stale_targets_without_waiting_for_locks() {
        // Safety-gate regression only, NOT a test of enabled Restart or a
        // simulated spawn race. Everything is under one disposable root.
        let root = tempfile::tempdir().unwrap();
        let settings = crate::services::settings::Settings {
            servers_dir: root.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let alpha = settings.server_folder("alpha");
        std::fs::create_dir(&alpha).unwrap();
        let metadata = serde_json::to_vec(&serde_json::json!({
            "id": "alpha", "name": "Alpha", "core": "vanilla", "java": 21,
            "mc_version": "fixture", "jar": "missing.jar",
            // Even a broken gate must not discover or execute a real Java.
            "java_path": root.path().join("never-execute"),
            "min_ram": 512, "max_ram": 1024, "created_at": "fixture",
            "is_proxy": false
        }))
        .unwrap();
        std::fs::write(alpha.join("server.json"), &metadata).unwrap();
        assert_eq!(manager::inventory(&settings).len(), 1);
        let core = Arc::new(CoreState::new(settings.clone()));
        let (channel, mut events) = crate::services::events::ChannelSink::channel();
        let sink: SharedSink = Arc::new(channel);
        let lease = runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .unwrap();
        let mut locked_settings = core.settings.lock().await;
        let configuration = core.process.configuration.lock().await;
        for phase in 0..3 {
            if phase == 1 {
                // Inject an obsolete snapshot, not a real Settings Save/root
                // transaction. Rejection must not consult either locked value.
                locked_settings.servers_dir =
                    root.path().join("replacement").to_string_lossy().into();
                core.directory_epoch.fetch_add(1, Ordering::AcqRel);
            } else if phase == 2 {
                core.begin_quit();
            }
            let error = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                execute(
                    &core,
                    sink.clone(),
                    &Command::Restart { id: "alpha".into() },
                ),
            )
            .await
            .expect("disabled Restart must not wait for settings/configuration locks")
            .unwrap_err();
            assert_eq!(error.code, "not_supported");
            assert!(error.message.contains("no Stop or Start was attempted"));
            assert!(lease.authorizes_control(&core.process, "alpha"));
            assert!(core.process.busy("alpha"));
            assert!(core.process.running.try_lock().unwrap().is_empty());
            assert!(core.process.expected_stops.lock().unwrap().is_empty());
            assert!(core.jobs.is_empty());
            assert!(
                events.try_recv().is_err(),
                "disabled Restart emitted an event"
            );
            assert_eq!(std::fs::read(alpha.join("server.json")).unwrap(), metadata);
        }
        let malformed = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            execute(
                &core,
                sink,
                &Command::Restart {
                    id: "../alpha".into(),
                },
            ),
        )
        .await
        .expect("invalid Restart must not wait for lifecycle locks")
        .unwrap_err();
        assert_eq!(malformed.code, "usage");
        assert_eq!(configuration.as_ref(), Some(&settings.servers_dir()));
        drop(configuration);
        drop(locked_settings);
        drop(lease);
        assert!(!core.process.has_operations());
    }

    #[tokio::test]
    async fn restart_admission_rejects_in_both_orders_with_empty_manager_stop_or_kill() {
        // Check two explicit admission orders with production Stop/Kill entry
        // points on an empty synthetic manager. No child, actual Start pipeline,
        // publication race or native process scheduling is exercised.
        for kill in [false, true] {
            for stop_first in [false, true] {
                let pm = process::ProcessManager::default();
                // A held configuration lock is only fixture context: the pure
                // restart admission check below never attempts to acquire it.
                let configuration = pm.configuration.lock().await;
                let (release, wait) = tokio::sync::oneshot::channel();
                let (stopped, observed) = tokio::sync::oneshot::channel();
                let other = pm.clone();
                let worker = tokio::spawn(async move {
                    wait.await.unwrap();
                    let sink = crate::services::events::StderrSink::new();
                    if kill {
                        process::kill(&sink, &other, "alpha").await.unwrap();
                    } else {
                        process::stop(&sink, &other, "alpha").await.unwrap();
                    }
                    stopped.send(()).unwrap();
                });
                if stop_first {
                    release.send(()).unwrap();
                    observed.await.unwrap();
                    assert_eq!(
                        control_command(&Command::Restart { id: "alpha".into() })
                            .unwrap_err()
                            .code,
                        "not_supported"
                    );
                } else {
                    assert_eq!(
                        control_command(&Command::Restart { id: "alpha".into() })
                            .unwrap_err()
                            .code,
                        "not_supported"
                    );
                    release.send(()).unwrap();
                    observed.await.unwrap();
                }
                worker.await.unwrap();
                assert!(pm.running.lock().await.is_empty());
                assert!(!pm.has_operations());
                drop(configuration);
            }
        }
    }
}
