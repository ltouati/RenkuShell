// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::view::{BASE_DRAWER_WIDTH, NotificationCenterView};
use gpui::{
    Context, ImageSource, InteractiveElement, IntoElement, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, img, px, rgb,
};
use renku_kit::animation::RenkuAnimateExt;
use renku_kit::{B_DARKEN_2_TINT, renku_vertical_scrollbar, tint_color};
use renku_shell::bridge;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::layout::{DndPreset, format_dnd_remaining};
use renku_shell::notification_anim::{CARD_GAP_PX, ExitPhase};
use renku_shell::notifications::{
    NotificationFilter, NotificationKind, format_relative_time, notification_app_key,
    notification_launch_target,
};
use renku_shell::shell_anim::{
    drawer_appear_motion, drawer_appear_transition, section_reveal_motion,
    section_reveal_transition, toggle_bg_motion, window_slide_content_transition,
};
use renku_shell::status::{
    blend_rgb, contrast_on, current_unix_secs, ensure_white_text_accent, format_date_parts,
};
use renku_shell::today::build_today_calendar;
use std::time::Instant;

trait DivExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}
impl DivExt for gpui::Div {}
impl DivExt for gpui::Stateful<gpui::Div> {}

impl Render for NotificationCenterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        self.advance_exit_animations(now, cx);
        if self.exit_queue.has_active() {
            window.request_animation_frame();
        }
        for stale in self.stale_images.drain(..) {
            let _ = window.drop_image(stale);
        }
        renku_kit::flush_evicted_kit_images(window, cx);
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

        let cards_len = self.visible_cards.len();
        let unread_total = self.unread_total;
        let important_total = self.important_total;
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let est_card_h = self.estimated_card_height();
        let header_and_pad = (128.0 * font_scale).round();
        let today_extra = if self.today_expanded {
            ((66.0 + (self.today_widgets.len() as f32) * 52.0) * font_scale).round()
        } else {
            0.0
        };
        let list_h = (self.drawer_height - header_and_pad - today_extra).max(120.0);
        // Size the visible window strictly to whole cards so the bottom card is
        // never sliced horizontally across its text or action buttons.
        let approx_vis = ((list_h / est_card_h).floor() as usize).max(1);
        self.scrollbar.update_bounds(cards_len, approx_vis);
        let start = self.scrollbar.offset.min(cards_len);
        let mut used_h = 0.0f32;
        let mut base_end = start;
        for card in &self.visible_cards[start..] {
            let has_actions = self
                .customized
                .styles
                .get(&card.item.id)
                .map(|s| !s.actions.is_empty())
                .unwrap_or(false);
            let body_lines = ((card.item.content.chars().count() as f32) / 38.0)
                .ceil()
                .clamp(1.0, 3.0);
            let fallback_h = (60.0 * font_scale)
                + body_lines * (15.0 * font_scale)
                + if has_actions { 30.0 * font_scale } else { 0.0 }
                + if card.collapsed_extra > 0 || card.group_expanded {
                    26.0 * font_scale
                } else {
                    0.0
                };
            let h = self
                .measured_card_heights
                .get(&card.item.id)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(fallback_h.max(est_card_h));
            let gap = if base_end > start { 8.0 } else { 0.0 };
            if base_end > start && used_h + gap + h > list_h {
                break;
            }
            used_h += gap + h;
            base_end += 1;
        }
        let exiting_in_view = self.exit_queue.exiting_count_in(
            self.visible_cards[start..base_end]
                .iter()
                .map(|c| c.item.id),
        );
        let end = (base_end + exiting_in_view).min(cards_len);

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
        let dnd_btn = self.track_rect(
            "nc-dnd-toggle",
            div()
                .id("nc-dnd-toggle")
                .cursor_pointer()
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(3.0))
                .border_1()
                .text_size(px(m.sub_font))
                .text_color(rgb(if dnd_active { on_accent } else { panel_text }))
                .on_click(cx.listener(|this, _ev, _win, cx| {
                    this.show_dnd_presets = !this.show_dnd_presets;
                    cx.notify();
                }))
                .child(SharedString::from(dnd_label)),
        )
        .animated("nc-dnd-toggle-anim", toggle_bg_motion())
        .bg(if dnd_active { accent } else { btn_bg })
        .border_color(if dnd_active { accent } else { card_border });

        let clear_btn = self.track_rect(
            "nc-clear-all",
            div()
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
                .child(SharedString::from(self.catalog.tr("Clear All").to_string())),
        );

        let today_toggle_btn = self.track_rect(
            "nc-today-toggle",
            div()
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
                    this.today_user_toggled = true;
                    cx.notify();
                }))
                .child(SharedString::from(self.catalog.tr("Today").to_string()))
                .child({
                    let chev_px = (m.sub_font * 0.95).round().clamp(12.0, 20.0) as u32;
                    img(icon_image(
                        if self.today_expanded {
                            ShellIcon::ChevronUp
                        } else {
                            ShellIcon::ChevronDown
                        },
                        chev_px,
                        panel_text,
                        btn_bg,
                    ))
                    .w(px(chev_px as f32))
                    .h(px(chev_px as f32))
                }),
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
            let mut preset_bar = div().w_full().flex().flex_row().gap(px(4.0));
            for (p_idx, (preset, lbl)) in presets.into_iter().enumerate() {
                preset_bar = preset_bar.child(self.track_rect_idx(
                    "nc-dnd-preset",
                    p_idx,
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
                ));
            }
            header = header.child(div().w_full().overflow_hidden().child(
                preset_bar.with_appear_transition(
                    "nc-dnd-presets-in",
                    section_reveal_transition(),
                    section_reveal_motion(),
                ),
            ));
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
                self.track_rect_idx(
                    "nc-filter-tab",
                    t_idx,
                    div()
                        .id(("nc-filter-tab", t_idx))
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(2.5))
                        .rounded(px(3.0))
                        .border_1()
                        .text_size(px((m.sub_font - 1.0).max(9.5)))
                        .font_weight(if active {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(rgb(if active { on_accent } else { panel_text }))
                        .on_click(cx.listener(move |this, _ev, _win, cx| {
                            this.set_filter(tab, cx);
                        }))
                        .child(SharedString::from(lbl)),
                )
                .animated(("nc-filter-tab-anim", t_idx), toggle_bg_motion())
                .bg(if active { accent } else { btn_bg })
                .border_color(if active { accent } else { card_border }),
            );
        }
        if !self.snapshot.muted_apps.is_empty() {
            let active = self.show_muted_view;
            filter_bar = filter_bar.child(
                self.track_rect(
                    "nc-filter-muted",
                    div()
                        .id("nc-filter-muted")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(2.5))
                        .rounded(px(3.0))
                        .border_1()
                        .text_size(px((m.sub_font - 1.0).max(9.5)))
                        .text_color(rgb(if active { on_accent } else { panel_text }))
                        .on_click(cx.listener(|this, _ev, _win, cx| {
                            this.toggle_muted_view(cx);
                        }))
                        .child(format!(
                            "{} ({})",
                            self.catalog.tr("Muted"),
                            self.snapshot.muted_apps.len()
                        )),
                )
                .animated("nc-filter-muted-anim", toggle_bg_motion())
                .bg(if active { accent } else { btn_bg })
                .border_color(if active { accent } else { card_border }),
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
            .overflow_hidden()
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

            let mut today_content = div().w_full().flex().flex_col().gap(px(6.0)).child(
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

                let w_title = renku_shell::plugins::truncate_with_ellipsis(
                    &renku_shell::i18n::localize_sdk_text(&widget.title, &self.catalog),
                    32,
                );
                let w_val_lbl = widget
                    .value_label
                    .as_deref()
                    .map(|s| renku_shell::i18n::localize_sdk_text(s, &self.catalog));
                let w_sub_loc =
                    renku_shell::i18n::localize_sdk_text(&widget.subtitle, &self.catalog);
                let w_sub = if w_val_lbl
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(&w_sub_loc))
                {
                    String::new()
                } else {
                    renku_shell::plugins::truncate_with_ellipsis(&w_sub_loc, 44)
                };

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
                                    .child(SharedString::from(w_title)),
                            )
                            .when(!w_sub.is_empty(), |d| {
                                d.child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px((m.sub_font - 1.0).max(9.5)))
                                        .text_color(rgb(muted_card))
                                        .child(SharedString::from(w_sub)),
                                )
                            }),
                    );

                if let Some(ref lbl) = w_val_lbl {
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

                if let Some(val) = widget.value.filter(|&v| widget.active || v > 0.005) {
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

                today_content = today_content.child(widget_card);
            }
            if self.today_user_toggled {
                today_section = today_section.child(today_content.with_appear_transition(
                    "nc-today-in",
                    section_reveal_transition(),
                    section_reveal_motion(),
                ));
            } else {
                today_section = today_section.child(today_content);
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
                                    .tr("Notification history is unavailable. Restart your computer to enable it.")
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
                        .child(self.track_rect_idx(
                            "nc-unmute-app",
                            m_idx,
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
                        )),
                );
            }
        } else if self.visible_cards.is_empty() {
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
            let slide_distance = self.measured_list_width.max(BASE_DRAWER_WIDTH - 24.0) + 24.0;
            let mut cards_list = div()
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden();
            let mut rendered_card_ids: Vec<i64> = Vec::with_capacity(end.saturating_sub(start));

            for (idx, card) in self.visible_cards[start..end].iter().enumerate() {
                let id = card.item.id;
                let id_key = id as usize;
                let is_last = start + idx + 1 == end;
                let exit_pose = self.exit_queue.pose_for(id, now, slide_distance);

                if let Some(pose) = exit_pose
                    && pose.phase == ExitPhase::CollapsingUp
                {
                    let collapse_h = pose.collapse_height.unwrap_or(0.0);
                    let gap_b = if is_last { 0.0 } else { pose.gap_bottom };
                    rendered_card_ids.push(id);
                    cards_list = cards_list.child(
                        div()
                            .w_full()
                            .h(px(collapse_h))
                            .mb(px(gap_b))
                            .flex_shrink_0(),
                    );
                    continue;
                }

                let is_exiting = exit_pose.is_some();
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

                let group_display = renku_shell::i18n::normalize_notification_group_label(
                    &card.group_name,
                    &self.catalog,
                );
                left_group = left_group.child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(m.sub_font))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(card_text))
                        .child(SharedString::from(group_display)),
                );

                if let Some(badge) = custom_style.and_then(|s| s.badge.as_deref()) {
                    let badge_loc = renku_shell::i18n::localize_sdk_text(badge, &self.catalog);
                    left_group = left_group.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(rgb(if badge.eq_ignore_ascii_case("LIVE") {
                                accent
                            } else {
                                kind_bar
                            }))
                            .text_size(px((m.sub_font - 2.0).max(9.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(SharedString::from(badge_loc)),
                    );
                }

                let mute_key = notification_app_key(&card.item);
                let mute_btn = self.track_rect_idx(
                    "nc-mute",
                    idx,
                    div()
                        .id(("nc-mute", id_key))
                        .when(!is_exiting, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(rgb(btn_bg)).text_color(rgb(card_text)))
                                .on_click(cx.listener(move |this, _ev, _win, cx| {
                                    this.mute_app(mute_key.clone(), cx);
                                }))
                        })
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .text_size(px((m.sub_font - 1.5).max(9.5)))
                        .text_color(rgb(muted_card))
                        .child(SharedString::from(self.catalog.tr("Mute").to_string())),
                );

                let dismiss_btn = self.track_rect_idx(
                    "nc-dismiss",
                    idx,
                    div()
                        .id(("nc-dismiss", id_key))
                        .when(!is_exiting, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(rgb(btn_bg)).text_color(rgb(card_text)))
                                .on_click(cx.listener(move |this, _ev, _win, cx| {
                                    this.dismiss_entry(id, cx);
                                }))
                        })
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .text_size(px(m.sub_font))
                        .text_color(rgb(muted_card))
                        .child("×"),
                );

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
                            .child(mute_btn)
                            .child(dismiss_btn),
                    );

                let mut card_el = div()
                    .relative()
                    .w_full()
                    .pl(px(if has_custom_accent { 14.0 } else { 12.0 }))
                    .pr(px(12.0))
                    .py(px(9.0))
                    .rounded(px(4.0))
                    .bg(rgb(card_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(top_row);
                if has_custom_accent {
                    let stripe_col = if kind_bar == 0x2563eb { accent } else { kind_bar };
                    card_el = card_el.child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(5.0))
                            .bottom(px(5.0))
                            .w(px(3.0))
                            .rounded(px(1.5))
                            .bg(rgb(stripe_col)),
                    );
                }

                let launch_sig = notification_launch_target(&card.item).map(str::to_string);
                let mut content_col = div()
                    .id(("nc-launch", id_key))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                if !is_exiting
                    && let Some(sig_target) = launch_sig
                {
                    content_col = content_col.cursor_pointer().on_click(cx.listener(
                        move |this, _ev, _win, cx| {
                            this.launch_notification(id, sig_target.clone(), cx);
                        },
                    ));
                }

                if !card.item.title.is_empty() {
                    let title_loc =
                        renku_shell::i18n::localize_sdk_text(&card.item.title, &self.catalog);
                    content_col = content_col.child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(m.plain_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(card_text))
                            .child(SharedString::from(title_loc)),
                    );
                }

                if !card.item.content.is_empty() {
                    let content_loc =
                        renku_shell::i18n::localize_sdk_text(&card.item.content, &self.catalog);
                    content_col = content_col.child(
                        div()
                            .w_full()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_card))
                            .child(SharedString::from(content_loc)),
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
                                .id(("nc-custom-act", id_key.wrapping_mul(16).wrapping_add(a_idx)))
                                .when(!is_exiting, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _ev, _win, cx| {
                                            this.run_custom_action(id, act_cloned.clone(), cx);
                                        },
                                    ))
                                })
                                .px(px(8.0))
                                .py(px(2.5))
                                .rounded(px(3.0))
                                .bg(rgb(btn_bg))
                                .border_1()
                                .border_color(rgb(card_border))
                                .text_size(px((m.sub_font - 0.5).max(10.0)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(panel_text))
                                .child(SharedString::from(renku_shell::i18n::localize_sdk_text(
                                    &act.label,
                                    &self.catalog,
                                ))),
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
                            .child(self.track_rect_idx(
                                "nc-group-toggle",
                                idx,
                                div()
                                    .id(("nc-group-toggle", id_key))
                                    .when(!is_exiting, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _ev, _win, cx| {
                                                this.toggle_group(grp.clone(), cx);
                                            },
                                        ))
                                    })
                                    .flex_1()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(btn_bg))
                                    .border_1()
                                    .border_color(rgb(card_border))
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(panel_text))
                                    .child(toggle_label),
                            ))
                            .child(self.track_rect_idx(
                                "nc-group-dismiss",
                                idx,
                                div()
                                    .id(("nc-group-dismiss", id_key))
                                    .when(!is_exiting, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _ev, _win, cx| {
                                                this.dismiss_group(grp_dis.clone(), cx);
                                            },
                                        ))
                                    })
                                    .flex_shrink_0()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(btn_bg))
                                    .border_1()
                                    .border_color(rgb(card_border))
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(muted_card))
                                    .child(SharedString::from(
                                        self.catalog.tr("Dismiss Group").to_string(),
                                    )),
                            )),
                    );
                }

                if let Some(pose) = exit_pose {
                    card_el = card_el
                        .relative()
                        .left(px(pose.offset_x))
                        .opacity(pose.opacity);
                }

                let gap_b = if is_last { 0.0 } else { CARD_GAP_PX };
                rendered_card_ids.push(id);
                cards_list = cards_list.child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .flex_shrink_0()
                        .mb(px(gap_b))
                        .child(card_el),
                );
            }

            let weak_view = cx.entity().downgrade();
            cards_list = cards_list.on_children_prepainted(move |bounds, _win, cx| {
                let _ = weak_view.update(cx, |this, _cx| {
                    this.record_card_bounds(&rendered_card_ids, &bounds);
                });
            });
            cards_col = cards_col.child(cards_list);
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
            let bar_h = list_h.max(120.0);
            let arrow_count = if self.theme.double_arrows { 4.0 } else { 2.0 };
            let track_h = (bar_h - arrow_count * m.scrollbar_breadth).max(m.min_knob_size);
            let (_thumb_top, _thumb_h, travel_px) = self.scrollbar.thumb_geometry(
                track_h,
                self.theme.proportional_scrollbar,
                m.min_knob_size,
            );
            self.scrollbar_travel_px = travel_px;

            let step_ent = cx.entity().downgrade();
            let page_ent = cx.entity().downgrade();
            let thumb_ent = cx.entity().downgrade();
            body_row = body_row.child(self.track_rect(
                "nc-scrollbar",
                renku_vertical_scrollbar(
                    &self.theme,
                    &self.scrollbar,
                    bar_h,
                    move |delta, _win, app| {
                        let _ = step_ent.update(app, |this, cx| {
                            this.scrollbar.scroll_by(delta);
                            cx.notify();
                        });
                    },
                    move |delta, _win, app| {
                        let _ = page_ent.update(app, |this, cx| {
                            this.scrollbar.scroll_by(delta);
                            cx.notify();
                        });
                    },
                    move |ev, _win, app| {
                        let _ = thumb_ent.update(app, |this, cx| {
                            this.scrollbar.begin_drag(f32::from(ev.position.y));
                            cx.notify();
                        });
                    },
                ),
            ));
        } else {
            self.scrollbar_travel_px = 0.0;
            self.scrollbar.end_drag();
        }

        div()
            .id("renku-notification-center-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_hidden()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(inner_bevel))
                    .p(px(12.0))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(header)
                            .child(today_section)
                            .child(filter_bar)
                            .child(body_row)
                            .with_appear_transition(
                                "nc-drawer-appear",
                                if self.dismiss_slide.is_some() {
                                    window_slide_content_transition()
                                } else {
                                    drawer_appear_transition()
                                },
                                drawer_appear_motion(),
                            ),
                    ),
            )
    }
}
