// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Two-phase Notification Center exit animation engine:
//! 1. Slide exiting notification/group card(s) smoothly to the left while fading out.
//! 2. Once the left-slide finishes, smoothly collapse their vertical slot height
//!    (and card gap) to zero so cards below glide smoothly back up with zero jump.

#![forbid(unsafe_code)]

use crate::notifications::{NotificationItem, VisibleNotificationCard, notification_app_key};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Standard vertical spacing between notification cards (matches render layout).
pub const CARD_GAP_PX: f32 = 8.0;
/// Duration of Phase 1 (slide card(s) out to the left).
pub const SLIDE_DURATION: Duration = Duration::from_millis(220);
/// Duration of Phase 2 (collapse slot height + gap so cards below scroll up).
pub const COLLAPSE_DURATION: Duration = Duration::from_millis(180);

const MIN_FALLBACK_HEIGHT_PX: f32 = 40.0;
const MAX_CARD_HEIGHT_PX: f32 = 2000.0;
const DEFAULT_SLIDE_DISTANCE_PX: f32 = 340.0;
const MAX_SLIDE_DISTANCE_PX: f32 = 4000.0;
const MAX_ACTIVE_BATCHES: usize = 64;

/// Deferred state removal action associated with an exiting batch of cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingExitAction {
    MuteApp { app_key: String },
    DismissGroup { group: String },
    DismissEntry { id: i64 },
}

/// Active phase of a card's exit animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitPhase {
    SlidingLeft,
    CollapsingUp,
}

/// Per-frame visual pose for an exiting notification card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardExitPose {
    pub phase: ExitPhase,
    /// Horizontal offset in logical pixels (`0.0` -> `-slide_distance`).
    pub offset_x: f32,
    /// Opacity (`1.0` -> `0.0` across Phase 1; `0.0` during Phase 2).
    pub opacity: f32,
    /// Explicit wrapper height during Phase 2 (`None` during Phase 1 to preserve natural height).
    pub collapse_height: Option<f32>,
    /// Bottom gap spacing in logical pixels (`CARD_GAP_PX` in Phase 1, `CARD_GAP_PX -> 0.0` in Phase 2).
    pub gap_bottom: f32,
}

#[derive(Debug, Clone)]
struct ExitBatch {
    action: PendingExitAction,
    card_ids: Vec<i64>,
    card_heights: HashMap<i64, f32>,
    fallback_height: f32,
    collapse_slot: bool,
    started_at: Instant,
}

impl ExitBatch {
    fn total_duration(&self) -> Duration {
        if self.collapse_slot {
            SLIDE_DURATION + COLLAPSE_DURATION
        } else {
            SLIDE_DURATION
        }
    }

    fn is_finished(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) >= self.total_duration()
    }

    fn pose(&self, id: i64, now: Instant, slide_distance: f32) -> CardExitPose {
        let elapsed = now.saturating_duration_since(self.started_at);
        let dist = sanitize_slide_distance(slide_distance);

        if elapsed < SLIDE_DURATION {
            let t = (elapsed.as_secs_f32() / SLIDE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            let eased = ease_out_cubic(t);
            return CardExitPose {
                phase: ExitPhase::SlidingLeft,
                offset_x: -(eased * dist),
                opacity: (1.0 - eased * 0.92).clamp(0.0, 1.0),
                collapse_height: None,
                gap_bottom: CARD_GAP_PX,
            };
        }

        if !self.collapse_slot {
            return CardExitPose {
                phase: ExitPhase::SlidingLeft,
                offset_x: -dist,
                opacity: 0.0,
                collapse_height: None,
                gap_bottom: CARD_GAP_PX,
            };
        }

        let col_elapsed = elapsed.saturating_sub(SLIDE_DURATION);
        let t = (col_elapsed.as_secs_f32() / COLLAPSE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let remaining = (1.0 - ease_out_cubic(t)).clamp(0.0, 1.0);
        let base_h = self
            .card_heights
            .get(&id)
            .copied()
            .filter(|h| h.is_finite() && *h > 0.0)
            .unwrap_or(self.fallback_height);

        CardExitPose {
            phase: ExitPhase::CollapsingUp,
            offset_x: -dist,
            opacity: 0.0,
            collapse_height: Some((base_h * remaining).max(0.0)),
            gap_bottom: (CARD_GAP_PX * remaining).max(0.0),
        }
    }
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[inline]
fn sanitize_height(h: f32, fallback: f32) -> f32 {
    if h.is_finite() && h > 0.0 {
        h.clamp(1.0, MAX_CARD_HEIGHT_PX)
    } else {
        fallback
    }
}

#[inline]
fn sanitize_slide_distance(dist: f32) -> f32 {
    if dist.is_finite() && dist > 0.0 {
        dist.clamp(64.0, MAX_SLIDE_DISTANCE_PX)
    } else {
        DEFAULT_SLIDE_DISTANCE_PX
    }
}

/// Canonical group display name matching `group_notifications`.
fn normalized_group_name(item: &NotificationItem) -> &str {
    let trimmed = item.group.trim();
    if trimmed.is_empty() {
        "System"
    } else {
        item.group.as_str()
    }
}

/// Single-source-of-truth predicate deciding whether `item` belongs to `action`.
/// Shared between exit target selection and post-animation local model commit.
pub fn item_matches_exit_action(item: &NotificationItem, action: &PendingExitAction) -> bool {
    match action {
        PendingExitAction::MuteApp { app_key } => {
            item.source_sig.trim() == app_key
                || item.group.trim() == app_key
                || normalized_group_name(item) == app_key
                || notification_app_key(item) == *app_key
        }
        PendingExitAction::DismissGroup { group } => {
            normalized_group_name(item) == group || item.group == *group
        }
        PendingExitAction::DismissEntry { id } => item.id == *id,
    }
}

/// Selects the visible card IDs affected by `action` and determines whether
/// Phase 2 (vertical collapse so cards below glide up) should run after the
/// left-slide completes.
pub fn select_exit_targets(
    visible_cards: &[VisibleNotificationCard],
    action: &PendingExitAction,
) -> (Vec<i64>, bool) {
    let mut matched_indices: Vec<usize> = Vec::new();
    let mut matched_ids: Vec<i64> = Vec::new();

    for (idx, card) in visible_cards.iter().enumerate() {
        let matches = item_matches_exit_action(&card.item, action)
            || matches!(
                action,
                PendingExitAction::DismissGroup { group } if card.group_name == *group
            );
        if matches {
            matched_indices.push(idx);
            matched_ids.push(card.item.id);
        }
    }

    if matched_indices.is_empty() {
        return (Vec::new(), false);
    }

    // Dismissing the top notification of a collapsed multi-item group reveals the
    // next notification inside the same group slot, so slide left without
    // collapsing the slot to zero.
    if matches!(action, PendingExitAction::DismissEntry { .. })
        && matched_indices.len() == 1
        && visible_cards[matched_indices[0]].collapsed_extra > 0
    {
        return (matched_ids, false);
    }

    let matched_set: HashSet<usize> = matched_indices.iter().copied().collect();
    let first_idx = matched_indices[0];
    let has_cards_below =
        (first_idx + 1..visible_cards.len()).any(|j| !matched_set.contains(&j));
    (matched_ids, has_cards_below)
}

/// Tracks active two-phase exit animations for notifications and groups.
#[derive(Debug, Default)]
pub struct NotificationExitQueue {
    batches: Vec<ExitBatch>,
}

impl NotificationExitQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    pub fn has_active(&self) -> bool {
        !self.batches.is_empty()
    }

    pub fn is_card_exiting(&self, id: i64) -> bool {
        self.batches.iter().any(|b| b.card_ids.contains(&id))
    }

    pub fn exiting_count_in(&self, ids: impl IntoIterator<Item = i64>) -> usize {
        ids.into_iter().filter(|&id| self.is_card_exiting(id)).count()
    }

    /// Starts an exit animation batch for `card_ids`. Returns `false` if
    /// `card_ids` is empty or overlaps an already-exiting card or action.
    pub fn start_exit(
        &mut self,
        action: PendingExitAction,
        card_ids: Vec<i64>,
        card_heights: HashMap<i64, f32>,
        fallback_height: f32,
        collapse_slot: bool,
        now: Instant,
    ) -> bool {
        if card_ids.is_empty() || self.batches.len() >= MAX_ACTIVE_BATCHES {
            return false;
        }
        if self.batches.iter().any(|b| {
            b.action == action || card_ids.iter().any(|id| b.card_ids.contains(id))
        }) {
            return false;
        }

        let safe_fallback = sanitize_height(fallback_height, MIN_FALLBACK_HEIGHT_PX);
        let safe_heights: HashMap<i64, f32> = card_ids
            .iter()
            .map(|&id| {
                let h = card_heights
                    .get(&id)
                    .copied()
                    .map(|v| sanitize_height(v, safe_fallback))
                    .unwrap_or(safe_fallback);
                (id, h)
            })
            .collect();

        self.batches.push(ExitBatch {
            action,
            card_ids,
            card_heights: safe_heights,
            fallback_height: safe_fallback,
            collapse_slot,
            started_at: now,
        });
        true
    }

    /// Computes the current animation pose for `id` if it is exiting.
    pub fn pose_for(&self, id: i64, now: Instant, slide_distance: f32) -> Option<CardExitPose> {
        self.batches
            .iter()
            .find(|b| b.card_ids.contains(&id))
            .map(|b| b.pose(id, now, slide_distance))
    }

    /// Removes and returns all batches whose exit animation has finished at `now`.
    pub fn take_completed(&mut self, now: Instant) -> Vec<PendingExitAction> {
        let mut completed = Vec::new();
        let mut remaining = Vec::with_capacity(self.batches.len());
        for batch in self.batches.drain(..) {
            if batch.is_finished(now) {
                completed.push(batch.action);
            } else {
                remaining.push(batch);
            }
        }
        self.batches = remaining;
        completed
    }

    /// Flushes and returns all pending exit actions in FIFO order (e.g., when
    /// switching filter tabs or clearing the list mid-animation).
    pub fn drain_all(&mut self) -> Vec<PendingExitAction> {
        self.batches.drain(..).map(|b| b.action).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::{NotificationItem, NotificationKind, build_visible_cards};

    fn sample_item(id: i64, group: &str, sig: &str, ts: i64) -> NotificationItem {
        NotificationItem {
            id,
            timestamp: ts,
            kind: NotificationKind::Information,
            group: group.to_string(),
            title: format!("Title {id}"),
            content: "Body".to_string(),
            source_sig: sig.to_string(),
            source_name: group.to_string(),
            on_click_app: String::new(),
            read: false,
        }
    }

    #[test]
    fn single_card_slides_left_then_collapses_height_and_gap_to_zero() {
        let mut queue = NotificationExitQueue::new();
        let t0 = Instant::now();
        let mut heights = HashMap::new();
        heights.insert(10, 96.0);

        assert!(queue.start_exit(
            PendingExitAction::DismissEntry { id: 10 },
            vec![10],
            heights,
            80.0,
            true,
            t0,
        ));
        assert!(queue.has_active());
        assert!(queue.is_card_exiting(10));

        // Start of Phase 1: at rest horizontally, natural height preserved, full gap
        let p0 = queue.pose_for(10, t0, 340.0).expect("pose at t0");
        assert_eq!(p0.phase, ExitPhase::SlidingLeft);
        assert!((p0.offset_x - 0.0).abs() < 1e-3);
        assert!((p0.opacity - 1.0).abs() < 1e-3);
        assert_eq!(p0.collapse_height, None);
        assert!((p0.gap_bottom - CARD_GAP_PX).abs() < 1e-3);

        // Mid Phase 1 (110ms): moving left (negative X), fading, STILL not collapsing height
        let p_mid_slide = queue
            .pose_for(10, t0 + Duration::from_millis(110), 340.0)
            .expect("pose mid-slide");
        assert_eq!(p_mid_slide.phase, ExitPhase::SlidingLeft);
        assert!(p_mid_slide.offset_x < -100.0 && p_mid_slide.offset_x > -340.0);
        assert!(p_mid_slide.opacity > 0.0 && p_mid_slide.opacity < 1.0);
        assert_eq!(p_mid_slide.collapse_height, None);
        assert!((p_mid_slide.gap_bottom - CARD_GAP_PX).abs() < 1e-3);

        // Boundary of Phase 1 -> Phase 2 (220ms): fully slid left, height starts at exact 96.0 (0px jump)
        let p_boundary = queue
            .pose_for(10, t0 + SLIDE_DURATION, 340.0)
            .expect("pose at phase boundary");
        assert_eq!(p_boundary.phase, ExitPhase::CollapsingUp);
        assert!((p_boundary.offset_x - (-340.0)).abs() < 1e-2);
        assert_eq!(p_boundary.opacity, 0.0);
        assert!((p_boundary.collapse_height.unwrap() - 96.0).abs() < 1e-2);
        assert!((p_boundary.gap_bottom - CARD_GAP_PX).abs() < 1e-2);

        // Mid Phase 2 (220ms + 90ms): height and gap both shrinking smoothly toward 0
        let p_mid_collapse = queue
            .pose_for(10, t0 + SLIDE_DURATION + Duration::from_millis(90), 340.0)
            .expect("pose mid-collapse");
        assert_eq!(p_mid_collapse.phase, ExitPhase::CollapsingUp);
        let h_mid = p_mid_collapse.collapse_height.unwrap();
        assert!(h_mid > 0.0 && h_mid < 96.0);
        assert!(p_mid_collapse.gap_bottom > 0.0 && p_mid_collapse.gap_bottom < CARD_GAP_PX);

        // Not completed before SLIDE_DURATION + COLLAPSE_DURATION
        assert!(queue
            .take_completed(t0 + SLIDE_DURATION + COLLAPSE_DURATION - Duration::from_millis(1))
            .is_empty());

        // Completes cleanly at SLIDE_DURATION + COLLAPSE_DURATION
        let done = queue.take_completed(t0 + SLIDE_DURATION + COLLAPSE_DURATION);
        assert_eq!(done, vec![PendingExitAction::DismissEntry { id: 10 }]);
        assert!(queue.is_empty());
        assert!(!queue.is_card_exiting(10));
    }

    #[test]
    fn muting_group_animates_all_visible_cards_together_and_deduplicates_reclicks() {
        let mut queue = NotificationExitQueue::new();
        let t0 = Instant::now();
        let mut heights = HashMap::new();
        heights.insert(1, 88.0);
        heights.insert(2, 112.0);

        let started = queue.start_exit(
            PendingExitAction::MuteApp {
                app_key: "application/x-vnd.Be-MAIL".into(),
            },
            vec![1, 2],
            heights.clone(),
            80.0,
            true,
            t0,
        );
        assert!(started);

        // Re-clicking Mute or Dismiss on any exiting card must be ignored
        assert!(!queue.start_exit(
            PendingExitAction::MuteApp {
                app_key: "application/x-vnd.Be-MAIL".into(),
            },
            vec![1, 2],
            heights,
            80.0,
            true,
            t0 + Duration::from_millis(30),
        ));
        assert!(!queue.start_exit(
            PendingExitAction::DismissEntry { id: 2 },
            vec![2],
            HashMap::new(),
            80.0,
            true,
            t0 + Duration::from_millis(30),
        ));

        assert_eq!(queue.exiting_count_in([1, 2, 3, 4]), 2);

        // Both cards share the exact same slide offset in Phase 1 and distinct measured heights in Phase 2
        let t_slide = t0 + Duration::from_millis(100);
        let p1 = queue.pose_for(1, t_slide, 320.0).unwrap();
        let p2 = queue.pose_for(2, t_slide, 320.0).unwrap();
        assert!((p1.offset_x - p2.offset_x).abs() < 1e-3);

        let t_col = t0 + SLIDE_DURATION + Duration::from_millis(60);
        let c1 = queue.pose_for(1, t_col, 320.0).unwrap();
        let c2 = queue.pose_for(2, t_col, 320.0).unwrap();
        assert!(c2.collapse_height.unwrap() > c1.collapse_height.unwrap());
    }

    #[test]
    fn non_collapsing_exit_completes_right_after_slide_phase() {
        let mut queue = NotificationExitQueue::new();
        let t0 = Instant::now();
        assert!(queue.start_exit(
            PendingExitAction::DismissEntry { id: 7 },
            vec![7],
            HashMap::new(),
            84.0,
            false,
            t0,
        ));
        assert!(queue
            .take_completed(t0 + SLIDE_DURATION - Duration::from_millis(1))
            .is_empty());
        let done = queue.take_completed(t0 + SLIDE_DURATION);
        assert_eq!(done, vec![PendingExitAction::DismissEntry { id: 7 }]);
        assert!(queue.is_empty());
    }

    #[test]
    fn concurrent_exits_complete_in_order_and_drain_all_flushes_pending_actions() {
        let mut queue = NotificationExitQueue::new();
        let t0 = Instant::now();
        assert!(queue.start_exit(
            PendingExitAction::DismissGroup {
                group: "Mail".into(),
            },
            vec![1],
            HashMap::new(),
            80.0,
            true,
            t0,
        ));
        assert!(queue.start_exit(
            PendingExitAction::DismissEntry { id: 2 },
            vec![2],
            HashMap::new(),
            80.0,
            true,
            t0 + Duration::from_millis(120),
        ));

        let done_first = queue.take_completed(t0 + SLIDE_DURATION + COLLAPSE_DURATION);
        assert_eq!(
            done_first,
            vec![PendingExitAction::DismissGroup {
                group: "Mail".into(),
            }]
        );
        assert!(queue.is_card_exiting(2));

        // Flushing (e.g., on filter switch or Clear All) returns remaining pending action
        let flushed = queue.drain_all();
        assert_eq!(flushed, vec![PendingExitAction::DismissEntry { id: 2 }]);
        assert!(queue.is_empty());
    }

    #[test]
    fn sanitizes_non_finite_and_negative_dimensions_without_nan() {
        let mut queue = NotificationExitQueue::new();
        let t0 = Instant::now();
        let mut bad_heights = HashMap::new();
        bad_heights.insert(5, f32::NAN);

        assert!(queue.start_exit(
            PendingExitAction::DismissEntry { id: 5 },
            vec![5],
            bad_heights,
            -20.0,
            true,
            t0,
        ));
        let pose_slide = queue
            .pose_for(5, t0 + Duration::from_millis(50), f32::NAN)
            .unwrap();
        assert!(pose_slide.offset_x.is_finite());
        assert!(pose_slide.opacity.is_finite());

        let pose_col = queue
            .pose_for(5, t0 + SLIDE_DURATION + Duration::from_millis(50), -50.0)
            .unwrap();
        assert!(pose_col.collapse_height.unwrap().is_finite());
        assert!(pose_col.collapse_height.unwrap() >= 0.0);
        assert!(pose_col.gap_bottom.is_finite());
    }

    #[test]
    fn select_exit_targets_handles_groups_collapsed_stacks_and_bottom_cards() {
        let entries = vec![
            sample_item(4, "Mail", "application/x-vnd.Be-MAIL", 400),
            sample_item(3, "Mail", "application/x-vnd.Be-MAIL", 350),
            sample_item(2, "Build", "application/x-vnd.RenkuOS-Build", 300),
            sample_item(1, "System", "", 200),
        ];

        // Collapsed view: [Mail(#4, +1 more), Build(#2), System(#1)]
        let collapsed = build_visible_cards(&entries, &HashSet::new());
        // Muting Mail removes the entire Mail slot, with Build & System below -> collapse_slot = true
        let (ids, collapse) = select_exit_targets(
            &collapsed,
            &PendingExitAction::MuteApp {
                app_key: "application/x-vnd.Be-MAIL".into(),
            },
        );
        assert_eq!(ids, vec![4]);
        assert!(collapse);

        // Dismissing only the top entry of a collapsed Mail stack reveals #3 in same slot -> collapse_slot = false
        let (ids, collapse) =
            select_exit_targets(&collapsed, &PendingExitAction::DismissEntry { id: 4 });
        assert_eq!(ids, vec![4]);
        assert!(!collapse);

        // Dismissing the bottom card (System #1) has no cards below -> collapse_slot = false
        let (ids, collapse) =
            select_exit_targets(&collapsed, &PendingExitAction::DismissEntry { id: 1 });
        assert_eq!(ids, vec![1]);
        assert!(!collapse);

        // Expanded Mail view: [Mail(#4), Mail(#3), Build(#2), System(#1)]
        let mut exp = HashSet::new();
        exp.insert("Mail".to_string());
        let expanded = build_visible_cards(&entries, &exp);
        let (ids, collapse) = select_exit_targets(
            &expanded,
            &PendingExitAction::DismissGroup {
                group: "Mail".into(),
            },
        );
        assert_eq!(ids, vec![4, 3]);
        assert!(collapse);

        // Empty-group notifications normalize to "System" consistently across selection & commit
        let empty_grp_entries = vec![
            sample_item(10, "", "", 500),
            sample_item(11, "  ", "  ", 450),
            sample_item(12, "Build", "application/x-vnd.RenkuOS-Build", 300),
        ];
        let sys_action = PendingExitAction::DismissGroup {
            group: "System".into(),
        };
        let vis = build_visible_cards(&empty_grp_entries, &HashSet::new());
        let (ids, collapse) = select_exit_targets(&vis, &sys_action);
        assert_eq!(ids, vec![10]);
        assert!(collapse);
        assert!(item_matches_exit_action(&empty_grp_entries[0], &sys_action));
        assert!(item_matches_exit_action(&empty_grp_entries[1], &sys_action));
        assert!(!item_matches_exit_action(&empty_grp_entries[2], &sys_action));
    }
}
