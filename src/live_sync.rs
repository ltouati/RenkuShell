// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure, deterministic live-update reconciliation engine for RenkuShell.
//!
//! Decouples system telemetry diffing, active-drag slider protection, and SDK
//! widget refresh scheduling from Haiku OS event watchers so every behavior is
//! unit-tested on the Linux host under `#![forbid(unsafe_code)]`.

#![forbid(unsafe_code)]

use crate::plugins::ControlWidget;
use crate::status::{SystemStatus, kelvin_to_slider};
use std::collections::HashSet;
use std::time::Duration;

/// Bitmask of native OS push events delivered by `ShellSystemWatcher`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemEvents(pub u32);

impl SystemEvents {
    pub const NONE: Self = Self(0);
    pub const POWER: Self = Self(1 << 0);
    pub const NETWORK: Self = Self(1 << 1);
    pub const AUDIO: Self = Self(1 << 2);
    pub const APPS: Self = Self(1 << 3);
    pub const NOTIFICATIONS: Self = Self(1 << 4);
    pub const WIDGETS: Self = Self(1 << 5);
    pub const PERIODIC: Self = Self(1 << 6);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0 && other.0 != 0
    }

    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Active user-interaction guards so live background updates never fight an
/// in-progress slider drag.
#[derive(Debug, Clone, Default)]
pub struct DragGuards {
    pub brightness: bool,
    pub kelvin: bool,
    pub volume: bool,
    pub widget_ids: HashSet<String>,
}

/// Fine-grained change report produced by [`reconcile_status`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusSyncResult {
    pub changed: bool,
    pub sync_brightness_slider: Option<f32>,
    pub sync_kelvin_slider: Option<f32>,
    pub sync_volume_slider: Option<f32>,
    pub battery_changed: bool,
    pub network_changed: bool,
    pub bluetooth_changed: bool,
    pub audio_changed: bool,
    pub dnd_changed: bool,
    pub media_uri_changed: bool,
    pub media_playing_changed: bool,
}

/// Minimum cadence for periodic SDK widget refresh while a surface is open.
pub const WIDGET_PERIODIC_REFRESH: Duration = Duration::from_secs(3);

/// Responsive cadence when an active transient operation is in flight
/// (e.g., Wi-Fi/Bluetooth scan or notification card exit animation).
pub const ACTIVE_SYNC_INTERVAL: Duration = Duration::from_millis(250);

/// Coarse idle reconciliation cadence while a shell popover/drawer is open
/// and waiting for native OS watcher push events.
pub const IDLE_SYNC_INTERVAL: Duration = Duration::from_secs(2);

/// Periodic system telemetry reconciliation interval while a surface is open.
pub const STATUS_PERIODIC_REFRESH: Duration = Duration::from_secs(2);

/// Returns the wait interval for a shell live-sync loop: fast while an active
/// transient operation is in flight, coarse while idle so open surfaces do not
/// spin at 5 Hz.
pub const fn live_sync_wait_interval(active_transition: bool) -> Duration {
    if active_transition {
        ACTIVE_SYNC_INTERVAL
    } else {
        IDLE_SYNC_INTERVAL
    }
}

const FLOAT_EPS: f32 = 1e-3;

fn float_differs(a: f32, b: f32) -> bool {
    (a - b).abs() > FLOAT_EPS
}

/// Reconciles an incoming [`SystemStatus`] snapshot into `current`, preserving
/// any slider actively dragged by the user and reporting exact change flags so
/// GPUI avoids redundant repaints.
pub fn reconcile_status(
    current: &mut SystemStatus,
    mut incoming: SystemStatus,
    guards: &DragGuards,
) -> StatusSyncResult {
    // Preserve actively dragged slider values so background ticks never snap
    // a thumb out from under the user's pointer.
    if guards.brightness {
        incoming.brightness = current.brightness;
    }
    if guards.kelvin {
        incoming.night_shift_kelvin = current.night_shift_kelvin;
        incoming.night_shift_enabled = current.night_shift_enabled;
    }
    if guards.volume {
        incoming.volume = current.volume;
        incoming.muted = current.muted;
    }

    let battery_changed = current.battery_present != incoming.battery_present
        || current.battery_percent != incoming.battery_percent
        || current.battery_charging != incoming.battery_charging
        || current.battery_capacity != incoming.battery_capacity
        || current.battery_full_charge != incoming.battery_full_charge
        || current.battery_design_capacity != incoming.battery_design_capacity
        || current.battery_rate != incoming.battery_rate
        || current.battery_voltage_mv != incoming.battery_voltage_mv
        || current.battery_power_unit != incoming.battery_power_unit
        || current.keep_awake != incoming.keep_awake;

    let network_changed = current.network_kind != incoming.network_kind
        || current.wifi_connected != incoming.wifi_connected
        || current.wifi_label != incoming.wifi_label
        || current.wifi_ssid != incoming.wifi_ssid
        || current.wifi_signal != incoming.wifi_signal
        || current.wifi_mac != incoming.wifi_mac
        || current.ipv4 != incoming.ipv4;

    let bluetooth_changed = current.bluetooth_running != incoming.bluetooth_running;

    let vol_changed =
        float_differs(current.volume, incoming.volume) || current.muted != incoming.muted;
    let audio_changed = vol_changed
        || current.audio_available != incoming.audio_available
        || current.audio_device != incoming.audio_device;

    let dnd_changed =
        current.dnd_enabled != incoming.dnd_enabled || current.dnd_until != incoming.dnd_until;

    let brightness_changed = float_differs(current.brightness, incoming.brightness)
        || current.brightness_supported != incoming.brightness_supported;
    let kelvin_changed = current.night_shift_enabled != incoming.night_shift_enabled
        || current.night_shift_kelvin != incoming.night_shift_kelvin;
    let display_changed = brightness_changed
        || kelvin_changed
        || current.appearance_mode != incoming.appearance_mode
        || current.dark_mode != incoming.dark_mode
        || current.display_width != incoming.display_width
        || current.display_height != incoming.display_height
        || current.display_refresh_hz != incoming.display_refresh_hz;

    let media_uri_changed = current.media_uri != incoming.media_uri;
    let media_playing_changed = current.media_playing != incoming.media_playing;
    let media_changed = media_uri_changed
        || media_playing_changed
        || current.media_player_running != incoming.media_player_running
        || current.media_title != incoming.media_title
        || current.media_author != incoming.media_author
        || current.media_album != incoming.media_album
        || current.media_position_us != incoming.media_position_us
        || current.media_duration_us != incoming.media_duration_us;

    let sync_brightness_slider = (!guards.brightness
        && float_differs(current.brightness, incoming.brightness))
    .then(|| incoming.brightness.clamp(0.05, 1.0));
    let sync_kelvin_slider = (!guards.kelvin
        && current.night_shift_kelvin != incoming.night_shift_kelvin)
        .then(|| kelvin_to_slider(incoming.night_shift_kelvin.clamp(2000, 6500)));
    let sync_volume_slider = (!guards.volume && vol_changed).then(|| {
        if incoming.muted {
            0.0
        } else {
            incoming.volume.clamp(0.0, 1.0)
        }
    });

    let changed = battery_changed
        || network_changed
        || bluetooth_changed
        || audio_changed
        || dnd_changed
        || display_changed
        || media_changed;

    if changed {
        *current = incoming;
    }

    StatusSyncResult {
        changed,
        sync_brightness_slider,
        sync_kelvin_slider,
        sync_volume_slider,
        battery_changed,
        network_changed,
        bluetooth_changed,
        audio_changed,
        dnd_changed,
        media_uri_changed,
        media_playing_changed,
    }
}

/// Reconciles a refreshed list of SDK [`ControlWidget`]s into `current`,
/// preserving any SDK slider widget currently being dragged by the user.
/// Returns `true` iff any visible widget field changed.
pub fn reconcile_widgets(
    current: &mut Vec<ControlWidget>,
    mut incoming: Vec<ControlWidget>,
    dragging_widget_ids: &HashSet<String>,
) -> bool {
    if !dragging_widget_ids.is_empty() {
        for next in &mut incoming {
            if dragging_widget_ids.contains(&next.id)
                && let Some(prev) = current.iter().find(|w| w.id == next.id)
            {
                next.value = prev.value;
                next.value_label = prev.value_label.clone();
            }
        }
    }

    let changed = current.len() != incoming.len()
        || current.iter().zip(incoming.iter()).any(|(a, b)| {
            let val_diff = match (a.value, b.value) {
                (Some(va), Some(vb)) => float_differs(va, vb),
                (None, None) => false,
                _ => true,
            };
            val_diff
                || a.id != b.id
                || a.plugin_path != b.plugin_path
                || a.kind != b.kind
                || a.surface != b.surface
                || a.title != b.title
                || a.subtitle != b.subtitle
                || a.icon != b.icon
                || a.active != b.active
                || a.value_label != b.value_label
                || a.accent_rgb != b.accent_rgb
                || a.order != b.order
        });

    if changed {
        *current = incoming;
    }
    changed
}

/// Returns `true` when SDK widgets should be re-rendered based on OS events or
/// elapsed time since the last widget refresh.
pub fn should_refresh_widgets(events: SystemEvents, elapsed_since_last: Duration) -> bool {
    let immediate_mask = SystemEvents(
        SystemEvents::WIDGETS.0
            | SystemEvents::POWER.0
            | SystemEvents::NETWORK.0
            | SystemEvents::AUDIO.0
            | SystemEvents::APPS.0,
    );
    if events.intersects(immediate_mask) {
        return true;
    }
    elapsed_since_last >= WIDGET_PERIODIC_REFRESH
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::ShellIcon;
    use crate::plugins::{ControlWidgetKind, WidgetSurface};
    use crate::status::NetworkKind;
    use std::path::PathBuf;

    fn sample_status() -> SystemStatus {
        SystemStatus {
            network_kind: NetworkKind::Wifi,
            wifi_connected: true,
            wifi_label: "Home".into(),
            wifi_ssid: "Home".into(),
            wifi_signal: Some(80),
            bluetooth_running: true,
            dnd_enabled: false,
            dark_mode: false,
            appearance_mode: 0,
            night_shift_enabled: false,
            night_shift_kelvin: 6500,
            brightness: 0.75,
            volume: 0.50,
            muted: false,
            audio_device: "HD Audio".into(),
            battery_present: true,
            battery_percent: 82,
            battery_charging: true,
            battery_rate: 1200,
            battery_voltage_mv: 11800,
            ..SystemStatus::default()
        }
    }

    #[test]
    fn detects_battery_unplug_and_system_changes_without_false_positives() {
        let mut cur = sample_status();
        let identical = cur.clone();
        let no_change = reconcile_status(&mut cur, identical, &DragGuards::default());
        assert!(!no_change.changed);
        assert!(!no_change.battery_changed);

        // Simulate unplugging AC power adapter: charging flips true -> false
        let mut unplugged = cur.clone();
        unplugged.battery_charging = false;
        unplugged.battery_rate = 900;
        let res = reconcile_status(&mut cur, unplugged, &DragGuards::default());
        assert!(res.changed);
        assert!(res.battery_changed);
        assert!(!cur.battery_charging);
        assert_eq!(cur.battery_rate, 900);
        assert!(!res.network_changed);
        assert!(!res.audio_changed);
    }

    #[test]
    fn protects_actively_dragged_sliders_while_applying_external_changes() {
        let mut cur = sample_status();
        let mut incoming = cur.clone();
        incoming.brightness = 0.20;
        incoming.volume = 0.90;
        incoming.night_shift_enabled = true;
        incoming.night_shift_kelvin = 3200;
        incoming.dnd_enabled = true;
        incoming.media_playing = true;
        incoming.media_uri = "file:///music/song.mp3".into();

        // User is actively dragging brightness, NOT volume or kelvin
        let guards = DragGuards {
            brightness: true,
            kelvin: false,
            volume: false,
            widget_ids: HashSet::new(),
        };
        let res = reconcile_status(&mut cur, incoming, &guards);
        assert!(res.changed);
        // Brightness stayed at user's dragged 0.75
        assert!((cur.brightness - 0.75).abs() < 1e-4);
        assert!(res.sync_brightness_slider.is_none());
        // Volume, kelvin, DND, and media updated live
        assert!((cur.volume - 0.90).abs() < 1e-4);
        assert_eq!(res.sync_volume_slider, Some(0.90));
        assert!(res.sync_kelvin_slider.is_some());
        assert!(res.dnd_changed);
        assert!(res.media_uri_changed);
        assert!(res.media_playing_changed);
    }

    #[test]
    fn reconciles_sdk_widgets_preserving_dragged_sliders_and_detects_diffs() {
        let mut cur = vec![
            ControlWidget {
                id: "fan".into(),
                plugin_path: PathBuf::from("/tmp/fan"),
                kind: ControlWidgetKind::Slider,
                surface: WidgetSurface::ControlCenter,
                title: "Fan".into(),
                subtitle: String::new(),
                icon: ShellIcon::Cpu,
                active: false,
                value: Some(0.80),
                value_label: Some("80%".into()),
                accent_rgb: None,
                order: 10,
            },
            ControlWidget {
                id: "mem".into(),
                plugin_path: PathBuf::from("/tmp/mem"),
                kind: ControlWidgetKind::Meter,
                surface: WidgetSurface::ControlCenter,
                title: "Memory".into(),
                subtitle: "2 / 16 GiB".into(),
                icon: ShellIcon::Cpu,
                active: false,
                value: Some(0.12),
                value_label: Some("12%".into()),
                accent_rgb: None,
                order: 20,
            },
        ];

        // Identical refresh reports no change
        let same = cur.clone();
        assert!(!reconcile_widgets(&mut cur, same, &HashSet::new()));

        // External refresh updates both fan and memory while user drags "fan"
        let mut incoming = cur.clone();
        incoming[0].value = Some(0.30);
        incoming[0].value_label = Some("30%".into());
        incoming[1].value = Some(0.45);
        incoming[1].value_label = Some("45%".into());

        let mut dragging = HashSet::new();
        dragging.insert("fan".to_string());

        assert!(reconcile_widgets(&mut cur, incoming, &dragging));
        // Dragged slider value preserved
        assert_eq!(cur[0].value, Some(0.80));
        assert_eq!(cur[0].value_label.as_deref(), Some("80%"));
        // Non-dragged meter updated live
        assert_eq!(cur[1].value, Some(0.45));
        assert_eq!(cur[1].value_label.as_deref(), Some("45%"));
    }

    #[test]
    fn schedules_widget_refresh_immediately_on_events_or_after_interval() {
        assert!(should_refresh_widgets(
            SystemEvents::WIDGETS,
            Duration::from_millis(50)
        ));
        assert!(should_refresh_widgets(
            SystemEvents::POWER,
            Duration::from_millis(100)
        ));
        assert!(!should_refresh_widgets(
            SystemEvents::NONE,
            Duration::from_secs(1)
        ));
        assert!(should_refresh_widgets(
            SystemEvents::PERIODIC,
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn live_sync_wait_interval_is_coarse_when_idle_and_fast_during_active_transitions() {
        assert!(live_sync_wait_interval(false) >= Duration::from_secs(1));
        assert!(live_sync_wait_interval(true) <= Duration::from_millis(300));
        assert!(live_sync_wait_interval(false) > live_sync_wait_interval(true));
    }
}
