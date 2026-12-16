//! The MP3 decoder (mp3/, K238): files anyone may have written - frame
//! headers, side information, Huffman data, bit reservoirs, Xing/LAME
//! and ID3 tags, junk between frames - to samples.
//!
//! (For fuzz/src/bin/mp3.rs; fuzz/Cargo.toml needs `mp3 = { path =
//! "../mp3" }` and a [[bin]] entry like the others'.)
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As a whole file, with a limit on the samples.
    let _ = mp3::decode(data, 1 << 20);
    // As `play` would read it: the first byte chooses the size of the
    // pieces it is pushed in and whether gapless trimming is on, so one
    // input reaches the streaming paths at every split; the output must
    // be what the whole-file decoder gave.
    if let Some((&first, rest)) = data.split_first() {
    let piece = 1 + usize::from(first >> 1) * 13;
    let gapless = first & 1 == 1;
    let whole = mp3::decode_with(rest, usize::MAX, gapless).map(|(_, s)| s).unwrap_or_default();
    let mut d = mp3::Decoder::new();
    d.set_gapless(gapless);
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let end = (at + piece).min(rest.len());
        at += d.push(&rest[at..end]);
        if at == rest.len() {
            d.finish();
        }
        match d.next_f32(&mut out) {
            Ok(Some(_)) | Err(_) => {}
            Ok(None) if at == rest.len() => break,
            Ok(None) => {}
        }
    }
    assert!(out == whole, "pieces of {piece} differ from the whole file");
    // And in 16 bits.
    let mut d = mp3::Decoder::new();
    d.push(rest);
    d.finish();
    let mut out = Vec::new();
    while let Ok(Some(_)) = d.next_i16(&mut out) {}
    }
});
