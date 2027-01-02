// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{FocusHandle, RenderImage};
use renku_kit::{HaikuTheme, SliderState, TextInputState};
use renku_shell::bridge;
use renku_shell::devices::{AudioOutputDevice, BluetoothDeviceInfo, WifiNetwork};
use renku_shell::i18n::Catalog;
use renku_shell::layout::{ControlCenterLayout, DndPreset};
use renku_shell::plugins::ControlWidget;
use renku_shell::shell_anim::PaneNavState;
use renku_shell::status::SystemStatus;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub(crate) const BASE_POPOVER_WIDTH: f32 = 396.0;
pub(crate) const BASE_POPOVER_HEIGHT: f32 = 404.0;
pub(crate) const SLIDER_THUMB_DIAMETER: f32 = 18.0;
pub(crate) const MAX_WIFI_PASSWORD_BYTES: usize = 128;

/// Filters control characters from `text` and truncates cleanly on a UTF-8
/// character boundary so `current_bytes + returned.len() <= MAX_WIFI_PASSWORD_BYTES`.
pub(crate) fn cap_wifi_password_append(current_bytes: usize, text: &str) -> String {
    let mut rem_bytes = MAX_WIFI_PASSWORD_BYTES.saturating_sub(current_bytes);
    if rem_bytes == 0 {
        return String::new();
    }
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            continue;
        }
        let clen = ch.len_utf8();
        if clen > rem_bytes {
            break;
        }
        out.push(ch);
        rem_bytes -= clen;
    }
    out
}

/// Splits `text` at character index `cursor_chars` into `(before, after)`
/// display strings, masking characters with `•` when `reveal` is `false`.
pub(crate) fn split_wifi_password_for_caret(
    text: &str,
    cursor_chars: usize,
    reveal: bool,
) -> (String, String) {
    let total_chars = text.chars().count();
    let cursor = cursor_chars.min(total_chars);
    if reveal {
        let byte_idx = text
            .char_indices()
            .nth(cursor)
            .map(|(b, _)| b)
            .unwrap_or(text.len());
        (text[..byte_idx].to_string(), text[byte_idx..].to_string())
    } else {
        ("•".repeat(cursor), "•".repeat(total_chars - cursor))
    }
}

pub(crate) fn estimated_widgets_height(widget_count: usize, font_scale: f32) -> f32 {
    if widget_count == 0 {
        return 0.0;
    }
    let gap = (12.0 * font_scale).round();
    let compact_row_h = (45.0 * font_scale).round();
    let full_row_h = (54.0 * font_scale).round();
    let pairs = widget_count / 2;
    let odd = widget_count % 2;
    (pairs as f32) * (compact_row_h + gap) + (odd as f32) * (full_row_h + gap)
}

pub(crate) fn popover_dimensions_for_count(
    theme: &HaikuTheme,
    widget_count: usize,
    max_h: f32,
) -> (f32, f32, f32) {
    let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
    let w = (BASE_POPOVER_WIDTH * font_scale).round();
    let base_h = (BASE_POPOVER_HEIGHT * font_scale).round();
    let desired_h = base_h + estimated_widgets_height(widget_count, font_scale);
    let h = desired_h.min(max_h.max(base_h));
    (w, h, font_scale)
}

pub(crate) fn slider_track_metrics(popover_width: f32, font_scale: f32) -> (f32, f32) {
    let outer_pad = (12.0 * font_scale).round();
    let card_pad = (10.0 * font_scale).round();
    // Root border (1) + inner left bevel (1) + outer_pad + card border (1) + card_pad
    let track_left = 3.0 + outer_pad + card_pad;
    let right_inset = 2.0 + outer_pad + card_pad;
    let track_width = (popover_width - track_left - right_inset).max(120.0);
    (track_left, track_width)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActivePane {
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
pub(crate) struct PaneStyle {
    pub(crate) font_scale: f32,
    pub(crate) plain_font: f32,
    pub(crate) sub_font: f32,
    pub(crate) card_pad: f32,
    pub(crate) gap_sm: f32,
    pub(crate) gap_md: f32,
    pub(crate) circle_sm: f32,
    pub(crate) icon_sm: u32,
    pub(crate) panel_text: u32,
    pub(crate) muted: u32,
    pub(crate) card_bg: u32,
    pub(crate) card_border: u32,
    pub(crate) circle_off: u32,
    pub(crate) accent: u32,
    pub(crate) on_accent: u32,
    pub(crate) btn_bg: u32,
    pub(crate) btn_hover: u32,
    pub(crate) row_hover: u32,
}

pub(crate) struct ControlCenterConfig {
    pub(crate) dismiss_on_blur: bool,
    pub(crate) popover_width: f32,
    pub(crate) initial_pane: ActivePane,
    pub(crate) layout_path: Option<PathBuf>,
}

pub(crate) struct ControlCenterView {
    pub(crate) theme: HaikuTheme,
    pub(crate) catalog: Catalog,
    pub(crate) status: SystemStatus,
    pub(crate) pane_nav: PaneNavState<ActivePane>,
    pub(crate) wifi_networks: Vec<WifiNetwork>,
    pub(crate) wifi_scroll_offset: usize,
    pub(crate) wifi_scanning: bool,
    pub(crate) wifi_scan_started: Option<Instant>,
    pub(crate) wifi_connecting_ssid: Option<String>,
    pub(crate) wifi_password_ssid: Option<String>,
    pub(crate) wifi_password_input: TextInputState,
    pub(crate) wifi_password_reveal: bool,
    pub(crate) wifi_auth_error: Option<String>,
    pub(crate) wifi_gen: u64,
    pub(crate) bt_devices: Vec<BluetoothDeviceInfo>,
    pub(crate) bt_scanning: bool,
    pub(crate) bt_scan_started: Option<Instant>,
    pub(crate) bt_connecting_addr: Option<String>,
    pub(crate) bt_gen: u64,
    pub(crate) audio_outputs: Vec<AudioOutputDevice>,
    pub(crate) audio_gen: u64,
    pub(crate) scan_animating: bool,
    pub(crate) layout: ControlCenterLayout,
    pub(crate) layout_path: PathBuf,
    pub(crate) raw_saved_layout: Option<ControlCenterLayout>,
    pub(crate) active_dnd_preset: Option<(DndPreset, i64)>,
    pub(crate) custom_widgets: Vec<ControlWidget>,
    pub(crate) widget_sliders: HashMap<String, SliderState>,
    pub(crate) widget_action_gen: HashMap<String, u64>,
    pub(crate) appearance_gen: u64,
    pub(crate) stale_images: Vec<Arc<RenderImage>>,
    pub(crate) brightness_slider: SliderState,
    pub(crate) kelvin_slider: SliderState,
    pub(crate) volume_slider: SliderState,
    pub(crate) last_sent_brightness: f32,
    pub(crate) last_sent_kelvin: u32,
    pub(crate) last_sent_volume: f32,
    pub(crate) pending_brightness: Option<f32>,
    pub(crate) brightness_ipc_active: bool,
    pub(crate) pending_night_shift: Option<(bool, u32)>,
    pub(crate) night_shift_ipc_active: bool,
    pub(crate) pending_volume: Option<(f32, bool)>,
    pub(crate) volume_ipc_active: bool,
    pub(crate) pending_layout_save: Option<ControlCenterLayout>,
    pub(crate) layout_save_active: bool,
    pub(crate) media_thumb: Option<Arc<RenderImage>>,
    pub(crate) media_thumb_uri: String,
    pub(crate) media_synced_at: Instant,
    pub(crate) eq_animating: bool,
    pub(crate) eq_started_at: Instant,
    pub(crate) pane_sync_gen: u64,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) opened_at: Instant,
    pub(crate) dismiss_on_blur: bool,
    pub(crate) dismiss_slide: Option<renku_shell::shell_anim::DismissSlideCallback>,
    pub(crate) resize_popover: Option<std::rc::Rc<dyn Fn(f32)>>,
    pub(crate) popover_width: f32,
    pub(crate) popover_height: f32,
    #[cfg(test)]
    pub(crate) test_rects: std::rc::Rc<std::cell::RefCell<HashMap<String, gpui::Bounds<gpui::Pixels>>>>,
    #[cfg(test)]
    pub(crate) pause_live_sync: bool,
}

impl Drop for ControlCenterView {
    fn drop(&mut self) {
        self.wifi_password_input.zeroize_clear();
        bridge::system_watcher_stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimated_widgets_height_scales_cleanly_for_zero_even_and_odd_counts() {
        assert_eq!(estimated_widgets_height(0, 1.0), 0.0);
        assert_eq!(estimated_widgets_height(1, 1.0), 66.0);
        assert_eq!(estimated_widgets_height(2, 1.0), 57.0);
        assert_eq!(estimated_widgets_height(5, 1.0), 180.0);
        assert!(estimated_widgets_height(5, 1.5) > 250.0);
    }

    #[test]
    fn wifi_password_append_enforces_utf8_byte_budget() {
        // 'é' is 2 UTF-8 bytes; 64 of them = 128 bytes, 65th must not fit.
        let accented = "é".repeat(80);
        let capped = cap_wifi_password_append(0, &accented);
        assert_eq!(capped.len(), MAX_WIFI_PASSWORD_BYTES);
        assert_eq!(capped.chars().count(), 64);

        // 4-byte emoji with 3 bytes remaining must not overflow the byte budget.
        let rem = cap_wifi_password_append(MAX_WIFI_PASSWORD_BYTES - 3, "🚀a");
        assert!(rem.len() <= 3);
        assert_eq!(rem, "");

        // Control chars are stripped before counting bytes.
        assert_eq!(cap_wifi_password_append(0, "a\nb\rc\x07d"), "abcd");
    }

    #[test]
    fn split_wifi_password_for_caret_handles_ascii_utf8_and_bounds() {
        assert_eq!(
            split_wifi_password_for_caret("secret", 0, true),
            (String::new(), "secret".to_string())
        );
        assert_eq!(
            split_wifi_password_for_caret("secret", 3, true),
            ("sec".to_string(), "ret".to_string())
        );
        assert_eq!(
            split_wifi_password_for_caret("secret", 99, true),
            ("secret".to_string(), String::new())
        );
        assert_eq!(
            split_wifi_password_for_caret("café!", 3, true),
            ("caf".to_string(), "é!".to_string())
        );
        assert_eq!(
            split_wifi_password_for_caret("café!", 3, false),
            ("•••".to_string(), "••".to_string())
        );
    }
}
