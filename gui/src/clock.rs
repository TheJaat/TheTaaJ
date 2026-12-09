//! Dates and times for the clock and calendar applications (K236): the
//! civil calendar from a day count (proleptic Gregorian, as the C
//! library's `gmtime` - the days-from-civil algorithm, exact for any
//! year in an i64), a month laid out in weeks, and a stopwatch and a
//! countdown timer as state machines over a monotonic clock. No machine
//! in it: host-tested.

use alloc::string::String;
use core::fmt::Write;

/// A day: year, month 1-12, day 1-31.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i64,
    pub month: u32,
    pub day: u32,
}

pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
/// Monday first, as ISO 8601 has it.
pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl Date {
    /// The day `days` after 1 January 1970.
    pub fn from_days(days: i64) -> Date {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + i64::from(month <= 2);
        Date { year, month, day }
    }

    /// Days since 1 January 1970 (negative before).
    pub fn days(self) -> i64 {
        let year = self.year - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let yoe = year.rem_euclid(400);
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// 0 for Monday ... 6 for Sunday (1970-01-01 was a Thursday).
    pub fn weekday(self) -> usize {
        (self.days() + 3).rem_euclid(7) as usize
    }

    pub fn is_leap(year: i64) -> bool {
        year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
    }

    pub fn month_length(year: i64, month: u32) -> u32 {
        match month {
            2 if Date::is_leap(year) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// The first of the month `by` months on (back, if negative).
    pub fn months_on(self, by: i64) -> Date {
        let index = self.year * 12 + i64::from(self.month) - 1 + by;
        Date { year: index.div_euclid(12), month: index.rem_euclid(12) as u32 + 1, day: 1 }
    }
}

/// A month as a calendar shows it: six weeks of seven days, Monday
/// first, 0 where a day of another month would be.
pub fn month_grid(year: i64, month: u32) -> [[u32; 7]; 6] {
    let mut grid = [[0; 7]; 6];
    let first = Date { year, month, day: 1 }.weekday();
    for day in 1..=Date::month_length(year, month) {
        let at = first + day as usize - 1;
        grid[at / 7][at % 7] = day;
    }
    grid
}

/// The time of day of `realtime_ns` (since 1970, UTC): the date, and
/// hours, minutes, seconds.
pub fn civil(realtime_ns: u64) -> (Date, u32, u32, u32) {
    let seconds = realtime_ns / 1_000_000_000;
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    (Date::from_days(days), (rest / 3600) as u32, (rest / 60 % 60) as u32, (rest % 60) as u32)
}

/// A duration as m:ss.t (tenths), or h:mm:ss.t past an hour.
pub fn duration(ns: u64) -> String {
    let tenths = ns / 100_000_000;
    let (h, m, s, t) = (tenths / 36_000, tenths / 600 % 60, tenths / 10 % 60, tenths % 10);
    let mut out = String::new();
    if h > 0 {
        let _ = write!(out, "{h}:{m:02}:{s:02}.{t}");
    } else {
        let _ = write!(out, "{m}:{s:02}.{t}");
    }
    out
}

/// A stopwatch: started, stopped, started again (the time adds up),
/// reset. Times are a monotonic clock's nanoseconds, given by the
/// caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stopwatch {
    /// Counted before the current run.
    before: u64,
    /// When the current run began, if it is running.
    since: Option<u64>,
}

impl Stopwatch {
    pub fn running(&self) -> bool {
        self.since.is_some()
    }

    pub fn toggle(&mut self, now: u64) {
        match self.since.take() {
            Some(since) => self.before += now.saturating_sub(since),
            None => self.since = Some(now),
        }
    }

    pub fn reset(&mut self) {
        *self = Stopwatch::default();
    }

    pub fn elapsed(&self, now: u64) -> u64 {
        self.before + self.since.map_or(0, |since| now.saturating_sub(since))
    }
}

/// A countdown: `length` from when it started; paused and resumed like
/// the stopwatch; done once, when nothing is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub length: u64,
    watch: Stopwatch,
    told: bool,
}

impl Timer {
    pub fn new(length: u64) -> Timer {
        Timer { length, watch: Stopwatch::default(), told: false }
    }

    /// Starts or pauses it; a timer already done starts again from its
    /// whole length (not at 0:00.0 left, done at once).
    pub fn toggle(&mut self, now: u64) {
        if self.told && !self.running() {
            *self = Timer::new(self.length);
        }
        self.watch.toggle(now);
    }

    pub fn running(&self) -> bool {
        self.watch.running()
    }

    pub fn left(&self, now: u64) -> u64 {
        self.length.saturating_sub(self.watch.elapsed(now))
    }

    /// True once, the first time it is asked after nothing is left.
    pub fn done(&mut self, now: u64) -> bool {
        if self.left(now) == 0 && !self.told {
            self.told = true;
            if self.watch.running() {
                self.watch.toggle(now);
            }
            return true;
        }
        false
    }

    /// When it will be done, if it is running.
    pub fn due(&self, now: u64) -> Option<u64> {
        self.running().then(|| now + self.left(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_go_there_and_back() {
        assert_eq!(Date::from_days(0), Date { year: 1970, month: 1, day: 1 });
        assert_eq!(Date { year: 2000, month: 2, day: 29 }.days(), 11_016);
        assert_eq!(Date::from_days(-1), Date { year: 1969, month: 12, day: 31 });
        for days in (-800_000..800_000).step_by(997) {
            let date = Date::from_days(days);
            assert_eq!(date.days(), days, "{date:?}");
            assert!(date.day >= 1 && date.day <= Date::month_length(date.year, date.month));
        }
    }

    #[test]
    fn weekdays_and_leap_years() {
        assert_eq!(WEEKDAYS[Date { year: 1970, month: 1, day: 1 }.weekday()], "Thursday");
        assert_eq!(WEEKDAYS[Date { year: 2026, month: 2, day: 1 }.weekday()], "Sunday");
        assert_eq!(WEEKDAYS[Date { year: 2000, month: 1, day: 1 }.weekday()], "Saturday");
        assert!(Date::is_leap(2000) && Date::is_leap(2024) && !Date::is_leap(1900) && !Date::is_leap(2026));
        assert_eq!((Date::month_length(2024, 2), Date::month_length(2026, 2), Date::month_length(2026, 4)), (29, 28, 30));
    }

    #[test]
    fn a_month_in_weeks() {
        // February 2026 starts on a Sunday: the first week has only the 1st.
        let grid = month_grid(2026, 2);
        assert_eq!(grid[0], [0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(grid[1], [2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(grid[4][6], 0);
        assert_eq!(grid.iter().flatten().filter(|&&d| d > 0).count(), 28);
        assert_eq!(Date { year: 2026, month: 12, day: 9 }.months_on(1), Date { year: 2027, month: 1, day: 1 });
        assert_eq!(Date { year: 2026, month: 1, day: 9 }.months_on(-1), Date { year: 2025, month: 12, day: 1 });
    }

    #[test]
    fn the_time_of_day_and_durations() {
        // 2026-12-09 21:05:07 UTC.
        let ns = (Date { year: 2026, month: 12, day: 9 }.days() as u64 * 86_400 + 21 * 3600 + 5 * 60 + 7) * 1_000_000_000;
        assert_eq!(civil(ns), (Date { year: 2026, month: 12, day: 9 }, 21, 5, 7));
        assert_eq!(duration(0), "0:00.0");
        assert_eq!(duration(61_250_000_000), "1:01.2");
        assert_eq!(duration(3_725_000_000_000), "1:02:05.0");
    }

    #[test]
    fn a_stopwatch_adds_up_its_runs_and_a_timer_is_done_once() {
        let s = 1_000_000_000;
        let mut watch = Stopwatch::default();
        watch.toggle(10 * s);
        assert_eq!(watch.elapsed(12 * s), 2 * s);
        watch.toggle(13 * s);
        assert_eq!(watch.elapsed(100 * s), 3 * s);
        watch.toggle(200 * s);
        assert_eq!(watch.elapsed(201 * s), 4 * s);
        watch.reset();
        assert_eq!(watch.elapsed(300 * s), 0);
        let mut timer = Timer::new(5 * s);
        timer.toggle(0);
        assert_eq!(timer.due(s), Some(5 * s));
        timer.toggle(2 * s); // paused with 3 s left
        assert_eq!((timer.left(50 * s), timer.due(50 * s)), (3 * s, None));
        assert!(!timer.done(50 * s));
        timer.toggle(60 * s);
        assert!(!timer.done(62 * s));
        assert!(timer.done(63 * s));
        assert!(!timer.done(64 * s), "told once");
        assert!(!timer.running());
        // Started again once done: the whole length, from now.
        timer.toggle(100 * s);
        assert_eq!((timer.left(101 * s), timer.running()), (4 * s, true));
        assert!(timer.done(105 * s));
    }
}
