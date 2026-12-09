//! The ONE native filter: preserve physical shortcuts and Files upload batching.
//! Mods/Plugins accept copy-only JAR drops on the Installed workspace.
//! Config icon DnD is deferred; no invisible or geometry-mirrored drop target.
use crate::{
    details_view::DetailsController, files_view::FilesController, mods_view::ModsController,
    AppWindow, FilesModel, ModsModel,
};
use slint::{
    winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
    ComponentHandle,
};

#[derive(Clone)]
pub(crate) struct Router {
    files: FilesController,
    details: DetailsController,
    mods: ModsController,
}
impl Router {
    pub(crate) fn new(
        files: FilesController,
        details: DetailsController,
        mods: ModsController,
    ) -> Self {
        Self {
            files,
            details,
            mods,
        }
    }
    pub(crate) fn event(&self, app: &AppWindow, event: &WindowEvent) {
        match event {
            WindowEvent::HoveredFile(path) => {
                app.global::<FilesModel>()
                    .set_dragging(self.files.drop_allowed(app));
                app.global::<ModsModel>().set_dragging(
                    self.mods.drop_allowed(app) && ModsController::drop_path_allowed(path),
                );
            }
            WindowEvent::DroppedFile(path) => {
                app.global::<FilesModel>().set_dragging(false);
                self.files.dropped_file(path.clone());
                self.mods.dropped_file(app, path.clone());
            }
            WindowEvent::HoveredFileCancelled | WindowEvent::CursorLeft { .. } => {
                app.global::<FilesModel>().set_dragging(false);
                self.mods.cancel_native_drop(app);
            }
            WindowEvent::CloseRequested | WindowEvent::Destroyed | WindowEvent::Occluded(true) => {
                app.global::<FilesModel>().set_dragging(false);
                self.mods.cancel_native_drop(app);
                self.details.cancel_icon(app);
            }
            _ => {}
        }
    }
}
pub(crate) fn connect(
    app: &AppWindow,
    files: FilesController,
    details: DetailsController,
    mods: ModsController,
) {
    let router = Router::new(files, details, mods);
    let weak = app.as_weak();
    let mut shortcuts = crate::shortcuts::PhysicalShortcuts::default();
    app.window().on_winit_window_event(move |window, event| {
        if let Some(app) = weak.upgrade() {
            if shortcuts.handle(window, event) {
                return EventResult::PreventDefault;
            }
            router.event(&app, event);
        }
        EventResult::Propagate
    });
}
