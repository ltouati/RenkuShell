#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Example RenkuShell Today Widget for Notification Center: System Uptime
# Install into:
#   /boot/home/config/non-packaged/add-ons/RenkuShell/Today/system_uptime
#   chmod 0755 system_uptime

if [ "$1" = "--action" ]; then
  /bin/open /boot/system/apps/ActivityMonitor >/dev/null 2>&1 &
fi

UPTIME=$(uptime 2>/dev/null | sed -n 's/.*up[[:space:]]*\([^,]*\).*/\1/p' | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')
if [ -z "$UPTIME" ]; then
  UPTIME="Online"
fi

CORES=$(sysinfo -cpu 2>/dev/null | grep -c '^CPU #' || echo "")
if [ -n "$CORES" ] && [ "$CORES" -gt 0 ] 2>/dev/null; then
  SUB="$CORES CPU cores · Click for ActivityMonitor"
else
  SUB="Click for ActivityMonitor"
fi

printf '{"id":"today-uptime","kind":"action","surface":"today","title":"System Uptime","subtitle":"%s","icon":"cpu","value_label":"%s","accent":"#336698","order":10}\n' "$SUB" "$UPTIME"
