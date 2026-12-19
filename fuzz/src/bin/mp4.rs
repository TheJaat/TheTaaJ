//! The MP4 reader (aac/src/mp4.rs, m4a-1): `.m4a` files anyone may have
//! written - boxes of any size (64-bit, to the end, past their parent),
//! nested any way, sample tables with any counts, descriptors with any
//! sizes - to the first audio track's samples, then decoded. Then as
//! `play` reads it since m4a-2: `moov` found by its headers alone and
//! read alone (`read_moov`), its samples the same; the trim at any rate.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // As `play` reads a file: the track, every sample's place (each
    // inside the file), each sample decoded with the track's config.
    let whole = aac::mp4::read(data);
    if let Ok(audio) = whole {
        track(data, audio);
    }
    let place = aac::mp4::locate_moov(data.len() as u64, |at, out| {
        let from = data.get(usize::try_from(at).ok()?..)?;
        let n = from.len().min(out.len());
        out[..n].copy_from_slice(&from[..n]);
        Some(n)
    });
    if let Ok((at, length)) = place {
        let end = at.checked_add(length).expect("moov's end in u64");
        assert!(end <= data.len() as u64);
        if let Ok(audio) = aac::mp4::read_moov(&data[at as usize..end as usize], data.len() as u64) {
            for sample in audio.samples() {
                let Ok((offset, size)) = sample else { break };
                assert!(offset.checked_add(u64::from(size)).is_some_and(|end| end <= data.len() as u64));
                assert!(audio.bytes((offset, size)).is_empty());
            }
            // The same file whole, if it read: the same samples (the
            // whole-file walk also refuses a moof after moov).
            if let Ok(w) = whole {
                assert!(w.samples().eq(audio.samples()));
            }
        }
    }
    if let Ok(audio) = whole {
        for rate in [1, 8000, 44100, 96000, u32::MAX] {
            let trim = audio.trim(rate);
            let all = aac::mp4::rescale(audio.stts_duration, u64::from(rate), u64::from(audio.timescale));
            assert!(all == 0 || trim.skip < all);
            assert_ne!(trim.keep, Some(0));
        }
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
