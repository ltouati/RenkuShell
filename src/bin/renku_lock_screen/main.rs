// Copyright 2027, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuOS Haiku-style GPUI Lock Screen binary (`/boot/system/apps/LockScreen`).

#![forbid(unsafe_code)]

mod view;

use crate::view::{LockScreenConfig, LockScreenView};
use gpui::{
    App, AppContext, Application, Bounds, WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use renku_kit::HaikuTheme;
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let demo_preview = args.iter().any(|a| a == "--demo-preview");
    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let locked_by_us = if !demo_preview {
        match bridge::lock_session() {
            Ok(()) => true,
            Err(rc) => {
                // B_BUSY (-2147483634): another LockScreen already owns the lock.
                if rc == -2147483634 {
                    return ExitCode::SUCCESS;
                }
                eprintln!(
                    "renku-lock-screen: session lock failed ({rc}); refusing unguarded lock"
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        false
    };

    let unlocked_flag = Arc::new(AtomicBool::new(false));
    let unlocked_for_app = unlocked_flag.clone();

    let platform = match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-LockScreen") {
        Ok(p) => p,
        Err(err) => {
            if locked_by_us {
                let _ = bridge::unlock_session();
            }
            eprintln!("renku-lock-screen: failed to initialize RenkuPlatform: {err}");
            return ExitCode::FAILURE;
        }
    };

    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        let theme = HaikuTheme::from_system();
        let catalog = Catalog::from_system_locale();
        let desktop = bridge::query_desktop_layout(scale_factor);
        let bounds = Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(desktop.screen_width), px(desktop.screen_height)),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                LockScreenView::new(
                    theme,
                    catalog,
                    LockScreenConfig { demo_preview },
                    unlocked_for_app,
                    window,
                    cx,
                )
            })
        })
        .detach();
    });

    if locked_by_us && unlocked_flag.load(Ordering::Acquire) {
        let _ = bridge::unlock_session();
    }
    ExitCode::SUCCESS
}
