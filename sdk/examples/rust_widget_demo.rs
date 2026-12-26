// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Minimal Rust Control Center widget using `renku-shell-sdk` (zero dependencies).

use renku_shell_sdk::{ControlCenterWidget, WidgetSpec, run_widget};
use std::path::Path;

const STATE_FILE: &str = "/tmp/renku_rust_focus_widget.on";

struct FocusModeWidget;

impl ControlCenterWidget for FocusModeWidget {
    fn render(&self) -> WidgetSpec {
        let active = Path::new(STATE_FILE).exists();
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
            if Path::new(STATE_FILE).exists() {
                let _ = std::fs::remove_file(STATE_FILE);
            } else {
                let _ = std::fs::write(STATE_FILE, b"1");
            }
        }
        Ok(Some(self.render()))
    }
}

fn main() {
    run_widget(FocusModeWidget);
}
