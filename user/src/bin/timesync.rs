//! timesync: sets the clock from a time server (K156) - a program on
//! the disk, given "net.admin" (only such a program may ask the network
//! service to).
//!
//!   timesync ADDRESS[:PORT]       PORT 123 if not given
//!
//! The network service asks the server (SNTP) and sets the clock; this
//! then reads the clock as any program does, and says the date.

#![no_std]
#![no_main]

use taaj::net::{Ipv4, Net};
use taaj::{eprintln, println};

taaj::program!(main);

/// A date from seconds since 1970, UTC: year, month, day, hour, minute,
/// second. (Howard Hinnant's civil_from_days, as the kernel's rtc.rs.)
fn date(seconds: u64) -> (i64, u64, u64, u64, u64, u64) {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u64;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 } as u64;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day, rest / 3_600, rest % 3_600 / 60, rest % 60)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let parsed = arguments.first().and_then(|text| match text.split_once(':') {
        Some((address, port)) => Some((Ipv4::parse(address)?, port.parse::<u16>().ok().filter(|&port| port != 0)?)),
        None => Some((Ipv4::parse(text)?, 123)),
    });
    let (Some((server, port)), 1) = (parsed, arguments.len()) else {
        eprintln!("usage: timesync ADDRESS[:PORT]");
        return 2;
    };
    let Some(net) = Net::find() else {
        eprintln!("timesync: no network for this program");
        return 1;
    };
    match net.time_sync(server, port) {
        Ok((_, moved, stratum)) => {
            let (y, mo, d, h, mi, s) = date(taaj::realtime_ns() / 1_000_000_000);
            println!("timesync: the clock is now {y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC, moved {} s; from {server}:{port}, stratum {stratum}", moved / 1_000_000_000);
            0
        }
        Err(error) => {
            eprintln!("timesync: {server}:{port}: {}", error.describe());
            1
        }
    }
}
