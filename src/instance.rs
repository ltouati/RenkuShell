// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Hardened single-instance toggle lock for RenkuShell popovers & drawers.
//! Re-launching an already-open surface cleanly dismisses it, and opening one
//! shell surface cleanly dismisses its sibling so popovers never overlap.
//! Uses `flock` serialization in a private user directory and verifies target
//! process identity before signaling to prevent PID-reuse kills.

#![forbid(unsafe_code)]

use crate::bridge;
use std::fs::{self, File, OpenOptions};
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
    /// Security or I/O failure acquiring lock; caller must fail closed.
    Failed,
}

pub fn pid_file_for(surface_name: &str) -> PathBuf {
    let base = if cfg!(target_os = "haiku") {
        renku_kit::user_home_dir("/boot/home").join("config/cache/RenkuShell")
    } else if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && home.starts_with('/')
    {
        PathBuf::from(home).join(".cache/RenkuShell")
    } else {
        std::env::temp_dir().join(format!("renku-shell-{}", bridge::current_euid()))
    };
    base.join(format!("{surface_name}.pid"))
}

fn lock_path_for(pid_path: &Path) -> PathBuf {
    let mut name = pid_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    pid_path.with_file_name(name)
}

struct FileUnlockGuard(File);

impl Drop for FileUnlockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn verify_private_dir(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let Ok(md) = fs::symlink_metadata(dir) else {
            return false;
        };
        md.is_dir()
            && !md.file_type().is_symlink()
            && md.uid() == bridge::current_euid()
            && (md.permissions().mode() & 0o077) == 0
    }
    #[cfg(not(unix))]
    {
        dir.is_dir()
    }
}

fn acquire_flock(pid_path: &Path) -> Option<FileUnlockGuard> {
    if let Some(parent) = pid_path.parent()
        && !parent.as_os_str().is_empty()
    {
        renku_kit::create_private_dir_all(parent).ok()?;
        if !verify_private_dir(parent) {
            return None;
        }
    }
    let lock_path = lock_path_for(pid_path);
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = opts.open(&lock_path).ok()?;
    if !f.metadata().ok()?.file_type().is_file() {
        return None;
    }
    f.lock().ok()?;
    Some(FileUnlockGuard(f))
}

fn dismiss_if_running_locked(path: &Path) -> bool {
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
    if bridge::is_shell_team(pid) {
        let _ = bridge::dismiss_shell_team(pid);
        let _ = fs::remove_file(path);
        return true;
    }
    let _ = fs::remove_file(path);
    false
}

/// Signals any running sibling surface (e.g. closing Notification Center when
/// opening Control Center) without acquiring its lock. Refuses to follow
/// symlinks and verifies process identity before signaling.
pub fn dismiss_if_running(path: &Path) -> bool {
    let Some(_flock) = acquire_flock(path) else {
        return false;
    };
    dismiss_if_running_locked(path)
}

/// Toggle-acquires `path`: serialized via `flock`, if an active verified
/// RenkuShell process already holds it, signals it to close and returns
/// `ToggleAction::ClosedExisting`; otherwise writes our PID atomically with
/// `0600` (`O_EXCL | O_NOFOLLOW`) permissions and returns `ToggleAction::Run`.
/// Fails closed (`ToggleAction::Failed`) if the lock or PID path is unsafe.
pub fn toggle_acquire(path: PathBuf) -> (ToggleAction, Option<InstanceLock>) {
    let Some(_flock) = acquire_flock(&path) else {
        return (ToggleAction::Failed, None);
    };
    if dismiss_if_running_locked(&path) {
        return (ToggleAction::ClosedExisting, None);
    }
    let pid_text = format!("{}\n", std::process::id());
    if write_pid_file(&path, &pid_text).is_ok() {
        (ToggleAction::Run, Some(InstanceLock { path }))
    } else {
        (ToggleAction::Failed, None)
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let Some(_flock) = acquire_flock(&self.path) else {
            return;
        };
        if let Ok(raw) = read_pid_file(&self.path)
            && raw.trim().parse::<u32>().ok() == Some(std::process::id())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn read_pid_file(path: &Path) -> std::io::Result<String> {
    renku_kit::read_bounded_file_nofollow(path, 32)
}

fn write_pid_file(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "refusing to overwrite symlink PID file",
        ));
    }
    renku_kit::atomic_write_private(path, contents.as_bytes()).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquires_and_cleans_up_pid_file_and_ignores_stale_or_low_pids() {
        let dir = std::env::temp_dir().join(format!("renku-shell-inst-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("cc.pid");
        fs::create_dir_all(&dir).unwrap();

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

    #[test]
    fn pid_file_uses_private_home_cache_and_never_kills_unrelated_process() {
        let p = pid_file_for("control-center");
        assert!(
            !p.starts_with(std::env::temp_dir()),
            "pid_file_for must not place PID files directly in world-writable temp_dir: {}",
            p.display()
        );

        let dir = std::env::temp_dir().join(format!(
            "renku-shell-inst-verify-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cc.pid");
        // Spawn an unrelated benign child (`sleep 10`) and write its PID into the PID file.
        // dismiss_if_running MUST verify process identity and refuse to kill it!
        let mut child = std::process::Command::new("sleep")
            .arg("10")
            .spawn()
            .expect("spawn sleep");
        fs::write(&path, format!("{}\n", child.id())).unwrap();
        let dismissed = dismiss_if_running(&path);
        let still_alive = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);
        assert!(
            !dismissed && still_alive,
            "dismiss_if_running must never kill an unrelated process on PID reuse!"
        );
    }

    #[cfg(unix)]
    #[test]
    fn drop_does_not_unlink_pid_file_when_flock_acquisition_fails() {
        let dir = std::env::temp_dir().join(format!(
            "renku-shell-inst-drop-lock-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cc.pid");
        let lock_path = lock_path_for(&path);

        let (act, guard) = toggle_acquire(path.clone());
        assert_eq!(act, ToggleAction::Run);
        assert!(guard.is_some());
        assert!(path.exists());

        // Replace lock file with a symlink so acquire_flock() in Drop must fail.
        let decoy = dir.join("decoy");
        fs::write(&decoy, "x").unwrap();
        let _ = fs::remove_file(&lock_path);
        std::os::unix::fs::symlink(&decoy, &lock_path).unwrap();

        drop(guard);
        assert!(
            path.exists(),
            "InstanceLock::drop must not unlink PID file without holding the flock"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
