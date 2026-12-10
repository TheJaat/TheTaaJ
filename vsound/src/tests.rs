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
    pub recorded: VecDeque<(u32, Vec<u8>, [u8; PCM_STATUS])>,
    pub events: VecDeque<(u32, [u8; EVENT_SIZE])>,
    pub time: u64,
    /// Each pause, the device plays this many of the buffers it holds.
    pub plays_per_pause: usize,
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

    fn heard(&mut self, into: &mut [u8]) -> Option<(u32, [u8; PCM_STATUS])> {
        let (used, bytes, status) = self.recorded.pop_front()?;
        let n = bytes.len().min(into.len());
        into[..n].copy_from_slice(&bytes[..n]);
        Some((used, status))
    }

    fn event(&mut self) -> Option<(u32, [u8; EVENT_SIZE])> {
        self.events.pop_front()
    }

    fn pause(&mut self) {
        self.time += 1;
        for _ in 0..self.plays_per_pause {
            self.play_one();
        }
    }

    fn ticks(&mut self) -> u64 {
        self.time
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
