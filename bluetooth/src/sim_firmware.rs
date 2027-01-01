//! The simulated radio's ROM, as a maker's radio that wants firmware
//! (k219-firmware-1): what `firmware` is tested against on the host.
//!
//! A `Rom` given to the radio (`Radio::with_rom`) answers the maker's
//! vendor commands as the real radios do, as far as the host can tell,
//! and checks what it is sent as strictly as `firmware` should send it:
//!
//! - **Realtek**: Read Local Version says the chip (company 93, its LMP
//!   subversion, HCI revision and version) until it is patched, then
//!   another subversion; Read ROM Version its ROM version; Download takes
//!   the pieces only with their indexes in order (0, 1, ... 7F, 1, ...),
//!   the last with bit 7, and keeps a digest of the bytes.
//! - **Broadcom**: company 15; vendor commands only after Download
//!   Minidriver; Launch RAM, then the next Reset, and it is patched.
//! - **Intel**: a bootloader (legacy or TLV Read Version) that refuses
//!   HCI Reset; Read Boot Params (legacy); Secure Send's headers checked
//!   by type, order and length (RSA, or ECDSA for `sbe_type` 1), then the
//!   data fragments, each whole commands ending on a 4-byte boundary;
//!   20 ms after the last fragment, the download's result (vendor event
//!   06: 0, or 1 when told to refuse); Intel Reset with the boot address
//!   kept, not completed (as over USB), and 30 ms later the boot event
//!   (02) - from then on it is the operational firmware.
//!
//! Anything out of order is a `Firmware::Wrong` note and an error status,
//! so a test sees it.

use super::{event, Note, Out};
use crate::firmware::{company, vop, INTEL_CSS_ECDSA, INTEL_CSS_RSA, INTEL_EVENT_BOOTED, INTEL_EVENT_DOWNLOADED};
use crate::{ev, op};

/// Which maker's radio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomKind {
    Realtek { lmp_subversion: u16, hci_revision: u16, hci_version: u8, rom_version: u8 },
    Broadcom { lmp_subversion: u16 },
    IntelLegacy { hw_variant: u8, hw_revision: u8, fw_revision: u8, dev_revid: u16 },
    IntelTlv { cnvi_top: u32, cnvr_top: u32, cnvi_bt: u32, sbe_type: u8 },
}

/// What the ROM did, for the log and the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmware {
    /// Patched: the bytes taken and their digest (`digest`).
    Patched { bytes: u32, digest: u32 },
    /// An Intel radio booted its firmware at this address.
    Booted { address: u32 },
    /// Something sent out of order or malformed: what.
    Wrong(&'static str),
}

/// FNV-1a, over everything a patch sent: tests compute the same.
pub fn digest(start: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(start, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}
pub const DIGEST_START: u32 = 0x811C_9DC5;

/// The subversion a patched Realtek chip says (no chip's ROM one).
pub const REALTEK_PATCHED_SUBVERSION: u16 = 0x9999;

#[derive(Clone, Copy, Debug)]
pub struct Rom {
    pub kind: RomKind,
    pub patched: bool,
    /// The patch's bytes so far, and their digest.
    pub bytes: u32,
    pub digest: u32,
    /// Realtek: the next piece's number.
    pieces: usize,
    /// Broadcom: Download Minidriver came; Launch RAM came.
    minidriver: bool,
    launched: bool,
    pub records: u32,
    /// Intel: header bytes taken by fragment type (0, 3, 2), data bytes
    /// since the last 4-byte boundary, the result's time, the boot's.
    header: [usize; 3],
    stage: u8,
    pub refuse: bool,
    result_at: Option<u64>,
    boot_at: Option<u64>,
    pub boot_address: Option<u32>,
    pub ddc_records: u32,
    /// Intel: Secure Send's fragments, as they came (to check pieces).
    pub fragments: u32,
    /// Intel: where the data's commands are: a header's bytes so far, or
    /// the parameters still to come.
    command_header: [u8; 3],
    header_have: u8,
    body_left: usize,
}

impl Rom {
    pub fn new(kind: RomKind) -> Rom {
        Rom {
            kind,
            patched: false,
            bytes: 0,
            digest: DIGEST_START,
            pieces: 0,
            minidriver: false,
            launched: false,
            records: 0,
            header: [0; 3],
            stage: 0,
            refuse: false,
            result_at: None,
            boot_at: None,
            boot_address: None,
            ddc_records: 0,
            fragments: 0,
            command_header: [0; 3],
            header_have: 0,
            body_left: 0,
        }
    }

    fn intel(&self) -> bool {
        matches!(self.kind, RomKind::IntelLegacy { .. } | RomKind::IntelTlv { .. })
    }

    fn take(&mut self, bytes: &[u8]) {
        self.bytes += bytes.len() as u32;
        self.digest = digest(self.digest, bytes);
    }

    /// A command: true if the ROM answered it (else the radio does).
    pub fn command(&mut self, opcode: u16, p: &[u8], now: u64, out: &mut dyn FnMut(Out)) -> bool {
        match self.kind {
            RomKind::Realtek { lmp_subversion, hci_revision, hci_version, rom_version } => match opcode {
                op::READ_LOCAL_VERSION => {
                    let sub = if self.patched { REALTEK_PATCHED_SUBVERSION } else { lmp_subversion };
                    let [r0, r1] = hci_revision.to_le_bytes();
                    let [c0, c1] = company::REALTEK.to_le_bytes();
                    let [s0, s1] = sub.to_le_bytes();
                    complete(opcode, 0, &[hci_version, r0, r1, hci_version, c0, c1, s0, s1], out);
                    true
                }
                vop::RTL_READ_ROM_VERSION => {
                    complete(opcode, 0, &[rom_version], out);
                    true
                }
                vop::RTL_DOWNLOAD => {
                    let Some((&index, data)) = p.split_first() else {
                        return self.wrong(opcode, "a Download without its index", out);
                    };
                    let i = self.pieces;
                    let expected = if i <= 0x7F { i as u8 } else { ((i - 0x80) % 0x7F) as u8 + 1 };
                    if index & 0x7F != expected || self.patched || data.len() > 252 || (index & 0x80 == 0 && data.len() != 252) {
                        return self.wrong(opcode, "a Download piece out of order, or short before the last", out);
                    }
                    self.pieces += 1;
                    self.take(data);
                    complete(opcode, 0, &[index], out);
                    if index & 0x80 != 0 {
                        self.patched = true;
                        out(Out::Note(Note::Firmware(Firmware::Patched { bytes: self.bytes, digest: self.digest })));
                    }
                    true
                }
                _ => false,
            },
            RomKind::Broadcom { lmp_subversion } => match opcode {
                op::READ_LOCAL_VERSION => {
                    let [c0, c1] = company::BROADCOM.to_le_bytes();
                    let [s0, s1] = lmp_subversion.to_le_bytes();
                    complete(opcode, 0, &[6, 0x00, 0x10, 6, c0, c1, s0, s1], out);
                    true
                }
                op::RESET if self.launched => {
                    self.launched = false;
                    self.minidriver = false;
                    self.patched = true;
                    out(Out::Note(Note::Firmware(Firmware::Patched { bytes: self.bytes, digest: self.digest })));
                    false
                }
                vop::BCM_DOWNLOAD_MINIDRIVER => {
                    self.minidriver = true;
                    complete(opcode, 0, &[], out);
                    true
                }
                _ if opcode >> 10 == 0x3F => {
                    if !self.minidriver || self.launched {
                        return self.wrong(opcode, "a vendor command outside a download", out);
                    }
                    self.records += 1;
                    self.take(&opcode.to_le_bytes());
                    self.take(p);
                    if opcode == vop::BCM_LAUNCH_RAM {
                        self.launched = true;
                    }
                    complete(opcode, 0, &[], out);
                    true
                }
                _ => false,
            },
            RomKind::IntelLegacy { .. } | RomKind::IntelTlv { .. } => self.intel_command(opcode, p, now, out),
        }
    }

    fn intel_command(&mut self, opcode: u16, p: &[u8], now: u64, out: &mut dyn FnMut(Out)) -> bool {
        let booted = self.patched;
        match opcode {
            vop::INTEL_READ_VERSION => {
                if p != [0xFF] {
                    return self.wrong(opcode, "Read Version without its parameter FF", out);
                }
                match self.kind {
                    RomKind::IntelLegacy { hw_variant, hw_revision, fw_revision, .. } => {
                        let variant = if booted { 0x23 } else { 0x06 };
                        complete(opcode, 0, &[0x37, hw_variant, hw_revision, variant, fw_revision, 30, 40, 20, 0], out);
                    }
                    RomKind::IntelTlv { cnvi_top, cnvr_top, cnvi_bt, sbe_type } => {
                        let mut a = [0u8; 64];
                        let mut n = 0;
                        let mut put = |kind: u8, value: &[u8]| {
                            a[n] = kind;
                            a[n + 1] = value.len() as u8;
                            a[n + 2..n + 2 + value.len()].copy_from_slice(value);
                            n += 2 + value.len();
                        };
                        put(0x10, &cnvi_top.to_le_bytes());
                        put(0x11, &cnvr_top.to_le_bytes());
                        put(0x12, &cnvi_bt.to_le_bytes());
                        put(0x1C, &[if booted { 0x03 } else { 0x01 }]);
                        put(0x24, b"Intel"); // a record not read
                        put(0x2E, &[0]);
                        put(0x2F, &[sbe_type]);
                        complete(opcode, 0, &a[..n], out);
                    }
                    _ => {}
                }
                true
            }
            _ if booted => match opcode {
                vop::INTEL_WRITE_DDC => {
                    if p.is_empty() || usize::from(p[0]) + 1 != p.len() {
                        return self.wrong(opcode, "a DDC record whose length is not its own", out);
                    }
                    self.ddc_records += 1;
                    complete(opcode, 0, &[], out);
                    true
                }
                _ => false,
            },
            // In the bootloader, nothing but its own commands.
            op::RESET | op::READ_LOCAL_VERSION => self.wrong(opcode, "an HCI command to the bootloader", out),
            vop::INTEL_READ_BOOT_PARAMS => {
                let RomKind::IntelLegacy { dev_revid, .. } = self.kind else {
                    return self.wrong(opcode, "Read Boot Params to a TLV bootloader", out);
                };
                let mut a = [0u8; 22];
                a[3..5].copy_from_slice(&dev_revid.to_le_bytes());
                a[11..17].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
                complete(opcode, 0, &a, out);
                true
            }
            vop::INTEL_SECURE_SEND => {
                let Some((&kind, data)) = p.split_first() else { return self.wrong(opcode, "a Secure Send without its type", out) };
                if data.is_empty() || data.len() > 252 || self.result_at.is_some() && kind != 0x01 {
                    return self.wrong(opcode, "a Secure Send fragment of a wrong length", out);
                }
                let ecdsa = matches!(self.kind, RomKind::IntelTlv { sbe_type: 1, .. });
                let sizes = if ecdsa { [128, 96, 96] } else { [128, 256, 256] };
                let order = [0x00u8, 0x03, 0x02];
                self.fragments += 1;
                if self.stage < 3 {
                    let s = usize::from(self.stage);
                    if kind != order[s] || self.header[s] + data.len() > sizes[s] {
                        return self.wrong(opcode, "a header fragment out of order or too long", out);
                    }
                    if s == 0 && self.header[0] == 0 {
                        let css = if ecdsa { INTEL_CSS_ECDSA } else { INTEL_CSS_RSA };
                        let legacy = matches!(self.kind, RomKind::IntelLegacy { .. });
                        if !legacy && data.get(8..12) != Some(&css.to_le_bytes()[..]) {
                            return self.wrong(opcode, "a CSS header of another version", out);
                        }
                    }
                    self.header[s] += data.len();
                    self.take(data);
                    if self.header[s] == sizes[s] {
                        self.stage += 1;
                    }
                    complete(opcode, 0, &[], out);
                    return true;
                }
                if kind != 0x01 || data.len() % 4 != 0 {
                    return self.wrong(opcode, "a data fragment of another type, or not a multiple of 4 bytes", out);
                }
                // Whole commands: a fragment shorter than a full piece ends
                // a run of them, so it ends where a command does.
                for &b in data {
                    if self.body_left > 0 {
                        self.body_left -= 1;
                    } else {
                        self.command_header[usize::from(self.header_have)] = b;
                        self.header_have += 1;
                        if self.header_have == 3 {
                            self.header_have = 0;
                            self.body_left = usize::from(b);
                        }
                    }
                }
                if data.len() < 252 && (self.header_have != 0 || self.body_left != 0) {
                    return self.wrong(opcode, "a data fragment that ends inside a command", out);
                }
                self.take(data);
                self.result_at = Some(now + 20);
                complete(opcode, 0, &[], out);
                true
            }
            vop::INTEL_RESET => {
                if self.result_at.is_some() || self.stage < 3 {
                    return self.wrong(opcode, "Intel Reset before the firmware was taken", out);
                }
                self.boot_address = p.get(4..8).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                if p.get(..4) != Some(&[0x00, 0x01, 0x00, 0x01][..]) {
                    return self.wrong(opcode, "Intel Reset's parameters", out);
                }
                // Over USB, no Command Complete: usbbt gives one.
                self.boot_at = Some(now + 30);
                true
            }
            _ => self.wrong(opcode, "a command the bootloader does not know", out),
        }
    }

    fn wrong(&mut self, opcode: u16, what: &'static str, out: &mut dyn FnMut(Out)) -> bool {
        out(Out::Note(Note::Firmware(Firmware::Wrong(what))));
        complete(opcode, 0x12, &[], out);
        true
    }

    /// The Intel bootloader's events, on time.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if !self.intel() {
            return;
        }
        if self.result_at.is_some_and(|at| now >= at) {
            self.result_at = None;
            let [o0, o1] = vop::INTEL_SECURE_SEND.to_le_bytes();
            event(0xFF, &[INTEL_EVENT_DOWNLOADED, u8::from(self.refuse), o0, o1, 0], out);
        }
        if self.boot_at.is_some_and(|at| now >= at) {
            self.boot_at = None;
            self.patched = true;
            event(0xFF, &[INTEL_EVENT_BOOTED, 0, 1, 0, 0, 0, 0], out);
            out(Out::Note(Note::Firmware(Firmware::Patched { bytes: self.bytes, digest: self.digest })));
            out(Out::Note(Note::Firmware(Firmware::Booted { address: self.boot_address.unwrap_or(0) })));
        }
    }
}

/// Command Complete with any answer (the radio's own `complete` keeps
/// 16 bytes; Intel's TLV answer is longer).
fn complete(opcode: u16, status: u8, answer: &[u8], out: &mut dyn FnMut(Out)) {
    let mut parameters = [0u8; 4 + 96];
    let [o0, o1] = opcode.to_le_bytes();
    parameters[..4].copy_from_slice(&[1, o0, o1, status]);
    let n = answer.len().min(96);
    parameters[4..4 + n].copy_from_slice(&answer[..n]);
    event(ev::COMMAND_COMPLETE, &parameters[..4 + n], out);
}
