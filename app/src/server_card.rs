//! Pure, read-only metadata projection for the Servers presentation contract.
use crate::{services::server::manager::ServerMeta, ServerItem};

pub(crate) fn name_initial(name: &str) -> slint::SharedString {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into())
        .into()
}

pub(crate) fn apply_metadata(row: &mut ServerItem, meta: &ServerMeta) {
    row.name = meta.name.clone().into();
    row.name_initial = name_initial(&meta.name);
    row.core = meta.core.clone().into();
    row.mc_version = meta.mc_version.clone().into();
    row.loader_version = meta.loader_version.clone().unwrap_or_default().into();
    row.is_proxy = meta.is_proxy();
    row.mem_max_mib = meta.max_ram.clamp(0, i32::MAX as i64) as i32;
}

#[cfg(test)]
mod tests {
    #[test]
    fn initial_is_first_unicode_scalar_uppercased_not_first_byte() {
        for (name, expected) in [
            ("bukkit", "B"),
            ("сервер", "С"),
            ("🧱 world", "🧱"),
            ("", "?"),
            ("ßeta", "SS"),
        ] {
            assert_eq!(super::name_initial(name), expected);
        }
    }
}
