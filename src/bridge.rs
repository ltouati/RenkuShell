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

#[cfg(target_os = "haiku")]
mod sys {
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_void};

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
    }

    pub unsafe fn c_buf_to_string(buf: &[c_char]) -> String {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    pub unsafe fn c_ptr_to_string(ptr: *const c_char) -> String {
        if ptr.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
        }
    }

    pub fn to_cstring(s: &str) -> Option<CString> {
        CString::new(s).ok()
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
            if user_data.is_null() {
                return;
            }
            let ctx = unsafe { &mut *user_data.cast::<CollectCtx>() };
            ctx.entries.push(NotificationItem {
                id,
                timestamp,
                kind: NotificationKind::from_raw(kind),
                group: unsafe { sys::c_ptr_to_string(group) },
                title: unsafe { sys::c_ptr_to_string(title) },
                content: unsafe { sys::c_ptr_to_string(content) },
                source_sig: unsafe { sys::c_ptr_to_string(source_sig) },
                source_name: unsafe { sys::c_ptr_to_string(source_name) },
                on_click_app: unsafe { sys::c_ptr_to_string(on_click_app) },
                read: read_flag != 0,
            });
        }

        unsafe extern "C" fn collect_muted(app_key: *const c_char, user_data: *mut c_void) {
            if user_data.is_null() {
                return;
            }
            let ctx = unsafe { &mut *user_data.cast::<CollectCtx>() };
            let key = unsafe { sys::c_ptr_to_string(app_key) };
            if !key.is_empty() {
                ctx.muted.push(key);
            }
        }

        let mut dnd = 0u8;
        let mut dnd_until = 0i64;
        let mut unread = 0i32;
        let mut ctx = CollectCtx {
            entries: Vec::new(),
            muted: Vec::new(),
        };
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
        if unsafe {
            sys::renku_shell_local_datetime(
                &mut year,
                &mut month,
                &mut day,
                &mut wday,
                &mut hour,
                &mut minute,
            ) == 0
        } {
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
        let mut buf = vec![0u8; (d as usize) * (d as usize) * 4];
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

pub fn system_watcher_start() -> bool {
    #[cfg(target_os = "haiku")]
    {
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
        unsafe {
            let _ = sys::renku_shell_watcher_stop();
        }
    }
}

pub fn notif_observer_start() -> bool {
    #[cfg(target_os = "haiku")]
    {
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
        let path_str = path.to_str()?;
        let mut c_args = Vec::with_capacity(args.len() + 1);
        c_args.push(sys::to_cstring(path_str)?);
        for a in args {
            c_args.push(sys::to_cstring(a)?);
        }
        let mut ptrs: Vec<*const std::os::raw::c_char> =
            c_args.iter().map(|c| c.as_ptr()).collect();
        let argc = ptrs.len() as i32;
        ptrs.push(std::ptr::null());

        let (stdin_ptr, stdin_len) = match stdin_bytes {
            Some(b) if !b.is_empty() => (b.as_ptr(), b.len().min(u32::MAX as usize) as u32),
            _ => (std::ptr::null(), 0),
        };
        let cap = max_stdout_bytes.clamp(1, 256 * 1024);
        let mut out_buf = vec![0u8; cap];
        let mut out_len: u32 = 0;

        let rc = unsafe {
            sys::renku_shell_run_plugin_nofork(
                ptrs.as_ptr(),
                argc,
                stdin_ptr,
                stdin_len,
                timeout_ms,
                out_buf.as_mut_ptr(),
                cap as u32,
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

pub fn dismiss_notification(id: i64) -> bool {
    #[cfg(target_os = "haiku")]
    {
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
    #[cfg(target_os = "haiku")]
    {
        unsafe { sys::renku_shell_set_brightness(value) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = value;
        false
    }
}

pub fn set_night_shift(enabled: bool, kelvin: u32) -> bool {
    #[cfg(target_os = "haiku")]
    {
        unsafe { sys::renku_shell_set_night_shift(u8::from(enabled), kelvin) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (enabled, kelvin);
        false
    }
}

pub fn set_appearance_mode(mode: u8) -> bool {
    #[cfg(target_os = "haiku")]
    {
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
        unsafe { sys::renku_shell_set_keep_awake(u8::from(enabled)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = enabled;
        false
    }
}

pub fn set_volume(normalized: f32, muted: bool) -> bool {
    #[cfg(target_os = "haiku")]
    {
        unsafe { sys::renku_shell_set_volume(normalized, u8::from(muted)) == 0 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        let _ = (normalized, muted);
        false
    }
}

pub fn query_status() -> SystemStatus {
    #[cfg(target_os = "haiku")]
    {
        let mut raw = sys::RenkuShellStatusRaw::default();
        if unsafe { sys::renku_shell_query_status(&mut raw) == 0 } {
            let network_kind = match raw.network_kind {
                1 => NetworkKind::Ethernet,
                2 => NetworkKind::Wifi,
                _ => NetworkKind::Unknown,
            };
            return SystemStatus {
                network_kind,
                wifi_connected: raw.wifi_connected != 0,
                wifi_label: unsafe { sys::c_buf_to_string(&raw.wifi_label) },
                wifi_ssid: unsafe { sys::c_buf_to_string(&raw.wifi_ssid) },
                wifi_signal: (raw.wifi_signal_valid != 0).then_some(raw.wifi_signal.min(100)),
                wifi_mac: unsafe { sys::c_buf_to_string(&raw.wifi_mac) },
                ipv4: unsafe { sys::c_buf_to_string(&raw.ipv4) },
                bluetooth_running: raw.bluetooth_running != 0,
                brightness: raw.brightness,
                brightness_supported: raw.brightness_supported != 0,
                night_shift_enabled: raw.night_shift_enabled != 0,
                night_shift_kelvin: raw.night_shift_kelvin,
                volume: raw.volume,
                muted: raw.muted != 0,
                audio_available: raw.audio_available != 0,
                audio_device: unsafe { sys::c_buf_to_string(&raw.audio_device) },
                battery_present: raw.battery_present != 0,
                battery_percent: raw.battery_percent,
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
                media_title: unsafe { sys::c_buf_to_string(&raw.media_title) },
                media_author: unsafe { sys::c_buf_to_string(&raw.media_author) },
                media_album: unsafe { sys::c_buf_to_string(&raw.media_album) },
                media_uri: unsafe { sys::c_buf_to_string(&raw.media_uri) },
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
        let mut buf = vec![0u8; (dim as usize) * (dim as usize) * 4];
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

        let mut raw = Vec::new();
        unsafe extern "C" fn collect_audio(
            addon: i32,
            flavor_id: i32,
            name: *const c_char,
            active: u8,
            user_data: *mut c_void,
        ) {
            if user_data.is_null() {
                return;
            }
            let out = unsafe { &mut *(user_data as *mut Vec<AudioOutputDevice>) };
            out.push(AudioOutputDevice {
                addon,
                flavor_id,
                name: unsafe { sys::c_ptr_to_string(name) },
                active: active != 0,
            });
        }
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
            if user_data.is_null() {
                return;
            }
            let out = unsafe { &mut *(user_data as *mut Vec<WifiNetwork>) };
            out.push(WifiNetwork {
                ssid: unsafe { sys::c_ptr_to_string(ssid) },
                bssid: unsafe { sys::c_ptr_to_string(bssid) },
                signal,
                encrypted: encrypted != 0,
                connected: connected != 0,
                auth_label: wifi_auth_mode_label(auth_mode).to_string(),
            });
        }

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
pub fn kill_process_group(pid: u32) {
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

/// Verifies whether `pid` belongs to a live RenkuShell surface process.
pub fn is_shell_team(pid: i32) -> bool {
    if pid <= 10 {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
        unsafe { sys::renku_shell_is_team_shell(pid) == 1 }
    }
    #[cfg(not(target_os = "haiku"))]
    {
        // SAFETY: kill(pid, 0) only checks process existence without delivering a signal.
        if unsafe { libc::kill(pid, 0) != 0 } {
            return false;
        }
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        let cmdline = std::fs::read_to_string(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let matches_shell = |s: &str| {
            let lower = s.to_ascii_lowercase();
            lower.contains("renku-control-center")
                || lower.contains("renku-notification-center")
                || lower.contains("renkucontrolcenter")
                || lower.contains("renkunotificationcenter")
        };
        matches_shell(&comm) || matches_shell(&cmdline)
    }
}

/// Cleanly requests a verified RenkuShell process to quit.
pub fn dismiss_shell_team(pid: i32) -> bool {
    if !is_shell_team(pid) {
        return false;
    }
    #[cfg(target_os = "haiku")]
    {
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
            if p.as_bytes().contains(&0) {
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
        unsafe { sys::renku_shell_join_wifi_network(cs.as_ptr(), pw_ptr) == 0 }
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

        let mut raw = Vec::new();
        unsafe extern "C" fn collect_bt(
            name: *const c_char,
            address: *const c_char,
            major_class: u8,
            conn_state: u8,
            user_data: *mut c_void,
        ) {
            if user_data.is_null() {
                return;
            }
            let out = unsafe { &mut *(user_data as *mut Vec<BluetoothDeviceInfo>) };
            let state = match conn_state {
                0 => BtConnState::Connected,
                1 => BtConnState::Connecting,
                _ => BtConnState::Disconnected,
            };
            out.push(BluetoothDeviceInfo {
                name: unsafe { sys::c_ptr_to_string(name) },
                address: unsafe { sys::c_ptr_to_string(address) },
                major_class,
                state,
            });
        }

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
        let rc = unsafe { sys::renku_shell_install_tray(c.as_ptr()) };
        if rc == 0 {
            return Ok(());
        }
        return Err(format!("BDeskbar::AddItem failed with code {rc}"));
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
        let rc = unsafe { sys::renku_shell_remove_tray() };
        if rc == 0 {
            return Ok(());
        }
        return Err(format!("BDeskbar::RemoveItem failed with code {rc}"));
    }
    #[cfg(not(target_os = "haiku"))]
    {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_password_with_embedded_nul_is_rejected_not_downgraded() {
        assert_eq!(validate_wifi_password(None), Ok(None));
        assert_eq!(validate_wifi_password(Some("")), Ok(None));
        assert_eq!(validate_wifi_password(Some("secret123")), Ok(Some("secret123")));
        assert_eq!(validate_wifi_password(Some("bad\0pass")), Err(()));
    }
}
