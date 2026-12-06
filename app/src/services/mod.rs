// UI-agnostic service layer. Nothing in this tree may depend on a specific
// GUI runtime (tauri/slint) — UI-facing event delivery goes through
// [`events::EventSink`] implementations instead.

pub mod api;
pub mod autostart;
pub mod catalog;
pub mod console;
pub mod desktop;
pub mod events;
pub mod fonts;
pub mod importer;
pub mod lifecycle;
pub mod logs;
pub mod notify;
pub mod platform;
pub mod provision;
pub mod server;
pub mod settings;
pub mod theme;
pub mod utils;
