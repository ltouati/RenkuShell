// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Hardened single-instance toggle lock for RenkuShell popovers & drawers.
//! Re-launching an already-open surface cleanly dismisses it, and opening one
//! shell surface cleanly dismisses its sibling so popovers never overlap.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct InstanceLock {
    path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    /// Acquired lock cleanly; proceed to show the window.
    Run,
    /// An existing instance was running and signaled to close; caller exits.
    ClosedExisting,
}

pub fn pid_file_for(surface_name: &str) -> PathBuf {
    let base = if cfg!(target_os = "haiku") {
        PathBuf::from("/boot/home/config/cache/RenkuShell")
    } else {
        std::env::temp_dir().join("RenkuShell")
    };
    base.join(format!("{surface_name}.pid"))
}

/// Signals any running sibling surface (e.g. closing Notification Center when
/// opening Control Center) without acquiring its lock. Refuses to follow
/// symlinks to guard against local temp/cache symlink attacks.
pub fn dismiss_if_running(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    let Ok(raw) = read_pid_file(path) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<i32>() else {
        let _ = fs::remove_file(path);
        return false;
    };
    let my_pid = std::process::id() as i32;
    if pid <= 10 || pid == my_pid {
        let _ = fs::remove_file(path);
        return false;
    }
    if process_alive(pid) {
        send_term(pid);
        let _ = fs::remove_file(path);
        return true;
    }
    let _ = fs::remove_file(path);
    false
}

/// Toggle-acquires `path`: if an active process already holds it, signals it to
/// close and returns `ToggleAction::ClosedExisting`; otherwise writes our PID
/// with `0600` (`O_NOFOLLOW`) permissions and returns `ToggleAction::Run` + RAII
/// lock guard.
pub fn toggle_acquire(path: PathBuf) -> (ToggleAction, Option<InstanceLock>) {
    if dismiss_if_running(&path) {
        return (ToggleAction::ClosedExisting, None);
    }
    if let Some(parent) = path.parent() {
        create_private_dir(parent);
    }
    let pid_text = format!("{}\n", std::process::id());
    if write_pid_file(&path, &pid_text).is_ok() {
        (ToggleAction::Run, Some(InstanceLock { path }))
    } else {
        (ToggleAction::Run, None)
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if let Ok(raw) = read_pid_file(&self.path)
            && raw.trim().parse::<u32>().ok() == Some(std::process::id())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_private_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    }
    #[cfg(not(unix))]
    {
        let _ = fs::create_dir_all(dir);
    }
}

fn read_pid_file(path: &Path) -> std::io::Result<String> {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let mut buf = String::new();
        f.take(32).read_to_string(&mut buf)?;
        Ok(buf)
    }
    #[cfg(not(unix))]
    {
        fs::read_to_string(path)
    }
}

fn write_pid_file(path: &Path, contents: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        f.write_all(contents.as_bytes())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, contents)
    }
}

fn process_alive(pid: i32) -> bool {
    if pid <= 10 {
        return false;
    }
    // SAFETY: kill(pid, 0) checks existence without delivering a signal.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn send_term(pid: i32) {
    if pid > 10 {
        // SAFETY: terminates our own user-owned sibling shell popover.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquires_and_cleans_up_pid_file_and_ignores_stale_or_low_pids() {
        let dir = std::env::temp_dir().join(format!("renku-shell-inst-{}", std::process::id()));
        let path = dir.join("cc.pid");
        let _ = fs::create_dir_all(&dir);

        // Low PID must never be signaled and gets cleaned up cleanly
        fs::write(&path, "1\n").unwrap();
        let (act, guard) = toggle_acquire(path.clone());
        assert_eq!(act, ToggleAction::Run);
        assert!(guard.is_some());
        assert!(path.exists());
        drop(guard);
        assert!(!path.exists());

        #[cfg(unix)]
        {
            let target = dir.join("victim.txt");
            let link = dir.join("symlink.pid");
            fs::write(&target, "keep-me\n").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(!dismiss_if_running(&link));
            assert!(write_pid_file(&link, "12345\n").is_err());
            assert_eq!(fs::read_to_string(&target).unwrap(), "keep-me\n");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
