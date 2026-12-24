//! A monitor's EDID (edid/, K217; the CTA-861 extension, k217-cta-1;
//! both as the drivers take them, `edid::Monitor`, k217-modes-1): the
//! bytes any monitor, KVM switch or virtual GPU sends. Each 128-byte
//! block's checksum is made right first, so that the fuzzer reaches what
//! is behind it instead of stopping at the sum; the raw bytes are tried
//! as they came too.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    look(data);
    let mut fixed = data.to_vec();
    for block in fixed.chunks_exact_mut(edid::BLOCK) {
        let sum = block[..edid::BLOCK - 1].iter().fold(0u8, |s, &b| s.wrapping_add(b));
        block[edid::BLOCK - 1] = 0u8.wrapping_sub(sum);
    }
    if fixed.len() >= 8 {
        fixed[..8].copy_from_slice(&edid::HEADER);
    }
    if fixed.len() >= edid::BLOCK {
        let sum = fixed[..edid::BLOCK - 1].iter().fold(0u8, |s, &b| s.wrapping_add(b));
        fixed[edid::BLOCK - 1] = 0u8.wrapping_sub(sum);
    }
    look(&fixed);
});

fn look(bytes: &[u8]) {
    if let Ok(e) = edid::Edid::parse(bytes) {
        let _ = (e.manufacturer(), e.product(), e.serial(), e.year(), e.version(), e.size_cm(), e.name(), e.serial_text(), e.range_limits(), e.preferred());
        let _ = (e.descriptors().count(), e.detailed_timings().count(), e.established().count(), e.established_iii().count(), e.standard().count());
        if let Some(c) = edid::cta::find(bytes, e.extensions()) {
            let _ = (c.underscan(), c.basic_audio(), c.ycbcr(), c.hdmi(), c.video().count(), c.detailed_timings().count());
            for m in c.modes() {
                assert!(m.width > 0 && m.height > 0);
            }
        }
    }
    // As `bochs` and `gpu` take it: one preferred mode, one list, the
    // CTA block's summary line.
    if let Ok(m) = edid::Monitor::parse(bytes) {
        let _ = m.preferred();
        for size in m.modes() {
            assert!(size.width > 0 && size.height > 0);
        }
        if let Some(c) = &m.cta {
            let _ = c.summary().to_string();
        }
    }
    // Any block taken as a CTA block on its own.
    for block in bytes.chunks(edid::BLOCK) {
        if let Some(c) = edid::cta::Cta::parse(block) {
            let _ = (c.data_blocks().count(), c.modes().count(), c.hdmi());
        }
    }
}
