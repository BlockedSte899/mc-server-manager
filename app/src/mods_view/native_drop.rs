//! Native events have neither coordinates nor a gesture/batch-end identifier.
//! Keep at most one path and reject an observed multi-file group before IO.
use super::*;
use std::path::Path;

#[derive(Default)]
pub(super) struct Drops {
    serial: u64,
    pending: Option<Pending>,
    pub(super) work: Option<Arc<AtomicBool>>,
}
struct Pending {
    scope: Scope,
    route: RouteStamp,
    // None means two or more events in this turn: reject the entire group.
    path: Option<PathBuf>,
}
/// Owned UI-thread snapshot. Worker threads never dereference AppWindow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RouteStamp {
    screen: i32,
    view: i32,
}
impl RouteStamp {
    fn capture(app: &AppWindow) -> Self {
        Self {
            screen: app.global::<Nav>().get_screen_revision(),
            view: app.global::<ServerView>().get_view_revision(),
        }
    }
    fn permits(self, current: Self, active: bool) -> bool {
        active && self == current
    }
}
fn jar_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("jar"))
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| mods::artifact_name(s).is_ok())
}
impl ModsController {
    pub(crate) fn drop_path_allowed(path: &Path) -> bool {
        // No metadata/ZIP/hash/IO on the UI thread. Full validation is mandatory
        // in install_local; this is ONLY a cheap hover/admission shape check.
        jar_path(path)
    }
    pub(crate) fn drop_allowed(&self, app: &AppWindow) -> bool {
        self.available(app)
            && app.global::<ModsModel>().get_active_page() == "installed"
            && !self.session().search_page
    }
    pub(crate) fn cancel_native_drop(&self, app: &AppWindow) {
        let mut d = self.session();
        d.native_drops.serial = d.native_drops.serial.wrapping_add(1);
        d.native_drops.pending = None;
        if let Some(flag) = d.native_drops.work.take() {
            flag.store(true, Ordering::Release);
        }
        drop(d);
        app.global::<ModsModel>().set_dragging(false);
    }
    pub(crate) fn dropped_file(&self, app: &AppWindow, path: PathBuf) {
        app.global::<ModsModel>().set_dragging(false);
        // A late second event may belong to the same OS gesture. Winit provides
        // no way to prove that. Cancel remaining work, never promise rollback.
        if self.foreground(app) && self.session().native_drops.work.is_some() {
            self.cancel_native_drop(app);
            self.error(
                app,
                "Drop one JAR at a time. An earlier copy may have completed; refresh Installed.",
            );
            return;
        }
        if !self.drop_allowed(app) {
            return;
        }
        let Some(scope) = self.scope() else {
            return;
        };
        let serial = {
            let mut d = self.session();
            if let Some(pending) = &mut d.native_drops.pending {
                pending.path = None;
                return;
            }
            d.native_drops.serial = d.native_drops.serial.wrapping_add(1);
            d.native_drops.pending = Some(Pending {
                scope,
                route: RouteStamp::capture(app),
                path: Some(path),
            });
            d.native_drops.serial
        };
        let this = self.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let pending = {
                let mut d = this.session();
                if d.native_drops.serial != serial {
                    return;
                }
                d.native_drops.pending.take()
            };
            if let (Some(app), Some(pending)) = (this.weak.upgrade(), pending) {
                this.admit_native_drop(&app, pending);
            }
        });
    }
    fn admit_native_drop(&self, app: &AppWindow, pending: Pending) {
        if !self.drop_allowed(app)
            || !self.accepted(app, &pending.scope)
            || RouteStamp::capture(app) != pending.route
        {
            return;
        }
        let Some(path) = pending.path else {
            self.error(app, "Drop one JAR at a time; this group was not copied.");
            return;
        };
        if !jar_path(&path) {
            self.error(
                app,
                "Drop a JAR with a Unicode filename, or use Local file.",
            );
            return;
        }
        let Some((scope, flag)) = self.begin(app) else {
            return;
        };
        let route = pending.route;
        let serial = {
            let mut d = self.session();
            d.native_drops.work = Some(flag.clone());
            d.native_drops.serial
        };
        let this = self.clone();
        tokio::spawn(async move {
            let work_flag = flag.clone();
            let result = async {
                this.validate(&scope).await?;
                this.validate_native_scope(&scope, &flag)?;
                let op = mods::prepare(
                    &this.core.process,
                    scope.settings.clone(),
                    scope.identity.clone(),
                )
                .await?;
                this.validate(&scope).await?;
                this.validate_native_scope(&scope, &flag)?;
                let c = this.clone();
                let s = scope.clone();
                tokio::task::spawn_blocking(move || {
                    // Reservation stays in the blocking transaction.
                    (c.deps.before_work)();
                    c.validate_native_drop(&s, &flag, route)?;
                    // Preserve ancestor/reparse, size, content/hash and
                    // persist_noclobber checks. Never canonicalize or unlink source.
                    mods::install_local_checked(&op, &path, &flag, || {
                        #[cfg(test)]
                        (c.deps.before_native_commit)();
                        c.validate_native_drop(&s, &flag, route)
                    })
                })
                .await
                .map_err(|e| e.to_string())?
            }
            .await;
            // A completed copy is durable, even if cancellation raced its final
            // publish. finish rejects stale scope/generation before showing it.
            this.finish_work(scope, work_flag, move |controller, app| {
                let current = {
                    let d = controller.session();
                    !d.search_page && d.native_drops.serial == serial
                };
                if app.global::<ModsModel>().get_active_page() != "installed" || !current {
                    return;
                }
                if RouteStamp::capture(app) != route {
                    return;
                }
                match result {
                    Ok(name) => toast(app, "Installed {0}", &[&name], "success"),
                    Err(e) if e == "Operation cancelled" => {
                        toast(app, "Operation cancelled", &[], "info")
                    }
                    Err(e) => {
                        controller.error(app, &e);
                        toast(app, "Artifact operation failed", &[], "error");
                    }
                }
            });
        });
    }
    /// Called ONLY in spawn_blocking, including the actual service precommit.
    /// Re-read the real route on the UI thread; never trust just external close/
    /// cancel callbacks or an admission-time active-route boolean.
    fn validate_native_drop(
        &self,
        scope: &Scope,
        flag: &Arc<AtomicBool>,
        route: RouteStamp,
    ) -> Result<(), String> {
        self.validate_native_scope(scope, flag)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let c = self.clone();
        let s = scope.clone();
        let cancel = flag.clone();
        self.weak
            .upgrade_in_event_loop(move |app| {
                let m = app.global::<ModsModel>();
                let valid = !cancel.load(Ordering::Acquire)
                    // Fresh snapshot includes active_route(screen AND tab).
                    && route.permits(RouteStamp::capture(&app), c.foreground(&app))
                    && c.accepted(&app, &s)
                    && m.get_server_id() == s.identity.id
                    && m.get_active_page() == "installed"
                    && m.get_ready()
                    && m.get_busy()
                    && !m.get_loading()
                    && !m.get_picking()
                    && !m.get_delete_confirm()
                    && m.get_viewer_index() < 0;
                let _ = tx.send(valid);
            })
            .map_err(|_| "Operation cancelled".to_string())?;
        // Bounded wait is confined to the blocking worker. UI shutdown/stall or
        // a disconnected snapshot must refuse publication, never default true.
        if rx.recv_timeout(Duration::from_secs(2)) != Ok(true) {
            flag.store(true, Ordering::Release);
            return Err("Operation cancelled".into());
        }
        // Navigation can synchronously revoke the token after the snapshot.
        // install_local_checked checks this same flag again before persist.
        self.validate_native_scope(scope, flag)
    }
    fn validate_native_scope(&self, scope: &Scope, flag: &Arc<AtomicBool>) -> Result<(), String> {
        self.validate_blocking(scope)?;
        mods::cancelled(flag)?;
        if !self.core.ui_visible.load(Ordering::Acquire) {
            return Err("Operation cancelled".into());
        }
        let d = self.session();
        if d.generation != scope.generation
            || d.search_page
            || !d
                .scope
                .as_ref()
                .is_some_and(|s| s.identity == scope.identity)
            || !d
                .native_drops
                .work
                .as_ref()
                .is_some_and(|f| Arc::ptr_eq(f, flag))
        {
            return Err("Operation cancelled".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_snapshot_requires_active_route_and_rejects_screen_and_tab_aba() {
        let admitted = RouteStamp { screen: 3, view: 5 };
        assert!(admitted.permits(admitted, true));
        assert!(!admitted.permits(admitted, false));
        assert!(!admitted.permits(RouteStamp { screen: 5, view: 5 }, true));
        assert!(!admitted.permits(RouteStamp { screen: 3, view: 7 }, true));
    }
    #[test]
    fn native_jar_shape_rejects_non_jars_relative_and_disabled_paths() {
        let root = std::env::temp_dir();
        assert!(jar_path(&root.join("fixture.JAR")));
        for path in [
            PathBuf::from("relative.jar"),
            root.join("fixture.zip"),
            root.join("fixture.jar.disabled"),
            root.join("bad\nname.jar"),
        ] {
            assert!(!jar_path(&path));
        }
    }
    #[cfg(unix)]
    #[test]
    fn native_jar_paths_are_lossless_and_non_unicode_leaf_fails_closed() {
        use std::os::unix::ffi::OsStringExt;
        let root = std::env::temp_dir().join(std::ffi::OsString::from_vec(vec![0xff]));
        assert!(jar_path(&root.join("valid.jar")));
        assert!(!jar_path(&root.join(std::ffi::OsString::from_vec(
            b"invalid-\xff.jar".to_vec()
        ))));
    }
}
