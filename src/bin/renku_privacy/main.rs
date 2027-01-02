// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Privacy preference pane — manage which applications are permitted
//! to capture and share the screen, with live session status, recent blocked
//! requests, and instant live revocation.

#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;
mod prompt;
mod view;

use crate::prompt::{
    PROMPT_BASE_HEIGHT, PROMPT_BASE_WIDTH, PrivacyPromptConfig, PrivacyPromptView, PromptOutcome,
};
use crate::view::{BASE_WINDOW_HEIGHT, BASE_WINDOW_WIDTH, PrivacyConfig, PrivacyView};
use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowKind, WindowOptions,
    point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::privacy;
use std::cell::Cell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

fn parse_arg_value(args: &[String], flag: &str) -> Option<PathBuf> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| PathBuf::from(&w[1]))
}

fn parse_arg_str(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

const PRIVACY_USAGE: &str = "\
Usage: Privacy [OPTIONS]

RenkuOS Privacy preferences and permission prompt.

Options:
  --policy <PATH>               Path to legacy screen capture policy JSON
  --state <PATH>                Path to legacy capture state JSON
  --privacy-plugins-dir <DIR>   Override privacy preference plugins directory
  --demo-state                  Populate demo capture state
  --prompt --app <PATH>         Show permission prompt for an application
  --capability <CAP>            Capability (screen_recording|microphone|camera|clipboard_monitor)
  --category <ID>               Legacy permission category for --prompt
  --hash-changed                Show binary-modified warning banner in --prompt
  -h, --help                    Show this help message and exit";

pub(crate) fn is_help_flag(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == "-h" || a == "--help")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if is_help_flag(&args) {
        println!("{PRIVACY_USAGE}");
        return ExitCode::SUCCESS;
    }
    let explicit_policy = parse_arg_value(&args, "--policy");
    let policy_path = explicit_policy
        .clone()
        .unwrap_or_else(|| PathBuf::from(privacy::DEFAULT_POLICY_PATH));
    let state_path = parse_arg_value(&args, "--state")
        .unwrap_or_else(|| PathBuf::from(privacy::DEFAULT_STATE_PATH));
    let plugin_dirs_override = parse_arg_value(&args, "--privacy-plugins-dir").map(|d| vec![d]);
    let demo_state = args.iter().any(|a| a == "--demo-state");
    let prompt_mode = args.iter().any(|a| a == "--prompt");
    let hash_changed = args.iter().any(|a| a == "--hash-changed");
    let initial_capability = parse_arg_str(&args, "--capability")
        .or_else(|| parse_arg_str(&args, "--category"))
        .and_then(|s| privacy::PrivacyCapability::from_wire_or_category(&s));

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    if prompt_mode {
        let Some(app_path) = parse_arg_str(&args, "--app") else {
            eprintln!("renku-privacy: --prompt requires --app <path>");
            return ExitCode::FAILURE;
        };
        let prompt_nonce = std::env::var("RENKU_PRIVACY_PROMPT_NONCE")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let path_ok = if prompt_nonce.is_some() {
            privacy::is_valid_system_app_path(&app_path)
        } else {
            privacy::is_valid_app_path(&app_path)
        };
        if !path_ok {
            eprintln!("renku-privacy: invalid application path: {app_path}");
            return ExitCode::FAILURE;
        }
        let category_id = parse_arg_str(&args, "--capability")
            .or_else(|| parse_arg_str(&args, "--category"))
            .unwrap_or_else(|| "screen_recording".to_string());
        if explicit_policy.is_none()
            && prompt_nonce.is_none()
            && privacy::PrivacyCapability::from_wire_or_category(&category_id).is_some()
            && renku_shell::privacy_ffi::is_available()
        {
            eprintln!("renku-privacy: --prompt requires server-issued RENKU_PRIVACY_PROMPT_NONCE");
            return ExitCode::FAILURE;
        }

        let platform = match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-Privacy") {
            Ok(p) => p,
            Err(err) => {
                eprintln!("renku-privacy: failed to initialize RenkuPlatform: {err}");
                return ExitCode::FAILURE;
            }
        };
        let outcome = Rc::new(Cell::new(PromptOutcome::Denied));
        let outcome_for_app = outcome.clone();

        let app = Application::with_platform(platform);
        app.run(move |cx: &mut App| {
            let theme = HaikuTheme::from_system();
            let catalog = Catalog::from_system_locale();
            let m = theme.metrics();
            let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
            let desktop = bridge::query_desktop_layout(scale_factor);
            let extra_h = if hash_changed { 44.0 } else { 0.0 };
            let win_w = ((PROMPT_BASE_WIDTH + if prompt_nonce.is_some() { 48.0 } else { 0.0 })
                * font_scale)
                .round()
                .min((desktop.screen_width - 48.0).max(400.0));
            let win_h = ((PROMPT_BASE_HEIGHT + extra_h) * font_scale)
                .round()
                .min((desktop.screen_height - 72.0).max(190.0));
            let origin_x = ((desktop.screen_width - win_w) * 0.5).max(24.0).round();
            let origin_y = ((desktop.screen_height - win_h) * 0.36).max(40.0).round();
            let bounds = Bounds::new(
                point(px(origin_x), px(origin_y)),
                size(px(win_w), px(win_h)),
            );

            let title = catalog.tr("Privacy").to_string();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                kind: WindowKind::Normal,
                ..Default::default()
            };

            cx.open_window(options, move |window, cx| {
                cx.new(|cx| {
                    let view = PrivacyPromptView::new(
                        theme,
                        catalog,
                        PrivacyPromptConfig {
                            category_id,
                            app_path,
                            policy_path,
                            plugin_dirs_override,
                            launch_settings_on_link: true,
                            prompt_nonce,
                            hash_changed,
                        },
                        outcome_for_app,
                        window,
                        cx,
                    );
                    window.set_window_title(&view.window_title());
                    view
                })
            })
            .detach();
        });

        return match outcome.get() {
            PromptOutcome::Allowed | PromptOutcome::AllowedOnce => ExitCode::SUCCESS,
            PromptOutcome::Denied | PromptOutcome::OpenedSettings => ExitCode::from(2),
        };
    }

    let platform = match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-Privacy") {
        Ok(p) => p,
        Err(err) => {
            eprintln!("renku-privacy: failed to initialize RenkuPlatform: {err}");
            return ExitCode::FAILURE;
        }
    };

    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        let theme = HaikuTheme::from_system();
        let catalog = Catalog::from_system_locale();
        let m = theme.metrics();
        let font_scale = (m.plain_font / 12.0).clamp(1.0, 2.0);
        let desktop = bridge::query_desktop_layout(scale_factor);
        let max_w = (desktop.screen_width - 48.0).max(520.0);
        let max_h = (desktop.screen_height - 72.0).max(380.0);
        let win_w = (BASE_WINDOW_WIDTH * font_scale).round().min(max_w);
        let win_h = (BASE_WINDOW_HEIGHT * font_scale).round().min(max_h);

        let origin_x = ((desktop.screen_width - win_w) * 0.5).max(24.0).round();
        let origin_y = ((desktop.screen_height - win_h) * 0.45).max(40.0).round();
        let bounds = Bounds::new(
            point(px(origin_x), px(origin_y)),
            size(px(win_w), px(win_h)),
        );
        let title = catalog.tr("Privacy").to_string();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            kind: WindowKind::Normal,
            ..Default::default()
        };

        let use_sys = explicit_policy.is_none()
            && renku_shell::privacy_ffi::is_installed()
            && privacy::load_system_privacy_state().is_ok();
        let show_not_installed =
            explicit_policy.is_none() && !renku_shell::privacy_ffi::is_installed();

        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                PrivacyView::new(
                    theme,
                    catalog,
                    PrivacyConfig {
                        policy_path,
                        state_path,
                        demo_state,
                        installed_apps_override: None,
                        plugin_dirs_override,
                        enable_live_poll: true,
                        use_system_privacy: use_sys,
                        show_not_installed_banner: show_not_installed,
                        initial_capability,
                        system_state_override: None,
                        set_enabled_override: None,
                    },
                    window,
                    cx,
                )
            })
        })
        .detach();
    });

    ExitCode::SUCCESS
}
