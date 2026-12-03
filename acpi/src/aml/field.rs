//! Fields: reading and writing the bits of an operation region.
//!
//! A field is some bits of a region, reached in accesses of a width
//! (a byte, a word, a double word): reading one reads every access its
//! bits touch and takes them out; writing one writes each access, the
//! access's other bits read first, or ones, or zeros - as the field's
//! update rule says. An index field reaches its bits through two other
//! fields (the offset written to the one, the data read from the other);
//! a bank field writes its bank's number first.
//!
//! The accesses themselves are the host's (`Host::read`, `write`): the
//! region's space says which (memory, I/O ports, PCI configuration
//! space, the embedded controller). A PCI region's device is the one
//! the region is declared in: its `_ADR` gives the device and function,
//! the bus is the root bridge's `_BBN` or a bridge's secondary bus.

use alloc::vec::Vec;

use super::namespace::Seg;
use super::value::{space, Field, FieldKind, Object, Value};
use super::{Error, Host, Interpreter, Result, Space};

/// The most bits one field may have: 4096 bytes (an embedded
/// controller's whole space is 256).
const MAX_FIELD_BITS: u64 = 4096 * 8;

impl<H: Host> Interpreter<H> {
    /// Reads a field. Counted as a level of nesting: an index field's
    /// data can be another index field, and so on.
    pub(super) fn read_field(&mut self, field: &Field, node: usize) -> Result<Value> {
        self.enter()?;
        let value = self.read_field_inner(field, node);
        self.leave();
        value
    }

    pub(super) fn write_field(&mut self, field: &Field, value: &Value) -> Result<()> {
        self.enter()?;
        let done = self.write_field_inner(field, value);
        self.leave();
        done
    }

    fn read_field_inner(&mut self, field: &Field, _node: usize) -> Result<Value> {
        if field.bit_length == 0 {
            return Ok(Value::Integer(0));
        }
        if field.bit_length > MAX_FIELD_BITS {
            return Err(Error::new("a field bigger than 4096 bytes"));
        }
        let width = self.width_of(field)?;
        let unit_bits = u64::from(width) * 8;
        let end = field.bit_offset + field.bit_length;
        let mut out = alloc::vec![0u8; field.bit_length.div_ceil(8) as usize];
        for unit in field.bit_offset / unit_bits..end.div_ceil(unit_bits) {
            let raw = self.read_unit(&field.kind, unit * u64::from(width), width)?;
            let unit_start = unit * unit_bits;
            for bit in field.bit_offset.max(unit_start)..end.min(unit_start + unit_bits) {
                if raw >> (bit - unit_start) & 1 != 0 {
                    let i = (bit - field.bit_offset) as usize;
                    out[i / 8] |= 1 << (i % 8);
                }
            }
        }
        Ok(if field.bit_length <= u64::from(self.bits) {
            Value::Integer(out.iter().rev().fold(0u64, |sum, &b| sum << 8 | u64::from(b)))
        } else {
            Value::buffer(out)
        })
    }

    fn write_field_inner(&mut self, field: &Field, value: &Value) -> Result<()> {
        if field.bit_length == 0 {
            return Ok(());
        }
        if field.bit_length > MAX_FIELD_BITS {
            return Err(Error::new("a field bigger than 4096 bytes"));
        }
        let bytes: Vec<u8> = match value {
            Value::Integer(n) => n.to_le_bytes().to_vec(),
            Value::Buffer(_) | Value::String(_) => value.to_bytes(self.bits)?,
            other => self.integer(other)?.to_le_bytes().to_vec(),
        };
        let bit = |i: u64| bytes.get((i / 8) as usize).is_some_and(|b| b >> (i % 8) & 1 != 0);
        let width = self.width_of(field)?;
        let unit_bits = u64::from(width) * 8;
        let all = if unit_bits == 64 { u64::MAX } else { (1u64 << unit_bits) - 1 };
        let end = field.bit_offset + field.bit_length;
        for unit in field.bit_offset / unit_bits..end.div_ceil(unit_bits) {
            let unit_start = unit * unit_bits;
            let (mut mask, mut new) = (0u64, 0u64);
            for b in field.bit_offset.max(unit_start)..end.min(unit_start + unit_bits) {
                mask |= 1 << (b - unit_start);
                if bit(b - field.bit_offset) {
                    new |= 1 << (b - unit_start);
                }
            }
            let rest = if mask == all {
                0
            } else {
                match field.update {
                    0 => self.read_unit(&field.kind, unit * u64::from(width), width)?,
                    1 => all,
                    _ => 0,
                }
            };
            self.write_unit(&field.kind, unit * u64::from(width), width, (rest & !mask) | new)?;
        }
        Ok(())
    }

    /// The width of the field's accesses, in bytes. "Any" is the
    /// smallest that holds the whole field in one aligned access - so
    /// a 16-bit register is read as one word - else the widest the
    /// space allows if the field is wider, else bytes.
    fn width_of(&mut self, field: &Field) -> Result<u8> {
        let widest = match &field.kind {
            FieldKind::Region(r) | FieldKind::Bank { region: r, .. } => match self.region(*r)?.space {
                space::MEMORY => 8,
                space::EMBEDDED_CONTROL | space::CMOS => 1,
                _ => 4,
            },
            FieldKind::Index { .. } => 1,
        };
        if field.access != 0 {
            return Ok(field.access);
        }
        let end = field.bit_offset + field.bit_length;
        for width in [1u8, 2, 4, 8].into_iter().filter(|&w| w <= widest) {
            let bits = u64::from(width) * 8;
            if field.bit_offset / bits == (end - 1) / bits {
                return Ok(width);
            }
        }
        Ok(if field.bit_length >= u64::from(widest) * 8 { widest } else { 1 })
    }

    fn region(&self, node: usize) -> Result<super::value::Region> {
        match &self.ns.node(self.unalias(node)).object {
            Object::Region(region) => Ok(region.clone()),
            _ => Err(Error::named("a field in something that is not a region", self.ns.node(node).name)),
        }
    }

    fn read_unit(&mut self, kind: &FieldKind, offset: u64, width: u8) -> Result<u64> {
        match kind {
            FieldKind::Region(r) => self.region_access(*r, offset, width, None),
            FieldKind::Bank { region, bank, value } => {
                self.store_integer(*bank, *value)?;
                self.region_access(*region, offset, width, None)
            }
            FieldKind::Index { index, data } => {
                self.store_integer(*index, offset)?;
                let value = self.node_integer(*data)?;
                Ok(value)
            }
        }
    }

    fn write_unit(&mut self, kind: &FieldKind, offset: u64, width: u8, value: u64) -> Result<()> {
        match kind {
            FieldKind::Region(r) => self.region_access(*r, offset, width, Some(value)).map(|_| ()),
            FieldKind::Bank { region, bank, value: number } => {
                self.store_integer(*bank, *number)?;
                self.region_access(*region, offset, width, Some(value)).map(|_| ())
            }
            FieldKind::Index { index, data } => {
                self.store_integer(*index, offset)?;
                self.store_integer(*data, value)
            }
        }
    }

    fn store_integer(&mut self, node: usize, value: u64) -> Result<()> {
        match self.ns.node(self.unalias(node)).object.clone() {
            Object::Field(field) => self.write_field(&field, &Value::Integer(value)),
            _ => Err(Error::named("an index or bank that is not a field", self.ns.node(node).name)),
        }
    }

    fn node_integer(&mut self, node: usize) -> Result<u64> {
        match self.ns.node(self.unalias(node)).object.clone() {
            Object::Field(field) => {
                let value = self.read_field(&field, node)?;
                self.integer(&value)
            }
            _ => Err(Error::named("an index field's data that is not a field", self.ns.node(node).name)),
        }
    }

    /// One access to a region: a read, or a write of `value`.
    fn region_access(&mut self, node: usize, offset: u64, width: u8, value: Option<u64>) -> Result<u64> {
        let region = self.region(node)?;
        if offset.checked_add(u64::from(width)).is_none_or(|end| end > region.length) {
            return Err(Error::named("a field access past its region's end", self.ns.node(node).name));
        }
        let address = region.base.checked_add(offset).ok_or(Error::new("a region at an address that overflows"))?;
        let space = match region.space {
            space::MEMORY => Space::Memory,
            space::IO => Space::Io,
            space::PCI_CONFIG => self.pci_address(node)?,
            space::EMBEDDED_CONTROL => Space::EmbeddedControl,
            other => Space::Other(other),
        };
        let name = self.ns.node(node).name;
        match value {
            None => self.host.read(space, address, width).map_err(|why| Error::named(why, name)),
            Some(value) => self.host.write(space, address, width, value).map(|_| 0).map_err(|why| Error::named(why, name)),
        }
    }

    /// The PCI function a PCI_Config region is in: the device that
    /// declares it.
    fn pci_address(&mut self, region: usize) -> Result<Space> {
        let device = self.enclosing_device(region).ok_or(Error::named("a PCI region in no device", self.ns.node(region).name))?;
        let address = self.child_integer(device, *b"_ADR")?.unwrap_or(0);
        let bus = if self.is_pci_root(device) { self.child_integer(device, *b"_BBN")?.unwrap_or(0) as u8 } else { self.bus_of(device)? };
        Ok(Space::PciConfig { segment: 0, bus, device: (address >> 16) as u8 & 0x1F, function: address as u8 & 0x7 })
    }

    /// The bus a device is on: its parent's - a root bridge's `_BBN`,
    /// or a PCI bridge's secondary bus (read from the bridge).
    pub(super) fn bus_of(&mut self, device: usize) -> Result<u8> {
        self.enter()?;
        let bus = self.bus_of_inner(device);
        self.leave();
        bus
    }

    fn bus_of_inner(&mut self, device: usize) -> Result<u8> {
        let Some(parent) = self.enclosing_device(device) else { return Ok(0) };
        if self.is_pci_root(parent) {
            return Ok(self.child_integer(parent, *b"_BBN")?.unwrap_or(0) as u8);
        }
        let parent_bus = self.bus_of(parent)?;
        let address = self.child_integer(parent, *b"_ADR")?.unwrap_or(0);
        let bridge = Space::PciConfig { segment: 0, bus: parent_bus, device: (address >> 16) as u8 & 0x1F, function: address as u8 & 0x7 };
        // The secondary bus number: byte 0x19 of a bridge's header.
        self.host.read(bridge, 0x19, 1).map(|n| n as u8).map_err(|why| Error::new(why))
    }

    /// The nearest device above `node`.
    pub(super) fn enclosing_device(&self, node: usize) -> Option<usize> {
        let mut at = self.ns.node(node).parent;
        loop {
            if matches!(self.ns.node(at).object, Object::Device) {
                return Some(at);
            }
            if at == super::namespace::ROOT {
                return None;
            }
            at = self.ns.node(at).parent;
        }
    }

    /// A device's child object as an integer: None if there is none.
    pub(super) fn child_integer(&mut self, device: usize, name: Seg) -> Result<Option<u64>> {
        let Some(child) = self.ns.child(device, name) else { return Ok(None) };
        let value = self.node_value_plain(child)?;
        Ok(Some(self.integer(&value)?))
    }
}
