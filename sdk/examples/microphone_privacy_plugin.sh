#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Example RenkuShell Privacy Element plugin: Microphone Access
# Install into:
#   /boot/home/config/non-packaged/add-ons/RenkuShell/Privacy/microphone
#   chmod 0755 microphone

set -eu
umask 022

STATE_DIR="${HOME:-/boot/home}/config/settings/RenkuShell"
mkdir -p "$STATE_DIR"
STATE_FILE="$STATE_DIR/microphone_privacy.tsv"

# Seed a default entry on first run
if [ ! -f "$STATE_FILE" ]; then
  printf '/boot/system/apps/SoundRecorder\t1\n' > "$STATE_FILE"
fi

if [ "${1:-}" = "--action" ] && [ -n "${2:-}" ] && [ "${3:-}" = "--app" ] && [ -n "${4:-}" ]; then
  ACTION="$2"
  APP="$4"
  TMP="${STATE_FILE}.tmp.$$"
  awk -F '\t' -v app="$APP" '$1 != app { print $0 }' "$STATE_FILE" > "$TMP"
  case "$ACTION" in
    allow)  printf '%s\t1\n' "$APP" >> "$TMP" ;;
    revoke) printf '%s\t0\n' "$APP" >> "$TMP" ;;
    remove) ;;
    *) rm -f "$TMP"; exit 1 ;;
  esac
  mv "$TMP" "$STATE_FILE"
fi

ENTRIES="$(awk -F '\t' '
  BEGIN { first = 1 }
  NF >= 2 {
    gsub(/\\/, "\\\\", $1)
    gsub(/"/, "\\\"", $1)
    if (!first) printf ","
    first = 0
    printf "{\"path\":\"%s\",\"allowed\":%s}", $1, ($2 == "1" ? "true" : "false")
  }
' "$STATE_FILE")"

printf '{"id":"microphone","title":"Microphone","description":"Choose which applications can record audio from your microphone.","icon":"speaker","order":20,"allow_add_app":true,"entries":[%s],"recent_denied":[]}\n' "$ENTRIES"
