// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Control Center — borderless floating GPUI popover anchored cleanly
//! 8px from Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, WindowBounds,
    WindowKind, WindowOptions, div, img, point, px, relative, rgb, size,
};
use renku_kit::{B_DARKEN_2_TINT, HaikuTheme, tint_color};
use renku_shell::anchor::{SurfaceRect, compute_popover_rect};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::status::{SystemStatus, blend_rgb, contrast_on, ensure_white_text_accent};
use std::process::Command;
use std::time::{Duration, Instant};

const BASE_POPOVER_WIDTH: f32 = 396.0;
const BASE_POPOVER_HEIGHT: f32 = 432.0;
const SLIDER_STEPS: usize = 20;

fn popover_dimensions(theme: &HaikuTheme) -> (f32, f32, f32) {
    let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
    let w = (BASE_POPOVER_WIDTH * font_scale).round();
    let h = (BASE_POPOVER_HEIGHT * font_scale).round();
    (w, h, font_scale)
}

struct ControlCenterView {
    theme: HaikuTheme,
    catalog: Catalog,
    status: SystemStatus,
    opened_at: Instant,
    dismiss_on_blur: bool,
    popover_width: f32,
}

impl ControlCenterView {
    fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        dismiss_on_blur: bool,
        popover_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut status = bridge::query_status();
        status.dark_mode = theme.is_dark();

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

        Self {
            theme,
            catalog,
            status,
            opened_at: Instant::now(),
            dismiss_on_blur,
            popover_width,
        }
    }

    fn toggle_dark_mode(&mut self, cx: &mut Context<Self>) {
        self.theme = HaikuTheme::toggle_system_light_dark(self.theme.is_dark());
        self.status.dark_mode = self.theme.is_dark();
        cx.notify();
    }

    fn toggle_night_shift(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.night_shift_enabled;
        let kelvin = if self.status.night_shift_kelvin < 2000 {
            3800
        } else {
            self.status.night_shift_kelvin
        };
        let _ = bridge::set_night_shift(next, kelvin);
        self.status.night_shift_enabled = next;
        self.status.night_shift_kelvin = kelvin;
        cx.notify();
    }

    fn toggle_dnd(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.dnd_enabled;
        let _ = bridge::set_dnd(next);
        self.status.dnd_enabled = next;
        cx.notify();
    }

    fn set_brightness_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let clamped = fraction.clamp(0.05, 1.0);
        self.status.brightness = clamped;
        let _ = bridge::set_brightness(clamped);
        cx.notify();
    }

    fn set_volume_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let clamped = fraction.clamp(0.0, 1.0);
        self.status.volume = clamped;
        self.status.muted = clamped <= 0.001;
        let _ = bridge::set_volume(clamped, self.status.muted);
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.status.muted = !self.status.muted;
        let _ = bridge::set_volume(self.status.volume, self.status.muted);
        cx.notify();
    }

    fn open_app(&self, path: &str, cx: &mut Context<Self>) {
        let _ = Command::new("/bin/open").arg(path).spawn();
        cx.quit();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.quit();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_smooth_slider(
        &self,
        id_prefix: &'static str,
        value: f32,
        accent: u32,
        track_bg: u32,
        track_border: u32,
        thumb_bg: u32,
        thumb_border: u32,
        on_select: impl Fn(&mut Self, f32, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let frac = value.clamp(0.0, 1.0);
        let pad = (12.0 * (self.theme.metrics().plain_font / 12.0).clamp(1.0, 2.0)).round();
        let card_pad = (10.0 * (self.theme.metrics().plain_font / 12.0).clamp(1.0, 2.0)).round();
        let track_w = (self.popover_width - pad * 2.0 - card_pad * 2.0 - 4.0).max(120.0);
        let thumb_d = 16.0;
        let thumb_x = ((track_w - thumb_d) * frac).clamp(0.0, track_w - thumb_d);

        let mut hit_row = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_row()
            .items_center();

        for step in 0..=SLIDER_STEPS {
            let step_frac = step as f32 / SLIDER_STEPS as f32;
            let cb = on_select.clone();
            hit_row = hit_row.child(
                div()
                    .id((id_prefix, step))
                    .cursor_pointer()
                    .flex_1()
                    .h_full()
                    .on_click(cx.listener(move |this, _ev, _win, cx| {
                        cb(this, step_frac, cx);
                    })),
            );
        }

        div()
            .relative()
            .w_full()
            .h(px(20.0))
            .flex()
            .items_center()
            // Continuous recessed pill track
            .child(
                div()
                    .w_full()
                    .h(px(8.0))
                    .rounded(px(4.0))
                    .bg(rgb(track_bg))
                    .border_1()
                    .border_color(rgb(track_border))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded(px(3.0))
                            .bg(rgb(accent)),
                    ),
            )
            // Crisp circular thumb
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(thumb_x))
                    .w(px(thumb_d))
                    .h(px(thumb_d))
                    .rounded(px(thumb_d * 0.5))
                    .bg(rgb(thumb_bg))
                    .border_1()
                    .border_color(rgb(thumb_border)),
            )
            // Full-height transparent click hit segments
            .child(hit_row)
    }
}

impl Render for ControlCenterView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let track_bg = if is_dark { 0x222222 } else { 0xd2d2d2 };
        let thumb_bg = if is_dark { 0xdedede } else { 0xffffff };
        let thumb_border = if is_dark { 0x707070 } else { 0x8a8a8a };
        let btn_bg = if is_dark { 0x444444 } else { 0xe6e6e6 };

        // Row 1 Left: Connectivity card (Network + Bluetooth)
        let net_sub = self.status.network_subtitle(&self.catalog);
        let bt_sub = if self.status.bluetooth_running {
            self.catalog.tr("On").to_string()
        } else {
            self.catalog.tr("Off").to_string()
        };

        let wifi_circle_bg = if self.status.wifi_connected {
            accent
        } else {
            circle_off
        };
        let wifi_icon_fg = if self.status.wifi_connected {
            on_accent
        } else {
            panel_text
        };

        let bt_circle_bg = if self.status.bluetooth_running {
            accent
        } else {
            circle_off
        };
        let bt_icon_fg = if self.status.bluetooth_running {
            on_accent
        } else {
            panel_text
        };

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
            .child(
                div()
                    .id("cc-wifi-row")
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap_sm))
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.open_app("/boot/system/preferences/Network", cx);
                    }))
                    .child(
                        div()
                            .w(px(circle_lg))
                            .h(px(circle_lg))
                            .rounded(px(circle_lg * 0.5))
                            .flex_shrink_0()
                            .bg(rgb(wifi_circle_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::Wifi,
                                    icon_lg,
                                    wifi_icon_fg,
                                    wifi_circle_bg,
                                ))
                                .w(px(icon_lg as f32))
                                .h(px(icon_lg as f32)),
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
                                    .text_size(px(m.plain_font))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(panel_text))
                                    .child(SharedString::from(
                                        self.catalog.tr("Network").to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(muted))
                                    .child(net_sub),
                            ),
                    ),
            )
            .child(
                div()
                    .id("cc-bt-row")
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap_sm))
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.open_app("/boot/system/preferences/Bluetooth", cx);
                    }))
                    .child(
                        div()
                            .w(px(circle_lg))
                            .h(px(circle_lg))
                            .rounded(px(circle_lg * 0.5))
                            .flex_shrink_0()
                            .bg(rgb(bt_circle_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(icon_image(
                                    ShellIcon::Bluetooth,
                                    icon_lg,
                                    bt_icon_fg,
                                    bt_circle_bg,
                                ))
                                .w(px(icon_lg as f32))
                                .h(px(icon_lg as f32)),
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
                    ),
            );

        // Row 1 Right: Do Not Disturb + [Dark Mode | Night Shift]
        let dnd_on = self.status.dnd_enabled;
        let dnd_circle_bg = if dnd_on {
            blend_rgb(on_accent, accent, 0.78)
        } else {
            circle_off
        };
        let dnd_icon_fg = if dnd_on { on_accent } else { panel_text };

        let dnd_tile = div()
            .id("cc-dnd-tile")
            .cursor_pointer()
            .w_full()
            .p(px(gap_sm))
            .rounded(px(4.0))
            .bg(rgb(if dnd_on { accent } else { card_bg }))
            .border_1()
            .border_color(rgb(if dnd_on { accent } else { card_border }))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap_sm))
            .on_click(cx.listener(|this, _ev, _win, cx| this.toggle_dnd(cx)))
            .child(
                div()
                    .w(px(circle_sm))
                    .h(px(circle_sm))
                    .rounded(px(circle_sm * 0.5))
                    .bg(rgb(dnd_circle_bg))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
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
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(m.sub_font))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if dnd_on { on_accent } else { panel_text }))
                    .child(SharedString::from(
                        self.catalog.tr("Do Not Disturb").to_string(),
                    )),
            );

        let dark_on = self.status.dark_mode;
        let dark_tile_bg = if dark_on { accent } else { card_bg };
        let dark_fg = if dark_on { on_accent } else { panel_text };

        let ns_on = self.status.night_shift_enabled;
        let ns_tile_bg = if ns_on { night_amber } else { card_bg };
        let ns_fg = if ns_on { 0xffffff } else { panel_text };

        let tile_label_sz = (m.sub_font - 1.5).max(10.0);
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
                    .px(px(4.0))
                    .py(px(7.0))
                    .rounded(px(4.0))
                    .bg(rgb(dark_tile_bg))
                    .border_1()
                    .border_color(rgb(if dark_on { accent } else { card_border }))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(4.0))
                    .on_click(cx.listener(|this, _ev, _win, cx| this.toggle_dark_mode(cx)))
                    .child(
                        img(icon_image(ShellIcon::DarkMode, icon_md, dark_fg, dark_tile_bg))
                            .w(px(icon_md as f32))
                            .h(px(icon_md as f32)),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(tile_label_sz))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(dark_fg))
                            .child(SharedString::from(
                                self.catalog.tr("Dark Mode").to_string(),
                            )),
                    ),
            )
            .child(
                div()
                    .id("cc-night-tile")
                    .cursor_pointer()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(px(4.0))
                    .py(px(7.0))
                    .rounded(px(4.0))
                    .bg(rgb(ns_tile_bg))
                    .border_1()
                    .border_color(rgb(if ns_on { night_amber } else { card_border }))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(4.0))
                    .on_click(cx.listener(|this, _ev, _win, cx| this.toggle_night_shift(cx)))
                    .child(
                        img(icon_image(ShellIcon::Sun, icon_md, ns_fg, ns_tile_bg))
                            .w(px(icon_md as f32))
                            .h(px(icon_md as f32)),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(tile_label_sz))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ns_fg))
                            .child(SharedString::from(
                                self.catalog.tr("Night Shift").to_string(),
                            )),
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
        let brightness_slider = self.render_smooth_slider(
            "cc-bright",
            self.status.brightness,
            accent,
            track_bg,
            card_border,
            thumb_bg,
            thumb_border,
            |this, f, cx| this.set_brightness_fraction(f, cx),
            cx,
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
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted))
                            .child(format!("{}%", self.status.brightness_percent())),
                    ),
            )
            .child(brightness_slider);

        // Row 3: Sound Volume card
        let audio_subtitle = self.status.audio_subtitle(&self.catalog);
        let volume_slider = self.render_smooth_slider(
            "cc-vol",
            if self.status.muted {
                0.0
            } else {
                self.status.volume
            },
            accent,
            track_bg,
            card_border,
            thumb_bg,
            thumb_border,
            |this, f, cx| this.set_volume_fraction(f, cx),
            cx,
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
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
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
                    )
                    .child(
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
                            .on_click(cx.listener(|this, _ev, _win, cx| this.toggle_mute(cx)))
                            .child(format!("{}%", self.status.volume_percent())),
                    ),
            )
            .child(volume_slider);

        // Row 4: Media Player
        let mut media_actions = div().flex().flex_row().items_center().gap(px(6.0));
        if self.status.media_player_running {
            media_actions = media_actions
                .child(
                    div()
                        .id("cc-media-playpause")
                        .cursor_pointer()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(3.0))
                        .bg(rgb(btn_bg))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|_this, _ev, _win, _cx| {
                            let _ = bridge::media_control(false);
                        }))
                        .child(
                            img(icon_image(ShellIcon::PlayPause, 14, panel_text, btn_bg))
                                .w(px(14.0))
                                .h(px(14.0)),
                        ),
                )
                .child(
                    div()
                        .id("cc-media-next")
                        .cursor_pointer()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(3.0))
                        .bg(rgb(btn_bg))
                        .border_1()
                        .border_color(rgb(card_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|_this, _ev, _win, _cx| {
                            let _ = bridge::media_control(true);
                        }))
                        .child(
                            img(icon_image(ShellIcon::NextTrack, 14, panel_text, btn_bg))
                                .w(px(14.0))
                                .h(px(14.0)),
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
                    .border_1()
                    .border_color(rgb(card_border))
                    .text_size(px(m.sub_font))
                    .text_color(rgb(panel_text))
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.open_app("/boot/system/apps/MediaPlayer", cx);
                    }))
                    .child(SharedString::from(self.catalog.tr("Open").to_string())),
            );
        }

        let media_card = div()
            .w_full()
            .p(px(card_pad))
            .rounded(px(4.0))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(card_border))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(gap_sm))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(m.plain_font))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Now Playing").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted))
                            .child(SharedString::from(
                                self.catalog.tr("Media Player").to_string(),
                            )),
                    ),
            )
            .child(media_actions);

        // Footer bar: Battery + Appearance button
        let battery_label = if self.status.battery_present {
            format!(
                "{} {}%{}",
                self.catalog.tr("Battery"),
                self.status.battery_percent,
                if self.status.battery_charging {
                    format!(" · {}", self.catalog.tr("Charging"))
                } else {
                    String::new()
                }
            )
        } else {
            "RenkuOS".to_string()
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
                    .text_size(px(m.sub_font))
                    .text_color(rgb(muted))
                    .child(battery_label),
            )
            .child(
                div()
                    .id("cc-open-appearance")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(rgb(btn_bg))
                    .border_1()
                    .border_color(rgb(card_border))
                    .text_size(px(m.sub_font))
                    .text_color(rgb(panel_text))
                    .on_click(cx.listener(|this, _ev, _win, cx| {
                        this.open_app("/boot/system/preferences/Appearance", cx);
                    }))
                    .child(SharedString::from(
                        self.catalog.tr("Appearance").to_string(),
                    )),
            );

        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        div()
            .id("renku-control-center-root")
            .size_full()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .size_full()
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(inner_bevel))
                    .p(px(outer_pad))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(gap_md))
                    .child(top_grid)
                    .child(display_card)
                    .child(sound_card)
                    .child(media_card)
                    .child(footer),
            )
    }
}

fn main() {
    let keep_open = std::env::args().any(|a| a == "--keep-open");
    let pid_path = pid_file_for("control-center");
    let (action, _guard) = toggle_acquire(pid_path);
    if action == ToggleAction::ClosedExisting {
        return;
    }
    // Close Notification Center if open so shell popovers never overlap.
    dismiss_if_running(&pid_file_for("notification-center"));

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let platform = gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-ControlCenter")
        .expect("failed to initialize RenkuPlatform");
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        let theme = HaikuTheme::from_system();
        let catalog = Catalog::from_system_locale();
        let layout = bridge::query_desktop_layout(scale_factor);
        let (pop_w, pop_h, _) = popover_dimensions(&theme);
        let SurfaceRect {
            x,
            y,
            width,
            height,
        } = compute_popover_rect(layout, pop_w, pop_h);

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
            cx.new(|cx| ControlCenterView::new(theme, catalog, !keep_open, width, window, cx))
        })
        .detach();
    });
}
