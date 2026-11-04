//! Config and Velocity draft controllers. Filesystem work owns admission on
//! the blocking worker; completion never overwrites a newer UI revision.
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::{config, files, manager, runtime, velocity},
        settings::Settings,
        utils::props,
    },
    AppWindow, ConfigModel, Nav, QuickProperty, ServerView, ServersModel, VelocityBackend,
    VelocityCandidate, VelocityModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, Arc, Mutex},
};
#[derive(Clone)]
pub(crate) struct Dependencies {
    pub picker: Arc<dyn Fn() -> Job<Option<PathBuf>> + Send + Sync>,
    pub before_work: Arc<dyn Fn() + Send + Sync>,
}
impl Default for Dependencies {
    fn default() -> Self {
        Self {
            before_work: Arc::new(|| {}),
            picker: Arc::new(|| {
                Box::pin(async {
                    rfd::AsyncFileDialog::new()
                        .add_filter("PNG", &["png"])
                        .pick_file()
                        .await
                        .map(|f| f.path().to_path_buf())
                })
            }),
        }
    }
}
#[derive(Clone)]
struct Scope {
    identity: config::Identity,
    settings: Settings,
    epoch: u64,
    generation: u64,
}
#[derive(Clone)]
enum Document {
    Config(config::Properties),
    Velocity(Box<velocity::Document>),
}
#[derive(Default)]
struct Session {
    generation: u64,
    revision: u64,
    scope: Option<Scope>,
    document: Option<Document>,
    pending: Option<(String, String)>,
    active: bool,
    candidates: Vec<(String, String, String)>,
    candidates_revision: u64,
}
#[derive(Clone)]
pub(crate) struct DetailsController {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    data: Arc<Mutex<Session>>,
    deps: Dependencies,
}
impl DetailsController {
    fn state(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn accepted(&self, app: &AppWindow, s: &Scope) -> bool {
        let d = self.state();
        d.active
            && d.generation == s.generation
            && d.scope.as_ref().is_some_and(|a| a.identity == s.identity)
            && self.core.directory_epoch.load(Ordering::Acquire) == s.epoch
            && app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_server_id() == s.identity.id
            && app.global::<ServerView>().get_active_tab()
                == if s.identity.proxy {
                    "velocity"
                } else {
                    "config"
                }
    }
    fn busy(app: &AppWindow) -> bool {
        app.global::<ConfigModel>().get_saving()
            || app.global::<ConfigModel>().get_picking()
            || app.global::<VelocityModel>().get_saving()
    }
    fn guard(&self, app: &AppWindow, kind: &str, target: &str) -> bool {
        if Self::busy(app) {
            return false;
        }
        let dirty =
            app.global::<ConfigModel>().get_dirty() || app.global::<VelocityModel>().get_dirty();
        if !dirty {
            return true;
        }
        if self.state().pending.is_none() {
            self.state().pending = Some((kind.into(), target.into()));
        }
        if app.global::<ConfigModel>().get_dirty() {
            app.global::<ConfigModel>().set_discard_open(true);
        } else {
            app.global::<VelocityModel>().set_discard_open(true);
        }
        false
    }
    fn error(app: &AppWindow, proxy: bool, e: &str) {
        if proxy {
            app.global::<VelocityModel>().set_error(e.into());
        } else {
            app.global::<ConfigModel>().set_error(e.into());
        }
    }
    fn open(&self, app: &AppWindow, id: &str, proxy: bool, force: bool) {
        if app.global::<Nav>().get_current_screen() != "server"
            || app.global::<ServerView>().get_server_id() != id
            || app.global::<ServerView>().get_is_proxy() != proxy
            || app.global::<ServerView>().get_active_tab()
                != if proxy { "velocity" } else { "config" }
        {
            return;
        }
        if Self::busy(app) {
            return;
        }
        let epoch = self.core.directory_epoch.load(Ordering::Acquire);
        {
            let mut d = self.state();
            if !force
                && d.scope.as_ref().is_some_and(|s| {
                    s.identity.id == id && s.epoch == epoch && s.identity.proxy == proxy
                })
            {
                d.active = true;
                return;
            }
        }
        if !self.guard(app, "reload", "") {
            return;
        }
        let generation = {
            let mut d = self.state();
            d.generation += 1;
            d.active = true;
            d.scope = None;
            d.document = None;
            d.pending = None;
            d.generation
        };
        if proxy {
            let m = app.global::<VelocityModel>();
            m.set_server_id(id.into());
            m.set_loading(true);
            m.set_ready(false);
            m.set_error("".into());
            m.set_dirty(false);
            m.set_secret("".into());
            m.set_has_secret(false);
        } else {
            let m = app.global::<ConfigModel>();
            m.set_server_id(id.into());
            m.set_loading(true);
            m.set_ready(false);
            m.set_error("".into());
            m.set_dirty(false);
            m.set_raw("".into());
        }
        let this = self.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking({
                let settings = settings.clone();
                move || {
                    let identity = config::Identity::load(&settings, &id)?;
                    if identity.proxy != proxy {
                        return Err("Server type changed; reopen tab".into());
                    }
                    let document = if proxy {
                        Document::Velocity(Box::new(velocity::Document::load(&identity.root)?))
                    } else {
                        Document::Config(config::Properties::load(&identity.root)?)
                    };
                    let icon = if !proxy {
                        config::read(&identity.root, "server-icon.png", files::MAX_IMAGE_BYTES)
                            .and_then(|b| b.map(|b| config::icon(&b)).transpose())
                    } else {
                        Ok(None)
                    };
                    Ok((identity, document, icon))
                }
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r: Result<_, String>| r);
            let unchanged = this.core.settings.lock().await.servers_dir() == settings.servers_dir();
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.state().generation != generation || !this.state().active {
                    return;
                }
                if proxy {
                    app.global::<VelocityModel>().set_loading(false);
                } else {
                    app.global::<ConfigModel>().set_loading(false);
                }
                if !unchanged || this.core.directory_epoch.load(Ordering::Acquire) != epoch {
                    Self::error(&app, proxy, "Server directory changed; reopen tab");
                    return;
                }
                match result {
                    Ok((identity, document, icon)) => {
                        let scope = Scope {
                            identity,
                            settings,
                            epoch,
                            generation,
                        };
                        {
                            let mut d = this.state();
                            d.scope = Some(scope.clone());
                            d.document = Some(document.clone());
                            d.revision += 1;
                        }
                        match document {
                            Document::Config(p) => {
                                let m = app.global::<ConfigModel>();
                                m.set_ready(true);
                                this.publish_config(&app, &p.text, true);
                                match icon {
                                    Ok(Some(i)) => {
                                        m.set_icon(to_image(&i));
                                        m.set_has_icon(true);
                                    }
                                    Ok(None) => m.set_has_icon(false),
                                    Err(e) => {
                                        m.set_has_icon(false);
                                        m.set_error(e.into());
                                    }
                                }
                            }
                            Document::Velocity(v) => {
                                app.global::<VelocityModel>().set_ready(true);
                                publish_velocity(&app, &v.config, v.native);
                            }
                        }
                    }
                    Err(e) => Self::error(&app, proxy, &e),
                }
            });
        });
    }
    fn publish_config(&self, app: &AppWindow, text: &str, raw: bool) {
        let m = app.global::<ConfigModel>();
        if raw {
            m.set_raw(text.into());
        }
        match props::parse(text) {
            Ok(p) => {
                let rows = config::QUICK
                    .iter()
                    .filter(|k| **k != "motd")
                    .map(|k| QuickProperty {
                        key: (*k).into(),
                        value: bounded(p.get(*k).map_or("", String::as_str), 16384).into(),
                        boolean: config::BOOLS.contains(k),
                        editable: p.get(*k).is_none_or(|v| v.len() <= 16384),
                    })
                    .collect::<Vec<_>>();
                sync_rows(m.get_quick(), rows, |r| m.set_quick(r));
                let motd = p.get("motd").cloned().unwrap_or_default();
                m.set_motd(bounded(&motd, 16384).into());
                m.set_motd_editable(motd.len() <= 16384);
                m.set_preview(config::motd_preview(&motd).into());
                m.set_error(
                    if p.iter()
                        .any(|(k, v)| config::QUICK.contains(&k.as_str()) && v.len() > 16384)
                    {
                        "Quick value exceeds 16 KiB; edit the complete value in raw properties"
                    } else {
                        ""
                    }
                    .into(),
                );
            }
            Err(e) => m.set_error(e.into()),
        }
    }
    fn raw_edit(&self, app: &AppWindow, text: &str) {
        let Some(s) = self.state().scope.clone() else {
            return;
        };
        if s.identity.proxy || !self.accepted(app, &s) {
            return;
        }
        self.state().revision += 1;
        app.global::<ConfigModel>().set_raw(text.into());
        app.global::<ConfigModel>().set_dirty(true);
        self.publish_config(app, text, false);
    }
    fn quick_edit(&self, app: &AppWindow, key: &str, value: &str) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if scope.identity.proxy || !self.accepted(app, &scope) {
            return;
        }
        if !config::QUICK.contains(&key) {
            return;
        }
        let m = app.global::<ConfigModel>();
        if value.len() > 16384
            || props::parse(m.get_raw().as_str())
                .ok()
                .and_then(|p| p.get(key).map(String::len))
                .is_some_and(|n| n > 16384)
        {
            self.publish_config(app, m.get_raw().as_str(), false);
            m.set_error(
                "Quick value exceeds 16 KiB; edit the complete value in raw properties".into(),
            );
            return;
        }
        match props::set(m.get_raw().as_str(), key, value) {
            Ok(text) => {
                self.raw_edit(app, &text);
                m.set_raw(text.into());
            }
            Err(e) => m.set_error(e.into()),
        }
    }
    fn velocity_edit(&self, app: &AppWindow, key: &str, value: &str) {
        let Some(s) = self.state().scope.clone() else {
            return;
        };
        if !s.identity.proxy || !self.accepted(app, &s) {
            return;
        }
        let m = app.global::<VelocityModel>();
        match key {
            "bind" => m.set_bind(value.into()),
            "motd" => m.set_motd(value.into()),
            "show-max-players" => m.set_show_max_players(value.into()),
            "online-mode" => m.set_online_mode(value == "true"),
            "force-key-authentication" => m.set_force_key_authentication(value == "true"),
            "prevent-client-proxy-connections" => {
                m.set_prevent_client_proxy_connections(value == "true")
            }
            "forwarding-mode" => m.set_forwarding_mode(value.into()),
            "secret" => {
                m.set_secret(value.into());
                m.set_has_secret(!value.is_empty());
            }
            _ => return,
        };
        self.state().revision += 1;
        m.set_dirty(true);
    }
    fn save(&self, app: &AppWindow, proxy: bool) {
        let (scope, document, revision) = {
            let d = self.state();
            let (Some(s), Some(doc)) = (d.scope.clone(), d.document.clone()) else {
                return;
            };
            (s, doc, d.revision)
        };
        if scope.identity.proxy != proxy || !self.accepted(app, &scope) || Self::busy(app) {
            return;
        }
        let text = app.global::<ConfigModel>().get_raw().to_string();
        let mut cfg = if proxy {
            match read_velocity(app) {
                Ok(c) => Some(c),
                Err(e) => {
                    Self::error(app, true, &e);
                    return;
                }
            }
        } else {
            if let Err(e) = config::validate(&text) {
                Self::error(app, false, &e);
                return;
            }
            None
        };
        if let (Some(cfg), Document::Velocity(doc)) = (&mut cfg, &document) {
            cfg.servers.try_servers = doc.config.servers.try_servers.clone();
            cfg.forced_hosts = doc.config.forced_hosts.clone();
        }
        if proxy {
            app.global::<VelocityModel>().set_saving(true);
        } else {
            app.global::<ConfigModel>().set_saving(true);
        }
        Self::error(app, proxy, "");
        let this = self.clone();
        tokio::spawn(async move {
            let result: Result<Document, String> = async {
                let current = this.core.settings.lock().await;
                if current.servers_dir() != scope.settings.servers_dir()
                    || this.core.directory_epoch.load(Ordering::Acquire) != scope.epoch
                {
                    return Err("Server directory changed; reopen tab".into());
                }
                let reservation =
                    runtime::reserve(&this.core.process, &current, &scope.identity.id, false)
                        .await?;
                drop(current);
                let s = scope.clone();
                let core = this.core.clone();
                let barrier = this.deps.before_work.clone();
                tokio::task::spawn_blocking(move || {
                    let _reservation = reservation;
                    barrier();
                    s.identity.check(&s.settings)?;
                    if core.directory_epoch.load(Ordering::Acquire) != s.epoch {
                        return Err("Server directory changed; reopen tab".into());
                    }
                    match document {
                        Document::Config(p) => {
                            Ok(Document::Config(p.save(&s.identity.root, &text)?))
                        }
                        Document::Velocity(v) => Ok(Document::Velocity(Box::new(v.save(
                            &s.identity.root,
                            cfg.as_ref().ok_or("Missing Velocity draft")?,
                        )?))),
                    }
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.state().generation != scope.generation {
                    return;
                }
                if proxy {
                    app.global::<VelocityModel>().set_saving(false);
                } else {
                    app.global::<ConfigModel>().set_saving(false);
                }
                if !this.accepted(&app, &scope) {
                    if this.core.directory_epoch.load(Ordering::Acquire) != scope.epoch {
                        if proxy {
                            app.global::<VelocityModel>().set_ready(false);
                        } else {
                            app.global::<ConfigModel>().set_ready(false);
                        }
                        Self::error(&app, proxy, "Server directory changed; reopen tab");
                    }
                    return;
                }
                if proxy {
                    app.global::<VelocityModel>().set_saving(false);
                } else {
                    app.global::<ConfigModel>().set_saving(false);
                }
                match result {
                    Ok(doc) => {
                        this.state().document = Some(doc);
                        if this.state().revision == revision {
                            if proxy {
                                app.global::<VelocityModel>().set_dirty(false);
                            } else {
                                app.global::<ConfigModel>().set_dirty(false);
                            }
                        }
                    }
                    Err(e) => Self::error(&app, proxy, &e),
                }
            });
        });
    }
    fn reload(&self, app: &AppWindow, proxy: bool) {
        let id = if proxy {
            app.global::<VelocityModel>().get_server_id()
        } else {
            app.global::<ConfigModel>().get_server_id()
        };
        if self.guard(app, "reload", "") {
            self.open(app, &id, proxy, true);
        }
    }
    fn discard(&self, app: &AppWindow, confirm: bool) {
        let pending = if confirm {
            self.state().pending.take()
        } else {
            self.state().pending = None;
            None
        };
        app.global::<ConfigModel>().set_discard_open(false);
        app.global::<VelocityModel>().set_discard_open(false);
        if !confirm {
            return;
        }
        let Some((kind, target)) = pending else {
            return;
        };
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if !self.accepted(app, &scope) {
            if self.core.directory_epoch.load(Ordering::Acquire) != scope.epoch {
                app.global::<ConfigModel>().set_dirty(false);
                app.global::<VelocityModel>().set_dirty(false);
                app.global::<ConfigModel>().set_ready(false);
                app.global::<VelocityModel>().set_ready(false);
                app.global::<VelocityModel>().set_secret("".into());
                self.state().scope = None;
                self.state().document = None;
            }
            return;
        }
        app.global::<ConfigModel>().set_dirty(false);
        app.global::<VelocityModel>().set_dirty(false);
        if kind == "reload" {
            self.open(app, &scope.identity.id, scope.identity.proxy, true);
        } else {
            self.state().scope = None;
            self.state().document = None;
            match kind.as_str() {
                "back" => app.global::<ServerView>().invoke_back(),
                "tab" => app.global::<ServerView>().invoke_select_tab(target.into()),
                "server" => app
                    .global::<ServersModel>()
                    .invoke_open_server(target.into()),
                _ => {}
            }
        }
    }
    fn pick(&self, app: &AppWindow) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if scope.identity.proxy || !self.accepted(app, &scope) || Self::busy(app) {
            return;
        }
        app.global::<ConfigModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let path = (this.deps.picker)().await;
            let result: Result<Option<files::DecodedImage>, String> = if let Some(path) = path {
                async {
                    let settings = this.core.settings.lock().await;
                    if settings.servers_dir() != scope.settings.servers_dir()
                        || this.core.directory_epoch.load(Ordering::Acquire) != scope.epoch
                    {
                        return Err("Server directory changed; reopen Config".into());
                    }
                    let reservation =
                        runtime::reserve(&this.core.process, &settings, &scope.identity.id, false)
                            .await?;
                    drop(settings);
                    let s = scope.clone();
                    let core = this.core.clone();
                    tokio::task::spawn_blocking(move || {
                        use std::io::Read;
                        let _reservation = reservation;
                        s.identity.check(&s.settings)?;
                        if core.directory_epoch.load(Ordering::Acquire) != s.epoch {
                            return Err("Server directory changed; reopen Config".into());
                        }
                        let md = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                        if !md.is_file()
                            || md.file_type().is_symlink()
                            || md.len() > files::MAX_IMAGE_BYTES
                        {
                            return Err("Choose a bounded regular PNG file".into());
                        }
                        let mut bytes = vec![];
                        std::fs::File::open(path)
                            .map_err(|e| e.to_string())?
                            .take(files::MAX_IMAGE_BYTES + 1)
                            .read_to_end(&mut bytes)
                            .map_err(|e| e.to_string())?;
                        let image = config::icon(&bytes)?;
                        let before = config::read(
                            &s.identity.root,
                            "server-icon.png",
                            files::MAX_IMAGE_BYTES,
                        )?;
                        config::replace(&s.identity.root, "server-icon.png", &before, &bytes)?;
                        Ok(Some(image))
                    })
                    .await
                    .map_err(|e| e.to_string())?
                }
                .await
            } else {
                Ok(None)
            };
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.state().generation != scope.generation {
                    return;
                }
                app.global::<ConfigModel>().set_picking(false);
                if !this.accepted(&app, &scope) {
                    app.global::<ConfigModel>().set_ready(false);
                    Self::error(&app, false, "Server directory changed; reopen tab");
                    return;
                }
                let m = app.global::<ConfigModel>();
                m.set_picking(false);
                match result {
                    Ok(Some(i)) => {
                        m.set_icon(to_image(&i));
                        m.set_has_icon(true);
                        m.set_error("".into());
                    }
                    Ok(None) => {}
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    }
    fn backend(&self, app: &AppWindow, key: &str, kind: &str, value: &str) {
        let Some(s) = self.state().scope.clone() else {
            return;
        };
        if !s.identity.proxy || !self.accepted(app, &s) {
            return;
        }
        let m = app.global::<VelocityModel>();
        let mut rows: Vec<_> = m.get_servers().iter().collect();
        let Some(index) = rows.iter().position(|r| r.key == key) else {
            return;
        };
        if kind == "enable" && m.get_native_format() {
            m.set_error("Native Velocity has no enabled flag; toggle unavailable".into());
            return;
        }
        match kind {
            "address" => rows[index].address = value.into(),
            "enable" => rows[index].enabled = value == "true",
            "remove" => {
                rows.remove(index);
            }
            _ => return,
        };
        sync_rows(m.get_servers(), rows, |r| m.set_servers(r));
        m.set_dirty(true);
        self.state().revision += 1;
    }
    fn candidates(&self, app: &AppWindow) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if !scope.identity.proxy || !self.accepted(app, &scope) {
            return;
        }
        let m = app.global::<VelocityModel>();
        if m.get_candidates_loading() {
            return;
        }
        m.set_add_dialog(true);
        m.set_candidates_loading(true);
        let request = {
            let mut s = self.state();
            s.candidates_revision += 1;
            s.candidates_revision
        };
        let this = self.clone();
        tokio::spawn(async move {
            let settings = this.core.settings.lock().await.clone();
            let result = tokio::task::spawn_blocking(move || {
                let mut out = vec![];
                for meta in manager::list_servers(&settings) {
                    if meta.is_proxy() {
                        continue;
                    }
                    let identity = config::Identity::load(&settings, &meta.id)?;
                    let p = config::Properties::load(&identity.root)?;
                    let values = props::parse(&p.text)?;
                    let port = values
                        .get("server-port")
                        .map(|s| s.parse::<u16>())
                        .transpose()
                        .map_err(|_| "Invalid backend port")?
                        .unwrap_or(25565);
                    if port == 0 {
                        return Err("Invalid backend port".into());
                    }
                    out.push((meta.id, meta.name, format!("127.0.0.1:{port}")));
                }
                out.sort_by(|a, b| a.0.cmp(&b.0));
                Ok(out)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r: Result<Vec<(String, String, String)>, String>| r);
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.state().candidates_revision != request {
                    return;
                }
                app.global::<VelocityModel>().set_candidates_loading(false);
                if !this.accepted(&app, &scope) {
                    return;
                }
                let m = app.global::<VelocityModel>();
                m.set_candidates_loading(false);
                match result {
                    Ok(rows) => {
                        m.set_candidates(ModelRc::new(VecModel::from(
                            rows.iter()
                                .map(|(id, name, address)| VelocityCandidate {
                                    id: id.into(),
                                    name: name.into(),
                                    address: address.into(),
                                })
                                .collect::<Vec<_>>(),
                        )));
                        this.state().candidates = rows;
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    }
    fn add(&self, app: &AppWindow, id: &str) {
        let Some(scope) = self.state().scope.clone() else {
            return;
        };
        if !scope.identity.proxy || !self.accepted(app, &scope) {
            return;
        }
        let candidate = self.state().candidates.iter().find(|r| r.0 == id).cloned();
        let Some((key, _, address)) = candidate else {
            return;
        };
        let m = app.global::<VelocityModel>();
        if velocity::backend_key(&key).is_err() || m.get_servers().iter().any(|r| r.key == key) {
            m.set_error("Backend already registered or key is reserved".into());
            return;
        }
        let mut rows: Vec<_> = m.get_servers().iter().collect();
        rows.push(VelocityBackend {
            key: key.into(),
            address: address.into(),
            enabled: true,
        });
        rows.sort_by(|a, b| a.key.cmp(&b.key));
        sync_rows(m.get_servers(), rows, |r| m.set_servers(r));
        m.set_dirty(true);
        m.set_add_dialog(false);
        self.state().revision += 1;
    }
}
fn to_image(i: &files::DecodedImage) -> slint::Image {
    slint::Image::from_rgba8(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&i.rgba, i.width, i.height),
    )
}
fn bounded(s: &str, max: usize) -> &str {
    let mut n = s.len().min(max);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}
fn sync_rows<T: Clone + PartialEq + 'static>(
    model: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if let Some(v) = model.as_any().downcast_ref::<VecModel<T>>() {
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
fn publish_velocity(app: &AppWindow, c: &velocity::VelocityConfig, native: bool) {
    let m = app.global::<VelocityModel>();
    m.set_bind(c.bind.clone().into());
    m.set_motd(c.motd.clone().into());
    m.set_show_max_players(c.show_max_players.to_string().into());
    m.set_online_mode(c.online_mode);
    m.set_force_key_authentication(c.force_key_authentication);
    m.set_prevent_client_proxy_connections(c.prevent_client_proxy_connections);
    m.set_forwarding_mode(c.player_info_forwarding_mode.clone().into());
    m.set_secret(c.forwarding_secret.clone().into());
    m.set_has_secret(!c.forwarding_secret.is_empty());
    m.set_native_format(native);
    let mut rows: Vec<_> = c
        .servers
        .servers
        .iter()
        .map(|(key, s)| VelocityBackend {
            key: key.into(),
            address: s.address.clone().into(),
            enabled: s.enabled,
        })
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    sync_rows(m.get_servers(), rows, |r| m.set_servers(r));
}
fn read_velocity(app: &AppWindow) -> Result<velocity::VelocityConfig, String> {
    let m = app.global::<VelocityModel>();
    Ok(velocity::VelocityConfig {
        bind: m.get_bind().into(),
        motd: m.get_motd().into(),
        show_max_players: m
            .get_show_max_players()
            .parse()
            .map_err(|_| "Invalid displayed maximum players")?,
        online_mode: m.get_online_mode(),
        force_key_authentication: m.get_force_key_authentication(),
        prevent_client_proxy_connections: m.get_prevent_client_proxy_connections(),
        player_info_forwarding_mode: m.get_forwarding_mode().into(),
        forwarding_secret: m.get_secret().into(),
        servers: velocity::VelocityServers {
            servers: m
                .get_servers()
                .iter()
                .map(|r| {
                    (
                        r.key.to_string(),
                        velocity::VelocityServer {
                            address: r.address.into(),
                            enabled: r.enabled,
                        },
                    )
                })
                .collect(),
            try_servers: vec![],
        },
        forced_hosts: Default::default(),
    })
}
pub(crate) fn request_navigation(app: &AppWindow, kind: &str, target: &str) -> bool {
    app.global::<ConfigModel>()
        .invoke_request_navigation(kind.into(), target.into())
}
pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: Dependencies,
) -> DetailsController {
    let c = DetailsController {
        weak: app.as_weak(),
        core,
        data: Arc::default(),
        deps,
    };
    macro_rules! callback {($model:ty,$name:ident,|$this:ident,$app:ident $(,$arg:ident)*|$body:block)=>{{let $this=c.clone();app.global::<$model>().$name(move|$($arg),*|{let Some($app)=$this.weak.upgrade()else{return Default::default();};$body});}};}
    callback!(ConfigModel, on_open, |b, a, id| {
        b.open(&a, &id, false, false);
    });
    callback!(VelocityModel, on_open, |b, a, id| {
        b.open(&a, &id, true, false);
    });
    callback!(ConfigModel, on_close, |b, a| {
        if !DetailsController::busy(&a)
            && !a.global::<ConfigModel>().get_dirty()
            && !a.global::<VelocityModel>().get_dirty()
        {
            b.state().active = false;
            b.state().candidates_revision += 1;
            a.global::<VelocityModel>().set_add_dialog(false);
            a.global::<VelocityModel>().set_candidates_loading(false);
        }
    });
    callback!(VelocityModel, on_close, |b, a| {
        if !DetailsController::busy(&a)
            && !a.global::<ConfigModel>().get_dirty()
            && !a.global::<VelocityModel>().get_dirty()
        {
            b.state().active = false;
            b.state().candidates_revision += 1;
            a.global::<VelocityModel>().set_add_dialog(false);
            a.global::<VelocityModel>().set_candidates_loading(false);
        }
    });
    callback!(ConfigModel, on_raw_edited, |b, a, text| {
        b.raw_edit(&a, &text);
    });
    callback!(ConfigModel, on_quick_edited, |b, a, key, value| {
        b.quick_edit(&a, &key, &value);
    });
    callback!(ConfigModel, on_format, |b, a, code, start, end| {
        if code.len() == 1 && "0123456789abcdefklmnor".contains(code.as_str()) {
            let text = config::insert_format(
                a.global::<ConfigModel>().get_motd().as_str(),
                start,
                end,
                &code,
            );
            b.quick_edit(&a, "motd", &text);
        }
    });
    callback!(ConfigModel, on_save, |b, a| {
        b.save(&a, false);
    });
    callback!(VelocityModel, on_save, |b, a| {
        b.save(&a, true);
    });
    callback!(ConfigModel, on_reload, |b, a| {
        b.reload(&a, false);
    });
    callback!(VelocityModel, on_reload, |b, a| {
        b.reload(&a, true);
    });
    callback!(ConfigModel, on_pick_icon, |b, a| {
        b.pick(&a);
    });
    callback!(ConfigModel, on_request_navigation, |b, a, kind, target| {
        b.guard(&a, &kind, &target)
    });
    callback!(
        VelocityModel,
        on_request_navigation,
        |b, a, kind, target| { b.guard(&a, &kind, &target) }
    );
    callback!(ConfigModel, on_confirm_discard, |b, a| {
        b.discard(&a, true);
    });
    callback!(VelocityModel, on_confirm_discard, |b, a| {
        b.discard(&a, true);
    });
    callback!(ConfigModel, on_cancel_discard, |b, a| {
        b.discard(&a, false);
    });
    callback!(VelocityModel, on_cancel_discard, |b, a| {
        b.discard(&a, false);
    });
    callback!(VelocityModel, on_edit, |b, a, key, value| {
        b.velocity_edit(&a, &key, &value);
    });
    callback!(VelocityModel, on_generate_secret, |b, a| {
        b.velocity_edit(&a, "secret", &velocity::generate_secret());
    });
    callback!(VelocityModel, on_address, |b, a, key, value| {
        b.backend(&a, &key, "address", &value);
    });
    callback!(VelocityModel, on_enable, |b, a, key, value| {
        b.backend(&a, &key, "enable", if value { "true" } else { "false" });
    });
    callback!(VelocityModel, on_remove, |b, a, key| {
        b.backend(&a, &key, "remove", "");
    });
    callback!(VelocityModel, on_open_add, |b, a| {
        b.candidates(&a);
    });
    callback!(VelocityModel, on_close_add, |b, a| {
        b.state().candidates_revision += 1;
        a.global::<VelocityModel>().set_candidates_loading(false);
        a.global::<VelocityModel>().set_add_dialog(false);
    });
    callback!(VelocityModel, on_add, |b, a, id| {
        b.add(&a, &id);
    });
    c
}

#[cfg(test)]
pub(crate) mod tests;
