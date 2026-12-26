// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuShell CLI helper for installing/removing the Deskbar tray replicant
//! and launching Control Center / Notification Center.

#![forbid(unsafe_code)]

use renku_shell::bridge;
use renku_shell::plugins;
use renku_shell::shortcuts;
use std::path::PathBuf;
use std::process::Command;

const DEFAULT_TRAY_ADDON: &str = "/boot/system/add-ons/RenkuShell/RenkuShellTray";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("--install-tray") => {
            let path = args
                .get(1)
                .map(|s| s.as_str())
                .unwrap_or(DEFAULT_TRAY_ADDON);
            match bridge::install_tray(path) {
                Ok(()) => println!("Installed RenkuShellTray in Deskbar ({path})"),
                Err(err) => {
                    eprintln!("Error: {err}");
                    std::process::exit(1);
                }
            }
        }
        Some("--remove-tray") => match bridge::remove_tray() {
            Ok(()) => println!("Removed RenkuShellTray from Deskbar"),
            Err(err) => {
                eprintln!("Error: {err}");
                std::process::exit(1);
            }
        },
        Some("--install-shortcuts") | Some("--install-shortcut") => {
            match shortcuts::install_shell_shortcuts() {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    std::process::exit(1);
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
                }
                Some(_) => {
                    eprintln!("Failed to set appearance mode (unsupported OS build?)");
                    std::process::exit(1);
                }
                None => {
                    eprintln!("Usage: renku-shell --appearance <light|dark|auto>");
                    std::process::exit(1);
                }
            }
        }
        Some("--control-center") => {
            let _ = Command::new("/boot/system/apps/RenkuControlCenter").spawn();
        }
        Some("--notification-center") => {
            let _ = Command::new("/boot/system/apps/RenkuNotificationCenter").spawn();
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
            } else {
                eprintln!("Failed to send test notification.");
                std::process::exit(1);
            }
        }
        _ => {
            println!(
                "Usage: renku-shell [--install-tray [path] | --remove-tray | --install-shortcuts | --appearance <light|dark|auto> | --control-center | --notification-center | --sdk-dirs | --list-plugins | --test-notification [group title body]]"
            );
        }
    }
}
