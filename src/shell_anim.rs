// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Shared macOS-style animation presets and pane-navigation state for
//! `RenkuShell` surfaces (Control Center and Notification Center), built on
//! [`renku_kit::animation`].

#![forbid(unsafe_code)]

use renku_kit::animation::{Edge, Motion, Transition, ms};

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
