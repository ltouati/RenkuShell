// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure live system status snapshot powering Control Center and the
//! Notification Center status strip.

#![forbid(unsafe_code)]

use crate::i18n::Catalog;

/// Real hardware type of the primary network interface (from Haiku's
/// `BNetworkDevice::IsWireless()` / `IsEthernet()`, never guessed from path).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkKind {
    #[default]
    Unknown,
    Ethernet,
    Wifi,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemStatus {
    pub network_kind: NetworkKind,
    pub wifi_connected: bool,
    pub wifi_label: String,
    pub wifi_ssid: String,
    pub wifi_signal: Option<u8>,
    pub wifi_mac: String,
    pub ipv4: String,
    pub bluetooth_running: bool,
    pub brightness: f32,
    pub brightness_supported: bool,
    pub night_shift_enabled: bool,
    pub night_shift_kelvin: u32,
    pub volume: f32,
    pub muted: bool,
    pub audio_available: bool,
    pub audio_device: String,
    pub battery_present: bool,
    pub battery_percent: u8,
    pub battery_charging: bool,
    pub battery_capacity: u32,
    pub battery_full_charge: u32,
    pub battery_design_capacity: u32,
    pub battery_rate: u32,
    pub battery_voltage_mv: u32,
    pub battery_power_unit: u32,
    pub keep_awake: bool,
    pub appearance_mode: u8, // 0 = Light, 1 = Dark, 2 = Auto
    pub display_width: u32,
    pub display_height: u32,
    pub display_refresh_hz: u32,
    pub media_player_running: bool,
    pub media_playing: bool,
    pub media_title: String,
    pub media_author: String,
    pub media_album: String,
    pub media_uri: String,
    pub media_position_us: i64,
    pub media_duration_us: i64,
    pub dnd_enabled: bool,
    pub dnd_until: i64,
    pub dark_mode: bool,
}

impl Default for SystemStatus {
    fn default() -> Self {
        Self {
            network_kind: NetworkKind::Unknown,
            wifi_connected: false,
            wifi_label: String::new(),
            wifi_ssid: String::new(),
            wifi_signal: None,
            wifi_mac: String::new(),
            ipv4: String::new(),
            bluetooth_running: false,
            brightness: 0.75,
            brightness_supported: false,
            night_shift_enabled: false,
            night_shift_kelvin: 3800,
            volume: 0.65,
            muted: false,
            audio_available: false,
            audio_device: String::new(),
            battery_present: false,
            battery_percent: 100,
            battery_charging: false,
            battery_capacity: 0,
            battery_full_charge: 0,
            battery_design_capacity: 0,
            battery_rate: 0,
            battery_voltage_mv: 0,
            battery_power_unit: 0,
            keep_awake: false,
            appearance_mode: 0,
            display_width: 0,
            display_height: 0,
            display_refresh_hz: 0,
            media_player_running: false,
            media_playing: false,
            media_title: String::new(),
            media_author: String::new(),
            media_album: String::new(),
            media_uri: String::new(),
            media_position_us: 0,
            media_duration_us: 0,
            dnd_enabled: false,
            dnd_until: 0,
            dark_mode: false,
        }
    }
}

fn clean_media_field(raw: &str) -> Option<&str> {
    let t = raw.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("<untitled>")
        || t.eq_ignore_ascii_case("<unknown>")
        || t.eq_ignore_ascii_case("MediaPlayer")
        || t.eq_ignore_ascii_case("Media Player")
    {
        None
    } else {
        Some(t)
    }
}

impl SystemStatus {
    /// Primary bold title for the Now Playing card: real track title, else
    /// file leaf from URI, else localized "Now Playing".
    pub fn media_display_name(&self, catalog: &Catalog) -> String {
        if let Some(title) = clean_media_field(&self.media_title) {
            return title.to_string();
        }
        if let Some(path) = crate::media_thumb::parse_file_uri(&self.media_uri)
            && let Some(leaf) = path.file_name().and_then(|n| n.to_str())
            && !leaf.is_empty()
        {
            return leaf.to_string();
        }
        catalog.tr("Now Playing").to_string()
    }

    /// Friendly secondary subtitle for the Now Playing card: Author / Album
    /// when embedded, else localized "Media Player".
    pub fn media_subtitle(&self, catalog: &Catalog) -> String {
        match (
            clean_media_field(&self.media_author),
            clean_media_field(&self.media_album),
        ) {
            (Some(a), Some(b)) => format!("{a} · {b}"),
            (Some(a), None) => a.to_string(),
            (None, Some(b)) => b.to_string(),
            (None, None) => catalog.tr("Media Player").to_string(),
        }
    }
    /// Real interface title (`Wi-Fi`, `Ethernet`, or `Network` fallback).
    pub fn network_title(&self, catalog: &Catalog) -> String {
        match self.network_kind {
            NetworkKind::Wifi => catalog.tr("Wi-Fi").to_string(),
            NetworkKind::Ethernet => catalog.tr("Ethernet").to_string(),
            NetworkKind::Unknown => catalog.tr("Network").to_string(),
        }
    }

    /// Human-friendly network subtitle: active Wi-Fi SSID when wireless,
    /// localized "Connected" for Ethernet, or "Offline" when disconnected.
    pub fn network_subtitle(&self, catalog: &Catalog) -> String {
        if !self.wifi_connected {
            return catalog.tr("Offline").to_string();
        }
        match self.network_kind {
            NetworkKind::Wifi => {
                let ssid = self.wifi_ssid.trim();
                if !ssid.is_empty() {
                    ssid.to_string()
                } else {
                    catalog.tr("Connected").to_string()
                }
            }
            NetworkKind::Ethernet => catalog.tr("Connected").to_string(),
            NetworkKind::Unknown => human_network_label(&self.wifi_label, &self.ipv4, catalog),
        }
    }

    /// Clamped Wi-Fi signal strength percentage (`0..=100`) when connected on
    /// a wireless interface with signal telemetry available.
    pub fn wifi_signal_percent(&self) -> Option<u8> {
        if self.network_kind == NetworkKind::Wifi && self.wifi_connected {
            self.wifi_signal.map(|s| s.min(100))
        } else {
            None
        }
    }

    /// Discrete `0..=3` signal-strength level for the Wi-Fi icon arcs.
    pub fn wifi_signal_bars(&self) -> u8 {
        self.wifi_signal_percent()
            .map(crate::devices::wifi_signal_bars_for)
            .unwrap_or(0)
    }

    /// Human-friendly audio output subtitle that hides raw device paths.
    pub fn audio_subtitle(&self, catalog: &Catalog) -> String {
        if self.muted {
            return catalog.tr("Muted").to_string();
        }
        human_audio_label(&self.audio_device, catalog)
    }

    /// Human-readable one-line status strip for Notification Center.
    pub fn summary_line(&self, catalog: &Catalog) -> String {
        let mut parts = vec!["RenkuOS".to_string()];
        if self.battery_present {
            let suffix = if self.battery_charging {
                format!(" ({})", catalog.tr("Charging"))
            } else {
                String::new()
            };
            parts.push(format!(
                "{} {}%{}",
                catalog.tr("Battery"),
                self.battery_percent.min(100),
                suffix
            ));
        }
        let net_sub = self.network_subtitle(catalog);
        if let Some(sig) = self.wifi_signal_percent() {
            parts.push(format!("{net_sub} ({sig}%)"));
        } else {
            parts.push(net_sub);
        }
        parts.join(" · ")
    }

    pub fn brightness_percent(&self) -> u8 {
        (self.brightness.clamp(0.0, 1.0) * 100.0).round() as u8
    }

    pub fn volume_percent(&self) -> u8 {
        if self.muted {
            0
        } else {
            (self.volume.clamp(0.0, 1.0) * 100.0).round() as u8
        }
    }
}

/// Formats today's local date header naturally for the active locale using the
/// OS local clock (falling back to UTC civil calculation on non-Haiku hosts).
pub fn format_today_header(catalog: &Catalog) -> String {
    let dt = crate::bridge::current_local_datetime();
    format_date_parts(dt.wday % 7, (dt.month as usize).saturating_sub(1), dt.day as i32, catalog)
}

/// Pure locale-aware calendar date formatter (`wday`: 0=Sunday..6=Saturday,
/// `mon`: 0=January..11=December).
pub fn format_date_parts(wday: usize, mon: usize, mday: i32, catalog: &Catalog) -> String {
    let weekdays = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let wd = catalog.tr(weekdays.get(wday).copied().unwrap_or("Today"));
    let mo = catalog.tr(months.get(mon).copied().unwrap_or(""));
    match catalog.lang() {
        "fr" => format!("{wd} {mday} {mo}"),
        "de" => format!("{wd}, {mday}. {mo}"),
        "es" => format!("{wd}, {mday} de {mo}"),
        "ja" => format!("{mo}{mday}日 ({wd})"),
        _ => format!("{wd}, {mo} {mday}"),
    }
}

/// Linearly blends two 24-bit `0xRRGGBB` colors (`t = 0.0` returns `fg`,
/// `t = 1.0` returns `bg`).
pub fn blend_rgb(fg: u32, bg: u32, t: f32) -> u32 {
    let ch = |a: u32, b: u32, shift: u32| -> u32 {
        let fa = ((a >> shift) & 0xff) as f32;
        let fb = ((b >> shift) & 0xff) as f32;
        (fa + (fb - fa) * t).round().clamp(0.0, 255.0) as u32
    };
    (ch(fg, bg, 16) << 16) | (ch(fg, bg, 8) << 8) | ch(fg, bg, 0)
}

/// Returns either white (`0xffffff`) or black (`0x000000`), whichever achieves
/// higher WCAG contrast against `bg`.
pub fn contrast_on(bg: u32) -> u32 {
    if renku_kit::wcag_contrast_ratio(0xffffff, bg)
        >= renku_kit::wcag_contrast_ratio(0x000000, bg)
    {
        0xffffff
    } else {
        0x000000
    }
}

/// Darkens a light system highlight color just enough so white icons/labels
/// drawn on top of active Control Center badges/tiles always achieve WCAG AA
/// contrast (`>= 4.5:1`), while preserving already-strong accents untouched.
pub fn ensure_white_text_accent(accent: u32) -> u32 {
    if renku_kit::wcag_contrast_ratio(0xffffff, accent) >= 4.5 {
        return accent;
    }
    let r = ((accent >> 16) & 0xff) as f32;
    let g = ((accent >> 8) & 0xff) as f32;
    let b = (accent & 0xff) as f32;
    for step in 1..=20 {
        let scale = 1.0 - (step as f32 * 0.045);
        let nr = (r * scale).round().clamp(0.0, 255.0) as u32;
        let ng = (g * scale).round().clamp(0.0, 255.0) as u32;
        let nb = (b * scale).round().clamp(0.0, 255.0) as u32;
        let cand = (nr << 16) | (ng << 8) | nb;
        if renku_kit::wcag_contrast_ratio(0xffffff, cand) >= 4.5 {
            return cand;
        }
    }
    0x336698
}

pub fn human_network_label(raw_ifname: &str, ipv4: &str, catalog: &Catalog) -> String {
    let trimmed = raw_ifname.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("wifi")
        || lower.contains("wlan")
        || lower.contains("iwl")
        || lower.contains("atheros")
        || lower.contains("broadcom")
        || lower.contains("ralink")
        || lower.contains("air")
    {
        return catalog.tr("Wi-Fi").to_string();
    }
    if trimmed.contains('/') || lower.starts_with("virtio") || lower.starts_with("ipro") {
        return catalog.tr("Ethernet").to_string();
    }
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if !ipv4.trim().is_empty() {
        return catalog.tr("Connected").to_string();
    }
    catalog.tr("Connected").to_string()
}

pub fn human_audio_label(raw_device: &str, catalog: &Catalog) -> String {
    let trimmed = raw_device.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || lower == "null audio"
        || lower == "audio output"
        || lower == "hd audio"
        || lower == "hda"
        || lower.starts_with("intel hd")
        || lower.contains("multi_audio")
    {
        return catalog.tr("System Audio").to_string();
    }
    trimmed.to_string()
}

/// The 5 official RenkuOS WCAG 2.1 AA accent presets (matches `AppearanceTheme.h`).
pub const RENKU_ACCENT_PRESETS: [(&str, u32); 5] = [
    ("Renku Blue", 0x336698),
    ("Amber", 0x9a5b00),
    ("Forest", 0x2d6e42),
    ("Graphite", 0x525c66),
    ("Plum", 0x734691),
];

/// Converts Night Shift color temperature (`2000K..=6500K`) to a normalized
/// `[0.0..=1.0]` slider value where `0.0` is coolest (`6500K`) and `1.0` is
/// warmest (`2000K`).
pub fn kelvin_to_slider(kelvin: u32) -> f32 {
    let k = kelvin.clamp(2000, 6500);
    ((6500 - k) as f32 / 4500.0).clamp(0.0, 1.0)
}

/// Converts a normalized `[0.0..=1.0]` warmth slider value into a `2000K..=6500K`
/// color temperature rounded to the nearest 50K.
pub fn slider_to_kelvin(value: f32) -> u32 {
    let v = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let raw = 6500.0 - v * 4500.0;
    let stepped = ((raw / 50.0).round() as u32) * 50;
    stepped.clamp(2000, 6500)
}

/// Computes battery health percentage (`last_full_charge / design_capacity`).
pub fn battery_health_percent(full_charge: u32, design_capacity: u32) -> Option<u8> {
    if full_charge == 0
        || design_capacity == 0
        || full_charge == u32::MAX
        || design_capacity == u32::MAX
    {
        return None;
    }
    let pct = ((full_charge as u64) * 100 + (design_capacity as u64) / 2)
        / (design_capacity as u64);
    Some(pct.min(100) as u8)
}

/// Computes live power draw / charge rate in Watts from ACPI battery telemetry.
pub fn battery_power_watts(rate: u32, voltage_mv: u32, power_unit: u32) -> Option<f32> {
    if rate == 0 || rate == u32::MAX {
        return None;
    }
    let watts = if power_unit == 0 {
        (rate as f32) / 1000.0
    } else {
        if voltage_mv == 0 || voltage_mv == u32::MAX {
            return None;
        }
        ((rate as f64) * (voltage_mv as f64) / 1_000_000.0) as f32
    };
    if watts.is_finite() && watts > 0.05 && watts < 250.0 {
        Some(watts)
    } else {
        None
    }
}

/// Estimates remaining battery time in minutes (to empty when discharging, to
/// full when charging), capped cleanly at 24h.
pub fn battery_time_remaining_mins(
    capacity: u32,
    full_charge: u32,
    rate: u32,
    charging: bool,
) -> Option<u32> {
    if rate == 0
        || rate == u32::MAX
        || capacity == u32::MAX
        || full_charge == 0
        || full_charge == u32::MAX
    {
        return None;
    }
    let rem_cap = if charging {
        full_charge.saturating_sub(capacity)
    } else {
        capacity
    };
    if rem_cap == 0 {
        return Some(0);
    }
    let mins = ((rem_cap as u64) * 60) / (rate as u64);
    if mins > 24 * 60 {
        None
    } else {
        Some(mins as u32)
    }
}

/// Formats a minute count cleanly as `"45m"` or `"3h 42m"`.
pub fn format_duration_hm(mins: u32) -> String {
    let h = mins / 60;
    let m = mins % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

/// Formats a microsecond media duration/position into `M:SS` or `H:MM:SS`.
pub fn format_media_time(us: i64) -> String {
    let total_secs = (us.max(0) / 1_000_000) as u64;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Computes normalized `[0.0..=1.0]` media playback progress, or `None` when
/// total duration is unavailable (`<= 0`).
pub fn media_progress_fraction(position_us: i64, duration_us: i64) -> Option<f32> {
    if duration_us <= 0 {
        return None;
    }
    let frac = (position_us.max(0) as f64 / duration_us as f64).clamp(0.0, 1.0);
    Some(frac as f32)
}

pub fn current_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Selects `(fg_rgb, use_active_style)` during tile background animations.
///
/// - In Light Mode (`!is_dark`), keeps `inactive_fg` while the animated
///   background is still light and switches to `active_fg` once contrast reaches
///   `>= 3.5:1` (preventing white-on-light flashes with only 2 discrete sprite
///   colors -> zero icon-cache churn).
/// - In Dark Mode (`is_dark`), both inactive and active surfaces are already
///   dark, so `use_active_style` follows `active` directly, preserving theme
///   `panel_text`, `muted` chevrons, and inactive `card_bg`/`circle_off` backing.
pub fn animated_tile_fg(
    bg_rgb: u32,
    is_dark: bool,
    active: bool,
    inactive_fg: u32,
    active_fg: u32,
) -> (u32, bool) {
    let use_active = if is_dark {
        active
    } else {
        let inactive_ratio = renku_kit::wcag_contrast_ratio(inactive_fg, bg_rgb);
        let active_ratio = renku_kit::wcag_contrast_ratio(active_fg, bg_rgb);
        active_ratio >= 3.5 || active_ratio > inactive_ratio
    };
    (if use_active { active_fg } else { inactive_fg }, use_active)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_line_includes_battery_charging_and_network_cleanly() {
        let cat = Catalog::for_locale("en_US.UTF-8");
        let st = SystemStatus {
            wifi_connected: true,
            wifi_label: "Home Wi-Fi".into(),
            battery_present: true,
            battery_percent: 92,
            battery_charging: true,
            ..SystemStatus::default()
        };
        assert_eq!(
            st.summary_line(&cat),
            "RenkuOS · Battery 92% (Charging) · Home Wi-Fi"
        );
    }

    #[test]
    fn percentages_clamp_and_respect_mute() {
        let mut st = SystemStatus {
            brightness: 1.5,
            volume: 0.72,
            muted: false,
            ..SystemStatus::default()
        };
        assert_eq!(st.brightness_percent(), 100);
        assert_eq!(st.volume_percent(), 72);
        st.muted = true;
        assert_eq!(st.volume_percent(), 0);
    }

    #[test]
    fn sanitizes_raw_kernel_network_and_audio_paths() {
        let en = Catalog::for_locale("en_US.UTF-8");
        assert_eq!(human_network_label("virtio/0", "10.0.2.15", &en), "Ethernet");
        assert_eq!(human_network_label("ipro1000/0", "192.168.1.5", &en), "Ethernet");
        assert_eq!(human_network_label("iprowifi4965/0", "192.168.1.9", &en), "Wi-Fi");
        assert_eq!(human_network_label("Office-5G", "10.0.0.2", &en), "Office-5G");
        assert_eq!(human_audio_label("/dev/audio/hmulti/hda/0", &en), "System Audio");
        assert_eq!(human_audio_label("Null Audio", &en), "System Audio");
        assert_eq!(human_audio_label("HD Audio", &en), "System Audio");
        assert_eq!(human_audio_label("USB Headphones", &en), "USB Headphones");
    }

    #[test]
    fn formats_dates_naturally_across_locales() {
        let en = Catalog::for_locale("en_US.UTF-8");
        let fr = Catalog::for_locale("fr_FR.UTF-8");
        let de = Catalog::for_locale("de_DE.UTF-8");
        let es = Catalog::for_locale("es_ES.UTF-8");
        let ja = Catalog::for_locale("ja_JP.UTF-8");
        // Saturday (6), December (11), 26
        assert_eq!(format_date_parts(6, 11, 26, &en), "Saturday, December 26");
        assert_eq!(format_date_parts(6, 11, 26, &fr), "Samedi 26 décembre");
        assert_eq!(format_date_parts(6, 11, 26, &de), "Samstag, 26. Dezember");
        assert_eq!(format_date_parts(6, 11, 26, &es), "Sábado, 26 de diciembre");
        assert_eq!(format_date_parts(6, 11, 26, &ja), "12月26日 (土曜日)");
    }

    #[test]
    fn ensure_white_text_accent_guarantees_wcag_aa_contrast() {
        // Haiku Light B_CONTROL_HIGHLIGHT_COLOR (#6699CC) fails 4.5:1 with white
        let adjusted = ensure_white_text_accent(0x6699cc);
        let ratio = renku_kit::wcag_contrast_ratio(0xffffff, adjusted);
        assert!(
            ratio >= 4.5,
            "expected WCAG AA >= 4.5:1 on adjusted accent #{adjusted:06x}, got {ratio:.2}"
        );
        // Already-strong RenkuOS steel blue (#336698) is preserved untouched
        assert_eq!(ensure_white_text_accent(0x336698), 0x336698);
    }

    #[test]
    fn media_name_and_subtitle_sanitize_placeholders_and_show_live_metadata() {
        let fr = Catalog::for_locale("fr_FR.UTF-8");
        let mut st = SystemStatus::default();
        assert_eq!(st.media_display_name(&fr), "Lecture en cours");
        assert_eq!(st.media_subtitle(&fr), "Lecteur multimédia");

        st.media_title = "<untitled>".to_string();
        st.media_author = "<unknown>".to_string();
        st.media_uri = "file:///boot/home/Desktop/QuickLook%20Test/30_video_cockatoo.mp4".to_string();
        assert_eq!(st.media_display_name(&fr), "30_video_cockatoo.mp4");
        assert_eq!(st.media_subtitle(&fr), "Lecteur multimédia");

        st.media_title = "Cockatoo Flight".to_string();
        st.media_author = "Nature Lab".to_string();
        st.media_album = "4K Demos".to_string();
        assert_eq!(st.media_display_name(&fr), "Cockatoo Flight");
        assert_eq!(st.media_subtitle(&fr), "Nature Lab · 4K Demos");
    }

    #[test]
    fn reports_real_network_interface_wifi_ssid_and_signal_strength() {
        let en = Catalog::for_locale("en_US.UTF-8");
        let fr = Catalog::for_locale("fr_FR.UTF-8");

        // Connected Wi-Fi (b43ac/0) at 74% -> 3/4 bars (outer arc greyed out)
        let wifi = SystemStatus {
            network_kind: NetworkKind::Wifi,
            wifi_connected: true,
            wifi_label: "b43ac/0".into(),
            wifi_ssid: "WIFI_DES_TOUATI".into(),
            wifi_signal: Some(74),
            ipv4: "192.168.86.33".into(),
            ..SystemStatus::default()
        };
        assert_eq!(wifi.network_title(&en), "Wi-Fi");
        assert_eq!(wifi.network_subtitle(&en), "WIFI_DES_TOUATI");
        assert_eq!(wifi.wifi_signal_percent(), Some(74));
        assert_eq!(wifi.wifi_signal_bars(), 3);
        assert_eq!(
            wifi.summary_line(&en),
            "RenkuOS · WIFI_DES_TOUATI (74%)"
        );

        // Weak, medium, strong, and full 4/4 Wi-Fi signal bar thresholds
        let mut weak = wifi.clone();
        weak.wifi_signal = Some(22);
        assert_eq!(weak.wifi_signal_bars(), 1);
        weak.wifi_signal = Some(50);
        assert_eq!(weak.wifi_signal_bars(), 2);
        weak.wifi_signal = Some(80);
        assert_eq!(weak.wifi_signal_bars(), 3);
        weak.wifi_signal = Some(130);
        assert_eq!(weak.wifi_signal_percent(), Some(100));
        assert_eq!(weak.wifi_signal_bars(), 4);

        // Disconnected Wi-Fi still identifies real hardware as Wi-Fi + Offline
        let wifi_off = SystemStatus {
            network_kind: NetworkKind::Wifi,
            wifi_connected: false,
            ..SystemStatus::default()
        };
        assert_eq!(wifi_off.network_title(&fr), "Wi-Fi");
        assert_eq!(wifi_off.network_subtitle(&fr), "Hors ligne");
        assert_eq!(wifi_off.wifi_signal_percent(), None);
        assert_eq!(wifi_off.wifi_signal_bars(), 0);

        // Connected wired Ethernet shows Ethernet title + Connected subtitle
        let eth = SystemStatus {
            network_kind: NetworkKind::Ethernet,
            wifi_connected: true,
            wifi_label: "virtio/0".into(),
            ipv4: "10.0.2.15".into(),
            ..SystemStatus::default()
        };
        assert_eq!(eth.network_title(&en), "Ethernet");
        assert_eq!(eth.network_subtitle(&en), "Connected");
        assert_eq!(eth.network_subtitle(&fr), "Connecté");
        assert_eq!(eth.wifi_signal_percent(), None);
    }

    #[test]
    fn formats_media_timestamps_and_clamps_playback_progress() {
        assert_eq!(format_media_time(-500), "0:00");
        assert_eq!(format_media_time(0), "0:00");
        assert_eq!(format_media_time(5_000_000), "0:05");
        assert_eq!(format_media_time(84_000_000), "1:24");
        assert_eq!(format_media_time(3_735_000_000), "1:02:15");

        assert_eq!(media_progress_fraction(10_000, 0), None);
        assert_eq!(media_progress_fraction(10_000, -1), None);
        assert!((media_progress_fraction(50_000_000, 200_000_000).unwrap() - 0.25).abs() < 1e-4);
        assert_eq!(media_progress_fraction(-10, 100), Some(0.0));
        assert_eq!(media_progress_fraction(500, 100), Some(1.0));
    }

    #[test]
    fn maps_night_shift_kelvin_and_acpi_battery_telemetry_cleanly() {
        assert!((kelvin_to_slider(6500) - 0.0).abs() < 1e-4);
        assert!((kelvin_to_slider(2000) - 1.0).abs() < 1e-4);
        assert_eq!(slider_to_kelvin(0.0), 6500);
        assert_eq!(slider_to_kelvin(1.0), 2000);
        assert_eq!(slider_to_kelvin(kelvin_to_slider(3800)), 3800);

        assert_eq!(battery_health_percent(4800, 5000), Some(96));
        assert_eq!(battery_health_percent(5200, 5000), Some(100));
        assert_eq!(battery_health_percent(0, 5000), None);
        assert_eq!(battery_health_percent(0xffff_ffff, 5000), None);

        // power_unit == 0 -> mW
        let w_mw = battery_power_watts(12_500, 11_400, 0).unwrap();
        assert!((w_mw - 12.5).abs() < 0.05);
        // power_unit == 1 -> mA * mV / 1e6
        let w_ma = battery_power_watts(1_000, 12_000, 1).unwrap();
        assert!((w_ma - 12.0).abs() < 0.05);
        assert_eq!(battery_power_watts(0, 12_000, 1), None);

        // Discharging: 4000 / 2000 = 2h = 120m; Charging: (5000-4000) / 2000 = 30m
        assert_eq!(battery_time_remaining_mins(4000, 5000, 2000, false), Some(120));
        assert_eq!(battery_time_remaining_mins(4000, 5000, 2000, true), Some(30));
        assert_eq!(battery_time_remaining_mins(4000, 5000, 0, false), None);

        assert_eq!(format_duration_hm(45), "45m");
        assert_eq!(format_duration_hm(120), "2h 00m");
        assert_eq!(format_duration_hm(222), "3h 42m");
    }

    #[test]
    fn animated_tile_fg_prevents_light_flash_and_preserves_dark_mode_inactive_style() {
        let dark_fg = 0x1b1b1b;
        let light_fg = 0xffffff;
        // Light mode Night Shift toggle: stays dark while bg is light, switches to white on amber
        assert_eq!(animated_tile_fg(0xf4f4f4, false, true, dark_fg, light_fg), (dark_fg, false));
        assert_eq!(animated_tile_fg(0xe4c69a, false, true, dark_fg, light_fg), (dark_fg, false));
        assert_eq!(animated_tile_fg(0xb86b00, false, true, dark_fg, light_fg), (light_fg, true));
        // Every step along card_bg -> night_amber keeps >= 3.5:1 contrast
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let bg = blend_rgb(0xf4f4f4, 0xb86b00, t);
            let (fg, _) = animated_tile_fg(bg, false, true, dark_fg, light_fg);
            let ratio = renku_kit::wcag_contrast_ratio(fg, bg);
            assert!(
                ratio >= 3.5,
                "step {step} bg=#{bg:06x} fg=#{fg:06x} ratio={ratio:.2}"
            );
        }
        // Dark mode OFF tile: preserves theme panel_text and inactive flag (never misclassified as active)
        let dark_panel_text = 0xe8e8e8;
        assert_eq!(
            animated_tile_fg(0x353535, true, false, dark_panel_text, light_fg),
            (dark_panel_text, false)
        );
        assert_eq!(
            animated_tile_fg(0x336698, true, true, dark_panel_text, light_fg),
            (light_fg, true)
        );
    }
}
