# RenkuShell

[![CI](https://github.com/ltouati/RenkuShell/actions/workflows/ci.yml/badge.svg)](https://github.com/ltouati/RenkuShell/actions/workflows/ci.yml)

Quick system controls, persistent notifications, and app privacy permissions right from your RenkuOS Deskbar.

![RenkuShell Control Center in Light mode anchored to Deskbar](docs/screenshots/control-center-light.png)

| Control Center (Dark) | Live Notification Center |
| :---: | :---: |
| ![Control Center in Dark mode](docs/screenshots/control-center-dark.png) | ![Notification Center with grouped live notifications and filters](docs/screenshots/notification-center-live.png) |

![Privacy preferences showing Screen Sharing and Microphone permissions in Dark mode](docs/screenshots/privacy-dark.png)

## What it does

- **Control Center:** Toggle Wi-Fi (with masked password entry, blinking caret, and `Alt+V` paste / `Alt+A` select-all), Bluetooth, Timed Do Not Disturb, Light/Dark/Auto appearance, Night Shift warmth, Sound output, Now Playing controls, Battery & Keep Awake, and custom tile layout.
- **Notification Center:** View grouped live notifications with app icons, **All / Unread / Important** filters, per-app mute, group dismissal, Timed DND presets, and a collapsible **Today** calendar and widget strip.
- **Privacy Preferences:** Review and toggle per-app Screen Sharing, Microphone, and plugin-provided privacy permissions from **Deskbar → Preferences → Privacy**, plus interactive on-demand permission prompts.
- **Localized Deskbar tray:** Native twin-slider and bell tray icons with numeric unread badge, DND indicator, localized hover tooltips, and a right-click quick menu.
- **Extensible SDK widgets & rules:** Add custom Control Center tiles, Today widgets, notification rules, or Privacy categories under `~/config/non-packaged/add-ons/RenkuShell/`.
- **Event-driven & 5 languages:** Watches system updates without background polling (0 Hz idle) and adapts live across English, French, German, Spanish, and Japanese.

## Quick Start

1. **Install** the latest `.hpkg` from [GitHub Releases](https://github.com/ltouati/RenkuShell/releases) (the post-install hook adds the Deskbar tray icons automatically):
   ```bash
   pkgman install -y renku_shell-<version>-1-x86_64.hpkg
   ```
2. **Optional — register global keyboard shortcuts** (`Alt+Shift+C` and `Alt+Shift+N`):
   ```bash
   renku-shell --install-shortcuts
   ```
3. **Click the Deskbar sliders** for Control Center, **click the bell** for Notification Center, or open **Deskbar → Preferences → Privacy** for app permissions.

### Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Alt+Shift+C` | Toggle Control Center (after `--install-shortcuts`) |
| `Alt+Shift+N` | Toggle Notification Center (after `--install-shortcuts`) |
| `Esc` | Go back from a sub-pane, cancel Wi-Fi password, or close panel |
| `Enter` | Submit Wi-Fi password |
| `Alt+V` / `Ctrl+V` | Paste into Wi-Fi password field |
| `Alt+A` / `Ctrl+A` | Select all in Wi-Fi password field |

<details>
<summary><strong>Command-Line Options</strong></summary>

The package installs `/boot/system/apps/ControlCenter`, `/boot/system/apps/NotificationCenter`, `/boot/system/preferences/Privacy`, `/boot/system/add-ons/RenkuShell/RenkuShellTray`, and `/boot/system/bin/renku-shell`.

```bash
renku-shell [command]
```

| Command | Description |
| :--- | :--- |
| `--install-tray [path]` | Install `RenkuShellTray` into Deskbar |
| `--remove-tray` | Remove `RenkuShellTray` from Deskbar |
| `--install-shortcuts` | Register `Alt+Shift+C` and `Alt+Shift+N` in `shortcuts_settings` |
| `--appearance <light\|dark\|auto>` | Switch RenkuOS appearance mode live |
| `--control-center` / `--notification-center` / `--privacy` | Launch or toggle the corresponding surface |
| `--privacy-prompt <app> [category]` | Show an interactive permission prompt for an application |
| `--privacy-list` / `--privacy-allow` / `--privacy-revoke` / `--privacy-remove` | Inspect or update privacy policy entries |
| `--sdk-dirs` / `--list-plugins` | List SDK add-on directories and discovered plugins |
| `--test-notification [group title body]` | Send a test notification |

`ControlCenter`, `NotificationCenter`, and `Privacy` also accept `-h` / `--help` (plus `--pane=<name>` / `--keep-open` on ControlCenter, `--preview-sample` on NotificationCenter, and `--policy` / `--state` / `--prompt` on Privacy).

</details>

<details>
<summary><strong>Building from Source</strong></summary>

```bash
# Host unit tests & Clippy (main crate + SDK)
cargo test --target x86_64-unknown-linux-gnu
cargo test --manifest-path sdk/renku-shell-sdk/Cargo.toml --target x86_64-unknown-linux-gnu
cargo clippy --target x86_64-unknown-linux-gnu --all-targets -- -D warnings

# Cross-compile for RenkuOS x86_64
cargo build -Z build-std=std,panic_unwind --release --target x86_64-unknown-haiku

# Build RenkuShellTray add-on and dist/renku_shell-<version>-1-x86_64.hpkg
VERSION=0.1.0 ./scripts/build-hpkg.sh
```

</details>

<details>
<summary><strong>Architecture, SDK & Privacy/Security</strong></summary>

- **GPUI + native Deskbar replicant:** Built in Rust with `#![forbid(unsafe_code)]` on GPUI (`renku-gpui` / `renku-kit`), paired with a lightweight C++ Deskbar replicant (`tray/RenkuShellTray.cpp`) and Haiku Kit bridge (`cpp/renku_shell_bridge.cpp`).
- **Event-driven updates:** Live notification updates and tray badge changes use `notification_server` push subscriptions and file/IPC watchers rather than background polling.
- **Hardened boundaries:** Single-instance toggles use `0600` / `O_NOFOLLOW` lock files, tray add-on paths are validated against trusted directories and ownership/permission checks, Wi-Fi passwords are zeroized on cancel/submit, and SDK plugins run under strict timeouts and permission checks.
- **SDK:** See [sdk/README.md](sdk/README.md) and [sdk/examples/](sdk/examples/) for the zero-dependency Rust SDK (`sdk/renku-shell-sdk`) and JSON/CLI extension protocol.

</details>

## License

MIT — see [LICENSE](LICENSE).
