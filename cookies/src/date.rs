//! A cookie's date (RFC 6265, 5.1.1): read the way the RFC says to,
//! which is how browsers read them - forgiving of the many shapes
//! servers send ("Sun, 06 Nov 1994 08:49:37 GMT", "Sunday, 06-Nov-94
//! 08:49:37 GMT", "Sun Nov  6 08:49:37 1994", ...), but never guessing:
//! a time, a day of the month, a month and a year must each be found,
//! and the date must exist.

/// The date as seconds since 1970 (UTC; before 1970 negative), or None
/// if it is not one.
pub fn parse(text: &str) -> Option<i64> {
    let mut time = None;
    let mut day = None;
    let mut month = None;
    let mut year = None;
    for token in text.as_bytes().split(|&b| delimiter(b)).filter(|t| !t.is_empty()) {
        if time.is_none() {
            if let Some(found) = hms(token) {
                time = Some(found);
                continue;
            }
        }
        if day.is_none() {
            if let Some(found) = digits(token, 1, 2) {
                day = Some(found);
                continue;
            }
        }
        if month.is_none() {
            if let Some(found) = month_of(token) {
                month = Some(found);
                continue;
            }
        }
        if year.is_none() {
            if let Some(found) = digits(token, 2, 4) {
                year = Some(found);
                continue;
            }
        }
    }
    let ((hour, minute, second), day, month, mut year) = (time?, day?, month?, year?);
    if (70..=99).contains(&year) {
        year += 1900;
    } else if year <= 69 {
        year += 2000;
    }
    if !(1..=31).contains(&day) || year < 1601 || hour > 23 || minute > 59 || second > 59 || day > days_in(month, year) {
        return None;
    }
    let days = days_from_civil(year as i64, month as i64, day as i64);
    Some(days * 86_400 + (hour * 3600 + minute * 60 + second) as i64)
}

/// The RFC's delimiters: tab, and every visible character but digits,
/// letters and ":".
fn delimiter(b: u8) -> bool {
    b == 0x09 || (0x20..=0x2f).contains(&b) || (0x3b..=0x40).contains(&b) || (0x5b..=0x60).contains(&b) || (0x7b..=0x7e).contains(&b)
}

/// `min` to `max` digits, then anything that does not start with one.
fn digits(token: &[u8], min: usize, max: usize) -> Option<u32> {
    let n = token.iter().take_while(|b| b.is_ascii_digit()).count();
    if n < min || n > max {
        return None;
    }
    Some(token[..n].iter().fold(0, |v, &b| v * 10 + u32::from(b - b'0')))
}

/// "H:M:S", each one or two digits, then anything not a digit.
fn hms(token: &[u8]) -> Option<(u32, u32, u32)> {
    let mut fields = [0u32; 3];
    let mut at = 0;
    for (n, field) in fields.iter_mut().enumerate() {
        let len = token[at..].iter().take(2).take_while(|b| b.is_ascii_digit()).count();
        if len == 0 {
            return None;
        }
        *field = token[at..at + len].iter().fold(0, |v, &b| v * 10 + u32::from(b - b'0'));
        at += len;
        if n < 2 {
            if token.get(at) != Some(&b':') {
                return None;
            }
            at += 1;
        }
    }
    if token.get(at).is_some_and(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((fields[0], fields[1], fields[2]))
}

fn month_of(token: &[u8]) -> Option<u32> {
    const MONTHS: [&[u8; 3]; 12] = [b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec"];
    let start = token.get(..3)?;
    MONTHS.iter().position(|m| start.eq_ignore_ascii_case(*m)).map(|n| n as u32 + 1)
}

fn days_in(month: u32, year: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn the_shapes_servers_send_read_as_the_same_moment() {
        // RFC 9110's three forms of one date, and others met in the wild.
        for text in [
            "Sun, 06 Nov 1994 08:49:37 GMT",
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun Nov  6 08:49:37 1994",
            "06 nov 1994 08:49:37",
            "Sun, 06-NOVEMBER-1994 08:49:37 GMT+0000",
            "8:49:37 6 Nov 1994",
        ] {
            assert_eq!(parse(text), Some(784_111_777), "{text}");
        }
        assert_eq!(parse("Wed, 09 Jun 2021 10:18:14 GMT"), Some(1_623_233_894));
        assert_eq!(parse("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse("Mon, 01 Jan 1601 00:00:00 GMT"), Some(-11_644_473_600));
        assert_eq!(parse("Fri, 31 Dec 9999 23:59:59 GMT"), Some(253_402_300_799));
        assert_eq!(parse("Thu, 29 Feb 2024 12:00:00 GMT"), Some(1_709_208_000));
    }

    #[test]
    fn two_digit_years_are_1970_to_2069() {
        assert_eq!(parse("Wed, 31-Dec-69 23:59:59 GMT"), Some(3_155_759_999));
        assert_eq!(parse("Thu, 01-Jan-70 00:00:00 GMT"), Some(0));
    }

    #[test]
    fn what_is_missing_or_impossible_is_no_date() {
        for text in [
            "",
            "Sun, 06 Nov 1994",
            "06 Nov 1994 08:49",
            "Sun, 06 Nov 08:49:37 GMT",
            "Sun, 06 Xyz 1994 08:49:37 GMT",
            "Wed, 29 Feb 2023 12:00:00 GMT",
            "Mon, 31 Apr 2023 12:00:00 GMT",
            "Sun, 32 Nov 1994 08:49:37 GMT",
            "Sun, 00 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1600 08:49:37 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:60:00 GMT",
            "Sun, 06 Nov 1994 08:49:60 GMT",
            "Sun, 06 Nov 1994 08:49:375 GMT",
            "Sun, 06 Nov 19945 08:49:37 GMT",
            "1994-11-06T08:49:37Z",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
