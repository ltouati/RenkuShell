// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Control Center — borderless floating GPUI popover anchored cleanly
//! 8px from Deskbar across Bottom, Top-Right, and Top-Left layouts.

#![forbid(unsafe_code)]

mod actions;
mod main_view;
mod panes;
#[cfg(test)]
mod tests;
mod types;

use crate::types::{
    ActivePane, ControlCenterConfig, ControlCenterView, popover_dimensions_for_count,
};
use gpui::{
    App, AppContext, Application, Bounds, WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::anchor::{
    closest_screen_edge, compute_popover_rect, popover_max_height, shell_popover_window_flags,
    slide_start_origin,
};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::instance::{ToggleAction, dismiss_if_running, pid_file_for, toggle_acquire};
use renku_shell::layout::{ControlCenterLayout, DEFAULT_HIDDEN_WIDGETS};
use renku_shell::plugins;
use renku_shell::shell_anim::WindowSlideController;
use std::process::ExitCode;

const CONTROL_CENTER_USAGE: &str = "\
Usage: ControlCenter [OPTIONS]

RenkuOS Control Center popover.

Options:
  --keep-open          Keep popover open when focus leaves
  --pane=<NAME>        Open directly to a pane (wifi, bluetooth, sound,
                       display, battery, dnd, customize)
  -h, --help           Show this help message and exit";

pub(crate) fn is_help_flag(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == "-h" || a == "--help")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if is_help_flag(&args) {
        println!("{CONTROL_CENTER_USAGE}");
        return ExitCode::SUCCESS;
    }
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
        let plugin_dirs = plugins::resolved_cc_widget_dirs();
        let discovered_paths = plugins::discover_executables(&plugin_dirs);
        let saved_layout = ControlCenterLayout::load_raw(&ControlCenterLayout::default_path());
        let estimated_visible_widgets = if saved_layout.has_saved_prefs {
            discovered_paths
                .len()
                .saturating_sub(saved_layout.hidden.len())
        } else {
            discovered_paths
                .len()
                .saturating_sub(DEFAULT_HIDDEN_WIDGETS.len())
        };
        let (pop_w, pop_h, _) =
            popover_dimensions_for_count(&theme, estimated_visible_widgets, max_h);
        let target = compute_popover_rect(layout, pop_w, pop_h);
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
                let slide_for_resize = slide.clone();
                let resize_cb: std::rc::Rc<dyn Fn(f32)> = std::rc::Rc::new(move |desired_h: f32| {
                    let clamped_h = desired_h.clamp(380.0, max_h);
                    let next_target = compute_popover_rect(layout, pop_w, clamped_h);
                    let next_edge = closest_screen_edge(layout, next_target);
                    let next_off = slide_start_origin(layout, next_target, next_edge);
                    slide_for_resize.update_frame(next_target, next_off);
                });
                cx.new(|cx| {
                    let mut view = ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: !keep_open,
                            popover_width: target.width,
                            initial_pane,
                            layout_path: None,
                        },
                        window,
                        cx,
                    );
                    view.popover_height = target.height;
                    view.set_dismiss_slide(dismiss_cb);
                    view.set_resize_popover(resize_cb);
                    view
                })
            })
            .detach();
    });
    ExitCode::SUCCESS
}
