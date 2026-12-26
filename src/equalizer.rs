// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure 6-bar symmetric audio equalizer waveform model for Control Center's
//! Now Playing card.

#![forbid(unsafe_code)]

/// Number of vertical pill bars in the Now Playing waveform indicator.
pub const EQUALIZER_BAR_COUNT: usize = 6;

/// Per-bar `(floor, peak, freq_rad_s, phase_rad)` tuned so frame `0.0`
/// displays the classic symmetric bell-shaped waveform (`• ▮ █ █ ▮ •`)
/// and animates organically with multi-harmonic motion while playing.
const BAR_SPECS: [(f32, f32, f32, f32); EQUALIZER_BAR_COUNT] = [
    (0.00, 0.36, 5.4, -1.40),
    (0.14, 0.74, 6.8, 0.25),
    (0.28, 1.00, 8.1, 1.25),
    (0.24, 0.96, 7.3, 0.85),
    (0.12, 0.70, 6.1, 0.35),
    (0.00, 0.36, 4.9, -1.35),
];

/// Computes normalized `[0.0..=1.0]` bar heights for the 6-bar equalizer at
/// animation time `elapsed_secs`. Returns all zeros when `playing` is false.
pub fn equalizer_bar_levels(elapsed_secs: f32, playing: bool) -> [f32; EQUALIZER_BAR_COUNT] {
    if !playing {
        return [0.0; EQUALIZER_BAR_COUNT];
    }
    let t = if elapsed_secs.is_finite() {
        elapsed_secs.max(0.0)
    } else {
        0.0
    };
    let mut out = [0.0; EQUALIZER_BAR_COUNT];
    for (slot, &(floor, peak, freq, phase)) in out.iter_mut().zip(BAR_SPECS.iter()) {
        let primary = (t * freq + phase).sin();
        let harmonic = (t * (freq * 1.73) + phase * 1.5).sin();
        let norm = (0.5 + 0.36 * primary + 0.14 * harmonic).clamp(0.0, 1.0);
        *slot = (floor + (peak - floor) * norm).clamp(0.0, 1.0);
    }
    out
}

/// Maps normalized `[0.0..=1.0]` levels into pixel heights in `[bar_w..=max_h]`
/// so level `0.0` forms a circular dot (`height == bar_w`) and `1.0` reaches `max_h`.
pub fn equalizer_bar_pixel_heights(
    levels: [f32; EQUALIZER_BAR_COUNT],
    bar_w: f32,
    max_h: f32,
) -> [f32; EQUALIZER_BAR_COUNT] {
    let min_h = bar_w.max(1.0);
    let hi = max_h.max(min_h);
    let span = hi - min_h;
    let mut out = [min_h; EQUALIZER_BAR_COUNT];
    for (slot, level) in out.iter_mut().zip(levels) {
        let clamped = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        *slot = min_h + span * clamped;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_equalizer_rests_flat_at_zero() {
        assert_eq!(equalizer_bar_levels(0.0, false), [0.0; EQUALIZER_BAR_COUNT]);
        assert_eq!(equalizer_bar_levels(3.7, false), [0.0; EQUALIZER_BAR_COUNT]);
    }

    #[test]
    fn playing_equalizer_stays_bounded_has_bell_silhouette_and_animates() {
        let t0 = equalizer_bar_levels(0.0, true);
        let t1 = equalizer_bar_levels(0.25, true);
        let t2 = equalizer_bar_levels(0.60, true);

        for frame in [t0, t1, t2] {
            for level in frame {
                assert!(
                    (0.0..=1.0).contains(&level) && level.is_finite(),
                    "equalizer bar level out of bounds: {level}"
                );
            }
        }

        // Frame 0 starts with the iconic bell-shaped silhouette: inner bars
        // noticeably taller than outer dots.
        assert!(
            t0[2] > t0[0] + 0.4 && t0[3] > t0[5] + 0.4,
            "expected center-peaked bell silhouette on frame 0, got {t0:?}"
        );

        // Bars visibly animate over time rather than freezing static.
        let delta_01: f32 = t0.iter().zip(t1.iter()).map(|(a, b)| (a - b).abs()).sum();
        let delta_12: f32 = t1.iter().zip(t2.iter()).map(|(a, b)| (a - b).abs()).sum();
        assert!(delta_01 > 0.25, "expected motion between t0 and t1, got {delta_01}");
        assert!(delta_12 > 0.25, "expected motion between t1 and t2, got {delta_12}");
    }

    #[test]
    fn non_finite_or_negative_time_never_produces_nan() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0] {
            let levels = equalizer_bar_levels(bad, true);
            for l in levels {
                assert!(l.is_finite() && (0.0..=1.0).contains(&l));
            }
        }
    }

    #[test]
    fn pixel_heights_clamp_between_dot_diameter_and_max_height() {
        let heights = equalizer_bar_pixel_heights([0.0, 0.25, 0.5, 0.75, 1.0, 1.5], 4.0, 24.0);
        assert!((heights[0] - 4.0).abs() < 1e-4);
        assert!((heights[2] - 14.0).abs() < 1e-4);
        assert!((heights[4] - 24.0).abs() < 1e-4);
        assert!((heights[5] - 24.0).abs() < 1e-4);
    }
}
