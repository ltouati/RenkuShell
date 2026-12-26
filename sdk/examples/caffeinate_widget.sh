#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Example RenkuShell Control Center Toggle Widget: Keep Awake
# Install into:
#   /boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter/keep_awake
#   chmod 0755 keep_awake

STATE_FILE="/tmp/renku_shell_keep_awake.state"

if [ "$1" = "--action" ] && [ "$2" = "toggle" ]; then
  if [ -f "$STATE_FILE" ]; then
    rm -f "$STATE_FILE"
  else
    touch "$STATE_FILE"
  fi
fi

if [ -f "$STATE_FILE" ]; then
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Active","icon":"bolt","active":true,"accent":"#d97706","order":10}'
else
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Off","icon":"bolt","active":false,"accent":"#d97706","order":10}'
fi
