//! SoundFont 2 banks (K242, audio-k239-k242-1): an SF2 file of untrusted
//! bytes read into what the synthesizer plays - its samples and, for
//! each preset, its regions: a key and velocity range, a sample (where
//! it starts, ends and loops, its rate and root key), the tuning, the
//! volume envelope, the attenuation and the pan.
//!
//! The file (the SoundFont 2.04 specification, E-mu/Creative, 1996-2006)
//! is RIFF `sfbk`: a LIST `INFO`, a LIST `sdta` holding `smpl` (16-bit
//! mono samples), and a LIST `pdta` of nine tables - presets (`phdr`),
//! their zones (`pbag`), modulators (`pmod`) and generators (`pgen`);
//! instruments (`inst`), theirs (`ibag`, `imod`, `igen`); and sample
//! headers (`shdr`). A preset's zones each name an instrument; an
//! instrument's zones each name a sample; each zone's generators say
//! what to change. Here every preset zone is crossed with each of its
//! instrument's zones whose ranges meet its own, at reading, into flat
//! `Region`s: the instrument's generators (its global zone's, then the
//! zone's own) with the preset's (its global zone's, then the zone's)
//! added - as the specification says (9.4, 8.5: preset generators are
//! offsets to the instrument's; ranges are intersected).
//!
//! What is read: the generators below (`gen`). What is not: modulators
//! (the specification's default ones are approximated by the synthesizer:
//! velocity to loudness, the channel's volume, expression and pan);
//! the filter and the modulation envelope and LFOs; `sm24`'s low bytes;
//! linked stereo samples are two mono regions, each with its pan, which
//! is what they sound as. Every count and offset is checked: a table
//! whose length is not whole records, an index past its table or going
//! backwards, a sample outside `smpl` or a loop outside its sample, all
//! refused or the zone left out - never read past the file, and never
//! more than `REGIONS_MOST` regions.

use alloc::string::String;
use alloc::vec::Vec;

/// Why a bank could not be read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not RIFF `sfbk`.
    NotSf2,
    /// It ends before what it says is in it.
    Truncated,
    /// Something in it contradicts the format.
    Corrupt(&'static str),
    /// More regions than `REGIONS_MOST`, or samples past `SAMPLES_MOST`.
    TooBig,
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::NotSf2 => "not a SoundFont 2 file",
            Error::Truncated => "the SoundFont ends early",
            Error::Corrupt(why) => why,
            Error::TooBig => "a SoundFont larger than this plays",
        }
    }
}

/// The most regions a bank holds once read (each about 60 bytes): a
/// General MIDI bank has a few thousand.
pub const REGIONS_MOST: usize = 1 << 16;
/// The most samples a bank holds: 2^25 16-bit samples, 64 MiB.
pub const SAMPLES_MOST: usize = 1 << 25;

/// Generator numbers (the specification's 8.1.2).
pub mod gen {
    pub const START_OFFSET: u16 = 0;
    pub const END_OFFSET: u16 = 1;
    pub const LOOP_START_OFFSET: u16 = 2;
    pub const LOOP_END_OFFSET: u16 = 3;
    pub const START_COARSE: u16 = 4;
    pub const END_COARSE: u16 = 12;
    pub const PAN: u16 = 17;
    pub const DELAY_VOL: u16 = 33;
    pub const ATTACK_VOL: u16 = 34;
    pub const HOLD_VOL: u16 = 35;
    pub const DECAY_VOL: u16 = 36;
    pub const SUSTAIN_VOL: u16 = 37;
    pub const RELEASE_VOL: u16 = 38;
    pub const INSTRUMENT: u16 = 41;
    pub const KEY_RANGE: u16 = 43;
    pub const VELOCITY_RANGE: u16 = 44;
    pub const LOOP_START_COARSE: u16 = 45;
    pub const ATTENUATION: u16 = 48;
    pub const LOOP_END_COARSE: u16 = 50;
    pub const COARSE_TUNE: u16 = 51;
    pub const FINE_TUNE: u16 = 52;
    pub const SAMPLE: u16 = 53;
    pub const SAMPLE_MODES: u16 = 54;
    pub const SCALE_TUNING: u16 = 56;
    pub const EXCLUSIVE_CLASS: u16 = 57;
    pub const ROOT_KEY: u16 = 58;
    /// Generators 0 to this are defined; one past is ignored.
    pub const LAST: u16 = 60;
}

/// One way a key may sound: a sample, where and how it plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Region {
    pub keys: (u8, u8),
    pub velocities: (u8, u8),
    /// In `Bank::samples`: the first, one past the last, and the loop
    /// (start, one past its end) - within start..end.
    pub start: u32,
    pub end: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    /// 0: no loop; 1: loops; 3: loops until the key is let go, then
    /// plays to its end.
    pub mode: u8,
    /// The sample's rate in Hz.
    pub rate: u32,
    /// The key the sample sounds at its own rate.
    pub root: u8,
    /// Cents a key from the root (the scale tuning, 100 normally).
    pub scale: i32,
    /// Cents added: coarse and fine tuning and the sample's correction.
    pub tune: i32,
    /// Centibels of attenuation, 0 to 1440.
    pub attenuation: i32,
    /// -500 (left) to 500 (right), tenths of a percent.
    pub pan: i32,
    /// The volume envelope, timecents (1200 log2 of seconds) except the
    /// sustain: centibels below full, 0 to 1440.
    pub delay: i32,
    pub attack: i32,
    pub hold: i32,
    pub decay: i32,
    pub sustain: i32,
    pub release: i32,
    /// A key in a class stops the others of its class (a hi-hat's open
    /// and closed): 0 none.
    pub exclusive: u16,
}

/// A preset: its bank and program, and where its regions are in
/// `Bank::regions`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Preset {
    pub name: String,
    pub bank: u16,
    pub program: u16,
    pub regions: (usize, usize),
}

/// A bank read.
#[derive(Clone, Debug)]
pub struct Bank {
    pub name: String,
    pub samples: Vec<i16>,
    pub presets: Vec<Preset>,
    pub regions: Vec<Region>,
}

/// The percussion bank (General MIDI's channel 10, in SF2).
pub const DRUMS: u16 = 128;

impl Bank {
    /// The preset for `program` on `bank`: that one, else (melodic) bank
    /// 0's, else (drums) bank 128's program 0 - as General MIDI players
    /// fall back. None: the synthesizer's own sound plays.
    pub fn preset(&self, bank: u16, program: u16) -> Option<&Preset> {
        let find = |b: u16, p: u16| self.presets.iter().find(|x| x.bank == b && x.program == p);
        find(bank, program).or_else(|| if bank == DRUMS { find(DRUMS, 0) } else { find(0, program) })
    }

    /// The regions of `preset` that `key` at `velocity` sounds.
    pub fn regions_for<'a>(&'a self, preset: &'a Preset, key: u8, velocity: u8) -> impl Iterator<Item = &'a Region> + 'a {
        self.regions[preset.regions.0..preset.regions.1].iter().filter(move |r| (r.keys.0..=r.keys.1).contains(&key) && (r.velocities.0..=r.velocities.1).contains(&velocity))
    }
}

/// Whether `bytes` start as a SoundFont does.
pub fn is_sf2(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"sfbk"
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A chunk: its id and its body.
type Chunk<'a> = ([u8; 4], &'a [u8]);

/// The chunks in `bytes`: (id, body), each body checked to be inside.
fn chunks(mut bytes: &[u8]) -> Result<Vec<Chunk<'_>>, Error> {
    let mut out = Vec::new();
    while bytes.len() >= 8 {
        let id = [bytes[0], bytes[1], bytes[2], bytes[3]];
        let size = u32_at(bytes, 4) as usize;
        let body = bytes.get(8..8usize.checked_add(size).ok_or(Error::Truncated)?).ok_or(Error::Truncated)?;
        out.push((id, body));
        // Chunks are padded to an even length.
        let next = (8 + size + (size & 1)).min(bytes.len());
        bytes = &bytes[next..];
    }
    Ok(out)
}

/// The LIST `kind`'s chunks.
fn list<'a>(top: &[Chunk<'a>], kind: &[u8; 4]) -> Result<Vec<Chunk<'a>>, Error> {
    for &(id, body) in top {
        if &id == b"LIST" && body.len() >= 4 && &body[..4] == kind {
            return chunks(&body[4..]);
        }
    }
    Err(Error::Corrupt("a SoundFont without its sample data or its presets"))
}

fn table<'a>(pdta: &[Chunk<'a>], id: &[u8; 4], size: usize) -> Result<&'a [u8], Error> {
    let body = pdta.iter().find(|(i, _)| i == id).map(|&(_, b)| b).ok_or(Error::Corrupt("a SoundFont missing one of its tables"))?;
    // Whole records, the terminal one among them.
    if body.len() % size != 0 || body.len() < size {
        return Err(Error::Corrupt("a SoundFont table that is not whole records"));
    }
    Ok(body)
}

fn name(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes[..end].iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '?' }).collect()
}

/// A zone's generators: each one's amount (or None: not given).
#[derive(Clone, Copy)]
struct Gens([Option<i16>; gen::LAST as usize + 1]);

impl Gens {
    const NONE: Gens = Gens([None; gen::LAST as usize + 1]);

    fn get(&self, g: u16) -> Option<i16> {
        self.0[g as usize]
    }

    /// A range generator's (low, high) bytes.
    fn range(&self, g: u16) -> (u8, u8) {
        match self.get(g) {
            Some(v) => {
                let [lo, hi] = (v as u16).to_le_bytes();
                (lo.min(127), hi.min(127))
            }
            None => (0, 127),
        }
    }

    /// Others' over these: a local zone's generators over its global
    /// zone's.
    fn over(mut self, local: &Gens) -> Gens {
        for (mine, theirs) in self.0.iter_mut().zip(local.0.iter()) {
            if theirs.is_some() {
                *mine = *theirs;
            }
        }
        self
    }
}

/// The zones of `bags` (`count` + 1 records of 4 bytes: generator and
/// modulator indices) from `first` to `last`, each zone's generators -
/// from `gens` (4-byte records) - read.
fn zones(bags: &[u8], gens: &[u8], first: usize, last: usize) -> Result<Vec<Gens>, Error> {
    let bag_count = bags.len() / 4;
    let gen_count = gens.len() / 4;
    if first > last || last >= bag_count {
        return Err(Error::Corrupt("a SoundFont zone index past its table"));
    }
    let mut out = Vec::with_capacity(last - first);
    for bag in first..last {
        let (from, to) = (usize::from(u16_at(bags, 4 * bag)), usize::from(u16_at(bags, 4 * bag + 4)));
        if from > to || to > gen_count {
            return Err(Error::Corrupt("a SoundFont generator index past its table"));
        }
        let mut g = Gens::NONE;
        for k in from..to {
            let oper = u16_at(gens, 4 * k);
            if oper <= gen::LAST {
                g.0[oper as usize] = Some(u16_at(gens, 4 * k + 2) as i16);
            }
        }
        out.push(g);
    }
    Ok(out)
}

/// A zone with no `terminal` generator first among several is the
/// global zone: its generators are every other zone's defaults. The
/// global zone (or none), and the others.
fn global(mut zones: Vec<Gens>, terminal: u16) -> (Gens, Vec<Gens>) {
    if zones.len() > 1 && zones[0].get(terminal).is_none() {
        let first = zones.remove(0);
        (first, zones)
    } else {
        (Gens::NONE, zones)
    }
}

/// Reads a bank.
pub fn read(bytes: &[u8]) -> Result<Bank, Error> {
    if !is_sf2(bytes) {
        return Err(Error::NotSf2);
    }
    let size = u32_at(bytes, 4) as usize;
    let riff = bytes.get(12..8usize.checked_add(size).ok_or(Error::Truncated)?).ok_or(Error::Truncated)?;
    let top = chunks(riff)?;
    let info = list(&top, b"INFO").unwrap_or_default();
    let bank_name = info.iter().find(|(id, _)| id == b"INAM").map(|&(_, b)| name(b)).unwrap_or_default();
    let sdta = list(&top, b"sdta")?;
    let smpl = sdta.iter().find(|(id, _)| id == b"smpl").map(|&(_, b)| b).ok_or(Error::Corrupt("a SoundFont without samples"))?;
    if smpl.len() / 2 > SAMPLES_MOST {
        return Err(Error::TooBig);
    }
    let samples: Vec<i16> = smpl.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b)).collect();
    let pdta = list(&top, b"pdta")?;
    let phdr = table(&pdta, b"phdr", 38)?;
    let pbag = table(&pdta, b"pbag", 4)?;
    let pgen = table(&pdta, b"pgen", 4)?;
    let inst = table(&pdta, b"inst", 22)?;
    let ibag = table(&pdta, b"ibag", 4)?;
    let igen = table(&pdta, b"igen", 4)?;
    let shdr = table(&pdta, b"shdr", 46)?;
    let instruments = inst.len() / 22 - 1;
    let sample_headers = shdr.len() / 46 - 1;

    // Each instrument's zones, its global zone apart; read once.
    let mut inst_zones: Vec<(Gens, Vec<Gens>)> = Vec::with_capacity(instruments);
    for i in 0..instruments {
        let (first, last) = (usize::from(u16_at(inst, 22 * i + 20)), usize::from(u16_at(inst, 22 * i + 42)));
        inst_zones.push(global(zones(ibag, igen, first, last)?, gen::SAMPLE));
    }

    let mut presets = Vec::new();
    let mut regions: Vec<Region> = Vec::new();
    for p in 0..phdr.len() / 38 - 1 {
        let record = &phdr[38 * p..38 * p + 38];
        let (first, last) = (usize::from(u16_at(record, 24)), usize::from(u16_at(phdr, 38 * p + 38 + 24)));
        let (preset_global, preset_zones) = global(zones(pbag, pgen, first, last)?, gen::INSTRUMENT);
        let begin = regions.len();
        for pz in preset_zones.iter().map(|z| preset_global.over(z)) {
            let Some(instrument) = pz.get(gen::INSTRUMENT).map(|i| i as u16 as usize).filter(|&i| i < instruments) else { continue };
            let (ig, izones) = &inst_zones[instrument];
            for iz in izones.iter().map(|z| ig.over(z)) {
                if let Some(region) = region(&pz, &iz, shdr, sample_headers, samples.len()) {
                    if regions.len() >= REGIONS_MOST {
                        return Err(Error::TooBig);
                    }
                    regions.push(region);
                }
            }
        }
        presets.push(Preset { name: name(&record[..20]), bank: u16_at(record, 22), program: u16_at(record, 20), regions: (begin, regions.len()) });
    }
    Ok(Bank { name: bank_name, samples, presets, regions })
}

/// A preset zone (`p`) and an instrument zone (`i`) made one region,
/// or None: their ranges do not meet, the zone names no sample that
/// is there, or its sample (with the offsets) is not inside `smpl`.
fn region(p: &Gens, i: &Gens, shdr: &[u8], headers: usize, total: usize) -> Option<Region> {
    let meet = |a: (u8, u8), b: (u8, u8)| {
        let r = (a.0.max(b.0), a.1.min(b.1));
        (r.0 <= r.1).then_some(r)
    };
    let keys = meet(p.range(gen::KEY_RANGE), i.range(gen::KEY_RANGE))?;
    let velocities = meet(p.range(gen::VELOCITY_RANGE), i.range(gen::VELOCITY_RANGE))?;
    let sample = i.get(gen::SAMPLE)? as u16 as usize;
    if sample >= headers {
        return None;
    }
    let h = &shdr[46 * sample..46 * sample + 46];
    // The instrument's amount, with the preset's added (offsets only at
    // the instrument's level: the specification's 8.5).
    let at = |g: u16, default: i32| i32::from(i.get(g).unwrap_or(0)) + if i.get(g).is_none() { default } else { 0 };
    let sum = |g: u16, default: i32| at(g, default) + i32::from(p.get(g).unwrap_or(0));
    let offset = |fine: u16, coarse: u16| i64::from(at(fine, 0)) + 32768 * i64::from(at(coarse, 0));
    let place = |base: u32, delta: i64| u32::try_from(i64::from(base) + delta).ok();
    let start = place(u32_at(h, 20), offset(gen::START_OFFSET, gen::START_COARSE))?;
    let end = place(u32_at(h, 24), offset(gen::END_OFFSET, gen::END_COARSE))?;
    let mut loop_start = place(u32_at(h, 28), offset(gen::LOOP_START_OFFSET, gen::LOOP_START_COARSE))?;
    let mut loop_end = place(u32_at(h, 32), offset(gen::LOOP_END_OFFSET, gen::LOOP_END_COARSE))?;
    if start >= end || end as usize > total {
        return None;
    }
    let mut mode = (at(gen::SAMPLE_MODES, 0) & 3) as u8;
    if mode == 2 {
        mode = 0; // "reserved": no loop, as the specification says
    }
    // A loop outside the sample, or of fewer than two samples, is no loop.
    if mode != 0 && !(start <= loop_start && loop_start + 1 < loop_end && loop_end <= end) {
        mode = 0;
        (loop_start, loop_end) = (start, end);
    }
    let rate = u32_at(h, 36);
    if rate == 0 || rate > 1_000_000 {
        return None;
    }
    let root = match i.get(gen::ROOT_KEY) {
        Some(k @ 0..=127) => k as u8,
        _ => h[40].min(127),
    };
    let correction = i32::from(h[41] as i8);
    Some(Region {
        keys,
        velocities,
        start,
        end,
        loop_start,
        loop_end,
        mode,
        rate,
        root,
        scale: sum(gen::SCALE_TUNING, 100).clamp(0, 1200),
        tune: (sum(gen::COARSE_TUNE, 0) * 100 + sum(gen::FINE_TUNE, 0) + correction).clamp(-12_000, 12_000),
        attenuation: sum(gen::ATTENUATION, 0).clamp(0, 1440),
        pan: sum(gen::PAN, 0).clamp(-500, 500),
        delay: sum(gen::DELAY_VOL, -12_000).clamp(-12_000, 5000),
        attack: sum(gen::ATTACK_VOL, -12_000).clamp(-12_000, 8000),
        hold: sum(gen::HOLD_VOL, -12_000).clamp(-12_000, 5000),
        decay: sum(gen::DECAY_VOL, -12_000).clamp(-12_000, 8000),
        sustain: sum(gen::SUSTAIN_VOL, 0).clamp(0, 1440),
        release: sum(gen::RELEASE_VOL, -12_000).clamp(-12_000, 8000),
        exclusive: at(gen::EXCLUSIVE_CLASS, 0).clamp(0, 127) as u16,
    })
}

/// A small bank made from nothing (tests, the fuzzer's seed, and the
/// boot test's - `tools/make-test-sf2.py` writes the same): one sample
/// of `period` frames of a sine at full scale, `periods` times, at
/// `rate` Hz, looped over its last period (the default: 440 Hz at its
/// root, A4); one instrument over every key, its root `root`, `coarse`
/// semitones of tuning (the default an octave up - so a bank played is
/// told from the synthesizer's own sound by its pitch) and the volume
/// envelope given; one preset (bank 0, program 0) naming it, and a drum
/// preset (bank 128) with the same instrument an octave more up.
#[derive(Clone, Copy, Debug)]
pub struct TestBank {
    pub rate: u32,
    pub period: u32,
    pub periods: u32,
    pub root: u8,
    pub coarse: i16,
    pub attack: i16,
    pub release: i16,
    pub sustain: i16,
    /// Its instrument zone's attenuation (centibels), scale tuning
    /// (cents a key) and sample mode: written only when not the
    /// default (0, 100, 1 - looped), so `DEFAULT`'s bytes stay the
    /// boot test's test.sf2.
    pub attenuation: i16,
    pub scale: i16,
    pub mode: i16,
}

impl TestBank {
    pub const DEFAULT: TestBank = TestBank { rate: 44_000, period: 100, periods: 40, root: 69, coarse: 12, attack: -12_000, release: -3986, sustain: 0, attenuation: 0, scale: 100, mode: 1 };

    /// The bank's bytes.
    pub fn bytes(&self) -> Vec<u8> {
        fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(body.len() + 9);
            out.extend_from_slice(id);
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(body);
            if body.len() % 2 == 1 {
                out.push(0);
            }
            out
        }
        fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
            let mut body = kind.to_vec();
            for p in parts {
                body.extend_from_slice(p);
            }
            chunk(b"LIST", &body)
        }
        fn named(name: &str, size: usize) -> Vec<u8> {
            let mut out = alloc::vec![0u8; size];
            out[..name.len()].copy_from_slice(name.as_bytes());
            out
        }
        let frames = self.period * self.periods;
        // A sine of the period, from the synthesizer's own table.
        let mut smpl = Vec::new();
        for n in 0..frames {
            let phase = ((u64::from(n % self.period) << 32) / u64::from(self.period)) as u32;
            smpl.extend_from_slice(&crate::synth::sine(phase).to_le_bytes());
        }
        // The specification wants 46 zero samples after each sample.
        smpl.extend_from_slice(&[0u8; 92]);
        let gen = |oper: u16, amount: i16| {
            let mut g = oper.to_le_bytes().to_vec();
            g.extend_from_slice(&amount.to_le_bytes());
            g
        };
        let mut phdr = Vec::new();
        for (name, program, bank, bag) in [("Test sine", 0u16, 0u16, 0u16), ("Test drum", 0, 128, 1), ("EOP", 0, 0, 2)] {
            phdr.extend_from_slice(&named(name, 20));
            phdr.extend_from_slice(&program.to_le_bytes());
            phdr.extend_from_slice(&bank.to_le_bytes());
            phdr.extend_from_slice(&bag.to_le_bytes());
            phdr.extend_from_slice(&[0u8; 12]);
        }
        // Preset zones: the melodic one names instrument 0; the drum
        // one, instrument 0 an octave up.
        let pbag: Vec<u8> = [(0u16, 0u16), (1, 0), (3, 0)].iter().flat_map(|&(g, m)| [g.to_le_bytes(), m.to_le_bytes()].concat()).collect();
        let pgen: Vec<u8> = [gen(gen::INSTRUMENT, 0), gen(gen::COARSE_TUNE, 12), gen(gen::INSTRUMENT, 0), gen(0, 0)].concat();
        let mut inst = named("Sine", 20);
        inst.extend_from_slice(&0u16.to_le_bytes());
        inst.extend_from_slice(&named("EOI", 20));
        inst.extend_from_slice(&1u16.to_le_bytes());
        let mut gens = alloc::vec![
            gen(gen::ROOT_KEY, i16::from(self.root)),
            gen(gen::COARSE_TUNE, self.coarse),
            gen(gen::ATTACK_VOL, self.attack),
            gen(gen::SUSTAIN_VOL, self.sustain),
            gen(gen::RELEASE_VOL, self.release),
            gen(gen::SAMPLE_MODES, self.mode),
        ];
        if self.attenuation != 0 {
            gens.push(gen(gen::ATTENUATION, self.attenuation));
        }
        if self.scale != 100 {
            gens.push(gen(gen::SCALE_TUNING, self.scale));
        }
        // The sample last, as the specification has it; then the
        // terminal record.
        gens.push(gen(gen::SAMPLE, 0));
        let zone_end = gens.len() as u16;
        gens.push(gen(0, 0));
        let ibag: Vec<u8> = [(0u16, 0u16), (zone_end, 0)].iter().flat_map(|&(g, m)| [g.to_le_bytes(), m.to_le_bytes()].concat()).collect();
        let igen: Vec<u8> = gens.concat();
        let mut shdr = named("sine", 20);
        for word in [0, frames, frames - self.period, frames, self.rate] {
            shdr.extend_from_slice(&word.to_le_bytes());
        }
        shdr.extend_from_slice(&[self.root, 0, 0, 0, 1, 0]);
        shdr.extend_from_slice(&named("EOS", 46));
        let info = list(b"INFO", &[chunk(b"ifil", &[2, 0, 4, 0]), chunk(b"INAM", b"TheTaaJ test bank\0")]);
        let sdta = list(b"sdta", &[chunk(b"smpl", &smpl)]);
        let pdta = list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &pbag),
                chunk(b"pmod", &[0u8; 10]),
                chunk(b"pgen", &pgen),
                chunk(b"inst", &inst),
                chunk(b"ibag", &ibag),
                chunk(b"imod", &[0u8; 10]),
                chunk(b"igen", &igen),
                chunk(b"shdr", &shdr),
            ],
        );
        let mut body = b"sfbk".to_vec();
        for part in [info, sdta, pdta] {
            body.extend_from_slice(&part);
        }
        chunk(b"RIFF", &body)
    }
}
