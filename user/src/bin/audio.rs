//! The sound card's driver (TheTaaJ K47): an Intel HD Audio controller
//! (PCI class 04, subclass 03) and its codec - what a PC has, and what
//! QEMU's `-device intel-hda -device hda-output` is.
//!
//! It records too (K48), when a codec has a way in (an ADC with a
//! microphone or line-in pin before it: QEMU's `hda-micro` or
//! `hda-duplex`): the DMA memory's second half is the input ring.
//!
//! Startup handles: 0, the device; 1, its DMA memory; 2, its
//! description (one message from init); 3, the requests (abi::audio),
//! which programs reach by the name "audio".
//!
//! Everything that is not a system call is the `hda` crate's, tested on
//! the host. This program maps the registers, gives the crate a `Bus`
//! over them, and serves the requests. It polls: the stream needs a
//! look about once a tick (10 ms) while it runs - the ring is a third
//! of a second long - and none when it does not.

#![no_std]
#![no_main]

use abi::{audio, PciDeviceInfo};
use hda::{Bus, Dma, Player, PAGE, RING};
use taaj::{println, Error, Handle};

taaj::program!(main);

struct Registers {
    base: *mut u8,
    size: usize,
}

impl Registers {
    fn at<T>(&self, register: usize) -> *mut T {
        assert!(register + core::mem::size_of::<T>() <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: inside the mapped registers (checked above).
        unsafe { self.base.add(register).cast::<T>() }
    }
}

// Each access: the address is inside the registers' mapping (`at`
// checks), and aligned to the register's size, as HD Audio's registers
// all are.
impl Bus for Registers {
    fn read8(&mut self, register: usize) -> u8 {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        unsafe { self.at::<u8>(register).read_volatile() }
    }
    fn read16(&mut self, register: usize) -> u16 {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        u16::from_le(unsafe { self.at::<u16>(register).read_volatile() })
    }
    fn read32(&mut self, register: usize) -> u32 {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        u32::from_le(unsafe { self.at::<u32>(register).read_volatile() })
    }
    fn write8(&mut self, register: usize, value: u8) {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        unsafe { self.at::<u8>(register).write_volatile(value) }
    }
    fn write16(&mut self, register: usize, value: u16) {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        unsafe { self.at::<u16>(register).write_volatile(value.to_le()) }
    }
    fn write32(&mut self, register: usize, value: u32) {
        // SAFETY: inside the registers' mapping (`at` checks), aligned to the register's size.
        unsafe { self.at::<u32>(register).write_volatile(value.to_le()) }
    }
    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
    fn pause(&mut self) {
        taaj::sleep(1);
    }
}

/// How long a DRAIN may wait for the ring to be played, in ticks: the
/// longest ring (32 pages) at the slowest rate is under 8 s.
const DRAIN_WAIT: u64 = 1000;

/// After the controller has read the last byte, the codec still has
/// some of it to play: stopping then cuts it off. QEMU's `hda-output`
/// keeps 8 KiB (its stream's buffer), which is 186 ms at 22.05 kHz
/// mono - `audio64-test` heard the last 100 ms of a file go missing. A
/// real codec's FIFO is far smaller. So a drain plays this much more
/// silence before it stops.
const CODEC_BUFFER: u64 = 8192;

/// How long the card may sit idle - not playing, not recording, no
/// request - before it is put in D3hot (K83, devpower-1): 5 s. Its next
/// request wakes it (D0, which resets it) and sets it up again.
const IDLE_TICKS: u64 = 500;

/// The registers and the DMA memory, mapped once: (registers, memory).
fn map(info: &PciDeviceInfo, registers: Handle, dma: Handle) -> Result<(*mut u8, *mut u8), i64> {
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !info.registers_in_memory() || !fits || size < hda::reg::STREAMS + 2 * hda::reg::STREAM_SIZE {
        println!("[audio] no usable device description");
        return Err(2);
    }
    let (Ok(page), Ok(memory)) = (taaj::memory_map(registers, true), taaj::memory_map(dma, true)) else {
        println!("[audio] cannot map the registers or the DMA memory");
        return Err(4);
    };
    // SAFETY: the registers' page is mapped, and `offset + size` fits in
    // it (checked above).
    Ok((unsafe { page.add(offset) }, memory))
}

/// The controller reset and its codec found: at start, and after each
/// wake from D3hot (which reset it).
fn start(info: &PciDeviceInfo, (base, memory): (*mut u8, *mut u8)) -> Result<Player<Registers>, i64> {
    let size = info.registers_size as usize;
    // SAFETY: the DMA memory is this driver's alone, mapped, at the
    // physical address init asked for and told us.
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    // The first half for playing (its BDL and a 64 KiB ring), the rest
    // for recording; memory for one ring only (an old device table) is
    // all the output's.
    let ring = RING + 16 * PAGE;
    let (output, input) = if info.dma_size as usize >= 2 * ring { let (a, b) = dma.split(ring / PAGE); (a, Some(b)) } else { (dma, None) };
    let player = Player::with_input(Registers { base, size }, output, input).map_err(|why| {
        println!("[audio] the controller would not start: {why:?}");
        5
    })?;
    Ok(player)
}

fn describe(player: &Player<Registers>, text: &mut [u8]) -> usize {
    let (major, minor) = player.controller.version;
    let path = &player.path;
    let mut writer = taaj::Buffer::<159>::new();
    let _ = core::fmt::write(
        &mut writer,
        format_args!(
            "Intel HD Audio {major}.{minor}: codec {}, DAC {} to pin {}, a ring of {} KiB",
            path.codec,
            path.dac,
            path.pin,
            player.ring().size / 1024
        ),
    );
    // The way in, if there is one (K48).
    if let Some(recorder) = &player.recorder {
        let way = &recorder.path;
        let _ = core::fmt::write(&mut writer, format_args!("; in: codec {}, pin {} to ADC {}", way.codec, way.pin, way.adc));
    }
    let bytes = writer.as_bytes();
    let n = bytes.len().min(text.len());
    text[..n].copy_from_slice(&bytes[..n]);
    n
}

fn main() -> i64 {
    let (Some(device), Some(dma), Some(described), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[audio] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let length = taaj::receive(described, &mut message, &mut []).map_or(0, |(n, _)| n);
    let Some(mut info) = PciDeviceInfo::from_bytes(&message[..length]) else {
        println!("[audio] no usable device description");
        return 2;
    };
    // Polled: no interrupt asked for.
    let registers = match taaj::device::claim_pci(device, &mut info, 0, &[], "audio") {
        Ok((registers, _)) => registers,
        Err(error) => {
            println!("[audio] the controller's registers: {error:?}");
            return 2;
        }
    };
    let mapped = match map(&info, registers, dma) {
        Ok(mapped) => mapped,
        Err(code) => return code,
    };
    let mut player = match start(&info, mapped) {
        Ok(player) => player,
        Err(code) => return code,
    };
    // Idle power (K83): asleep in D3hot, and when it last did anything;
    // false once the device says it has no power management.
    let mut asleep = false;
    let mut can_sleep = true;
    let mut last_used = taaj::ticks();
    let mut text = [0u8; 159];
    let n = describe(&player, &mut text);
    println!("[audio] {}", core::str::from_utf8(&text[..n]).unwrap_or("?"));
    let mut started = false;
    // Bytes a second of what is playing (for the drain's tail).
    let mut per_second: u64 = 0;
    let mut played_total: u64 = 0;
    loop {
        // While the stream runs it is looked at every tick; otherwise the
        // driver sleeps until it is asked something.
        // (And while it records: a look a tick keeps count of the input
        // ring, so that what is not taken in time is counted lost.)
        let busy = player.running() || player.recording() || started;
        let deadline = if busy {
            taaj::ticks() + 1
        } else if can_sleep && !asleep {
            last_used + IDLE_TICKS
        } else {
            u64::MAX
        };
        match taaj::object_wait_until(&[requests], deadline) {
            Ok(None) if busy => {
                let _ = player.poll();
                let _ = player.record_poll();
                last_used = taaj::ticks();
                continue;
            }
            // Idle long enough: the card to D3hot.
            Ok(None) => {
                match taaj::device::power(device, abi::device::D3HOT) {
                    Ok(_) => {
                        asleep = true;
                        println!("[audio] idle for {} s: the card is in D3hot", IDLE_TICKS / 100);
                    }
                    Err(error) => {
                        can_sleep = false;
                        println!("[audio] idle, and the card has no power state to go to ({error:?}): it stays on");
                    }
                }
                continue;
            }
            Ok(Some(_)) => {}
            Err(_) => return 0,
        }
        last_used = taaj::ticks();
        // A request: an asleep card woken first (D0 resets it), and set
        // up again as at start.
        if asleep {
            asleep = false;
            let woken = taaj::device::power(device, abi::device::D0).ok().and_then(|_| start(&info, mapped).ok());
            match woken {
                Some(again) => {
                    player = again;
                    println!("[audio] asked something: the card is in D0 again, set up anew");
                }
                None => {
                    println!("[audio] the card did not come back from D3hot");
                    return 6;
                }
            }
        }
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = match taaj::receive(requests, &mut message, &mut handles) {
            Ok(got) => got,
            Err(Error::PeerClosed) => return 0,
            Err(_) => continue,
        };
        for &extra in handles.iter().take(count).skip(1) {
            let _ = taaj::close(extra);
        }
        let request = &message[..n];
        let mut reply = [0u8; abi::MESSAGE_MAX as usize];
        let mut reply_length = 1;
        reply[0] = match request.split_first() {
            Some((&audio::INFO, [])) => {
                reply_length += describe(&player, &mut reply[1..160]);
                audio::OK
            }
            Some((&audio::START, &[a, b, c, d, channels])) => {
                let rate = u32::from_le_bytes([a, b, c, d]);
                match hda::format(rate, channels) {
                    None => audio::UNSUPPORTED,
                    Some(format) => match player.start(format) {
                        Ok(()) => {
                            started = true;
                            per_second = u64::from(rate) * u64::from(channels) * 2;
                            println!("[audio] playing: {rate} Hz, {channels} channel(s)");
                            audio::OK
                        }
                        Err(_) => audio::DEVICE,
                    },
                }
            }
            Some((&audio::SAMPLES, samples)) if started => {
                // Fed as room comes: a tick at a time, the stream kept
                // going meanwhile.
                let mut done = 0;
                let mut failed = false;
                while done < samples.len() {
                    done += player.feed(&samples[done..]);
                    if player.poll().is_err() {
                        failed = true;
                        break;
                    }
                    if done < samples.len() {
                        taaj::sleep(1);
                    }
                }
                played_total += done as u64;
                if failed { audio::DEVICE } else { audio::OK }
            }
            Some((&audio::DRAIN, [])) if started => {
                // No more is coming: a sound shorter than the start's
                // threshold (hda::START_TICKS) starts now.
                player.begin();
                let deadline = taaj::ticks() + DRAIN_WAIT;
                while player.pending() > 0 && taaj::ticks() < deadline && player.poll().is_ok() {
                    taaj::sleep(1);
                }
                let drained = player.pending() == 0;
                if drained {
                    // The codec's buffer played out, on silence: its
                    // length in ticks, rounded up, and one more.
                    let tail = (CODEC_BUFFER * 100).div_ceil(per_second.max(1)) + 1;
                    let until = taaj::ticks() + tail;
                    while taaj::ticks() < until && player.poll().is_ok() {
                        taaj::sleep(1);
                    }
                }
                let _ = player.stop();
                started = false;
                println!("[audio] played {played_total} bytes{}", if drained { "" } else { " (not all of them: the card stopped)" });
                played_total = 0;
                if drained { audio::OK } else { audio::DEVICE }
            }
            Some((&audio::SAMPLES | &audio::DRAIN, _)) => audio::NOT_STARTED,
            Some((&audio::RECORD, &[a, b, c, d, channels])) => {
                let rate = u32::from_le_bytes([a, b, c, d]);
                match hda::format(rate, channels) {
                    None => audio::UNSUPPORTED,
                    Some(_) if player.recorder.is_none() => audio::NO_INPUT,
                    Some(format) => match player.record(format) {
                        Ok(()) => {
                            println!("[audio] recording: {rate} Hz, {channels} channel(s)");
                            audio::OK
                        }
                        Err(_) => audio::DEVICE,
                    },
                }
            }
            Some((&audio::TAKE, [])) if player.recording() => {
                let room = abi::MESSAGE_MAX as usize - 1;
                match player.take(&mut reply[1..=room]) {
                    Ok(n) => {
                        reply_length += n;
                        audio::OK
                    }
                    Err(_) => audio::DEVICE,
                }
            }
            Some((&audio::TAKE, [])) => audio::NO_INPUT,
            Some((&audio::RECORD_STOP, [])) => match player.record_stop() {
                Ok((recorded, lost)) => {
                    if player.recorder.is_some() && recorded > 0 {
                        println!("[audio] recorded {recorded} bytes, {lost} lost");
                    }
                    reply[1..9].copy_from_slice(&recorded.to_le_bytes());
                    reply[9..17].copy_from_slice(&lost.to_le_bytes());
                    reply_length += 16;
                    audio::OK
                }
                Err(_) => audio::DEVICE,
            },
            Some((&audio::STOP, [])) => {
                let _ = player.stop();
                started = false;
                audio::OK
            }
            _ => audio::BAD_REQUEST,
        };
        if count >= 1 {
            let _ = taaj::send(handles[0], &reply[..reply_length], &[]);
            let _ = taaj::close(handles[0]);
        }
    }
}
