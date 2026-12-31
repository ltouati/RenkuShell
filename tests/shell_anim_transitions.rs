// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AbsoluteLength, DefiniteLength, Length, Styled, div};
use renku_kit::animation::{Animated, MotionKind};
use renku_shell::shell_anim::{
    PaneNavDirection, PaneNavState, drawer_appear_motion, drawer_appear_transition,
    meter_fill_motion, pane_motion, pane_transition, popover_appear_transition,
    section_reveal_motion, section_reveal_transition, toggle_bg_motion,
};

#[test]
fn pane_nav_state_tracks_initial_forward_back_and_ignores_noop() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum DemoPane {
        Root,
        Wifi,
        Bluetooth,
    }

    let mut nav = PaneNavState::new(DemoPane::Root, DemoPane::Root);
    assert_eq!(nav.current(), DemoPane::Root);
    assert_eq!(nav.generation(), 0);
    assert_eq!(nav.direction(), PaneNavDirection::Initial);

    // Navigating to the same pane is a no-op (does not replay transition)
    assert!(!nav.navigate(DemoPane::Root));
    assert_eq!(nav.generation(), 0);

    // Pushing into a sub-pane bumps generation with Forward direction
    assert!(nav.navigate(DemoPane::Wifi));
    assert_eq!(nav.current(), DemoPane::Wifi);
    assert_eq!(nav.generation(), 1);
    assert_eq!(nav.direction(), PaneNavDirection::Forward);

    // Switching sibling sub-pane also pushes Forward
    assert!(nav.navigate(DemoPane::Bluetooth));
    assert_eq!(nav.generation(), 2);
    assert_eq!(nav.direction(), PaneNavDirection::Forward);

    // Returning to root bumps generation with Back direction
    assert!(nav.navigate(DemoPane::Root));
    assert_eq!(nav.current(), DemoPane::Root);
    assert_eq!(nav.generation(), 3);
    assert_eq!(nav.direction(), PaneNavDirection::Back);

    // Launching directly on a non-root pane (e.g. `--pane=wifi`) starts Initial and pops Back
    let mut direct = PaneNavState::new(DemoPane::Root, DemoPane::Wifi);
    assert_eq!(direct.direction(), PaneNavDirection::Initial);
    assert_eq!(direct.generation(), 0);
    assert!(!direct.navigate(DemoPane::Wifi));
    assert_eq!(direct.generation(), 0);
    assert!(direct.navigate(DemoPane::Root));
    assert_eq!(direct.direction(), PaneNavDirection::Back);
    assert_eq!(direct.generation(), 1);
}

#[test]
fn pane_and_surface_transitions_apply_expected_directional_offsets() {
    let px_val = |len: Option<Length>| -> f32 {
        match len {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))) => {
                p.as_f32()
            }
            _ => 0.0,
        }
    };

    // Initial Control Center popover drops slightly from above and stays legible on Frame 0
    let mut init_el = pane_transition(PaneNavDirection::Initial).apply(div(), 0.0, true);
    assert!(px_val(init_el.style().inset.top) < 0.0);
    assert!((0.44..=0.46).contains(&init_el.style().opacity.unwrap()));
    assert!(pane_motion(PaneNavDirection::Initial).warmup_frame_count() >= 1);

    // Forward push into sub-pane enters from trailing edge without dropping to blank 0% opacity
    let mut fwd_el = pane_transition(PaneNavDirection::Forward).apply(div(), 0.0, true);
    assert!(px_val(fwd_el.style().inset.left) > 0.0);
    assert!((0.54..=0.56).contains(&fwd_el.style().opacity.unwrap()));

    // Back pop to Main enters from leading edge without dropping to blank 0% opacity
    let mut back_el = pane_transition(PaneNavDirection::Back).apply(div(), 0.0, true);
    assert!(px_val(back_el.style().inset.left) < 0.0);
    assert!((0.54..=0.56).contains(&back_el.style().opacity.unwrap()));

    // Notification Center drawer enters from trailing edge with non-zero starting opacity
    let mut drawer_el = drawer_appear_transition().apply(div(), 0.0, true);
    assert!(px_val(drawer_el.style().inset.left) > 0.0);
    assert!((0.44..=0.46).contains(&drawer_el.style().opacity.unwrap()));
    assert!(drawer_appear_motion().warmup_frame_count() >= 1);

    // Section reveal starts legible at 0.45 and settles cleanly to identity at progress 1.0
    let mut sec_start = section_reveal_transition().apply(div(), 0.0, true);
    assert!((0.44..=0.46).contains(&sec_start.style().opacity.unwrap()));
    let mut sec_done = section_reveal_transition().apply(div(), 1.0, true);
    assert_eq!(sec_done.style().opacity, Some(1.0));
    assert!(sec_done.style().inset.top.is_none());

    let mut pop_done = popover_appear_transition().apply(div(), 1.0, true);
    assert_eq!(pop_done.style().opacity, Some(1.0));

    // All preset motions are non-instant and settle immediately under reduce_motion = true
    let now = Instant::now();
    for motion in [
        pane_motion(PaneNavDirection::Initial),
        pane_motion(PaneNavDirection::Forward),
        pane_motion(PaneNavDirection::Back),
        drawer_appear_motion(),
        section_reveal_motion(),
        toggle_bg_motion(),
        meter_fill_motion(),
    ] {
        assert_ne!(motion.kind(), MotionKind::Instant);
        let mut anim = Animated::new(0.0_f32);
        anim.animate_to(1.0, motion);
        assert_eq!(anim.sample_at(now, true), 1.0);
        assert!(anim.is_settled());
    }
}

#[test]
fn window_slide_controller_slides_in_from_closest_edge_and_dismisses_cleanly() {
    use gpui::{
        AppContext, Application, Bounds, Context, IntoElement, Render, Window, WindowBounds,
        WindowKind, WindowOptions, point, px, size,
    };
    use renku_shell::anchor::{
        DeskbarLocation, DesktopLayout, ScreenEdge, closest_screen_edge, compute_popover_rect,
        shell_popover_window_flags, slide_start_origin,
    };
    use renku_shell::shell_anim::WindowSlideController;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    struct DummySlideView;
    impl Render for DummySlideView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    let layout = DesktopLayout {
        screen_width: 1440.0,
        screen_height: 900.0,
        deskbar_location: DeskbarLocation::Bottom,
        deskbar_left: 0.0,
        deskbar_top: 860.0,
        deskbar_right: 1439.0,
        deskbar_bottom: 899.0,
        deskbar_expanded: true,
    };
    let target = compute_popover_rect(layout, 360.0, 440.0);
    let edge = closest_screen_edge(layout, target);
    assert_eq!(edge, ScreenEdge::Right);
    let start = slide_start_origin(layout, target, edge);
    assert_eq!(start, (1440.0, target.y));

    let platform = gpui_renku::RenkuPlatform::new_headless_software(2000);
    let platform_for_run = platform.clone();
    let landed = Rc::new(Cell::new(false));
    let landed_cb = landed.clone();

    Application::with_platform(platform).run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(start.0), px(start.1)),
                size(px(target.width), px(target.height)),
            ))),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        let plat_slide = platform_for_run.clone();
        let plat_check = platform_for_run.clone();
        let task = platform_for_run.open_window_with_flags(
            shell_popover_window_flags(),
            options,
            cx,
            move |window, cx| {
                let ctrl = WindowSlideController::new_with_durations(
                    plat_slide,
                    window.window_handle(),
                    start,
                    target,
                    32,
                    24,
                );
                ctrl.start_slide_in(cx);
                ctrl.register_external_quit_handler(cx);
                let dismiss = ctrl.dismiss_callback();
                let landed_inner = landed_cb.clone();
                let plat_after = plat_check.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    let origin = plat_check
                        .primary_window_state()
                        .map(|s| s.lock().bounds.origin)
                        .expect("window state");
                    assert_eq!(f32::from(origin.x), target.x);
                    assert_eq!(f32::from(origin.y), target.y);
                    landed_inner.set(true);
                    // Trigger idempotent slide-out dismiss (calling twice must be safe)
                    cx.update(|cx| {
                        dismiss(cx);
                        dismiss(cx);
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                    let end_origin = plat_after
                        .primary_window_state()
                        .map(|s| s.lock().bounds.origin);
                    if let Some(eo) = end_origin {
                        assert_eq!(f32::from(eo.x), start.0);
                    }
                })
                .detach();
                cx.new(|_| DummySlideView)
            },
        );
        task.detach();
    });

    assert!(landed.get(), "window must slide smoothly from Right boundary to target");
}
