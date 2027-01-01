//! Controller firmware and patches (k219-firmware-1, K219): what most
//! USB radios need from the host before they work as they should.
//!
//! A radio starts from the firmware in its ROM. Many need more from the
//! host first, and each maker has its own vendor HCI commands (OGF 0x3F)
//! and its own file for that:
//!
//! - **Intel** (USB vendor 8087). Radios since about 2015 (the Wireless
//!   7265's successors: 8260, 3168, 9260, 9560, AX200, AX201, AX210 ...)
//!   start in a *bootloader* and do nothing as a radio until an
//!   operational firmware is sent. Intel Read Version (FC05, parameter FF)
//!   says which: the old fixed answer (platform 0x37, the hardware
//!   variant, `fw_variant` 06 for the bootloader, 23 for the firmware), or
//!   type-length-value records on newer radios (image type 1 or 3). In the
//!   bootloader: Read Boot Params (FC0D) for the device's revision; the
//!   file `intel/ibt-<variant>-<revision>.sfi` (or
//!   `ibt-<variant>-<hw revision>-<fw revision>.sfi`, or
//!   `ibt-<cnvi>-<cnvr>.sfi` for the newer); its signed header sent with
//!   Secure Send (FC09): the CSS header (fragment type 0), the public key
//!   (3), the signature (2) - the RSA layout, or on radios that take it
//!   the ECDSA one after it (`sbe_type` 1); then its commands as data
//!   (type 1), each fragment a run of whole commands ending on a 4-byte
//!   boundary, cut in pieces of at most 252 bytes. The bootloader checks
//!   the signature and says the result in a vendor event (FF, 06). Intel
//!   Reset (FC01) with the boot address (from the file's Write Boot Params
//!   command, FC0E) boots the firmware, which says so in a vendor event
//!   (FF, 02). Then the device's configuration, `intel/ibt-....ddc`: its
//!   records (a length, an ID, the value), each with Write DDC (FC8B).
//! - **Realtek** (company 93 in Read Local Version; sold under many USB
//!   vendors). The ROM works but is buggy; the patch comes as an "epatch"
//!   file, `rtl_bt/rtl<chip>_fw.bin`: "Realtech", the firmware's version,
//!   a table of patches by chip ID, and an extension at the end (from its
//!   last four bytes, `51 04 FD 77`, backwards) naming the project the
//!   file is for, which must be this chip's. The chip's ROM version
//!   (vendor command FC6D) + 1 is the chip ID; that patch, its last four
//!   bytes replaced by the firmware's version, then the chip's
//!   configuration (`rtl_bt/rtl<chip>_config.bin`, if there is one), is
//!   sent with Download (FC20) 252 bytes at a time, each with an index:
//!   0, 1, ... 7F, then 1 again, the last with bit 7 set.
//! - **Broadcom** (company 15). A RAM patch, `brcm/BCM<chip>-<vid>-<pid>.hcd`
//!   (or `brcm/BCM-<vid>-<pid>.hcd`): Download Minidriver (FC2E), 50 ms,
//!   then the file's records - each an HCI command, the opcode, its
//!   length, its parameters - in turn, the last Launch RAM (FC4E); 250 ms,
//!   then an HCI Reset.
//!
//! The files are the makers' own, as `linux-firmware` ships them, under
//! `DIRECTORY` with the same names. TheTaaJ does not ship them: they are
//! not free software. A radio whose file is not there runs on its ROM, as
//! it would without a host that patches it - said, never a failure.
//!
//! Every file is read whole into space the caller lends (`Space`, `FILE_MAX` is
//! enough for every file `linux-firmware` has), and checked whole before
//! a byte of it is sent: lengths that run past its end, a table that
//! points outside it, a payload that does not end on a command's end, a
//! Broadcom record that is not a vendor command - each refuses the file
//! (`Error::File`). Nothing here panics on what a file or a radio says.
//!
//! Over USB, an Intel bootloader takes Secure Send on the bulk endpoint,
//! answers on it too, and never completes Intel Reset: `IntelBoot` is
//! usbbt's half of that.
//!
//! Not yet (each says so, `Error::Unsupported`): Intel's oldest ROM
//! radios (7260, 7265: `.bseq` patches), Intel's newest that boot through
//! an intermediate loader (hardware variant 0x1E on, `-iml.sfi`) or sign
//! with the hybrid ECDSA and LMS header, and Realtek's second epatch
//! format ("RTBTCore", the 8852 and later). Realtek's oldest, the 8723A,
//! has no epatch: its file is sent as it is. None of this has met a real radio: it is written from
//! the vendors' commands as Linux's drivers use them, and tested against
//! the simulated radio (`sim`, the `sim` feature).

use crate::keep::Read;
use crate::{ev, op, Command, Event, Failure, Transport, COMMAND_WAIT, EVENT_MAX};
use core::fmt;

/// Where the files are, by the names `linux-firmware` gives them.
pub const DIRECTORY: &str = "/system/firmware/bluetooth/";
/// The longest file read: 2 MiB (Intel's .sfi files are 0.5 to 1.5 MiB).
pub const FILE_MAX: usize = 2 << 20;
/// A file's name (its path under `DIRECTORY`), at most this long.
pub const NAME_MAX: usize = 64;

/// Companies, as Read Local Version Information says them.
pub mod company {
    pub const INTEL: u16 = 0x0002;
    pub const BROADCOM: u16 = 0x000F;
    pub const REALTEK: u16 = 0x005D;
}

/// Intel's USB vendor ID: every Intel radio is one.
pub const INTEL_USB_VENDOR: u16 = 0x8087;

/// The vendor commands.
pub mod vop {
    use crate::op::opcode;
    pub const INTEL_RESET: u16 = opcode(0x3F, 0x0001);
    pub const INTEL_READ_VERSION: u16 = opcode(0x3F, 0x0005);
    pub const INTEL_SECURE_SEND: u16 = opcode(0x3F, 0x0009);
    pub const INTEL_READ_BOOT_PARAMS: u16 = opcode(0x3F, 0x000D);
    pub const INTEL_WRITE_BOOT_PARAMS: u16 = opcode(0x3F, 0x000E);
    pub const INTEL_WRITE_DDC: u16 = opcode(0x3F, 0x008B);
    pub const RTL_DOWNLOAD: u16 = opcode(0x3F, 0x0020);
    pub const RTL_READ_ROM_VERSION: u16 = opcode(0x3F, 0x006D);
    pub const BCM_DOWNLOAD_MINIDRIVER: u16 = opcode(0x3F, 0x002E);
    pub const BCM_LAUNCH_RAM: u16 = opcode(0x3F, 0x004E);
}

/// Intel's vendor events (event FF, the first parameter byte).
pub const INTEL_EVENT_BOOTED: u8 = 0x02;
pub const INTEL_EVENT_DOWNLOADED: u8 = 0x06;

/// A Secure Send or Download piece: at most this many bytes of the file.
pub const PIECE: usize = 252;
/// The RSA header of an Intel .sfi: CSS header 128, public key 256, the
/// signature 256 (at 388), 4 more; the ECDSA header after it.
pub const INTEL_RSA_HEADER: usize = 644;
pub const INTEL_ECDSA_HEADER: usize = 320;
/// The CSS header's version, at its byte 8: RSA, ECDSA.
pub const INTEL_CSS_RSA: u32 = 0x0001_0000;
pub const INTEL_CSS_ECDSA: u32 = 0x0002_0000;
/// How long the bootloader may take to check the firmware, and the
/// firmware to boot: 5 s each.
pub const INTEL_WAIT: u64 = 500;
/// Broadcom's pauses: 50 ms after Download Minidriver, 250 ms after the
/// patch.
pub const BCM_MINIDRIVER_PAUSE: u64 = 5;
pub const BCM_LAUNCH_PAUSE: u64 = 25;

/// Where the files are read to: asked for only once a file is wanted,
/// so a radio that needs none costs no buffer. `FILE_MAX` bytes.
pub trait Space {
    fn space(&mut self) -> &mut [u8];
}

impl Space for &mut [u8] {
    fn space(&mut self) -> &mut [u8] {
        self
    }
}

/// Reads a file from the disk: btd's file service, or the tests' own.
pub trait Disk {
    /// `path` whole into `into`.
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read;
}

/// A file's name, under `DIRECTORY`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    bytes: [u8; NAME_MAX],
    length: u8,
}

impl Name {
    fn new() -> Name {
        Name { bytes: [0; NAME_MAX], length: 0 }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or("?")
    }

    /// The path on the disk.
    fn path(&self, into: &mut [u8; DIRECTORY.len() + NAME_MAX]) -> usize {
        let d = DIRECTORY.len();
        into[..d].copy_from_slice(DIRECTORY.as_bytes());
        let n = usize::from(self.length);
        into[d..d + n].copy_from_slice(&self.bytes[..n]);
        d + n
    }

    /// The same name with another ending (".sfi" to ".ddc").
    fn with_ending(&self, ending: &str) -> Name {
        let mut name = *self;
        let s = self.as_str();
        let stem = s.rfind('.').unwrap_or(s.len());
        name.length = stem as u8;
        let _ = fmt::Write::write_str(&mut name, ending);
        name
    }
}

impl fmt::Write for Name {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let at = usize::from(self.length);
        let end = at + s.len();
        if end > NAME_MAX {
            return Err(fmt::Error);
        }
        self.bytes[at..end].copy_from_slice(s.as_bytes());
        self.length = end as u8;
        Ok(())
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

fn name(args: fmt::Arguments) -> Name {
    let mut name = Name::new();
    // Every name made here is far shorter than NAME_MAX.
    let _ = fmt::write(&mut name, args);
    name
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Realtek,
    Broadcom,
}

impl fmt::Display for Vendor {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Vendor::Intel => "Intel",
            Vendor::Realtek => "Realtek",
            Vendor::Broadcom => "Broadcom",
        })
    }
}

/// What came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A radio no firmware is known for: another maker, or a chip not in
    /// the tables (a Realtek one already patched says another version).
    NotKnown { manufacturer: u16 },
    /// An Intel radio already running its operational firmware.
    Running(Vendor),
    /// The file is not on the disk: the radio runs on its ROM.
    Missing(Vendor, Name),
    /// Loaded: the file, its bytes sent, and the second file (Realtek's
    /// configuration, Intel's DDC) if one was there.
    Loaded { vendor: Vendor, file: Name, bytes: usize, extra: Option<Name> },
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Outcome::NotKnown { manufacturer } => write!(f, "no firmware to load (maker {manufacturer:#06x})"),
            Outcome::Running(vendor) => write!(f, "{vendor}: its firmware is running already"),
            Outcome::Missing(vendor, file) => write!(f, "{vendor}: {DIRECTORY}{file} is not on the disk - the radio runs on its ROM firmware"),
            Outcome::Loaded { vendor, file, bytes, extra } => {
                write!(f, "{vendor}: {file} loaded ({bytes} bytes)")?;
                match extra {
                    Some(extra) => write!(f, ", with {extra}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Why it failed. The radio may then be in a state only a power cycle
/// ends (an Intel bootloader given half a firmware); btd says so and
/// goes on to start it, which then fails or not, as it will.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A command failed (sent, answered, in time).
    Command(Failure),
    /// The file is not one: why.
    File(Name, &'static str),
    /// The file could not be read (the file service failed), or is
    /// longer than the buffer.
    Read(Name),
    /// An answer that is not as the vendor's command says it is.
    Answer(u16),
    /// The bootloader refused the firmware (its result, non-zero).
    Refused(u8),
    /// An event that did not come: what it was.
    NoEvent(&'static str),
    /// A radio or a file of a kind not handled yet.
    Unsupported(&'static str),
}

impl From<Failure> for Error {
    fn from(f: Failure) -> Error {
        Error::Command(f)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Command(failure) => write!(f, "{failure}"),
            Error::File(file, why) => write!(f, "{file} is not a firmware file: {why}"),
            Error::Read(file) => write!(f, "{file} could not be read"),
            Error::Answer(opcode) => write!(f, "the answer to command {opcode:#06x} is not as it should be"),
            Error::Refused(result) => write!(f, "the bootloader refused the firmware (result {result:#04x})"),
            Error::NoEvent(what) => write!(f, "{what} did not come"),
            Error::Unsupported(what) => write!(f, "not supported yet: {what}"),
        }
    }
}

/// Commands and their answers, over the transport; Intel's vendor events
/// noted as they come.
struct Hci<'a, T: Transport> {
    t: &'a mut T,
    event: [u8; EVENT_MAX],
    answer: [u8; EVENT_MAX],
    answered: usize,
    /// Intel's "downloaded" result, and "booted", once they came.
    downloaded: Option<u8>,
    booted: bool,
}

impl<'a, T: Transport> Hci<'a, T> {
    fn new(t: &'a mut T) -> Hci<'a, T> {
        Hci { t, event: [0; EVENT_MAX], answer: [0; EVENT_MAX], answered: 0, downloaded: None, booted: false }
    }

    fn note(&mut self, n: usize) -> Option<Result<(), Failure>> {
        let event = Event::parse(&self.event[..n])?;
        if event.code == ev::HARDWARE_ERROR {
            return Some(Err(Failure::Hardware(event.parameters.first().copied().unwrap_or(0))));
        }
        if event.code == 0xFF {
            match event.parameters {
                // Result, opcode, status (Intel's secure send result).
                [INTEL_EVENT_DOWNLOADED, result, _, _, _] => self.downloaded = Some(*result),
                // Zero, commands, source, reset type and reason, DDC status.
                [INTEL_EVENT_BOOTED, _, _, _, _, _, _] => self.booted = true,
                _ => {}
            }
        }
        None
    }

    /// Sends a command, and waits for its Command Complete with status 0:
    /// its answer past the status, in `self.answer[..self.answered]`.
    fn run(&mut self, opcode: u16, parameters: &[u8]) -> Result<&[u8], Error> {
        if parameters.len() > crate::PARAMETERS_MAX {
            return Err(Error::Answer(opcode));
        }
        if !self.t.command(Command::new(opcode, parameters).bytes()) {
            return Err(Failure::NotSent(opcode).into());
        }
        let start = self.t.ticks();
        loop {
            while let Some(n) = self.t.event(&mut self.event) {
                if let Some(Err(failure)) = self.note(n) {
                    return Err(failure.into());
                }
                let Some(event) = Event::parse(&self.event[..n]) else { continue };
                match (event.command_complete(), event.command_status()) {
                    (Some((done, status, answer)), _) if done == opcode => {
                        if status != 0 {
                            return Err(Failure::Status(opcode, status).into());
                        }
                        self.answered = answer.len();
                        self.answer[..answer.len()].copy_from_slice(answer);
                        return Ok(&self.answer[..self.answered]);
                    }
                    (_, Some((done, status))) if done == opcode && status != 0 => return Err(Failure::Status(opcode, status).into()),
                    _ => {}
                }
            }
            if self.t.ticks().saturating_sub(start) > COMMAND_WAIT {
                return Err(Failure::TimedOut(opcode).into());
            }
            self.t.pause();
        }
    }

    /// Sends a command whose answer is not waited for (Intel Reset).
    fn send(&mut self, opcode: u16, parameters: &[u8]) -> Result<(), Error> {
        if self.t.command(Command::new(opcode, parameters).bytes()) {
            Ok(())
        } else {
            Err(Failure::NotSent(opcode).into())
        }
    }

    /// Waits until `done` says so, at most `ticks`, noting events.
    fn wait(&mut self, ticks: u64, done: fn(&Self) -> bool, what: &'static str) -> Result<(), Error> {
        let start = self.t.ticks();
        loop {
            while let Some(n) = self.t.event(&mut self.event) {
                if let Some(Err(failure)) = self.note(n) {
                    return Err(failure.into());
                }
            }
            if done(self) {
                return Ok(());
            }
            if self.t.ticks().saturating_sub(start) > ticks {
                return Err(Error::NoEvent(what));
            }
            self.t.pause();
        }
    }

    fn sleep(&mut self, ticks: u64) -> Result<(), Error> {
        let start = self.t.ticks();
        loop {
            while let Some(n) = self.t.event(&mut self.event) {
                if let Some(Err(failure)) = self.note(n) {
                    return Err(failure.into());
                }
            }
            if self.t.ticks().saturating_sub(start) >= ticks {
                return Ok(());
            }
            self.t.pause();
        }
    }

    /// Read Local Version Information: HCI version, revision, LMP
    /// version, company, LMP subversion.
    fn local_version(&mut self) -> Result<Version, Error> {
        let a = self.run(op::READ_LOCAL_VERSION, &[])?;
        if a.len() < 8 {
            return Err(Failure::Short(op::READ_LOCAL_VERSION).into());
        }
        Ok(Version {
            hci_version: a[0],
            hci_revision: u16::from_le_bytes([a[1], a[2]]),
            manufacturer: u16::from_le_bytes([a[4], a[5]]),
            lmp_subversion: u16::from_le_bytes([a[6], a[7]]),
        })
    }
}

/// What Read Local Version Information says that matters here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub hci_version: u8,
    pub hci_revision: u16,
    pub manufacturer: u16,
    pub lmp_subversion: u16,
}

/// Reads `file` whole into `buffer`: its length; None if it is not there.
fn read_file(disk: &mut dyn Disk, file: &Name, buffer: &mut [u8]) -> Result<Option<usize>, Error> {
    let mut path = [0u8; DIRECTORY.len() + NAME_MAX];
    let n = file.path(&mut path);
    let path = core::str::from_utf8(&path[..n]).map_err(|_| Error::Read(*file))?;
    match disk.read(path, buffer) {
        Read::Bytes(n) if n <= buffer.len() => Ok(Some(n)),
        Read::Missing => Ok(None),
        _ => Err(Error::Read(*file)),
    }
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Loads the radio's firmware, if it needs one and its file is on the
/// disk - before the host starts it (`Controller::start`), which then
/// resets it as always. `usb_vendor` and `usb_product` are as usbbt
/// announced the radio; `space` holds the files (`FILE_MAX`).
pub fn load<T: Transport>(transport: &mut T, usb_vendor: u16, usb_product: u16, disk: &mut dyn Disk, space: &mut dyn Space) -> Result<Outcome, Error> {
    let mut hci = Hci::new(transport);
    if usb_vendor == INTEL_USB_VENDOR {
        // An Intel bootloader takes no HCI Reset: Read Version first.
        return intel(&mut hci, disk, space);
    }
    hci.run(op::RESET, &[])?;
    let version = hci.local_version()?;
    match version.manufacturer {
        company::REALTEK => realtek(&mut hci, version, disk, space),
        company::BROADCOM => broadcom(&mut hci, version, usb_vendor, usb_product, disk, space),
        manufacturer => Ok(Outcome::NotKnown { manufacturer }),
    }
}

// ---- Intel ----

/// Intel Read Version, either form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntelVersion {
    /// The fixed answer: hardware variant and revision, firmware variant
    /// (06 bootloader, 23 operational) and revision.
    Legacy { hw_variant: u8, hw_revision: u8, fw_variant: u8, fw_revision: u8 },
    /// The records: CNVi's and CNVr's top, CNVi's BT word, the image
    /// type (1 bootloader, 3 operational), the secure boot engine (0 RSA,
    /// 1 ECDSA), and whether every fragment is answered (limited CCE 0).
    Tlv { cnvi_top: u32, cnvr_top: u32, cnvi_bt: u32, image_type: u8, sbe_type: u8, limited_cce: u8 },
}

/// The answer to Intel Read Version (past its status): either form, read
/// strictly - a record running past the end, or one shorter than its
/// type needs, refuses it.
pub fn intel_version(answer: &[u8]) -> Option<IntelVersion> {
    if answer.len() == 9 && answer[0] == 0x37 {
        return Some(IntelVersion::Legacy { hw_variant: answer[1], hw_revision: answer[2], fw_variant: answer[3], fw_revision: answer[4] });
    }
    let (mut cnvi_top, mut cnvr_top, mut cnvi_bt) = (None, None, None);
    let (mut image_type, mut sbe_type, mut limited_cce) = (None, 0, 0);
    let mut rest = answer;
    while !rest.is_empty() {
        let [kind, length, ..] = *rest else { return None };
        let value = rest.get(2..2 + usize::from(length))?;
        let need = match kind {
            0x10..=0x12 => 4,
            0x1C | 0x2E | 0x2F => 1,
            _ => 0,
        };
        if value.len() < need {
            return None;
        }
        match kind {
            0x10 => cnvi_top = le32(value, 0),
            0x11 => cnvr_top = le32(value, 0),
            0x12 => cnvi_bt = le32(value, 0),
            0x1C => image_type = Some(value[0]),
            0x2E => limited_cce = value[0],
            0x2F => sbe_type = value[0],
            _ => {}
        }
        rest = &rest[2 + usize::from(length)..];
    }
    Some(IntelVersion::Tlv { cnvi_top: cnvi_top?, cnvr_top: cnvr_top?, cnvi_bt: cnvi_bt?, image_type: image_type?, sbe_type, limited_cce })
}

/// CNVi's or CNVr's part of a TLV radio's file name: (type << 4 | step),
/// its bytes swapped.
fn cnvx(top: u32) -> u16 {
    let kind = (top & 0x0FFF) as u16;
    let step = ((top >> 24) & 0x0F) as u16;
    ((kind << 4) | step).swap_bytes()
}

/// The .sfi file for a radio in its bootloader (`dev_revid` from Read
/// Boot Params, legacy radios only); None for a variant not handled.
pub fn intel_file(version: &IntelVersion, dev_revid: u16) -> Result<Name, Error> {
    match *version {
        IntelVersion::Legacy { hw_variant: v @ (0x0B | 0x0C), .. } => Ok(name(format_args!("intel/ibt-{v}-{dev_revid}.sfi"))),
        IntelVersion::Legacy { hw_variant: v @ 0x11..=0x14, hw_revision, fw_revision, .. } => Ok(name(format_args!("intel/ibt-{v}-{hw_revision}-{fw_revision}.sfi"))),
        IntelVersion::Legacy { hw_variant: 0x07 | 0x08, .. } => Err(Error::Unsupported("Intel's ROM radios (7260, 7265) and their .bseq patches")),
        IntelVersion::Legacy { .. } => Err(Error::Unsupported("this Intel hardware variant")),
        IntelVersion::Tlv { cnvi_bt, .. } if (cnvi_bt >> 16) & 0x3F >= 0x1E => Err(Error::Unsupported("Intel's radios with an intermediate loader (variant 0x1E on)")),
        IntelVersion::Tlv { cnvi_top, cnvr_top, .. } => Ok(name(format_args!("intel/ibt-{:04x}-{:04x}.sfi", cnvx(cnvi_top), cnvx(cnvr_top)))),
    }
}

/// Where an .sfi's headers and its commands are, for how the radio
/// checks them: the fragments (type, offset, length), then the commands'
/// offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SfiLayout {
    pub headers: [(u8, usize, usize); 3],
    pub commands: usize,
}

/// The layout of an .sfi for this hardware variant and secure boot
/// engine, checked against the file's CSS header versions.
pub fn sfi_layout(file: &[u8], hw_variant: u8, sbe_type: u8, tlv: bool, n: &Name) -> Result<SfiLayout, Error> {
    let rsa = SfiLayout { headers: [(0x00, 0, 128), (0x03, 128, 256), (0x02, 388, 256)], commands: INTEL_RSA_HEADER };
    if file.len() < INTEL_RSA_HEADER {
        return Err(Error::File(*n, "shorter than its RSA header"));
    }
    if !tlv {
        return Ok(rsa);
    }
    if le32(file, 8) != Some(INTEL_CSS_RSA) {
        return Err(Error::Unsupported("an .sfi whose first header is not RSA (the hybrid ECDSA and LMS header)"));
    }
    match hw_variant {
        0..=0x14 if sbe_type == 0 => Ok(rsa),
        0..=0x14 => Err(Error::File(*n, "an ECDSA engine on a radio that has only RSA")),
        0x17.. => {
            let e = INTEL_RSA_HEADER;
            if file.len() < e + INTEL_ECDSA_HEADER || file[e] != 0x06 || le32(file, e + 8) != Some(INTEL_CSS_ECDSA) {
                return Err(Error::File(*n, "no ECDSA header after the RSA one"));
            }
            let commands = e + INTEL_ECDSA_HEADER;
            match sbe_type {
                0 => Ok(SfiLayout { commands, ..rsa }),
                1 => Ok(SfiLayout { headers: [(0x00, e, 128), (0x03, e + 128, 96), (0x02, e + 224, 96)], commands }),
                _ => Err(Error::Unsupported("this secure boot engine")),
            }
        }
        _ => Err(Error::Unsupported("this Intel hardware variant")),
    }
}

/// The .sfi's commands checked: each whole, the last ending on a 4-byte
/// boundary (the fragments must); the boot address from its Write Boot
/// Params. Returns the boot address (0 if none: the bootloader's own).
pub fn sfi_commands(commands: &[u8], n: &Name) -> Result<u32, Error> {
    let mut at = 0;
    let mut boot = 0;
    let mut since_boundary = 0;
    while at < commands.len() {
        let Some(&length) = commands.get(at + 2) else { return Err(Error::File(*n, "a command's header runs past the end")) };
        let end = at + 3 + usize::from(length);
        if end > commands.len() {
            return Err(Error::File(*n, "a command runs past the end"));
        }
        if le16(commands, at) == Some(vop::INTEL_WRITE_BOOT_PARAMS) {
            boot = le32(commands, at + 3).ok_or(Error::File(*n, "Write Boot Params too short"))?;
        }
        since_boundary += end - at;
        if since_boundary % 4 == 0 {
            since_boundary = 0;
        }
        at = end;
    }
    if since_boundary != 0 {
        return Err(Error::File(*n, "its commands do not end on a 4-byte boundary"));
    }
    if commands.is_empty() {
        return Err(Error::File(*n, "no commands"));
    }
    Ok(boot)
}

/// Secure Send of `data` as fragments of `kind`, 252 bytes at most each.
fn secure_send<T: Transport>(hci: &mut Hci<T>, kind: u8, data: &[u8]) -> Result<(), Error> {
    let mut piece = [0u8; PIECE + 1];
    piece[0] = kind;
    for chunk in data.chunks(PIECE) {
        piece[1..=chunk.len()].copy_from_slice(chunk);
        hci.run(vop::INTEL_SECURE_SEND, &piece[..=chunk.len()])?;
    }
    Ok(())
}

fn intel<T: Transport>(hci: &mut Hci<T>, disk: &mut dyn Disk, space: &mut dyn Space) -> Result<Outcome, Error> {
    let answer = hci.run(vop::INTEL_READ_VERSION, &[0xFF])?;
    let version = intel_version(answer).ok_or(Error::Answer(vop::INTEL_READ_VERSION))?;
    // In its bootloader, from here on.
    let (hw_variant, sbe_type, tlv) = match version {
        IntelVersion::Legacy { fw_variant: 0x23, .. } => return Ok(Outcome::Running(Vendor::Intel)),
        IntelVersion::Legacy { fw_variant: 0x06, hw_variant, .. } => (hw_variant, 0, false),
        IntelVersion::Legacy { .. } => return Err(Error::Unsupported("this Intel firmware variant")),
        IntelVersion::Tlv { cnvi_bt, .. } if (cnvi_bt >> 8) & 0xFF != 0x37 => return Err(Error::Unsupported("this Intel hardware platform")),
        IntelVersion::Tlv { image_type: 0x03, .. } => return Ok(Outcome::Running(Vendor::Intel)),
        IntelVersion::Tlv { image_type: 0x01, limited_cce: 0, cnvi_bt, sbe_type, .. } => (((cnvi_bt >> 16) & 0x3F) as u8, sbe_type, true),
        IntelVersion::Tlv { image_type: 0x01, .. } => return Err(Error::Unsupported("an Intel bootloader that does not answer every fragment")),
        IntelVersion::Tlv { .. } => return Err(Error::Unsupported("this Intel image type")),
    };
    let mut dev_revid = 0;
    if !tlv {
        let p = hci.run(vop::INTEL_READ_BOOT_PARAMS, &[])?;
        if p.len() < 21 {
            return Err(Error::Answer(vop::INTEL_READ_BOOT_PARAMS));
        }
        // Every fragment must be answered (limited CCE 0).
        if p[20] != 0 {
            return Err(Error::Unsupported("an Intel bootloader that does not answer every fragment"));
        }
        dev_revid = u16::from_le_bytes([p[3], p[4]]);
    }
    let file = intel_file(&version, dev_revid)?;
    let buffer = space.space();
    let Some(length) = read_file(disk, &file, buffer)? else { return Ok(Outcome::Missing(Vendor::Intel, file)) };
    let sfi = &buffer[..length];
    let layout = sfi_layout(sfi, hw_variant, sbe_type, tlv, &file)?;
    let commands = &sfi[layout.commands..];
    let boot = sfi_commands(commands, &file)?;
    for (kind, at, n) in layout.headers {
        secure_send(hci, kind, &sfi[at..at + n])?;
    }
    // The commands, as fragments each ending on a 4-byte boundary.
    let mut at = 0;
    let mut start = 0;
    while at < commands.len() {
        at += 3 + usize::from(commands[at + 2]);
        if (at - start) % 4 == 0 {
            secure_send(hci, 0x01, &commands[start..at])?;
            start = at;
        }
    }
    hci.wait(INTEL_WAIT, |h| h.downloaded.is_some(), "the bootloader's word that the firmware was received")?;
    match hci.downloaded {
        Some(0) => {}
        Some(result) => return Err(Error::Refused(result)),
        None => return Err(Error::NoEvent("the download's result")),
    }
    let mut reset = [0x00, 0x01, 0x00, 0x01, 0, 0, 0, 0];
    reset[4..].copy_from_slice(&boot.to_le_bytes());
    hci.send(vop::INTEL_RESET, &reset)?;
    hci.wait(INTEL_WAIT, |h| h.booted, "the firmware's word that it booted")?;
    // Its configuration, if the file is there: a radio works without.
    let ddc = file.with_ending(".ddc");
    let extra = match read_file(disk, &ddc, buffer)? {
        None => None,
        Some(n) => {
            let records = &buffer[..n];
            let mut at = 0;
            while at < records.len() {
                let size = usize::from(records[at]) + 1;
                if !(3..=crate::PARAMETERS_MAX).contains(&size) || at + size > records.len() {
                    return Err(Error::File(ddc, "a DDC record of a wrong length"));
                }
                at += size;
            }
            let mut at = 0;
            while at < records.len() {
                let size = usize::from(records[at]) + 1;
                hci.run(vop::INTEL_WRITE_DDC, &records[at..at + size])?;
                at += size;
            }
            Some(ddc)
        }
    };
    Ok(Outcome::Loaded { vendor: Vendor::Intel, file, bytes: length, extra })
}

/// usbbt's half of an Intel bootloader (`btusb`'s rule): while a radio
/// is in its bootloader, Secure Send goes on the bulk endpoint and what
/// comes on the bulk endpoint is events; Intel Reset is never completed,
/// so usbbt completes it to the host itself. The bootloader is taken to
/// be on from the first Read Boot Params or Secure Send (commands only a
/// bootloader takes) until Intel Reset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntelBoot {
    pub on: bool,
}

/// Where a command goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The control endpoint, as every command.
    Control,
    /// The bulk OUT endpoint (Secure Send in the bootloader).
    Bulk,
    /// The control endpoint, and the host told it completed (`completed`
    /// gives the event): Intel Reset.
    ControlCompleted,
}

impl IntelBoot {
    /// The route of command `bytes` to a radio of `usb_vendor`.
    pub fn route(&mut self, usb_vendor: u16, bytes: &[u8]) -> Route {
        if usb_vendor != INTEL_USB_VENDOR {
            return Route::Control;
        }
        match le16(bytes, 0) {
            Some(vop::INTEL_SECURE_SEND) => {
                self.on = true;
                Route::Bulk
            }
            Some(vop::INTEL_READ_BOOT_PARAMS) => {
                self.on = true;
                Route::Control
            }
            Some(vop::INTEL_RESET) if self.on => {
                self.on = false;
                Route::ControlCompleted
            }
            _ => Route::Control,
        }
    }

    /// The Command Complete usbbt gives the host for Intel Reset.
    pub fn completed() -> [u8; 6] {
        let [o0, o1] = vop::INTEL_RESET.to_le_bytes();
        [ev::COMMAND_COMPLETE, 4, 1, o0, o1, 0]
    }
}

// ---- Realtek ----

/// A Realtek chip as Read Local Version says it before it is patched:
/// its LMP subversion, HCI revision and version; its files' names.
#[derive(Clone, Copy, Debug)]
pub struct RealtekChip {
    pub lmp_subversion: u16,
    pub hci_revision: u16,
    pub hci_version: u8,
    pub name: &'static str,
    /// It has a ROM version to choose its patch by (all but the 8723A).
    pub rom_version: bool,
    pub config: bool,
}

const fn rtl(lmp_subversion: u16, hci_revision: u16, hci_version: u8, name: &'static str) -> RealtekChip {
    RealtekChip { lmp_subversion, hci_revision, hci_version, name, rom_version: true, config: true }
}

/// Realtek's USB chips, as Linux's btrtl knows them.
pub const REALTEK_CHIPS: [RealtekChip; 14] = [
    RealtekChip { lmp_subversion: 0x1200, hci_revision: 0xB, hci_version: 0x6, name: "rtl8723a", rom_version: false, config: false },
    rtl(0x8723, 0xB, 0x6, "rtl8723b"),
    rtl(0x8723, 0xD, 0x8, "rtl8723d"),
    rtl(0x8821, 0xA, 0x6, "rtl8821a"),
    rtl(0x8821, 0xC, 0x8, "rtl8821c"),
    rtl(0x8761, 0xA, 0x6, "rtl8761a"),
    rtl(0x8761, 0xB, 0xA, "rtl8761bu"),
    rtl(0x8822, 0xC, 0xA, "rtl8822cu"),
    rtl(0x8822, 0xB, 0x7, "rtl8822b"),
    rtl(0x8852, 0xA, 0xB, "rtl8852au"),
    rtl(0x8852, 0xB, 0xB, "rtl8852bu"),
    rtl(0x8852, 0xC, 0xC, "rtl8852cu"),
    rtl(0x8851, 0xB, 0xC, "rtl8851bu"),
    rtl(0x8922, 0xA, 0xC, "rtl8922au"),
];

/// An epatch's project IDs and the LMP subversion each is for.
const PROJECTS: [(u8, u16); 17] = [
    (0, 0x1200),
    (1, 0x8723),
    (2, 0x8821),
    (3, 0x8761),
    (7, 0x8703),
    (8, 0x8822),
    (9, 0x8723),
    (10, 0x8821),
    (13, 0x8822),
    (14, 0x8761),
    (18, 0x8852),
    (20, 0x8852),
    (25, 0x8852),
    (36, 0x8851),
    (44, 0x8922),
    (47, 0x8852),
    (51, 0x8761),
];

pub const RTL_SIGNATURE: &[u8; 8] = b"Realtech";
pub const RTL_SIGNATURE_V2: &[u8; 8] = b"RTBTCore";
pub const RTL_EXTENSION: [u8; 4] = [0x51, 0x04, 0xFD, 0x77];
/// The epatch header: signature, firmware version (4), patches (2).
const RTL_HEADER: usize = 14;

/// The chip, by what Read Local Version says.
pub fn realtek_chip(v: &Version) -> Option<RealtekChip> {
    REALTEK_CHIPS.iter().copied().find(|c| c.lmp_subversion == v.lmp_subversion && c.hci_revision == v.hci_revision && c.hci_version == v.hci_version)
}

/// The patch an epatch file has for this chip (`lmp_subversion`, ROM
/// version `rom`): where it is in the file, and the firmware version
/// that replaces its last four bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patch {
    pub offset: usize,
    pub length: usize,
    pub version: [u8; 4],
}

pub fn realtek_patch(file: &[u8], lmp_subversion: u16, rom: u8, n: &Name) -> Result<Patch, Error> {
    if file.len() >= 8 && &file[..8] == RTL_SIGNATURE_V2 {
        return Err(Error::Unsupported("Realtek's second epatch format (RTBTCore)"));
    }
    if file.len() < RTL_HEADER + RTL_EXTENSION.len() + 3 || &file[..8] != RTL_SIGNATURE {
        return Err(Error::File(*n, "no epatch signature"));
    }
    if file[file.len() - 4..] != RTL_EXTENSION {
        return Err(Error::File(*n, "no extension at its end"));
    }
    // The extension's instructions, backwards: opcode, length, data, ...
    let mut at = file.len() - 4;
    let mut project = None;
    while at >= RTL_HEADER + 3 {
        let (opcode, length, data) = (file[at - 1], file[at - 2], file[at - 3]);
        at -= 3;
        if opcode == 0xFF {
            break;
        }
        if length == 0 {
            return Err(Error::File(*n, "an extension instruction of length 0"));
        }
        if opcode == 0 && length == 1 {
            project = Some(data);
            break;
        }
        // The rest of its data, below.
        at = at.checked_sub(usize::from(length)).ok_or(Error::File(*n, "an extension instruction runs past the start"))?;
    }
    let project = project.ok_or(Error::File(*n, "no project ID"))?;
    let (_, for_subversion) = PROJECTS.iter().find(|(id, _)| *id == project).ok_or(Error::File(*n, "a project ID not known"))?;
    if *for_subversion != lmp_subversion {
        return Err(Error::File(*n, "it is for another chip"));
    }
    let count = usize::from(le16(file, 12).unwrap_or(0));
    if file.len() < RTL_HEADER + 8 * count + RTL_EXTENSION.len() + 3 {
        return Err(Error::File(*n, "its table of patches runs past its end"));
    }
    let ids = RTL_HEADER;
    let lengths = ids + 2 * count;
    let offsets = lengths + 2 * count;
    let wanted = u16::from(rom) + 1;
    let i = (0..count).find(|&i| le16(file, ids + 2 * i) == Some(wanted)).ok_or(Error::File(*n, "no patch for this chip's ROM version"))?;
    let length = usize::from(le16(file, lengths + 2 * i).unwrap_or(0));
    let offset = le32(file, offsets + 4 * i).unwrap_or(0) as usize;
    if offset == 0 || length < 4 || offset > file.len() || length > file.len() - offset {
        return Err(Error::File(*n, "its patch lies outside it"));
    }
    let mut version = [0u8; 4];
    version.copy_from_slice(&file[8..12]);
    Ok(Patch { offset, length, version })
}

/// The Download command's index for piece `i` of `count`: 0, 1, ... 7F,
/// then 1 again; bit 7 on the last.
pub fn realtek_index(i: usize, count: usize) -> u8 {
    let index = if i <= 0x7F { i as u8 } else { ((i - 0x80) % 0x7F) as u8 + 1 };
    if i + 1 == count {
        index | 0x80
    } else {
        index
    }
}

/// The Download commands for `total` bytes: one per 252, and one more
/// with the rest - which is empty when `total` is a multiple of 252
/// (as Linux's btrtl sends it, the only sender real radios have met).
pub fn realtek_pieces(total: usize) -> usize {
    total / PIECE + 1
}

/// Sends `parts` (one after the other) with Download, 252 bytes a piece.
fn realtek_download<T: Transport>(hci: &mut Hci<T>, parts: [&[u8]; 3]) -> Result<usize, Error> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let count = realtek_pieces(total);
    let mut piece = [0u8; PIECE + 1];
    let (mut part, mut within) = (0, 0);
    for i in 0..count {
        piece[0] = realtek_index(i, count);
        let mut filled = 0;
        while filled < PIECE && part < parts.len() {
            let from = &parts[part][within..];
            let n = from.len().min(PIECE - filled);
            piece[1 + filled..1 + filled + n].copy_from_slice(&from[..n]);
            filled += n;
            within += n;
            if within == parts[part].len() {
                part += 1;
                within = 0;
            }
        }
        let answer = hci.run(vop::RTL_DOWNLOAD, &piece[..=filled])?;
        // Its answer: the index taken.
        if answer.len() != 1 {
            return Err(Error::Answer(vop::RTL_DOWNLOAD));
        }
    }
    Ok(total)
}

fn realtek<T: Transport>(hci: &mut Hci<T>, version: Version, disk: &mut dyn Disk, space: &mut dyn Space) -> Result<Outcome, Error> {
    let Some(chip) = realtek_chip(&version) else { return Ok(Outcome::NotKnown { manufacturer: version.manufacturer }) };
    let file = name(format_args!("rtl_bt/{}_fw.bin", chip.name));
    let buffer = space.space();
    let Some(length) = read_file(disk, &file, buffer)? else { return Ok(Outcome::Missing(Vendor::Realtek, file)) };
    if !chip.rom_version {
        // The 8723A: the file is the patch itself, sent as it is.
        if length < 8 || &buffer[..8] == RTL_SIGNATURE {
            return Err(Error::File(file, "not an 8723A patch"));
        }
        let bytes = realtek_download(hci, [&buffer[..length], &[], &[]])?;
        return Ok(Outcome::Loaded { vendor: Vendor::Realtek, file, bytes, extra: None });
    }
    let rom = match hci.run(vop::RTL_READ_ROM_VERSION, &[])? {
        [rom] => *rom,
        _ => return Err(Error::Answer(vop::RTL_READ_ROM_VERSION)),
    };
    let patch = realtek_patch(&buffer[..length], chip.lmp_subversion, rom, &file)?;
    // The configuration after the file, in the same buffer.
    let config = name(format_args!("rtl_bt/{}_config.bin", chip.name));
    let (head, tail) = buffer.split_at_mut(length);
    let config_length = if chip.config { read_file(disk, &config, tail)? } else { None };
    let patch_bytes = &head[patch.offset..patch.offset + patch.length - 4];
    let config_bytes: &[u8] = config_length.map_or(&[], |n| &tail[..n]);
    let bytes = realtek_download(hci, [patch_bytes, &patch.version, config_bytes])?;
    // As Linux does: the version read again, now the patch's.
    hci.local_version()?;
    Ok(Outcome::Loaded { vendor: Vendor::Realtek, file, bytes, extra: config_length.map(|_| config) })
}

// ---- Broadcom ----

/// Broadcom's USB chips by LMP subversion, as Linux's btbcm names them.
pub const BROADCOM_CHIPS: [(u16, &str); 12] = [
    (0x2105, "BCM20703A1"),
    (0x210B, "BCM43142A0"),
    (0x2112, "BCM4314A0"),
    (0x2118, "BCM20702A0"),
    (0x2126, "BCM4335A0"),
    (0x220E, "BCM20702A1"),
    (0x230F, "BCM4356A2"),
    (0x4106, "BCM4335B0"),
    (0x410E, "BCM20702B0"),
    (0x6109, "BCM4335C0"),
    (0x610C, "BCM4354"),
    (0x6607, "BCM4350C5"),
];

/// An .hcd file checked: records, each an HCI command (opcode, length,
/// parameters), wholly in the file, each a vendor command (OGF 0x3F) -
/// a patch has no business sending any other. The records' count.
pub fn hcd_records(file: &[u8], n: &Name) -> Result<usize, Error> {
    let mut at = 0;
    let mut count = 0;
    while at < file.len() {
        if at + 3 > file.len() {
            return Err(Error::File(*n, "a record's header runs past the end"));
        }
        let opcode = le16(file, at).unwrap_or(0);
        let end = at + 3 + usize::from(file[at + 2]);
        if end > file.len() {
            return Err(Error::File(*n, "a record runs past the end"));
        }
        if opcode >> 10 != 0x3F {
            return Err(Error::File(*n, "a record that is not a vendor command"));
        }
        count += 1;
        at = end;
    }
    if count == 0 {
        return Err(Error::File(*n, "no records"));
    }
    Ok(count)
}

fn broadcom<T: Transport>(hci: &mut Hci<T>, version: Version, vid: u16, pid: u16, disk: &mut dyn Disk, space: &mut dyn Space) -> Result<Outcome, Error> {
    let buffer = space.space();
    let chip = BROADCOM_CHIPS.iter().find(|(s, _)| *s == version.lmp_subversion).map(|(_, chip)| *chip);
    let mut names = [None, None];
    if let Some(chip) = chip {
        names[0] = Some(name(format_args!("brcm/{chip}-{vid:04x}-{pid:04x}.hcd")));
    }
    names[1] = Some(name(format_args!("brcm/BCM-{vid:04x}-{pid:04x}.hcd")));
    let mut found = None;
    for file in names.into_iter().flatten() {
        if let Some(length) = read_file(disk, &file, buffer)? {
            found = Some((file, length));
            break;
        }
    }
    let Some((file, length)) = found else {
        let shown = names[0].or(names[1]).unwrap_or_else(Name::new);
        return Ok(Outcome::Missing(Vendor::Broadcom, shown));
    };
    let hcd = &buffer[..length];
    hcd_records(hcd, &file)?;
    hci.run(vop::BCM_DOWNLOAD_MINIDRIVER, &[])?;
    hci.sleep(BCM_MINIDRIVER_PAUSE)?;
    let mut at = 0;
    while at < hcd.len() {
        let opcode = u16::from_le_bytes([hcd[at], hcd[at + 1]]);
        let end = at + 3 + usize::from(hcd[at + 2]);
        hci.run(opcode, &hcd[at + 3..end])?;
        at = end;
    }
    hci.sleep(BCM_LAUNCH_PAUSE)?;
    hci.run(op::RESET, &[])?;
    Ok(Outcome::Loaded { vendor: Vendor::Broadcom, file, bytes: length, extra: None })
}

#[cfg(test)]
#[path = "firmware_tests.rs"]
mod tests;
