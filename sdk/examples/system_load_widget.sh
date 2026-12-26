#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Example RenkuShell Control Center Live Meter Widget: System Memory
# Install into:
#   /boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter/system_memory
#   chmod 0755 system_memory

if [ "$1" = "--action" ]; then
  # Clicking the meter opens ActivityMonitor
  /bin/open /boot/system/apps/ActivityMonitor >/dev/null 2>&1 &
fi

# Parse Haiku `sysinfo -mem` ("14383652864 bytes free (used/max 2699341824 / 17082994688)")
MEM_INFO=$(sysinfo -mem 2>/dev/null | awk '
  /used\/max/ {
    gsub(/[^0-9]/, " ");
    if ($2 > 0 && $3 > 0) {
      printf "%.2f|%d%%|%.1f / %.0f GiB", ($2 / $3), int(($2 * 100) / $3), ($2 / 1073741824.0), ($3 / 1073741824.0);
      exit;
    }
  }
')

if [ -n "$MEM_INFO" ]; then
  FRAC=$(printf '%s' "$MEM_INFO" | cut -d'|' -f1)
  PCT=$(printf '%s' "$MEM_INFO" | cut -d'|' -f2)
  SUB=$(printf '%s' "$MEM_INFO" | cut -d'|' -f3)
else
  FRAC="0.25"
  PCT="25%"
  SUB="ActivityMonitor"
fi

printf '{"id":"sys-mem","kind":"meter","title":"Memory","subtitle":"%s","icon":"cpu","value":%s,"value_label":"%s","accent":"#2d7fd4","order":20}\n' "$SUB" "$FRAC" "$PCT"
