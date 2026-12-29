#!/bin/bash
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Live QEMU E2E suite for RenkuShell:
#   1. Verifies ControlCenter, NotificationCenter, renku-shell CLI, and renku-auto-update.
#   2. Launches ControlCenter (--keep-open) and sub-pane (--pane=display) with screenshots.
#   3. Launches NotificationCenter (--keep-open --preview-sample) and captures screenshot.

set -euo pipefail

echo "=== [RenkuShell E2E] Starting ==="
test -x /boot/system/apps/ControlCenter
test -x /boot/system/apps/NotificationCenter
test -x /boot/system/bin/renku-shell
test -x /boot/system/bin/renku-auto-update
bash -n /boot/system/bin/renku-auto-update

# 1. ControlCenter main popover
/boot/system/apps/ControlCenter --keep-open </dev/null >/tmp/cc_main.log 2>&1 &
sleep 3
e2e_wait_proc "/boot/system/apps/ControlCenter" 10
e2e_screenshot control_center
e2e_kill_app "/boot/system/apps/ControlCenter"
sleep 1

# 2. ControlCenter Display sub-pane
/boot/system/apps/ControlCenter --keep-open --pane=display </dev/null >/tmp/cc_disp.log 2>&1 &
sleep 3
e2e_wait_proc "/boot/system/apps/ControlCenter" 10
e2e_screenshot control_center_display
e2e_kill_app "/boot/system/apps/ControlCenter"
sleep 1

# 3. NotificationCenter with sample notifications
/boot/system/apps/NotificationCenter --keep-open --preview-sample </dev/null >/tmp/nc_sample.log 2>&1 &
sleep 3
e2e_wait_proc "/boot/system/apps/NotificationCenter" 10
e2e_screenshot notification_center
e2e_kill_app "/boot/system/apps/NotificationCenter"

echo "=== [RenkuShell E2E] PASS ==="
