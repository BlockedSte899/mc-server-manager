//! Narrow selected-console projection of existing service metrics. No sampler,
//! network request, persisted field or alternate lifecycle implementation.
use crate::{
    app_core::CoreState, services::events::SinkEvent, AppWindow, ConsoleStats, ServerView,
    ServersModel,
};
use slint::{ComponentHandle, Model};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
#[derive(Clone)]
struct Reading {
    epoch: u64,
    root: PathBuf,
    session: Instant,
    at: Instant,
    value: crate::services::server::metrics::ServerMetrics,
}
#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<HashMap<String, Reading>>>);
fn epoch(state: &CoreState) -> u64 {
    state
        .directory_epoch
        .load(std::sync::atomic::Ordering::Acquire)
}
impl Cache {
    pub fn event(&self, state: &CoreState, event: &SinkEvent) {
        let mut cache = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match event {
            SinkEvent::Status { id, state, .. } if state != "running" => {
                cache.remove(id);
            }
            SinkEvent::Exit { id, .. } => {
                cache.remove(id);
            }
            SinkEvent::Metrics(value) => {
                let Ok(running) = state.process.running.try_lock() else {
                    return;
                };
                let Some(server) = running.get(&value.id) else {
                    return;
                };
                let lifecycle = state
                    .process
                    .lifecycle
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some((session, root, _)) = lifecycle.get(&value.id) else {
                    return;
                };
                if *session != server.started_at {
                    return;
                }
                cache.retain(|_, r| r.epoch == epoch(state));
                cache.insert(
                    value.id.clone(),
                    Reading {
                        epoch: epoch(state),
                        root: root.clone(),
                        session: *session,
                        at: Instant::now(),
                        value: value.clone(),
                    },
                );
            }
            _ => {}
        }
    }
}
pub(crate) fn connect(app: &AppWindow, state: Arc<CoreState>, cache: Cache) {
    let weak = app.as_weak();
    app.global::<ConsoleStats>().on_refresh(move || {
        if let Some(app) = weak.upgrade() {
            project(&app, &state, &cache);
        }
    });
}
fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.0} MiB", n as f64 / 1048576.)
    }
}
fn cpu(value: f32) -> Option<String> {
    (value.is_finite() && value >= 0.).then(|| format!("{value:.1}%"))
}
fn percent(n: u64, d: u64) -> f32 {
    if d == 0 {
        0.
    } else {
        (100. * n as f64 / d as f64).clamp(0., 100.) as f32
    }
}
fn lexical(path: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut result = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            _ => result.push(c.as_os_str()),
        }
    }
    result
}
fn current(r: &Reading, epoch: u64, root: &std::path::Path, session: Instant) -> bool {
    r.epoch == epoch
        && lexical(&r.root) == lexical(root)
        && r.session == session
        && r.at.elapsed() <= Duration::from_secs(4)
}
fn project(app: &AppWindow, state: &CoreState, cache: &Cache) {
    if !state.ui_visible.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let m = app.global::<ConsoleStats>();
    let v = app.global::<ServerView>();
    let id = v.get_server_id();
    m.set_uptime("—".into());
    m.set_players("—".into());
    m.set_server_ram("—".into());
    m.set_system_ram("—".into());
    m.set_server_cpu("—".into());
    m.set_system_cpu("—".into());
    m.set_server_ram_percent(0.);
    m.set_system_ram_percent(0.);
    m.set_server_cpu_percent(0.);
    m.set_system_cpu_percent(0.);
    let Some(row) = app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .find(|r| r.id == id)
    else {
        m.set_limit("—".into());
        return;
    };
    let limit = (row.mem_max_mib.max(0) as u64).saturating_mul(1048576);
    m.set_limit(bytes(limit).into());
    if v.get_status() != "running" {
        return;
    }
    if row.players_online >= 0 {
        m.set_players(row.players_online.to_string().into());
    }
    let Ok(settings) = state.settings.try_lock() else {
        return;
    };
    let root = settings.servers_dir();
    let Ok(running) = state.process.running.try_lock() else {
        return;
    };
    let Some(server) = running.get(id.as_str()) else {
        return;
    };
    let secs = server.started_at.elapsed().as_secs();
    m.set_uptime(format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60).into());
    let readings = cache
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(r) = readings
        .get(id.as_str())
        .filter(|r| current(r, epoch(state), &root, server.started_at))
    else {
        return;
    };
    let value = &r.value;
    if let Some(n) = value.mem_bytes {
        m.set_server_ram(bytes(n).into());
        m.set_server_ram_percent(percent(n, limit));
    }
    if value.system_mem_total > 0 {
        m.set_system_ram(
            format!(
                "{} / {}",
                bytes(value.system_mem_used),
                bytes(value.system_mem_total)
            )
            .into(),
        );
        m.set_system_ram_percent(percent(value.system_mem_used, value.system_mem_total));
    }
    if let Some(n) = value.cpu_percent.filter(|v| cpu(*v).is_some()) {
        m.set_server_cpu(cpu(n).unwrap_or_default().into());
        m.set_server_cpu_percent(n.clamp(0., 100.));
    }
    if let Some(text) = cpu(value.system_cpu_percent) {
        m.set_system_cpu(text.into());
        m.set_system_cpu_percent(value.system_cpu_percent.clamp(0., 100.));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_unknown_invalid_cpu_and_only_bar_clamps() {
        assert_eq!(bytes(2u64 << 30), "2.0 GiB");
        assert_eq!(percent(9, 4), 100.);
        assert_eq!(percent(u64::MAX, 0), 0.);
        assert_eq!(cpu(240.), Some("240.0%".into()));
        assert_eq!(cpu(f32::NAN), None);
        assert_eq!(cpu(-1.), None);
    }
    #[test]
    fn stamps_refuse_stale_root_epoch_session_or_age() {
        let session = Instant::now();
        let mut r = Reading {
            epoch: 2,
            root: "/owned/a".into(),
            session,
            at: Instant::now(),
            value: crate::services::server::metrics::ServerMetrics {
                id: "same-id".into(),
                cpu_percent: None,
                mem_bytes: None,
                system_cpu_percent: 0.,
                system_mem_used: 0,
                system_mem_total: 0,
            },
        };
        assert!(current(
            &r,
            2,
            std::path::Path::new("/owned/x/../a"),
            session
        ));
        assert!(!current(&r, 3, std::path::Path::new("/owned/a"), session));
        assert!(!current(&r, 2, std::path::Path::new("/owned/b"), session));
        assert!(!current(
            &r,
            2,
            std::path::Path::new("/owned/a"),
            session + Duration::from_secs(1)
        ));
        r.at = Instant::now() - Duration::from_secs(5);
        assert!(!current(&r, 2, std::path::Path::new("/owned/a"), session));
    }
}
