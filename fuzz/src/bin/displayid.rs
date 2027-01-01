//! A monitor's DisplayID extension block (edid::displayid,
//! k217-displayid-1, K217): the bytes a 5K or 8K monitor - or QEMU for a
//! screen past 4095 pixels a side - sends after the base block. Both
//! checksums (DisplayID's own over its section, the block's at 127) and
//! the tag are made right first, so that the fuzzer reaches the data
//! blocks and timings behind them; the raw bytes are tried as they came
//! too. Then as `bochs` and `gpu` take it, behind a base block.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    look(data);
    let mut fixed = [0u8; edid::BLOCK];
    let n = data.len().min(edid::BLOCK);
    fixed[..n].copy_from_slice(&data[..n]);
    fixed[0] = edid::displayid::TAG;
    // The section's length kept to what fits, so that its checksum has
    // a place: byte 5 + length.
    fixed[2] %= edid::displayid::SECTION_MAX as u8 + 1;
    let at = 5 + usize::from(fixed[2]);
    fixed[at] = 0;
    fixed[at] = 0u8.wrapping_sub(fixed[1..=at].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    fixed[edid::BLOCK - 1] = 0;
    fixed[edid::BLOCK - 1] = 0u8.wrapping_sub(fixed.iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    look(&fixed);
    // Behind a base block that counts it, as the third block QEMU sends.
    let mut whole = [0u8; 3 * edid::BLOCK];
    whole[..8].copy_from_slice(&edid::HEADER);
    (whole[18], whole[19], whole[126]) = (1, 4, 2);
    whole[127] = 0u8.wrapping_sub(whole[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    whole[2 * edid::BLOCK..].copy_from_slice(&fixed);
    if let Ok(m) = edid::Monitor::parse(&whole) {
        let _ = m.preferred();
        for size in m.modes() {
            assert!(size.width > 0 && size.height > 0);
        }
    }
});

fn look(bytes: &[u8]) {
    if let Some(d) = edid::displayid::DisplayId::parse(bytes) {
        let _ = (d.version(), d.product_type(), d.preferred(), d.summary().to_string());
        for b in d.data_blocks() {
            assert!(b.payload.len() <= edid::displayid::SECTION_MAX);
        }
        for t in d.timings() {
            assert!(t.timing.h_active > 0 && t.timing.v_active > 0 && t.timing.refresh() > 0);
        }
    }
}
