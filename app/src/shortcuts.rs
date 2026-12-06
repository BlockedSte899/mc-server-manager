//! Window-local physical Ctrl/Cmd positions, merged with Files' sole native
//! event filter. Dispatch through Slint focus/modals, never call model actions.
use slint::winit_030::winit::{
    event::{ElementState, WindowEvent},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
};
use std::collections::HashMap;
#[derive(Default)]
pub struct PhysicalShortcuts {
    modifiers: ModifiersState,
    pressed: HashMap<KeyCode, &'static str>,
}
impl PhysicalShortcuts {
    fn reset(&mut self) -> Vec<&'static str> {
        self.modifiers = ModifiersState::empty();
        self.pressed.drain().map(|(_, t)| t).collect()
    }
    fn key(&mut self, code: KeyCode, down: bool) -> Option<&'static str> {
        if !down {
            return self.pressed.remove(&code);
        }
        if self.modifiers.alt_key() || !(self.modifiers.control_key() || self.modifiers.super_key())
        {
            return None;
        }
        let text = match code {
            KeyCode::KeyZ => "z",
            KeyCode::KeyY => "y",
            KeyCode::KeyS => "s",
            KeyCode::KeyA => "a",
            KeyCode::KeyC => "c",
            KeyCode::KeyV => "v",
            KeyCode::KeyX => "x",
            _ => return None,
        };
        self.pressed.insert(code, text);
        Some(text)
    }
    pub fn handle(&mut self, window: &slint::Window, event: &WindowEvent) -> bool {
        use slint::platform::WindowEvent as S;
        match event {
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Focused(false) => {
                for text in self.reset() {
                    window.dispatch_event(S::KeyReleased { text: text.into() });
                }
            }
            // Keep pinned backend semantics: focus-acquisition synthetic letter
            // presses must never invoke actions (modifier events still pass).
            WindowEvent::KeyboardInput {
                is_synthetic: true, ..
            } => {}
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if let Some(text) = self.key(code, event.state == ElementState::Pressed) {
                        window.dispatch_event(if event.state == ElementState::Released {
                            S::KeyReleased { text: text.into() }
                        } else if event.repeat {
                            S::KeyPressRepeated { text: text.into() }
                        } else {
                            S::KeyPressed { text: text.into() }
                        });
                        return true;
                    }
                }
            }
            _ => {}
        }
        false
    }
}
/// Presentation host only; production merges handle() with the existing drop
/// filter instead of installing a second callback and silently losing drops.
pub fn install_for_gallery(window: &slint::Window) {
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    let mut filter = PhysicalShortcuts::default();
    window.on_winit_window_event(move |window, event| {
        if filter.handle(window, event) {
            EventResult::PreventDefault
        } else {
            EventResult::Propagate
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positions_modifiers_release_and_altgr() {
        let mut f = PhysicalShortcuts::default();
        assert_eq!(f.key(KeyCode::KeyZ, true), None);
        f.modifiers = ModifiersState::CONTROL;
        assert_eq!(f.key(KeyCode::KeyZ, true), Some("z"));
        assert_eq!(f.key(KeyCode::KeyZ, true), Some("z"));
        f.modifiers = ModifiersState::empty();
        assert_eq!(f.key(KeyCode::KeyZ, false), Some("z"));
        assert_eq!(f.key(KeyCode::KeyZ, false), None);
        f.modifiers = ModifiersState::CONTROL | ModifiersState::ALT;
        assert_eq!(f.key(KeyCode::KeyS, true), None);
        f.modifiers = ModifiersState::SUPER;
        for (code, text) in [
            (KeyCode::KeyA, "a"),
            (KeyCode::KeyC, "c"),
            (KeyCode::KeyV, "v"),
            (KeyCode::KeyX, "x"),
            (KeyCode::KeyY, "y"),
            (KeyCode::KeyS, "s"),
        ] {
            assert_eq!(f.key(code, true), Some(text));
            assert_eq!(f.key(code, false), Some(text));
        }
        assert_eq!(f.key(KeyCode::Enter, true), None);
        f.modifiers = ModifiersState::CONTROL;
        assert_eq!(f.key(KeyCode::KeyS, true), Some("s"));
        assert_eq!(f.reset(), vec!["s"]);
        assert_eq!(f.key(KeyCode::KeyS, false), None);
        assert_eq!(f.key(KeyCode::KeyS, true), None);
    }
}
