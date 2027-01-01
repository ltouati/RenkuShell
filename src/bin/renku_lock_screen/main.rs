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

const B_BUSY: i32 = -2147483634;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let demo_preview = args.iter().any(|a| a == "--demo-preview");
    let scale_factor = std::env::var("RENKU_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(1.0);

    let locked_by_us = Arc::new(AtomicBool::new(false));
    let exit_failed = Arc::new(AtomicBool::new(false));
    let unlocked_flag = Arc::new(AtomicBool::new(false));

    let locked_for_app = locked_by_us.clone();
    let failed_for_app = exit_failed.clone();
    let unlocked_for_app = unlocked_flag.clone();

    let platform = match gpui_renku::RenkuPlatform::new("application/x-vnd.RenkuOS-LockScreen") {
        Ok(p) => p,
        Err(err) => {
            eprintln!("renku-lock-screen: failed to initialize RenkuPlatform: {err}");
            return ExitCode::FAILURE;
        }
    };

    let app = Application::with_platform(platform);
    app.run(move |cx: &mut App| {
        if !demo_preview {
            // Must run after RenkuPlatform::new() has initialized BApplication (be_app).
            match bridge::lock_session() {
                Ok(()) => {
                    locked_for_app.store(true, Ordering::Release);
                }
                Err(rc) if rc == B_BUSY => {
                    // Another LockScreen instance already owns the session lock.
                    cx.quit();
                    return;
                }
                Err(rc) => {
                    eprintln!(
                        "renku-lock-screen: session lock failed ({rc}); refusing unguarded lock"
                    );
                    failed_for_app.store(true, Ordering::Release);
                    cx.quit();
                    return;
                }
            }
        }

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

    if locked_by_us.load(Ordering::Acquire) && unlocked_flag.load(Ordering::Acquire) {
        let _ = bridge::unlock_session();
    }
    if exit_failed.load(Ordering::Acquire) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
