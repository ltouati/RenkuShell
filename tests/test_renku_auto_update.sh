#!/usr/bin/env bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Automated unit & security regression test suite for `packaging/renku-auto-update`.
# Uses isolated mock binaries (curl, pkgman, renku-shell, RenkuDeskbar,
# rsl-auto-update, ps, hey, notify) — zero network traffic or host mutation.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT_DIR/packaging/renku-auto-update"
LAUNCH_TEMPLATE="$ROOT_DIR/packaging/renku-auto-update.launch"

PASS=0
FAIL=0

fail() {
  echo "  [FAIL] $*" >&2
  FAIL=$((FAIL + 1))
}

pass() {
  echo "  [PASS] $*"
  PASS=$((PASS + 1))
}

assert_eq() {
  local got="$1" want="$2" msg="$3"
  if [[ "$got" == "$want" ]]; then
    pass "$msg"
  else
    fail "$msg (got='$got', want='$want')"
  fi
}

assert_contains() {
  local haystack="$1" needle="$2" msg="$3"
  if grep -Fq -- "$needle" <<<"$haystack"; then
    pass "$msg"
  else
    fail "$msg (missing '$needle' in output)"
  fi
}

assert_not_contains() {
  local haystack="$1" needle="$2" msg="$3"
  if ! grep -Fq -- "$needle" <<<"$haystack"; then
    pass "$msg"
  else
    fail "$msg (unexpected '$needle' found)"
  fi
}

if [[ ! -x "$SCRIPT" ]]; then
  echo "[FAIL] Script missing or not executable: $SCRIPT" >&2
  exit 1
fi
if [[ ! -f "$LAUNCH_TEMPLATE" ]]; then
  echo "[FAIL] Launch template missing: $LAUNCH_TEMPLATE" >&2
  exit 1
fi

bash -n "$SCRIPT" && pass "bash -n syntax check passes"

setup_sandbox() {
  local sb
  sb="$(mktemp -d)"
  mkdir -p "$sb/bin" "$sb/pkgs" "$sb/user_pkgs" "$sb/state" "$sb/launch" "$sb/server" "$sb/logs"

  # Security-enforcing mock curl: verifies --proto '=https', --tlsv1.2, --proto-redir '=https',
  # --max-redirs, --max-filesize, rejects Authorization headers on CLI argv, and rejects
  # stdin config (-K -) on release asset downloads.
  cat >"$sb/bin/curl" <<'MOCK_CURL'
#!/usr/bin/env bash
set -euo pipefail
SERVER_DIR="${MOCK_SERVER_DIR:?}"
LOG_FILE="${MOCK_LOG_DIR:?}/curl.log"

HAS_PROTO=0
HAS_TLS=0
HAS_REDIR_PROTO=0
HAS_MAX_REDIRS=0
MAX_FILESIZE=0
USED_STDIN_CFG=0
OUT_FILE=""
WRITE_OUT=""
URL=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --proto)
      [[ "${2:-}" == "=https" ]] && HAS_PROTO=1
      shift 2
      ;;
    --tlsv1.2)
      HAS_TLS=1
      shift
      ;;
    --proto-redir)
      [[ "${2:-}" == "=https" ]] && HAS_REDIR_PROTO=1
      shift 2
      ;;
    --max-redirs)
      HAS_MAX_REDIRS=1
      shift 2
      ;;
    --max-filesize)
      MAX_FILESIZE="${2:-0}"
      shift 2
      ;;
    -H)
      if [[ "${2:-}" == Authorization:* ]]; then
        echo "MOCK_CURL_ERROR: Authorization header must never be passed on CLI argv!" >&2
        exit 99
      fi
      shift 2
      ;;
    -K)
      [[ "${2:-}" == "-" ]] && USED_STDIN_CFG=1
      cat > "${MOCK_LOG_DIR}/curl_stdin.log"
      shift 2
      ;;
    -o) OUT_FILE="$2"; shift 2 ;;
    -w) WRITE_OUT="$2"; shift 2 ;;
    -I|-f|-s|-S|-L|-fsSL) shift ;;
    --connect-timeout|--max-time) shift 2 ;;
    --) shift; URL="${1:-}"; shift ;;
    http://*|https://*) URL="$1"; shift ;;
    *) shift ;;
  esac
done

if [[ "$HAS_PROTO" -ne 1 || "$HAS_TLS" -ne 1 || "$HAS_REDIR_PROTO" -ne 1 || "$HAS_MAX_REDIRS" -ne 1 || "$MAX_FILESIZE" -le 0 ]]; then
  echo "MOCK_CURL_ERROR: missing required TLS/redirect/size security flags" >&2
  exit 98
fi

printf '%s max=%s stdin_cfg=%s\n' "$URL" "$MAX_FILESIZE" "$USED_STDIN_CFG" >> "$LOG_FILE"

if [[ "$URL" =~ ^https://github\.com/([^/]+/[^/]+)/releases/latest$ ]]; then
  REPO="${BASH_REMATCH[1]}"
  KEY="${REPO//\//__}"
  if [[ -f "${SERVER_DIR}/redir_${KEY}" ]]; then
    if [[ "$WRITE_OUT" == *url_effective* ]]; then
      cat "${SERVER_DIR}/redir_${KEY}"
    fi
    exit 0
  fi
  TAG_FILE="${SERVER_DIR}/tag_${KEY}"
  [[ -f "$TAG_FILE" ]] || exit 22
  TAG="$(cat "$TAG_FILE")"
  if [[ "$WRITE_OUT" == *url_effective* ]]; then
    printf 'https://github.com/%s/releases/tag/%s' "$REPO" "$TAG"
  fi
  exit 0
fi

if [[ "$URL" =~ ^https://github\.com/([^/]+/[^/]+)/releases/download/([^/]+)/(.+)$ ]]; then
  if [[ "$USED_STDIN_CFG" -ne 0 ]]; then
    echo "MOCK_CURL_ERROR: auth stdin config must never be sent to asset downloads!" >&2
    exit 97
  fi
  REPO="${BASH_REMATCH[1]}"
  TAG="${BASH_REMATCH[2]}"
  ASSET="${BASH_REMATCH[3]}"
  if [[ "$ASSET" == *.sha256 && "$MAX_FILESIZE" -gt 65536 ]]; then
    echo "MOCK_CURL_ERROR: .sha256 download cap too large ($MAX_FILESIZE)" >&2
    exit 96
  fi
  KEY="${REPO//\//__}"
  SRC="${SERVER_DIR}/asset_${KEY}_${TAG}_${ASSET}"
  [[ -f "$SRC" ]] || exit 22
  cp "$SRC" "$OUT_FILE"
  exit 0
fi

exit 22
MOCK_CURL
  chmod 0755 "$sb/bin/curl"

  cat >"$sb/bin/pkgman" <<'MOCK_PKGMAN'
#!/usr/bin/env bash
set -euo pipefail
printf 'pkgman %s\n' "$*" >> "${MOCK_LOG_DIR:?}/pkgman.log"
if [[ "${MOCK_PKGMAN_FAIL:-0}" == "1" ]]; then
  exit 1
fi
for arg in "$@"; do
  if [[ "$arg" == *.hpkg && -f "$arg" ]]; then
    base="$(basename "$arg")"
    prefix="${base%%-[0-9]*}"
    rm -f "${RENKU_PKG_DIR:?}/${prefix}"-[0-9]*.hpkg
    cp "$arg" "${RENKU_PKG_DIR:?}/${base}"
  fi
done
MOCK_PKGMAN
  chmod 0755 "$sb/bin/pkgman"

  cat >"$sb/bin/renku-shell" <<'MOCK_SHELL'
#!/usr/bin/env bash
printf 'renku-shell %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
if [[ "${MOCK_TRAY_FAIL:-0}" == "1" ]]; then
  exit 1
fi
MOCK_SHELL
  chmod 0755 "$sb/bin/renku-shell"

  # Synchronous marker file prevents any background timing race in Test 3.
  cat >"$sb/bin/RenkuDeskbar" <<'MOCK_DESKBAR'
#!/usr/bin/env bash
printf 'RenkuDeskbar %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
touch "${MOCK_LOG_DIR:?}/deskbar_restarted"
MOCK_DESKBAR
  chmod 0755 "$sb/bin/RenkuDeskbar"

  cat >"$sb/bin/HaikuRemoteDesktop" <<'MOCK_RD'
#!/usr/bin/env bash
printf 'HaikuRemoteDesktop %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
touch "${MOCK_LOG_DIR:?}/rd_restarted"
MOCK_RD
  chmod 0755 "$sb/bin/HaikuRemoteDesktop"

  cat >"$sb/bin/rsl-auto-update" <<'MOCK_RSL'
#!/usr/bin/env bash
printf 'rsl-auto-update %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
MOCK_RSL
  chmod 0755 "$sb/bin/rsl-auto-update"

  cat >"$sb/bin/hey" <<'MOCK_HEY'
#!/usr/bin/env bash
printf 'hey %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
MOCK_HEY
  chmod 0755 "$sb/bin/hey"

  cat >"$sb/bin/launch_roster" <<'MOCK_LAUNCH_ROSTER'
#!/usr/bin/env bash
printf 'launch_roster %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
MOCK_LAUNCH_ROSTER
  chmod 0755 "$sb/bin/launch_roster"

  # Mirrors real Haiku src/bin/notify.cpp: rejects bare `--` as an unrecognized option!
  cat >"$sb/bin/notify" <<'MOCK_NOTIFY'
#!/usr/bin/env bash
for arg in "$@"; do
  if [[ "$arg" == "--" ]]; then
    echo "Unrecognized option --" >&2
    exit 1
  fi
done
printf 'notify %s\n' "$*" >> "${MOCK_LOG_DIR:?}/actions.log"
MOCK_NOTIFY
  chmod 0755 "$sb/bin/notify"

  cat >"$sb/bin/ps" <<'MOCK_PS'
#!/usr/bin/env bash
echo "Team                                                 Id #Threads Gid Uid"
if [[ -n "${MOCK_THREADS_COLLISION_NUM:-}" ]]; then
  echo "/boot/system/servers/app_server                      42 ${MOCK_THREADS_COLLISION_NUM} 0 0"
fi
if [[ "${MOCK_DESKBAR_RUNNING:-1}" == "1" ]]; then
  echo "/boot/system/apps/RenkuDeskbar                      210       15   0   0"
elif [[ "${MOCK_DESKBAR_RUNNING:-1}" == "2" ]]; then
  echo "/boot/system/bin/renku-deskbar                      210       15   0   0"
elif [[ "${MOCK_DESKBAR_RUNNING:-1}" == "arg_false_pos" ]]; then
  echo "/boot/system/bin/grep /RenkuDeskbar                 210        1   0   0"
fi
if [[ -n "${MOCK_UNRELATED_PID:-}" ]]; then
  echo "/boot/system/servers/sshd                   ${MOCK_UNRELATED_PID} 10 0 0"
fi
if [[ "${MOCK_REMOTE_DESKTOP_RUNNING:-0}" == "1" ]]; then
  echo "/boot/system/apps/HaikuRemoteDesktop/HaikuRemoteDesktop  250  8  0  0"
fi
MOCK_PS
  chmod 0755 "$sb/bin/ps"

  printf '%s\n' "$sb"
}

seed_release() {
  local sb="$1" repo="$2" tag="$3" pkg="$4" payload="$5" bad_sha="${6:-}"
  local key="${repo//\//__}"
  local ver="${tag#v}"
  local hpkg="${pkg}-${ver}-1-x86_64.hpkg"
  printf '%s\n' "$tag" > "$sb/server/tag_${key}"
  printf '%s' "$payload" > "$sb/server/asset_${key}_${tag}_${hpkg}"
  if [[ -n "$bad_sha" ]]; then
    printf '%b' "$bad_sha" > "$sb/server/asset_${key}_${tag}_${hpkg}.sha256"
  else
    local sha
    sha="$(sha256sum "$sb/server/asset_${key}_${tag}_${hpkg}" | awk '{print $1}')"
    printf '%s  %s\n' "$sha" "$hpkg" > "$sb/server/asset_${key}_${tag}_${hpkg}.sha256"
  fi
}

seed_all_releases() {
  local sb="$1"
  seed_release "$sb" "ltouati/RenkuDeskbar" "v0.1.20" "renku_deskbar" "deskbar-0.1.20"
  seed_release "$sb" "ltouati/RenkuShell" "v0.1.10" "renku_shell" "shell-0.1.10"
  seed_release "$sb" "ltouati/RenkuLockScreen" "v0.1.0" "renku_lockscreen" "lockscreen-0.1.0"
  seed_release "$sb" "ltouati/RenkuMissionControl" "v0.1.6" "renku_mission_control" "mc-0.1.6"
  seed_release "$sb" "ltouati/RenkuSpotLight" "v0.1.0" "renku_spotlight" "spot-0.1.0"
  seed_release "$sb" "ltouati/RenkuQuickLook" "v0.1.0" "renku_quicklook" "ql-0.1.0"
  seed_release "$sb" "ltouati/RenkuPreview" "v0.1.0" "renku_preview" "preview-0.1.0"
  seed_release "$sb" "ltouati/RenkuCast" "v0.1.0" "renku_cast" "cast-0.1.0"
  seed_release "$sb" "ltouati/RenkuCapture" "v0.1.0" "renku_capture" "capture-0.1.0"
  seed_release "$sb" "ltouati/RenkuConsole" "v0.1.0" "renku_console" "console-0.1.0"
  seed_release "$sb" "ltouati/RenkuNotes" "v0.1.1" "renku_notes" "notes-0.1.1"
  seed_release "$sb" "ltouati/RenkuAirPrint" "v0.1.0" "renku_airprint" "airprint-0.1.0"
  seed_release "$sb" "ltouati/RenkuMdns" "v0.1.0" "renku_mdns" "mdns-0.1.0"
  seed_release "$sb" "ltouati/RenkuDrop" "v0.1.0" "renku_drop" "drop-0.1.0"
  seed_release "$sb" "ltouati/RenkuPasswords" "v0.1.0" "renku_passwords" "passwords-0.1.0"
  seed_release "$sb" "ltouati/RenkuCalendar" "v0.1.0" "renku_calendar" "calendar-0.1.0"
  seed_release "$sb" "ltouati/RenkuClipboard" "v0.1.0" "renku_clipboard" "clipboard-0.1.0"
  seed_release "$sb" "ltouati/RenkuPrivacy" "v0.1.0" "renku_privacy" "privacy-0.1.0"
  seed_release "$sb" "ltouati/HaikuRemoteDesktop" "v1.0.4" "HaikuRemoteDesktop" "rd-1.0.4"
}

run_updater() {
  local sb="$1"
  shift
  env \
    PATH="$sb/bin:/usr/bin:/bin" \
    MOCK_SERVER_DIR="$sb/server" \
    MOCK_LOG_DIR="$sb/logs" \
    RENKU_UPDATE_STATE_DIR="$sb/state" \
    RENKU_PKG_DIR="$sb/pkgs" \
    RENKU_USER_PKG_DIR="$sb/user_pkgs" \
    RENKU_LAUNCH_DIR="$sb/launch" \
    RENKU_DESKBAR_BIN="$sb/bin/RenkuDeskbar" \
    RENKU_SHELL_BIN="$sb/bin/renku-shell" \
    RENKU_REMOTE_DESKTOP_BIN="$sb/bin/HaikuRemoteDesktop" \
    RENKU_RSL_UPDATER_BIN="$sb/bin/rsl-auto-update" \
    RENKU_RESTART_WAIT_SECS="0" \
    "$SCRIPT" "$@"
}

ALL_SANDBOXES=()
cleanup() {
  for d in ${ALL_SANDBOXES[@]+"${ALL_SANDBOXES[@]}"}; do
    rm -rf "$d" 2>/dev/null || true
  done
}
trap cleanup EXIT

echo "=== Test 1: --help ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
OUT="$(run_updater "$SB" --help)"
assert_contains "$OUT" "--check" "help lists --check"
assert_contains "$OUT" "--installed-only" "help lists --installed-only"
assert_contains "$OUT" "--with-rsl" "help lists --with-rsl"
assert_contains "$OUT" "--install-daemon" "help lists --install-daemon"

echo "=== Test 2: --check reports outdated packages with zero downloads/installs ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_deskbar-0.1.18-1-x86_64.hpkg"
touch "$SB/user_pkgs/renku_shell-0.1.10-1-x86_64.hpkg"
OUT="$(run_updater "$SB" --check)"
assert_contains "$OUT" "renku_deskbar" "check reports renku_deskbar"
assert_contains "$OUT" "RenkuShell (renku_shell) is up to date" "detects package installed in user packages dir"
if [[ ! -f "$SB/logs/pkgman.log" ]]; then
  pass "--check does not invoke pkgman"
else
  fail "--check unexpectedly invoked pkgman"
fi
if ! grep -q '/releases/download/' "$SB/logs/curl.log"; then
  pass "--check does not download any .hpkg"
else
  fail "--check unexpectedly downloaded release assets"
fi

echo "=== Test 3: Atomic batch upgrade + hey quits + Deskbar restart + tray ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_deskbar-0.1.18-1-x86_64.hpkg"
touch "$SB/pkgs/renku_shell-0.1.9-1-x86_64.hpkg"
touch "$SB/pkgs/renku_mission_control-0.1.5-1-x86_64.hpkg"
touch "$SB/pkgs/renku_spotlight-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_quicklook-0.0.9-1-x86_64.hpkg"
OUT="$(run_updater "$SB")"
# Wait briefly for background mock Deskbar marker to avoid any CI timing race
for _ in 1 2 3 4 5 6 7 8 9 10; do
  [[ -f "$SB/logs/deskbar_restarted" ]] && break
  sleep 0.05
done
PKGMAN_CALLS="$(wc -l < "$SB/logs/pkgman.log")"
assert_eq "$PKGMAN_CALLS" "1" "all 4 outdated packages installed in ONE atomic pkgman call"
PKGMAN_LINE="$(cat "$SB/logs/pkgman.log")"
assert_contains "$PKGMAN_LINE" "pkgman install -R -y -- " "uses pkgman install -R -y --"
assert_contains "$PKGMAN_LINE" "renku_deskbar-0.1.20-1-x86_64.hpkg" "installs renku_deskbar 0.1.20"
assert_contains "$PKGMAN_LINE" "renku_shell-0.1.10-1-x86_64.hpkg" "installs renku_shell 0.1.10"
assert_contains "$PKGMAN_LINE" "renku_mission_control-0.1.6-1-x86_64.hpkg" "installs renku_mission_control 0.1.6"
assert_contains "$PKGMAN_LINE" "renku_quicklook-0.1.0-1-x86_64.hpkg" "installs renku_quicklook 0.1.0"
assert_not_contains "$PKGMAN_LINE" "renku_spotlight" "skips up-to-date spotlight"
ACTIONS="$(cat "$SB/logs/actions.log")"
assert_contains "$ACTIONS" "hey application/x-vnd.RenkuOS-ControlCenter quit" "quits ControlCenter on shell update"
assert_contains "$ACTIONS" "hey application/x-vnd.RenkuOS-NotificationCenter quit" "quits NotificationCenter on shell update"
assert_contains "$ACTIONS" "hey application/x-vnd.RenkuOS-MissionControl quit" "quits MissionControl on mc update"
assert_contains "$ACTIONS" "hey application/x-vnd.RenkuOS-QuickLook quit" "quits QuickLook on quicklook update"
assert_not_contains "$ACTIONS" "hey application/x-vnd.RenkuOS-Spotlight quit" "does not quit unchanged Spotlight"
assert_contains "$ACTIONS" "RenkuDeskbar --replace" "restarts RenkuDeskbar when updated"
assert_contains "$ACTIONS" "renku-shell --install-tray" "re-registers RenkuShellTray"
assert_contains "$ACTIONS" "notify " "sends desktop notification"
assert_eq "$(cat "$SB/state/auto-update-deskbar.tag")" "v0.1.20" "records deskbar state tag"
assert_eq "$(cat "$SB/state/auto-update-shell.tag")" "v0.1.10" "records shell state tag"

echo "=== Test 4: Semver guard prevents downgrading newer local dev package unless --force ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_deskbar-0.1.20-1-x86_64.hpkg"
touch "$SB/pkgs/renku_shell-0.1.10-1-x86_64.hpkg"
touch "$SB/pkgs/renku_lockscreen-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_mission_control-0.1.6-1-x86_64.hpkg"
touch "$SB/pkgs/renku_spotlight-0.1.99-1-x86_64.hpkg"
touch "$SB/pkgs/renku_quicklook-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_preview-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_cast-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_capture-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_console-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_notes-0.1.1-1-x86_64.hpkg"
touch "$SB/pkgs/renku_airprint-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_mdns-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_drop-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_passwords-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_calendar-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_clipboard-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/renku_privacy-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/haikuremotedesktop-1.0.4-1-x86_64.hpkg"
OUT="$(run_updater "$SB")"
assert_contains "$OUT" "ahead" "reports newer local renku_spotlight as ahead"
if [[ ! -f "$SB/logs/pkgman.log" ]]; then
  pass "does not downgrade newer local package without --force"
else
  fail "unexpectedly downgraded newer local package"
fi
run_updater "$SB" --only spotlight --force --no-restart >/dev/null
assert_contains "$(cat "$SB/logs/pkgman.log")" "renku_spotlight-0.1.0-1-x86_64.hpkg" "--force installs spotlight"

echo "=== Test 5: Classic Deskbar & argv false-positive protection + symlink launch detection ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_shell-0.1.9-1-x86_64.hpkg"
MOCK_DESKBAR_RUNNING=arg_false_pos run_updater "$SB" --only shell >/dev/null
ACTIONS="$(cat "$SB/logs/actions.log")"
assert_not_contains "$ACTIONS" "RenkuDeskbar --replace" "ignores /RenkuDeskbar appearing only in another process args"
assert_contains "$ACTIONS" "renku-shell --install-tray" "still re-registers RenkuShellTray for classic Deskbar"

SB2="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB2")
seed_all_releases "$SB2"
touch "$SB2/pkgs/renku_deskbar-0.1.18-1-x86_64.hpkg"
MOCK_DESKBAR_RUNNING=2 run_updater "$SB2" --only deskbar >/dev/null
for _ in 1 2 3 4 5 6 7 8 9 10; do
  [[ -f "$SB2/logs/deskbar_restarted" ]] && break
  sleep 0.05
done
assert_contains "$(cat "$SB2/logs/actions.log")" "RenkuDeskbar --replace" "detects renku-deskbar symlink argv[0]"

echo "=== Test 6: --no-restart and --installed-only ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_deskbar-0.1.18-1-x86_64.hpkg"
OUT="$(run_updater "$SB" --installed-only --no-restart)"
PKGMAN_LINE="$(cat "$SB/logs/pkgman.log")"
assert_contains "$PKGMAN_LINE" "renku_deskbar-0.1.20" "--installed-only updates installed deskbar"
assert_not_contains "$PKGMAN_LINE" "renku_quicklook" "--installed-only skips uninstalled quicklook"
ACTIONS="$(cat "$SB/logs/actions.log" 2>/dev/null || true)"
assert_not_contains "$ACTIONS" "RenkuDeskbar --replace" "--no-restart skips RenkuDeskbar restart"

echo "=== Test 7: SHA-256 mismatch, dot-spoofing rejected, CRLF checksum accepted ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_release "$SB" "ltouati/RenkuDeskbar" "v0.1.20" "renku_deskbar" "tampered-payload" \
  "0000000000000000000000000000000000000000000000000000000000000000  renku_deskbar-0.1.20-1-x86_64.hpkg\n"
GOOD_SHA="$(printf '%s' 'shell-payload' | sha256sum | awk '{print $1}')"
seed_release "$SB" "ltouati/RenkuShell" "v0.1.10" "renku_shell" "shell-payload" \
  "${GOOD_SHA}  renku_shell-0X1X10-1-x86_64.hpkg\n"
if run_updater "$SB" --only deskbar,shell >/dev/null 2>&1; then
  fail "expected non-zero exit on checksum/filename mismatch"
else
  pass "rejects SHA-256 mismatch and dot-spoofed checksum filename"
fi
if [[ ! -f "$SB/logs/pkgman.log" ]]; then
  pass "refuses to call pkgman on unverified packages"
else
  fail "called pkgman despite checksum failure"
fi
# CRLF valid checksum should succeed
QL_SHA="$(printf '%s' 'ql-crlf' | sha256sum | awk '{print $1}')"
seed_release "$SB" "ltouati/RenkuQuickLook" "v0.1.0" "renku_quicklook" "ql-crlf" \
  "${QL_SHA}  *renku_quicklook-0.1.0-1-x86_64.hpkg\r\n"
run_updater "$SB" --only quicklook --no-restart >/dev/null
assert_contains "$(cat "$SB/logs/pkgman.log")" "renku_quicklook-0.1.0-1-x86_64.hpkg" "accepts valid CRLF *filename checksum"

echo "=== Test 8: Malicious tag, repo path traversal, and cross-origin redirect rejected ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
printf '%s\n' '../evil;id' > "$SB/server/tag_ltouati__RenkuDeskbar"
if run_updater "$SB" --only deskbar >/dev/null 2>&1; then
  fail "expected non-zero exit on invalid tag"
else
  pass "rejects malicious release tag before download"
fi
if ! grep -q '/releases/download/' "$SB/logs/curl.log"; then
  pass "no download attempted for invalid tag"
else
  fail "attempted download for invalid tag"
fi
if RENKU_DESKBAR_REPO="../attacker" run_updater "$SB" --only deskbar --check >/dev/null 2>&1; then
  fail "expected rejection of path-traversal repo slug"
else
  pass "rejects path-traversal repo slug '../attacker'"
fi
printf 'https://evil.example/ltouati/RenkuShell/releases/tag/v0.1.10' > "$SB/server/redir_ltouati__RenkuShell"
if run_updater "$SB" --only shell --check >/dev/null 2>&1; then
  fail "expected rejection of non-GitHub redirect origin"
else
  pass "rejects non-GitHub redirect target"
fi

echo "=== Test 9: GITHUB_TOKEN never passed in argv, never sent on asset downloads, CRLF rejected ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
GITHUB_TOKEN="ghp_ValidToken_1234.56" run_updater "$SB" --only quicklook --no-restart >/dev/null
assert_contains "$(cat "$SB/logs/curl_stdin.log")" "Authorization: Bearer ghp_ValidToken_1234.56" "passes GITHUB_TOKEN via stdin config on metadata call"
assert_contains "$(grep '/releases/download/' "$SB/logs/curl.log" | head -n 1)" "stdin_cfg=0" "never sends auth config to asset download"
if GITHUB_TOKEN=$'bad\r\nX-Evil: 1' run_updater "$SB" --only quicklook --check >/dev/null 2>&1; then
  fail "expected rejection of CRLF GITHUB_TOKEN"
else
  pass "rejects malformed/CRLF GITHUB_TOKEN"
fi

echo "=== Test 10: --with-rsl forwards flags & tray failure logs warning ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
run_updater "$SB" --check --with-rsl --quiet >/dev/null
assert_contains "$(cat "$SB/logs/actions.log")" "rsl-auto-update --check --quiet" "--with-rsl delegates with forwarded flags"
touch "$SB/pkgs/renku_shell-0.1.9-1-x86_64.hpkg"
OUT="$(MOCK_DESKBAR_RUNNING=0 MOCK_TRAY_FAIL=1 run_updater "$SB" --only shell)"
assert_contains "$OUT" "WARN: failed to re-register RenkuShellTray" "logs warning when tray registration fails"

echo "=== Test 11: --install-daemon / --uninstall-daemon, octal interval, symlink refusal ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
if run_updater "$SB" --install-daemon 10 >/dev/null 2>&1; then
  fail "expected rejection of interval < 60s"
else
  pass "rejects daemon interval < 60s"
fi
run_updater "$SB" --install-daemon 0900 >/dev/null
LAUNCH_FILE="$SB/launch/renku-auto-update"
assert_contains "$(cat "$LAUNCH_FILE")" "service x-vnd.RenkuOS-AutoUpdate" "writes launch_daemon service"
assert_contains "$(cat "$LAUNCH_FILE")" "--daemon 900 --quiet" "parses leading-zero interval 0900 as base-10 900"
run_updater "$SB" --uninstall-daemon >/dev/null
if [[ ! -e "$LAUNCH_FILE" ]]; then
  pass "--uninstall-daemon removes launch file"
else
  fail "--uninstall-daemon left launch file behind"
fi
touch "$SB/victim"
ln -s "$SB/victim" "$LAUNCH_FILE"
if run_updater "$SB" --install-daemon 900 >/dev/null 2>&1; then
  fail "expected refusal when launch file is a symlink"
else
  pass "refuses to clobber symlink launch file"
fi
assert_eq "$(cat "$SB/victim")" "" "symlink target untouched"

echo "=== Test 12: pkgman failure rollback safety & unknown --only component ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_deskbar-0.1.18-1-x86_64.hpkg"
if MOCK_PKGMAN_FAIL=1 run_updater "$SB" --only deskbar >/dev/null 2>&1; then
  fail "expected non-zero exit when pkgman fails"
else
  pass "propagates pkgman failure"
fi
if [[ ! -f "$SB/state/auto-update-deskbar.tag" && ! -f "$SB/logs/actions.log" ]]; then
  pass "leaves state tags unchanged and does not restart Deskbar on pkgman failure"
else
  fail "mutated state or restarted Deskbar despite pkgman failure"
fi
if run_updater "$SB" --only bogus >/dev/null 2>&1; then
  fail "expected rejection of unknown component"
else
  pass "rejects unknown --only component"
fi

echo "=== Test 13: Lock mutual exclusion, stale dead PID, PID-0 & reboot PID-reuse recovery ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
mkdir -p "$SB/state/auto-update.lock"
printf '%s\n' "$$" > "$SB/state/auto-update.lock/pid"
OUT="$(run_updater "$SB" --check)"
assert_contains "$OUT" "already running" "skips cleanly when live PID holds lock"
# Reaped subshell PID (guaranteed dead)
(exit 0) & DEAD_PID=$!; wait "$DEAD_PID"
printf '%s\n' "$DEAD_PID" > "$SB/state/auto-update.lock/pid"
OUT="$(run_updater "$SB" --check)"
assert_contains "$OUT" "renku_deskbar" "recovers stale lock from reaped dead PID"
# PID 0 must be treated as stale (never kill -0 0 deadlock)
mkdir -p "$SB/state/auto-update.lock"
printf '0\n' > "$SB/state/auto-update.lock/pid"
OUT="$(run_updater "$SB" --check)"
assert_contains "$OUT" "renku_deskbar" "recovers invalid PID 0 lock without deadlock"
# Reboot PID reuse: live PID belonging to unrelated /boot/system/servers/sshd (contains 'sh' substring!)
mkdir -p "$SB/state/auto-update.lock"
printf '%s\n' "$$" > "$SB/state/auto-update.lock/pid"
OUT="$(MOCK_UNRELATED_PID="$$" run_updater "$SB" --check)"
assert_contains "$OUT" "renku_deskbar" "recovers lock when PID was reused by unrelated sshd process after reboot"
# Thread-count collision: unrelated app_server has #Threads == live lock PID (must NOT steal live lock!)
mkdir -p "$SB/state/auto-update.lock"
printf '%s\n' "$$" > "$SB/state/auto-update.lock/pid"
OUT="$(MOCK_THREADS_COLLISION_NUM="$$" run_updater "$SB" --check)"
assert_contains "$OUT" "already running" "does not steal live lock when another team has #Threads equal to lock PID"

echo "=== Test 14: SIGTERM promptly terminates daemon and cleans lock ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
run_updater "$SB" --daemon 600 --quiet >/dev/null 2>&1 &
DPID=$!
sleep 0.3
kill -TERM "$DPID" 2>/dev/null || true
WAIT_RC=0
wait "$DPID" || WAIT_RC=$?
if [[ "$WAIT_RC" -eq 143 || "$WAIT_RC" -eq 15 ]]; then
  pass "daemon exits promptly on SIGTERM (rc=$WAIT_RC)"
else
  fail "daemon did not exit cleanly on SIGTERM (rc=$WAIT_RC)"
fi
if [[ ! -d "$SB/state/auto-update.lock" ]]; then
  pass "SIGTERM cleanup leaves no stale lock dir"
else
  fail "SIGTERM left stale lock dir behind"
fi

echo "=== Test 15: New desktop & service components (notes, airprint, mdns, drop, passwords, calendar, clipboard, privacy, remote-desktop) ==="
SB="$(setup_sandbox)"; ALL_SANDBOXES+=("$SB")
seed_all_releases "$SB"
touch "$SB/pkgs/renku_notes-0.1.0-1-x86_64.hpkg"
touch "$SB/pkgs/haikuremotedesktop-1.0.3-1-x86_64.hpkg"
OUT="$(MOCK_REMOTE_DESKTOP_RUNNING=1 run_updater "$SB" --only notes,airprint,mdns,drop,passwords,calendar,clipboard,privacy,remote-desktop)"
for _ in 1 2 3 4 5 6 7 8 9 10; do
  [[ -f "$SB/logs/rd_restarted" ]] && break
  sleep 0.05
done
PKGMAN_LINE="$(cat "$SB/logs/pkgman.log")"
assert_contains "$PKGMAN_LINE" "renku_notes-0.1.1-1-x86_64.hpkg" "upgrades renku_notes to 0.1.1"
assert_contains "$PKGMAN_LINE" "renku_airprint-0.1.0-1-x86_64.hpkg" "installs renku_airprint 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_mdns-0.1.0-1-x86_64.hpkg" "installs renku_mdns 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_drop-0.1.0-1-x86_64.hpkg" "installs renku_drop 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_passwords-0.1.0-1-x86_64.hpkg" "installs renku_passwords 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_calendar-0.1.0-1-x86_64.hpkg" "installs renku_calendar 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_clipboard-0.1.0-1-x86_64.hpkg" "installs renku_clipboard 0.1.0"
assert_contains "$PKGMAN_LINE" "renku_privacy-0.1.0-1-x86_64.hpkg" "installs renku_privacy 0.1.0"
assert_contains "$PKGMAN_LINE" "HaikuRemoteDesktop-1.0.4-1-x86_64.hpkg" "upgrades lowercase haikuremotedesktop 1.0.3 to HaikuRemoteDesktop 1.0.4"
assert_eq "$(cat "$SB/state/auto-update-notes.tag")" "v0.1.1" "records notes state tag"
assert_eq "$(cat "$SB/state/auto-update-airprint.tag")" "v0.1.0" "records airprint state tag"
assert_eq "$(cat "$SB/state/auto-update-mdns.tag")" "v0.1.0" "records mdns state tag"
assert_eq "$(cat "$SB/state/auto-update-drop.tag")" "v0.1.0" "records drop state tag"
assert_eq "$(cat "$SB/state/auto-update-passwords.tag")" "v0.1.0" "records passwords state tag"
assert_eq "$(cat "$SB/state/auto-update-calendar.tag")" "v0.1.0" "records calendar state tag"
assert_eq "$(cat "$SB/state/auto-update-clipboard.tag")" "v0.1.0" "records clipboard state tag"
assert_eq "$(cat "$SB/state/auto-update-privacy.tag")" "v0.1.0" "records privacy state tag"
assert_eq "$(cat "$SB/state/auto-update-remote-desktop.tag")" "v1.0.4" "records remote-desktop state tag"
ACTIONS="$(cat "$SB/logs/actions.log")"
assert_contains "$ACTIONS" "launch_roster restart renku_mdnsd" "restarts renku_mdnsd service on mdns update"
assert_contains "$ACTIONS" "launch_roster restart renku_airprintd" "restarts renku_airprintd service on airprint update"
assert_contains "$ACTIONS" "launch_roster restart x-vnd.RenkuOS-privacy_server" "restarts x-vnd.RenkuOS-privacy_server service on privacy update"
assert_contains "$ACTIONS" "hey application/x-vnd.Haiku-ScreenCaster quit" "quits running Remote Desktop server on update"
assert_contains "$ACTIONS" "HaikuRemoteDesktop " "relaunches Remote Desktop server when it was running"
BOGUS_ERR="$(run_updater "$SB" --only bogus 2>&1 || true)"
assert_contains "$BOGUS_ERR" "notes" "unknown component error lists notes"
assert_contains "$BOGUS_ERR" "airprint" "unknown component error lists airprint"
assert_contains "$BOGUS_ERR" "mdns" "unknown component error lists mdns"
assert_contains "$BOGUS_ERR" "drop" "unknown component error lists drop"
assert_contains "$BOGUS_ERR" "passwords" "unknown component error lists passwords"
assert_contains "$BOGUS_ERR" "calendar" "unknown component error lists calendar"
assert_contains "$BOGUS_ERR" "clipboard" "unknown component error lists clipboard"
assert_contains "$BOGUS_ERR" "privacy" "unknown component error lists privacy"
assert_contains "$BOGUS_ERR" "remote-desktop" "unknown component error lists remote-desktop"

echo ""
echo "Summary: ${PASS} passed, ${FAIL} failed"
[[ "$FAIL" -eq 0 ]]
