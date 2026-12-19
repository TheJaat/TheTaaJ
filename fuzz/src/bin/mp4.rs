//! The MP4 reader (aac/src/mp4.rs, m4a-1): `.m4a` files anyone may have
//! written - boxes of any size (64-bit, to the end, past their parent),
//! nested any way, sample tables with any counts, descriptors with any
//! sizes - to the first audio track's samples, then decoded.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As `play` reads a file: the track, every sample's place (each
    // inside the file), each sample decoded with the track's config.
    if let Ok(audio) = aac::mp4::read(data) {
        track(data, audio);
    }
});

fn track(data: &[u8], audio: aac::mp4::Audio) {
    let config = aac::config::read(audio.specific);
    let mut stream = aac::Stream::new();
    let mut out = Vec::new();
    for sample in audio.samples() {
        let Ok((offset, size)) = sample else { break };
        assert!(offset.checked_add(u64::from(size)).is_some_and(|end| end <= data.len() as u64));
        assert_eq!(audio.bytes((offset, size)).len(), size as usize);
        if let Ok(config) = &config {
            out.clear();
            let _ = stream.decode_raw(config, audio.bytes((offset, size)), &mut out);
        }
    }
}
