//! Real ksni adapter + native notification delivery against a private daemon.
//! Never mutate DBUS_SESSION_BUS_ADDRESS in this process or touch the panel.
use super::*;
use dbus::{
    arg::{PropMap, RefArg, Variant},
    channel::{MatchingReceiver, Sender},
    message::MatchRule,
};
use std::sync::{
    atomic::{AtomicU8, AtomicUsize},
    mpsc,
};
fn until(mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "private bus condition timeout"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn event(rx: &mpsc::Receiver<Event>, wanted: Event) {
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while rx
        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .unwrap_or_else(|e| panic!("waiting for {wanted:?}: {e}"))
        != wanted
    {}
}
#[test]
fn private_bus_registration_host_loss_activation_menu_and_notification_deadline() {
    private_bus_checks(false);
}
#[test]
fn private_bus_canonical_owner_registration_rejects_stale_and_other_pid_tokens() {
    private_bus_checks(true);
}
fn private_bus_checks(canonical: bool) {
    if std::env::var_os("MCSM_PRIVATE_DESKTOP_TEST").is_none() {
        let name = if canonical {
            "tray_ksni::tests::private_bus_canonical_owner_registration_rejects_stale_and_other_pid_tokens"
        } else {
            "tray_ksni::tests::private_bus_registration_host_loss_activation_menu_and_notification_deadline"
        };
        let output = std::process::Command::new("dbus-run-session")
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("MCSM_PRIVATE_DESKTOP_TEST", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "private bus child:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let host = Arc::new(AtomicBool::new(false));
    // Foreign entries precede our item: they must not consume the bounded
    // own-service scan or cause payload reads on foreign connections.
    let items = Arc::new(Mutex::new(
        (0..1000)
            .map(|i| format!("org.example.Foreign{i}/StatusNotifierItem"))
            .collect::<Vec<_>>(),
    ));
    let registrations = Arc::new(Mutex::new(Vec::<String>::new()));
    let advertise = Arc::new(AtomicBool::new(true));
    let notifications = Arc::new(AtomicUsize::new(0));
    let notification_mode = Arc::new(AtomicU8::new(0));
    let (control, commands) = mpsc::channel::<u8>();
    let (started, rx) = mpsc::channel();
    let worker = {
        let host = host.clone();
        let items = items.clone();
        let count = notifications.clone();
        let mode = notification_mode.clone();
        let registrations = registrations.clone();
        let advertise = advertise.clone();
        std::thread::spawn(move || {
            let conn = dbus::blocking::Connection::new_session().unwrap();
            // Daemon is intentionally delayed. Its existence must not be guessed
            // from a successful thread spawn or an unhosted registration.
            conn.request_name("org.freedesktop.Notifications", false, true, false)
                .unwrap();
            let registered = items.clone();
            conn.start_receive(
                MatchRule::new_method_call(),
                Box::new(move |message, connection| {
                    let member = message.member().map(|s| s.to_string()).unwrap_or_default();
                    let reply = match member.as_str() {
                        "RegisterStatusNotifierItem" => {
                            let name: String = message.read1().unwrap();
                            let name = if canonical {
                                let (owner,): (String,) = connection
                                    .with_proxy(
                                        "org.freedesktop.DBus",
                                        "/org/freedesktop/DBus",
                                        Duration::from_millis(500),
                                    )
                                    .method_call(
                                        "org.freedesktop.DBus",
                                        "GetNameOwner",
                                        (name.as_str(),),
                                    )
                                    .unwrap();
                                format!("{owner}/StatusNotifierItem")
                            } else {
                                format!("{name}/StatusNotifierItem")
                            };
                            registrations.lock().unwrap().push(name.clone());
                            let mut items = registered.lock().unwrap();
                            if advertise.load(Ordering::Acquire) && !items.contains(&name) {
                                items.push(name);
                            }
                            Some(message.method_return())
                        }
                        "Get" => {
                            let (_interface, property): (String, String) = message.read2().unwrap();
                            match property.as_str() {
                                "IsStatusNotifierHostRegistered" => Some(
                                    message
                                        .method_return()
                                        .append1(Variant(host.load(Ordering::Acquire))),
                                ),
                                "RegisteredStatusNotifierItems" => Some(
                                    message
                                        .method_return()
                                        .append1(Variant(registered.lock().unwrap().clone())),
                                ),
                                _ => None,
                            }
                        }
                        "Notify" => {
                            count.fetch_add(1, Ordering::AcqRel);
                            if mode.load(Ordering::Acquire) == 0 {
                                Some(message.method_return().append1(1u32))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(reply) = reply {
                        let _ = connection.send(reply);
                    }
                    true
                }),
            );
            started.send(()).unwrap();
            loop {
                match commands.try_recv() {
                    Ok(0) => break,
                    Ok(1) => {
                        conn.request_name("org.kde.StatusNotifierWatcher", false, true, false)
                            .unwrap();
                    }
                    Ok(2) => {
                        items.lock().unwrap().clear();
                        conn.release_name("org.kde.StatusNotifierWatcher").unwrap();
                    }
                    _ => {}
                }
                conn.process(Duration::from_millis(10)).unwrap();
            }
        })
    };
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let (tx, rx) = mpsc::sync_channel(64);
    let handle = start(
        "ru",
        Arc::new(move |e| {
            let _ = tx.try_send(e);
        }),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!rx.try_iter().any(|e| e == Event::Ready(true))); // no watcher
    control.send(1).unwrap();
    until(|| !registrations.lock().unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!rx.try_iter().any(|e| e == Event::Ready(true))); // no host
    host.store(true, Ordering::Release);
    event(&rx, Event::Ready(true));
    let registered = registrations.lock().unwrap().last().unwrap().clone();
    let name = registered.split('/').next().unwrap().to_owned();
    let conn = dbus::blocking::Connection::new_session().unwrap();
    let item = conn.with_proxy(&name, "/StatusNotifierItem", Duration::from_secs(2));
    let title: String = item.get("org.kde.StatusNotifierItem", "Title").unwrap();
    assert_eq!(title, "BrassMC");
    let pixmaps: Vec<(i32, i32, Vec<u8>)> = item
        .get("org.kde.StatusNotifierItem", "IconPixmap")
        .unwrap();
    assert_eq!(pixmaps[0], (64, 64, ARGB.to_vec()));
    for member in ["Activate", "SecondaryActivate"] {
        let result: Result<(), _> =
            item.method_call("org.kde.StatusNotifierItem", member, (0i32, 0i32));
        result.unwrap();
        event(&rx, Event::Show);
    }
    let menu_path: dbus::Path<'static> = item.get("org.kde.StatusNotifierItem", "Menu").unwrap();
    let menu = conn.with_proxy(&name, menu_path, Duration::from_secs(2));
    type Layout = (u32, (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>));
    let layout: Layout = menu
        .method_call(
            "com.canonical.dbusmenu",
            "GetLayout",
            (0i32, -1i32, Vec::<String>::new()),
        )
        .unwrap();
    let mut actions = Vec::new();
    for child in layout.1 .2 {
        let mut fields = child.0.as_iter().unwrap();
        let id = fields.next().unwrap().as_i64().unwrap() as i32;
        let mut props = fields.next().unwrap().as_iter().unwrap();
        let mut label = None;
        while let Some(key) = props.next() {
            let value = props.next().unwrap();
            if key.as_str() == Some("label") {
                label = value.as_str().map(str::to_owned);
            }
        }
        if let Some(label) = label {
            actions.push((id, label));
        }
    }
    for (label, wanted) in [("Открыть BrassMC", Event::Show), ("Выход", Event::Quit)] {
        let id = actions.iter().find(|(_, v)| v == label).unwrap().0;
        let result: Result<(), _> = menu.method_call(
            "com.canonical.dbusmenu",
            "Event",
            (id, "clicked", Variant(0i32), 0u32),
        );
        result.unwrap();
        event(&rx, wanted);
    }
    control.send(2).unwrap();
    event(&rx, Event::Ready(false));
    control.send(1).unwrap();
    event(&rx, Event::Ready(true));
    // Registration retained is insufficient when the host disappears.
    host.store(false, Ordering::Release);
    event(&rx, Event::Ready(false));
    handle.shutdown();
    drop(handle);
    until(|| {
        let reply: Result<String, _> = item.get("org.kde.StatusNotifierItem", "Id");
        reply.is_err()
    });
    if canonical {
        // A live different token in the same PID and a stale unique owner do
        // not acknowledge a new generation. Only its advertised connection
        // and exact token can do so; no Ready setter or mock adapter is used.
        host.store(true, Ordering::Release);
        items.lock().unwrap().push(registered);
        let (tx, decoy_events) = mpsc::sync_channel(64);
        let decoy = start(
            "ru",
            Arc::new(move |e| {
                let _ = tx.try_send(e);
            }),
        )
        .unwrap();
        event(&decoy_events, Event::Ready(true));
        advertise.store(false, Ordering::Release);
        let before = registrations.lock().unwrap().len();
        let (tx, replacement_events) = mpsc::sync_channel(64);
        let replacement = start(
            "ru",
            Arc::new(move |e| {
                let _ = tx.try_send(e);
            }),
        )
        .unwrap();
        until(|| registrations.lock().unwrap().len() > before);
        let replacement_entry = registrations.lock().unwrap().last().unwrap().clone();
        std::thread::sleep(Duration::from_millis(2100));
        assert!(
            !replacement_events
                .try_iter()
                .any(|e| e == Event::Ready(true)),
            "same PID, different token/stale owner must not acknowledge replacement"
        );
        items.lock().unwrap().push(replacement_entry.clone());
        event(&replacement_events, Event::Ready(true));
        items
            .lock()
            .unwrap()
            .retain(|item| item != &replacement_entry);
        event(&replacement_events, Event::Ready(false));
        items.lock().unwrap().push(replacement_entry);
        event(&replacement_events, Event::Ready(true));
        replacement.shutdown();
        decoy.shutdown();
        drop((replacement, decoy));
    }
    // Native delivery tested only on this private Notifications daemon.
    let d = crate::services::notify::Dispatcher::native();
    let mut s = crate::services::settings::Settings {
        notify_desktop: false,
        ..Default::default()
    };
    d.submit(&s, "fixture", crate::services::notify::Event::Test);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(notifications.load(Ordering::Acquire), 0);
    s.notify_desktop = true;
    d.submit(&s, "fixture", crate::services::notify::Event::Test);
    until(|| notifications.load(Ordering::Acquire) == 1 && d.pending() == 0);
    assert!(!d.failed());
    notification_mode.store(1, Ordering::Release);
    let begin = std::time::Instant::now();
    d.submit(&s, "fixture", crate::services::notify::Event::Test);
    until(|| d.pending() == 0);
    assert!(d.failed());
    assert!(begin.elapsed() < Duration::from_secs(4));
    control.send(0).unwrap();
    worker.join().unwrap();
}
