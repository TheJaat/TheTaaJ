//! The driver's logic against a simulated virtio-snd device: one that
//! does what QEMU's does, and ones that lie.

use super::*;
use std::collections::VecDeque;
use std::vec::Vec;

/// A PCM_INFO entry, as a device writes it.
fn info_bytes(direction: u8, formats: u64, rates: u64, channels: (u8, u8)) -> [u8; PCM_INFO_SIZE] {
    let mut bytes = [0u8; PCM_INFO_SIZE];
    bytes[8..16].copy_from_slice(&formats.to_le_bytes());
    bytes[16..24].copy_from_slice(&rates.to_le_bytes());
    bytes[24] = direction;
    bytes[25] = channels.0;
    bytes[26] = channels.1;
    bytes
}

/// QEMU's streams (hw/audio/virtio-snd.c, v10.2.0): two by default, the
/// first half outputs and the rest inputs; `supported_formats` S8, U8,
/// S16, U16, S32, U32, FLOAT; `supported_rates` all fourteen; channels
/// 1 to the audio backend's (2).
fn qemu_streams() -> Vec<[u8; PCM_INFO_SIZE]> {
    let formats = [3, 4, FORMAT_S16, 6, FORMAT_S32, 18, 19].iter().fold(0u64, |bits, &f| bits | 1 << f);
    let rates = (1 << RATES.len()) - 1;
    std::vec![info_bytes(OUTPUT, formats, rates, (1, 2)), info_bytes(INPUT, formats, rates, (1, 2))]
}

/// What the simulated device does with a control request, and what it
/// may do wrong.
#[derive(Default)]
pub struct Sim {
    pub streams: Vec<[u8; PCM_INFO_SIZE]>,
    pub jacks: Vec<bool>,
    /// Every control request, in order: its code, and its stream (or 0).
    pub requests: Vec<(u32, u32)>,
    /// Control requests answered with this status instead of OK.
    pub fail: Vec<(u32, u32)>,
    /// Used lengths given for control answers, instead of the truth.
    pub used_override: Option<u32>,
    /// No control request answered.
    pub mute: bool,
    /// Transmit buffers the device holds, as (stream, bytes); room for
    /// this many; and those it has played, to give back.
    pub tx: VecDeque<(u32, Vec<u8>)>,
    pub tx_room: usize,
    pub played_back: VecDeque<(u32, [u8; PCM_STATUS])>,
    pub heard_total: Vec<u8>,
    /// Receive buffers offered (stream, length), and those filled.
    pub rx: VecDeque<(u32, u32)>,
    pub rx_room: usize,
    /// Filled receive buffers: the used length, and the writable area
    /// as the device left it (data, then the status after it).
    pub recorded: VecDeque<(u32, Vec<u8>)>,
    pub events: VecDeque<(u32, [u8; EVENT_SIZE])>,
    pub time: u64,
    /// Each pause, the device plays this many of the buffers it holds -
    /// only while started, as QEMU (buffers given before START wait).
    pub plays_per_pause: usize,
    pub active: bool,
    /// The device plays only at pauses whose time is a multiple of this
    /// (0: at every pause) - a slow one (virtio-reset-2).
    pub play_every: u64,
    /// It says it needs a reset; and the times it was asked, and when
    /// (virtio-reset-2).
    pub needs_reset: bool,
    pub asked: Vec<u64>,
}

pub fn ok_status() -> [u8; PCM_STATUS] {
    let mut status = [0u8; PCM_STATUS];
    status[0..4].copy_from_slice(&code::S_OK.to_le_bytes());
    status
}

impl Sim {
    pub fn qemu() -> Sim {
        // No jacks: QEMU's default (VIRTIO_SOUND_JACK_DEFAULT).
        Sim { streams: qemu_streams(), jacks: Vec::new(), tx_room: 8, rx_room: 8, plays_per_pause: 1, ..Sim::default() }
    }

    /// The device plays the oldest buffer it holds.
    pub fn play_one(&mut self) {
        if let Some((_, bytes)) = self.tx.pop_front() {
            self.heard_total.extend_from_slice(&bytes);
            self.played_back.push_back((PCM_STATUS as u32, ok_status()));
        }
    }
}

impl Transport for Sim {
    fn control(&mut self, request: &[u8], answer: &mut [u8]) -> Option<u32> {
        if self.mute {
            return None;
        }
        let code = u32::from_le_bytes(request[0..4].try_into().unwrap());
        let stream = if request.len() >= 8 { u32::from_le_bytes(request[4..8].try_into().unwrap()) } else { 0 };
        self.requests.push((code, stream));
        answer.fill(0);
        let mut used = HEADER;
        let status = self.fail.iter().find(|f| f.0 == code).map_or(code::S_OK, |f| f.1);
        answer[0..4].copy_from_slice(&status.to_le_bytes());
        if status == code::S_OK {
            match code {
                code::PCM_INFO | code::JACK_INFO => {
                    let count = u32::from_le_bytes(request[8..12].try_into().unwrap()) as usize;
                    let size = u32::from_le_bytes(request[12..16].try_into().unwrap()) as usize;
                    for n in 0..count {
                        let at = HEADER + n * size;
                        if at + size > answer.len() {
                            break;
                        }
                        if code == code::PCM_INFO {
                            if let Some(info) = self.streams.get(n) {
                                answer[at..at + size].copy_from_slice(info);
                            }
                        } else if let Some(&connected) = self.jacks.get(n) {
                            answer[at + 16] = u8::from(connected);
                        }
                        used = at + size;
                    }
                }
                code::PCM_START => self.active = true,
                code::PCM_STOP => self.active = false,
                code::PCM_RELEASE => {
                    // Release: every buffer given back.
                    while let Some((_, bytes)) = self.tx.pop_front() {
                        let _ = bytes;
                        self.played_back.push_back((PCM_STATUS as u32, ok_status()));
                    }
                }
                _ => {}
            }
        }
        Some(self.used_override.unwrap_or(used as u32))
    }

    fn play_room(&mut self) -> usize {
        self.tx_room.saturating_sub(self.tx.len())
    }

    fn play(&mut self, stream: u32, data: &[u8]) -> bool {
        if self.play_room() == 0 {
            return false;
        }
        self.tx.push_back((stream, data.to_vec()));
        true
    }

    fn played(&mut self) -> Option<(u32, [u8; PCM_STATUS])> {
        self.played_back.pop_front()
    }

    fn listen_room(&mut self) -> usize {
        self.rx_room.saturating_sub(self.rx.len())
    }

    fn listen(&mut self, stream: u32, length: u32) -> bool {
        if self.listen_room() == 0 {
            return false;
        }
        self.rx.push_back((stream, length));
        true
    }

    fn heard(&mut self, into: &mut [u8]) -> Option<u32> {
        let (used, area) = self.recorded.pop_front()?;
        // One offered buffer used up (if there was one: a lying device
        // may give back what it was never given).
        self.rx.pop_front();
        let n = area.len().min(into.len());
        into[..n].copy_from_slice(&area[..n]);
        Some(used)
    }

    fn event(&mut self) -> Option<(u32, [u8; EVENT_SIZE])> {
        self.events.pop_front()
    }

    fn pause(&mut self) {
        self.time += 1;
        let now = self.play_every == 0 || self.time.is_multiple_of(self.play_every);
        for _ in 0..if self.active && now { self.plays_per_pause } else { 0 } {
            self.play_one();
        }
    }

    fn ticks(&mut self) -> u64 {
        self.time
    }

    fn gone_wrong(&mut self) -> bool {
        self.asked.push(self.time);
        self.needs_reset
    }
}

#[test]
fn qemus_device_is_found_with_its_output_input_and_jacks() {
    let mut sim = Sim::qemu();
    sim.jacks = std::vec![true, false];
    let found = find(&mut sim, 2, 2).expect("found");
    assert_eq!(found.output.0, 0);
    assert_eq!(found.input.map(|i| i.0), Some(1));
    assert_eq!((found.jacks_known, found.jacks_connected), (2, 1));
    assert_eq!(sim.requests, std::vec![(code::PCM_INFO, 0), (code::JACK_INFO, 0)]);
    assert_eq!(found.output.1.takes(48000, 2, FORMAT_S16), Some(7));
    assert_eq!(found.output.1.takes(44100, 2, FORMAT_S32), Some(6));
    assert_eq!(found.output.1.takes(48000, 3, FORMAT_S16), None, "three channels: more than it takes");
    assert_eq!(found.output.1.takes(5512, 2, FORMAT_S16), Some(0));
    assert_eq!(found.output.1.takes(48000, 2, 13), None, "a format it does not have (S20)");
    assert_eq!(found.output.1.takes(12345, 2, FORMAT_S16), None, "a rate no device has");
    assert_eq!(found.output.1.takes(48000, 0, FORMAT_S16), None);
}

#[test]
fn a_device_that_lies_about_its_counts_and_lengths_is_refused_or_bounded() {
    // "Four billion streams": asked about STREAMS_MAX, no more.
    let mut sim = Sim::qemu();
    sim.jacks = std::vec![true; 20];
    let found = find(&mut sim, u32::MAX, u32::MAX).expect("found");
    assert_eq!(found.streams, u32::MAX, "said as it was");
    assert_eq!(found.jacks_known, JACKS_MAX as u8);
    // An answer shorter than asked: refused, not read past.
    let mut sim = Sim::qemu();
    sim.used_override = Some(HEADER as u32 + 3);
    assert_eq!(find(&mut sim, 0, 2), Err(Refusal::Short { got: 7, needed: (HEADER + 2 * PCM_INFO_SIZE) as u32 }));
    // A used length of 2: shorter than the header itself.
    sim.used_override = Some(2);
    assert!(matches!(find(&mut sim, 0, 2), Err(Refusal::Short { got: 2, .. })));
    // An error status.
    let mut sim = Sim::qemu();
    sim.fail.push((code::PCM_INFO, code::S_IO_ERR));
    assert_eq!(find(&mut sim, 0, 2), Err(Refusal::Status(code::S_IO_ERR)));
    // No answer at all.
    let mut sim = Sim::qemu();
    sim.mute = true;
    assert_eq!(find(&mut sim, 0, 2), Err(Refusal::NoAnswer));
    // No streams, or only inputs, or an output with nothing usable.
    let mut sim = Sim::qemu();
    assert_eq!(find(&mut sim, 0, 0), Err(Refusal::NoOutput));
    sim.streams = std::vec![info_bytes(INPUT, 1 << FORMAT_S16, 1 << 7, (1, 2))];
    assert_eq!(find(&mut sim, 0, 1), Err(Refusal::NoOutput));
    sim.streams = std::vec![info_bytes(OUTPUT, 1 << FORMAT_S32, 1 << 7, (1, 2)), info_bytes(OUTPUT, 1 << FORMAT_S16, 1 << 7, (0, 0))];
    assert_eq!(find(&mut sim, 0, 2), Err(Refusal::NoOutput), "32-bit only, then no channels");
    // A direction of 7: neither; a later output is taken.
    sim.streams = std::vec![info_bytes(7, 1 << FORMAT_S16, 1 << 7, (1, 2)), info_bytes(OUTPUT, 1 << FORMAT_S16, 1 << 6, (2, 2))];
    assert_eq!(find(&mut sim, 0, 2).map(|f| f.output.0), Ok(1));
    // A failed JACK_INFO is said, not a refusal.
    let mut sim = Sim::qemu();
    sim.fail.push((code::JACK_INFO, code::S_NOT_SUPP));
    assert_eq!(find(&mut sim, 2, 2).map(|f| f.jacks_known), Ok(0));
}

/// Random bytes as every answer (a xorshift; no crate needed): the
/// start never panics, and what it chooses really plays.
#[test]
fn random_answers_never_panic_and_a_chosen_output_really_plays() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut chosen = 0;
    for _ in 0..20000 {
        let mut sim = Sim::qemu();
        let count = (next() % 10) as usize;
        sim.streams = (0..count)
            .map(|_| {
                let mut bytes = [0u8; PCM_INFO_SIZE];
                for chunk in bytes.chunks_mut(8) {
                    chunk.copy_from_slice(&next().to_le_bytes()[..chunk.len()]);
                }
                // Often a real direction and channel range, so that some
                // are chosen.
                if next() % 2 == 0 {
                    bytes[24] = (next() % 2) as u8;
                    bytes[25] = 1;
                    bytes[26] = 2;
                }
                bytes
            })
            .collect();
        if next() % 4 == 0 {
            sim.used_override = Some((next() % 400) as u32);
        }
        if let Ok(found) = find(&mut sim, (next() % 20) as u32, next() as u32) {
            chosen += 1;
            let info = found.output.1;
            assert_eq!(info.direction, OUTPUT);
            assert!([48000, 44100].iter().any(|&r| [2, 1].iter().any(|&c| info.takes(r, c, FORMAT_S16).is_some())));
        }
    }
    assert!(chosen > 100, "the test chose {chosen}: it must reach the choice");
}

#[test]
fn requests_are_laid_out_as_the_specification_says() {
    assert_eq!(query(code::PCM_INFO, 2, PCM_INFO_SIZE), [0, 1, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 32, 0, 0, 0]);
    assert_eq!(pcm(code::PCM_START, 3), [4, 1, 0, 0, 3, 0, 0, 0]);
    let params = set_params(1, 0x4000, 0x1000, 2, FORMAT_S16, 7);
    assert_eq!(&params[0..8], &[1, 1, 0, 0, 1, 0, 0, 0]);
    assert_eq!(&params[8..16], &[0, 0x40, 0, 0, 0, 0x10, 0, 0]);
    assert_eq!(&params[16..24], &[0, 0, 0, 0, 2, FORMAT_S16, 7, 0]);
    assert_eq!(format_for(16), Some(FORMAT_S16));
    assert_eq!(format_for(24), Some(FORMAT_S32));
    assert_eq!(format_for(8), None);
    assert_eq!(event(&[0, 0x10, 0, 0, 1, 0, 0, 0], 8), Some((code::EVENT_JACK_CONNECTED, 1)));
    assert_eq!(event(&[0, 0x10, 0, 0, 1, 0, 0, 0], 7), None, "not all of it written");
}

/// Plays `samples` as the program does: all of it fed (`feed_all`),
/// then drained.
fn play(sound: &mut Sound<Sim>, samples: &[u8]) -> Result<(), Failure> {
    sound.feed_all(samples)?;
    sound.drain()
}

fn tone(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|n| (n * 7 % 251) as u8).collect()
}

fn codes(sim: &Sim) -> Vec<u32> {
    sim.requests.iter().map(|r| r.0).collect()
}

#[test]
fn a_second_of_sound_is_played_whole_in_order_a_lead_ahead() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.start(48000, 2, 16).expect("started");
    // 5 ms of 48 kHz 16-bit stereo: 960 bytes; the lead two of them (small-audio-1).
    assert_eq!(sound.lead(), 2 * 960);
    let params = sound.transport.requests.iter().position(|r| r.0 == code::PCM_SET_PARAMS).unwrap();
    let samples = tone(192_000);
    play(&mut sound, &samples).expect("played");
    assert_eq!(sound.transport.heard_total, samples, "every byte, in order, once");
    assert_eq!(codes(&sound.transport)[params..], [code::PCM_SET_PARAMS, code::PCM_PREPARE, code::PCM_START, code::PCM_STOP, code::PCM_RELEASE]);
    assert_eq!(sound.played, 192_000);
    assert_eq!((sound.pending(), sound.dropped, sound.running()), (0, 0, false));
    // A device that plays: never asked whether it has gone wrong.
    assert!(sound.transport.asked.is_empty());
}

#[test]
fn nothing_starts_before_the_lead_and_a_short_sound_starts_at_its_drain() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    assert_eq!(sound.feed(&tone(960 + 100)), 960 + 100);
    assert!(!codes(&sound.transport).contains(&code::PCM_START), "one period: under the lead");
    assert_eq!(sound.feed(&tone(860)), 860);
    assert!(codes(&sound.transport).contains(&code::PCM_START), "two periods: started");
    // 3 ms and an odd byte of 44.1 kHz mono: padded to a whole frame,
    // played at the drain.
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.start(44100, 1, 16).unwrap();
    let samples = tone(265);
    play(&mut sound, &samples).expect("played");
    assert_eq!(sound.transport.heard_total.len(), 266);
    assert_eq!(&sound.transport.heard_total[..265], &samples[..]);
    assert_eq!(sound.transport.heard_total[265], 0);
    assert_eq!(sound.played, 266);
}

#[test]
fn a_device_that_never_plays_holds_at_most_eight_periods_and_the_drain_gives_up_in_time() {
    let mut sim = Sim::qemu();
    sim.plays_per_pause = 0;
    let mut sound = Sound::new(sim, 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    // Eight periods (40 ms) with the device, and a ninth staged: no more taken.
    assert_eq!(PERIODS, 8);
    assert_eq!(sound.feed(&tone(100_000)), 9 * 960);
    assert_eq!(sound.feed(&tone(10)), 0);
    assert_eq!(sound.transport.tx.len(), PERIODS);
    let before = sound.transport.time;
    assert_eq!(sound.drain(), Err(Failure::Device));
    assert!(sound.transport.time - before <= DRAIN_WAIT + STOP_WAIT + 2);
    // RELEASE gave the buffers back: nothing left with the device.
    assert!(!sound.running());
    assert!(sound.transport.tx.is_empty());
}

#[test]
fn what_the_device_gives_back_is_checked_and_a_lie_never_underflows() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    sound.feed(&tone(3 * 960));
    // A buffer back with a used length of 3, one with IO_ERR: failures.
    sound.transport.tx.pop_front();
    sound.transport.played_back.push_back((3, ok_status()));
    assert_eq!(sound.poll(), Err(Failure::Device));
    let mut bad = [0u8; PCM_STATUS];
    bad[0..4].copy_from_slice(&code::S_IO_ERR.to_le_bytes());
    sound.transport.tx.pop_front();
    sound.transport.played_back.push_back((8, bad));
    assert_eq!(sound.poll(), Err(Failure::Device));
    assert_eq!(sound.dropped, 2);
    // Ten buffers back, where one was given: nine dropped, none counted.
    sound.transport.tx.clear();
    for _ in 0..10 {
        sound.transport.played_back.push_back((8, ok_status()));
    }
    let _ = sound.poll();
    assert_eq!(sound.dropped, 11);
    assert_eq!(sound.pending(), 0);
    assert_eq!(sound.played, 3 * 960);
}

#[test]
fn events_are_read_by_their_ids_and_bad_ones_dropped() {
    let mut sim = Sim::qemu();
    sim.jacks = std::vec![false, false];
    let mut sound = Sound::new(sim, 2, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    let ev = |code: u32, id: u32| {
        let mut bytes = [0u8; EVENT_SIZE];
        bytes[0..4].copy_from_slice(&code.to_le_bytes());
        bytes[4..8].copy_from_slice(&id.to_le_bytes());
        (8u32, bytes)
    };
    let events = [
        ev(code::EVENT_PCM_XRUN, 0),              // ours: an underrun
        ev(code::EVENT_PCM_XRUN, 1),              // the input's: nothing
        ev(code::EVENT_PCM_PERIOD_ELAPSED, 0),    // nothing
        ev(code::EVENT_JACK_CONNECTED, 1),        // jack 1 in
        ev(code::EVENT_JACK_CONNECTED, 2),        // no jack 2: dropped
        ev(code::EVENT_PCM_XRUN, 99),             // no stream 99: dropped
        ev(0xDEAD, 0),                            // no such event: dropped
        (7, ev(code::EVENT_JACK_CONNECTED, 0).1), // short: dropped
        ev(code::EVENT_JACK_CONNECTED, 0),
        ev(code::EVENT_JACK_DISCONNECTED, 1),
    ];
    sound.transport.events.extend(events);
    sound.poll().unwrap();
    assert_eq!((sound.underruns, sound.jacks, sound.dropped), (1, 0b01, 4));
    // Random events: no panic, no jack past the known ones.
    let mut x: u64 = 12345;
    for _ in 0..50_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mut bytes = x.to_le_bytes();
        if x % 3 == 0 {
            bytes[1] = 0x10;
            bytes[0] = (x >> 8) as u8 & 1;
        }
        sound.transport.events.push_back(((x >> 32) as u32 % 12, bytes));
        let _ = sound.poll();
    }
    assert!(sound.jacks < 4);
}

#[test]
fn what_the_stream_cannot_take_is_refused_before_the_device_is_asked() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    let asked = sound.transport.requests.len();
    assert_eq!(sound.start(48000, 3, 16), Err(Failure::Unsupported));
    assert_eq!(sound.start(48000, 2, 8), Err(Failure::Unsupported));
    assert_eq!(sound.start(12345, 2, 16), Err(Failure::Unsupported));
    assert_eq!(sound.start(384000, 2, 16), Err(Failure::Unsupported), "over RATE_MAX");
    assert_eq!(sound.transport.requests.len(), asked);
    // The device saying no: as it says.
    sound.transport.fail.push((code::PCM_SET_PARAMS, code::S_NOT_SUPP));
    assert_eq!(sound.start(48000, 2, 16), Err(Failure::Unsupported));
    sound.transport.fail = std::vec![(code::PCM_SET_PARAMS, code::S_IO_ERR)];
    assert_eq!(sound.start(48000, 2, 16), Err(Failure::Device));
    sound.transport.fail = std::vec![(code::PCM_PREPARE, code::S_BAD_MSG)];
    assert_eq!(sound.start(48000, 2, 16), Err(Failure::Device));
    assert!(!sound.running());
    // 24 bits go as S32; at 192 kHz, the largest played period: half
    // PERIOD_MAX (a recording's 10 ms), and the lead two of them.
    sound.transport.fail.clear();
    sound.start(192000, 2, 24).unwrap();
    assert_eq!(sound.lead(), PERIOD_MAX as u64);
    // A START while playing ends the old stream first.
    sound.feed(&tone(3 * PERIOD_MAX));
    sound.start(48000, 2, 16).unwrap();
    let c = codes(&sound.transport);
    assert_eq!(c[c.len() - 4..], [code::PCM_STOP, code::PCM_RELEASE, code::PCM_SET_PARAMS, code::PCM_PREPARE]);
}

/// A receive buffer as a device fills it: `data`, then the status right
/// after it; the area as long as a period and its status.
fn filled(period: usize, data: &[u8], status: u32) -> (u32, Vec<u8>) {
    let mut area = std::vec![0xEEu8; period + PCM_STATUS];
    area[..data.len()].copy_from_slice(data);
    area[data.len()..data.len() + 4].copy_from_slice(&status.to_le_bytes());
    ((data.len() + PCM_STATUS) as u32, area)
}

#[test]
fn recording_takes_what_the_input_brings_in_order_and_offers_each_buffer_again() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.record(48000, 2, 16).expect("recording");
    let c = codes(&sound.transport);
    assert_eq!(c[c.len() - 3..], [code::PCM_SET_PARAMS, code::PCM_PREPARE, code::PCM_START]);
    assert!(sound.transport.requests[sound.transport.requests.len() - 3..].iter().all(|r| r.1 == 1), "the input stream");
    assert_eq!(sound.transport.rx.len(), PERIODS_IN);
    let period = 1920;
    let first = tone(period);
    let second: Vec<u8> = tone(period).iter().map(|b| b ^ 0x5A).collect();
    sound.transport.recorded.push_back(filled(period, &first, code::S_OK));
    sound.transport.recorded.push_back(filled(period, &second, code::S_OK));
    let mut out = std::vec![0u8; 3000];
    assert_eq!(sound.take(&mut out), Ok(3000));
    assert_eq!(&out[..period], &first[..]);
    assert_eq!(&out[period..], &second[..3000 - period]);
    assert_eq!(sound.take(&mut out), Ok(2 * period - 3000), "the rest");
    assert_eq!(sound.take(&mut out), Ok(0), "nothing new");
    assert_eq!(sound.transport.rx.len(), PERIODS_IN, "each buffer offered again");
    // The stop: QEMU gives a buffer back short, its status inside the
    // data area - read there.
    sound.transport.recorded.push_back(filled(period, &tone(100), code::S_OK));
    sound.record_poll().unwrap();
    assert_eq!(sound.take(&mut out), Ok(100));
    assert_eq!(sound.record_stop(), (2 * period as u64 + 100, 0));
    let c = codes(&sound.transport);
    assert_eq!(c[c.len() - 2..], [code::PCM_STOP, code::PCM_RELEASE]);
    assert!(!sound.recording());
    assert_eq!(sound.dropped, 0);
}

#[test]
fn a_recorded_buffer_that_lies_brings_nothing_and_never_reads_past_its_area() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.record(48000, 2, 16).unwrap();
    let period = 1920;
    let mut bad_status = filled(period, &tone(64), code::S_IO_ERR);
    let mut status_elsewhere = filled(period, &tone(64), code::S_OK);
    // OK written at the period's end, but used says 64 + 8: wrong place.
    status_elsewhere.1[64..68].copy_from_slice(&[0; 4]);
    status_elsewhere.1[period..period + 4].copy_from_slice(&code::S_OK.to_le_bytes());
    let lies = [
        (3u32, std::vec![0u8; period + PCM_STATUS]),            // shorter than a status
        (1_000_000, std::vec![0u8; period + PCM_STATUS]),       // longer than its area
        ((period + PCM_STATUS + 1) as u32, std::vec![0u8; period + PCM_STATUS]),
        bad_status.clone(),
        status_elsewhere,
    ];
    for lie in lies {
        sound.transport.recorded.push_back(lie);
        assert_eq!(sound.record_poll(), Err(Failure::Device));
    }
    let mut out = std::vec![0u8; 100];
    assert_eq!(sound.take(&mut out), Ok(0), "nothing kept from any of them");
    assert_eq!(sound.dropped, 5);
    // A buffer back that was never offered.
    sound.record_stop();
    bad_status.1[64..68].copy_from_slice(&code::S_OK.to_le_bytes());
    sound.transport.recorded.push_back(bad_status);
    let _ = sound.record_poll();
    assert_eq!(sound.dropped, 6);
    // Random used lengths and areas: never a panic, never more kept
    // than the ring.
    sound.record(48000, 2, 16).unwrap();
    let mut x: u64 = 777;
    let mut kept = 0u64;
    for _ in 0..20_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let used = (x % (period as u64 + 20)) as u32;
        let mut area: Vec<u8> = (0..(period + PCM_STATUS)).map(|n| (x >> (n % 56)) as u8).collect();
        if x % 2 == 0 && (PCM_STATUS..=period + PCM_STATUS).contains(&(used as usize)) {
            let at = used as usize - PCM_STATUS;
            area[at..at + 4].copy_from_slice(&code::S_OK.to_le_bytes());
            kept += u64::from(used) - PCM_STATUS as u64;
        }
        sound.transport.recorded.push_back((used, area));
        let _ = sound.record_poll();
    }
    let (recorded, lost) = sound.record_stop();
    assert_eq!(recorded, kept, "exactly what was well formed");
    assert_eq!(lost, kept.saturating_sub(RING as u64), "the ring kept its newest RING bytes");
}

#[test]
fn what_is_not_taken_in_time_is_lost_oldest_first_and_counted() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.record(48000, 2, 16).unwrap();
    let period = 1920;
    let periods = RING / period + 3;
    for n in 0..periods {
        sound.transport.recorded.push_back(filled(period, &std::vec![n as u8; period], code::S_OK));
        sound.record_poll().unwrap();
    }
    let total = (periods * period) as u64;
    let mut out = std::vec![0u8; RING + 10];
    assert_eq!(sound.take(&mut out), Ok(RING));
    // The newest RING bytes: the last period's last.
    assert_eq!(out[RING - 1], (periods - 1) as u8);
    assert_eq!(out[0], ((total as usize - RING) / period) as u8);
    assert_eq!(sound.record_stop(), (total, total - RING as u64));
}

#[test]
fn recording_without_an_input_or_in_a_form_it_does_not_take_is_refused() {
    let mut sim = Sim::qemu();
    sim.streams.truncate(1);
    let mut sound = Sound::new(sim, 0, 1).expect("found");
    assert_eq!(sound.record(48000, 2, 16), Err(Failure::NoInput));
    let mut out = [0u8; 8];
    assert_eq!(sound.take(&mut out), Err(Failure::NoInput));
    assert_eq!(sound.record_stop(), (0, 0));
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    assert_eq!(sound.record(48000, 4, 16), Err(Failure::Unsupported));
    assert_eq!(sound.record(48000, 2, 12), Err(Failure::Unsupported));
    sound.transport.fail.push((code::PCM_START, code::S_IO_ERR));
    assert_eq!(sound.record(48000, 2, 16), Err(Failure::Device));
    assert!(!sound.recording());
    // Recording and playing at once: two streams, each its own.
    sound.transport.fail.clear();
    sound.record(48000, 2, 24).unwrap();
    sound.start(48000, 2, 16).unwrap();
    assert!(sound.recording() && sound.running());
}

#[test]
fn a_device_that_stops_is_asked_after_a_second_and_given_up_on_after_two() {
    // virtio-reset-2: before it, the driver's loop waited for ever here.
    let mut sim = Sim::qemu();
    sim.plays_per_pause = 0;
    let mut sound = Sound::new(sim, 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    let start = sound.transport.time;
    assert_eq!(sound.feed_all(&tone(100_000)), Err(Failure::Device));
    assert_eq!(sound.transport.time - start, FEED_WAIT);
    // Asked at one second, and at two: never before, never more.
    let asked: Vec<u64> = sound.transport.asked.iter().map(|at| at - start).collect();
    assert_eq!(asked, std::vec![GONE_WRONG_AFTER, 2 * GONE_WRONG_AFTER]);
    // What it held is still its: a stop gives it back.
    assert_eq!(sound.transport.tx.len(), PERIODS);
    sound.stop();
    assert!(!sound.running());
}

#[test]
fn a_device_that_says_it_needs_a_reset_is_found_broken_at_the_first_ask() {
    let mut sim = Sim::qemu();
    sim.plays_per_pause = 0;
    sim.needs_reset = true;
    let mut sound = Sound::new(sim, 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    let start = sound.transport.time;
    assert_eq!(sound.feed_all(&tone(100_000)), Err(Failure::Broken));
    assert_eq!(sound.transport.time - start, GONE_WRONG_AFTER);
    assert_eq!(sound.transport.asked.len(), 1);
    // A drain that fails asks too: Broken, not Device.
    let mut sim = Sim::qemu();
    sim.plays_per_pause = 0;
    let mut sound = Sound::new(sim, 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    sound.feed(&tone(3 * 960));
    sound.transport.needs_reset = true;
    assert_eq!(sound.drain(), Err(Failure::Broken));
}

#[test]
fn a_slow_device_that_keeps_playing_is_waited_for_and_each_stretch_counts_alone() {
    // A buffer back every 1.5 s: each stretch is over GONE_WRONG_AFTER
    // (asked once, it says no) but under FEED_WAIT, and each buffer back
    // starts the count again - so all of it is played.
    let mut sim = Sim::qemu();
    sim.play_every = 150;
    let mut sound = Sound::new(sim, 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    // Twice what the device holds: the feed waits.
    let samples = tone(2 * PERIODS * 960);
    assert_eq!(sound.feed_all(&samples), Ok(()));
    assert!(!sound.transport.asked.is_empty());
    // Each ask a second after the last progress - the buffer back at a
    // multiple of 150, or the piece taken in its place a tick later: the
    // count starts again at each, the asks' too.
    for &at in &sound.transport.asked {
        assert!((GONE_WRONG_AFTER..=GONE_WRONG_AFTER + 1).contains(&(at % 150)), "asked at {at}: {:?}", sound.transport.asked);
    }
    // Every byte taken.
    assert_eq!(sound.pending() as usize + sound.played as usize, samples.len());
}

#[test]
fn a_bad_status_ends_feed_all_at_once_and_nothing_is_fed_for_nothing() {
    let mut sound = Sound::new(Sim::qemu(), 0, 2).expect("found");
    sound.start(48000, 2, 16).unwrap();
    assert_eq!(sound.feed_all(&[]), Ok(()));
    sound.feed(&tone(3 * 960));
    sound.transport.tx.pop_front();
    sound.transport.played_back.push_back((3, ok_status()));
    let start = sound.transport.time;
    assert_eq!(sound.feed_all(&tone(10 * 960)), Err(Failure::Device));
    assert_eq!(sound.transport.time, start, "no wait before the failure was seen");
}
