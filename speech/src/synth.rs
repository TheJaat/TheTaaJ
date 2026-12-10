//! Phonemes to sound: a formant synthesizer in the manner of Klatt's
//! (D. H. Klatt, "Software for a cascade/parallel formant synthesizer",
//! JASA 67, 1980), much reduced.
//!
//! Every 5 ms (a frame) the synthesizer knows what it aims at: the
//! three formants, how loud the voice is, how loud the noise is and
//! where the noise is centred. The aims move from one phoneme's to the
//! next smoothly (each follows its target with a time constant), which
//! is most of what makes a "B" heard as a B: the formants of the vowel
//! after it rising out of the low frequencies.
//!
//! Each sample:
//!
//!   voice  - a glottal pulse at the pitch (Rosenberg's shape, its
//!            derivative: the lips pass on how the airflow changes)
//!   breath - noise, added to the voice for H and after P, T, K
//!   the two through four resonators in a row (F1, F2, F3, and a fixed
//!            F4): the mouth
//!   noise  - for S, SH, F and the bursts of stops, through one
//!            resonator at the sound's own centre, added alongside
//!
//! A resonator is y[n] = a x[n] + b y[n-1] + c y[n-2]; its three numbers
//! come from the formant's frequency and bandwidth once a frame (in
//! floating point, with the few functions below - no libm), and the
//! samples are filtered in 64-bit integers with the numbers scaled by
//! 2^14: no floating point per sample.
//!
//! The whole utterance is made, then scaled so that its loudest sample
//! is at 80% of full scale (a screen reader's phrases are short).

use alloc::vec::Vec;

use crate::phoneme::{sound, Kind, Phoneme, Sound};

/// How the voice speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Voice {
    /// The pitch at the start of a phrase, Hz. It falls through the phrase.
    pub pitch: u16,
    /// How fast: 100 is the normal rate, 200 twice as fast. 25 to 400.
    pub rate: u16,
    /// How loud, 0 to 100.
    pub volume: u8,
}

impl Default for Voice {
    fn default() -> Voice {
        Voice { pitch: 115, rate: 130, volume: 80 }
    }
}

/// The settings a voice is read from (voice-1), in the machine's settings
/// (settingsd): `speech.rate`, `speech.pitch` and `speech.volume`.
pub const SETTINGS_PREFIX: &str = "speech.";

/// Each setting's name and range: a value past them is brought to the
/// nearer end. Volume has a floor, not 0 (the coordinator's rule): the
/// voice is the screen reader's, and a blind user cannot read a screen
/// to undo a silent one.
pub const RATE_RANGE: (u16, u16) = (25, 400);
pub const PITCH_RANGE: (u16, u16) = (50, 300);
pub const VOLUME_RANGE: (u16, u16) = (20, 100);

/// How a setting was taken (voice-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// As written.
    Kept,
    /// Past its range: this value instead.
    Clamped(u16),
    /// Not a whole number: the setting left as it was.
    Refused,
    /// Not a voice's setting (another `speech.` name): nothing changed.
    Unknown,
}

impl Voice {
    /// `name=value`, from the settings (any text: never a panic). The
    /// default again for an empty value - a setting removed.
    pub fn take(&mut self, name: &str, value: &str) -> Taken {
        let (field, (least, most), default) = match name {
            "speech.rate" => (0, RATE_RANGE, Voice::default().rate),
            "speech.pitch" => (1, PITCH_RANGE, Voice::default().pitch),
            "speech.volume" => (2, VOLUME_RANGE, u16::from(Voice::default().volume)),
            _ => return Taken::Unknown,
        };
        let value = value.trim();
        let (number, taken) = if value.is_empty() {
            (default, Taken::Kept)
        } else if !value.bytes().all(|b| b.is_ascii_digit()) {
            return Taken::Refused;
        } else {
            // Digits too many for a u16 are past the top.
            let wanted = value.parse::<u64>().unwrap_or(u64::MAX);
            let number = wanted.clamp(u64::from(least), u64::from(most)) as u16;
            (number, if u64::from(number) == wanted { Taken::Kept } else { Taken::Clamped(number) })
        };
        match field {
            0 => self.rate = number,
            1 => self.pitch = number,
            _ => self.volume = number as u8,
        }
        taken
    }
}

const FRAME_MS: u32 = 5;
/// Q14: the resonators' numbers are scaled by this.
const ONE: f32 = 16384.0;

// ---- the few functions of floating point needed, once a frame --------

const PI: f32 = core::f32::consts::PI;

/// cos(x), to about 1e-7.
fn cos(x: f32) -> f32 {
    // To [-pi, pi], then to [0, pi/2] by symmetry.
    let turns = x / (2.0 * PI);
    let whole = if turns >= 0.0 { (turns + 0.5) as i64 } else { (turns - 0.5) as i64 };
    let mut x = x - whole as f32 * 2.0 * PI;
    if x < 0.0 {
        x = -x;
    }
    let (x, sign) = if x > PI / 2.0 { (PI - x, -1.0) } else { (x, 1.0) };
    let x2 = x * x;
    // Taylor's series to x^12: the next term is below 1e-8 here.
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..=6 {
        term = -term * x2 / ((2 * k - 1) * (2 * k)) as f32;
        sum += term;
    }
    sign * sum
}

/// e^-y for y >= 0.
fn exp_neg(y: f32) -> f32 {
    if y > 30.0 {
        return 0.0;
    }
    // e^-y = (e^-(y/64))^64; the small one by its series.
    let z = y / 64.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..=6 {
        term = -term * z / k as f32;
        sum += term;
    }
    for _ in 0..6 {
        sum *= sum;
    }
    sum
}

// ---- resonators --------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Resonator {
    a: i64,
    b: i64,
    c: i64,
    y1: i64,
    y2: i64,
}

impl Resonator {
    /// Set to `frequency` and `bandwidth` (Hz) at `rate` samples a second.
    /// `peak`: gain 1 at the centre (for the noise); else gain 1 at 0 Hz
    /// (Klatt's, for the cascade: the formants then shape the voice's
    /// own fall with frequency, as a mouth does).
    fn set(&mut self, frequency: f32, bandwidth: f32, rate: f32, peak: bool) {
        let nyquist = rate / 2.0 - 100.0;
        let frequency = if frequency > nyquist { nyquist } else { frequency };
        let r = exp_neg(PI * bandwidth / rate);
        let theta = 2.0 * PI * frequency / rate;
        let b = 2.0 * r * cos(theta);
        let c = -r * r;
        let a = if peak {
            // The gain at the centre is about a / ((1 - r) 2 sin(theta)).
            let sin = cos(theta - PI / 2.0);
            (1.0 - r) * 2.0 * if sin > 0.05 { sin } else { 0.05 }
        } else {
            1.0 - b - c
        };
        self.a = (a * ONE) as i64;
        self.b = (b * ONE) as i64;
        self.c = (c * ONE) as i64;
    }

    fn step(&mut self, x: i64) -> i64 {
        let y = (self.a * x + self.b * self.y1 + self.c * self.y2) >> 14;
        // Never runs away (r < 1), but a bound costs nothing.
        let y = y.clamp(-(1 << 40), 1 << 40);
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

// ---- what each frame aims at -------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Aim {
    formants: [f32; 3],
    bandwidths: [f32; 3],
    /// The voice, the breath and the noise: 0 to 1.
    voice: f32,
    breath: f32,
    noise: f32,
    noise_centre: f32,
    noise_width: f32,
}

impl Aim {
    fn silent(formants: [f32; 3]) -> Aim {
        Aim {
            formants,
            bandwidths: [80.0, 110.0, 160.0],
            voice: 0.0,
            breath: 0.0,
            noise: 0.0,
            noise_centre: 3000.0,
            noise_width: 2000.0,
        }
    }
}

/// A stretch of frames with one aim (gliding to `end` for a diphthong).
#[derive(Clone, Copy, Debug)]
struct Segment {
    aim: Aim,
    end: [f32; 3],
    frames: u32,
    /// The phrase ends after this one, as a question.
    question: bool,
    /// A pause: the pitch contour starts again after it.
    pause: bool,
    /// A long, stressed-sounding vowel: a little higher.
    accent: bool,
}

fn floats(f: [u16; 3]) -> [f32; 3] {
    [f[0] as f32, f[1] as f32, f[2] as f32]
}

fn frames(ms: u32, rate: u16) -> u32 {
    let rate = u32::from(rate.clamp(25, 400));
    (ms * 100 / rate / FRAME_MS).max(1)
}

/// The phonemes as segments.
fn segments(phonemes: &[Phoneme], voice: &Voice) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let neutral = [500.0, 1500.0, 2500.0];
    let next_sound = |i: usize| phonemes[i + 1..].iter().find_map(|&p| sound(p));
    for (i, &p) in phonemes.iter().enumerate() {
        let last_formants = out.last().map(|s| s.end).unwrap_or(neutral);
        match p {
            Phoneme::Pause(ms) => out.push(Segment {
                aim: Aim::silent(last_formants),
                end: last_formants,
                frames: frames(u32::from(ms), voice.rate),
                question: false,
                pause: true,
                accent: false,
            }),
            Phoneme::Question => {
                if let Some(last) = out.iter_mut().rev().find(|s| !s.pause) {
                    last.question = true;
                }
            }
            Phoneme::Sound(_) => {
                let s: &Sound = sound(p).unwrap();
                let next = next_sound(i);
                sound_segments(s, next, voice, &mut out);
            }
        }
    }
    out
}

fn sound_segments(s: &Sound, next: Option<&Sound>, voice: &Voice, out: &mut Vec<Segment>) {
    let f = floats(s.formants);
    let ms = u32::from(s.ms);
    let level = f32::from(s.noise_level) / 100.0;
    let plain = |aim: Aim, end: [f32; 3], ms: u32| Segment {
        aim,
        end,
        frames: frames(ms, voice.rate),
        question: false,
        pause: false,
        accent: false,
    };
    let mut aim = Aim::silent(f);
    aim.noise_centre = f32::from(s.noise);
    aim.noise_width = f32::from(s.noise_width);
    let before_vowel = next.is_some_and(|n| matches!(n.kind, Kind::Vowel | Kind::Diphthong | Kind::Approximant));
    match s.kind {
        Kind::Vowel | Kind::Diphthong => {
            aim.voice = 1.0;
            aim.bandwidths = [70.0, 100.0, 150.0];
            let mut seg = plain(aim, floats(s.end), ms);
            seg.accent = ms >= 130;
            out.push(seg);
        }
        Kind::Approximant => {
            aim.voice = 0.7;
            out.push(plain(aim, f, ms));
        }
        Kind::Nasal => {
            aim.voice = 0.45;
            aim.bandwidths = [100.0, 200.0, 300.0];
            out.push(plain(aim, f, ms));
        }
        Kind::Fricative => {
            aim.noise = level;
            out.push(plain(aim, f, ms));
        }
        Kind::VoicedFricative => {
            aim.noise = level;
            aim.voice = 0.45;
            out.push(plain(aim, f, ms));
        }
        Kind::Aspirate => {
            // The breath through the next sound's mouth.
            let mouth = next.map(|n| floats(n.formants)).unwrap_or(f);
            let mut aim = Aim::silent(mouth);
            aim.breath = level;
            out.push(plain(aim, mouth, ms));
        }
        Kind::Stop | Kind::VoicedStop => {
            let voiced = s.kind == Kind::VoicedStop;
            let affricate = s.name == "CH" || s.name == "JH";
            // The closure: silence, or a murmur of voice for B, D, G.
            let mut closure = Aim::silent(f);
            if voiced {
                closure.voice = 0.12;
                closure.bandwidths = [150.0, 300.0, 400.0];
            }
            let closure_ms = if affricate { ms * 35 / 100 } else { ms * 55 / 100 };
            out.push(plain(closure, f, closure_ms));
            // The release: a burst, or for CH and JH a stretch of SH's noise.
            let mut burst = aim;
            burst.noise = level;
            burst.voice = if voiced { 0.3 } else { 0.0 };
            let burst_ms = if affricate {
                ms - closure_ms
            } else if voiced {
                10
            } else {
                15
            };
            out.push(plain(burst, f, burst_ms));
            // P, T, K before a vowel: breath, the vowel's formants rising in it.
            if !voiced && before_vowel && !affricate {
                let mouth = next.map(|n| floats(n.formants)).unwrap_or(f);
                let mut breath = Aim::silent(mouth);
                breath.breath = 0.35;
                out.push(plain(breath, mouth, 30));
            }
        }
    }
}

// ---- making the sound ---------------------------------------------------

/// The glottal pulse's derivative over one period, 256 points, scaled to
/// +-8192 at most.
fn pulse_table() -> [i32; 256] {
    // Rosenberg's pulse: rising 0..0.4 of the period, falling 0.4..0.56,
    // closed after.
    let rise = 0.40f32;
    let fall = 0.16f32;
    let flow = |t: f32| -> f32 {
        if t < rise {
            0.5 * (1.0 - cos(PI * t / rise))
        } else if t < rise + fall {
            cos(PI * (t - rise) / (2.0 * fall))
        } else {
            0.0
        }
    };
    let mut raw = [0f32; 256];
    let mut most = 0f32;
    for (i, out) in raw.iter_mut().enumerate() {
        let t0 = i as f32 / 256.0;
        let t1 = (i + 1) as f32 / 256.0;
        *out = flow(t1) - flow(t0);
        let size = if *out < 0.0 { -*out } else { *out };
        if size > most {
            most = size;
        }
    }
    let mut table = [0i32; 256];
    for (t, r) in table.iter_mut().zip(raw.iter()) {
        *t = (r / most * 8192.0) as i32;
    }
    table
}

/// Moves `value` toward `target` by `share` of the way.
fn toward(value: &mut f32, target: f32, share: f32) {
    *value += (target - *value) * share;
}

/// The noise's loudness beside the voice's (set by the S test below).
const FRICATION_GAIN: i64 = 4;

/// `phonemes` as mono 16-bit samples at `sample_rate`.
pub fn render(phonemes: &[Phoneme], voice: &Voice, sample_rate: u32) -> Vec<i16> {
    let segments = segments(phonemes, voice);
    let rate = sample_rate.clamp(8000, 96000);
    let per_frame = (rate * FRAME_MS / 1000) as usize;
    let total: u32 = segments.iter().map(|s| s.frames).sum();
    let mut out: Vec<i32> = Vec::with_capacity(total as usize * per_frame);
    let table = pulse_table();
    let ratef = rate as f32;

    // The phrases, for the pitch: for each segment, the first frame of
    // its phrase, the phrase's length, and whether it is a question.
    let mut phrase_of = Vec::with_capacity(segments.len());
    {
        let mut start = 0u32;
        let mut first_segment = 0;
        let mut frame = 0u32;
        for (i, s) in segments.iter().enumerate() {
            if s.pause || i + 1 == segments.len() {
                let end = frame + if s.pause { 0 } else { s.frames };
                let question = segments[first_segment..=i].iter().any(|s| s.question);
                for _ in first_segment..=i {
                    phrase_of.push((start, (end - start).max(1), question));
                }
                start = frame + s.frames;
                first_segment = i + 1;
            }
            frame += s.frames;
        }
    }

    let mut formants = segments.first().map(|s| s.aim.formants).unwrap_or([500.0, 1500.0, 2500.0]);
    let mut bandwidths = [80.0f32, 110.0, 160.0];
    let (mut voice_level, mut breath, mut noise) = (0f32, 0f32, 0f32);
    let mut noise_centre = 3000f32;
    let mut noise_width = 2000f32;
    let mut cascade = [Resonator::default(); 4];
    cascade[3].set(3500.0, 250.0, ratef, false);
    let mut fricative = Resonator::default();
    let mut phase: u32 = 0;
    let mut seed: u32 = 0x2545_F491;
    let base = f32::from(voice.pitch.clamp(50, 400));

    let mut frame_no = 0u32;
    for (i, seg) in segments.iter().enumerate() {
        let (phrase_start, phrase_len, question) = phrase_of[i];
        for k in 0..seg.frames {
            // Where this frame aims: a diphthong glides from start to end.
            let along = (k as f32 + 0.5) / seg.frames as f32;
            let mut aim_f = seg.aim.formants;
            for (j, f) in aim_f.iter_mut().enumerate() {
                *f += (seg.end[j] - *f) * along;
            }
            for j in 0..3 {
                toward(&mut formants[j], aim_f[j], 0.35); // ~12 ms
                toward(&mut bandwidths[j], seg.aim.bandwidths[j], 0.5);
            }
            toward(&mut voice_level, seg.aim.voice, 0.6); // ~5 ms
            toward(&mut breath, seg.aim.breath, 0.6);
            toward(&mut noise, seg.aim.noise, 0.75);
            toward(&mut noise_centre, seg.aim.noise_centre, 0.75);
            toward(&mut noise_width, seg.aim.noise_width, 0.75);

            // The pitch: falling through the phrase; rising at the end of
            // a question; a little higher on a long vowel.
            let into = frame_no.saturating_sub(phrase_start) as f32 / phrase_len as f32;
            let into = if into > 1.0 { 1.0 } else { into };
            let mut pitch = base * (1.12 - 0.28 * into);
            if question && into > 0.7 {
                pitch = base * (0.92 + (into - 0.7) * 1.6);
            }
            if seg.accent {
                pitch *= 1.06;
            }
            let step = (pitch / ratef * 4_294_967_296.0) as u32;

            for (j, r) in cascade.iter_mut().take(3).enumerate() {
                r.set(formants[j], bandwidths[j], ratef, false);
            }
            fricative.set(noise_centre, noise_width, ratef, true);
            let voice_q = (voice_level * 256.0) as i64;
            let breath_q = (breath * 256.0) as i64;
            let noise_q = (noise * 256.0) as i64;

            for _ in 0..per_frame {
                phase = phase.wrapping_add(step);
                let glottal = i64::from(table[(phase >> 24) as usize]);
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let white = i64::from((seed >> 19) as i32 - 4096); // +-4096
                let mut x = (glottal * voice_q + white * breath_q) >> 8;
                for r in cascade.iter_mut() {
                    x = r.step(x);
                }
                let hiss = fricative.step((white * noise_q) >> 8) * FRICATION_GAIN;
                out.push((x + hiss).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
            }
            frame_no += 1;
        }
    }

    // Scaled so the loudest sample is at 80% of full scale, times the
    // volume; never more than 64 times louder (a near-silent text stays
    // near-silent rather than become loud noise).
    let peak = out.iter().map(|&s| i64::from(s).abs()).max().unwrap_or(0).max(1);
    let wanted = 32767 * 80 / 100 * i64::from(voice.volume.min(100)) / 100;
    let scale_q = ((wanted << 16) / peak).min(64 << 16);
    out.iter().map(|&s| ((i64::from(s) * scale_q) >> 16).clamp(-32767, 32767) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phoneme::by_name;

    fn rms(samples: &[i16]) -> f64 {
        (samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / samples.len().max(1) as f64).sqrt()
    }

    #[test]
    fn the_functions_are_right() {
        for i in -40..40 {
            let x = i as f32 * 0.37;
            assert!((cos(x) - x.cos()).abs() < 1e-5, "cos({x})");
        }
        for i in 0..60 {
            let y = i as f32 * 0.2;
            assert!((exp_neg(y) - (-y).exp()).abs() < 1e-5, "exp(-{y})");
        }
    }

    /// The pitch of a voiced stretch: the strongest repetition between
    /// 60 and 300 Hz (autocorrelation).
    fn pitch_of(samples: &[i16], rate: u32) -> f64 {
        let x: Vec<f64> = samples.iter().map(|&s| f64::from(s)).collect();
        let (low, high) = ((rate / 300) as usize, (rate / 60) as usize);
        let mut best = (0.0, low);
        for lag in low..=high.min(x.len() / 2) {
            let sum: f64 = x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
            let norm = sum / (x.len() - lag) as f64;
            if norm > best.0 {
                best = (norm, lag);
            }
        }
        f64::from(rate) / best.1 as f64
    }

    #[test]
    fn a_vowel_has_the_voice_pitch() {
        let aa = by_name("AA").unwrap();
        let voice = Voice { pitch: 120, rate: 25, volume: 100 }; // long and slow
        let samples = render(&[aa], &voice, 22050);
        // The middle, where the pitch has fallen from 1.12 times the voice's
        // toward 0.84 times: about 120 Hz.
        let n = samples.len();
        let pitch = pitch_of(&samples[n * 2 / 5..n * 3 / 5], 22050);
        assert!((100.0..140.0).contains(&pitch), "pitch {pitch}");
    }

    #[test]
    fn length_follows_the_phonemes_and_rate() {
        let text = crate::phonemes("hello world");
        let normal = render(&text, &Voice { rate: 100, ..Voice::default() }, 22050);
        let fast = render(&text, &Voice { rate: 200, ..Voice::default() }, 22050);
        let ms = normal.len() as u32 * 1000 / 22050;
        assert!((400..1400).contains(&ms), "hello world took {ms} ms");
        let ratio = normal.len() as f64 / fast.len() as f64;
        assert!((1.7..2.3).contains(&ratio), "twice as fast is {ratio} times shorter");
    }

    #[test]
    fn loud_but_not_clipped_and_quiet_in_pauses() {
        let samples = crate::speak("Window terminal, focus.", &Voice::default(), 22050);
        let peak = samples.iter().map(|&s| i32::from(s).abs()).max().unwrap();
        assert!(peak > 20000 && peak < 32767, "peak {peak}");
        assert!(rms(&samples) > 1500.0, "rms {}", rms(&samples));
        // (A lone "," is said by its name: a key echoed.)
        assert!(crate::phonemes(",,").is_empty(), "punctuation alone is nothing to say");
        let gap = render(&[by_name("AA").unwrap(), Phoneme::Pause(300), by_name("AA").unwrap()], &Voice::default(), 22050);
        let n = gap.len();
        let middle = &gap[n * 45 / 100..n * 55 / 100];
        assert!(rms(middle) < 100.0, "the pause is not quiet: {}", rms(middle));
    }

    #[test]
    fn s_is_hiss_and_quieter_than_a_vowel() {
        let voice = Voice { rate: 50, ..Voice::default() };
        let aa = render(&[by_name("AA").unwrap()], &voice, 22050).len();
        let both = render(&[by_name("AA").unwrap(), by_name("S").unwrap()], &voice, 22050);
        let vowel = &both[aa / 4..aa * 3 / 4];
        let s = &both[aa + (both.len() - aa) / 4..both.len() - (both.len() - aa) / 4];
        let ratio = rms(s) / rms(vowel);
        assert!((0.15..0.7).contains(&ratio), "S against the vowel: {ratio}");
        // S is noise high up: it crosses zero far more often than a vowel.
        let crossings = |x: &[i16]| x.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count() as f64 / x.len() as f64;
        assert!(crossings(s) > 3.0 * crossings(vowel), "S {} vowel {}", crossings(s), crossings(vowel));
    }

    #[test]
    fn a_question_rises_at_the_end() {
        // The same word said and asked: the end of its vowel higher asked.
        let voice = Voice { rate: 40, ..Voice::default() };
        let tail = |x: &Vec<i16>| {
            let end = x.iter().rposition(|&s| s.abs() > 3000).unwrap();
            pitch_of(&x[end - end / 6..end], 22050)
        };
        let said = crate::speak("you", &voice, 22050);
        let asked = crate::speak("you?", &voice, 22050);
        assert!(tail(&asked) > tail(&said) * 1.15, "asked {} said {}", tail(&asked), tail(&said));
    }
}
