//! Native adapter boundary. Ownership stays with the UI-thread controller.
use std::sync::Arc;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Ready(bool),
    Show,
    Quit,
    Failed,
}
pub(crate) type Callback = Arc<dyn Fn(Event) + Send + Sync>;
pub(crate) trait Handle {
    fn shutdown(&self);
}
pub(crate) trait Backend {
    fn start(&self, lang: &str, callback: Callback) -> Result<Box<dyn Handle>, String>;
}
pub(crate) struct Native;
impl Backend for Native {
    fn start(&self, lang: &str, callback: Callback) -> Result<Box<dyn Handle>, String> {
        #[cfg(target_os = "linux")]
        {
            crate::tray_ksni::start(lang, callback)
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            crate::tray_native::start(lang, callback)
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            let _ = (lang, callback);
            Err("Native tray unavailable".into())
        }
    }
}
pub(crate) const ARGB: &[u8; 64 * 64 * 4] = include_bytes!("../tray.argb");
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
pub(crate) fn rgba_icon() -> Vec<u8> {
    ARGB.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[1], p[2], p[3], p[0]])
        .collect()
}
#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_argb_network_byte_order_64_square() {
        assert_eq!(super::ARGB.len(), 64 * 64 * 4);
        assert!(super::ARGB.as_chunks::<4>().0.iter().any(|p| p[0] > 0));
        let png = image::load_from_memory(include_bytes!("../icons/tray.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!(png.dimensions(), (64, 64));
        assert_eq!(
            super::rgba_icon(),
            *png.as_raw(),
            "Windows straight-RGBA payload"
        );
        for (argb, rgba) in super::ARGB.as_chunks::<4>().0.iter().zip(png.pixels()) {
            assert_eq!(*argb, [rgba[3], rgba[0], rgba[1], rgba[2]]);
            if argb[0] == 0 {
                assert_eq!(*argb, [0, 0, 0, 0], "no white-matted transparent RGB");
            }
        }
        assert_eq!(&super::ARGB[..4], &[0, 0, 0, 0]);
    }
}
