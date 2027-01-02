// Copyright 2026-2027, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe dynamic-loading FFI bridge to RenkuOS `libprivacy.so` (`privacy_server`).
//!
//! Uses `dlopen("/boot/system/lib/libprivacy.so", RTLD_LAZY)` so `RenkuShell`
//! builds cleanly against any cross-compile sysroot and falls back gracefully
//! when running on older images or Linux unit-test hosts without `privacy_server`.

use std::ffi::CString;

/// Protected OS privacy capability (ABI matches `privacy_capability_t` in
/// RenkuPrivacy `include/PrivacyProtocol.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum PrivacyCapability {
    ScreenRecording = 0,
    Microphone = 1,
    Camera = 2,
    ClipboardMonitor = 3,
}

impl PrivacyCapability {
    pub const ALL: [PrivacyCapability; 4] = [
        PrivacyCapability::ScreenRecording,
        PrivacyCapability::Microphone,
        PrivacyCapability::Camera,
        PrivacyCapability::ClipboardMonitor,
    ];

    pub fn as_wire_name(self) -> &'static str {
        match self {
            Self::ScreenRecording => "screen_recording",
            Self::Microphone => "microphone",
            Self::Camera => "camera",
            Self::ClipboardMonitor => "clipboard_monitor",
        }
    }

    pub fn from_wire_or_category(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "screen_recording" | "screen-recording" | "screen-sharing" | "screen_sharing" => {
                Some(Self::ScreenRecording)
            }
            "microphone" | "mic" => Some(Self::Microphone),
            "camera" | "cam" | "webcam" => Some(Self::Camera),
            "clipboard_monitor" | "clipboard-monitor" | "clipboard" => {
                Some(Self::ClipboardMonitor)
            }
            _ => None,
        }
    }
}

/// Structured error for interactive prompt resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvePromptError {
    /// Prompt nonce expired (e.g. > 60s TTL) or was already resolved.
    Expired,
    /// Other IPC or permission error (human-readable, no raw errno jargon).
    Other(String),
}

impl std::fmt::Display for ResolvePromptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Expired => write!(
                f,
                "This request expired. Try again in the application."
            ),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// Interactive prompt decision (ABI matches `privacy_decision_t` in
/// RenkuPrivacy `include/PrivacyProtocol.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum PrivacyDecision {
    Deny = 0,
    Allow = 1,
    AllowOnce = 2,
}

#[allow(dead_code)]
pub(crate) const HAIKU_B_PERMISSION_DENIED: i32 = i32::MIN + 2;
#[allow(dead_code)]
pub(crate) const HAIKU_B_TIMED_OUT: i32 = i32::MIN + 9;
#[allow(dead_code)]
pub(crate) const HAIKU_B_BUSY: i32 = i32::MIN + 14;
#[allow(dead_code)]
pub(crate) const HAIKU_B_ENTRY_NOT_FOUND: i32 = i32::MIN + 0x6003;
#[allow(dead_code)]
pub(crate) const HAIKU_B_UNSUPPORTED: i32 = i32::MIN + 0x600E;

/// Translates a `libprivacy.so` Haiku `status_t` into a clean, user-facing
/// message without leaking raw negative errno integers.
#[allow(dead_code)]
pub(crate) fn map_status_error(rc: i32, is_password_auth: bool) -> String {
    if rc == HAIKU_B_UNSUPPORTED {
        "System update required for privacy protection.".to_string()
    } else if rc == HAIKU_B_BUSY {
        "Too many failed attempts. Please wait a moment and try again.".to_string()
    } else if rc == HAIKU_B_PERMISSION_DENIED {
        if is_password_auth {
            "Incorrect password.".to_string()
        } else {
            "Permission denied by the privacy service.".to_string()
        }
    } else if rc == HAIKU_B_TIMED_OUT {
        "The privacy service did not respond in time.".to_string()
    } else {
        "Could not communicate with the privacy service.".to_string()
    }
}

#[cfg(target_os = "haiku")]
mod imp {
    use super::{
        HAIKU_B_ENTRY_NOT_FOUND, HAIKU_B_PERMISSION_DENIED, HAIKU_B_TIMED_OUT, HAIKU_B_UNSUPPORTED,
        PrivacyCapability, PrivacyDecision, ResolvePromptError, map_status_error,
    };
    use std::ffi::{CString, c_char, c_void};
    use std::sync::OnceLock;

    const SYSTEM_LIBPRIVACY_PATH: &[u8] = b"/boot/system/lib/libprivacy.so\0";
    const SYSTEM_ROOT_PATH: &[u8] = b"/boot/system\0";
    // Haiku headers/posix/sys/statvfs.h: #define ST_RDONLY 1
    const HAIKU_ST_RDONLY: libc::c_ulong = 1;

    fn is_trusted_system_package_file(path_nul: &[u8]) -> bool {
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::lstat(path_nul.as_ptr() as *const c_char, &mut st) } != 0 {
            return false;
        }
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return false;
        }
        if st.st_uid != 0 || (st.st_mode & 0o022) != 0 {
            return false;
        }
        let mut sys_st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::stat(SYSTEM_ROOT_PATH.as_ptr() as *const c_char, &mut sys_st) } != 0
            || st.st_dev != sys_st.st_dev
        {
            return false;
        }
        let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path_nul.as_ptr() as *const c_char, &mut sv) } != 0 {
            return false;
        }
        (sv.f_flag & HAIKU_ST_RDONLY) != 0
    }

    type FnPing = unsafe extern "C" fn(i64) -> i32;
    type FnIsInstalled = unsafe extern "C" fn() -> bool;
    type FnListStateJson = unsafe extern "C" fn(*mut c_char, usize, *mut usize) -> i32;
    type FnSetPolicy = unsafe extern "C" fn(*const c_char, i32, bool) -> i32;
    type FnRemovePolicy = unsafe extern "C" fn(*const c_char, i32) -> i32;
    type FnResolvePrompt = unsafe extern "C" fn(*const c_char, i32) -> i32;
    type FnSetEnabled = unsafe extern "C" fn(bool, *const c_char) -> i32;

    struct LibPrivacy {
        ping: FnPing,
        is_installed: Option<FnIsInstalled>,
        list_state_json: FnListStateJson,
        set_policy: FnSetPolicy,
        remove_policy: FnRemovePolicy,
        resolve_prompt: FnResolvePrompt,
        set_enabled: Option<FnSetEnabled>,
    }

    // SAFETY: Function pointers loaded from libprivacy.so are process-global
    // immutable code addresses safe to invoke from any thread.
    unsafe impl Send for LibPrivacy {}
    unsafe impl Sync for LibPrivacy {}

    static LIB: OnceLock<Option<LibPrivacy>> = OnceLock::new();

    fn load_lib() -> Option<&'static LibPrivacy> {
        LIB.get_or_init(|| {
            if !is_trusted_system_package_file(SYSTEM_LIBPRIVACY_PATH) {
                return None;
            }
            // SAFETY: SYSTEM_LIBPRIVACY_PATH is a NUL-terminated static byte
            // string verified to be a regular file on read-only packagefs.
            let handle: *mut c_void = unsafe {
                libc::dlopen(
                    SYSTEM_LIBPRIVACY_PATH.as_ptr() as *const c_char,
                    libc::RTLD_LAZY | libc::RTLD_LOCAL,
                )
            };
            if handle.is_null() {
                return None;
            }
            unsafe fn sym<T>(h: *mut c_void, name: &[u8]) -> Option<T> {
                let p = unsafe { libc::dlsym(h, name.as_ptr() as *const c_char) };
                if p.is_null() {
                    None
                } else {
                    Some(unsafe { std::mem::transmute_copy(&p) })
                }
            }
            // SAFETY: Every symbol signature matches RenkuPrivacy include/PrivacyClient.h.
            let loaded = unsafe {
                let ping = sym::<FnPing>(handle, b"privacy_ping\0");
                let is_installed = sym::<FnIsInstalled>(handle, b"privacy_is_installed\0");
                let list_state_json =
                    sym::<FnListStateJson>(handle, b"privacy_list_state_json\0");
                let set_policy = sym::<FnSetPolicy>(handle, b"privacy_set_policy\0");
                let remove_policy = sym::<FnRemovePolicy>(handle, b"privacy_remove_policy\0");
                let resolve_prompt = sym::<FnResolvePrompt>(handle, b"privacy_resolve_prompt\0");
                let set_enabled = sym::<FnSetEnabled>(handle, b"privacy_set_enabled\0");
                match (ping, list_state_json, set_policy, remove_policy, resolve_prompt) {
                    (Some(ping), Some(list_state_json), Some(set_policy), Some(remove_policy), Some(resolve_prompt)) => {
                        Some(LibPrivacy {
                            ping,
                            is_installed,
                            list_state_json,
                            set_policy,
                            remove_policy,
                            resolve_prompt,
                            set_enabled,
                        })
                    }
                    _ => None,
                }
            };
            if loaded.is_none() {
                unsafe { libc::dlclose(handle) };
            }
            loaded
        })
        .as_ref()
    }

    pub fn is_installed() -> bool {
        let Some(lib) = load_lib() else {
            return false;
        };
        if let Some(f) = lib.is_installed {
            unsafe { f() }
        } else {
            is_available()
        }
    }

    pub fn is_available() -> bool {
        let Some(lib) = load_lib() else {
            return false;
        };
        // 300 ms bounded ping timeout
        unsafe { (lib.ping)(300_000) == 0 }
    }

    pub fn list_state_json() -> Result<String, String> {
        let lib = load_lib().ok_or_else(|| "libprivacy.so unavailable".to_string())?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut out_len: usize = 0;
        let rc = unsafe {
            (lib.list_state_json)(
                buf.as_mut_ptr() as *mut c_char,
                buf.len(),
                &mut out_len,
            )
        };
        if rc != 0 {
            return Err(map_status_error(rc, false));
        }
        let clamped = out_len.min(buf.len());
        let actual_len = buf[..clamped]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(clamped);
        String::from_utf8(buf[..actual_len].to_vec())
            .map_err(|e| format!("invalid UTF-8 from privacy_server: {e}"))
    }

    pub fn set_policy(app_path: &str, cap: PrivacyCapability, allowed: bool) -> Result<(), String> {
        let lib = load_lib().ok_or_else(|| "Privacy service is unavailable.".to_string())?;
        let c_path =
            CString::new(app_path).map_err(|_| "application path contains NUL".to_string())?;
        let rc = unsafe { (lib.set_policy)(c_path.as_ptr(), cap as i32, allowed) };
        if rc == 0 {
            Ok(())
        } else {
            Err(map_status_error(rc, false))
        }
    }

    pub fn remove_policy(app_path: &str, cap: PrivacyCapability) -> Result<(), String> {
        let lib = load_lib().ok_or_else(|| "Privacy service is unavailable.".to_string())?;
        let c_path =
            CString::new(app_path).map_err(|_| "application path contains NUL".to_string())?;
        let rc = unsafe { (lib.remove_policy)(c_path.as_ptr(), cap as i32) };
        if rc == 0 {
            Ok(())
        } else {
            Err(map_status_error(rc, false))
        }
    }

    pub fn resolve_prompt(
        nonce_hex: &str,
        decision: PrivacyDecision,
    ) -> Result<(), ResolvePromptError> {
        let lib = load_lib()
            .ok_or_else(|| ResolvePromptError::Other("Privacy service is unavailable.".to_string()))?;
        let c_nonce = CString::new(nonce_hex)
            .map_err(|_| ResolvePromptError::Other("Invalid prompt token.".to_string()))?;
        let rc = unsafe { (lib.resolve_prompt)(c_nonce.as_ptr(), decision as i32) };
        if rc == 0 {
            Ok(())
        } else if rc == HAIKU_B_ENTRY_NOT_FOUND || rc == HAIKU_B_TIMED_OUT {
            Err(ResolvePromptError::Expired)
        } else if rc == HAIKU_B_UNSUPPORTED || rc == HAIKU_B_PERMISSION_DENIED {
            Err(ResolvePromptError::Other(map_status_error(rc, false)))
        } else {
            Err(ResolvePromptError::Other(
                "Could not reach the privacy service.".to_string(),
            ))
        }
    }

    pub fn set_enabled(enabled: bool, password: &str) -> Result<(), String> {
        let lib = load_lib().ok_or_else(|| "Privacy service is unavailable.".to_string())?;
        let func = lib
            .set_enabled
            .ok_or_else(|| "System update required for privacy protection.".to_string())?;
        let c_pw = CString::new(password).map_err(|_| "password contains NUL".to_string())?;
        let rc = unsafe { func(enabled, c_pw.as_ptr()) };
        let mut raw_pw = c_pw.into_bytes_with_nul();
        for b in &mut raw_pw {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        if rc == 0 {
            Ok(())
        } else {
            Err(map_status_error(rc, !enabled))
        }
    }
}

#[cfg(not(target_os = "haiku"))]
mod imp {
    use super::{PrivacyCapability, PrivacyDecision, ResolvePromptError};

    pub fn is_installed() -> bool {
        false
    }

    pub fn is_available() -> bool {
        false
    }

    pub fn list_state_json() -> Result<String, String> {
        Err("libprivacy.so is only available on RenkuOS/Haiku".to_string())
    }

    pub fn set_policy(_app_path: &str, _cap: PrivacyCapability, _allowed: bool) -> Result<(), String> {
        Err("libprivacy.so is only available on RenkuOS/Haiku".to_string())
    }

    pub fn remove_policy(_app_path: &str, _cap: PrivacyCapability) -> Result<(), String> {
        Err("libprivacy.so is only available on RenkuOS/Haiku".to_string())
    }

    pub fn resolve_prompt(
        _nonce_hex: &str,
        _decision: PrivacyDecision,
    ) -> Result<(), ResolvePromptError> {
        Err(ResolvePromptError::Other(
            "Privacy service is only available on RenkuOS.".to_string(),
        ))
    }

    pub fn set_enabled(_enabled: bool, _password: &str) -> Result<(), String> {
        Err("libprivacy.so is only available on RenkuOS/Haiku".to_string())
    }
}

pub fn is_installed() -> bool {
    imp::is_installed()
}

pub fn is_available() -> bool {
    imp::is_available()
}

pub fn list_state_json() -> Result<String, String> {
    imp::list_state_json()
}

pub fn set_policy(app_path: &str, cap: PrivacyCapability, allowed: bool) -> Result<(), String> {
    let _ = CString::new(app_path).map_err(|_| "invalid path".to_string())?;
    imp::set_policy(app_path, cap, allowed)
}

pub fn remove_policy(app_path: &str, cap: PrivacyCapability) -> Result<(), String> {
    let _ = CString::new(app_path).map_err(|_| "invalid path".to_string())?;
    imp::remove_policy(app_path, cap)
}

pub fn resolve_prompt(
    nonce_hex: &str,
    decision: PrivacyDecision,
) -> Result<(), ResolvePromptError> {
    let _ = CString::new(nonce_hex)
        .map_err(|_| ResolvePromptError::Other("Invalid prompt token.".to_string()))?;
    imp::resolve_prompt(nonce_hex, decision)
}

/// Securely wipes a heap-allocated secret `String` in place before clearing.
pub fn zeroize_string(secret: &mut String) {
    // SAFETY: Overwriting the UTF-8 buffer with zero bytes leaves it valid UTF-8
    // before `clear()` sets length to 0.
    let bytes = unsafe { secret.as_bytes_mut() };
    for b in bytes.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    secret.clear();
}

/// Resolves an interactive prompt nonce. If the prompt's single-use nonce has
/// expired (> 60 s TTL), an explicit Deny safely persists the denial while
/// Allow / AllowOnce fail closed so a delayed click cannot bypass nonce-bound
/// binary hash verification.
pub fn resolve_prompt_or_persist(
    nonce_hex: &str,
    app_path: &str,
    cap: Option<PrivacyCapability>,
    decision: PrivacyDecision,
    resolve_fn: impl FnOnce(&str, PrivacyDecision) -> Result<(), ResolvePromptError>,
    set_policy_fn: impl FnOnce(&str, PrivacyCapability, bool) -> Result<(), String>,
) -> Result<(), String> {
    match resolve_fn(nonce_hex, decision) {
        Ok(()) => Ok(()),
        Err(ResolvePromptError::Expired) => match (decision, cap) {
            (PrivacyDecision::Deny, Some(c)) => set_policy_fn(app_path, c, false),
            _ => Err(ResolvePromptError::Expired.to_string()),
        },
        Err(err) => Err(err.to_string()),
    }
}

pub fn set_enabled(enabled: bool, password: &str) -> Result<(), String> {
    if password.as_bytes().contains(&0) {
        return Err("invalid password".to_string());
    }
    imp::set_enabled(enabled, password)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn expired_prompt_fails_closed_for_allow_and_persists_deny() {
        let calls: RefCell<Vec<(String, PrivacyCapability, bool)>> = RefCell::new(Vec::new());

        // 1. Expired Allow -> fails closed without bypassing nonce hash binding
        let err = resolve_prompt_or_persist(
            "0123456789abcdef0123456789abcdef",
            "/boot/system/apps/Deskbar",
            Some(PrivacyCapability::Microphone),
            PrivacyDecision::Allow,
            |_, _| Err(ResolvePromptError::Expired),
            |p, c, a| {
                calls.borrow_mut().push((p.to_string(), c, a));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("expired"));
        assert!(!err.contains("-2147"));

        // 2. Expired Deny -> safely persists set_policy(..., false)
        let res = resolve_prompt_or_persist(
            "0123456789abcdef0123456789abcdef",
            "/boot/system/apps/Deskbar",
            Some(PrivacyCapability::Microphone),
            PrivacyDecision::Deny,
            |_, _| Err(ResolvePromptError::Expired),
            |p, c, a| {
                calls.borrow_mut().push((p.to_string(), c, a));
                Ok(())
            },
        );
        assert!(res.is_ok());

        // 3. Expired AllowOnce -> returns clean human-readable message (no raw errno)
        let err = resolve_prompt_or_persist(
            "0123456789abcdef0123456789abcdef",
            "/boot/system/apps/Deskbar",
            Some(PrivacyCapability::Microphone),
            PrivacyDecision::AllowOnce,
            |_, _| Err(ResolvePromptError::Expired),
            |p, c, a| {
                calls.borrow_mut().push((p.to_string(), c, a));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("expired"));
        assert!(!err.contains("-2147"));

        // 4. Active nonce -> does NOT call set_policy
        let res = resolve_prompt_or_persist(
            "0123456789abcdef0123456789abcdef",
            "/boot/system/apps/Deskbar",
            Some(PrivacyCapability::Microphone),
            PrivacyDecision::Allow,
            |_, _| Ok(()),
            |p, c, a| {
                calls.borrow_mut().push((p.to_string(), c, a));
                Ok(())
            },
        );
        assert!(res.is_ok());

        let recorded = calls.borrow();
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            recorded[0],
            (
                "/boot/system/apps/Deskbar".to_string(),
                PrivacyCapability::Microphone,
                false
            )
        );
    }

    #[test]
    fn status_error_mapping_handles_unsupported_busy_denied_without_raw_errno() {
        let unsupported = map_status_error(HAIKU_B_UNSUPPORTED, false);
        assert!(unsupported.contains("System update required"));
        assert!(!unsupported.contains("-2147"));

        let busy = map_status_error(HAIKU_B_BUSY, true);
        assert!(busy.contains("Too many failed attempts"));
        assert!(!busy.contains("-2147"));

        assert_eq!(
            map_status_error(HAIKU_B_PERMISSION_DENIED, true),
            "Incorrect password."
        );
        assert!(
            map_status_error(HAIKU_B_PERMISSION_DENIED, false).contains("Permission denied")
        );

        let generic = map_status_error(-1, false);
        assert!(!generic.contains("-1"));
    }
}
