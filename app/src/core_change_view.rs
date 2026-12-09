//! Target-bound asynchronous controller for the real limited core transaction.
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::core_change::{
            self, Current, Faults, Fetch, NativeFetch, NoFaults, Plan, PublicationTicket,
        },
        settings::Settings,
    },
    AppWindow, CoreChangeModel, LaunchModel, Nav, ServerView,
};
use slint::ComponentHandle;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
#[derive(Default)]
struct Session {
    serial: u64,
    id: String,
    current: Option<(Current, crate::services::settings::Settings, u64)>,
    active: bool,
    disposed: bool,
    cancel: Arc<AtomicBool>,
    ticket: PublicationTicket,
}
fn lock(s: &Mutex<Session>) -> std::sync::MutexGuard<'_, Session> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn current_route(app: &AppWindow, id: &str) -> bool {
    app.global::<Nav>().get_current_screen() == "server"
        && app.global::<ServerView>().get_server_id() == id
        && app.global::<ServerView>().get_active_tab() == "launch"
}
pub struct Controller {
    state: Arc<Mutex<Session>>,
    #[cfg(test)]
    replies: Arc<std::sync::atomic::AtomicUsize>,
}
impl Drop for Controller {
    fn drop(&mut self) {
        let mut s = lock(&self.state);
        s.serial += 1;
        s.disposed = true;
        s.ticket.invalidate();
        s.cancel.store(true, Ordering::Release);
        s.current = None;
    }
}
pub fn connect(app: &AppWindow, core: Arc<CoreState>) -> Controller {
    connect_with(app, core, Arc::new(NativeFetch))
}
pub fn connect_with(app: &AppWindow, core: Arc<CoreState>, fetch: Arc<dyn Fetch>) -> Controller {
    connect_impl(
        app,
        core,
        fetch,
        Arc::new(|settings, id| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || core_change::inspect(&settings, &id))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r)
            })
        }),
        Arc::new(NoFaults),
    )
}
type Inspector = Arc<dyn Fn(Settings, String) -> Job<Result<Current, String>> + Send + Sync>;
fn connect_impl(
    app: &AppWindow,
    core: Arc<CoreState>,
    fetch: Arc<dyn Fetch>,
    inspect: Inspector,
    faults: Arc<dyn Faults>,
) -> Controller {
    let state = Arc::new(Mutex::new(Session::default()));
    #[cfg(test)]
    let replies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    #[cfg(test)]
    let inspect_replies = replies.clone();
    let m = app.global::<CoreChangeModel>();
    let weak = app.as_weak();
    let shared = state.clone();
    let core_open = core.clone();
    m.on_show(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<CoreChangeModel>();
        let launch = app.global::<LaunchModel>();
        let id = app.global::<ServerView>().get_server_id().to_string();
        if {
            let s = lock(&shared);
            s.active || s.disposed
        } || !current_route(&app, &id)
            || launch.get_dirty()
            || launch.get_saving()
            || launch.get_applying()
            || launch.get_version_open()
            || launch.get_loading()
            || app.global::<ServerView>().get_status() != "stopped"
        {
            return;
        }
        let serial = {
            let mut s = lock(&shared);
            s.serial += 1;
            s.id = id.clone();
            s.current = None;
            s.serial
        };
        m.set_open(true);
        m.set_loading(true);
        m.set_error("".into());
        m.set_current("".into());
        m.set_target("".into());
        m.set_applied(false);
        m.set_uncertain(false);
        m.set_restoring(false);
        m.set_can_restore(false);
        m.set_acknowledged(false);
        m.set_external_acknowledged(false);
        m.set_generation("".into());
        m.set_details("".into());
        m.set_cancellation_late(false);
        let shared = shared.clone();
        let weak = app.as_weak();
        let core = core_open.clone();
        let inspect = inspect.clone();
        #[cfg(test)]
        let replies = inspect_replies.clone();
        tokio::spawn(async move {
            let settings = core.settings.lock().await.clone();
            let epoch = core.process.directory_epoch.load(Ordering::Acquire);
            let result = inspect(settings.clone(), id.clone()).await;
            let _ = weak.upgrade_in_event_loop(move |app| {
                #[cfg(test)]
                replies.fetch_add(1, Ordering::AcqRel);
                let mut s = lock(&shared);
                if s.serial != serial || !current_route(&app, &id) {
                    return;
                }
                let m = app.global::<CoreChangeModel>();
                m.set_loading(false);
                match result {
                    Ok(current) => {
                        m.set_current(current.meta.core.clone().into());
                        m.set_target(
                            if current.meta.core == "paper" {
                                "purpur"
                            } else {
                                "paper"
                            }
                            .into(),
                        );
                        m.set_minecraft(current.meta.mc_version.clone().into());
                        m.set_can_restore(current.can_restore);
                        s.current = Some((current, settings, epoch));
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    });
    let weak = app.as_weak();
    let shared = state.clone();
    m.on_select_core(move |target| {
        let Some(app) = weak.upgrade() else { return };
        let s = lock(&shared);
        if s.disposed || s.active || s.current.is_none() || !core_change::supported(&target) {
            return;
        }
        let m = app.global::<CoreChangeModel>();
        m.set_target(target);
        m.set_restoring(false);
        m.set_acknowledged(false);
        m.set_external_acknowledged(false);
        m.set_error("".into());
    });
    let weak = app.as_weak();
    let shared = state.clone();
    m.on_restore(move || {
        let Some(app) = weak.upgrade() else { return };
        let s = lock(&shared);
        let Some((current, _, _)) = &s.current else {
            return;
        };
        if s.disposed || s.active || !current.can_restore {
            return;
        }
        let m = app.global::<CoreChangeModel>();
        m.set_restoring(true);
        m.set_target(
            if current.meta.core == "paper" {
                "purpur"
            } else {
                "paper"
            }
            .into(),
        );
        m.set_acknowledged(false);
        m.set_external_acknowledged(false);
        m.set_error("".into());
    });
    let weak = app.as_weak();
    let shared = state.clone();
    let core_apply = core.clone();
    m.on_confirm(move || {
        let Some(app) = weak.upgrade() else { return };
        let m = app.global::<CoreChangeModel>();
        let (plan, settings, serial, cancel) = {
            let mut s = lock(&shared);
            if s.disposed
                || s.active
                || !m.get_open()
                || !m.get_acknowledged()
                || !m.get_external_acknowledged()
                || !current_route(&app, &s.id)
                || app.global::<ServerView>().get_status() != "stopped"
                || app.global::<LaunchModel>().get_dirty()
            {
                return;
            }
            let Some((current, settings, epoch)) = s.current.clone() else {
                return;
            };
            if m.get_target() == current.meta.core {
                return;
            }
            let plan = Plan {
                id: s.id.clone(),
                expected: current.expected,
                identity: current.identity,
                ticket: PublicationTicket::default(),
                epoch,
                target: m.get_target().into(),
                mc: current.meta.mc_version,
                restore: m.get_restoring(),
            };
            s.active = true;
            s.ticket = plan.ticket.clone();
            s.cancel = Arc::new(AtomicBool::new(false));
            (plan, settings, s.serial, s.cancel.clone())
        };
        m.set_busy(true);
        m.set_error("".into());
        let shared = shared.clone();
        let weak = app.as_weak();
        let core = core_apply.clone();
        let fetch = fetch.clone();
        let faults = faults.clone();
        tokio::spawn(async move {
            let result =
                core_change::apply(core.process.clone(), settings, plan, fetch, cancel, faults)
                    .await;
            if result.is_ok() {
                core.servers_revision.fetch_add(1, Ordering::AcqRel);
            }
            let _ = weak.upgrade_in_event_loop(move |app| {
                let mut s = lock(&shared);
                s.active = false;
                let m = app.global::<CoreChangeModel>();
                m.set_busy(false);
                if s.serial != serial || !current_route(&app, &s.id) {
                    return;
                }
                match result {
                    Ok(out) => {
                        m.set_applied(true);
                        m.set_uncertain(out.uncertain);
                        m.set_generation(out.generation.into());
                        m.set_details(out.warning.unwrap_or_default().into());
                        if !out.uncertain {
                            let v = app.global::<ServerView>();
                            v.set_core(out.meta.core.clone().into());
                            v.set_core_label(out.meta.core.to_uppercase().into());
                            v.set_version(out.meta.mc_version.into());
                        }
                        // Opening requires a clean Launch draft; refresh it, never discard a dirty draft.
                        app.global::<LaunchModel>().invoke_close();
                        app.global::<LaunchModel>().invoke_open(s.id.clone().into());
                        s.current = None;
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    });
    let weak = app.as_weak();
    let shared = state.clone();
    m.on_cancel(move || {
        let Some(app) = weak.upgrade() else { return };
        let mut s = lock(&shared);
        if s.active {
            if !s.ticket.invalidate() {
                app.global::<CoreChangeModel>().set_cancellation_late(true);
            }
            s.cancel.store(true, Ordering::Release);
            return;
        }
        s.serial += 1;
        s.current = None;
        app.global::<CoreChangeModel>().set_open(false);
    });
    let weak = app.as_weak();
    let shared = state.clone();
    app.global::<Nav>().on_scope_invalidated(move || {
        let Some(app) = weak.upgrade() else { return };
        // Preserve this sole synchronous Nav scope owner. Retire native JAR
        // admission even when the navigation destination does not close Mods.
        app.global::<crate::ModsModel>().invoke_cancel_native_drop();
        let mut s = lock(&shared);
        s.serial += 1;
        s.ticket.invalidate();
        s.cancel.store(true, Ordering::Release);
        s.current = None;
        let m = app.global::<CoreChangeModel>();
        m.set_open(false);
        m.set_loading(false);
    });
    Controller {
        state,
        #[cfg(test)]
        replies,
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests;
