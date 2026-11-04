//! Native and manager-legacy Velocity documents. Edits patch the original
//! value tree, never reconstruct unknown sections or silently migrate formats.
use super::{config, files};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};
pub const VELOCITY_FILE: &str = "velocity.toml";
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VelocityServer {
    pub address: String,
    pub enabled: bool,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct VelocityServers {
    pub servers: HashMap<String, VelocityServer>,
    pub try_servers: Vec<String>,
}
#[derive(Clone)]
pub struct VelocityConfig {
    pub bind: String,
    pub motd: String,
    pub show_max_players: i64,
    pub online_mode: bool,
    pub force_key_authentication: bool,
    pub prevent_client_proxy_connections: bool,
    pub player_info_forwarding_mode: String,
    pub forwarding_secret: String,
    pub servers: VelocityServers,
    pub forced_hosts: HashMap<String, String>,
}
impl Default for VelocityConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:25577".into(),
            motd: "&3A Velocity Proxy".into(),
            show_max_players: 500,
            online_mode: true,
            force_key_authentication: true,
            prevent_client_proxy_connections: false,
            player_info_forwarding_mode: "modern".into(),
            forwarding_secret: String::new(),
            servers: VelocityServers::default(),
            forced_hosts: HashMap::new(),
        }
    }
}
impl VelocityConfig {
    /// Defaults used by an existing native Velocity file, not by manager
    /// creation/legacy documents. Omitted forwarding is explicitly NONE.
    fn native_runtime_defaults() -> Self {
        Self {
            player_info_forwarding_mode: "none".into(),
            ..Self::default()
        }
    }
}
pub fn generate_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
#[derive(Clone)]
pub struct Document {
    pub config: VelocityConfig,
    pub native: bool,
    original: Option<Vec<u8>>,
    value: toml::Value,
    secret_path: Option<String>,
    secret_bytes: Option<Vec<u8>>,
}
fn invalid() -> String {
    "Invalid velocity.toml schema (configuration content redacted)".into()
}
fn string(v: &toml::Value, key: &str, default: &str) -> Result<String, String> {
    match v.get(key) {
        Some(t) => t.as_str().map(str::to_owned).ok_or_else(invalid),
        None => Ok(default.into()),
    }
}
fn boolean(v: &toml::Value, key: &str, default: bool) -> Result<bool, String> {
    match v.get(key) {
        Some(t) => t.as_bool().ok_or_else(invalid),
        None => Ok(default),
    }
}
fn strings(v: &toml::Value) -> Result<Vec<String>, String> {
    v.as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or_else(invalid))
        .collect()
}
pub fn address(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > 512 || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Invalid host:port address".into());
    }
    if s.parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.port() > 0)
    {
        return Ok(());
    }
    let (host, port) = s.rsplit_once(':').ok_or("Use host:port, or [IPv6]:port")?;
    if host.is_empty()
        || host.contains([':', '/', '\\', '[', ']'])
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        || port.parse::<u16>().map_or(true, |p| p == 0)
    {
        return Err("Invalid host:port address".into());
    }
    Ok(())
}
pub fn backend_key(s: &str) -> Result<(), String> {
    if s.is_empty() || s == "try" || s.len() > 256 || s.chars().any(char::is_control) {
        return Err("Invalid or reserved backend key".into());
    }
    Ok(())
}
impl Document {
    pub fn load(root: &Path) -> Result<Self, String> {
        let original = config::read(root, VELOCITY_FILE, 2 * 1024 * 1024)?;
        let text = std::str::from_utf8(original.as_deref().ok_or("velocity.toml was not found")?)
            .map_err(|_| invalid())?;
        // Never return parser Display: it includes source snippets and inline secrets.
        let value = text.parse::<toml::Value>().map_err(|_| invalid())?;
        let table = value.as_table().ok_or_else(invalid)?;
        let native_hint = table.keys().any(|k| {
            matches!(
                k.as_str(),
                "show-max-players"
                    | "online-mode"
                    | "force-key-authentication"
                    | "prevent-client-proxy-connections"
                    | "player-info-forwarding-mode"
                    | "forwarding-secret-file"
                    | "forced-hosts"
            )
        }) || value
            .get("servers")
            .and_then(toml::Value::as_table)
            .is_some_and(|t| t.iter().any(|(k, v)| k != "try" && v.is_str()));
        let legacy_hint = table.keys().any(|k| {
            matches!(
                k.as_str(),
                "show_max_players"
                    | "online_mode"
                    | "force_key_authentication"
                    | "prevent_client_proxy_connections"
                    | "player_info_forwarding_mode"
                    | "forwarding-secret"
                    | "forced_hosts"
            )
        }) || value
            .get("servers")
            .and_then(toml::Value::as_table)
            .is_some_and(|t| t.iter().any(|(k, v)| k != "try" && v.is_table()));
        if native_hint && legacy_hint {
            return Err(
                "Mixed native and manager-legacy Velocity schema; resolve format explicitly".into(),
            );
        }
        let native = native_hint || !legacy_hint;
        let key = |native_key: &'static str, legacy: &'static str| {
            if native {
                native_key
            } else {
                legacy
            }
        };
        let mut cfg = if native {
            VelocityConfig::native_runtime_defaults()
        } else {
            VelocityConfig::default()
        };
        cfg.bind = string(&value, "bind", &cfg.bind)?;
        cfg.motd = string(&value, "motd", &cfg.motd)?;
        cfg.show_max_players = match value.get(key("show-max-players", "show_max_players")) {
            Some(v) => v.as_integer().ok_or_else(invalid)?,
            None => 500,
        };
        cfg.online_mode = boolean(&value, key("online-mode", "online_mode"), true)?;
        cfg.force_key_authentication = boolean(
            &value,
            key("force-key-authentication", "force_key_authentication"),
            true,
        )?;
        cfg.prevent_client_proxy_connections = boolean(
            &value,
            key(
                "prevent-client-proxy-connections",
                "prevent_client_proxy_connections",
            ),
            false,
        )?;
        cfg.player_info_forwarding_mode = string(
            &value,
            key("player-info-forwarding-mode", "player_info_forwarding_mode"),
            &cfg.player_info_forwarding_mode,
        )?;
        if let Some(servers) = value.get("servers") {
            for (name, v) in servers.as_table().ok_or_else(invalid)? {
                if name == "try" {
                    cfg.servers.try_servers = strings(v)?;
                    continue;
                }
                backend_key(name)?;
                let srv = if native {
                    VelocityServer {
                        address: v.as_str().ok_or_else(invalid)?.into(),
                        enabled: true,
                    }
                } else {
                    VelocityServer {
                        address: string(v, "address", "")?,
                        enabled: boolean(v, "enabled", true)?,
                    }
                };
                address(&srv.address)?;
                cfg.servers.servers.insert(name.clone(), srv);
            }
        }
        if !native {
            if let Some(t) = value.get("try") {
                cfg.servers.try_servers = strings(t)?;
            }
        }
        let forced = value.get(key("forced-hosts", "forced_hosts"));
        if let Some(forced) = forced {
            for (host, v) in forced.as_table().ok_or_else(invalid)? {
                let entries = if native {
                    strings(v)?
                } else {
                    vec![v.as_str().ok_or_else(invalid)?.into()]
                };
                if let Some(name) = entries.first() {
                    cfg.forced_hosts.insert(host.clone(), name.clone());
                }
            }
        }
        let secret_path = if native {
            Some(string(
                &value,
                "forwarding-secret-file",
                "forwarding.secret",
            )?)
        } else {
            None
        };
        let secret_bytes = if let Some(path) = &secret_path {
            if path.is_empty() {
                return Err("Invalid forwarding secret path".into());
            }
            config::read(root, path, 4096)?
        } else {
            None
        };
        cfg.forwarding_secret = if native {
            std::str::from_utf8(secret_bytes.as_deref().unwrap_or_default())
                .map_err(|_| "Invalid forwarding secret encoding")?
                .trim_end_matches(['\r', '\n'])
                .into()
        } else {
            string(&value, "forwarding-secret", "")?
        };
        let out = Self {
            config: cfg,
            native,
            original,
            value,
            secret_path,
            secret_bytes,
        };
        out.validate(&out.config)?;
        Ok(out)
    }
    pub fn validate(&self, c: &VelocityConfig) -> Result<(), String> {
        address(&c.bind)?;
        if !(0..=i32::MAX as i64).contains(&c.show_max_players) {
            return Err("Invalid displayed maximum players".into());
        }
        if !["none", "legacy", "bungeeguard", "modern"]
            .contains(&c.player_info_forwarding_mode.as_str())
        {
            return Err("Invalid forwarding mode".into());
        }
        if c.forwarding_secret.len() > 4096 || c.forwarding_secret.contains(['\r', '\n', '\0']) {
            return Err("Invalid forwarding secret length or line breaks".into());
        }
        if c.player_info_forwarding_mode == "modern"
            && c.forwarding_secret.is_empty()
            && (self.original.is_none()
                || self.config.player_info_forwarding_mode != "modern"
                || !self.config.forwarding_secret.is_empty())
        {
            return Err(
                "Modern forwarding needs a secret before saving; generate or enter one explicitly"
                    .into(),
            );
        }
        if c.motd.len() > 16384 {
            return Err("MOTD exceeds size limit".into());
        }
        for (key, srv) in &c.servers.servers {
            backend_key(key)?;
            address(&srv.address)?;
            if self.native && !srv.enabled {
                return Err("Native Velocity has no enabled flag; toggle is unavailable".into());
            }
        }
        let present = |name: &str| c.servers.servers.get(name).is_some_and(|s| s.enabled);
        if c.servers.try_servers.iter().any(|n| !present(n)) {
            return Err("Backend is referenced by servers.try; update references before removing or disabling".into());
        }
        let forced = self.value.get(if self.native {
            "forced-hosts"
        } else {
            "forced_hosts"
        });
        if let Some(forced) = forced {
            for v in forced.as_table().ok_or_else(invalid)?.values() {
                let names = if self.native {
                    strings(v)?
                } else {
                    vec![v.as_str().ok_or_else(invalid)?.into()]
                };
                if names.iter().any(|n| !present(n)) {
                    return Err("Backend is referenced by forced hosts; update references before removing or disabling".into());
                }
            }
        }
        Ok(())
    }
    fn patched(&self, c: &VelocityConfig) -> Result<Vec<u8>, String> {
        self.validate(c)?;
        let mut doc = self.value.clone();
        let root = doc.as_table_mut().ok_or_else(invalid)?;
        let key = |native: &str, legacy: &str| {
            if self.native {
                native.to_owned()
            } else {
                legacy.to_owned()
            }
        };
        let creating = self.original.is_none();
        if creating || c.bind != self.config.bind {
            root.insert("bind".into(), c.bind.clone().into());
        }
        if creating || c.motd != self.config.motd {
            root.insert("motd".into(), c.motd.clone().into());
        }
        if creating || c.show_max_players != self.config.show_max_players {
            root.insert(
                key("show-max-players", "show_max_players"),
                c.show_max_players.into(),
            );
        }
        for (n, l, b, original) in [
            (
                "online-mode",
                "online_mode",
                c.online_mode,
                self.config.online_mode,
            ),
            (
                "force-key-authentication",
                "force_key_authentication",
                c.force_key_authentication,
                self.config.force_key_authentication,
            ),
            (
                "prevent-client-proxy-connections",
                "prevent_client_proxy_connections",
                c.prevent_client_proxy_connections,
                self.config.prevent_client_proxy_connections,
            ),
        ] {
            if creating || b != original {
                root.insert(key(n, l), b.into());
            }
        }
        if creating || c.player_info_forwarding_mode != self.config.player_info_forwarding_mode {
            root.insert(
                key("player-info-forwarding-mode", "player_info_forwarding_mode"),
                c.player_info_forwarding_mode.clone().into(),
            );
        }
        if !self.native && (creating || c.forwarding_secret != self.config.forwarding_secret) {
            root.insert(
                "forwarding-secret".into(),
                c.forwarding_secret.clone().into(),
            );
        }
        if creating || c.servers != self.config.servers {
            let top_try = !self.native && root.contains_key("try");
            let servers = root
                .entry("servers")
                .or_insert_with(|| toml::Value::Table(Default::default()))
                .as_table_mut()
                .ok_or_else(invalid)?;
            servers.retain(|k, _| k == "try" || c.servers.servers.contains_key(k));
            for (name, srv) in &c.servers.servers {
                if self.native {
                    if creating
                        || self
                            .config
                            .servers
                            .servers
                            .get(name)
                            .is_none_or(|old| old.address != srv.address)
                    {
                        servers.insert(name.clone(), srv.address.clone().into());
                    }
                } else {
                    let t = servers
                        .entry(name.clone())
                        .or_insert_with(|| toml::Value::Table(Default::default()))
                        .as_table_mut()
                        .ok_or_else(invalid)?;
                    let old = self.config.servers.servers.get(name);
                    if creating || old.is_none_or(|old| old.address != srv.address) {
                        t.insert("address".into(), srv.address.clone().into());
                    }
                    if creating || old.is_none_or(|old| old.enabled != srv.enabled) {
                        t.insert("enabled".into(), srv.enabled.into());
                    }
                }
            }
            let try_value = toml::Value::Array(
                c.servers
                    .try_servers
                    .iter()
                    .cloned()
                    .map(toml::Value::String)
                    .collect(),
            );
            let changed_try = creating || c.servers.try_servers != self.config.servers.try_servers;
            if changed_try
                && !top_try
                && (!c.servers.try_servers.is_empty() || servers.contains_key("try"))
            {
                servers.insert("try".into(), try_value.clone());
            }
            if changed_try && top_try {
                root.insert("try".into(), try_value);
            }
        }
        if !self.native
            && (creating || c.forced_hosts != self.config.forced_hosts)
            && (root.contains_key("forced_hosts") || !c.forced_hosts.is_empty())
        {
            root.insert(
                "forced_hosts".into(),
                toml::Value::Table(
                    c.forced_hosts
                        .iter()
                        .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
                        .collect(),
                ),
            );
        }
        // Keep original try placement, including legacy top-level try.
        toml::to_string_pretty(&doc)
            .map(String::into_bytes)
            .map_err(|_| invalid())
    }
    pub fn save(&self, root: &Path, c: &VelocityConfig) -> Result<Self, String> {
        self.save_with(root, c, || Ok(()))
    }
    fn save_with(
        &self,
        root: &Path,
        c: &VelocityConfig,
        before_second: impl FnOnce() -> Result<(), String>,
    ) -> Result<Self, String> {
        let bytes = self.patched(c)?;
        let toml_stage = config::stage(root, VELOCITY_FILE, &bytes)?;
        let secret_changed = self.native && c.forwarding_secret != self.config.forwarding_secret;
        let secret_stage = if secret_changed {
            Some(config::stage(
                root,
                self.secret_path.as_deref().ok_or_else(invalid)?,
                c.forwarding_secret.as_bytes(),
            )?)
        } else {
            None
        };
        if config::read(root, VELOCITY_FILE, 2 * 1024 * 1024)? != self.original {
            return Err("Velocity configuration changed externally; reload".into());
        }
        if let Some(path) = &self.secret_path {
            if config::read(root, path, 4096)? != self.secret_bytes {
                return Err("Forwarding secret changed externally; reload".into());
            }
        }
        // Prepare rollback BEFORE publication. No path containing secret contents
        // or parser context is ever included in the returned error.
        let rollback = if secret_changed {
            self.secret_bytes
                .as_ref()
                .map(|b| {
                    config::stage(
                        root,
                        self.secret_path.as_deref().unwrap_or("forwarding.secret"),
                        b,
                    )
                })
                .transpose()?
        } else {
            None
        };
        let secret_dest = self
            .secret_path
            .as_ref()
            .map(|p| files::resolve(root, p))
            .transpose()?;
        if let Some(secret_stage) = secret_stage {
            secret_stage
                .persist(secret_dest.as_ref().ok_or_else(invalid)?)
                .map_err(|_| "Cannot save forwarding secret")?;
        }
        let result = before_second().and_then(|()| {
            toml_stage
                .persist(root.join(VELOCITY_FILE))
                .map(|_| ())
                .map_err(|_| "Cannot save velocity.toml".into())
        });
        if let Err(e) = result {
            if secret_changed {
                let dest = secret_dest.ok_or_else(invalid)?;
                if let Some(rollback) = rollback {
                    rollback.persist(dest).map_err(|_|"Velocity save failed and secret rollback failed; inspect filesystem permissions")?;
                } else {
                    std::fs::remove_file(dest)
                        .map_err(|_| "Velocity save failed and secret rollback failed")?;
                }
            }
            return Err(e);
        }
        Self::load(root)
    }
}
pub fn read(dir: &Path) -> Result<VelocityConfig, String> {
    Ok(Document::load(dir)?.config)
}
/// Compatibility for create_server and legacy callers; existing documents are
/// patched in place semantically. New manager files remain legacy until 5e.
pub fn write(dir: &Path, cfg: &VelocityConfig) -> Result<(), String> {
    if config::read(dir, VELOCITY_FILE, 2 * 1024 * 1024)?.is_some() {
        Document::load(dir)?.save(dir, cfg)?;
        return Ok(());
    }
    let doc = Document {
        config: VelocityConfig::default(),
        native: false,
        original: None,
        value: toml::Value::Table(Default::default()),
        secret_path: None,
        secret_bytes: None,
    };
    let bytes = doc.patched(cfg)?;
    config::replace(dir, VELOCITY_FILE, &None, &bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    const NATIVE:&str="config-version=\"2.7\"\nbind=\"[::]:25577\"\nonline-mode=true\nforwarding-secret-file=\"forwarding.secret\"\n[servers]\nlobby=\"127.0.0.1:25565\"\ntry=[\"lobby\"]\n[forced-hosts]\n\"foo.example\"=[\"lobby\"]\n[advanced]\nunknown=42\n";
    fn fixture(s: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(VELOCITY_FILE), s).unwrap();
        std::fs::write(d.path().join("forwarding.secret"), "fixture-only").unwrap();
        d
    }
    #[test]
    fn native_preserves_unknown_types_references_and_no_random_read() {
        let d = fixture(NATIVE);
        let s = Document::load(d.path()).unwrap();
        assert!(s.native);
        assert_eq!(s.config.forwarding_secret, "fixture-only");
        let mut c = s.config.clone();
        c.motd = "😀\"quoted".into();
        c.servers.servers.insert(
            "Юникод\"".into(),
            VelocityServer {
                address: "localhost:25566".into(),
                enabled: true,
            },
        );
        s.save(d.path(), &c).unwrap();
        let next = Document::load(d.path()).unwrap();
        assert_eq!(next.value["advanced"]["unknown"].as_integer(), Some(42));
        assert_eq!(
            next.value["forced-hosts"]["foo.example"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(next.value.get("online_mode").is_none());
        assert!(next.value["servers"]["lobby"].is_str());
        assert_eq!(next.config.forwarding_secret, "fixture-only");
        c.servers.servers.remove("lobby");
        assert!(next.validate(&c).is_err());
    }
    #[test]
    fn legacy_preserves_style_and_extensions() {
        let d=fixture("bind='0.0.0.0:25577'\nonline_mode=false\nforwarding-secret='legacy'\n[servers.lobby]\naddress='localhost:25565'\nenabled=true\nunknown='keep'\n[query]\nport=25577\n");
        let s = Document::load(d.path()).unwrap();
        assert!(!s.native);
        let mut c = s.config.clone();
        c.servers.servers.get_mut("lobby").unwrap().enabled = false;
        s.save(d.path(), &c).unwrap();
        let n = Document::load(d.path()).unwrap();
        assert_eq!(
            n.value["servers"]["lobby"]["unknown"].as_str(),
            Some("keep")
        );
        assert_eq!(n.config.forwarding_secret, "legacy");
        assert!(!n.config.servers.servers["lobby"].enabled);
    }
    #[test]
    fn secret_two_file_rollback_conflicts_and_draft_only() {
        let d = fixture(NATIVE);
        let s = Document::load(d.path()).unwrap();
        let before = std::fs::read(d.path().join(VELOCITY_FILE)).unwrap();
        let mut c = s.config.clone();
        c.forwarding_secret = generate_secret();
        assert_eq!(
            std::fs::read_to_string(d.path().join("forwarding.secret")).unwrap(),
            "fixture-only"
        );
        assert!(s
            .save_with(d.path(), &c, || Err("injected disk failure".into()))
            .is_err());
        assert_eq!(std::fs::read(d.path().join(VELOCITY_FILE)).unwrap(), before);
        assert_eq!(
            std::fs::read_to_string(d.path().join("forwarding.secret")).unwrap(),
            "fixture-only"
        );
        s.save(d.path(), &c).unwrap();
        assert!(s.save(d.path(), &c).is_err());
        let n = Document::load(d.path()).unwrap();
        std::fs::write(d.path().join("forwarding.secret"), "external").unwrap();
        assert!(n.save(d.path(), &c).is_err());
    }
    #[test]
    fn invalid_schema_address_and_redacted_error() {
        for s in [
            "online-mode='SECRET'",
            "show-max-players='SECRET'",
            "forwarding-secret='SECRET'\ninvalid=?",
            "[servers]\na=42",
        ] {
            let d = fixture(s);
            let err = Document::load(d.path()).err().unwrap();
            assert!(!err.contains("SECRET"));
        }
        for s in ["localhost:0", "../host:25565", "::1:25565", "host\n:1"] {
            assert!(address(s).is_err());
        }
        assert!(backend_key("try").is_err());
        assert!(address("[::1]:25565").is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn secret_path_escape_symlinks_and_permissions() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let d = fixture(&NATIVE.replace("forwarding.secret", "../outside"));
        assert!(Document::load(d.path()).is_err());
        std::fs::write(d.path().join(VELOCITY_FILE), NATIVE).unwrap();
        std::fs::remove_file(d.path().join("forwarding.secret")).unwrap();
        let other = tempfile::NamedTempFile::new().unwrap();
        symlink(other.path(), d.path().join("forwarding.secret")).unwrap();
        assert!(Document::load(d.path()).is_err());
        std::fs::remove_file(d.path().join("forwarding.secret")).unwrap();
        let s = Document::load(d.path()).unwrap();
        assert!(s.config.forwarding_secret.is_empty());
        let mut c = s.config.clone();
        c.forwarding_secret = generate_secret();
        s.save(d.path(), &c).unwrap();
        assert_eq!(
            std::fs::metadata(d.path().join("forwarding.secret"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    #[test]
    fn minimal_native_motd_edit_preserves_absent_settings_and_does_not_create_secret() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(VELOCITY_FILE);
        let source="config-version='2.7'\nbind='0.0.0.0:25577'\nmotd='Original'\nfuture-root=['keep',42]\n[query]\nenabled=false\n[advanced]\nfuture={level=1}\n";
        std::fs::write(&path, source).unwrap();
        let original: toml::Value = source.parse().unwrap();
        let document = Document::load(d.path()).unwrap();
        assert!(document.native);
        assert_eq!(document.config.player_info_forwarding_mode, "none");
        assert!(document.config.forwarding_secret.is_empty());
        let mut edited = document.config.clone();
        edited.motd = "Changed".into();
        let saved = document.save(d.path(), &edited).unwrap();
        let mut expected = original;
        expected["motd"] = "Changed".into();
        assert_eq!(saved.value, expected);
        assert_eq!(saved.config.player_info_forwarding_mode, "none");
        assert!(!d.path().join("forwarding.secret").exists());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        // A second unrelated edit uses the new serialized baseline, still no
        // absent flags/mode/servers/try/secret-file settings materialized.
        edited.show_max_players = 42;
        let saved = saved.save(d.path(), &edited).unwrap();
        expected
            .as_table_mut()
            .unwrap()
            .insert("show-max-players".into(), 42.into());
        assert_eq!(saved.value, expected);
    }
    #[test]
    fn enabling_modern_requires_explicit_secret_without_rotating_existing_missing_secret() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(VELOCITY_FILE);
        let source = "config-version='2.7'\nbind='[::]:25577'\nmotd='Original'\n";
        std::fs::write(&path, source).unwrap();
        let document = Document::load(d.path()).unwrap();
        let mut edited = document.config.clone();
        edited.player_info_forwarding_mode = "modern".into();
        assert!(document
            .save(d.path(), &edited)
            .err()
            .unwrap()
            .contains("Modern forwarding needs a secret"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert!(!d.path().join("forwarding.secret").exists());
        edited.forwarding_secret = "explicit-fixture-only".into();
        let saved = document.save(d.path(), &edited).unwrap();
        let mut expected: toml::Value = source.parse().unwrap();
        expected
            .as_table_mut()
            .unwrap()
            .insert("player-info-forwarding-mode".into(), "modern".into());
        assert_eq!(saved.value, expected);
        assert_eq!(
            std::fs::read_to_string(d.path().join("forwarding.secret")).unwrap(),
            "explicit-fixture-only"
        );
        let other = tempfile::tempdir().unwrap();
        let source = format!("{source}player-info-forwarding-mode='modern'\n");
        std::fs::write(other.path().join(VELOCITY_FILE), &source).unwrap();
        let document = Document::load(other.path()).unwrap();
        assert!(document.config.forwarding_secret.is_empty());
        let mut edited = document.config.clone();
        edited.motd = "Keep existing policy".into();
        let saved = document.save(other.path(), &edited).unwrap();
        let mut expected: toml::Value = source.parse().unwrap();
        expected["motd"] = "Keep existing policy".into();
        assert_eq!(saved.value, expected);
        assert!(!other.path().join("forwarding.secret").exists());
    }
    #[test]
    fn sparse_legacy_patch_keeps_omissions_while_manager_creation_keeps_explicit_defaults() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(VELOCITY_FILE);
        let source="bind='0.0.0.0:25577'\nmotd='Original'\nonline_mode=false\nforwarding-secret='fixture-inline'\n[servers.lobby]\naddress='localhost:25565'\nfuture='keep'\n";
        std::fs::write(&path, source).unwrap();
        let document = Document::load(d.path()).unwrap();
        assert!(!document.native);
        assert_eq!(document.config.player_info_forwarding_mode, "modern");
        let mut edited = document.config.clone();
        edited.motd = "Changed".into();
        let saved = document.save(d.path(), &edited).unwrap();
        let mut expected: toml::Value = source.parse().unwrap();
        expected["motd"] = "Changed".into();
        assert_eq!(saved.value, expected);
        edited.servers.servers.get_mut("lobby").unwrap().address = "localhost:25566".into();
        let saved = saved.save(d.path(), &edited).unwrap();
        expected["servers"]["lobby"]["address"] = "localhost:25566".into();
        assert_eq!(
            saved.value, expected,
            "unchanged absent enabled must not be inserted"
        );
        let new = tempfile::tempdir().unwrap();
        let config = VelocityConfig {
            forwarding_secret: "created-fixture-only".into(),
            ..Default::default()
        };
        write(new.path(), &config).unwrap();
        let created = Document::load(new.path()).unwrap();
        assert!(!created.native);
        assert_eq!(
            created.value["player_info_forwarding_mode"].as_str(),
            Some("modern")
        );
        assert_eq!(created.config.forwarding_secret, "created-fixture-only");
        assert!(created.value.get("player-info-forwarding-mode").is_none());
    }
}
