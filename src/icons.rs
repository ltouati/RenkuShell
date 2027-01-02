// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure-Rust 4×4 supersampled anti-aliased vector icons for RenkuShell
//! (Control Center & Notification Center), cached in `renku_kit`'s bounded AA
//! sprite cache so every glyph renders razor-sharp across Light, Dark, and HiDPI.

#![forbid(unsafe_code)]

use gpui::{ImageSource, RenderImage};
use renku_kit::{AaCanvas, aa_cache_key, cached_aa_image};
use std::f32::consts::PI;
use std::sync::Arc;

/// Icon catalog for Control Center and Notification Center surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellIcon {
    Wifi,
    WifiSignal(u8),
    Ethernet,
    Bluetooth,
    Moon,
    DarkMode,
    Sun,
    Speaker,
    SpeakerMuted,
    PlayPause,
    Play,
    Pause,
    PrevTrack,
    NextTrack,
    MusicNote,
    VideoReel,
    Bell,
    ChevronRight,
    ChevronLeft,
    ChevronUp,
    ChevronDown,
    Lock,
    Check,
    Bolt,
    Cpu,
    Warning,
    Terminal,
    Mail,
    ScreenMirroring,
    Calendar,
    Clipboard,
    Microphone,
    Camera,
}

impl ShellIcon {
    /// Maps a RenkuShell SDK icon name (`"bolt"`, `"cpu"`, `"mail"`, etc.)
    /// to a built-in 4×4 supersampled AA vector icon.
    pub fn from_sdk_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "wifi" => Self::Wifi,
            "ethernet" | "network" => Self::Ethernet,
            "bluetooth" => Self::Bluetooth,
            "moon" | "dnd" => Self::Moon,
            "dark" | "dark_mode" | "theme" => Self::DarkMode,
            "sun" | "brightness" => Self::Sun,
            "speaker" | "sound" | "volume" => Self::Speaker,
            "speaker_muted" | "muted" => Self::SpeakerMuted,
            "play" => Self::Play,
            "pause" => Self::Pause,
            "music" | "audio" => Self::MusicNote,
            "video" => Self::VideoReel,
            "bell" | "notification" => Self::Bell,
            "lock" | "security" => Self::Lock,
            "check" | "ok" | "success" => Self::Check,
            "cpu" | "chip" | "memory" | "system" => Self::Cpu,
            "warning" | "alert" | "error" => Self::Warning,
            "terminal" | "code" | "build" | "cli" => Self::Terminal,
            "mail" | "message" | "chat" => Self::Mail,
            "cast" | "airplay" | "mirror" | "screen_mirroring" => Self::ScreenMirroring,
            "calendar" | "event" | "schedule" => Self::Calendar,
            "clipboard" | "paste" | "copy" => Self::Clipboard,
            "microphone" | "mic" => Self::Microphone,
            "camera" | "cam" | "webcam" => Self::Camera,
            _ => Self::Bolt,
        }
    }
}

const ICON_CACHE_TAG: u32 = 0x5253_4943; // "RSIC"
const BATTERY_CACHE_TAG: u32 = 0x5253_4254; // "RSBT"

/// Returns `(width_px, height_px)` for a horizontally-proportioned battery icon.
pub fn battery_icon_dims(height_px: u32) -> (u32, u32) {
    let h = height_px.clamp(10, 48);
    let w = ((h as f32) * 1.85).round() as u32;
    (w, h)
}

/// Returns the semantic inner fill color for the battery icon (green when
/// charging, red when `<= 20%`, foreground otherwise).
pub fn battery_fill_color(percent: u8, charging: bool, fg_rgb: u32, is_dark: bool) -> u32 {
    if charging {
        if is_dark { 0x34c759 } else { 0x2e8b44 }
    } else if percent <= 20 {
        if is_dark { 0xff453a } else { 0xc83232 }
    } else {
        fg_rgb
    }
}

/// Returns a cached `gpui::ImageSource` for a horizontal battery icon rendered
/// with crisp 4×4 supersampled AA.
pub fn battery_icon_image(
    percent: u8,
    charging: bool,
    height_px: u32,
    fg_rgb: u32,
    fill_rgb: u32,
    bg_rgb: u32,
) -> ImageSource {
    let pct = percent.min(100);
    let h = height_px.clamp(10, 48);
    let key = aa_cache_key(
        BATTERY_CACHE_TAG,
        &(pct, charging, h, fg_rgb, fill_rgb, bg_rgb),
    );
    ImageSource::Render(cached_aa_image(key, move || {
        draw_battery_canvas(pct, charging, h, fg_rgb, fill_rgb, bg_rgb)
    }))
}

struct RoundedRectSpec {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    width: f32,
    color: u32,
}

fn stroke_rounded_rect(c: &mut AaCanvas, rect: RoundedRectSpec) {
    let RoundedRectSpec {
        x0,
        y0,
        x1,
        y1,
        radius,
        width,
        color,
    } = rect;
    let r = radius.min((x1 - x0) * 0.5).min((y1 - y0) * 0.5).max(0.5);
    c.stroke_line(x0 + r, y0, x1 - r, y0, width, color);
    c.stroke_line(x0 + r, y1, x1 - r, y1, width, color);
    c.stroke_line(x0, y0 + r, x0, y1 - r, width, color);
    c.stroke_line(x1, y0 + r, x1, y1 - r, width, color);

    let corners = [
        (x0 + r, y0 + r, PI, PI * 1.5),
        (x1 - r, y0 + r, -PI * 0.5, 0.0),
        (x1 - r, y1 - r, 0.0, PI * 0.5),
        (x0 + r, y1 - r, PI * 0.5, PI),
    ];
    for (cx, cy, start_rad, end_rad) in corners {
        stroke_arc(
            c,
            ArcSpec {
                cx,
                cy,
                radius: r,
                start_rad,
                end_rad,
                width,
                color,
                segments: 6,
            },
        );
    }
}

/// Rasterizes a horizontal battery icon onto a 4×4 supersampled `AaCanvas`.
pub fn draw_battery_canvas(
    percent: u8,
    charging: bool,
    height_px: u32,
    fg: u32,
    fill: u32,
    bg: u32,
) -> AaCanvas {
    let (w_u32, h_u32) = battery_icon_dims(height_px);
    let w = w_u32 as f32;
    let h = h_u32 as f32;
    let mut c = AaCanvas::new(w_u32, h_u32, bg, 0);

    let stroke = (h * 0.105).clamp(1.25, 2.1);
    let bx0 = stroke * 0.7;
    let by0 = stroke * 0.7;
    let bx1 = w - (h * 0.22) - stroke * 0.5;
    let by1 = h - stroke * 0.7;
    let corner_r = (h * 0.20).clamp(1.8, 3.6);

    // 1. Rounded rectangular battery shell
    stroke_rounded_rect(
        &mut c,
        RoundedRectSpec {
            x0: bx0,
            y0: by0,
            x1: bx1,
            y1: by1,
            radius: corner_r,
            width: stroke,
            color: fg,
        },
    );

    // 2. Positive terminal nub on the right edge
    let nub_w = (h * 0.13).clamp(1.5, 2.5);
    let nx = bx1 + stroke * 0.5 + nub_w * 0.58;
    let cy = h * 0.5;
    let nub_seg = ((h * 0.19) - nub_w * 0.5).max(0.5);
    c.stroke_line(nx, cy - nub_seg, nx, cy + nub_seg, nub_w, fg);

    // 3. Proportional charge fill bar inset cleanly from shell
    let pct = percent.min(100);
    if pct > 0 {
        let inset = stroke * 0.5 + (h * 0.12).clamp(1.2, 2.4);
        let fx0 = bx0 + inset;
        let fy0 = by0 + inset;
        let fx1_max = (bx1 - inset).max(fx0 + 1.0);
        let fy1 = (by1 - inset).max(fy0 + 1.0);
        let fill_w = ((fx1_max - fx0) * (pct as f32 / 100.0)).max((h * 0.10).max(1.2));
        let fx1 = (fx0 + fill_w).min(fx1_max);
        fill_rect(&mut c, fx0, fy0, fx1, fy1, fill);
    }

    // 4. Centered charging bolt with crisp background knockout when charging
    if charging {
        let bcx = (bx0 + bx1) * 0.5;
        let bcy = h * 0.5;
        let bw = h * 0.34;
        let bh = h * 0.44;
        let halo = (h * 0.08).clamp(0.9, 1.5);
        // Knockout halo so bolt reads cleanly over both filled & empty halves
        c.fill_triangle(
            (bcx + bw * 0.24 + halo * 0.5, bcy - bh - halo),
            (bcx - bw * 0.65 - halo, bcy + bh * 0.12 + halo * 0.5),
            (bcx + bw * 0.20 + halo, bcy + bh * 0.12 + halo * 0.5),
            bg,
        );
        c.fill_triangle(
            (bcx - bw * 0.24 - halo * 0.5, bcy + bh + halo),
            (bcx + bw * 0.65 + halo, bcy - bh * 0.12 - halo * 0.5),
            (bcx - bw * 0.20 - halo, bcy - bh * 0.12 - halo * 0.5),
            bg,
        );
        // Foreground bolt
        c.fill_triangle(
            (bcx + bw * 0.20, bcy - bh),
            (bcx - bw * 0.55, bcy + bh * 0.08),
            (bcx + bw * 0.10, bcy + bh * 0.08),
            fg,
        );
        c.fill_triangle(
            (bcx - bw * 0.20, bcy + bh),
            (bcx + bw * 0.55, bcy - bh * 0.08),
            (bcx - bw * 0.10, bcy - bh * 0.08),
            fg,
        );
    }

    c
}

/// Returns a cached `gpui::ImageSource` for `icon` rendered at `size_px × size_px`
/// with foreground color `fg_rgb` over opaque background `bg_rgb` (used for
/// exact crescent/eclipse cutout antialiasing).
pub fn icon_image(icon: ShellIcon, size_px: u32, fg_rgb: u32, bg_rgb: u32) -> ImageSource {
    ImageSource::Render(render_icon_cached(icon, size_px, fg_rgb, bg_rgb))
}

/// Returns a cached `Arc<RenderImage>` for `icon`.
pub fn render_icon_cached(
    icon: ShellIcon,
    size_px: u32,
    fg_rgb: u32,
    bg_rgb: u32,
) -> Arc<RenderImage> {
    let sz = size_px.clamp(10, 64);
    let key = aa_cache_key(ICON_CACHE_TAG, &(icon, sz, fg_rgb, bg_rgb));
    cached_aa_image(key, move || draw_icon_canvas(icon, sz, fg_rgb, bg_rgb))
}

/// Rasterizes `icon` onto a fresh 4×4 supersampled `AaCanvas`.
pub fn draw_icon_canvas(icon: ShellIcon, size_px: u32, fg: u32, bg: u32) -> AaCanvas {
    let sz = size_px.clamp(10, 64);
    let s = sz as f32;
    let mut c = AaCanvas::new(sz, sz, bg, 0);

    match icon {
        ShellIcon::Wifi => draw_wifi(&mut c, s, fg, bg, 4),
        ShellIcon::WifiSignal(level) => draw_wifi(&mut c, s, fg, bg, level.min(4)),
        ShellIcon::Ethernet => draw_ethernet(&mut c, s, fg),
        ShellIcon::Bluetooth => draw_bluetooth(&mut c, s, fg),
        ShellIcon::Moon => draw_moon(&mut c, s, fg, bg),
        ShellIcon::DarkMode => draw_dark_mode(&mut c, s, fg, bg),
        ShellIcon::Sun => draw_sun(&mut c, s, fg),
        ShellIcon::Speaker => draw_speaker(&mut c, s, fg, false),
        ShellIcon::SpeakerMuted => draw_speaker(&mut c, s, fg, true),
        ShellIcon::PlayPause => draw_play_pause(&mut c, s, fg),
        ShellIcon::Play => draw_play(&mut c, s, fg),
        ShellIcon::Pause => draw_pause(&mut c, s, fg),
        ShellIcon::PrevTrack => draw_prev_track(&mut c, s, fg),
        ShellIcon::NextTrack => draw_next_track(&mut c, s, fg),
        ShellIcon::MusicNote => draw_music_note(&mut c, s, fg),
        ShellIcon::VideoReel => draw_video_reel(&mut c, s, fg),
        ShellIcon::Bell => draw_bell(&mut c, s, fg),
        ShellIcon::ChevronRight => draw_chevron(&mut c, s, fg, true),
        ShellIcon::ChevronLeft => draw_chevron(&mut c, s, fg, false),
        ShellIcon::ChevronUp => draw_chevron_vertical(&mut c, s, fg, true),
        ShellIcon::ChevronDown => draw_chevron_vertical(&mut c, s, fg, false),
        ShellIcon::Lock => draw_lock(&mut c, s, fg),
        ShellIcon::Check => draw_check(&mut c, s, fg),
        ShellIcon::Bolt => draw_bolt(&mut c, s, fg),
        ShellIcon::Cpu => draw_cpu(&mut c, s, fg),
        ShellIcon::Warning => draw_warning(&mut c, s, fg),
        ShellIcon::Terminal => draw_terminal(&mut c, s, fg),
        ShellIcon::Mail => draw_mail(&mut c, s, fg),
        ShellIcon::ScreenMirroring => draw_screen_mirroring(&mut c, s, fg, bg),
        ShellIcon::Calendar => draw_calendar(&mut c, s, fg),
        ShellIcon::Clipboard => draw_clipboard(&mut c, s, fg, bg),
        ShellIcon::Microphone => draw_microphone(&mut c, s, fg),
        ShellIcon::Camera => draw_camera(&mut c, s, fg, bg),
    }

    c
}

struct ArcSpec {
    cx: f32,
    cy: f32,
    radius: f32,
    start_rad: f32,
    end_rad: f32,
    width: f32,
    color: u32,
    segments: usize,
}

fn stroke_arc(c: &mut AaCanvas, arc: ArcSpec) {
    let steps = arc.segments.max(4);
    let mut prev_x = arc.cx + arc.radius * arc.start_rad.cos();
    let mut prev_y = arc.cy + arc.radius * arc.start_rad.sin();
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let ang = arc.start_rad + (arc.end_rad - arc.start_rad) * t;
        let nx = arc.cx + arc.radius * ang.cos();
        let ny = arc.cy + arc.radius * ang.sin();
        c.stroke_line(prev_x, prev_y, nx, ny, arc.width, arc.color);
        prev_x = nx;
        prev_y = ny;
    }
}

fn draw_wifi(c: &mut AaCanvas, s: f32, fg: u32, bg: u32, level: u8) {
    let cx = s * 0.5;
    let base_y = s * 0.77;
    let stroke = (s * 0.11).max(1.4);
    let dim = crate::status::blend_rgb(fg, bg, 0.64);

    // Segment 1 of 4: base dot
    c.fill_circle(
        cx,
        base_y,
        (s * 0.085).max(1.2),
        if level >= 1 { fg } else { dim },
    );

    // Segments 2..=4 of 4: three concentric upward arcs (-135 deg .. -45 deg)
    let a0 = -PI * 0.76;
    let a1 = -PI * 0.24;
    for (idx, (rad, segs)) in [(s * 0.24, 10), (s * 0.42, 14), (s * 0.60, 16)]
        .into_iter()
        .enumerate()
    {
        let col = if (level as usize) >= idx + 2 { fg } else { dim };
        stroke_arc(
            c,
            ArcSpec {
                cx,
                cy: base_y,
                radius: rad,
                start_rad: a0,
                end_rad: a1,
                width: stroke,
                color: col,
                segments: segs,
            },
        );
    }
}

fn fill_rect(c: &mut AaCanvas, x0: f32, y0: f32, x1: f32, y1: f32, col: u32) {
    // Draw both diagonal decompositions plus a tiny inscribed center disc so
    // every interior pixel has 100% coverage with zero diagonal alpha seam.
    c.fill_triangle((x0, y0), (x1, y0), (x1, y1), col);
    c.fill_triangle((x0, y0), (x1, y1), (x0, y1), col);
    c.fill_triangle((x0, y0), (x1, y0), (x0, y1), col);
    c.fill_triangle((x1, y0), (x1, y1), (x0, y1), col);
    let r = 1.5_f32.min((x1 - x0) * 0.5).min((y1 - y0) * 0.5);
    if r > 0.1 {
        c.fill_circle((x0 + x1) * 0.5, (y0 + y1) * 0.5, r, col);
    }
}

fn draw_ethernet(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.095).max(1.3);
    // Top node
    fill_rect(c, s * 0.36, s * 0.14, s * 0.64, s * 0.36, fg);
    // Vertical trunk from top node to horizontal bus
    c.stroke_line(s * 0.50, s * 0.34, s * 0.50, s * 0.54, stroke, fg);
    // Horizontal bus bar
    c.stroke_line(s * 0.25, s * 0.54, s * 0.75, s * 0.54, stroke, fg);
    // Left and right drops to bottom nodes
    c.stroke_line(s * 0.25, s * 0.54, s * 0.25, s * 0.68, stroke, fg);
    c.stroke_line(s * 0.75, s * 0.54, s * 0.75, s * 0.68, stroke, fg);
    // Bottom two LAN nodes
    fill_rect(c, s * 0.13, s * 0.66, s * 0.37, s * 0.86, fg);
    fill_rect(c, s * 0.63, s * 0.66, s * 0.87, s * 0.86, fg);
}

fn draw_bluetooth(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.105).max(1.3);
    let cx = s * 0.49;
    let top = s * 0.15;
    let bot = s * 0.85;
    let right = s * 0.75;
    let left = s * 0.25;
    let upper = s * 0.32;
    let lower = s * 0.68;

    // Vertical spine
    c.stroke_line(cx, top, cx, bot, stroke, fg);
    // Upper diamond
    c.stroke_line(cx, top, right, upper, stroke, fg);
    c.stroke_line(right, upper, left, lower, stroke, fg);
    // Lower diamond
    c.stroke_line(cx, bot, right, lower, stroke, fg);
    c.stroke_line(right, lower, left, upper, stroke, fg);
}

fn draw_moon(c: &mut AaCanvas, s: f32, fg: u32, bg: u32) {
    let cx = s * 0.50;
    let cy = s * 0.50;
    let r = s * 0.36;
    // Opaque canvas backing inside the circle so the offset cutout cleanly
    // erases back to the exact pill background color without dark fringing.
    c.fill_circle(cx, cy, r, fg);
    c.fill_circle(cx + r * 0.44, cy - r * 0.24, r * 0.80, bg);
}

fn draw_dark_mode(c: &mut AaCanvas, s: f32, fg: u32, bg: u32) {
    let cx = s * 0.50;
    let cy = s * 0.50;
    let r_out = s * 0.38;
    let r_in = r_out - (s * 0.10).max(1.4);

    // Outer contrast ring
    c.stroke_circle_directional(cx, cy, r_in, r_out, fg, fg);

    // Left semicircle filled using a fan of smooth triangles inside r_in
    let steps = 16;
    let r_fill = r_in + 0.35;
    for i in 0..steps {
        let a0 = PI * 0.5 + PI * (i as f32 / steps as f32);
        let a1 = PI * 0.5 + PI * ((i + 1) as f32 / steps as f32);
        let p1 = (cx + r_fill * a0.cos(), cy + r_fill * a0.sin());
        let p2 = (cx + r_fill * a1.cos(), cy + r_fill * a1.sin());
        c.fill_triangle((cx, cy), p1, p2, fg);
    }
    let _ = bg;
}

fn draw_sun(c: &mut AaCanvas, s: f32, fg: u32) {
    let cx = s * 0.50;
    let cy = s * 0.50;
    let core_r = s * 0.20;
    let ray_in = s * 0.30;
    let ray_out = s * 0.43;
    let stroke = (s * 0.095).max(1.25);

    c.fill_circle(cx, cy, core_r, fg);
    for i in 0..8 {
        let ang = (i as f32) * (PI * 0.25);
        let ca = ang.cos();
        let sa = ang.sin();
        c.stroke_line(
            cx + ray_in * ca,
            cy + ray_in * sa,
            cx + ray_out * ca,
            cy + ray_out * sa,
            stroke,
            fg,
        );
    }
}

fn draw_speaker(c: &mut AaCanvas, s: f32, fg: u32, muted: bool) {
    let stroke = (s * 0.10).max(1.25);
    let cy = s * 0.50;

    // Speaker body (left rectangle built from 2 triangles)
    let x0 = s * 0.14;
    let x1 = s * 0.32;
    let y0 = s * 0.36;
    let y1 = s * 0.64;
    c.fill_triangle((x0, y0), (x1, y0), (x1, y1), fg);
    c.fill_triangle((x0, y0), (x1, y1), (x0, y1), fg);

    // Speaker flare cone
    let x2 = s * 0.54;
    let yc0 = s * 0.18;
    let yc1 = s * 0.82;
    c.fill_triangle((x1, y0), (x2, yc0), (x2, yc1), fg);
    c.fill_triangle((x1, y0), (x2, yc1), (x1, y1), fg);

    if muted {
        c.stroke_line(s * 0.64, s * 0.34, s * 0.88, s * 0.66, stroke, fg);
        c.stroke_line(s * 0.88, s * 0.34, s * 0.64, s * 0.66, stroke, fg);
    } else {
        stroke_arc(
            c,
            ArcSpec {
                cx: s * 0.52,
                cy,
                radius: s * 0.20,
                start_rad: -PI * 0.28,
                end_rad: PI * 0.28,
                width: stroke,
                color: fg,
                segments: 8,
            },
        );
        stroke_arc(
            c,
            ArcSpec {
                cx: s * 0.52,
                cy,
                radius: s * 0.34,
                start_rad: -PI * 0.32,
                end_rad: PI * 0.32,
                width: stroke,
                color: fg,
                segments: 10,
            },
        );
    }
}

fn draw_play_pause(c: &mut AaCanvas, s: f32, fg: u32) {
    // Play triangle on left
    c.fill_triangle(
        (s * 0.14, s * 0.22),
        (s * 0.50, s * 0.50),
        (s * 0.14, s * 0.78),
        fg,
    );
    // Twin pause bars on right
    let stroke = (s * 0.12).max(1.6);
    c.stroke_line(s * 0.65, s * 0.25, s * 0.65, s * 0.75, stroke, fg);
    c.stroke_line(s * 0.84, s * 0.25, s * 0.84, s * 0.75, stroke, fg);
}

fn draw_play(c: &mut AaCanvas, s: f32, fg: u32) {
    c.fill_triangle(
        (s * 0.24, s * 0.18),
        (s * 0.82, s * 0.50),
        (s * 0.24, s * 0.82),
        fg,
    );
}

fn draw_pause(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.18).max(2.2);
    c.stroke_line(s * 0.34, s * 0.22, s * 0.34, s * 0.78, stroke, fg);
    c.stroke_line(s * 0.66, s * 0.22, s * 0.66, s * 0.78, stroke, fg);
}

fn draw_prev_track(c: &mut AaCanvas, s: f32, fg: u32) {
    // Vertical bar on left
    let stroke = (s * 0.13).max(1.7);
    c.stroke_line(s * 0.22, s * 0.24, s * 0.22, s * 0.76, stroke, fg);
    // Left-pointing triangle
    c.fill_triangle(
        (s * 0.82, s * 0.22),
        (s * 0.36, s * 0.50),
        (s * 0.82, s * 0.78),
        fg,
    );
}

fn draw_next_track(c: &mut AaCanvas, s: f32, fg: u32) {
    // Forward triangle
    c.fill_triangle(
        (s * 0.18, s * 0.22),
        (s * 0.64, s * 0.50),
        (s * 0.18, s * 0.78),
        fg,
    );
    // Vertical bar
    let stroke = (s * 0.13).max(1.7);
    c.stroke_line(s * 0.78, s * 0.24, s * 0.78, s * 0.76, stroke, fg);
}

fn draw_music_note(c: &mut AaCanvas, s: f32, fg: u32) {
    let stem_w = (s * 0.085).max(1.4);
    let beam_w = (s * 0.12).max(1.8);
    // Two beamed eighth notes
    c.fill_circle(s * 0.30, s * 0.74, s * 0.115, fg);
    c.fill_circle(s * 0.68, s * 0.67, s * 0.115, fg);
    c.stroke_line(s * 0.39, s * 0.72, s * 0.39, s * 0.28, stem_w, fg);
    c.stroke_line(s * 0.77, s * 0.65, s * 0.77, s * 0.21, stem_w, fg);
    c.stroke_line(s * 0.39, s * 0.28, s * 0.77, s * 0.21, beam_w, fg);
}

fn draw_video_reel(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.08).max(1.3);
    // Film frame rectangle outline
    let x0 = s * 0.16;
    let x1 = s * 0.84;
    let y0 = s * 0.22;
    let y1 = s * 0.78;
    c.stroke_line(x0, y0, x1, y0, stroke, fg);
    c.stroke_line(x1, y0, x1, y1, stroke, fg);
    c.stroke_line(x1, y1, x0, y1, stroke, fg);
    c.stroke_line(x0, y1, x0, y0, stroke, fg);
    // Centered play triangle inside frame
    c.fill_triangle(
        (s * 0.42, s * 0.36),
        (s * 0.66, s * 0.50),
        (s * 0.42, s * 0.64),
        fg,
    );
}

fn draw_bell(c: &mut AaCanvas, s: f32, fg: u32) {
    let cx = s * 0.50;
    let stroke = (s * 0.085).max(1.4);

    // Top crown arc
    stroke_arc(
        c,
        ArcSpec {
            cx,
            cy: s * 0.42,
            radius: s * 0.24,
            start_rad: -PI,
            end_rad: 0.0,
            width: stroke,
            color: fg,
            segments: 12,
        },
    );
    // Flared bell sides
    c.stroke_line(cx - s * 0.24, s * 0.42, cx - s * 0.31, s * 0.69, stroke, fg);
    c.stroke_line(cx + s * 0.24, s * 0.42, cx + s * 0.31, s * 0.69, stroke, fg);
    // Base brim
    c.stroke_line(cx - s * 0.35, s * 0.69, cx + s * 0.35, s * 0.69, stroke, fg);
    // Top finial & bottom clapper
    c.fill_circle(cx, s * 0.15, (s * 0.055).max(1.1), fg);
    c.fill_circle(cx, s * 0.81, (s * 0.085).max(1.5), fg);
}

fn draw_chevron(c: &mut AaCanvas, s: f32, fg: u32, right: bool) {
    let stroke = (s * 0.125).max(1.6);
    let (x_back, x_tip) = if right {
        (s * 0.34, s * 0.68)
    } else {
        (s * 0.66, s * 0.32)
    };
    c.stroke_line(x_back, s * 0.22, x_tip, s * 0.50, stroke, fg);
    c.stroke_line(x_tip, s * 0.50, x_back, s * 0.78, stroke, fg);
}

fn draw_chevron_vertical(c: &mut AaCanvas, s: f32, fg: u32, up: bool) {
    let stroke = (s * 0.125).max(1.6);
    let (y_back, y_tip) = if up {
        (s * 0.66, s * 0.32)
    } else {
        (s * 0.34, s * 0.68)
    };
    c.stroke_line(s * 0.22, y_back, s * 0.50, y_tip, stroke, fg);
    c.stroke_line(s * 0.50, y_tip, s * 0.78, y_back, stroke, fg);
}

fn draw_lock(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.105).max(1.4);
    let cx = s * 0.50;
    // Shackle arch
    stroke_arc(
        c,
        ArcSpec {
            cx,
            cy: s * 0.38,
            radius: s * 0.17,
            start_rad: -PI,
            end_rad: 0.0,
            width: stroke,
            color: fg,
            segments: 10,
        },
    );
    // Shackle legs
    c.stroke_line(cx - s * 0.17, s * 0.38, cx - s * 0.17, s * 0.50, stroke, fg);
    c.stroke_line(cx + s * 0.17, s * 0.38, cx + s * 0.17, s * 0.50, stroke, fg);
    // Padlock body
    fill_rect(c, s * 0.22, s * 0.48, s * 0.78, s * 0.84, fg);
}

fn draw_check(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.135).max(1.7);
    c.stroke_line(s * 0.20, s * 0.53, s * 0.41, s * 0.75, stroke, fg);
    c.stroke_line(s * 0.41, s * 0.75, s * 0.82, s * 0.28, stroke, fg);
}

fn draw_bolt(c: &mut AaCanvas, s: f32, fg: u32) {
    c.fill_triangle(
        (s * 0.57, s * 0.12),
        (s * 0.24, s * 0.55),
        (s * 0.53, s * 0.55),
        fg,
    );
    c.fill_triangle(
        (s * 0.43, s * 0.88),
        (s * 0.76, s * 0.45),
        (s * 0.47, s * 0.45),
        fg,
    );
}

fn draw_cpu(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.095).max(1.3);
    // Outer square body
    c.stroke_line(s * 0.28, s * 0.28, s * 0.72, s * 0.28, stroke, fg);
    c.stroke_line(s * 0.72, s * 0.28, s * 0.72, s * 0.72, stroke, fg);
    c.stroke_line(s * 0.72, s * 0.72, s * 0.28, s * 0.72, stroke, fg);
    c.stroke_line(s * 0.28, s * 0.72, s * 0.28, s * 0.28, stroke, fg);
    // Inner die
    fill_rect(c, s * 0.40, s * 0.40, s * 0.60, s * 0.60, fg);
    // Pins on all 4 edges
    for p in [0.38, 0.62] {
        c.stroke_line(s * p, s * 0.14, s * p, s * 0.26, stroke, fg);
        c.stroke_line(s * p, s * 0.74, s * p, s * 0.86, stroke, fg);
        c.stroke_line(s * 0.14, s * p, s * 0.26, s * p, stroke, fg);
        c.stroke_line(s * 0.74, s * p, s * 0.86, s * p, stroke, fg);
    }
}

fn draw_warning(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.105).max(1.4);
    c.stroke_line(s * 0.50, s * 0.16, s * 0.86, s * 0.82, stroke, fg);
    c.stroke_line(s * 0.86, s * 0.82, s * 0.14, s * 0.82, stroke, fg);
    c.stroke_line(s * 0.14, s * 0.82, s * 0.50, s * 0.16, stroke, fg);
    c.stroke_line(s * 0.50, s * 0.39, s * 0.50, s * 0.60, stroke, fg);
    c.fill_circle(s * 0.50, s * 0.72, (s * 0.06).max(1.1), fg);
}

fn draw_terminal(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.115).max(1.5);
    // Prompt chevron `>`
    c.stroke_line(s * 0.18, s * 0.28, s * 0.44, s * 0.50, stroke, fg);
    c.stroke_line(s * 0.44, s * 0.50, s * 0.18, s * 0.72, stroke, fg);
    // Underscore cursor `_`
    c.stroke_line(s * 0.52, s * 0.72, s * 0.84, s * 0.72, stroke, fg);
}

fn draw_mail(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.095).max(1.35);
    c.stroke_line(s * 0.14, s * 0.24, s * 0.86, s * 0.24, stroke, fg);
    c.stroke_line(s * 0.86, s * 0.24, s * 0.86, s * 0.76, stroke, fg);
    c.stroke_line(s * 0.86, s * 0.76, s * 0.14, s * 0.76, stroke, fg);
    c.stroke_line(s * 0.14, s * 0.76, s * 0.14, s * 0.24, stroke, fg);
    c.stroke_line(s * 0.16, s * 0.27, s * 0.50, s * 0.56, stroke, fg);
    c.stroke_line(s * 0.84, s * 0.27, s * 0.50, s * 0.56, stroke, fg);
}

/// Draws the macOS Control Center Screen Mirroring / Cast glyph: two crisp
/// overlapping rounded display rectangles (back top-left, front bottom-right
/// with a clean background knockout so the overlap reads effortlessly).
fn draw_screen_mirroring(c: &mut AaCanvas, s: f32, fg: u32, bg: u32) {
    let stroke = (s * 0.095).max(1.3);
    let r = (s * 0.12).max(1.6);
    // Back rounded rectangle (top-left)
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.13,
            y0: s * 0.16,
            x1: s * 0.67,
            y1: s * 0.62,
            radius: r,
            width: stroke,
            color: fg,
        },
    );
    // Knockout interior of front rectangle so back frame doesn't bleed through
    fill_rect(c, s * 0.33, s * 0.38, s * 0.87, s * 0.84, bg);
    // Front rounded rectangle (bottom-right)
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.33,
            y0: s * 0.38,
            x1: s * 0.87,
            y1: s * 0.84,
            radius: r,
            width: stroke,
            color: fg,
        },
    );
}

fn draw_calendar(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.095).clamp(1.1, 2.2);
    let r = (s * 0.12).clamp(1.5, 3.0);
    // Outer calendar frame
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.14,
            y0: s * 0.22,
            x1: s * 0.86,
            y1: s * 0.86,
            radius: r,
            width: stroke,
            color: fg,
        },
    );
    // Top binding rings
    c.stroke_line(s * 0.34, s * 0.12, s * 0.34, s * 0.28, stroke * 1.1, fg);
    c.stroke_line(s * 0.66, s * 0.12, s * 0.66, s * 0.28, stroke * 1.1, fg);
    // Header divider line
    c.stroke_line(s * 0.16, s * 0.40, s * 0.84, s * 0.40, stroke, fg);
    // Crisp 2x2 date dots inside body
    let dot_r = (s * 0.055).clamp(0.9, 1.8);
    for &(dx, dy) in &[
        (0.35, 0.56),
        (0.50, 0.56),
        (0.65, 0.56),
        (0.35, 0.72),
        (0.50, 0.72),
    ] {
        c.fill_circle(s * dx, s * dy, dot_r, fg);
    }
}

fn draw_clipboard(c: &mut AaCanvas, s: f32, fg: u32, bg: u32) {
    let stroke = (s * 0.095).clamp(1.1, 2.2);
    let r = (s * 0.11).clamp(1.4, 2.8);
    // Clipboard board outline
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.20,
            y0: s * 0.20,
            x1: s * 0.80,
            y1: s * 0.88,
            radius: r,
            width: stroke,
            color: fg,
        },
    );
    // Top clip knockout + rounded clip handle
    fill_rect(c, s * 0.35, s * 0.11, s * 0.65, s * 0.28, bg);
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.36,
            y0: s * 0.12,
            x1: s * 0.64,
            y1: s * 0.28,
            radius: (s * 0.06).clamp(1.0, 2.0),
            width: stroke,
            color: fg,
        },
    );
    // Document lines inside board
    c.stroke_line(s * 0.33, s * 0.46, s * 0.67, s * 0.46, stroke, fg);
    c.stroke_line(s * 0.33, s * 0.61, s * 0.67, s * 0.61, stroke, fg);
    c.stroke_line(s * 0.33, s * 0.75, s * 0.55, s * 0.75, stroke, fg);
}

fn draw_microphone(c: &mut AaCanvas, s: f32, fg: u32) {
    let stroke = (s * 0.095).clamp(1.1, 2.2);
    // Capsule body
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.36,
            y0: s * 0.14,
            x1: s * 0.64,
            y1: s * 0.56,
            radius: s * 0.14,
            width: stroke,
            color: fg,
        },
    );
    // Pickup U-bracket arc below capsule
    let cx = s * 0.50;
    let cy = s * 0.48;
    let r = s * 0.24;
    let steps = 16;
    for i in 0..steps {
        let a0 = (i as f32 / steps as f32) * PI;
        let a1 = ((i + 1) as f32 / steps as f32) * PI;
        c.stroke_line(
            cx + r * a0.cos(),
            cy + r * a0.sin(),
            cx + r * a1.cos(),
            cy + r * a1.sin(),
            stroke,
            fg,
        );
    }
    // Stand stem and base
    c.stroke_line(cx, cy + r, cx, s * 0.86, stroke, fg);
    c.stroke_line(s * 0.32, s * 0.86, s * 0.68, s * 0.86, stroke, fg);
}

fn draw_camera(c: &mut AaCanvas, s: f32, fg: u32, bg: u32) {
    let stroke = (s * 0.095).clamp(1.1, 2.2);
    let r = (s * 0.11).clamp(1.4, 2.8);
    // Camera body
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.14,
            y0: s * 0.28,
            x1: s * 0.86,
            y1: s * 0.82,
            radius: r,
            width: stroke,
            color: fg,
        },
    );
    // Top viewfinder bump
    fill_rect(c, s * 0.34, s * 0.16, s * 0.66, s * 0.30, bg);
    stroke_rounded_rect(
        c,
        RoundedRectSpec {
            x0: s * 0.35,
            y0: s * 0.17,
            x1: s * 0.65,
            y1: s * 0.31,
            radius: (s * 0.06).clamp(1.0, 2.0),
            width: stroke,
            color: fg,
        },
    );
    // Lens ring
    let cx = s * 0.50;
    let cy = s * 0.55;
    let lr = s * 0.15;
    let steps = 20;
    for i in 0..steps {
        let a0 = (i as f32 / steps as f32) * 2.0 * PI;
        let a1 = ((i + 1) as f32 / steps as f32) * 2.0 * PI;
        c.stroke_line(
            cx + lr * a0.cos(),
            cy + lr * a0.sin(),
            cx + lr * a1.cos(),
            cy + lr * a1.sin(),
            stroke,
            fg,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_fg_pixels(c: &AaCanvas) -> usize {
        let mut count = 0;
        for y in 0..c.height {
            for x in 0..c.width {
                if c.pixel(x, y)[3] > 32 {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn all_shell_icons_rasterize_non_empty_crisp_coverage() {
        let icons = [
            ShellIcon::Wifi,
            ShellIcon::WifiSignal(1),
            ShellIcon::WifiSignal(2),
            ShellIcon::WifiSignal(3),
            ShellIcon::WifiSignal(4),
            ShellIcon::Ethernet,
            ShellIcon::Bluetooth,
            ShellIcon::Moon,
            ShellIcon::DarkMode,
            ShellIcon::Sun,
            ShellIcon::Speaker,
            ShellIcon::SpeakerMuted,
            ShellIcon::PlayPause,
            ShellIcon::Play,
            ShellIcon::Pause,
            ShellIcon::PrevTrack,
            ShellIcon::NextTrack,
            ShellIcon::MusicNote,
            ShellIcon::VideoReel,
            ShellIcon::Bell,
            ShellIcon::ChevronRight,
            ShellIcon::ChevronLeft,
            ShellIcon::ChevronUp,
            ShellIcon::ChevronDown,
            ShellIcon::Lock,
            ShellIcon::Check,
            ShellIcon::Bolt,
            ShellIcon::Cpu,
            ShellIcon::Warning,
            ShellIcon::Terminal,
            ShellIcon::Mail,
            ShellIcon::ScreenMirroring,
            ShellIcon::Calendar,
            ShellIcon::Clipboard,
            ShellIcon::Microphone,
            ShellIcon::Camera,
        ];
        for icon in icons {
            let canvas = draw_icon_canvas(icon, 20, 0xffffff, 0x336698);
            let covered = count_fg_pixels(&canvas);
            assert!(
                covered >= 24,
                "icon {icon:?} produced too few visible pixels ({covered})"
            );
            assert!(
                covered < (20 * 20),
                "icon {icon:?} should not flood the entire canvas"
            );
            let _img = render_icon_cached(icon, 20, 0xffffff, 0x336698);
        }
    }

    #[test]
    fn muted_speaker_differs_from_active_speaker() {
        let active = draw_icon_canvas(ShellIcon::Speaker, 20, 0x222222, 0xf2f2f2);
        let muted = draw_icon_canvas(ShellIcon::SpeakerMuted, 20, 0x222222, 0xf2f2f2);
        let mut diffs = 0;
        for y in 0..20 {
            for x in 0..20 {
                if active.pixel(x, y) != muted.pixel(x, y) {
                    diffs += 1;
                }
            }
        }
        assert!(diffs >= 10, "expected visible difference between Speaker and SpeakerMuted");

        let three_bars = draw_icon_canvas(ShellIcon::WifiSignal(3), 20, 0xffffff, 0x336698);
        let full_bars = draw_icon_canvas(ShellIcon::WifiSignal(4), 20, 0xffffff, 0x336698);
        let mut wifi_diffs = 0;
        for y in 0..20 {
            for x in 0..20 {
                if three_bars.pixel(x, y) != full_bars.pixel(x, y) {
                    wifi_diffs += 1;
                }
            }
        }
        assert!(wifi_diffs >= 10, "expected outermost arc greyed out at 3/4 vs full 4/4");
    }

    #[test]
    fn battery_icon_reflects_charge_level_low_warning_and_charging_state() {
        let (w, h) = battery_icon_dims(20);
        assert_eq!(h, 20);
        assert!(w > h, "battery icon should be wider than tall, got {w}x{h}");

        // Semantic fill colors: charging green, low red, normal fg
        let normal_col = battery_fill_color(74, false, 0x444444, false);
        assert_eq!(normal_col, 0x444444);
        let low_col = battery_fill_color(15, false, 0x444444, false);
        assert_ne!(low_col, 0x444444);
        assert!(((low_col >> 16) & 0xff) > ((low_col >> 8) & 0xff));
        let chg_col = battery_fill_color(15, true, 0x444444, false);
        assert!(((chg_col >> 8) & 0xff) > ((chg_col >> 16) & 0xff));

        // Higher battery % covers more pixels than lower battery %
        let low = draw_battery_canvas(15, false, 20, 0x555555, low_col, 0xd8d8d8);
        let high = draw_battery_canvas(85, false, 20, 0x555555, 0x555555, 0xd8d8d8);
        let low_px = count_fg_pixels(&low);
        let high_px = count_fg_pixels(&high);
        assert!(
            high_px > low_px + 30,
            "expected 85% battery ({high_px}px) to fill noticeably more than 15% ({low_px}px)"
        );

        // Charging icon visibly differs from non-charging at the same level
        let chg = draw_battery_canvas(85, true, 20, 0x555555, chg_col, 0xd8d8d8);
        let mut diffs = 0;
        for y in 0..h {
            for x in 0..w {
                if high.pixel(x, y) != chg.pixel(x, y) {
                    diffs += 1;
                }
            }
        }
        assert!(diffs >= 25, "expected charging battery to differ visibly from non-charging");

        let _ = battery_icon_image(82, false, 20, 0x555555, 0x555555, 0xd8d8d8);
    }

    #[test]
    fn fill_rect_has_no_diagonal_alpha_seam_inside_battery_bar() {
        let mut c = AaCanvas::new(32, 20, 0xd8d8d8, 0);
        fill_rect(&mut c, 4.4, 4.4, 24.4, 15.6, 0x4e4e4e);
        for y in 5..=14 {
            for x in 5..=23 {
                let px = c.pixel(x, y);
                assert_eq!(
                    px[3], 255,
                    "diagonal seam detected inside fill_rect at ({x},{y}): {px:?}"
                );
            }
        }
        // Outside the rect must remain untouched
        assert_eq!(c.pixel(3, 10)[3], 0);
        assert_eq!(c.pixel(25, 10)[3], 0);
        assert_eq!(c.pixel(14, 3)[3], 0);
        assert_eq!(c.pixel(14, 16)[3], 0);
    }
}
