// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Persistent Notification Center — borderless floating GPUI drawer
//! anchored cleanly to Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, FocusHandle, ImageSource, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, Window, WindowBounds, WindowKind,
    WindowOptions, div, img, point, px, rgb, size,
};
use image::{Frame, RgbaImage};
use renku_kit::{
    B_DARKEN_2_TINT, HaikuTheme, ScrollBarState, renku_vertical_scrollbar, tint_color,
};
use renku_shell::anchor::{SurfaceRect, compute_drawer_rect_sized, shell_popover_window_flags};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::layout::{DndPreset, compute_dnd_until, format_dnd_remaining};
use renku_shell::live_sync::{self, DragGuards, SystemEvents};
use renku_shell::notifications::{
    NotificationFilter, NotificationItem, NotificationKind, NotificationSnapshot,
    build_visible_cards, filter_notifications, format_relative_time, notification_app_key,
    notification_launch_target,
};
use renku_shell::plugins::{
    self, ControlWidget, ControlWidgetKind, CustomizedNotifications, ResolvedNotificationAction,
};
use renku_shell::status::{
    SystemStatus, blend_rgb, contrast_on, current_unix_secs, ensure_white_text_accent,
    format_date_parts,
};
use renku_shell::today::build_today_calendar;
use smallvec::smallvec;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BASE_DRAWER_WIDTH: f32 = 360.0;
const BASE_DRAWER_MAX_HEIGHT: f32 = 560.0;

struct NotificationCenterView {
    theme: HaikuTheme,
    catalog: Catalog,
    snapshot: NotificationSnapshot,
    customized: CustomizedNotifications,
    today_widgets: Vec<ControlWidget>,
    today_expanded: bool,
    status: SystemStatus,
    filter: NotificationFilter,
    show_muted_view: bool,
    show_dnd_presets: bool,
    app_icons: HashMap<String, Option<Arc<RenderImage>>>,
    expanded_groups: HashSet<String>,
    scrollbar: ScrollBarState,
    reload_gen: u64,
    focus_handle: FocusHandle,
    opened_at: Instant,
    drawer_height: f32,
    dismiss_on_blur: bool,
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

impl NotificationCenterView {
    fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        drawer_height: f32,
        dismiss_on_blur: bool,
        preview_sample: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut snapshot = bridge::query_notifications();
        if preview_sample && snapshot.entries.is_empty() {
            let now = current_unix_secs();
            snapshot.entries = vec![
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
            ];
            snapshot.server_available = true;
        }
        let customized = plugins::customize_notifications(&snapshot.entries);
        let today_widgets = plugins::load_today_widgets();
        let status = bridge::query_status();
        // Clear unread badge on open.
        if snapshot.unread_count > 0 {
            let _ = bridge::mark_notifications_read();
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
                && this.opened_at.elapsed() > Duration::from_millis(350)
            {
                cx.quit();
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        // Subscribe to unified native RenkuOS push events (notifications, DND,
        // ACPI AC adapter, network, audio, app lifecycle, SDK Today widgets)
        // plus gentle active-open reconciliation for battery/Wi-Fi/clock/Today.
        bridge::system_watcher_start();
        cx.spawn(async move |weak, cx| {
            let mut last_status_sync = Instant::now();
            let mut last_widget_sync = Instant::now();
            let init_dt = bridge::current_local_datetime();
            let mut last_hm = (init_dt.hour, init_dt.minute, init_dt.day);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if weak.upgrade().is_none() {
                    break;
                }

                let mut events = bridge::system_watcher_take_events();
                let cur_dt = bridge::current_local_datetime();
                let cur_hm = (cur_dt.hour, cur_dt.minute, cur_dt.day);
                let clock_changed = cur_hm != last_hm;
                if clock_changed {
                    last_hm = cur_hm;
                }

                if last_status_sync.elapsed() >= Duration::from_secs(2) {
                    events.0 |= SystemEvents::PERIODIC.0;
                }
                if events.is_empty() && !clock_changed {
                    continue;
                }

                if events.intersects(SystemEvents::NOTIFICATIONS) {
                    last_status_sync = Instant::now();
                    last_widget_sync = Instant::now();
                    let alive = weak
                        .update(cx, |this, cx| {
                            this.reload(cx);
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

                let existing_entries = if events.intersects(SystemEvents::WIDGETS) {
                    weak.read_with(cx, |this, _| this.snapshot.entries.clone())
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
                    let custom = existing_entries
                        .as_deref()
                        .map(plugins::customize_notifications);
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
                        if let Some(updated_custom) = incoming_custom
                            && updated_custom != this.customized
                        {
                            this.customized = updated_custom;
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

        let mut app_icons = HashMap::new();
        for e in &snapshot.entries {
            let sig = e.source_sig.trim();
            if !sig.is_empty() && !app_icons.contains_key(sig) {
                app_icons.insert(sig.to_string(), load_icon_render_image(sig, 24));
            }
        }

        Self {
            theme,
            catalog,
            snapshot,
            customized,
            today_widgets,
            today_expanded: true,
            status,
            filter: NotificationFilter::All,
            show_muted_view: false,
            show_dnd_presets: false,
            app_icons,
            expanded_groups: HashSet::new(),
            scrollbar: ScrollBarState::new(),
            reload_gen: 0,
            focus_handle,
            opened_at: Instant::now(),
            drawer_height,
            dismiss_on_blur,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let gen_token = self.reload_gen;
        let cached_sigs: HashSet<String> = self.app_icons.keys().cloned().collect();
        let bg = cx.background_executor().spawn(async move {
            let snapshot = bridge::query_notifications();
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
                    this.app_icons.insert(sig, icon);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_dnd_preset(&mut self, preset: DndPreset, cx: &mut Context<Self>) {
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

    fn dismiss_group(&mut self, group: String, cx: &mut Context<Self>) {
        self.snapshot.entries.retain(|e| e.group != group);
        self.customized.entries.retain(|e| e.group != group);
        self.expanded_groups.remove(&group);
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let gen_token = self.reload_gen;
        let entries_snapshot = self.snapshot.entries.clone();
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::dismiss_group(&group);
            plugins::customize_notifications(&entries_snapshot)
        });
        cx.spawn(async move |weak, cx| {
            let customized = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.reload_gen == gen_token {
                    this.customized = customized;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn mute_app(&mut self, app_key: String, cx: &mut Context<Self>) {
        if app_key.is_empty() {
            return;
        }
        if !self.snapshot.muted_apps.contains(&app_key) {
            self.snapshot.muted_apps.push(app_key.clone());
        }
        self.snapshot
            .entries
            .retain(|e| e.source_sig != app_key && e.group != app_key);
        self.customized
            .entries
            .retain(|e| e.source_sig != app_key && e.group != app_key);
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let gen_token = self.reload_gen;
        let entries_snapshot = self.snapshot.entries.clone();
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::set_app_muted(&app_key, true, true);
            plugins::customize_notifications(&entries_snapshot)
        });
        cx.spawn(async move |weak, cx| {
            let customized = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.reload_gen == gen_token {
                    this.customized = customized;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn unmute_app(&mut self, app_key: String, cx: &mut Context<Self>) {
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

    fn launch_notification(&mut self, id: i64, sig: String, cx: &mut Context<Self>) {
        if bridge::launch_app_by_signature(&sig) {
            self.dismiss_entry(id, cx);
            cx.quit();
        }
    }

    fn clear_all(&mut self, cx: &mut Context<Self>) {
        self.snapshot.entries.clear();
        self.customized = CustomizedNotifications::default();
        self.snapshot.unread_count = 0;
        self.expanded_groups.clear();
        self.scrollbar.offset = 0;
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::clear_notifications();
            })
            .detach();
    }

    fn dismiss_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        self.snapshot.entries.retain(|e| e.id != id);
        self.customized.entries.retain(|e| e.id != id);
        self.customized.styles.remove(&id);
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::dismiss_notification(id);
            })
            .detach();
    }

    fn run_custom_action(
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

    fn toggle_group(&mut self, group: String, cx: &mut Context<Self>) {
        if !self.expanded_groups.remove(&group) {
            self.expanded_groups.insert(group);
        }
        cx.notify();
    }

    fn trigger_today_widget(&mut self, widget_id: String, cx: &mut Context<Self>) {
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
        let bg = cx.background_executor().spawn(async move {
            plugins::invoke_widget_action_with_surface(&path, action_id, None, surface)
        });
        cx.spawn(async move |weak, cx| {
            if let Some(updated) = bg.await {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(slot) = this.today_widgets.iter_mut().find(|w| w.id == widget_id) {
                        *slot = updated;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                dismiss_if_running(&pid_file_for("control-center"));
                cx.quit();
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

    fn on_scroll(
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
}

impl Render for NotificationCenterView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_dark = self.theme.is_dark();
        let m = self.theme.metrics();
        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let muted_panel = blend_rgb(panel_text, panel_bg, 0.36);
        let card_bg = if is_dark { 0x1e1e1e } else { 0xffffff };
        let card_text = self.theme.doc_text;
        let muted_card = blend_rgb(card_text, card_bg, 0.42);
        let outer_border = if is_dark {
            0x4c4c4c
        } else {
            tint_color(panel_bg, B_DARKEN_2_TINT)
        };
        let card_border = if is_dark { 0x3f3f3f } else { 0xbdbdbd };
        let btn_bg = if is_dark { 0x3c3c3c } else { 0xe8e8e8 };
        let accent = ensure_white_text_accent(self.theme.control_highlight);
        let on_accent = contrast_on(accent);
        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        let dt = bridge::current_local_datetime();
        let date_header = format_date_parts(
            dt.wday,
            dt.month.saturating_sub(1) as usize,
            dt.day as i32,
            &self.catalog,
        );
        let today_cal = build_today_calendar(
            dt.year,
            dt.month,
            dt.day,
            dt.hour,
            dt.minute,
            &self.catalog,
        );
        let status_summary = self.status.summary_line(&self.catalog);
        let now_secs = current_unix_secs();

        let filtered_entries = filter_notifications(&self.customized.entries, self.filter);
        let cards = build_visible_cards(&filtered_entries, &self.expanded_groups);
        let unread_total = self.customized.entries.iter().filter(|e| !e.read).count();
        let important_total = self
            .customized
            .entries
            .iter()
            .filter(|e| matches!(e.kind, NotificationKind::Important | NotificationKind::Error))
            .count();
        let est_card_h = (m.plain_font * 6.0).max(76.0);
        let today_overhead = if self.today_expanded {
            92.0 + (self.today_widgets.len() as f32) * 58.0
        } else {
            0.0
        };
        let list_h = (self.drawer_height - 168.0 - today_overhead).max(140.0);
        let visible_cards = ((list_h / est_card_h).floor() as usize).max(2);
        self.scrollbar.update_bounds(cards.len(), visible_cards);
        let start = self.scrollbar.offset.min(cards.len());
        let end = (start + visible_cards + 1).min(cards.len());

        let dnd_active = self.snapshot.dnd;
        let dnd_label = if dnd_active {
            let rem = format_dnd_remaining(true, self.snapshot.dnd_until, now_secs, &self.catalog);
            if self.snapshot.dnd_until > 0 {
                format!("{} · {rem}", self.catalog.tr("Silenced"))
            } else {
                self.catalog.tr("Silenced").to_string()
            }
        } else {
            self.catalog.tr("Do Not Disturb").to_string()
        };
        let has_items = !self.snapshot.entries.is_empty();

        // Header strip: Date + Timed DND selector + Clear All
        let dnd_btn = div()
            .id("nc-dnd-toggle")
            .cursor_pointer()
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(3.0))
            .bg(rgb(if dnd_active { accent } else { btn_bg }))
            .border_1()
            .border_color(rgb(if dnd_active { accent } else { card_border }))
            .text_size(px(m.sub_font))
            .text_color(rgb(if dnd_active { on_accent } else { panel_text }))
            .on_click(cx.listener(|this, _ev, _win, cx| {
                this.show_dnd_presets = !this.show_dnd_presets;
                cx.notify();
            }))
            .child(SharedString::from(dnd_label));

        let clear_btn = div()
            .id("nc-clear-all")
            .when(has_items, |d| d.cursor_pointer())
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(3.0))
            .bg(rgb(btn_bg))
            .border_1()
            .border_color(rgb(card_border))
            .text_size(px(m.sub_font))
            .text_color(rgb(if has_items { panel_text } else { muted_panel }))
            .on_click(cx.listener(|this, _ev, _win, cx| {
                if !this.snapshot.entries.is_empty() {
                    this.clear_all(cx);
                }
            }))
            .child(SharedString::from(self.catalog.tr("Clear All").to_string()));

        let today_toggle_btn = div()
            .id("nc-today-toggle")
            .cursor_pointer()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(3.0))
            .bg(rgb(btn_bg))
            .border_1()
            .border_color(rgb(card_border))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_size(px(m.sub_font))
            .text_color(rgb(panel_text))
            .on_click(cx.listener(|this, _ev, _win, cx| {
                this.today_expanded = !this.today_expanded;
                cx.notify();
            }))
            .child(SharedString::from(self.catalog.tr("Today").to_string()))
            .child(
                img(icon_image(
                    if self.today_expanded {
                        ShellIcon::ChevronUp
                    } else {
                        ShellIcon::ChevronDown
                    },
                    12,
                    panel_text,
                    btn_bg,
                ))
                .w(px(12.0))
                .h(px(12.0)),
            );

        let mut header = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((m.plain_font + 2.5).max(14.5)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(panel_text))
                            .child(date_header),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px((m.plain_font + 1.5).max(13.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(muted_panel))
                            .child(today_cal.time_label.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .child(dnd_btn)
                            .child(today_toggle_btn),
                    )
                    .child(clear_btn),
            );

        if self.show_dnd_presets {
            let presets: [(DndPreset, &str); 4] = [
                (DndPreset::ForOneHour, "1h"),
                (DndPreset::UntilEvening, "Until 19:00"),
                (DndPreset::Indefinite, "On"),
                (DndPreset::Off, "Off"),
            ];
            let mut preset_bar = div()
                .w_full()
                .flex()
                .flex_row()
                .gap(px(4.0));
            for (p_idx, (preset, lbl)) in presets.into_iter().enumerate() {
                preset_bar = preset_bar.child(
                    div()
                        .id(("nc-dnd-preset", p_idx))
                        .cursor_pointer()
                        .flex_1()
                        .py(px(3.0))
                        .rounded(px(3.0))
                        .bg(rgb(card_bg))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px((m.sub_font - 1.0).max(9.5)))
                        .text_color(rgb(card_text))
                        .on_click(cx.listener(move |this, _ev, _win, cx| {
                            this.apply_dnd_preset(preset, cx);
                        }))
                        .child(SharedString::from(self.catalog.tr(lbl).to_string())),
                );
            }
            header = header.child(preset_bar);
        }

        // Filter pills: All | Unread | Important | Muted (when any muted)
        let mut filter_bar = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0));
        let tabs: [(NotificationFilter, String); 3] = [
            (
                NotificationFilter::All,
                self.catalog.tr("All").to_string(),
            ),
            (
                NotificationFilter::Unread,
                if unread_total > 0 {
                    format!("{} ({unread_total})", self.catalog.tr("Unread"))
                } else {
                    self.catalog.tr("Unread").to_string()
                },
            ),
            (
                NotificationFilter::Important,
                if important_total > 0 {
                    format!("{} ({important_total})", self.catalog.tr("Important"))
                } else {
                    self.catalog.tr("Important").to_string()
                },
            ),
        ];
        for (t_idx, (tab, lbl)) in tabs.into_iter().enumerate() {
            let active = !self.show_muted_view && self.filter == tab;
            filter_bar = filter_bar.child(
                div()
                    .id(("nc-filter-tab", t_idx))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(2.5))
                    .rounded(px(3.0))
                    .bg(rgb(if active { accent } else { btn_bg }))
                    .border_1()
                    .border_color(rgb(if active { accent } else { card_border }))
                    .text_size(px((m.sub_font - 1.0).max(9.5)))
                    .font_weight(if active {
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(rgb(if active { on_accent } else { panel_text }))
                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                        this.show_muted_view = false;
                        this.filter = tab;
                        this.scrollbar.offset = 0;
                        cx.notify();
                    }))
                    .child(SharedString::from(lbl)),
            );
        }
        if !self.snapshot.muted_apps.is_empty() {
            let active = self.show_muted_view;
            filter_bar = filter_bar.child(
                div()
                    .id("nc-filter-muted")
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(2.5))
                    .rounded(px(3.0))
                    .bg(rgb(if active { accent } else { btn_bg }))
                    .border_1()
                    .border_color(rgb(if active { accent } else { card_border }))
                    .text_size(px((m.sub_font - 1.0).max(9.5)))
                    .text_color(rgb(if active { on_accent } else { panel_text }))
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.show_muted_view = !this.show_muted_view;
                        this.scrollbar.offset = 0;
                        cx.notify();
                    }))
                    .child(format!(
                        "{} ({})",
                        self.catalog.tr("Muted"),
                        self.snapshot.muted_apps.len()
                    )),
            );
        }

        // Collapsible Today section (7-day calendar strip + compact status + SDK Today widgets)
        let status_dot = if self.status.wifi_connected {
            0x2d9f68
        } else {
            0xc88a20
        };
        let status_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded(px(4.0))
                    .bg(rgb(status_dot))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(card_text))
                    .child(status_summary),
            );

        let mut today_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0));

        if self.today_expanded {
            let mut week_row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(2.0));
            for day in &today_cal.days {
                let day_pill = div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(3.0))
                    .bg(rgb(if day.is_today { accent } else { card_bg }))
                    .text_size(px(m.sub_font))
                    .font_weight(if day.is_today {
                        gpui::FontWeight::BOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(rgb(if day.is_today { on_accent } else { card_text }))
                    .child(format!("{}", day.day_of_month));
                week_row = week_row.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px((m.sub_font - 1.5).max(9.5)))
                                .font_weight(if day.is_today {
                                    gpui::FontWeight::BOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(rgb(if day.is_today { accent } else { muted_card }))
                                .child(SharedString::from(day.weekday_short.clone())),
                        )
                        .child(day_pill),
                );
            }

            today_section = today_section.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(3.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(week_row)
                    .child(div().w_full().h(px(1.0)).bg(rgb(card_border)))
                    .child(status_row),
            );

            for (w_idx, widget) in self.today_widgets.iter().enumerate() {
                let w_accent = widget
                    .accent_rgb
                    .map(ensure_white_text_accent)
                    .unwrap_or(accent);
                let w_on_accent = contrast_on(w_accent);
                let icon_bg = if widget.active { w_accent } else { btn_bg };
                let icon_fg = if widget.active { w_on_accent } else { card_text };
                let badge_px = (m.plain_font * 1.9).round().clamp(24.0, 32.0);
                let glyph_px = (badge_px * 0.62).round() as u32;
                let wid = widget.id.clone();

                let mut widget_card = div()
                    .id(("nc-today-widget", w_idx))
                    .cursor_pointer()
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(3.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                        this.trigger_today_widget(wid.clone(), cx);
                    }));

                let mut top = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(badge_px))
                            .h(px(badge_px))
                            .rounded(px(badge_px * 0.5))
                            .bg(rgb(icon_bg))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(widget.icon, glyph_px, icon_fg, icon_bg))
                                    .w(px(glyph_px as f32))
                                    .h(px(glyph_px as f32)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(m.sub_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(card_text))
                                    .child(SharedString::from(widget.title.clone())),
                            )
                            .when(!widget.subtitle.is_empty(), |d| {
                                d.child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px((m.sub_font - 1.0).max(9.5)))
                                        .text_color(rgb(muted_card))
                                        .child(SharedString::from(widget.subtitle.clone())),
                                )
                            }),
                    );

                if let Some(ref lbl) = widget.value_label {
                    top = top.child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .bg(rgb(btn_bg))
                            .text_size(px((m.sub_font - 0.5).max(10.0)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(panel_text))
                            .child(SharedString::from(lbl.clone())),
                    );
                }
                widget_card = widget_card.child(top);

                if let Some(val) = widget.value {
                    let track_bg = if is_dark { 0x383838 } else { 0xdadada };
                    widget_card = widget_card.child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(rgb(track_bg))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(val.clamp(0.0, 1.0)))
                                    .bg(rgb(w_accent)),
                            ),
                    );
                }

                today_section = today_section.child(widget_card);
            }
        } else {
            today_section = today_section.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(3.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .child(status_row),
            );
        }

        // Notification list body or calm empty state
        let mut cards_col = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .overflow_hidden();

        if !self.snapshot.server_available {
            cards_col = cards_col.child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(3.0))
                    .bg(rgb(if is_dark { 0x45351a } else { 0xfef3c7 }))
                    .border_1()
                    .border_color(rgb(if is_dark { 0x926b25 } else { 0xd97706 }))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(if is_dark { 0xfde68a } else { 0x92400e }))
                            .child(SharedString::from(
                                self.catalog
                                    .tr("Notification History Unavailable")
                                    .to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px((m.sub_font - 0.5).max(10.0)))
                            .text_color(rgb(if is_dark { 0xfef3c7 } else { 0x78350f }))
                            .child(SharedString::from(
                                self.catalog
                                    .tr("Update notification_server or reboot to enable persistent history.")
                                    .to_string(),
                            )),
                    ),
            );
        }

        if self.show_muted_view {
            for (m_idx, app_key) in self.snapshot.muted_apps.iter().enumerate() {
                let key_unmute = app_key.clone();
                cards_col = cards_col.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(3.0))
                        .bg(rgb(card_bg))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(m.sub_font))
                                .text_color(rgb(card_text))
                                .child(SharedString::from(app_key.clone())),
                        )
                        .child(
                            div()
                                .id(("nc-unmute-app", m_idx))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.5))
                                .rounded(px(3.0))
                                .bg(rgb(btn_bg))
                                .border_1()
                                .border_color(rgb(card_border))
                                .text_size(px((m.sub_font - 0.5).max(10.0)))
                                .text_color(rgb(panel_text))
                                .on_click(cx.listener(move |this, _ev, _win, cx| {
                                    this.unmute_app(key_unmute.clone(), cx);
                                }))
                                .child(SharedString::from(
                                    self.catalog.tr("Unmute").to_string(),
                                )),
                        ),
                );
            }
        } else if cards.is_empty() {
            cards_col = cards_col.justify_center().items_center().child(
                div()
                    .w_full()
                    .px(px(16.0))
                    .py(px(28.0))
                    .rounded(px(3.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        img(icon_image(ShellIcon::Bell, 28, muted_card, card_bg))
                            .w(px(28.0))
                            .h(px(28.0)),
                    )
                    .child(
                        div()
                            .text_size(px(m.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(card_text))
                            .child(SharedString::from(
                                self.catalog.tr("No Notifications").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_card))
                            .child(SharedString::from(
                                self.catalog.tr("You're all caught up.").to_string(),
                            )),
                    ),
            );
        } else {
            for (idx, card) in cards[start..end].iter().enumerate() {
                let id = card.item.id;
                let group_name = card.group_name.clone();
                let rel_time = format_relative_time(card.item.timestamp, now_secs, &self.catalog);
                let custom_style = self.customized.styles.get(&id);
                let kind_bar = custom_style
                    .and_then(|s| s.accent_rgb)
                    .map(ensure_white_text_accent)
                    .unwrap_or(match card.item.kind {
                        NotificationKind::Error => 0xd94848,
                        NotificationKind::Important => 0xd98a1f,
                        NotificationKind::Progress | NotificationKind::Information => accent,
                    });
                let has_custom_accent = custom_style.and_then(|s| s.accent_rgb).is_some();

                let icon_px = (m.sub_font + 4.0).round() as u32;
                let mut left_group = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_1()
                    .overflow_hidden();

                if let Some(custom_icon) = custom_style.and_then(|s| s.icon) {
                    left_group = left_group.child(
                        img(icon_image(custom_icon, icon_px, kind_bar, card_bg))
                            .w(px(icon_px as f32))
                            .h(px(icon_px as f32))
                            .flex_shrink_0(),
                    );
                } else if let Some(Some(native_icon)) =
                    self.app_icons.get(card.item.source_sig.trim())
                {
                    left_group = left_group.child(
                        img(ImageSource::Render(native_icon.clone()))
                            .w(px(icon_px as f32))
                            .h(px(icon_px as f32))
                            .flex_shrink_0(),
                    );
                } else {
                    left_group = left_group.child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(3.5))
                            .bg(rgb(kind_bar))
                            .flex_shrink_0(),
                    );
                }

                left_group = left_group.child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(m.sub_font))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(card_text))
                        .child(card.group_name.clone()),
                );

                if let Some(badge) = custom_style.and_then(|s| s.badge.as_deref()) {
                    left_group = left_group.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(rgb(kind_bar))
                            .text_size(px((m.sub_font - 2.0).max(9.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(SharedString::from(badge.to_string())),
                    );
                }

                let mute_key = notification_app_key(&card.item);
                let top_row = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(left_group)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(muted_card))
                                    .child(rel_time),
                            )
                            .child(
                                div()
                                    .id(("nc-mute", idx))
                                    .cursor_pointer()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(2.0))
                                    .text_size(px((m.sub_font - 1.5).max(9.5)))
                                    .text_color(rgb(muted_card))
                                    .hover(|s| s.bg(rgb(btn_bg)).text_color(rgb(card_text)))
                                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                                        this.mute_app(mute_key.clone(), cx);
                                    }))
                                    .child(SharedString::from(
                                        self.catalog.tr("Mute").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .id(("nc-dismiss", idx))
                                    .cursor_pointer()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(2.0))
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(muted_card))
                                    .hover(|s| s.bg(rgb(btn_bg)).text_color(rgb(card_text)))
                                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                                        this.dismiss_entry(id, cx);
                                    }))
                                    .child("×"),
                            ),
                    );

                let mut card_el = div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(3.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(top_row);
                if has_custom_accent {
                    card_el = card_el.border_l(px(3.0)).border_color(rgb(kind_bar));
                }

                let launch_sig = notification_launch_target(&card.item).map(str::to_string);
                let mut content_col = div()
                    .id(("nc-launch", idx))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                if let Some(sig_target) = launch_sig {
                    content_col = content_col.cursor_pointer().on_click(cx.listener(
                        move |this, _ev, _win, cx| {
                            this.launch_notification(id, sig_target.clone(), cx);
                        },
                    ));
                }

                if !card.item.title.is_empty() {
                    content_col = content_col.child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(m.plain_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(card_text))
                            .child(card.item.title.clone()),
                    );
                }

                if !card.item.content.is_empty() {
                    content_col = content_col.child(
                        div()
                            .w_full()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_card))
                            .child(card.item.content.clone()),
                    );
                }
                card_el = card_el.child(content_col);

                if let Some(actions) = custom_style.map(|s| &s.actions).filter(|a| !a.is_empty()) {
                    let mut action_row = div()
                        .w_full()
                        .pt(px(3.0))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0));
                    for (a_idx, act) in actions.iter().enumerate() {
                        let act_cloned = act.clone();
                        action_row = action_row.child(
                            div()
                                .id(("nc-custom-act", idx * 8 + a_idx))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.5))
                                .rounded(px(3.0))
                                .bg(rgb(btn_bg))
                                .border_1()
                                .border_color(rgb(card_border))
                                .text_size(px((m.sub_font - 0.5).max(10.0)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(panel_text))
                                .on_click(cx.listener(move |this, _ev, _win, cx| {
                                    this.run_custom_action(id, act_cloned.clone(), cx);
                                }))
                                .child(SharedString::from(act.label.clone())),
                        );
                    }
                    card_el = card_el.child(action_row);
                }

                if card.collapsed_extra > 0 || card.group_expanded {
                    let toggle_label = if card.group_expanded {
                        self.catalog.tr("Show less").to_string()
                    } else {
                        format!("+{} {}", card.collapsed_extra, self.catalog.tr("more"))
                    };
                    let grp = group_name.clone();
                    let grp_dis = group_name.clone();
                    card_el = card_el.child(
                        div()
                            .mt(px(2.0))
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(("nc-group-toggle", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(btn_bg))
                                    .border_1()
                                    .border_color(rgb(card_border))
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(panel_text))
                                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                                        this.toggle_group(grp.clone(), cx);
                                    }))
                                    .child(toggle_label),
                            )
                            .child(
                                div()
                                    .id(("nc-group-dismiss", idx))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(btn_bg))
                                    .border_1()
                                    .border_color(rgb(card_border))
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(muted_card))
                                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                                        this.dismiss_group(grp_dis.clone(), cx);
                                    }))
                                    .child(SharedString::from(
                                        self.catalog.tr("Dismiss Group").to_string(),
                                    )),
                            ),
                    );
                }

                cards_col = cards_col.child(card_el);
            }
        }

        let mut body_row = div()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .child(cards_col);

        if self.scrollbar.is_scrollable() {
            let track_h = list_h.max(120.0);
            let step_ent = cx.entity().downgrade();
            let page_ent = cx.entity().downgrade();
            body_row = body_row.child(renku_vertical_scrollbar(
                &self.theme,
                &self.scrollbar,
                track_h,
                move |delta, _win, app| {
                    let _ = step_ent.update(app, |this, cx| {
                        this.scrollbar.scroll_by(delta);
                        cx.notify();
                    });
                },
                move |dir, _win, app| {
                    let _ = page_ent.update(app, |this, cx| {
                        let page = this.scrollbar.visible_items.max(1) as isize;
                        this.scrollbar.scroll_by(dir * page);
                        cx.notify();
                    });
                },
                |_ev, _win, _app| {},
            ));
        }

        div()
            .id("renku-notification-center-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                div()
                    .size_full()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(inner_bevel))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(header)
                    .child(today_section)
                    .child(filter_bar)
                    .child(body_row),
            )
    }
}

trait DivExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}
impl DivExt for gpui::Div {}
impl DivExt for gpui::Stateful<gpui::Div> {}

fn main() {
    let keep_open = std::env::args().any(|a| a == "--keep-open");
    let preview_sample = std::env::args().any(|a| a == "--preview-sample");
    let pid_path = pid_file_for("notification-center");
    let (action, _guard) = toggle_acquire(pid_path);
    if action == ToggleAction::ClosedExisting {
        return;
    }
    // Close Control Center if open so shell surfaces never overlap.
    dismiss_if_running(&pid_file_for("control-center"));

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let platform = gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-NotificationCenter")
        .expect("failed to initialize RenkuPlatform");
    let platform_for_run = platform.clone();
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        cx.on_app_quit(|_| async {
            bridge::system_watcher_stop();
        })
        .detach();
        let theme = HaikuTheme::from_system();
        let catalog = Catalog::from_system_locale();
        let layout = bridge::query_desktop_layout(scale_factor);
        let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
        let drawer_w = (BASE_DRAWER_WIDTH * font_scale).round();
        let drawer_max_h = (BASE_DRAWER_MAX_HEIGHT * font_scale).round();
        let SurfaceRect {
            x,
            y,
            width,
            height,
        } = compute_drawer_rect_sized(layout, drawer_w, drawer_max_h);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(x), px(y)),
                size(px(width), px(height)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };

        platform_for_run
            .open_window_with_flags(shell_popover_window_flags(), options, cx, move |window, cx| {
                cx.new(|cx| {
                    NotificationCenterView::new(
                        theme,
                        catalog,
                        height,
                        !keep_open,
                        preview_sample,
                        window,
                        cx,
                    )
                })
            })
            .detach();
    });
}
