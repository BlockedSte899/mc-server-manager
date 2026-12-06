use crate::{AppWindow, Nav, ServerBackupsModel, ServerView, WorldsModel};
use slint::ComponentHandle;

pub(crate) fn blocked(app: &AppWindow) -> bool {
    let m = app.global::<ServerBackupsModel>();
    m.get_busy() || !m.get_confirm_kind().is_empty()
}

pub(crate) fn navigation_blocked(app: &AppWindow) -> bool {
    blocked(app)
        || !app
            .global::<ServerBackupsModel>()
            .get_restore_warning()
            .is_empty()
}

pub(crate) fn worlds_blocked(app: &AppWindow) -> bool {
    let m = app.global::<WorldsModel>();
    m.get_busy() || m.get_saving_auto() || !m.get_confirm_kind().is_empty() || m.get_mr_dialog()
}

pub(crate) fn blocks_server_action(app: &AppWindow, id: &str) -> bool {
    !app.global::<ServerBackupsModel>()
        .get_restore_warning()
        .is_empty()
        || (app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_server_id() == id
            && (blocked(app) || worlds_blocked(app)))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn connect(
    app: &AppWindow,
    _: std::sync::Arc<crate::app_core::CoreState>,
    _: crate::server_view::ServerBridge,
) {
    let m = app.global::<ServerBackupsModel>();
    m.set_supported(false);
    let weak = app.as_weak();
    m.on_select_track(move |server| {
        if let Some(app) = weak.upgrade() {
            app.global::<ServerBackupsModel>().set_server_track(server);
        }
    });
    let weak = app.as_weak();
    m.on_close(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ServerBackupsModel>().set_server_track(false);
        }
    });
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::{
        app_core::CoreState,
        services::server::{backups, runtime, worlds},
        ServerBackupRow, ToastsModel,
    };
    use slint::{ModelRc, VecModel, Weak};
    use std::{
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc, Mutex,
        },
        time::SystemTime,
    };

    #[derive(Clone)]
    struct Scope {
        id: String,
        epoch: u64,
        revision: u64,
    }
    enum Action {
        Create,
        Delete(backups::Entry),
        Restore(backups::Entry),
        Save(backups::Policy, backups::Policy),
    }
    #[derive(Default)]
    struct Session {
        loaded: Option<Loaded>,
        confirm: Option<(Scope, backups::Target, Action)>,
    }
    struct Loaded {
        scope: Scope,
        target: backups::Target,
        policy: backups::Policy,
        entries: Vec<backups::Entry>,
    }
    #[derive(Clone)]
    struct Controller {
        weak: Weak<AppWindow>,
        core: Arc<CoreState>,
        dashboard: crate::server_view::ServerBridge,
        data: Arc<Mutex<Session>>,
        revision: Arc<AtomicU64>,
        restore_ops: backups::RestoreOps,
    }
    const CHANGED: &str = "Backup or server folder changed; refresh and try again";
    const IO: &str = "Could not read or write full server backup data";
    fn error(app: &AppWindow, err: &str) {
        app.global::<ServerBackupsModel>()
            .set_error(crate::settings_view::translate(app, err).into());
    }
    fn toast(app: &AppWindow, message: &str, kind: &str) {
        app.global::<ToastsModel>().invoke_push(
            crate::settings_view::translate(app, message).into(),
            kind.into(),
        );
    }
    fn warn(app: &AppWindow, warning: backups::RestoreWarning) {
        let tr = |text: &str| crate::settings_view::translate(app, text);
        let lead = match warning.issue {
            backups::RestoreIssue::Durability => {
                "Restore applied, but the filesystem did not confirm durable replacement. The previous tree was kept."
            }
            backups::RestoreIssue::Cleanup => {
                "Restore applied, but cleanup of the previous tree failed. Remaining files may be incomplete."
            }
        };
        let recovery =
            tr("Recovery backup: {0}").replace("{0}", &warning.recovery.to_string_lossy());
        let mut message = format!("{}\n{}", tr(lead), recovery);
        if let Some(path) = warning.old_tree {
            let old = tr("Previous tree: {0}").replace("{0}", &path.to_string_lossy());
            message.push('\n');
            message.push_str(&old);
        }
        app.global::<ServerBackupsModel>()
            .set_restore_warning(message.into());
    }
    impl Controller {
        fn session(&self) -> std::sync::MutexGuard<'_, Session> {
            self.data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
        fn on_route(&self, app: &AppWindow) -> bool {
            let v = app.global::<ServerView>();
            app.global::<Nav>().get_current_screen() == "server"
                && v.get_active_tab() == "backups"
                && !v.get_is_proxy()
                && !v.get_action_open()
                && self.core.ui_visible.load(Ordering::Acquire)
                && !self.core.quitting.load(Ordering::Acquire)
        }
        fn current(&self, app: &AppWindow, s: &Scope) -> bool {
            self.core.directory_epoch.load(Ordering::Acquire) == s.epoch
                && self.revision.load(Ordering::Acquire) == s.revision
                && app.global::<ServerView>().get_server_id() == s.id
                && app.global::<ServerView>().get_active_tab() == "backups"
                && app.global::<Nav>().get_current_screen() == "server"
                && app.global::<ServerBackupsModel>().get_server_track()
        }
        fn admitted(&self, s: &Scope) -> Result<(), String> {
            if self.core.directory_epoch.load(Ordering::Acquire) != s.epoch
                || self.revision.load(Ordering::Acquire) != s.revision
            {
                return Err(CHANGED.into());
            }
            if self.core.quitting.load(Ordering::Acquire) {
                return Err("Operation cancelled".into());
            }
            Ok(())
        }
        fn scope(&self, app: &AppWindow) -> Scope {
            Scope {
                id: app.global::<ServerView>().get_server_id().into(),
                epoch: self.core.directory_epoch.load(Ordering::Acquire),
                revision: self.revision.load(Ordering::Acquire),
            }
        }
        fn cancel(&self, app: &AppWindow) {
            self.session().confirm = None;
            let m = app.global::<ServerBackupsModel>();
            m.set_confirm_kind("".into());
            m.set_confirm_target("".into());
            m.set_confirm_age("".into());
        }
        fn close(&self, app: &AppWindow) {
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.cancel(app);
            self.session().loaded = None;
            let m = app.global::<ServerBackupsModel>();
            m.set_server_track(false);
            m.set_ready(false);
            m.set_loading(false);
            m.set_busy(false);
            m.set_error("".into());
            m.set_days("0".into());
            m.set_keep("0".into());
            m.set_history(ModelRc::default());
        }
        fn select(&self, app: &AppWindow, server: bool) {
            if !self.on_route(app) || blocked(app) || worlds_blocked(app) {
                return;
            }
            let m = app.global::<ServerBackupsModel>();
            m.set_server_track(server);
            if server && !m.get_ready() {
                self.load(app);
            }
        }
        fn load(&self, app: &AppWindow) {
            let m = app.global::<ServerBackupsModel>();
            if !self.on_route(app)
                || blocked(app)
                || worlds_blocked(app)
                || !m.get_server_track()
                || m.get_loading()
            {
                return;
            }
            self.revision.fetch_add(1, Ordering::AcqRel);
            let s = self.scope(app);
            m.set_loading(true);
            m.set_ready(false);
            m.set_error("".into());
            let controller = self.clone();
            tokio::spawn(async move {
                let root = controller.core.settings.lock().await.servers_dir();
                let id = s.id.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let target = backups::Target::open(&root, &id)?;
                    let (policy, entries) = backups::load(&target)?;
                    Ok::<_, String>((target, policy, entries))
                })
                .await
                .map_err(|_| IO.to_string())
                .and_then(|r| r);
                let _ = controller.weak.clone().upgrade_in_event_loop(move |app| {
                    let m = app.global::<ServerBackupsModel>();
                    if !controller.current(&app, &s) {
                        if controller.revision.load(Ordering::Acquire) == s.revision {
                            m.set_loading(false);
                        }
                        return;
                    }
                    m.set_loading(false);
                    match result {
                        Ok((target, policy, entries)) => {
                            m.set_days(policy.days.to_string().into());
                            m.set_keep(policy.keep.to_string().into());
                            controller.render(&app, &entries);
                            controller.session().loaded = Some(Loaded {
                                scope: s,
                                target,
                                policy,
                                entries,
                            });
                            m.set_ready(true);
                        }
                        Err(e) => error(&app, &e),
                    }
                });
            });
        }
        fn render(&self, app: &AppWindow, entries: &[backups::Entry]) {
            app.global::<ServerBackupsModel>()
                .set_history(ModelRc::new(VecModel::from(
                    entries
                        .iter()
                        .map(|e| ServerBackupRow {
                            name: e.name().into(),
                            kind: crate::settings_view::translate(app, e.kind().label()).into(),
                        })
                        .collect::<Vec<_>>(),
                )));
        }
        fn ready(&self, app: &AppWindow) -> bool {
            let m = app.global::<ServerBackupsModel>();
            self.on_route(app)
                && m.get_server_track()
                && m.get_ready()
                && !blocked(app)
                && !worlds_blocked(app)
        }
        fn request(&self, app: &AppWindow, kind: &str, name: &str) {
            if !self.ready(app) {
                return;
            }
            let m = app.global::<ServerBackupsModel>();
            let (s, target, policy, entry) = {
                let d = self.session();
                let Some(loaded) = d.loaded.as_ref() else {
                    return;
                };
                (
                    loaded.scope.clone(),
                    loaded.target.clone(),
                    loaded.policy,
                    loaded.entries.iter().find(|e| e.name() == name).cloned(),
                )
            };
            if !self.current(app, &s) {
                m.set_ready(false);
                error(app, CHANGED);
                return;
            }
            let mut age = String::new();
            let (action, warning) = match (kind, entry) {
                ("create", _) => (Action::Create, false),
                ("restore", Some(e)) => (Action::Restore(e), true),
                ("delete", Some(e)) => (Action::Delete(e), true),
                ("save", _) => {
                    let draft = worlds::parse_days(m.get_days().as_str()).and_then(|days| {
                        worlds::parse_days(m.get_keep().as_str())
                            .map(|keep| backups::Policy { days, keep })
                    });
                    let draft = match draft {
                        Ok(d) => d,
                        Err(e) => {
                            error(app, &e);
                            return;
                        }
                    };
                    age = draft.keep.to_string();
                    (
                        Action::Save(policy, draft),
                        backups::tightens(policy.keep, draft.keep),
                    )
                }
                _ => return,
            };
            if matches!(action, Action::Create | Action::Restore(_))
                && app.global::<ServerView>().get_status() != "stopped"
            {
                error(app, "Stop the server before this operation");
                return;
            }
            if warning {
                let scope = format!("{} [{}]", target.name, target.id);
                m.set_confirm_target(
                    if name.is_empty() {
                        scope
                    } else {
                        format!("{name} → {scope}")
                    }
                    .into(),
                );
                m.set_confirm_age(age.into());
                self.session().confirm = Some((s, target, action));
                m.set_confirm_kind(kind.into());
            } else {
                self.run(app, s, target, action);
            }
        }
        fn confirm(&self, app: &AppWindow) {
            let ticket = self.session().confirm.take();
            self.cancel(app);
            if let Some((s, target, action)) = ticket {
                if self.current(app, &s) && self.ready(app) {
                    self.run(app, s, target, action);
                }
            }
        }
        fn run(&self, app: &AppWindow, s: Scope, target: backups::Target, action: Action) {
            let m = app.global::<ServerBackupsModel>();
            m.set_busy(true);
            m.set_error("".into());
            let c = self.clone();
            tokio::spawn(async move {
                let replacing = matches!(action, Action::Restore(_));
                let outcome = match action {
                    Action::Restore(_) => "Full server restored",
                    Action::Delete(_) => "Backup deleted",
                    Action::Create => "Backup created",
                    Action::Save(_, _) => "Backup schedule saved",
                };
                let result = async {
                    let stopped = replacing || matches!(action, Action::Create);
                    let settings = c.core.settings.lock().await;
                    c.admitted(&s)?;
                    let lease =
                        runtime::reserve(&c.core.process, &settings, &s.id, stopped).await?;
                    let parent = settings.servers_dir();
                    drop(settings);
                    let c = c.clone();
                    let s = s.clone();
                    tokio::task::spawn_blocking(move || {
                        let guard = || c.admitted(&s);
                        let mut refresh = None;
                        let mut restored = None;
                        match action {
                            Action::Restore(e) => {
                                restored = Some(backups::restore_reserved(
                                    &target,
                                    &e,
                                    SystemTime::now(),
                                    guard,
                                    &lease,
                                    &c.restore_ops,
                                )?);
                                c.core.servers_revision.fetch_add(1, Ordering::AcqRel);
                            }
                            Action::Delete(e) => backups::delete(&target, &e, guard)?,
                            Action::Save(old, new) => {
                                backups::save_policy(&target, old, new, guard)?;
                                refresh = Some(new);
                            }
                            Action::Create => {
                                backups::create(&target, SystemTime::now(), guard)?;
                                crate::services::notify::Policy {
                                    settings: c.core.committed.clone(),
                                    dispatcher: c.core.notifications.clone(),
                                }
                                .submit(
                                    &parent,
                                    &target.name,
                                    crate::services::notify::Event::Backup,
                                );
                            }
                        }
                        let readback = (!replacing).then(|| backups::load(&target));
                        // Hold admission through UI invalidation after a successful swap.
                        Ok::<_, String>((lease, target, readback, refresh, restored))
                    })
                    .await
                    .map_err(|_| IO.to_string())?
                }
                .await;
                let _ = c.weak.clone().upgrade_in_event_loop(move |app| {
                    let m = app.global::<ServerBackupsModel>();
                    let current = c.current(&app, &s);
                    if !current {
                        if c.revision.load(Ordering::Acquire) == s.revision {
                            m.set_busy(false);
                            m.set_ready(false);
                        }
                    } else {
                        m.set_busy(false);
                    }
                    match result {
                        Err(e) if current => error(&app, &e),
                        Err(e) => toast(&app, &e, "error"),
                        Ok((_lease, target, readback, saved, restored)) => {
                            if let Some(restored) = restored {
                                // Replacing the selected ID invalidates its Heads even
                                // if the tab or controller generation changed.
                                c.dashboard.backup_restored(&app, &s.id);
                                match restored {
                                    backups::RestoreOutcome::Applied => {
                                        toast(&app, outcome, "success")
                                    }
                                    backups::RestoreOutcome::AppliedWarning(warning) => {
                                        warn(&app, warning)
                                    }
                                }
                                return;
                            }
                            if !current {
                                return;
                            }
                            if let Some(result) = readback {
                                match result {
                                    Ok((policy, entries)) => {
                                        if let Some(saved) = saved {
                                            m.set_days(saved.days.to_string().into());
                                            m.set_keep(saved.keep.to_string().into());
                                        }
                                        c.render(&app, &entries);
                                        c.session().loaded = Some(Loaded {
                                            scope: s,
                                            target,
                                            policy,
                                            entries,
                                        });
                                    }
                                    Err(e) => {
                                        m.set_ready(false);
                                        error(&app, &e);
                                        return;
                                    }
                                }
                            }
                            toast(&app, outcome, "success");
                        }
                    }
                });
            });
        }
    }
    pub(super) fn connect(
        app: &AppWindow,
        core: Arc<CoreState>,
        dashboard: crate::server_view::ServerBridge,
        restore_ops: backups::RestoreOps,
    ) {
        let c = Controller {
            weak: app.as_weak(),
            core,
            dashboard,
            data: Arc::default(),
            revision: Arc::default(),
            restore_ops,
        };
        let m = app.global::<ServerBackupsModel>();
        macro_rules! bind {
            ($callback:ident, || $operation:expr) => {
                bind!($callback, | | $operation)
            };
            ($callback:ident, |$($arg:ident),*| $operation:expr) => {{
                let c = c.clone();
                m.$callback(move |$($arg),*| {
                    if let Some(app) = c.weak.upgrade() {
                        ($operation)(&c, &app, $($arg),*);
                    }
                });
            }};
        }
        bind!(on_select_track, |server| Controller::select);
        bind!(on_close, || Controller::close);
        bind!(on_cancel, || Controller::cancel);
        bind!(on_retry, || Controller::load);
        bind!(on_confirm, || Controller::confirm);
        bind!(on_request, |kind, name| {
            |c: &Controller, a: &AppWindow, kind: slint::SharedString, name: slint::SharedString| {
                c.request(a, &kind, &name)
            }
        });
        bind!(on_create, || |c: &Controller, a: &AppWindow| c
            .request(a, "create", ""));
        bind!(on_save, || |c: &Controller, a: &AppWindow| c
            .request(a, "save", ""));
    }
}
#[cfg(target_os = "linux")]
pub(crate) fn connect(
    app: &AppWindow,
    core: std::sync::Arc<crate::app_core::CoreState>,
    dashboard: crate::server_view::ServerBridge,
) {
    linux::connect(
        app,
        core,
        dashboard,
        crate::services::server::backups::RestoreOps::NATIVE,
    );
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use crate::{
        app_core::CoreState,
        services::{server::runtime, settings::Settings},
        ConfigModel, Nav, ServerView, ServersModel, WorldsModel,
    };
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, WindowEvent};
    use slint::Model;
    use std::{fs, sync::Arc, time::Duration};

    fn key(app: &AppWindow, text: impl Into<slint::SharedString>) {
        let text = text.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    async fn raw_start_delete_blocked(app: &AppWindow, core: &CoreState, live: &std::path::Path) {
        let before = app.get_toast_count();
        let configuration = core.process.configuration.lock().await;
        let m = app.global::<ServersModel>();
        m.invoke_start("alpha".into());
        m.invoke_delete("alpha".into());
        drop(configuration);
        // An incorrectly admitted Start would report a missing JAR, and an
        // incorrectly admitted Delete would remove the inert fixture.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(app.get_toast_count(), before);
        assert!(live.is_dir());
        assert!(core.process.running.lock().await.is_empty());
    }

    async fn until(mut check: impl FnMut() -> bool) {
        for _ in 0..500 {
            if check() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("backup controller did not settle");
    }

    // Run on the existing production bridge test event loop. Slint installs
    // one integration platform per process, even for serial workspace tests.
    pub(crate) async fn production_full_backups_own_confirmations_reservations_and_dashboard_replacement(
    ) {
        let temp = tempfile::tempdir().unwrap();
        let live = temp.path().join("alpha");
        fs::create_dir_all(live.join("world/region")).unwrap();
        fs::write(live.join("server.json"), br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false}"#).unwrap();
        let state = live.join("fixture.txt");
        fs::write(&state, b"first").unwrap();
        let settings = Settings {
            servers_dir: temp.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let core = Arc::new(CoreState::new(settings.clone()));
        let app = AppWindow::new().unwrap();
        app.show().unwrap(); // display-free integration test platform
        let (_sink, _bridge) = crate::bridge::connect(&app, core.clone());
        app.global::<ServersModel>()
            .invoke_open_server("alpha".into());
        app.global::<ServerView>()
            .invoke_select_tab("backups".into());
        let w = app.global::<WorldsModel>();
        let m = app.global::<ServerBackupsModel>();
        until(|| w.get_ready() && w.get_auto_ready()).await;
        w.set_auto_keep("7".into());
        w.invoke_save_auto();
        assert_eq!(w.get_confirm_kind(), "retention");
        raw_start_delete_blocked(&app, &core, &live).await;
        let start = ElementHandle::find_by_element_id(&app, "ServerScreen::start-stop")
            .next()
            .unwrap();
        start.invoke_accessible_default_action();
        key(&app, Key::Return);
        assert_eq!(
            w.get_confirm_kind(),
            "",
            "initial Return cancels Worlds warning"
        );
        assert!(!w.get_saving_auto());
        assert!(live.is_dir());
        // Replacement has the exact same ID, path, metadata bytes and old
        // keep value. Re-snapshotting only at Confirm would authorize it.
        w.invoke_save_auto();
        assert_eq!(w.get_confirm_kind(), "retention");
        let former = temp.path().join("old-alpha");
        fs::rename(&live, &former).unwrap();
        fs::create_dir(&live).unwrap();
        fs::rename(former.join("world"), live.join("world")).unwrap();
        fs::copy(former.join("server.json"), live.join("server.json")).unwrap();
        fs::copy(former.join("fixture.txt"), &state).unwrap();
        let raw = fs::read(live.join("server.json")).unwrap();
        w.invoke_confirm();
        until(|| !w.get_saving_auto()).await;
        assert!(!w.get_auto_error().is_empty());
        assert_eq!(fs::read(live.join("server.json")).unwrap(), raw);
        app.global::<ServerView>().invoke_back();
        app.global::<ServersModel>()
            .invoke_open_server("alpha".into());
        app.global::<ServerView>()
            .invoke_select_tab("backups".into());
        until(|| w.get_ready() && w.get_auto_ready()).await;
        w.set_auto_days("42".into());
        m.invoke_select_track(true);
        until(|| m.get_ready()).await;
        m.invoke_select_track(false);
        assert_eq!(w.get_auto_days(), "42");
        w.invoke_select_manual_world("world".into(), true);
        assert_eq!(w.get_manual_count(), 1);
        let settings_gate = core.settings.lock().await;
        w.invoke_create_manual();
        assert!(w.get_busy());
        raw_start_delete_blocked(&app, &core, &live).await;
        drop(settings_gate);
        until(|| w.get_backup_count() == 1 && !w.get_busy()).await;
        m.invoke_select_track(true);
        assert_eq!(
            m.get_history().row_count(),
            0,
            "world copy is not a server copy"
        );
        let lease = runtime::reserve(&core.process, &settings, "alpha", false)
            .await
            .unwrap();
        m.invoke_create();
        until(|| !m.get_busy()).await;
        assert!(!m.get_error().is_empty());
        assert_eq!(m.get_history().row_count(), 0);
        assert!(crate::services::server::manager::delete_server(
            &crate::services::events::StderrSink,
            &core.process,
            &settings,
            "alpha"
        )
        .await
        .unwrap_err()
        .contains("being changed"));
        assert!(live.is_dir());
        let meta = crate::services::server::manager::find_server(&settings, "alpha").unwrap();
        assert!(crate::services::server::process::start(
            Arc::new(crate::services::events::StderrSink),
            core.ui_visible.clone(),
            &core.process,
            core.system.clone(),
            &settings,
            &meta,
            core.players.clone(),
        )
        .await
        .unwrap_err()
        .contains("being changed"));
        drop(lease);
        // Fence the UI job before it can get its backend reservation: busy
        // protection must also work during the pre-admission interval.
        let settings_gate = core.settings.lock().await;
        m.invoke_create();
        assert!(m.get_busy());
        raw_start_delete_blocked(&app, &core, &live).await;
        drop(settings_gate);
        until(|| !m.get_busy()).await;
        let entry = m.get_history().row_data(0).expect("published backup");
        m.set_keep("5".into());
        let policy = temp.path().join(".mcsm-server-backups/alpha/policy.json");
        m.invoke_save();
        assert_eq!(m.get_confirm_kind(), "save");
        assert!(!policy.exists());
        raw_start_delete_blocked(&app, &core, &live).await;
        key(&app, Key::Return);
        assert_eq!(
            m.get_confirm_kind(),
            "",
            "initial Return cancels Server warning"
        );
        assert!(!m.get_busy());
        assert!(!policy.exists());
        m.invoke_save();
        m.set_keep("1".into());
        m.invoke_confirm();
        until(|| !m.get_busy()).await;
        assert_eq!(m.get_keep(), "5", "Confirm uses captured retention");
        fs::write(&state, b"later").unwrap();
        m.invoke_request("delete".into(), entry.name.clone());
        assert_eq!(m.get_confirm_kind(), "delete");
        m.invoke_cancel();
        assert_eq!(m.get_history().row_count(), 1);
        for size in [(940., 620.), (1280., 820.)] {
            app.window()
                .set_size(slint::LogicalSize::new(size.0, size.1));
            let find = |id| ElementHandle::find_by_element_id(&app, id).next().unwrap();
            let restore = find("ServerBackupsPage::restore");
            assert!(restore
                .accessible_label()
                .unwrap()
                .contains(entry.name.as_str()));
            restore.invoke_accessible_default_action();
            assert_eq!(m.get_confirm_kind(), "restore");
            let cancel = find("ServerBackupConfirm::cancel");
            let confirm = find("ServerBackupConfirm::confirm");
            for button in [cancel, confirm] {
                let at = button.absolute_position();
                let extent = button.size();
                assert!(at.x >= 0. && at.y >= 0.);
                assert!(at.x + extent.width <= size.0 && at.y + extent.height <= size.1);
            }
            assert_eq!(fs::read(&state).unwrap(), b"later");
            app.global::<ServerView>().invoke_back();
            assert_eq!(app.global::<Nav>().get_current_screen(), "server");
            find("ServerScreen::start-stop").invoke_accessible_default_action();
            find("ServerScreen::delete").invoke_accessible_default_action();
            key(&app, Key::Tab);
            key(&app, Key::Tab);
            key(&app, Key::Return);
            assert_eq!(
                m.get_confirm_kind(),
                "",
                "tab traversal wraps back to Cancel"
            );
            assert!(!m.get_busy() && !app.global::<ServerView>().get_action_open());
        }
        app.global::<ConfigModel>().set_dirty(true);
        m.invoke_request("restore".into(), entry.name);
        m.invoke_confirm();
        until(|| app.global::<Nav>().get_current_screen() == "servers" || !m.get_busy()).await;
        assert_eq!(
            app.global::<Nav>().get_current_screen(),
            "servers",
            "{}",
            m.get_error()
        );
        assert!(!app.global::<ConfigModel>().get_dirty());
        assert_eq!(fs::read(&state).unwrap(), b"first");
        assert!(
            policy.exists(),
            "independent policy survives live replacement"
        );
        // Preserve existing standalone list commands outside backup scope.
        let list = app.global::<ServersModel>();
        list.invoke_start("alpha".into());
        until(|| {
            app.global::<crate::ToastsModel>()
                .get_items()
                .iter()
                .any(|t| t.kind == "error" && t.message.contains("server jar not found"))
        })
        .await;
        list.invoke_delete("alpha".into());
        until(|| !live.exists()).await;
        app.hide().unwrap();
    }

    pub(crate) async fn applied_cleanup_warning_survives_dashboard_and_reopening_console() {
        use crate::services::server::{backups, process};
        let temp = tempfile::tempdir().unwrap();
        let live = temp.path().join("alpha");
        fs::create_dir(&live).unwrap();
        fs::write(live.join("server.json"), br#"{"id":"alpha","name":"Alpha","core":"vanilla","java":21,"mc_version":"1.20.4","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false}"#).unwrap();
        let settings = Settings {
            servers_dir: temp.path().to_string_lossy().into(),
            notify_desktop: false,
            ..Default::default()
        };
        let t = backups::Target::open(temp.path(), "alpha").unwrap();
        fs::write(live.join("data"), b"snapshot").unwrap();
        backups::create(&t, std::time::SystemTime::now(), || Ok(())).unwrap();
        fs::write(live.join("data"), b"previous tree").unwrap();
        let core = Arc::new(CoreState::new(settings));
        let app = AppWindow::new().unwrap();
        app.show().unwrap(); // display-free integration test platform
        let (_sink, bridge) = crate::bridge::connect(&app, core.clone());
        let dashboard = bridge.backup_test_dashboard();
        core.process.consoles.lock().unwrap().insert(
            "alpha".into(),
            Arc::new(std::sync::Mutex::new(
                crate::services::utils::RingBuffer::new(8),
            )),
        );
        core.process.consoles.lock().unwrap()["alpha"]
            .lock()
            .unwrap()
            .push("stale output".into());
        let list = app.global::<ServersModel>();
        let m = app.global::<ServerBackupsModel>();
        for ops in [
            backups::RestoreOps::FAILED_EXCHANGE,
            backups::RestoreOps::FAILED_CLEANUP,
        ] {
            super::linux::connect(&app, core.clone(), dashboard.clone(), ops);
            list.invoke_open_server("alpha".into());
            app.global::<ServerView>()
                .invoke_select_tab("backups".into());
            m.invoke_select_track(true);
            until(|| m.get_ready()).await;
            let name = m
                .get_history()
                .iter()
                .find(|row| row.kind == "Manual copy")
                .unwrap()
                .name;
            m.invoke_request("restore".into(), name);
            let gate = core.settings.lock().await;
            m.invoke_confirm();
            // Force a late result after the backup route has gone away,
            // without changing the work's immutable scope or its reservation.
            app.global::<Nav>().set_current_screen("servers".into());
            drop(gate);
            until(|| !m.get_busy()).await;
            if m.get_restore_warning().is_empty() {
                assert!(app
                    .global::<crate::ToastsModel>()
                    .get_items()
                    .iter()
                    .any(|t| t.kind == "error" && t.message.contains("server was not changed")));
                assert_eq!(fs::read(live.join("data")).unwrap(), b"previous tree");
                assert!(!process::console_snapshot(&core.process, "alpha", false)
                    .lines
                    .is_empty());
            }
        }
        until(|| !m.get_restore_warning().is_empty()).await;
        assert_eq!(app.global::<Nav>().get_current_screen(), "servers");
        assert_eq!(app.global::<ServerView>().get_server_id(), "");
        assert_eq!(fs::read(live.join("data")).unwrap(), b"snapshot");
        let msg = m.get_restore_warning();
        assert!(msg.contains("cleanup of the previous tree failed"));
        assert!(!msg.contains("/proc/self/fd"));
        assert!(
            ElementHandle::find_by_element_id(&app, "ServerRestoreWarning::details")
                .next()
                .is_some()
        );
        let old = msg
            .lines()
            .find_map(|s| s.strip_prefix("Previous tree: "))
            .unwrap();
        let recovery = msg
            .lines()
            .find_map(|s| s.strip_prefix("Recovery backup: "))
            .unwrap();
        assert_eq!(
            fs::read(std::path::Path::new(old).join("data")).unwrap(),
            b"previous tree"
        );
        assert!(std::path::Path::new(recovery).is_file());
        assert!(app
            .global::<crate::ToastsModel>()
            .get_items()
            .iter()
            .all(|t| t.kind != "success"));
        // Root warning still owns the lifecycle callbacks on the Servers
        // route and for a target different from the selected dashboard.
        raw_start_delete_blocked(&app, &core, &live).await;
        app.global::<Nav>().set_current_screen("server".into());
        app.global::<ServerView>().set_server_id("not-alpha".into());
        assert!(blocks_server_action(&app, "alpha"));
        raw_start_delete_blocked(&app, &core, &live).await;
        app.global::<ServerView>().set_server_id("".into());
        app.global::<Nav>().set_current_screen("servers".into());
        key(&app, Key::Escape);
        assert!(m.get_restore_warning().is_empty());
        assert!(!blocks_server_action(&app, "alpha"));
        list.invoke_open_server("alpha".into());
        until(|| !app.global::<crate::ConsoleModel>().get_loading()).await;
        assert_eq!(
            app.global::<crate::ConsoleModel>().get_lines().row_count(),
            0
        );
        assert!(process::console_snapshot(&core.process, "alpha", false)
            .lines
            .is_empty());
        app.global::<ServerView>().invoke_back();
        list.invoke_start("alpha".into());
        until(|| {
            app.global::<crate::ToastsModel>()
                .get_items()
                .iter()
                .any(|t| t.kind == "error" && t.message.contains("server jar not found"))
        })
        .await;
        list.invoke_delete("alpha".into());
        until(|| !live.exists()).await;
        app.hide().unwrap();
    }
}
