//! The synthesizer: the song's events at their frames, voices with
//! their waves and envelopes, mixed to 16-bit stereo.

use crate::sf2::{self, Bank};
use crate::smf::{Division, Event, Kind, Song};
use alloc::vec::Vec;

/// Voices at once: a piano piece's chords with the pedal down fit; more
/// take the quietest releasing voice, else the oldest.
pub const VOICES: usize = 32;

/// An envelope's full level: 20 bits.
const LEVEL_MAX: u32 = 1 << 20;

/// The longest release: a note let go fades over no more than this.
const RELEASE_MOST_MS: u32 = 3000;

/// The longest silence a song keeps (midi-2): when no voice sounds and
/// the next note is further away than this, the song ends there. Not a
/// song's rest, which is seconds; a file that says "wait an hour"
/// (division 1, the slowest tempo, one note at tick 216 - 40 bytes)
/// would otherwise hold `play` for the hour, in silence.
pub const SILENCE_MOST_SECONDS: u64 = 60;

/// Vibrato (k242-midi-3): the modulation wheel (CC1) or pressure at
/// 127 bends the pitch this many cents either way, at `VIBRATO_MILLIHERTZ`.
const VIBRATO_CENTS: i64 = 50;
const VIBRATO_MILLIHERTZ: u64 = 5500;

/// The longest a reverb's tail rings after the song's last voice has
/// gone quiet, and how long it must be silent to be over.
const TAIL_MOST_MS: u32 = 4000;
const TAIL_QUIET_MS: u32 = 50;

/// No RPN chosen (its number 127/127, the "null" RPN): data entry then
/// changes nothing.
const RPN_NULL: u16 = 0x3FFF;

/// One period of a sine, 256 steps of 16 bits.
const SINE: [i16; 256] = [
    0, 804, 1608, 2410, 3212, 4011, 4808, 5602, 6393, 7179, 7962, 8739, 9512, 10278, 11039, 11793,
    12539, 13279, 14010, 14732, 15446, 16151, 16846, 17530, 18204, 18868, 19519, 20159, 20787, 21403, 22005, 22594,
    23170, 23731, 24279, 24811, 25329, 25832, 26319, 26790, 27245, 27683, 28105, 28510, 28898, 29268, 29621, 29956,
    30273, 30571, 30852, 31113, 31356, 31580, 31785, 31971, 32137, 32285, 32412, 32521, 32609, 32678, 32728, 32757,
    32767, 32757, 32728, 32678, 32609, 32521, 32412, 32285, 32137, 31971, 31785, 31580, 31356, 31113, 30852, 30571,
    30273, 29956, 29621, 29268, 28898, 28510, 28105, 27683, 27245, 26790, 26319, 25832, 25329, 24811, 24279, 23731,
    23170, 22594, 22005, 21403, 20787, 20159, 19519, 18868, 18204, 17530, 16846, 16151, 15446, 14732, 14010, 13279,
    12539, 11793, 11039, 10278, 9512, 8739, 7962, 7179, 6393, 5602, 4808, 4011, 3212, 2410, 1608, 804,
    0, -804, -1608, -2410, -3212, -4011, -4808, -5602, -6393, -7179, -7962, -8739, -9512, -10278, -11039, -11793,
    -12539, -13279, -14010, -14732, -15446, -16151, -16846, -17530, -18204, -18868, -19519, -20159, -20787, -21403, -22005, -22594,
    -23170, -23731, -24279, -24811, -25329, -25832, -26319, -26790, -27245, -27683, -28105, -28510, -28898, -29268, -29621, -29956,
    -30273, -30571, -30852, -31113, -31356, -31580, -31785, -31971, -32137, -32285, -32412, -32521, -32609, -32678, -32728, -32757,
    -32767, -32757, -32728, -32678, -32609, -32521, -32412, -32285, -32137, -31971, -31785, -31580, -31356, -31113, -30852, -30571,
    -30273, -29956, -29621, -29268, -28898, -28510, -28105, -27683, -27245, -26790, -26319, -25832, -25329, -24811, -24279, -23731,
    -23170, -22594, -22005, -21403, -20787, -20159, -19519, -18868, -18204, -17530, -16846, -16151, -15446, -14732, -14010, -13279,
    -12539, -11793, -11039, -10278, -9512, -8739, -7962, -7179, -6393, -5602, -4808, -4011, -3212, -2410, -1608, -804,
];
/// 2^(k/12), k = 0..12, in 16.16 fixed point: the equal-tempered
/// semitones of an octave.
const SEMITONE: [u32; 13] = [65536, 69433, 73562, 77936, 82570, 87480, 92682, 98193, 104032, 110218, 116772, 123715, 131072];

/// The sine at `phase` (a period 2^32), between the table's steps on a
/// straight line: -32767..=32767 (the test bank's sample, sf2.rs).
pub(crate) fn sine(phase: u32) -> i16 {
    let at = (phase >> 24) as usize;
    let (a, b) = (i32::from(SINE[at]), i32::from(SINE[(at + 1) & 255]));
    let part = ((phase >> 8) & 0xFFFF) as i32;
    (a + (((b - a) * part) >> 16)) as i16
}

/// 2^(cents/1200) in 32.32 fixed point (cents -12000 to 12000; beyond,
/// held there): a pitch's ratio, a timecent's seconds, and - through
/// `centibels` - a loudness (audio-k239-k242-1's SoundFont voices). Off
/// by at most ~1.5 cents (a straight line between semitones).
fn ratio(cents: i32) -> u64 {
    let cents = cents.clamp(-12_000, 12_000);
    let octave = cents.div_euclid(1200);
    let within = cents.rem_euclid(1200) as usize;
    let (semitone, part) = (within / 100, within % 100);
    let low = u64::from(SEMITONE[semitone]);
    let high = u64::from(SEMITONE[semitone + 1]);
    let r = (low + (high - low) * part as u64 / 100) << 16;
    if octave >= 0 {
        r << octave
    } else {
        r >> -octave
    }
}

/// `cb` centibels below full as a gain of 65536: 10^(-cb/200) - that
/// is 2^(-cb x 19.93 / 1200).
fn centibels(cb: i32) -> u32 {
    (ratio(-(cb.clamp(0, 1440) * 19_932 / 1000)) >> 16) as u32
}

/// A SoundFont voice's sample being played (audio-k239-k242-1).
#[derive(Clone, Copy, Debug)]
struct SfVoice {
    /// Where in the bank's samples, 32.32; and the step a frame.
    at: u64,
    step: u64,
    end: u32,
    loop_start: u32,
    loop_end: u32,
    mode: u8,
    /// Its region's attenuation, of 65536.
    gain: u32,
    /// Its region's pan, -500..=500.
    pan: i32,
    /// Its key's pitch from the sample's own, in cents (the scale
    /// tuning, the region's tuning): the channel's bend is added.
    cents: i32,
    rate: u32,
}

impl SfVoice {
    /// The sample at `at`, between two on a straight line; then moved
    /// on by the step (and `extra`, vibrato's); looped while the loop
    /// holds; None past its end.
    fn next(&mut self, samples: &[i16], released: bool, extra: i64) -> Option<i32> {
        let looping = self.mode == 1 || (self.mode == 3 && !released);
        let i = (self.at >> 32) as usize;
        if i >= self.end as usize || i >= samples.len() {
            return None;
        }
        let a = i32::from(samples[i]);
        let after = if looping && i + 1 >= self.loop_end as usize { self.loop_start as usize } else { i + 1 };
        let b = if after < self.end as usize && after < samples.len() { i32::from(samples[after]) } else { 0 };
        let part = (self.at & 0xFFFF_FFFF) as i64;
        let value = a + ((i64::from(b - a) * part) >> 32) as i32;
        self.at = self.at.saturating_add_signed(self.step as i64 + extra);
        if looping {
            let (start, end) = (u64::from(self.loop_start) << 32, u64::from(self.loop_end) << 32);
            while self.at >= end && end > start {
                self.at -= end - start;
            }
        }
        Some(value)
    }
}

/// A voice's wave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Wave {
    Sine,
    /// A sine with its second harmonic: a little brighter, for pianos.
    Piano,
    /// A sine with its third harmonic: a drawbar organ's hollow sound.
    Organ,
    Square,
    Triangle,
    Saw,
    /// White noise (drums).
    Noise,
}

/// What a voice sounds like: its wave and envelope.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Sound {
    wave: Wave,
    attack_ms: u32,
    decay_ms: u32,
    /// The level held while the key is down, of 255.
    sustain: u32,
    release_ms: u32,
}

const fn sound(wave: Wave, attack_ms: u32, decay_ms: u32, sustain: u32, release_ms: u32) -> Sound {
    Sound { wave, attack_ms, decay_ms, sustain, release_ms }
}

/// General MIDI's sixteen families of eight programs each, one sound
/// a family (sound-4's design: "8 families each with one sound" - here
/// nine sounds over the sixteen).
fn instrument(program: u8) -> Sound {
    const PIANO: Sound = sound(Wave::Piano, 2, 900, 40, 250);
    const MALLETS: Sound = sound(Wave::Sine, 1, 400, 0, 300);
    const ORGAN: Sound = sound(Wave::Organ, 8, 1, 255, 60);
    const PLUCKED: Sound = sound(Wave::Triangle, 2, 700, 30, 200);
    const BASS: Sound = sound(Wave::Triangle, 4, 500, 140, 120);
    const STRINGS: Sound = sound(Wave::Saw, 120, 300, 200, 400);
    const BRASS: Sound = sound(Wave::Square, 30, 200, 190, 150);
    const PIPE: Sound = sound(Wave::Sine, 40, 100, 220, 180);
    const EFFECTS: Sound = sound(Wave::Saw, 300, 600, 150, 900);
    match program / 8 {
        0 => PIANO,
        1 | 14 => MALLETS,
        2 => ORGAN,
        3 | 13 => PLUCKED,
        4 => BASS,
        5 | 6 | 11 => STRINGS,
        7 | 8 | 10 => BRASS,
        9 => PIPE,
        _ => EFFECTS,
    }
}

/// Channel 10's keys (General MIDI's percussion map): a noise burst or
/// a pitched thump, its length, and its loudness of 255. One-shot: a
/// drum's note off is not waited for.
fn drum(key: u8) -> (Wave, u8, u32, u32) {
    // (wave, pitch key for a thump, decay ms, loudness)
    match key {
        35 | 36 => (Wave::Sine, 28, 180, 255),                     // kicks
        41 | 43 | 45 | 47 | 48 | 50 => (Wave::Sine, key, 220, 220), // toms, at their key
        38 | 40 => (Wave::Noise, 0, 180, 200),                     // snares
        42 | 44 => (Wave::Noise, 0, 45, 110),                      // closed and pedal hi-hats
        46 => (Wave::Noise, 0, 300, 120),                          // open hi-hat
        49 | 52 | 55 | 57 => (Wave::Noise, 0, 900, 140),           // crashes, china, splash
        51 | 53 | 59 => (Wave::Noise, 0, 500, 100),                // rides
        _ => (Wave::Noise, 0, 120, 150),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Off,
    /// A SoundFont voice's delay before its attack (audio-k239-k242-1).
    Delay,
    Attack,
    /// Held at full after the attack (a SoundFont voice's hold).
    Hold,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug)]
struct Voice {
    stage: Stage,
    channel: u8,
    key: u8,
    velocity: u8,
    wave: Wave,
    /// The wave's place, a whole period 2^32.
    phase: u32,
    /// Added to `phase` each frame: the pitch.
    step: u32,
    level: u32,
    attack_step: u32,
    decay_step: u32,
    sustain_level: u32,
    release_frames: u32,
    release_step: u32,
    /// Let go while the pedal was down: released when it comes up.
    held: bool,
    drum: bool,
    /// A drum's loudness, of 255 (1 for others: not used).
    loudness: u32,
    noise: u32,
    /// When it started, to take the oldest when all are busy.
    age: u64,
    /// Its key's own pressure (polyphonic aftertouch): vibrato.
    pressure: u8,
    /// A SoundFont voice's sample (audio-k239-k242-1), else None: the
    /// wave.
    sf: Option<SfVoice>,
    /// Frames left in the delay or the hold, and the hold's length.
    wait: u32,
    hold_frames: u32,
    /// Its exclusive class (a SoundFont's): 0 none.
    exclusive: u16,
}

const QUIET: Voice = Voice {
    stage: Stage::Off,
    channel: 0,
    key: 0,
    velocity: 0,
    wave: Wave::Sine,
    phase: 0,
    step: 0,
    level: 0,
    attack_step: 0,
    decay_step: 0,
    sustain_level: 0,
    release_frames: 1,
    release_step: 0,
    held: false,
    drum: false,
    loudness: 255,
    noise: 1,
    age: 0,
    pressure: 0,
    sf: None,
    wait: 0,
    hold_frames: 0,
    exclusive: 0,
};

impl Voice {
    fn release(&mut self) {
        if matches!(self.stage, Stage::Off | Stage::Release) {
            return;
        }
        self.stage = Stage::Release;
        self.held = false;
        self.release_step = (self.level / self.release_frames).max(1);
    }

    /// The envelope one frame on.
    fn advance(&mut self) {
        match self.stage {
            Stage::Off | Stage::Sustain => {}
            Stage::Delay | Stage::Hold => {
                if self.wait > 0 {
                    self.wait -= 1;
                } else {
                    self.stage = if self.stage == Stage::Delay { Stage::Attack } else { Stage::Decay };
                }
            }
            Stage::Attack => {
                self.level = self.level.saturating_add(self.attack_step);
                if self.level >= LEVEL_MAX {
                    self.level = LEVEL_MAX;
                    self.wait = self.hold_frames;
                    self.stage = if self.hold_frames > 0 { Stage::Hold } else { Stage::Decay };
                }
            }
            Stage::Decay => {
                let floor = self.sustain_level;
                self.level = self.level.saturating_sub(self.decay_step).max(floor);
                if self.level <= floor {
                    self.stage = if floor == 0 { Stage::Off } else { Stage::Sustain };
                }
            }
            Stage::Release => {
                self.level = self.level.saturating_sub(self.release_step);
                if self.level == 0 {
                    self.stage = Stage::Off;
                }
            }
        }
    }

    /// The wave at its place, -32767..=32767; the place then moves on
    /// by the step and `wobble` (vibrato's change to it).
    fn wave(&mut self, wobble: i32) -> i32 {
        let at = |phase: u32| i32::from(SINE[(phase >> 24) as usize]);
        let phase = self.phase;
        self.phase = phase.wrapping_add(self.step.wrapping_add_signed(wobble));
        match self.wave {
            Wave::Sine => at(phase),
            Wave::Piano => (at(phase) * 3 + at(phase.wrapping_mul(2))) / 4,
            Wave::Organ => (at(phase) * 2 + at(phase.wrapping_mul(3))) / 3,
            // Squares and saws are loud for their peak: taken down.
            Wave::Square => {
                if phase < 1 << 31 {
                    16000
                } else {
                    -16000
                }
            }
            Wave::Triangle => {
                let t = (phase >> 16) as i32; // 0..65535
                let rising = if t < 32768 { t } else { 65535 - t };
                rising * 2 - 32767
            }
            Wave::Saw => ((phase >> 16) as i32 - 32768) * 5 / 8,
            Wave::Noise => {
                // xorshift32: never 0 once seeded with a non-zero word.
                let mut x = self.noise;
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                self.noise = x;
                (x >> 16) as i32 - 32768
            }
        }
    }
}

/// A channel's state: its instrument and controllers.
#[derive(Clone, Copy, Debug)]
struct Channel {
    program: u8,
    volume: u8,
    expression: u8,
    pan: u8,
    pedal: bool,
    bend: i16,
    /// k242-midi-3: the RPN chosen (CC101 and CC100, 7 bits each), and
    /// what three of them hold - the bend's range in cents (RPN 0: 200,
    /// two semitones, until set), and the channel's tuning in cents
    /// (RPN 1, fine, -100..+100; RPN 2, coarse, in semitones).
    rpn: u16,
    bend_range: i32,
    fine: i32,
    coarse: i32,
    /// The modulation wheel (CC1) and the channel's pressure: vibrato,
    /// the larger of them (with a key's own pressure).
    modulation: u8,
    pressure: u8,
    /// The reverb send (CC91), 0 (none, until a song sets it) to 127.
    reverb: u8,
    /// The bank chosen (CC0, bank select's high 7 bits): a SoundFont's
    /// presets are found by it and the program (audio-k239-k242-1).
    bank: u16,
}

const FRESH: Channel = Channel { program: 0, volume: 100, expression: 127, pan: 64, pedal: false, bend: 0, rpn: RPN_NULL, bend_range: 200, fine: 0, coarse: 0, modulation: 0, pressure: 0, reverb: 0, bank: 0 };

impl Channel {
    /// Cents from the key's own pitch: the bend at its range, the tuning.
    fn cents(&self) -> i32 {
        i32::from(self.bend) * self.bend_range / 8192 + self.fine + self.coarse * 100
    }
}

/// A small reverb (k242-midi-3), Schroeder's: four comb filters side by
/// side, their echoes dulled a little each time round (a one-pole low
/// pass in the loop), then two all-pass filters to thicken them - the
/// shape of Freeverb, mono in, the right side's all-passes a few frames
/// longer than the left's so the two differ. Integer arithmetic, made
/// only when a song first sends to it.
struct Reverb {
    combs: [Vec<i32>; 4],
    lows: [i32; 4],
    passes: [Vec<i32>; 4],
    at: [usize; 8],
    /// Frames rung since the song's last voice went quiet, and frames
    /// of silence in a row.
    tail: u32,
    quiet: u32,
}

/// The combs' and all-passes' lengths at 44.1 kHz (Freeverb's).
const COMBS: [u32; 4] = [1557, 1617, 1491, 1422];
const PASSES: [u32; 2] = [556, 441];
/// The right side's all-passes this much longer.
const SPREAD: u32 = 23;
/// The combs' feedback and damping, and the all-passes', of 32768.
const FEEDBACK: i32 = 27525; // 0.84
const DAMP: i32 = 6554; // 0.2
const PASS: i32 = 16384; // 0.5

/// `value * gain / 32768`, rounded toward 0: a shift would round
/// toward minus infinity, and -1 times any gain would stay -1 - a
/// feedback loop that never dies out.
fn scale(value: i32, gain: i32) -> i32 {
    (i64::from(value) * i64::from(gain) / 32768) as i32
}

impl Reverb {
    fn new(rate: u32) -> Reverb {
        let length = |at_44k: u32| {
            let n = (u64::from(at_44k) * u64::from(rate) / 44100).max(1) as usize;
            alloc::vec![0; n]
        };
        Reverb {
            combs: [length(COMBS[0]), length(COMBS[1]), length(COMBS[2]), length(COMBS[3])],
            lows: [0; 4],
            passes: [length(PASSES[0]), length(PASSES[1]), length(PASSES[0] + SPREAD), length(PASSES[1] + SPREAD)],
            at: [0; 8],
            tail: 0,
            quiet: 0,
        }
    }

    /// One frame in (the sends, mono), one out (left, right).
    fn run(&mut self, input: i32) -> (i32, i32) {
        // Taken down first: four combs at 0.84 feedback ring to some 6x.
        let input = input / 8;
        let mut sum = 0;
        for n in 0..4 {
            let buffer = &mut self.combs[n];
            let at = self.at[n];
            let out = buffer[at];
            self.lows[n] = out + scale(self.lows[n] - out, DAMP);
            buffer[at] = input + scale(self.lows[n], FEEDBACK);
            self.at[n] = if at + 1 == buffer.len() { 0 } else { at + 1 };
            sum += out;
        }
        let mut side = [sum, sum];
        for (n, value) in [4usize, 5, 6, 7].into_iter().zip([0usize, 0, 1, 1]) {
            let buffer = &mut self.passes[n - 4];
            let at = self.at[n];
            let delayed = buffer[at];
            let x = side[value];
            buffer[at] = x + scale(delayed, PASS);
            side[value] = delayed - x;
            self.at[n] = if at + 1 == buffer.len() { 0 } else { at + 1 };
        }
        (side[0], side[1])
    }
}

/// A song being played.
pub struct Player {
    events: Vec<Event>,
    next: usize,
    division: Division,
    rate: u32,
    /// The frame (from the start) and tick the tempo last changed at,
    /// and the tempo then: an event's frame is reckoned from these, so
    /// no rounding adds up over a long song.
    base_frame: u64,
    base_tick: u64,
    tempo: u32,
    /// Frames played.
    frame: u64,
    limit: u64,
    channels: [Channel; 16],
    voices: [Voice; VOICES],
    started: u64,
    most: usize,
    /// The song's events are all done and its keys released.
    ended: bool,
    /// The next note on (or the last event, with no note left) after
    /// the events played - its index and frame, reckoned through the
    /// tempo changes before it - kept while it is still ahead, so the
    /// events are looked through once in all, not once a block.
    ahead: Option<(usize, u64)>,
    /// It ended at a silence longer than `SILENCE_MOST_SECONDS`.
    silence: bool,
    /// The frame every voice last went quiet at, while none sounds: the
    /// silence is counted from here, not from when `render` looks.
    quiet_since: Option<u64>,
    /// Vibrato's place (a period 2^32) and step a frame.
    lfo: u32,
    lfo_step: u32,
    /// The reverb, once a song has sent to it.
    reverb: Option<Reverb>,
    /// A SoundFont (audio-k239-k242-1): a note its bank has a preset and
    /// a region for is played from its samples; any other, as before.
    bank: Option<Bank>,
}

impl Player {
    /// A song to be played at `rate` frames a second, for at most
    /// `limit` frames.
    pub fn new(song: Song, rate: u32, limit: u64) -> Player {
        Player::with_bank(song, rate, limit, None)
    }

    /// As `new`, its notes played from `bank`'s samples where it has
    /// them (audio-k239-k242-1).
    pub fn with_bank(song: Song, rate: u32, limit: u64, bank: Option<Bank>) -> Player {
        Player {
            events: song.events,
            next: 0,
            division: song.division,
            rate: rate.max(1),
            base_frame: 0,
            base_tick: 0,
            // 120 beats a minute, the specification's default.
            tempo: 500_000,
            frame: 0,
            limit,
            channels: [FRESH; 16],
            voices: [QUIET; VOICES],
            started: 0,
            most: 0,
            ended: false,
            ahead: None,
            silence: false,
            // Silent from the start, until a note.
            quiet_since: Some(0),
            lfo: 0,
            lfo_step: ((u128::from(VIBRATO_MILLIHERTZ) << 32) / (u128::from(rate.max(1)) * 1000)).min(u128::from(u32::MAX / 2)) as u32,
            reverb: None,
            bank,
        }
    }

    /// Voices from the SoundFont started for this note, if it has a
    /// preset with regions for it: how many (audio-k239-k242-1).
    fn note_on_bank(&mut self, channel: u8, key: u8, velocity: u8) -> usize {
        let state = self.channels[channel as usize];
        let Some(bank) = self.bank.as_ref() else { return 0 };
        let (bank_number, program) = if channel == 9 { (sf2::DRUMS, u16::from(state.program)) } else { (state.bank, u16::from(state.program)) };
        let Some(preset) = bank.preset(bank_number, program) else { return 0 };
        // At most four layers a note (a stereo pair, two velocity
        // splits), so a bank cannot take every voice with one key.
        let regions: Vec<sf2::Region> = bank.regions_for(preset, key, velocity).take(4).copied().collect();
        for region in &regions {
            // Its class's other voices on the channel stopped (a hi-hat
            // closed cuts the open one).
            if region.exclusive != 0 {
                for v in self.voices.iter_mut().filter(|v| v.channel == channel && v.exclusive == region.exclusive) {
                    v.stage = Stage::Off;
                }
            }
            let n = self.free_voice();
            self.started += 1;
            let frames = |tc: i32| ((u64::from(self.rate) * ratio(tc)) >> 32).clamp(1, u64::from(u32::MAX)) as u32;
            let mut voice = QUIET;
            voice.channel = channel;
            voice.key = key;
            voice.velocity = velocity;
            voice.age = self.started;
            voice.drum = channel == 9 && region.mode == 0;
            voice.exclusive = region.exclusive;
            voice.step = self.step(key, state.cents());
            let cents = (i32::from(key) - i32::from(region.root)) * region.scale + region.tune;
            let mut sf = SfVoice {
                at: u64::from(region.start) << 32,
                step: 0,
                end: region.end,
                loop_start: region.loop_start,
                loop_end: region.loop_end,
                mode: region.mode,
                gain: centibels(region.attenuation),
                pan: region.pan,
                cents,
                rate: region.rate,
            };
            sf.step = self.sf_step(&sf, state.cents());
            voice.sf = Some(sf);
            voice.wait = frames(region.delay).saturating_sub(1);
            voice.stage = if region.delay > -12_000 { Stage::Delay } else { Stage::Attack };
            voice.attack_step = (LEVEL_MAX / frames(region.attack)).max(1);
            voice.hold_frames = if region.hold > -12_000 { frames(region.hold) } else { 0 };
            voice.sustain_level = ((u64::from(LEVEL_MAX) * u64::from(centibels(region.sustain))) >> 16) as u32;
            voice.decay_step = ((LEVEL_MAX - voice.sustain_level) / frames(region.decay)).max(1);
            voice.release_frames = frames(region.release).min(self.frames_of_ms(RELEASE_MOST_MS));
            self.voices[n] = voice;
        }
        regions.len()
    }

    /// A SoundFont voice's step: its sample's rate made this one's, at
    /// its pitch and `offset` more cents.
    fn sf_step(&self, sf: &SfVoice, offset: i32) -> u64 {
        let step = u128::from(ratio(sf.cents + offset)) * u128::from(sf.rate) / u128::from(self.rate);
        // At most 64 samples a frame: past that it is noise anyway.
        u64::try_from(step).unwrap_or(u64::MAX).min(64 << 32)
    }

    /// Whether the song ended at a silence of more than
    /// `SILENCE_MOST_SECONDS` before its next note (midi-2), not at its
    /// end or its limit.
    pub fn ended_at_silence(&self) -> bool {
        self.silence
    }

    /// Frames played so far.
    pub fn frames(&self) -> u64 {
        self.frame
    }

    /// The most voices that sounded at once.
    pub fn voices_most(&self) -> usize {
        self.most
    }

    /// The frame an event at `tick` falls on.
    fn frame_of(&self, tick: u64) -> u64 {
        self.frame_from(self.base_frame, self.base_tick, self.tempo, tick)
    }

    /// The frame `tick` falls on, the tempo `tempo` from `base_tick`
    /// (at frame `base_frame`) on.
    fn frame_from(&self, base_frame: u64, base_tick: u64, tempo: u32, tick: u64) -> u64 {
        let ticks = u128::from(tick.saturating_sub(base_tick));
        let rate = u128::from(self.rate);
        let frames = match self.division {
            Division::Quarter(per_quarter) => ticks * u128::from(tempo) * rate / (u128::from(per_quarter) * 1_000_000),
            // 29 is 29.97 frames a second: 30000/1001.
            Division::Smpte { fps: 29, ticks: per_frame } => ticks * rate * 1001 / (u128::from(per_frame) * 30000),
            Division::Smpte { fps, ticks: per_frame } => ticks * rate / (u128::from(per_frame) * u128::from(fps)),
        };
        base_frame.saturating_add(u64::try_from(frames).unwrap_or(u64::MAX))
    }

    /// The frame of the next note on still to come - else of the last
    /// event - reckoned through the tempo changes on the way, as
    /// `render` will reckon them. Only while events are left.
    fn next_sound(&mut self) -> u64 {
        if let Some((index, frame)) = self.ahead {
            if index >= self.next {
                return frame;
            }
        }
        let (mut base_frame, mut base_tick, mut tempo) = (self.base_frame, self.base_tick, self.tempo);
        let last = self.events.len() - 1;
        for index in self.next..=last {
            let event = self.events[index];
            let at = self.frame_from(base_frame, base_tick, tempo, event.tick);
            match event.kind {
                Kind::On(..) => {
                    self.ahead = Some((index, at));
                    return at;
                }
                Kind::Tempo(new) => (base_frame, base_tick, tempo) = (at, event.tick, new),
                _ => {}
            }
            if index == last {
                self.ahead = Some((index, at));
                return at;
            }
        }
        // Not reached: the loop returns at `last` (events are left).
        self.frame
    }

    /// The pitch of `key` moved by `offset` cents (the channel's bend
    /// and tuning), as a phase step at this rate.
    fn step(&self, key: u8, offset: i32) -> u32 {
        // Cents from A4 (key 69, 440 Hz).
        let cents = (i32::from(key) - 69) * 100 + offset;
        let octave = cents.div_euclid(1200);
        let within = cents.rem_euclid(1200) as usize;
        let (semitone, part) = (within / 100, within % 100);
        // Between two semitones, straight: off by at most ~1.5 cents.
        let low = u64::from(SEMITONE[semitone]);
        let high = u64::from(SEMITONE[semitone + 1]);
        let ratio = low + (high - low) * part as u64 / 100;
        // 440 Hz in millihertz, times the ratio (16.16), moved by octaves.
        let mut millihertz = (440_000u64 * ratio) >> 16;
        if octave >= 0 {
            millihertz <<= octave.min(8);
        } else {
            millihertz >>= (-octave).min(16);
        }
        let step = (u128::from(millihertz) << 32) / (u128::from(self.rate) * 1000);
        // Above half the rate it would fold back: held just under.
        u32::try_from(step).unwrap_or(u32::MAX).min(u32::MAX / 2)
    }

    /// A reverb still ringing after the song: not yet `TAIL_QUIET_MS`
    /// silent, and not past `TAIL_MOST_MS`.
    fn ringing(&self) -> bool {
        let (quiet, most) = (self.frames_of_ms(TAIL_QUIET_MS), self.frames_of_ms(TAIL_MOST_MS));
        self.reverb.as_ref().is_some_and(|r| r.quiet < quiet && r.tail < most)
    }

    fn frames_of_ms(&self, ms: u32) -> u32 {
        (u64::from(ms) * u64::from(self.rate) / 1000).clamp(1, u64::from(u32::MAX)) as u32
    }

    /// A voice for a new note: a quiet one; else the quietest one being
    /// released; else the oldest.
    fn free_voice(&mut self) -> usize {
        if let Some(n) = self.voices.iter().position(|v| v.stage == Stage::Off) {
            return n;
        }
        let releasing = self.voices.iter().enumerate().filter(|(_, v)| v.stage == Stage::Release).min_by_key(|(_, v)| v.level);
        if let Some((n, _)) = releasing {
            return n;
        }
        self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(n, _)| n)
    }

    fn note_on(&mut self, channel: u8, key: u8, velocity: u8) {
        self.quiet_since = None;
        if self.note_on_bank(channel, key, velocity) > 0 {
            return;
        }
        let n = self.free_voice();
        self.started += 1;
        let state = self.channels[channel as usize];
        let mut voice = QUIET;
        voice.channel = channel;
        voice.key = key;
        voice.velocity = velocity;
        voice.age = self.started;
        voice.noise = 0x9E37_79B9 ^ (u32::from(key) << 8 | u32::from(channel)) ^ self.started as u32;
        if voice.noise == 0 {
            voice.noise = 1;
        }
        if channel == 9 {
            let (wave, pitch, decay_ms, loudness) = drum(key);
            voice.wave = wave;
            voice.drum = true;
            voice.loudness = loudness;
            voice.step = if wave == Wave::Noise { 0 } else { self.step(pitch, 0) };
            voice.level = LEVEL_MAX;
            voice.stage = Stage::Decay;
            voice.decay_step = (LEVEL_MAX / self.frames_of_ms(decay_ms)).max(1);
            voice.release_frames = self.frames_of_ms(20);
        } else {
            let sound = instrument(state.program);
            voice.wave = sound.wave;
            voice.step = self.step(key, state.cents());
            voice.stage = Stage::Attack;
            voice.attack_step = (LEVEL_MAX / self.frames_of_ms(sound.attack_ms)).max(1);
            voice.sustain_level = LEVEL_MAX / 255 * sound.sustain;
            voice.decay_step = ((LEVEL_MAX - voice.sustain_level) / self.frames_of_ms(sound.decay_ms)).max(1);
            voice.release_frames = self.frames_of_ms(sound.release_ms.min(RELEASE_MOST_MS));
        }
        self.voices[n] = voice;
    }

    fn note_off(&mut self, channel: u8, key: u8) {
        let pedal = self.channels[channel as usize].pedal;
        for voice in self.voices.iter_mut().filter(|v| v.channel == channel && v.key == key && !v.drum) {
            if matches!(voice.stage, Stage::Off | Stage::Release) {
                continue;
            }
            if pedal {
                voice.held = true;
            } else {
                voice.release();
            }
        }
    }

    fn control(&mut self, channel: u8, controller: u8, value: u8) {
        let state = &mut self.channels[channel as usize];
        match controller {
            0 => state.bank = u16::from(value),
            1 => state.modulation = value,
            7 => state.volume = value,
            10 => state.pan = value,
            11 => state.expression = value,
            91 => {
                state.reverb = value;
                if value > 0 && self.reverb.is_none() {
                    self.reverb = Some(Reverb::new(self.rate));
                }
            }
            // An RPN chosen (101 its high 7 bits, 100 its low), or an
            // NRPN (99, 98): data entry then goes to that, which this
            // does not keep - so to none.
            101 => state.rpn = (state.rpn & 0x7F) | u16::from(value) << 7,
            100 => state.rpn = (state.rpn & 0x3F80) | u16::from(value),
            98 | 99 => state.rpn = RPN_NULL,
            // Data entry, its high (6) and low (38) 7 bits, to the RPN.
            6 | 38 => {
                let high = controller == 6;
                match state.rpn {
                    // The bend's range: semitones, then cents.
                    0 if high => state.bend_range = i32::from(value) * 100 + state.bend_range % 100,
                    0 => state.bend_range = state.bend_range / 100 * 100 + i32::from(value.min(99)),
                    // Fine tuning, 14 bits about 8192, +-100 cents.
                    1 => {
                        let raw = (state.fine * 8192 / 100 + 8192).clamp(0, 0x3FFF);
                        let raw = if high { (raw & 0x7F) | i32::from(value) << 7 } else { (raw & 0x3F80) | i32::from(value) };
                        state.fine = (raw - 8192) * 100 / 8192;
                    }
                    // Coarse tuning: semitones about 64.
                    2 if high => state.coarse = i32::from(value) - 64,
                    _ => return,
                }
                self.retune(channel);
            }
            64 => {
                state.pedal = value >= 64;
                if !state.pedal {
                    for voice in self.voices.iter_mut().filter(|v| v.channel == channel && v.held) {
                        voice.release();
                    }
                }
            }
            // All sound off: at once.
            120 => {
                for voice in self.voices.iter_mut().filter(|v| v.channel == channel) {
                    voice.stage = Stage::Off;
                }
            }
            // Reset all controllers (the ones this keeps).
            121 => {
                state.expression = 127;
                state.pedal = false;
                state.bend = 0;
                state.modulation = 0;
                state.pressure = 0;
                state.rpn = RPN_NULL;
                for voice in self.voices.iter_mut().filter(|v| v.channel == channel) {
                    voice.pressure = 0;
                }
                for voice in self.voices.iter_mut().filter(|v| v.channel == channel && v.held) {
                    voice.release();
                }
                self.bend(channel, 0);
            }
            // All notes off: released (the pedal still holds them, as
            // the specification says).
            123 => {
                let pedal = state.pedal;
                for voice in self.voices.iter_mut().filter(|v| v.channel == channel && !v.drum) {
                    if pedal {
                        voice.held = !matches!(voice.stage, Stage::Off | Stage::Release);
                    } else {
                        voice.release();
                    }
                }
            }
            _ => {}
        }
    }

    fn bend(&mut self, channel: u8, bend: i16) {
        self.channels[channel as usize].bend = bend;
        self.retune(channel);
    }

    /// The channel's sounding voices to its bend and tuning now.
    fn retune(&mut self, channel: u8) {
        let cents = self.channels[channel as usize].cents();
        for n in 0..VOICES {
            let voice = self.voices[n];
            if voice.channel == channel && !voice.drum && voice.stage != Stage::Off {
                self.voices[n].step = self.step(voice.key, cents);
                if let Some(sf) = voice.sf {
                    let step = self.sf_step(&sf, cents);
                    if let Some(sf) = self.voices[n].sf.as_mut() {
                        sf.step = step;
                    }
                }
            }
        }
    }

    fn apply(&mut self, kind: Kind) {
        match kind {
            Kind::On(channel, key, velocity) => self.note_on(channel, key, velocity),
            Kind::Off(channel, key) => self.note_off(channel, key),
            Kind::Control(channel, controller, value) => self.control(channel, controller, value),
            Kind::Program(channel, program) => self.channels[channel as usize].program = program,
            Kind::Bend(channel, bend) => self.bend(channel, bend),
            Kind::Pressure(channel, value) => self.channels[channel as usize].pressure = value,
            Kind::KeyPressure(channel, key, value) => {
                for voice in self.voices.iter_mut().filter(|v| v.channel == channel && v.key == key && v.stage != Stage::Off) {
                    voice.pressure = value;
                }
            }
            Kind::Tempo(_) => {}
        }
    }

    /// One frame of every voice, mixed.
    fn mix(&mut self) -> (i16, i16) {
        let (mut left, mut right) = (0i64, 0i64);
        let mut send = 0i64;
        let mut heard = false;
        // Vibrato's sine now, -32767..=32767.
        let lfo = i64::from(SINE[(self.lfo >> 24) as usize]);
        self.lfo = self.lfo.wrapping_add(self.lfo_step);
        let samples: &[i16] = self.bank.as_ref().map_or(&[], |b| &b.samples);
        for voice in self.voices.iter_mut() {
            if voice.stage == Stage::Off {
                continue;
            }
            let state = self.channels[voice.channel as usize];
            // The step moved by up to VIBRATO_CENTS: a cent is a ratio
            // of about 1 + 1/1731.
            let depth = if voice.drum { 0 } else { state.modulation.max(state.pressure).max(voice.pressure) };
            let wobble = if depth == 0 { 0 } else { (i64::from(voice.step) * VIBRATO_CENTS * i64::from(depth) * lfo / (127 * 32767 * 1731)) as i32 };
            let released = voice.stage == Stage::Release;
            let (wave, pan) = match voice.sf.as_mut() {
                // A SoundFont voice (audio-k239-k242-1): its sample, at
                // its region's attenuation; its region's pan added to the
                // channel's (each -500..500 of the way).
                Some(sf) => {
                    let extra = if wobble == 0 { 0 } else { (i128::from(sf.step) * i128::from(wobble) / i128::from(voice.step.max(1))) as i64 };
                    let Some(value) = sf.next(samples, released, extra) else {
                        voice.stage = Stage::Off;
                        continue;
                    };
                    let pan = ((i64::from(state.pan) - 64) * 500 / 64 + i64::from(sf.pan)).clamp(-500, 500);
                    ((i64::from(value) * i64::from(sf.gain)) >> 16, ((pan + 500) * 128 / 1000).min(127))
                }
                None => (i64::from(voice.wave(wobble)), i64::from(state.pan)),
            };
            // Loudness: the envelope (20 bits), the velocity, the
            // channel's volume and expression (7 bits each), a drum's
            // own (8 bits) - straight, not on a curve.
            let mut gain = i64::from(voice.level >> 4) * i64::from(voice.velocity) * i64::from(state.volume) * i64::from(state.expression);
            if voice.drum {
                gain = gain * i64::from(voice.loudness) / 255;
            }
            // 16 + 21 bits of gain: back to 16 (127^3 is about 2^21).
            let sample = (wave * gain) >> 37;
            // Pan: the middle both sides at full, the ends one side.
            left += sample * ((127 - pan) * 2).min(127) / 127;
            right += sample * (pan * 2).min(127) / 127;
            send += sample * i64::from(state.reverb) / 127;
            voice.advance();
            heard |= voice.stage != Stage::Off;
        }
        if let Some(reverb) = self.reverb.as_mut() {
            let (l, r) = reverb.run(send.clamp(-(1 << 24), 1 << 24) as i32);
            left += i64::from(l);
            right += i64::from(r);
            reverb.quiet = if l.abs() <= 1 && r.abs() <= 1 { reverb.quiet.saturating_add(1) } else { 0 };
            if self.ended && !heard {
                reverb.tail = reverb.tail.saturating_add(1);
            }
        }
        if !heard && self.quiet_since.is_none() {
            // The last voice went quiet in this frame: silence from the
            // next.
            self.quiet_since = Some(self.frame + 1);
        }
        // Several voices at once: a little headroom, then held in.
        let clamp = |v: i64| (v / 2).clamp(-32768, 32767) as i16;
        (clamp(left), clamp(right))
    }

    /// The next frames, interleaved stereo, into `out`: how many frames
    /// were written - 0 once the song has ended (its last event played
    /// and every voice quiet) or reached its limit.
    pub fn render(&mut self, out: &mut [i16]) -> usize {
        let room = out.len() / 2;
        let mut written = 0;
        while written < room {
            if self.frame >= self.limit || self.silence {
                break;
            }
            // The events due now.
            while let Some(&event) = self.events.get(self.next) {
                let at = self.frame_of(event.tick);
                if at > self.frame {
                    break;
                }
                if let Kind::Tempo(tempo) = event.kind {
                    // Reckoned from here on at the new tempo.
                    self.base_frame = at;
                    self.base_tick = event.tick;
                    self.tempo = tempo;
                }
                self.apply(event.kind);
                self.next += 1;
            }
            if self.next >= self.events.len() && !self.ended {
                // The song is over: what is still held is let go.
                self.ended = true;
                for voice in self.voices.iter_mut() {
                    voice.release();
                }
            }
            let sounding = self.voices.iter().filter(|v| v.stage != Stage::Off).count();
            self.most = self.most.max(sounding);
            if self.ended && sounding == 0 && !self.ringing() {
                break;
            }
            // Silent - every voice off: no note held, no release or
            // drum dying away, none kept by the pedal (those stay in
            // their sustain) - and the next note more than a minute
            // after the last voice went quiet: the song ends here, not
            // after the wait. (Quiet by an all-sound-off, at an event:
            // counted from now.)
            if sounding == 0 && !self.ended {
                let since = *self.quiet_since.get_or_insert(self.frame);
                let gap = self.next_sound().saturating_sub(since);
                if gap > SILENCE_MOST_SECONDS * u64::from(self.rate) {
                    self.silence = true;
                    self.ended = true;
                    break;
                }
            }
            // Up to the next event, the limit or the room left.
            let until = self.events.get(self.next).map_or(u64::MAX, |e| self.frame_of(e.tick));
            let mut run = (until - self.frame).min(self.limit - self.frame).min((room - written) as u64) as usize;
            // A reverb's tail looked at often, to end close to its end.
            if self.reverb.is_some() && self.ended {
                run = run.min(256);
            }
            for _ in 0..run.max(1) {
                let (l, r) = self.mix();
                out[2 * written] = l;
                out[2 * written + 1] = r;
                written += 1;
                self.frame += 1;
            }
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smf::{Division, Song};

    fn player() -> Player {
        Player::new(Song { format: 0, tracks: 1, division: Division::Quarter(480), events: Vec::new() }, 48000, 48000)
    }

    #[test]
    fn a_new_note_takes_a_quiet_voice_then_the_quietest_releasing_then_the_oldest() {
        let mut p = player();
        for key in 0..VOICES as u8 {
            p.note_on(0, 30 + key, 100);
        }
        // As if they had sounded a while: all at full level.
        for voice in p.voices.iter_mut() {
            voice.level = LEVEL_MAX;
        }
        // All busy, none releasing: the oldest is taken - made the one
        // in the sixth place, so the test tells it from the first.
        p.voices[5].age = 0;
        let oldest = p.voices[5].key;
        p.note_on(0, 100, 100);
        assert_eq!(p.voices[5].key, 100);
        let keys: Vec<u8> = p.voices.iter().map(|v| v.key).collect();
        assert!(!keys.contains(&oldest) && keys.contains(&30) && keys.contains(&31));
        // Two released, one quieter: that one is taken, not the oldest.
        p.note_off(0, 40);
        p.note_off(0, 41);
        let quieter = p.voices.iter().position(|v| v.key == 41).unwrap();
        p.voices[quieter].level = 10;
        p.note_on(0, 101, 100);
        let keys: Vec<u8> = p.voices.iter().map(|v| v.key).collect();
        assert!(!keys.contains(&41) && keys.contains(&40) && keys.contains(&31) && keys.contains(&101));
        // A voice gone quiet is taken before any of those.
        let quiet = p.voices.iter().position(|v| v.key == 50).unwrap();
        p.voices[quiet].stage = Stage::Off;
        p.note_on(0, 102, 100);
        assert_eq!(p.voices[quiet].key, 102);
        assert!(p.voices.iter().any(|v| v.key == 40));
    }
}
