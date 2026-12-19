//! `OverlayRenderer` implementation backed by a Tauri `Channel<OverlayDelta>`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::ipc::Channel;

use crate::overlay_trait::{OverlayDelta, OverlayRenderer};

pub struct TauriOverlayRenderer {
    channel: Mutex<Option<Channel<OverlayDelta>>>,
    has_drawings: AtomicBool,
    geometry: Mutex<([f64; 2], f64)>,
}

impl TauriOverlayRenderer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            channel: Mutex::new(None),
            has_drawings: AtomicBool::new(false),
            geometry: Mutex::new(([0.0, 0.0], 1.0)),
        })
    }

    pub fn set_channel(&self, ch: Channel<OverlayDelta>) {
        let mut g = self.channel.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(ch);
    }

    pub fn set_geometry(&self, origin: [f64; 2], scale: f64) {
        let mut g = self.geometry.lock().unwrap_or_else(|e| e.into_inner());
        *g = (origin, scale);
    }
}

impl OverlayRenderer for TauriOverlayRenderer {
    fn emit_delta(&self, delta: OverlayDelta) {
        match &delta {
            OverlayDelta::Draw { .. } | OverlayDelta::InkDraw { .. } => {
                self.has_drawings.store(true, Ordering::Release);
            }
            OverlayDelta::ClearAll | OverlayDelta::ClearBeforeMove { .. } => {
                self.has_drawings.store(false, Ordering::Release);
            }
            _ => {}
        }
        let guard = self.channel.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ch) = guard.as_ref() {
            let _ = ch.send(delta);
        }
    }

    fn has_visible_drawings(&self) -> bool {
        self.has_drawings.load(Ordering::Acquire)
    }

    fn monitor_geometry(&self) -> ([f64; 2], f64) {
        *self.geometry.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_visible_drawings_across_draw_and_clear() {
        let r = TauriOverlayRenderer::new();
        assert!(!r.has_visible_drawings());
        r.emit_delta(OverlayDelta::Draw {
            id: "1".into(),
            shape: "box".into(),
            rect: Some([10.0, 10.0, 40.0, 20.0]),
            points: vec![],
            anchor: None,
            step: None,
            text: None,
            color: None,
            keep: false,
            icon: None,
            width: None,
            speed: None,
            straight: false,
            monitor_origin: [0.0, 0.0],
            scale: 1.0,
        });
        assert!(r.has_visible_drawings());
        r.emit_delta(OverlayDelta::ClearAll);
        assert!(!r.has_visible_drawings());
    }
}
