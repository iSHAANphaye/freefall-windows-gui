//! Pure geometry, OS build gating, and color helpers for Windows GUI windows.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarEdge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Windows 10 version 2004 (build 19041) introduced `WDA_EXCLUDEFROMCAPTURE`.
pub fn supports_exclude_from_capture(major: u32, build: u32) -> bool {
    major > 10 || (major == 10 && build >= 19041)
}

/// Windows 11 (build 22000+) supports Mica / Acrylic backdrop materials.
pub fn supports_mica(major: u32, build: u32) -> bool {
    major > 10 || (major == 10 && build >= 22000)
}

/// Formats a DWM `0xAARRGGBB` colorization value as `#RRGGBB`.
pub fn argb_to_rgb_hex(argb: u32) -> String {
    format!("#{:06X}", argb & 0x00FF_FFFF)
}

/// Computes the top-left origin `[x, y]` for a tray-anchored popover inside `work_area`
/// (`[left, top, right, bottom]`), adjacent to `taskbar_rect`, clamped to `work_area`.
pub fn anchor_popover(
    work_area: [i32; 4],
    taskbar_rect: [i32; 4],
    edge: TaskbarEdge,
    popover_size: [i32; 2],
    margin: i32,
) -> [i32; 2] {
    let [wl, wt, wr, wb] = work_area;
    let [tl, tt, tr, tb] = taskbar_rect;
    let [pw, ph] = popover_size;
    let (raw_x, raw_y) = match edge {
        TaskbarEdge::Bottom => (wr - pw - margin, tt.min(wb) - ph - margin),
        TaskbarEdge::Top => (wr - pw - margin, tb.max(wt) + margin),
        TaskbarEdge::Left => (tr.max(wl) + margin, wb - ph - margin),
        TaskbarEdge::Right => (tl.min(wr) - pw - margin, wb - ph - margin),
    };
    let max_x = (wr - pw - margin).max(wl + margin);
    let max_y = (wb - ph - margin).max(wt + margin);
    [raw_x.clamp(wl + margin, max_x), raw_y.clamp(wt + margin, max_y)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_exclusion_requires_win10_19041_and_mica_requires_win11() {
        assert!(!supports_exclude_from_capture(10, 18363));
        assert!(supports_exclude_from_capture(10, 19041));
        assert!(supports_exclude_from_capture(10, 22631));
        assert!(supports_exclude_from_capture(11, 0));

        assert!(!supports_mica(10, 19045));
        assert!(supports_mica(10, 22000));
        assert!(supports_mica(10, 26100));
    }

    #[test]
    fn argb_strips_alpha_and_formats_uppercase_hex() {
        assert_eq!(argb_to_rgb_hex(0xFF00_78D4), "#0078D4");
        assert_eq!(argb_to_rgb_hex(0x801A_2B3C), "#1A2B3C");
    }

    #[test]
    fn popover_anchors_above_bottom_taskbar_and_clamps_to_work_area() {
        let work = [0, 0, 1920, 1032];
        let taskbar = [0, 1032, 1920, 1080];
        let pos = anchor_popover(work, taskbar, TaskbarEdge::Bottom, [380, 540], 12);
        assert_eq!(pos, [1920 - 380 - 12, 1032 - 540 - 12]);

        let pos_top = anchor_popover([0, 48, 1920, 1080], [0, 0, 1920, 48], TaskbarEdge::Top, [380, 540], 12);
        assert_eq!(pos_top, [1920 - 380 - 12, 48 + 12]);

        let pos_left = anchor_popover([64, 0, 1920, 1080], [0, 0, 64, 1080], TaskbarEdge::Left, [380, 540], 12);
        assert_eq!(pos_left, [64 + 12, 1080 - 540 - 12]);

        let pos_right = anchor_popover([0, 0, 1856, 1080], [1856, 0, 1920, 1080], TaskbarEdge::Right, [380, 540], 12);
        assert_eq!(pos_right, [1856 - 380 - 12, 1080 - 540 - 12]);
    }
}
