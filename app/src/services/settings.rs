use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MODS_PAGE_SIZES: [usize; 4] = [10, 20, 40, 50];
pub const DEFAULT_MODS_PAGE_SIZE: usize = 20;
fn default_mods_page_size() -> usize {
    DEFAULT_MODS_PAGE_SIZE
}
fn deserialize_mods_page_size<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<usize, D::Error> {
    // Isolate an invalid additive preference; never discard the rest of an
    // existing settings object or rewrite it on load.
    Ok(serde_json::Value::deserialize(deserializer)?
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| MODS_PAGE_SIZES.contains(n))
        .unwrap_or(DEFAULT_MODS_PAGE_SIZE))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomTheme {
    pub surface0: String,
    pub surface1: String,
    pub surface2: String,
    pub surface3: String,
    pub edge: String,
    pub fg: String,
    pub fg_dim: String,
    pub brand: String,
    pub accent: String,
    pub magenta: String,
}

impl Default for CustomTheme {
    fn default() -> Self {
        Self {
            surface0: "#0b1220".into(),
            surface1: "#111a2e".into(),
            surface2: "#182338".into(),
            surface3: "#22304a".into(),
            edge: "#2a3a58".into(),
            fg: "#e6edf7".into(),
            fg_dim: "#8fa3bf".into(),
            brand: "#27c985".into(),
            accent: "#38bdf8".into(),
            magenta: "#c084fc".into(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub servers_dir: String,
    pub java_overrides: BTreeMap<u32, String>,
    pub curseforge_api_key: Option<String>,
    pub min_ram_default: i64,
    pub max_ram_default: i64,
    pub console_max_lines: usize,
    #[serde(
        default = "default_mods_page_size",
        deserialize_with = "deserialize_mods_page_size"
    )]
    pub mods_page_size: usize,
    pub ui_scale: i64,
    #[serde(default = "legacy_theme")]
    pub theme: String,
    #[serde(
        default = "crate::services::fonts::default_ui",
        deserialize_with = "crate::services::fonts::deserialize_ui"
    )]
    pub ui_font: String,
    #[serde(
        default = "crate::services::fonts::default_code",
        deserialize_with = "crate::services::fonts::deserialize_code"
    )]
    pub code_font: String,
    pub tray_enabled: bool,
    pub require_64px_server_icons: bool,
    pub lang: String,
    pub custom_theme: Option<CustomTheme>,
    pub notify_desktop: bool,
    pub notify_on_start: bool,
    pub notify_on_stop: bool,
    pub notify_on_crash: bool,
    pub notify_on_backup: bool,
    /// Preserve future/extension keys when an older app edits known settings.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

// Do not accidentally print the CurseForge token through a caller's debug log.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("servers_dir", &self.servers_dir)
            .field("theme", &self.theme)
            .field("lang", &self.lang)
            .finish_non_exhaustive()
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            servers_dir: crate::services::utils::paths::default_servers_dir()
                .to_string_lossy()
                .to_string(),
            java_overrides: BTreeMap::new(),
            curseforge_api_key: None,
            min_ram_default: 2048,
            max_ram_default: 4096,
            console_max_lines: 2000,
            mods_page_size: DEFAULT_MODS_PAGE_SIZE,
            ui_scale: 100,
            theme: "kanagawa-paper".to_string(),
            ui_font: crate::services::fonts::default_ui(),
            code_font: crate::services::fonts::default_code(),
            tray_enabled: true,
            require_64px_server_icons: true,
            lang: "en".to_string(),
            custom_theme: None,
            notify_desktop: true,
            notify_on_start: true,
            notify_on_stop: false,
            notify_on_crash: true,
            notify_on_backup: false,
            extra: BTreeMap::new(),
        }
    }
}

// Preserve the prior missing-field compatibility. Only new Settings use Paper;
// never overwrite an explicit saved choice or silently rewrite an old file.
fn legacy_theme() -> String {
    "dark".into()
}

impl Settings {
    pub fn load() -> Self {
        let path = crate::services::utils::paths::settings_file();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&crate::services::utils::paths::settings_file())
    }

    /// Write beside the destination and atomically replace it. A failed write
    /// never truncates an existing settings file. API tokens are mode 0600 on Unix.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        atomic_write(path, &json)
    }

    /// Validate the entire draft, including fields which are currently hidden
    /// by search. Never silently substitute defaults for malformed input.
    pub fn validated(mut self) -> Result<Self, String> {
        if !MODS_PAGE_SIZES.contains(&self.mods_page_size) {
            return Err("Choose 10, 20, 40 or 50 projects per page".into());
        }
        if self.servers_dir.trim().is_empty() || self.servers_dir.contains(['\0', '\n', '\r']) {
            return Err("Choose a valid servers directory".into());
        }
        self.servers_dir = self.servers_dir.trim().into();
        if self.min_ram_default < 128 || self.max_ram_default < self.min_ram_default {
            return Err("RAM must satisfy: minimum ≥ 128 MB, maximum ≥ minimum".into());
        }
        if !(50..=300).contains(&self.ui_scale) {
            return Err("UI scale must be between 50 and 300 percent".into());
        }
        if !["en", "ru"].contains(&self.lang.as_str()) {
            return Err("Choose English or Russian".into());
        }
        if !crate::services::theme::supported(&self.theme) {
            return Err("Choose a supported color palette".into());
        }
        if let Some(custom) = &mut self.custom_theme {
            for value in [
                &mut custom.surface0,
                &mut custom.surface1,
                &mut custom.surface2,
                &mut custom.surface3,
                &mut custom.edge,
                &mut custom.fg,
                &mut custom.fg_dim,
                &mut custom.brand,
                &mut custom.accent,
                &mut custom.magenta,
            ] {
                *value = crate::services::theme::normalize_hex(value)
                    .ok_or("Custom colors must be #RGB or #RRGGBB")?;
            }
        }
        for (major, path) in &mut self.java_overrides {
            if *major == 0
                || *major > 999
                || path.trim().is_empty()
                || path.contains(['\0', '\n', '\r'])
            {
                return Err(
                    "Java override requires a major version (1–999) and executable path".into(),
                );
            }
            *path = path.trim().into();
        }
        self.curseforge_api_key = self.curseforge_api_key.filter(|key| !key.is_empty());
        Ok(self)
    }

    pub fn servers_dir(&self) -> PathBuf {
        PathBuf::from(&self.servers_dir)
    }

    pub fn server_folder(&self, id: &str) -> PathBuf {
        self.servers_dir().join(id)
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_size_load_recovers_only_invalid_additive_field() {
        let base = serde_json::json!({
            "servers_dir":"/isolated-fixture",
            "min_ram_default":8192,"max_ram_default":16384,
            "console_max_lines":7654,"ui_scale":125,"lang":"ru","theme":"nord",
            "ui_font":"monocraft","code_font":"dejavu","tray_enabled":false,
            "require_64px_server_icons":false,
            "curseforge_api_key":"synthetic-only",
            "java_overrides":{"21":"/fixture/java"},
            "future_setting":{"nested":[1,"preserve",true]}
        });
        let original: Settings = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(original.mods_page_size, DEFAULT_MODS_PAGE_SIZE);
        for value in [
            serde_json::Value::Null,
            serde_json::json!(false),
            serde_json::json!(true),
            serde_json::json!("20"),
            serde_json::json!("invalid"),
            serde_json::json!([]),
            serde_json::json!({}),
            serde_json::json!(-1),
            serde_json::json!(0),
            serde_json::json!(1),
            serde_json::json!(19),
            serde_json::json!(21),
            serde_json::json!(49),
            serde_json::json!(51),
            serde_json::json!(100),
            serde_json::json!(u64::MAX),
            serde_json::json!(20.0),
            serde_json::json!(1e100),
        ] {
            let mut object = base.clone();
            object["mods_page_size"] = value.clone();
            let loaded: Settings = serde_json::from_str(&object.to_string()).unwrap();
            assert_eq!(
                loaded, original,
                "invalid field {value} must not erase any other field"
            );
            let roundtrip: Settings =
                serde_json::from_str(&serde_json::to_string(&loaded).unwrap()).unwrap();
            assert_eq!(roundtrip, original);
            assert_eq!(loaded.extra["future_setting"], base["future_setting"]);
        }
        for size in MODS_PAGE_SIZES {
            let mut object = base.clone();
            object["mods_page_size"] = serde_json::json!(size);
            let loaded: Settings = serde_json::from_value(object).unwrap();
            let mut expected = original.clone();
            expected.mods_page_size = size;
            assert_eq!(loaded, expected);
            assert!(loaded.validated().is_ok());
        }
        let mut unrelated_bad = base.clone();
        unrelated_bad["min_ram_default"] = serde_json::json!("not an integer");
        unrelated_bad["mods_page_size"] = serde_json::json!("invalid");
        assert!(
            serde_json::from_value::<Settings>(unrelated_bad).is_err(),
            "no blanket coercion of unrelated settings"
        );
        assert!(
            serde_json::from_str::<Settings>(r#"{"mods_page_size":10,"mods_page_size":20}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<Settings>(r#"{"mods_page_size":"#).is_err(),
            "truncated JSON is not a recoverable field value"
        );
    }
    #[test]
    fn legacy_defaults_and_validation() {
        let s: Settings =
            serde_json::from_str(r#"{"servers_dir":"/fixture", "console_max_lines":7654, "future_setting":{"enabled":true}}"#)
                .unwrap();
        assert_eq!(s.console_max_lines, 7654);
        assert_eq!(s.min_ram_default, 2048);
        assert_eq!(s.max_ram_default, 4096);
        assert_eq!(s.mods_page_size, 20);
        for size in [10, 20, 40, 50] {
            let mut valid = s.clone();
            valid.mods_page_size = size;
            assert!(valid.validated().is_ok());
        }
        for size in [0, 1, 19, 51, 100, usize::MAX] {
            let mut invalid = s.clone();
            invalid.mods_page_size = size;
            assert!(invalid.validated().is_err());
        }
        let round_trip = serde_json::to_value(&s).unwrap();
        assert_eq!(round_trip["future_setting"]["enabled"], true);
        assert!(s.clone().validated().is_ok());
        for (min, max) in [(127, 4096), (2048, 1024)] {
            let mut bad = s.clone();
            bad.min_ram_default = min;
            bad.max_ram_default = max;
            assert!(bad.validated().is_err());
        }
        let mut bad = s.clone();
        bad.ui_scale = 301;
        assert!(bad.validated().is_err());
        let mut bad = s.clone();
        bad.lang = "xx".into();
        assert!(bad.validated().is_err());
        let mut bad = s.clone();
        bad.theme = "xx".into();
        assert!(bad.validated().is_err());
        let mut bad = s;
        bad.java_overrides.insert(0, "java".into());
        assert!(bad.validated().is_err());
    }
    #[test]
    fn atomic_save_and_failure_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let s = Settings {
            servers_dir: "/fixture".into(),
            ..Settings::default()
        };
        s.save_to(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let back: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(s == back);
        assert!(s.save_to(&path.join("child")).is_err());
        let back: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(s == back);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
