//! The driver's sequence, run against a simulated NVMe controller.
//!
//! `Sim` is a controller with one disk, its namespaces a view of it.
//! Its registers behave as the standard says: CC.EN on makes it ready
//! (after checking the admin queues), off forgets every queue; the
//! doorbells make it run the commands between its head and the new
//! tail, and post answers with the right phase. Each command is read out
//! of the memory the driver wrote it to and checked: its opcode, its
//! namespace, its PRPs - the data is moved through them, page by page -
//! and the controller's transfer limit. What it finds wrong it panics
//! on, so a test fails at the first rule the driver breaks.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

const PHYSICAL: u64 = 0x0040_0000;
// Smaller under Miri, which interprets every byte copied (K187).
const BLOCKS: u64 = if cfg!(miri) { 512 } else { 8192 };


/// The DMA memory: bytes, page-aligned as real DMA memory is. The driver
/// reads and writes it in 32- and 64-bit words; in a `Vec<u8>` those were
/// at any address, and a misaligned word is undefined behaviour, which
/// Miri found (K187), as in usb's.
///
/// And one base pointer for everyone: the driver's `Dma` and the
/// simulator's slices both come from it. With the driver's pointer taken
/// through a `&mut [u8]`, each slice the simulator took afterwards was a
/// new exclusive borrow that made the driver's pointer invalid - Rust's
/// aliasing rules, which Miri checks: the simulator plays a device, which
/// on a real machine is outside Rust altogether.
pub struct Memory {
    pages: Vec<Page>,
    length: usize,
    base: *mut u8,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory::new(0)
    }
}

#[derive(Clone, Copy)]
#[repr(C, align(4096))]
struct Page([u8; 4096]);

impl Memory {
    pub fn new(length: usize) -> Memory {
        let mut pages = std::vec![Page([0; 4096]); length.div_ceil(4096)];
        // From the Vec's buffer, with no reference in between; the pages
        // never move (the Vec is never grown).
        let base = pages.as_mut_ptr().cast();
        Memory { pages, length, base }
    }

    /// The memory's start, for the driver's `Dma`.
    pub fn base(&self) -> *mut u8 {
        self.base
    }

    /// Makes it `length` bytes long, if that is shorter (as Vec::truncate).
    pub fn truncate(&mut self, length: usize) {
        self.length = self.length.min(length);
    }
}

impl core::ops::Deref for Memory {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: the pages are `length` bytes and more, one after another,
        // owned by `self`.
        unsafe { core::slice::from_raw_parts(self.base, self.length) }
    }
}

impl core::ops::DerefMut for Memory {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as for `deref`, and borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.base, self.length) }
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct SubmissionQueue {
    address: u64,
    entries: u32,
    head: u32,
    cq: u16,
}

#[derive(Clone, Copy, Default, Debug)]
struct CompletionQueue {
    address: u64,
    entries: u32,
    tail: u32,
    /// What the driver has read up to (its head doorbell).
    head: u32,
    phase: bool,
    interrupts: bool,
    /// The MSI-X vector it raises (K79).
    vector: u32,
}

/// Queues a simulated controller can have: the admin pair and seven.
const SIM_QUEUES: usize = 8;

#[derive(Default)]
struct State {
    cap: u64,
    cc: u32,
    csts: u32,
    aqa: u32,
    asq: u64,
    acq: u64,
    sqs: [Option<SubmissionQueue>; SIM_QUEUES],
    cqs: [Option<CompletionQueue>; SIM_QUEUES],
    /// How many I/O queues SET FEATURES allows (K79); None: the
    /// controller refuses the command.
    queues_max: Option<u32>,
    /// The I/O queues SET FEATURES was asked for, as it answered.
    queues_allowed: Option<u32>,
    /// Word 0 of the next answer posted.
    result_next: u32,
    /// Interrupts raised, by vector (K79).
    by_vector: [u32; SIM_QUEUES],
    memory: Memory,
    disk: Vec<u8>,
    model: String,
    /// MDTS: the most one command moves, a power of two of 4 KiB pages.
    mdts: u8,
    /// The active namespaces; None: the controller does not know CNS 2.
    namespaces: Option<Vec<u32>>,
    block_shift: u8,
    time: u64,
    /// Commands carried out: (opcode, namespace, lba, blocks).
    done: Vec<(u8, u32, u64, u32)>,
    /// j115-commit-2: the reads and writes carried out with CDW12's FUA
    /// bit set: (opcode, lba).
    fua: Vec<(u8, u64)>,
    fail_next: Option<u16>,
    hang_next: bool,
    fatal_next: bool,
    interrupts: u32,
    /// How many times CC.EN went from 0 to 1.
    enables: u32,
    /// How many times CC.SHN asked for a normal shutdown (K8).
    shutdowns: u32,
    /// K10: the I/O queue's commands are not run when its doorbell rings
    /// but kept, up to this tail, until `release_reversed`.
    hold_io: bool,
    held_tail: Option<u32>,
    /// nvme-apst-1: whether it offers APST, its power states (max power,
    /// not operational, entry and exit latency), and the APST table it
    /// was given, if any.
    apsta: bool,
    vid: u16,
    power_states: Vec<PowerState>,
    apst_given: Option<Vec<u64>>,
    /// device-idle-2: how many APST SET FEATURES came, and whether the
    /// last one had APSTE on.
    apst_sets: usize,
    apst_on: bool,
    /// J117: it takes Dataset Management (ONCS bit 2).
    dataset_management: bool,
    /// doorbell-2: it offers Doorbell Buffer Config (OACS bit 8), refuses
    /// the command though it offers it, and how it keeps the EventIdx.
    dbbuf: bool,
    dbbuf_refuse: bool,
    dbbuf_mode: EventMode,
    /// The shadow page and the EventIdx page it was given.
    shadow: Option<(u64, u64)>,
    /// Doorbell Buffer Config commands carried out.
    dbbuf_configs: u32,
    /// Writes to the I/O queues' doorbell registers, and to the admin
    /// queue's.
    io_doorbells: u32,
    admin_doorbells: u32,
}

/// How a simulated controller with doorbell buffers keeps its EventIdx
/// (doorbell-2).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum EventMode {
    /// As QEMU's: told by the register, it writes the EventIdx up to
    /// where it ran - so every next entry is asked for, and rung.
    #[default]
    Rung,
    /// A controller that looks at the shadow page by itself (each
    /// `pause`), and so never asks: its EventIdx just behind its head.
    Polls,
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

impl State {
    fn at(&mut self, physical: u64, length: usize) -> &mut [u8] {
        let start = physical.checked_sub(PHYSICAL).expect("an address below the DMA memory") as usize;
        assert!(start + length <= self.memory.len(), "an address past the DMA memory: {physical:#x}+{length}");
        &mut self.memory[start..start + length]
    }

    fn word(&mut self, physical: u64) -> u32 {
        u32::from_le_bytes(self.at(physical, 4).try_into().unwrap())
    }

    fn stride(&self) -> usize {
        reg::doorbell_stride(self.cap)
    }

    /// doorbell-2: a word of the shadow page (`event`: false) or of the
    /// EventIdx page (true), at a doorbell's offset.
    fn shadow_word(&mut self, offset: usize, event: bool) -> Option<u32> {
        let (shadow, events) = self.shadow?;
        Some(self.word(if event { events } else { shadow } + offset as u64))
    }

    fn set_event(&mut self, offset: usize, value: u32) {
        let Some((_, events)) = self.shadow else { return };
        self.at(events + offset as u64, 4).copy_from_slice(&value.to_le_bytes());
    }

    /// After running queue `n`'s commands up to its head: the EventIdx of
    /// its SQ tail and CQ head, as `dbbuf_mode` says.
    fn update_events(&mut self, n: usize) {
        if n == 0 || self.shadow.is_none() {
            return;
        }
        let stride = self.stride();
        let (sq, cq) = (self.sqs[n].unwrap(), self.cqs[n].unwrap());
        let (sq_event, cq_event) = match self.dbbuf_mode {
            EventMode::Rung => (sq.head, cq.head),
            EventMode::Polls => ((sq.head + sq.entries - 1) % sq.entries, (cq.head + cq.entries - 1) % cq.entries),
        };
        self.set_event(dbbuf::sq_tail(n, stride), sq_event);
        self.set_event(dbbuf::cq_head(n, stride), cq_event);
    }

    /// The pieces of memory `bytes` of data are in, by its PRPs.
    fn pieces(&mut self, prp1: u64, prp2: u64, bytes: usize) -> Vec<(u64, usize)> {
        let page = layout::PAGE as u64;
        let first = (page - prp1 % page).min(bytes as u64) as usize;
        let mut pieces = vec![(prp1, first)];
        let rest = bytes - first;
        let pages = rest.div_ceil(layout::PAGE);
        if pages == 1 {
            assert_eq!(prp2 % page, 0, "PRP2 must be a page");
            pieces.push((prp2, rest));
        } else if pages > 1 {
            assert_eq!(prp2 % 8, 0, "a PRP list must be 8-byte aligned");
            assert!(prp2 % page + 8 * pages as u64 <= page, "this simulator does not follow chained lists");
            for n in 0..pages {
                let entry = u64::from(self.word(prp2 + 8 * n as u64)) | u64::from(self.word(prp2 + 8 * n as u64 + 4)) << 32;
                assert_eq!(entry % page, 0, "a PRP list entry must be a page");
                pieces.push((entry, (rest - n * layout::PAGE).min(layout::PAGE)));
            }
        } else {
            assert_eq!(prp2, 0, "PRP2 set for data in one page");
        }
        pieces
    }

    fn post(&mut self, cq: u16, sq: u16, sq_head: u32, id: u16, status: u16) {
        let mut q = self.cqs[usize::from(cq)].expect("an answer for a queue that does not exist");
        // doorbell-2: an I/O queue's head as the shadow page says - it may
        // be ahead of what the register was last told.
        if cq != 0 {
            let stride = self.stride();
            if let Some(head) = self.shadow_word(dbbuf::cq_head(usize::from(cq), stride), false) {
                assert!(head < q.entries, "a shadow head past the queue's end");
                q.head = head;
            }
        }
        assert_ne!((q.tail + 1) % q.entries, q.head, "the completion queue is full: the driver did not read it");
        let result = core::mem::take(&mut self.result_next);
        let words = [result, 0, sq_head | u32::from(sq) << 16, u32::from(id) | u32::from(q.phase) << 16 | u32::from(status) << 17];
        let address = q.address + 16 * u64::from(q.tail);
        for (n, word) in words.iter().enumerate() {
            self.at(address + 4 * n as u64, 4).copy_from_slice(&word.to_le_bytes());
        }
        q.tail = (q.tail + 1) % q.entries;
        if q.tail == 0 {
            q.phase = !q.phase;
        }
        if q.interrupts {
            self.interrupts += 1;
            self.by_vector[q.vector as usize] += 1;
        }
        self.cqs[usize::from(cq)] = Some(q);
    }

    /// K10: what the I/O queue held, run last first - a controller that
    /// finishes commands in its own order, as real ones do.
    fn release_reversed(&mut self) {
        let Some(tail) = self.held_tail.take() else { return };
        let mut sq = self.sqs[1].expect("no I/O queue");
        let mut commands = Vec::new();
        while sq.head != tail {
            let address = sq.address + 64 * u64::from(sq.head);
            commands.push((0..16).map(|i| self.word(address + 4 * i)).collect::<Vec<u32>>());
            sq.head = (sq.head + 1) % sq.entries;
        }
        self.sqs[1] = Some(sq);
        for c in commands.iter().rev() {
            let (opcode, id) = (c[0] as u8, (c[0] >> 16) as u16);
            let status = self.execute(1, opcode, c);
            self.post(sq.cq, 1, sq.head, id, status);
        }
    }

    /// Runs what queue `n`'s SQ holds, up to `tail`.
    fn run(&mut self, n: usize, tail: u32) {
        let mut sq = self.sqs[n].expect("a doorbell for a queue that does not exist");
        assert!(tail < sq.entries, "a tail past the queue's end");
        while sq.head != tail {
            let address = sq.address + 64 * u64::from(sq.head);
            let c: Vec<u32> = (0..16).map(|i| self.word(address + 4 * i)).collect();
            sq.head = (sq.head + 1) % sq.entries;
            self.sqs[n] = Some(sq);
            let (opcode, id) = (c[0] as u8, (c[0] >> 16) as u16);
            assert_eq!((c[0] >> 8) & 0xFF, 0, "no fused commands, PRPs only");
            if self.hang_next {
                self.hang_next = false;
                continue;
            }
            if self.fatal_next {
                self.fatal_next = false;
                self.csts |= reg::CSTS_FATAL;
                return;
            }
            let status = match self.fail_next.take() {
                Some(status) => status,
                None => self.execute(n, opcode, &c),
            };
            self.post(sq.cq, n as u16, sq.head, id, status);
        }
        self.update_events(n);
    }

    fn execute(&mut self, queue: usize, opcode: u8, c: &[u32]) -> u16 {
        let prp1 = u64::from(c[6]) | u64::from(c[7]) << 32;
        let prp2 = u64::from(c[8]) | u64::from(c[9]) << 32;
        let namespace = c[1];
        if queue == 0 {
            match opcode {
                admin::IDENTIFY => {
                    let mut page = vec![0u8; 4096];
                    match c[10] & 0xFF {
                        admin::CNS_CONTROLLER => {
                            page[24..64].fill(b' ');
                            page[24..24 + self.model.len()].copy_from_slice(self.model.as_bytes());
                            page[77] = self.mdts;
                            page[516..520].copy_from_slice(&4u32.to_le_bytes());
                            if !self.power_states.is_empty() {
                                page[263] = (self.power_states.len() - 1) as u8;
                            }
                            page[265] = u8::from(self.apsta);
                            page[0..2].copy_from_slice(&self.vid.to_le_bytes());
                            for (n, ps) in self.power_states.iter().enumerate() {
                                let at = 2048 + 32 * n;
                                page[at..at + 2].copy_from_slice(&ps.max_power.to_le_bytes());
                                page[at + 3] = if ps.non_operational { 0b10 } else { 0 };
                                page[at + 4..at + 8].copy_from_slice(&ps.entry_us.to_le_bytes());
                                page[at + 8..at + 12].copy_from_slice(&ps.exit_us.to_le_bytes());
                            }
                            if self.dataset_management {
                                page[520] = ONCS_DATASET_MANAGEMENT as u8;
                            }
                            if self.dbbuf {
                                page[256..258].copy_from_slice(&dbbuf::OACS_DOORBELL_BUFFER.to_le_bytes());
                            }
                        }
                        admin::CNS_NAMESPACE => {
                            let active = self.namespaces.clone().unwrap_or(vec![1]);
                            if !active.contains(&namespace) {
                                return 0x0B; // invalid namespace
                            }
                            let blocks = self.disk.len() as u64 >> self.block_shift;
                            page[0..8].copy_from_slice(&blocks.to_le_bytes());
                            page[26] = 1; // format 1 in use
                            page[128 + 4 + 2] = self.block_shift;
                            page[128 + 2] = 12; // format 0: 4 KiB, not in use
                        }
                        admin::CNS_NAMESPACES => {
                            let Some(list) = self.namespaces.clone() else { return 0x02 }; // invalid field
                            for (i, id) in list.iter().enumerate() {
                                page[4 * i..4 * i + 4].copy_from_slice(&id.to_le_bytes());
                            }
                        }
                        cns => panic!("IDENTIFY of CNS {cns}"),
                    }
                    assert_eq!(prp1 % layout::PAGE as u64, 0, "IDENTIFY's answer goes to a page");
                    self.at(prp1, 4096).copy_from_slice(&page);
                    0
                }
                admin::SET_FEATURES if c[10] & 0xFF == admin::FEATURE_APST => {
                    if !self.apsta {
                        return 0x02; // invalid field
                    }
                    let table: Vec<u64> = self.at(prp1, 256).chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                    self.apst_sets += 1;
                    self.apst_on = c[11] & 1 == 1;
                    // Off (device-idle-2): APSTE clear, the table empty.
                    if !self.apst_on {
                        assert!(table.iter().all(|&e| e == 0), "APST off with an empty table");
                    }
                    self.apst_given = self.apst_on.then_some(table);
                    0
                }
                admin::SET_FEATURES => {
                    assert_eq!(c[10] & 0xFF, admin::FEATURE_QUEUES, "only the number of queues is set");
                    assert!(self.cqs[1].is_none(), "the number of queues set after queues were made");
                    let Some(max) = self.queues_max else { return 0x02 }; // invalid field
                    let (sqs, cqs) = ((c[11] & 0xFFFF) + 1, (c[11] >> 16) + 1);
                    assert_eq!(sqs, cqs, "as many SQs as CQs");
                    let allowed = sqs.min(max);
                    self.queues_allowed = Some(allowed);
                    self.result_next = (allowed - 1) | (allowed - 1) << 16;
                    0
                }
                admin::CREATE_CQ => {
                    let (id, entries) = ((c[10] & 0xFFFF) as usize, (c[10] >> 16) + 1);
                    assert_eq!(c[11] & 1, 1, "physically contiguous");
                    let (interrupts, vector) = (c[11] & 2 != 0, c[11] >> 16);
                    assert!(interrupts || vector == 0, "a vector for a queue that does not interrupt");
                    assert!(entries <= reg::queue_entries_max(self.cap) && entries >= 2);
                    assert_eq!(prp1 % layout::PAGE as u64, 0);
                    assert!(id >= 1 && id < SIM_QUEUES && self.cqs[id].is_none(), "a CQ made twice, or as the admin one");
                    // More than one I/O queue only as many as SET FEATURES
                    // allowed (K79); one always.
                    assert!(id == 1 || self.queues_allowed.is_some_and(|n| id as u32 <= n), "CQ {id}: more queues than were allowed");
                    let shadow = self.shadow.is_some_and(|(a, b)| prp1 == a || prp1 == b);
                    let clash = shadow || self.cqs.iter().flatten().any(|q| q.address == prp1) || self.sqs.iter().flatten().any(|q| q.address == prp1);
                    assert!(!clash, "two queues in one page");
                    self.cqs[id] = Some(CompletionQueue { address: prp1, entries, tail: 0, head: 0, phase: true, interrupts, vector });
                    0
                }
                admin::CREATE_SQ => {
                    let (id, entries) = ((c[10] & 0xFFFF) as usize, (c[10] >> 16) + 1);
                    assert_eq!(c[11] & 1, 1, "physically contiguous");
                    let cq = (c[11] >> 16) as u16;
                    assert!(self.cqs[usize::from(cq)].is_some(), "an SQ for a CQ that does not exist");
                    assert!(entries <= reg::queue_entries_max(self.cap) && entries >= 2);
                    assert!(id >= 1 && self.sqs[id].is_none());
                    assert!(!self.shadow.is_some_and(|(a, b)| prp1 == a || prp1 == b), "an SQ on a doorbell buffer");
                    self.sqs[id] = Some(SubmissionQueue { address: prp1, entries, head: 0, cq });
                    // A controller that polls says so as the queue is made:
                    // its EventIdx behind 0, so no doorbell is asked for.
                    if self.dbbuf_mode == EventMode::Polls && self.cqs[id].is_some() {
                        self.update_events(id);
                    }
                    0
                }
                admin::DOORBELL_BUFFER_CONFIG => {
                    assert!(self.dbbuf, "Doorbell Buffer Config sent to a controller without it");
                    assert!(self.cqs[1].is_none(), "the doorbell buffers given after I/O queues were made");
                    if self.dbbuf_refuse {
                        return 0x01; // invalid opcode
                    }
                    let page = layout::PAGE as u64;
                    assert!(prp1 % page == 0 && prp2 % page == 0 && prp1 != prp2, "two pages of their own");
                    for at in [prp1, prp2] {
                        assert!(self.at(at, layout::PAGE).iter().all(|&b| b == 0), "a doorbell buffer not zeroed");
                        let clash = at == self.asq || at == self.acq;
                        assert!(!clash, "a doorbell buffer on an admin queue");
                    }
                    self.shadow = Some((prp1, prp2));
                    self.dbbuf_configs += 1;
                    0
                }
                other => panic!("admin opcode {other:#x}"),
            }
        } else {
            let active = self.namespaces.clone().unwrap_or(vec![1]);
            assert!(active.contains(&namespace), "I/O to namespace {namespace}, which is not active");
            if opcode == io::FLUSH {
                assert_eq!((prp1, prp2), (0, 0), "a flush has no data");
                self.done.push((opcode, namespace, 0, 0));
                return 0;
            }
            if opcode == io::DATASET_MANAGEMENT {
                // One range, deallocated: its blocks read as zeros after
                // (as QEMU's do with discard=unmap).
                assert!(self.dataset_management, "Dataset Management sent to a controller without it");
                assert_eq!((c[10], c[11]), (0, io::DEALLOCATE), "one range, deallocated");
                let range = self.at(prp1, 16).to_vec();
                let word = |n: usize| u32::from_le_bytes(range[4 * n..4 * n + 4].try_into().unwrap());
                let (blocks, lba) = (word(1), u64::from(word(2)) | u64::from(word(3)) << 32);
                if lba + u64::from(blocks) > (self.disk.len() >> self.block_shift) as u64 {
                    return 0x80;
                }
                let shift = self.block_shift;
                self.disk[(lba as usize) << shift..((lba + u64::from(blocks)) as usize) << shift].fill(0);
                self.done.push((opcode, namespace, lba, blocks));
                return 0;
            }
            let lba = u64::from(c[10]) | u64::from(c[11]) << 32;
            let blocks = (c[12] & 0xFFFF) + 1;
            let bytes = (blocks as usize) << self.block_shift;
            let limit = layout::PAGE << self.mdts;
            assert!(self.mdts == 0 || bytes <= limit, "{bytes} bytes in one command: more than MDTS allows");
            if lba + u64::from(blocks) > (self.disk.len() >> self.block_shift) as u64 {
                return 0x80; // LBA out of range
            }
            let mut offset = (lba as usize) << self.block_shift;
            for (address, length) in self.pieces(prp1, prp2, bytes) {
                match opcode {
                    io::READ => {
                        let data = self.disk[offset..offset + length].to_vec();
                        self.at(address, length).copy_from_slice(&data);
                    }
                    io::WRITE => {
                        let data = self.at(address, length).to_vec();
                        self.disk[offset..offset + length].copy_from_slice(&data);
                    }
                    other => panic!("I/O opcode {other:#x}"),
                }
                offset += length;
            }
            if c[12] & io::FUA != 0 {
                self.fua.push((opcode, lba));
            }
            self.done.push((opcode, namespace, lba, blocks));
            0
        }
    }
}

impl Bus for Sim {
    fn read(&mut self, register: usize) -> u32 {
        let s = self.0.borrow();
        match register {
            reg::CAP => s.cap as u32,
            0x04 => (s.cap >> 32) as u32,
            reg::VS => 0x0001_0400,
            reg::CC => s.cc,
            reg::CSTS => s.csts,
            reg::AQA => s.aqa,
            _ => panic!("a read of register {register:#x}"),
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        let on = s.cc & reg::CC_ENABLE != 0 || s.csts & reg::CSTS_READY != 0;
        match register {
            reg::AQA | reg::ASQ | 0x2C | reg::ACQ | 0x34 => {
                assert!(!on, "the admin queues moved while the controller was on");
                match register {
                    reg::AQA => s.aqa = value,
                    reg::ASQ => s.asq = s.asq & !0xFFFF_FFFF | u64::from(value),
                    0x2C => s.asq = s.asq & 0xFFFF_FFFF | u64::from(value) << 32,
                    reg::ACQ => s.acq = s.acq & !0xFFFF_FFFF | u64::from(value),
                    _ => s.acq = s.acq & 0xFFFF_FFFF | u64::from(value) << 32,
                }
            }
            reg::CC => {
                let enable = value & reg::CC_ENABLE != 0;
                if enable && s.cc & reg::CC_ENABLE == 0 {
                    assert_eq!(value & !reg::CC_ENABLE, reg::CC_ENTRY_SIZES, "entries of 64 and 16 bytes, NVM, 4 KiB pages");
                    assert_eq!(s.asq % layout::PAGE as u64, 0, "the admin SQ must be a page");
                    assert_eq!(s.acq % layout::PAGE as u64, 0, "the admin CQ must be a page");
                    let (sq_entries, cq_entries) = ((s.aqa & 0xFFF) + 1, ((s.aqa >> 16) & 0xFFF) + 1);
                    assert!(sq_entries >= 2 && cq_entries >= 2);
                    s.sqs = [None; SIM_QUEUES];
                    s.cqs = [None; SIM_QUEUES];
                    s.queues_allowed = None;
                    s.shadow = None;
                    s.sqs[0] = Some(SubmissionQueue { address: s.asq, entries: sq_entries, head: 0, cq: 0 });
                    let interrupts = true; // the admin CQ always may, on vector 0
                    s.cqs[0] = Some(CompletionQueue { address: s.acq, entries: cq_entries, tail: 0, head: 0, phase: true, interrupts, vector: 0 });
                    s.csts = reg::CSTS_READY;
                    s.enables += 1;
                } else if !enable {
                    // Off: a reset. Every queue is gone, every error too,
                    // and what SET FEATURES said.
                    s.sqs = [None; SIM_QUEUES];
                    s.cqs = [None; SIM_QUEUES];
                    s.queues_allowed = None;
                    s.shadow = None;
                    s.csts = 0;
                }
                // A shutdown asked of a controller that is on: done at
                // once (CSTS.SHST 10). The queues stay; the next command
                // would be refused until it is reset (not simulated).
                if enable && value & reg::CC_SHUTDOWN == reg::CC_SHUTDOWN_NORMAL && s.cc & reg::CC_SHUTDOWN == 0 {
                    s.csts |= reg::CSTS_SHUTDOWN_DONE;
                    s.shutdowns += 1;
                }
                s.cc = value;
            }
            _ if register >= reg::DOORBELLS => {
                let stride = s.stride();
                let n = (register - reg::DOORBELLS) / stride;
                assert_eq!((register - reg::DOORBELLS) % stride, 0, "a doorbell between doorbells");
                assert!(s.csts & reg::CSTS_READY != 0, "a doorbell rung while the controller is off");
                if n < 2 {
                    s.admin_doorbells += 1;
                } else {
                    s.io_doorbells += 1;
                }
                if n == 2 && s.hold_io {
                    s.held_tail = Some(value);
                } else if n.is_multiple_of(2) {
                    s.run(n / 2, value);
                } else {
                    let mut q = s.cqs[n / 2].expect("a head doorbell for a queue that does not exist");
                    assert!(value < q.entries);
                    q.head = value;
                    s.cqs[n / 2] = Some(q);
                    s.update_events(n / 2);
                }
            }
            _ => panic!("a write of register {register:#x}"),
        }
    }

    fn pause(&mut self) {
        let mut s = self.0.borrow_mut();
        s.time += 1;
        // doorbell-2: a controller that polls finds new entries in the
        // shadow page by itself, unrung.
        if s.dbbuf_mode == EventMode::Polls && s.shadow.is_some() && s.csts & reg::CSTS_READY != 0 && !s.hold_io {
            let stride = s.stride();
            for n in 1..SIM_QUEUES {
                let Some(sq) = s.sqs[n] else { continue };
                let tail = s.shadow_word(dbbuf::sq_tail(n, stride), false).unwrap();
                if tail != sq.head {
                    s.run(n, tail);
                }
            }
        }
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
}

/// CAP: up to `entries` entries a queue, a timeout of 1 s, doorbells
/// 4 << `stride` apart, the NVM command set, 4 KiB pages.
fn cap(entries: u32, stride: u64) -> u64 {
    u64::from(entries - 1) | 2 << 24 | stride << 32 | 1 << 37
}

fn machine() -> Sim {
    let s = State {
        cap: cap(64, 0),
        memory: Memory::new(layout::needed(32 * layout::PAGE)),
        disk: (0..BLOCKS as usize * SECTOR).map(|i| (i * 13 + i / SECTOR) as u8).collect(),
        model: "QEMU NVMe Ctrl".into(),
        mdts: 7,
        namespaces: Some(vec![1]),
        block_shift: 9,
        queues_max: Some(64), // QEMU's default
        ..State::default()
    };
    Sim(Rc::new(RefCell::new(s)))
}

fn start(sim: &Sim, interrupts: bool) -> Result<Disk<Sim>, &'static str> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.base(), s.memory.len())
    };
    // SAFETY: the Vec stays alive (and is never resized) as long as the
    // Sim, which the Disk holds.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Disk::start(sim.clone(), dma, interrupts)
}

fn data(disk: &mut Disk<Sim>, length: usize) -> &mut [u8] {
    let (base, size) = disk.data();
    assert!(length <= size);
    // SAFETY: the data buffer, not the controller's outside `transfer`.
    unsafe { core::slice::from_raw_parts_mut(base, length) }
}

fn disk_bytes(sim: &Sim, block: u64, blocks: u64) -> Vec<u8> {
    sim.0.borrow().disk[block as usize * SECTOR..(block + blocks) as usize * SECTOR].to_vec()
}

#[test]
fn the_controller_is_set_up_and_its_namespace_found() {
    let sim = machine();
    let disk = start(&sim, true).unwrap();
    assert_eq!(disk.controller.model(), "QEMU NVMe Ctrl");
    assert_eq!(disk.namespace, Namespace { id: 1, blocks: BLOCKS, block_size: 512 });
    assert_eq!(disk.version, (1, 4));
    // 128 KiB, and with 512-byte blocks the room kept for big ones too.
    // 128 KiB: the pages kept for big blocks are not data with 512-byte
    // sectors.
    let sectors = (32 * layout::PAGE / SECTOR) as u32;
    assert_eq!(disk.sectors_max(), sectors);
    assert_eq!(disk.sectors_per_command(), sectors, "MDTS 7 is 512 KiB: more than the memory holds");
    let s = sim.0.borrow();
    assert_eq!((s.asq, s.acq), (PHYSICAL, PHYSICAL + 0x1000));
    assert_eq!(s.aqa, 15 << 16 | 15);
    let (sq, cq) = (s.sqs[1].unwrap(), s.cqs[1].unwrap());
    assert_eq!((sq.address, sq.entries, sq.cq), (PHYSICAL + 0x2000, 16, 1));
    assert_eq!((cq.address, cq.entries, cq.interrupts), (PHYSICAL + 0x3000, 16, true));
    assert_eq!(s.interrupts, 5, "three IDENTIFY answers and two queues made, on the admin CQ");
}

#[test]
fn without_an_interrupt_the_io_queue_is_quiet() {
    let sim = machine();
    let mut disk = start(&sim, false).unwrap();
    let before = sim.0.borrow().interrupts;
    disk.transfer(false, 0, 1).unwrap();
    assert!(!sim.0.borrow().cqs[1].unwrap().interrupts);
    assert_eq!(sim.0.borrow().interrupts, before);
}

#[test]
fn every_shape_of_transfer_goes_and_comes_back() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    // One sector; a page; a page and a sector (PRP2 a page); two pages;
    // two and a bit (PRP2 a list); all 256 sectors (a list of 31).
    for (n, &count) in [1u32, 8, 9, 16, 17, 256].iter().enumerate() {
        // On the disk whatever its size (smaller under Miri); with 8192
        // blocks, 1000 to 2500 as always.
        let at = (1000 + 300 * n as u64) % (BLOCKS - 256);
        let pattern: Vec<u8> = (0..count as usize * SECTOR).map(|i| (i % 253) as u8 ^ n as u8).collect();
        data(&mut disk, pattern.len()).copy_from_slice(&pattern);
        disk.transfer(true, at, count).unwrap();
        assert_eq!(disk_bytes(&sim, at, u64::from(count)), pattern, "{count} sectors written");
        data(&mut disk, pattern.len()).fill(0);
        disk.transfer(false, at, count).unwrap();
        assert_eq!(data(&mut disk, pattern.len()), &pattern[..], "{count} sectors read");
    }
    // The last block, and an LBA above 32 bits would show in word 11.
    disk.transfer(false, BLOCKS - 1, 1).unwrap();
    assert_eq!(data(&mut disk, SECTOR), &disk_bytes(&sim, BLOCKS - 1, 1)[..]);
    let done = sim.0.borrow().done.clone();
    assert_eq!(done.last(), Some(&(io::READ, 1, BLOCKS - 1, 1)));
    // And a flush: a command of its own, for the namespace, with no data.
    disk.flush().unwrap();
    assert_eq!(sim.0.borrow().done.last(), Some(&(io::FLUSH, 1, 0, 0)));
}

#[test]
fn the_phase_turns_as_the_queues_wrap() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    for n in 0..50u64 {
        disk.transfer(false, n, 1).unwrap();
        assert_eq!(data(&mut disk, SECTOR), &disk_bytes(&sim, n, 1)[..], "read {n}");
    }
    assert_eq!(sim.0.borrow().done.len(), 50, "three times round a queue of 16");
}

#[test]
fn a_small_transfer_limit_splits_a_transfer() {
    let sim = machine();
    // 16 KiB, 32 sectors a command: four pages, so each command has a
    // PRP list of its own - the part of the one list for its pages.
    sim.0.borrow_mut().mdts = 2;
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.sectors_per_command(), 32);
    let pattern: Vec<u8> = (0..256 * SECTOR).map(|i| (i / 7) as u8).collect();
    data(&mut disk, pattern.len()).copy_from_slice(&pattern);
    disk.transfer(true, 100, 256).unwrap();
    assert_eq!(disk_bytes(&sim, 100, 256), pattern);
    data(&mut disk, 256 * SECTOR).fill(0);
    disk.transfer(false, 100, 72).unwrap();
    let done = sim.0.borrow().done.clone();
    assert_eq!(done.len(), 8 + 3);
    assert_eq!(&done[8..], &[(io::READ, 1, 100, 32), (io::READ, 1, 132, 32), (io::READ, 1, 164, 8)]);
    assert_eq!(data(&mut disk, 72 * SECTOR), &pattern[..72 * SECTOR]);
    // A limit of 8 KiB: two pages, PRP2 the second - no list at all.
    let sim = machine();
    sim.0.borrow_mut().mdts = 1;
    let mut disk = start(&sim, true).unwrap();
    data(&mut disk, 256 * SECTOR).copy_from_slice(&pattern);
    disk.transfer(true, 0, 256).unwrap();
    assert_eq!(disk_bytes(&sim, 0, 256), pattern);
    assert_eq!(sim.0.borrow().done.len(), 16);
}

#[test]
fn an_error_status_comes_back_and_the_next_command_works() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().fail_next = Some(0x281); // media error: unrecovered read
    assert_eq!(disk.transfer(false, 5, 1), Err(Failure::Status(0x281)));
    disk.transfer(false, 5, 1).unwrap();
    assert_eq!(data(&mut disk, SECTOR), &disk_bytes(&sim, 5, 1)[..]);
    // The disk's own refusal of a block past its end.
    assert_eq!(disk.transfer(false, BLOCKS, 1), Err(Failure::Status(0x80)));
}

#[test]
fn a_command_that_never_ends_resets_the_controller() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hang_next = true;
    let before = sim.0.borrow().time;
    assert_eq!(disk.transfer(false, 0, 1), Err(Failure::TimedOut));
    assert!(sim.0.borrow().time - before >= COMMAND_WAIT);
    // Off and on again: whatever the controller was doing with the lost
    // command, it has forgotten it, and has new queues.
    assert_eq!(sim.0.borrow().enables, 2, "the controller was not reset");
    disk.transfer(false, 7, 2).unwrap();
    assert_eq!(data(&mut disk, 2 * SECTOR), &disk_bytes(&sim, 7, 2)[..]);
}

#[test]
fn a_fatal_controller_is_reset() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().fatal_next = true;
    assert_eq!(disk.transfer(true, 0, 1), Err(Failure::Fatal));
    assert_eq!(sim.0.borrow().csts, reg::CSTS_READY, "off and on again: no longer fatal");
    disk.transfer(false, 3, 1).unwrap();
}

#[test]
fn a_controller_left_on_is_turned_off_first() {
    // The firmware, or the driver before this one, left it on, with
    // queues of its own somewhere. The simulator panics if the admin
    // queues move while it is on.
    let sim = machine();
    let first = start(&sim, true).unwrap();
    drop(first);
    // A command issued and never answered, as a dying driver's: its I/O
    // queue's doorbell rung, the controller still busy with it.
    sim.0.borrow_mut().hang_next = true;
    sim.clone().write(reg::sq_tail(usize::from(IO_QUEUE), 4), 1);
    assert!(!sim.0.borrow().hang_next);
    assert_eq!(sim.0.borrow().cc & reg::CC_ENABLE, reg::CC_ENABLE);
    let mut second = start(&sim, true).unwrap();
    second.transfer(false, 9, 1).unwrap();
    assert_eq!(data(&mut second, SECTOR), &disk_bytes(&sim, 9, 1)[..]);
}

#[test]
fn the_first_active_namespace_is_used() {
    let sim = machine();
    sim.0.borrow_mut().namespaces = Some(vec![3, 4]);
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.namespace.id, 3);
    disk.transfer(false, 0, 1).unwrap();
    assert_eq!(sim.0.borrow().done[0].1, 3);
    // A controller without the list (before NVMe 1.1): namespace 1.
    let sim = machine();
    sim.0.borrow_mut().namespaces = None;
    assert_eq!(start(&sim, true).unwrap().namespace.id, 1);
    // An empty list.
    let sim = machine();
    sim.0.borrow_mut().namespaces = Some(vec![]);
    assert_eq!(start(&sim, true).err(), Some("the controller has no active namespace"));
}

#[test]
fn what_cannot_be_driven_is_refused() {
    let sim = machine();
    sim.0.borrow_mut().block_shift = 13;
    assert_eq!(start(&sim, true).err(), Some("the namespace's blocks are bigger than 4 KiB"));
    let sim = machine();
    sim.0.borrow_mut().cap &= !(1 << 37);
    assert_eq!(start(&sim, true).err(), Some("the controller does not speak the NVM command set"));
    let sim = machine();
    sim.0.borrow_mut().cap |= 1 << 48;
    assert_eq!(start(&sim, true).err(), Some("the controller's pages are bigger than 4 KiB"));
}

#[test]
fn wider_doorbells_and_smaller_queues() {
    let sim = machine();
    sim.0.borrow_mut().cap = cap(4, 1); // 4 entries, doorbells 8 bytes apart
    let mut disk = start(&sim, true).unwrap();
    for n in 0..10 {
        disk.transfer(false, n, 1).unwrap();
    }
    let s = sim.0.borrow();
    assert_eq!(s.sqs[1].unwrap().entries, 4);
    assert_eq!(s.done.len(), 10);
}

#[test]
fn commands_and_answers_are_laid_out_as_the_standard_says() {
    let c = command(io::READ, 0x1234, 1, 0x1_0000_5000, 0x4000, [0x8765_4321, 0x1, 255, 0, 0, 0]);
    assert_eq!(c[0], 0x1234_0002);
    assert_eq!(c[1], 1);
    assert_eq!(&c[6..10], &[0x5000, 1, 0x4000, 0]);
    assert_eq!(&c[10..13], &[0x8765_4321, 1, 255]);
    let a = Completion::from_words([7, 0, 0x0001_0003, 0x1234 | 1 << 16 | 0x281 << 17]);
    assert_eq!(a, Completion { result: 7, sq_head: 3, sq: 1, id: 0x1234, phase: true, status: 0x281 });
    assert_eq!(prps(0x5000, 0x4000, 512), (0x5000, 0));
    assert_eq!(prps(0x5000, 0x4000, 4096), (0x5000, 0));
    assert_eq!(prps(0x5000, 0x4000, 4097), (0x5000, 0x6000));
    assert_eq!(prps(0x5000, 0x4000, 8193), (0x5000, 0x4000));
    assert_eq!((reg::sq_tail(1, 4), reg::cq_head(1, 4), reg::cq_head(1, 8)), (0x1008, 0x100C, 0x1018));
    assert_eq!(reg::ready_ticks(cap(64, 0)), 100);
}

#[test]
fn identify_answers_are_read() {
    let mut page = [0u8; 4096];
    page[24..64].fill(b' ');
    page[24..37].copy_from_slice(b"Samsung 990  ");
    page[77] = 9;
    page[516..520].copy_from_slice(&1u32.to_le_bytes());
    let c = identify_controller(&page).unwrap();
    assert_eq!((c.model(), c.transfer_max, c.namespaces), ("Samsung 990", Some(9), 1));
    // The serial number (installer-gui-1): trimmed; not text, empty -
    // the controller still taken.
    assert_eq!(c.serial(), "");
    page[4..24].fill(b' ');
    page[4..12].copy_from_slice(b"S6B0NX0T");
    assert_eq!(identify_controller(&page).unwrap().serial(), "S6B0NX0T");
    page[5] = 0x01;
    assert_eq!(identify_controller(&page).unwrap().serial(), "");
    page[4..24].fill(b' ');
    page[77] = 0;
    assert_eq!(identify_controller(&page).unwrap().transfer_max, None, "0: no limit");
    page[30] = 0x07;
    assert_eq!(identify_controller(&page), Err("a name in the IDENTIFY answer is not text"));

    let mut ns = [0u8; 4096];
    ns[0..8].copy_from_slice(&1_000_000u64.to_le_bytes());
    ns[26] = 0x12; // format 2 (the high bits are metadata settings)
    ns[128 + 8 + 2] = 9;
    assert_eq!(identify_namespace(5, &ns), Ok(Namespace { id: 5, blocks: 1_000_000, block_size: 512 }));
    ns[128 + 8 + 2] = 3;
    assert!(identify_namespace(5, &ns).is_err());
    assert_eq!(identify_namespace(5, &[0; 4096]), Err("the namespace has no blocks"));
    assert_eq!(first_namespace(&[0; 4096]), None);
}

/// K8: a namespace of 4 KiB blocks, served as 512-byte sectors. Reads
/// and writes that start and end inside blocks change exactly the
/// sectors asked for, and nothing around them: the disk is compared
/// with a copy changed the same way, after each of many requests.
#[test]
fn a_namespace_of_4k_blocks_is_served_in_sectors() {
    let sim = machine();
    sim.0.borrow_mut().block_shift = 12;
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.namespace.block_size, 4096);
    assert_eq!(disk.sectors(), BLOCKS);
    assert!(disk.sectors_max() >= 256, "a request of the protocol's most must fit: {}", disk.sectors_max());
    let mut model = sim.0.borrow().disk.clone();
    let mut seed = 7u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    for round in 0..200u32 {
        let count = 1 + next(u64::from(disk.sectors_max().min(40))) as u32;
        let sector = next(BLOCKS - u64::from(count));
        let length = count as usize * SECTOR;
        let range = sector as usize * SECTOR..sector as usize * SECTOR + length;
        if round % 2 == 0 {
            let bytes: Vec<u8> = (0..length).map(|i| (i as u32 * 7 + round) as u8).collect();
            data(&mut disk, length).copy_from_slice(&bytes);
            disk.transfer(true, sector, count).unwrap();
            model[range].copy_from_slice(&bytes);
            assert!(sim.0.borrow().disk == model, "round {round}: writing {count} at {sector} changed other sectors");
        } else {
            disk.transfer(false, sector, count).unwrap();
            assert_eq!(data(&mut disk, length), &model[range], "round {round}: reading {count} at {sector}");
        }
    }
    // Every command named whole blocks of 4 KiB.
    let blocks = (BLOCKS / 8) as u64;
    assert!(sim.0.borrow().done.iter().all(|&(_, _, lba, n)| lba + u64::from(n) <= blocks));
    // The most at once, from the middle of a block to the middle of one.
    let most = disk.sectors_max();
    let bytes: Vec<u8> = (0..most as usize * SECTOR).map(|i| (i % 251) as u8).collect();
    data(&mut disk, bytes.len()).copy_from_slice(&bytes);
    disk.transfer(true, 3, most).unwrap();
    model[3 * SECTOR..3 * SECTOR + bytes.len()].copy_from_slice(&bytes);
    assert!(sim.0.borrow().disk == model);
}

/// K8: before the power goes, a flush and CC.SHN; the controller says
/// it is done. A request after that starts it again and works.
#[test]
fn shutting_down_flushes_tells_the_controller_and_can_be_undone() {
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    disk.shut_down().unwrap();
    {
        let s = sim.0.borrow();
        assert_eq!(s.shutdowns, 1);
        assert_eq!(s.csts & reg::CSTS_SHUTDOWN, reg::CSTS_SHUTDOWN_DONE);
        assert_eq!(s.done.last().map(|d| d.0), Some(io::FLUSH), "the flush first");
    }
    disk.transfer(false, 5, 2).unwrap();
    assert_eq!(data(&mut disk, 2 * SECTOR), &disk_bytes(&sim, 5, 2)[..]);
    assert_eq!(sim.0.borrow().enables, 2, "started again after the shutdown");
    // A controller that never says it is done: an error, after the wait.
    let sim = machine();
    let mut disk = start(&sim, true).unwrap();
    // Already asked, so the simulator does nothing when asked again.
    sim.0.borrow_mut().cc |= reg::CC_SHUTDOWN_NORMAL;
    assert_eq!(disk.shut_down(), Err("the controller did not say its shutdown was done"));
}

// ---- K10: several commands in flight ----------------------------------------

/// A machine with DMA memory for `slots` commands in flight.
fn machine_for(slots: usize) -> Sim {
    let sim = machine();
    sim.0.borrow_mut().memory = Memory::new(layout::needed_for(slots));
    sim
}

fn slot(disk: &mut Disk<Sim>, n: usize, length: usize) -> &mut [u8] {
    let (base, size) = disk.slot_data(n);
    assert!(length <= size);
    // SAFETY: the slot's data, not the controller's while nothing is in
    // flight in it.
    unsafe { core::slice::from_raw_parts_mut(base, length) }
}

#[test]
fn the_dma_memory_decides_how_many_slots() {
    // One slot's worth: as before K10.
    let sim = machine();
    assert_eq!(start(&sim, true).unwrap().depth(), 1);
    for slots in [2, 5, 8] {
        let sim = machine_for(slots);
        let disk = start(&sim, true).unwrap();
        assert_eq!(disk.depth(), slots);
        assert_eq!(disk.sectors_max(), 256, "each slot moves 128 KiB");
    }
    // More memory than 8 slots need: still 8.
    let sim = machine_for(11);
    assert_eq!(start(&sim, true).unwrap().depth(), SLOTS_MAX);
}

#[test]
fn commands_in_flight_finish_in_any_order_and_each_lands_in_its_slot() {
    let sim = machine_for(8);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_io = true;
    // Eight reads, each of a different place, each in its own slot -
    // places across the disk, whatever its size (BLOCKS: a small one
    // under Miri).
    let apart = BLOCKS / 8;
    for n in 0..8 {
        slot(&mut disk, n, 64 * SECTOR).fill(0xEE);
        disk.begin(n, false, apart * n as u64, 64).unwrap();
    }
    assert_eq!(disk.poll(), None, "nothing is done before the controller does it");
    sim.0.borrow_mut().release_reversed();
    let mut order = Vec::new();
    while let Some((n, result)) = disk.poll() {
        assert_eq!(result, Ok(()));
        order.push(n);
    }
    assert_eq!(order, (0..8).rev().collect::<Vec<_>>(), "answered last first, as the controller did them");
    for n in 0..8 {
        let want = disk_bytes(&sim, apart * n as u64, 64);
        assert_eq!(slot(&mut disk, n, 64 * SECTOR), &want[..], "slot {n} holds its own sectors");
    }
    // Writes from two slots at once, then read back.
    sim.0.borrow_mut().hold_io = false;
    slot(&mut disk, 3, SECTOR).fill(3);
    slot(&mut disk, 6, SECTOR).fill(6);
    disk.begin(3, true, BLOCKS - 2, 1).unwrap();
    disk.begin(6, true, BLOCKS - 1, 1).unwrap();
    let mut done = [disk.poll().unwrap().0, disk.poll().unwrap().0];
    done.sort();
    assert_eq!(done, [3, 6]);
    assert_eq!(disk_bytes(&sim, BLOCKS - 2, 2), [[3u8; SECTOR], [6u8; SECTOR]].concat());
}

#[test]
fn a_transfer_start_to_finish_keeps_the_answers_of_commands_in_flight() {
    let sim = machine_for(4);
    let mut disk = start(&sim, true).unwrap();
    disk.begin(1, false, 10, 8).unwrap();
    disk.begin(2, false, 20, 8).unwrap();
    // Their answers are in the queue when `transfer_in` waits for its
    // own: kept, not lost.
    disk.transfer_in(0, false, 30, 8).unwrap();
    assert_eq!(slot(&mut disk, 0, 8 * SECTOR), &disk_bytes(&sim, 30, 8)[..]);
    let mut done = [disk.poll().unwrap(), disk.poll().unwrap()];
    done.sort_by_key(|d| d.0);
    assert_eq!(done, [(1, Ok(())), (2, Ok(()))]);
    assert_eq!(disk.poll(), None);
    assert_eq!(slot(&mut disk, 2, 8 * SECTOR), &disk_bytes(&sim, 20, 8)[..]);
}

#[test]
fn commands_in_flight_that_never_end_fail_and_the_controller_is_reset() {
    let sim = machine_for(4);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_io = true;
    disk.begin(0, false, 0, 1).unwrap();
    disk.begin(3, false, 9, 1).unwrap();
    // Not yet late: nothing.
    sim.0.borrow_mut().time += COMMAND_WAIT - 1;
    assert_eq!(disk.poll(), None);
    sim.0.borrow_mut().time += 1;
    let mut failed = [disk.poll().unwrap(), disk.poll().unwrap()];
    failed.sort_by_key(|f| f.0);
    assert_eq!(failed, [(0, Err(Failure::TimedOut)), (3, Err(Failure::TimedOut))]);
    assert_eq!(sim.0.borrow().enables, 2, "the controller was reset");
    // And works again.
    sim.0.borrow_mut().hold_io = false;
    sim.0.borrow_mut().held_tail = None;
    disk.begin(3, false, 9, 1).unwrap();
    assert_eq!(disk.poll(), Some((3, Ok(()))));
    assert_eq!(slot(&mut disk, 3, SECTOR), &disk_bytes(&sim, 9, 1)[..]);
}

#[test]
fn four_k_blocks_go_in_flight_whole_and_parts_go_start_to_finish() {
    let sim = machine_for(4);
    sim.0.borrow_mut().block_shift = 12;
    let disk = start(&sim, true).unwrap();
    assert!(disk.one_command(8, 16), "two whole blocks");
    assert!(!disk.one_command(9, 8), "a block's worth, not on a block");
    assert!(!disk.one_command(8, 3), "part of a block");
}

fn start_queues(sim: &Sim, vectors: usize, queues: usize) -> Result<Disk<Sim>, &'static str> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.base(), s.memory.len())
    };
    // SAFETY: as in `start`.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Disk::start_queues(sim.clone(), dma, vectors, queues)
}

#[test]
fn four_queues_each_with_its_own_page_and_vector() {
    let sim = machine_for(8);
    let mut disk = start_queues(&sim, 4, 4).unwrap();
    assert_eq!(disk.queues(), 4);
    assert_eq!(disk.depth(), 8, "the more queues' pages cost no slot");
    {
        let s = sim.0.borrow();
        assert_eq!(s.queues_allowed, Some(4), "the controller told first");
        let size = layout::needed_for(8) as u64;
        for q in 1..=4 {
            let (sq, cq) = (s.sqs[q].unwrap(), s.cqs[q].unwrap());
            assert_eq!((sq.cq, cq.vector, cq.interrupts), (q as u16, q as u32 - 1, true), "queue {q}");
            if q > 1 {
                // The more queues at the memory's end, past the scratch page.
                let at = PHYSICAL + size - layout::MORE_QUEUES as u64 + 2 * (q as u64 - 2) * layout::PAGE as u64;
                assert_eq!((sq.address, cq.address), (at, at + layout::PAGE as u64));
            }
        }
    }
    // Eight reads in flight: slot n on queue n % 4, each answer raising
    // its queue's vector, each landing in its slot.
    let before = sim.0.borrow().by_vector;
    sim.0.borrow_mut().hold_io = false;
    let apart = BLOCKS / 8;
    for n in 0..8 {
        slot(&mut disk, n, 8 * SECTOR).fill(0xEE);
        disk.begin(n, false, apart * n as u64, 8).unwrap();
    }
    let mut done = Vec::new();
    while let Some((n, result)) = disk.poll() {
        assert_eq!(result, Ok(()));
        done.push(n);
    }
    done.sort();
    assert_eq!(done, (0..8).collect::<Vec<_>>());
    let after = sim.0.borrow().by_vector;
    for v in 0..4 {
        assert_eq!(after[v] - before[v], 2, "two answers on vector {v}");
    }
    for n in 0..8 {
        let want = disk_bytes(&sim, apart * n as u64, 8);
        assert_eq!(slot(&mut disk, n, 8 * SECTOR), &want[..], "slot {n} holds its own sectors");
    }
    // A transfer start to finish and a flush: on the first queue.
    disk.transfer(false, 3, 2).unwrap();
    disk.flush().unwrap();
}

#[test]
fn fewer_vectors_than_queues_share_them_and_none_means_polled() {
    let sim = machine_for(8);
    let disk = start_queues(&sim, 2, 4).unwrap();
    let s = sim.0.borrow();
    let vectors: Vec<u32> = (1..=4).map(|q| s.cqs[q].unwrap().vector).collect();
    assert_eq!(vectors, [0, 1, 0, 1]);
    drop(s);
    drop(disk);
    let sim = machine_for(8);
    let _disk = start_queues(&sim, 0, 3).unwrap();
    let s = sim.0.borrow();
    assert!((1..=3).all(|q| !s.cqs[q].unwrap().interrupts && s.cqs[q].unwrap().vector == 0));
}

#[test]
fn the_controller_decides_how_many_queues() {
    // It allows two: two.
    let sim = machine_for(8);
    sim.0.borrow_mut().queues_max = Some(2);
    let disk = start_queues(&sim, 4, 4).unwrap();
    assert_eq!(disk.queues(), 2);
    assert!(sim.0.borrow().cqs[3].is_none());
    // It refuses SET FEATURES: one, as before K79.
    let sim = machine_for(8);
    sim.0.borrow_mut().queues_max = None;
    let disk = start_queues(&sim, 4, 4).unwrap();
    assert_eq!(disk.queues(), 1);
    // One asked for: SET FEATURES is not sent at all.
    let sim = machine_for(8);
    let disk = start_queues(&sim, 1, 1).unwrap();
    assert_eq!((disk.queues(), sim.0.borrow().queues_allowed), (1, None));
    // Too little memory for the more queues' pages: refused.
    let sim = machine();
    sim.0.borrow_mut().memory = Memory::new(layout::needed(layout::PAGE));
    assert!(start_queues(&sim, 4, 4).is_err());
}

#[test]
fn a_reset_makes_every_queue_again() {
    let sim = machine_for(8);
    let mut disk = start_queues(&sim, 4, 4).unwrap();
    // A command in flight on queue 2 that never ends.
    sim.0.borrow_mut().hang_next = true;
    disk.begin(2, false, 0, 1).unwrap();
    let mut failed = None;
    for _ in 0..(COMMAND_WAIT + 10) {
        if let Some(answer) = disk.poll() {
            failed = Some(answer);
            break;
        }
        sim.0.borrow_mut().time += 1;
    }
    assert_eq!(failed, Some((2, Err(Failure::TimedOut))));
    let s = sim.0.borrow();
    assert_eq!(s.enables, 2, "reset");
    assert!((1..=4).all(|q| s.cqs[q].is_some() && s.sqs[q].is_some()), "all four made again");
    drop(s);
    // And they work: a read on each.
    for n in 0..4 {
        disk.begin(n, false, n as u64, 1).unwrap();
    }
    let mut done = 0;
    while disk.poll().is_some() {
        done += 1;
    }
    assert_eq!(done, 4);
}

/// nvme-apst-1: a laptop SSD's power states, as a Samsung 970's say -
/// three operational, then PS3 (0.21 ms in, 1.2 ms out) and PS4 (2 ms in,
/// 8 ms out), both not operational.
fn laptop_states() -> Vec<PowerState> {
    let op = |max_power| PowerState { max_power, non_operational: false, entry_us: 0, exit_us: 0 };
    vec![
        op(620),
        op(430),
        op(210),
        PowerState { max_power: 4, non_operational: true, entry_us: 210, exit_us: 1200 },
        PowerState { max_power: 1, non_operational: true, entry_us: 2000, exit_us: 8000 },
    ]
}

#[test]
fn the_apst_table_goes_to_the_shallowest_idle_state_quick_enough() {
    let states = laptop_states();
    let table = apst_table(&states, APST_LATENCY_MAX_US, false).unwrap();
    // PS3: (210 + 1200) / 20 = 70.5, so 71 ms; PS4: 10000 / 20 = 500 ms.
    let to = |state: u64, ms: u64| state << 3 | ms << 8;
    assert_eq!(&table[..5], &[to(3, 71), to(3, 71), to(3, 71), to(4, 500), 0]);
    assert!(table[5..].iter().all(|&e| e == 0));
    assert_eq!(ApstWords(&table, 5).to_string(), "PS0-PS2 to PS3 after 71 ms; PS3 to PS4 after 500 ms");

    // PS4 wakes too slowly for 5 ms: PS3 is the deepest.
    let table = apst_table(&states, 5000, false).unwrap();
    assert_eq!(&table[..5], &[to(3, 71), to(3, 71), to(3, 71), 0, 0]);
    assert_eq!(ApstWords(&table, 5).to_string(), "PS0-PS2 to PS3 after 71 ms");

    // Nothing quick enough, or no idle state at all: no table.
    assert_eq!(apst_table(&states, 1000, false), None);
    assert_eq!(apst_table(&states[..3], APST_LATENCY_MAX_US, false), None);
    assert_eq!(apst_table(&[], APST_LATENCY_MAX_US, false), None);

    // A huge latency: the idle time is capped at 24 bits.
    let slow = [PowerState { non_operational: true, entry_us: u32::MAX, exit_us: 0, max_power: 0 }];
    let op = [PowerState::default(), slow[0]];
    assert_eq!(apst_table(&op, APST_LATENCY_MAX_US, false).unwrap()[0] >> 8, (1 << 24) - 1);
}

#[test]
fn apst_is_read_from_identify_and_given_to_the_controller() {
    let sim = machine();
    {
        let mut s = sim.0.borrow_mut();
        s.apsta = true;
        s.power_states = laptop_states();
    }
    let mut disk = start(&sim, false).unwrap();
    assert!(disk.controller.apst);
    assert_eq!(disk.controller.power_state_count, 5);
    assert_eq!(&disk.controller.power_states[..5], &laptop_states()[..]);
    let table = disk.enable_apst(APST_LATENCY_MAX_US, false).unwrap().unwrap();
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&table[..]));
    // And the disk still works after.
    disk.transfer(false, 3, 1).unwrap();
    // A reset forgets features: the table is given again.
    sim.0.borrow_mut().apst_given = None;
    disk.reset().unwrap();
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&table[..]));
    disk.transfer(false, 4, 1).unwrap();
}

#[test]
fn without_apst_nothing_is_asked() {
    // QEMU's: no APSTA, one power state.
    let sim = machine();
    let mut disk = start(&sim, false).unwrap();
    assert!(!disk.controller.apst);
    assert_eq!(disk.controller.power_state_count, 1);
    assert_eq!(disk.enable_apst(APST_LATENCY_MAX_US, false), Ok(None));
    assert_eq!(sim.0.borrow().apst_given, None);
    // States, but no APSTA: not asked either.
    let sim = machine();
    sim.0.borrow_mut().power_states = laptop_states();
    let mut disk = start(&sim, false).unwrap();
    assert_eq!(disk.enable_apst(APST_LATENCY_MAX_US, false), Ok(None));
    assert_eq!(sim.0.borrow().apst_given, None);
}

#[test]
fn the_deepest_state_can_be_left_out() {
    let states = laptop_states();
    let to = |state: u64, ms: u64| state << 3 | ms << 8;
    let table = apst_table(&states, APST_LATENCY_MAX_US, true).unwrap();
    assert_eq!(&table[..5], &[to(3, 71), to(3, 71), to(3, 71), 0, 0]);
    // Only one idle state, and it is the deepest: no table.
    assert_eq!(apst_table(&states[..4], APST_LATENCY_MAX_US, true), None);
}

#[test]
fn known_drives_are_found_by_pci_ids_or_by_model() {
    let quirk = |pv, pd, v, m| apst_quirk(pv, pd, v, m, &Dmi::default()).map(|q| (q.quirk, q.name));
    assert_eq!(quirk(0x2646, 0x2263, 0x2646, "KINGSTON SA2000M8500G"), Some((ApstQuirk::NoDeepest, "Kingston A2000")));
    assert_eq!(quirk(0x8086, 0xf1a5, 0x8086, "INTEL SSDPEKKW256G7"), Some((ApstQuirk::NoDeepest, "Intel 600P/P3100")));
    // By model, the space padding aside; another model of the vendor is not.
    assert_eq!(quirk(0x1179, 0x0115, 0x1179, "THNSF5256GPUK TOSHIBA                   "), Some((ApstQuirk::NoApst, "Toshiba THNSF5256GPUK")));
    assert_eq!(quirk(0x1179, 0x0115, 0x1179, "THNSF5512GPUK TOSHIBA"), None);
    // The X5 shares the 970 Evo Plus's PCI IDs: by model only.
    assert_eq!(quirk(0x144d, 0xa808, 0x144d, "Samsung Portable SSD X5"), Some((ApstQuirk::NoDeepest, "Samsung Portable SSD X5")));
    assert_eq!(quirk(0x144d, 0xa808, 0x144d, "Samsung SSD 970 EVO Plus 1TB"), None);
    // QEMU's.
    assert_eq!(quirk(0x1b36, 0x0010, 0x1b36, "QEMU NVMe Ctrl"), None);
    // Every entry is found by its own key, and no key is listed twice.
    for (n, q) in APST_QUIRKS.iter().enumerate() {
        assert!(APST_QUIRKS[..n].iter().all(|other| other.drive != q.drive), "{} twice", q.name);
    }
}

#[test]
fn machine_keyed_quirks_need_the_machine() {
    let dell = Dmi { sys_vendor: "Dell Inc.", product_name: "XPS 15 9550", ..Dmi::default() };
    let asus = Dmi { board_vendor: "ASUSTeK COMPUTER INC.", board_name: "PRIME Z370-A", ..Dmi::default() };
    let n60z = Dmi { board_vendor: "LENOVO", board_name: "LXKT-ZXEG-N6", ..Dmi::default() };
    let quirk = |pv, pd, dmi: &Dmi| apst_quirk(pv, pd, pv, "x", dmi).map(|q| q.quirk);
    assert_eq!(quirk(0x144d, 0xa802, &dell), Some(ApstQuirk::NoDeepest));
    assert_eq!(quirk(0x144d, 0xa802, &Dmi { product_name: "Precision 5510", ..dell }), Some(ApstQuirk::NoDeepest));
    assert_eq!(quirk(0x144d, 0xa802, &Dmi { product_name: "XPS 13 9350", ..dell }), None, "another Dell");
    assert_eq!(quirk(0x144d, 0xa802, &Dmi::default()), None, "no SMBIOS: no machine quirk");
    assert_eq!(quirk(0x144d, 0xa804, &asus), Some(ApstQuirk::NoApst));
    assert_eq!(quirk(0x144d, 0xa804, &Dmi { board_vendor: "ASUS", ..asus }), None, "the maker is compared too");
    assert_eq!(quirk(0x144d, 0xa804, &dell), None);
    // Exactly, as strcmp - but trailing spaces from the firmware aside.
    assert_eq!(quirk(0x144d, 0xa804, &Dmi { board_name: "PRIME Z370-A  ", ..asus }), Some(ApstQuirk::NoApst));
    assert_eq!(quirk(0x144d, 0xa804, &Dmi { board_name: "PRIME Z370-A II", ..asus }), None);
    // The N60z: any drive, and no APST beats an Intel 600P's no-deepest.
    assert_eq!(quirk(0x1b36, 0x0010, &n60z), Some(ApstQuirk::NoApst));
    assert_eq!(quirk(0x8086, 0xf1a5, &n60z), Some(ApstQuirk::NoApst));
    assert_eq!(quirk(0x8086, 0xf1a5, &Dmi::default()), Some(ApstQuirk::NoDeepest));
}

#[test]
fn the_switch_and_the_quirks_decide_together() {
    assert_eq!(apst_option(""), ApstOption::Default);
    assert_eq!(apst_option("nvme.apst=off"), ApstOption::Off);
    assert_eq!(apst_option("nvme.apst=force nvme.x=1"), ApstOption::Force);
    assert_eq!(apst_option("nvme.apst=off nvme.apst=force"), ApstOption::Force);
    assert_eq!(apst_option("nvme.apst=maybe"), ApstOption::Unknown("maybe"));
    let no_apst = apst_quirk(0x1179, 0, 0x1179, "THNSF5256GPUK TOSHIBA", &Dmi::default()).unwrap();
    let no_deepest = apst_quirk(0x2646, 0x2263, 0, "", &Dmi::default()).unwrap();
    assert_eq!(apst_plan(ApstOption::Default, None), ApstPlan::On { no_deepest: None, forced: None });
    assert_eq!(apst_plan(ApstOption::Off, None), ApstPlan::OffByOption);
    assert_eq!(apst_plan(ApstOption::Off, Some(no_deepest)), ApstPlan::OffByOption);
    assert_eq!(apst_plan(ApstOption::Default, Some(no_apst)), ApstPlan::OffByQuirk(no_apst));
    assert_eq!(apst_plan(ApstOption::Unknown("x"), Some(no_apst)), ApstPlan::OffByQuirk(no_apst));
    assert_eq!(apst_plan(ApstOption::Default, Some(no_deepest)), ApstPlan::On { no_deepest: Some(no_deepest), forced: None });
    assert_eq!(apst_plan(ApstOption::Force, Some(no_apst)), ApstPlan::On { no_deepest: None, forced: Some(no_apst) });
}

#[test]
fn a_quirked_drive_is_given_the_table_without_its_deepest_state() {
    let sim = machine();
    {
        let mut s = sim.0.borrow_mut();
        s.apsta = true;
        s.vid = 0x144d;
        s.model = "Samsung Portable SSD X5".into();
        s.power_states = laptop_states();
    }
    let mut disk = start(&sim, false).unwrap();
    assert_eq!(disk.controller.vendor, 0x144d);
    let quirk = apst_quirk(0x144d, 0xa808, disk.controller.vendor, disk.controller.model(), &Dmi::default()).unwrap();
    assert_eq!(quirk.quirk, ApstQuirk::NoDeepest);
    let table = disk.enable_apst(APST_LATENCY_MAX_US, true).unwrap().unwrap();
    assert_eq!(table[3], 0, "PS3 goes nowhere: PS4 is left out");
    // After a reset, the same table: still without PS4.
    sim.0.borrow_mut().apst_given = None;
    disk.reset().unwrap();
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&table[..]));
}

/// J117: a discard deallocates the whole blocks inside it, by one
/// Dataset Management range; a controller that does not say it takes the
/// command is not sent one (the driver answers UNSUPPORTED before that).
#[test]
fn a_discard_deallocates_the_whole_blocks_inside_it() {
    assert_eq!(discard_blocks(0, 16, 1), Some((0, 16)));
    assert_eq!(discard_blocks(3, 16, 8), Some((1, 1)), "sectors 3-18 hold one whole 4 KiB block: 8-15");
    assert_eq!(discard_blocks(3, 10, 8), None, "no whole block in sectors 3-12");
    assert_eq!(dataset_range(0x1_0000_0002, 7), [0, 7, 2, 1]);

    let sim = machine();
    assert!(!start(&sim, true).unwrap().controller.dataset_management);
    sim.0.borrow_mut().dataset_management = true;
    sim.0.borrow_mut().block_shift = 12;
    let mut disk = start(&sim, true).unwrap();
    assert!(disk.controller.dataset_management);
    assert_eq!(disk.per_block(), 8);
    let before = disk_bytes(&sim, 0, BLOCKS);
    disk.discard(3, 40).unwrap();
    let after = disk_bytes(&sim, 0, BLOCKS);
    // Blocks 1-4 (sectors 8-39) zeroed; sectors 3-7 and 40-42 kept.
    assert!(after[8 * SECTOR..40 * SECTOR].iter().all(|&b| b == 0));
    assert_eq!(after[..8 * SECTOR], before[..8 * SECTOR]);
    assert_eq!(after[40 * SECTOR..], before[40 * SECTOR..]);
    assert_eq!(sim.0.borrow().done.last(), Some(&(io::DATASET_MANAGEMENT, 1, 1, 4)));
    // Nothing whole: no command at all.
    let commands = sim.0.borrow().done.len();
    disk.discard(41, 5).unwrap();
    assert_eq!(sim.0.borrow().done.len(), commands);
    // A transfer after it works as before.
    disk.transfer(false, 0, 8).unwrap();
    assert_eq!(data(&mut disk, 8 * SECTOR), &before[..8 * SECTOR]);
}

// ---- doorbell-2: shadow doorbells (Doorbell Buffer Config) -----------------

#[test]
fn need_event_is_the_interval_just_given_going_round() {
    // The plain definition: `event` among old, old+1, ... new-1, modulo
    // the queue's size - checked against the 16-bit formula for every
    // index of small queues, and the sizes this driver and QEMU use.
    for entries in [2u32, 3, 4, 5, 7, 16, 64] {
        for old in 0..entries {
            for new in 0..entries {
                for event in 0..entries {
                    let given = (event + entries - old) % entries < (new + entries - old) % entries;
                    assert_eq!(dbbuf::need_event(event, new, old, entries), given, "entries {entries}, old {old}, new {new}, event {event}");
                }
            }
        }
    }
    // Nothing new: never rung. An EventIdx past the end: always.
    assert!(!dbbuf::need_event(3, 5, 5, 16));
    assert!(dbbuf::need_event(16, 5, 4, 16));
    assert!(dbbuf::need_event(u32::MAX, 0, 15, 16));
    // A queue as big as NVMe allows: 65536 entries, its wrap exact too.
    assert!(dbbuf::need_event(65535, 1, 65534, 65536));
    assert!(dbbuf::need_event(0, 1, 65534, 65536));
    assert!(!dbbuf::need_event(1, 1, 65534, 65536));
    assert!(!dbbuf::need_event(65533, 1, 65534, 65536));
}

#[test]
fn the_shadow_slots_are_where_the_doorbells_are() {
    for dstrd in 0..4u64 {
        let stride = reg::doorbell_stride(dstrd << 32);
        for q in 0..=QUEUES_MAX {
            assert_eq!(dbbuf::sq_tail(q, stride) + reg::DOORBELLS, reg::sq_tail(q, stride));
            assert_eq!(dbbuf::cq_head(q, stride) + reg::DOORBELLS, reg::cq_head(q, stride));
        }
        assert!(dbbuf::fits(QUEUES_MAX, stride), "DSTRD {dstrd}: four queues' slots in a page");
    }
    // 4 KiB apart: queue 1's head is past the page.
    assert!(!dbbuf::fits(1, 4096));
    assert!(dbbuf::fits(0, 1024));
}

fn machine_with_dbbuf(slots: usize, mode: EventMode) -> Sim {
    let sim = machine_for(slots);
    {
        let mut s = sim.0.borrow_mut();
        s.dbbuf = true;
        s.dbbuf_mode = mode;
    }
    sim
}

/// Writes and reads back every shape, through slots in flight and
/// through `transfer` - what the doorbells must carry.
fn traffic(sim: &Sim, disk: &mut Disk<Sim>) {
    for n in 0..20u64 {
        let count = [1u32, 8, 9, 64][n as usize % 4];
        let at = (n * 97) % (BLOCKS - 64);
        let pattern: Vec<u8> = (0..count as usize * SECTOR).map(|i| (i % 251) as u8 ^ n as u8).collect();
        data(disk, pattern.len()).copy_from_slice(&pattern);
        disk.transfer(true, at, count).unwrap();
        assert_eq!(disk_bytes(sim, at, u64::from(count)), pattern);
        data(disk, pattern.len()).fill(0);
        disk.transfer(false, at, count).unwrap();
        assert_eq!(data(disk, pattern.len()), &pattern[..]);
    }
    // Every slot in flight at once, more times than the queue has entries.
    for round in 0..5u64 {
        for n in 0..disk.depth() {
            disk.begin(n, false, round * 64 + n as u64 * 8, 8).unwrap();
        }
        let mut done = 0;
        while done < disk.depth() {
            if let Some((_, result)) = disk.poll() {
                assert_eq!(result, Ok(()));
                done += 1;
            } else {
                disk.bus.pause();
            }
        }
    }
}

#[test]
fn a_controller_without_doorbell_buffers_is_not_asked() {
    let sim = machine_for(2);
    let mut disk = start(&sim, true).unwrap();
    assert!(!disk.controller.doorbell_buffer);
    assert_eq!(disk.doorbells, Doorbells::NotOffered);
    traffic(&sim, &mut disk);
    let s = sim.0.borrow();
    assert_eq!(s.dbbuf_configs, 0);
    assert!(s.io_doorbells > 0, "the registers rung as before");
    // K281 (small-power-1): every move rung, and counted so.
    assert_eq!(disk.rings, Rings { moved: u64::from(s.io_doorbells), rung: u64::from(s.io_doorbells) });
    assert_eq!(format!("{}", Rings { moved: 400, rung: 120 }), "the I/O doorbells: 120 of 400 tail and head moves rung (30%)");
    assert_eq!(format!("{}", Rings::default()), "the I/O doorbells: 0 of 0 tail and head moves rung");
}

#[test]
fn the_doorbell_buffers_are_two_pages_before_the_more_queues() {
    let sim = machine_with_dbbuf(2, EventMode::Rung);
    let mut disk = start(&sim, true).unwrap();
    assert!(disk.controller.doorbell_buffer, "OACS bit 8 read");
    assert_eq!(disk.doorbells, Doorbells::Shadow);
    assert_eq!(disk.depth(), 2, "the two pages cost no slot");
    let size = layout::needed_for(2) as u64;
    // One queue: no more queues, so the memory's last two pages.
    let shadow = PHYSICAL + size - layout::DOORBELL_BUFFERS as u64;
    assert_eq!(sim.0.borrow().shadow, Some((shadow, shadow + layout::PAGE as u64)));
    // Past the scratch page: no slot's data, nor the scratch, is in them.
    let (slot, length) = disk.slot_data(1);
    let slot_end = PHYSICAL + (slot as usize + length - sim.0.borrow().memory.base() as usize) as u64;
    assert!(slot_end + layout::PAGE as u64 <= shadow);
    traffic(&sim, &mut disk);
    // As QEMU does, it asks for every entry: rung as often as before,
    // and the shadow page holds the queue's tail and head.
    let mut s = sim.0.borrow_mut();
    assert!(s.io_doorbells > 0);
    let stride = s.stride();
    let (sq, cq) = (s.sqs[1].unwrap(), s.cqs[1].unwrap());
    assert_eq!(s.shadow_word(dbbuf::sq_tail(1, stride), false), Some(sq.head), "the shadow tail is the last given");
    assert_eq!(s.shadow_word(dbbuf::cq_head(1, stride), false), Some(cq.head));
}

#[test]
fn a_controller_that_polls_is_never_rung_for_io() {
    let sim = machine_with_dbbuf(4, EventMode::Polls);
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.doorbells, Doorbells::Shadow);
    let admin_before = sim.0.borrow().admin_doorbells;
    traffic(&sim, &mut disk);
    disk.flush().unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.io_doorbells, 0, "every I/O command found in the shadow page, no register written");
    assert_eq!(s.admin_doorbells, admin_before, "no admin command meanwhile");
    // K281 (small-power-1): every move counted, none rung - the admin
    // queue's never counted.
    assert_eq!(disk.rings.rung, 0);
    assert!(disk.rings.moved > s.done.len() as u64, "a tail a command, and heads");
    assert!(s.done.len() > 40);
}

#[test]
fn the_admin_queue_keeps_its_doorbells() {
    let sim = machine_with_dbbuf(2, EventMode::Polls);
    let mut disk = start(&sim, true).unwrap();
    let before = sim.0.borrow().admin_doorbells;
    // An admin command after the buffers were given: APST's, rung.
    sim.0.borrow_mut().apsta = true;
    sim.0.borrow_mut().power_states = vec![PowerState { max_power: 900, non_operational: false, entry_us: 0, exit_us: 0 }, PowerState { max_power: 100, non_operational: true, entry_us: 1000, exit_us: 1000 }];
    disk.controller.apst = true;
    disk.controller.power_states[..2].copy_from_slice(&sim.0.borrow().power_states);
    disk.controller.power_state_count = 2;
    let _ = disk.enable_apst(100_000, false);
    assert_eq!(sim.0.borrow().admin_doorbells, before + 2, "SQ tail and CQ head, through the registers");
    // And the admin queue's shadow slots say the same as its registers,
    // for a controller that would read them.
    let mut s = sim.0.borrow_mut();
    let stride = s.stride();
    let (sq, cq) = (s.sqs[0].unwrap(), s.cqs[0].unwrap());
    assert_eq!(s.shadow_word(dbbuf::sq_tail(0, stride), false), Some(sq.head));
    assert_eq!(s.shadow_word(dbbuf::cq_head(0, stride), false), Some(cq.head));
}

#[test]
fn a_refused_doorbell_buffer_config_leaves_the_registers() {
    let sim = machine_with_dbbuf(2, EventMode::Polls);
    sim.0.borrow_mut().dbbuf_refuse = true;
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.doorbells, Doorbells::Refused);
    traffic(&sim, &mut disk);
    let s = sim.0.borrow();
    assert!(s.shadow.is_none());
    assert!(s.io_doorbells > 0, "rung as before");
}

#[test]
fn one_slots_memory_has_no_room_for_the_buffers() {
    let sim = machine();
    sim.0.borrow_mut().dbbuf = true;
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.doorbells, Doorbells::NoRoom);
    assert_eq!(disk.sectors_max(), (32 * layout::PAGE / SECTOR) as u32, "the data as before");
    traffic(&sim, &mut disk);
    assert_eq!(sim.0.borrow().dbbuf_configs, 0);
}

#[test]
fn doorbells_too_far_apart_for_a_page_go_without() {
    let sim = machine_with_dbbuf(2, EventMode::Polls);
    sim.0.borrow_mut().cap = cap(64, 10); // 4 KiB apart
    let mut disk = start(&sim, true).unwrap();
    assert_eq!(disk.doorbells, Doorbells::NoRoom);
    traffic(&sim, &mut disk);
}

#[test]
fn a_reset_gives_the_buffers_again_zeroed() {
    let sim = machine_with_dbbuf(2, EventMode::Polls);
    let mut disk = start(&sim, true).unwrap();
    traffic(&sim, &mut disk);
    // The shadow page now holds tails and heads past 0; the controller
    // reset forgets the buffers and the queues - both start again at 0
    // (the simulator checks the pages are zero when given).
    disk.reset().unwrap();
    assert_eq!(disk.doorbells, Doorbells::Shadow);
    assert_eq!(sim.0.borrow().dbbuf_configs, 2);
    traffic(&sim, &mut disk);
    assert_eq!(sim.0.borrow().io_doorbells, 0);
}

#[test]
fn four_queues_shadowed_each_in_its_own_slot() {
    let sim = machine_with_dbbuf(8, EventMode::Polls);
    let mut disk = start_queues(&sim, 4, 4).unwrap();
    assert_eq!((disk.queues(), disk.depth(), disk.doorbells), (4, 8, Doorbells::Shadow));
    let size = layout::needed_for(8) as u64;
    let shadow = PHYSICAL + size - layout::MORE_QUEUES as u64 - layout::DOORBELL_BUFFERS as u64;
    assert_eq!(sim.0.borrow().shadow, Some((shadow, shadow + layout::PAGE as u64)));
    sim.0.borrow_mut().hold_io = false;
    traffic(&sim, &mut disk);
    let mut s = sim.0.borrow_mut();
    assert_eq!(s.io_doorbells, 0);
    let stride = s.stride();
    for q in 1..=4 {
        let sq = s.sqs[q].unwrap();
        assert_eq!(s.shadow_word(dbbuf::sq_tail(q, stride), false), Some(sq.head), "queue {q}'s own slot");
    }
}

#[test]
fn the_longest_wake_is_an_option() {
    // device-idle-1 (K83/K246): a number is the longest wake an idle
    // state may take, in microseconds, as Linux's
    // default_ps_max_latency_us; 0 is off; the last word counts.
    assert_eq!(apst_option("nvme.apst=5000"), ApstOption::Latency(5000));
    assert_eq!(apst_option("nvme.apst=0"), ApstOption::Off);
    assert_eq!(apst_option("nvme.apst=force nvme.apst=250000"), ApstOption::Latency(250_000));
    for bad in ["+5", "5ms", "", "99999999999", "-1"] {
        let words = format!("nvme.apst={bad}");
        assert_eq!(apst_option(&words), ApstOption::Unknown(bad), "{bad:?}");
    }
    assert_eq!(apst_latency(ApstOption::Latency(5000)), 5000);
    for other in [ApstOption::Default, ApstOption::Force, ApstOption::Unknown("x")] {
        assert_eq!(apst_latency(other), APST_LATENCY_MAX_US);
    }
    // A number leaves the quirks as the default does: a NoApst drive
    // stays off, only `force` passes it.
    assert_eq!(apst_plan(ApstOption::Latency(5000), None), ApstPlan::On { no_deepest: None, forced: None });
    // The profiles' choices on the laptop's states: performance's 5 ms
    // keeps PS4 (8 ms to wake) out, the saver's 250 ms keeps it in.
    let states = laptop_states();
    assert_eq!(apst_table(&states, apst_latency(apst_option("nvme.apst=5000")), false).unwrap()[3], 0);
    assert_ne!(apst_table(&states, apst_latency(apst_option("nvme.apst=250000")), false).unwrap()[3], 0);
    assert_eq!(Wake(100_000).to_string(), "100 ms");
    assert_eq!(Wake(1500).to_string(), "1500 µs");
}

#[test]
fn a_profile_change_reaches_a_running_controller() {
    // device-idle-2: a run-time `options` message asks only what it
    // names, and keeps the start's quirk.
    assert_eq!(apst_target(apst_option("ahci.lpm=min_power"), None), None, "nothing about APST");
    assert_eq!(apst_target(apst_option("nvme.apst=5ms"), None), None, "not known: ignored");
    assert_eq!(apst_target(apst_option("nvme.apst=5000"), None), Some(Some((5000, false))));
    assert_eq!(apst_target(apst_option("nvme.apst=0"), None), Some(None));
    let no_apst = APST_QUIRKS.iter().find(|q| q.quirk == ApstQuirk::NoApst).unwrap();
    assert_eq!(apst_target(apst_option("nvme.apst=250000"), Some(no_apst)), Some(None), "the quirk still wins");
    assert_eq!(apst_target(apst_option("nvme.apst=force"), Some(no_apst)), Some(Some((APST_LATENCY_MAX_US, false))));

    let sim = machine();
    {
        let mut s = sim.0.borrow_mut();
        s.apsta = true;
        s.power_states = laptop_states();
    }
    let mut disk = start(&sim, false).unwrap();
    let balanced = disk.enable_apst(APST_LATENCY_MAX_US, false).unwrap().unwrap();
    assert_eq!(sim.0.borrow().apst_sets, 1);
    // The saver's 250 ms gives the same table on these states (PS4
    // wakes within 100 ms already): nothing sent.
    assert_eq!(disk.set_apst(Some((250_000, false))), Ok(ApstChange::Unchanged));
    assert_eq!(sim.0.borrow().apst_sets, 1);
    // Performance's 5 ms: PS4 left out - a new table, sent once.
    let ApstChange::On(quick) = disk.set_apst(Some((5000, false))).unwrap() else { panic!("not on") };
    assert_ne!(quick, balanced);
    assert_eq!(quick[3], 0, "no PS4");
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&quick[..]));
    assert_eq!(disk.set_apst(Some((5000, false))), Ok(ApstChange::Unchanged), "the same words twice: no command");
    assert_eq!(sim.0.borrow().apst_sets, 2);
    // Nothing quick enough for 1 ms: off, not the old table kept.
    assert_eq!(disk.set_apst(Some((1000, false))), Ok(ApstChange::NoneWithin(1000)));
    assert!(!sim.0.borrow().apst_on);
    // ... and a reset leaves it off.
    disk.reset().unwrap();
    assert_eq!(sim.0.borrow().apst_sets, 3, "nothing given again after a reset");
    assert_eq!(disk.set_apst(None), Ok(ApstChange::Unchanged), "already off");
    // On again, then off as asked; the reset gives the latest table.
    assert_eq!(disk.set_apst(Some((APST_LATENCY_MAX_US, false))), Ok(ApstChange::On(balanced)));
    sim.0.borrow_mut().apst_given = None;
    disk.reset().unwrap();
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&balanced[..]));
    assert_eq!(disk.set_apst(None), Ok(ApstChange::Off));
    assert!(!sim.0.borrow().apst_on);
    assert_eq!(sim.0.borrow().apst_sets, 6);
    disk.transfer(false, 3, 1).unwrap();

    // A reset whose APST is refused (review of device-idle-2): the
    // driver no longer counts the old table as given, so asking for it
    // again sends it.
    assert_eq!(disk.set_apst(Some((APST_LATENCY_MAX_US, false))), Ok(ApstChange::On(balanced)));
    sim.0.borrow_mut().apsta = false; // refuses SET FEATURES APST now
    disk.reset().unwrap();
    sim.0.borrow_mut().apsta = true;
    assert_eq!(disk.set_apst(Some((APST_LATENCY_MAX_US, false))), Ok(ApstChange::On(balanced)));
    assert_eq!(sim.0.borrow().apst_given.as_deref(), Some(&balanced[..]));

    // Off from the start and never on (nvme.apst=off): off again sends
    // nothing - the firmware's own setting is left, as at the start.
    let sim = machine();
    sim.0.borrow_mut().apsta = true;
    sim.0.borrow_mut().power_states = laptop_states();
    let mut disk = start(&sim, false).unwrap();
    assert_eq!(disk.set_apst(None), Ok(ApstChange::Unchanged));
    assert_eq!(sim.0.borrow().apst_sets, 0);
    // No APST offered (QEMU's): nothing, whatever is asked.
    let sim = machine();
    let mut disk = start(&sim, false).unwrap();
    assert_eq!(disk.set_apst(Some((5000, false))), Ok(ApstChange::Unchanged));
    assert_eq!(sim.0.borrow().apst_sets, 0);
}

// ---- j115-commit-2: writes with Force Unit Access ----------------------------

#[test]
fn a_write_with_fua_sets_cdw12_bit_30_and_no_other_command_does() {
    let sim = machine_for(4);
    let mut disk = start(&sim, true).unwrap();
    // Plain reads and writes: no FUA.
    slot(&mut disk, 1, 8 * SECTOR).fill(1);
    disk.begin(1, true, 16, 8).unwrap();
    disk.begin(2, false, 40, 8).unwrap();
    while disk.poll().is_some() {}
    disk.transfer(true, 3, 2).unwrap();
    assert!(sim.0.borrow().fua.is_empty(), "FUA where none was asked: {:?}", sim.0.borrow().fua);
    // In flight, from the slot and from other memory (K80's way).
    slot(&mut disk, 1, 8 * SECTOR).fill(7);
    disk.begin_fua(1, 64, 8).unwrap();
    assert_eq!(disk.poll().map(|(n, r)| (n, r.is_ok())), Some((1, true)));
    assert_eq!(disk_bytes(&sim, 64, 8), vec![7u8; 8 * SECTOR]);
    let at = PHYSICAL + layout::DATA as u64;
    disk.begin_fua_at(0, 200, 1, at).unwrap();
    while disk.poll().is_some() {}
    assert_eq!(sim.0.borrow().fua, [(io::WRITE, 64), (io::WRITE, 200)]);
    // The length and the rest of CDW12 are as without it.
    assert_eq!(&sim.0.borrow().done[sim.0.borrow().done.len() - 2..], &[(io::WRITE, 1, 64, 8), (io::WRITE, 1, 200, 1)]);
}

#[test]
fn a_write_with_fua_split_or_inside_4k_blocks_has_it_on_each_write_only() {
    // A limit of 16 KiB a command: 72 sectors are three writes, each FUA.
    let sim = machine();
    sim.0.borrow_mut().mdts = 2;
    let mut disk = start(&sim, true).unwrap();
    let pattern: Vec<u8> = (0..72 * SECTOR).map(|i| (i / 3) as u8).collect();
    data(&mut disk, pattern.len()).copy_from_slice(&pattern);
    disk.transfer_fua_in(0, 100, 72).unwrap();
    assert_eq!(disk_bytes(&sim, 100, 72), pattern);
    assert_eq!(sim.0.borrow().fua, [(io::WRITE, 100), (io::WRITE, 132), (io::WRITE, 164)]);
    // 4 KiB blocks, part of one written: the block read (no FUA), then
    // written whole with it.
    let sim = machine();
    sim.0.borrow_mut().block_shift = 12;
    let mut disk = start(&sim, true).unwrap();
    data(&mut disk, 3 * SECTOR).fill(9);
    disk.transfer_fua_in(0, 9, 3).unwrap();
    assert_eq!(disk_bytes(&sim, 9, 3), vec![9u8; 3 * SECTOR]);
    assert_eq!(sim.0.borrow().fua, [(io::WRITE, 1)], "the write of block 1, and only it");
    assert!(sim.0.borrow().done.iter().any(|&(op, _, lba, _)| op == io::READ && lba == 1), "the block read first");
}
