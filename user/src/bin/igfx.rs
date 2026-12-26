//! igfx - the driver of Intel's built-in graphics, generations 9 to 12
//! (Skylake to Tiger Lake): mode setting only (k217-kms-1, K217's first
//! real card). The hardware's side - registers, sequences, the VBT, EDID
//! over GMBUS and AUX - is `devices::intel_display`, host-tested there on
//! a simulated display engine; this program maps the device and serves
//! requests, as `bochs` does for QEMU's VGA.
//!
//! **Not yet run on a real PC** (QEMU has no Intel display engine): the
//! hand test is in docs/milestones/real-pc-list.md. So, at start, it
//! writes nothing: it reads the VBT, the monitors' EDIDs and what the
//! firmware set, says them, and keeps the firmware's screen. Only when
//! asked (`mode WxH`, on "screen.mode") does it set a mode, through
//! `devices::kms` - checked first, nothing written if refused:
//! - the mode the firmware set, on its output: the firmware's pipe, port
//!   and clocks are kept, and only the primary plane is pointed at a
//!   framebuffer of ours - the GTT's first pages onto stolen memory, which
//!   the CPU draws on through the aperture (BAR 2). Every generation, and
//!   a laptop's panel;
//! - another mode on an HDMI or DisplayPort monitor: a whole mode set -
//!   on every DDI of generation 9, on the combo PHY ports of generations
//!   11 and 12 (k217-kms-2; `intel_display`'s comment says what is left
//!   as the firmware set it).
//!
//! After an S3 sleep (k217-kms-2) init starts this driver again with the
//! other drivers, and the display engine is dark: the firmware does not
//! start it on a wake. So at start, if the display core is off, it is
//! started (`intel_display::bringup`, generation 9) and a laptop panel's
//! VDD put on so its AUX answers - nothing of a screen is there to keep.
//! Then init asks for the mode it had (`ask_screen_back`, "WxH" as `mode`
//! asks) and it is set from nothing: the PLL, the port, the transcoder,
//! the plane - and a laptop's panel powered and its backlight on
//! (`intel_display::panel`), at its own mode.
//! On success init is given the new screen - BAR 2, described for the
//! mode - and starts the display and the terminal again on it, as for
//! bochs. If it fails, or the driver is not there, the firmware's
//! framebuffer (UEFI's GOP) stays the screen: the fallback is to change
//! nothing.
//!
//! What it is given (igfx.service): its device - its BARs, and through
//! abi::device::OPREGION its OpRegion, nothing else of the firmware's. It
//! asks for no bus mastering: the display engine already scans out (the
//! firmware left it so), and the bus-master handle's close at the
//! driver's end would switch it off - the firmware's screen with it.
//!
//! Requests on "screen.mode", each with a channel for the answer:
//!   "WxH"  set that mode: answered "WxH", or "error: ..." (nothing
//!          changed)
//!   ""     the modes it would set: "WxH WxH ...", the screen's own first
//!
//! Startup handles, from init:
//!   1  the device's handle (BAR 0 the registers and the GTT, BAR 2 the
//!      aperture)
//!   2  the requests
//!   3  to init: "framebuffer", the description, and the memory
//! before them, when init found the PCH's ISA bridge, the arguments
//! (abi::startup::ARGUMENTS): `pch=DDDD`, its PCI device id in hex - the
//! PCH numbers the GMBUS pins and has the panel's registers (k217-kms-2's
//! second review: guessed from the graphics' id, Coffee and Comet Lake on
//! a Kaby Point or Comet Point V board were taken for Cannon Point).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::fmt::Write;

use abi::FramebufferInfo;
use devices::intel_display::{self as intel, vbt, IntelDisplay, Memory};
use devices::kms::{Kms, Mode, NotSet};
use taaj::{println, Handle};

taaj::program!(main);

/// BAR 0, mapped: the registers in its first 2 MiB, the GTT from 8 MiB.
struct Mapped(*mut u8);

/// BAR 0's size on generations 9-12: 16 MiB.
const BAR0_MIN: u64 = 16 << 20;

impl intel::Registers for Mapped {
    fn read(&mut self, offset: u32) -> u32 {
        // SAFETY: `offset` is one of intel_display::regs' (below 2 MiB)
        // or a GTT entry's (below 16 MiB): inside BAR 0, which `start`
        // checked is at least BAR0_MIN and mapped whole; 4-aligned.
        unsafe { self.0.add(offset as usize).cast::<u32>().read_volatile() }
    }
    fn write(&mut self, offset: u32, value: u32) {
        // SAFETY: as `read`.
        unsafe { self.0.add(offset as usize).cast::<u32>().write_volatile(value) }
    }
    fn write64(&mut self, offset: u32, value: u64) {
        // SAFETY: as `read`; a GTT entry is 8-aligned. One 64-bit write:
        // the display engine never sees half an entry.
        unsafe { self.0.add(offset as usize).cast::<u64>().write_volatile(value) }
    }
    fn delay_us(&mut self, us: u32) {
        let until = taaj::monotonic_ns() + u64::from(us) * 1000;
        while taaj::monotonic_ns() < until {
            core::hint::spin_loop();
        }
    }
    fn now_us(&mut self) -> u64 {
        taaj::monotonic_ns() / 1000
    }
}

fn config(device: Handle, offset: u64, width: u64) -> u64 {
    taaj::device::config_read(device, offset, width).unwrap_or(0)
}

/// The OpRegion's VBT outputs, if the firmware gave one; why not if not.
fn vbt_outputs(device: Handle) -> Result<Vec<vbt::Output>, &'static str> {
    let region = taaj::device::opregion(device).map_err(|_| "no OpRegion given")?;
    let base = taaj::memory_map(region, false).map_err(|_| "the OpRegion cannot be mapped")?;
    let start = (config(device, 0xFC, 4) & 0xFFF) as usize;
    let mut bytes = alloc::vec![0u8; abi::device::OPREGION_SIZE as usize];
    for (k, byte) in bytes.iter_mut().enumerate() {
        // SAFETY: the mapping covers the whole pages holding OPREGION_SIZE
        // bytes from `start` in its first page (abi::device::OPREGION).
        *byte = unsafe { base.add(start + k).read_volatile() };
    }
    let vbt = vbt::in_opregion(&bytes).ok_or("its OpRegion has no VBT")?;
    vbt::outputs(vbt).map_err(|why| match why {
        vbt::Error::NoVbt | vbt::Error::BadHeader | vbt::Error::NoBdb => "its VBT cannot be read",
        vbt::Error::NoOutputs => "its VBT names no output this driver knows",
    })
}

struct Started {
    kms: Kms<IntelDisplay<Mapped>>,
    aperture: Handle,
}

/// The PCH init named (`pch=DDDD`): None if it named none; Some(id,
/// None) if this driver does not know it.
fn pch_argument() -> Option<(u16, Option<intel::panel::Pch>)> {
    let arguments = taaj::arguments();
    let id = arguments.iter().find_map(|word| u16::from_str_radix(word.strip_prefix("pch=")?, 16).ok())?;
    Some((id, intel::panel::Pch::of_isa_bridge(id)))
}

fn start(device: Handle) -> Result<Started, &'static str> {
    let ids = config(device, 0, 4);
    let (vendor, id) = (ids as u16, (ids >> 16) as u16);
    let generation = intel::generation(vendor, id).ok_or("not a display engine this driver knows")?;
    let (registers, bar0) = taaj::device::bar(device, 0).map_err(|_| "it has no register BAR (0)")?;
    if bar0.io || bar0.size < BAR0_MIN {
        return Err("its BAR 0 is not the registers and the GTT");
    }
    let (aperture, bar2) = taaj::device::bar(device, 2).map_err(|_| "it has no aperture (BAR 2)")?;
    let base = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let (bdsm, wide) = intel::bdsm_offset(generation);
    let mut stolen_base = config(device, bdsm, 4);
    if wide {
        stolen_base |= config(device, bdsm + 4, 4) << 32;
    }
    let memory = Memory { stolen_base: stolen_base & !0xF_FFFF, stolen_size: intel::stolen_size(config(device, 0x50, 2) as u16), aperture: bar2.size };
    println!(
        "[igfx] {vendor:04x}:{id:04x}, generation {}: stolen memory {} MiB at {:#x}, aperture {} MiB{}",
        generation.number(),
        memory.stolen_size >> 20,
        memory.stolen_base,
        memory.aperture >> 20,
        if generation == intel::Generation::Nine { "" } else { " - whole modes on its combo PHY ports only" }
    );
    let mut r = Mapped(base);
    // After an S3 sleep the core is off (k217-kms-2): started, or this
    // driver cannot show anything - its AUX and GMBUS are in its power.
    // Generations 11-12 (their start not written) go on as before: the
    // firmware's state kept, a mode set refused while the core is off.
    match intel::bringup::ensure_core(&mut r, generation).map_err(|why| why.0)? {
        intel::bringup::Core::Up => {}
        intel::bringup::Core::Started(khz) => println!("[igfx] the display core was off (after a sleep): started, its core clock {} MHz", khz / 1000),
        intel::bringup::Core::NotStarted(why) => println!("[igfx] the display core is off: {why} - the firmware's state is kept"),
    }
    let from_vbt = match vbt_outputs(device) {
        Ok(outputs) => Some(outputs),
        Err(why) => {
            println!("[igfx] {why}: every port tried");
            None
        }
    };
    // A laptop's panel left dark (after a sleep) answers on AUX only with
    // its VDD on: put on for the probe, let go if no panel is found. A lit
    // panel is left as it is (`vdd_on` writes nothing then).
    let panel_named = from_vbt.as_ref().map_or(true, |outputs| outputs.iter().any(|o| o.internal || o.port == 0));
    let vdd = generation == intel::Generation::Nine && panel_named && intel::panel::vdd_on(&mut r);
    // The PCH: its ISA bridge's id from init, else guessed from ours.
    let guess = intel::panel::Pch::of(id);
    let pch = match pch_argument() {
        Some((_, Some(pch))) => pch,
        Some((pch_id, None)) => {
            if generation == intel::Generation::Nine {
                println!("[igfx] the PCH not recognised (id {pch_id:04x}), guessing {guess:?} from the graphics' id");
            }
            guess
        }
        None => {
            if generation == intel::Generation::Nine {
                println!("[igfx] the PCH not told, guessing {guess:?} from the graphics' id");
            }
            guess
        }
    };
    let outputs = intel::probe(&mut r, generation, pch, from_vbt.as_deref());
    let panel_found = outputs.iter().any(|o| o.kind == devices::kms::ConnectorKind::Edp);
    if vdd && !panel_found {
        intel::panel::vdd_off(&mut r);
    }
    for output in &outputs {
        let name = output.name();
        let name = core::str::from_utf8(&name).unwrap_or("?").trim_end();
        match &output.monitor {
            Some(monitor) => println!("[igfx] {name}: {}", monitor.edid.summary()),
            None => println!("[igfx] {name}: a monitor that gave no EDID"),
        }
    }
    if outputs.is_empty() {
        println!("[igfx] no monitor answered: the firmware's screen is kept");
    }
    let mut display = IntelDisplay::new(r, generation, outputs, memory);
    // Generation 9's drive tables and panel registers by part and PCH.
    display.part = intel::buf_trans::Part::of(id);
    display.pch = pch;
    // A panel's forced VDD: let go if no mode comes to light it.
    if vdd && panel_found {
        display.vdd_forced();
    }
    for (pipe, crtc) in display.shown().active() {
        if let (Some(mode), Some(connector)) = (crtc.mode, crtc.connector) {
            let name = display.outputs[connector].name();
            let name = core::str::from_utf8(&name).unwrap_or("?").trim_end();
            println!("[igfx] the firmware's {}x{} on {name}, pipe {}: kept until another is asked", mode.width, mode.height, (b'A' + pipe as u8) as char);
        }
    }
    let now = display.shown().clone();
    Ok(Started { kms: Kms::new(display, now), aperture })
}

/// The modes that would be set, each size once: the screen's own output
/// first, then the others; each output's modes in its monitor's order.
fn offered(kms: &Kms<IntelDisplay<Mapped>>) -> Vec<(usize, Mode)> {
    let display = kms.backend();
    let pipe = display.pipe_for_new_screen();
    let now = display.shown().crtcs.get(pipe).and_then(|c| c.connector);
    let mut connectors: Vec<usize> = (0..display.outputs.len()).collect();
    connectors.sort_by_key(|&c| Some(c) != now);
    let mut list: Vec<(usize, Mode)> = Vec::new();
    for connector in connectors {
        for mode in &kms.resources().connectors[connector].modes {
            let known = list.iter().any(|(_, m)| (m.width, m.height) == (mode.width, mode.height));
            if !known && kms.check(&display.screen(pipe, connector, *mode)).is_ok() {
                list.push((connector, *mode));
            }
        }
    }
    list
}

/// Sets "WxH": the first offered mode of that size. The framebuffer's
/// description, or why not.
fn set(kms: &mut Kms<IntelDisplay<Mapped>>, asked: &str) -> Result<FramebufferInfo, &'static str> {
    let (width, height) = bochs::parse_size(asked).ok_or("not a size: WxH")?;
    let pipe = kms.backend().pipe_for_new_screen();
    let Some(&(connector, mode)) = offered(kms).iter().find(|(_, m)| (m.width, m.height) == (width, height)) else {
        // Say why the monitors' own mode of that size, if any, is refused.
        let display = kms.backend();
        let why = (0..display.outputs.len())
            .flat_map(|c| kms.resources().connectors[c].modes.iter().map(move |m| (c, *m)))
            .find(|(_, m)| (m.width, m.height) == (width, height))
            .and_then(|(c, m)| kms.check(&display.screen(pipe, c, m)).err())
            .map_or("not a mode a monitor here offers", |refused| refused.why());
        return Err(why);
    };
    let state = kms.backend().screen(pipe, connector, mode);
    let fb = IntelDisplay::<Mapped>::framebuffer_for(&mode);
    match kms.apply(state) {
        Ok(()) => Ok(FramebufferInfo { width: fb.width, height: fb.height, pitch: fb.pitch, bpp: 32, red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 }),
        Err(NotSet::Refused(refused)) => Err(refused.why()),
        Err(NotSet::Failed { why, restored }) => {
            println!("[igfx] {asked}: {}{}", why.0, if restored { " - the old mode set again" } else { " - and the old mode could not be set again" });
            Err(why.0)
        }
    }
}

fn main() -> i64 {
    // The arguments' channel, when init gives one, comes first.
    let first = u64::from(taaj::arguments_channel().is_some());
    let (Some(device), Some(requests), Some(to_init)) = (taaj::startup_handle(first), taaj::startup_handle(first + 1), taaj::startup_handle(first + 2)) else {
        println!("[igfx] started without its handles");
        return 1;
    };
    let Started { mut kms, aperture } = match start(device) {
        Ok(started) => started,
        Err(why) => {
            println!("[igfx] {why} - the firmware's screen is kept");
            return 2;
        }
    };
    let mut message = [0u8; 64];
    let mut handles = [0u64; 1];
    loop {
        // A dark panel's forced VDD (after a sleep): its deadline waited
        // for alongside the requests, then let go.
        if let Some(deadline) = kms.backend().vdd_deadline() {
            let left_us = deadline.saturating_sub(taaj::monotonic_ns() / 1000);
            let ticks = taaj::ticks() + left_us.saturating_mul(abi::TICKS_PER_SECOND) / 1_000_000 + 1;
            if matches!(taaj::object_wait_until(&[requests], ticks), Ok(None)) {
                if kms.backend_mut().release_idle_vdd() {
                    println!("[igfx] no mode asked for the panel: its VDD let go");
                }
                continue;
            }
        }
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return 0 };
        let answer = (count == 1).then_some(handles[0]);
        let mut reply = Text::new();
        let asked = core::str::from_utf8(&message[..n]).unwrap_or("?").trim();
        if asked.is_empty() {
            let mut first = true;
            for (_, mode) in offered(&kms) {
                if !reply.fits(12) {
                    break;
                }
                let _ = write!(reply, "{}{}x{}", if first { "" } else { " " }, mode.width, mode.height);
                first = false;
            }
            println!("[igfx] asked for the modes: {}", core::str::from_utf8(reply.as_bytes()).unwrap_or("?"));
        } else {
            match set(&mut kms, asked) {
                Ok(fb) => {
                    // The new screen, to init: the aperture, whose start
                    // the GTT now maps onto the framebuffer.
                    let mut told = [0u8; 11 + FramebufferInfo::SIZE];
                    told[..11].copy_from_slice(b"framebuffer");
                    told[11..].copy_from_slice(&fb.to_bytes());
                    let rights = abi::rights::READ | abi::rights::WRITE | abi::rights::DUPLICATE | abi::rights::TRANSFER;
                    let given = taaj::duplicate(aperture, rights).ok().is_some_and(|copy| {
                        let sent = taaj::send(to_init, &told, &[copy]).is_ok();
                        if !sent {
                            let _ = taaj::close(copy);
                        }
                        sent
                    });
                    println!("[igfx] the screen is now {}x{}", fb.width, fb.height);
                    if given {
                        let _ = write!(reply, "{}x{}", fb.width, fb.height);
                    } else {
                        let _ = write!(reply, "error: set, but init would not take the new screen");
                    }
                }
                Err(why) => {
                    let _ = write!(reply, "error: {asked}: {why}");
                    println!("[igfx] asked for {asked}: refused - {why}");
                }
            }
        }
        if let Some(answer) = answer {
            let _ = taaj::send(answer, reply.as_bytes(), &[]);
            let _ = taaj::close(answer);
        }
    }
}

/// A short text, without the heap (as bochs's).
struct Text {
    bytes: [u8; 512],
    length: usize,
}

impl Text {
    fn new() -> Text {
        Text { bytes: [0; 512], length: 0 }
    }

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
