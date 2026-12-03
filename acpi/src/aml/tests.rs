//! The interpreter against hand-assembled AML (each test says the ASL it
//! stands for) and a simulated machine; and against nonsense, which
//! must be refused, never a hang or a panic.

use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

use super::pci::Route;
use super::*;

// ---- A small AML assembler ----

/// A PkgLength for a package whose body is `body` bytes: the length
/// counts its own bytes too.
fn pkg_length(body: usize) -> Vec<u8> {
    for n in 1..=4usize {
        let total = body + n;
        if n == 1 && total < 64 {
            return std::vec![total as u8];
        }
        if n > 1 && total < 1 << (4 + 8 * (n - 1)) {
            return encode_length(total, n);
        }
    }
    panic!("a package too long");
}

/// A length written in `n` bytes.
fn encode_length(value: usize, n: usize) -> Vec<u8> {
    let mut out = std::vec![((n - 1) << 6) as u8 | (value & 0x0F) as u8];
    for i in 0..n - 1 {
        out.push((value >> (4 + 8 * i)) as u8);
    }
    out
}

/// A field's bit length (a PkgLength's encoding, its own value).
fn bit_length(value: usize) -> Vec<u8> {
    if value < 64 {
        std::vec![value as u8]
    } else if value < 1 << 12 {
        encode_length(value, 2)
    } else {
        encode_length(value, 3)
    }
}

fn pkg(op: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = op.to_vec();
    out.extend(pkg_length(body.len()));
    out.extend_from_slice(body);
    out
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// A NameString: "\\_SB.PCI0.LNKA", "^FOO", "X".
fn ns(path: &str) -> Vec<u8> {
    let p = Path::parse(path).expect("a path");
    let mut out = Vec::new();
    if p.absolute {
        out.push(b'\\');
    }
    out.extend(std::iter::repeat(b'^').take(p.up.into()));
    match p.segs.len() {
        0 => out.push(0),
        1 => {}
        2 => out.push(0x2E),
        n => {
            out.push(0x2F);
            out.push(n as u8);
        }
    }
    for seg in p.segs {
        out.extend_from_slice(&seg);
    }
    out
}

fn int(n: u64) -> Vec<u8> {
    match n {
        0 => std::vec![0x00],
        1 => std::vec![0x01],
        n if n <= 0xFF => std::vec![0x0A, n as u8],
        n if n <= 0xFFFF => cat(&[&[0x0B], &(n as u16).to_le_bytes()]),
        n if n <= 0xFFFF_FFFF => cat(&[&[0x0C], &(n as u32).to_le_bytes()]),
        n => cat(&[&[0x0E], &n.to_le_bytes()]),
    }
}

fn string(text: &str) -> Vec<u8> {
    cat(&[&[0x0D], text.as_bytes(), &[0]])
}

fn name(path: &str, value: &[u8]) -> Vec<u8> {
    cat(&[&[0x08], &ns(path), value])
}

fn method(path: &str, args: u8, body: &[u8]) -> Vec<u8> {
    pkg(&[0x14], &cat(&[&ns(path), &[args], body]))
}

fn scope(path: &str, body: &[u8]) -> Vec<u8> {
    pkg(&[0x10], &cat(&[&ns(path), body]))
}

fn device(path: &str, body: &[u8]) -> Vec<u8> {
    cat(&[&[0x5B], &pkg(&[0x82], &cat(&[&ns(path), body]))])
}

fn package(elements: &[Vec<u8>]) -> Vec<u8> {
    pkg(&[0x12], &cat(&[&[elements.len() as u8], &elements.concat()]))
}

fn buffer(bytes: &[u8]) -> Vec<u8> {
    pkg(&[0x11], &cat(&[&int(bytes.len() as u64), bytes]))
}

fn ret(value: &[u8]) -> Vec<u8> {
    cat(&[&[0xA4], value])
}

fn if_(predicate: &[u8], body: &[u8]) -> Vec<u8> {
    pkg(&[0xA0], &cat(&[predicate, body]))
}

fn else_(body: &[u8]) -> Vec<u8> {
    pkg(&[0xA1], body)
}

fn while_(predicate: &[u8], body: &[u8]) -> Vec<u8> {
    pkg(&[0xA2], &cat(&[predicate, body]))
}

fn store(value: &[u8], target: &[u8]) -> Vec<u8> {
    cat(&[&[0x70], value, target])
}

/// An operator with two operands and a target.
fn op2(op: u8, a: &[u8], b: &[u8], target: &[u8]) -> Vec<u8> {
    cat(&[&[op], a, b, target])
}

fn call(path: &str, args: &[Vec<u8>]) -> Vec<u8> {
    cat(&[&ns(path), &args.concat()])
}

fn region(path: &str, space: u8, offset: u64, length: u64) -> Vec<u8> {
    cat(&[&[0x5B, 0x80], &ns(path), &[space], &int(offset), &int(length)])
}

/// A field list: ("" , n) is n reserved bits.
fn field_list(fields: &[(&str, usize)]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(name, bits) in fields {
        if name.is_empty() {
            out.push(0);
        } else {
            out.extend(ns(name));
        }
        out.extend(bit_length(bits));
    }
    out
}

fn field(region: &str, flags: u8, fields: &[(&str, usize)]) -> Vec<u8> {
    cat(&[&[0x5B], &pkg(&[0x81], &cat(&[&ns(region), &[flags], &field_list(fields)]))])
}

fn index_field(index: &str, data: &str, flags: u8, fields: &[(&str, usize)]) -> Vec<u8> {
    cat(&[&[0x5B], &pkg(&[0x86], &cat(&[&ns(index), &ns(data), &[flags], &field_list(fields)]))])
}

const LOCAL0: u8 = 0x60;
const LOCAL1: u8 = 0x61;
const ARG0: u8 = 0x68;
const ARG1: u8 = 0x69;
const ZERO: u8 = 0x00;
const ADD: u8 = 0x72;
const SUBTRACT: u8 = 0x74;
const MULTIPLY: u8 = 0x77;
const SHIFT_LEFT: u8 = 0x79;
const AND: u8 = 0x7B;
const OR: u8 = 0x7D;
const LEQUAL: u8 = 0x93;
const LLESS: u8 = 0x95;
const INCREMENT: u8 = 0x75;
const INDEX: u8 = 0x88;
const DEREF_OF: u8 = 0x83;
const SIZE_OF: u8 = 0x87;

/// A table: its header (revision 2, so integers are 64 bits), then `body`.
fn table(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = std::vec![0u8; 36];
    bytes[0..4].copy_from_slice(signature);
    bytes[8] = 2;
    bytes.extend_from_slice(body);
    let length = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&length.to_le_bytes());
    bytes
}

// ---- A simulated machine ----

#[derive(Default)]
struct Machine {
    /// What reads give: (space, address) to a value.
    values: HashMap<(Space, u64), u64>,
    writes: Vec<(Space, u64, u8, u64)>,
    reads: Vec<(Space, u64, u8)>,
    debug: Vec<String>,
    slept: u64,
}

impl Host for Machine {
    fn read(&mut self, space: Space, address: u64, width: u8) -> core::result::Result<u64, &'static str> {
        self.reads.push((space, address, width));
        if space == Space::Other(0x7F) {
            return Err("not given to this program");
        }
        Ok(self.values.get(&(space, address)).copied().unwrap_or(0))
    }

    fn write(&mut self, space: Space, address: u64, width: u8, value: u64) -> core::result::Result<(), &'static str> {
        self.writes.push((space, address, width, value));
        self.values.insert((space, address), value);
        Ok(())
    }

    fn sleep(&mut self, milliseconds: u64) {
        self.slept += milliseconds;
    }

    fn debug(&mut self, text: &str) {
        self.debug.push(String::from(text));
    }
}

fn loaded(body: &[u8]) -> Interpreter<Machine> {
    let mut aml = Interpreter::new(Machine::default());
    aml.load(&table(b"DSDT", body)).expect("the table loads");
    assert_eq!(aml.load_errors, std::vec![], "no term skipped");
    aml
}

fn integer(aml: &mut Interpreter<Machine>, path: &str, args: Vec<Value>) -> u64 {
    let value = aml.evaluate(path, args).expect("it runs").expect("it is there");
    aml.as_integer(&value).expect("a number")
}

// ---- Tests ----

#[test]
fn names_and_methods() {
    // Name (FOO, 0x1234)
    // Method (DBL, 1) { Return (Arg0 * 2) }
    // Method (SUM, 2) { Local0 = Arg0 + Arg1; Return (DBL (Local0)) }
    let mut aml = loaded(&cat(&[
        &name("FOO", &int(0x1234)),
        &method("DBL", 1, &ret(&op2(MULTIPLY, &[ARG0], &int(2), &[ZERO]))),
        &method("SUM", 2, &cat(&[&op2(ADD, &[ARG0], &[ARG1], &[LOCAL0]), &ret(&call("DBL", &[std::vec![LOCAL0]]))])),
    ]));
    assert_eq!(integer(&mut aml, "\\FOO", std::vec![]), 0x1234);
    assert_eq!(integer(&mut aml, "\\SUM", std::vec![Value::Integer(3), Value::Integer(4)]), 14);
    assert!(aml.evaluate("\\NONE", std::vec![]).unwrap().is_none());
}

#[test]
fn control_flow() {
    // Method (FACT, 1) {           // a loop, If/Else, Break
    //   Local0 = 1; Local1 = 1
    //   While (One) {
    //     If (Local1 > Arg0) { Break } Else { Local0 *= Local1 }
    //     Local1++
    //   }
    //   Return (Local0)
    // }
    let body = cat(&[
        &store(&int(1), &[LOCAL0]),
        &store(&int(1), &[LOCAL1]),
        &while_(
            &int(1),
            &cat(&[
                &if_(&[LLESS, ARG0, LOCAL1], &[0xA5]),
                &else_(&op2(MULTIPLY, &[LOCAL0], &[LOCAL1], &[LOCAL0])),
                &[INCREMENT, LOCAL1],
            ]),
        ),
        &ret(&[LOCAL0]),
    ]);
    let mut aml = loaded(&method("FACT", 1, &body));
    assert_eq!(integer(&mut aml, "\\FACT", std::vec![Value::Integer(5)]), 120);
    assert_eq!(integer(&mut aml, "\\FACT", std::vec![Value::Integer(0)]), 1);
}

#[test]
fn sleep_states_as_packages_and_methods() {
    // Name (\_S5, Package (4) { 0x07, 0x07, Zero, Zero })
    // Method (\_S3) { Return (Package () { 5, 5 }) } - a form the byte
    // pattern (`acpi::sleep_type`) cannot read.
    let mut aml = loaded(&cat(&[
        &name("\\_S5", &package(&[int(7), int(7), int(0), int(0)])),
        &method("\\_S3", 0, &ret(&package(&[int(5), int(5)]))),
        &name("\\_S4", &package(&[int(0x0606)])),
    ]));
    assert_eq!(aml.sleep_type(5), Ok((7, 7)));
    assert_eq!(aml.sleep_type(3), Ok((5, 5)));
    assert_eq!(aml.sleep_type(4), Ok((6, 6)), "the old one-number form");
    assert!(aml.sleep_type(1).is_err());
}

#[test]
fn prepare_to_sleep_writes_the_firmware_port() {
    // OperationRegion (DBGP, SystemIO, 0x80, 1); Field (DBGP, ByteAcc) { P80, 8 }
    // Method (\_PTS, 1) { P80 = Arg0 | 0x50 }
    let mut aml = loaded(&cat(&[
        &region("DBGP", 1, 0x80, 1),
        &field("DBGP", 0x01, &[("P80", 8)]),
        &method("\\_PTS", 1, &op2(OR, &[ARG0], &int(0x50), &ns("P80"))),
    ]));
    assert_eq!(aml.prepare_to_sleep(5), Ok(true));
    assert_eq!(aml.host.writes, std::vec![(Space::Io, 0x80, 1, 0x55)]);
}

#[test]
fn fields_read_and_write_only_their_bits() {
    // OperationRegion (PMIO, SystemIO, 0x600, 8)
    // Field (PMIO, WordAcc, Preserve) { , 4, LOW, 4, HIGH, 8, WIDE, 16 }
    // Field (PMIO, ByteAcc, WriteAsZeros) { Offset (4), FLAG, 1 }
    let mut aml = loaded(&cat(&[
        &region("PMIO", 1, 0x600, 8),
        &field("PMIO", 0x02, &[("", 4), ("LOW", 4), ("HIGH", 8), ("WIDE", 16)]),
        &field("PMIO", 0x41, &[("", 32), ("FLAG", 1)]),
        &method("SETL", 1, &store(&[ARG0], &ns("LOW"))),
        &method("SETF", 0, &store(&int(1), &ns("FLAG"))),
    ]));
    aml.host.values.insert((Space::Io, 0x600), 0xAB5F);
    aml.host.values.insert((Space::Io, 0x602), 0x1234);
    assert_eq!(integer(&mut aml, "\\LOW", std::vec![]), 0x5);
    assert_eq!(integer(&mut aml, "\\HIGH", std::vec![]), 0xAB);
    assert_eq!(integer(&mut aml, "\\WIDE", std::vec![]), 0x1234);
    // A word read, the field's four bits changed, the others kept.
    aml.evaluate("\\SETL", std::vec![Value::Integer(0xC)]).unwrap();
    assert_eq!(aml.host.writes.last(), Some(&(Space::Io, 0x600, 2, 0xABCF)));
    // WriteAsZeros: no read, the other bits 0.
    let reads = aml.host.reads.len();
    aml.evaluate("\\SETF", std::vec![]).unwrap();
    assert_eq!(aml.host.writes.last(), Some(&(Space::Io, 0x604, 1, 0x01)));
    assert_eq!(aml.host.reads.len(), reads);
}

#[test]
fn an_index_field_writes_the_index_then_the_data() {
    // OperationRegion (CMS, SystemIO, 0x70, 2); Field (CMS, ByteAcc) { IDX, 8, DAT, 8 }
    // IndexField (IDX, DAT, ByteAcc) { Offset (0x32), CENT, 8 }
    let mut aml = loaded(&cat(&[
        &region("CMS", 1, 0x70, 2),
        &field("CMS", 0x01, &[("IDX", 8), ("DAT", 8)]),
        &index_field("IDX", "DAT", 0x01, &[("", 0x32 * 8), ("CENT", 8)]),
    ]));
    aml.host.values.insert((Space::Io, 0x71), 0x20);
    assert_eq!(integer(&mut aml, "\\CENT", std::vec![]), 0x20);
    assert_eq!(aml.host.writes, std::vec![(Space::Io, 0x70, 1, 0x32)]);
}

#[test]
fn a_pci_region_is_in_the_device_that_declares_it() {
    // Scope (\_SB) { Device (PCI0) { Name (_HID, EisaId ("PNP0A03")); Name (_BBN, 0)
    //   Device (ISA) { Name (_ADR, 0x00010000)
    //     OperationRegion (P40C, PCI_Config, 0x60, 4); Field (P40C, ByteAcc) { PRQ0, 8, PRQ1, 8 } } } }
    let hid = eisa_id("PNP0A03").unwrap();
    let mut aml = loaded(&scope(
        "\\_SB",
        &device(
            "PCI0",
            &cat(&[
                &name("_HID", &int(u64::from(hid))),
                &name("_BBN", &int(0)),
                &device("ISA", &cat(&[&name("_ADR", &int(0x0001_0000)), &region("P40C", 2, 0x60, 4), &field("P40C", 0x01, &[("PRQ0", 8), ("PRQ1", 8)])])),
            ]),
        ),
    ));
    let isa = Space::PciConfig { segment: 0, bus: 0, device: 1, function: 0 };
    aml.host.values.insert((isa, 0x61), 10);
    assert_eq!(integer(&mut aml, "\\_SB.PCI0.ISA.PRQ1", std::vec![]), 10);
    assert_eq!(aml.host.reads, std::vec![(isa, 0x61, 1)]);
}

#[test]
fn buffers_fields_over_them_and_methods_own_names() {
    // QEMU's i440fx: a link's _CRS made by a method each time.
    // Method (IQCR, 1, Serialized) {
    //   Name (PRR0, ResourceTemplate () { Interrupt (ResourceConsumer, Level, ActiveHigh, Shared) { 0 } })
    //   CreateDWordField (PRR0, 0x05, PRRI)
    //   PRRI = Arg0 & 0x0F
    //   Return (PRR0)
    // }
    let template = [0x89, 0x06, 0x00, 0x09, 0x01, 0, 0, 0, 0, 0x79, 0x00];
    let mut aml = loaded(&method(
        "IQCR",
        1 | 8,
        &cat(&[
            &name("PRR0", &buffer(&template)),
            &[0x8A],
            &ns("PRR0"),
            &int(5),
            &ns("PRRI"),
            &op2(AND, &[ARG0], &int(0x0F), &ns("PRRI")),
            &ret(&ns("PRR0")),
        ]),
    ));
    for irq in [10u64, 11, 5] {
        let value = aml.evaluate("\\IQCR", std::vec![Value::Integer(irq)]).unwrap().unwrap();
        let Value::Buffer(bytes) = value else { panic!("a buffer") };
        let interrupts = resource::interrupts(&bytes.borrow());
        assert_eq!(interrupts.len(), 1);
        assert_eq!(interrupts[0].number, irq as u32);
        assert!(!interrupts[0].edge && !interrupts[0].active_low && interrupts[0].shared && interrupts[0].extended);
    }
    // The method's names went when it returned.
    assert!(aml.find("\\IQCR.PRR0").is_none() && aml.find("\\IQCR.PRRI").is_none());
}

/// A root bridge with `_PRT` as QEMU's i440fx writes it: a method that
/// builds 128 entries in a loop, each naming one of four link devices,
/// whose `_CRS` reads the chipset's routing register over PCI.
fn i440fx_like() -> Vec<u8> {
    let hid = eisa_id("PNP0A03").unwrap();
    // Method (_PRT) {
    //   Local0 = Package (0x80) {}
    //   Local1 = 0
    //   While (Local1 < 0x80) {
    //     Local2 = Local1 >> 2
    //     Local3 = (Local1 + Local2) & 3
    //     If (Local3 == 0) { Local4 = Package () { 0, 0, LNKD, 0 } }
    //     If (Local3 == 1) { Local4 = Package () { 0, 0, LNKA, 0 } } ...
    //     Local4 [0] = (Local2 << 16) | 0xFFFF
    //     Local4 [1] = Local1 & 3
    //     Local0 [Local1] = Local4
    //     Local1++
    //   }
    //   Return (Local0)
    // }
    let (l2, l3, l4) = (0x62u8, 0x63u8, 0x64u8);
    let links = ["LNKD", "LNKA", "LNKB", "LNKC"];
    let mut choose = Vec::new();
    for (i, link) in links.iter().enumerate() {
        choose.extend(if_(&cat(&[&[LEQUAL, l3], &int(i as u64)]), &store(&package(&[int(0), int(0), ns(link), int(0)]), &[l4])));
    }
    let body = cat(&[
        &store(&pkg(&[0x12], &[0x80]), &[LOCAL0]),
        &store(&int(0), &[LOCAL1]),
        &while_(
            &cat(&[&[LLESS, LOCAL1], &int(0x80)]),
            &cat(&[
                &op2(0x7A, &[LOCAL1], &int(2), &[l2]),
                &op2(AND, &op2(ADD, &[LOCAL1], &[l2], &[ZERO]), &int(3), &[l3]),
                &choose,
                &store(&op2(OR, &op2(SHIFT_LEFT, &[l2], &int(16), &[ZERO]), &int(0xFFFF), &[ZERO]), &op2(INDEX, &[l4], &int(0), &[ZERO])),
                &store(&op2(AND, &[LOCAL1], &int(3), &[ZERO]), &op2(INDEX, &[l4], &int(1), &[ZERO])),
                &store(&[l4], &op2(INDEX, &[LOCAL0], &[LOCAL1], &[ZERO])),
                &[INCREMENT, LOCAL1],
            ]),
        ),
        &ret(&[LOCAL0]),
    ]);
    // Device (LNKx) { Name (_HID, EisaId ("PNP0C0F")); Method (_STA) { Return (0x0B) }
    //   Method (_CRS) { Return (IQCR (PRQx)) } }
    let link_hid = eisa_id("PNP0C0F").unwrap();
    let template = [0x89, 0x06, 0x00, 0x09, 0x01, 0, 0, 0, 0, 0x79, 0x00];
    let iqcr = method(
        "IQCR",
        1 | 8,
        &cat(&[&name("PRR0", &buffer(&template)), &[0x8A], &ns("PRR0"), &int(5), &ns("PRRI"), &store(&[ARG0], &ns("PRRI")), &ret(&ns("PRR0"))]),
    );
    let mut link_devices = Vec::new();
    for (i, link) in ["LNKA", "LNKB", "LNKC", "LNKD"].iter().enumerate() {
        let prq = std::format!("PRQ{i}");
        link_devices.extend(device(
            link,
            &cat(&[
                &name("_HID", &int(u64::from(link_hid))),
                &method("_STA", 0, &ret(&int(0x0B))),
                &method("_CRS", 0, &ret(&call("IQCR", &[ns(&std::format!("\\_SB.PCI0.ISA.{prq}"))]))),
            ]),
        ));
    }
    scope(
        "\\_SB",
        &cat(&[
            &device(
                "PCI0",
                &cat(&[
                    &name("_HID", &int(u64::from(hid))),
                    &method("_PRT", 0, &body),
                    &device(
                        "ISA",
                        &cat(&[
                            &name("_ADR", &int(0x0001_0000)),
                            &region("P40C", 2, 0x60, 4),
                            &field("P40C", 0x01, &[("PRQ0", 8), ("PRQ1", 8), ("PRQ2", 8), ("PRQ3", 8)]),
                        ]),
                    ),
                ]),
            ),
            &iqcr,
            &link_devices,
        ]),
    )
}

#[test]
fn routes_through_link_devices_like_qemus_pc() {
    let mut aml = loaded(&i440fx_like());
    // The chipset's routing registers, as SeaBIOS sets them: 10, 10, 11, 11.
    let isa = Space::PciConfig { segment: 0, bus: 0, device: 1, function: 0 };
    for (i, irq) in [10u64, 10, 11, 11].iter().enumerate() {
        aml.host.values.insert((isa, 0x60 + i as u64), *irq);
    }
    assert_eq!(aml.initialize(true), std::vec![]);
    let routes = aml.pci_routes();
    assert_eq!(routes.problems, Vec::<String>::new());
    assert_eq!(routes.routes.len(), 128);
    // Slot 3, INTA: (3 + 0) & 3 = 3 -> LNKC -> PRQ2 = 11.
    let route = |device: u8, pin: u8| *routes.routes.iter().find(|r| r.device == device && r.pin == pin).unwrap();
    assert_eq!(route(3, 0), Route { bus: 0, device: 3, pin: 0, gsi: 11, edge: false, active_low: false, isa: false });
    // Slot 1, INTB: (5 + 1) & 3 = 2 -> LNKB -> PRQ1 = 10.
    assert_eq!(route(1, 1).gsi, 10);
}

#[test]
fn routes_straight_to_global_interrupts_like_qemus_q35() {
    // Device (PCI0) { Name (_HID, EisaId ("PNP0A08"))
    //   Name (PRTA, Package () { Package () { 0x0001FFFF, 0, 0, 0x10 },
    //                            Package () { 0x0002FFFF, 1, GSIB, 0 } })
    //   Method (_PRT) { If (PICF) { Return (PRTA) } Return (Package () {}) } }
    // Name (PICF, 0); Method (\_PIC, 1) { PICF = Arg0 }
    // Device (GSIB) { Name (_HID, "PNP0C0F"); Name (_CRS, ResourceTemplate () {
    //   Interrupt (ResourceConsumer, Level, ActiveHigh, Shared) { 0x11 } }) }
    // GSIB is declared after PRTA names it.
    let hid = eisa_id("PNP0A08").unwrap();
    let crs = [0x89, 0x06, 0x00, 0x09, 0x01, 0x11, 0, 0, 0, 0x79, 0x00];
    let mut aml = loaded(&cat(&[
        &name("PICF", &int(0)),
        &method("\\_PIC", 1, &store(&[ARG0], &ns("PICF"))),
        &scope(
            "\\_SB",
            &cat(&[
                &device(
                    "PCI0",
                    &cat(&[
                        &name("_HID", &int(u64::from(hid))),
                        &name("PRTA", &package(&[package(&[int(0x1FFFF), int(0), int(0), int(0x10)]), package(&[int(0x2FFFF), int(1), ns("GSIB"), int(0)])])),
                        &method("_PRT", 0, &cat(&[&if_(&ns("PICF"), &ret(&ns("PRTA"))), &ret(&package(&[]))])),
                    ]),
                ),
                &device("GSIB", &cat(&[&name("_HID", &string("PNP0C0F")), &name("_CRS", &buffer(&crs))])),
            ]),
        ),
    ]));
    // Before \_PIC (1): the PIC table, empty here.
    assert_eq!(aml.pci_routes().routes, std::vec![]);
    assert_eq!(aml.initialize(true), std::vec![]);
    let routes = aml.pci_routes();
    assert_eq!(routes.problems, Vec::<String>::new());
    assert_eq!(
        routes.routes,
        std::vec![
            Route { bus: 0, device: 1, pin: 0, gsi: 0x10, edge: false, active_low: true, isa: false },
            Route { bus: 0, device: 2, pin: 1, gsi: 0x11, edge: false, active_low: false, isa: false },
        ]
    );
}

#[test]
fn a_bad_prt_entry_does_not_lose_the_others() {
    let hid = eisa_id("PNP0A03").unwrap();
    // Entries: a good one, one with pin 7, one naming a device with no
    // _CRS, one that is not a package.
    let mut aml = loaded(&scope(
        "\\_SB",
        &cat(&[
            &device(
                "PCI0",
                &cat(&[
                    &name("_HID", &int(u64::from(hid))),
                    &name(
                        "_PRT",
                        &package(&[
                            package(&[int(0x1FFFF), int(0), int(0), int(16)]),
                            package(&[int(0x2FFFF), int(7), int(0), int(17)]),
                            package(&[int(0x3FFFF), int(0), ns("\\_SB.NOCR"), int(0)]),
                            int(5),
                        ]),
                    ),
                ]),
            ),
            &device("NOCR", &[]),
        ]),
    ));
    let routes = aml.pci_routes();
    assert_eq!(routes.routes.len(), 1);
    assert_eq!(routes.problems.len(), 3, "{:?}", routes.problems);
}

#[test]
fn packages_index_and_sizes() {
    // Name (PKG, Package () { 1, "two", Buffer () { 3, 3, 3 } })
    // Method (TST) { Local0 = SizeOf (PKG) + SizeOf (DerefOf (PKG [2]))
    //   PKG [0] = 40; Return (Local0 + DerefOf (PKG [0])) }
    let mut aml = loaded(&cat(&[
        &name("PKG", &package(&[int(1), string("two"), buffer(&[3, 3, 3])])),
        &method(
            "TST",
            0,
            &cat(&[
                &op2(ADD, &cat(&[&[SIZE_OF], &ns("PKG")]), &cat(&[&[SIZE_OF], &[DEREF_OF], &op2(INDEX, &ns("PKG"), &int(2), &[ZERO])]), &[LOCAL0]),
                &store(&int(40), &op2(INDEX, &ns("PKG"), &int(0), &[ZERO])),
                &ret(&op2(ADD, &[LOCAL0], &cat(&[&[DEREF_OF], &op2(INDEX, &ns("PKG"), &int(0), &[ZERO])]), &[ZERO])),
            ]),
        ),
    ]));
    assert_eq!(integer(&mut aml, "\\TST", std::vec![]), 3 + 3 + 40);
}

#[test]
fn osi_notify_debug_and_cond_ref_of() {
    // Device (LID0) {}
    // Method (TST) {
    //   If (CondRefOf (\_OSI)) { If (\_OSI ("Windows 2015")) { Local0 = 1 } If (\_OSI ("Linux")) { Local0 = 99 } }
    //   If (CondRefOf (\NONE)) { Local0 = 77 }
    //   Notify (LID0, 0x80); Debug = "hello"
    //   Return (Local0) }
    let cond_ref = |path: &str| cat(&[&[0x5B, 0x12], &ns(path), &[ZERO]]);
    let mut aml = loaded(&cat(&[
        &device("LID0", &[]),
        &method(
            "TST",
            0,
            &cat(&[
                &store(&int(0), &[LOCAL0]),
                &if_(
                    &cond_ref("\\_OSI"),
                    &cat(&[
                        &if_(&call("\\_OSI", &[string("Windows 2015")]), &store(&int(1), &[LOCAL0])),
                        &if_(&call("\\_OSI", &[string("Linux")]), &store(&int(99), &[LOCAL0])),
                    ]),
                ),
                &if_(&cond_ref("\\NONE"), &store(&int(77), &[LOCAL0])),
                &cat(&[&[0x86], &ns("LID0"), &int(0x80)]),
                &store(&string("hello"), &[0x5B, 0x31]),
                &ret(&[LOCAL0]),
            ]),
        ),
    ]));
    assert_eq!(integer(&mut aml, "\\TST", std::vec![]), 1);
    let lid = aml.find("\\LID0").unwrap();
    assert_eq!(aml.take_notifications(), std::vec![Notification { node: lid, value: 0x80 }]);
    assert_eq!(aml.host.debug, std::vec![String::from("hello")]);
}

#[test]
fn initialize_runs_ini_only_where_present() {
    // Name (CNT, 0)
    // Scope (\_SB) { Method (_INI) { CNT += 1 }
    //   Device (ON)  { Method (_INI) { CNT += 0x10 } Device (SUB) { Method (_INI) { CNT += 0x100 } } }
    //   Device (OFF) { Method (_STA) { Return (0) } Method (_INI) { CNT += 0x1000 }
    //     Device (SUB) { Method (_INI) { CNT += 0x10000 } } }
    //   Device (BAD) { Method (_INI) { Return (Divide by zero) } } }
    let bump = |n: u64| op2(ADD, &ns("\\CNT"), &int(n), &ns("\\CNT"));
    let divide = cat(&[&[0x78], &int(1), &int(0), &[ZERO], &[ZERO]]);
    let mut aml = loaded(&cat(&[
        &name("CNT", &int(0)),
        &scope(
            "\\_SB",
            &cat(&[
                &method("_INI", 0, &bump(1)),
                &device("ON", &cat(&[&method("_INI", 0, &bump(0x10)), &device("SUB", &method("_INI", 0, &bump(0x100)))])),
                &device(
                    "OFF",
                    &cat(&[&method("_STA", 0, &ret(&int(0))), &method("_INI", 0, &bump(0x1000)), &device("SUB", &method("_INI", 0, &bump(0x10000)))]),
                ),
                &device("BAD", &method("_INI", 0, &divide)),
            ]),
        ),
    ]));
    let failed = aml.initialize(true);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, "\\_SB_.BAD_._INI");
    assert_eq!(integer(&mut aml, "\\CNT", std::vec![]), 0x111);
}

#[test]
fn a_loop_that_never_ends_is_stopped() {
    // Method (SPIN) { While (One) { Noop } }
    let mut aml = loaded(&method("SPIN", 0, &while_(&int(1), &[0xA3])));
    aml.budget = 100_000;
    let error = aml.evaluate("\\SPIN", std::vec![]).unwrap_err();
    assert_eq!(error.what, "AML that ran too long (a loop that never ends?)");
    // And the interpreter still works after it.
    assert!(aml.evaluate("\\_OSI", std::vec![Value::String(b"Windows 2012".to_vec())]).is_ok());
}

#[test]
fn a_method_that_calls_itself_forever_is_stopped() {
    // Method (DEEP) { DEEP () }
    let mut aml = loaded(&method("DEEP", 0, &call("DEEP", &[])));
    let error = aml.evaluate("\\DEEP", std::vec![]).unwrap_err();
    assert_eq!(error.what, "methods that call each other too deep");
}

#[test]
fn a_term_that_fails_at_load_is_skipped_and_the_rest_kept() {
    // Scope (\_SB) { Device (A) { <an unknown opcode> } }  Name (\B, 5)
    let body = cat(&[&scope("\\_SB", &device("A", &[0x02, 0x03])), &name("\\B", &int(5))]);
    let mut aml = Interpreter::new(Machine::default());
    aml.load(&table(b"DSDT", &body)).expect("the table loads");
    assert_eq!(aml.load_errors.len(), 1);
    assert_eq!(aml.load_errors[0].what, "an opcode this interpreter does not know");
    assert!(aml.find("\\_SB.A").is_some());
    assert_eq!(integer(&mut aml, "\\B", std::vec![]), 5);
}

#[test]
fn a_region_the_host_refuses_is_an_error() {
    let mut aml = loaded(&cat(&[&region("NOPE", 0x7F, 0, 4), &field("NOPE", 0x01, &[("X", 8)])]));
    let error = aml.evaluate("\\X", std::vec![]).unwrap_err();
    assert_eq!(error.what, "not given to this program");
    // A field past its region's end.
    let mut aml = loaded(&cat(&[&region("SMAL", 1, 0x80, 1), &field("SMAL", 0x01, &[("", 8), ("Y", 8)])]));
    assert_eq!(aml.evaluate("\\Y", std::vec![]).unwrap_err().what, "a field access past its region's end");
}

#[test]
fn integers_are_32_bits_in_a_revision_1_table() {
    let mut bytes = table(b"DSDT", &method("ONES", 0, &ret(&op2(ADD, &[0xFF], &int(0), &[ZERO]))));
    bytes[8] = 1;
    let mut aml = Interpreter::new(Machine::default());
    aml.load(&bytes).unwrap();
    assert_eq!(integer(&mut aml, "\\ONES", std::vec![]), 0xFFFF_FFFF);
}

#[test]
fn eisa_ids() {
    assert_eq!(eisa_id("PNP0A03"), Some(0x030A_D041));
    assert_eq!(eisa_id("PNP0A08"), Some(0x080A_D041));
    assert_eq!(eisa_id("pnp0a03"), None);
    assert_eq!(eisa_id("PNP0A0"), None);
}

#[test]
fn conversions_and_strings() {
    // Method (TST) { Local0 = Concat ("ab", 0x1F); Local1 = ToInteger ("0x10") + ToInteger ("12")
    //   If (Local0 == "ab000000000000001F") { Return (Local1) } Return (0) }
    let mut aml = loaded(&method(
        "TST",
        0,
        &cat(&[
            &op2(0x73, &string("ab"), &int(0x1F), &[LOCAL0]),
            &op2(ADD, &cat(&[&[0x99], &string("0x10"), &[ZERO]]), &cat(&[&[0x99], &string("12"), &[ZERO]]), &[LOCAL1]),
            &if_(&cat(&[&[LEQUAL, LOCAL0], &string("ab000000000000001F")]), &ret(&[LOCAL1])),
            &ret(&int(0)),
        ]),
    ));
    assert_eq!(integer(&mut aml, "\\TST", std::vec![]), 0x10 + 12);
}

#[test]
fn subtract_and_wraparound() {
    let mut aml = loaded(&method("NEG", 0, &ret(&op2(SUBTRACT, &int(0), &int(1), &[ZERO]))));
    assert_eq!(integer(&mut aml, "\\NEG", std::vec![]), u64::MAX);
}

/// A small, fixed pseudo-random sequence (no dependency, the same every run).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

#[test]
fn nonsense_never_panics_or_hangs() {
    // On half a program's stack (4 MiB): see the nesting test.
    std::thread::Builder::new().stack_size(4 << 20).spawn(nonsense).unwrap().join().unwrap();
}

fn nonsense() {
    // Random bytes, random bytes after real AML, and real AML with
    // bytes changed or cut off: loaded, then every method evaluated
    // with nonsense arguments. Errors are fine; panics and hangs are not.
    let real = i440fx_like();
    let mut lcg = Lcg(7);
    for round in 0..3000 {
        let body: Vec<u8> = match round % 3 {
            0 => (0..lcg.next() % 300).map(|_| lcg.next() as u8).collect(),
            1 => {
                let mut b = real.clone();
                for _ in 0..1 + lcg.next() % 8 {
                    let at = (lcg.next() as usize) % b.len();
                    b[at] = lcg.next() as u8;
                }
                b
            }
            _ => real[..(lcg.next() as usize) % real.len()].to_vec(),
        };
        let mut aml = Interpreter::new(Machine::default());
        aml.budget = 20_000;
        let _ = aml.load(&table(b"DSDT", &body));
        let _ = aml.initialize(true);
        let _ = aml.pci_routes();
        let methods: Vec<usize> = (0..aml.ns.count()).filter(|&n| aml.ns.node(n).live && matches!(aml.ns.node(n).object, Object::Method(_))).collect();
        for node in methods {
            let args = (0..7).map(|i| if i % 2 == 0 { Value::Integer(lcg.next()) } else { Value::String(std::vec![b'A'; 3]) }).collect();
            let _ = aml.evaluate_node(node, args);
        }
    }
}

/// QEMU's own DSDTs (from its test data: tests/data/acpi/x86/{pc,q35}/DSDT),
/// if `TAAJ_QEMU_DSDT` names a directory of them: not in the repository.
/// Run with `TAAJ_QEMU_DSDT=dir cargo test -- --ignored`.
#[test]
#[ignore]
fn qemus_own_tables() {
    let dir = std::env::var("TAAJ_QEMU_DSDT").expect("TAAJ_QEMU_DSDT: a directory of DSDTs");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        let mut aml = Interpreter::new(Machine::default());
        // The PIIX's PIRQ routing registers, as SeaBIOS sets them on the
        // pc machine (q35's links are not read in APIC mode).
        let isa = Space::PciConfig { segment: 0, bus: 0, device: 1, function: 0 };
        for (i, irq) in [10u64, 10, 11, 11].iter().enumerate() {
            aml.host.values.insert((isa, 0x60 + i as u64), *irq);
        }
        aml.load(&bytes).unwrap();
        let failed = aml.initialize(true);
        let routes = aml.pci_routes();
        let s5 = aml.sleep_type(5);
        std::println!(
            "{}: {} names, load errors {:?}, _INI failures {:?}, S5 {:?}, {} routes, problems {:?}",
            path.display(),
            aml.ns.count(),
            aml.load_errors,
            failed,
            s5,
            routes.routes.len(),
            routes.problems.iter().take(4).collect::<Vec<_>>()
        );
        // K17, K159: the GPE methods (QEMU's hot-plug events), _REG for
        // the spaces always there, and no embedded controller.
        let regs: Vec<_> = events::ALWAYS_THERE.iter().flat_map(|&space| aml.connect_regions(space)).collect();
        let gpes = aml.gpe_methods();
        std::println!("  GPE methods {gpes:?}, _REG failures {regs:?}");
        assert_eq!(regs, std::vec![], "{}", path.display());
        assert!(aml.embedded_controller().unwrap().is_none(), "{}", path.display());
        for (gpe, trigger) in gpes {
            aml.run_gpe(gpe, trigger).unwrap();
        }
        std::println!("  notifications {:?}", aml.take_notifications().iter().map(|n| (aml.ns.path_of(n.node), n.value)).collect::<Vec<_>>());
        assert_eq!(aml.load_errors, std::vec![], "{}", path.display());
        assert_eq!(s5, Ok((0, 0)), "{}", path.display());
        assert!(routes.routes.len() >= 32, "{}", path.display());
        assert!(routes.problems.is_empty(), "{}: {:?}", path.display(), routes.problems);
    }
}

#[test]
fn terms_nested_without_end_are_stopped_within_a_small_stack() {
    // Not (Not (Not (... 100000 deep: refused at MAX_NESTING. Run on a
    // thread with 4 MiB of stack - half of what a program gets - to
    // show the deepest nesting allowed fits, even in a debug build
    // (measured: ~10 KB a level in debug, ~2.5 KB in release).
    let deep: Vec<u8> = [0x80u8].repeat(100_000);
    let run = move || {
        let mut aml = Interpreter::new(Machine::default());
        aml.load(&table(b"DSDT", &method("DEEP", 0, &ret(&deep)))).unwrap();
        aml.evaluate("\\DEEP", std::vec![]).unwrap_err().what
    };
    let what = std::thread::Builder::new().stack_size(4 << 20).spawn(run).unwrap().join().unwrap();
    assert_eq!(what, "AML nested too deep");
    // The same nesting, through calls: each method calling the next.
    let mut body = Vec::new();
    for i in 0..60 {
        body.extend(method(&std::format!("M{i:03}"), 0, &ret(&cat(&[&[0x80, 0x80], &call(&std::format!("M{:03}", i + 1), &[])]))));
    }
    body.extend(method("M060", 0, &ret(&int(1))));
    let run = move || {
        let mut aml = Interpreter::new(Machine::default());
        aml.load(&table(b"DSDT", &body)).unwrap();
        aml.evaluate("\\M000", std::vec![]).map(|_| ()).unwrap_err().what
    };
    let what = std::thread::Builder::new().stack_size(4 << 20).spawn(run).unwrap().join().unwrap();
    assert!(what == "AML nested too deep" || what == "methods that call each other too deep", "{what}");
}


#[test]
fn packages_nested_by_a_loop_are_stopped() {
    // Method (NEST) { Local0 = Package (1) {}
    //   While (One) { Local1 = Package (1) {}; Local1 [0] = Local0; Local0 = Local1 } }
    let body = cat(&[
        &store(&package(&[int(0)]), &[LOCAL0]),
        &while_(&int(1), &cat(&[&store(&package(&[int(0)]), &[LOCAL1]), &store(&[LOCAL0], &op2(INDEX, &[LOCAL1], &int(0), &[ZERO])), &store(&[LOCAL1], &[LOCAL0])])),
    ]);
    let mut aml = loaded(&method("NEST", 0, &body));
    assert_eq!(aml.evaluate("\\NEST", std::vec![]).unwrap_err().what, "packages nested more than 16 deep");
}

#[test]
fn an_element_set_to_a_reference_to_itself_is_data() {
    // Name (PKG, Package () { 5 }); Method (SELF) { PKG [0] = Index (PKG, 0); Return (DerefOf (PKG [0])) }
    // The store follows the reference: the element stays 5.
    let mut aml = loaded(&cat(&[
        &name("PKG", &package(&[int(5)])),
        &method(
            "SELF",
            0,
            &cat(&[
                &store(&op2(INDEX, &ns("PKG"), &int(0), &[ZERO]), &op2(INDEX, &ns("PKG"), &int(0), &[ZERO])),
                &ret(&cat(&[&[DEREF_OF], &op2(INDEX, &ns("PKG"), &int(0), &[ZERO])])),
            ]),
        ),
    ]));
    assert_eq!(integer(&mut aml, "\\SELF", std::vec![]), 5);
    // And a package written with a local holding a reference is refused.
    let mut aml = loaded(&method("BAD", 0, &cat(&[&store(&op2(INDEX, &ns("\\_OS"), &int(0), &[ZERO]), &[LOCAL0]), &ret(&package(&[std::vec![LOCAL0]]))])));
    assert_eq!(aml.evaluate("\\BAD", std::vec![]).unwrap_err().what, "a package element that is a reference");
}

#[test]
fn a_long_chain_of_index_fields_is_stopped() {
    // OperationRegion (R, SystemIO, 0x100, 2); Field (R, ByteAcc) { I000, 8, D000, 8 }
    // IndexField (I000, D000, ByteAcc) { I001, 8, D001, 8 }
    // IndexField (I001, D001, ByteAcc) { I002, 8, D002, 8 } ... 300 of them.
    let mut body = cat(&[&region("R", 1, 0x100, 2), &field("R", 0x01, &[("I000", 8), ("D000", 8)])]);
    for i in 0..300 {
        let (index, data) = (std::format!("I{i:03}"), std::format!("D{i:03}"));
        let (next_index, next_data) = (std::format!("I{:03}", i + 1), std::format!("D{:03}", i + 1));
        body.extend(index_field(&index, &data, 0x01, &[(&next_index, 8), (&next_data, 8)]));
    }
    let run = move || {
        let mut aml = loaded(&body);
        assert!(aml.evaluate("\\D005", std::vec![]).is_ok(), "a short chain works");
        aml.evaluate("\\D300", std::vec![]).unwrap_err().what
    };
    let what = std::thread::Builder::new().stack_size(4 << 20).spawn(run).unwrap().join().unwrap();
    assert_eq!(what, "AML nested too deep");
}

#[test]
fn one_budget_for_all_the_routes() {
    // A _PRT of 1000 entries, each naming a link whose _CRS spins: the
    // routes stop when the one budget is spent, not after 1000 budgets.
    let hid = eisa_id("PNP0A03").unwrap();
    let entries: Vec<Vec<u8>> = (0..250u64).map(|i| package(&[int(i << 16 | 0xFFFF), int(0), ns("\\_SB.SPIN"), int(0)])).collect();
    let prt = pkg(&[0x12], &cat(&[&[0xFA], &entries.concat()]));
    let mut aml = loaded(&scope(
        "\\_SB",
        &cat(&[
            &device("PCI0", &cat(&[&name("_HID", &int(u64::from(hid))), &name("_PRT", &prt)])),
            &device("SPIN", &cat(&[&method("_STA", 0, &ret(&int(0x0B))), &method("_CRS", 0, &while_(&int(1), &[0xA3]))])),
        ]),
    ));
    aml.budget = 50_000;
    let start = std::time::Instant::now();
    let routes = aml.pci_routes();
    assert!(routes.routes.is_empty());
    assert!(routes.problems.len() <= 3, "stopped at the budget: {:?}", routes.problems);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    // And the next operation has a budget of its own.
    assert!(aml.evaluate("\\_SB.SPIN._STA", std::vec![]).is_ok());
}

// ---- Events: the lid, the battery, the AC adapter, the embedded
// controller, the GPE methods (K17, K159) ----

/// A laptop's devices, as firmware writes them (the embedded
/// controller's RAM is the machine's EmbeddedControl space):
///
/// Scope (\_SB) {
///   Device (EC0) {
///     Name (_HID, EISAID ("PNP0C09"))
///     Name (_CRS, ResourceTemplate () { IO (Decode16, 0x62, 0x62, 1, 1)
///                                       IO (Decode16, 0x66, 0x66, 1, 1) })
///     Name (_GPE, 0x17)
///     Name (ECOK, Zero)
///     Method (_REG, 2) { If (Arg0 == 3) { ECOK = Arg1 } }
///     OperationRegion (ERAM, EmbeddedControl, 0, 0xFF)
///     Field (ERAM, ByteAcc, NoLock, Preserve) {
///       Offset (0x10), LIDS, 8, BSTA, 8, BREM, 16, ACIN, 8 }
///     Method (_Q20) { Notify (\_SB.LID0, 0x80) }
///   }
///   Device (LID0) {
///     Name (_HID, EISAID ("PNP0C0D"))
///     Method (_LID) { If (\_SB.EC0.ECOK) { Return (\_SB.EC0.LIDS) } Return (One) }
///   }
///   Device (BAT0) {
///     Name (_HID, EISAID ("PNP0C0A"))
///     Method (_STA) { Return (0x1F) }
///     Method (_BIF) { Return (Package () { 1, 5000, 4000, 1, 11100,
///                     400, 200, 10, 10, "M", "S", "LION", "OEM" }) }
///     Method (_BST) { Return (Package () { 2, 500, \_SB.EC0.BREM, 12000 }) }
///   }
///   Device (ADP0) { Name (_HID, "ACPI0003") Method (_PSR) { Return (\_SB.EC0.ACIN) } }
///   Device (PWRB) { Name (_HID, EISAID ("PNP0C0C")) }
/// }
/// Scope (\_GPE) {
///   Method (_L17) { Notify (\_SB.LID0, 0x80) }
///   Method (_E02) { }
///   Method (_X03) { }     // not an event's method
/// }
fn laptop() -> Interpreter<Machine> {
    let eisa = |id: &str| int(u64::from(eisa_id(id).unwrap()));
    let io = |port: u8| std::vec![0x47, 0x01, port, 0x00, port, 0x00, 0x01, 0x01];
    let crs = buffer(&cat(&[&io(0x62), &io(0x66), &[0x79, 0x00]]));
    let ec = device(
        "EC0",
        &cat(&[
            &name("_HID", &eisa("PNP0C09")),
            &name("_CRS", &crs),
            &name("_GPE", &int(0x17)),
            &name("ECOK", &int(0)),
            &method("_REG", 2, &if_(&cat(&[&[LEQUAL, ARG0], &int(3)]), &store(&[ARG1], &ns("ECOK")))),
            &region("ERAM", 3, 0, 0xFF),
            &field("ERAM", 0x01, &[("", 0x80), ("LIDS", 8), ("BSTA", 8), ("BREM", 16), ("ACIN", 8)]),
            &method("_Q20", 0, &cat(&[&[0x86], &ns("\\_SB.LID0"), &int(0x80)])),
        ]),
    );
    let lid = device(
        "LID0",
        &cat(&[
            &name("_HID", &eisa("PNP0C0D")),
            &method("_LID", 0, &cat(&[&if_(&ns("\\_SB.EC0.ECOK"), &ret(&ns("\\_SB.EC0.LIDS"))), &ret(&int(1))])),
        ]),
    );
    let bif = package(&[int(1), int(5000), int(4000), int(1), int(11100), int(400), int(200), int(10), int(10), string("M"), string("S"), string("LION"), string("OEM")]);
    let battery = device(
        "BAT0",
        &cat(&[
            &name("_HID", &eisa("PNP0C0A")),
            &method("_STA", 0, &ret(&int(0x1F))),
            &method("_BIF", 0, &ret(&bif)),
            &method("_BST", 0, &ret(&package(&[int(2), int(500), ns("\\_SB.EC0.BREM"), int(12000)]))),
        ]),
    );
    let adapter = device("ADP0", &cat(&[&name("_HID", &string("ACPI0003")), &method("_PSR", 0, &ret(&ns("\\_SB.EC0.ACIN")))]));
    let button = device("PWRB", &name("_HID", &eisa("PNP0C0C")));
    let gpe = scope(
        "\\_GPE",
        &cat(&[&method("_L17", 0, &cat(&[&[0x86], &ns("\\_SB.LID0"), &int(0x80)])), &method("_E02", 0, &[]), &method("_X03", 0, &[])]),
    );
    loaded(&cat(&[&scope("\\_SB", &cat(&[&ec, &lid, &battery, &adapter, &button])), &gpe]))
}

#[test]
fn the_laptops_devices_are_known_by_their_ids() {
    use events::Kind;
    let mut aml = laptop();
    let kinds: Vec<Option<Kind>> = aml.devices().into_iter().map(|d| aml.kind(d)).collect();
    assert_eq!(kinds, std::vec![Some(Kind::EmbeddedController), Some(Kind::Lid), Some(Kind::Battery), Some(Kind::AcAdapter), Some(Kind::PowerButton)]);
    assert_eq!(aml.devices_of(Kind::Battery), std::vec![aml.find("\\_SB.BAT0").unwrap()]);
}

#[test]
fn the_embedded_controller_is_found_and_connected() {
    let mut aml = laptop();
    let node = aml.find("\\_SB.EC0").unwrap();
    let (found, ec, gpe) = aml.embedded_controller().unwrap().expect("there is one");
    assert_eq!((found, ec, gpe), (node, crate::ec::Ec { data: 0x62, command: 0x66 }, Some(0x17)));
    // Before _REG, the lid's method keeps off the controller.
    let lid = aml.find("\\_SB.LID0").unwrap();
    aml.host.values.insert((Space::EmbeddedControl, 0x10), 0);
    assert_eq!(aml.lid_open(lid), Ok(true));
    assert!(aml.host.reads.iter().all(|r| r.0 != Space::EmbeddedControl));
    // _REG (3, 1): now it reads the controller - shut.
    assert_eq!(aml.connect_regions(3), std::vec![]);
    assert_eq!(aml.lid_open(lid), Ok(false));
    aml.host.values.insert((Space::EmbeddedControl, 0x10), 1);
    assert_eq!(aml.lid_open(lid), Ok(true));
    // Spaces it has no region of: no _REG run, nothing failed.
    assert_eq!(aml.connect_regions(2), std::vec![]);
}

#[test]
fn the_battery_and_the_adapter_are_read() {
    let mut aml = laptop();
    assert_eq!(aml.connect_regions(3), std::vec![]);
    aml.host.values.insert((Space::EmbeddedControl, 0x12), 0xB8); // BREM: 3000, little-endian
    aml.host.values.insert((Space::EmbeddedControl, 0x13), 0x0B);
    aml.host.values.insert((Space::EmbeddedControl, 0x14), 1);
    let battery = aml.find("\\_SB.BAT0").unwrap();
    let state = aml.battery(battery).unwrap();
    assert_eq!(state, events::Battery { present: true, charging: true, discharging: false, critical: false, remaining: Some(3000), full: Some(4000), amps: true });
    // (_BIF's power unit is 1: mAh.)
    assert_eq!(state.percent(), Some(75));
    let adapter = aml.find("\\_SB.ADP0").unwrap();
    assert_eq!(aml.ac_online(adapter), Ok(true));
}

#[test]
fn a_battery_not_there_or_unknown_is_said_so() {
    // _STA without bit 4: the slot is empty; _BIX with "unknown" (all
    // ones) as its last full capacity: the design capacity instead;
    // _BST's remaining unknown: no percent.
    let bix = package(&[int(0), int(0), int(6000), int(0xFFFF_FFFF), int(1), int(11100)]);
    let mut aml = loaded(&cat(&[
        &device("BAT0", &cat(&[&method("_STA", 0, &ret(&int(0x0F))), &method("_BIF", 0, &ret(&int(0)))])),
        &device(
            "BAT1",
            &cat(&[&method("_STA", 0, &ret(&int(0x1F))), &method("_BIX", 0, &ret(&bix)), &method("_BST", 0, &ret(&package(&[int(1), int(0), int(0xFFFF_FFFF), int(0)])))]),
        ),
        &device("BAT2", &cat(&[&method("_STA", 0, &ret(&int(0x1F))), &method("_BIF", 0, &ret(&package(&[int(1)])))])),
    ]));
    let b0 = aml.find("\\BAT0").unwrap();
    assert_eq!(aml.battery(b0).unwrap(), events::Battery::default());
    let b1 = aml.find("\\BAT1").unwrap();
    let state = aml.battery(b1).unwrap();
    assert_eq!((state.present, state.discharging, state.full, state.remaining, state.percent()), (true, true, Some(6000), None, None));
    // A package too short: an error, not a panic.
    let b2 = aml.find("\\BAT2").unwrap();
    assert!(aml.battery(b2).is_err());
}

#[test]
fn gpe_and_query_methods_run_and_notify() {
    use crate::gpe::Trigger;
    let mut aml = laptop();
    assert_eq!(aml.gpe_methods(), std::vec![(0x17, Trigger::Level), (0x02, Trigger::Edge)]);
    let lid = aml.find("\\_SB.LID0").unwrap();
    aml.run_gpe(0x17, Trigger::Level).unwrap();
    let notes = aml.take_notifications();
    assert_eq!(notes.iter().map(|n| (n.node, n.value)).collect::<Vec<_>>(), std::vec![(lid, 0x80)]);
    aml.run_gpe(0x02, Trigger::Edge).unwrap();
    assert!(aml.run_gpe(0x03, Trigger::Level).is_err(), "no _L03");
    let ec = aml.find("\\_SB.EC0").unwrap();
    assert_eq!(aml.run_query(ec, 0x20), Ok(true));
    assert_eq!(aml.take_notifications().len(), 1);
    assert_eq!(aml.run_query(ec, 0x21), Ok(false));
}

#[test]
fn a_gpe_method_that_never_ends_is_stopped() {
    // Method (_L01) { While (One) { } }
    let mut aml = loaded(&scope("\\_GPE", &method("_L01", 0, &while_(&int(1), &[]))));
    assert!(aml.run_gpe(1, crate::gpe::Trigger::Level).is_err());
}

// ---- Device power states (K83) ----

fn power_resource(path: &str, body: &[u8]) -> Vec<u8> {
    cat(&[&[0x5B], &pkg(&[0x84], &cat(&[&ns(path), &[0], &[0, 0], body]))])
}

/// PowerResource (PRA, 0, 0) {                  // on, as firmware left it
///   Name (ONF, One)
///   Method (_STA) { Return (ONF) }
///   Method (_ON) { ONF = One; CNT += 1 }  Method (_OFF) { ONF = Zero; CNT += 1 }
///   Name (CNT, Zero)                           // how often switched
/// }
/// PowerResource (PRB, 0, 0) { ... ONF Zero ... }   // off
/// Device (DEV1) { Name (_PR0, Package () { PRA }) Name (_PR3, Package () { PRB })
///                 Name (PS, Zero) Method (_PS0) { PS = Zero } Method (_PS3) { PS = 3 } }
/// Device (DEV2) { Name (_PR0, Package () { PRA }) }
/// Device (DEV3) { Name (_PR0, Package () { DEV2 }) }       // not a resource
fn powered() -> Interpreter<Machine> {
    let resource = |name: &str, on: u64| {
        power_resource(
            name,
            &cat(&[
                &name_("ONF", on),
                &name_("CNT", 0),
                &method("_STA", 0, &ret(&ns("ONF"))),
                &method("_ON_", 0, &cat(&[&store(&int(1), &ns("ONF")), &[INCREMENT], &ns("CNT")])),
                &method("_OFF", 0, &cat(&[&store(&int(0), &ns("ONF")), &[INCREMENT], &ns("CNT")])),
            ]),
        )
    };
    loaded(&cat(&[
        &resource("PRA", 1),
        &resource("PRB", 0),
        &device(
            "DEV1",
            &cat(&[
                &name("_PR0", &package(&[ns("PRA")])),
                &name("_PR3", &package(&[ns("PRB")])),
                &name_("PS", 0),
                &method("_PS0", 0, &store(&int(0), &ns("PS"))),
                &method("_PS3", 0, &store(&int(3), &ns("PS"))),
            ]),
        ),
        &device("DEV2", &name("_PR0", &package(&[ns("PRA")]))),
        &device("DEV3", &name("_PR0", &package(&[ns("DEV2")]))),
    ]))
}

fn name_(path: &str, n: u64) -> Vec<u8> {
    name(path, &int(n))
}

#[test]
fn devices_sleep_and_wake_with_their_power_resources_counted() {
    use device_power::{DevicePower, State};
    let mut aml = powered();
    let mut power = DevicePower::new();
    let (dev1, dev2) = (aml.find("\\DEV1").unwrap(), aml.find("\\DEV2").unwrap());
    // DEV1 to D3: _PS3, PRB on; PRA still needed by DEV2 - left on.
    power.set(&mut aml, dev1, State::D3).unwrap();
    assert_eq!(integer(&mut aml, "\\DEV1.PS", std::vec![]), 3);
    assert_eq!((integer(&mut aml, "\\PRA.ONF", std::vec![]), integer(&mut aml, "\\PRB.ONF", std::vec![])), (1, 1));
    assert_eq!(power.state(dev1), State::D3);
    // Again: nothing more done.
    power.set(&mut aml, dev1, State::D3).unwrap();
    assert_eq!(integer(&mut aml, "\\PRB.CNT", std::vec![]), 1);
    // DEV2 to D3 too: PRA is no one's now - off.
    power.set(&mut aml, dev2, State::D3).unwrap();
    assert_eq!(integer(&mut aml, "\\PRA.ONF", std::vec![]), 0);
    // DEV1 back to D0: PRA on before _PS0; PRB off after.
    power.set(&mut aml, dev1, State::D0).unwrap();
    assert_eq!(integer(&mut aml, "\\DEV1.PS", std::vec![]), 0);
    assert_eq!((integer(&mut aml, "\\PRA.ONF", std::vec![]), integer(&mut aml, "\\PRB.ONF", std::vec![])), (1, 0));
    let pra = aml.find("\\PRA").unwrap();
    assert_eq!(power.users(pra), 1);
    assert_eq!((integer(&mut aml, "\\PRA.CNT", std::vec![]), integer(&mut aml, "\\PRB.CNT", std::vec![])), (2, 2));
}

#[test]
fn a_power_resource_list_naming_something_else_is_refused() {
    use device_power::{DevicePower, State};
    let mut aml = powered();
    let mut power = DevicePower::new();
    let dev3 = aml.find("\\DEV3").unwrap();
    // DEV3's _PR0 names a device: its change fails - nothing is
    // switched on a list that makes no sense - and the others' counts
    // are as they were.
    assert!(power.set(&mut aml, dev3, State::D3).is_err());
    assert_eq!(integer(&mut aml, "\\PRA.CNT", std::vec![]), 0);
    let pra = aml.find("\\PRA").unwrap();
    assert_eq!(power.users(pra), 2);
}
