//! bochs - the driver of QEMU's standard VGA and bochs-display (PCI
//! 1234:1111): it sets the screen's mode (K217's first modesetting
//! driver; the `bochs` crate has the registers).
//!
//! Its modes are set through the common mode-setting layer
//! (`devices::kms`, k217-kms-1): a request is a configuration -
//! `Bochs::screen(w, h)` - checked by the rules every display shares and
//! then by DISPI's, and only then written (the writes are
//! `bochs::Dispi::set`'s, as before).
//!
//! The firmware leaves the device in a mode of its own, and the kernel
//! gives init that framebuffer; the display draws on it. This driver
//! leaves that mode alone until asked for another: `mode 800x600`
//! (user/src/bin/mode.rs) asks on "screen.mode". It then sets the mode,
//! and gives init the new framebuffer - BAR 0, the whole video memory,
//! described for the new size - as the virtio GPU's driver gives its
//! screen; init starts the display and the terminal again on it (their
//! windows are kept: K146).
//!
//! Requests on "screen.mode", each with a channel for the answer:
//!   "WxH"  set that mode: answered "WxH", or "error: ..." (nothing
//!          changed)
//!   ""     the modes it offers: "WxH WxH ...", the current first,
//!          then the monitor's own (its EDID's preferred), the common
//!          ones, the monitor's others (`Dispi::offered`)
//!
//! The monitor's EDID (edid-1): QEMU puts it at the start of BAR 2
//! (`edid=on`, its default). Read once at start; without one that
//! parses - `edid=off`, or bytes that are not an EDID - the modes are
//! the common ones, as before. Its DTA (CTA-861) block, the next 128
//! bytes, adds the modes QEMU names there by number - 3840x2160 and the
//! other wide ones (k217-modes-1) - and is said in its own line. The
//! third block is a DisplayID one for a screen past 4095 pixels a side
//! (`RUN_SCREEN=5120x2880`), the only place its own mode is said
//! (k217-displayid-1).
//!
//! Startup handles, from init:
//!   1  the device's handle (its BARs: 0 the video memory, 2 the
//!      registers)
//!   2  the requests
//!   3  to init: "framebuffer", the description, and the memory

#![no_std]
#![no_main]

use core::fmt::Write;

use abi::FramebufferInfo;
use bochs::{Dispi, Mode, Refused, Registers, DISPI_OFFSET, EDID_OFFSET, EDID_SIZE};
use devices::kms::bochs::Bochs;
use devices::kms::{Kms, NotSet};
use taaj::{println, Handle};

taaj::program!(main);

/// The DISPI registers, in the mapped BAR 2.
struct Mapped(*mut u8);

impl Registers for Mapped {
    fn read(&mut self, index: usize) -> u16 {
        // SAFETY: inside BAR 2 (`start` checked it reaches past the
        // DISPI block), 2-aligned.
        unsafe { self.0.add(DISPI_OFFSET + 2 * index).cast::<u16>().read_volatile() }
    }
    fn write(&mut self, index: usize, value: u16) {
        // SAFETY: as `read`.
        unsafe { self.0.add(DISPI_OFFSET + 2 * index).cast::<u16>().write_volatile(value) }
    }
    fn vga_read(&mut self, port: u16) -> u8 {
        // SAFETY: inside BAR 2 (`start` checked it reaches past the
        // DISPI block at 0x500, beyond the VGA ports at 0x400-0x41f);
        // one byte, as QEMU's region takes them.
        unsafe { self.0.add(bochs::vga::offset(port)).read_volatile() }
    }
    fn vga_write(&mut self, port: u16, value: u8) {
        // SAFETY: as `vga_read`.
        unsafe { self.0.add(bochs::vga::offset(port)).write_volatile(value) }
    }
}

impl Mapped {
    /// The EDID's three blocks (k217-modes-1: the base block and its DTA
    /// block, read by `edid::Monitor`), a byte at a time as QEMU's region
    /// serves them (edid-region.c: one-byte accesses; a wider read is
    /// split).
    fn edid(&self) -> [u8; EDID_SIZE] {
        let mut block = [0u8; EDID_SIZE];
        for (i, byte) in block.iter_mut().enumerate() {
            // SAFETY: inside BAR 2 (`start` checked it reaches past the
            // DISPI block at 0x500, beyond these 384 bytes).
            *byte = unsafe { self.0.add(EDID_OFFSET + i).read_volatile() };
        }
        block
    }
}

fn start(device: Handle) -> Result<(Dispi<Mapped>, Handle), &'static str> {
    let (registers, bar2) = taaj::device::bar(device, 2).map_err(|_| "it has no register BAR (2)")?;
    if bar2.io || bar2.size < (DISPI_OFFSET + 0x20) as u64 {
        return Err("its BAR 2 is not the DISPI registers' page");
    }
    let (memory, bar0) = taaj::device::bar(device, 0).map_err(|_| "it has no video memory BAR (0)")?;
    if bar0.io {
        return Err("its BAR 0 is not memory");
    }
    let base = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let dispi = Dispi::new(Mapped(base), bar0.size).map_err(|_| "its registers do not answer as DISPI's")?;
    Ok((dispi, memory))
}

fn describe(mode: Mode) -> FramebufferInfo {
    FramebufferInfo { width: mode.width, height: mode.height, pitch: mode.pitch, bpp: 32, red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 }
}

/// A size asked for, set through the common layer: the mode now, or why
/// not (in `mode`'s words: DISPI's own reasons are the bochs crate's).
fn set(kms: &mut Kms<Bochs<Mapped>>, asked: &str) -> Result<Mode, &'static str> {
    let (width, height) = bochs::parse_size(asked).ok_or(Refused::BadSize.why())?;
    match kms.apply(Bochs::<Mapped>::screen(width, height)) {
        Ok(()) => Ok(Mode { width, height, pitch: width * 4 }),
        Err(NotSet::Refused(refused)) => Err(refused.why()),
        Err(NotSet::Failed { why, restored }) => {
            if !restored {
                println!("[bochs] {asked}: {} - and the old mode could not be set again", why.0);
            }
            Err(why.0)
        }
    }
}

fn main() -> i64 {
    let (Some(device), Some(requests), Some(to_init)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[bochs] started without its handles");
        return 1;
    };
    let (mut dispi, memory) = match start(device) {
        Ok(started) => started,
        Err(why) => {
            println!("[bochs] {why}");
            return 2;
        }
    };
    let mut current = dispi.current();
    match current {
        Some(mode) => println!("[bochs] QEMU's VGA, {} MiB: the firmware's {}x{} kept until another is asked", dispi.memory >> 20, mode.width, mode.height),
        None => println!("[bochs] QEMU's VGA, {} MiB: no mode set by the firmware", dispi.memory >> 20),
    }
    // Read before any mode is set: the block does not change with it.
    let monitor = edid::Monitor::parse(&dispi.registers.edid());
    let mut device = Bochs::new(dispi);
    let now = device.now();
    let mut kms = Kms::new(device, now);
    match &monitor {
        // The words are the edid crate's (`summary`), the same as gpu's.
        Ok(found) => {
            println!("[bochs] the monitor: {}", found.edid.summary());
            // Its size is not told to the display (k234-k232-rest-1,
            // K232): this device is only ever an emulator's (QEMU's,
            // Bochs's, VirtualBox's 1234:1111), whose EDID is made up -
            // QEMU's from the mode at 100 dpi, whatever the host's
            // monitor - so a dpi from it would say nothing of the screen
            // it is shown on. The display keeps the size rule for it
            // (`gui::screen::Physical::Unknown`), as for ramfb, which has
            // no EDID at all.
            match found.edid.size_mm() {
                Some((w, h)) => println!("[bochs] its size, {w}x{h} mm, is an emulator's: the display keeps the size rule"),
                None => println!("[bochs] it gives no size: the display keeps the size rule"),
            }
            if let Some(cta) = &found.cta {
                println!("[bochs] its {}", cta.summary());
            }
            if let Some(displayid) = &found.displayid {
                println!("[bochs] its {}", displayid.summary());
            }
        }
        // QEMU with edid=off: nothing answers at BAR 2's start, so no
        // header - the ordinary case of a device without one.
        Err(edid::Error::BadHeader) => println!("[bochs] no EDID: the common modes offered"),
        Err(why) => println!("[bochs] the monitor's EDID is not usable ({why:?}): the common modes offered"),
    }
    let monitor = monitor.ok();
    let mut message = [0u8; 64];
    let mut handles = [0u64; 1];
    loop {
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return 0 };
        let answer = (count == 1).then_some(handles[0]);
        let mut reply = heapless_text();
        let asked = core::str::from_utf8(&message[..n]).unwrap_or("?");
        if asked.trim().is_empty() {
            let mut first = true;
            for mode in kms.backend().dispi.offered(current, monitor.as_ref()).as_slice() {
                // Whole sizes only: one that might not fit (a space and
                // at most 16000x12000: 12 bytes) is left out, never cut.
                if !reply.fits(12) {
                    break;
                }
                let _ = write!(reply, "{}{}x{}", if first { "" } else { " " }, mode.width, mode.height);
                first = false;
            }
            println!("[bochs] asked for the modes: {}", core::str::from_utf8(reply.as_bytes()).unwrap_or("?"));
        } else {
            match set(&mut kms, asked) {
                Ok(mode) => {
                    current = Some(mode);
                    // The new screen, to init: the whole video memory,
                    // which every mode fits in.
                    let mut told = [0u8; 11 + FramebufferInfo::SIZE];
                    told[..11].copy_from_slice(b"framebuffer");
                    told[11..].copy_from_slice(&describe(mode).to_bytes());
                    let rights = abi::rights::READ | abi::rights::WRITE | abi::rights::DUPLICATE | abi::rights::TRANSFER;
                    let given = taaj::duplicate(memory, rights).ok().is_some_and(|copy| {
                        let sent = taaj::send(to_init, &told, &[copy]).is_ok();
                        if !sent {
                            let _ = taaj::close(copy);
                        }
                        sent
                    });
                    println!("[bochs] the screen is now {}x{}", mode.width, mode.height);
                    if given {
                        let _ = write!(reply, "{}x{}", mode.width, mode.height);
                    } else {
                        let _ = write!(reply, "error: set, but init would not take the new screen");
                    }
                }
                Err(why) => {
                    let _ = write!(reply, "error: {asked}: {why}");
                    println!("[bochs] asked for {asked}: refused - {why}");
                }
            }
        }
        if let Some(answer) = answer {
            let _ = taaj::send(answer, reply.as_bytes(), &[]);
            let _ = taaj::close(answer);
        }
    }
}

/// A short text, without the heap. (512: the list with the monitor's
/// modes is about 210 bytes; `mode` reads up to the same.)
struct Text {
    bytes: [u8; 512],
    length: usize,
}

fn heapless_text() -> Text {
    Text { bytes: [0; 512], length: 0 }
}

impl Text {
    fn fits(&self, more: usize) -> bool {
        self.length + more <= self.bytes.len()
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

impl Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let room = self.bytes.len() - self.length;
        let take = s.len().min(room);
        self.bytes[self.length..self.length + take].copy_from_slice(&s.as_bytes()[..take]);
        self.length += take;
        Ok(())
    }
}
