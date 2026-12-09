//! Passive viewport thumbnails: one worker + one coalesced <=96 request batch,
//!128-entry LRU (<=4.5MiB RGBA). Model only retains the current <=96 previews.
use super::*;
use crate::ui_worker::LatestWorker;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone)]
struct Request {
    path: String,
    key: String,
}
struct Job {
    snapshot: Snapshot,
    requests: Vec<Request>,
}
type Cache = HashMap<String, Option<Arc<files::DecodedImage>>>;
#[derive(Default)]
struct Cached {
    entries: Cache,
    order: VecDeque<String>,
}
impl Cached {
    fn get(&mut self, key: &str) -> Option<Option<Arc<files::DecodedImage>>> {
        let value = self.entries.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.into());
        Some(value)
    }
    fn insert(&mut self, key: String, value: Option<Arc<files::DecodedImage>>) {
        self.order.retain(|k| k != &key);
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
        while self.entries.len() > 128 {
            if let Some(key) = self.order.pop_front() {
                self.entries.remove(&key);
            }
        }
    }
}
#[derive(Clone)]
pub(super) struct Thumbnails {
    worker: LatestWorker<Job>,
    cache: Arc<Mutex<Cached>>,
}
fn key(snapshot: &Snapshot, path: &str) -> String {
    format!(
        "{}:{}:{}:{}:{}:{path}",
        snapshot.directory_epoch,
        snapshot.generation,
        snapshot.request,
        snapshot.id,
        snapshot.root.display()
    )
}
fn valid(data: &Mutex<Session>, core: &CoreState, snapshot: &Snapshot) -> bool {
    let s = data
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    !core.quitting.load(std::sync::atomic::Ordering::Acquire)
        && core.ui_visible.load(std::sync::atomic::Ordering::Acquire)
        && core
            .directory_epoch
            .load(std::sync::atomic::Ordering::Acquire)
            == snapshot.directory_epoch
        && s.snapshot.as_ref().is_some_and(|p| {
            p.id == snapshot.id
                && p.root == snapshot.root
                && p.generation == snapshot.generation
                && p.request == snapshot.request
        })
}
fn same_root(snapshot: &Snapshot) -> bool {
    let path = snapshot.settings.server_folder(&snapshot.id);
    std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink())
        && path.canonicalize().is_ok_and(|root| root == snapshot.root)
}
fn ui_image(image: &files::DecodedImage) -> slint::Image {
    slint::Image::from_rgba8(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &image.rgba,
            image.width,
            image.height,
        ),
    )
}
impl Thumbnails {
    pub fn new(
        app: &AppWindow,
        data: Arc<Mutex<Session>>,
        core: Arc<CoreState>,
        before_read: Arc<dyn Fn() + Send + Sync>,
    ) -> Option<Self> {
        let weak = app.as_weak();
        let cache = Arc::new(Mutex::new(Cached::default()));
        let results = cache.clone();
        let worker = LatestWorker::new("files-thumbnails", move |serial, job: Job, ctx| {
            for request in job.requests {
                if !ctx.current(serial) || !valid(&data, &core, &job.snapshot) {
                    return;
                }
                let cached = results
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&request.key);
                let decoded = if let Some(cached) = cached {
                    cached
                } else {
                    before_read();
                    if !ctx.current(serial) || !valid(&data, &core, &job.snapshot) {
                        return;
                    }
                    let decoded = if same_root(&job.snapshot) {
                        files::read_thumbnail(&job.snapshot.root, &request.path)
                            .ok()
                            .map(Arc::new)
                    } else {
                        None
                    };
                    if !ctx.current(serial) || !valid(&data, &core, &job.snapshot) {
                        return;
                    }
                    let mut cache = results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    // Cancellation is checked under the cache lock too: an
                    // in-progress read must not refill a cache just evicted.
                    if !ctx.current(serial) || !valid(&data, &core, &job.snapshot) {
                        return;
                    }
                    cache.insert(request.key, decoded.clone());
                    decoded
                };
                let weak = weak.clone();
                let data = data.clone();
                let core = core.clone();
                let snapshot = job.snapshot.clone();
                ctx.deliver(serial, move || {
                    if !valid(&data, &core, &snapshot) {
                        return;
                    }
                    let Some(app) = weak.upgrade() else { return };
                    let index = {
                        let s = data
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !s.thumb_paths.contains(&request.path) {
                            return;
                        }
                        s.row_indices.get(&request.path).copied()
                    };
                    let Some(index) = index else { return };
                    let rows = app.global::<FilesModel>().get_entries();
                    let Some(mut row) = rows.row_data(index) else {
                        return;
                    };
                    if row.relative_path != request.path || row.has_thumbnail {
                        return;
                    }
                    if let Some(image) = decoded {
                        row.thumbnail = ui_image(&image);
                        row.has_thumbnail = true;
                        rows.set_row_data(index, row);
                    }
                });
            }
        })
        .ok()?;
        Some(Self { worker, cache })
    }
    pub fn cancel(&self) {
        self.worker.cancel();
        *self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Cached::default();
    }
    pub fn request(
        &self,
        app: &AppWindow,
        data: &Mutex<Session>,
        snapshot: Snapshot,
        first: usize,
        last: usize,
    ) {
        let rows = app.global::<FilesModel>().get_entries();
        let first = first.min(rows.row_count());
        let last = last.max(first).min(rows.row_count()).min(first + 96);
        let visible = (first..last)
            .filter_map(|i| rows.row_data(i))
            .filter(|r| !r.is_dir && files::is_image(&r.name))
            .collect::<Vec<_>>();
        let names = visible
            .iter()
            .map(|r| r.name.to_string())
            .collect::<HashSet<_>>();
        let metadata = data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entries
            .iter()
            .filter(|e| names.contains(&e.name))
            .map(|e| (e.name.clone(), (e.size, e.modified.clone())))
            .collect::<HashMap<_, _>>();
        let requests = visible
            .into_iter()
            .filter_map(|r| {
                metadata
                    .get(r.name.as_str())
                    .map(|(size, modified)| Request {
                        key: format!("{}:{size}:{modified}", key(&snapshot, &r.relative_path)),
                        path: r.relative_path.to_string(),
                    })
            })
            .collect::<Vec<_>>();
        let wanted = requests
            .iter()
            .map(|r| r.path.clone())
            .collect::<HashSet<_>>();
        let old = {
            let mut s = data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.thumb_first = first;
            s.thumb_last = last;
            std::mem::replace(&mut s.thumb_paths, wanted)
        };
        let indices = {
            let s = data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            old.iter()
                .chain(requests.iter().map(|r| &r.path))
                .filter_map(|p| s.row_indices.get(p).map(|i| (p.clone(), *i)))
                .collect::<HashMap<_, _>>()
        };
        for path in old {
            if !requests.iter().any(|r| r.path == path) {
                if let Some(index) = indices.get(&path) {
                    if let Some(mut row) = rows.row_data(*index) {
                        if row.has_thumbnail {
                            row.has_thumbnail = false;
                            row.thumbnail = slint::Image::default();
                            rows.set_row_data(*index, row);
                        }
                    }
                }
            }
        }
        for request in &requests {
            let cached = {
                self.cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&request.key)
            };
            if let Some(Some(image)) = cached {
                if let Some(index) = indices.get(&request.path) {
                    if let Some(mut row) = rows.row_data(*index) {
                        if !row.has_thumbnail {
                            row.thumbnail = ui_image(&image);
                            row.has_thumbnail = true;
                            rows.set_row_data(*index, row);
                        }
                    }
                }
            }
        }
        self.worker.submit(Job { snapshot, requests });
    }
}

impl FilesController {
    pub(crate) fn suspend_thumbnails(&self, app: &AppWindow) {
        if let Some(worker) = &self.thumbnails {
            worker.cancel();
        }
        let rows = app.global::<FilesModel>().get_entries();
        for (index, mut row) in rows.iter().enumerate() {
            if row.has_thumbnail {
                row.has_thumbnail = false;
                row.thumbnail = Default::default();
                rows.set_row_data(index, row);
            }
        }
    }
    pub(crate) fn resume_thumbnails(&self, app: &AppWindow) {
        if app.global::<Nav>().get_current_screen() != "server"
            || app.global::<ServerView>().get_active_tab() != "files"
        {
            return;
        }
        let (first, last) = {
            let s = self.session();
            (s.thumb_first, s.thumb_last)
        };
        self.thumbnail_range(app, first as i32, last as i32);
    }

    pub(super) fn thumbnail_range(&self, app: &AppWindow, first: i32, last: i32) {
        if !self
            .core
            .ui_visible
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        if !self.accept(app, &snapshot) {
            return;
        }
        if let Some(worker) = &self.thumbnails {
            worker.request(
                app,
                &self.data,
                snapshot,
                first.max(0) as usize,
                last.max(0) as usize,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lru_count_and_rgba_budget_are_bounded() {
        let mut c = Cached::default();
        for i in 0..200 {
            c.insert(
                i.to_string(),
                Some(Arc::new(files::DecodedImage {
                    width: 96,
                    height: 96,
                    rgba: vec![128; 96 * 96 * 4],
                })),
            );
        }
        assert_eq!(c.entries.len(), 128);
        assert!(c.get("0").is_none());
        assert!(c.get("199").is_some());
        let bytes = c
            .entries
            .values()
            .flatten()
            .map(|v| v.rgba.len())
            .sum::<usize>();
        assert_eq!(bytes, 128 * 96 * 96 * 4);
    }
}
