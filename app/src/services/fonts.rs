//! Stable preference IDs, never user-supplied native family names or paths.
//! Unknown saved strings survive unrelated saves; rendering falls back safely.
use serde::{Deserialize, Deserializer};

pub const UI_IDS: [&str; 3] = ["system", "dejavu", "monocraft"];
pub const CODE_IDS: [&str; 2] = ["dejavu", "monocraft"];
pub const MONOCRAFT_LICENSE: &str = include_str!("../../ui/fonts/Monocraft-OFL.txt");
pub const DEJAVU_LICENSE: &str = include_str!("../../ui/fonts/LICENSE");

pub fn default_ui() -> String {
    "system".into()
}
pub fn default_code() -> String {
    "dejavu".into()
}
pub fn ui_id(id: &str) -> &'static str {
    match id {
        "dejavu" => "dejavu",
        "monocraft" => "monocraft",
        _ => "system",
    }
}
pub fn code_id(id: &str) -> &'static str {
    if id == "monocraft" {
        "monocraft"
    } else {
        "dejavu"
    }
}
pub fn ui_family(id: &str) -> &'static str {
    match ui_id(id) {
        "dejavu" => "DejaVu Sans Mono",
        "monocraft" => "Monocraft",
        _ => "",
    }
}
pub fn code_family(id: &str) -> &'static str {
    if code_id(id) == "monocraft" {
        "Monocraft"
    } else {
        "DejaVu Sans Mono"
    }
}
pub fn deserialize_ui<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .map(String::from)
        .unwrap_or_else(default_ui))
}
pub fn deserialize_code<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .map(String::from)
        .unwrap_or_else(default_code))
}
pub fn licenses() -> String {
    format!("Monocraft 4.2.1 — Idrees Hassan — SIL OFL 1.1\n\n{MONOCRAFT_LICENSE}\n\nDejaVu Sans Mono 2.37 — Bitstream / DejaVu\n\n{DEJAVU_LICENSE}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::settings::Settings;

    #[test]
    fn defaults_unknown_ids_wrong_types_and_injection_do_not_reset_other_settings() {
        let defaults = Settings::default();
        assert_eq!(
            (defaults.ui_font.as_str(), defaults.code_font.as_str()),
            ("system", "dejavu")
        );
        for id in [
            "old-font-v1",
            "../../font.ttf",
            "Monocraft, evil",
            "x\nfamily",
            "",
        ] {
            let value = serde_json::json!({"servers_dir":"/fixture","ui_font":id,"code_font":id,"console_max_lines":7654,"extension":{"keep":true}});
            let s: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(ui_family(&s.ui_font), "");
            assert_eq!(code_family(&s.code_font), "DejaVu Sans Mono");
            let back: Settings = serde_json::from_str(
                &serde_json::to_string(&s.clone().validated().unwrap()).unwrap(),
            )
            .unwrap();
            assert_eq!(back.ui_font, id);
            assert_eq!(back.code_font, id);
            assert_eq!(back.console_max_lines, 7654);
            assert_eq!(back.extra["extension"]["keep"], true);
        }
        for invalid in [
            serde_json::json!(42),
            serde_json::json!(null),
            serde_json::json!({"family":"arbitrary"}),
        ] {
            let s:Settings=serde_json::from_value(serde_json::json!({"servers_dir":"/fixture","ui_font":invalid,"code_font":invalid,"max_ram_default":8192})).unwrap();
            assert_eq!(s.ui_font, "system");
            assert_eq!(s.code_font, "dejavu");
            assert_eq!(s.max_ram_default, 8192);
        }
        for ui in UI_IDS {
            for code in CODE_IDS {
                let s: Settings =
                    serde_json::from_value(serde_json::json!({"ui_font":ui,"code_font":code}))
                        .unwrap();
                assert_eq!(s.ui_font, ui);
                assert_eq!(s.code_font, code);
                assert_ne!(code_family(code), "");
            }
        }
    }

    #[test]
    fn unmodified_release_faces_and_license_are_embedded() {
        use sha2::{Digest, Sha256};
        for (bytes, expected) in [
            (
                &include_bytes!("../../ui/fonts/Monocraft.ttf")[..],
                "c3906e842d1b7e99947abcc5ae3c8b409abf8cefd1006cbba1890f1096e132f2",
            ),
            (
                &include_bytes!("../../ui/fonts/Monocraft-Bold.ttf")[..],
                "423961fc22c64ec000990ef1059281ee818ceaf544e6348bf37a06181a690f17",
            ),
        ] {
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected);
        }
        assert!(MONOCRAFT_LICENSE.contains("Copyright (c) 2022, Idrees Hassan"));
        assert!(MONOCRAFT_LICENSE.contains("SIL OPEN FONT LICENSE Version 1.1"));
        assert!(licenses().contains(DEJAVU_LICENSE));
    }
}
