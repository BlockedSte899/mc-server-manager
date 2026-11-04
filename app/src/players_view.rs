//! Visible-only player snapshots, guarded stdin commands and one cancellable
//! bounded avatar batch. Online events invalidate older filesystem snapshots.
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        events::SinkEvent,
        server::{config, mods::media, players, process, runtime},
        settings::Settings,
    },
    AppWindow, Nav, OnlinePlayer, PlayersModel, ServerView,
};
use futures_util::{stream, StreamExt};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::sync::{atomic::Ordering, Arc, Mutex};
use std::time::{Duration, Instant};
type Avatar = Arc<dyn Fn(String) -> Job<Result<Vec<u8>, String>> + Send + Sync>;
#[derive(Clone)]
pub(crate) struct Dependencies {
    pub avatar: Avatar,
    pub after_snapshot: Arc<dyn Fn() + Send + Sync>,
}
impl Default for Dependencies {
    fn default() -> Self {
        Self {
            after_snapshot: Arc::new(|| {}),
            avatar: Arc::new(|name| {
                Box::pin(async move {
                    let url = format!("https://mc-heads.net/avatar/{name}/16");
                    let temp = tokio::time::timeout(
                        Duration::from_secs(8),
                        media::fetch(&url, 256 * 1024),
                    )
                    .await
                    .map_err(|_| "Avatar timed out")??;
                    tokio::task::spawn_blocking(move || {
                        std::fs::read(temp.path()).map_err(|_| "Cannot read avatar".into())
                    })
                    .await
                    .map_err(|e| e.to_string())?
                })
            }),
        }
    }
}
#[derive(Clone)]
struct Scope {
    id: config::Identity,
    settings: Settings,
    epoch: u64,
    generation: u64,
    instance: Option<Instant>,
}
#[derive(Default)]
struct Session {
    input_revision: u64,
    generation: u64,
    event: u64,
    inflight: bool,
    pending: bool,
    pending_list: bool,
    active: bool,
    scope: Option<Scope>,
    avatar_task: Option<tokio::task::AbortHandle>,
    avatar_revision: u64,
    names: Vec<String>,
}
#[derive(Clone)]
pub(crate) struct PlayersController {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    data: Arc<Mutex<Session>>,
    deps: Dependencies,
    cache: Arc<media::Cache>,
}
impl PlayersController {
    fn state(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn visible(&self, app: &AppWindow) -> bool {
        if self.core.quitting.load(Ordering::Acquire) {
            return false;
        }
        app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_active_tab() == "players"
            && self.core.ui_visible.load(Ordering::Acquire)
    }
    fn accepted(&self, app: &AppWindow, s: &Scope) -> bool {
        let d = self.state();
        d.active
            && d.generation == s.generation
            && self.core.directory_epoch.load(Ordering::Acquire) == s.epoch
            && app.global::<ServerView>().get_server_id() == s.id.id
            && self.visible(app)
    }
    fn close(&self, app: &AppWindow) {
        let mut d = self.state();
        d.generation += 1;
        d.active = false;
        d.scope = None;
        d.inflight = false;
        d.pending = false;
        d.names.clear();
        if let Some(t) = d.avatar_task.take() {
            t.abort();
        }
        let m = app.global::<PlayersModel>();
        m.set_loading(false);
        m.set_refreshing(false);
        m.set_syncing(false);
        m.set_busy(false);
        m.set_ready(false);
        m.set_server_id("".into());
        m.set_online(ModelRc::default());
    }
    fn open(&self, app: &AppWindow, id: &str) {
        if !self.visible(app) || app.global::<ServerView>().get_server_id() != id {
            return;
        }
        self.close(app);
        {
            let mut d = self.state();
            d.active = true;
        }
        let m = app.global::<PlayersModel>();
        m.set_server_id(id.into());
        m.set_loading(true);
        m.set_error("".into());
        m.set_is_proxy(app.global::<ServerView>().get_is_proxy());
        m.set_whitelist_name("".into());
        m.set_op_name("".into());
        m.set_ban_target("".into());
        m.set_command("".into());
        m.set_can_send(false);
        self.refresh(app, true);
    }
    pub(crate) fn refresh(&self, app: &AppWindow, request_list: bool) {
        if !self.visible(app) || !self.state().active {
            return;
        }
        if self.state().inflight {
            self.state().pending = true;
            self.state().pending_list |= request_list;
            return;
        }
        let generation = self.state().generation;
        let event = self.state().event;
        self.state().inflight = true;
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        let id = app.global::<PlayersModel>().get_server_id().to_string();
        let m = app.global::<PlayersModel>();
        m.set_refreshing(true);
        if request_list {
            self.cache.clear_failures();
        }
        let this = self.clone();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result: Result<(Scope, players::PlayersView), String> = async {
                let identity = tokio::task::spawn_blocking({
                    let settings = settings.clone();
                    let id = id.clone();
                    move || config::Identity::load(&settings, &id)
                })
                .await
                .map_err(|e| e.to_string())??;
                let instance = this
                    .core
                    .process
                    .running
                    .lock()
                    .await
                    .get(&id)
                    .map(|r| r.started_at);
                let cached = if instance.is_some() {
                    this.core.players.lock().await.get(&id).cloned()
                } else {
                    None
                };
                let tail = if instance.is_some() && cached.is_none() {
                    process::console_tail(&this.core.process, &id).await
                } else {
                    vec![]
                };
                let online = if let Some(c) = cached {
                    c
                } else if instance.is_some() {
                    let parse = if identity.proxy {
                        players::parse_online_velocity
                    } else {
                        players::parse_online
                    };
                    let parsed = parse(&tail);
                    if parsed.1 > 0 {
                        parsed
                    } else {
                        let root = identity.root.clone();
                        tokio::task::spawn_blocking(move || {
                            parse(&players::bounded_log_tail(&root))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    }
                } else {
                    (vec![], 0)
                };
                let scope = Scope {
                    id: identity.clone(),
                    settings: settings.clone(),
                    epoch,
                    generation,
                    instance,
                };
                let mut view =
                    tokio::task::spawn_blocking(move || players::read_checked(&identity.root))
                        .await
                        .map_err(|e| e.to_string())??;
                view.online = online
                    .0
                    .into_iter()
                    .filter(|n| players::is_valid_name(n))
                    .take(256)
                    .collect();
                if online.1 > 0 {
                    view.max_online = online.1;
                }
                Ok((scope, view))
            }
            .await;
            let barrier = this.deps.after_snapshot.clone();
            let _ = tokio::task::spawn_blocking(move || barrier()).await;
            let unchanged = this.core.settings.lock().await.servers_dir() == settings.servers_dir();
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.state().generation != generation || !this.state().active {
                    return;
                }
                this.state().inflight = false;
                let m = app.global::<PlayersModel>();
                m.set_loading(false);
                m.set_refreshing(false);
                if !unchanged || this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    m.set_ready(false);
                    m.set_error("Server directory changed; reopen Players".into());
                    return;
                }
                match result {
                    Ok((scope, view)) => {
                        if !this.accepted(&app, &scope) {
                            return;
                        }
                        this.state().scope = Some(scope.clone());
                        m.set_ready(true);
                        m.set_is_proxy(scope.id.proxy);
                        if this.state().event == event {
                            m.set_max_online(view.max_online);
                        }
                        m.set_whitelist_enabled(view.whitelist_enabled);
                        set_strings(
                            m.get_whitelist(),
                            view.whitelist.into_iter().map(|e| e.name).collect(),
                            |r| m.set_whitelist(r),
                        );
                        set_strings(
                            m.get_ops(),
                            view.ops.into_iter().map(|e| e.name).collect(),
                            |r| m.set_ops(r),
                        );
                        set_strings(
                            m.get_banned(),
                            view.banned.into_iter().map(|e| e.name).collect(),
                            |r| m.set_banned(r),
                        );
                        set_strings(m.get_banned_ips(), view.banned_ips, |r| m.set_banned_ips(r));
                        set_strings(
                            m.get_usercache(),
                            view.usercache.into_iter().map(|e| e.name).collect(),
                            |r| m.set_usercache(r),
                        );
                        m.set_error("".into());
                        if this.state().event == event {
                            this.online(
                                &app,
                                &scope,
                                if app.global::<ServerView>().get_status() == "running" {
                                    view.online
                                } else {
                                    vec![]
                                },
                            );
                        }
                        if request_list && scope.instance.is_some() {
                            this.command(&app, "list", "");
                        }
                    }
                    Err(e) => {
                        m.set_error(e.into());
                    }
                }
                let (pending, list) = {
                    let mut d = this.state();
                    (
                        std::mem::take(&mut d.pending),
                        std::mem::take(&mut d.pending_list),
                    )
                };
                if pending {
                    this.refresh(&app, list);
                }
            });
        });
    }
    fn online(&self, app: &AppWindow, scope: &Scope, names: Vec<String>) {
        let names: Vec<_> = names
            .into_iter()
            .filter(|n| players::is_valid_name(n))
            .take(256)
            .collect();
        let changed = self.state().names != names;
        if changed {
            let mut d = self.state();
            if let Some(t) = d.avatar_task.take() {
                t.abort();
            }
            d.avatar_revision += 1;
        }
        self.state().names = names.clone();
        let m = app.global::<PlayersModel>();
        let rows = names
            .iter()
            .map(|name| {
                let decoded = self.cache.get(name).flatten();
                OnlinePlayer {
                    name: name.into(),
                    placeholder: decoded.is_none(),
                    avatar: decoded.as_ref().map(image).unwrap_or_default(),
                }
            })
            .collect::<Vec<_>>();
        sync_online(m.get_online(), rows, |r| m.set_online(r));
        m.set_cache_count(self.cache.len() as i32);
        if !changed && self.state().avatar_task.is_some() {
            return;
        }
        let missing: Vec<_> = names
            .into_iter()
            .filter(|n| self.cache.get(n).is_none())
            .collect();
        if missing.is_empty() {
            return;
        }
        let revision = {
            let mut d = self.state();
            if let Some(t) = d.avatar_task.take() {
                t.abort();
            }
            d.avatar_revision += 1;
            d.avatar_revision
        };
        let this = self.clone();
        let scope = scope.clone();
        let task = tokio::spawn(async move {
            let mut jobs = stream::iter(missing)
                .map(|name| {
                    let deps = this.deps.clone();
                    async move {
                        let result = (deps.avatar)(name.clone()).await;
                        let decoded = match result {
                            Ok(bytes) => tokio::task::spawn_blocking(move || {
                                media::thumbnail(&bytes, "avatar.png", 32)
                            })
                            .await
                            .ok()
                            .and_then(Result::ok),
                            Err(_) => None,
                        };
                        (name, decoded)
                    }
                })
                .buffer_unordered(4);
            while let Some((name, decoded)) = jobs.next().await {
                this.cache.insert(name.clone(), decoded.clone());
                let c = this.clone();
                let s = scope.clone();
                let weak = this.weak.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !c.accepted(&app, &s) || c.state().avatar_revision != revision {
                        return;
                    }
                    let m = app.global::<PlayersModel>();
                    let model = m.get_online();
                    if let Some(v) = model.as_any().downcast_ref::<VecModel<OnlinePlayer>>() {
                        if let Some(index) = (0..v.row_count())
                            .find(|&i| v.row_data(i).is_some_and(|r| r.name == name))
                        {
                            if let Some(mut row) = v.row_data(index) {
                                row.placeholder = decoded.is_none();
                                row.avatar = decoded.as_ref().map(image).unwrap_or_default();
                                v.set_row_data(index, row);
                            }
                        }
                    }
                    m.set_cache_count(c.cache.len() as i32);
                });
            }
            drop(jobs);
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.accepted(&app, &scope) && this.state().avatar_revision == revision {
                    this.state().avatar_task = None;
                }
            });
        });
        self.state().avatar_task = Some(task.abort_handle());
    }
    fn command(&self, app: &AppWindow, kind: &str, target: &str) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if !self.accepted(app, &scope)
            || app.global::<PlayersModel>().get_busy()
            || app.global::<ServerView>().get_status() != "running"
            || scope.instance.is_none()
        {
            return;
        }
        let kind = if kind == "ban-target" {
            if target.parse::<std::net::IpAddr>().is_ok() {
                "ban-ip"
            } else {
                "ban"
            }
        } else {
            kind
        };
        let command = match players::action(kind, target, scope.id.proxy) {
            Ok(c) => c,
            Err(e) => {
                app.global::<PlayersModel>().set_error(e.into());
                return;
            }
        };
        let m = app.global::<PlayersModel>();
        m.set_busy(true);
        if kind == "list" {
            m.set_syncing(true);
        }
        let input = match kind {
            "command" => "command",
            "op" => "op",
            "whitelist-add" => "whitelist",
            "ban" | "ban-ip" => "ban",
            _ => "",
        }
        .to_string();
        let target = target.to_owned();
        let input_revision = self.state().input_revision;
        let this = self.clone();
        tokio::spawn(async move {
            let result = async {
                let settings = this.core.settings.lock().await;
                if settings.servers_dir() != scope.settings.servers_dir()
                    || this.core.directory_epoch.load(Ordering::Acquire) != scope.epoch
                {
                    return Err("Server directory changed; refresh Players".into());
                }
                let reservation =
                    runtime::reserve(&this.core.process, &settings, &scope.id.id, false).await?;
                drop(settings);
                let identity = scope.id.clone();
                let settings = scope.settings.clone();
                let reservation = tokio::task::spawn_blocking(move || {
                    identity.check(&settings)?;
                    Ok::<_, String>(reservation)
                })
                .await
                .map_err(|e| e.to_string())??;
                let result = process::send_input_session(
                    &this.core.process,
                    &scope.id.id,
                    &command,
                    scope.instance,
                )
                .await;
                drop(reservation);
                result
            }
            .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &scope) {
                    return;
                }
                let m = app.global::<PlayersModel>();
                m.set_busy(false);
                m.set_syncing(false);
                match result {
                    Ok(()) => {
                        if this.state().input_revision == input_revision {
                            match input.as_str() {
                                "command" if m.get_command() == target => {
                                    m.set_command("".into());
                                    m.set_can_send(false);
                                }
                                "op" if m.get_op_name() == target => m.set_op_name("".into()),
                                "whitelist" if m.get_whitelist_name() == target => {
                                    m.set_whitelist_name("".into())
                                }
                                "ban" if m.get_ban_target() == target => {
                                    m.set_ban_target("".into())
                                }
                                _ => {}
                            }
                        }
                        let c = this.clone();
                        slint::Timer::single_shot(Duration::from_millis(150), move || {
                            if let Some(app) = c.weak.upgrade() {
                                c.refresh(&app, false);
                            }
                        });
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    }
    pub(crate) fn event(&self, app: &AppWindow, event: &SinkEvent) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if !self.accepted(app, &scope) {
            return;
        }
        match event {
            SinkEvent::Status { id, state, .. } if id == &scope.id.id && state == "running" => {
                if let Some(s) = self.state().scope.as_mut() {
                    s.instance = None;
                }
                self.state().event += 1;
                self.refresh(app, false);
            }
            SinkEvent::PlayersScoped {
                id,
                names,
                max,
                root,
                session,
            } if id == &scope.id.id
                && root == &scope.id.root
                && Some(*session) == scope.instance =>
            {
                self.state().event += 1;
                if app.global::<ServerView>().get_status() == "running" {
                    app.global::<PlayersModel>().set_max_online(*max);
                    self.online(app, &scope, names.clone());
                }
            }
            SinkEvent::Players { id, names, max } if id == &scope.id.id => {
                self.state().event += 1;
                if app.global::<ServerView>().get_status() == "running" {
                    app.global::<PlayersModel>().set_max_online(*max);
                    self.online(app, &scope, names.clone());
                }
            }
            SinkEvent::Status { id, state, .. } if id == &scope.id.id && state != "running" => {
                self.state().event += 1;
                self.online(app, &scope, vec![]);
            }
            _ => {}
        }
    }
}
fn image(i: &media::Image) -> slint::Image {
    slint::Image::from_rgba8(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&i.rgba, i.width, i.height),
    )
}
fn sync_online(
    model: ModelRc<OnlinePlayer>,
    rows: Vec<OnlinePlayer>,
    set: impl FnOnce(ModelRc<OnlinePlayer>),
) {
    if let Some(v) = model.as_any().downcast_ref::<VecModel<OnlinePlayer>>() {
        while v.row_count() > rows.len() {
            v.remove(v.row_count() - 1);
        }
        for (i, row) in rows.into_iter().enumerate() {
            if i >= v.row_count() {
                v.push(row);
            } else if v.row_data(i).as_ref() != Some(&row) {
                v.set_row_data(i, row);
            }
        }
    } else {
        set(ModelRc::new(VecModel::from(rows)));
    }
}
fn set_strings(
    model: ModelRc<slint::SharedString>,
    rows: Vec<String>,
    set: impl FnOnce(ModelRc<slint::SharedString>),
) {
    let rows = rows.into_iter().map(Into::into).collect::<Vec<_>>();
    if let Some(v) = model
        .as_any()
        .downcast_ref::<VecModel<slint::SharedString>>()
    {
        while v.row_count() > rows.len() {
            v.remove(v.row_count() - 1);
        }
        for (i, row) in rows.into_iter().enumerate() {
            if i >= v.row_count() {
                v.push(row);
            } else if v.row_data(i).as_ref() != Some(&row) {
                v.set_row_data(i, row);
            }
        }
    } else {
        set(ModelRc::new(VecModel::from(rows)));
    }
}
pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: Dependencies,
) -> (PlayersController, slint::Timer) {
    let c = PlayersController {
        weak: app.as_weak(),
        core,
        data: Arc::default(),
        deps,
        cache: Arc::default(),
    };
    macro_rules! callback{($name:ident,|$b:ident,$a:ident $(,$arg:ident)*|$body:block)=>{{let $b=c.clone();app.global::<PlayersModel>().$name(move|$($arg),*|{if let Some($a)=$b.weak.upgrade(){$body}});}};}
    callback!(on_open, |b, a, id| {
        b.open(&a, &id);
    });
    callback!(on_close, |b, a| {
        b.close(&a);
    });
    callback!(on_refresh, |b, a| {
        b.refresh(&a, true);
    });
    callback!(on_request_list, |b, a| {
        b.command(&a, "list", "");
    });
    callback!(on_action, |b, a, kind, target| {
        b.command(&a, &kind, &target);
    });
    callback!(on_send_command, |b, a| {
        b.command(
            &a,
            "command",
            a.global::<PlayersModel>().get_command().as_str(),
        );
    });
    callback!(on_input_edited, |b, a, field, text| {
        b.state().input_revision += 1;
        let m = a.global::<PlayersModel>();
        match field.as_str() {
            "command" => {
                m.set_can_send(players::action("command", &text, true).is_ok());
                m.set_command(text);
            }
            "op" => m.set_op_name(text),
            "whitelist" => m.set_whitelist_name(text),
            "ban" => m.set_ban_target(text),
            _ => {}
        }
    });
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(5), {
        let c = c.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.refresh(&app, false);
            }
        }
    });
    (c, timer)
}
