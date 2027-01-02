// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

use gpui::{
    App, Bounds, Context, Div, FocusHandle, FontWeight, ImageSource, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Render,
    RenderImage, ScrollDelta, ScrollEvent, SharedString, Styled, Window, canvas, div, img, px, rgb,
    rgba,
};
use renku_kit::{
    B_DARKEN_2_TINT, ButtonStyle, ControlState, HaikuTheme, ScrollBarState, TextInputKeyResult,
    TextInputState, renku_button, renku_button_with_state, renku_checkbox, renku_group_frame,
    renku_password_control, renku_separator, renku_separator_vertical, renku_text_control,
    renku_vertical_scrollbar, tint_color,
};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::media_thumb::bgra_to_render_image;
use renku_shell::plugins::{self, PrivacyPluginCategory};
use renku_shell::privacy::{
    self, ActiveCaptureSession, CaptureRuntimeState, DeniedCaptureRequest, InstalledApp,
    PrivacyCapability, ScreenCapturePolicy, SystemPrivacyState, display_name_for_path,
    format_relative_time, location_for_path, location_label,
};
use renku_shell::privacy_ffi;
use renku_shell::status::{blend_rgb, contrast_on, current_unix_secs, ensure_white_text_accent};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

type FileStamp = (Option<SystemTime>, u64, u64);
pub type SetEnabledOverrideFn = Rc<dyn Fn(bool, &str) -> Result<(), String>>;

pub const BASE_WINDOW_WIDTH: f32 = 700.0;
pub const BASE_WINDOW_HEIGHT: f32 = 470.0;

pub struct PrivacyConfig {
    pub policy_path: PathBuf,
    pub state_path: PathBuf,
    pub demo_state: bool,
    pub installed_apps_override: Option<Vec<InstalledApp>>,
    pub plugin_dirs_override: Option<Vec<PathBuf>>,
    pub enable_live_poll: bool,
    pub use_system_privacy: bool,
    pub show_not_installed_banner: bool,
    pub initial_capability: Option<PrivacyCapability>,
    pub system_state_override: Option<SystemPrivacyState>,
    pub set_enabled_override: Option<SetEnabledOverrideFn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ActivePrivacyCategory {
    System(PrivacyCapability),
    Plugin(String),
}

#[derive(Debug, Clone)]
struct DisplayAppRow {
    path: String,
    name: String,
    subtitle: String,
    allowed: bool,
    active: bool,
}

#[derive(Debug, Clone)]
struct DisplayDeniedRow {
    path: String,
    at_sec: u64,
    hash_changed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct FeedbackBanner {
    pub text: String,
    pub is_error: bool,
}

pub struct PrivacyView {
    pub(crate) theme: HaikuTheme,
    pub(crate) catalog: Catalog,
    pub(crate) config: PrivacyConfig,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) active_category: ActivePrivacyCategory,
    pub(crate) plugin_categories: Vec<PrivacyPluginCategory>,
    pub(crate) policy: ScreenCapturePolicy,
    pub(crate) runtime_state: CaptureRuntimeState,
    pub(crate) system_state: SystemPrivacyState,
    pub(crate) selected_path: Option<String>,
    pub(crate) scrollbar: ScrollBarState,
    pub(crate) scrollbar_travel_px: f32,

    pub(crate) picker_open: bool,
    pub(crate) picker_apps: Vec<InstalledApp>,
    pub(crate) picker_query: TextInputState,
    pub(crate) picker_selected_path: Option<String>,
    pub(crate) picker_scrollbar: ScrollBarState,
    pub(crate) picker_scrollbar_travel_px: f32,

    pub(crate) pause_modal_open: bool,
    pub(crate) pause_password: TextInputState,
    pub(crate) pause_error: Option<String>,

    pub(crate) feedback: Option<FeedbackBanner>,
    pub(crate) icon_cache: HashMap<String, Option<Arc<RenderImage>>>,
    pub(crate) stale_images: Vec<Arc<RenderImage>>,
    pub(crate) last_policy_stamp: Option<FileStamp>,
    pub(crate) last_state_stamp: Option<FileStamp>,
    pub(crate) element_rects: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
}

impl PrivacyView {
    pub fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        config: PrivacyConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let (policy, system_state, initial_feedback) = if config.use_system_privacy {
            if let Some(ref st) = config.system_state_override {
                (
                    ScreenCapturePolicy {
                        version: privacy::POLICY_VERSION,
                        apps: Vec::new(),
                    },
                    st.clone(),
                    None,
                )
            } else {
                match privacy::load_system_privacy_state() {
                    Ok(st) => (
                        ScreenCapturePolicy {
                            version: privacy::POLICY_VERSION,
                            apps: Vec::new(),
                        },
                        st,
                        None,
                    ),
                    Err(err) => (
                        ScreenCapturePolicy {
                            version: privacy::POLICY_VERSION,
                            apps: Vec::new(),
                        },
                        SystemPrivacyState::default(),
                        Some(FeedbackBanner {
                            text: format!("{}: {err}", catalog.tr("Could not read settings")),
                            is_error: true,
                        }),
                    ),
                }
            }
        } else {
            match privacy::load_policy(&config.policy_path) {
                Ok(p) => (p, SystemPrivacyState::default(), None),
                Err(err) => (
                    // Fail closed on corrupted or unsafe policy files: never auto-grant defaults.
                    ScreenCapturePolicy {
                        version: privacy::POLICY_VERSION,
                        apps: Vec::new(),
                    },
                    SystemPrivacyState::default(),
                    Some(FeedbackBanner {
                        text: format!("{}: {err}", catalog.tr("Could not read settings")),
                        is_error: true,
                    }),
                ),
            }
        };
        let runtime_state = if config.demo_state {
            demo_runtime_state()
        } else {
            privacy::load_capture_state(&config.state_path)
        };
        let initial_cap = if config.use_system_privacy {
            config
                .initial_capability
                .unwrap_or(PrivacyCapability::ScreenRecording)
        } else {
            PrivacyCapability::ScreenRecording
        };
        let selected_path = if config.use_system_privacy {
            system_state
                .entries_for(initial_cap)
                .first()
                .map(|e| e.path.clone())
        } else {
            policy.apps.first().map(|e| e.path.clone())
        };
        let last_policy_stamp = file_stamp(&config.policy_path);
        let last_state_stamp = file_stamp(&config.state_path);
        let plugin_categories = match &config.plugin_dirs_override {
            Some(dirs) => plugins::load_privacy_elements_from(dirs),
            None => plugins::load_privacy_elements(),
        };

        let view = Self {
            theme,
            catalog,
            config,
            focus_handle,
            active_category: ActivePrivacyCategory::System(initial_cap),
            plugin_categories,
            policy,
            runtime_state,
            system_state,
            selected_path,
            scrollbar: ScrollBarState::new(),
            scrollbar_travel_px: 120.0,
            picker_open: false,
            picker_apps: Vec::new(),
            picker_query: TextInputState::default(),
            picker_selected_path: None,
            picker_scrollbar: ScrollBarState::new(),
            picker_scrollbar_travel_px: 120.0,
            pause_modal_open: false,
            pause_password: TextInputState::new_password(),
            pause_error: None,
            feedback: initial_feedback,
            icon_cache: HashMap::new(),
            stale_images: Vec::new(),
            last_policy_stamp,
            last_state_stamp,
            element_rects: Rc::new(RefCell::new(HashMap::new())),
        };

        if view.config.enable_live_poll {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(2))
                        .await;
                    let keep_going = this
                        .update(cx, |view, cx| {
                            if view.refresh_live_state_if_changed() {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }

        view
    }

    pub(crate) fn refresh_live_state_if_changed(&mut self) -> bool {
        let mut changed = false;
        let next_theme = HaikuTheme::from_system();
        if next_theme.panel_bg != self.theme.panel_bg
            || next_theme.control_highlight != self.theme.control_highlight
            || next_theme.plain_font_size != self.theme.plain_font_size
        {
            self.theme = next_theme;
            changed = true;
        }

        if self.config.use_system_privacy {
            if let Ok(next_state) = privacy::load_system_privacy_state()
                && next_state != self.system_state
            {
                self.system_state = next_state;
                self.sync_selection();
                changed = true;
            }
            return changed;
        }

        let pol_stamp = file_stamp(&self.config.policy_path);
        if pol_stamp != self.last_policy_stamp {
            self.last_policy_stamp = pol_stamp;
            if let Ok(reloaded) = privacy::load_policy(&self.config.policy_path) {
                self.policy = reloaded;
                self.sync_selection();
                changed = true;
            }
        }

        if !self.config.demo_state {
            let st_stamp = file_stamp(&self.config.state_path);
            if st_stamp != self.last_state_stamp {
                self.last_state_stamp = st_stamp;
                let next_state = privacy::load_capture_state(&self.config.state_path);
                if next_state != self.runtime_state {
                    self.runtime_state = next_state;
                    changed = true;
                }
            }
        }

        changed
    }

    fn active_plugin(&self) -> Option<&PrivacyPluginCategory> {
        let ActivePrivacyCategory::Plugin(ref id) = self.active_category else {
            return None;
        };
        self.plugin_categories.iter().find(|p| &p.id == id)
    }

    fn current_entry_paths(&self) -> Vec<String> {
        match &self.active_category {
            ActivePrivacyCategory::System(cap) => {
                if self.config.use_system_privacy {
                    self.system_state
                        .entries_for(*cap)
                        .into_iter()
                        .map(|e| e.path.clone())
                        .collect()
                } else {
                    self.policy.apps.iter().map(|e| e.path.clone()).collect()
                }
            }
            ActivePrivacyCategory::Plugin(id) => self
                .plugin_categories
                .iter()
                .find(|p| &p.id == id)
                .map(|p| p.entries.iter().map(|e| e.path.clone()).collect())
                .unwrap_or_default(),
        }
    }

    fn is_allowed_in_active_category(&self, path: &str) -> bool {
        match &self.active_category {
            ActivePrivacyCategory::System(cap) => {
                if self.config.use_system_privacy {
                    self.system_state.is_allowed(*cap, path)
                } else {
                    self.policy.is_allowed(path)
                }
            }
            ActivePrivacyCategory::Plugin(id) => self
                .plugin_categories
                .iter()
                .find(|p| &p.id == id)
                .is_some_and(|p| p.is_allowed(path)),
        }
    }

    fn active_category_allows_add(&self) -> bool {
        match &self.active_category {
            ActivePrivacyCategory::System(_) => {
                !self.config.use_system_privacy || self.system_state.supported
            }
            ActivePrivacyCategory::Plugin(_) => {
                self.active_plugin().is_none_or(|p| p.allow_add_app)
            }
        }
    }

    pub(crate) fn select_category(
        &mut self,
        category: ActivePrivacyCategory,
        cx: &mut Context<Self>,
    ) {
        if self.active_category == category {
            return;
        }
        self.active_category = category;
        self.scrollbar = ScrollBarState::new();
        self.feedback = None;
        self.selected_path = self.current_entry_paths().into_iter().next();
        cx.notify();
    }

    fn sync_selection(&mut self) {
        let paths = self.current_entry_paths();
        if let Some(ref sel) = self.selected_path {
            if !paths.iter().any(|p| p == sel) {
                self.selected_path = paths.into_iter().next();
            }
        } else {
            self.selected_path = paths.into_iter().next();
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let sel = self.selected_path.as_deref()?;
        self.current_entry_paths().iter().position(|p| p == sel)
    }

    fn apply_plugin_action(
        &mut self,
        plugin_id: &str,
        action: &str,
        app_path: &str,
        success_message: String,
    ) {
        let Some(idx) = self.plugin_categories.iter().position(|p| p.id == plugin_id) else {
            return;
        };
        let plugin_path = self.plugin_categories[idx].plugin_path.clone();
        match plugins::run_privacy_plugin_action(&plugin_path, action, app_path) {
            Ok(updated) => {
                self.plugin_categories[idx] = updated;
                if action != "remove" {
                    self.selected_path = Some(app_path.to_string());
                } else {
                    self.sync_selection();
                }
                if let Some(sel_idx) = self.selected_index() {
                    self.scrollbar.ensure_visible(sel_idx);
                }
                self.feedback = Some(FeedbackBanner {
                    text: success_message,
                    is_error: false,
                });
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: format!("{}: {err}", self.catalog.tr("Could not save settings")),
                    is_error: true,
                });
            }
        }
    }

    fn persist_policy(&mut self, success_message: String) -> bool {
        match privacy::save_and_notify(&self.config.policy_path, &self.policy) {
            Ok(_reloaded) => {
                self.last_policy_stamp = file_stamp(&self.config.policy_path);
                self.feedback = Some(FeedbackBanner {
                    text: success_message,
                    is_error: false,
                });
                true
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: format!("{}: {err}", self.catalog.tr("Could not save settings")),
                    is_error: true,
                });
                false
            }
        }
    }

    fn apply_system_policy_set(
        &mut self,
        cap: PrivacyCapability,
        path: &str,
        allowed: bool,
        success_message: String,
    ) {
        match privacy_ffi::set_policy(path, cap, allowed) {
            Ok(()) => {
                if let Ok(reloaded) = privacy::load_system_privacy_state() {
                    self.system_state = reloaded;
                } else {
                    self.system_state
                        .recent_denied
                        .retain(|d| !(d.capability == cap && d.path == path));
                }
                self.selected_path = Some(path.to_string());
                if let Some(idx) = self.selected_index() {
                    self.scrollbar.ensure_visible(idx);
                }
                self.feedback = Some(FeedbackBanner {
                    text: success_message,
                    is_error: false,
                });
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: format!("{}: {err}", self.catalog.tr("Could not save settings")),
                    is_error: true,
                });
            }
        }
    }

    pub(crate) fn toggle_app(&mut self, path: &str, cx: &mut Context<Self>) {
        if let ActivePrivacyCategory::Plugin(id) = self.active_category.clone() {
            let next_allowed = !self.is_allowed_in_active_category(path);
            let action = if next_allowed { "allow" } else { "revoke" };
            let name = display_name_for_path(path);
            let msg = if next_allowed {
                format!("{} — {name}", self.catalog.tr("Access allowed"))
            } else {
                format!("{} — {name}", self.catalog.tr("Access revoked"))
            };
            self.apply_plugin_action(&id, action, path, msg);
            cx.notify();
            return;
        }
        if self.config.use_system_privacy {
            if !self.system_state.supported {
                return;
            }
            if let ActivePrivacyCategory::System(cap) = self.active_category {
                let next_allowed = !self.system_state.is_allowed(cap, path);
                let name = display_name_for_path(path);
                let msg = if next_allowed {
                    format!("{} — {name}", self.catalog.tr("Access allowed"))
                } else {
                    format!("{} — {name}", self.catalog.tr("Access revoked"))
                };
                self.apply_system_policy_set(cap, path, next_allowed, msg);
                cx.notify();
                return;
            }
        }
        let prev_policy = self.policy.clone();
        let prev_selected = self.selected_path.clone();
        let next_allowed = !self.policy.is_allowed(path);
        match self.policy.set_allowed(path, next_allowed) {
            Ok(true) => {
                self.selected_path = Some(path.to_string());
                let name = display_name_for_path(path);
                let msg = if next_allowed {
                    format!("{} — {name}", self.catalog.tr("Screen sharing allowed"))
                } else {
                    format!("{} — {name}", self.catalog.tr("Access revoked"))
                };
                if !self.persist_policy(msg) {
                    self.policy = prev_policy;
                    self.selected_path = prev_selected;
                }
                cx.notify();
            }
            Ok(false) => {}
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: err,
                    is_error: true,
                });
                cx.notify();
            }
        }
    }

    pub(crate) fn allow_denied_app(&mut self, path: &str, cx: &mut Context<Self>) {
        if let ActivePrivacyCategory::Plugin(id) = self.active_category.clone() {
            let name = display_name_for_path(path);
            let msg = format!("{} — {name}", self.catalog.tr("Access allowed"));
            self.apply_plugin_action(&id, "allow", path, msg);
            cx.notify();
            return;
        }
        if self.config.use_system_privacy {
            if !self.system_state.supported {
                return;
            }
            if let ActivePrivacyCategory::System(cap) = self.active_category {
                let name = display_name_for_path(path);
                let msg = format!("{} — {name}", self.catalog.tr("Access allowed"));
                self.apply_system_policy_set(cap, path, true, msg);
                cx.notify();
                return;
            }
        }
        let prev_policy = self.policy.clone();
        let prev_selected = self.selected_path.clone();
        let prev_denied = self.runtime_state.recent_denied.clone();
        match self.policy.set_allowed(path, true) {
            Ok(_) => {
                self.selected_path = Some(path.to_string());
                self.runtime_state.recent_denied.retain(|d| d.path != path);
                let name = display_name_for_path(path);
                let msg = format!("{} — {name}", self.catalog.tr("Screen sharing allowed"));
                if !self.persist_policy(msg) {
                    self.policy = prev_policy;
                    self.selected_path = prev_selected;
                    self.runtime_state.recent_denied = prev_denied;
                } else if let Some(idx) = self.selected_index() {
                    self.scrollbar.ensure_visible(idx);
                }
                cx.notify();
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: err,
                    is_error: true,
                });
                cx.notify();
            }
        }
    }

    pub(crate) fn deny_denied_app(&mut self, path: &str, cx: &mut Context<Self>) {
        if let ActivePrivacyCategory::Plugin(id) = self.active_category.clone() {
            let name = display_name_for_path(path);
            let msg = format!("{} — {name}", self.catalog.tr("Access denied"));
            self.apply_plugin_action(&id, "revoke", path, msg);
            cx.notify();
            return;
        }
        if self.config.use_system_privacy {
            if !self.system_state.supported {
                return;
            }
            if let ActivePrivacyCategory::System(cap) = self.active_category {
                let name = display_name_for_path(path);
                let msg = format!("{} — {name}", self.catalog.tr("Access denied"));
                if self.config.system_state_override.is_some() {
                    self.system_state
                        .recent_denied
                        .retain(|d| !(d.capability == cap && d.path == path));
                    if let Some(existing) = self
                        .system_state
                        .entries
                        .iter_mut()
                        .find(|e| e.capability == cap && e.path == path)
                    {
                        existing.allowed = false;
                    } else {
                        self.system_state.entries.push(privacy::SystemPrivacyEntry {
                            path: path.to_string(),
                            sha256: String::new(),
                            capability: cap,
                            allowed: false,
                            updated_at: 0,
                        });
                    }
                    self.selected_path = Some(path.to_string());
                    self.feedback = Some(FeedbackBanner {
                        text: msg,
                        is_error: false,
                    });
                } else {
                    self.apply_system_policy_set(cap, path, false, msg);
                }
                cx.notify();
                return;
            }
        }
        let prev_policy = self.policy.clone();
        let prev_selected = self.selected_path.clone();
        let prev_denied = self.runtime_state.recent_denied.clone();
        match self.policy.set_allowed(path, false) {
            Ok(_) => {
                self.selected_path = Some(path.to_string());
                self.runtime_state.recent_denied.retain(|d| d.path != path);
                let name = display_name_for_path(path);
                let msg = format!("{} — {name}", self.catalog.tr("Access denied"));
                if !self.persist_policy(msg) {
                    self.policy = prev_policy;
                    self.selected_path = prev_selected;
                    self.runtime_state.recent_denied = prev_denied;
                } else if let Some(idx) = self.selected_index() {
                    self.scrollbar.ensure_visible(idx);
                }
                cx.notify();
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: err,
                    is_error: true,
                });
                cx.notify();
            }
        }
    }

    pub(crate) fn remove_selected_app(&mut self, cx: &mut Context<Self>) {
        if !self.active_category_allows_add() {
            return;
        }
        let Some(path) = self.selected_path.clone() else {
            return;
        };
        if let ActivePrivacyCategory::Plugin(id) = self.active_category.clone() {
            let name = display_name_for_path(&path);
            let msg = format!("{} — {name}", self.catalog.tr("Removed"));
            self.apply_plugin_action(&id, "remove", &path, msg);
            cx.notify();
            return;
        }
        if self.config.use_system_privacy {
            if !self.system_state.supported {
                return;
            }
            if let ActivePrivacyCategory::System(cap) = self.active_category {
                match privacy_ffi::remove_policy(&path, cap) {
                    Ok(()) => {
                        if let Ok(reloaded) = privacy::load_system_privacy_state() {
                            self.system_state = reloaded;
                        }
                        self.sync_selection();
                        let name = display_name_for_path(&path);
                        self.feedback = Some(FeedbackBanner {
                            text: format!("{} — {name}", self.catalog.tr("Removed")),
                            is_error: false,
                        });
                    }
                    Err(err) => {
                        self.feedback = Some(FeedbackBanner {
                            text: format!("{}: {err}", self.catalog.tr("Could not save settings")),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
                return;
            }
        }
        let prev_policy = self.policy.clone();
        let prev_selected = self.selected_path.clone();
        let old_idx = self.selected_index().unwrap_or(0);
        if self.policy.remove(&path) {
            if self.policy.apps.is_empty() {
                self.selected_path = None;
            } else {
                let next_idx = old_idx.min(self.policy.apps.len() - 1);
                self.selected_path = Some(self.policy.apps[next_idx].path.clone());
            }
            let name = display_name_for_path(&path);
            let msg = format!("{} — {name}", self.catalog.tr("Removed"));
            if !self.persist_policy(msg) {
                self.policy = prev_policy;
                self.selected_path = prev_selected;
            }
            cx.notify();
        }
    }

    pub(crate) fn open_picker(&mut self, cx: &mut Context<Self>) {
        if !self.active_category_allows_add() {
            return;
        }
        self.picker_apps = self
            .config
            .installed_apps_override
            .clone()
            .unwrap_or_else(privacy::discover_installed_apps);
        self.picker_query.clear();
        self.picker_scrollbar = ScrollBarState::new();
        self.picker_open = true;
        self.sync_picker_selection();
        self.picker_query.ensure_caret_blink(true, cx);
        cx.notify();
    }

    pub(crate) fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker_open = false;
        self.picker_query.clear();
        self.picker_selected_path = None;
        cx.notify();
    }

    pub(crate) fn open_pause_modal(&mut self, cx: &mut Context<Self>) {
        if !self.config.use_system_privacy || !self.system_state.enabled {
            return;
        }
        self.pause_password.zeroize_clear();
        self.pause_error = None;
        self.pause_modal_open = true;
        self.pause_password.ensure_caret_blink(true, cx);
        cx.notify();
    }

    pub(crate) fn close_pause_modal(&mut self, cx: &mut Context<Self>) {
        self.pause_modal_open = false;
        self.pause_password.zeroize_clear();
        self.pause_password.ensure_caret_blink(false, cx);
        self.pause_error = None;
        cx.notify();
    }

    pub(crate) fn submit_pause_password(&mut self, cx: &mut Context<Self>) {
        let mut password = self.pause_password.text().to_string();
        let res = if let Some(ref handler) = self.config.set_enabled_override {
            handler(false, &password)
        } else {
            privacy_ffi::set_enabled(false, &password)
        };
        privacy_ffi::zeroize_string(&mut password);
        self.pause_password.zeroize_clear();

        match res {
            Ok(()) => {
                self.pause_modal_open = false;
                self.pause_password.ensure_caret_blink(false, cx);
                self.pause_error = None;
                self.system_state.enabled = false;
                if self.config.system_state_override.is_none()
                    && let Ok(reloaded) = privacy::load_system_privacy_state()
                {
                    self.system_state = reloaded;
                }
                self.feedback = Some(FeedbackBanner {
                    text: self.catalog.tr("Privacy protection paused").to_string(),
                    is_error: false,
                });
            }
            Err(err) => {
                self.pause_error = Some(err);
                self.pause_password.ensure_caret_blink(true, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn enable_protection(&mut self, cx: &mut Context<Self>) {
        let res = if let Some(ref handler) = self.config.set_enabled_override {
            handler(true, "")
        } else {
            privacy_ffi::set_enabled(true, "")
        };
        match res {
            Ok(()) => {
                self.system_state.enabled = true;
                if self.config.system_state_override.is_none()
                    && let Ok(reloaded) = privacy::load_system_privacy_state()
                {
                    self.system_state = reloaded;
                }
                self.feedback = Some(FeedbackBanner {
                    text: self.catalog.tr("Privacy protection enabled").to_string(),
                    is_error: false,
                });
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner {
                    text: format!("{}: {err}", self.catalog.tr("Could not save settings")),
                    is_error: true,
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn filtered_picker_apps(&self) -> Vec<&InstalledApp> {
        let q = self.picker_query.text().trim().to_ascii_lowercase();
        self.picker_apps
            .iter()
            .filter(|app| !self.is_allowed_in_active_category(&app.path))
            .filter(|app| {
                q.is_empty()
                    || app.name.to_ascii_lowercase().contains(&q)
                    || app.path.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    fn sync_picker_selection(&mut self) {
        let filtered_paths: Vec<String> = self
            .filtered_picker_apps()
            .into_iter()
            .map(|a| a.path.clone())
            .collect();
        if let Some(ref sel) = self.picker_selected_path {
            if !filtered_paths.iter().any(|p| p == sel) {
                self.picker_selected_path = filtered_paths.first().cloned();
            }
        } else {
            self.picker_selected_path = filtered_paths.first().cloned();
        }
    }

    pub(crate) fn add_selected_picker_app(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.picker_selected_path.clone() else {
            return;
        };
        self.picker_open = false;
        self.picker_query.clear();
        self.allow_denied_app(&path, cx);
    }

    fn icon_for_app(&mut self, path: &str, dim: u32) -> Option<Arc<RenderImage>> {
        if let Some(cached) = self.icon_cache.get(path) {
            return cached.clone();
        }
        let loaded = bridge::load_path_icon_bgra(path, dim)
            .and_then(|bgra| bgra_to_render_image(bgra, dim, dim));
        if self.icon_cache.len() >= 128 {
            for (_, v) in self.icon_cache.drain() {
                if let Some(img) = v {
                    self.stale_images.push(img);
                }
            }
        }
        self.icon_cache.insert(path.to_string(), loaded.clone());
        loaded
    }

    fn move_main_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let paths = self.current_entry_paths();
        if paths.is_empty() {
            return;
        }
        let cur = self.selected_index().unwrap_or(0);
        let next = cur.saturating_add_signed(delta).min(paths.len() - 1);
        self.selected_path = Some(paths[next].clone());
        self.scrollbar.ensure_visible(next);
        cx.notify();
    }

    fn move_picker_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let filtered: Vec<String> = self
            .filtered_picker_apps()
            .into_iter()
            .map(|a| a.path.clone())
            .collect();
        if filtered.is_empty() {
            return;
        }
        let cur = self
            .picker_selected_path
            .as_deref()
            .and_then(|sel| filtered.iter().position(|p| p == sel))
            .unwrap_or(0);
        let next = cur.saturating_add_signed(delta).min(filtered.len() - 1);
        self.picker_selected_path = Some(filtered[next].clone());
        self.picker_scrollbar.ensure_visible(next);
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.pause_modal_open {
            match key {
                "escape" => {
                    self.close_pause_modal(cx);
                    return;
                }
                "enter" => {
                    self.submit_pause_password(cx);
                    return;
                }
                _ => {}
            }
            let res = self.pause_password.handle_key_down(ev, cx);
            if res == TextInputKeyResult::TextChanged {
                self.pause_error = None;
                self.pause_password.ensure_caret_blink(true, cx);
                cx.notify();
            } else if res == TextInputKeyResult::CursorMoved {
                self.pause_password.ensure_caret_blink(true, cx);
                cx.notify();
            }
            return;
        }
        if self.picker_open {
            match key {
                "escape" => {
                    self.close_picker(cx);
                    return;
                }
                "up" => {
                    self.move_picker_selection(-1, cx);
                    return;
                }
                "down" => {
                    self.move_picker_selection(1, cx);
                    return;
                }
                "enter" => {
                    self.add_selected_picker_app(cx);
                    return;
                }
                _ => {}
            }
            let res = self.picker_query.handle_key_down(ev, cx);
            if res == TextInputKeyResult::TextChanged {
                self.picker_scrollbar.offset = 0;
                self.sync_picker_selection();
                self.picker_query.ensure_caret_blink(true, cx);
                cx.notify();
            } else if res == TextInputKeyResult::CursorMoved {
                self.picker_query.ensure_caret_blink(true, cx);
                cx.notify();
            }
            return;
        }

        match key {
            "escape" => {
                window.remove_window();
                cx.quit();
            }
            "up" => self.move_main_selection(-1, cx),
            "down" => self.move_main_selection(1, cx),
            "space" | "enter" => {
                if let Some(sel) = self.selected_path.clone() {
                    self.toggle_app(&sel, cx);
                }
            }
            "delete" | "backspace" => self.remove_selected_app(cx),
            "+" | "=" => self.open_picker(cx),
            _ => {}
        }
    }

    fn track_rect(&self, key: impl Into<String>, el: Div) -> Div {
        let key_str = key.into();
        let rects = self.element_rects.clone();
        el.relative().child(
            canvas(
                move |bounds, _win, _cx| {
                    rects.borrow_mut().insert(key_str.clone(), bounds);
                },
                |_bounds, (), _win, _cx| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    #[cfg(test)]
    pub(crate) fn rect_of(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.element_rects.borrow().get(key).copied()
    }
}

fn file_stamp(path: &std::path::Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len(), meta.ino()))
}

fn demo_runtime_state() -> CaptureRuntimeState {
    let now = current_unix_secs().max(0) as u64;
    CaptureRuntimeState {
        active: vec![ActiveCaptureSession {
            path: "/boot/system/apps/Cast".to_string(),
            pid: 1420,
            since_sec: now.saturating_sub(42),
        }],
        recent_denied: vec![DeniedCaptureRequest {
            path: "/boot/system/apps/WebPositive".to_string(),
            pid: 2810,
            at_sec: now.saturating_sub(120),
        }],
    }
}

fn app_icon_element(
    loaded: Option<Arc<RenderImage>>,
    fallback_fg: u32,
    size_px: f32,
    is_dark: bool,
) -> Div {
    let box_el = div()
        .w(px(size_px))
        .h(px(size_px))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0();
    if let Some(render_img) = loaded {
        box_el.child(
            img(ImageSource::Render(render_img))
                .w(px(size_px))
                .h(px(size_px)),
        )
    } else {
        let bg = if is_dark { 0x3b3b3b } else { 0xe5e5e5 };
        let inner = (size_px * 0.62).round().max(12.0) as u32;
        box_el
            .rounded(px(4.0))
            .bg(rgb(bg))
            .child(
                img(icon_image(ShellIcon::ScreenMirroring, inner, fallback_fg, bg))
                    .w(px(inner as f32))
                    .h(px(inner as f32)),
            )
    }
}

impl Render for PrivacyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for stale in self.stale_images.drain(..) {
            let _ = window.drop_image(stale);
        }
        renku_kit::flush_evicted_kit_images(window, cx);
        self.element_rects.borrow_mut().clear();

        let is_dark = self.theme.is_dark();
        let m = self.theme.metrics();
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let pad_win = (14.0 * font_scale).round();
        let gap_sm = (8.0 * font_scale).round();
        let gap_md = (12.0 * font_scale).round();
        let sidebar_w = (212.0 * font_scale).round();
        let icon_px = (24.0 * font_scale).round();
        let icon_dim = (icon_px as u32).clamp(16, 48);
        let row_h = (m.plain_font * 3.8).round().max(46.0);

        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let doc_bg = self.theme.doc_bg;
        let doc_text = self.theme.doc_text;
        let muted_panel = blend_rgb(panel_text, panel_bg, 0.36);
        let muted_doc = blend_rgb(doc_text, doc_bg, 0.42);
        let sel_bg = self.theme.list_selected_bg;
        let sel_text = self.theme.list_selected_text;
        let sel_muted = blend_rgb(sel_text, sel_bg, 0.25);
        let row_hover = if is_dark { 0x383838 } else { 0xf0f4f8 };
        let row_divider = if is_dark { 0x363636 } else { 0xebebeb };
        let accent = ensure_white_text_accent(self.theme.control_highlight);
        let on_accent = contrast_on(accent);
        let live_green = if is_dark { 0x34c759 } else { 0x1f7a38 };
        let live_pill_bg = if is_dark { 0x1d3b26 } else { 0xe4f5e9 };
        let warn_bg = if is_dark { 0x3a3224 } else { 0xfdf6e4 };
        let warn_border = if is_dark { 0x6b5835 } else { 0xd9c28a };
        let err_fg = if is_dark { 0xff6b63 } else { 0xb52424 };

        let now_sec = current_unix_secs().max(0) as u64;
        let active_plugin_clone = self.active_plugin().cloned();

        let (header_title, header_desc, allow_add_app, live_badge_label, display_rows, pending_denied): (
            String,
            String,
            bool,
            String,
            Vec<DisplayAppRow>,
            Vec<DisplayDeniedRow>,
        ) = if let Some(ref plug) = active_plugin_clone {
            let rows = plug
                .entries
                .iter()
                .map(|e| DisplayAppRow {
                    path: e.path.clone(),
                    name: e
                        .name
                        .clone()
                        .unwrap_or_else(|| display_name_for_path(&e.path)),
                    subtitle: e
                        .subtitle
                        .clone()
                        .unwrap_or_else(|| location_label(location_for_path(&e.path), &self.catalog)),
                    allowed: e.allowed,
                    active: e.active,
                })
                .collect();
            let denied = plug
                .pending_denied()
                .into_iter()
                .take(3)
                .map(|d| DisplayDeniedRow {
                    path: d.path.clone(),
                    at_sec: d.at_sec,
                    hash_changed: false,
                })
                .collect();
            (
                plug.title.clone(),
                plug.description.clone(),
                plug.allow_add_app,
                self.catalog.tr("Active").to_string(),
                rows,
                denied,
            )
        } else if self.config.use_system_privacy {
            let cap = match self.active_category {
                ActivePrivacyCategory::System(c) => c,
                ActivePrivacyCategory::Plugin(_) => PrivacyCapability::ScreenRecording,
            };
            let rows = self
                .system_state
                .entries_for(cap)
                .into_iter()
                .map(|e| DisplayAppRow {
                    path: e.path.clone(),
                    name: display_name_for_path(&e.path),
                    subtitle: location_label(location_for_path(&e.path), &self.catalog),
                    allowed: e.allowed,
                    active: self.system_state.is_active(cap, &e.path),
                })
                .collect();
            let denied = self
                .system_state
                .pending_denied_for(cap)
                .into_iter()
                .take(4)
                .map(|d| DisplayDeniedRow {
                    path: d.path.clone(),
                    at_sec: d.at,
                    hash_changed: d.hash_changed,
                })
                .collect();
            let (title, desc, badge) = match cap {
                PrivacyCapability::ScreenRecording => (
                    self.catalog.tr("Screen Recording").to_string(),
                    self.catalog
                        .tr("Choose which applications can capture and record your screen.")
                        .to_string(),
                    self.catalog.tr("Capturing now").to_string(),
                ),
                PrivacyCapability::Microphone => (
                    self.catalog.tr("Microphone").to_string(),
                    self.catalog
                        .tr("Choose which applications can access your microphone.")
                        .to_string(),
                    self.catalog.tr("In use").to_string(),
                ),
                PrivacyCapability::Camera => (
                    self.catalog.tr("Camera").to_string(),
                    self.catalog
                        .tr("Choose which applications can access your camera.")
                        .to_string(),
                    self.catalog.tr("In use").to_string(),
                ),
                PrivacyCapability::ClipboardMonitor => (
                    self.catalog.tr("Clipboard").to_string(),
                    self.catalog
                        .tr("Choose which applications can monitor your clipboard in the background.")
                        .to_string(),
                    self.catalog.tr("Watching").to_string(),
                ),
            };
            (title, desc, self.system_state.supported, badge, rows, denied)
        } else {
            let rows = self
                .policy
                .apps
                .iter()
                .map(|e| DisplayAppRow {
                    path: e.path.clone(),
                    name: display_name_for_path(&e.path),
                    subtitle: location_label(location_for_path(&e.path), &self.catalog),
                    allowed: e.allowed,
                    active: self.runtime_state.is_actively_capturing(&e.path),
                })
                .collect();
            let denied = self
                .runtime_state
                .pending_denied(&self.policy)
                .into_iter()
                .take(3)
                .map(|d| DisplayDeniedRow {
                    path: d.path.clone(),
                    at_sec: d.at_sec,
                    hash_changed: false,
                })
                .collect();
            (
                self.catalog.tr("Screen Sharing").to_string(),
                self.catalog
                    .tr("Choose which applications can capture and share your screen.")
                    .to_string(),
                true,
                self.catalog.tr("Capturing now").to_string(),
                rows,
                denied,
            )
        };

        // Pre-fetch icons before constructing element tree so we don't borrow `&mut self` mid-render.
        for r in &display_rows {
            let _ = self.icon_for_app(&r.path, icon_dim);
        }
        for d in &pending_denied {
            let _ = self.icon_for_app(&d.path, icon_dim);
        }

        // --- Left category sidebar ---
        let sidebar_icon_sz = (15.0 * font_scale).round() as u32;
        let sidebar_hover = if is_dark { 0x3b3b3b } else { 0xe5e5e5 };
        let screen_allowed_count = self.policy.allowed_count();
        let make_sidebar_row = |id_key: String,
                                title: String,
                                icon: ShellIcon,
                                count: usize,
                                selected: bool,
                                target: ActivePrivacyCategory| {
            let row_bg = if selected { sel_bg } else { panel_bg };
            let fg = if selected { sel_text } else { panel_text };
            let pill_bg = if selected {
                blend_rgb(sel_text, sel_bg, 0.80)
            } else if is_dark {
                0x444444
            } else {
                0xd4d4d4
            };
            let ent = cx.entity().downgrade();
            let row = div()
                .id(SharedString::from(format!("sidebar-{id_key}")))
                .w_full()
                .px(px((10.0 * font_scale).round()))
                .py(px((8.0 * font_scale).round()))
                .rounded(px(3.0))
                .bg(rgb(row_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(gap_sm))
                .cursor_pointer()
                .when(!selected, |el| el.hover(move |s| s.bg(rgb(sidebar_hover))))
                .on_mouse_down(MouseButton::Left, move |_, _win, app| {
                    let _ = ent.update(app, |this, cx| {
                        this.select_category(target.clone(), cx);
                    });
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(gap_sm))
                        .min_w_0()
                        .child(
                            img(icon_image(icon, sidebar_icon_sz, fg, row_bg))
                                .w(px(sidebar_icon_sz as f32))
                                .h(px(sidebar_icon_sz as f32))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_size(px(m.plain_font))
                                .font_weight(if selected {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(fg))
                                .truncate()
                                .child(SharedString::from(title)),
                        ),
                )
                .child(
                    div()
                        .px(px((6.0 * font_scale).round()))
                        .py(px((1.0 * font_scale).round()))
                        .rounded(px(8.0))
                        .bg(rgb(pill_bg))
                        .text_size(px(m.sub_font))
                        .text_color(rgb(fg))
                        .child(SharedString::from(count.to_string())),
                );
            self.track_rect(format!("sidebar-cat:{id_key}"), div().child(row))
        };

        let mut sidebar = div()
            .w(px(sidebar_w))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(panel_bg))
            .p(px((10.0 * font_scale).round()))
            .flex()
            .flex_col()
            .gap(px((4.0 * font_scale).round()))
            .child(
                div()
                    .px(px((6.0 * font_scale).round()))
                    .pb(px((4.0 * font_scale).round()))
                    .text_size(px(m.sub_font))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(muted_panel))
                    .child(SharedString::from(
                        self.catalog.tr("Privacy").to_uppercase(),
                    )),
            );

        if self.config.use_system_privacy {
            let sys_caps = [
                (
                    "screen-sharing",
                    self.catalog.tr("Screen Recording"),
                    ShellIcon::ScreenMirroring,
                    PrivacyCapability::ScreenRecording,
                ),
                (
                    "microphone",
                    self.catalog.tr("Microphone"),
                    ShellIcon::Microphone,
                    PrivacyCapability::Microphone,
                ),
                (
                    "camera",
                    self.catalog.tr("Camera"),
                    ShellIcon::Camera,
                    PrivacyCapability::Camera,
                ),
                (
                    "clipboard",
                    self.catalog.tr("Clipboard"),
                    ShellIcon::Clipboard,
                    PrivacyCapability::ClipboardMonitor,
                ),
            ];
            for (id_key, label, icon, cap) in sys_caps {
                let selected = self.active_category == ActivePrivacyCategory::System(cap);
                let count = self.system_state.allowed_count_for(cap);
                sidebar = sidebar.child(make_sidebar_row(
                    id_key.to_string(),
                    label.to_string(),
                    icon,
                    count,
                    selected,
                    ActivePrivacyCategory::System(cap),
                ));
            }
        } else {
            let is_screen_sharing =
                self.active_category == ActivePrivacyCategory::System(PrivacyCapability::ScreenRecording);
            sidebar = sidebar.child(make_sidebar_row(
                "screen-sharing".to_string(),
                self.catalog.tr("Screen Sharing").to_string(),
                ShellIcon::ScreenMirroring,
                screen_allowed_count,
                is_screen_sharing,
                ActivePrivacyCategory::System(PrivacyCapability::ScreenRecording),
            ));
        }

        for plug in &self.plugin_categories {
            let selected = self.active_category == ActivePrivacyCategory::Plugin(plug.id.clone());
            sidebar = sidebar.child(make_sidebar_row(
                plug.id.clone(),
                plug.title.clone(),
                plug.icon,
                plug.allowed_count(),
                selected,
                ActivePrivacyCategory::Plugin(plug.id.clone()),
            ));
        }

        // --- Right pane header ---
        let mut header_row = div()
            .w_full()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(gap_sm))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px((4.0 * font_scale).round()))
                    .child(
                        div()
                            .text_size(px(m.plain_font + 3.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(panel_text))
                            .child(SharedString::from(header_title)),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_panel))
                            .child(SharedString::from(header_desc)),
                    ),
            );

        if self.config.use_system_privacy
            && self.system_state.supported
            && self.system_state.enabled
        {
            let dot_sz = (7.0 * font_scale).round();
            let pause_ent = cx.entity().downgrade();
            let pause_btn = self.track_rect(
                "btn-pause-protection",
                renku_button(
                    &self.theme,
                    self.catalog.tr("Pause…"),
                    ButtonStyle::Standard,
                    move |_: &MouseDownEvent, _win, app| {
                        let _ = pause_ent.update(app, |this, cx| {
                            this.open_pause_modal(cx);
                        });
                    },
                ),
            );
            header_row = header_row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(gap_sm))
                    .child(
                        div()
                            .px(px((8.0 * font_scale).round()))
                            .py(px((3.0 * font_scale).round()))
                            .rounded(px(10.0))
                            .bg(rgb(live_pill_bg))
                            .flex()
                            .items_center()
                            .gap(px((5.0 * font_scale).round()))
                            .child(
                                div()
                                    .w(px(dot_sz))
                                    .h(px(dot_sz))
                                    .rounded(px(dot_sz * 0.5))
                                    .bg(rgb(live_green)),
                            )
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(live_green))
                                    .child(SharedString::from(
                                        self.catalog.tr("Protection Active").to_string(),
                                    )),
                            ),
                    )
                    .child(pause_btn),
            );
        }
        let header = header_row;

        // --- Optional Global Protection Unsupported / Paused / Not Installed Banners ---
        let mut status_banner: Option<Div> = None;
        if self.config.use_system_privacy && !self.system_state.supported {
            let info_bg = if is_dark { 0x3a3224 } else { 0xfdf6e4 };
            let info_border = if is_dark { 0x6b5835 } else { 0xd9c28a };
            let card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(info_bg))
                .border_1()
                .border_color(rgb(info_border))
                .px(px((12.0 * font_scale).round()))
                .py(px((9.0 * font_scale).round()))
                .flex()
                .flex_col()
                .gap(px((2.0 * font_scale).round()))
                .child(
                    div()
                        .text_size(px(m.plain_font))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(panel_text))
                        .child(SharedString::from(
                            self.catalog
                                .tr("System update required for privacy protection")
                                .to_string(),
                        )),
                )
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .text_color(rgb(muted_panel))
                        .child(SharedString::from(
                            self.catalog
                                .tr("Update RenkuOS to enable per-app privacy controls.")
                                .to_string(),
                        )),
                );
            status_banner = Some(self.track_rect("unsupported-os-banner", div().w_full().child(card)));
        } else if self.config.use_system_privacy && !self.system_state.enabled {
            let enable_ent = cx.entity().downgrade();
            let enable_btn = self.track_rect(
                "btn-enable-protection",
                renku_button(
                    &self.theme,
                    self.catalog.tr("Enable Protection"),
                    ButtonStyle::Primary,
                    move |_: &MouseDownEvent, _win, app| {
                        let _ = enable_ent.update(app, |this, cx| {
                            this.enable_protection(cx);
                        });
                    },
                ),
            );
            let card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(warn_bg))
                .border_1()
                .border_color(rgb(warn_border))
                .px(px((12.0 * font_scale).round()))
                .py(px((9.0 * font_scale).round()))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(gap_md))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px((2.0 * font_scale).round()))
                        .child(
                            div()
                                .text_size(px(m.plain_font))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(panel_text))
                                .child(SharedString::from(
                                    self.catalog
                                        .tr("Privacy protection is paused")
                                        .to_string(),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(m.sub_font))
                                .text_color(rgb(muted_panel))
                                .child(SharedString::from(
                                    self.catalog
                                        .tr("Applications can access your screen, microphone, camera, and clipboard without asking.")
                                        .to_string(),
                                )),
                        ),
                )
                .child(div().flex_shrink_0().child(enable_btn));
            status_banner = Some(self.track_rect("paused-banner", div().w_full().child(card)));
        } else if self.config.show_not_installed_banner {
            let info_bg = if is_dark { 0x2b333d } else { 0xeef4fb };
            let info_border = if is_dark { 0x455568 } else { 0xb7cde6 };
            let card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(info_bg))
                .border_1()
                .border_color(rgb(info_border))
                .px(px((12.0 * font_scale).round()))
                .py(px((9.0 * font_scale).round()))
                .flex()
                .flex_col()
                .gap(px((2.0 * font_scale).round()))
                .child(
                    div()
                        .text_size(px(m.plain_font))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(panel_text))
                        .child(SharedString::from(
                            self.catalog
                                .tr("System privacy protection is not installed")
                                .to_string(),
                        )),
                )
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .text_color(rgb(muted_panel))
                        .child(SharedString::from(
                            self.catalog
                                .tr("Applications run freely without permission prompts. Install Renku Privacy from HaikuDepot to enable per-app controls.")
                                .to_string(),
                        )),
                );
            status_banner = Some(self.track_rect("not-installed-banner", div().w_full().child(card)));
        }

        // --- Optional progressive-disclosure "Recently blocked" banner ---
        let mut denied_section: Option<Div> = None;
        if !pending_denied.is_empty() {
            let mut card = div()
                .w_full()
                .rounded(px(4.0))
                .bg(rgb(warn_bg))
                .border_1()
                .border_color(rgb(warn_border))
                .px(px((12.0 * font_scale).round()))
                .py(px((8.0 * font_scale).round()))
                .flex()
                .flex_col()
                .gap(px((6.0 * font_scale).round()))
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(panel_text))
                        .child(SharedString::from(
                            self.catalog.tr("Recent Requests").to_string(),
                        )),
                );

            for req in &pending_denied {
                let req_path = req.path.clone();
                let name = display_name_for_path(&req.path);
                let rel = format_relative_time(now_sec, req.at_sec, &self.catalog);
                let sub = if req.hash_changed {
                    format!("{} · {rel}", self.catalog.tr("Binary changed"))
                } else {
                    format!("{} · {rel}", self.catalog.tr("Blocked"))
                };
                let cached_icon = self.icon_cache.get(&req.path).cloned().flatten();
                let deny_ent = cx.entity().downgrade();
                let deny_path = req_path.clone();
                let deny_btn = self.track_rect(
                    format!("deny-denied:{req_path}"),
                    renku_button(
                        &self.theme,
                        self.catalog.tr("Don't Allow"),
                        ButtonStyle::Standard,
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = deny_ent.update(app, |this, cx| {
                                this.deny_denied_app(&deny_path, cx);
                            });
                        },
                    ),
                );
                let allow_style = if self.config.use_system_privacy && !self.system_state.enabled {
                    ButtonStyle::Standard
                } else {
                    ButtonStyle::Primary
                };
                let allow_ent = cx.entity().downgrade();
                let allow_path = req_path.clone();
                let allow_btn = self.track_rect(
                    format!("allow-denied:{req_path}"),
                    renku_button(
                        &self.theme,
                        self.catalog.tr("Allow"),
                        allow_style,
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = allow_ent.update(app, |this, cx| {
                                this.allow_denied_app(&allow_path, cx);
                            });
                        },
                    ),
                );

                card = card.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(gap_sm))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(gap_sm))
                                .min_w_0()
                                .child(app_icon_element(
                                    cached_icon,
                                    panel_text,
                                    (20.0 * font_scale).round(),
                                    is_dark,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(m.plain_font))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(panel_text))
                                                .truncate()
                                                .child(SharedString::from(name)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(m.sub_font))
                                                .text_color(rgb(muted_panel))
                                                .truncate()
                                                .child(SharedString::from(sub)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px((6.0 * font_scale).round()))
                                .child(deny_btn)
                                .child(allow_btn),
                        ),
                );
            }
            denied_section = Some(card);
        }

        // --- Scrollable Applications List ---
        let win_h = f32::from(window.bounds().size.height).max(380.0);
        let denied_est_h = if pending_denied.is_empty() {
            0.0
        } else {
            (40.0 + (pending_denied.len() as f32) * 44.0) * font_scale
        };
        let list_h = (win_h - (160.0 * font_scale) - denied_est_h).max(140.0);
        let visible_rows = ((list_h / row_h).floor() as usize).max(2);
        let total_apps = display_rows.len();
        self.scrollbar.update_bounds(total_apps, visible_rows);
        let start = self.scrollbar.offset.min(total_apps);
        let end = (start + visible_rows).min(total_apps);

        let list_body = if total_apps == 0 {
            let empty_title = if self.config.use_system_privacy && !self.system_state.supported {
                self.catalog
                    .tr("Privacy controls require a system update")
                    .to_string()
            } else {
                self.catalog.tr("No applications allowed").to_string()
            };
            let mut empty_col = div()
                .flex_1()
                .h_full()
                .bg(rgb(doc_bg))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(gap_md))
                .p(px((20.0 * font_scale).round()))
                .child(
                    div()
                        .text_size(px(m.plain_font + 1.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(doc_text))
                        .child(SharedString::from(empty_title)),
                );
            if allow_add_app {
                let add_ent = cx.entity().downgrade();
                let empty_add_btn = self.track_rect(
                    "empty-add-app",
                    renku_button(
                        &self.theme,
                        self.catalog.tr("Add Application…"),
                        ButtonStyle::Primary,
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = add_ent.update(app, |this, cx| {
                                this.open_picker(cx);
                            });
                        },
                    ),
                );
                empty_col = empty_col.child(empty_add_btn);
            }
            empty_col
        } else {
            let mut rows_col = div().flex_1().h_full().bg(rgb(doc_bg)).flex().flex_col();
            for (rel_idx, entry) in display_rows[start..end].iter().enumerate() {
                let path = entry.path.clone();
                let allowed = entry.allowed;
                let selected = self.selected_path.as_deref() == Some(path.as_str());
                let capturing = entry.active;
                let name = entry.name.clone();
                let loc = entry.subtitle.clone();
                let cached_icon = self.icon_cache.get(&path).cloned().flatten();

                let row_bg = if selected { sel_bg } else { doc_bg };
                let primary_fg = if selected { sel_text } else { doc_text };
                let secondary_fg = if selected { sel_muted } else { muted_doc };

                let cb_ent = cx.entity().downgrade();
                let cb_path = path.clone();
                let checkbox = self.track_rect(
                    format!("toggle:{path}"),
                    renku_checkbox(&self.theme, "", allowed, move |_: &MouseDownEvent, _win, app| {
                        let _ = cb_ent.update(app, |this, cx| {
                            this.toggle_app(&cb_path, cx);
                        });
                    }),
                );

                let sel_ent = cx.entity().downgrade();
                let sel_path = path.clone();
                let mut row = div()
                    .id(SharedString::from(format!("app-row-{rel_idx}")))
                    .w_full()
                    .h(px(row_h))
                    .px(px((12.0 * font_scale).round()))
                    .bg(rgb(row_bg))
                    .border_b_1()
                    .border_color(rgb(row_divider))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(gap_sm))
                    .cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(row_hover))))
                    .on_mouse_down(MouseButton::Left, move |_, _win, app| {
                        let _ = sel_ent.update(app, |this, cx| {
                            this.selected_path = Some(sel_path.clone());
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px((10.0 * font_scale).round()))
                            .min_w_0()
                            .child(checkbox)
                            .child(app_icon_element(cached_icon, primary_fg, icon_px, is_dark))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .gap(px((1.0 * font_scale).round()))
                                    .child(
                                        div()
                                            .text_size(px(m.plain_font))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(primary_fg))
                                            .truncate()
                                            .child(SharedString::from(name)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(m.sub_font))
                                            .text_color(rgb(secondary_fg))
                                            .truncate()
                                            .child(SharedString::from(loc)),
                                    ),
                            ),
                    );

                if capturing {
                    let dot_sz = (7.0 * font_scale).round();
                    let pill_bg = if selected {
                        blend_rgb(sel_text, sel_bg, 0.80)
                    } else {
                        live_pill_bg
                    };
                    let pill_fg = if selected { sel_text } else { live_green };
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px(px((8.0 * font_scale).round()))
                            .py(px((3.0 * font_scale).round()))
                            .rounded(px(10.0))
                            .bg(rgb(pill_bg))
                            .flex()
                            .items_center()
                            .gap(px((5.0 * font_scale).round()))
                            .child(
                                div()
                                    .w(px(dot_sz))
                                    .h(px(dot_sz))
                                    .rounded(px(dot_sz * 0.5))
                                    .bg(rgb(live_green)),
                            )
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pill_fg))
                                    .child(SharedString::from(live_badge_label.clone())),
                            ),
                    );
                }

                rows_col = rows_col.child(self.track_rect(format!("row:{path}"), div().child(row)));
            }
            rows_col
        };

        let mut list_inner = div()
            .w_full()
            .h_full()
            .flex_1()
            .min_h(px(120.0))
            .bg(rgb(doc_bg))
            .flex()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _win, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => -p.y.round() as isize,
                    ScrollDelta::Pixels(p) => {
                        let px_y = f32::from(p.y);
                        if px_y > 0.0 { -1 } else if px_y < 0.0 { 1 } else { 0 }
                    }
                };
                if dy != 0 {
                    this.scrollbar.scroll_by(dy);
                    cx.notify();
                }
            }))
            .child(list_body);

        if self.scrollbar.is_scrollable() {
            let (_, _, travel_px) = self.scrollbar.thumb_geometry(
                list_h,
                self.theme.proportional_scrollbar,
                m.min_knob_size,
            );
            self.scrollbar_travel_px = travel_px;
            let step_ent = cx.entity().downgrade();
            let page_ent = cx.entity().downgrade();
            let thumb_ent = cx.entity().downgrade();
            list_inner = list_inner.child(renku_vertical_scrollbar(
                &self.theme,
                &self.scrollbar,
                list_h,
                move |delta, _win, app| {
                    let _ = step_ent.update(app, |this, cx| {
                        this.scrollbar.scroll_by(delta);
                        cx.notify();
                    });
                },
                move |delta, _win, app| {
                    let _ = page_ent.update(app, |this, cx| {
                        this.scrollbar.scroll_by(delta);
                        cx.notify();
                    });
                },
                move |ev, _win, app| {
                    let _ = thumb_ent.update(app, |this, _cx| {
                        this.scrollbar.begin_drag(f32::from(ev.position.y));
                    });
                },
            ));
        }

        let list_frame = renku_group_frame(&self.theme, list_inner).flex_1().min_h(px(120.0));

        // --- Bottom Action Bar ---
        let add_state = if allow_add_app {
            ControlState::NORMAL
        } else {
            ControlState::DISABLED
        };
        let add_ent = cx.entity().downgrade();
        let add_btn = self.track_rect(
            "btn-add-app",
            renku_button_with_state(
                &self.theme,
                self.catalog.tr("Add Application…"),
                ButtonStyle::Standard,
                add_state,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = add_ent.update(app, |this, cx| {
                        this.open_picker(cx);
                    });
                },
            ),
        );

        let remove_enabled = allow_add_app && self.selected_path.is_some();
        let rem_ent = cx.entity().downgrade();
        let remove_state = if remove_enabled {
            ControlState::NORMAL
        } else {
            ControlState::DISABLED
        };
        let remove_btn = self.track_rect(
            "btn-remove-app",
            renku_button_with_state(
                &self.theme,
                self.catalog.tr("Remove"),
                ButtonStyle::Standard,
                remove_state,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = rem_ent.update(app, |this, cx| {
                        this.remove_selected_app(cx);
                    });
                },
            ),
        );

        let mut bottom_bar = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(gap_sm))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(gap_sm))
                    .child(add_btn)
                    .child(remove_btn),
            );

        if let Some(ref fb) = self.feedback {
            let fg = if fb.is_error { err_fg } else { muted_panel };
            bottom_bar = bottom_bar.child(
                div()
                    .min_w_0()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(fg))
                    .truncate()
                    .child(SharedString::from(fb.text.clone())),
            );
        }

        // --- Compose right pane ---
        let mut right_pane = div()
            .flex_1()
            .h_full()
            .min_w_0()
            .bg(rgb(panel_bg))
            .p(px(pad_win))
            .flex()
            .flex_col()
            .gap(px(gap_md))
            .child(header);

        if let Some(banner) = status_banner {
            right_pane = right_pane.child(banner);
        }

        if let Some(card) = denied_section {
            right_pane = right_pane.child(card);
        }

        right_pane = right_pane
            .child(list_frame)
            .child(renku_separator(&self.theme))
            .child(bottom_bar);

        // --- Root window ---
        let mut root = div()
            .id("privacy-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(rgb(panel_bg))
            .flex()
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _win, cx| {
                if this.scrollbar.is_dragging() {
                    if this
                        .scrollbar
                        .drag_to(f32::from(ev.position.y), this.scrollbar_travel_px)
                    {
                        cx.notify();
                    }
                } else if this.picker_scrollbar.is_dragging()
                    && this.picker_scrollbar.drag_to(
                        f32::from(ev.position.y),
                        this.picker_scrollbar_travel_px,
                    )
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev, _win, _cx| {
                    this.scrollbar.end_drag();
                    this.picker_scrollbar.end_drag();
                }),
            )
            .child(sidebar)
            .child(renku_separator_vertical(&self.theme))
            .child(right_pane);

        // --- Optional "Add Application…" Picker Modal ---
        if self.picker_open {
            root = root.child(self.render_picker_modal(
                is_dark,
                font_scale,
                icon_dim,
                accent,
                on_accent,
                cx,
            ));
        }

        // --- Optional Password Confirmation Modal to Pause Protection ---
        if self.pause_modal_open {
            root = root.child(self.render_pause_modal(is_dark, font_scale, err_fg, cx));
        }

        root
    }
}

impl PrivacyView {
    fn render_pause_modal(
        &mut self,
        is_dark: bool,
        font_scale: f32,
        err_fg: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = self.theme.metrics();
        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let muted_panel = blend_rgb(panel_text, panel_bg, 0.36);
        let border_col = if is_dark {
            0x545454
        } else {
            tint_color(panel_bg, B_DARKEN_2_TINT)
        };
        let modal_w = (400.0 * font_scale).round();

        let pw_input = renku_password_control(
            &self.theme,
            &self.pause_password,
            self.catalog.tr("Password"),
            m.plain_font,
            true,
            None,
        );

        let cancel_ent = cx.entity().downgrade();
        let cancel_btn = self.track_rect(
            "pause-cancel",
            renku_button(
                &self.theme,
                self.catalog.tr("Cancel"),
                ButtonStyle::Standard,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = cancel_ent.update(app, |this, cx| {
                        this.close_pause_modal(cx);
                    });
                },
            ),
        );

        let confirm_ent = cx.entity().downgrade();
        let confirm_btn = self.track_rect(
            "pause-confirm",
            renku_button(
                &self.theme,
                self.catalog.tr("Pause Protection"),
                ButtonStyle::Primary,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = confirm_ent.update(app, |this, cx| {
                        this.submit_pause_password(cx);
                    });
                },
            ),
        );

        let mut dialog = div()
            .w(px(modal_w))
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(border_col))
            .rounded(px(4.0))
            .p(px((16.0 * font_scale).round()))
            .flex()
            .flex_col()
            .gap(px((10.0 * font_scale).round()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px((4.0 * font_scale).round()))
                    .child(
                        div()
                            .text_size(px(m.plain_font + 2.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(panel_text))
                            .child(SharedString::from(
                                self.catalog
                                    .tr("Pause Privacy Protection?")
                                    .to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_panel))
                            .child(SharedString::from(
                                self.catalog
                                    .tr("Enter your password to temporarily pause privacy protection.")
                                    .to_string(),
                            )),
                    ),
            )
            .child(pw_input);

        if let Some(ref err_text) = self.pause_error {
            dialog = dialog.child(self.track_rect(
                "pause-error",
                div()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(err_fg))
                    .child(SharedString::from(err_text.clone())),
            ));
        }

        dialog = dialog.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(px((8.0 * font_scale).round()))
                .child(cancel_btn)
                .child(confirm_btn),
        );

        let dismiss_ent = cx.entity().downgrade();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x0000_0048))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_, _win, app: &mut App| {
                let _ = dismiss_ent.update(app, |this, cx| {
                    this.close_pause_modal(cx);
                });
            })
            .child(dialog)
    }

    fn render_picker_modal(
        &mut self,
        is_dark: bool,
        font_scale: f32,
        icon_dim: u32,
        _accent: u32,
        _on_accent: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = self.theme.metrics();
        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let doc_bg = self.theme.doc_bg;
        let doc_text = self.theme.doc_text;
        let muted_panel = blend_rgb(panel_text, panel_bg, 0.36);
        let muted_doc = blend_rgb(doc_text, doc_bg, 0.42);
        let sel_bg = self.theme.list_selected_bg;
        let sel_text = self.theme.list_selected_text;
        let sel_muted = blend_rgb(sel_text, sel_bg, 0.25);
        let row_hover = if is_dark { 0x383838 } else { 0xf0f4f8 };
        let row_divider = if is_dark { 0x363636 } else { 0xebebeb };
        let border_col = if is_dark {
            0x545454
        } else {
            tint_color(panel_bg, B_DARKEN_2_TINT)
        };

        let modal_w = (440.0 * font_scale).round();
        let list_h = (220.0 * font_scale).round();
        let row_h = (m.plain_font * 3.4).round().max(40.0);
        let icon_px = (20.0 * font_scale).round();

        let filtered: Vec<InstalledApp> = self
            .filtered_picker_apps()
            .into_iter()
            .cloned()
            .collect();
        for app in &filtered {
            let _ = self.icon_for_app(&app.path, icon_dim);
        }

        let vis_rows = ((list_h / row_h).floor() as usize).max(2);
        self.picker_scrollbar.update_bounds(filtered.len(), vis_rows);
        let start = self.picker_scrollbar.offset.min(filtered.len());
        let end = (start + vis_rows).min(filtered.len());

        let search_input = renku_text_control(
            &self.theme,
            &self.picker_query,
            self.catalog.tr("Search applications…"),
            m.plain_font,
            true,
            None,
        );

        let list_content = if filtered.is_empty() {
            div()
                .flex_1()
                .h(px(list_h))
                .bg(rgb(doc_bg))
                .flex()
                .items_center()
                .justify_center()
                .p(px((16.0 * font_scale).round()))
                .child(
                    div()
                        .text_size(px(m.sub_font))
                        .text_color(rgb(muted_doc))
                        .child(SharedString::from(
                            self.catalog.tr("No matching applications found").to_string(),
                        )),
                )
        } else {
            let mut col = div().flex_1().h(px(list_h)).bg(rgb(doc_bg)).flex().flex_col();
            for (rel_idx, app_item) in filtered[start..end].iter().enumerate() {
                let p = app_item.path.clone();
                let selected = self.picker_selected_path.as_deref() == Some(p.as_str());
                let r_bg = if selected { sel_bg } else { doc_bg };
                let fg = if selected { sel_text } else { doc_text };
                let sub_fg = if selected { sel_muted } else { muted_doc };
                let loc = location_label(app_item.location, &self.catalog);
                let cached_icon = self.icon_cache.get(&p).cloned().flatten();

                let sel_ent = cx.entity().downgrade();
                let sel_p = p.clone();
                let row = div()
                    .id(SharedString::from(format!("picker-row-{rel_idx}")))
                    .w_full()
                    .h(px(row_h))
                    .px(px((10.0 * font_scale).round()))
                    .bg(rgb(r_bg))
                    .border_b_1()
                    .border_color(rgb(row_divider))
                    .flex()
                    .items_center()
                    .gap(px((10.0 * font_scale).round()))
                    .cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(row_hover))))
                    .on_mouse_down(MouseButton::Left, move |ev, _win, app| {
                        let dbl = ev.click_count >= 2;
                        let _ = sel_ent.update(app, |this, cx| {
                            this.picker_selected_path = Some(sel_p.clone());
                            if dbl {
                                this.add_selected_picker_app(cx);
                            } else {
                                cx.notify();
                            }
                        });
                    })
                    .child(app_icon_element(cached_icon, fg, icon_px, is_dark))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(m.plain_font))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(fg))
                                    .truncate()
                                    .child(SharedString::from(app_item.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(m.sub_font))
                                    .text_color(rgb(sub_fg))
                                    .truncate()
                                    .child(SharedString::from(loc)),
                            ),
                    );
                col = col.child(self.track_rect(format!("picker-item:{p}"), div().child(row)));
            }
            col
        };

        let mut list_row = div()
            .w_full()
            .h(px(list_h))
            .flex()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _win, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => -p.y.round() as isize,
                    ScrollDelta::Pixels(p) => {
                        let px_y = f32::from(p.y);
                        if px_y > 0.0 { -1 } else if px_y < 0.0 { 1 } else { 0 }
                    }
                };
                if dy != 0 {
                    this.picker_scrollbar.scroll_by(dy);
                    cx.notify();
                }
            }))
            .child(list_content);

        if self.picker_scrollbar.is_scrollable() {
            let (_, _, travel_px) = self.picker_scrollbar.thumb_geometry(
                list_h,
                self.theme.proportional_scrollbar,
                m.min_knob_size,
            );
            self.picker_scrollbar_travel_px = travel_px;
            let step_ent = cx.entity().downgrade();
            let page_ent = cx.entity().downgrade();
            let thumb_ent = cx.entity().downgrade();
            list_row = list_row.child(renku_vertical_scrollbar(
                &self.theme,
                &self.picker_scrollbar,
                list_h,
                move |delta, _win, app| {
                    let _ = step_ent.update(app, |this, cx| {
                        this.picker_scrollbar.scroll_by(delta);
                        cx.notify();
                    });
                },
                move |delta, _win, app| {
                    let _ = page_ent.update(app, |this, cx| {
                        this.picker_scrollbar.scroll_by(delta);
                        cx.notify();
                    });
                },
                move |ev, _win, app| {
                    let _ = thumb_ent.update(app, |this, _cx| {
                        this.picker_scrollbar.begin_drag(f32::from(ev.position.y));
                    });
                },
            ));
        }

        let cancel_ent = cx.entity().downgrade();
        let cancel_btn = self.track_rect(
            "picker-cancel",
            renku_button(
                &self.theme,
                self.catalog.tr("Cancel"),
                ButtonStyle::Standard,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = cancel_ent.update(app, |this, cx| {
                        this.close_picker(cx);
                    });
                },
            ),
        );

        let allow_state = if self.picker_selected_path.is_some() {
            ControlState::NORMAL
        } else {
            ControlState::DISABLED
        };
        let ok_ent = cx.entity().downgrade();
        let allow_btn = self.track_rect(
            "picker-allow",
            renku_button_with_state(
                &self.theme,
                self.catalog.tr("Allow"),
                ButtonStyle::Primary,
                allow_state,
                move |_: &MouseDownEvent, _win, app| {
                    let _ = ok_ent.update(app, |this, cx| {
                        this.add_selected_picker_app(cx);
                    });
                },
            ),
        );

        let picker_subtitle = match self.active_category {
            ActivePrivacyCategory::System(PrivacyCapability::ScreenRecording) => self
                .catalog
                .tr("Select an installed application to allow screen recording."),
            ActivePrivacyCategory::System(PrivacyCapability::Microphone) => self
                .catalog
                .tr("Select an installed application to allow microphone access."),
            ActivePrivacyCategory::System(PrivacyCapability::Camera) => self
                .catalog
                .tr("Select an installed application to allow camera access."),
            ActivePrivacyCategory::System(PrivacyCapability::ClipboardMonitor) => self
                .catalog
                .tr("Select an installed application to allow clipboard monitoring."),
            ActivePrivacyCategory::Plugin(_) => self
                .catalog
                .tr("Select an installed application to grant access."),
        }
        .to_string();

        let dialog = div()
            .w(px(modal_w))
            .bg(rgb(panel_bg))
            .border_1()
            .border_color(rgb(border_col))
            .rounded(px(4.0))
            .p(px((14.0 * font_scale).round()))
            .flex()
            .flex_col()
            .gap(px((10.0 * font_scale).round()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px((3.0 * font_scale).round()))
                    .child(
                        div()
                            .text_size(px(m.plain_font + 2.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(panel_text))
                            .child(SharedString::from(
                                self.catalog.tr("Add Application").to_string(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(m.sub_font))
                            .text_color(rgb(muted_panel))
                            .child(SharedString::from(picker_subtitle)),
                    ),
            )
            .child(search_input)
            .child(renku_group_frame(&self.theme, list_row))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px((8.0 * font_scale).round()))
                    .child(cancel_btn)
                    .child(allow_btn),
            );

        let dismiss_ent = cx.entity().downgrade();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x0000_0048))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_, _win, app: &mut App| {
                let _ = dismiss_ent.update(app, |this, cx| {
                    this.close_picker(cx);
                });
            })
            .child(dialog)
    }
}

trait DivWhenExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}
impl DivWhenExt for gpui::Stateful<gpui::Div> {}
