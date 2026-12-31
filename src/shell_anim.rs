// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Shared macOS-style animation presets and pane-navigation state for
//! `RenkuShell` surfaces (Control Center and Notification Center), built on
//! [`renku_kit::animation`].

#![forbid(unsafe_code)]

use crate::anchor::{
    SurfaceRect, interpolate_slide_origin, interpolate_slide_out_between,
};
use renku_kit::animation::{Edge, Motion, Transition, ms};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Duration of native window slide-in from the closest screen boundary.
pub const WINDOW_SLIDE_IN_MS: u64 = 220;
/// Duration of native window slide-out back to the closest screen boundary.
pub const WINDOW_SLIDE_OUT_MS: u64 = 200;
/// Frame pacing interval for smooth 60 Hz compositor window moves.
pub const WINDOW_SLIDE_STEP_MS: u64 = 16;

/// Callback invoked by a floating shell surface when dismissing via Escape or
/// blur so the window slides smoothly back out to its screen boundary before
/// exiting.
pub type DismissSlideCallback = Rc<dyn Fn(&mut gpui::App)>;

/// Coordinates smooth native-window slide-in and slide-out transitions for
/// borderless shell popovers/drawers (Control Center & Notification Center).
///
/// Shares an idempotent `closing` guard so dismissing mid-slide cleanly cancels
/// any remaining slide-in steps instead of fighting the slide-out animation.
#[derive(Clone)]
pub struct WindowSlideController {
    platform: Rc<gpui_renku::RenkuPlatform>,
    handle: gpui::AnyWindowHandle,
    offscreen: Rc<Cell<(f32, f32)>>,
    target: Rc<Cell<SurfaceRect>>,
    slide_in_ms: u64,
    slide_out_ms: u64,
    closing: Rc<Cell<bool>>,
    slide_in_done: Rc<Cell<bool>>,
}

impl WindowSlideController {
    pub fn new(
        platform: Rc<gpui_renku::RenkuPlatform>,
        handle: gpui::AnyWindowHandle,
        offscreen: (f32, f32),
        target: SurfaceRect,
    ) -> Self {
        Self::new_with_durations(
            platform,
            handle,
            offscreen,
            target,
            WINDOW_SLIDE_IN_MS,
            WINDOW_SLIDE_OUT_MS,
        )
    }

    pub fn new_with_durations(
        platform: Rc<gpui_renku::RenkuPlatform>,
        handle: gpui::AnyWindowHandle,
        offscreen: (f32, f32),
        target: SurfaceRect,
        slide_in_ms: u64,
        slide_out_ms: u64,
    ) -> Self {
        Self {
            platform,
            handle,
            offscreen: Rc::new(Cell::new(offscreen)),
            target: Rc::new(Cell::new(target)),
            slide_in_ms: slide_in_ms.max(1),
            slide_out_ms: slide_out_ms.max(1),
            closing: Rc::new(Cell::new(false)),
            slide_in_done: Rc::new(Cell::new(false)),
        }
    }

    /// Updates the anchored resting rect and matching offscreen boundary after
    /// dynamic content height reconciliation (e.g. async SDK widgets settling).
    pub fn update_frame(&self, new_target: SurfaceRect, new_offscreen: (f32, f32)) {
        self.target.set(new_target);
        self.offscreen.set(new_offscreen);
        if self.slide_in_done.get() && !self.closing.get() {
            self.platform.set_window_frame(
                self.handle,
                new_target.x,
                new_target.y,
                new_target.width.round().max(1.0) as u32,
                new_target.height.round().max(1.0) as u32,
            );
        }
    }

    /// Drives the native window smoothly from `offscreen` to `target` over
    /// `slide_in_ms` using pure compositor `MoveTo` calls.
    pub fn start_slide_in(&self, cx: &mut gpui::App) {
        let platform = self.platform.clone();
        let handle = self.handle;
        let offscreen = self.offscreen.clone();
        let target = self.target.clone();
        let duration_ms = self.slide_in_ms;
        let closing = self.closing.clone();
        let slide_in_done = self.slide_in_done.clone();

        cx.spawn(async move |cx| {
            // Let Frame 1 finish presenting & revealing cleanly at the boundary.
            cx.background_executor()
                .timer(Duration::from_millis(8))
                .await;
            let started = Instant::now();
            let total_secs = (duration_ms as f32) / 1000.0;
            loop {
                if closing.get() {
                    return;
                }
                let t = (started.elapsed().as_secs_f32() / total_secs).clamp(0.0, 1.0);
                let (x, y) = interpolate_slide_origin(offscreen.get(), target.get(), t);
                platform.set_window_slide_position(handle, x, y);
                if t >= 1.0 {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(WINDOW_SLIDE_STEP_MS.min(duration_ms)))
                    .await;
            }
            if !closing.get() {
                slide_in_done.set(true);
                let final_t = target.get();
                platform.set_window_frame(
                    handle,
                    final_t.x,
                    final_t.y,
                    final_t.width.round().max(1.0) as u32,
                    final_t.height.round().max(1.0) as u32,
                );
            }
        })
        .detach();
    }

    /// Returns an idempotent dismiss callback that smoothly glides the window
    /// from its current position back to `offscreen` over `slide_out_ms` before
    /// calling `cx.quit()`.
    pub fn dismiss_callback(&self) -> DismissSlideCallback {
        let platform = self.platform.clone();
        let handle = self.handle;
        let target = self.target.clone();
        let offscreen = self.offscreen.clone();
        let duration_ms = self.slide_out_ms;
        let closing = self.closing.clone();

        Rc::new(move |cx: &mut gpui::App| {
            if closing.replace(true) {
                return;
            }
            let platform = platform.clone();
            let cur_target = target.get();
            let end = offscreen.get();
            let start_pos = platform
                .window_origin(handle)
                .unwrap_or((cur_target.x, cur_target.y));
            cx.spawn(async move |cx| {
                let started = Instant::now();
                let total_secs = (duration_ms as f32) / 1000.0;
                loop {
                    let t = (started.elapsed().as_secs_f32() / total_secs).clamp(0.0, 1.0);
                    let (x, y) = interpolate_slide_out_between(start_pos, end, t);
                    platform.set_window_slide_position(handle, x, y);
                    if t >= 1.0 {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(WINDOW_SLIDE_STEP_MS.min(duration_ms)))
                        .await;
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        })
    }

    /// Intercepts external native quit requests (`B_QUIT_REQUESTED` from Deskbar
    /// toggle clicks or sibling panel switches) so the window slides smoothly
    /// off-screen before terminating instead of vanishing abruptly.
    pub fn register_external_quit_handler(&self, cx: &mut gpui::App) {
        let dismiss = self.dismiss_callback();
        let closing = self.closing.clone();
        let async_cx = cx.to_async();
        self.platform.on_external_quit_request(Box::new(move || {
            if !closing.get() {
                let dismiss = dismiss.clone();
                let async_cx = async_cx.clone();
                async_cx
                    .spawn(async move |cx| {
                        cx.update(|cx| dismiss(cx));
                    })
                    .detach();
            }
            false
        }));
    }
}

/// Subtle opacity settle for inner content while the native window itself
/// physically slides in from the closest screen boundary (avoids conflicting
/// double-displacement inside the sliding frame).
pub fn window_slide_content_transition() -> Transition {
    Transition::opacity_from(0.85)
}

/// Direction of the most recent pane transition inside a multi-pane popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneNavDirection {
    /// Initial surface mount (top-edge drop + fade).
    Initial,
    /// Drilling into a detail sub-pane (slides in from trailing edge).
    Forward,
    /// Returning back to the root grid (slides in from leading edge).
    Back,
}

/// Pure, deterministic pane-navigation tracker pairing the active pane with a
/// monotonic transition generation and travel direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneNavState<P: Copy + PartialEq> {
    root: P,
    current: P,
    generation: u64,
    direction: PaneNavDirection,
}

impl<P: Copy + PartialEq> PaneNavState<P> {
    /// Creates a navigation tracker starting on `initial` with `root` as the
    /// home pane (returning to `root` uses [`PaneNavDirection::Back`]).
    #[inline]
    pub const fn new(root: P, initial: P) -> Self {
        Self {
            root,
            current: initial,
            generation: 0,
            direction: PaneNavDirection::Initial,
        }
    }

    #[inline]
    pub const fn current(&self) -> P {
        self.current
    }

    #[inline]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    #[inline]
    pub const fn direction(&self) -> PaneNavDirection {
        self.direction
    }

    /// Transitions to `next`. Returns `false` without bumping `generation` when
    /// already on `next` so live refreshes never replay transitions.
    pub fn navigate(&mut self, next: P) -> bool {
        if self.current == next {
            return false;
        }
        self.direction = if next == self.root {
            PaneNavDirection::Back
        } else {
            PaneNavDirection::Forward
        };
        self.current = next;
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

/// Control Center initial popover content reveal (subtle top drop + soft fade).
pub fn popover_appear_transition() -> Transition {
    Transition::move_edge(Edge::Top, 10.0).combined(Transition::opacity_from(0.45))
}

/// Notification Center initial drawer reveal (trailing-edge slide + fade).
pub fn drawer_appear_transition() -> Transition {
    Transition::move_edge(Edge::Trailing, 22.0).combined(Transition::opacity_from(0.45))
}

/// Motion for Notification Center initial drawer reveal (guards Frame-1 upload).
pub fn drawer_appear_motion() -> Motion {
    Motion::ease_out_cubic(ms(180)).warmup_frames(1)
}

/// Directional transition for Control Center root and detail sub-panes.
///
/// Uses `Transition::opacity_from(0.55)` so the incoming pane is immediately
/// legible on Frame 0 instead of flashing blank grey during GPU frame upload.
pub fn pane_transition(direction: PaneNavDirection) -> Transition {
    match direction {
        PaneNavDirection::Initial => popover_appear_transition(),
        PaneNavDirection::Forward => {
            Transition::move_edge(Edge::Trailing, 18.0).combined(Transition::opacity_from(0.55))
        }
        PaneNavDirection::Back => {
            Transition::move_edge(Edge::Leading, 16.0).combined(Transition::opacity_from(0.55))
        }
    }
}

/// Motion paired with [`pane_transition`].
pub fn pane_motion(direction: PaneNavDirection) -> Motion {
    match direction {
        PaneNavDirection::Initial => Motion::ease_out(ms(160)).warmup_frames(1),
        PaneNavDirection::Forward | PaneNavDirection::Back => Motion::ease_out_cubic(ms(150)),
    }
}

/// Subtle downward glide + fade for collapsible shell sections (Today, DND presets).
pub fn section_reveal_transition() -> Transition {
    Transition::move_edge(Edge::Top, 8.0).combined(Transition::opacity_from(0.45))
}

/// Motion paired with [`section_reveal_transition`].
pub fn section_reveal_motion() -> Motion {
    Motion::ease_out(ms(160))
}

/// Crisp background/border color fade for shell toggle tiles and filter pills.
pub fn toggle_bg_motion() -> Motion {
    Motion::ease_out(ms(150))
}

/// Smooth zero-overshoot spring for live SDK telemetry meter fill bars.
pub fn meter_fill_motion() -> Motion {
    Motion::smooth()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_nav_generation_wraps_cleanly_at_u64_max() {
        let mut nav = PaneNavState {
            root: 0u8,
            current: 0u8,
            generation: u64::MAX,
            direction: PaneNavDirection::Initial,
        };
        assert!(nav.navigate(1));
        assert_eq!(nav.generation(), 0);
        assert_eq!(nav.direction(), PaneNavDirection::Forward);
    }
}
