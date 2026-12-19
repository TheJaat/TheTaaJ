//! The MIDI reader and synthesizer (midi/, K242, midi-1): a file anyone
//! may have written - chunks, variable-length numbers, running status,
//! SysEx and meta lengths - read, and played a little.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // A small limit: a file that says it is an hour long must stop at
    // it, not keep the fuzzer.
    if let Ok(samples) = midi::render(data, 48000, 4800) {
        assert!(samples.len() <= 2 * 4800);
    }
});
