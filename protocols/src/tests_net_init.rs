//! The network service's and init's protocols, as described in idl/
//! (K152), held to the bytes the hand-written code makes: abi::net,
//! abi::init, abi::power, and what user/src/net.rs, user/src/bin/net.rs,
//! user/src/bin/service.rs and user/src/bin/init.rs build by hand.

extern crate std;

use std::vec::Vec;

use crate::{init, init_power, init_services, net};

/// What a generated message writes.
fn written(encode: impl Fn(&mut [u8]) -> Option<usize>) -> Vec<u8> {
    let mut out = [0u8; 1024];
    let n = encode(&mut out).unwrap();
    out[..n].to_vec()
}

/// An address as the description has it.
fn address(bytes: [u8; 4]) -> u32 {
    u32::from_le_bytes(bytes)
}

#[test]
fn the_net_requests_are_the_clients_own() {
    use abi::net as hand;
    assert_eq!((net::OP_INFO, net::OP_PING, net::OP_UDP_BIND, net::OP_TCP_CONNECT, net::OP_TCP_LISTEN), (hand::INFO, hand::PING, hand::UDP_BIND, hand::TCP_CONNECT, hand::TCP_LISTEN));
    assert_eq!((net::OP_FILTER_SET, net::OP_FILTER_GET, net::OP_TIME_SYNC), (hand::FILTER_SET, hand::FILTER_GET, hand::TIME_SYNC));

    // Net::info, Net::filter.
    assert_eq!(written(|out| net::Info.encode(out)), [hand::INFO]);
    assert_eq!(written(|out| net::FilterGet.encode(out)), [hand::FILTER_GET]);

    // Net::ping: abi::net::Ping.
    let ping = hand::Ping { to: [10, 0, 2, 2], sequence: 0x0102, length: 56, wait: 100 };
    let ours = net::Ping { to: address(ping.to), sequence: ping.sequence, length: ping.length, wait: ping.wait };
    assert_eq!(written(|out| ours.encode(out)), ping.to_bytes());
    assert_eq!(net::Ping::decode(&ping.to_bytes()), Some(ours));

    // Net::tcp_connect: abi::net::connect_encode.
    let connect = hand::connect_encode([192, 168, 1, 7], 8080);
    let ours = net::TcpConnect { to: address([192, 168, 1, 7]), port: 8080 };
    assert_eq!(written(|out| ours.encode(out)), connect);
    assert_eq!(hand::connect_decode(&written(|out| ours.encode(out))), Some(([192, 168, 1, 7], 8080)));

    // Net::tcp_listen, Net::udp_bind: the port, low byte first.
    let [low, high] = 5353u16.to_le_bytes();
    assert_eq!(written(|out| net::TcpListen { port: 5353 }.encode(out)), [hand::TCP_LISTEN, low, high]);
    let mut bind = [hand::UDP_BIND, 0, 0];
    bind[1..].copy_from_slice(&5353u16.to_le_bytes());
    assert_eq!(written(|out| net::UdpBind { port: 5353 }.encode(out)), bind);

    // Net::time_sync.
    let mut sync = [0u8; 7];
    sync[0] = hand::TIME_SYNC;
    sync[1..5].copy_from_slice(&[129, 6, 15, 28]);
    sync[5..7].copy_from_slice(&123u16.to_le_bytes());
    assert_eq!(written(|out| net::TimeSync { to: address([129, 6, 15, 28]), port: 123 }.encode(out)), sync);

    // Net::set_filter: the rules, FilterRule::to_bytes each.
    let rules = [hand::FilterRule { address: [10, 0, 2, 0], prefix: 24, protocol: 17, port: 53 }, hand::FilterRule { address: [0; 4], prefix: 0, protocol: 6, port: 22 }];
    let mut set = Vec::from([hand::FILTER_SET]);
    let mut packed = Vec::new();
    for rule in &rules {
        packed.extend_from_slice(&rule.to_bytes());
    }
    set.extend_from_slice(&packed);
    assert_eq!(written(|out| net::FilterSet { rules: &packed }.encode(out)), set);
}

#[test]
fn the_net_answers_are_the_services_own() {
    use abi::net as hand;
    // Failures, and FilterSet's answer: [status].
    assert_eq!(written(|out| net::Status { status: hand::NOT_ALLOWED }.encode(out)), [hand::NOT_ALLOWED]);
    // bind, listen, connect: [OK, low, high].
    let [low, high] = 49152u16.to_le_bytes();
    assert_eq!(written(|out| net::Bound { status: hand::OK, port: 49152 }.encode(out)), [hand::OK, low, high]);
    // A ping's: [OK, from (4), ttl], PING_REPLY_SIZE after the status.
    let pong = written(|out| net::Pong { status: hand::OK, from: address([10, 0, 2, 2]), ttl: 64 }.encode(out));
    assert_eq!(pong, [hand::OK, 10, 0, 2, 2, 64]);
    assert_eq!(pong.len(), 1 + hand::PING_REPLY_SIZE);
    // INFO's: [OK] and Info::to_bytes.
    let mut info = hand::Info { mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56], address: [10, 0, 2, 15], prefix: 24, gateway: [10, 0, 2, 2], counters: [0; hand::COUNTERS], dns: [10, 0, 2, 3] };
    for (n, counter) in info.counters.iter_mut().enumerate() {
        *counter = 0x0101_0101_0101_0101 * (n as u64 + 1);
    }
    let c = info.counters;
    let described = net::Described {
        status: hand::OK,
        mac_first: u32::from_le_bytes([info.mac[0], info.mac[1], info.mac[2], info.mac[3]]),
        mac_last: u16::from_le_bytes([info.mac[4], info.mac[5]]),
        address: address(info.address),
        prefix: info.prefix,
        gateway: address(info.gateway),
        frames_in: c[hand::FRAMES_IN],
        frames_out: c[hand::FRAMES_OUT],
        arp_answered: c[hand::ARP_ANSWERED],
        echoes_answered: c[hand::ECHOES_ANSWERED],
        datagrams_in: c[hand::DATAGRAMS_IN],
        bad: c[hand::BAD],
        not_for_us: c[hand::NOT_FOR_US],
        unsupported: c[hand::UNSUPPORTED],
        undelivered: c[hand::UNDELIVERED],
        no_such_port: c[hand::NO_SUCH_PORT],
        not_taken: c[hand::NOT_TAKEN],
        segments_in: c[hand::SEGMENTS_IN],
        segments_again: c[hand::SEGMENTS_AGAIN],
        segments_refused: c[hand::SEGMENTS_REFUSED],
        reassembled: c[hand::REASSEMBLED],
        pieces_dropped: c[hand::PIECES_DROPPED],
        icmp_errors: c[hand::ICMP_ERRORS],
        filtered: c[hand::FILTERED],
        dns: address(info.dns),
    };
    assert_eq!(hand::COUNTERS, 18, "a counter added: add it to idl/net.idl's Described");
    let mut expected = Vec::from([hand::OK]);
    expected.extend_from_slice(&info.to_bytes());
    assert_eq!(written(|out| described.encode(out)), expected);
    assert_eq!(net::Described::decode(&expected), Some(described));
    // FILTER_GET's: [OK, rules...].
    let rule = hand::FilterRule { address: [10, 0, 2, 0], prefix: 24, protocol: 17, port: 53 }.to_bytes();
    let mut rules = Vec::from([hand::OK]);
    rules.extend_from_slice(&rule);
    assert_eq!(written(|out| net::Rules { status: hand::OK, rules: &rule }.encode(out)), rules);
    // TIME_SYNC's: [OK, now (8), moved (8, i64), stratum], TIME_SYNC_REPLY bytes.
    let mut time = [0u8; hand::TIME_SYNC_REPLY];
    time[0] = hand::OK;
    time[1..9].copy_from_slice(&1_780_000_000_000_000_000u64.to_le_bytes());
    time[9..17].copy_from_slice(&(-2_500_000i64).to_le_bytes());
    time[17] = 2;
    assert_eq!(written(|out| net::Time { status: hand::OK, now: 1_780_000_000_000_000_000, moved: -2_500_000, stratum: 2 }.encode(out)), time);
}

#[test]
fn the_net_channels_messages_are_the_services_own() {
    use abi::net as hand;
    // A datagram: datagram_encode.
    let mut message = [0u8; 64];
    let n = hand::datagram_encode(&mut message, [10, 0, 2, 2], 5000, b"hello").unwrap();
    let ours = net::Datagram { address: address([10, 0, 2, 2]), port: 5000, data: b"hello" };
    assert_eq!(written(|out| ours.encode(out)), &message[..n]);
    assert_eq!(net::Datagram::decode(&message[..n]), Some(ours));
    // An error on a socket: datagram_error_encode.
    let error = hand::datagram_error_encode(hand::REFUSED, [10, 0, 2, 3], 53);
    let ours = net::Undelivered { from: address([255; 4]), from_port: 0, status: hand::REFUSED, to: address([10, 0, 2, 3]), to_port: 53 };
    assert_eq!(written(|out| ours.encode(out)), error);
    assert_eq!(error.len(), hand::DATAGRAM_ERROR_SIZE);
    // A listener's: [LISTENER_ACCEPT]; a connection handed over: the
    // datagram header with no data.
    assert_eq!(written(|out| net::Accept { accept: hand::LISTENER_ACCEPT }.encode(out)), [hand::LISTENER_ACCEPT]);
    let mut header = [0u8; hand::DATAGRAM_HEADER];
    hand::datagram_encode(&mut header, [10, 0, 2, 2], 40000, &[]).unwrap();
    assert_eq!(written(|out| net::Connection { address: address([10, 0, 2, 2]), port: 40000 }.encode(out)), header);
    // A connection's: [STREAM_DATA, bytes...], [STREAM_END], [STREAM_FAILED, status].
    assert_eq!(written(|out| net::StreamData { what: hand::STREAM_DATA, data: b"GET /" }.encode(out)), b"\x01GET /");
    assert_eq!(written(|out| net::StreamEnd { what: hand::STREAM_END }.encode(out)), [hand::STREAM_END]);
    assert_eq!(written(|out| net::StreamFailed { what: hand::STREAM_FAILED, status: hand::RESET }.encode(out)), [hand::STREAM_FAILED, hand::RESET]);
}

/// An IPv6 address as the description has it: two u64s.
fn halves(bytes: [u8; 16]) -> (u64, u64) {
    (u64::from_le_bytes(bytes[..8].try_into().unwrap()), u64::from_le_bytes(bytes[8..].try_into().unwrap()))
}

#[test]
fn the_ipv6_requests_and_messages_are_abi_nets_own() {
    use abi::net as hand;
    assert_eq!(
        (net::OP_PING6, net::OP_UDP_BIND6, net::OP_TCP_CONNECT6, net::OP_TCP_LISTEN6, net::OP_INFO6),
        (hand::PING6, hand::UDP_BIND6, hand::TCP_CONNECT6, hand::TCP_LISTEN6, hand::INFO6)
    );
    let far = [0xfe, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
    let (first, last) = halves(far);
    // Ping6.
    let ping = hand::Ping6 { to: far, sequence: 9, length: 56, wait: 100 };
    let ours = net::Ping6 { to_first: first, to_last: last, sequence: 9, length: 56, wait: 100 };
    assert_eq!(written(|out| ours.encode(out)), ping.to_bytes());
    assert_eq!(hand::Ping6::from_bytes(&ping.to_bytes()), Some(ping));
    let pong = written(|out| net::Pong6 { status: hand::OK, from_first: first, from_last: last, hop_limit: 64 }.encode(out));
    assert_eq!(pong.len(), 1 + hand::PING6_REPLY_SIZE);
    assert_eq!((&pong[1..17], pong[17]), (&far[..], 64));
    // Connect, listen, bind.
    let ours = net::TcpConnect6 { to_first: first, to_last: last, port: 80 };
    assert_eq!(written(|out| ours.encode(out)), hand::connect6_encode(far, 80));
    assert_eq!(hand::connect6_decode(&hand::connect6_encode(far, 80)), Some((far, 80)));
    assert_eq!(hand::connect6_decode(&hand::connect6_encode(far, 0)), None);
    let [low, high] = 8080u16.to_le_bytes();
    assert_eq!(written(|out| net::TcpListen6 { port: 8080 }.encode(out)), [hand::TCP_LISTEN6, low, high]);
    assert_eq!(written(|out| net::UdpBind6 { port: 8080 }.encode(out)), [hand::UDP_BIND6, low, high]);
    // A datagram, an error, a connection handed over.
    let mut message = [0u8; 64];
    let n = hand::datagram6_encode(&mut message, far, 5000, b"hello").unwrap();
    let ours = net::Datagram6 { address_first: first, address_last: last, port: 5000, data: b"hello" };
    assert_eq!(written(|out| ours.encode(out)), &message[..n]);
    assert_eq!(hand::datagram6_decode(&message[..n]), Some((far, 5000, &b"hello"[..])));
    let error = hand::datagram6_error_encode(hand::REFUSED, far, 53);
    let (ones, _) = halves([0xFF; 16]);
    let ours = net::Undelivered6 { from_first: ones, from_last: ones, from_port: 0, status: hand::REFUSED, to_first: first, to_last: last, to_port: 53 };
    assert_eq!(written(|out| ours.encode(out)), error);
    assert_eq!(hand::datagram6_error_decode(&error), Some((hand::REFUSED, far, 53)));
    assert_eq!(hand::datagram6_decode(&error).map(|(_, port, _)| port), Some(0), "an error is never a datagram from a port");
    let mut header = [0u8; hand::DATAGRAM6_HEADER];
    hand::datagram6_encode(&mut header, far, 40000, &[]).unwrap();
    assert_eq!(written(|out| net::Connection6 { address_first: first, address_last: last, port: 40000 }.encode(out)), header);
    // An IPv4 machine through an IPv6 socket.
    assert_eq!(hand::ipv4_mapped([10, 0, 2, 2]), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 10, 0, 2, 2]);
    // Info6.
    let mut info = hand::Info6 { router: [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2], dns: far, ..hand::Info6::default() };
    info.addresses[0] = ([0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xFF, 0xFE, 0x12, 0x34, 0x56], 64, hand::ADDRESS_PREFERRED);
    info.addresses[1] = ([0xfe, 0xc0, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xFF, 0xFE, 0x12, 0x34, 0x56], 64, hand::ADDRESS_TENTATIVE);
    info.count = 2;
    let mut bytes = [0u8; 256];
    let length = info.write(&mut bytes);
    assert_eq!(hand::Info6::read(&bytes[..length]), Some(info));
    let (router_first, router_last) = halves(info.router);
    let ours = net::Described6 { status: hand::OK, router_first, router_last, dns_first: first, dns_last: last, addresses: &bytes[32..length] };
    let mut expected = Vec::from([hand::OK]);
    expected.extend_from_slice(&bytes[..length]);
    assert_eq!(written(|out| ours.encode(out)), expected);
    assert_eq!(hand::Info6::read(&bytes[..length - 1]), None);
}

#[test]
fn a_run_is_abi_inits_own() {
    use abi::init as hand;
    for (kind, flags, name, directory, file, arguments) in [
        (hand::BUILT_IN, 0, "hello", "", "", &b""[..]),
        (hand::IMAGE, 5, "cat", "docs/notes", "/cat", &b"today\0"[..]),
        (hand::IMAGE | hand::REPLY | hand::DESCRIPTORS | hand::LOG, 0x3f, "ld.lld", "", "/ld.lld", &b"-o\0a.out\0"[..]),
        // K100's group: startup::GROUP, past the first byte of flags.
        (hand::IMAGE | hand::REPLY, abi::startup::GROUP as u16 | 0x11, "cc", "", "/cc", &b"x.c\0"[..]),
    ] {
        let run = hand::Run { kind, flags, name, directory, file, arguments };
        let mut out = [0u8; 256];
        let n = run.encode(&mut out).unwrap();
        let ours = init::Run { kind, flags, name, directory, file, arguments };
        assert_eq!(written(|o| ours.encode(o)), &out[..n]);
        assert_eq!(init::Run::decode(&out[..n]), Some(ours));
    }
    // With an environment: pack's two-byte length, the arguments, the
    // environment.
    let mut packed = [0u8; 64];
    let length = hand::pack(b"all\0", b"CC=clang\0", &mut packed).unwrap();
    let run = hand::Run { kind: hand::IMAGE | hand::REPLY | hand::ENVIRONMENT, flags: 0, name: "make", directory: "", file: "/make", arguments: &packed[..length] };
    let mut out = [0u8; 256];
    let n = run.encode(&mut out).unwrap();
    assert_eq!(run.parts(), (&b"all\0"[..], &b"CC=clang\0"[..]));
    let ours = init::RunWithEnvironment { kind: run.kind, flags: 0, name: "make", directory: "", file: "/make", length: 4, rest: b"all\0CC=clang\0" };
    assert_eq!(written(|o| ours.encode(o)), &out[..n]);
    // The same bytes, as a plain Run with the packing left whole.
    let plain = init::Run { kind: run.kind, flags: 0, name: "make", directory: "", file: "/make", arguments: &packed[..length] };
    assert_eq!(written(|o| plain.encode(o)), &out[..n]);
    // What init answers.
    assert_eq!(written(|o| init::Answer { text: "ok" }.encode(o)), b"ok");
}

#[test]
fn the_services_requests_are_the_service_programs_own() {
    use abi::init::services as hand;
    assert_eq!((init_services::OP_LIST, init_services::OP_STATUS, init_services::OP_STOP, init_services::OP_START, init_services::OP_RESTART, init_services::OP_STALL, init_services::OP_KILL), (hand::LIST, hand::STATUS, hand::STOP, hand::START, hand::RESTART, hand::STALL, hand::KILL));
    // As user/src/bin/service.rs makes them: the byte, then the name.
    let request = |op: u8, name: &str| {
        let mut request = Vec::from([op]);
        request.extend_from_slice(name.as_bytes());
        request
    };
    assert_eq!(written(|o| init_services::List.encode(o)), request(hand::LIST, ""));
    assert_eq!(written(|o| init_services::Status { name: "net" }.encode(o)), request(hand::STATUS, "net"));
    assert_eq!(written(|o| init_services::Stop { name: "audio" }.encode(o)), request(hand::STOP, "audio"));
    assert_eq!(written(|o| init_services::Start { name: "audio" }.encode(o)), request(hand::START, "audio"));
    assert_eq!(written(|o| init_services::Restart { name: "init" }.encode(o)), request(hand::RESTART, "init"));
    assert_eq!(written(|o| init_services::Stall { name: "init" }.encode(o)), request(hand::STALL, "init"));
    assert_eq!(init_services::Request::decode(&request(hand::STATUS, "fs")), Some(init_services::Request::Status(init_services::Status { name: "fs" })));
    // What init answers: the status, then text.
    assert_eq!(written(|o| init_services::Answer { status: hand::REFUSED, text: "init cannot start again: there is no keeper" }.encode(o)), b"\x02init cannot start again: there is no keeper");
}

#[test]
fn the_power_asks_are_abi_powers_own() {
    assert_eq!(written(|o| init_power::Ask { text: "power off" }.encode(o)), abi::power::ASK_OFF);
    assert_eq!(written(|o| init_power::Ask { text: "reboot" }.encode(o)), abi::power::ASK_RESET);
    assert_eq!(init_power::Ask::decode(abi::power::ASK_OFF), Some(init_power::Ask { text: "power off" }));
}

#[test]
fn the_route_requests_and_answers_are_abi_nets_own() {
    use abi::net as hand;
    assert_eq!(
        (net::OP_INTERFACES, net::OP_ROUTES, net::OP_ROUTE_ADD, net::OP_ROUTE_REMOVE, net::OP_GATEWAY_SET),
        (hand::INTERFACES, hand::ROUTES, hand::ROUTE_ADD, hand::ROUTE_REMOVE, hand::GATEWAY_SET)
    );
    assert_eq!(written(|out| net::Interfaces.encode(out)), [hand::INTERFACES]);
    assert_eq!(written(|out| net::Routes.encode(out)), [hand::ROUTES]);
    // Net::route_add, Net::route_remove, Net::set_gateway: the bytes as
    // user/src/net.rs writes them.
    let add = net::RouteAdd { network: address([172, 16, 0, 0]), prefix: 12, via: address([10, 0, 2, 2]), interface: 1 };
    assert_eq!(written(|out| add.encode(out)), [hand::ROUTE_ADD, 172, 16, 0, 0, 12, 10, 0, 2, 2, 1]);
    let remove = net::RouteRemove { network: address([172, 16, 0, 0]), prefix: 12 };
    assert_eq!(written(|out| remove.encode(out)), [hand::ROUTE_REMOVE, 172, 16, 0, 0, 12]);
    let gateway = net::GatewaySet { interface: 0, gateway: address([10, 0, 2, 2]) };
    assert_eq!(written(|out| gateway.encode(out)), [hand::GATEWAY_SET, 0, 10, 0, 2, 2]);
    // The answers: OK, then the records, abi::net's bytes each.
    let card = hand::Interface { mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56], address: [10, 0, 2, 15], prefix: 24, gateway: [10, 0, 2, 2], mtu: 1500, up: true, frames_in: 7, frames_out: 9 };
    let mut message = std::vec![hand::OK];
    message.extend_from_slice(&card.to_bytes());
    let described = net::InterfacesDescribed::decode(&message).unwrap();
    assert_eq!(described.status, hand::OK);
    assert_eq!(hand::Interface::from_bytes(described.interfaces), Some(card));
    let line = hand::Route { network: [10, 0, 2, 0], prefix: 24, via: [0; 4], interface: 0, kind: hand::ROUTE_NETWORK, origin: hand::ORIGIN_LINK };
    let mut message = std::vec![hand::OK];
    message.extend_from_slice(&line.to_bytes());
    message.extend_from_slice(&hand::Route { kind: hand::ROUTE_DEFAULT, prefix: 0, network: [0; 4], via: [10, 0, 2, 2], interface: 0, origin: hand::ORIGIN_ADMIN }.to_bytes());
    let routes = net::RoutesDescribed::decode(&message).unwrap();
    assert_eq!(routes.routes.len(), 2 * hand::Route::SIZE);
    assert_eq!(hand::Route::from_bytes(&routes.routes[..hand::Route::SIZE]), Some(line));
    // What is not one: a prefix over 32, a kind unknown, a link neither
    // up nor down, a record cut short.
    let mut bad = line.to_bytes();
    bad[4] = 33;
    assert_eq!(hand::Route::from_bytes(&bad), None);
    let mut bad = line.to_bytes();
    bad[10] = 3;
    assert_eq!(hand::Route::from_bytes(&bad), None);
    let mut bad = line.to_bytes();
    bad[11] = 3;
    assert_eq!(hand::Route::from_bytes(&bad), None);
    // "The lease's router again": GATEWAY_FROM_DHCP.
    let forget = net::GatewaySet { interface: 0, gateway: address(hand::GATEWAY_FROM_DHCP) };
    assert_eq!(written(|out| forget.encode(out)), [hand::GATEWAY_SET, 0, 255, 255, 255, 255]);
    let mut bad = card.to_bytes();
    bad[17] = 2;
    assert_eq!(hand::Interface::from_bytes(&bad), None);
    assert_eq!(hand::Interface::from_bytes(&card.to_bytes()[1..]), None);
    assert_eq!(hand::describe(hand::NO_SUCH_ROUTE), "no route is set for that network");
}

#[test]
fn the_address_requests_and_answer_are_abi_nets_own() {
    use abi::net as hand;
    assert_eq!((net::OP_ADDRESS_SET, net::OP_ADDRESS_CONFIRM, net::OP_ADDRESSING), (hand::ADDRESS_SET, hand::ADDRESS_CONFIRM, hand::ADDRESSING));
    // Net::set_address's bytes (user/src/net.rs): interface, mode, the
    // address, prefix, router and name server, the trial's seconds.
    let set = net::AddressSet { interface: 1, mode: hand::ADDRESSING_MANUAL, address: address([10, 0, 2, 50]), prefix: 24, gateway: address([10, 0, 2, 2]), dns: address([10, 0, 2, 3]), trial: 20 };
    let bytes = written(|out| set.encode(out));
    assert_eq!(bytes, [hand::ADDRESS_SET, 1, 1, 10, 0, 2, 50, 24, 10, 0, 2, 2, 10, 0, 2, 3, 20, 0]);
    assert_eq!(bytes.len(), hand::ADDRESS_SET_SIZE);
    let dhcp = net::AddressSet { interface: 0, mode: hand::ADDRESSING_DHCP, address: 0, prefix: 0, gateway: 0, dns: 0, trial: hand::TRIAL_MAX_SECONDS };
    assert_eq!(written(|out| dhcp.encode(out)), [hand::ADDRESS_SET, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 1]);
    assert_eq!(written(|out| net::AddressConfirm { interface: 2, keep: 1 }.encode(out)), [hand::ADDRESS_CONFIRM, 2, 1]);
    assert_eq!(written(|out| net::Addressing.encode(out)), [hand::ADDRESSING]);
    // The answer: OK, then abi::net's records.
    let one = hand::Addressing { mode: hand::ADDRESSING_DHCP, card: hand::CARD_FIXED, trial_left: 0, name_server: [10, 0, 2, 3], lease_server: [10, 0, 2, 2], lease_seconds: 86400 };
    let two = hand::Addressing { mode: hand::ADDRESSING_MANUAL, card: hand::CARD_WIFI, trial_left: 17, name_server: [0; 4], lease_server: [0; 4], lease_seconds: 0 };
    let mut message = std::vec![hand::OK];
    message.extend_from_slice(&one.to_bytes());
    message.extend_from_slice(&two.to_bytes());
    let described = net::AddressingDescribed::decode(&message).unwrap();
    assert_eq!(described.interfaces.len(), 2 * hand::Addressing::SIZE);
    assert_eq!(hand::Addressing::from_bytes(&described.interfaces[..hand::Addressing::SIZE]), Some(one));
    assert_eq!(hand::Addressing::from_bytes(&described.interfaces[hand::Addressing::SIZE..]), Some(two));
    // Not one: a mode unknown, a record cut short.
    let mut bad = two.to_bytes();
    bad[0] = 2;
    assert_eq!(hand::Addressing::from_bytes(&bad), None);
    let mut bad = two.to_bytes();
    bad[1] = 3;
    assert_eq!(hand::Addressing::from_bytes(&bad), None);
    assert_eq!(hand::Addressing::from_bytes(&two.to_bytes()[1..]), None);
}
