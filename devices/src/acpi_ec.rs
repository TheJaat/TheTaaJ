//! The ACPI embedded controller (ec-1): the chip on a laptop's board
//! that holds the battery's gauge, the thermal sensors, the fans and
//! the lid. Firmware's AML reads it through `EmbeddedControl` operation
//! regions (`_TMP` and `_BST` most often), so without it the thermal
//! zones and batteries that thermal-1 and battery-1 read are found but
//! cannot be read on most real laptops.
//!
//! The protocol (ACPI 6.5, 12.2-12.3) runs over two I/O ports, data
//! (0x62 on nearly every PC) and command/status (0x66):
//!
//! - status bits: OBF (output buffer full: a byte to read), IBF (input
//!   buffer full: the EC has not yet taken the last byte - wait before
//!   writing), SCI_EVT (an event is waiting: query it), BURST;
//! - read (RD_EC 0x80): IBF clear, command; IBF clear, address; OBF
//!   set, read the byte;
//! - write (WR_EC 0x81): IBF clear, command; IBF clear, address; IBF
//!   clear, the byte; IBF clear;
//! - query (QR_EC 0x84): IBF clear, command; OBF set, read the query
//!   number - the firmware's `_Qxx` method to run (0: none).
//!
//! Every wait is bounded (`Ec::spins` status reads): an EC that never
//! answers - or ports where none is, which read 0xFF - gives a timeout,
//! not a hang. After `FAILS_MAX` timeouts in a row it is taken for dead
//! and accesses fail at once, so a broken EC costs a thermal read a
//! moment once, not every 2 s for ever.

use alloc::string::String;
use alloc::vec::Vec;

/// Status register bits.
pub const OBF: u8 = 0x01;
pub const IBF: u8 = 0x02;
pub const BURST: u8 = 0x10;
pub const SCI_EVT: u8 = 0x20;

/// Commands.
pub const RD_EC: u8 = 0x80;
pub const WR_EC: u8 = 0x81;
pub const QR_EC: u8 = 0x84;

/// Status reads per wait: each port read costs about a microsecond on
/// a PC (the LPC bus), so this is about half a second - Linux's
/// `ec_delay` is 500 ms too. A real EC answers in tens of microseconds.
pub const SPINS: u32 = 500_000;

/// Timeouts in a row before the EC is taken for dead.
pub const FAILS_MAX: u32 = 3;

/// The two ports, as the machine gives them: `power`'s are `inb`/`outb`
/// on the ports the kernel handed it; the tests' are a simulated EC.
pub trait Ports {
    fn inb(&mut self, port: u16) -> u8;
    fn outb(&mut self, port: u16, value: u8);
    /// PCI configuration space, for the AML's PCI_Config regions (prt-2,
    /// K14): `bits` (8, 16 or 32) at `address`, aml's form - `bus << 20 |
    /// device << 15 | function << 12 | offset`. A link's `_SRS` on a PC
    /// writes a chipset's routing registers this way. None where it can't
    /// be reached (the default): power reaches only the functions it was
    /// given a configuration window on (abi::device::CONFIG_WINDOW), and
    /// writes only inside each window. power's are its windows
    /// (aml::pci_config::Windows, k13-pci-1).
    fn pci_read(&mut self, _address: u64, _bits: u8) -> Option<u64> {
        None
    }
    fn pci_write(&mut self, _address: u64, _bits: u8, _value: u64) -> Option<()> {
        None
    }
    /// Whether `pci_write` would take it (aml's `Host::may_write`,
    /// k13-pci-1): asked for every unit of a field before any is
    /// written. False by default, as `pci_write` refuses.
    fn pci_may_write(&mut self, _address: u64, _bits: u8) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A wait that did not end: what was waited for.
    Timeout(&'static str),
    /// Taken for dead: too many timeouts, or no EC at these ports.
    Dead,
    /// An address over 255 (an EC region has 256 bytes).
    Address,
}

/// One EC.
#[derive(Clone, Debug)]
pub struct Ec {
    pub data: u16,
    pub command: u16,
    pub spins: u32,
    fails: u32,
    dead: bool,
    /// What it has done, for the log: reads, writes, queries, timeouts.
    pub counts: Counts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub reads: u64,
    pub writes: u64,
    pub queries: u64,
    pub timeouts: u64,
}

impl Ec {
    pub fn new(data: u16, command: u16) -> Ec {
        Ec { data, command, spins: SPINS, fails: 0, dead: false, counts: Counts::default() }
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// Whether an EC seems to be there: ports where none is read 0xFF,
    /// which no EC's status is (bit 7 is reserved, and IBF with OBF and
    /// every event bit at once is not a state). Taken for dead if not.
    pub fn probe(&mut self, p: &mut dyn Ports) -> Result<u8, u8> {
        let status = p.inb(self.command);
        if status == 0xFF {
            self.dead = true;
            return Err(status);
        }
        Ok(status)
    }

    fn wait(&mut self, p: &mut dyn Ports, what: &'static str, done: impl Fn(u8) -> bool) -> Result<u8, Error> {
        for _ in 0..self.spins {
            let status = p.inb(self.command);
            if done(status) {
                return Ok(status);
            }
            core::hint::spin_loop();
        }
        self.counts.timeouts += 1;
        self.fails += 1;
        if self.fails >= FAILS_MAX {
            self.dead = true;
        }
        Err(Error::Timeout(what))
    }

    fn ready(&mut self, p: &mut dyn Ports, what: &'static str) -> Result<(), Error> {
        self.wait(p, what, |s| s & IBF == 0).map(|_| ())
    }

    /// A byte left in the output buffer from before - an answer that
    /// came after its wait had timed out - read and thrown away, so it
    /// is not taken for the next answer.
    fn flush(&mut self, p: &mut dyn Ports) {
        for _ in 0..4 {
            if p.inb(self.command) & OBF == 0 {
                return;
            }
            let _ = p.inb(self.data);
        }
    }

    fn live(&self) -> Result<(), Error> {
        if self.dead {
            Err(Error::Dead)
        } else {
            Ok(())
        }
    }

    /// The byte at `address`.
    pub fn read(&mut self, p: &mut dyn Ports, address: u8) -> Result<u8, Error> {
        self.live()?;
        self.flush(p);
        self.ready(p, "the EC to take the read command")?;
        p.outb(self.command, RD_EC);
        self.ready(p, "the EC to take the read's address")?;
        p.outb(self.data, address);
        self.wait(p, "the EC's answer to a read", |s| s & OBF != 0)?;
        let value = p.inb(self.data);
        self.fails = 0;
        self.counts.reads += 1;
        Ok(value)
    }

    /// `value` written at `address`.
    pub fn write(&mut self, p: &mut dyn Ports, address: u8, value: u8) -> Result<(), Error> {
        self.live()?;
        self.flush(p);
        self.ready(p, "the EC to take the write command")?;
        p.outb(self.command, WR_EC);
        self.ready(p, "the EC to take the write's address")?;
        p.outb(self.data, address);
        self.ready(p, "the EC to take the write's byte")?;
        p.outb(self.data, value);
        self.ready(p, "the EC to take the written byte in")?;
        self.fails = 0;
        self.counts.writes += 1;
        Ok(())
    }

    /// The event waiting, if SCI_EVT says one is: its query number
    /// (the firmware's `_Qxx` to run). None if none waits, or the EC
    /// answers 0.
    pub fn query(&mut self, p: &mut dyn Ports) -> Result<Option<u8>, Error> {
        self.live()?;
        if p.inb(self.command) & SCI_EVT == 0 {
            return Ok(None);
        }
        self.flush(p);
        self.ready(p, "the EC to take the query command")?;
        p.outb(self.command, QR_EC);
        self.wait(p, "the EC's answer to a query", |s| s & OBF != 0)?;
        let q = p.inb(self.data);
        self.fails = 0;
        self.counts.queries += 1;
        Ok((q != 0).then_some(q))
    }

    /// An `EmbeddedControl` region's access: `bits` (8 to 64) at byte
    /// `address`, least significant byte first, as the AML interpreter
    /// asks (`aml::Host::read`).
    pub fn region_read(&mut self, p: &mut dyn Ports, address: u64, bits: u8) -> Result<u64, Error> {
        let mut value = 0u64;
        for i in 0..u64::from(bits.div_ceil(8)) {
            let at = u8::try_from(address + i).map_err(|_| Error::Address)?;
            value |= u64::from(self.read(p, at)?) << (8 * i);
        }
        Ok(value)
    }

    pub fn region_write(&mut self, p: &mut dyn Ports, address: u64, bits: u8, value: u64) -> Result<(), Error> {
        for i in 0..u64::from(bits.div_ceil(8)) {
            let at = u8::try_from(address + i).map_err(|_| Error::Address)?;
            self.write(p, at, (value >> (8 * i)) as u8)?;
        }
        Ok(())
    }
}

/// The `_Qxx` method a query number runs: two upper-case hex digits.
pub fn query_method(ec: &str, q: u8) -> String {
    alloc::format!("{ec}._Q{q:02X}")
}

/// The ECDT (ACPI 5.2.16): the EC's ports and its path, for firmware
/// that needs the EC before the namespace is loaded. `(data, command,
/// path)`, or None if the table is short or its registers are not in
/// I/O space.
pub fn ecdt(table: &[u8]) -> Option<(u16, u16, String)> {
    // Header (36), EC_CONTROL (a GAS, 12 bytes), EC_DATA (a GAS), UID
    // (4), GPE_BIT (1), EC_ID (a NUL-ended path).
    let gas = |at: usize| -> Option<u16> {
        let g = table.get(at..at + 12)?;
        (g[0] == 1).then(|| u16::from_le_bytes([g[4], g[5]]))
    };
    let (command, data) = (gas(36)?, gas(48)?);
    let id = table.get(65..)?;
    let id = &id[..id.iter().position(|&b| b == 0).unwrap_or(id.len())];
    Some((data, command, String::from_utf8_lossy(id).into_owned()))
}

/// The EC device's `_CRS`: its first two I/O ranges, data then command
/// (ACPI 12.11). None unless there are two.
pub fn ports_from_resources(resources: &[aml::resource::Resource]) -> Option<(u16, u16)> {
    let ports: Vec<u16> = resources
        .iter()
        .filter_map(|r| match r {
            aml::resource::Resource::Io { min, .. } => Some(*min),
            aml::resource::Resource::FixedIo { base, .. } => Some(*base),
            _ => None,
        })
        .collect();
    match ports[..] {
        [data, command, ..] => Some((data, command)),
        _ => None,
    }
}

/// The machine as the AML interpreter sees it: `EmbeddedControl`
/// regions through the EC (when there is one and it lives), every other
/// space refused - `power` has no other ports or memory to give AML.
pub struct Board<P: Ports> {
    pub ec: Option<Ec>,
    pub ports: P,
}

impl<P: Ports> aml::Host for Board<P> {
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, aml::Error> {
        match (&mut self.ec, space) {
            (Some(ec), aml::space::EMBEDDED_CONTROL) => ec.region_read(&mut self.ports, address, bits).map_err(|_| aml::Error::Host(space)),
            (_, aml::space::PCI_CONFIG) => self.ports.pci_read(address, bits).ok_or(aml::Error::Host(space)),
            _ => Err(aml::Error::Host(space)),
        }
    }
    fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), aml::Error> {
        match (&mut self.ec, space) {
            (Some(ec), aml::space::EMBEDDED_CONTROL) => ec.region_write(&mut self.ports, address, bits, value).map_err(|_| aml::Error::Host(space)),
            (_, aml::space::PCI_CONFIG) => self.ports.pci_write(address, bits, value).ok_or(aml::Error::Host(space)),
            _ => Err(aml::Error::Host(space)),
        }
    }
    fn may_write(&mut self, space: u8, address: u64, bits: u8) -> bool {
        // Only PCI_Config is refused ahead (k13-pci-1): the EC's regions
        // are refused, if at all, in `write`, as before.
        space != aml::space::PCI_CONFIG || self.ports.pci_may_write(address, bits)
    }
}

/// The EC device in the namespace (`_HID` PNP0C09): its path, and the
/// ports its `_CRS` names, if it names two.
pub fn find(aml: &mut aml::Interpreter, host: &mut dyn aml::Host) -> Option<(String, Option<(u16, u16)>)> {
    let device = aml.devices(host).into_iter().find(|d| d.hid.as_deref() == Some("PNP0C09"))?;
    let ports = ports_from_resources(&device.resources);
    Some((device.path, ports))
}

/// `_REG (EmbeddedControl, 1)`: the firmware told its EC regions can
/// now be used - many `_TMP`s and `_BST`s check a flag it sets and give
/// a made-up value until then. False if it has none (it needs none).
pub fn connect(aml: &mut aml::Interpreter, ec: &str, host: &mut dyn aml::Host) -> Result<bool, aml::Error> {
    let reg = alloc::format!("{ec}._REG");
    if aml.get(&reg).is_none() {
        return Ok(false);
    }
    let args = [aml::Object::Integer(u64::from(aml::space::EMBEDDED_CONTROL)), aml::Object::Integer(1)];
    aml.evaluate(&reg, &args, host).map(|_| true)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::collections::VecDeque;

    /// A simulated EC: a register file and the protocol's state
    /// machine, with an answer delay (status reads before IBF clears or
    /// OBF sets) and ways to misbehave.
    struct Sim {
        regs: [u8; 256],
        state: State,
        /// Status reads before a byte written is taken / an answer is
        /// ready.
        delay: u32,
        busy: u32,
        out: Option<u8>,
        events: VecDeque<u8>,
        /// Never takes a byte (IBF stays set).
        stuck: bool,
        /// Takes bytes but never answers (OBF never sets).
        mute: bool,
        /// No EC at all: every read 0xFF.
        absent: bool,
        status_reads: u64,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum State {
        Idle,
        ReadAddress,
        WriteAddress,
        WriteValue(u8),
    }

    const DATA: u16 = 0x62;
    const COMMAND: u16 = 0x66;

    impl Sim {
        fn new() -> Sim {
            Sim { regs: [0; 256], state: State::Idle, delay: 0, busy: 0, out: None, events: VecDeque::new(), stuck: false, mute: false, absent: false, status_reads: 0 }
        }
        fn answer(&mut self, v: u8) {
            if !self.mute {
                self.out = Some(v);
            }
        }
    }

    impl Ports for Sim {
        fn inb(&mut self, port: u16) -> u8 {
            if self.absent {
                return 0xFF;
            }
            match port {
                COMMAND => {
                    self.status_reads += 1;
                    if self.busy > 0 && !self.stuck {
                        self.busy -= 1;
                    }
                    let ibf = if self.busy > 0 || self.stuck { IBF } else { 0 };
                    // An answer shows only once the byte before it is taken.
                    let obf = if ibf == 0 && self.out.is_some() { OBF } else { 0 };
                    let evt = if self.events.is_empty() { 0 } else { SCI_EVT };
                    ibf | obf | evt
                }
                DATA => self.out.take().unwrap_or(0),
                _ => panic!("port {port:#x}"),
            }
        }

        fn outb(&mut self, port: u16, value: u8) {
            assert!(self.busy == 0 && !self.stuck, "a byte written with IBF set: the protocol broken");
            self.busy = self.delay;
            match (port, self.state) {
                (COMMAND, _) => match value {
                    RD_EC => self.state = State::ReadAddress,
                    WR_EC => self.state = State::WriteAddress,
                    QR_EC => {
                        let q = self.events.pop_front().unwrap_or(0);
                        self.answer(q);
                        self.state = State::Idle;
                    }
                    other => panic!("command {other:#x}"),
                },
                (DATA, State::ReadAddress) => {
                    let v = self.regs[usize::from(value)];
                    self.answer(v);
                    self.state = State::Idle;
                }
                (DATA, State::WriteAddress) => self.state = State::WriteValue(value),
                (DATA, State::WriteValue(address)) => {
                    self.regs[usize::from(address)] = value;
                    self.state = State::Idle;
                }
                (DATA, State::Idle) => panic!("a data byte with no command"),
                _ => panic!("port {port:#x}"),
            }
        }
    }

    fn ec() -> Ec {
        Ec { spins: 1000, ..Ec::new(DATA, COMMAND) }
    }

    #[test]
    fn reads_and_writes_bytes_and_wider() {
        let mut sim = Sim::new();
        let mut ec = ec();
        sim.regs[0x30] = 0x2D; // 45 °C
        assert_eq!(ec.read(&mut sim, 0x30), Ok(0x2D));
        ec.write(&mut sim, 0x40, 0x7F).unwrap();
        assert_eq!(sim.regs[0x40], 0x7F);
        sim.regs[0x50] = 0x30;
        sim.regs[0x51] = 0x75; // 0x7530: 30000
        assert_eq!(ec.region_read(&mut sim, 0x50, 16), Ok(30000));
        ec.region_write(&mut sim, 0x60, 32, 0x1122_3344).unwrap();
        assert_eq!(sim.regs[0x60..0x64], [0x44, 0x33, 0x22, 0x11]);
        assert_eq!(ec.region_read(&mut sim, 0xFF, 16), Err(Error::Address), "past the 256 bytes");
        assert_eq!(ec.counts.reads, 3 + 1);
    }

    #[test]
    fn a_slow_ec_is_waited_for() {
        let mut sim = Sim::new();
        sim.delay = 200; // status reads before each byte is taken
        sim.regs[7] = 99;
        let mut ec = ec();
        assert_eq!(ec.read(&mut sim, 7), Ok(99));
        ec.write(&mut sim, 8, 5).unwrap();
        assert_eq!(sim.regs[8], 5);
        assert!(sim.status_reads > 3 * 200, "it waited: {}", sim.status_reads);
    }

    #[test]
    fn a_stuck_ec_times_out_then_is_dead() {
        let mut sim = Sim::new();
        sim.stuck = true;
        let mut ec = ec();
        assert_eq!(ec.read(&mut sim, 1), Err(Error::Timeout("the EC to take the read command")));
        assert!(!ec.is_dead(), "one timeout is not death");
        assert!(ec.read(&mut sim, 1).is_err());
        assert!(ec.read(&mut sim, 1).is_err());
        assert!(ec.is_dead(), "{FAILS_MAX} in a row");
        let before = sim.status_reads;
        assert_eq!(ec.read(&mut sim, 1), Err(Error::Dead));
        assert_eq!(sim.status_reads, before, "a dead EC costs nothing");
        assert_eq!(ec.counts.timeouts, 3);
    }

    #[test]
    fn a_mute_ec_times_out_on_the_answer_and_a_late_byte_is_flushed() {
        let mut sim = Sim::new();
        sim.mute = true;
        let mut ec = ec();
        assert_eq!(ec.read(&mut sim, 1), Err(Error::Timeout("the EC's answer to a read")));
        // It answers late: the next read must not take that byte for
        // its own answer.
        sim.mute = false;
        sim.out = Some(0xEE);
        sim.regs[2] = 0x22;
        assert_eq!(ec.read(&mut sim, 2), Ok(0x22));
        assert!(!ec.is_dead(), "a success after a timeout starts the count again");
    }

    #[test]
    fn no_ec_at_the_ports() {
        let mut sim = Sim::new();
        sim.absent = true;
        let mut ec = ec();
        assert_eq!(ec.probe(&mut sim), Err(0xFF));
        assert!(ec.is_dead());
        assert_eq!(ec.read(&mut sim, 0), Err(Error::Dead));
    }

    #[test]
    fn queries_are_answered_in_order_then_none() {
        let mut sim = Sim::new();
        sim.delay = 3;
        sim.events.extend([0x50, 0x0A]);
        let mut ec = ec();
        assert_eq!(ec.query(&mut sim), Ok(Some(0x50)));
        assert_eq!(ec.query(&mut sim), Ok(Some(0x0A)));
        assert_eq!(ec.query(&mut sim), Ok(None), "SCI_EVT clear: no command sent");
        assert_eq!(query_method("\\_SB_.PCI0.LPCB.EC0_", 0x0A), "\\_SB_.PCI0.LPCB.EC0_._Q0A");
    }

    /// The fake SSDT with an EC (testdata/README.md): the AML reads its
    /// thermal zone's _TMP and its battery's _BST through the region,
    /// through the protocol, from the simulated EC's registers.
    #[test]
    fn aml_reads_through_the_ec() {
        const TABLE: &[u8] = include_bytes!("../testdata/ssdt-ec.aml");
        let mut sim = Sim::new();
        sim.delay = 5;
        sim.regs[0] = 45; // TMPC: 45 °C
        sim.regs[2..4].copy_from_slice(&12345u16.to_le_bytes()); // BRMC
        let mut board = Board { ec: None, ports: sim };
        let mut aml = aml::Interpreter::new();
        aml.load(TABLE, &mut board).unwrap();
        let (path, ports) = find(&mut aml, &mut board).expect("the EC device");
        assert_eq!((path.as_str(), ports), ("\\_SB_.EC0_", Some((0x62, 0x66))));

        // Before the EC is connected, a region read is refused cleanly.
        let zone = crate::acpi_thermal::read(&mut aml, "\\_TZ_.TZ00", &mut board);
        assert_eq!(zone.temperature, None);

        board.ec = Some(ec());
        assert_eq!(connect(&mut aml, &path, &mut board), Ok(true));
        assert_eq!(aml.evaluate("\\_SB_.EC0_.ECOK", &[], &mut board), Ok(aml::Object::Integer(1)), "_REG ran");
        let zone = crate::acpi_thermal::read(&mut aml, "\\_TZ_.TZ00", &mut board);
        assert_eq!(zone.temperature, Some(45 * 10 + 2732));
        let battery = crate::acpi_battery::read(&mut aml, "\\_SB_.BAT0", &mut board);
        assert_eq!(battery.remaining, Some(12345));

        // An event: SCI_EVT, the query, its _Q50 run.
        board.ports.events.push_back(0x50);
        let q = board.ec.as_mut().unwrap().query(&mut board.ports).unwrap().unwrap();
        aml.evaluate(&query_method(&path, q), &[], &mut board).unwrap();
        assert_eq!(aml.evaluate("\\_SB_.EC0_.QHIT", &[], &mut board), Ok(aml::Object::Integer(1)), "_Q50 ran");

        // The EC dies mid-way: the zone is unreadable, nothing hangs.
        board.ports.stuck = true;
        for _ in 0..FAILS_MAX {
            assert_eq!(crate::acpi_thermal::read(&mut aml, "\\_TZ_.TZ00", &mut board).temperature, None);
        }
        assert!(board.ec.as_ref().unwrap().is_dead());
    }

    #[test]
    fn the_ecdt_and_crs_give_the_ports() {
        let mut t = std::vec![0u8; 65];
        t[..4].copy_from_slice(b"ECDT");
        t[36] = 1; // EC_CONTROL in I/O space
        t[40] = 0x66;
        t[48] = 1;
        t[52] = 0x62;
        t.extend_from_slice(b"\\_SB.PCI0.LPCB.EC0\0");
        assert_eq!(ecdt(&t), Some((0x62, 0x66, "\\_SB.PCI0.LPCB.EC0".into())));
        t[36] = 0; // memory: not this protocol
        assert_eq!(ecdt(&t), None);
        let crs = [aml::resource::Resource::Io { min: 0x62, max: 0x62, align: 0, length: 1 }, aml::resource::Resource::Io { min: 0x66, max: 0x66, align: 0, length: 1 }];
        assert_eq!(ports_from_resources(&crs), Some((0x62, 0x66)));
        assert_eq!(ports_from_resources(&crs[..1]), None);
    }

    /// prt-2: a PCI_Config region reaches the board's ports' hooks -
    /// refused where they give nothing (the default), as before.
    #[test]
    fn pci_config_regions_go_to_the_ports_hooks() {
        use aml::Host;
        #[derive(Default)]
        struct Config {
            written: std::vec::Vec<(u64, u8, u64)>,
        }
        impl Ports for Config {
            fn inb(&mut self, _port: u16) -> u8 {
                0xFF
            }
            fn outb(&mut self, _port: u16, _value: u8) {}
            fn pci_read(&mut self, address: u64, bits: u8) -> Option<u64> {
                // Only 00:1f.0's PIRQ registers, as one window would give.
                (address >> 12 == 0x1F << 3 && bits == 8).then_some(0x80)
            }
            fn pci_write(&mut self, address: u64, bits: u8, value: u64) -> Option<()> {
                (address >> 12 == 0x1F << 3).then(|| self.written.push((address, bits, value)))
            }
            fn pci_may_write(&mut self, address: u64, _bits: u8) -> bool {
                address >> 12 == 0x1F << 3
            }
        }
        let lpc = 0x1F << 15 | 0x60;
        let mut board = Board { ec: None, ports: Config::default() };
        assert_eq!(board.read(aml::space::PCI_CONFIG, lpc, 8).ok(), Some(0x80));
        assert!(board.write(aml::space::PCI_CONFIG, lpc | 1, 8, 0x0B).is_ok());
        assert_eq!(board.ports.written, [(lpc | 1, 8, 0x0B)]);
        let other = 2 << 15 | 0x60;
        assert!(matches!(board.write(aml::space::PCI_CONFIG, other, 8, 1), Err(aml::Error::Host(aml::space::PCI_CONFIG))), "no window there");
        // A board whose ports have no hooks refuses, as before prt-2.
        let mut plain = Board { ec: None, ports: Sim::new() };
        assert!(plain.read(aml::space::PCI_CONFIG, lpc, 8).is_err());
        assert!(plain.write(aml::space::PCI_CONFIG, lpc, 8, 1).is_err());
        // k13-pci-1: asked ahead, the same answers - and the EC's space
        // is never refused ahead.
        assert!(board.may_write(aml::space::PCI_CONFIG, lpc, 8) && !board.may_write(aml::space::PCI_CONFIG, other, 8));
        assert!(!plain.may_write(aml::space::PCI_CONFIG, lpc, 8));
        assert!(plain.may_write(aml::space::EMBEDDED_CONTROL, 0, 8));
    }
}
