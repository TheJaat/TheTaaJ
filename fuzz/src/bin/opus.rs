//! The Opus decoder (opus/, K238): packets and Ogg Opus files anyone
//! may have written - range-coded SILK and CELT frames, mode switches,
//! multistream packets, Ogg pages - to samples.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As an Ogg Opus file, whole, with a small limit on its length.
    let _ = opus::ogg::decode(data, 1 << 18);
    // As `play` would read it: the header, then packet by packet.
    if let Ok(Some((head, mut at))) = opus::ogg::header(data) {
        if let Ok(mut stream) = opus::ogg::Stream::new(head) {
            let mut out = Vec::new();
            while !stream.finished() {
                match stream.next(&data[at..], &mut out) {
                    Ok(Some((used, _))) => at += used,
                    _ => break,
                }
                out.clear();
            }
        }
    }
    // As raw packets: the first byte says the channels and how to cut
    // the rest (two-byte lengths), so one input is a run of packets into
    // one decoder, mode switches and losses (empty packets) included.
    let Some((&first, mut rest)) = data.split_first() else { return 0 };
    let mut mono = opus::Decoder::new(1 + usize::from(first & 1));
    let mut mapping = [255u8; 255];
    mapping[..4].copy_from_slice(&[0, 1, 2, 255]);
    let mut multi = opus::MultiDecoder::new(opus::Layout { channels: 4, streams: 2, coupled: 1, mapping }).ok();
    let mut out = Vec::new();
    let mut outf = Vec::new();
    while rest.len() >= 2 {
        let len = usize::from(u16::from_le_bytes([rest[0], rest[1]])) % 1500;
        rest = &rest[2..];
        let (packet, after) = rest.split_at(len.min(rest.len()));
        rest = after;
        out.clear();
        outf.clear();
        let _ = mono.decode_i16(packet, &mut out);
        let _ = mono.decode_float(packet, &mut outf);
        if let Some(m) = multi.as_mut() {
            let _ = m.decode_i16(packet, &mut out);
        }
    }
});
