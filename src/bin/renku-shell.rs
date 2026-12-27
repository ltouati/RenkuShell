// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuShell CLI helper for installing/removing the Deskbar tray replicant
//! and launching Control Center / Notification Center.

#![forbid(unsafe_code)]

use renku_shell::bridge;
use renku_shell::plugins;
use renku_shell::shortcuts;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

const DEFAULT_TRAY_ADDON: &str = "/boot/system/add-ons/RenkuShell/RenkuShellTray";

fn validate_tray_addon_path(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.len() > 512 || raw.contains('\0') {
        return Err("tray add-on path is invalid".to_string());
    }
    let path = Path::new(raw);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("tray add-on path must be a clean absolute path".to_string());
    }
    if cfg!(target_os = "haiku") {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("cannot inspect tray add-on '{raw}': {e}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("tray add-on must be a regular non-symlink file".to_string());
        }
        let euid = bridge::current_euid();
        if meta.uid() != 0 && meta.uid() != euid {
            return Err("tray add-on must be owned by root or current user".to_string());
        }
        let mode = meta.permissions().mode();
        if (mode & 0o022) != 0 || (mode & 0o6000) != 0 {
            return Err(
                "tray add-on must not be group/world-writable or SUID/SGID".to_string(),
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("--install-tray") => {
            let path = args
                .get(1)
                .map(|s| s.as_str())
                .unwrap_or(DEFAULT_TRAY_ADDON);
            if let Err(err) = validate_tray_addon_path(path) {
                eprintln!("Error: {err}");
                return ExitCode::FAILURE;
            }
            match bridge::install_tray(path) {
                Ok(()) => {
                    println!("Installed RenkuShellTray in Deskbar ({path})");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--remove-tray") => match bridge::remove_tray() {
            Ok(()) => {
                println!("Removed RenkuShellTray from Deskbar");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Error: {err}");
                ExitCode::FAILURE
            }
        },
        Some("--install-shortcuts") | Some("--install-shortcut") => {
            match shortcuts::install_shell_shortcuts() {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--appearance") => {
            let mode = match args.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("light") => Some(0u8),
                Some("dark") => Some(1u8),
                Some("auto") => Some(2u8),
                _ => None,
            };
            match mode {
                Some(m) if bridge::set_appearance_mode(m) => {
                    println!("Set appearance mode to {}", args[1]);
                    ExitCode::SUCCESS
                }
                Some(_) => {
                    eprintln!("Failed to set appearance mode (unsupported OS build?)");
                    ExitCode::FAILURE
                }
                None => {
                    eprintln!("Usage: renku-shell --appearance <light|dark|auto>");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--control-center") => {
            if let Err(err) = Command::new("/boot/system/apps/RenkuControlCenter").spawn() {
                eprintln!("Failed to launch RenkuControlCenter: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--notification-center") => {
            if let Err(err) = Command::new("/boot/system/apps/RenkuNotificationCenter").spawn() {
                eprintln!("Failed to launch RenkuNotificationCenter: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--sdk-dirs") => {
            println!("Control Center widgets:");
            for d in plugins::CONTROL_CENTER_WIDGET_DIRS {
                println!("  {d}");
            }
            println!("Today widgets (Notification Center):");
            for d in plugins::TODAY_WIDGET_DIRS {
                println!("  {d}");
            }
            println!("Notification customizer plugins:");
            for d in plugins::NOTIFICATION_PLUGIN_DIRS {
                println!("  {d}");
            }
            println!("Declarative notification rules (*.json):");
            for d in plugins::NOTIFICATION_RULES_DIRS {
                println!("  {d}");
            }
            ExitCode::SUCCESS
        }
        Some("--list-plugins") => {
            let widgets = plugins::load_control_center_widgets();
            println!("Control Center widgets ({}):", widgets.len());
            for w in &widgets {
                println!(
                    "  - [{}] {} ({:?}) — {}",
                    w.id,
                    w.title,
                    w.kind,
                    w.plugin_path.display()
                );
            }
            let today_widgets = plugins::load_today_widgets();
            println!("Today widgets ({}):", today_widgets.len());
            for w in &today_widgets {
                println!(
                    "  - [{}] {} ({:?}) — {}",
                    w.id,
                    w.title,
                    w.kind,
                    w.plugin_path.display()
                );
            }
            let notif_dirs: Vec<PathBuf> = plugins::NOTIFICATION_PLUGIN_DIRS
                .iter()
                .map(PathBuf::from)
                .collect();
            let notif_plugins = plugins::discover_executables(&notif_dirs);
            println!("Notification customizers ({}):", notif_plugins.len());
            for p in &notif_plugins {
                println!("  - {}", p.display());
            }
            let rule_dirs: Vec<PathBuf> = plugins::NOTIFICATION_RULES_DIRS
                .iter()
                .map(PathBuf::from)
                .collect();
            let rules = plugins::discover_rule_files(&rule_dirs);
            println!("Notification rule files ({}):", rules.len());
            for r in &rules {
                println!("  - {}", r.display());
            }
            ExitCode::SUCCESS
        }
        Some("--test-notification") => {
            let group = args.get(1).map(|s| s.as_str()).unwrap_or("RenkuOS");
            let title = args
                .get(2)
                .map(|s| s.as_str())
                .unwrap_or("Welcome to RenkuShell");
            let body = args
                .get(3)
                .map(|s| s.as_str())
                .unwrap_or("Persistent Notification Center and Control Center are ready.");
            if bridge::send_test_notification(group, title, body) {
                println!("Sent test notification.");
                ExitCode::SUCCESS
            } else {
                eprintln!("Failed to send test notification.");
                ExitCode::FAILURE
            }
        }
        _ => {
            println!(
                "Usage: renku-shell [--install-tray [path] | --remove-tray | --install-shortcuts | --appearance <light|dark|auto> | --control-center | --notification-center | --sdk-dirs | --list-plugins | --test-notification [group title body]]"
            );
            ExitCode::SUCCESS
        }
    }
}
