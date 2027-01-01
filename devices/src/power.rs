//! Power profiles (K246) and each program's share of the power (K247):
//! the rules, with no machine in them - tested on the host. The shell's
//! `profile` applies a profile; `top` shows the shares.
//!
//! A profile is three things:
//!   - **the CPU's speed policy** - the kernel's side (ENERGY_INFO):
//!     where the CPU chooses its own speed (Intel's HWP), its
//!     energy/performance preference; where the CPU has a table of
//!     speeds instead (ACPI's `_PSS`), K157's policy will read the same
//!     profile; under QEMU and KVM there is neither, and it says so;
//!   - **the screen's blank time** - the display's (K244's Blank);
//!   - **devices' idle choices**: the disks' (device-idle-1, K83) -
//!     how long a wake an NVMe drive's idle states may take (APST,
//!     `disk_wake_us`) and how a SATA link sleeps (`disk_link`, Linux's
//!     policy names) - written as the very option words the two drivers
//!     read from the kernel's command line (`disk_options`), so the
//!     profile's choice and a hand-written one are one thing. A
//!     running driver hears a change (device-idle-2): `power` sends the
//!     profile in force as one byte (`Profile::to_byte`) on
//!     `power.profile`, and init - which holds the disk drivers'
//!     channels - turns it back into a profile (`from_byte`) and sends
//!     the drivers `options ` followed by `disk_options()`, the message
//!     they read at their start. `device_idle_seconds` is the time for
//!     the idle states with a timer of their own: since m7-power-1
//!     (K246) a spinning SATA disk's standby (`ahci.standby=`, for the
//!     disks that are not the system's); a network card's power save
//!     has none yet. APST and link power management choose their own
//!     times, in milliseconds, from the drive's latencies.
//!
//! **On battery** (`profile auto`): the saver on battery, balanced on
//! mains - `automatic`. TheTaaJ does not read a battery yet (K17:
//! ACPI's `_BST` on the control-method battery, PNP0C0A), and QEMU has
//! no battery device to read (its `-device help` lists none; the ACPI
//! battery series was never merged): until then `auto` is balanced,
//! and says why.

/// A power profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: &'static str,
    /// abi::energy::PROFILE_*.
    pub number: u64,
    /// The screen goes off after this many idle minutes.
    pub blank_minutes: u8,
    /// Devices' idle time before their low-power state, in seconds.
    pub device_idle_seconds: u32,
    /// The longest wake an NVMe drive's idle states may take (APST), in
    /// microseconds; 0 for APST off (device-idle-1).
    pub disk_wake_us: u32,
    /// How a SATA link sleeps when idle, by Linux's policy names:
    /// `min_power` (slumber first), `med_power_with_dipm` (partial
    /// first), `max_performance` (never) (device-idle-1).
    pub disk_link: &'static str,
    /// USB selective suspend (device-idle-3): how long a device nobody
    /// drives stays idle before it is suspended, in ms; 0: none is
    /// suspended (devices::usb_power::Policy::for_profile).
    pub usb_idle_ms: u32,
    pub about: &'static str,
}

pub const PROFILES: [Profile; 3] = [
    // The disks (device-idle-1): balanced is what the drivers did before
    // any profile - Linux's defaults (100 ms, med_power_with_dipm); the
    // saver lets the drive sleep deeper (250 ms: room for a deepest state
    // that wakes slower than Linux's 100 ms allows) and the link go to
    // slumber; the
    // performance profile keeps only the quick idle states (5 ms: a
    // typical SSD's PS3, not its PS4) and the link awake. USB (device-
    // idle-3): balanced is usb-suspend-1's 2 s (Linux's default), the
    // saver 1 s, performance suspends nothing new - only devices nobody
    // drives are ever suspended (usb_power's step 1), so this costs no
    // device in use anything.
    Profile { name: "saver", number: 0, blank_minutes: 2, device_idle_seconds: 30, disk_wake_us: 250_000, disk_link: "min_power", usb_idle_ms: 1000, about: "the CPU kept slow, the screen off after 2 minutes" },
    Profile { name: "balanced", number: 1, blank_minutes: 10, device_idle_seconds: 120, disk_wake_us: 100_000, disk_link: "med_power_with_dipm", usb_idle_ms: 2000, about: "the CPU's own choice, the screen off after 10 minutes" },
    Profile { name: "performance", number: 2, blank_minutes: 30, device_idle_seconds: 600, disk_wake_us: 5_000, disk_link: "max_performance", usb_idle_ms: 0, about: "the CPU kept fast, the screen off after 30 minutes" },
];

/// `profile auto` (thermal-1, battery-1): not a profile but "follow
/// the power source" - the kernel holds the saver on battery, balanced
/// on mains or when it is not known (`automatic`'s rule, now applied
/// whenever the `power` service reads the source change).
pub static AUTO: Profile = Profile { number: abi::energy::PROFILE_AUTO, ..PROFILES[1] };

impl Profile {
    /// The disks' choice as the drivers' own option words (device-idle-1):
    /// `nvme.apst=` (nvme::apst_option) and `ahci.lpm=` (ahci::lpm::option)
    /// - what a profile would hand the drivers, and what a hand on the
    /// kernel's command line can give them today.
    /// And (K246, m7-power-1) `ahci.standby=`: `device_idle_seconds`, the
    /// standby timer of the spinning disks that are not the system's.
    pub fn disk_options(&self) -> alloc::string::String {
        alloc::format!("nvme.apst={} ahci.lpm={} ahci.standby={}", self.disk_wake_us, self.disk_link, self.device_idle_seconds)
    }
}

impl Profile {
    /// The byte `power` sends on `power.profile` (device-idle-2): the
    /// profile's number (abi::energy::PROFILE_SAVER, _BALANCED,
    /// _PERFORMANCE: 0, 1, 2). Never `PROFILE_AUTO`: auto is not a
    /// profile, and what it holds is one of the three - `AUTO` itself,
    /// whose entries are balanced's, is sent as balanced.
    pub fn to_byte(&self) -> u8 {
        by_number(self.number).map_or(abi::energy::PROFILE_BALANCED, |p| p.number) as u8
    }

    /// The profile a `power.profile` message names: exactly one byte,
    /// one of the three numbers; anything else is no profile (None), so
    /// a reader drops it rather than guessing.
    pub fn from_byte(message: &[u8]) -> Option<&'static Profile> {
        match message {
            &[byte] => by_number(u64::from(byte)),
            _ => None,
        }
    }
}

/// The words init hands a disk driver (device-idle-init-1): the profile
/// `profile` names (a `power.profile` byte; None before power said one)
/// first, then the kernel's command line - the last word counts, so a
/// hand-written `nvme.apst=off` still wins over the profile's choice.
pub fn with_disk_words(profile: Option<u8>, line: &str) -> alloc::string::String {
    match profile.and_then(|byte| Profile::from_byte(&[byte])) {
        Some(p) if line.is_empty() => p.disk_options(),
        Some(p) => alloc::format!("{} {line}", p.disk_options()),
        None => alloc::string::String::from(line),
    }
}

/// power's handle for `power.profile` (device-idle-2): its place among
/// power.service's grants - after the USB policy's channels (one per
/// controller, K76 step 2) and `config.windows` (device-config-1).
/// Grants are handed over in their order; with no such grant the handle
/// is not there and power sends nothing.
pub const PROFILE_HANDLE: u64 = CONFIG_WINDOWS_HANDLE + 1;

/// power's handle for `config.windows` (device-config-1): right after the
/// USB policy's channels, one per controller the table drives (K76 step
/// 2). stack-night-2: power had it as a fixed 6, from when there were two
/// controllers' channels (4 and 5); with k76-devmgr-2's four it read the
/// first USB channel instead, found no window, and the PIIX's PIRQ
/// routing and the power button's SCI went without (power64, prt64).
pub const CONFIG_WINDOWS_HANDLE: u64 = crate::usb_power::power_handle(crate::Kind::Usb.most());

/// power's handle for the kernel's platform handle (platform-dev-1): the
/// one after `power.profile`, granted last and only where the kernel gave
/// one (`if platform`), so no other grant moves. power asks it for the
/// controllers only the AML describes (`acpi_pins`).
pub const PLATFORM_HANDLE: u64 = PROFILE_HANDLE + 1;

/// Whether init passes request `op`, asked on "power.watch" with one
/// handle, on to power: WATCH (K159), I2C_HID (i2c-hid-1), THERMAL
/// (sysinfo-thermal-1), SAVINGS (m7-power-1) and CAN_SUSPEND
/// (desktop-basics-1). Anything else has its
/// handle closed, and the asker sees its channel close -
/// PLATFORM_DEVICES among them: any program may be given power.watch
/// (the shell holds it), and the platform devices are their drivers'
/// alone (the review of platform-dev-1; `platform_request`).
pub fn passed_from_watch(op: u8) -> bool {
    matches!(op, abi::power::WATCH | abi::power::I2C_HID | abi::power::THERMAL | abi::power::SAVINGS | abi::power::CAN_SUSPEND)
}

/// PLATFORM_DEVICES' askers (platform-dev-1), as init writes them from
/// the channel a request came on: "platform.gpio", granted by
/// gpio.service alone, and "platform.i2c", by i2chid.service alone -
/// neither in the registry.
pub const PLATFORM_FOR_GPIO: u8 = 1;
pub const PLATFORM_FOR_I2C: u8 = 2;

/// The gpio driver's handle for "platform.gpio", and i2chid's for
/// "platform.i2c": where their service files grant them.
pub const GPIO_PLATFORM_HANDLE: u64 = 1;
pub const I2CHID_PLATFORM_HANDLE: u64 = 3;

/// What init sends power for a program's message `asked` with `handles`
/// handles on asker's channel: PlatformDevices with init's `asker`, if
/// the message is PlatformDevices (whatever asker it says) with its one
/// handle; None for anything else, whose handles init closes.
pub fn platform_request(asked: &[u8], handles: usize, asker: u8) -> Option<[u8; 2]> {
    let mine = matches!(asker, PLATFORM_FOR_GPIO | PLATFORM_FOR_I2C);
    // protocols::power::PlatformDevices: its op and the asker's byte.
    let request = asked.len() == 2 && asked[0] == abi::power::PLATFORM_DEVICES;
    (mine && handles == 1 && request).then_some([abi::power::PLATFORM_DEVICES, asker])
}

/// Whether power tells `asker` of a controller granted with
/// acpi_pins::Granted's `kind`: the GPIO controllers to the gpio driver,
/// AMD's I2C controllers to i2chid - each driver its own devices only.
pub fn platform_told(asker: u8, kind: u8) -> bool {
    use crate::acpi_pins::{KIND_AMD_GPIO, KIND_AMD_I2C, KIND_INTEL_GPIO};
    match asker {
        PLATFORM_FOR_GPIO => kind == KIND_AMD_GPIO || kind == KIND_INTEL_GPIO,
        PLATFORM_FOR_I2C => kind == KIND_AMD_I2C,
        _ => false,
    }
}

/// An asker's name, for power's log.
pub fn platform_asker_name(asker: u8) -> &'static str {
    match asker {
        PLATFORM_FOR_GPIO => "gpio",
        PLATFORM_FOR_I2C => "i2chid",
        _ => "nobody known",
    }
}

/// The profile the devices (the disks, device-idle-2; USB's suspend,
/// device-idle-3) should follow, from ENERGY_INFO's words: `in_force` (word 6, the profile in force) and its
/// flags (the last word). None while passive cooling holds the saver
/// (`FLAG_SLOWED`): that is for the CPU's heat, and the chosen profile
/// cannot be told from it, so the devices keep what they have; None too
/// for a number that is no profile.
pub fn for_devices(in_force: u64, flags: u64) -> Option<&'static Profile> {
    if flags & abi::energy::FLAG_SLOWED != 0 {
        return None;
    }
    by_number(in_force)
}

/// The profile kept in settingsd (k246-kept-1): `power.profile`, set by
/// the shell's `profile NAME` (or `setting set power.profile NAME`), read
/// by `power` at its start and watched - so the profile chosen lasts past
/// a restart, as the lid's action does.
pub const PROFILE_SETTING: &str = "power.profile";

/// What a setting's `name=value` line says of the profile: None if it is
/// another setting; Some(None) for `power.profile` with a word that is
/// no profile - kept as it was, and said; Some(Some(profile)) otherwise,
/// `auto` among them. An empty value is the setting taken away: the
/// kernel's own, balanced.
pub fn profile_from_setting(line: &str) -> Option<Option<&'static Profile>> {
    let value = line.strip_prefix(PROFILE_SETTING)?.strip_prefix('=')?.trim();
    Some(match value {
        "" => by_number(abi::energy::PROFILE_BALANCED),
        "auto" => Some(&AUTO),
        other => by_name(other),
    })
}

pub fn by_name(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.name == name)
}

pub fn by_number(n: u64) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.number == n)
}

/// `profile auto`: the saver on battery, balanced on mains or when the
/// battery is not known (None).
pub fn automatic(on_battery: Option<bool>) -> &'static Profile {
    if on_battery == Some(true) {
        &PROFILES[0]
    } else {
        &PROFILES[1]
    }
}

/// A wake-up weighed as this much CPU time: bringing a CPU out of a
/// deep idle state and refilling its caches costs about as much energy
/// as 50 µs of running (Intel's and Linux powertop's figures put it at
/// tens of µs; the exact number matters less than counting them).
pub const WAKEUP_AS_NS: u64 = 50_000;

/// Each program's share of the power over an interval, in tenths of a
/// percent of the whole: its CPU time and its wake-ups (weighed as
/// `WAKEUP_AS_NS` each) over everyone's. `use_` is (CPU ns, wake-ups)
/// each, over the interval; the shares go to `out` (as long). They add
/// up to at most 1000.
pub fn shares(use_: &[(u64, u64)], out: &mut [u64]) {
    let cost = |&(ns, wakeups): &(u64, u64)| u128::from(ns) + u128::from(wakeups) * u128::from(WAKEUP_AS_NS);
    let total: u128 = use_.iter().map(cost).sum();
    for (share, u) in out.iter_mut().zip(use_) {
        *share = if total == 0 { 0 } else { (cost(u) * 1000 / total) as u64 };
    }
}

/// `sysinfo`'s temperature line (K243, sysinfo-temp-1), from
/// THERMAL_INFO's header (abi::thermal) and each CPU's reading (°C, 0
/// none): the package, the hottest core and which CPU it is (the first
/// of the hottest), and TjMax - where the CPU starts slowing itself -
/// or why there is no reading at all.
pub fn temperature_line(header: &[u64; abi::thermal::HEADER_WORDS], cpus: &[u64]) -> alloc::string::String {
    if header[0] == abi::thermal::SENSOR_NONE {
        return alloc::string::String::from("no CPU sensor this system can read (an emulator's CPU, an AMD CPU before family 10h, or AArch64's)");
    }
    if header[0] == abi::thermal::SENSOR_AMD {
        // m7-power-1: AMD's package reading only; the limit is AMD's.
        let now = if header[2] == 0 { alloc::string::String::from("not read yet") } else { alloc::format!("{} °C", header[2]) };
        return alloc::format!("package {now} (AMD's sensor); limit {} °C", header[1]);
    }
    if header[0] == abi::thermal::SENSOR_SCMI {
        // k243-sensors-1: a board's zone read through SCMI (ARM); its
        // limit the zone's hot or critical trip, if it has one.
        let now = if header[2] == 0 { alloc::string::String::from("not read yet") } else { alloc::format!("{} °C", header[2]) };
        let limit = if header[1] == 0 { alloc::string::String::new() } else { alloc::format!("; limit {} °C", header[1]) };
        return alloc::format!("board {now} (SCMI sensor){limit}");
    }
    let mut parts = alloc::vec::Vec::new();
    if header[2] != 0 {
        parts.push(alloc::format!("package {} °C", header[2]));
    }
    let mut hottest: Option<(usize, u64)> = None;
    for (n, &c) in cpus.iter().enumerate() {
        if c != 0 && hottest.is_none_or(|(_, h)| c > h) {
            hottest = Some((n, c));
        }
    }
    match hottest {
        Some((cpu, celsius)) => parts.push(alloc::format!("hottest core {celsius} °C (CPU {cpu} of {})", cpus.len())),
        None => parts.push(alloc::string::String::from("no core read yet")),
    }
    alloc::format!("{}; TjMax {} °C", parts.join(", "), header[1])
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_disk_driver_gets_the_profiles_words_then_the_command_lines() {
        assert_eq!(with_disk_words(None, "nvme.apst=off quiet"), "nvme.apst=off quiet", "no profile yet: the line as it is");
        assert_eq!(with_disk_words(Some(2), ""), "nvme.apst=5000 ahci.lpm=max_performance ahci.standby=600");
        let both = with_disk_words(Some(0), "nvme.apst=off");
        assert_eq!(both, "nvme.apst=250000 ahci.lpm=min_power ahci.standby=30 nvme.apst=off");
        // The driver's own reading: the hand-written word, last, wins.
        let mut out = [0u8; 128];
        let n = crate::driver_options(&both, "nvme", "", &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "options nvme.apst=250000 nvme.apst=off");
        // K246: ahci's words, the standby timer with them.
        let n = crate::driver_options(&both, "ahci", "", &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "options ahci.lpm=min_power ahci.standby=30");
        // A byte that is no profile: none, not a guess.
        assert_eq!(with_disk_words(Some(0xFF), "x"), "x");
        assert_eq!(with_disk_words(Some(3), "x"), "x", "auto is not a profile byte");
    }

    #[test]
    fn the_temperature_line() {
        use abi::thermal::{SENSOR_INTEL, SENSOR_NONE};
        assert_eq!(temperature_line(&[SENSOR_NONE, 0, 0, 0], &[]), "no CPU sensor this system can read (an emulator's CPU, an AMD CPU before family 10h, or AArch64's)");
        assert_eq!(temperature_line(&[SENSOR_INTEL, 100, 54, 90], &[52, 56, 0, 56]), "package 54 °C, hottest core 56 °C (CPU 1 of 4); TjMax 100 °C");
        // No package sensor (before Sandy Bridge), and no core read yet.
        assert_eq!(temperature_line(&[SENSOR_INTEL, 95, 0, 85], &[40]), "hottest core 40 °C (CPU 0 of 1); TjMax 95 °C");
        assert_eq!(temperature_line(&[SENSOR_INTEL, 100, 0, 90], &[0, 0]), "no core read yet; TjMax 100 °C");
        // m7-power-1 (K243): AMD's - the package only, AMD's limit.
        use abi::thermal::SENSOR_AMD;
        assert_eq!(temperature_line(&[SENSOR_AMD, 95, 51, 85], &[0, 0]), "package 51 °C (AMD's sensor); limit 95 °C");
        assert_eq!(temperature_line(&[SENSOR_AMD, 70, 0, 60], &[]), "package not read yet (AMD's sensor); limit 70 °C");
        // k243-sensors-1: SCMI's board reading, with and without a limit.
        use abi::thermal::SENSOR_SCMI;
        assert_eq!(temperature_line(&[SENSOR_SCMI, 90, 41, 80], &[0, 0]), "board 41 °C (SCMI sensor); limit 90 °C");
        assert_eq!(temperature_line(&[SENSOR_SCMI, 0, 0, 0], &[]), "board not read yet (SCMI sensor)");
    }
    use super::*;
    extern crate std;

    #[test]
    fn profiles_are_found_by_name_and_number() {
        for (n, p) in PROFILES.iter().enumerate() {
            assert_eq!(by_name(p.name), Some(p));
            assert_eq!(by_number(n as u64), Some(p));
        }
        assert_eq!(by_name("turbo"), None);
        // Each step saves more: a shorter blank and shorter timeouts.
        assert!(PROFILES.windows(2).all(|w| w[0].blank_minutes < w[1].blank_minutes && w[0].device_idle_seconds < w[1].device_idle_seconds));
        assert!(PROFILES.iter().all(|p| p.blank_minutes <= 240), "within display blank's range (gui::idle::MOST_MINUTES)");
    }

    #[test]
    fn each_profile_says_its_disks_choice_as_the_drivers_words() {
        // The words must be ones the drivers read (nvme::apst_option,
        // ahci::lpm::option - their own tests read these same strings).
        assert_eq!(PROFILES[0].disk_options(), "nvme.apst=250000 ahci.lpm=min_power ahci.standby=30");
        assert_eq!(PROFILES[1].disk_options(), "nvme.apst=100000 ahci.lpm=med_power_with_dipm ahci.standby=120");
        assert_eq!(PROFILES[2].disk_options(), "nvme.apst=5000 ahci.lpm=max_performance ahci.standby=600");
        // Balanced is the drivers' default (nvme::APST_LATENCY_MAX_US),
        // so a machine that never chose a profile changes nothing.
        assert_eq!(by_name("balanced").map(|p| p.disk_wake_us), Some(100_000));
        // Each step towards the saver allows a longer wake.
        assert!(PROFILES.windows(2).all(|w| w[0].disk_wake_us > w[1].disk_wake_us));
        assert_eq!(AUTO.disk_options(), PROFILES[1].disk_options(), "auto's own entry is balanced's");
    }

    #[test]
    fn the_profile_travels_as_one_byte() {
        // device-idle-2: power's byte on power.profile, decoded by init
        // with the same function.
        for p in &PROFILES {
            assert_eq!(Profile::from_byte(&[p.to_byte()]), Some(p));
        }
        assert_eq!(PROFILES.map(|p| p.to_byte()), [0, 1, 2], "abi::energy's numbers");
        assert_eq!(AUTO.to_byte(), 1, "auto's entry is balanced's");
        // Not a profile: auto's number, past the three, empty, longer.
        for bad in [&[3u8][..], &[0xFF], &[], &[0, 0], &[1, 2]] {
            assert_eq!(Profile::from_byte(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_devices_follow_the_profile_in_force_but_not_cooling() {
        use abi::energy::*;
        assert_eq!(for_devices(PROFILE_PERFORMANCE, 0).map(|p| p.name), Some("performance"));
        // Under auto on battery the kernel's profile in force is the saver.
        assert_eq!(for_devices(PROFILE_SAVER, FLAG_AUTO | FLAG_ON_BATTERY | FLAG_SOURCE_KNOWN).map(|p| p.name), Some("saver"));
        // Passive cooling: kept as they are.
        assert_eq!(for_devices(PROFILE_SAVER, FLAG_SLOWED), None);
        assert_eq!(for_devices(PROFILE_AUTO, 0), None, "no profile");
    }

    /// Where `program`'s grant `name` is among its service file's
    /// grants - its startup handle (as usb_power's test).
    fn grant_place(program: &str, name: &str) -> Option<u64> {
        let grants = crate::grant_lines(program, 1);
        let place = grants.iter().position(|line| line.split_whitespace().nth(1) == Some(name))?;
        for line in &grants[..place] {
            let words: std::vec::Vec<&str> = line.split_whitespace().collect();
            assert!(!words.contains(&"if") && !words.contains(&"unless"), "{program}.service: \"{line}\" counts only on some machines, before grant {name}");
        }
        Some(place as u64)
    }

    #[test]
    fn the_kept_profile_is_read_from_its_setting() {
        assert_eq!(profile_from_setting("power.profile=saver").map(|p| p.map(|p| p.name)), Some(Some("saver")));
        assert_eq!(profile_from_setting("power.profile= performance ").map(|p| p.map(|p| p.name)), Some(Some("performance")));
        assert_eq!(profile_from_setting("power.profile=auto").map(|p| p.map(|p| p.number)), Some(Some(abi::energy::PROFILE_AUTO)));
        assert_eq!(profile_from_setting("power.profile=").map(|p| p.map(|p| p.number)), Some(Some(abi::energy::PROFILE_BALANCED)));
        assert!(matches!(profile_from_setting("power.profile=turbo"), Some(None)), "a word that is no profile: kept as it was");
        assert!(profile_from_setting("power.lid=suspend").is_none(), "another setting");
        assert!(profile_from_setting("power.profiles=saver").is_none(), "a longer name is another setting");
    }

    #[test]
    fn power_reads_the_profile_channel_where_the_service_file_puts_it() {
        // Granted since k246-init-1: the place must be PROFILE_HANDLE.
        let place = grant_place("power", "power.profile").expect("power.service grants power.profile (k246-init-1)");
        assert_eq!(place, PROFILE_HANDLE, "power.service's grant power.profile");
    }

    #[test]
    fn power_reads_the_platform_handle_where_the_service_file_puts_it() {
        let place = grant_place("power", "platform").expect("power.service grants platform (platform-dev-1)");
        assert_eq!(place, PLATFORM_HANDLE, "power.service's grant platform, after power.profile");
    }

    #[test]
    fn init_passes_power_watchs_requests_to_power() {
        // CAN_SUSPEND too (desktop-basics-1): the menu's Sleep.
        for op in [abi::power::WATCH, abi::power::I2C_HID, abi::power::THERMAL, abi::power::SAVINGS, abi::power::CAN_SUSPEND] {
            assert!(passed_from_watch(op), "op {op}");
        }
        assert!(!passed_from_watch(0) && !passed_from_watch(abi::power::CAN_SUSPEND + 1));
        // The review of platform-dev-1: anyone holding power.watch - the
        // shell, any program given it - got every platform device.
        assert!(!passed_from_watch(abi::power::PLATFORM_DEVICES), "PLATFORM_DEVICES on power.watch");
    }

    #[test]
    fn the_platform_devices_go_to_their_own_drivers_alone() {
        // protocols::power::PlatformDevices { asker: PLATFORM_FOR_I2C }.
        let (ask, n) = ([abi::power::PLATFORM_DEVICES, PLATFORM_FOR_I2C], 2);
        // init writes the asker from the channel, whatever the program said.
        assert_eq!(platform_request(&ask[..n], 1, PLATFORM_FOR_GPIO), Some([abi::power::PLATFORM_DEVICES, PLATFORM_FOR_GPIO]));
        assert_eq!(platform_request(&ask[..n], 1, PLATFORM_FOR_I2C), Some([abi::power::PLATFORM_DEVICES, PLATFORM_FOR_I2C]));
        assert_eq!(platform_request(&ask[..n], 0, PLATFORM_FOR_GPIO), None, "no answer channel");
        assert_eq!(platform_request(&ask[..n], 2, PLATFORM_FOR_GPIO), None);
        assert_eq!(platform_request(&ask[..n], 1, 0), None, "an asker init does not know");
        assert_eq!(platform_request(&[abi::power::PLATFORM_DEVICES], 1, PLATFORM_FOR_GPIO), None, "the old form");
        assert_eq!(platform_request(&[abi::power::WATCH], 1, PLATFORM_FOR_GPIO), None);
        use crate::acpi_pins::{KIND_AMD_GPIO, KIND_AMD_I2C, KIND_INTEL_GPIO};
        assert!(platform_told(PLATFORM_FOR_GPIO, KIND_AMD_GPIO) && platform_told(PLATFORM_FOR_GPIO, KIND_INTEL_GPIO));
        assert!(!platform_told(PLATFORM_FOR_GPIO, KIND_AMD_I2C));
        assert!(platform_told(PLATFORM_FOR_I2C, KIND_AMD_I2C));
        assert!(!platform_told(PLATFORM_FOR_I2C, KIND_AMD_GPIO) && !platform_told(PLATFORM_FOR_I2C, KIND_INTEL_GPIO));
        for kind in 0..8 {
            assert!(!platform_told(0, kind) && !platform_told(3, kind));
        }
        // Power's log names each asker (round2-fixes-1: coverage).
        assert_eq!((platform_asker_name(PLATFORM_FOR_GPIO), platform_asker_name(PLATFORM_FOR_I2C)), ("gpio", "i2chid"));
        assert_eq!((platform_asker_name(0), platform_asker_name(3)), ("nobody known", "nobody known"));
    }

    #[test]
    fn the_drivers_read_their_platform_channels_where_the_service_files_put_them() {
        assert_eq!(grant_place("gpio", "platform.gpio.out"), Some(GPIO_PLATFORM_HANDLE));
        assert_eq!(grant_place("i2chid", "platform.i2c.out"), Some(I2CHID_PLATFORM_HANDLE));
    }

    #[test]
    fn each_profile_has_its_usb_idle_time() {
        // device-idle-3: balanced is usb-suspend-1's step 1 exactly.
        assert_eq!(crate::usb_power::Policy::for_profile(&PROFILES[1]), crate::usb_power::Policy::step1());
        assert_eq!(PROFILES.map(|p| p.usb_idle_ms), [1000, 2000, 0]);
        assert!(PROFILES[0].usb_idle_ms >= crate::usb_power::IDLE_MS_MIN, "never under the bus's floor");
        let quick = crate::usb_power::Policy::for_profile(&PROFILES[2]);
        assert_eq!(quick.allow, [false; crate::usb_power::CLASSES], "performance suspends nothing");
        assert_eq!(crate::usb_power::Policy::for_profile(&PROFILES[0]).idle_ms, 1000);
    }

    #[test]
    fn automatic_is_the_saver_only_on_battery() {
        assert_eq!(automatic(Some(true)).name, "saver");
        assert_eq!(automatic(Some(false)).name, "balanced");
        assert_eq!(automatic(None).name, "balanced", "no battery known");
    }

    #[test]
    fn shares_weigh_cpu_time_and_wake_ups() {
        let of = |u: &[(u64, u64)]| {
            let mut out = [7u64; 3];
            shares(u, &mut out[..u.len()]);
            out
        };
        assert_eq!(of(&[(0, 0), (0, 0)])[..2], [0, 0]);
        // 1 ms of CPU, against 20 wake-ups (20 x 50 µs = 1 ms): even.
        assert_eq!(of(&[(1_000_000, 0), (0, 20)])[..2], [500, 500]);
        // A busy program and an idle one that wakes often.
        let s = of(&[(900_000_000, 10), (1_000_000, 2_000), (0, 0)]);
        assert!(s[0] > 850 && s[1] >= 100 && s[2] == 0 && s.iter().sum::<u64>() <= 1000, "{s:?}");
    }
}
