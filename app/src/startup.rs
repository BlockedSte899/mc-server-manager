//! Startup defaults only; never override an explicitly supplied environment.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

fn backend_default(explicit: Option<&OsStr>, linux: bool) -> Option<&'static str> {
    if linux && explicit.is_none() {
        Some("winit-software")
    } else {
        None
    }
}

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
    // Called only by production run(), before any runtime/Slint initialization.
    // var_os distinguishes an absent value from empty and non-Unicode overrides.
    // Do not initialize/select a Slint platform here: headless tests own theirs.
    if let Some(value) = backend_default(
        std::env::var_os("SLINT_BACKEND").as_deref(),
        cfg!(target_os = "linux"),
    ) {
        std::env::set_var("SLINT_BACKEND", value);
    }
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
    fn backend_default_is_linux_only_and_only_when_absent() {
        assert_eq!(backend_default(None, true), Some("winit-software"));
        // Windows/macOS (and other targets) keep Slint's existing selection.
        assert_eq!(backend_default(None, false), None);
    }

    #[test]
    fn explicit_backend_including_empty_and_testing_is_never_overridden() {
        for linux in [false, true] {
            for value in [
                "",
                "winit-femtovg",
                "winit-software",
                "winit",
                "testing",
                "headless",
                "headless-software",
                "not-ours-to-validate",
            ] {
                assert_eq!(backend_default(Some(OsStr::new(value)), linux), None);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_backend_is_an_explicit_override() {
        use std::os::unix::ffi::OsStrExt;
        let explicit = OsStr::from_bytes(b"winit-\xff");
        assert_eq!(backend_default(Some(explicit), true), None);
        assert_eq!(backend_default(Some(explicit), false), None);
    }

    #[test]
    fn apply_wires_backend_presence_and_linux_gate_to_the_only_backend_write() {
        // Inspect production apply only, excluding these assertion strings.
        // This guards its real inputs, not merely the pure policy in isolation.
        let source = include_str!("startup.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let apply = production
            .split("pub fn apply(percent: i64)")
            .nth(1)
            .unwrap();
        let compact: String = apply
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(str::chars)
            .filter(|character| !character.is_whitespace())
            .collect();
        assert!(compact.starts_with(concat!(
            "{ifletSome(value)=backend_default(",
            "std::env::var_os(\"SLINT_BACKEND\").as_deref(),",
            "cfg!(target_os=\"linux\"),",
            "){std::env::set_var(\"SLINT_BACKEND\",value);}"
        )));
        assert_eq!(production.matches("set_var(\"SLINT_BACKEND\"").count(), 1);
    }

    #[test]
    fn production_startup_defaults_precede_runtime_and_window() {
        // Source-wiring guard, not a native renderer/GUI test. No environment
        // mutation: these policy tests may run alongside testing-backend tests.
        let source = include_str!("lib.rs");
        let run = source.split("pub fn run() {").nth(1).unwrap();
        let defaults = run.find("startup::apply(settings.ui_scale);").unwrap();
        assert!(defaults < run.find("tokio::runtime::Runtime::new()").unwrap());
        assert!(defaults < run.find("AppWindow::new()").unwrap());
        let main = include_str!("main.rs");
        assert!(main.contains("mc_server_manager_lib::run();"));
        for alias in [include_str!("legacy_main.rs"), include_str!("zinc_main.rs")] {
            assert!(alias.contains("\"brassmc\""));
            assert!(!alias.contains("SLINT_BACKEND"));
        }
    }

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
