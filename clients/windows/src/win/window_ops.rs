//! Win32 HWND helpers for Freefall GUI windows: capture exclusion,
//! Alt+Tab suppression (`WS_EX_TOOLWINDOW`), taskbar anchoring, OS version
//! checks, and DWM accent color retrieval.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::Shell::{ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETTASKBARPOS, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, SystemParametersInfoW, WDA_EXCLUDEFROMCAPTURE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::{s, w};

use crate::window_math::{self, TaskbarEdge};

fn hwnd_from_raw(raw: isize) -> Result<HWND, String> {
    if raw == 0 {
        return Err("window_ops: null HWND".into());
    }
    Ok(HWND(raw as *mut c_void))
}

/// Returns `(major, build)` using `RtlGetVersion` so unmanifested binaries
/// (like test runners) also observe the true Windows build number.
pub fn os_version() -> (u32, u32) {
    type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;
    // SAFETY: ntdll.dll is always loaded in Win32 processes; RtlGetVersion
    // writes into a valid OSVERSIONINFOW struct initialized with dwOSVersionInfoSize.
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
            return (0, 0);
        };
        let Some(proc) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
            return (0, 0);
        };
        let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc);
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        if rtl_get_version(&mut info) == 0 {
            (info.dwMajorVersion, info.dwBuildNumber)
        } else {
            (0, 0)
        }
    }
}

pub fn is_windows_11() -> bool {
    let (major, build) = os_version();
    window_math::supports_mica(major, build)
}

/// Excludes an HWND from `Windows.Graphics.Capture` and other screen capture
/// APIs on Windows 10 build 19041+ (`WDA_EXCLUDEFROMCAPTURE`).
pub fn exclude_from_capture(hwnd_raw: isize) -> Result<(), String> {
    let (major, build) = os_version();
    if !window_math::supports_exclude_from_capture(major, build) {
        return Err(format!(
            "WDA_EXCLUDEFROMCAPTURE requires Windows 10 build 19041+ (found {major}.{build})"
        ));
    }
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    // SAFETY: `hwnd` is a non-null HWND owned by this process.
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }
        .map_err(|e| format!("SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE): {e}"))
}

/// Enforces `WS_EX_TOOLWINDOW` and strips `WS_EX_APPWINDOW` so the window
/// never leaks into `Alt+Tab` or the taskbar (even after click-through toggles).
pub fn enforce_tool_window(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    // SAFETY: `hwnd` is a valid window handle; style bit changes are followed
    // by SetWindowPos with SWP_FRAMECHANGED.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    Ok(())
}

/// Computes the physical pixel top-left origin `[x, y]` to anchor the tray
/// popover next to the system taskbar.
pub fn tray_popover_origin(popover_w: i32, popover_h: i32, margin: i32) -> [i32; 2] {
    let mut work = RECT::default();
    // SAFETY: valid out pointer for SPI_GETWORKAREA.
    let got_work = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    let work_rect = if got_work {
        [work.left, work.top, work.right, work.bottom]
    } else {
        [0, 0, 1920, 1040]
    };

    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: valid APPBARDATA with cbSize initialized.
    let ok = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } != 0;
    let (tb_rect, edge) = if ok {
        let edge = match abd.uEdge {
            ABE_TOP => TaskbarEdge::Top,
            ABE_LEFT => TaskbarEdge::Left,
            ABE_RIGHT => TaskbarEdge::Right,
            _ => TaskbarEdge::Bottom,
        };
        (
            [abd.rc.left, abd.rc.top, abd.rc.right, abd.rc.bottom],
            edge,
        )
    } else {
        ([work_rect[0], work_rect[3], work_rect[2], work_rect[3] + 48], TaskbarEdge::Bottom)
    };

    window_math::anchor_popover(work_rect, tb_rect, edge, [popover_w, popover_h], margin)
}

/// Returns the user's current Windows DWM accent color as `#RRGGBB`, if readable.
pub fn accent_color_hex() -> Option<String> {
    let mut color = 0u32;
    let mut opaque = windows::core::BOOL(0);
    // SAFETY: valid out pointers.
    unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }.ok()?;
    Some(window_math::argb_to_rgb_hex(color))
}

/// Returns `[left, top, width, height]` in physical pixels of the monitor
/// currently under the cursor (`display: 0` active-monitor targeting).
pub fn active_monitor_rect() -> Option<[i32; 4]> {
    let mut pt = POINT::default();
    // SAFETY: valid out pointers.
    unsafe {
        GetCursorPos(&mut pt).ok()?;
        let hm = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        Some([r.left, r.top, r.right - r.left, r.bottom - r.top])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_version_reports_modern_windows() {
        let (major, build) = os_version();
        assert!(major >= 10 && build >= 19041, "unexpected OS version {major}.{build}");
    }

    #[test]
    fn tray_popover_origin_produces_positive_coordinates_on_primary_display() {
        let [x, y] = tray_popover_origin(380, 540, 12);
        assert!(x >= 0 && y >= 0, "got [{x}, {y}]");
    }
}
