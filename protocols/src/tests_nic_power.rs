//! K152: the network card and power protocols, described in idl/nic.idl
//! and idl/power.idl, written out the same bytes as abi::nic and
//! abi::power and the programs that speak them (user/src/nic.rs,
//! user/src/nic_service.rs, user/src/bin/power.rs, user/src/bin/init.rs).

extern crate std;

use crate::{nic, power};

#[test]
fn the_card_requests_are_abis() {
    let mut out = [0u8; 64];
    // The first bytes, every one.
    assert_eq!(nic::Info::OP, abi::nic::INFO);
    assert_eq!(nic::Part::OP, abi::nic::PART);
    assert_eq!(nic::Last::OP, abi::nic::LAST);
    assert_eq!(nic::Listen::OP, abi::nic::LISTEN);
    assert_eq!(nic::Stats::OP, abi::nic::STATS);
    assert_eq!(nic::Stall::OP, abi::nic::STALL);
    assert_eq!(nic::DropFrame::OP, abi::nic::DROP);
    assert_eq!(nic::Crash::OP, abi::nic::CRASH);
    assert_eq!(nic::Hint::OP, abi::nic::HINT);
    assert_eq!(nic::Checked::OP, abi::nic::CHECKED);
    assert_eq!(nic::ListenRing::OP, abi::nic::LISTEN_RING);
    assert_eq!(nic::RingReady::OP, abi::nic::RING_READY);
    assert_eq!(nic::RingSend::OP, abi::nic::RING_SEND);

    // The rings (K54): LISTEN_RING as LISTEN, with the memory as well;
    // the doorbells the byte alone (user/src/nic.rs, nic_service.rs).
    let n = nic::ListenRing { types: &[0x08, 0x00, 0x08, 0x06] }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::LISTEN_RING, 0x08, 0x00, 0x08, 0x06]);
    assert_eq!(nic::ListenRing::HANDLES, 2);
    let n = nic::RingReady.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::RING_READY]);
    let n = nic::RingSend.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::RING_SEND]);
    assert_eq!(nic::RingSend::HANDLES, 0);

    // Info and Stats: the byte alone, with the channel to answer on
    // (user/src/nic.rs: `call(&[nic::INFO])`).
    let n = nic::Info.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::INFO]);
    assert_eq!(nic::Info::HANDLES, 1);
    let n = nic::Stats.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::STATS]);
    assert_eq!(nic::Stats::HANDLES, 1);

    // DropFrame: the byte alone, with no handle.
    let n = nic::DropFrame.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::DROP]);
    assert_eq!(nic::DropFrame::HANDLES, 0);

    // Crash: abi::nic::crash_request's bytes, and what crash_count reads.
    let n = nic::Crash { frames: 3 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &abi::nic::crash_request(3).unwrap());
    assert_eq!(abi::nic::crash_count(&out[..n]), Some(3));
    let n = nic::Crash { frames: abi::nic::CRASH_MAX }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &abi::nic::crash_request(abi::nic::CRASH_MAX).unwrap());
    assert_eq!(nic::Crash::decode(&abi::nic::crash_request(77).unwrap()), Some(nic::Crash { frames: 77 }));

    // Stall: the byte and the ticks, u64 LE (niccheck writes it so;
    // nic_service reads `request[1..9]` of a 9-byte request).
    let mut stall = [0u8; 9];
    stall[0] = abi::nic::STALL;
    stall[1..].copy_from_slice(&250u64.to_le_bytes());
    let n = nic::Stall { ticks: 250 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &stall);

    // Hint: abi::nic::Hint::to_message, and back with from_message.
    let hint = abi::nic::Hint { checksum_start: 0x0122, checksum_offset: 16, segment: 1448 };
    let n = nic::Hint { checksum_start: 0x0122, checksum_offset: 16, segment: 1448 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &hint.to_message());
    assert_eq!(abi::nic::Hint::from_message(&out[..n]), Some(hint));
    assert_eq!(nic::Hint::decode(&hint.to_message()), Some(nic::Hint { checksum_start: 0x0122, checksum_offset: 16, segment: 1448 }));
    assert_eq!(nic::Hint::HANDLES, 0);

    // Listen: the byte, then the types big-endian, with a channel for
    // the frames (user/src/nic.rs: `listen`) - and abi's listen_types
    // reads them back.
    let mut listen = [0u8; 5];
    listen[0] = abi::nic::LISTEN;
    listen[1..3].copy_from_slice(&0x0800u16.to_be_bytes());
    listen[3..5].copy_from_slice(&0x0806u16.to_be_bytes());
    let n = nic::Listen { types: &[0x08, 0x00, 0x08, 0x06] }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &listen);
    let (types, count) = abi::nic::listen_types(&out[1..n]).unwrap();
    assert_eq!(&types[..count], &[0x0800, 0x0806]);
    assert_eq!(nic::Listen::HANDLES, 1);
    let n = nic::Listen { types: &[] }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::LISTEN]);
}

#[test]
fn the_pieces_of_a_frame_are_abis() {
    let mut frame = [0u8; 2500];
    for (n, byte) in frame.iter_mut().enumerate() {
        *byte = n as u8;
    }
    let mut out = [0u8; 2048];
    // Every piece abi::nic::split makes - as user/src/nic.rs and
    // nic_service.rs send them, [op, piece] - is a Part or a Last.
    for length in [0, 1, 14, abi::nic::PIECE_MAX, abi::nic::PIECE_MAX + 1, abi::nic::FRAME_MAX] {
        for (op, piece) in abi::nic::split(&frame[..length]) {
            let mut sent = std::vec![op];
            sent.extend_from_slice(piece);
            let n = if op == abi::nic::LAST {
                nic::Last { bytes: piece }.encode(&mut out).unwrap()
            } else {
                nic::Part { bytes: piece }.encode(&mut out).unwrap()
            };
            assert_eq!(&out[..n], &sent[..]);
            // And the driver's last piece to a listener, CHECKED in
            // place of LAST (nic_service.rs: pass_on).
            if op == abi::nic::LAST {
                sent[0] = abi::nic::CHECKED;
                let n = nic::Checked { bytes: piece }.encode(&mut out).unwrap();
                assert_eq!(&out[..n], &sent[..]);
            }
        }
    }
    // What the written-out code sends, abi's Assembler puts together.
    let mut assembler = abi::nic::Assembler::new();
    let n = nic::Hint { checksum_start: 34, checksum_offset: 6, segment: 0 }.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::More);
    let n = nic::Part { bytes: &frame[..10] }.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::More);
    let n = nic::Checked { bytes: &frame[10..60] }.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::Frame(&frame[..60]));
    assert!(assembler.checked());
    assert_eq!(assembler.hint(), Some(abi::nic::Hint { checksum_start: 34, checksum_offset: 6, segment: 0 }));
    // DropFrame forgets the pieces so far.
    let n = nic::Part { bytes: &frame[..10] }.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::More);
    let n = nic::DropFrame.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::More);
    let n = nic::Last { bytes: &frame[..20] }.encode(&mut out).unwrap();
    assert_eq!(assembler.feed(&out[..n]), abi::nic::Fed::Frame(&frame[..20]));
}

#[test]
fn the_card_replies_are_the_drivers() {
    let mut out = [0u8; 64];
    // Info's answer, as nic_service.rs writes it: OK, the address, the
    // link, the offloads - 1 + INFO_SIZE bytes.
    let address = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    let mut reply = [0u8; 1 + abi::nic::INFO_SIZE];
    reply[0] = abi::nic::OK;
    reply[1..=abi::nic::ADDRESS].copy_from_slice(&address);
    reply[1 + abi::nic::ADDRESS] = 1;
    reply[2 + abi::nic::ADDRESS] = abi::nic::OFFLOAD_CHECKSUM | abi::nic::OFFLOAD_SEGMENT;
    let info = nic::InfoAnswer {
        status: abi::nic::OK,
        address0: 0x52,
        address1: 0x54,
        address2: 0x00,
        address3: 0x12,
        address4: 0x34,
        address5: 0x56,
        link_up: 1,
        offloads: abi::nic::OFFLOAD_CHECKSUM | abi::nic::OFFLOAD_SEGMENT,
    };
    let n = info.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &reply);
    assert_eq!(nic::InfoAnswer::decode(&reply), Some(info));

    // Stats' answer: OK, then abi::nic::Stats::to_bytes.
    let stats = abi::nic::Stats { received: 1, delivered: 2, not_ours: 3, dropped: 4, sent: 5, refused: u64::MAX };
    let mut reply = std::vec![abi::nic::OK];
    reply.extend_from_slice(&stats.to_bytes());
    let answer = nic::StatsAnswer { status: abi::nic::OK, received: 1, delivered: 2, not_ours: 3, dropped: 4, sent: 5, refused: u64::MAX };
    let n = answer.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &reply[..]);
    assert_eq!(abi::nic::Stats::from_bytes(&out[1..n]), Some(stats));

    // Stall's, Crash's and an unknown request's: the status alone.
    let n = nic::Answer { status: abi::nic::OK }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::OK]);
    let n = nic::Answer { status: abi::nic::BAD_REQUEST }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::nic::BAD_REQUEST]);
}

#[test]
fn the_power_messages_are_abis() {
    let mut out = [0u8; 64];
    // init sends the one byte (init.rs: `send(power, &[action])`); power
    // sends the button the same way.
    assert_eq!((power::Off::OP, power::Reset::OP, power::Button::OP), (abi::power::OFF, abi::power::RESET, abi::power::BUTTON));
    // battery-2: the unasked messages of lid-1 and suspend-1, and the
    // battery's request and answer.
    assert_eq!((power::Hibernate::OP, power::Woke::OP, power::Battery::OP, power::Batteries::OP), (abi::power::HIBERNATE, abi::power::WOKE, abi::power::BATTERY, abi::power::BATTERIES));
    let answer = power::Batteries { source: 2, count: 1, percent: 66, state: 1, rate_mw: 10000, minutes: 180 };
    let n = answer.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[7, 2, 1, 66, 1, 0x10, 0x27, 0, 0, 180, 0, 0, 0]);
    assert_eq!(power::Batteries::decode(&out[..n]), Some(answer));
    // K159: a watcher's channel, passed on by init with its one handle;
    // and what power tells on it.
    assert_eq!((power::Watch::OP, power::Watch::HANDLES, power::Event::OP), (abi::power::WATCH, 1, abi::power::EVENT));
    let n = power::Watch.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::WATCH]);
    let event = power::Event { kind: abi::power::EVENT_LID, value: 0, text: "lid closed" };
    let n = event.encode(&mut out).unwrap();
    assert_eq!(&out[..6], &[abi::power::EVENT, abi::power::EVENT_LID, 0, 0, 0, 0]);
    assert_eq!(power::Event::decode(&out[..n]), Some(event));
    // The text is the rest of the message: only a message cut before it
    // is not an Event.
    assert_eq!(power::Event::decode(&out[..5]), None, "cut short");
    // suspend-3 (K158): a watcher's HOLD, with its name, and its READY.
    assert_eq!((power::Hold::OP, power::Ready::OP), (abi::power::HOLD, abi::power::READY));
    let n = power::Hold { name: "desktop" }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], b"\x0adesktop");
    assert_eq!(power::Hold::decode(&out[..n]), Some(power::Hold { name: "desktop" }));
    let n = power::Ready.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::READY]);
    let n = power::Off.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::OFF]);
    let n = power::Reset.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::RESET]);
    let n = power::Button.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::BUTTON]);
    assert_eq!((power::Off::HANDLES, power::Reset::HANDLES, power::Button::HANDLES), (0, 0, 0));

    // What power answers when it could not: the reason's bytes alone.
    let n = power::Failed { why: "the firmware refused" }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], b"the firmware refused");
}

#[test]
fn the_thermal_request_and_its_answer_are_what_power_and_sysinfo_send() {
    // sysinfo-thermal-1 (K243): sysinfo sends THERMAL's one byte with its
    // answer channel (sysinfo.rs: `send(watch, &[THERMAL], &[theirs])`),
    // and power answers acpi_thermal::encode_zones's bytes as they are.
    let mut out = [0u8; 64];
    assert_eq!((power::Thermal::OP, power::Thermal::HANDLES, power::ThermalZones::HANDLES), (abi::power::THERMAL, 1, 0));
    let n = power::Thermal.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::THERMAL]);
    assert_eq!(power::Thermal::decode(&out[..n]), Some(power::Thermal));
    assert_eq!(power::Thermal::decode(&[abi::power::I2C_HID]), None, "another request");
    assert_eq!(power::Thermal::decode(&[abi::power::THERMAL, 0]), None, "a byte too many");
    // One zone, "TZ0", at 70.0 °C (3432), critical 100.0 °C (3732), no
    // _HOT or _PSV: the bytes are the whole message, no length before.
    let zones = [1, 3, b'T', b'Z', b'0', 0x68, 0x0D, 0, 0, 0x94, 0x0E, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    let n = power::ThermalZones { zones: &zones }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &zones);
    assert_eq!(power::ThermalZones::decode(&zones), Some(power::ThermalZones { zones: &zones }));
    // No zone, or no ACPI: the count alone.
    assert_eq!(power::ThermalZones::decode(&[0]), Some(power::ThermalZones { zones: &[0] }));
}

#[test]
fn the_savings_request_and_its_answer_are_what_power_and_energy_send() {
    // m7-power-1 (K247): energy sends SAVINGS's one byte with its answer
    // channel, and power answers devices::savings's lines as they are.
    let mut out = [0u8; 64];
    assert_eq!((power::Savings::OP, power::Savings::HANDLES, power::SavingsLines::HANDLES), (abi::power::SAVINGS, 1, 0));
    let n = power::Savings.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[abi::power::SAVINGS]);
    assert_eq!(power::Request::decode(&out[..n]), Some(power::Request::Savings(power::Savings)));
    assert_eq!(power::Savings::decode(&[abi::power::THERMAL]), None, "another request");
    let lines = b"idle states: none\n";
    let n = power::SavingsLines { lines }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], lines, "the lines are the whole message, no length before");
    assert_eq!(power::SavingsLines::decode(b""), Some(power::SavingsLines { lines: b"" }));
}

#[test]
fn the_power_description_is_abis_power_info() {
    let mut out = [0u8; 64];
    let infos = [
        abi::PowerInfo {
            kind: abi::power::ACPI,
            dsdt: 0x7FE0_1234,
            dsdt_length: 0x2345,
            pm1a_control: 0x604,
            pm1b_control: 0,
            pm1_control_length: 2,
            smi_command: 0xB2,
            acpi_enable: 0xF1,
            reset_port: 0xCF9,
            reset_value: 0x06,
            reset_from_fadt: false,
            pm1a_event: 0x600,
            pm1b_event: 0x0A00,
            pm1_event_length: 4,
            sci: 9,
            gpe0_block: 0x1880,
            gpe0_length: 32,
            gpe1_block: 0,
            gpe1_length: 0,
            gpe1_base: 0,
            ec_data: 0x62,
            ec_command: 0x66,
            ssdts: 2,
        },
        abi::PowerInfo { kind: abi::power::PSCI, reset_from_fadt: true, ..abi::PowerInfo::default() },
    ];
    for info in infos {
        let description = power::Description {
            kind: info.kind,
            dsdt: info.dsdt,
            dsdt_length: info.dsdt_length,
            pm1a_control: info.pm1a_control,
            pm1b_control: info.pm1b_control,
            pm1_control_length: info.pm1_control_length,
            smi_command: info.smi_command,
            acpi_enable: info.acpi_enable,
            reset_port: info.reset_port,
            reset_value: info.reset_value,
            reset_from_fadt: u8::from(info.reset_from_fadt),
            pm1a_event: info.pm1a_event,
            pm1b_event: info.pm1b_event,
            pm1_event_length: info.pm1_event_length,
            sci: info.sci,
            gpe0_block: info.gpe0_block,
            gpe0_length: info.gpe0_length,
            gpe1_block: info.gpe1_block,
            gpe1_length: info.gpe1_length,
            gpe1_base: info.gpe1_base,
            ec_data: info.ec_data,
            ec_command: info.ec_command,
            ssdts: info.ssdts,
        };
        let n = description.encode(&mut out).unwrap();
        assert_eq!(n, abi::PowerInfo::SIZE);
        assert_eq!(&out[..n], &info.to_bytes());
        assert_eq!(abi::PowerInfo::from_bytes(&out[..n]), Some(info));
        assert_eq!(power::Description::decode(&info.to_bytes()), Some(description));
    }
}
