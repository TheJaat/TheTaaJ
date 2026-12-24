//! A TCP connection (net/src/tcp.rs) driven by a hostile peer: any
//! segment it likes, in any order, against a program writing, reading,
//! closing and aborting, with the clock jumping. `net_wire` fuzzes the
//! segment's parser; this fuzzes what a connection does with what was
//! parsed - the state machine, the windows, reassembly, SACK,
//! retransmission.
//!
//! Not only crashes: both byte streams are checked. Every payload byte
//! the peer sends is the low byte of its own sequence number, so what
//! the connection hands the program must count up by one across every
//! read and peek - a gap, an overlap or a byte delivered twice breaks
//! the count. What the program writes follows the same rule from our
//! side, so every segment the connection sends must carry the bytes its
//! sequence number says.
//!
//! The input: a first byte for the set-up, then steps.
//! - Set-up: bit 0 accept (a SYN from the peer first) or connect; bit 1
//!   offer K35's options (connect) or put them in the peer's SYN
//!   (accept); bits 2-3 the buffers' sizes; bits 4-7 move the starting
//!   numbers, which sit just below 2^32 so they wrap early.
//! - Each step's first byte, modulo 9: 0 a segment from the peer; 1 the
//!   program writes; 2 reads; 3 peeks then consumes part; 4 the clock
//!   moves on; 5 close; 6 shutdown; 7 abort; 8 an ICMP error.
//!
//! The peer's sequence and acknowledgment numbers are given relative
//! to what the connection last said it expects and last sent, so the
//! fuzzer gets past "not for this connection" into the rest.
#![no_main]
use net::tcp::{Buffers, Connection, State};
use net::wire::tcp::{Options, Segment, ACK, FIN, RST, SACK_MAX, SYN};

const SIZES: [Buffers; 4] = [
    Buffers { send: 16 * 1024, receive: 16 * 1024 },
    Buffers { send: 1024, receive: 1024 },
    Buffers { send: 64 * 1024, receive: 4096 },
    Buffers { send: 3000, receive: 700 },
];

/// The byte at sequence number `n`, either way.
fn byte(n: u32) -> u8 {
    n as u8
}

struct Input<'a> {
    data: &'a [u8],
}

impl Input<'_> {
    fn u8(&mut self) -> Option<u8> {
        let (&first, rest) = self.data.split_first()?;
        self.data = rest;
        Some(first)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
}

/// What the harness knows of the connection from outside, and checks.
struct Model {
    /// The peer's next number, as the connection last acknowledged it.
    peer_next: u32,
    /// Past the last number the connection sent.
    our_next: u32,
    /// The next byte the program should be handed, once known.
    expect: Option<u8>,
    /// Bytes the program has written so far (their numbers follow iss).
    written: u32,
    iss: u32,
    receive: usize,
}

impl Model {
    /// Bytes handed to the program: each the one after the last.
    fn delivered(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if let Some(e) = self.expect {
                assert_eq!(b, e, "a byte out of order, missing or twice in what the program was handed");
            }
            self.expect = Some(b.wrapping_add(1));
        }
    }
}

/// Everything the connection wants to send, taken and checked.
fn drain(c: &mut Connection, now: u64, model: &mut Model) {
    let mut payload = vec![0u8; 64 * 1024];
    for _ in 0..64 {
        let Some(out) = c.poll(now, &mut payload) else { return };
        assert!(out.payload <= payload.len());
        // The data's first number: after the SYN's own, if there is one.
        let first = out.sequence.wrapping_add(u32::from(out.flags & SYN != 0));
        for (j, &b) in payload[..out.payload].iter().enumerate() {
            assert_eq!(b, byte(first.wrapping_add(j as u32)), "a segment carries bytes its sequence number does not say");
        }
        // Never a byte the program did not write.
        if out.payload > 0 {
            let start = first.wrapping_sub(model.iss.wrapping_add(1));
            assert!(
                start.wrapping_add(out.payload as u32) <= model.written,
                "sent bytes past what was written ({start} + {} > {})",
                out.payload,
                model.written
            );
        }
        if out.flags & RST == 0 {
            let end = first.wrapping_add(out.payload as u32).wrapping_add(u32::from(out.flags & FIN != 0));
            if end.wrapping_sub(model.our_next) as i32 > 0 {
                model.our_next = end;
            }
            if out.flags & ACK != 0 {
                model.peer_next = out.acknowledgment;
            }
        }
    }
}

fn segment_from<'a>(input: &mut Input<'_>, model: &Model, buffer: &'a mut Vec<u8>) -> Option<Segment<'a>> {
    let flags = input.u8()?;
    let sequence = model.peer_next.wrapping_add(input.i16()? as u32);
    let acknowledgment = model.our_next.wrapping_add(input.i16()? as u32);
    let window = input.u16()?;
    let length = usize::from(input.u8()?) * 4;
    let wanted = input.u8()?;
    let mut options = Options::NONE;
    let mss = if wanted & 1 != 0 { Some(input.u16()?) } else { None };
    if wanted & 2 != 0 {
        options.window_scale = Some(input.u8()?);
    }
    options.sack_permitted = wanted & 4 != 0;
    if wanted & 8 != 0 {
        options.timestamps = Some((u32::from(input.u16()?), u32::from(input.u16()?)));
    }
    let blocks = usize::from((wanted >> 4) & 7).min(SACK_MAX);
    for block in options.sack.iter_mut().take(blocks) {
        let from = model.our_next.wrapping_add(input.i16()? as u32);
        *block = (from, from.wrapping_add(u32::from(input.u16()?)));
    }
    options.sack_count = blocks as u8;
    // The payload: each byte its own number's, from the first after a SYN.
    let first = sequence.wrapping_add(u32::from(flags & SYN != 0));
    buffer.clear();
    buffer.extend((0..length as u32).map(|j| byte(first.wrapping_add(j))));
    Some(Segment { source_port: 80, destination_port: 49152, sequence, acknowledgment, flags, window, mss, options, payload: buffer })
}

fn run(data: &[u8]) -> Option<()> {
    let mut input = Input { data };
    let setup = input.u8()?;
    let buffers = SIZES[usize::from((setup >> 2) & 3)];
    let shift = u32::from(setup >> 4) * 977;
    let iss = 0xFFFF_FF00u32.wrapping_add(shift);
    let peer_iss = 0xFFFF_F000u32.wrapping_add(shift * 3);
    let mut now = 1000u64;
    let mut model = Model { peer_next: peer_iss, our_next: iss, expect: None, written: 0, iss, receive: buffers.receive };
    let offer = setup & 2 != 0;
    let mut c = if setup & 1 != 0 {
        let mut options = Options::NONE;
        if offer {
            options.window_scale = Some(7);
            options.sack_permitted = true;
            options.timestamps = Some((1, 0));
        }
        let syn = Segment { source_port: 80, destination_port: 49152, sequence: peer_iss, acknowledgment: 0, flags: SYN, window: 65535, mss: Some(1460), options, payload: &[] };
        // The first byte the program is handed is the one after the SYN.
        model.expect = Some(byte(peer_iss.wrapping_add(1)));
        model.peer_next = peer_iss.wrapping_add(1);
        Connection::accept(iss, &syn, buffers)
    } else {
        Connection::connect_with(iss, buffers, offer)
    };
    drain(&mut c, now, &mut model);
    let mut scratch = Vec::new();
    let mut read = vec![0u8; 8192];
    let mut writes = vec![0u8; 4096];
    for _ in 0..256 {
        match input.u8()? % 9 {
            0 => {
                let s = segment_from(&mut input, &model, &mut scratch)?;
                c.segment(&s, now);
            }
            1 => {
                let n = usize::from(input.u8()?) * 16;
                for (j, b) in writes[..n].iter_mut().enumerate() {
                    *b = byte(iss.wrapping_add(1).wrapping_add(model.written).wrapping_add(j as u32));
                }
                let took = c.write(&writes[..n]);
                assert!(took <= n);
                model.written = model.written.wrapping_add(took as u32);
            }
            2 => {
                let n = usize::from(input.u8()?) * 32;
                let got = c.read(&mut read[..n]);
                assert!(got <= n);
                model.delivered(&read[..got]);
            }
            3 => {
                let n = usize::from(input.u8()?) * 32;
                let got = c.peek(&mut read[..n]);
                assert!(got <= n && got <= c.readable());
                // Peeking hands nothing over: only what is consumed counts.
                let keep = got.min(usize::from(input.u8()?));
                model.delivered(&read[..keep]);
                c.consume(keep);
            }
            4 => {
                now += u64::from(input.u16()?);
                c.tick(now);
            }
            5 => c.close(now),
            6 => c.shutdown(),
            7 => c.abort(),
            _ => {
                let sequence = model.our_next.wrapping_add(input.i16()? as u32);
                let refused = input.u8()? & 1 != 0;
                let _ = c.icmp_error(sequence, refused);
            }
        }
        assert!(c.readable() <= model.receive, "more held for the program than its receive buffer");
        drain(&mut c, now, &mut model);
        if c.state() == State::Closed {
            // Closed stays closed, and says nothing more.
            c.tick(now + 120_000);
            assert!(c.poll(now + 120_000, &mut read).is_none_or(|out| out.flags & RST != 0));
        }
    }
    Some(())
}

fuzz::fuzz_target!(|data: &[u8]| {
    let _ = run(data);
});
