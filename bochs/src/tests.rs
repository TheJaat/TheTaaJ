use super::*;

/// The registers as QEMU keeps them: what is written is read back,
/// except the ID (fixed) and the memory size (fixed); a mode wider than
/// the virtual width QEMU would widen it to, so the read-back checks
/// that the driver wrote it.
struct Qemu {
    regs: [u16; 16],
    writes: Vec<(usize, u16)>,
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
        Qemu { regs, writes: Vec::new() }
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
    }
    let mut deaf = Dispi::new(Deaf(Qemu::new(16)), 16 << 20).unwrap();
    assert_eq!(deaf.set(800, 600), Err(Refused::NotTaken(Mode { width: 800, height: 600, pitch: 3200 })));
    assert_eq!(parse_size("800x600"), Some((800, 600)));
    assert_eq!(parse_size(" 1024X768 "), Some((1024, 768)));
    assert_eq!(parse_size("big"), None);
}
