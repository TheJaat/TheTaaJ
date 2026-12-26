//! AML assembled by hand (as `iasl` would compile the ASL in each
//! comment), and QEMU's own tables.

use crate::eval::{Host, Interpreter, Object};
use crate::resource::{self, AddressKind, Resource};
use crate::{eisa_id, space, Error};
use std::collections::BTreeMap;
use std::string::String;
use std::vec::Vec;

// A small assembler.

/// A PkgLength and what it covers (the length counts itself).
fn pkg(body: &[u8]) -> Vec<u8> {
    let mut out = pkg_value_for(body.len(), true);
    out.extend_from_slice(body);
    out
}

/// PkgLength encoding of `n` - plus its own bytes if `counting`.
fn pkg_value_for(n: usize, counting: bool) -> Vec<u8> {
    for size in 1..=4usize {
        let total = n + if counting { size } else { 0 };
        let fits = if size == 1 { total < 0x40 } else { total < 1 << (4 + 8 * (size - 1)) };
        if fits {
            if size == 1 {
                return vec![total as u8];
            }
            let mut out = vec![((size - 1) << 6) as u8 | (total & 0xF) as u8];
            for k in 1..size {
                out.push((total >> (4 + 8 * (k - 1))) as u8);
            }
            return out;
        }
    }
    panic!("too long")
}

fn seg(s: &str) -> [u8; 4] {
    let mut out = *b"____";
    out[..s.len()].copy_from_slice(s.as_bytes());
    out
}

fn nm(path: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = path;
    if let Some(r) = rest.strip_prefix('\\') {
        out.push(b'\\');
        rest = r;
    }
    while let Some(r) = rest.strip_prefix('^') {
        out.push(b'^');
        rest = r;
    }
    let segs: Vec<&str> = rest.split('.').filter(|s| !s.is_empty()).collect();
    match segs.len() {
        0 => out.push(0),
        1 => {}
        2 => out.push(0x2E),
        n => {
            out.push(0x2F);
            out.push(n as u8);
        }
    }
    for s in segs {
        out.extend_from_slice(&seg(s));
    }
    out
}

fn int(v: u64) -> Vec<u8> {
    match v {
        0 => vec![0],
        1 => vec![1],
        2..=0xFF => vec![0x0A, v as u8],
        0x100..=0xFFFF => [vec![0x0B], (v as u16).to_le_bytes().to_vec()].concat(),
        0x1_0000..=0xFFFF_FFFF => [vec![0x0C], (v as u32).to_le_bytes().to_vec()].concat(),
        _ => [vec![0x0E], v.to_le_bytes().to_vec()].concat(),
    }
}

fn string(s: &str) -> Vec<u8> {
    [vec![0x0D], s.as_bytes().to_vec(), vec![0]].concat()
}

fn buffer(bytes: &[u8]) -> Vec<u8> {
    [vec![0x11], pkg(&[int(bytes.len() as u64), bytes.to_vec()].concat())].concat()
}

/// Package (count) { items } - fewer items than its count: the rest
/// uninitialized.
fn package(count: u8, items: &[Vec<u8>]) -> Vec<u8> {
    [vec![0x12], pkg(&[vec![count], items.concat()].concat())].concat()
}

fn name(n: &str, value: Vec<u8>) -> Vec<u8> {
    [vec![0x08], nm(n), value].concat()
}

fn scope(n: &str, body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0x10], pkg(&[nm(n), body.concat()].concat())].concat()
}

fn device(n: &str, body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0x5B, 0x82], pkg(&[nm(n), body.concat()].concat())].concat()
}

fn method(n: &str, args: u8, body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0x14], pkg(&[nm(n), vec![args], body.concat()].concat())].concat()
}

fn if_(cond: Vec<u8>, body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0xA0], pkg(&[cond, body.concat()].concat())].concat()
}

fn else_(body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0xA1], pkg(&body.concat())].concat()
}

fn while_(cond: Vec<u8>, body: &[Vec<u8>]) -> Vec<u8> {
    [vec![0xA2], pkg(&[cond, body.concat()].concat())].concat()
}

fn ret(v: Vec<u8>) -> Vec<u8> {
    [vec![0xA4], v].concat()
}

fn store(v: Vec<u8>, target: Vec<u8>) -> Vec<u8> {
    [vec![0x70], v, target].concat()
}

fn op(code: u8, operands: &[Vec<u8>]) -> Vec<u8> {
    [vec![code], operands.concat()].concat()
}

fn local(n: u8) -> Vec<u8> {
    vec![0x60 + n]
}

fn arg(n: u8) -> Vec<u8> {
    vec![0x68 + n]
}

const NONE: u8 = 0;

fn region(n: &str, space: u8, offset: u64, length: u64) -> Vec<u8> {
    [vec![0x5B, 0x80], nm(n), vec![space], int(offset), int(length)].concat()
}

/// Field (region, flags) { name, bits; ... } - "" for a gap.
fn field(region: &str, flags: u8, units: &[(&str, usize)]) -> Vec<u8> {
    let mut list = [nm(region), vec![flags]].concat();
    for (n, bits) in units {
        if n.is_empty() {
            list.push(0);
        } else {
            list.extend_from_slice(&seg(n));
        }
        list.extend_from_slice(&pkg_value_for(*bits, false));
    }
    [vec![0x5B, 0x81], pkg(&list)].concat()
}

/// EISAID ("PNP0C50") as the integer `iasl` makes of it.
fn eisa(text: &str) -> u64 {
    let b = text.as_bytes();
    let c = |i: usize| u32::from(b[i] - b'@') & 0x1F;
    let v = c(0) << 26 | c(1) << 21 | c(2) << 16 | u32::from_str_radix(&text[3..], 16).unwrap();
    u64::from(v.swap_bytes())
}

/// A DSDT of revision 2 around `body`.
fn dsdt(body: &[Vec<u8>]) -> Vec<u8> {
    let body = body.concat();
    let mut t = b"DSDT".to_vec();
    t.extend_from_slice(&((36 + body.len()) as u32).to_le_bytes());
    t.push(2);
    t.push(0);
    t.extend_from_slice(b"TAAJ  TESTTABL");
    t.extend_from_slice(&[1, 0, 0, 0]);
    t.extend_from_slice(b"TAAJ");
    t.extend_from_slice(&[1, 0, 0, 0]);
    t.extend_from_slice(&body);
    let sum = t.iter().fold(0u8, |s, b| s.wrapping_add(*b));
    t[9] = 0u8.wrapping_sub(sum);
    t
}

/// A machine: memory, ports and configuration space as maps; every
/// access recorded.
#[derive(Default)]
struct Machine {
    values: BTreeMap<(u8, u64), u64>,
    log: Vec<(char, u8, u64, u8, u64)>,
}

impl Host for Machine {
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, Error> {
        if space == space::EMBEDDED_CONTROL {
            return Err(Error::Host(space));
        }
        let v = *self.values.get(&(space, address)).unwrap_or(&0);
        self.log.push(('r', space, address, bits, v));
        Ok(v)
    }
    fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), Error> {
        self.log.push(('w', space, address, bits, value));
        self.values.insert((space, address), value);
        Ok(())
    }
}

fn loaded(body: &[Vec<u8>]) -> (Interpreter, Machine) {
    let mut aml = Interpreter::new();
    let mut machine = Machine::default();
    aml.load(&dsdt(body), &mut machine).unwrap();
    (aml, machine)
}

#[test]
fn names_scopes_devices_and_methods_are_loaded() {
    // Scope (\_SB) { Device (PCI0) { Name (_HID, EISAID ("PNP0A08")) Name (_ADR, 0)
    //   Method (_STA) { Return (0x0F) } } }  Name (\VER, "1.0")
    let (mut aml, mut m) = loaded(&[
        scope("\\_SB", &[device("PCI0", &[name("_HID", int(eisa("PNP0A08"))), name("_ADR", int(0)), method("_STA", 0, &[ret(int(0x0F))])])]),
        name("\\VER", string("1.0")),
    ]);
    assert!(matches!(aml.get("\\_SB_.PCI0"), Some(Object::Device)));
    assert_eq!(aml.evaluate("\\_SB_.PCI0._STA", &[], &mut m), Ok(Object::Integer(0x0F)));
    assert_eq!(aml.evaluate("\\_SB_.PCI0._HID", &[], &mut m), Ok(Object::Integer(eisa("PNP0A08"))));
    assert_eq!(eisa_id(eisa("PNP0A08")), "PNP0A08");
    assert_eq!(eisa_id(0x030A_D041), "PNP0A03");
    assert_eq!(aml.evaluate("\\VER_", &[], &mut m), Ok(Object::String("1.0".into())));
    assert_eq!(aml.evaluate("\\NOPE", &[], &mut m), Err(Error::NotFound("\\NOPE".into())));
}

#[test]
fn methods_loop_branch_call_each_other_and_take_arguments() {
    // Method (FACT, 1) { Store (One, Local0) While (LGreater (Arg0, One)) {
    //   Multiply (Local0, Arg0, Local0) Decrement (Arg0) } Return (Local0) }
    // Method (SIGN, 1) { If (LLess (Arg0, 10)) { Return ("small") } Else { Return ("big") } }
    // Method (TWO, 0) { Return (Add (FACT (3), FACT (4))) }  - names searched up the scopes
    let (mut aml, mut m) = loaded(&[
        method("FACT", 1, &[store(int(1), local(0)), while_(op(0x94, &[arg(0), int(1)]), &[op(0x77, &[local(0), arg(0), local(0)]), op(0x76, &[arg(0)])]), ret(local(0))]),
        method("SIGN", 1, &[if_(op(0x95, &[arg(0), int(10)]), &[ret(string("small"))]), else_(&[ret(string("big"))])]),
        scope("\\_SB", &[method("TWO", 0, &[ret(op(0x72, &[[nm("FACT"), int(3)].concat(), [nm("FACT"), int(4)].concat(), vec![NONE]]))])]),
    ]);
    assert_eq!(aml.evaluate("\\FACT", &[Object::Integer(10)], &mut m), Ok(Object::Integer(3_628_800)));
    assert_eq!(aml.evaluate("\\SIGN", &[Object::Integer(3)], &mut m), Ok(Object::String("small".into())));
    assert_eq!(aml.evaluate("\\SIGN", &[Object::Integer(30)], &mut m), Ok(Object::String("big".into())));
    assert_eq!(aml.evaluate("\\_SB_.TWO_", &[], &mut m), Ok(Object::Integer(30)));
}

#[test]
fn runaway_firmware_is_stopped_not_waited_for() {
    // Method (SPIN) { While (One) { } }  Method (DEEP) { DEEP () }
    // and a table whose top level loops for ever.
    let (mut aml, mut m) = loaded(&[method("SPIN", 0, &[while_(int(1), &[])]), method("DEEP", 0, &[nm("DEEP")])]);
    let started = std::time::Instant::now();
    assert_eq!(aml.evaluate("\\SPIN", &[], &mut m), Err(Error::Budget));
    assert_eq!(aml.evaluate("\\DEEP", &[], &mut m), Err(Error::Depth));
    let mut other = Interpreter::new();
    assert_eq!(other.load(&dsdt(&[name("FRST", int(1)), while_(int(1), &[])]), &mut m), Err(Error::Budget));
    assert!(other.get("\\FRST").is_some(), "what came before stays loaded");
    // The time is a CPU's: Miri is a thousand times slower (bigendian-aml).
    assert!(cfg!(miri) || started.elapsed().as_secs() < 5, "bounded: {:?}", started.elapsed());
}

#[test]
fn region_fields_are_read_and_written_through_the_host() {
    // OperationRegion (CMOS, SystemIO, 0x70, 2)
    // Field (CMOS, ByteAcc, NoLock, Preserve) { IDX, 8, DAT, 8 }
    // OperationRegion (GPIO, SystemMemory, 0xFED0_0000, 0x10)
    // Field (GPIO, DWordAcc, NoLock, Preserve) { , 4, LOW4, 4, , 20, TOP4, 4 }
    let (mut aml, mut m) = loaded(&[
        region("CMOS", space::SYSTEM_IO, 0x70, 2),
        field("CMOS", 0x01, &[("IDX", 8), ("DAT", 8)]),
        region("GPIO", space::SYSTEM_MEMORY, 0xFED0_0000, 0x10),
        field("GPIO", 0x03, &[("", 4), ("LOW4", 4), ("", 20), ("TOP4", 4)]),
        method("SETL", 1, &[store(arg(0), nm("LOW4"))]),
    ]);
    m.values.insert((space::SYSTEM_IO, 0x71), 0x42);
    assert_eq!(aml.evaluate("\\DAT_", &[], &mut m), Ok(Object::Integer(0x42)));
    assert_eq!(m.log.last(), Some(&('r', space::SYSTEM_IO, 0x71, 8, 0x42)));
    m.values.insert((space::SYSTEM_MEMORY, 0xFED0_0000), 0xA000_000F);
    assert_eq!(aml.evaluate("\\TOP4", &[], &mut m), Ok(Object::Integer(0xA)));
    // A write of 4 bits into a 32-bit unit: the other 28 preserved.
    aml.evaluate("\\SETL", &[Object::Integer(0x5)], &mut m).unwrap();
    assert_eq!(m.values[&(space::SYSTEM_MEMORY, 0xFED0_0000)], 0xA000_005F);
}

#[test]
fn pci_configuration_regions_are_their_devices_and_refused_spaces_said() {
    // Device (PCI0) { Name (_BBN, 0) Device (LPCB) { Name (_ADR, 0x001F0000)
    //   OperationRegion (LPC, PCI_Config, 0x40, 4) Field (LPC, AnyAcc, NoLock, Preserve) { PMBA, 16 } } }
    // OperationRegion (ECRG, EmbeddedControl, 0, 0x10) Field (ECRG, ByteAcc, Lock, Preserve) { BATT, 8 }
    let (mut aml, mut m) = loaded(&[
        device("PCI0", &[name("_BBN", int(0)), device("LPCB", &[name("_ADR", int(0x001F_0000)), region("LPC", space::PCI_CONFIG, 0x40, 4), field("LPC", 0x00, &[("PMBA", 16)])])]),
        region("ECRG", space::EMBEDDED_CONTROL, 0, 0x10),
        field("ECRG", 0x11, &[("BATT", 8)]),
    ]);
    let address = 0x1F << 15 | 0x40;
    m.values.insert((space::PCI_CONFIG, address), 0x01);
    m.values.insert((space::PCI_CONFIG, address + 1), 0x18);
    assert_eq!(aml.evaluate("\\PCI0.LPCB.PMBA", &[], &mut m), Ok(Object::Integer(0x1801)));
    assert_eq!(aml.evaluate("\\BATT", &[], &mut m), Err(Error::Host(space::EMBEDDED_CONTROL)));
}

#[test]
fn buffers_packages_references_and_conversions() {
    // Method (BUFS) { Name (BUF0, Buffer (8) {}) CreateDWordField (BUF0, 4, DW1)
    //   Store (0x12345678, DW1) CreateBitField (BUF0, 0, BIT0) Store (One, BIT0) Return (BUF0) }
    // Method (PKGS) { Store (Package (3) { 1, "two" }, Local0) Store (5, Index (Local0, 2))
    //   Return (Add (DerefOf (Index (Local0, 2)), SizeOf (Local0))) }
    // Method (STRS) { Return (Concatenate ("id ", ToHexString (0x2A))) }
    // Method (REFS) { Store (7, Local1) INCR (RefOf (Local1)) Return (Local1) }
    // Method (INCR, 1) { Increment (Arg0) }
    let (mut aml, mut m) = loaded(&[
        method(
            "BUFS",
            0,
            &[
                name("BUF0", buffer(&[0; 8])),
                op(0x8A, &[nm("BUF0"), int(4), nm("DW1")]),
                store(int(0x1234_5678), nm("DW1")),
                op(0x8D, &[nm("BUF0"), int(0), nm("BIT0")]),
                store(int(1), nm("BIT0")),
                ret(nm("BUF0")),
            ],
        ),
        method(
            "PKGS",
            0,
            &[
                store(package(3, &[int(1), string("two")]), local(0)),
                store(int(5), op(0x88, &[local(0), int(2), vec![NONE]])),
                ret(op(0x72, &[op(0x83, &[op(0x88, &[local(0), int(2), vec![NONE]])]), op(0x87, &[local(0)]), vec![NONE]])),
            ],
        ),
        method("STRS", 0, &[ret(op(0x73, &[string("id "), op(0x98, &[int(0x2A), vec![NONE]]), vec![NONE]]))]),
        method("REFS", 0, &[store(int(7), local(1)), [nm("INCR"), op(0x71, &[local(1)])].concat(), ret(local(1))]),
        method("INCR", 1, &[op(0x75, &[arg(0)])]),
    ]);
    assert_eq!(aml.evaluate("\\BUFS", &[], &mut m), Ok(Object::Buffer(vec![1, 0, 0, 0, 0x78, 0x56, 0x34, 0x12])));
    assert!(aml.get("\\BUFS.BUF0").is_none(), "a method's own names are gone when it ends");
    assert_eq!(aml.evaluate("\\PKGS", &[], &mut m), Ok(Object::Integer(8)));
    assert_eq!(aml.evaluate("\\STRS", &[], &mut m), Ok(Object::String("id 0x2A".into())));
    assert_eq!(aml.evaluate("\\REFS", &[], &mut m), Ok(Object::Integer(8)));
}

#[test]
fn osi_answers_as_windows_does() {
    // If (_OSI ("Windows 2015")) { Name (WIN, One) }  If (_OSI ("Linux")) { Name (LNX, One) }
    let (aml, _) = loaded(&[
        if_([nm("_OSI"), string("Windows 2015")].concat(), &[name("WIN", int(1))]),
        if_([nm("_OSI"), string("Linux")].concat(), &[name("LNX", int(1))]),
    ]);
    assert!(aml.get("\\WIN_").is_some(), "a definition inside a top-level If");
    assert!(aml.get("\\LNX_").is_none());
}

/// I2cSerialBusV2 (0x2C, ControllerInitiated, 400000, AddressingMode7Bit, "\\_SB.PCI0.I2C1")
fn i2c(address: u16, speed: u32, controller: &str) -> Vec<u8> {
    let mut d = vec![0x8E, 0, 0, 2, 0, 1, 0x02, 0, 0, 1, 6, 0];
    d.extend_from_slice(&speed.to_le_bytes());
    d.extend_from_slice(&address.to_le_bytes());
    d.extend_from_slice(controller.as_bytes());
    d.push(0);
    let length = (d.len() - 3) as u16;
    d[1..3].copy_from_slice(&length.to_le_bytes());
    d
}

/// GpioInt (Level, ActiveLow, ExclusiveAndWake, PullUp, 0, "\\_SB.GPO0") { pin }
fn gpio_int(pin: u16, controller: &str) -> Vec<u8> {
    let mut d = vec![0x8C, 0, 0, 1, 0];
    d.extend_from_slice(&[0, 0, 0x0A, 0, 1, 0, 0, 0, 0]); // general flags, int flags, pin config, drive, debounce
    let pins_at = 23u16;
    let name_at = pins_at + 2;
    d.extend_from_slice(&pins_at.to_le_bytes());
    d.push(0);
    d.extend_from_slice(&name_at.to_le_bytes());
    let vendor_at = name_at + controller.len() as u16 + 1;
    d.extend_from_slice(&vendor_at.to_le_bytes());
    d.extend_from_slice(&[0, 0]);
    d.extend_from_slice(&pin.to_le_bytes());
    d.extend_from_slice(controller.as_bytes());
    d.push(0);
    let length = (d.len() - 3) as u16;
    d[1..3].copy_from_slice(&length.to_le_bytes());
    d
}

#[test]
fn devices_are_reported_with_their_resources_and_absent_ones_skipped() {
    // A laptop's touchpad as its firmware says it: Device (TPD0) { Name (_HID, "ELAN0001")
    //   Name (_CID, EISAID ("PNP0C50")) Name (_UID, One) Method (_STA) { Return (0x0F) }
    //   Method (_CRS, 0, Serialized) { Name (SBFB, ResourceTemplate () { I2cSerialBusV2 (0x15, ...) })
    //     Name (SBFI, ResourceTemplate () { GpioInt (...) { 0x55 } }) Return (ConcatenateResTemplate (SBFB, SBFI)) } }
    // and a device switched off, with one inside it.
    let crs_b = [i2c(0x15, 400_000, "\\_SB.PCI0.I2C1"), vec![0x79, 0]].concat();
    let crs_i = [gpio_int(0x55, "\\_SB.GPO0"), vec![0x79, 0]].concat();
    let (mut aml, mut m) = loaded(&[scope(
        "\\_SB",
        &[
            device(
                "TPD0",
                &[
                    name("_HID", string("ELAN0001")),
                    name("_CID", int(eisa("PNP0C50"))),
                    name("_UID", int(1)),
                    method("_STA", 0, &[ret(int(0x0F))]),
                    method("_CRS", 8, &[name("SBFB", buffer(&crs_b)), name("SBFI", buffer(&crs_i)), ret(op(0x84, &[nm("SBFB"), nm("SBFI"), vec![NONE]]))]),
                ],
            ),
            device("OFF0", &[method("_STA", 0, &[ret(int(0))]), device("CHLD", &[name("_HID", string("NOTSEEN0"))])]),
        ],
    )]);
    let devices = aml.devices(&mut m);
    let paths: Vec<&str> = devices.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, ["\\_SB_.OFF0", "\\_SB_.TPD0"]);
    let tpd = &devices[1];
    assert_eq!((tpd.hid.as_deref(), tpd.cids.as_slice(), tpd.uid.as_deref(), tpd.status), (Some("ELAN0001"), &["PNP0C50".to_string()][..], Some("1"), 0xF));
    assert_eq!(
        tpd.resources,
        vec![
            Resource::I2c { address: 0x15, ten_bit: false, speed: 400_000, controller: "\\_SB.PCI0.I2C1".into() },
            Resource::Gpio { interrupt: true, pins: vec![0x55], controller: "\\_SB.GPO0".into(), level: true, polarity: 1 },
        ]
    );
    assert!(tpd.problems.is_empty(), "{:?}", tpd.problems);
}

#[test]
fn resource_templates_as_a_pci_root_and_the_isa_devices_give_them() {
    let mut t = Vec::new();
    // WordBusNumber 0-0xFF, 256 buses.
    t.extend_from_slice(&[0x88, 0x0D, 0, 2, 0x0C, 0, 0, 0, 0, 0, 0xFF, 0, 0, 0, 0, 1]);
    // DWordMemory 0x8000_0000 - 0xDFFF_FFFF.
    t.extend_from_slice(&[0x87, 0x17, 0, 0, 0x0C, 0x03]);
    for v in [0u32, 0x8000_0000, 0xDFFF_FFFF, 0, 0x6000_0000] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    // IO (Decode16, 0x60, 0x60, 1, 1), IRQNoFlags () {1}, FixedIO (0x80, 1),
    // Memory32Fixed (ReadWrite, 0xFED00000, 0x400), Interrupt (...) { 0x21 }
    t.extend_from_slice(&[0x47, 1, 0x60, 0, 0x60, 0, 1, 1, 0x22, 0x02, 0x00, 0x4B, 0x80, 0, 1]);
    t.extend_from_slice(&[0x86, 9, 0, 1, 0, 0, 0xD0, 0xFE, 0, 4, 0, 0]);
    t.extend_from_slice(&[0x89, 6, 0, 0x01, 1, 0x21, 0, 0, 0]);
    t.extend_from_slice(&[0x79, 0]);
    let r = resource::parse(&t).unwrap();
    assert_eq!(r[0], Resource::Address { kind: AddressKind::BusNumbers, min: 0, max: 0xFF, translation: 0, length: 0x100 });
    assert_eq!(r[1], Resource::Address { kind: AddressKind::Memory, min: 0x8000_0000, max: 0xDFFF_FFFF, translation: 0, length: 0x6000_0000 });
    assert_eq!(r[2], Resource::Io { min: 0x60, max: 0x60, align: 1, length: 1 });
    assert_eq!(r[3], Resource::Irq { lines: vec![1], level: false, active_low: false, shared: false });
    assert_eq!(r[4], Resource::FixedIo { base: 0x80, length: 1 });
    assert_eq!(r[5], Resource::Memory { base: 0xFED0_0000, length: 0x400, writable: true });
    assert_eq!(r[6], Resource::Irq { lines: vec![0x21], level: true, active_low: false, shared: false });
    assert_eq!(r.len(), 7);
    assert_eq!(resource::parse(&[0x47, 1, 0x60]), Err(Error::Truncated));
}

#[test]
fn bad_tables_are_refused_and_a_broken_one_keeps_what_came_before() {
    let mut m = Machine::default();
    let mut aml = Interpreter::new();
    let mut t = dsdt(&[name("GOOD", int(1))]);
    t[9] = t[9].wrapping_add(1);
    assert_eq!(aml.load(&t, &mut m), Err(Error::BadTable));
    assert_eq!(aml.load(b"FACP", &mut m), Err(Error::BadTable));
    // A name, then a scope whose length runs past the table's end.
    let t = dsdt(&[name("GOOD", int(1)), vec![0x10, 0x3F, b'X', b'_', b'_', b'_']]);
    assert_eq!(aml.load(&t, &mut m), Err(Error::Truncated));
    assert!(aml.get("\\GOOD").is_some());
    // An opcode that does not exist.
    let mut other = Interpreter::new();
    assert_eq!(other.load(&dsdt(&[vec![0x02]]), &mut m), Err(Error::BadOpcode(0x02)));
}

// QEMU's own tables, dumped from a boot (testdata/README).

fn qemu_table(file: &str) -> Vec<u8> {
    std::fs::read(format!("{}/testdata/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn qemus_q35_dsdt_is_loaded_and_its_devices_said() {
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("q35-dsdt.aml"), &mut m).unwrap();
    let devices = aml.devices(&mut m);
    let find = |hid: &str| devices.iter().find(|d| d.hid.as_deref() == Some(hid)).unwrap_or_else(|| panic!("no {hid} in {devices:#?}"));
    let pci = find("PNP0A08");
    assert_eq!(pci.path, "\\_SB_.PCI0");
    assert!(pci.resources.iter().any(|r| matches!(r, Resource::Address { kind: AddressKind::BusNumbers, .. })));
    assert!(pci.resources.iter().any(|r| matches!(r, Resource::Address { kind: AddressKind::Memory, .. })));
    // The keyboard controller's ports, QEMU's firmware configuration
    // device's (0x510), the HPET's memory, the RTC. (No serial port: the
    // table was dumped from a machine with -nodefaults, which has none.)
    assert!(find("PNP0303").resources.contains(&Resource::Io { min: 0x60, max: 0x60, align: 1, length: 1 }));
    assert!(find("QEMU0002").resources.iter().any(|r| matches!(r, Resource::Io { min: 0x510, .. })));
    // The HPET's _STA reads its own registers (an operation region in
    // system memory): all zeros here, so it says "not there" and its
    // resources are not asked for; given a vendor and a period, as the
    // real one has, it is there, with its memory.
    assert_eq!(find("PNP0103").status, 0);
    m.values.insert((space::SYSTEM_MEMORY, 0xFED0_0000), 0x8086_A201);
    m.values.insert((space::SYSTEM_MEMORY, 0xFED0_0004), 10_000_000);
    let again = aml.devices(&mut m);
    let hpet = again.iter().find(|d| d.hid.as_deref() == Some("PNP0103")).unwrap();
    assert_eq!(hpet.status, 0xF);
    assert!(hpet.resources.iter().any(|r| matches!(r, Resource::Memory { base: 0xFED0_0000, .. })), "{:?}", hpet.resources);
    assert!(find("PNP0B00").resources.iter().any(|r| matches!(r, Resource::Io { min: 0x70, .. })));
    // Every device evaluated without a problem, the PCI links' _STA and
    // _CRS methods (which read their routing registers) included.
    for d in &devices {
        assert!(d.problems.is_empty(), "{}: {:?}", d.path, d.problems);
    }
    assert!(devices.len() >= 20, "{}", devices.len());
}

#[test]
fn qemus_virt_dsdt_is_loaded_and_its_devices_said() {
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("virt-dsdt.aml"), &mut m).unwrap();
    let devices = aml.devices(&mut m);
    for d in &devices {
        assert!(d.problems.is_empty(), "{}: {:?}", d.path, d.problems);
    }
    let uart = devices.iter().find(|d| d.hid.as_deref() == Some("ARMH0011")).expect("the PL011");
    assert!(uart.resources.iter().any(|r| matches!(r, Resource::Memory { base: 0x0900_0000, .. })));
    assert!(devices.iter().any(|d| d.hid.as_deref() == Some("PNP0A08")));
    assert!(devices.iter().filter(|d| d.hid.as_deref() == Some("LNRO0005")).count() >= 32, "the virtio-mmio slots");
}

#[test]
fn names_are_printed_and_paths_walked() {
    use crate::name;
    assert_eq!(name::parent("\\_SB_.PCI0"), Some("\\_SB_".into()));
    assert_eq!(name::parent("\\_SB_"), Some("\\".into()));
    assert_eq!(name::parent("\\"), None);
    assert_eq!(name::last("\\_SB_.PCI0"), "PCI0");
    assert!(name::is_child("\\_SB_", "\\_SB_.PCI0"));
    let n = crate::name::NameString { root: false, up: 1, segs: vec![*b"LNKA", *b"_STA"] };
    assert_eq!(format!("{n}"), "^LNKA._STA");
    assert_eq!(name::exact("\\_SB_.PCI0", &n), Some("\\_SB_.LNKA._STA".into()));
}

/// K14: QEMU's q35 board routes every slot's pins through its eight
/// GSI links (GSIA-GSIH: global interrupts 16-23, level, active high),
/// once the firmware is told the APIC is used (`\_PIC(1)`).
#[test]
fn qemus_q35_prt_routes_every_slot() {
    use crate::routing;
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("q35-dsdt.aml"), &mut m).unwrap();
    let bridges = routing::routes(&mut aml, &mut m);
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    let root = &bridges[0];
    assert_eq!((root.path.as_str(), root.bus), ("\\_SB_.PCI0", 0));
    let routes = root.routes.as_ref().unwrap();
    // 32 slots, four pins each.
    assert_eq!(routes.len(), 128, "{routes:?}");
    for r in routes {
        assert!((16..=23).contains(&r.gsi), "{r:?}");
        assert!(r.level && !r.active_low, "{r:?}");
    }
    // Every pin of a slot on a different line, and the lines shared out
    // evenly between slots.
    for slot in 0..32u8 {
        let mut gsis: Vec<u32> = (0..4).map(|pin| routing::find(routes, slot, pin).unwrap().gsi).collect();
        gsis.sort();
        gsis.dedup();
        assert_eq!(gsis.len(), 4, "slot {slot}: {gsis:?}");
    }
}

/// K14: QEMU's AArch64 `virt` board wires its PCI slots straight to GIC
/// interrupts: sources 0, the index the interrupt.
#[test]
fn qemus_virt_prt_names_interrupts_directly() {
    use crate::routing;
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("virt-dsdt.aml"), &mut m).unwrap();
    let bridges = routing::routes(&mut aml, &mut m);
    let root = bridges.iter().find(|b| b.routes.is_ok()).unwrap_or_else(|| panic!("{bridges:?}"));
    let routes = root.routes.as_ref().unwrap();
    assert!(!routes.is_empty());
    // The pins rotate over four interrupts from slot to slot.
    let a0 = routing::find(routes, 0, 0).unwrap().gsi;
    let a1 = routing::find(routes, 1, 0).unwrap().gsi;
    let b0 = routing::find(routes, 0, 1).unwrap().gsi;
    assert_ne!(a0, a1);
    assert_ne!(a0, b0);
    let mut all: Vec<u32> = routes.iter().map(|r| r.gsi).collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 4, "{all:?}");
}

/// `_PRT` entries wiring each of `pins` of slot `slot` (0xFFFF: any
/// function) straight to `gsi0 + pin`.
fn prt_entries(slot: u64, pins: &[u64], gsi0: u64) -> Vec<Vec<u8>> {
    pins.iter().map(|&p| package(4, &[int(slot << 16 | 0xFFFF), int(p), int(0), int(gsi0 + p)])).collect()
}

/// K14's bridges: a PC's root complex as many firmwares describe it.
///
///   Device (PCI0) { _HID PNP0A08, _BBN 0,
///     _PRT: slot 1 -> 16-19, slot 0x1C -> 20-23, slot 0x1D -> 24-27
///     Device (RP01) { _ADR 0x001C0000,           // root port 00:1c.0
///       _PRT: slot 0 -> 40-43
///       Device (USP0) { _ADR 0                   // a switch's upstream port
///         Device (DSP2) { _ADR 0x00020000 } } }  // its downstream port 2
///     Device (RP02) { _ADR 0x001C0001 }          // root port 00:1c.1, no _PRT
///     Device (RP03) { _ADR 0x001D0000,           // root port 00:1d.0
///       _PRT: slot 0 pin INTA# only -> 50 } }
fn root_ports() -> (Interpreter, Machine) {
    let root_prt: Vec<Vec<u8>> = [prt_entries(1, &[0, 1, 2, 3], 16), prt_entries(0x1C, &[0, 1, 2, 3], 20), prt_entries(0x1D, &[0, 1, 2, 3], 24)].concat();
    loaded(&[scope(
        "\\_SB_",
        &[device(
            "PCI0",
            &[
                name("_HID", int(eisa("PNP0A08"))),
                name("_BBN", int(0)),
                name("_PRT", package(12, &root_prt)),
                device(
                    "RP01",
                    &[
                        name("_ADR", int(0x001C_0000)),
                        name("_PRT", package(4, &prt_entries(0, &[0, 1, 2, 3], 40))),
                        device("USP0", &[name("_ADR", int(0)), device("DSP2", &[name("_ADR", int(0x0002_0000))])]),
                    ],
                ),
                device("RP02", &[name("_ADR", int(0x001C_0001))]),
                device("RP03", &[name("_ADR", int(0x001D_0000)), name("_PRT", package(1, &prt_entries(0, &[0], 50)))]),
            ],
        )],
    )])
}

#[test]
fn a_root_ports_own_prt_routes_what_is_behind_it() {
    use crate::routing::{self, route_path};
    let (mut aml, mut m) = root_ports();
    let bridges = routing::routes(&mut aml, &mut m);
    assert_eq!(bridges.len(), 1, "{bridges:?}");
    let root = &bridges[0];
    assert_eq!(root.routes.as_ref().map(Vec::len), Ok(12));
    // Kept: the two root ports with a _PRT; not RP02, nor the switch's
    // ports (no _PRT at them or below).
    let kept: Vec<(&str, u32, Option<usize>)> = root.below.iter().map(|b| (b.path.as_str(), b.adr, b.routes.as_ref().map(Vec::len))).collect();
    assert_eq!(kept, [("\\_SB_.PCI0.RP01", 0x001C_0000, Some(4)), ("\\_SB_.PCI0.RP03", 0x001D_0000, Some(1))]);
    assert!(root.below.iter().all(|b| b.below.is_empty()), "{:?}", root.below);
    let gsi = |path: &[(u8, u8)], device: u8, pin: u8| route_path(&bridges, 0, path, device, pin).map(|(r, _)| r.gsi);
    let by = |path: &[(u8, u8)], device: u8, pin: u8| route_path(&bridges, 0, path, device, pin).and_then(|(_, by)| by);
    // On the root bus: the root's _PRT, as before.
    assert_eq!(gsi(&[], 1, 2), Some(18));
    // Behind RP01: its own _PRT, not the swizzle (which would give the
    // root's slot 0x1C pin 1 + 0 = 21).
    assert_eq!(gsi(&[(0x1C, 0)], 0, 1), Some(41));
    // Behind the switch below RP01: swizzled through the downstream port
    // (slot 2: INTA# becomes INTC#) and the upstream port (slot 0), then
    // RP01's _PRT for its slot 0's INTC#.
    assert_eq!(gsi(&[(0x1C, 0), (0, 0), (2, 0)], 0, 0), Some(42));
    // Which table said: RP01's, RP03's for INTA# only, else the root's.
    assert_eq!(by(&[(0x1C, 0), (0, 0), (2, 0)], 0, 0), Some("\\_SB_.PCI0.RP01"));
    assert_eq!(by(&[(0x1D, 0)], 0, 0), Some("\\_SB_.PCI0.RP03"));
    assert_eq!(by(&[(0x1D, 0)], 0, 1), None);
    assert_eq!(by(&[], 1, 2), None);
    // Behind RP02, which has no _PRT: swizzled to the root (slot 0x1C,
    // INTB# stays INTB# from slot 0) - the root's 21.
    assert_eq!(gsi(&[(0x1C, 1)], 0, 1), Some(21));
    // Behind RP03, whose _PRT has INTA# only: INTA# from it, INTB#
    // swizzled on to the root (slot 0x1D INTB#: 25), as Linux does.
    assert_eq!(gsi(&[(0x1D, 0)], 0, 0), Some(50));
    assert_eq!(gsi(&[(0x1D, 0)], 0, 1), Some(25));
    // A bridge the namespace does not name, in root slot 1: swizzled
    // through (from its slot 2, INTA# becomes INTC#), then the root's
    // slot 1 INTC#.
    assert_eq!(gsi(&[(1, 0)], 2, 0), Some(18));
    // A slot the root's _PRT does not have, and a bus no root bridge has.
    assert_eq!(gsi(&[(3, 0)], 0, 0), None);
    assert_eq!(route_path(&bridges, 7, &[], 1, 0), None);
}

/// The PC board QEMU gives (q35) names devices below its root but no
/// bridge with a _PRT: nothing kept below, and every route as before.
#[test]
fn qemus_q35_has_no_bridge_prt() {
    use crate::routing::{self, route_path};
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("q35-dsdt.aml"), &mut m).unwrap();
    let bridges = routing::routes(&mut aml, &mut m);
    assert!(bridges[0].below.is_empty(), "{:?}", bridges[0].below);
    let routes = bridges[0].routes.as_ref().unwrap();
    for slot in 0..32u8 {
        for pin in 0..4u8 {
            let plain = |path: &[(u8, u8)]| route_path(&bridges, 0, path, slot, pin).map(|(route, by)| (route, by.map(String::from)));
            assert_eq!(plain(&[]), routing::find(routes, slot, pin).map(|r| (r.clone(), None)));
            // Behind an unnamed bridge in slot 4: the swizzle, then the root's.
            let at_root = routing::find(routes, 4, routing::swizzle(slot, pin));
            assert_eq!(plain(&[(4, 0)]), at_root.map(|r| (r.clone(), None)));
        }
    }
}

/// prt-test.sh's third boot: q35 with `tools/prt-ssdt.py`'s SSDT, which
/// gives the bridge in slot 8 a `_PRT` of its own. Every slot and pin
/// behind it is then routed by that `_PRT` - and exactly where q35's
/// wiring takes it, the swizzle to the root's slot 8 (the same GSI,
/// trigger and polarity), so the devices behind it work as before.
#[test]
fn qemus_q35_with_the_bridge_ssdt_routes_by_the_bridge() {
    use crate::routing::{self, route_path, swizzle};
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    aml.load(&qemu_table("q35-dsdt.aml"), &mut m).unwrap();
    aml.load(&qemu_table("prt-bridge-ssdt.aml"), &mut m).unwrap();
    let bridges = routing::routes(&mut aml, &mut m);
    let root = &bridges[0];
    let kept: Vec<(&str, u32, Option<usize>)> = root.below.iter().map(|b| (b.path.as_str(), b.adr, b.routes.as_ref().map(Vec::len))).collect();
    assert_eq!(kept, [("\\_SB_.PCI0.PB08", 0x0008_0000, Some(124))]);
    let routes = root.routes.as_ref().unwrap();
    for slot in 1..32u8 {
        for pin in 0..4u8 {
            let (route, by) = route_path(&bridges, 0, &[(8, 0)], slot, pin).unwrap();
            assert_eq!(by, Some("\\_SB_.PCI0.PB08"), "slot {slot} pin {pin}");
            let swizzled = routing::find(routes, 8, swizzle(slot, pin)).unwrap();
            assert_eq!(&route, &routing::Route { device: slot, pin, ..swizzled.clone() }, "slot {slot} pin {pin}");
            assert!(route.level && !route.active_low, "{route:?}");
        }
    }
    // Slot 0 behind it is not in the table: swizzled to the root's.
    assert_eq!(route_path(&bridges, 0, &[(8, 0)], 0, 0).map(|(r, by)| (r.gsi, by)), Some((routing::find(routes, 8, 0).unwrap().gsi, None)));
}

#[test]
fn a_bridge_rotates_pins_by_slot() {
    use crate::routing::swizzle;
    assert_eq!(swizzle(0, 0), 0);
    assert_eq!(swizzle(1, 0), 1);
    assert_eq!(swizzle(3, 2), 1);
    assert_eq!(swizzle(4, 3), 3);
}

// K13, prt-1: links the firmware left unset, set from _PRS by _SRS.

/// An extended interrupt descriptor (`Interrupt (ResourceConsumer,
/// Level, ActiveHigh, Shared) {lines}`, as QEMU's links have) and an
/// End Tag.
fn extended_irq(lines: &[u32]) -> Vec<u8> {
    let mut d = vec![0x89, (2 + 4 * lines.len()) as u8, 0, 0x09, lines.len() as u8];
    for line in lines {
        d.extend_from_slice(&line.to_le_bytes());
    }
    d.extend_from_slice(&[0x79, 0]);
    d
}

/// A link device as QEMU's PIIX board's LNKA-LNKD: its PIRQ register
/// `prq` (a byte of the ISA bridge's configuration space, bit 7 set:
/// disabled) - `_STA` 0x09 when disabled, 0x0B when not; `_CRS` the
/// interrupt descriptor with the register's line in it, or 0 when
/// disabled (QEMU's IQCR); `_SRS` the asked line into the register.
/// Without `_PRS` if `prs` is empty.
fn piix_link(n: &str, uid: u64, prq: &str, prs: &[u32]) -> Vec<u8> {
    let and_target = |a: Vec<u8>, b: Vec<u8>| op(0x7B, &[a, b, vec![NONE]]);
    let mut body = vec![
        name("_HID", int(eisa("PNP0C0F"))),
        name("_UID", int(uid)),
        method("_STA", 0, &[if_(and_target(nm(prq), int(0x80)), &[ret(int(0x09))]), ret(int(0x0B))]),
        method(
            "_CRS",
            0,
            &[
                store(buffer(&extended_irq(&[0])), local(0)),
                op(0x8A, &[local(0), int(5), nm("PRRI")]),
                if_(op(0x95, &[nm(prq), int(0x80)]), &[store(nm(prq), nm("PRRI"))]),
                ret(local(0)),
            ],
        ),
        method("_SRS", 1, &[op(0x8A, &[arg(0), int(5), nm("PRRI")]), store(nm("PRRI"), nm(prq))]),
    ];
    if !prs.is_empty() {
        body.push(name("_PRS", buffer(&extended_irq(prs))));
    }
    device(n, &body)
}

/// `{ slot << 16 | 0xFFFF, pin, link, 0 }`
fn link_entry(slot: u64, pin: u64, link: &str) -> Vec<u8> {
    package(4, &[int(slot << 16 | 0xFFFF), int(pin), nm(link), int(0)])
}

/// The PCI configuration address of the ISA bridge's (00:01.0) byte
/// `offset`, as the interpreter forms it.
fn isa_config(offset: u64) -> u64 {
    1 << 15 | offset
}

/// A PIIX-shaped board: PCI0 with its ISA bridge (PIRQ registers at
/// 0x60-0x63) and LNKA-LNKD on them; `_PRT`: slot 1 INTA# LNKA, INTB#
/// LNKB; slot 2 INTA# LNKB (a link two entries share); slot 3 LNKC;
/// slot 4 LNKD.
fn piix_board(lnkd_prs: &[u32]) -> Vec<Vec<u8>> {
    let prq = |n: u8| format!("\\_SB_.PCI0.ISA_.PRQ{n}");
    vec![scope(
        "\\_SB_",
        &[
            device(
                "PCI0",
                &[
                    name("_HID", int(eisa("PNP0A03"))),
                    name("_ADR", int(0)),
                    name(
                        "_PRT",
                        package(5, &[link_entry(1, 0, "LNKA"), link_entry(1, 1, "LNKB"), link_entry(2, 0, "LNKB"), link_entry(3, 0, "LNKC"), link_entry(4, 0, "LNKD")]),
                    ),
                    device(
                        "ISA_",
                        &[name("_ADR", int(0x0001_0000)), region("PIRQ", space::PCI_CONFIG, 0x60, 4), field("PIRQ", 1, &[("PRQ0", 8), ("PRQ1", 8), ("PRQ2", 8), ("PRQ3", 8)])],
                    ),
                ],
            ),
            piix_link("LNKA", 1, &prq(0), &[5, 10, 11]),
            piix_link("LNKB", 2, &prq(1), &[5, 10, 11]),
            piix_link("LNKC", 3, &prq(2), &[5, 10, 11]),
            piix_link("LNKD", 4, &prq(3), lnkd_prs),
        ],
    )]
}

fn config_writes(m: &Machine) -> Vec<(u64, u64)> {
    m.log.iter().filter(|(kind, sp, ..)| *kind == 'w' && *sp == space::PCI_CONFIG).map(|&(_, _, address, _, value)| (address, value)).collect()
}

/// LNKA, LNKB and LNKD disabled (0x80), LNKC on 11: the three set from
/// {5, 10, 11} - each line's penalty counting the links already on it,
/// LNKC's from the start - with one _SRS each, LNKB's once though two
/// entries name it; LNKC left as it is. Before prt-1, the disabled
/// links' _CRS (line 0) routed their slots to global interrupt 0.
#[test]
fn unset_links_are_set_from_prs_each_once_on_the_least_used_line() {
    use crate::routing;
    let (mut aml, mut m) = loaded(&piix_board(&[5, 10, 11]));
    for (n, value) in [(0, 0x80), (1, 0x80), (2, 11), (3, 0x80)] {
        m.values.insert((space::PCI_CONFIG, isa_config(0x60 + n)), value);
    }
    let bridges = routing::routes(&mut aml, &mut m);
    let routes = bridges[0].routes.as_ref().unwrap_or_else(|e| panic!("{e:?}"));
    let gsi = |slot, pin| routing::find(routes, slot, pin).map(|r| r.gsi);
    // LNKA: 11 has LNKC, so of the free 5 and 10 the last listed, 10.
    // LNKB: 10 and 11 taken, 5. LNKD: one on each, the last, 11.
    assert_eq!([gsi(1, 0), gsi(1, 1), gsi(2, 0), gsi(3, 0), gsi(4, 0)], [Some(10), Some(5), Some(5), Some(11), Some(11)]);
    assert!(routes.iter().all(|r| r.level && !r.active_low), "the descriptor's own signalling: level, active high: {routes:?}");
    assert_eq!(config_writes(&m), vec![(isa_config(0x60), 10), (isa_config(0x61), 5), (isa_config(0x63), 11)], "one _SRS a link set, none for LNKC");
    // And the firmware now says so: set links are not set again.
    let mut again = m;
    again.log.clear();
    let bridges = routing::routes(&mut aml, &mut again);
    assert_eq!(bridges[0].routes.as_ref().map(|r| r.iter().map(|r| r.gsi).collect::<Vec<_>>()), Ok(vec![10, 5, 5, 11, 11]));
    assert!(config_writes(&again).is_empty());
}

/// A disabled link with no _PRS cannot be set: the root's routes fail
/// with that said, rather than route to line 0.
#[test]
fn an_unset_link_without_prs_is_an_error_not_line_0() {
    use crate::routing;
    let (mut aml, mut m) = loaded(&piix_board(&[]));
    for n in 0..4 {
        m.values.insert((space::PCI_CONFIG, isa_config(0x60 + n)), if n == 3 { 0x80 } else { 10 });
    }
    let bridges = routing::routes(&mut aml, &mut m);
    assert_eq!(bridges[0].routes, Err(Error::Type("a link left unset, with no _PRS to set it from")));
    assert!(config_writes(&m).is_empty());
}

/// The _SRS template keeps the _PRS descriptor's form: a legacy IRQ
/// descriptor's mask holding the line alone (flags kept, with or
/// without the flags byte), an extended one's line alone (its resource
/// source left out); None for a line not offered.
#[test]
fn the_srs_template_is_in_the_prs_descriptors_form() {
    // IRQ (Level, ActiveLow, Shared) {3,4,5,7,9,10,11,12}
    let mask: u16 = [3, 4, 5, 7, 9, 10, 11, 12].iter().map(|n| 1u16 << n).sum();
    let small = [vec![0x23], mask.to_le_bytes().to_vec(), vec![0x18, 0x79, 0]].concat();
    assert_eq!(resource::interrupt_template(&small, 11), Ok(Some(vec![0x23, 0x00, 0x08, 0x18, 0x79, 0])));
    assert_eq!(resource::interrupt_template(&small, 6), Ok(None));
    assert_eq!(resource::interrupt_template(&[0x22, 0x20, 0x00, 0x79, 0], 5), Ok(Some(vec![0x22, 0x20, 0x00, 0x79, 0])));
    // An extended descriptor after an I/O port one, with a resource
    // source index and name after its lines.
    let io = [0x47, 0x01, 0x60, 0x00, 0x60, 0x00, 0x01, 0x01];
    let mut extended = vec![0x89, 0, 0, 0x09, 2, 16, 0, 0, 0, 17, 0, 0, 0, 0];
    extended.extend_from_slice(b"\\_SB.LNK\0");
    extended[1] = (extended.len() - 3) as u8;
    let prs = [io.to_vec(), extended, vec![0x79, 0]].concat();
    assert_eq!(resource::interrupt_template(&prs, 17), Ok(Some(vec![0x89, 6, 0, 0x09, 1, 17, 0, 0, 0, 0x79, 0])));
    assert_eq!(resource::interrupt_template(&prs, 18), Ok(None));
    // What it makes reads back as asked.
    let made = resource::interrupt_template(&small, 11).unwrap().unwrap();
    assert_eq!(resource::parse(&made), Ok(vec![Resource::Irq { lines: vec![11], level: true, active_low: true, shared: true }]));
}

#[test]
fn a_buffer_or_a_field_that_runs_past_what_it_may_is_refused() {
    // battery-trip-1's fuzz (acpi_battery): two panics, from a table.
    // Method (BUF0) { Return (Buffer (0x1000) {}) } with the buffer's
    // PkgLength (1) shorter than its size's own term (0x0B 0x00 0x10):
    // the initialiser's slice started after its end.
    let short = [vec![0x11, 0x01, 0x0B, 0x00, 0x10]].concat();
    let mut aml = Interpreter::new();
    let mut m = Machine::default();
    let _ = aml.load(&dsdt(&[method("BUF0", 0, &[ret(short)])]), &mut m);
    assert!(aml.evaluate("\\BUF0", &[], &mut m).is_err());
    // Method (FLD0) { CreateDWordField (Buffer (4) {}, 0x2000000000000000,
    // FLDX) }: the byte index times 8 overflowed.
    let huge = [vec![0x8A], buffer(&[0, 0, 0, 0]), int(1 << 61), nm("FLDX")].concat();
    let (mut aml, mut m) = loaded(&[method("FLD0", 0, &[huge])]);
    assert!(aml.evaluate("\\FLD0", &[], &mut m).is_err());
    // An index just inside: taken (a field past the buffer is the
    // reader's to refuse, as before).
    let fits = [vec![0x8A], buffer(&[0, 0, 0, 0]), int(0), nm("FLDY"), ret(nm("FLDY"))].concat();
    let (mut aml, mut m) = loaded(&[method("FLD1", 0, &[fits])]);
    assert_eq!(aml.evaluate("\\FLD1", &[], &mut m), Ok(Object::Integer(0)));
}

#[test]
fn a_field_of_no_bits_or_past_its_space_is_no_panic() {
    // aml-fuzz-1 (aml_eval): two panics, from a table.
    // OperationRegion (TOP, SystemMemory, 0xFFFFFFFFFFFFFFFF, 0x10)
    // Field (TOP, ByteAcc, NoLock, Preserve) { , 8, PAST, 8 }: the
    // region's offset plus the field's byte overflowed.
    let (mut aml, mut m) = loaded(&[
        region("TOP_", space::SYSTEM_MEMORY, u64::MAX, 0x10),
        field("TOP_", 0x01, &[("", 8), ("PAST", 8)]),
        method("SETP", 1, &[store(arg(0), nm("PAST"))]),
    ]);
    assert!(aml.evaluate("\\PAST", &[], &mut m).is_err());
    assert!(aml.evaluate("\\SETP", &[Object::Integer(1)], &mut m).is_err());
    assert!(m.log.is_empty(), "nothing read or written: {:?}", m.log);
    // Field (CMOS, ByteAcc, NoLock, Preserve) { NONE, 0, NEXT, 8 }: a
    // field of no bits - `bits - 1` overflowed. It reads as nothing and
    // writes nothing; the field after it is where it was.
    let (mut aml, mut m) = loaded(&[
        region("CMOS", space::SYSTEM_IO, 0x70, 2),
        field("CMOS", 0x01, &[("NONE", 0), ("NEXT", 8)]),
        method("SETN", 1, &[store(arg(0), nm("NONE"))]),
    ]);
    assert_eq!(aml.evaluate("\\NONE", &[], &mut m), Ok(Object::Integer(0)));
    aml.evaluate("\\SETN", &[Object::Integer(0xFF)], &mut m).unwrap();
    assert!(m.log.is_empty(), "a field of no bits touched the host: {:?}", m.log);
    m.values.insert((space::SYSTEM_IO, 0x70), 0x42);
    assert_eq!(aml.evaluate("\\NEXT", &[], &mut m), Ok(Object::Integer(0x42)));
}

// K13, k13-pci-1: PCI_Config regions served through configuration
// windows (pci_config), as power serves them.

mod pci_windows {
    use super::*;
    use crate::pci_config::{self, Config, Function, Refused, Windows};

    /// The kernel's side: each function's 256 bytes, and the windows it
    /// made - a handle, its function and the registers it writes. It
    /// checks as device.rs does (alignment, 256 bytes, the range), so a
    /// write the host let through wrongly would show here too.
    #[derive(Default)]
    pub(super) struct Kernel {
        pub space: BTreeMap<Function, [u8; 256]>,
        pub windows: Vec<(u64, Function, u16, u16)>,
        pub writes: Vec<(Function, u16, u8, u32)>,
    }

    impl Config for Kernel {
        fn read(&mut self, window: u64, offset: u16, bytes: u8) -> Option<u32> {
            let &(_, function, ..) = self.windows.iter().find(|w| w.0 == window)?;
            let space = self.space.get(&function)?;
            (offset % u16::from(bytes) == 0 && offset + u16::from(bytes) <= 256).then(|| (0..bytes).fold(0u32, |v, i| v | u32::from(space[usize::from(offset) + usize::from(i)]) << (8 * i)))
        }
        fn write(&mut self, window: u64, offset: u16, bytes: u8, value: u32) -> Option<()> {
            let &(_, function, first, end) = self.windows.iter().find(|w| w.0 == window)?;
            if offset % u16::from(bytes) != 0 || offset < first || offset + u16::from(bytes) > end {
                return None;
            }
            let space = self.space.get_mut(&function)?;
            for i in 0..bytes {
                space[usize::from(offset) + usize::from(i)] = (value >> (8 * i)) as u8;
            }
            self.writes.push((function, offset, bytes, value));
            Some(())
        }
    }

    /// power's machine, for PCI_Config alone: the windows, and every
    /// refusal noted (power says each in its log).
    pub(super) struct Board {
        pub windows: Windows<Kernel>,
        pub refused: Vec<(u64, u8, Option<u64>, Refused)>,
    }

    impl Host for Board {
        fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, Error> {
            if space != space::PCI_CONFIG {
                return Err(Error::Host(space));
            }
            self.windows.read(address, bits).map_err(|why| {
                self.refused.push((address, bits, None, why));
                Error::Host(space)
            })
        }
        fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), Error> {
            if space != space::PCI_CONFIG {
                return Err(Error::Host(space));
            }
            self.windows.write(address, bits, value).map_err(|why| {
                self.refused.push((address, bits, Some(value), why));
                Error::Host(space)
            })
        }
        fn may_write(&mut self, space: u8, address: u64, bits: u8) -> bool {
            space == space::PCI_CONFIG && self.windows.may_write(address, bits)
        }
    }

    const ISA: Function = Function { bus: 0, device: 1, function: 0 };
    const OTHER: Function = Function { bus: 0, device: 2, function: 0 };

    /// A board with ISA's space (and OTHER's) filled with its offsets'
    /// low bytes, and windows on ISA, each (first, last).
    pub(super) fn board(on: Function, windows: &[(u8, u8)]) -> Board {
        let mut kernel = Kernel::default();
        for f in [ISA, OTHER, on] {
            kernel.space.insert(f, core::array::from_fn(|i| i as u8));
        }
        let mut w = Windows::new(kernel);
        for (n, &(first, last)) in windows.iter().enumerate() {
            let handle = 10 + n as u64;
            w.config.windows.push((handle, on, u16::from(first), u16::from(last) + 1));
            w.add(on, first, last, handle).unwrap();
        }
        Board { windows: w, refused: Vec::new() }
    }

    fn at(f: Function, offset: u64) -> u64 {
        f.address() | offset
    }

    /// QEMU's PIIX links on the ISA bridge's PIRQ registers, through a
    /// window on 0x60-0x63: _STA and _CRS read them, routing sets the
    /// unset ones with _SRS - each write the kernel's - and set links
    /// are left alone. The same board with no window: every access
    /// refused, as before k13-pci-1.
    #[test]
    fn links_read_and_set_through_the_isa_bridges_window() {
        use crate::routing;
        let mut aml = Interpreter::new();
        let mut b = board(ISA, &[(0x60, 0x63)]);
        aml.load(&dsdt(&piix_board(&[5, 10, 11])), &mut b).unwrap();
        let space = b.windows.config.space.get_mut(&ISA).unwrap();
        space[0x60..0x64].copy_from_slice(&[0x80, 0x80, 11, 0x80]);
        let bridges = routing::routes(&mut aml, &mut b);
        let routes = bridges[0].routes.as_ref().unwrap_or_else(|e| panic!("{e:?} {:?}", b.refused));
        assert_eq!(routes.iter().map(|r| r.gsi).collect::<Vec<_>>(), vec![10, 5, 5, 11, 11]);
        assert_eq!(b.windows.config.writes, vec![(ISA, 0x60, 1, 10), (ISA, 0x61, 1, 5), (ISA, 0x63, 1, 11)]);
        assert_eq!(&b.windows.config.space[&ISA][0x60..0x64], &[10, 5, 11, 11]);
        assert!(b.windows.reads > 0 && b.windows.writes == 3, "{} reads, {} writes", b.windows.reads, b.windows.writes);
        assert!(b.refused.is_empty(), "{:?}", b.refused);

        // No window: refused, read and written, the kernel never asked.
        let mut aml = Interpreter::new();
        let mut none = board(ISA, &[]);
        aml.load(&dsdt(&piix_board(&[5, 10, 11])), &mut none).unwrap();
        assert!(routing::routes(&mut aml, &mut none)[0].routes.is_err());
        assert!(none.windows.config.writes.is_empty());
        assert!(none.refused.iter().all(|r| r.3 == Refused::NoWindow) && !none.refused.is_empty());
    }

    /// A field across two dwords (DWordAcc, 16 bits from bit 24 of a
    /// region at 0x60: the top byte of 0x60's dword, the low of 0x64's).
    /// Read and written whole where one window covers both; where the
    /// window has only the first dword, the write is refused before
    /// either dword is touched (Host::may_write) - not left half done -
    /// and the read still served (reads reach the whole function).
    #[test]
    fn a_field_across_two_dwords_is_written_whole_or_not_at_all() {
        let body = || {
            dsdt(&[device(
                "PCI0",
                &[
                    name("_BBN", int(0)),
                    device(
                        "ISA_",
                        &[name("_ADR", int(0x0001_0000)), region("CFG", space::PCI_CONFIG, 0x60, 8), field("CFG", 0x03, &[("", 24), ("XDW", 16)]), method("SETX", 1, &[store(arg(0), nm("XDW"))])],
                    ),
                ],
            )])
        };
        let mut aml = Interpreter::new();
        let mut b = board(ISA, &[(0x60, 0x67)]);
        aml.load(&body(), &mut b).unwrap();
        // 0x63 and 0x64 hold 0x63, 0x64.
        assert_eq!(aml.evaluate("\\PCI0.ISA_.XDW_", &[], &mut b), Ok(Object::Integer(0x6463)));
        aml.evaluate("\\PCI0.ISA_.SETX", &[Object::Integer(0xBEEF)], &mut b).unwrap();
        let s = &b.windows.config.space[&ISA];
        assert_eq!(&s[0x60..0x68], &[0x60, 0x61, 0x62, 0xEF, 0xBE, 0x65, 0x66, 0x67], "the other bytes preserved");
        assert_eq!(b.windows.config.writes, vec![(ISA, 0x60, 4, 0xEF62_6160), (ISA, 0x64, 4, 0x6766_65BE)]);

        let mut aml = Interpreter::new();
        let mut half = board(ISA, &[(0x60, 0x63)]);
        aml.load(&body(), &mut half).unwrap();
        assert_eq!(aml.evaluate("\\PCI0.ISA_.XDW_", &[], &mut half), Ok(Object::Integer(0x6463)), "read: the whole function");
        assert_eq!(aml.evaluate("\\PCI0.ISA_.SETX", &[Object::Integer(0xBEEF)], &mut half), Err(Error::Host(space::PCI_CONFIG)));
        assert!(half.windows.config.writes.is_empty(), "nothing written: {:?}", half.windows.config.writes);
        assert_eq!(half.windows.config.space[&ISA][0x63], 0x63);
    }

    /// Never the header: a field on BAR0 (0x10), the command register
    /// (0x04) or a bridge's bus numbers (0x18) is read, never written,
    /// even by a host whose kernel would take it - the window itself
    /// never covers them. Nor another function, nor past 256 bytes.
    #[test]
    fn the_header_other_functions_and_extended_space_are_never_written() {
        let mut aml = Interpreter::new();
        let mut b = board(ISA, &[(0x60, 0x63)]);
        // A kernel that would take anything on ISA: the refusal must be
        // the host's own.
        b.windows.config.windows[0].2 = 0;
        b.windows.config.windows[0].3 = 0x100;
        aml.load(
            &dsdt(&[
                device(
                    "ISA_",
                    &[
                        name("_ADR", int(0x0001_0000)),
                        region("HDR", space::PCI_CONFIG, 0, 0x40),
                        field("HDR", 0x01, &[("", 32), ("CMD", 16), ("", 16 + 64), ("BAR0", 32), ("", 32), ("BUSN", 24)]),
                        region("EXT", space::PCI_CONFIG, 0x100, 4),
                        field("EXT", 0x03, &[("AER", 32)]),
                        region("QW", space::PCI_CONFIG, 0x60, 8),
                        field("QW", 0x04, &[("QWRD", 64)]),
                        method("WBAR", 0, &[store(int(0xFEB0_0000), nm("BAR0"))]),
                        method("WCMD", 0, &[store(int(0), nm("CMD"))]),
                        method("WBUS", 0, &[store(int(0x00_0201), nm("BUSN"))]),
                        method("WEXT", 0, &[store(int(1), nm("AER"))]),
                        method("WQWD", 0, &[store(int(1), nm("QWRD"))]),
                    ],
                ),
                device("OTH_", &[name("_ADR", int(0x0002_0000)), region("PIRQ", space::PCI_CONFIG, 0x60, 4), field("PIRQ", 0x01, &[("PRQ0", 8)]), method("WOTH", 0, &[store(int(5), nm("PRQ0"))])]),
            ]),
            &mut b,
        )
        .unwrap();
        assert_eq!(aml.evaluate("\\ISA_.BAR0", &[], &mut b), Ok(Object::Integer(0x1312_1110)), "the header read");
        for (method, why) in [("\\ISA_.WBAR", Refused::Header), ("\\ISA_.WCMD", Refused::Header), ("\\ISA_.WBUS", Refused::Header), ("\\ISA_.WEXT", Refused::Past), ("\\ISA_.WQWD", Refused::Width), ("\\OTH_.WOTH", Refused::NoWindow)] {
            assert_eq!(aml.evaluate(method, &[], &mut b), Err(Error::Host(space::PCI_CONFIG)), "{method}");
            // Refused ahead (may_write): nothing reached the host's write.
            assert!(b.refused.iter().all(|r| r.2.is_none()), "{method}: {:?}", b.refused);
            let address = match method {
                "\\ISA_.WBAR" => at(ISA, 0x10),
                "\\ISA_.WCMD" => at(ISA, 0x04),
                "\\ISA_.WBUS" => at(ISA, 0x18),
                "\\ISA_.WEXT" => at(ISA, 0x100),
                "\\ISA_.WQWD" => at(ISA, 0x60),
                _ => at(OTHER, 0x60),
            };
            let bits = match method {
                "\\ISA_.WQWD" => 64,
                "\\ISA_.WEXT" | "\\ISA_.WBAR" => 32,
                "\\ISA_.WOTH" | "\\OTH_.WOTH" => 8,
                _ => 8,
            };
            assert_eq!(b.windows.write(address, bits, 0), Err(why), "{method}");
        }
        assert!(b.windows.config.writes.is_empty(), "{:?}", b.windows.config.writes);
        assert_eq!(aml.evaluate("\\ISA_.AER_", &[], &mut b), Err(Error::Host(space::PCI_CONFIG)), "no extended space");
        assert_eq!(aml.evaluate("\\OTH_.PRQ0", &[], &mut b), Err(Error::Host(space::PCI_CONFIG)), "another function, not read");
        assert_eq!(b.refused.iter().map(|r| r.3).collect::<Vec<_>>(), vec![Refused::Past, Refused::NoWindow]);
    }

    /// The checks themselves, one by one: width, alignment, a value
    /// wider than its access, each window's own range (two windows on
    /// one function: a write may not straddle the gap), the kernel's
    /// refusal, and windows that init's message could not honestly
    /// describe.
    #[test]
    fn each_access_is_checked_against_one_window() {
        let mut b = board(ISA, &[(0x60, 0x63), (0x68, 0x6B)]);
        let w = &mut b.windows;
        assert_eq!(w.read(at(ISA, 0x00), 32), Ok(0x0302_0100), "the ids: read");
        assert_eq!(w.read(at(ISA, 0xFC), 32), Ok(0xFFFE_FDFC), "the last dword");
        assert_eq!(w.read(at(ISA, 0x61), 16), Err(Refused::Width), "unaligned");
        assert_eq!(w.read(at(ISA, 0x60), 24), Err(Refused::Width));
        assert_eq!(w.read(at(ISA, 0x60), 64), Err(Refused::Width));
        assert_eq!(w.read(1 << 28 | at(ISA, 0x60), 8), Err(Refused::NoWindow), "a segment above the bus");
        assert_eq!(w.write(at(ISA, 0x60), 8, 0x100), Err(Refused::Width), "a value wider than its access");
        assert_eq!(w.write(at(ISA, 0x63), 8, 1), Ok(()));
        assert_eq!(w.write(at(ISA, 0x68), 32, 0x0B0B_0B0B), Ok(()));
        assert_eq!(w.write(at(ISA, 0x64), 32, 0), Err(Refused::Outside), "between the windows");
        assert_eq!(w.write(at(ISA, 0x5C), 32, 0), Err(Refused::Outside));
        assert_eq!(w.write(at(ISA, 0x6C), 8, 0), Err(Refused::Outside), "just past the second");
        assert_eq!(w.write(at(ISA, 0x3C), 8, 0), Err(Refused::Header), "the interrupt line");
        assert!(w.may_write(at(ISA, 0x62), 16) && !w.may_write(at(ISA, 0x62), 32) && !w.may_write(at(OTHER, 0x60), 8));
        assert_eq!((w.write_refused(at(ISA, 0x64), 32), w.write_refused(at(ISA, 0x10), 32)), (Some(Refused::Outside), Some(Refused::Header)));
        assert_eq!((w.reads, w.writes), (2, 2));
        // The kernel refusing (its window narrower than power was told):
        // said as the kernel's refusal, not counted as done.
        w.config.windows[0].3 = 0x62;
        assert_eq!(w.write(at(ISA, 0x62), 8, 1), Err(Refused::Kernel));
        assert_eq!(w.writes, 2);
        // Windows init's message could not describe honestly.
        assert_eq!(w.add(ISA, 0x3F, 0x43, 1), Err("it starts in the standard header"));
        assert_eq!(w.add(ISA, 0x70, 0x6F, 1), Err("an empty range"));
        assert_eq!(w.add(Function { bus: 0, device: 0x20, function: 0 }, 0x60, 0x63, 1), Err("no such function"));
        for n in 2..pci_config::WINDOWS_MAX {
            w.add(ISA, 0x80, 0x80, n as u64).unwrap();
        }
        assert_eq!(w.add(ISA, 0x80, 0x80, 99), Err("too many windows"));
        assert_eq!(pci_config::describe(at(Function { bus: 2, device: 0x1F, function: 3 }, 0x68), 8), "02:1f.3 +0x68 (8 bits)");
        assert_eq!(pci_config::describe(1 << 28, 8), "0x10000000 (8 bits)");
        // What power's log says of each refusal: each its own words.
        let all = [Refused::NoWindow, Refused::Width, Refused::Past, Refused::Header, Refused::Outside, Refused::Kernel];
        let says: std::collections::BTreeSet<&str> = all.iter().map(|r| r.says()).collect();
        assert_eq!(says.len(), all.len());
        assert!(Refused::Header.says().contains("BARs"));
    }

    /// _REG (PCI_Config, 1) in each device whose PCI_Config region is on
    /// a function with a window - once, though it has two regions - and
    /// not in a device without one (its regions are refused), nor in a
    /// device with a _REG and no PCI_Config region. The firmware's flag
    /// then lets its method read the register it guarded.
    #[test]
    fn reg_is_run_where_the_regions_are_served() {
        let reg = |flag: &str| method("_REG", 2, &[if_(op(0x93, &[arg(0), int(2)]), &[store(arg(1), nm(flag))])]);
        let mut aml = Interpreter::new();
        let mut b = board(ISA, &[(0x60, 0x63)]);
        aml.load(
            &dsdt(&[device(
                "PCI0",
                &[
                    name("_BBN", int(0)),
                    device(
                        "ISA_",
                        &[
                            name("_ADR", int(0x0001_0000)),
                            name("REGF", int(0)),
                            region("PIRQ", space::PCI_CONFIG, 0x60, 4),
                            field("PIRQ", 0x01, &[("PRQ0", 8)]),
                            region("IDS", space::PCI_CONFIG, 0, 4),
                            reg("REGF"),
                            method("RDQ0", 0, &[if_(nm("REGF"), &[ret(nm("PRQ0"))]), ret(int(0xFF))]),
                        ],
                    ),
                    device("OTH_", &[name("_ADR", int(0x0002_0000)), name("REGF", int(0)), region("PIRQ", space::PCI_CONFIG, 0x60, 4), reg("REGF")]),
                    device("NOPC", &[name("_ADR", int(0x0001_0000)), name("REGF", int(0)), reg("REGF")]),
                ],
            )]),
            &mut b,
        )
        .unwrap();
        assert_eq!(aml.evaluate("\\PCI0.ISA_.RDQ0", &[], &mut b), Ok(Object::Integer(0xFF)), "before _REG: the firmware's default");
        let windows = b.windows.windows().to_vec();
        let served = move |f: Function| windows.iter().any(|w| w.function == f);
        let told = pci_config::connect(&mut aml, &mut b, &served);
        assert_eq!(told, vec![("\\PCI0.ISA_._REG".into(), Ok(()))]);
        assert_eq!(aml.get("\\PCI0.ISA_.REGF"), Some(&Object::Integer(1)));
        assert_eq!(aml.get("\\PCI0.OTH_.REGF"), Some(&Object::Integer(0)), "no window: not told");
        assert_eq!(aml.get("\\PCI0.NOPC.REGF"), Some(&Object::Integer(0)), "no PCI_Config region: not told");
        assert_eq!(aml.evaluate("\\PCI0.ISA_.RDQ0", &[], &mut b), Ok(Object::Integer(0x60)), "after: the register");
        assert_eq!(aml.pci_function("\\PCI0.OTH_", &mut b), Ok(OTHER.address()));
    }

    /// A PCI_Config region past its function's 4 KiB is refused, not
    /// wrapped onto the function's header (as `& 0xFFF` did before).
    #[test]
    fn a_region_past_its_functions_space_is_refused() {
        let mut aml = Interpreter::new();
        let mut b = board(ISA, &[(0x60, 0x63)]);
        aml.load(&dsdt(&[device("ISA_", &[name("_ADR", int(0x0001_0000)), region("WRAP", space::PCI_CONFIG, 0x1060, 4), field("WRAP", 0x01, &[("PRQ0", 8)])])]), &mut b).unwrap();
        assert!(matches!(aml.evaluate("\\ISA_.PRQ0", &[], &mut b), Err(Error::Type(_))));
        assert_eq!(b.windows.reads, 0);
    }

    /// QEMU's own q35 DSDT, with the ICH9's LPC bridge (00:1f.0) and the
    /// two windows power.service asks for there: every device - the PIC
    /// mode links LNKA-LNKH, whose _STA and _CRS read PIRQA-H - is
    /// evaluated without a problem, their reads served, nothing written,
    /// nothing refused. (Run with no window, the same links fail.)
    #[test]
    fn qemus_q35_links_are_read_through_the_lpc_bridges_windows() {
        let lpc = Function { bus: 0, device: 0x1F, function: 0 };
        let mut aml = Interpreter::new();
        let mut b = board(lpc, &[(0x60, 0x63), (0x68, 0x6B)]);
        // SeaBIOS's routing: PIRQA-D 10, 10, 11, 11; E-H 10, 10, 11, 11.
        let s = b.windows.config.space.get_mut(&lpc).unwrap();
        s[0x60..0x64].copy_from_slice(&[10, 10, 11, 11]);
        s[0x68..0x6C].copy_from_slice(&[10, 10, 11, 11]);
        aml.load(&qemu_table("q35-dsdt.aml"), &mut b).unwrap();
        let devices = aml.devices(&mut b);
        // (The HPET's _STA reads system memory, which this board does
        // not serve: only PCI_Config is looked at.)
        let pci_problem = |d: &crate::eval::Device| d.problems.iter().any(|(_, e)| *e == Error::Host(space::PCI_CONFIG));
        for d in &devices {
            assert!(!pci_problem(d), "{}: {:?} (refused {:?})", d.path, d.problems, b.refused);
        }
        assert!(devices.iter().filter(|d| d.path.contains(".LNK")).count() >= 8);
        assert!(b.refused.is_empty(), "{:?}", b.refused);
        assert!(b.windows.reads >= 16, "{} reads", b.windows.reads);
        assert!(b.windows.config.writes.is_empty());
        let lnka = devices.iter().find(|d| d.path.ends_with("LNKA")).expect("LNKA");
        assert!(lnka.resources.iter().any(|r| matches!(r, Resource::Irq { lines, .. } if lines == &[10])), "{:?}", lnka.resources);

        let mut aml = Interpreter::new();
        let mut none = board(lpc, &[]);
        aml.load(&qemu_table("q35-dsdt.aml"), &mut none).unwrap();
        let devices = aml.devices(&mut none);
        assert!(devices.iter().any(|d| d.path.ends_with("LNKA") && pci_problem(d)));
    }
}

#[test]
fn a_gpioints_trigger_is_read_from_its_flags() {
    // GpioInt (FLAGS) { 9 } on "\_SB.GPIO": connection type 0 (an
    // interrupt), the interrupt and I/O flags at 7, the pin table at 23,
    // the resource source's name after it.
    let gpio = |connection: u8, flags: u16| {
        let mut d = vec![0x8C, 0, 0, 1, connection, 0, 0];
        d.extend_from_slice(&flags.to_le_bytes());
        d.extend_from_slice(&[0, 0, 0, 0, 0]);
        d.extend_from_slice(&23u16.to_le_bytes());
        d.push(0);
        d.extend_from_slice(&25u16.to_le_bytes());
        d.extend_from_slice(&35u16.to_le_bytes());
        d.extend_from_slice(&[0, 0]);
        d.extend_from_slice(&9u16.to_le_bytes());
        d.extend_from_slice(b"\\_SB.GPIO\0");
        let length = (d.len() - 3) as u16;
        d[1..3].copy_from_slice(&length.to_le_bytes());
        d.extend_from_slice(&[0x79, 0]);
        resource::parse(&d).unwrap()
    };
    let one = |interrupt, level, polarity| vec![Resource::Gpio { interrupt, pins: vec![9], controller: "\\_SB.GPIO".into(), level, polarity }];
    assert_eq!(gpio(0, 0b0000), one(true, true, 0), "level, active high");
    assert_eq!(gpio(0, 0b0011), one(true, false, 1), "edge, falling");
    assert_eq!(gpio(0, 0b0101), one(true, false, 2), "edge, both");
    assert_eq!(gpio(0, 0b11010), one(true, true, 1), "sharing and wake bits are not the trigger");
    assert_eq!(gpio(1, 0), one(false, true, 0), "a GpioIo");
}
