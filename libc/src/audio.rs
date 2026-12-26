//! taaj/audio.h (K236, k236-video-2): sound for C programs - taaj::audio's
//! client under C names. The header says what each call does; this file
//! says how.
//!
//! A `taaj_audio` is an `Audio` (a stream of the audio service's) and the
//! size of the started format's frame, on the heap, owned by the C
//! program until taaj_audio_close. Samples are sent in pieces of whole
//! frames: a frame is never split between two requests.
//!
//! Two threads may call at once (the header says which calls): every
//! request has an answer channel of its own (`Audio::ask`), the frame's
//! size is an atomic, and nothing else is changed after the stream is
//! opened.

use crate::errno::{errno, EAGAIN, EBUSY, EINVAL, EIO, ENOENT, ENOMEM, ENOTSUP};
use abi::audio as wire;
use alloc::boxed::Box;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};
use taaj::audio::{Audio, AudioError, SAMPLES_MAX};
use taaj::Error;

/// TAAJ_AUDIO_CHANNELS_MAX.
pub const CHANNELS_MAX: c_uint = 8;
/// The highest rate the service takes (`hda::mix::Format`).
pub const RATE_MAX: u32 = 192_000;

pub struct CAudio {
    audio: Audio,
    /// Bytes a frame of the started format: 0 until started.
    frame: AtomicUsize,
}

/// struct taaj_audio_latency.
#[repr(C)]
pub struct Latency {
    pub playing: c_int,
    pub lead: u32,
    pub lead_most: u32,
    pub underruns: u32,
}

/// struct taaj_audio_position.
#[repr(C)]
pub struct Position {
    pub played: u64,
    pub gaps: u32,
    pub card_underruns: u32,
}

fn fail<T>(code: c_int, value: T) -> T {
    errno.store(code, Ordering::Relaxed);
    value
}

/// The header's errno for an error of the service's.
pub fn audio_errno(error: AudioError) -> c_int {
    match error {
        AudioError::NoCard => ENOENT,
        AudioError::Refused(wire::BUSY) => EBUSY,
        AudioError::Refused(wire::UNSUPPORTED) => ENOTSUP,
        AudioError::Refused(_) => EIO,
        AudioError::Unreachable(Error::TimedOut) => EAGAIN,
        AudioError::Unreachable(Error::OutOfMemory | Error::TooManyHandles) => ENOMEM,
        AudioError::Unreachable(_) => EIO,
    }
}

/// The most bytes of one request that are whole frames of `frame` bytes.
pub fn piece_bytes(frame: usize) -> usize {
    if frame == 0 || frame > SAMPLES_MAX {
        0
    } else {
        SAMPLES_MAX - SAMPLES_MAX % frame
    }
}

/// The stream's result as the header's 0 or -1.
fn status(result: Result<(), AudioError>) -> c_int {
    match result {
        Ok(()) => 0,
        Err(error) => fail(audio_errno(error), -1),
    }
}

#[no_mangle]
pub extern "C" fn taaj_audio_open() -> *mut CAudio {
    match Audio::find() {
        Ok(audio) => Box::into_raw(Box::new(CAudio { audio, frame: AtomicUsize::new(0) })),
        Err(error) => fail(audio_errno(error), ptr::null_mut()),
    }
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed before, and no
/// other call on it is under way.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_close(audio: *mut CAudio) {
    if !audio.is_null() {
        // SAFETY: made by Box::into_raw in taaj_audio_open; given back once.
        drop(unsafe { Box::from_raw(audio) });
    }
}

/// The stream behind a C pointer, if it is not NULL.
///
/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed.
unsafe fn stream<'a>(audio: *const CAudio) -> Option<&'a CAudio> {
    // SAFETY: the caller's.
    unsafe { audio.as_ref() }
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_start(audio: *mut CAudio, rate: u32, channels: c_uint) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    if !(1..=RATE_MAX).contains(&rate) || !(1..=CHANNELS_MAX).contains(&channels) {
        return fail(ENOTSUP, -1);
    }
    let result = s.audio.start(rate, channels as u8);
    if result.is_ok() {
        s.frame.store(2 * channels as usize, Ordering::Relaxed);
    }
    status(result)
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed; `samples` has
/// `length` bytes (or `length` is 0).
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_samples(audio: *mut CAudio, samples: *const c_void, length: usize) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    let frame = s.frame.load(Ordering::Relaxed);
    if length == 0 {
        return 0;
    }
    if samples.is_null() || frame == 0 || length % frame != 0 {
        return fail(EINVAL, -1);
    }
    // SAFETY: the caller's: `length` bytes at `samples`.
    let bytes = unsafe { core::slice::from_raw_parts(samples.cast::<u8>(), length) };
    for piece in bytes.chunks(piece_bytes(frame)) {
        if let Err(error) = s.audio.samples(piece) {
            return fail(audio_errno(error), -1);
        }
    }
    0
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_drain(audio: *mut CAudio) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    status(s.audio.drain())
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_stop(audio: *mut CAudio) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    status(s.audio.stop())
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed; `out` is NULL or
/// points at a struct taaj_audio_latency.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_latency(audio: *mut CAudio, out: *mut Latency) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    if out.is_null() {
        return fail(EINVAL, -1);
    }
    match s.audio.latency() {
        Ok(l) => {
            let latency = Latency { playing: c_int::from(l.playing), lead: l.lead, lead_most: l.lead_most, underruns: l.underruns };
            // SAFETY: the caller's: `out` is a struct taaj_audio_latency.
            unsafe { out.write(latency) };
            0
        }
        Err(error) => fail(audio_errno(error), -1),
    }
}

/// POSITION's errno: a refusal of the request itself (a driver, or a
/// service from before it) is ENOTSUP, else as every request.
pub fn position_errno(error: AudioError) -> c_int {
    match error {
        AudioError::Refused(wire::BAD_REQUEST) => ENOTSUP,
        error => audio_errno(error),
    }
}

/// # Safety
/// `audio` is NULL or from taaj_audio_open, not closed; `out` is NULL or
/// points at a struct taaj_audio_position.
#[no_mangle]
pub unsafe extern "C" fn taaj_audio_position(audio: *mut CAudio, out: *mut Position) -> c_int {
    // SAFETY: the caller's.
    let Some(s) = (unsafe { stream(audio) }) else { return fail(EINVAL, -1) };
    if out.is_null() {
        return fail(EINVAL, -1);
    }
    match s.audio.position() {
        Ok(p) => {
            let position = Position { played: p.played, gaps: p.gaps, card_underruns: p.card_underruns };
            // SAFETY: the caller's: `out` is a struct taaj_audio_position.
            unsafe { out.write(position) };
            0
        }
        Err(error) => fail(position_errno(error), -1),
    }
}
