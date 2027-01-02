// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Screen-sharing privacy policy store, runtime state reader, and installed
//! application discovery shared between the RenkuOS Privacy preference pane,
//! `renku-shell` CLI, and Reverse-Venus (`gpu_microvm`).

#![forbid(unsafe_code)]

use crate::bridge;
use crate::i18n::Catalog;
pub use crate::privacy_ffi::{PrivacyCapability, PrivacyDecision};
use crate::privacy_ffi;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// System-wide screen-capture allowlist shared with `gpu_microvm` (and future
/// `app_server` capture enforcement).
pub const DEFAULT_POLICY_PATH: &str = "/boot/system/settings/Renku/screen_capture_policy.json";

/// Runtime state published atomically by `gpu_microvm` (active capture
/// channels and recently blocked apps).
pub const DEFAULT_STATE_PATH: &str = "/var/run/venus/capture_state.json";

/// Trusted RenkuOS application installation roots (must stay aligned with
/// `venus_capture_policy.c`).
pub const ALLOWED_APP_ROOTS: [&str; 4] = [
    "/boot/system/apps",
    "/boot/system/non-packaged/apps",
    "/boot/home/config/apps",
    "/boot/home/config/non-packaged/apps",
];

/// Pre-seeded screen-sharing apps used when no policy file exists yet.
pub const DEFAULT_ALLOWED_APPS: [&str; 3] = [
    "/boot/system/apps/Cast",
    "/boot/system/apps/Capture",
    "/boot/system/apps/HaikuRemoteDesktop/HaikuRemoteDesktop",
];

pub const POLICY_VERSION: u32 = 1;
pub const MAX_POLICY_BYTES: usize = 64 * 1024;
pub const MAX_STATE_BYTES: usize = 64 * 1024;
pub const MAX_PATH_LEN: usize = 512;
pub const MAX_POLICY_ENTRIES: usize = 128;
pub const MAX_DISCOVERED_APPS: usize = 512;

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLocation {
    System,
    Home,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureAppEntry {
    pub path: String,
    pub allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenCapturePolicy {
    pub version: u32,
    pub apps: Vec<CaptureAppEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCaptureSession {
    pub path: String,
    pub pid: u32,
    pub since_sec: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeniedCaptureRequest {
    pub path: String,
    pub pid: u32,
    pub at_sec: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureRuntimeState {
    pub active: Vec<ActiveCaptureSession>,
    pub recent_denied: Vec<DeniedCaptureRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub path: String,
    pub location: AppLocation,
}

/// Validates that `path` is a canonical absolute application executable path
/// inside one of RenkuOS's trusted app roots (matching `venus_capture_policy.c`).
pub fn is_valid_app_path(path: &str) -> bool {
    if path.is_empty() || path.len() >= MAX_PATH_LEN {
        return false;
    }
    if !path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    let prefix_ok = ALLOWED_APP_ROOTS.iter().any(|root| {
        path.len() > root.len() + 1
            && path.starts_with(root)
            && path.as_bytes().get(root.len()) == Some(&b'/')
    });
    if !prefix_ok {
        return false;
    }
    if path.bytes().any(|b| b < 0x20 || b == 0x7F) || path.contains("//") {
        return false;
    }
    for seg in path[1..].split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

/// Validates a canonical executable path issued by `privacy_server` (may live
/// under `/boot/system/apps/`, `/boot/system/bin/`, `/boot/home/...`, etc.).
pub fn is_valid_system_app_path(path: &str) -> bool {
    if path.is_empty() || path.len() >= MAX_PATH_LEN {
        return false;
    }
    if !path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    if path.bytes().any(|b| b < 0x20 || b == 0x7F) || path.contains("//") {
        return false;
    }
    for seg in path[1..].split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

/// Persistent per-(app, capability) entry returned by `privacy_server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPrivacyEntry {
    pub path: String,
    pub sha256: String,
    pub capability: PrivacyCapability,
    pub allowed: bool,
    pub updated_at: u64,
}

/// Live active capture/access session returned by `privacy_server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemActiveSession {
    pub session_id: u64,
    pub team: i32,
    pub path: String,
    pub capability: PrivacyCapability,
    pub since: u64,
}

/// Recently denied request returned by `privacy_server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemDeniedRequest {
    pub team: i32,
    pub path: String,
    pub capability: PrivacyCapability,
    pub hash_changed: bool,
    pub at: u64,
}

/// Snapshot of system-wide `privacy_server` state across all 4 capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPrivacyState {
    pub supported: bool,
    pub enabled: bool,
    pub entries: Vec<SystemPrivacyEntry>,
    pub active: Vec<SystemActiveSession>,
    pub recent_denied: Vec<SystemDeniedRequest>,
}

impl Default for SystemPrivacyState {
    fn default() -> Self {
        Self {
            supported: true,
            enabled: true,
            entries: Vec::new(),
            active: Vec::new(),
            recent_denied: Vec::new(),
        }
    }
}

impl SystemPrivacyState {
    pub fn entries_for(&self, cap: PrivacyCapability) -> Vec<&SystemPrivacyEntry> {
        let mut out: Vec<&SystemPrivacyEntry> = self
            .entries
            .iter()
            .filter(|e| e.capability == cap)
            .collect();
        out.sort_by(|a, b| {
            let na = display_name_for_path(&a.path).to_ascii_lowercase();
            let nb = display_name_for_path(&b.path).to_ascii_lowercase();
            na.cmp(&nb).then_with(|| a.path.cmp(&b.path))
        });
        out
    }

    pub fn is_allowed(&self, cap: PrivacyCapability, path: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.capability == cap && e.path == path && e.allowed)
    }

    pub fn allowed_count_for(&self, cap: PrivacyCapability) -> usize {
        self.entries
            .iter()
            .filter(|e| e.capability == cap && e.allowed)
            .count()
    }

    pub fn is_active(&self, cap: PrivacyCapability, path: &str) -> bool {
        self.active
            .iter()
            .any(|a| a.capability == cap && a.path == path)
    }

    pub fn pending_denied_for(&self, cap: PrivacyCapability) -> Vec<&SystemDeniedRequest> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for req in self.recent_denied.iter().rev() {
            if req.capability != cap {
                continue;
            }
            let already_decided = self
                .entries
                .iter()
                .any(|e| e.capability == cap && e.path == req.path);
            if !req.hash_changed && already_decided {
                continue;
            }
            if seen.insert(req.path.as_str()) {
                out.push(req);
            }
        }
        out
    }
}

/// Parses `privacy_list_state_json()` output from `privacy_server`.
pub fn parse_system_state_json(raw: &str) -> Result<SystemPrivacyState, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid privacy_server JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "privacy_server state root must be an object".to_string())?;
    let ver = obj
        .get("version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "privacy_server state missing integer 'version'".to_string())?;
    if ver != u64::from(POLICY_VERSION) {
        return Err(format!("unsupported privacy_server state version: {ver}"));
    }

    let mut state = SystemPrivacyState::default();
    if let Some(supported) = obj.get("supported").and_then(|v| v.as_bool()) {
        state.supported = supported;
    }
    if let Some(enabled) = obj.get("enabled").and_then(|v| v.as_bool()) {
        state.enabled = enabled;
    }
    if !state.supported {
        state.enabled = false;
    }

    if let Some(arr) = obj.get("entries").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(e) = item.as_object() else { continue };
            let Some(path) = e.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_system_app_path(path) {
                continue;
            }
            let Some(cap_str) = e.get("capability").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(cap) = PrivacyCapability::from_wire_or_category(cap_str) else {
                continue;
            };
            let Some(allowed) = e.get("allowed").and_then(|v| v.as_bool()) else {
                continue;
            };
            let sha256 = e
                .get("sha256")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let updated_at = e.get("updated_at").and_then(|v| v.as_u64()).unwrap_or(0);
            state.entries.push(SystemPrivacyEntry {
                path: path.to_string(),
                sha256,
                capability: cap,
                allowed,
                updated_at,
            });
        }
    }

    if let Some(arr) = obj.get("active").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(a) = item.as_object() else { continue };
            let Some(path) = a.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_system_app_path(path) {
                continue;
            }
            let Some(cap_str) = a.get("capability").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(cap) = PrivacyCapability::from_wire_or_category(cap_str) else {
                continue;
            };
            let session_id = a
                .get("session_id")
                .or_else(|| a.get("id"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let team = a.get("team").and_then(|v| v.as_i64()).unwrap_or(-1) as i32;
            let since = a.get("since").and_then(|v| v.as_u64()).unwrap_or(0);
            state.active.push(SystemActiveSession {
                session_id,
                team,
                path: path.to_string(),
                capability: cap,
                since,
            });
        }
    }

    if let Some(arr) = obj.get("recent_denied").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(d) = item.as_object() else { continue };
            let Some(path) = d.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_system_app_path(path) {
                continue;
            }
            let Some(cap_str) = d.get("capability").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(cap) = PrivacyCapability::from_wire_or_category(cap_str) else {
                continue;
            };
            let team = d.get("team").and_then(|v| v.as_i64()).unwrap_or(-1) as i32;
            let hash_changed = d
                .get("hash_changed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let at = d.get("at").and_then(|v| v.as_u64()).unwrap_or(0);
            state.recent_denied.push(SystemDeniedRequest {
                team,
                path: path.to_string(),
                capability: cap,
                hash_changed,
                at,
            });
        }
    }

    Ok(state)
}

/// Fetches the current snapshot from `privacy_server` via `libprivacy.so`.
pub fn load_system_privacy_state() -> Result<SystemPrivacyState, String> {
    let raw = privacy_ffi::list_state_json()?;
    parse_system_state_json(&raw)
}

/// Extracts a clean human-readable application name from its executable path.
pub fn display_name_for_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Classifies an application path as System vs Home for clean secondary metadata.
pub fn location_for_path(path: &str) -> AppLocation {
    if path.starts_with("/boot/home/") {
        AppLocation::Home
    } else {
        AppLocation::System
    }
}

/// Returns a compact, localized subtitle showing where an app lives (never raw
/// redundant full-path spam when simple location suffices).
pub fn location_label(loc: AppLocation, catalog: &Catalog) -> String {
    match loc {
        AppLocation::System => catalog.tr("System Applications").to_string(),
        AppLocation::Home => catalog.tr("Home Applications").to_string(),
    }
}

/// Formats a compact localized relative timestamp for recent blocked requests.
pub fn format_relative_time(now_sec: u64, at_sec: u64, catalog: &Catalog) -> String {
    if at_sec == 0 || now_sec <= at_sec {
        return catalog.tr("Just now").to_string();
    }
    let delta = now_sec - at_sec;
    if delta < 60 {
        catalog.tr("Just now").to_string()
    } else if delta < 3600 {
        let mins = delta / 60;
        format!("{} {}", mins, catalog.tr("min ago"))
    } else if delta < 86_400 {
        let hrs = delta / 3600;
        format!("{} {}", hrs, catalog.tr("hr ago"))
    } else {
        let days = delta / 86_400;
        format!("{} {}", days, catalog.tr("d ago"))
    }
}

impl ScreenCapturePolicy {
    /// Returns the default pre-seeded policy matching `venus_capture_policy.c`
    /// when no policy file has been created yet.
    pub fn default_seeded() -> Self {
        let mut policy = Self {
            version: POLICY_VERSION,
            apps: DEFAULT_ALLOWED_APPS
                .iter()
                .map(|p| CaptureAppEntry {
                    path: (*p).to_string(),
                    allowed: true,
                })
                .collect(),
        };
        policy.sort_entries();
        policy
    }

    pub fn sort_entries(&mut self) {
        self.apps.sort_by(|a, b| {
            let na = display_name_for_path(&a.path).to_ascii_lowercase();
            let nb = display_name_for_path(&b.path).to_ascii_lowercase();
            na.cmp(&nb).then_with(|| a.path.cmp(&b.path))
        });
    }

    pub fn is_allowed(&self, path: &str) -> bool {
        let mut saw_allow = false;
        for entry in &self.apps {
            if entry.path == path {
                if !entry.allowed {
                    return false;
                }
                saw_allow = true;
            }
        }
        saw_allow
    }

    pub fn allowed_count(&self) -> usize {
        let mut dedup: BTreeMap<&str, bool> = BTreeMap::new();
        for entry in &self.apps {
            dedup
                .entry(entry.path.as_str())
                .and_modify(|cur| *cur = *cur && entry.allowed)
                .or_insert(entry.allowed);
        }
        dedup.into_values().filter(|&v| v).count()
    }

    /// Inserts or updates an application's permission. Returns `Ok(true)` if
    /// the policy changed, `Ok(false)` if already in the desired state.
    pub fn set_allowed(&mut self, path: &str, allowed: bool) -> Result<bool, String> {
        if !is_valid_app_path(path) {
            return Err(format!("invalid application path: {path}"));
        }
        if let Some(existing) = self.apps.iter_mut().find(|e| e.path == path) {
            if existing.allowed == allowed {
                return Ok(false);
            }
            existing.allowed = allowed;
            return Ok(true);
        }
        if self.apps.len() >= MAX_POLICY_ENTRIES {
            return Err("maximum number of screen-sharing entries reached".to_string());
        }
        self.apps.push(CaptureAppEntry {
            path: path.to_string(),
            allowed,
        });
        self.sort_entries();
        Ok(true)
    }

    /// Removes an application from the policy (which revokes access).
    pub fn remove(&mut self, path: &str) -> bool {
        let before = self.apps.len();
        self.apps.retain(|e| e.path != path);
        self.apps.len() != before
    }
}

/// Verifies that `parent` is a real non-symlink directory that is not group- or
/// world-writable (`(mode & 0o022) == 0`). Never mutates existing directories.
fn verify_parent_dir_safe(parent: &Path) -> Result<(), String> {
    if parent.as_os_str().is_empty() {
        return Err("policy path has no parent directory".to_string());
    }
    let meta = fs::symlink_metadata(parent)
        .map_err(|e| format!("cannot inspect policy directory: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("policy parent directory must be a real directory".to_string());
    }
    if (meta.permissions().mode() & 0o022) != 0 {
        return Err("policy directory must not be group- or world-writable".to_string());
    }
    Ok(())
}

/// Loads `screen_capture_policy.json` safely with `O_NOFOLLOW | O_NONBLOCK`,
/// bounded size, and parent/file mode checks matching `venus_capture_policy.c`.
/// Falls back to pre-seeded defaults only when the file or parent dir does not exist (`NotFound`).
pub fn load_policy(path: &Path) -> Result<ScreenCapturePolicy, String> {
    let Some(parent) = path.parent() else {
        return Err("policy path has no parent directory".to_string());
    };
    match fs::symlink_metadata(parent) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScreenCapturePolicy::default_seeded());
        }
        Err(err) => return Err(format!("cannot inspect policy directory: {err}")),
        Ok(pmeta) => {
            if pmeta.file_type().is_symlink() || !pmeta.is_dir() {
                return Err("policy parent directory must be a real directory".to_string());
            }
            if (pmeta.permissions().mode() & 0o022) != 0 {
                return Err("policy directory must not be group- or world-writable".to_string());
            }
        }
    }

    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScreenCapturePolicy::default_seeded());
        }
        Err(err) => return Err(format!("cannot open policy file: {err}")),
    };

    let meta = file
        .metadata()
        .map_err(|e| format!("cannot inspect policy file: {e}"))?;
    if !meta.is_file() {
        return Err("policy file must be a regular file".to_string());
    }
    if (meta.permissions().mode() & 0o022) != 0 {
        return Err("policy file must not be group- or world-writable".to_string());
    }
    if meta.len() > MAX_POLICY_BYTES as u64 {
        return Err("policy file exceeds maximum size limit".to_string());
    }

    let mut raw = String::new();
    let mut limited = file.take((MAX_POLICY_BYTES + 1) as u64);
    limited
        .read_to_string(&mut raw)
        .map_err(|e| format!("cannot read policy file: {e}"))?;
    if raw.len() > MAX_POLICY_BYTES {
        return Err("policy file exceeds maximum size limit".to_string());
    }
    parse_policy_json(&raw)
}

/// Parses a policy JSON string using strict schema validation and deny-wins
/// deduplication matching `venus_capture_policy.c`.
pub fn parse_policy_json(raw: &str) -> Result<ScreenCapturePolicy, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid policy JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "policy JSON root must be an object".to_string())?;
    let ver = obj
        .get("version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "policy JSON missing integer 'version'".to_string())?;
    if ver != u64::from(POLICY_VERSION) {
        return Err(format!("unsupported policy version: {ver}"));
    }
    let apps_val = obj
        .get("apps")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "policy JSON missing 'apps' array".to_string())?;
    if apps_val.len() > MAX_POLICY_ENTRIES {
        return Err("policy exceeds maximum entry limit".to_string());
    }

    let mut dedup: BTreeMap<String, bool> = BTreeMap::new();
    for item in apps_val {
        let entry = item
            .as_object()
            .ok_or_else(|| "policy 'apps' entry must be an object".to_string())?;
        let path = entry
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "policy entry missing string 'path'".to_string())?;
        let allowed = entry
            .get("allowed")
            .and_then(|v| v.as_bool())
            .ok_or_else(|| "policy entry missing boolean 'allowed'".to_string())?;
        if !is_valid_app_path(path) {
            continue;
        }
        // Deny wins on duplicate entries, matching venus_capture_policy.c.
        dedup
            .entry(path.to_string())
            .and_modify(|cur| *cur = *cur && allowed)
            .or_insert(allowed);
    }

    let mut policy = ScreenCapturePolicy {
        version: POLICY_VERSION,
        apps: dedup
            .into_iter()
            .map(|(path, allowed)| CaptureAppEntry { path, allowed })
            .collect(),
    };
    policy.sort_entries();
    Ok(policy)
}

/// Atomically writes `screen_capture_policy.json` with `0644` permissions and
/// `O_NOFOLLOW`. Creates missing parent dirs with mode `0755`, and fails closed
/// without modifying permissions if an existing parent directory is writable by
/// group or others (e.g. `/tmp`).
pub fn save_policy(path: &Path, policy: &ScreenCapturePolicy) -> Result<(), String> {
    if policy.apps.len() > MAX_POLICY_ENTRIES {
        return Err("policy exceeds maximum entry limit".to_string());
    }
    let Some(parent) = path.parent() else {
        return Err("policy path has no parent directory".to_string());
    };
    if !parent.as_os_str().is_empty() && fs::symlink_metadata(parent).is_err() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)
            .map_err(|e| format!("cannot create policy directory: {e}"))?;
    }
    verify_parent_dir_safe(parent)?;

    // Deduplicate with deny-wins & validate before serialization.
    let mut dedup: BTreeMap<&str, bool> = BTreeMap::new();
    for entry in &policy.apps {
        if !is_valid_app_path(&entry.path) {
            return Err(format!("refusing to save invalid app path: {}", entry.path));
        }
        dedup
            .entry(entry.path.as_str())
            .and_modify(|cur| *cur = *cur && entry.allowed)
            .or_insert(entry.allowed);
    }
    let mut sorted_entries: Vec<(&str, bool)> = dedup.into_iter().collect();
    sorted_entries.sort_by(|(pa, _), (pb, _)| {
        let na = display_name_for_path(pa).to_ascii_lowercase();
        let nb = display_name_for_path(pb).to_ascii_lowercase();
        na.cmp(&nb).then_with(|| pa.cmp(pb))
    });
    let clean: Vec<serde_json::Value> = sorted_entries
        .into_iter()
        .map(|(p, allowed)| {
            serde_json::json!({
                "path": p,
                "allowed": allowed,
            })
        })
        .collect();

    let doc = serde_json::json!({
        "version": POLICY_VERSION,
        "apps": clean,
    });
    let mut serialized = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("cannot serialize policy JSON: {e}"))?;
    serialized.push('\n');
    if serialized.len() > MAX_POLICY_BYTES {
        return Err("serialized policy exceeds size limit".to_string());
    }

    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("screen_capture_policy.json");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    let _ = fs::remove_file(&tmp_path);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp_path)
        .map_err(|e| format!("cannot create temporary policy file: {e}"))?;

    if let Err(err) = file
        .set_permissions(fs::Permissions::from_mode(0o644))
        .and_then(|()| file.write_all(serialized.as_bytes()))
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("cannot write policy file: {err}"));
    }
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("cannot replace policy file atomically: {err}"));
    }
    Ok(())
}

/// Saves the policy atomically and, when editing the live system policy path,
/// triggers live Reverse-Venus policy reload (`SIGHUP` to verified `gpu_microvm`).
/// Returns `Ok(true)` if the live broker was signaled, `Ok(false)` otherwise.
pub fn save_and_notify(path: &Path, policy: &ScreenCapturePolicy) -> Result<bool, String> {
    save_policy(path, policy)?;
    if path == Path::new(DEFAULT_POLICY_PATH) {
        Ok(bridge::signal_venus_policy_reload())
    } else {
        Ok(false)
    }
}

/// Reads live capture runtime state (`/var/run/venus/capture_state.json`).
/// Returns empty state cleanly if Reverse-Venus is not running or state is absent.
pub fn load_capture_state(path: &Path) -> CaptureRuntimeState {
    let Ok(raw) = renku_kit::read_bounded_file_nofollow(path, MAX_STATE_BYTES) else {
        return CaptureRuntimeState::default();
    };
    parse_capture_state_json(&raw)
}

pub fn parse_capture_state_json(raw: &str) -> CaptureRuntimeState {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return CaptureRuntimeState::default();
    };
    let Some(obj) = val.as_object() else {
        return CaptureRuntimeState::default();
    };

    let mut active = Vec::new();
    if let Some(arr) = obj.get("active").and_then(|v| v.as_array()) {
        for item in arr.iter().take(32) {
            let Some(m) = item.as_object() else { continue };
            let Some(path) = m.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_app_path(path) {
                continue;
            }
            let pid = m.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let since_sec = m.get("since").and_then(|v| v.as_u64()).unwrap_or(0);
            active.push(ActiveCaptureSession {
                path: path.to_string(),
                pid,
                since_sec,
            });
        }
    }

    let mut recent_denied = Vec::new();
    let mut seen_denied: HashSet<String> = HashSet::new();
    if let Some(arr) = obj.get("recent_denied").and_then(|v| v.as_array()) {
        for item in arr.iter().take(16) {
            let Some(m) = item.as_object() else { continue };
            let Some(path) = m.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_valid_app_path(path) || !seen_denied.insert(path.to_string()) {
                continue;
            }
            let pid = m.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let at_sec = m.get("at").and_then(|v| v.as_u64()).unwrap_or(0);
            recent_denied.push(DeniedCaptureRequest {
                path: path.to_string(),
                pid,
                at_sec,
            });
        }
    }
    recent_denied.sort_by(|a, b| b.at_sec.cmp(&a.at_sec).then_with(|| a.path.cmp(&b.path)));

    CaptureRuntimeState {
        active,
        recent_denied,
    }
}

impl CaptureRuntimeState {
    pub fn is_actively_capturing(&self, path: &str) -> bool {
        self.active.iter().any(|s| s.path == path)
    }

    /// Returns recently blocked apps that are NOT currently allowed in `policy`.
    pub fn pending_denied<'a>(
        &'a self,
        policy: &ScreenCapturePolicy,
    ) -> Vec<&'a DeniedCaptureRequest> {
        self.recent_denied
            .iter()
            .filter(|req| !policy.is_allowed(&req.path))
            .collect()
    }
}

fn is_skipped_sub_entry(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "lib" | "libs" | "data" | "documentation" | "docs" | "doc" | "locale" | "locales" | "icons"
    ) || lower.ends_with(".so")
        || lower.contains(".so.")
        || lower.ends_with(".a")
        || lower.ends_with(".rdef")
        || lower.ends_with(".rsrc")
        || lower.ends_with(".txt")
        || lower.ends_with(".md")
        || lower.ends_with(".json")
        || lower.ends_with(".catkeys")
}

fn is_executable_regular_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let mode = meta.permissions().mode();
    (mode & 0o111) != 0 && (mode & 0o022) == 0 && meta.size() > 0
}

/// Discovers installed RenkuOS applications across the 4 trusted roots (depth 1
/// direct binaries like `/boot/system/apps/Cast` and depth 2 bundle folders like
/// `/boot/system/apps/HaikuRemoteDesktop/HaikuRemoteDesktop`).
pub fn discover_installed_apps() -> Vec<InstalledApp> {
    let roots: Vec<&Path> = ALLOWED_APP_ROOTS.iter().map(Path::new).collect();
    discover_installed_apps_in_roots(&roots, true)
}

fn try_push_app(
    path: &Path,
    name: &str,
    enforce_trusted_prefix: bool,
    seen: &mut HashSet<String>,
    apps: &mut Vec<InstalledApp>,
) -> bool {
    let Some(p_str) = path.to_str() else {
        return false;
    };
    if (enforce_trusted_prefix && !is_valid_app_path(p_str)) || !seen.insert(p_str.to_string()) {
        return false;
    }
    apps.push(InstalledApp {
        name: name.to_string(),
        path: p_str.to_string(),
        location: location_for_path(p_str),
    });
    true
}

/// Internal discovery helper parameterized over `roots` for deterministic unit tests.
pub fn discover_installed_apps_in_roots(
    roots: &[&Path],
    enforce_trusted_prefix: bool,
) -> Vec<InstalledApp> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps: Vec<InstalledApp> = Vec::new();

    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if apps.len() >= MAX_DISCOVERED_APPS {
                break;
            }
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            if is_skipped_sub_entry(name_str) {
                continue;
            }
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_file() {
                if is_executable_regular_file(&p) {
                    let _ = try_push_app(&p, name_str, enforce_trusted_prefix, &mut seen, &mut apps);
                }
            } else if meta.is_dir() {
                // Depth-2 app bundle directory (e.g., HaikuRemoteDesktop/HaikuRemoteDesktop).
                let preferred = p.join(name_str);
                if is_executable_regular_file(&preferred)
                    && try_push_app(
                        &preferred,
                        name_str,
                        enforce_trusted_prefix,
                        &mut seen,
                        &mut apps,
                    )
                {
                    continue;
                }
                // Fallback: pick direct executable files inside the app directory.
                if let Ok(sub_entries) = fs::read_dir(&p) {
                    for sub in sub_entries.flatten() {
                        if apps.len() >= MAX_DISCOVERED_APPS {
                            break;
                        }
                        let sub_name = sub.file_name();
                        let Some(sub_str) = sub_name.to_str() else {
                            continue;
                        };
                        if is_skipped_sub_entry(sub_str) {
                            continue;
                        }
                        let sp = sub.path();
                        if is_executable_regular_file(&sp) {
                            let _ = try_push_app(
                                &sp,
                                sub_str,
                                enforce_trusted_prefix,
                                &mut seen,
                                &mut apps,
                            );
                        }
                    }
                }
            }
        }
    }

    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    apps
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "renku-privacy-test-{tag}-{}-{}",
            std::process::id(),
            ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[test]
    fn path_validation_matches_venus_broker_invariants() {
        assert!(is_valid_app_path("/boot/system/apps/Cast"));
        assert!(is_valid_app_path(
            "/boot/system/apps/HaikuRemoteDesktop/HaikuRemoteDesktop"
        ));
        assert!(is_valid_app_path("/boot/system/non-packaged/apps/OBS"));
        assert!(is_valid_app_path("/boot/home/config/apps/ScreenRec"));
        assert!(is_valid_app_path(
            "/boot/home/config/non-packaged/apps/CustomTool"
        ));

        assert!(!is_valid_app_path("/tmp/evil"));
        assert!(!is_valid_app_path("/boot/system/apps/../bin/sh"));
        assert!(!is_valid_app_path("/boot/system/apps/"));
        assert!(!is_valid_app_path("/boot/system/apps//Cast"));
        assert!(!is_valid_app_path("/boot/system/apps/bad\napp"));
        assert!(!is_valid_app_path("Cast"));
    }

    #[test]
    fn missing_policy_returns_seeded_defaults_and_persists_cleanly() {
        let dir = temp_test_dir("roundtrip");
        let pol_path = dir.join("screen_capture_policy.json");

        let mut policy = load_policy(&pol_path).unwrap();
        assert_eq!(policy.allowed_count(), 3);
        assert!(policy.is_allowed("/boot/system/apps/Cast"));
        assert!(policy.is_allowed("/boot/system/apps/Capture"));
        assert!(policy.is_allowed(
            "/boot/system/apps/HaikuRemoteDesktop/HaikuRemoteDesktop"
        ));

        // Revoke Cast and add a custom app
        assert!(policy.set_allowed("/boot/system/apps/Cast", false).unwrap());
        assert!(
            policy
                .set_allowed("/boot/system/non-packaged/apps/OBS", true)
                .unwrap()
        );
        save_policy(&pol_path, &policy).unwrap();

        let meta = fs::symlink_metadata(&pol_path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o644);

        let reloaded = load_policy(&pol_path).unwrap();
        assert!(!reloaded.is_allowed("/boot/system/apps/Cast"));
        assert!(reloaded.is_allowed("/boot/system/non-packaged/apps/OBS"));
        assert_eq!(reloaded.allowed_count(), 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_entries_use_deny_wins_semantics() {
        let json = r#"{
            "version": 1,
            "apps": [
                {"path": "/boot/system/apps/Cast", "allowed": true},
                {"path": "/boot/system/apps/Cast", "allowed": false},
                {"path": "/tmp/untrusted", "allowed": true}
            ]
        }"#;
        let policy = parse_policy_json(json).unwrap();
        assert!(!policy.is_allowed("/boot/system/apps/Cast"));
        assert_eq!(policy.apps.len(), 1);
    }

    #[test]
    fn parse_runtime_state_and_filter_pending_denied() {
        let raw = r#"{
            "version": 1,
            "active": [
                {"path": "/boot/system/apps/Cast", "pid": 123, "since": 1000}
            ],
            "recent_denied": [
                {"path": "/boot/system/apps/WebPositive", "pid": 456, "at": 1050},
                {"path": "/boot/system/apps/Cast", "pid": 123, "at": 1010},
                {"path": "/tmp/ignored", "pid": 999, "at": 1090}
            ]
        }"#;
        let state = parse_capture_state_json(raw);
        assert!(state.is_actively_capturing("/boot/system/apps/Cast"));
        assert!(!state.is_actively_capturing("/boot/system/apps/WebPositive"));

        let policy = ScreenCapturePolicy::default_seeded();
        let pending = state.pending_denied(&policy);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].path, "/boot/system/apps/WebPositive");
    }

    #[test]
    fn discover_installed_apps_handles_flat_and_nested_bundles() {
        let dir = temp_test_dir("discover");
        let cast = dir.join("Cast");
        fs::write(&cast, b"\x7fELF").unwrap();
        fs::set_permissions(&cast, fs::Permissions::from_mode(0o755)).unwrap();

        let hrd_dir = dir.join("HaikuRemoteDesktop");
        fs::create_dir_all(&hrd_dir).unwrap();
        let hrd_bin = hrd_dir.join("HaikuRemoteDesktop");
        fs::write(&hrd_bin, b"\x7fELF").unwrap();
        fs::set_permissions(&hrd_bin, fs::Permissions::from_mode(0o755)).unwrap();
        let readme = hrd_dir.join("README.txt");
        fs::write(&readme, b"doc").unwrap();
        fs::set_permissions(&readme, fs::Permissions::from_mode(0o755)).unwrap();

        let lib = dir.join("libfoo.so");
        fs::write(&lib, b"\x7fELF").unwrap();
        fs::set_permissions(&lib, fs::Permissions::from_mode(0o755)).unwrap();

        let found = discover_installed_apps_in_roots(&[dir.as_path()], false);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Cast");
        assert_eq!(found[1].name, "HaikuRemoteDesktop");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlink_policy_file_is_rejected() {
        let dir = temp_test_dir("symlink");
        let real = dir.join("real.json");
        fs::write(&real, r#"{"version":1,"apps":[]}"#).unwrap();
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(load_policy(&link).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_world_writable_dir_fails_closed_without_chmod() {
        let dir = temp_test_dir("unsafe_dir");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let pol = dir.join("screen_capture_policy.json");
        let policy = ScreenCapturePolicy::default_seeded();
        assert!(save_policy(&pol, &policy).is_err());
        // Parent dir permissions must remain untouched (never strip sticky/world bits on /tmp)
        assert_eq!(
            fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o777
        );
        assert!(load_policy(&pol).is_err());
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parser_rejects_malformed_entries_and_bad_version_and_struct_is_deny_wins() {
        assert!(parse_policy_json(r#"{"version":2,"apps":[]}"#).is_err());
        assert!(parse_policy_json(r#"{"apps":[]}"#).is_err());
        assert!(
            parse_policy_json(
                r#"{"version":1,"apps":[{"path":"/boot/system/apps/Cast","allowed":"yes"}]}"#
            )
            .is_err()
        );

        let dir = temp_test_dir("deny_wins_save");
        let pol_path = dir.join("screen_capture_policy.json");
        let pol = ScreenCapturePolicy {
            version: POLICY_VERSION,
            apps: vec![
                CaptureAppEntry {
                    path: "/boot/system/apps/Cast".to_string(),
                    allowed: true,
                },
                CaptureAppEntry {
                    path: "/boot/system/apps/Cast".to_string(),
                    allowed: false,
                },
            ],
        };
        assert!(!pol.is_allowed("/boot/system/apps/Cast"));
        assert_eq!(pol.allowed_count(), 0);
        save_policy(&pol_path, &pol).unwrap();
        let reloaded = load_policy(&pol_path).unwrap();
        assert!(!reloaded.is_allowed("/boot/system/apps/Cast"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_privacy_state_parses_all_four_capabilities_and_hash_changed() {
        assert_eq!(
            PrivacyCapability::from_wire_or_category("screen_recording"),
            Some(PrivacyCapability::ScreenRecording)
        );
        assert_eq!(
            PrivacyCapability::from_wire_or_category("screen-sharing"),
            Some(PrivacyCapability::ScreenRecording)
        );
        assert_eq!(
            PrivacyCapability::from_wire_or_category("microphone"),
            Some(PrivacyCapability::Microphone)
        );
        assert_eq!(
            PrivacyCapability::from_wire_or_category("camera"),
            Some(PrivacyCapability::Camera)
        );
        assert_eq!(
            PrivacyCapability::from_wire_or_category("clipboard_monitor"),
            Some(PrivacyCapability::ClipboardMonitor)
        );
        assert!(is_valid_system_app_path("/boot/system/bin/rsl-gui"));
        assert!(!is_valid_system_app_path("/boot/system/../etc/passwd"));

        let json = r#"{
            "version": 1,
            "entries": [
                {"path":"/boot/system/apps/Capture","sha256":"abc","capability":"screen_recording","allowed":true,"updated_at":100},
                {"path":"/boot/system/apps/SoundRecorder","sha256":"def","capability":"microphone","allowed":true,"updated_at":101},
                {"path":"/boot/system/apps/CodyCam","sha256":"ghi","capability":"camera","allowed":false,"updated_at":102},
                {"path":"/boot/system/apps/Clipboard","sha256":"jkl","capability":"clipboard_monitor","allowed":true,"updated_at":103}
            ],
            "active": [
                {"session_id":7,"team":42,"path":"/boot/system/apps/Capture","capability":"screen_recording","since":105}
            ],
            "recent_denied": [
                {"team":99,"path":"/boot/system/apps/CodyCam","capability":"camera","hash_changed":true,"at":110},
                {"team":42,"path":"/boot/system/apps/Capture","capability":"screen_recording","hash_changed":false,"at":100}
            ]
        }"#;
        let state = parse_system_state_json(json).unwrap();
        assert!(state.supported, "omitted supported flag must default to true");
        assert!(state.enabled, "omitted enabled flag must default to true");
        assert_eq!(state.allowed_count_for(PrivacyCapability::ScreenRecording), 1);

        let paused = parse_system_state_json(r#"{"version":1,"supported":true,"enabled":false,"entries":[],"active":[],"recent_denied":[]}"#).unwrap();
        assert!(paused.supported);
        assert!(!paused.enabled);
        let unsupported = parse_system_state_json(r#"{"version":1,"supported":false,"enabled":false,"entries":[],"active":[],"recent_denied":[]}"#).unwrap();
        assert!(!unsupported.supported);
        assert!(!unsupported.enabled);
        let active = parse_system_state_json(r#"{"version":1,"supported":true,"enabled":true,"entries":[],"active":[],"recent_denied":[]}"#).unwrap();
        assert!(active.supported);
        assert!(active.enabled);
        assert_eq!(state.allowed_count_for(PrivacyCapability::Microphone), 1);
        assert_eq!(state.allowed_count_for(PrivacyCapability::Camera), 0);
        assert_eq!(state.allowed_count_for(PrivacyCapability::ClipboardMonitor), 1);
        assert!(state.is_active(PrivacyCapability::ScreenRecording, "/boot/system/apps/Capture"));
        assert!(!state.is_active(PrivacyCapability::Microphone, "/boot/system/apps/Capture"));

        // Allowed app without hash_changed is filtered from pending_denied;
        // denied/hash_changed app stays visible.
        assert!(state.pending_denied_for(PrivacyCapability::ScreenRecording).is_empty());
        let cam_denied = state.pending_denied_for(PrivacyCapability::Camera);
        assert_eq!(cam_denied.len(), 1);
        assert!(cam_denied[0].hash_changed);
        assert_eq!(cam_denied[0].path, "/boot/system/apps/CodyCam");
    }
}
