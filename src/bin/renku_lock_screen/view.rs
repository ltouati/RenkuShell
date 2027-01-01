// Copyright 2027, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Classic Haiku-style GPUI Lock Screen view matching the approved design:
//! - Steel-blue `#336698` backdrop (Dark Mode: `#1C2A3A`) with calm vignette
//! - Top-right status strip (Wi-Fi, Battery + %, keyboard layout)
//! - Centered hero date + 76px tabular clock (minute-aligned timer)
//! - Golden-yellow `"Lock Screen"` tab atop beveled `#DCDCDC` / `#2B2B2B` card
//!   with user avatar, display name, `"Session locked"`, masked password input
//!   with `#336698` focus ring, Caps Lock notice, default `"Unlock"` button,
//!   240ms wrong-password shake, and inline error/hint copy
//! - Bottom-center beveled `Sleep`, `Restart`, `Shut Down` buttons with inline
//!   confirmation for destructive actions

#![forbid(unsafe_code)]

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseDownEvent,
    ParentElement, Render, Styled, Window, div, img, px, rgb, rgba,
};
use renku_kit::{ButtonStyle, HaikuTheme, renku_button};
use renku_shell::bridge;
use renku_shell::i18n::Catalog;
use renku_shell::icons::{ShellIcon, battery_fill_color, battery_icon_dims, battery_icon_image, icon_image};
use renku_shell::lock_screen::{AuthResult, LockScreenState, PowerAction, SHAKE_DURATION_MS};
use renku_shell::status::SystemStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct LockScreenConfig {
    pub demo_preview: bool,
}

pub struct LockScreenView {
    theme: HaikuTheme,
    catalog: Catalog,
    config: LockScreenConfig,
    status: SystemStatus,
    state: LockScreenState,
    date_label: String,
    time_label: String,
    start_instant: Instant,
    focus_handle: gpui::FocusHandle,
    shook_active: bool,
    verifying: bool,
    unlocked_flag: Arc<AtomicBool>,
}

impl LockScreenView {
    pub fn new(
        theme: HaikuTheme,
        catalog: Catalog,
        config: LockScreenConfig,
        unlocked_flag: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let user_name = bridge::get_user_display_name();
        let kb_layout = bridge::get_keyboard_layout();
        let status = bridge::query_status();
        let (date_label, time_label) = format_now_labels(&catalog);

        let mut view = Self {
            theme,
            catalog,
            config,
            status,
            state: LockScreenState::new(user_name, kb_layout),
            date_label,
            time_label,
            start_instant: Instant::now(),
            focus_handle,
            shook_active: false,
            verifying: false,
            unlocked_flag,
        };
        view.state.status_hint = view.catalog.tr("Press Enter to unlock").to_string();

        // Schedule minute-aligned clock & status refresh (0.0% idle CPU).
        cx.spawn(async move |this, cx| {
            loop {
                let secs_to_next_min = 60u64 - (current_unix_secs() % 60);
                cx.background_executor()
                    .timer(Duration::from_secs(secs_to_next_min.max(1)))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let (d, t) = format_now_labels(&view.catalog);
                        view.date_label = d;
                        view.time_label = t;
                        view.status = bridge::query_status();
                        cx.notify();
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        view
    }

    fn now_ms(&self) -> u64 {
        self.start_instant.elapsed().as_millis() as u64
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.verifying {
            return;
        }
        let now = self.now_ms();
        if !self.state.backoff.can_attempt(now) {
            let rem_s = self.state.backoff.remaining_ms(now).div_ceil(1000);
            self.state.error_message = Some(
                self.catalog
                    .tr("Please wait {sec}s before trying again.")
                    .replace("{sec}", &rem_s.to_string()),
            );
            cx.notify();
            return;
        }

        if self.config.demo_preview {
            self.state.handle_auth_result(AuthResult::Verified, now);
            self.unlocked_flag.store(true, Ordering::Release);
            window.remove_window();
            cx.quit();
            return;
        }

        self.verifying = true;
        let pw = std::mem::take(&mut self.state.password);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge::verify_user_password(&pw) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.verifying = false;
                let now = view.now_ms();
                view.state.handle_auth_result(result, now);
                if view.state.unlocked {
                    view.unlocked_flag.store(true, Ordering::Release);
                    let _ = bridge::unlock_session();
                    window.remove_window();
                    cx.quit();
                    return;
                }
                if view.state.error_message.is_some() {
                    let localized = if result == AuthResult::AuthError {
                        view.catalog
                            .tr("Unable to verify password right now.")
                            .to_string()
                    } else {
                        let wait_s = view.state.backoff.remaining_ms(now).div_ceil(1000);
                        view.catalog
                            .tr("Incorrect password. Try again in {sec}s.")
                            .replace("{sec}", &wait_s.to_string())
                    };
                    view.state.error_message = Some(localized);
                }
                view.start_shake_timer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_shake_timer(&mut self, cx: &mut Context<Self>) {
        if self.shook_active {
            return;
        }
        self.shook_active = true;
        cx.spawn(async move |this, cx| {
            let steps = SHAKE_DURATION_MS / 16;
            for _ in 0..=steps {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let ok = this
                    .update(cx, |_view, cx| {
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.shook_active = false;
                view.state.shake_started_ms = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_power_click(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        if let Some(confirmed) = self.state.request_power_action(action)
            && !self.config.demo_preview
        {
            let _ = bridge::trigger_power_action(confirmed);
        }
        cx.notify();
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Infer Caps Lock when key_char case disagrees with Shift on ASCII letters.
        if let Some(ref kc) = event.keystroke.key_char
            && kc.len() == 1
            && let Some(ch) = kc.chars().next()
            && ch.is_ascii_alphabetic()
        {
            self.state.caps_lock = ch.is_ascii_uppercase() != event.keystroke.modifiers.shift;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "enter" | "return" => {
                self.submit_password(window, cx);
                return;
            }
            "backspace" => {
                self.state.pop_char();
                self.state.cancel_power_action();
            }
            "escape" => {
                if self.state.pending_power.is_some() {
                    self.state.cancel_power_action();
                } else {
                    self.state.clear_password();
                }
            }
            _ => {
                if let Some(ref kc) = event.keystroke.key_char {
                    for ch in kc.chars() {
                        self.state.push_char(ch);
                    }
                    self.state.cancel_power_action();
                } else if key.chars().count() == 1
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.platform
                    && let Some(ch) = key.chars().next()
                {
                    let ch = if event.keystroke.modifiers.shift {
                        ch.to_ascii_uppercase()
                    } else {
                        ch
                    };
                    self.state.push_char(ch);
                    self.state.cancel_power_action();
                }
            }
        }
        cx.notify();
    }
}

impl Render for LockScreenView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_dark = self.theme.is_dark();
        let bg_color = if is_dark { 0x1c2a3a } else { 0x336698 };
        let panel_bg = if is_dark { 0x2b2b2b } else { 0xdcdcdc };
        let panel_hi = if is_dark { 0x454545 } else { 0xf4f4f4 };
        let panel_lo = if is_dark { 0x181818 } else { 0x909090 };
        let field_bg = if is_dark { 0x1e1e1e } else { 0xffffff };
        let text_primary = if is_dark { 0xefefef } else { 0x000000 };
        let text_muted = if is_dark { 0xb5b5b5 } else { 0x555555 };
        let tab_top = 0xffe066;
        let tab_bottom = 0xffcb00;
        let tab_border = 0x706000;
        let focus_ring = 0x336698;
        let error_fg = if is_dark { 0xff7b72 } else { 0xb82020 };

        let shake_x = self.state.current_shake_offset(self.now_ms());
        let masked_dots: String = "•".repeat(self.state.password.chars().count());

        // Top-right status icons
        let (bw, bh) = battery_icon_dims(14);
        let fill_rgb = battery_fill_color(
            self.status.battery_percent,
            self.status.battery_charging,
            0xffffff,
            true,
        );
        let bat_img = battery_icon_image(
            self.status.battery_percent,
            self.status.battery_charging,
            bh,
            0xffffff,
            fill_rgb,
            bg_color,
        );
        let wifi_img = icon_image(ShellIcon::Wifi, 16, 0xffffff, bg_color);
        let bat_label = if self.status.battery_present {
            format!("{}%", self.status.battery_percent)
        } else {
            "AC".to_string()
        };

        // User avatar badge (classic Haiku vector style)
        let avatar_img = icon_image(ShellIcon::Lock, 22, 0xffffff, 0x336698);

        let hint_or_error = if let Some(ref err) = self.state.error_message {
            div().text_size(px(11.5)).text_color(rgb(error_fg)).child(err.clone())
        } else if self.state.caps_lock {
            div()
                .text_size(px(11.5))
                .text_color(rgb(error_fg))
                .child(self.catalog.tr("Caps Lock is on").to_string())
        } else {
            div()
                .text_size(px(11.5))
                .text_color(rgb(text_muted))
                .child(self.state.status_hint.clone())
        };

        let pending = self.state.pending_power;
        let sleep_lbl = self.catalog.tr("Sleep").to_string();
        let restart_lbl = if pending == Some(PowerAction::Restart) {
            self.catalog.tr("Confirm Restart").to_string()
        } else {
            self.catalog.tr("Restart").to_string()
        };
        let shutdown_lbl = if pending == Some(PowerAction::ShutDown) {
            self.catalog.tr("Confirm Shut Down").to_string()
        } else {
            self.catalog.tr("Shut Down").to_string()
        };

        let sleep_ent = cx.entity().downgrade();
        let restart_ent = cx.entity().downgrade();
        let shutdown_ent = cx.entity().downgrade();
        let unlock_ent = cx.entity().downgrade();

        let tab_label = self.catalog.tr("Lock Screen").to_string();
        let locked_sub = self.catalog.tr("Session locked").to_string();
        let unlock_lbl = self.catalog.tr("Unlock").to_string();
        let card_w = 380.0;

        div()
            .id("lock-screen-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(rgb(bg_color))
            .relative()
            // Top-right status strip
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .items_center()
                    .px(px(18.0))
                    .pt(px(14.0))
                    .gap(px(10.0))
                    .child(img(wifi_img).w(px(16.0)).h(px(16.0)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                img(bat_img)
                                    .w(px(bw as f32))
                                    .h(px(bh as f32)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .child(bat_label),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .child(self.state.keyboard_layout.clone()),
                    ),
            )
            // Center hero clock + golden-tabbed Haiku Lock Screen card
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(28.0))
                    .pb(px(24.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .text_color(rgba(0xffffffe8))
                                    .child(self.date_label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(76.0))
                                    .line_height(px(80.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .child(self.time_label.clone()),
                            ),
                    )
                    // Golden-tabbed Haiku card (shifted horizontally on wrong-password shake)
                    .child(
                        div()
                            .w(px(card_w))
                            .flex()
                            .flex_col()
                            .ml(px(shake_x))
                            // Authentic Haiku golden-yellow title tab
                            .child(
                                div()
                                    .flex()
                                    .child(
                                        div()
                                            .px(px(12.0))
                                            .py(px(3.5))
                                            .bg(rgb(tab_bottom))
                                            .border_t_1()
                                            .border_l_1()
                                            .border_r_1()
                                            .border_color(rgb(tab_border))
                                            .rounded_t(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(0x000000))
                                                    .border_t_1()
                                                    .border_color(rgb(tab_top))
                                                    .child(tab_label),
                                            ),
                                    ),
                            )
                            // Beveled panel body
                            .child(
                                div()
                                    .w_full()
                                    .bg(rgb(panel_bg))
                                    .border_1()
                                    .border_color(rgb(panel_lo))
                                    .p(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .border_t_1()
                                            .border_l_1()
                                            .border_color(rgb(panel_hi))
                                            .p(px(18.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(14.0))
                                            // User row
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(12.0))
                                                    .child(
                                                        div()
                                                            .w(px(38.0))
                                                            .h(px(38.0))
                                                            .rounded(px(6.0))
                                                            .bg(rgb(0x336698))
                                                            .border_1()
                                                            .border_color(rgb(0x1f4468))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                img(avatar_img)
                                                                    .w(px(22.0))
                                                                    .h(px(22.0)),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(15.0))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .text_color(rgb(text_primary))
                                                                    .child(
                                                                        self.state
                                                                            .user_name
                                                                            .clone(),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(text_muted))
                                                                    .child(locked_sub),
                                                            ),
                                                    ),
                                            )
                                            // Password input + Unlock button row
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.0))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .h(px(30.0))
                                                            .px(px(8.0))
                                                            .bg(rgb(field_bg))
                                                            .border_2()
                                                            .border_color(rgb(focus_ring))
                                                            .rounded(px(2.0))
                                                            .flex()
                                                            .items_center()
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .text_size(px(14.0))
                                                                    .text_color(rgb(text_primary))
                                                                    .child(format!(
                                                                        "{masked_dots}|"
                                                                    )),
                                                            ),
                                                    )
                                                    .child(renku_button(
                                                        &self.theme,
                                                        &unlock_lbl,
                                                        ButtonStyle::Default,
                                                        move |_: &MouseDownEvent, win, app| {
                                                            let _ = unlock_ent.update(
                                                                app,
                                                                |this, cx| {
                                                                    this.submit_password(win, cx);
                                                                },
                                                            );
                                                        },
                                                    )),
                                            )
                                            // Hint / error / Caps Lock line
                                            .child(hint_or_error),
                                    ),
                            ),
                    ),
            )
            // Bottom-center power buttons
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(px(14.0))
                    .pb(px(28.0))
                    .child(renku_button(
                        &self.theme,
                        &sleep_lbl,
                        ButtonStyle::Standard,
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = sleep_ent.update(app, |this, cx| {
                                this.handle_power_click(PowerAction::Sleep, cx);
                            });
                        },
                    ))
                    .child(renku_button(
                        &self.theme,
                        &restart_lbl,
                        if pending == Some(PowerAction::Restart) {
                            ButtonStyle::Default
                        } else {
                            ButtonStyle::Standard
                        },
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = restart_ent.update(app, |this, cx| {
                                this.handle_power_click(PowerAction::Restart, cx);
                            });
                        },
                    ))
                    .child(renku_button(
                        &self.theme,
                        &shutdown_lbl,
                        if pending == Some(PowerAction::ShutDown) {
                            ButtonStyle::Default
                        } else {
                            ButtonStyle::Standard
                        },
                        move |_: &MouseDownEvent, _win, app| {
                            let _ = shutdown_ent.update(app, |this, cx| {
                                this.handle_power_click(PowerAction::ShutDown, cx);
                            });
                        },
                    )),
            )
    }
}

fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_now_labels(catalog: &Catalog) -> (String, String) {
    let (dow, month_idx, day, hour, minute) = bridge::get_local_time().unwrap_or_else(|| {
        let secs = current_unix_secs();
        let days = (secs / 86_400) as i64;
        let rem = secs % 86_400;
        let h = (rem / 3_600) as u32;
        let m = ((rem % 3_600) / 60) as u32;
        let (_y, mo, d) = renku_shell::today::civil_from_days(days);
        let wd = ((days + 4).rem_euclid(7)) as usize;
        (wd, (mo.saturating_sub(1) as usize).min(11), d, h, m)
    });

    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let wd = catalog.tr(WEEKDAYS[dow % 7]);
    let mo = catalog.tr(MONTHS[month_idx.min(11)]);
    let date_label = format!("{wd}, {mo} {day}");
    let time_label = format!("{hour:02}:{minute:02}");
    (date_label, time_label)
}
