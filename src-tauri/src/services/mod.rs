// UI-agnostic service layer. Nothing in this tree may depend on a specific
// GUI runtime (tauri/slint) — UI-facing event delivery goes through
// [`events::EventSink`] implementations instead.

pub mod api;
pub mod events;
pub mod importer;
pub mod notify;
pub mod server;
pub mod settings;
pub mod utils;
