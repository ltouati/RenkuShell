#!/bin/bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Deep QEMU E2E test suite for RenkuShell (ControlCenter, NotificationCenter,
# RenkuShellTray replicant, SDK plugins, notification_server & renku-auto-update)
# with per-case ✓/✗ reporting.

set -euo pipefail

SC_FILE="/boot/home/config/settings/shortcuts_settings"
CC_PLUG_DIR="/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter"
TODAY_PLUG_DIR="/boot/home/config/non-packaged/add-ons/RenkuShell/Today"
NOTIF_PLUG_DIR="/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications"
NOTIF_RULE_DIR="/boot/home/config/settings/RenkuShell/notifications.d"

case_binaries_sdk_and_shortcuts() {
  test -x /boot/system/apps/ControlCenter
  test -x /boot/system/apps/NotificationCenter
  test -x /boot/system/bin/renku-shell
  test -x /boot/system/bin/renku-auto-update
  test -f /boot/system/add-ons/RenkuShell/RenkuShellTray
  bash -n /boot/system/bin/renku-auto-update

  SDK_OUT="$(/boot/system/bin/renku-shell --sdk-dirs)"
  echo "$SDK_OUT" | grep -q "ControlCenter"
  echo "$SDK_OUT" | grep -q "Today"
  echo "$SDK_OUT" | grep -q "notifications.d"

  /boot/system/bin/renku-shell --install-shortcuts
  test -s "$SC_FILE"
  grep -qa "ControlCenter" "$SC_FILE"
  grep -qa "NotificationCenter" "$SC_FILE"

  # Security: untrusted tray path MUST be rejected
  ! /boot/system/bin/renku-shell --install-tray /tmp/evil_tray 2>/dev/null
}

case_deskbar_tray_replicant_lifecycle() {
  /boot/system/bin/renku-shell --remove-tray >/dev/null 2>&1 || true
  /boot/system/bin/renku-shell --install-tray
  # Idempotent second install succeeds cleanly
  /boot/system/bin/renku-shell --install-tray
}

case_live_notification_server_and_rules() {
  mkdir -p "$NOTIF_RULE_DIR"
  cat > "$NOTIF_RULE_DIR/e2e_rule.json" <<'EOF'
{"match_group":"E2EMail","badge":"VIP","pinned":true}
EOF
  /boot/system/bin/renku-shell --test-notification "E2EBuild" "Build Passed" "Kernel compiled cleanly"
  /boot/system/bin/renku-shell --test-notification "E2EBuild" "Tests Passed" "42/42 unit tests green"
  /boot/system/bin/renku-shell --test-notification "E2EMail" "Urgent Release" "Ready for QA"
  sleep 1
  # Open NotificationCenter WITHOUT --preview-sample to verify real notification_server delivery
  /boot/system/apps/NotificationCenter --keep-open < /dev/null > /tmp/nc_live.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/NotificationCenter" 15
  sleep 2.5
  e2e_screenshot notification_center_live
  kill -0 "$PID"
  e2e_kill_app "apps/NotificationCenter"
  wait "$PID" 2>/dev/null || true
  rm -f "$NOTIF_RULE_DIR/e2e_rule.json"
}

case_sdk_control_center_and_today_plugins() {
  mkdir -p "$CC_PLUG_DIR" "$TODAY_PLUG_DIR"
  rm -f /tmp/e2e_cc_rendered /tmp/e2e_today_rendered
  cat > "$CC_PLUG_DIR/e2e_cc_widget" <<'EOF'
#!/bin/sh
if [ "$1" = "--render" ]; then
  touch /tmp/e2e_cc_rendered
  printf '{"id":"e2e-cc","title":"E2E Widget","subtitle":"Active","active":true,"kind":"toggle"}\n'
fi
EOF
  cat > "$TODAY_PLUG_DIR/e2e_today_widget" <<'EOF'
#!/bin/sh
if [ "$1" = "--render" ]; then
  touch /tmp/e2e_today_rendered
  printf '{"id":"e2e-today","title":"E2E Today","subtitle":"All systems nominal","lines":["QEMU CI OK"]}\n'
fi
EOF
  chmod 0755 "$CC_PLUG_DIR/e2e_cc_widget" "$TODAY_PLUG_DIR/e2e_today_widget"

  LIST_OUT="$(/boot/system/bin/renku-shell --list-plugins)"
  echo "$LIST_OUT"
  echo "$LIST_OUT" | grep -q "e2e_cc_widget"
  echo "$LIST_OUT" | grep -q "e2e_today_widget"

  /boot/system/apps/ControlCenter --keep-open < /dev/null > /tmp/cc_plug.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/ControlCenter" 15
  sleep 2.5
  test -f /tmp/e2e_cc_rendered
  e2e_screenshot control_center_with_plugin
  kill -0 "$PID"
  e2e_kill_app "apps/ControlCenter"
  wait "$PID" 2>/dev/null || true

  /boot/system/apps/NotificationCenter --keep-open < /dev/null > /tmp/nc_plug.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/NotificationCenter" 15
  sleep 2.5
  test -f /tmp/e2e_today_rendered
  e2e_screenshot notification_center_today_plugin
  kill -0 "$PID"
  e2e_kill_app "apps/NotificationCenter"
  wait "$PID" 2>/dev/null || true

  rm -f "$CC_PLUG_DIR/e2e_cc_widget" "$TODAY_PLUG_DIR/e2e_today_widget" /tmp/e2e_cc_rendered /tmp/e2e_today_rendered
}

case_sdk_notification_customizer_plugin() {
  mkdir -p "$NOTIF_PLUG_DIR"
  rm -f /tmp/e2e_notif_customizer_ran
  cat > "$NOTIF_PLUG_DIR/e2e_notif_customizer" <<'EOF'
#!/bin/sh
if [ "$1" = "--customize" ]; then
  touch /tmp/e2e_notif_customizer_ran
  awk '
  BEGIN { RS="\\},\\{"; first=1; printf "["; }
  {
    rec = $0;
    id = "";
    if (match(rec, /"id":[0-9-]+/)) {
      id = substr(rec, RSTART + 5, RLENGTH - 5);
    }
    if (id == "") next;
    if (rec ~ /"group":"E2ECustom"/) {
      if (!first) printf ",";
      first = 0;
      printf "{\"id\":%s,\"accent\":\"#2d9f68\",\"badge\":\"E2E\",\"icon\":\"terminal\",\"pinned\":true,\"actions\":[{\"id\":\"ack\",\"label\":\"Acknowledge\",\"dismiss\":true}]}", id;
    }
  }
  END { printf "]\n"; }
  '
elif [ "$1" = "--action" ]; then
  printf '{"dismiss":true}\n'
fi
EOF
  chmod 0755 "$NOTIF_PLUG_DIR/e2e_notif_customizer"

  LIST_OUT="$(/boot/system/bin/renku-shell --list-plugins)"
  echo "$LIST_OUT" | grep -q "e2e_notif_customizer"

  /boot/system/bin/renku-shell --test-notification "E2ECustom" "Customizer Check" "Verifying custom badge and action rendering"
  sleep 1
  /boot/system/apps/NotificationCenter --keep-open < /dev/null > /tmp/nc_cust.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/NotificationCenter" 15
  sleep 2.5
  test -f /tmp/e2e_notif_customizer_ran
  e2e_screenshot notification_center_customizer
  kill -0 "$PID"
  e2e_kill_app "apps/NotificationCenter"
  wait "$PID" 2>/dev/null || true

  rm -f "$NOTIF_PLUG_DIR/e2e_notif_customizer" /tmp/e2e_notif_customizer_ran
}

case_mutual_exclusion_and_toggle() {
  /boot/system/apps/ControlCenter --keep-open < /dev/null > /tmp/cc_mx.log 2>&1 &
  CC_PID=$!
  e2e_wait_proc "apps/ControlCenter" 15
  sleep 1.5

  # Launching NotificationCenter must auto-dismiss ControlCenter
  /boot/system/apps/NotificationCenter --keep-open --preview-sample < /dev/null > /tmp/nc_mx.log 2>&1 &
  NC_PID=$!
  e2e_wait_proc "apps/NotificationCenter" 15
  DISMISSED=0
  for _ in $(seq 1 25); do
    if ! kill -0 "$CC_PID" 2>/dev/null; then
      DISMISSED=1
      break
    fi
    sleep 0.2
  done
  test "$DISMISSED" -eq 1
  wait "$CC_PID" 2>/dev/null || true

  # Launching NotificationCenter again toggles it closed cleanly
  /boot/system/apps/NotificationCenter >/dev/null 2>&1 || true
  TOGGLED=0
  for _ in $(seq 1 25); do
    if ! kill -0 "$NC_PID" 2>/dev/null; then
      TOGGLED=1
      break
    fi
    sleep 0.2
  done
  test "$TOGGLED" -eq 1
  wait "$NC_PID" 2>/dev/null || true
}

case_subpanes_and_appearance() {
  for pane in display sound dnd customize wifi battery bluetooth; do
    /boot/system/apps/ControlCenter --keep-open "--pane=${pane}" < /dev/null > "/tmp/cc_${pane}.log" 2>&1 &
    PID=$!
    e2e_wait_proc "apps/ControlCenter" 15
    sleep 1.8
    kill -0 "$PID"
    case "$pane" in
      display|dnd|customize|bluetooth) e2e_screenshot "control_center_${pane}" ;;
    esac
    e2e_kill_app "apps/ControlCenter"
    wait "$PID" 2>/dev/null || true
  done

  /boot/system/bin/renku-shell --appearance dark
  /boot/system/apps/ControlCenter --keep-open < /dev/null > /tmp/cc_dark.log 2>&1 &
  PID=$!
  e2e_wait_proc "apps/ControlCenter" 15
  sleep 2
  e2e_screenshot control_center_dark
  kill -0 "$PID"
  e2e_kill_app "apps/ControlCenter"
  wait "$PID" 2>/dev/null || true

  /boot/system/bin/renku-shell --appearance auto
  /boot/system/bin/renku-shell --appearance light

  # Exercise CLI launcher flags cleanly without leaving processes running
  /boot/system/bin/renku-shell --control-center
  sleep 1
  e2e_kill_app "apps/ControlCenter" >/dev/null 2>&1 || true

  /boot/system/bin/renku-shell --notification-center
  sleep 1
  e2e_kill_app "apps/NotificationCenter" >/dev/null 2>&1 || true
}

case_auto_update_daemon_lifecycle() {
  /boot/system/bin/renku-auto-update --help >/dev/null
  TMP_LAUNCH="/tmp/e2e_shell_launch"
  TMP_STATE="/tmp/e2e_shell_upd"
  rm -rf "$TMP_LAUNCH" "$TMP_STATE"
  RENKU_LAUNCH_DIR="$TMP_LAUNCH" RENKU_UPDATE_STATE_DIR="$TMP_STATE" \
    /boot/system/bin/renku-auto-update --install-daemon 300
  test -f "$TMP_LAUNCH/renku-auto-update"
  grep -q "300" "$TMP_LAUNCH/renku-auto-update"
  RENKU_LAUNCH_DIR="$TMP_LAUNCH" RENKU_UPDATE_STATE_DIR="$TMP_STATE" \
    /boot/system/bin/renku-auto-update --uninstall-daemon
  test ! -f "$TMP_LAUNCH/renku-auto-update"
  rm -rf "$TMP_LAUNCH" "$TMP_STATE"
}

case_privacy_preferences_and_policy_cli() {
  test -x /boot/system/preferences/Privacy
  test -L /boot/system/data/deskbar/menu/Preferences/Privacy

  TMP_POL_DIR="$(mktemp -d /tmp/e2e_privacy.XXXXXX)"
  chmod 0755 "$TMP_POL_DIR"
  TMP_POL="$TMP_POL_DIR/screen_capture_policy.json"

  # Default seeded list includes Cast, Capture, HaikuRemoteDesktop
  LIST0="$(/boot/system/bin/renku-shell --privacy-list "$TMP_POL")"
  echo "$LIST0" | grep -q "allowed	/boot/system/apps/Cast"
  echo "$LIST0" | grep -q "allowed	/boot/system/apps/Capture"

  # Security: untrusted app path MUST be rejected
  ! /boot/system/bin/renku-shell --privacy-allow /tmp/evil_recorder "$TMP_POL" 2>/dev/null

  # Security: saving directly in world-writable /tmp MUST be rejected (never chmod /tmp)
  ! /boot/system/bin/renku-shell --privacy-allow /boot/system/apps/Cast /tmp/e2e_bad_policy.json 2>/dev/null

  # Revoke Cast, allow a custom app, verify persistence, then remove it
  /boot/system/bin/renku-shell --privacy-revoke /boot/system/apps/Cast "$TMP_POL"
  /boot/system/bin/renku-shell --privacy-allow /boot/system/non-packaged/apps/TestRecorder "$TMP_POL"
  LIST1="$(/boot/system/bin/renku-shell --privacy-list "$TMP_POL")"
  echo "$LIST1" | grep -q "denied	/boot/system/apps/Cast"
  echo "$LIST1" | grep -q "allowed	/boot/system/non-packaged/apps/TestRecorder"
  /boot/system/bin/renku-shell --privacy-remove /boot/system/non-packaged/apps/TestRecorder "$TMP_POL"
  ! /boot/system/bin/renku-shell --privacy-list "$TMP_POL" | grep -q "TestRecorder"

  # Verify Privacy SDK plugin discovery & live sidebar rendering
  PRIV_PLUG_DIR="/boot/home/config/non-packaged/add-ons/RenkuShell/Privacy"
  mkdir -p "$PRIV_PLUG_DIR"
  cat > "$PRIV_PLUG_DIR/e2e_mic" <<'EOF'
#!/bin/sh
printf '{"id":"e2e-mic","title":"Microphone","description":"Choose which apps can record audio.","icon":"speaker","order":20,"entries":[{"path":"/boot/system/apps/SoundRecorder","allowed":true}],"recent_denied":[]}\n'
EOF
  chmod 0755 "$PRIV_PLUG_DIR/e2e_mic"
  /boot/system/bin/renku-shell --sdk-dirs | grep -q "Privacy"
  /boot/system/bin/renku-shell --list-plugins | grep -q "e2e-mic"

  # Launch Privacy preference pane in Light, Dark, and French locales with demo live state
  rm -f "$TMP_POL"
  /boot/system/preferences/Privacy --demo-state --policy "$TMP_POL" < /dev/null > /tmp/privacy_light.log 2>&1 &
  PID=$!
  e2e_wait_proc "preferences/Privacy" 15
  sleep 2.2
  e2e_screenshot privacy_preferences_light
  kill -0 "$PID"
  e2e_kill_app "preferences/Privacy"
  wait "$PID" 2>/dev/null || true

  /boot/system/bin/renku-shell --appearance dark
  /boot/system/preferences/Privacy --demo-state --policy "$TMP_POL" < /dev/null > /tmp/privacy_dark.log 2>&1 &
  PID=$!
  e2e_wait_proc "preferences/Privacy" 15
  sleep 2.2
  e2e_screenshot privacy_preferences_dark
  kill -0 "$PID"
  e2e_kill_app "preferences/Privacy"
  wait "$PID" 2>/dev/null || true

  /boot/system/bin/renku-shell --appearance light
  LC_ALL=fr_FR.UTF-8 /boot/system/preferences/Privacy --demo-state --policy "$TMP_POL" < /dev/null > /tmp/privacy_fr.log 2>&1 &
  PID=$!
  e2e_wait_proc "preferences/Privacy" 15
  sleep 2.2
  e2e_screenshot privacy_preferences_fr
  kill -0 "$PID"
  e2e_kill_app "preferences/Privacy"
  wait "$PID" 2>/dev/null || true

  # Verify native Privacy permission popup (--prompt) renders cleanly
  /boot/system/preferences/Privacy --prompt --app /boot/system/apps/WebPositive --policy "$TMP_POL" < /dev/null > /tmp/privacy_prompt.log 2>&1 &
  PID=$!
  e2e_wait_proc "preferences/Privacy" 15
  sleep 2.0
  e2e_screenshot privacy_permission_prompt
  kill -0 "$PID"
  e2e_kill_app "preferences/Privacy"
  wait "$PID" 2>/dev/null || true

  rm -rf "$TMP_POL_DIR" "$PRIV_PLUG_DIR/e2e_mic"
}

e2e_run "Binaries, SDK dirs, global shortcuts & untrusted tray rejection" case_binaries_sdk_and_shortcuts
e2e_run "Deskbar RenkuShellTray replicant install/remove/idempotency" case_deskbar_tray_replicant_lifecycle
e2e_run "Live notification_server delivery + declarative notifications.d rule" case_live_notification_server_and_rules
e2e_run "ControlCenter & Today runtime SDK plugin discovery and live rendering" case_sdk_control_center_and_today_plugins
e2e_run "NotificationCenter executable customizer plugin discovery and live badge/action rendering" case_sdk_notification_customizer_plugin
e2e_run "ControlCenter <-> NotificationCenter mutual exclusion & toggle" case_mutual_exclusion_and_toggle
e2e_run "All 7 ControlCenter sub-panes + dark/auto/light appearance + CLI launch flags" case_subpanes_and_appearance
e2e_run "Privacy preference pane (Light/Dark/FR) & screen-sharing policy CLI" case_privacy_preferences_and_policy_cli
e2e_run "renku-auto-update offline --install-daemon / --uninstall-daemon" case_auto_update_daemon_lifecycle
