// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{
    Bounds, Context, FocusHandle, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    RenderImage, ScrollDelta, ScrollEvent, Window,
};
use image::{Frame, RgbaImage};
use renku_kit::{HaikuTheme, ScrollBarState};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{dismiss_if_running, pid_file_for};
use renku_shell::layout::{DndPreset, compute_dnd_until};
use renku_shell::live_sync::{self, DragGuards, SystemEvents};
use renku_shell::notification_anim::{
    NotificationExitQueue, PendingExitAction, item_matches_exit_action, select_exit_targets,
};
use renku_shell::notifications::{
    NotificationFilter, NotificationItem, NotificationKind, NotificationSnapshot,
    VisibleNotificationCard, build_visible_cards, filter_notifications,
};
use renku_shell::plugins::{
    self, ControlWidget, ControlWidgetKind, CustomizedNotifications, ResolvedNotificationAction,
};
use renku_shell::status::{SystemStatus, current_unix_secs};
use smallvec::smallvec;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const BASE_DRAWER_WIDTH: f32 = 360.0;
pub(crate) const BASE_DRAWER_MAX_HEIGHT: f32 = 560.0;
const MAX_APP_ICONS: usize = 128;

pub(crate) struct NotificationCenterView {
    pub(crate) theme: HaikuTheme,
    pub(crate) catalog: Catalog,
    pub(crate) snapshot: NotificationSnapshot,
    pub(crate) customized: CustomizedNotifications,
    pub(crate) visible_cards: Vec<VisibleNotificationCard>,
    pub(crate) unread_total: usize,
    pub(crate) important_total: usize,
    pub(crate) today_widgets: Vec<ControlWidget>,
    pub(crate) today_widget_gen: HashMap<String, u64>,
    pub(crate) today_expanded: bool,
    pub(crate) today_user_toggled: bool,
    pub(crate) status: SystemStatus,
    pub(crate) filter: NotificationFilter,
    pub(crate) show_muted_view: bool,
    pub(crate) show_dnd_presets: bool,
    pub(crate) app_icons: HashMap<String, Option<Arc<RenderImage>>>,
    pub(crate) app_icon_order: VecDeque<String>,
    pub(crate) stale_images: Vec<Arc<RenderImage>>,
    pub(crate) expanded_groups: HashSet<String>,
    pub(crate) exit_queue: NotificationExitQueue,
    pub(crate) measured_card_heights: HashMap<i64, f32>,
    pub(crate) measured_list_width: f32,
    pub(crate) pending_reload: bool,
    pub(crate) scrollbar: ScrollBarState,
    pub(crate) scrollbar_travel_px: f32,
    pub(crate) reload_gen: u64,
    pub(crate) preview_sample: bool,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) opened_at: Instant,
    pub(crate) drawer_height: f32,
    pub(crate) dismiss_on_blur: bool,
    pub(crate) dismiss_slide: Option<renku_shell::shell_anim::DismissSlideCallback>,
    #[cfg(test)]
    pub(crate) test_rects: std::rc::Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
}

impl Drop for NotificationCenterView {
    fn drop(&mut self) {
        bridge::system_watcher_stop();
    }
}

fn load_icon_render_image(sig: &str, dim: u32) -> Option<Arc<RenderImage>> {
    if sig.trim().is_empty() {
        return None;
    }
    let bgra = bridge::load_app_icon_bgra(sig, dim)?;
    let img = RgbaImage::from_raw(dim, dim, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(img)])))
}

fn sample_notifications() -> Vec<NotificationItem> {
    let now = current_unix_secs();
    vec![
        NotificationItem {
            id: 9001,
            timestamp: now - 45,
            kind: NotificationKind::Information,
            group: "Build".to_string(),
            title: "RenkuOS Build Succeeded".to_string(),
            content: "x86_64 .hpkg packaged cleanly in 14s.".to_string(),
            source_sig: "application/x-vnd.RenkuOS-Build".to_string(),
            source_name: "Build".to_string(),
            on_click_app: String::new(),
            read: false,
        },
        NotificationItem {
            id: 9002,
            timestamp: now - 240,
            kind: NotificationKind::Important,
            group: "Mail".to_string(),
            title: "Urgent: Release Review".to_string(),
            content: "PR #4 and #5 are ready for sign-off.".to_string(),
            source_sig: "application/x-vnd.Be-MAIL".to_string(),
            source_name: "Mail".to_string(),
            on_click_app: String::new(),
            read: false,
        },
        NotificationItem {
            id: 9003,
            timestamp: now - 900,
            kind: NotificationKind::Information,
            group: "RenkuOS".to_string(),
            title: "Welcome to RenkuShell".to_string(),
            content: "Notification customization rules are active.".to_string(),
            source_sig: "application/x-vnd.RenkuOS-Shell".to_string(),
            source_name: "RenkuOS".to_string(),
            on_click_app: String::new(),
            read: true,
        },
    ]
}

impl NotificationCenterView {
    pub(crate) fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        drawer_height: f32,
        dismiss_on_blur: bool,
        preview_sample: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let status = SystemStatus {
            dark_mode: theme.is_dark(),
            ..Default::default()
        };

        let mut snapshot = NotificationSnapshot {
            server_available: true,
            ..Default::default()
        };
        if preview_sample {
            snapshot.entries = sample_notifications();
        }

        cx.observe_window_appearance(window, |this, _win, cx| {
            this.theme = HaikuTheme::from_system();
            this.status.dark_mode = this.theme.is_dark();
            cx.notify();
        })
        .detach();

        cx.observe_window_activation(window, |this, win, cx| {
            if this.dismiss_on_blur
                && !win.is_window_active()
                && !this.scrollbar.is_dragging()
                && this.opened_at.elapsed() > Duration::from_millis(350)
            {
                this.dismiss_window(cx);
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let mut view = Self {
            theme,
            catalog,
            snapshot,
            customized: CustomizedNotifications::default(),
            visible_cards: Vec::new(),
            unread_total: 0,
            important_total: 0,
            today_widgets: Vec::new(),
            today_widget_gen: HashMap::new(),
            today_expanded: true,
            today_user_toggled: false,
            status,
            filter: NotificationFilter::All,
            show_muted_view: false,
            show_dnd_presets: false,
            app_icons: HashMap::new(),
            app_icon_order: VecDeque::new(),
            stale_images: Vec::new(),
            expanded_groups: HashSet::new(),
            exit_queue: NotificationExitQueue::new(),
            measured_card_heights: HashMap::new(),
            measured_list_width: BASE_DRAWER_WIDTH - 24.0,
            pending_reload: false,
            scrollbar: ScrollBarState::new(),
            scrollbar_travel_px: 0.0,
            reload_gen: 0,
            preview_sample,
            focus_handle,
            opened_at: Instant::now(),
            drawer_height,
            dismiss_on_blur,
            dismiss_slide: None,
            #[cfg(test)]
            test_rects: std::rc::Rc::new(std::cell::RefCell::new(HashMap::new())),
        };
        view.customized.entries = view.snapshot.entries.clone();
        view.rebuild_visible_cards();
        // Load live notifications, plugins, Today widgets, and app icons asynchronously
        // so opening the drawer never stalls the UI thread.
        view.reload(cx);
        view.start_live_sync(cx);
        view
    }

    /// Recomputes cached filtered/grouped cards and tab badge counts whenever
    /// underlying entries, filter, or expanded groups mutate.
    pub(crate) fn rebuild_visible_cards(&mut self) {
        self.unread_total = self.customized.entries.iter().filter(|e| !e.read).count();
        self.important_total = self
            .customized
            .entries
            .iter()
            .filter(|e| matches!(e.kind, NotificationKind::Important | NotificationKind::Error))
            .count();
        let filtered = filter_notifications(&self.customized.entries, self.filter);
        self.visible_cards = build_visible_cards(&filtered, &self.expanded_groups);
        // Progressive disclosure: when several notifications are waiting and the
        // user hasn't manually toggled Today, collapse Today to its crisp 1-line
        // summary bar so notifications get generous immediate vertical room.
        if !self.today_user_toggled && self.visible_cards.len() >= 3 {
            self.today_expanded = false;
        }
        let active_ids: HashSet<i64> = self.visible_cards.iter().map(|c| c.item.id).collect();
        self.measured_card_heights
            .retain(|&id, _| active_ids.contains(&id) || self.exit_queue.is_card_exiting(id));
    }

    pub(crate) fn estimated_card_height(&self) -> f32 {
        (self.theme.metrics().plain_font * 6.0).max(76.0)
    }

    pub(crate) fn record_card_bounds(&mut self, ids: &[i64], bounds: &[Bounds<Pixels>]) {
        if let Some(first) = bounds.first() {
            let w = f32::from(first.size.width);
            if w.is_finite() && w >= 64.0 {
                self.measured_list_width = w;
            }
        }
        for (&id, rect) in ids.iter().zip(bounds.iter()) {
            if self.exit_queue.is_card_exiting(id) {
                continue;
            }
            let h = f32::from(rect.size.height);
            if h.is_finite() && h > 0.0 {
                self.measured_card_heights.insert(id, h);
            }
        }
    }

    fn start_live_sync(&mut self, cx: &mut Context<Self>) {
        // Subscribe to unified native RenkuOS push events (notifications, DND,
        // ACPI AC adapter, network, audio, app lifecycle, SDK Today widgets)
        // and wait event-driven with a coarse idle fallback (2s) so an open
        // drawer never spins at 5 Hz while exit animations stay responsive.
        let watcher_active = bridge::system_watcher_start();
        cx.spawn(async move |weak, cx| {
            let mut last_status_sync = Instant::now();
            let mut last_widget_sync = Instant::now();
            let init_dt = bridge::current_local_datetime();
            let mut last_hm = (init_dt.hour, init_dt.minute, init_dt.day);
            while let Ok(has_exits_before) =
                weak.read_with(cx, |this, _| this.exit_queue.has_active())
            {
                let wait_interval = live_sync::live_sync_wait_interval(has_exits_before);
                let mut events = if watcher_active {
                    cx.background_executor()
                        .spawn(async move { bridge::system_watcher_wait_events(wait_interval) })
                        .await
                } else {
                    cx.background_executor().timer(wait_interval).await;
                    bridge::system_watcher_take_events()
                };
                if weak.upgrade().is_none() {
                    break;
                }

                let cur_dt = bridge::current_local_datetime();
                let cur_hm = (cur_dt.hour, cur_dt.minute, cur_dt.day);
                let clock_changed = cur_hm != last_hm;
                if clock_changed {
                    last_hm = cur_hm;
                }

                if last_status_sync.elapsed() >= live_sync::STATUS_PERIODIC_REFRESH {
                    events.0 |= SystemEvents::PERIODIC.0;
                }
                let has_exits = weak
                    .read_with(cx, |this, _| this.exit_queue.has_active())
                    .unwrap_or(false);
                if has_exits {
                    let alive = weak
                        .update(cx, |this, cx| {
                            if this.advance_exit_animations(Instant::now(), cx) {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
                if events.is_empty() && !clock_changed {
                    continue;
                }

                if events.intersects(SystemEvents::NOTIFICATIONS) {
                    last_status_sync = Instant::now();
                    last_widget_sync = Instant::now();
                    let alive = weak
                        .update(cx, |this, cx| {
                            if this.exit_queue.has_active() {
                                this.pending_reload = true;
                                if this.advance_exit_animations(Instant::now(), cx) {
                                    cx.notify();
                                }
                            } else {
                                this.reload(cx);
                            }
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                    continue;
                }

                let refresh_widgets =
                    live_sync::should_refresh_widgets(events, last_widget_sync.elapsed());
                last_status_sync = Instant::now();
                if refresh_widgets {
                    last_widget_sync = Instant::now();
                }

                let existing = if events.intersects(SystemEvents::WIDGETS) {
                    weak.read_with(cx, |this, _| (this.reload_gen, this.snapshot.entries.clone()))
                        .ok()
                } else {
                    None
                };

                let bg = cx.background_executor().spawn(async move {
                    let status = bridge::query_status();
                    let today = if refresh_widgets {
                        Some(plugins::load_today_widgets())
                    } else {
                        None
                    };
                    let custom = existing
                        .as_ref()
                        .map(|(gen_id, entries)| (*gen_id, plugins::customize_notifications(entries)));
                    (status, today, custom)
                });
                let (mut incoming_status, incoming_today, incoming_custom) = bg.await;

                let alive = weak
                    .update(cx, |this, cx| {
                        incoming_status.dark_mode = this.theme.is_dark();
                        let diff = live_sync::reconcile_status(
                            &mut this.status,
                            incoming_status,
                            &DragGuards::default(),
                        );
                        let mut widgets_changed = false;
                        if let Some(next_today) = incoming_today {
                            widgets_changed = live_sync::reconcile_widgets(
                                &mut this.today_widgets,
                                next_today,
                                &HashSet::new(),
                            );
                        }
                        if let Some((gen_id, updated_custom)) = incoming_custom
                            && this.reload_gen == gen_id
                            && !this.exit_queue.has_active()
                            && updated_custom != this.customized
                        {
                            this.customized = updated_custom;
                            this.rebuild_visible_cards();
                            widgets_changed = true;
                        }
                        if diff.changed || widgets_changed || clock_changed {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let _ = self.flush_exit_animations_local();
        self.pending_reload = false;
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let gen_token = self.reload_gen;
        let preview_sample = self.preview_sample;
        let cached_sigs: HashSet<String> = self.app_icons.keys().cloned().collect();
        let bg = cx.background_executor().spawn(async move {
            let mut snapshot = bridge::query_notifications();
            if preview_sample && snapshot.entries.is_empty() {
                snapshot.entries = sample_notifications();
                snapshot.server_available = true;
            }
            let customized = plugins::customize_notifications(&snapshot.entries);
            let today_widgets = plugins::load_today_widgets();
            let status = bridge::query_status();
            let mut new_icons = Vec::new();
            let mut seen = cached_sigs;
            for e in &snapshot.entries {
                let sig = e.source_sig.trim();
                if !sig.is_empty() && seen.insert(sig.to_string()) {
                    new_icons.push((sig.to_string(), load_icon_render_image(sig, 24)));
                }
            }
            if snapshot.unread_count > 0 {
                let _ = bridge::mark_notifications_read();
            }
            (snapshot, customized, today_widgets, status, new_icons)
        });
        cx.spawn(async move |weak, cx| {
            let (snapshot, customized, today_widgets, mut status, new_icons) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.reload_gen != gen_token {
                    return;
                }
                status.dark_mode = this.theme.is_dark();
                this.snapshot = snapshot;
                this.customized = customized;
                this.today_widgets = today_widgets;
                this.status = status;
                for (sig, icon) in new_icons {
                    this.insert_app_icon(sig, icon);
                }
                this.rebuild_visible_cards();
                cx.notify();
            });
        })
        .detach();
    }

    fn insert_app_icon(&mut self, sig: String, icon: Option<Arc<RenderImage>>) {
        if let Some(prev) = self.app_icons.insert(sig.clone(), icon) {
            if let Some(old_img) = prev {
                self.stale_images.push(old_img);
            }
            return;
        }
        self.app_icon_order.push_back(sig);
        while self.app_icons.len() > MAX_APP_ICONS {
            let Some(evicted_key) = self.app_icon_order.pop_front() else {
                break;
            };
            if let Some(Some(old_img)) = self.app_icons.remove(&evicted_key) {
                self.stale_images.push(old_img);
            }
        }
    }

    pub(crate) fn apply_dnd_preset(&mut self, preset: DndPreset, cx: &mut Context<Self>) {
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let now = current_unix_secs();
        let (h, m) = bridge::current_local_hm();
        let (enabled, until) = compute_dnd_until(preset, now, h, m);
        self.snapshot.dnd = enabled;
        self.snapshot.dnd_until = until;
        self.status.dnd_enabled = enabled;
        self.status.dnd_until = until;
        self.show_dnd_presets = false;
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::set_dnd_until(enabled, until);
            })
            .detach();
    }

    fn dispatch_backend_exit(action: PendingExitAction, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn(async move {
                match action {
                    PendingExitAction::MuteApp { app_key } => {
                        let _ = bridge::set_app_muted(&app_key, true, true);
                    }
                    PendingExitAction::DismissGroup { group } => {
                        let _ = bridge::dismiss_group(&group);
                    }
                    PendingExitAction::DismissEntry { id } => {
                        let _ = bridge::dismiss_notification(id);
                    }
                }
            })
            .detach();
    }

    fn apply_exit_action_local(&mut self, action: PendingExitAction) -> bool {
        let mut recustomize = false;
        match &action {
            PendingExitAction::MuteApp { app_key } => {
                if !self.snapshot.muted_apps.contains(app_key) {
                    self.snapshot.muted_apps.push(app_key.clone());
                }
                recustomize = true;
            }
            PendingExitAction::DismissGroup { group } => {
                self.expanded_groups.remove(group);
                recustomize = true;
            }
            PendingExitAction::DismissEntry { id } => {
                self.customized.styles.remove(id);
            }
        }
        self.snapshot
            .entries
            .retain(|e| !item_matches_exit_action(e, &action));
        self.customized
            .entries
            .retain(|e| !item_matches_exit_action(e, &action));
        self.reload_gen = self.reload_gen.wrapping_add(1);
        self.rebuild_visible_cards();
        recustomize
    }

    fn spawn_recustomize(&self, cx: &mut Context<Self>) {
        let gen_token = self.reload_gen;
        let entries_snapshot = self.snapshot.entries.clone();
        let bg = cx
            .background_executor()
            .spawn(async move { plugins::customize_notifications(&entries_snapshot) });
        cx.spawn(async move |weak, cx| {
            let customized = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.reload_gen == gen_token && !this.exit_queue.has_active() {
                    this.customized = customized;
                    this.rebuild_visible_cards();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn begin_exit_action(&mut self, action: PendingExitAction, cx: &mut Context<Self>) {
        let (card_ids, collapse_slot) = select_exit_targets(&self.visible_cards, &action);
        if card_ids.is_empty() {
            Self::dispatch_backend_exit(action.clone(), cx);
            if self.apply_exit_action_local(action) {
                self.spawn_recustomize(cx);
            }
            cx.notify();
            return;
        }
        let fallback_h = self.estimated_card_height();
        if !self.exit_queue.start_exit(
            action.clone(),
            card_ids,
            self.measured_card_heights.clone(),
            fallback_h,
            collapse_slot,
            Instant::now(),
        ) {
            return;
        }
        self.reload_gen = self.reload_gen.wrapping_add(1);
        Self::dispatch_backend_exit(action, cx);
        cx.notify();
    }

    pub(crate) fn advance_exit_animations(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let completed = self.exit_queue.take_completed(now);
        if completed.is_empty() {
            return false;
        }
        let mut needs_recustomize = false;
        for action in completed {
            needs_recustomize |= self.apply_exit_action_local(action);
        }
        if self.exit_queue.is_empty() {
            if self.pending_reload {
                self.pending_reload = false;
                self.reload(cx);
            } else if needs_recustomize {
                self.spawn_recustomize(cx);
            }
        }
        true
    }

    fn flush_exit_animations_local(&mut self) -> bool {
        let pending = self.exit_queue.drain_all();
        let mut needs_recustomize = false;
        for action in pending {
            needs_recustomize |= self.apply_exit_action_local(action);
        }
        needs_recustomize
    }

    pub(crate) fn flush_exit_animations(&mut self, cx: &mut Context<Self>) {
        if self.flush_exit_animations_local() {
            self.spawn_recustomize(cx);
        }
    }

    pub(crate) fn dismiss_group(&mut self, group: String, cx: &mut Context<Self>) {
        self.begin_exit_action(PendingExitAction::DismissGroup { group }, cx);
    }

    pub(crate) fn mute_app(&mut self, app_key: String, cx: &mut Context<Self>) {
        if app_key.is_empty() {
            return;
        }
        self.begin_exit_action(PendingExitAction::MuteApp { app_key }, cx);
    }

    pub(crate) fn toggle_muted_view(&mut self, cx: &mut Context<Self>) {
        self.flush_exit_animations(cx);
        self.show_muted_view = !self.show_muted_view;
        self.scrollbar.offset = 0;
        cx.notify();
    }

    pub(crate) fn unmute_app(&mut self, app_key: String, cx: &mut Context<Self>) {
        self.reload_gen = self.reload_gen.wrapping_add(1);
        self.snapshot.muted_apps.retain(|a| a != &app_key);
        if self.snapshot.muted_apps.is_empty() {
            self.show_muted_view = false;
        }
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::set_app_muted(&app_key, false, false);
            })
            .detach();
    }

    pub(crate) fn launch_notification(&mut self, id: i64, sig: String, cx: &mut Context<Self>) {
        let bg = cx.background_executor().spawn(async move {
            let launched = bridge::launch_app_by_signature(&sig);
            if launched {
                let _ = bridge::dismiss_notification(id);
            }
            launched
        });
        cx.spawn(async move |weak, cx| {
            if bg.await {
                let _ = weak.update(cx, |this, cx| {
                    this.reload_gen = this.reload_gen.wrapping_add(1);
                    this.snapshot.entries.retain(|e| e.id != id);
                    this.customized.entries.retain(|e| e.id != id);
                    this.customized.styles.remove(&id);
                    this.rebuild_visible_cards();
                    this.dismiss_window(cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn clear_all(&mut self, cx: &mut Context<Self>) {
        self.exit_queue.drain_all();
        self.pending_reload = false;
        self.measured_card_heights.clear();
        self.reload_gen = self.reload_gen.wrapping_add(1);
        self.snapshot.entries.clear();
        self.customized = CustomizedNotifications::default();
        self.snapshot.unread_count = 0;
        self.expanded_groups.clear();
        self.scrollbar.offset = 0;
        self.rebuild_visible_cards();
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::clear_notifications();
            })
            .detach();
    }

    pub(crate) fn dismiss_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        self.begin_exit_action(PendingExitAction::DismissEntry { id }, cx);
    }

    pub(crate) fn run_custom_action(
        &mut self,
        notif_id: i64,
        action: ResolvedNotificationAction,
        cx: &mut Context<Self>,
    ) {
        let bg = cx
            .background_executor()
            .spawn(async move { plugins::invoke_notification_action(&action, notif_id) });
        cx.spawn(async move |weak, cx| {
            let should_dismiss = bg.await;
            if should_dismiss {
                let _ = weak.update(cx, |this, cx| {
                    this.dismiss_entry(notif_id, cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_group(&mut self, group: String, cx: &mut Context<Self>) {
        self.flush_exit_animations(cx);
        if !self.expanded_groups.remove(&group) {
            self.expanded_groups.insert(group);
        }
        self.rebuild_visible_cards();
        cx.notify();
    }

    pub(crate) fn set_filter(&mut self, filter: NotificationFilter, cx: &mut Context<Self>) {
        self.flush_exit_animations(cx);
        self.show_muted_view = false;
        self.filter = filter;
        self.scrollbar.offset = 0;
        self.rebuild_visible_cards();
        cx.notify();
    }

    pub(crate) fn trigger_today_widget(&mut self, widget_id: String, cx: &mut Context<Self>) {
        let Some(widget) = self.today_widgets.iter().find(|w| w.id == widget_id) else {
            return;
        };
        let path = widget.plugin_path.clone();
        let surface = widget.surface;
        let action_id = if widget.kind == ControlWidgetKind::Toggle {
            "toggle"
        } else {
            "trigger"
        };
        let gen_entry = self
            .today_widget_gen
            .entry(widget_id.clone())
            .or_insert(0);
        *gen_entry = gen_entry.wrapping_add(1);
        let gen_token = *gen_entry;
        let bg = cx.background_executor().spawn(async move {
            plugins::invoke_widget_action_with_surface(&path, action_id, None, surface)
        });
        cx.spawn(async move |weak, cx| {
            if let Some(updated) = bg.await {
                let _ = weak.update(cx, |this, cx| {
                    if this.today_widget_gen.get(&widget_id).copied() != Some(gen_token) {
                        return;
                    }
                    if let Some(slot) = this.today_widgets.iter_mut().find(|w| w.id == widget_id) {
                        *slot = updated;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => {
                dismiss_if_running(&pid_file_for("control-center"));
                self.dismiss_window(cx);
            }
            "up" => {
                self.scrollbar.scroll_by(-1);
                cx.notify();
            }
            "down" => {
                self.scrollbar.scroll_by(1);
                cx.notify();
            }
            "r" if event.keystroke.modifiers.control || event.keystroke.modifiers.alt => {
                self.reload(cx);
            }
            _ => {}
        }
    }

    pub(crate) fn set_dismiss_slide(
        &mut self,
        cb: renku_shell::shell_anim::DismissSlideCallback,
    ) {
        self.dismiss_slide = Some(cb);
    }

    pub(crate) fn dismiss_window(&self, cx: &mut Context<Self>) {
        if let Some(ref cb) = self.dismiss_slide {
            cb(cx);
        } else {
            cx.quit();
        }
    }

    pub(crate) fn on_scroll(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dy = match event.delta {
            ScrollDelta::Lines(p) => -p.y.round() as isize,
            ScrollDelta::Pixels(p) => -(f32::from(p.y) / 36.0).round() as isize,
        };
        if dy != 0 {
            self.scrollbar.scroll_by(dy);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn track_rect<E: gpui::ParentElement + gpui::Styled>(
        &self,
        key: &'static str,
        el: E,
    ) -> E {
        use gpui::Styled as _;
        let map = self.test_rects.clone();
        el.relative().child(
            gpui::canvas(
                move |bounds, _w, _cx| {
                    map.borrow_mut().insert(key.to_string(), bounds);
                },
                |_bounds, (), _w, _cx| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn track_rect<E>(&self, _key: &'static str, el: E) -> E {
        el
    }

    #[cfg(test)]
    pub(crate) fn track_rect_idx<E: gpui::ParentElement + gpui::Styled>(
        &self,
        prefix: &'static str,
        idx: usize,
        el: E,
    ) -> E {
        use gpui::Styled as _;
        let map = self.test_rects.clone();
        let key = format!("{prefix}-{idx}");
        el.relative().child(
            gpui::canvas(
                move |bounds, _w, _cx| {
                    map.borrow_mut().insert(key.clone(), bounds);
                },
                |_bounds, (), _w, _cx| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn track_rect_idx<E>(&self, _prefix: &'static str, _idx: usize, el: E) -> E {
        el
    }

    pub(crate) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar.is_dragging() && event.pressed_button != Some(MouseButton::Left) {
            self.scrollbar.end_drag();
            cx.notify();
            return;
        }
        if self
            .scrollbar
            .drag_to(f32::from(event.position.y), self.scrollbar_travel_px)
        {
            cx.notify();
        }
    }

    pub(crate) fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar.is_dragging() {
            self.scrollbar.end_drag();
            cx.notify();
        }
    }
}
