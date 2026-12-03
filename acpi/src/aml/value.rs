//! What AML computes with (`Value`), and what the namespace holds
//! (`Object`).
//!
//! Buffers and packages are shared (`Rc<RefCell<..>>`): AML can point
//! into one - `Index (PKG, 2)`, `CreateDWordField (BUF, 4, X)` - and a
//! write through the pointer must change the object itself. Storing one
//! somewhere (`Store`, a `Name`) copies it, as ACPI says; handing one to
//! a method, or returning it, does not.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use super::namespace::Path;
use super::{Error, Result};

pub type Bytes = Rc<RefCell<Vec<u8>>>;
pub type Elements = Rc<RefCell<Vec<Value>>>;

#[derive(Clone, Debug)]
pub enum Value {
    Uninitialized,
    Integer(u64),
    /// Its bytes, without the terminating 0.
    String(Vec<u8>),
    Buffer(Bytes),
    Package(Elements),
    Reference(Reference),
    /// A name in a package that named nothing when the package was
    /// made (often a device declared further on), with the scope it was
    /// written in: looked up when it is used.
    Unresolved(Path, usize),
}

/// What `RefOf` and `Index` make.
#[derive(Clone, Debug)]
pub enum Reference {
    /// A named object.
    Node(usize),
    /// A package's element.
    Element(Elements, usize),
    /// A buffer's byte.
    Byte(Bytes, usize),
}

impl Value {
    pub fn buffer(bytes: Vec<u8>) -> Value {
        Value::Buffer(Rc::new(RefCell::new(bytes)))
    }

    pub fn package(elements: Vec<Value>) -> Value {
        Value::Package(Rc::new(RefCell::new(elements)))
    }

    /// A copy that shares nothing: what a store makes.
    pub fn copied(&self) -> Value {
        match self {
            Value::Buffer(b) => Value::buffer(b.borrow().clone()),
            Value::Package(p) => Value::package(p.borrow().iter().map(Value::copied).collect()),
            other => other.clone(),
        }
    }

    /// How deep packages are nested in it (0: not a package), counted
    /// no further than `limit`.
    pub fn nesting(&self, limit: usize) -> usize {
        match self {
            Value::Package(_) if limit == 0 => 1,
            Value::Package(p) => 1 + p.borrow().iter().map(|e| e.nesting(limit - 1)).max().unwrap_or(0),
            _ => 0,
        }
    }

    /// ACPI's object type number (`ObjectType`): only the kinds a
    /// value can be; named objects' kinds are `Object::type_number`.
    pub fn type_number(&self) -> u64 {
        match self {
            Value::Uninitialized => 0,
            Value::Integer(_) => 1,
            Value::String(_) => 2,
            Value::Buffer(_) => 3,
            Value::Package(_) => 4,
            // A reference's type is that of what it refers to; the
            // interpreter looks through it before asking.
            Value::Reference(_) | Value::Unresolved(..) => 0,
        }
    }

    /// The value as an integer, by ACPI's implicit conversion: a buffer's
    /// first bytes (little-endian), a string read as hexadecimal digits.
    pub fn to_integer(&self, bits: u8) -> Result<u64> {
        let mask = mask(bits);
        match self {
            Value::Integer(n) => Ok(n & mask),
            Value::Buffer(b) => {
                let b = b.borrow();
                let n = usize::from(bits / 8).min(b.len());
                Ok(b[..n].iter().rev().fold(0u64, |sum, &x| sum << 8 | u64::from(x)))
            }
            Value::String(s) => {
                let mut n = 0u64;
                for &c in s.iter().take_while(|c| c.is_ascii_hexdigit()) {
                    n = n << 4 | u64::from((c as char).to_digit(16).unwrap_or(0));
                }
                Ok(n & mask)
            }
            Value::Uninitialized => Err(Error::new("an uninitialized value used as a number")),
            Value::Package(_) => Err(Error::new("a package used as a number")),
            Value::Reference(_) | Value::Unresolved(..) => Err(Error::new("a reference used as a number")),
        }
    }

    /// The value as bytes, by the implicit conversion to a buffer: an
    /// integer's bytes (4 or 8), a string's with its terminating 0.
    pub fn to_bytes(&self, bits: u8) -> Result<Vec<u8>> {
        match self {
            Value::Integer(n) => Ok(n.to_le_bytes()[..usize::from(bits / 8)].to_vec()),
            Value::Buffer(b) => Ok(b.borrow().clone()),
            Value::String(s) => {
                let mut bytes = s.clone();
                bytes.push(0);
                Ok(bytes)
            }
            _ => Err(Error::new("a value that is not data used as a buffer")),
        }
    }

    /// The value as a string, by the implicit conversion: an integer in
    /// hexadecimal digits (as many as its width), a buffer's bytes as
    /// "XX XX", as ACPICA writes them.
    pub fn to_text(&self, bits: u8) -> Result<Vec<u8>> {
        match self {
            Value::String(s) => Ok(s.clone()),
            Value::Integer(n) => {
                let digits = usize::from(bits / 4);
                Ok(alloc::format!("{:0digits$X}", n & mask(bits)).into_bytes())
            }
            Value::Buffer(b) => {
                let parts: Vec<String> = b.borrow().iter().map(|x| alloc::format!("{x:02X}")).collect();
                Ok(parts.join(" ").into_bytes())
            }
            _ => Err(Error::new("a value that is not data used as a string")),
        }
    }
}

/// How deep packages may be nested: copying one, or freeing it, goes
/// down every level, and a loop in AML could nest them without end.
/// Firmware's go two deep (`_PRT`, `_BIX`'s strings).
pub const MAX_PACKAGE_NESTING: usize = 16;

/// The integers' mask: 32 bits for a table of revision 1, else 64.
pub fn mask(bits: u8) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

/// A method: where its code is, and how it is called.
#[derive(Clone, Debug)]
pub struct Method {
    pub code: Rc<[u8]>,
    pub start: usize,
    pub end: usize,
    pub args: u8,
    pub serialized: bool,
}

/// The methods the interpreter itself provides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// `\_OSI (name)`: whether the operating system has an interface.
    Osi,
}

/// An operation region: an address space and a range of it.
#[derive(Clone, Debug)]
pub struct Region {
    pub space: u8,
    pub base: u64,
    pub length: u64,
}

/// The address spaces (`RegionSpace`).
pub mod space {
    pub const MEMORY: u8 = 0;
    pub const IO: u8 = 1;
    pub const PCI_CONFIG: u8 = 2;
    pub const EMBEDDED_CONTROL: u8 = 3;
    pub const SMBUS: u8 = 4;
    pub const CMOS: u8 = 5;
}

/// Where a field's bits are.
#[derive(Clone, Debug)]
pub enum FieldKind {
    /// In a region (its node).
    Region(usize),
    /// Behind an index and a data field (`IndexField`): the byte offset
    /// is written to the one, and the data read from the other.
    Index { index: usize, data: usize },
    /// In a region, once `value` is written to the bank field (`BankField`).
    Bank { region: usize, bank: usize, value: u64 },
}

/// A field: some bits of a region, read and written as a number.
#[derive(Clone, Debug)]
pub struct Field {
    pub kind: FieldKind,
    pub bit_offset: u64,
    pub bit_length: u64,
    /// The access width in bytes (1, 2, 4 or 8); 0 for "any".
    pub access: u8,
    /// What is written to the bits of an access that are not the
    /// field's: 0 keep them (read first), 1 ones, 2 zeros.
    pub update: u8,
}

/// Some bits of a buffer, named (`CreateDWordField` and its kin).
#[derive(Clone, Debug)]
pub struct BufferField {
    pub buffer: Bytes,
    pub bit_offset: usize,
    pub bit_length: usize,
}

/// What a named object is.
#[derive(Clone, Debug)]
pub enum Object {
    /// A scope (`\_SB`), or a placeholder.
    Scope,
    /// `Name (X, ...)`.
    Value(Value),
    Method(Method),
    Builtin(Builtin),
    Device,
    Processor,
    PowerResource,
    ThermalZone,
    Region(Region),
    Field(Field),
    BufferField(BufferField),
    Mutex,
    Event,
    /// Another name for the node given.
    Alias(usize),
}

impl Object {
    /// ACPI's object type number (`ObjectType`).
    pub fn type_number(&self) -> u64 {
        match self {
            Object::Scope => 0,
            Object::Value(v) => v.type_number(),
            Object::Field(_) => 5,
            Object::Device => 6,
            Object::Event => 7,
            Object::Method(_) | Object::Builtin(_) => 8,
            Object::Mutex => 9,
            Object::Region(_) => 10,
            Object::PowerResource => 11,
            Object::Processor => 12,
            Object::ThermalZone => 13,
            Object::BufferField(_) => 14,
            Object::Alias(_) => 0,
        }
    }
}

/// Reads `length` bits at `offset` of `bytes` (little-endian bit order,
/// as ACPI numbers them): as many bytes as the bits need.
pub fn bits_of(bytes: &[u8], offset: usize, length: usize) -> Vec<u8> {
    let mut out = alloc::vec![0u8; length.div_ceil(8)];
    for i in 0..length {
        let at = offset + i;
        if at / 8 < bytes.len() && bytes[at / 8] >> (at % 8) & 1 != 0 {
            out[i / 8] |= 1 << (i % 8);
        }
    }
    out
}

/// Writes `length` bits of `value` at `offset` of `bytes`; bits past
/// the end of `bytes` are not written, missing bits of `value` are 0.
pub fn set_bits(bytes: &mut [u8], offset: usize, length: usize, value: &[u8]) {
    for i in 0..length {
        let at = offset + i;
        if at / 8 >= bytes.len() {
            break;
        }
        let bit = value.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 != 0);
        if bit {
            bytes[at / 8] |= 1 << (at % 8);
        } else {
            bytes[at / 8] &= !(1 << (at % 8));
        }
    }
}
