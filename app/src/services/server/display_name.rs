//! A display-only metadata transaction. Never derives a path from the name,
//! never rewrites a typed ServerMeta (which could erase future/optional keys).
use super::{manager, process::ProcessManager, runtime};
use crate::services::settings::Settings;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

pub(crate) struct Target {
    id: String,
    name: String,
    directory: runtime::ExactDirectory,
}
impl Target {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}
pub fn validate(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        return Err("Display name must contain 1–120 characters without control characters".into());
    }
    Ok(value.into())
}
// Value is used only for validation/known fields, never for publication.
// Reject ambiguous duplicate keys at every depth rather than dropping unknown
// extensions during parsing. The transaction below patches the original bytes.
struct UniqueJson(serde_json::Value);
impl<'de> serde::Deserialize<'de> for UniqueJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueJson;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unambiguous JSON")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut fields = serde_json::Map::new();
                while let Some((key, value)) = map.next_entry::<String, UniqueJson>()? {
                    if fields.insert(key, value.0).is_some() {
                        return Err(serde::de::Error::custom("duplicate JSON key"));
                    }
                }
                Ok(UniqueJson(fields.into()))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element::<UniqueJson>()? {
                    values.push(value.0);
                }
                Ok(UniqueJson(values.into()))
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson(v.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| UniqueJson(n.into()))
                    .ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson(v.into()))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(UniqueJson(v.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson(serde_json::Value::Null))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}
/// Input has already passed strict JSON/identity validation. Find only the
/// top-level string-valued name, not an extension/nested name or quoted text.
fn patch_name(bytes: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid server metadata".to_string();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1).ok_or_else(invalid)?,
            b'"' => {
                let end = string_end(bytes, i).ok_or_else(invalid)?;
                if depth == 1 {
                    let mut colon = end;
                    while bytes.get(colon).is_some_and(u8::is_ascii_whitespace) {
                        colon += 1;
                    }
                    if bytes.get(colon) == Some(&b':')
                        && serde_json::from_slice::<String>(&bytes[i..end])
                            .map_err(|_| invalid())?
                            == "name"
                    {
                        let mut start = colon + 1;
                        while bytes.get(start).is_some_and(u8::is_ascii_whitespace) {
                            start += 1;
                        }
                        let finish = string_end(bytes, start).ok_or_else(invalid)?;
                        let mut result = bytes[..start].to_vec();
                        result.extend(serde_json::to_vec(name).map_err(|e| e.to_string())?);
                        result.extend_from_slice(&bytes[finish..]);
                        return Ok(result);
                    }
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Err(invalid())
}
fn anchored(target: &Target, settings: &Settings) -> Result<PathBuf, String> {
    target.directory.recheck(settings, &target.id)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        Ok(PathBuf::from("/proc/self/fd").join(target.directory.handle().as_raw_fd().to_string()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Display name editing requires a verified directory handle on this platform".into())
    }
}
fn read(target: &Target, settings: &Settings) -> Result<(Vec<u8>, serde_json::Value), String> {
    let root = anchored(target, settings)?;
    let path = manager::meta_path(&root);
    let md = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !md.is_file() || super::worlds::link_like(&md) || md.len() > 4 * 1024 * 1024 {
        return Err("Invalid server metadata".into());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(&path).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    if super::backups::mount_id(&file).map_err(|e| e.to_string())?
        != super::backups::mount_id(target.directory.handle()).map_err(|e| e.to_string())?
    {
        return Err("Invalid server metadata".into());
    }
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Invalid server metadata".into());
    }
    let mut bytes = vec![];
    file.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Invalid server metadata".into());
    }
    let value = serde_json::from_slice::<UniqueJson>(&bytes)
        .map_err(|_| "Invalid server metadata")?
        .0;
    // Fail closed for ambiguous/mismatched legacy metadata; no migration.
    let meta: manager::ServerMeta =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid server metadata")?;
    if meta.id != target.id || value.get("id").and_then(|v| v.as_str()) != Some(target.id.as_str())
    {
        return Err("Server identity changed".into());
    }
    target.directory.recheck(settings, &target.id)?;
    Ok((bytes, value))
}
#[cfg(test)]
pub(crate) fn inspect(settings: &Settings, id: &str) -> Result<Target, String> {
    let directory = unique_origin(settings, id)?;
    inspect_origin(settings, id, &directory)
}
fn unique_origin(settings: &Settings, id: &str) -> Result<Arc<runtime::ExactDirectory>, String> {
    manager::inventory(settings)
        .into_iter()
        .find(|entry| entry.meta.id == id)
        .map(|entry| entry.directory)
        .ok_or_else(|| "Server identity changed".into())
}
pub(crate) fn inspect_origin(
    settings: &Settings,
    id: &str,
    origin: &runtime::ExactDirectory,
) -> Result<Target, String> {
    let directory = runtime::ExactDirectory::open(settings, id)?;
    if &directory != origin || unique_origin(settings, id)?.as_ref() != origin {
        return Err("Server identity changed".into());
    }
    let mut target = Target {
        id: id.into(),
        name: String::new(),
        directory,
    };
    let (_, value) = read(&target, settings)?;
    target.name = value["name"]
        .as_str()
        .ok_or("Invalid server display name")?
        .into();
    Ok(target)
}
pub(crate) async fn save(
    pm: &ProcessManager,
    settings: Settings,
    target: Arc<Target>,
    name: String,
    epoch: Arc<AtomicU64>,
    expected_epoch: u64,
) -> Result<manager::ServerMeta, String> {
    let name = validate(&name)?;
    let operation = runtime::reserve(pm, &settings, &target.id, false).await?;
    if operation.directory() != &target.directory || epoch.load(Ordering::Acquire) != expected_epoch
    {
        return Err("Server directory changed; retry".into());
    }
    tokio::task::spawn_blocking(move || {
        let _operation = operation;
        let (before, value) = read(&target, &settings)?;
        if unique_origin(&settings, &target.id)?.as_ref() != &target.directory {
            return Err("Server identity changed".into());
        }
        if value["name"].as_str() != Some(target.name.as_str()) {
            return Err("Display name changed; close this dialog and try again".into());
        }
        let after = patch_name(&before, &name)?;
        let root = anchored(&target, &settings)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
        temporary
            .write_all(&after)
            .and_then(|_| temporary.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        if epoch.load(Ordering::Acquire) != expected_epoch || read(&target, &settings)?.0 != before
        {
            return Err("Server metadata changed; retry".into());
        }
        temporary
            .persist(manager::meta_path(&root))
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&after).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn physical_inventory_excludes_all_duplicate_claims_and_retains_origins() {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Default::default()
        };
        for id in ["alpha", "beta"] {
            fs::create_dir(root.path().join(id)).unwrap();
            let value = serde_json::json!({"id":id,"name":id,"core":"vanilla","java":21,"mc_version":"1.21.1","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false});
            fs::write(
                manager::meta_path(&root.path().join(id)),
                serde_json::to_vec(&value).unwrap(),
            )
            .unwrap();
        }
        let inventory = manager::inventory(&settings);
        assert_eq!(inventory.len(), 2);
        let alpha = inventory
            .into_iter()
            .find(|entry| entry.meta.id == "alpha")
            .unwrap();
        let path = manager::meta_path(&root.path().join("alpha"));
        let raw = fs::read(&path).unwrap();
        let beta = fs::read(manager::meta_path(&root.path().join("beta"))).unwrap();
        fs::write(
            &path,
            String::from_utf8(raw.clone())
                .unwrap()
                .replace("\"id\":\"alpha\"", "\"id\":\"beta\""),
        )
        .unwrap();
        assert!(manager::inventory(&settings).is_empty());
        assert!(manager::list_servers(&settings).is_empty());
        assert!(inspect_origin(&settings, "alpha", &alpha.directory).is_err());
        assert!(inspect(&settings, "beta").is_err());
        assert_eq!(
            fs::read(manager::meta_path(&root.path().join("beta"))).unwrap(),
            beta
        );
        fs::write(&path, raw).unwrap();
        assert!(inspect_origin(&settings, "alpha", &alpha.directory).is_ok());
    }
    #[test]
    fn display_names_are_text_not_paths_and_reject_empty_controls_and_overflow() {
        assert_eq!(validate(" Мир / proxy .. ").unwrap(), "Мир / proxy ..");
        for name in ["", "  ", "bad\nname", "\0", &"a".repeat(121)] {
            assert!(validate(name).is_err());
        }
        let raw=br#" { "future":{"name":"Nested","precise":1.123456789123456789123456789,"quoted":"\"name\""}, "na\u006de" : "Old", "array":[null,true,-42] } "#;
        let patched = patch_name(raw, "New \"Мир\"").unwrap();
        let expected = String::from_utf8(raw.to_vec())
            .unwrap()
            .replace("\"Old\"", "\"New \\\"Мир\\\"\"");
        assert_eq!(
            patched,
            expected.as_bytes(),
            "all other bytes, escapes and numeric precision survive"
        );
        assert!(
            serde_json::from_slice::<UniqueJson>(br#"{"future":{"same":1,"same":2}}"#).is_err()
        );
        assert!(serde_json::from_slice::<UniqueJson>(raw).is_ok());
    }
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn rename_preserves_raw_extensions_optional_fields_worlds_and_admission() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("srv");
        fs::create_dir(&dir).unwrap();
        let value = serde_json::json!({"id":"srv","name":"Old","core":"velocity","java":21,"mc_version":"3.4.0","jar":"proxy.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":true,"future":{"a":[1,2]},"warnings":["keep"],"auto_backup_days":3});
        fs::write(
            manager::meta_path(&dir),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        fs::write(dir.join("server.properties"), b"level-name=world\n").unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Default::default()
        };
        let pm = ProcessManager::default();
        let epoch = Arc::new(AtomicU64::new(0));
        let target = Arc::new(inspect(&settings, "srv").unwrap());
        let reservation = runtime::reserve(&pm, &settings, "srv", false)
            .await
            .unwrap();
        assert!(save(
            &pm,
            settings.clone(),
            target.clone(),
            "Blocked".into(),
            epoch.clone(),
            0
        )
        .await
        .is_err());
        drop(reservation);
        // A concurrent application update made after modal inspection survives.
        let mut updated = value.clone();
        updated["auto_backup_days"] = 9.into();
        fs::write(
            manager::meta_path(&dir),
            serde_json::to_vec(&updated).unwrap(),
        )
        .unwrap();
        save(
            &pm,
            settings.clone(),
            target.clone(),
            "Мир / proxy".into(),
            epoch.clone(),
            0,
        )
        .await
        .unwrap();
        let mut expected = updated;
        expected["name"] = "Мир / proxy".into();
        let actual: serde_json::Value =
            serde_json::from_slice(&fs::read(manager::meta_path(&dir)).unwrap()).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            fs::read(dir.join("server.properties")).unwrap(),
            b"level-name=world\n"
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        assert!(save(
            &pm,
            settings.clone(),
            target,
            "Late".into(),
            epoch.clone(),
            0
        )
        .await
        .is_err());
        let target = Arc::new(inspect(&settings, "srv").unwrap());
        epoch.store(1, Ordering::Release);
        assert!(
            save(&pm, settings.clone(), target, "Epoch".into(), epoch, 0)
                .await
                .is_err()
        );
        let target = Arc::new(inspect(&settings, "srv").unwrap());
        fs::rename(&dir, root.path().join("retired")).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(save(
            &pm,
            settings,
            target,
            "Retarget".into(),
            Arc::new(AtomicU64::new(0)),
            0
        )
        .await
        .is_err());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn display_name_inspection_rejects_links_ambiguous_metadata_and_mismatched_identity() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("srv");
        fs::create_dir(&dir).unwrap();
        let settings = Settings {
            servers_dir: root.path().to_string_lossy().into(),
            ..Default::default()
        };
        let value = serde_json::json!({"id":"other","name":"Old","core":"vanilla","java":21,"mc_version":"1.21.1","jar":"server.jar","min_ram":512,"max_ram":1024,"created_at":"fixture","is_proxy":false});
        fs::write(
            manager::meta_path(&dir),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert!(inspect(&settings, "srv").is_err());
        let mut valid = value.clone();
        valid["id"] = "srv".into();
        let duplicate = serde_json::to_string(&valid).unwrap().replace(
            "\"name\":\"Old\"",
            "\"name\":\"Old\",\"name\":\"Ambiguous\"",
        );
        assert!(serde_json::from_str::<serde_json::Value>(&duplicate).is_ok());
        fs::write(manager::meta_path(&dir), duplicate).unwrap();
        assert!(inspect(&settings, "srv").is_err());
        fs::remove_file(manager::meta_path(&dir)).unwrap();
        let outside = root.path().join("outside.json");
        fs::write(&outside, serde_json::to_vec(&value).unwrap()).unwrap();
        symlink(&outside, manager::meta_path(&dir)).unwrap();
        assert!(inspect(&settings, "srv").is_err());
        assert_eq!(
            fs::read(&outside).unwrap(),
            serde_json::to_vec(&value).unwrap()
        );
        symlink(&dir, root.path().join("alias")).unwrap();
        assert!(inspect(&settings, "alias").is_err());
        assert!(inspect(&settings, "../srv").is_err());
    }
}
