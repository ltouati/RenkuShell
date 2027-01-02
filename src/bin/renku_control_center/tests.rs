// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::types::{
    ActivePane, BASE_POPOVER_HEIGHT, BASE_POPOVER_WIDTH, ControlCenterConfig, ControlCenterView,
};
use gpui::{
    AppContext, Application, Bounds, ClipboardItem, KeyDownEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    WindowBounds, WindowOptions, px, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::HaikuTheme;
use renku_shell::devices::WifiNetwork;
use renku_shell::i18n::Catalog;
use renku_shell::icons::ShellIcon;
use renku_shell::layout::{ControlCenterLayout, DndPreset};
use renku_shell::plugins::{ControlWidget, ControlWidgetKind, WidgetSurface};
use renku_shell::status::NetworkKind;
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::time::Duration;

fn mouse_down(button: MouseButton, x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position: Point::new(px(x), px(y)),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    })
}

fn mouse_move(pressed: Option<MouseButton>, x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: Point::new(px(x), px(y)),
        pressed_button: pressed,
        modifiers: Modifiers::default(),
    })
}

fn mouse_up(button: MouseButton, x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position: Point::new(px(x), px(y)),
        modifiers: Modifiers::default(),
        click_count: 1,
    })
}

fn key_down(key: &str) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    })
}

fn key_char(ch: &str) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: ch.to_string(),
            key_char: Some(ch.to_string()),
        },
        is_held: false,
        prefer_character_input: true,
    })
}

fn rect_center(rect: Bounds<Pixels>) -> (f32, f32) {
    let x = f32::from(rect.origin.x) + f32::from(rect.size.width) * 0.5;
    let y = f32::from(rect.origin.y) + f32::from(rect.size.height) * 0.5;
    (x, y)
}

async fn settle_draw(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle) {
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
}

fn dispatch(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle, ev: PlatformInput) {
    let _ = cx.update_window(win, |_, window, cx| {
        window.dispatch_event(ev, cx);
    });
}

#[test]
fn escape_in_subpanes_returns_to_main_and_escape_on_main_quits() {
    let tmp = std::env::temp_dir().join(format!("renku-cc-esc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let quit_count = Rc::new(Cell::new(0usize));
    let passed_app = passed.clone();
    let quit_app = quit_count.clone();
    let layout_file = tmp.join("layout.json");

    Application::with_platform(platform).run(move |cx| {
        let quit_cb = quit_app.clone();
        cx.on_app_quit(move |_| {
            let qc = quit_cb.clone();
            async move {
                qc.set(qc.get() + 1);
            }
        })
        .detach();

        let bounds = Bounds::centered(
            None,
            size(px(BASE_POPOVER_WIDTH), px(BASE_POPOVER_HEIGHT)),
            cx,
        );
        let passed_win = passed_app.clone();
        let quit_win = quit_app.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |window, cx| {
                let theme = HaikuTheme::light();
                let catalog = Catalog::for_locale("en");
                cx.new(|cx| {
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: false,
                            popover_width: BASE_POPOVER_WIDTH,
                            initial_pane: ActivePane::Main,
                            layout_path: Some(layout_file),
                        },
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();

            // Wait for initial async bridge::query_status() to finish, then enable
            // Wi-Fi and Battery status so all 7 sub-pane entry controls render on Main.
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let _ = handle.update(cx, |view, _, cx| {
                view.pause_live_sync = true;
                view.pane_sync_gen = view.pane_sync_gen.wrapping_add(1);
                view.status.network_kind = NetworkKind::Wifi;
                view.status.wifi_connected = true;
                view.status.wifi_ssid = "LabWiFi".to_string();
                view.status.battery_present = true;
                view.status.battery_percent = 82;
                cx.notify();
            });
            settle_draw(cx, any_win).await;

            let entries = [
                ("cc-wifi-row", ActivePane::Wifi),
                ("cc-bt-row", ActivePane::Bluetooth),
                ("cc-sound-header", ActivePane::Sound),
                ("cc-display-header", ActivePane::Display),
                ("cc-battery-status", ActivePane::Battery),
                ("cc-dnd-tile", ActivePane::Dnd),
                ("cc-open-customize", ActivePane::Customize),
            ];

            for (rect_key, expected_pane) in entries {
                let (cx_pt, cy_pt) = handle
                    .update(cx, |view, _, _| {
                        let rect = *view
                            .test_rects
                            .borrow()
                            .get(rect_key)
                            .unwrap_or_else(|| panic!("missing rendered rect for {rect_key}"));
                        rect_center(rect)
                    })
                    .unwrap();
                dispatch(cx, any_win, mouse_down(MouseButton::Left, cx_pt, cy_pt));
                let cur = handle.update(cx, |view, _, _| view.active_pane()).unwrap();
                assert_eq!(
                    cur, expected_pane,
                    "clicking {rect_key} must open {expected_pane:?}"
                );
                settle_draw(cx, any_win).await;

                dispatch(cx, any_win, key_down("escape"));
                let (after_esc, quits) = handle
                    .update(cx, |view, _, cx| {
                        // Cancel go_back_main()'s async query_status() so synthetic Wifi/Battery flags stay intact.
                        view.pane_sync_gen = view.pane_sync_gen.wrapping_add(1);
                        view.status.network_kind = NetworkKind::Wifi;
                        view.status.battery_present = true;
                        cx.notify();
                        (view.active_pane(), quit_win.get())
                    })
                    .unwrap();
                assert_eq!(
                    after_esc,
                    ActivePane::Main,
                    "Escape from {expected_pane:?} must navigate back to Main"
                );
                assert_eq!(
                    quits, 0,
                    "Escape from {expected_pane:?} must not quit ControlCenter"
                );
                settle_draw(cx, any_win).await;
            }

            passed_win.set(true);
            // Escape on Main must quit ControlCenter cleanly.
            dispatch(cx, any_win, key_down("escape"));
        })
        .detach();
    });

    assert!(passed.get(), "all 7 sub-panes must open and return to Main on Escape");
    assert_eq!(quit_count.get(), 1, "Escape on Main must quit ControlCenter");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn wifi_password_prompt_typing_reveal_caret_editing_and_escape_order() {
    let tmp = std::env::temp_dir().join(format!("renku-cc-wifi-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let quit_count = Rc::new(Cell::new(0usize));
    let passed_app = passed.clone();
    let quit_app = quit_count.clone();
    let layout_file = tmp.join("layout.json");

    Application::with_platform(platform).run(move |cx| {
        let quit_cb = quit_app.clone();
        cx.on_app_quit(move |_| {
            let qc = quit_cb.clone();
            async move {
                qc.set(qc.get() + 1);
            }
        })
        .detach();

        let bounds = Bounds::centered(
            None,
            size(px(BASE_POPOVER_WIDTH), px(BASE_POPOVER_HEIGHT)),
            cx,
        );
        let passed_win = passed_app.clone();
        let quit_win = quit_app.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |window, cx| {
                let theme = HaikuTheme::light();
                let catalog = Catalog::for_locale("en");
                cx.new(|cx| {
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: false,
                            popover_width: BASE_POPOVER_WIDTH,
                            initial_pane: ActivePane::Wifi,
                            layout_path: Some(layout_file),
                        },
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();

            // Inject an encrypted Wi-Fi network and bump wifi_gen so async load won't overwrite it.
            let _ = handle.update(cx, |view, _, cx| {
                view.wifi_gen = view.wifi_gen.wrapping_add(1);
                view.wifi_scanning = false;
                view.wifi_networks = vec![WifiNetwork {
                    ssid: "CorpNet".to_string(),
                    bssid: "aa:bb:cc:dd:ee:ff".to_string(),
                    signal: 84,
                    encrypted: true,
                    connected: false,
                    auth_label: "WPA2".to_string(),
                }];
                cx.notify();
            });
            settle_draw(cx, any_win).await;

            // Click the encrypted network row to open the password prompt.
            let (nx, ny) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-wifi-net-0").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, nx, ny));
            settle_draw(cx, any_win).await;

            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_ssid.as_deref(), Some("CorpNet"));
                assert!(!view.wifi_password_reveal);
            });

            // Type password characters.
            for ch in ["a", "b", "c", "d"] {
                dispatch(cx, any_win, key_char(ch));
            }
            // Move cursor left twice -> cursor at index 2 (between "ab" and "cd").
            dispatch(cx, any_win, key_down("left"));
            dispatch(cx, any_win, key_down("left"));

            let (rx, ry) = handle
                .update(cx, |view, _, _| {
                    assert_eq!(view.wifi_password_input.text(), "abcd");
                    assert_eq!(view.wifi_password_input.cursor_char_index(), 2);
                    // Masked mode splits bullets at cursor position 2.
                    assert_eq!(
                        view.wifi_password_display_parts(),
                        ("••".to_string(), "••".to_string())
                    );
                    // Verify 500ms blink duty cycle.
                    assert!(view.wifi_password_input.caret_visible_at(0));
                    assert!(!view.wifi_password_input.caret_visible_at(500));
                    assert!(view.wifi_password_input.caret_visible_at(1000));
                    rect_center(*view.test_rects.borrow().get("cc-wifi-pw-reveal").unwrap())
                })
                .unwrap();

            // Click Show button -> revealed mode must split characters at cursor position 2.
            dispatch(cx, any_win, mouse_down(MouseButton::Left, rx, ry));
            let _ = handle.update(cx, |view, _, _| {
                assert!(view.wifi_password_reveal);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    ("ab".to_string(), "cd".to_string())
                );
            });

            // Home -> cursor at 0; Delete removes 'a'; Right -> cursor at 1; End -> cursor at 3.
            dispatch(cx, any_win, key_down("home"));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.cursor_char_index(), 0);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    (String::new(), "abcd".to_string())
                );
            });
            dispatch(cx, any_win, key_down("delete"));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.text(), "bcd");
                assert_eq!(view.wifi_password_input.cursor_char_index(), 0);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    (String::new(), "bcd".to_string())
                );
            });
            dispatch(cx, any_win, key_down("right"));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.cursor_char_index(), 1);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    ("b".to_string(), "cd".to_string())
                );
            });
            dispatch(cx, any_win, key_down("end"));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.cursor_char_index(), 3);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    ("bcd".to_string(), String::new())
                );
            });

            // Click Hide button -> returns to masked mode.
            dispatch(cx, any_win, mouse_down(MouseButton::Left, rx, ry));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.wifi_password_reveal);
                assert_eq!(
                    view.wifi_password_display_parts(),
                    ("•••".to_string(), String::new())
                );
            });

            // First Escape cancels password prompt WITHOUT leaving Wifi pane or quitting.
            dispatch(cx, any_win, key_down("escape"));
            let _ = handle.update(cx, |view, _, _| {
                assert!(view.wifi_password_ssid.is_none());
                assert!(view.wifi_password_input.is_empty());
                assert_eq!(view.active_pane(), ActivePane::Wifi);
                assert_eq!(quit_win.get(), 0);
            });

            // Second Escape leaves Wifi pane back to Main without quitting.
            dispatch(cx, any_win, key_down("escape"));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.active_pane(), ActivePane::Main);
                assert_eq!(quit_win.get(), 0);
            });

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn customize_pane_move_hide_show_reset_persists_layout_json() {
    let tmp = std::env::temp_dir().join(format!("renku-cc-cust-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();
    let layout_path = tmp.join("layout.json");
    let layout_path_check = layout_path.clone();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_POPOVER_WIDTH), px(BASE_POPOVER_HEIGHT)),
            cx,
        );
        let passed_win = passed_app.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |window, cx| {
                let theme = HaikuTheme::light();
                let catalog = Catalog::for_locale("en");
                cx.new(|cx| {
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: false,
                            popover_width: BASE_POPOVER_WIDTH,
                            initial_pane: ActivePane::Customize,
                            layout_path: Some(layout_path),
                        },
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();
            settle_draw(cx, any_win).await;

            // Move item 0 ("connectivity") down -> ["display", "connectivity", "sound", "media"].
            let (dx, dy) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-cust-dn-0").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, dx, dy));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.layout.order[0], "display");
                assert_eq!(view.layout.order[1], "connectivity");
            });
            settle_draw(cx, any_win).await;

            // Move item 1 ("connectivity") back up -> ["connectivity", "display", "sound", "media"].
            let (ux, uy) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-cust-up-1").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, ux, uy));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.layout.order[0], "connectivity");
                assert_eq!(view.layout.order[1], "display");
            });
            settle_draw(cx, any_win).await;

            // Hide item 1 ("display") and verify persisted layout JSON on disk.
            let (vx, vy) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-cust-vis-1").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, vx, vy));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.layout.is_visible("display"));
            });
            let mut persisted_hidden = false;
            for _ in 0..75 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let saved_hidden = ControlCenterLayout::load_from(&layout_path_check, &[]);
                if !saved_hidden.is_visible("display") {
                    persisted_hidden = true;
                    break;
                }
            }
            assert!(persisted_hidden, "hidden layout must persist to layout.json");

            // Re-show item 1 ("display").
            dispatch(cx, any_win, mouse_down(MouseButton::Left, vx, vy));
            let _ = handle.update(cx, |view, _, _| {
                assert!(view.layout.is_visible("display"));
            });

            // Mutate again (move down + hide), then click Reset and verify persisted reset.
            dispatch(cx, any_win, mouse_down(MouseButton::Left, dx, dy));
            dispatch(cx, any_win, mouse_down(MouseButton::Left, vx, vy));
            let (rx, ry) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-cust-reset").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, rx, ry));
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(
                    view.layout.order,
                    vec!["connectivity", "display", "sound", "media"]
                );
                assert!(view.layout.hidden.is_empty());
            });
            let mut persisted_reset = false;
            for _ in 0..75 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let saved_reset = ControlCenterLayout::load_from(&layout_path_check, &[]);
                if saved_reset.order == vec!["connectivity", "display", "sound", "media"]
                    && saved_reset.hidden.is_empty()
                {
                    persisted_reset = true;
                    break;
                }
            }
            assert!(persisted_reset, "reset layout must persist to layout.json");

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn sliders_mute_toggle_dnd_presets_and_sdk_widget_click_work_end_to_end() {
    let tmp = std::env::temp_dir().join(format!("renku-cc-inter-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();
    let layout_path = tmp.join("layout.json");

    // Executable SDK toggle widget script in trusted 0700 temp directory.
    let plugin_path = tmp.join("sdk_toggle_widget.sh");
    fs::write(
        &plugin_path,
        "#!/bin/sh\nif [ \"$1\" = \"--action\" ] && [ \"$2\" = \"toggle\" ]; then\n  printf '{\"id\":\"e2e-toggle\",\"title\":\"Caffeinate\",\"subtitle\":\"Awake\",\"active\":true,\"kind\":\"toggle\"}\\n'\nelse\n  printf '{\"id\":\"e2e-toggle\",\"title\":\"Caffeinate\",\"subtitle\":\"Off\",\"active\":false,\"kind\":\"toggle\"}\\n'\nfi\n",
    )
    .unwrap();
    fs::set_permissions(&plugin_path, fs::Permissions::from_mode(0o755)).unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_POPOVER_WIDTH), px(BASE_POPOVER_HEIGHT + 90.0)),
            cx,
        );
        let passed_win = passed_app.clone();
        let plugin_for_view = plugin_path.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |window, cx| {
                let theme = HaikuTheme::light();
                let catalog = Catalog::for_locale("en");
                cx.new(|cx| {
                    ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: false,
                            popover_width: BASE_POPOVER_WIDTH,
                            initial_pane: ActivePane::Main,
                            layout_path: Some(layout_path),
                        },
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();

            // Wait briefly for initial async state load, then inject deterministic state + SDK widget.
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let _ = handle.update(cx, |view, _, cx| {
                view.status.brightness = 0.50;
                view.brightness_slider.set_value(0.50);
                view.status.volume = 0.60;
                view.status.muted = false;
                view.volume_slider.set_value(0.60);
                view.custom_widgets = vec![ControlWidget {
                    id: "e2e-toggle".to_string(),
                    plugin_path: plugin_for_view.clone(),
                    kind: ControlWidgetKind::Toggle,
                    surface: WidgetSurface::ControlCenter,
                    title: "Caffeinate".to_string(),
                    subtitle: "Off".to_string(),
                    icon: ShellIcon::Bolt,
                    active: false,
                    value: None,
                    value_label: None,
                    accent_rgb: None,
                    order: 0,
                }];
                view.layout.reconcile_with(&["e2e-toggle".to_string()]);
                cx.notify();
            });
            settle_draw(cx, any_win).await;

            // 1. Brightness slider drag -> value increases and drag releases on mouse_up.
            let b_rect = handle
                .update(cx, |view, _, _| {
                    *view.test_rects.borrow().get("cc-brightness-slider").unwrap()
                })
                .unwrap();
            let b_y = f32::from(b_rect.origin.y) + f32::from(b_rect.size.height) * 0.5;
            let b_left = f32::from(b_rect.origin.x) + 12.0;
            let b_right = f32::from(b_rect.origin.x) + f32::from(b_rect.size.width) - 12.0;
            dispatch(cx, any_win, mouse_down(MouseButton::Left, b_left, b_y));
            let b_low = handle
                .update(cx, |view, _, _| {
                    assert!(view.brightness_slider.is_dragging());
                    view.status.brightness
                })
                .unwrap();
            dispatch(
                cx,
                any_win,
                mouse_move(Some(MouseButton::Left), b_right, b_y),
            );
            dispatch(cx, any_win, mouse_up(MouseButton::Left, b_right, b_y));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.brightness_slider.is_dragging());
                assert!(
                    view.status.brightness > b_low + 0.4,
                    "dragging brightness slider right must increase brightness ({} -> {})",
                    b_low,
                    view.status.brightness
                );
            });

            // 2. Volume slider drag + Mute toggle.
            let (v_rect, m_rect) = handle
                .update(cx, |view, _, _| {
                    let rects = view.test_rects.borrow();
                    (
                        *rects.get("cc-volume-slider").unwrap(),
                        *rects.get("cc-mute-toggle").unwrap(),
                    )
                })
                .unwrap();
            let v_y = f32::from(v_rect.origin.y) + f32::from(v_rect.size.height) * 0.5;
            let v_mid = f32::from(v_rect.origin.x) + f32::from(v_rect.size.width) * 0.75;
            dispatch(cx, any_win, mouse_down(MouseButton::Left, v_mid, v_y));
            dispatch(cx, any_win, mouse_up(MouseButton::Left, v_mid, v_y));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.volume_slider.is_dragging());
                assert!(!view.status.muted);
                assert!(view.status.volume > 0.5);
            });

            let (mx, my) = rect_center(m_rect);
            dispatch(cx, any_win, mouse_down(MouseButton::Left, mx, my));
            let _ = handle.update(cx, |view, _, _| {
                assert!(view.status.muted);
                assert_eq!(view.volume_slider.value, 0.0);
            });
            dispatch(cx, any_win, mouse_down(MouseButton::Left, mx, my));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.status.muted);
                assert!(view.volume_slider.value > 0.0);
            });

            // 3. SDK widget click action executes script and updates widget state live.
            let (wx, wy) = handle
                .update(cx, |view, _, _| {
                    rect_center(*view.test_rects.borrow().get("cc-sdk-tile-0").unwrap())
                })
                .unwrap();
            dispatch(cx, any_win, mouse_down(MouseButton::Left, wx, wy));
            let mut widget_activated = false;
            for _ in 0..30 {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                let ok = handle
                    .update(cx, |view, _, _| {
                        view.custom_widgets
                            .first()
                            .is_some_and(|w| w.active && w.subtitle == "Awake")
                    })
                    .unwrap();
                if ok {
                    widget_activated = true;
                    break;
                }
            }
            assert!(
                widget_activated,
                "clicking SDK widget tile must invoke plugin action and update state"
            );

            // 4. Display sub-pane Kelvin slider drag.
            let _ = handle.update(cx, |view, _, cx| {
                view.navigate_pane(ActivePane::Display);
                cx.notify();
            });
            settle_draw(cx, any_win).await;
            let k_rect = handle
                .update(cx, |view, _, _| {
                    *view.test_rects.borrow().get("cc-kelvin-slider").unwrap()
                })
                .unwrap();
            let k_y = f32::from(k_rect.origin.y) + f32::from(k_rect.size.height) * 0.5;
            let k_left = f32::from(k_rect.origin.x) + 12.0;
            let k_right = f32::from(k_rect.origin.x) + f32::from(k_rect.size.width) - 12.0;
            dispatch(cx, any_win, mouse_down(MouseButton::Left, k_left, k_y));
            let k_cool = handle
                .update(cx, |view, _, _| view.status.night_shift_kelvin)
                .unwrap();
            dispatch(
                cx,
                any_win,
                mouse_move(Some(MouseButton::Left), k_right, k_y),
            );
            dispatch(cx, any_win, mouse_up(MouseButton::Left, k_right, k_y));
            let _ = handle.update(cx, |view, _, _| {
                assert!(!view.kelvin_slider.is_dragging());
                assert!(view.status.night_shift_enabled);
                assert!(
                    view.status.night_shift_kelvin + 1000 < k_cool,
                    "dragging Kelvin slider right (Cool -> Warm) must lower color temperature ({} -> {})",
                    k_cool,
                    view.status.night_shift_kelvin
                );
            });

            // 5. DND preset selection via clicking all 4 preset rows highlights the active checkmark.
            let expected_presets = [
                ("cc-dnd-preset-0", DndPreset::ForOneHour, true, true),
                ("cc-dnd-preset-1", DndPreset::UntilEvening, true, true),
                ("cc-dnd-preset-2", DndPreset::Indefinite, true, false),
                ("cc-dnd-preset-3", DndPreset::Off, false, false),
            ];
            for (row_key, preset, expect_enabled, expect_until_pos) in expected_presets {
                let _ = handle.update(cx, |view, _, cx| {
                    view.navigate_pane(ActivePane::Dnd);
                    cx.notify();
                });
                settle_draw(cx, any_win).await;
                let (px_pt, py_pt) = handle
                    .update(cx, |view, _, _| {
                        rect_center(*view.test_rects.borrow().get(row_key).unwrap())
                    })
                    .unwrap();
                dispatch(cx, any_win, mouse_down(MouseButton::Left, px_pt, py_pt));
                let _ = handle.update(cx, |view, _, _| {
                    assert_eq!(view.status.dnd_enabled, expect_enabled);
                    assert_eq!(view.status.dnd_until > 0, expect_until_pos);
                    assert!(
                        view.is_dnd_preset_active(preset),
                        "{preset:?} must be highlighted as active after clicking {row_key}"
                    );
                    for other in [
                        DndPreset::ForOneHour,
                        DndPreset::UntilEvening,
                        DndPreset::Indefinite,
                        DndPreset::Off,
                    ] {
                        if other != preset {
                            assert!(!view.is_dnd_preset_active(other));
                        }
                    }
                });
            }

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get());
    let _ = fs::remove_dir_all(&tmp);
}

fn mod_key(key: &str, modifiers: Modifiers) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    })
}

#[test]
fn wifi_password_prompt_supports_haiku_alt_v_paste_and_alt_a_select_all() {
    let tmp = std::env::temp_dir().join(format!("renku-cc-altv-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();
    let layout_path = tmp.join("layout.json");

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_POPOVER_WIDTH), px(BASE_POPOVER_HEIGHT)),
            cx,
        );
        let passed_win = passed_app.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                ..Default::default()
            },
            move |window, cx| {
                let theme = HaikuTheme::light();
                let catalog = Catalog::for_locale("en");
                cx.new(|cx| {
                    let mut v = ControlCenterView::new(
                        theme,
                        catalog,
                        ControlCenterConfig {
                            dismiss_on_blur: false,
                            popover_width: BASE_POPOVER_WIDTH,
                            initial_pane: ActivePane::Wifi,
                            layout_path: Some(layout_path),
                        },
                        window,
                        cx,
                    );
                    v.wifi_networks = vec![WifiNetwork {
                        ssid: "CorpNet".to_string(),
                        bssid: "aa:bb:cc:dd:ee:ff".to_string(),
                        signal: 84,
                        encrypted: true,
                        connected: false,
                        auth_label: "WPA2".to_string(),
                    }];
                    v.wifi_password_ssid = Some("CorpNet".to_string());
                    v
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();
            settle_draw(cx, any_win).await;

            // Haiku native Alt+V pastes clipboard text into Wi-Fi password field.
            cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("HaikuPass1".to_string()));
            });
            dispatch(
                cx,
                any_win,
                mod_key(
                    "v",
                    Modifiers {
                        alt: true,
                        ..Modifiers::default()
                    },
                ),
            );
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.text(), "HaikuPass1");
            });

            // Haiku native Alt+A selects all, then Alt+V replaces the password.
            dispatch(
                cx,
                any_win,
                mod_key(
                    "a",
                    Modifiers {
                        alt: true,
                        ..Modifiers::default()
                    },
                ),
            );
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.selected_text(), "HaikuPass1");
            });

            cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("Replaced99".to_string()));
            });
            dispatch(
                cx,
                any_win,
                mod_key(
                    "v",
                    Modifiers {
                        alt: true,
                        ..Modifiers::default()
                    },
                ),
            );
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.text(), "Replaced99");
            });

            // Ctrl+V also continues to paste.
            dispatch(
                cx,
                any_win,
                mod_key(
                    "v",
                    Modifiers {
                        control: true,
                        ..Modifiers::default()
                    },
                ),
            );
            let _ = handle.update(cx, |view, _, _| {
                assert_eq!(view.wifi_password_input.text(), "Replaced99Replaced99");
            });

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_help_flag_detection_handles_short_and_long_flags() {
    assert!(crate::is_help_flag(&[
        "ControlCenter".to_string(),
        "--help".to_string()
    ]));
    assert!(crate::is_help_flag(&[
        "ControlCenter".to_string(),
        "-h".to_string()
    ]));
    assert!(!crate::is_help_flag(&[
        "ControlCenter".to_string(),
        "--pane=wifi".to_string()
    ]));
    assert!(crate::CONTROL_CENTER_USAGE.contains("--pane="));
    assert!(crate::CONTROL_CENTER_USAGE.contains("--keep-open"));
}
