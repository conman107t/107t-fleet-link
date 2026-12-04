// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Midnight Eastern time, for the nightly clear (design, section 4).
//!
//! US Eastern (`America/New_York`) is UTC-5, or UTC-4 during daylight saving: from 2 a.m. on the
//! second Sunday of March to 2 a.m. on the first Sunday of November (the rule since 2007). Midnight
//! never falls inside a change, so a date's offset at midnight is decided by the date alone: EDT
//! from the day after the March change through the day of the November change.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i64 = 86_400;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil year of a day number.
fn year_of(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    if mp >= 10 { y + 1 } else { y }
}

/// The day number of the `n`th Sunday (1-based) of a month.
fn nth_sunday(y: i64, m: i64, n: i64) -> i64 {
    let first = days_from_civil(y, m, 1);
    // 1970-01-01 was a Thursday; (days + 4) % 7 is 0 on Sundays.
    let to_sunday = (7 - (first + 4).rem_euclid(7)) % 7;
    first + to_sunday + 7 * (n - 1)
}

/// The UTC offset in seconds at local midnight starting the given day.
fn offset_at_midnight(day: i64) -> i64 {
    let y = year_of(day);
    let start = nth_sunday(y, 3, 2);
    let end = nth_sunday(y, 11, 1);
    if day > start && day <= end {
        -4 * 3600
    } else {
        -5 * 3600
    }
}

/// The next midnight in US Eastern time strictly after `now` (Unix seconds).
pub fn next_midnight_eastern(now: i64) -> i64 {
    // The local day `now` falls in, from a guess at either offset; then step forward.
    let mut day = (now - 5 * 3600).div_euclid(DAY);
    loop {
        let at = (day + 1) * DAY - offset_at_midnight(day + 1);
        if at > now {
            return at;
        }
        day += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unix seconds for a UTC date and time.
    fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * 3600 + min * 60
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 3), 20_790);
        assert_eq!(year_of(20_790), 2026);
        assert_eq!(year_of(days_from_civil(2027, 1, 1)), 2027);
        assert_eq!(year_of(days_from_civil(2026, 12, 31)), 2026);
    }

    #[test]
    fn sundays_of_the_daylight_saving_changes() {
        assert_eq!(nth_sunday(2026, 3, 2), days_from_civil(2026, 3, 8));
        assert_eq!(nth_sunday(2026, 11, 1), days_from_civil(2026, 11, 1));
        assert_eq!(nth_sunday(2027, 3, 2), days_from_civil(2027, 3, 14));
        assert_eq!(nth_sunday(2027, 11, 1), days_from_civil(2027, 11, 7));
    }

    #[test]
    fn winter_midnight_is_five_in_the_morning_utc() {
        // 3 Dec 2026, 20:00 EST = 4 Dec 01:00 UTC: next midnight is 4 Dec 00:00 EST = 05:00 UTC.
        assert_eq!(
            next_midnight_eastern(utc(2026, 12, 4, 1, 0)),
            utc(2026, 12, 4, 5, 0)
        );
        // Just after midnight: the next one is a day later.
        assert_eq!(
            next_midnight_eastern(utc(2026, 12, 4, 5, 0)),
            utc(2026, 12, 5, 5, 0)
        );
    }

    #[test]
    fn summer_midnight_is_four_in_the_morning_utc() {
        assert_eq!(
            next_midnight_eastern(utc(2026, 7, 1, 12, 0)),
            utc(2026, 7, 2, 4, 0)
        );
        assert_eq!(
            next_midnight_eastern(utc(2026, 7, 2, 3, 59)),
            utc(2026, 7, 2, 4, 0)
        );
    }

    #[test]
    fn midnights_around_the_changes() {
        // March 2026: the change is Sunday 8 March at 2 a.m. Midnight starting the 8th is still
        // EST (05:00 UTC); midnight starting the 9th is EDT (04:00 UTC).
        assert_eq!(
            next_midnight_eastern(utc(2026, 3, 7, 12, 0)),
            utc(2026, 3, 8, 5, 0)
        );
        assert_eq!(
            next_midnight_eastern(utc(2026, 3, 8, 12, 0)),
            utc(2026, 3, 9, 4, 0)
        );
        // November 2026: the change is Sunday 1 November at 2 a.m. Midnight starting the 1st is
        // still EDT (04:00 UTC); midnight starting the 2nd is EST (05:00 UTC).
        assert_eq!(
            next_midnight_eastern(utc(2026, 10, 31, 12, 0)),
            utc(2026, 11, 1, 4, 0)
        );
        assert_eq!(
            next_midnight_eastern(utc(2026, 11, 1, 12, 0)),
            utc(2026, 11, 2, 5, 0)
        );
    }
}
