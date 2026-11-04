//! ksni 0.2.2 SNI adapter. Registration-thread success is NOT host readiness.
use crate::tray_backend::{Callback, Event, Handle, ARGB};
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

struct Item {
    callback: Callback,
    token: String,
    ru: bool,
    /// Serializes owner invalidation and readiness enqueue, not D-Bus I/O.
    health: Arc<Mutex<(u64, bool)>>,
}
impl ksni::Tray for Item {
    fn id(&self) -> String {
        self.token.clone()
    }
    fn title(&self) -> String {
        "MC Server Manager".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![ksni::Icon {
            width: 64,
            height: 64,
            data: ARGB.to_vec(),
        }]
    }
    fn activate(&mut self, _: i32, _: i32) {
        (self.callback)(Event::Show);
    }
    fn secondary_activate(&mut self, _: i32, _: i32) {
        (self.callback)(Event::Show);
    }
    fn watcher_offine(&self) -> bool {
        let mut health = self
            .health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        health.0 = health.0.wrapping_add(1);
        health.1 = false;
        (self.callback)(Event::Ready(false));
        true
    }
    fn watcher_online(&self) {
        let mut health = self
            .health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        health.0 = health.0.wrapping_add(1);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: if self.ru {
                    "Открыть MC Server Manager"
                } else {
                    "Open MC Server Manager"
                }
                .into(),
                activate: Box::new(|s: &mut Self| (s.callback)(Event::Show)),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: if self.ru { "Выход" } else { "Quit" }.into(),
                activate: Box::new(|s: &mut Self| (s.callback)(Event::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}
struct Owned {
    stop: Arc<AtomicBool>,
    handle: Arc<Mutex<Option<ksni::Handle<Item>>>>,
}
impl Handle for Owned {
    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            h.shutdown();
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Check the watcher's host AND our exact live item's token. The token makes
/// disable/re-enable and multiple app instances unambiguous, even if a stale
/// registration is still present in the host's list.
#[derive(Default)]
struct ReadinessProbe {
    service: Option<String>,
    cursor: usize,
}
fn query_timeout(deadline: Instant) -> Option<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    (!remaining.is_zero()).then_some(remaining.min(Duration::from_millis(500)))
}
/// Resolve only KDE names in our PID namespace, verify the daemon's actual
/// connection PID before reading item properties, then bind token + Active to
/// that unique owner. A watcher's canonical owner/path is the same item.
fn candidate_ready(
    conn: &dbus::blocking::Connection,
    token: &str,
    service: &str,
    items: &std::collections::HashSet<(String, String)>,
    deadline: Instant,
) -> Option<()> {
    let bus = || {
        Some(conn.with_proxy(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            query_timeout(deadline)?,
        ))
    };
    let (owner,): (String,) = bus()?
        .method_call("org.freedesktop.DBus", "GetNameOwner", (service,))
        .ok()?;
    let path = "/StatusNotifierItem";
    if !items.contains(&(service.into(), path.into()))
        && !items.contains(&(owner.clone(), path.into()))
    {
        return None;
    }
    let (pid,): (u32,) = bus()?
        .method_call(
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            (owner.as_str(),),
        )
        .ok()?;
    if pid != std::process::id() {
        return None;
    }
    let item = || Some(conn.with_proxy(owner.as_str(), path, query_timeout(deadline)?));
    let id: String = item()?.get("org.kde.StatusNotifierItem", "Id").ok()?;
    if id != token {
        return None;
    }
    let status: String = item()?.get("org.kde.StatusNotifierItem", "Status").ok()?;
    if status != "Active" {
        return None;
    }
    let (current,): (String,) = bus()?
        .method_call("org.freedesktop.DBus", "GetNameOwner", (service,))
        .ok()?;
    (current == owner).then_some(())
}
fn ready(conn: &dbus::blocking::Connection, token: &str, probe: &mut ReadinessProbe) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    let timeout = Duration::from_millis(500);
    let watcher = conn.with_proxy(
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        timeout,
    );
    let host: Result<bool, _> = watcher.get(
        "org.kde.StatusNotifierWatcher",
        "IsStatusNotifierHostRegistered",
    );
    if !matches!(host, Ok(true)) {
        return false;
    }
    let items: Vec<String> = match watcher.get(
        "org.kde.StatusNotifierWatcher",
        "RegisteredStatusNotifierItems",
    ) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let items = items
        .into_iter()
        .map(|item| match item.split_once('/') {
            Some((name, _)) => (name.to_owned(), item[name.len()..].to_owned()),
            None => (item, "/StatusNotifierItem".into()),
        })
        .collect::<std::collections::HashSet<_>>();
    if let Some(service) = probe.service.take() {
        if candidate_ready(conn, token, &service, &items, deadline).is_some() {
            probe.service = Some(service);
            return true;
        }
    }
    let Some(timeout) = query_timeout(deadline) else {
        return false;
    };
    let bus = conn.with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", timeout);
    let Ok((names,)): Result<(Vec<String>,), _> =
        bus.method_call("org.freedesktop.DBus", "ListNames", ())
    else {
        return false;
    };
    let prefix = format!("org.kde.StatusNotifierItem-{}-", std::process::id());
    let mut names = names
        .into_iter()
        .filter(|name| name.starts_with(&prefix))
        .collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    // Foreign registered entries don't consume candidate slots or item RPCs.
    // Rotate bounded own-name candidates so stale/spoofed names cannot starve
    // the current registration; cache only an actually token-verified service.
    for _ in 0..names.len().min(16) {
        if query_timeout(deadline).is_none() {
            break;
        }
        let index = probe.cursor % names.len();
        probe.cursor = (index + 1) % names.len();
        if candidate_ready(conn, token, &names[index], &items, deadline).is_some() {
            probe.service = Some(names[index].clone());
            return true;
        }
    }
    false
}
pub(crate) fn start(lang: &str, callback: Callback) -> Result<Box<dyn Handle>, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let handle = Arc::new(Mutex::new(None));
    let owned = Owned {
        stop: stop.clone(),
        handle: handle.clone(),
    };
    let ru = lang == "ru";
    std::thread::Builder::new()
        .name("status-notifier-health".into())
        .spawn(move || {
            for attempt in 0..8u32 {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let token = format!("mc-server-manager-{}", uuid::Uuid::new_v4());
                let health = Arc::new(Mutex::new((0u64, false)));
                let service = ksni::TrayService::new(Item {
                    callback: callback.clone(),
                    token: token.clone(),
                    ru,
                    health: health.clone(),
                });
                let service_handle = service.handle();
                *handle
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(service_handle);
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let thread = std::thread::Builder::new()
                    .name("status-notifier-item".into())
                    .spawn(move || {
                        let _ = tx.send(service.run());
                    });
                if thread.is_err() {
                    (callback)(Event::Failed);
                    break;
                }
                let mut conn = None;
                let mut probe = ReadinessProbe::default();
                loop {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    match rx.try_recv() {
                        Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                    if conn.is_none() {
                        conn = dbus::blocking::Connection::new_session().ok();
                    }
                    let epoch = health
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                    let detected = conn.as_ref().is_some_and(|c| ready(c, &token, &mut probe));
                    {
                        let mut health = health
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let usable = detected && health.0 == epoch;
                        if health.1 != usable {
                            health.1 = usable;
                            (callback)(Event::Ready(usable));
                        }
                    }
                    // A single fixed polling worker; no queue/task on each tick.
                    std::thread::sleep(Duration::from_secs(1));
                }
                (callback)(Event::Ready(false));
                if let Some(h) = handle
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                {
                    h.shutdown();
                }
                // ksni turns poll at 50ms; never join from Slint's UI thread.
                if let Ok(thread) = thread {
                    let _ = thread.join();
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                (callback)(Event::Failed);
                for _ in 0..(1u32 << attempt.min(5)) {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        })
        .map_err(|_| "Could not start native tray worker".to_string())?;
    Ok(Box::new(owned))
}

#[cfg(test)]
mod tests;
