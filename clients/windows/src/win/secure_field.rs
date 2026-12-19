//! Full-screen focused password-field detector (`IUIAutomation::GetFocusedElement`).
//!
//! Never scans third-party UIA trees and never reads field `Value`; reads only
//! `IsPassword` and `BoundingRectangle`, gracefully ignoring focus-transition
//! `UIA_E_ELEMENTNOTAVAILABLE` errors.

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};

pub struct SecureFieldProbe {
    uia: IUIAutomation,
}

impl SecureFieldProbe {
    pub fn new() -> Result<Self, String> {
        // SAFETY: COM is initialized (MTA) on the session worker thread.
        let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("secure_field CUIAutomation: {e}"))?;
        Ok(Self { uia })
    }

    /// Returns `[x, y, w, h]` in physical screen pixels when the currently
    /// focused UI element reports `IsPassword == true`.
    pub fn focused_password_rect(&self) -> Option<[f64; 4]> {
        // SAFETY: GetFocusedElement returns a valid COM pointer or an HRESULT
        // (such as UIA_E_ELEMENTNOTAVAILABLE) during focus changes; we never read Value.
        unsafe {
            let elem = self.uia.GetFocusedElement().ok()?;
            let is_pw = elem.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
            if !is_pw {
                return None;
            }
            let r = elem.CurrentBoundingRectangle().ok()?;
            let w = (r.right - r.left) as f64;
            let h = (r.bottom - r.top) as f64;
            if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
                return None;
            }
            Some([r.left as f64, r.top as f64, w, h])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win;

    #[test]
    fn secure_field_probe_queries_focused_element_without_scanning_trees() {
        let _ = win::init();
        let probe = SecureFieldProbe::new().expect("CUIAutomation");
        let _ = probe.focused_password_rect();
    }
}
