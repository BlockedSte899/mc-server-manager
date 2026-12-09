//! Files production controller. UI requests snapshot server/root/path/generation;
//! blocking mutations own their runtime reservation even if the caller is cancelled.
use crate::{
    app_core::CoreState,
    services::{
        catalog::Job,
        server::{files, manager, runtime},
        settings::Settings,
    },
    AppWindow, Breadcrumb, EditorModel, FileItem, FilesModel, ImageViewerModel, Nav, ServerView,
    ServersModel,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
mod thumbnails;

#[derive(Clone)]
pub(crate) struct FilesDependencies {
    pub pick_files: Arc<dyn Fn() -> Job<Option<Vec<String>>> + Send + Sync>,
    pub open_path: Arc<dyn Fn(PathBuf) -> Result<(), String> + Send + Sync>,
    /// Optional deterministic admission barrier; production is a no-op.
    pub before_work: Arc<dyn Fn() + Send + Sync>,
    /// Passive preview test seam; production is a no-op on the thumbnail worker.
    pub before_thumbnail: Arc<dyn Fn() + Send + Sync>,
}
impl Default for FilesDependencies {
    fn default() -> Self {
        Self {
            pick_files: Arc::new(|| {
                Box::pin(async {
                    rfd::AsyncFileDialog::new().pick_files().await.map(|v| {
                        v.into_iter()
                            .map(|f| f.path().to_string_lossy().into_owned())
                            .collect()
                    })
                })
            }),
            open_path: Arc::new(crate::services::platform::open_path),
            before_work: Arc::new(|| {}),
            before_thumbnail: Arc::new(|| {}),
        }
    }
}
#[derive(Clone)]
struct Snapshot {
    directory_epoch: u64,
    generation: u64,
    request: u64,
    id: String,
    path: String,
    root: PathBuf,
    settings: Settings,
}
#[derive(Default)]
struct Session {
    generation: u64,
    request: u64,
    document: u64,
    revision: u64,
    snapshot: Option<Snapshot>,
    entries: Vec<files::FileEntry>,
    clipboard: Vec<String>,
    cut: bool,
    targets: Vec<String>,
    pending_drops: Vec<String>,
    drop_scope: Option<Snapshot>,
    drop_scheduled: bool,
    row_indices: std::collections::HashMap<String, usize>,
    thumb_paths: std::collections::HashSet<String>,
    thumb_first: usize,
    thumb_last: usize,
}
#[derive(Clone)]
pub(crate) struct FilesController {
    weak: Weak<AppWindow>,
    core: Arc<CoreState>,
    deps: FilesDependencies,
    data: Arc<Mutex<Session>>,
    thumbnails: Option<thumbnails::Thumbnails>,
    _analysis: Option<crate::editor_analysis::AnalysisHandle>,
}
impl FilesController {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn close(&self, app: &AppWindow) {
        if let Some(worker) = &self.thumbnails {
            worker.cancel();
        }
        {
            let mut s = self.session();
            s.generation += 1;
            s.request += 1;
            s.document += 1;
            s.snapshot = None;
            s.entries.clear();
            s.clipboard.clear();
            s.targets.clear();
            s.pending_drops.clear();
            s.drop_scope = None;
            s.row_indices.clear();
            s.thumb_paths.clear();
            s.thumb_first = 0;
            s.thumb_last = 0;
        }
        let m = app.global::<FilesModel>();
        m.set_server_id("".into());
        m.set_path("".into());
        m.set_ready(false);
        m.set_loading(false);
        m.set_busy(false);
        m.set_picking(false);
        m.set_dialog("".into());
        m.set_entries(ModelRc::default());
        m.set_breadcrumbs(ModelRc::default());
        m.set_selected_count(0);
        m.set_can_unzip(false);
        m.set_clipboard_count(0);
        m.set_clipboard_mode("".into());
        m.set_dragging(false);
        m.set_error("".into());
        reset_editor(app);
        app.global::<ImageViewerModel>().set_open(false);
    }
    fn open(&self, app: &AppWindow, id: &str) {
        if app.global::<FilesModel>().get_server_id() == id
            && self.snapshot().is_none_or(|s| {
                s.directory_epoch
                    == self
                        .core
                        .directory_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
            })
        {
            // A tray transition can evict previews while this retained Files
            // session is on another tab. Same-ID reopen must refill its range.
            self.resume_thumbnails(app);
            return;
        }
        self.close(app);
        let generation = self.session().generation;
        let m = app.global::<FilesModel>();
        m.set_server_id(id.into());
        m.set_loading(true);
        let this = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let (settings, directory_epoch) = {
                let settings = this.core.settings.lock().await;
                (
                    settings.clone(),
                    this.core
                        .directory_epoch
                        .load(std::sync::atomic::Ordering::Acquire),
                )
            };
            let result = tokio::task::spawn_blocking({
                let settings = settings.clone();
                let id = id.clone();
                move || {
                    runtime::valid_id(&id)?;
                    if std::fs::symlink_metadata(settings.server_folder(&id))
                        .map_err(|e| e.to_string())?
                        .file_type()
                        .is_symlink()
                    {
                        return Err("Symlink server directories are not supported in Files".into());
                    }
                    let servers = settings
                        .servers_dir()
                        .canonicalize()
                        .map_err(|e| e.to_string())?;
                    let root = settings
                        .server_folder(&id)
                        .canonicalize()
                        .map_err(|e| e.to_string())?;
                    if root.parent() != Some(servers.as_path()) {
                        return Err("Invalid server directory".into());
                    }
                    if manager::find_server(&settings, &id)?.id != id {
                        return Err("Server metadata ID does not match requested server".into());
                    }
                    let entries = files::list(&root, "")?;
                    Ok((root, entries))
                }
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r: Result<_, String>| r);
            let unchanged = this.core.settings.lock().await.servers_dir() == settings.servers_dir()
                && this
                    .core
                    .directory_epoch
                    .load(std::sync::atomic::Ordering::Acquire)
                    == directory_epoch;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if this.session().generation != generation {
                    return;
                }
                let m = app.global::<FilesModel>();
                m.set_loading(false);
                if !unchanged
                    || this
                        .core
                        .directory_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
                        != directory_epoch
                {
                    this.invalidate_directory(&app);
                    return;
                }
                match result {
                    Ok((root, entries)) => {
                        {
                            let mut s = this.session();
                            s.snapshot = Some(Snapshot {
                                directory_epoch,
                                generation,
                                request: s.request,
                                id,
                                path: String::new(),
                                root,
                                settings,
                            });
                            s.entries = entries;
                        }
                        m.set_ready(true);
                        this.render(&app, false);
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    }
    fn invalidate_directory(&self, app: &AppWindow) {
        self.close(app);
        app.global::<FilesModel>()
            .set_error("Server directory changed; reopen Files".into());
    }
    fn current(&self, snapshot: &Snapshot) -> bool {
        let s = self.session();
        s.generation == snapshot.generation
            && s.request == snapshot.request
            && s.snapshot
                .as_ref()
                .is_some_and(|p| p.root == snapshot.root && p.id == snapshot.id)
    }
    fn accept(&self, app: &AppWindow, snapshot: &Snapshot) -> bool {
        if !self.current(snapshot) {
            return false;
        }
        if snapshot.directory_epoch
            != self
                .core
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire)
        {
            self.invalidate_directory(app);
            return false;
        }
        let directory = self.core.settings.try_lock().ok().map(|s| s.servers_dir());
        if directory
            .as_ref()
            .is_some_and(|p| *p != snapshot.settings.servers_dir())
        {
            self.invalidate_directory(app);
            return false;
        }
        true
    }
    fn available(&self, app: &AppWindow) -> bool {
        if self
            .core
            .quitting
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return false;
        }
        if let Some(snapshot) = self.snapshot() {
            if !self.accept(app, &snapshot) {
                return false;
            }
        }
        let m = app.global::<FilesModel>();
        m.get_ready()
            && !m.get_loading()
            && !m.get_busy()
            && !m.get_picking()
            && m.get_dialog().is_empty()
            && !app.global::<EditorModel>().get_open()
            && !app.global::<ImageViewerModel>().get_open()
    }
    fn snapshot(&self) -> Option<Snapshot> {
        self.session().snapshot.clone()
    }
    fn render(&self, app: &AppWindow, preserve: bool) {
        let m = app.global::<FilesModel>();
        let selected: Vec<_> = if preserve {
            m.get_entries()
                .iter()
                .filter(|e| e.selected)
                .map(|e| e.name.to_string())
                .collect()
        } else {
            vec![]
        };
        let (mut entries, path) = {
            let s = self.session();
            (
                s.entries.clone(),
                s.snapshot
                    .as_ref()
                    .map(|p| p.path.clone())
                    .unwrap_or_default(),
            )
        };
        files::sort_entries(&mut entries, m.get_sort_key().as_str(), m.get_sort_desc());
        let rows: Vec<_> = entries
            .into_iter()
            .map(|e| {
                let (modified_text, modified_text_ru) =
                    crate::file_presentation::modified_labels(&e.modified);
                FileItem {
                    selected: selected.contains(&e.name),
                    relative_path: files::join(&path, &e.name).into(),
                    size_text: if e.is_dir {
                        "—".into()
                    } else {
                        files::size_text(e.size).into()
                    },
                    name: e.name.into(),
                    is_dir: e.is_dir,
                    modified: e.modified.into(),
                    modified_text: modified_text.into(),
                    modified_text_ru: modified_text_ru.into(),
                    thumbnail: slint::Image::default(),
                    has_thumbnail: false,
                }
            })
            .collect();
        m.set_selected_count(
            rows.iter()
                .filter(|e| e.selected)
                .count()
                .min(i32::MAX as usize) as i32,
        );
        self.session().row_indices = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.relative_path.to_string(), i))
            .collect();
        m.set_entries(ModelRc::new(VecModel::from(rows)));
        update_unzip(app);
        let mut partial = String::new();
        let mut crumbs = vec![];
        for name in path.split('/').filter(|s| !s.is_empty()) {
            partial = files::join(&partial, name);
            crumbs.push(Breadcrumb {
                name: name.into(),
                path: partial.clone().into(),
            });
        }
        m.set_path(path.into());
        m.set_breadcrumbs(ModelRc::new(VecModel::from(crumbs)));
        let (first, last) = {
            let s = self.session();
            (s.thumb_first, s.thumb_last.max(s.thumb_first + 32))
        };
        self.thumbnail_range(app, first as i32, last as i32);
    }
    fn select(&self, app: &AppWindow, name: &str, additive: bool) {
        if !self.available(app) {
            return;
        }
        let m = app.global::<FilesModel>();
        let rows = m.get_entries();
        if !rows.iter().any(|r| r.name == name) {
            return;
        }
        let was = rows.iter().any(|r| r.name == name && r.selected);
        for (i, mut e) in rows.iter().enumerate() {
            let selected = if e.name == name {
                !was
            } else {
                (additive || was) && e.selected
            };
            if e.selected != selected {
                e.selected = selected;
                rows.set_row_data(i, e);
            }
        }
        m.set_selected_count(
            rows.iter()
                .filter(|r| r.selected)
                .count()
                .min(i32::MAX as usize) as i32,
        );
        update_unzip(app);
    }
    fn selected(app: &AppWindow) -> Vec<String> {
        app.global::<FilesModel>()
            .get_entries()
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.relative_path.to_string())
            .collect()
    }
    fn refresh(&self, app: &AppWindow, path: Option<String>) {
        let m = app.global::<FilesModel>();
        if !m.get_ready() || m.get_loading() || m.get_busy() || m.get_picking() {
            return;
        }
        let Some(mut snapshot) = self.snapshot() else {
            return;
        };
        if let Some(path) = path {
            if !request_navigation(app, "path", &path) {
                return;
            }
            snapshot.path = path;
        }
        if let Some(worker) = &self.thumbnails {
            worker.cancel();
        }
        {
            let mut s = self.session();
            s.request += 1;
            snapshot.request = s.request;
            s.snapshot = Some(snapshot.clone());
        }
        m.set_loading(true);
        m.set_error("".into());
        m.set_entries(ModelRc::default());
        m.set_selected_count(0);
        m.set_path(snapshot.path.clone().into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&snapshot, {
                    let path = snapshot.path.clone();
                    move |root| files::list(root, &path)
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accept(&app, &snapshot) {
                    return;
                }
                let m = app.global::<FilesModel>();
                m.set_loading(false);
                match result {
                    Ok(entries) => {
                        this.session().entries = entries;
                        this.render(&app, false);
                    }
                    Err(e) => {
                        m.set_error(e.into());
                    }
                }
            });
        });
    }
    async fn read<T: Send + 'static>(
        &self,
        s: &Snapshot,
        f: impl FnOnce(&std::path::Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        if self.core.settings.lock().await.servers_dir() != s.settings.servers_dir()
            || self
                .core
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire)
                != s.directory_epoch
        {
            return Err("Server directory changed; reopen Files".into());
        }
        let root = s.root.clone();
        let settings = s.settings.clone();
        let id = s.id.clone();
        let barrier = self.deps.before_work.clone();
        tokio::task::spawn_blocking(move || {
            barrier();
            if settings
                .server_folder(&id)
                .canonicalize()
                .map_err(|e| e.to_string())?
                != root
            {
                return Err("Server directory changed; reopen Files".into());
            }
            f(&root)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    async fn mutate<T: Send + 'static>(
        &self,
        s: &Snapshot,
        f: impl FnOnce(&std::path::Path) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        // settings lock until reservation admission, matching Settings Save order.
        let settings = self.core.settings.lock().await;
        if settings.servers_dir() != s.settings.servers_dir()
            || self
                .core
                .directory_epoch
                .load(std::sync::atomic::Ordering::Acquire)
                != s.directory_epoch
        {
            return Err("Server directory changed; reopen Files".into());
        }
        let reservation = runtime::reserve(&self.core.process, &settings, &s.id, false).await?;
        drop(settings);
        let root = s.root.clone();
        let settings = s.settings.clone();
        let id = s.id.clone();
        let barrier = self.deps.before_work.clone();
        tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            barrier();
            if settings
                .server_folder(&id)
                .canonicalize()
                .map_err(|e| e.to_string())?
                != root
            {
                return Err("Server directory changed; reopen Files".into());
            }
            if manager::find_server(&settings, &id)?.id != id {
                return Err("Server metadata ID does not match requested server".into());
            }
            f(&root)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    fn dialog(&self, app: &AppWindow, kind: &str) {
        if !self.available(app) {
            return;
        }
        let targets = Self::selected(app);
        if matches!(kind, "rename" | "delete") && targets.is_empty() {
            return;
        }
        let name = if kind == "rename" {
            targets
                .first()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or_default()
                .to_string()
        } else if kind == "zip" {
            "archive".into()
        } else {
            String::new()
        };
        // Targets fixed when opening, NOT recomputed after confirmation.
        self.session().targets = if kind == "zip" && targets.is_empty() {
            app.global::<FilesModel>()
                .get_entries()
                .iter()
                .map(|e| e.relative_path.to_string())
                .collect()
        } else {
            targets
        };
        let m = app.global::<FilesModel>();
        m.set_dialog(kind.into());
        m.set_dialog_name(name.into());
        m.set_dialog_error("".into());
    }
    fn confirm(&self, app: &AppWindow) {
        let m = app.global::<FilesModel>();
        if m.get_busy() || m.get_dialog().is_empty() {
            return;
        }
        let kind = m.get_dialog().to_string();
        let name = m.get_dialog_name().to_string();
        if kind != "delete" {
            if let Err(e) = files::validate_name(&name) {
                m.set_dialog_error(e.into());
                return;
            }
        }
        let targets = self.session().targets.clone();
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let path = snapshot.path.clone();
        self.run_mutation(app, snapshot, false, move |root| match kind.as_str() {
            "new-file" | "new-folder" => {
                files::create_entry(root, &files::join(&path, &name), kind == "new-folder")
            }
            "rename" => files::rename(root, targets.first().ok_or("No file selected")?, &name),
            "delete" => files::delete_many(root, &targets).map(|_| ()),
            "zip" => files::make_archive(root, &targets, &path, name).map(|_| ()),
            _ => Err("Unknown operation".into()),
        });
    }
    fn run_mutation(
        &self,
        app: &AppWindow,
        snapshot: Snapshot,
        consume_cut: bool,
        f: impl FnOnce(&std::path::Path) -> Result<(), String> + Send + 'static,
    ) {
        let m = app.global::<FilesModel>();
        m.set_busy(true);
        m.set_error("".into());
        m.set_dialog_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let result = this.mutate(&snapshot, f).await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accept(&app, &snapshot) {
                    return;
                }
                let m = app.global::<FilesModel>();
                m.set_busy(false);
                match result {
                    Ok(()) => {
                        m.set_dialog("".into());
                        if consume_cut {
                            this.clear_clipboard(&app);
                        }
                        this.refresh(&app, None);
                    }
                    Err(e) => {
                        if m.get_dialog().is_empty() {
                            m.set_error(e.into());
                        } else {
                            m.set_dialog_error(e.into());
                        }
                    }
                }
            });
        });
    }
    fn clipboard(&self, app: &AppWindow, cut: bool) {
        if !self.available(app) {
            return;
        }
        let paths = Self::selected(app);
        if paths.is_empty() {
            return;
        }
        {
            let mut s = self.session();
            s.clipboard = paths.clone();
            s.cut = cut;
        }
        let m = app.global::<FilesModel>();
        m.set_clipboard_count(paths.len().min(i32::MAX as usize) as i32);
        m.set_clipboard_mode(if cut { "cut" } else { "copy" }.into());
    }
    fn clear_clipboard(&self, app: &AppWindow) {
        self.session().clipboard.clear();
        let m = app.global::<FilesModel>();
        m.set_clipboard_count(0);
        m.set_clipboard_mode("".into());
    }
    fn paste(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let (paths, cut) = {
            let s = self.session();
            (s.clipboard.clone(), s.cut)
        };
        if paths.is_empty() {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let path = snapshot.path.clone();
        self.run_mutation(app, snapshot, cut, move |root| {
            files::copy_move(root, &paths, &path, cut)
        });
    }
    fn open_entry(&self, app: &AppWindow, name: &str) {
        if !self.available(app) {
            return;
        }
        let Some(entry) = app
            .global::<FilesModel>()
            .get_entries()
            .iter()
            .find(|e| e.name == name)
        else {
            return;
        };
        if entry.is_dir {
            self.refresh(app, Some(entry.relative_path.to_string()));
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let path = entry.relative_path.to_string();
        let document = {
            let mut s = self.session();
            s.document += 1;
            s.revision = 0;
            s.document
        };
        let image = files::is_image(name);
        if image {
            let m = app.global::<ImageViewerModel>();
            m.set_open(true);
            m.set_loading(true);
            m.set_name(entry.name);
            m.set_error("".into());
            m.set_size("".into());
            m.set_image(slint::Image::default());
        } else {
            reset_editor(app);
            let m = app.global::<EditorModel>();
            m.set_open(true);
            m.set_loading(true);
            m.set_name(entry.name);
            m.set_path(path.clone().into());
        }
        enum Document {
            Text(String),
            Image(files::DecodedImage),
        }
        let this = self.clone();
        tokio::spawn(async move {
            let result = this
                .read(&snapshot, move |root| {
                    if image {
                        files::read_image(root, &path).map(Document::Image)
                    } else {
                        files::read_text(root, &path).map(Document::Text)
                    }
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accept(&app, &snapshot) || this.session().document != document {
                    return;
                }
                if image {
                    let m = app.global::<ImageViewerModel>();
                    m.set_loading(false);
                    match result {
                        Ok(Document::Image(i)) => {
                            m.set_size(format!("{} × {}", i.width, i.height).into());
                            m.set_image(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
                                slint::Rgba8Pixel,
                            >::clone_from_slice(
                                &i.rgba, i.width, i.height
                            )));
                        }
                        Err(e) => m.set_error(e.into()),
                        _ => {}
                    }
                } else {
                    let m = app.global::<EditorModel>();
                    m.set_loading(false);
                    match result {
                        Ok(Document::Text(text)) => {
                            m.set_ready(true);
                            m.set_line_count(line_count(&text));
                            m.set_content(text.clone().into());
                            m.set_saved_content(text.into());
                        }
                        Err(e) => {
                            m.set_error(e.into());
                        }
                        _ => {}
                    }
                }
            });
        });
    }
    fn save(&self, app: &AppWindow) {
        let m = app.global::<EditorModel>();
        if !m.get_open()
            || !m.get_ready()
            || m.get_loading()
            || m.get_saving()
            || m.get_discard_open()
        {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let (document, revision) = {
            let s = self.session();
            (s.document, s.revision)
        };
        let path = m.get_path().to_string();
        let content = m.get_content().to_string();
        let original = m.get_saved_content().to_string();
        m.set_saving(true);
        m.set_error("".into());
        let this = self.clone();
        tokio::spawn(async move {
            let saved = content.clone();
            let result = this
                .mutate(&snapshot, move |root| {
                    files::save_document(root, &path, &original, &content)
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accept(&app, &snapshot) || this.session().document != document {
                    return;
                }
                let m = app.global::<EditorModel>();
                m.set_saving(false);
                match result {
                    Ok(()) => {
                        m.set_saved_content(saved.clone().into());
                        m.set_dirty(m.get_content() != saved);
                        if this.session().revision == revision {
                            m.set_dirty(false);
                        }
                    }
                    Err(e) => m.set_error(e.into()),
                }
            });
        });
    }
    fn upload(&self, app: &AppWindow) {
        if !self.available(app) {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        app.global::<FilesModel>().set_picking(true);
        let this = self.clone();
        tokio::spawn(async move {
            let paths = (this.deps.pick_files)().await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accept(&app, &snapshot) {
                    return;
                }
                app.global::<FilesModel>().set_picking(false);
                // Picker completion after Back/tab switch/editor opening never imports.
                if this.drop_allowed(&app) {
                    if let Some(paths) = paths {
                        this.import(&app, snapshot, paths);
                    }
                }
            });
        });
    }
    fn import(&self, app: &AppWindow, snapshot: Snapshot, paths: Vec<String>) {
        if paths.is_empty() || !self.accept(app, &snapshot) || !self.drop_allowed(app) {
            return;
        }
        let path = snapshot.path.clone();
        self.run_mutation(app, snapshot, false, move |root| {
            files::upload_many(root, &path, &paths).map(|_| ())
        });
    }
    pub(crate) fn drop_allowed(&self, app: &AppWindow) -> bool {
        app.global::<Nav>().get_current_screen() == "server"
            && app.global::<ServerView>().get_active_tab() == "files"
            && self.available(app)
    }
    /// Exact native handler is also injected by headless tests. Several native
    /// DroppedFile events are batched in one next-event-loop-turn transaction.
    pub(crate) fn dropped_file(&self, path: PathBuf) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        app.global::<FilesModel>().set_dragging(false);
        if !self.drop_allowed(&app) {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        {
            let mut s = self.session();
            if s.drop_scope.as_ref().is_some_and(|p| {
                p.generation != snapshot.generation || p.request != snapshot.request
            }) {
                s.pending_drops.clear();
            }
            s.drop_scope = Some(snapshot);
            s.pending_drops.push(path.to_string_lossy().into_owned());
            if s.drop_scheduled {
                return;
            }
            s.drop_scheduled = true;
        }
        let this = self.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let (snapshot, paths) = {
                let mut s = this.session();
                s.drop_scheduled = false;
                (s.drop_scope.take(), std::mem::take(&mut s.pending_drops))
            };
            if let (Some(app), Some(snapshot)) = (this.weak.upgrade(), snapshot) {
                this.import(&app, snapshot, paths);
            }
        });
    }
}
fn line_count(text: &str) -> i32 {
    (text.bytes().filter(|b| *b == b'\n').count() + 1).min(i32::MAX as usize) as i32
}
fn reset_editor(app: &AppWindow) {
    let m = app.global::<EditorModel>();
    m.set_open(false);
    m.set_ready(false);
    m.set_loading(false);
    m.set_saving(false);
    m.set_dirty(false);
    m.set_discard_open(false);
    m.set_error("".into());
    m.set_content("".into());
    m.set_saved_content("".into());
    m.set_name("".into());
    m.set_path("".into());
    m.set_pending_kind("".into());
    m.set_pending_target("".into());
    m.set_line_count(0);
    m.set_changed_count(0);
    m.set_added_count(0);
    m.set_deleted_count(0);
    m.set_analysis_pending(false);
    m.set_diff_approximate(false);
    m.invoke_analyze();
}
fn update_unzip(app: &AppWindow) {
    let selected: Vec<_> = app
        .global::<FilesModel>()
        .get_entries()
        .iter()
        .filter(|e| e.selected)
        .collect();
    app.global::<FilesModel>().set_can_unzip(
        selected.len() == 1
            && !selected[0].is_dir
            && selected[0].name.to_ascii_lowercase().ends_with(".zip"),
    );
}
/// Used by the existing navigation handlers, not replacement callbacks.
pub(crate) fn request_navigation(app: &AppWindow, kind: &str, target: &str) -> bool {
    let m = app.global::<EditorModel>();
    if m.get_open() && m.get_dirty() {
        m.set_pending_kind(kind.into());
        m.set_pending_target(target.into());
        m.set_discard_open(true);
        return false;
    }
    m.set_open(false);
    app.global::<ImageViewerModel>().set_open(false);
    true
}
pub(crate) fn connect(
    app: &AppWindow,
    core: Arc<CoreState>,
    deps: FilesDependencies,
) -> FilesController {
    let data = Arc::default();
    let c = FilesController {
        weak: app.as_weak(),
        thumbnails: thumbnails::Thumbnails::new(
            app,
            Arc::clone(&data),
            core.clone(),
            deps.before_thumbnail.clone(),
        ),
        _analysis: crate::editor_analysis::connect(app),
        core,
        deps,
        data,
    };
    macro_rules! bind {
        ($model:ty,$method:ident,$body:expr) => {{
            let c = c.clone();
            app.global::<$model>().$method(move || {
                if let Some(app) = c.weak.upgrade() {
                    ($body)(&c, &app);
                }
            });
        }};
    }
    {
        let c = c.clone();
        app.global::<FilesModel>()
            .on_thumbnail_range(move |first, last| {
                if let Some(app) = c.weak.upgrade() {
                    c.thumbnail_range(&app, first, last);
                }
            });
    }
    {
        let c = c.clone();
        app.global::<FilesModel>().on_open(move |id| {
            if let Some(app) = c.weak.upgrade() {
                c.open(&app, id.as_str());
            }
        });
    }
    bind!(
        FilesModel,
        on_close,
        |c: &FilesController, a: &AppWindow| c.close(a)
    );
    bind!(
        FilesModel,
        on_refresh,
        |c: &FilesController, a: &AppWindow| {
            if c.available(a) {
                c.refresh(a, None);
            } else {
                let m = a.global::<FilesModel>();
                if !m.get_ready()
                    && !m.get_loading()
                    && !m.get_busy()
                    && !m.get_server_id().is_empty()
                {
                    let id = m.get_server_id();
                    c.close(a);
                    c.open(a, id.as_str());
                }
            }
        }
    );
    {
        let c = c.clone();
        app.global::<FilesModel>().on_navigate(move |p| {
            if let Some(a) = c.weak.upgrade() {
                if c.available(&a) || a.global::<EditorModel>().get_open() {
                    c.refresh(&a, Some(p.to_string()));
                }
            }
        });
    }
    bind!(FilesModel, on_up, |c: &FilesController, a: &AppWindow| {
        if c.available(a) {
            let path = a.global::<FilesModel>().get_path();
            let parent = path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
            c.refresh(a, Some(parent.into()));
        }
    });
    {
        let c = c.clone();
        app.global::<FilesModel>().on_select(move |n, add| {
            if let Some(a) = c.weak.upgrade() {
                c.select(&a, n.as_str(), add);
            }
        });
    }
    bind!(
        FilesModel,
        on_select_all,
        |c: &FilesController, a: &AppWindow| {
            if c.available(a) {
                let m = a.global::<FilesModel>();
                let all = m.get_entries().iter().all(|r| r.selected);
                let rows = m.get_entries();
                for (i, mut r) in rows.iter().enumerate() {
                    if r.selected == all {
                        r.selected = !all;
                        rows.set_row_data(i, r);
                    }
                }
                m.set_selected_count(if all {
                    0
                } else {
                    rows.row_count().min(i32::MAX as usize) as i32
                });
                update_unzip(a);
            }
        }
    );
    {
        let c = c.clone();
        app.global::<FilesModel>().on_sort(move |key| {
            if let Some(a) = c.weak.upgrade() {
                if c.available(&a) && matches!(key.as_str(), "name" | "size" | "modified") {
                    a.global::<FilesModel>().set_sort_key(key);
                    c.render(&a, true);
                }
            }
        });
    }
    bind!(
        FilesModel,
        on_toggle_sort,
        |c: &FilesController, a: &AppWindow| {
            if c.available(a) {
                let m = a.global::<FilesModel>();
                m.set_sort_desc(!m.get_sort_desc());
                c.render(a, true);
            }
        }
    );
    {
        let c = c.clone();
        app.global::<FilesModel>().on_set_view(move |view| {
            if let Some(a) = c.weak.upgrade() {
                if c.available(&a) && matches!(view.as_str(), "list" | "grid") {
                    a.global::<FilesModel>().set_view(view);
                }
            }
        });
    }
    {
        let c = c.clone();
        app.global::<FilesModel>().on_open_entry(move |name| {
            if let Some(a) = c.weak.upgrade() {
                c.open_entry(&a, name.as_str());
            }
        });
    }
    bind!(
        FilesModel,
        on_new_file,
        |c: &FilesController, a: &AppWindow| c.dialog(a, "new-file")
    );
    bind!(
        FilesModel,
        on_new_folder,
        |c: &FilesController, a: &AppWindow| c.dialog(a, "new-folder")
    );
    bind!(
        FilesModel,
        on_rename,
        |c: &FilesController, a: &AppWindow| c.dialog(a, "rename")
    );
    bind!(
        FilesModel,
        on_delete,
        |c: &FilesController, a: &AppWindow| c.dialog(a, "delete")
    );
    bind!(FilesModel, on_zip, |c: &FilesController, a: &AppWindow| c
        .dialog(a, "zip"));
    bind!(
        FilesModel,
        on_confirm,
        |c: &FilesController, a: &AppWindow| c.confirm(a)
    );
    bind!(
        FilesModel,
        on_cancel,
        |c: &FilesController, a: &AppWindow| {
            if !a.global::<FilesModel>().get_busy() {
                a.global::<FilesModel>().set_dialog("".into());
                c.session().targets.clear();
            }
        }
    );
    bind!(FilesModel, on_copy, |c: &FilesController, a: &AppWindow| c
        .clipboard(a, false));
    bind!(FilesModel, on_cut, |c: &FilesController, a: &AppWindow| c
        .clipboard(a, true));
    bind!(
        FilesModel,
        on_paste,
        |c: &FilesController, a: &AppWindow| c.paste(a)
    );
    bind!(
        FilesModel,
        on_clear_clipboard,
        |c: &FilesController, a: &AppWindow| {
            if c.available(a) {
                c.clear_clipboard(a);
            }
        }
    );
    bind!(
        FilesModel,
        on_upload,
        |c: &FilesController, a: &AppWindow| c.upload(a)
    );
    bind!(
        FilesModel,
        on_unzip,
        |c: &FilesController, a: &AppWindow| {
            if !c.available(a) {
                return;
            }
            let Some(snapshot) = c.snapshot() else {
                return;
            };
            let targets = FilesController::selected(a);
            if targets.len() != 1 || !targets[0].to_ascii_lowercase().ends_with(".zip") {
                return;
            }
            let src = targets[0].clone();
            let dest = snapshot.path.clone();
            c.run_mutation(a, snapshot, false, move |root| {
                files::extract_archive(root, &src, &dest)
            });
        }
    );
    bind!(
        FilesModel,
        on_open_folder,
        |c: &FilesController, a: &AppWindow| {
            if !c.available(a) {
                return;
            }
            let Some(snapshot) = c.snapshot() else {
                return;
            };
            let opener = c.deps.open_path.clone();
            let path = snapshot.path.clone();
            let this = c.clone();
            tokio::spawn(async move {
                let result = this
                    .read(&snapshot, move |root| opener(files::resolve(root, &path)?))
                    .await;
                let weak = this.weak.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if this.accept(&app, &snapshot) {
                        if let Err(e) = result {
                            app.global::<FilesModel>().set_error(e.into());
                        }
                    }
                });
            });
        }
    );
    {
        let c = c.clone();
        app.global::<EditorModel>().on_edited(move |text| {
            if let Some(a) = c.weak.upgrade() {
                let m = a.global::<EditorModel>();
                if m.get_open() && m.get_ready() && !m.get_loading() && !m.get_discard_open() {
                    c.session().revision += 1;
                    if m.get_content() != text {
                        m.set_content(text.clone());
                    }
                    m.set_dirty(text != m.get_saved_content());
                    m.set_line_count(line_count(text.as_str()));
                    m.invoke_analyze();
                }
            }
        });
    }
    bind!(
        EditorModel,
        on_save,
        |c: &FilesController, a: &AppWindow| c.save(a)
    );
    bind!(
        EditorModel,
        on_request_close,
        |c: &FilesController, a: &AppWindow| {
            if request_navigation(a, "close", "") {
                c.session().document += 1;
                reset_editor(a);
            }
        }
    );
    bind!(
        EditorModel,
        on_cancel_discard,
        |_: &FilesController, a: &AppWindow| {
            a.global::<EditorModel>().set_discard_open(false);
        }
    );
    bind!(
        EditorModel,
        on_confirm_discard,
        |c: &FilesController, a: &AppWindow| {
            let m = a.global::<EditorModel>();
            if !m.get_discard_open() || crate::backups_view::navigation_blocked(a) {
                return;
            }
            let kind = m.get_pending_kind();
            let target = m.get_pending_target();
            c.session().document += 1;
            reset_editor(a);
            match kind.as_str() {
                "back" => a.global::<ServerView>().invoke_back(),
                "tab" => a.global::<ServerView>().invoke_select_tab(target),
                "server" => a.global::<ServersModel>().invoke_open_server(target),
                "server-settings" => a
                    .global::<ServersModel>()
                    .invoke_open_server_settings(target),
                "path" => c.refresh(a, Some(target.to_string())),
                _ => {}
            }
        }
    );
    bind!(
        ImageViewerModel,
        on_close,
        |c: &FilesController, a: &AppWindow| {
            c.session().document += 1;
            a.global::<ImageViewerModel>().set_open(false);
            a.global::<ImageViewerModel>().set_loading(false);
        }
    );
    c
}
#[cfg(test)]
pub(crate) mod tests;
