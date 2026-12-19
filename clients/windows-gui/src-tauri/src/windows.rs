//! Window lifecycle, Mica/Win10 backdrop handling, tray anchoring, and
//! capture-excluded click-through overlay hardening.

use std::sync::atomic::{AtomicBool, Ordering};

use freefall_windows::win::window_ops;
use serde::Serialize;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::overlay_tauri::TauriOverlayRenderer;
use crate::overlay_trait::{OverlayDelta, OverlayRenderer};

const POPOVER_LOGICAL_W: i32 = 380;
const POPOVER_LOGICAL_H: i32 = 540;
const POPOVER_MARGIN_PX: i32 = 12;

static POPOVER_PAINTED: AtomicBool = AtomicBool::new(false);
static SHOW_WHEN_PAINTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeInfo {
    pub dark: bool,
    pub mica_supported: bool,
    pub accent_hex: Option<String>,
}

pub fn theme_info(window: &WebviewWindow) -> ThemeInfo {
    let dark = matches!(window.theme(), Ok(tauri::Theme::Dark));
    ThemeInfo {
        dark,
        mica_supported: window_ops::is_windows_11(),
        accent_hex: window_ops::accent_color_hex(),
    }
}

pub fn configure_popover(popover: &WebviewWindow) {
    if let Ok(hwnd) = popover.hwnd() {
        let _ = window_ops::enforce_tool_window(hwnd.0 as isize);
    }
    if window_ops::is_windows_11() {
        let _ = popover.set_effects(
            EffectsBuilder::new()
                .effect(Effect::Acrylic)
                .build(),
        );
    }
    position_popover(popover);
}

pub fn position_popover(popover: &WebviewWindow) {
    let scale = popover.scale_factor().unwrap_or(1.0);
    let phys_w = (POPOVER_LOGICAL_W as f64 * scale).round() as i32;
    let phys_h = (POPOVER_LOGICAL_H as f64 * scale).round() as i32;
    let margin = (POPOVER_MARGIN_PX as f64 * scale).round() as i32;
    let [x, y] = window_ops::tray_popover_origin(phys_w, phys_h, margin);
    let _ = popover.set_position(PhysicalPosition::new(x, y));
}

pub fn mark_popover_ready(app: &AppHandle) {
    POPOVER_PAINTED.store(true, Ordering::Release);
    if SHOW_WHEN_PAINTED.swap(false, Ordering::AcqRel)
        && let Some(popover) = app.get_webview_window("popover")
    {
        show_popover_now(&popover);
    }
}

pub fn toggle_popover(app: &AppHandle) {
    let Some(popover) = app.get_webview_window("popover") else {
        return;
    };
    if popover.is_visible().unwrap_or(false) {
        let _ = popover.hide();
        return;
    }
    if !POPOVER_PAINTED.load(Ordering::Acquire) {
        SHOW_WHEN_PAINTED.store(true, Ordering::Release);
        return;
    }
    show_popover_now(&popover);
}

pub fn show_popover_now(popover: &WebviewWindow) {
    position_popover(popover);
    let _ = popover.show();
    let _ = popover.set_focus();
    let _ = popover.emit("freefall://focus-input", ());
}

pub fn hide_popover(app: &AppHandle) {
    SHOW_WHEN_PAINTED.store(false, Ordering::Release);
    if let Some(popover) = app.get_webview_window("popover") {
        let _ = popover.hide();
    }
}

/// Wraps `set_ignore_cursor_events` and re-asserts `WS_EX_TOOLWINDOW` so the
/// overlay never leaks into `Alt+Tab` when Win32 extended styles change.
pub fn set_overlay_click_through(overlay: &WebviewWindow, ignore: bool) -> Result<(), String> {
    overlay
        .set_ignore_cursor_events(ignore)
        .map_err(|e| format!("set_ignore_cursor_events: {e}"))?;
    if let Ok(hwnd) = overlay.hwnd() {
        window_ops::enforce_tool_window(hwnd.0 as isize)?;
    }
    Ok(())
}

/// Creates the permanently mounted transparent click-through overlay on the
/// primary monitor using Tauri 2.12+'s `no_redirection_bitmap(true)` DirectComposition path.
pub fn create_overlay(app: &AppHandle) -> Result<WebviewWindow, String> {
    let monitor = app
        .primary_monitor()
        .map_err(|e| format!("primary_monitor: {e}"))?
        .ok_or("no primary monitor found")?;
    let scale = monitor.scale_factor();
    let size = monitor.size();
    let pos = monitor.position();
    let logical_w = size.width as f64 / scale;
    let logical_h = size.height as f64 / scale;
    let logical_x = pos.x as f64 / scale;
    let logical_y = pos.y as f64 / scale;

    let overlay = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("index.html?window=overlay".into()))
        .title("Freefall Overlay")
        .position(logical_x, logical_y)
        .inner_size(logical_w, logical_h)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .no_redirection_bitmap(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(true)
        .focused(false)
        .build()
        .map_err(|e| format!("overlay build: {e}"))?;

    if let Ok(hwnd) = overlay.hwnd() {
        let _ = window_ops::exclude_from_capture(hwnd.0 as isize);
    }
    set_overlay_click_through(&overlay, true)?;
    if let Some(renderer) = app.try_state::<std::sync::Arc<TauriOverlayRenderer>>() {
        renderer.set_geometry([pos.x as f64, pos.y as f64], scale);
    }
    Ok(overlay)
}

/// Clears the overlay DOM prior to moving/resizing to the active monitor (`display: 0`),
/// then re-asserts `WDA_EXCLUDEFROMCAPTURE` and `WS_EX_TOOLWINDOW`.
pub fn sync_overlay_to_active_monitor(app: &AppHandle, renderer: &TauriOverlayRenderer) -> Result<(), String> {
    let Some(overlay) = app.get_webview_window("overlay") else {
        return Ok(());
    };
    let Some([mx, my, mw, mh]) = window_ops::active_monitor_rect() else {
        return Ok(());
    };
    let (cur_origin, cur_scale) = renderer.monitor_geometry();
    let cur_pos = overlay.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
    let cur_size = overlay.outer_size().unwrap_or(PhysicalSize::new(0, 0));
    if cur_pos.x == mx && cur_pos.y == my && cur_size.width as i32 == mw && cur_size.height as i32 == mh {
        return Ok(());
    }
    let scale = overlay.scale_factor().unwrap_or(cur_scale);
    if cur_origin != [mx as f64, my as f64] {
        renderer.emit_delta(OverlayDelta::ClearBeforeMove {
            monitor_origin: [mx as f64, my as f64],
            scale,
        });
    }
    let _ = overlay.set_position(PhysicalPosition::new(mx, my));
    let _ = overlay.set_size(PhysicalSize::new(mw as u32, mh as u32));
    renderer.set_geometry([mx as f64, my as f64], scale);
    if let Ok(hwnd) = overlay.hwnd() {
        let _ = window_ops::exclude_from_capture(hwnd.0 as isize);
    }
    set_overlay_click_through(&overlay, true)
}

/// Lazily opens or focuses the decorated Settings window.
pub fn open_settings(app: &AppHandle, tab: Option<&str>) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("settings") {
        if let Some(t) = tab {
            let _ = win.emit("freefall://settings-tab", t);
        }
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let url = match tab {
        Some(t) => format!("index.html?window=settings&tab={t}"),
        None => "index.html?window=settings".to_string(),
    };
    let win = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(url.into()))
        .title("Freefall Settings")
        .inner_size(680.0, 540.0)
        .min_inner_size(560.0, 460.0)
        .resizable(true)
        .decorations(true)
        .center()
        .visible(true)
        .build()
        .map_err(|e| format!("settings window build: {e}"))?;
    if window_ops::is_windows_11() {
        let _ = win.set_effects(EffectsBuilder::new().effect(Effect::Mica).build());
    }
    let _ = win.set_focus();
    Ok(())
}

/// Lazily opens or focuses the first-run Onboarding window.
pub fn open_onboarding(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("onboarding") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(
        app,
        "onboarding",
        WebviewUrl::App("index.html?window=onboarding".into()),
    )
    .title("Welcome to Freefall")
    .inner_size(560.0, 500.0)
    .resizable(false)
    .decorations(true)
    .center()
    .visible(true)
    .build()
    .map_err(|e| format!("onboarding window build: {e}"))?;
    if window_ops::is_windows_11() {
        let _ = win.set_effects(EffectsBuilder::new().effect(Effect::Mica).build());
    }
    let _ = win.set_focus();
    Ok(())
}
