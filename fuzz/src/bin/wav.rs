//! WAV files (wav/, sound-5): a header anyone may have written - RIFF
//! chunks, "fmt " of any tag and size, an extensible sub-format - and
//! samples converted as `play` converts them.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    check(data);
});

fn check(data: &[u8]) {
    // As `play` reads: the header gathered piece by piece. Every prefix
    // says "more", a format, or an error - and a longer prefix never
    // takes back a format a shorter one gave.
    let mut found = None;
    let mut ends = [12, 20, 44, 64, data.len() / 2, data.len()].map(|end| end.min(data.len()));
    ends.sort_unstable();
    for end in ends {
        match wav::header(&data[..end]) {
            Ok(Some((format, start))) => {
                assert!(start <= end, "the samples start past what was read");
                assert!(format.frame() > 0 && (1..=8).contains(&format.channels) && format.rate > 0);
                if let Some(earlier) = found {
                    assert_eq!(earlier, (format, start), "a longer prefix changed the format");
                }
                found = Some((format, start));
            }
            Ok(None) => assert!(found.is_none(), "a longer prefix said \"more\" after a format"),
            Err(_) => return,
        }
    }
    let Some((format, start)) = found else { return };
    // The samples there, in two pieces split anywhere, converted in
    // whole frames: as many bytes out as the frames times the sent size.
    let samples = &data[start..data.len().min(start.saturating_add(format.length as usize))];
    let frame = format.frame();
    let whole = samples.len() - samples.len() % frame;
    let split = (whole / 2) - (whole / 2) % frame;
    let mut out = Vec::new();
    wav::convert(&format, &samples[..split], &mut out);
    wav::convert(&format, &samples[split..whole], &mut out);
    let sent = usize::from(format.sent_bits() / 8) * usize::from(format.channels);
    assert_eq!(out.len(), whole / frame * sent, "converted to the wrong length");
}
