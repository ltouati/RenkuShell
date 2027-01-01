// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Privacy preference pane — manage which applications are permitted
//! to capture and share the screen, with live session status, recent blocked
//! requests, and instant live revocation.

#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;
mod view;

use crate::view::{BASE_WINDOW_HEIGHT, BASE_WINDOW_WIDTH, PrivacyConfig, PrivacyView};
use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowKind, WindowOptions,
    point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::privacy;
use std::path::PathBuf;
use std::process::ExitCode;

fn parse_arg_value(args: &[String], flag: &str) -> Option<PathBuf> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| PathBuf::from(&w[1]))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let policy_path = parse_arg_value(&args, "--policy")
        .unwrap_or_else(|| PathBuf::from(privacy::DEFAULT_POLICY_PATH));
    let state_path = parse_arg_value(&args, "--state")
        .unwrap_or_else(|| PathBuf::from(privacy::DEFAULT_STATE_PATH));
    let plugin_dirs_override = parse_arg_value(&args, "--privacy-plugins-dir").map(|d| vec![d]);
    let demo_state = args.iter().any(|a| a == "--demo-state");

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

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
