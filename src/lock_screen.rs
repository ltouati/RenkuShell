// Copyright 2027, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure, host-testable Lock Screen state machine, backoff policy, constant-time
//! verification helpers, and power-action confirmation state.

#![forbid(unsafe_code)]

/// Maximum password byte length accepted by the lock screen input field.
pub const MAX_PASSWORD_LEN: usize = 256;

/// Wrong-password shake animation duration in milliseconds.
pub const SHAKE_DURATION_MS: u64 = 240;

/// Exponential backoff schedule (in seconds) after consecutive failed attempts.
const BACKOFF_STEPS_SECS: [u64; 5] = [1, 2, 4, 8, 15];

/// Result of verifying a submitted password against system authentication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthResult {
    Verified,
    WrongPassword,
    NoPasswordSet,
    AuthError,
}

/// Power controls exposed along the bottom bar of the Lock Screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Sleep,
    Restart,
    ShutDown,
}

impl PowerAction {
    /// Returns true when the action is destructive and requires inline
    /// confirmation before executing from a locked session.
    pub fn requires_confirmation(self) -> bool {
        matches!(self, Self::Restart | Self::ShutDown)
    }
}

/// Tracks consecutive failed unlock attempts and enforces exponential backoff.
#[derive(Debug, Clone, Default)]
pub struct BackoffTracker {
    failed_attempts: u32,
    locked_until_ms: u64,
}

impl BackoffTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn failed_attempts(&self) -> u32 {
        self.failed_attempts
    }

    /// Computes and arms the next backoff deadline after a failed unlock.
    /// Returns the delay duration in milliseconds.
    pub fn record_failure(&mut self, now_ms: u64) -> u64 {
        let idx = (self.failed_attempts as usize).min(BACKOFF_STEPS_SECS.len() - 1);
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        let delay_ms = BACKOFF_STEPS_SECS[idx] * 1000;
        self.locked_until_ms = now_ms.saturating_add(delay_ms);
        delay_ms
    }

    /// Resets failure count and cooldown deadline after successful unlock.
    pub fn reset(&mut self) {
        self.failed_attempts = 0;
        self.locked_until_ms = 0;
    }

    /// Returns remaining cooldown in milliseconds, or `0` when unlock attempts
    /// are currently allowed.
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.locked_until_ms.saturating_sub(now_ms)
    }

    /// Returns true if an unlock attempt is permitted at `now_ms`.
    pub fn can_attempt(&self, now_ms: u64) -> bool {
        self.remaining_ms(now_ms) == 0
    }
}

/// Constant-time byte-slice comparison to avoid timing side channels.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= (ba ^ bb) as usize;
    }
    diff == 0
}

/// Computes horizontal pixel offset (in px) for the 240 ms wrong-password
/// horizontal shake animation given elapsed milliseconds since failure.
pub fn shake_offset_px(elapsed_ms: u64) -> f32 {
    if elapsed_ms >= SHAKE_DURATION_MS {
        return 0.0;
    }
    let progress = (elapsed_ms as f32) / (SHAKE_DURATION_MS as f32);
    let decay = 1.0 - progress;
    let cycles = progress * 3.0 * std::f32::consts::TAU;
    cycles.sin() * 10.0 * decay
}

/// Mutable state machine for the Lock Screen UI.
#[derive(Debug, Clone)]
pub struct LockScreenState {
    pub user_name: String,
    pub password: String,
    pub caps_lock: bool,
    pub keyboard_layout: String,
    pub status_hint: String,
    pub error_message: Option<String>,
    pub shake_started_ms: Option<u64>,
    pub pending_power: Option<PowerAction>,
    pub backoff: BackoffTracker,
    pub no_password_mode: bool,
    pub unlocked: bool,
}

impl LockScreenState {
    pub fn new(user_name: String, keyboard_layout: String) -> Self {
        Self {
            user_name,
            password: String::new(),
            caps_lock: false,
            keyboard_layout,
            status_hint: "Press Enter to unlock".to_string(),
            error_message: None,
            shake_started_ms: None,
            pending_power: None,
            backoff: BackoffTracker::new(),
            no_password_mode: false,
            unlocked: false,
        }
    }

    /// Overwrites sensitive password bytes before releasing storage.
    pub fn clear_password(&mut self) {
        self.password.clear();
    }

    /// Appends a character while enforcing `MAX_PASSWORD_LEN` and rejecting
    /// control characters.
    pub fn push_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.password.len() + ch.len_utf8() <= MAX_PASSWORD_LEN {
            self.password.push(ch);
            self.error_message = None;
        }
    }

    pub fn pop_char(&mut self) {
        self.password.pop();
        self.error_message = None;
    }

    /// Applies the outcome of a verification attempt at `now_ms`.
    pub fn handle_auth_result(&mut self, result: AuthResult, now_ms: u64) {
        self.clear_password();
        match result {
            AuthResult::Verified => {
                self.backoff.reset();
                self.error_message = None;
                self.shake_started_ms = None;
                self.unlocked = true;
            }
            AuthResult::NoPasswordSet => {
                self.no_password_mode = true;
                self.backoff.reset();
                self.error_message = None;
                self.shake_started_ms = None;
                self.unlocked = true;
            }
            AuthResult::WrongPassword => {
                let wait_ms = self.backoff.record_failure(now_ms);
                let wait_s = wait_ms.div_ceil(1000);
                self.shake_started_ms = Some(now_ms);
                self.error_message = Some(format!(
                    "Incorrect password. Try again in {wait_s}s."
                ));
            }
            AuthResult::AuthError => {
                let _ = self.backoff.record_failure(now_ms);
                self.shake_started_ms = Some(now_ms);
                self.error_message = Some("Unable to verify password right now.".to_string());
            }
        }
    }

    /// Requests a power action; destructive actions arm inline confirmation
    /// first and return `None` until confirmed.
    pub fn request_power_action(&mut self, action: PowerAction) -> Option<PowerAction> {
        if action.requires_confirmation() {
            if self.pending_power == Some(action) {
                self.pending_power = None;
                return Some(action);
            }
            self.pending_power = Some(action);
            return None;
        }
        self.pending_power = None;
        Some(action)
    }

    pub fn cancel_power_action(&mut self) {
        self.pending_power = None;
    }

    pub fn current_shake_offset(&self, now_ms: u64) -> f32 {
        match self.shake_started_ms {
            Some(start) => shake_offset_px(now_ms.saturating_sub(start)),
            None => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_exponential_schedule_and_reset() {
        let mut b = BackoffTracker::new();
        assert!(b.can_attempt(0));
        assert_eq!(b.record_failure(1000), 1000);
        assert!(!b.can_attempt(1500));
        assert_eq!(b.remaining_ms(1500), 500);
        assert!(b.can_attempt(2000));

        assert_eq!(b.record_failure(2000), 2000);
        assert_eq!(b.record_failure(4000), 4000);
        assert_eq!(b.record_failure(8000), 8000);
        assert_eq!(b.record_failure(16000), 15000);
        assert_eq!(b.record_failure(31000), 15000);

        b.reset();
        assert_eq!(b.failed_attempts(), 0);
        assert!(b.can_attempt(31001));
    }

    #[test]
    fn constant_time_compare_handles_equal_and_mismatched() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret1"));
        assert!(!constant_time_eq(b"a", b""));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn password_bounds_and_control_filter() {
        let mut state = LockScreenState::new("Lionel Touati".to_string(), "US".to_string());
        state.push_char('\n');
        state.push_char('\0');
        state.push_char('\x1b');
        assert!(state.password.is_empty());

        for _ in 0..(MAX_PASSWORD_LEN + 10) {
            state.push_char('x');
        }
        assert_eq!(state.password.len(), MAX_PASSWORD_LEN);
        state.pop_char();
        assert_eq!(state.password.len(), MAX_PASSWORD_LEN - 1);
    }

    #[test]
    fn auth_result_transitions_and_clears_password() {
        let mut state = LockScreenState::new("Lionel Touati".to_string(), "US".to_string());
        state.push_char('p');
        state.handle_auth_result(AuthResult::WrongPassword, 5000);
        assert!(state.password.is_empty());
        assert!(!state.unlocked);
        assert!(state.error_message.is_some());
        assert_eq!(state.shake_started_ms, Some(5000));
        assert!(!state.backoff.can_attempt(5500));

        state.handle_auth_result(AuthResult::AuthError, 5600);
        assert!(!state.unlocked);
        assert!(!state.backoff.can_attempt(5700));

        state.handle_auth_result(AuthResult::Verified, 10000);
        assert!(state.unlocked);
        assert!(state.error_message.is_none());
        assert_eq!(state.backoff.failed_attempts(), 0);
    }

    #[test]
    fn no_password_set_unlocks_cleanly() {
        let mut state = LockScreenState::new("User".to_string(), "US".to_string());
        state.handle_auth_result(AuthResult::NoPasswordSet, 100);
        assert!(state.unlocked);
        assert!(state.no_password_mode);
        assert!(state.error_message.is_none());
    }

    #[test]
    fn power_action_confirmation_rules() {
        let mut state = LockScreenState::new("User".to_string(), "US".to_string());
        assert_eq!(state.request_power_action(PowerAction::Sleep), Some(PowerAction::Sleep));
        assert_eq!(state.request_power_action(PowerAction::Restart), None);
        assert_eq!(state.pending_power, Some(PowerAction::Restart));
        assert_eq!(state.request_power_action(PowerAction::Restart), Some(PowerAction::Restart));
        assert_eq!(state.pending_power, None);

        assert_eq!(state.request_power_action(PowerAction::ShutDown), None);
        state.cancel_power_action();
        assert_eq!(state.pending_power, None);
    }

    #[test]
    fn shake_offset_starts_decays_and_settles_at_zero() {
        assert_eq!(shake_offset_px(0), 0.0);
        assert!(shake_offset_px(20).abs() > 1.0);
        assert_eq!(shake_offset_px(SHAKE_DURATION_MS), 0.0);
        assert_eq!(shake_offset_px(SHAKE_DURATION_MS + 500), 0.0);
    }
}
