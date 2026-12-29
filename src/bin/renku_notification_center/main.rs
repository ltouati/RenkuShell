// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Persistent Notification Center — borderless floating GPUI drawer
//! anchored cleanly to Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

mod render;
#[cfg(test)]
mod tests;
mod view;

use crate::view::{BASE_DRAWER_MAX_HEIGHT, BASE_DRAWER_WIDTH, NotificationCenterView};
use gpui::{
    App, AppContext, Application, Bounds, WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::anchor::{SurfaceRect, compute_drawer_rect_sized, shell_popover_window_flags};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use std::process::ExitCode;

fn main() -> ExitCode {
    let keep_open = std::env::args().any(|a| a == "--keep-open");
    let preview_sample = std::env::args().any(|a| a == "--preview-sample");
    let pid_path = pid_file_for("notification-center");
    let (action, _guard) = toggle_acquire(pid_path);
    match action {
        ToggleAction::ClosedExisting => return ExitCode::SUCCESS,
        ToggleAction::Failed => {
            eprintln!("renku-notification-center: could not acquire single-instance lock");
            return ExitCode::FAILURE;
        }
        ToggleAction::Run => {}
    }
    // Close Control Center if open so shell surfaces never overlap.
    dismiss_if_running(&pid_file_for("control-center"));

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let platform =
        match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-NotificationCenter") {
            Ok(p) => p,
            Err(err) => {
                eprintln!("renku-notification-center: failed to initialize RenkuPlatform: {err}");
                return ExitCode::FAILURE;
            }
        };
    let platform_for_run = platform.clone();
    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        cx.on_app_quit(|_| async {
            bridge::system_watcher_stop();
        })
        .detach();
        let theme = HaikuTheme::from_system();
        let catalog = Catalog::from_system_locale();
        let layout = bridge::query_desktop_layout(scale_factor);
        let font_scale = (theme.metrics().plain_font / 12.0).clamp(1.0, 2.0);
        let drawer_w = (BASE_DRAWER_WIDTH * font_scale).round();
        let drawer_max_h = (BASE_DRAWER_MAX_HEIGHT * font_scale).round();
        let SurfaceRect {
            x,
            y,
            width,
            height,
        } = compute_drawer_rect_sized(layout, drawer_w, drawer_max_h);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(x), px(y)),
                size(px(width), px(height)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };

        platform_for_run
            .open_window_with_flags(shell_popover_window_flags(), options, cx, move |window, cx| {
                cx.new(|cx| {
                    NotificationCenterView::new(
                        theme,
                        catalog,
                        height,
                        !keep_open,
                        preview_sample,
                        window,
                        cx,
                    )
                })
            })
            .detach();
    });
    ExitCode::SUCCESS
}
