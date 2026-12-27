#!/bin/sh
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Haiku/RenkuOS package_daemon post-install (and first-login) hook for
# renku_shell. Idempotently registers RenkuShellTray (Control Center +
# Notification Center icons) into Deskbar so package installs, upgrades, and
# refreshes restore both tray icons automatically without manual setup.

set -eu

PATH="/boot/system/bin:/bin"
export PATH

case "$0" in
	/boot/system/boot/post-install/renku_shell_post_install.sh|\
	/system/boot/post-install/renku_shell_post_install.sh|\
	/boot/system/boot/first-login/renku_shell_tray.sh|\
	/system/boot/first-login/renku_shell_tray.sh)
		PKG_ROOT="/boot/system"
		;;
	/boot/home/config/boot/post-install/renku_shell_post_install.sh|\
	/boot/home/config/boot/first-login/renku_shell_tray.sh)
		PKG_ROOT="/boot/home/config"
		;;
	/*)
		# On RenkuOS/Haiku, fail closed: only canonical system/home package roots
		# are permitted. Allow staged test roots only on non-Haiku CI hosts.
		if [ -d /boot/system ]; then
			exit 0
		fi
		SCRIPT_NAME="${0##*/}"
		case "$SCRIPT_NAME" in
			renku_shell_post_install.sh|renku_shell_tray.sh) ;;
			*) exit 0 ;;
		esac
		SCRIPT_PARENT="${0%/*}"
		SCRIPT_DIR="$(CDPATH= cd -- "$SCRIPT_PARENT" 2>/dev/null && pwd -P)" || exit 0
		case "$SCRIPT_DIR" in
			*/boot/post-install)
				PKG_ROOT="${SCRIPT_DIR%/boot/post-install}"
				;;
			*/boot/first-login)
				PKG_ROOT="${SCRIPT_DIR%/boot/first-login}"
				;;
			*)
				exit 0
				;;
		esac
		;;
	*)
		exit 0
		;;
esac

[ -n "$PKG_ROOT" ] || exit 0

RENKU_SHELL_BIN="${PKG_ROOT}/bin/renku-shell"
TRAY_ADDON="${PKG_ROOT}/add-ons/RenkuShell/RenkuShellTray"

if [ ! -f "$RENKU_SHELL_BIN" ] || [ -L "$RENKU_SHELL_BIN" ] || [ ! -x "$RENKU_SHELL_BIN" ]; then
	exit 0
fi
if [ ! -f "$TRAY_ADDON" ] || [ -L "$TRAY_ADDON" ]; then
	exit 0
fi

if ! "$RENKU_SHELL_BIN" --install-tray "$TRAY_ADDON"; then
	# Deskbar may not be running yet during first boot, installer media boot,
	# or queued early-boot activation; never fail package_daemon activation.
	# Fresh OS installs run boot/first-login/renku_shell_tray.sh once Deskbar starts.
	exit 0
fi
