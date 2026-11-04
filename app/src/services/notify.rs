//! Bounded best-effort OS delivery. Callers supply the *committed* policy.
use super::settings::Settings;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, RwLock,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    Stop,
    Crash,
    Backup,
    Test,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub title: String,
    pub body: String,
}
pub trait Backend: Send + Sync + 'static {
    /// Implementations must finish within a bounded deadline. Native Linux
    /// delivery uses a two-second D-Bus method-call deadline, not toast TTL.
    fn deliver(&self, message: Message) -> Result<(), String>;
}
#[derive(Clone, Default)]
pub struct Dispatcher {
    tx: Option<mpsc::SyncSender<Message>>,
    pending: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
}
pub fn message(s: &Settings, name: &str, event: Event) -> Option<Message> {
    let enabled = match event {
        Event::Start => s.notify_on_start,
        Event::Stop => s.notify_on_stop,
        Event::Crash => s.notify_on_crash,
        Event::Backup => s.notify_on_backup,
        Event::Test => true,
    };
    if !s.notify_desktop || !enabled {
        return None;
    }
    let ru = s.lang == "ru";
    let title = match (event, ru) {
        (Event::Start, false) => "Server started",
        (Event::Start, true) => "Сервер запущен",
        (Event::Stop, false) => "Server stopped",
        (Event::Stop, true) => "Сервер остановлен",
        (Event::Crash, false) => "Server crashed",
        (Event::Crash, true) => "Сервер аварийно завершён",
        (Event::Backup, false) => "Backup finished",
        (Event::Backup, true) => "Резервная копия создана",
        (Event::Test, false) => "Test notification",
        (Event::Test, true) => "Проверка уведомлений",
    };
    let name = if event == Event::Test {
        "MC Server Manager"
    } else {
        name
    };
    let body = name
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Some(Message {
        title: title.into(),
        body,
    })
}
impl Dispatcher {
    /// One serial worker, at most 32 queued messages + one RPC. Dropping the
    /// last sender drains at most that bounded queue; no task per toast.
    pub fn with_backend(backend: Arc<dyn Backend>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Message>(32);
        let this = Self {
            tx: Some(tx),
            ..Default::default()
        };
        let pending = this.pending.clone();
        let failed = this.failed.clone();
        if std::thread::Builder::new()
            .name("desktop-notifications".into())
            .spawn(move || {
                for message in rx {
                    failed.store(backend.deliver(message).is_err(), Ordering::Release);
                    pending.fetch_sub(1, Ordering::AcqRel);
                }
            })
            .is_err()
        {
            this.failed.store(true, Ordering::Release);
        }
        this
    }
    pub fn native() -> Self {
        Self::with_backend(Arc::new(Native))
    }
    pub fn submit(&self, settings: &Settings, name: &str, event: Event) {
        let Some(message) = message(settings, name, event) else {
            return;
        };
        let Some(tx) = &self.tx else { return };
        self.pending.fetch_add(1, Ordering::AcqRel);
        if tx.try_send(message).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            self.failed.store(true, Ordering::Release);
        }
    }
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::Acquire)
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}
struct Native;
impl Backend for Native {
    fn deliver(&self, m: Message) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            let conn = dbus::blocking::Connection::new_session()
                .map_err(|_| "Notification bus unavailable")?;
            let proxy = conn.with_proxy(
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                std::time::Duration::from_secs(2),
            );
            let hints: std::collections::HashMap<
                String,
                dbus::arg::Variant<Box<dyn dbus::arg::RefArg>>,
            > = Default::default();
            let result: Result<(u32,), _> = proxy.method_call(
                "org.freedesktop.Notifications",
                "Notify",
                (
                    "MC Server Manager",
                    0u32,
                    "",
                    m.title,
                    m.body,
                    Vec::<String>::new(),
                    hints,
                    -1i32,
                ),
            );
            result
                .map(|_| ())
                .map_err(|_| "Notification delivery failed".into())
        }
        #[cfg(not(target_os = "linux"))]
        {
            notify_rust::Notification::new()
                .summary(&m.title)
                .body(&m.body)
                .appname("MC Server Manager")
                .show()
                .map(|_| ())
                .map_err(|_| "Notification delivery failed".into())
        }
    }
}
/// Shared by service entry points, independent of any frontend/event loop.
#[derive(Clone)]
pub struct Policy {
    pub settings: Arc<RwLock<Settings>>,
    pub dispatcher: Dispatcher,
}
impl Policy {
    pub fn submit(&self, root: &std::path::Path, name: &str, event: Event) {
        let settings = self
            .settings
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let configured = settings.servers_dir();
        let current = configured == root
            || configured
                .canonicalize()
                .ok()
                .zip(root.canonicalize().ok())
                .is_some_and(|(a, b)| a == b);
        if current {
            self.dispatcher.submit(&settings, name, event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_truth_matrix_localization_and_bounded_markup() {
        for master in [false, true] {
            for bits in 0..16 {
                for (index, event) in [
                    Event::Start,
                    Event::Stop,
                    Event::Crash,
                    Event::Backup,
                    Event::Test,
                ]
                .into_iter()
                .enumerate()
                {
                    let mut s = Settings {
                        notify_desktop: master,
                        notify_on_start: bits & 1 != 0,
                        notify_on_stop: bits & 2 != 0,
                        notify_on_crash: bits & 4 != 0,
                        notify_on_backup: bits & 8 != 0,
                        ..Default::default()
                    };
                    assert_eq!(
                        message(&s, "fixture", event).is_some(),
                        master && (bits & (1 << index) != 0 || event == Event::Test)
                    );
                    s.notify_desktop = true;
                    s.notify_on_start = true;
                    s.lang = "ru".into();
                    let m = message(&s, "<&>\n", Event::Start).unwrap();
                    assert_eq!(m.title, "Сервер запущен");
                    assert_eq!(m.body, "&lt;&amp;&gt;");
                    assert!(
                        message(&s, &"x".repeat(9000), Event::Start)
                            .unwrap()
                            .body
                            .len()
                            <= 256
                    );
                }
            }
        }
    }
    #[test]
    fn delivery_queue_is_bounded_and_failures_are_best_effort() {
        struct Block(std::sync::Mutex<mpsc::Receiver<()>>);
        impl Backend for Block {
            fn deliver(&self, _: Message) -> Result<(), String> {
                let _ = self.0.lock().unwrap().recv();
                Err("injected OS failure".into())
            }
        }
        let (release, wait) = mpsc::channel();
        let d = Dispatcher::with_backend(Arc::new(Block(std::sync::Mutex::new(wait))));
        let s = Settings {
            notify_desktop: true,
            ..Default::default()
        };
        for _ in 0..1000 {
            d.submit(&s, "fixture", Event::Test);
        }
        assert!(d.pending() <= 33);
        assert!(d.failed());
        drop(release);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while d.pending() > 0 && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(d.pending(), 0);
    }
}
