//! ServerScreen bridge. All model mutations happen on the Slint thread;
//! ordered console reads and filesystem log reads run off that thread.
use crate::{
    app_core::CoreState,
    services::{
        console::{suggestions, ConsoleState, History},
        events::SinkEvent,
        logs,
        server::{manager, process, runtime},
        settings::Settings,
    },
    AppWindow, CommandSuggestion, ConsoleModel, LogsModel, Nav, ServerView, ServersModel,
    ToastsModel,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct ViewState {
    console: ConsoleState,
    histories: HashMap<String, History>,
    selection: u64,
    open_request: u64,
    #[cfg(test)]
    settings_replies: usize,
    input_revision: u64,
    sending: HashSet<(String, u64)>,
    logs_inflight: bool,
    logs_pending: bool,
    presentation_generation: u64,
    #[cfg(test)]
    logs_read_gate: Option<LogsReadGate>,
    dirty: bool,
    pending_action: Option<ActionTicket>,
    approved_action: Option<ActionTicket>,
}

#[cfg(test)]
struct LogsReadGate {
    ready: tokio::sync::oneshot::Sender<()>,
    release: tokio::sync::oneshot::Receiver<()>,
}

#[derive(Clone)]
struct ActionTicket {
    kind: String,
    id: String,
    name: String,
    settings: Settings,
    epoch: u64,
    selection: u64,
    header: bool,
}

struct TailRequest {
    id: String,
    generation: u64,
    clear: bool,
}

#[derive(Clone)]
pub(crate) struct ServerBridge {
    data: Arc<Mutex<ViewState>>,
    core: Arc<CoreState>,
    weak: Weak<AppWindow>,
    tail: tokio::sync::mpsc::UnboundedSender<TailRequest>,
}

impl ServerBridge {
    pub fn connect(app: &AppWindow, core: Arc<CoreState>) -> (Self, slint::Timer) {
        let (tail, mut rx) = tokio::sync::mpsc::unbounded_channel::<TailRequest>();
        let this = Self {
            data: Arc::default(),
            core,
            weak: app.as_weak(),
            tail,
        };
        // FIFO is important: Clear followed immediately by Back/open must not
        // let a newer tail read overtake the clear operation on the backend.
        tokio::spawn({
            let bridge = this.clone();
            async move {
                while let Some(request) = rx.recv().await {
                    let pm = bridge.core.process.clone();
                    let snapshot = tokio::task::spawn_blocking(move || {
                        process::console_snapshot(&pm, &request.id, request.clear)
                    })
                    .await;
                    let bridge = bridge.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(app) = bridge.weak.upgrade() else {
                            return;
                        };
                        if let Ok(mut data) = bridge.data.lock() {
                            match snapshot {
                                Ok(snapshot) => {
                                    data.dirty |=
                                        data.console.complete(request.generation, snapshot);
                                }
                                Err(e) if data.console.generation == request.generation => {
                                    data.console.loading = false;
                                    data.console.booted = true;
                                    data.dirty = true;
                                    error(&app, &e.to_string());
                                }
                                Err(_) => {}
                            }
                        }
                        bridge.flush(&app);
                    });
                }
            }
        });
        app.global::<ServersModel>().on_open_server({
            let b = this.clone();
            move |id| b.request_open(id.as_str(), false)
        });
        app.global::<ServersModel>().on_open_server_settings({
            let b = this.clone();
            move |id| b.request_open(id.as_str(), true)
        });
        app.global::<ServerView>().on_back({
            let b = this.clone();
            move || {
                if let Some(app) = b.weak.upgrade() {
                    if crate::provision_view::busy(&app)
                        || crate::backups_view::navigation_blocked(&app)
                        || !crate::worlds_view::allow_discard_navigation(&app)
                        || !crate::details_view::request_navigation(&app, "back", "")
                        || !crate::files_view::request_navigation(&app, "back", "")
                    {
                        return;
                    }
                    b.close_selected(&app, false, true);
                }
            }
        });
        app.global::<ServerView>().on_request_action({
            let b = this.clone();
            move |kind| b.request_action(kind.as_str())
        });
        app.global::<ServerView>().on_cancel_action({
            let b = this.clone();
            move || {
                if let Some(app) = b.weak.upgrade() {
                    b.cancel_action(&app);
                }
            }
        });
        app.global::<ServerView>().on_confirm_action({
            let b = this.clone();
            move || b.confirm_action()
        });
        app.global::<ServerView>().on_select_tab({
            let b = this.clone();
            move |tab| {
                if !matches!(
                    tab.as_str(),
                    "console"
                        | "logs"
                        | "launch"
                        | "files"
                        | "worlds"
                        | "backups"
                        | "mods"
                        | "players"
                        | "config"
                        | "velocity"
                ) {
                    return;
                }
                if let Some(app) = b.weak.upgrade() {
                    if crate::provision_view::busy(&app)
                        || crate::backups_view::navigation_blocked(&app)
                    {
                        return;
                    }
                    if matches!(tab.as_str(), "config" | "velocity" | "players")
                        && tab == app.global::<ServerView>().get_active_tab()
                    {
                        return;
                    }
                    if (tab == "config" && app.global::<ServerView>().get_is_proxy())
                        || (tab == "velocity" && !app.global::<ServerView>().get_is_proxy())
                    {
                        return;
                    }
                    if tab == "mods"
                        && (app.global::<ServerView>().get_is_proxy()
                            || !app.global::<ServerView>().get_mods_available())
                    {
                        return;
                    }
                    let previous = app.global::<ServerView>().get_active_tab();
                    let worlds_route = matches!(tab.as_str(), "worlds" | "backups");
                    let was_worlds = matches!(previous.as_str(), "worlds" | "backups");
                    let worlds = app.global::<crate::WorldsModel>();
                    if (worlds_route && app.global::<ServerView>().get_is_proxy())
                        || (was_worlds
                            && (worlds.get_mr_dialog()
                                || !worlds.get_confirm_kind().is_empty()
                                || worlds.get_busy()
                                || worlds.get_picking()
                                || worlds.get_installing()))
                    {
                        return;
                    }
                    if !crate::details_view::request_navigation(&app, "tab", tab.as_str())
                        || !crate::files_view::request_navigation(&app, "tab", tab.as_str())
                    {
                        return;
                    }
                    // An accepted same-tab Launch open also restarts its draft
                    // session. Retire consent before any controller is reopened.
                    app.global::<Nav>().invoke_scope_invalidated();
                    app.global::<ServerView>().invoke_show_tab(tab.clone());
                    if let Ok(mut d) = b.data.lock() {
                        d.open_request += 1;
                    }
                    if tab != "players" {
                        app.global::<crate::PlayersModel>().invoke_close();
                    }
                    // The shared draft controller closes once, before opening
                    // either editor. Closing is not permission to discard.
                    app.global::<crate::ConfigModel>().invoke_close();
                    if tab == "players" {
                        app.global::<crate::PlayersModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                    if tab == "config" {
                        app.global::<crate::ExportModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                        app.global::<crate::ConfigModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                    if tab == "velocity" {
                        app.global::<crate::VelocityModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                    if tab != "mods" {
                        app.global::<crate::ModsModel>().invoke_close();
                    }
                    if tab == "mods" {
                        app.global::<crate::ModsModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                    if worlds_route {
                        worlds.invoke_enter_route();
                    } else if was_worlds {
                        worlds.invoke_leave_route();
                    }
                    if previous == "backups" && tab != "backups" {
                        app.global::<crate::ServerBackupsModel>().invoke_close();
                    }
                    if tab == "logs" {
                        b.refresh_logs(&app);
                    }
                    if tab == "launch" {
                        app.global::<crate::LaunchModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                    if tab == "files" {
                        app.global::<crate::FilesModel>()
                            .invoke_open(app.global::<ServerView>().get_server_id());
                    }
                }
            }
        });
        app.global::<ConsoleModel>().on_clear({
            let b = this.clone();
            move || {
                let Some(app) = b.weak.upgrade() else {
                    return;
                };
                if let Ok(mut d) = b.data.lock() {
                    if d.console.server.is_empty() {
                        return;
                    }
                    let generation = d.console.clear();
                    app.global::<ConsoleModel>().invoke_reset_output();
                    let _ = b.tail.send(TailRequest {
                        id: d.console.server.clone(),
                        generation,
                        clear: true,
                    });
                    d.dirty = true;
                }
                b.flush(&app);
            }
        });
        app.global::<ConsoleModel>().on_search({
            let b = this.clone();
            move |query| {
                if let Ok(mut d) = b.data.lock() {
                    d.console.query = query.to_string();
                    d.dirty = true;
                }
                if let Some(app) = b.weak.upgrade() {
                    app.global::<ConsoleModel>().invoke_reset_output();
                    b.flush(&app);
                }
            }
        });
        app.global::<ConsoleModel>().on_input_edited({
            let b = this.clone();
            move |text| {
                if let Some(app) = b.weak.upgrade() {
                    if let Ok(mut d) = b.data.lock() {
                        d.input_revision += 1;
                        let id = d.console.server.clone();
                        d.histories.entry(id).or_default().reset();
                    }
                    input(&app, text, true);
                }
            }
        });
        app.global::<ConsoleModel>().on_send({
            let b = this.clone();
            move || b.send()
        });
        app.global::<ConsoleModel>().on_history_up({
            let b = this.clone();
            move || b.history(true)
        });
        app.global::<ConsoleModel>().on_history_down({
            let b = this.clone();
            move || b.history(false)
        });
        app.global::<ConsoleModel>().on_suggest_next({
            let b = this.clone();
            move || b.choose(1)
        });
        app.global::<ConsoleModel>().on_suggest_previous({
            let b = this.clone();
            move || b.choose(-1)
        });
        app.global::<ConsoleModel>().on_accept_suggestion({
            let b = this.clone();
            move |index| {
                let Some(app) = b.weak.upgrade() else {
                    return;
                };
                if index < 0 {
                    return;
                }
                if let Some(s) = app
                    .global::<ConsoleModel>()
                    .get_suggestions()
                    .row_data(index as usize)
                {
                    if let Ok(mut d) = b.data.lock() {
                        d.input_revision += 1;
                    }
                    input(&app, format!("{} ", s.name).into(), false);
                }
            }
        });
        app.global::<ConsoleModel>().on_dismiss_hints({
            let weak = app.as_weak();
            move || {
                if let Some(app) = weak.upgrade() {
                    app.global::<ConsoleModel>().set_hints_visible(false);
                }
            }
        });
        app.global::<LogsModel>().on_refresh({
            let b = this.clone();
            move || {
                if let Some(app) = b.weak.upgrade() {
                    b.refresh_logs(&app);
                }
            }
        });
        app.global::<LogsModel>().on_copy({
            let weak = app.as_weak();
            move || {
                if let Some(app) = weak.upgrade() {
                    let model = app.global::<LogsModel>();
                    if model.get_source_server() != app.global::<ServerView>().get_server_id() {
                        return;
                    }
                    let lines = model.get_lines();
                    if lines.row_count() != 0 {
                        app.invoke_copy_text(
                            lines
                                .iter()
                                .map(|line| line.to_string())
                                .collect::<Vec<_>>()
                                .join("\n")
                                .into(),
                        );
                        app.global::<ToastsModel>().invoke_push(
                            crate::settings_view::translate(&app, "Logs copied").into(),
                            "success".into(),
                        );
                    }
                }
            }
        });
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), {
            let b = this.clone();
            move || {
                let Some(app) = b.weak.upgrade() else {
                    return;
                };
                if poll_allowed(&app, &b.core) {
                    b.refresh_logs(&app);
                }
            }
        });
        (this, timer)
    }

    fn allow_open(&self, app: &AppWindow, id: &str, settings: bool) -> bool {
        let kind = if settings {
            "server-settings"
        } else {
            "server"
        };
        !self
            .core
            .quitting
            .load(std::sync::atomic::Ordering::Acquire)
            && !app.global::<ServersModel>().get_list_confirm_delete()
            && !app.global::<ServersModel>().get_list_confirm_restart()
            && !app.global::<ServerView>().get_action_open()
            && !crate::provision_view::busy(app)
            && !crate::display_name_view::navigation_blocked(app)
            && !crate::backups_view::navigation_blocked(app)
            && !app.global::<crate::SettingsModel>().get_saving()
            && !(app.global::<Nav>().get_current_screen() == "settings"
                && (app.global::<crate::SettingsModel>().get_dirty()
                    || app.global::<crate::SettingsModel>().get_exit_open()))
            && crate::worlds_view::allow_discard_navigation(app)
            && crate::details_view::request_navigation(app, kind, id)
            && crate::files_view::request_navigation(app, kind, id)
    }

    fn request_open(&self, id: &str, settings: bool) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let request = {
            let Ok(mut d) = self.data.lock() else { return };
            d.open_request += 1;
            d.open_request
        };
        if !self.allow_open(&app, id, settings) {
            return;
        }
        app.global::<Nav>().invoke_scope_invalidated();
        if !settings {
            self.open(&app, id, None);
            return;
        }
        let nav = app.global::<Nav>();
        let origin = (
            nav.get_screen_revision(),
            nav.get_current_screen(),
            nav.get_server_id(),
            app.global::<ServersModel>().get_list_confirm_revision(),
        );
        let id = id.to_owned();
        let this = self.clone();
        let epoch = self
            .core
            .directory_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        let revision = self
            .core
            .servers_revision
            .load(std::sync::atomic::Ordering::Acquire);
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking({
                let id = id.clone();
                move || crate::services::server::config::Identity::load(&settings, &id)
            })
            .await;
            #[cfg(test)]
            this.core.gear_delivery.wait().await;
            let _ = this.weak.clone().upgrade_in_event_loop(move |app| {
                #[cfg(test)]
                {
                    this.data.lock().unwrap().settings_replies += 1;
                }
                let nav = app.global::<Nav>();
                if origin
                    != (
                        nav.get_screen_revision(),
                        nav.get_current_screen(),
                        nav.get_server_id(),
                        app.global::<ServersModel>().get_list_confirm_revision(),
                    )
                    || this.data.lock().map_or(true, |d| d.open_request != request)
                    || this
                        .core
                        .directory_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
                        != epoch
                    || this
                        .core
                        .servers_revision
                        .load(std::sync::atomic::Ordering::Acquire)
                        != revision
                    || !this.allow_open(&app, &id, true)
                {
                    return;
                }
                match result {
                    Ok(Ok(identity)) => this.open(&app, &id, Some(identity)),
                    Ok(Err(e)) => error(&app, &e),
                    Err(e) => error(&app, &e.to_string()),
                }
            });
        });
    }

    #[cfg(test)]
    pub(crate) fn settings_replies(&self) -> usize {
        self.data.lock().unwrap().settings_replies
    }

    fn open(
        &self,
        app: &AppWindow,
        id: &str,
        identity: Option<crate::services::server::config::Identity>,
    ) {
        app.global::<Nav>().invoke_scope_invalidated();
        self.cancel_action(app);
        app.global::<crate::FilesModel>().invoke_close();
        app.global::<crate::WorldsModel>().invoke_close();
        app.global::<crate::ServerBackupsModel>().invoke_close();
        app.global::<crate::ModsModel>().invoke_close();
        app.global::<crate::PlayersModel>().invoke_close();
        app.global::<crate::ConfigModel>().invoke_close();
        app.global::<Nav>().set_server_id(id.into());
        app.global::<crate::LaunchModel>().invoke_close();
        app.global::<Nav>().invoke_show_screen("server".into());
        let view = app.global::<ServerView>();
        view.invoke_select_identity(id.into());
        view.set_name(id.into());
        view.set_status("stopped".into());
        view.set_core("".into());
        view.set_core_label("".into());
        view.set_version("".into());
        view.set_loader("".into());
        view.set_type_resolved(identity.is_some());
        set_core_identity(
            app,
            identity.as_ref().map_or("", |i| i.core.as_str()),
            identity.as_ref().is_some_and(|i| i.proxy),
        );
        view.invoke_show_tab("console".into());
        sync_header(app);
        if let Ok(mut d) = self.data.lock() {
            d.selection += 1;
            d.input_revision += 1;
            d.logs_pending = false;
            let generation = d.console.open(id, view.get_status().as_str());
            d.dirty = true;
            let _ = self.tail.send(TailRequest {
                id: id.into(),
                generation,
                clear: false,
            });
        }
        input(app, "".into(), false);
        app.global::<ConsoleModel>().invoke_reset_output();
        let c = app.global::<ConsoleModel>();
        c.set_query("".into());
        c.set_following(true);
        let l = app.global::<LogsModel>();
        l.invoke_reset_output();
        l.set_source_file("".into());
        l.set_source_checkpoint("".into());
        l.set_source_server(id.into());
        l.set_source_lines(ModelRc::default());
        l.set_source_row_ids(ModelRc::default());
        l.set_lines(ModelRc::default());
        l.set_total_lines("0".into());
        l.set_path("".into());
        l.set_error("".into());
        l.set_loading(false);
        l.set_truncated(false);
        l.set_following(true);
        self.flush(app);
        if let Some(identity) = identity {
            view.invoke_select_tab(if identity.proxy { "velocity" } else { "config" }.into());
        }
    }

    fn close_selected(&self, app: &AppWindow, deleted: bool, leave_dashboard: bool) {
        app.global::<Nav>().invoke_scope_invalidated();
        let deleted_id = app.global::<ServerView>().get_server_id().to_string();
        self.cancel_action(app);
        if let Ok(mut d) = self.data.lock() {
            d.selection += 1;
            d.open_request += 1;
            d.input_revision += 1;
            d.console.back();
            d.logs_pending = false;
            d.dirty = true;
        }
        // Explicit Delete confirmation covers unsaved drafts ONLY on successful
        // deletion of the still-selected ticket. Ordinary Back/tab guards stay.
        if deleted {
            if let Ok(mut d) = self.data.lock() {
                let generation = d.console.generation;
                d.console = ConsoleState::default();
                d.console.generation = generation;
                d.histories.remove(&deleted_id);
                d.sending.retain(|(id, _)| id != &deleted_id);
            }
            app.global::<crate::ConfigModel>().set_dirty(false);
            app.global::<crate::VelocityModel>().set_dirty(false);
            app.global::<crate::EditorModel>().set_dirty(false);
        }
        if leave_dashboard {
            app.global::<Nav>().invoke_show_screen("servers".into());
        }
        app.global::<Nav>().set_server_id("".into());
        let v = app.global::<ServerView>();
        v.invoke_select_identity("".into());
        v.set_name("".into());
        v.set_core("".into());
        v.set_core_label("".into());
        v.set_version("".into());
        v.set_loader("".into());
        v.set_status("stopped".into());
        v.set_is_proxy(false);
        v.set_type_resolved(false);
        v.set_mods_available(false);
        v.set_uses_plugins(false);
        v.invoke_show_tab("console".into());
        let c = app.global::<ConsoleModel>();
        c.set_loading(false);
        c.set_command("".into());
        c.set_command_bytes(0);
        c.set_hints_visible(false);
        c.invoke_reset_output();
        let l = app.global::<LogsModel>();
        l.invoke_reset_output();
        l.set_source_file("".into());
        l.set_source_checkpoint("".into());
        l.set_source_server("".into());
        l.set_source_lines(ModelRc::default());
        l.set_source_row_ids(ModelRc::default());
        l.set_loading(false);
        l.set_lines(ModelRc::default());
        l.set_error("".into());
        l.set_path("".into());
        l.set_total_lines("0".into());
        l.set_truncated(false);
        app.global::<crate::LaunchModel>().invoke_close();
        app.global::<crate::FilesModel>().invoke_close();
        app.global::<crate::WorldsModel>().invoke_close();
        app.global::<crate::ServerBackupsModel>().invoke_close();
        app.global::<crate::ModsModel>().invoke_close();
        app.global::<crate::PlayersModel>().invoke_close();
        app.global::<crate::ConfigModel>().invoke_close();
        app.global::<crate::VelocityModel>().invoke_close();
        app.global::<crate::ConfigModel>().set_server_id("".into());
        app.global::<crate::VelocityModel>()
            .set_server_id("".into());
        app.global::<crate::ConfigModel>().set_ready(false);
        app.global::<crate::VelocityModel>().set_ready(false);
        self.flush(app);
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn backup_restored(&self, app: &AppWindow, id: &str) {
        if app.global::<ServerView>().get_server_id() == id {
            self.close_selected(
                app,
                true,
                app.global::<Nav>().get_current_screen() == "server",
            );
        }
    }
    fn cancel_action(&self, app: &AppWindow) {
        if let Ok(mut d) = self.data.lock() {
            d.pending_action = None;
            d.approved_action = None;
        }
        let v = app.global::<ServerView>();
        v.set_action_open(false);
        v.set_action_kind("".into());
        v.set_action_name("".into());
    }
    fn capture_action(
        &self,
        app: &AppWindow,
        kind: &str,
        id: &str,
        header: bool,
    ) -> Option<ActionTicket> {
        let settings = self.core.settings.try_lock().ok()?.clone();
        Some(ActionTicket {
            kind: kind.into(),
            id: id.into(),
            name: app.global::<ServerView>().get_name().to_string(),
            settings,
            epoch: self
                .core
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire),
            selection: self.data.lock().ok()?.selection,
            header,
        })
    }
    fn current_ticket(&self, app: &AppWindow, ticket: &ActionTicket) -> bool {
        self.core
            .directory_epoch
            .load(std::sync::atomic::Ordering::Acquire)
            == ticket.epoch
            && self
                .data
                .lock()
                .is_ok_and(|d| d.selection == ticket.selection)
            && app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_server_id() == ticket.id
    }
    fn request_action(&self, kind: &str) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let v = app.global::<ServerView>();
        let id = v.get_server_id();
        if !matches!(kind, "restart" | "kill" | "delete")
            || crate::provision_view::busy(&app)
            || crate::backups_view::blocks_server_action(&app, &id)
            || self
                .core
                .quitting
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        if id.is_empty() || app.global::<Nav>().get_current_screen() != "server" {
            return;
        }
        self.cancel_action(&app);
        let Some(ticket) = self.capture_action(&app, kind, &id, true) else {
            error(&app, "Settings are busy; retry");
            return;
        };
        v.set_action_kind(kind.into());
        v.set_action_name(ticket.name.clone().into());
        v.set_action_open(true);
        let mut data = self
            .data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        data.open_request += 1;
        data.pending_action = Some(ticket);
    }
    fn confirm_action(&self) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if crate::backups_view::blocks_server_action(
            &app,
            &app.global::<ServerView>().get_server_id(),
        ) {
            return;
        }
        let ticket = self
            .data
            .lock()
            .ok()
            .and_then(|mut d| d.pending_action.take());
        app.global::<ServerView>().set_action_open(false);
        app.global::<ServerView>().set_action_kind("".into());
        let Some(ticket) = ticket else { return };
        if !self.current_ticket(&app, &ticket) {
            error(&app, "Server selection or directory changed; retry");
            return;
        }
        let id = ticket.id.clone();
        let kind = ticket.kind.clone();
        if kind != "restart" {
            self.data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .approved_action = Some(ticket);
        }
        match kind.as_str() {
            "kill" => app.global::<ServersModel>().invoke_kill(id.into()),
            "delete" => app.global::<ServersModel>().invoke_delete(id.into()),
            "restart" => app.global::<ServersModel>().invoke_restart(id.into()),
            _ => {}
        }
    }
    fn take_ticket(&self, app: &AppWindow, kind: &str, id: &str) -> Option<ActionTicket> {
        if crate::backups_view::blocks_server_action(app, id) {
            return None;
        }
        let approved = self.data.lock().ok().and_then(|mut d| {
            if d.approved_action
                .as_ref()
                .is_some_and(|t| t.kind == kind && t.id == id)
            {
                d.approved_action.take()
            } else {
                None
            }
        });
        let ticket = approved.or_else(|| self.capture_action(app, kind, id, false));
        // Main-card callers have no approved header ticket. A contended
        // Settings snapshot must be an explicit retryable rejection, not a
        // command silently lost after its confirmation dialog has closed.
        if ticket.is_none() {
            error(app, "Settings are busy; retry");
        }
        ticket
    }
    pub(crate) fn kill(&self, id: &str, sink: crate::services::events::SharedSink) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let Some(ticket) = self.take_ticket(&app, "kill", id) else {
            return;
        };
        let b = self.clone();
        tokio::spawn(async move {
            let result = async {
                let _lease =
                    runtime::reserve(&b.core.process, &ticket.settings, &ticket.id, false).await?;
                if b.core
                    .directory_epoch
                    .load(std::sync::atomic::Ordering::Acquire)
                    != ticket.epoch
                {
                    return Err("Server directory changed; retry".into());
                }
                process::kill(sink.as_ref(), &b.core.process, &ticket.id).await
            }
            .await;
            if let Err(e) = result {
                let weak = b.weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        error(&app, &e);
                    }
                });
            }
        });
    }
    /// For a live window, snapshot rejection reports an error and completes
    /// false synchronously; admitted work completes on the UI thread. If the
    /// window is already gone (or disappears before delivery), UI completion is
    /// intentionally dropped, just like the asynchronous result notification.
    pub(crate) fn delete(
        &self,
        id: &str,
        sink: crate::services::events::SharedSink,
        completed: impl FnOnce(bool) + Send + 'static,
    ) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let Some(ticket) = self.take_ticket(&app, "delete", id) else {
            completed(false);
            return;
        };
        let b = self.clone();
        tokio::spawn(async move {
            let result = if ticket.header {
                manager::delete_server_guarded(
                    sink.as_ref(),
                    &b.core.process,
                    &ticket.settings,
                    &ticket.id,
                    &b.core.directory_epoch,
                    ticket.epoch,
                )
                .await
            } else if b
                .core
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire)
                != ticket.epoch
            {
                Err("Server directory changed; retry".into())
            } else {
                manager::delete_server(sink.as_ref(), &b.core.process, &ticket.settings, &ticket.id)
                    .await
            };
            let success = result.is_ok();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(app) = b.weak.upgrade() else { return };
                b.deleted_result(&app, &ticket, result);
                completed(success);
            });
        });
    }
    fn deleted_result(&self, app: &AppWindow, ticket: &ActionTicket, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if self.current_ticket(app, ticket) {
                    self.close_selected(app, true, true);
                }
                app.global::<ToastsModel>().invoke_push(
                    crate::settings_view::translate(app, "Server deleted").into(),
                    "success".into(),
                );
            }
            Err(e) => error(app, &e),
        }
    }

    pub fn event(&self, app: &AppWindow, event: &SinkEvent) {
        if app.global::<Nav>().get_current_screen() != "server" {
            return;
        }
        if let Ok(mut d) = self.data.lock() {
            match event {
                SinkEvent::ConsoleScoped {
                    id,
                    sequence,
                    line,
                    scope,
                } if id == &d.console.server && scope.is_current_for(id) => {
                    d.console.live(id, *sequence, line.clone());
                    d.dirty = true;
                }
                SinkEvent::ConsoleRecord { id, sequence, line } if id == &d.console.server => {
                    d.console.live(id, *sequence, line.clone());
                    d.dirty = true;
                }
                SinkEvent::ConsoleLine { id, line } if id == &d.console.server => {
                    d.console.append(line);
                    d.dirty = true;
                }
                SinkEvent::Status { id, state, .. } if id == &d.console.server => {
                    d.console.status(state);
                    d.dirty = true;
                    app.global::<ServerView>().set_status(state.into());
                }
                _ => {}
            }
        }
    }

    /// Synchronize changed rows only, once per channel batch. No joined text,
    /// and unchanged prefixes of the virtual ListView retain their model rows.
    pub fn flush(&self, app: &AppWindow) {
        // Keep the ordered console state/live markers, but do not clone,
        // lowercase, filter and republish up to 8000 rows while in the tray.
        if !self
            .core
            .ui_visible
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let Ok(mut d) = self.data.lock() else {
            return;
        };
        if !d.dirty {
            return;
        }
        d.dirty = false;
        let model = app.global::<ConsoleModel>();
        model.set_source_server(d.console.server.as_str().into());
        let query = d.console.query.to_lowercase();
        model.set_source_row_ids(ModelRc::new(VecModel::from(
            d.console
                .lines
                .iter()
                .zip(&d.console.row_ids)
                .filter(|(line, _)| line.to_lowercase().contains(&query))
                .map(|(_, id)| SharedString::from(id.to_string()))
                .collect::<Vec<_>>(),
        )));
        model.set_source_lines(ModelRc::new(VecModel::from(
            d.console
                .lines
                .iter()
                .filter(|_| !d.console.server.is_empty())
                .map(|s| SharedString::from(s.as_str()))
                .collect::<Vec<_>>(),
        )));
        sync_lines(
            model.get_lines(),
            d.console
                .visible()
                .map(|s| {
                    if s == "=== Server stopped ===" {
                        SharedString::from(crate::settings_view::translate(app, s.as_str()))
                    } else {
                        SharedString::from(s.as_str())
                    }
                })
                .collect(),
            |lines| model.set_lines(lines),
        );
        model.set_line_count(d.console.lines.len() as i32);
        model.set_loading(d.console.loading);
        model.set_booted(d.console.booted);
        model.invoke_present();
    }

    fn send(&self) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let command = app
            .global::<ConsoleModel>()
            .get_command()
            .trim()
            .to_string();
        if command.trim_start_matches('/').trim().is_empty() {
            return;
        }
        let (id, selection, revision) = {
            let Ok(mut d) = self.data.lock() else {
                return;
            };
            let id = d.console.server.clone();
            let revision = d.input_revision;
            if id.is_empty() || !d.sending.insert((id.clone(), revision)) {
                return;
            }
            (id, d.selection, revision)
        };
        let b = self.clone();
        tokio::spawn(async move {
            let result = process::send_input(&b.core.process, &id, &command).await;
            let _ = slint::invoke_from_event_loop(move || {
                let Some(app) = b.weak.upgrade() else {
                    return;
                };
                if let Ok(mut d) = b.data.lock() {
                    d.sending.remove(&(id.clone(), revision));
                    match result {
                        Ok(()) => {
                            d.histories.entry(id).or_default().record(command);
                            if d.selection == selection && d.input_revision == revision {
                                d.input_revision += 1;
                                input(&app, "".into(), false);
                            }
                        }
                        Err(e) => error(&app, &e),
                    }
                }
            });
        });
    }

    fn history(&self, up: bool) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if let Ok(mut d) = self.data.lock() {
            let id = d.console.server.clone();
            d.input_revision += 1;
            let history = d.histories.entry(id).or_default();
            let text = if up {
                history.up(app.global::<ConsoleModel>().get_command().as_str())
            } else {
                history.down()
            };
            input(&app, text.into(), false);
        }
    }
    fn choose(&self, delta: i32) {
        if let Some(app) = self.weak.upgrade() {
            let c = app.global::<ConsoleModel>();
            let n = c.get_suggestions().row_count() as i32;
            if n > 0 && c.get_hints_visible() {
                c.set_suggestion_index((c.get_suggestion_index() + delta).rem_euclid(n));
            }
        }
    }

    pub(crate) fn presentation_visibility_changed(&self, app: &AppWindow, visible: bool) {
        if let Ok(mut d) = self.data.lock() {
            d.presentation_generation = d.presentation_generation.wrapping_add(1);
            d.logs_pending = false;
            d.dirty = true;
        }
        if visible {
            self.flush(app);
            app.global::<ConsoleModel>().invoke_present();
            app.global::<LogsModel>().invoke_present();
            if app.global::<ServerView>().get_active_tab() == "logs" {
                self.refresh_logs(app); // refresh stopped servers too, without waiting for a poll
            }
        } else {
            app.global::<LogsModel>().set_loading(false);
        }
    }

    fn refresh_logs(&self, app: &AppWindow) {
        if app.global::<Nav>().get_current_screen() != "server"
            || !self
                .core
                .ui_visible
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let epoch = self
            .core
            .directory_epoch
            .load(std::sync::atomic::Ordering::SeqCst);
        let (id, selection, presentation_generation) = {
            let Ok(mut d) = self.data.lock() else {
                return;
            };
            if d.console.server.is_empty() {
                return;
            }
            if d.logs_inflight {
                d.logs_pending = true;
                app.global::<LogsModel>().set_loading(true);
                return;
            }
            d.logs_inflight = true;
            d.logs_pending = false;
            (
                d.console.server.clone(),
                d.selection,
                d.presentation_generation,
            )
        };
        app.global::<LogsModel>().set_loading(true);
        let b = self.clone();
        let source_id = id.clone();
        #[cfg(test)]
        let gate = self
            .data
            .lock()
            .ok()
            .and_then(|mut data| data.logs_read_gate.take());
        let previous = app.global::<LogsModel>();
        let checkpoint = if previous.get_source_checkpoint().is_empty() {
            None
        } else {
            previous
                .get_total_lines()
                .parse::<u64>()
                .ok()
                .map(|n| (n, previous.get_source_checkpoint().to_string()))
        };
        tokio::spawn(async move {
            let settings = b.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking(move || {
                logs::read_with_checkpoint(
                    &settings.server_folder(&id),
                    logs::UI_MAX_LINES,
                    checkpoint,
                )
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.ready.send(());
                let _ = gate.release.await;
            }
            let _ = slint::invoke_from_event_loop(move || {
                let Some(app) = b.weak.upgrade() else {
                    return;
                };
                let (same_selection, same_presentation, pending) = if let Ok(mut d) = b.data.lock()
                {
                    d.logs_inflight = false;
                    (
                        d.selection == selection,
                        d.presentation_generation == presentation_generation,
                        std::mem::take(&mut d.logs_pending),
                    )
                } else {
                    return;
                };
                let same_directory = b
                    .core
                    .directory_epoch
                    .load(std::sync::atomic::Ordering::SeqCst)
                    == epoch;
                let current = same_selection
                    && same_directory
                    && same_presentation
                    && b.core.ui_visible.load(std::sync::atomic::Ordering::Acquire);
                if same_selection && !same_directory {
                    let model = app.global::<LogsModel>();
                    model.invoke_reset_output();
                    model.set_loading(false);
                    model.set_source_server("".into());
                    model.set_source_file("".into());
                    model.set_source_checkpoint("".into());
                    model.set_lines(ModelRc::default());
                    model.set_source_lines(ModelRc::default());
                    model.set_source_row_ids(ModelRc::default());
                    model.set_path("".into());
                    model.set_error("".into());
                    model.set_total_lines("0".into());
                    model.set_truncated(false);
                }
                if current {
                    let model = app.global::<LogsModel>();
                    model.set_loading(false);
                    match result {
                        Ok(view) => {
                            if view.path.is_empty()
                                || model.get_source_file() != view.file_identity
                                || !view.continued
                            {
                                model.invoke_reset_output();
                            }
                            model.set_source_file(view.file_identity.into());
                            model.set_source_checkpoint(view.checkpoint.into());
                            model.set_source_server(source_id.into());
                            model.set_source_row_ids(ModelRc::new(VecModel::from(
                                view.row_ids.into_iter().map(Into::into).collect::<Vec<_>>(),
                            )));
                            model.set_source_lines(ModelRc::new(VecModel::from(
                                view.lines
                                    .iter()
                                    .map(|s| s.as_str().into())
                                    .collect::<Vec<SharedString>>(),
                            )));
                            sync_lines(
                                model.get_lines(),
                                view.lines.into_iter().map(Into::into).collect(),
                                |lines| model.set_lines(lines),
                            );
                            model.set_path(view.path.into());
                            model.set_total_lines(view.total_lines.to_string().into());
                            model.set_truncated(view.truncated);
                            model.set_error("".into());
                            model.invoke_present();
                        }
                        Err(e) => {
                            model.invoke_reset_output();
                            model.set_source_file("".into());
                            model.set_source_checkpoint("".into());
                            model.set_source_lines(ModelRc::default());
                            model.set_source_row_ids(ModelRc::default());
                            model.set_error(e.into());
                            model.set_lines(ModelRc::default());
                            model.set_path("".into());
                            model.set_total_lines("0".into());
                            model.set_truncated(false);
                        }
                    }
                }
                if pending
                    && b.core.ui_visible.load(std::sync::atomic::Ordering::Acquire)
                    && app.global::<Nav>().get_current_screen() == "server"
                    && app.global::<ServerView>().get_active_tab() == "logs"
                {
                    b.refresh_logs(&app);
                }
            });
        });
    }
}

fn poll_allowed(app: &AppWindow, core: &CoreState) -> bool {
    app.window().is_visible()
        && core.ui_visible.load(std::sync::atomic::Ordering::Relaxed)
        && app.global::<Nav>().get_current_screen() == "server"
        && app.global::<ServerView>().get_active_tab() == "logs"
        && matches!(
            app.global::<ServerView>().get_status().as_str(),
            "running" | "starting" | "stopping"
        )
}

pub(crate) fn sync_header(app: &AppWindow) {
    sync_header_fields(app);
    app.global::<crate::ConsoleStats>().invoke_refresh();
}

/// Inventory publication synchronizes these fields before its explicitly
/// guarded stats refresh; other event paths retain `sync_header` above.
pub(crate) fn sync_header_fields(app: &AppWindow) {
    let view = app.global::<ServerView>();
    let id = view.get_server_id();
    if let Some(item) = app
        .global::<ServersModel>()
        .get_items()
        .iter()
        .find(|item| item.id == id)
    {
        view.set_name(item.name);
        view.set_status(item.status);
        if !view.get_type_resolved() {
            set_core_identity(app, &item.core, item.is_proxy);
        }
        view.set_version(item.mc_version);
        view.set_loader(item.loader_version);
    } else {
        if !view.get_type_resolved() {
            set_core_identity(app, "", false);
        }
        view.set_version("".into());
        view.set_loader("".into());
    }
}

fn set_core_identity(app: &AppWindow, core: &str, proxy: bool) {
    let view = app.global::<ServerView>();
    view.set_is_proxy(proxy);
    view.set_core_label(core.to_uppercase().into());
    view.set_core(core.into());
    let capability = crate::services::server::mods::capability(core);
    view.set_mods_available(capability.visible);
    view.set_uses_plugins(capability.project_type == "plugin");
}

fn input(app: &AppWindow, text: SharedString, show: bool) {
    let c = app.global::<ConsoleModel>();
    let list: Vec<_> = suggestions(text.as_str())
        .into_iter()
        .map(|(name, hint)| CommandSuggestion {
            name: name.into(),
            hint: crate::settings_view::translate(app, hint).into(),
        })
        .collect();
    c.set_hints_visible(show && !list.is_empty());
    c.set_suggestion_index(0);
    c.set_suggestions(ModelRc::new(VecModel::from(list)));
    c.set_command(text);
    c.set_command_bytes(c.get_command().len().min(i32::MAX as usize) as i32);
}
fn error(app: &AppWindow, message: &str) {
    app.global::<ToastsModel>().invoke_push(
        crate::settings_view::translate(app, message).into(),
        "error".into(),
    );
}
fn sync_lines(
    model: ModelRc<SharedString>,
    lines: Vec<SharedString>,
    set: impl FnOnce(ModelRc<SharedString>),
) {
    let Some(rows) = model.as_any().downcast_ref::<VecModel<SharedString>>() else {
        set(ModelRc::new(VecModel::from(lines)));
        return;
    };
    for (i, line) in lines.iter().enumerate() {
        if i >= rows.row_count() {
            rows.push(line.clone());
        } else if rows.row_data(i).as_ref() != Some(line) {
            rows.set_row_data(i, line.clone());
        }
    }
    while rows.row_count() > lines.len() {
        rows.remove(rows.row_count() - 1);
    }
}

#[cfg(all(test, unix))]
mod tests;
