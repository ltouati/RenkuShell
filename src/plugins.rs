// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe, timeout-bounded runtime SDK host for **RenkuShell**:
//!
//! - **Control Center Widgets** discovered from:
//!   - `/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter`
//!   - `/boot/home/config/add-ons/RenkuShell/ControlCenter`
//!   - `/boot/system/add-ons/RenkuShell/ControlCenter`
//! - **Notification Customizer Plugins** discovered from:
//!   - `/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications`
//!   - `/boot/home/config/add-ons/RenkuShell/Notifications`
//!   - `/boot/system/add-ons/RenkuShell/Notifications`
//! - **Declarative Notification JSON Rules** discovered from:
//!   - `/boot/home/config/settings/RenkuShell/notifications.d/*.json`
//!   - `/boot/system/settings/RenkuShell/notifications.d/*.json`

#![forbid(unsafe_code)]

use crate::icons::ShellIcon;
use crate::notifications::{NotificationItem, NotificationKind};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
#[cfg(not(target_os = "haiku"))]
use std::process::{Command, Stdio};
#[cfg(not(target_os = "haiku"))]
use std::thread;
use std::time::Duration;
#[cfg(not(target_os = "haiku"))]
use std::time::Instant;

pub const CONTROL_CENTER_WIDGET_DIRS: &[&str] = &[
    "/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter",
    "/boot/home/config/add-ons/RenkuShell/ControlCenter",
    "/boot/system/add-ons/RenkuShell/ControlCenter",
];

pub const TODAY_WIDGET_DIRS: &[&str] = &[
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Today",
    "/boot/home/config/add-ons/RenkuShell/Today",
    "/boot/system/add-ons/RenkuShell/Today",
];

pub const NOTIFICATION_PLUGIN_DIRS: &[&str] = &[
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications",
    "/boot/home/config/add-ons/RenkuShell/Notifications",
    "/boot/system/add-ons/RenkuShell/Notifications",
];

pub const NOTIFICATION_RULES_DIRS: &[&str] = &[
    "/boot/home/config/settings/RenkuShell/notifications.d",
    "/boot/system/settings/RenkuShell/notifications.d",
];

pub const PRIVACY_PLUGIN_DIRS: &[&str] = &[
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Privacy",
    "/boot/home/config/add-ons/RenkuShell/Privacy",
    "/boot/system/add-ons/RenkuShell/Privacy",
];

pub const PLUGIN_RENDER_TIMEOUT: Duration = Duration::from_millis(1500);
pub const PLUGIN_ACTION_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PLUGINS_PER_SURFACE: usize = 16;
const MAX_STDOUT_BYTES: u64 = 64 * 1024;
const MAX_RULE_FILE_BYTES: u64 = 128 * 1024;

// ---------------------------------------------------------------------------
// Control Center Widgets
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlWidgetKind {
    Toggle,
    Action,
    Meter,
    Slider,
}

impl ControlWidgetKind {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "toggle" => Self::Toggle,
            "meter" | "status" => Self::Meter,
            "slider" => Self::Slider,
            _ => Self::Action,
        }
    }

    pub fn is_compact(self) -> bool {
        matches!(self, Self::Toggle | Self::Action)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetSurface {
    ControlCenter,
    Today,
    Both,
}

impl WidgetSurface {
    pub fn from_str_lossy(raw: &str, default_surface: Self) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "control_center" | "control-center" | "controlcenter" => Self::ControlCenter,
            "today" | "notification_center" | "notifications" => Self::Today,
            "both" | "all" => Self::Both,
            _ => default_surface,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlWidget {
    pub id: String,
    pub plugin_path: PathBuf,
    pub kind: ControlWidgetKind,
    pub surface: WidgetSurface,
    pub title: String,
    pub subtitle: String,
    pub icon: ShellIcon,
    pub active: bool,
    pub value: Option<f32>,
    pub value_label: Option<String>,
    pub accent_rgb: Option<u32>,
    pub order: i32,
}

/// Discovers safe executable plugins in `dirs`, capped at `MAX_PLUGINS_PER_SURFACE`.
pub fn discover_executables(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if found.len() >= MAX_PLUGINS_PER_SURFACE {
                return found;
            }
            if is_safe_executable(&path) {
                found.push(path);
            }
        }
    }
    found
}

/// Discovers declarative `.json` rule files in `dirs`.
pub fn discover_rule_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if found.len() >= MAX_PLUGINS_PER_SURFACE * 2 {
                return found;
            }
            if path.extension().and_then(|e| e.to_str()) == Some("json")
                && is_safe_regular_file(&path)
            {
                found.push(path);
            }
        }
    }
    found
}

pub fn is_trusted_dir(dir: &Path) -> bool {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return false;
    }
    let euid = crate::bridge::current_euid();
    let Ok(dir_meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !dir_meta.is_dir() || dir_meta.file_type().is_symlink() {
        return false;
    }
    let dir_uid = dir_meta.uid();
    if dir_uid != 0 && dir_uid != euid {
        return false;
    }
    // Plugin/rule directory itself must never be group- or world-writable.
    if (dir_meta.permissions().mode() & 0o022) != 0 {
        return false;
    }

    // Walk every ancestor up to root: no symlinks, owned by root or euid,
    // and never group/world-writable unless sticky (e.g., /tmp in host tests).
    let mut cur = dir.parent();
    while let Some(anc) = cur {
        if anc.as_os_str().is_empty() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(anc) else {
            return false;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return false;
        }
        let uid = meta.uid();
        if uid != 0 && uid != euid {
            return false;
        }
        let mode = meta.permissions().mode();
        if (mode & 0o022) != 0 && (mode & 0o1000) == 0 {
            return false;
        }
        cur = anc.parent();
    }
    true
}

fn is_safe_regular_file(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if !is_trusted_dir(parent) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return false;
    }
    let euid = crate::bridge::current_euid();
    if meta.uid() != 0 && meta.uid() != euid {
        return false;
    }
    // Reject group- or world-writable files to prevent local tamper escalation.
    (meta.permissions().mode() & 0o022) == 0
}

fn is_safe_executable(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if !is_trusted_dir(parent) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return false;
    }
    let euid = crate::bridge::current_euid();
    if meta.uid() != 0 && meta.uid() != euid {
        return false;
    }
    let mode = meta.permissions().mode();
    // Require executable bit, reject group/world-writable and SUID/SGID binaries.
    (mode & 0o111) != 0 && (mode & 0o022) == 0 && (mode & 0o6000) == 0
}

fn allowed_open_app_prefixes() -> Vec<String> {
    let home = renku_kit::user_home_dir("/boot/home");
    let user_apps = format!("{}/config/apps/", home.to_string_lossy().trim_end_matches('/'));
    vec![
        "/boot/system/apps/".to_string(),
        "/boot/system/preferences/".to_string(),
        "/boot/home/config/apps/".to_string(),
        user_apps,
    ]
}

fn path_in_allowed_prefixes(candidate: &str, prefixes: &[String]) -> bool {
    candidate == "/boot/system/Tracker"
        || prefixes
            .iter()
            .any(|prefix| candidate.starts_with(prefix.as_str()) && candidate.len() > prefix.len())
}

/// Validates that an `open_app` path from declarative JSON rules or plugin
/// output contains no traversal components, stays strictly within trusted
/// RenkuOS application/preference directories, and (whenever present on disk)
/// is a safe regular executable owned by root or the user.
pub fn is_allowed_open_app_path(raw: &str) -> bool {
    let prefixes = allowed_open_app_prefixes();
    is_allowed_open_app_path_in(raw, &prefixes, cfg!(target_os = "haiku"))
}

/// Execution-time fail-closed validator for `open_app`: requires the target to
/// exist as a regular, non-symlink, safe-permission executable inside the
/// trusted application directories.
pub fn is_safe_executable_open_app(raw: &str) -> bool {
    let prefixes = allowed_open_app_prefixes();
    is_allowed_open_app_path_in(raw, &prefixes, true)
}

fn is_allowed_open_app_path_in(
    raw: &str,
    allowed_prefixes: &[String],
    require_existing_exec: bool,
) -> bool {
    if raw.is_empty()
        || raw.len() > 512
        || raw.contains('\0')
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
        || !raw.starts_with('/')
    {
        return false;
    }
    let path = Path::new(raw);
    for comp in path.components() {
        if matches!(comp, Component::ParentDir | Component::CurDir) {
            return false;
        }
    }
    if !path_in_allowed_prefixes(raw, allowed_prefixes) {
        return false;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return false;
            }
            let euid = crate::bridge::current_euid();
            if meta.uid() != 0 && meta.uid() != euid {
                return false;
            }
            let mode = meta.permissions().mode();
            if (mode & 0o111) == 0 || (mode & 0o022) != 0 || (mode & 0o6000) != 0 {
                return false;
            }
            let Ok(canon) = fs::canonicalize(path) else {
                return false;
            };
            if !canon.parent().is_some_and(is_trusted_dir) {
                return false;
            }
            let Some(cs) = canon.to_str() else {
                return false;
            };
            path_in_allowed_prefixes(cs, allowed_prefixes)
        }
        Err(_) => !require_existing_exec,
    }
}

fn is_safe_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// Parses `#RRGGBB` into a 24-bit `0xRRGGBB` integer.
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

/// Truncates `raw` cleanly to at most `max_chars` characters, appending `'…'`
/// when shortened so strings never clip mid-word without an ellipsis.
pub fn truncate_with_ellipsis(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars - 1).collect();
    let clean = prefix.trim_end_matches([' ', '-', '·', ',', ':', '(']);
    format!("{clean}…")
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| {
            (c == ' ' || !c.is_control())
                && !matches!(
                    c,
                    '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    truncate_with_ellipsis(&cleaned, max_chars)
}

/// Parses a single widget JSON payload returned by `--render` or `--action`.
pub fn parse_widget_json(raw: &str, plugin_path: &Path) -> Option<ControlWidget> {
    parse_widget_json_with_surface(raw, plugin_path, WidgetSurface::ControlCenter)
}

/// Parses a single widget JSON payload, defaulting `"surface"` to
/// `default_surface` when omitted by the plugin.
pub fn parse_widget_json_with_surface(
    raw: &str,
    plugin_path: &Path,
    default_surface: WidgetSurface,
) -> Option<ControlWidget> {
    let val: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let obj = val.as_object()?;
    let title = sanitize_text(obj.get("title")?.as_str()?, 48);
    if title.is_empty() {
        return None;
    }
    let id = obj
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| sanitize_text(s, 48))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            plugin_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("widget")
                .to_string()
        });
    let kind = obj
        .get("kind")
        .and_then(|v| v.as_str())
        .map(ControlWidgetKind::from_str_lossy)
        .unwrap_or(ControlWidgetKind::Action);
    let surface = obj
        .get("surface")
        .and_then(|v| v.as_str())
        .map(|s| WidgetSurface::from_str_lossy(s, default_surface))
        .unwrap_or(default_surface);
    let subtitle = obj
        .get("subtitle")
        .and_then(|v| v.as_str())
        .map(|s| sanitize_text(s, 64))
        .unwrap_or_default();
    let icon = obj
        .get("icon")
        .and_then(|v| v.as_str())
        .map(ShellIcon::from_sdk_name)
        .unwrap_or(ShellIcon::Bolt);
    let active = obj.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
    let value = obj
        .get("value")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map(|v| (v as f32).clamp(0.0, 1.0));
    let value_label = obj
        .get("value_label")
        .and_then(|v| v.as_str())
        .map(|s| sanitize_text(s, 24))
        .filter(|s| !s.is_empty());
    let accent_rgb = obj
        .get("accent")
        .and_then(|v| v.as_str())
        .and_then(parse_hex_rgb);
    let order = obj
        .get("order")
        .and_then(|v| v.as_i64())
        .unwrap_or(100)
        .clamp(-10_000, 10_000) as i32;

    Some(ControlWidget {
        id,
        plugin_path: plugin_path.to_path_buf(),
        kind,
        surface,
        title,
        subtitle,
        icon,
        active,
        value,
        value_label,
        accent_rgb,
        order,
    })
}

fn sort_widgets(widgets: &mut [ControlWidget]) {
    widgets.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| {
                a.title
                    .to_ascii_lowercase()
                    .cmp(&b.title.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub fn resolved_cc_widget_dirs() -> Vec<PathBuf> {
    let home = renku_kit::user_home_dir("/boot/home");
    vec![
        home.join("config/non-packaged/add-ons/RenkuShell/ControlCenter"),
        home.join("config/add-ons/RenkuShell/ControlCenter"),
        PathBuf::from("/boot/system/add-ons/RenkuShell/ControlCenter"),
    ]
}

pub fn resolved_today_widget_dirs() -> Vec<PathBuf> {
    let home = renku_kit::user_home_dir("/boot/home");
    vec![
        home.join("config/non-packaged/add-ons/RenkuShell/Today"),
        home.join("config/add-ons/RenkuShell/Today"),
        PathBuf::from("/boot/system/add-ons/RenkuShell/Today"),
    ]
}

pub fn resolved_notif_plugin_dirs() -> Vec<PathBuf> {
    let home = renku_kit::user_home_dir("/boot/home");
    vec![
        home.join("config/non-packaged/add-ons/RenkuShell/Notifications"),
        home.join("config/add-ons/RenkuShell/Notifications"),
        PathBuf::from("/boot/system/add-ons/RenkuShell/Notifications"),
    ]
}

pub fn resolved_notif_rule_dirs() -> Vec<PathBuf> {
    let home = renku_kit::user_home_dir("/boot/home");
    vec![
        home.join("config/settings/RenkuShell/notifications.d"),
        PathBuf::from("/boot/system/settings/RenkuShell/notifications.d"),
    ]
}

pub fn resolved_privacy_plugin_dirs() -> Vec<PathBuf> {
    let home = renku_kit::user_home_dir("/boot/home");
    vec![
        home.join("config/non-packaged/add-ons/RenkuShell/Privacy"),
        home.join("config/add-ons/RenkuShell/Privacy"),
        PathBuf::from("/boot/system/add-ons/RenkuShell/Privacy"),
    ]
}

/// Loads all Control Center widgets from the standard RenkuOS add-on folders.
pub fn load_control_center_widgets() -> Vec<ControlWidget> {
    load_control_center_widgets_from(&resolved_cc_widget_dirs())
}

/// Loads all Control Center widgets from explicit directories (used in tests).
pub fn load_control_center_widgets_from(dirs: &[PathBuf]) -> Vec<ControlWidget> {
    let paths = discover_executables(dirs);
    let mut widgets = Vec::new();
    for path in paths {
        if let Some(stdout) = run_plugin_bounded(&path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)
            && let Some(widget) =
                parse_widget_json_with_surface(&stdout, &path, WidgetSurface::ControlCenter)
            && widget.surface != WidgetSurface::Today
        {
            widgets.push(widget);
        }
    }
    sort_widgets(&mut widgets);
    widgets
}

/// Loads all Today widgets for Notification Center from the standard RenkuOS
/// `Today/` add-on folders plus any Control Center plugins opting into
/// `"surface": "today"` or `"surface": "both"`.
pub fn load_today_widgets() -> Vec<ControlWidget> {
    load_today_widgets_from(&resolved_today_widget_dirs(), &resolved_cc_widget_dirs())
}

/// Loads all Today widgets from explicit directories (used in tests).
pub fn load_today_widgets_from(
    today_dirs: &[PathBuf],
    cc_dirs: &[PathBuf],
) -> Vec<ControlWidget> {
    let mut widgets = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    for path in discover_executables(today_dirs) {
        if let Some(stdout) = run_plugin_bounded(&path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)
            && let Some(widget) =
                parse_widget_json_with_surface(&stdout, &path, WidgetSurface::Today)
            && widget.surface != WidgetSurface::ControlCenter
            && seen_ids.insert(widget.id.clone())
        {
            widgets.push(widget);
        }
    }

    for path in discover_executables(cc_dirs) {
        if let Some(stdout) = run_plugin_bounded(&path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)
            && let Some(widget) =
                parse_widget_json_with_surface(&stdout, &path, WidgetSurface::ControlCenter)
            && matches!(widget.surface, WidgetSurface::Today | WidgetSurface::Both)
            && seen_ids.insert(widget.id.clone())
        {
            widgets.push(widget);
        }
    }

    sort_widgets(&mut widgets);
    widgets
}

/// Invokes a Control Center widget's `--action <action_id> [--value <f32>]`
/// callback and returns the refreshed [`ControlWidget`] state.
pub fn invoke_widget_action(
    plugin_path: &Path,
    action_id: &str,
    value: Option<f32>,
) -> Option<ControlWidget> {
    invoke_widget_action_with_surface(plugin_path, action_id, value, WidgetSurface::ControlCenter)
}

/// Invokes a widget's `--action` callback while preserving `default_surface`
/// when the plugin omits `"surface"` from its response JSON.
pub fn invoke_widget_action_with_surface(
    plugin_path: &Path,
    action_id: &str,
    value: Option<f32>,
    default_surface: WidgetSurface,
) -> Option<ControlWidget> {
    if !is_safe_executable(plugin_path) || !is_safe_action_id(action_id) {
        return None;
    }
    let val_str = value
        .filter(|v| v.is_finite())
        .map(|v| format!("{:.4}", v.clamp(0.0, 1.0)));
    let mut args = vec!["--action", action_id];
    if let Some(ref vs) = val_str {
        args.push("--value");
        args.push(vs.as_str());
    }
    if let Some(stdout) = run_plugin_bounded(plugin_path, &args, None, PLUGIN_ACTION_TIMEOUT)
        && let Some(updated) = parse_widget_json_with_surface(&stdout, plugin_path, default_surface)
    {
        return Some(updated);
    }
    let rendered = run_plugin_bounded(plugin_path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)?;
    parse_widget_json_with_surface(&rendered, plugin_path, default_surface)
}

// ---------------------------------------------------------------------------
// Privacy Preference Pane Elements (SDK Plugins)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyPluginEntry {
    pub path: String,
    pub allowed: bool,
    pub active: bool,
    pub name: Option<String>,
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyPluginDenied {
    pub path: String,
    pub at_sec: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyPluginCategory {
    pub id: String,
    pub plugin_path: PathBuf,
    pub title: String,
    pub description: String,
    pub icon: ShellIcon,
    pub order: i32,
    pub allow_add_app: bool,
    pub entries: Vec<PrivacyPluginEntry>,
    pub recent_denied: Vec<PrivacyPluginDenied>,
}

impl PrivacyPluginCategory {
    pub fn allowed_count(&self) -> usize {
        self.entries.iter().filter(|e| e.allowed).count()
    }

    pub fn is_allowed(&self, path: &str) -> bool {
        let mut saw_allow = false;
        for entry in &self.entries {
            if entry.path == path {
                if !entry.allowed {
                    return false;
                }
                saw_allow = true;
            }
        }
        saw_allow
    }

    pub fn pending_denied(&self) -> Vec<&PrivacyPluginDenied> {
        self.recent_denied
            .iter()
            .filter(|req| !self.is_allowed(&req.path))
            .collect()
    }
}

/// Parses a Privacy element JSON payload returned by `--render` or `--action`.
pub fn parse_privacy_category_json(
    raw: &str,
    plugin_path: &Path,
) -> Option<PrivacyPluginCategory> {
    let val: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let obj = val.as_object()?;
    let title = sanitize_text(obj.get("title")?.as_str()?, 48);
    if title.is_empty() {
        return None;
    }
    let id = obj
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| sanitize_text(s, 48))
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("screen-sharing"))
        .unwrap_or_else(|| {
            plugin_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| sanitize_text(s, 48))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "privacy-plugin".to_string())
        });
    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .map(|s| sanitize_text(s, 140))
        .unwrap_or_default();
    let icon = obj
        .get("icon")
        .and_then(|v| v.as_str())
        .map(ShellIcon::from_sdk_name)
        .unwrap_or(ShellIcon::Lock);
    let order = obj
        .get("order")
        .and_then(|v| v.as_i64())
        .unwrap_or(100)
        .clamp(-10_000, 10_000) as i32;
    let allow_add_app = obj
        .get("allow_add_app")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    // Deduplicate entries using deny-wins semantics, rejecting invalid paths.
    let mut entry_map: std::collections::BTreeMap<String, PrivacyPluginEntry> =
        std::collections::BTreeMap::new();
    if let Some(arr) = obj.get("entries").and_then(|v| v.as_array()) {
        for item in arr.iter().take(crate::privacy::MAX_POLICY_ENTRIES) {
            let Some(m) = item.as_object() else { continue };
            let Some(path) = m.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(allowed) = m.get("allowed").and_then(|v| v.as_bool()) else {
                continue;
            };
            if !crate::privacy::is_valid_app_path(path) {
                continue;
            }
            let active = m.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            let name = m
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 48))
                .filter(|s| !s.is_empty());
            let subtitle = m
                .get("subtitle")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 64))
                .filter(|s| !s.is_empty());
            entry_map
                .entry(path.to_string())
                .and_modify(|cur| {
                    cur.allowed = cur.allowed && allowed;
                    cur.active = cur.active && cur.allowed;
                })
                .or_insert(PrivacyPluginEntry {
                    path: path.to_string(),
                    allowed,
                    active: active && allowed,
                    name,
                    subtitle,
                });
        }
    }
    let mut entries: Vec<PrivacyPluginEntry> = entry_map.into_values().collect();
    entries.sort_by(|a, b| {
        let na = a
            .name
            .as_deref()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| crate::privacy::display_name_for_path(&a.path).to_ascii_lowercase());
        let nb = b
            .name
            .as_deref()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| crate::privacy::display_name_for_path(&b.path).to_ascii_lowercase());
        na.cmp(&nb).then_with(|| a.path.cmp(&b.path))
    });

    let mut recent_denied = Vec::new();
    let mut seen_denied = std::collections::HashSet::new();
    if let Some(arr) = obj.get("recent_denied").and_then(|v| v.as_array()) {
        for item in arr.iter().take(16) {
            let Some(m) = item.as_object() else { continue };
            let Some(path) = m.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !crate::privacy::is_valid_app_path(path) || !seen_denied.insert(path.to_string()) {
                continue;
            }
            let at_sec = m.get("at").and_then(|v| v.as_u64()).unwrap_or(0);
            recent_denied.push(PrivacyPluginDenied {
                path: path.to_string(),
                at_sec,
            });
        }
    }
    recent_denied.sort_by(|a, b| b.at_sec.cmp(&a.at_sec).then_with(|| a.path.cmp(&b.path)));

    Some(PrivacyPluginCategory {
        id,
        plugin_path: plugin_path.to_path_buf(),
        title,
        description,
        icon,
        order,
        allow_add_app,
        entries,
        recent_denied,
    })
}

/// Loads all custom Privacy preference pane categories from the standard
/// RenkuOS add-on directories.
pub fn load_privacy_elements() -> Vec<PrivacyPluginCategory> {
    load_privacy_elements_from(&resolved_privacy_plugin_dirs())
}

/// Loads custom Privacy categories from `dirs` (for deterministic testing).
pub fn load_privacy_elements_from(dirs: &[PathBuf]) -> Vec<PrivacyPluginCategory> {
    let mut categories = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for path in discover_executables(dirs) {
        let Some(stdout) = run_plugin_bounded(&path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)
        else {
            continue;
        };
        if let Some(cat) = parse_privacy_category_json(&stdout, &path)
            && seen_ids.insert(cat.id.clone())
        {
            categories.push(cat);
        }
    }
    categories.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    categories
}

/// Invokes `--action <allow|revoke|remove> --app <app_path>` on a Privacy plugin
/// and returns its refreshed category state.
pub fn run_privacy_plugin_action(
    plugin_path: &Path,
    action: &str,
    app_path: &str,
) -> Result<PrivacyPluginCategory, String> {
    if !is_safe_executable(plugin_path) {
        return Err("privacy plugin is not a safe executable".to_string());
    }
    if !matches!(action, "allow" | "revoke" | "remove") {
        return Err(format!("unsupported privacy action: {action}"));
    }
    if !crate::privacy::is_valid_app_path(app_path) {
        return Err(format!("invalid application path: {app_path}"));
    }
    let args = ["--action", action, "--app", app_path];
    if let Some(stdout) = run_plugin_bounded(plugin_path, &args, None, PLUGIN_ACTION_TIMEOUT) {
        if let Some(updated) = parse_privacy_category_json(&stdout, plugin_path) {
            return Ok(updated);
        }
        if !stdout.trim().is_empty() {
            return Err("privacy plugin returned invalid JSON".to_string());
        }
    } else {
        return Err("privacy plugin action failed or timed out".to_string());
    }
    let rendered = run_plugin_bounded(plugin_path, &["--render"], None, PLUGIN_RENDER_TIMEOUT)
        .ok_or_else(|| "privacy plugin failed to re-render".to_string())?;
    parse_privacy_category_json(&rendered, plugin_path)
        .ok_or_else(|| "privacy plugin returned invalid JSON on render".to_string())
}

// ---------------------------------------------------------------------------
// Notification Center Customization (Declarative Rules + Executable Plugins)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationActionTarget {
    OpenApp(String),
    CopyText(String),
    PluginCallback { plugin_path: PathBuf, action_id: String },
    DismissOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedNotificationAction {
    pub id: String,
    pub label: String,
    pub target: NotificationActionTarget,
    pub dismiss_after: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationOverride {
    pub id: i64,
    pub accent_rgb: Option<u32>,
    pub badge: Option<String>,
    pub icon: Option<ShellIcon>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub pinned: Option<bool>,
    pub hidden: Option<bool>,
    pub actions: Vec<ResolvedNotificationAction>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationRuleSpec {
    pub match_group: Option<String>,
    pub match_source_sig: Option<String>,
    pub match_title_contains: Option<String>,
    pub match_content_contains: Option<String>,
    pub accent_rgb: Option<u32>,
    pub badge: Option<String>,
    pub icon: Option<ShellIcon>,
    pub pinned: Option<bool>,
    pub hidden: Option<bool>,
    pub actions: Vec<ResolvedNotificationAction>,
}

impl NotificationRuleSpec {
    pub fn matches(&self, item: &NotificationItem) -> bool {
        let has_matcher = self.match_group.is_some()
            || self.match_source_sig.is_some()
            || self.match_title_contains.is_some()
            || self.match_content_contains.is_some();
        if !has_matcher {
            return false;
        }
        if let Some(ref g) = self.match_group
            && !item.group.eq_ignore_ascii_case(g)
        {
            return false;
        }
        if let Some(ref sig) = self.match_source_sig
            && !item.source_sig.eq_ignore_ascii_case(sig)
        {
            return false;
        }
        if let Some(ref needle) = self.match_title_contains
            && !item
                .title
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
        {
            return false;
        }
        if let Some(ref needle) = self.match_content_contains
            && !item
                .content
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
        {
            return false;
        }
        true
    }
}

/// Visual & behavioral overrides resolved for a single notification entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationStyle {
    pub accent_rgb: Option<u32>,
    pub badge: Option<String>,
    pub icon: Option<ShellIcon>,
    pub pinned: bool,
    pub actions: Vec<ResolvedNotificationAction>,
}

/// Notification entry list after applying rules & executable customizers, plus
/// a per-ID styling map used by `RenkuNotificationCenter`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomizedNotifications {
    pub entries: Vec<NotificationItem>,
    pub styles: HashMap<i64, NotificationStyle>,
}

fn parse_actions_array(
    arr: &[serde_json::Value],
    plugin_path: Option<&Path>,
) -> Vec<ResolvedNotificationAction> {
    let mut actions = Vec::new();
    for item in arr.iter().take(4) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(label) = obj
            .get("label")
            .and_then(|v| v.as_str())
            .map(|s| sanitize_text(s, 28))
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| sanitize_text(s, 36))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| label.to_ascii_lowercase());
        if !is_safe_action_id(&id) {
            continue;
        }
        let dismiss_after = obj
            .get("dismiss")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let target = if let Some(raw_app) = obj.get("open_app").and_then(|v| v.as_str()) {
            let app = sanitize_text(raw_app, 256);
            if !is_allowed_open_app_path(&app) {
                continue;
            }
            NotificationActionTarget::OpenApp(app)
        } else if let Some(txt) = obj
            .get("copy_text")
            .and_then(|v| v.as_str())
            .map(|s| sanitize_text(s, 512))
            .filter(|s| !s.is_empty())
        {
            NotificationActionTarget::CopyText(txt)
        } else if let Some(path) = plugin_path {
            NotificationActionTarget::PluginCallback {
                plugin_path: path.to_path_buf(),
                action_id: id.clone(),
            }
        } else if dismiss_after {
            NotificationActionTarget::DismissOnly
        } else {
            continue;
        };

        actions.push(ResolvedNotificationAction {
            id,
            label,
            target,
            dismiss_after,
        });
    }
    actions
}

/// Parses a declarative notification rules JSON file (`{"rules":[...]}` or `[...]`).
pub fn parse_notification_rules_json(raw: &str) -> Vec<NotificationRuleSpec> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let arr = if let Some(a) = val.as_array() {
        a
    } else if let Some(a) = val.get("rules").and_then(|v| v.as_array()) {
        a
    } else {
        return Vec::new();
    };

    let mut rules = Vec::new();
    for item in arr.iter().take(64) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let rule = NotificationRuleSpec {
            match_group: obj
                .get("match_group")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 64))
                .filter(|s| !s.is_empty()),
            match_source_sig: obj
                .get("match_source_sig")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 128))
                .filter(|s| !s.is_empty()),
            match_title_contains: obj
                .get("match_title_contains")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 128))
                .filter(|s| !s.is_empty()),
            match_content_contains: obj
                .get("match_content_contains")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 128))
                .filter(|s| !s.is_empty()),
            accent_rgb: obj
                .get("accent")
                .and_then(|v| v.as_str())
                .and_then(parse_hex_rgb),
            badge: obj
                .get("badge")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 20))
                .filter(|s| !s.is_empty()),
            icon: obj
                .get("icon")
                .and_then(|v| v.as_str())
                .map(ShellIcon::from_sdk_name),
            pinned: obj.get("pinned").and_then(|v| v.as_bool()),
            hidden: obj.get("hidden").and_then(|v| v.as_bool()),
            actions: obj
                .get("actions")
                .and_then(|v| v.as_array())
                .map(|a| parse_actions_array(a, None))
                .unwrap_or_default(),
        };
        rules.push(rule);
    }
    rules
}

/// Parses a JSON array returned by an executable notification customizer's `--customize`.
pub fn parse_notification_overrides_json(
    raw: &str,
    plugin_path: &Path,
) -> Vec<NotificationOverride> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return Vec::new();
    };
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter().take(256) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(|v| v.as_i64()) else {
            continue;
        };
        out.push(NotificationOverride {
            id,
            accent_rgb: obj
                .get("accent")
                .and_then(|v| v.as_str())
                .and_then(parse_hex_rgb),
            badge: obj
                .get("badge")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 20))
                .filter(|s| !s.is_empty()),
            icon: obj
                .get("icon")
                .and_then(|v| v.as_str())
                .map(ShellIcon::from_sdk_name),
            title: obj
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 120))
                .filter(|s| !s.is_empty()),
            content: obj
                .get("content")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_text(s, 280))
                .filter(|s| !s.is_empty()),
            pinned: obj.get("pinned").and_then(|v| v.as_bool()),
            hidden: obj.get("hidden").and_then(|v| v.as_bool()),
            actions: obj
                .get("actions")
                .and_then(|v| v.as_array())
                .map(|a| parse_actions_array(a, Some(plugin_path)))
                .unwrap_or_default(),
        });
    }
    out
}

/// Loads all declarative notification rules from `dirs`.
pub fn load_notification_rules_from(dirs: &[PathBuf]) -> Vec<NotificationRuleSpec> {
    let mut all = Vec::new();
    for path in discover_rule_files(dirs) {
        if let Ok(raw) =
            renku_kit::read_bounded_file_nofollow(&path, MAX_RULE_FILE_BYTES as usize)
        {
            all.extend(parse_notification_rules_json(&raw));
        }
    }
    all
}

const MAX_PLUGIN_STDIN_BYTES: usize = 240 * 1024;

fn serialize_notifications_for_plugins(entries: &[NotificationItem]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    out.push(b'[');
    let mut count = 0usize;
    for e in entries {
        let kind = match e.kind {
            NotificationKind::Information => "information",
            NotificationKind::Important => "important",
            NotificationKind::Error => "error",
            NotificationKind::Progress => "progress",
        };
        let Ok(item_bytes) = serde_json::to_vec(&serde_json::json!({
            "id": e.id,
            "timestamp": e.timestamp,
            "kind": kind,
            "group": e.group,
            "title": e.title,
            "content": e.content,
            "source_sig": e.source_sig,
            "source_name": e.source_name,
            "read": e.read,
        })) else {
            continue;
        };
        let extra = item_bytes.len() + usize::from(count > 0) + 1;
        if out.len().saturating_add(extra) > MAX_PLUGIN_STDIN_BYTES {
            break;
        }
        if count > 0 {
            out.push(b',');
        }
        out.extend_from_slice(&item_bytes);
        count += 1;
    }
    out.push(b']');
    out
}

/// Pure composition engine: applies static JSON rules first, then dynamic
/// plugin overrides, hides filtered entries, and pins important entries first.
pub fn apply_notification_customizations(
    entries: &[NotificationItem],
    rules: &[NotificationRuleSpec],
    overrides: &[NotificationOverride],
) -> CustomizedNotifications {
    let mut override_map: HashMap<i64, Vec<&NotificationOverride>> = HashMap::new();
    for ov in overrides {
        override_map.entry(ov.id).or_default().push(ov);
    }

    let mut pinned_entries = Vec::new();
    let mut normal_entries = Vec::new();
    let mut styles = HashMap::new();

    for entry in entries {
        let mut item = entry.clone();
        let mut style = NotificationStyle::default();
        let mut hidden = false;

        for rule in rules {
            if !rule.matches(&item) {
                continue;
            }
            if rule.accent_rgb.is_some() {
                style.accent_rgb = rule.accent_rgb;
            }
            if rule.badge.is_some() {
                style.badge = rule.badge.clone();
            }
            if rule.icon.is_some() {
                style.icon = rule.icon;
            }
            if let Some(p) = rule.pinned {
                style.pinned = p;
            }
            if let Some(h) = rule.hidden {
                hidden = h;
            }
            if !rule.actions.is_empty() {
                style.actions.extend(rule.actions.iter().cloned());
                style.actions.truncate(4);
            }
        }

        if let Some(ovs) = override_map.get(&item.id) {
            for ov in ovs {
                if ov.accent_rgb.is_some() {
                    style.accent_rgb = ov.accent_rgb;
                }
                if ov.badge.is_some() {
                    style.badge = ov.badge.clone();
                }
                if ov.icon.is_some() {
                    style.icon = ov.icon;
                }
                if let Some(ref t) = ov.title {
                    item.title = t.clone();
                }
                if let Some(ref c) = ov.content {
                    item.content = c.clone();
                }
                if let Some(p) = ov.pinned {
                    style.pinned = p;
                }
                if let Some(h) = ov.hidden {
                    hidden = h;
                }
                if !ov.actions.is_empty() {
                    style.actions.extend(ov.actions.iter().cloned());
                    style.actions.truncate(4);
                }
            }
        }

        if hidden {
            continue;
        }
        let is_pinned = style.pinned;
        if style != NotificationStyle::default() {
            styles.insert(item.id, style);
        }
        if is_pinned {
            pinned_entries.push(item);
        } else {
            normal_entries.push(item);
        }
    }

    pinned_entries.extend(normal_entries);
    CustomizedNotifications {
        entries: pinned_entries,
        styles,
    }
}

/// Runs all discovered declarative rules and executable Notification customizers
/// across the standard RenkuOS directories.
pub fn customize_notifications(entries: &[NotificationItem]) -> CustomizedNotifications {
    customize_notifications_from(
        entries,
        &resolved_notif_rule_dirs(),
        &resolved_notif_plugin_dirs(),
    )
}

pub fn customize_notifications_from(
    entries: &[NotificationItem],
    rule_dirs: &[PathBuf],
    plugin_dirs: &[PathBuf],
) -> CustomizedNotifications {
    if entries.is_empty() {
        return CustomizedNotifications::default();
    }
    let rules = load_notification_rules_from(rule_dirs);
    let plugins = discover_executables(plugin_dirs);
    let mut overrides = Vec::new();
    if !plugins.is_empty() {
        let stdin_json = serialize_notifications_for_plugins(entries);
        for plugin in plugins {
            if let Some(stdout) = run_plugin_bounded(
                &plugin,
                &["--customize"],
                Some(&stdin_json),
                PLUGIN_RENDER_TIMEOUT,
            ) {
                overrides.extend(parse_notification_overrides_json(&stdout, &plugin));
            }
        }
    }
    apply_notification_customizations(entries, &rules, &overrides)
}

/// Executes a custom notification button callback and returns `true` if the
/// notification should be dismissed afterwards.
pub fn invoke_notification_action(action: &ResolvedNotificationAction, notif_id: i64) -> bool {
    let mut should_dismiss = action.dismiss_after;
    match &action.target {
        NotificationActionTarget::OpenApp(path) => {
            if is_safe_executable_open_app(path) {
                let _ = crate::bridge::launch_path(path);
            }
        }
        NotificationActionTarget::CopyText(text) => {
            let _ = crate::bridge::copy_text_to_clipboard(text);
        }
        NotificationActionTarget::PluginCallback {
            plugin_path,
            action_id,
        } => {
            if is_safe_executable(plugin_path) && is_safe_action_id(action_id) {
                let id_str = notif_id.to_string();
                if let Some(stdout) = run_plugin_bounded(
                    plugin_path,
                    &["--action", action_id.as_str(), "--id", id_str.as_str()],
                    None,
                    PLUGIN_ACTION_TIMEOUT,
                ) && let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim())
                    && val.get("dismiss").and_then(|v| v.as_bool()) == Some(true)
                {
                    should_dismiss = true;
                }
            }
        }
        NotificationActionTarget::DismissOnly => {
            should_dismiss = true;
        }
    }
    should_dismiss
}

// ---------------------------------------------------------------------------
// Bounded, safe subprocess runner (`#![forbid(unsafe_code)]`)
// ---------------------------------------------------------------------------

fn run_plugin_bounded(
    path: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
) -> Option<String> {
    // Re-verify executable trust right before exec (closes discovery-to-exec window).
    if !is_safe_executable(path) {
        return None;
    }

    #[cfg(target_os = "haiku")]
    {
        let timeout_ms = timeout.as_millis().clamp(50, 30_000) as u32;
        crate::bridge::run_plugin_bounded_nofork(
            path,
            args,
            stdin_bytes,
            timeout_ms,
            MAX_STDOUT_BYTES as usize,
        )
    }

    #[cfg(not(target_os = "haiku"))]
    {
        #[cfg(unix)]
        use std::os::unix::io::AsRawFd;
        #[cfg(unix)]
        use std::os::unix::process::CommandExt;

        let mut cmd = Command::new(path);
        cmd.args(args)
            .current_dir("/")
            .env_clear()
            .stdin(if stdin_bytes.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for var in [
            "PATH",
            "HOME",
            "USER",
            "LANG",
            "LC_ALL",
            "LC_MESSAGES",
            "TERM",
            "TZ",
        ] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd.spawn().ok()?;
        let child_pid = child.id();
        let deadline = Instant::now() + timeout;
        let writer = if let (Some(bytes), Some(stdin)) = (stdin_bytes, child.stdin.take()) {
            let payload = bytes.to_vec();
            Some(thread::spawn(move || {
                #[cfg(unix)]
                let completed = crate::bridge::write_pipe_bounded_nonblocking(
                    stdin.as_raw_fd(),
                    &payload,
                    deadline,
                );
                #[cfg(not(unix))]
                let completed = {
                    let mut stdin = stdin;
                    std::io::Write::write_all(&mut stdin, &payload).is_ok()
                };
                drop(stdin);
                completed
            }))
        } else {
            None
        };

        let stdout_pipe = child.stdout.take()?;
        #[cfg(unix)]
        let (bytes, timed_out_read) = crate::bridge::read_pipe_bounded_nonblocking(
            stdout_pipe.as_raw_fd(),
            MAX_STDOUT_BYTES as usize,
            deadline,
        );
        #[cfg(not(unix))]
        let (bytes, timed_out_read) = (Vec::new(), false);
        drop(stdout_pipe);

        let exceeded_stdout = (bytes.len() as u64) > MAX_STDOUT_BYTES;
        let exited_ok = if timed_out_read || exceeded_stdout {
            #[cfg(unix)]
            crate::bridge::kill_process_group(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            false
        } else {
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            #[cfg(unix)]
                            crate::bridge::kill_process_group(child_pid);
                            let _ = child.kill();
                            let _ = child.wait();
                            break false;
                        }
                        thread::sleep(Duration::from_millis(8));
                    }
                    Err(_) => break false,
                }
            }
        };

        let stdin_ok = match writer {
            Some(w) => w.join().unwrap_or(false),
            None => true,
        };
        if !exited_ok || !stdin_ok || exceeded_stdout {
            return None;
        }
        String::from_utf8(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(prefix: &str) -> PathBuf {
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "renku-shell-sdk-test-{}-{}-{n}",
            prefix,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o755));
        dir
    }

    fn write_exec(path: &Path, body: &str, mode: u32) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn loads_executes_and_rejects_world_writable_or_timed_out_widgets() {
        let dir = temp_dir("widgets");

        // 1. Valid interactive toggle widget
        let toggle_script = dir.join("01-caffeinate.sh");
        write_exec(
            &toggle_script,
            r##"#!/bin/sh
if [ "$1" = "--action" ] && [ "$2" = "toggle" ]; then
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Active","icon":"bolt","active":true,"accent":"#d97706","order":10}'
else
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Off","icon":"bolt","active":false,"accent":"#d97706","order":10}'
fi
"##,
            0o755,
        );

        // 2. Valid meter widget
        let meter_script = dir.join("02-cpu.sh");
        write_exec(
            &meter_script,
            r#"#!/bin/sh
echo '{"id":"cpu","kind":"meter","title":"CPU Load","subtitle":"4 cores","icon":"cpu","value":0.42,"value_label":"42%","order":20}'
"#,
            0o755,
        );

        // 3. World-writable script must be rejected by security gate
        let bad_perms = dir.join("03-unsafe.sh");
        write_exec(
            &bad_perms,
            "#!/bin/sh\necho '{\"id\":\"bad\",\"title\":\"Bad\"}'\n",
            0o777,
        );

        // 4. Hung plugin must be killed cleanly at timeout without stalling
        let slow_script = dir.join("04-slow.sh");
        write_exec(&slow_script, "#!/bin/sh\nsleep 5\n", 0o755);

        let widgets = load_control_center_widgets_from(std::slice::from_ref(&dir));
        assert_eq!(widgets.len(), 2);
        assert_eq!(widgets[0].id, "keep-awake");
        assert!(!widgets[0].active);
        assert_eq!(widgets[0].accent_rgb, Some(0xd97706));
        assert_eq!(widgets[1].id, "cpu");
        assert_eq!(widgets[1].kind, ControlWidgetKind::Meter);
        assert_eq!(widgets[1].value_label.as_deref(), Some("42%"));

        let toggled = invoke_widget_action(&toggle_script, "toggle", None).unwrap();
        assert!(toggled.active);
        assert_eq!(toggled.subtitle, "Active");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn applies_declarative_rules_and_dynamic_notification_customizer_plugins() {
        let rules_dir = temp_dir("rules");
        let plugins_dir = temp_dir("notif-plugins");

        let rule_file = rules_dir.join("01-rules.json");
        fs::write(
            &rule_file,
            r##"{
              "rules": [
                {
                  "match_group": "Mail",
                  "match_title_contains": "urgent",
                  "accent": "#d94848",
                  "badge": "VIP",
                  "icon": "mail",
                  "pinned": true,
                  "actions": [
                    {"id": "open", "label": "Open Mail", "open_app": "/boot/system/apps/Mail"}
                  ]
                },
                {
                  "match_group": "Spam",
                  "hidden": true
                }
              ]
            }"##,
        )
        .unwrap();
        fs::set_permissions(&rule_file, fs::Permissions::from_mode(0o644)).unwrap();

        let plugin_script = plugins_dir.join("01-ci.sh");
        write_exec(
            &plugin_script,
            r##"#!/bin/sh
if [ "$1" = "--customize" ]; then
  cat >/dev/null
  echo '[{"id":10,"accent":"#2d9f68","badge":"CI","icon":"terminal","actions":[{"id":"ack","label":"Acknowledge"}]}]'
elif [ "$1" = "--action" ] && [ "$2" = "ack" ]; then
  echo '{"dismiss":true}'
fi
"##,
            0o755,
        );

        let entries = vec![
            NotificationItem {
                id: 10,
                timestamp: 300,
                kind: NotificationKind::Information,
                group: "Build".into(),
                title: "Build finished".into(),
                content: "All green".into(),
                source_sig: "app/build".into(),
                source_name: "Build".into(),
                on_click_app: String::new(),
                read: false,
            },
            NotificationItem {
                id: 11,
                timestamp: 200,
                kind: NotificationKind::Information,
                group: "Spam".into(),
                title: "Noise".into(),
                content: "Ignored".into(),
                source_sig: "app/spam".into(),
                source_name: "Spam".into(),
                on_click_app: String::new(),
                read: false,
            },
            NotificationItem {
                id: 12,
                timestamp: 100,
                kind: NotificationKind::Important,
                group: "Mail".into(),
                title: "URGENT invoice".into(),
                content: "Please review".into(),
                source_sig: "app/mail".into(),
                source_name: "Mail".into(),
                on_click_app: String::new(),
                read: false,
            },
        ];

        let customized = customize_notifications_from(
            &entries,
            std::slice::from_ref(&rules_dir),
            std::slice::from_ref(&plugins_dir),
        );
        // Spam (#11) hidden; Mail (#12) pinned above Build (#10)
        assert_eq!(customized.entries.len(), 2);
        assert_eq!(customized.entries[0].id, 12);
        assert_eq!(customized.entries[1].id, 10);

        let mail_style = customized.styles.get(&12).expect("mail style");
        assert_eq!(mail_style.accent_rgb, Some(0xd94848));
        assert_eq!(mail_style.badge.as_deref(), Some("VIP"));
        assert_eq!(mail_style.icon, Some(ShellIcon::Mail));
        assert!(mail_style.pinned);
        assert_eq!(mail_style.actions.len(), 1);

        let ci_style = customized.styles.get(&10).expect("ci style");
        assert_eq!(ci_style.accent_rgb, Some(0x2d9f68));
        assert_eq!(ci_style.badge.as_deref(), Some("CI"));
        assert_eq!(ci_style.actions.len(), 1);
        assert!(invoke_notification_action(&ci_style.actions[0], 10));

        let _ = fs::remove_dir_all(&rules_dir);
        let _ = fs::remove_dir_all(&plugins_dir);
    }

    #[test]
    fn discovers_today_widgets_and_respects_surface_routing() {
        let today_dir = temp_dir("today-surface");
        let cc_dir = temp_dir("cc-surface");

        write_exec(
            &today_dir.join("01-uptime.sh"),
            r#"#!/bin/sh
echo '{"id":"uptime","kind":"meter","title":"Uptime","subtitle":"System","icon":"cpu","value":0.5,"value_label":"3h 12m","order":10}'
"#,
            0o755,
        );
        write_exec(
            &cc_dir.join("01-only-today.sh"),
            r#"#!/bin/sh
echo '{"id":"weather","kind":"action","surface":"today","title":"Weather","subtitle":"19°C Sunny","icon":"sun","order":5}'
"#,
            0o755,
        );
        write_exec(
            &cc_dir.join("02-both.sh"),
            r#"#!/bin/sh
echo '{"id":"vpn","kind":"toggle","surface":"both","title":"VPN","subtitle":"Off","icon":"lock","active":false,"order":15}'
"#,
            0o755,
        );
        write_exec(
            &cc_dir.join("03-cc-only.sh"),
            r#"#!/bin/sh
echo '{"id":"desk","kind":"action","title":"Desk Lamp","subtitle":"Off","icon":"sun","order":20}'
"#,
            0o755,
        );

        let cc_widgets = load_control_center_widgets_from(std::slice::from_ref(&cc_dir));
        let cc_ids: Vec<&str> = cc_widgets.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(cc_ids, vec!["vpn", "desk"]);

        let today_widgets = load_today_widgets_from(
            std::slice::from_ref(&today_dir),
            std::slice::from_ref(&cc_dir),
        );
        let today_ids: Vec<&str> = today_widgets.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(today_ids, vec!["weather", "uptime", "vpn"]);

        let _ = fs::remove_dir_all(&today_dir);
        let _ = fs::remove_dir_all(&cc_dir);
    }

    #[test]
    fn rejects_unsafe_open_app_paths_dash_action_ids_and_suid_plugins() {
        // CRIT-02: open_app must reject traversal, non-allowlisted dirs, and dash action IDs
        let rules = parse_notification_rules_json(
            r#"{
              "rules": [
                {
                  "match_group": "Mail",
                  "actions": [
                    {"id": "evil1", "label": "Tmp", "open_app": "/tmp/evil"},
                    {"id": "evil2", "label": "Trav", "open_app": "/boot/system/apps/../../tmp/evil"},
                    {"id": "ok1", "label": "Mail", "open_app": "/boot/system/apps/Mail"},
                    {"id": "--bad-flag", "label": "Copy", "copy_text": "hello"}
                  ]
                }
              ]
            }"#,
        );
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].actions.len(), 1);
        assert_eq!(rules[0].actions[0].id, "ok1");
        assert_eq!(
            rules[0].actions[0].target,
            NotificationActionTarget::OpenApp("/boot/system/apps/Mail".into())
        );

        // SH-H3: SUID/SGID plugins and plugins in group/world-writable dirs must be rejected
        let safe_dir = temp_dir("perm-safe");
        fs::set_permissions(&safe_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let suid = safe_dir.join("suid.sh");
        write_exec(&suid, "#!/bin/sh\necho ok\n", 0o4755);
        assert!(
            discover_executables(std::slice::from_ref(&safe_dir)).is_empty(),
            "SUID executable must be rejected"
        );

        let writable_dir = temp_dir("perm-writable");
        fs::set_permissions(&writable_dir, fs::Permissions::from_mode(0o777)).unwrap();
        let in_writable = writable_dir.join("ok.sh");
        write_exec(&in_writable, "#!/bin/sh\necho ok\n", 0o755);
        assert!(
            discover_executables(std::slice::from_ref(&writable_dir)).is_empty(),
            "plugin inside world-writable directory must be rejected"
        );

        let _ = fs::remove_dir_all(&safe_dir);
        let _ = fs::remove_dir_all(&writable_dir);
    }

    #[test]
    fn open_app_execution_check_fails_closed_on_missing_symlink_and_writable_binaries() {
        let dir = temp_dir("open-app-exec");
        let prefixes = vec![format!("{}/", dir.display())];

        let ok_bin = dir.join("SafeApp");
        write_exec(&ok_bin, "#!/bin/sh\n", 0o755);
        assert!(is_allowed_open_app_path_in(
            &ok_bin.to_string_lossy(),
            &prefixes,
            true
        ));

        // Missing file must fail closed when require_existing_exec=true
        let missing = dir.join("MissingApp");
        assert!(!is_allowed_open_app_path_in(
            &missing.to_string_lossy(),
            &prefixes,
            true
        ));

        // World-writable binary must fail closed
        let ww = dir.join("WritableApp");
        write_exec(&ww, "#!/bin/sh\n", 0o777);
        assert!(!is_allowed_open_app_path_in(
            &ww.to_string_lossy(),
            &prefixes,
            true
        ));

        // Symlink inside trusted dir must fail closed
        let sym = dir.join("SymApp");
        std::os::unix::fs::symlink(&ok_bin, &sym).unwrap();
        assert!(!is_allowed_open_app_path_in(
            &sym.to_string_lossy(),
            &prefixes,
            true
        ));

        // Relative dir must never be trusted
        assert!(!is_trusted_dir(Path::new("relative/plugins")));
        // Action IDs must be strictly alphanumeric/safe charset
        assert!(is_safe_action_id("toggle:1.0_a-b"));
        assert!(!is_safe_action_id("bad id; rm -rf"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_text_strips_bidi_override_and_alm_characters() {
        let raw = "Hello\u{202E}World\u{061C}\u{2066}!\u{2069}\x07";
        let clean = sanitize_text(raw, 64);
        assert_eq!(clean, "HelloWorld!");

        let long = "15:18 · Aix-en-Provence TGV - Paris Gare de Lyon";
        let trunc = truncate_with_ellipsis(long, 20);
        assert!(trunc.ends_with('…'));
        assert!(trunc.chars().count() <= 20);
    }

    #[test]
    fn open_app_rejects_executable_in_world_writable_directory() {
        let dir = temp_dir("open-app-ww-dir");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let bin = dir.join("SafeApp");
        write_exec(&bin, "#!/bin/sh\n", 0o755);
        let prefixes = vec![format!("{}/", dir.display())];
        assert!(
            !is_allowed_open_app_path_in(&bin.to_string_lossy(), &prefixes, true),
            "executable inside a world-writable directory must be rejected"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(all(unix, not(target_os = "haiku")))]
    #[test]
    fn plugin_with_setsid_grandchild_and_large_stdin_does_not_deadlock() {
        let dir = temp_dir("setsid-stdin");
        let script = dir.join("grandchild.sh");
        write_exec(
            &script,
            "#!/bin/sh\nsetsid sleep 5 <&0 >/dev/null 2>&1 &\nexit 0\n",
            0o755,
        );
        // 128 KiB exceeds Linux's 64 KiB default pipe buffer so a blocking write_all
        // deadlocks until the detached setsid grandchild exits.
        let large_stdin = vec![b'x'; 128 * 1024];
        let start = Instant::now();
        let out = run_plugin_bounded(
            &script,
            &["--customize"],
            Some(&large_stdin),
            Duration::from_millis(150),
        );
        let elapsed = start.elapsed();
        let _ = fs::remove_dir_all(&dir);
        assert!(out.is_none());
        assert!(
            elapsed < Duration::from_secs(2),
            "bounded stdin writer must not deadlock on detached grandchild (took {elapsed:?})"
        );
    }

    #[cfg(all(unix, not(target_os = "haiku")))]
    #[test]
    fn plugin_exceeding_stdout_cap_is_killed_promptly() {
        let dir = temp_dir("stdout-cap");
        let script = dir.join("flood.sh");
        write_exec(
            &script,
            "#!/bin/sh\ndd if=/dev/zero bs=1024 count=80 2>/dev/null | tr '\\0' 'A'\nsleep 5\n",
            0o755,
        );
        let start = Instant::now();
        let out = run_plugin_bounded(&script, &["--render"], None, Duration::from_secs(4));
        let elapsed = start.elapsed();
        let _ = fs::remove_dir_all(&dir);
        assert!(out.is_none());
        assert!(
            elapsed < Duration::from_millis(1500),
            "stdout cap overflow must kill plugin immediately instead of waiting for timeout (took {elapsed:?})"
        );
    }
}
