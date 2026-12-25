//! The firmware's PCI_Config regions through power's configuration
//! windows (aml::pci_config, k13-pci-1): a table loaded, `_REG
//! (PCI_Config, 1)` run where a window is, the PCI routing worked out
//! (which sets unset links with `_SRS`), then every method run - as
//! power does with a machine's DSDT - against configuration space and
//! two windows on the ISA bridge's PIRQ registers (00:1f.0, 0x60-0x63
//! and 0x68-0x6b, power.service's), the other spaces answering from
//! the input's bytes.
//!
//! The property: no panic, and no write reaches the kernel outside a
//! window - nothing in the standard header, nothing on a function
//! without a window, nothing past 256 bytes, nothing unaligned or wider
//! than 32 bits. The kernel here checks each as device.rs does, and
//! fails the run if the host ever let one through.
#![no_main]
use aml::pci_config::{self, Config, Function, Windows};
use aml::{Error, Host, Interpreter, Object};

const LPC: Function = Function { bus: 0, device: 0x1F, function: 0 };
const WINDOWS: [(u64, u16, u16); 2] = [(1, 0x60, 0x64), (2, 0x68, 0x6C)];

/// The kernel's side: the LPC bridge's 256 bytes, every write checked.
struct Kernel {
    space: [u8; 256],
}

impl Config for Kernel {
    fn read(&mut self, window: u64, offset: u16, bytes: u8) -> Option<u32> {
        assert!(WINDOWS.iter().any(|w| w.0 == window), "a read through no window");
        assert!(matches!(bytes, 1 | 2 | 4) && offset % u16::from(bytes) == 0 && offset + u16::from(bytes) <= 256, "a read the kernel refuses: {offset:#x}, {bytes}");
        Some((0..bytes).fold(0, |v, i| v | u32::from(self.space[usize::from(offset + u16::from(i))]) << (8 * i)))
    }
    fn write(&mut self, window: u64, offset: u16, bytes: u8, value: u32) -> Option<()> {
        let &(_, first, end) = WINDOWS.iter().find(|w| w.0 == window).expect("a write through no window");
        assert!(matches!(bytes, 1 | 2 | 4) && offset % u16::from(bytes) == 0, "an unaligned write: {offset:#x}, {bytes}");
        assert!(offset >= 0x40 && offset >= first && offset + u16::from(bytes) <= end, "a write outside its window: {offset:#x}, {bytes}");
        assert!(bytes == 4 || value >> (8 * bytes) == 0, "a value wider than its write");
        for i in 0..bytes {
            self.space[usize::from(offset + u16::from(i))] = (value >> (8 * i)) as u8;
        }
        Some(())
    }
}

struct Board<'a> {
    windows: Windows<Kernel>,
    bytes: &'a [u8],
    at: usize,
}

impl Host for Board<'_> {
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, Error> {
        if space == aml::space::PCI_CONFIG {
            return self.windows.read(address, bits).map_err(|_| Error::Host(space));
        }
        if self.bytes.is_empty() {
            return Err(Error::Host(space));
        }
        let mut value = 0u64;
        for i in 0..usize::from(bits.min(64) / 8).max(1) {
            value |= u64::from(self.bytes[(self.at + i) % self.bytes.len()]) << (8 * i);
        }
        self.at = self.at.wrapping_add(address as usize).wrapping_add(1);
        Ok(value)
    }
    fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), Error> {
        if space == aml::space::PCI_CONFIG {
            return self.windows.write(address, bits, value).map_err(|_| Error::Host(space));
        }
        Ok(())
    }
    fn may_write(&mut self, space: u8, address: u64, bits: u8) -> bool {
        space != aml::space::PCI_CONFIG || self.windows.may_write(address, bits)
    }
}

const METHODS: usize = 64;
const ARGUMENTS: [u64; 3] = [0, 1, u64::MAX];

fuzz::fuzz_target!(|data: &[u8]| {
    let mut windows = Windows::new(Kernel { space: core::array::from_fn(|i| data.get(36 + i).copied().unwrap_or(i as u8)) });
    for (handle, first, end) in WINDOWS {
        windows.add(LPC, first as u8, (end - 1) as u8, handle).unwrap();
    }
    let mut host = Board { windows, bytes: data.get(36..).unwrap_or(&[]), at: 0 };
    let mut aml = Interpreter::new();
    let _ = aml.load(data, &mut host);
    let _ = pci_config::connect(&mut aml, &mut host, &|f| f == LPC);
    let _ = aml::routing::routes(&mut aml, &mut host);
    let methods: Vec<(String, u8)> = aml
        .names()
        .filter_map(|(path, object)| match object {
            Object::Method(m) => Some((path.clone(), m.args)),
            _ => None,
        })
        .take(METHODS)
        .collect();
    for (path, arity) in &methods {
        for value in ARGUMENTS {
            let args: Vec<Object> = (0..*arity).map(|_| Object::Integer(value)).collect();
            let _ = aml.evaluate(path, &args, &mut host);
        }
    }
    let _ = aml.devices(&mut host);
});
