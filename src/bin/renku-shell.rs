// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuShell CLI helper for installing/removing the Deskbar tray replicant
//! and launching Control Center / Notification Center.

#![forbid(unsafe_code)]

use renku_shell::bridge;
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
        Some("--control-center") => {
            let _ = Command::new("/boot/system/apps/RenkuControlCenter").spawn();
        }
        Some("--notification-center") => {
            let _ = Command::new("/boot/system/apps/RenkuNotificationCenter").spawn();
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
                "Usage: renku-shell [--install-tray [path] | --remove-tray | --control-center | --notification-center | --test-notification [group title body]]"
            );
        }
    }
}
