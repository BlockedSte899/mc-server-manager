//! Slint UI-thread owner. All tray callbacks queue onto this exact controller;
//! DBus threads never upgrade a component or enter Tokio on their own.
use crate::{
    app_core::{self, CoreState},
    services::{desktop::Lifecycle, events::SharedSink, notify},
    tray_backend::{self, Backend, Event},
    AppWindow, DesktopModel,
};
use slint::{winit_030::WinitWindowAccessor, ComponentHandle};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
pub(crate) mod presentation;
thread_local! {static CONTROLLERS:RefCell<HashMap<u64,std::rc::Weak<Controller>>>=RefCell::new(HashMap::new());}
static NEXT: AtomicU64 = AtomicU64::new(1);
struct State {
    lifecycle: Lifecycle,
    lang: String,
    tray: Option<Box<dyn tray_backend::Handle>>,
}
struct Controller {
    id: u64,
    weak: slint::Weak<AppWindow>,
    core: Arc<CoreState>,
    sink: SharedSink,
    backend: Rc<dyn Backend>,
    state: RefCell<State>,
    runtime: tokio::runtime::Handle,
}
pub(crate) struct Desktop {
    controller: Rc<Controller>,
    _timer: slint::Timer,
}
#[cfg(target_os = "linux")]
impl Desktop {
    /// Only an ID crosses threads. Component/controller access and the existing
    /// tray-aware Show transition execute exclusively on the Slint UI thread.
    pub(crate) fn ipc_show_handler(&self) -> crate::cli::ShowHandler {
        let id = self.controller.id;
        Arc::new(move |reply| {
            slint::invoke_from_event_loop(move || {
                if reply.is_closed() {
                    return;
                }
                let result = CONTROLLERS.with(|map| {
                    let controller = map
                        .borrow()
                        .get(&id)
                        .and_then(std::rc::Weak::upgrade)
                        .ok_or("window_unavailable")?;
                    if controller.core.quitting.load(Ordering::Acquire)
                        || controller.state.borrow().lifecycle.quitting
                    {
                        return Err("shutting_down");
                    }
                    let app = controller.weak.upgrade().ok_or("window_unavailable")?;
                    if controller.show(&app) {
                        Ok(())
                    } else {
                        Err("window_show_failed")
                    }
                });
                // Ack follows successful Show/state publication, not enqueue.
                let _ = reply.send(result);
            })
            .map_err(|_| "event_loop_unavailable")
        })
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        CONTROLLERS.with(|map| {
            map.borrow_mut().remove(&self.controller.id);
        });
        if let Some(tray) = self.controller.state.borrow_mut().tray.take() {
            tray.shutdown();
        }
    }
}
fn deliver(id: u64, generation: u64, event: Event) {
    CONTROLLERS.with(|map| {
        let controller = map.borrow().get(&id).and_then(std::rc::Weak::upgrade);
        if let Some(c) = controller {
            c.event(generation, event);
        }
    });
}
impl Controller {
    fn show(&self, app: &AppWindow) -> bool {
        if self.core.quitting.load(Ordering::Acquire) {
            if !self.state.borrow().lifecycle.quitting {
                self.quit(app);
            }
            return false;
        }
        if app.show().is_err() {
            app.global::<DesktopModel>()
                .set_tray_error("window-show-failed".into());
            return false;
        }
        app.window().set_minimized(false);
        // Best effort only: Wayland compositor activation policy is respected.
        app.window().with_winit_window(|w| w.focus_window());
        let was_visible = self.core.ui_visible.swap(true, Ordering::AcqRel);
        app.global::<DesktopModel>().set_window_visible(true);
        if !was_visible {
            app.global::<DesktopModel>()
                .invoke_presentation_visibility_changed(true);
        }
        app.global::<crate::ModsModel>().invoke_window_shown();
        true
    }
    fn sync(&self, app: &AppWindow) {
        if self.core.quitting.load(Ordering::Acquire) {
            if !self.state.borrow().lifecycle.quitting {
                self.quit(app);
            }
            let phase = self.core.shutdown_phase.load(Ordering::Acquire);
            app.global::<DesktopModel>().set_shutdown_state(
                match phase {
                    2 => "waiting-for-jobs",
                    3 => "complete",
                    _ => "stopping-servers",
                }
                .into(),
            );
            return;
        }
        let settings = self
            .core
            .committed
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let m = app.global::<DesktopModel>();
        m.set_notifications_enabled(settings.notify_desktop);
        m.set_notifications_pending(self.core.notifications.pending().min(33) as i32);
        m.set_notification_error(self.core.notifications.failed());
        let changed = {
            let state = self.state.borrow();
            state.lifecycle.enabled != settings.tray_enabled || state.lang != settings.lang
        };
        if !self.state.borrow().lifecycle.ready && !self.core.ui_visible.load(Ordering::Acquire) {
            self.show(app);
        }
        if !changed {
            return;
        }
        // Show must succeed BEFORE any usable registration is torn down.
        if !self.core.ui_visible.load(Ordering::Acquire) && !self.show(app) {
            return;
        }
        let generation = {
            let mut state = self.state.borrow_mut();
            let generation = state.lifecycle.reconfigure(settings.tray_enabled);
            state.lang = settings.lang.clone();
            if let Some(tray) = state.tray.take() {
                tray.shutdown();
            }
            generation
        };
        self.core.tray_ok.store(false, Ordering::Release);
        m.set_tray_ready(false);
        m.set_tray_enabled(settings.tray_enabled);
        m.set_tray_error("".into());
        m.set_tray_status(
            if settings.tray_enabled {
                "starting"
            } else {
                "disabled"
            }
            .into(),
        );
        if settings.tray_enabled {
            let id = self.id;
            let callback = Arc::new(move |event| {
                let _ = slint::invoke_from_event_loop(move || deliver(id, generation, event));
            });
            match self.backend.start(&settings.lang, callback) {
                Ok(handle) => self.state.borrow_mut().tray = Some(handle),
                Err(_) => self.event(generation, Event::Failed),
            }
        }
    }
    fn event(&self, generation: u64, event: Event) {
        if !self.state.borrow().lifecycle.accepts(generation)
            || self.core.quitting.load(Ordering::Acquire)
        {
            return;
        }
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        match event {
            Event::Show => {
                self.show(&app);
            }
            Event::Quit => self.quit(&app),
            Event::Ready(ready) => {
                self.state
                    .borrow_mut()
                    .lifecycle
                    .acknowledge(generation, ready);
                self.core.tray_ok.store(ready, Ordering::Release);
                let m = app.global::<DesktopModel>();
                m.set_tray_ready(ready);
                m.set_tray_status(if ready { "ready" } else { "unavailable" }.into());
                if ready {
                    m.set_tray_error("".into());
                }
                if !ready && !self.core.ui_visible.load(Ordering::Acquire) {
                    self.show(&app);
                }
            }
            Event::Failed => {
                self.state
                    .borrow_mut()
                    .lifecycle
                    .acknowledge(generation, false);
                self.core.tray_ok.store(false, Ordering::Release);
                let m = app.global::<DesktopModel>();
                m.set_tray_ready(false);
                m.set_tray_status("unavailable".into());
                m.set_tray_error("native-tray-unavailable".into());
                if !self.core.ui_visible.load(Ordering::Acquire) {
                    self.show(&app);
                }
            }
        }
    }
    fn close(&self, app: &AppWindow) {
        self.sync(app);
        if self.state.borrow().lifecycle.close_hides()
            && !self.core.quitting.load(Ordering::Acquire)
        {
            if app.hide().is_ok() {
                let was_visible = self.core.ui_visible.swap(false, Ordering::AcqRel);
                app.global::<DesktopModel>().set_window_visible(false);
                if was_visible {
                    app.global::<DesktopModel>()
                        .invoke_presentation_visibility_changed(false);
                }
                app.global::<crate::WizardModel>()
                    .invoke_suspend_import_picker();
                // Retire delayed catalog work before a quick hide/show can
                // revive it. Do not cancel an installed-file transaction.
                app.global::<crate::ModsModel>().invoke_suspend_search();
                app.global::<crate::WorldsModel>().invoke_suspend_search();
                app.global::<crate::WorldsModel>().invoke_suspend_settings();
                app.global::<crate::WorldsModel>().invoke_cancel();
                app.global::<crate::ServerBackupsModel>().invoke_cancel();
            }
        } else {
            self.quit(app);
        }
    }
    fn quit(&self, app: &AppWindow) {
        if !self.state.borrow_mut().lifecycle.begin_quit() {
            return;
        }
        self.core.begin_quit();
        let m = app.global::<DesktopModel>();
        m.set_quitting(true);
        m.set_tray_ready(false);
        m.set_shutdown_state("stopping-servers".into());
        self.core.tray_ok.store(false, Ordering::Release);
        // Normal production cancellation paths, not a second test facade.
        app.global::<crate::ModsModel>().invoke_cancel_work();
        app.global::<crate::WorldsModel>().invoke_cancel_work();
        app.global::<crate::ServerBackupsModel>().invoke_cancel();
        app.global::<crate::WizardModel>().invoke_cancel_job();
        app.global::<crate::WizardModel>().invoke_suspend_catalogs();
        app.global::<crate::ImportModel>().invoke_cancel_job();
        app.global::<crate::ExportModel>().invoke_cancel_job();
        let state = self.core.clone();
        let sink = self.sink.clone();
        let weak = self.weak.clone();
        self.runtime.spawn(async move {
            // shutdown_all keeps this runtime + Slint loop alive until every
            // worker-owned reservation/installer has completed cleanup.
            app_core::shutdown_all(state, sink).await;
            let _ = weak.upgrade_in_event_loop(|app| {
                app.global::<DesktopModel>()
                    .set_shutdown_state("complete".into());
                let _ = slint::quit_event_loop();
            });
        });
    }
}
pub(crate) fn connect(app: &AppWindow, core: Arc<CoreState>, sink: SharedSink) -> Desktop {
    connect_with_backend(app, core, sink, Rc::new(tray_backend::Native))
}
fn connect_with_backend(
    app: &AppWindow,
    core: Arc<CoreState>,
    sink: SharedSink,
    backend: Rc<dyn Backend>,
) -> Desktop {
    let controller = Rc::new(Controller {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        weak: app.as_weak(),
        core,
        sink,
        backend,
        state: RefCell::new(State {
            lifecycle: Lifecycle::default(),
            lang: String::new(),
            tray: None,
        }),
        runtime: tokio::runtime::Handle::current(),
    });
    CONTROLLERS.with(|map| {
        map.borrow_mut()
            .insert(controller.id, Rc::downgrade(&controller));
    });
    macro_rules! bind {
        ($method:ident,$body:ident) => {{
            let c = controller.clone();
            app.global::<DesktopModel>().$method(move || {
                if let Some(app) = c.weak.upgrade() {
                    c.$body(&app);
                }
            });
        }};
    }
    bind!(on_request_close, close);
    bind!(on_show, show);
    bind!(on_quit, quit);
    bind!(on_preferences_changed, sync);
    {
        let c = controller.clone();
        app.window().on_close_requested(move || {
            if let Some(app) = c.weak.upgrade() {
                c.close(&app);
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    {
        let c = controller.clone();
        app.global::<DesktopModel>().on_test_notification(move || {
            if c.core.quitting.load(Ordering::Acquire) {
                return;
            }
            let settings = c
                .core
                .committed
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            c.core
                .notifications
                .submit(&settings, "BrassMC", notify::Event::Test);
        });
    }
    let timer = slint::Timer::default();
    let weak = Rc::downgrade(&controller);
    // First tick runs inside the native event loop (important on macOS).
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            if let Some(c) = weak.upgrade() {
                if let Some(app) = c.weak.upgrade() {
                    c.sync(&app);
                }
            }
        },
    );
    Desktop {
        controller,
        _timer: timer,
    }
}

#[cfg(test)]
pub(crate) mod tests;
