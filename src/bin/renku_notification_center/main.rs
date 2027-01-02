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
use renku_shell::anchor::{
    closest_screen_edge, compute_drawer_rect_sized, shell_popover_window_flags, slide_start_origin,
};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::shell_anim::WindowSlideController;
use std::process::ExitCode;

const NOTIFICATION_CENTER_USAGE: &str = "\
Usage: NotificationCenter [OPTIONS]

RenkuOS persistent Notification Center drawer.

Options:
  --keep-open          Keep drawer open when focus leaves
  --preview-sample     Show sample notifications when history is empty
  -h, --help           Show this help message and exit";

pub(crate) fn is_help_flag(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == "-h" || a == "--help")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if is_help_flag(&args) {
        println!("{NOTIFICATION_CENTER_USAGE}");
        return ExitCode::SUCCESS;
    }
    let keep_open = args.iter().any(|a| a == "--keep-open");
    let preview_sample = args.iter().any(|a| a == "--preview-sample");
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
        let target = compute_drawer_rect_sized(layout, drawer_w, drawer_max_h);
        let edge = closest_screen_edge(layout, target);
        let start = slide_start_origin(layout, target, edge);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(start.0), px(start.1)),
                size(px(target.width), px(target.height)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };

        let platform_for_slide = platform_for_run.clone();
        platform_for_run
            .open_window_with_flags(shell_popover_window_flags(), options, cx, move |window, cx| {
                let slide = WindowSlideController::new(
                    platform_for_slide,
                    window.window_handle(),
                    start,
                    target,
                );
                slide.start_slide_in(cx);
                slide.register_external_quit_handler(cx);
                let dismiss_cb = slide.dismiss_callback();
                cx.new(|cx| {
                    let mut view = NotificationCenterView::new(
                        theme,
                        catalog,
                        target.height,
                        !keep_open,
                        preview_sample,
                        window,
                        cx,
                    );
                    view.set_dismiss_slide(dismiss_cb);
                    view
                })
            })
            .detach();
    });
    ExitCode::SUCCESS
}
