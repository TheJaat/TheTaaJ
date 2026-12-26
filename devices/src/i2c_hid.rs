//! HID-over-I2C devices as the firmware describes them (i2c-hid-1,
//! K220): a laptop's touchpad (and touchscreen) is on no bus that can be
//! enumerated - the ACPI namespace says where it is.
//!
//! A touchpad is a device whose `_HID` or `_CID` is `PNP0C50` (or
//! `ACPI0C50`). Its `_CRS` gives an `I2cSerialBus` - its address, the
//! bus's speed, and the path of the controller it is on - and usually a
//! `GpioInt`, the pin its interrupt is on. `_DSM` with HID over I2C's
//! GUID, function 1, gives the register its HID descriptor is read from.
//! The controller is a device of its own; on Intel's chipsets a PCI
//! function, whose `_ADR` says which (device << 16 | function), and
//! whose `SSCN`/`FMCN` may give the bus's SCL counts for 100 and 400 kHz
//! (and the SDA hold) as the board was measured - Linux prefers them to
//! counts worked out from the clock.
//!
//! `power` runs the interpreter and finds them (`find`); the touchpad's
//! driver, `i2chid`, is given its controller by init and asks power for
//! what is on it (abi::power::I2C_HID): the answer is `encode`d here and
//! `decode`d there. Host-tested on tools/fake-ssdt.py's `--touchpad`
//! table; the encoding is fuzzed.

use alloc::string::String;
use alloc::vec::Vec;
use aml::resource::Resource;
use aml::{Host, Interpreter, Object};

/// The IDs a HID-over-I2C device has, as `_HID` or `_CID`.
pub const IDS: &[&str] = &["PNP0C50", "ACPI0C50"];

/// HID over I2C's `_DSM` GUID (3CDFF6F7-4267-4555-AD05-B30A3D8938DE),
/// as ToUUID lays it out.
pub const DSM_GUID: [u8; 16] = [0xF7, 0xF6, 0xDF, 0x3C, 0x67, 0x42, 0x55, 0x45, 0xAD, 0x05, 0xB3, 0x0A, 0x3D, 0x89, 0x38, 0xDE];

/// The SCL high and low counts and the SDA hold, as `SSCN` or `FMCN`
/// give them.
pub type Counts = (u16, u16, u16);

/// One HID-over-I2C device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touchpad {
    /// Its path in the namespace (cut to PATH_MAX bytes when sent).
    pub path: String,
    /// Its controller's PCI device and function, from the controller's
    /// `_ADR` (bus 0 - where Intel's Serial IO functions are). None for a
    /// controller that is not on PCI (AMD's, Intel's older ones).
    pub pci: Option<(u8, u8)>,
    pub address: u16,
    /// The bus's speed in Hz.
    pub speed: u32,
    /// The register its HID descriptor is read from (`_DSM`).
    pub descriptor_register: u16,
    /// Its interrupt's GPIO pin, if `_CRS` gives one.
    pub gpio: Option<u16>,
    /// The controller's `SSCN` and `FMCN`.
    pub standard: Option<Counts>,
    pub fast: Option<Counts>,
}

/// The touchpads on this machine, and what kept others out (one line
/// each, for the log).
pub fn find(aml: &mut Interpreter, host: &mut dyn Host) -> (Vec<Touchpad>, Vec<String>) {
    let devices = aml.devices(host);
    find_in(aml, host, &devices)
}

/// The same among `devices`, the namespace's as `Interpreter::devices`
/// gave them - for a caller that looks at them for more (power: the
/// controllers only ACPI describes, acpi_pins).
pub fn find_in(aml: &mut Interpreter, host: &mut dyn Host, devices: &[aml::Device]) -> (Vec<Touchpad>, Vec<String>) {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    for device in devices {
        if !wanted(device) {
            continue;
        }
        let Some((address, ten_bit, speed, controller)) = device.resources.iter().find_map(|r| match r {
            Resource::I2c { address, ten_bit, speed, controller } => Some((*address, *ten_bit, *speed, controller.as_str())),
            _ => None,
        }) else {
            problems.push(alloc::format!("{}: no I2cSerialBus in its _CRS", device.path));
            continue;
        };
        if ten_bit {
            problems.push(alloc::format!("{}: a 10-bit address ({address:#x}) - not driven", device.path));
            continue;
        }
        let register = match descriptor_register(aml, &device.path, host) {
            Ok(register) => register,
            Err(why) => {
                problems.push(alloc::format!("{}: its _DSM gave no HID descriptor register ({why})", device.path));
                continue;
            }
        };
        let gpio = gpio_pin(&device.resources);
        let controller = full_path(controller);
        let adr = devices.iter().find(|d| d.path == controller).and_then(|d| d.adr);
        let pci = adr.and_then(pci_of);
        let mut read_counts = |method: &str| counts(aml.evaluate(&alloc::format!("{controller}.{method}"), &[], host).ok()?);
        let (standard, fast) = (read_counts("SSCN"), read_counts("FMCN"));
        found.push(Touchpad { path: device.path.clone(), pci, address, speed, descriptor_register: register, gpio, standard, fast });
    }
    (found, problems)
}

/// A HID-over-I2C device that is there: one of IDS as its `_HID` or a
/// `_CID`, and `_STA`'s "present" bit set.
pub(crate) fn wanted(device: &aml::Device) -> bool {
    let ids = device.hid.iter().chain(device.cids.iter());
    ids.into_iter().any(|id| IDS.contains(&id.as_str())) && device.status & 1 != 0
}

/// The first pin of the first `GpioInt` (not a `GpioIo`): the interrupt.
fn gpio_pin(resources: &[Resource]) -> Option<u16> {
    resources.iter().find_map(|r| match r {
        Resource::Gpio { interrupt: true, pins, .. } => pins.first().copied(),
        _ => None,
    })
}

/// A PCI function's `_ADR` (device << 16 | function) as a device (0-31)
/// and function (0-7); None if it is not one.
fn pci_of(adr: u64) -> Option<(u8, u8)> {
    Some((u8::try_from(adr >> 16).ok().filter(|&d| d < 32)?, u8::try_from(adr & 0xFFFF).ok().filter(|&f| f < 8)?))
}

/// `_DSM (GUID, 1, 1, Package () {})`: the HID descriptor's register.
fn descriptor_register(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Result<u16, String> {
    let args = [Object::Buffer(DSM_GUID.to_vec()), Object::Integer(1), Object::Integer(1), Object::Package(Vec::new())];
    match aml.evaluate(&alloc::format!("{device}._DSM"), &args, host) {
        Ok(Object::Integer(n)) => u16::try_from(n).map_err(|_| alloc::format!("{n:#x} is no register")),
        // A buffer of up to 2 bytes, as some firmware returns integers.
        Ok(Object::Buffer(b)) if (1..=2).contains(&b.len()) && b.iter().any(|&x| x != 0) => Ok(u16::from_le_bytes([b[0], *b.get(1).unwrap_or(&0)])),
        Ok(other) => Err(alloc::format!("it answered {}", kind(&other))),
        Err(error) => Err(alloc::format!("{error:?}")),
    }
}

fn kind(object: &Object) -> &'static str {
    match object {
        Object::Buffer(_) => "a buffer",
        Object::String(_) => "a string",
        Object::Package(_) => "a package",
        _ => "something else",
    }
}

/// A package of three integers, each a u16.
fn counts(object: Object) -> Option<Counts> {
    let Object::Package(items) = object else { return None };
    let n = |i: usize| match items.get(i) {
        Some(Object::Integer(v)) => u16::try_from(*v).ok(),
        _ => None,
    };
    if items.len() != 3 {
        return None;
    }
    Some((n(0)?, n(1)?, n(2)?))
}

/// "\\_SB.PCI0.I2C1" as the namespace names it: each segment four
/// characters, padded with '_' ("\\_SB_.PCI0.I2C1").
pub fn full_path(path: &str) -> String {
    let (root, rest) = match path.strip_prefix('\\') {
        Some(rest) => ("\\", rest),
        None => ("", path),
    };
    let mut out = String::from(root);
    for (n, segment) in rest.split('.').filter(|s| !s.is_empty()).enumerate() {
        if n > 0 {
            out.push('.');
        }
        out.push_str(segment);
        for _ in segment.len()..4 {
            out.push('_');
        }
    }
    out
}

/// The most devices in one answer, and the longest path sent.
pub const ANSWER_MAX: usize = 4;
pub const PATH_MAX: usize = 48;
/// One device's bytes besides its path.
const FIXED: usize = 3 + 2 + 4 + 2 + 2 + 2 * (1 + 6) + 1;

/// The answer to I2C_HID: a count, then each device - its PCI device
/// and function (0xFF 0xFF: not on PCI) and a flag byte (bit 0 a GPIO
/// pin, bit 1 SSCN, bit 2 FMCN), address, speed, register, pin, SSCN,
/// FMCN (each u16 or u32 little-endian; absent ones 0), the path's
/// length and the path. At most ANSWER_MAX devices; the rest left out.
pub fn encode(list: &[Touchpad]) -> Vec<u8> {
    let mut out = Vec::new();
    let list = &list[..list.len().min(ANSWER_MAX)];
    out.push(list.len() as u8);
    for t in list {
        let (device, function) = t.pci.unwrap_or((0xFF, 0xFF));
        let flags = u8::from(t.gpio.is_some()) | u8::from(t.standard.is_some()) << 1 | u8::from(t.fast.is_some()) << 2;
        out.extend_from_slice(&[device, function, flags]);
        out.extend_from_slice(&t.address.to_le_bytes());
        out.extend_from_slice(&t.speed.to_le_bytes());
        out.extend_from_slice(&t.descriptor_register.to_le_bytes());
        out.extend_from_slice(&t.gpio.unwrap_or(0).to_le_bytes());
        for counts in [t.standard, t.fast] {
            let (h, l, hold) = counts.unwrap_or((0, 0, 0));
            out.push(0);
            for v in [h, l, hold] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        let path = cut(&t.path);
        out.push(path.len() as u8);
        out.extend_from_slice(path.as_bytes());
    }
    out
}

/// `path` cut to PATH_MAX bytes, on a character's boundary.
fn cut(path: &str) -> &str {
    let mut end = path.len().min(PATH_MAX);
    while !path.is_char_boundary(end) {
        end -= 1;
    }
    &path[..end]
}

/// `encode`'s bytes read back: None if they are not exactly that.
pub fn decode(bytes: &[u8]) -> Option<Vec<Touchpad>> {
    let (&count, mut rest) = bytes.split_first()?;
    if usize::from(count) > ANSWER_MAX {
        return None;
    }
    let mut list = Vec::new();
    for _ in 0..count {
        let fixed = rest.get(..FIXED)?;
        let u16_at = |at: usize| u16::from_le_bytes([fixed[at], fixed[at + 1]]);
        let (device, function, flags) = (fixed[0], fixed[1], fixed[2]);
        if flags > 0b111 || fixed[13] != 0 || fixed[20] != 0 {
            return None;
        }
        let pci = match (device, function) {
            (0xFF, 0xFF) => None,
            (d, f) if d < 32 && f < 8 => Some((d, f)),
            _ => return None,
        };
        let counts = |at: usize, on: bool| on.then(|| (u16_at(at), u16_at(at + 2), u16_at(at + 4)));
        // What a flag says is absent is 0, as `encode` writes it: one
        // answer has one encoding.
        let zero = |at: usize, length: usize| fixed[at..at + length].iter().all(|&b| b == 0);
        if (flags & 1 == 0 && !zero(11, 2)) || (flags & 2 == 0 && !zero(14, 6)) || (flags & 4 == 0 && !zero(21, 6)) {
            return None;
        }
        let length = usize::from(fixed[FIXED - 1]);
        if length > PATH_MAX {
            return None;
        }
        let path = core::str::from_utf8(rest.get(FIXED..FIXED + length)?).ok()?;
        list.push(Touchpad {
            path: String::from(path),
            pci,
            address: u16_at(3),
            speed: u32::from_le_bytes([fixed[5], fixed[6], fixed[7], fixed[8]]),
            descriptor_register: u16_at(9),
            gpio: (flags & 1 != 0).then(|| u16_at(11)),
            standard: counts(14, flags & 2 != 0),
            fast: counts(21, flags & 4 != 0),
        });
        rest = &rest[FIXED + length..];
    }
    rest.is_empty().then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aml::Error;

    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, Error> {
            Err(Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), Error> {
            Err(Error::Host(space))
        }
    }

    /// The fake SSDT's controller lives in \_SB.PCI0, as on QEMU's PCs:
    /// a scope for it first.
    fn loaded() -> Interpreter {
        let mut aml = Interpreter::new();
        // DefinitionBlock with Device (\_SB.PCI0) {} - what QEMU's DSDT has.
        let mut dsdt = alloc::vec::Vec::from(&b"DSDT\0\0\0\0\x02\0TAAJ  TAAJFAKE\x01\0\0\0TAAJ\x01\0\0\0"[..]);
        dsdt.extend_from_slice(b"\x10\x0D\\_SB_\x5B\x82\x05PCI0");
        // (Scope's PkgLength covers its name and the device.)
        let scope_len = 1 + 5 + 7;
        dsdt[37] = scope_len as u8;
        let length = dsdt.len() as u32;
        dsdt[4..8].copy_from_slice(&length.to_le_bytes());
        let sum = dsdt.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        dsdt[9] = 0u8.wrapping_sub(sum);
        aml.load(&dsdt, &mut Nothing).expect("the DSDT loads");
        aml.load(include_bytes!("../testdata/ssdt-touchpad.aml"), &mut Nothing).expect("the fake SSDT loads");
        aml
    }

    #[test]
    fn a_touchpad_is_found_with_its_controller_and_an_absent_one_left_out() {
        let mut aml = loaded();
        let (found, problems) = find(&mut aml, &mut Nothing);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            found,
            [Touchpad {
                path: "\\_SB_.PCI0.I2C1.TPD0".into(),
                pci: Some((0x15, 1)),
                address: 0x15,
                speed: 400_000,
                descriptor_register: 0x20,
                gpio: Some(0x55),
                standard: Some((0x1B0, 0x1FB, 0x3E)),
                fast: Some((0x6E, 0xD0, 0x3E)),
            }]
        );
        // Only function 1 of _DSM answers; another GUID does not.
        let args = [Object::Buffer(alloc::vec![0; 16]), Object::Integer(1), Object::Integer(1), Object::Package(Vec::new())];
        assert_eq!(aml.evaluate("\\_SB_.PCI0.I2C1.TPD0._DSM", &args, &mut Nothing), Ok(Object::Buffer(alloc::vec![0])));
        assert!(descriptor_register(&mut aml, "\\_SB_.PCI0.I2C1.TPD9", &mut Nothing).is_err());
    }

    #[test]
    fn paths_counts_and_registers_read_as_firmware_gives_them() {
        assert_eq!(full_path("\\_SB.PCI0.I2C1"), "\\_SB_.PCI0.I2C1");
        assert_eq!(full_path("\\_SB_.PC00.I2C"), "\\_SB_.PC00.I2C_");
        assert_eq!(full_path("I2C1"), "I2C1");
        let int = Object::Integer;
        assert_eq!(counts(Object::Package(alloc::vec![int(1), int(2), int(3)])), Some((1, 2, 3)));
        assert_eq!(counts(Object::Package(alloc::vec![int(1), int(2)])), None, "two: not counts");
        assert_eq!(counts(Object::Package(alloc::vec![int(1), int(2), int(0x10000)])), None, "past a u16");
        assert_eq!(counts(int(5)), None);
        assert_eq!(counts(Object::Package(alloc::vec![int(1), int(2), int(3), int(4)])), None, "four: not counts");
        // _ADR: device 31 function 7 is the last; 32 or function 8 none.
        assert_eq!(pci_of(0x001F_0007), Some((31, 7)));
        assert_eq!(pci_of(0x0020_0000), None);
        assert_eq!(pci_of(0x0015_0008), None);
        // The interrupt: the first GpioInt's first pin, never a GpioIo's.
        let gpio = |interrupt, pins: &[u16]| Resource::Gpio { interrupt, pins: pins.to_vec(), controller: "\\_SB.GPO0".into(), level: true, polarity: 1 };
        assert_eq!(gpio_pin(&[gpio(false, &[1]), gpio(true, &[7, 8]), gpio(true, &[9])]), Some(7));
        assert_eq!(gpio_pin(&[gpio(false, &[1])]), None);
        // Present is _STA's bit 0, whatever the others say; _CID counts.
        let device = |hid: Option<&str>, cids: &[&str], status| aml::Device {
            path: "\\X".into(),
            hid: hid.map(String::from),
            cids: cids.iter().map(|c| String::from(*c)).collect(),
            uid: None,
            adr: None,
            status,
            resources: Vec::new(),
            problems: Vec::new(),
        };
        assert!(wanted(&device(Some("ELAN0001"), &["PNP0C50"], 0x01)));
        assert!(wanted(&device(Some("ACPI0C50"), &[], 0x0F)));
        assert!(!wanted(&device(Some("ELAN0001"), &["PNP0C50"], 0x0E)), "enabled and shown, but not present");
        assert!(!wanted(&device(Some("PNP0C0A"), &["PNP0C0B"], 0x0F)));
    }

    fn sample() -> Touchpad {
        Touchpad {
            path: "\\_SB_.PCI0.I2C1.TPD0".into(),
            pci: Some((0x15, 1)),
            address: 0x2C,
            speed: 400_000,
            descriptor_register: 0x20,
            gpio: Some(0x55),
            standard: Some((0x1B0, 0x1FB, 0x3E)),
            fast: None,
        }
    }

    #[test]
    fn the_answer_is_read_back_as_it_was_and_anything_else_refused() {
        let other = Touchpad { pci: None, gpio: None, standard: None, fast: Some((1, 2, 3)), path: alloc::format!("a{}", "é".repeat(30)), ..sample() };
        let list = [sample(), other.clone()];
        let bytes = encode(&list);
        let back = decode(&bytes).unwrap();
        assert_eq!(back[0], sample());
        // The long path cut to 48 bytes, on a character's boundary.
        assert_eq!(back[1], Touchpad { path: alloc::format!("a{}", "é".repeat(23)), ..other });
        assert_eq!(decode(&encode(&[])), Some(Vec::new()));
        // Five: the fifth left out.
        assert_eq!(decode(&encode(&[sample(), sample(), sample(), sample(), sample()])).unwrap().len(), ANSWER_MAX);
        // Cut short, one byte too many, a count too high, a bad flag, a
        // device past 31: refused.
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(decode(&[5]), None);
        assert_eq!(decode(&[]), None);
        let mut bad = bytes.clone();
        bad[3] = 8;
        assert_eq!(decode(&bad), None);
        let mut bad = bytes.clone();
        bad[1] = 32;
        assert_eq!(decode(&bad), None);
        let mut bad = bytes.clone();
        bad[2] = 9;
        assert_eq!(decode(&bad), None);
        let mut bad = bytes.clone();
        bad[1 + 13] = 1;
        assert_eq!(decode(&bad), None, "a reserved byte set");
        // The second device has no GPIO pin: a pin's bytes set refused.
        let second = 1 + FIXED + "\\_SB_.PCI0.I2C1.TPD0".len() + 1;
        let mut bad = bytes.clone();
        bad[second + 11] = 1;
        assert_eq!(decode(&bad), None, "a pin with no flag for it");
        let mut bad = encode(&[sample()]);
        bad[1 + 21] = 1;
        assert_eq!(decode(&bad), None, "FMCN's counts with no flag for them");
        // Five whole devices, or a whole path past PATH_MAX: refused, not
        // only for being cut short.
        let one = &encode(&[sample()])[1..];
        let five = [&[5u8][..], one, one, one, one, one].concat();
        assert_eq!(decode(&five), None);
        let mut long = encode(&[Touchpad { path: String::new(), ..sample() }]);
        *long.last_mut().unwrap() = PATH_MAX as u8 + 1;
        long.extend_from_slice(&[b'a'; PATH_MAX + 1]);
        assert_eq!(decode(&long), None);
        let mut bad = bytes;
        bad[1 + FIXED - 1] = PATH_MAX as u8 + 1;
        assert_eq!(decode(&bad), None, "a path longer than any sent");
    }
}
