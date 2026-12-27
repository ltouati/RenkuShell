// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

fn discover_haiku_sysroot() -> String {
    if let Ok(val) = std::env::var("HAIKU_SYSROOT")
        && !val.is_empty()
    {
        return val;
    }
    if let Ok(cross) = std::env::var("RENKU_CROSS_TOOLS")
        && !cross.is_empty()
    {
        return format!("{cross}/sysroot");
    }
    if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        for flag in encoded.split('\x1f') {
            if let Some(path) = flag
                .strip_prefix("link-arg=--sysroot=")
                .or_else(|| flag.strip_prefix("--sysroot="))
                && !path.is_empty()
                && std::path::Path::new(path).is_dir()
            {
                return path.to_string();
            }
        }
    }
    for var in ["CARGO_MANIFEST_DIR", "OUT_DIR"] {
        if let Ok(start) = std::env::var(var) {
            let mut cur = std::path::PathBuf::from(start);
            for _ in 0..8 {
                let candidate =
                    cur.join("haiku-nvmm/generated.x86_64/cross-tools-x86_64/sysroot");
                if candidate.is_dir() {
                    return candidate.to_string_lossy().into_owned();
                }
                if !cur.pop() {
                    break;
                }
            }
        }
    }
    panic!("set HAIKU_SYSROOT or RENKU_CROSS_TOOLS when targeting Haiku");
}

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "haiku" {
        println!("cargo:rerun-if-changed=cpp/renku_shell_bridge.cpp");
        println!("cargo:rerun-if-env-changed=HAIKU_SYSROOT");
        println!("cargo:rerun-if-env-changed=RENKU_CROSS_TOOLS");
        let sysroot = discover_haiku_sysroot();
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
