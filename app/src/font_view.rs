//! Apply only before the first show. Save/Discard preview samples, never reshape
//! a live editor/console selection or reinterpret its cached widths/scroll.
use crate::{services::fonts, AppWindow, Typography};
use slint::ComponentHandle;

pub fn apply_startup(app: &AppWindow, ui: &str, code: &str) -> bool {
    let t = app.global::<Typography>();
    if t.get_initialized() || app.window().is_visible() {
        return false;
    }
    t.set_ui_id(fonts::ui_id(ui).into());
    t.set_code_id(fonts::code_id(code).into());
    t.set_ui_family(fonts::ui_family(ui).into());
    t.set_code_family(fonts::code_family(code).into());
    t.set_initialized(true);
    true
}
