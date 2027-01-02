//! The crate's host tests: the reader against hostile bytes, the writer,
//! the cache's rules with a fake clock, and the querier and responder
//! driven packet by packet.

use alloc::vec;
use alloc::vec::Vec;

use crate::cache::{Cache, BYTES_MAX, PER_NAME_MAX, RECORDS_MAX, TTL_MAX};
use crate::engine::{self, mapped, reverse_name, tiebreak, Ask, Dest, Engine, Family, Interface, Packet, GROUP4, GROUP6, PORT};
use crate::name::Name;
use crate::wire::{self, Data, Error, Message, Question, Record, Writer, AA, PACKET_MAX, QR, TC, TYPE_A, TYPE_AAAA, TYPE_ANY, TYPE_NSEC, TYPE_PTR, TYPE_SRV, TYPE_TXT};

fn name(text: &str) -> Name {
    Name::parse(text).unwrap()
}

fn a(owner: &str, v4: [u8; 4], ttl: u32, flush: bool) -> Record {
    Record { name: name(owner), kind: TYPE_A, flush, ttl, data: Data::A(v4) }
}

fn response(records: &[Record]) -> Vec<u8> {
    let mut writer = Writer::new(0, QR | AA, PACKET_MAX);
    for record in records {
        assert!(writer.record(1, record));
    }
    writer.finish()
}

fn query(questions: &[Question], known: &[Record]) -> Vec<u8> {
    let mut writer = Writer::new(0, 0, PACKET_MAX);
    for question in questions {
        assert!(writer.question(question));
    }
    for record in known {
        assert!(writer.record(1, record));
    }
    writer.finish()
}

fn q(owner: &str, kind: u16) -> Question {
    Question { name: name(owner), kind, unicast: false }
}

// ----- names ---------------------------------------------------------------

#[test]
fn names_compare_without_case_and_keep_dots_inside_an_instance() {
    assert_eq!(name("Taaj.LOCAL"), name("taaj.local"));
    assert!(name("taaj.local").is_local() && !name("taaj.lan").is_local());
    let kind = name("_ipp._tcp.local");
    let instance = Name::instance("Printer 2.1 on floor 3", &kind).unwrap();
    assert_eq!(instance.labels().len(), 4);
    assert_eq!(instance.first(), "Printer 2.1 on floor 3");
    assert_eq!(instance.parent(), kind);
    assert!(instance.ends_with(&name("_tcp.local")) && !kind.ends_with(&instance));
    assert_eq!(alloc::format!("{instance}"), "Printer 2\\.1 on floor 3._ipp._tcp.local");
    assert_eq!(alloc::format!("{}", Name::from_labels(vec![vec![0xFF, b'a', 7]]).unwrap()), "\\255a\\007");
    assert_eq!(alloc::format!("{}", Name::from_labels(vec![b"tab\there".to_vec()]).unwrap()), "tab\\009here");
    assert_eq!(alloc::format!("{}", Name::root()), ".");
    assert_eq!(name("a.b.").join(&name("local")).unwrap(), name("a.b.local"));
    // Bounds: an empty label, one of 64 bytes, a name past 255.
    assert!(Name::parse("a..b").is_none() && Name::parse("").is_none());
    assert!(Name::parse(&"x".repeat(64)).is_none() && Name::parse(&"x".repeat(63)).is_some());
    let long = alloc::format!("{0}.{0}.{0}.{0}", "y".repeat(63));
    assert!(Name::parse(&long).is_none());
    assert!(wire::is_host_label("taaj-2") && !wire::is_host_label("-taaj") && !wire::is_host_label("ta aj") && !wire::is_host_label(""));
}

// ----- the reader: hostile bytes ------------------------------------------

fn header(questions: u16, answers: u16) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0x84, 0];
    bytes.extend_from_slice(&questions.to_be_bytes());
    bytes.extend_from_slice(&answers.to_be_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes
}

#[test]
fn a_written_message_reads_back_the_same() {
    let kind = name("_ipp._tcp.local");
    let instance = Name::instance("Office", &kind).unwrap();
    let records = vec![
        Record { name: kind.clone(), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(instance.clone()) },
        Record { name: instance.clone(), kind: TYPE_SRV, flush: true, ttl: 120, data: Data::Srv { priority: 0, weight: 0, port: 631, target: name("printer.local") } },
        Record { name: instance.clone(), kind: TYPE_TXT, flush: true, ttl: 4500, data: Data::Txt(vec![b"rp=ipp/print".to_vec(), Vec::new()]) },
        a("printer.local", [10, 0, 2, 9], 120, true),
        Record { name: name("printer.local"), kind: TYPE_AAAA, flush: true, ttl: 120, data: Data::Aaaa([0xFE, 0x80, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]) },
        Record { name: name("printer.local"), kind: TYPE_NSEC, flush: true, ttl: 120, data: Data::Nsec { next: name("printer.local"), types: vec![TYPE_A, TYPE_AAAA, TYPE_NSEC, 0x0101] } },
        Record { name: name("printer.local"), kind: 99, flush: false, ttl: 1, data: Data::Other(vec![1, 2, 3]) },
    ];
    let bytes = response(&records);
    let message = wire::parse(&bytes).unwrap();
    assert!(message.is_response() && message.is_standard());
    assert_eq!(message.answers, records);
    // Compression: "local" is written once, and once more inside the
    // NSEC, whose next name is never compressed (RFC 6762 §18.14).
    assert_eq!(bytes.windows(5).filter(|w| w == b"local").count(), 2);
    let questions = vec![Question { name: name("taaj.local"), kind: TYPE_ANY, unicast: true }, q("_ssh._tcp.local", TYPE_PTR)];
    let parsed = wire::parse(&query(&questions, &records[..1])).unwrap();
    assert_eq!((parsed.is_response(), parsed.answers.len(), parsed.questions), (false, 1, questions));
}

#[test]
fn pointers_may_only_point_back() {
    // A question whose name is a pointer to itself, then one forward.
    for target in [12u8, 14] {
        let mut bytes = header(1, 0);
        bytes.extend_from_slice(&[0xC0, target, 0, 1, 0, 1, 0, 0]);
        assert_eq!(wire::parse(&bytes), Err(Error::BadName), "pointer to {target}");
    }
    // A loop of two pointers: refused at its forward step.
    let mut bytes = header(2, 0);
    bytes.extend_from_slice(&[0xC0, 18, 0, 1, 0, 1]); // 12: -> 18 (forward)
    bytes.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]); // 18: -> 12
    assert_eq!(wire::parse(&bytes), Err(Error::BadName));
    // Back to a real label: fine.
    let mut bytes = header(2, 0);
    bytes.extend_from_slice(&[4, b't', b'a', b'a', b'j', 0, 0, 1, 0, 1]);
    bytes.extend_from_slice(&[0xC0, 12, 0, 28, 0, 1]);
    let message = wire::parse(&bytes).unwrap();
    assert_eq!(message.questions[1].name, name("taaj"));
    // A chain of pointers, each back: 64 jumps are followed, 65 are not.
    let mut bytes = header(0, 0);
    bytes.extend_from_slice(&[1, b'x', 0]);
    let mut last = 12u16;
    for _ in 0..70 {
        let here = bytes.len() as u16;
        bytes.extend_from_slice(&(0xC000 | last).to_be_bytes());
        last = here;
    }
    assert_eq!(wire::name_at(&bytes, 15 + 2 * 63).map(|(n, _)| n), Ok(name("x")));
    assert_eq!(wire::name_at(&bytes, 15 + 2 * 64).map(|_| ()), Err(Error::BadName));
}

#[test]
fn every_length_and_count_is_checked() {
    assert_eq!(wire::parse(&[0; 11]), Err(Error::Short));
    // Counts the bytes cannot hold, and counts past the limits.
    assert_eq!(wire::parse(&header(3, 0)), Err(Error::Short));
    assert_eq!(wire::parse(&header(65, 0)), Err(Error::TooMany));
    assert_eq!(wire::parse(&header(0, 129)), Err(Error::TooMany));
    // A label running past the end; reserved label types 01 and 10.
    for bad in [[9u8, b'a', 0, 0, 1, 0, 1], [0x40, 1, 0, 0, 1, 0, 1], [0x80, 1, 0, 0, 1, 0, 1]] {
        let mut bytes = header(1, 0);
        bytes.extend_from_slice(&bad);
        assert!(wire::parse(&bytes).is_err(), "{bad:?}");
    }
    // A name of 128 labels.
    let mut bytes = header(1, 0);
    for _ in 0..128 {
        bytes.extend_from_slice(&[1, b'a']);
    }
    bytes.extend_from_slice(&[0, 0, 1, 0, 1]);
    assert_eq!(wire::parse(&bytes), Err(Error::BadName));
    // Past 255 bytes in long labels.
    let mut bytes = header(1, 0);
    for _ in 0..5 {
        bytes.push(63);
        bytes.extend_from_slice(&[b'b'; 63]);
    }
    bytes.extend_from_slice(&[0, 0, 1, 0, 1]);
    assert_eq!(wire::parse(&bytes), Err(Error::BadName));
    // Bytes after the last record.
    let mut bytes = response(&[a("x.local", [10, 0, 0, 1], 1, false)]);
    bytes.push(0);
    assert_eq!(wire::parse(&bytes), Err(Error::Trailing));
}

/// A response of one record with the given type and data bytes.
fn raw_record(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = header(0, 1);
    bytes.extend_from_slice(&[1, b'x', 0]);
    bytes.extend_from_slice(&kind.to_be_bytes());
    bytes.extend_from_slice(&[0, 1, 0, 0, 0, 120]);
    bytes.extend_from_slice(&(data.len() as u16).to_be_bytes());
    bytes.extend_from_slice(data);
    bytes
}

#[test]
fn record_data_must_fill_its_length() {
    assert!(wire::parse(&raw_record(TYPE_A, &[1, 2, 3, 4])).is_ok());
    assert_eq!(wire::parse(&raw_record(TYPE_A, &[1, 2, 3, 4, 5])), Err(Error::BadData));
    assert!(wire::parse(&raw_record(TYPE_A, &[1, 2, 3])).is_err());
    assert!(wire::parse(&raw_record(TYPE_AAAA, &[0; 15])).is_err());
    // A PTR whose name runs past its data, or stops short of its end.
    assert!(wire::parse(&raw_record(TYPE_PTR, &[1, b'y'])).is_err());
    assert_eq!(wire::parse(&raw_record(TYPE_PTR, &[1, b'y', 0, 0])), Err(Error::BadData));
    // SRV: too short to hold a name.
    assert_eq!(wire::parse(&raw_record(TYPE_SRV, &[0, 0, 0, 0, 2, 0])), Err(Error::BadData));
    // TXT: empty is one empty string (RFC 6763 §6.1); a string past the end.
    let empty = wire::parse(&raw_record(TYPE_TXT, &[])).unwrap();
    assert_eq!(empty.answers[0].data, Data::Txt(vec![Vec::new()]));
    assert_eq!(wire::parse(&raw_record(TYPE_TXT, &[3, b'a', b'b'])), Err(Error::BadData));
    let two = wire::parse(&raw_record(TYPE_TXT, &[1, b'a', 0])).unwrap();
    assert_eq!(two.answers[0].data, Data::Txt(vec![b"a".to_vec(), Vec::new()]));
    // NSEC: windows in order, lengths 1-32, the last byte not zero.
    let good = [1, b'x', 0, 0, 1, 0x40];
    assert_eq!(wire::parse(&raw_record(TYPE_NSEC, &good)).unwrap().answers[0].data, Data::Nsec { next: name("x"), types: vec![TYPE_A] });
    for bad in [&[1, b'x', 0, 0, 0][..], &[1, b'x', 0, 0, 33][..], &[1, b'x', 0, 0, 1, 0][..], &[1, b'x', 0, 1, 1, 1, 0, 1, 1][..], &[1, b'x', 0, 0, 2, 1][..], &[1, b'x', 0, 7][..]] {
        assert!(wire::parse(&raw_record(TYPE_NSEC, bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn records_of_no_use_are_skipped_not_the_message() {
    // Another class; an unknown type's data past OPAQUE_MAX; a name with
    // a control character: each left out, the record after them kept.
    let mut bytes = header(1, 4);
    bytes.extend_from_slice(&[1, b'x', 0, 0, 1, 0, 3]); // a question of class CH
    bytes.extend_from_slice(&[1, b'x', 0, 0, 1, 0, 3, 0, 0, 0, 1, 0, 4, 1, 2, 3, 4]);
    bytes.extend_from_slice(&[1, b'x', 0, 0, 99, 0, 1, 0, 0, 0, 1, 0x04, 0x01]);
    bytes.extend_from_slice(&[0u8; 1025]);
    bytes.extend_from_slice(&[2, b'\n', b'x', 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 1, 2, 3, 4]);
    bytes.extend_from_slice(&[1, b'y', 0, 0, 1, 0x80, 1, 0, 0, 0, 1, 0, 4, 9, 9, 9, 9]);
    let message = wire::parse(&bytes).unwrap();
    assert!(message.questions.is_empty());
    assert_eq!(message.answers, vec![a("y", [9, 9, 9, 9], 1, true)]);
    // A PTR to a name with a control character: skipped too.
    let mut ptr = header(0, 1);
    ptr.extend_from_slice(&[1, b'x', 0, 0, 12, 0, 1, 0, 0, 0, 1, 0, 3, 1, 0x7F, 0]);
    assert!(wire::parse(&ptr).unwrap().answers.is_empty());
    // ... and a skipped record's lengths are still checked.
    let mut short = header(0, 1);
    short.extend_from_slice(&[1, b'x', 0, 0, 1, 0, 3, 0, 0, 0, 1, 0, 9, 1]);
    assert_eq!(wire::parse(&short), Err(Error::Short));
}

#[test]
fn the_writer_keeps_to_its_limit_and_flags() {
    let mut writer = Writer::new(7, 0, 40);
    assert!(writer.is_empty());
    assert!(writer.question(&q("taaj.local", TYPE_A)));
    // A record that would pass 40 bytes goes in whole or not at all.
    assert!(!writer.record(1, &a("another-name.local", [1, 2, 3, 4], 1, false)));
    assert_eq!(writer.answers(), 0);
    let bytes = writer.finish();
    assert!(bytes.len() <= 40);
    let message = wire::parse(&bytes).unwrap();
    assert_eq!((message.id, message.questions.len(), message.answers.len()), (7, 1, 0));
    let mut odd = bytes.clone();
    odd[2] |= 0x08; // opcode 1
    assert!(!wire::parse(&odd).unwrap().is_standard());
}

// ----- the cache -------------------------------------------------------------

#[test]
fn the_cache_keeps_ttls_goodbyes_and_flushes() {
    let mut cache = Cache::default();
    let x = name("x.local");
    cache.insert(0, &a("x.local", [10, 0, 0, 1], 120, false), 0, 0);
    assert_eq!(cache.find(&x, TYPE_A, 119_999).count(), 1);
    cache.expire(120_000);
    assert!(cache.is_empty());
    // A TTL past 75 minutes is cut.
    cache.insert(0, &a("x.local", [10, 0, 0, 1], 86_400, false), 0, 0);
    assert_eq!(cache.entries()[0].record.ttl, TTL_MAX);
    // A goodbye: one more second.
    cache.insert(0, &a("x.local", [10, 0, 0, 1], 0, false), 5000, 0);
    assert_eq!(cache.entries()[0].expires, 6000);
    assert!(cache.entries()[0].refresh_due().is_none());
    // A goodbye for what is not kept adds nothing.
    cache.insert(0, &a("y.local", [10, 0, 0, 1], 0, false), 5000, 0);
    assert_eq!(cache.len(), 1);
    // Cache flush: older records of the name and type end a second later;
    // those that came in the last second stay, other interfaces' too.
    let mut cache = Cache::default();
    cache.insert(0, &a("x.local", [10, 0, 0, 1], 120, false), 0, 0);
    cache.insert(0, &a("x.local", [10, 0, 0, 2], 120, false), 9_500, 0);
    cache.insert(1, &a("x.local", [10, 0, 0, 3], 120, false), 0, 0);
    cache.insert(0, &a("x.local", [10, 0, 0, 4], 120, true), 10_000, 0);
    let ends: Vec<u64> = cache.entries().iter().map(|e| e.expires).collect();
    assert_eq!(ends, vec![11_000, 129_500, 120_000, 130_000]);
    assert!(cache.has(&x, TYPE_A, &Data::A([10, 0, 0, 4]), 10_000));
    // The same record again renews it.
    cache.insert(0, &a("x.local", [10, 0, 0, 4], 60, true), 20_000, 0);
    assert_eq!(cache.entries().iter().filter(|e| e.on == 0 && e.record.data == Data::A([10, 0, 0, 4])).map(|e| e.expires).next(), Some(80_000));
    assert_eq!(cache.next_end(), Some(11_000));
}

#[test]
fn refreshes_fall_at_80_85_90_and_95_per_cent() {
    let mut cache = Cache::default();
    cache.insert(0, &a("x.local", [10, 0, 0, 1], 100, false), 1000, 10);
    let entry = &mut cache.entries_mut()[0];
    let mut due = Vec::new();
    while let Some(at) = entry.refresh_due() {
        due.push(at);
        entry.refreshed += 1;
    }
    assert_eq!(due, vec![1000 + 81_000, 1000 + 86_000, 1000 + 91_000, 1000 + 96_000]);
    assert_eq!(entry.ttl_left(51_000), 50);
}

#[test]
fn the_cache_has_its_bounds() {
    // Per name: the 65th of one name replaces the one ending soonest.
    let mut cache = Cache::default();
    for n in 0..PER_NAME_MAX as u32 {
        cache.insert(0, &a("x.local", [10, 0, (n >> 8) as u8, n as u8], 100 + n, false), 0, 0);
    }
    cache.insert(0, &a("x.local", [10, 1, 0, 0], 4000, false), 0, 0);
    assert_eq!(cache.len(), PER_NAME_MAX);
    assert!(!cache.has(&name("x.local"), TYPE_A, &Data::A([10, 0, 0, 0]), 0));
    // One ending sooner than all kept is the one not kept.
    cache.insert(0, &a("x.local", [10, 2, 0, 0], 1, false), 0, 0);
    assert!(!cache.has(&name("x.local"), TYPE_A, &Data::A([10, 2, 0, 0]), 0));
    assert_eq!(cache.evicted, 2);
    // In all.
    let mut cache = Cache::default();
    for n in 0..RECORDS_MAX + 10 {
        cache.insert(0, &a(&alloc::format!("h{n}.local"), [10, 0, 0, 1], 100 + n as u32, false), 0, 0);
    }
    assert_eq!(cache.len(), RECORDS_MAX);
    // In bytes: TXTs of 1000 bytes fill 256 KiB before 512 records.
    let mut cache = Cache::default();
    for n in 0..400u32 {
        let txt = Record { name: name(&alloc::format!("t{n}.local")), kind: TYPE_TXT, flush: false, ttl: 100 + n, data: Data::Txt(vec![vec![b'a'; 250]; 4]) };
        cache.insert(0, &txt, 0, 0);
    }
    let bytes: usize = cache.entries().iter().map(|e| e.record.name.wire_len() + e.record.data.canonical().len()).sum();
    assert!(bytes <= BYTES_MAX && cache.len() < 400 && cache.len() > 200, "{bytes} {}", cache.len());
    // A short-lived one when full of longer ones is not kept.
    let before = cache.len();
    cache.insert(0, &Record { name: name("short.local"), kind: TYPE_TXT, flush: false, ttl: 1, data: Data::Txt(vec![vec![b'a'; 250]; 4]) }, 0, 0);
    assert_eq!(cache.len(), before);
}

// ----- the engine: helpers -------------------------------------------------------

const US4: [u8; 4] = [10, 0, 2, 15];
const US6: [u8; 16] = [0xFE, 0x80, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xFF, 0xFE, 0x12, 0x34, 0x56];
const PEER: [u8; 4] = [10, 0, 2, 2];

fn engine() -> Engine {
    let mut engine = Engine::new(42);
    engine.set_interfaces(vec![Interface { index: 0, v4: Some((US4, 24)), v6: Some(US6) }], 0);
    engine
}

/// A response from the peer, to the group, with TTL 255.
fn hear(engine: &mut Engine, records: &[Record], now: u64) -> Vec<Packet> {
    engine.receive(0, mapped(PEER), PORT, true, 255, &response(records), now)
}

fn parse(packet: &Packet) -> Message {
    wire::parse(&packet.bytes).unwrap()
}

/// Everything `poll` sends from `from` to `to`, a millisecond at a time.
fn run(engine: &mut Engine, from: u64, to: u64) -> Vec<(u64, Packet)> {
    let mut out = Vec::new();
    for now in from..to {
        out.extend(engine.poll(now).into_iter().map(|p| (now, p)));
    }
    out
}

/// The host announced: the time after its last announcement.
fn announced(engine: &mut Engine) -> u64 {
    engine.set_host(Some("taaj"), 0);
    let sent = run(engine, 0, 4000);
    assert!(engine.host_name().is_some_and(|(_, owned)| owned));
    sent.last().map_or(0, |(at, _)| *at) + 1
}

// ----- the querier -----------------------------------------------------------

#[test]
fn a_resolve_asks_three_times_at_most_and_takes_the_answer() {
    let mut engine = engine();
    let peer = name("linuxpeer.local");
    let id = engine.ask(Ask::Addresses(peer.clone(), Family::V4), 0).unwrap();
    let sent = run(&mut engine, 0, 5000);
    // Each query to both groups; at 0, 1 s and 3 s.
    let times: Vec<u64> = sent.iter().filter(|(_, p)| p.dest == Dest::Group4).map(|(at, _)| *at).collect();
    assert_eq!(times, vec![0, 1000, 3000]);
    assert!(sent.iter().any(|(_, p)| p.dest == Dest::Group6));
    let first = parse(&sent[0].1);
    assert_eq!(first.questions, vec![q("linuxpeer.local", TYPE_A)]);
    assert!(!first.is_response());
    hear(&mut engine, &[a("linuxpeer.local", PEER, 120, true)], 5000);
    assert_eq!(engine.addresses(&peer, Family::V4, 5000), vec![mapped(PEER)]);
    assert!(engine.addresses(&peer, Family::V6, 5000).is_empty());
    engine.forget(id, 5000);
    // A one-shot whose answer is known asks nothing.
    engine.ask(Ask::Addresses(peer.clone(), Family::V4), 6000).unwrap();
    assert!(engine.poll(6000).is_empty());
    // Not `.local`: not asked.
    assert!(engine.ask(Ask::Addresses(name("example.com"), Family::Both), 0).is_none());
}

#[test]
fn what_comes_from_beyond_the_link_is_dropped() {
    let mut engine = engine();
    let peer = name("linuxpeer.local");
    engine.ask(Ask::Addresses(peer.clone(), Family::Both), 0).unwrap();
    let answer = response(&[a("linuxpeer.local", PEER, 120, true)]);
    engine.receive(0, mapped(PEER), PORT, true, 64, &answer, 10);
    assert_eq!(engine.counters.not_255, 1);
    engine.receive(0, mapped([192, 168, 9, 9]), PORT, false, 255, &answer, 10);
    assert_eq!(engine.counters.not_local, 1);
    engine.receive(0, mapped(PEER), 40000, true, 1, &answer, 10);
    assert_eq!(engine.counters.refused, 1);
    engine.receive(7, mapped(PEER), PORT, true, 255, &answer, 10);
    assert_eq!(engine.counters.not_local, 2);
    engine.receive(0, mapped(PEER), PORT, true, 255, &[1, 2, 3], 10);
    assert_eq!(engine.counters.malformed, 1);
    let mut odd = answer.clone();
    odd[3] |= 3; // rcode 3
    engine.receive(0, mapped(PEER), PORT, true, 255, &odd, 10);
    assert_eq!(engine.counters.refused, 2);
    assert!(engine.addresses(&peer, Family::Both, 10).is_empty());
    // To us alone from the link: taken.
    engine.receive(0, mapped(PEER), PORT, false, 255, &answer, 10);
    assert_eq!(engine.addresses(&peer, Family::Both, 10), vec![mapped(PEER)]);
}

#[test]
fn only_wanted_records_and_real_addresses_are_kept() {
    let mut engine = engine();
    hear(&mut engine, &[a("stranger.local", PEER, 120, true)], 0);
    assert!(engine.cache.is_empty());
    assert_eq!(engine.counters.not_kept, 1);
    let id = engine.ask(Ask::Addresses(name("evil.local"), Family::Both), 0).unwrap();
    let loopback6 = Record { name: name("evil.local"), kind: TYPE_AAAA, flush: true, ttl: 120, data: Data::Aaaa([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]) };
    let multicast6 = Record { data: Data::Aaaa(GROUP6), ..loopback6.clone() };
    let ours6 = Record { data: Data::Aaaa(US6), ..loopback6.clone() };
    let mapped6 = Record { data: Data::Aaaa(mapped(PEER)), ..loopback6.clone() };
    hear(&mut engine, &[a("evil.local", [127, 0, 0, 1], 120, true), a("evil.local", [0, 0, 0, 0], 120, true), a("evil.local", [224, 0, 0, 251], 120, true), a("evil.local", [255, 255, 255, 255], 120, true), a("evil.local", US4, 120, true), loopback6, multicast6, ours6, mapped6], 0);
    assert!(engine.cache.is_empty());
    // Closed, its names are wanted a minute longer.
    engine.forget(id, 0);
    hear(&mut engine, &[a("evil.local", [10, 0, 2, 66], 120, true)], 59_000);
    assert_eq!(engine.cache.len(), 1);
    hear(&mut engine, &[a("evil.local", [10, 0, 2, 67], 120, true)], 61_000);
    assert_eq!(engine.cache.len(), 1);
}

#[test]
fn a_browse_asks_on_with_known_answers() {
    let mut engine = engine();
    let kind = name("_ipp._tcp.local");
    let id = engine.ask(Ask::Browse(kind.clone()), 0).unwrap();
    let sent: Vec<u64> = run(&mut engine, 0, 20_000).into_iter().filter(|(_, p)| p.dest == Dest::Group4).map(|(at, _)| at).collect();
    // First after 20-120 ms, then intervals of 1, 2, 4, 8 s.
    assert!((20..=120).contains(&sent[0]), "{sent:?}");
    let gaps: Vec<u64> = sent.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(gaps, vec![1000, 2000, 4000, 8000]);
    let instance = Name::instance("Office", &kind).unwrap();
    let records = [
        Record { name: kind.clone(), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(instance.clone()) },
        Record { name: instance.clone(), kind: TYPE_SRV, flush: true, ttl: 120, data: Data::Srv { priority: 0, weight: 0, port: 8631, target: name("linuxpeer.local") } },
        Record { name: instance.clone(), kind: TYPE_TXT, flush: true, ttl: 4500, data: Data::Txt(vec![b"rp=ipp/print".to_vec()]) },
        a("linuxpeer.local", PEER, 120, true),
    ];
    hear(&mut engine, &records, 20_000);
    assert_eq!(engine.instances(&kind, 20_000), vec![instance.clone()]);
    let found = engine.service(&instance, 20_000).unwrap();
    assert_eq!((found.port, found.host.clone(), found.txt.clone(), found.addresses.clone()), (8631, name("linuxpeer.local"), vec![b"rp=ipp/print".to_vec()], vec![mapped(PEER)]));
    // The next query lists the PTR as known, with its TTL left.
    let next = run(&mut engine, 20_000, 40_000).into_iter().find(|(_, p)| p.dest == Dest::Group4).unwrap();
    let message = parse(&next.1);
    assert_eq!(message.answers.len(), 1);
    assert_eq!(message.answers[0].data, Data::Ptr(instance.clone()));
    assert!(message.answers[0].ttl < 4500 && message.answers[0].ttl > 4400);
    // A goodbye: the instance is gone at once for browsing.
    hear(&mut engine, &[Record { ttl: 0, ..records[0].clone() }], 40_000);
    assert!(engine.instances(&kind, 40_000).is_empty());
    engine.forget(id, 40_000);
}

#[test]
fn another_queriers_question_is_not_asked_again() {
    let mut engine = engine();
    engine.ask(Ask::Browse(name("_ssh._tcp.local")), 0).unwrap();
    let theirs = query(&[q("_ssh._tcp.local", TYPE_PTR)], &[]);
    engine.receive(0, mapped(PEER), PORT, true, 255, &theirs, 10);
    assert!(run(&mut engine, 10, 900).is_empty(), "§7.3: ours waits");
    assert!(!run(&mut engine, 900, 2500).is_empty());
}

#[test]
fn a_lookup_asks_srv_and_txt_then_the_host() {
    let mut engine = engine();
    let kind = name("_ipp._tcp.local");
    let instance = Name::instance("Office", &kind).unwrap();
    engine.ask(Ask::Service(instance.clone()), 0).unwrap();
    let first = parse(&engine.poll(0)[0]);
    let kinds: Vec<u16> = first.questions.iter().map(|q| q.kind).collect();
    assert_eq!(kinds, vec![TYPE_SRV, TYPE_TXT]);
    hear(&mut engine, &[Record { name: instance.clone(), kind: TYPE_SRV, flush: true, ttl: 120, data: Data::Srv { priority: 0, weight: 0, port: 631, target: name("printer.local") } }], 100);
    let next = run(&mut engine, 100, 1100).into_iter().find(|(_, p)| p.dest == Dest::Group4).unwrap();
    let kinds: Vec<u16> = parse(&next.1).questions.iter().map(|q| q.kind).collect();
    assert_eq!(kinds, vec![TYPE_SRV, TYPE_TXT, TYPE_A, TYPE_AAAA]);
    // The host's address is kept: an SRV we want names it.
    hear(&mut engine, &[a("printer.local", [10, 0, 2, 9], 120, true)], 1200);
    assert_eq!(engine.service(&instance, 1200).unwrap().addresses, vec![mapped([10, 0, 2, 9])]);
}

#[test]
fn refreshes_are_asked_for_what_is_waited_on() {
    let mut engine = engine();
    let peer = name("linuxpeer.local");
    engine.ask(Ask::Addresses(peer.clone(), Family::V4), 0).unwrap();
    run(&mut engine, 0, 1);
    hear(&mut engine, &[a("linuxpeer.local", PEER, 10, true)], 1);
    // TTL 10 s: questions near 8, 8.5, 9, 9.5 s (each at most once a second).
    let sent: Vec<u64> = run(&mut engine, 2, 10_500).into_iter().filter(|(_, p)| p.dest == Dest::Group4).map(|(at, _)| at).collect();
    assert!(sent.len() >= 2 && sent.iter().all(|&at| (8000..10_000).contains(&at)), "{sent:?}");
    assert!(engine.addresses(&peer, Family::V4, 10_500).is_empty());
}

// ----- the responder ---------------------------------------------------------

#[test]
fn the_host_probes_three_times_then_announces_twice() {
    let mut engine = engine();
    assert!(!engine.announcing());
    engine.set_host(Some("taaj"), 0);
    assert_eq!(engine.host_name(), Some((name("taaj.local"), false)));
    let sent = run(&mut engine, 0, 4000);
    let v4: Vec<(u64, Message)> = sent.iter().filter(|(_, p)| p.dest == Dest::Group4).map(|(at, p)| (*at, parse(p))).collect();
    assert_eq!(v4.len(), 5, "three probes, two announcements");
    let (first, _) = v4[0];
    assert!(first < 250);
    for (n, (at, probe)) in v4[..3].iter().enumerate() {
        assert_eq!(*at, first + 250 * n as u64);
        assert!(!probe.is_response());
        assert!(probe.questions.iter().all(|q| q.kind == TYPE_ANY && q.unicast));
        assert!(probe.questions.iter().any(|q| q.name == name("taaj.local")));
        assert!(probe.authorities.iter().any(|r| r.data == Data::A(US4)));
        assert!(probe.authorities.iter().any(|r| r.data == Data::Aaaa(US6)));
    }
    let (announce, message) = &v4[3];
    assert_eq!(*announce, first + 750);
    assert_eq!(v4[4].0, first + 1750);
    assert!(message.is_response() && message.answers.iter().all(|r| r.flush && r.ttl == engine::TTL_HOST));
    let reverse = reverse_name(&mapped(US4)).unwrap();
    assert_eq!(alloc::format!("{reverse}"), "15.2.0.10.in-addr.arpa");
    assert!(message.answers.iter().any(|r| r.name == reverse && r.data == Data::Ptr(name("taaj.local"))));
    assert!(sent.iter().any(|(_, p)| p.dest == Dest::Group6));
    assert_eq!(engine.host_name(), Some((name("taaj.local"), true)));
    assert_eq!(engine.addresses(&name("taaj.local"), Family::Both, 4000), vec![mapped(US4), US6]);
}

#[test]
fn a_name_taken_while_probing_is_renamed() {
    let mut engine = engine();
    engine.set_host(Some("taaj"), 0);
    assert!(!run(&mut engine, 0, 300).is_empty());
    hear(&mut engine, &[a("taaj.local", [10, 0, 2, 99], 120, true)], 300);
    assert_eq!(engine.counters.conflicts, 1);
    assert_eq!(engine.host_name(), Some((name("taaj-2.local"), false)));
    run(&mut engine, 300, 5000);
    assert_eq!(engine.host_name(), Some((name("taaj-2.local"), true)));
}

#[test]
fn a_simultaneous_probe_is_tie_broken() {
    // RFC 6762 §8.2's example: 169.254.200.50 wins over 169.254.99.200.
    let lower = [a("MyPrinter.local", [169, 254, 99, 200], 120, true)];
    let higher = [a("MyPrinter.local", [169, 254, 200, 50], 120, true)];
    assert_eq!(tiebreak(&lower, &higher), core::cmp::Ordering::Less);
    assert_eq!(tiebreak(&higher, &lower), core::cmp::Ordering::Greater);
    assert_eq!(tiebreak(&higher, &higher), core::cmp::Ordering::Equal);
    assert_eq!(tiebreak(&higher[..0], &higher), core::cmp::Ordering::Less);
    // TXT (16) sorts before SRV (33) whatever their data.
    let txt = Record { name: name("x.local"), kind: TYPE_TXT, flush: true, ttl: 1, data: Data::Txt(vec![vec![0xFF]]) };
    assert_eq!(tiebreak(&[txt], &[Record { kind: TYPE_SRV, ..a("x.local", [0, 0, 0, 0], 1, true) }]), core::cmp::Ordering::Less);

    for (theirs, we_wait) in [([10, 0, 2, 200], true), ([10, 0, 2, 1], false)] {
        let mut engine = engine();
        engine.set_host(Some("taaj"), 0);
        let first = run(&mut engine, 0, 300);
        let at = first.last().unwrap().0 + 1;
        let mut writer = Writer::new(0, 0, PACKET_MAX);
        writer.question(&Question { name: name("taaj.local"), kind: TYPE_ANY, unicast: true });
        writer.record(2, &a("taaj.local", theirs, 120, true));
        writer.record(2, &Record { name: name("taaj.local"), kind: TYPE_AAAA, flush: true, ttl: 120, data: Data::Aaaa(US6) });
        engine.receive(0, mapped(PEER), PORT, true, 255, &writer.finish(), at);
        // The loser sends nothing for a second, then probes again.
        let next = run(&mut engine, at, at + 900);
        assert_eq!(next.is_empty(), we_wait, "{theirs:?}");
        assert_eq!(engine.host_name().unwrap().0, name("taaj.local"));
    }
}

#[test]
fn fifteen_conflicts_in_ten_seconds_slow_probing_down() {
    let mut engine = engine();
    engine.set_host(Some("taaj"), 0);
    let mut now = 0;
    for _ in 0..15 {
        let probe = loop {
            let sent = engine.poll(now);
            now += 1;
            if let Some(p) = sent.into_iter().find(|p| p.dest == Dest::Group4) {
                break parse(&p);
            }
        };
        let probed = probe.questions.iter().find(|q| q.name.labels().len() == 2).unwrap().name.clone();
        hear(&mut engine, &[Record { name: probed, kind: TYPE_A, flush: true, ttl: 120, data: Data::A([10, 0, 2, 99]) }], now);
    }
    assert_eq!(engine.counters.conflicts, 15);
    assert!(run(&mut engine, now, now + 4900).is_empty(), "five seconds before the next probe");
    assert!(!run(&mut engine, now + 4900, now + 5100).is_empty());
}

#[test]
fn queries_are_answered_as_the_rfc_says() {
    let mut engine = engine();
    let now = announced(&mut engine);
    let question = query(&[q("taaj.local", TYPE_A)], &[]);
    let answer = engine.receive(0, mapped(PEER), PORT, true, 255, &question, now + 2000);
    assert_eq!(answer.len(), 2, "both groups");
    let message = parse(&answer[0]);
    assert_eq!(message.answers, vec![a("taaj.local", US4, 120, true)]);
    assert_eq!(engine.counters.answered, 1);
    // Again within a second: not multicast again (§6).
    assert!(engine.receive(0, mapped(PEER), PORT, true, 255, &question, now + 2500).is_empty());
    // A known answer with at least half our TTL: not answered (§7.1) ...
    let known = query(&[q("taaj.local", TYPE_A)], &[a("taaj.local", US4, 100, true)]);
    assert!(engine.receive(0, mapped(PEER), PORT, true, 255, &known, now + 5000).is_empty());
    // ... with less than half: answered.
    let stale = query(&[q("taaj.local", TYPE_A)], &[a("taaj.local", US4, 50, true)]);
    assert_eq!(engine.receive(0, mapped(PEER), PORT, true, 255, &stale, now + 5000).len(), 2);
    // QU, the record multicast just now: by unicast to the asker.
    let qu = query(&[Question { name: name("taaj.local"), kind: TYPE_A, unicast: true }], &[]);
    let unicast = engine.receive(0, mapped(PEER), PORT, true, 255, &qu, now + 5100);
    assert_eq!(unicast.len(), 1);
    assert_eq!(unicast[0].dest, Dest::To(mapped(PEER), PORT));
    // QU from off the link: multicast (§11), once its second has passed.
    let off = engine.receive(0, mapped([192, 168, 1, 1]), PORT, true, 255, &qu, now + 6200);
    assert!(!off.is_empty() && off.iter().all(|p| matches!(p.dest, Dest::Group4 | Dest::Group6)));
    assert!(engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[q("other.local", TYPE_A)], &[]), now + 9000).is_empty());
}

#[test]
fn a_missing_type_of_our_name_gets_an_nsec() {
    let mut engine = Engine::new(1);
    engine.set_interfaces(vec![Interface { index: 0, v4: Some((US4, 24)), v6: None }], 0);
    let now = announced(&mut engine);
    let out = engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[q("taaj.local", TYPE_AAAA)], &[]), now);
    let message = parse(&out[0]);
    assert_eq!(message.answers.len(), 1);
    assert_eq!(message.answers[0].data, Data::Nsec { next: name("taaj.local"), types: vec![TYPE_A, TYPE_NSEC] });
    assert!(out.iter().all(|p| p.dest == Dest::Group4), "no IPv6 on this interface");
}

#[test]
fn a_legacy_query_is_answered_by_unicast_only_through_the_group() {
    let mut engine = engine();
    let now = announced(&mut engine);
    let mut writer = Writer::new(0x1234, 0, PACKET_MAX);
    writer.question(&q("taaj.local", TYPE_A));
    let bytes = writer.finish();
    let out = engine.receive(0, mapped(PEER), 40000, true, 64, &bytes, now);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].dest, Dest::To(mapped(PEER), 40000));
    let message = parse(&out[0]);
    assert_eq!((message.id, message.questions.len()), (0x1234, 1));
    assert_eq!(message.answers, vec![a("taaj.local", US4, engine::TTL_LEGACY, false)]);
    // Sent to us alone: it could come from anywhere - dropped.
    assert!(engine.receive(0, mapped(PEER), 40000, false, 64, &bytes, now).is_empty());
    assert_eq!(engine.counters.not_local, 1);
}

#[test]
fn a_conflict_once_announced_probes_again() {
    let mut engine = engine();
    let now = announced(&mut engine);
    hear(&mut engine, &[a("taaj.local", [10, 0, 2, 77], 120, true)], now);
    assert_eq!(engine.host_name(), Some((name("taaj.local"), false)));
    // Our own record echoed: no conflict.
    let mut engine2 = self::engine();
    let now = announced(&mut engine2);
    hear(&mut engine2, &[a("taaj.local", US4, 120, true)], now);
    assert_eq!(engine2.host_name(), Some((name("taaj.local"), true)));
    assert_eq!(engine2.counters.conflicts, 0);
}

/// A query heard, and what it brings in the next 200 ms.
fn run_after(engine: &mut Engine, bytes: &[u8], now: u64) -> Vec<Message> {
    let mut out: Vec<Message> = engine.receive(0, mapped(PEER), PORT, true, 255, bytes, now).iter().map(parse).collect();
    out.extend(run(engine, now, now + 200).iter().map(|(_, p)| parse(p)));
    out
}

#[test]
fn a_published_service_is_announced_and_answered_with_its_additionals() {
    let mut engine = engine();
    let kind = name("_taajtest._tcp.local");
    let now = announced(&mut engine);
    let id = engine.publish("TheTaaJ test", &kind, 7777, vec![b"k=v".to_vec()], now).unwrap();
    assert_eq!(engine.service_name(id), Some((alloc::string::String::from("TheTaaJ test"), false)));
    let sent = run(&mut engine, now, now + 5000);
    assert!(sent.iter().any(|(_, p)| parse(p).answers.iter().any(|r| r.kind == TYPE_SRV)));
    let now = now + 5000;
    assert!(engine.service_name(id).unwrap().1);
    let instance = Name::instance("TheTaaJ test", &kind).unwrap();
    assert_eq!(engine.instances(&kind, now), vec![instance.clone()]);
    assert_eq!(engine.service(&instance, now).unwrap().port, 7777);
    // A browse from the peer: a shared answer, after 20-120 ms.
    let out = engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[q("_taajtest._tcp.local", TYPE_PTR)], &[]), now);
    assert!(out.is_empty());
    let later = run(&mut engine, now, now + 200);
    let (at, packet) = &later[0];
    assert!((now + 20..=now + 120).contains(at));
    let message = parse(packet);
    assert_eq!(message.answers.len(), 1);
    let extra: Vec<u16> = message.additionals.iter().map(|r| r.kind).collect();
    assert!(extra.contains(&TYPE_SRV) && extra.contains(&TYPE_TXT) && extra.contains(&TYPE_A), "{extra:?}");
    // DNS-SD's meta-query (RFC 6763 §9).
    let out = run_after(&mut engine, &query(&[q("_services._dns-sd._udp.local", TYPE_PTR)], &[]), now + 2000);
    assert!(out.iter().any(|m| m.answers.iter().any(|r| r.data == Data::Ptr(kind.clone()))));
    // An instance name asked for a type it lacks: an NSEC naming TXT and SRV.
    let out = engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[Question { name: instance.clone(), kind: TYPE_A, unicast: false }], &[]), now + 2500);
    assert!(out.iter().map(parse).any(|m| m.answers.iter().any(|r| matches!(&r.data, Data::Nsec { types, .. } if types.contains(&TYPE_SRV) && types.contains(&TYPE_TXT)))));
    // Another answers the same shared record first: ours is not sent (§7.4).
    engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[q("_taajtest._tcp.local", TYPE_PTR)], &[]), now + 4000);
    let ptr = Record { name: kind.clone(), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(instance.clone()) };
    hear(&mut engine, &[ptr], now + 4010);
    assert!(run(&mut engine, now + 4010, now + 4200).is_empty());
    // Withdrawn: a goodbye.
    let bye = engine.unpublish(id, now + 5000);
    assert!(!bye.is_empty() && bye.iter().map(parse).all(|m| m.answers.iter().all(|r| r.ttl == 0)));
    assert!(engine.instances(&kind, now + 5000).is_empty());
}

#[test]
fn a_service_name_taken_becomes_name_2() {
    let mut engine = engine();
    let kind = name("_ipp._tcp.local");
    let now = announced(&mut engine);
    let id = engine.publish("Office", &kind, 631, Vec::new(), now).unwrap();
    assert!(!run(&mut engine, now, now + 300).is_empty());
    let instance = Name::instance("Office", &kind).unwrap();
    hear(&mut engine, &[Record { name: instance, kind: TYPE_TXT, flush: true, ttl: 4500, data: Data::Txt(vec![b"x".to_vec()]) }], now + 300);
    run(&mut engine, now + 300, now + 5000);
    assert_eq!(engine.service_name(id), Some((alloc::string::String::from("Office (2)"), true)));
    assert_eq!(engine::instance_label("Office", 0), "Office");
}

#[test]
fn turning_announcing_off_says_goodbye() {
    let mut engine = engine();
    let now = announced(&mut engine);
    let bye = engine.set_host(None, now);
    assert!(!bye.is_empty() && bye.iter().map(parse).all(|m| m.answers.iter().all(|r| r.ttl == 0)));
    assert!(!engine.announcing() && engine.host_name().is_none());
    assert!(engine.receive(0, mapped(PEER), PORT, true, 255, &query(&[q("taaj.local", TYPE_A)], &[]), now + 2000).is_empty());
    // A name that is not a host label is "off".
    assert!(engine.set_host(Some("not a name"), now).is_empty() && !engine.announcing());
}

#[test]
fn an_address_change_probes_again_and_says_goodbye_to_the_old() {
    let mut engine = engine();
    let now = announced(&mut engine);
    let out = engine.set_interfaces(vec![Interface { index: 0, v4: Some(([10, 0, 2, 16], 24)), v6: Some(US6) }], now);
    assert!(out.iter().map(parse).any(|m| m.answers.iter().any(|r| r.ttl == 0 && r.data == Data::A(US4))));
    assert_eq!(engine.host_name(), Some((name("taaj.local"), false)));
    run(&mut engine, now, now + 4000);
    assert_eq!(engine.addresses(&name("taaj.local"), Family::V4, now + 4000), vec![mapped([10, 0, 2, 16])]);
    assert!(engine.set_interfaces(engine.interfaces().to_vec(), now + 4000).is_empty());
}

#[test]
fn floods_are_cut_both_ways() {
    let mut engine = engine();
    let bytes = query(&[q("nobody.local", TYPE_A)], &[]);
    for n in 0..60 {
        engine.receive(0, mapped(PEER), PORT, true, 255, &bytes, n);
    }
    assert_eq!(engine.counters.flooded, 10, "50 a second from one source");
    // From many sources: 200 a second in all.
    for n in 0..300u32 {
        engine.receive(0, mapped([10, 0, 2, (n % 250) as u8 + 3]), PORT, true, 255, &bytes, 500);
    }
    assert!(engine.counters.flooded >= 10 + 100);
    let before = engine.counters.flooded;
    engine.receive(0, mapped(PEER), PORT, true, 255, &bytes, 1500);
    assert_eq!(engine.counters.flooded, before);
    // Out: at most 20 packets a second (OUT_PER_SECOND).
    let mut engine = self::engine();
    let now = announced(&mut engine);
    let mut sent = 0;
    for n in 0..200u64 {
        let mut writer = Writer::new(n as u16, 0, PACKET_MAX);
        writer.question(&q("taaj.local", TYPE_A));
        sent += engine.receive(0, mapped([10, 0, 2, (n % 200) as u8 + 3]), 40000, true, 64, &writer.finish(), now + 10_000).len();
    }
    assert!(sent <= engine::OUT_PER_SECOND as usize, "{sent}");
    assert!(engine.counters.held_back > 0);
}

#[test]
fn reverse_names_and_the_link() {
    let v6 = reverse_name(&US6).unwrap();
    assert_eq!(alloc::format!("{v6}"), "6.5.4.3.2.1.e.f.f.f.0.0.4.5.0.5.0.0.0.0.0.0.0.0.0.0.0.0.0.8.e.f.ip6.arpa");
    assert_eq!(engine::v4_of(&GROUP4), Some([224, 0, 0, 251]));
    assert!(engine::v4_of(&GROUP6).is_none());
    let interface = Interface { index: 0, v4: Some((US4, 24)), v6: Some(US6) };
    assert!(interface.on_link(&mapped([10, 0, 2, 200])) && !interface.on_link(&mapped([10, 0, 3, 1])));
    // Not the network's broadcast or its own address (review 2).
    assert!(!interface.on_link(&mapped([10, 0, 2, 255])) && !interface.on_link(&mapped([10, 0, 2, 0])));
    assert!(interface.on_link(&[0xFE, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9]) && !interface.on_link(&GROUP6));
    let whole = Interface { index: 0, v4: Some((US4, 0)), v6: None };
    assert!(whole.on_link(&mapped([1, 2, 3, 4])));
}

#[test]
fn a_tc_query_waits_for_its_known_answers() {
    let mut engine = engine();
    let kind = name("_taajtest._tcp.local");
    let start = announced(&mut engine);
    engine.publish("T", &kind, 1, Vec::new(), start).unwrap();
    run(&mut engine, start, start + 5000);
    let now = start + 5000;
    let mut writer = Writer::new(0, TC, PACKET_MAX);
    writer.question(&q("_taajtest._tcp.local", TYPE_PTR));
    engine.receive(0, mapped(PEER), PORT, true, 255, &writer.finish(), now);
    assert!(run(&mut engine, now, now + 399).is_empty());
    // The continuation lists our PTR: nothing is sent.
    let instance = Name::instance("T", &kind).unwrap();
    let rest = query(&[], &[Record { name: kind.clone(), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(instance) }]);
    engine.receive(0, mapped(PEER), PORT, true, 255, &rest, now + 399);
    assert!(run(&mut engine, now + 399, now + 600).is_empty());
}

#[test]
fn publishing_and_asking_have_their_bounds() {
    let mut engine = engine();
    let kind = name("_x._tcp.local");
    assert!(engine.publish("", &kind, 1, Vec::new(), 0).is_none());
    assert!(engine.publish("a", &name("_x._tcp.lan"), 1, Vec::new(), 0).is_none());
    assert!(engine.publish("a", &kind, 1, vec![vec![0; 256]], 0).is_none());
    assert!(engine.publish("a", &kind, 1, vec![vec![0; 200]; 7], 0).is_none());
    for n in 0..engine::SERVICES_MAX {
        assert!(engine.publish(&alloc::format!("s{n}"), &kind, 1, Vec::new(), 0).is_some());
    }
    assert!(engine.publish("one more", &kind, 1, Vec::new(), 0).is_none());
    assert!(engine.unpublish(9999, 0).is_empty());
    let mut full = self::engine();
    for n in 0..engine::INTERESTS_MAX {
        assert!(full.ask(Ask::Browse(name(&alloc::format!("_s{n}._tcp.local"))), 0).is_some());
    }
    assert!(full.ask(Ask::Browse(name("_more._tcp.local")), 0).is_none());
    assert!(full.next_wake().is_some());
}

#[test]
fn a_service_published_before_the_host_waits_for_its_name() {
    let mut engine = engine();
    let kind = name("_ipp._tcp.local");
    let id = engine.publish("Office", &kind, 631, Vec::new(), 0).unwrap();
    // Announcing off: nothing at all goes out.
    assert!(run(&mut engine, 0, 3000).is_empty());
    engine.set_host(Some("taaj"), 3000);
    let sent = run(&mut engine, 3000, 9000);
    // No SRV is probed before the host's name is announced: it names it.
    let has = |p: &Packet, kind: u16, answer: bool| {
        let m = parse(p);
        if answer { m.is_response() && m.answers.iter().any(|r| r.kind == kind) } else { m.authorities.iter().any(|r| r.kind == kind) }
    };
    let host_announced = sent.iter().find(|(_, p)| has(p, TYPE_A, true)).unwrap().0;
    let srv_probed = sent.iter().find(|(_, p)| has(p, TYPE_SRV, false)).unwrap().0;
    assert!(srv_probed > host_announced, "{srv_probed} {host_announced}");
    assert!(engine.service_name(id).unwrap().1);
}

// ----- the client side ---------------------------------------------------

#[test]
fn lists_carry_any_byte_and_text_is_escaped() {
    use crate::client::*;
    let items: Vec<&[u8]> = vec![b"Office, 2nd floor", b"A\nB", b"", b"dots.in.it"];
    let bytes = list_encode(&items).unwrap();
    assert_eq!(list_decode(&bytes).unwrap(), items);
    assert!(list_encode(&[vec![0u8; 256]]).is_none());
    assert!(list_decode(&[3, b'a']).is_none());
    assert_eq!(addresses_decode(&[0; 32]).unwrap().len(), 2);
    assert!(addresses_decode(&[0; 17]).is_none());
    assert_eq!(escape(b"Printer \x1b]0;pwned\x07"), "Printer \\027]0;pwned\\007");
    assert_eq!(escape("Drucker \u{e4} \\ \u{85}".as_bytes()), "Drucker \u{e4} \\\\ \\194\\133");
    assert_eq!(escape(&[b'a', 0xFF, 0x7F, b'\\']), "a\\255\\127\\\\");
    // A right-to-left override and a zero-width space: shown as bytes,
    // by escape and by a name's Display alike.
    let name_of = Name::from_labels(vec!["Office\u{202E}x".as_bytes().to_vec(), b"local".to_vec()]).unwrap();
    assert_eq!(alloc::format!("{name_of}"), "Office\\226\\128\\174x.local");
    assert_eq!(escape("Office\u{202E}tnirp\u{200B}".as_bytes()), "Office\\226\\128\\174tnirp\\226\\128\\139");
    let txt = vec![b"rp=ipp/print".to_vec(), b"TLS".to_vec(), b"RP=other".to_vec(), b"pdl=application/pdf,image/urf".to_vec()];
    assert_eq!(txt_value(&txt, "Rp"), Some(&b"ipp/print"[..]));
    assert_eq!(txt_value(&txt, "tls"), Some(&b""[..]));
    assert_eq!(txt_value(&txt, "ty"), None);
    for status in [OK, BAD_REQUEST, NO_SUCH, NO_ROOM, NOT_ALLOWED, HELD, 99] {
        assert!(!describe(status).is_empty());
    }
}

// ----- review 1's findings ---------------------------------------------------

/// `poll` then `next_wake`: never a time already past (it would be a
/// wake at every tick).
fn wakes_ahead(engine: &mut Engine, from: u64, to: u64) {
    for now in (from..to).step_by(7) {
        engine.poll(now);
        if let Some(at) = engine.next_wake() {
            assert!(at > now, "a wake at {at}, at {now}");
        }
    }
}

#[test]
fn nothing_past_is_a_reason_to_wake() {
    // A record cached for a question since forgotten (finding 4).
    let mut engine = engine();
    let peer = name("linuxpeer.local");
    let id = engine.ask(Ask::Addresses(peer.clone(), Family::V4), 0).unwrap();
    run(&mut engine, 0, 1);
    hear(&mut engine, &[a("linuxpeer.local", PEER, 10, true)], 1);
    engine.forget(id, 2);
    wakes_ahead(&mut engine, 2, 70_000);
    // Announcing with no address yet, and services waiting on the host.
    let mut bare = Engine::new(7);
    bare.set_interfaces(vec![Interface { index: 0, v4: None, v6: None }], 0);
    bare.set_host(Some("taaj"), 0);
    bare.publish("Office", &name("_ipp._tcp.local"), 631, vec![], 0).unwrap();
    wakes_ahead(&mut bare, 0, 5000);
    assert_eq!(bare.host_name(), Some((name("taaj.local"), false)));
}

#[test]
fn probes_and_known_answers_carry_no_cache_flush_bit() {
    // §10.2 (finding 7).
    let mut engine = engine();
    engine.set_host(Some("taaj"), 0);
    let probes: Vec<Message> = run(&mut engine, 0, 700).iter().map(|(_, p)| parse(p)).filter(|m| !m.is_response()).collect();
    assert!(!probes.is_empty() && probes.iter().all(|m| !m.authorities.is_empty() && m.authorities.iter().all(|r| !r.flush)));
    let mut engine = self::engine();
    engine.ask(Ask::Browse(name("_ssh._tcp.local")), 0).unwrap();
    run(&mut engine, 0, 200);
    let instance = Name::instance("Box", &name("_ssh._tcp.local")).unwrap();
    hear(&mut engine, &[Record { name: name("_ssh._tcp.local"), kind: TYPE_PTR, flush: true, ttl: 4500, data: Data::Ptr(instance) }], 300);
    let later: Vec<Message> = run(&mut engine, 300, 5000).iter().filter(|(_, p)| p.dest == Dest::Group4).map(|(_, p)| parse(p)).collect();
    assert!(later.iter().any(|m| !m.answers.is_empty()), "known answers listed");
    assert!(later.iter().all(|m| m.answers.iter().all(|r| !r.flush)));
}

#[test]
fn a_question_is_held_back_only_when_theirs_lists_nothing_ours_lacks() {
    // §7.3 (finding 6): their known answers all among ours.
    let kind = "_ssh._tcp.local";
    let ours = Record { name: name(kind), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(Name::instance("Mine", &name(kind)).unwrap()) };
    let extra = Record { name: name(kind), kind: TYPE_PTR, flush: false, ttl: 4500, data: Data::Ptr(Name::instance("Theirs", &name(kind)).unwrap()) };
    for (known, held) in [(vec![ours.clone()], true), (vec![ours.clone(), extra.clone()], false)] {
        let mut engine = engine();
        engine.ask(Ask::Browse(name(kind)), 0).unwrap();
        run(&mut engine, 0, 200);
        hear(&mut engine, core::slice::from_ref(&ours), 200);
        // Ours is next due near 1.1-1.2 s: theirs heard just before.
        let next = run(&mut engine, 200, 5000).iter().find(|(_, p)| p.dest == Dest::Group4).map(|(at, _)| *at).unwrap();
        let mut engine2 = self::engine();
        engine2.ask(Ask::Browse(name(kind)), 0).unwrap();
        run(&mut engine2, 0, 200);
        hear(&mut engine2, core::slice::from_ref(&ours), 200);
        run(&mut engine2, 200, next - 10);
        engine2.receive(0, mapped([10, 0, 2, 3]), PORT, true, 255, &query(&[q(kind, TYPE_PTR)], &known), next - 10);
        let asked = run(&mut engine2, next - 10, next + 5).iter().any(|(_, p)| p.dest == Dest::Group4);
        assert_eq!(asked, !held, "{} known", known.len());
    }
}

#[test]
fn the_tie_break_is_name_by_name() {
    // Two IPv6-only machines called taaj (finding 5): the reverse PTRs
    // are other names, not in the comparison.
    let us6 = Interface { index: 0, v4: None, v6: Some(US6) };
    let theirs6: [u8; 16] = [0xFE, 0x80, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xFF, 0xFE, 0x99, 0x99, 0x99];
    let mut engine = Engine::new(3);
    engine.set_interfaces(vec![us6], 0);
    engine.set_host(Some("taaj"), 0);
    let first = run(&mut engine, 0, 300);
    let at = first.last().unwrap().0 + 1;
    let mut writer = Writer::new(0, 0, PACKET_MAX);
    writer.question(&Question { name: name("taaj.local"), kind: TYPE_ANY, unicast: true });
    let reverse = reverse_name(&theirs6).unwrap();
    writer.question(&Question { name: reverse.clone(), kind: TYPE_ANY, unicast: true });
    writer.record(2, &Record { name: name("taaj.local"), kind: TYPE_AAAA, flush: false, ttl: 120, data: Data::Aaaa(theirs6) });
    writer.record(2, &Record { name: reverse, kind: TYPE_PTR, flush: false, ttl: 120, data: Data::Ptr(name("taaj.local")) });
    engine.receive(0, mapped(PEER), PORT, true, 255, &writer.finish(), at);
    // Theirs (…99:9999) is greater than ours (…12:3456): we wait.
    assert!(run(&mut engine, at, at + 900).is_empty());
    // And the mirror (review 2, finding 3): theirs smaller - we probe on
    // and take the name. Mixed with the PTRs, the old code lost here too.
    let smaller: [u8; 16] = [0xFE, 0x80, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xFF, 0xFE, 0, 0, 1];
    let mut engine = Engine::new(3);
    engine.set_interfaces(vec![us6], 0);
    engine.set_host(Some("taaj"), 0);
    let first = run(&mut engine, 0, 300);
    let at = first.last().unwrap().0 + 1;
    let mut writer = Writer::new(0, 0, PACKET_MAX);
    writer.question(&Question { name: name("taaj.local"), kind: TYPE_ANY, unicast: true });
    let reverse = reverse_name(&smaller).unwrap();
    writer.question(&Question { name: reverse.clone(), kind: TYPE_ANY, unicast: true });
    writer.record(2, &Record { name: name("taaj.local"), kind: TYPE_AAAA, flush: false, ttl: 120, data: Data::Aaaa(smaller) });
    writer.record(2, &Record { name: reverse, kind: TYPE_PTR, flush: false, ttl: 120, data: Data::Ptr(name("taaj.local")) });
    engine.receive(0, mapped(PEER), PORT, true, 255, &writer.finish(), at);
    assert!(run(&mut engine, at, at + 260).iter().any(|(_, p)| !parse(p).is_response()), "probing on");
    run(&mut engine, at + 260, at + 3000);
    assert_eq!(engine.host_name(), Some((name("taaj.local"), true)));
}

#[test]
fn conflicts_after_a_claim_count_toward_the_fifteen() {
    // Finding 11: fourteen conflicts while probing, then one once the
    // name is ours (§9) - the fifteenth in ten seconds: five before the
    // next probe.
    let mut engine = engine();
    engine.set_host(Some("taaj"), 0);
    let mut now = 0;
    for _ in 0..14 {
        let probe = loop {
            let sent = engine.poll(now);
            now += 1;
            if let Some(p) = sent.into_iter().find(|p| p.dest == Dest::Group4) {
                break parse(&p);
            }
        };
        let probed = probe.questions.iter().find(|q| q.name.labels().len() == 2).unwrap().name.clone();
        hear(&mut engine, &[Record { name: probed, kind: TYPE_A, flush: true, ttl: 120, data: Data::A([10, 0, 2, 99]) }], now);
    }
    while !engine.host_name().unwrap().1 {
        engine.poll(now);
        now += 1;
    }
    assert!(now < 9000, "{now}");
    let (ours, _) = engine.host_name().unwrap();
    hear(&mut engine, &[Record { name: ours, kind: TYPE_A, flush: true, ttl: 120, data: Data::A([10, 0, 2, 98]) }], now);
    let probes = run(&mut engine, now, now + 4900);
    assert!(probes.iter().all(|(_, p)| parse(p).is_response()), "no probe for five seconds");
}

#[test]
fn services_probe_again_after_the_host_when_the_address_changes() {
    // Finding 12.
    let mut engine = engine();
    let now = announced(&mut engine);
    let id = engine.publish("Office", &name("_ipp._tcp.local"), 631, vec![], now).unwrap();
    run(&mut engine, now, now + 5000);
    assert!(engine.service_name(id).unwrap().1);
    let now = now + 5000;
    engine.set_interfaces(vec![Interface { index: 0, v4: Some(([10, 0, 2, 16], 24)), v6: Some(US6) }], now);
    assert!(!engine.service_name(id).unwrap().1, "not ours until probed again");
    run(&mut engine, now, now + 8000);
    assert!(engine.service_name(id).unwrap().1);
    // An interface gone: goodbyes for the services' records too.
    let out = engine.set_interfaces(Vec::new(), now + 8000);
    assert!(out.iter().map(parse).any(|m| m.answers.iter().any(|r| r.ttl == 0 && r.kind == TYPE_SRV)));
}

#[test]
fn renamed_labels_stay_within_63_bytes() {
    // Finding 13.
    let long = "a".repeat(63);
    assert_eq!(engine::instance_label(&long, 1).len(), 63);
    assert!(engine::instance_label(&long, 1).ends_with(" (2)"));
    let wide = "\u{e4}".repeat(31); // 62 bytes
    let label = engine::instance_label(&wide, 9);
    assert!(label.len() <= 63 && label.ends_with(" (10)"));
    let mut engine = engine();
    engine.set_host(Some(&long), 0);
    run(&mut engine, 0, 300);
    hear(&mut engine, &[Record { name: Name::from_labels(vec![long.clone().into_bytes(), b"local".to_vec()]).unwrap(), kind: TYPE_A, flush: true, ttl: 120, data: Data::A([10, 0, 2, 99]) }], 300);
    let (renamed, _) = engine.host_name().unwrap();
    assert_eq!(renamed.labels()[0].len(), 63);
    assert!(renamed.labels()[0].ends_with(b"-2"));
}

#[test]
fn a_txt_too_big_for_a_packet_is_refused() {
    // Finding 14: 1300 bytes of TXT with a long instance name.
    // A long service type (175 bytes) and a 63-byte instance: a name of
    // 239 bytes, with 1206 of TXT past 1440; "Office" fits.
    let mut engine = engine();
    let txt: Vec<Vec<u8>> = (0..6).map(|_| vec![b'x'; 200]).collect();
    let long = name(&alloc::format!("_{}.{}.{}._tcp.local", "s".repeat(59), "t".repeat(60), "u".repeat(40)));
    assert!(Name::instance(&"n".repeat(63), &long).is_some());
    assert!(engine.publish(&"n".repeat(63), &long, 631, txt.clone(), 0).is_none());
    assert!(engine.publish("Office", &long, 631, txt, 0).is_some());
}

#[test]
fn a_goodbye_is_no_live_address_and_claims_nothing() {
    // Findings 16 and 25.
    let mut engine = engine();
    let peer = name("linuxpeer.local");
    engine.ask(Ask::Addresses(peer.clone(), Family::V4), 0).unwrap();
    hear(&mut engine, &[a("linuxpeer.local", PEER, 120, true)], 10);
    hear(&mut engine, &[a("linuxpeer.local", PEER, 0, true)], 20);
    assert!(engine.addresses(&peer, Family::V4, 30).is_empty());
    let mut engine = self::engine();
    engine.set_host(Some("taaj"), 0);
    run(&mut engine, 0, 300);
    hear(&mut engine, &[a("taaj.local", [10, 0, 2, 99], 0, true)], 300);
    assert_eq!(engine.counters.conflicts, 0);
}

#[test]
fn the_cache_counts_its_bytes_as_they_come_and_go() {
    // Finding 15: kept, not summed afresh.
    let mut cache = Cache::default();
    for n in 0..20u8 {
        cache.insert(0, &a(&alloc::format!("h{n}.local"), [10, 0, 2, n], 1 + u32::from(n), true), 0, 0);
    }
    let sum: usize = cache.entries().iter().map(|e| e.record.name.wire_len() + e.record.data.canonical().len()).sum();
    assert_eq!(cache.bytes(), sum);
    cache.expire(10_500);
    let sum: usize = cache.entries().iter().map(|e| e.record.name.wire_len() + e.record.data.canonical().len()).sum();
    assert_eq!((cache.bytes(), cache.len()), (sum, 10));
    cache.insert(0, &a("h19.local", [10, 0, 2, 19], 50, true), 10_500, 0);
    assert_eq!(cache.len(), 10);
}
