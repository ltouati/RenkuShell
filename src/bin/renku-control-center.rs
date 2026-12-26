// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Control Center — borderless floating GPUI popover anchored cleanly
//! 8px from Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, ImageSource, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    RenderImage, SharedString, Styled, Window, WindowBounds, WindowKind, WindowOptions, div, img,
    point, px, rgb, size,
};
use renku_kit::{
    B_DARKEN_2_TINT, ControlState, HaikuTheme, SliderState, renku_smooth_slider, tint_color,
};
use renku_shell::anchor::{SurfaceRect, compute_popover_rect};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::media_thumb::{is_video_path, load_media_preview, parse_file_uri};
use renku_shell::status::{
    NetworkKind, SystemStatus, blend_rgb, contrast_on, ensure_white_text_accent,
};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BASE_POPOVER_WIDTH: f32 = 396.0;
const BASE_POPOVER_HEIGHT: f32 = 432.0;
const SLIDER_THUMB_DIAMETER: f32 = 18.0;

fn popover_dimensions(theme: &HaikuTheme) -> (f32, f32, f32) {
    let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
    let w = (BASE_POPOVER_WIDTH * font_scale).round();
    let h = (BASE_POPOVER_HEIGHT * font_scale).round();
    (w, h, font_scale)
}

fn slider_track_metrics(popover_width: f32, font_scale: f32) -> (f32, f32) {
    let outer_pad = (12.0 * font_scale).round();
    let card_pad = (10.0 * font_scale).round();
    // Root border (1) + inner left bevel (1) + outer_pad + card border (1) + card_pad
    let track_left = 3.0 + outer_pad + card_pad;
    let right_inset = 2.0 + outer_pad + card_pad;
    let track_width = (popover_width - track_left - right_inset).max(120.0);
    (track_left, track_width)
}

struct ControlCenterView {
    theme: HaikuTheme,
    catalog: Catalog,
    status: SystemStatus,
    brightness_slider: SliderState,
    volume_slider: SliderState,
    last_sent_brightness: f32,
    last_sent_volume: f32,
    media_thumb: Option<Arc<RenderImage>>,
    media_thumb_uri: String,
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
        let initial_brightness = status.brightness.clamp(0.05, 1.0);
        let initial_volume = if status.muted {
            0.0
        } else {
            status.volume.clamp(0.0, 1.0)
        };

        cx.observe_window_appearance(window, |this, _win, cx| {
            this.theme = HaikuTheme::from_system();
            this.status.dark_mode = this.theme.is_dark();
            cx.notify();
        })
        .detach();

        cx.observe_window_activation(window, |this, win, cx| {
            if this.dismiss_on_blur
                && !win.is_window_active()
                && !this.brightness_slider.is_dragging()
                && !this.volume_slider.is_dragging()
                && this.opened_at.elapsed() > Duration::from_millis(350)
            {
                cx.quit();
            }
        })
        .detach();

        let mut view = Self {
            theme,
            catalog,
            status,
            brightness_slider: SliderState::with_limits(initial_brightness, 0.05, 1.0),
            volume_slider: SliderState::new(initial_volume),
            last_sent_brightness: initial_brightness,
            last_sent_volume: initial_volume,
            media_thumb: None,
            media_thumb_uri: String::new(),
            opened_at: Instant::now(),
            dismiss_on_blur,
            popover_width,
        };
        view.refresh_media_thumbnail(cx);
        view
    }

    fn refresh_media_thumbnail(&mut self, cx: &mut Context<Self>) {
        if !self.status.media_player_running || self.status.media_uri.trim().is_empty() {
            self.media_thumb = None;
            self.media_thumb_uri.clear();
            return;
        }
        let uri = self.status.media_uri.clone();
        if uri == self.media_thumb_uri && self.media_thumb.is_some() {
            return;
        }
        self.media_thumb = None;
        self.media_thumb_uri = uri.clone();
        let pos_us = self.status.media_position_us;

        let bg_task = cx
            .background_executor()
            .spawn(async move { load_media_preview(&uri, pos_us, 80) });
        let expected_uri = self.media_thumb_uri.clone();
        cx.spawn(async move |weak, cx| {
            let preview = bg_task.await;
            let _ = weak.update(cx, |this, cx| {
                if this.media_thumb_uri == expected_uri {
                    this.media_thumb = preview.thumbnail;
                    if let Some(tag_title) = preview.title {
                        let leaf = parse_file_uri(&expected_uri)
                            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
                        if this.status.media_title.trim().is_empty()
                            || leaf.as_deref() == Some(this.status.media_title.trim())
                        {
                            this.status.media_title = tag_title;
                        }
                    }
                    if this.status.media_author.trim().is_empty()
                        && let Some(author) = preview.author
                    {
                        this.status.media_author = author;
                    }
                    if this.status.media_album.trim().is_empty()
                        && let Some(album) = preview.album
                    {
                        this.status.media_album = album;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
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

    fn apply_brightness(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.05, 1.0);
        self.status.brightness = clamped;
        self.brightness_slider.set_value(clamped);
        if force_ipc || (clamped - self.last_sent_brightness).abs() >= 0.01 {
            self.last_sent_brightness = clamped;
            let _ = bridge::set_brightness(clamped);
        }
        cx.notify();
    }

    fn apply_volume(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.0, 1.0);
        self.status.volume = clamped;
        self.status.muted = clamped <= 0.005;
        self.volume_slider.set_value(clamped);
        if force_ipc || (clamped - self.last_sent_volume).abs() >= 0.01 {
            self.last_sent_volume = clamped;
            let _ = bridge::set_volume(clamped, self.status.muted);
        }
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.status.muted = !self.status.muted;
        let shown = if self.status.muted {
            0.0
        } else {
            self.status.volume.max(0.05)
        };
        if !self.status.muted && self.status.volume <= 0.005 {
            self.status.volume = shown;
        }
        self.volume_slider.set_value(shown);
        self.last_sent_volume = self.status.volume;
        let _ = bridge::set_volume(self.status.volume, self.status.muted);
        cx.notify();
    }

    fn open_app(&self, path: &str, cx: &mut Context<Self>) {
        let _ = Command::new("/bin/open").arg(path).spawn();
        cx.quit();
    }

    fn sync_media_fields(&mut self, refreshed: &SystemStatus) {
        self.status.media_player_running = refreshed.media_player_running;
        self.status.media_playing = refreshed.media_playing;
        self.status.media_title = refreshed.media_title.clone();
        self.status.media_author = refreshed.media_author.clone();
        self.status.media_album = refreshed.media_album.clone();
        self.status.media_uri = refreshed.media_uri.clone();
        self.status.media_position_us = refreshed.media_position_us;
    }

    fn trigger_media(&mut self, action: bridge::MediaAction, cx: &mut Context<Self>) {
        let ok = bridge::media_control(action);
        if ok {
            let refreshed = bridge::query_status();
            self.sync_media_fields(&refreshed);
            if action != bridge::MediaAction::TogglePlayPause {
                self.media_thumb_uri.clear();
            }
            self.refresh_media_thumbnail(cx);

            if action != bridge::MediaAction::TogglePlayPause {
                // MediaPlayer switches tracks asynchronously on its playback
                // thread; follow up once so title & artwork reflect the new track.
                cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(140))
                        .await;
                    let later = bridge::query_status();
                    let _ = weak.update(cx, |this, cx| {
                        this.sync_media_fields(&later);
                        this.refresh_media_thumbnail(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.quit();
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let x = f32::from(event.position.x);
        if let Some(next) = self.brightness_slider.drag_to(x) {
            self.apply_brightness(next, false, cx);
            return;
        }
        if let Some(next) = self.volume_slider.drag_to(x) {
            self.apply_volume(next, false, cx);
        }
    }

    fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.brightness_slider.is_dragging() {
            self.brightness_slider.end_drag();
            let v = self.brightness_slider.value;
            self.apply_brightness(v, true, cx);
        }
        if self.volume_slider.is_dragging() {
            self.volume_slider.end_drag();
            let v = self.volume_slider.value;
            self.apply_volume(v, true, cx);
        }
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
        let btn_bg = if is_dark { 0x444444 } else { 0xe6e6e6 };
        let (track_left, track_width) = slider_track_metrics(self.popover_width, font_scale);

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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/Network", cx);
                        }),
                    )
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
                                    net_icon,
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
                            .child(net_title_row)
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.open_app("/boot/system/preferences/Bluetooth", cx);
                        }),
                    )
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, _win, cx| {
                    cx.stop_propagation();
                    this.toggle_dnd(cx);
                }),
            )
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_dark_mode(cx);
                        }),
                    )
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _win, cx| {
                            cx.stop_propagation();
                            this.toggle_night_shift(cx);
                        }),
                    )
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
        let brightness_slider = renku_smooth_slider(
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
        let volume_slider = renku_smooth_slider(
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
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _win, cx| {
                                    cx.stop_propagation();
                                    this.toggle_mute(cx);
                                }),
                            )
                            .child(format!("{}%", self.status.volume_percent())),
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
            .child(media_thumb_el)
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
                            .child(media_name),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted))
                            .child(media_subtitle),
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
            );

        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        div()
            .id("renku-control-center-root")
            .size_full()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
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
