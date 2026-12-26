// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Persistent Notification Center — borderless floating GPUI drawer
//! anchored cleanly to Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowKind, WindowOptions, div, img,
    point, px, rgb, size,
};
use renku_kit::{
    B_DARKEN_2_TINT, HaikuTheme, ScrollBarState, renku_vertical_scrollbar, tint_color,
};
use renku_shell::anchor::{SurfaceRect, compute_drawer_rect_sized};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::notifications::{
    NotificationItem, NotificationKind, NotificationSnapshot, build_visible_cards,
    format_relative_time,
};
use renku_shell::plugins::{self, CustomizedNotifications, ResolvedNotificationAction};
use renku_shell::status::{
    SystemStatus, blend_rgb, contrast_on, current_unix_secs, ensure_white_text_accent,
    format_today_header,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

const BASE_DRAWER_WIDTH: f32 = 360.0;
const BASE_DRAWER_MAX_HEIGHT: f32 = 560.0;

struct NotificationCenterView {
    theme: HaikuTheme,
    catalog: Catalog,
    snapshot: NotificationSnapshot,
    customized: CustomizedNotifications,
    status: SystemStatus,
    expanded_groups: HashSet<String>,
    scrollbar: ScrollBarState,
    focus_handle: FocusHandle,
    opened_at: Instant,
    drawer_height: f32,
    dismiss_on_blur: bool,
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

        Self {
            theme,
            catalog,
            snapshot,
            customized,
            status,
            expanded_groups: HashSet::new(),
            scrollbar: ScrollBarState::new(),
            focus_handle,
            opened_at: Instant::now(),
            drawer_height,
            dismiss_on_blur,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.snapshot = bridge::query_notifications();
        self.customized = plugins::customize_notifications(&self.snapshot.entries);
        self.status = bridge::query_status();
        cx.notify();
    }

    fn toggle_dnd(&mut self, cx: &mut Context<Self>) {
        let next = !self.snapshot.dnd;
        let _ = bridge::set_dnd(next);
        self.snapshot.dnd = next;
        self.status.dnd_enabled = next;
        cx.notify();
    }

    fn clear_all(&mut self, cx: &mut Context<Self>) {
        let _ = bridge::clear_notifications();
        self.snapshot.entries.clear();
        self.customized = CustomizedNotifications::default();
        self.snapshot.unread_count = 0;
        self.expanded_groups.clear();
        self.scrollbar.offset = 0;
        cx.notify();
    }

    fn dismiss_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = bridge::dismiss_notification(id);
        self.snapshot.entries.retain(|e| e.id != id);
        self.customized.entries.retain(|e| e.id != id);
        self.customized.styles.remove(&id);
        cx.notify();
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

        let date_header = format_today_header(&self.catalog);
        let status_summary = self.status.summary_line(&self.catalog);
        let now_secs = current_unix_secs();

        let cards = build_visible_cards(&self.customized.entries, &self.expanded_groups);
        let est_card_h = (m.plain_font * 6.0).max(76.0);
        let list_h = (self.drawer_height - 124.0).max(160.0);
        let visible_cards = ((list_h / est_card_h).floor() as usize).max(2);
        self.scrollbar.update_bounds(cards.len(), visible_cards);
        let start = self.scrollbar.offset.min(cards.len());
        let end = (start + visible_cards + 1).min(cards.len());

        let dnd_active = self.snapshot.dnd;
        let has_items = !self.snapshot.entries.is_empty();

        // Header strip: Date + DND toggle + Clear All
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
            .on_click(cx.listener(|this, _ev, _win, cx| this.toggle_dnd(cx)))
            .child(SharedString::from(if dnd_active {
                self.catalog.tr("Silenced").to_string()
            } else {
                self.catalog.tr("Do Not Disturb").to_string()
            }));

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

        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px((m.plain_font + 2.5).max(14.5)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(panel_text))
                    .child(date_header),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(dnd_btn)
                    .child(clear_btn),
            );

        // Compact status strip
        let status_dot = if self.status.wifi_connected {
            0x2d9f68
        } else {
            0xc88a20
        };
        let status_strip = div()
            .w_full()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(3.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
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

        // Notification list body or calm empty state
        let mut cards_col = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .overflow_hidden();

        if cards.is_empty() {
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

                let icon_px = (m.sub_font + 1.0).round() as u32;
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
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(muted_card))
                                    .child(rel_time),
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

                if !card.item.title.is_empty() {
                    card_el = card_el.child(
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
                    card_el = card_el.child(
                        div()
                            .w_full()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_card))
                            .child(card.item.content.clone()),
                    );
                }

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
                    card_el = card_el.child(
                        div()
                            .id(("nc-group-toggle", idx))
                            .cursor_pointer()
                            .mt(px(2.0))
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
                    .child(status_strip)
                    .child(body_row),
            )
    }
}

trait DivExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}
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
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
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

        cx.open_window(options, move |window, cx| {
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
