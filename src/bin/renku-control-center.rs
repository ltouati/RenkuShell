// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Control Center — borderless floating GPUI popover anchored cleanly
//! 8px from Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

use gpui::{
    App, AppContext, Application, Bounds, Context, FocusHandle, ImageSource, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Render, RenderImage, SharedString, StatefulInteractiveElement, Styled, Window,
    WindowBounds, WindowKind, WindowOptions, div, img, point, px, rgb, size,
};
use renku_kit::{
    B_DARKEN_2_TINT, ControlState, HaikuTheme, SliderState, TextInputState, renku_smooth_slider,
    tint_color,
};
use renku_shell::anchor::{
    SurfaceRect, compute_popover_rect, popover_max_height, shell_popover_window_flags,
};
use renku_shell::bridge;
use renku_shell::devices::{
    AudioOutputDevice, BluetoothDeviceInfo, BtConnState, WifiNetwork, bt_device_class_label,
    scan_progress_fraction, wifi_signal_bars_for,
};
use renku_shell::equalizer::{equalizer_bar_levels, equalizer_bar_pixel_heights};
use renku_shell::i18n::Catalog;
use renku_shell::icons::{
    ShellIcon, battery_fill_color, battery_icon_dims, battery_icon_image, icon_image,
};
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::layout::{
    ControlCenterLayout, DndPreset, compute_dnd_until, format_dnd_remaining,
};
use renku_shell::live_sync::{self, DragGuards, SystemEvents};
use renku_shell::media_thumb::{is_video_path, load_media_preview, parse_file_uri};
use renku_shell::plugins::{self, ControlWidget, ControlWidgetKind};
use renku_shell::status::{
    NetworkKind, RENKU_ACCENT_PRESETS, SystemStatus, battery_health_percent, battery_power_watts,
    battery_time_remaining_mins, blend_rgb, contrast_on, current_unix_secs,
    ensure_white_text_accent, format_duration_hm, format_media_time, kelvin_to_slider,
    media_progress_fraction, slider_to_kelvin,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BASE_POPOVER_WIDTH: f32 = 396.0;
const BASE_POPOVER_HEIGHT: f32 = 446.0;
const SLIDER_THUMB_DIAMETER: f32 = 18.0;

fn extra_widgets_height(widgets: &[ControlWidget], font_scale: f32) -> f32 {
    if widgets.is_empty() {
        return 0.0;
    }
    let gap = (10.0 * font_scale).round();
    let compact_row_h = (56.0 * font_scale).round();
    let full_row_h = (64.0 * font_scale).round();
    let mut extra = 0.0;
    let mut compact_pending = 0usize;
    for w in widgets {
        if w.kind.is_compact() {
            compact_pending += 1;
            if compact_pending == 2 {
                extra += compact_row_h + gap;
                compact_pending = 0;
            }
        } else {
            if compact_pending > 0 {
                extra += compact_row_h + gap;
                compact_pending = 0;
            }
            extra += full_row_h + gap;
        }
    }
    if compact_pending > 0 {
        extra += compact_row_h + gap;
    }
    extra
}

fn popover_dimensions(theme: &HaikuTheme, widgets: &[ControlWidget], max_h: f32) -> (f32, f32, f32) {
    let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
    let w = (BASE_POPOVER_WIDTH * font_scale).round();
    let base_h = (BASE_POPOVER_HEIGHT * font_scale).round();
    let desired_h = base_h + extra_widgets_height(widgets, font_scale);
    let h = desired_h.min(max_h.max(base_h));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePane {
    Main,
    Wifi,
    Bluetooth,
    Sound,
    Display,
    Battery,
    Dnd,
    Customize,
}

#[derive(Clone, Copy)]
struct PaneStyle {
    font_scale: f32,
    plain_font: f32,
    sub_font: f32,
    card_pad: f32,
    gap_sm: f32,
    gap_md: f32,
    circle_sm: f32,
    icon_sm: u32,
    panel_text: u32,
    muted: u32,
    card_bg: u32,
    card_border: u32,
    circle_off: u32,
    accent: u32,
    on_accent: u32,
    btn_bg: u32,
    btn_hover: u32,
    row_hover: u32,
}

struct ControlCenterView {
    theme: HaikuTheme,
    catalog: Catalog,
    status: SystemStatus,
    active_pane: ActivePane,
    wifi_networks: Vec<WifiNetwork>,
    wifi_scanning: bool,
    wifi_scan_started: Option<Instant>,
    wifi_connecting_ssid: Option<String>,
    wifi_password_ssid: Option<String>,
    wifi_password_input: TextInputState,
    wifi_password_reveal: bool,
    wifi_auth_error: Option<String>,
    bt_devices: Vec<BluetoothDeviceInfo>,
    bt_scanning: bool,
    bt_scan_started: Option<Instant>,
    bt_connecting_addr: Option<String>,
    audio_outputs: Vec<AudioOutputDevice>,
    scan_animating: bool,
    layout: ControlCenterLayout,
    custom_widgets: Vec<ControlWidget>,
    widget_sliders: HashMap<String, SliderState>,
    brightness_slider: SliderState,
    kelvin_slider: SliderState,
    volume_slider: SliderState,
    last_sent_brightness: f32,
    last_sent_kelvin: u32,
    last_sent_volume: f32,
    media_thumb: Option<Arc<RenderImage>>,
    media_thumb_uri: String,
    media_synced_at: Instant,
    eq_animating: bool,
    eq_started_at: Instant,
    pane_sync_gen: u64,
    focus_handle: FocusHandle,
    opened_at: Instant,
    dismiss_on_blur: bool,
    popover_width: f32,
}

impl Drop for ControlCenterView {
    fn drop(&mut self) {
        bridge::system_watcher_stop();
    }
}

struct ControlCenterConfig {
    dismiss_on_blur: bool,
    popover_width: f32,
    initial_pane: ActivePane,
    initial_widgets: Vec<ControlWidget>,
}

impl ControlCenterView {
    fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        cfg: ControlCenterConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ControlCenterConfig {
            dismiss_on_blur,
            popover_width,
            initial_pane,
            initial_widgets,
        } = cfg;
        let mut status = bridge::query_status();
        status.dark_mode = theme.is_dark();
        let initial_brightness = status.brightness.clamp(0.05, 1.0);
        let initial_kelvin = status.night_shift_kelvin.clamp(2000, 6500);
        let initial_volume = if status.muted {
            0.0
        } else {
            status.volume.clamp(0.0, 1.0)
        };

        cx.observe_window_appearance(window, |this, _win, cx| {
            this.theme = HaikuTheme::from_system();
            this.status.dark_mode = this.theme.is_dark();
            let refreshed = bridge::query_status();
            this.status.appearance_mode = refreshed.appearance_mode;
            this.status.night_shift_enabled = refreshed.night_shift_enabled;
            this.status.night_shift_kelvin = refreshed.night_shift_kelvin.clamp(2000, 6500);
            if !this.kelvin_slider.is_dragging() {
                this.kelvin_slider
                    .set_value(kelvin_to_slider(this.status.night_shift_kelvin));
                this.last_sent_kelvin = this.status.night_shift_kelvin;
            }
            cx.notify();
        })
        .detach();

        cx.observe_window_activation(window, |this, win, cx| {
            let any_widget_drag = this.widget_sliders.values().any(SliderState::is_dragging);
            if this.dismiss_on_blur
                && !win.is_window_active()
                && !this.brightness_slider.is_dragging()
                && !this.kelvin_slider.is_dragging()
                && !this.volume_slider.is_dragging()
                && !any_widget_drag
                && this.opened_at.elapsed() > Duration::from_millis(350)
            {
                cx.quit();
            }
        })
        .detach();

        let mut widget_sliders = HashMap::new();
        for w in &initial_widgets {
            if w.kind == ControlWidgetKind::Slider {
                widget_sliders.insert(w.id.clone(), SliderState::new(w.value.unwrap_or(0.5)));
            }
        }

        let widget_ids: Vec<String> = initial_widgets.iter().map(|w| w.id.clone()).collect();
        let layout = ControlCenterLayout::load_from(&ControlCenterLayout::default_path(), &widget_ids);

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let mut view = Self {
            theme,
            catalog,
            status,
            active_pane: initial_pane,
            wifi_networks: Vec::new(),
            wifi_scanning: false,
            wifi_scan_started: None,
            wifi_connecting_ssid: None,
            wifi_password_ssid: None,
            wifi_password_input: TextInputState::default(),
            wifi_password_reveal: false,
            wifi_auth_error: None,
            bt_devices: Vec::new(),
            bt_scanning: false,
            bt_scan_started: None,
            bt_connecting_addr: None,
            audio_outputs: Vec::new(),
            scan_animating: false,
            layout,
            custom_widgets: initial_widgets,
            widget_sliders,
            brightness_slider: SliderState::with_limits(initial_brightness, 0.05, 1.0),
            kelvin_slider: SliderState::new(kelvin_to_slider(initial_kelvin)),
            volume_slider: SliderState::new(initial_volume),
            last_sent_brightness: initial_brightness,
            last_sent_kelvin: initial_kelvin,
            last_sent_volume: initial_volume,
            media_thumb: None,
            media_thumb_uri: String::new(),
            media_synced_at: Instant::now(),
            eq_animating: false,
            eq_started_at: Instant::now(),
            pane_sync_gen: 0,
            focus_handle,
            opened_at: Instant::now(),
            dismiss_on_blur,
            popover_width,
        };
        view.refresh_media_thumbnail(cx);
        view.ensure_equalizer_animation(cx);
        view.start_live_system_sync(cx);
        match initial_pane {
            ActivePane::Wifi => view.load_wifi_networks(false, cx),
            ActivePane::Bluetooth => {
                if view.status.bluetooth_running {
                    view.load_bluetooth_devices(false, cx);
                }
            }
            ActivePane::Sound => view.load_audio_outputs(cx),
            ActivePane::Display | ActivePane::Battery | ActivePane::Dnd | ActivePane::Customize => {}
            ActivePane::Main => {
                if view.status.bluetooth_running {
                    view.load_bluetooth_devices(false, cx);
                }
            }
        }
        view
    }

    /// Subscribes to native RenkuOS hardware/server push notifications
    /// (ACPI AC adapter plug/unplug, network/WLAN, audio mixer/outputs,
    /// notification/DND, app lifecycle, filesystem/widget changes) plus a
    /// gentle active-open reconciliation tick so every tile, slider, sub-pane,
    /// and SDK widget stays live automatically while the popover is visible.
    fn start_live_system_sync(&mut self, cx: &mut Context<Self>) {
        bridge::system_watcher_start();
        cx.spawn(async move |weak, cx| {
            let mut last_status_sync = Instant::now();
            let mut last_widget_sync = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if weak.upgrade().is_none() {
                    break;
                }

                let mut events = bridge::system_watcher_take_events();
                if last_status_sync.elapsed() >= Duration::from_millis(1500) {
                    events.0 |= SystemEvents::PERIODIC.0;
                }
                if events.is_empty() {
                    continue;
                }

                let refresh_widgets =
                    live_sync::should_refresh_widgets(events, last_widget_sync.elapsed());
                last_status_sync = Instant::now();
                if refresh_widgets {
                    last_widget_sync = Instant::now();
                }

                let bg = cx.background_executor().spawn(async move {
                    let status = bridge::query_status();
                    let widgets = if refresh_widgets {
                        Some(plugins::load_control_center_widgets())
                    } else {
                        None
                    };
                    (status, widgets)
                });
                let (mut incoming, incoming_widgets) = bg.await;

                let alive = weak
                    .update(cx, |this, cx| {
                        let dragging_widget_ids: HashSet<String> = this
                            .widget_sliders
                            .iter()
                            .filter(|(_, sl)| sl.is_dragging())
                            .map(|(id, _)| id.clone())
                            .collect();
                        let guards = DragGuards {
                            brightness: this.brightness_slider.is_dragging(),
                            kelvin: this.kelvin_slider.is_dragging(),
                            volume: this.volume_slider.is_dragging(),
                            widget_ids: dragging_widget_ids,
                        };
                        incoming.dark_mode = this.theme.is_dark();

                        let diff = live_sync::reconcile_status(&mut this.status, incoming, &guards);
                        if let Some(b) = diff.sync_brightness_slider {
                            this.brightness_slider.set_value(b);
                            this.last_sent_brightness = b;
                        }
                        if let Some(k) = diff.sync_kelvin_slider {
                            this.kelvin_slider.set_value(k);
                            this.last_sent_kelvin = this.status.night_shift_kelvin;
                        }
                        if let Some(v) = diff.sync_volume_slider {
                            this.volume_slider.set_value(v);
                            this.last_sent_volume = v;
                        }
                        if diff.media_uri_changed {
                            this.refresh_media_thumbnail(cx);
                        }
                        if diff.media_playing_changed {
                            this.media_synced_at = Instant::now();
                            this.ensure_equalizer_animation(cx);
                        }

                        if events.intersects(SystemEvents::AUDIO)
                            && this.active_pane == ActivePane::Sound
                        {
                            this.load_audio_outputs(cx);
                        }
                        if events.intersects(SystemEvents::NETWORK)
                            && this.active_pane == ActivePane::Wifi
                            && !this.wifi_scanning
                            && this.wifi_password_ssid.is_none()
                        {
                            this.load_wifi_networks(false, cx);
                        }
                        if events.intersects(SystemEvents::APPS)
                            && this.active_pane == ActivePane::Bluetooth
                            && !this.bt_scanning
                        {
                            if this.status.bluetooth_running {
                                this.load_bluetooth_devices(false, cx);
                            } else {
                                this.bt_devices.clear();
                            }
                        }

                        let mut widgets_changed = false;
                        if let Some(next_widgets) = incoming_widgets {
                            widgets_changed = live_sync::reconcile_widgets(
                                &mut this.custom_widgets,
                                next_widgets,
                                &guards.widget_ids,
                            );
                            if widgets_changed {
                                let live_ids: HashSet<String> = this
                                    .custom_widgets
                                    .iter()
                                    .map(|w| w.id.clone())
                                    .collect();
                                this.widget_sliders
                                    .retain(|id, _| live_ids.contains(id));
                                for w in &this.custom_widgets {
                                    if w.kind == ControlWidgetKind::Slider {
                                        let entry = this
                                            .widget_sliders
                                            .entry(w.id.clone())
                                            .or_insert_with(|| {
                                                SliderState::new(w.value.unwrap_or(0.5))
                                            });
                                        if !entry.is_dragging()
                                            && let Some(val) = w.value
                                        {
                                            entry.set_value(val);
                                        }
                                    }
                                }
                                let ids_vec: Vec<String> =
                                    this.custom_widgets.iter().map(|w| w.id.clone()).collect();
                                this.layout.reconcile_with(&ids_vec);
                            }
                        }

                        if diff.changed || widgets_changed {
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

    fn ensure_scan_animation(&mut self, cx: &mut Context<Self>) {
        if !(self.wifi_scanning || self.bt_scanning) || self.scan_animating {
            return;
        }
        self.scan_animating = true;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(65))
                    .await;
                let keep_going = weak
                    .update(cx, |this, cx| {
                        let active = this.wifi_scanning || this.bt_scanning;
                        if !active {
                            this.scan_animating = false;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn open_wifi_pane(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Wifi;
        self.wifi_password_ssid = None;
        self.wifi_auth_error = None;
        self.load_wifi_networks(false, cx);
        cx.notify();
    }

    fn open_bluetooth_pane(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Bluetooth;
        if self.status.bluetooth_running {
            self.load_bluetooth_devices(false, cx);
        } else {
            self.bt_devices.clear();
        }
        cx.notify();
    }

    fn open_sound_pane(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Sound;
        self.load_audio_outputs(cx);
        cx.notify();
    }

    fn open_display_pane(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Display;
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx.background_executor().spawn(async move { bridge::query_status() });
        cx.spawn(async move |weak, cx| {
            let refreshed = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.pane_sync_gen != gen_token {
                    return;
                }
                this.status.night_shift_enabled = refreshed.night_shift_enabled;
                this.status.night_shift_kelvin = refreshed.night_shift_kelvin.clamp(2000, 6500);
                this.status.appearance_mode = refreshed.appearance_mode;
                this.status.display_width = refreshed.display_width;
                this.status.display_height = refreshed.display_height;
                this.status.display_refresh_hz = refreshed.display_refresh_hz;
                if !this.kelvin_slider.is_dragging() {
                    this.kelvin_slider
                        .set_value(kelvin_to_slider(this.status.night_shift_kelvin));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_battery_pane(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Battery;
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx.background_executor().spawn(async move { bridge::query_status() });
        cx.spawn(async move |weak, cx| {
            let refreshed = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.pane_sync_gen != gen_token {
                    return;
                }
                this.status.battery_present = refreshed.battery_present;
                this.status.battery_percent = refreshed.battery_percent;
                this.status.battery_charging = refreshed.battery_charging;
                this.status.battery_capacity = refreshed.battery_capacity;
                this.status.battery_full_charge = refreshed.battery_full_charge;
                this.status.battery_design_capacity = refreshed.battery_design_capacity;
                this.status.battery_rate = refreshed.battery_rate;
                this.status.battery_voltage_mv = refreshed.battery_voltage_mv;
                this.status.battery_power_unit = refreshed.battery_power_unit;
                this.status.keep_awake = refreshed.keep_awake;
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_appearance_mode(&mut self, mode: u8, cx: &mut Context<Self>) {
        let _ = bridge::set_appearance_mode(mode);
        self.status.appearance_mode = mode;
        self.theme = HaikuTheme::from_system();
        self.status.dark_mode = self.theme.is_dark();
        cx.notify();
    }

    fn apply_accent_color(&mut self, rgb_val: u32, cx: &mut Context<Self>) {
        let _ = bridge::set_accent_color(rgb_val);
        self.theme = HaikuTheme::from_system();
        cx.notify();
    }

    fn apply_kelvin_slider(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.0, 1.0);
        let kelvin = slider_to_kelvin(clamped);
        self.kelvin_slider.set_value(clamped);
        self.status.night_shift_kelvin = kelvin;
        self.status.night_shift_enabled = true;
        if force_ipc || kelvin != self.last_sent_kelvin {
            self.last_sent_kelvin = kelvin;
            let _ = bridge::set_night_shift(true, kelvin);
        }
        cx.notify();
    }

    fn toggle_keep_awake(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.keep_awake;
        if bridge::set_keep_awake(next) {
            self.status.keep_awake = next;
        }
        cx.notify();
    }

    fn load_audio_outputs(&mut self, cx: &mut Context<Self>) {
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::list_audio_outputs() });
        cx.spawn(async move |weak, cx| {
            let outputs = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.audio_outputs = outputs;
                cx.notify();
            });
        })
        .detach();
    }

    fn select_audio_output(&mut self, addon: i32, flavor_id: i32, cx: &mut Context<Self>) {
        for out in &mut self.audio_outputs {
            out.active = out.addon == addon && out.flavor_id == flavor_id;
            if out.active {
                self.status.audio_device = out.name.clone();
            }
        }
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::set_audio_output(addon, flavor_id);
            let outputs = bridge::list_audio_outputs();
            let status = bridge::query_status();
            (outputs, status)
        });
        cx.spawn(async move |weak, cx| {
            let (outputs, status) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.audio_outputs = outputs;
                this.status.audio_device = status.audio_device;
                this.status.volume = status.volume;
                this.status.muted = status.muted;
                let shown = if status.muted { 0.0 } else { status.volume.clamp(0.0, 1.0) };
                this.volume_slider.set_value(shown);
                this.last_sent_volume = shown;
                cx.notify();
            });
        })
        .detach();
    }

    fn go_back_main(&mut self, cx: &mut Context<Self>) {
        self.active_pane = ActivePane::Main;
        self.wifi_password_ssid = None;
        self.wifi_password_input.clear();
        self.wifi_auth_error = None;
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx.background_executor().spawn(async move { bridge::query_status() });
        cx.spawn(async move |weak, cx| {
            let refreshed = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.pane_sync_gen != gen_token {
                    return;
                }
                this.status.network_kind = refreshed.network_kind;
                this.status.wifi_connected = refreshed.wifi_connected;
                this.status.wifi_label = refreshed.wifi_label;
                this.status.wifi_ssid = refreshed.wifi_ssid;
                this.status.wifi_signal = refreshed.wifi_signal;
                this.status.wifi_mac = refreshed.wifi_mac;
                this.status.ipv4 = refreshed.ipv4;
                this.status.bluetooth_running = refreshed.bluetooth_running;
                this.status.audio_device = refreshed.audio_device;
                cx.notify();
            });
        })
        .detach();
    }

    fn load_wifi_networks(&mut self, do_scan: bool, cx: &mut Context<Self>) {
        if self.wifi_scanning && do_scan {
            return;
        }
        self.wifi_scanning = true;
        self.wifi_scan_started = Some(Instant::now());
        self.ensure_scan_animation(cx);
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move {
                let nets = bridge::list_wifi_networks(do_scan);
                let status = bridge::query_status();
                (nets, status)
            });
        cx.spawn(async move |weak, cx| {
            let (nets, status) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.wifi_networks = nets;
                this.wifi_scanning = false;
                this.wifi_scan_started = None;
                this.status.network_kind = status.network_kind;
                this.status.wifi_connected = status.wifi_connected;
                this.status.wifi_ssid = status.wifi_ssid;
                this.status.wifi_signal = status.wifi_signal;
                this.status.wifi_mac = status.wifi_mac;
                this.status.ipv4 = status.ipv4;
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_or_join_wifi(&mut self, ssid: String, encrypted: bool, cx: &mut Context<Self>) {
        self.wifi_auth_error = None;
        if encrypted {
            self.wifi_password_ssid = Some(ssid);
            self.wifi_password_input.clear();
            self.wifi_password_reveal = false;
            cx.notify();
        } else {
            self.select_wifi_network(ssid, None, cx);
        }
    }

    fn submit_wifi_password(&mut self, cx: &mut Context<Self>) {
        let Some(ssid) = self.wifi_password_ssid.take() else {
            return;
        };
        let pw_text = self.wifi_password_input.text().to_string();
        self.wifi_password_input.clear();
        self.wifi_password_reveal = false;
        let pw = if pw_text.is_empty() {
            None
        } else {
            Some(pw_text)
        };
        self.select_wifi_network(ssid, pw, cx);
    }

    fn select_wifi_network(
        &mut self,
        ssid: String,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.wifi_connecting_ssid = Some(ssid.clone());
        self.wifi_auth_error = None;
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let ok = bridge::join_wifi_network(&ssid, password.as_deref());
            std::thread::sleep(Duration::from_millis(600));
            let nets = bridge::list_wifi_networks(false);
            let status = bridge::query_status();
            (ok, ssid, nets, status)
        });
        cx.spawn(async move |weak, cx| {
            let (ok, ssid, nets, status) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.wifi_connecting_ssid = None;
                this.wifi_networks = nets;
                this.status.network_kind = status.network_kind;
                this.status.wifi_connected = status.wifi_connected;
                this.status.wifi_ssid = status.wifi_ssid;
                this.status.wifi_signal = status.wifi_signal;
                this.status.wifi_mac = status.wifi_mac;
                this.status.ipv4 = status.ipv4;
                if !ok && this.status.wifi_ssid != ssid {
                    this.wifi_auth_error = Some(
                        this.catalog
                            .tr("Could not connect — check password")
                            .to_string(),
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn disconnect_wifi(&mut self, cx: &mut Context<Self>) {
        let ssid = self.status.wifi_ssid.clone();
        if ssid.trim().is_empty() {
            return;
        }
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::leave_wifi_network(&ssid);
            std::thread::sleep(Duration::from_millis(300));
            let nets = bridge::list_wifi_networks(false);
            let status = bridge::query_status();
            (nets, status)
        });
        cx.spawn(async move |weak, cx| {
            let (nets, status) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.wifi_networks = nets;
                this.status.wifi_connected = status.wifi_connected;
                this.status.wifi_ssid = status.wifi_ssid;
                this.status.wifi_signal = status.wifi_signal;
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_bluetooth(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.bluetooth_running;
        self.status.bluetooth_running = next;
        if !next {
            self.bt_devices.clear();
            self.bt_scanning = false;
            self.bt_connecting_addr = None;
        }
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::set_bluetooth_enabled(next);
            std::thread::sleep(Duration::from_millis(if next { 450 } else { 200 }));
            let st = bridge::query_status();
            let devs = if st.bluetooth_running {
                bridge::list_bluetooth_devices(false)
            } else {
                Vec::new()
            };
            (st.bluetooth_running, devs)
        });
        cx.spawn(async move |weak, cx| {
            let (running, devs) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.status.bluetooth_running = running;
                this.bt_devices = devs;
                cx.notify();
            });
        })
        .detach();
    }

    fn load_bluetooth_devices(&mut self, do_scan: bool, cx: &mut Context<Self>) {
        if self.bt_scanning && do_scan {
            return;
        }
        self.bt_scanning = true;
        self.bt_scan_started = Some(Instant::now());
        self.ensure_scan_animation(cx);
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::list_bluetooth_devices(do_scan) });
        cx.spawn(async move |weak, cx| {
            let devs = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.bt_devices = devs;
                this.bt_scanning = false;
                this.bt_scan_started = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_bluetooth_device(&mut self, address: String, connect: bool, cx: &mut Context<Self>) {
        self.bt_connecting_addr = Some(address.clone());
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::bluetooth_connect(&address, connect);
            std::thread::sleep(Duration::from_millis(500));
            bridge::list_bluetooth_devices(false)
        });
        cx.spawn(async move |weak, cx| {
            let devs = bg.await;
            let _ = weak.update(cx, |this, cx| {
                this.bt_connecting_addr = None;
                this.bt_devices = devs;
                cx.notify();
            });
        })
        .detach();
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
        let _ = bridge::set_dnd_until(next, 0);
        self.status.dnd_enabled = next;
        self.status.dnd_until = 0;
        cx.notify();
    }

    fn apply_dnd_preset(&mut self, preset: DndPreset, cx: &mut Context<Self>) {
        let now = current_unix_secs();
        let (h, m) = bridge::current_local_hm();
        let (enabled, until) = compute_dnd_until(preset, now, h, m);
        let _ = bridge::set_dnd_until(enabled, until);
        self.status.dnd_enabled = enabled;
        self.status.dnd_until = until;
        self.active_pane = ActivePane::Main;
        cx.notify();
    }

    fn save_layout(&self) {
        let _ = self.layout.save_to(&ControlCenterLayout::default_path());
    }

    fn layout_module_label(&self, id: &str) -> String {
        match id {
            "connectivity" => self.catalog.tr("Connectivity & Toggles").to_string(),
            "display" => self.catalog.tr("Display").to_string(),
            "sound" => self.catalog.tr("Sound").to_string(),
            "media" => self.catalog.tr("Now Playing").to_string(),
            other => self
                .custom_widgets
                .iter()
                .find(|w| w.id == other)
                .map(|w| w.title.clone())
                .unwrap_or_else(|| other.to_string()),
        }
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
        let _ = bridge::launch_path(path);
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
        self.status.media_duration_us = refreshed.media_duration_us;
        self.media_synced_at = Instant::now();
    }

    fn estimated_media_position_us(&self) -> i64 {
        let base = self.status.media_position_us.max(0);
        if self.status.media_playing {
            let delta = self.media_synced_at.elapsed().as_micros() as i64;
            let est = base.saturating_add(delta);
            if self.status.media_duration_us > 0 {
                est.min(self.status.media_duration_us)
            } else {
                est
            }
        } else {
            base
        }
    }

    fn seek_media_to(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if self.status.media_duration_us <= 0 {
            return;
        }
        let target_us =
            ((self.status.media_duration_us as f64) * (fraction.clamp(0.0, 1.0) as f64)).round()
                as i64;
        self.status.media_position_us = target_us;
        self.media_synced_at = Instant::now();
        let _ = bridge::media_seek(target_us);
        cx.notify();
    }

    fn raise_media_player(&self, cx: &mut Context<Self>) {
        if self.status.media_player_running {
            if !bridge::activate_media_player() {
                let _ = bridge::launch_path("/boot/system/apps/MediaPlayer");
            }
            cx.quit();
        } else {
            self.open_app("/boot/system/apps/MediaPlayer", cx);
        }
    }

    fn ensure_equalizer_animation(&mut self, cx: &mut Context<Self>) {
        if !self.status.media_player_running || !self.status.media_playing || self.eq_animating {
            return;
        }
        self.eq_animating = true;
        self.eq_started_at = Instant::now();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(65))
                    .await;
                let keep_going = weak
                    .update(cx, |this, cx| {
                        let active =
                            this.status.media_player_running && this.status.media_playing;
                        if !active {
                            this.eq_animating = false;
                            return false;
                        }
                        if this.active_pane == ActivePane::Main {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn trigger_media(&mut self, action: bridge::MediaAction, cx: &mut Context<Self>) {
        let bg = cx.background_executor().spawn(async move {
            let ok = bridge::media_control(action);
            if !ok {
                return None;
            }
            Some(bridge::query_status())
        });
        cx.spawn(async move |weak, cx| {
            let Some(refreshed) = bg.await else {
                return;
            };
            let alive = weak
                .update(cx, |this, cx| {
                    this.sync_media_fields(&refreshed);
                    if action != bridge::MediaAction::TogglePlayPause {
                        this.media_thumb_uri.clear();
                    }
                    this.refresh_media_thumbnail(cx);
                    this.ensure_equalizer_animation(cx);
                    cx.notify();
                })
                .is_ok();
            if alive && action != bridge::MediaAction::TogglePlayPause {
                // MediaPlayer switches tracks asynchronously on its playback
                // thread; follow up once off-thread so title & artwork reflect the new track.
                cx.background_executor()
                    .timer(Duration::from_millis(140))
                    .await;
                let later = cx
                    .background_executor()
                    .spawn(async move { bridge::query_status() })
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    this.sync_media_fields(&later);
                    this.refresh_media_thumbnail(cx);
                    this.ensure_equalizer_animation(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if self.wifi_password_ssid.is_some() {
            match key {
                "escape" => {
                    self.wifi_password_ssid = None;
                    self.wifi_password_input.clear();
                    self.wifi_password_reveal = false;
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.submit_wifi_password(cx);
                    return;
                }
                "backspace" => {
                    self.wifi_password_input.backspace();
                    cx.notify();
                    return;
                }
                "delete" => {
                    self.wifi_password_input.delete();
                    cx.notify();
                    return;
                }
                "left" => {
                    self.wifi_password_input.move_left();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.wifi_password_input.move_right();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.wifi_password_input.move_home();
                    cx.notify();
                    return;
                }
                "end" => {
                    self.wifi_password_input.move_end();
                    cx.notify();
                    return;
                }
                "v" if event.keystroke.modifiers.control || event.keystroke.modifiers.platform => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.wifi_password_input.insert_sanitized_single_line(&text);
                        cx.notify();
                    }
                    return;
                }
                _ => {
                    if !event.keystroke.modifiers.control
                        && !event.keystroke.modifiers.platform
                        && !event.keystroke.modifiers.alt
                        && let Some(ch) = event.keystroke.key_char.as_deref()
                        && !ch.is_empty()
                    {
                        self.wifi_password_input.insert_sanitized_single_line(ch);
                        cx.notify();
                        return;
                    }
                }
            }
        }

        if key == "escape" {
            dismiss_if_running(&pid_file_for("notification-center"));
            cx.quit();
        }
    }

    fn render_scan_progress_bar(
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

    fn render_wifi_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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

        if let Some(ref pw_ssid) = self.wifi_password_ssid {
            let pw_raw = self.wifi_password_input.text();
            let displayed_pw = if self.wifi_password_reveal {
                pw_raw.to_string()
            } else {
                "•".repeat(pw_raw.chars().count())
            };
            let is_empty_pw = pw_raw.is_empty();
            let input_bg = if self.theme.is_dark() { 0x222222 } else { 0xffffff };
            let input_text = if is_empty_pw {
                st.muted
            } else {
                st.panel_text
            };
            let caret = if self.wifi_password_input.caret_visible() {
                "|"
            } else {
                ""
            };
            let field_str = if is_empty_pw {
                self.catalog.tr("Password (blank uses saved)").to_string()
            } else {
                format!("{displayed_pw}{caret}")
            };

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
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(input_bg))
                                    .border_1()
                                    .border_color(rgb(st.accent))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(st.sub_font))
                                    .text_color(rgb(input_text))
                                    .child(SharedString::from(field_str)),
                            )
                            .child(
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
                            ),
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
                                            this.wifi_password_input.clear();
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
                            if !self.status.wifi_mac.trim().is_empty() {
                                meta_parts.push(self.status.wifi_mac.trim().to_string());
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

                let mut others_card = div()
                    .w_full()
                    .rounded(px(4.0))
                    .bg(rgb(st.card_bg))
                    .border_1()
                    .border_color(rgb(st.card_border))
                    .overflow_hidden()
                    .flex()
                    .flex_col();

                for (idx, net) in other_nets.iter().enumerate() {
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

                    let mut row = div()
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

    fn render_bluetooth_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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

    fn render_sound_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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

    fn render_display_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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
        let kelvin_slider_el = renku_smooth_slider(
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

    fn render_battery_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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

    fn render_dnd_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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

        for (idx, (preset, title, desc)) in presets.into_iter().enumerate() {
            let is_active = match preset {
                DndPreset::Off => !self.status.dnd_enabled,
                DndPreset::Indefinite => self.status.dnd_enabled && self.status.dnd_until <= 0,
                DndPreset::ForOneHour | DndPreset::UntilEvening => false,
            };
            let mut row = div()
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

    fn render_customize_pane(&self, st: PaneStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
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
            .child(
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
                            this.save_layout();
                            cx.notify();
                        }),
                    )
                    .child(SharedString::from(self.catalog.tr("Reset").to_string())),
            );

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
                                            this.save_layout();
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
                                )
                        })
                        .child({
                            let arrow_sz = (12.0 * st.font_scale).round() as u32;
                            let dn_fg = if idx + 1 < total {
                                st.panel_text
                            } else {
                                st.muted
                            };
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
                                            this.save_layout();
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
                                )
                        })
                        .child(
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
                                            this.save_layout();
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
                        ),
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

    fn trigger_custom_widget(
        &mut self,
        widget_id: String,
        action_id: &'static str,
        value: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .custom_widgets
            .iter()
            .find(|w| w.id == widget_id)
            .map(|w| w.plugin_path.clone())
        else {
            return;
        };
        let bg = cx
            .background_executor()
            .spawn(async move { plugins::invoke_widget_action(&path, action_id, value) });
        cx.spawn(async move |weak, cx| {
            if let Some(updated) = bg.await {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(slot) = this.custom_widgets.iter_mut().find(|w| w.id == widget_id) {
                        if updated.kind == ControlWidgetKind::Slider {
                            let val = updated.value.unwrap_or(0.5);
                            this.widget_sliders
                                .entry(updated.id.clone())
                                .or_insert_with(|| SliderState::new(val))
                                .set_value(val);
                        }
                        *slot = updated;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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
        if let Some(next) = self.kelvin_slider.drag_to(x) {
            self.apply_kelvin_slider(next, false, cx);
            return;
        }
        if let Some(next) = self.volume_slider.drag_to(x) {
            self.apply_volume(next, false, cx);
            return;
        }
        let mut updated_widget: Option<(String, f32)> = None;
        for (id, slider) in &mut self.widget_sliders {
            if let Some(next) = slider.drag_to(x) {
                updated_widget = Some((id.clone(), next));
                break;
            }
        }
        if let Some((id, val)) = updated_widget {
            if let Some(w) = self.custom_widgets.iter_mut().find(|w| w.id == id) {
                w.value = Some(val);
                w.value_label = Some(format!("{}%", (val * 100.0).round() as u8));
            }
            cx.notify();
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
        if self.kelvin_slider.is_dragging() {
            self.kelvin_slider.end_drag();
            let v = self.kelvin_slider.value;
            self.apply_kelvin_slider(v, true, cx);
        }
        if self.volume_slider.is_dragging() {
            self.volume_slider.end_drag();
            let v = self.volume_slider.value;
            self.apply_volume(v, true, cx);
        }
        let mut finished: Vec<(String, f32)> = Vec::new();
        for (id, slider) in &mut self.widget_sliders {
            if slider.is_dragging() {
                slider.end_drag();
                finished.push((id.clone(), slider.value));
            }
        }
        for (id, val) in finished {
            self.trigger_custom_widget(id, "set", Some(val), cx);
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
        let btn_hover = if is_dark { 0x525252 } else { 0xdadada };
        let row_hover = if is_dark { 0x414141 } else { 0xeaeaea };
        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        if self.active_pane != ActivePane::Main {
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
            let content = match self.active_pane {
                ActivePane::Wifi => self.render_wifi_pane(pane_style, cx),
                ActivePane::Bluetooth => self.render_bluetooth_pane(pane_style, cx),
                ActivePane::Sound => self.render_sound_pane(pane_style, cx),
                ActivePane::Display => self.render_display_pane(pane_style, cx),
                ActivePane::Battery => self.render_battery_pane(pane_style, cx),
                ActivePane::Dnd => self.render_dnd_pane(pane_style, cx),
                ActivePane::Customize => self.render_customize_pane(pane_style, cx),
                ActivePane::Main => unreachable!(),
            };
            return div()
                .id("renku-control-center-root")
                .track_focus(&self.focus_handle)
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
                        .child(content),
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

        let is_wifi = self.status.network_kind == NetworkKind::Wifi;
        let mut wifi_row = div()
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
            .child(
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
                            .bg(rgb(bt_circle_bg))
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
            );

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

        let mut dnd_text_col = div()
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
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if dnd_on { on_accent } else { panel_text }))
                    .child(SharedString::from(
                        self.catalog.tr("Do Not Disturb").to_string(),
                    )),
            );
        if let Some(sub) = dnd_sub {
            dnd_text_col = dnd_text_col.child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px((m.sub_font - 1.5).max(9.5)))
                    .text_color(rgb(blend_rgb(on_accent, accent, 0.22)))
                    .child(SharedString::from(sub)),
            );
        }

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
                    this.active_pane = ActivePane::Dnd;
                    cx.notify();
                }),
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
            .child(dnd_text_col)
            .child(
                img(icon_image(
                    ShellIcon::ChevronRight,
                    chevron_sz,
                    if dnd_on { on_accent } else { muted },
                    if dnd_on { accent } else { card_bg },
                ))
                .w(px(chevron_sz as f32))
                .h(px(chevron_sz as f32)),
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
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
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
                            )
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
                    .child(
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
                                    this.active_pane = ActivePane::Customize;
                                    cx.notify();
                                }),
                            )
                            .child(SharedString::from(
                                self.catalog.tr("Customize").to_string(),
                            )),
                    )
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

        let inner_bevel = if is_dark { 0x3b3b3b } else { 0xffffff };

        // Render built-in modules and SDK Custom Widgets together in the user's
        // unified `self.layout.order`, pairing adjacent compact SDK widgets 2-up.
        let mut builtin_slots: HashMap<&'static str, gpui::AnyElement> = HashMap::new();
        builtin_slots.insert("connectivity", top_grid.into_any_element());
        builtin_slots.insert("display", display_card.into_any_element());
        builtin_slots.insert("sound", sound_card.into_any_element());
        builtin_slots.insert("media", media_card.into_any_element());

        let widget_snapshot: Vec<ControlWidget> = self.custom_widgets.clone();
        let widget_by_id: HashMap<&str, (usize, &ControlWidget)> = widget_snapshot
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
                let w_accent = ensure_white_text_accent(w.accent_rgb.unwrap_or(accent));
                let w_on = w.active;
                let w_bg = if w_on { w_accent } else { card_bg };
                let w_border = if w_on { w_accent } else { card_border };
                let w_title_col = if w_on { 0xffffff } else { panel_text };
                let w_sub_col = if w_on {
                    blend_rgb(0xffffff, w_accent, 0.22)
                } else {
                    muted
                };
                let w_circle_bg = if w_on {
                    blend_rgb(0xffffff, w_accent, 0.78)
                } else {
                    circle_off
                };
                let w_icon_fg = if w_on { 0xffffff } else { panel_text };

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
                            .child(SharedString::from(w.title.clone())),
                    );
                if !w.subtitle.is_empty() {
                    text_col = text_col.child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((m.sub_font - 1.0).max(10.0)))
                            .text_color(rgb(w_sub_col))
                            .child(SharedString::from(w.subtitle.clone())),
                    );
                }

                row = row.child(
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
                );
            }
            rows.push(row.into_any_element());
        };

        let layout_order = self.layout.order.clone();
        for mod_id in &layout_order {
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
                        .clone()
                        .unwrap_or_else(|| format!("{}%", (pct * 100.0).round() as u8));
                    let track_bg = if is_dark { 0x484848 } else { 0xd8d8d8 };
                    let fill_w = (track_width * pct)
                        .round()
                        .max(if pct > 0.01 { 4.0 } else { 0.0 });
                    let mut meter_card = div()
                        .id(("cc-sdk-meter", w_idx))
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
                                .child(
                                    div()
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
                                                .child(SharedString::from(w.title.clone())),
                                        )
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(px((m.sub_font - 1.0).max(10.0)))
                                                .text_color(rgb(muted))
                                                .child(SharedString::from(w.subtitle.clone())),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(m.sub_font))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(w_accent))
                                        .child(SharedString::from(val_txt)),
                                ),
                        );
                    if w.value.is_some() {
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
                                        .w(px(fill_w))
                                        .rounded(px(3.0))
                                        .bg(rgb(w_accent)),
                                ),
                        );
                    }
                    ordered_rows.push(meter_card.into_any_element());
                }
            }
        }
        flush_compact(&mut compact_buf, &mut ordered_rows, cx);

        let mut body_col = div().w_full().flex().flex_col().gap(px(gap_md));
        for row_el in ordered_rows {
            body_col = body_col.child(row_el);
        }

        let main_col = div()
            .size_full()
            .border_t_1()
            .border_l_1()
            .border_color(rgb(inner_bevel))
            .p(px(outer_pad))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(gap_md))
            .child(body_col)
            .child(footer);

        div()
            .id("renku-control-center-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(outer_border))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(main_col)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let keep_open = args.iter().any(|a| a == "--keep-open");
    let initial_pane = if args.iter().any(|a| a == "--pane=wifi") {
        ActivePane::Wifi
    } else if args.iter().any(|a| a == "--pane=bluetooth") {
        ActivePane::Bluetooth
    } else if args.iter().any(|a| a == "--pane=sound") {
        ActivePane::Sound
    } else if args.iter().any(|a| a == "--pane=display") {
        ActivePane::Display
    } else if args.iter().any(|a| a == "--pane=battery") {
        ActivePane::Battery
    } else if args.iter().any(|a| a == "--pane=dnd") {
        ActivePane::Dnd
    } else if args.iter().any(|a| a == "--pane=customize") {
        ActivePane::Customize
    } else {
        ActivePane::Main
    };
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

    let initial_widgets = plugins::load_control_center_widgets();
    let platform = gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-ControlCenter")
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
        let max_h = popover_max_height(layout);
        let widget_ids: Vec<String> = initial_widgets.iter().map(|w| w.id.clone()).collect();
        let saved_layout =
            ControlCenterLayout::load_from(&ControlCenterLayout::default_path(), &widget_ids);
        let visible_widgets: Vec<ControlWidget> = initial_widgets
            .iter()
            .filter(|w| saved_layout.is_visible(&w.id))
            .cloned()
            .collect();
        let (pop_w, pop_h, _) = popover_dimensions(&theme, &visible_widgets, max_h);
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

        let widgets_for_view = initial_widgets.clone();
        platform_for_run
            .open_window_with_flags(shell_popover_window_flags(), options, cx, move |window, cx| {
                cx.new(|cx| {
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: !keep_open,
                            popover_width: width,
                            initial_pane,
                            initial_widgets: widgets_for_view,
                        },
                        window,
                        cx,
                    )
                })
            })
            .detach();
    });
}
