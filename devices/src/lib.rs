//! The device manager's table (K76, journal entry 260): which driver
//! takes which device, how much DMA memory its device gets, and how many
//! devices of a kind are driven.
//!
//! Until K76 these were three things in init: a chain of `if`s for PCI
//! devices, another `match` for virtio devices in memory (AArch64), and
//! `DRIVER_DMA_PAGES`. Now they are this one table, which init asks, and
//! which the host tests check: adding a driver is a row here.
//!
//! What a row matches:
//! - a PCI function by its vendor and device numbers (virtio's ids, an
//!   Intel card's model), or by its class, subclass and interface (any
//!   AHCI, NVMe or xHCI controller);
//! - a virtio device in memory by its kind (AArch64's, from the device
//!   tree), of either interface - legacy (version 1) or modern (2).
//!
//! The first row that matches wins, so the more particular rows come
//! first. A device no row matches gets no driver, and init gives its
//! handles back.

#![no_std]

extern crate alloc;

/// USB selective suspend's policy, power to the bus (usb-suspend-1).
pub mod usb_power;

pub mod hibernate;
pub mod power;
/// Runtime D3hot of idle devices, its policy and its table (K83, big-pm-1).
pub mod runtime_pm;
pub mod acpi_backlight;
pub mod acpi_regions;
pub mod igd_opregion;
/// Mode setting, the same for every display driver (k217-kms-1).
pub mod kms;
/// Intel's display engine, generation 9 and on (k217-kms-1): `igfx`'s.
pub mod intel_display;
pub mod acpi_battery;
pub mod acpi_cstate;
pub mod cpu_policy;
pub mod acpi_pstate;
pub mod acpi_cppc;
pub mod acpi_notify;
pub mod idle_stats;
pub mod power_time;
pub mod savings;
pub mod acpi_ec;
pub mod acpi_gpe;
pub mod acpi_lid;
pub mod i2c_hid;
pub mod acpi_pins;
pub mod acpi_power;
pub mod acpi_sleep;
pub mod acpi_thermal;
pub mod acpi_wake;
pub mod suspend_hold;
pub mod pin_retry;
pub mod route_answer;
/// Packaged drivers (ddk-1): the declarations, matching, the classes.
pub mod packaged;
/// The table's reader and its rules (K76, k76-devmgr-1).
pub mod table;

/// A service file's grant lines as init hands them over, for the tests
/// that pin where a program reads a handle (K76 step 2): a file of places
/// (`instances KIND`) as its place `place` (from 1) - `$n` that place's
/// suffix - and an `each KIND FROM LINE` line once per place from FROM to
/// the table's count, as servicefile::expand does.
#[cfg(test)]
pub(crate) fn grant_lines(program: &str, place: usize) -> alloc::vec::Vec<alloc::string::String> {
    grant_lines_with(program, place, Kind::most)
}

/// `grant_lines` with each kind's count from `most` - a table with fewer
/// places than the real one (`kind usb 3`).
#[cfg(test)]
pub(crate) fn grant_lines_with(program: &str, place: usize, most: impl Fn(Kind) -> usize) -> alloc::vec::Vec<alloc::string::String> {
    extern crate std;
    use alloc::string::{String, ToString};
    let path = std::format!("{}/../user/services/{program}.service", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let suffix = |n: usize| if n <= 1 { String::new() } else { n.to_string() };
    let placed = text.lines().any(|line| line.trim().starts_with("instances "));
    let mut grants = alloc::vec::Vec::new();
    for line in text.lines().map(|line| line.split('#').next().unwrap_or("").trim()) {
        let words: alloc::vec::Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["each", kind, from, "grant", ..] => {
                let kind = Kind::named(kind).expect("a kind");
                for n in from.parse::<usize>().expect("FROM")..=most(kind) {
                    grants.push(words[3..].join(" ").replace("$n", &suffix(n)));
                }
            }
            ["grant", ..] if placed => grants.push(line.replace("$n", &suffix(place))),
            ["grant", ..] => grants.push(line.to_string()),
            _ => {}
        }
    }
    grants
}

/// What a driver is to the rest of the system: the service it stands
/// in for. init wires each kind to its clients (fs to the disk, net to
/// the card, display to the inputs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A disk: blk (virtio), ahci (SATA), nvme, sdhci (an SD card). The first is the
    /// system's; the others (on PCI, up to TARGETS) are where K12's
    /// installer may put TheTaaJ.
    Disk,
    /// The network card: nic (virtio), e1000 (Intel), i219 (Intel's
    /// chipset Ethernet, K5).
    Card,
    /// An xHCI controller, and the keyboards, mice and sticks on it.
    Usb,
    /// A virtio GPU, for a machine whose firmware gave no screen; and
    /// QEMU's standard VGA, whose mode can be changed (K217).
    Gpu,
    /// A virtio keyboard, mouse or tablet (AArch64's).
    Input,
    /// An Intel HD Audio controller: the sound card (K47).
    Audio,
    /// A device only tests have: QEMU's "edu", whose driver checks DMA
    /// through the IOMMU (K27, K80) and says how it went.
    Test,
    /// A virtio console (K280): where the log service writes the
    /// system's log under a hypervisor, instead of COM1.
    Console,
}

impl Kind {
    /// Every kind, in order: `Taken`'s counts are sized by it. Written out
    /// by hand once as `[usize; 7]`, which a new kind (Console, K280)
    /// overran - init panicked at its first device (vconsole-2's bug 4).
    pub const ALL: [Kind; 8] = [Kind::Disk, Kind::Card, Kind::Usb, Kind::Gpu, Kind::Input, Kind::Audio, Kind::Test, Kind::Console];

    /// How many devices of this kind are driven: the first ones found -
    /// the table's `kind` line (drivers.table says why each count). Disks:
    /// fs takes the first, and the TARGETS after it are the installer's
    /// (K12); two cards, two networks for net (K57); two USB controllers
    /// (K76); a virtio GPU and a standard VGA (K217); up to four inputs,
    /// which one `hid` drives together.
    pub const fn most(self) -> usize {
        TABLE.most(self)
    }

    /// The kind of this name (the table's), if there is one.
    pub const fn named(name: &str) -> Option<Kind> {
        table::kind_named(name)
    }

    /// Its name in the table's `kind` and `driver` lines.
    pub const fn name(self) -> &'static str {
        match self {
            Kind::Disk => "disk",
            Kind::Card => "card",
            Kind::Usb => "usb",
            Kind::Gpu => "gpu",
            Kind::Input => "input",
            Kind::Audio => "audio",
            Kind::Test => "test",
            Kind::Console => "console",
        }
    }
}

/// How many disks besides the system's are driven, for the installer
/// to choose among (K12, K76's "several devices of a kind"). A PC has
/// one or two; three leaves room for a stick and a second SSD.
pub const TARGETS: usize = 3;

/// The name a target disk is reached by: "install.disk" for the first
/// (as before K76's several), "install.disk.2" and so on after it.
pub const fn target_name(number: usize) -> &'static str {
    match number {
        0 => "install.disk",
        1 => "install.disk.2",
        _ => "install.disk.3",
    }
}

/// How a row matches a device (`drivers.table`'s MATCH words).
#[derive(Debug, Clone, Copy)]
pub enum Match {
    /// `pci-ids`: a PCI function with this vendor, and one of these
    /// device numbers.
    PciIds(u16, table::Ids),
    /// `pci-class`: a PCI function of this class, subclass and interface.
    PciClass(u8, u8, u8),
    /// `pci-subclass`: a PCI function of this class and subclass, any
    /// interface: HD Audio controllers say 0, or 0x80 for a vendor's own
    /// (K47).
    PciSubclass(u8, u8),
    /// `pci-list`: a PCI function in a driver's own list of models
    /// (intel-display: Intel's built-in graphics, k217-kms-1).
    PciList(table::List),
    /// `mmio`: a virtio device in memory of this kind, version 1 or 2.
    Mmio(u32),
    /// `dt`: a device-tree node (AArch64's and RISC-V's boards) whose
    /// `compatible` list names this, as "vendor,device" (K76 step 2).
    /// Not virtio's own "virtio,mmio": those are matched by their kind.
    Dt(&'static str),
}

/// One row: a driver and what it takes.
#[derive(Debug, Clone, Copy)]
pub struct Driver {
    /// The program, by name.
    pub name: &'static str,
    pub kind: Kind,
    /// How many pages of DMA memory its device gets. Each driver says in
    /// its source where in them its queues and buffers lie. Pages of
    /// abi::PAGE_SIZE_MIN, as every `*_PAGES` here, so the layouts are
    /// known when built; init asks the kernel for as many bytes in the
    /// machine's own pages (`in_pages_of`, K161).
    pub dma_pages: u64,
    pub matches: Match,
}

/// A PCI function, as the kernel describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pci {
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
    pub interface: u8,
}

/// The most DMA memory a device may have: what the GPU's driver gets,
/// for the screen's pixels.
pub const GPU_DMA_PAGES: u64 = abi::device::DMA_PAGES_MAX;

/// The GPU's screens besides (K232): as much as a display controller may
/// have, in pieces - two 2560x1600 monitors.
pub const GPU_SCREEN_PAGES: u64 = abi::device::SCREENS_PAGES_MAX;
/// The size an output with no monitor's own size gets when it is turned
/// on (the display's Ctrl+Alt+P): the most common, 1024x768.
pub const GPU_ADDED_SIZE: (u32, u32) = (1024, 768);

/// blk's DMA memory: 9 pages of queue and headers, then 128 KiB for each
/// of the 8 requests it has in flight at most (K10,
/// `taaj::block_service::DEPTH_MAX`) - 1 MiB, a little over half of what
/// may be asked for at once (abi::device::DMA_PAGES_MAX).
pub const BLK_DMA_PAGES: u64 = 9 + 8 * 32;

/// nvme's DMA memory: room for 8 commands in flight (K10).
pub const NVME_DMA_PAGES: u64 = (nvme::layout::needed_for(8) / nvme::layout::PAGE) as u64;

/// sdhci's DMA memory (K220): a page for the ADMA2 table, then the most
/// one request moves (128 KiB) - one command at a time.
pub const SDHCI_DMA_PAGES: u64 = sdhci::layout::needed(256 * sdhci::BLOCK).div_ceil(4096) as u64;

/// ahci's DMA memory: the command list, received FIS and 8 command
/// tables in one page, then 128 KiB for each of 8 NCQ commands in flight
/// (K9) - 257 pages. A disk without NCQ uses the first 128 KiB.
pub const AHCI_DMA_PAGES: u64 = (ahci::layout::needed_for(8) / 4096) as u64;

/// nic's DMA memory (the virtio card, K228 steps 2 and 3): its two
/// queues' 64 KiB, then 256 receive and 256 transmit buffers of 2 KiB -
/// 1088 KiB.
pub const NIC_DMA_PAGES: u64 = (2 * 0x8000 + (256 + 256) * 2048) / 4096;

/// vconsole's DMA memory (K280): its queue's two pages and its buffers.
pub const VCONSOLE_DMA_PAGES: u64 = 2 + (virtio::console::SLOTS * virtio::console::SLOT_SIZE / 4096) as u64;

/// e1000's and the I219's DMA memory (K5): two descriptor rings (a page
/// each), and a buffer of 2048 bytes for each descriptor
/// (e1000/src/lib.rs, `layout`): 256 each way since net-fast-1.
pub const E1000_DMA_PAGES: u64 = e1000::layout::NEEDED.div_ceil(e1000::layout::PAGE) as u64;

/// igb's (igb-1, K308): e1000's layout - two rings of 256 advanced
/// descriptors, a page each, and a 2 KiB buffer for each descriptor
/// (igb/src/lib.rs, `layout`).
pub const IGB_DMA_PAGES: u64 = igb::layout::NEEDED.div_ceil(igb::layout::PAGE) as u64;

/// rtl8168's (K6): its rings and buffers (rtl8168/src/lib.rs, `layout`).
pub const RTL8168_DMA_PAGES: u64 = rtl8168::layout::NEEDED.div_ceil(rtl8168::layout::PAGE) as u64;

/// usb's, an xHCI controller's: five pages of its own, four for each
/// device, up to 32 scratchpad pages (usb/src/xhci.rs, `layout`). The
/// sticks' buffer is memory of its own since K78: `USB_STICK_BUFFER_PAGES`.
pub const USB_DMA_PAGES: u64 = usb::xhci::layout::STORAGE_CBW.div_ceil(usb::xhci::layout::PAGE) as u64;

/// audio's, HD Audio (K47, K48): two rings - the output's, then the
/// input's - each its buffer descriptor list's page and 16 pages (64 KiB,
/// a third of a second at 44.1 kHz stereo; hda/src/lib.rs, `Player`).
pub const AUDIO_DMA_PAGES: u64 = 2 * (1 + 16);

/// vsound's, virtio-snd (K127): four queues of two pages, a page for
/// control messages and events, eight transmit (small-audio-1: 40 ms of
/// 5 ms periods in hand; four until then) and four receive slots of
/// 16 KiB - user/src/bin/vsound.rs's `DMA_NEEDED`, which asserts it is 57
/// pages (a binary: this crate cannot name it).
pub const VSOUND_DMA_PAGES: u64 = 57;

/// The drivers' manifest (K76, k76-devmgr-1): devices/drivers.table,
/// read when this crate is built. Its comments say what each row is.
pub const TABLE_TEXT: &str = include_str!("../drivers.table");

/// The table, read and checked when the crate is built: a table that
/// cannot be read, or that disagrees with a driver's layout or init's
/// places (`table::check`), stops the build with the reason.
pub const TABLE: table::Table = match table::parse(TABLE_TEXT) {
    Ok(table) => match table::check(&table) {
        Ok(()) => table,
        Err(error) => panic!("{}", error.what),
    },
    Err(error) => panic!("{}", error.what),
};

// A row that cannot be read: the build stops twice, once on the reason
// (TABLE, above) and once here on the line itself.
const _: () = if let Err(error) = table::parse(TABLE_TEXT) {
    if error.line > 0 {
        panic!("{}", table::line_of(TABLE_TEXT, error.line));
    }
};

/// The drivers, the more particular first: the table's rows.
pub const DRIVERS: &[Driver] = TABLE.rows();

/// QEMU's "edu" device (hw/misc/edu.c).
pub const EDU_VENDOR: u16 = 0x1234;
pub const EDU_DEVICE: u16 = 0x11e8;
/// QEMU's standard VGA and bochs-display (the same vendor as edu's).
pub const BOCHS_DEVICE: u16 = 0x1111;

impl Match {
    fn pci(&self, pci: &Pci) -> bool {
        match *self {
            Match::PciIds(vendor, ids) => pci.vendor == vendor && ids.contains(pci.device),
            Match::PciClass(class, subclass, interface) => (pci.class, pci.subclass, pci.interface) == (class, subclass, interface),
            Match::PciSubclass(class, subclass) => (pci.class, pci.subclass) == (class, subclass),
            Match::PciList(table::List::IntelCard) => e1000::model(pci.vendor, pci.device).is_some(),
            Match::PciList(table::List::IntelI219) => e1000::pch::i219(pci.vendor, pci.device).is_some(),
            Match::PciList(table::List::LpssI2c) => pci.vendor == hid::designware::lpss::VENDOR && hid::designware::lpss::IDS.contains(&pci.device),
            Match::PciList(table::List::IntelDisplay) => pci.class == 3 && intel_display::generation(pci.vendor, pci.device).is_some(),
            Match::Mmio(_) | Match::Dt(_) => false,
        }
    }

    fn mmio(&self, kind: u32, version: u32) -> bool {
        matches!(*self, Match::Mmio(k) if k == kind) && matches!(version, 1 | 2)
    }
}

/// The driver for a PCI function, if there is one.
pub fn for_pci(pci: &Pci) -> Option<&'static Driver> {
    DRIVERS.iter().find(|driver| driver.matches.pci(pci))
}

/// The driver for a virtio device in memory of `kind`, speaking
/// `version` of the interface, if there is one. A virtio device on
/// s390x's channel subsystem comes the same way, its version
/// `abi::MmioDeviceInfo::VERSION_CHANNEL` (k172-3): only the drivers in
/// `CHANNEL_DRIVERS` speak virtio-ccw.
pub fn for_mmio(kind: u32, version: u32) -> Option<&'static Driver> {
    if version == abi::MmioDeviceInfo::VERSION_CHANNEL {
        return DRIVERS.iter().find(|driver| CHANNEL_DRIVERS.contains(&driver.name) && driver.matches.mmio(kind, 2));
    }
    DRIVERS.iter().find(|driver| driver.matches.mmio(kind, version))
}

/// The drivers that set their device up with channel commands too
/// (virtio::ccw): blk, and nic (k172-4).
pub const CHANNEL_DRIVERS: &[&str] = &["blk", "nic"];

/// The driver for a device-tree node whose `compatible` property is
/// `compatible` - its strings each ended by a NUL, the most particular
/// first, as the tree holds them (K76 step 2). The node's first string a
/// row names wins, whatever the rows' order: "brcm,bcm2711-xhci" then
/// "generic-xhci" is the board's own driver if there is a row for it,
/// else the generic one - Linux's order too. None for a node no row
/// names, and for virtio's ("virtio,mmio": `for_mmio`, by its kind).
pub fn for_dt(compatible: &[u8]) -> Option<&'static Driver> {
    dt_in(DRIVERS, compatible)
}

/// `for_dt` among `rows` (a test's table too).
pub fn dt_in<'a>(rows: &'a [Driver], compatible: &[u8]) -> Option<&'a Driver> {
    compatible
        .split(|&byte| byte == 0)
        .find_map(|name| rows.iter().find(|driver| matches!(driver.matches, Match::Dt(row) if row.as_bytes() == name)))
}

/// The USB sticks' buffer (K78): DMA memory of the xHCI controller's,
/// given by init to usb, which hands it to usbstorage - a page for a
/// command and its status, 32 for the data (`usb::storage::BUFFER`).
/// Apart from the controller's own memory, so that usbstorage reaches
/// nothing of the controller's rings and contexts.
pub const USB_STICK_BUFFER_PAGES: u64 = usb::storage::BUFFER.div_ceil(4096) as u64;

/// The USB speakers' sound buffer (K240): DMA memory of the controller's
/// too, given by init to usb, which hands it to usbaudio - a page for
/// each batch of isochronous packets, and (usb-mic-1) eight more for a
/// microphone's packets (`usb::audio::BUFFER`).
pub const USB_SOUND_BUFFER_PAGES: u64 = usb::audio::BUFFER.div_ceil(4096) as u64;

/// `min_pages` pages of abi::PAGE_SIZE_MIN (the tables' unit) in pages
/// of `page_size` bytes, rounded up (K161): what init asks the kernel for.
/// The same number with 4 KiB pages; a quarter (rounded up) with 16 KiB
/// ones - not four times the memory, as the tables' numbers taken as the
/// machine's pages would have been.
pub fn in_pages_of(min_pages: u64, page_size: u64) -> u64 {
    min_pages.saturating_mul(abi::PAGE_SIZE_MIN).div_ceil(page_size.max(abi::PAGE_SIZE_MIN))
}

/// How many pages of DMA memory `driver`'s device gets: the same for
/// every row of that driver.
pub fn dma_pages(driver: &str) -> Option<u64> {
    DRIVERS.iter().find(|row| row.name == driver).map(|row| row.dma_pages)
}

/// Which devices are taken, as they are found: no more of a kind than
/// `Kind::most`.
#[derive(Debug, Default)]
pub struct Taken {
    counts: [usize; Kind::ALL.len()],
}

impl Taken {
    pub const fn new() -> Taken {
        Taken { counts: [0; Kind::ALL.len()] }
    }

    /// Takes one device of `kind`: its number among those of its kind
    /// (0 for the first), or None if there are as many as are driven.
    pub fn take(&mut self, kind: Kind) -> Option<usize> {
        let count = &mut self.counts[kind as usize];
        if *count >= kind.most() {
            return None;
        }
        *count += 1;
        Some(*count - 1)
    }

    /// Gives back what `take` took: the driver could not be given its
    /// device after all (no DMA memory).
    pub fn give_back(&mut self, kind: Kind) {
        let count = &mut self.counts[kind as usize];
        *count = count.saturating_sub(1);
    }

    pub fn count(&self, kind: Kind) -> usize {
        self.counts[kind as usize]
    }
}

/// A driver's options from the kernel's command line (nvme-apst-1): the
/// words that begin with its name and a dot, such as `nvme.apst=off`,
/// sent to it as one message `options <word> <word>...` before its
/// description. Written into `out`; its length, or 0 when the line has
/// none for this driver (then nothing is sent). Words that do not fit
/// are left out whole. `machine`: the machine's names as words
/// (`machine_words`, dmi-quirks-1), appended after the line's - sent
/// even when the line has none.
pub fn driver_options(line: &str, driver: &str, machine: &str, out: &mut [u8]) -> usize {
    const HEAD: &[u8] = b"options";
    if out.len() < HEAD.len() {
        return 0;
    }
    out[..HEAD.len()].copy_from_slice(HEAD);
    let mut n = HEAD.len();
    let ours = |word: &str| word.strip_prefix(driver).is_some_and(|rest| rest.starts_with('.') && rest.len() > 1);
    let words = line.split(' ').filter(|w| ours(w)).chain(machine.split(' ').filter(|w| w.starts_with(DMI_PREFIX)));
    for word in words {
        if n + 1 + word.len() > out.len() {
            continue;
        }
        out[n] = b' ';
        out[n + 1..n + 1 + word.len()].copy_from_slice(word.as_bytes());
        n += 1 + word.len();
    }
    if n == HEAD.len() {
        0
    } else {
        n
    }
}

/// The machine's SMBIOS names in an `options` message (dmi-quirks-1):
/// words `dmi.<key>=<value>`, Linux's DMI field names as keys.
pub const DMI_PREFIX: &str = "dmi.";

/// The four names drivers key quirks by, as Linux's `dmi_match` fields,
/// and the `machine_info` keys they come from (Track D's sysinfo-1).
pub const DMI_KEYS: [(&str, &str); 4] = [
    ("sys_vendor", "machine.maker"),
    ("product_name", "machine.product"),
    ("board_vendor", "board.vendor"),
    ("board_name", "board.name"),
];

/// `(key, value)` pairs as words for `driver_options`: `dmi.key=value`,
/// the value's spaces, `%` and anything not printable ASCII as `%XX`
/// (a word has no space). Empty values are left out.
pub fn machine_words(pairs: &[(&str, &str)]) -> alloc::string::String {
    use core::fmt::Write;
    let mut words = alloc::string::String::new();
    for (key, value) in pairs.iter().filter(|(_, v)| !v.is_empty()) {
        if !words.is_empty() {
            words.push(' ');
        }
        let _ = write!(words, "{DMI_PREFIX}{key}=");
        for &b in value.as_bytes() {
            if b > b' ' && b < 0x7F && b != b'%' {
                words.push(b as char);
            } else {
                let _ = write!(words, "%{b:02X}");
            }
        }
    }
    words
}

/// The value of `dmi.<key>` among an `options` message's words, decoded;
/// "" if absent (or not text).
pub fn dmi_value(words: &str, key: &str) -> alloc::string::String {
    let Some(encoded) = words.split(' ').find_map(|w| w.strip_prefix(DMI_PREFIX)?.strip_prefix(key)?.strip_prefix('=')) else {
        return alloc::string::String::new();
    };
    let bytes = encoded.as_bytes();
    let mut out = alloc::vec::Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| bytes.get(i + 1..i + 3)).flatten().and_then(|h| core::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    alloc::string::String::from_utf8(out).unwrap_or_default()
}

/// The words of an `options` message, None for any other message.
pub fn options_words(message: &[u8]) -> Option<&str> {
    let rest = message.strip_prefix(b"options")?;
    if !(rest.is_empty() || rest.starts_with(b" ")) {
        return None;
    }
    core::str::from_utf8(rest).ok().map(str::trim)
}

#[cfg(test)]
mod odd_tables;

#[cfg(test)]
mod tests {
    use super::*;

    /// K161: the tables' pages are 4 KiB; init asks for as many bytes in
    /// the machine's pages, never fewer, and the same at 4 KiB.
    #[test]
    fn dma_pages_in_the_machines_pages() {
        for row in DRIVERS {
            assert_eq!(in_pages_of(row.dma_pages, 4096), row.dma_pages, "{}: unchanged at 4 KiB", row.name);
            for page in [16u64 << 10, 64 << 10] {
                let pages = in_pages_of(row.dma_pages, page);
                assert!(pages * page >= row.dma_pages * 4096, "{} at {page}: room for its layout", row.name);
                assert!(pages == 0 || (pages - 1) * page < row.dma_pages * 4096, "{} at {page}: no page more than needed", row.name);
            }
        }
        assert_eq!(in_pages_of(BLK_DMA_PAGES, 16 << 10), 265_u64.div_ceil(4));
        assert_eq!(in_pages_of(1, 64 << 10), 1, "a part of a page is a page");
        assert_eq!(in_pages_of(0, 16 << 10), 0);
        assert_eq!(in_pages_of(3, 0), 3, "no page size: the smallest");
        assert_eq!(in_pages_of(u64::MAX, 4096), u64::MAX / 4096 + 1, "no overflow");
    }

    #[test]
    fn a_driver_gets_only_its_own_words_from_the_command_line() {
        let mut out = [0u8; 64];
        let n = driver_options("recovery nvme.apst=off slot=a nvmex.y=1 nvme. ahci.lpm=off nvme.other=2", "nvme", "", &mut out);
        assert_eq!(&out[..n], b"options nvme.apst=off nvme.other=2");
        assert_eq!(options_words(&out[..n]), Some("nvme.apst=off nvme.other=2"));
        assert_eq!(driver_options("recovery slot=b", "nvme", "", &mut out), 0);
        assert_eq!(driver_options("", "nvme", "", &mut out), 0);
        // A word that does not fit is left out whole.
        let mut small = [0u8; 24];
        let n = driver_options("nvme.apst=off nvme.something=long", "nvme", "", &mut small);
        assert_eq!(&small[..n], b"options nvme.apst=off");
        // Not options: a description, or a word that only begins so.
        assert_eq!(options_words(b"optionsx"), None);
        assert_eq!(options_words(b"pci..."), None);
        assert_eq!(options_words(b"options"), Some(""));
    }

    #[test]
    fn the_machines_names_travel_as_words() {
        let words = machine_words(&[("sys_vendor", "Dell Inc."), ("product_name", ""), ("board_vendor", "ASUSTeK COMPUTER INC."), ("board_name", "100% \u{e9}t\u{e9}")]);
        assert_eq!(words, "dmi.sys_vendor=Dell%20Inc. dmi.board_vendor=ASUSTeK%20COMPUTER%20INC. dmi.board_name=100%25%20%C3%A9t%C3%A9");
        let mut out = [0u8; 256];
        let n = driver_options("nvme.apst=force dmi.sys_vendor=spoofed", "nvme", &words, &mut out);
        let sent = options_words(&out[..n]).unwrap();
        assert!(sent.starts_with("nvme.apst=force dmi.sys_vendor=Dell%20Inc. "), "the command line's dmi. words are not passed: {sent}");
        assert_eq!(dmi_value(sent, "sys_vendor"), "Dell Inc.");
        assert_eq!(dmi_value(sent, "board_vendor"), "ASUSTeK COMPUTER INC.");
        assert_eq!(dmi_value(sent, "board_name"), "100% \u{e9}t\u{e9}");
        assert_eq!(dmi_value(sent, "product_name"), "");
        assert_eq!(dmi_value(sent, "board"), "", "a key is matched whole");
        // Only the machine's names: sent all the same.
        let n = driver_options("", "ahci", &words, &mut out);
        assert!(options_words(&out[..n]).unwrap().starts_with("dmi.sys_vendor="));
        assert_eq!(driver_options("", "ahci", "", &mut out), 0);
        // A broken escape is kept as it is.
        assert_eq!(dmi_value("dmi.board_name=a%2", "board_name"), "a%2");
        assert_eq!(dmi_value("dmi.board_name=a%zzb", "board_name"), "a%zzb");
    }


    fn pci(vendor: u16, device: u16, class: (u8, u8, u8)) -> Pci {
        Pci { vendor, device, class: class.0, subclass: class.1, interface: class.2 }
    }

    fn name(driver: Option<&Driver>) -> Option<&'static str> {
        driver.map(|driver| driver.name)
    }

    #[test]
    fn every_kind_of_device_in_the_tests_gets_its_driver() {
        // QEMU's: a transitional and a modern virtio disk and card, a
        // virtio GPU, an ICH9 AHCI controller, an NVMe one, qemu-xhci and
        // nec-usb-xhci, the 82540EM and 82574L.
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1001, (1, 0, 0)))), Some("blk"));
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1042, (1, 0, 0)))), Some("blk"));
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1000, (2, 0, 0)))), Some("nic"));
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1041, (2, 0, 0)))), Some("nic"));
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1050, (3, 0x80, 0)))), Some("gpu"));
        // QEMU's intel-hda, and one with a vendor's own interface (K47).
        assert_eq!(name(for_pci(&pci(0x8086, 0x2668, (4, 3, 0)))), Some("audio"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x2668, (4, 3, 0x80)))), Some("audio"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x2922, (1, 6, 1)))), Some("ahci"));
        assert_eq!(name(for_pci(&pci(0x1b36, 0x0010, (1, 8, 2)))), Some("nvme"));
        // Intel's Serial IO I2C (i2c-hid-1): Sunrise Point's and Tiger
        // Lake's; Sunrise Point's UART (0x9d27, class 07.80) is not one.
        assert_eq!(name(for_pci(&pci(0x8086, 0x9d60, (0x0C, 0x80, 0)))), Some("i2chid"));
        assert_eq!(name(for_pci(&pci(0x8086, 0xa0e8, (0x0C, 0x80, 0)))), Some("i2chid"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x9d27, (0x07, 0x80, 0)))), None);
        assert_eq!(dma_pages("i2chid"), Some(1));
        // QEMU's sdhci-pci; a Ricoh reader without DMA (interface 0).
        assert_eq!(name(for_pci(&pci(0x1b36, 0x0007, (8, 5, 1)))), Some("sdhci"));
        assert_eq!(name(for_pci(&pci(0x1180, 0xe822, (8, 5, 0)))), Some("sdhci"));
        assert_eq!(name(for_pci(&pci(0x1b36, 0x000d, (0x0c, 3, 0x30)))), Some("usb"));
        assert_eq!(name(for_pci(&pci(0x1033, 0x0194, (0x0c, 3, 0x30)))), Some("usb"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x100e, (2, 0, 0)))), Some("e1000"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x10d3, (2, 0, 0)))), Some("e1000"));
        // I219s (K5): the first (SPT's I219-LM), and Meteor Lake's.
        assert_eq!(name(for_pci(&pci(0x8086, 0x156f, (2, 0, 0)))), Some("i219"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x550a, (2, 0, 0)))), Some("i219"));
        assert_eq!(dma_pages("i219"), dma_pages("e1000"));
        // igb (igb-1): QEMU's 82576; the family's other ids listed in
        // the igb crate but not driven until each is seen working.
        assert_eq!(name(for_pci(&pci(0x8086, 0x10c9, (2, 0, 0)))), Some("igb"));
        assert_eq!(name(for_pci(&pci(0x8086, 0x1533, (2, 0, 0)))), None, "the I210: listed, not driven");
        assert_eq!(name(for_pci(&pci(0x8086, 0x1521, (2, 0, 0)))), None, "the I350: listed, not driven");
        assert_eq!(dma_pages("igb"), Some(258));
        assert_eq!(name(for_pci(&pci(0x10ec, 0x8168, (2, 0, 0)))), Some("rtl8168"));
        assert_eq!(name(for_pci(&pci(0x10ec, 0x8161, (2, 0, 0)))), Some("rtl8168"));
        // The 8169 (a PCI card, older) and RTL8139 are not this driver's.
        assert_eq!(name(for_pci(&pci(0x10ec, 0x8169, (2, 0, 0)))), None);
        assert_eq!(name(for_pci(&pci(0x10ec, 0x8139, (2, 0, 0)))), None);
        assert_eq!(dma_pages("rtl8168"), Some(26));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_BLOCK, 1)), Some("blk"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_BLOCK, 2)), Some("blk"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_NETWORK, 2)), Some("nic"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_INPUT, 1)), Some("hid"));
        // QEMU's standard VGA, and bochs-display (K217).
        assert_eq!(name(for_pci(&pci(0x1234, 0x1111, (3, 0, 0)))), Some("bochs"));
        assert_eq!(name(for_pci(&pci(0x1234, 0x1111, (3, 0x80, 0)))), Some("bochs"), "bochs-display");
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_SOUND, 2)), Some("vsound"));
        // On a channel (s390x, k172-3): blk and nic (k172-4) speak
        // virtio-ccw.
        let channel = abi::MmioDeviceInfo::VERSION_CHANNEL;
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_BLOCK, channel)), Some("blk"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_NETWORK, channel)), Some("nic"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_INPUT, channel)), None);
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_BLOCK, 3)), None, "no other version");
    }

    #[test]
    fn every_kind_can_be_taken_as_often_as_it_is_driven() {
        // Kind::ALL is every kind, each at its own place: a kind left out
        // or out of order would index past Taken's counts, or share one.
        for (place, kind) in Kind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, place);
        }
        let mut taken = Taken::new();
        for kind in Kind::ALL {
            for number in 0..kind.most() {
                assert_eq!(taken.take(kind), Some(number), "{kind:?}");
            }
            assert_eq!(taken.take(kind), None, "{kind:?}");
        }
    }

    #[test]
    fn a_virtio_console_is_vconsoles_on_either_bus() {
        // K280: QEMU's virtio-serial-pci (transitional), a modern-only
        // one, and virtio-serial-device in memory (AArch64's).
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1003, (7, 0x80, 0)))), Some("vconsole"));
        assert_eq!(name(for_pci(&pci(0x1af4, 0x1043, (7, 0x80, 0)))), Some("vconsole"));
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_CONSOLE, 2)), Some("vconsole"));
        let row = DRIVERS.iter().find(|row| row.name == "vconsole").unwrap();
        assert_eq!((row.kind, row.kind.most()), (Kind::Console, 1));
        // Its buffers and queue fit what it is given.
        assert_eq!(row.dma_pages * 4096, 2 * 4096 + (virtio::console::SLOTS * virtio::console::SLOT_SIZE) as u64);
    }

    #[test]
    fn what_has_no_driver_gets_none() {
        // The host bridge, an unknown interface version, an xHCI's class
        // with another interface (an OHCI controller; EHCI is driven
        // since K76, UHCI not yet), an Intel card the driver does not
        // know. (A virtio console was here until K280.)
        assert_eq!(name(for_pci(&pci(0x8086, 0x1237, (6, 0, 0)))), None);
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_BLOCK, 3)), None);
        assert_eq!(name(for_mmio(virtio::mmio::DEVICE_CONSOLE, 3)), None);
        assert_eq!(name(for_pci(&pci(0x106b, 0x003f, (0x0c, 3, 0x10)))), None);
        assert_eq!(name(for_pci(&pci(0x8086, 0x7020, (0x0c, 3, 0x00)))), None);
        assert_eq!(name(for_pci(&pci(0x8086, 0x24cd, (0x0c, 3, 0x20)))), Some("usb"));
        assert_eq!(name(for_pci(&pci(0x8086, 0xffff, (2, 0, 0)))), None);
    }

    #[test]
    fn dma_is_per_driver_and_the_same_on_every_row() {
        for row in DRIVERS {
            assert_eq!(dma_pages(row.name), Some(row.dma_pages), "{}'s rows disagree", row.name);
            // A dt row's device is a platform device: no DMA (platform-dev-1).
            let least = if matches!(row.matches, Match::Dt(_)) { 0 } else { 1 };
            assert!(row.dma_pages >= least && row.dma_pages <= GPU_DMA_PAGES, "{}: {} pages", row.name, row.dma_pages);
            assert!(!matches!(row.matches, Match::Dt(_)) || row.dma_pages == 0, "{}: a dt row with DMA", row.name);
        }
        assert_eq!(dma_pages("blk"), Some(BLK_DMA_PAGES));
        assert_eq!(dma_pages("ahci"), Some(257));
        assert_eq!(dma_pages("sdhci"), Some(33));
        // The controller's own; the sticks' buffer is apart since K78.
        assert_eq!(dma_pages("usb"), Some(5 + 16 * 4 + 32));
        assert_eq!(USB_STICK_BUFFER_PAGES, 33);
        assert_eq!(USB_SOUND_BUFFER_PAGES, 24, "16 to play from, 8 to record into (usb-mic-1)");
        assert_eq!(dma_pages("audio"), Some(34));
        assert_eq!(dma_pages("vsound"), Some(57));
        // 16 pages of queues, 128 of receive and 128 of transmit buffers.
        assert_eq!(dma_pages("nic"), Some(272));
        assert_eq!(dma_pages("shell"), None);
    }

    #[test]
    fn the_system_disk_and_three_more_are_driven() {
        let mut taken = Taken::new();
        for n in 0..1 + TARGETS {
            assert_eq!(taken.take(Kind::Disk), Some(n));
        }
        assert_eq!(taken.take(Kind::Disk), None, "a fifth disk gets no driver");
        assert_eq!([target_name(0), target_name(1), target_name(2)], ["install.disk", "install.disk.2", "install.disk.3"]);
    }

    #[test]
    fn the_first_of_a_kind_is_driven_and_inputs_up_to_four() {
        let mut taken = Taken::new();
        assert_eq!(taken.take(Kind::Disk), Some(0));
        assert_eq!(taken.take(Kind::Disk), Some(1), "a second disk: the installer's (K12)");
        assert_eq!(taken.take(Kind::Card), Some(0));
        assert_eq!(taken.take(Kind::Card), Some(1), "a second card: a second network (K57)");
        assert_eq!(taken.take(Kind::Card), None);
        // One of each of the rest.
        assert_eq!((taken.take(Kind::Audio), taken.take(Kind::Audio)), (Some(0), None));
        // Four USB controllers (K76 step 2; two until then).
        assert_eq!((taken.take(Kind::Usb), taken.take(Kind::Usb), taken.take(Kind::Usb)), (Some(0), Some(1), Some(2)));
        assert_eq!((taken.take(Kind::Usb), taken.take(Kind::Usb)), (Some(3), None));
        // Two screens: a virtio GPU and a standard VGA (K217).
        assert_eq!((taken.take(Kind::Gpu), taken.take(Kind::Gpu), taken.take(Kind::Gpu)), (Some(0), Some(1), None));
        for n in 0..4 {
            assert_eq!(taken.take(Kind::Input), Some(n));
        }
        assert_eq!(taken.take(Kind::Input), None);
        taken.give_back(Kind::Disk);
        assert_eq!(taken.take(Kind::Disk), Some(1), "a disk given back is free again");
        assert_eq!(taken.take(Kind::Card), None, "one card: net takes one");
        assert_eq!(taken.count(Kind::Input), 4);
    }
}

/// usbstorage's startup handles (K76 step 2): the other controllers'
/// links from OTHERS_AT, one per place after the first (usbstorage.service's
/// `each usb 2`), then the system disk's `disk.in` and `disk.look.in`.
pub mod usbstorage {
    /// The second controller's link.
    pub const OTHERS_AT: u64 = 4;

    /// Where `disk.in` is with `most` USB places: after the `most - 1`
    /// other controllers' links.
    pub const fn disk_handle(most: usize) -> u64 {
        OTHERS_AT + most as u64 - 1
    }

    /// With the device table's count: what usbstorage reads.
    pub const DISK_HANDLE: u64 = disk_handle(crate::Kind::Usb.most());
    /// How many other controllers' links it has: the table's places
    /// after the first - fewer than controllers::MOST - 1 with `kind usb
    /// 3`, and those handles past them are the disk's.
    pub const OTHERS: usize = crate::Kind::Usb.most() - 1;

    #[cfg(test)]
    mod tests {
        use super::*;

        /// review of k76-devmgr-2, bug 1: with fewer places than
        /// controllers::MOST (`kind usb 3`, which the table accepts),
        /// `disk.in` and `disk.look.in` move down - usbstorage must read
        /// them where the file puts them, or it serves the read-only
        /// channel as the writable disk.
        #[test]
        fn usbstorage_reads_the_disk_where_its_file_puts_it_for_every_count() {
            for most in 1..=usb::class::controllers::MOST {
                let grants = crate::grant_lines_with("usbstorage", 1, |kind| if kind == crate::Kind::Usb { most } else { kind.most() });
                let place = |name: &str| grants.iter().position(|line| line.split_whitespace().nth(1) == Some(name)).map(|p| p as u64);
                assert_eq!(place("disk.in"), Some(disk_handle(most)), "disk.in with {most} USB places");
                assert_eq!(place("disk.look.in"), Some(disk_handle(most) + 1), "disk.look.in with {most} USB places");
                assert_eq!(place("usbstorage.link2").unwrap_or(OTHERS_AT), OTHERS_AT);
            }
        }
    }
}
