//! Multicast DNS (mdns-1): any machine on the link sends these. The
//! message reader (mdns/src/wire.rs), a message read written back and
//! read again, and the whole engine - a responder announcing a host and a
//! service, a querier browsing - fed each input as a packet from the
//! link, then driven on in time. The first byte chooses the packet's
//! source and the time; the rest is the packet.
#![no_main]
use mdns::engine::{Ask, Engine, Family, Interface};
use mdns::name::Name;
use mdns::wire::{self, Writer};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&choice, packet)) = data.split_first() else { return 0 };
    if let Ok(message) = wire::parse(packet) {
        // What is read can be written, and reads back.
        let mut writer = Writer::new(message.id, message.flags, 9000);
        for question in &message.questions {
            writer.question(question);
        }
        for (section, records) in [&message.answers, &message.authorities, &message.additionals].into_iter().enumerate().map(|(n, r)| (n + 1, r)) {
            for record in records {
                writer.record(section, record);
            }
        }
        let bytes = writer.finish();
        assert!(wire::parse(&bytes).is_ok(), "a message written from one read does not read back");
    }
    let mut engine = Engine::new(u64::from(choice));
    let now = 1000;
    engine.set_interfaces(vec![Interface { index: 0, v4: Some(([10, 0, 2, 15], 24)), v6: Some([0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]) }], now);
    engine.set_host(Some("taaj"), now);
    let kind = Name::parse("_ipp._tcp.local").unwrap();
    engine.publish("Printer", &kind, 631, vec![b"rp=ipp/print".to_vec()], now);
    engine.ask(Ask::Browse(kind.clone()), now);
    engine.ask(Ask::Addresses(Name::parse("other.local").unwrap(), Family::Both), now);
    let from = if choice & 1 == 0 { mdns::engine::mapped([10, 0, 2, 2]) } else { [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2] };
    let port = if choice & 2 == 0 { 5353 } else { 40000 };
    let at = now + u64::from(choice >> 2) * 100;
    let _ = engine.receive(0, from, port, choice & 4 == 0, 255, packet, at);
    let _ = engine.receive(0, from, port, true, 255, packet, at + 1);
    for step in 1..40 {
        let _ = engine.poll(at + step * 250);
    }
    let later = at + 40 * 250;
    let _ = engine.instances(&kind, later);
    for instance in engine.instances(&kind, later) {
        let _ = engine.service(&instance, later);
    }
    let _ = engine.addresses(&Name::parse("other.local").unwrap(), Family::Both, later);
    let _ = engine.next_wake();
});
