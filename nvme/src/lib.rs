//! NVM Express: how a PCIe SSD talks to the CPU.
//!
//! SATA and AHCI were made for spinning disks: one queue of 32 commands,
//! and registers the driver reads on every command. NVMe was made for
//! flash, which can do many things at once: up to 65535 queues of up to
//! 65536 commands each, all in memory, and only one register write per
//! command - a "doorbell". Most PCs from the last ten years boot from an
//! NVMe SSD; QEMU has one too (`-device nvme`).
//!
//! How it works:
//!
//!   - Registers in memory (BAR 0): capabilities (CAP), configuration
//!     (CC: on/off, entry sizes), status (CSTS: ready, fatal), where the
//!     admin queues are (AQA, ASQ, ACQ); from 0x1000 on, the doorbells.
//!   - Queues in memory, in pairs. A submission queue (SQ) is a ring of
//!     64-byte commands the driver writes; a completion queue (CQ) is a
//!     ring of 16-byte answers the controller writes. The driver tells
//!     the controller "the SQ's tail is now n" through the SQ's tail
//!     doorbell, and "I have read the CQ up to n" through the CQ's head
//!     doorbell.
//!   - How does the driver know an answer is new? Each one carries a
//!     *phase* bit. The CQ starts zeroed; the controller writes answers
//!     with phase 1 on its first trip round the ring, 0 on the second,
//!     and so on. An entry whose phase is the one expected is new.
//!   - Queue pair 0 is the admin queue: commands about the controller -
//!     "who are you" (IDENTIFY), "make me an I/O queue". Reads and writes
//!     go through I/O queues the driver creates with admin commands.
//!   - Data is named by PRPs (physical region pages): PRP1 is where the
//!     data starts, PRP2 the second page - or, when there are more than
//!     two, the address of a list of the rest.
//!   - Disks are *namespaces*: a controller may divide its flash into
//!     several, numbered from 1. Each has its own size and block size.
//!
//! This crate is everything that is not a system call: the register map,
//! the layouts, the commands, reading IDENTIFY answers, and `Disk`, the
//! sequence that drives one namespace - written against `Bus`, so the
//! whole of it is tested on the host against a simulated controller
//! (`tests.rs`). The program that drives a real one is
//! `user/src/bin/nvme.rs`.
//!
//! Several commands in flight (K10), in up to QUEUES_MAX I/O queue
//! pairs (K79): one per CPU the driver has an interrupt for, each
//! completion queue raising an MSI-X vector of its own, which the kernel
//! sends to a CPU of its own. Slot n's commands go to queue n % queues;
//! commands started start to finish (`transfer`, `flush`) to the first.
//!
//! Namespaces of 4 KiB blocks (K8) are served as 512-byte sectors, like
//! every other disk: a request that does not cover whole blocks reads
//! the blocks at its ends first, and keeps the bytes it was not asked
//! to write (`transfer`). Before the machine is switched off the driver
//! tells the controller (`shut_down`, K8): it then writes out what it
//! keeps in its own memory - the mapping tables of its flash - and an
//! SSD that was told needs no long check at the next power-on.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

#[cfg(test)]
mod tests;

/// The PCI class of an NVMe controller: mass storage (01), non-volatile
/// memory (08), NVM Express (programming interface 02). Any vendor's.
pub const CLASS: u8 = 0x01;
pub const SUBCLASS: u8 = 0x08;
pub const INTERFACE: u8 = 0x02;

/// The controller's registers: offsets into BAR 0.
pub mod reg {
    /// Capabilities, 64 bits: queue size limit, timeout, doorbell
    /// stride, command sets, page sizes.
    pub const CAP: usize = 0x00;
    /// Version: major in bits 31:16, minor 15:8.
    pub const VS: usize = 0x08;
    /// Configuration: enable, command set, page size, entry sizes.
    pub const CC: usize = 0x14;
    /// Status: ready, fatal.
    pub const CSTS: usize = 0x1C;
    /// Admin queue sizes (minus one): SQ in bits 11:0, CQ in 27:16.
    pub const AQA: usize = 0x24;
    /// Admin SQ and CQ addresses, 64 bits each.
    pub const ASQ: usize = 0x28;
    pub const ACQ: usize = 0x30;
    /// Where the doorbells begin.
    pub const DOORBELLS: usize = 0x1000;

    pub const CC_ENABLE: u32 = 1 << 0;
    /// The sizes of an SQ and a CQ entry, as powers of two: 64 and 16
    /// bytes. Command set (bits 6:4) 0 = NVM, page size (bits 10:7)
    /// 0 = 4 KiB, arbitration (13:11) 0 = round robin: all zero.
    pub const CC_ENTRY_SIZES: u32 = 6 << 16 | 4 << 20;
    pub const CSTS_READY: u32 = 1 << 0;
    pub const CSTS_FATAL: u32 = 1 << 1;
    /// CC.SHN (bits 15:14), 01: "a normal shutdown is coming" (K8).
    pub const CC_SHUTDOWN_NORMAL: u32 = 1 << 14;
    pub const CC_SHUTDOWN: u32 = 3 << 14;
    /// CSTS.SHST (bits 3:2): 10 when the shutdown is done.
    pub const CSTS_SHUTDOWN: u32 = 3 << 2;
    pub const CSTS_SHUTDOWN_DONE: u32 = 2 << 2;

    /// The most entries a queue may have (MQES is that, minus one).
    pub const fn queue_entries_max(cap: u64) -> u32 {
        (cap & 0xFFFF) as u32 + 1
    }
    /// How long the controller may take to become ready or not, in
    /// ticks (CAP.TO counts 500 ms; a tick is 10).
    pub const fn ready_ticks(cap: u64) -> u64 {
        ((cap >> 24) & 0xFF) * 50
    }
    /// Bytes from one doorbell to the next: 4 << DSTRD.
    pub const fn doorbell_stride(cap: u64) -> usize {
        4 << ((cap >> 32) & 0xF)
    }
    /// It speaks the NVM command set (reads and writes of blocks).
    pub const fn has_nvm_commands(cap: u64) -> bool {
        cap & (1 << 37) != 0
    }
    /// Its smallest memory page, as a power of two above 4 KiB.
    pub const fn smallest_page(cap: u64) -> u32 {
        ((cap >> 48) & 0xF) as u32
    }

    /// Queue `queue`'s doorbells: the SQ's tail, the CQ's head.
    pub const fn sq_tail(queue: usize, stride: usize) -> usize {
        DOORBELLS + 2 * queue * stride
    }
    pub const fn cq_head(queue: usize, stride: usize) -> usize {
        DOORBELLS + (2 * queue + 1) * stride
    }
}

/// Shadow doorbells (NVMe 1.3's Doorbell Buffer Config, doorbell-2,
/// K281). A doorbell is a write to the controller's registers: on a
/// virtual machine, an exit to the hypervisor each time - memrw-1
/// measured about 10 us of a write's 130 under QEMU. A controller that
/// offers it (OACS bit 8; QEMU's, emulated ones in clouds) reads the
/// driver's tails and heads from a page of memory instead, and says in
/// a second page, the EventIdx, up to where it has looked. The driver
/// writes every new tail or head to the shadow page, and rings the real
/// doorbell only when the controller asked to be told (`need_event`):
/// while it is still working through a queue, it finds the new entries
/// by itself. Only the I/O queues: the admin queue keeps its doorbells,
/// as in Linux (`nvme_dbbuf_update_and_check_event`).
pub mod dbbuf {
    /// OACS (IDENTIFY controller, bytes 256-257) bit 8: it takes Doorbell
    /// Buffer Config.
    pub const OACS_DOORBELL_BUFFER: u16 = 1 << 8;

    /// Where queue `queue`'s SQ tail is in the shadow page and in the
    /// EventIdx page: as the doorbell is in the registers, from 0
    /// (5.8: offset 2y * (4 << CAP.DSTRD)).
    pub const fn sq_tail(queue: usize, stride: usize) -> usize {
        2 * queue * stride
    }
    /// Queue `queue`'s CQ head: offset (2y + 1) * (4 << CAP.DSTRD).
    pub const fn cq_head(queue: usize, stride: usize) -> usize {
        (2 * queue + 1) * stride
    }
    /// Whether the slots of queues up to `last` fit in one page - with a
    /// large CAP.DSTRD they may not, and the driver goes without.
    pub const fn fits(last: usize, stride: usize) -> bool {
        cq_head(last, stride) + 4 <= super::layout::PAGE
    }

    /// Whether the doorbell must be rung after a tail (or head) moved
    /// from `old` to `new`, the controller's EventIdx being `event`, in a
    /// queue of `entries`: yes if `event` is among the entries just
    /// given, `old` up to `new`, going round - the controller asked to
    /// be told when the driver got past it.
    ///
    /// Linux's formula, `(u16)(new - event - 1) < (u16)(new - old)`, in
    /// 16 bits though the indices go round at `entries`: still exact for
    /// indices below `entries` (at most 65536). Without a wrap
    /// (old <= new) it is the plain interval test. With one (new < old),
    /// `new - old` is 65536 - (old - new), more than any `new - event -
    /// 1` for an event below `new` (yes: given); for an event at or past
    /// `old` it is 65536 + new - event - 1, smaller exactly when event >=
    /// old (yes: given); for one in between, from `new` to below `old`,
    /// not smaller (no: not given). The host tests check it against the
    /// plain definition for every index of small queues.
    ///
    /// An EventIdx past the queue's end is no index at all - a broken or
    /// not yet written page: rung, as a doorbell too many costs an exit
    /// and one too few a command that waits for ever.
    pub fn need_event(event: u32, new: u32, old: u32, entries: u32) -> bool {
        if event >= entries {
            return true;
        }
        let (event, new, old) = (event as u16, new as u16, old as u16);
        new.wrapping_sub(event).wrapping_sub(1) < new.wrapping_sub(old)
    }
}

/// How the driver rings its I/O queues' doorbells (doorbell-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doorbells {
    /// Through the shadow page, the register only when the controller
    /// asks.
    Shadow,
    /// The controller does not take Doorbell Buffer Config (OACS bit 8).
    NotOffered,
    /// The DMA memory has no two pages spare, or the doorbells are too
    /// far apart for a page (CAP.DSTRD).
    NoRoom,
    /// It said it takes it, and refused the command.
    Refused,
}

/// Admin commands.
pub mod admin {
    pub const CREATE_SQ: u8 = 0x01;
    pub const CREATE_CQ: u8 = 0x05;
    pub const IDENTIFY: u8 = 0x06;
    /// SET FEATURES, and its feature "number of queues" (K79): how many
    /// I/O queues the driver will make. A controller may refuse to make
    /// more than it was told it would be asked for.
    pub const SET_FEATURES: u8 = 0x09;
    pub const FEATURE_QUEUES: u32 = 0x07;
    /// The feature "autonomous power state transition" (APST, nvme-apst-1,
    /// K83): its data is a table of 32 entries, one per power state - after
    /// how long idle, which state to go to.
    pub const FEATURE_APST: u32 = 0x0C;
    /// IDENTIFY's CNS (what to identify): a namespace, the controller,
    /// the list of active namespaces.
    pub const CNS_NAMESPACE: u32 = 0;
    pub const CNS_CONTROLLER: u32 = 1;
    pub const CNS_NAMESPACES: u32 = 2;
    /// Doorbell Buffer Config (NVMe 1.3, 5.8; doorbell-2): PRP1 the
    /// shadow doorbells' page, PRP2 the EventIdx page.
    pub const DOORBELL_BUFFER_CONFIG: u8 = 0x7C;
}

/// NVM commands, on an I/O queue.
pub mod io {
    /// Everything written so far onto the medium (a volatile write
    /// cache emptied); no data. A controller without such a cache
    /// completes it at once.
    pub const FLUSH: u8 = 0x00;
    /// Dataset Management: CDW10 the number of ranges less one, CDW11
    /// bit 2 "deallocate" (J117).
    pub const DATASET_MANAGEMENT: u8 = 0x09;
    pub const DEALLOCATE: u32 = 1 << 2;
    pub const WRITE: u8 = 0x01;
    pub const READ: u8 = 0x02;
    /// A Write's CDW12 bit 30, Force Unit Access (j115-commit-2): the
    /// command completes only once its data is on the medium, not in a
    /// volatile write cache. Every controller takes it on Write (NVMe
    /// 1.4, 6.15); one with no volatile cache has nothing to do for it.
    pub const FUA: u32 = 1 << 30;
}

/// Where everything lives in the driver's DMA memory: a page each, then
/// the data.
pub mod layout {
    pub const PAGE: usize = 4096;
    pub const ADMIN_SQ: usize = 0x0000;
    pub const ADMIN_CQ: usize = 0x1000;
    pub const IO_SQ: usize = 0x2000;
    pub const IO_CQ: usize = 0x3000;
    /// The PRP list: the data's pages after its first, in order.
    pub const PRP_LIST: usize = 0x4000;
    /// The data: what a read brings, what a write sends. Also where
    /// IDENTIFY answers land (4 KiB each).
    pub const DATA: usize = 0x5000;
    /// More than `data_max`, for a namespace of blocks bigger than a
    /// sector (K8): room for a block's worth more at each end of a
    /// request, and a page for the block whose bytes a write keeps.
    pub const BIG_BLOCKS: usize = 3 * PAGE;

    /// How much DMA memory moving `data_max` bytes at once needs.
    pub const fn needed(data_max: usize) -> usize {
        DATA + data_max + BIG_BLOCKS
    }

    /// Pages a slot's data has when there are several (K10): 128 KiB,
    /// and a block's room at each end for 4 KiB blocks (K8).
    pub const SLOT_PAGES: usize = 32 + 2;

    /// The I/O queue pairs after the first (K79): at the end of the DMA
    /// memory, an SQ page and a CQ page each - a queue the controller is
    /// given by one address must start a page.
    pub const MORE_QUEUES: usize = 2 * (super::QUEUES_MAX - 1) * PAGE;

    /// The shadow doorbells' page and the EventIdx page (doorbell-2,
    /// K281): just before the more queues, past the scratch page. A
    /// memory without these two pages spare (one slot's worth, the
    /// smallest) goes without: the doorbells are rung as before.
    pub const DOORBELL_BUFFERS: usize = 2 * PAGE;

    /// How much DMA memory `slots` commands in flight at once need, each
    /// moving 128 KiB: the queues and list, a slot each, the page a
    /// write of part of a block keeps the rest of the block in, the two
    /// doorbell buffers (doorbell-2) and the more queues.
    pub const fn needed_for(slots: usize) -> usize {
        DATA + slots * SLOT_PAGES * PAGE + PAGE + DOORBELL_BUFFERS + MORE_QUEUES
    }
}

/// The most commands in flight at once (K10): as many as the DMA memory
/// has slots for, up to this - taaj's `block_service::DEPTH_MAX`.
pub const SLOTS_MAX: usize = 8;

/// Entries per queue: a page of commands holds 64; the driver uses 16.
pub const QUEUE_ENTRIES: u32 = 16;
/// The first I/O queue pair's number.
pub const IO_QUEUE: u16 = 1;
/// The most I/O queue pairs (K79): one per CPU, up to this.
pub const QUEUES_MAX: usize = 4;
pub const SECTOR: usize = 512;

/// A command: sixteen little-endian words.
///
///   0   opcode (7:0), command identifier (31:16)
///   1   namespace
///   6-7 PRP1, 8-9 PRP2
///   10-15 the command's own
pub fn command(opcode: u8, id: u16, namespace: u32, prp1: u64, prp2: u64, own: [u32; 6]) -> [u32; 16] {
    let mut c = [0u32; 16];
    c[0] = u32::from(opcode) | u32::from(id) << 16;
    c[1] = namespace;
    c[6] = prp1 as u32;
    c[7] = (prp1 >> 32) as u32;
    c[8] = prp2 as u32;
    c[9] = (prp2 >> 32) as u32;
    c[10..16].copy_from_slice(&own);
    c
}

/// An answer, from a completion queue's four words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion {
    /// Word 0: a command's own result.
    pub result: u32,
    /// How far the controller has read the SQ.
    pub sq_head: u16,
    pub sq: u16,
    /// Which command this answers.
    pub id: u16,
    pub phase: bool,
    /// Status: code type (bits 10:8) and code (7:0); 0 is success.
    pub status: u16,
}

impl Completion {
    pub fn from_words(w: [u32; 4]) -> Completion {
        Completion {
            result: w[0],
            sq_head: w[2] as u16,
            sq: (w[2] >> 16) as u16,
            id: w[3] as u16,
            phase: w[3] & (1 << 16) != 0,
            status: ((w[3] >> 17) & 0x7FF) as u16,
        }
    }
}

/// PRP1 and PRP2 for `bytes` of data at `data` (page-aligned, physically
/// contiguous), whose pages after the first are listed at `list`.
pub fn prps(data: u64, list: u64, bytes: usize) -> (u64, u64) {
    let pages = bytes.div_ceil(layout::PAGE);
    match pages {
        0 | 1 => (data, 0),
        2 => (data, data + layout::PAGE as u64),
        _ => (data, list),
    }
}

/// Text from an IDENTIFY answer: ASCII, padded with spaces.
fn text(bytes: &[u8]) -> Result<([u8; 40], usize), &'static str> {
    let mut out = [0u8; 40];
    let n = bytes.len().min(40);
    out[..n].copy_from_slice(&bytes[..n]);
    let length = out[..n].iter().rposition(|&b| b != b' ' && b != 0).map_or(0, |i| i + 1);
    if !out[..length].iter().all(|b| (0x20..0x7F).contains(b)) {
        return Err("a name in the IDENTIFY answer is not text");
    }
    Ok((out, length))
}

/// What a known drive must not be asked (nvme-apst-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApstQuirk {
    /// APST not at all (Linux's NVME_QUIRK_NO_APST).
    NoApst,
    /// Not the deepest state (NVME_QUIRK_NO_DEEPEST_PS).
    NoDeepest,
}

/// Which drive a quirk is for: its PCI IDs, or the vendor IDENTIFY says
/// with its model, exactly (space padding aside); or (dmi-quirks-1) its
/// PCI IDs on one machine, or any drive on one machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drive {
    Pci(u16, u16),
    Model(u16, &'static str),
    PciOn(u16, u16, On),
    AnyOn(On),
}

/// A machine, by the SMBIOS names Linux's `dmi_match` compares (exactly,
/// as `strcmp`; trailing spaces aside, which TheTaaJ's SMBIOS reader
/// trims): the system's maker and product (type 1), or the board's
/// maker - if given - and name (type 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Product(&'static str, &'static str),
    Board(Option<&'static str>, &'static str),
}

/// The machine's SMBIOS names, as init forwards them (dmi-quirks-1);
/// "" where the firmware gave none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dmi<'a> {
    pub sys_vendor: &'a str,
    pub product_name: &'a str,
    pub board_vendor: &'a str,
    pub board_name: &'a str,
}

impl On {
    pub fn matches(&self, dmi: &Dmi) -> bool {
        let is = |given: &str, wanted: &str| !wanted.is_empty() && given.trim_end_matches(' ') == wanted;
        match *self {
            On::Product(vendor, product) => is(dmi.sys_vendor, vendor) && is(dmi.product_name, product),
            On::Board(vendor, name) => vendor.is_none_or(|v| is(dmi.board_vendor, v)) && is(dmi.board_name, name),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quirk {
    pub drive: Drive,
    pub quirk: ApstQuirk,
    /// The drive's name, for the log.
    pub name: &'static str,
}

/// The drives Linux knows to fail with APST, and how. Taken from Linux's
/// `drivers/nvme/host/pci.c` (`nvme_id_table`, keyed by PCI IDs) and
/// `drivers/nvme/host/core.c` (`core_quirks`, keyed by vendor and model),
/// at torvalds/linux 15e8f9651c20 (2026-12-10); only their APST quirks.
/// And (dmi-quirks-1) the APST ones of pci.c's
/// `check_vendor_combination_bug`, keyed by the machine's SMBIOS names
/// too: Samsung 144d:a802 on two Dell laptops, 144d:a804 on two ASUS
/// boards, any drive on a Lenovo N60z.
pub const APST_QUIRKS: &[Quirk] = &[
    // pci.c, check_vendor_combination_bug: "Several Samsung devices seem
    // to drop off the PCIe bus randomly when APST is on and uses the
    // deepest sleep state" (SM951, PM951, 950 PRO), on two Dell laptops.
    Quirk { drive: Drive::PciOn(0x144d, 0xa802, On::Product("Dell Inc.", "XPS 15 9550")), quirk: ApstQuirk::NoDeepest, name: "Samsung SM951/PM951/950 PRO on a Dell XPS 15 9550" },
    Quirk { drive: Drive::PciOn(0x144d, 0xa802, On::Product("Dell Inc.", "Precision 5510")), quirk: ApstQuirk::NoDeepest, name: "Samsung SM951/PM951/950 PRO on a Dell Precision 5510" },
    // ... "Samsung SSD 960 EVO drops off the PCIe bus after system
    // suspend" on two ASUS boards.
    Quirk { drive: Drive::PciOn(0x144d, 0xa804, On::Board(Some("ASUSTeK COMPUTER INC."), "PRIME B350M-A")), quirk: ApstQuirk::NoApst, name: "Samsung 960 EVO on an ASUS PRIME B350M-A" },
    Quirk { drive: Drive::PciOn(0x144d, 0xa804, On::Board(Some("ASUSTeK COMPUTER INC."), "PRIME Z370-A")), quirk: ApstQuirk::NoApst, name: "Samsung 960 EVO on an ASUS PRIME Z370-A" },
    // ... "NVMe SSD drops off the PCIe bus after system idle for 10
    // hours on a Lenovo N60z board" - any drive.
    Quirk { drive: Drive::AnyOn(On::Board(None, "LXKT-ZXEG-N6")), quirk: ApstQuirk::NoApst, name: "drive on a Lenovo N60z (board LXKT-ZXEG-N6)" },
    // pci.c
    Quirk { drive: Drive::Pci(0x8086, 0xf1a5), quirk: ApstQuirk::NoDeepest, name: "Intel 600P/P3100" },
    Quirk { drive: Drive::Pci(0x126f, 0x1001), quirk: ApstQuirk::NoDeepest, name: "Silicon Motion generic (126f:1001)" },
    Quirk { drive: Drive::Pci(0x126f, 0x2262), quirk: ApstQuirk::NoDeepest, name: "Silicon Motion generic (126f:2262)" },
    Quirk { drive: Drive::Pci(0x15b7, 0x5009), quirk: ApstQuirk::NoDeepest, name: "Sandisk SN550" },
    Quirk { drive: Drive::Pci(0x1cc1, 0x8201), quirk: ApstQuirk::NoDeepest, name: "ADATA SX8200PNP 512GB" },
    Quirk { drive: Drive::Pci(0x2646, 0x2262), quirk: ApstQuirk::NoDeepest, name: "Kingston SKC2000" },
    Quirk { drive: Drive::Pci(0x2646, 0x2263), quirk: ApstQuirk::NoDeepest, name: "Kingston A2000" },
    Quirk { drive: Drive::Pci(0x1e49, 0x0021), quirk: ApstQuirk::NoDeepest, name: "ZHITAI TiPro5000" },
    Quirk { drive: Drive::Pci(0x1e49, 0x0041), quirk: ApstQuirk::NoDeepest, name: "ZHITAI TiPro7000" },
    Quirk { drive: Drive::Pci(0x025e, 0xf1ac), quirk: ApstQuirk::NoDeepest, name: "Solidigm P44 Pro" },
    // core.c: "seems to die using any APST states" (Ubuntu bug 1678184).
    Quirk { drive: Drive::Model(0x1179, "THNSF5256GPUK TOSHIBA"), quirk: ApstQuirk::NoApst, name: "Toshiba THNSF5256GPUK" },
    // core.c: times out and aborts I/O; set-feature cannot turn APST off after.
    Quirk { drive: Drive::Model(0x1e0f, "KCD6XVUL6T40"), quirk: ApstQuirk::NoApst, name: "Kioxia CD6-V / HPE PE8030" },
    // core.c: shares its PCI IDs with the 970 Evo Plus, which is fine.
    Quirk { drive: Drive::Model(0x144d, "Samsung Portable SSD X5"), quirk: ApstQuirk::NoDeepest, name: "Samsung Portable SSD X5" },
];

/// The quirk for this drive - its PCI IDs, the vendor and model its
/// IDENTIFY gave, and the machine it is in - the strongest if several
/// hold (no APST before no deepest state: Linux ORs them, and no APST
/// wins).
pub fn apst_quirk(pci_vendor: u16, pci_device: u16, vendor: u16, model: &str, dmi: &Dmi) -> Option<&'static Quirk> {
    let model = model.trim_end_matches(' ');
    let holds = |q: &&Quirk| match q.drive {
        Drive::Pci(v, d) => (v, d) == (pci_vendor, pci_device),
        Drive::Model(v, m) => v == vendor && m == model,
        Drive::PciOn(v, d, on) => (v, d) == (pci_vendor, pci_device) && on.matches(dmi),
        Drive::AnyOn(on) => on.matches(dmi),
    };
    APST_QUIRKS.iter().filter(holds).find(|q| q.quirk == ApstQuirk::NoApst).or_else(|| APST_QUIRKS.iter().find(holds))
}

/// `nvme.apst=` on the kernel's command line: `off` (Linux:
/// `nvme_core.default_ps_max_latency_us=0`), or `force` - on despite a
/// quirk (Linux: `nvme_core.force_apst=1`), or a number: the longest
/// wake, in microseconds, an idle state may take (device-idle-1, K83/
/// K246: Linux's `default_ps_max_latency_us`, 0 the same as `off`) -
/// how the power profiles choose (`devices::power`). Anything else: as
/// if absent, with the word given back to be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApstOption<'a> {
    Default,
    Off,
    Force,
    Latency(u32),
    Unknown(&'a str),
}

pub fn apst_option(options: &str) -> ApstOption<'_> {
    // The last one counts, as Linux's command line does.
    match options.split(' ').filter_map(|w| w.strip_prefix("nvme.apst=")).last() {
        None => ApstOption::Default,
        Some("off") => ApstOption::Off,
        Some("force") => ApstOption::Force,
        // Digits only: "+5" or " 5" is no latency (u32's parse takes a
        // leading '+'), and past u32 is refused, not cut.
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => match digits.parse() {
            Ok(0) => ApstOption::Off,
            Ok(us) => ApstOption::Latency(us),
            Err(_) => ApstOption::Unknown(digits),
        },
        Some(other) => ApstOption::Unknown(other),
    }
}

/// The longest wake an idle state may take under `option`: its own
/// number, else Linux's default (`APST_LATENCY_MAX_US`).
pub fn apst_latency(option: ApstOption) -> u32 {
    match option {
        ApstOption::Latency(us) => us,
        _ => APST_LATENCY_MAX_US,
    }
}

/// What a run-time `options` message asks of APST (device-idle-2): None
/// if it says nothing about it - no `nvme.apst=` word, or one not known
/// (said by the driver, and ignored, as at the start) - so a message
/// about the SATA link alone leaves APST as it is; else the target for
/// `Disk::set_apst`: off (None), or the longest wake and whether to
/// leave the deepest state out. `quirk` is the one found at the start
/// (the drive and the machine do not change): it still wins, and only
/// `force` passes it, as at the start.
pub fn apst_target(option: ApstOption, quirk: Option<&'static Quirk>) -> Option<Option<(u32, bool)>> {
    if matches!(option, ApstOption::Default | ApstOption::Unknown(_)) {
        return None;
    }
    Some(match apst_plan(option, quirk) {
        ApstPlan::OffByOption | ApstPlan::OffByQuirk(_) => None,
        ApstPlan::On { no_deepest, .. } => Some((apst_latency(option), no_deepest.is_some())),
    })
}

/// What `Disk::set_apst` did, for the driver's log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApstChange {
    /// Nothing sent: the controller has it already.
    Unchanged,
    /// On, with this table.
    On([u64; POWER_STATES_MAX]),
    /// Off, as asked.
    Off,
    /// Off: no idle state wakes within this many microseconds.
    NoneWithin(u32),
}

/// What to do: APST off (why), or on with or without the deepest state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApstPlan {
    OffByOption,
    OffByQuirk(&'static Quirk),
    On { no_deepest: Option<&'static Quirk>, forced: Option<&'static Quirk> },
}

pub fn apst_plan(option: ApstOption, quirk: Option<&'static Quirk>) -> ApstPlan {
    match (option, quirk) {
        (ApstOption::Off, _) => ApstPlan::OffByOption,
        (ApstOption::Force, Some(q)) => ApstPlan::On { no_deepest: None, forced: Some(q) },
        (_, Some(q)) if q.quirk == ApstQuirk::NoApst => ApstPlan::OffByQuirk(q),
        (_, Some(q)) => ApstPlan::On { no_deepest: Some(q), forced: None },
        (_, None) => ApstPlan::On { no_deepest: None, forced: None },
    }
}

/// What the controller said about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Controller {
    model: [u8; 40],
    model_length: usize,
    /// Its serial number (bytes 4-23), empty if it is not text
    /// (installer-gui-1: told to the installer, block::IDENTITY).
    serial: [u8; 20],
    serial_length: usize,
    /// The most data one command moves, as a power of two of the
    /// smallest page (MDTS); None: no limit.
    pub transfer_max: Option<u32>,
    /// How many namespaces it may have.
    pub namespaces: u32,
    /// Whether it takes Dataset Management (ONCS bit 2): the command
    /// that deallocates blocks - a discard, an SSD's TRIM (J117).
    pub dataset_management: bool,
    /// The PCI vendor ID it says it has (VID, bytes 0-1): what Linux's
    /// model quirks are keyed by, with the model.
    pub vendor: u16,
    /// It moves between power states by itself when told how (APSTA,
    /// byte 265 bit 0; nvme-apst-1).
    pub apst: bool,
    /// It takes Doorbell Buffer Config (OACS bit 8; doorbell-2).
    pub doorbell_buffer: bool,
    /// Its power states (NPSS, byte 263, is one less than how many),
    /// from the descriptors at byte 2048, 32 bytes each.
    pub power_states: [PowerState; POWER_STATES_MAX],
    pub power_state_count: usize,
}

/// The most power states a controller has: 32 descriptors fit.
pub const POWER_STATES_MAX: usize = 32;

/// One power state, as its descriptor says: the most it draws (in
/// centiwatts, or ten-thousandths of a watt if `MXPS` says so - kept as
/// given), whether the controller stops doing I/O in it, and how long
/// going in and coming out take (microseconds).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerState {
    pub max_power: u16,
    pub non_operational: bool,
    pub entry_us: u32,
    pub exit_us: u32,
}

/// The longest a disk may take to wake from an idle state APST takes it
/// to, as Linux's default (`nvme_core.default_ps_max_latency_us`): 100
/// ms. A deeper state wakes slower than that: not used.
pub const APST_LATENCY_MAX_US: u32 = 100_000;

/// APST's table (nvme-apst-1): for every power state, the shallowest
/// non-operational state deeper than it whose exit latency is at most
/// `latency_max_us`, and after how long idle to go there - a twentieth of
/// that state's entry and exit latency together, in milliseconds (as
/// Linux does: idle long enough that the transitions cost at most 5%).
/// Each entry: bits 7:3 the state, bits 31:8 the milliseconds (24 bits).
/// None if no state is deep enough and quick enough.
///
/// `no_deepest`: the deepest state is never a target (a quirk: some
/// drives drop off the bus from it).
pub fn apst_table(states: &[PowerState], latency_max_us: u32, no_deepest: bool) -> Option<[u64; POWER_STATES_MAX]> {
    let mut table = [0u64; POWER_STATES_MAX];
    let mut target: Option<u64> = None;
    let count = states.len().min(POWER_STATES_MAX);
    for state in (0..count).rev() {
        if let Some(entry) = target {
            table[state] = entry;
        }
        let s = states[state];
        if !s.non_operational || s.exit_us > latency_max_us || (no_deepest && state + 1 == count) {
            continue;
        }
        let total = u64::from(s.entry_us) + u64::from(s.exit_us);
        let idle_ms = total.div_ceil(20).min((1 << 24) - 1);
        target = Some((state as u64) << 3 | idle_ms << 8);
    }
    target.map(|_| table)
}

/// A wake latency for the log (device-idle-1): whole milliseconds as
/// "100 ms" (the line Linux's default always gave), else microseconds.
pub struct Wake(pub u32);

impl core::fmt::Display for Wake {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        if self.0 % 1000 == 0 {
            write!(f, "{} ms", self.0 / 1000)
        } else {
            write!(f, "{} µs", self.0)
        }
    }
}

/// The table in words, for the log: `PS0-PS2 to PS3 after 2 ms; PS3 to
/// PS4 after 51 ms` - the states that go to the same state, together.
pub struct ApstWords<'a>(pub &'a [u64; POWER_STATES_MAX], pub usize);

impl core::fmt::Display for ApstWords<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let (table, count) = (self.0, self.1.min(POWER_STATES_MAX));
        let mut n = 0;
        let mut first = true;
        while n < count {
            let entry = table[n];
            if entry == 0 {
                n += 1;
                continue;
            }
            let mut last = n;
            while last + 1 < count && table[last + 1] == entry {
                last += 1;
            }
            if !first {
                f.write_str("; ")?;
            }
            first = false;
            if last == n {
                write!(f, "PS{n}")?;
            } else {
                write!(f, "PS{n}-PS{last}")?;
            }
            write!(f, " to PS{} after {} ms", (entry >> 3) & 0x1F, (entry >> 8) & 0xFF_FFFF)?;
            n = last + 1;
        }
        Ok(())
    }
}

impl Controller {
    pub fn model(&self) -> &str {
        core::str::from_utf8(&self.model[..self.model_length]).unwrap_or("?")
    }

    /// The serial number, as the controller spells it ("" if none).
    pub fn serial(&self) -> &str {
        core::str::from_utf8(&self.serial[..self.serial_length]).unwrap_or("")
    }
}

/// The controller's IDENTIFY answer (CNS 1): model at bytes 24-63, the
/// transfer limit at 77, the number of namespaces at 516, the optional
/// commands it takes (ONCS) at 520.
pub fn identify_controller(data: &[u8; 4096]) -> Result<Controller, &'static str> {
    let (model, model_length) = text(&data[24..64])?;
    // The serial number: as the model, but a serial that is not text
    // leaves it empty rather than refusing the controller.
    let (serial, serial_length) = match text(&data[4..24]) {
        Ok((bytes, length)) => (bytes[..20].try_into().unwrap_or([0; 20]), length.min(20)),
        Err(_) => ([0; 20], 0),
    };
    let namespaces = u32::from_le_bytes(data[516..520].try_into().unwrap_or([0; 4]));
    // The power states (nvme-apst-1): NPSS at 263, APSTA at 265, the
    // descriptors from 2048 - max power at 0-1, flags at 3 (bit 1: not
    // operational), entry latency at 4-7, exit latency at 8-11.
    let power_state_count = usize::from(data[263]) + 1;
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap_or([0; 4]));
    let power_states = core::array::from_fn(|n| {
        let at = 2048 + 32 * n;
        PowerState {
            max_power: u16::from_le_bytes([data[at], data[at + 1]]),
            non_operational: data[at + 3] & 0b10 != 0,
            entry_us: word(at + 4),
            exit_us: word(at + 8),
        }
    });
    let optional = u16::from_le_bytes([data[520], data[521]]);
    Ok(Controller {
        model,
        model_length,
        serial,
        serial_length,
        transfer_max: (data[77] != 0).then_some(u32::from(data[77])),
        namespaces,
        vendor: u16::from_le_bytes([data[0], data[1]]),
        apst: data[265] & 1 != 0,
        doorbell_buffer: u16::from_le_bytes([data[256], data[257]]) & dbbuf::OACS_DOORBELL_BUFFER != 0,
        power_states,
        power_state_count,
        dataset_management: optional & ONCS_DATASET_MANAGEMENT != 0,
    })
}

/// ONCS's bit for Dataset Management.
pub const ONCS_DATASET_MANAGEMENT: u16 = 1 << 2;

/// The blocks a discard of `count` sectors from `first` may throw away,
/// at `per_block` sectors a block: only those wholly inside it - a
/// block half in the range still holds data the client keeps. (first
/// block, how many); none if no block is whole.
pub fn discard_blocks(first: u64, count: u32, per_block: u32) -> Option<(u64, u32)> {
    let per = u64::from(per_block.max(1));
    let start = first.div_ceil(per);
    let end = (first + u64::from(count)) / per;
    (end > start).then(|| (start, (end - start) as u32))
}

/// One Dataset Management range (16 bytes): context attributes (0),
/// the length in blocks, the first block - as four little-endian
/// words, for `Dma::write_words`.
pub fn dataset_range(first_block: u64, blocks: u32) -> [u32; 4] {
    [0, blocks, first_block as u32, (first_block >> 32) as u32]
}

/// A namespace: how many blocks, and how big each is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Namespace {
    pub id: u32,
    pub blocks: u64,
    pub block_size: u32,
}

/// A namespace's IDENTIFY answer (CNS 0): its size in blocks (NSZE, bytes
/// 0-7), which of its formats is in use (FLBAS, byte 26), and the
/// formats themselves (from byte 128, four bytes each: the block size as
/// a power of two in the third byte).
pub fn identify_namespace(id: u32, data: &[u8; 4096]) -> Result<Namespace, &'static str> {
    let blocks = u64::from_le_bytes(data[0..8].try_into().unwrap_or([0; 8]));
    if blocks == 0 {
        return Err("the namespace has no blocks");
    }
    let format = (data[26] & 0x0F) as usize;
    let shift = data[128 + 4 * format + 2];
    if !(9..=16).contains(&shift) {
        return Err("the namespace's block size is not one of the sizes NVMe allows");
    }
    Ok(Namespace { id, blocks, block_size: 1 << shift })
}

/// The first active namespace in a list (CNS 2): 1024 numbers, ending
/// at the first zero.
pub fn first_namespace(data: &[u8; 4096]) -> Option<u32> {
    let first = u32::from_le_bytes(data[0..4].try_into().ok()?);
    (first != 0).then_some(first)
}

/// The controller as the driver reaches it: its registers (offsets into
/// BAR 0), and a way to wait.
pub trait Bus {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
    /// Waits a little: until the controller interrupts, or a tick
    /// passes, whichever is first. Polled, it may return at once.
    fn pause(&mut self);
    /// The time, in ticks (100 a second), for the waits' limits.
    fn ticks(&mut self) -> u64;

    /// A 64-bit register, as two 32-bit reads (the standard allows it):
    /// the low half first.
    fn read64(&mut self, register: usize) -> u64 {
        u64::from(self.read(register)) | u64::from(self.read(register + 4)) << 32
    }
    fn write64(&mut self, register: usize, value: u64) {
        self.write(register, value as u32);
        self.write(register + 4, (value >> 32) as u32);
    }
}

/// How long a command may take, in ticks.
pub const COMMAND_WAIT: u64 = 500;
/// How long a shutdown may take, in ticks: 10 s (K8).
pub const SHUTDOWN_WAIT: u64 = 1000;

/// Memory both the driver and the controller use: where it is mapped
/// here, and where it is for the controller.
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

impl Dma {
    /// # Safety
    /// `base` must be a mapping of `size` bytes, writable, that nothing
    /// else uses for as long as the `Dma` lives, aligned to 8 bytes (it is
    /// read and written in words: a page, as DMA memory always is); `physical` is where
    /// those bytes are for the device (one unbroken range), page-aligned.
    pub unsafe fn new(base: *mut u8, physical: u64, size: usize) -> Dma {
        assert!((base as usize).is_multiple_of(8), "DMA memory must be aligned to 8 bytes");
        Dma { base, physical, size }
    }

    pub fn physical(&self, offset: usize) -> u64 {
        self.physical + offset as u64
    }

    /// Volatile, every access: the controller reads and writes this
    /// memory behind the compiler's back. Little-endian, as NVMe's
    /// commands, completions and lists all are: on a big-endian CPU each
    /// word is swapped (K163).
    fn write_words(&mut self, offset: usize, words: &[u32]) {
        assert!(offset + 4 * words.len() <= self.size);
        for (n, &word) in words.iter().enumerate() {
            // SAFETY: inside the mapping (checked above), which is ours;
            // every offset used is a multiple of four.
            unsafe { self.base.add(offset + 4 * n).cast::<u32>().write_volatile(word.to_le()) };
        }
    }

    fn read_words<const N: usize>(&self, offset: usize) -> [u32; N] {
        assert!(offset + 4 * N <= self.size);
        // SAFETY: as in `write_words`.
        core::array::from_fn(|n| u32::from_le(unsafe { self.base.add(offset + 4 * n).cast::<u32>().read_volatile() }))
    }

    fn zero(&mut self, offset: usize, length: usize) {
        assert!(offset + length <= self.size);
        for n in 0..length {
            // SAFETY: as in `write_words`.
            unsafe { self.base.add(offset + n).write_volatile(0) };
        }
    }

    fn read_page(&self, offset: usize) -> [u8; 4096] {
        let mut page = [0u8; 4096];
        assert!(offset + page.len() <= self.size);
        for (n, byte) in page.iter_mut().enumerate() {
            // SAFETY: as in `write_words`.
            *byte = unsafe { self.base.add(offset + n).read_volatile() };
        }
        page
    }
}

/// Why a command failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The controller answered with this status (type << 8 | code).
    Status(u16),
    /// No answer within COMMAND_WAIT.
    TimedOut,
    /// The controller says it has failed (CSTS.CFS).
    Fatal,
}

/// One queue pair, from the driver's side: where its rings are, where
/// the next command goes, where the next answer comes, and the phase
/// that answer will have.
#[derive(Clone, Copy)]
struct Pair {
    id: usize,
    sq: usize,
    cq: usize,
    entries: u32,
    tail: u32,
    head: u32,
    phase: bool,
}

impl Pair {
    const fn new(id: usize, sq: usize, cq: usize, entries: u32) -> Pair {
        Pair { id, sq, cq, entries, tail: 0, head: 0, phase: true }
    }
}

/// I/O queue pair `q`: the first where it always was, the others at the
/// end of the DMA memory (`layout::MORE_QUEUES`).
fn io_pair(q: usize, more_at: usize, entries: u32) -> Pair {
    match q {
        0 => Pair::new(usize::from(IO_QUEUE), layout::IO_SQ, layout::IO_CQ, entries),
        _ => {
            let at = more_at + 2 * (q - 1) * layout::PAGE;
            Pair::new(usize::from(IO_QUEUE) + q, at, at + layout::PAGE, entries)
        }
    }
}

/// One namespace of an NVMe controller, set up and ready.
pub struct Disk<B: Bus> {
    bus: B,
    dma: Dma,
    cap: u64,
    stride: usize,
    admin: Pair,
    /// The I/O queue pairs (K79): `queues` of them in use.
    io: [Pair; QUEUES_MAX],
    queues: usize,
    /// How many the driver asked for, which the memory has room for.
    asked: usize,
    /// Where the pairs after the first are, in the DMA memory.
    more_at: usize,
    /// Where `poll` looks first: round the queues, so none waits behind
    /// another that is always busy.
    next_poll: usize,
    next_id: u16,
    /// MSI-X vectors the driver has a line for: 0 polled, else queue q
    /// raises vector q % vectors.
    vectors: usize,
    pub controller: Controller,
    pub namespace: Namespace,
    /// The most blocks one command moves: what the DMA memory holds,
    /// and the controller's own limit.
    blocks_per_command: u32,
    /// The data's bytes; for big blocks, the page after them is the
    /// one block a write keeps bytes of (`scratch`).
    data_max: usize,
    /// Sectors (512 bytes) per block: 1, or 8 for 4 KiB blocks.
    per_block: u32,
    /// Told it is going off (`shut_down`): it must be started again
    /// before the next command.
    shut: bool,
    /// APST's latency limit once it was switched on (nvme-apst-1): a
    /// reset puts the controller's features back to their defaults, so
    /// the table is given again after one.
    apst_latency: Option<(u32, bool)>,
    /// The table the controller was last given with APST on (None: off,
    /// or never given) - what `set_apst` compares with, so a profile
    /// change that comes to the same table sends nothing (device-idle-2).
    apst_given: Option<[u64; POWER_STATES_MAX]>,
    pub version: (u32, u32),
    /// K10: how many slots - commands in flight at once - and how far
    /// apart their data is; where the scratch page (`transfer`) is.
    depth: usize,
    slot_stride: usize,
    scratch: usize,
    /// Each slot's command in flight: its identifier, and the tick it
    /// was sent at (`poll` fails it after COMMAND_WAIT).
    flight: [Option<(u16, u64)>; SLOTS_MAX],
    /// Slots' commands finished while `run` waited for one of its own:
    /// kept for `poll` to give.
    stash: [Option<(usize, Result<(), Failure>)>; SLOTS_MAX],
    /// Where the two doorbell buffers can be in the DMA memory (the
    /// shadow page, then the EventIdx page), if it has them spare.
    shadow_room: Option<usize>,
    /// The shadow page while the controller uses them (doorbell-2).
    shadow: Option<usize>,
    /// How the I/O queues' doorbells are rung, as the last start or
    /// reset left it.
    pub doorbells: Doorbells,
    /// The I/O queues' doorbells since the start (K281, small-power-1):
    /// how many times a tail or a head moved, and how many of those
    /// wrote the register - the shadow doorbells' saving, seen without
    /// a stopwatch. A reset keeps counting.
    pub rings: Rings,
}

/// The I/O queues' doorbell counts (K281, small-power-1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rings {
    /// Tails and heads moved.
    pub moved: u64,
    /// Registers written for them.
    pub rung: u64,
}

impl core::fmt::Display for Rings {
    /// "the I/O doorbells: 120 of 400 tail and head moves rung (30%)".
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "the I/O doorbells: {} of {} tail and head moves rung", self.rung, self.moved)?;
        if self.moved > 0 {
            write!(f, " ({}%)", self.rung.saturating_mul(100) / self.moved)?;
        }
        Ok(())
    }
}

impl<B: Bus> Disk<B> {
    /// Takes the controller over and sets up its first namespace:
    ///
    ///   1. turn it off (CC.EN = 0) and wait until it says so - the
    ///      firmware, or a driver before this one, may have left it on,
    ///      with queues of its own; turning it off forgets them all;
    ///   2. give it the admin queues, set the entry sizes, turn it on,
    ///      wait until it is ready;
    ///   3. IDENTIFY the controller, find the first active namespace,
    ///      IDENTIFY that;
    ///   4. create one I/O completion queue, then one submission queue.
    pub fn start(bus: B, dma: Dma, interrupts: bool) -> Result<Disk<B>, &'static str> {
        Disk::start_queues(bus, dma, usize::from(interrupts), 1)
    }

    /// `start`, with up to `queues` I/O queue pairs (K79), as many as
    /// the controller allows, and `vectors` MSI-X vectors (0: polled):
    /// queue q's answers raise vector q % vectors.
    pub fn start_queues(bus: B, mut dma: Dma, vectors: usize, queues: usize) -> Result<Disk<B>, &'static str> {
        let asked = queues.clamp(1, QUEUES_MAX);
        let more = 2 * (asked - 1) * layout::PAGE;
        if dma.size < layout::needed(layout::PAGE) + more || !dma.physical.is_multiple_of(layout::PAGE as u64) {
            return Err("too little DMA memory, or not page-aligned");
        }
        // The more queues at the end, whole pages.
        let more_at = dma.size / layout::PAGE * layout::PAGE - more;
        let mut bus = bus;
        let cap = bus.read64(reg::CAP);
        if !reg::has_nvm_commands(cap) {
            return Err("the controller does not speak the NVM command set");
        }
        if reg::smallest_page(cap) > 0 {
            return Err("the controller's pages are bigger than 4 KiB");
        }
        let entries = QUEUE_ENTRIES.min(reg::queue_entries_max(cap));
        if entries < 2 {
            return Err("the controller's queues are too small");
        }
        let vs = bus.read(reg::VS);
        // The data's pages after the first, listed once: they never move.
        // Every slot's are in the one list, so commands in flight at once
        // share it, read-only.
        let data_pages = (more_at - layout::DATA) / layout::PAGE;
        // K10: slots of SLOT_PAGES, and the scratch page after them - as
        // many as fit, at most SLOTS_MAX. Too little for two: one slot,
        // all the data, as before K10.
        let depth = if data_pages > 2 * layout::SLOT_PAGES { ((data_pages - 1) / layout::SLOT_PAGES).min(SLOTS_MAX) } else { 1 };
        let slot_pages = if depth > 1 { layout::SLOT_PAGES } else { data_pages - 1 };
        // The doorbell buffers (doorbell-2): the last two pages before
        // the more queues, if the slots and the scratch page leave them -
        // as `needed_for` does. With one slot, every page is data, as
        // before: no room.
        let spare = data_pages - depth * slot_pages - 1;
        let shadow_room = (spare >= 2).then_some(more_at - layout::DOORBELL_BUFFERS);
        let list: [u64; 512] = core::array::from_fn(|n| dma.physical(layout::DATA + (n + 1) * layout::PAGE));
        let list_words: [u32; 1024] = core::array::from_fn(|n| (list[n / 2] >> (32 * (n % 2))) as u32);
        dma.write_words(layout::PRP_LIST, &list_words[..2 * data_pages.min(512)]);

        let unknown_controller = Controller {
            model: [0; 40],
            model_length: 0,
            serial: [0; 20],
            serial_length: 0,
            transfer_max: None,
            namespaces: 0,
            vendor: 0,
            apst: false,
            doorbell_buffer: false,
            power_states: [PowerState::default(); POWER_STATES_MAX],
            power_state_count: 1,
            dataset_management: false,
        };
        let mut disk = Disk {
            bus,
            dma,
            cap,
            stride: reg::doorbell_stride(cap),
            admin: Pair::new(0, layout::ADMIN_SQ, layout::ADMIN_CQ, entries),
            io: core::array::from_fn(|q| io_pair(q, more_at, entries)),
            queues: 1,
            asked,
            more_at,
            next_poll: 0,
            next_id: 0,
            vectors,
            controller: unknown_controller,
            namespace: Namespace { id: 0, blocks: 0, block_size: 0 },
            blocks_per_command: 1,
            data_max: slot_pages * layout::PAGE,
            per_block: 1,
            shut: false,
            apst_latency: None,
            apst_given: None,
            version: (vs >> 16, (vs >> 8) & 0xFF),
            depth,
            slot_stride: slot_pages * layout::PAGE,
            scratch: layout::DATA + depth * slot_pages * layout::PAGE,
            flight: [None; SLOTS_MAX],
            stash: [None; SLOTS_MAX],
            shadow_room,
            shadow: None,
            doorbells: Doorbells::NoRoom,
            rings: Rings::default(),
        };
        disk.enable()?;

        let page = disk.identify(admin::CNS_CONTROLLER, 0)?;
        disk.controller = identify_controller(&page)?;
        // The first active namespace; a controller older than NVMe 1.1
        // has no list, and its namespaces are numbered from 1.
        let id = match disk.identify(admin::CNS_NAMESPACES, 0) {
            Ok(page) => first_namespace(&page).ok_or("the controller has no active namespace")?,
            Err(_) => 1,
        };
        let page = disk.identify(admin::CNS_NAMESPACE, id)?;
        disk.namespace = identify_namespace(id, &page)?;
        // 512 bytes or 4 KiB (K8); bigger blocks would need more than a
        // page to keep a block's bytes in.
        let block = disk.namespace.block_size as usize;
        if !(SECTOR..=layout::PAGE).contains(&block) {
            return Err("the namespace's blocks are bigger than 4 KiB");
        }
        disk.per_block = (block / SECTOR) as u32;
        if block == SECTOR {
            // Sectors are blocks: the room kept for big blocks' edges is
            // not data. (Counted as data, a request could be 140 KiB and
            // the driver said so - `nvme64-test` caught it.) The scratch
            // page is after the slots, never in one (`scratch`).
            disk.data_max -= 2 * layout::PAGE;
        }
        let limit = match disk.controller.transfer_max {
            Some(power) if power < 20 => (layout::PAGE << power) / block,
            _ => usize::MAX,
        };
        disk.blocks_per_command = (disk.data_max / block).min(limit).max(1) as u32;
        disk.create_io_queues()?;
        Ok(disk)
    }

    /// Off, then on with our admin queues. The CQ memory is zeroed, so
    /// no old answer looks new.
    fn enable(&mut self) -> Result<(), &'static str> {
        let limit = reg::ready_ticks(self.cap).max(50);
        let config = self.bus.read(reg::CC);
        if config & reg::CC_ENABLE != 0 {
            self.bus.write(reg::CC, config & !reg::CC_ENABLE);
        }
        if !self.wait(limit, |bus| bus.read(reg::CSTS) & reg::CSTS_READY == 0) {
            return Err("the controller would not turn off");
        }
        self.dma.zero(0, layout::PRP_LIST);
        self.dma.zero(self.more_at, 2 * (self.asked - 1) * layout::PAGE);
        self.admin = Pair::new(0, layout::ADMIN_SQ, layout::ADMIN_CQ, self.admin.entries);
        let (more_at, entries) = (self.more_at, self.io[0].entries);
        self.io = core::array::from_fn(|q| io_pair(q, more_at, entries));
        let size = self.admin.entries - 1;
        self.bus.write(reg::AQA, size << 16 | size);
        let (sq, cq) = (self.dma.physical(layout::ADMIN_SQ), self.dma.physical(layout::ADMIN_CQ));
        self.bus.write64(reg::ASQ, sq);
        self.bus.write64(reg::ACQ, cq);
        self.bus.write(reg::CC, reg::CC_ENTRY_SIZES | reg::CC_ENABLE);
        let ready = self.wait(limit, |bus| bus.read(reg::CSTS) & (reg::CSTS_READY | reg::CSTS_FATAL) != 0);
        if !ready || self.bus.read(reg::CSTS) & reg::CSTS_FATAL != 0 {
            return Err("the controller did not become ready");
        }
        Ok(())
    }

    /// The I/O queue pairs, each its CQ first (the SQ names it), queue q
    /// interrupting on MSI-X vector q % vectors if the driver has any.
    /// More than one: the controller told first how many (K79) - and
    /// given as many as it says it allows, at least one.
    fn create_io_queues(&mut self) -> Result<(), &'static str> {
        self.doorbell_buffers();
        let mut queues = self.asked;
        if queues > 1 {
            let n = (queues - 1) as u32; // both counts zero-based
            match self.admin_command(admin::SET_FEATURES, 0, 0, [admin::FEATURE_QUEUES, n | n << 16, 0, 0, 0, 0]) {
                Ok(answer) => {
                    let (sqs, cqs) = ((answer.result & 0xFFFF) as usize + 1, (answer.result >> 16) as usize + 1);
                    queues = queues.min(sqs).min(cqs);
                }
                Err(_) => queues = 1,
            }
        }
        self.queues = queues;
        for q in 0..queues {
            let pair = self.io[q];
            let size = pair.entries - 1;
            let id = pair.id as u32;
            let contiguous = 1;
            let interrupts = match self.vectors {
                0 => 0,
                vectors => ((q % vectors) as u32) << 16 | 1 << 1,
            };
            let cq = self.dma.physical(pair.cq);
            let own = [size << 16 | id, interrupts | contiguous, 0, 0, 0, 0];
            self.admin_command(admin::CREATE_CQ, 0, cq, own).map_err(|_| "the controller would not create an I/O completion queue")?;
            let sq = self.dma.physical(pair.sq);
            let own = [size << 16 | id, id << 16 | contiguous, 0, 0, 0, 0];
            self.admin_command(admin::CREATE_SQ, 0, sq, own).map_err(|_| "the controller would not create an I/O submission queue")?;
        }
        Ok(())
    }

    /// The doorbell buffers given to the controller, before its I/O
    /// queues are made (doorbell-2) - after every enable, as a reset
    /// forgets them. Both pages zeroed first: every queue starts with
    /// tail and head 0, and an EventIdx of 0 asks for the first doorbell.
    /// Not offered, no room, or refused: the doorbells as before.
    fn doorbell_buffers(&mut self) {
        self.shadow = None;
        let last = usize::from(IO_QUEUE) + self.asked - 1;
        self.doorbells = match self.shadow_room {
            _ if !self.controller.doorbell_buffer => Doorbells::NotOffered,
            Some(at) if dbbuf::fits(last, self.stride) => {
                self.dma.zero(at, layout::DOORBELL_BUFFERS);
                let prps = (self.dma.physical(at), self.dma.physical(at + layout::PAGE));
                let mut pair = self.admin;
                let answer = self.run(&mut pair, admin::DOORBELL_BUFFER_CONFIG, 0, prps, [0; 6]);
                self.admin = pair;
                match answer {
                    Ok(_) => {
                        // The admin queue's slots too, kept as its registers
                        // are (`ring`): a controller that read them would
                        // otherwise find 0 there and lose admin commands.
                        let words = [(dbbuf::sq_tail(0, self.stride), self.admin.tail), (dbbuf::cq_head(0, self.stride), self.admin.head)];
                        for (slot, value) in words {
                            self.dma.write_words(at + slot, &[value]);
                        }
                        self.shadow = Some(at);
                        Doorbells::Shadow
                    }
                    Err(_) => Doorbells::Refused,
                }
            }
            _ => Doorbells::NoRoom,
        };
    }

    /// Queue `queue`'s SQ tail (`head`: false) or CQ head (true) moved
    /// from `old` to `new`: the controller told (doorbell-2). An I/O
    /// queue with the doorbell buffers: the new value in the shadow page,
    /// then - after a full fence, so that the controller, if it looks at
    /// the EventIdx it wrote before seeing this value, will see the
    /// value when it next looks at the shadow - the EventIdx read, and
    /// the register written only if `need_event` says the controller
    /// asked. Otherwise the register, as before.
    ///
    /// The admin queue's register is always written (Linux leaves it out
    /// of the buffers altogether); its slots are kept too, the same
    /// value, so that a controller reading the admin queue's shadow slot
    /// - the standard leaves room to - finds what the register says.
    fn ring(&mut self, queue: usize, head: bool, old: u32, new: u32, entries: u32) {
        let register = if head { reg::cq_head(queue, self.stride) } else { reg::sq_tail(queue, self.stride) };
        if queue != 0 {
            self.rings.moved = self.rings.moved.saturating_add(1);
        }
        if let Some(shadow) = self.shadow {
            let at = if head { dbbuf::cq_head(queue, self.stride) } else { dbbuf::sq_tail(queue, self.stride) };
            self.dma.write_words(shadow + at, &[new]);
            fence(Ordering::SeqCst);
            if queue == 0 {
                self.bus.write(register, new);
                return;
            }
            let [event] = self.dma.read_words::<1>(shadow + layout::PAGE + at);
            if !dbbuf::need_event(event, new, old, entries) {
                return;
            }
        }
        if queue != 0 {
            self.rings.rung = self.rings.rung.saturating_add(1);
        }
        self.bus.write(register, new);
    }

    /// How many I/O queue pairs it has (K79).
    pub fn queues(&self) -> usize {
        self.queues
    }

    /// APST switched on (nvme-apst-1, K83): the controller goes to its
    /// idle power states by itself, as `apst_table` says. Ok(None) if it
    /// does not offer APST, or has no state deep and quick enough; else
    /// the table it was given. Not while I/O is in flight: an admin
    /// command, at the driver's start.
    pub fn enable_apst(&mut self, latency_max_us: u32, no_deepest: bool) -> Result<Option<[u64; POWER_STATES_MAX]>, &'static str> {
        if !self.controller.apst {
            return Ok(None);
        }
        let count = self.controller.power_state_count;
        let Some(table) = apst_table(&self.controller.power_states[..count], latency_max_us, no_deepest) else { return Ok(None) };
        let words: [u32; 2 * POWER_STATES_MAX] = core::array::from_fn(|n| (table[n / 2] >> (32 * (n % 2))) as u32);
        self.dma.write_words(layout::DATA, &words);
        let data = self.dma.physical(layout::DATA);
        // CDW11 bit 0: APSTE, on.
        self.admin_command(admin::SET_FEATURES, 0, data, [admin::FEATURE_APST, 1, 0, 0, 0, 0])
            .map_err(|_| "the controller refused APST")?;
        self.apst_latency = Some((latency_max_us, no_deepest));
        self.apst_given = Some(table);
        Ok(Some(table))
    }

    /// APST at run time (device-idle-2): `target` is the longest wake and
    /// whether the deepest state is left out (`apst_target`), None for
    /// off. With nothing in flight - an admin command, as at the start.
    /// Nothing is sent when the controller already has what it would be
    /// given: no APST offered, or the same table (two latencies can give
    /// one), or off and never turned on by this driver - the firmware's
    /// own setting is left as it is then, as at the start. Off, or no
    /// state quick enough for the new limit: APSTE cleared (CDW11 bit 0)
    /// with an empty table - leaving the old table would keep the deep
    /// states the new limit forbids. The reset path follows: it gives
    /// the table again only while APST is on.
    pub fn set_apst(&mut self, target: Option<(u32, bool)>) -> Result<ApstChange, &'static str> {
        if !self.controller.apst {
            return Ok(ApstChange::Unchanged);
        }
        let count = self.controller.power_state_count;
        let wanted = target.and_then(|(latency, no_deepest)| apst_table(&self.controller.power_states[..count], latency, no_deepest));
        if wanted == self.apst_given {
            // The same table under another limit: the reset path's
            // limit follows the new one all the same.
            if wanted.is_some() {
                self.apst_latency = target;
            }
            return Ok(ApstChange::Unchanged);
        }
        let Some((latency, no_deepest)) = target.filter(|_| wanted.is_some()) else {
            self.dma.write_words(layout::DATA, &[0u32; 2 * POWER_STATES_MAX]);
            let data = self.dma.physical(layout::DATA);
            self.admin_command(admin::SET_FEATURES, 0, data, [admin::FEATURE_APST, 0, 0, 0, 0, 0])
                .map_err(|_| "the controller refused APST off")?;
            self.apst_latency = None;
            self.apst_given = None;
            return Ok(match target {
                Some((latency, _)) => ApstChange::NoneWithin(latency),
                None => ApstChange::Off,
            });
        };
        // `enable_apst` builds the same table again and records it.
        match self.enable_apst(latency, no_deepest)? {
            Some(table) => Ok(ApstChange::On(table)),
            None => Ok(ApstChange::Unchanged),
        }
    }

    fn identify(&mut self, cns: u32, namespace: u32) -> Result<[u8; 4096], &'static str> {
        let data = self.dma.physical(layout::DATA);
        self.admin_command(admin::IDENTIFY, namespace, data, [cns, 0, 0, 0, 0, 0])
            .map_err(|_| "the controller did not answer IDENTIFY")?;
        Ok(self.dma.read_page(layout::DATA))
    }

    fn admin_command(&mut self, opcode: u8, namespace: u32, prp1: u64, own: [u32; 6]) -> Result<Completion, Failure> {
        let mut pair = self.admin;
        let result = self.run(&mut pair, opcode, namespace, (prp1, 0), own);
        self.admin = pair;
        result
    }

    /// Puts one command in `pair`'s SQ, rings its doorbell and waits for
    /// its answer.
    fn run(&mut self, pair: &mut Pair, opcode: u8, namespace: u32, prps: (u64, u64), own: [u32; 6]) -> Result<Completion, Failure> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let entry = command(opcode, id, namespace, prps.0, prps.1, own);
        self.dma.write_words(pair.sq + 64 * pair.tail as usize, &entry);
        let old = pair.tail;
        pair.tail = (pair.tail + 1) % pair.entries;
        // The command is in memory before the controller is told.
        fence(Ordering::SeqCst);
        self.ring(pair.id, false, old, pair.tail, pair.entries);

        let deadline = self.bus.ticks() + COMMAND_WAIT;
        loop {
            let answer = Completion::from_words(self.dma.read_words::<4>(pair.cq + 16 * pair.head as usize));
            if answer.phase == pair.phase {
                // Read the rest of it (and the data) only after the
                // phase said it is new.
                fence(Ordering::SeqCst);
                let old = pair.head;
                pair.head = (pair.head + 1) % pair.entries;
                if pair.head == 0 {
                    pair.phase = !pair.phase;
                }
                self.ring(pair.id, true, old, pair.head, pair.entries);
                if answer.id != id {
                    // A slot's command (K10), finished meanwhile: kept for
                    // `poll`. Anything else is older, and nobody's.
                    if pair.id != 0 {
                        self.keep(answer.id, answer.status);
                    }
                    continue;
                }
                return if answer.status == 0 { Ok(answer) } else { Err(Failure::Status(answer.status)) };
            }
            if self.bus.read(reg::CSTS) & reg::CSTS_FATAL != 0 {
                return Err(Failure::Fatal);
            }
            if self.bus.ticks() >= deadline {
                return Err(Failure::TimedOut);
            }
            self.bus.pause();
        }
    }

    fn wait(&mut self, limit: u64, mut done: impl FnMut(&mut B) -> bool) -> bool {
        let deadline = self.bus.ticks() + limit;
        loop {
            if done(&mut self.bus) {
                return true;
            }
            if self.bus.ticks() >= deadline {
                return false;
            }
            self.bus.pause();
        }
    }

    /// The data buffer, and how long it is: what a read left there, or
    /// what a write is to send. The controller's only during `transfer`.
    pub fn data(&mut self) -> (*mut u8, usize) {
        self.slot_data(0)
    }

    /// Slot `slot`'s data buffer (K10), as `data`.
    pub fn slot_data(&mut self, slot: usize) -> (*mut u8, usize) {
        let at = self.slot_at(slot.min(self.depth - 1));
        // SAFETY: the slot's data is inside the memory (`start`'s layout).
        (unsafe { self.dma.base.add(at) }, self.sectors_max() as usize * SECTOR)
    }

    fn slot_at(&self, slot: usize) -> usize {
        layout::DATA + slot * self.slot_stride
    }

    /// The PRP list for `bytes` at `first` (in the controller's
    /// addresses), held in the list's entries for the pages after the
    /// DMA memory's `at`: those entries are written with `first`'s pages
    /// after its own, and their address returned (PRP2). The entries are
    /// the place's own - a slot's, the scratch's - so only its command
    /// reads them.
    fn list_for(&mut self, at: usize, first: u64, bytes: usize) -> u64 {
        let index = ((at - layout::DATA) / layout::PAGE).min(511);
        let pages = bytes.div_ceil(layout::PAGE);
        if pages > 2 {
            for n in 1..pages.min(512 - index + 1) {
                let entry = first + (n * layout::PAGE) as u64;
                self.dma.write_words(layout::PRP_LIST + 8 * (index + n - 1), &[entry as u32, (entry >> 32) as u32]);
            }
        }
        self.dma.physical(layout::PRP_LIST + 8 * index)
    }

    /// How many commands it can have in flight at once (K10).
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Whether `begin` can send this transfer as one command, without
    /// waiting: whole blocks (always, with 512-byte ones), no more than
    /// one command moves. Else `transfer_in` does it, start to finish.
    pub fn one_command(&self, sector: u64, count: u32) -> bool {
        let per = self.per_block;
        let whole = per == 1 || (sector.is_multiple_of(u64::from(per)) && count.is_multiple_of(per));
        whole && count / per <= self.blocks_per_command
    }

    /// Sends slot `slot`'s transfer (`one_command` must hold) and returns
    /// at once: `poll` says when it is done (K10).
    pub fn begin(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> Result<(), Failure> {
        let first = self.dma.physical(self.slot_at(slot));
        self.begin_at(slot, write, sector, count, first)
    }

    /// `begin` of a write with Force Unit Access (j115-commit-2): `poll`
    /// says it is done only once it is on the medium.
    pub fn begin_fua(&mut self, slot: usize, sector: u64, count: u32) -> Result<(), Failure> {
        let first = self.dma.physical(self.slot_at(slot));
        self.begin_command(slot, true, true, sector, count, first)
    }

    /// `begin_at` of a write with Force Unit Access.
    pub fn begin_fua_at(&mut self, slot: usize, sector: u64, count: u32, data: u64) -> Result<(), Failure> {
        self.begin_command(slot, true, true, sector, count, data)
    }

    /// As `begin`, but the data at `data` in the controller's addresses:
    /// a client's memory mapped for it through the IOMMU (K80), one
    /// unbroken run, page-aligned. The slot's part of the PRP list is
    /// written for it - and written back to the slot's own pages by the
    /// next `begin` - so commands in other slots are not touched.
    pub fn begin_at(&mut self, slot: usize, write: bool, sector: u64, count: u32, data: u64) -> Result<(), Failure> {
        self.begin_command(slot, write, false, sector, count, data)
    }

    /// `begin_at`'s work; `fua` sets a write's Force Unit Access.
    fn begin_command(&mut self, slot: usize, write: bool, fua: bool, sector: u64, count: u32, data: u64) -> Result<(), Failure> {
        assert!(slot < self.depth && self.flight[slot].is_none(), "slot {slot} is not free");
        assert!(count >= 1 && self.one_command(sector, count), "not one command: {count} at {sector}");
        self.awake()?;
        let per = u64::from(self.per_block);
        let (lba, blocks) = (sector / per, count / self.per_block);
        let at = self.slot_at(slot);
        let bytes = blocks as usize * self.namespace.block_size as usize;
        let list = self.list_for(at, data, bytes);
        let prps = prps(data, list, bytes);
        let own = [lba as u32, (lba >> 32) as u32, (blocks - 1) | if write && fua { io::FUA } else { 0 }, 0, 0, 0];
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let entry = command(if write { io::WRITE } else { io::READ }, id, self.namespace.id, prps.0, prps.1, own);
        // The slot's queue (K79): slots spread over the queues.
        let q = slot % self.queues;
        let mut pair = self.io[q];
        self.dma.write_words(pair.sq + 64 * pair.tail as usize, &entry);
        let old = pair.tail;
        pair.tail = (pair.tail + 1) % pair.entries;
        self.io[q] = pair;
        self.flight[slot] = Some((id, self.bus.ticks()));
        // The command is in memory before the controller is told.
        fence(Ordering::SeqCst);
        self.ring(pair.id, false, old, pair.tail, pair.entries);
        Ok(())
    }

    /// A slot whose command has finished, and how (K10); None if none
    /// has yet. A command past COMMAND_WAIT, or a controller that says it
    /// failed: the controller is reset, and every slot in flight fails.
    pub fn poll(&mut self) -> Option<(usize, Result<(), Failure>)> {
        if let Some(kept) = self.stash.iter_mut().find_map(Option::take) {
            return Some(kept);
        }
        if self.flight.iter().all(Option::is_none) {
            return None;
        }
        // Each queue's CQ, round from where the last look stopped (K79).
        for k in 0..self.queues {
            let q = (self.next_poll + k) % self.queues;
            let mut pair = self.io[q];
            let answer = Completion::from_words(self.dma.read_words::<4>(pair.cq + 16 * pair.head as usize));
            if answer.phase == pair.phase {
                // As in `run`: the rest only after the phase said it is new.
                fence(Ordering::SeqCst);
                let old = pair.head;
                pair.head = (pair.head + 1) % pair.entries;
                if pair.head == 0 {
                    pair.phase = !pair.phase;
                }
                self.io[q] = pair;
                self.next_poll = q + 1;
                self.ring(pair.id, true, old, pair.head, pair.entries);
                self.keep(answer.id, answer.status);
                return self.stash.iter_mut().find_map(Option::take);
            }
        }
        let now = self.bus.ticks();
        let late = self.flight.iter().flatten().any(|&(_, sent)| now >= sent + COMMAND_WAIT);
        let failure = if self.bus.read(reg::CSTS) & reg::CSTS_FATAL != 0 {
            Failure::Fatal
        } else if late {
            Failure::TimedOut
        } else {
            return None;
        };
        // Every slot in flight fails; `reset` stashes them.
        let _ = self.reset_failing(failure);
        self.stash.iter_mut().find_map(Option::take)
    }

    /// An answer to `id`: if it is a slot's command, kept for `poll`.
    fn keep(&mut self, id: u16, status: u16) {
        let Some(slot) = self.flight.iter().position(|f| matches!(f, Some((cid, _)) if *cid == id)) else { return };
        self.flight[slot] = None;
        let result = if status == 0 { Ok(()) } else { Err(Failure::Status(status)) };
        if let Some(free) = self.stash.iter_mut().find(|s| s.is_none()) {
            *free = Some((slot, result));
        }
    }

    /// `reset`, with every slot in flight failed by `failure` - the reset
    /// forgets the queues, and so their commands.
    fn reset_failing(&mut self, failure: Failure) -> Result<(), &'static str> {
        for slot in 0..SLOTS_MAX {
            if self.flight[slot].take().is_some() {
                if let Some(free) = self.stash.iter_mut().find(|s| s.is_none()) {
                    *free = Some((slot, Err(failure)));
                }
            }
        }
        self.enable()?;
        self.create_io_queues()?;
        // Its features were reset with it: APST again, if it was on. A
        // refusal now leaves it off - the disk works without.
        // The reset turned it off: until it is given again nothing holds
        // a table (device-idle-2: else a later `set_apst` of the same
        // table would send nothing and leave it off). The limit is kept,
        // so the next reset tries again.
        self.apst_given = None;
        if let Some((latency, no_deepest)) = self.apst_latency {
            let _ = self.enable_apst(latency, no_deepest);
        }
        Ok(())
    }

    /// The disk's size in sectors of 512 bytes.
    pub fn sectors(&self) -> u64 {
        self.namespace.blocks * u64::from(self.per_block)
    }

    /// The most sectors one `transfer` moves. With big blocks, a block
    /// less at each end: a request's first and last may be partly
    /// outside it (K8).
    pub fn sectors_max(&self) -> u32 {
        let edges = 2 * (self.per_block as usize - 1) * SECTOR;
        ((self.data_max - edges) / SECTOR) as u32
    }

    /// The most one command moves, in sectors; `transfer` uses as many
    /// as it needs.
    pub fn sectors_per_command(&self) -> u32 {
        self.blocks_per_command * self.per_block
    }

    /// `count` sectors from `sector` on, between the disk and the data
    /// buffer - in as many commands as the controller's limit needs. The
    /// caller checks the range against `sectors()`.
    ///
    /// With big blocks (K8), the request covers blocks `first..=last`.
    /// A read reads them all, then moves what was asked for to the
    /// buffer's start. A write moves the data up by its offset in the
    /// first block, fills the bytes before and after it from the disk's
    /// own blocks (read into `scratch`), and writes the whole blocks.
    ///
    /// After a timeout or a fatal error the controller is reset and its
    /// queues made again, so that the next request has a chance.
    pub fn transfer(&mut self, write: bool, sector: u64, count: u32) -> Result<(), Failure> {
        self.transfer_in(0, write, sector, count)
    }

    /// `transfer`, with slot `slot`'s data (K10). Other slots' commands
    /// may be in flight meanwhile: their answers are kept (`run`).
    pub fn transfer_in(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> Result<(), Failure> {
        self.transfer_with(slot, write, false, sector, count)
    }

    /// `transfer_in` of a write with Force Unit Access (j115-commit-2):
    /// each of its commands is (a block read around it is not a write).
    pub fn transfer_fua_in(&mut self, slot: usize, sector: u64, count: u32) -> Result<(), Failure> {
        self.transfer_with(slot, true, true, sector, count)
    }

    fn transfer_with(&mut self, slot: usize, write: bool, fua: bool, sector: u64, count: u32) -> Result<(), Failure> {
        assert!(count >= 1 && count <= self.sectors_max(), "a transfer of {count} sectors");
        assert!(slot < self.depth, "slot {slot} of {}", self.depth);
        let data_at = self.slot_at(slot);
        self.awake()?;
        let per = u64::from(self.per_block);
        let (first, last) = (sector / per, (sector + u64::from(count) - 1) / per);
        let blocks = (last - first + 1) as u32;
        let block = self.namespace.block_size as usize;
        let head = (sector % per) as usize * SECTOR;
        let length = count as usize * SECTOR;
        let tail = head + length; // where the data ends in the blocks
        let whole = blocks as usize * block;
        if write && (head != 0 || tail != whole) {
            // SAFETY: the slot's data is inside the memory (`start`'s
            // layout, `new`'s promise).
            let data = unsafe { self.dma.base.add(data_at) };
            // SAFETY: `head + length` is at most `data_max` (`sectors_max`
            // leaves a block's room at each end); `copy` allows overlap.
            unsafe { core::ptr::copy(data, data.add(head), length) };
            let scratch = self.scratch;
            if head != 0 {
                self.blocks(false, false, first, 1, scratch)?;
                // SAFETY: `scratch` holds a block, and `head` is less.
                unsafe { core::ptr::copy_nonoverlapping(self.dma.base.add(scratch), data, head) };
            }
            if tail != whole {
                self.blocks(false, false, last, 1, scratch)?;
                let at = tail - (blocks as usize - 1) * block; // in the last block
                // SAFETY: `at..block` of `scratch`, to `tail..whole` of
                // the data: both inside, and apart.
                unsafe { core::ptr::copy_nonoverlapping(self.dma.base.add(scratch + at), data.add(tail), whole - tail) };
            }
        }
        self.blocks(write, fua, first, blocks, data_at)?;
        if !write && head != 0 {
            // SAFETY: as above.
            let data = unsafe { self.dma.base.add(data_at) };
            // SAFETY: `head + length` is inside the data, as above.
            unsafe { core::ptr::copy(data.add(head), data, length) };
        }
        Ok(())
    }

    /// `count` blocks from `lba` on, between the disk and the DMA
    /// memory at `offset` (the data, or `scratch`), in commands of at
    /// most `blocks_per_command`.
    fn blocks(&mut self, write: bool, fua: bool, lba: u64, count: u32, offset: usize) -> Result<(), Failure> {
        let block = self.namespace.block_size as usize;
        let mut done = 0;
        while done < count {
            let n = (count - done).min(self.blocks_per_command);
            let at = offset + done as usize * block;
            let first = self.dma.physical(at);
            // The list entries for the pages after `first`'s, put back
            // to the DMA memory's own (a slot's last command may have
            // been on a client's memory, K80); `scratch` is one page and
            // needs none.
            let list = self.list_for(at, first, n as usize * block);
            let prps = prps(first, list, n as usize * block);
            let start = lba + u64::from(done);
            let own = [start as u32, (start >> 32) as u32, (n - 1) | if write && fua { io::FUA } else { 0 }, 0, 0, 0];
            let opcode = if write { io::WRITE } else { io::READ };
            let mut pair = self.io[0];
            let result = self.run(&mut pair, opcode, self.namespace.id, prps, own);
            self.io[0] = pair;
            match result {
                Ok(_) => done += n,
                Err(failure) => {
                    if matches!(failure, Failure::TimedOut | Failure::Fatal) {
                        let _ = self.reset();
                    }
                    return Err(failure);
                }
            }
        }
        Ok(())
    }

    /// Everything written onto the medium: one FLUSH command for the
    /// namespace. Reset after a timeout or fatal error, as `transfer`.
    pub fn flush(&mut self) -> Result<(), Failure> {
        self.awake()?;
        // On the first queue. A flush covers what the controller has
        // finished, whichever queue it came by; the service flushes only
        // with nothing in flight.
        let mut pair = self.io[0];
        let result = self.run(&mut pair, io::FLUSH, self.namespace.id, (0, 0), [0; 6]);
        self.io[0] = pair;
        if let Err(failure) = result {
            if matches!(failure, Failure::TimedOut | Failure::Fatal) {
                let _ = self.reset();
            }
            return Err(failure);
        }
        Ok(())
    }

    /// `count` sectors from `first` no longer needed (J117): the whole
    /// blocks among them deallocated by Dataset Management, one range
    /// in slot 0's data (nothing is in flight: the service's promise).
    /// A range with no whole block is done at once - nothing to free.
    pub fn discard(&mut self, first: u64, count: u32) -> Result<(), Failure> {
        let Some((block, blocks)) = discard_blocks(first, count, self.per_block) else { return Ok(()) };
        self.awake()?;
        let at = self.slot_at(0);
        self.dma.write_words(at, &dataset_range(block, blocks));
        let list = self.dma.physical(at);
        let mut pair = self.io[0];
        let result = self.run(&mut pair, io::DATASET_MANAGEMENT, self.namespace.id, (list, 0), [0, io::DEALLOCATE, 0, 0, 0, 0]);
        self.io[0] = pair;
        if let Err(failure) = result {
            if matches!(failure, Failure::TimedOut | Failure::Fatal) {
                let _ = self.reset();
            }
            return Err(failure);
        }
        Ok(())
    }

    /// Sectors per block (1, or 8 for 4 KiB blocks): a discard's
    /// granularity.
    pub fn per_block(&self) -> u32 {
        self.per_block
    }

    /// Before the power goes (K8): a flush, then CC.SHN "normal
    /// shutdown", and a wait until CSTS.SHST says it is done - the
    /// controller has saved what it keeps in its own memory. The
    /// standard gives no limit but RTD3E; ten seconds, as Linux's
    /// default. A request after this starts the controller again.
    pub fn shut_down(&mut self) -> Result<(), &'static str> {
        self.flush().map_err(|_| "the flush before shutting down failed")?;
        let config = self.bus.read(reg::CC);
        self.bus.write(reg::CC, (config & !reg::CC_SHUTDOWN) | reg::CC_SHUTDOWN_NORMAL);
        self.shut = true;
        if !self.wait(SHUTDOWN_WAIT, |bus| bus.read(reg::CSTS) & reg::CSTS_SHUTDOWN == reg::CSTS_SHUTDOWN_DONE) {
            return Err("the controller did not say its shutdown was done");
        }
        Ok(())
    }

    /// After `shut_down`, started again for the next request.
    fn awake(&mut self) -> Result<(), Failure> {
        if self.shut {
            self.reset().map_err(|_| Failure::Fatal)?;
            self.shut = false;
        }
        Ok(())
    }

    /// Off and on again, with fresh queues: what follows a controller
    /// that stopped answering.
    pub fn reset(&mut self) -> Result<(), &'static str> {
        self.reset_failing(Failure::TimedOut)
    }
}
