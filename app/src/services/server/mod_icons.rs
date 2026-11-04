//! Bounded JAR metadata/icon extraction. ZIP64 preflight shared with Files;
//! raw entries inspected before constructing any compression decoder.
use super::files;
use base64::Engine;
use std::{fs::File, io::Read, path::Path};
const ICON_CAP: u64 = 256 * 1024;
fn read(
    archive: &mut zip::ZipArchive<files::MetadataBudget>,
    name: &str,
    cap: u64,
) -> Option<Vec<u8>> {
    let index = archive.index_for_name(name)?;
    {
        let raw = archive.by_index_raw(index).ok()?;
        if !raw.is_file()
            || raw.size() > cap
            || !matches!(
                raw.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            )
        {
            return None;
        }
    }
    let mut f = archive.by_index(index).ok()?;
    let expected = f.size();
    let mut out = Vec::new();
    (&mut f).take(cap + 1).read_to_end(&mut out).ok()?;
    if out.is_empty() || out.len() as u64 > cap || out.len() as u64 != expected {
        return None;
    }
    Some(out)
}
fn json_icon(v: &serde_json::Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.into());
    }
    v.as_object()?
        .iter()
        .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_str()?)))
        .min_by_key(|(size, _)| size.abs_diff(128))
        .map(|(_, v)| v.into())
}
pub fn icon_bytes(jar: &Path) -> Option<Vec<u8>> {
    let file = File::open(jar).ok()?;
    if file.metadata().ok()?.len() > super::mods::MAX_ARTIFACT_BYTES {
        return None;
    }
    let mut archive = files::safe_archive(file, 20_000, 16 * 1024 * 1024).ok()?;
    let mut candidates = vec![];
    for name in ["fabric.mod.json", "quilt.mod.json"] {
        if let Some(bytes) = read(&mut archive, name, 1024 * 1024) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if let Some(icon) = json_icon(if name.starts_with("quilt") {
                    v.pointer("/quilt_loader/metadata/icon")
                        .or_else(|| v.get("icon"))
                        .unwrap_or(&serde_json::Value::Null)
                } else {
                    v.get("icon").unwrap_or(&serde_json::Value::Null)
                }) {
                    candidates.push(icon);
                }
            }
        }
    }
    for name in ["META-INF/mods.toml", "META-INF/neoforge.mods.toml"] {
        if let Some(bytes) = read(&mut archive, name, 1024 * 1024) {
            if let Ok(s) = std::str::from_utf8(&bytes) {
                if let Ok(v) = s.parse::<toml::Value>() {
                    if let Some(mods) = v.get("mods").and_then(|v| v.as_array()) {
                        for m in mods {
                            if let Some(icon) = m.get("logoFile").and_then(|v| v.as_str()) {
                                candidates.push(icon.into());
                            }
                        }
                    }
                }
            }
            candidates.push("logo.png".into());
        }
    }
    for name in candidates {
        if name.starts_with('/')
            || name.contains(['\\', '\0'])
            || name.split('/').any(|s| s == ".." || s == ".")
        {
            continue;
        }
        if let Some(bytes) = read(&mut archive, &name, ICON_CAP) {
            return Some(bytes);
        }
    }
    None
}
/// Compatibility for callers not yet migrated. Native UI uses raw bytes and
/// the safe Files image decoder, never data URLs or the legacy ZIP parser.
pub fn mod_icon(jar: &Path) -> Option<String> {
    icon_bytes(jar).map(|b| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b)
        )
    })
}
