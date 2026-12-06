//! The ONE native filter: preserve physical shortcuts and Files upload batching.
//! Config icon DnD is deferred; no invisible or geometry-mirrored drop target.
use crate::{details_view::DetailsController, files_view::FilesController, AppWindow, FilesModel};
use slint::{
    winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
    ComponentHandle,
};

#[derive(Clone)]
pub(crate) struct Router {
    files: FilesController,
    details: DetailsController,
}
impl Router {
    pub(crate) fn new(files: FilesController, details: DetailsController) -> Self {
        Self { files, details }
    }
    pub(crate) fn event(&self, app: &AppWindow, event: &WindowEvent) {
        match event {
            WindowEvent::HoveredFile(_) => app
                .global::<FilesModel>()
                .set_dragging(self.files.drop_allowed(app)),
            WindowEvent::DroppedFile(path) => {
                app.global::<FilesModel>().set_dragging(false);
                self.files.dropped_file(path.clone());
            }
            WindowEvent::HoveredFileCancelled | WindowEvent::CursorLeft { .. } => {
                app.global::<FilesModel>().set_dragging(false);
            }
            WindowEvent::CloseRequested | WindowEvent::Destroyed | WindowEvent::Occluded(true) => {
                app.global::<FilesModel>().set_dragging(false);
                self.details.cancel_icon(app);
            }
            _ => {}
        }
    }
}
pub(crate) fn connect(app: &AppWindow, files: FilesController, details: DetailsController) {
    let router = Router::new(files, details);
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
