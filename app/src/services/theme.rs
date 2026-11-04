//! Exact palettes from src/lib/themes.ts. Invalid saved colors fall back per
//! field; invalid draft colors are rejected by Settings::validated instead.
use super::settings::{CustomTheme, Settings};
pub const IDS: [&str; 8] = [
    "dark",
    "midnight",
    "kanagawa-paper",
    "catppuccin",
    "gruvbox",
    "tokyonight",
    "nord",
    "custom",
];
pub const PALETTES: [[&str; 10]; 7] = [
    [
        "#0b1220", "#111a2e", "#182338", "#22304a", "#2a3a58", "#e6edf7", "#8fa3bf", "#27c985",
        "#38bdf8", "#c084fc",
    ],
    [
        "#070b18", "#0d1430", "#16204a", "#22305f", "#33437a", "#eef2ff", "#93a3cf", "#27c985",
        "#60a5fa", "#c084fc",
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
    if settings.theme == "custom" {
        let c = settings.custom_theme.clone().unwrap_or_default();
        let values = custom_values(&c);
        return std::array::from_fn(|i| {
            normalize_hex(values[i]).unwrap_or_else(|| PALETTES[0][i].into())
        });
    }
    let index = IDS
        .iter()
        .position(|id| *id == settings.theme)
        .filter(|i| *i < 7)
        .unwrap_or(0);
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
        assert_eq!(palette(&s), PALETTES[0].map(String::from));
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
        assert_eq!(palette(&s)[7], PALETTES[0][7]);
        assert!(s.validated().is_err());
    }
}
