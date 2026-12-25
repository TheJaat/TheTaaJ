//! k219-firmware-1's tests: each maker's load against the simulated
//! radio's ROM (`sim::Rom`), with synthetic files - never a maker's own.

use super::*;
use crate::sim::{self, Firmware, Note, Out, Radio, Rom, RomKind};
use crate::Controller;
use std::collections::{HashMap, VecDeque};

/// The simulated radio as a transport; time passes 10 ms a pause.
struct Air {
    radio: Radio,
    events: VecDeque<Vec<u8>>,
    notes: Vec<Note>,
    commands: Vec<Vec<u8>>,
    now: u64,
}

impl Air {
    fn new(rom: Option<Rom>) -> Air {
        let radio = match rom {
            Some(rom) => Radio::default().with_rom(rom),
            None => Radio::default(),
        };
        Air { radio, events: VecDeque::new(), notes: Vec::new(), commands: Vec::new(), now: 0 }
    }

    fn take(events: &mut VecDeque<Vec<u8>>, notes: &mut Vec<Note>, o: Out) {
        match o {
            Out::Event(e) => events.push_back(e.to_vec()),
            Out::Acl(_) => {}
            Out::Note(n) => notes.push(n),
        }
    }

    fn rom(&self) -> Rom {
        *self.radio.rom().expect("a ROM")
    }

    fn wrong(&self) -> Vec<&'static str> {
        self.notes.iter().filter_map(|n| if let Note::Firmware(Firmware::Wrong(w)) = n { Some(*w) } else { None }).collect()
    }

    fn sent(&self, opcode: u16) -> usize {
        self.commands.iter().filter(|c| u16::from_le_bytes([c[0], c[1]]) == opcode).count()
    }
}

impl Transport for Air {
    fn command(&mut self, bytes: &[u8]) -> bool {
        self.commands.push(bytes.to_vec());
        let Air { radio, events, notes, now, .. } = self;
        radio.command(bytes, *now, &mut |b: &mut [u8]| b.fill(7), &mut |o| Air::take(events, notes, o));
        true
    }
    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        let e = self.events.pop_front()?;
        into[..e.len()].copy_from_slice(&e);
        Some(e.len())
    }
    fn pause(&mut self) {
        self.now += 10;
        let Air { radio, events, notes, now, .. } = self;
        radio.tick(*now, &mut |o| Air::take(events, notes, o));
    }
    fn ticks(&mut self) -> u64 {
        self.now / 10
    }
}

/// Files by their path; `failing` makes every read fail.
#[derive(Default)]
struct Files {
    files: HashMap<String, Vec<u8>>,
    failing: bool,
    asked: Vec<String>,
}

impl Files {
    fn with(mut self, name: &str, bytes: Vec<u8>) -> Files {
        self.files.insert(format!("{DIRECTORY}{name}"), bytes);
        self
    }
}

impl Disk for Files {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read {
        self.asked.push(path.to_string());
        if self.failing {
            return Read::Failed;
        }
        match self.files.get(path) {
            None => Read::Missing,
            Some(b) if b.len() > into.len() => Read::TooLong,
            Some(b) => {
                into[..b.len()].copy_from_slice(b);
                Read::Bytes(b.len())
            }
        }
    }
}

fn run(air: &mut Air, vid: u16, pid: u16, files: &mut Files) -> Result<Outcome, Error> {
    let mut buffer = vec![0u8; FILE_MAX];
    load(air, vid, pid, files, &mut &mut buffer[..])
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

fn nm(s: &str) -> Name {
    name(format_args!("{s}"))
}

// ---- Realtek ----

const RTL8761BU: RomKind = RomKind::Realtek { lmp_subversion: 0x8761, hci_revision: 0xB, hci_version: 0xA, rom_version: 1 };
const RTL_VERSION: [u8; 4] = [0x78, 0x56, 0x34, 0x12];

/// An epatch: patches for chip IDs 1 and 2 (`patches`), project `project`,
/// with an unrelated extension instruction nearer the end to be skipped.
fn epatch(patches: &[(u16, Vec<u8>)], project: u8) -> Vec<u8> {
    let mut f = b"Realtech".to_vec();
    f.extend_from_slice(&RTL_VERSION);
    f.extend_from_slice(&(patches.len() as u16).to_le_bytes());
    for (id, _) in patches {
        f.extend_from_slice(&id.to_le_bytes());
    }
    for (_, p) in patches {
        f.extend_from_slice(&(p.len() as u16).to_le_bytes());
    }
    let mut offset = 14 + 8 * patches.len();
    for (_, p) in patches {
        f.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += p.len();
    }
    for (_, p) in patches {
        f.extend_from_slice(p);
    }
    f.extend_from_slice(&[project, 1, 0]);
    f.extend_from_slice(&[9, 9, 9, 9, 3, 2]);
    f.extend_from_slice(&RTL_EXTENSION);
    f
}

fn realtek_expected(patch: &[u8], config: &[u8]) -> (u32, u32) {
    let mut d = sim::digest(sim::DIGEST_START, &patch[..patch.len() - 4]);
    d = sim::digest(d, &RTL_VERSION);
    d = sim::digest(d, config);
    ((patch.len() + config.len()) as u32, d)
}

#[test]
fn realtek_patch_and_config_are_sent_in_order() {
    let other = bytes(300, 1);
    let mine = bytes(700, 2);
    let config = bytes(40, 3);
    let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", epatch(&[(1, other), (2, mine.clone())], 14)).with("rtl_bt/rtl8761bu_config.bin", config.clone());
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    let outcome = run(&mut air, 0x0BDA, 0x8771, &mut files).unwrap();
    assert_eq!(outcome, Outcome::Loaded { vendor: Vendor::Realtek, file: nm("rtl_bt/rtl8761bu_fw.bin"), bytes: 740, extra: Some(nm("rtl_bt/rtl8761bu_config.bin")) });
    assert_eq!(air.wrong(), Vec::<&str>::new());
    let rom = air.rom();
    assert!(rom.patched);
    assert_eq!((rom.bytes, rom.digest), realtek_expected(&mine, &config));
    assert_eq!(air.sent(vop::RTL_DOWNLOAD), 3);
    // The radio starts as any, after.
    let controller = Controller::start(&mut air).unwrap();
    assert_eq!(controller.info.manufacturer, company::REALTEK);
}

#[test]
fn realtek_without_config_and_many_pieces_wraps_its_index() {
    // 40000 bytes: 159 pieces, past index 0x7F and back to 1.
    let mine = bytes(40000, 5);
    let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", epatch(&[(2, mine.clone())], 3));
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    let outcome = run(&mut air, 0x0BDA, 0x8771, &mut files).unwrap();
    assert!(matches!(outcome, Outcome::Loaded { bytes: 40000, extra: None, .. }), "{outcome:?}");
    assert_eq!(air.wrong(), Vec::<&str>::new());
    assert_eq!((air.rom().bytes, air.rom().digest), realtek_expected(&mine, &[]));
    assert_eq!(air.sent(vop::RTL_DOWNLOAD), 159);
}

#[test]
fn realtek_index_sequence() {
    let seq: Vec<u8> = (0..300).map(|i| realtek_index(i, 300)).collect();
    assert_eq!(&seq[..3], &[0, 1, 2]);
    assert_eq!(seq[0x7F], 0x7F);
    assert_eq!(seq[0x80], 1);
    assert_eq!(seq[0x80 + 0x7E], 0x7F);
    assert_eq!(seq[0x80 + 0x7F], 1);
    assert_eq!(seq[299] & 0x80, 0x80);
    assert!(seq[..299].iter().all(|i| i & 0x80 == 0));
    assert_eq!(realtek_pieces(504), 3);
    assert_eq!(realtek_pieces(503), 2);
    assert_eq!(realtek_pieces(0), 1);
}

#[test]
fn realtek_exact_multiple_ends_with_an_empty_piece() {
    // 500 bytes of patch + 4 of version = 504 = 2 x 252: a third, empty.
    let mine = bytes(504, 9);
    let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", epatch(&[(2, mine.clone())], 14));
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    run(&mut air, 0x0BDA, 0x8771, &mut files).unwrap();
    assert_eq!(air.wrong(), Vec::<&str>::new());
    assert_eq!(air.sent(vop::RTL_DOWNLOAD), 3);
    assert_eq!(air.commands.iter().rfind(|c| u16::from_le_bytes([c[0], c[1]]) == vop::RTL_DOWNLOAD).unwrap(), &vec![0x20, 0xFC, 1, 0x82]);
}

#[test]
fn realtek_missing_file_leaves_the_rom() {
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    let outcome = run(&mut air, 0x0BDA, 0x8771, &mut Files::default()).unwrap();
    assert_eq!(outcome, Outcome::Missing(Vendor::Realtek, nm("rtl_bt/rtl8761bu_fw.bin")));
    assert!(!air.rom().patched);
    assert_eq!(air.sent(vop::RTL_DOWNLOAD) + air.sent(vop::RTL_READ_ROM_VERSION), 0);
    assert!(outcome.to_string().contains("/system/firmware/bluetooth/rtl_bt/rtl8761bu_fw.bin is not on the disk"));
}

#[test]
fn realtek_refuses_files_for_others() {
    let mine = bytes(300, 2);
    let cases: [(Vec<u8>, &str); 5] = [
        (epatch(&[(2, mine.clone())], 8), "it is for another chip"),
        (epatch(&[(2, mine.clone())], 99), "a project ID not known"),
        (epatch(&[(5, mine.clone())], 14), "no patch for this chip's ROM version"),
        ({
            let mut f = epatch(&[(2, mine.clone())], 14);
            let n = f.len();
            f[n - 1] ^= 1;
            f
        }, "no extension at its end"),
        ({
            let mut f = epatch(&[(2, mine.clone())], 14);
            f[0] = b'X';
            f
        }, "no epatch signature"),
    ];
    for (file, why) in cases {
        let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", file);
        let mut air = Air::new(Some(Rom::new(RTL8761BU)));
        assert_eq!(run(&mut air, 0x0BDA, 0x8771, &mut files), Err(Error::File(nm("rtl_bt/rtl8761bu_fw.bin"), why)));
        assert_eq!(air.sent(vop::RTL_DOWNLOAD), 0, "{why}: nothing sent");
    }
    let mut v2 = epatch(&[(2, mine)], 14);
    v2[..8].copy_from_slice(RTL_SIGNATURE_V2);
    let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", v2);
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    assert!(matches!(run(&mut air, 0x0BDA, 0x8771, &mut files), Err(Error::Unsupported(_))));
}

#[test]
fn realtek_patch_pointing_outside_the_file_is_refused() {
    let mut f = epatch(&[(2, bytes(300, 2))], 14);
    // Its length raised past the file's end.
    f[16..18].copy_from_slice(&0xF000u16.to_le_bytes());
    assert_eq!(realtek_patch(&f, 0x8761, 1, &nm("x")), Err(Error::File(nm("x"), "its patch lies outside it")));
    let mut f = epatch(&[(2, bytes(300, 2))], 14);
    // Too many patches for the file.
    f[12..14].copy_from_slice(&0x4000u16.to_le_bytes());
    assert_eq!(realtek_patch(&f, 0x8761, 1, &nm("x")), Err(Error::File(nm("x"), "its table of patches runs past its end")));
}

#[test]
fn realtek_hostile_files_never_panic() {
    let good = epatch(&[(1, bytes(50, 1)), (2, bytes(90, 2))], 14);
    for end in 0..good.len() {
        let _ = realtek_patch(&good[..end], 0x8761, 1, &nm("x"));
    }
    for at in 0..good.len() {
        for flip in [0x01u8, 0x80, 0xFF] {
            let mut f = good.clone();
            f[at] ^= flip;
            if let Ok(p) = realtek_patch(&f, 0x8761, 1, &nm("x")) {
                assert!(p.offset + p.length <= f.len() && p.length >= 4);
            }
        }
    }
}

#[test]
fn realtek_already_patched_or_unknown_chip_is_not_loaded() {
    let mut files = Files::default().with("rtl_bt/rtl8761bu_fw.bin", epatch(&[(2, bytes(300, 2))], 14));
    let unknown = RomKind::Realtek { lmp_subversion: 0x8761, hci_revision: 0x3, hci_version: 0xA, rom_version: 1 };
    let mut air = Air::new(Some(Rom::new(unknown)));
    assert_eq!(run(&mut air, 0x0BDA, 0x8771, &mut files), Ok(Outcome::NotKnown { manufacturer: company::REALTEK }));
    // Loaded once: started again, it says the patch's version.
    let mut air = Air::new(Some(Rom::new(RTL8761BU)));
    run(&mut air, 0x0BDA, 0x8771, &mut files).unwrap();
    let before = air.sent(vop::RTL_DOWNLOAD);
    assert_eq!(run(&mut air, 0x0BDA, 0x8771, &mut files), Ok(Outcome::NotKnown { manufacturer: company::REALTEK }));
    assert_eq!(air.sent(vop::RTL_DOWNLOAD), before);
}

#[test]
fn realtek_8723a_raw_patch() {
    let kind = RomKind::Realtek { lmp_subversion: 0x1200, hci_revision: 0xB, hci_version: 0x6, rom_version: 0 };
    let raw = bytes(600, 4);
    let mut files = Files::default().with("rtl_bt/rtl8723a_fw.bin", raw.clone());
    let mut air = Air::new(Some(Rom::new(kind)));
    assert!(matches!(run(&mut air, 0x0BDA, 0x0723, &mut files), Ok(Outcome::Loaded { bytes: 600, .. })));
    assert_eq!(air.rom().digest, sim::digest(sim::DIGEST_START, &raw));
    assert_eq!(air.sent(vop::RTL_READ_ROM_VERSION), 0);
    // An epatch is not one.
    let mut files = Files::default().with("rtl_bt/rtl8723a_fw.bin", epatch(&[(1, bytes(30, 1))], 0));
    let mut air = Air::new(Some(Rom::new(kind)));
    assert!(matches!(run(&mut air, 0x0BDA, 0x0723, &mut files), Err(Error::File(_, "not an 8723A patch"))));
}

// ---- Broadcom ----

const BCM20702A1: RomKind = RomKind::Broadcom { lmp_subversion: 0x220E };

fn hcd(records: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut f = Vec::new();
    for (opcode, p) in records {
        f.extend_from_slice(&opcode.to_le_bytes());
        f.push(p.len() as u8);
        f.extend_from_slice(p);
    }
    f
}

fn ram_patch() -> Vec<(u16, Vec<u8>)> {
    let mut r: Vec<(u16, Vec<u8>)> = (0..5).map(|i| (0xFC4C, bytes(200, i))).collect();
    r.push((vop::BCM_LAUNCH_RAM, vec![0xFF, 0xFF, 0xFF, 0xFF]));
    r
}

#[test]
fn broadcom_patchram_then_reset() {
    let records = ram_patch();
    let file = hcd(&records);
    let mut files = Files::default().with("brcm/BCM20702A1-0a5c-21e8.hcd", file.clone());
    let mut air = Air::new(Some(Rom::new(BCM20702A1)));
    let outcome = run(&mut air, 0x0A5C, 0x21E8, &mut files).unwrap();
    assert_eq!(outcome, Outcome::Loaded { vendor: Vendor::Broadcom, file: nm("brcm/BCM20702A1-0a5c-21e8.hcd"), bytes: file.len(), extra: None });
    assert_eq!(air.wrong(), Vec::<&str>::new());
    let rom = air.rom();
    assert!(rom.patched);
    assert_eq!(rom.records, 6);
    let mut d = sim::DIGEST_START;
    for (opcode, p) in &records {
        d = sim::digest(d, &opcode.to_le_bytes());
        d = sim::digest(d, p);
    }
    assert_eq!(rom.digest, d);
    // Minidriver first, a Reset last, the pauses kept (50 + 250 ms).
    let order: Vec<u16> = air.commands.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(order[2], vop::BCM_DOWNLOAD_MINIDRIVER);
    assert_eq!(*order.last().unwrap(), op::RESET);
    assert!(air.now >= 300, "{} ms", air.now);
}

#[test]
fn broadcom_names_by_usb_ids_when_the_chip_is_not_known() {
    let unknown = RomKind::Broadcom { lmp_subversion: 0x1234 };
    let mut files = Files::default().with("brcm/BCM-0b05-17cb.hcd", hcd(&ram_patch()));
    let mut air = Air::new(Some(Rom::new(unknown)));
    assert!(matches!(run(&mut air, 0x0B05, 0x17CB, &mut files), Ok(Outcome::Loaded { .. })));
    // A known chip falls back to the same name.
    let mut files = Files::default().with("brcm/BCM-0a5c-21e8.hcd", hcd(&ram_patch()));
    let mut air = Air::new(Some(Rom::new(BCM20702A1)));
    assert!(matches!(run(&mut air, 0x0A5C, 0x21E8, &mut files), Ok(Outcome::Loaded { file, .. }) if file == nm("brcm/BCM-0a5c-21e8.hcd")));
    assert_eq!(files.asked.len(), 2);
    let mut air = Air::new(Some(Rom::new(BCM20702A1)));
    assert_eq!(run(&mut air, 0x0A5C, 0x21E8, &mut Files::default()), Ok(Outcome::Missing(Vendor::Broadcom, nm("brcm/BCM20702A1-0a5c-21e8.hcd"))));
    assert_eq!(air.sent(vop::BCM_DOWNLOAD_MINIDRIVER), 0);
}

#[test]
fn broadcom_refuses_bad_records_before_sending_any() {
    let n = nm("brcm/BCM20702A1-0a5c-21e8.hcd");
    let mut not_vendor = ram_patch();
    // Write Scan Enable: not a patch's to send.
    not_vendor.insert(2, (0x0C1A, vec![3]));
    let mut cut = hcd(&ram_patch());
    cut.truncate(cut.len() - 2);
    let mut header_cut = hcd(&ram_patch());
    header_cut.extend_from_slice(&[0x4C, 0xFC]);
    for (file, why) in [(hcd(&not_vendor), "a record that is not a vendor command"), (cut, "a record runs past the end"), (header_cut, "a record's header runs past the end"), (Vec::new(), "no records")] {
        let mut files = Files::default().with(n.as_str(), file);
        let mut air = Air::new(Some(Rom::new(BCM20702A1)));
        assert_eq!(run(&mut air, 0x0A5C, 0x21E8, &mut files), Err(Error::File(n, why)));
        assert_eq!(air.sent(vop::BCM_DOWNLOAD_MINIDRIVER), 0, "{why}");
    }
}

// ---- Intel ----

const BOOT: u32 = 0x0004_0800;

/// An .sfi's commands: some vendor commands, Intel NOPs (FC02) to keep
/// each run on a 4-byte boundary, Write Boot Params with `BOOT`.
fn sfi_commands_bytes(large: bool) -> Vec<u8> {
    let mut c = Vec::new();
    let run = |opcode: u16, p: &[u8], c: &mut Vec<u8>| {
        c.extend_from_slice(&opcode.to_le_bytes());
        c.push(p.len() as u8);
        c.extend_from_slice(p);
    };
    let mut boot = BOOT.to_le_bytes().to_vec();
    boot.extend_from_slice(&[10, 20, 19]);
    run(vop::INTEL_WRITE_BOOT_PARAMS, &boot, &mut c); // 3 + 7 = 10
    run(0xFC02, &[0], &mut c); // + 4 = 14
    run(0xFC02, &[], &mut c); // + 3 = 17
    run(0xFC02, &[0, 0, 0, 0], &mut c); // + 7 = 24: a boundary
    let pieces = if large { 12 } else { 3 };
    for i in 0..pieces {
        run(0xFC8E, &bytes(249, i), &mut c); // 252 each
    }
    if large {
        // A run of 516 bytes - three Secure Sends (252, 252, 12) - and
        // one of 84.
        run(0xFC8E, &bytes(255, 1), &mut c); // 258
        run(0xFC8E, &bytes(255, 2), &mut c); // 258: 516
        run(0xFC8E, &bytes(81, 3), &mut c); // 84
    }
    c
}

fn sfi(header: usize, css: Option<(u32, Option<u32>)>, large: bool) -> Vec<u8> {
    let mut f = bytes(header, 0x40);
    if let Some((rsa, ecdsa)) = css {
        f[8..12].copy_from_slice(&rsa.to_le_bytes());
        if let Some(ecdsa) = ecdsa {
            f[INTEL_RSA_HEADER] = 0x06;
            f[INTEL_RSA_HEADER + 8..INTEL_RSA_HEADER + 12].copy_from_slice(&ecdsa.to_le_bytes());
        }
    }
    f.extend_from_slice(&sfi_commands_bytes(large));
    f
}

const LEGACY_SFP: RomKind = RomKind::IntelLegacy { hw_variant: 0x0B, hw_revision: 0x10, fw_revision: 0x50, dev_revid: 5 };

fn ddc() -> Vec<u8> {
    // Records: length (ID and value), ID (2), value.
    let mut d = vec![3, 0x01, 0x00, 0x07];
    d.extend_from_slice(&[5, 0x02, 0x01, 1, 2, 3]);
    d
}

#[test]
fn intel_legacy_bootloader_loads_boots_and_configures() {
    let file = sfi(INTEL_RSA_HEADER, None, true);
    let mut files = Files::default().with("intel/ibt-11-5.sfi", file.clone()).with("intel/ibt-11-5.ddc", ddc());
    let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
    // The bootloader takes no Reset: the radio does not start before.
    assert!(Controller::start(&mut Air::new(Some(Rom::new(LEGACY_SFP)))).is_err());
    let outcome = run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files).unwrap();
    assert_eq!(outcome, Outcome::Loaded { vendor: Vendor::Intel, file: nm("intel/ibt-11-5.sfi"), bytes: file.len(), extra: Some(nm("intel/ibt-11-5.ddc")) });
    assert_eq!(air.wrong(), Vec::<&str>::new());
    let rom = air.rom();
    assert!(rom.patched);
    assert_eq!(rom.boot_address, Some(BOOT));
    assert_eq!(rom.ddc_records, 2);
    // Headers (128, 256, 256) then the commands: everything but bytes
    // 384..388 and 644.. of the header.
    let mut d = sim::digest(sim::DIGEST_START, &file[..384]);
    d = sim::digest(d, &file[388..644]);
    d = sim::digest(d, &file[644..]);
    assert_eq!(rom.digest, d);
    // 1 + 2 + 2 header fragments; data: 24, 12 x 252, then a run of
    // 516 (252, 252, 12) and one of 84.
    assert_eq!(rom.fragments, 5 + 1 + 12 + 3 + 1);
    assert_eq!(air.sent(op::RESET), 0);
    assert!(air.notes.contains(&Note::Firmware(Firmware::Booted { address: BOOT })));
    // Now the radio starts.
    assert!(Controller::start(&mut air).is_ok());
}

#[test]
fn intel_file_names() {
    assert_eq!(intel_file(&IntelVersion::Legacy { hw_variant: 0x0C, hw_revision: 0, fw_revision: 0, fw_variant: 6 }, 16), Ok(nm("intel/ibt-12-16.sfi")));
    assert_eq!(intel_file(&IntelVersion::Legacy { hw_variant: 0x12, hw_revision: 16, fw_revision: 1, fw_variant: 6 }, 0), Ok(nm("intel/ibt-18-16-1.sfi")));
    assert!(matches!(intel_file(&IntelVersion::Legacy { hw_variant: 0x08, hw_revision: 0, fw_revision: 0, fw_variant: 6 }, 0), Err(Error::Unsupported(_))));
    // CNVi top type 0x400 step 0: 0x4000, its bytes swapped; CNVr type 0x410 step 1: 0x4101.
    let tlv = IntelVersion::Tlv { cnvi_top: 0x0000_0400, cnvr_top: 0x0100_0410, cnvi_bt: 0x0017_3700, image_type: 1, sbe_type: 0, limited_cce: 0 };
    assert_eq!(intel_file(&tlv, 0), Ok(nm("intel/ibt-0040-0141.sfi")));
    let blazar = IntelVersion::Tlv { cnvi_top: 0x0000_0400, cnvr_top: 0x0100_0410, cnvi_bt: 0x001E_3700, image_type: 1, sbe_type: 0, limited_cce: 0 };
    assert!(matches!(intel_file(&blazar, 0), Err(Error::Unsupported(_))));
    assert_eq!(nm("intel/ibt-11-5.sfi").with_ending(".ddc"), nm("intel/ibt-11-5.ddc"));
}

#[test]
fn intel_version_is_read_strictly() {
    assert_eq!(intel_version(&[0x37, 0x0B, 0x10, 0x06, 0x50, 1, 2, 3, 4]), Some(IntelVersion::Legacy { hw_variant: 0x0B, hw_revision: 0x10, fw_variant: 6, fw_revision: 0x50 }));
    // A record past the end; a CNVi top too short; one missing.
    assert_eq!(intel_version(&[0x10, 4, 1, 2, 3]), None);
    assert_eq!(intel_version(&[0x10, 2, 1, 2, 0x11, 4, 0, 0, 0, 0, 0x12, 4, 0, 0, 0, 0, 0x1C, 1, 1]), None);
    assert_eq!(intel_version(&[0x11, 4, 0, 0, 0, 0, 0x12, 4, 0, 0, 0, 0, 0x1C, 1, 1]), None);
    assert_eq!(intel_version(&[0x10]), None);
    // An image type of no bytes.
    assert_eq!(intel_version(&[0x10, 4, 0, 0, 0, 0, 0x11, 4, 0, 0, 0, 0, 0x12, 4, 0, 0, 0, 0, 0x1C, 0]), None);
}

fn tlv(variant: u8, sbe_type: u8) -> RomKind {
    RomKind::IntelTlv { cnvi_top: 0x0000_0400, cnvr_top: 0x0100_0410, cnvi_bt: u32::from(variant) << 16 | 0x37 << 8, sbe_type }
}

#[test]
fn intel_tlv_rsa_and_ecdsa() {
    // Variant 0x14 (RSA only), and 0x17 with each engine.
    for (variant, sbe, ecdsa) in [(0x14u8, 0u8, false), (0x17, 0, true), (0x17, 1, true)] {
        let header = if ecdsa { INTEL_RSA_HEADER + INTEL_ECDSA_HEADER } else { INTEL_RSA_HEADER };
        let file = sfi(header, Some((INTEL_CSS_RSA, ecdsa.then_some(INTEL_CSS_ECDSA))), false);
        let mut files = Files::default().with("intel/ibt-0040-0141.sfi", file.clone());
        let mut air = Air::new(Some(Rom::new(tlv(variant, sbe))));
        let outcome = run(&mut air, INTEL_USB_VENDOR, 0x0026, &mut files);
        assert_eq!(outcome, Ok(Outcome::Loaded { vendor: Vendor::Intel, file: nm("intel/ibt-0040-0141.sfi"), bytes: file.len(), extra: None }), "{variant:#x} {sbe}");
        assert_eq!(air.wrong(), Vec::<&str>::new(), "{variant:#x} {sbe}");
        let mut d = sim::DIGEST_START;
        let headers: [(usize, usize); 3] = if sbe == 1 { [(644, 128), (772, 96), (868, 96)] } else { [(0, 128), (128, 256), (388, 256)] };
        for (at, n) in headers {
            d = sim::digest(d, &file[at..at + n]);
        }
        d = sim::digest(d, &file[header..]);
        assert_eq!(air.rom().digest, d, "{variant:#x} {sbe}");
        assert_eq!(air.sent(vop::INTEL_READ_BOOT_PARAMS), 0);
    }
    // 0x17 without the ECDSA header after the RSA one.
    let mut files = Files::default().with("intel/ibt-0040-0141.sfi", sfi(INTEL_RSA_HEADER + INTEL_ECDSA_HEADER, Some((INTEL_CSS_RSA, None)), false));
    let mut air = Air::new(Some(Rom::new(tlv(0x17, 0))));
    assert!(matches!(run(&mut air, INTEL_USB_VENDOR, 0x0026, &mut files), Err(Error::File(_, "no ECDSA header after the RSA one"))));
    assert_eq!(air.sent(vop::INTEL_SECURE_SEND), 0);
}

#[test]
fn intel_running_firmware_is_left() {
    let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
    let mut files = Files::default().with("intel/ibt-11-5.sfi", sfi(INTEL_RSA_HEADER, None, false));
    run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files).unwrap();
    let sends = air.sent(vop::INTEL_SECURE_SEND);
    assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files), Ok(Outcome::Running(Vendor::Intel)));
    assert_eq!(air.sent(vop::INTEL_SECURE_SEND), sends);
}

#[test]
fn intel_refused_firmware_is_not_booted() {
    let mut rom = Rom::new(LEGACY_SFP);
    rom.refuse = true;
    let mut air = Air::new(Some(rom));
    let mut files = Files::default().with("intel/ibt-11-5.sfi", sfi(INTEL_RSA_HEADER, None, false));
    assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files), Err(Error::Refused(1)));
    assert_eq!(air.sent(vop::INTEL_RESET), 0);
    assert!(!air.rom().patched);
}

#[test]
fn intel_bad_files_are_refused_before_sending() {
    let n = nm("intel/ibt-11-5.sfi");
    let mut unaligned = sfi(INTEL_RSA_HEADER, None, false);
    unaligned.extend_from_slice(&[0x02, 0xFC, 0]);
    let mut cut = sfi(INTEL_RSA_HEADER, None, false);
    cut.truncate(cut.len() - 1);
    for (file, why) in [
        (unaligned, "its commands do not end on a 4-byte boundary"),
        (cut, "a command runs past the end"),
        (bytes(600, 1), "shorter than its RSA header"),
        (bytes(INTEL_RSA_HEADER, 1), "no commands"),
    ] {
        let mut files = Files::default().with(n.as_str(), file);
        let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
        assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files), Err(Error::File(n, why)));
        assert_eq!(air.sent(vop::INTEL_SECURE_SEND), 0, "{why}");
    }
    // A bad DDC: after the boot (the radio works), said.
    let mut bad = ddc();
    bad.push(9);
    let mut files = Files::default().with(n.as_str(), sfi(INTEL_RSA_HEADER, None, false)).with("intel/ibt-11-5.ddc", bad);
    let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
    assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut files), Err(Error::File(nm("intel/ibt-11-5.ddc"), "a DDC record of a wrong length")));
    assert_eq!(air.rom().ddc_records, 0);
    assert!(air.rom().patched);
}

#[test]
fn intel_missing_file_and_failing_disk() {
    let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
    assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut Files::default()), Ok(Outcome::Missing(Vendor::Intel, nm("intel/ibt-11-5.sfi"))));
    let mut air = Air::new(Some(Rom::new(LEGACY_SFP)));
    let mut failing = Files { failing: true, ..Files::default() };
    assert_eq!(run(&mut air, INTEL_USB_VENDOR, 0x0A2B, &mut failing), Err(Error::Read(nm("intel/ibt-11-5.sfi"))));
}

#[test]
fn intel_bootloader_route_over_usb() {
    let mut boot = IntelBoot::default();
    let send = Command::new(vop::INTEL_SECURE_SEND, &[0, 1, 2]);
    let reset = Command::new(vop::INTEL_RESET, &[0, 1, 0, 1, 0, 0, 0, 0]);
    let version = Command::new(vop::INTEL_READ_VERSION, &[0xFF]);
    // Another maker's radio: always the control endpoint.
    assert_eq!(boot.route(0x0BDA, send.bytes()), Route::Control);
    assert!(!boot.on);
    assert_eq!(boot.route(INTEL_USB_VENDOR, version.bytes()), Route::Control);
    // Intel Reset outside the bootloader is the radio's to complete.
    assert_eq!(boot.route(INTEL_USB_VENDOR, reset.bytes()), Route::Control);
    assert_eq!(boot.route(INTEL_USB_VENDOR, send.bytes()), Route::Bulk);
    assert!(boot.on);
    assert_eq!(boot.route(INTEL_USB_VENDOR, reset.bytes()), Route::ControlCompleted);
    assert!(!boot.on);
    let done = IntelBoot::completed();
    assert_eq!(Event::parse(&done).and_then(|e| e.command_complete()), Some((vop::INTEL_RESET, 0, &[][..])));
}

// ---- Any radio ----

#[test]
fn a_radio_that_needs_nothing() {
    let mut air = Air::new(None);
    assert_eq!(run(&mut air, sim::VENDOR, sim::PRODUCT, &mut Files::default()), Ok(Outcome::NotKnown { manufacturer: sim::MANUFACTURER }));
    assert_eq!(air.commands.len(), 2);
    assert!(Controller::start(&mut air).is_ok());
}

#[test]
fn outcomes_and_errors_said() {
    let loaded = Outcome::Loaded { vendor: Vendor::Realtek, file: nm("rtl_bt/a_fw.bin"), bytes: 10, extra: Some(nm("rtl_bt/a_config.bin")) };
    assert_eq!(loaded.to_string(), "Realtek: rtl_bt/a_fw.bin loaded (10 bytes), with rtl_bt/a_config.bin");
    assert_eq!(Error::Refused(1).to_string(), "the bootloader refused the firmware (result 0x01)");
    assert_eq!(Error::File(nm("x"), "why").to_string(), "x is not a firmware file: why");
}
