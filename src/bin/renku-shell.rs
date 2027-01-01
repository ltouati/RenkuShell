// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! RenkuShell CLI helper for installing/removing the Deskbar tray replicant
//! and launching Control Center / Notification Center.

#![forbid(unsafe_code)]

use renku_shell::bridge;
use renku_shell::plugins;
use renku_shell::privacy;
use renku_shell::shortcuts;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path};
use std::process::{Command, ExitCode};

const DEFAULT_TRAY_ADDON: &str = "/boot/system/add-ons/RenkuShell/RenkuShellTray";

fn validate_tray_addon_path(raw: &str) -> Result<(), String> {
    validate_tray_addon_path_inner(raw, cfg!(target_os = "haiku"))
}

fn validate_tray_addon_path_inner(raw: &str, check_fs: bool) -> Result<(), String> {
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
    if check_fs {
        let Some(parent) = path.parent() else {
            return Err("tray add-on must reside in a trusted directory".to_string());
        };
        if !plugins::is_trusted_dir(parent) {
            return Err("tray add-on parent directory is not trusted".to_string());
        }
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
        let canon = fs::canonicalize(path)
            .map_err(|e| format!("cannot canonicalize tray add-on '{raw}': {e}"))?;
        if !canon.parent().is_some_and(plugins::is_trusted_dir) {
            return Err("canonical tray add-on parent directory is not trusted".to_string());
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
            if let Err(err) = Command::new("/boot/system/apps/ControlCenter").spawn() {
                eprintln!("Failed to launch ControlCenter: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--notification-center") => {
            if let Err(err) = Command::new("/boot/system/apps/NotificationCenter").spawn() {
                eprintln!("Failed to launch NotificationCenter: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--lock") => {
            if let Err(err) = Command::new("/boot/system/apps/LockScreen").spawn() {
                eprintln!("Failed to launch Lock Screen: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--privacy") => {
            if let Err(err) = Command::new("/boot/system/preferences/Privacy").spawn() {
                eprintln!("Failed to launch Privacy preferences: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("--privacy-prompt") => {
            let Some(app_path) = args.get(1) else {
                eprintln!("Usage: renku-shell --privacy-prompt <app-path> [category-id]");
                return ExitCode::FAILURE;
            };
            let category = args
                .get(2)
                .map(|s| s.as_str())
                .unwrap_or("screen-sharing");
            match Command::new("/boot/system/preferences/Privacy")
                .args(["--prompt", "--category", category, "--app", app_path])
                .status()
            {
                Ok(st) if st.code() == Some(0) => ExitCode::SUCCESS,
                Ok(st) if st.code() == Some(2) => ExitCode::from(2),
                Ok(_) | Err(_) => ExitCode::FAILURE,
            }
        }
        Some("--privacy-list") => {
            let pol_path = args
                .get(1)
                .map(Path::new)
                .unwrap_or_else(|| Path::new(privacy::DEFAULT_POLICY_PATH));
            match privacy::load_policy(pol_path) {
                Ok(policy) => {
                    let state = privacy::load_capture_state(Path::new(privacy::DEFAULT_STATE_PATH));
                    for entry in &policy.apps {
                        let status = if entry.allowed { "allowed" } else { "denied" };
                        let live = if state.is_actively_capturing(&entry.path) {
                            " [capturing]"
                        } else {
                            ""
                        };
                        println!("{status}\t{}{live}", entry.path);
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--privacy-allow") | Some("--privacy-revoke") => {
            let allow = args.first().map(|s| s.as_str()) == Some("--privacy-allow");
            let Some(app_path) = args.get(1) else {
                eprintln!(
                    "Usage: renku-shell {} <app-path> [policy-path]",
                    args[0]
                );
                return ExitCode::FAILURE;
            };
            let pol_path = args
                .get(2)
                .map(Path::new)
                .unwrap_or_else(|| Path::new(privacy::DEFAULT_POLICY_PATH));
            let mut policy = match privacy::load_policy(pol_path) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("Error: {err}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(err) = policy.set_allowed(app_path, allow) {
                eprintln!("Error: {err}");
                return ExitCode::FAILURE;
            }
            match privacy::save_and_notify(pol_path, &policy) {
                Ok(reloaded) => {
                    let verb = if allow { "Allowed" } else { "Revoked" };
                    let suffix = if reloaded { " (reloaded live)" } else { "" };
                    println!("{verb} screen sharing for {app_path}{suffix}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--privacy-remove") => {
            let Some(app_path) = args.get(1) else {
                eprintln!("Usage: renku-shell --privacy-remove <app-path> [policy-path]");
                return ExitCode::FAILURE;
            };
            let pol_path = args
                .get(2)
                .map(Path::new)
                .unwrap_or_else(|| Path::new(privacy::DEFAULT_POLICY_PATH));
            let mut policy = match privacy::load_policy(pol_path) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("Error: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let removed = policy.remove(app_path);
            match privacy::save_and_notify(pol_path, &policy) {
                Ok(_) => {
                    if removed {
                        println!("Removed {app_path} from screen sharing policy");
                    } else {
                        println!("{app_path} was not in screen sharing policy");
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--sdk-dirs") => {
            println!("Control Center widgets:");
            for d in plugins::resolved_cc_widget_dirs() {
                println!("  {}", d.display());
            }
            println!("Today widgets (Notification Center):");
            for d in plugins::resolved_today_widget_dirs() {
                println!("  {}", d.display());
            }
            println!("Notification customizer plugins:");
            for d in plugins::resolved_notif_plugin_dirs() {
                println!("  {}", d.display());
            }
            println!("Declarative notification rules (*.json):");
            for d in plugins::resolved_notif_rule_dirs() {
                println!("  {}", d.display());
            }
            println!("Privacy preference elements:");
            for d in plugins::resolved_privacy_plugin_dirs() {
                println!("  {}", d.display());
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
            let notif_dirs = plugins::resolved_notif_plugin_dirs();
            let notif_plugins = plugins::discover_executables(&notif_dirs);
            println!("Notification customizers ({}):", notif_plugins.len());
            for p in &notif_plugins {
                println!("  - {}", p.display());
            }
            let rule_dirs = plugins::resolved_notif_rule_dirs();
            let rules = plugins::discover_rule_files(&rule_dirs);
            println!("Notification rule files ({}):", rules.len());
            for r in &rules {
                println!("  - {}", r.display());
            }
            let privacy_plugins = plugins::load_privacy_elements();
            println!("Privacy preference elements ({}):", privacy_plugins.len());
            for p in &privacy_plugins {
                println!(
                    "  - [{}] {} ({} allowed) — {}",
                    p.id,
                    p.title,
                    p.allowed_count(),
                    p.plugin_path.display()
                );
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
                "Usage: renku-shell [--install-tray [path] | --remove-tray | --install-shortcuts | --lock | --appearance <light|dark|auto> | --control-center | --notification-center | --privacy | --privacy-list [policy] | --privacy-allow <app> [policy] | --privacy-revoke <app> [policy] | --privacy-remove <app> [policy] | --sdk-dirs | --list-plugins | --test-notification [group title body]]"
            );
            ExitCode::SUCCESS
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_addon_validator_rejects_untrusted_parent_dir() {
        let dir = std::env::temp_dir().join(format!("renku-shell-tray-val-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let addon = dir.join("RenkuShellTray");
        fs::write(&addon, b"elf").unwrap();
        fs::set_permissions(&addon, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_tray_addon_path_inner(&addon.to_string_lossy(), true).is_ok());

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(validate_tray_addon_path_inner(&addon.to_string_lossy(), true).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
