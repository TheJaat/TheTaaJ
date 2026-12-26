use super::*;

/// QEMU's EDID, made as `qemu_edid_generate` (hw/display/edid-generate.c)
/// makes it for the standard VGA (`edid=on`, the default; `xres`/`yres`
/// its `prefx`/`prefy`, 0 for its 1280x800; no `xmax`/`ymax`; the 384
/// bytes of vga-pci.c's `edid[384]`, so one CTA extension is counted in
/// byte 126). Only the base block is made: it is all that is read. Each
/// step follows the C function of the same name.
fn qemu_edid(prefx: u32, prefy: u32) -> [u8; 128] {
    qemu_edid_mm(prefx, prefy, None)
}

/// As `qemu_edid`, with `qemu_edid_info`'s width_mm and height_mm: what
/// a display that knows its monitor's size gives virtio-gpu (QEMU's GTK
/// window, or `-display dbus`'s SetUIInfo, desktop-k232-2) - without
/// them QEMU works the size out at 100 dpi.
fn qemu_edid_mm(prefx: u32, prefy: u32, mm: Option<(u32, u32)>) -> [u8; 128] {
    let mut edid = [0u8; 128];
    let (prefx, prefy) = (if prefx == 0 { 1280 } else { prefx }, if prefy == 0 { 800 } else { prefy });
    let refresh_rate: u64 = 75000;
    // dpi 100 when no width_mm/height_mm were given (the VGA has none).
    let (width_mm, height_mm) = mm.unwrap_or((prefx * 254 / 10 / 100, prefy * 254 / 10 / 100));
    // generate_timings()
    let (xfront, xsync, xblank) = (prefx * 25 / 100, prefx * 3 / 100, prefx * 35 / 100);
    let (yfront, ysync, yblank) = (prefy * 5 / 1000, prefy * 5 / 1000, prefy * 35 / 1000);
    let clock = (refresh_rate * u64::from(prefx + xblank) * u64::from(prefy + yblank) / 10_000_000) as u32;
    assert!(prefx < 4096 && prefy < 4096 && clock < 65536, "a large screen has no DTD: not made here");
    // size >= 256: a DTA extension.
    edid[126] += 1;
    edid[..8].copy_from_slice(&HEADER);
    let vendor = b"RHT";
    let id = (u16::from(vendor[0] - b'@') & 0x1F) << 10 | (u16::from(vendor[1] - b'@') & 0x1F) << 5 | (u16::from(vendor[2] - b'@') & 0x1F);
    edid[8..10].copy_from_slice(&id.to_be_bytes());
    edid[10..12].copy_from_slice(&0x1234u16.to_le_bytes());
    // serial_nr 0 (no serial property)
    edid[16] = 42;
    edid[17] = (2014 - 1990) as u8;
    edid[18] = 1;
    edid[19] = 4;
    edid[20] = 0xA5;
    edid[21] = (width_mm / 10) as u8;
    edid[22] = (height_mm / 10) as u8;
    edid[23] = 220 - 100;
    edid[24] = 0x06;
    // edid_colorspace(), sRGB: edid_to_10bit() in float as in C.
    let ten = |v: f32| (v * 1024.0 + 0.5) as u32;
    let [rx, ry, gx, gy, bx, by, wx, wy] = [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290].map(ten);
    edid[25] = ((rx & 3) << 6 | (ry & 3) << 4 | (gx & 3) << 2 | (gy & 3)) as u8;
    edid[26] = ((bx & 3) << 6 | (by & 3) << 4 | (wx & 3) << 2 | (wy & 3)) as u8;
    for (i, v) in [rx, ry, gx, gy, bx, by, wx, wy].into_iter().enumerate() {
        edid[27 + i] = (v >> 2) as u8;
    }
    // edid_desc_timing() at 54
    let d = &mut edid[54..72];
    d[..2].copy_from_slice(&(clock as u16).to_le_bytes());
    d[2] = prefx as u8;
    d[3] = xblank as u8;
    d[4] = ((prefx & 0xF00) >> 4 | (xblank & 0xF00) >> 8) as u8;
    d[5] = prefy as u8;
    d[6] = yblank as u8;
    d[7] = ((prefy & 0xF00) >> 4 | (yblank & 0xF00) >> 8) as u8;
    d[8] = xfront as u8;
    d[9] = xsync as u8;
    d[10] = ((yfront & 0xF) << 4 | (ysync & 0xF)) as u8;
    d[11] = ((xfront & 0x300) >> 2 | (xsync & 0x300) >> 4 | (yfront & 0x30) >> 2 | (ysync & 0x30) >> 4) as u8;
    d[12] = width_mm as u8;
    d[13] = height_mm as u8;
    d[14] = ((width_mm & 0xF00) >> 4 | (height_mm & 0xF00) >> 8) as u8;
    d[17] = 0x18;
    // edid_desc_xtra3_std() at 72
    edid[75] = 0xF7;
    edid[77] = 10;
    // edid_fill_modes(): the modes[] table, maxx = maxy = 0, so every
    // one. Established bits; standard slots while there is room (a size
    // with no aspect code or too wide takes none); then "xtra3" bits.
    let modes: [(u32, u32, usize, usize, u8); 22] = [
        // (xres, yres, byte, xtra3, bit)
        (5120, 2160, 0, 0, 0),
        (4096, 2160, 0, 0, 0),
        (3840, 2160, 0, 0, 0),
        (2560, 1080, 0, 0, 0),
        (2048, 1152, 0, 0, 0),
        (1920, 1080, 0, 0, 0),
        (3840, 2160, 0, 0, 0),
        (1920, 1200, 0, 10, 0),
        (1600, 1200, 0, 9, 2),
        (1680, 1050, 0, 9, 5),
        (1440, 900, 0, 8, 5),
        (1280, 1024, 0, 7, 1),
        (1280, 960, 0, 7, 3),
        (1280, 768, 0, 7, 6),
        (1920, 1440, 0, 11, 5),
        (1856, 1392, 0, 10, 3),
        (1792, 1344, 0, 10, 5),
        (1440, 1050, 0, 8, 1),
        (1360, 768, 0, 8, 7),
        (1024, 768, 36, 0, 3),
        (800, 600, 35, 0, 0),
        (640, 480, 35, 0, 5),
    ];
    let mut std = 38;
    for (x, y, byte, xtra3, bit) in modes {
        if byte != 0 {
            edid[byte] |= 1 << bit;
        } else if std < 54 {
            // edid_std_mode()
            let aspect = if x * 10 == y * 16 {
                0
            } else if x * 3 == y * 4 {
                1
            } else if x * 4 == y * 5 {
                2
            } else if x * 9 == y * 16 {
                3
            } else {
                continue;
            };
            if x / 8 - 31 > 255 {
                continue;
            }
            edid[std] = (x / 8 - 31) as u8;
            edid[std + 1] = aspect << 6;
            std += 2;
        } else if xtra3 != 0 {
            edid[72 + xtra3] |= 1 << bit;
        }
    }
    while std < 54 {
        edid[std] = 1;
        edid[std + 1] = 1;
        std += 2;
    }
    // edid_desc_ranges() at 90
    edid[93] = 0xFD;
    edid[95..101].copy_from_slice(&[50, 125, 30, 160, 255, 0x01]);
    edid[101] = b'\n';
    edid[102..108].fill(b' ');
    // edid_desc_text(0xfc, "QEMU Monitor") at 108; the next descriptor
    // is in the DTA block.
    edid[111] = 0xFC;
    edid[113..126].fill(b' ');
    edid[113..125].copy_from_slice(b"QEMU Monitor");
    edid[125] = b'\n';
    // edid_checksum(edid, 127)
    let sum = edid[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    if sum != 0 {
        edid[127] = 0u8.wrapping_sub(sum);
    }
    edid
}

/// QEMU's DTA (CTA-861) block, the second of vga-pci.c's 384 bytes and
/// of virtio-gpu's GET_EDID blob, as `qemu_edid_generate` makes it with
/// no `xmax`/`ymax` (k217-modes-1). Each step follows the C function of
/// the same name.
fn qemu_dta() -> [u8; 128] {
    let mut dta = [0u8; 128];
    // edid_ext_dta(): tag, revision 3, d = 5, no flags, an empty video
    // data block (tag 2, length 0) at 4.
    dta[..5].copy_from_slice(&[0x02, 0x03, 0x05, 0x00, 0x40]);
    // edid_fill_modes(): every mode of modes[] with a .dta, in the
    // table's order - 5120x2160, 4096x2160, 3840x2160, 2560x1080 and
    // 1920x1080 at 50 Hz, then 3840x2160 at 60 - through
    // edid_ext_dta_mode(): the code at d, d and the block's length + 1.
    for vic in [125, 101, 96, 89, 31, 97] {
        let d = usize::from(dta[2]);
        dta[d] = vic;
        dta[2] += 1;
        dta[4] += 1;
    }
    // The base block's descriptors ran out at 108: edid_desc_next()
    // goes on at d here, and every one left is edid_desc_dummy() (tag
    // 0x10) while another fits before 127: at 11, 29, 47, 65, 83, 101.
    let mut desc = usize::from(dta[2]);
    while desc + 18 <= 127 {
        dta[desc + 3] = 0x10;
        if desc + 18 + 18 >= 127 {
            break;
        }
        desc += 18;
    }
    // edid_checksum(dta, 127)
    let sum = dta[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    dta[127] = 0u8.wrapping_sub(sum);
    dta
}

fn fix_checksum(block: &mut [u8; 128]) {
    block[127] = 0;
    let sum = block.iter().fold(0u8, |s, &b| s.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum);
}

fn sizes(it: impl Iterator<Item = Size>) -> Vec<(u32, u32, u32)> {
    it.map(|s| (s.width, s.height, s.refresh)).collect()
}

#[test]
fn qemus_default_edid_says_who_it_is_and_1280x800() {
    let bytes = qemu_edid(0, 0);
    // A few bytes checked by hand against the C code, so a slip in the
    // generator above is not read back by the same slip in the parser:
    // "RHT" = 18,8,20 = 0b10010_01000_10100 = 0x4914; the clock
    // 75000 * 1728 * 828 / 1e7 = 10730 = 0x29EA; 1280 = 0x500, the blank
    // 448 = 0x1C0.
    assert_eq!(&bytes[8..12], &[0x49, 0x14, 0x34, 0x12]);
    assert_eq!(&bytes[54..60], &[0xEA, 0x29, 0x00, 0xC0, 0x51, 0x20]);
    assert_eq!(bytes.iter().fold(0u8, |s, &b| s.wrapping_add(b)), 0);

    let edid = Edid::parse(&bytes).unwrap();
    assert_eq!(letters(&edid.manufacturer()), "RHT");
    assert_eq!(edid.product(), 0x1234);
    assert_eq!(edid.serial(), 0);
    assert_eq!(edid.year(), 2014);
    assert_eq!(edid.version(), (1, 4));
    assert!(edid.digital());
    assert_eq!(edid.size_cm(), Some((32, 20)), "325 x 203 mm at 100 dpi");
    assert_eq!(edid.extensions(), 1);
    assert_eq!(edid.name(), Some("QEMU Monitor"));
    assert_eq!(edid.serial_text(), None);
    let preferred = edid.preferred().unwrap();
    assert_eq!(
        preferred,
        DetailedTiming {
            pixel_clock_khz: 107_300,
            h_active: 1280,
            h_blank: 448,
            h_front_porch: 320,
            h_sync: 38,
            v_active: 800,
            v_blank: 28,
            v_front_porch: 4,
            v_sync: 4,
            width_mm: 325,
            height_mm: 203,
            interlaced: false,
            h_sync_positive: Some(false),
            v_sync_positive: Some(false),
        }
    );
    // 107.3 MHz over 1728 x 828: 74.99 Hz.
    assert_eq!(preferred.refresh(), 75);
    assert_eq!(edid.range_limits(), Some(RangeLimits { v_min_hz: 50, v_max_hz: 125, h_min_khz: 30, h_max_khz: 160, max_pixel_clock_mhz: 2550 }));
    let descriptors: Vec<_> = edid.descriptors().collect();
    assert!(matches!(descriptors[0], Descriptor::Timing(_)));
    assert!(matches!(descriptors[1], Descriptor::EstablishedIii(_)));
    assert!(matches!(descriptors[2], Descriptor::RangeLimits(_)));
    assert_eq!(descriptors[3], Descriptor::Name("QEMU Monitor"));
}

#[test]
fn qemus_modes_in_order_the_preferred_first() {
    // The boot tests' screen: -global VGA.xres=1024 -global VGA.yres=768.
    let edid = Edid::parse(&qemu_edid(1024, 768)).unwrap();
    let preferred = edid.preferred().unwrap();
    assert_eq!(preferred.size(), Size { width: 1024, height: 768, refresh: 75, interlaced: false });
    assert_eq!(edid.size_cm(), Some((26, 19)));
    assert_eq!(sizes(edid.established()), [(640, 480, 60), (800, 600, 60), (1024, 768, 60)]);
    assert_eq!(
        sizes(edid.standard()),
        [(2048, 1152, 60), (1920, 1080, 60), (1920, 1200, 60), (1600, 1200, 60), (1680, 1050, 60), (1440, 900, 60), (1280, 1024, 60), (1280, 960, 60)]
    );
    // QEMU's "1440x1050" bit is the standard's 1400x1050.
    assert_eq!(sizes(edid.established_iii()), [(1280, 768, 60), (1360, 768, 60), (1400, 1050, 60), (1792, 1344, 60), (1856, 1392, 60), (1920, 1440, 60)]);
    let all = sizes(edid.modes());
    assert_eq!(all.first(), Some(&(1024, 768, 75)));
    assert_eq!(all.len(), 1 + 3 + 8 + 6);
}

#[test]
fn a_bad_checksum_header_or_length_is_refused() {
    let good = qemu_edid(0, 0);
    let mut bad = good;
    bad[60] ^= 0x01;
    assert_eq!(Edid::parse(&bad), Err(Error::BadChecksum(1)));
    let mut bad = good;
    bad[0] = 0xFF;
    assert_eq!(Edid::parse(&bad), Err(Error::BadHeader));
    // What a VGA with edid=off reads: no device behind BAR 2's start.
    assert_eq!(Edid::parse(&[0u8; 128]), Err(Error::BadHeader));
    assert_eq!(Edid::parse(&[0xFFu8; 128]), Err(Error::BadHeader));
    assert_eq!(Edid::parse(&good[..127]), Err(Error::TooShort(127)));
    let mut two = good;
    two[18] = 2;
    fix_checksum(&mut two);
    assert_eq!(Edid::parse(&two), Err(Error::BadVersion(2, 4)));
    // More than 128 (QEMU gives 384): the base block is read.
    let mut long = good.to_vec();
    long.extend_from_slice(&[0xAB; 256]);
    assert_eq!(Edid::parse(&long).unwrap().block, good);
}

#[test]
fn no_detailed_timing_no_preferred_mode() {
    let mut block = qemu_edid(0, 0);
    // The DTD made a dummy descriptor (tag 10), as a large screen's is.
    block[54..72].fill(0);
    block[57] = 0x10;
    fix_checksum(&mut block);
    let edid = Edid::parse(&block).unwrap();
    assert_eq!(edid.preferred(), None);
    assert_eq!(edid.detailed_timings().count(), 0);
    assert_eq!(edid.descriptors().next(), Some(Descriptor::Other(0x10)));
    // The other modes are still there.
    assert_eq!(edid.modes().next().map(|s| (s.width, s.height)), Some((640, 480)));
    // A timing in a later descriptor is not the preferred one.
    let mut later = qemu_edid(0, 0);
    let dtd: [u8; 18] = later[54..72].try_into().unwrap();
    later[72..90].copy_from_slice(&dtd);
    later[54..72].fill(0);
    later[57] = 0x10;
    fix_checksum(&mut later);
    let edid = Edid::parse(&later).unwrap();
    assert_eq!(edid.preferred(), None);
    assert_eq!(edid.detailed_timings().count(), 1);
    // EDID 1.3 says the first is preferred with feature bit 1.
    let mut old = qemu_edid(0, 0);
    old[19] = 3;
    old[24] &= !0x02;
    fix_checksum(&mut old);
    assert_eq!(Edid::parse(&old).unwrap().preferred(), None);
    old[24] |= 0x02;
    fix_checksum(&mut old);
    assert_eq!(Edid::parse(&old).unwrap().preferred().map(|t| t.h_active), Some(1280));
}

#[test]
fn standard_timings_with_each_aspect_ratio() {
    let v13 = (1, 3);
    // (1920 / 8) - 31 = 209 = 0xD1; refresh 60 + 0 / 60 + 15.
    assert_eq!(standard_timing(0xD1, 0x00, v13), Some(Size { width: 1920, height: 1200, refresh: 60, interlaced: false }));
    assert_eq!(standard_timing(0xD1, 0x00, (1, 2)).map(|s| s.height), Some(1920), "aspect 00 is 1:1 before 1.3");
    assert_eq!(standard_timing(0x81, 0x40, v13).map(|s| (s.width, s.height)), Some((1280, 960)), "4:3");
    assert_eq!(standard_timing(0x81, 0x80, v13).map(|s| (s.width, s.height)), Some((1280, 1024)), "5:4");
    assert_eq!(standard_timing(0xD1, 0xC0, v13).map(|s| (s.width, s.height)), Some((1920, 1080)), "16:9");
    assert_eq!(standard_timing(0x81, 0x4F, v13).map(|s| s.refresh), Some(75));
    assert_eq!(standard_timing(0x01, 0x01, v13), None, "unused slot");
    assert_eq!(standard_timing(0x00, 0x00, v13), None);
    assert_eq!(standard_timing(0x20, 0x20, v13), None);
    // In a block: the eight slots and an FA descriptor's six more.
    let mut block = qemu_edid(0, 0);
    block[38..54].copy_from_slice(&[0x31, 0x40, 0x45, 0x40, 0x61, 0x40, 0x81, 0x80, 0xA9, 0xC0, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01]);
    block[72..90].fill(0);
    block[75] = 0xFA;
    block[77..89].copy_from_slice(&[0xD1, 0x00, 0xD1, 0xC0, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01]);
    block[89] = b'\n';
    fix_checksum(&mut block);
    let edid = Edid::parse(&block).unwrap();
    assert_eq!(
        sizes(edid.standard()),
        [(640, 480, 60), (800, 600, 60), (1024, 768, 60), (1280, 1024, 60), (1600, 900, 60), (1920, 1200, 60), (1920, 1080, 60)]
    );
    assert_eq!(edid.established_iii().count(), 0, "no F7 descriptor any more");
}

#[test]
fn established_timings_bits_and_texts() {
    let mut block = qemu_edid(0, 0);
    block[35] = 0x80; // 720x400 at 70
    block[36] = 0x10; // 1024x768 at 87, interlaced
    block[37] = 0xFF; // Apple's and the maker's: not read
    // A name with no line feed, all 13 bytes; a serial; text with a
    // byte that is not ASCII.
    block[72..90].fill(0);
    block[75] = 0xFF;
    block[77..90].copy_from_slice(b"SN-0042\n     ");
    block[108..126].fill(0);
    block[111] = 0xFC;
    block[113..126].copy_from_slice(b"ABCDEFGHIJKLM");
    fix_checksum(&mut block);
    let edid = Edid::parse(&block).unwrap();
    let established: Vec<Size> = edid.established().collect();
    assert_eq!(established, [Size { width: 720, height: 400, refresh: 70, interlaced: false }, Size { width: 1024, height: 768, refresh: 87, interlaced: true }]);
    assert_eq!(edid.name(), Some("ABCDEFGHIJKLM"));
    assert_eq!(edid.serial_text(), Some("SN-0042"));
    block[113] = 0xC3;
    fix_checksum(&mut block);
    assert_eq!(Edid::parse(&block).unwrap().name(), None, "a name cut at its first byte that is not ASCII is empty");
}

#[test]
fn range_limit_offsets_and_interlaced_timings() {
    let mut d = [0u8; 18];
    d[3] = 0xFD;
    d[4] = 0x0A; // the maxima +255
    d[5..10].copy_from_slice(&[48, 5, 30, 5, 60]);
    assert_eq!(RangeLimits::parse(&d), RangeLimits { v_min_hz: 48, v_max_hz: 260, h_min_khz: 30, h_max_khz: 260, max_pixel_clock_mhz: 600 });
    d[4] = 0x0F; // both
    assert_eq!(RangeLimits::parse(&d).v_min_hz, 303);
    // 1920x1080i at 60 (CTA-861 VIC 5): 74.25 MHz, 2200 x 562.5 lines a
    // field; the descriptor says 540 active and 22 blank a field.
    let mut t = [0u8; 18];
    t[..2].copy_from_slice(&7425u16.to_le_bytes());
    t[2] = 0x80;
    t[3] = 0x18;
    t[4] = 0x71; // 1920 = 0x780, 280 = 0x118
    t[5] = 0x1C;
    t[6] = 0x16;
    t[7] = 0x20; // 540 = 0x21C, 22
    t[17] = 0x9E; // interlaced, digital separate, both positive
    let timing = DetailedTiming::parse(&t).unwrap();
    assert_eq!((timing.h_active, timing.h_blank, timing.v_active, timing.v_blank), (1920, 280, 540, 22));
    assert_eq!(timing.size(), Size { width: 1920, height: 1080, refresh: 60, interlaced: true });
    assert_eq!((timing.h_sync_positive, timing.v_sync_positive), (Some(true), Some(true)));
}

#[test]
fn the_summary_is_the_line_every_driver_prints() {
    // The words of bochs' line before edid-2 (its journal's testing
    // note), now said by `summary` for bochs and gpu alike.
    let edid = Edid::parse(&qemu_edid(1024, 768)).unwrap();
    assert_eq!(edid.summary().to_string(), "RHT \"QEMU Monitor\" (EDID 1.4), its own mode 1024x768 at 75 Hz");
    // No preferred timing, and no name.
    let mut block = qemu_edid(0, 0);
    block[54..72].fill(0);
    block[57] = 0x10;
    block[108..126].fill(0);
    block[111] = 0x10;
    fix_checksum(&mut block);
    let edid = Edid::parse(&block).unwrap();
    assert_eq!(edid.name(), None);
    assert_eq!(edid.summary().to_string(), "RHT \"no name\" (EDID 1.4), no mode of its own");
}

/// A CTA-861 block (k217-cta-1): `flags` byte 3, the data blocks (each a
/// tag and a payload) from byte 4, then `timings` (18 bytes each), the
/// checksum made.
fn cta_block(revision: u8, flags: u8, blocks: &[(u8, &[u8])], timings: &[[u8; 18]]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[..4].copy_from_slice(&[cta::TAG, revision, 0, flags]);
    let mut at = 4;
    for &(tag, payload) in blocks {
        b[at] = tag << 5 | payload.len() as u8;
        b[at + 1..at + 1 + payload.len()].copy_from_slice(payload);
        at += 1 + payload.len();
    }
    b[2] = at as u8;
    for t in timings {
        b[at..at + 18].copy_from_slice(t);
        at += 18;
    }
    b[127] = 0u8.wrapping_sub(b[..127].iter().fold(0u8, |s, &x| s.wrapping_add(x)));
    b
}

/// 1920x1080 at 60 Hz, CTA-861's own timing for VIC 16 (148.5 MHz,
/// 280 and 45 blanking, 88/44 and 4/5 porch and sync, 16:9 at 160x90 cm).
const DTD_1080P: [u8; 18] = [0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C, 0x45, 0x00, 0x40, 0x84, 0x63, 0x00, 0x00, 0x1E];

#[test]
fn a_televisions_cta_block_gives_its_modes_and_hdmi() {
    // k217-cta-1: what an HDMI television typically sends - VIC 16
    // native, 4, 5, 19, 31, 97 (4K60), basic audio, YCbCr, HDMI's block
    // with its address 1.0.0.0 and 300 MHz, then one detailed timing.
    let video: &[u8] = &[0x90, 0x04, 0x05, 0x13, 0x1F, 0x61];
    let audio: &[u8] = &[0x09, 0x07, 0x07];
    let hdmi: &[u8] = &[0x03, 0x0C, 0x00, 0x10, 0x00, 0x00, 0x3C];
    let b = cta_block(3, 0xF1, &[(cta::VIDEO, video), (cta::AUDIO, audio), (cta::VENDOR, hdmi)], &[DTD_1080P]);
    let c = cta::Cta::parse(&b).unwrap();
    assert_eq!((c.revision(), c.underscan(), c.basic_audio(), c.ycbcr()), (3, true, true, (true, true)));
    let vics: Vec<(u8, bool)> = c.video().map(|v| (v.code, v.native)).collect();
    assert_eq!(vics, [(16, true), (4, false), (5, false), (19, false), (31, false), (97, false)]);
    assert_eq!(c.hdmi(), Some(cta::Hdmi { physical_address: 0x1000, max_tmds_mhz: Some(300) }));
    let t: Vec<_> = c.detailed_timings().collect();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].size(), Size { width: 1920, height: 1080, refresh: 60, interlaced: false });
    let modes: Vec<(u32, u32, u32, bool)> = c.modes().map(|m| (m.width, m.height, m.refresh, m.interlaced)).collect();
    assert_eq!(modes, [(1920, 1080, 60, false), (1920, 1080, 60, false), (1280, 720, 60, false), (1920, 1080, 60, true), (1280, 720, 50, false), (1920, 1080, 50, false), (3840, 2160, 60, false)]);
    // Found after the base block, as byte 126 counts it.
    let mut whole = qemu_edid(0, 0).to_vec();
    whole.extend_from_slice(&b);
    assert_eq!(cta::find(&whole, 1), Some(c));
    assert_eq!(cta::find(&whole, 0), None, "not counted: not looked at");
    assert_eq!(cta::find(&whole[..200], 1), None, "not all there");
}

#[test]
fn a_cta_block_that_lies_loses_only_what_it_lies_about() {
    // k217-cta-1: every offset and length checked against the block.
    let video: &[u8] = &[0x90, 0x04];
    let b = cta_block(3, 0, &[(cta::VIDEO, video)], &[DTD_1080P]);
    // A wrong checksum, a wrong tag, too short: not a block.
    let mut bad = b;
    bad[5] ^= 1;
    assert_eq!(cta::Cta::parse(&bad), None);
    let mut bad = b;
    (bad[0], bad[127]) = (0x70, bad[127].wrapping_add(cta::TAG).wrapping_sub(0x70));
    assert_eq!(cta::Cta::parse(&bad), None);
    assert_eq!(cta::Cta::parse(&b[..127]), None);
    // d past the block, or inside the header: refused.
    for d in [1, 2, 3, 127, 200] {
        let mut bad = b;
        let old = bad[2];
        (bad[2], bad[127]) = (d, bad[127].wrapping_add(old).wrapping_sub(d));
        assert_eq!(cta::Cta::parse(&bad), None, "d = {d}");
    }
    // A data block longer than room before d: it and the rest dropped,
    // the timings kept.
    let mut lying = b;
    lying[4] = cta::VIDEO << 5 | 31;
    lying[127] = lying[127].wrapping_add(2).wrapping_sub(31);
    let c = cta::Cta::parse(&lying).unwrap();
    assert_eq!((c.data_blocks().count(), c.detailed_timings().count()), (0, 1));
    // d = 0: neither data blocks nor timings, whatever the bytes say.
    let mut none = b;
    (none[2], none[127]) = (0, none[127].wrapping_add(b[2]));
    let c = cta::Cta::parse(&none).unwrap();
    assert_eq!((c.data_blocks().count(), c.detailed_timings().count()), (0, 0));
    // Revision 1 and 2: no data blocks (d's bytes are timings), and
    // revision 1 has no flags.
    let b1 = cta_block(1, 0xF0, &[], &[DTD_1080P]);
    let c = cta::Cta::parse(&b1).unwrap();
    assert_eq!((c.data_blocks().count(), c.basic_audio(), c.detailed_timings().count()), (0, false, 1));
    let c = cta::Cta::parse(&cta_block(2, 0x40, &[(cta::VIDEO, video)], &[])).unwrap();
    assert_eq!((c.data_blocks().count(), c.video().count(), c.basic_audio()), (0, 0, true));
    // Bytes that name no mode: 0, 128, 255; an unknown code not guessed.
    assert_eq!(cta::vic_mode(0), None);
    let odd = cta_block(3, 0, &[(cta::VIDEO, &[0x00, 0x80, 0xFF, 0x41, 0xC0])], &[]);
    let c = cta::Cta::parse(&odd).unwrap();
    let vics: Vec<(u8, bool)> = c.video().map(|v| (v.code, v.native)).collect();
    assert_eq!(vics, [(65, false), (64, true)]);
    assert_eq!(c.modes().count(), 1, "65 unknown, 64 (1080p100) known");
    // A vendor block too short, or another vendor's: no HDMI.
    let short = cta_block(3, 0, &[(cta::VENDOR, &[0x03, 0x0C, 0x00, 0x10])], &[]);
    assert_eq!(cta::Cta::parse(&short).unwrap().hdmi(), None);
    let other = cta_block(3, 0, &[(cta::VENDOR, &[0xD8, 0x5D, 0xC4, 0x01, 0x78])], &[]);
    assert_eq!(cta::Cta::parse(&other).unwrap().hdmi(), None);
    let no_tmds = cta_block(3, 0, &[(cta::VENDOR, &[0x03, 0x0C, 0x00, 0x21, 0x00])], &[]);
    assert_eq!(cta::Cta::parse(&no_tmds).unwrap().hdmi(), Some(cta::Hdmi { physical_address: 0x2100, max_tmds_mhz: None }));
    let zero_tmds = cta_block(3, 0, &[(cta::VENDOR, &[0x03, 0x0C, 0x00, 0x21, 0x00, 0x00, 0x00])], &[]);
    assert_eq!(cta::Cta::parse(&zero_tmds).unwrap().hdmi().unwrap().max_tmds_mhz, None, "0: not said");
    // Each YCbCr flag on its own.
    assert_eq!(cta::Cta::parse(&cta_block(3, 0x20, &[], &[])).unwrap().ycbcr(), (true, false));
    assert_eq!(cta::Cta::parse(&cta_block(3, 0x10, &[], &[])).unwrap().ycbcr(), (false, true));
}

#[test]
fn qemus_monitor_with_its_dta_block() {
    // k217-modes-1: the 384 bytes `bochs` reads (and the 256 of
    // GET_EDID's blob), the third block zero as QEMU leaves it.
    let dta = qemu_dta();
    // By hand against the C code: d = 5 + 6 codes; the video block's
    // header 0x40 + 6; the codes in the table's order.
    assert_eq!(&dta[..11], &[0x02, 0x03, 0x0B, 0x00, 0x46, 125, 101, 96, 89, 31, 97]);
    assert_eq!((dta[14], dta[32], dta[104], dta[122]), (0x10, 0x10, 0x10, 0));
    let mut bytes = qemu_edid(1024, 768).to_vec();
    bytes.extend_from_slice(&dta);
    bytes.extend_from_slice(&[0; 128]);
    let m = Monitor::parse(&bytes).unwrap();
    assert_eq!(m.edid, Edid::parse(&bytes).unwrap());
    let c = m.cta.unwrap();
    assert_eq!(c.summary().to_string(), "CTA-861 revision 3: 6 modes by number (0 native, 6 known), 0 detailed timings");
    assert_eq!(m.preferred(), Some(Size { width: 1024, height: 768, refresh: 75, interlaced: false }), "the base block's");
    let all = sizes(m.modes());
    assert_eq!(all.len(), 18 + 6);
    assert_eq!(&all[..18], &sizes(m.edid.modes())[..]);
    assert_eq!(&all[18..], &[(5120, 2160, 50), (4096, 2160, 50), (3840, 2160, 50), (2560, 1080, 50), (1920, 1080, 50), (3840, 2160, 60)]);
    // Only the base block: no CTA, the same base modes.
    let alone = Monitor::parse(&bytes[..128]).unwrap();
    assert_eq!((alone.cta, alone.modes().count()), (None, 18));
    // A CTA block not counted by byte 126 is not looked at.
    let mut uncounted = bytes.clone();
    uncounted[126] = 0;
    fix_checksum((&mut uncounted[..128]).try_into().unwrap());
    assert_eq!(Monitor::parse(&uncounted).unwrap().cta, None);
    // A CTA block that is not one (its checksum wrong): the base block
    // is still the monitor.
    let mut broken = bytes.clone();
    broken[133] ^= 1;
    let m = Monitor::parse(&broken).unwrap();
    assert_eq!((m.cta, m.modes().count()), (None, 18));
    // A base block that is not one: the monitor's error is its.
    let mut bad = bytes.clone();
    bad[0] = 1;
    assert_eq!(Monitor::parse(&bad), Err(Error::BadHeader));
    assert_eq!(Monitor::parse(&bytes[..100]), Err(Error::TooShort(100)));
}

#[test]
fn a_monitor_without_a_preferred_timing_takes_its_cta_blocks() {
    // k217-modes-1: a base block whose first descriptor is not a timing
    // (QEMU's past 4095 pixels: xtra3 first) has no preferred mode.
    let mut base = qemu_edid(1024, 768);
    base[54..72].fill(0);
    base[57] = 0x10;
    fix_checksum(&mut base);
    assert_eq!(Edid::parse(&base).unwrap().preferred(), None);
    let with = |cta: [u8; 128]| {
        let mut bytes = base.to_vec();
        bytes.extend_from_slice(&cta);
        Monitor::parse(&bytes).unwrap()
    };
    // The CTA block's first detailed timing (before its native 720p)...
    let m = with(cta_block(3, 0, &[(cta::VIDEO, &[0x84])], &[DTD_1080P]));
    assert_eq!(m.preferred(), Some(Size { width: 1920, height: 1080, refresh: 60, interlaced: false }));
    // ...else its first native mode this crate knows (4 is known but not
    // native; 65 native but unknown; 16 known, native)...
    let m = with(cta_block(3, 0, &[(cta::VIDEO, &[0x04, 0xC1, 0x90])], &[]));
    assert_eq!(m.preferred(), Some(Size { width: 1920, height: 1080, refresh: 60, interlaced: false }));
    // ...else none: QEMU's own block marks no code native.
    assert_eq!(with(qemu_dta()).preferred(), None);
    assert_eq!(Monitor::parse(&base).unwrap().preferred(), None, "no CTA block");
    // With a preferred timing in the base block, the CTA block's own
    // timing does not win.
    let mut bytes = qemu_edid(1024, 768).to_vec();
    bytes.extend_from_slice(&cta_block(3, 0, &[], &[DTD_1080P]));
    assert_eq!(Monitor::parse(&bytes).unwrap().preferred().map(|s| (s.width, s.height)), Some((1024, 768)));
}

#[test]
fn the_cta_summary_counts_and_names_hdmi() {
    // k217-modes-1: the words `bochs` and `gpu` print.
    let hdmi: &[u8] = &[0x03, 0x0C, 0x00, 0x12, 0x34];
    let c = cta::Cta::parse(&cta_block(3, 0, &[(cta::VIDEO, &[0x90, 0x41]), (cta::VENDOR, hdmi)], &[DTD_1080P])).unwrap();
    assert_eq!(c.summary().to_string(), "CTA-861 revision 3: 2 modes by number (1 native, 1 known), 1 detailed timing, HDMI at 1.2.3.4");
    let c = cta::Cta::parse(&cta_block(3, 0, &[(cta::VIDEO, &[0x10])], &[DTD_1080P, DTD_1080P])).unwrap();
    assert_eq!(c.summary().to_string(), "CTA-861 revision 3: 1 mode by number (0 native, 1 known), 2 detailed timings");
    // The wide codes added: 79-92, 103-107, 121-127.
    for (code, w, h, r) in [(79, 1680, 720, 24), (85, 1680, 720, 120), (86, 2560, 1080, 24), (89, 2560, 1080, 50), (92, 2560, 1080, 120), (103, 3840, 2160, 24), (107, 3840, 2160, 60), (121, 5120, 2160, 24), (124, 5120, 2160, 48), (125, 5120, 2160, 50), (127, 5120, 2160, 100)] {
        assert_eq!(cta::vic_mode(code), Some(Size { width: w, height: h, refresh: r, interlaced: false }), "VIC {code}");
    }
    for code in [65, 78, 108, 120, 128, 193] {
        assert_eq!(cta::vic_mode(code), None, "VIC {code} not guessed");
    }
}

/// QEMU's DisplayID block for a screen past 4095 pixels a side, as
/// `qemu_displayid_generate` (edid-generate.c) makes it
/// (k217-displayid-1): version 1.3, 23 bytes of data blocks, a
/// standalone display; one type I timing marked preferred with the
/// aspect ratio undefined (0x88), its clock as generate_timings() gives
/// it in 10 kHz units - QEMU does not take one off - and every other
/// field minus one. DisplayID's checksum over bytes 1-27 at 28, the
/// block's at 127.
fn qemu_displayid(xres: u32, yres: u32) -> [u8; 128] {
    let refresh_rate: u64 = 75000;
    let (xfront, xsync, xblank) = (xres * 25 / 100, xres * 3 / 100, xres * 35 / 100);
    let (yfront, ysync, yblank) = (yres * 5 / 1000, yres * 5 / 1000, yres * 35 / 1000);
    let clock = (refresh_rate * u64::from(xres + xblank) * u64::from(yres + yblank) / 10_000_000) as u32;
    let mut did = [0u8; 128];
    did[..4].copy_from_slice(&[0x70, 0x13, 23, 0x03]);
    did[5..8].copy_from_slice(&[0x03, 0x00, 0x14]);
    did[8..11].copy_from_slice(&clock.to_le_bytes()[..3]);
    did[11] = 0x88;
    for (i, v) in [xres, xblank, xfront, xsync, yres, yblank, yfront, ysync].into_iter().enumerate() {
        did[12 + 2 * i..14 + 2 * i].copy_from_slice(&((v - 1) as u16).to_le_bytes());
    }
    did[28] = 0u8.wrapping_sub(did[1..28].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    did[127] = 0u8.wrapping_sub(did[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    did
}

/// A DisplayID block: `version`, then `blocks` (tag, revision, payload),
/// both checksums made.
fn displayid_block(version: u8, blocks: &[(u8, u8, &[u8])]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[..5].copy_from_slice(&[displayid::TAG, version, 0, 0x03, 0]);
    let mut at = 5;
    for &(tag, revision, payload) in blocks {
        b[at..at + 3].copy_from_slice(&[tag, revision, payload.len() as u8]);
        b[at + 3..at + 3 + payload.len()].copy_from_slice(payload);
        at += 3 + payload.len();
    }
    b[2] = (at - 5) as u8;
    b[at] = 0u8.wrapping_sub(b[1..at].iter().fold(0u8, |s, &x| s.wrapping_add(x)));
    b[127] = 0u8.wrapping_sub(b[..127].iter().fold(0u8, |s, &x| s.wrapping_add(x)));
    b
}

/// One 20-byte timing: `clock` as stored, then the eight fields as they
/// are (stored minus one here), `flags` byte 3, both syncs positive.
fn displayid_timing(clock: u32, flags: u8, fields: [u32; 8]) -> [u8; 20] {
    let mut d = [0u8; 20];
    d[..3].copy_from_slice(&(clock - 1).to_le_bytes()[..3]);
    d[3] = flags;
    for (i, v) in fields.into_iter().enumerate() {
        d[4 + 2 * i..6 + 2 * i].copy_from_slice(&((v - 1) as u16).to_le_bytes());
    }
    d[9] |= 0x80;
    d[17] |= 0x80;
    d
}

#[test]
fn qemus_displayid_block_gives_a_5k_screens_own_mode() {
    let did = qemu_displayid(5120, 2880);
    // By hand against the C code: 5120 + 1792 blank by 2880 + 100, at
    // 75 Hz: 75000 * 6912 * 2980 / 1e7 = 154483 = 0x025B73; 5119 =
    // 0x13FF; the checksum at 28.
    assert_eq!(&did[..14], &[0x70, 0x13, 23, 0x03, 0x00, 0x03, 0x00, 0x14, 0x73, 0x5B, 0x02, 0x88, 0xFF, 0x13]);
    assert_eq!(did[1..29].iter().fold(0u8, |s, &b| s.wrapping_add(b)), 0);
    let d = displayid::DisplayId::parse(&did).unwrap();
    assert_eq!((d.version(), d.product_type()), ((1, 3), 3));
    let blocks: Vec<_> = d.data_blocks().map(|b| (b.tag, b.revision, b.payload.len())).collect();
    assert_eq!(blocks, [(0x03, 0, 20)]);
    let t: Vec<_> = d.timings().collect();
    assert_eq!(t.len(), 1);
    assert!(t[0].preferred);
    assert_eq!(t[0].aspect, 8);
    let timing = t[0].timing;
    assert_eq!((timing.h_active, timing.h_blank, timing.h_front_porch, timing.h_sync), (5120, 1792, 1280, 153));
    assert_eq!((timing.v_active, timing.v_blank, timing.v_front_porch, timing.v_sync), (2880, 100, 14, 14));
    assert_eq!((timing.pixel_clock_khz, timing.h_sync_positive, timing.v_sync_positive), (1_544_840, Some(false), Some(false)));
    assert_eq!(d.preferred(), Some(Size { width: 5120, height: 2880, refresh: 75, interlaced: false }));
    assert_eq!(d.summary().to_string(), "DisplayID 1.3: 1 timing, its own mode 5120x2880 at 75 Hz");
    // As QEMU sends it to `bochs`: the base block without a timing of
    // its own (its first descriptor not a timing), then the DTA block,
    // then this one, byte 126 counting two.
    let mut base = qemu_edid(1024, 768);
    base[54..72].fill(0);
    base[57] = 0x10;
    base[126] = 2;
    fix_checksum(&mut base);
    let mut bytes = base.to_vec();
    bytes.extend_from_slice(&qemu_dta());
    bytes.extend_from_slice(&did);
    let m = Monitor::parse(&bytes).unwrap();
    assert!(m.cta.is_some() && m.displayid.is_some());
    assert_eq!(m.preferred(), Some(Size { width: 5120, height: 2880, refresh: 75, interlaced: false }));
    let all = sizes(m.modes());
    // The base block's 17 (its timing gone), the DisplayID block's one,
    // the CTA block's six.
    assert_eq!(all.len(), 17 + 1 + 6);
    assert_eq!(all[17], (5120, 2880, 75));
    assert_eq!(all[18], (5120, 2160, 50));
    // Not counted by byte 126: not looked at.
    let mut one = bytes.clone();
    one[126] = 1;
    fix_checksum((&mut one[..128]).try_into().unwrap());
    assert_eq!(Monitor::parse(&one).unwrap().displayid, None);
    assert_eq!(displayid::find(&bytes, 2), Some(d));
    assert_eq!(displayid::find(&bytes[..300], 2), None, "not all there");
    // A base block with a timing of its own keeps it.
    let mut bytes = qemu_edid(1024, 768).to_vec();
    bytes[126] = 1;
    fix_checksum((&mut bytes[..128]).try_into().unwrap());
    bytes.extend_from_slice(&did);
    assert_eq!(Monitor::parse(&bytes).unwrap().preferred().map(|s| (s.width, s.height)), Some((1024, 768)));
}

#[test]
fn displayid_2_uses_type_vii_and_1_kilohertz() {
    // 3840x2160 at 60 Hz: 533.25 MHz over 3920 x 2222 (CVT-RB2).
    let t = displayid_timing(533_250, 0x80, [3840, 80, 8, 32, 2160, 62, 48, 8]);
    let d = displayid::DisplayId::parse(&displayid_block(0x20, &[(displayid::TIMING_VII, 0, &t)])).unwrap();
    assert_eq!(d.version(), (2, 0));
    assert_eq!(d.preferred(), Some(Size { width: 3840, height: 2160, refresh: 61, interlaced: false }));
    let only = d.timings().next().unwrap().timing;
    assert_eq!((only.pixel_clock_khz, only.h_front_porch, only.h_sync_positive), (533_250, 8, Some(true)));
    // Each sync's polarity from its own porch's bit 15.
    let mut h_only = t;
    h_only[17] &= 0x7F;
    let one = displayid::DisplayId::parse(&displayid_block(0x20, &[(displayid::TIMING_VII, 0, &h_only)])).unwrap().timings().next().unwrap().timing;
    assert_eq!((one.h_sync_positive, one.v_sync_positive, one.v_front_porch), (Some(true), Some(false), 48));
    // A type I block in a 2.x section, or type VII in 1.x: not its
    // version's, not read.
    let wrong = displayid::DisplayId::parse(&displayid_block(0x20, &[(displayid::TIMING_I, 0, &t)])).unwrap();
    assert_eq!(wrong.timings().count(), 0);
    let wrong = displayid::DisplayId::parse(&displayid_block(0x13, &[(displayid::TIMING_VII, 0, &t)])).unwrap();
    assert_eq!(wrong.timings().count(), 0);
    // In 1.x the same bytes are 10 kHz units: ten times the clock.
    let d1 = displayid::DisplayId::parse(&displayid_block(0x12, &[(displayid::TIMING_I, 0, &t)])).unwrap();
    assert_eq!(d1.timings().next().unwrap().timing.pixel_clock_khz, 5_332_500);
}

#[test]
fn a_displayid_block_that_lies_loses_only_what_it_lies_about() {
    let a = displayid_timing(14_850, 0x00, [1920, 280, 88, 44, 1080, 45, 4, 5]);
    let b = displayid_timing(14_850, 0x90, [1920, 280, 88, 44, 540, 22, 2, 5]);
    let good = displayid_block(0x13, &[(displayid::TIMING_I, 0, &[a, b].concat())]);
    let d = displayid::DisplayId::parse(&good).unwrap();
    let t: Vec<_> = d.timings().map(|t| (t.preferred, t.timing.size())).collect();
    assert_eq!(t.len(), 2);
    assert_eq!(t[0], (false, Size { width: 1920, height: 1080, refresh: 60, interlaced: false }));
    assert!(t[1].0 && t[1].1.interlaced, "the second preferred and interlaced");
    assert_eq!(d.preferred(), Some(t[1].1), "the first marked preferred, not the first");
    // Each checksum wrong; another tag; too short; a version not 1 or 2;
    // a section longer than the block has room for.
    let mut bad = good;
    bad[127] ^= 1;
    assert_eq!(displayid::DisplayId::parse(&bad), None, "the block's checksum");
    let mut bad = good;
    let at = 5 + usize::from(good[2]);
    (bad[at], bad[127]) = (bad[at].wrapping_add(1), bad[127].wrapping_sub(1));
    assert_eq!(displayid::DisplayId::parse(&bad), None, "DisplayID's checksum");
    let mut bad = good;
    (bad[0], bad[127]) = (cta::TAG, bad[127].wrapping_add(displayid::TAG).wrapping_sub(cta::TAG));
    assert_eq!(displayid::DisplayId::parse(&bad), None);
    assert_eq!(displayid::DisplayId::parse(&good[..127]), None);
    for version in [0x00, 0x30, 0xF2] {
        let mut bad = displayid_block(version, &[(displayid::TIMING_I, 0, &a)]);
        bad[0] = displayid::TAG;
        assert_eq!(displayid::DisplayId::parse(&bad), None, "version {version:#x}");
    }
    let mut long = good;
    (long[2], long[127]) = (122, long[127].wrapping_add(good[2]).wrapping_sub(122));
    assert_eq!(displayid::DisplayId::parse(&long), None, "122 bytes cannot fit");
    // A data block longer than the section: it and the rest dropped.
    let mut lying = displayid_block(0x13, &[(0x7F, 0, &[1, 2]), (displayid::TIMING_I, 0, &a)]);
    let old = lying[7];
    lying[7] = 40;
    let at = 5 + usize::from(lying[2]);
    lying[at] = lying[at].wrapping_add(old).wrapping_sub(40);
    lying[127] = 0;
    lying[127] = 0u8.wrapping_sub(lying.iter().fold(0u8, |s, &x| s.wrapping_add(x)));
    let d = displayid::DisplayId::parse(&lying).unwrap();
    assert_eq!((d.data_blocks().count(), d.timings().count()), (0, 0));
    // Padding (an all-zero header) ends the blocks; a payload not whole
    // descriptors loses its piece; an empty section has none.
    let padded = displayid_block(0x13, &[(displayid::TIMING_I, 0, &a), (0, 0, &[]), (displayid::TIMING_I, 0, &b)]);
    assert_eq!(displayid::DisplayId::parse(&padded).unwrap().timings().count(), 1);
    let ragged = displayid_block(0x13, &[(displayid::TIMING_I, 0, &[&a[..], &b[..7]].concat())]);
    assert_eq!(displayid::DisplayId::parse(&ragged).unwrap().timings().count(), 1);
    let empty = displayid::DisplayId::parse(&displayid_block(0x13, &[])).unwrap();
    assert_eq!((empty.data_blocks().count(), empty.preferred()), (0, None));
    assert_eq!(empty.summary().to_string(), "DisplayID 1.3: 0 timings, none its own");
    // The largest fields (65536 a side, the clock's 24 bits): read, and
    // a refresh that rounds to 0 is no mode.
    let huge = displayid_timing(1, 0x80, [65536, 65536, 1, 1, 65536, 65536, 1, 1]);
    let d = displayid::DisplayId::parse(&displayid_block(0x13, &[(displayid::TIMING_I, 0, &huge)])).unwrap();
    assert_eq!(d.timings().count(), 0);
    let fast = displayid_timing(1 << 24, 0x80, [65536, 1, 1, 1, 65536, 1, 1, 1]);
    let d = displayid::DisplayId::parse(&displayid_block(0x13, &[(displayid::TIMING_I, 0, &fast)])).unwrap();
    assert_eq!(d.preferred().map(|s| (s.width, s.height)), Some((65536, 65536)));
}

/// A block with its base block's size `cm` and its preferred timing's
/// `mm` set (desktop-k232-2), the checksum made good.
fn sized(cm: (u8, u8), mm: (u32, u32)) -> Edid {
    let mut bytes = qemu_edid(2560, 1440);
    (bytes[21], bytes[22]) = cm;
    bytes[54 + 12] = mm.0 as u8;
    bytes[54 + 13] = mm.1 as u8;
    bytes[54 + 14] = ((mm.0 & 0xF00) >> 4 | (mm.1 & 0xF00) >> 8) as u8;
    fix_checksum(&mut bytes);
    Edid::parse(&bytes).unwrap()
}

#[test]
fn the_screens_size_in_mm_from_the_timing_when_the_base_block_agrees() {
    // QEMU at its 100 dpi: 650 x 365 mm, "65 x 36" cm.
    let edid = Edid::parse(&qemu_edid(2560, 1440)).unwrap();
    assert_eq!(edid.size_mm(), Some((650, 365)));
    // Given a 13.3-inch panel's size (dbus' SetUIInfo): 294 x 165 mm,
    // "29 x 16" cm - QEMU cuts the cm, 5 mm off: still the timing's.
    let edid = Edid::parse(&qemu_edid_mm(2560, 1440, Some((294, 165)))).unwrap();
    assert_eq!(edid.size_cm(), Some((29, 16)));
    assert_eq!(edid.size_mm(), Some((294, 165)));
    // A 27-inch monitor: 597 x 336 mm, "60 x 34" cm.
    assert_eq!(sized((60, 34), (597, 336)).size_mm(), Some((597, 336)));
    // 10 mm or a tenth, whichever is more: 660 against 600 agrees, 661 not.
    assert_eq!(sized((60, 34), (660, 336)).size_mm(), Some((660, 336)));
    assert_eq!(sized((60, 34), (661, 336)).size_mm(), Some((600, 340)));
    assert_eq!(sized((10, 10), (110, 90)).size_mm(), Some((110, 90)));
    assert_eq!(sized((10, 10), (111, 100)).size_mm(), Some((100, 100)));
    assert_eq!(sized((10, 10), (100, 89)).size_mm(), Some((100, 100)));
    // Below 100 mm the 10 mm: 60 against 50 agrees, 61 not.
    assert_eq!(sized((5, 5), (60, 40)).size_mm(), Some((60, 40)));
    assert_eq!(sized((5, 5), (61, 50)).size_mm(), Some((50, 50)));
}

#[test]
fn a_size_that_is_wrong_is_the_base_blocks_or_none() {
    // The timing's mm in cm (Linux's EDID_QUIRK_DETAILED_IN_CM).
    assert_eq!(sized((60, 34), (60, 34)).size_mm(), Some((600, 340)));
    // The timing's mm another picture's: the base block's.
    assert_eq!(sized((60, 34), (1600, 900)).size_mm(), Some((600, 340)));
    // No mm in the timing: the base block's.
    assert_eq!(sized((60, 34), (0, 0)).size_mm(), Some((600, 340)));
    assert_eq!(sized((60, 34), (597, 0)).size_mm(), Some((600, 340)));
    // A side of 0 is none, even where 0 would be within 10 mm of it.
    assert_eq!(sized((1, 1), (0, 10)).size_mm(), Some((10, 10)));
    // A projector: no size in the base block, whatever the timing says.
    assert_eq!(sized((0, 0), (0, 0)).size_mm(), None);
    assert_eq!(sized((0, 0), (597, 336)).size_mm(), None);
    // EDID 1.4's aspect ratio (one byte 0): not a size.
    assert_eq!(sized((0, 79), (597, 336)).size_mm(), None);
    assert_eq!(sized((60, 0), (597, 336)).size_mm(), None);
    // No preferred timing (EDID 1.3 without feature bit 1): the base block's.
    let mut bytes = qemu_edid(2560, 1440);
    bytes[19] = 3;
    bytes[24] &= !0x02;
    fix_checksum(&mut bytes);
    assert_eq!(Edid::parse(&bytes).unwrap().size_mm(), Some((650, 360)));
}
