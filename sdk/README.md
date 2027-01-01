# RenkuShell SDK

Build custom **Control Center widgets**, **Notification Center Today widgets**, and **Notification Center customizers** in Rust (via the zero-dependency `renku-shell-sdk` crate) or any language that speaks JSON over stdout/stdin (C/C++, Python, Bash).

---

## Install Paths on RenkuOS

Inspect all active directories and loaded plugins at any time with:

```bash
renku-shell --sdk-dirs
renku-shell --list-plugins
```

| Extension Surface | User Directory | System Directory |
| :--- | :--- | :--- |
| **Control Center widgets** (executables) | `/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter/` | `/boot/system/add-ons/RenkuShell/ControlCenter/` |
| **Today widgets** (Notification Center) | `/boot/home/config/non-packaged/add-ons/RenkuShell/Today/` | `/boot/system/add-ons/RenkuShell/Today/` |
| **Notification customizers** (executables) | `/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications/` | `/boot/system/add-ons/RenkuShell/Notifications/` |
| **Notification JSON rules** (`*.json`) | `/boot/home/config/settings/RenkuShell/notifications.d/` | `/boot/system/settings/RenkuShell/notifications.d/` |
| **Privacy elements** (executables) | `/boot/home/config/non-packaged/add-ons/RenkuShell/Privacy/` | `/boot/system/add-ons/RenkuShell/Privacy/` |

> **Security guardrails:** Plugins must be regular files (no symlinks), non-world-writable (`chmod 0755` / `0644`), are bounded to `64 KiB` output, and enforce hard timeouts (`500 ms` render/customize, `3 s` action).

---

## 1. Control Center Widgets

Any executable placed in the Control Center add-ons directory is invoked with:

1. `--render` — prints a single JSON widget object on stdout.
2. `--action <toggle|trigger|set> [--value <0.0..1.0>]` — executes the interaction and optionally prints the updated JSON widget object on stdout.

### Widget Kinds

| `kind` | Layout | Interaction |
| :--- | :--- | :--- |
| `"toggle"` | Compact 2-column tile (accent fill when `active: true`) | Click runs `--action toggle` |
| `"action"` | Compact 2-column quick-action tile | Click runs `--action trigger` |
| `"meter"` | Full-width status card with value pill & progress bar (`value: 0.0..1.0`) | Click runs `--action trigger` |
| `"slider"` | Full-width interactive BeOS smooth slider (`value: 0.0..1.0`) | Release runs `--action set --value <v>` |

### Supported SDK Icons (`icon`)

`bolt`, `cpu`, `sun`, `moon`, `dark_mode`, `bell`, `wifi`, `ethernet`, `bluetooth`, `speaker`, `speaker_muted`, `play`, `pause`, `music`, `video`, `lock`, `check`, `warning`, `terminal`, `mail`.

### Example (Shell — `sdk/examples/caffeinate_widget.sh`)

```sh
#!/bin/sh
STATE="/tmp/keep_awake.on"
[ "$1" = "--action" ] && { [ -f "$STATE" ] && rm -f "$STATE" || touch "$STATE"; }
if [ -f "$STATE" ]; then
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Active","icon":"bolt","active":true,"accent":"#d97706","order":10}'
else
  echo '{"id":"keep-awake","kind":"toggle","title":"Keep Awake","subtitle":"Off","icon":"bolt","active":false,"accent":"#d97706","order":10}'
fi
```

### Example (Rust — `sdk/renku-shell-sdk`)

Add `renku-shell-sdk = { path = "sdk/renku-shell-sdk" }` (zero external dependencies) and implement `ControlCenterWidget` — see [rust_widget_demo.rs](examples/rust_widget_demo.rs).

---

## 2. Today Widgets (Notification Center)

The collapsible **Today** strip at the top of Notification Center displays the built-in localized 7-day calendar & clock alongside any custom **Today widgets**.

Today widgets use the exact same JSON protocol (`--render` / `--action`) as Control Center widgets:
- Place the executable in `/boot/home/config/non-packaged/add-ons/RenkuShell/Today/`, **or**
- Set `"surface": "today"` (or `"surface": "both"` to appear in both Control Center and Today) in the widget's `--render` JSON output.

In Rust, use `WidgetSpec::today_card(id, title, subtitle, value_label)` or `.surface(WidgetSurface::Today)` / `.surface(WidgetSurface::Both)`. See [uptime_today_widget.sh](examples/uptime_today_widget.sh) for a POSIX shell example.

---

## 3. Customizing Notifications

Notifications in **Notification Center** can be customized in two composable ways (declarative rules run first, then executable customizer plugins override by notification `id`):

### A. Zero-Code Declarative JSON Rules (`notifications.d/*.json`)

Drop any `.json` file into `/boot/home/config/settings/RenkuShell/notifications.d/`:

```json
{
  "rules": [
    {
      "match_group": "Mail",
      "match_title_contains": "urgent",
      "accent": "#d94848",
      "badge": "VIP",
      "icon": "mail",
      "pinned": true,
      "actions": [
        { "id": "open-mail", "label": "Open Mail", "open_app": "/boot/system/apps/Mail" }
      ]
    }
  ]
}
```

Supported matchers: `match_group`, `match_source_sig`, `match_title_contains`, `match_content_contains`.  
Supported customizations: `accent` (`#RRGGBB`), `badge`, `icon`, `pinned` (`true` bubbles card to top), `hidden` (`true` suppresses noisy notifications), and `actions` (`open_app`, `copy_text`, `dismiss`).

### B. Dynamic Executable Customizer Plugins

Executables in `/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications/` receive:

1. `--customize` — reads the JSON array of current notifications from stdin and prints a JSON array of per-`id` overrides (`accent`, `badge`, `icon`, `title`, `content`, `pinned`, `hidden`, `actions`).
2. `--action <action_id> --id <notif_id>` — invoked when the user clicks a custom button; printing `{"dismiss":true}` dismisses the notification automatically.

Use `NotificationCustomizer` + `run_notification_customizer(...)` in `renku-shell-sdk`, or see [build_notifier_customizer.sh](examples/build_notifier_customizer.sh).

### Previewing Your Custom Rules & Plugins

Run Notification Center with `--preview-sample` to immediately preview your custom accents, badges, icons, pinning, and inline action buttons against sample `Build`, `Mail`, and `RenkuOS` notifications:

```bash
/boot/system/apps/RenkuNotificationCenter --preview-sample --keep-open
```

---

## 4. Privacy Preference Pane Elements

Add new permission categories (such as **Microphone**, **Camera**, **Clipboard**, or **Network**) to `/boot/system/preferences/Privacy` without modifying `RenkuShell`.

Any executable placed in `/boot/home/config/non-packaged/add-ons/RenkuShell/Privacy/` (or `/boot/system/add-ons/RenkuShell/Privacy/`) is invoked with:

1. `--render` — prints a single JSON category object on stdout:
   ```json
   {
     "id": "microphone",
     "title": "Microphone",
     "description": "Choose which applications can record audio from your microphone.",
     "icon": "speaker",
     "order": 20,
     "allow_add_app": true,
     "entries": [
       { "path": "/boot/system/apps/SoundRecorder", "allowed": true, "active": false }
     ],
     "recent_denied": [
       { "path": "/boot/system/apps/WebPositive", "at": 1798798000 }
     ]
   }
   ```
2. `--action <allow|revoke|remove> --app <app_path>` — applies the permission change and prints the updated JSON category object on stdout (or exits `0` with empty stdout to trigger a `--render` refresh).

In Rust, implement `PrivacyElement` with `PrivacyCategorySpec` and call `run_privacy_element(...)` from `renku-shell-sdk` — see [rust_privacy_demo.rs](examples/rust_privacy_demo.rs) and the POSIX shell example [microphone_privacy_plugin.sh](examples/microphone_privacy_plugin.sh).

Preview a directory of plugins during development with:

```bash
/boot/system/preferences/Privacy --privacy-plugins-dir /path/to/plugins
```

### Triggering the Native Permission Popup

Any daemon or application can prompt the user interactively with a native RenkuOS permission dialog (showing the app's HVIF icon, **Allow**, **Don't Allow**, and **Privacy Settings…**) via:

- **Rust SDK:** `renku_shell_sdk::request_privacy_permission("microphone", "/boot/system/apps/WebPositive")` (returns `Ok(true)` if Allowed, `Ok(false)` if Denied).
- **CLI:** `renku-shell --privacy-prompt /boot/system/apps/WebPositive microphone` (exits `0` if Allowed, `2` if Denied).

For **Screen Sharing**, `RenkuShellTray` watches `/var/run/venus/capture_state.json` via zero-polling `watch_node` and automatically opens the prompt when an unauthorized application attempts capture.
