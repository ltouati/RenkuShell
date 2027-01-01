// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Zero-dependency SDK for extending **RenkuShell** on RenkuOS:
//!
//! 1. **Control Center Widgets** ([`ControlCenterWidget`], [`WidgetSpec`], [`run_widget`]):
//!    Install compiled widget binaries or scripts into:
//!    `/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter/`
//!
//! 2. **Notification Customizers** ([`NotificationCustomizer`], [`NotificationCustomization`],
//!    [`run_notification_customizer`]) and declarative JSON rules ([`NotificationRule`]):
//!    - Executable customizers:
//!      `/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications/`
//!    - Declarative JSON rules:
//!      `/boot/home/config/settings/RenkuShell/notifications.d/*.json`
//!
//! # Control Center Widget Example
//! ```rust,no_run
//! use renku_shell_sdk::{ControlCenterWidget, WidgetSpec, run_widget};
//!
//! struct KeepAwake;
//!
//! impl ControlCenterWidget for KeepAwake {
//!     fn render(&self) -> WidgetSpec {
//!         WidgetSpec::toggle("keep-awake", "Keep Awake", "Off", false)
//!             .icon("bolt")
//!             .accent("#d97706")
//!     }
//!
//!     fn on_action(&self, _action_id: &str, _value: Option<f32>) -> Result<Option<WidgetSpec>, String> {
//!         Ok(Some(
//!             WidgetSpec::toggle("keep-awake", "Keep Awake", "Active", true)
//!                 .icon("bolt")
//!                 .accent("#d97706"),
//!         ))
//!     }
//! }
//!
//! fn main() {
//!     run_widget(KeepAwake);
//! }
//! ```

#![forbid(unsafe_code)]

use std::io::Read;

/// Standard RenkuOS installation directories searched by RenkuShell.
pub const CONTROL_CENTER_WIDGET_DIR: &str =
    "/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter";
pub const TODAY_WIDGET_DIR: &str =
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Today";
pub const NOTIFICATION_PLUGIN_DIR: &str =
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications";
pub const NOTIFICATION_RULES_DIR: &str =
    "/boot/home/config/settings/RenkuShell/notifications.d";
pub const PRIVACY_PLUGIN_DIR: &str =
    "/boot/home/config/non-packaged/add-ons/RenkuShell/Privacy";

/// Layout / interaction kind for a Control Center widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetKind {
    /// Compact on/off tile; clicking invokes `--action toggle`.
    Toggle,
    /// Compact one-click trigger tile; clicking invokes `--action trigger`.
    Action,
    /// Full-width live status / progress meter card.
    Meter,
    /// Full-width interactive slider card (`0.0..=1.0`); dragging invokes `--action set --value <v>`.
    Slider,
}

impl WidgetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Action => "action",
            Self::Meter => "meter",
            Self::Slider => "slider",
        }
    }
}

/// Target surface where a RenkuShell widget should be rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetSurface {
    ControlCenter,
    Today,
    Both,
}

impl WidgetSurface {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ControlCenter => "control_center",
            Self::Today => "today",
            Self::Both => "both",
        }
    }
}

/// Declarative UI model returned by a Control Center or Today widget plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetSpec {
    pub id: String,
    pub kind: WidgetKind,
    pub surface: WidgetSurface,
    pub title: String,
    pub subtitle: String,
    pub icon: String,
    pub active: bool,
    pub value: Option<f32>,
    pub value_label: Option<String>,
    pub accent: Option<String>,
    pub order: i32,
}

impl WidgetSpec {
    /// Creates a compact toggle tile (`--action toggle`).
    pub fn toggle(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        active: bool,
    ) -> Self {
        Self {
            id: id.into(),
            kind: WidgetKind::Toggle,
            surface: WidgetSurface::ControlCenter,
            title: title.into(),
            subtitle: subtitle.into(),
            icon: "bolt".to_string(),
            active,
            value: None,
            value_label: None,
            accent: None,
            order: 100,
        }
    }

    /// Creates a compact quick-action tile (`--action trigger`).
    pub fn action(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: WidgetKind::Action,
            surface: WidgetSurface::ControlCenter,
            title: title.into(),
            subtitle: subtitle.into(),
            icon: "terminal".to_string(),
            active: false,
            value: None,
            value_label: None,
            accent: None,
            order: 100,
        }
    }

    /// Creates a full-width live status / progress meter card (`progress` in `0.0..=1.0`).
    pub fn meter(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        progress: f32,
        value_label: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: WidgetKind::Meter,
            surface: WidgetSurface::ControlCenter,
            title: title.into(),
            subtitle: subtitle.into(),
            icon: "cpu".to_string(),
            active: false,
            value: Some(progress.clamp(0.0, 1.0)),
            value_label: Some(value_label.into()),
            accent: None,
            order: 100,
        }
    }

    /// Creates a full-width interactive slider card (`value` in `0.0..=1.0`).
    pub fn slider(
        id: impl Into<String>,
        title: impl Into<String>,
        value: f32,
        value_label: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: WidgetKind::Slider,
            surface: WidgetSurface::ControlCenter,
            title: title.into(),
            subtitle: String::new(),
            icon: "sun".to_string(),
            active: false,
            value: Some(value.clamp(0.0, 1.0)),
            value_label: Some(value_label.into()),
            accent: None,
            order: 100,
        }
    }

    /// Creates a Notification Center Today strip status card (`surface = "today"`).
    pub fn today_card(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        value_label: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: WidgetKind::Action,
            surface: WidgetSurface::Today,
            title: title.into(),
            subtitle: subtitle.into(),
            icon: "cpu".to_string(),
            active: false,
            value: None,
            value_label: Some(value_label.into()),
            accent: None,
            order: 100,
        }
    }

    /// Sets which RenkuShell surface displays this widget (`control_center`, `today`, or `both`).
    pub fn surface(mut self, surface: WidgetSurface) -> Self {
        self.surface = surface;
        self
    }

    /// Sets a named RenkuShell icon (`bolt`, `cpu`, `sun`, `moon`, `bell`,
    /// `wifi`, `bluetooth`, `speaker`, `music`, `video`, `lock`, `check`,
    /// `warning`, `terminal`, `mail`).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = name.into();
        self
    }

    /// Sets an optional hex accent color (`#RRGGBB`).
    pub fn accent(mut self, hex: impl Into<String>) -> Self {
        self.accent = Some(hex.into());
        self
    }

    /// Sets the sort priority (lower numbers appear first; default `100`).
    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    /// Sets an optional right-side value pill label.
    pub fn value_label(mut self, label: impl Into<String>) -> Self {
        self.value_label = Some(label.into());
        self
    }

    /// Serializes the widget specification as compact single-line JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        out.push_str(&format!("\"id\":{},", json_str(&self.id)));
        out.push_str(&format!("\"kind\":{},", json_str(self.kind.as_str())));
        if self.surface != WidgetSurface::ControlCenter {
            out.push_str(&format!("\"surface\":{},", json_str(self.surface.as_str())));
        }
        out.push_str(&format!("\"title\":{},", json_str(&self.title)));
        out.push_str(&format!("\"subtitle\":{},", json_str(&self.subtitle)));
        out.push_str(&format!("\"icon\":{},", json_str(&self.icon)));
        out.push_str(&format!("\"active\":{},", self.active));
        out.push_str(&format!("\"order\":{}", self.order));
        if let Some(v) = self.value {
            let clamped = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
            out.push_str(&format!(",\"value\":{clamped:.4}"));
        }
        if let Some(ref lbl) = self.value_label {
            out.push_str(&format!(",\"value_label\":{}", json_str(lbl)));
        }
        if let Some(ref acc) = self.accent {
            out.push_str(&format!(",\"accent\":{}", json_str(acc)));
        }
        out.push('}');
        out
    }
}

/// Trait implemented by Control Center widget plugins.
pub trait ControlCenterWidget {
    /// Returns the widget's current visual state (`--render`).
    fn render(&self) -> WidgetSpec;

    /// Handles a user interaction (`--action <action_id> [--value <f32>]`).
    /// Return `Ok(Some(spec))` to immediately update the UI without a second
    /// `--render` process spawn, or `Ok(None)` to let Control Center re-render.
    fn on_action(
        &self,
        action_id: &str,
        value: Option<f32>,
    ) -> Result<Option<WidgetSpec>, String> {
        let _ = (action_id, value);
        Ok(Some(self.render()))
    }
}

/// Dispatches CLI arguments (`--render` or `--action <id> [--value <v>]`) for
/// a [`ControlCenterWidget`].
pub fn dispatch_widget<W: ControlCenterWidget>(
    widget: &W,
    args: &[String],
) -> Result<String, String> {
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--render" => return Ok(widget.render().to_json()),
            "--action" => {
                let Some(action_id) = args.get(i + 1) else {
                    return Err("missing action id after --action".to_string());
                };
                let mut val: Option<f32> = None;
                let mut j = i + 2;
                while j + 1 < args.len() {
                    if args[j] == "--value" {
                        val = args[j + 1].parse::<f32>().ok().filter(|v| v.is_finite());
                        break;
                    }
                    j += 1;
                }
                return match widget.on_action(action_id, val)? {
                    Some(spec) => Ok(spec.to_json()),
                    None => Ok(String::new()),
                };
            }
            _ => i += 1,
        }
    }
    Ok(widget.render().to_json())
}

/// Main entrypoint for a Control Center widget binary.
pub fn run_widget<W: ControlCenterWidget>(widget: W) {
    let args: Vec<String> = std::env::args().collect();
    match dispatch_widget(&widget, &args) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Privacy Preference Pane Elements SDK
// ---------------------------------------------------------------------------

/// Single application permission row inside a custom Privacy category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyAppEntry {
    pub path: String,
    pub allowed: bool,
    pub active: bool,
    pub name: Option<String>,
    pub subtitle: Option<String>,
}

impl PrivacyAppEntry {
    pub fn new(path: impl Into<String>, allowed: bool) -> Self {
        Self {
            path: path.into(),
            allowed,
            active: false,
            name: None,
            subtitle: None,
        }
    }

    /// Marks the application as actively using this capability right now
    /// (renders the live green active pill).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Optional custom display name (defaults to the executable basename).
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Optional secondary subtitle (defaults to localized System/Home Applications).
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        out.push_str(&format!("\"path\":{},", json_str(&self.path)));
        out.push_str(&format!("\"allowed\":{}", self.allowed));
        if self.active {
            out.push_str(",\"active\":true");
        }
        if let Some(ref name) = self.name {
            out.push_str(&format!(",\"name\":{}", json_str(name)));
        }
        if let Some(ref sub) = self.subtitle {
            out.push_str(&format!(",\"subtitle\":{}", json_str(sub)));
        }
        out.push('}');
        out
    }
}

/// Recently blocked application request displayed in the "Recent Requests"
/// banner with a one-click Allow button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyDeniedRequest {
    pub path: String,
    pub at_sec: u64,
}

impl PrivacyDeniedRequest {
    pub fn new(path: impl Into<String>, at_sec: u64) -> Self {
        Self {
            path: path.into(),
            at_sec,
        }
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\"path\":{},\"at\":{}}}",
            json_str(&self.path),
            self.at_sec
        )
    }
}

/// Declarative category model returned by a Privacy preference pane plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyCategorySpec {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon: String,
    pub order: i32,
    pub allow_add_app: bool,
    pub entries: Vec<PrivacyAppEntry>,
    pub recent_denied: Vec<PrivacyDeniedRequest>,
}

impl PrivacyCategorySpec {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            icon: "lock".to_string(),
            order: 100,
            allow_add_app: true,
            entries: Vec::new(),
            recent_denied: Vec::new(),
        }
    }

    /// Sets a named RenkuShell icon (`lock`, `speaker`, `video`, `clipboard`,
    /// `calendar`, `wifi`, `bluetooth`, `cast`, `bolt`, `cpu`, `bell`, etc.).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = name.into();
        self
    }

    /// Sets sidebar sort priority (lower numbers appear first; default `100`).
    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    /// Controls whether the user can add/remove apps via the "Add Application…"
    /// modal (default `true`).
    pub fn allow_add_app(mut self, enabled: bool) -> Self {
        self.allow_add_app = enabled;
        self
    }

    pub fn entry(mut self, entry: PrivacyAppEntry) -> Self {
        self.entries.push(entry);
        self
    }

    pub fn denied(mut self, req: PrivacyDeniedRequest) -> Self {
        self.recent_denied.push(req);
        self
    }

    /// Serializes the Privacy category specification as compact single-line JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        out.push_str(&format!("\"id\":{},", json_str(&self.id)));
        out.push_str(&format!("\"title\":{},", json_str(&self.title)));
        out.push_str(&format!("\"description\":{},", json_str(&self.description)));
        out.push_str(&format!("\"icon\":{},", json_str(&self.icon)));
        out.push_str(&format!("\"order\":{},", self.order));
        out.push_str(&format!("\"allow_add_app\":{},", self.allow_add_app));
        out.push_str("\"entries\":[");
        for (idx, e) in self.entries.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&e.to_json());
        }
        out.push_str("],\"recent_denied\":[");
        for (idx, d) in self.recent_denied.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&d.to_json());
        }
        out.push_str("]}");
        out
    }
}

/// User action dispatched from the RenkuOS Privacy preference pane to a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivacyAction {
    /// Grant permission for an application (`--action allow --app <path>`).
    Allow(String),
    /// Revoke permission while keeping the entry visible (`--action revoke --app <path>`).
    Revoke(String),
    /// Remove the application from the category (`--action remove --app <path>`).
    Remove(String),
}

/// Trait implemented by Privacy preference pane element plugins.
pub trait PrivacyElement {
    /// Returns the category's current entries and recent requests (`--render`).
    fn render(&self) -> PrivacyCategorySpec;

    /// Handles a user permission change (`--action <allow|revoke|remove> --app <path>`).
    /// Return `Ok(Some(spec))` to immediately refresh the UI without a second
    /// `--render` spawn, or `Ok(None)` to let Privacy re-run `--render`.
    fn on_action(&self, action: &PrivacyAction) -> Result<Option<PrivacyCategorySpec>, String> {
        let _ = action;
        Ok(Some(self.render()))
    }
}

/// Dispatches CLI arguments (`--render` or `--action <allow|revoke|remove> --app <path>`)
/// for a [`PrivacyElement`].
pub fn dispatch_privacy_element<E: PrivacyElement>(
    element: &E,
    args: &[String],
) -> Result<String, String> {
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--render" => return Ok(element.render().to_json()),
            "--action" => {
                let Some(action_kind) = args.get(i + 1) else {
                    return Err("missing action kind after --action".to_string());
                };
                let mut app_path: Option<String> = None;
                let mut j = i + 2;
                while j + 1 < args.len() {
                    if args[j] == "--app" {
                        app_path = Some(args[j + 1].clone());
                        break;
                    }
                    j += 1;
                }
                let Some(path) = app_path.filter(|p| !p.is_empty()) else {
                    return Err("missing --app <path> for privacy action".to_string());
                };
                let action = match action_kind.as_str() {
                    "allow" => PrivacyAction::Allow(path),
                    "revoke" => PrivacyAction::Revoke(path),
                    "remove" => PrivacyAction::Remove(path),
                    other => return Err(format!("unsupported privacy action: {other}")),
                };
                return match element.on_action(&action)? {
                    Some(spec) => Ok(spec.to_json()),
                    None => Ok(String::new()),
                };
            }
            _ => i += 1,
        }
    }
    Ok(element.render().to_json())
}

/// Main entrypoint for a Privacy preference pane plugin binary.
pub fn run_privacy_element<E: PrivacyElement>(element: E) {
    let args: Vec<String> = std::env::args().collect();
    match dispatch_privacy_element(&element, &args) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Shows the native RenkuOS Privacy permission popup asking the user whether
/// `app_path` may access `category_id` (e.g., `"screen-sharing"` or a custom
/// Privacy SDK category ID).
///
/// Returns `Ok(true)` if the user clicked **Allow** (exit code `0`),
/// `Ok(false)` if the user clicked **Don't Allow** or dismissed (exit code `2`),
/// or `Err(...)` if the prompt binary could not be launched or failed.
pub fn request_privacy_permission(category_id: &str, app_path: &str) -> Result<bool, String> {
    if category_id.is_empty() || app_path.is_empty() {
        return Err("category_id and app_path must be non-empty".to_string());
    }
    let status = std::process::Command::new("/boot/system/preferences/Privacy")
        .args(["--prompt", "--category", category_id, "--app", app_path])
        .status()
        .map_err(|e| format!("failed to launch Privacy prompt: {e}"))?;
    match status.code() {
        Some(0) => Ok(true),
        Some(2) => Ok(false),
        other => Err(format!("Privacy prompt exited with unexpected status {other:?}")),
    }
}

// ---------------------------------------------------------------------------
// Notification Center Customization SDK
// ---------------------------------------------------------------------------

/// Input notification record passed to a [`NotificationCustomizer`] via stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: i64,
    pub timestamp: i64,
    pub kind: String,
    pub group: String,
    pub title: String,
    pub content: String,
    pub source_sig: String,
    pub source_name: String,
    pub read: bool,
}

/// Action button rendered inline inside a Notification Center card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationAction {
    pub id: String,
    pub label: String,
    pub open_app: Option<String>,
    pub copy_text: Option<String>,
    pub dismiss: bool,
}

impl NotificationAction {
    /// Action button that invokes `--action <id> --id <notif_id>` on this plugin.
    pub fn plugin(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open_app: None,
            copy_text: None,
            dismiss: false,
        }
    }

    /// Action button that opens an application or file path directly.
    pub fn open_app(
        id: impl Into<String>,
        label: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open_app: Some(path.into()),
            copy_text: None,
            dismiss: false,
        }
    }

    /// Action button that copies text to the system clipboard.
    pub fn copy_text(
        id: impl Into<String>,
        label: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open_app: None,
            copy_text: Some(text.into()),
            dismiss: false,
        }
    }

    /// Marks this action as also dismissing the notification after execution.
    pub fn dismiss_after(mut self) -> Self {
        self.dismiss = true;
        self
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        out.push_str(&format!("\"id\":{},", json_str(&self.id)));
        out.push_str(&format!("\"label\":{}", json_str(&self.label)));
        if let Some(ref app) = self.open_app {
            out.push_str(&format!(",\"open_app\":{}", json_str(app)));
        }
        if let Some(ref txt) = self.copy_text {
            out.push_str(&format!(",\"copy_text\":{}", json_str(txt)));
        }
        if self.dismiss {
            out.push_str(",\"dismiss\":true");
        }
        out.push('}');
        out
    }
}

/// Visual & behavioral customization applied to a single notification card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationCustomization {
    pub id: i64,
    pub accent: Option<String>,
    pub badge: Option<String>,
    pub icon: Option<String>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub pinned: Option<bool>,
    pub hidden: Option<bool>,
    pub actions: Vec<NotificationAction>,
}

impl NotificationCustomization {
    pub fn for_id(id: i64) -> Self {
        Self {
            id,
            accent: None,
            badge: None,
            icon: None,
            title: None,
            content: None,
            pinned: None,
            hidden: None,
            actions: Vec::new(),
        }
    }

    pub fn accent(mut self, hex: impl Into<String>) -> Self {
        self.accent = Some(hex.into());
        self
    }

    pub fn badge(mut self, label: impl Into<String>) -> Self {
        self.badge = Some(label.into());
        self
    }

    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn content(mut self, content: impl Into<String>) -> Self {
        self.content = Some(content.into());
        self
    }

    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = Some(pinned);
        self
    }

    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = Some(hidden);
        self
    }

    pub fn action(mut self, action: NotificationAction) -> Self {
        self.actions.push(action);
        self
    }

    pub fn to_json(&self) -> String {
        let mut out = format!("{{\"id\":{}", self.id);
        if let Some(ref a) = self.accent {
            out.push_str(&format!(",\"accent\":{}", json_str(a)));
        }
        if let Some(ref b) = self.badge {
            out.push_str(&format!(",\"badge\":{}", json_str(b)));
        }
        if let Some(ref ic) = self.icon {
            out.push_str(&format!(",\"icon\":{}", json_str(ic)));
        }
        if let Some(ref t) = self.title {
            out.push_str(&format!(",\"title\":{}", json_str(t)));
        }
        if let Some(ref c) = self.content {
            out.push_str(&format!(",\"content\":{}", json_str(c)));
        }
        if let Some(p) = self.pinned {
            out.push_str(&format!(",\"pinned\":{p}"));
        }
        if let Some(h) = self.hidden {
            out.push_str(&format!(",\"hidden\":{h}"));
        }
        if !self.actions.is_empty() {
            out.push_str(",\"actions\":[");
            for (i, act) in self.actions.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&act.to_json());
            }
            out.push(']');
        }
        out.push('}');
        out
    }
}

/// Declarative rule that can be serialized into
/// `/boot/home/config/settings/RenkuShell/notifications.d/*.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationRule {
    pub match_group: Option<String>,
    pub match_source_sig: Option<String>,
    pub match_title_contains: Option<String>,
    pub match_content_contains: Option<String>,
    pub accent: Option<String>,
    pub badge: Option<String>,
    pub icon: Option<String>,
    pub pinned: Option<bool>,
    pub hidden: Option<bool>,
    pub actions: Vec<NotificationAction>,
}

impl NotificationRule {
    pub fn to_json(&self) -> String {
        let mut fields = Vec::new();
        if let Some(ref v) = self.match_group {
            fields.push(format!("\"match_group\":{}", json_str(v)));
        }
        if let Some(ref v) = self.match_source_sig {
            fields.push(format!("\"match_source_sig\":{}", json_str(v)));
        }
        if let Some(ref v) = self.match_title_contains {
            fields.push(format!("\"match_title_contains\":{}", json_str(v)));
        }
        if let Some(ref v) = self.match_content_contains {
            fields.push(format!("\"match_content_contains\":{}", json_str(v)));
        }
        if let Some(ref v) = self.accent {
            fields.push(format!("\"accent\":{}", json_str(v)));
        }
        if let Some(ref v) = self.badge {
            fields.push(format!("\"badge\":{}", json_str(v)));
        }
        if let Some(ref v) = self.icon {
            fields.push(format!("\"icon\":{}", json_str(v)));
        }
        if let Some(p) = self.pinned {
            fields.push(format!("\"pinned\":{p}"));
        }
        if let Some(h) = self.hidden {
            fields.push(format!("\"hidden\":{h}"));
        }
        if !self.actions.is_empty() {
            let acts: Vec<String> = self.actions.iter().map(NotificationAction::to_json).collect();
            fields.push(format!("\"actions\":[{}]", acts.join(",")));
        }
        format!("{{{}}}", fields.join(","))
    }
}

/// Result returned from a custom notification action button callback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionOutcome {
    pub dismiss: bool,
    pub message: Option<String>,
}

impl ActionOutcome {
    pub fn ok() -> Self {
        Self::default()
    }

    pub fn dismiss() -> Self {
        Self {
            dismiss: true,
            message: None,
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = format!("{{\"dismiss\":{}", self.dismiss);
        if let Some(ref msg) = self.message {
            out.push_str(&format!(",\"message\":{}", json_str(msg)));
        }
        out.push('}');
        out
    }
}

/// Trait implemented by executable Notification Center customizer plugins.
pub trait NotificationCustomizer {
    /// Inspects active notifications and returns customizations for matching IDs.
    fn customize(&self, notifications: &[NotificationRecord]) -> Vec<NotificationCustomization>;

    /// Handles a click on a custom [`NotificationAction::plugin`] button.
    fn on_action(
        &self,
        action_id: &str,
        notification_id: i64,
    ) -> Result<ActionOutcome, String> {
        let _ = (action_id, notification_id);
        Ok(ActionOutcome::ok())
    }
}

/// Dispatches CLI arguments (`--customize` with JSON array on `stdin_json`, or
/// `--action <action_id> --id <notif_id>`) for a [`NotificationCustomizer`].
pub fn dispatch_customizer<C: NotificationCustomizer>(
    customizer: &C,
    args: &[String],
    stdin_json: &str,
) -> Result<String, String> {
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--customize" => {
                let records = parse_notification_records(stdin_json);
                let items = customizer.customize(&records);
                let parts: Vec<String> = items
                    .iter()
                    .map(NotificationCustomization::to_json)
                    .collect();
                return Ok(format!("[{}]", parts.join(",")));
            }
            "--action" => {
                let Some(action_id) = args.get(i + 1) else {
                    return Err("missing action id after --action".to_string());
                };
                let mut notif_id: Option<i64> = None;
                let mut j = i + 2;
                while j + 1 < args.len() {
                    if args[j] == "--id" {
                        notif_id = Some(
                            args[j + 1]
                                .parse::<i64>()
                                .map_err(|_| format!("invalid --id value '{}'", args[j + 1]))?,
                        );
                        break;
                    }
                    j += 1;
                }
                let notif_id = notif_id.ok_or_else(|| "missing required --id argument".to_string())?;
                let outcome = customizer.on_action(action_id, notif_id)?;
                return Ok(outcome.to_json());
            }
            _ => i += 1,
        }
    }
    Ok("[]".to_string())
}

/// Main entrypoint for a Notification Center customizer binary.
pub fn run_notification_customizer<C: NotificationCustomizer>(customizer: C) {
    let args: Vec<String> = std::env::args().collect();
    let mut stdin_bytes = Vec::new();
    if args.iter().any(|a| a == "--customize") {
        let _ = std::io::stdin()
            .take(256 * 1024)
            .read_to_end(&mut stdin_bytes);
    }
    let stdin_buf = String::from_utf8_lossy(&stdin_bytes);
    match dispatch_customizer(&customizer, &args, &stdin_buf) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Zero-dependency RFC 8259 JSON encoder & O(N) recursive-descent parser
// ---------------------------------------------------------------------------

const MAX_JSON_DEPTH: usize = 32;
const MAX_PARSED_RECORDS: usize = 512;

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        if self.pos + 4 > self.bytes.len() {
            return None;
        }
        let s = self.src.get(self.pos..self.pos + 4)?;
        let val = u32::from_str_radix(s, 16).ok()?;
        self.pos += 4;
        Some(val)
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos) == Some(&b'\\')
                                    && self.bytes.get(self.pos + 1) == Some(&b'u')
                                {
                                    let saved = self.pos;
                                    self.pos += 2;
                                    if let Some(lo) = self.parse_hex4()
                                        && (0xDC00..=0xDFFF).contains(&lo)
                                    {
                                        let combined =
                                            0x10000 + (((code - 0xD800) << 10) | (lo - 0xDC00));
                                        if let Some(c) = char::from_u32(combined) {
                                            out.push(c);
                                        }
                                    } else {
                                        self.pos = saved;
                                        out.push(char::REPLACEMENT_CHARACTER);
                                    }
                                } else {
                                    out.push(char::REPLACEMENT_CHARACTER);
                                }
                            } else if let Some(c) = char::from_u32(code) {
                                out.push(c);
                            } else {
                                out.push(char::REPLACEMENT_CHARACTER);
                            }
                        }
                        _ => return None,
                    }
                }
                0x00..=0x1F => return None,
                _ => {
                    let start = self.pos;
                    while self.pos < self.bytes.len()
                        && self.bytes[self.pos] != b'"'
                        && self.bytes[self.pos] != b'\\'
                        && self.bytes[self.pos] >= 0x20
                    {
                        self.pos += 1;
                    }
                    out.push_str(self.src.get(start..self.pos)?);
                }
            }
        }
        None
    }

    fn parse_i64(&mut self) -> Option<i64> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(b) = self.peek()
            && b.is_ascii_digit()
        {
            self.pos += 1;
        }
        if self.pos == digits_start {
            self.pos = start;
            return None;
        }
        // Floats / scientific notation are not integers; rewind so skip_value()
        // consumes the entire JSON number cleanly.
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            self.pos = start;
            return None;
        }
        match self.src.get(start..self.pos).and_then(|s| s.parse::<i64>().ok()) {
            Some(v) => Some(v),
            None => {
                self.pos = start;
                None
            }
        }
    }

    fn parse_bool(&mut self) -> Option<bool> {
        if self.src.get(self.pos..)?.starts_with("true") {
            self.pos += 4;
            Some(true)
        } else if self.src.get(self.pos..)?.starts_with("false") {
            self.pos += 5;
            Some(false)
        } else {
            None
        }
    }

    fn skip_value(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_JSON_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(())
            }
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                if self.eat(b'}') {
                    return Some(());
                }
                loop {
                    self.skip_ws();
                    self.parse_string()?;
                    self.skip_ws();
                    if !self.eat(b':') {
                        return None;
                    }
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b'}').then_some(());
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.eat(b']') {
                    return Some(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b']').then_some(());
                }
            }
            b't' => {
                if self.src.get(self.pos..)?.starts_with("true") {
                    self.pos += 4;
                    Some(())
                } else {
                    None
                }
            }
            b'f' => {
                if self.src.get(self.pos..)?.starts_with("false") {
                    self.pos += 5;
                    Some(())
                } else {
                    None
                }
            }
            b'n' => {
                if self.src.get(self.pos..)?.starts_with("null") {
                    self.pos += 4;
                    Some(())
                } else {
                    None
                }
            }
            b'-' | b'0'..=b'9' => {
                if self.peek() == Some(b'-') {
                    self.pos += 1;
                }
                let start = self.pos;
                while let Some(b) = self.peek()
                    && b.is_ascii_digit()
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return None;
                }
                if self.eat(b'.') {
                    let frac = self.pos;
                    while let Some(b) = self.peek()
                        && b.is_ascii_digit()
                    {
                        self.pos += 1;
                    }
                    if self.pos == frac {
                        return None;
                    }
                }
                if matches!(self.peek(), Some(b'e' | b'E')) {
                    self.pos += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.pos += 1;
                    }
                    let exp = self.pos;
                    while let Some(b) = self.peek()
                        && b.is_ascii_digit()
                    {
                        self.pos += 1;
                    }
                    if self.pos == exp {
                        return None;
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    fn parse_record_object(&mut self) -> Result<Option<NotificationRecord>, ()> {
        self.skip_ws();
        if !self.eat(b'{') {
            return Err(());
        }
        let mut id: Option<i64> = None;
        let mut timestamp: i64 = 0;
        let mut kind = String::new();
        let mut group = String::new();
        let mut title = String::new();
        let mut content = String::new();
        let mut source_sig = String::new();
        let mut source_name = String::new();
        let mut read = false;

        self.skip_ws();
        if !self.eat(b'}') {
            loop {
                self.skip_ws();
                let key = self.parse_string().ok_or(())?;
                self.skip_ws();
                if !self.eat(b':') {
                    return Err(());
                }
                self.skip_ws();
                match key.as_str() {
                    "id" => {
                        if let Some(v) = self.parse_i64() {
                            id = Some(v);
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "timestamp" => {
                        if let Some(v) = self.parse_i64() {
                            timestamp = v;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "kind" => {
                        if self.peek() == Some(b'"') {
                            kind = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "group" => {
                        if self.peek() == Some(b'"') {
                            group = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "title" => {
                        if self.peek() == Some(b'"') {
                            title = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "content" => {
                        if self.peek() == Some(b'"') {
                            content = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "source_sig" => {
                        if self.peek() == Some(b'"') {
                            source_sig = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "source_name" => {
                        if self.peek() == Some(b'"') {
                            source_name = self.parse_string().ok_or(())?;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    "read" => {
                        if let Some(v) = self.parse_bool() {
                            read = v;
                        } else {
                            self.skip_value(1).ok_or(())?;
                        }
                    }
                    _ => {
                        self.skip_value(1).ok_or(())?;
                    }
                }
                self.skip_ws();
                if self.eat(b',') {
                    continue;
                }
                if !self.eat(b'}') {
                    return Err(());
                }
                break;
            }
        }

        let Some(id) = id else {
            return Ok(None);
        };
        Ok(Some(NotificationRecord {
            id,
            timestamp,
            kind,
            group,
            title,
            content,
            source_sig,
            source_name,
            read,
        }))
    }

    fn parse_records_array(&mut self) -> Vec<NotificationRecord> {
        let mut records = Vec::new();
        self.skip_ws();
        if !self.eat(b'[') {
            return records;
        }
        self.skip_ws();
        if self.eat(b']') {
            return records;
        }
        while records.len() < MAX_PARSED_RECORDS {
            self.skip_ws();
            if self.peek() == Some(b'{') {
                match self.parse_record_object() {
                    Ok(Some(rec)) => records.push(rec),
                    Ok(None) => {}
                    Err(()) => break,
                }
            } else if self.skip_value(1).is_none() {
                break;
            }
            self.skip_ws();
            if self.eat(b',') {
                continue;
            }
            break;
        }
        records
    }
}

/// Parses a JSON array of notification record objects in O(N) time without
/// external crates.
pub fn parse_notification_records(input: &str) -> Vec<NotificationRecord> {
    JsonParser::new(input).parse_records_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DemoWidget;
    impl ControlCenterWidget for DemoWidget {
        fn render(&self) -> WidgetSpec {
            WidgetSpec::toggle("caffeinate", "Keep Awake", "Off", false)
                .icon("bolt")
                .accent("#d97706")
                .order(20)
        }

        fn on_action(
            &self,
            action_id: &str,
            value: Option<f32>,
        ) -> Result<Option<WidgetSpec>, String> {
            match action_id {
                "toggle" => Ok(Some(
                    WidgetSpec::toggle("caffeinate", "Keep Awake", "Active", true)
                        .icon("bolt")
                        .accent("#d97706"),
                )),
                "set" => Ok(Some(WidgetSpec::slider(
                    "fan",
                    "Fan Speed",
                    value.unwrap_or(0.5),
                    "50%",
                ))),
                other => Err(format!("unknown action {other}")),
            }
        }
    }

    struct DemoCustomizer;
    impl NotificationCustomizer for DemoCustomizer {
        fn customize(&self, notifications: &[NotificationRecord]) -> Vec<NotificationCustomization> {
            notifications
                .iter()
                .filter(|n| n.group == "CI")
                .map(|n| {
                    NotificationCustomization::for_id(n.id)
                        .accent("#2d9f68")
                        .badge("Build")
                        .icon("terminal")
                        .pinned(true)
                        .action(NotificationAction::plugin("open-log", "Open Log").dismiss_after())
                })
                .collect()
        }

        fn on_action(&self, action_id: &str, notification_id: i64) -> Result<ActionOutcome, String> {
            if action_id == "open-log" && notification_id == 42 {
                Ok(ActionOutcome::dismiss())
            } else {
                Err("unexpected".into())
            }
        }
    }

    #[test]
    fn dispatches_widget_render_and_actions() {
        let w = DemoWidget;
        let rendered = dispatch_widget(&w, &["bin".into(), "--render".into()]).unwrap();
        assert!(rendered.contains("\"id\":\"caffeinate\""));
        assert!(rendered.contains("\"kind\":\"toggle\""));
        assert!(rendered.contains("\"active\":false"));
        assert!(rendered.contains("\"order\":20"));

        let toggled = dispatch_widget(
            &w,
            &["bin".into(), "--action".into(), "toggle".into()],
        )
        .unwrap();
        assert!(toggled.contains("\"active\":true"));

        let slid = dispatch_widget(
            &w,
            &[
                "bin".into(),
                "--action".into(),
                "set".into(),
                "--value".into(),
                "0.75".into(),
            ],
        )
        .unwrap();
        assert!(slid.contains("\"value\":0.7500"));
    }

    #[test]
    fn dispatches_notification_customizer_and_parses_escaped_records() {
        let c = DemoCustomizer;
        let stdin = r#"[{"id":42,"timestamp":1700000,"kind":"information","group":"CI","title":"Build \"OK\"","content":"Line1\nLine2","source_sig":"app/ci","source_name":"CI","read":false}]"#;
        let parsed = parse_notification_records(stdin);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Build \"OK\"");
        assert_eq!(parsed[0].content, "Line1\nLine2");

        let out = dispatch_customizer(&c, &["bin".into(), "--customize".into()], stdin).unwrap();
        assert!(out.contains("\"id\":42"));
        assert!(out.contains("\"accent\":\"#2d9f68\""));
        assert!(out.contains("\"badge\":\"Build\""));
        assert!(out.contains("\"pinned\":true"));
        assert!(out.contains("\"id\":\"open-log\""));

        let act = dispatch_customizer(
            &c,
            &[
                "bin".into(),
                "--action".into(),
                "open-log".into(),
                "--id".into(),
                "42".into(),
            ],
            "",
        )
        .unwrap();
        assert!(act.contains("\"dismiss\":true"));
    }

    #[test]
    fn serializes_today_widget_surface_cleanly() {
        let card = WidgetSpec::today_card("uptime", "System Uptime", "RenkuOS", "3h 14m")
            .icon("cpu")
            .accent("#2d7fd4");
        let json = card.to_json();
        assert!(json.contains("\"surface\":\"today\""));
        assert!(json.contains("\"value_label\":\"3h 14m\""));

        let both = WidgetSpec::toggle("vpn", "VPN", "Connected", true)
            .surface(WidgetSurface::Both);
        assert!(both.to_json().contains("\"surface\":\"both\""));
    }

    #[test]
    fn decodes_utf16_surrogate_pairs_and_serializes_explicit_false_flags() {
        let stdin = r#"[{"id":7,"timestamp":1,"kind":"information","group":"Chat","title":"Launch \uD83D\uDE80","content":"Hi \uD83D\uDE00","source_sig":"app/chat","source_name":"Chat","read":false}]"#;
        let parsed = parse_notification_records(stdin);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Launch 🚀");
        assert_eq!(parsed[0].content, "Hi 😀");

        let unpin = NotificationCustomization::for_id(7)
            .pinned(false)
            .hidden(false)
            .to_json();
        assert!(unpin.contains("\"pinned\":false"));
        assert!(unpin.contains("\"hidden\":false"));

        // Default unset flags remain omitted
        let minimal = NotificationCustomization::for_id(7).to_json();
        assert!(!minimal.contains("\"pinned\""));
        assert!(!minimal.contains("\"hidden\""));
    }

    #[test]
    fn parser_ignores_spoofed_fields_in_strings_and_nested_objects() {
        let stdin = r#"[{"meta":{"id":999,"title":"fake"},"content":"see \"id\":888 and {\"id\":777}","id":42,"timestamp":123,"kind":"info","group":"CI","title":"Real","source_sig":"app/ci","source_name":"CI","read":true}]"#;
        let parsed = parse_notification_records(stdin);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 42);
        assert_eq!(parsed[0].title, "Real");
        assert_eq!(parsed[0].content, "see \"id\":888 and {\"id\":777}");
        assert!(parsed[0].read);
    }

    #[test]
    fn parser_rejects_excessive_nesting_without_stack_overflow() {
        let deep = format!(
            "[{{\"extra\":{}{},\"id\":1}}]",
            "[".repeat(128),
            "]".repeat(128)
        );
        let parsed = parse_notification_records(&deep);
        assert!(parsed.is_empty());
    }

    #[test]
    fn customizer_action_rejects_missing_or_invalid_id() {
        let c = DemoCustomizer;
        let missing = dispatch_customizer(
            &c,
            &["bin".into(), "--action".into(), "open-log".into()],
            "",
        );
        assert!(missing.is_err());

        let invalid = dispatch_customizer(
            &c,
            &[
                "bin".into(),
                "--action".into(),
                "open-log".into(),
                "--id".into(),
                "not-a-number".into(),
            ],
            "",
        );
        assert!(invalid.is_err());
    }

    #[test]
    fn parser_skips_objects_with_missing_float_or_overflow_id_without_truncating() {
        let stdin = r#"[
            {"id": 1.5, "timestamp": 100, "title": "float-id"},
            {"id": 99999999999999999999999, "timestamp": 1e5, "title": "overflow-id"},
            {"title": "missing-id", "group": "Sys"},
            {"id": 42, "timestamp": 1700000.5, "kind": "info", "group": "CI", "title": "Kept", "content": "OK", "source_sig": "app/ci", "source_name": "CI", "read": false}
        ]"#;
        let parsed = parse_notification_records(stdin);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 42);
        assert_eq!(parsed[0].timestamp, 0);
        assert_eq!(parsed[0].title, "Kept");
    }

    #[test]
    fn trailing_action_flag_without_argument_returns_error() {
        let w = DemoWidget;
        assert!(dispatch_widget(&w, &["bin".into(), "--action".into()]).is_err());

        let c = DemoCustomizer;
        assert!(dispatch_customizer(&c, &["bin".into(), "--action".into()], "").is_err());
    }

    struct DemoPrivacy;

    impl PrivacyElement for DemoPrivacy {
        fn render(&self) -> PrivacyCategorySpec {
            PrivacyCategorySpec::new(
                "microphone",
                "Microphone",
                "Choose which apps can record audio.",
            )
            .icon("speaker")
            .order(20)
            .entry(PrivacyAppEntry::new("/boot/system/apps/SoundRecorder", true).active(true))
            .denied(PrivacyDeniedRequest::new("/boot/system/apps/WebPositive", 1700))
        }

        fn on_action(
            &self,
            action: &PrivacyAction,
        ) -> Result<Option<PrivacyCategorySpec>, String> {
            let mut spec = self.render();
            match action {
                PrivacyAction::Allow(p) => {
                    spec.entries.push(PrivacyAppEntry::new(p, true));
                    spec.recent_denied.retain(|d| d.path != *p);
                }
                PrivacyAction::Revoke(p) => {
                    for e in &mut spec.entries {
                        if e.path == *p {
                            e.allowed = false;
                            e.active = false;
                        }
                    }
                }
                PrivacyAction::Remove(p) => {
                    spec.entries.retain(|e| e.path != *p);
                }
            }
            Ok(Some(spec))
        }
    }

    #[test]
    fn dispatches_privacy_element_render_and_actions() {
        let p = DemoPrivacy;
        let rendered = dispatch_privacy_element(&p, &["bin".into(), "--render".into()]).unwrap();
        assert!(rendered.contains("\"id\":\"microphone\""));
        assert!(rendered.contains("\"title\":\"Microphone\""));
        assert!(rendered.contains("\"active\":true"));
        assert!(rendered.contains("/boot/system/apps/WebPositive"));

        let allowed = dispatch_privacy_element(
            &p,
            &[
                "bin".into(),
                "--action".into(),
                "allow".into(),
                "--app".into(),
                "/boot/system/apps/WebPositive".into(),
            ],
        )
        .unwrap();
        assert!(allowed.contains("\"recent_denied\":[]"));

        let revoked = dispatch_privacy_element(
            &p,
            &[
                "bin".into(),
                "--action".into(),
                "revoke".into(),
                "--app".into(),
                "/boot/system/apps/SoundRecorder".into(),
            ],
        )
        .unwrap();
        assert!(revoked.contains("\"allowed\":false"));

        // Missing --app or unsupported action fails cleanly
        assert!(
            dispatch_privacy_element(&p, &["bin".into(), "--action".into(), "allow".into()])
                .is_err()
        );
        assert!(
            dispatch_privacy_element(
                &p,
                &[
                    "bin".into(),
                    "--action".into(),
                    "wipe".into(),
                    "--app".into(),
                    "/boot/system/apps/Cast".into(),
                ]
            )
            .is_err()
        );
    }
}
