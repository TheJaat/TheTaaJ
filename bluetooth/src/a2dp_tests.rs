//! A2DP's source (k219-a2dp-1): against the sink's acceptor (`avdtp`),
//! as the simulated headset runs it, over channels made here: the
//! stream agreed, opened, started and stopped; the headset's own
//! commands; what goes wrong; and the sound sent, paced and heard.

use super::*;
use crate::avdtp::{error, Acceptor, Event, StreamState};
use crate::sbc::{Decoder, Mode};
use std::collections::VecDeque;
use std::vec::Vec;

const SIGNALLING: u16 = 0x40;
const TRANSPORT: u16 = 0x41;
const MTU: u16 = 672;
const HEADSET: Sbc = Sbc { rates: 0b0011, modes: 0b1111, blocks: 0b1111, subbands: 0b11, allocations: 0b11, min_bitpool: 2, max_bitpool: 53 };

#[derive(Clone, Debug, PartialEq)]
enum Said {
    Connect(u16),
    Send(u16, Vec<u8>),
    Disconnect(u16),
    Ready(Ready),
    Started,
    Suspended,
    Closed,
    Failed(Why),
}

fn said(o: Out) -> Said {
    match o {
        Out::Connect(psm) => Said::Connect(psm),
        Out::Send { cid, payload } => Said::Send(cid, payload.to_vec()),
        Out::Disconnect(cid) => Said::Disconnect(cid),
        Out::Ready(r) => Said::Ready(r),
        Out::Started => Said::Started,
        Out::Suspended => Said::Suspended,
        Out::Closed => Said::Closed,
        Out::Failed(w) => Said::Failed(w),
    }
}

/// A source and a headset, the channels between them made at once.
struct Pair {
    source: Source,
    sink: Acceptor,
    /// What the source said that is not a frame on the signalling
    /// channel (those go to the headset).
    said: Vec<Said>,
    events: Vec<Event>,
    /// The headset's answers it has not sent yet (`hold`).
    held: VecDeque<Vec<u8>>,
    hold: bool,
    /// The headset refuses the stream's channel.
    refuse_transport: bool,
    now: u64,
    /// A2DP sinks seen as more than one: these SEPs, before its own.
    extra_seps: Vec<[u8; 2]>,
}

impl Pair {
    fn new(takes: Sbc) -> Pair {
        Pair { source: Source::new(), sink: Acceptor::new(1, takes), said: Vec::new(), events: Vec::new(), held: VecDeque::new(), hold: false, refuse_transport: false, now: 0, extra_seps: Vec::new() }
    }

    fn run(&mut self, call: &mut dyn FnMut(&mut Source, &mut dyn FnMut(Out))) {
        let mut outs = Vec::new();
        call(&mut self.source, &mut |o| outs.push(said(o)));
        self.handle(outs);
    }

    fn handle(&mut self, outs: Vec<Said>) {
        let mut queue: VecDeque<Said> = outs.into();
        while let Some(s) = queue.pop_front() {
            let mut more = Vec::new();
            match &s {
                Said::Connect(psm) => {
                    let opened = self.source.stream().is_none() && self.sink.state == StreamState::Open;
                    let now = self.now;
                    if opened && self.refuse_transport {
                        self.source.closed(0, *psm, now, &mut |o| more.push(said(o)));
                    } else {
                        let cid = if opened { TRANSPORT } else { SIGNALLING };
                        self.source.opened(cid, *psm, MTU, now, &mut |o| more.push(said(o)));
                    }
                    self.said.push(s.clone());
                }
                Said::Send(SIGNALLING, payload) => {
                    let mut answers = Vec::new();
                    if let Some(e) = self.sink.message(payload, &mut |a| answers.push(a.to_vec())) {
                        self.events.push(e);
                    }
                    // More SEPs than its own, in DISCOVER's answer.
                    if payload.get(1) == Some(&avdtp::signal::DISCOVER) {
                        for a in answers.iter_mut() {
                            let own = a.split_off(2);
                            for sep in &self.extra_seps {
                                a.extend_from_slice(sep);
                            }
                            a.extend_from_slice(&own);
                        }
                    }
                    for a in answers {
                        if self.hold {
                            self.held.push_back(a);
                        } else {
                            let now = self.now;
                            self.source.data(SIGNALLING, &a, now, &mut |o| more.push(said(o)));
                        }
                    }
                }
                _ => self.said.push(s.clone()),
            }
            queue.extend(more);
        }
    }

    /// The headset says something itself.
    fn headset_says(&mut self, message: &[u8]) -> Vec<Said> {
        let before = self.said.len();
        let mut outs = Vec::new();
        let now = self.now;
        self.source.data(SIGNALLING, message, now, &mut |o| outs.push(said(o)));
        let replies: Vec<Said> = outs.iter().filter(|s| matches!(s, Said::Send(SIGNALLING, _))).cloned().collect();
        let rest: Vec<Said> = outs.into_iter().filter(|s| !matches!(s, Said::Send(SIGNALLING, _))).collect();
        self.handle(rest);
        let mut all = replies;
        all.extend(self.said[before..].iter().cloned());
        all
    }

    fn ready(takes: Sbc) -> Pair {
        let mut p = Pair::new(takes);
        p.run(&mut |s, o| s.start(0, o));
        assert!(p.source.is_ready(), "{:?}", p.said);
        p
    }
}

fn message(label: u8, kind: Kind, signal: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = [0u8; 32];
    let n = avdtp::write(Header { label, kind, signal }, payload, &mut out);
    out[..n].to_vec()
}

#[test]
fn a_stream_is_agreed_opened_started_and_closed() {
    let mut p = Pair::new(HEADSET);
    p.run(&mut |s, o| s.start(0, o));
    let config = Config::high_quality(48_000);
    assert_eq!(p.said, [Said::Connect(PSM_AVDTP), Said::Connect(PSM_AVDTP), Said::Ready(Ready { config, mtu: MTU })]);
    assert_eq!(p.events, [Event::Configured(config), Event::Opened]);
    assert_eq!(p.source.stream(), Some((TRANSPORT, Ready { config, mtu: MTU })));
    p.said.clear();
    p.run(&mut |s, o| assert!(s.play(0, o)));
    assert_eq!(p.said, [Said::Started]);
    assert_eq!(p.sink.state, StreamState::Streaming);
    assert!(p.source.is_streaming());
    p.said.clear();
    p.run(&mut |s, o| s.pause(0, o));
    assert_eq!((p.said.clone(), p.sink.state), (std::vec![Said::Suspended], StreamState::Open));
    p.said.clear();
    p.run(&mut |s, o| s.stop(0, o));
    assert_eq!(p.said, [Said::Disconnect(TRANSPORT), Said::Disconnect(SIGNALLING), Said::Closed]);
    assert!(p.source.is_over());
    assert_eq!(p.events.last(), Some(&Event::Closed));
}

#[test]
fn the_sink_that_takes_sbc_is_chosen() {
    // A source SEP, a video sink and a sink in use come first: skipped,
    // never asked.
    let mut p = Pair::new(HEADSET);
    p.extra_seps = std::vec![[5 << 2, 0x00], [6 << 2, 0x18], [7 << 2 | 2, 0x08]];
    p.run(&mut |s, o| s.start(0, o));
    assert!(p.source.is_ready());
    // An audio sink that is not this headset's SEP: asked, rejected (it
    // does not exist), the next one asked.
    let mut p = Pair::new(HEADSET);
    p.extra_seps = std::vec![[9 << 2, 0x08]];
    p.run(&mut |s, o| s.start(0, o));
    assert!(p.source.is_ready(), "{:?}", p.said);
    // 44.1 kHz and bitpool 35 at most: what is set.
    let mut p = Pair::new(Sbc { rates: 0b0010, max_bitpool: 35, ..HEADSET });
    p.run(&mut |s, o| s.start(0, o));
    let ready = p.source.stream().unwrap().1;
    assert_eq!((ready.config.rate, ready.config.bitpool, ready.config.mode), (44_100, 35, Mode::JointStereo));
}

#[test]
fn no_sink_and_no_sbc_end_it() {
    // Only a source SEP.
    let mut p = Pair::new(HEADSET);
    p.sink.sep.sink = false;
    p.run(&mut |s, o| s.start(0, o));
    assert_eq!(p.said.last(), Some(&Said::Failed(Why::NoSink)));
    assert!(p.said.contains(&Said::Disconnect(SIGNALLING)));
    // A sink with nothing SBC has that this host makes.
    let mut p = Pair::new(Sbc { rates: 0, ..HEADSET });
    p.run(&mut |s, o| s.start(0, o));
    assert_eq!(p.said.last(), Some(&Said::Failed(Why::NoSbc)));
    // The signalling channel refused (the device serves no AVDTP).
    let mut source = Source::new();
    let mut outs = Vec::new();
    source.start(0, &mut |o| outs.push(said(o)));
    source.closed(0, PSM_AVDTP, 0, &mut |o| outs.push(said(o)));
    assert_eq!(outs, [Said::Connect(PSM_AVDTP), Said::Failed(Why::Closed)]);
    // The stream's channel refused.
    let mut p = Pair::new(HEADSET);
    p.refuse_transport = true;
    p.run(&mut |s, o| s.start(0, o));
    assert_eq!(p.said.last(), Some(&Said::Failed(Why::Closed)));
    assert!(p.source.is_over());
}

#[test]
fn an_unanswered_command_times_out() {
    let mut p = Pair::new(HEADSET);
    p.hold = true;
    p.run(&mut |s, o| s.start(0, o));
    p.run(&mut |s, o| s.tick(ANSWER_MS, o));
    assert!(!p.source.is_over(), "not yet");
    p.run(&mut |s, o| s.tick(ANSWER_MS + 1, o));
    assert_eq!(p.said.last(), Some(&Said::Failed(Why::TimedOut(avdtp::signal::DISCOVER))));
    // The late answer: dropped.
    let late = p.held.pop_front().unwrap();
    let mut outs = Vec::new();
    p.source.data(SIGNALLING, &late, 0, &mut |o| outs.push(said(o)));
    assert!(outs.is_empty());
}

#[test]
fn answers_not_awaited_are_dropped() {
    let mut p = Pair::new(HEADSET);
    p.hold = true;
    p.run(&mut |s, o| s.start(0, o));
    let answer = p.held.pop_front().unwrap();
    // The wrong label, then the wrong signal: dropped, still waiting.
    let mut wrong = answer.clone();
    wrong[0] ^= 0x10;
    let mut outs = Vec::new();
    p.source.data(SIGNALLING, &wrong, 0, &mut |o| outs.push(said(o)));
    let mut wrong = answer.clone();
    wrong[1] = avdtp::signal::OPEN;
    p.source.data(SIGNALLING, &wrong, 0, &mut |o| outs.push(said(o)));
    p.source.data(SIGNALLING, &[0x14, 0x01, 0x01], 0, &mut |o| outs.push(said(o)));
    p.source.data(0x55, &answer, 0, &mut |o| outs.push(said(o)));
    assert!(outs.is_empty());
    assert_eq!(p.source.counts().dropped, 4);
    // The right one: on it goes.
    p.hold = false;
    let mut outs = Vec::new();
    p.source.data(SIGNALLING, &answer, 0, &mut |o| outs.push(said(o)));
    p.handle(outs);
    assert!(p.source.is_ready());
}

#[test]
fn a_rejected_configuration_ends_it() {
    // The headset says it takes bitpool 53 but refuses anything past 40
    // (a buggy one): SET_CONFIGURATION rejected.
    let mut p = Pair::new(HEADSET);
    p.hold = true;
    p.run(&mut |s, o| s.start(0, o));
    for _ in 0..2 {
        let a = p.held.pop_front().unwrap();
        let mut outs = Vec::new();
        p.source.data(SIGNALLING, &a, 0, &mut |o| outs.push(said(o)));
        p.handle(outs);
    }
    // Now SET_CONFIGURATION is awaited: answer it with a reject.
    p.held.clear();
    let label = p.source.waiting.unwrap().label;
    let mut outs = Vec::new();
    p.source.data(SIGNALLING, &message(label, Kind::Reject, avdtp::signal::SET_CONFIGURATION, &[7, error::INVALID_MAXIMUM_BITPOOL]), 0, &mut |o| outs.push(said(o)));
    assert_eq!(outs.last(), Some(&Said::Failed(Why::Rejected { signal: avdtp::signal::SET_CONFIGURATION, error: error::INVALID_MAXIMUM_BITPOOL })));
}

#[test]
fn the_headsets_own_commands_are_answered() {
    let mut p = Pair::ready(HEADSET);
    // It discovers this host, and asks its capabilities.
    let replies = p.headset_says(&message(1, Kind::Command, avdtp::signal::DISCOVER, &[]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x12, 0x01, SEID << 2 | 2, 0x00])]);
    let replies = p.headset_says(&message(2, Kind::Command, avdtp::signal::GET_CAPABILITIES, &[SEID << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x22, 0x02, 1, 0, 7, 6, 0, 0, 0xFF, 0xFF, 2, 250])]);
    let replies = p.headset_says(&message(2, Kind::Command, avdtp::signal::GET_CAPABILITIES, &[9 << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x23, 0x02, error::BAD_ACP_SEID])]);
    // Its play button: START, accepted; then SUSPEND.
    let replies = p.headset_says(&message(3, Kind::Command, avdtp::signal::START, &[SEID << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x32, 0x07]), Said::Started]);
    assert!(p.source.is_streaming());
    let replies = p.headset_says(&message(4, Kind::Command, avdtp::signal::START, &[SEID << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x43, 0x07, SEID << 2, error::BAD_STATE])]);
    let replies = p.headset_says(&message(5, Kind::Command, avdtp::signal::SUSPEND, &[SEID << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x52, 0x09]), Said::Suspended]);
    // Configuring this host: refused. Not known: a general reject.
    let replies = p.headset_says(&message(6, Kind::Command, avdtp::signal::SET_CONFIGURATION, &[4, 4]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x63, 0x03, 0, error::SEP_IN_USE])]);
    let replies = p.headset_says(&message(7, Kind::Command, 0x30, &[]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x71, 0x30])]);
    // A bad ABORT: not answered. Its CLOSE (its power): accepted, closed.
    assert!(p.headset_says(&message(8, Kind::Command, avdtp::signal::ABORT, &[9 << 2])).is_empty());
    let replies = p.headset_says(&message(9, Kind::Command, avdtp::signal::CLOSE, &[SEID << 2]));
    assert_eq!(replies, [Said::Send(SIGNALLING, std::vec![0x92, 0x08]), Said::Disconnect(TRANSPORT), Said::Disconnect(SIGNALLING), Said::Closed]);
    assert_eq!(p.source.counts().answered, 10);
}

#[test]
fn a_channel_closed_under_the_stream_ends_it() {
    let mut p = Pair::ready(HEADSET);
    let mut outs = Vec::new();
    p.source.closed(TRANSPORT, PSM_AVDTP, 0, &mut |o| outs.push(said(o)));
    assert_eq!(outs, [Said::Disconnect(SIGNALLING), Said::Failed(Why::Closed)]);
    let mut p = Pair::ready(HEADSET);
    let mut outs = Vec::new();
    // Another PSM's channel: not its business.
    p.source.closed(0x50, crate::l2cap::PSM_SDP, 0, &mut |o| outs.push(said(o)));
    assert!(outs.is_empty());
    p.source.closed(SIGNALLING, PSM_AVDTP, 0, &mut |o| outs.push(said(o)));
    assert_eq!(outs, [Said::Disconnect(TRANSPORT), Said::Failed(Why::Closed)]);
    // A third channel: closed at once.
    let mut p = Pair::ready(HEADSET);
    let mut outs = Vec::new();
    p.source.opened(0x60, PSM_AVDTP, MTU, 0, &mut |o| outs.push(said(o)));
    assert_eq!(outs, [Said::Disconnect(0x60)]);
    assert!(p.source.is_ready());
}

#[test]
fn a_headset_that_opens_signalling_itself() {
    let mut source = Source::new();
    let mut outs = Vec::new();
    source.opened(SIGNALLING, PSM_AVDTP, MTU, 0, &mut |o| outs.push(said(o)));
    assert!(outs.is_empty());
    source.start(0, &mut |o| outs.push(said(o)));
    assert_eq!(outs, [Said::Send(SIGNALLING, std::vec![0x10, 0x01])], "DISCOVER on its channel, none asked for");
}

/// A tone, stereo, at `rate`.
fn tone(frames: usize, rate: u32) -> Vec<i16> {
    (0..frames).flat_map(|n| {
        let v = ((n as f64) * 2.0 * std::f64::consts::PI * 1000.0 / f64::from(rate)).sin() * 12000.0;
        [v as i16, (v / 2.0) as i16]
    }).collect()
}

#[test]
fn sound_is_sent_paced_and_heard() {
    let p = Pair::ready(HEADSET);
    let (cid, ready) = p.source.stream().unwrap();
    let mut streamer = Streamer::new(cid, ready).unwrap();
    let config = streamer.config();
    // 672 - 13 bytes: five frames of 119 a packet.
    assert_eq!(streamer.frames_per_packet(), 5);
    let pcm = tone(48_000, 48_000);
    let mut at = 0usize;
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let per = config.samples() * 2;
    // One second, in 10 ms steps.
    for now in (0..1000).step_by(10) {
        streamer.pump(now, false, &mut |buf| {
            if at + per > pcm.len() {
                return 0;
            }
            buf.copy_from_slice(&pcm[at..at + per]);
            at += per;
            config.samples()
        }, &mut |_| true, &mut |c, packet| {
            assert_eq!(c, TRANSPORT);
            packets.push(packet.to_vec());
            true
        });
        // Never more than the lead ahead of the clock (a packet's worth of
        // frames is the most sent at once).
        let sent_ms = streamer.frames as u64 * 128 * 1000 / 48_000;
        assert!(sent_ms <= now + LEAD_MS + 5 * 128 * 1000 / 48_000, "{now} ms: {sent_ms} ms sent");
        // And not behind it (while the tone lasts: a second of it).
        assert!(!(100..900).contains(&now) || sent_ms + 14 >= now + LEAD_MS, "{now} ms: {sent_ms} ms sent, behind");
    }
    // Every packet whole: RTP in order, timestamps in samples, frames
    // decoded to the tone.
    let mut decoder = Decoder::new();
    let mut heard: Vec<i16> = Vec::new();
    for (n, packet) in packets.iter().enumerate() {
        assert!(packet.len() <= usize::from(MTU));
        let (sequence, timestamp, frames, mut bytes) = avdtp::media::parse(packet).unwrap();
        assert_eq!(sequence, n as u16 + 1);
        assert_eq!(timestamp, (n * 5 * 128) as u32);
        assert_eq!(frames, 5);
        for _ in 0..frames {
            let mut out = [0i16; 256];
            let (_, used) = decoder.decode(bytes, &mut out).unwrap();
            heard.extend_from_slice(&out);
            bytes = &bytes[used..];
        }
        assert!(bytes.is_empty());
    }
    // The tone, 73 samples late.
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    for i in 1000..heard.len() / 2 {
        let want = f64::from(pcm[2 * (i - 73)]);
        signal += want * want;
        noise += (f64::from(heard[2 * i]) - want).powi(2);
    }
    assert!(10.0 * (signal / noise).log10() > 25.0);
}

#[test]
fn run_dry_the_pace_starts_again() {
    let p = Pair::ready(HEADSET);
    let (cid, ready) = p.source.stream().unwrap();
    let mut streamer = Streamer::new(cid, ready).unwrap();
    let per = 256;
    let mut have = 0usize;
    let mut sent = 0usize;
    let mut pump = |s: &mut Streamer, now: u64, have: &mut usize, draining: bool| {
        s.pump(now, draining, &mut |buf| {
            if *have == 0 {
                return 0;
            }
            *have -= 1;
            buf.fill(1000);
            128
        }, &mut |_| true, &mut |_, packet| {
            sent += usize::from(packet[12]);
            true
        });
    };
    pump(&mut streamer, 0, &mut have, false);
    assert_eq!(streamer.dry, 1, "nothing to send");
    // Silence for a second, then samples: not a second's burst - only
    // what is due from now.
    have = 1000;
    pump(&mut streamer, 1000, &mut have, false);
    let frames = streamer.frames;
    assert!(frames <= 5 * 6, "{frames}");
    let _ = per;
    // Draining: a partial packet goes.
    let mut few = 2usize;
    pump(&mut streamer, 1000, &mut few, true);
    assert_eq!(few, 0);
    // A send that fails: nothing more now.
    let mut streamer = Streamer::new(cid, ready).unwrap();
    let mut calls = 0;
    streamer.pump(500, false, &mut |buf| { buf.fill(0); 128 }, &mut |_| true, &mut |_, _| { calls += 1; false });
    assert_eq!(calls, 1);
    // An MTU that cannot hold a frame: no streamer.
    assert!(Streamer::new(cid, Ready { mtu: 100, ..ready }).is_none());
}

#[test]
fn without_room_nothing_is_encoded_and_the_frames_stay_due() {
    let p = Pair::ready(HEADSET);
    let (cid, ready) = p.source.stream().unwrap();
    let mut streamer = Streamer::new(cid, ready).unwrap();
    let mut taken = 0;
    let mut sent = Vec::new();
    streamer.pump(100, false, &mut |buf| { taken += 1; buf.fill(0); 128 }, &mut |bytes| { assert_eq!(bytes, 13 + 5 * 119); false }, &mut |_, _| true);
    assert_eq!((taken, streamer.frames), (0, 0));
    // Room again: what was due then is sent now, in whole packets.
    streamer.pump(100, false, &mut |buf| { taken += 1; buf.fill(0); 128 }, &mut |_| true, &mut |_, p| { sent.push(p.len()); true });
    // The clock started at the first call: the lead's 60 ms due, 22.5
    // frames - 23, of which four packets' 20 go.
    assert_eq!(streamer.frames, 20);
    assert!(sent.iter().all(|n| *n == 13 + 5 * 119));
}

/// A packet carries 15 frames at most (the payload header's four bits),
/// however large the channel's MTU.
#[test]
fn fifteen_frames_a_packet_at_most() {
    let config = sbc::Config { bitpool: 2, ..sbc::Config::high_quality(48_000) };
    let streamer = Streamer::new(0x40, Ready { config, mtu: 3000 }).unwrap();
    assert_eq!(streamer.frames_per_packet(), 15);
    let small = Streamer::new(0x40, Ready { config: sbc::Config::high_quality(48_000), mtu: 13 + 3 * 119 + 118 }).unwrap();
    assert_eq!(small.frames_per_packet(), 3);
    assert!(Streamer::new(0x40, Ready { config: sbc::Config::high_quality(48_000), mtu: 13 + 118 }).is_none());
}
