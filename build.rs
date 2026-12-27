// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "haiku" {
        println!("cargo:rerun-if-changed=cpp/renku_shell_bridge.cpp");
        println!("cargo:rerun-if-env-changed=HAIKU_SYSROOT");
        println!("cargo:rerun-if-env-changed=RENKU_CROSS_TOOLS");
        let sysroot = std::env::var("HAIKU_SYSROOT")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("RENKU_CROSS_TOOLS")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|cross| format!("{cross}/sysroot"))
            })
            .or_else(|| {
                let manifest = std::path::PathBuf::from(
                    std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default(),
                );
                let sibling =
                    manifest.join("../haiku-nvmm/generated.x86_64/cross-tools-x86_64/sysroot");
                sibling
                    .is_dir()
                    .then(|| sibling.to_string_lossy().into_owned())
            })
            .expect("set HAIKU_SYSROOT or RENKU_CROSS_TOOLS when targeting Haiku");
        let inc = format!("{}/boot/system/develop/headers", sysroot);
        let inc_os = format!("{}/os", inc);
        cc::Build::new()
            .cpp(true)
            .file("cpp/renku_shell_bridge.cpp")
            .include(&inc)
            .include(&inc_os)
            .include(format!("{}/app", inc_os))
            .include(format!("{}/bluetooth", inc_os))
            .include(format!("{}/device", inc_os))
            .include(format!("{}/drivers", inc_os))
            .include(format!("{}/interface", inc_os))
            .include(format!("{}/media", inc_os))
            .include(format!("{}/net", inc_os))
            .include(format!("{}/storage", inc_os))
            .include(format!("{}/support", inc_os))
            .flag("-std=c++17")
            .flag("-fno-exceptions")
            .flag("-Wall")
            .flag("-Wextra")
            .compile("renku_shell_bridge");
        println!("cargo:rustc-link-lib=be");
        println!("cargo:rustc-link-lib=bluetooth");
        println!("cargo:rustc-link-lib=bnetapi");
        println!("cargo:rustc-link-lib=media");
        println!("cargo:rustc-link-lib=network");
    }
}
