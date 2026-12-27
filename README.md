# RenkuShell

**Quick system controls, persistent notifications, and a Today calendar strip — one click or keyboard shortcut from your RenkuOS Deskbar.**

![RenkuShell Control Center and Deskbar Tray](docs/screenshots/control-center-light.png)

## Quick Start

1. **Install the package** on RenkuOS (the package post-install hook automatically adds the Deskbar tray icons and persists them across reboots):
   ```bash
   cp renku_shell-0.2.0-1-x86_64.hpkg /boot/system/packages/
   ```
2. **Optional — re-add the tray icon manually** if you previously removed it from Deskbar:
   ```bash
   renku-shell --install-tray
   ```
3. **Optional — register global keyboard shortcuts** (`Alt+Shift+C` Control Center, `Alt+Shift+N` Notification Center):
   ```bash
   renku-shell --install-shortcuts
   ```
4. **Click the twin sliders** in Deskbar to open **Control Center**, or **click the bell** to open **Notification Center**.

> Press `Esc`, click outside, or click the tray icon again to dismiss either panel. Hover over either tray icon for a live status tooltip, or right-click for Timed Do Not Disturb presets, **Customize Control Center…**, **Open Plugins Folder**, or **Remove from Deskbar**.

---

## What's Included

| Surface | What It Does |
| :--- | :--- |
| **Control Center** (`RenkuControlCenter`) | **Wi-Fi** & **Bluetooth** sub-panes with animated scan progress, inline masked password prompt, IPv4/WPA/MAC details & Disconnect; **Timed Do Not Disturb** (`For 1 Hour`, `Until Evening`, `Until Turned Off`); **Display & Appearance** (`Light`/`Dark`/`Auto`, 5 WCAG-AA accent swatches, Night Shift `2000K`–`6500K` warmth slider, live resolution/Hz); **Sound Output** picker via `BMediaRoster`; **Now Playing** with clickable seek bar, album artwork & animated 6-bar equalizer; **Battery & Power** telemetry + **Keep Awake**; and **Customize Controls** layout editor |
| **Notification Center** (`RenkuNotificationCenter`) | Live push auto-refresh while open, native HVIF source-app icons, click-to-launch/focus source apps, **All / Unread / Important / Muted** filter pills, per-group **Dismiss Group**, per-app **Mute / Unmute**, inline Timed DND presets, and a collapsible **Today** strip (localized 7-day calendar, live clock & SDK Today widgets) |
| **Deskbar Tray** (`RenkuShellTray`) | Two native 3D BeOS HVIF icons (sliders + golden bell) with a crisp numeric unread badge (`1`–`9+`), DND prohibition slash, live hover tooltips, and a Timed DND context menu — with **0.0% idle CPU** |

---

## Screenshots

| Control Center (Light) | Notification Center & Today Strip (Light) |
| :---: | :---: |
| ![Control Center Light](docs/screenshots/control-center-light.png) | ![Notification Center Light](docs/screenshots/notification-center-light.png) |

| Control Center (Dark) | Notification Center (Dark) |
| :---: | :---: |
| ![Control Center Dark](docs/screenshots/control-center-dark.png) | ![Notification Center Dark](docs/screenshots/notification-center-dark.png) |

| Deskbar Tray — Numeric Unread Badge (Light) | Deskbar Tray — Unread Badge (Dark) |
| :---: | :---: |
| ![Deskbar Tray Unread Badge Light](docs/screenshots/tray-light-unread.png) | ![Deskbar Tray Unread Badge Dark](docs/screenshots/tray-dark-dnd.png) |

![Notification Center in French](docs/screenshots/notification-center-fr.png)
*Automatic localization across English, French, German, Spanish, and Japanese (including locale-aware Monday/Sunday week starts), anchored cleanly to Bottom, Top-Right, and Top-Left Deskbar layouts.*

---

## Highlights

- **Native compositor drop shadows & Deskbar-aware anchoring:** Both popovers cast soft Gaussian `app_server` drop shadows (`WindowFlags::SHADOW` / `B_BORDERED_WINDOW_LOOK`), anchor cleanly 8 px from Deskbar in Bottom, Top-Right, Top-Left, and Top layouts, and scale automatically with the system font size.
- **Zero-polling efficiency:** Both popovers and the Deskbar tray stay at **0.0% idle CPU** — live updates flow over `notification_server` push subscriptions.
- **Native Light & Dark themes:** Adapts live to RenkuOS Light, Dark, and Automatic appearance changes across all 5 WCAG-AA accent presets.
- **Extensible SDK:** Drop custom Control Center widgets, Today widgets, declarative JSON notification rules, or executable customizers into `~/config/non-packaged/add-ons/RenkuShell/`.

---

## Developer

Built in Rust with **GPUI (`gpui.rs`)** via [`ltouati/renku-gpui`](https://github.com/ltouati/renku-gpui) (`renku-kit` + Blade/Vulkan) plus a small native C++ Deskbar replicant (`RenkuShellTray`) and Haiku Kit bridge.

### Architecture & Key Paths

| Path | Responsibility |
| :--- | :--- |
| `src/anchor.rs` | Pure Deskbar-aware popover & drawer geometry solver for all 6 `deskbar_location` positions and shared `WindowFlags::SHADOW` native drop-shadow flags |
| `src/devices.rs` | Wi-Fi mesh SSID deduplication, Bluetooth device classification, audio output sorting, and scan progress curve |
| `src/equalizer.rs` | Pure 6-bar rounded-pill animated equalizer geometry for active media playback |
| `src/layout.rs` | Timed Do Not Disturb deadline computation and Control Center `layout.json` section ordering/visibility |
| `src/live_sync.rs` | Deterministic live-update reconciliation engine, active-drag slider guards, and SDK widget refresh scheduling |
| `src/notifications.rs` | Grouping, `+N more` collapse/expand state, `All`/`Unread`/`Important` filtering, app-key & launch resolution, relative timestamps |
| `src/today.rs` | Pure Howard Hinnant civil-date 7-day Today calendar & clock model with locale-aware week start |
| `src/plugins.rs` | Timeout-bounded, permission-checked SDK host for Control Center widgets, Today widgets, JSON rules & notification customizers |
| `src/shortcuts.rs` | Global shortcut definitions (`Alt+Shift+C`, `Alt+Shift+N`) and native `shortcuts_settings` registration |
| `src/status.rs` | System status model, kernel-path sanitization, Night Shift Kelvin mapping, ACPI battery telemetry, WCAG AA contrast guard |
| `src/icons.rs` | Pure-Rust 4×4 supersampled anti-aliased vector icons cached in `renku-kit` |
| `src/instance.rs` | Hardened `0600`/`O_NOFOLLOW` single-instance toggle & mutually exclusive sibling dismissal |
| `src/i18n.rs`, `data/locale/catalogs/*.catkeys` | Haiku `.catkeys` catalog loader (`en`, `fr`, `de`, `es`, `ja`) |
| `cpp/renku_shell_bridge.cpp`, `src/bridge.rs` | Native bridge to `notification_server` (incl. `BLooper` live observer), `BScreen`, Night Shift LUT, `BMediaRoster`, `BNodeInfo` HVIF icons, ACPI battery, `BNetworkDevice`, `Bluetooth::LocalDevice`, `shortcuts_settings`, and `BDeskbar` |
| `tray/RenkuShellTray.cpp` | Native transparent `BView` Deskbar replicant exporting `instantiate_deskbar_item` and `RenkuShellTrayView::Instantiate` |
| `src/bin/renku-control-center.rs`, `src/bin/renku-notification-center.rs`, `src/bin/renku-shell.rs` | GPUI Control Center, GPUI Notification Center, and `renku-shell` CLI |
| `scripts/generate-icons.py`, `scripts/build-hpkg.sh`, `packaging/` | Original MIT HVIF `.rdef` generator and standalone `.hpkg` builder |

### Build, Test & Package

```bash
# 1. Host unit tests & strict Clippy (main crate + SDK)
cargo test --target x86_64-unknown-linux-gnu
cargo test --manifest-path sdk/renku-shell-sdk/Cargo.toml --target x86_64-unknown-linux-gnu
cargo clippy --target x86_64-unknown-linux-gnu --all-targets -- -D warnings

# 2. Cross-compile release binaries for RenkuOS (x86_64-unknown-haiku)
#    Requires RenkuOS x86_64 sysroot + nightly-2026-11-03 (rust-src)
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku

# 3. Cross-compile RenkuShellTray add-on and build dist/renku_shell-0.2.0-1-x86_64.hpkg
VERSION=0.2.0 ./scripts/build-hpkg.sh
```

### CLI Reference

```text
Usage: renku-shell [command]
  --install-tray [path]                 Install RenkuShellTray into Deskbar
  --remove-tray                         Remove RenkuShellTray from Deskbar
  --install-shortcuts                   Register Alt+Shift+C and Alt+Shift+N in shortcuts_settings
  --appearance <light|dark|auto>        Switch RenkuOS appearance mode live
  --control-center                      Toggle Control Center popover
  --notification-center                 Toggle Notification Center drawer
  --sdk-dirs                            Print Control Center, Today & Notification SDK directories
  --list-plugins                        List discovered Control Center/Today widgets, customizers & rules
  --test-notification [group title body] Send a test notification via notification_server
```

### Extending RenkuShell (SDK)

RenkuShell ships a zero-dependency Rust SDK (`sdk/renku-shell-sdk`) and language-agnostic JSON/CLI protocol for adding custom **Control Center widgets** (`toggle`, `action`, `meter`, `slider`), **Notification Center Today widgets**, and **Notification Center customizers** (declarative `.json` rules or executable plugins with custom accents, badges, icons, pinning, filtering, and inline action buttons). See [sdk/README.md](sdk/README.md) and [sdk/examples/](sdk/examples/).

Optional OS backends (gracefully degrades when running on older builds):
- **Persistent notification history, unread badge, timed DND & per-app muting:** `notification_server` history IPC (`ltouati/Source#4`).
- **Night Shift display tint:** `app_server` gamma LUT API (`ltouati/Source#5`).

---

## License

MIT — see [LICENSE](LICENSE).
