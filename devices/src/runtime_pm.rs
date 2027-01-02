//! Runtime power management of idle devices (K83, big-pm-1): a device
//! its driver finds unused for a while is put in D3hot, and taken back to
//! D0 the next time it is needed - while the system runs, not only
//! across S3 (devpower-1) or when its driver ends (m7-power-1).
//!
//! What is here is the policy, host-tested: when a device counts as
//! idle (`Idle`), the option that turns it on (`idle_option`), and which
//! drivers do it and how (`TABLE`). The mechanism is the driver's and
//! the kernel's: the driver quiets the device and asks D3hot
//! (abi::device::POWER); out of D3hot the kernel writes back the
//! function's configuration and its MSI-X entries, and the driver sets
//! the device up again before it uses it.
//!
//! "Used" is the driver's to say: a frame in or out for a network card.
//! Woken by use only - no PME: the kernel has no PME delivery yet (a
//! root port's PME interrupt, or `_PRW`'s GPE), and QEMU raises none. So
//! what only the device would notice while asleep is lost: a network
//! card in D3hot takes no frame from the wire. That is why it is off
//! unless asked for (`<driver>.idle=SECONDS` on the command line).

/// The word's name after the driver's: `e1000.idle=30`.
pub const OPTION: &str = "idle";

/// The longest idle time taken: a day. Longer is taken as this.
pub const IDLE_MOST_SECONDS: u64 = 24 * 60 * 60;

/// What `<driver>.idle=` says, from an `options` message's words (or
/// the command line's): the idle time in seconds, `Some(0)` for off
/// (`off` or `0`), None when not said. The last word counts, as for
/// every driver option here. Err with the word for one not understood
/// (the caller says so and keeps the earlier choice).
pub fn idle_option<'a>(words: &'a str, driver: &str) -> Result<Option<u64>, &'a str> {
    let mut chosen = Ok(None);
    for word in words.split(' ') {
        let Some(value) = word.strip_prefix(driver).and_then(|rest| rest.strip_prefix('.')).and_then(|rest| rest.strip_prefix(OPTION)).and_then(|rest| rest.strip_prefix('=')) else {
            continue;
        };
        chosen = match value {
            "off" => Ok(Some(0)),
            _ => match value.parse::<u64>() {
                Ok(seconds) => Ok(Some(seconds.min(IDLE_MOST_SECONDS))),
                Err(_) => Err(value),
            },
        };
    }
    chosen
}

/// A device's idleness, in ticks: when it was last used, whether it is
/// asleep, and how often it slept and woke (for its driver's log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idle {
    /// Ticks without use before it sleeps; 0: never.
    after: u64,
    last: u64,
    /// Not before this, though its time is up: frames were still held
    /// when it was (`held`).
    retry: u64,
    asleep: bool,
    pub sleeps: u64,
    pub wakes: u64,
}

impl Idle {
    /// Sleeps after `after` ticks unused (0: never), counted from `now`.
    pub const fn new(after: u64, now: u64) -> Idle {
        Idle { after, last: now, retry: 0, asleep: false, sleeps: 0, wakes: 0 }
    }

    pub fn enabled(&self) -> bool {
        self.after > 0
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    /// The device was used at `now`: its idle time starts again. True if
    /// it is asleep - then it must be woken (`woke`) before it is used.
    pub fn used(&mut self, now: u64) -> bool {
        self.last = self.last.max(now);
        self.asleep
    }

    /// Whether to put it to sleep now: on, awake, nothing in flight
    /// (`busy` false: frames the card still holds), and unused for its
    /// whole idle time.
    pub fn due(&self, now: u64, busy: bool) -> bool {
        self.enabled() && !self.asleep && !busy && now.saturating_sub(self.last) >= self.after && now >= self.retry
    }

    /// Its time is up but frames are still held (a link down keeps a
    /// card's transmit ring full, and nothing completes): looked at again
    /// after its idle time, and `at_least` ticks (a second) whatever that
    /// is - not on every tick (big-pm-1's review). Only once the time is
    /// up; before that it changes nothing.
    pub fn held(&mut self, now: u64, at_least: u64) {
        if self.enabled() && !self.asleep && now >= self.deadline().unwrap_or(u64::MAX) {
            self.retry = now.saturating_add(self.after.max(at_least));
        }
    }

    /// When `due` may next say yes, for the driver's wait; None while
    /// asleep or off (then nothing is waited for on its account).
    pub fn deadline(&self) -> Option<u64> {
        (self.enabled() && !self.asleep).then(|| self.last.saturating_add(self.after).max(self.retry))
    }

    /// It went to sleep.
    pub fn slept(&mut self) {
        self.asleep = true;
        self.sleeps += 1;
    }

    /// It is awake again, at `now`, for a use: its idle time starts then.
    pub fn woke(&mut self, now: u64) {
        self.asleep = false;
        self.wakes += 1;
        self.last = self.last.max(now);
    }

    /// It cannot sleep (no power state to go to): not asked again.
    pub fn give_up(&mut self) {
        self.after = 0;
    }
}

/// How a driver's devices are put to sleep while the system runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    /// Idle for `<driver>.idle=` seconds: quiet, D3hot; woken by use and
    /// set up again. Only a function with PCI power management (the
    /// kernel says NotFound otherwise, and the driver gives up).
    D3hot,
    /// The device's own idle states, chosen by the device itself (NVMe's
    /// APST, a SATA link's power states, a spinning disk's standby): no
    /// D-state change by the driver.
    OwnStates,
    /// Per port, below the controller (USB selective suspend: a port in
    /// U3); the controller stays in D0 for the others.
    PerPort,
    /// Not done yet; `TableRow::why` says what it needs.
    NotYet,
}

/// One driver's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableRow {
    /// The program, as in drivers.table.
    pub driver: &'static str,
    pub runtime: Runtime,
    /// How, or what is missing.
    pub why: &'static str,
}

/// The drivers of devices that can be idle, and what each does while
/// the system runs. A driver not here does nothing of its own. The test
/// below holds each name to drivers.table's.
pub const TABLE: [TableRow; 10] = [
    TableRow { driver: "e1000", runtime: Runtime::D3hot, why: "idle for e1000.idle= seconds: quiet, D3hot; a frame to send wakes it, set up again, the link waited for" },
    TableRow { driver: "nvme", runtime: Runtime::OwnStates, why: "APST: the controller's own idle power states (nvme.apst=, nvme-apst-1)" },
    TableRow { driver: "ahci", runtime: Runtime::OwnStates, why: "the links' power states (ahci.lpm=) and a spinning disk's standby (ahci.standby=)" },
    TableRow { driver: "usb", runtime: Runtime::PerPort, why: "selective suspend: an idle port in U3 (usb-suspend-1); the controller itself in D3 only with every port suspended and PME delivered, which the kernel does not do yet" },
    TableRow { driver: "nic", runtime: Runtime::NotYet, why: "virtio's queues set up again after D3hot (QEMU's virtio-pci resets there); one guest's card saves nothing real" },
    TableRow { driver: "rtl8168", runtime: Runtime::NotYet, why: "no QEMU model to prove it on (Realtek's 8168 is not emulated)" },
    TableRow { driver: "igb", runtime: Runtime::NotYet, why: "quiet and D3hot when it ends (as e1000); idle sleep is e1000's way once the card's set-up after D3hot is proven (igb-1)" },
    TableRow { driver: "i219", runtime: Runtime::NotYet, why: "the PCH's card: e1000's way once one is seen (no QEMU model)" },
    TableRow { driver: "blk", runtime: Runtime::NotYet, why: "as nic: virtio's queues set up again after D3hot" },
    TableRow { driver: "audio", runtime: Runtime::NotYet, why: "the codec's own power states (AFG D3) first; the controller only when no stream runs" },
];

/// `driver`'s row, if it has one.
pub fn row(driver: &str) -> Option<&'static TableRow> {
    TABLE.iter().find(|row| row.driver == driver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_word_is_read_last_one_counting() {
        assert_eq!(idle_option("", "e1000"), Ok(None));
        assert_eq!(idle_option("e1000.idle=30", "e1000"), Ok(Some(30)));
        assert_eq!(idle_option("e1000.idle=30 e1000.idle=off", "e1000"), Ok(Some(0)));
        assert_eq!(idle_option("e1000.idle=0 e1000.idle=5", "e1000"), Ok(Some(5)));
        assert_eq!(idle_option("nvme.idle=5 e1000.idlex=5 e1000.idle5", "e1000"), Ok(None), "another driver's, or not the word");
        assert_eq!(idle_option("e1000.idle=soon", "e1000"), Err("soon"));
        assert_eq!(idle_option("e1000.idle=99999999", "e1000"), Ok(Some(IDLE_MOST_SECONDS)), "a day at most");
        assert_eq!(idle_option("dmi.sys_vendor=QEMU e1000.idle=7", "e1000"), Ok(Some(7)));
    }

    #[test]
    fn an_idle_device_sleeps_after_its_time_and_wakes_for_use() {
        let mut idle = Idle::new(300, 1000);
        assert!(idle.enabled() && !idle.asleep());
        assert_eq!(idle.deadline(), Some(1300));
        assert!(!idle.due(1299, false), "not before its time");
        assert!(idle.due(1300, false), "at its time");
        assert!(!idle.due(1300, true), "never with frames in flight");
        // A use moves the time on; an older use does not move it back.
        assert!(!idle.used(1200));
        assert!(!idle.used(1100));
        assert_eq!(idle.deadline(), Some(1500));
        assert!(!idle.due(1499, false));
        assert!(idle.due(1500, false));
        idle.slept();
        assert!(idle.asleep() && idle.sleeps == 1);
        assert_eq!(idle.deadline(), None, "nothing waited for while asleep");
        assert!(!idle.due(9999, false), "asleep already");
        assert!(idle.used(2000), "a use while asleep: wake it first");
        // The wake itself takes a while (D0's 10 ms, the link): counted
        // from its end.
        idle.woke(2050);
        assert!(!idle.asleep() && idle.wakes == 1);
        assert_eq!(idle.deadline(), Some(2350), "its time again from the wake");
    }

    #[test]
    fn frames_held_past_the_idle_time_back_it_off_never_every_tick() {
        // A card whose link is down holds its frames: `due` says no, and
        // the deadline is put off - its idle time, a second at least.
        let mut idle = Idle::new(300, 0);
        idle.held(299, 100);
        assert_eq!(idle.deadline(), Some(300), "before its time: nothing changes");
        assert!(!idle.due(300, true));
        idle.held(300, 100);
        assert_eq!(idle.deadline(), Some(600), "put off by its idle time");
        assert!(!idle.due(599, false), "not before the retry, even with nothing held");
        assert!(idle.due(600, false));
        // A short idle time: a second at least.
        let mut idle = Idle::new(10, 0);
        idle.held(50, 100);
        assert_eq!(idle.deadline(), Some(150));
        assert!(!idle.due(149, false) && idle.due(150, false));
        // Still held at the retry: put off again, from then.
        idle.held(150, 100);
        assert_eq!(idle.deadline(), Some(250));
        // A use meanwhile: its own time counts if later.
        idle.used(400);
        assert_eq!(idle.deadline(), Some(410));
        // Asleep or off: nothing.
        let mut idle = Idle::new(0, 0);
        idle.held(1000, 100);
        assert_eq!(idle.deadline(), None);
        let mut idle = Idle::new(10, 0);
        idle.slept();
        idle.held(1000, 100);
        assert_eq!(idle.deadline(), None);
        idle.woke(1000);
        assert_eq!(idle.deadline(), Some(1010), "the old retry does not hold a woken card back");
    }

    #[test]
    fn an_idle_time_of_zero_or_given_up_never_sleeps() {
        let idle = Idle::new(0, 5);
        assert!(!idle.enabled() && !idle.due(u64::MAX, false) && idle.deadline().is_none());
        let mut idle = Idle::new(10, 0);
        idle.give_up();
        assert!(!idle.due(100, false) && idle.deadline().is_none());
        let idle = Idle::new(u64::MAX, 10);
        assert_eq!(idle.deadline(), Some(u64::MAX), "no overflow");
        assert!(!idle.due(u64::MAX - 1, false));
    }

    #[test]
    fn each_row_is_a_driver_of_the_device_table() {
        let table = include_str!("../drivers.table");
        for row in TABLE {
            let named = table.lines().any(|line| line.split_whitespace().take(2).eq(["driver", row.driver]));
            assert!(named, "{} is not a driver in drivers.table", row.driver);
            assert!(!row.why.is_empty());
        }
        assert_eq!(row("e1000").map(|r| r.runtime), Some(Runtime::D3hot));
        assert_eq!(row("nothing"), None);
        let mut names: alloc::vec::Vec<_> = TABLE.iter().map(|r| r.driver).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TABLE.len(), "a driver once");
    }
}
