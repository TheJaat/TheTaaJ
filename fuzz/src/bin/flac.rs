//! The FLAC decoder (flac/, K238): a file anyone may have written -
//! metadata, frames, predictors, Rice codes - to samples.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // A small limit: a fuzzer's input that says it is an hour long must
    // stop at it, not fill memory.
    let _ = flac::decode(data, 1 << 20);
    // As `play` reads: frame by frame after the header, the same file.
    if let Ok(Some((info, mut at))) = flac::header(data) {
        let mut out = Vec::new();
        while let Ok(Some((used, _))) = flac::frame(&data[at..], &info, &mut out) {
            at += used;
            out.clear();
        }
    }
});
