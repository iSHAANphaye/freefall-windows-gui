//! UIPI TokenElevation check: detects when the active foreground target window
//! runs elevated (Administrator) while Freefall is unelevated, so the GUI can
//! surface an immediate Elevation Warning.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::probe;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElevationStatus {
    pub current_elevated: bool,
    pub foreground_elevated: bool,
    pub foreground_pid: Option<u32>,
    pub foreground_process: Option<String>,
}

impl ElevationStatus {
    pub fn uipi_blocked(&self) -> bool {
        !self.current_elevated && self.foreground_elevated
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: handle is owned and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn token_is_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is a valid handle with PROCESS_QUERY_LIMITED_INFORMATION.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let _guard = OwnedHandle(token);
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    // SAFETY: `elev` is valid for size_of::<TOKEN_ELEVATION>().
    unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elev).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .ok()?;
    Some(elev.TokenIsElevated != 0)
}

pub fn is_current_process_elevated() -> bool {
    // SAFETY: GetCurrentProcess() returns a pseudo-handle valid for the current process.
    let proc_handle = unsafe { GetCurrentProcess() };
    token_is_elevated(proc_handle).unwrap_or(false)
}

pub fn is_pid_elevated(pid: u32) -> Option<bool> {
    if pid == 0 {
        return None;
    }
    // SAFETY: requests only limited query access.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let guard = OwnedHandle(h);
    token_is_elevated(guard.0)
}

pub fn check_foreground_elevation() -> ElevationStatus {
    let current_elevated = is_current_process_elevated();
    // SAFETY: GetForegroundWindow may return null if no window is focused.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return ElevationStatus {
            current_elevated,
            foreground_elevated: false,
            foreground_pid: None,
            foreground_process: None,
        };
    }
    let mut pid = 0u32;
    // SAFETY: valid out pointer.
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    if pid == 0 {
        return ElevationStatus {
            current_elevated,
            foreground_elevated: false,
            foreground_pid: None,
            foreground_process: None,
        };
    }
    let foreground_elevated = match is_pid_elevated(pid) {
        Some(elev) => elev,
        // ACCESS_DENIED when opening an Administrator/PPL process from an unelevated process
        // indicates UIPI elevation mismatch unless current process is already elevated.
        None => !current_elevated && pid != std::process::id(),
    };
    let foreground_process = probe::image_path(pid).and_then(|p| {
        p.rsplit(['\\', '/'])
            .next()
            .map(str::to_string)
    });
    ElevationStatus {
        current_elevated,
        foreground_elevated,
        foreground_pid: Some(pid),
        foreground_process,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_check_runs_for_current_and_foreground_process() {
        let current = is_current_process_elevated();
        let pid_elev = is_pid_elevated(std::process::id());
        assert_eq!(pid_elev, Some(current));
        let fg = check_foreground_elevation();
        assert_eq!(fg.current_elevated, current);
    }
}
