//! A USB speaker's descriptors and answers (usb::audio, K240;
//! k240-uac2-1): whatever a device plugged in says - its configuration
//! (UAC1 or UAC2: terminals, clocks, settings, endpoints), its clock's
//! RANGE and CUR answers, its feedback. The first byte splits the rest:
//! its low 7 bits times 4 is where the configuration ends and the
//! clock's answer begins (all of it, if past the end); its top bit,
//! high speed. What must hold: no panic; a speaker only of what can be
//! played - 1 to 8 channels of 1 to 4 bytes, no more bits than those,
//! an OUT endpoint, a feedback endpoint (if any) IN, a UAC2 one with a
//! clock; its rates read from any answer within RATES_MAX, none 0 or
//! past RATE_MOST, none twice; a feedback rate within an eighth of the
//! rate played, and followed (`Pace`) within each batch's room, exactly
//! the rate over many batches unless the room cut one. And (usb-mic-1)
//! a microphone only of what can be recorded, its packets' places
//! inside the record area.
#![no_main]
use usb::audio::{feedback_rate, microphone, one_rate, ranges, record_packet, record_place, record_places, speaker, Pace, BUFFER, RATES_MAX, RATE_MOST, RECORD_AT};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&first, rest)) = data.split_first() else { return 0 };
    let split = (usize::from(first & 0x7F) * 4).min(rest.len());
    let high_speed = first & 0x80 != 0;
    let (config, answer) = rest.split_at(split);
    // A microphone (usb-mic-1): only of what can be recorded - 1 to 8
    // channels of 2 to 4 bytes, an IN endpoint, no feedback - and its
    // packets, at its best rate, in places inside the record area.
    if let Some(m) = microphone(config) {
        assert!((1..=8).contains(&m.channels) && (2..=4).contains(&m.sample_bytes));
        assert!(m.bits <= 8 * m.sample_bytes);
        assert!(m.packet > 0 && m.packet <= 0x7FF && m.endpoint & 0x80 != 0 && m.endpoint & 0x0F != 0);
        assert_eq!(m.feedback, 0);
        let packet = record_packet(m.best_rate(), m.interval_us(high_speed), m.frame_bytes(), m.packet);
        assert!(packet <= usize::from(m.packet));
        if let Some(places) = record_places(packet) {
            for n in [0, 1, places as u32 - 1, places as u32, u32::MAX] {
                let at = record_place(n, packet).unwrap();
                assert!(at >= RECORD_AT && at + packet <= BUFFER && at / 4096 == (at + packet - 1) / 4096);
            }
        }
    }
    let Some(mut s) = speaker(config) else {
        // No speaker: the answers alone, read into nothing in particular.
        if let Some(mut s) = speaker(&usb_audio_seed()) {
            let _ = ranges(answer, &mut s);
            let _ = one_rate(answer, &mut s);
        }
        let _ = feedback_rate(answer, high_speed, 48_000);
        return 0;
    };
    assert!((1..=8).contains(&s.channels) && (1..=4).contains(&s.sample_bytes));
    assert!(s.bits <= 8 * s.sample_bytes);
    assert!(s.packet > 0 && s.packet <= 0x7FF && s.endpoint & 0x80 == 0 && s.endpoint & 0x0F != 0);
    assert!(s.feedback == 0 || s.feedback & 0x80 != 0);
    assert!(s.version == 1 || s.version == 2);
    assert!(s.version == 1 || s.clock != 0);
    assert!(usize::from(s.rate_count) <= RATES_MAX);
    let _ = s.fits(s.best_rate(), high_speed);
    if s.version == 2 {
        let found = ranges(answer, &mut s);
        let rates = &s.rates[..usize::from(s.rate_count)];
        assert_eq!(found, !rates.is_empty());
        assert!(rates.len() <= RATES_MAX);
        for (n, &r) in rates.iter().enumerate() {
            assert!((1..=RATE_MOST).contains(&r), "{r}");
            assert!(!rates[..n].contains(&r), "{r} twice");
        }
        if found {
            assert!(s.takes(s.best_rate()));
        }
        if one_rate(answer, &mut s) {
            assert_eq!(s.rate_count, 1);
        }
    }
    let nominal = s.best_rate();
    if let Some(mhz) = feedback_rate(answer, high_speed, nominal) {
        let n = u64::from(nominal) * 1000;
        assert!(mhz >= n - n / 8 && mhz <= n + n / 8);
        // Followed (k240-feedback-1): each batch within its room, and
        // over many within a frame of the rate times the time.
        let mut pace = Pace::new(nominal);
        assert!(pace.follow(mhz));
        let interval = s.interval_us(high_speed);
        let packets = usize::from(first & 7) + 1;
        let room = packets * (usize::from(s.packet) / s.frame_bytes());
        let mut sent = 0u64;
        let mut cut = false;
        for _ in 0..64 {
            let f = pace.frames(packets, interval, room);
            assert!(f <= room);
            cut |= f == room;
            sent += f as u64;
        }
        let owed = u128::from(mhz) * 64 * packets as u128 * u128::from(interval.min(1_000_000)) / 1_000_000_000;
        assert!(cut || u128::from(sent) == owed, "{sent} sent, {owed} owed");
    }
});

/// A UAC2 speaker to read answers into when the input makes none.
fn usb_audio_seed() -> Vec<u8> {
    let mut c = vec![9, 2, 0, 0, 2, 1, 0, 0x80, 50];
    c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0x20, 0]);
    c.extend_from_slice(&[8, 0x24, 0x0A, 0x29, 0x03, 0x07, 0, 0]);
    c.extend_from_slice(&[17, 0x24, 2, 2, 0x01, 0x01, 0, 0x29, 2, 0x03, 0, 0, 0, 0, 0, 0, 0]);
    c.extend_from_slice(&[9, 4, 1, 1, 2, 1, 2, 0x20, 0]);
    c.extend_from_slice(&[16, 0x24, 1, 2, 0, 1, 0x01, 0, 0, 0, 2, 0x03, 0, 0, 0, 0]);
    c.extend_from_slice(&[6, 0x24, 2, 1, 2, 16]);
    c.extend_from_slice(&[7, 5, 0x01, 0x05, 32, 0, 1]);
    let total = (c.len() as u16).to_le_bytes();
    c[2] = total[0];
    c[3] = total[1];
    c
}
