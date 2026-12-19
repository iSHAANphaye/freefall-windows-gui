//! System tray icon, menu, and instant popover toggle.

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

use crate::windows;

pub fn setup_tray(app: &AppHandle) -> Result<(), String> {
    let open = MenuItemBuilder::with_id("open", "Open Freefall").build(app).map_err(|e| e.to_string())?;
    let settings = MenuItemBuilder::with_id("settings", "Settings...").build(app).map_err(|e| e.to_string())?;
    let onboarding = MenuItemBuilder::with_id("onboarding", "Setup Wizard...").build(app).map_err(|e| e.to_string())?;
    let quit = MenuItemBuilder::with_id("quit", "Quit").build(app).map_err(|e| e.to_string())?;
    let menu = MenuBuilder::new(app)
        .items(&[&open, &settings, &onboarding, &quit])
        .build()
        .map_err(|e| e.to_string())?;

    let mut builder = TrayIconBuilder::with_id("freefall-tray")
        .tooltip("Freefall")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => windows::toggle_popover(app),
            "settings" => {
                let _ = windows::open_settings(app, None);
            }
            "onboarding" => {
                let _ = windows::open_onboarding(app);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                windows::toggle_popover(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app).map_err(|e| format!("tray build: {e}"))?;
    Ok(())
}
