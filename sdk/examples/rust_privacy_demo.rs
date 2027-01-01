// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Minimal Rust Privacy preference pane element using `renku-shell-sdk`
// (zero external dependencies).

#![forbid(unsafe_code)]

use renku_shell_sdk::{
    PrivacyAction, PrivacyAppEntry, PrivacyCategorySpec, PrivacyElement, run_privacy_element,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

fn state_path() -> PathBuf {
    let home = std::env::var("HOME")
        .ok()
        .filter(|h| {
            !h.is_empty()
                && h.starts_with('/')
                && !Path::new(h)
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
        })
        .unwrap_or_else(|| "/boot/home".to_string());
    PathBuf::from(home).join("config/settings/RenkuShell/camera_privacy.tsv")
}

fn load_entries(path: &Path) -> Vec<(String, bool)> {
    let Ok(raw) = fs::read_to_string(path) else {
        return vec![("/boot/system/apps/CodyCam".to_string(), true)];
    };
    raw.lines()
        .filter_map(|line| {
            let (p, flag) = line.split_once('\t')?;
            Some((p.to_string(), flag == "1"))
        })
        .collect()
}

fn save_entries(path: &Path, entries: &[(String, bool)]) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err("missing parent directory".to_string());
    };
    if fs::symlink_metadata(parent).is_err() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)
            .map_err(|e| format!("mkdir failed: {e}"))?;
    }
    let tmp = parent.join(format!(".camera_privacy.tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&tmp)
        .map_err(|e| format!("open failed: {e}"))?;
    for (p, allowed) in entries {
        writeln!(f, "{p}\t{}", if *allowed { "1" } else { "0" })
            .map_err(|e| format!("write failed: {e}"))?;
    }
    let _ = f.set_permissions(fs::Permissions::from_mode(0o644));
    drop(f);
    fs::rename(&tmp, path).map_err(|e| format!("rename failed: {e}"))
}

struct CameraPrivacy;

impl PrivacyElement for CameraPrivacy {
    fn render(&self) -> PrivacyCategorySpec {
        let mut spec = PrivacyCategorySpec::new(
            "camera",
            "Camera",
            "Choose which applications can access your camera.",
        )
        .icon("video")
        .order(30);
        for (p, allowed) in load_entries(&state_path()) {
            spec = spec.entry(PrivacyAppEntry::new(p, allowed));
        }
        spec
    }

    fn on_action(&self, action: &PrivacyAction) -> Result<Option<PrivacyCategorySpec>, String> {
        let path = state_path();
        let mut entries = load_entries(&path);
        match action {
            PrivacyAction::Allow(app) => {
                entries.retain(|(p, _)| p != app);
                entries.push((app.clone(), true));
            }
            PrivacyAction::Revoke(app) => {
                entries.retain(|(p, _)| p != app);
                entries.push((app.clone(), false));
            }
            PrivacyAction::Remove(app) => {
                entries.retain(|(p, _)| p != app);
            }
        }
        save_entries(&path, &entries)?;
        Ok(Some(self.render()))
    }
}

fn main() {
    run_privacy_element(CameraPrivacy);
}
