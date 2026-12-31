// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure Deskbar-aware layout geometry solver for RenkuOS shell popovers
//! (Control Center) and drawers (Notification Center).

#![forbid(unsafe_code)]

/// Mirrors Haiku's `enum deskbar_location` in `Deskbar.h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskbarLocation {
    Top = 0,
    Bottom = 1,
    LeftTop = 2,
    RightTop = 3,
    LeftBottom = 4,
    RightBottom = 5,
}

impl DeskbarLocation {
    pub fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Top,
            1 => Self::Bottom,
            2 => Self::LeftTop,
            3 => Self::RightTop,
            4 => Self::LeftBottom,
            5 => Self::RightBottom,
            _ => Self::RightTop,
        }
    }
}

/// Snapshot of the main screen and Deskbar geometry in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesktopLayout {
    pub screen_width: f32,
    pub screen_height: f32,
    pub deskbar_location: DeskbarLocation,
    pub deskbar_left: f32,
    pub deskbar_top: f32,
    pub deskbar_right: f32,
    pub deskbar_bottom: f32,
    pub deskbar_expanded: bool,
}

impl Default for DesktopLayout {
    fn default() -> Self {
        Self {
            screen_width: 1280.0,
            screen_height: 800.0,
            deskbar_location: DeskbarLocation::RightTop,
            deskbar_left: 1126.0,
            deskbar_top: 0.0,
            deskbar_right: 1279.0,
            deskbar_bottom: 180.0,
            deskbar_expanded: true,
        }
    }
}

impl DesktopLayout {
    pub fn from_raw(raw: renku_window::DesktopLayoutRaw, scale_factor: f32) -> Self {
        let s = if scale_factor.is_finite() && scale_factor >= 1.0 {
            scale_factor
        } else {
            1.0
        };
        Self {
            screen_width: (raw.screen_width / s).max(640.0),
            screen_height: (raw.screen_height / s).max(480.0),
            deskbar_location: DeskbarLocation::from_raw(raw.deskbar_location),
            deskbar_left: raw.deskbar_left / s,
            deskbar_top: raw.deskbar_top / s,
            deskbar_right: raw.deskbar_right / s,
            deskbar_bottom: raw.deskbar_bottom / s,
            deskbar_expanded: raw.deskbar_expanded != 0,
        }
    }
}

/// Target window frame in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Standard visual margin between Deskbar / screen edge and shell surfaces.
pub const ANCHOR_GAP: f32 = 8.0;

/// Maximum popover height available without colliding with a horizontal Deskbar.
/// Vertical Deskbar edges (`LeftTop`/`RightTop`/`LeftBottom`/`RightBottom`) sit
/// beside the popover rather than above/below it, so they must not shrink height.
pub fn popover_max_height(layout: DesktopLayout) -> f32 {
    let horiz_deskbar_h = match layout.deskbar_location {
        DeskbarLocation::Top | DeskbarLocation::Bottom => {
            (layout.deskbar_bottom - layout.deskbar_top).max(0.0)
        }
        DeskbarLocation::LeftTop
        | DeskbarLocation::RightTop
        | DeskbarLocation::LeftBottom
        | DeskbarLocation::RightBottom => 0.0,
    };
    (layout.screen_height - horiz_deskbar_h - 40.0).max(460.0)
}

/// Anchors a floating popover (e.g. Control Center) cleanly adjacent to Deskbar
/// without ever overlapping the Deskbar frame or leaving screen bounds.
pub fn compute_popover_rect(layout: DesktopLayout, width: f32, height: f32) -> SurfaceRect {
    let w = width.min((layout.screen_width - ANCHOR_GAP * 2.0).max(280.0));
    let h = height.min((layout.screen_height - ANCHOR_GAP * 2.0).max(260.0));

    let (raw_x, raw_y) = match layout.deskbar_location {
        DeskbarLocation::RightTop => (
            layout.deskbar_left - w - ANCHOR_GAP,
            layout.deskbar_top.max(ANCHOR_GAP),
        ),
        DeskbarLocation::LeftTop => (
            layout.deskbar_right + 1.0 + ANCHOR_GAP,
            layout.deskbar_top.max(ANCHOR_GAP),
        ),
        DeskbarLocation::RightBottom => (
            layout.deskbar_left - w - ANCHOR_GAP,
            layout.deskbar_bottom + 1.0 - h,
        ),
        DeskbarLocation::LeftBottom => (
            layout.deskbar_right + 1.0 + ANCHOR_GAP,
            layout.deskbar_bottom + 1.0 - h,
        ),
        DeskbarLocation::Bottom => (
            layout.screen_width - w - ANCHOR_GAP,
            layout.deskbar_top - h - ANCHOR_GAP,
        ),
        DeskbarLocation::Top => (
            layout.screen_width - w - ANCHOR_GAP,
            layout.deskbar_bottom + 1.0 + ANCHOR_GAP,
        ),
    };

    clamp_to_screen(layout, raw_x, raw_y, w, h)
}

/// Anchors the tall Notification Center drawer cleanly adjacent to Deskbar
/// (spanning available height up to `720px` cleanly with `ANCHOR_GAP` inset).
pub fn compute_drawer_rect(layout: DesktopLayout, width: f32) -> SurfaceRect {
    compute_drawer_rect_sized(layout, width, 720.0)
}

/// Anchors the Notification Center drawer adjacent to Deskbar with a font-scaled
/// maximum height, flushing cleanly against Bottom/RightBottom/LeftBottom edges
/// so the drawer always opens directly next to its Deskbar tray icon.
pub fn compute_drawer_rect_sized(
    layout: DesktopLayout,
    width: f32,
    max_height: f32,
) -> SurfaceRect {
    let w = width.min((layout.screen_width - ANCHOR_GAP * 2.0).max(300.0));
    let cap_h = max_height.max(320.0);

    let (raw_x, raw_y, h) = match layout.deskbar_location {
        DeskbarLocation::RightTop => {
            let h = (layout.screen_height - ANCHOR_GAP * 2.0).clamp(320.0, cap_h);
            (layout.deskbar_left - w - ANCHOR_GAP, ANCHOR_GAP, h)
        }
        DeskbarLocation::RightBottom => {
            let h = (layout.screen_height - ANCHOR_GAP * 2.0).clamp(320.0, cap_h);
            (
                layout.deskbar_left - w - ANCHOR_GAP,
                layout.screen_height - h - ANCHOR_GAP,
                h,
            )
        }
        DeskbarLocation::LeftTop => {
            let h = (layout.screen_height - ANCHOR_GAP * 2.0).clamp(320.0, cap_h);
            (layout.deskbar_right + 1.0 + ANCHOR_GAP, ANCHOR_GAP, h)
        }
        DeskbarLocation::LeftBottom => {
            let h = (layout.screen_height - ANCHOR_GAP * 2.0).clamp(320.0, cap_h);
            (
                layout.deskbar_right + 1.0 + ANCHOR_GAP,
                layout.screen_height - h - ANCHOR_GAP,
                h,
            )
        }
        DeskbarLocation::Bottom => {
            let avail_h = (layout.deskbar_top - ANCHOR_GAP * 2.0).max(320.0);
            let h = avail_h.clamp(320.0, cap_h);
            (
                layout.screen_width - w - ANCHOR_GAP,
                layout.deskbar_top - h - ANCHOR_GAP,
                h,
            )
        }
        DeskbarLocation::Top => {
            let top = layout.deskbar_bottom + 1.0 + ANCHOR_GAP;
            let avail_h = (layout.screen_height - top - ANCHOR_GAP).max(320.0);
            let h = avail_h.clamp(320.0, cap_h);
            (layout.screen_width - w - ANCHOR_GAP, top, h)
        }
    };

    clamp_to_screen(layout, raw_x, raw_y, w, h)
}

fn clamp_to_screen(layout: DesktopLayout, x: f32, y: f32, width: f32, height: f32) -> SurfaceRect {
    let max_x = (layout.screen_width - width - ANCHOR_GAP).max(0.0);
    let max_y = (layout.screen_height - height - ANCHOR_GAP).max(0.0);
    SurfaceRect {
        x: x.clamp(ANCHOR_GAP.min(max_x), max_x).round(),
        y: y.clamp(ANCHOR_GAP.min(max_y), max_y).round(),
        width: width.round(),
        height: height.round(),
    }
}

/// Screen boundary closest to an anchored shell surface, used to choose the
/// slide-in / slide-out travel direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenEdge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Returns the screen boundary closest to `rect` on `layout`.
///
/// Exact ties (`< 0.5px`) break in favor of horizontal edges (`Right`/`Left`)
/// before vertical edges (`Top`/`Bottom`) so corner-anchored drawers slide
/// horizontally when equidistant.
pub fn closest_screen_edge(layout: DesktopLayout, rect: SurfaceRect) -> ScreenEdge {
    let dist_left = rect.x.max(0.0);
    let dist_right = (layout.screen_width - (rect.x + rect.width)).max(0.0);
    let dist_top = rect.y.max(0.0);
    let dist_bottom = (layout.screen_height - (rect.y + rect.height)).max(0.0);

    let (h_edge, h_dist) = if dist_right <= dist_left {
        (ScreenEdge::Right, dist_right)
    } else {
        (ScreenEdge::Left, dist_left)
    };
    let (v_edge, v_dist) = if dist_top <= dist_bottom {
        (ScreenEdge::Top, dist_top)
    } else {
        (ScreenEdge::Bottom, dist_bottom)
    };

    if h_dist <= v_dist + 0.5 {
        h_edge
    } else {
        v_edge
    }
}

/// Computes the off-screen starting origin `(x, y)` flush outside `edge` from
/// which a window slides cleanly into `target`.
pub fn slide_start_origin(layout: DesktopLayout, target: SurfaceRect, edge: ScreenEdge) -> (f32, f32) {
    match edge {
        ScreenEdge::Right => (layout.screen_width.round(), target.y),
        ScreenEdge::Left => ((-target.width).round(), target.y),
        ScreenEdge::Top => (target.x, (-target.height).round()),
        ScreenEdge::Bottom => (target.x, layout.screen_height.round()),
    }
}

/// Cubic ease-out slide-in interpolation from `start` to `target` (`progress` in `0.0..=1.0`).
pub fn interpolate_slide_origin(start: (f32, f32), target: SurfaceRect, progress: f32) -> (f32, f32) {
    let t = progress.clamp(0.0, 1.0);
    if t <= 0.0 {
        return start;
    }
    if t >= 1.0 {
        return (target.x, target.y);
    }
    let inv = 1.0 - t;
    let eased = 1.0 - inv * inv * inv;
    let x = (start.0 + (target.x - start.0) * eased).round();
    let y = (start.1 + (target.y - start.1) * eased).round();
    (x, y)
}

/// Smoothstep slide-out interpolation between `from` and `end` (`progress` in `0.0..=1.0`).
/// Uses `t * t * (3 - 2t)` so motion starts immediately and glides visibly off-screen.
pub fn interpolate_slide_out_between(
    from: (f32, f32),
    end: (f32, f32),
    progress: f32,
) -> (f32, f32) {
    let t = progress.clamp(0.0, 1.0);
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return end;
    }
    let eased = t * t * (3.0 - 2.0 * t);
    let x = (from.0 + (end.0 - from.0) * eased).round();
    let y = (from.1 + (end.1 - from.1) * eased).round();
    (x, y)
}

/// Smoothstep slide-out interpolation from `target` back to `end` (`progress` in `0.0..=1.0`).
pub fn interpolate_slide_out_origin(target: SurfaceRect, end: (f32, f32), progress: f32) -> (f32, f32) {
    interpolate_slide_out_between((target.x, target.y), end, progress)
}

/// Native window flags for floating RenkuOS shell popovers and drawers
/// (Control Center and Notification Center), opting into `app_server`'s
/// soft Gaussian compositor drop shadow (`B_BORDERED_WINDOW_LOOK`) and
/// off-screen start placement for smooth screen-edge slide animations.
pub const fn shell_popover_window_flags() -> renku_window::WindowFlags {
    renku_window::WindowFlags(
        renku_window::WindowFlags::BORDERLESS.0
            | renku_window::WindowFlags::FLOATING.0
            | renku_window::WindowFlags::SHADOW.0
            | renku_window::WindowFlags::ALLOW_OFFSCREEN.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popover_anchors_left_of_top_right_deskbar_without_overlap() {
        let layout = DesktopLayout::default(); // RightTop at x=1126..1279
        let rect = compute_popover_rect(layout, 360.0, 440.0);
        assert_eq!(rect.x + rect.width, layout.deskbar_left - ANCHOR_GAP);
        assert_eq!(rect.y, ANCHOR_GAP);
    }

    #[test]
    fn popover_anchors_right_of_top_left_deskbar_without_overlap() {
        let layout = DesktopLayout {
            deskbar_location: DeskbarLocation::LeftTop,
            deskbar_left: 0.0,
            deskbar_top: 0.0,
            deskbar_right: 155.0,
            deskbar_bottom: 180.0,
            ..DesktopLayout::default()
        };
        let rect = compute_popover_rect(layout, 360.0, 440.0);
        assert_eq!(rect.x, 156.0 + ANCHOR_GAP);
        assert_eq!(rect.y, ANCHOR_GAP);
    }

    #[test]
    fn popover_and_drawer_anchor_above_bottom_deskbar() {
        let layout = DesktopLayout {
            deskbar_location: DeskbarLocation::Bottom,
            deskbar_left: 0.0,
            deskbar_top: 770.0,
            deskbar_right: 1279.0,
            deskbar_bottom: 799.0,
            ..DesktopLayout::default()
        };
        let pop = compute_popover_rect(layout, 360.0, 440.0);
        assert_eq!(pop.y + pop.height, 770.0 - ANCHOR_GAP);
        assert_eq!(pop.x + pop.width, 1280.0 - ANCHOR_GAP);

        let drawer = compute_drawer_rect(layout, 360.0);
        assert!(drawer.y + drawer.height <= layout.deskbar_top - ANCHOR_GAP);
        assert_eq!(drawer.x + drawer.width, 1280.0 - ANCHOR_GAP);
    }

    #[test]
    fn drawer_anchors_directly_above_bottom_deskbar_on_tall_hidpi_displays() {
        let layout = DesktopLayout {
            screen_width: 2048.0,
            screen_height: 1280.0,
            deskbar_location: DeskbarLocation::Bottom,
            deskbar_left: 0.0,
            deskbar_top: 1244.0,
            deskbar_right: 2047.0,
            deskbar_bottom: 1279.0,
            deskbar_expanded: true,
        };
        let drawer = compute_drawer_rect(layout, 480.0);
        // Must sit flush 8px above Bottom Deskbar — never stranded at top of screen!
        assert_eq!(
            drawer.y + drawer.height,
            layout.deskbar_top - ANCHOR_GAP,
            "drawer bottom ({}) must meet Bottom Deskbar top - gap ({})",
            drawer.y + drawer.height,
            layout.deskbar_top - ANCHOR_GAP
        );
    }

    #[test]
    fn popover_anchors_below_top_deskbar() {
        let layout = DesktopLayout {
            deskbar_location: DeskbarLocation::Top,
            deskbar_left: 0.0,
            deskbar_top: 0.0,
            deskbar_right: 1279.0,
            deskbar_bottom: 29.0,
            ..DesktopLayout::default()
        };
        let pop = compute_popover_rect(layout, 360.0, 440.0);
        assert_eq!(pop.y, 30.0 + ANCHOR_GAP);
        let drawer = compute_drawer_rect(layout, 360.0);
        assert_eq!(drawer.y, 30.0 + ANCHOR_GAP);
    }

    #[test]
    fn hidpi_desktop_layout_divides_coordinates_by_scale() {
        let raw = renku_window::DesktopLayoutRaw {
            screen_width: 2560.0,
            screen_height: 1600.0,
            deskbar_location: 1,
            deskbar_left: 0.0,
            deskbar_top: 1540.0,
            deskbar_right: 2559.0,
            deskbar_bottom: 1599.0,
            deskbar_expanded: 1,
        };
        let layout = DesktopLayout::from_raw(raw, 2.0);
        assert_eq!(layout.screen_width, 1280.0);
        assert_eq!(layout.screen_height, 800.0);
        assert_eq!(layout.deskbar_top, 770.0);
    }

    #[test]
    fn shell_popover_flags_enable_native_compositor_shadow() {
        let flags = shell_popover_window_flags();
        assert!(flags.uses_bordered_shadow_look());
        assert_ne!(flags.0 & renku_window::WindowFlags::BORDERLESS.0, 0);
        assert_ne!(flags.0 & renku_window::WindowFlags::FLOATING.0, 0);
        assert_ne!(flags.0 & renku_window::WindowFlags::SHADOW.0, 0);
        assert_ne!(flags.0 & renku_window::WindowFlags::ALLOW_OFFSCREEN.0, 0);
        assert_eq!(flags.0 & renku_window::WindowFlags::DESKBAR.0, 0);
        assert_eq!(flags.0 & renku_window::WindowFlags::MATCH_SCREEN.0, 0);
    }

    #[test]
    fn vertical_deskbar_does_not_shrink_popover_max_height() {
        let vertical = DesktopLayout {
            screen_width: 1280.0,
            screen_height: 800.0,
            deskbar_location: DeskbarLocation::RightTop,
            deskbar_left: 1120.0,
            deskbar_top: 0.0,
            deskbar_right: 1279.0,
            deskbar_bottom: 799.0,
            deskbar_expanded: true,
        };
        assert_eq!(popover_max_height(vertical), 760.0);

        let bottom = DesktopLayout {
            deskbar_location: DeskbarLocation::Bottom,
            deskbar_top: 760.0,
            deskbar_bottom: 799.0,
            ..vertical
        };
        assert_eq!(popover_max_height(bottom), 721.0);
    }

    #[test]
    fn closest_screen_edge_picks_nearest_boundary_across_all_deskbar_layouts() {
        // Bottom Deskbar (h=40): rect sits 8px from Right edge vs 48px from Bottom -> Right
        let bottom = DesktopLayout {
            screen_width: 1440.0,
            screen_height: 900.0,
            deskbar_location: DeskbarLocation::Bottom,
            deskbar_left: 0.0,
            deskbar_top: 860.0,
            deskbar_right: 1439.0,
            deskbar_bottom: 899.0,
            deskbar_expanded: true,
        };
        let pop_b = compute_popover_rect(bottom, 360.0, 440.0);
        assert_eq!(closest_screen_edge(bottom, pop_b), ScreenEdge::Right);
        assert_eq!(
            slide_start_origin(bottom, pop_b, ScreenEdge::Right),
            (1440.0, pop_b.y)
        );
        let draw_b = compute_drawer_rect(bottom, 360.0);
        assert_eq!(closest_screen_edge(bottom, draw_b), ScreenEdge::Right);

        // Top Deskbar (h=36): rect sits 8px from Right edge vs 44px from Top -> Right
        let top = DesktopLayout {
            deskbar_location: DeskbarLocation::Top,
            deskbar_top: 0.0,
            deskbar_bottom: 35.0,
            ..bottom
        };
        let pop_t = compute_popover_rect(top, 360.0, 440.0);
        assert_eq!(closest_screen_edge(top, pop_t), ScreenEdge::Right);

        // RightTop vertical Deskbar (w=154): rect sits 8px from Top vs 162px from Right -> Top
        let right_top = DesktopLayout::default();
        let pop_rt = compute_popover_rect(right_top, 360.0, 440.0);
        assert_eq!(closest_screen_edge(right_top, pop_rt), ScreenEdge::Top);
        assert_eq!(
            slide_start_origin(right_top, pop_rt, ScreenEdge::Top),
            (pop_rt.x, -pop_rt.height)
        );

        // RightBottom vertical Deskbar: rect sits 8px from Bottom vs 162px from Right -> Bottom
        let right_bottom = DesktopLayout {
            deskbar_location: DeskbarLocation::RightBottom,
            deskbar_top: 620.0,
            deskbar_bottom: 799.0,
            ..right_top
        };
        let pop_rb = compute_popover_rect(right_bottom, 360.0, 440.0);
        assert_eq!(
            closest_screen_edge(right_bottom, pop_rb),
            ScreenEdge::Bottom
        );
        assert_eq!(
            slide_start_origin(right_bottom, pop_rb, ScreenEdge::Bottom),
            (pop_rb.x, right_bottom.screen_height)
        );

        // Left-edge anchored rect (x=8, y=200): closest boundary is Left
        let left_rect = SurfaceRect {
            x: 8.0,
            y: 200.0,
            width: 360.0,
            height: 440.0,
        };
        assert_eq!(closest_screen_edge(bottom, left_rect), ScreenEdge::Left);
        assert_eq!(
            slide_start_origin(bottom, left_rect, ScreenEdge::Left),
            (-360.0, 200.0)
        );
    }

    #[test]
    fn slide_interpolation_starts_at_boundary_eases_monotonically_and_snaps_to_target() {
        let target = SurfaceRect {
            x: 1072.0,
            y: 412.0,
            width: 360.0,
            height: 440.0,
        };
        let start = (1440.0, 412.0);
        assert_eq!(interpolate_slide_origin(start, target, 0.0), start);
        let mid = interpolate_slide_origin(start, target, 0.5);
        assert!(mid.0 < start.0 && mid.0 > target.x);
        assert_eq!(mid.1, target.y);
        // Ease-out cubic is faster than linear at t=0.5 (87.5% of travel done)
        assert!(mid.0 < (start.0 + target.x) * 0.5);
        assert_eq!(
            interpolate_slide_origin(start, target, 1.0),
            (target.x, target.y)
        );

        // Slide-out glides monotonically back from target to offscreen boundary
        assert_eq!(
            interpolate_slide_out_origin(target, start, 0.0),
            (target.x, target.y)
        );
        let mid_out = interpolate_slide_out_origin(target, start, 0.5);
        assert!(mid_out.0 > target.x && mid_out.0 < start.0);
        assert_eq!(interpolate_slide_out_origin(target, start, 1.0), start);
    }
}
