//! Startup defaults only; never override an explicitly supplied environment.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

fn scale_default(explicit: Option<&OsStr>, percent: i64) -> Option<String> {
    if explicit.is_some() || percent == 100 {
        None
    } else {
        Some((percent.clamp(50, 300) as f64 / 100.0).to_string())
    }
}

fn xkb_default(
    explicit: Option<&OsStr>,
    appdir: Option<&OsStr>,
    compiled: Option<&str>,
    exists: impl Fn(&Path) -> bool,
) -> Option<OsString> {
    if explicit.is_some() {
        return None;
    }
    let bundled = appdir.map(|root| PathBuf::from(root).join("usr/share/X11/xkb"));
    bundled
        .filter(|path| exists(&path.join("rules/evdev")))
        .map(PathBuf::into_os_string)
        .or_else(|| compiled.map(OsString::from))
}

pub fn apply(percent: i64) {
    if let Some(value) = scale_default(std::env::var_os("SLINT_SCALE_FACTOR").as_deref(), percent) {
        std::env::set_var("SLINT_SCALE_FACTOR", value);
    }
    if let Some(value) = xkb_default(
        std::env::var_os("XKB_CONFIG_ROOT").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
        option_env!("MCSM_XKB_CONFIG_ROOT"),
        Path::is_file,
    ) {
        std::env::set_var("XKB_CONFIG_ROOT", value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_scale_including_empty_is_never_overridden() {
        for value in ["", "1.75", "not-ours-to-validate"] {
            assert_eq!(scale_default(Some(OsStr::new(value)), 200), None);
        }
        assert_eq!(scale_default(None, 100), None);
        assert_eq!(scale_default(None, 0).as_deref(), Some("0.5"));
        assert_eq!(scale_default(None, i64::MAX).as_deref(), Some("3"));
        assert_eq!(scale_default(None, 125).as_deref(), Some("1.25"));
    }

    #[test]
    fn xkb_explicit_then_appimage_then_nix_then_system() {
        let appdir = Some(OsStr::new("/image"));
        assert_eq!(
            xkb_default(Some(OsStr::new("")), appdir, Some("/nix/xkb"), |_| true),
            None
        );
        assert_eq!(
            xkb_default(None, appdir, Some("/nix/xkb"), |p| p
                == Path::new("/image/usr/share/X11/xkb/rules/evdev")),
            Some(OsString::from("/image/usr/share/X11/xkb"))
        );
        assert_eq!(
            xkb_default(None, appdir, Some("/nix/xkb"), |_| false),
            Some(OsString::from("/nix/xkb"))
        );
        assert_eq!(xkb_default(None, None, None, |_| false), None);
    }
}
