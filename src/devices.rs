// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure data models, deduplication, sorting, and human-friendly formatting for
//! Control Center's in-place Wi-Fi network and Bluetooth device pickers.

#![forbid(unsafe_code)]

use crate::i18n::Catalog;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub bssid: String,
    pub signal: u8,
    pub encrypted: bool,
    pub connected: bool,
    pub auth_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub addon: i32,
    pub flavor_id: i32,
    pub name: String,
    pub active: bool,
}

/// Smooth ease-out `[0.06..=0.94]` scanning progress curve for Wi-Fi /
/// Bluetooth sub-pane scan progress bars.
pub fn scan_progress_fraction(elapsed_secs: f32, expected_secs: f32) -> f32 {
    let t = if elapsed_secs.is_finite() {
        elapsed_secs.max(0.0)
    } else {
        0.0
    };
    let dur = if expected_secs.is_finite() && expected_secs > 0.25 {
        expected_secs
    } else {
        3.0
    };
    let eased = 1.0 - (-t / (dur * 0.45)).exp();
    (0.06 + 0.88 * eased).clamp(0.06, 0.94)
}

/// Deduplicates and sorts Haiku audio output devices: active first, drops
/// `"Null Audio"` when at least one real output exists, then alphabetical.
pub fn sort_audio_outputs(raw: Vec<AudioOutputDevice>) -> Vec<AudioOutputDevice> {
    let mut merged: Vec<AudioOutputDevice> = Vec::new();
    for mut dev in raw {
        let name = dev.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        dev.name = name;
        if let Some(existing) = merged
            .iter_mut()
            .find(|d| (d.addon == dev.addon && d.flavor_id == dev.flavor_id) || d.name == dev.name)
        {
            existing.active |= dev.active;
        } else {
            merged.push(dev);
        }
    }
    let has_real = merged
        .iter()
        .any(|d| !d.name.eq_ignore_ascii_case("null audio"));
    if has_real {
        merged.retain(|d| !d.name.eq_ignore_ascii_case("null audio"));
    }
    merged.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    merged
}

/// Maps Haiku `B_NETWORK_AUTHENTICATION_*` constants to short human labels.
pub fn wifi_auth_mode_label(mode: u32) -> &'static str {
    match mode {
        0 => "Open",
        1 => "WEP",
        2 => "WPA",
        3 => "WPA2",
        4 => "EAP",
        _ => "Secured",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BtConnState {
    Connected = 0,
    Connecting = 1,
    Disconnected = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDeviceInfo {
    pub name: String,
    pub address: String,
    pub major_class: u8,
    pub state: BtConnState,
}

/// Maps a `0..=100` Wi-Fi signal strength percentage into `0..=4` visual
/// segments (base dot + 3 concentric arcs = 4 quarters: 25% / 50% / 75% / 100%).
/// Thus 74% lights 3 of 4 segments (leaving the outermost arc greyed out),
/// while 88..=100% lights all 4 segments.
pub fn wifi_signal_bars_for(signal: u8) -> u8 {
    match signal.min(100) {
        0 => 0,
        1..=37 => 1,
        38..=62 => 2,
        63..=87 => 3,
        _ => 4,
    }
}

/// Deduplicates nearby Wi-Fi networks by SSID (keeping the strongest signal
/// and preserving `connected = true` across multi-AP/mesh BSSIDs), removes
/// unnamed hidden networks, and sorts connected first then signal descending.
pub fn merge_and_sort_wifi_networks(raw: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    let mut merged: Vec<WifiNetwork> = Vec::new();
    for mut net in raw {
        let ssid = net.ssid.trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        net.ssid = ssid;
        net.signal = net.signal.min(100);
        if let Some(existing) = merged.iter_mut().find(|n| n.ssid == net.ssid) {
            existing.connected |= net.connected;
            existing.encrypted |= net.encrypted;
            if net.signal > existing.signal {
                existing.signal = net.signal;
                existing.bssid = net.bssid;
                if !net.auth_label.is_empty() {
                    existing.auth_label = net.auth_label;
                }
            }
        } else {
            merged.push(net);
        }
    }
    merged.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_ascii_lowercase().cmp(&b.ssid.to_ascii_lowercase()))
    });
    merged
}

/// Deduplicates Bluetooth devices by case-insensitive MAC address (preferring
/// friendly names over raw MAC strings and higher connection priority) and
/// sorts Connected > Connecting > Disconnected, then alphabetically.
pub fn sort_bluetooth_devices(raw: Vec<BluetoothDeviceInfo>) -> Vec<BluetoothDeviceInfo> {
    let mut merged: Vec<BluetoothDeviceInfo> = Vec::new();
    for mut dev in raw {
        let addr = dev.address.trim().to_ascii_uppercase();
        if addr.is_empty() {
            continue;
        }
        dev.address = addr;
        let name = dev.name.trim().to_string();
        dev.name = if name.is_empty() {
            dev.address.clone()
        } else {
            name
        };

        if let Some(existing) = merged
            .iter_mut()
            .find(|d| d.address.eq_ignore_ascii_case(&dev.address))
        {
            if dev.state < existing.state {
                existing.state = dev.state;
            }
            if existing.name.eq_ignore_ascii_case(&existing.address)
                && !dev.name.eq_ignore_ascii_case(&dev.address)
            {
                existing.name = dev.name;
            }
            if existing.major_class == 0 && dev.major_class != 0 {
                existing.major_class = dev.major_class;
            }
        } else {
            merged.push(dev);
        }
    }
    merged.sort_by(|a, b| {
        a.state
            .cmp(&b.state)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    merged
}

/// Maps Bluetooth CoD Major Device Class (`0..31`) to a friendly localized label.
pub fn bt_device_class_label(major_class: u8, catalog: &Catalog) -> String {
    let key = match major_class {
        1 => "Computer",
        2 => "Phone",
        4 => "Audio",
        5 => "Input Device",
        _ => "Bluetooth Device",
    };
    catalog.tr(key).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_duplicate_mesh_ssids_preserving_connected_and_strongest_signal() {
        let raw = vec![
            WifiNetwork {
                ssid: "".into(),
                bssid: "00:00:00:00:00:01".into(),
                signal: 50,
                encrypted: true,
                connected: false,
                auth_label: "WPA2".into(),
            },
            WifiNetwork {
                ssid: "WIFI_DES_TOUATI".into(),
                bssid: "96:90:2d:d3:c5:3b".into(),
                signal: 22,
                encrypted: true,
                connected: false,
                auth_label: "WPA2".into(),
            },
            WifiNetwork {
                ssid: "iot-network".into(),
                bssid: "9a:90:2d:d3:f0:05".into(),
                signal: 90,
                encrypted: true,
                connected: false,
                auth_label: "WPA2".into(),
            },
            WifiNetwork {
                ssid: "WIFI_DES_TOUATI".into(),
                bssid: "8c:90:2d:d3:f0:05".into(),
                signal: 80,
                encrypted: true,
                connected: true,
                auth_label: "WPA2".into(),
            },
            WifiNetwork {
                ssid: "GuestNet".into(),
                bssid: "aa:bb:cc:dd:ee:ff".into(),
                signal: 60,
                encrypted: false,
                connected: false,
                auth_label: "Open".into(),
            },
        ];

        let merged = merge_and_sort_wifi_networks(raw);
        assert_eq!(merged.len(), 3);
        // Connected network always pinned first even if another SSID has stronger RSSI
        assert_eq!(merged[0].ssid, "WIFI_DES_TOUATI");
        assert!(merged[0].connected);
        assert_eq!(merged[0].signal, 80);
        // Remaining sorted by signal strength descending
        assert_eq!(merged[1].ssid, "iot-network");
        assert_eq!(merged[2].ssid, "GuestNet");
        assert!(!merged[2].encrypted);
    }

    #[test]
    fn deduplicates_and_sorts_bluetooth_devices_by_connection_state() {
        let raw = vec![
            BluetoothDeviceInfo {
                name: "AA:BB:CC:DD:EE:01".into(),
                address: "aa:bb:cc:dd:ee:01".into(),
                major_class: 4,
                state: BtConnState::Disconnected,
            },
            BluetoothDeviceInfo {
                name: "AirPods Pro".into(),
                address: "AA:BB:CC:DD:EE:01".into(),
                major_class: 4,
                state: BtConnState::Connected,
            },
            BluetoothDeviceInfo {
                name: "Magic Keyboard".into(),
                address: "11:22:33:44:55:66".into(),
                major_class: 5,
                state: BtConnState::Disconnected,
            },
        ];

        let sorted = sort_bluetooth_devices(raw);
        assert_eq!(sorted.len(), 2);
        assert_eq!(sorted[0].name, "AirPods Pro");
        assert_eq!(sorted[0].state, BtConnState::Connected);
        assert_eq!(sorted[1].name, "Magic Keyboard");
    }

    #[test]
    fn maps_bluetooth_major_device_classes_and_signal_bars_cleanly() {
        let en = Catalog::for_locale("en_US.UTF-8");
        assert_eq!(bt_device_class_label(1, &en), "Computer");
        assert_eq!(bt_device_class_label(2, &en), "Phone");
        assert_eq!(bt_device_class_label(4, &en), "Audio");
        assert_eq!(bt_device_class_label(5, &en), "Input Device");
        assert_eq!(bt_device_class_label(99, &en), "Bluetooth Device");

        assert_eq!(wifi_signal_bars_for(0), 0);
        assert_eq!(wifi_signal_bars_for(20), 1);
        assert_eq!(wifi_signal_bars_for(50), 2);
        assert_eq!(wifi_signal_bars_for(74), 3);
        assert_eq!(wifi_signal_bars_for(80), 3);
        assert_eq!(wifi_signal_bars_for(92), 4);
        assert_eq!(wifi_signal_bars_for(100), 4);
    }

    #[test]
    fn scan_progress_curve_advances_smoothly_and_stays_bounded() {
        let p0 = scan_progress_fraction(0.0, 5.0);
        let p1 = scan_progress_fraction(1.5, 5.0);
        let p2 = scan_progress_fraction(4.5, 5.0);
        let p_long = scan_progress_fraction(30.0, 5.0);
        assert!(p0 >= 0.05 && p0 < p1 && p1 < p2 && p2 <= 0.94);
        assert!((0.85..=0.94).contains(&p_long));
        assert!((0.0..=1.0).contains(&scan_progress_fraction(f32::NAN, 5.0)));
        assert!((0.0..=1.0).contains(&scan_progress_fraction(-2.0, 0.0)));
    }

    #[test]
    fn sorts_audio_outputs_active_first_and_hides_null_when_real_devices_exist() {
        let outputs = sort_audio_outputs(vec![
            AudioOutputDevice {
                addon: 1,
                flavor_id: 0,
                name: "Null Audio".into(),
                active: false,
            },
            AudioOutputDevice {
                addon: 2,
                flavor_id: 1,
                name: "USB DAC".into(),
                active: false,
            },
            AudioOutputDevice {
                addon: 2,
                flavor_id: 0,
                name: "HD Audio".into(),
                active: true,
            },
            AudioOutputDevice {
                addon: 2,
                flavor_id: 0,
                name: "HD Audio".into(),
                active: false,
            },
        ]);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].name, "HD Audio");
        assert!(outputs[0].active);
        assert_eq!(outputs[1].name, "USB DAC");

        // Falls back to Null Audio when no hardware output exists
        let only_null = sort_audio_outputs(vec![AudioOutputDevice {
            addon: 1,
            flavor_id: 0,
            name: "Null Audio".into(),
            active: true,
        }]);
        assert_eq!(only_null.len(), 1);
        assert_eq!(only_null[0].name, "Null Audio");

        assert_eq!(wifi_auth_mode_label(0), "Open");
        assert_eq!(wifi_auth_mode_label(1), "WEP");
        assert_eq!(wifi_auth_mode_label(2), "WPA");
        assert_eq!(wifi_auth_mode_label(3), "WPA2");
    }
}
