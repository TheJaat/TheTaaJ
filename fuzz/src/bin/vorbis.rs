//! The Vorbis decoder (vorbis/, K238): Ogg Vorbis files anyone may have
//! written - Ogg pages, the setup header's codebooks, floors, residues
//! and mappings, audio packets of any length - to samples.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As a whole file, with a small limit on its length.
    let _ = vorbis::decode(data, 1 << 18);
    // As `play` would read it: pushed in pieces (the first byte says how
    // large), decoded packet by packet, broken pages and packets skipped,
    // 16-bit samples.
    // (In a closure: the macro's body cannot `return`.)
    (|| {
    let Some((&first, rest)) = data.split_first() else { return };
    let piece = 1 + usize::from(first) * 37;
    let mut decoder = vorbis::Decoder::new();
    let mut out = Vec::new();
    let mut at = 0;
    let mut total = 0usize;
    loop {
        match decoder.next_i16(&mut out) {
            Ok(Some(n)) => {
                total += n;
                if total > 1 << 18 {
                    break;
                }
                out.clear();
            }
            Ok(None) if decoder.finished() || at == rest.len() => break,
            Ok(None) => at += decoder.push(&rest[at..(at + piece).min(rest.len())]),
            Err(_) if decoder.finished() => break,
            Err(_) => {}
        }
    }
    })();
});
