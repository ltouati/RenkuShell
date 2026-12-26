// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Built-in Today Calendar & Clock strip model for RenkuNotificationCenter.
//! Pure civil-date arithmetic with zero external timezone crates.

#![forbid(unsafe_code)]

use crate::i18n::Catalog;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodayWeekDay {
    pub weekday_short: String,
    pub day_of_month: u32,
    pub is_today: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodayCalendar {
    pub time_label: String,
    pub month_year: String,
    pub days: [TodayWeekDay; 7],
}

/// Converts a proleptic Gregorian date `(year, month 1..=12, day 1..=31)` to
/// days since `1970-01-01` (Howard Hinnant's civil-to-days algorithm).
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let m = month.clamp(1, 12) as i64;
    let d = day.clamp(1, 31) as i64;
    let y = (year as i64) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = (m + if m > 2 { -3 } else { 9 }) as u64;
    let doy = (153 * mp + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Converts days since `1970-01-01` back to `(year, month 1..=12, day 1..=31)`.
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d)
}

/// Builds the compact 7-day Today calendar & clock view for the given local
/// date and time. Uses Monday-first weeks for European locales (`fr`, `de`,
/// `es`) and Sunday-first weeks for `en` and `ja`.
pub fn build_today_calendar(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    catalog: &Catalog,
) -> TodayCalendar {
    const WEEKDAY_KEYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    const MONTH_KEYS: [&str; 12] = [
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

    let today_serial = days_from_civil(year, month, day);
    // 1970-01-01 was Thursday (4); Sunday = 0..Saturday = 6
    let today_wday = (today_serial + 4).rem_euclid(7) as usize;
    let monday_first = matches!(catalog.lang(), "fr" | "de" | "es");
    let offset_from_week_start = if monday_first {
        (today_wday + 6) % 7
    } else {
        today_wday
    };
    let week_start_serial = today_serial - (offset_from_week_start as i64);

    let days: [TodayWeekDay; 7] = std::array::from_fn(|i| {
        let serial = week_start_serial + (i as i64);
        let (_y, _m, dom) = civil_from_days(serial);
        let wday = (serial + 4).rem_euclid(7) as usize;
        TodayWeekDay {
            weekday_short: catalog.tr(WEEKDAY_KEYS[wday]).to_string(),
            day_of_month: dom,
            is_today: serial == today_serial,
        }
    });

    let mo_name = catalog.tr(
        MONTH_KEYS
            .get(month.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("January"),
    );
    let month_year = if catalog.lang() == "ja" {
        format!("{year}年{mo_name}")
    } else {
        format!("{mo_name} {year}")
    };

    TodayCalendar {
        time_label: format!("{:02}:{:02}", hour % 24, minute % 60),
        month_year,
        days,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_week_strip_across_year_and_leap_boundaries_with_locale_week_start() {
        let en = Catalog::for_locale("en_US.UTF-8");
        let fr = Catalog::for_locale("fr_FR.UTF-8");

        // 2024-02-29 is a Thursday (leap day).
        // English week (Sun..Sat): Feb 25, 26, 27, 28, 29*, Mar 1, 2
        let leap_en = build_today_calendar(2024, 2, 29, 9, 5, &en);
        assert_eq!(leap_en.time_label, "09:05");
        assert_eq!(leap_en.month_year, "February 2024");
        let en_days: Vec<u32> = leap_en.days.iter().map(|d| d.day_of_month).collect();
        assert_eq!(en_days, vec![25, 26, 27, 28, 29, 1, 2]);
        assert_eq!(leap_en.days.iter().filter(|d| d.is_today).count(), 1);
        assert!(leap_en.days[4].is_today);
        assert_eq!(leap_en.days[0].weekday_short, "Su");

        // 2026-12-30 is a Wednesday.
        // French week (Mon..Sun): Dec 28, 29, 30*, 31, Jan 1, 2, 3
        let new_year_fr = build_today_calendar(2026, 12, 30, 23, 45, &fr);
        assert_eq!(new_year_fr.time_label, "23:45");
        let fr_days: Vec<u32> = new_year_fr.days.iter().map(|d| d.day_of_month).collect();
        assert_eq!(fr_days, vec![28, 29, 30, 31, 1, 2, 3]);
        assert!(new_year_fr.days[2].is_today);
        assert_eq!(new_year_fr.days[0].weekday_short, fr.tr("Mo"));
    }
}
