# RenkuShell

**Quick system toggles, brightness and volume sliders, and persistent notifications — one click from your RenkuOS Deskbar.**

![RenkuShell Control Center and Deskbar Tray](docs/screenshots/control-center-light.png)

## Quick Start

1. **Install the package** on RenkuOS:
   ```bash
   cp renku_shell-0.1.0-1-x86_64.hpkg /boot/system/packages/
   ```
2. **Add the tray icon to Deskbar** (persists across reboots):
   ```bash
   renku-shell --install-tray
   ```
3. **Click the twin sliders** in Deskbar to open **Control Center**, or **click the bell** to open **Notification Center**.

> Press `Esc`, click outside, or click the tray icon again to dismiss either panel. Right-click the tray icon for quick actions or **Remove from Deskbar**.

---

## What's Included

| Surface | What It Does |
| :--- | :--- |
| **Control Center** (`RenkuControlCenter`) | Network and Bluetooth status, **Do Not Disturb**, **Dark Mode**, **Night Shift** warm display tint, **Display** brightness slider, **Sound** volume slider & mute toggle, **Media Player** controls, battery readout, and quick link to **Appearance** |
| **Notification Center** (`RenkuNotificationCenter`) | Persistent notification history grouped by app (collapses multiple items behind `+N more`), per-item dismiss, **Clear All**, **Do Not Disturb** toggle, and a compact status bar |
| **Deskbar Tray** (`RenkuShellTray`) | Native transparent tray icons showing a live unread dot when new notifications arrive and a diagonal slash when Do Not Disturb is active — with **0.0% idle CPU** |

---

## Screenshots

| Control Center & Deskbar Tray | Notification Center (English) |
| :---: | :---: |
| ![Control Center](docs/screenshots/control-center-light.png) | ![Notification Center](docs/screenshots/notification-center-light.png) |

| Deskbar Tray — Unread Badge (Light) | Deskbar Tray — Do Not Disturb (Dark) |
| :---: | :---: |
| ![Deskbar Tray Unread Badge](docs/screenshots/tray-light-unread.png) | ![Deskbar Tray Dark Mode DND](docs/screenshots/tray-dark-dnd.png) |

![Notification Center in French](docs/screenshots/notification-center-fr.png)
*Automatic localization across English, French, German, Spanish, and Japanese, anchored cleanly to Bottom, Top-Right, and Top-Left Deskbar layouts.*

---

## Highlights

- **Deskbar-aware everywhere:** Anchors cleanly 8 px from Deskbar in Bottom, Top-Right, Top-Left, and Top layouts, and scales automatically with the system font size.
- **Zero-polling efficiency:** Both popovers and the Deskbar tray stay at **0.0% idle CPU** — the tray subscribes directly to `notification_server` state updates.
- **Native Light & Dark themes:** Adapts live to RenkuOS Light, Dark, and Automatic appearance changes across all accent colors.

---

## Developer

Built in Rust with **GPUI (`gpui.rs`)** via [`ltouati/renku-gpui`](https://github.com/ltouati/renku-gpui) (`renku-kit` + Blade/Vulkan) plus a small native C++ Deskbar replicant (`RenkuShellTray`) and Haiku Kit bridge.

### Architecture & Key Paths

| Path | Responsibility |
| :--- | :--- |
| `src/anchor.rs` | Pure Deskbar-aware popover & drawer geometry solver for all 6 `deskbar_location` positions |
| `src/notifications.rs` | Pure grouping, `+N more` collapse/expand state, and relative timestamp formatting |
| `src/status.rs` | System status model, kernel-path sanitization, WCAG AA accent contrast guard, and locale-natural date formatting |
| `src/icons.rs` | Pure-Rust 4×4 supersampled anti-aliased vector icons cached in `renku-kit` |
| `src/instance.rs` | Hardened `0600`/`O_NOFOLLOW` single-instance toggle & mutually exclusive sibling dismissal |
| `src/i18n.rs`, `data/locale/catalogs/*.catkeys` | Haiku `.catkeys` catalog loader (`en`, `fr`, `de`, `es`, `ja`) |
| `cpp/renku_shell_bridge.cpp`, `src/bridge.rs` | Native bridge to `notification_server`, `BScreen`, `dlsym` Night Shift LUT, `BMediaRoster`, ACPI battery, `SIOCGIFCONF`, `BRoster`, and `BDeskbar` |
| `tray/RenkuShellTray.cpp` | Native transparent `BView` Deskbar replicant exporting `instantiate_deskbar_item` and `RenkuShellTrayView::Instantiate` |
| `src/bin/renku-control-center.rs`, `src/bin/renku-notification-center.rs`, `src/bin/renku-shell.rs` | GPUI Control Center, GPUI Notification Center, and `renku-shell` CLI |
| `scripts/generate-icons.py`, `scripts/build-hpkg.sh`, `packaging/` | Original MIT HVIF `.rdef` generator and standalone `.hpkg` builder |

### Build, Test & Package

```bash
# 1. Host unit tests & strict Clippy
cargo test --target x86_64-unknown-linux-gnu
cargo clippy --target x86_64-unknown-linux-gnu --all-targets -- -D warnings

# 2. Cross-compile release binaries for RenkuOS (x86_64-unknown-haiku)
#    Requires RenkuOS x86_64 sysroot + nightly-2026-11-03 (rust-src)
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku

# 3. Cross-compile RenkuShellTray add-on and build dist/renku_shell-0.1.0-1-x86_64.hpkg
./scripts/build-hpkg.sh
```

### CLI Reference

```text
Usage: renku-shell [command]
  --install-tray [path]                 Install RenkuShellTray into Deskbar
  --remove-tray                         Remove RenkuShellTray from Deskbar
  --control-center                      Toggle Control Center popover
  --notification-center                 Toggle Notification Center drawer
  --sdk-dirs                            Print Control Center & Notification SDK directories
  --list-plugins                        List discovered widgets, notification plugins, and rules
  --test-notification [group title body] Send a test notification via notification_server
```

### Extending RenkuShell (SDK)

RenkuShell ships a zero-dependency Rust SDK (`sdk/renku-shell-sdk`) and language-agnostic JSON/CLI protocol for adding custom **Control Center widgets** (`toggle`, `action`, `meter`, `slider`) and **Notification Center customizers** (declarative `.json` rules or executable plugins with custom accents, badges, icons, pinning, filtering, and inline action buttons). See [sdk/README.md](sdk/README.md) and [sdk/examples/](sdk/examples/).

Optional OS backends (gracefully degrades when running on older builds):
- **Persistent notification history, unread badge & DND:** `notification_server` history IPC (`ltouati/Source#4`).
- **Night Shift display tint:** `app_server` gamma LUT API (`ltouati/Source#5`).

---

## License

MIT — see [LICENSE](LICENSE).
