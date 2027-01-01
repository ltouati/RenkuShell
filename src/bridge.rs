// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe Rust facade over `cpp/renku_shell_bridge.cpp`.

use crate::anchor::DesktopLayout;
use crate::devices::{
    AudioOutputDevice, BluetoothDeviceInfo, WifiNetwork, merge_and_sort_wifi_networks,
    sort_audio_outputs, sort_bluetooth_devices,
};
#[cfg(target_os = "haiku")]
use crate::devices::{BtConnState, wifi_auth_mode_label};
#[cfg(target_os = "haiku")]
use crate::notifications::{NotificationItem, NotificationKind};
use crate::notifications::NotificationSnapshot;
#[cfg(target_os = "haiku")]
use crate::status::NetworkKind;
use crate::status::SystemStatus;

const MAX_WIFI_PASSWORD_BYTES: usize = 128;
#[cfg(target_os = "haiku")]
const MAX_PLUGIN_STDIN_BYTES: usize = 256 * 1024;
#[cfg(target_os = "haiku")]
const MAX_NOTIF_CALLBACK_ITEMS: usize = 512;
#[cfg(target_os = "haiku")]
const MAX_MUTED_CALLBACK_ITEMS: usize = 256;
#[cfg(target_os = "haiku")]
const MAX_AUDIO_CALLBACK_ITEMS: usize = 64;
#[cfg(target_os = "haiku")]
const MAX_WIFI_CALLBACK_ITEMS: usize = 128;
#[cfg(target_os = "haiku")]
const MAX_BT_CALLBACK_ITEMS: usize = 128;

#[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
mod abi {
    use std::os::raw::c_char;

    #[repr(C)]
    pub struct RenkuShellStatusRaw {
        pub network_kind: u8,
        pub wifi_connected: u8,
        pub wifi_label: [c_char; 64],
        pub wifi_ssid: [c_char; 64],
        pub wifi_signal: u8,
        pub wifi_signal_valid: u8,
        pub wifi_mac: [c_char; 24],
        pub ipv4: [c_char; 48],
        pub bluetooth_running: u8,
        pub brightness: f32,
        pub brightness_supported: u8,
        pub night_shift_enabled: u8,
        pub night_shift_kelvin: u32,
        pub volume: f32,
        pub muted: u8,
        pub audio_available: u8,
        pub audio_device: [c_char; 64],
        pub battery_present: u8,
        pub battery_percent: u8,
        pub battery_charging: u8,
        pub battery_capacity: u32,
        pub battery_full_charge: u32,
        pub battery_design_capacity: u32,
        pub battery_rate: u32,
        pub battery_voltage_mv: u32,
        pub battery_power_unit: u32,
        pub keep_awake: u8,
        pub appearance_mode: u8,
        pub display_width: u32,
        pub display_height: u32,
        pub display_refresh_hz: u32,
        pub media_player_running: u8,
        pub media_playing: u8,
        pub media_title: [c_char; 96],
        pub media_author: [c_char; 96],
        pub media_album: [c_char; 96],
        pub media_uri: [c_char; 512],
        pub media_position_us: i64,
        pub media_duration_us: i64,
        pub dnd_enabled: u8,
        pub dnd_until: i64,
        pub dark_mode: u8,
    }

    #[cfg(target_arch = "x86_64")]
    const _: () = {
        assert!(std::mem::size_of::<RenkuShellStatusRaw>() == 1184);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, brightness) == 208);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, volume) == 220);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, battery_capacity) == 296);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, media_title) == 338);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, media_position_us) == 1144);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, dnd_until) == 1168);
        assert!(std::mem::offset_of!(RenkuShellStatusRaw, dark_mode) == 1176);
    };

    impl Default for RenkuShellStatusRaw {
        fn default() -> Self {
            Self {
                network_kind: 0,
                wifi_connected: 0,
                wifi_label: [0; 64],
                wifi_ssid: [0; 64],
                wifi_signal: 0,
                wifi_signal_valid: 0,
                wifi_mac: [0; 24],
                ipv4: [0; 48],
                bluetooth_running: 0,
                brightness: 0.75,
                brightness_supported: 0,
                night_shift_enabled: 0,
                night_shift_kelvin: 3800,
                volume: 0.65,
                muted: 0,
                audio_available: 0,
                audio_device: [0; 64],
                battery_present: 0,
                battery_percent: 0,
                battery_charging: 0,
                battery_capacity: 0,
                battery_full_charge: 0,
                battery_design_capacity: 0,
                battery_rate: 0,
                battery_voltage_mv: 0,
                battery_power_unit: 0,
                keep_awake: 0,
                appearance_mode: 0,
                display_width: 0,
                display_height: 0,
                display_refresh_hz: 0,
                media_player_running: 0,
                media_playing: 0,
                media_title: [0; 96],
                media_author: [0; 96],
                media_album: [0; 96],
                media_uri: [0; 512],
                media_position_us: 0,
                media_duration_us: 0,
                dnd_enabled: 0,
                dnd_until: 0,
                dark_mode: 0,
            }
        }
    }
}

#[cfg(target_os = "haiku")]
mod sys {
    pub use super::abi::RenkuShellStatusRaw;
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_void};

    pub type RenkuNotifEntryCallback = unsafe extern "C" fn(
        id: i64,
        timestamp: i64,
        kind: i32,
        group: *const c_char,
        title: *const c_char,
        content: *const c_char,
        source_sig: *const c_char,
        source_name: *const c_char,
        on_click_app: *const c_char,
        read_flag: u8,
        user_data: *mut c_void,
    );

    pub type RenkuWifiCallback = unsafe extern "C" fn(
        ssid: *const c_char,
        bssid: *const c_char,
        signal: u8,
        encrypted: u8,
        connected: u8,
        auth_mode: u32,
        user_data: *mut c_void,
    );

    pub type RenkuAudioOutputCallback = unsafe extern "C" fn(
        addon: i32,
        flavor_id: i32,
        name: *const c_char,
        active: u8,
        user_data: *mut c_void,
    );

    pub type RenkuBtCallback = unsafe extern "C" fn(
        name: *const c_char,
        address: *const c_char,
        major_class: u8,
        conn_state: u8,
        user_data: *mut c_void,
    );

    pub type RenkuMutedAppCallback =
        unsafe extern "C" fn(app_key: *const c_char, user_data: *mut c_void);

    unsafe extern "C" {
        pub fn renku_shell_query_notifications(
            out_dnd: *mut u8,
            out_dnd_until: *mut i64,
            out_unread: *mut i32,
            cb: Option<RenkuNotifEntryCallback>,
            muted_cb: Option<RenkuMutedAppCallback>,
            user_data: *mut c_void,
        ) -> i32;
        pub fn renku_shell_set_dnd(enabled: u8, dnd_until: i64) -> i32;
        pub fn renku_shell_set_app_muted(
            app_key: *const c_char,
            muted: u8,
            dismiss_existing: u8,
        ) -> i32;
        pub fn renku_shell_local_hm(out_hour: *mut u8, out_min: *mut u8) -> i32;
        pub fn renku_shell_local_datetime(
            out_year: *mut i32,
            out_month: *mut u8,
            out_day: *mut u8,
            out_wday: *mut u8,
            out_hour: *mut u8,
            out_min: *mut u8,
        ) -> i32;
        pub fn renku_shell_launch_app_sig(sig: *const c_char) -> i32;
        pub fn renku_shell_load_app_icon_bgra(
            sig: *const c_char,
            dim: u32,
            out_bgra: *mut u8,
        ) -> i32;
        pub fn renku_shell_load_path_icon_bgra(
            path: *const c_char,
            dim: u32,
            out_bgra: *mut u8,
        ) -> i32;
        pub fn renku_shell_signal_venus_reload() -> i32;
        pub fn renku_shell_watcher_start() -> i32;
        pub fn renku_shell_watcher_take_events() -> u32;
        pub fn renku_shell_watcher_stop() -> i32;
        pub fn renku_shell_notif_observer_start() -> i32;
        pub fn renku_shell_notif_observer_generation() -> u64;
        pub fn renku_shell_notif_observer_stop() -> i32;
        pub fn renku_shell_install_shortcut(
            settings_path: *const c_char,
            command: *const c_char,
            match_substr: *const c_char,
            key_code: u32,
            required_mods: u32,
            forbidden_mods: u32,
        ) -> i32;
        pub fn renku_shell_launch_path(path: *const c_char) -> i32;
        pub fn renku_shell_copy_text(text: *const c_char) -> i32;
        pub fn renku_shell_run_plugin_nofork(
            argv: *const *const c_char,
            argc: i32,
            stdin_data: *const u8,
            stdin_len: u32,
            timeout_ms: u32,
            out_buf: *mut u8,
            out_cap: u32,
            out_len: *mut u32,
        ) -> i32;
        pub fn renku_shell_dismiss_notification(id: i64) -> i32;
        pub fn renku_shell_dismiss_group(group: *const c_char) -> i32;
        pub fn renku_shell_clear_notifications() -> i32;
        pub fn renku_shell_mark_notifications_read() -> i32;
        pub fn renku_shell_send_test_notification(
            group: *const c_char,
            title: *const c_char,
            content: *const c_char,
        ) -> i32;
        pub fn renku_shell_set_brightness(value: f32) -> i32;
        pub fn renku_shell_set_night_shift(enabled: u8, kelvin: u32) -> i32;
        pub fn renku_shell_set_appearance_mode(mode: u8) -> i32;
        pub fn renku_shell_set_accent_color(rgb: u32) -> i32;
        pub fn renku_shell_set_keep_awake(enabled: u8) -> i32;
        pub fn renku_shell_set_volume(normalized: f32, muted: u8) -> i32;
        pub fn renku_shell_query_status(out: *mut RenkuShellStatusRaw) -> i32;
        pub fn renku_shell_media_control(action: i32) -> i32;
        pub fn renku_shell_media_seek(position_us: i64) -> i32;
        pub fn renku_shell_activate_media_player() -> i32;
        pub fn renku_shell_list_audio_outputs(
            cb: Option<RenkuAudioOutputCallback>,
            user_data: *mut c_void,
        ) -> i32;
        pub fn renku_shell_set_audio_output(addon: i32, flavor_id: i32) -> i32;
        pub fn renku_shell_decode_media_thumbnail(
            path: *const c_char,
            position_us: i64,
            out_bgra: *mut u8,
            target_dim: u32,
        ) -> i32;
        pub fn renku_shell_install_tray(addon_path: *const c_char) -> i32;
        pub fn renku_shell_remove_tray() -> i32;
        pub fn renku_shell_list_wifi_networks(
            do_scan: u8,
            cb: Option<RenkuWifiCallback>,
            user_data: *mut c_void,
        ) -> i32;
        pub fn renku_shell_join_wifi_network(
            ssid: *const c_char,
            password: *const c_char,
        ) -> i32;
        pub fn renku_shell_leave_wifi_network(ssid: *const c_char) -> i32;
        pub fn renku_shell_set_bluetooth_enabled(enabled: u8) -> i32;
        pub fn renku_shell_list_bluetooth_devices(
            do_scan: u8,
            cb: Option<RenkuBtCallback>,
            user_data: *mut c_void,
        ) -> i32;
        pub fn renku_shell_bluetooth_connect(address: *const c_char, connect: u8) -> i32;
        pub fn renku_shell_is_team_shell(pid: i32) -> i32;
        pub fn renku_shell_dismiss_team(pid: i32) -> i32;
        pub fn renku_shell_get_user_display_name(out_buf: *mut c_char, out_cap: usize);
        pub fn renku_shell_get_keyboard_layout(out_buf: *mut c_char, out_cap: usize);
        pub fn renku_shell_get_local_time(
            out_wday: *mut i32,
            out_mon: *mut i32,
            out_mday: *mut i32,
            out_hour: *mut i32,
            out_min: *mut i32,
        ) -> i32;
        pub fn renku_shell_verify_user_password(password: *const c_char) -> i32;
        pub fn renku_shell_lock_session() -> i32;
        pub fn renku_shell_unlock_session() -> i32;
        pub fn renku_shell_power_action(action: i32) -> i32;
    }

    /// Converts a fixed-size C char buffer up to the first NUL byte without `unsafe`.
    pub fn c_buf_to_string(buf: &[c_char]) -> String {
        let bytes: Vec<u8> = buf
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// # Safety
    /// If `ptr` is non-null, it must point to a valid NUL-terminated C string
    /// for the duration of this call.
    pub unsafe fn c_ptr_to_string(ptr: *const c_char) -> String {
        if ptr.is_null() {
            String::new()
        } else {
            // SAFETY: Caller guarantees `ptr` is a valid NUL-terminated C string.
            unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
        }
    }

    pub fn to_cstring(s: &str) -> Option<CString> {
        CString::new(s).ok()
    }

    pub fn path_to_cstring(path: &std::path::Path) -> Option<CString> {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes()).ok()
    }
}

pub fn query_desktop_layout(scale_factor: f32) -> DesktopLayout {
    renku_window::query_desktop_layout()
        .map(|raw| DesktopLayout::from_raw(raw, scale_factor))
        .unwrap_or_default()
}

pub fn query_notifications() -> NotificationSnapshot {
    #[cfg(target_os = "haiku")]
    {
        use std::os::raw::{c_char, c_void};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        struct CollectCtx {
            entries: Vec<NotificationItem>,
            muted: Vec<String>,
        }

        unsafe extern "C" fn collect_entry(
            id: i64,
            timestamp: i64,
            kind: i32,
            group: *const c_char,
            title: *const c_char,
            content: *const c_char,
            source_sig: *const c_char,
            source_name: *const c_char,
            on_click_app: *const c_char,
            read_flag: u8,
            user_data: *mut c_void,
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if user_data.is_null() {
                    return;
                }
                // SAFETY: `user_data` is `&mut ctx` passed synchronously to `renku_shell_query_notifications`.
                let ctx = unsafe { &mut *user_data.cast::<CollectCtx>() };
                if ctx.entries.len() >= MAX_NOTIF_CALLBACK_ITEMS {
                    return;
                }
                ctx.entries.push(NotificationItem {
                    id,
                    timestamp,
                    kind: NotificationKind::from_raw(kind),
                    // SAFETY: Bridge passes valid NUL-terminated C strings or NULL for each field.
                    group: unsafe { sys::c_ptr_to_string(group) },
                    title: unsafe { sys::c_ptr_to_string(title) },
                    content: unsafe { sys::c_ptr_to_string(content) },
                    source_sig: unsafe { sys::c_ptr_to_string(source_sig) },
                    source_name: unsafe { sys::c_ptr_to_string(source_name) },
                    on_click_app: unsafe { sys::c_ptr_to_string(on_click_app) },
                    read: read_flag != 0,
                });
            }));
        }

        unsafe extern "C" fn collect_muted(app_key: *const c_char, user_data: *mut c_void) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if user_data.is_null() {
                    return;
                }
                // SAFETY: `user_data` is `&mut ctx` passed synchronously to `renku_shell_query_notifications`.
                let ctx = unsafe { &mut *user_data.cast::<CollectCtx>() };
                if ctx.muted.len() >= MAX_MUTED_CALLBACK_ITEMS {
                    return;
                }
                // SAFETY: Bridge passes a valid NUL-terminated C string or NULL.
                let key = unsafe { sys::c_ptr_to_string(app_key) };
                if !key.is_empty() {
                    ctx.muted.push(key);
                }
            }));
        }

        let mut dnd = 0u8;
        let mut dnd_until = 0i64;
        let mut unread = 0i32;
        let mut ctx = CollectCtx {
            entries: Vec::new(),
            muted: Vec::new(),
        };
        // SAFETY: Output pointers and `ctx` outlive the synchronous C++ call; callbacks never unwind across FFI.
        let rc = unsafe {
            sys::renku_shell_query_notifications(
                &mut dnd,
                &mut dnd_until,
                &mut unread,
                Some(collect_entry),
                Some(collect_muted),
                (&mut ctx as *mut CollectCtx).cast::<c_void>(),
            )
        };
        if rc == 0 {
            return NotificationSnapshot {
                dnd: dnd != 0,
                dnd_until,
                unread_count: unread.max(0) as usize,
                entries: ctx.entries,
                muted_apps: ctx.muted,
                server_available: true,
            };
        }
    }
    NotificationSnapshot::default()
}

pub fn set_dnd(enabled: bool) -> bool {
    set_dnd_until(enabled, 0)
}

pub fn set_dnd_until(enabled: bool, dnd_until: i64) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameters passed to C++ IPC helper.
        unsafe { sys::renku_shell_set_dnd(u8::from(enabled), dnd_until) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (enabled, dnd_until);
        false
    }
}

pub fn set_app_muted(app_key: &str, muted: bool, dismiss_existing: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(c) = sys::to_cstring(app_key) else {
            return false;
        };
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        unsafe {
            sys::renku_shell_set_app_muted(
                c.as_ptr(),
                u8::from(muted),
                u8::from(dismiss_existing),
            ) == 0
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (app_key, muted, dismiss_existing);
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub wday: usize,
    pub hour: u32,
    pub minute: u32,
}

pub fn current_local_datetime() -> LocalDateTime {
    #[cfg(target_os = "haiku")]
    {
        let mut year = 2026i32;
        let mut month = 1u8;
        let mut day = 1u8;
        let mut wday = 0u8;
        let mut hour = 12u8;
        let mut minute = 0u8;
        // SAFETY: All out-pointers refer to initialized stack locals.
        let ok = unsafe {
            sys::renku_shell_local_datetime(
                &mut year,
                &mut month,
                &mut day,
                &mut wday,
                &mut hour,
                &mut minute,
            ) == 0
        };
        if ok {
            return LocalDateTime {
                year,
                month: u32::from(month),
                day: u32::from(day),
                wday: usize::from(wday),
                hour: u32::from(hour),
                minute: u32::from(minute),
            };
        }
    }
    let secs = crate::status::current_unix_secs();
    let days = secs.div_euclid(86_400);
    let (year, month, day) = crate::today::civil_from_days(days);
    let wday = (days + 4).rem_euclid(7) as usize;
    let rem = secs.rem_euclid(86_400);
    LocalDateTime {
        year,
        month,
        day,
        wday,
        hour: (rem / 3600) as u32,
        minute: ((rem % 3600) / 60) as u32,
    }
}

pub fn current_local_hm() -> (u8, u8) {
    #[cfg(target_os = "haiku")]
    {
        let mut h = 12u8;
        let mut m = 0u8;
        // SAFETY: `h` and `m` are valid writable stack pointers.
        if unsafe { sys::renku_shell_local_hm(&mut h, &mut m) == 0 } {
            return (h, m);
        }
    }
    let secs = crate::status::current_unix_secs().rem_euclid(86_400);
    ((secs / 3600) as u8, ((secs % 3600) / 60) as u8)
}

pub fn launch_app_by_signature(sig: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(c) = sys::to_cstring(sig) else {
            return false;
        };
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_launch_app_sig(c.as_ptr()) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = sig;
        false
    }
}

pub fn load_app_icon_bgra(sig: &str, dim: u32) -> Option<Vec<u8>> {
    #[cfg(target_os = "haiku")]
    {
        let d = dim.clamp(16, 128);
        let c = sys::to_cstring(sig)?;
        let len = (d as usize).checked_mul(d as usize)?.checked_mul(4)?;
        let mut buf = vec![0u8; len];
        // SAFETY: `buf` has exact capacity `d * d * 4` bytes and `c` is NUL-terminated.
        if unsafe { sys::renku_shell_load_app_icon_bgra(c.as_ptr(), d, buf.as_mut_ptr()) == 0 } {
            return Some(buf);
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (sig, dim);
    }
    None
}

pub fn load_path_icon_bgra(path: &str, dim: u32) -> Option<Vec<u8>> {
    #[cfg(target_os = "haiku")]
    {
        let d = dim.clamp(16, 128);
        let c = sys::to_cstring(path)?;
        let len = (d as usize).checked_mul(d as usize)?.checked_mul(4)?;
        let mut buf = vec![0u8; len];
        // SAFETY: `buf` has exact capacity `d * d * 4` bytes and `c` is NUL-terminated.
        if unsafe { sys::renku_shell_load_path_icon_bgra(c.as_ptr(), d, buf.as_mut_ptr()) == 0 } {
            return Some(buf);
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (path, dim);
    }
    None
}

pub fn signal_venus_policy_reload() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Native bridge verifies PID file ownership, non-symlink, and target image before SIGHUP.
        unsafe { sys::renku_shell_signal_venus_reload() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn system_watcher_start() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Bridge synchronizes watcher startup internally with a mutex.
        unsafe { sys::renku_shell_watcher_start() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn system_watcher_take_events() -> crate::live_sync::SystemEvents {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Atomic exchange of watcher bitmask inside bridge.
        crate::live_sync::SystemEvents(unsafe { sys::renku_shell_watcher_take_events() })
    }
    #[cfg(not(target_os = "haiku"))]
    {
        crate::live_sync::SystemEvents::NONE
    }
}

pub fn system_watcher_stop() {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Bridge safely handles idempotent watcher teardown.
        unsafe {
            let _ = sys::renku_shell_watcher_stop();
        }
    }
}

pub fn notif_observer_start() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Bridge synchronizes notification observer startup internally.
        unsafe { sys::renku_shell_notif_observer_start() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn notif_observer_generation() -> u64 {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Lock-free atomic read inside bridge.
        unsafe { sys::renku_shell_notif_observer_generation() }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        0
    }
}

pub fn notif_observer_stop() {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Bridge safely handles idempotent observer teardown.
        unsafe {
            let _ = sys::renku_shell_notif_observer_stop();
        }
    }
}

pub fn install_global_shortcut(
    settings_path: &str,
    command: &str,
    match_substr: &str,
    key_code: u32,
    required_mods: u32,
    forbidden_mods: u32,
) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let (Some(c_path), Some(c_cmd), Some(c_match)) = (
            sys::to_cstring(settings_path),
            sys::to_cstring(command),
            sys::to_cstring(match_substr),
        ) else {
            return false;
        };
        // SAFETY: All three CStrings remain alive for the duration of the synchronous FFI call.
        unsafe {
            sys::renku_shell_install_shortcut(
                c_path.as_ptr(),
                c_cmd.as_ptr(),
                c_match.as_ptr(),
                key_code,
                required_mods,
                forbidden_mods,
            ) == 0
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (
            settings_path,
            command,
            match_substr,
            key_code,
            required_mods,
            forbidden_mods,
        );
        false
    }
}

/// Launches an application or file path natively via `BRoster::Launch`
/// without `fork()` (safe alongside active Reverse Venus Vulkan contexts).
pub fn launch_path(path: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(c) = sys::to_cstring(path) else {
            return false;
        };
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_launch_path(c.as_ptr()) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = path;
        false
    }
}

/// Copies UTF-8 text natively via `be_clipboard` without `fork()`.
pub fn copy_text_to_clipboard(text: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(c) = sys::to_cstring(text) else {
            return false;
        };
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_copy_text(c.as_ptr()) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = text;
        false
    }
}

/// Fork-free bounded subprocess execution using Haiku's native `load_image()`.
pub fn run_plugin_bounded_nofork(
    path: &std::path::Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    timeout_ms: u32,
    max_stdout_bytes: usize,
) -> Option<String> {
    #[cfg(target_os = "haiku")]
    {
        let mut c_args = Vec::with_capacity(args.len().checked_add(1)?);
        c_args.push(sys::path_to_cstring(path)?);
        for a in args {
            c_args.push(sys::to_cstring(a)?);
        }
        let mut ptrs: Vec<*const std::os::raw::c_char> =
            c_args.iter().map(|c| c.as_ptr()).collect();
        let argc = i32::try_from(ptrs.len()).ok()?;
        ptrs.push(std::ptr::null());

        let (stdin_ptr, stdin_len) = match stdin_bytes {
            Some(b) if b.len() > MAX_PLUGIN_STDIN_BYTES => return None,
            Some(b) if !b.is_empty() => (b.as_ptr(), u32::try_from(b.len()).ok()?),
            _ => (std::ptr::null(), 0),
        };
        let cap = max_stdout_bytes.clamp(1, MAX_PLUGIN_STDIN_BYTES);
        let cap_u32 = u32::try_from(cap).ok()?;
        let mut out_buf = vec![0u8; cap];
        let mut out_len: u32 = 0;

        // SAFETY: `ptrs` (and backed `c_args`), `stdin_ptr` (for `stdin_len`),
        // `out_buf` (for `cap_u32`), and `out_len` are valid for the synchronous call.
        let rc = unsafe {
            sys::renku_shell_run_plugin_nofork(
                ptrs.as_ptr(),
                argc,
                stdin_ptr,
                stdin_len,
                timeout_ms,
                out_buf.as_mut_ptr(),
                cap_u32,
                &mut out_len,
            )
        };
        if rc != 0 {
            return None;
        }
        out_buf.truncate((out_len as usize).min(cap));
        String::from_utf8(out_buf).ok()
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (path, args, stdin_bytes, timeout_ms, max_stdout_bytes);
        None
    }
}

/// Non-blocking, deadline-bounded POSIX pipe reader used by non-Haiku plugin
/// execution so detached `setsid()` grandchildren holding stdout open cannot
/// deadlock the host past `deadline`.
///
/// Returns `(bytes, timed_out)`. Reads at most `max_bytes + 1` bytes so the
/// caller can detect truncation/overflow.
#[cfg(all(unix, not(target_os = "haiku")))]
pub(crate) fn read_pipe_bounded_nonblocking(
    fd: libc::c_int,
    max_bytes: usize,
    deadline: std::time::Instant,
) -> (Vec<u8>, bool) {
    let limit = max_bytes.saturating_add(1);
    // SAFETY: `fd` is a live pipe descriptor owned by caller's `ChildStdout`.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return (Vec::new(), false);
    }
    // SAFETY: Setting `O_NONBLOCK` on the caller-owned pipe descriptor is sound.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return (Vec::new(), false);
    }

    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut timed_out = false;

    while out.len() < limit {
        let now = std::time::Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, i32::MAX as u128) as libc::c_int;

        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` is a valid stack `pollfd` array of length 1.
        let prc = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
        if prc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if prc == 0 {
            if std::time::Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            continue;
        }

        let to_read = chunk.len().min(limit - out.len());
        // SAFETY: `chunk` is a valid writable buffer of at least `to_read` bytes.
        let n = unsafe { libc::read(fd, chunk.as_mut_ptr().cast(), to_read) };
        if n > 0 {
            out.extend_from_slice(&chunk[..n as usize]);
        } else if n == 0 {
            break;
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::Interrupted
            {
                if (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                    break;
                }
                continue;
            }
            break;
        }
    }

    (out, timed_out)
}

/// Non-blocking, deadline-bounded POSIX pipe writer used by non-Haiku plugin
/// execution so detached `setsid()` grandchildren holding stdin open without
/// reading cannot deadlock the host past `deadline` on >64 KiB payloads.
///
/// Returns `true` iff the entire `payload` was written before `deadline`.
#[cfg(all(unix, not(target_os = "haiku")))]
pub(crate) fn write_pipe_bounded_nonblocking(
    fd: libc::c_int,
    payload: &[u8],
    deadline: std::time::Instant,
) -> bool {
    if payload.is_empty() {
        return true;
    }
    // SAFETY: `fd` is a live pipe descriptor owned by caller's `ChildStdin`.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return false;
    }
    // SAFETY: Setting `O_NONBLOCK` on the caller-owned pipe descriptor is sound.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return false;
    }

    let mut written = 0usize;
    while written < payload.len() {
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, i32::MAX as u128) as libc::c_int;

        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `pfd` is a valid stack `pollfd` array of length 1.
        let prc = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
        if prc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        if prc == 0 {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            continue;
        }
        if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            return false;
        }

        let slice = &payload[written..];
        // SAFETY: `slice` is a valid readable buffer of `slice.len()` bytes.
        let n = unsafe { libc::write(fd, slice.as_ptr().cast(), slice.len()) };
        if n > 0 {
            written += n as usize;
        } else if n == 0 {
            return false;
        } else {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            return false;
        }
    }
    true
}

pub fn dismiss_notification(id: i64) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameter passed to C++ IPC helper.
        unsafe { sys::renku_shell_dismiss_notification(id) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = id;
        false
    }
}

pub fn dismiss_group(group: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(c) = sys::to_cstring(group) else {
            return false;
        };
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_dismiss_group(c.as_ptr()) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = group;
        false
    }
}

pub fn clear_notifications() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument IPC helper.
        unsafe { sys::renku_shell_clear_notifications() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn mark_notifications_read() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument IPC helper.
        unsafe { sys::renku_shell_mark_notifications_read() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn send_test_notification(group: &str, title: &str, content: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let (Some(cg), Some(ct), Some(cc)) = (
            sys::to_cstring(group),
            sys::to_cstring(title),
            sys::to_cstring(content),
        ) else {
            return false;
        };
        // SAFETY: All three CStrings remain alive for the synchronous FFI call.
        unsafe {
            sys::renku_shell_send_test_notification(cg.as_ptr(), ct.as_ptr(), cc.as_ptr()) == 0
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (group, title, content);
        false
    }
}

pub fn set_brightness(value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    let clamped = value.clamp(0.0, 1.0);
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Finite normalized scalar passed to C++ helper.
        unsafe { sys::renku_shell_set_brightness(clamped) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = clamped;
        false
    }
}

pub fn set_night_shift(enabled: bool, kelvin: u32) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameters passed to C++ helper.
        unsafe { sys::renku_shell_set_night_shift(u8::from(enabled), kelvin) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (enabled, kelvin);
        false
    }
}

pub(crate) fn is_valid_appearance_mode(mode: u8) -> bool {
    mode <= 2
}

pub fn set_appearance_mode(mode: u8) -> bool {
    if !is_valid_appearance_mode(mode) {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Validated appearance mode (0 = Light, 1 = Dark, 2 = Auto).
        unsafe { sys::renku_shell_set_appearance_mode(mode) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = mode;
        false
    }
}

pub fn set_accent_color(rgb: u32) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameter passed to C++ helper.
        unsafe { sys::renku_shell_set_accent_color(rgb) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = rgb;
        false
    }
}

pub fn set_keep_awake(enabled: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameter passed to C++ helper.
        unsafe { sys::renku_shell_set_keep_awake(u8::from(enabled)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = enabled;
        false
    }
}

pub fn set_volume(normalized: f32, muted: bool) -> bool {
    if !normalized.is_finite() {
        return false;
    }
    let clamped = normalized.clamp(0.0, 1.0);
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Finite normalized scalar passed to C++ helper.
        unsafe { sys::renku_shell_set_volume(clamped, u8::from(muted)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (clamped, muted);
        false
    }
}

pub fn query_status() -> SystemStatus {
    #[cfg(target_os = "haiku")]
    {
        let mut raw = sys::RenkuShellStatusRaw::default();
        // SAFETY: `raw` is an initialized `#[repr(C)]` struct matching C++ `RenkuShellStatusRaw`.
        if unsafe { sys::renku_shell_query_status(&mut raw) == 0 } {
            let network_kind = match raw.network_kind {
                1 => NetworkKind::Ethernet,
                2 => NetworkKind::Wifi,
                _ => NetworkKind::Unknown,
            };
            let brightness = if raw.brightness.is_finite() {
                raw.brightness.clamp(0.0, 1.0)
            } else {
                0.75
            };
            let volume = if raw.volume.is_finite() {
                raw.volume.clamp(0.0, 1.0)
            } else {
                0.65
            };
            return SystemStatus {
                network_kind,
                wifi_connected: raw.wifi_connected != 0,
                wifi_label: sys::c_buf_to_string(&raw.wifi_label),
                wifi_ssid: sys::c_buf_to_string(&raw.wifi_ssid),
                wifi_signal: (raw.wifi_signal_valid != 0).then_some(raw.wifi_signal.min(100)),
                wifi_mac: sys::c_buf_to_string(&raw.wifi_mac),
                ipv4: sys::c_buf_to_string(&raw.ipv4),
                bluetooth_running: raw.bluetooth_running != 0,
                brightness,
                brightness_supported: raw.brightness_supported != 0,
                night_shift_enabled: raw.night_shift_enabled != 0,
                night_shift_kelvin: raw.night_shift_kelvin,
                volume,
                muted: raw.muted != 0,
                audio_available: raw.audio_available != 0,
                audio_device: sys::c_buf_to_string(&raw.audio_device),
                battery_present: raw.battery_present != 0,
                battery_percent: raw.battery_percent.min(100),
                battery_charging: raw.battery_charging != 0,
                battery_capacity: raw.battery_capacity,
                battery_full_charge: raw.battery_full_charge,
                battery_design_capacity: raw.battery_design_capacity,
                battery_rate: raw.battery_rate,
                battery_voltage_mv: raw.battery_voltage_mv,
                battery_power_unit: raw.battery_power_unit,
                keep_awake: raw.keep_awake != 0,
                appearance_mode: raw.appearance_mode,
                display_width: raw.display_width,
                display_height: raw.display_height,
                display_refresh_hz: raw.display_refresh_hz,
                media_player_running: raw.media_player_running != 0,
                media_playing: raw.media_playing != 0,
                media_title: sys::c_buf_to_string(&raw.media_title),
                media_author: sys::c_buf_to_string(&raw.media_author),
                media_album: sys::c_buf_to_string(&raw.media_album),
                media_uri: sys::c_buf_to_string(&raw.media_uri),
                media_position_us: raw.media_position_us,
                media_duration_us: raw.media_duration_us,
                dnd_enabled: raw.dnd_enabled != 0,
                dnd_until: raw.dnd_until,
                dark_mode: raw.dark_mode != 0,
            };
        }
    }
    SystemStatus::default()
}

/// Decodes a `target_dim × target_dim` BGRA snapshot of a video frame or
/// embedded audio cover art via Haiku's native `BMediaFile`.
pub fn decode_media_thumbnail(path: &str, position_us: i64, target_dim: u32) -> Option<Vec<u8>> {
    #[cfg(target_os = "haiku")]
    {
        let dim = target_dim.clamp(16, 256);
        let cpath = sys::to_cstring(path)?;
        let len = (dim as usize).checked_mul(dim as usize)?.checked_mul(4)?;
        let mut buf = vec![0u8; len];
        // SAFETY: `buf` has exact length `dim * dim * 4` bytes and `cpath` is NUL-terminated.
        let rc = unsafe {
            sys::renku_shell_decode_media_thumbnail(
                cpath.as_ptr(),
                position_us,
                buf.as_mut_ptr(),
                dim,
            )
        };
        if rc == 0 {
            return Some(buf);
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (path, position_us, target_dim);
    }
    None
}

/// Action sent to Haiku's `MediaPlayer` via its official `MainWin` scripting API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    TogglePlayPause = 0,
    NextTrack = 1,
    PrevTrack = 2,
}

pub fn media_control(action: MediaAction) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer discriminant passed to C++ IPC helper.
        unsafe { sys::renku_shell_media_control(action as i32) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = action;
        false
    }
}

pub fn media_seek(position_us: i64) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure non-negative integer passed to C++ IPC helper.
        unsafe { sys::renku_shell_media_seek(position_us.max(0)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = position_us;
        false
    }
}

pub fn activate_media_player() -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument IPC helper.
        unsafe { sys::renku_shell_activate_media_player() == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        false
    }
}

pub fn list_audio_outputs() -> Vec<AudioOutputDevice> {
    #[cfg(target_os = "haiku")]
    {
        use std::os::raw::{c_char, c_void};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut raw = Vec::new();
        unsafe extern "C" fn collect_audio(
            addon: i32,
            flavor_id: i32,
            name: *const c_char,
            active: u8,
            user_data: *mut c_void,
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if user_data.is_null() {
                    return;
                }
                // SAFETY: `user_data` is `&mut raw` passed synchronously to `renku_shell_list_audio_outputs`.
                let out = unsafe { &mut *(user_data as *mut Vec<AudioOutputDevice>) };
                if out.len() >= MAX_AUDIO_CALLBACK_ITEMS {
                    return;
                }
                out.push(AudioOutputDevice {
                    addon,
                    flavor_id,
                    // SAFETY: Bridge passes a valid NUL-terminated C string or NULL.
                    name: unsafe { sys::c_ptr_to_string(name) },
                    active: active != 0,
                });
            }));
        }
        // SAFETY: `raw` outlives the synchronous C++ callback invocation; callback catches panics.
        unsafe {
            sys::renku_shell_list_audio_outputs(
                Some(collect_audio),
                (&mut raw as *mut Vec<AudioOutputDevice>).cast::<c_void>(),
            );
        }
        sort_audio_outputs(raw)
    }
    #[cfg(not(target_os = "haiku"))]
    {
        sort_audio_outputs(Vec::new())
    }
}

pub fn set_audio_output(addon: i32, flavor_id: i32) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameters passed to C++ helper.
        unsafe { sys::renku_shell_set_audio_output(addon, flavor_id) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (addon, flavor_id);
        false
    }
}

/// Lists deduplicated, signal-sorted Wi-Fi networks on the primary wireless
/// interface (`do_scan = true` runs an active scan first).
pub fn list_wifi_networks(do_scan: bool) -> Vec<WifiNetwork> {
    #[cfg(target_os = "haiku")]
    {
        use std::os::raw::{c_char, c_void};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut raw = Vec::new();
        unsafe extern "C" fn collect_wifi(
            ssid: *const c_char,
            bssid: *const c_char,
            signal: u8,
            encrypted: u8,
            connected: u8,
            auth_mode: u32,
            user_data: *mut c_void,
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if user_data.is_null() {
                    return;
                }
                // SAFETY: `user_data` is `&mut raw` passed synchronously to `renku_shell_list_wifi_networks`.
                let out = unsafe { &mut *(user_data as *mut Vec<WifiNetwork>) };
                if out.len() >= MAX_WIFI_CALLBACK_ITEMS {
                    return;
                }
                out.push(WifiNetwork {
                    // SAFETY: Bridge passes valid NUL-terminated C strings or NULL.
                    ssid: unsafe { sys::c_ptr_to_string(ssid) },
                    bssid: unsafe { sys::c_ptr_to_string(bssid) },
                    signal: signal.min(100),
                    encrypted: encrypted != 0,
                    connected: connected != 0,
                    auth_label: wifi_auth_mode_label(auth_mode).to_string(),
                });
            }));
        }

        // SAFETY: `raw` outlives the synchronous C++ callback invocation; callback catches panics.
        unsafe {
            sys::renku_shell_list_wifi_networks(
                u8::from(do_scan),
                Some(collect_wifi),
                (&mut raw as *mut Vec<WifiNetwork>).cast::<c_void>(),
            );
        }
        merge_and_sort_wifi_networks(raw)
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = do_scan;
        merge_and_sort_wifi_networks(Vec::new())
    }
}

/// Terminates the entire process group headed by `pid` on non-Haiku Unix hosts
/// (used when a bounded plugin exceeds its timeout so grandchildren do not leak).
#[cfg(all(unix, not(target_os = "haiku")))]
pub(crate) fn kill_process_group(pid: u32) {
    if let Ok(pgid) = i32::try_from(pid)
        && pgid > 1
    {
        // SAFETY: child was spawned into its own process group (`process_group(0)`).
        unsafe {
            let _ = libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

/// Returns the effective UID of the current process (isolated here so pure-Rust
/// modules retain `#![forbid(unsafe_code)]`).
pub fn current_euid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions or failure modes.
        unsafe { libc::geteuid() as u32 }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

#[cfg(not(target_os = "haiku"))]
fn is_shell_team_exe_name(name: &str) -> bool {
    let trimmed = name.trim().trim_end_matches(" (deleted)");
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "renku-control-center"
            | "renku-notification-center"
            | "controlcenter"
            | "notificationcenter"
            | "renkucontrolcenter"
            | "renkunotificationcenter"
    )
}

/// Verifies whether `pid` belongs to a live RenkuShell surface process.
pub fn is_shell_team(pid: i32) -> bool {
    if pid <= 10 {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer PID passed to C++ `get_team_info` check.
        unsafe { sys::renku_shell_is_team_shell(pid) == 1 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        // SAFETY: kill(pid, 0) only checks process existence without delivering a signal.
        if unsafe { libc::kill(pid, 0) != 0 } {
            return false;
        }
        if let Ok(exe_path) = std::fs::read_link(format!("/proc/{pid}/exe"))
            && let Some(name) = exe_path.file_name().and_then(|n| n.to_str())
        {
            return is_shell_team_exe_name(name);
        }
        if let Ok(raw_cmdline) = std::fs::read(format!("/proc/{pid}/cmdline"))
            && let Some(argv0_bytes) = raw_cmdline.split(|&b| b == 0).next()
            && let Ok(argv0) = std::str::from_utf8(argv0_bytes)
            && let Some(name) = std::path::Path::new(argv0)
                .file_name()
                .and_then(|n| n.to_str())
        {
            return is_shell_team_exe_name(name);
        }
        false
    }
}

/// Cleanly requests a verified RenkuShell process to quit.
pub fn dismiss_shell_team(pid: i32) -> bool {
    if !is_shell_team(pid) {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: `pid` was just verified as a RenkuShell team by `is_shell_team`.
        unsafe { sys::renku_shell_dismiss_team(pid) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        // SAFETY: target PID was just verified as a user-owned RenkuShell process.
        unsafe { libc::kill(pid, libc::SIGTERM) == 0 }
    }
}

fn validate_wifi_password(password: Option<&str>) -> Result<Option<&str>, ()> {
    match password {
        Some(p) if !p.is_empty() => {
            if p.len() > MAX_WIFI_PASSWORD_BYTES || p.as_bytes().contains(&0) {
                Err(())
            } else {
                Ok(Some(p))
            }
        }
        _ => Ok(None),
    }
}

pub fn join_wifi_network(ssid: &str, password: Option<&str>) -> bool {
    let Ok(validated_pw) = validate_wifi_password(password) else {
        return false;
    };
    #[cfg(target_os = "haiku")]
    {
        let Some(cs) = sys::to_cstring(ssid) else {
            return false;
        };
        let cpw = match validated_pw {
            Some(p) => {
                let Some(c) = sys::to_cstring(p) else {
                    return false;
                };
                Some(c)
            }
            None => None,
        };
        let pw_ptr = cpw.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        // SAFETY: `cs` and optional `cpw` remain alive for the synchronous FFI call.
        let ok = unsafe { sys::renku_shell_join_wifi_network(cs.as_ptr(), pw_ptr) == 0 };
        if let Some(c) = cpw {
            let mut bytes = c.into_bytes_with_nul();
            bytes.fill(0);
            std::hint::black_box(&bytes);
        }
        ok
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (ssid, validated_pw);
        false
    }
}

pub fn leave_wifi_network(ssid: &str) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(cs) = sys::to_cstring(ssid) else {
            return false;
        };
        // SAFETY: `cs` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_leave_wifi_network(cs.as_ptr()) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = ssid;
        false
    }
}

pub fn set_bluetooth_enabled(enabled: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Pure integer parameter passed to C++ helper.
        unsafe { sys::renku_shell_set_bluetooth_enabled(u8::from(enabled)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = enabled;
        false
    }
}

/// Lists known / paired Bluetooth devices, optionally running a 5-second HCI
/// inquiry scan when `do_scan` is true.
pub fn list_bluetooth_devices(do_scan: bool) -> Vec<BluetoothDeviceInfo> {
    #[cfg(target_os = "haiku")]
    {
        use std::os::raw::{c_char, c_void};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut raw = Vec::new();
        unsafe extern "C" fn collect_bt(
            name: *const c_char,
            address: *const c_char,
            major_class: u8,
            conn_state: u8,
            user_data: *mut c_void,
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if user_data.is_null() {
                    return;
                }
                // SAFETY: `user_data` is `&mut raw` passed synchronously to `renku_shell_list_bluetooth_devices`.
                let out = unsafe { &mut *(user_data as *mut Vec<BluetoothDeviceInfo>) };
                if out.len() >= MAX_BT_CALLBACK_ITEMS {
                    return;
                }
                let state = match conn_state {
                    0 => BtConnState::Connected,
                    1 => BtConnState::Connecting,
                    _ => BtConnState::Disconnected,
                };
                out.push(BluetoothDeviceInfo {
                    // SAFETY: Bridge passes valid NUL-terminated C strings or NULL.
                    name: unsafe { sys::c_ptr_to_string(name) },
                    address: unsafe { sys::c_ptr_to_string(address) },
                    major_class,
                    state,
                });
            }));
        }

        // SAFETY: `raw` outlives the synchronous C++ callback invocation; callback catches panics.
        unsafe {
            sys::renku_shell_list_bluetooth_devices(
                u8::from(do_scan),
                Some(collect_bt),
                (&mut raw as *mut Vec<BluetoothDeviceInfo>).cast::<c_void>(),
            );
        }
        sort_bluetooth_devices(raw)
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = do_scan;
        sort_bluetooth_devices(Vec::new())
    }
}

pub fn bluetooth_connect(address: &str, connect: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        let Some(ca) = sys::to_cstring(address) else {
            return false;
        };
        // SAFETY: `ca` is a valid NUL-terminated CString for the duration of the call.
        unsafe { sys::renku_shell_bluetooth_connect(ca.as_ptr(), u8::from(connect)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (address, connect);
        false
    }
}

pub fn install_tray(addon_path: &str) -> Result<(), String> {
    #[cfg(target_os = "haiku")]
    {
        let c = sys::to_cstring(addon_path).ok_or_else(|| "invalid tray path".to_string())?;
        // SAFETY: `c` is a valid NUL-terminated CString for the duration of the call.
        let rc = unsafe { sys::renku_shell_install_tray(c.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("BDeskbar::AddItem failed with code {rc}"))
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = addon_path;
        Ok(())
    }
}

pub fn remove_tray() -> Result<(), String> {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument IPC helper.
        let rc = unsafe { sys::renku_shell_remove_tray() };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("BDeskbar::RemoveItem failed with code {rc}"))
        }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        Ok(())
    }
}


/// Returns the current user's display name (GECOS full name, username, or "User").
pub fn get_user_display_name() -> String {
    #[cfg(target_os = "haiku")]
    {
        let mut buf = [0u8; 128];
        // SAFETY: `buf` is a valid writable 128-byte buffer passed with its exact length.
        unsafe {
            sys::renku_shell_get_user_display_name(buf.as_mut_ptr().cast(), buf.len());
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    std::env::var("USER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "User".to_string())
}

/// Returns a short 2-letter keyboard layout / region label (e.g. "US", "FR").
pub fn get_keyboard_layout() -> String {
    #[cfg(target_os = "haiku")]
    {
        let mut buf = [0u8; 16];
        // SAFETY: `buf` is a valid writable 16-byte buffer passed with its exact length.
        unsafe {
            sys::renku_shell_get_keyboard_layout(buf.as_mut_ptr().cast(), buf.len());
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let code = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !code.is_empty() {
            return code;
        }
    }
    "US".to_string()
}

/// Returns local `(weekday 0..=6 Sun..Sat, month 0..=11, day 1..=31, hour, min)`.
pub fn get_local_time() -> Option<(usize, usize, u32, u32, u32)> {
    #[cfg(target_os = "haiku")]
    {
        let (mut wday, mut mon, mut mday, mut hour, mut min) = (0i32, 0i32, 1i32, 0i32, 0i32);
        // SAFETY: All five out-pointers refer to initialized stack `i32` values.
        let rc = unsafe {
            sys::renku_shell_get_local_time(&mut wday, &mut mon, &mut mday, &mut hour, &mut min)
        };
        if rc == 0 {
            return Some((
                (wday.clamp(0, 6)) as usize,
                (mon.clamp(0, 11)) as usize,
                (mday.clamp(1, 31)) as u32,
                (hour.clamp(0, 23)) as u32,
                (min.clamp(0, 59)) as u32,
            ));
        }
    }
    None
}

/// Verifies `password` against `/etc/shadow` (`crypt`), falling back to
/// `ScreenSaver_settings` (`lockpassword`) when `/etc/shadow` has no password configured.
pub fn verify_user_password(password: &str) -> crate::lock_screen::AuthResult {
    use crate::lock_screen::AuthResult;
    #[cfg(target_os = "haiku")]
    {
        let mut buf = Vec::with_capacity(password.len() + 1);
        buf.extend_from_slice(password.as_bytes());
        if buf.contains(&0) {
            for b in &mut buf {
                // SAFETY: Valid mutable byte within `buf`.
                unsafe { std::ptr::write_volatile(b, 0) };
            }
            return AuthResult::WrongPassword;
        }
        buf.push(0);
        // SAFETY: `buf` is a valid NUL-terminated buffer living for the call duration.
        let rc = unsafe { sys::renku_shell_verify_user_password(buf.as_ptr().cast()) };
        for b in &mut buf {
            // SAFETY: Valid mutable byte within `buf` scrubbed before drop.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        return match rc {
            0 => AuthResult::Verified,
            1 => AuthResult::WrongPassword,
            2 => AuthResult::NoPasswordSet,
            _ => AuthResult::AuthError,
        };
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = password;
        AuthResult::NoPasswordSet
    }
}

/// Acquires the `app_server` exclusive session lock (no-op on older `libbe.so`).
pub fn lock_session() -> Result<(), i32> {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument FFI call returning status_t.
        let rc = unsafe { sys::renku_shell_lock_session() };
        if rc == 0 { Ok(()) } else { Err(rc) }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        Ok(())
    }
}

/// Releases the `app_server` exclusive session lock.
pub fn unlock_session() -> Result<(), i32> {
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Zero-argument FFI call returning status_t.
        let rc = unsafe { sys::renku_shell_unlock_session() };
        if rc == 0 { Ok(()) } else { Err(rc) }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        Ok(())
    }
}

/// Triggers a Lock Screen power action (Sleep, Restart, or Shut Down).
pub fn trigger_power_action(action: crate::lock_screen::PowerAction) -> Result<(), i32> {
    use crate::lock_screen::PowerAction;
    let code = match action {
        PowerAction::Sleep => 0,
        PowerAction::Restart => 1,
        PowerAction::ShutDown => 2,
    };
    #[cfg(target_os = "haiku")]
    {
        // SAFETY: Passes a bounded integer enum code (0..=2).
        let rc = unsafe { sys::renku_shell_power_action(code) };
        if rc == 0 { Ok(()) } else { Err(rc) }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = code;
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_password_with_embedded_nul_or_excess_length_is_rejected() {
        assert_eq!(validate_wifi_password(None), Ok(None));
        assert_eq!(validate_wifi_password(Some("")), Ok(None));
        assert_eq!(
            validate_wifi_password(Some("secret123")),
            Ok(Some("secret123"))
        );
        assert_eq!(validate_wifi_password(Some("bad\0pass")), Err(()));
        let ok_128 = "a".repeat(MAX_WIFI_PASSWORD_BYTES);
        assert_eq!(
            validate_wifi_password(Some(&ok_128)),
            Ok(Some(ok_128.as_str()))
        );
        let too_long = "a".repeat(MAX_WIFI_PASSWORD_BYTES + 1);
        assert_eq!(validate_wifi_password(Some(&too_long)), Err(()));
    }

    #[test]
    fn non_finite_brightness_and_volume_are_rejected() {
        assert!(!set_brightness(f32::NAN));
        assert!(!set_brightness(f32::INFINITY));
        assert!(!set_volume(f32::NEG_INFINITY, false));
        assert!(is_valid_appearance_mode(0));
        assert!(is_valid_appearance_mode(1));
        assert!(is_valid_appearance_mode(2));
        assert!(!is_valid_appearance_mode(3));
        assert!(!set_appearance_mode(3));
        assert!(!set_appearance_mode(u8::MAX));
    }

    #[cfg(not(target_os = "haiku"))]
    #[test]
    fn shell_team_exe_matcher_rejects_unrelated_commands() {
        assert!(is_shell_team_exe_name("renku-control-center"));
        assert!(is_shell_team_exe_name("ControlCenter"));
        assert!(is_shell_team_exe_name("NotificationCenter"));
        assert!(is_shell_team_exe_name("RenkuNotificationCenter"));
        assert!(is_shell_team_exe_name("renku-control-center (deleted)"));
        assert!(!is_shell_team_exe_name("grep"));
        assert!(!is_shell_team_exe_name("vim"));
        assert!(!is_shell_team_exe_name("grep renku-control-center"));
    }

    #[cfg(all(unix, not(target_os = "haiku")))]
    #[test]
    fn nonblocking_pipe_reader_respects_deadline_when_writer_stays_open() {
        use std::time::{Duration, Instant};

        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element stack array.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let msg = b"partial-output";
        // SAFETY: `fds[1]` is the open write end of the pipe.
        let _ = unsafe { libc::write(fds[1], msg.as_ptr().cast(), msg.len()) };

        let start = Instant::now();
        let (bytes, timed_out) =
            read_pipe_bounded_nonblocking(fds[0], 1024, start + Duration::from_millis(45));
        assert!(timed_out);
        assert_eq!(bytes, msg);
        assert!(start.elapsed() < Duration::from_secs(2));

        // SAFETY: Closing pipe descriptors created above.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }

    #[cfg(all(unix, not(target_os = "haiku")))]
    #[test]
    fn nonblocking_pipe_writer_respects_deadline_when_reader_never_drains() {
        use std::time::{Duration, Instant};

        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element stack array.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // 256 KiB exceeds the kernel pipe buffer so a blocking write would hang forever.
        let payload = vec![b'A'; 256 * 1024];

        let start = Instant::now();
        let completed =
            write_pipe_bounded_nonblocking(fds[1], &payload, start + Duration::from_millis(60));
        assert!(!completed);
        assert!(start.elapsed() < Duration::from_secs(2));

        // SAFETY: Closing pipe descriptors created above.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }
}
