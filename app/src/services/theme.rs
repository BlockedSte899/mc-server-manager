//! Kanagawa Paper default plus preserved palettes. Invalid saved colors fall back per
//! field; invalid draft colors are rejected by Settings::validated instead.
use super::settings::{CustomTheme, Settings};
/// UI-only derived token; no new persisted theme/schema field.
pub const ZINC_CONTROL_BORDER: &str = "#7f8997";
pub const KANAGAWA_CONTROL_BORDER: &str = "#92968f";
pub const IDS: [&str; 8] = [
    "zinc",
    "dark",
    "kanagawa-paper",
    "catppuccin",
    "gruvbox",
    "tokyonight",
    "nord",
    "custom",
];
pub const PALETTES: [[&str; 10]; 7] = [
    [
        "#171b20", "#1e2329", "#272d35", "#303843", "#4e5a68", "#e4e8ee", "#adb8c5", "#b9c9c5",
        "#abc0c8", "#d1bbc8",
    ],
    [
        "#0b1220", "#111a2e", "#182338", "#22304a", "#2a3a58", "#e6edf7", "#8fa3bf", "#27c985",
        "#38bdf8", "#c084fc",
    ],
    [
        "#1f1f28", "#2a2a37", "#363646", "#3f3f4d", "#435965", "#dcd7ba", "#c8c093", "#8ea49e",
        "#c4b28a", "#938aa9",
    ],
    [
        "#11111b", "#1e1e2e", "#313244", "#45475a", "#585b70", "#cdd6f4", "#a6adc8", "#a6e3a1",
        "#89b4fa", "#f5c2e7",
    ],
    [
        "#1d2021", "#282828", "#32302f", "#3c3836", "#504945", "#ebdbb2", "#a89984", "#b8bb26",
        "#83a598", "#d3869b",
    ],
    [
        "#16161e", "#1f2335", "#24283b", "#2f334d", "#3b4261", "#c0caf5", "#888ba6", "#7aa2f7",
        "#7dcfff", "#bb9af7",
    ],
    [
        "#0f1b24", "#1d2a37", "#263544", "#31414f", "#3b4c59", "#eceff4", "#a5b4c2", "#88c0d0",
        "#81a1c1", "#b48ead",
    ],
];
// Hidden from new choices, but never silently rewrite an explicit saved choice.
pub const MIDNIGHT: [&str; 10] = [
    "#070b18", "#0d1430", "#16204a", "#22305f", "#33437a", "#eef2ff", "#93a3cf", "#27c985",
    "#60a5fa", "#c084fc",
];
pub fn supported(id: &str) -> bool {
    IDS.contains(&id) || id == "midnight"
}
pub fn normalize_hex(value: &str) -> Option<String> {
    let h = value.strip_prefix('#')?;
    if !matches!(h.len(), 3 | 6) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(if h.len() == 3 {
        format!(
            "#{}",
            h.chars()
                .flat_map(|c| [c, c])
                .collect::<String>()
                .to_lowercase()
        )
    } else {
        value.to_ascii_lowercase()
    })
}
pub fn custom_values(c: &CustomTheme) -> [&str; 10] {
    [
        &c.surface0,
        &c.surface1,
        &c.surface2,
        &c.surface3,
        &c.edge,
        &c.fg,
        &c.fg_dim,
        &c.brand,
        &c.accent,
        &c.magenta,
    ]
}
pub fn palette(settings: &Settings) -> [String; 10] {
    if settings.theme == "midnight" {
        return MIDNIGHT.map(String::from);
    }
    if settings.theme == "custom" {
        let c = settings.custom_theme.clone().unwrap_or_default();
        let values = custom_values(&c);
        return std::array::from_fn(|i| {
            normalize_hex(values[i]).unwrap_or_else(|| PALETTES[1][i].into())
        });
    }
    let index = IDS
        .iter()
        .position(|id| *id == settings.theme)
        .filter(|i| *i < 7)
        .unwrap_or(1);
    PALETTES[index].map(String::from)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palettes_and_fallback() {
        for (i, id) in IDS[..7].iter().enumerate() {
            let s = Settings {
                theme: (*id).into(),
                ..Settings::default()
            };
            assert_eq!(palette(&s), PALETTES[i].map(String::from));
        }
        let s = Settings {
            theme: "bad".into(),
            ..Settings::default()
        };
        assert_eq!(palette(&s), PALETTES[1].map(String::from));
        assert_eq!(normalize_hex("#AbC"), Some("#aabbcc".into()));
        for bad in ["#", "abc", "#12", "#ggg", "#12345678", "#ééé"] {
            assert!(normalize_hex(bad).is_none());
        }
        let s = Settings {
            theme: "custom".into(),
            custom_theme: Some(CustomTheme {
                brand: "bad".into(),
                ..CustomTheme::default()
            }),
            ..Settings::default()
        };
        assert_eq!(palette(&s)[7], PALETTES[1][7]);
        assert!(s.validated().is_err());
    }

    #[test]
    fn zinc_text_focus_and_semantic_accents_contrast_on_all_surfaces() {
        fn luminance(hex: &str) -> f64 {
            let rgb = u32::from_str_radix(&hex[1..], 16).unwrap();
            let linear = [rgb >> 16, rgb >> 8, rgb].map(|v| {
                let c = f64::from(v & 255) / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
        }
        let p = PALETTES[0];
        for surface in &p[..4] {
            for ink in &p[5..] {
                let (a, b) = (luminance(ink), luminance(surface));
                assert!(
                    (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                    "{ink}/{surface}"
                );
            }
            let (a, b) = (luminance(p[4]), luminance(surface));
            // Quiet decorative edge, not the keyboard-focus indicator.
            // Focus/semantic text uses accent, tested >=4.5 above.
            assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 1.5);
            let (a, b) = (luminance(ZINC_CONTROL_BORDER), luminance(surface));
            assert!(
                (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.,
                "control outline/{surface}"
            );
        }
        assert_eq!(&p[7..9], ["#b9c9c5", "#abc0c8"]); // Muted icon-compatible accents.
        for surface in &p[..4] {
            let rgb = u32::from_str_radix(&surface[1..], 16).unwrap();
            let channels = [rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255];
            assert!(
                channels.iter().max().unwrap() - channels.iter().min().unwrap() <= 20,
                "neutral charcoal, not teal surfaces"
            );
        }
    }

    #[test]
    fn new_default_and_legacy_explicit_choices_remain_distinct_without_disk_migration() {
        assert_eq!(Settings::default().theme, "kanagawa-paper");
        assert_eq!(palette(&Settings::default()), PALETTES[2].map(String::from));
        let missing: Settings = serde_json::from_str(r#"{"future":"keep"}"#).unwrap();
        assert_eq!(missing.theme, "dark", "old files without theme retain Dark");
        assert_eq!(missing.extra["future"], "keep");
        assert!(!IDS.contains(&"midnight"));
        for id in IDS.into_iter().chain(["midnight"]) {
            let bytes = format!(r#"{{"theme":"{id}","future":{{"keep":true}}}}"#);
            let s: Settings = serde_json::from_str(&bytes).unwrap();
            assert_eq!(s.theme, id);
            assert!(s.clone().validated().is_ok());
            let expected = if id == "midnight" {
                MIDNIGHT.map(String::from)
            } else {
                palette(&s)
            };
            assert_eq!(palette(&s), expected);
            let roundtrip: Settings =
                serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(roundtrip, s);
            assert_eq!(s.extra["future"]["keep"], true);
        }
    }
}
