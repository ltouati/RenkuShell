// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure Timed Do Not Disturb presets and Control Center module layout editor
//! state (pin, hide, reorder built-in modules & SDK widgets, persisted
//! atomically with `0600` permissions).

#![forbid(unsafe_code)]

use crate::i18n::Catalog;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Built-in Control Center module IDs in default visual order.
pub const BUILTIN_MODULES: [&str; 4] = ["connectivity", "display", "sound", "media"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DndPreset {
    Off,
    ForOneHour,
    UntilEvening,
    Indefinite,
}

/// Computes `(enabled, dnd_until_unix)` for a timed DND preset given current
/// UTC/local Unix timestamp `now_secs` and local wall-clock `(hour, minute)`.
pub fn compute_dnd_until(
    preset: DndPreset,
    now_secs: i64,
    local_hour: u8,
    local_min: u8,
) -> (bool, i64) {
    match preset {
        DndPreset::Off => (false, 0),
        DndPreset::Indefinite => (true, 0),
        DndPreset::ForOneHour => (true, now_secs.saturating_add(3600)),
        DndPreset::UntilEvening => {
            let cur_mins = i64::from(local_hour.min(23)) * 60 + i64::from(local_min.min(59));
            let target_mins = 19 * 60;
            let delta_mins = if cur_mins < target_mins {
                target_mins - cur_mins
            } else {
                24 * 60 - cur_mins + target_mins
            };
            (true, now_secs.saturating_add(delta_mins * 60))
        }
    }
}

/// Formats a concise human status label for DND (`"Off"`, `"On"`, `"54m left"`,
/// `"2h 15m left"`).
pub fn resolve_active_dnd_preset(
    dnd_enabled: bool,
    dnd_until: i64,
    now_secs: i64,
    local_hour: u8,
    local_min: u8,
    selected_hint: Option<(DndPreset, i64)>,
) -> Option<DndPreset> {
    if !dnd_enabled {
        return Some(DndPreset::Off);
    }
    if dnd_until <= 0 {
        return Some(DndPreset::Indefinite);
    }
    if dnd_until <= now_secs {
        return Some(DndPreset::Off);
    }
    if let Some((preset, saved_until)) = selected_hint
        && saved_until == dnd_until
        && matches!(preset, DndPreset::ForOneHour | DndPreset::UntilEvening)
    {
        return Some(preset);
    }
    let (_, evening_until) =
        compute_dnd_until(DndPreset::UntilEvening, now_secs, local_hour, local_min);
    if (dnd_until - evening_until).abs() <= 90 {
        return Some(DndPreset::UntilEvening);
    }
    if dnd_until.saturating_sub(now_secs) <= 3660 {
        return Some(DndPreset::ForOneHour);
    }
    None
}

/// Formats a concise human status label for DND (`"Off"`, `"On"`, `"54m left"`,
/// `"2h 15m left"`).
pub fn format_dnd_remaining(
    dnd: bool,
    dnd_until: i64,
    now_secs: i64,
    catalog: &Catalog,
) -> String {
    if !dnd {
        return catalog.tr("Off").to_string();
    }
    if dnd_until <= 0 {
        return catalog.tr("On").to_string();
    }
    let rem_secs = dnd_until.saturating_sub(now_secs);
    if rem_secs <= 0 {
        return catalog.tr("Off").to_string();
    }
    let rem_mins = (rem_secs.saturating_add(59) / 60).clamp(1, u32::MAX as i64) as u32;
    format!(
        "{} {}",
        crate::status::format_duration_hm(rem_mins),
        catalog.tr("left")
    )
}

/// Secondary helper SDK widgets hidden by default on fresh installs to keep
/// Control Center scannable (users can re-enable any of them in Customize).
pub const DEFAULT_HIDDEN_WIDGETS: &[&str] = &[
    "rsl-shell",
    "rsl-resources",
    "desktop-sharing-url",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlCenterLayout {
    pub order: Vec<String>,
    pub hidden: Vec<String>,
    pub has_saved_prefs: bool,
}

impl Default for ControlCenterLayout {
    fn default() -> Self {
        Self {
            order: BUILTIN_MODULES.iter().map(|s| (*s).to_string()).collect(),
            hidden: Vec::new(),
            has_saved_prefs: false,
        }
    }
}

impl ControlCenterLayout {
    pub fn reconcile_with(&mut self, widget_ids: &[String]) {
        let mut known: Vec<String> = BUILTIN_MODULES.iter().map(|s| (*s).to_string()).collect();
        for w in widget_ids {
            if !known.iter().any(|k| k == w) {
                known.push(w.clone());
            }
        }
        let mut deduped: Vec<String> = Vec::with_capacity(known.len());
        for item in &self.order {
            if known.iter().any(|k| k == item) && !deduped.iter().any(|d| d == item) {
                deduped.push(item.clone());
            }
        }
        for k in &known {
            if !deduped.iter().any(|d| d == k) {
                deduped.push(k.clone());
            }
        }
        self.order = deduped;
        self.hidden.retain(|h| known.iter().any(|k| k == h));
        if !self.has_saved_prefs {
            for &def_hidden in DEFAULT_HIDDEN_WIDGETS {
                if known.iter().any(|k| k == def_hidden)
                    && !self.hidden.iter().any(|h| h == def_hidden)
                {
                    self.hidden.push(def_hidden.to_string());
                }
            }
        }
        // Guarantee at least one visible module.
        if self.order.iter().all(|id| !self.is_visible(id)) {
            self.hidden.clear();
        }
    }

    pub fn is_visible(&self, id: &str) -> bool {
        !self.hidden.iter().any(|h| h == id)
    }

    pub fn toggle_visible(&mut self, id: &str) -> bool {
        self.has_saved_prefs = true;
        if let Some(pos) = self.hidden.iter().position(|h| h == id) {
            self.hidden.remove(pos);
            return true;
        }
        let visible_count = self.order.iter().filter(|m| self.is_visible(m)).count();
        if visible_count <= 1 {
            return false;
        }
        self.hidden.push(id.to_string());
        true
    }

    pub fn move_up(&mut self, id: &str) -> bool {
        let Some(idx) = self.order.iter().position(|m| m == id) else {
            return false;
        };
        if idx == 0 {
            return false;
        }
        self.has_saved_prefs = true;
        self.order.swap(idx - 1, idx);
        true
    }

    pub fn move_down(&mut self, id: &str) -> bool {
        let Some(idx) = self.order.iter().position(|m| m == id) else {
            return false;
        };
        if idx + 1 >= self.order.len() {
            return false;
        }
        self.has_saved_prefs = true;
        self.order.swap(idx, idx + 1);
        true
    }

    pub fn reset_defaults(&mut self, widget_ids: &[String]) {
        self.order = BUILTIN_MODULES.iter().map(|s| (*s).to_string()).collect();
        self.hidden.clear();
        self.has_saved_prefs = false;
        self.reconcile_with(widget_ids);
    }

    pub fn to_json(&self) -> String {
        let val = json!({
            "order": self.order,
            "hidden": self.hidden,
        });
        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn from_json(raw: &str) -> Self {
        let Ok(val) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let order: Vec<String> = val
            .get("order")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let hidden: Vec<String> = val
            .get("hidden")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if order.is_empty() && hidden.is_empty() {
            return Self::default();
        }
        Self {
            order,
            hidden,
            has_saved_prefs: true,
        }
    }

    pub fn default_path() -> PathBuf {
        #[cfg(target_os = "haiku")]
        {
            renku_kit::user_home_dir("/boot/home").join("config/settings/RenkuShell/layout.json")
        }
        #[cfg(not(target_os = "haiku"))]
        {
            if let Ok(home) = std::env::var("HOME")
                && !home.is_empty()
                && home.starts_with('/')
            {
                PathBuf::from(home).join(".config/RenkuShell/layout.json")
            } else {
                std::env::temp_dir()
                    .join(format!("renku-shell-{}", crate::bridge::current_euid()))
                    .join("layout.json")
            }
        }
    }

    /// Reads and parses the saved layout JSON without discarding unknown SDK
    /// widget IDs, so async startup can preserve custom widget ordering and
    /// hidden state until plugin discovery finishes.
    pub fn load_raw(path: &Path) -> Self {
        renku_kit::read_bounded_file_nofollow(path, 64 * 1024)
            .map(|s| Self::from_json(&s))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path, widget_ids: &[String]) -> Self {
        let mut layout = Self::load_raw(path);
        layout.reconcile_with(widget_ids);
        layout
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            renku_kit::create_private_dir_all(parent).map_err(std::io::Error::other)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let md = std::fs::symlink_metadata(parent)?;
                if !md.is_dir()
                    || md.file_type().is_symlink()
                    || md.uid() != crate::bridge::current_euid()
                    || (md.permissions().mode() & 0o077) != 0
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "layout settings directory is not private to current user",
                    ));
                }
            }
        }
        renku_kit::atomic_write_private(path, self.to_json().as_bytes())
            .map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_timed_dnd_deadlines_and_remaining_labels() {
        let en = Catalog::for_locale("en_US.UTF-8");
        assert_eq!(compute_dnd_until(DndPreset::Off, 10_000, 14, 0), (false, 0));
        assert_eq!(
            compute_dnd_until(DndPreset::Indefinite, 10_000, 14, 0),
            (true, 0)
        );
        assert_eq!(
            compute_dnd_until(DndPreset::ForOneHour, 10_000, 14, 0),
            (true, 13_600)
        );
        // At 14:30, 19:00 is 4h30m = 16200s away
        assert_eq!(
            compute_dnd_until(DndPreset::UntilEvening, 10_000, 14, 30),
            (true, 26_200)
        );
        // At 20:00 (past 19:00), next 19:00 is 23h = 82800s away
        assert_eq!(
            compute_dnd_until(DndPreset::UntilEvening, 10_000, 20, 0),
            (true, 92_800)
        );

        assert_eq!(format_dnd_remaining(false, 0, 1000, &en), "Off");
        assert_eq!(format_dnd_remaining(true, 0, 1000, &en), "On");
        assert_eq!(format_dnd_remaining(true, 4_240, 1000, &en), "54m left");
        assert_eq!(format_dnd_remaining(true, 9_100, 1000, &en), "2h 15m left");
        // Extreme timestamps must saturate cleanly without i64 overflow
        assert!(format_dnd_remaining(true, i64::MAX, 0, &en).ends_with("left"));
    }

    #[test]
    fn resolves_active_dnd_preset_for_timed_indefinite_off_and_expired_states() {
        assert_eq!(
            resolve_active_dnd_preset(false, 0, 10_000, 14, 0, None),
            Some(DndPreset::Off)
        );
        assert_eq!(
            resolve_active_dnd_preset(true, 0, 10_000, 14, 0, None),
            Some(DndPreset::Indefinite)
        );
        // Expired deadline resolves to Off
        assert_eq!(
            resolve_active_dnd_preset(true, 9_999, 10_000, 14, 0, None),
            Some(DndPreset::Off)
        );

        // Timed 1h inferred without hint (at 14:00, evening is 5h away)
        let (_, one_h_until) = compute_dnd_until(DndPreset::ForOneHour, 10_000, 14, 0);
        assert_eq!(
            resolve_active_dnd_preset(true, one_h_until, 10_000, 14, 0, None),
            Some(DndPreset::ForOneHour)
        );

        // Timed UntilEvening inferred without hint (at 14:30, 19:00 is 4h30m away)
        let (_, eve_until) = compute_dnd_until(DndPreset::UntilEvening, 10_000, 14, 30);
        assert_eq!(
            resolve_active_dnd_preset(true, eve_until, 10_030, 14, 30, None),
            Some(DndPreset::UntilEvening)
        );

        // At 18:00 (where 1h == 19:00), an explicit selection hint disambiguates cleanly
        let (_, at_18_until) = compute_dnd_until(DndPreset::ForOneHour, 10_000, 18, 0);
        assert_eq!(
            resolve_active_dnd_preset(
                true,
                at_18_until,
                10_000,
                18,
                0,
                Some((DndPreset::ForOneHour, at_18_until)),
            ),
            Some(DndPreset::ForOneHour)
        );
        assert_eq!(
            resolve_active_dnd_preset(
                true,
                at_18_until,
                10_000,
                18,
                0,
                Some((DndPreset::UntilEvening, at_18_until)),
            ),
            Some(DndPreset::UntilEvening)
        );
    }

    #[test]
    fn layout_reconciles_reorders_hides_and_roundtrips_json() {
        let widgets = vec!["sdk.vpn".to_string(), "sdk.cpu".to_string()];
        let mut layout = ControlCenterLayout::default();
        layout.reconcile_with(&widgets);
        assert_eq!(
            layout.order,
            vec!["connectivity", "display", "sound", "media", "sdk.vpn", "sdk.cpu"]
        );

        assert!(layout.move_up("media"));
        assert_eq!(layout.order[2], "media");
        assert_eq!(layout.order[3], "sound");
        assert!(!layout.move_up("connectivity"));

        assert!(layout.move_down("media"));
        assert_eq!(layout.order[3], "media");

        // Toggle hide and prevent hiding every last module
        assert!(layout.toggle_visible("media"));
        assert!(!layout.is_visible("media"));
        let serialized = layout.to_json();
        let mut parsed = ControlCenterLayout::from_json(&serialized);
        parsed.reconcile_with(&widgets);
        assert!(!parsed.is_visible("media"));

        for id in ["connectivity", "display", "sound", "sdk.vpn"] {
            assert!(parsed.toggle_visible(id));
        }
        // Last remaining visible module (`sdk.cpu`) cannot be hidden
        assert!(!parsed.toggle_visible("sdk.cpu"));
        assert!(parsed.is_visible("sdk.cpu"));

        parsed.reset_defaults(&widgets);
        assert!(parsed.hidden.is_empty());
        assert_eq!(parsed.order.len(), 6);
    }

    #[test]
    fn load_from_preserves_saved_sdk_widget_order_and_hidden_state() {
        let dir = std::env::temp_dir().join(format!(
            "renku-shell-layout-persist-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("layout.json");
        let widgets = vec!["sdk.vpn".to_string(), "sdk.cpu".to_string()];

        let mut saved = ControlCenterLayout::default();
        saved.reconcile_with(&widgets);
        // Move sdk.vpn above media and hide sdk.cpu
        assert!(saved.move_up("sdk.vpn"));
        assert!(saved.toggle_visible("sdk.cpu"));
        saved.save_to(&path).unwrap();

        let reloaded = ControlCenterLayout::load_from(&path, &widgets);
        assert_eq!(reloaded.order, saved.order);
        assert!(!reloaded.is_visible("sdk.cpu"));
        assert!(reloaded.is_visible("sdk.vpn"));

        // Simulate async widget startup (SH-H5): initial frame reconciles a clone
        // against &[], while preserving the raw saved layout until discovery completes.
        let mut raw_saved = ControlCenterLayout::load_raw(&path);
        let mut initial = raw_saved.clone();
        initial.reconcile_with(&[]);
        assert_eq!(initial.order.len(), BUILTIN_MODULES.len());

        raw_saved.reconcile_with(&widgets);
        assert_eq!(raw_saved.order, saved.order);
        assert!(!raw_saved.is_visible("sdk.cpu"));
        assert!(raw_saved.is_visible("sdk.vpn"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
