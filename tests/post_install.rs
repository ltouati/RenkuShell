// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Integration & security tests for the `renku_shell` Haiku `package_daemon`
//! post-install script (`packaging/post-install/renku_shell_post_install.sh`)
//! and package metadata (`packaging/PackageInfo.in`, `scripts/build-hpkg.sh`).

#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn script_source_path() -> PathBuf {
    repo_root().join("packaging/post-install/renku_shell_post_install.sh")
}

struct TempPkgRoot {
    root: PathBuf,
}

impl TempPkgRoot {
    fn new(label: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "renku-shell-post-install-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("boot/post-install")).unwrap();
        fs::create_dir_all(root.join("boot/first-login")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("add-ons/RenkuShell")).unwrap();
        Self { root }
    }

    fn install_post_install_script(&self) -> PathBuf {
        let dst = self.root.join("boot/post-install/renku_shell_post_install.sh");
        fs::copy(script_source_path(), &dst).unwrap();
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o755)).unwrap();
        dst
    }

    fn install_first_login_symlink(&self) -> PathBuf {
        let link = self.root.join("boot/first-login/renku_shell_tray.sh");
        symlink("../post-install/renku_shell_post_install.sh", &link).unwrap();
        link
    }

    fn install_stub_cli(&self, body: &str) -> PathBuf {
        let cli = self.root.join("bin/renku-shell");
        fs::write(&cli, body).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        cli
    }

    fn install_stub_addon(&self) -> PathBuf {
        let addon = self.root.join("add-ons/RenkuShell/RenkuShellTray");
        fs::write(&addon, b"\x7fELFstub").unwrap();
        fs::set_permissions(&addon, fs::Permissions::from_mode(0o755)).unwrap();
        addon
    }

    fn canonical_root(&self) -> PathBuf {
        fs::canonicalize(&self.root).unwrap()
    }
}

impl Drop for TempPkgRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_with_minimal_env(script: &Path) -> std::process::Output {
    Command::new("/bin/sh")
        .arg(script)
        .env_clear()
        .output()
        .expect("failed to execute /bin/sh")
}

#[test]
fn package_info_declares_post_install_script_with_required_prefix() {
    let content = fs::read_to_string(repo_root().join("packaging/PackageInfo.in"))
        .expect("PackageInfo.in must be readable");
    assert!(
        content.contains("post-install-scripts {"),
        "PackageInfo.in must declare post-install-scripts block"
    );
    assert!(
        content.contains("boot/post-install/renku_shell_post_install.sh"),
        "PackageInfo.in must list boot/post-install/renku_shell_post_install.sh"
    );
}

#[test]
fn build_hpkg_stages_post_install_and_first_login_hooks() {
    let content = fs::read_to_string(repo_root().join("scripts/build-hpkg.sh"))
        .expect("build-hpkg.sh must be readable");
    assert!(
        content.contains("boot/post-install/renku_shell_post_install.sh"),
        "build-hpkg.sh must stage boot/post-install/renku_shell_post_install.sh"
    );
    assert!(
        content.contains("boot/first-login/renku_shell_tray.sh"),
        "build-hpkg.sh must stage boot/first-login/renku_shell_tray.sh"
    );
}

#[test]
fn post_install_script_exists_and_is_executable_with_spdx() {
    let path = script_source_path();
    let meta = fs::symlink_metadata(&path)
        .expect("packaging/post-install/renku_shell_post_install.sh must exist");
    assert!(meta.is_file(), "post-install script must be a regular file");
    assert_ne!(
        meta.permissions().mode() & 0o111,
        0,
        "post-install script must be executable"
    );
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.starts_with("#!/bin/sh\n"), "must use #!/bin/sh");
    assert!(
        content.contains("SPDX-License-Identifier: MIT"),
        "must contain MIT SPDX header"
    );
}

#[test]
fn post_install_invokes_renku_shell_install_tray_with_resolved_addon() {
    let pkg = TempPkgRoot::new("post-install");
    let script = pkg.install_post_install_script();
    let _addon = pkg.install_stub_addon();
    let log_file = pkg.root.join("invoked.log");
    let stub = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
        log_file.display()
    );
    pkg.install_stub_cli(&stub);

    let out = run_with_minimal_env(&script);
    assert!(
        out.status.success(),
        "post-install exited non-zero: {:?}",
        out
    );

    let recorded = fs::read_to_string(&log_file).expect("stub CLI must have been invoked");
    let expected_addon = pkg
        .canonical_root()
        .join("add-ons/RenkuShell/RenkuShellTray");
    assert_eq!(
        recorded,
        format!("--install-tray\n{}\n", expected_addon.display())
    );
}

#[test]
fn first_login_symlink_invokes_renku_shell_install_tray() {
    let pkg = TempPkgRoot::new("first-login");
    pkg.install_post_install_script();
    let first_login_script = pkg.install_first_login_symlink();
    let _addon = pkg.install_stub_addon();
    let log_file = pkg.root.join("invoked.log");
    let stub = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
        log_file.display()
    );
    pkg.install_stub_cli(&stub);

    let out = run_with_minimal_env(&first_login_script);
    assert!(
        out.status.success(),
        "first-login hook exited non-zero: {:?}",
        out
    );

    let recorded = fs::read_to_string(&log_file).expect("stub CLI must have been invoked");
    let expected_addon = pkg
        .canonical_root()
        .join("add-ons/RenkuShell/RenkuShellTray");
    assert_eq!(
        recorded,
        format!("--install-tray\n{}\n", expected_addon.display())
    );
}

#[test]
fn post_install_exits_zero_when_deskbar_is_not_running() {
    let pkg = TempPkgRoot::new("headless");
    let script = pkg.install_post_install_script();
    let _addon = pkg.install_stub_addon();
    pkg.install_stub_cli(
        "#!/bin/sh\necho 'Error: BDeskbar::AddItem failed with code -2' >&2\nexit 1\n",
    );

    let out = run_with_minimal_env(&script);
    assert!(
        out.status.success(),
        "post-install must not fail package activation when Deskbar is not running"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("code -2"),
        "diagnostic stderr should be preserved, got: {stderr:?}"
    );
}

#[test]
fn post_install_rejects_symlinked_cli_or_addon() {
    let pkg = TempPkgRoot::new("symlink-guard");
    let script = pkg.install_post_install_script();
    let log_file = pkg.root.join("should_not_run.log");
    let external_target = pkg.root.join("evil.sh");
    fs::write(
        &external_target,
        format!("#!/bin/sh\necho pwn > \"{}\"\n", log_file.display()),
    )
    .unwrap();
    fs::set_permissions(&external_target, fs::Permissions::from_mode(0o755)).unwrap();

    // 1. Symlinked CLI must not be executed.
    let cli_link = pkg.root.join("bin/renku-shell");
    symlink(&external_target, &cli_link).unwrap();
    let _addon = pkg.install_stub_addon();

    let out = run_with_minimal_env(&script);
    assert!(out.status.success());
    assert!(
        !log_file.exists(),
        "post-install must refuse to execute symlinked bin/renku-shell"
    );

    // 2. Real CLI + symlinked tray add-on must not invoke CLI.
    fs::remove_file(&cli_link).unwrap();
    pkg.install_stub_cli(&format!(
        "#!/bin/sh\necho ran > \"{}\"\n",
        log_file.display()
    ));
    let addon_path = pkg.root.join("add-ons/RenkuShell/RenkuShellTray");
    fs::remove_file(&addon_path).unwrap();
    symlink(&external_target, &addon_path).unwrap();

    let out2 = run_with_minimal_env(&script);
    assert!(out2.status.success());
    assert!(
        !log_file.exists(),
        "post-install must refuse symlinked RenkuShellTray add-on"
    );
}

#[test]
fn post_install_ignores_unexpected_invocation_directory() {
    let pkg = TempPkgRoot::new("bad-dir");
    let stray_dir = pkg.root.join("untrusted");
    fs::create_dir_all(&stray_dir).unwrap();
    let stray_script = stray_dir.join("renku_shell_post_install.sh");
    fs::copy(script_source_path(), &stray_script).unwrap();
    fs::set_permissions(&stray_script, fs::Permissions::from_mode(0o755)).unwrap();

    let log_file = pkg.root.join("stray_ran.log");
    let _addon = pkg.install_stub_addon();
    pkg.install_stub_cli(&format!(
        "#!/bin/sh\necho ran > \"{}\"\n",
        log_file.display()
    ));

    let out = run_with_minimal_env(&stray_script);
    assert!(out.status.success());
    assert!(
        !log_file.exists(),
        "post-install must refuse invocation outside boot/post-install or boot/first-login"
    );

    // Relative invocation must also be rejected.
    let valid_script = pkg.install_post_install_script();
    let rel_out = Command::new("/bin/sh")
        .arg("./renku_shell_post_install.sh")
        .current_dir(valid_script.parent().unwrap())
        .env_clear()
        .output()
        .expect("failed to execute /bin/sh");
    assert!(rel_out.status.success());
    assert!(
        !log_file.exists(),
        "post-install must refuse relative script invocation"
    );

    // Unexpected filename inside boot/post-install must also be rejected.
    let renamed = valid_script.parent().unwrap().join("unexpected_name.sh");
    fs::copy(script_source_path(), &renamed).unwrap();
    fs::set_permissions(&renamed, fs::Permissions::from_mode(0o755)).unwrap();
    let renamed_out = run_with_minimal_env(&renamed);
    assert!(renamed_out.status.success());
    assert!(
        !log_file.exists(),
        "post-install must refuse unexpected script basename"
    );
}
