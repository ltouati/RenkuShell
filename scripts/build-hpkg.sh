#!/usr/bin/env bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Build the native Deskbar tray replicant add-on (`RenkuShellTray`) and package
# RenkuShell (RenkuControlCenter, RenkuNotificationCenter, renku-shell CLI,
# RenkuShellTray add-on, HVIF icons, and .catkeys locales) as a standalone
# RenkuOS x86_64 .hpkg archive.

set -euo pipefail
umask 022

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${VERSION:-0.1.0}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(~[A-Za-z0-9.+]+)?$ ]]; then
  echo "Error: invalid VERSION '$VERSION' (expected semver like 0.1.0 or 0.1.0~rc1)" >&2
  exit 1
fi
HAIKU_BUILD="${HAIKU_BUILD:-$ROOT_DIR/../haiku-nvmm/generated.x86_64}"
CROSS_ROOT="${RENKU_CROSS_TOOLS:-$HAIKU_BUILD/cross-tools-x86_64}"
SYSROOT="${HAIKU_SYSROOT:-$CROSS_ROOT/sysroot}"
CROSS_CXX="${CROSS_CXX:-$CROSS_ROOT/bin/x86_64-unknown-haiku-g++}"
NM_TOOL="${NM_TOOL:-$CROSS_ROOT/bin/x86_64-unknown-haiku-nm}"
if [[ ! -x "$NM_TOOL" ]] && command -v nm >/dev/null 2>&1; then
  NM_TOOL="$(command -v nm)"
fi
TOOLS_DIR="$HAIKU_BUILD/objects/linux/x86_64/release/tools"

CC_BIN="${CC_BIN:-$ROOT_DIR/target/x86_64-unknown-haiku/release/renku-control-center}"
NC_BIN="${NC_BIN:-$ROOT_DIR/target/x86_64-unknown-haiku/release/renku-notification-center}"
LOCK_BIN="${LOCK_BIN:-$ROOT_DIR/target/x86_64-unknown-haiku/release/renku-lock-screen}"
PRIVACY_BIN="${PRIVACY_BIN:-$ROOT_DIR/target/x86_64-unknown-haiku/release/renku-privacy}"
CLI_BIN="${CLI_BIN:-$ROOT_DIR/target/x86_64-unknown-haiku/release/renku-shell}"
OUT_DIR="${OUT_DIR:-$ROOT_DIR/dist}"

PACKAGE_TOOL="${PACKAGE_TOOL:-}"
if [[ -z "$PACKAGE_TOOL" ]]; then
  if [[ -x "$TOOLS_DIR/package/package" ]]; then
    PACKAGE_TOOL="$TOOLS_DIR/package/package"
  elif command -v package >/dev/null 2>&1; then
    PACKAGE_TOOL="$(command -v package)"
  else
    echo "Error: Haiku 'package' tool not found (set PACKAGE_TOOL or HAIKU_BUILD)." >&2
    exit 1
  fi
fi

RC_TOOL="${RC_TOOL:-$TOOLS_DIR/rc/rc}"
XRES_TOOL="${XRES_TOOL:-$TOOLS_DIR/xres}"
RESATTR_TOOL="${RESATTR_TOOL:-$TOOLS_DIR/resattr/resattr}"
SETTYPE_TOOL="${SETTYPE_TOOL:-$TOOLS_DIR/settype}"

if [[ -d "$HAIKU_BUILD/objects/linux/lib" ]]; then
  export LD_LIBRARY_PATH="$HAIKU_BUILD/objects/linux/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi

for bin in "$CC_BIN" "$NC_BIN" "$LOCK_BIN" "$PRIVACY_BIN" "$CLI_BIN"; do
  if [[ ! -f "$bin" ]]; then
    echo "Error: missing binary $bin. Build first with:" >&2
    echo "  cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku" >&2
    exit 1
  fi
  if command -v readelf >/dev/null 2>&1; then
    RELOCS="$(readelf -rW "$bin")"
    if grep -Fq "R_X86_64_TPOFF" <<<"$RELOCS"; then
      echo "Error: $bin contains R_X86_64_TPOFF relocations unsupported by Haiku runtime_loader" >&2
      exit 1
    fi
  fi
done

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$STAGE_DIR/apps"
mkdir -p "$STAGE_DIR/preferences"
mkdir -p "$STAGE_DIR/bin"
mkdir -p "$STAGE_DIR/add-ons/RenkuShell"
mkdir -p "$STAGE_DIR/boot/post-install"
mkdir -p "$STAGE_DIR/boot/first-login"
mkdir -p "$STAGE_DIR/data/deskbar/menu/Applications"
mkdir -p "$STAGE_DIR/data/deskbar/menu/Preferences"
mkdir -p "$STAGE_DIR/data/renku-shell"
mkdir -p "$STAGE_DIR/data/licenses"
mkdir -p "$STAGE_DIR/data/locale/catalogs/application/x-vnd.RenkuOS-Shell"
mkdir -p "$OUT_DIR"

# 1. Stage Rust + GPUI binaries
cp "$CC_BIN" "$STAGE_DIR/apps/ControlCenter"
chmod 0755 "$STAGE_DIR/apps/ControlCenter"
cp "$NC_BIN" "$STAGE_DIR/apps/NotificationCenter"
chmod 0755 "$STAGE_DIR/apps/NotificationCenter"
cp "$LOCK_BIN" "$STAGE_DIR/apps/LockScreen"
chmod 0755 "$STAGE_DIR/apps/LockScreen"
cp "$PRIVACY_BIN" "$STAGE_DIR/preferences/Privacy"
chmod 0755 "$STAGE_DIR/preferences/Privacy"
cp "$CLI_BIN" "$STAGE_DIR/bin/renku-shell"
chmod 0755 "$STAGE_DIR/bin/renku-shell"
cp "$ROOT_DIR/packaging/renku-auto-update" "$STAGE_DIR/bin/renku-auto-update"
chmod 0755 "$STAGE_DIR/bin/renku-auto-update"
cp "$ROOT_DIR/packaging/renku-auto-update.launch" \
  "$STAGE_DIR/data/renku-shell/renku-auto-update.launch"
chmod 0644 "$STAGE_DIR/data/renku-shell/renku-auto-update.launch"

# 2. Cross-compile native Deskbar tray replicant add-on (`RenkuShellTray`)
INC="$SYSROOT/boot/system/develop/headers"
LIB_FLAGS=("-L$SYSROOT/boot/system/develop/lib")
if [[ -d "$SYSROOT/boot/system/lib" ]]; then
  LIB_FLAGS+=("-L$SYSROOT/boot/system/lib" "-Wl,-rpath-link,$SYSROOT/boot/system/lib")
fi
if [[ -d "/system/develop/lib" ]]; then
  LIB_FLAGS+=("-L/system/develop/lib")
fi
if [[ -d "/system/lib" ]]; then
  LIB_FLAGS+=("-L/system/lib" "-Wl,-rpath-link,/system/lib")
fi
"$CROSS_CXX" \
  --sysroot="$SYSROOT" \
  -shared -fPIC -O2 -Wall -Wextra -Werror -fno-exceptions -Wl,--no-undefined \
  -I"$INC" -I"$INC/os" -I"$INC/os/app" -I"$INC/os/interface" \
  -I"$INC/os/kernel" -I"$INC/os/net" -I"$INC/os/storage" -I"$INC/os/support" \
  "$ROOT_DIR/tray/RenkuShellTray.cpp" \
  "${LIB_FLAGS[@]}" \
  -lbe -lbnetapi -lnetwork -lroot \
  -o "$STAGE_DIR/add-ons/RenkuShell/RenkuShellTray"
chmod 0755 "$STAGE_DIR/add-ons/RenkuShell/RenkuShellTray"
if command -v readelf >/dev/null 2>&1; then
  TRAY_RELOCS="$(readelf -rW "$STAGE_DIR/add-ons/RenkuShell/RenkuShellTray")"
  if grep -Fq "R_X86_64_TPOFF" <<<"$TRAY_RELOCS"; then
    echo "Error: RenkuShellTray contains R_X86_64_TPOFF relocations unsupported by Haiku runtime_loader" >&2
    exit 1
  fi
fi
DYNSYM="$("$NM_TOOL" -D "$STAGE_DIR/add-ons/RenkuShell/RenkuShellTray")"
if ! grep -q "RenkuShellTrayView11Instantiate" <<<"$DYNSYM"; then
  echo "Error: RenkuShellTrayView::Instantiate is not exported in .dynsym!" >&2
  exit 1
fi
if ! grep -q "instantiate_deskbar_item" <<<"$DYNSYM"; then
  echo "Error: instantiate_deskbar_item is not exported in .dynsym!" >&2
  exit 1
fi
echo "[OK] Built Deskbar replicant add-on: RenkuShellTray (verified exported symbols)"

# 3. Embed native Haiku HVIF icons, app_signature, app_flags & BFS attributes
if ! command -v python3 >/dev/null 2>&1; then
  echo "Error: python3 is required to embed/verify Haiku ELF resources." >&2
  exit 1
fi

embed_rdef() {
  local target_bin="$1"
  local rdef_file="$2"
  local expected_sig="$3"
  local backend=""
  if [[ -x "$RC_TOOL" && -x "$XRES_TOOL" ]]; then
    local rsrc_tmp="$STAGE_DIR/$(basename "$target_bin").rsrc"
    "$RC_TOOL" -o "$rsrc_tmp" "$rdef_file"
    "$XRES_TOOL" -o "$target_bin" "$rsrc_tmp"
    if [[ -x "$RESATTR_TOOL" ]]; then
      "$RESATTR_TOOL" -O -o "$target_bin" "$rsrc_tmp"
    fi
    if [[ -x "$SETTYPE_TOOL" ]]; then
      "$SETTYPE_TOOL" -t application/x-vnd.Be-elfexecutable "$target_bin"
    fi
    rm -f "$rsrc_tmp"
    backend="rc+xres"
  else
    python3 "$ROOT_DIR/scripts/embed-rdef.py" --require-bfs-attrs "$target_bin" "$rdef_file"
    backend="embed-rdef.py"
  fi
  python3 "$ROOT_DIR/scripts/embed-rdef.py" --verify "$target_bin" "$expected_sig" "$rdef_file"
  echo "[OK] Embedded & verified $(basename "$target_bin") resources via ${backend} (${expected_sig})"
}

embed_rdef "$STAGE_DIR/apps/ControlCenter" \
  "$ROOT_DIR/packaging/RenkuControlCenter.rdef" \
  "application/x-vnd.RenkuOS-ControlCenter"
embed_rdef "$STAGE_DIR/apps/NotificationCenter" \
  "$ROOT_DIR/packaging/RenkuNotificationCenter.rdef" \
  "application/x-vnd.RenkuOS-NotificationCenter"
embed_rdef "$STAGE_DIR/apps/LockScreen" \
  "$ROOT_DIR/packaging/RenkuLockScreen.rdef" \
  "application/x-vnd.RenkuOS-LockScreen"
embed_rdef "$STAGE_DIR/preferences/Privacy" \
  "$ROOT_DIR/packaging/RenkuPrivacy.rdef" \
  "application/x-vnd.RenkuOS-Privacy"
embed_rdef "$STAGE_DIR/add-ons/RenkuShell/RenkuShellTray" \
  "$ROOT_DIR/packaging/RenkuShellTray.rdef" \
  "application/x-vnd.RenkuOS-ShellTray"

# 4. Deskbar menu entries, post-install / first-login hooks, license, and .catkeys locales
ln -sf "../../../../apps/ControlCenter" "$STAGE_DIR/data/deskbar/menu/Applications/Control Center"
ln -sf "../../../../apps/NotificationCenter" "$STAGE_DIR/data/deskbar/menu/Applications/Notification Center"
ln -sf "../../../../preferences/Privacy" "$STAGE_DIR/data/deskbar/menu/Preferences/Privacy"
cp "$ROOT_DIR/packaging/post-install/renku_shell_post_install.sh" \
  "$STAGE_DIR/boot/post-install/renku_shell_post_install.sh"
chmod 0755 "$STAGE_DIR/boot/post-install/renku_shell_post_install.sh"
ln -sf "../post-install/renku_shell_post_install.sh" \
  "$STAGE_DIR/boot/first-login/renku_shell_tray.sh"
cp "$ROOT_DIR/LICENSE" "$STAGE_DIR/data/licenses/MIT"
cp "$ROOT_DIR"/data/locale/catalogs/*.catkeys \
  "$STAGE_DIR/data/locale/catalogs/application/x-vnd.RenkuOS-Shell/"

# 5. Build .hpkg archive
sed "s/@VERSION@/$VERSION/g" "$ROOT_DIR/packaging/PackageInfo.in" > "$STAGE_DIR/.PackageInfo"

HPKG_PATH="$OUT_DIR/renku_shell-${VERSION}-1-x86_64.hpkg"
rm -f "$HPKG_PATH"
"$PACKAGE_TOOL" create -C "$STAGE_DIR" "$HPKG_PATH"
PKG_ATTRS="$("$PACKAGE_TOOL" list -a "$HPKG_PATH")"
for req_attr in "<BEOS:ICON" "<BEOS:APP_SIG" "<BEOS:TYPE"; do
  if ! grep -Fq "$req_attr" <<<"$PKG_ATTRS"; then
    echo "Error: $HPKG_PATH is missing required BFS attribute '$req_attr'!" >&2
    exit 1
  fi
done

if ! "$PACKAGE_TOOL" list -i "$HPKG_PATH" | grep -Fq "post-install script: boot/post-install/renku_shell_post_install.sh"; then
  echo "Error: $HPKG_PATH is missing post-install script metadata!" >&2
  exit 1
fi
PKG_PATHS="$("$PACKAGE_TOOL" list -p "$HPKG_PATH")"
for required in \
  "apps/LockScreen" \
  "preferences/Privacy" \
  "data/deskbar/menu/Preferences/Privacy" \
  "boot/post-install/renku_shell_post_install.sh" \
  "boot/first-login/renku_shell_tray.sh" \
  "bin/renku-auto-update" \
  "data/renku-shell/renku-auto-update.launch"; do
  if ! grep -Fxq "$required" <<<"$PKG_PATHS"; then
    echo "Error: $HPKG_PATH is missing required entry '$required'!" >&2
    exit 1
  fi
done

echo "[OK] Built package: $HPKG_PATH"
"$PACKAGE_TOOL" list "$HPKG_PATH"
