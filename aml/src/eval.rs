//! The namespace and the interpreter.
//!
//! Loading a table and running a method are the same thing here: the
//! table's term list is run in the root scope, and the definitions in it
//! (`Name`, `Device`, `Method`...) make objects; a method's body is
//! recorded, not run, until it is called. So a definition inside `If`
//! at a table's top level, or a `Name` inside a method, both work.
//!
//! Every operation run takes one from a budget (`Interpreter::budget`,
//! set at each `load` and `evaluate`), method calls and expressions are
//! nested to a limit: the interpreter cannot be made to run for ever.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::name::{self, NameString};
use crate::resource::{self, Resource};
use crate::Error;

/// A method: where its body is, how many arguments it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub(crate) table: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub args: u8,
    pub serialized: bool,
}

/// An operation region: a range of an address space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub space: u8,
    pub offset: u64,
    pub length: u64,
    /// The scope it was declared in: for a PCI configuration region,
    /// the device whose configuration it is.
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Bits of a region.
    Region(String),
    /// Bits reached by writing their byte offset to one field (`index`)
    /// and then reading or writing another (`data`).
    Index { index: String, data: String },
    /// Bits of a region, after a bank-select field is written.
    Bank { region: String, bank: String, value: u64 },
}

/// A field unit: `bits` bits at bit `bit` of what `kind` names, read and
/// written `access` bits at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub kind: FieldKind,
    pub bit: u64,
    pub bits: u64,
    /// The access type (0 any, 1 byte, 2 word, 3 dword, 4 qword, 5 buffer).
    pub access: u8,
    /// The update rule (0 preserve, 1 write as ones, 2 write as zeros).
    pub update: u8,
}

/// Where a value can be stored, or a reference points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nowhere (a null target).
    None,
    Local(usize),
    Arg(usize),
    Debug,
    Named(String),
    /// An element of a package, a byte of a buffer or string.
    Element(Box<Place>, usize),
    /// A value with no home (`Index` of a temporary): read only.
    Temp(Box<Object>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Object {
    Uninitialized,
    Integer(u64),
    String(String),
    Buffer(Vec<u8>),
    Package(Vec<Object>),
    /// A name in a package: resolved when used (its path if it was found
    /// when the package was made, else as written).
    Name(String),
    Reference(Box<Place>),
    Method(Method),
    /// The root's and the predefined scopes (`\_SB_`, `\_GPE`...), and
    /// a `Scope` opened on a name nothing defines.
    Scope,
    Device,
    Processor { id: u8 },
    ThermalZone,
    PowerResource,
    Mutex,
    Event,
    Region(Region),
    Field(Field),
    /// Bits of a buffer (`CreateDWordField` and the like).
    BufferField { source: Box<Place>, bit: u64, bits: u64 },
    Alias(String),
    /// Declared by `External` - defined by another table, or not at all.
    External { args: u8 },
}

/// The machine, as the interpreter needs it: the regions' spaces.
pub trait Host {
    /// Reads `bits` (8, 16, 32 or 64) at `address` of space `space`. A
    /// PCI configuration address is `bus << 20 | device << 15 |
    /// function << 12 | offset`, as in ECAM.
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, Error>;
    fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), Error>;
    /// Whether a write of `bits` at `address` of `space` would be taken
    /// (K13, k13-pci-1). Asked for every access unit of a field before
    /// the first is written, so a field that spans units the host serves
    /// and units it refuses - a PCI_Config field across two dwords, one
    /// outside power's configuration window - is refused whole, not left
    /// half written. True by default: a host that refuses nothing ahead
    /// still refuses in `write`.
    fn may_write(&mut self, _space: u8, _address: u64, _bits: u8) -> bool {
        true
    }
    /// `Sleep` and `Stall`: milliseconds and microseconds to wait.
    fn sleep(&mut self, _microseconds: u64) {}
}

/// What one device's names say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub hid: Option<String>,
    pub cids: Vec<String>,
    pub uid: Option<String>,
    pub adr: Option<u64>,
    /// `_STA`: bit 0 present, bit 1 enabled, bit 3 functioning (0xF if
    /// it has none).
    pub status: u64,
    pub resources: Vec<Resource>,
    /// Names that could not be evaluated, and why.
    pub problems: Vec<(String, Error)>,
}

/// How a run of terms ended other than by reaching its end.
#[derive(Debug)]
enum Stop {
    Error(Error),
    Return(Object),
    Break,
    Continue,
}

impl From<Error> for Stop {
    fn from(error: Error) -> Stop {
        Stop::Error(error)
    }
}

type Run<T> = Result<T, Stop>;

/// Code being run: a range of a table.
struct Code {
    bytes: Arc<[u8]>,
    table: usize,
    pos: usize,
    end: usize,
}

impl Code {
    fn byte(&mut self) -> Run<u8> {
        if self.pos >= self.end {
            return Err(Error::Truncated.into());
        }
        self.pos += 1;
        Ok(self.bytes[self.pos - 1])
    }

    fn peek(&self) -> Option<u8> {
        (self.pos < self.end).then(|| self.bytes[self.pos])
    }

    fn peek2(&self) -> Option<u8> {
        (self.pos + 1 < self.end).then(|| self.bytes[self.pos + 1])
    }

    fn number(&mut self, bytes: usize) -> Run<u64> {
        let mut value = 0u64;
        for n in 0..bytes {
            value |= u64::from(self.byte()?) << (8 * n);
        }
        Ok(value)
    }

    /// A PkgLength's value: one to four bytes, counting itself.
    fn pkg_length(&mut self) -> Run<usize> {
        let lead = self.byte()?;
        let follow = usize::from(lead >> 6);
        let mut length = if follow == 0 { usize::from(lead & 0x3F) } else { usize::from(lead & 0x0F) };
        for n in 0..follow {
            length |= usize::from(self.byte()?) << (4 + 8 * n);
        }
        Ok(length)
    }

    /// A PkgLength, as the end of what it covers.
    fn pkg_end(&mut self) -> Run<usize> {
        let start = self.pos;
        let end = start + self.pkg_length()?;
        if end > self.end || end < self.pos {
            return Err(Error::Truncated.into());
        }
        Ok(end)
    }

    fn seg(&mut self) -> Run<[u8; 4]> {
        let seg = [self.byte()?, self.byte()?, self.byte()?, self.byte()?];
        if !name::is_lead(seg[0]) || !seg[1..].iter().all(|&c| name::is_name_char(c)) {
            return Err(Error::Type("a name segment of characters a name cannot have").into());
        }
        Ok(seg)
    }

    fn name(&mut self) -> Run<NameString> {
        let mut name = NameString { root: false, up: 0, segs: Vec::new() };
        match self.peek() {
            Some(b'\\') => {
                name.root = true;
                self.pos += 1;
            }
            _ => {
                while self.peek() == Some(b'^') {
                    name.up += 1;
                    self.pos += 1;
                }
            }
        }
        let count = match self.peek() {
            Some(0x00) => {
                self.pos += 1;
                0
            }
            Some(0x2E) => {
                self.pos += 1;
                2
            }
            Some(0x2F) => {
                self.pos += 1;
                self.byte()?
            }
            _ => 1,
        };
        for _ in 0..count {
            name.segs.push(self.seg()?);
        }
        Ok(name)
    }

    fn sub(&self, end: usize) -> Code {
        Code { bytes: self.bytes.clone(), table: self.table, pos: self.pos, end }
    }
}

fn starts_name(byte: u8) -> bool {
    matches!(byte, b'\\' | b'^' | 0x2E | 0x2F) || name::is_lead(byte)
}

/// One method call's state.
struct Frame {
    scope: String,
    locals: [Object; 8],
    args: [Object; 7],
    /// Names the method made (`Name` in its body): gone when it ends.
    made: Vec<String>,
    /// Whether this is a method (its names are temporary) or a table
    /// being loaded.
    method: bool,
}

impl Frame {
    fn new(scope: String, method: bool) -> Frame {
        const NONE: Object = Object::Uninitialized;
        Frame { scope, locals: [NONE; 8], args: [NONE; 7], made: Vec::new(), method }
    }
}

/// The deepest methods call each other.
pub const CALLS_MAX: usize = 32;
/// The deepest expressions nest.
pub const NESTING_MAX: usize = 256;
/// Operations a table's load may take.
pub const LOAD_BUDGET: u64 = 2_000_000;
/// Operations one evaluation may take.
pub const EVALUATE_BUDGET: u64 = 200_000;

pub struct Interpreter {
    names: BTreeMap<String, Object>,
    tables: Vec<Arc<[u8]>>,
    /// 64-bit integers (a DSDT of revision 2 or more), else 32.
    wide: bool,
    /// Operations left.
    pub budget: u64,
    calls: usize,
    nesting: usize,
    /// What was stored to `Debug`, and the `Notify`s: (path, value).
    pub debug: Vec<Object>,
    pub notified: Vec<(String, u64)>,
    /// Problems met while loading (a table is loaded as far as it can be).
    pub load_problems: Vec<Error>,
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

impl Interpreter {
    pub fn new() -> Interpreter {
        let mut names = BTreeMap::new();
        names.insert("\\".to_owned(), Object::Scope);
        for scope in ["_GPE", "_PR_", "_SB_", "_SI_", "_TZ_"] {
            names.insert(format!("\\{scope}"), Object::Scope);
        }
        names.insert("\\_GL_".to_owned(), Object::Mutex);
        names.insert("\\_OS_".to_owned(), Object::String("Microsoft Windows NT".to_owned()));
        names.insert("\\_REV".to_owned(), Object::Integer(2));
        // `_OSI` is answered by the interpreter itself (`call`).
        names.insert("\\_OSI".to_owned(), Object::Method(Method { table: usize::MAX, start: 0, end: 0, args: 1, serialized: false }));
        Interpreter {
            names,
            tables: Vec::new(),
            wide: true,
            budget: 0,
            calls: 0,
            nesting: 0,
            debug: Vec::new(),
            notified: Vec::new(),
            load_problems: Vec::new(),
        }
    }

    /// Every path and its object, in path order.
    pub fn names(&self) -> impl Iterator<Item = (&String, &Object)> {
        self.names.iter()
    }

    pub fn get(&self, path: &str) -> Option<&Object> {
        let mut path = path;
        for _ in 0..8 {
            match self.names.get(path)? {
                Object::Alias(target) => path = target,
                object => return Some(object),
            }
        }
        None
    }

    /// Loads a DSDT or SSDT (its 36-byte header first). Its objects stay
    /// in the namespace even if a later part of it fails: the failure is
    /// returned, and kept in `load_problems`.
    pub fn load(&mut self, table: &[u8], host: &mut dyn Host) -> Result<(), Error> {
        if table.len() < 36 || !(table.starts_with(b"DSDT") || table.starts_with(b"SSDT")) {
            return Err(Error::BadTable);
        }
        let length = u32::from_le_bytes(table[4..8].try_into().unwrap_or_default()) as usize;
        if length != table.len() || table.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0 {
            return Err(Error::BadTable);
        }
        if table.starts_with(b"DSDT") {
            self.wide = table[8] >= 2;
        }
        self.tables.push(Arc::from(table));
        let mut code = Code { bytes: self.tables[self.tables.len() - 1].clone(), table: self.tables.len() - 1, pos: 36, end: table.len() };
        let mut frame = Frame::new("\\".to_owned(), false);
        self.budget = LOAD_BUDGET;
        self.calls = 0;
        self.nesting = 0;
        let result = match self.run(&mut code, &mut frame, host) {
            Ok(()) => Ok(()),
            Err(Stop::Error(error)) => Err(error),
            Err(_) => Err(Error::Type("Return, Break or Continue at a table's top level")),
        };
        if let Err(error) = &result {
            self.load_problems.push(error.clone());
        }
        result
    }

    /// The value of the object at `path`: a method run with `args`, a
    /// field read, anything else as it is.
    pub fn evaluate(&mut self, path: &str, args: &[Object], host: &mut dyn Host) -> Result<Object, Error> {
        self.budget = EVALUATE_BUDGET;
        self.calls = 0;
        self.nesting = 0;
        let object = self.get(path).cloned().ok_or_else(|| Error::NotFound(path.to_owned()))?;
        let mut frame = Frame::new(name::parent(path).unwrap_or_else(|| "\\".to_owned()), true);
        let result = match object {
            Object::Method(method) => self.call(path, &method, args.to_vec(), host),
            other => self.value_of(other, &mut frame, host),
        };
        result.map_err(|stop| match stop {
            Stop::Error(error) => error,
            _ => Error::Type("Break or Continue outside a loop"),
        })
    }

    fn mask(&self, value: u64) -> u64 {
        if self.wide {
            value
        } else {
            value & 0xFFFF_FFFF
        }
    }

    fn ones(&self) -> u64 {
        self.mask(u64::MAX)
    }

    /// Finds a name used (not defined): a single segment searched for up
    /// the scopes, anything else exactly where it says.
    fn lookup(&self, scope: &str, name: &NameString) -> Option<String> {
        if name.segs.is_empty() {
            return None;
        }
        if !name.is_simple() {
            let path = name::exact(scope, name)?;
            return self.names.contains_key(&path).then_some(path);
        }
        let seg = name::seg_str(&name.segs[0]);
        let mut scope = scope.to_owned();
        loop {
            let path = name::join(&scope, seg);
            if self.names.contains_key(&path) {
                return Some(path);
            }
            scope = name::parent(&scope)?;
        }
    }

    fn define(&mut self, frame: &mut Frame, name: &NameString, object: Object) -> Run<String> {
        let path = name::exact(&frame.scope, name).ok_or(Error::Type("a name above the root"))?;
        // A definition replaces a placeholder; a second one of the same
        // name is the firmware's mistake, and the first is kept.
        match self.names.get(&path) {
            None | Some(Object::External { .. }) | Some(Object::Scope) => {
                self.names.insert(path.clone(), object);
                if frame.method {
                    frame.made.push(path.clone());
                }
            }
            Some(_) => {}
        }
        Ok(path)
    }

    fn run(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<()> {
        while code.pos < code.end {
            self.op(code, frame, host)?;
        }
        Ok(())
    }

    /// Runs a method: `path` is where it is, `args` its arguments.
    fn call(&mut self, path: &str, method: &Method, args: Vec<Object>, host: &mut dyn Host) -> Run<Object> {
        self.call_back(path, method, args, host).map(|(value, _)| value)
    }

    /// `call`, giving back also the arguments as the method left them.
    fn call_back(&mut self, path: &str, method: &Method, args: Vec<Object>, host: &mut dyn Host) -> Run<(Object, [Object; 7])> {
        const NONE: Object = Object::Uninitialized;
        if method.table == usize::MAX {
            return Ok((self.osi(args.first()), [NONE; 7]));
        }
        if self.calls >= CALLS_MAX {
            return Err(Error::Depth.into());
        }
        let mut frame = Frame::new(path.to_owned(), true);
        for (slot, arg) in frame.args.iter_mut().zip(args) {
            *slot = arg;
        }
        let bytes = self.tables[method.table].clone();
        let mut code = Code { bytes, table: method.table, pos: method.start, end: method.end };
        self.calls += 1;
        let nesting = core::mem::replace(&mut self.nesting, 0);
        let result = self.run(&mut code, &mut frame, host);
        self.nesting = nesting;
        self.calls -= 1;
        for made in frame.made.drain(..) {
            // Its own names and every name under them.
            let under = format!("{made}.");
            self.names.retain(|path, _| *path != made && !path.starts_with(&under));
        }
        let args = core::mem::replace(&mut frame.args, [NONE; 7]);
        match result {
            Ok(()) => Ok((Object::Integer(0), args)),
            Err(Stop::Return(value)) => Ok((value, args)),
            Err(Stop::Break) | Err(Stop::Continue) => Err(Error::Type("Break or Continue outside a loop").into()),
            Err(error) => Err(error),
        }
    }

    /// Calls a method from code: its arguments read, and those passed as
    /// `RefOf` a local or argument of the caller given in by value and
    /// written back when it returns - a reference cannot point into
    /// another call's frame, and copying in and out has the same effect
    /// for the one thread that runs AML.
    fn invoke(&mut self, path: &str, method: &Method, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        let mut args = Vec::new();
        let mut outs = Vec::new();
        for n in 0..usize::from(method.args) {
            let value = self.op(code, frame, host)?;
            match value {
                Object::Reference(place) if matches!(*place, Place::Local(_) | Place::Arg(_)) => {
                    args.push(self.read_place(&place, frame, host)?);
                    outs.push((n, *place));
                }
                other => args.push(other),
            }
        }
        let (value, mut back) = self.call_back(path, method, args, host)?;
        for (n, place) in outs {
            let v = core::mem::replace(&mut back[n], Object::Uninitialized);
            self.write_place(&place, v, frame, host)?;
        }
        Ok(value)
    }

    /// `_OSI`: the interface strings a current Windows answers yes to,
    /// as Linux does - firmware tested only with Windows turns features
    /// off for anything else. "Linux" and "Darwin": no.
    fn osi(&self, what: Option<&Object>) -> Object {
        let yes = match what {
            Some(Object::String(s)) => {
                s.starts_with("Windows ")
                    || matches!(
                        s.as_str(),
                        "Module Device" | "Processor Device" | "3.0 Thermal Model" | "3.0 _SCP Extensions" | "Processor Aggregator Device" | "Extended Address Space Descriptor"
                    )
            }
            _ => false,
        };
        Object::Integer(if yes { self.ones() } else { 0 })
    }

    /// The value of a named object read in an expression.
    fn value_of(&mut self, object: Object, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        match object {
            Object::Field(field) => self.read_field(&field, host),
            Object::BufferField { source, bit, bits } => {
                let buffer = self.read_place(&source, frame, host)?;
                let bytes = match &buffer {
                    Object::Buffer(b) => b.clone(),
                    _ => return Err(Error::Type("a buffer field of something not a buffer").into()),
                };
                Ok(self.from_bits(&bytes, bit, bits))
            }
            Object::Alias(target) => {
                let object = self.get(&target).cloned().ok_or(Error::NotFound(target.clone()))?;
                self.value_of(object, frame, host)
            }
            Object::Method(_) => Err(Error::Type("a method as a value").into()),
            other => Ok(other),
        }
    }

    /// Bits `bit`.. of `bytes`, as an integer if they fit in one.
    fn from_bits(&self, bytes: &[u8], bit: u64, bits: u64) -> Object {
        let mut out = vec![0u8; bits.div_ceil(8) as usize];
        for n in 0..bits {
            let from = bit + n;
            let set = bytes.get((from / 8) as usize).is_some_and(|b| b & (1 << (from % 8)) != 0);
            if set {
                out[(n / 8) as usize] |= 1 << (n % 8);
            }
        }
        let limit = if self.wide { 64 } else { 32 };
        if bits <= limit {
            let mut value = 0u64;
            for (n, b) in out.iter().enumerate() {
                value |= u64::from(*b) << (8 * n);
            }
            Object::Integer(value)
        } else {
            Object::Buffer(out)
        }
    }

    // Conversions.

    fn integer(&mut self, object: Object, frame: &mut Frame, host: &mut dyn Host) -> Run<u64> {
        Ok(match object {
            Object::Integer(v) => self.mask(v),
            Object::Buffer(b) => {
                let n = if self.wide { 8 } else { 4 };
                b.iter().take(n).enumerate().fold(0, |v, (i, byte)| v | u64::from(*byte) << (8 * i))
            }
            Object::String(s) => self.mask(parse_integer(&s, 16)),
            Object::Reference(place) => {
                let value = self.read_place(&place, frame, host)?;
                return self.integer(value, frame, host);
            }
            Object::Name(path) => {
                let object = self.get(&path).cloned().ok_or(Error::NotFound(path.clone()))?;
                let value = self.value_of(object, frame, host)?;
                return self.integer(value, frame, host);
            }
            _ => return Err(Error::Type("not convertible to an integer").into()),
        })
    }

    fn buffer(&self, object: &Object) -> Run<Vec<u8>> {
        Ok(match object {
            Object::Buffer(b) => b.clone(),
            Object::Integer(v) => v.to_le_bytes()[..if self.wide { 8 } else { 4 }].to_vec(),
            Object::String(s) => {
                let mut b = s.as_bytes().to_vec();
                if !b.is_empty() {
                    b.push(0);
                }
                b
            }
            _ => return Err(Error::Type("not convertible to a buffer").into()),
        })
    }

    fn string(&self, object: &Object) -> Run<String> {
        Ok(match object {
            Object::String(s) => s.clone(),
            Object::Integer(v) => format!("{:X}", self.mask(*v)),
            Object::Buffer(b) => b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" "),
            _ => return Err(Error::Type("not convertible to a string").into()),
        })
    }

    fn int(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<u64> {
        let value = self.op(code, frame, host)?;
        self.integer(value, frame, host)
    }

    // Places.

    /// A SuperName: where a result goes, or what an operator works on.
    fn place(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Place> {
        match code.peek().ok_or(Error::Truncated)? {
            0x00 => {
                code.pos += 1;
                Ok(Place::None)
            }
            op @ 0x60..=0x67 => {
                code.pos += 1;
                Ok(Place::Local(usize::from(op - 0x60)))
            }
            op @ 0x68..=0x6E => {
                code.pos += 1;
                Ok(Place::Arg(usize::from(op - 0x68)))
            }
            0x5B if code.peek2() == Some(0x31) => {
                code.pos += 2;
                Ok(Place::Debug)
            }
            byte if starts_name(byte) => {
                let name = code.name()?;
                let path = self.lookup(&frame.scope, &name).ok_or_else(|| Error::NotFound(format!("{name}")))?;
                if let Some(Object::Method(method)) = self.get(&path).cloned() {
                    // A method returning a reference.
                    let mut args = Vec::new();
                    for _ in 0..method.args {
                        args.push(self.op(code, frame, host)?);
                    }
                    return match self.call(&path, &method, args, host)? {
                        Object::Reference(place) => Ok(*place),
                        other => Ok(Place::Temp(Box::new(other))),
                    };
                }
                Ok(Place::Named(path))
            }
            _ => match self.op(code, frame, host)? {
                Object::Reference(place) => Ok(*place),
                other => Ok(Place::Temp(Box::new(other))),
            },
        }
    }

    fn read_place(&mut self, place: &Place, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        match place {
            Place::None | Place::Debug => Ok(Object::Uninitialized),
            Place::Local(n) => Ok(frame.locals[*n].clone()),
            Place::Arg(n) => match frame.args[*n].clone() {
                Object::Reference(inner) => self.read_place(&inner, frame, host),
                other => Ok(other),
            },
            Place::Named(path) => {
                let object = self.get(path).cloned().ok_or_else(|| Error::NotFound(path.clone()))?;
                match object {
                    Object::Method(method) => self.call(path, &method, Vec::new(), host),
                    other => self.value_of(other, frame, host),
                }
            }
            Place::Element(container, index) => {
                let whole = self.read_place(container, frame, host)?;
                match whole {
                    Object::Package(items) => match items.get(*index).cloned().ok_or(Error::Index)? {
                        Object::Name(path) => {
                            let object = self.get(&path).cloned().ok_or(Error::NotFound(path.clone()))?;
                            self.value_of(object, frame, host)
                        }
                        item => Ok(item),
                    },
                    Object::Buffer(bytes) => Ok(Object::Integer(u64::from(*bytes.get(*index).ok_or(Error::Index)?))),
                    Object::String(s) => Ok(Object::Integer(u64::from(*s.as_bytes().get(*index).ok_or(Error::Index)?))),
                    _ => Err(Error::Type("Index of something not a package, buffer or string").into()),
                }
            }
            Place::Temp(value) => Ok((**value).clone()),
        }
    }

    fn write_place(&mut self, place: &Place, value: Object, frame: &mut Frame, host: &mut dyn Host) -> Run<()> {
        match place {
            Place::None | Place::Temp(_) => Ok(()),
            Place::Debug => {
                self.debug.push(value);
                Ok(())
            }
            Place::Local(n) => {
                frame.locals[*n] = value;
                Ok(())
            }
            Place::Arg(n) => match frame.args[*n].clone() {
                Object::Reference(inner) => self.write_place(&inner, value, frame, host),
                _ => {
                    frame.args[*n] = value;
                    Ok(())
                }
            },
            Place::Named(path) => {
                let existing = self.get(path).cloned().ok_or_else(|| Error::NotFound(path.clone()))?;
                match existing {
                    Object::Field(field) => {
                        let bytes = self.buffer(&value)?;
                        self.write_field(&field, &bytes, host)
                    }
                    Object::BufferField { source, bit, bits } => {
                        let bytes = self.buffer(&value)?;
                        let mut whole = match self.read_place(&source, frame, host)? {
                            Object::Buffer(b) => b,
                            _ => return Err(Error::Type("a buffer field of something not a buffer").into()),
                        };
                        for n in 0..bits {
                            let set = bytes.get((n / 8) as usize).is_some_and(|b| b & (1 << (n % 8)) != 0);
                            let at = bit + n;
                            let byte = whole.get_mut((at / 8) as usize).ok_or(Error::Index)?;
                            if set {
                                *byte |= 1 << (at % 8);
                            } else {
                                *byte &= !(1 << (at % 8));
                            }
                        }
                        self.write_place(&source, Object::Buffer(whole), frame, host)
                    }
                    Object::Integer(_) => {
                        let v = self.integer(value, frame, host)?;
                        self.names.insert(self.resolve_alias(path), Object::Integer(v));
                        Ok(())
                    }
                    Object::Method(_) | Object::Device | Object::Region(_) | Object::Scope => Err(Error::Type("a store to a method, device, region or scope").into()),
                    _ => {
                        self.names.insert(self.resolve_alias(path), value);
                        Ok(())
                    }
                }
            }
            Place::Element(container, index) => {
                let whole = self.read_place_raw(container, frame)?;
                let changed = match whole {
                    Object::Package(mut items) => {
                        *items.get_mut(*index).ok_or(Error::Index)? = value;
                        Object::Package(items)
                    }
                    Object::Buffer(mut bytes) => {
                        let v = self.integer(value, frame, host)?;
                        *bytes.get_mut(*index).ok_or(Error::Index)? = v as u8;
                        Object::Buffer(bytes)
                    }
                    _ => return Err(Error::Type("a store into an element of something not a package or buffer").into()),
                };
                self.write_place(container, changed, frame, host)
            }
        }
    }

    /// A place's object without running it (a named package as it is).
    fn read_place_raw(&mut self, place: &Place, frame: &mut Frame) -> Run<Object> {
        match place {
            Place::Local(n) => Ok(frame.locals[*n].clone()),
            Place::Arg(n) => match frame.args[*n].clone() {
                Object::Reference(inner) => self.read_place_raw(&inner, frame),
                other => Ok(other),
            },
            Place::Named(path) => self.get(path).cloned().ok_or_else(|| Error::NotFound(path.clone()).into()),
            Place::Temp(value) => Ok((**value).clone()),
            _ => Err(Error::Type("an element of no object").into()),
        }
    }

    fn resolve_alias(&self, path: &str) -> String {
        match self.names.get(path) {
            Some(Object::Alias(target)) => self.resolve_alias(target),
            _ => path.to_owned(),
        }
    }

    /// An operand that can be indexed or made a field of: a place if it
    /// is one, else its value.
    fn source(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Place> {
        match code.peek().ok_or(Error::Truncated)? {
            0x60..=0x6E => self.place(code, frame, host),
            byte if starts_name(byte) => {
                let at = code.pos;
                let name = code.name()?;
                if let Some(path) = self.lookup(&frame.scope, &name) {
                    if !matches!(self.get(&path), Some(Object::Method(_))) {
                        return Ok(Place::Named(path));
                    }
                }
                code.pos = at;
                Ok(Place::Temp(Box::new(self.op(code, frame, host)?)))
            }
            _ => Ok(Place::Temp(Box::new(self.op(code, frame, host)?))),
        }
    }

    // Fields.

    fn access_bits(field: &Field) -> u64 {
        match field.access {
            2 => 16,
            3 => 32,
            4 => 64,
            _ => 8,
        }
    }

    /// The region a field is in, and the address of its byte `offset`.
    fn region_address(&mut self, region: &str, offset: u64, host: &mut dyn Host) -> Run<(u8, u64)> {
        let Some(Object::Region(r)) = self.get(region).cloned() else {
            return Err(Error::NotFound(region.to_owned()).into());
        };
        // A region near the top of its space, and a field past its end
        // (aml-fuzz-1: the addition overflowed): refused, not wrapped.
        let mut address = r.offset.checked_add(offset).ok_or(Error::Type("a field's address past its space"))?;
        if r.space == crate::space::PCI_CONFIG {
            address |= self.pci_function_of(&r.scope, host)?;
            // The offset within the function's 4 KiB: a region or field
            // past it is not this function's (k13-pci-1: masking it,
            // as before, wrapped onto the function's own header).
            if r.offset.checked_add(offset).is_none_or(|end| end > 0xFFF) {
                return Err(Error::Type("a PCI_Config field past its function's configuration space").into());
            }
        }
        Ok((r.space, address))
    }

    fn pci_function_of(&mut self, scope: &str, host: &mut dyn Host) -> Run<u64> {
        // The device's own configuration: its _ADR, the bus its root
        // bridge's _BBN (0 if none).
        let adr = self.find_up(scope, "_ADR", host)?.unwrap_or(0);
        let bus = self.find_up(scope, "_BBN", host)?.unwrap_or(0);
        Ok((bus & 0xFF) << 20 | ((adr >> 16) & 0x1F) << 15 | (adr & 0x7) << 12)
    }

    /// The PCI function a PCI_Config region declared in `scope` is the
    /// configuration of (K13, k13-pci-1): `bus << 20 | device << 15 |
    /// function << 12`, as region accesses give it to the host - the
    /// nearest `_ADR` above, on the bus of the nearest `_BBN`.
    pub fn pci_function(&mut self, scope: &str, host: &mut dyn Host) -> Result<u64, Error> {
        self.budget = EVALUATE_BUDGET;
        self.calls = 0;
        self.nesting = 0;
        self.pci_function_of(scope, host).map_err(|stop| match stop {
            Stop::Error(error) => error,
            _ => Error::Type("Break or Continue outside a loop"),
        })
    }

    /// `name` in `scope` or the nearest scope above that has one, as an
    /// integer.
    fn find_up(&mut self, scope: &str, name: &str, host: &mut dyn Host) -> Run<Option<u64>> {
        let mut scope = scope.to_owned();
        loop {
            let path = name::join(&scope, name);
            if let Some(object) = self.get(&path).cloned() {
                let mut frame = Frame::new(scope.clone(), true);
                let value = match object {
                    Object::Method(method) => self.call(&path, &method, Vec::new(), host)?,
                    other => other,
                };
                return Ok(Some(self.integer(value, &mut frame, host)?));
            }
            match name::parent(&scope) {
                Some(up) => scope = up,
                None => return Ok(None),
            }
        }
    }

    /// One access unit of a field: the unit at byte `offset` of what the
    /// field is in.
    fn unit(&mut self, field: &Field, offset: u64, width: u64, write: Option<u64>, host: &mut dyn Host) -> Run<u64> {
        match &field.kind {
            FieldKind::Region(region) => {
                let (space, address) = self.region_address(region, offset, host)?;
                match write {
                    Some(value) => host.write(space, address, width as u8, value).map(|_| 0).map_err(Stop::from),
                    None => host.read(space, address, width as u8).map_err(Stop::from),
                }
            }
            FieldKind::Index { index, data } => {
                let (index, data) = (index.clone(), data.clone());
                let mut frame = Frame::new("\\".to_owned(), true);
                self.write_place(&Place::Named(index), Object::Integer(offset), &mut frame, host)?;
                match write {
                    Some(value) => {
                        self.write_place(&Place::Named(data), Object::Integer(value), &mut frame, host)?;
                        Ok(0)
                    }
                    None => {
                        let value = self.read_place(&Place::Named(data), &mut frame, host)?;
                        self.integer(value, &mut frame, host)
                    }
                }
            }
            FieldKind::Bank { region, bank, value } => {
                let mut frame = Frame::new("\\".to_owned(), true);
                self.write_place(&Place::Named(bank.clone()), Object::Integer(*value), &mut frame, host)?;
                let region = region.clone();
                let (space, address) = self.region_address(&region, offset, host)?;
                match write {
                    Some(value) => host.write(space, address, width as u8, value).map(|_| 0).map_err(Stop::from),
                    None => host.read(space, address, width as u8).map_err(Stop::from),
                }
            }
        }
    }

    /// The access units a field spans, first and last; None for a field
    /// of no bits (aml-fuzz-1: `bits - 1` overflowed), which reads as
    /// nothing and writes nothing. A field ending past 2^63 bits is no
    /// field of any region - refused, so that no bit arithmetic below
    /// can overflow.
    fn units(field: &Field, width: u64) -> Run<Option<(u64, u64)>> {
        if field.bits == 0 {
            return Ok(None);
        }
        let end = field.bit.checked_add(field.bits).filter(|end| *end <= 1 << 63).ok_or(Error::Type("a field past any region"))?;
        Ok(Some((field.bit / width, (end - 1) / width)))
    }

    fn read_field(&mut self, field: &Field, host: &mut dyn Host) -> Run<Object> {
        let width = Self::access_bits(field);
        let Some((first, last)) = Self::units(field, width)? else {
            return Ok(self.from_bits(&[], 0, 0));
        };
        let mut bytes = vec![0u8; field.bits.div_ceil(8) as usize];
        for unit in first..=last {
            self.budget = self.budget.checked_sub(1).ok_or(Error::Budget)?;
            let value = self.unit(field, unit * width / 8, width, None, host)?;
            for n in 0..width {
                let at = unit * width + n; // the bit in the region
                if at < field.bit || at >= field.bit + field.bits || value & (1 << n) == 0 {
                    continue;
                }
                let to = at - field.bit;
                bytes[(to / 8) as usize] |= 1 << (to % 8);
            }
        }
        Ok(self.from_bits(&bytes, 0, field.bits))
    }

    fn write_field(&mut self, field: &Field, value: &[u8], host: &mut dyn Host) -> Run<()> {
        let width = Self::access_bits(field);
        let Some((first, last)) = Self::units(field, width)? else { return Ok(()) };
        // Every unit asked about before any is written (k13-pci-1): a
        // field whose second dword the host would refuse is refused
        // whole, with its first dword untouched. A field reached through
        // an index or data field is asked about unit by unit, as those
        // fields are written.
        let region = match &field.kind {
            FieldKind::Region(region) | FieldKind::Bank { region, .. } => Some(region.clone()),
            FieldKind::Index { .. } => None,
        };
        if let Some(region) = region {
            for unit in first..=last {
                self.budget = self.budget.checked_sub(1).ok_or(Error::Budget)?;
                let (space, address) = self.region_address(&region, unit * width / 8, host)?;
                if !host.may_write(space, address, width as u8) {
                    return Err(Error::Host(space).into());
                }
            }
        }
        for unit in first..=last {
            self.budget = self.budget.checked_sub(1).ok_or(Error::Budget)?;
            let whole = field.bit <= unit * width && field.bit + field.bits >= (unit + 1) * width;
            let mut word = match (whole, field.update) {
                (true, _) => 0,
                (false, 1) => u64::MAX,
                (false, 2) => 0,
                // Preserve: the bits not in the field as they are.
                (false, _) => self.unit(field, unit * width / 8, width, None, host)?,
            };
            for n in 0..width {
                let at = unit * width + n;
                if at < field.bit || at >= field.bit + field.bits {
                    continue;
                }
                let from = at - field.bit;
                let set = value.get((from / 8) as usize).is_some_and(|b| b & (1 << (from % 8)) != 0);
                if set {
                    word |= 1 << n;
                } else {
                    word &= !(1 << n);
                }
            }
            if width < 64 {
                word &= (1 << width) - 1;
            }
            self.unit(field, unit * width / 8, width, Some(word), host)?;
        }
        Ok(())
    }

    /// A field list (Field, IndexField, BankField): its units defined.
    fn field_list(&mut self, code: &mut Code, frame: &mut Frame, kind: FieldKind, flags: u8) -> Run<()> {
        let mut bit = 0u64;
        let mut access = flags & 0xF;
        let update = (flags >> 5) & 3;
        while code.pos < code.end {
            match code.peek().ok_or(Error::Truncated)? {
                0x00 => {
                    code.pos += 1;
                    bit += code.pkg_length()? as u64;
                }
                0x01 => {
                    code.pos += 1;
                    access = code.byte()? & 0xF;
                    code.byte()?;
                }
                0x02 => {
                    // A connection (GPIO, serial bus): not used yet.
                    code.pos += 1;
                    if code.peek() == Some(0x11) {
                        let end = {
                            code.pos += 1;
                            code.pkg_end()?
                        };
                        code.pos = end;
                    } else {
                        code.name()?;
                    }
                }
                0x03 => {
                    code.pos += 1;
                    access = code.byte()? & 0xF;
                    code.byte()?;
                    code.byte()?;
                }
                _ => {
                    let seg = code.seg()?;
                    let bits = code.pkg_length()? as u64;
                    let name = NameString { root: false, up: 0, segs: vec![seg] };
                    self.define(frame, &name, Object::Field(Field { kind: kind.clone(), bit, bits, access, update }))?;
                    bit += bits;
                }
            }
        }
        Ok(())
    }

    /// A data object or a name, as a package's element.
    fn element(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        match code.peek().ok_or(Error::Truncated)? {
            byte if starts_name(byte) => {
                let name = code.name()?;
                Ok(Object::Name(self.lookup(&frame.scope, &name).unwrap_or_else(|| format!("{name}"))))
            }
            _ => self.op(code, frame, host),
        }
    }

    fn compare(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<core::cmp::Ordering> {
        let a = self.op(code, frame, host)?;
        let b = self.op(code, frame, host)?;
        Ok(match (&a, &b) {
            (Object::String(x), _) => x.as_bytes().cmp(self.string(&b)?.as_bytes()),
            (Object::Buffer(x), _) => x.as_slice().cmp(self.buffer(&b)?.as_slice()),
            _ => {
                let x = self.integer(a, frame, host)?;
                let y = self.integer(b, frame, host)?;
                x.cmp(&y)
            }
        })
    }

    fn truth(&self, yes: bool) -> Object {
        Object::Integer(if yes { self.ones() } else { 0 })
    }

    /// Stores `value` to the target that follows, and gives it back.
    fn result(&mut self, value: Object, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        let target = self.place(code, frame, host)?;
        self.write_place(&target, value.clone(), frame, host)?;
        Ok(value)
    }

    fn binary(&mut self, op: u8, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        let a = self.int(code, frame, host)?;
        let b = self.int(code, frame, host)?;
        let value = match op {
            0x72 => a.wrapping_add(b),
            0x74 => a.wrapping_sub(b),
            0x77 => a.wrapping_mul(b),
            0x79 => a.checked_shl(b as u32).unwrap_or(0),
            0x7A => a.checked_shr(b as u32).unwrap_or(0),
            0x7B => a & b,
            0x7C => !(a & b),
            0x7D => a | b,
            0x7E => !(a | b),
            0x7F => a ^ b,
            0x85 => a.checked_rem(b).ok_or(Error::DivideByZero)?,
            _ => unreachable!(),
        };
        let value = Object::Integer(self.mask(value));
        self.result(value, code, frame, host)
    }

    /// One term: a definition, a statement or an expression - its value
    /// (Uninitialized for statements).
    fn op(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        self.budget = self.budget.checked_sub(1).ok_or(Error::Budget)?;
        if self.nesting >= NESTING_MAX {
            return Err(Error::Depth.into());
        }
        self.nesting += 1;
        let result = self.op_inner(code, frame, host);
        self.nesting -= 1;
        result
    }

    fn op_inner(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        let first = code.peek().ok_or(Error::Truncated)?;
        if starts_name(first) {
            let name = code.name()?;
            let path = self.lookup(&frame.scope, &name).ok_or_else(|| Error::NotFound(format!("{name}")))?;
            let object = self.get(&path).cloned().ok_or_else(|| Error::NotFound(path.clone()))?;
            return match object {
                Object::Method(method) => {
                    let path = self.resolve_alias(&path);
                    self.invoke(&path, &method, code, frame, host)
                }
                Object::External { args: 0 } => Err(Error::NotFound(path).into()),
                Object::External { .. } => Err(Error::Unsupported("a call to a method declared External and never defined").into()),
                other => self.value_of(other, frame, host),
            };
        }
        code.pos += 1;
        match first {
            0x00 => Ok(Object::Integer(0)),
            0x01 => Ok(Object::Integer(1)),
            0xFF => Ok(Object::Integer(self.ones())),
            0x0A => Ok(Object::Integer(code.number(1)?)),
            0x0B => Ok(Object::Integer(code.number(2)?)),
            0x0C => Ok(Object::Integer(code.number(4)?)),
            0x0E => Ok(Object::Integer(code.number(8)?)),
            0x0D => {
                let mut s = String::new();
                loop {
                    match code.byte()? {
                        0 => break,
                        c => s.push(char::from(c)),
                    }
                }
                Ok(Object::String(s))
            }
            0x11 => {
                let end = code.pkg_end()?;
                let size = self.int(code, frame, host)? as usize;
                if size > 1 << 20 {
                    return Err(Error::Type("a buffer over 1 MiB").into());
                }
                // The size's own term may run past the buffer's end
                // (battery-trip-1's fuzz: a PkgLength shorter than it).
                if code.pos > end {
                    return Err(Error::Type("a buffer's size past its end").into());
                }
                let init = &code.bytes[code.pos..end];
                let mut buffer = vec![0u8; size.max(init.len())];
                buffer[..init.len()].copy_from_slice(init);
                code.pos = end;
                Ok(Object::Buffer(buffer))
            }
            0x12 | 0x13 => {
                let end = code.pkg_end()?;
                let count = if first == 0x12 { u64::from(code.byte()?) } else { self.int(code, frame, host)? } as usize;
                if count > 1 << 16 {
                    return Err(Error::Type("a package of over 65536 elements").into());
                }
                let mut items = Vec::new();
                let mut inner = code.sub(end);
                while inner.pos < inner.end {
                    items.push(self.element(&mut inner, frame, host)?);
                }
                items.resize(count.max(items.len()), Object::Uninitialized);
                code.pos = end;
                Ok(Object::Package(items))
            }
            0x60..=0x67 => Ok(frame.locals[usize::from(first - 0x60)].clone()),
            0x68..=0x6E => match frame.args[usize::from(first - 0x68)].clone() {
                Object::Reference(place) => self.read_place(&place, frame, host),
                other => Ok(other),
            },
            // Definitions.
            0x06 => {
                let source = code.name()?;
                let alias = code.name()?;
                let target = self.lookup(&frame.scope, &source).unwrap_or_else(|| name::exact(&frame.scope, &source).unwrap_or_default());
                self.define(frame, &alias, Object::Alias(target))?;
                Ok(Object::Uninitialized)
            }
            0x08 => {
                let name = code.name()?;
                let value = self.op(code, frame, host)?;
                self.define(frame, &name, value)?;
                Ok(Object::Uninitialized)
            }
            0x10 => {
                let end = code.pkg_end()?;
                let name = code.name()?;
                let path = match self.lookup(&frame.scope, &name) {
                    Some(path) => path,
                    None => self.define(frame, &name, Object::Scope)?,
                };
                self.within(code, frame, host, path, end)
            }
            0x14 => {
                let end = code.pkg_end()?;
                let name = code.name()?;
                let flags = code.byte()?;
                let method = Method { table: code.table, start: code.pos, end, args: flags & 7, serialized: flags & 8 != 0 };
                self.define(frame, &name, Object::Method(method))?;
                code.pos = end;
                Ok(Object::Uninitialized)
            }
            0x15 => {
                let name = code.name()?;
                let _kind = code.byte()?;
                let args = code.byte()?;
                if let Some(path) = name::exact(&frame.scope, &name) {
                    self.names.entry(path).or_insert(Object::External { args });
                }
                Ok(Object::Uninitialized)
            }
            0x8A..=0x8D | 0x8F => {
                let source = self.source(code, frame, host)?;
                let index = self.int(code, frame, host)?;
                // A byte index past 2^61 is no bit index (battery-trip-1's
                // fuzz: the multiplication overflowed).
                let byte = || index.checked_mul(8).ok_or(Error::Type("a buffer field's index past any buffer"));
                let (bit, bits) = match first {
                    0x8A => (byte()?, 32),
                    0x8B => (byte()?, 16),
                    0x8C => (byte()?, 8),
                    0x8D => (index, 1),
                    _ => (byte()?, 64),
                };
                let name = code.name()?;
                self.define(frame, &name, Object::BufferField { source: Box::new(source), bit, bits })?;
                Ok(Object::Uninitialized)
            }
            // Statements and expressions.
            0x70 => {
                let value = self.op(code, frame, host)?;
                self.result(value, code, frame, host)
            }
            0x71 => {
                let place = self.place(code, frame, host)?;
                Ok(Object::Reference(Box::new(place)))
            }
            0x72 | 0x74 | 0x77 | 0x79..=0x7F | 0x85 => self.binary(first, code, frame, host),
            0x73 => {
                let a = self.op(code, frame, host)?;
                let b = self.op(code, frame, host)?;
                let joined = match &a {
                    Object::String(s) => Object::String(format!("{s}{}", self.string(&b)?)),
                    Object::Buffer(x) => Object::Buffer([x.clone(), self.buffer(&b)?].concat()),
                    _ => {
                        let x = self.integer(a, frame, host)?;
                        let y = self.integer(b, frame, host)?;
                        Object::Buffer([self.buffer(&Object::Integer(x))?, self.buffer(&Object::Integer(y))?].concat())
                    }
                };
                self.result(joined, code, frame, host)
            }
            0x75 | 0x76 => {
                let place = self.place(code, frame, host)?;
                let value = self.read_place(&place, frame, host)?;
                let v = self.integer(value, frame, host)?;
                let v = Object::Integer(self.mask(if first == 0x75 { v.wrapping_add(1) } else { v.wrapping_sub(1) }));
                self.write_place(&place, v.clone(), frame, host)?;
                Ok(v)
            }
            0x78 => {
                let a = self.int(code, frame, host)?;
                let b = self.int(code, frame, host)?;
                if b == 0 {
                    return Err(Error::DivideByZero.into());
                }
                let remainder = self.place(code, frame, host)?;
                self.write_place(&remainder, Object::Integer(a % b), frame, host)?;
                self.result(Object::Integer(a / b), code, frame, host)
            }
            0x80 => {
                let v = self.int(code, frame, host)?;
                let v = Object::Integer(self.mask(!v));
                self.result(v, code, frame, host)
            }
            0x81 | 0x82 => {
                let v = self.int(code, frame, host)?;
                let found = if v == 0 {
                    0
                } else if first == 0x81 {
                    64 - u64::from(v.leading_zeros())
                } else {
                    u64::from(v.trailing_zeros()) + 1
                };
                self.result(Object::Integer(found), code, frame, host)
            }
            0x83 => match self.op(code, frame, host)? {
                Object::Reference(place) => self.read_place(&place, frame, host),
                // An argument that was a reference arrives as its value
                // (`invoke`): already what DerefOf would give.
                value @ (Object::Integer(_) | Object::Buffer(_) | Object::Package(_)) => Ok(value),
                Object::String(path) => {
                    let object = self.get(&path).cloned().ok_or(Error::NotFound(path.clone()))?;
                    self.value_of(object, frame, host)
                }
                _ => Err(Error::Type("DerefOf of something not a reference").into()),
            },
            0x84 => {
                // ConcatenateResTemplate: the two without the first's End Tag.
                let a = self.op(code, frame, host)?;
                let b = self.op(code, frame, host)?;
                let mut x = self.buffer(&a)?;
                let y = self.buffer(&b)?;
                if x.len() >= 2 {
                    x.truncate(x.len() - 2);
                }
                x.extend_from_slice(&y);
                self.result(Object::Buffer(x), code, frame, host)
            }
            0x86 => {
                let place = self.place(code, frame, host)?;
                let value = self.int(code, frame, host)?;
                let path = match place {
                    Place::Named(path) => path,
                    _ => String::from("?"),
                };
                self.notified.push((path, value));
                Ok(Object::Uninitialized)
            }
            0x87 => {
                let place = self.place(code, frame, host)?;
                let size = match self.read_place(&place, frame, host)? {
                    Object::String(s) => s.len(),
                    Object::Buffer(b) => b.len(),
                    Object::Package(p) => p.len(),
                    _ => return Err(Error::Type("SizeOf of something without a size").into()),
                };
                Ok(Object::Integer(size as u64))
            }
            0x88 => {
                let source = self.source(code, frame, host)?;
                let index = self.int(code, frame, host)? as usize;
                let reference = Object::Reference(Box::new(Place::Element(Box::new(source), index)));
                self.result(reference, code, frame, host)
            }
            0x89 => Err(Error::Unsupported("Match").into()),
            0x8E => {
                let place = self.place(code, frame, host)?;
                let object = match &place {
                    Place::Named(path) => self.get(path).cloned().unwrap_or(Object::Uninitialized),
                    Place::Debug => return Ok(Object::Integer(16)),
                    other => self.read_place(other, frame, host)?,
                };
                Ok(Object::Integer(type_code(&object)))
            }
            0x90 | 0x91 => {
                let a = self.int(code, frame, host)?;
                let b = self.int(code, frame, host)?;
                Ok(self.truth(if first == 0x90 { a != 0 && b != 0 } else { a != 0 || b != 0 }))
            }
            0x92 => {
                let v = self.int(code, frame, host)?;
                Ok(self.truth(v == 0))
            }
            0x93 => {
                let o = self.compare(code, frame, host)?;
                Ok(self.truth(o.is_eq()))
            }
            0x94 => {
                let o = self.compare(code, frame, host)?;
                Ok(self.truth(o.is_gt()))
            }
            0x95 => {
                let o = self.compare(code, frame, host)?;
                Ok(self.truth(o.is_lt()))
            }
            0x96 => {
                let v = self.op(code, frame, host)?;
                let b = Object::Buffer(self.buffer(&v)?);
                self.result(b, code, frame, host)
            }
            0x97 | 0x98 => {
                let v = self.op(code, frame, host)?;
                let s = match (&v, first) {
                    (Object::Integer(n), 0x97) => format!("{n}"),
                    (Object::Integer(n), _) => format!("0x{:X}", self.mask(*n)),
                    (Object::Buffer(b), 0x97) => b.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(","),
                    (Object::Buffer(b), _) => b.iter().map(|x| format!("0x{x:02X}")).collect::<Vec<_>>().join(","),
                    (Object::String(s), _) => s.clone(),
                    _ => return Err(Error::Type("ToDecimalString or ToHexString of this").into()),
                };
                self.result(Object::String(s), code, frame, host)
            }
            0x99 => {
                let v = self.op(code, frame, host)?;
                let n = match &v {
                    Object::String(s) => self.mask(parse_integer(s, 10)),
                    _ => self.integer(v, frame, host)?,
                };
                self.result(Object::Integer(n), code, frame, host)
            }
            0x9C => {
                let v = self.op(code, frame, host)?;
                let limit = self.int(code, frame, host)?;
                let bytes = self.buffer(&v)?;
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len()).min(limit as usize);
                let s = Object::String(String::from_utf8_lossy(&bytes[..end]).into());
                self.result(s, code, frame, host)
            }
            0x9D => {
                let v = self.op(code, frame, host)?;
                self.result(v, code, frame, host)
            }
            0x9E => {
                let v = self.op(code, frame, host)?;
                let at = self.int(code, frame, host)? as usize;
                let length = self.int(code, frame, host)? as usize;
                let part = match v {
                    Object::String(s) => {
                        let bytes = s.as_bytes();
                        let from = at.min(bytes.len());
                        Object::String(String::from_utf8_lossy(&bytes[from..(from.saturating_add(length)).min(bytes.len())]).into())
                    }
                    other => {
                        let bytes = self.buffer(&other)?;
                        let from = at.min(bytes.len());
                        Object::Buffer(bytes[from..(from.saturating_add(length)).min(bytes.len())].to_vec())
                    }
                };
                self.result(part, code, frame, host)
            }
            0x9F => Err(Stop::Continue),
            0xA0 => {
                let end = code.pkg_end()?;
                let condition = self.int(code, frame, host)? != 0;
                if condition {
                    let mut body = code.sub(end);
                    self.run(&mut body, frame, host)?;
                }
                code.pos = end;
                if code.peek() == Some(0xA1) {
                    code.pos += 1;
                    let end = code.pkg_end()?;
                    if !condition {
                        let mut body = code.sub(end);
                        self.run(&mut body, frame, host)?;
                    }
                    code.pos = end;
                }
                Ok(Object::Uninitialized)
            }
            0xA1 => Err(Error::Type("Else without If").into()),
            0xA2 => {
                let end = code.pkg_end()?;
                let start = code.pos;
                loop {
                    code.pos = start;
                    if self.int(code, frame, host)? == 0 {
                        break;
                    }
                    let mut body = code.sub(end);
                    match self.run(&mut body, frame, host) {
                        Ok(()) | Err(Stop::Continue) => {}
                        Err(Stop::Break) => break,
                        Err(other) => return Err(other),
                    }
                }
                code.pos = end;
                Ok(Object::Uninitialized)
            }
            0xA3 | 0xCC => Ok(Object::Uninitialized),
            0xA4 => {
                let value = self.op(code, frame, host)?;
                Err(Stop::Return(value))
            }
            0xA5 => Err(Stop::Break),
            0x5B => self.extended(code, frame, host),
            other => Err(Error::BadOpcode(u16::from(other)).into()),
        }
    }

    /// Runs the terms up to `end` in scope `path`.
    fn within(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host, path: String, end: usize) -> Run<Object> {
        let outer = core::mem::replace(&mut frame.scope, path);
        let mut body = code.sub(end);
        let result = self.run(&mut body, frame, host);
        frame.scope = outer;
        code.pos = end;
        result.map(|_| Object::Uninitialized)
    }

    fn extended(&mut self, code: &mut Code, frame: &mut Frame, host: &mut dyn Host) -> Run<Object> {
        let op = code.byte()?;
        match op {
            0x01 => {
                let name = code.name()?;
                code.byte()?;
                self.define(frame, &name, Object::Mutex)?;
                Ok(Object::Uninitialized)
            }
            0x02 => {
                let name = code.name()?;
                self.define(frame, &name, Object::Event)?;
                Ok(Object::Uninitialized)
            }
            0x12 => {
                // CondRefOf: whether the name exists, and a reference to it.
                let at = code.pos;
                let exists = match code.peek().ok_or(Error::Truncated)? {
                    byte if starts_name(byte) => {
                        let name = code.name()?;
                        self.lookup(&frame.scope, &name).filter(|p| !matches!(self.get(p), Some(Object::External { .. }) | None))
                    }
                    _ => {
                        code.pos = at;
                        self.place(code, frame, host)?;
                        Some(String::new())
                    }
                };
                let target = self.place(code, frame, host)?;
                match exists {
                    Some(path) if !path.is_empty() => {
                        self.write_place(&target, Object::Reference(Box::new(Place::Named(path))), frame, host)?;
                        Ok(Object::Integer(self.ones()))
                    }
                    Some(_) => Ok(Object::Integer(self.ones())),
                    None => Ok(Object::Integer(0)),
                }
            }
            0x13 => {
                let source = self.source(code, frame, host)?;
                let bit = self.int(code, frame, host)?;
                let bits = self.int(code, frame, host)?;
                let name = code.name()?;
                self.define(frame, &name, Object::BufferField { source: Box::new(source), bit, bits })?;
                Ok(Object::Uninitialized)
            }
            0x1F | 0x20 => Err(Error::Unsupported("Load and LoadTable").into()),
            0x21 => {
                let us = self.int(code, frame, host)?;
                host.sleep(us.min(100));
                Ok(Object::Uninitialized)
            }
            0x22 => {
                let ms = self.int(code, frame, host)?;
                host.sleep(ms.min(10_000) * 1000);
                Ok(Object::Uninitialized)
            }
            0x23 | 0x25 => {
                // Acquire, Wait: one thread runs AML here, so it is
                // always had at once.
                self.place(code, frame, host)?;
                code.number(if op == 0x23 { 2 } else { 0 })?;
                if op == 0x25 {
                    self.int(code, frame, host)?;
                }
                Ok(Object::Integer(0))
            }
            0x24 | 0x26 | 0x27 => {
                self.place(code, frame, host)?;
                Ok(Object::Uninitialized)
            }
            0x28 => {
                let v = self.int(code, frame, host)?;
                let mut n = 0u64;
                for digit in (0..16).rev() {
                    n = n * 10 + ((v >> (4 * digit)) & 0xF);
                }
                self.result(Object::Integer(n), code, frame, host)
            }
            0x29 => {
                let mut v = self.int(code, frame, host)?;
                let mut n = 0u64;
                let mut shift = 0;
                while v > 0 && shift < 64 {
                    n |= (v % 10) << shift;
                    v /= 10;
                    shift += 4;
                }
                self.result(Object::Integer(n), code, frame, host)
            }
            0x30 => Ok(Object::Integer(1)),
            0x31 => Ok(Object::Uninitialized),
            0x32 => Err(Error::Fatal.into()),
            0x33 => Ok(Object::Integer(0)),
            0x80 => {
                let name = code.name()?;
                let space = code.byte()?;
                let offset = self.int(code, frame, host)?;
                let length = self.int(code, frame, host)?;
                let scope = frame.scope.clone();
                self.define(frame, &name, Object::Region(Region { space, offset, length, scope }))?;
                Ok(Object::Uninitialized)
            }
            0x81 | 0x86 | 0x87 => {
                let end = code.pkg_end()?;
                let mut list = code.sub(end);
                let path = |s: &Self, n: NameString, scope: &str| s.lookup(scope, &n).unwrap_or_else(|| name::exact(scope, &n).unwrap_or_default());
                let kind = match op {
                    0x81 => FieldKind::Region(path(self, list.name()?, &frame.scope)),
                    0x86 => {
                        let index = path(self, list.name()?, &frame.scope);
                        let data = path(self, list.name()?, &frame.scope);
                        FieldKind::Index { index, data }
                    }
                    _ => {
                        let region = path(self, list.name()?, &frame.scope);
                        let bank = path(self, list.name()?, &frame.scope);
                        let value = self.int(&mut list, frame, host)?;
                        FieldKind::Bank { region, bank, value }
                    }
                };
                let flags = list.byte()?;
                self.field_list(&mut list, frame, kind, flags)?;
                code.pos = end;
                Ok(Object::Uninitialized)
            }
            0x82 | 0x83 | 0x84 | 0x85 => {
                let end = code.pkg_end()?;
                let name = code.name()?;
                let object = match op {
                    0x82 => Object::Device,
                    0x83 => {
                        let id = code.byte()?;
                        code.number(5)?;
                        Object::Processor { id }
                    }
                    0x84 => {
                        code.number(3)?;
                        Object::PowerResource
                    }
                    _ => Object::ThermalZone,
                };
                let path = self.define(frame, &name, object)?;
                self.within(code, frame, host, path, end)
            }
            0x88 => Err(Error::Unsupported("DataTableRegion").into()),
            other => Err(Error::BadOpcode(0x5B00 | u16::from(other)).into()),
        }
    }

    /// Every device in the namespace with what its names say, in path
    /// order. A device whose `_STA` says it is neither present nor
    /// functioning is listed, but not the devices inside it.
    pub fn devices(&mut self, host: &mut dyn Host) -> Vec<Device> {
        let paths: Vec<String> = self.names.iter().filter(|(_, o)| matches!(o, Object::Device)).map(|(p, _)| p.clone()).collect();
        let mut absent: Vec<String> = Vec::new();
        let mut found = Vec::new();
        for path in paths {
            if absent.iter().any(|a| path.starts_with(&format!("{a}."))) {
                continue;
            }
            let mut device = Device { path: path.clone(), hid: None, cids: Vec::new(), uid: None, adr: None, status: 0xF, resources: Vec::new(), problems: Vec::new() };
            let mut get = |s: &mut Self, what: &str, problems: &mut Vec<(String, Error)>| -> Option<Object> {
                let full = name::join(&path, what);
                s.names.get(&full)?;
                match s.evaluate(&full, &[], host) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        problems.push((what.to_owned(), e));
                        None
                    }
                }
            };
            let mut problems = Vec::new();
            if let Some(v) = get(self, "_STA", &mut problems) {
                device.status = match v {
                    Object::Integer(n) => n,
                    _ => 0xF,
                };
            }
            device.hid = get(self, "_HID", &mut problems).and_then(|v| id_text(&v));
            match get(self, "_CID", &mut problems) {
                Some(Object::Package(items)) => device.cids = items.iter().filter_map(id_text).collect(),
                Some(v) => device.cids = id_text(&v).into_iter().collect(),
                None => {}
            }
            device.uid = get(self, "_UID", &mut problems).and_then(|v| match v {
                Object::Integer(n) => Some(format!("{n}")),
                Object::String(s) => Some(s),
                _ => None,
            });
            device.adr = get(self, "_ADR", &mut problems).and_then(|v| match v {
                Object::Integer(n) => Some(n),
                _ => None,
            });
            if device.status & 1 != 0 {
                if let Some(Object::Buffer(b)) = get(self, "_CRS", &mut problems) {
                    match resource::parse(&b) {
                        Ok(r) => device.resources = r,
                        Err(e) => problems.push(("_CRS".to_owned(), e)),
                    }
                }
            }
            device.problems = problems;
            if device.status & 0x9 == 0 {
                absent.push(path.clone());
            }
            found.push(device);
        }
        found
    }
}

/// An id as `_HID` and `_CID` give it: an EISA id or a string.
fn id_text(object: &Object) -> Option<String> {
    match object {
        Object::Integer(n) => Some(crate::eisa_id(*n)),
        Object::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// `ObjectType`'s numbers.
fn type_code(object: &Object) -> u64 {
    match object {
        Object::Uninitialized | Object::External { .. } | Object::Name(_) | Object::Alias(_) | Object::Scope => 0,
        Object::Integer(_) => 1,
        Object::String(_) => 2,
        Object::Buffer(_) => 3,
        Object::Package(_) => 4,
        Object::Field(_) => 5,
        Object::Device => 6,
        Object::Event => 7,
        Object::Method(_) => 8,
        Object::Mutex => 9,
        Object::Region(_) => 10,
        Object::PowerResource => 11,
        Object::Processor { .. } => 12,
        Object::ThermalZone => 13,
        Object::BufferField { .. } => 14,
        Object::Reference(_) => 20,
    }
}

/// A string as an integer: "0x" hexadecimal, else in `radix` - up to
/// the first character that is not a digit.
fn parse_integer(text: &str, radix: u32) -> u64 {
    let text = text.trim();
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(rest) => (rest, 16),
        None => (text, radix),
    };
    let mut value = 0u64;
    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => value = value.wrapping_mul(u64::from(radix)).wrapping_add(u64::from(d)),
            None => break,
        }
    }
    value
}
