//! Win/mac native tray. Created/dropped on Slint's existing UI thread.
//! Runtime validation on those OSes is separate from Linux build coverage.
use crate::tray_backend::{Callback, Event, Handle, ARGB};
use std::sync::{Mutex, Once};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
struct Route {
    icon: tray_icon::TrayIconId,
    open: tray_icon::menu::MenuId,
    quit: tray_icon::menu::MenuId,
    callback: Callback,
}
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);
static INIT: Once = Once::new();
struct Owned {
    icon: TrayIcon,
}
impl Handle for Owned {
    fn shutdown(&self) {
        let _ = self.icon.set_visible(false);
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        let mut route = ROUTE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if route.as_ref().is_some_and(|r| r.icon == *self.icon.id()) {
            *route = None;
        }
    }
}
pub(crate) fn start(lang: &str, callback: Callback) -> Result<Box<dyn Handle>, String> {
    INIT.call_once(|| {
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            let action = {
                let route = ROUTE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                route
                    .as_ref()
                    .filter(|r| event.id() == &r.icon)
                    .and_then(|r| match event {
                        TrayIconEvent::Click {
                            button: MouseButton::Left | MouseButton::Middle,
                            button_state: MouseButtonState::Up,
                            ..
                        } => Some(r.callback.clone()),
                        _ => None,
                    })
            };
            if let Some(cb) = action {
                cb(Event::Show);
            }
        }));
        MenuEvent::set_event_handler(Some(|event: MenuEvent| {
            let action = {
                let route = ROUTE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                route.as_ref().and_then(|r| {
                    if event.id == r.open {
                        Some((r.callback.clone(), Event::Show))
                    } else if event.id == r.quit {
                        Some((r.callback.clone(), Event::Quit))
                    } else {
                        None
                    }
                })
            };
            if let Some((cb, event)) = action {
                cb(event);
            }
        }));
    });
    let ru = lang == "ru";
    let menu = Menu::new();
    let open = MenuItem::new(
        if ru {
            "Открыть MC Server Manager"
        } else {
            "Open MC Server Manager"
        },
        true,
        None,
    );
    let quit = MenuItem::new(if ru { "Выход" } else { "Quit" }, true, None);
    menu.append(&open).map_err(|e| e.to_string())?;
    menu.append(&quit).map_err(|e| e.to_string())?;
    let rgba = ARGB
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[1], p[2], p[3], p[0]])
        .collect();
    let icon = TrayIconBuilder::new()
        .with_icon(Icon::from_rgba(rgba, 64, 64).map_err(|e| e.to_string())?)
        .with_menu(Box::new(menu))
        .with_tooltip("MC Server Manager")
        .build()
        .map_err(|e| e.to_string())?;
    *ROUTE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Route {
        icon: icon.id().clone(),
        open: open.id().clone(),
        quit: quit.id().clone(),
        callback: callback.clone(),
    });
    callback(Event::Ready(true));
    Ok(Box::new(Owned { icon }))
}
