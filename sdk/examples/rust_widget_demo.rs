// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Minimal Rust Control Center widget using `renku-shell-sdk` (zero dependencies).

#![forbid(unsafe_code)]

use renku_shell_sdk::{ControlCenterWidget, WidgetSpec, run_widget};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, PathBuf};

fn state_file_path() -> PathBuf {
    let home = std::env::var("HOME")
        .ok()
        .filter(|h| {
            !h.is_empty()
                && h.starts_with('/')
                && !std::path::Path::new(h)
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
        })
        .unwrap_or_else(|| "/boot/home".to_string());
    PathBuf::from(home).join("config/cache/RenkuShell/rust_focus_widget.on")
}

fn is_regular_state_file(path: &std::path::Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.is_file() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

struct FocusModeWidget;

impl ControlCenterWidget for FocusModeWidget {
    fn render(&self) -> WidgetSpec {
        let active = is_regular_state_file(&state_file_path());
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
            if is_regular_state_file(&state_file) {
                let _ = fs::remove_file(&state_file);
            } else if fs::symlink_metadata(&state_file).is_err() {
                if let Some(parent) = state_file.parent() {
                    let mut builder = fs::DirBuilder::new();
                    builder.recursive(true).mode(0o700);
                    let _ = builder.create(parent);
                }
                let mut opts = OpenOptions::new();
                opts.write(true).create_new(true).mode(0o600);
                if let Ok(mut file) = opts.open(&state_file) {
                    let _ = file.write_all(b"1");
                }
            }
        }
        Ok(Some(self.render()))
    }
}

fn main() {
    run_widget(FocusModeWidget);
}
