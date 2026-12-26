#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Example RenkuShell Notification Center Customizer Plugin (pure POSIX sh + awk;
# works out of the box on stock RenkuOS/Haiku without Python).
#
# Install into:
#   /boot/home/config/non-packaged/add-ons/RenkuShell/Notifications/build_customizer
#   chmod 0755 build_customizer

if [ "$1" = "--action" ]; then
  case "$2" in
    ack)
      echo '{"dismiss":true}'
      exit 0
      ;;
    open-term)
      /bin/open /boot/system/apps/Terminal >/dev/null 2>&1 &
      echo '{"dismiss":false}'
      exit 0
      ;;
  esac
  echo '{"dismiss":false}'
  exit 0
fi

if [ "$1" = "--customize" ]; then
  # Split JSON array objects on "},{" and inspect each notification's id/group/title
  awk '
  BEGIN { RS="\\},\\{"; first=1; printf "["; }
  {
    rec = $0;
    id = "";
    if (match(rec, /"id":[0-9-]+/)) {
      id = substr(rec, RSTART + 5, RLENGTH - 5);
    }
    if (id == "") next;
    low = tolower(rec);
    if (low ~ /"group":"(build|ci)"/ || low ~ /"title":"[^"]*build[^"]*"/) {
      failed = (low ~ /"title":"[^"]*(fail|error)[^"]*"/);
      if (!first) printf ",";
      first = 0;
      if (failed) {
        printf "{\"id\":%s,\"accent\":\"#d94848\",\"badge\":\"Failed\",\"icon\":\"warning\",\"pinned\":true,\"actions\":[{\"id\":\"open-term\",\"label\":\"Open Terminal\"},{\"id\":\"ack\",\"label\":\"Acknowledge\",\"dismiss\":true}]}", id;
      } else {
        printf "{\"id\":%s,\"accent\":\"#2d9f68\",\"badge\":\"CI\",\"icon\":\"terminal\",\"actions\":[{\"id\":\"open-term\",\"label\":\"Open Terminal\"},{\"id\":\"ack\",\"label\":\"Acknowledge\",\"dismiss\":true}]}", id;
      }
    }
  }
  END { printf "]\n"; }
  '
fi
