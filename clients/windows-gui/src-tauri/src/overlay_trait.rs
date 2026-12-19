//! Backend-agnostic `OverlayRenderer` trait and IPC delta contract.
//!
//! All drawing, companion-cursor, and Guide-card commands flow through this
//! trait so the Tauri `no_redirection_bitmap` overlay can later be swapped for a
//! native Direct2D/DirectComposition renderer without touching React popover
//! code or `clients/core`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum OverlayDelta {
    #[serde(rename_all = "camelCase")]
    Companion {
        visible: bool,
        status: String,
        x: Option<f64>,
        y: Option<f64>,
        monitor_origin: [f64; 2],
        scale: f64,
    },
    #[serde(rename_all = "camelCase")]
    InkDraw {
        shape: String,
        params: serde_json::Value,
        color: Option<String>,
        ttl_ms: Option<u64>,
        monitor_origin: [f64; 2],
        scale: f64,
    },
    #[serde(rename_all = "camelCase")]
    Draw {
        id: String,
        shape: String,
        rect: Option<[f64; 4]>,
        points: Vec<[f64; 2]>,
        anchor: Option<[f64; 2]>,
        step: Option<u32>,
        text: Option<String>,
        color: Option<String>,
        keep: bool,
        icon: Option<String>,
        width: Option<u32>,
        speed: Option<u32>,
        straight: bool,
        monitor_origin: [f64; 2],
        scale: f64,
    },
    #[serde(rename_all = "camelCase")]
    EraseId { id: String },
    #[serde(rename_all = "camelCase")]
    EraseRect { rect: [f64; 4] },
    #[serde(rename_all = "camelCase")]
    ClearAll,
    #[serde(rename_all = "camelCase")]
    ClearBeforeMove { monitor_origin: [f64; 2], scale: f64 },
}

pub trait OverlayRenderer: Send + Sync {
    fn emit_delta(&self, delta: OverlayDelta);
    fn has_visible_drawings(&self) -> bool;
    fn monitor_geometry(&self) -> ([f64; 2], f64);
}
