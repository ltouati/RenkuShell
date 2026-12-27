// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Minimal Rust Control Center widget using `renku-shell-sdk` (zero dependencies).

use renku_shell_sdk::{ControlCenterWidget, WidgetSpec, run_widget};
use std::path::PathBuf;

fn state_file_path() -> PathBuf {
    let home = std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "/boot/home".to_string());
    PathBuf::from(home).join("config/cache/RenkuShell/rust_focus_widget.on")
}

struct FocusModeWidget;

impl ControlCenterWidget for FocusModeWidget {
    fn render(&self) -> WidgetSpec {
        let active = state_file_path().exists();
        WidgetSpec::toggle(
            "focus-mode",
            "Focus Mode",
            if active { "Active" } else { "Off" },
            active,
        )
        .icon("moon")
        .accent("#5b4fd6")
        .order(15)
    }

    fn on_action(
        &self,
        action_id: &str,
        _value: Option<f32>,
    ) -> Result<Option<WidgetSpec>, String> {
        if action_id == "toggle" {
            let state_file = state_file_path();
            if state_file.exists() {
                let _ = std::fs::remove_file(&state_file);
            } else {
                if let Some(parent) = state_file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&state_file, b"1");
            }
        }
        Ok(Some(self.render()))
    }
}

fn main() {
    run_widget(FocusModeWidget);
}
