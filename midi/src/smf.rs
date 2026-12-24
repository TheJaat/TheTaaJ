//! A Standard MIDI File read (the MIDI Manufacturers Association's
//! "Standard MIDI Files 1.0", 1988/1996 - followed from that text, no
//! code from another reader).
//!
//! A file is chunks: "MThd" (the format, the number of tracks, the time
//! division) then "MTrk" chunks, each a list of events with a delta time
//! before each. Chunks of other types are stepped over, as the
//! specification asks. Events:
//!
//! - channel messages: a status byte 0x80-0xEF (its low four bits the
//!   channel) and one or two data bytes; "running status" lets a run of
//!   messages of one status leave the status byte out;
//! - SysEx (0xF0, 0xF7): a length, then that many bytes - stepped over;
//!   running status ends, as the specification says;
//! - meta events (0xFF): a type, a length, the data - the tempo (0x51)
//!   is kept, the end of the track (0x2F) ends it, the rest stepped over;
//!   running status carries on across them, as most players do (midi-2).
//!
//! The bytes are not trusted: every length is checked against what is
//! left, a variable-length number has at most four bytes, a data byte
//! must be below 0x80, the number of events kept is bounded - a file
//! that is not what it says is an `Error`, never a panic, a loop or an
//! allocation the file sizes.

use alloc::vec::Vec;

use crate::Error;

/// The most events kept from one file: 16 bytes each, 4 MiB. A long
/// piano piece is some tens of thousands.
pub const EVENTS_MOST: usize = 1 << 18;

/// The most `read` allocates (midi-2): the event list, reserved once at
/// its final size and never grown, and nothing else - the tracks are
/// merged in place, with no scratch (the stable sort of midi-1 could
/// take as much again). 4 MiB: with the file's own bytes (`play` holds
/// at most 4 MiB of them, freed before the song plays) the most a MIDI
/// file costs is 8 MiB. A host test measures it.
pub const READ_BYTES_MOST: usize = EVENTS_MOST * core::mem::size_of::<Event>();

/// The fewest bytes one kept event takes in a file: a delta time of at
/// least one byte and, with running status, at least one data byte (a
/// program change). So a file of N bytes keeps at most N / 2 events,
/// and the list is reserved at that (or `EVENTS_MOST`) before reading.
const EVENT_FILE_BYTES_FEWEST: usize = 2;

/// One thing a song does, at its time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A key pressed: channel, key, velocity (1-127; a velocity of 0 is
    /// read as `Off`, as the specification says).
    On(u8, u8, u8),
    /// A key let go: channel, key.
    Off(u8, u8),
    /// A controller moved: channel, controller, value.
    Control(u8, u8, u8),
    /// An instrument chosen: channel, program (0-127, General MIDI's).
    Program(u8, u8),
    /// The pitch bent: channel, -8192 to 8191 (0 none).
    Bend(u8, i16),
    /// The channel's pressure (aftertouch): channel, 0-127 (k242-midi-3).
    Pressure(u8, u8),
    /// One key's pressure (polyphonic aftertouch): channel, key, 0-127.
    KeyPressure(u8, u8, u8),
    /// A new tempo: microseconds a quarter note.
    Tempo(u32),
}

/// An event at its time, in ticks from the song's start.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Event {
    pub tick: u64,
    pub kind: Kind,
}

/// How ticks become time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Division {
    /// Ticks a quarter note; the tempo says how long a quarter is.
    Quarter(u16),
    /// SMPTE: frames a second (24, 25, 29 for 29.97 drop-frame, 30)
    /// and ticks a frame - time that no tempo changes.
    Smpte { fps: u8, ticks: u8 },
}

/// A file read: every track's events in one list, in time order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Song {
    /// 0 (one track) or 1 (tracks played together).
    pub format: u16,
    pub tracks: u16,
    pub division: Division,
    /// Sorted by tick; at one tick, in the order the tracks had them.
    pub events: Vec<Event>,
}

/// The bytes left of a chunk, read with every step checked.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8, Error> {
        let byte = *self.bytes.get(self.at).ok_or(Error::Truncated)?;
        self.at += 1;
        Ok(byte)
    }

    fn data(&mut self) -> Result<u8, Error> {
        let byte = self.byte()?;
        if byte >= 0x80 {
            return Err(Error::Corrupt("a status byte where a data byte belongs"));
        }
        Ok(byte)
    }

    /// A variable-length number: seven bits a byte, the top bit set on
    /// all but the last; at most four bytes (0x0FFFFFFF), as the
    /// specification bounds it.
    fn number(&mut self) -> Result<u32, Error> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = self.byte()?;
            value = value << 7 | u32::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Error::Corrupt("a variable-length number of more than four bytes"))
    }

    fn take(&mut self, length: u32) -> Result<&'a [u8], Error> {
        let length = usize::try_from(length).map_err(|_| Error::Truncated)?;
        let end = self.at.checked_add(length).filter(|&end| end <= self.bytes.len()).ok_or(Error::Truncated)?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

/// Is this the start of a Standard MIDI File?
pub fn is_midi(bytes: &[u8]) -> bool {
    bytes.starts_with(b"MThd")
}

/// A whole file read.
pub fn read(bytes: &[u8]) -> Result<Song, Error> {
    if !is_midi(bytes) {
        return Err(Error::NotMidi);
    }
    let mut file = Reader { bytes, at: 4 };
    let length = be32(file.take(4)?);
    if length < 6 {
        return Err(Error::Corrupt("a header chunk shorter than six bytes"));
    }
    // Longer headers are allowed: what this does not know is skipped.
    let header = file.take(length)?;
    let format = be16(&header[0..2]);
    let tracks = be16(&header[2..4]);
    let division = match be16(&header[4..6]) {
        0 => return Err(Error::Corrupt("a division of no ticks")),
        d if d & 0x8000 == 0 => Division::Quarter(d),
        d => {
            // The high byte is minus the frames a second.
            // Wrapping: 0x80 (-128) negated is no rate, refused below -
            // not an overflow.
            let fps = ((d >> 8) as u8 as i8).wrapping_neg() as u8;
            let ticks = d as u8;
            if !matches!(fps, 24 | 25 | 29 | 30) || ticks == 0 {
                return Err(Error::Corrupt("an SMPTE division that is no frame rate"));
            }
            Division::Smpte { fps, ticks }
        }
    };
    match format {
        0 if tracks != 1 => return Err(Error::Corrupt("format 0 with more or less than one track")),
        0 | 1 => {}
        // Format 2: independent songs, one a track - which one to play is
        // a choice this does not make.
        2 => return Err(Error::Unsupported("format 2 (independent sequences)")),
        _ => return Err(Error::Corrupt("an unknown format")),
    }
    // Reserved once, exactly: never grown, so never twice its size.
    let mut events = Vec::with_capacity((bytes.len() / EVENT_FILE_BYTES_FEWEST).min(EVENTS_MOST));
    // Each track's events are in time order already (its delta times
    // only add): a run, merged with the runs before it as it comes.
    let mut runs = Runs::default();
    let mut found = 0u16;
    while found < tracks && !file.done() {
        if file.bytes.len() - file.at < 8 {
            return Err(Error::Truncated);
        }
        let kind = file.take(4)?;
        let length = be32(file.take(4)?);
        let body = file.take(length)?;
        if kind != b"MTrk" {
            continue;
        }
        let start = events.len();
        track(body, &mut events)?;
        let length = events.len() - start;
        runs.push(&mut events, length);
        found += 1;
    }
    if found < tracks {
        return Err(Error::Truncated);
    }
    runs.finish(&mut events);
    Ok(Song { format, tracks, division, events })
}

/// The tracks' runs not yet merged, oldest first, by their lengths (the
/// event list holds them one after another). Each is kept more than
/// twice the next, merging the last two until it is, so there are
/// never more than log2(EVENTS_MOST) + 1 = 19 of them (32 kept room), and the merges
/// are of runs of like sizes: O(n log n) merges' worth of work, not the
/// O(tracks x n) of merging each track into all before it.
#[derive(Default)]
struct Runs {
    lengths: [usize; 32],
    count: usize,
}

impl Runs {
    fn push(&mut self, events: &mut [Event], length: usize) {
        if length == 0 {
            return;
        }
        self.lengths[self.count] = length;
        self.count += 1;
        while self.count >= 2 && self.lengths[self.count - 2] <= 2 * self.lengths[self.count - 1] {
            self.merge_last(events);
        }
    }

    /// The last two runs (at the end of `events`) merged into one.
    fn merge_last(&mut self, events: &mut [Event]) {
        let (a, b) = (self.lengths[self.count - 2], self.lengths[self.count - 1]);
        // The runs not yet merged are the list's last events.
        let end = events.len();
        merge(&mut events[end - a - b..], a);
        self.count -= 1;
        self.lengths[self.count - 1] = a + b;
    }

    fn finish(&mut self, events: &mut [Event]) {
        while self.count >= 2 {
            self.merge_last(events);
        }
    }
}

/// `v[..mid]` and `v[mid..]`, each in tick order, merged in place and
/// stably - at one tick the first part's events stay before the
/// second's, so a track's note off stays before a later track's note on
/// of that key at that tick, in the file's order. No scratch memory:
/// rotations (libstdc++'s merge without a buffer, written from the
/// idea): the bigger part split in half, the other at the matching
/// tick, the middle rotated, the two halves merged the same way.
fn merge(mut v: &mut [Event], mut mid: usize) {
    loop {
        let (left, right) = (mid, v.len() - mid);
        if left == 0 || right == 0 {
            return;
        }
        if left + right == 2 {
            if v[1].tick < v[0].tick {
                v.swap(0, 1);
            }
            return;
        }
        let (cut_left, cut_right) = if left > right {
            let cut_left = left / 2;
            let tick = v[cut_left].tick;
            // The second part's first event not before it: equal ticks
            // stay after the first part's.
            (cut_left, mid + v[mid..].partition_point(|e| e.tick < tick))
        } else {
            let cut_right = mid + right / 2;
            let tick = v[cut_right].tick;
            // The first part's first event after it.
            (v[..mid].partition_point(|e| e.tick <= tick), cut_right)
        };
        v[cut_left..cut_right].rotate_left(mid - cut_left);
        let new_mid = cut_left + (cut_right - mid);
        // The smaller side by recursion (depth at most log2 of the
        // length), the bigger by the loop.
        let (low, high) = core::mem::take(&mut v).split_at_mut(new_mid);
        if new_mid < high.len() {
            merge(low, cut_left);
            v = high;
            mid = cut_right - new_mid;
        } else {
            merge(high, cut_right - new_mid);
            v = low;
            mid = cut_left;
        }
    }
}

/// One track's events, appended.
fn track(body: &[u8], events: &mut Vec<Event>) -> Result<(), Error> {
    let mut reader = Reader { bytes: body, at: 0 };
    let mut tick = 0u64;
    let mut running: Option<u8> = None;
    while !reader.done() {
        // At most 2^28 a step and 2^18 steps kept... but a track may
        // hold many steps that keep nothing: saturated, never wrapped.
        tick = tick.saturating_add(u64::from(reader.number()?));
        let first = reader.byte()?;
        let (status, first_data) = if first >= 0x80 {
            (first, None)
        } else {
            // Running status: this byte is the first data byte.
            (running.ok_or(Error::Corrupt("a data byte with no status before it"))?, Some(first))
        };
        match status {
            0x80..=0xEF => {
                running = Some(status);
                let channel = status & 0x0F;
                let a = match first_data {
                    Some(byte) => byte,
                    None => reader.data()?,
                };
                let kind = match status & 0xF0 {
                    0x80 => {
                        reader.data()?; // its release velocity, not used
                        Some(Kind::Off(channel, a))
                    }
                    0x90 => match reader.data()? {
                        0 => Some(Kind::Off(channel, a)),
                        velocity => Some(Kind::On(channel, a, velocity)),
                    },
                    0xA0 => Some(Kind::KeyPressure(channel, a, reader.data()?)),
                    0xB0 => Some(Kind::Control(channel, a, reader.data()?)),
                    0xC0 => Some(Kind::Program(channel, a)),
                    0xD0 => Some(Kind::Pressure(channel, a)),
                    _ => {
                        let b = reader.data()?;
                        Some(Kind::Bend(channel, (i16::from(b) << 7 | i16::from(a)) - 8192))
                    }
                };
                if let Some(kind) = kind {
                    if events.len() >= EVENTS_MOST {
                        return Err(Error::TooBig);
                    }
                    events.push(Event { tick, kind });
                }
            }
            0xF0 | 0xF7 => {
                // SysEx: its bytes stepped over. Running status ends.
                running = None;
                let length = reader.number()?;
                reader.take(length)?;
            }
            0xFF => {
                // Running status carries on across a meta event (midi-2).
                // The specification says a meta event cancels it, but
                // files with a text or marker mid-run exist and players
                // play them (FluidSynth keeps it across both meta and
                // SysEx). No file that keeps the rule changes: after a
                // meta event it has a status byte anyway.
                let kind = reader.byte()?;
                let length = reader.number()?;
                let data = reader.take(length)?;
                match kind {
                    0x2F => return Ok(()),
                    0x51 => {
                        if data.len() != 3 {
                            return Err(Error::Corrupt("a tempo that is not three bytes"));
                        }
                        let tempo = u32::from(data[0]) << 16 | u32::from(data[1]) << 8 | u32::from(data[2]);
                        if tempo == 0 {
                            return Err(Error::Corrupt("a tempo of no time"));
                        }
                        if events.len() >= EVENTS_MOST {
                            return Err(Error::TooBig);
                        }
                        events.push(Event { tick, kind: Kind::Tempo(tempo) });
                    }
                    _ => {} // names, texts, signatures: not needed to play
                }
            }
            // 0xF1-0xF6, 0xF8-0xFE: system messages, which a file does not hold.
            _ => return Err(Error::Corrupt("a system message in a track")),
        }
    }
    // A track with no end-of-track event: the specification requires
    // one, but players accept its absence - so does this.
    Ok(())
}
