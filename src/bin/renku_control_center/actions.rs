// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::types::{
    ActivePane, ControlCenterConfig, ControlCenterView, cap_wifi_password_append,
    split_wifi_password_for_caret,
};
use gpui::{Context, KeyDownEvent, MouseMoveEvent, MouseUpEvent, Window};
use renku_kit::{HaikuTheme, SliderState, TextInputState};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{dismiss_if_running, pid_file_for};
use renku_shell::layout::{
    ControlCenterLayout, DndPreset, compute_dnd_until, resolve_active_dnd_preset,
};
use renku_shell::live_sync::{self, DragGuards, SystemEvents};
use renku_shell::media_thumb::{load_media_preview, parse_file_uri};
use renku_shell::plugins::{self, ControlWidget, ControlWidgetKind};
use renku_shell::shell_anim::PaneNavState;
use renku_shell::status::{
    SystemStatus, current_unix_secs, kelvin_to_slider, slider_to_kelvin,
};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

impl ControlCenterView {
    pub(crate) fn new(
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
            layout_path,
        } = cfg;
        let status = SystemStatus {
            dark_mode: theme.is_dark(),
            ..Default::default()
        };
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
            cx.notify();
            let bg = cx
                .background_executor()
                .spawn(async move { bridge::query_status() });
            cx.spawn(async move |weak, cx| {
                let refreshed = bg.await;
                let _ = weak.update(cx, |this, cx| {
                    this.status.appearance_mode = refreshed.appearance_mode;
                    this.status.night_shift_enabled = refreshed.night_shift_enabled;
                    this.status.night_shift_kelvin = refreshed.night_shift_kelvin.clamp(2000, 6500);
                    if !this.kelvin_slider.is_dragging() {
                        this.kelvin_slider
                            .set_value(kelvin_to_slider(this.status.night_shift_kelvin));
                        this.last_sent_kelvin = this.status.night_shift_kelvin;
                    }
                    cx.notify();
                });
            })
            .detach();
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
                this.dismiss_window(cx);
            }
        })
        .detach();

        let layout_path = layout_path.unwrap_or_else(ControlCenterLayout::default_path);
        let raw_saved = ControlCenterLayout::load_raw(&layout_path);
        let mut layout = raw_saved.clone();
        layout.reconcile_with(&[]);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let mut view = Self {
            theme,
            catalog,
            status,
            pane_nav: PaneNavState::new(ActivePane::Main, initial_pane),
            wifi_networks: Vec::new(),
            wifi_scroll_offset: 0,
            wifi_scanning: false,
            wifi_scan_started: None,
            wifi_connecting_ssid: None,
            wifi_password_ssid: None,
            wifi_password_input: TextInputState::default(),
            wifi_password_reveal: false,
            wifi_auth_error: None,
            wifi_gen: 0,
            bt_devices: Vec::new(),
            bt_scanning: false,
            bt_scan_started: None,
            bt_connecting_addr: None,
            bt_gen: 0,
            audio_outputs: Vec::new(),
            audio_gen: 0,
            scan_animating: false,
            layout,
            layout_path,
            raw_saved_layout: Some(raw_saved),
            active_dnd_preset: None,
            custom_widgets: Vec::new(),
            widget_sliders: HashMap::new(),
            widget_action_gen: HashMap::new(),
            appearance_gen: 0,
            stale_images: Vec::new(),
            brightness_slider: SliderState::with_limits(initial_brightness, 0.05, 1.0),
            kelvin_slider: SliderState::new(kelvin_to_slider(initial_kelvin)),
            volume_slider: SliderState::new(initial_volume),
            last_sent_brightness: initial_brightness,
            last_sent_kelvin: initial_kelvin,
            last_sent_volume: initial_volume,
            pending_brightness: None,
            brightness_ipc_active: false,
            pending_night_shift: None,
            night_shift_ipc_active: false,
            pending_volume: None,
            volume_ipc_active: false,
            pending_layout_save: None,
            layout_save_active: false,
            media_thumb: None,
            media_thumb_uri: String::new(),
            media_synced_at: Instant::now(),
            eq_animating: false,
            eq_started_at: Instant::now(),
            pane_sync_gen: 0,
            focus_handle,
            opened_at: Instant::now(),
            dismiss_on_blur,
            dismiss_slide: None,
            resize_popover: None,
            popover_width,
            popover_height: crate::types::BASE_POPOVER_HEIGHT
                * (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0),
            #[cfg(test)]
            test_rects: std::rc::Rc::new(std::cell::RefCell::new(HashMap::new())),
            #[cfg(test)]
            pause_live_sync: false,
        };
        view.load_initial_state(initial_pane, cx);
        view.start_live_system_sync(cx);
        match initial_pane {
            ActivePane::Wifi => view.load_wifi_networks(false, cx),
            ActivePane::Sound => view.load_audio_outputs(cx),
            _ => {}
        }
        view
    }

    /// Loads initial hardware status and SDK custom widgets asynchronously off
    /// the UI thread so opening Control Center never blocks on plugin timeouts.
    fn load_initial_state(&mut self, initial_pane: ActivePane, cx: &mut Context<Self>) {
        let status_bg = cx
            .background_executor()
            .spawn(async move { bridge::query_status() });
        let widgets_bg = cx
            .background_executor()
            .spawn(async move { plugins::load_control_center_widgets() });

        cx.spawn(async move |weak, cx| {
            let mut incoming = status_bg.await;
            let _ = weak.update(cx, |this, cx| {
                #[cfg(test)]
                if this.pause_live_sync {
                    return;
                }
                let guards = this.current_drag_guards();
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
                this.media_synced_at = Instant::now();
                this.refresh_media_thumbnail(cx);
                this.ensure_equalizer_animation(cx);
                if matches!(initial_pane, ActivePane::Main | ActivePane::Bluetooth)
                    && this.status.bluetooth_running
                {
                    this.load_bluetooth_devices(false, cx);
                }
                cx.notify();
            });

            let widgets = widgets_bg.await;
            let _ = weak.update(cx, |this, cx| {
                #[cfg(test)]
                if this.pause_live_sync {
                    return;
                }
                let guards = this.current_drag_guards();
                this.reconcile_incoming_widgets(widgets, &guards.widget_ids);
                if let Some(mut saved) = this.raw_saved_layout.take() {
                    let ids_vec: Vec<String> =
                        this.custom_widgets.iter().map(|w| w.id.clone()).collect();
                    saved.reconcile_with(&ids_vec);
                    this.layout = saved;
                }
                this.fit_popover_height();
                cx.notify();
            });
        })
        .detach();
    }

    fn current_drag_guards(&self) -> DragGuards {
        let dragging_widget_ids: HashSet<String> = self
            .widget_sliders
            .iter()
            .filter(|(_, sl)| sl.is_dragging())
            .map(|(id, _)| id.clone())
            .collect();
        DragGuards {
            brightness: self.brightness_slider.is_dragging(),
            kelvin: self.kelvin_slider.is_dragging(),
            volume: self.volume_slider.is_dragging(),
            widget_ids: dragging_widget_ids,
        }
    }

    fn reconcile_incoming_widgets(
        &mut self,
        next_widgets: Vec<ControlWidget>,
        dragging_ids: &HashSet<String>,
    ) -> bool {
        let changed =
            live_sync::reconcile_widgets(&mut self.custom_widgets, next_widgets, dragging_ids);
        if changed {
            let live_ids: HashSet<String> =
                self.custom_widgets.iter().map(|w| w.id.clone()).collect();
            self.widget_sliders.retain(|id, _| live_ids.contains(id));
            for w in &self.custom_widgets {
                if w.kind == ControlWidgetKind::Slider {
                    let entry = self
                        .widget_sliders
                        .entry(w.id.clone())
                        .or_insert_with(|| SliderState::new(w.value.unwrap_or(0.5)));
                    if !entry.is_dragging()
                        && let Some(val) = w.value
                    {
                        entry.set_value(val);
                    }
                }
            }
            let ids_vec: Vec<String> = self.custom_widgets.iter().map(|w| w.id.clone()).collect();
            if let Some(mut saved) = self.raw_saved_layout.take() {
                saved.reconcile_with(&ids_vec);
                self.layout = saved;
            } else {
                self.layout.reconcile_with(&ids_vec);
            }
            self.fit_popover_height();
        }
        changed
    }

    /// Subscribes to native RenkuOS hardware/server push notifications
    /// (ACPI AC adapter plug/unplug, network/WLAN, audio mixer/outputs,
    /// notification/DND, app lifecycle, filesystem/widget changes) and waits
    /// event-driven on the native watcher with a coarse idle fallback (2s) so
    /// idle open popovers never spin at 5 Hz while scans remain responsive.
    fn start_live_system_sync(&mut self, cx: &mut Context<Self>) {
        let watcher_active = bridge::system_watcher_start();
        cx.spawn(async move |weak, cx| {
            let mut last_status_sync = Instant::now();
            let mut last_widget_sync = Instant::now();
            while let Ok(active_scan) =
                weak.read_with(cx, |this, _| this.wifi_scanning || this.bt_scanning)
            {
                let wait_interval = live_sync::live_sync_wait_interval(active_scan);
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

                if last_status_sync.elapsed() >= live_sync::STATUS_PERIODIC_REFRESH {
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
                        #[cfg(test)]
                        if this.pause_live_sync {
                            return;
                        }
                        let guards = this.current_drag_guards();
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
                            && this.active_pane() == ActivePane::Sound
                        {
                            this.load_audio_outputs(cx);
                        }
                        if events.intersects(SystemEvents::NETWORK)
                            && this.active_pane() == ActivePane::Wifi
                            && !this.wifi_scanning
                            && this.wifi_password_ssid.is_none()
                        {
                            this.load_wifi_networks(false, cx);
                        }
                        if events.intersects(SystemEvents::APPS)
                            && this.active_pane() == ActivePane::Bluetooth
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
                            widgets_changed =
                                this.reconcile_incoming_widgets(next_widgets, &guards.widget_ids);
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

    pub(crate) fn ensure_scan_animation(&mut self, cx: &mut Context<Self>) {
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

    #[inline]
    pub(crate) fn active_pane(&self) -> ActivePane {
        self.pane_nav.current()
    }

    pub(crate) fn navigate_pane(&mut self, next: ActivePane) {
        self.pane_nav.navigate(next);
    }

    pub(crate) fn open_wifi_pane(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Wifi);
        self.wifi_password_ssid = None;
        self.wifi_auth_error = None;
        self.load_wifi_networks(false, cx);
        cx.notify();
    }

    pub(crate) fn open_bluetooth_pane(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Bluetooth);
        if self.status.bluetooth_running {
            self.load_bluetooth_devices(false, cx);
        } else {
            self.bt_devices.clear();
        }
        cx.notify();
    }

    pub(crate) fn open_sound_pane(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Sound);
        self.load_audio_outputs(cx);
        cx.notify();
    }

    pub(crate) fn open_display_pane(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Display);
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::query_status() });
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

    pub(crate) fn open_battery_pane(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Battery);
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::query_status() });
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

    pub(crate) fn apply_appearance_mode(&mut self, mode: u8, cx: &mut Context<Self>) {
        if mode > 2 {
            return;
        }
        self.appearance_gen = self.appearance_gen.wrapping_add(1);
        let gen_token = self.appearance_gen;
        self.status.appearance_mode = mode;
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::set_appearance_mode(mode);
            HaikuTheme::from_system()
        });
        cx.spawn(async move |weak, cx| {
            let next_theme = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.appearance_gen != gen_token {
                    return;
                }
                this.theme = next_theme;
                this.status.dark_mode = this.theme.is_dark();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_accent_color(&mut self, rgb_val: u32, cx: &mut Context<Self>) {
        self.appearance_gen = self.appearance_gen.wrapping_add(1);
        let gen_token = self.appearance_gen;
        let bg = cx.background_executor().spawn(async move {
            let _ = bridge::set_accent_color(rgb_val);
            HaikuTheme::from_system()
        });
        cx.spawn(async move |weak, cx| {
            let next_theme = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.appearance_gen != gen_token {
                    return;
                }
                this.theme = next_theme;
                cx.notify();
            });
        })
        .detach();
    }

    fn enqueue_night_shift_ipc(&mut self, enabled: bool, kelvin: u32, cx: &mut Context<Self>) {
        self.pending_night_shift = Some((enabled, kelvin));
        if self.night_shift_ipc_active {
            return;
        }
        self.night_shift_ipc_active = true;
        cx.spawn(async move |weak, cx| {
            loop {
                let next = weak
                    .update(cx, |this, _| this.pending_night_shift.take())
                    .ok()
                    .flatten();
                let Some((en, k)) = next else {
                    let _ = weak.update(cx, |this, _| this.night_shift_ipc_active = false);
                    break;
                };
                cx.background_executor()
                    .spawn(async move {
                        let _ = bridge::set_night_shift(en, k);
                    })
                    .await;
            }
        })
        .detach();
    }

    pub(crate) fn apply_kelvin_slider(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.0, 1.0);
        let kelvin = slider_to_kelvin(clamped);
        self.kelvin_slider.set_value(clamped);
        self.status.night_shift_kelvin = kelvin;
        self.status.night_shift_enabled = true;
        if force_ipc || kelvin != self.last_sent_kelvin {
            self.last_sent_kelvin = kelvin;
            self.enqueue_night_shift_ipc(true, kelvin, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_keep_awake(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.keep_awake;
        self.status.keep_awake = next;
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::set_keep_awake(next) });
        cx.spawn(async move |weak, cx| {
            let ok = bg.await;
            if !ok {
                let _ = weak.update(cx, |this, cx| {
                    this.status.keep_awake = !next;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn load_audio_outputs(&mut self, cx: &mut Context<Self>) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        let gen_token = self.audio_gen;
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::list_audio_outputs() });
        cx.spawn(async move |weak, cx| {
            let outputs = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.audio_gen != gen_token {
                    return;
                }
                this.audio_outputs = outputs;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_audio_output(
        &mut self,
        addon: i32,
        flavor_id: i32,
        cx: &mut Context<Self>,
    ) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        let gen_token = self.audio_gen;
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
                if this.audio_gen != gen_token {
                    return;
                }
                this.audio_outputs = outputs;
                this.status.audio_device = status.audio_device;
                this.status.volume = status.volume;
                this.status.muted = status.muted;
                let shown = if status.muted {
                    0.0
                } else {
                    status.volume.clamp(0.0, 1.0)
                };
                this.volume_slider.set_value(shown);
                this.last_sent_volume = shown;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn go_back_main(&mut self, cx: &mut Context<Self>) {
        self.navigate_pane(ActivePane::Main);
        self.wifi_password_ssid = None;
        self.wifi_password_input.zeroize_clear();
        self.wifi_auth_error = None;
        self.pane_sync_gen = self.pane_sync_gen.wrapping_add(1);
        let gen_token = self.pane_sync_gen;
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { bridge::query_status() });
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

    pub(crate) fn load_wifi_networks(&mut self, do_scan: bool, cx: &mut Context<Self>) {
        if self.wifi_scanning && do_scan {
            return;
        }
        self.wifi_gen = self.wifi_gen.wrapping_add(1);
        let gen_token = self.wifi_gen;
        self.wifi_scanning = true;
        self.wifi_scan_started = Some(Instant::now());
        self.ensure_scan_animation(cx);
        cx.notify();
        let bg = cx.background_executor().spawn(async move {
            let nets = bridge::list_wifi_networks(do_scan);
            let status = bridge::query_status();
            (nets, status)
        });
        cx.spawn(async move |weak, cx| {
            let (nets, status) = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.wifi_gen != gen_token {
                    return;
                }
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

    pub(crate) fn prompt_or_join_wifi(
        &mut self,
        ssid: String,
        encrypted: bool,
        cx: &mut Context<Self>,
    ) {
        self.wifi_auth_error = None;
        if encrypted {
            self.wifi_password_ssid = Some(ssid);
            self.wifi_password_input.zeroize_clear();
            self.wifi_password_reveal = false;
            cx.notify();
        } else {
            self.select_wifi_network(ssid, None, cx);
        }
    }

    pub(crate) fn submit_wifi_password(&mut self, cx: &mut Context<Self>) {
        let Some(ssid) = self.wifi_password_ssid.take() else {
            return;
        };
        let pw_text = self.wifi_password_input.text().to_string();
        self.wifi_password_input.zeroize_clear();
        self.wifi_password_reveal = false;
        let pw = if pw_text.is_empty() {
            None
        } else {
            Some(pw_text)
        };
        self.select_wifi_network(ssid, pw, cx);
    }

    pub(crate) fn select_wifi_network(
        &mut self,
        ssid: String,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.wifi_gen = self.wifi_gen.wrapping_add(1);
        let gen_token = self.wifi_gen;
        self.wifi_connecting_ssid = Some(ssid.clone());
        self.wifi_auth_error = None;
        cx.notify();

        let ssid_join = ssid.clone();
        let bg_join = cx.background_executor().spawn(async move {
            let ok = bridge::join_wifi_network(&ssid_join, password.as_deref());
            if let Some(pw) = password {
                let mut bytes = pw.into_bytes();
                bytes.fill(0);
                std::hint::black_box(&bytes);
            }
            ok
        });
        cx.spawn(async move |weak, cx| {
            let ok = bg_join.await;
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            let (nets, status) = cx
                .background_executor()
                .spawn(async move {
                    let nets = bridge::list_wifi_networks(false);
                    let status = bridge::query_status();
                    (nets, status)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.wifi_gen != gen_token {
                    return;
                }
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

    pub(crate) fn disconnect_wifi(&mut self, cx: &mut Context<Self>) {
        let ssid = self.status.wifi_ssid.clone();
        if ssid.trim().is_empty() {
            return;
        }
        self.wifi_gen = self.wifi_gen.wrapping_add(1);
        let gen_token = self.wifi_gen;
        let bg_leave = cx.background_executor().spawn(async move {
            let _ = bridge::leave_wifi_network(&ssid);
        });
        cx.spawn(async move |weak, cx| {
            bg_leave.await;
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let (nets, status) = cx
                .background_executor()
                .spawn(async move {
                    let nets = bridge::list_wifi_networks(false);
                    let status = bridge::query_status();
                    (nets, status)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.wifi_gen != gen_token {
                    return;
                }
                this.wifi_networks = nets;
                this.status.wifi_connected = status.wifi_connected;
                this.status.wifi_ssid = status.wifi_ssid;
                this.status.wifi_signal = status.wifi_signal;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_bluetooth(&mut self, cx: &mut Context<Self>) {
        self.bt_gen = self.bt_gen.wrapping_add(1);
        let gen_token = self.bt_gen;
        let next = !self.status.bluetooth_running;
        self.status.bluetooth_running = next;
        if !next {
            self.bt_devices.clear();
            self.bt_scanning = false;
            self.bt_connecting_addr = None;
        }
        cx.notify();
        let bg_toggle = cx.background_executor().spawn(async move {
            let _ = bridge::set_bluetooth_enabled(next);
        });
        cx.spawn(async move |weak, cx| {
            bg_toggle.await;
            cx.background_executor()
                .timer(Duration::from_millis(if next { 450 } else { 200 }))
                .await;
            let (running, devs) = cx
                .background_executor()
                .spawn(async move {
                    let st = bridge::query_status();
                    let devs = if st.bluetooth_running {
                        bridge::list_bluetooth_devices(false)
                    } else {
                        Vec::new()
                    };
                    (st.bluetooth_running, devs)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.bt_gen != gen_token {
                    return;
                }
                this.status.bluetooth_running = running;
                this.bt_devices = devs;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_bluetooth_devices(&mut self, do_scan: bool, cx: &mut Context<Self>) {
        if self.bt_scanning && do_scan {
            return;
        }
        self.bt_gen = self.bt_gen.wrapping_add(1);
        let gen_token = self.bt_gen;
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
                if this.bt_gen != gen_token {
                    return;
                }
                this.bt_devices = devs;
                this.bt_scanning = false;
                this.bt_scan_started = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_bluetooth_device(
        &mut self,
        address: String,
        connect: bool,
        cx: &mut Context<Self>,
    ) {
        self.bt_gen = self.bt_gen.wrapping_add(1);
        let gen_token = self.bt_gen;
        self.bt_connecting_addr = Some(address.clone());
        cx.notify();
        let bg_conn = cx.background_executor().spawn(async move {
            let _ = bridge::bluetooth_connect(&address, connect);
        });
        cx.spawn(async move |weak, cx| {
            bg_conn.await;
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let devs = cx
                .background_executor()
                .spawn(async move { bridge::list_bluetooth_devices(false) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.bt_gen != gen_token {
                    return;
                }
                this.bt_connecting_addr = None;
                this.bt_devices = devs;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_media_thumbnail(&mut self, cx: &mut Context<Self>) {
        if !self.status.media_player_running || self.status.media_uri.trim().is_empty() {
            if let Some(old) = self.media_thumb.take() {
                self.stale_images.push(old);
            }
            self.media_thumb_uri.clear();
            return;
        }
        let uri = self.status.media_uri.clone();
        if uri == self.media_thumb_uri && self.media_thumb.is_some() {
            return;
        }
        if let Some(old) = self.media_thumb.take() {
            self.stale_images.push(old);
        }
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
                    if let Some(old) = std::mem::replace(&mut this.media_thumb, preview.thumbnail) {
                        this.stale_images.push(old);
                    }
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

    pub(crate) fn toggle_dark_mode(&mut self, cx: &mut Context<Self>) {
        self.appearance_gen = self.appearance_gen.wrapping_add(1);
        let gen_token = self.appearance_gen;
        let was_dark = self.theme.is_dark();
        self.status.dark_mode = !was_dark;
        cx.notify();
        let bg = cx
            .background_executor()
            .spawn(async move { HaikuTheme::toggle_system_light_dark(was_dark) });
        cx.spawn(async move |weak, cx| {
            let next_theme = bg.await;
            let _ = weak.update(cx, |this, cx| {
                if this.appearance_gen != gen_token {
                    return;
                }
                this.theme = next_theme;
                this.status.dark_mode = this.theme.is_dark();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_night_shift(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.night_shift_enabled;
        let kelvin = if self.status.night_shift_kelvin < 2000 {
            3800
        } else {
            self.status.night_shift_kelvin
        };
        self.status.night_shift_enabled = next;
        self.status.night_shift_kelvin = kelvin;
        self.enqueue_night_shift_ipc(next, kelvin, cx);
        cx.notify();
    }

    pub(crate) fn toggle_dnd(&mut self, cx: &mut Context<Self>) {
        let next = !self.status.dnd_enabled;
        self.status.dnd_enabled = next;
        self.status.dnd_until = 0;
        self.active_dnd_preset = None;
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::set_dnd_until(next, 0);
            })
            .detach();
    }

    pub(crate) fn apply_dnd_preset(&mut self, preset: DndPreset, cx: &mut Context<Self>) {
        let now = current_unix_secs();
        let (h, m) = bridge::current_local_hm();
        let (enabled, until) = compute_dnd_until(preset, now, h, m);
        self.status.dnd_enabled = enabled;
        self.status.dnd_until = until;
        self.active_dnd_preset = match preset {
            DndPreset::ForOneHour | DndPreset::UntilEvening => Some((preset, until)),
            DndPreset::Off | DndPreset::Indefinite => None,
        };
        self.navigate_pane(ActivePane::Main);
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::set_dnd_until(enabled, until);
            })
            .detach();
    }

    pub(crate) fn save_layout(&mut self, cx: &mut Context<Self>) {
        self.raw_saved_layout = None;
        self.pending_layout_save = Some(self.layout.clone());
        if self.layout_save_active {
            return;
        }
        self.layout_save_active = true;
        let save_path = self.layout_path.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                let next = weak
                    .update(cx, |this, _| this.pending_layout_save.take())
                    .ok()
                    .flatten();
                let Some(layout_snapshot) = next else {
                    let _ = weak.update(cx, |this, _| this.layout_save_active = false);
                    break;
                };
                let target_path = save_path.clone();
                cx.background_executor()
                    .spawn(async move {
                        if let Err(err) = layout_snapshot.save_to(&target_path) {
                            eprintln!("renku-control-center: failed to save layout: {err}");
                        }
                    })
                    .await;
            }
        })
        .detach();
    }

    pub(crate) fn layout_module_label(&self, id: &str) -> String {
        match id {
            "connectivity" => self.catalog.tr("Connectivity & Toggles").to_string(),
            "display" => self.catalog.tr("Display").to_string(),
            "sound" => self.catalog.tr("Sound").to_string(),
            "media" => self.catalog.tr("Now Playing").to_string(),
            other => self
                .custom_widgets
                .iter()
                .find(|w| w.id == other)
                .map(|w| renku_shell::i18n::localize_sdk_text(&w.title, &self.catalog))
                .unwrap_or_else(|| other.to_string()),
        }
    }

    fn enqueue_brightness_ipc(&mut self, value: f32, cx: &mut Context<Self>) {
        self.pending_brightness = Some(value);
        if self.brightness_ipc_active {
            return;
        }
        self.brightness_ipc_active = true;
        cx.spawn(async move |weak, cx| {
            loop {
                let next = weak
                    .update(cx, |this, _| this.pending_brightness.take())
                    .ok()
                    .flatten();
                let Some(val) = next else {
                    let _ = weak.update(cx, |this, _| this.brightness_ipc_active = false);
                    break;
                };
                cx.background_executor()
                    .spawn(async move {
                        let _ = bridge::set_brightness(val);
                    })
                    .await;
            }
        })
        .detach();
    }

    pub(crate) fn apply_brightness(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.05, 1.0);
        self.status.brightness = clamped;
        self.brightness_slider.set_value(clamped);
        if force_ipc || (clamped - self.last_sent_brightness).abs() >= 0.01 {
            self.last_sent_brightness = clamped;
            self.enqueue_brightness_ipc(clamped, cx);
        }
        cx.notify();
    }

    fn enqueue_volume_ipc(&mut self, value: f32, muted: bool, cx: &mut Context<Self>) {
        self.pending_volume = Some((value, muted));
        if self.volume_ipc_active {
            return;
        }
        self.volume_ipc_active = true;
        cx.spawn(async move |weak, cx| {
            loop {
                let next = weak
                    .update(cx, |this, _| this.pending_volume.take())
                    .ok()
                    .flatten();
                let Some((val, is_muted)) = next else {
                    let _ = weak.update(cx, |this, _| this.volume_ipc_active = false);
                    break;
                };
                cx.background_executor()
                    .spawn(async move {
                        let _ = bridge::set_volume(val, is_muted);
                    })
                    .await;
            }
        })
        .detach();
    }

    pub(crate) fn apply_volume(&mut self, value: f32, force_ipc: bool, cx: &mut Context<Self>) {
        let clamped = value.clamp(0.0, 1.0);
        self.status.volume = clamped;
        self.status.muted = clamped <= 0.005;
        self.volume_slider.set_value(clamped);
        if force_ipc || (clamped - self.last_sent_volume).abs() >= 0.01 {
            self.last_sent_volume = clamped;
            self.enqueue_volume_ipc(clamped, self.status.muted, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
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
        self.enqueue_volume_ipc(self.status.volume, self.status.muted, cx);
        cx.notify();
    }

    pub(crate) fn open_app(&self, path: &str, cx: &mut Context<Self>) {
        let _ = bridge::launch_path(path);
        self.dismiss_window(cx);
    }

    pub(crate) fn sync_media_fields(&mut self, refreshed: &SystemStatus) {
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

    pub(crate) fn estimated_media_position_us(&self) -> i64 {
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

    pub(crate) fn seek_media_to(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if self.status.media_duration_us <= 0 {
            return;
        }
        let target_us =
            ((self.status.media_duration_us as f64) * (fraction.clamp(0.0, 1.0) as f64)).round()
                as i64;
        self.status.media_position_us = target_us;
        self.media_synced_at = Instant::now();
        cx.notify();
        cx.background_executor()
            .spawn(async move {
                let _ = bridge::media_seek(target_us);
            })
            .detach();
    }

    pub(crate) fn raise_media_player(&self, cx: &mut Context<Self>) {
        if self.status.media_player_running {
            if !bridge::activate_media_player() {
                let _ = bridge::launch_path("/boot/system/apps/MediaPlayer");
            }
            self.dismiss_window(cx);
        } else {
            self.open_app("/boot/system/apps/MediaPlayer", cx);
        }
    }

    pub(crate) fn ensure_equalizer_animation(&mut self, cx: &mut Context<Self>) {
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
                        if this.active_pane() == ActivePane::Main {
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

    pub(crate) fn trigger_media(&mut self, action: bridge::MediaAction, cx: &mut Context<Self>) {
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

    pub(crate) fn trigger_custom_widget(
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
        let gen_entry = self
            .widget_action_gen
            .entry(widget_id.clone())
            .or_insert(0);
        *gen_entry = gen_entry.wrapping_add(1);
        let gen_token = *gen_entry;
        let bg = cx
            .background_executor()
            .spawn(async move { plugins::invoke_widget_action(&path, action_id, value) });
        cx.spawn(async move |weak, cx| {
            if let Some(updated) = bg.await {
                let _ = weak.update(cx, |this, cx| {
                    if this.widget_action_gen.get(&widget_id).copied() != Some(gen_token) {
                        return;
                    }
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

    fn append_wifi_password(&mut self, text: &str) {
        let selected_len = self.wifi_password_input.selected_text().len();
        let effective_len = self
            .wifi_password_input
            .text()
            .len()
            .saturating_sub(selected_len);
        let capped = cap_wifi_password_append(effective_len, text);
        if !capped.is_empty() {
            self.wifi_password_input
                .insert_sanitized_single_line(&capped);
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

    pub(crate) fn wifi_password_display_parts(&self) -> (String, String) {
        split_wifi_password_for_caret(
            self.wifi_password_input.text(),
            self.wifi_password_input.cursor_char_index(),
            self.wifi_password_reveal,
        )
    }

    pub(crate) fn active_dnd_preset_resolved(&self) -> Option<DndPreset> {
        let now = current_unix_secs();
        let (h, m) = bridge::current_local_hm();
        resolve_active_dnd_preset(
            self.status.dnd_enabled,
            self.status.dnd_until,
            now,
            h,
            m,
            self.active_dnd_preset,
        )
    }

    #[cfg(test)]
    pub(crate) fn is_dnd_preset_active(&self, preset: DndPreset) -> bool {
        self.active_dnd_preset_resolved() == Some(preset)
    }

    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if self.wifi_password_ssid.is_some() {
            match key {
                "escape" => {
                    self.wifi_password_ssid = None;
                    self.wifi_password_input.zeroize_clear();
                    self.wifi_password_input.ensure_caret_blink(false, cx);
                    self.wifi_password_reveal = false;
                    cx.notify();
                    return;
                }
                "enter" | "return" => {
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
                "v" if event.keystroke.modifiers.control
                    || event.keystroke.modifiers.platform
                    || event.keystroke.modifiers.alt =>
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.append_wifi_password(&text);
                        cx.notify();
                    }
                    return;
                }
                "a" if event.keystroke.modifiers.control
                    || event.keystroke.modifiers.platform
                    || event.keystroke.modifiers.alt =>
                {
                    self.wifi_password_input.select_all();
                    cx.notify();
                    return;
                }
                _ => {
                    if !event.keystroke.modifiers.control
                        && !event.keystroke.modifiers.platform
                        && !event.keystroke.modifiers.alt
                        && let Some(ch) = event.keystroke.key_char.as_deref()
                        && !ch.is_empty()
                    {
                        self.append_wifi_password(ch);
                        cx.notify();
                        return;
                    }
                }
            }
        }

        if key == "escape" {
            if self.active_pane() != ActivePane::Main {
                self.go_back_main(cx);
            } else {
                dismiss_if_running(&pid_file_for("notification-center"));
                self.dismiss_window(cx);
            }
        }
    }

    pub(crate) fn set_dismiss_slide(
        &mut self,
        cb: renku_shell::shell_anim::DismissSlideCallback,
    ) {
        self.dismiss_slide = Some(cb);
    }

    pub(crate) fn set_resize_popover(&mut self, cb: std::rc::Rc<dyn Fn(f32)>) {
        self.resize_popover = Some(cb);
    }

    /// Computes the exact snug popover height for the currently visible modules
    /// & SDK widgets so there is zero empty grey dead space above the footer.
    pub(crate) fn fit_popover_height(&mut self) {
        let Some(ref resize_cb) = self.resize_popover else {
            return;
        };
        let font_scale = (self.theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
        let gap = (12.0 * font_scale).round();
        let outer_pad = (12.0 * font_scale).round();

        let mut content_h = outer_pad * 2.0 + (40.0 * font_scale).round(); // footer + outer padding
        let mut compact_pending = 0usize;
        let flush_compact_h = |pending: &mut usize, h: &mut f32| {
            if *pending > 0 {
                *h += (45.0 * font_scale).round() + gap;
                *pending = 0;
            }
        };

        for mod_id in &self.layout.order {
            if !self.layout.is_visible(mod_id) {
                continue;
            }
            match mod_id.as_str() {
                "connectivity" => {
                    flush_compact_h(&mut compact_pending, &mut content_h);
                    content_h += (125.0 * font_scale).round() + gap;
                }
                "display" | "sound" | "media" => {
                    flush_compact_h(&mut compact_pending, &mut content_h);
                    content_h += (55.0 * font_scale).round() + gap;
                }
                other => {
                    if let Some(w) = self.custom_widgets.iter().find(|w| w.id == other) {
                        if w.kind.is_compact() {
                            compact_pending += 1;
                            if compact_pending == 2 {
                                flush_compact_h(&mut compact_pending, &mut content_h);
                            }
                        } else {
                            flush_compact_h(&mut compact_pending, &mut content_h);
                            content_h += (54.0 * font_scale).round() + gap;
                        }
                    }
                }
            }
        }
        flush_compact_h(&mut compact_pending, &mut content_h);

        let desired = content_h.round();
        if (desired - self.popover_height).abs() >= 6.0 {
            self.popover_height = desired;
            resize_cb(desired);
        }
    }

    pub(crate) fn dismiss_window(&self, cx: &mut Context<Self>) {
        if let Some(ref cb) = self.dismiss_slide {
            cb(cx);
        } else {
            cx.quit();
        }
    }

    pub(crate) fn on_mouse_move(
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

    pub(crate) fn on_mouse_up(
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
