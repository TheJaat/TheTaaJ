//! The crate's host tests: RFC 8010 Appendix A's examples byte for
//! byte, hostile messages, and PWG Raster pages written and read back.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::raster::{self, Page, SGRAY, SRGB};
use crate::*;

/// Bytes from RFC 8010's tables: hex numbers and strings as they stand.
enum Part<'a> {
    B(u8),
    W(u16),
    L(u32),
    S(&'a str),
}
use Part::*;

fn bytes(parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        match part {
            B(b) => out.push(*b),
            W(w) => out.extend_from_slice(&w.to_be_bytes()),
            L(l) => out.extend_from_slice(&l.to_be_bytes()),
            S(s) => out.extend_from_slice(s.as_bytes()),
        }
    }
    out
}

/// An attribute's first value as RFC 8010 writes it: tag, name, value.
fn attr<'a>(tag: u8, name: &'a str, value: &'a str) -> [Part<'a>; 5] {
    [B(tag), W(name.len() as u16), S(name), W(value.len() as u16), S(value)]
}

fn head() -> Vec<Part<'static>> {
    let mut parts = vec![B(OPERATION)];
    parts.extend(attr(CHARSET, "attributes-charset", "utf-8"));
    parts.extend(attr(LANGUAGE, "attributes-natural-language", "en-us"));
    parts
}

fn s(tag: u8, text: &str) -> Value {
    Value::text(tag, text)
}

fn operation(extra: Vec<Attribute>) -> Group {
    let mut attributes = vec![Attribute::new("attributes-charset", vec![s(CHARSET, "utf-8")]), Attribute::new("attributes-natural-language", vec![s(LANGUAGE, "en-us")])];
    attributes.extend(extra);
    Group { tag: OPERATION, attributes }
}

/// `message` written is `expected`, and `expected` read is `message`.
fn both_ways(message: &Message, expected: &[u8]) {
    assert_eq!(encode(message), expected);
    let (read, data) = decode(expected).unwrap();
    assert_eq!(&read, message);
    assert_eq!(data, expected.len());
}

#[test]
fn rfc8010_a1_print_job_request() {
    let mut parts = vec![B(1), B(1), W(PRINT_JOB), L(1)];
    parts.extend(head());
    parts.extend(attr(URI, "printer-uri", "ipp://printer.example.com/ipp/print/pinetree"));
    parts.extend(attr(NAME, "job-name", "foobar"));
    parts.extend([B(BOOLEAN), W(22), S("ipp-attribute-fidelity"), W(1), B(1)]);
    parts.extend([B(JOB), B(INTEGER), W(6), S("copies"), W(4), L(20)]);
    parts.extend(attr(KEYWORD, "sides", "two-sided-long-edge"));
    parts.extend([B(END), S("%!PDF...")]);
    let expected = bytes(&parts);
    let message = Message {
        version: (1, 1),
        code: PRINT_JOB,
        request_id: 1,
        groups: vec![
            operation(vec![
                Attribute::new("printer-uri", vec![s(URI, "ipp://printer.example.com/ipp/print/pinetree")]),
                Attribute::new("job-name", vec![s(NAME, "foobar")]),
                Attribute::new("ipp-attribute-fidelity", vec![Value::Boolean(true)]),
            ]),
            Group { tag: JOB, attributes: vec![Attribute::new("copies", vec![Value::Integer(20)]), Attribute::new("sides", vec![s(KEYWORD, "two-sided-long-edge")])] },
        ],
    };
    let mut written = encode(&message);
    written.extend_from_slice(b"%!PDF...");
    assert_eq!(written, expected);
    let (read, data) = decode(&expected).unwrap();
    assert_eq!(read, message);
    assert_eq!(&expected[data..], b"%!PDF...");
}

#[test]
fn rfc8010_a4_print_job_response_with_unsupported_attributes() {
    let mut parts = vec![B(1), B(1), W(0x0001), L(1)];
    parts.extend(head());
    parts.extend(attr(TEXT, "status-message", "successful-ok-ignored-or-substituted-attributes"));
    parts.extend([B(UNSUPPORTED_GROUP), B(INTEGER), W(6), S("copies"), W(4), L(20)]);
    parts.extend([B(UNSUPPORTED), W(5), S("sides"), W(0)]);
    parts.extend([B(JOB), B(INTEGER), W(6), S("job-id"), W(4), L(147)]);
    parts.extend(attr(URI, "job-uri", "ipp://printer.example.com/ipp/print/pinetree/147"));
    parts.extend([B(ENUM), W(9), S("job-state"), W(4), L(3), B(END)]);
    let message = Message {
        version: (1, 1),
        code: 1,
        request_id: 1,
        groups: vec![
            operation(vec![Attribute::new("status-message", vec![s(TEXT, "successful-ok-ignored-or-substituted-attributes")])]),
            Group { tag: UNSUPPORTED_GROUP, attributes: vec![Attribute::new("copies", vec![Value::Integer(20)]), Attribute::new("sides", vec![Value::OutOfBand(UNSUPPORTED)])] },
            Group {
                tag: JOB,
                attributes: vec![
                    Attribute::new("job-id", vec![Value::Integer(147)]),
                    Attribute::new("job-uri", vec![s(URI, "ipp://printer.example.com/ipp/print/pinetree/147")]),
                    Attribute::new("job-state", vec![Value::Enum(JOB_PENDING)]),
                ],
            },
        ],
    };
    both_ways(&message, &bytes(&parts));
    assert!(message.ok());
    assert_eq!(message.find(JOB, "job-id").and_then(|a| a.values[0].as_integer()), Some(147));
    assert_eq!(status_name(message.code), "successful-ok-ignored-or-substituted-attributes");
}

#[test]
fn rfc8010_a7_create_job_with_a_collection() {
    let mut parts = vec![B(1), B(1), W(CREATE_JOB), L(1)];
    parts.extend(head());
    parts.extend(attr(URI, "printer-uri", "ipp://printer.example.com/ipp/print/pinetree"));
    parts.extend([B(BEGIN_COLLECTION), W(9), S("media-col"), W(0)]);
    parts.extend([B(MEMBER), W(0), W(10), S("media-size")]);
    parts.extend([B(BEGIN_COLLECTION), W(0), W(0)]);
    parts.extend([B(MEMBER), W(0), W(11), S("x-dimension"), B(INTEGER), W(0), W(4), L(21000)]);
    parts.extend([B(MEMBER), W(0), W(11), S("y-dimension"), B(INTEGER), W(0), W(4), L(29700)]);
    parts.extend([B(END_COLLECTION), W(0), W(0)]);
    parts.extend([B(MEMBER), W(0), W(10), S("media-type"), B(KEYWORD), W(0), W(10), S("stationery")]);
    parts.extend([B(END_COLLECTION), W(0), W(0), B(END)]);
    let size = Value::Collection(vec![(String::from("x-dimension"), vec![Value::Integer(21000)]), (String::from("y-dimension"), vec![Value::Integer(29700)])]);
    let media = Value::Collection(vec![(String::from("media-size"), vec![size]), (String::from("media-type"), vec![s(KEYWORD, "stationery")])]);
    let message = Message {
        version: (1, 1),
        code: CREATE_JOB,
        request_id: 1,
        groups: vec![operation(vec![Attribute::new("printer-uri", vec![s(URI, "ipp://printer.example.com/ipp/print/pinetree")]), Attribute::new("media-col", vec![media])])],
    };
    both_ways(&message, &bytes(&parts));
}

#[test]
fn rfc8010_a8_get_jobs_request_with_several_values() {
    let mut parts = vec![B(1), B(1), W(GET_JOBS), L(123)];
    parts.extend(head());
    parts.extend(attr(URI, "printer-uri", "ipp://printer.example.com/ipp/print/pinetree"));
    parts.extend([B(INTEGER), W(5), S("limit"), W(4), L(50)]);
    parts.extend(attr(KEYWORD, "requested-attributes", "job-id"));
    parts.extend(attr(KEYWORD, "", "job-name"));
    parts.extend(attr(KEYWORD, "", "document-format"));
    parts.push(B(END));
    let message = Message {
        version: (1, 1),
        code: GET_JOBS,
        request_id: 123,
        groups: vec![operation(vec![
            Attribute::new("printer-uri", vec![s(URI, "ipp://printer.example.com/ipp/print/pinetree")]),
            Attribute::new("limit", vec![Value::Integer(50)]),
            Attribute::new("requested-attributes", vec![s(KEYWORD, "job-id"), s(KEYWORD, "job-name"), s(KEYWORD, "document-format")]),
        ])],
    };
    both_ways(&message, &bytes(&parts));
    assert_eq!(message.find(OPERATION, "requested-attributes").unwrap().strings().collect::<Vec<_>>(), vec!["job-id", "job-name", "document-format"]);
}

#[test]
fn rfc8010_a9_get_jobs_response_with_an_empty_group() {
    let mut parts = vec![B(1), B(1), W(0), L(123)];
    parts.extend(head());
    parts.extend(attr(TEXT, "status-message", "successful-ok"));
    parts.extend([B(JOB), B(INTEGER), W(6), S("job-id"), W(4), L(147)]);
    parts.extend([B(NAME_LANG), W(8), S("job-name"), W(12), W(5), S("fr-ca"), W(3), S("fou")]);
    parts.extend([B(JOB), B(JOB), B(INTEGER), W(6), S("job-id"), W(4), L(148)]);
    parts.extend([B(NAME_LANG), W(8), S("job-name"), W(18), W(5), S("de-CH"), W(9), S("isch guet"), B(END)]);
    let job = |id, language: &str, name: &str| Group {
        tag: JOB,
        attributes: vec![Attribute::new("job-id", vec![Value::Integer(id)]), Attribute::new("job-name", vec![Value::NameLang(String::from(language), String::from(name))])],
    };
    let message = Message {
        version: (1, 1),
        code: 0,
        request_id: 123,
        groups: vec![operation(vec![Attribute::new("status-message", vec![s(TEXT, "successful-ok")])]), job(147, "fr-ca", "fou"), Group { tag: JOB, attributes: Vec::new() }, job(148, "de-CH", "isch guet")],
    };
    both_ways(&message, &bytes(&parts));
    assert_eq!(message.groups[3].attributes[1].values[0].as_str(), Some("isch guet"));
}

#[test]
fn every_value_type_reads_back() {
    let mut message = Message::request(GET_PRINTER_ATTRIBUTES, 9, "ipp://10.0.2.2:8631/ipp/print");
    let values = vec![
        Value::Integer(-5),
        Value::Boolean(false),
        Value::Enum(JOB_COMPLETED),
        Value::Octets(vec![0, 1, 2]),
        Value::DateTime([7, 230, 1, 1, 0, 0, 0, 0, b'+', 0, 0]),
        Value::Resolution(600, 300, 3),
        Value::Range(1, 999),
        Value::TextLang(String::from("en"), String::from("hello")),
        s(MIME, "application/pdf"),
        s(URI_SCHEME, "ipps"),
        Value::OutOfBand(NO_VALUE),
        Value::OutOfBand(0x15),
        Value::Opaque(0x5F, vec![9, 9]),
        Value::Opaque(0x7F, vec![0, 0, 0x01, 0, 1]),
    ];
    message.add(PRINTER, Attribute::new("all", values));
    message.add(PRINTER, Attribute::new("more", vec![Value::Integer(1)]));
    message.add(JOB, Attribute::new("x", vec![Value::Integer(2)]));
    assert_eq!(message.groups.len(), 3);
    let (read, _) = decode(&encode(&message)).unwrap();
    assert_eq!(read, message);
    assert_eq!(read.find(PRINTER, "more").unwrap().values, vec![Value::Integer(1)]);
    assert!(read.find(JOB, "all").is_none());
    assert_eq!((job_state_name(JOB_PROCESSING), job_ended(JOB_PROCESSING), job_ended(JOB_ABORTED)), ("processing", false, true));
    assert!(!Message { code: 0x0406, ..read }.ok());
    assert_eq!(status_name(0x0406), "client-error-not-found");
    assert_eq!(status_name(0x9999), "an unknown status");
}

#[test]
fn hostile_messages_are_errors_not_panics() {
    let good = encode(&Message::request(GET_PRINTER_ATTRIBUTES, 1, "ipp://x/"));
    // Cut anywhere: short.
    for end in 0..good.len() {
        assert_eq!(decode(&good[..end]).map(|_| ()), Err(Error::Short), "cut at {end}");
    }
    let header = |rest: &[u8]| {
        let mut b = vec![2, 0, 0, 0, 0, 0, 0, 1];
        b.extend_from_slice(rest);
        b
    };
    // An attribute before any group; an additional value first in a group.
    assert_eq!(decode(&header(&[INTEGER, 0, 1, b'a', 0, 4, 0, 0, 0, 1, END])), Err(Error::Bad));
    assert_eq!(decode(&header(&[OPERATION, INTEGER, 0, 0, 0, 4, 0, 0, 0, 1, END])), Err(Error::Bad));
    // Fixed sizes.
    for (tag, length) in [(INTEGER, 3u8), (ENUM, 5), (BOOLEAN, 2), (DATE_TIME, 10), (RESOLUTION, 8), (RANGE, 9), (NO_VALUE, 1), (0x7F, 3)] {
        let mut rest = vec![OPERATION, tag, 0, 1, b'a', 0, length];
        rest.extend(core::iter::repeat_n(0u8, usize::from(length)));
        rest.push(END);
        assert_eq!(decode(&header(&rest)), Err(Error::Bad), "tag {tag:#x}");
    }
    assert_eq!(decode(&header(&[OPERATION, BOOLEAN, 0, 1, b'a', 0, 1, 2, END])), Err(Error::Bad));
    // A language string whose parts do not fill it, or overrun it.
    assert_eq!(decode(&header(&[OPERATION, TEXT_LANG, 0, 1, b'a', 0, 5, 0, 0, 0, 0, 9, END])), Err(Error::Bad));
    assert_eq!(decode(&header(&[OPERATION, TEXT_LANG, 0, 1, b'a', 0, 4, 0, 0, 0, 5, END])), Err(Error::Short));
    // Collections: a value before any member, a member name with a name,
    // a stray end, a delimiter inside, no end at all.
    let open = [OPERATION, BEGIN_COLLECTION, 0, 1, b'c', 0, 0];
    for inner in [&[INTEGER, 0, 0, 0, 4, 0, 0, 0, 1][..], &[MEMBER, 0, 1, b'x', 0, 0][..], &[JOB, 0, 0][..], &[END_COLLECTION, 0, 0, 0, 1, b'x'][..]] {
        let mut rest = open.to_vec();
        rest.extend_from_slice(inner);
        rest.extend_from_slice(&[END_COLLECTION, 0, 0, 0, 0, END]);
        assert!(decode(&header(&rest)).is_err(), "{inner:?}");
    }
    assert_eq!(decode(&header(&[OPERATION, END_COLLECTION, 0, 1, b'a', 0, 0, END])), Err(Error::Bad));
    assert_eq!(decode(&header(&[OPERATION, MEMBER, 0, 1, b'a', 0, 0, END])), Err(Error::Bad));
    let mut unended = open.to_vec();
    unended.push(END);
    assert!(decode(&header(&unended)).is_err());
    // Nesting: DEPTH_MAX deep is fine, one more is not.
    let nested = |depth: usize| {
        let mut rest = vec![OPERATION, BEGIN_COLLECTION, 0, 1, b'c', 0, 0];
        for _ in 1..depth {
            rest.extend_from_slice(&[MEMBER, 0, 0, 0, 1, b'm', BEGIN_COLLECTION, 0, 0, 0, 0]);
        }
        for _ in 0..depth {
            rest.extend_from_slice(&[END_COLLECTION, 0, 0, 0, 0]);
        }
        rest.push(END);
        header(&rest)
    };
    assert!(decode(&nested(DEPTH_MAX)).is_ok());
    assert_eq!(decode(&nested(DEPTH_MAX + 1)), Err(Error::TooMuch));
    // More than VALUES_MAX values.
    let mut many = vec![OPERATION, INTEGER, 0, 1, b'a', 0, 4, 0, 0, 0, 0];
    for _ in 0..VALUES_MAX {
        many.extend_from_slice(&[INTEGER, 0, 0, 0, 4, 0, 0, 0, 0]);
    }
    many.push(END);
    assert_eq!(decode(&header(&many)), Err(Error::TooMuch));
    // Text that is not UTF-8 is read, not refused.
    let (message, _) = decode(&header(&[OPERATION, TEXT, 0, 1, b'a', 0, 2, 0xFF, b'x', END])).unwrap();
    assert_eq!(message.groups[0].attributes[0].values[0].as_str(), Some("\u{FFFD}x"));
}

// ----- PWG Raster ------------------------------------------------------------

fn page(width: u32, height: u32, color_space: u32, pixels: Vec<u8>) -> Page {
    Page { width, height, dpi: (300, 300), color_space, size_points: (595, 842), size_name: String::from("iso_a4_210x297mm"), pixels }
}

#[test]
fn a_raster_page_reads_back_and_its_header_is_cups() {
    let mut pixels = Vec::new();
    for y in 0..40u32 {
        for x in 0..50u32 {
            // White lines, then lines of runs and noise.
            let pixel = if y < 10 { [255, 255, 255] } else if x < 20 { [1, 2, 3] } else { [(x * 7 + y) as u8, (x * y) as u8, 9] };
            pixels.extend_from_slice(&pixel);
        }
    }
    let color = page(50, 40, SRGB, pixels);
    let gray = page(300, 2, SGRAY, (0..600u32).map(|n| (n / 3) as u8).collect());
    let mut stream = raster::start();
    raster::write(&color, 2, &mut stream);
    raster::write(&gray, 2, &mut stream);
    assert_eq!(&stream[..4], b"RaS2");
    // The header's fields where CUPS has them.
    let field = |at: usize| u32::from_be_bytes(stream[4 + at..8 + at].try_into().unwrap());
    assert_eq!(&stream[4..13], b"PwgRaster");
    assert_eq!((field(276), field(280), field(352), field(356)), (300, 300, 595, 842));
    assert_eq!((field(372), field(376), field(384), field(388), field(392)), (50, 40, 8, 24, 150));
    assert_eq!((field(396), field(400), field(420), field(452)), (0, SRGB, 3, 2));
    assert_eq!(&stream[4 + 1732..4 + 1748], b"iso_a4_210x297mm");
    // Ten white lines are one repeat.
    assert_eq!(stream[4 + raster::HEADER], 9);
    assert_eq!(raster::read(&stream).unwrap(), vec![color.clone(), gray]);
    // Compressed: far less than the 6000 bytes of pixels.
    assert!(stream.len() < 4 + 2 * raster::HEADER + 4000);
    assert_eq!(raster::media_points("na_letter_8.5x11in"), Some((612, 792)));
    assert!(raster::media_points("nope").is_none());
}

#[test]
fn long_runs_and_lines_split_at_128_and_256() {
    // 300 white pixels a line, 600 lines alike: runs of 128 and repeats of 256.
    let wide = page(300, 600, SGRAY, vec![255; 300 * 600]);
    let mut stream = raster::start();
    raster::write(&wide, 1, &mut stream);
    assert_eq!(raster::read(&stream).unwrap(), vec![wide]);
    // Noise of 300: literal runs of 128.
    let noise = page(300, 1, SGRAY, (0..300u32).map(|n| (n * 97 % 251) as u8).collect());
    let mut stream = raster::start();
    raster::write(&noise, 1, &mut stream);
    assert_eq!(raster::read(&stream).unwrap(), vec![noise]);
}

#[test]
fn a_hostile_raster_is_an_error() {
    let good = {
        let mut stream = raster::start();
        raster::write(&page(4, 2, SRGB, vec![7; 24]), 1, &mut stream);
        stream
    };
    assert_eq!(raster::read(b"RaS3"), Err(raster::Error::Sync));
    for end in 5..good.len() {
        assert!(raster::read(&good[..end]).is_err(), "cut at {end}");
    }
    let with = |at: usize, value: u32| {
        let mut bad = good.clone();
        bad[4 + at..8 + at].copy_from_slice(&value.to_be_bytes());
        raster::read(&bad)
    };
    for (at, value) in [(400, 1), (384, 16), (388, 32), (392, 13), (396, 1), (372, 0), (376, 20001), (372, 20001)] {
        assert_eq!(with(at, value), Err(raster::Error::Header), "{at} = {value}");
    }
    // Big but within limits, with no data: short, not a 1 GiB allocation.
    let mut big = good[..4 + raster::HEADER].to_vec();
    big[4 + 372..4 + 376].copy_from_slice(&20000u32.to_be_bytes());
    big[4 + 376..4 + 380].copy_from_slice(&20000u32.to_be_bytes());
    big[4 + 392..4 + 396].copy_from_slice(&60000u32.to_be_bytes());
    assert_eq!(raster::read(&big), Err(raster::Error::Header), "past 1 GiB");
    big[4 + 376..4 + 380].copy_from_slice(&100u32.to_be_bytes());
    assert_eq!(raster::read(&big), Err(raster::Error::Short));
    // A run past the line's end; repeats past the page's end.
    let mut runs = good[..4 + raster::HEADER].to_vec();
    runs.extend_from_slice(&[0, 4, 1, 1, 1]);
    assert_eq!(raster::read(&runs), Err(raster::Error::Runs));
    let mut repeats = good[..4 + raster::HEADER].to_vec();
    repeats.extend_from_slice(&[2, 3, 1, 1, 1]);
    assert_eq!(raster::read(&repeats), Err(raster::Error::Runs));
    // Code 128 is read as CUPS reads it: 257 - 128 = 129 pixels as they are.
    let mut wide = raster::start();
    raster::write(&page(129, 1, SGRAY, vec![5; 129]), 1, &mut wide);
    wide.truncate(4 + raster::HEADER);
    wide.extend_from_slice(&[0, 128]);
    wide.extend_from_slice(&[6; 129]);
    assert_eq!(raster::read(&wide).unwrap()[0].pixels, vec![6; 129]);
}

#[test]
fn a_page_written_a_line_at_a_time_is_the_same() {
    let lines: Vec<Vec<u8>> = (0..600u32).map(|y| (0..30u32).map(|x| if y < 300 { 255 } else { ((x + y / 7) % 3) as u8 }).collect()).collect();
    let whole = page(30, 600, SGRAY, lines.concat());
    let mut at_once = raster::start();
    raster::write(&whole, 1, &mut at_once);
    let mut by_line = raster::start();
    let mut writer = raster::PageWriter::start(&whole, 1, &mut by_line);
    for line in &lines {
        writer.line(line, &mut by_line);
    }
    writer.finish(&mut by_line);
    assert_eq!(by_line, at_once);
    // A short line is filled with white; a long one cut.
    let mut out = raster::start();
    let small = page(4, 2, SGRAY, Vec::new());
    let mut writer = raster::PageWriter::start(&small, 1, &mut out);
    writer.line(&[1, 2], &mut out);
    writer.line(&[9, 9, 9, 9, 9, 9], &mut out);
    writer.finish(&mut out);
    assert_eq!(raster::read(&out).unwrap()[0].pixels, vec![1, 2, 255, 255, 9, 9, 9, 9]);
}
