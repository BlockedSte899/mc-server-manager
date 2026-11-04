pub mod cfzip;
pub mod loader;
pub mod mrpack;
pub mod pack;
use crate::services::{events::EventSink, server::manager::ServerMeta, settings::Settings};
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ImportRequest {
    pub path: String,
    pub name: Option<String>,
    pub java: u32,
    pub min_ram: i64,
    pub max_ram: i64,
    pub accept_eula: bool,
}
pub async fn import(
    sink: &dyn EventSink,
    settings: &Settings,
    req: ImportRequest,
) -> Result<ServerMeta, String> {
    crate::services::provision::legacy(sink, settings, None, Some(req)).await
}
