use super::*;

/// The registers as QEMU keeps them: what is written is read back,
/// except the ID (fixed) and the memory size (fixed); a mode wider than
/// the virtual width QEMU would widen it to, so the read-back checks
/// that the driver wrote it.
struct Qemu {
    regs: [u16; 16],
    writes: Vec<(usize, u16)>,
    /// The attribute controller (vga.c): its index, and whether the next
    /// write to 0x3c0 is data (the flip-flop). A reset clears both.
    ar_index: u8,
    ar_data_next: bool,
}

impl Qemu {
    fn new(memory_mib: u16) -> Qemu {
        let mut regs = [0; 16];
        regs[index::ID] = 0xB0C5;
        regs[index::VIDEO_MEMORY_64K] = memory_mib * 16;
        // The firmware's mode: 1024x768x32.
        regs[index::XRES] = 1024;
        regs[index::YRES] = 768;
        regs[index::BPP] = 32;
        regs[index::VIRT_WIDTH] = 1024;
        regs[index::ENABLE] = ENABLED | LINEAR_FRAMEBUFFER;
        // The firmware turned the display on.
        Qemu { regs, writes: Vec::new(), ar_index: vga::AR_ENABLE_DISPLAY, ar_data_next: false }
    }
}

impl Registers for Qemu {
    fn read(&mut self, index: usize) -> u16 {
        self.regs[index]
    }
    fn write(&mut self, index: usize, value: u16) {
        self.writes.push((index, value));
        if index != index::ID && index != index::VIDEO_MEMORY_64K {
            self.regs[index] = value;
        }
    }
    fn vga_read(&mut self, port: u16) -> u8 {
        if port == vga::IS1_RC {
            self.ar_data_next = false;
        }
        0
    }
    fn vga_write(&mut self, port: u16, value: u8) {
        if port == vga::ATT_W {
            if !self.ar_data_next {
                self.ar_index = value & 0x3f;
            }
            self.ar_data_next = !self.ar_data_next;
        }
    }
}

impl Qemu {
    /// What QEMU draws: the display on in the attribute index.
    fn shows(&self) -> bool {
        // QEMU's own test (vga.c, `ar_index & 0x20`), not the crate's constant.
        self.ar_index & 0x20 != 0
    }
}

#[test]
fn the_firmwares_mode_is_read_and_another_set() {
    let mut dispi = Dispi::new(Qemu::new(16), 16 << 20).unwrap();
    assert_eq!(dispi.memory, 16 << 20);
    assert_eq!(dispi.current(), Some(Mode { width: 1024, height: 768, pitch: 4096 }));
    let mode = dispi.set(800, 600).unwrap();
    assert_eq!(mode, Mode { width: 800, height: 600, pitch: 3200 });
    // Off first, on last with the linear framebuffer: as Linux does.
    let writes = &dispi.registers.writes;
    assert_eq!(writes.first(), Some(&(index::ENABLE, 0)));
    assert_eq!(writes.last(), Some(&(index::ENABLE, ENABLED | LINEAR_FRAMEBUFFER)));
    assert!(writes.contains(&(index::VIRT_WIDTH, 800)));
    assert_eq!(dispi.current(), Some(mode));
}

#[test]
fn modes_that_do_not_fit_or_make_no_sense_are_refused() {
    let mut dispi = Dispi::new(Qemu::new(4), 4 << 20).unwrap();
    assert_eq!(dispi.set(1920, 1080), Err(Refused::TooBig { needs: 1920 * 1080 * 4, has: 4 << 20 }));
    assert_eq!(dispi.set(0, 600), Err(Refused::BadSize));
    assert_eq!(dispi.set(801, 600), Err(Refused::BadSize));
    assert_eq!(dispi.set(20000, 600), Err(Refused::BadSize));
    // Nothing was written for any of them.
    assert!(dispi.registers.writes.is_empty());
    let modes: Vec<(u32, u32)> = dispi.modes().map(|m| (m.width, m.height)).collect();
    assert_eq!(modes.last(), Some(&(1280, 800)), "4 MiB: up to 1280x800");
    assert!(!modes.contains(&(1366, 768)), "1366 is not a multiple of 8");
}

#[test]
fn a_device_that_is_not_bochs_or_does_not_take_the_mode() {
    let mut other = Qemu::new(16);
    other.regs[index::ID] = 0xFFFF;
    assert_eq!(Dispi::new(other, 16 << 20).err(), Some(Refused::NotBochs(0xFFFF)));
    // An old one that does not say its memory: BAR 0's size.
    let mut old = Qemu::new(0);
    old.regs[index::VIDEO_MEMORY_64K] = 0;
    assert_eq!(Dispi::new(old, 8 << 20).unwrap().memory, 8 << 20);
    // A device that ignores the writes.
    struct Deaf(Qemu);
    impl Registers for Deaf {
        fn read(&mut self, index: usize) -> u16 {
            self.0.read(index)
        }
        fn write(&mut self, _: usize, _: u16) {}
        fn vga_read(&mut self, port: u16) -> u8 {
            self.0.vga_read(port)
        }
        fn vga_write(&mut self, _: u16, _: u8) {}
    }
    let mut deaf = Dispi::new(Deaf(Qemu::new(16)), 16 << 20).unwrap();
    assert_eq!(deaf.set(800, 600), Err(Refused::NotTaken(Mode { width: 800, height: 600, pitch: 3200 })));
    assert_eq!(parse_size("800x600"), Some((800, 600)));
    assert_eq!(parse_size(" 1024X768 "), Some((1024, 768)));
    assert_eq!(parse_size("big"), None);
}

/// QEMU's EDID for the boot tests' screen (`-vga std -global
/// VGA.xres=1024 -global VGA.yres=768`): the base block as
/// edid-generate.c makes it - the `edid` crate's tests build it step by
/// step from the C code; these are its bytes. RHT, "QEMU Monitor",
/// 1024x768 at 75 Hz preferred, 26x19 cm.
const QEMU_1024X768: [u8; 128] = [
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x49, 0x14, 0x34, 0x12, 0x00, 0x00, 0x00, 0x00, //
    0x2A, 0x18, 0x01, 0x04, 0xA5, 0x1A, 0x13, 0x78, 0x06, 0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, //
    0x0F, 0x50, 0x54, 0x21, 0x08, 0x00, 0xE1, 0xC0, 0xD1, 0xC0, 0xD1, 0x00, 0xA9, 0x40, 0xB3, 0x00, //
    0x95, 0x00, 0x81, 0x80, 0x81, 0x40, 0x25, 0x20, 0x00, 0x66, 0x41, 0x00, 0x1A, 0x30, 0x00, 0x1E, //
    0x33, 0x40, 0x04, 0xC3, 0x10, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0xF7, 0x00, 0x0A, 0x00, 0x40, //
    0x82, 0x00, 0x28, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFD, 0x00, 0x32, //
    0x7D, 0x1E, 0xA0, 0xFF, 0x01, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0xFC, //
    0x00, 0x51, 0x45, 0x4D, 0x55, 0x20, 0x4D, 0x6F, 0x6E, 0x69, 0x74, 0x6F, 0x72, 0x0A, 0x01, 0x3D, //
];

fn listed(dispi: &Dispi<Qemu>, current: Option<Mode>, monitor: Option<&edid::Monitor>) -> String {
    let list: Vec<String> = dispi.offered(current, monitor).as_slice().iter().map(|m| format!("{}x{}", m.width, m.height)).collect();
    list.join(" ")
}

#[test]
fn the_modes_offered_with_and_without_the_monitors_edid() {
    let mut dispi = Dispi::new(Qemu::new(16), 16 << 20).unwrap();
    let current = dispi.current();
    // No EDID: exactly the list before edid-1 (mode-test.sh matches its
    // start: "1024x768 640x480 800x600 1280x720 1280x800").
    let before = "1024x768 640x480 800x600 1280x720 1280x800 1280x1024 1600x900 1920x1080 2560x1440";
    assert_eq!(listed(&dispi, current, None), before);
    // QEMU's EDID, preferred = current: the same start, then the
    // monitor's other modes (1366x768 never: not whole 8 pixels).
    let monitor = edid::Monitor::parse(&QEMU_1024X768).unwrap();
    let with = listed(&dispi, current, Some(&monitor));
    assert_eq!(with, format!("{before} 2048x1152 1920x1200 1600x1200 1680x1050 1440x900 1280x960 1280x768 1360x768 1400x1050 1792x1344 1856x1392 1920x1440"));
    // A monitor that prefers another size: it comes right after the
    // current. (QEMU's default 1280x800, made from the same bytes.)
    let mut other = QEMU_1024X768;
    other[54..72].copy_from_slice(&[0xEA, 0x29, 0x00, 0xC0, 0x51, 0x20, 0x1C, 0x30, 0x40, 0x26, 0x44, 0x40, 0x45, 0xCB, 0x10, 0x00, 0x00, 0x18]);
    other[127] = 0;
    other[127] = 0u8.wrapping_sub(other.iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    let other = edid::Monitor::parse(&other).unwrap();
    assert!(listed(&dispi, current, Some(&other)).starts_with("1024x768 1280x800 640x480 800x600 1280x720 1280x1024 1600x900"));
    // No mode set (current None): the preferred first.
    assert!(listed(&dispi, None, Some(&other)).starts_with("1280x800 640x480"));
    // The device's memory filters the monitor's modes too: at 4 MiB
    // (4,194,304 bytes) 1360x768 (4,177,920) is offered, 1280x1024 and
    // 1440x900 (5,242,880 and 5,184,000) are not.
    let small = Dispi::new(Qemu::new(4), 4 << 20).unwrap();
    for mode in small.offered(current, Some(&monitor)).as_slice() {
        assert!(mode.bytes() <= 4 << 20, "{mode:?} does not fit");
    }
    let small_list = listed(&small, current, Some(&monitor));
    assert!(small_list.contains("1360x768") && !small_list.contains("1280x1024") && !small_list.contains("1440x900"), "{small_list}");
    // A preferred mode too big for the memory is left out, not offered.
    let tiny = Dispi::new(Qemu::new(2), 2 << 20).unwrap();
    assert_eq!(listed(&tiny, None, Some(&monitor)), "640x480 800x600", "1024x768's 3 MiB does not fit in 2");
    // Setting a mode does not need it to be in the list.
    assert!(dispi.set(1280, 720).is_ok());
}

#[test]
fn the_screen_asked_for_again_after_a_wake() {
    // The request is the size as `mode` types it, read back the same.
    for (w, h) in [(1024, 768), (640, 480), (0, 0), (u32::MAX, 7), (10, 4_000_000_000), (u32::MAX, u32::MAX)] {
        let request = size_request(w, h);
        let text = core::str::from_utf8(request.as_bytes()).unwrap();
        assert_eq!(text, format!("{w}x{h}"));
        assert_eq!(parse_size(text), Some((w, h)));
    }
    // QEMU's wake is a reset: a started-again driver finds no mode (a
    // new device's registers, all 0) - and init's request brings the
    // screen back as it was.
    // The reset also clears the attribute index - the display off - and
    // may leave the flip-flop at "data next" (suspend-screen-1: QEMU
    // then drew nothing, a 640x480 placeholder in its screen dump).
    for data_next in [false, true] {
        let mut woken = Qemu::new(16);
        for register in [index::XRES, index::YRES, index::BPP, index::VIRT_WIDTH, index::ENABLE] {
            woken.regs[register] = 0;
        }
        woken.ar_index = 0;
        woken.ar_data_next = data_next;
        let mut dispi = Dispi::new(woken, 16 << 20).unwrap();
        assert_eq!(dispi.current(), None, "after the reset: no mode");
        assert!(!dispi.registers.shows());
        let request = size_request(1024, 768);
        let (w, h) = parse_size(core::str::from_utf8(request.as_bytes()).unwrap()).unwrap();
        let mode = dispi.set(w, h).unwrap();
        assert_eq!(dispi.current(), Some(mode));
        assert_eq!((mode.width, mode.height, mode.pitch), (1024, 768, 4096));
        assert!(dispi.registers.shows(), "set turns the display on (flip-flop at data next: {data_next})");
    }
}

#[test]
fn the_vga_ports_are_where_qemu_puts_them() {
    // vga-pci.c: 0x3c0-0x3df at 0x400-0x41f of BAR 2, below DISPI's 0x500.
    assert_eq!(vga::offset(vga::ATT_W), 0x400);
    assert_eq!(vga::offset(vga::IS1_RC), 0x41a);
    assert!(vga::offset(vga::IS1_RC) < DISPI_OFFSET);
}

/// QEMU's DTA (CTA-861) block, the second 128 of the 384 bytes in BAR 2
/// (k217-modes-1): `edid`'s tests build it from edid-generate.c; these
/// are its bytes. Codes 125, 101, 96, 89, 31 (all at 50 Hz) and 97
/// (3840x2160 at 60), then empty descriptors.
fn qemu_dta() -> [u8; 128] {
    let mut dta = [0u8; 128];
    dta[..11].copy_from_slice(&[0x02, 0x03, 0x0B, 0x00, 0x46, 125, 101, 96, 89, 31, 97]);
    for desc in [11, 29, 47, 65, 83, 101] {
        dta[desc + 3] = 0x10;
    }
    dta[127] = 0u8.wrapping_sub(dta.iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    dta
}

/// What `bochs` reads from BAR 2: the base block, the DTA block, zeros.
fn qemu_384() -> [u8; EDID_SIZE] {
    let mut bytes = [0u8; EDID_SIZE];
    bytes[..128].copy_from_slice(&QEMU_1024X768);
    bytes[128..256].copy_from_slice(&qemu_dta());
    bytes
}

#[test]
fn the_monitors_cta_modes_are_offered_after_its_base_blocks() {
    // k217-modes-1: with 16 MiB, of the DTA block's codes only 2560x1080
    // is new and fits (1920x1080 is offered already; 3840x2160's 33 MB,
    // 4096x2160's and 5120x2160's do not fit).
    let mut dispi = Dispi::new(Qemu::new(16), 16 << 20).unwrap();
    let current = dispi.current();
    let base_only = edid::Monitor::parse(&QEMU_1024X768).unwrap();
    let monitor = edid::Monitor::parse(&qemu_384()).unwrap();
    assert!(monitor.cta.is_some());
    let before = listed(&dispi, current, Some(&base_only));
    assert_eq!(listed(&dispi, current, Some(&monitor)), format!("{before} 2560x1080"));
    // With 64 MiB (`-device VGA,vgamem_mb=64`) every one fits: the 4K
    // ones, in the block's order, after the base block's.
    let big = Dispi::new(Qemu::new(64), 64 << 20).unwrap();
    let list = listed(&big, current, Some(&monitor));
    assert!(list.starts_with(&before), "{list}");
    assert!(list.ends_with(" 1920x1440 5120x2160 4096x2160 3840x2160 2560x1080"), "{list}");
    // The whole list still fits in the 512 bytes `bochs` answers with.
    assert!(list.len() < 512);
    // A monitor whose base block has no preferred timing (QEMU's past
    // 4095 pixels) and whose CTA block has one: that one right after the
    // current.
    let mut bytes = qemu_384();
    bytes[54..72].fill(0);
    bytes[57] = 0x10;
    bytes[127] = 0;
    bytes[127] = 0u8.wrapping_sub(bytes[..128].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    let mut dta = [0u8; 128];
    // CTA-861's own 1080p60 timing, at d = 4.
    dta[..4].copy_from_slice(&[0x02, 0x03, 0x04, 0x00]);
    dta[4..22].copy_from_slice(&[0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C, 0x45, 0x00, 0x40, 0x84, 0x63, 0x00, 0x00, 0x1E]);
    dta[127] = 0u8.wrapping_sub(dta.iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    bytes[128..256].copy_from_slice(&dta);
    let monitor = edid::Monitor::parse(&bytes).unwrap();
    assert!(listed(&dispi, current, Some(&monitor)).starts_with("1024x768 1920x1080 640x480"));
    assert!(listed(&dispi, None, Some(&monitor)).starts_with("1920x1080 640x480"));
}
