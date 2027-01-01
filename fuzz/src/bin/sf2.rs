//! SoundFont 2 banks (midi/src/sf2.rs, audio-k239-k242-1): a file anyone
//! may have made - RIFF chunk lengths, preset, instrument and sample
//! indexes, generator values - read; what is read is checked to be
//! whole (every region in its samples) and a note played from it.
#![no_main]

/// One quarter at 480 ticks a quarter: A4, then a drum.
const SONG: &[u8] = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x15\0\x90\x45\x64\0\x99\x24\x64\x83\x60\x80\x45\0\0\x89\x24\0\0\xff\x2f\0";

fuzz::fuzz_target!(|data: &[u8]| {
    if let Ok(bank) = midi::sf2::read(data) {
        for r in &bank.regions {
            assert!(r.start < r.end && r.end as usize <= bank.samples.len());
            assert!(r.mode == 0 || (r.start <= r.loop_start && r.loop_start < r.loop_end && r.loop_end <= r.end));
        }
        let samples = midi::render_with(SONG, 48000, 4800, Some(bank)).expect("the song reads");
        assert!(samples.len() <= 2 * 4800);
    }
});
