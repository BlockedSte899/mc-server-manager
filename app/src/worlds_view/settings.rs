use super::*;

const STOPPED_ONLY: &str = "Stop the server to edit or save world settings.";

#[derive(Clone)]
pub(super) struct LoadedSettings {
    snapshot: world_config::Snapshot,
    pub(super) directory: worlds::DirectoryId,
}

impl LoadedSettings {
    pub(super) fn read(root: &Path, world: &str) -> Result<Self, String> {
        let directory = worlds::selected_directory(root, world)?;
        let snapshot = world_config::snapshot(root, world)?;
        let loaded = Self {
            snapshot,
            directory,
        };
        loaded.check_directory(root, world)?;
        Ok(loaded)
    }

    fn check_directory(&self, root: &Path, world: &str) -> Result<(), String> {
        if worlds::selected_directory(root, world)? != self.directory {
            return Err("Selected world directory changed; discard and reload settings".into());
        }
        Ok(())
    }
}

impl WorldsController {
    pub(super) fn reset_settings_state(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        m.set_settings_ready(false);
        m.set_settings_dirty(false);
        m.set_settings_saving(false);
        m.set_settings_feedback("".into());
        m.set_hardcore_editable(false);
        m.set_allow_cheats_editable(false);
        m.set_difficulty_editable(false);
        m.set_hardcore_dirty(false);
        m.set_allow_cheats_dirty(false);
        m.set_difficulty_dirty(false);
    }

    pub(super) fn install_settings(&self, app: &AppWindow, loaded: LoadedSettings) {
        self.reset_settings_state(app);
        let m = app.global::<WorldsModel>();
        let settings = &loaded.snapshot.settings;
        m.set_seed(
            settings
                .seed
                .map_or_else(|| "unknown".into(), |n| n.to_string())
                .into(),
        );
        m.set_difficulty(settings.difficulty.as_str().into());
        m.set_hardcore(settings.hardcore);
        m.set_allow_cheats(settings.allow_cheats);
        m.set_hardcore_editable(settings.hardcore_editable);
        m.set_allow_cheats_editable(settings.allow_cheats_editable);
        m.set_difficulty_editable(settings.difficulty_editable);
        let rows = settings
            .gamerules
            .iter()
            .map(|r| GameruleItem {
                name: r.name.as_str().into(),
                boolean_rule: matches!(r.value.as_str(), "true" | "false"),
                value: r.value.as_str().into(),
                editable: world_config::supported_rule(&r.name, &r.value),
                dirty: false,
            })
            .collect();
        if let Some(model) = reconcile(m.get_gamerules(), rows, |r| r.name.clone()) {
            m.set_gamerules(model);
        }
        self.session().settings = Some(loaded);
        m.set_settings_ready(true);
    }

    fn editor(&self, app: &AppWindow, draft_edit: bool) -> Option<(Scope, LoadedSettings)> {
        let m = app.global::<WorldsModel>();
        if !self.available_for(app, draft_edit)
            || Self::backups_route(app)
            || m.get_mr_dialog()
            || m.get_settings_loading()
            || m.get_settings_saving()
        {
            return None;
        }
        let d = self.session();
        let s = d.scope.as_ref()?;
        if s.world.is_empty() || m.get_selected_world() != s.world {
            return None;
        }
        Some((s.clone(), d.settings.clone()?))
    }

    fn edited(&self, app: &AppWindow) {
        let m = app.global::<WorldsModel>();
        m.set_settings_dirty(
            m.get_difficulty_dirty()
                || m.get_hardcore_dirty()
                || m.get_allow_cheats_dirty()
                || m.get_gamerules().iter().any(|r| r.dirty),
        );
        m.set_settings_feedback("".into());
    }

    fn save_settings(&self, app: &AppWindow) {
        let Some((s, loaded)) = self.editor(app, false) else {
            return;
        };
        let m = app.global::<WorldsModel>();
        if !m.get_settings_dirty() {
            return;
        }
        // The process launch configuration cannot attest which world is open.
        // This editor only writes a stopped snapshot; it never sends commands.
        if !stopped(app) {
            feedback(app, STOPPED_ONLY);
            return;
        }
        let draft = world_config::Draft {
            difficulty: Some(m.get_difficulty().to_string()),
            hardcore: Some(m.get_hardcore()),
            allow_cheats: Some(m.get_allow_cheats()),
            rules: m
                .get_gamerules()
                .iter()
                .filter(|r| r.dirty)
                .map(|r| (r.name.to_string(), r.value.to_string()))
                .collect(),
        };
        let draft = match draft.validate(&loaded.snapshot) {
            Ok(d) if !d.is_empty() => d,
            Ok(_) => return,
            Err(e) => {
                feedback(app, &e);
                return;
            }
        };
        m.set_settings_saving(true);
        m.set_busy(true);
        m.set_settings_feedback("".into());
        let this = self.clone();
        let job_scope = s.clone();
        tokio::spawn(async move {
            let result = this
                .mutate_scoped(&job_scope, true, move |s, core| {
                    loaded.check_directory(&s.root, &s.world)?;
                    let snapshot = world_config::save_stopped(
                        &s.root,
                        &s.world,
                        &loaded.snapshot,
                        &draft,
                        || {
                            validate_scope(s)?;
                            loaded.check_directory(&s.root, &s.world)?;
                            s.check_write_scope(core)
                        },
                    )?;
                    Ok(LoadedSettings {
                        snapshot,
                        directory: loaded.directory,
                    })
                })
                .await;
            let weak = this.weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !this.accepted(&app, &s, true) {
                    return;
                }
                this.renew_cancel();
                let m = app.global::<WorldsModel>();
                m.set_busy(false);
                m.set_settings_saving(false);
                match result {
                    Ok(saved) => {
                        this.install_settings(&app, saved);
                        this.toast(&app, "World settings saved to level.dat", "success");
                    }
                    Err(e) => feedback(&app, &e),
                }
            });
        });
    }
}

fn stopped(app: &AppWindow) -> bool {
    app.global::<ServerView>().get_status() == "stopped"
}

fn feedback(app: &AppWindow, detail: &str) {
    app.global::<WorldsModel>()
        .set_settings_feedback(crate::settings_view::translate(app, detail).into());
}

pub(super) fn bind(c: &WorldsController, app: &AppWindow) {
    let m = app.global::<WorldsModel>();
    m.on_edit_flag({
        let c = c.clone();
        move |flag, on| {
            let Some(app) = c.weak.upgrade() else {
                return;
            };
            let Some((_, original)) = c.editor(&app, true) else {
                return;
            };
            let original = original.snapshot;
            let m = app.global::<WorldsModel>();
            if !stopped(&app) {
                return;
            }
            match flag.as_str() {
                "hardcore" if original.settings.hardcore_editable => {
                    m.set_hardcore(on);
                    m.set_hardcore_dirty(on != original.settings.hardcore);
                }
                "allowCommands" if original.settings.allow_cheats_editable => {
                    m.set_allow_cheats(on);
                    m.set_allow_cheats_dirty(on != original.settings.allow_cheats);
                }
                _ => return,
            }
            c.edited(&app);
        }
    });
    m.on_edit_difficulty({
        let c = c.clone();
        move |value| {
            let Some(app) = c.weak.upgrade() else {
                return;
            };
            let Some((_, original)) = c.editor(&app, true) else {
                return;
            };
            let original = original.snapshot;
            if !stopped(&app)
                || !original.settings.difficulty_editable
                || world_config::difficulty_byte(&value).is_err()
            {
                return;
            }
            let m = app.global::<WorldsModel>();
            m.set_difficulty_dirty(value != original.settings.difficulty);
            m.set_difficulty(value);
            c.edited(&app);
        }
    });
    m.on_edit_rule({
        let c = c.clone();
        move |index, value| {
            let Some(app) = c.weak.upgrade() else {
                return;
            };
            let Some((_, original)) = c.editor(&app, true) else {
                return;
            };
            if !stopped(&app) {
                return;
            }
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            let Some(baseline) = original.snapshot.settings.gamerules.get(index) else {
                return;
            };
            let model = app.global::<WorldsModel>().get_gamerules();
            let Some(v) = model.as_any().downcast_ref::<VecModel<GameruleItem>>() else {
                return;
            };
            let Some(mut row) = v.row_data(index) else {
                return;
            };
            if !row.editable
                || value.len() > 1024
                || (row.boolean_rule && !matches!(value.as_str(), "true" | "false"))
            {
                return;
            }
            row.dirty = value != baseline.value
                && (row.boolean_rule
                    || value
                        .parse::<i32>()
                        .ok()
                        .zip(baseline.value.parse::<i32>().ok())
                        .is_none_or(|(a, b)| a != b));
            if value != row.value {
                row.value = value;
                v.set_row_data(index, row);
                c.edited(&app);
            }
        }
    });
    m.on_save_settings({
        let c = c.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                c.save_settings(&app);
            }
        }
    });
    m.on_discard_settings({
        let c = c.clone();
        move || {
            let Some(app) = c.weak.upgrade() else {
                return;
            };
            if let Some((_, original)) = c.editor(&app, false) {
                c.install_settings(&app, original);
                c.load_selected(&app, true);
            }
        }
    });
    m.on_copy_seed({
        let c = c.clone();
        move || {
            let Some(app) = c.weak.upgrade() else {
                return;
            };
            if let Some((_, loaded)) = c.editor(&app, true) {
                if let Some(seed) = loaded.snapshot.settings.seed {
                    app.invoke_copy_text(seed.to_string().into());
                }
            }
        }
    });
    m.on_suspend_settings({
        let c = c.clone();
        move || {
            if let Some(app) = c.weak.upgrade() {
                if app.global::<WorldsModel>().get_settings_saving() {
                    if let Some(scope) = c.scope() {
                        scope.cancel.store(true, Ordering::Release);
                    }
                }
            }
        }
    });
}
