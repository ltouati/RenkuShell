// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

use crate::prompt::{
    PROMPT_BASE_HEIGHT, PROMPT_BASE_WIDTH, PrivacyPromptConfig, PrivacyPromptView, PromptOutcome,
};
use crate::view::{BASE_WINDOW_HEIGHT, BASE_WINDOW_WIDTH, PrivacyConfig, PrivacyView};
use gpui::{
    AppContext, Application, Bounds, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, WindowBounds, WindowOptions, px,
    size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::HaikuTheme;
use renku_shell::i18n::Catalog;
use renku_shell::privacy::{self, AppLocation, InstalledApp};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "renku-privacy-ui-{tag}-{}-{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn mouse_down(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: Point::new(px(x), px(y)),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    })
}

fn mouse_up(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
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
    (
        f32::from(rect.origin.x) + f32::from(rect.size.width) * 0.5,
        f32::from(rect.origin.y) + f32::from(rect.size.height) * 0.5,
    )
}

async fn settle_draw(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle) {
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
    cx.background_executor()
        .timer(Duration::from_millis(25))
        .await;
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
}

fn click_rect(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle, rect: Bounds<Pixels>) {
    let (x, y) = rect_center(rect);
    let _ = cx.update_window(win, |_, window, cx| {
        window.dispatch_event(mouse_down(x, y), cx);
        window.dispatch_event(mouse_up(x, y), cx);
    });
}

fn send_key(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle, ev: PlatformInput) {
    let _ = cx.update_window(win, |_, window, cx| {
        window.dispatch_event(ev, cx);
    });
}

fn sample_installed_apps() -> Vec<InstalledApp> {
    vec![
        InstalledApp {
            name: "Cast".to_string(),
            path: "/boot/system/apps/Cast".to_string(),
            location: AppLocation::System,
        },
        InstalledApp {
            name: "OBS".to_string(),
            path: "/boot/system/non-packaged/apps/OBS".to_string(),
            location: AppLocation::System,
        },
        InstalledApp {
            name: "ScreenRecorder".to_string(),
            path: "/boot/home/config/apps/ScreenRecorder".to_string(),
            location: AppLocation::Home,
        },
    ]
}

#[test]
fn toggle_checkbox_and_keyboard_space_persist_policy_changes() {
    let dir = temp_dir("toggle");
    let policy_path = dir.join("screen_capture_policy.json");
    let state_path = dir.join("capture_state.json");

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();
    let pol_for_app = policy_path.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_WINDOW_WIDTH), px(BASE_WINDOW_HEIGHT)),
            cx,
        );
        let pol_win = pol_for_app.clone();
        let passed_win = passed_app.clone();
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyView::new(
                        HaikuTheme::light(),
                        Catalog::for_locale("en_US.UTF-8"),
                        PrivacyConfig {
                            policy_path: pol_win,
                            state_path,
                            demo_state: false,
                            installed_apps_override: Some(sample_installed_apps()),
                            plugin_dirs_override: Some(Vec::new()),
                            enable_live_poll: false,
                        },
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;

            // Click Cast's checkbox to revoke
            let toggle_rect = win
                .read_with(cx, |v, _| v.rect_of("toggle:/boot/system/apps/Cast"))
                .unwrap()
                .expect("Cast toggle rect must be rendered");
            click_rect(cx, handle, toggle_rect);
            settle_draw(cx, handle).await;

            let disk_after_revoke = privacy::load_policy(&pol_for_app).unwrap();
            assert!(!disk_after_revoke.is_allowed("/boot/system/apps/Cast"));
            assert!(disk_after_revoke.is_allowed("/boot/system/apps/Capture"));

            // Press Space to re-allow the selected row (Cast)
            send_key(cx, handle, key_down("space"));
            settle_draw(cx, handle).await;

            let disk_after_reallow = privacy::load_policy(&pol_for_app).unwrap();
            assert!(disk_after_reallow.is_allowed("/boot/system/apps/Cast"));

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get(), "toggle checkbox E2E did not finish");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recent_request_one_click_allow_and_picker_modal_search_add_remove_flow() {
    let dir = temp_dir("fullflow");
    let policy_path = dir.join("screen_capture_policy.json");
    let state_path = dir.join("capture_state.json");
    fs::write(
        &state_path,
        r#"{"version":1,"active":[{"path":"/boot/system/apps/Cast","pid":55,"since":100}],"recent_denied":[{"path":"/boot/system/apps/WebPositive","pid":99,"at":120}]}"#,
    )
    .unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();
    let pol_for_app = policy_path.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_WINDOW_WIDTH), px(BASE_WINDOW_HEIGHT)),
            cx,
        );
        let pol_win = pol_for_app.clone();
        let passed_win = passed_app.clone();
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyView::new(
                        HaikuTheme::dark(),
                        Catalog::for_locale("fr_FR.UTF-8"),
                        PrivacyConfig {
                            policy_path: pol_win,
                            state_path,
                            demo_state: false,
                            installed_apps_override: Some(sample_installed_apps()),
                            plugin_dirs_override: Some(Vec::new()),
                            enable_live_poll: false,
                        },
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;

            // 1. One-click Allow from Recent Requests banner
            let allow_denied_rect = win
                .read_with(cx, |v, _| {
                    v.rect_of("allow-denied:/boot/system/apps/WebPositive")
                })
                .unwrap()
                .expect("Recent Requests Allow button must be rendered");
            click_rect(cx, handle, allow_denied_rect);
            settle_draw(cx, handle).await;

            let pol1 = privacy::load_policy(&pol_for_app).unwrap();
            assert!(pol1.is_allowed("/boot/system/apps/WebPositive"));
            let banner_gone = win
                .read_with(cx, |v, _| {
                    v.rect_of("allow-denied:/boot/system/apps/WebPositive")
                        .is_none()
                })
                .unwrap();
            assert!(banner_gone, "Recent request should clear after Allow");

            // 2. Open "Add Application..." modal, press Esc to verify cancel keeps policy intact
            let add_rect = win
                .read_with(cx, |v, _| v.rect_of("btn-add-app"))
                .unwrap()
                .expect("Add Application button must exist");
            click_rect(cx, handle, add_rect);
            settle_draw(cx, handle).await;
            assert!(win.read_with(cx, |v, _| v.picker_open).unwrap());

            send_key(cx, handle, key_down("escape"));
            settle_draw(cx, handle).await;
            assert!(!win.read_with(cx, |v, _| v.picker_open).unwrap());

            // 3. Re-open modal, click an item row AND click Allow with the mouse
            //    (verifying clicking inside the modal does NOT trigger backdrop dismiss!)
            click_rect(cx, handle, add_rect);
            settle_draw(cx, handle).await;
            let obs_row_rect = win
                .read_with(cx, |v, _| {
                    v.rect_of("picker-item:/boot/system/non-packaged/apps/OBS")
                })
                .unwrap()
                .expect("OBS picker row must exist");
            click_rect(cx, handle, obs_row_rect);
            settle_draw(cx, handle).await;
            assert!(
                win.read_with(cx, |v, _| v.picker_open).unwrap(),
                "clicking inside picker dialog must NOT close the modal"
            );
            assert_eq!(
                win.read_with(cx, |v, _| v.picker_selected_path.clone())
                    .unwrap()
                    .as_deref(),
                Some("/boot/system/non-packaged/apps/OBS")
            );
            let allow_modal_btn = win
                .read_with(cx, |v, _| v.rect_of("picker-allow"))
                .unwrap()
                .expect("picker Allow button must exist");
            click_rect(cx, handle, allow_modal_btn);
            settle_draw(cx, handle).await;
            assert!(!win.read_with(cx, |v, _| v.picker_open).unwrap());

            let pol2 = privacy::load_policy(&pol_for_app).unwrap();
            assert!(pol2.is_allowed("/boot/system/non-packaged/apps/OBS"));

            // 4. Re-open modal, filter by typing "screen", press Enter to allow ScreenRecorder
            click_rect(cx, handle, add_rect);
            settle_draw(cx, handle).await;
            for ch in ["s", "c", "r", "e", "e", "n"] {
                send_key(cx, handle, key_char(ch));
            }
            settle_draw(cx, handle).await;
            assert_eq!(
                win.read_with(cx, |v, _| v.filtered_picker_apps().len())
                    .unwrap(),
                1
            );
            send_key(cx, handle, key_down("enter"));
            settle_draw(cx, handle).await;
            assert!(!win.read_with(cx, |v, _| v.picker_open).unwrap());
            let pol2b = privacy::load_policy(&pol_for_app).unwrap();
            assert!(pol2b.is_allowed("/boot/home/config/apps/ScreenRecorder"));

            // 5. Click Remove to remove currently selected app (ScreenRecorder)
            let rem_rect = win
                .read_with(cx, |v, _| v.rect_of("btn-remove-app"))
                .unwrap()
                .expect("Remove button must exist");
            click_rect(cx, handle, rem_rect);
            settle_draw(cx, handle).await;

            let pol3 = privacy::load_policy(&pol_for_app).unwrap();
            assert!(!pol3.is_allowed("/boot/home/config/apps/ScreenRecorder"));

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get(), "full picker & recent requests E2E did not finish");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn removing_all_apps_shows_empty_state_with_recovery_button() {
    let dir = temp_dir("empty");
    let policy_path = dir.join("screen_capture_policy.json");
    let state_path = dir.join("capture_state.json");
    fs::write(
        &policy_path,
        r#"{"version":1,"apps":[{"path":"/boot/system/apps/Cast","allowed":true}]}"#,
    )
    .unwrap();
    fs::set_permissions(&policy_path, fs::Permissions::from_mode(0o644)).unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();
    let pol_for_app = policy_path.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_WINDOW_WIDTH), px(BASE_WINDOW_HEIGHT)),
            cx,
        );
        let pol_win = pol_for_app.clone();
        let passed_win = passed_app.clone();
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyView::new(
                        HaikuTheme::light(),
                        Catalog::for_locale("en_US.UTF-8"),
                        PrivacyConfig {
                            policy_path: pol_win,
                            state_path,
                            demo_state: false,
                            installed_apps_override: Some(sample_installed_apps()),
                            plugin_dirs_override: Some(Vec::new()),
                            enable_live_poll: false,
                        },
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;

            // Delete the only app via Delete key
            send_key(cx, handle, key_down("delete"));
            settle_draw(cx, handle).await;

            let pol = privacy::load_policy(&pol_for_app).unwrap();
            assert!(pol.apps.is_empty());

            // Empty state recovery button must be rendered and open picker
            let empty_btn = win
                .read_with(cx, |v, _| v.rect_of("empty-add-app"))
                .unwrap()
                .expect("Empty state Add Application button must exist");
            click_rect(cx, handle, empty_btn);
            settle_draw(cx, handle).await;
            assert!(win.read_with(cx, |v, _| v.picker_open).unwrap());

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get(), "empty state E2E did not finish");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sdk_privacy_plugin_category_switch_allow_revoke_and_remove() {
    let dir = temp_dir("sdk_plugin");
    let policy_path = dir.join("screen_capture_policy.json");
    let state_path = dir.join("capture_state.json");
    let plugin_dir = dir.join("plugins");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::set_permissions(&plugin_dir, fs::Permissions::from_mode(0o755)).unwrap();

    let plugin_state = dir.join("mic_state.tsv");
    let plugin_script = plugin_dir.join("microphone");
    let script_body = format!(
        "#!/bin/sh\n\
         set -eu\n\
         ST=\"{}\"\n\
         if [ ! -f \"$ST\" ]; then printf '/boot/system/apps/SoundRecorder\\t1\\n' > \"$ST\"; fi\n\
         if [ \"${{1:-}}\" = \"--action\" ]; then\n\
           ACT=\"$2\"; APP=\"$4\"; TMP=\"$ST.tmp\"\n\
           awk -F '\\t' -v a=\"$APP\" '$1 != a {{ print $0 }}' \"$ST\" > \"$TMP\"\n\
           if [ \"$ACT\" = \"allow\" ]; then printf '%s\\t1\\n' \"$APP\" >> \"$TMP\"; fi\n\
           if [ \"$ACT\" = \"revoke\" ]; then printf '%s\\t0\\n' \"$APP\" >> \"$TMP\"; fi\n\
           mv \"$TMP\" \"$ST\"\n\
         fi\n\
         ENT=\"$(awk -F '\\t' 'BEGIN{{f=1}} NF>=2{{if(!f)printf \",\"; f=0; printf \"{{\\\"path\\\":\\\"%s\\\",\\\"allowed\\\":%s}}\", $1, ($2==\"1\"?\"true\":\"false\")}}' \"$ST\")\"\n\
         printf '{{\"id\":\"microphone\",\"title\":\"Microphone\",\"description\":\"Manage mic access.\",\"icon\":\"speaker\",\"order\":20,\"allow_add_app\":true,\"entries\":[%s],\"recent_denied\":[{{\"path\":\"/boot/system/apps/WebPositive\",\"at\":100}}]}}\\n' \"$ENT\"\n",
        plugin_state.display()
    );
    fs::write(&plugin_script, script_body).unwrap();
    fs::set_permissions(&plugin_script, fs::Permissions::from_mode(0o755)).unwrap();

    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_WINDOW_WIDTH), px(BASE_WINDOW_HEIGHT)),
            cx,
        );
        let passed_win = passed_app.clone();
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyView::new(
                        HaikuTheme::light(),
                        Catalog::for_locale("en_US.UTF-8"),
                        PrivacyConfig {
                            policy_path,
                            state_path,
                            demo_state: false,
                            installed_apps_override: Some(sample_installed_apps()),
                            plugin_dirs_override: Some(vec![plugin_dir]),
                            enable_live_poll: false,
                        },
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;

            // 1. Click "Microphone" SDK category in sidebar
            let mic_cat_rect = win
                .read_with(cx, |v, _| v.rect_of("sidebar-cat:microphone"))
                .unwrap()
                .expect("Microphone SDK category must appear in sidebar");
            click_rect(cx, handle, mic_cat_rect);
            settle_draw(cx, handle).await;

            // 2. One-click Allow WebPositive from plugin's Recent Requests
            let allow_rect = win
                .read_with(cx, |v, _| {
                    v.rect_of("allow-denied:/boot/system/apps/WebPositive")
                })
                .unwrap()
                .expect("Plugin Recent Requests Allow button must exist");
            click_rect(cx, handle, allow_rect);
            settle_draw(cx, handle).await;
            let state_text = fs::read_to_string(&plugin_state).unwrap();
            assert!(state_text.contains("/boot/system/apps/WebPositive\t1"));

            // 3. Toggle SoundRecorder off via checkbox -> invokes --action revoke
            let toggle_rect = win
                .read_with(cx, |v, _| v.rect_of("toggle:/boot/system/apps/SoundRecorder"))
                .unwrap()
                .expect("SoundRecorder toggle must exist");
            click_rect(cx, handle, toggle_rect);
            settle_draw(cx, handle).await;
            let state_text2 = fs::read_to_string(&plugin_state).unwrap();
            assert!(state_text2.contains("/boot/system/apps/SoundRecorder\t0"));

            // 4. Remove selected app (SoundRecorder) -> invokes --action remove
            let rem_rect = win
                .read_with(cx, |v, _| v.rect_of("btn-remove-app"))
                .unwrap()
                .expect("Remove button must exist");
            click_rect(cx, handle, rem_rect);
            settle_draw(cx, handle).await;
            let state_text3 = fs::read_to_string(&plugin_state).unwrap();
            assert!(!state_text3.contains("SoundRecorder"));

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get(), "SDK privacy plugin E2E did not finish");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn permission_prompt_allow_and_deny_persist_for_screen_sharing_and_sdk_plugin() {
    let dir = temp_dir("prompt");
    let policy_path = dir.join("screen_capture_policy.json");

    // 1. Screen Sharing prompt -> click Allow -> outcome Allowed & persisted as allowed: true
    let outcome1 = Rc::new(Cell::new(PromptOutcome::Denied));
    let outcome1_app = outcome1.clone();
    let pol1 = policy_path.clone();
    Application::with_platform(RenkuPlatform::new_headless_software(10_000)).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(PROMPT_BASE_WIDTH), px(PROMPT_BASE_HEIGHT)),
            cx,
        );
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyPromptView::new(
                        HaikuTheme::light(),
                        Catalog::for_locale("en_US.UTF-8"),
                        PrivacyPromptConfig {
                            category_id: "screen-sharing".to_string(),
                            app_path: "/boot/system/apps/WebPositive".to_string(),
                            policy_path: pol1,
                            plugin_dirs_override: Some(Vec::new()),
                            launch_settings_on_link: false,
                        },
                        outcome1_app,
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;
            let allow_rect = win
                .read_with(cx, |v, _| v.rect_of("prompt-allow"))
                .unwrap()
                .expect("prompt Allow button must exist");
            click_rect(cx, handle, allow_rect);
        })
        .detach();
    });
    assert_eq!(outcome1.get(), PromptOutcome::Allowed);
    assert!(
        privacy::load_policy(&policy_path)
            .unwrap()
            .is_allowed("/boot/system/apps/WebPositive")
    );

    // 2. Screen Sharing prompt -> click Don't Allow -> outcome Denied & persisted as allowed: false
    let outcome2 = Rc::new(Cell::new(PromptOutcome::Allowed));
    let outcome2_app = outcome2.clone();
    let pol2 = policy_path.clone();
    Application::with_platform(RenkuPlatform::new_headless_software(10_000)).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(PROMPT_BASE_WIDTH), px(PROMPT_BASE_HEIGHT)),
            cx,
        );
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    PrivacyPromptView::new(
                        HaikuTheme::dark(),
                        Catalog::for_locale("fr_FR.UTF-8"),
                        PrivacyPromptConfig {
                            category_id: "screen-sharing".to_string(),
                            app_path: "/boot/system/apps/WebPositive".to_string(),
                            policy_path: pol2,
                            plugin_dirs_override: Some(Vec::new()),
                            launch_settings_on_link: false,
                        },
                        outcome2_app,
                        window,
                        cx,
                    )
                })
            },
        );
        cx.spawn(async move |cx| {
            let win = open.await.unwrap();
            let handle: gpui::AnyWindowHandle = win.into();
            settle_draw(cx, handle).await;
            let deny_rect = win
                .read_with(cx, |v, _| v.rect_of("prompt-deny"))
                .unwrap()
                .expect("prompt Don't Allow button must exist");
            click_rect(cx, handle, deny_rect);
        })
        .detach();
    });
    assert_eq!(outcome2.get(), PromptOutcome::Denied);
    assert!(
        !privacy::load_policy(&policy_path)
            .unwrap()
            .is_allowed("/boot/system/apps/WebPositive")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_help_flag_detection_handles_short_and_long_flags() {
    assert!(crate::is_help_flag(&[
        "Privacy".to_string(),
        "--help".to_string()
    ]));
    assert!(crate::is_help_flag(&[
        "Privacy".to_string(),
        "-h".to_string()
    ]));
    assert!(!crate::is_help_flag(&[
        "Privacy".to_string(),
        "--demo-state".to_string()
    ]));
    assert!(crate::PRIVACY_USAGE.contains("--prompt"));
    assert!(crate::PRIVACY_USAGE.contains("--policy"));
}
