use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    pub ui_scale: i64,
    pub theme: String,
    pub tray_enabled: bool,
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
            ui_scale: 100,
            theme: "dark".to_string(),
            tray_enabled: true,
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
        if !crate::services::theme::IDS.contains(&self.theme.as_str()) {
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
    fn legacy_defaults_and_validation() {
        let s: Settings =
            serde_json::from_str(r#"{"servers_dir":"/fixture", "console_max_lines":7654, "future_setting":{"enabled":true}}"#)
                .unwrap();
        assert_eq!(s.console_max_lines, 7654);
        assert_eq!(s.min_ram_default, 2048);
        assert_eq!(s.max_ram_default, 4096);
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
