// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::types::{
    ActivePane, ControlCenterView, PaneStyle, SLIDER_THUMB_DIAMETER, slider_track_metrics,
};
use gpui::{
    Context, ImageSource, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, img, px,
    rgb,
};
use renku_kit::animation::{AnimColor, RenkuAnimateExt};
use renku_kit::{
    B_DARKEN_2_TINT, ControlState, SliderState, renku_smooth_slider, tint_color,
};
use renku_shell::bridge;
use renku_shell::devices::BtConnState;
use renku_shell::equalizer::{equalizer_bar_levels, equalizer_bar_pixel_heights};
use renku_shell::icons::{
    ShellIcon, battery_fill_color, battery_icon_dims, battery_icon_image, icon_image,
};
use renku_shell::layout::format_dnd_remaining;
use renku_shell::media_thumb::{is_video_path, parse_file_uri};
use renku_shell::plugins::{ControlWidget, ControlWidgetKind};
use renku_shell::shell_anim::{
    PaneNavDirection, meter_fill_motion, pane_motion, pane_transition, toggle_bg_motion,
    window_slide_content_transition,
};
use renku_shell::status::{
    NetworkKind, animated_tile_fg, blend_rgb, contrast_on, current_unix_secs,
    ensure_white_text_accent, format_media_time, media_progress_fraction,
};
use std::collections::HashMap;

impl Render for ControlCenterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for stale in self.stale_images.drain(..) {
            let _ = window.drop_image(stale);
        }
        renku_kit::flush_evicted_kit_images(window, cx);
        let is_dark = self.theme.is_dark();
        let m = self.theme.metrics();
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let outer_pad = (12.0 * font_scale).round();
        let card_pad = (10.0 * font_scale).round();
        let gap_sm = (8.0 * font_scale).round();
        let gap_md = (10.0 * font_scale).round();
        let circle_lg = (28.0 * font_scale).round();
        let circle_sm = (24.0 * font_scale).round();
        let icon_lg = (16.0 * font_scale).round() as u32;
        let icon_md = (15.0 * font_scale).round() as u32;
        let icon_sm = (14.0 * font_scale).round() as u32;

        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let muted = blend_rgb(panel_text, panel_bg, 0.36);
        let card_bg = if is_dark { 0x353535 } else { 0xf4f4f4 };
        let card_border = if is_dark { 0x4c4c4c } else { 0xbdbdbd };
        let outer_border = if is_dark {
            0x545454
        } else {
            tint_color(panel_bg, B_DARKEN_2_TINT)
        };
        let circle_off = if is_dark { 0x4a4a4a } else { 0xd4d4d4 };
        let accent = ensure_white_text_accent(self.theme.control_highlight);
        let on_accent = contrast_on(accent);
        let night_amber = 0xb86b00;
        let btn_bg = if is_dark { 0x444444 } else { 0xe6e6e6 };
        let btn_hover = if is_dark { 0x525252 } else { 0xdadada };
        let row_hover = if is_dark { 0x414141 } else { 0xeaeaea };
        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        let pane_gen = self.pane_nav.generation();
        let pane_dir = self.pane_nav.direction();

        if self.active_pane() != ActivePane::Main {
            let pane_style = PaneStyle {
                font_scale,
                plain_font: m.plain_font,
                sub_font: m.sub_font,
                card_pad,
                gap_sm,
                gap_md,
                circle_sm,
                icon_sm,
                panel_text,
                muted,
                card_bg,
                card_border,
                circle_off,
                accent,
                on_accent,
                btn_bg,
                btn_hover,
                row_hover,
            };
            let content = match self.active_pane() {
                ActivePane::Wifi => self.render_wifi_pane(pane_style, cx),
                ActivePane::Bluetooth => self.render_bluetooth_pane(pane_style, cx),
                ActivePane::Sound => self.render_sound_pane(pane_style, cx),
                ActivePane::Display => self.render_display_pane(pane_style, cx),
                ActivePane::Battery => self.render_battery_pane(pane_style, cx),
                ActivePane::Dnd => self.render_dnd_pane(pane_style, cx),
                ActivePane::Customize => self.render_customize_pane(pane_style, cx),
                ActivePane::Main => unreachable!(),
            };
            return self.wrap_popover_pane(
                content,
                pane_gen,
                pane_dir,
                panel_bg,
                outer_border,
                inner_bevel,
                outer_pad,
                cx,
            );
        }

        let (track_left, track_width) = slider_track_metrics(self.popover_width, font_scale);

        // Row 1 Left: Connectivity card (Wi-Fi/Ethernet + Bluetooth with `>` pickers)
        let net_sub = self.status.network_subtitle(&self.catalog);
        let bt_connected_name = self
            .bt_devices
            .iter()
            .find(|d| d.state == BtConnState::Connected)
            .map(|d| d.name.clone());
        let bt_sub = if !self.status.bluetooth_running {
            self.catalog.tr("Off").to_string()
        } else if let Some(name) = bt_connected_name {
            name
        } else {
            self.catalog.tr("On").to_string()
        };
        let chevron_sz = (12.0 * font_scale).round() as u32;
        let chevron_btn_sz = (20.0 * font_scale).round();

        let wifi_connected = self.status.wifi_connected;
        let bt_running = self.status.bluetooth_running;
        let wifi_circle_bg = if wifi_connected { accent } else { circle_off };
        let bt_circle_bg = if bt_running { accent } else { circle_off };

        let net_title = self.status.network_title(&self.catalog);
        let net_signal_pct = self.status.wifi_signal_percent();
        let net_icon = match self.status.network_kind {
            NetworkKind::Ethernet => ShellIcon::Ethernet,
            NetworkKind::Wifi => {
                if self.status.wifi_connected && net_signal_pct.is_some() {
                    ShellIcon::WifiSignal(self.status.wifi_signal_bars())
                } else {
                    ShellIcon::Wifi
                }
            }
            NetworkKind::Unknown => ShellIcon::Wifi,
        };

        let mut net_title_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_baseline()
            .justify_between()
            .gap(px(4.0))
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(m.plain_font))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(panel_text))
                    .child(SharedString::from(net_title)),
            );
        if let Some(sig) = net_signal_pct {
            net_title_row = net_title_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(muted))
                    .child(format!("{sig}%")),
            );
        }

        let is_wifi = self.status.network_kind == NetworkKind::Wifi;
        let mut wifi_row = self.track_rect("cc-wifi-row", div()
            .id("cc-wifi-row")
            .cursor_pointer()
            .rounded(px(4.0))
            .hover(|s| s.bg(rgb(row_hover)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap_sm))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _ev, _win, cx| {
                    cx.stop_propagation();
                    if is_wifi {
                        this.open_wifi_pane(cx);
                    } else {
                        this.open_app("/boot/system/preferences/Network", cx);
                    }
                }),
            ));
        wifi_row = wifi_row
            .child(
                div()
                    .w(px(circle_lg))
                    .h(px(circle_lg))
                    .rounded(px(circle_lg * 0.5))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .animated("cc-wifi-circle-bg", toggle_bg_motion())
                    .value(AnimColor::rgb(wifi_circle_bg), move |el, cur_bg| {
                        let (fg, use_active) = animated_tile_fg(
                            cur_bg.to_hex_rgb(),
                            is_dark,
                            wifi_connected,
                            panel_text,
                            on_accent,
                        );
                        let icon_bg = if use_active { accent } else { circle_off };
                        el.bg(cur_bg.to_hsla()).child(
                            img(icon_image(net_icon, icon_lg, fg, icon_bg))
                                .w(px(icon_lg as f32))
                                .h(px(icon_lg as f32)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(net_title_row)
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted))
                            .child(net_sub),
                    ),
            );
        if is_wifi {
            wifi_row = wifi_row.child(
                div()
                    .id("cc-wifi-chevron")
                    .w(px(chevron_btn_sz))
                    .h(px(chevron_btn_sz))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .hover(|s| s.bg(rgb(btn_hover)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(icon_image(
                            ShellIcon::ChevronRight,
                            chevron_sz,
                            muted,
                            card_bg,
                        ))
                        .w(px(chevron_sz as f32))
                        .h(px(chevron_sz as f32)),
                    ),
            );
        }

        let connectivity_card = div()
            .flex_1()
            .min_w(px(0.0))
            .p(px(card_pad))
            .rounded(px(4.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(gap_md))
            .child(wifi_row)
            .child(self.track_rect(
                "cc-bt-row",
                div()
                    .id("cc-bt-row")
                    .cursor_pointer()
                    .rounded(px(4.0))
                    .hover(|s| s.bg(rgb(row_hover)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap_sm))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_bluetooth_pane(cx);
                        }),
                    )
                    .child(
                        div()
                            .id("cc-bt-circle")
                            .w(px(circle_lg))
                            .h(px(circle_lg))
                            .rounded(px(circle_lg * 0.5))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.toggle_bluetooth(cx);
                                }),
                            )
                            .animated("cc-bt-circle-bg", toggle_bg_motion())
                            .value(AnimColor::rgb(bt_circle_bg), move |el, cur_bg| {
                                let (fg, use_active) = animated_tile_fg(
                                    cur_bg.to_hex_rgb(),
                                    is_dark,
                                    bt_running,
                                    panel_text,
                                    on_accent,
                                );
                                let icon_bg = if use_active { accent } else { circle_off };
                                el.bg(cur_bg.to_hsla()).child(
                                    img(icon_image(
                                        ShellIcon::Bluetooth,
                                        icon_lg,
                                        fg,
                                        icon_bg,
                                    ))
                                    .w(px(icon_lg as f32))
                                    .h(px(icon_lg as f32)),
                                )
                            }),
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
                                    .text_size(px(m.plain_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(panel_text))
                                    .child(SharedString::from(
                                        self.catalog.tr("Bluetooth").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(muted))
                                    .child(bt_sub),
                            ),
                    )
                    .child(
                        div()
                            .id("cc-bt-chevron")
                            .w(px(chevron_btn_sz))
                            .h(px(chevron_btn_sz))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .hover(|s| s.bg(rgb(btn_hover)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::ChevronRight,
                                    chevron_sz,
                                    muted,
                                    card_bg,
                                ))
                                .w(px(chevron_sz as f32))
                                .h(px(chevron_sz as f32)),
                            ),
                    ),
            ));

        // Row 1 Right: Do Not Disturb + [Dark Mode | Night Shift]
        let dnd_on = self.status.dnd_enabled;
        let dnd_circle_bg = if dnd_on {
            blend_rgb(on_accent, accent, 0.78)
        } else {
            circle_off
        };
        let dnd_icon_fg = if dnd_on { on_accent } else { panel_text };
        let dnd_sub = if dnd_on && self.status.dnd_until > 0 {
            Some(format_dnd_remaining(
                true,
                self.status.dnd_until,
                current_unix_secs(),
                &self.catalog,
            ))
        } else {
            None
        };

        let dnd_title_str = self.catalog.tr("Do Not Disturb").to_string();
        let dnd_tile_bg = if dnd_on { accent } else { card_bg };
        let dnd_sub_font = (m.sub_font - 0.8).max(10.0);

        let dnd_tile = self.track_rect(
            "cc-dnd-tile",
            div()
                .id("cc-dnd-tile")
                .cursor_pointer()
                .w_full()
                .px(px(5.0))
                .py(px(gap_sm))
                .rounded(px(4.0))
                .border_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _win, cx| {
                        cx.stop_propagation();
                        this.navigate_pane(ActivePane::Dnd);
                        cx.notify();
                    }),
                ),
        )
            .child(
                div()
                    .id("cc-dnd-circle")
                    .w(px(circle_sm))
                    .h(px(circle_sm))
                    .rounded(px(circle_sm * 0.5))
                    .bg(rgb(dnd_circle_bg))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_dnd(cx);
                        }),
                    )
                    .child(
                        img(icon_image(
                            ShellIcon::Moon,
                            icon_sm,
                            dnd_icon_fg,
                            dnd_circle_bg,
                        ))
                        .w(px(icon_sm as f32))
                        .h(px(icon_sm as f32)),
                    ),
            )
            .animated("cc-dnd-tile-anim", toggle_bg_motion())
            .border_color(if dnd_on { accent } else { card_border })
            .value(AnimColor::rgb(dnd_tile_bg), move |el, cur_bg| {
                let (cur_fg, use_active) = animated_tile_fg(
                    cur_bg.to_hex_rgb(),
                    is_dark,
                    dnd_on,
                    panel_text,
                    on_accent,
                );
                let chev_fg = if use_active { on_accent } else { muted };
                let chev_bg = if use_active { accent } else { card_bg };
                let mut text_col = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(dnd_sub_font))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(cur_fg))
                            .child(SharedString::from(dnd_title_str)),
                    );
                if let Some(sub) = dnd_sub {
                    let sub_fg = if use_active {
                        blend_rgb(on_accent, accent, 0.22)
                    } else {
                        muted
                    };
                    text_col = text_col.child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((dnd_sub_font - 1.5).max(9.5)))
                            .text_color(rgb(sub_fg))
                            .child(SharedString::from(sub)),
                    );
                }
                el.bg(cur_bg.to_hsla()).child(text_col).child(
                    img(icon_image(
                        ShellIcon::ChevronRight,
                        chevron_sz,
                        chev_fg,
                        chev_bg,
                    ))
                    .w(px(chevron_sz as f32))
                    .h(px(chevron_sz as f32)),
                )
            });

        let dark_on = self.status.dark_mode;
        let dark_tile_bg = if dark_on { accent } else { card_bg };
        let dark_label_str = self.catalog.tr("Dark Mode").to_string();

        let ns_on = self.status.night_shift_enabled;
        let ns_tile_bg = if ns_on { night_amber } else { card_bg };
        let ns_label_str = self.catalog.tr("Night Shift").to_string();

        let tile_label_sz = (m.sub_font - 2.0).max(9.5);
        let quick_tiles = div()
            .w_full()
            .flex_1()
            .flex()
            .flex_row()
            .gap(px(gap_sm))
            .child(
                div()
                    .id("cc-dark-tile")
                    .cursor_pointer()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(px(2.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .border_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(3.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_dark_mode(cx);
                        }),
                    )
                    .animated("cc-dark-tile-anim", toggle_bg_motion())
                    .border_color(if dark_on { accent } else { card_border })
                    .value(AnimColor::rgb(dark_tile_bg), move |el, cur_bg| {
                        let (fg, use_active) = animated_tile_fg(
                            cur_bg.to_hex_rgb(),
                            is_dark,
                            dark_on,
                            panel_text,
                            on_accent,
                        );
                        let icon_bg = if use_active { accent } else { card_bg };
                        el.bg(cur_bg.to_hsla())
                            .child(
                                img(icon_image(ShellIcon::DarkMode, icon_md, fg, icon_bg))
                                    .w(px(icon_md as f32))
                                    .h(px(icon_md as f32)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .text_center()
                                    .line_height(gpui::relative(1.12))
                                    .text_size(px(tile_label_sz))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(fg))
                                    .child(SharedString::from(dark_label_str)),
                            )
                    }),
            )
            .child(
                div()
                    .id("cc-night-tile")
                    .cursor_pointer()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(px(2.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .border_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(3.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_night_shift(cx);
                        }),
                    )
                    .animated("cc-night-tile-anim", toggle_bg_motion())
                    .border_color(if ns_on { night_amber } else { card_border })
                    .value(AnimColor::rgb(ns_tile_bg), move |el, cur_bg| {
                        let (fg, use_active) = animated_tile_fg(
                            cur_bg.to_hex_rgb(),
                            is_dark,
                            ns_on,
                            panel_text,
                            0xffffff,
                        );
                        let icon_bg = if use_active { night_amber } else { card_bg };
                        el.bg(cur_bg.to_hsla())
                            .child(
                                img(icon_image(ShellIcon::Sun, icon_md, fg, icon_bg))
                                    .w(px(icon_md as f32))
                                    .h(px(icon_md as f32)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .text_center()
                                    .line_height(gpui::relative(1.12))
                                    .text_size(px(tile_label_sz))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(fg))
                                    .child(SharedString::from(ns_label_str)),
                            )
                    }),
            );

        let cast_label_str = self.catalog.tr("Cast").to_string();
        let quick_tiles = quick_tiles.child(
            div()
                .id("cc-cast-tile")
                .cursor_pointer()
                .flex_1()
                .min_w(px(0.0))
                .px(px(2.0))
                .py(px(5.0))
                .rounded(px(4.0))
                .bg(rgb(card_bg))
                .hover(|s| s.bg(rgb(btn_hover)))
                .border_1()
                .border_color(rgb(card_border))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(3.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _win, cx| {
                        cx.stop_propagation();
                        this.open_app("/boot/system/apps/Cast", cx);
                    }),
                )
                .child(
                    img(icon_image(
                        ShellIcon::ScreenMirroring,
                        icon_md,
                        panel_text,
                        card_bg,
                    ))
                    .w(px(icon_md as f32))
                    .h(px(icon_md as f32)),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .text_center()
                        .line_height(gpui::relative(1.12))
                        .text_size(px(tile_label_sz))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(panel_text))
                        .child(SharedString::from(cast_label_str)),
                ),
        );

        let top_grid = div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(gap_md))
            .child(connectivity_card)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(gap_sm))
                    .child(dnd_tile)
                    .child(quick_tiles),
            );

        // Row 2: Display Brightness card
        let brightness_slider = self.track_rect(
            "cc-brightness-slider",
            renku_smooth_slider(
                &self.theme,
                &self.brightness_slider,
                track_width,
                accent,
                ControlState::NORMAL,
                cx.listener(move |this, ev: &MouseDownEvent, _win, cx| {
                    cx.stop_propagation();
                    let next = this.brightness_slider.begin_drag(
                        f32::from(ev.position.x),
                        track_left,
                        track_width,
                        SLIDER_THUMB_DIAMETER,
                    );
                    this.apply_brightness(next, true, cx);
                }),
            ),
        );
        let display_card = div()
            .w_full()
            .p(px(card_pad))
            .rounded(px(4.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.track_rect(
                "cc-display-header",
                div()
                    .id("cc-display-header")
                    .cursor_pointer()
                    .rounded(px(3.0))
                    .hover(|s| s.bg(rgb(row_hover)))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_display_pane(cx);
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                img(icon_image(ShellIcon::Sun, icon_sm, panel_text, card_bg))
                                    .w(px(icon_sm as f32))
                                    .h(px(icon_sm as f32)),
                            )
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(panel_text))
                                    .child(SharedString::from(
                                        self.catalog.tr("Display").to_string(),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(muted))
                                    .child(format!("{}%", self.status.brightness_percent())),
                            )
                            .child(
                                div()
                                    .w(px(chevron_btn_sz))
                                    .h(px(chevron_btn_sz))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        img(icon_image(
                                            ShellIcon::ChevronRight,
                                            chevron_sz,
                                            muted,
                                            card_bg,
                                        ))
                                        .w(px(chevron_sz as f32))
                                        .h(px(chevron_sz as f32)),
                                    ),
                            ),
                    ),
            ))
            .child(brightness_slider);

        // Row 3: Sound Volume card
        let audio_subtitle_raw = self.status.audio_subtitle(&self.catalog);
        let audio_subtitle = if audio_subtitle_raw == self.catalog.tr("System Audio") {
            String::new()
        } else {
            audio_subtitle_raw
        };
        let volume_slider = self.track_rect(
            "cc-volume-slider",
            renku_smooth_slider(
                &self.theme,
                &self.volume_slider,
                track_width,
                accent,
                ControlState::NORMAL,
                cx.listener(move |this, ev: &MouseDownEvent, _win, cx| {
                    cx.stop_propagation();
                    let next = this.volume_slider.begin_drag(
                        f32::from(ev.position.x),
                        track_left,
                        track_width,
                        SLIDER_THUMB_DIAMETER,
                    );
                    this.apply_volume(next, true, cx);
                }),
            ),
        );
        let speaker_icon = if self.status.muted {
            ShellIcon::SpeakerMuted
        } else {
            ShellIcon::Speaker
        };
        let sound_card = div()
            .w_full()
            .p(px(card_pad))
            .rounded(px(4.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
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
                    .gap(px(6.0))
                    .child(self.track_rect(
                        "cc-sound-header",
                        div()
                            .id("cc-sound-header")
                            .cursor_pointer()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(rgb(row_hover)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.open_sound_pane(cx);
                                }),
                            )
                            .child(
                                img(icon_image(speaker_icon, icon_sm, panel_text, card_bg))
                                    .w(px(icon_sm as f32))
                                    .h(px(icon_sm as f32)),
                            )
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(panel_text))
                                    .child(SharedString::from(
                                        self.catalog.tr("Sound").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(muted))
                                    .child(audio_subtitle),
                            ),
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(self.track_rect(
                                "cc-mute-toggle",
                                div()
                                    .id("cc-mute-toggle")
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(btn_bg))
                                    .border_1()
                                    .border_color(rgb(card_border))
                                    .text_size(px((m.sub_font - 0.5).max(10.0)))
                                    .text_color(rgb(panel_text))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            this.toggle_mute(cx);
                                        }),
                                    )
                                    .child(format!("{}%", self.status.volume_percent())),
                            ))
                            .child(
                                div()
                                    .id("cc-sound-chevron")
                                    .cursor_pointer()
                                    .w(px(chevron_btn_sz))
                                    .h(px(chevron_btn_sz))
                                    .rounded(px(4.0))
                                    .hover(|s| s.bg(rgb(btn_hover)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _ev, _win, cx| {
                                            cx.stop_propagation();
                                            this.open_sound_pane(cx);
                                        }),
                                    )
                                    .child(
                                        img(icon_image(
                                            ShellIcon::ChevronRight,
                                            chevron_sz,
                                            muted,
                                            card_bg,
                                        ))
                                        .w(px(chevron_sz as f32))
                                        .h(px(chevron_sz as f32)),
                                    ),
                            ),
                    ),
            )
            .child(volume_slider);

        // Row 4: Media Player (Prev, Play/Pause, Next via official MainWin scripting)
        let btn_hover = if is_dark { 0x525252 } else { 0xd8d8d8 };
        let media_btn_w = (30.0 * font_scale).round();
        let media_btn_h = (26.0 * font_scale).round();
        let media_icon_sz = (14.0 * font_scale).round() as u32;
        let play_pause_icon = if self.status.media_playing {
            ShellIcon::Pause
        } else {
            ShellIcon::Play
        };

        let mut media_actions = div().flex().flex_row().items_center().gap(px(6.0)).flex_shrink_0();
        if self.status.media_player_running {
            media_actions = media_actions
                .child(
                    div()
                        .id("cc-media-prev")
                        .cursor_pointer()
                        .w(px(media_btn_w))
                        .h(px(media_btn_h))
                        .rounded(px(3.0))
                        .bg(rgb(btn_bg))
                        .hover(|s| s.bg(rgb(btn_hover)))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _win, cx| {
                                cx.stop_propagation();
                                this.trigger_media(bridge::MediaAction::PrevTrack, cx);
                            }),
                        )
                        .child(
                            img(icon_image(
                                ShellIcon::PrevTrack,
                                media_icon_sz,
                                panel_text,
                                btn_bg,
                            ))
                            .w(px(media_icon_sz as f32))
                            .h(px(media_icon_sz as f32)),
                        ),
                )
                .child(
                    div()
                        .id("cc-media-playpause")
                        .cursor_pointer()
                        .w(px(media_btn_w))
                        .h(px(media_btn_h))
                        .rounded(px(3.0))
                        .bg(rgb(btn_bg))
                        .hover(|s| s.bg(rgb(btn_hover)))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _win, cx| {
                                cx.stop_propagation();
                                this.trigger_media(bridge::MediaAction::TogglePlayPause, cx);
                            }),
                        )
                        .child(
                            img(icon_image(
                                play_pause_icon,
                                media_icon_sz,
                                panel_text,
                                btn_bg,
                            ))
                            .w(px(media_icon_sz as f32))
                            .h(px(media_icon_sz as f32)),
                        ),
                )
                .child(
                    div()
                        .id("cc-media-next")
                        .cursor_pointer()
                        .w(px(media_btn_w))
                        .h(px(media_btn_h))
                        .rounded(px(3.0))
                        .bg(rgb(btn_bg))
                        .hover(|s| s.bg(rgb(btn_hover)))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _win, cx| {
                                cx.stop_propagation();
                                this.trigger_media(bridge::MediaAction::NextTrack, cx);
                            }),
                        )
                        .child(
                            img(icon_image(
                                ShellIcon::NextTrack,
                                media_icon_sz,
                                panel_text,
                                btn_bg,
                            ))
                            .w(px(media_icon_sz as f32))
                            .h(px(media_icon_sz as f32)),
                        ),
                );
        } else {
            media_actions = media_actions.child(
                div()
                    .id("cc-media-open")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(3.0))
                    .bg(rgb(btn_bg))
                    .hover(|s| s.bg(rgb(btn_hover)))
                    .border_1()
                    .border_color(rgb(card_border))
                    .text_size(px(m.sub_font))
                    .text_color(rgb(panel_text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/apps/MediaPlayer", cx);
                        }),
                    )
                    .child(SharedString::from(self.catalog.tr("Open").to_string())),
            );
        }

        let thumb_sz = (40.0 * font_scale).round();
        let thumb_icon_sz = (20.0 * font_scale).round() as u32;
        let is_video = parse_file_uri(&self.status.media_uri)
            .is_some_and(|p| is_video_path(&p));
        let art_bg = if self.status.media_player_running {
            blend_rgb(accent, card_bg, if is_dark { 0.65 } else { 0.82 })
        } else {
            circle_off
        };
        let art_fg = if self.status.media_player_running {
            if is_dark { 0xf2f2f2 } else { accent }
        } else {
            muted
        };
        let media_thumb_el = if let Some(thumb) = self.media_thumb.clone() {
            div()
                .w(px(thumb_sz))
                .h(px(thumb_sz))
                .rounded(px(4.0))
                .overflow_hidden()
                .flex_shrink_0()
                .border_1()
                .border_color(rgb(card_border))
                .child(
                    img(ImageSource::Render(thumb))
                        .w(px(thumb_sz))
                        .h(px(thumb_sz)),
                )
        } else {
            let fallback_icon = if is_video {
                ShellIcon::VideoReel
            } else {
                ShellIcon::MusicNote
            };
            div()
                .w(px(thumb_sz))
                .h(px(thumb_sz))
                .rounded(px(4.0))
                .flex_shrink_0()
                .bg(rgb(art_bg))
                .border_1()
                .border_color(rgb(card_border))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(icon_image(fallback_icon, thumb_icon_sz, art_fg, art_bg))
                        .w(px(thumb_icon_sz as f32))
                        .h(px(thumb_icon_sz as f32)),
                )
        };

        let media_name = self.status.media_display_name(&self.catalog);
        let media_subtitle = self.status.media_subtitle(&self.catalog);
        let mut media_title_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px((6.0 * font_scale).round()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(m.plain_font))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(panel_text))
                    .child(media_name),
            );
        if self.status.media_player_running && self.status.media_playing {
            let eq_bar_w = (2.6 * font_scale).round().max(2.0);
            let eq_gap = (2.0 * font_scale).round().max(2.0);
            let eq_max_h = (15.0 * font_scale).round();
            let eq_col = if is_dark {
                blend_rgb(self.theme.control_highlight, 0xffffff, 0.30)
            } else {
                accent
            };
            let levels = equalizer_bar_levels(self.eq_started_at.elapsed().as_secs_f32(), true);
            let heights = equalizer_bar_pixel_heights(levels, eq_bar_w, eq_max_h);
            let mut eq_bars = div()
                .id("cc-media-equalizer")
                .h(px(eq_max_h))
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(eq_gap));
            for bar_h in heights {
                eq_bars = eq_bars.child(
                    div()
                        .w(px(eq_bar_w))
                        .h(px(bar_h.round()))
                        .rounded(px(eq_bar_w * 0.5))
                        .bg(rgb(eq_col)),
                );
            }
            media_title_row = media_title_row.child(eq_bars);
        }

        let media_top_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(gap_sm))
            .child(
                div()
                    .id("cc-media-raise")
                    .cursor_pointer()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap_sm))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.raise_media_player(cx);
                        }),
                    )
                    .child(media_thumb_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(media_title_row)
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(muted))
                                    .child(media_subtitle),
                            ),
                    ),
            )
            .child(media_actions);

        let mut media_card = div()
            .w_full()
            .p(px(card_pad))
            .rounded(px(4.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(media_top_row);

        let est_pos = self.estimated_media_position_us();
        if self.status.media_player_running
            && let Some(prog) = media_progress_fraction(est_pos, self.status.media_duration_us)
        {
            let seek_track_bg = if is_dark { 0x4a4a4a } else { 0xd4d4d4 };
            let seek_h = (4.0 * font_scale).round().max(4.0);
            let seek_fill_w = (track_width * prog).round().max(if prog > 0.005 { 4.0 } else { 0.0 });
            let pos_str = format_media_time(est_pos);
            let dur_str = format_media_time(self.status.media_duration_us);
            let ts_sz = (m.sub_font - 1.5).max(9.5);
            media_card = media_card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .id("cc-media-seek")
                            .cursor_pointer()
                            .w_full()
                            .py(px(3.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _win, cx| {
                                    cx.stop_propagation();
                                    let x = f32::from(ev.position.x);
                                    let frac = ((x - track_left) / track_width).clamp(0.0, 1.0);
                                    this.seek_media_to(frac, cx);
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(seek_h))
                                    .rounded(px(seek_h * 0.5))
                                    .bg(rgb(seek_track_bg))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(px(seek_fill_w))
                                            .rounded(px(seek_h * 0.5))
                                            .bg(rgb(accent)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(ts_sz))
                                    .text_color(rgb(muted))
                                    .child(SharedString::from(pos_str)),
                            )
                            .child(
                                div()
                                    .text_size(px(ts_sz))
                                    .text_color(rgb(muted))
                                    .child(SharedString::from(dur_str)),
                            ),
                    ),
            );
        }

        // Footer bar: Battery icon + percentage (when present) + Appearance button
        let footer_left: gpui::AnyElement = if self.status.battery_present {
            let pct = self.status.battery_percent.min(100);
            let bat_h = (13.0 * font_scale).round() as u32;
            let (bat_w, bat_h) = battery_icon_dims(bat_h);
            let bat_fill = battery_fill_color(pct, self.status.battery_charging, muted, is_dark);
            let pct_color = if !self.status.battery_charging && pct <= 20 {
                bat_fill
            } else {
                muted
            };
            self.track_rect(
                "cc-battery-status",
                div()
                    .id("cc-battery-status")
                    .cursor_pointer()
                    .px(px(4.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(rgb(row_hover)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px((5.0 * font_scale).round()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_battery_pane(cx);
                        }),
                    )
                    .child(
                        img(battery_icon_image(
                            pct,
                            self.status.battery_charging,
                            bat_h,
                            muted,
                            bat_fill,
                            panel_bg,
                        ))
                        .w(px(bat_w as f32))
                        .h(px(bat_h as f32)),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(pct_color))
                            .child(format!("{pct}%")),
                    )
                    .child(
                        img(icon_image(
                            ShellIcon::ChevronRight,
                            (10.0 * font_scale).round() as u32,
                            muted,
                            panel_bg,
                        ))
                        .w(px((10.0 * font_scale).round()))
                        .h(px((10.0 * font_scale).round())),
                    ),
            )
            .into_any_element()
        } else {
            div()
                .text_size(px(m.sub_font))
                .text_color(rgb(muted))
                .child("RenkuOS")
                .into_any_element()
        };

        let footer = div()
            .w_full()
            .pt(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(footer_left)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.track_rect(
                        "cc-open-customize",
                        div()
                            .id("cc-open-customize")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .bg(rgb(btn_bg))
                            .hover(|s| s.bg(rgb(btn_hover)))
                            .border_1()
                            .border_color(rgb(card_border))
                            .text_size(px(m.sub_font))
                            .text_color(rgb(panel_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.navigate_pane(ActivePane::Customize);
                                    cx.notify();
                                }),
                            )
                            .child(SharedString::from(
                                self.catalog.tr("Customize").to_string(),
                            )),
                    ))
                    .child(
                        div()
                            .id("cc-open-appearance")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .bg(rgb(btn_bg))
                            .hover(|s| s.bg(rgb(btn_hover)))
                            .border_1()
                            .border_color(rgb(card_border))
                            .text_size(px(m.sub_font))
                            .text_color(rgb(panel_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.open_app("/boot/system/preferences/Appearance", cx);
                                }),
                            )
                            .child(SharedString::from(
                                self.catalog.tr("Appearance").to_string(),
                            )),
                    ),
            );

        // Render built-in modules and SDK Custom Widgets together in the user's
        // unified `self.layout.order`, pairing adjacent compact SDK widgets 2-up.
        let mut builtin_slots: HashMap<&'static str, gpui::AnyElement> = HashMap::new();
        builtin_slots.insert("connectivity", top_grid.into_any_element());
        builtin_slots.insert("display", display_card.into_any_element());
        builtin_slots.insert("sound", sound_card.into_any_element());
        builtin_slots.insert("media", media_card.into_any_element());

        let widget_by_id: HashMap<&str, (usize, &ControlWidget)> = self
            .custom_widgets
            .iter()
            .enumerate()
            .map(|(idx, w)| (w.id.as_str(), (idx, w)))
            .collect();

        let mut ordered_rows: Vec<gpui::AnyElement> = Vec::new();
        let mut compact_buf: Vec<(usize, &ControlWidget)> = Vec::new();
        let flush_compact = |buf: &mut Vec<(usize, &ControlWidget)>,
                             rows: &mut Vec<gpui::AnyElement>,
                             cx: &mut Context<Self>| {
            if buf.is_empty() {
                return;
            }
            let mut row = div().w_full().flex().flex_row().gap(px(gap_sm));
            for (w_idx, w) in buf.drain(..) {
                let wid = w.id.clone();
                let action_verb: &'static str = match w.kind {
                    ControlWidgetKind::Toggle => "toggle",
                    _ => "trigger",
                };
                // Harmonize SDK tile accents to RenkuOS's calm steel-blue / forest-green
                // palette and render active tiles on crisp native card surfaces with a
                // colored circular icon badge (matching Wi-Fi) instead of neon blocks.
                let raw_accent = w.accent_rgb.unwrap_or(accent);
                let harmonized_accent = match raw_accent {
                    0x2563eb | 0x2b73e6 | 0x1e6bf1 | 0x3b82f6 => accent,
                    0x22a055 | 0x2ea056 | 0x16a34a | 0x1e8e3e => 0x2d6e42,
                    other => ensure_white_text_accent(other),
                };
                let w_on = w.active;
                let w_bg = card_bg;
                let w_border = if w_on {
                    blend_rgb(harmonized_accent, card_border, 0.55)
                } else {
                    card_border
                };
                let w_title_col = panel_text;
                let w_sub_col = muted;
                let w_circle_bg = if w_on { harmonized_accent } else { circle_off };
                let w_icon_fg = if w_on { 0xffffff } else { panel_text };
                let w_title = renku_shell::plugins::truncate_with_ellipsis(
                    &renku_shell::i18n::localize_sdk_text(&w.title, &self.catalog),
                    24,
                );
                let w_sub = renku_shell::plugins::truncate_with_ellipsis(
                    &renku_shell::i18n::localize_sdk_text(&w.subtitle, &self.catalog),
                    28,
                );

                let mut text_col = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(m.sub_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(w_title_col))
                            .child(SharedString::from(w_title)),
                    );
                if !w_sub.is_empty() {
                    text_col = text_col.child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((m.sub_font - 1.0).max(10.0)))
                            .text_color(rgb(w_sub_col))
                            .child(SharedString::from(w_sub)),
                    );
                }

                row = row.child(self.track_rect_idx(
                    "cc-sdk-tile",
                    w_idx,
                    div()
                        .id(("cc-sdk-tile", w_idx))
                        .cursor_pointer()
                        .flex_1()
                        .min_w(px(0.0))
                        .p(px(gap_sm))
                        .rounded(px(4.0))
                        .bg(rgb(w_bg))
                        .border_1()
                        .border_color(rgb(w_border))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(gap_sm))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _win, cx| {
                                cx.stop_propagation();
                                this.trigger_custom_widget(wid.clone(), action_verb, None, cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(circle_sm))
                                .h(px(circle_sm))
                                .rounded(px(circle_sm * 0.5))
                                .flex_shrink_0()
                                .bg(rgb(w_circle_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(icon_image(w.icon, icon_sm, w_icon_fg, w_circle_bg))
                                        .w(px(icon_sm as f32))
                                        .h(px(icon_sm as f32)),
                                ),
                        )
                        .child(text_col),
                ));
            }
            rows.push(row.into_any_element());
        };

        for mod_id in &self.layout.order {
            if !self.layout.is_visible(mod_id) {
                continue;
            }
            if let Some(el) = builtin_slots.remove(mod_id.as_str()) {
                flush_compact(&mut compact_buf, &mut ordered_rows, cx);
                ordered_rows.push(el);
                continue;
            }
            let Some(&(w_idx, w)) = widget_by_id.get(mod_id.as_str()) else {
                continue;
            };
            if w.kind.is_compact() {
                compact_buf.push((w_idx, w));
                if compact_buf.len() == 2 {
                    flush_compact(&mut compact_buf, &mut ordered_rows, cx);
                }
            } else {
                flush_compact(&mut compact_buf, &mut ordered_rows, cx);
                let w_accent = ensure_white_text_accent(w.accent_rgb.unwrap_or(accent));
                let wid = w.id.clone();

                if w.kind == ControlWidgetKind::Slider {
                    let slider_state = self
                        .widget_sliders
                        .get(&w.id)
                        .cloned()
                        .unwrap_or_else(|| SliderState::new(w.value.unwrap_or(0.5)));
                    let s_val = slider_state.value;
                    let val_txt = w
                        .value_label
                        .clone()
                        .unwrap_or_else(|| format!("{}%", (s_val * 100.0).round() as u8));
                    let wid_down = wid.clone();
                    let slider_el = renku_smooth_slider(
                        &self.theme,
                        &slider_state,
                        track_width,
                        w_accent,
                        ControlState::NORMAL,
                        cx.listener(move |this, ev: &MouseDownEvent, _win, cx| {
                            cx.stop_propagation();
                            let slider = this
                                .widget_sliders
                                .entry(wid_down.clone())
                                .or_insert_with(|| SliderState::new(s_val));
                            let next = slider.begin_drag(
                                f32::from(ev.position.x),
                                track_left,
                                track_width,
                                SLIDER_THUMB_DIAMETER,
                            );
                            if let Some(slot) = this
                                .custom_widgets
                                .iter_mut()
                                .find(|item| item.id == wid_down)
                            {
                                slot.value = Some(next);
                                slot.value_label =
                                    Some(format!("{}%", (next * 100.0).round() as u8));
                            }
                            cx.notify();
                        }),
                    );
                    let card = div()
                        .w_full()
                        .p(px(card_pad))
                        .rounded(px(4.0))
                        .bg(rgb(card_bg))
                        .border_1()
                        .border_color(rgb(card_border))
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
                                            img(icon_image(w.icon, icon_md, panel_text, card_bg))
                                                .w(px(icon_md as f32))
                                                .h(px(icon_md as f32)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(m.sub_font))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(panel_text))
                                                .child(SharedString::from(w.title.clone())),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(m.sub_font))
                                        .text_color(rgb(muted))
                                        .child(SharedString::from(val_txt)),
                                ),
                        )
                        .child(slider_el);
                    ordered_rows.push(card.into_any_element());
                } else {
                    // Full-width live meter / status widget
                    let pct = w.value.unwrap_or(0.0).clamp(0.0, 1.0);
                    let val_txt = w
                        .value_label
                        .as_deref()
                        .map(|s| renku_shell::i18n::localize_sdk_text(s, &self.catalog))
                        .unwrap_or_else(|| format!("{}%", (pct * 100.0).round() as u8));
                    let m_title = renku_shell::plugins::truncate_with_ellipsis(
                        &renku_shell::i18n::localize_sdk_text(&w.title, &self.catalog),
                        28,
                    );
                    let m_sub_raw = renku_shell::i18n::localize_sdk_text(&w.subtitle, &self.catalog);
                    let m_sub = if m_sub_raw.eq_ignore_ascii_case(&val_txt) {
                        String::new()
                    } else {
                        renku_shell::plugins::truncate_with_ellipsis(&m_sub_raw, 40)
                    };
                    let track_bg = if is_dark { 0x484848 } else { 0xd8d8d8 };
                    let fill_w = (track_width * pct)
                        .round()
                        .max(if pct > 0.01 { 4.0 } else { 0.0 });
                    let meter_card_id = SharedString::from(format!("cc-sdk-meter:{}", w.id));
                    let meter_fill_id = SharedString::from(format!("cc-sdk-meter-fill:{}", w.id));
                    let mut left_info = div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            img(icon_image(w.icon, icon_md, w_accent, card_bg))
                                .w(px(icon_md as f32))
                                .h(px(icon_md as f32)),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(m.sub_font))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(panel_text))
                                .child(SharedString::from(m_title)),
                        );
                    if !m_sub.is_empty() {
                        left_info = left_info.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px((m.sub_font - 1.0).max(10.0)))
                                .text_color(rgb(muted))
                                .child(SharedString::from(m_sub)),
                        );
                    }
                    let mut meter_card = div()
                        .id(meter_card_id)
                        .cursor_pointer()
                        .w_full()
                        .p(px(card_pad))
                        .rounded(px(4.0))
                        .bg(rgb(card_bg))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _win, cx| {
                                cx.stop_propagation();
                                this.trigger_custom_widget(wid.clone(), "trigger", None, cx);
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(left_info)
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(m.sub_font))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(w_accent))
                                        .child(SharedString::from(val_txt)),
                                ),
                        );
                    if w.value.is_some() && (w.active || pct > 0.005) {
                        meter_card = meter_card.child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(rgb(track_bg))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .rounded(px(3.0))
                                        .bg(rgb(w_accent))
                                        .animate_width(
                                            meter_fill_id,
                                            fill_w,
                                            meter_fill_motion(),
                                        ),
                                ),
                        );
                    }
                    ordered_rows.push(meter_card.into_any_element());
                }
            }
        }
        flush_compact(&mut compact_buf, &mut ordered_rows, cx);

        let mut body_col = div()
            .id("cc-main-body")
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(gap_md));
        for row_el in ordered_rows {
            body_col = body_col.child(row_el);
        }

        let main_col = div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(gap_md))
            .child(body_col)
            .child(footer)
            .into_any_element();

        self.wrap_popover_pane(
            main_col,
            pane_gen,
            pane_dir,
            panel_bg,
            outer_border,
            inner_bevel,
            outer_pad,
            cx,
        )
    }
}

impl ControlCenterView {
    #[allow(clippy::too_many_arguments)]
    fn wrap_popover_pane(
        &self,
        content: gpui::AnyElement,
        pane_gen: u64,
        pane_dir: renku_shell::shell_anim::PaneNavDirection,
        panel_bg: u32,
        outer_border: u32,
        inner_bevel: u32,
        outer_pad: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id("renku-control-center-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_hidden()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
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
                    .p(px(outer_pad))
                    .child(div().size_full().child(content).with_appear_transition(
                        ("cc-pane-anim", pane_gen),
                        if pane_dir == PaneNavDirection::Initial && self.dismiss_slide.is_some() {
                            window_slide_content_transition()
                        } else {
                            pane_transition(pane_dir)
                        },
                        pane_motion(pane_dir),
                    )),
            )
    }
}
