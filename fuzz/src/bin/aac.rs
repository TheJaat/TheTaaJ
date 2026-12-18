//! The AAC-LC decoder (aac/, K238, aac-2): `.aac` files anyone may have
//! written - ADTS headers, raw data blocks, section and scalefactor
//! data, Huffman-coded spectra, pulses, TNS filters, noise and
//! intensity bands, window sequences in any order - to samples.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As `play` reads a file: frame after frame through one stream (its
    // memories carried over), stepping past what does not decode to the
    // next sync. Every frame that decodes gives 1024 samples a channel
    // a block, and says its own length.
    let mut stream = aac::Stream::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        out.clear();
        match stream.decode(&data[at..], &mut out) {
            Ok(length) => {
                assert!(length > 0 && at + length <= data.len());
                assert_eq!(out.len() % (1024 * stream.channels()), 0);
                at += length;
            }
            Err(_) => match aac::adts::sync(&data[at + 1..]) {
                Some(next) => at += 1 + next,
                None => break,
            },
        }
    }
    // As an MP4 sample: the first byte chooses the configuration.
    if let Some((&first, rest)) = data.split_first() {
        let config = aac::config::Config { object_type: 2, rate_index: (first >> 4) % 12, channels_config: 1 + (first & 7) % 7 };
        let mut stream = aac::Stream::new();
        let _ = stream.decode_raw(&config, rest, &mut out);
    }
});
