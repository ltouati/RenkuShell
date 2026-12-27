// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Control Center — borderless floating GPUI popover anchored cleanly
//! 8px from Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

mod actions;
mod main_view;
mod panes;
mod types;

use crate::types::{
    ActivePane, ControlCenterConfig, ControlCenterView, popover_dimensions_for_count,
};
use gpui::{
    App, AppContext, Application, Bounds, WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::anchor::{
    SurfaceRect, compute_popover_rect, popover_max_height, shell_popover_window_flags,
};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::plugins;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let keep_open = args.iter().any(|a| a == "--keep-open");
    let initial_pane = if args.iter().any(|a| a == "--pane=wifi") {
        ActivePane::Wifi
    } else if args.iter().any(|a| a == "--pane=bluetooth") {
        ActivePane::Bluetooth
    } else if args.iter().any(|a| a == "--pane=sound") {
        ActivePane::Sound
    } else if args.iter().any(|a| a == "--pane=display") {
        ActivePane::Display
    } else if args.iter().any(|a| a == "--pane=battery") {
        ActivePane::Battery
    } else if args.iter().any(|a| a == "--pane=dnd") {
        ActivePane::Dnd
    } else if args.iter().any(|a| a == "--pane=customize") {
        ActivePane::Customize
    } else {
        ActivePane::Main
    };
    let pid_path = pid_file_for("control-center");
    let (action, _guard) = toggle_acquire(pid_path);
    match action {
        ToggleAction::ClosedExisting => return ExitCode::SUCCESS,
        ToggleAction::Failed => {
            eprintln!("renku-control-center: could not acquire single-instance lock");
            return ExitCode::FAILURE;
        }
        ToggleAction::Run => {}
    }
    // Close Notification Center if open so shell popovers never overlap.
    dismiss_if_running(&pid_file_for("notification-center"));

    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let platform = match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-ControlCenter") {
        Ok(p) => p,
        Err(err) => {
            eprintln!("renku-control-center: failed to initialize RenkuPlatform: {err}");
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
        let max_h = popover_max_height(layout);
        // Estimate initial height via fast stat-only plugin discovery (zero
        // subprocess spawns on the UI thread); SDK widgets render asynchronously
        // inside `ControlCenterView::new`.
        let plugin_dirs: Vec<PathBuf> = plugins::CONTROL_CENTER_WIDGET_DIRS
            .iter()
            .map(PathBuf::from)
            .collect();
        let discovered_widget_count = plugins::discover_executables(&plugin_dirs).len();
        let (pop_w, pop_h, _) =
            popover_dimensions_for_count(&theme, discovered_widget_count, max_h);
        let SurfaceRect {
            x,
            y,
            width,
            height,
        } = compute_popover_rect(layout, pop_w, pop_h);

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
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: !keep_open,
                            popover_width: width,
                            initial_pane,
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
