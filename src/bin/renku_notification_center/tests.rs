// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use crate::view::{BASE_DRAWER_MAX_HEIGHT, BASE_DRAWER_WIDTH, NotificationCenterView};
use gpui::{
    AppContext, Application, Bounds, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, ScrollSource, TouchPhase, WindowBounds, WindowOptions, px, size,
};
use gpui_renku::RenkuPlatform;
use renku_kit::HaikuTheme;
use renku_shell::i18n::Catalog;
use renku_shell::notifications::{NotificationFilter, NotificationItem, NotificationKind};
use renku_shell::status::current_unix_secs;
use std::cell::Cell;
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

fn scroll_pixels(x: f32, y: f32, delta_y_px: f32) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: Point::new(px(x), px(y)),
        delta: ScrollDelta::Pixels(Point::new(px(0.0), px(delta_y_px))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    })
}

fn scroll_lines(x: f32, y: f32, delta_y_lines: f32) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: Point::new(px(x), px(y)),
        delta: ScrollDelta::Lines(Point::new(0.0, delta_y_lines)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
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

fn ctrl_key(key: &str) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    })
}

fn rect_center(rect: Bounds<Pixels>) -> (f32, f32) {
    let x = f32::from(rect.origin.x) + f32::from(rect.size.width) * 0.5;
    let y = f32::from(rect.origin.y) + f32::from(rect.size.height) * 0.5;
    (x, y)
}

fn dispatch(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle, ev: PlatformInput) {
    let _ = cx.update_window(win, |_, window, cx| {
        window.dispatch_event(ev, cx);
    });
}

fn click_at(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle, x: f32, y: f32) {
    dispatch(cx, win, mouse_down(MouseButton::Left, x, y));
    dispatch(cx, win, mouse_up(MouseButton::Left, x, y));
}

fn draw(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle) {
    let _ = cx.update_window(win, |_, window, cx| {
        let _ = window.draw(cx);
    });
}

async fn settle_draw(cx: &mut gpui::AsyncApp, win: gpui::AnyWindowHandle) {
    draw(cx, win);
    draw(cx, win);
    cx.background_executor()
        .timer(Duration::from_millis(220))
        .await;
    draw(cx, win);
}

fn make_many_notifications(count: usize) -> Vec<NotificationItem> {
    let now = current_unix_secs();
    (0..count)
        .map(|i| NotificationItem {
            id: 1000 + i as i64,
            timestamp: now - (i as i64) * 30,
            kind: NotificationKind::Information,
            group: format!("App{i}"),
            title: format!("Notification {i}"),
            content: format!("Body text for notification {i}"),
            source_sig: format!("application/x-vnd.Test-App{i}"),
            source_name: format!("App{i}"),
            on_click_app: String::new(),
            read: i % 2 == 0,
        })
        .collect()
}

fn make_grouped_notifications() -> Vec<NotificationItem> {
    let now = current_unix_secs();
    vec![
        NotificationItem {
            id: 2001,
            timestamp: now - 10,
            kind: NotificationKind::Information,
            group: "Build".to_string(),
            title: "Build #103 Passed".to_string(),
            content: "Kernel compiled cleanly.".to_string(),
            source_sig: "application/x-vnd.Test-Build".to_string(),
            source_name: "Build".to_string(),
            on_click_app: String::new(),
            read: false,
        },
        NotificationItem {
            id: 2002,
            timestamp: now - 20,
            kind: NotificationKind::Information,
            group: "Build".to_string(),
            title: "Build #102 Passed".to_string(),
            content: "Kit tests green.".to_string(),
            source_sig: "application/x-vnd.Test-Build".to_string(),
            source_name: "Build".to_string(),
            on_click_app: String::new(),
            read: false,
        },
        NotificationItem {
            id: 2003,
            timestamp: now - 30,
            kind: NotificationKind::Information,
            group: "Build".to_string(),
            title: "Build #101 Passed".to_string(),
            content: "Apps built.".to_string(),
            source_sig: "application/x-vnd.Test-Build".to_string(),
            source_name: "Build".to_string(),
            on_click_app: String::new(),
            read: true,
        },
        NotificationItem {
            id: 2004,
            timestamp: now - 60,
            kind: NotificationKind::Important,
            group: "Mail".to_string(),
            title: "Release Approval".to_string(),
            content: "Ready to ship.".to_string(),
            source_sig: "application/x-vnd.Test-Mail".to_string(),
            source_name: "Mail".to_string(),
            on_click_app: String::new(),
            read: false,
        },
        NotificationItem {
            id: 2005,
            timestamp: now - 120,
            kind: NotificationKind::Information,
            group: "Chat".to_string(),
            title: "Team Standup".to_string(),
            content: "Notes posted.".to_string(),
            source_sig: "application/x-vnd.Test-Chat".to_string(),
            source_name: "Chat".to_string(),
            on_click_app: String::new(),
            read: true,
        },
    ]
}

#[test]
fn scrollbar_page_click_arrows_wheel_thumb_drag_mouse_up_out_and_keys() {
    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let quit_count = Rc::new(Cell::new(0usize));
    let passed_app = passed.clone();
    let quit_app = quit_count.clone();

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
            size(px(BASE_DRAWER_WIDTH), px(BASE_DRAWER_MAX_HEIGHT)),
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
                    NotificationCenterView::new(
                        theme,
                        catalog,
                        BASE_DRAWER_MAX_HEIGHT,
                        false,
                        false,
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();

            let _ = handle.update(cx, |view, _, cx| {
                // Prevent initial async reload from overwriting our synthetic notifications.
                view.reload_gen = view.reload_gen.wrapping_add(1);
                view.today_expanded = false;
                let items = make_many_notifications(24);
                view.snapshot.entries = items.clone();
                view.customized.entries = items;
                view.rebuild_visible_cards();
                cx.notify();
            });
            settle_draw(cx, any_win).await;

            let (visible, bar_rect, breadth, arrows_per_end) = handle
                .update(cx, |view, _, _| {
                    assert!(
                        view.scrollbar.is_scrollable(),
                        "24 items must make scrollbar scrollable"
                    );
                    let m = view.theme.metrics();
                    let rect = *view
                        .test_rects
                        .borrow()
                        .get("nc-scrollbar")
                        .expect("nc-scrollbar rect must be painted");
                    let arrows_per_end = if view.theme.double_arrows { 2.0 } else { 1.0 };
                    (
                        view.scrollbar.visible_items,
                        rect,
                        m.scrollbar_breadth,
                        arrows_per_end,
                    )
                })
                .unwrap();

            assert!((2..24).contains(&visible));
            let bar_x = f32::from(bar_rect.origin.x) + f32::from(bar_rect.size.width) * 0.5;
            let bar_top = f32::from(bar_rect.origin.y);
            let bar_bottom = bar_top + f32::from(bar_rect.size.height);
            let track_top = bar_top + arrows_per_end * breadth;
            let track_bottom = bar_bottom - arrows_per_end * breadth;

            // 1. Track page-click below thumb must advance by EXACTLY `visible` (NOT `visible²`).
            let track_below_y = track_bottom - 10.0;
            click_at(cx, any_win, bar_x, track_below_y);
            let after_page_down = handle
                .update(cx, |view, _, _| view.scrollbar.offset)
                .unwrap();
            assert_eq!(
                after_page_down, visible,
                "track page-click down must advance by visible_items ({visible}), not visible_items² (got {after_page_down})"
            );

            // 2. Redraw and track page-click above thumb -> returns to 0.
            draw(cx, any_win);
            click_at(cx, any_win, bar_x, track_top + 4.0);
            let after_page_up = handle
                .update(cx, |view, _, _| view.scrollbar.offset)
                .unwrap();
            assert_eq!(after_page_up, 0, "track page-click up must return to 0");

            // 3. Scrollbar arrow buttons: bottom down-arrow (+1) and top up-arrow (-1).
            draw(cx, any_win);
            click_at(cx, any_win, bar_x, bar_bottom - breadth * 0.5);
            assert_eq!(
                handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(),
                1,
                "down arrow button must step +1"
            );
            click_at(cx, any_win, bar_x, bar_top + breadth * 0.5);
            assert_eq!(
                handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(),
                0,
                "up arrow button must step -1"
            );

            // 4. Wheel scroll (pixels & lines).
            dispatch(cx, any_win, scroll_pixels(160.0, 300.0, -108.0));
            assert_eq!(
                handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(),
                3,
                "wheel scroll down -108px must advance by 3"
            );
            dispatch(cx, any_win, scroll_lines(160.0, 300.0, 2.0));
            assert_eq!(
                handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(),
                1,
                "wheel scroll up +2 lines must scroll back to 1"
            );

            // 5. Keyboard Up / Down / Ctrl+R.
            dispatch(cx, any_win, key_down("down"));
            assert_eq!(handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(), 2);
            dispatch(cx, any_win, key_down("up"));
            assert_eq!(handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap(), 1);

            let gen_before_reload = handle.update(cx, |v, _, _| v.reload_gen).unwrap();
            dispatch(cx, any_win, ctrl_key("r"));
            let gen_after_reload = handle
                .update(cx, |v, _, _| {
                    let g = v.reload_gen;
                    // Bump once more so async background reload doesn't clear synthetic entries below.
                    v.reload_gen = v.reload_gen.wrapping_add(1);
                    g
                })
                .unwrap();
            assert!(
                gen_after_reload > gen_before_reload,
                "Ctrl+R must trigger reload"
            );

            // 6. Thumb drag + on_mouse_up_out.
            let _ = handle.update(cx, |view, _, cx| {
                view.scrollbar.offset = 0;
                cx.notify();
            });
            draw(cx, any_win);
            let thumb_y = track_top + 10.0;
            dispatch(cx, any_win, mouse_down(MouseButton::Left, bar_x, thumb_y));
            assert!(
                handle.update(cx, |v, _, _| v.scrollbar.is_dragging()).unwrap(),
                "mouse down on scrollbar thumb must begin drag"
            );
            dispatch(
                cx,
                any_win,
                mouse_move(Some(MouseButton::Left), bar_x, thumb_y + 120.0),
            );
            assert!(
                handle.update(cx, |v, _, _| v.scrollbar.offset).unwrap() > 0,
                "dragging scrollbar thumb down must advance scroll offset"
            );
            // Release outside window bounds -> on_mouse_up_out must end drag cleanly.
            dispatch(
                cx,
                any_win,
                mouse_up(MouseButton::Left, BASE_DRAWER_WIDTH + 40.0, thumb_y + 120.0),
            );
            assert!(
                !handle.update(cx, |v, _, _| v.scrollbar.is_dragging()).unwrap(),
                "on_mouse_up_out must terminate scrollbar drag"
            );

            passed_win.set(true);
            // 7. Escape quits NotificationCenter cleanly.
            dispatch(cx, any_win, key_down("escape"));
        })
        .detach();
    });

    assert!(passed.get());
    assert_eq!(quit_count.get(), 1, "Escape must quit NotificationCenter");
}

#[test]
fn filter_tabs_group_expand_dismiss_mute_unmute_clear_dnd_and_today_toggle() {
    let platform = RenkuPlatform::new_headless_software(10_000);
    let passed = Rc::new(Cell::new(false));
    let passed_app = passed.clone();

    Application::with_platform(platform).run(move |cx| {
        let bounds = Bounds::centered(
            None,
            size(px(BASE_DRAWER_WIDTH), px(BASE_DRAWER_MAX_HEIGHT)),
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
                    NotificationCenterView::new(
                        theme,
                        catalog,
                        BASE_DRAWER_MAX_HEIGHT,
                        false,
                        false,
                        window,
                        cx,
                    )
                })
            },
        );

        cx.spawn(async move |cx| {
            let handle = open_task.await.unwrap();
            let any_win: gpui::AnyWindowHandle = handle.into();

            let _ = handle.update(cx, |view, _, cx| {
                view.reload_gen = view.reload_gen.wrapping_add(1);
                let items = make_grouped_notifications();
                view.snapshot.entries = items.clone();
                view.customized.entries = items;
                view.rebuild_visible_cards();
                cx.notify();
            });
            settle_draw(cx, any_win).await;

            // 1. Today auto-collapses when >= 3 cards are waiting; toggle expands and re-collapses cleanly.
            let (tx, ty) = handle
                .update(cx, |v, _, _| {
                    assert!(!v.today_expanded);
                    rect_center(*v.test_rects.borrow().get("nc-today-toggle").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, tx, ty);
            let _ = handle.update(cx, |v, _, _| {
                assert!(v.today_expanded);
                assert!(v.today_user_toggled);
            });
            draw(cx, any_win);
            click_at(cx, any_win, tx, ty);
            let _ = handle.update(cx, |v, _, _| assert!(!v.today_expanded));
            settle_draw(cx, any_win).await;

            // 2. DND inline preset bar: open -> select 1h -> open -> select Off.
            let (dx, dy) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-dnd-toggle").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, dx, dy);
            let _ = handle.update(cx, |v, _, _| assert!(v.show_dnd_presets));
            settle_draw(cx, any_win).await;

            let (p0x, p0y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-dnd-preset-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, p0x, p0y);
            let _ = handle.update(cx, |v, _, _| {
                assert!(v.snapshot.dnd);
                assert!(v.snapshot.dnd_until > 0);
                assert!(!v.show_dnd_presets);
            });
            draw(cx, any_win);

            click_at(cx, any_win, dx, dy);
            settle_draw(cx, any_win).await;
            let (p3x, p3y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-dnd-preset-3").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, p3x, p3y);
            let _ = handle.update(cx, |v, _, _| {
                assert!(!v.snapshot.dnd);
                assert_eq!(v.snapshot.dnd_until, 0);
                assert!(!v.show_dnd_presets);
            });
            draw(cx, any_win);

            // 3. Filter tab switching: Unread -> Important -> All.
            let (tab0, tab1, tab2) = handle
                .update(cx, |v, _, _| {
                    let r = v.test_rects.borrow();
                    (
                        rect_center(*r.get("nc-filter-tab-0").unwrap()),
                        rect_center(*r.get("nc-filter-tab-1").unwrap()),
                        rect_center(*r.get("nc-filter-tab-2").unwrap()),
                    )
                })
                .unwrap();

            click_at(cx, any_win, tab1.0, tab1.1);
            let _ = handle.update(cx, |v, _, _| {
                assert_eq!(v.filter, NotificationFilter::Unread);
                assert!(v.visible_cards.iter().all(|c| !c.item.read));
                assert_eq!(v.visible_cards.len(), 2); // Build (collapsed) + Mail
            });

            click_at(cx, any_win, tab2.0, tab2.1);
            let _ = handle.update(cx, |v, _, _| {
                assert_eq!(v.filter, NotificationFilter::Important);
                assert_eq!(v.visible_cards.len(), 1);
                assert_eq!(v.visible_cards[0].group_name, "Mail");
            });

            click_at(cx, any_win, tab0.0, tab0.1);
            let _ = handle.update(cx, |v, _, _| {
                assert_eq!(v.filter, NotificationFilter::All);
                assert_eq!(v.visible_cards.len(), 3); // Build (collapsed +2), Mail, Chat
            });
            draw(cx, any_win);

            // 4. Group expand & collapse on "Build" (card 0).
            let (gx, gy) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-group-toggle-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, gx, gy);
            let _ = handle.update(cx, |v, _, _| {
                assert!(v.expanded_groups.contains("Build"));
                assert_eq!(v.visible_cards.len(), 5);
            });
            draw(cx, any_win);
            let (gx2, gy2) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-group-toggle-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, gx2, gy2);
            let _ = handle.update(cx, |v, _, _| {
                assert!(!v.expanded_groups.contains("Build"));
                assert_eq!(v.visible_cards.len(), 3);
            });
            draw(cx, any_win);

            // 5. Single-card dismiss on card 0 (id 2001 from Build group).
            let (dis_x, dis_y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-dismiss-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, dis_x, dis_y);
            // Let slide+collapse exit animation complete and redraw.
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            draw(cx, any_win);
            let _ = handle.update(cx, |v, _, _| {
                assert!(
                    !v.snapshot.entries.iter().any(|e| e.id == 2001),
                    "dismissed card 2001 must be removed after exit animation"
                );
                assert_eq!(v.snapshot.entries.len(), 4);
            });
            draw(cx, any_win);

            // 6. Group dismiss on remaining "Build" group (ids 2002 + 2003).
            let (gd_x, gd_y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-group-dismiss-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, gd_x, gd_y);
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            draw(cx, any_win);
            let _ = handle.update(cx, |v, _, _| {
                assert!(
                    !v.snapshot.entries.iter().any(|e| e.group == "Build"),
                    "entire Build group must be removed on Dismiss Group"
                );
                assert_eq!(v.snapshot.entries.len(), 2); // Mail + Chat
            });
            draw(cx, any_win);

            // 7. Mute app ("Mail", card 0) -> Muted tab -> Unmute app.
            let (mu_x, mu_y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-mute-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, mu_x, mu_y);
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            draw(cx, any_win);
            let _ = handle.update(cx, |v, _, _| {
                assert_eq!(v.snapshot.muted_apps.len(), 1);
                assert!(!v.snapshot.entries.iter().any(|e| e.group == "Mail"));
            });
            draw(cx, any_win);

            let (mt_x, mt_y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-filter-muted").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, mt_x, mt_y);
            let _ = handle.update(cx, |v, _, _| assert!(v.show_muted_view));
            draw(cx, any_win);

            let (un_x, un_y) = handle
                .update(cx, |v, _, _| {
                    rect_center(*v.test_rects.borrow().get("nc-unmute-app-0").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, un_x, un_y);
            let _ = handle.update(cx, |v, _, _| {
                assert!(v.snapshot.muted_apps.is_empty());
                assert!(!v.show_muted_view);
            });
            draw(cx, any_win);

            // 8. Clear All removes remaining "Chat" notification cleanly.
            let (cl_x, cl_y) = handle
                .update(cx, |v, _, _| {
                    assert_eq!(v.snapshot.entries.len(), 1);
                    rect_center(*v.test_rects.borrow().get("nc-clear-all").unwrap())
                })
                .unwrap();
            click_at(cx, any_win, cl_x, cl_y);
            let _ = handle.update(cx, |v, _, _| {
                assert!(v.snapshot.entries.is_empty());
                assert!(v.visible_cards.is_empty());
            });

            passed_win.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(passed.get());
}

#[test]
fn cli_help_flag_detection_handles_short_and_long_flags() {
    assert!(crate::is_help_flag(&[
        "NotificationCenter".to_string(),
        "--help".to_string()
    ]));
    assert!(crate::is_help_flag(&[
        "NotificationCenter".to_string(),
        "-h".to_string()
    ]));
    assert!(!crate::is_help_flag(&[
        "NotificationCenter".to_string(),
        "--preview-sample".to_string()
    ]));
    assert!(crate::NOTIFICATION_CENTER_USAGE.contains("--keep-open"));
    assert!(crate::NOTIFICATION_CENTER_USAGE.contains("--preview-sample"));
}
