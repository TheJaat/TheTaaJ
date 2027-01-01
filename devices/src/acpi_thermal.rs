//! ACPI thermal zones (K243's rest): what the firmware says about the
//! machine's temperatures, and what to do about them - host-tested; the
//! `power` service runs it with the AML interpreter (`aml`).
//!
//! A thermal zone (`ThermalZone (TZ00)`) has a temperature (`_TMP`) and
//! trip points, each in tenths of a kelvin:
//!   - `_CRT`: critical - the machine must be switched off, now (cleanly
//!     if it can: through init);
//!   - `_HOT`: so hot that sleeping would be wise (treated as `_CRT`'s
//!     warning: logged);
//!   - `_PSV`: passive cooling - the CPU slowed (here: the power profile
//!     held at the saver, through the kernel's ENERGY_INFO, until it is
//!     cool again);
//!   - `_AC0` .. `_AC9`: active cooling - at or above `_ACx`, the
//!     devices in `_ALx` (fans) on: their `_PR0` power resources' `_ON`
//!     run (or, without `_PR0`, their `_PS0`); below, `_OFF` (`_PS3`).
//!     `_AC0` is the hottest, with the most cooling.
//!
//! Variable-speed fans (ACPI 4.0's fan device, ACPI 6.5 11.3; fan-speed-1):
//! a fan with `_FSL` and either `_FPS` (its performance states) or
//! `_FIF`'s fine grain control is driven by speed, not only on and off.
//! The active levels that list it are mapped onto its speeds: the
//! hottest of them that is on runs it fastest, each cooler one slower,
//! and below the coolest it runs at its slowest state (or 0 % with fine
//! grain control) - `FanSpeeds::level` says how. `_FST` is read after
//! each change, for the speed it really runs at. A fan without them is
//! switched on and off as before. Where `_FPS`'s states name the active
//! level they go with (their trip point field), that level runs the fan
//! at the state that names it, not at the proportional guess
//! (`FanSpeeds::speed_at`, k243-sensors-1); a fan's Notify 0x80 has
//! `_FST` read again and said (`fan_notice`), and `sysinfo` shows each
//! fan power drives (`encode_thermal`).
//!
//! A fan listed by several zones (fan-shared-1): each zone's policy says
//! what it wants of the fan, with its own hysteresis; the fan runs as
//! the most demanding of them asks (`Demands`) - on while any wants it
//! on, at the fastest speed any asks for - so a cool zone never switches
//! off what a hot one needs. A power resource shared by several fans is
//! counted the same way (`PowerHolders`): `_OFF` only when no fan still
//! needs it, as ACPI's power resources are meant to be used.
//!
//! Each trip has a hysteresis of `HYSTERESIS` (2 K) on the way down, so
//! a fan at its threshold does not switch on and off every reading.
//!
//! How often a zone is read (thermal-notify-1): its `_TZP`, in tenths of
//! a second, bounded to `POLL_MIN_S`..`POLL_MAX_S`; `_TZP` 0 says "I
//! notify, do not poll" - still read every `POLL_SAFETY_S`, as firmware
//! that forgets a Notify is common and a missed critical trip is not
//! a risk worth taking; no `_TZP`, every `POLL_DEFAULT_S` (as before).
//! A `Notify (zone, 0x80/0x81/0x82)` reads it at once (`acpi_notify`).
//!
//! The passive formula (ACPI 6.5, 11.1.5.1): while passive cooling is on,
//! every `_TSP` tenths of a second, the performance to take away is
//! ΔP[%] = `_TC1` × (Tn − Tn−1) + `_TC2` × (Tn − `_PSV`), temperatures in
//! kelvin. With ACPI's tenths of a kelvin the same sum is in tenths of a
//! percent - `Passive` keeps the cap in those, so no division is lost.

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

/// Tenths of a kelvin below a trip before what it started is undone.
pub const HYSTERESIS: u64 = 20;
/// The most active-cooling levels ACPI has.
pub const ACTIVE_LEVELS: usize = 10;
/// A zone with no `_TZP`: read every 2 s (thermal-1's rate, kept).
pub const POLL_DEFAULT_S: u64 = 2;
/// `_TZP` bounded: never more often than once a second (each read runs
/// the firmware's AML, often through the EC), never less than once a
/// minute (a zone heats faster than that).
pub const POLL_MIN_S: u64 = 1;
pub const POLL_MAX_S: u64 = 60;
/// `_TZP` 0 ("notified, not polled"): read every 30 s all the same.
pub const POLL_SAFETY_S: u64 = 30;
/// The lowest performance cap the passive formula may reach, in percent:
/// a CPU held at nothing would never finish what heats it, nor cool it
/// by finishing.
pub const PASSIVE_FLOOR: u64 = 10;

/// One thermal zone, as read.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Zone {
    pub path: String,
    /// Tenths of a kelvin; None if `_TMP` could not be read.
    pub temperature: Option<u64>,
    pub critical: Option<u64>,
    pub hot: Option<u64>,
    pub passive: Option<u64>,
    /// (`_ACx`'s trip, `_ALx`'s devices), x from 0.
    pub active: Vec<(u64, Vec<String>)>,
    /// `_TZP`: how often to read it, in tenths of a second (0: it
    /// notifies instead) - thermal-notify-1.
    pub polling: Option<u64>,
    /// `_TC1`, `_TC2`: the passive formula's constants.
    pub tc1: Option<u64>,
    pub tc2: Option<u64>,
    /// `_TSP`: the passive formula's sampling period, tenths of a second.
    pub sample: Option<u64>,
}

impl Zone {
    /// How many ticks (of `per_second` a second) until this zone is read
    /// again: its `_TZP` bounded, the safety poll for `_TZP` 0, the
    /// default without one; while `slowed`, at most its `_TSP` (bounded
    /// the same), so a read is there at each of the passive formula's
    /// samples - which are taken only every `_TSP` (`Passive::sample`),
    /// however often the zone is read.
    pub fn period(&self, slowed: bool, per_second: u64) -> u64 {
        let poll = match self.polling {
            None => POLL_DEFAULT_S * per_second,
            Some(0) => POLL_SAFETY_S * per_second,
            Some(tenths) => bounded_ticks(tenths, per_second),
        };
        match self.sample_ticks(per_second) {
            Some(sample) if slowed => poll.min(sample),
            _ => poll,
        }
    }

    /// The passive formula's sampling period in ticks: `_TSP` bounded as
    /// `_TZP` is - None without `_TSP` (or 0), `_TC1` or `_TC2`.
    pub fn sample_ticks(&self, per_second: u64) -> Option<u64> {
        match self.sample {
            Some(tenths) if tenths > 0 && self.tc1.is_some() && self.tc2.is_some() => Some(bounded_ticks(tenths, per_second)),
            _ => None,
        }
    }

    /// What `period` follows, said: "read every 10 s (_TZP)". The exact
    /// period, tenths and all, as `period` reads it (a review of
    /// thermal-notify-1: it used to say whole seconds - "every 1 s" for
    /// a `_TZP` of 15, read every 1.5 s).
    pub fn period_text(&self) -> String {
        match self.polling {
            None => alloc::format!("read every {POLL_DEFAULT_S} s (no _TZP)"),
            Some(0) => alloc::format!("notified (_TZP 0), read every {POLL_SAFETY_S} s all the same"),
            Some(tenths) => {
                let used = tenths.clamp(POLL_MIN_S * 10, POLL_MAX_S * 10);
                let s = if used % 10 == 0 { alloc::format!("{}", used / 10) } else { alloc::format!("{}.{}", used / 10, used % 10) };
                if used == tenths {
                    alloc::format!("read every {s} s (_TZP {tenths})")
                } else {
                    alloc::format!("read every {s} s (_TZP {tenths}, bounded to {POLL_MIN_S}-{POLL_MAX_S} s)")
                }
            }
        }
    }
}

/// `tenths` of a second in ticks of `per_second` a second, bounded to
/// POLL_MIN_S..POLL_MAX_S - `_TZP` and `_TSP` alike.
fn bounded_ticks(tenths: u64, per_second: u64) -> u64 {
    (tenths.saturating_mul(per_second) / 10).clamp(POLL_MIN_S * per_second, POLL_MAX_S * per_second)
}

/// The passive formula's state for one zone (thermal-notify-1): the
/// performance cap, in tenths of a percent, and the last temperature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passive {
    cap: i64,
    last: Option<u64>,
    /// When the next sample is due (ticks): ACPI defines the formula per
    /// `_TSP`, so reads in between - a short `_TZP`, a Notify - take none.
    next: Option<u64>,
}

impl Default for Passive {
    fn default() -> Self {
        Passive { cap: 1000, last: None, next: None }
    }
}

impl Passive {
    /// One sample at temperature `t` (tenths of a kelvin) against `_PSV`
    /// `psv` with constants `tc1`, `tc2`: the cap moved by ΔP and
    /// bounded to PASSIVE_FLOOR..100 %. The new cap in whole percent.
    /// The first sample has no Tn−1: only `_TC2`'s term counts.
    pub fn step(&mut self, t: u64, psv: u64, tc1: u64, tc2: u64) -> u64 {
        // Firmware's integers are 64 bits: anything past i64 is taken as
        // i64's most (never wrapped to a negative, which would undo the
        // cap where the firmware asked for more).
        let wide = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let t_now = wide(t);
        let last = self.last.map_or(t_now, wide);
        let delta = wide(tc1).saturating_mul(t_now.saturating_sub(last)).saturating_add(wide(tc2).saturating_mul(t_now.saturating_sub(wide(psv))));
        self.cap = self.cap.saturating_sub(delta).clamp(PASSIVE_FLOOR as i64 * 10, 1000);
        self.last = Some(t);
        self.percent()
    }

    /// A read of the zone at `now` (ticks): a sample - `step` - only if
    /// `every` ticks (`_TSP`, `Zone::sample_ticks`) have passed since the
    /// last one, else None and nothing moves. Tn−1 is the last sample's
    /// temperature, not the last read's. (A review of thermal-notify-1:
    /// it stepped at every read, so a `_TZP` of 1 s with a `_TSP` of 10 s
    /// counted `_TC2`'s term ten times over, and Notifys added more.)
    pub fn sample(&mut self, now: u64, every: u64, t: u64, psv: u64, tc1: u64, tc2: u64) -> Option<u64> {
        if self.next.is_some_and(|next| now < next) {
            return None;
        }
        self.next = Some(now.saturating_add(every.max(1)));
        Some(self.step(t, psv, tc1, tc2))
    }

    /// The cap now, in whole percent (rounded down).
    pub fn percent(&self) -> u64 {
        (self.cap / 10) as u64
    }
}

/// Every thermal zone's path in the namespace.
pub fn zones(aml: &Interpreter) -> Vec<String> {
    aml.names().filter(|(_, object)| matches!(object, Object::ThermalZone)).map(|(path, _)| path.clone()).collect()
}

pub(crate) fn integer(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<u64> {
    match aml.evaluate(path, &[], host) {
        Ok(Object::Integer(v)) => Some(v),
        _ => None,
    }
}

/// A package of names (`_ALx`, `_PR0`): the paths in it.
pub(crate) fn names(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Vec<String> {
    match aml.evaluate(path, &[], host) {
        Ok(Object::Package(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Object::Name(name) | Object::String(name) => Some(name),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Zone `path` read: its temperature and its trips. A trip the
/// firmware does not give (or gives as 0 or garbage over 1000 °C) is
/// None.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Zone {
    let sane = |v: Option<u64>| v.filter(|&dk| dk > 0 && dk < 12_732);
    let mut at = |name: &str| sane(integer(aml, &alloc::format!("{path}.{name}"), host));
    let temperature = at("_TMP");
    let critical = at("_CRT");
    let hot = at("_HOT");
    let passive = at("_PSV");
    // Not `sane`: _TZP 0 means something, and these are no temperatures.
    let polling = integer(aml, &alloc::format!("{path}._TZP"), host);
    let tc1 = integer(aml, &alloc::format!("{path}._TC1"), host);
    let tc2 = integer(aml, &alloc::format!("{path}._TC2"), host);
    let sample = integer(aml, &alloc::format!("{path}._TSP"), host);
    let mut active = Vec::new();
    for x in 0..ACTIVE_LEVELS {
        let Some(trip) = sane(integer(aml, &alloc::format!("{path}._AC{x}"), host)) else { break };
        let fans = names(aml, &alloc::format!("{path}._AL{x}"), host);
        active.push((trip, fans));
    }
    Zone { path: path.into(), temperature, critical, hot, passive, active, polling, tc1, tc2, sample }
}

/// Tenths of a kelvin as degrees Celsius, to one decimal: "45.0".
pub fn celsius(dk: u64) -> String {
    let c = dk as i64 - 2732;
    alloc::format!("{}{}.{}", if c < 0 { "-" } else { "" }, c.abs() / 10, c.abs() % 10)
}

/// Tenths of a kelvin as whole degrees Celsius, rounded half away from
/// zero (sysinfo-thermal-1): 70.4 °C is 70, 70.5 is 71, -3.5 is -4, and
/// -0.4 is 0, not "-0". Whole degrees, as `sysinfo`'s Temperature line
/// says the CPU's sensors (which read whole degrees).
pub fn whole_celsius(dk: u64) -> i64 {
    let tenths = i64::try_from(dk).unwrap_or(i64::MAX) - 2732;
    if tenths >= 0 {
        (tenths + 5) / 10
    } else {
        -((-tenths + 5) / 10)
    }
}

/// A temperature or trip not given (or not readable) in
/// `encode_zones`'s fields.
pub const NOT_GIVEN: u32 = u32::MAX;
/// The most zones one answer to power's Thermal carries: a laptop has a
/// handful; 32 of the longest paths (255 bytes) fit a message (16 KiB)
/// with room to spare.
pub const ZONES_TOLD_MAX: usize = 32;

/// The zones as power's ThermalZones carries them (idl/power.idl,
/// sysinfo-thermal-1): a count, then each zone's path (a length byte,
/// then its bytes; cut at 255) and its temperature, critical, hot and
/// passive trips, each a little-endian u32 in tenths of a kelvin,
/// NOT_GIVEN for None. Only those: the fans and the passive formula's
/// constants are power's business, not what `sysinfo` shows. At most
/// ZONES_TOLD_MAX zones; a value that would not fit under NOT_GIVEN is
/// told as not given rather than as a wrong temperature.
pub fn encode_zones(zones: &[Zone]) -> Vec<u8> {
    let told = &zones[..zones.len().min(ZONES_TOLD_MAX)];
    let mut out = alloc::vec![told.len() as u8];
    // NOT_GIVEN itself is u32::MAX, so a value over it, or at it, goes
    // as not given.
    let field = |v: Option<u64>| v.and_then(|v| u32::try_from(v).ok()).unwrap_or(NOT_GIVEN);
    for zone in told {
        let path = &zone.path.as_bytes()[..zone.path.len().min(255)];
        out.push(path.len() as u8);
        out.extend_from_slice(path);
        for v in [zone.temperature, zone.critical, zone.hot, zone.passive] {
            out.extend_from_slice(&field(v).to_le_bytes());
        }
    }
    out
}

/// `encode_zones`'s bytes read back: each zone's path, temperature and
/// trips (the rest of `Zone` left empty). None if they are not exactly
/// that - short, long, a count over ZONES_TOLD_MAX, a path not UTF-8.
/// The fans' part `encode_thermal` may add after them is read and
/// checked too (k243-sensors-1), and left out.
pub fn decode_zones(bytes: &[u8]) -> Option<Vec<Zone>> {
    decode_thermal(bytes).map(|(zones, _)| zones)
}

/// The most fans one answer to power's Thermal carries: 16 of the
/// longest paths (255 bytes) after ZONES_TOLD_MAX of them still fit a
/// message (16 KiB): 8705 + 1 + 16 x 265 = 12946 bytes.
pub const FANS_TOLD_MAX: usize = 16;

/// A fan as `sysinfo` shows it (k243-sensors-1): what power last did
/// with it and what it last said of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FanTold {
    pub path: String,
    /// On or off as power last set it; None before power drove it (as
    /// the firmware left it).
    pub on: Option<bool>,
    /// Driven by speed (fan-speed-1), and then in percent (`_FIF`'s fine
    /// grain control) or by `_FPS` state.
    pub variable: bool,
    pub fine_grain: bool,
    /// The level `_FSL` was last given.
    pub level: Option<u64>,
    /// Its speed in RPM, as `_FST` last said (or its `_FPS` state's).
    pub rpm: Option<u64>,
}

/// `encode_zones`'s bytes, then - only where power drives a fan - the
/// fans (k243-sensors-1): a count (1 to FANS_TOLD_MAX), then each fan's
/// path (a length byte, then its bytes; cut at 255), a byte of flags
/// (bit 0 driven, bit 1 on, bit 2 variable, bit 3 fine grain) and two
/// little-endian u32s, its level and its RPM, NOT_GIVEN for None. With
/// no fan the bytes are `encode_zones`'s alone, as before, so a reader
/// of before still reads every answer of a machine without fans.
pub fn encode_thermal(zones: &[Zone], fans: &[FanTold]) -> Vec<u8> {
    let mut out = encode_zones(zones);
    let told = &fans[..fans.len().min(FANS_TOLD_MAX)];
    if told.is_empty() {
        return out;
    }
    out.push(told.len() as u8);
    let field = |v: Option<u64>| v.and_then(|v| u32::try_from(v).ok()).unwrap_or(NOT_GIVEN);
    for fan in told {
        let path = &fan.path.as_bytes()[..fan.path.len().min(255)];
        out.push(path.len() as u8);
        out.extend_from_slice(path);
        let flags = u8::from(fan.on.is_some()) | u8::from(fan.on == Some(true)) << 1 | u8::from(fan.variable) << 2 | u8::from(fan.fine_grain) << 3;
        out.push(flags);
        out.extend_from_slice(&field(fan.level).to_le_bytes());
        out.extend_from_slice(&field(fan.rpm).to_le_bytes());
    }
    out
}

/// `encode_thermal`'s bytes read back: the zones, and the fans (none
/// where the bytes end after the zones). None if they are not exactly
/// that: a fan count of 0 or over FANS_TOLD_MAX, a fan cut short, a
/// flag not known, a path not UTF-8, a byte left over.
pub fn decode_thermal(bytes: &[u8]) -> Option<(Vec<Zone>, Vec<FanTold>)> {
    let (zones, rest) = zones_from(bytes)?;
    let Some((&count, mut rest)) = rest.split_first() else { return Some((zones, Vec::new())) };
    if count == 0 || usize::from(count) > FANS_TOLD_MAX {
        return None;
    }
    let mut fans = Vec::new();
    for _ in 0..count {
        let (&length, after) = rest.split_first()?;
        let length = usize::from(length);
        if after.len() < length + 9 {
            return None;
        }
        let path = core::str::from_utf8(&after[..length]).ok()?;
        let flags = after[length];
        if flags & !0x0F != 0 || (flags & 1 == 0 && flags & 2 != 0) {
            return None;
        }
        let value = |at: usize| {
            let v = u32::from_le_bytes([after[at], after[at + 1], after[at + 2], after[at + 3]]);
            (v != NOT_GIVEN).then_some(u64::from(v))
        };
        fans.push(FanTold {
            path: path.into(),
            on: (flags & 1 != 0).then_some(flags & 2 != 0),
            variable: flags & 4 != 0,
            fine_grain: flags & 8 != 0,
            level: value(length + 1),
            rpm: value(length + 5),
        });
        rest = &after[length + 9..];
    }
    rest.is_empty().then_some((zones, fans))
}

/// What `sysinfo` says of one fan (k243-sensors-1): "\_SB_.FAN1 on,
/// level 1 (1150 RPM)", "\_SB_.FAN0 off", "\_SB_.FAN2 on, 70 %",
/// "\_SB_.FAN3 as the firmware left it".
pub fn fan_line(fan: &FanTold) -> String {
    let mut line = match fan.on {
        None => return alloc::format!("{} as the firmware left it", fan.path),
        Some(true) => alloc::format!("{} on", fan.path),
        Some(false) => alloc::format!("{} off", fan.path),
    };
    if fan.on == Some(true) && fan.variable {
        match (fan.level, fan.fine_grain) {
            (Some(level), true) => line.push_str(&alloc::format!(", {level} %")),
            (Some(level), false) => line.push_str(&alloc::format!(", level {level}")),
            (None, _) => {}
        }
        if let Some(rpm) = fan.rpm {
            line.push_str(&alloc::format!(" ({rpm} RPM)"));
        }
    }
    line
}

/// `sysinfo`'s lines under its Temperature line: the zones
/// (`zones_lines`), then a line a fan power drives - none where it
/// drives none, as before.
pub fn thermal_lines(zones: &[Zone], fans: &[FanTold]) -> Vec<String> {
    let mut lines = zones_lines(zones);
    lines.extend(fans.iter().map(|fan| alloc::format!("  fan          {}", fan_line(fan))));
    lines
}

/// The zones at the start of `bytes`, and what follows them.
fn zones_from(bytes: &[u8]) -> Option<(Vec<Zone>, &[u8])> {
    let (&count, mut rest) = bytes.split_first()?;
    if usize::from(count) > ZONES_TOLD_MAX {
        return None;
    }
    let mut zones = Vec::new();
    for _ in 0..count {
        let (&length, after) = rest.split_first()?;
        let length = usize::from(length);
        if after.len() < length + 16 {
            return None;
        }
        let path = core::str::from_utf8(&after[..length]).ok()?;
        let value = |n: usize| {
            let at = length + 4 * n;
            let v = u32::from_le_bytes([after[at], after[at + 1], after[at + 2], after[at + 3]]);
            (v != NOT_GIVEN).then_some(u64::from(v))
        };
        let (temperature, critical, hot, passive) = (value(0), value(1), value(2), value(3));
        zones.push(Zone { path: path.into(), temperature, critical, hot, passive, ..Zone::default() });
        rest = &after[length + 16..];
    }
    Some((zones, rest))
}

/// What `sysinfo` says of one zone (sysinfo-thermal-1): its path and
/// temperature in whole degrees Celsius, then the trips the firmware
/// gives - "\_TZ_.TZ00 70 °C; critical 100 °C, passive 60 °C". A zone
/// whose `_TMP` could not be read (an EC that does not answer, a region
/// power has no access to) says so, with its trips all the same.
pub fn zone_line(zone: &Zone) -> String {
    let mut line = match zone.temperature {
        Some(t) => alloc::format!("{} {} °C", zone.path, whole_celsius(t)),
        None => alloc::format!("{} not readable (_TMP)", zone.path),
    };
    let trips: Vec<String> = [("critical", zone.critical), ("hot", zone.hot), ("passive", zone.passive)]
        .into_iter()
        .filter_map(|(name, trip)| trip.map(|dk| alloc::format!("{name} {} °C", whole_celsius(dk))))
        .collect();
    if !trips.is_empty() {
        line.push_str("; ");
        line.push_str(&trips.join(", "));
    }
    line
}

/// `sysinfo`'s lines for the ACPI thermal zones, under its Temperature
/// line: one per zone, or one saying there are none (no zone in the
/// firmware's tables, or no ACPI - QEMU's machines, AArch64's), as its
/// Disks line says there is no disk controller rather than nothing.
pub fn zones_lines(zones: &[Zone]) -> Vec<String> {
    if zones.is_empty() {
        return alloc::vec![String::from("  zones        no ACPI thermal zone")];
    }
    zones.iter().map(|zone| alloc::format!("  zone         {}", zone_line(zone))).collect()
}

/// What a reading calls for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// At or above `_CRT`: switch off (cleanly, through init).
    SwitchOff,
    /// Passive cooling on (true) or off (false).
    Slow(bool),
    /// A cooling device on or off.
    Fan(String, bool),
    /// A variable-speed fan (fan-speed-1, `Policy::variable`): the
    /// hottest of its levels that is on, as (its rank among the levels
    /// that list it, 0 the hottest; how many levels list it) - or None,
    /// none on. `FanSpeeds::level` turns it into `_FSL`'s argument.
    FanSpeed(String, Option<(usize, usize)>),
}

/// What has been done so far, per zone: the policy's memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub slowed: bool,
    /// Active levels on (index x: `_ACx`).
    pub active_on: Vec<bool>,
    pub switching_off: bool,
    /// Each cooling device as last set: only changes are acted on.
    pub fans: Vec<(String, bool)>,
    /// The devices driven by speed, not on and off (fan-speed-1): those
    /// whose `read_fan_speeds` said how. Set by the caller before the
    /// first step.
    pub variable: Vec<String>,
    /// Each variable-speed fan's demand as last said (`Action::FanSpeed`).
    pub speeds: Vec<(String, Option<(usize, usize)>)>,
}

impl Policy {
    /// The actions `zone`'s reading calls for, given what is on now
    /// (and the policy updated). Nothing without a temperature: a zone
    /// that cannot be read is left as it is.
    pub fn step(&mut self, zone: &Zone) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(t) = zone.temperature else { return out };
        if zone.critical.is_some_and(|c| t >= c) && !self.switching_off {
            self.switching_off = true;
            out.push(Action::SwitchOff);
            return out;
        }
        if let Some(p) = zone.passive {
            if !self.slowed && t >= p {
                self.slowed = true;
                out.push(Action::Slow(true));
            } else if self.slowed && t + HYSTERESIS <= p {
                self.slowed = false;
                out.push(Action::Slow(false));
            }
        }
        self.active_on.resize(zone.active.len(), false);
        // From the coolest level (the last) to the hottest (_AC0): a
        // device in several levels' lists ends as the hottest one that
        // is on wants it.
        let mut wanted: Vec<(String, bool)> = Vec::new();
        for (x, (trip, fans)) in zone.active.iter().enumerate().rev() {
            let on = self.active_on[x];
            let now = if on { t + HYSTERESIS > *trip } else { t >= *trip };
            self.active_on[x] = now;
            for fan in fans {
                match wanted.iter_mut().find(|(f, _)| f == fan) {
                    Some(w) => w.1 |= now,
                    None => wanted.push((fan.clone(), now)),
                }
            }
        }
        for (fan, on) in wanted {
            if self.variable.contains(&fan) {
                let demand = fan_demand(&zone.active, &self.active_on, &fan);
                match self.speeds.iter_mut().find(|(f, _)| *f == fan) {
                    Some(known) if known.1 == demand => {}
                    Some(known) => {
                        known.1 = demand;
                        out.push(Action::FanSpeed(fan, demand));
                    }
                    None => {
                        self.speeds.push((fan.clone(), demand));
                        out.push(Action::FanSpeed(fan, demand));
                    }
                }
                continue;
            }
            match self.fans.iter_mut().find(|(f, _)| *f == fan) {
                Some(known) if known.1 == on => {}
                Some(known) => {
                    known.1 = on;
                    out.push(Action::Fan(fan, on));
                }
                None => {
                    self.fans.push((fan.clone(), on));
                    out.push(Action::Fan(fan, on));
                }
            }
        }
        out
    }
}

/// Fan `fan`'s demand in `active` given which levels are on: the hottest
/// level listing it that is on, as its rank among the levels listing it
/// (0 the hottest) and how many list it; None if none of them is on.
fn fan_demand(active: &[(u64, Vec<String>)], on: &[bool], fan: &String) -> Option<(usize, usize)> {
    // `active` is hottest first (_AC0 first), so the order of the levels
    // that list the fan is already hottest first.
    let listing: Vec<usize> = active.iter().enumerate().filter(|(_, (_, fans))| fans.contains(fan)).map(|(x, _)| x).collect();
    let rank = listing.iter().position(|&x| on.get(x).copied().unwrap_or(false))?;
    Some((rank, listing.len()))
}

/// Which fans hold each power resource on (fan-shared-1): ACPI's power
/// resources (chapter 7) are shared, and the OS counts their users - one
/// is on while any device that needs it is on, and only the last one
/// off runs its `_OFF`. Without the count, two fans sharing a resource (one `_PR0`
/// package naming the same `PFAN`) fight: one switched off runs
/// `PFAN._OFF` and stops the other, still wanted on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PowerHolders {
    /// (resource, the holders keeping it on): the fans power drives
    /// (fan-shared-1), and since devpower-3 every other device with
    /// `_PR0`/`_PR3`/`_PRW` power resources (`acpi_power`), each by its
    /// ACPI path - one count for all, so a resource a fan and a device
    /// share goes off only when neither needs it (ACPI 6.5 7.2: a power
    /// resource is off only when no device that references it is in a
    /// state needing it).
    held: Vec<(String, Vec<String>)>,
}

impl PowerHolders {
    /// Device `device` now needs `resource` on (`on`) or no longer does;
    /// None if the resource's `_ON` / `_OFF` is to be run, or Some(another
    /// device that holds it on) if not: on already for it, or kept on for
    /// it. A device switched off that never held the resource still runs
    /// `_OFF` when nobody else holds it (the first reading's "off", as
    /// firmware left it unknown). Call `hold` after an `_ON` that ran
    /// well, or for one skipped as on already.
    pub fn other_holder(&mut self, resource: &str, device: &str, on: bool) -> Option<String> {
        let index = self.held.iter().position(|(r, _)| r == resource);
        if !on {
            if let Some(i) = index {
                self.held[i].1.retain(|d| d != device);
            }
        }
        index.and_then(|i| self.held[i].1.iter().find(|d| *d != device).cloned())
    }

    /// Records `device` holding `resource` on (its `_ON` run, or on
    /// already for another).
    pub fn hold(&mut self, resource: &str, device: &str) {
        match self.held.iter_mut().find(|(r, _)| r == resource) {
            Some((_, devices)) if devices.iter().any(|d| d == device) => {}
            Some((_, devices)) => devices.push(device.into()),
            None => self.held.push((resource.into(), alloc::vec![device.into()])),
        }
    }

    /// Whether `device` holds any resource on.
    pub fn holds(&self, device: &str) -> bool {
        self.held.iter().any(|(_, devices)| devices.iter().any(|d| d == device))
    }

    /// The resources `holder` holds on (devpower-3).
    pub fn held_by(&self, holder: &str) -> Vec<String> {
        self.held.iter().filter(|(_, holders)| holders.iter().any(|h| h == holder)).map(|(r, _)| r.clone()).collect()
    }

    /// `holder` no longer needs `resource` (devpower-3): true if it held
    /// it and nobody else does now - its `_OFF` is to be run. Unlike
    /// `other_holder`'s "off" for a fan, a holder that never held the
    /// resource turns nothing off: a device's hold is taken only from a
    /// state that was read (`acpi_power::hold_at_start`) or switched.
    pub fn release(&mut self, resource: &str, holder: &str) -> bool {
        let Some((_, holders)) = self.held.iter_mut().find(|(r, _)| r == resource) else { return false };
        let before = holders.len();
        holders.retain(|h| h != holder);
        before != holders.len() && holders.is_empty()
    }

    /// After a wake (fan-shared-2): every resource some device holds put
    /// back on - its `_ON` run where its `_STA` does not say on (or
    /// cannot be read). S3 takes the power from everything, resources
    /// too, whatever the count said; ACPI 6.5 7.2 and 16.1 leave it to
    /// the OS to bring back those that were on, and only those: a
    /// resource nobody holds stays as the wake left it, so a fan that
    /// was off is not started by the wake. The holders themselves are
    /// unchanged - they held it before the sleep and still do. Gives
    /// each `_ON` run, with its error if it failed.
    pub fn restore(&self, aml: &mut Interpreter, host: &mut dyn Host) -> Vec<(String, Option<aml::Error>)> {
        let mut ran = Vec::new();
        for (resource, devices) in &self.held {
            if devices.is_empty() || integer(aml, &alloc::format!("{resource}._STA"), host).is_some_and(|s| s & 1 != 0) {
                continue;
            }
            let path = alloc::format!("{resource}._ON_");
            let result = aml.evaluate(&path, &[], host);
            ran.push((path, result.err()));
        }
        ran
    }
}

/// Switches cooling device `device` on or off: its `_PR0` power
/// resources' `_ON` or `_OFF`, or without them its `_PS0` / `_PS3`.
/// A resource another device holds on (`holders`, fan-shared-1) is left
/// as it is and said so. Ok(what was run), or the AML's error.
pub fn set_fan(aml: &mut Interpreter, device: &str, on: bool, holders: &mut PowerHolders, host: &mut dyn Host) -> Result<String, aml::Error> {
    let resources = names(aml, &alloc::format!("{device}._PR0"), host);
    let method = if on { "_ON_" } else { "_OFF" };
    if resources.is_empty() {
        let state = alloc::format!("{device}.{}", if on { "_PS0" } else { "_PS3" });
        aml.evaluate(&state, &[], host)?;
        return Ok(state);
    }
    let mut ran = String::new();
    for resource in resources {
        if !ran.is_empty() {
            ran.push_str(", ");
        }
        if let Some(other) = holders.other_holder(&resource, device, on) {
            if on {
                holders.hold(&resource, device);
                ran.push_str(&alloc::format!("{resource} on already, for {other}"));
            } else {
                ran.push_str(&alloc::format!("{resource} kept on, for {other}"));
            }
            continue;
        }
        let path = alloc::format!("{resource}.{method}");
        aml.evaluate(&path, &[], host)?;
        if on {
            holders.hold(&resource, device);
        }
        ran.push_str(&path);
    }
    Ok(ran)
}

/// Whether cooling device `device` is on, as its power resources' `_STA`
/// say (all of them on), or None if it does not say.
pub fn fan_on(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Option<bool> {
    let resources = names(aml, &alloc::format!("{device}._PR0"), host);
    if resources.is_empty() {
        return None;
    }
    let mut all = true;
    for resource in resources {
        all &= integer(aml, &alloc::format!("{resource}._STA"), host)? & 1 != 0;
    }
    Some(all)
}

/// One of a fan's performance states (`_FPS`, ACPI 6.5 11.3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanState {
    /// What `_FSL` is given for it.
    pub control: u64,
    /// The active level it goes with (`_ACx`'s x), or 0xFFFFFFFF: none.
    pub trip: u64,
    pub rpm: u64,
    /// Tenths of a decibel, and milliwatts.
    pub noise: u64,
    pub milliwatts: u64,
}

/// How a variable-speed fan is driven (fan-speed-1): `_FIF` and `_FPS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanSpeeds {
    /// `_FIF`'s fine grain control: `_FSL` takes a percent, 0..=100.
    pub fine_grain: bool,
    /// `_FIF`'s step size in percent (the specification's 1..=9; 1
    /// without `_FIF`): the percents `_FSL` is given are multiples of it.
    pub step: u64,
    /// `_FPS`'s states, slowest first (sorted: firmware lists them in
    /// any order).
    pub states: Vec<FanState>,
    /// `_FIF`'s low speed notification support (k243-sensors-1): the
    /// firmware notifies the fan (0x80) when it runs slower than it
    /// should - a blocked or worn fan.
    pub low_speed_notify: bool,
}

/// `_FPS`'s trip point field where a state goes with no active level.
pub const NO_TRIP: u64 = 0xFFFF_FFFF;

/// The active level (`_ACx`'s x) behind `demand` (`Action::FanSpeed`'s
/// rank among the levels listing `fan`, hottest first) - what `_FPS`'s
/// trip point field names (k243-sensors-1). None for no demand, or a
/// rank no level listing the fan has.
pub fn level_of(active: &[(u64, Vec<String>)], fan: &str, demand: Option<(usize, usize)>) -> Option<usize> {
    let (rank, _) = demand?;
    active.iter().enumerate().filter(|(_, (_, fans))| fans.iter().any(|f| f == fan)).map(|(x, _)| x).nth(rank)
}

impl FanSpeeds {
    /// `_FSL`'s argument for `demand` (`Action::FanSpeed`'s): rank r of n
    /// levels on, or None.
    ///   - Fine grain: None is 0 %; else 100 × (n − r) / n, rounded up to
    ///     a multiple of the step, at most 100 - one level: 100 %; three:
    ///     100, 67 (→ 68 with a step of 2), 34.
    ///   - States (S of them, slowest first): None is the slowest; else
    ///     state ⌈(n − r) × (S − 1) / n⌉ - the hottest level always the
    ///     fastest state, the coolest the slowest above the "off" one;
    ///     with fewer states than levels several levels share one. One
    ///     state only: that one, whatever the demand.
    pub fn level(&self, demand: Option<(usize, usize)>) -> u64 {
        self.control(self.speed(demand))
    }

    /// `speed`, but by `_FPS`'s trip point field where the firmware
    /// fills it in (k243-sensors-1; fan-speed-1 left the field read but
    /// unused): with active level `level` (`level_of`) on, the state
    /// that names it - the fastest of them, if several do - rather than
    /// the proportional guess. A level no state names, or a firmware
    /// that leaves every field at NO_TRIP, falls back to `speed`. With
    /// fine grain control the state's control is a percent (ACPI 6.5
    /// 11.3.3), and the speed is that percent, at most 100.
    pub fn speed_at(&self, demand: Option<(usize, usize)>, level: Option<usize>) -> Option<u64> {
        let fallback = self.speed(demand)?;
        let Some(x) = level else { return Some(fallback) };
        match self.states.iter().rposition(|s| s.trip == x as u64) {
            // Rounded up to _FIF's step, as `speed` rounds its percent:
            // the firmware takes only multiples of it.
            Some(i) if self.fine_grain => {
                // Both from the firmware, any u64: capped first, so the
                // multiply never overflows (at most 100 * 100).
                let step = self.step.clamp(1, 100);
                let control = self.states[i].control.min(100);
                Some((control.div_ceil(step) * step).min(100))
            }
            Some(i) => Some(i as u64),
            None => Some(fallback),
        }
    }

    /// How fast `demand` runs the fan, comparable across zones
    /// (fan-shared-1: two zones with different numbers of levels listing
    /// the same fan): None for no level on; else, with fine grain
    /// control, the percent `level` gives; with states, the index of the
    /// state (slowest 0). A higher one is never slower. A demand that
    /// is no rank (r ≥ n, which the policy never gives) is the slowest
    /// speed, on.
    pub fn speed(&self, demand: Option<(usize, usize)>) -> Option<u64> {
        let (r, n) = demand?;
        if r >= n {
            return Some(0);
        }
        if self.fine_grain {
            let percent = (100 * (n - r) as u64).div_ceil(n as u64);
            let step = self.step.clamp(1, 100);
            return Some((percent.div_ceil(step) * step).min(100));
        }
        let s = (self.states.len() as u64).saturating_sub(1);
        Some((((n - r) as u64) * s).div_ceil(n as u64).min(s))
    }

    /// `_FSL`'s argument for a `speed`: the percent itself (None 0 %),
    /// or that state's control (None the slowest).
    pub fn control(&self, speed: Option<u64>) -> u64 {
        if self.fine_grain {
            return speed.unwrap_or(0);
        }
        let Some(last) = self.states.len().checked_sub(1) else { return 0 };
        self.states[speed.map_or(0, |i| (i as usize).min(last))].control
    }

    /// The speed in RPM the state `_FSL` was given `control` for runs at,
    /// if it is one of `_FPS`'s.
    pub fn rpm(&self, control: u64) -> Option<u64> {
        self.states.iter().find(|s| s.control == control).map(|s| s.rpm)
    }
}

/// What the zones listing one fan want of it (fan-shared-1). Each
/// zone's policy keeps its own hysteresis and says only its changes
/// (`Action::Fan`, `Action::FanSpeed`); here they are put together: the
/// fan runs at the highest any zone asks for. A device in several
/// zones' `_ALx` lists is the OS's to arbitrate, and the only safe
/// answer is the most cooling: a zone cooled must not stop a fan
/// another still needs - driving the fan by each zone in turn left it
/// as the last zone read said, and a hot zone beside a cool one switched
/// it on and off at every look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Demands {
    /// Per zone, in the order they first spoke: (its path; what it wants
    /// - None off, Some(speed) on: 0 for an on/off fan, `FanSpeeds::speed`
    /// for a variable one; its temperature when it said so).
    zones: Vec<(String, Option<u64>, u64)>,
}

impl Demands {
    /// Zone `zone` (at `t`, tenths of a kelvin) now wants `want`.
    pub fn set(&mut self, zone: &str, want: Option<u64>, t: u64) {
        match self.zones.iter_mut().find(|(z, _, _)| z == zone) {
            Some(entry) => (entry.1, entry.2) = (want, t),
            None => self.zones.push((zone.into(), want, t)),
        }
    }

    /// What the fan is to do: the highest want (None below Some(0)), and
    /// the zone that set it with its temperature - `current` (the zone
    /// just read) where it is among those at the highest, so one zone
    /// alone is always named as before; else the first of them. None
    /// before any zone has spoken.
    pub fn result(&self, current: &str) -> Option<(Option<u64>, &str, u64)> {
        let highest = self.zones.iter().map(|(_, want, _)| *want).max()?;
        let at = |(zone, want, _): &&(String, Option<u64>, u64)| *want == highest && zone == current;
        let entry = self.zones.iter().find(at).or_else(|| self.zones.iter().find(|(_, want, _)| *want == highest))?;
        Some((highest, entry.0.as_str(), entry.2))
    }
}

/// How many reads in a row a zone's `_TMP` may fail before that is said
/// (fan-shared-2).
pub const STALE_READS: u32 = 3;

/// A zone's temperature gone stale (fan-shared-2): `_TMP` failing read
/// after read, after it had answered. What its policy last asked of its
/// fans stays in their `Demands` - a zone with no temperature is not
/// taken to be cool. Failing safe is cooling: a fan it held on stays on
/// (and, shared, runs as fast as that zone last asked), and nothing is
/// switched on its account either, since nothing new is known. That is
/// what thermal-1 did with one zone (nothing is done without a
/// temperature), and what Linux's thermal core does when a zone's
/// temperature cannot be read (the cooling devices left as they are).
/// Dropping the zone's demand instead would let a sensor that stopped
/// answering in a hot moment switch off the fan cooling it. Here only
/// the mark is kept, so that it is said once, and said again when the
/// zone answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Staleness {
    /// It has answered at least once: a zone that never did is said by
    /// thermal-1's own line ("its temperature cannot be read").
    answered: bool,
    /// Failed reads in a row.
    misses: u32,
    /// Said stale, not yet said back.
    stale: bool,
}

/// What a read changed (`Staleness::read`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stale {
    /// No temperature for this many reads in a row: its fans kept.
    Gone(u32),
    /// It answers again, after `Gone`.
    Back,
}

impl Staleness {
    /// One read of the zone's `_TMP`, `answered` or not: Some when that
    /// is to be said - the `STALE_READS`th failure in a row, once, or the
    /// first answer after it.
    pub fn read(&mut self, answered: bool) -> Option<Stale> {
        if answered {
            self.answered = true;
            self.misses = 0;
            return core::mem::take(&mut self.stale).then_some(Stale::Back);
        }
        if !self.answered {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        if self.misses == STALE_READS {
            self.stale = true;
            return Some(Stale::Gone(STALE_READS));
        }
        None
    }

    /// Whether it is stale now: said gone, not yet back.
    pub fn is_stale(&self) -> bool {
        self.stale
    }
}

/// The integers of package `object`, or None if it is no package, has
/// not exactly `count` items, or any of them is no integer: the fan
/// packages of revision 0 have fixed sizes, and one of another size is
/// a firmware this code does not understand.
fn integers(object: &Object, count: usize) -> Option<Vec<u64>> {
    let Object::Package(items) = object else { return None };
    if items.len() != count {
        return None;
    }
    items.iter().map(|item| if let Object::Integer(v) = item { Some(*v) } else { None }).collect()
}

/// Fan `device` as a variable-speed fan (fan-speed-1): None if it has no
/// `_FSL` method (switched on and off, as before); Some(Err(why)) if it
/// has one but what goes with it is missing or wrong - then also
/// switched on and off, and the reason logged.
pub fn read_fan_speeds(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Option<Result<FanSpeeds, String>> {
    if !matches!(aml.get(&alloc::format!("{device}._FSL")), Some(Object::Method(_))) {
        return None;
    }
    let present = |aml: &Interpreter, name: &str| aml.get(&alloc::format!("{device}.{name}")).is_some();
    // _FIF: Package { Revision, FineGrainControl, StepSize, LowSpeedNotificationSupport }.
    let (fine_grain, step, low_speed_notify) = if present(aml, "_FIF") {
        match aml.evaluate(&alloc::format!("{device}._FIF"), &[], host) {
            Ok(object) => match integers(&object, 4) {
                // Revision 0 is the only one there is (ACPI 6.5 11.3.1).
                Some(words) if words[0] != 0 => return Some(Err(alloc::format!("_FIF revision {} unknown", words[0]))),
                Some(words) => (words[1] != 0, words[2].clamp(1, 9), words[3] != 0),
                None => return Some(Err("_FIF is not a package of four integers".into())),
            },
            Err(error) => return Some(Err(alloc::format!("_FIF: {error:?}"))),
        }
    } else {
        (false, 1, false)
    };
    // _FPS: Package { Revision, Package { Control, TripPoint, Speed, NoiseLevel, Power }, ... }.
    let mut states = Vec::new();
    if present(aml, "_FPS") {
        let items = match aml.evaluate(&alloc::format!("{device}._FPS"), &[], host) {
            Ok(Object::Package(items)) => items,
            Ok(_) => return Some(Err("_FPS is not a package".into())),
            Err(error) => return Some(Err(alloc::format!("_FPS: {error:?}"))),
        };
        // The revision first: 0, the only one there is (ACPI 6.5
        // 11.3.3). Another, or none, and the states' layout is not known:
        // the fan is better switched on and off than given wrong levels.
        match items.first() {
            Some(Object::Integer(0)) => {}
            Some(Object::Integer(r)) => return Some(Err(alloc::format!("_FPS revision {r} unknown"))),
            _ => return Some(Err("_FPS has no revision".into())),
        }
        for item in &items[1..] {
            let Some(w) = integers(item, 5) else { return Some(Err("an _FPS state is not five integers".into())) };
            states.push(FanState { control: w[0], trip: w[1], rpm: w[2], noise: w[3], milliwatts: w[4] });
        }
        states.sort_by_key(|s| (s.rpm, s.control));
    }
    if !fine_grain && states.is_empty() {
        return Some(Err("_FSL without _FPS's states or _FIF's fine grain control".into()));
    }
    Some(Ok(FanSpeeds { fine_grain, step, states, low_speed_notify }))
}

/// Sets fan `device`'s speed: `_FSL (level)`.
pub fn set_fan_level(aml: &mut Interpreter, device: &str, level: u64, host: &mut dyn Host) -> Result<(), aml::Error> {
    aml.evaluate(&alloc::format!("{device}._FSL"), &[Object::Integer(level)], host).map(|_| ())
}

/// Fan `device`'s `_FST`: (the control it runs at, its speed in RPM -
/// None where it does not know, 0xFFFFFFFF), or None if it does not say.
pub fn fan_status(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Option<(u64, Option<u64>)> {
    if aml.get(&alloc::format!("{device}._FST")).is_none() {
        return None;
    }
    let object = aml.evaluate(&alloc::format!("{device}._FST"), &[], host).ok()?;
    let words = integers(&object, 3)?;
    Some((words[1], (words[2] != 0xFFFF_FFFF).then_some(words[2])))
}

/// What a fan's Notify 0x80 was last said for: `_FST`'s level and RPM
/// (None: no `_FST`), and when (in ticks).
pub type FanSaid = (Option<(u64, Option<u64>)>, u64);

/// Whether a fan's Notify 0x80 is worth a line (k243-sensors-1): the
/// first one, and after that a level other than the one last said, or
/// a speed more than a tenth away from it - and then not within `gap`
/// ticks of the last line. A firmware that notifies at every `_FSL`,
/// or at every small change in a fan's speed, would fill the log with
/// lines that say nothing new.
pub fn fan_notice_due(last: Option<FanSaid>, status: Option<(u64, Option<u64>)>, now: u64, gap: u64) -> bool {
    let Some((said, at)) = last else { return true };
    let changed = match (said, status) {
        (Some((level, rpm)), Some((now_level, now_rpm))) => {
            level != now_level
                || match (rpm, now_rpm) {
                    (Some(a), Some(b)) => u128::from(a.abs_diff(b)) * 10 > u128::from(a.max(1)),
                    (a, b) => a.is_some() != b.is_some(),
                }
        }
        (a, b) => a.is_some() != b.is_some(),
    };
    changed && now.saturating_sub(at) >= gap
}

/// What a fan's Notify 0x80 (its state changed; k243-sensors-1) is said
/// as, after `_FST` is read again (`status`, `fan_status`'s): the level
/// and speed it says it runs at - and, against what power set
/// (`level_set`, with `speeds` for a variable fan), a level other than
/// the one set, or a speed under its `_FPS` state's. That is what
/// `_FIF`'s low speed notification is for (a blocked or worn fan), and
/// the line says the firmware offers it. Nothing is set again: a
/// firmware that notifies from `_FSL` would otherwise loop, and a fan
/// that cannot turn is not helped by being asked again. None where the
/// fan has no `_FST` (nothing more to say than that it notified).
pub fn fan_notice(speeds: Option<&FanSpeeds>, level_set: Option<u64>, status: Option<(u64, Option<u64>)>) -> Option<String> {
    let (control, rpm) = status?;
    let unit = if speeds.is_some_and(|s| s.fine_grain) { " %" } else { "" };
    let mut line = match rpm {
        Some(rpm) => alloc::format!("level {control}{unit}, {rpm} RPM"),
        None => alloc::format!("level {control}{unit}, speed not said"),
    };
    if let (Some(speeds), Some(set)) = (speeds, level_set) {
        if control != set {
            line.push_str(&alloc::format!(" - not the level {set}{unit} set"));
        }
        if let (Some(rpm), Some(state)) = (rpm, speeds.rpm(set)) {
            if rpm < state {
                line.push_str(&alloc::format!(" - slower than its state's {state} RPM"));
                if speeds.low_speed_notify {
                    line.push_str(" (the firmware's low speed notification, _FIF)");
                }
            }
        }
    }
    Some(line)
}

/// Whether `device` can be powered on at all (`_PR0` or `_PS0`): a
/// variable-speed fan is put in D0 before its speed is set.
pub fn fan_powered(aml: &Interpreter, device: &str) -> bool {
    aml.get(&alloc::format!("{device}._PR0")).is_some() || aml.get(&alloc::format!("{device}._PS0")).is_some()
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    /// No machine: the fake tables have no regions.
    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    fn loaded(table: &[u8]) -> Interpreter {
        let mut aml = Interpreter::new();
        aml.load(table, &mut Nothing).expect("the fake SSDT loads");
        aml
    }

    // Made by tools/fake-ssdt.py (see testdata/README.md).
    const WARM: &[u8] = include_bytes!("../testdata/ssdt-thermal-warm.aml");
    const HOT: &[u8] = include_bytes!("../testdata/ssdt-thermal-critical.aml");
    const TRIPS: &[u8] = include_bytes!("../testdata/ssdt-thermal-trips.aml");
    const FAN_LEVELS: &[u8] = include_bytes!("../testdata/ssdt-fan-levels.aml");

    /// m7-power-1 (K17): thermal-test's boot 10's table through the real
    /// interpreter - a zone read every 60 s (`_TZP` 600) whose firmware
    /// (the lid's third `_LID`, standing for an EC query) warms it and
    /// notifies it; the Notify sorted to the zone, the zone read warmer,
    /// and the passive formula's first sample 94 % (3 x 2.0 K off 100).
    #[test]
    fn a_zone_that_notifies_is_read_at_once_and_slowed_by_its_formula() {
        let mut aml = loaded(include_bytes!("../testdata/ssdt-thermal-notify.aml"));
        let path = "\\_TZ_.TZ00";
        let zone = read(&mut aml, path, &mut Nothing);
        assert_eq!((zone.temperature, zone.passive, zone.critical), (Some(3232), Some(3332), Some(3732)));
        assert_eq!((zone.polling, zone.tc1, zone.tc2, zone.sample), (Some(600), Some(4), Some(3), Some(20)));
        assert_eq!(zone.period_text(), "read every 60 s (_TZP 600)");
        assert_eq!(zone.period(false, 100), 6000);
        assert_eq!(zone.period(true, 100), 200, "slowed: every _TSP");
        let lid = "\\_SB_.LID0";
        for _ in 0..2 {
            assert_eq!(crate::acpi_lid::open(&mut aml, lid, &mut Nothing), Some(true));
            assert!(aml.notified.is_empty());
        }
        assert_eq!(read(&mut aml, path, &mut Nothing).temperature, Some(3232), "not warmed before the third reading");
        assert_eq!(crate::acpi_lid::open(&mut aml, lid, &mut Nothing), Some(true));
        let zones = [String::from(path)];
        let watched = crate::acpi_notify::Watched { zones: &zones, ..Default::default() };
        let notices = crate::acpi_notify::sort(&mut aml.notified, &watched);
        assert_eq!(notices.zones, [0]);
        let warm = read(&mut aml, path, &mut Nothing);
        assert_eq!(warm.temperature, Some(3352));
        let mut passive = Passive::default();
        assert_eq!(passive.sample(0, 200, 3352, 3332, 4, 3), Some(94));
        assert_eq!(passive.sample(100, 200, 3352, 3332, 4, 3), None, "between samples");
        assert_eq!(passive.sample(200, 200, 3352, 3332, 4, 3), Some(88));
        // Only the third reading notifies.
        assert_eq!(crate::acpi_lid::open(&mut aml, lid, &mut Nothing), Some(true));
        assert!(aml.notified.is_empty());
    }

    /// sysinfo-thermal-1: what power answers Thermal with, from the
    /// fake SSDTs through the real interpreter - `_TMP` below freezing
    /// and `_HOT` read, encoded, decoded, and said as `sysinfo` says it.
    #[test]
    fn the_zones_are_told_as_sysinfo_shows_them() {
        let mut aml = loaded(TRIPS);
        let path = "\\_TZ_.TZ00";
        assert_eq!(zones(&aml), [path]);
        let zone = read(&mut aml, path, &mut Nothing);
        assert_eq!((zone.temperature, zone.critical, zone.hot, zone.passive), (Some(2682), Some(3732), Some(3682), Some(3332)));
        let bytes = encode_zones(core::slice::from_ref(&zone));
        assert_eq!(bytes.len(), 1 + 1 + path.len() + 16);
        assert_eq!(bytes[..2], [1, path.len() as u8]);
        assert_eq!(bytes[2 + path.len()..6 + path.len()], 2682u32.to_le_bytes());
        let told = decode_zones(&bytes).expect("decoded");
        assert_eq!(told.len(), 1);
        assert_eq!((told[0].path.as_str(), told[0].temperature, told[0].critical, told[0].hot, told[0].passive), (path, Some(2682), Some(3732), Some(3682), Some(3332)));
        assert_eq!(zones_lines(&told), ["  zone         \\_TZ_.TZ00 -5 °C; critical 100 °C, hot 95 °C, passive 60 °C"]);

        // The warm zone has no _HOT: left out of the line.
        let mut aml = loaded(WARM);
        let warm = read(&mut aml, path, &mut Nothing);
        let told = decode_zones(&encode_zones(&[warm, zone])).expect("decoded");
        assert_eq!(told[0].hot, None);
        assert_eq!(
            zones_lines(&told),
            ["  zone         \\_TZ_.TZ00 70 °C; critical 100 °C, passive 60 °C", "  zone         \\_TZ_.TZ00 -5 °C; critical 100 °C, hot 95 °C, passive 60 °C"]
        );
    }

    #[test]
    fn no_zone_and_unreadable_zones_are_said() {
        assert_eq!(encode_zones(&[]), [0]);
        assert_eq!(decode_zones(&[0]), Some(Vec::new()));
        assert_eq!(zones_lines(&[]), ["  zones        no ACPI thermal zone"]);
        // An EC that does not answer: no temperature, the trips still.
        let zone = Zone { path: "\\_TZ_.CPUZ".into(), critical: Some(3732), ..Zone::default() };
        let told = decode_zones(&encode_zones(core::slice::from_ref(&zone))).expect("decoded");
        assert_eq!(told, core::slice::from_ref(&zone));
        assert_eq!(zone_line(&zone), "\\_TZ_.CPUZ not readable (_TMP); critical 100 °C");
        assert_eq!(zone_line(&Zone { path: "Z".into(), temperature: Some(3432), ..Zone::default() }), "Z 70 °C");
        // The bytes exactly, as protocols' test of ThermalZones has them.
        let tz0 = Zone { path: "TZ0".into(), temperature: Some(3432), critical: Some(3732), ..Zone::default() };
        assert_eq!(encode_zones(&[tz0]), [1, 3, b'T', b'Z', b'0', 0x68, 0x0D, 0, 0, 0x94, 0x0E, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn whole_degrees_are_rounded_half_away_from_zero() {
        for (dk, c) in [(2732, 0), (3432, 70), (3436, 70), (3437, 71), (3441, 71), (2728, 0), (2727, -1), (2697, -4), (2698, -3), (2722, -1), (0, -273), (12_732, 1000)] {
            assert_eq!(whole_celsius(dk), c, "{dk} tenths of a kelvin");
        }
        assert_eq!(whole_celsius(u64::MAX), (i64::MAX - 2732 + 5) / 10, "no overflow");
    }

    #[test]
    fn what_is_not_one_answer_is_refused() {
        let zone = Zone { path: "\\_TZ_.TZ00".into(), temperature: Some(3000), ..Zone::default() };
        let good = encode_zones(&[zone]);
        assert!(decode_zones(&good).is_some());
        assert_eq!(decode_zones(&[]), None, "empty");
        assert_eq!(decode_zones(&good[..good.len() - 1]), None, "short");
        let mut long = good.clone();
        long.push(0);
        assert_eq!(decode_zones(&long), None, "a byte too many");
        let mut more = good.clone();
        more[0] = 2;
        assert_eq!(decode_zones(&more), None, "a count over what follows");
        // A count over the most, every zone it counts there all the same.
        let one = encode_zones(&[Zone { path: "Z".into(), ..Zone::default() }]);
        let mut over = alloc::vec![ZONES_TOLD_MAX as u8 + 1];
        for _ in 0..=ZONES_TOLD_MAX {
            over.extend_from_slice(&one[1..]);
        }
        assert_eq!(decode_zones(&over), None, "a count over the most");
        over[0] = ZONES_TOLD_MAX as u8;
        over.truncate(over.len() - (one.len() - 1));
        assert_eq!(decode_zones(&over).map(|z| z.len()), Some(ZONES_TOLD_MAX), "the most");
        let mut bad = good.clone();
        bad[2] = 0xFF;
        assert_eq!(decode_zones(&bad), None, "a path not UTF-8");
        // Too many zones: the first ZONES_TOLD_MAX told; too long a path
        // cut at 255 bytes; a value at or over NOT_GIVEN told as not given.
        let many: Vec<Zone> = (0..ZONES_TOLD_MAX + 3).map(|n| Zone { path: alloc::format!("Z{n}"), ..Zone::default() }).collect();
        let told = decode_zones(&encode_zones(&many)).expect("decoded");
        assert_eq!(told.len(), ZONES_TOLD_MAX);
        assert_eq!(told[ZONES_TOLD_MAX - 1].path, alloc::format!("Z{}", ZONES_TOLD_MAX - 1));
        let long = Zone { path: "A".repeat(300), temperature: Some(u64::from(NOT_GIVEN)), critical: Some(1 << 40), hot: Some(u64::from(NOT_GIVEN) - 1), ..Zone::default() };
        let told = decode_zones(&encode_zones(&[long])).expect("decoded");
        assert_eq!(told[0].path.len(), 255);
        assert_eq!((told[0].temperature, told[0].critical, told[0].hot), (None, None, Some(u64::from(NOT_GIVEN) - 1)));
    }

    #[test]
    fn a_zone_is_found_and_read() {
        let mut aml = loaded(WARM);
        assert_eq!(zones(&aml), ["\\_TZ_.TZ00"]);
        let zone = read(&mut aml, "\\_TZ_.TZ00", &mut Nothing);
        assert_eq!(zone.temperature, Some(3432)); // 70.0 °C
        assert_eq!(zone.critical, Some(3732));
        assert_eq!(zone.passive, Some(3332));
        assert_eq!(zone.hot, None);
        assert_eq!(zone.active, [(3132, std::vec![String::from("\\_SB_.FAN0")])]);
        assert_eq!(celsius(3432), "70.0");
        assert_eq!(celsius(2700), "-3.2");
    }

    #[test]
    fn the_fan_is_switched_through_its_power_resource() {
        let mut aml = loaded(WARM);
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(false));
        let holders = &mut PowerHolders::default();
        assert_eq!(set_fan(&mut aml, "\\_SB_.FAN0", true, holders, &mut Nothing).as_deref(), Ok("\\_SB_.PFAN._ON_"));
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(true));
        set_fan(&mut aml, "\\_SB_.FAN0", false, holders, &mut Nothing).unwrap();
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(false));
    }

    #[test]
    fn the_policy_cools_slows_and_switches_off() {
        let fan = String::from("\\_SB_.FAN0");
        let mut zone = Zone { path: "z".into(), temperature: Some(2932), critical: Some(3732), hot: None, passive: Some(3332), active: std::vec![(3132, std::vec![fan.clone()])], ..Default::default() };
        let mut p = Policy::default();
        // 20 °C: the fan said off (the first reading says each device).
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), false)]);
        zone.temperature = Some(3132); // 40 °C: the fan's trip
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), true)]);
        zone.temperature = Some(3120); // under it, inside the hysteresis
        assert!(p.step(&zone).is_empty());
        zone.temperature = Some(3432); // 70 °C: passive too
        assert_eq!(p.step(&zone), [Action::Slow(true)]);
        zone.temperature = Some(3320); // under _PSV, inside the hysteresis
        assert!(p.step(&zone).is_empty());
        zone.temperature = Some(3300);
        assert_eq!(p.step(&zone), [Action::Slow(false)]);
        zone.temperature = Some(3100);
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), false)]);
        zone.temperature = Some(3740); // over _CRT
        assert_eq!(p.step(&zone), [Action::SwitchOff]);
        assert_eq!(p.step(&zone), [Action::Slow(true), Action::Fan(fan.clone(), true)], "switching off once; then cooling while it goes");
        zone.temperature = None;
        assert!(p.step(&zone).is_empty());
    }

    #[test]
    fn a_zone_is_read_as_often_as_its_tzp_says_within_bounds() {
        let tps = 100;
        let mut zone = Zone::default();
        assert_eq!(zone.period(false, tps), 200, "no _TZP: every 2 s, as before");
        assert_eq!(zone.period_text(), "read every 2 s (no _TZP)");
        zone.polling = Some(0);
        assert_eq!(zone.period(false, tps), 3000, "notified: still every 30 s");
        assert_eq!(zone.period_text(), "notified (_TZP 0), read every 30 s all the same");
        zone.polling = Some(100);
        assert_eq!(zone.period(false, tps), 1000, "_TZP 100: 10 s");
        zone.polling = Some(3);
        assert_eq!(zone.period(false, tps), 100, "0.3 s: at most once a second");
        zone.polling = Some(9000);
        assert_eq!(zone.period(false, tps), 6000, "15 minutes: at least once a minute");
        zone.polling = Some(u64::MAX);
        assert_eq!(zone.period(false, tps), 6000, "no overflow");
        assert_eq!(zone.period_text(), "read every 60 s (_TZP 18446744073709551615, bounded to 1-60 s)");
        zone.polling = Some(100);
        assert_eq!(zone.period_text(), "read every 10 s (_TZP 100)");
        // What is said is what is read, tenths and all (the review: a
        // _TZP of 15 was said as 1 s and read every 1.5 s).
        zone.polling = Some(15);
        assert_eq!(zone.period(false, tps), 150);
        assert_eq!(zone.period_text(), "read every 1.5 s (_TZP 15)");
        zone.polling = Some(3);
        assert_eq!(zone.period(false, tps), 100);
        assert_eq!(zone.period_text(), "read every 1 s (_TZP 3, bounded to 1-60 s)");
        zone.polling = Some(100);
        // Passive cooling on, with the formula's constants: _TSP's period.
        zone.sample = Some(50);
        assert_eq!(zone.period(false, tps), 1000, "not slowed: _TSP does not count");
        assert_eq!(zone.period(true, tps), 1000, "no _TC1/_TC2: no formula to sample");
        zone.tc1 = Some(4);
        zone.tc2 = Some(3);
        assert_eq!(zone.period(true, tps), 500, "slowed: every _TSP (5 s)");
        zone.sample = Some(0);
        assert_eq!(zone.period(true, tps), 1000, "_TSP 0: the zone's own period");
    }

    #[test]
    fn the_passive_formula_moves_the_cap_by_its_two_terms() {
        // Worked by hand (ACPI 11.1.5.1): _TC1 4, _TC2 3, _PSV 90.0 °C
        // (3632). Temperatures in tenths of a kelvin give ΔP in tenths of
        // a percent.
        let (tc1, tc2, psv) = (4, 3, 3632);
        let mut p = Passive::default();
        assert_eq!(p.percent(), 100);
        // 92.0 °C, the first sample: only _TC2's term, 3 × 20 = 60 (6 %).
        assert_eq!(p.step(3652, psv, tc1, tc2), 94);
        // 93.0 °C: 4 × 10 + 3 × 30 = 130 (13 %): 94.0 - 13.0 = 81.0.
        assert_eq!(p.step(3662, psv, tc1, tc2), 81);
        // 92.5 °C, cooling: 4 × −5 + 3 × 25 = 55 (5.5 %): 75.5 -> 75.
        assert_eq!(p.step(3657, psv, tc1, tc2), 75);
        // 88.0 °C, under _PSV and falling: 4 × −45 + 3 × −20 = −240:
        // +24.0 %, 99.5 -> 99.
        assert_eq!(p.step(3612, psv, tc1, tc2), 99);
        // Still 88.0 °C: 3 × −20 = −60, 105.5 - bounded to 100.
        assert_eq!(p.step(3612, psv, tc1, tc2), 100);
        // Far over: bounded below at the floor, never 0.
        assert_eq!(p.step(4500, psv, tc1, tc2), PASSIVE_FLOOR);
        assert_eq!(p.step(u64::MAX / 4, psv, u64::MAX, u64::MAX), PASSIVE_FLOOR, "no overflow");
    }

    #[test]
    fn the_passive_formula_is_sampled_only_every_tsp() {
        // The review of thermal-notify-1: a zone read every second (_TZP
        // 10) with a _TSP of 10 s stepped the formula at every read -
        // _TC2's term counted ten times over. Now: one sample per _TSP.
        let tps = 100;
        let (tc1, tc2, psv) = (4, 3, 3632);
        let zone = Zone { polling: Some(10), sample: Some(100), tc1: Some(tc1), tc2: Some(tc2), ..Zone::default() };
        let every = zone.sample_ticks(tps).unwrap();
        assert_eq!(every, 1000);
        assert_eq!(zone.period(true, tps), 100, "read every second all the same");
        let mut p = Passive::default();
        let mut samples = 0;
        // 92.0 °C, read every second for 30 s: three samples (0, 10, 20 s).
        for second in 0..30u64 {
            if p.sample(second * tps, every, 3652, psv, tc1, tc2).is_some() {
                samples += 1;
            }
        }
        assert_eq!(samples, 3);
        // Each sample at 2.0 °C over _PSV took 6 %: 100 - 18 = 82.
        assert_eq!(p.percent(), 82);
        // A Notify's read between samples (at 25.3 s, hotter) moves nothing.
        assert_eq!(p.sample(2530, every, 3700, psv, tc1, tc2), None);
        assert_eq!(p.percent(), 82);
        // At 30 s the next sample: Tn-1 is the 20 s sample's 92.0 °C, not
        // the Notify's read: 4 × 10 + 3 × 30 = 130 -> 82 - 13 = 69.
        assert_eq!(p.sample(3000, every, 3662, psv, tc1, tc2), Some(69));
        // Without _TSP (or its constants) there is no sample period.
        assert_eq!(Zone { sample: Some(0), ..zone.clone() }.sample_ticks(tps), None);
        assert_eq!(Zone { tc2: None, ..zone }.sample_ticks(tps), None);
    }

    #[test]
    fn a_critical_zone_reads_over_its_trip() {
        let mut aml = loaded(HOT);
        let zone = read(&mut aml, "\\_TZ_.TZ00", &mut Nothing);
        assert!(zone.temperature.unwrap() >= zone.critical.unwrap());
        assert_eq!(Policy::default().step(&zone), [Action::SwitchOff]);
    }

    fn state(control: u64, trip: u64, rpm: u64) -> FanState {
        FanState { control, trip, rpm, noise: 0, milliwatts: 0 }
    }

    #[test]
    fn fps_trip_points_choose_the_state_of_the_level_on() {
        // k243-sensors-1: _AC0 names the fastest state, _AC1 the one
        // above the slowest; the 2400 RPM state names no level. Two
        // levels list the fan, so the proportional guess for _AC1 (rank
        // 1 of 2) is state 2 (2400 RPM): the trip field gives state 1.
        let speeds = FanSpeeds { fine_grain: false, step: 1, states: alloc::vec![state(0, NO_TRIP, 0), state(1, 1, 1200), state(2, NO_TRIP, 2400), state(3, 0, 4800)], low_speed_notify: false };
        let fan = String::from("\\_SB_.FAN1");
        let other = String::from("\\_SB_.FAN9");
        let active = alloc::vec![(3330, alloc::vec![fan.clone()]), (3230, alloc::vec![other.clone()]), (3180, alloc::vec![other.clone(), fan.clone()])];
        // The levels listing FAN1 are _AC0 and _AC2: rank 1 is _AC2.
        assert_eq!(level_of(&active, &fan, Some((0, 2))), Some(0));
        assert_eq!(level_of(&active, &fan, Some((1, 2))), Some(2));
        assert_eq!(level_of(&active, &fan, Some((2, 2))), None, "no such rank");
        assert_eq!(level_of(&active, &fan, None), None);
        assert_eq!(level_of(&active, &other, Some((0, 2))), Some(1));
        assert_eq!(speeds.speed(Some((1, 2))), Some(2), "the proportional guess");
        assert_eq!(speeds.speed_at(Some((1, 2)), Some(1)), Some(1), "_AC1 named by state 1");
        assert_eq!(speeds.speed_at(Some((0, 2)), Some(0)), Some(3), "_AC0 named by the fastest");
        assert_eq!(speeds.speed_at(Some((1, 2)), Some(2)), Some(2), "a level no state names: the guess");
        assert_eq!(speeds.speed_at(Some((1, 2)), None), Some(2), "no level known: the guess");
        assert_eq!(speeds.speed_at(None, Some(0)), None, "nothing on is nothing on, whatever the level");
        assert_eq!(speeds.control(speeds.speed_at(Some((1, 2)), Some(1))), 1);
        // Two states naming one level: the faster.
        let twice = FanSpeeds { states: alloc::vec![state(0, NO_TRIP, 0), state(5, 0, 2000), state(6, 0, 3000), state(7, NO_TRIP, 4000)], ..speeds.clone() };
        assert_eq!(twice.speed_at(Some((0, 1)), Some(0)), Some(2));
        // Every field NO_TRIP (QEMU's tables, most laptops): as before.
        let none = FanSpeeds { states: alloc::vec![state(0, NO_TRIP, 0), state(1, NO_TRIP, 1200), state(2, NO_TRIP, 2400)], ..speeds.clone() };
        for n in 1..=3 {
            for r in 0..=n {
                for x in 0..4 {
                    assert_eq!(none.speed_at(Some((r, n)), Some(x)), none.speed(Some((r, n))));
                }
            }
        }
        // Fine grain: the state's control is a percent, at most 100.
        let fine = FanSpeeds { fine_grain: true, step: 5, states: alloc::vec![state(40, 1, 1000), state(250, 0, 5000)], low_speed_notify: false };
        assert_eq!(fine.speed_at(Some((1, 2)), Some(1)), Some(40));
        let odd = FanSpeeds { states: alloc::vec![state(42, 1, 1000), state(97, 0, 5000)], ..fine.clone() };
        assert_eq!(odd.speed_at(Some((1, 2)), Some(1)), Some(45), "42 % up to the step of 5");
        assert_eq!(odd.speed_at(Some((0, 2)), Some(0)), Some(100), "97 % up to 100, never past it");
        assert_eq!(fine.speed_at(Some((0, 2)), Some(0)), Some(100), "250 % is 100 %");
        assert_eq!(fine.speed_at(Some((1, 2)), Some(7)), Some(50), "not named: 100 x 1/2 to the step");
        // Any u64 from the firmware: no overflow, never past 100 (k243-sensors-1's re-review).
        let huge = FanSpeeds { step: u64::MAX, states: alloc::vec![state(u64::MAX, 1, 1000), state(3, 0, 5000)], ..fine.clone() };
        assert_eq!(huge.speed_at(Some((1, 2)), Some(1)), Some(100), "a control and a step of u64::MAX: 100 %");
        assert_eq!(huge.speed_at(Some((0, 2)), Some(0)), Some(100), "3 % to a step capped at 100");
        assert_eq!(huge.speed(Some((1, 2))), Some(100), "speed caps the step too");
    }

    #[test]
    fn the_fans_go_with_the_zones_to_sysinfo() {
        let zone = Zone { path: "\\_TZ_.TZ00".into(), temperature: Some(3232), critical: Some(3732), ..Zone::default() };
        let fans = alloc::vec![
            FanTold { path: "\\_SB_.FAN1".into(), on: Some(true), variable: true, fine_grain: false, level: Some(1), rpm: Some(1150) },
            FanTold { path: "\\_SB_.FAN0".into(), on: Some(false), ..FanTold::default() },
            FanTold { path: "\\_SB_.FAN2".into(), on: Some(true), variable: true, fine_grain: true, level: Some(70), rpm: None },
            FanTold { path: "\\_SB_.FAN3".into(), on: None, variable: true, ..FanTold::default() },
            FanTold { path: "\\_SB_.FAN4".into(), on: Some(true), ..FanTold::default() },
            FanTold { path: "\\_SB_.FAN5".into(), on: Some(false), variable: true, level: Some(0), rpm: Some(0), ..FanTold::default() },
            // A variable fan whose level _FST did not give: its speed only.
            FanTold { path: "\\_SB_.FAN6".into(), on: Some(true), variable: true, level: None, rpm: Some(900), ..FanTold::default() },
        ];
        let bytes = encode_thermal(core::slice::from_ref(&zone), &fans);
        assert_eq!(&bytes[..encode_zones(core::slice::from_ref(&zone)).len()], &encode_zones(core::slice::from_ref(&zone))[..], "the zones first, as before");
        let (zones, told) = decode_thermal(&bytes).expect("decoded");
        assert_eq!(zones.len(), 1);
        assert_eq!(told, fans);
        assert_eq!(decode_zones(&bytes).map(|z| z.len()), Some(1), "decode_zones reads past the fans");
        assert_eq!(
            thermal_lines(&zones, &told),
            [
                "  zone         \\_TZ_.TZ00 50 °C; critical 100 °C",
                "  fan          \\_SB_.FAN1 on, level 1 (1150 RPM)",
                "  fan          \\_SB_.FAN0 off",
                "  fan          \\_SB_.FAN2 on, 70 %",
                "  fan          \\_SB_.FAN3 as the firmware left it",
                "  fan          \\_SB_.FAN4 on",
                "  fan          \\_SB_.FAN5 off",
                "  fan          \\_SB_.FAN6 on (900 RPM)",
            ]
        );
        // No fan: the bytes of before, and no fan line.
        assert_eq!(encode_thermal(core::slice::from_ref(&zone), &[]), encode_zones(core::slice::from_ref(&zone)));
        assert_eq!(decode_thermal(&encode_zones(&[])), Some((Vec::new(), Vec::new())));
        assert_eq!(thermal_lines(&[], &[]), ["  zones        no ACPI thermal zone"]);
    }

    #[test]
    fn fans_that_are_not_one_answer_are_refused() {
        let fan = FanTold { path: "\\_SB_.FAN1".into(), on: Some(true), variable: true, level: Some(2), rpm: Some(4750), ..FanTold::default() };
        let good = encode_thermal(&[], core::slice::from_ref(&fan));
        assert!(decode_thermal(&good).is_some());
        assert_eq!(decode_thermal(&good[..good.len() - 1]), None, "short");
        let mut long = good.clone();
        long.push(0);
        assert_eq!(decode_thermal(&long), None, "a byte too many");
        let mut zero = encode_zones(&[]);
        zero.push(0);
        assert_eq!(decode_thermal(&zero), None, "a fan count of 0");
        let mut flags = good.clone();
        let at = 2 + 1 + fan.path.len();
        flags[at] = 0x10;
        assert_eq!(decode_thermal(&flags), None, "a flag not known");
        flags[at] = 0x02;
        assert_eq!(decode_thermal(&flags), None, "on but not driven");
        let mut path = good.clone();
        path[3] = 0xFF;
        assert_eq!(decode_thermal(&path), None, "a path not UTF-8");
        // Too many: the first FANS_TOLD_MAX told; a count over it refused.
        let many: Vec<FanTold> = (0..FANS_TOLD_MAX + 2).map(|n| FanTold { path: alloc::format!("F{n}"), ..FanTold::default() }).collect();
        let bytes = encode_thermal(&[], &many);
        assert_eq!(decode_thermal(&bytes).map(|(_, f)| f.len()), Some(FANS_TOLD_MAX));
        let mut over = bytes.clone();
        over[1] = FANS_TOLD_MAX as u8 + 1;
        over.extend_from_slice(&encode_thermal(&[], &many[..1])[2..]);
        assert_eq!(decode_thermal(&over), None, "a fan count over the most");
        // The longest answer fits a message.
        let zones: Vec<Zone> = (0..ZONES_TOLD_MAX).map(|_| Zone { path: "Z".repeat(300), ..Zone::default() }).collect();
        let fans: Vec<FanTold> = (0..FANS_TOLD_MAX).map(|_| FanTold { path: "F".repeat(300), ..FanTold::default() }).collect();
        let longest = encode_thermal(&zones, &fans);
        assert_eq!(longest.len(), 12946);
        assert!(longest.len() + 64 < 16 << 10);
        // A level or speed over u32 told as not known.
        let big = FanTold { level: Some(1 << 40), rpm: Some(u64::from(NOT_GIVEN)), ..fan };
        let (_, told) = decode_thermal(&encode_thermal(&[], &[big])).unwrap();
        assert_eq!((told[0].level, told[0].rpm), (None, None));
    }

    #[test]
    fn a_fans_notices_are_said_when_they_say_something_new() {
        let gap = 500;
        assert!(fan_notice_due(None, Some((1, Some(1150))), 0, gap), "the first");
        assert!(fan_notice_due(None, None, 0, gap), "the first, even with no _FST");
        let said = Some((Some((1, Some(1150))), 1000));
        assert!(!fan_notice_due(said, Some((1, Some(1150))), 9000, gap), "the same again");
        assert!(!fan_notice_due(said, Some((1, Some(1200))), 9000, gap), "4 % faster: not news");
        assert!(!fan_notice_due(said, Some((1, Some(1265))), 9000, gap), "exactly a tenth: not news");
        assert!(fan_notice_due(said, Some((1, Some(1266))), 9000, gap), "over a tenth faster");
        assert!(fan_notice_due(said, Some((1, Some(1000))), 9000, gap), "over a tenth slower");
        assert!(fan_notice_due(said, Some((3, Some(1150))), 9000, gap), "another level");
        assert!(fan_notice_due(said, Some((1, None)), 9000, gap), "the speed no longer said");
        assert!(fan_notice_due(said, None, 9000, gap), "_FST gone");
        assert!(!fan_notice_due(said, Some((3, Some(4750))), 1499, gap), "news, but too soon after the last");
        assert!(fan_notice_due(said, Some((3, Some(4750))), 1500, gap), "news, the gap past");
        assert!(!fan_notice_due(Some((None, 0)), None, 9000, gap), "no _FST again");
        assert!(fan_notice_due(Some((Some((0, Some(0))), 0)), Some((0, Some(1))), 9000, gap), "from stopped to turning");
        assert!(fan_notice_due(Some((Some((0, Some(u64::MAX))), 0)), Some((0, Some(0))), 9000, gap), "an RPM of u64::MAX: no overflow");
        assert!(!fan_notice_due(Some((Some((0, Some(u64::MAX))), 0)), Some((0, Some(u64::MAX - 1))), 9000, gap), "nor a change of one");
    }

    #[test]
    fn a_fans_notice_says_what_fst_says_against_what_was_set() {
        let speeds = FanSpeeds { fine_grain: false, step: 1, states: alloc::vec![state(0, NO_TRIP, 0), state(1, 1, 1200), state(3, 0, 4800)], low_speed_notify: true };
        assert_eq!(fan_notice(Some(&speeds), Some(1), Some((1, Some(1200)))).as_deref(), Some("level 1, 1200 RPM"));
        assert_eq!(fan_notice(Some(&speeds), Some(1), Some((1, Some(1300)))).as_deref(), Some("level 1, 1300 RPM"), "faster is no complaint");
        assert_eq!(
            fan_notice(Some(&speeds), Some(1), Some((1, Some(600)))).as_deref(),
            Some("level 1, 600 RPM - slower than its state's 1200 RPM (the firmware's low speed notification, _FIF)")
        );
        let quiet = FanSpeeds { low_speed_notify: false, ..speeds.clone() };
        assert_eq!(fan_notice(Some(&quiet), Some(1), Some((1, Some(600)))).as_deref(), Some("level 1, 600 RPM - slower than its state's 1200 RPM"));
        assert_eq!(fan_notice(Some(&speeds), Some(3), Some((1, Some(1200)))).as_deref(), Some("level 1, 1200 RPM - not the level 3 set - slower than its state's 4800 RPM (the firmware's low speed notification, _FIF)"));
        assert_eq!(fan_notice(Some(&speeds), Some(1), Some((1, None))).as_deref(), Some("level 1, speed not said"));
        assert_eq!(fan_notice(Some(&speeds), None, Some((0, Some(0)))).as_deref(), Some("level 0, 0 RPM"), "nothing set yet: nothing to compare");
        let fine = FanSpeeds { fine_grain: true, step: 5, states: Vec::new(), low_speed_notify: false };
        assert_eq!(fan_notice(Some(&fine), Some(70), Some((60, Some(2000)))).as_deref(), Some("level 60 %, 2000 RPM - not the level 70 % set"));
        assert_eq!(fan_notice(None, None, Some((0, Some(900)))).as_deref(), Some("level 0, 900 RPM"), "an on/off fan with _FST");
        assert_eq!(fan_notice(Some(&speeds), Some(1), None), None, "no _FST");
    }

    #[test]
    fn the_boots_fan_with_levels_is_driven_by_its_trip_points() {
        // k243-sensors-1: thermal-test's boot 11 table, through the real
        // interpreter, as power drives it: the zone at 50 °C, _AC1 on;
        // FAN1's _FPS names _AC1 at 1200 RPM; _FSL notifies; _FST says
        // 1150 RPM; the D-state through _PS0.
        let mut aml = loaded(FAN_LEVELS);
        assert_eq!(zones(&aml), ["\\_TZ_.TZ00"]);
        let zone = read(&mut aml, "\\_TZ_.TZ00", &mut Nothing);
        let fan = String::from("\\_SB_.FAN1");
        assert_eq!(zone.active, [(3332, alloc::vec![fan.clone()]), (3182, alloc::vec![fan.clone()])]);
        let speeds = read_fan_speeds(&mut aml, &fan, &mut Nothing).unwrap().unwrap();
        assert!(speeds.low_speed_notify);
        assert_eq!(speeds.states.iter().map(|s| (s.control, s.trip, s.rpm)).collect::<Vec<_>>(), [(0, NO_TRIP, 0), (1, 1, 1200), (2, NO_TRIP, 2400), (3, 0, 4800)]);
        assert!(fan_powered(&aml, &fan));
        let mut policy = Policy { variable: alloc::vec![fan.clone()], ..Policy::default() };
        let actions = policy.step(&zone);
        assert_eq!(actions, [Action::FanSpeed(fan.clone(), Some((1, 2)))]);
        let want = speeds.speed_at(Some((1, 2)), level_of(&zone.active, &fan, Some((1, 2))));
        assert_eq!(speeds.control(want), 1, "the state naming _AC1, not the guess (2)");
        set_fan_level(&mut aml, &fan, 1, &mut Nothing).unwrap();
        assert_eq!(aml.notified.iter().map(|(p, v)| (crate::acpi_notify::same_path(p, &fan), *v)).collect::<Vec<_>>(), [(true, 0x80)]);
        assert_eq!(fan_status(&mut aml, &fan, &mut Nothing), Some((1, Some(1150))));
        assert_eq!(
            fan_notice(Some(&speeds), Some(1), Some((1, Some(1150)))).as_deref(),
            Some("level 1, 1150 RPM - slower than its state's 1200 RPM (the firmware's low speed notification, _FIF)")
        );
        set_fan_level(&mut aml, &fan, 3, &mut Nothing).unwrap();
        assert_eq!(fan_status(&mut aml, &fan, &mut Nothing), Some((3, Some(4750))));
        set_fan_level(&mut aml, &fan, 0, &mut Nothing).unwrap();
        assert_eq!(fan_status(&mut aml, &fan, &mut Nothing), Some((0, Some(0))));
    }
}
