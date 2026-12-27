// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Native global shortcut registration (`shortcuts_settings`) for RenkuShell:
//! - `Alt+Shift+C` -> `RenkuControlCenter`
//! - `Alt+Shift+N` -> `RenkuNotificationCenter`

#![forbid(unsafe_code)]

use crate::bridge;
use std::path::Path;

pub const DEFAULT_SHORTCUTS_PATH: &str = "/boot/home/config/settings/shortcuts_settings";

// Verified against RenkuOS/Haiku `src/data/keymaps/US-International.keymap`:
pub const HAIKU_KEY_C: u32 = 0x4e;
pub const HAIKU_KEY_N: u32 = 0x51;

pub const HAIKU_MOD_SHIFT: u32 = 0x01;
pub const HAIKU_MOD_COMMAND: u32 = 0x02;
pub const HAIKU_MOD_CONTROL: u32 = 0x04;
pub const HAIKU_MOD_OPTION: u32 = 0x40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub display_keys: &'static str,
    pub command: String,
    pub match_substr: &'static str,
    pub key_code: u32,
    pub required_mods: u32,
    pub forbidden_mods: u32,
}

/// Resolves the best available binary path, preferring an installed system or
/// user package path cleanly.
pub fn resolve_shell_binary(system_path: &str, user_path: &str) -> String {
    if Path::new(system_path).exists() {
        return system_path.to_string();
    }
    if Path::new(user_path).exists() {
        return user_path.to_string();
    }
    system_path.to_string()
}

/// Returns the canonical global shortcut bindings for Control Center and
/// Notification Center.
pub fn default_shell_shortcuts(cc_bin: &str, nc_bin: &str) -> [ShortcutBinding; 2] {
    let required = HAIKU_MOD_COMMAND | HAIKU_MOD_SHIFT;
    let forbidden = HAIKU_MOD_CONTROL | HAIKU_MOD_OPTION;
    [
        ShortcutBinding {
            display_keys: "Alt+Shift+C",
            command: cc_bin.to_string(),
            match_substr: "RenkuControlCenter",
            key_code: HAIKU_KEY_C,
            required_mods: required,
            forbidden_mods: forbidden,
        },
        ShortcutBinding {
            display_keys: "Alt+Shift+N",
            command: nc_bin.to_string(),
            match_substr: "RenkuNotificationCenter",
            key_code: HAIKU_KEY_N,
            required_mods: required,
            forbidden_mods: forbidden,
        },
    ]
}

/// Installs both `Alt+Shift+C` (Control Center) and `Alt+Shift+N`
/// (Notification Center) idempotently into `shortcuts_settings`.
pub fn install_shell_shortcuts() -> Result<Vec<String>, String> {
    let home = renku_kit::user_home_dir("/boot/home");
    let shortcuts_path = home.join("config/settings/shortcuts_settings");
    if let Ok(meta) = std::fs::symlink_metadata(&shortcuts_path)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "Refusing to modify symlinked shortcuts file {}",
            shortcuts_path.display()
        ));
    }
    let shortcuts_path_str = shortcuts_path.to_string_lossy().into_owned();
    let cc_user = home.join("config/apps/RenkuControlCenter");
    let nc_user = home.join("config/apps/RenkuNotificationCenter");
    let cc = resolve_shell_binary(
        "/boot/system/apps/RenkuControlCenter",
        &cc_user.to_string_lossy(),
    );
    let nc = resolve_shell_binary(
        "/boot/system/apps/RenkuNotificationCenter",
        &nc_user.to_string_lossy(),
    );
    let bindings = default_shell_shortcuts(&cc, &nc);
    let mut messages = Vec::with_capacity(bindings.len());
    for b in bindings {
        if bridge::install_global_shortcut(
            &shortcuts_path_str,
            &b.command,
            b.match_substr,
            b.key_code,
            b.required_mods,
            b.forbidden_mods,
        ) {
            messages.push(format!(
                "Installed {} -> {} in {}",
                b.display_keys, b.command, shortcuts_path_str
            ));
        } else if cfg!(not(target_os = "haiku")) {
            messages.push(format!(
                "Dry-run (non-RenkuOS host): would bind {} (key={:#x}, mod={:#x}) -> {}",
                b.display_keys, b.key_code, b.required_mods, b.command
            ));
        } else {
            return Err(format!(
                "Failed to register {} -> {} in {}",
                b.display_keys, b.command, shortcuts_path_str
            ));
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defines_disjoint_alt_shift_c_and_n_shortcuts() {
        let bindings = default_shell_shortcuts(
            "/boot/system/apps/RenkuControlCenter",
            "/boot/system/apps/RenkuNotificationCenter",
        );
        assert_eq!(bindings[0].display_keys, "Alt+Shift+C");
        assert_eq!(bindings[0].key_code, HAIKU_KEY_C);
        assert_eq!(bindings[0].match_substr, "RenkuControlCenter");
        assert_eq!(
            bindings[0].required_mods,
            HAIKU_MOD_COMMAND | HAIKU_MOD_SHIFT
        );
        assert_eq!(bindings[0].required_mods & bindings[0].forbidden_mods, 0);

        assert_eq!(bindings[1].display_keys, "Alt+Shift+N");
        assert_eq!(bindings[1].key_code, HAIKU_KEY_N);
        assert_eq!(bindings[1].match_substr, "RenkuNotificationCenter");
        assert_eq!(
            bindings[1].required_mods,
            HAIKU_MOD_COMMAND | HAIKU_MOD_SHIFT
        );
        assert_eq!(bindings[1].required_mods & bindings[1].forbidden_mods, 0);
    }

    #[test]
    fn resolves_existing_binary_or_falls_back_to_system_path() {
        let resolved = resolve_shell_binary(
            "/nonexistent/system/RenkuControlCenter",
            "/nonexistent/user/RenkuControlCenter",
        );
        assert_eq!(resolved, "/nonexistent/system/RenkuControlCenter");

        let tmp = std::env::temp_dir().join(format!(
            "renku-shortcut-bin-test-{}",
            std::process::id()
        ));
        let _ = std::fs::write(&tmp, b"");
        let resolved_existing = resolve_shell_binary(
            "/nonexistent/system/RenkuControlCenter",
            &tmp.display().to_string(),
        );
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(resolved_existing, tmp.display().to_string());
    }
}
