//! Legacy service name; content detection/validation is shared with MR packs.
pub async fn import(
    sink: &dyn crate::services::events::EventSink,
    settings: &crate::services::settings::Settings,
    req: super::ImportRequest,
) -> Result<crate::services::server::manager::ServerMeta, String> {
    super::import(sink, settings, req).await
}
