// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Compact native Haiku permission prompt dialog for Privacy elements
//! (`Privacy --prompt --app <path> [--category <id>]`).

#![forbid(unsafe_code)]

use gpui::{
    Bounds, Context, Div, FocusHandle, FontWeight, ImageSource, InteractiveElement, IntoElement,
    KeyDownEvent, MouseDownEvent, ParentElement, Pixels, Render, RenderImage, SharedString, Styled,
    Window, canvas, div, img, px, rgb,
};
use renku_kit::{
    ButtonStyle, HaikuTheme, renku_button, renku_separator,
};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, icon_image};
use renku_shell::media_thumb::bgra_to_render_image;
use renku_shell::plugins::{self, PrivacyPluginCategory};
use renku_shell::privacy::{self, display_name_for_path};
use renku_shell::status::blend_rgb;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;

pub const PROMPT_BASE_WIDTH: f32 = 456.0;
pub const PROMPT_BASE_HEIGHT: f32 = 196.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptOutcome {
    Allowed,
    Denied,
    OpenedSettings,
}

#[derive(Debug, Clone)]
pub struct PrivacyPromptConfig {
    pub category_id: String,
    pub app_path: String,
    pub policy_path: PathBuf,
    pub plugin_dirs_override: Option<Vec<PathBuf>>,
    pub launch_settings_on_link: bool,
}

pub struct PrivacyPromptView {
    theme: HaikuTheme,
    catalog: Catalog,
    config: PrivacyPromptConfig,
    plugin: Option<PrivacyPluginCategory>,
    focus_handle: FocusHandle,
    app_icon: Option<Arc<RenderImage>>,
    error_text: Option<String>,
    outcome: Rc<Cell<PromptOutcome>>,
    element_rects: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
}

impl PrivacyPromptView {
    pub fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        config: PrivacyPromptConfig,
        outcome: Rc<Cell<PromptOutcome>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let plugin = if config.category_id == "screen-sharing" {
            None
        } else {
            let list = match &config.plugin_dirs_override {
                Some(dirs) => plugins::load_privacy_elements_from(dirs),
                None => plugins::load_privacy_elements(),
            };
            list.into_iter().find(|p| p.id == config.category_id)
        };

        let m = theme.metrics();
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let icon_dim = ((48.0 * font_scale).round() as u32).clamp(32, 96);
        let app_icon = bridge::load_path_icon_bgra(&config.app_path, icon_dim)
            .and_then(|bgra| bgra_to_render_image(bgra, icon_dim, icon_dim));

        Self {
            theme,
            catalog,
            config,
            plugin,
            focus_handle,
            app_icon,
            error_text: None,
            outcome,
            element_rects: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    pub fn window_title(&self) -> String {
        if let Some(ref plug) = self.plugin {
            plug.title.clone()
        } else {
            self.catalog.tr("Screen Sharing").to_string()
        }
    }

    fn headline(&self) -> String {
        let app_name = display_name_for_path(&self.config.app_path);
        if let Some(ref plug) = self.plugin {
            self.catalog
                .tr("\"{app}\" wants to access {category}.")
                .replace("{app}", &app_name)
                .replace("{category}", &plug.title)
        } else {
            self.catalog
                .tr("\"{app}\" wants to capture and share your screen.")
                .replace("{app}", &app_name)
        }
    }

    fn apply_decision(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = if let Some(ref plug) = self.plugin {
            let action = if allow { "allow" } else { "revoke" };
            plugins::run_privacy_plugin_action(&plug.plugin_path, action, &self.config.app_path)
                .map(|_| ())
        } else {
            let mut policy = match privacy::load_policy(&self.config.policy_path) {
                Ok(p) => p,
                Err(_) => privacy::ScreenCapturePolicy {
                    version: privacy::POLICY_VERSION,
                    apps: Vec::new(),
                },
            };
            policy
                .set_allowed(&self.config.app_path, allow)
                .and_then(|_| privacy::save_and_notify(&self.config.policy_path, &policy))
                .map(|_| ())
        };

        match result {
            Ok(()) => {
                self.outcome.set(if allow {
                    PromptOutcome::Allowed
                } else {
                    PromptOutcome::Denied
                });
                window.remove_window();
                cx.quit();
            }
            Err(err) => {
                self.error_text = Some(format!(
                    "{}: {err}",
                    self.catalog.tr("Could not save settings")
                ));
                cx.notify();
            }
        }
    }

    fn open_privacy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.launch_settings_on_link {
            let _ = Command::new("/boot/system/preferences/Privacy").spawn();
        }
        self.outcome.set(PromptOutcome::OpenedSettings);
        window.remove_window();
        cx.quit();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "enter" => self.apply_decision(true, window, cx),
            "escape" => self.apply_decision(false, window, cx),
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

impl Render for PrivacyPromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        renku_kit::flush_evicted_kit_images(window, cx);
        self.element_rects.borrow_mut().clear();

        let is_dark = self.theme.is_dark();
        let m = self.theme.metrics();
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let pad = (16.0 * font_scale).round();
        let gap_sm = (8.0 * font_scale).round();
        let gap_md = (14.0 * font_scale).round();
        let icon_px = (48.0 * font_scale).round();

        let panel_bg = self.theme.panel_bg;
        let panel_text = self.theme.panel_text;
        let muted = blend_rgb(panel_text, panel_bg, 0.36);
        let err_fg = if is_dark { 0xff6b63 } else { 0xb52424 };

        let fallback_icon = self
            .plugin
            .as_ref()
            .map(|p| p.icon)
            .unwrap_or(ShellIcon::ScreenMirroring);
        let icon_el = if let Some(ref img_handle) = self.app_icon {
            div()
                .w(px(icon_px))
                .h(px(icon_px))
                .flex_shrink_0()
                .child(
                    img(ImageSource::Render(img_handle.clone()))
                        .w(px(icon_px))
                        .h(px(icon_px)),
                )
        } else {
            let bg = if is_dark { 0x3b3b3b } else { 0xe3e3e3 };
            let inner = (icon_px * 0.56).round().max(18.0) as u32;
            div()
                .w(px(icon_px))
                .h(px(icon_px))
                .rounded(px(8.0))
                .bg(rgb(bg))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(
                    img(icon_image(fallback_icon, inner, panel_text, bg))
                        .w(px(inner as f32))
                        .h(px(inner as f32)),
                )
        };

        let mut text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px((6.0 * font_scale).round()))
            .child(
                div()
                    .text_size(px(m.plain_font + 2.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(panel_text))
                    .child(SharedString::from(self.headline())),
            )
            .child(
                div()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(muted))
                    .child(SharedString::from(
                        self.catalog
                            .tr("You can change this at any time in Privacy preferences.")
                            .to_string(),
                    )),
            );

        if let Some(ref err) = self.error_text {
            text_col = text_col.child(
                div()
                    .text_size(px(m.sub_font))
                    .text_color(rgb(err_fg))
                    .child(SharedString::from(err.clone())),
            );
        }

        let settings_ent = cx.entity().downgrade();
        let settings_btn = self.track_rect(
            "prompt-settings",
            renku_button(
                &self.theme,
                self.catalog.tr("Privacy Settings…"),
                ButtonStyle::Standard,
                move |_: &MouseDownEvent, win, app| {
                    let _ = settings_ent.update(app, |this, cx| {
                        this.open_privacy_settings(win, cx);
                    });
                },
            ),
        );

        let deny_ent = cx.entity().downgrade();
        let deny_btn = self.track_rect(
            "prompt-deny",
            renku_button(
                &self.theme,
                self.catalog.tr("Don't Allow"),
                ButtonStyle::Standard,
                move |_: &MouseDownEvent, win, app| {
                    let _ = deny_ent.update(app, |this, cx| {
                        this.apply_decision(false, win, cx);
                    });
                },
            ),
        );

        let allow_ent = cx.entity().downgrade();
        let allow_btn = self.track_rect(
            "prompt-allow",
            renku_button(
                &self.theme,
                self.catalog.tr("Allow"),
                ButtonStyle::Primary,
                move |_: &MouseDownEvent, win, app| {
                    let _ = allow_ent.update(app, |this, cx| {
                        this.apply_decision(true, win, cx);
                    });
                },
            ),
        );

        div()
            .id("privacy-prompt-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(panel_bg))
            .p(px(pad))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(gap_md))
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(gap_md))
                    .child(icon_el)
                    .child(text_col),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px((10.0 * font_scale).round()))
                    .child(renku_separator(&self.theme))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(gap_sm))
                            .child(settings_btn)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(gap_sm))
                                    .child(deny_btn)
                                    .child(allow_btn),
                            ),
                    ),
            )
    }
}
