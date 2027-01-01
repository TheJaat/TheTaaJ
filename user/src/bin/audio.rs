//! The sound card's driver (TheTaaJ K47): an Intel HD Audio controller
//! (PCI class 04, subclass 03) and its codec - what a PC has, and what
//! QEMU's `-device intel-hda -device hda-output` is.
//!
//! It records too (K48), when a codec has a way in (an ADC with a
//! microphone or line-in pin before it: QEMU's `hda-micro` or
//! `hda-duplex`): the DMA memory's second half is the input ring. A
//! RECORD with the flag RECORD_ECHO (K242, k242-voice-1) has the echo
//! of what is playing taken out of what TAKE answers (`hda::echo`).
//!
//! Startup handles: 0, the device; 1, its DMA memory; 2, its
//! description (one message from init); 3, the requests (abi::audio),
//! which programs reach by the name "audio".
//!
//! Everything that is not a system call is the `hda` crate's, tested on
//! the host. This program maps the registers, gives the crate a `Bus`
//! over them, and serves the requests. While the stream runs, the
//! controller interrupts each time it has read a segment of the ring
//! (5.8 ms at 44.1 kHz stereo: K239), and the driver looks then - at
//! where it is, and whether a held SAMPLES now fits. Only `lead` bytes
//! (10 ms at first: k239-lead-1; 20 with sound-3) are kept ahead of it,
//! so that a sound is heard soon after it comes; before K239 the driver
//! looked once a tick and kept 100 ms. The lead grows 10 ms with each
//! underrun and steps back after 5 s of steady sound (hda::RELAX_MS).
//! A controller without MSI is polled, once a tick, as before - its
//! lead grows past a tick after the first underrun. LATENCY says the
//! lead, its longest, the underruns and how far ahead of the card the
//! sound was (`soundlag`).

#![no_std]
#![no_main]

extern crate alloc;

use abi::{audio, PciDeviceInfo};
use hda::{Bus, Dma, Player, PAGE, RING};
use taaj::{println, Error, Handle};

taaj::program!(main);

// RECORD's flag as the protocol says it and as the crate reads it.
const _: () = assert!(hda::echo::ECHO == audio::RECORD_ECHO && hda::echo::FLAGS == audio::RECORD_ECHO);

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

/// What the card is: its codec's vendor:device id, the quirk table's
/// name for it (K241; empty when it has none), the DAC's largest
/// sample (K242), and the machine's subsystem id if the codec says one
/// (k241-codecs-1: what a quirk entry for this machine is keyed by) -
/// in `describe`, so in the boot log and `audio info`.
fn describe(player: &Player<Registers>, codec: (u32, &str, u8, u32), text: &mut [u8]) -> usize {
    let (major, minor) = player.controller.version;
    let path = &player.path;
    let mut writer = taaj::Buffer::<159>::new();
    let _ = core::fmt::write(
        &mut writer,
        format_args!(
            "Intel HD Audio {major}.{minor}: codec {} ({:04x}:{:04x}{}{}{}), DAC {} ({}-bit) to pin {}, a ring of {} KiB",
            path.codec,
            codec.0 >> 16,
            codec.0 & 0xFFFF,
            if codec.1.is_empty() { "" } else { ", " },
            codec.1,
            Subsystem(codec.3),
            path.dac,
            codec.2,
            path.pin,
            player.ring().size / 1024
        ),
    );
    // A surround output's other pins (audio-k239-k242-1): said only
    // when there are some, so a stereo card's line is as it was.
    if !player.surround.is_empty() {
        let _ = core::fmt::write(&mut writer, format_args!(", {} channels: pins", player.layout().channels()));
        for path in &player.surround {
            let _ = core::fmt::write(&mut writer, format_args!(" {} (DAC {})", path.pin, path.dac));
        }
    }
    // A display's sink (K240, audio-rest-1): said only for one.
    if let Some(d) = &player.display {
        let kind = match d.eld.as_ref().map(|e| e.connection) {
            Some(hda::hdmi::Connection::DisplayPort) => "DisplayPort",
            Some(hda::hdmi::Connection::Hdmi) => "HDMI",
            None if d.hdmi => "HDMI",
            None => "DisplayPort",
        };
        let name = d.eld.as_ref().map_or("", |e| e.name());
        let _ = core::fmt::write(&mut writer, format_args!(", to a display ({kind} \"{name}\", {} channels)", player.layout().channels()));
    }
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

/// LATENCY's answer (k239-lead-1): the player's lead, its longest and
/// its underruns, and `ahead` (bytes: least, most, sum, count) - all
/// in microseconds of a stream of `per_second` bytes.
fn latency(player: &Player<Registers>, ahead: (u64, u64, u64, u64), per_second: u64, playing: bool) -> audio::Latency {
    let us = |bytes: u64| u32::try_from(bytes * 1_000_000 / per_second.max(1)).unwrap_or(u32::MAX);
    let (least, most, average) = if ahead.3 > 0 { (us(ahead.0), us(ahead.1), us(ahead.2 / ahead.3)) } else { (0, 0, 0) };
    audio::Latency {
        playing,
        lead: us(u64::from(player.lead())),
        lead_most: us(u64::from(player.lead_most)),
        underruns: player.underruns,
        ahead_least: least,
        ahead_most: most,
        ahead_average: average.clamp(least, most),
        ahead_count: u32::try_from(ahead.3).unwrap_or(u32::MAX),
    }
}

/// ", subsystem ssss:dddd", or nothing for 0 (QEMU's codecs say none).
struct Subsystem(u32);

impl core::fmt::Display for Subsystem {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0 == 0 {
            return Ok(());
        }
        write!(f, ", subsystem {:04x}:{:04x}", self.0 >> 16, self.0 & 0xFFFF)
    }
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
    // Its interrupt (MSI: QEMU's intel-hda has it, as PCs' do) to hear
    // of the ring as it is read; without one, polled once a tick.
    let (registers, interrupt) = match taaj::device::claim_pci(device, &mut info, 0, &[abi::device::MSI], "audio") {
        Ok(got) => got,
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
    if interrupt.is_some() {
        player.controller.interrupts();
    }
    // The clock the player measures the card's read bursts against
    // (audio-k239-k242-1): its lead is at least the longest.
    player.set_clock(taaj::monotonic_ns);
    // Until the controller has read more of the ring (its interrupt) or
    // the next tick, whichever is first: the tick is there for a lost
    // interrupt, and for a controller with none.
    let wait_card = |player: &mut Player<Registers>| {
        match interrupt {
            Some(line) => {
                if let Ok(Some(_)) = taaj::object_wait_until(&[line], taaj::ticks() + 1) {
                    let _ = taaj::interrupt_wait(line); // pending: at once
                }
                let _ = player.controller.acknowledge();
            }
            None => taaj::sleep(1),
        }
    };
    let mut text = [0u8; 159];
    let codec = {
        let path = player.path.clone();
        let (id, subsystem) = player.controller.ids(path.codec).unwrap_or((0, 0));
        let name = player.controller.quirk(path.codec).map_or("", |q| q.name);
        (id, name, player.controller.dac_bits(&path), subsystem)
    };
    let n = describe(&player, codec, &mut text);
    println!("[audio] {}", core::str::from_utf8(&text[..n]).unwrap_or("?"));
    let mut started = false;
    // Bytes a second of what is playing (for the drain's tail).
    let mut per_second: u64 = 0;
    let mut played_total: u64 = 0;
    // How far ahead of the card the sound is as each SAMPLES has been
    // fed (K239): the delay from its last sample's arrival here to the
    // controller reading it. Bytes: the least, the most, the sum, how
    // many.
    let mut ahead = (u64::MAX, 0u64, 0u64, 0u64);
    // The last sound's, for LATENCY once it has ended (k239-lead-1).
    let mut last = audio::Latency::default();
    // A sample's bytes in the card's ring (2, or 4 for 24 and 32 bits),
    // and a surround stream's samples put in the pins' order
    // (audio-k239-k242-1).
    let mut sample_width = 2usize;
    let mut ordered = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    // K242 (k242-voice-1): what is playing's format, and, while a
    // recording asked for it (RECORD_ECHO), the echo canceller - fed
    // every byte written into the output ring, lined up by both rings'
    // positions at each TAKE, run on what TAKE answers.
    let mut play_format: Option<u16> = None;
    let mut echo: Option<hda::echo::EchoLink> = None;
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
        // The card's interrupt too (vsound-2's K239) - not while it is in
        // D3hot, which raises nothing (devices.md I; night-b17's merge).
        let mut watched = [requests, 0];
        let count = match interrupt {
            Some(line) if !asleep => {
                watched[1] = line;
                2
            }
            _ => 1,
        };
        match taaj::object_wait_until(&watched[..count], deadline) {
            Ok(Some(1)) => {
                // The card read a segment: where it is now.
                let _ = taaj::interrupt_wait(watched[1]);
                let _ = player.controller.acknowledge();
                let _ = player.poll();
                last_used = taaj::ticks();
                continue;
            }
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
                    // D0 reset the controller: its interrupts on again,
                    // as at start (devices.md I).
                    if interrupt.is_some() {
                        player.controller.interrupts();
                    }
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
                reply_length += describe(&player, codec, &mut reply[1..160]);
                audio::OK
            }
            Some((&audio::START, start)) if matches!(start.len(), 5 | 6 | 10) => {
                let rate = u32::from_le_bytes([start[0], start[1], start[2], start[3]]);
                let channels = start[4];
                // K242: a sixth byte asks for samples of 24 or 32 bits
                // (either way four bytes, the sample at the top): only
                // if this DAC takes them (its SUPPORTED_PCM, and the
                // quirk table) - else UNSUPPORTED, and the mixer asks
                // for 16.
                let bits = start.get(5).copied().unwrap_or(16);
                // audio-k239-k242-1: and a layout - more than two
                // channels only as the card's pins play them (QEMU's
                // codecs have one pin: UNSUPPORTED, and the mixer asks
                // for two).
                let mask = if start.len() == 10 { u32::from_le_bytes([start[6], start[7], start[8], start[9]]) } else { 0 };
                let layout = hda::mix::Layout::of(channels, mask);
                let path = player.path.clone();
                let most = player.controller.dac_bits(&path);
                let word = match layout {
                    _ if bits > most => None,
                    Some(layout) if channels > 2 && player.plays(layout) => hda::format_channels(rate, channels, bits),
                    Some(layout) if channels <= 2 && layout == hda::mix::Layout::default_for(channels).unwrap_or(layout) => hda::format_bits(rate, channels, bits),
                    _ => None,
                };
                match word {
                    None => audio::UNSUPPORTED,
                    Some(format) => match player.start(format) {
                        Ok(()) => {
                            started = true;
                            play_format = Some(format);
                            if let Some(link) = echo.as_mut() {
                                link.playing(format);
                            }
                            per_second = u64::from(hda::bytes_per_second(format).unwrap_or(0));
                            sample_width = if bits > 16 { 4 } else { 2 };
                            // And what the controller may read ahead of
                            // where it says it is (audio-r4-1): what is fed
                            // closer to it than this is an underrun.
                            // And its segment and lead (audio-k239-k242-1).
                            println!(
                                "[audio] playing: {rate} Hz, {channels} channel(s), {bits}-bit; the card reads up to {} bytes ahead; segments of {} bytes, a lead of {} bytes",
                                player.read_ahead(),
                                player.segment(),
                                player.lead()
                            );
                            audio::OK
                        }
                        Err(_) => audio::DEVICE,
                    },
                }
            }
            Some((&audio::SAMPLES, samples)) if started => {
                // A surround stream's channels in the pins' order
                // (audio-k239-k242-1): WAVE's FL FR FC LFE BL BR [SL SR]
                // is the pins' FL FR BL BR FC LFE [SL SR].
                let samples = if player.channels() > 2 {
                    let ordered = &mut ordered[..samples.len()];
                    ordered.copy_from_slice(samples);
                    hda::to_stream_order(ordered, usize::from(player.channels()), sample_width, &player.stream_order());
                    &*ordered
                } else {
                    samples
                };
                // Fed as room comes within the lead: at each of the
                // card's interrupts, the stream kept going meanwhile.
                // So the answer comes when the card has room for the
                // next piece - what paces the audio service (K239).
                let mut done = 0;
                let mut failed = false;
                while done < samples.len() {
                    let n = player.feed(&samples[done..]);
                    if let Some(link) = echo.as_mut() {
                        // Written contiguously, ending where the ring's
                        // count now is.
                        link.played(player.ring().written - n as u64, &samples[done..done + n]);
                    }
                    done += n;
                    if player.poll().is_err() {
                        failed = true;
                        break;
                    }
                    if done < samples.len() {
                        wait_card(&mut player);
                    }
                }
                played_total += done as u64;
                // And how far ahead of the card the sound now is, in
                // bytes: the audio service's clock (what is being heard).
                let now = player.pending();
                if player.running() {
                    ahead = (ahead.0.min(now), ahead.1.max(now), ahead.2 + now, ahead.3 + 1);
                }
                let pending = u32::try_from(now).unwrap_or(u32::MAX);
                reply[1..5].copy_from_slice(&pending.to_le_bytes());
                // And the underruns since START: the audio service's
                // POSITION (audio-k239-k242-1).
                reply[5..9].copy_from_slice(&player.underruns.to_le_bytes());
                reply_length += 8;
                if failed { audio::DEVICE } else { audio::OK }
            }
            Some((&audio::DRAIN, [])) if started => {
                // No more is coming: a sound shorter than the lead
                // (hda::LEAD_MS) starts now.
                player.begin();
                let deadline = taaj::ticks() + DRAIN_WAIT;
                while player.pending() > 0 && taaj::ticks() < deadline && player.poll().is_ok() {
                    wait_card(&mut player);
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
                let ms = |bytes: u64| bytes * 1000 / per_second.max(1);
                let delay = if ahead.3 > 0 {
                    alloc::format!(
                        "; ahead of the card {} to {} ms, {} on average; lead {} ms, {} underrun(s), at most {} ms; the card reads {}.{} ms at once",
                        ms(ahead.0),
                        ms(ahead.1),
                        ms(ahead.2 / ahead.3),
                        ms(u64::from(player.lead())),
                        player.underruns,
                        ms(u64::from(player.lead_most)),
                        player.burst_ns() / 1_000_000,
                        player.burst_ns() / 100_000 % 10
                    )
                } else {
                    alloc::string::String::new()
                };
                println!("[audio] played {played_total} bytes{}{delay}", if drained { "" } else { " (not all of them: the card stopped)" });
                last = latency(&player, ahead, per_second, false);
                played_total = 0;
                ahead = (u64::MAX, 0, 0, 0);
                if drained { audio::OK } else { audio::DEVICE }
            }
            Some((&audio::SAMPLES | &audio::DRAIN, _)) => audio::NOT_STARTED,
            Some((&audio::RECORD, record)) if hda::echo::record_request(record).is_some() => {
                // sound-7: a sixth byte asks for 24 or 32 bits, as
                // START's does - only if the ADC takes them. K242: a
                // seventh holds flags (a flag not known: BAD_REQUEST).
                let hda::echo::RecordRequest { rate, channels, bits, flags } = hda::echo::record_request(record).expect("checked");
                let most = match &player.recorder {
                    Some(recorder) => {
                        let path = recorder.path.clone();
                        player.controller.adc_bits(&path)
                    }
                    None => 16,
                };
                let word = if bits > most { None } else { hda::format_bits(rate, channels, bits) };
                match word {
                    None => audio::UNSUPPORTED,
                    Some(_) if player.recorder.is_none() => audio::NO_INPUT,
                    Some(format) => match player.record(format) {
                        Ok(()) => {
                            echo = if flags & audio::RECORD_ECHO != 0 { hda::echo::EchoLink::new(format, play_format.filter(|_| started)) } else { None };
                            let cancelled = if echo.is_some() { ", echo cancelled" } else { "" };
                            println!("[audio] recording: {rate} Hz, {channels} channel(s), {bits}-bit{cancelled}");
                            audio::OK
                        }
                        Err(_) => audio::DEVICE,
                    },
                }
            }
            Some((&audio::TAKE, [])) if player.recording() => {
                let room = abi::MESSAGE_MAX as usize - 1;
                if let Some(link) = echo.as_mut() {
                    if let Ok(Some((captured, played))) = player.positions() {
                        link.anchor(captured, played);
                    }
                }
                match player.take(&mut reply[1..=room]) {
                    Ok(n) => {
                        if let Some(link) = echo.as_mut() {
                            // Where these bytes begin in the input's
                            // count (after any the take gave up as lost).
                            let at = player.recorder.as_ref().map_or(0, |r| r.taken()) - n as u64;
                            link.process(at, &mut reply[1..=n]);
                        }
                        reply_length += n;
                        audio::OK
                    }
                    Err(_) => audio::DEVICE,
                }
            }
            Some((&audio::TAKE, [])) => audio::NO_INPUT,
            Some((&audio::RECORD_STOP, [])) => match player.record_stop() {
                Ok((recorded, lost)) => {
                    echo = None;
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
                if started {
                    last = latency(&player, ahead, per_second, false);
                }
                let _ = player.stop();
                started = false;
                ahead = (u64::MAX, 0, 0, 0);
                audio::OK
            }
            Some((&audio::LATENCY, [])) => {
                let now = if started { latency(&player, ahead, per_second, true) } else { last };
                reply[1..=audio::Latency::BYTES].copy_from_slice(&now.encode());
                reply_length += audio::Latency::BYTES;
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
