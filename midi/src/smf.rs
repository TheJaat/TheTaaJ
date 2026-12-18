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
//! - meta events (0xFF): a type, a length, the data - the tempo (0x51)
//!   is kept, the end of the track (0x2F) ends it, the rest stepped over.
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
    let mut events = Vec::new();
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
        track(body, &mut events)?;
        found += 1;
    }
    if found < tracks {
        return Err(Error::Truncated);
    }
    // Stable: at one tick, the tracks' events stay in their order (a
    // note off before the same key's next note on, in one track).
    events.sort_by_key(|event: &Event| event.tick);
    Ok(Song { format, tracks, division, events })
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
                    0xA0 => {
                        reader.data()?; // a key's pressure: not played
                        None
                    }
                    0xB0 => Some(Kind::Control(channel, a, reader.data()?)),
                    0xC0 => Some(Kind::Program(channel, a)),
                    0xD0 => None, // the channel's pressure: not played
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
                running = None;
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
