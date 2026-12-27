//! usbaudio - the class driver for USB speakers (TheTaaJ K240).
//!
//! `usb`, the bus driver, enumerates what is plugged in; a speaker (USB
//! Audio Class 1: an AudioStreaming setting that plays PCM) it sets up -
//! its streaming setting chosen, its rate set, its isochronous endpoint
//! configured - and hands here (`usb::class`), with the sound buffer: DMA
//! memory of this program's, init's, which the controller reads the
//! packets from.
//!
//! This program is a sound card's driver to the audio service (`mixer`):
//! it answers the same requests on the same protocol as `audio`, the HD
//! Audio driver (abi::audio: START, SAMPLES, DRAIN, STOP, INFO). What the
//! mixer sends (its 44.1 kHz stereo) is made the speaker's rate (48 kHz
//! for QEMU's `usb-audio`: `hda::mix::Resampler::between`) and format
//! (its channels, its bytes per sample), and cut into batches of packets
//! - a packet an interval (1 ms at full speed), a batch 5 ms - each
//! written to a page of the sound buffer and sent to `usb` as one `Iso`.
//! The bus queues them on the endpoint; the controller sends one packet
//! each interval, by its own clock, and answers when a batch's last has
//! gone. That answer is this program's clock, as the HD Audio card's
//! interrupt is `audio`'s: SAMPLES is answered once what is ahead of the
//! speaker - queued here and in flight - is within the lead, which paces
//! the mixer (K239): 10 ms, 10 more after each underrun, at most 100, a
//! step shorter again after 5 s with none (`usb::audio::Lead`, the HD
//! Audio driver's rule; small-audio-1 - it was 20 ms, growing only).
//!
//! Isochronous packets are never retried: one the controller could not
//! send in its interval is lost, and said so (a missed interval). When
//! nothing is queued the speaker plays silence: an underrun, counted.
//!
//! **Recording** (usb-mic-1): a microphone - alone, or a headset's - is
//! handed over too. RECORD asks `usb` to listen (`Message::Listen`: its
//! streaming setting chosen, its packets asked for, one an interval);
//! the bus says how long each packet was (`Message::Heard`), and the
//! packet is read from its place in the sound buffer's record area
//! (`usb::audio::record_place`), made the rate, channels and sample
//! size RECORD asked for (`hda::mix::Resampler`, `audio::put_recorded`)
//! and kept for TAKE (`audio::Kept`: as the HD Audio driver's ring, the
//! oldest given up if TAKE comes too seldom). A packet not heard (a
//! missed interval, or a `Heard` that never came: the packets are
//! numbered) is a packet's time of silence, so the recording keeps its
//! length; counted, and said at RECORD_STOP. Only host-tested: QEMU's
//! `usb-audio` has no microphone.
//!
//! **The echo taken out** (audio-rest-1): a RECORD with RECORD_ECHO
//! (k242-voice-1's flag, the HD Audio driver's until now) has what the
//! speaker plays taken out of what the microphone records - a headset's
//! own sound leaking into its microphone, or a USB speaker's heard by a
//! USB microphone (one controller's clock times both). `hda::echo`'s
//! canceller, as `audio` uses it: every batch's frames are given to it
//! as they are made, and each `Heard` lines the two up - the recorded
//! count against the frames the bus has answered, which are known only
//! a batch at a time (`EchoLink::anchor_behind`, `ECHO_BEHIND_MS`).
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  the sound card's requests (abi::audio), from the mixer - one
//!      of its cards, "usbaudio" (K240, k240-switch-1: before, only
//!      when there was no HD Audio card); PRESENT says whether a
//!      speaker is plugged in
//!   2  pings from init (abi::PING)

#![no_std]
#![no_main]

extern crate alloc;

use abi::audio;
use alloc::collections::VecDeque;
use hda::mix::{self, Format, Frame, Resampler};
use taaj::{println, Error, Handle};
use usb::audio::{packets_for, record_place, Kept, Lead, Pace, BATCH_PACKETS_MAX, BATCH_SPAN, BUFFER, PLAY, QUEUED_MAX};
use usb::class::{Message, Place, Sound, What, MESSAGE_MAX};

taaj::program!(main);

/// What is kept ahead of the speaker (`usb::audio::Lead`): the HD Audio
/// driver's rule, kept the same (small-audio-1).
const _: () = assert!(
    usb::audio::LEAD_MS == hda::LEAD_MS
        && usb::audio::LEAD_STEP_MS == hda::LEAD_STEP_MS
        && usb::audio::LEAD_MOST_MS == hda::LEAD_MOST_MS
        && usb::audio::RELAX_MS == hda::RELAX_MS
        && usb::audio::START_GRACE_MS == hda::START_GRACE_MS
);
/// A batch: this long, or fewer packets if they are long (a page holds
/// a batch) or more than a batch may have.
const BATCH_MS: u64 = 5;
/// How long the bus may take to answer a batch, in ticks: far more than
/// the 100 ms most that is queued.
const PATIENCE: u64 = 100;
/// How far behind the moment of a `Heard` the speaker's count may be
/// (audio-rest-1): it moves a batch (BATCH_MS) at a time, as the bus
/// answers, and the answer takes some milliseconds to come.
const ECHO_BEHIND_MS: u32 = BATCH_MS as u32 + 5;
/// The echo canceller's flag is the HD Audio driver's (k242-voice-1).
const _: () = assert!(hda::echo::ECHO == audio::RECORD_ECHO && hda::echo::FLAGS == audio::RECORD_ECHO);

/// The speaker handed over.
#[derive(Clone, Copy)]
struct Speaker {
    slot: u8,
    port: u8,
    route: u32,
    vendor: u16,
    product: u16,
    sound: Sound,
}

impl Speaker {
    /// Packets in a batch, and frames in a full one.
    fn batch(&self) -> (usize, usize) {
        let per_packet = self.sound.frames_per_packet().max(1);
        let by_time = (BATCH_MS * 1000 / u64::from(self.sound.interval_us.max(1))).max(1) as usize;
        let by_page = (BATCH_SPAN / (per_packet * self.sound.frame_bytes()).max(1)).max(1);
        let packets = by_time.min(by_page).min(BATCH_PACKETS_MAX);
        (packets, packets * per_packet)
    }
}

/// A microphone handed over (usb-mic-1): `sound.packet` is the bytes
/// asked for in each of its packets, its place's size.
#[derive(Clone, Copy)]
struct Microphone {
    slot: u8,
    port: u8,
    route: u32,
    vendor: u16,
    product: u16,
    sound: Sound,
}

/// A recording (usb-mic-1): RECORD's format, what the microphone's
/// packets are made into it with, and what waits for TAKE.
struct Recording {
    /// RECORD's channels, and bytes a sample (2, or 4 for 24 and 32
    /// bits); its rate is the resampler's.
    channels: u8,
    sample_bytes: usize,
    resampler: Resampler,
    frames: VecDeque<Frame>,
    ring: alloc::vec::Vec<u8>,
    kept: Kept,
    /// The Listen sent and its seq, RECORD's answer held until its Done
    /// (`asked_at`: given up after PATIENCE). Until that Done, `expected`
    /// is None - whether or not RECORD asked for an answer.
    listen: u32,
    held: Option<Handle>,
    asked_at: u64,
    /// The next packet's number; None until the bus said the first.
    expected: Option<u32>,
    /// Packets not heard (missed, or not told of), each a packet's
    /// time of silence.
    missed: u64,
    /// The microphone was unplugged: TAKE gives what is left, then
    /// DEVICE.
    gone: bool,
    /// Bytes made in RECORD's format so far: the echo canceller's
    /// count of what was captured (audio-rest-1).
    made: u64,
}

/// A batch sent and not yet answered.
struct InFlight {
    seq: u32,
    frames: usize,
    packets: usize,
}

/// The stream the mixer started.
struct Stream {
    /// START's rate and channels: what SAMPLES's bytes are.
    rate: u32,
    frame_bytes: usize,
    resampler: Resampler,
    /// Frames at the speaker's rate, not yet sent.
    queue: VecDeque<Frame>,
    /// A SAMPLES's answer, held until what is ahead is within the lead.
    held: Option<Handle>,
    /// A DRAIN's answer, held until everything has gone.
    draining: Option<Handle>,
    /// Bytes given (START's format), for the drain's line.
    given: u64,
    /// How far ahead of the speaker each SAMPLES left the sound (frames
    /// at the speaker's rate): least, most, sum, count - K239's measure.
    ahead: (u64, u64, u64, u64),
    underruns: u32,
    /// The lead (small-audio-1), and the speaker's frames the bus has
    /// answered since START - what it counts its steady time in.
    lead: Lead,
    played: u64,
    /// Batches the bus answered with an error (a packet not sent in
    /// its interval), and the last completion code said.
    missed: u32,
    missed_code: u8,
    /// The first batch has been sent: from then on, nothing in flight
    /// and nothing queued is an underrun.
    flowing: bool,
}

struct Driver {
    link: Handle,
    /// The sound buffer, mapped; its handle.
    buffer: Option<(*mut u8, Handle)>,
    speaker: Option<Speaker>,
    /// The noise that dithers the mixer's 24 bits for a 16-bit speaker
    /// (sound-6; `mix::Dither`), kept from batch to batch.
    dither: mix::Dither,
    stream: Option<Stream>,
    in_flight: VecDeque<InFlight>,
    seq: u32,
    /// The page of the sound buffer the next batch goes in.
    page: usize,
    /// When the bus last answered (or the first batch went), in ticks.
    heard_at: u64,
    /// The last sound's, for LATENCY once it has ended (k239-lead-1).
    last: audio::Latency,
    /// The frames each batch carries (k240-feedback-1): the speaker's
    /// rate, or what its feedback endpoint says it wants.
    pace: Pace,
    /// The feedback's first rate has been said (once a speaker).
    feedback_said: bool,
    /// The microphone handed over, and its recording (usb-mic-1).
    microphone: Option<Microphone>,
    recording: Option<Recording>,
    /// The last recording's bytes and bytes lost, for a RECORD_STOP
    /// after it ended.
    recorded_last: (u64, u64),
    /// The echo canceller, for a recording that asked (RECORD_ECHO,
    /// audio-rest-1), and its count of the speaker's frames: given to
    /// it (batches made), and sent (batches the bus answered), since the
    /// speaker's START.
    echo: Option<hda::echo::EchoLink>,
    echo_made: u64,
    echo_sent: u64,
    /// Frames of the last sound's batches still in flight at a START:
    /// their answers are not the new sound's (audio-rest-1's review).
    echo_stale: u64,
}

/// The speaker's frames as the echo canceller keeps them: stereo,
/// 32-bit (the mixer's 24 bits at the top), at the speaker's rate.
fn echo_format(speaker: &Speaker) -> Option<u16> {
    hda::format_bits(speaker.sound.rate, 2, 32)
}

fn answer(to: Handle, reply: &[u8]) {
    let _ = taaj::send(to, reply, &[]);
    let _ = taaj::close(to);
}

impl Driver {
    fn lead_frames(&self) -> usize {
        self.stream.as_ref().map_or(0, |stream| stream.lead.frames())
    }

    /// LATENCY's answer for the stream now (k239-lead-1), in
    /// microseconds; the last sound's if none is playing.
    fn latency(&self) -> audio::Latency {
        let (Some(speaker), Some(stream)) = (&self.speaker, &self.stream) else { return self.last };
        let rate = u64::from(speaker.sound.rate.max(1));
        let us = |frames: u64| u32::try_from(frames * 1_000_000 / rate).unwrap_or(u32::MAX);
        let a = stream.ahead;
        let (least, most, average) = if a.3 > 0 { (us(a.0), us(a.1), us(a.2 / a.3)) } else { (0, 0, 0) };
        audio::Latency {
            playing: true,
            lead: stream.lead.ms() * 1000,
            lead_most: stream.lead.most() * 1000,
            underruns: stream.underruns,
            ahead_least: least,
            ahead_most: most,
            ahead_average: average.clamp(least, most),
            ahead_count: u32::try_from(a.3).unwrap_or(u32::MAX),
        }
    }

    /// The stream about to end: kept for LATENCY.
    fn keep_latency(&mut self) {
        if self.stream.is_some() {
            self.last = audio::Latency { playing: false, ..self.latency() };
        }
    }

    /// Frames ahead of the speaker: queued here, and in flight.
    fn ahead(&self) -> usize {
        self.stream.as_ref().map_or(0, |s| s.queue.len()) + self.in_flight.iter().map(|b| b.frames).sum::<usize>()
    }

    /// What is ahead, as bytes of START's format: SAMPLES's answer.
    fn pending_bytes(&self) -> u32 {
        let (Some(speaker), Some(stream)) = (&self.speaker, &self.stream) else { return 0 };
        let frames = self.ahead() as u64 * u64::from(stream.rate) / u64::from(speaker.sound.rate.max(1));
        u32::try_from(frames * stream.frame_bytes as u64).unwrap_or(u32::MAX)
    }

    /// The stream ended (STOP, or the speaker gone): held answers given
    /// `status`. What is in flight goes on, and is answered by the bus.
    fn end(&mut self, status: u8) {
        self.keep_latency();
        if let Some(stream) = self.stream.take() {
            for held in [stream.held, stream.draining].into_iter().flatten() {
                answer(held, &[status]);
            }
        }
    }

    /// The speaker went (or the bus started again): everything about it
    /// forgotten.
    fn lose_speaker(&mut self, why: &str) {
        if let Some(speaker) = self.speaker.take() {
            println!("[usbaudio] port {}: the speaker {why}", Place(speaker.port, speaker.route));
        }
        self.end(audio::DEVICE);
        self.in_flight.clear();
        self.echo_stale = 0;
    }

    /// Sends what is queued, a batch at a time, while the lead has room
    /// in flight: full batches - or, draining, the last one short.
    fn pump(&mut self) {
        let Some(speaker) = self.speaker else { return };
        let Some((base, _)) = self.buffer else { return };
        let (packets_max, batch_frames) = speaker.batch();
        let per_packet = speaker.sound.frames_per_packet().max(1);
        let lead = self.lead_frames().max(batch_frames);
        loop {
            let in_flight: usize = self.in_flight.iter().map(|b| b.frames).sum();
            // And no more packets than the bus queues on the endpoint
            // (k240-uac2-1): at high speed, a packet every microframe, 48
            // are 6 ms - fewer than the batches the buffer holds.
            let packets_in_flight: usize = self.in_flight.iter().map(|b| b.packets).sum();
            let Some(stream) = self.stream.as_mut() else { return };
            let draining = stream.draining.is_some();
            let ready = stream.queue.len() >= batch_frames || (draining && !stream.queue.is_empty());
            if !ready || in_flight >= lead || self.in_flight.len() >= PLAY / BATCH_SPAN - 1 || packets_in_flight + packets_max > QUEUED_MAX {
                return;
            }
            // The batch's frames: the pace's (its rate times the batch's
            // time, the fraction carried), within the packets' room; the
            // last of a sound, what is left.
            let room = packets_max * (usize::from(speaker.sound.packet) / speaker.sound.frame_bytes().max(1));
            let paced = self.pace.frames(packets_max, speaker.sound.interval_us, room.min(BATCH_SPAN / speaker.sound.frame_bytes().max(1)));
            let frames = stream.queue.len().min(paced);
            // The sound's last batch: made whole packets with silence
            // (less than a packet's time, under a millisecond). QEMU's
            // `usb-audio` takes a packet only if it is exactly its
            // nominal size (192 bytes: `streambuf_put` in
            // hw/usb/dev-audio.c returns 0 for any other) and the
            // controller answers the batch with Short Packet (13) - one
            // per sound, whenever its frames were not a whole number of
            // packets, and that last packet was not heard. A real
            // speaker takes a shorter packet; a whole one costs nothing.
            let silence = if draining && frames == stream.queue.len() && frames % per_packet != 0 { per_packet - frames % per_packet } else { 0 };
            let silence = if frames + silence <= batch_frames { silence } else { 0 };
            stream.queue.extend(core::iter::repeat_n((0, 0), silence));
            let frames = frames + silence;
            let packets = packets_for(frames, per_packet).min(packets_max);
            let at = self.page * BATCH_SPAN;
            let bytes = speaker.sound.frame_bytes();
            // SAFETY: the sound buffer is BUFFER bytes, mapped writable
            // (checked when it came); a batch is at most a page
            // (`Speaker::batch`), in its own page.
            let page = unsafe { core::slice::from_raw_parts_mut(base.add(at), BATCH_SPAN) };
            if let Some(link) = self.echo.as_mut() {
                let mut far = alloc::vec::Vec::with_capacity(8 * frames);
                for &(left, right) in stream.queue.iter().take(frames) {
                    for sample in [left, right] {
                        far.extend_from_slice(&(sample.clamp(-mix::FULL, mix::FULL - 1) << 8).to_le_bytes());
                    }
                }
                link.played(self.echo_made * 8, &far);
            }
            self.echo_made += frames as u64;
            for (n, frame) in stream.queue.drain(..frames).enumerate() {
                put_frame(frame, &speaker.sound, &mut self.dither, &mut page[n * bytes..(n + 1) * bytes]);
            }
            self.seq = self.seq.wrapping_add(1);
            let request = Message::Iso {
                seq: self.seq,
                slot: speaker.slot,
                dci: speaker.sound.dci,
                at: at as u32,
                frames: frames as u32,
                frame: bytes as u8,
                packets: packets as u8,
            };
            let mut out = [0u8; MESSAGE_MAX];
            let n = request.encode(&mut out);
            if taaj::send(self.link, &out[..n], &[]).is_err() {
                return;
            }
            if self.in_flight.is_empty() {
                self.heard_at = taaj::ticks();
            }
            self.in_flight.push_back(InFlight { seq: self.seq, frames, packets });
            stream.flowing = true;
            self.page = (self.page + 1) % (PLAY / BATCH_SPAN);
        }
    }

    /// The bus answered batch `seq` (and any before it).
    fn done(&mut self, seq: u32, failed: Option<u8>) {
        let Some(index) = self.in_flight.iter().position(|b| b.seq == seq) else { return };
        let answered = self.in_flight.drain(..=index).map(|b| b.frames as u64).sum::<u64>();
        let stale = answered.min(self.echo_stale);
        self.echo_stale -= stale;
        self.echo_sent += answered - stale;
        self.heard_at = taaj::ticks();
        if let Some(stream) = self.stream.as_mut() {
            stream.played += answered - stale;
            stream.lead.played(stream.played);
            if let Some(code) = failed {
                stream.missed += 1;
                stream.missed_code = code;
            }
            let draining = stream.draining.is_some();
            if self.in_flight.is_empty() && stream.flowing && !draining && stream.queue.len() < self.speaker.map_or(1, |s| s.batch().1) {
                // Nothing left to send: the speaker hears silence -
                // unless in the start grace (the device's own buffer
                // took the first batches at once: `Lead::underrun`).
                if stream.lead.underrun(stream.played) {
                    stream.underruns += 1;
                }
                stream.flowing = false;
            }
        }
        self.pump();
        self.settle();
    }

    /// Answers what is held, if its time has come: a SAMPLES once what is
    /// ahead is within the lead, a DRAIN once all has gone.
    fn settle(&mut self) {
        let ahead = self.ahead();
        let lead = self.lead_frames();
        let pending = self.pending_bytes();
        let Some(stream) = self.stream.as_mut() else { return };
        if ahead <= lead {
            if let Some(held) = stream.held.take() {
                let a = ahead as u64;
                stream.ahead = (stream.ahead.0.min(a), stream.ahead.1.max(a), stream.ahead.2 + a, stream.ahead.3 + 1);
                let mut reply = [audio::OK, 0, 0, 0, 0, 0, 0, 0, 0];
                reply[1..5].copy_from_slice(&pending.to_le_bytes());
                // And the underruns since START: the audio service's
                // POSITION (audio-k239-k242-1).
                reply[5..9].copy_from_slice(&stream.underruns.to_le_bytes());
                answer(held, &reply);
            }
        }
        if stream.draining.is_some() && ahead == 0 {
            let rate = u64::from(self.speaker.map_or(1, |s| s.sound.rate).max(1));
            let ms = |frames: u64| frames * 1000 / rate;
            let (lead_ms, lead_most) = (stream.lead.ms(), stream.lead.most());
            let a = stream.ahead;
            let delay = if a.3 > 0 {
                let code = if stream.missed > 0 { alloc::format!(" (completion code {})", stream.missed_code) } else { alloc::string::String::new() };
                alloc::format!("; ahead of the speaker {} to {} ms, {} on average; lead {lead_ms} ms, {} underrun(s), {} missed{code}, lead at most {lead_most} ms", ms(a.0), ms(a.1), ms(a.2 / a.3), stream.underruns, stream.missed)
            } else {
                alloc::string::String::new()
            };
            println!("[usbaudio] played {} bytes{delay}", stream.given);
            let drained = stream.draining.take();
            self.keep_latency();
            self.stream = None;
            if let Some(to) = drained {
                answer(to, &[audio::OK]);
            }
        }
    }

    /// A request from the mixer.
    fn request(&mut self, request: &[u8], reply_to: Option<Handle>) {
        let give = |status: u8| {
            if let Some(to) = reply_to {
                answer(to, &[status]);
            }
        };
        match request.split_first() {
            Some((&audio::LATENCY, [])) => {
                if let Some(to) = reply_to {
                    let mut reply = [0u8; 1 + audio::Latency::BYTES];
                    reply[1..].copy_from_slice(&self.latency().encode());
                    answer(to, &reply);
                }
            }
            // The audio service asks, once a second (K240,
            // k240-switch-1): a speaker to play on, set up with its
            // sound buffer - what START needs.
            Some((&audio::PRESENT, [])) => {
                if let Some(to) = reply_to {
                    answer(to, &[audio::OK, u8::from(self.speaker.is_some() && self.buffer.is_some())]);
                }
            }
            Some((&audio::INFO, [])) => {
                let text = match &self.speaker {
                    Some(s) => alloc::format!(
                        "USB speaker {:04x}:{:04x} at port {}: {} channel(s), {}-bit, {} Hz",
                        s.vendor,
                        s.product,
                        Place(s.port, s.route),
                        s.sound.channels,
                        s.sound.bits,
                        s.sound.rate
                    ),
                    None => alloc::string::String::from("USB audio: no speaker plugged in"),
                };
                // A microphone too (usb-mic-1).
                let text = match &self.microphone {
                    Some(m) => alloc::format!(
                        "{text}; USB microphone {:04x}:{:04x} at port {}: {} channel(s), {}-bit, {} Hz",
                        m.vendor,
                        m.product,
                        Place(m.port, m.route),
                        m.sound.channels,
                        m.sound.bits,
                        m.sound.rate
                    ),
                    None => text,
                };
                if let Some(to) = reply_to {
                    let mut reply = alloc::vec![audio::OK];
                    reply.extend_from_slice(&text.as_bytes()[..text.len().min(159)]);
                    answer(to, &reply);
                }
            }
            Some((&audio::START, start)) if start.len() == 5 || start.len() == 6 => {
                // Any format the mixer's resampler reads (K242: 16, 24
                // or 32 bits, 1 to 8 channels): made the speaker's rate
                // here, its samples' size in `put_frame`.
                let Some(format) = Format::from_start(start) else { return give(audio::UNSUPPORTED) };
                let (rate, channels) = (format.rate, format.channels);
                let Some(speaker) = self.speaker.filter(|_| self.buffer.is_some()) else { return give(audio::DEVICE) };
                let Some(resampler) = Resampler::of(format, speaker.sound.rate) else { return give(audio::UNSUPPORTED) };
                self.end(audio::OK);
                // A new sound: the noise shaper starts from nothing
                // (noise-shape-1); the echo canceller's counts too.
                self.dither.reset();
                self.echo_made = 0;
                self.echo_sent = 0;
                self.echo_stale = self.in_flight.iter().map(|b| b.frames as u64).sum();
                if let (Some(link), Some(far)) = (self.echo.as_mut(), echo_format(&speaker)) {
                    link.playing(far);
                }
                println!(
                    "[usbaudio] playing: {rate} Hz, {channels} channel(s), {}-bit, made {} Hz, {} channel(s), {}-bit",
                    format.bits, speaker.sound.rate, speaker.sound.channels, speaker.sound.bits
                );
                self.stream = Some(Stream {
                    rate,
                    frame_bytes: format.frame_bytes(),
                    resampler,
                    queue: VecDeque::new(),
                    held: None,
                    draining: None,
                    given: 0,
                    ahead: (u64::MAX, 0, 0, 0),
                    underruns: 0,
                    lead: Lead::new(speaker.sound.rate),
                    played: 0,
                    missed: 0,
                    missed_code: 0,
                    flowing: false,
                });
                give(audio::OK)
            }
            Some((&audio::SAMPLES, samples)) => {
                let Some(stream) = self.stream.as_mut() else { return give(audio::NOT_STARTED) };
                if stream.held.is_some() || stream.draining.is_some() {
                    return give(audio::BAD_REQUEST);
                }
                stream.resampler.push(samples, &mut stream.queue);
                stream.given += samples.len() as u64;
                match reply_to {
                    Some(to) => stream.held = Some(to),
                    None => return,
                }
                self.pump();
                self.settle();
            }
            Some((&audio::DRAIN, [])) => {
                let Some(stream) = self.stream.as_mut() else { return give(audio::NOT_STARTED) };
                if stream.draining.is_some() {
                    return give(audio::BAD_REQUEST);
                }
                stream.resampler.finish(&mut stream.queue);
                match reply_to {
                    Some(to) => stream.draining = Some(to),
                    None => {
                        self.stream = None;
                        return;
                    }
                }
                self.pump();
                self.settle();
            }
            Some((&audio::STOP, [])) => {
                self.end(audio::OK);
                give(audio::OK)
            }
            // Recording (usb-mic-1). A seventh byte: k242-voice-1's
            // flags - RECORD_ECHO, the speaker's sound taken out
            // (audio-rest-1); a flag not known is refused.
            Some((&audio::RECORD, record)) if (5..=7).contains(&record.len()) => {
                let Some(hda::echo::RecordRequest { rate, channels, bits, flags }) = hda::echo::record_request(record) else {
                    return give(audio::BAD_REQUEST);
                };
                if !(1..=2).contains(&channels) || !matches!(bits, 16 | 24 | 32) || !(8_000..=192_000).contains(&rate) {
                    return give(audio::UNSUPPORTED);
                }
                let Some(mic) = self.microphone else { return give(audio::NO_INPUT) };
                let Some((_, _)) = self.buffer else { return give(audio::DEVICE) };
                let mic_bits = 8 * mic.sound.sample_bytes;
                let Some(resampler) = mix::Format::new(mic.sound.rate, mic.sound.channels, mic_bits).and_then(|f| Resampler::of(f, rate)) else {
                    return give(audio::UNSUPPORTED);
                };
                // What was recorded and not taken is dropped (abi::audio).
                self.end_recording();
                let sample_bytes = if bits == 16 { 2 } else { 4 };
                let per_second = rate as usize * usize::from(channels) * sample_bytes;
                let ring = alloc::vec![0u8; (per_second.min(1 << 19) / 8 * 8).max(4096)];
                let echo = if flags & audio::RECORD_ECHO != 0 {
                    let Some(capture) = hda::format_bits(rate, channels, bits) else { return give(audio::UNSUPPORTED) };
                    let playing = self.speaker.filter(|_| self.stream.is_some()).and_then(|s| echo_format(&s));
                    hda::echo::EchoLink::new(capture, playing)
                } else {
                    None
                };
                self.seq = self.seq.wrapping_add(1);
                let listen = self.seq;
                if !self.send(Message::Listen { seq: listen, slot: mic.slot, dci: mic.sound.dci, on: true }) {
                    return give(audio::DEVICE);
                }
                println!(
                    "[usbaudio] recording: {rate} Hz, {channels} channel(s), {bits}-bit, from {} Hz, {} channel(s), {}-bit{}",
                    mic.sound.rate,
                    mic.sound.channels,
                    mic.sound.bits,
                    if echo.is_some() { ", echo cancelled" } else { "" }
                );
                self.echo = echo;
                self.recording = Some(Recording {
                    channels,
                    sample_bytes,
                    resampler,
                    frames: VecDeque::new(),
                    ring,
                    kept: Kept::default(),
                    listen,
                    held: reply_to,
                    asked_at: taaj::ticks(),
                    expected: None,
                    missed: 0,
                    gone: false,
                    made: 0,
                });
            }
            Some((&audio::TAKE, [])) => {
                let Some(r) = self.recording.as_mut().filter(|r| r.expected.is_some()) else { return give(audio::NO_INPUT) };
                let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
                let n = r.kept.take(&r.ring, &mut reply[1..]);
                if n == 0 && r.gone {
                    return give(audio::DEVICE);
                }
                reply[0] = audio::OK;
                if let Some(to) = reply_to {
                    answer(to, &reply[..=n]);
                }
            }
            Some((&audio::RECORD_STOP, [])) => {
                self.end_recording();
                let (recorded, lost) = self.recorded_last;
                let mut reply = [0u8; 17];
                reply[1..9].copy_from_slice(&recorded.to_le_bytes());
                reply[9..17].copy_from_slice(&lost.to_le_bytes());
                if let Some(to) = reply_to {
                    answer(to, &reply);
                }
            }
            _ => give(audio::BAD_REQUEST),
        }
    }

    /// A message to the bus; false if it could not be sent.
    fn send(&self, message: Message) -> bool {
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        taaj::send(self.link, &out[..n], &[]).is_ok()
    }

    /// The recording ended (RECORD_STOP, a new RECORD, or the bus gone):
    /// the bus told to stop listening, a held RECORD answered DEVICE,
    /// its counts kept for RECORD_STOP.
    fn end_recording(&mut self) {
        let Some(r) = self.recording.take() else { return };
        self.echo = None;
        if let Some(held) = r.held {
            answer(held, &[audio::DEVICE]);
        }
        if let Some(mic) = self.microphone.filter(|_| !r.gone) {
            self.seq = self.seq.wrapping_add(1);
            let _ = self.send(Message::Listen { seq: self.seq, slot: mic.slot, dci: mic.sound.dci, on: false });
        }
        if r.expected.is_some() {
            println!("[usbaudio] recorded {} bytes, {} lost; {} packet(s) not heard", r.kept.written, r.kept.lost, r.missed);
        }
        self.recorded_last = (r.kept.written, r.kept.lost);
    }

    /// The bus answered the Listen that began the recording: the
    /// number of its first packet, or why not.
    fn listening(&mut self, result: Result<u32, usb::xhci::Failure>) {
        let Some(r) = self.recording.as_mut() else { return };
        let held = r.held.take();
        match result {
            Ok(first) => {
                r.expected = Some(first);
                if let Some(to) = held {
                    answer(to, &[audio::OK]);
                }
            }
            Err(_) => {
                println!("[usbaudio] the microphone would not record");
                self.recording = None;
                if let Some(to) = held {
                    answer(to, &[audio::DEVICE]);
                }
            }
        }
    }

    /// Packets the microphone sent (usb-mic-1): each read from its
    /// place, made RECORD's format and kept. One not heard, or never
    /// told of, is a packet's time of silence. Packets before the
    /// recording's first (the last recording's, drained) are passed
    /// over.
    fn heard(&mut self, packet: u32, lengths: &[u16]) {
        let (Some(mic), Some((base, _))) = (self.microphone, self.buffer) else { return };
        let Some(r) = self.recording.as_mut() else { return };
        let Some(expected) = r.expected else { return };
        let frame = mic.sound.frame_bytes();
        let nominal = mic.sound.frames_per_packet().max(1);
        let silence = alloc::vec![0u8; nominal * frame];
        // The echo canceller's line-up (audio-rest-1): what was made
        // before these packets, against the speaker's frames the bus has
        // answered by now.
        let echo = &mut self.echo;
        if let Some(link) = echo.as_mut() {
            link.anchor_behind(r.made, self.echo_sent * 8, ECHO_BEHIND_MS);
        }
        let mut put = |r: &mut Recording, bytes: &[u8]| {
            r.resampler.push(bytes, &mut r.frames);
            let size = usize::from(r.channels) * r.sample_bytes;
            let mut out = [0u8; 8];
            while let Some(f) = r.frames.pop_front() {
                usb::audio::put_recorded(f, r.channels, r.sample_bytes, &mut out[..size]);
                if let Some(link) = echo.as_mut() {
                    link.process(r.made, &mut out[..size]);
                }
                r.made += size as u64;
                r.kept.put(&mut r.ring, &out[..size]);
            }
        };
        let mut next = expected;
        for (n, &length) in lengths.iter().enumerate() {
            let number = packet.wrapping_add(n as u32);
            let ahead = number.wrapping_sub(next) as i32;
            if ahead < 0 {
                continue; // before the recording, or told of twice
            }
            // Packets never told of (a Heard the channel would not
            // take): their time, as silence - at most a second's.
            for _ in 0..(ahead as u32).min(1_000_000 / mic.sound.interval_us.max(1)) {
                put(r, &silence);
                r.missed += 1;
            }
            let length = usize::from(length).min(usize::from(mic.sound.packet));
            match record_place(number, usize::from(mic.sound.packet)) {
                Some(at) if length > 0 => {
                    let whole = length - length % frame.max(1);
                    // SAFETY: the sound buffer is BUFFER bytes, mapped
                    // (checked when it came); a place and its packet are
                    // inside its record area (`record_place`).
                    let bytes = unsafe { core::slice::from_raw_parts(base.add(at), whole) };
                    put(r, bytes);
                }
                _ => {
                    put(r, &silence);
                    r.missed += 1;
                }
            }
            next = number.wrapping_add(1);
        }
        r.expected = Some(next);
    }

    /// A message from the bus.
    fn message(&mut self, message: Message, handles: &[Handle]) {
        match message {
            Message::Welcome { .. } => {
                self.lose_speaker("is forgotten: the bus driver started again");
                if let Some(r) = self.recording.as_mut() {
                    r.gone = true;
                }
                self.microphone = None;
                match (self.buffer, handles.first()) {
                    (None, Some(&memory)) => match map_buffer(memory) {
                        Some(base) => self.buffer = Some((base, memory)),
                        None => {
                            println!("[usbaudio] the sound buffer could not be mapped: speakers not driven");
                            let _ = taaj::close(memory);
                        }
                    },
                    // The same memory again (init keeps it): the mapping
                    // already made is used.
                    (Some(_), Some(&memory)) => {
                        let _ = taaj::close(memory);
                    }
                    (_, None) => {}
                }
            }
            Message::Attached(device) if !matches!(device.what, What::Microphone(_)) => {
                if let What::Speaker(sound) = device.what {
                    let place = Place(device.port, device.route);
                    if self.speaker.is_some() {
                        println!("[usbaudio] port {place}: a second speaker - not used (one at a time)");
                        return;
                    }
                    // What `usb::audio::speaker` lets through, checked
                    // again (the bus is another program): and an
                    // interval's packet within a batch's page.
                    let packet_bytes = sound.frames_per_packet() * sound.frame_bytes();
                    if !(1..=8).contains(&sound.channels) || !(1..=4).contains(&sound.sample_bytes) || packet_bytes == 0 || packet_bytes > BATCH_SPAN {
                        println!("[usbaudio] port {place}: a speaker of a format not played here");
                        return;
                    }
                    println!(
                        "[usbaudio] port {place}: speaker {:04x}:{:04x} - {} channel(s), {}-bit, {} Hz, {} us packets",
                        device.vendor, device.product, sound.channels, sound.bits, sound.rate, sound.interval_us
                    );
                    self.speaker = Some(Speaker { slot: device.slot, port: device.port, route: device.route, vendor: device.vendor, product: device.product, sound });
                    self.pace = Pace::new(sound.rate);
                    self.feedback_said = false;
                }
            }
            Message::Attached(device) if matches!(device.what, What::Microphone(_)) => {
                let What::Microphone(sound) = device.what else { return };
                let place = Place(device.port, device.route);
                if self.microphone.is_some() {
                    println!("[usbaudio] port {place}: a second microphone - not used (one at a time)");
                    return;
                }
                // What `usb::audio::microphone` lets through, checked
                // again (the bus is another program): samples of 2 to 4
                // bytes the resampler reads, a packet with a place.
                let fits = usb::audio::record_places(usize::from(sound.packet)).is_some() && usize::from(sound.packet) >= sound.frame_bytes();
                if !(1..=8).contains(&sound.channels) || !(2..=4).contains(&sound.sample_bytes) || !(1..=192_000).contains(&sound.rate) || sound.interval_us == 0 || !fits {
                    println!("[usbaudio] port {place}: a microphone of a format not recorded here");
                    return;
                }
                println!(
                    "[usbaudio] port {place}: microphone {:04x}:{:04x} - {} channel(s), {}-bit, {} Hz, {} us packets",
                    device.vendor, device.product, sound.channels, sound.bits, sound.rate, sound.interval_us
                );
                self.microphone = Some(Microphone { slot: device.slot, port: device.port, route: device.route, vendor: device.vendor, product: device.product, sound });
            }
            Message::Heard { slot, packet, count, lengths } if self.microphone.is_some_and(|m| m.slot == slot) => {
                self.heard(packet, &lengths[..usize::from(count).min(lengths.len())]);
            }
            Message::Detached { slot } if self.speaker.is_some_and(|s| s.slot == slot) || self.microphone.is_some_and(|m| m.slot == slot) => {
                if self.speaker.is_some_and(|s| s.slot == slot) {
                    self.lose_speaker("was unplugged");
                }
                if let Some(mic) = self.microphone.filter(|m| m.slot == slot) {
                    println!("[usbaudio] port {}: the microphone was unplugged", Place(mic.port, mic.route));
                    self.microphone = None;
                    if let Some(r) = self.recording.as_mut() {
                        r.gone = true;
                    }
                }
            }
            // Its feedback endpoint's rate (k240-feedback-1), checked
            // again here: the bus is another program.
            Message::Feedback { slot, millihertz } if self.speaker.is_some_and(|s| s.slot == slot) => {
                if self.pace.follow(u64::from(millihertz)) && !self.feedback_said {
                    self.feedback_said = true;
                    println!("[usbaudio] the speaker's feedback: it wants {}.{:03} Hz", millihertz / 1000, millihertz % 1000);
                }
            }
            Message::Done { seq, result } if self.recording.as_ref().is_some_and(|r| r.expected.is_none() && r.listen == seq) => self.listening(result),
            Message::Done { seq, result } => self.done(
                seq,
                match result {
                    Ok(_) => None,
                    Err(usb::xhci::Failure::Code(code)) => Some(code),
                    Err(usb::xhci::Failure::TimedOut) => Some(0),
                },
            ),
            _ => {}
        }
    }
}

/// Maps the sound buffer, if it is all there.
fn map_buffer(memory: Handle) -> Option<*mut u8> {
    if !taaj::memory_size(memory).is_ok_and(|size| size as usize >= BUFFER) {
        return None;
    }
    taaj::memory_map(memory, true).ok()
}

/// A frame of the mixer's (24-bit stereo, K242) as the speaker's: its
/// first two channels left and right (one: their mean; more: silence in
/// the rest), each sample in its bytes, little-endian, at the top (USB
/// audio's samples are MSB-justified: 16 bits in 3 bytes are the top
/// two). A 16-bit speaker's samples are dithered to 16 (sound-6) and their
/// noise shaped (noise-shape-1), as the
/// mixer's are for a 16-bit card: before, their low 8 bits were cut
/// off, which is rounding's buzz and a half-step's bias too.
fn put_frame(frame: Frame, sound: &Sound, dither: &mut mix::Dither, out: &mut [u8]) {
    let bytes = usize::from(sound.sample_bytes);
    for channel in 0..usize::from(sound.channels) {
        let sample = match (sound.channels, channel) {
            (1, _) => (frame.0 + frame.1) / 2,
            (_, 0) => frame.0,
            (_, 1) => frame.1,
            _ => 0,
        };
        let sample = sample.clamp(-mix::FULL, mix::FULL - 1);
        let slot = &mut out[channel * bytes..(channel + 1) * bytes];
        if bytes == 2 {
            // Shaped as the mixer's are (noise-shape-1): each channel
            // keeps its own memory of errors (mono is channel 0).
            slot.copy_from_slice(&dither.narrow_shaped(channel, sample).to_le_bytes());
        } else {
            // The top `bytes` bytes of the 32-bit sample.
            slot.copy_from_slice(&(sample << 8).to_le_bytes()[4 - bytes..]);
        }
    }
}

fn main() -> i64 {
    let (Some(link), Some(requests)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[usbaudio] started without its channels");
        return 1;
    };
    let mut pings = taaj::startup_handle(2);
    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends
    // what was meant for the last one (as usbhid's).
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbaudio] usb is not there");
        return 2;
    }
    let mut driver = Driver { link, buffer: None, speaker: None, dither: mix::Dither::new(), stream: None, in_flight: VecDeque::new(), seq: 0, page: 0, heard_at: 0, last: audio::Latency::default(), pace: Pace::new(48_000), feedback_said: false, microphone: None, recording: None, recorded_last: (0, 0), echo: None, echo_made: 0, echo_sent: 0, echo_stale: 0 };
    let mut welcomed = false;
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        let mut waiting = [link, requests, 0];
        let length = match pings {
            Some(channel) => {
                waiting[2] = channel;
                3
            }
            None => 2,
        };
        // Batches in flight: the bus answers within PATIENCE, or the
        // speaker is taken as gone.
        let deadline = if driver.in_flight.is_empty() { u64::MAX } else { driver.heard_at + PATIENCE };
        // A RECORD waiting for the bus's answer (usb-mic-1): as long.
        let deadline = match driver.recording.as_ref().filter(|r| r.expected.is_none()) {
            Some(r) => deadline.min(r.asked_at + PATIENCE),
            None => deadline,
        };
        match taaj::object_wait_until(&waiting[..length], deadline) {
            Ok(Some(0)) => match taaj::receive(link, &mut message, &mut handles) {
                Ok((n, given)) => {
                    let decoded = Message::decode(&message[..n]);
                    if let Some(m) = decoded {
                        welcomed |= m == Message::Welcome { nonce };
                    }
                    match decoded.filter(|_| welcomed) {
                        Some(m) => driver.message(m, &handles[..given]),
                        None => {
                            for &handle in &handles[..given] {
                                let _ = taaj::close(handle);
                            }
                        }
                    }
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
            },
            Ok(Some(1)) => match taaj::receive(requests, &mut message, &mut handles) {
                Ok((n, given)) => {
                    for &extra in handles.iter().take(given).skip(1) {
                        let _ = taaj::close(extra);
                    }
                    let reply = (given >= 1).then(|| handles[0]);
                    driver.request(&message[..n], reply);
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => {}
            },
            Ok(Some(_)) => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(None) => {
                if driver.recording.as_ref().is_some_and(|r| r.expected.is_none() && taaj::ticks() >= r.asked_at + PATIENCE) {
                    println!("[usbaudio] the bus did not answer: not recording");
                    driver.end_recording();
                }
                if !driver.in_flight.is_empty() && taaj::ticks() >= driver.heard_at + PATIENCE {
                    driver.lose_speaker("does not take its packets: given up");
                }
            }
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
