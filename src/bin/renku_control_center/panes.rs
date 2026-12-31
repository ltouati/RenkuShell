// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::types::{
    ControlCenterView, PaneStyle, SLIDER_THUMB_DIAMETER, slider_track_metrics,
};
use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, img, px, rgb,
};
use renku_kit::{ControlState, renku_smooth_slider};
use renku_shell::devices::{
    BtConnState, WifiNetwork, bt_device_class_label, scan_progress_fraction, wifi_signal_bars_for,
};
use renku_shell::icons::{
    ShellIcon, battery_fill_color, battery_icon_dims, battery_icon_image, icon_image,
};
use renku_shell::layout::{DndPreset, format_dnd_remaining};
use renku_shell::status::{
    RENKU_ACCENT_PRESETS, battery_health_percent, battery_power_watts,
    battery_time_remaining_mins, current_unix_secs, format_duration_hm,
};
use std::time::Instant;

impl ControlCenterView {
    pub(crate) fn render_scan_progress_bar(
        &self,
        st: PaneStyle,
        started: Option<Instant>,
        expected_secs: f32,
        track_width: f32,
    ) -> gpui::AnyElement {
        let elapsed = started.map_or(0.0, |t| t.elapsed().as_secs_f32());
        let frac = scan_progress_fraction(elapsed, expected_secs);
        let pct = (frac * 100.0).round() as u8;
        let track_bg = if self.theme.is_dark() { 0x484848 } else { 0xd4d4d4 };
        let fill_w = (track_width * frac).round().max(8.0);
        let bar_h = (5.0 * st.font_scale).round().max(4.0);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px((st.sub_font - 1.0).max(10.0)))
                            .text_color(rgb(st.accent))
                            .child(SharedString::from(
                                self.catalog.tr("Scanning…").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px((st.sub_font - 1.0).max(10.0)))
                            .text_color(rgb(st.muted))
                            .child(format!("{pct}%")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(bar_h))
                    .rounded(px(bar_h * 0.5))
                    .bg(rgb(track_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(px(fill_w))
                            .rounded(px(bar_h * 0.5))
                            .bg(rgb(st.accent)),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_wifi_pane(&mut self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let lock_sz = (12.0 * st.font_scale).round() as u32;
        let check_sz = (14.0 * st.font_scale).round() as u32;
        let row_pad_y = (7.0 * st.font_scale).round();

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .id("cc-wifi-back")
                            .cursor_pointer()
                            .w(px(back_sz))
                            .h(px(back_sz))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.go_back_main(cx);
                                }),
                            )
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronLeft,
                                    chevron_sz,
                                    st.panel_text,
                                    st.btn_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(self.catalog.tr("Wi-Fi").to_string())),
                    ),
            )
            .child(
                div()
                    .id("cc-wifi-scan")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.load_wifi_networks(true, cx);
                        }),
                    )
                    .child(SharedString::from(
                        if self.wifi_scanning {
                            self.catalog.tr("Scanning…")
                        } else {
                            self.catalog.tr("Scan")
                        }
                        .to_string(),
                    )),
            );

        let connected_net = self.wifi_networks.iter().find(|n| n.connected);
        let other_nets: Vec<&WifiNetwork> =
            self.wifi_networks.iter().filter(|n| !n.connected).collect();

        let mut list_body = div()
            .id("cc-wifi-list")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(st.gap_sm));

        let pane_inner_w = (self.popover_width - (28.0 * st.font_scale).round()).max(180.0);
        if self.wifi_scanning {
            list_body = list_body.child(self.render_scan_progress_bar(
                st,
                self.wifi_scan_started,
                3.0,
                pane_inner_w,
            ));
        }

        if let Some(ref err_msg) = self.wifi_auth_error {
            list_body = list_body.child(
                div()
                    .w_full()
                    .px(px(st.card_pad))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(rgb(if self.theme.is_dark() { 0x4b2424 } else { 0xfde8e8 }))
                    .border_1()
                    .border_color(rgb(if self.theme.is_dark() { 0x993d3d } else { 0xd94848 }))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(if self.theme.is_dark() { 0xffb4b4 } else { 0x991b1b }))
                    .child(SharedString::from(err_msg.clone())),
            );
        }

        if let Some(pw_ssid) = self.wifi_password_ssid.clone() {
            self.wifi_password_input.ensure_caret_blink(true, cx);
            let is_empty_pw = self.wifi_password_input.is_empty();
            let input_bg = if self.theme.is_dark() { 0x222222 } else { 0xffffff };
            let caret_visible = self.wifi_password_input.caret_visible();
            let (before, after) = self.wifi_password_display_parts();
            let caret_h = (st.sub_font + 2.0).max(12.0);
            let mut caret_bar = div().w(px(1.0)).h(px(caret_h)).flex_shrink_0();
            if caret_visible {
                caret_bar = caret_bar.bg(rgb(st.panel_text));
            }

            let mut field_row = div()
                .flex_1()
                .min_w(px(0.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(3.0))
                .bg(rgb(input_bg))
                .border_1()
                .border_color(rgb(st.accent))
                .overflow_hidden()
                .flex()
                .flex_row()
                .items_center();

            if is_empty_pw {
                field_row = field_row.child(caret_bar.mr(px(2.0))).child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(st.sub_font))
                        .text_color(rgb(st.muted))
                        .child(SharedString::from(
                            self.catalog.tr("Password (blank uses saved)").to_string(),
                        )),
                );
            } else {
                if !before.is_empty() {
                    field_row = field_row.child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(st.sub_font))
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(before)),
                    );
                }
                field_row = field_row.child(caret_bar);
                if !after.is_empty() {
                    field_row = field_row.child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(st.sub_font))
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(after)),
                    );
                }
            }

            list_body = list_body.child(
                div()
                    .w_full()
                    .p(px(st.card_pad))
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.accent))
                    .flex()
                    .flex_col()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .text_size(px(st.plain_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(format!("{} {}", self.catalog.tr("Join"), pw_ssid)),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(field_row)
                            .child(self.track_rect(
                                "cc-wifi-pw-reveal",
                                div()
                                    .id("cc-wifi-pw-reveal")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(st.btn_bg))
                                    .hover(|s| s.bg(rgb(st.btn_hover)))
                                    .border_1()
                                    .border_color(rgb(st.card_border))
                                    .text_size(px((st.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(st.panel_text))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            this.wifi_password_reveal = !this.wifi_password_reveal;
                                            cx.notify();
                                        }),
                                    )
                                    .child(SharedString::from(
                                        if self.wifi_password_reveal {
                                            self.catalog.tr("Hide")
                                        } else {
                                            self.catalog.tr("Show")
                                        }
                                        .to_string(),
                                    )),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("cc-wifi-pw-cancel")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(st.btn_bg))
                                    .hover(|s| s.bg(rgb(st.btn_hover)))
                                    .border_1()
                                    .border_color(rgb(st.card_border))
                                    .text_size(px(st.sub_font))
                                    .text_color(rgb(st.panel_text))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            this.wifi_password_ssid = None;
                                            this.wifi_password_input.zeroize_clear();
                                            this.wifi_password_reveal = false;
                                            cx.notify();
                                        }),
                                    )
                                    .child(SharedString::from(
                                        self.catalog.tr("Cancel").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .id("cc-wifi-pw-connect")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(4.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(st.accent))
                                    .text_size(px(st.sub_font))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(st.on_accent))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            this.submit_wifi_password(cx);
                                        }),
                                    )
                                    .child(SharedString::from(
                                        self.catalog.tr("Connect").to_string(),
                                    )),
                            ),
                    ),
            );
        } else {
            self.wifi_password_input.ensure_caret_blink(false, cx);
        }

        if self.wifi_networks.is_empty() {
            list_body = list_body.child(
                div()
                    .w_full()
                    .p(px(st.card_pad * 1.5))
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .text_size(px(st.plain_font))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(
                                if self.wifi_scanning {
                                    self.catalog.tr("Scanning…")
                                } else {
                                    self.catalog.tr("No Networks Found")
                                }
                                .to_string(),
                            )),
                    ),
            );
        } else {
            if let Some(net) = connected_net {
                let bars = wifi_signal_bars_for(net.signal);
                let mut right_meta = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0));
                if net.encrypted {
                    right_meta = right_meta.child(
                        img(icon_image(ShellIcon::Lock, lock_sz, st.muted, st.card_bg))
                            .w(px(lock_sz as f32))
                            .h(px(lock_sz as f32)),
                    );
                }
                right_meta = right_meta
                    .child(
                        div()
                            .text_size(px(st.sub_font))
                            .text_color(rgb(st.muted))
                            .child(format!("{}%", net.signal)),
                    )
                    .child(
                        img(icon_image(
                            ShellIcon::Check,
                            check_sz,
                            st.accent,
                            st.card_bg,
                        ))
                        .w(px(check_sz as f32))
                        .h(px(check_sz as f32)),
                    );

                list_body = list_body.child(
                    div()
                        .w_full()
                        .px(px(st.card_pad))
                        .py(px(row_pad_y))
                        .rounded(px(4.0))
                        .bg(rgb(st.card_bg))
                        .border_1()
                        .border_color(rgb(st.accent))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(st.gap_sm))
                        .child(
                            div()
                                .w(px(st.circle_sm))
                                .h(px(st.circle_sm))
                                .rounded(px(st.circle_sm * 0.5))
                                .flex_shrink_0()
                                .bg(rgb(st.accent))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(icon_image(
                                        ShellIcon::WifiSignal(bars),
                                        st.icon_sm,
                                        st.on_accent,
                                        st.accent,
                                    ))
                                    .w(px(st.icon_sm as f32))
                                    .h(px(st.icon_sm as f32)),
                                ),
                        )
                        .child({
                            let mut meta_parts: Vec<String> = Vec::new();
                            if !self.status.ipv4.trim().is_empty() {
                                meta_parts.push(self.status.ipv4.trim().to_string());
                            }
                            if !net.auth_label.is_empty() {
                                meta_parts.push(net.auth_label.clone());
                            }
                            let mut info_col = div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(st.plain_font))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(st.panel_text))
                                        .child(SharedString::from(net.ssid.clone())),
                                );
                            if !meta_parts.is_empty() {
                                info_col = info_col.child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px((st.sub_font - 1.0).max(9.5)))
                                        .text_color(rgb(st.muted))
                                        .child(SharedString::from(meta_parts.join(" · "))),
                                );
                            }
                            info_col
                        })
                        .child(right_meta),
                );
            }

            if !other_nets.is_empty() {
                list_body = list_body.child(
                    div()
                        .pt(px(2.0))
                        .px(px(2.0))
                        .text_size(px(st.sub_font))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(st.muted))
                        .child(SharedString::from(
                            self.catalog.tr("Other Networks").to_string(),
                        )),
                );

                // Render strictly whole Wi-Fi rows so the bottom network is never
                // sliced horizontally in half above the footer; wheel-scroll smoothly
                // when more networks are available than fit in the popover.
                let approx_row_h = (st.circle_sm + row_pad_y * 2.0 + 1.0).max(32.0);
                let overhead_h = (if connected_net.is_some() { 195.0 } else { 125.0 }) * st.font_scale;
                let max_vis = (((self.popover_height - overhead_h) / approx_row_h).floor() as usize)
                    .clamp(4, 14);
                let total_others = other_nets.len();
                let max_off = total_others.saturating_sub(max_vis);
                let start = self.wifi_scroll_offset.min(max_off);
                let end = (start + max_vis).min(total_others);

                let mut others_card = div()
                    .id("cc-wifi-others")
                    .w_full()
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_scroll(cx.listener(move |this, ev: &gpui::ScrollEvent, _w, cx| {
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Lines(pt) => -pt.y,
                            gpui::ScrollDelta::Pixels(pt) => -f32::from(pt.y) / 28.0,
                        };
                        if dy.is_finite() && dy.abs() > 0.05 {
                            let step = if dy > 0.0 { 1isize } else { -1isize };
                            this.wifi_scroll_offset = (this.wifi_scroll_offset as isize + step)
                                .clamp(0, max_off as isize)
                                as usize;
                            cx.notify();
                        }
                    }));

                for (idx, net) in other_nets[start..end].iter().enumerate() {
                    let ssid_click = net.ssid.clone();
                    let enc_click = net.encrypted;
                    let is_joining = self.wifi_connecting_ssid.as_deref() == Some(net.ssid.as_str());
                    let bars = wifi_signal_bars_for(net.signal);

                    let mut right_meta = div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0));
                    if is_joining {
                        right_meta = right_meta.child(
                            div()
                                .text_size(px(st.sub_font))
                                .text_color(rgb(st.accent))
                                .child(SharedString::from(
                                    self.catalog.tr("Connecting…").to_string(),
                                )),
                        );
                    } else {
                        if net.encrypted {
                            right_meta = right_meta.child(
                                img(icon_image(ShellIcon::Lock, lock_sz, st.muted, st.card_bg))
                                    .w(px(lock_sz as f32))
                                    .h(px(lock_sz as f32)),
                            );
                        }
                        right_meta = right_meta.child(
                            div()
                                .text_size(px(st.sub_font))
                                .text_color(rgb(st.muted))
                                .child(format!("{}%", net.signal)),
                        );
                    }

                    let mut row = self.track_rect_idx(
                        "cc-wifi-net",
                        idx,
                        div()
                            .id(("cc-wifi-net", idx))
                            .cursor_pointer()
                            .w_full()
                            .px(px(st.card_pad))
                            .py(px(row_pad_y))
                            .hover(|s| s.bg(rgb(st.row_hover)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(st.gap_sm))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.prompt_or_join_wifi(ssid_click.clone(), enc_click, cx);
                                }),
                            ),
                    )
                        .child(
                            div()
                                .w(px(st.circle_sm))
                                .h(px(st.circle_sm))
                                .rounded(px(st.circle_sm * 0.5))
                                .flex_shrink_0()
                                .bg(rgb(st.circle_off))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(icon_image(
                                        ShellIcon::WifiSignal(bars),
                                        st.icon_sm,
                                        st.panel_text,
                                        st.circle_off,
                                    ))
                                    .w(px(st.icon_sm as f32))
                                    .h(px(st.icon_sm as f32)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(st.plain_font))
                                .text_color(rgb(st.panel_text))
                                .child(SharedString::from(net.ssid.clone())),
                        )
                        .child(right_meta);
                    if idx > 0 {
                        row = row.border_t_1().border_color(rgb(st.card_border));
                    }
                    others_card = others_card.child(row);
                }
                list_body = list_body.child(others_card);
            }
        }

        let mut footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between();
        if self.status.wifi_connected && !self.status.wifi_ssid.trim().is_empty() {
            footer = footer.child(
                div()
                    .id("cc-wifi-disconnect")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.disconnect_wifi(cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Disconnect").to_string(),
                    )),
            );
        } else {
            footer = footer.child(div());
        }
        footer = footer.child(
            div()
                .id("cc-wifi-settings")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(3.0))
                .rounded(px(3.0))
                .bg(rgb(st.btn_bg))
                .hover(|s| s.bg(rgb(st.btn_hover)))
                .border_1()
                .border_color(rgb(st.card_border))
                .text_size(px(st.sub_font))
                .text_color(rgb(st.panel_text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _win, cx| {
                        cx.stop_propagation();
                        this.open_app("/boot/system/preferences/Network", cx);
                    }),
                )
                .child(SharedString::from(
                    self.catalog.tr("Network Settings").to_string(),
                )),
        );

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(st.gap_md))
            .child(header)
            .child(list_body)
            .child(footer)
            .into_any_element()
    }

    pub(crate) fn render_bluetooth_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let check_sz = (14.0 * st.font_scale).round() as u32;
        let row_pad_y = (7.0 * st.font_scale).round();
        let bt_on = self.status.bluetooth_running;

        let mut right_actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0));
        if bt_on {
            right_actions = right_actions.child(
                div()
                    .id("cc-bt-scan")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.load_bluetooth_devices(true, cx);
                        }),
                    )
                    .child(SharedString::from(
                        if self.bt_scanning {
                            self.catalog.tr("Scanning…")
                        } else {
                            self.catalog.tr("Scan")
                        }
                        .to_string(),
                    )),
            );
        }
        right_actions = right_actions.child(
            div()
                .id("cc-bt-power-toggle")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(3.0))
                .rounded(px(3.0))
                .bg(rgb(if bt_on { st.accent } else { st.btn_bg }))
                .border_1()
                .border_color(rgb(if bt_on { st.accent } else { st.card_border }))
                .text_size(px(st.sub_font))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if bt_on { st.on_accent } else { st.panel_text }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _win, cx| {
                        cx.stop_propagation();
                        this.toggle_bluetooth(cx);
                    }),
                )
                .child(SharedString::from(
                    if bt_on {
                        self.catalog.tr("On")
                    } else {
                        self.catalog.tr("Off")
                    }
                    .to_string(),
                )),
        );

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .id("cc-bt-back")
                            .cursor_pointer()
                            .w(px(back_sz))
                            .h(px(back_sz))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.go_back_main(cx);
                                }),
                            )
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronLeft,
                                    chevron_sz,
                                    st.panel_text,
                                    st.btn_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Bluetooth").to_string(),
                            )),
                    ),
            )
            .child(right_actions);

        let mut list_body = div()
            .id("cc-bt-list")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(st.gap_sm));

        let pane_inner_w = (self.popover_width - (28.0 * st.font_scale).round()).max(180.0);
        if bt_on && self.bt_scanning {
            list_body = list_body.child(self.render_scan_progress_bar(
                st,
                self.bt_scan_started,
                5.2,
                pane_inner_w,
            ));
        }

        if !bt_on {
            list_body = list_body.child(
                div()
                    .w_full()
                    .p(px(st.card_pad * 1.6))
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(st.gap_md))
                    .child(
                        div()
                            .w(px((38.0 * st.font_scale).round()))
                            .h(px((38.0 * st.font_scale).round()))
                            .rounded(px((19.0 * st.font_scale).round()))
                            .bg(rgb(st.circle_off))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::Bluetooth,
                                    (20.0 * st.font_scale).round() as u32,
                                    st.panel_text,
                                    st.circle_off,
                                ))
                                .w(px((20.0 * st.font_scale).round()))
                                .h(px((20.0 * st.font_scale).round())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Bluetooth is Off").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .id("cc-bt-turn-on")
                            .cursor_pointer()
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .bg(rgb(st.accent))
                            .text_size(px(st.sub_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(st.on_accent))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.toggle_bluetooth(cx);
                                }),
                            )
                            .child(SharedString::from(
                                self.catalog.tr("Turn On Bluetooth").to_string(),
                            )),
                    ),
            );
        } else if self.bt_devices.is_empty() {
            list_body = list_body.child(
                div()
                    .w_full()
                    .p(px(st.card_pad * 1.6))
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(st.gap_md))
                    .child(
                        div()
                            .text_size(px(st.plain_font))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(
                                if self.bt_scanning {
                                    self.catalog.tr("Scanning…")
                                } else {
                                    self.catalog.tr("No Devices Found")
                                }
                                .to_string(),
                            )),
                    )
                    .child(
                        div()
                            .id("cc-bt-scan-empty")
                            .cursor_pointer()
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .text_size(px(st.sub_font))
                            .text_color(rgb(st.panel_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.load_bluetooth_devices(true, cx);
                                }),
                            )
                            .child(SharedString::from(self.catalog.tr("Scan").to_string())),
                    ),
            );
        } else {
            let mut devs_card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(st.card_bg))
                .border_1()
                .border_color(rgb(st.card_border))
                .overflow_hidden()
                .flex()
                .flex_col();

            for (idx, dev) in self.bt_devices.iter().enumerate() {
                let addr_click = dev.address.clone();
                let is_connected = dev.state == BtConnState::Connected;
                let is_busy = dev.state == BtConnState::Connecting
                    || self.bt_connecting_addr.as_deref() == Some(dev.address.as_str());
                let badge_bg = if is_connected {
                    st.accent
                } else {
                    st.circle_off
                };
                let badge_fg = if is_connected {
                    st.on_accent
                } else {
                    st.panel_text
                };
                let sub = if is_busy {
                    self.catalog.tr("Connecting…").to_string()
                } else if is_connected {
                    self.catalog.tr("Connected").to_string()
                } else {
                    bt_device_class_label(dev.major_class, &self.catalog)
                };

                let mut row = div()
                    .id(("cc-bt-dev", idx))
                    .cursor_pointer()
                    .w_full()
                    .px(px(st.card_pad))
                    .py(px(row_pad_y))
                    .hover(|s| s.bg(rgb(st.row_hover)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(st.gap_sm))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_bluetooth_device(addr_click.clone(), !is_connected, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(st.circle_sm))
                            .h(px(st.circle_sm))
                            .rounded(px(st.circle_sm * 0.5))
                            .flex_shrink_0()
                            .bg(rgb(badge_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::Bluetooth,
                                    st.icon_sm,
                                    badge_fg,
                                    badge_bg,
                                ))
                                .w(px(st.icon_sm as f32))
                                .h(px(st.icon_sm as f32)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(st.plain_font))
                                    .font_weight(if is_connected {
                                        gpui::FontWeight::BOLD
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(rgb(st.panel_text))
                                    .child(SharedString::from(dev.name.clone())),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(st.sub_font))
                                    .text_color(rgb(if is_busy { st.accent } else { st.muted }))
                                    .child(SharedString::from(sub)),
                            ),
                    );
                if is_connected {
                    row = row.child(
                        img(icon_image(
                            ShellIcon::Check,
                            check_sz,
                            st.accent,
                            st.card_bg,
                        ))
                        .w(px(check_sz as f32))
                        .h(px(check_sz as f32)),
                    );
                }
                if idx > 0 {
                    row = row.border_t_1().border_color(rgb(st.card_border));
                }
                devs_card = devs_card.child(row);
            }
            list_body = list_body.child(devs_card);
        }

        let footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id("cc-bt-settings")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/Bluetooth", cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Bluetooth Settings").to_string(),
                    )),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(st.gap_md))
            .child(header)
            .child(list_body)
            .child(footer)
            .into_any_element()
    }

    pub(crate) fn render_sound_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let check_sz = (14.0 * st.font_scale).round() as u32;
        let row_pad_y = (8.0 * st.font_scale).round();

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .id("cc-sound-back")
                            .cursor_pointer()
                            .w(px(back_sz))
                            .h(px(back_sz))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.go_back_main(cx);
                                }),
                            )
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronLeft,
                                    chevron_sz,
                                    st.panel_text,
                                    st.btn_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Sound Output").to_string(),
                            )),
                    ),
            )
            .child(
                div()
                    .id("cc-sound-refresh")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.load_audio_outputs(cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Refresh").to_string(),
                    )),
            );

        let mut list_body = div()
            .id("cc-sound-list")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(st.gap_sm));

        if self.audio_outputs.is_empty() {
            list_body = list_body.child(
                div()
                    .w_full()
                    .p(px(st.card_pad * 1.5))
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(st.plain_font))
                    .text_color(rgb(st.muted))
                    .child(SharedString::from(
                        self.catalog.tr("No Audio Outputs Found").to_string(),
                    )),
            );
        } else {
            let mut card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(st.card_bg))
                .border_1()
                .border_color(rgb(st.card_border))
                .overflow_hidden()
                .flex()
                .flex_col();

            for (idx, out) in self.audio_outputs.iter().enumerate() {
                let addon = out.addon;
                let flavor = out.flavor_id;
                let active = out.active;
                let badge_bg = if active { st.accent } else { st.circle_off };
                let badge_fg = if active { st.on_accent } else { st.panel_text };

                let mut row = div()
                    .id(("cc-audio-out", idx))
                    .cursor_pointer()
                    .w_full()
                    .px(px(st.card_pad))
                    .py(px(row_pad_y))
                    .hover(|s| s.bg(rgb(st.row_hover)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(st.gap_sm))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.select_audio_output(addon, flavor, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(st.circle_sm))
                            .h(px(st.circle_sm))
                            .rounded(px(st.circle_sm * 0.5))
                            .flex_shrink_0()
                            .bg(rgb(badge_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::Speaker,
                                    st.icon_sm,
                                    badge_fg,
                                    badge_bg,
                                ))
                                .w(px(st.icon_sm as f32))
                                .h(px(st.icon_sm as f32)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(st.plain_font))
                            .font_weight(if active {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(out.name.clone())),
                    );
                if active {
                    row = row.child(
                        img(icon_image(
                            ShellIcon::Check,
                            check_sz,
                            st.accent,
                            st.card_bg,
                        ))
                        .w(px(check_sz as f32))
                        .h(px(check_sz as f32)),
                    );
                }
                if idx > 0 {
                    row = row.border_t_1().border_color(rgb(st.card_border));
                }
                card = card.child(row);
            }
            list_body = list_body.child(card);
        }

        let footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id("cc-sound-settings")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/Media", cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Sound Settings").to_string(),
                    )),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(st.gap_md))
            .child(header)
            .child(list_body)
            .child(footer)
            .into_any_element()
    }

    pub(crate) fn render_display_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let (track_left, track_width) = slider_track_metrics(self.popover_width, st.font_scale);
        let night_amber = 0xb86b00;

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .id("cc-disp-back")
                    .cursor_pointer()
                    .w(px(back_sz))
                    .h(px(back_sz))
                    .rounded(px(4.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.go_back_main(cx);
                        }),
                    )
                    .child(
                        img(icon_image(
                            ShellIcon::ChevronLeft,
                            chevron_sz,
                            st.panel_text,
                            st.btn_bg,
                        ))
                        .w(px(chevron_sz as f32))
                        .h(px(chevron_sz as f32)),
                    ),
            )
            .child(
                div()
                    .text_size(px(st.plain_font + 1.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(st.panel_text))
                    .child(SharedString::from(
                        self.catalog.tr("Display & Appearance").to_string(),
                    )),
            );

        let modes: [(u8, &str); 3] = [(0, "Light"), (1, "Dark"), (2, "Auto")];
        let mut mode_row = div().w_full().flex().flex_row().gap(px(6.0));
        for (mode_id, label) in modes {
            let active = self.status.appearance_mode == mode_id;
            mode_row = mode_row.child(
                div()
                    .id(("cc-app-mode", mode_id as usize))
                    .cursor_pointer()
                    .flex_1()
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(rgb(if active { st.accent } else { st.btn_bg }))
                    .border_1()
                    .border_color(rgb(if active { st.accent } else { st.card_border }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(st.sub_font))
                    .font_weight(if active {
                        gpui::FontWeight::BOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(rgb(if active { st.on_accent } else { st.panel_text }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.apply_appearance_mode(mode_id, cx);
                        }),
                    )
                    .child(SharedString::from(self.catalog.tr(label).to_string())),
            );
        }

        let swatch_sz = (24.0 * st.font_scale).round();
        let cur_accent = self.theme.control_highlight;
        let mut swatch_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0));
        for (idx, (_name, preset_rgb)) in RENKU_ACCENT_PRESETS.iter().enumerate() {
            let rgb_val = *preset_rgb;
            let selected = cur_accent == rgb_val;
            swatch_row = swatch_row.child(
                div()
                    .id(("cc-accent-swatch", idx))
                    .cursor_pointer()
                    .w(px(swatch_sz + 4.0))
                    .h(px(swatch_sz + 4.0))
                    .rounded(px((swatch_sz + 4.0) * 0.5))
                    .border_2()
                    .border_color(rgb(if selected { st.panel_text } else { st.card_bg }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.apply_accent_color(rgb_val, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(swatch_sz - 2.0))
                            .h(px(swatch_sz - 2.0))
                            .rounded(px((swatch_sz - 2.0) * 0.5))
                            .bg(rgb(rgb_val)),
                    ),
            );
        }

        let appearance_card = div()
            .w_full()
            .p(px(st.card_pad))
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(st.card_border))
            .flex()
            .flex_col()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .text_size(px(st.sub_font))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(st.panel_text))
                    .child(SharedString::from(
                        self.catalog.tr("Appearance").to_string(),
                    )),
            )
            .child(mode_row)
            .child(
                div()
                    .pt(px(2.0))
                    .text_size(px((st.sub_font - 0.5).max(10.0)))
                    .text_color(rgb(st.muted))
                    .child(SharedString::from(
                        self.catalog.tr("Accent Color").to_string(),
                    )),
            )
            .child(swatch_row);

        let ns_on = self.status.night_shift_enabled;
        let kelvin = self.status.night_shift_kelvin.clamp(2000, 6500);
        let kelvin_slider_el = self.track_rect(
            "cc-kelvin-slider",
            renku_smooth_slider(
                &self.theme,
                &self.kelvin_slider,
                track_width,
                night_amber,
                ControlState::NORMAL,
                cx.listener(move |this, ev: &MouseDownEvent, _win, cx| {
                    cx.stop_propagation();
                    let next = this.kelvin_slider.begin_drag(
                        f32::from(ev.position.x),
                        track_left,
                        track_width,
                        SLIDER_THUMB_DIAMETER,
                    );
                    this.apply_kelvin_slider(next, true, cx);
                }),
            ),
        );

        let night_shift_card = div()
            .w_full()
            .p(px(st.card_pad))
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(if ns_on { night_amber } else { st.card_border }))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(st.sub_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(st.panel_text))
                                    .child(SharedString::from(
                                        self.catalog.tr("Night Shift").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px((st.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(st.muted))
                                    .child(format!("{kelvin}K")),
                            ),
                    )
                    .child(
                        div()
                            .id("cc-disp-ns-toggle")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .bg(rgb(if ns_on { night_amber } else { st.btn_bg }))
                            .border_1()
                            .border_color(rgb(if ns_on { night_amber } else { st.card_border }))
                            .text_size(px(st.sub_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(if ns_on { 0xffffff } else { st.panel_text }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.toggle_night_shift(cx);
                                }),
                            )
                            .child(SharedString::from(
                                if ns_on {
                                    self.catalog.tr("On")
                                } else {
                                    self.catalog.tr("Off")
                                }
                                .to_string(),
                            )),
                    ),
            )
            .child(kelvin_slider_el)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px((st.sub_font - 1.5).max(9.5)))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(self.catalog.tr("Cooler").to_string())),
                    )
                    .child(
                        div()
                            .text_size(px((st.sub_font - 1.5).max(9.5)))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(self.catalog.tr("Warmer").to_string())),
                    ),
            );

        let disp_meta = if self.status.display_width > 0 && self.status.display_height > 0 {
            if self.status.display_refresh_hz > 0 {
                format!(
                    "{} × {} · {} Hz",
                    self.status.display_width,
                    self.status.display_height,
                    self.status.display_refresh_hz
                )
            } else {
                format!(
                    "{} × {}",
                    self.status.display_width, self.status.display_height
                )
            }
        } else {
            String::new()
        };

        let footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px((st.sub_font - 0.5).max(10.0)))
                    .text_color(rgb(st.muted))
                    .child(SharedString::from(disp_meta)),
            )
            .child(
                div()
                    .id("cc-disp-settings")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/Screen", cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Display Settings").to_string(),
                    )),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(st.gap_md))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(st.gap_md))
                    .child(header)
                    .child(appearance_card)
                    .child(night_shift_card),
            )
            .child(footer)
            .into_any_element()
    }

    pub(crate) fn render_battery_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let is_dark = self.theme.is_dark();
        let pct = self.status.battery_percent.min(100);
        let bat_h = (22.0 * st.font_scale).round() as u32;
        let (bat_w, bat_h) = battery_icon_dims(bat_h);
        let bat_fill = battery_fill_color(pct, self.status.battery_charging, st.panel_text, is_dark);

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .id("cc-bat-back")
                    .cursor_pointer()
                    .w(px(back_sz))
                    .h(px(back_sz))
                    .rounded(px(4.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.go_back_main(cx);
                        }),
                    )
                    .child(
                        img(icon_image(
                            ShellIcon::ChevronLeft,
                            chevron_sz,
                            st.panel_text,
                            st.btn_bg,
                        ))
                        .w(px(chevron_sz as f32))
                        .h(px(chevron_sz as f32)),
                    ),
            )
            .child(
                div()
                    .text_size(px(st.plain_font + 1.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(st.panel_text))
                    .child(SharedString::from(
                        self.catalog.tr("Battery & Power").to_string(),
                    )),
            );

        let state_text = if self.status.battery_charging {
            if let Some(mins) = battery_time_remaining_mins(
                self.status.battery_capacity,
                self.status.battery_full_charge,
                self.status.battery_rate,
                true,
            ) && mins > 0
            {
                format!(
                    "{} · {} {}",
                    self.catalog.tr("Charging"),
                    format_duration_hm(mins),
                    self.catalog.tr("until full")
                )
            } else {
                self.catalog.tr("Charging").to_string()
            }
        } else if let Some(mins) = battery_time_remaining_mins(
            self.status.battery_capacity,
            self.status.battery_full_charge,
            self.status.battery_rate,
            false,
        ) && mins > 0
        {
            format!(
                "{} {}",
                format_duration_hm(mins),
                self.catalog.tr("remaining")
            )
        } else {
            self.catalog.tr("On Battery").to_string()
        };

        let health = battery_health_percent(
            self.status.battery_full_charge,
            self.status.battery_design_capacity,
        );
        let watts = battery_power_watts(
            self.status.battery_rate,
            self.status.battery_voltage_mv,
            self.status.battery_power_unit,
        );

        let mut metric_rows = div().w_full().flex().flex_col().gap(px(5.0));
        let add_metric = |parent: gpui::Div, label: String, val: String| {
            parent.child(
                div()
                    .w_full()
                    .pt(px(5.0))
                    .border_t_1()
                    .border_color(rgb(st.card_border))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(st.sub_font))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(label)),
                    )
                    .child(
                        div()
                            .text_size(px(st.sub_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(val)),
                    ),
            )
        };
        if let Some(w) = watts {
            let lbl = if self.status.battery_charging {
                self.catalog.tr("Charge Power")
            } else {
                self.catalog.tr("Power Draw")
            };
            metric_rows = add_metric(metric_rows, lbl.to_string(), format!("{w:.1} W"));
        }
        if let Some(h) = health {
            metric_rows = add_metric(
                metric_rows,
                self.catalog.tr("Battery Health").to_string(),
                format!("{h}%"),
            );
        }
        if self.status.battery_voltage_mv > 0 && self.status.battery_voltage_mv != u32::MAX {
            metric_rows = add_metric(
                metric_rows,
                self.catalog.tr("Voltage").to_string(),
                format!("{:.2} V", (self.status.battery_voltage_mv as f32) / 1000.0),
            );
        }

        let summary_card = div()
            .w_full()
            .p(px(st.card_pad))
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(st.card_border))
            .flex()
            .flex_col()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_md))
                    .child(
                        img(battery_icon_image(
                            pct,
                            self.status.battery_charging,
                            bat_h,
                            st.panel_text,
                            bat_fill,
                            st.card_bg,
                        ))
                        .w(px(bat_w as f32))
                        .h(px(bat_h as f32)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(st.plain_font + 3.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(st.panel_text))
                                    .child(format!("{pct}%")),
                            )
                            .child(
                                div()
                                    .text_size(px(st.sub_font))
                                    .text_color(rgb(st.muted))
                                    .child(SharedString::from(state_text)),
                            ),
                    ),
            )
            .child(metric_rows);

        let keep_on = self.status.keep_awake;
        let keep_awake_card = div()
            .id("cc-keep-awake-toggle")
            .cursor_pointer()
            .w_full()
            .p(px(st.card_pad))
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(if keep_on { st.accent } else { st.card_border }))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, _win, cx| {
                    cx.stop_propagation();
                    this.toggle_keep_awake(cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(st.plain_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Keep Awake").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px((st.sub_font - 0.5).max(10.0)))
                            .text_color(rgb(st.muted))
                            .child(SharedString::from(
                                self.catalog
                                    .tr("Prevent screen blanking and sleep")
                                    .to_string(),
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(if keep_on { st.accent } else { st.btn_bg }))
                    .border_1()
                    .border_color(rgb(if keep_on { st.accent } else { st.card_border }))
                    .text_size(px(st.sub_font))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if keep_on { st.on_accent } else { st.panel_text }))
                    .child(SharedString::from(
                        if keep_on {
                            self.catalog.tr("On")
                        } else {
                            self.catalog.tr("Off")
                        }
                        .to_string(),
                    )),
            );

        let footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id("cc-power-settings")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/ScreenSaver", cx);
                        }),
                    )
                    .child(SharedString::from(
                        self.catalog.tr("Power Settings").to_string(),
                    )),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(st.gap_md))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(st.gap_md))
                    .child(header)
                    .child(summary_card)
                    .child(keep_awake_card),
            )
            .child(footer)
            .into_any_element()
    }

    pub(crate) fn render_dnd_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let check_sz = (14.0 * st.font_scale).round() as u32;
        let row_pad_y = (9.0 * st.font_scale).round();
        let now = current_unix_secs();
        let dnd_status = format_dnd_remaining(
            self.status.dnd_enabled,
            self.status.dnd_until,
            now,
            &self.catalog,
        );

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .id("cc-dnd-back")
                            .cursor_pointer()
                            .w(px(back_sz))
                            .h(px(back_sz))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.go_back_main(cx);
                                }),
                            )
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronLeft,
                                    chevron_sz,
                                    st.panel_text,
                                    st.btn_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Do Not Disturb").to_string(),
                            )),
                    ),
            )
            .child(
                div()
                    .text_size(px(st.sub_font))
                    .text_color(rgb(if self.status.dnd_enabled { st.accent } else { st.muted }))
                    .child(SharedString::from(dnd_status)),
            );

        let presets: [(DndPreset, &str, &str); 4] = [
            (
                DndPreset::ForOneHour,
                "For 1 Hour",
                "Silence popups and sounds for 60 minutes",
            ),
            (
                DndPreset::UntilEvening,
                "Until Evening",
                "Silence notifications until 19:00",
            ),
            (
                DndPreset::Indefinite,
                "Until Turned Off",
                "Stay silenced until you switch it back off",
            ),
            (
                DndPreset::Off,
                "Turn Off",
                "Allow notifications and sounds immediately",
            ),
        ];

        let mut card = div()
            .w_full()
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(st.card_border))
            .overflow_hidden()
            .flex()
            .flex_col();

        let active_preset = self.active_dnd_preset_resolved();
        for (idx, (preset, title, desc)) in presets.into_iter().enumerate() {
            let is_active = active_preset == Some(preset);
            let mut row = self.track_rect_idx(
                "cc-dnd-preset",
                idx,
                div()
                    .id(("cc-dnd-preset", idx))
                    .cursor_pointer()
                    .w_full()
                    .px(px(st.card_pad))
                    .py(px(row_pad_y))
                    .hover(|s| s.bg(rgb(st.row_hover)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(st.gap_sm))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.apply_dnd_preset(preset, cx);
                        }),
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
                                .text_size(px(st.plain_font))
                                .font_weight(if is_active {
                                    gpui::FontWeight::BOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(rgb(st.panel_text))
                                .child(SharedString::from(self.catalog.tr(title).to_string())),
                        )
                        .child(
                            div()
                                .text_size(px((st.sub_font - 0.5).max(10.0)))
                                .text_color(rgb(st.muted))
                                .child(SharedString::from(self.catalog.tr(desc).to_string())),
                        ),
                );
            if is_active {
                row = row.child(
                    img(icon_image(
                        ShellIcon::Check,
                        check_sz,
                        st.accent,
                        st.card_bg,
                    ))
                    .w(px(check_sz as f32))
                    .h(px(check_sz as f32)),
                );
            }
            if idx > 0 {
                row = row.border_t_1().border_color(rgb(st.card_border));
            }
            card = card.child(row);
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(st.gap_md))
            .child(header)
            .child(card)
            .into_any_element()
    }

    pub(crate) fn render_customize_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let chevron_sz = (14.0 * st.font_scale).round() as u32;
        let back_sz = (24.0 * st.font_scale).round();
        let row_pad_y = (7.0 * st.font_scale).round();

        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(st.gap_sm))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(st.gap_sm))
                    .child(
                        div()
                            .id("cc-cust-back")
                            .cursor_pointer()
                            .w(px(back_sz))
                            .h(px(back_sz))
                            .rounded(px(4.0))
                            .bg(rgb(st.btn_bg))
                            .hover(|s| s.bg(rgb(st.btn_hover)))
                            .border_1()
                            .border_color(rgb(st.card_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.go_back_main(cx);
                                }),
                            )
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronLeft,
                                    chevron_sz,
                                    st.panel_text,
                                    st.btn_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(st.plain_font + 1.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(st.panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Customize Controls").to_string(),
                            )),
                    ),
            )
            .child(self.track_rect(
                "cc-cust-reset",
                div()
                    .id("cc-cust-reset")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(st.btn_bg))
                    .hover(|s| s.bg(rgb(st.btn_hover)))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .text_size(px(st.sub_font))
                    .text_color(rgb(st.panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            let wids: Vec<String> =
                                this.custom_widgets.iter().map(|w| w.id.clone()).collect();
                            this.layout.reset_defaults(&wids);
                            this.fit_popover_height();
                            this.save_layout(cx);
                            cx.notify();
                        }),
                    )
                    .child(SharedString::from(self.catalog.tr("Reset").to_string())),
            ));

        let mut list_card = div()
            .id("cc-cust-list")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .rounded(px(4.0))
            .bg(rgb(st.card_bg))
            .border_1()
            .border_color(rgb(st.card_border))
            .flex()
            .flex_col();

        let total = self.layout.order.len();
        for (idx, id) in self.layout.order.iter().enumerate() {
            let visible = self.layout.is_visible(id);
            let label = self.layout_module_label(id);
            let id_up = id.clone();
            let id_dn = id.clone();
            let id_vis = id.clone();

            let mut row = div()
                .w_full()
                .px(px(st.card_pad))
                .py(px(row_pad_y))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(st.plain_font))
                        .text_color(rgb(if visible { st.panel_text } else { st.muted }))
                        .child(SharedString::from(label)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child({
                            let arrow_sz = (12.0 * st.font_scale).round() as u32;
                            let up_fg = if idx > 0 { st.panel_text } else { st.muted };
                            self.track_rect_idx(
                                "cc-cust-up",
                                idx,
                                div()
                                    .id(("cc-cust-up", idx))
                                    .cursor_pointer()
                                    .w(px((22.0 * st.font_scale).round()))
                                    .h(px((22.0 * st.font_scale).round()))
                                    .rounded(px(3.0))
                                    .bg(rgb(st.btn_bg))
                                    .hover(|s| s.bg(rgb(st.btn_hover)))
                                    .border_1()
                                    .border_color(rgb(st.card_border))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            if this.layout.move_up(&id_up) {
                                                this.save_layout(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(
                                        img(icon_image(
                                            ShellIcon::ChevronUp,
                                            arrow_sz,
                                            up_fg,
                                            st.btn_bg,
                                        ))
                                        .w(px(arrow_sz as f32))
                                        .h(px(arrow_sz as f32)),
                                    ),
                            )
                        })
                        .child({
                            let arrow_sz = (12.0 * st.font_scale).round() as u32;
                            let dn_fg = if idx + 1 < total {
                                st.panel_text
                            } else {
                                st.muted
                            };
                            self.track_rect_idx(
                                "cc-cust-dn",
                                idx,
                                div()
                                    .id(("cc-cust-dn", idx))
                                    .cursor_pointer()
                                    .w(px((22.0 * st.font_scale).round()))
                                    .h(px((22.0 * st.font_scale).round()))
                                    .rounded(px(3.0))
                                    .bg(rgb(st.btn_bg))
                                    .hover(|s| s.bg(rgb(st.btn_hover)))
                                    .border_1()
                                    .border_color(rgb(st.card_border))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            if this.layout.move_down(&id_dn) {
                                                this.save_layout(cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(
                                        img(icon_image(
                                            ShellIcon::ChevronDown,
                                            arrow_sz,
                                            dn_fg,
                                            st.btn_bg,
                                        ))
                                        .w(px(arrow_sz as f32))
                                        .h(px(arrow_sz as f32)),
                                    ),
                            )
                        })
                        .child(self.track_rect_idx(
                            "cc-cust-vis",
                            idx,
                            div()
                                .id(("cc-cust-vis", idx))
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(2.0))
                                .rounded(px(3.0))
                                .bg(rgb(if visible { st.accent } else { st.btn_bg }))
                                .border_1()
                                .border_color(rgb(if visible {
                                    st.accent
                                } else {
                                    st.card_border
                                }))
                                .text_size(px(st.sub_font))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(if visible { st.on_accent } else { st.panel_text }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _ev, _win, cx| {
                                        cx.stop_propagation();
                                        if this.layout.toggle_visible(&id_vis) {
                                            this.fit_popover_height();
                                            this.save_layout(cx);
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(SharedString::from(
                                    if visible {
                                        self.catalog.tr("Shown")
                                    } else {
                                        self.catalog.tr("Hidden")
                                    }
                                    .to_string(),
                                )),
                        )),
                );
            if idx > 0 {
                row = row.border_t_1().border_color(rgb(st.card_border));
            }
            list_card = list_card.child(row);
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(st.gap_md))
            .child(header)
            .child(list_card)
            .into_any_element()
    }
}
