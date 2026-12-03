//! Running AML: loading a table (its declarations made, its top-level
//! code run) and evaluating objects and methods.
//!
//! AML is a tree of terms in prefix form: an opcode, then its operands,
//! each a term of its own; the ones that hold other terms (a scope, a
//! method, an `If`) give their length first (a "PkgLength"). It is run
//! here as it is read - there is no parse tree. A method's code is kept
//! as where it is in its table, and read again each time it runs.
//!
//! One thing cannot be read without the namespace: a name in an
//! expression may be a method call, followed by its arguments, and how
//! many is known only from the method. So a method's code is run only
//! after its table has been loaded (by then every name it can mean is
//! declared), and top-level code - which seldom calls a method - sees
//! what is declared above it.
//!
//! Firmware is not ours: everything is checked. A read past the code's
//! end, an unknown opcode, a method that runs too long (`BUDGET` steps)
//! or calls too deep (`MAX_DEPTH`), are errors, never a hang or a crash.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::array;

use super::namespace::{lead_char, name_char, Namespace, Path, Seg, ROOT};
use super::value::{mask, set_bits, MAX_PACKAGE_NESTING, BufferField, Builtin, Field, FieldKind, Method, Object, Reference, Region, Value};
use super::{Error, Host, Result};

/// How many terms one evaluation may run: a firmware loop that never
/// ends stops here, an error. Generous: QEMU's `_PRT` takes ~5000, a
/// laptop's battery methods a few hundred thousand at most.
pub const BUDGET: u64 = 20_000_000;

/// How deep methods may call each other.
pub const MAX_DEPTH: usize = 48;

/// How deep terms may nest - an operand inside an operand, an If in a
/// While, a call - counted through calls too: each level is a few
/// kilobytes of the program's stack, and nonsense AML can nest without
/// end. Real firmware stays far below (QEMU's deepest is ~20).
pub const MAX_NESTING: usize = 160;

/// A method's arguments and locals, and the objects it declared.
struct Frame {
    locals: [Value; 8],
    args: [Value; 7],
    /// The nodes it made (a `Name` in a method): taken away when it returns.
    created: Vec<usize>,
    /// False for the frame of a table's top-level code.
    method: bool,
}

impl Frame {
    fn new(method: bool, given: Vec<Value>) -> Frame {
        let mut args: [Value; 7] = array::from_fn(|_| Value::Uninitialized);
        for (slot, value) in args.iter_mut().zip(given) {
            *slot = value;
        }
        Frame { locals: array::from_fn(|_| Value::Uninitialized), args, created: Vec::new(), method }
    }
}

/// Where code is read from: a table's AML, between two offsets.
pub(super) struct Cursor {
    code: Rc<[u8]>,
    pub at: usize,
    pub end: usize,
}

impl Cursor {
    pub fn new(code: Rc<[u8]>, at: usize, end: usize) -> Cursor {
        Cursor { code, at, end }
    }

    fn done(&self) -> bool {
        self.at >= self.end
    }

    fn peek(&self) -> Result<u8> {
        if self.at < self.end {
            Ok(self.code[self.at])
        } else {
            Err(Error::new("the AML ends in the middle of a term").at(self.at))
        }
    }

    fn byte(&mut self) -> Result<u8> {
        let b = self.peek()?;
        self.at += 1;
        Ok(b)
    }

    fn number(&mut self, bytes: usize) -> Result<u64> {
        if self.at + bytes > self.end {
            return Err(Error::new("the AML ends in the middle of a number").at(self.at));
        }
        let n = self.code[self.at..self.at + bytes].iter().rev().fold(0u64, |sum, &b| sum << 8 | u64::from(b));
        self.at += bytes;
        Ok(n)
    }

    /// A PkgLength's value: the lead byte's top two bits say how many
    /// bytes follow; with none, its low six bits are the length, else
    /// its low four, and each byte after adds eight more above them.
    fn length(&mut self) -> Result<usize> {
        let lead = self.byte()?;
        let follow = lead >> 6;
        if follow == 0 {
            return Ok(usize::from(lead & 0x3F));
        }
        let mut length = usize::from(lead & 0x0F);
        for i in 0..follow {
            length |= usize::from(self.byte()?) << (4 + 8 * i);
        }
        Ok(length)
    }

    /// A PkgLength, as the offset where the package ends (the length
    /// counts from the PkgLength's own first byte). Checked against the
    /// end of what holds it.
    fn package_end(&mut self) -> Result<usize> {
        let start = self.at;
        let end = start + self.length()?;
        if end > self.end || end < self.at {
            return Err(Error::new("a package longer than what holds it").at(start));
        }
        Ok(end)
    }

    fn sub(&self, end: usize) -> Cursor {
        Cursor { code: self.code.clone(), at: self.at, end }
    }

    fn seg(&mut self) -> Result<Seg> {
        if self.at + 4 > self.end {
            return Err(Error::new("the AML ends in the middle of a name").at(self.at));
        }
        let seg: Seg = self.code[self.at..self.at + 4].try_into().expect("four bytes");
        if !lead_char(seg[0]) || !seg[1..].iter().all(|&b| name_char(b)) {
            return Err(Error::new("a name with characters a name cannot have").at(self.at));
        }
        self.at += 4;
        Ok(seg)
    }

    /// Whether a name begins here.
    fn at_name(&self) -> bool {
        self.peek().is_ok_and(|b| lead_char(b) || matches!(b, b'\\' | b'^' | op::DUAL_NAME | op::MULTI_NAME))
    }

    /// A NameString.
    fn name(&mut self) -> Result<Path> {
        let mut path = Path { absolute: false, up: 0, segs: Vec::new() };
        if self.peek()? == b'\\' {
            path.absolute = true;
            self.at += 1;
        } else {
            while self.peek()? == b'^' {
                path.up = path.up.checked_add(1).ok_or(Error::new("a name with too many ^"))?;
                self.at += 1;
            }
        }
        match self.peek()? {
            op::NULL_NAME => self.at += 1,
            op::DUAL_NAME => {
                self.at += 1;
                path.segs.push(self.seg()?);
                path.segs.push(self.seg()?);
            }
            op::MULTI_NAME => {
                self.at += 1;
                for _ in 0..self.byte()? {
                    path.segs.push(self.seg()?);
                }
            }
            _ => path.segs.push(self.seg()?),
        }
        Ok(path)
    }
}

/// The opcodes.
mod op {
    pub const ZERO: u8 = 0x00;
    pub const NULL_NAME: u8 = 0x00;
    pub const ONE: u8 = 0x01;
    pub const ALIAS: u8 = 0x06;
    pub const NAME: u8 = 0x08;
    pub const BYTE: u8 = 0x0A;
    pub const WORD: u8 = 0x0B;
    pub const DWORD: u8 = 0x0C;
    pub const STRING: u8 = 0x0D;
    pub const QWORD: u8 = 0x0E;
    pub const SCOPE: u8 = 0x10;
    pub const BUFFER: u8 = 0x11;
    pub const PACKAGE: u8 = 0x12;
    pub const VAR_PACKAGE: u8 = 0x13;
    pub const METHOD: u8 = 0x14;
    pub const EXTERNAL: u8 = 0x15;
    pub const DUAL_NAME: u8 = 0x2E;
    pub const MULTI_NAME: u8 = 0x2F;
    pub const EXT: u8 = 0x5B;
    pub const LOCAL0: u8 = 0x60;
    pub const LOCAL7: u8 = 0x67;
    pub const ARG0: u8 = 0x68;
    pub const ARG6: u8 = 0x6E;
    pub const STORE: u8 = 0x70;
    pub const REF_OF: u8 = 0x71;
    pub const ADD: u8 = 0x72;
    pub const CONCAT: u8 = 0x73;
    pub const SUBTRACT: u8 = 0x74;
    pub const INCREMENT: u8 = 0x75;
    pub const DECREMENT: u8 = 0x76;
    pub const MULTIPLY: u8 = 0x77;
    pub const DIVIDE: u8 = 0x78;
    pub const SHIFT_LEFT: u8 = 0x79;
    pub const SHIFT_RIGHT: u8 = 0x7A;
    pub const AND: u8 = 0x7B;
    pub const NAND: u8 = 0x7C;
    pub const OR: u8 = 0x7D;
    pub const NOR: u8 = 0x7E;
    pub const XOR: u8 = 0x7F;
    pub const NOT: u8 = 0x80;
    pub const FIND_SET_LEFT_BIT: u8 = 0x81;
    pub const FIND_SET_RIGHT_BIT: u8 = 0x82;
    pub const DEREF_OF: u8 = 0x83;
    pub const CONCAT_RES: u8 = 0x84;
    pub const MOD: u8 = 0x85;
    pub const NOTIFY: u8 = 0x86;
    pub const SIZE_OF: u8 = 0x87;
    pub const INDEX: u8 = 0x88;
    pub const MATCH: u8 = 0x89;
    pub const CREATE_DWORD_FIELD: u8 = 0x8A;
    pub const CREATE_WORD_FIELD: u8 = 0x8B;
    pub const CREATE_BYTE_FIELD: u8 = 0x8C;
    pub const CREATE_BIT_FIELD: u8 = 0x8D;
    pub const OBJECT_TYPE: u8 = 0x8E;
    pub const CREATE_QWORD_FIELD: u8 = 0x8F;
    pub const LAND: u8 = 0x90;
    pub const LOR: u8 = 0x91;
    pub const LNOT: u8 = 0x92;
    pub const LEQUAL: u8 = 0x93;
    pub const LGREATER: u8 = 0x94;
    pub const LLESS: u8 = 0x95;
    pub const TO_BUFFER: u8 = 0x96;
    pub const TO_DECIMAL_STRING: u8 = 0x97;
    pub const TO_HEX_STRING: u8 = 0x98;
    pub const TO_INTEGER: u8 = 0x99;
    pub const TO_STRING: u8 = 0x9C;
    pub const COPY_OBJECT: u8 = 0x9D;
    pub const MID: u8 = 0x9E;
    pub const CONTINUE: u8 = 0x9F;
    pub const IF: u8 = 0xA0;
    pub const ELSE: u8 = 0xA1;
    pub const WHILE: u8 = 0xA2;
    pub const NOOP: u8 = 0xA3;
    pub const RETURN: u8 = 0xA4;
    pub const BREAK: u8 = 0xA5;
    pub const BREAK_POINT: u8 = 0xCC;
    pub const ONES: u8 = 0xFF;

    /// After EXT.
    pub mod ext {
        pub const MUTEX: u8 = 0x01;
        pub const EVENT: u8 = 0x02;
        pub const COND_REF_OF: u8 = 0x12;
        pub const CREATE_FIELD: u8 = 0x13;
        pub const LOAD_TABLE: u8 = 0x1F;
        pub const LOAD: u8 = 0x20;
        pub const STALL: u8 = 0x21;
        pub const SLEEP: u8 = 0x22;
        pub const ACQUIRE: u8 = 0x23;
        pub const SIGNAL: u8 = 0x24;
        pub const WAIT: u8 = 0x25;
        pub const RESET: u8 = 0x26;
        pub const RELEASE: u8 = 0x27;
        pub const FROM_BCD: u8 = 0x28;
        pub const TO_BCD: u8 = 0x29;
        pub const UNLOAD: u8 = 0x2A;
        pub const REVISION: u8 = 0x30;
        pub const DEBUG: u8 = 0x31;
        pub const FATAL: u8 = 0x32;
        pub const TIMER: u8 = 0x33;
        pub const REGION: u8 = 0x80;
        pub const FIELD: u8 = 0x81;
        pub const DEVICE: u8 = 0x82;
        pub const PROCESSOR: u8 = 0x83;
        pub const POWER_RESOURCE: u8 = 0x84;
        pub const THERMAL_ZONE: u8 = 0x85;
        pub const INDEX_FIELD: u8 = 0x86;
        pub const BANK_FIELD: u8 = 0x87;
        pub const DATA_REGION: u8 = 0x88;
    }
}

/// How a term ended: with a value, or by leaving the code around it.
enum Flow {
    Value(Value),
    Return(Value),
    Break,
    Continue,
}

/// Something a value can be stored in (a "SuperName" or a "Target").
enum Place {
    Null,
    Local(usize),
    Arg(usize),
    Node(usize),
    Debug,
    Ref(Reference),
    /// What `DerefOf` gave: readable (`SizeOf`, `ObjectType`), not a
    /// place to store into.
    Value(Value),
}

/// A `Notify` a method made: `value` for the object `node` (0x80 on a
/// battery: its status changed; on a lid: opened or closed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notification {
    pub node: usize,
    pub value: u64,
}

/// The interpreter: a namespace, and the machine it reaches.
pub struct Interpreter<H: Host> {
    pub ns: Namespace,
    pub host: H,
    /// The integers' width: 32 if the DSDT is of revision 1, else 64.
    pub(super) bits: u8,
    steps: u64,
    /// Inside an operation of many evaluations (`pci_routes`,
    /// `initialize`): the budget is the whole operation's.
    operation: bool,
    nesting: usize,
    /// The steps one evaluation may take (`BUDGET`; tests lower it).
    pub budget: u64,
    frames: Vec<Frame>,
    loading: bool,
    notifications: Vec<Notification>,
    /// What went wrong while tables were loaded, the terms skipped.
    pub load_errors: Vec<Error>,
}

impl<H: Host> Interpreter<H> {
    pub fn new(host: H) -> Interpreter<H> {
        let mut ns = Namespace::new();
        // \_OSI, and the two old names for the same question. The OS is
        // asked whether it is Windows by most firmware: answered yes for
        // the versions (as Linux does), since that is what firmware is
        // tested with.
        ns.add(ROOT, *b"_OSI", Object::Builtin(Builtin::Osi)).expect("a new namespace");
        ns.add(ROOT, *b"_OS_", Object::Value(Value::String(b"Microsoft Windows NT".to_vec()))).expect("a new namespace");
        ns.add(ROOT, *b"_REV", Object::Value(Value::Integer(2))).expect("a new namespace");
        Interpreter {
            ns,
            host,
            bits: 64,
            steps: 0,
            operation: false,
            nesting: 0,
            budget: BUDGET,
            frames: Vec::new(),
            loading: false,
            notifications: Vec::new(),
            load_errors: Vec::new(),
        }
    }

    /// Loads a table: a DSDT or SSDT, with its 36-byte header. Its
    /// declarations are made and its top-level code run. A term that
    /// fails is skipped (if it says how long it is) and noted in
    /// `load_errors`: one thing this interpreter cannot do must not
    /// lose the rest of the table.
    pub fn load(&mut self, table: &[u8]) -> Result<()> {
        if table.len() < 36 {
            return Err(Error::new("a table shorter than its header"));
        }
        let length = u32::from_le_bytes(table[4..8].try_into().expect("four bytes")) as usize;
        if length < 36 || length > table.len() {
            return Err(Error::new("a table whose length is not what it says"));
        }
        if &table[0..4] == b"DSDT" && table[8] < 2 {
            self.bits = 32;
        }
        let code: Rc<[u8]> = Rc::from(&table[36..length]);
        let end = code.len();
        self.steps = 0;
        self.loading = true;
        self.frames.push(Frame::new(false, Vec::new()));
        let result = self.block(&mut Cursor::new(code, 0, end), ROOT);
        self.frames.pop();
        self.loading = false;
        match result? {
            Flow::Value(_) => Ok(()),
            _ => Err(Error::new("a Return, Break or Continue outside a method")),
        }
    }

    /// Runs a term list to its end, or until a term leaves it.
    fn block(&mut self, c: &mut Cursor, scope: usize) -> Result<Flow> {
        while !c.done() {
            let start = c.at;
            match self.term(c, scope) {
                Ok(Flow::Value(_)) => {}
                Ok(flow) => return Ok(flow),
                Err(error) if self.loading && self.frames.len() == 1 => {
                    // Top-level code: skip the term if it says how long
                    // it is, and go on.
                    let error = if error.at.is_none() { error.at(start) } else { error };
                    let skip = skippable(c, start);
                    self.load_errors.push(error);
                    match skip {
                        Some(end) => c.at = end,
                        None => return Err(self.load_errors.pop().expect("just pushed")),
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Flow::Value(Value::Uninitialized))
    }

    /// One term's value. A control statement where a value is wanted is
    /// an error.
    fn arg(&mut self, c: &mut Cursor, scope: usize) -> Result<Value> {
        match self.term(c, scope)? {
            Flow::Value(value) => Ok(value),
            _ => Err(Error::new("a statement where a value should be").at(c.at)),
        }
    }

    fn integer_arg(&mut self, c: &mut Cursor, scope: usize) -> Result<u64> {
        let value = self.arg(c, scope)?;
        self.integer(&value)
    }

    /// A value as an integer, looking through references first - at
    /// most 16: a package element can be made to refer to itself.
    pub(super) fn integer(&mut self, value: &Value) -> Result<u64> {
        let mut value = value.clone();
        for _ in 0..16 {
            match value {
                Value::Reference(r) => value = self.deref(&r)?,
                other => return other.to_integer(self.bits),
            }
        }
        Err(Error::new("a reference to a reference to ... too many"))
    }

    /// Counts a level of nesting that is not a term (a field reached
    /// through another field): the same limit, the same stack.
    pub(super) fn enter(&mut self) -> Result<()> {
        if self.nesting >= MAX_NESTING {
            return Err(Error::new("AML nested too deep"));
        }
        self.nesting += 1;
        Ok(())
    }

    pub(super) fn leave(&mut self) {
        self.nesting -= 1;
    }

    fn ones(&self) -> u64 {
        mask(self.bits)
    }

    fn boolean(&self, b: bool) -> Value {
        Value::Integer(if b { self.ones() } else { 0 })
    }

    fn tick(&mut self, at: usize) -> Result<()> {
        self.steps += 1;
        if self.steps > self.budget {
            return Err(Error::new("AML that ran too long (a loop that never ends?)").at(at));
        }
        Ok(())
    }

    /// One term, its nesting counted.
    fn term(&mut self, c: &mut Cursor, scope: usize) -> Result<Flow> {
        if self.nesting >= MAX_NESTING {
            return Err(Error::new("AML nested too deep").at(c.at));
        }
        self.nesting += 1;
        let flow = self.term_inner(c, scope);
        self.nesting -= 1;
        flow
    }

    fn term_inner(&mut self, c: &mut Cursor, scope: usize) -> Result<Flow> {
        self.tick(c.at)?;
        if c.at_name() {
            let at = c.at;
            let path = c.name()?;
            let node = self.ns.resolve(scope, &path).ok_or_else(|| Error::path("a name that names nothing", &path).at(at))?;
            return Ok(Flow::Value(self.node_value(node, Some(c), scope)?));
        }
        let at = c.at;
        let opcode = c.byte()?;
        let value = match opcode {
            op::ZERO => Value::Integer(0),
            op::ONE => Value::Integer(1),
            op::ONES => Value::Integer(self.ones()),
            op::BYTE => Value::Integer(c.number(1)?),
            op::WORD => Value::Integer(c.number(2)?),
            op::DWORD => Value::Integer(c.number(4)?),
            op::QWORD => Value::Integer(c.number(8)? & self.ones()),
            op::EXT => return self.ext_term(c, scope, at),
            op::LOCAL0..=op::LOCAL7 => self.frame()?.locals[usize::from(opcode - op::LOCAL0)].clone(),
            op::ARG0..=op::ARG6 => self.frame()?.args[usize::from(opcode - op::ARG0)].clone(),
            op::STRING | op::ALIAS | op::NAME | op::SCOPE | op::BUFFER | op::PACKAGE | op::VAR_PACKAGE | op::METHOD | op::EXTERNAL => return self.data_term(c, scope, opcode, at),
            op::STORE | op::REF_OF | op::INCREMENT | op::DECREMENT | op::DEREF_OF | op::NOTIFY | op::SIZE_OF | op::INDEX | op::MATCH | op::CREATE_DWORD_FIELD | op::CREATE_WORD_FIELD | op::CREATE_BYTE_FIELD | op::CREATE_BIT_FIELD | op::CREATE_QWORD_FIELD | op::OBJECT_TYPE | op::COPY_OBJECT => return self.object_term(c, scope, opcode, at),
            op::ADD | op::SUBTRACT | op::MULTIPLY | op::SHIFT_LEFT | op::SHIFT_RIGHT | op::AND | op::NAND | op::OR | op::NOR | op::XOR | op::MOD | op::CONCAT | op::CONCAT_RES | op::DIVIDE | op::NOT | op::FIND_SET_LEFT_BIT | op::FIND_SET_RIGHT_BIT | op::LAND | op::LOR | op::LNOT | op::LEQUAL | op::LGREATER | op::LLESS => return self.math_term(c, scope, opcode, at),
            op::TO_BUFFER | op::TO_DECIMAL_STRING | op::TO_HEX_STRING | op::TO_INTEGER | op::TO_STRING | op::MID => return self.conversion_term(c, scope, opcode, at),
            op::CONTINUE | op::BREAK | op::NOOP | op::BREAK_POINT | op::RETURN | op::IF | op::ELSE | op::WHILE => return self.control_term(c, scope, opcode, at),
            other => return Err(Error::new("an opcode this interpreter does not know").with_byte(other).at(at)),
        };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn data_term(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        let _ = (&scope, at);
        let value = match opcode {
                op::STRING => {
                    let mut text = Vec::new();
                    loop {
                        match c.byte()? {
                            0 => break,
                            b => text.push(b),
                        }
                    }
                    Value::String(text)
                }
                op::ALIAS => {
                    let source = c.name()?;
                    let alias = c.name()?;
                    let target = self.ns.resolve(scope, &source).ok_or_else(|| Error::path("an alias of nothing", &source))?;
                    self.declare(scope, &alias, Object::Alias(target))?;
                    Value::Uninitialized
                }
                op::NAME => {
                    let path = c.name()?;
                    let value = self.data_object(c, scope)?;
                    self.declare(scope, &path, Object::Value(value.copied()))?;
                    Value::Uninitialized
                }
                op::SCOPE => {
                    let end = c.package_end()?;
                    let path = c.name()?;
                    let inner = self.ns.resolve(scope, &path).ok_or_else(|| Error::path("a scope that is not there", &path))?;
                    let flow = self.block(&mut c.sub(end), inner)?;
                    c.at = end;
                    return Ok(flow);
                }
                op::BUFFER => {
                    let end = c.package_end()?;
                    let mut inner = c.sub(end);
                    let size = self.integer_arg(&mut inner, scope)?;
                    // The bytes after the size: its first ones.
                    let initial = &c.code[inner.at..end];
                    let size = usize::try_from(size).map_err(|_| Error::new("a buffer too big"))?;
                    if size > 1 << 20 {
                        return Err(Error::new("a buffer bigger than a megabyte").at(at));
                    }
                    let mut bytes = alloc::vec![0u8; size.max(initial.len())];
                    bytes[..initial.len()].copy_from_slice(initial);
                    c.at = end;
                    Value::buffer(bytes)
                }
                op::PACKAGE | op::VAR_PACKAGE => {
                    let end = c.package_end()?;
                    let mut inner = c.sub(end);
                    let count = if opcode == op::PACKAGE { u64::from(inner.byte()?) } else { self.integer_arg(&mut inner, scope)? };
                    let elements = self.elements(&mut inner, scope, count)?;
                    c.at = end;
                    Value::package(elements)
                }
                op::METHOD => {
                    let end = c.package_end()?;
                    let path = c.name()?;
                    let flags = c.byte()?;
                    let method = Method { code: c.code.clone(), start: c.at, end, args: flags & 7, serialized: flags & 8 != 0 };
                    self.declare(scope, &path, Object::Method(method))?;
                    c.at = end;
                    Value::Uninitialized
                }
                op::EXTERNAL => {
                    // Only what an SSDT expects another table to declare.
                    c.name()?;
                    c.byte()?;
                    c.byte()?;
                    Value::Uninitialized
                }
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn object_term(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        let _ = (&scope, at);
        let value = match opcode {
                op::STORE => {
                    let value = self.arg(c, scope)?;
                    let place = self.place(c, scope)?;
                    self.store(&place, value.clone())?;
                    value
                }
                op::REF_OF => {
                    let place = self.place(c, scope)?;
                    Value::Reference(self.reference_to(place)?)
                }
                op::INCREMENT | op::DECREMENT => {
                    let place = self.place(c, scope)?;
                    let old = self.place_value(&place)?;
                    let old = self.integer(&old)?;
                    let new = if opcode == op::INCREMENT { old.wrapping_add(1) } else { old.wrapping_sub(1) } & self.ones();
                    self.store(&place, Value::Integer(new))?;
                    Value::Integer(new)
                }
                op::DEREF_OF => {
                    let value = self.arg(c, scope)?;
                    match value {
                        Value::Reference(r) => self.deref(&r)?,
                        // A string: the name of the object to read.
                        Value::String(text) => {
                            let path = core::str::from_utf8(&text).ok().and_then(Path::parse).ok_or(Error::new("DerefOf a string that is not a name"))?;
                            let node = self.ns.resolve(scope, &path).ok_or_else(|| Error::path("DerefOf a name that names nothing", &path))?;
                            self.node_value(node, None, scope)?
                        }
                        _ => return Err(Error::new("DerefOf something that is not a reference").at(at)),
                    }
                }
                op::NOTIFY => {
                    let place = self.place(c, scope)?;
                    let value = self.integer_arg(c, scope)?;
                    let node = match place {
                        Place::Node(n) => n,
                        Place::Ref(Reference::Node(n)) => n,
                        _ => return Err(Error::new("Notify of something that is not a named object").at(at)),
                    };
                    if self.notifications.len() < 256 {
                        self.notifications.push(Notification { node, value });
                    }
                    Value::Uninitialized
                }
                op::SIZE_OF => {
                    let place = self.place(c, scope)?;
                    let value = self.place_value(&place)?;
                    let value = self.through(value)?;
                    Value::Integer(match value {
                        Value::String(s) => s.len() as u64,
                        Value::Buffer(b) => b.borrow().len() as u64,
                        Value::Package(p) => p.borrow().len() as u64,
                        _ => return Err(Error::new("SizeOf something that has no size").at(at)),
                    })
                }
                op::INDEX => {
                    let source = self.arg(c, scope)?;
                    let index = self.integer_arg(c, scope)?;
                    let source = self.through(source)?;
                    let reference = index_into(source, index).map_err(|e| e.at(at))?;
                    let reference = Value::Reference(reference);
                    self.result(c, scope, reference)?
                }
                op::MATCH => {
                    let package = self.arg(c, scope)?;
                    let first = c.byte()?;
                    let a = self.integer_arg(c, scope)?;
                    let second = c.byte()?;
                    let b = self.integer_arg(c, scope)?;
                    let start = self.integer_arg(c, scope)?;
                    let Value::Package(elements) = self.through(package)? else {
                        return Err(Error::new("Match in something that is not a package").at(at));
                    };
                    let elements = elements.borrow().clone();
                    let mut found = self.ones();
                    for (i, element) in elements.iter().enumerate().skip(start as usize) {
                        let Ok(n) = element.to_integer(self.bits) else { continue };
                        if matches(first, n, a) && matches(second, n, b) {
                            found = i as u64;
                            break;
                        }
                    }
                    Value::Integer(found)
                }
                op::CREATE_DWORD_FIELD | op::CREATE_WORD_FIELD | op::CREATE_BYTE_FIELD | op::CREATE_BIT_FIELD | op::CREATE_QWORD_FIELD => {
                    let source = self.arg(c, scope)?;
                    let index = self.integer_arg(c, scope)? as usize;
                    let path = c.name()?;
                    let (bit_offset, bit_length) = match opcode {
                        op::CREATE_BIT_FIELD => (index, 1),
                        op::CREATE_BYTE_FIELD => (index * 8, 8),
                        op::CREATE_WORD_FIELD => (index * 8, 16),
                        op::CREATE_DWORD_FIELD => (index * 8, 32),
                        _ => (index * 8, 64),
                    };
                    self.create_field(scope, source, bit_offset, bit_length, &path)?;
                    Value::Uninitialized
                }
                op::OBJECT_TYPE => {
                    let place = self.place(c, scope)?;
                    Value::Integer(match place {
                        Place::Node(n) | Place::Ref(Reference::Node(n)) => self.ns.node(self.unalias(n)).object.type_number(),
                        Place::Debug => 16,
                        other => {
                            let value = self.place_value(&other)?;
                            self.through(value)?.type_number()
                        }
                    })
                }
                op::COPY_OBJECT => {
                    let value = self.arg(c, scope)?;
                    let place = self.place(c, scope)?;
                    match place {
                        Place::Node(n) => self.ns.node_mut(n).object = Object::Value(value.copied()),
                        Place::Local(i) => self.frame_mut()?.locals[i] = value.copied(),
                        Place::Arg(i) => self.frame_mut()?.args[i] = value.copied(),
                        other => self.store(&other, value.clone())?,
                    }
                    value
                }
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn math_term(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        let _ = (&scope, at);
        let value = match opcode {
                op::ADD | op::SUBTRACT | op::MULTIPLY | op::SHIFT_LEFT | op::SHIFT_RIGHT | op::AND | op::NAND | op::OR | op::NOR | op::XOR | op::MOD => {
                    let a = self.integer_arg(c, scope)?;
                    let b = self.integer_arg(c, scope)?;
                    let n = match opcode {
                        op::ADD => a.wrapping_add(b),
                        op::SUBTRACT => a.wrapping_sub(b),
                        op::MULTIPLY => a.wrapping_mul(b),
                        op::SHIFT_LEFT => a.checked_shl(b.min(64) as u32).unwrap_or(0),
                        op::SHIFT_RIGHT => a.checked_shr(b.min(64) as u32).unwrap_or(0),
                        op::AND => a & b,
                        op::NAND => !(a & b),
                        op::OR => a | b,
                        op::NOR => !(a | b),
                        op::XOR => a ^ b,
                        _ => a.checked_rem(b).ok_or(Error::new("Mod by zero").at(at))?,
                    } & self.ones();
                    self.result(c, scope, Value::Integer(n))?
                }
                op::CONCAT => {
                    let a = self.arg(c, scope)?;
                    let b = self.arg(c, scope)?;
                    let joined = self.concat(a, b)?;
                    self.result(c, scope, joined)?
                }
                op::CONCAT_RES => {
                    let a = self.arg(c, scope)?;
                    let b = self.arg(c, scope)?;
                    let joined = concat_resources(&a.to_bytes(self.bits)?, &b.to_bytes(self.bits)?);
                    self.result(c, scope, Value::buffer(joined))?
                }
                op::DIVIDE => {
                    let a = self.integer_arg(c, scope)?;
                    let b = self.integer_arg(c, scope)?;
                    if b == 0 {
                        return Err(Error::new("Divide by zero").at(at));
                    }
                    let remainder = self.place(c, scope)?;
                    self.store(&remainder, Value::Integer(a % b))?;
                    self.result(c, scope, Value::Integer(a / b))?
                }
                op::NOT | op::FIND_SET_LEFT_BIT | op::FIND_SET_RIGHT_BIT => {
                    let a = self.integer_arg(c, scope)?;
                    let n = match opcode {
                        op::NOT => !a & self.ones(),
                        op::FIND_SET_LEFT_BIT => u64::from(64 - a.leading_zeros()),
                        _ if a == 0 => 0,
                        _ => u64::from(a.trailing_zeros() + 1),
                    };
                    self.result(c, scope, Value::Integer(n))?
                }
                op::LAND | op::LOR => {
                    let a = self.integer_arg(c, scope)?;
                    let b = self.integer_arg(c, scope)?;
                    self.boolean(if opcode == op::LAND { a != 0 && b != 0 } else { a != 0 || b != 0 })
                }
                op::LNOT => {
                    let a = self.integer_arg(c, scope)?;
                    self.boolean(a == 0)
                }
                op::LEQUAL | op::LGREATER | op::LLESS => {
                    let a = self.arg(c, scope)?;
                    let b = self.arg(c, scope)?;
                    let order = self.compare(a, b)?;
                    self.boolean(match opcode {
                        op::LEQUAL => order.is_eq(),
                        op::LGREATER => order.is_gt(),
                        _ => order.is_lt(),
                    })
                }
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn conversion_term(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        let _ = (&scope, at);
        let value = match opcode {
                op::TO_BUFFER => {
                    let a = self.arg(c, scope)?;
                    let a = self.through(a)?;
                    let bytes = match a {
                        // An empty string is an empty buffer, not one 0.
                        Value::String(s) if s.is_empty() => Vec::new(),
                        other => other.to_bytes(self.bits)?,
                    };
                    self.result(c, scope, Value::buffer(bytes))?
                }
                op::TO_DECIMAL_STRING | op::TO_HEX_STRING => {
                    let a = self.arg(c, scope)?;
                    let a = self.through(a)?;
                    let decimal = opcode == op::TO_DECIMAL_STRING;
                    let text = match a {
                        Value::Integer(n) if decimal => alloc::format!("{n}"),
                        Value::Integer(n) => alloc::format!("0x{n:X}"),
                        Value::Buffer(b) => {
                            let parts: Vec<String> =
                                b.borrow().iter().map(|&x| if decimal { alloc::format!("{x}") } else { alloc::format!("0x{x:02X}") }).collect();
                            parts.join(",")
                        }
                        Value::String(s) => String::from_utf8_lossy(&s).into_owned(),
                        _ => return Err(Error::new("a conversion of something that is not data").at(at)),
                    };
                    self.result(c, scope, Value::String(text.into_bytes()))?
                }
                op::TO_INTEGER => {
                    let a = self.arg(c, scope)?;
                    let n = match self.through(a)? {
                        Value::String(s) => parse_integer(&s) & self.ones(),
                        other => self.integer(&other)?,
                    };
                    self.result(c, scope, Value::Integer(n))?
                }
                op::TO_STRING => {
                    let a = self.arg(c, scope)?;
                    let limit = self.integer_arg(c, scope)?;
                    let bytes = self.through(a)?.to_bytes(self.bits)?;
                    let text: Vec<u8> = bytes.iter().copied().take_while(|&b| b != 0).take(limit.min(usize::MAX as u64) as usize).collect();
                    self.result(c, scope, Value::String(text))?
                }
                op::MID => {
                    let source = self.arg(c, scope)?;
                    let index = self.integer_arg(c, scope)? as usize;
                    let length = self.integer_arg(c, scope)? as usize;
                    let part = |bytes: &[u8]| bytes.get(index.min(bytes.len())..index.saturating_add(length).min(bytes.len())).unwrap_or(&[]).to_vec();
                    let value = match self.through(source)? {
                        Value::String(s) => Value::String(part(&s)),
                        Value::Buffer(b) => Value::buffer(part(&b.borrow())),
                        _ => return Err(Error::new("Mid of something that is not a string or a buffer").at(at)),
                    };
                    self.result(c, scope, value)?
                }
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn control_term(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        let _ = (&scope, at);
        let value = match opcode {
                op::CONTINUE => return Ok(Flow::Continue),
                op::BREAK => return Ok(Flow::Break),
                op::NOOP | op::BREAK_POINT => Value::Uninitialized,
                op::RETURN => {
                    let value = if c.done() { Value::Uninitialized } else { self.arg(c, scope)? };
                    return Ok(Flow::Return(value));
                }
                op::IF => {
                    let end = c.package_end()?;
                    let mut inner = c.sub(end);
                    let taken = self.integer_arg(&mut inner, scope)? != 0;
                    let mut flow = Flow::Value(Value::Uninitialized);
                    if taken {
                        flow = self.block(&mut inner, scope)?;
                    }
                    c.at = end;
                    if !c.done() && c.peek()? == op::ELSE {
                        c.at += 1;
                        let end = c.package_end()?;
                        if !taken {
                            flow = self.block(&mut c.sub(end), scope)?;
                        }
                        c.at = end;
                    }
                    return Ok(flow);
                }
                op::ELSE => {
                    // An Else with no If before it: skipped, as ACPICA does.
                    let end = c.package_end()?;
                    c.at = end;
                    Value::Uninitialized
                }
                op::WHILE => {
                    let end = c.package_end()?;
                    let start = c.at;
                    loop {
                        let mut inner = Cursor::new(c.code.clone(), start, end);
                        if self.integer_arg(&mut inner, scope)? == 0 {
                            break;
                        }
                        match self.block(&mut inner, scope)? {
                            Flow::Break => break,
                            Flow::Return(value) => {
                                c.at = end;
                                return Ok(Flow::Return(value));
                            }
                            Flow::Value(_) | Flow::Continue => {}
                        }
                    }
                    c.at = end;
                    Value::Uninitialized
                }
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    /// The terms after EXT (0x5B).
    fn ext_term(&mut self, c: &mut Cursor, scope: usize, at: usize) -> Result<Flow> {
        use op::ext;
        let opcode = c.byte()?;
        match opcode {
            ext::MUTEX | ext::EVENT | ext::CREATE_FIELD | ext::REGION | ext::FIELD | ext::INDEX_FIELD | ext::BANK_FIELD | ext::DEVICE | ext::PROCESSOR | ext::POWER_RESOURCE | ext::THERMAL_ZONE | ext::DATA_REGION => self.ext_declaration(c, scope, opcode, at),
            ext::COND_REF_OF | ext::LOAD | ext::LOAD_TABLE | ext::UNLOAD | ext::STALL | ext::SLEEP | ext::ACQUIRE | ext::RELEASE | ext::SIGNAL | ext::RESET | ext::WAIT | ext::FROM_BCD | ext::TO_BCD | ext::REVISION | ext::DEBUG | ext::FATAL | ext::TIMER => self.ext_operation(c, scope, opcode, at),
            other => Err(Error::new("an extended opcode this interpreter does not know").with_byte(other).at(at)),
        }
    }

    #[inline(never)]
    fn ext_declaration(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        use op::ext;
        let value = match opcode {
                ext::MUTEX => {
                    let path = c.name()?;
                    c.byte()?; // its sync level
                    self.declare(scope, &path, Object::Mutex)?;
                    Value::Uninitialized
                }
                ext::EVENT => {
                    let path = c.name()?;
                    self.declare(scope, &path, Object::Event)?;
                    Value::Uninitialized
                }
                ext::CREATE_FIELD => {
                    let source = self.arg(c, scope)?;
                    let bit_offset = self.integer_arg(c, scope)? as usize;
                    let bit_length = self.integer_arg(c, scope)? as usize;
                    let path = c.name()?;
                    self.create_field(scope, source, bit_offset, bit_length, &path)?;
                    Value::Uninitialized
                }
                ext::REGION => {
                    let path = c.name()?;
                    let space = c.byte()?;
                    let base = self.integer_arg(c, scope)?;
                    let length = self.integer_arg(c, scope)?;
                    self.declare(scope, &path, Object::Region(Region { space, base, length }))?;
                    Value::Uninitialized
                }
                ext::FIELD | ext::INDEX_FIELD | ext::BANK_FIELD => {
                    let end = c.package_end()?;
                    let mut inner = c.sub(end);
                    let first = inner.name()?;
                    let first = self.ns.resolve(scope, &first).ok_or_else(|| Error::path("a field in a region that is not there", &first))?;
                    let kind = match opcode {
                        ext::FIELD => FieldKind::Region(first),
                        ext::INDEX_FIELD => {
                            let data = inner.name()?;
                            let data = self.ns.resolve(scope, &data).ok_or_else(|| Error::path("an index field's data that is not there", &data))?;
                            FieldKind::Index { index: first, data }
                        }
                        _ => {
                            let bank = inner.name()?;
                            let bank = self.ns.resolve(scope, &bank).ok_or_else(|| Error::path("a bank field's bank that is not there", &bank))?;
                            let value = self.integer_arg(&mut inner, scope)?;
                            FieldKind::Bank { region: first, bank, value }
                        }
                    };
                    let flags = inner.byte()?;
                    self.field_list(&mut inner, scope, kind, flags)?;
                    c.at = end;
                    Value::Uninitialized
                }
                ext::DEVICE | ext::PROCESSOR | ext::POWER_RESOURCE | ext::THERMAL_ZONE => {
                    let end = c.package_end()?;
                    let path = c.name()?;
                    let object = match opcode {
                        ext::DEVICE => Object::Device,
                        ext::PROCESSOR => {
                            c.number(1 + 4 + 1)?; // its id, PBLK address and length
                            Object::Processor
                        }
                        ext::POWER_RESOURCE => {
                            c.number(1 + 2)?; // its system level and order
                            Object::PowerResource
                        }
                        _ => Object::ThermalZone,
                    };
                    let node = self.declare_scope(scope, &path, object)?;
                    let flow = self.block(&mut c.sub(end), node)?;
                    c.at = end;
                    return Ok(flow);
                }
                ext::DATA_REGION => return Err(Error::new("a DataTableRegion: not supported").at(at)),
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    #[inline(never)]
    fn ext_operation(&mut self, c: &mut Cursor, scope: usize, opcode: u8, at: usize) -> Result<Flow> {
        use op::ext;
        let value = match opcode {
                ext::COND_REF_OF => {
                    // The one place a name may name nothing.
                    let found = if c.at_name() {
                        let path = c.name()?;
                        self.ns.resolve(scope, &path).map(Place::Node)
                    } else {
                        Some(self.place(c, scope)?)
                    };
                    let target = self.place(c, scope)?;
                    match found {
                        Some(place) => {
                            let reference = self.reference_to(place)?;
                            self.store(&target, Value::Reference(reference))?;
                            Value::Integer(self.ones())
                        }
                        None => Value::Integer(0),
                    }
                }
                ext::LOAD | ext::LOAD_TABLE | ext::UNLOAD => {
                    return Err(Error::new("a table loaded by AML (Load, LoadTable): not supported").at(at));
                }
                ext::STALL => {
                    let microseconds = self.integer_arg(c, scope)?;
                    self.host.stall(microseconds.min(100));
                    Value::Uninitialized
                }
                ext::SLEEP => {
                    let milliseconds = self.integer_arg(c, scope)?;
                    self.host.sleep(milliseconds.min(10_000));
                    Value::Uninitialized
                }
                ext::ACQUIRE => {
                    // One thread runs AML here: a mutex is always free.
                    self.place(c, scope)?;
                    c.number(2)?;
                    Value::Integer(0)
                }
                ext::RELEASE | ext::SIGNAL | ext::RESET => {
                    self.place(c, scope)?;
                    Value::Uninitialized
                }
                ext::WAIT => {
                    self.place(c, scope)?;
                    self.integer_arg(c, scope)?;
                    // Nothing else signals: say it timed out (non-zero).
                    Value::Integer(self.ones())
                }
                ext::FROM_BCD | ext::TO_BCD => {
                    let a = self.integer_arg(c, scope)?;
                    let n = if opcode == ext::FROM_BCD { from_bcd(a) } else { to_bcd(a) };
                    self.result(c, scope, Value::Integer(n))?
                }
                ext::REVISION => Value::Integer(0x2023_0331),
                ext::DEBUG => Value::Uninitialized,
                ext::FATAL => {
                    let kind = c.byte()?;
                    let code = c.number(4)?;
                    let argument = self.integer_arg(c, scope)?;
                    let _ = (kind, code, argument);
                    return Err(Error::new("the firmware's AML called Fatal").at(at));
                }
                ext::TIMER => Value::Integer(self.host.timer()),
                other => return Err(Error::new("an opcode in the wrong group").with_byte(other).at(at)),
            };
        Ok(Flow::Value(value))
    }

    /// What a `Name` is given: a data object - a constant, a string, a
    /// buffer, a package. (Any term, as ACPICA allows.)
    fn data_object(&mut self, c: &mut Cursor, scope: usize) -> Result<Value> {
        self.arg(c, scope)
    }

    /// A package's elements: data objects, or names - which are not
    /// evaluated (in `_PRT`, `LNKA` is the device itself).
    fn elements(&mut self, c: &mut Cursor, scope: usize, count: u64) -> Result<Vec<Value>> {
        if count > 1 << 16 {
            return Err(Error::new("a package of more than 65536 elements"));
        }
        let mut elements = Vec::new();
        while !c.done() {
            if c.at_name() {
                let path = c.name()?;
                elements.push(match self.ns.resolve(scope, &path) {
                    Some(node) => Value::Reference(Reference::Node(node)),
                    None => Value::Unresolved(path, scope),
                });
            } else {
                let at = c.at;
                // Data only, as ASL writes packages: a reference here
                // (a local holding one) could make a package that holds
                // itself.
                match self.arg(c, scope)? {
                    Value::Reference(_) | Value::Unresolved(..) => return Err(Error::new("a package element that is a reference").at(at)),
                    value => elements.push(value),
                }
            }
        }
        while (elements.len() as u64) < count {
            elements.push(Value::Uninitialized);
        }
        Ok(elements)
    }

    /// A field list: the fields' names and widths, in order, each
    /// after the last; reserved bits skipped; `AccessAs` changing the
    /// access width of those after it.
    fn field_list(&mut self, c: &mut Cursor, scope: usize, kind: FieldKind, flags: u8) -> Result<()> {
        let mut access = access_width(flags & 0x0F);
        let update = (flags >> 5) & 3;
        let mut bit_offset = 0u64;
        while !c.done() {
            match c.peek()? {
                0x00 => {
                    c.at += 1;
                    bit_offset += c.length()? as u64;
                }
                0x01 => {
                    c.at += 1;
                    access = access_width(c.byte()? & 0x0F);
                    c.byte()?; // its attributes
                }
                0x02 => {
                    // A connection (GPIO, serial bus): which, for the
                    // fields after it. Not supported; read and passed.
                    c.at += 1;
                    if c.peek()? == op::BUFFER {
                        self.arg(c, scope)?;
                    } else {
                        c.name()?;
                    }
                }
                0x03 => {
                    c.at += 1;
                    access = access_width(c.byte()? & 0x0F);
                    c.byte()?;
                    c.byte()?;
                }
                _ => {
                    let seg = c.seg()?;
                    let bit_length = c.length()? as u64;
                    let field = Field { kind: kind.clone(), bit_offset, bit_length, access, update };
                    let path = Path { absolute: false, up: 0, segs: alloc::vec![seg] };
                    self.declare(scope, &path, Object::Field(field))?;
                    bit_offset += bit_length;
                }
            }
        }
        Ok(())
    }

    fn create_field(&mut self, scope: usize, source: Value, bit_offset: usize, bit_length: usize, path: &Path) -> Result<()> {
        let Value::Buffer(buffer) = self.through(source)? else {
            return Err(Error::path("a buffer field in something that is not a buffer", path));
        };
        if bit_length == 0 || bit_offset + bit_length > buffer.borrow().len() * 8 {
            return Err(Error::path("a buffer field past its buffer's end", path));
        }
        self.declare(scope, path, Object::BufferField(BufferField { buffer, bit_offset, bit_length }))?;
        Ok(())
    }

    /// Declares an object. In a method, it is the method's, and goes
    /// when it returns. A name declared twice at the top level (which
    /// some firmware does, in two tables) keeps the first.
    fn declare(&mut self, scope: usize, path: &Path, object: Object) -> Result<usize> {
        let (parent, name) = self.ns.place(scope, path)?;
        if let Some(existing) = self.ns.child(parent, name) {
            if self.in_method() {
                return Err(Error::path("a method declared a name that is there already", path));
            }
            self.load_errors.push(Error::path("a name declared twice; the first kept", path));
            return Ok(existing);
        }
        let node = self.ns.add(parent, name, object)?;
        if let Some(frame) = self.frames.last_mut().filter(|f| f.method) {
            frame.created.push(node);
        }
        Ok(node)
    }

    /// Declares a device (or processor, power resource, thermal zone): a
    /// scope with objects in it. One declared twice is the same one,
    /// its objects added to - firmware splits devices over tables.
    fn declare_scope(&mut self, scope: usize, path: &Path, object: Object) -> Result<usize> {
        let (parent, name) = self.ns.place(scope, path)?;
        if let Some(existing) = self.ns.child(parent, name) {
            return Ok(existing);
        }
        self.declare(scope, path, object)
    }

    fn in_method(&self) -> bool {
        self.frames.last().is_some_and(|f| f.method)
    }

    fn frame(&self) -> Result<&Frame> {
        self.frames.last().ok_or(Error::new("a local or argument outside a method"))
    }

    fn frame_mut(&mut self) -> Result<&mut Frame> {
        self.frames.last_mut().ok_or(Error::new("a local or argument outside a method"))
    }

    /// The node an alias names, through any number of aliases.
    pub(super) fn unalias(&self, mut node: usize) -> usize {
        for _ in 0..16 {
            match self.ns.node(node).object {
                Object::Alias(target) => node = target,
                _ => break,
            }
        }
        node
    }

    /// A named object's value: a method called (its arguments read from
    /// `c`), a field read, data given as it is; anything else (a
    /// device, a region) as a reference to it.
    fn node_value(&mut self, node: usize, c: Option<&mut Cursor>, scope: usize) -> Result<Value> {
        let node = self.unalias(node);
        let object = self.ns.node(node).object.clone();
        match object {
            Object::Value(Value::Unresolved(path, at)) => {
                let found = self.ns.resolve(at, &path).ok_or_else(|| Error::path("a name that names nothing", &path))?;
                Ok(Value::Reference(Reference::Node(found)))
            }
            Object::Value(value) => Ok(value),
            Object::Method(_) | Object::Builtin(_) => {
                let count = match &object {
                    Object::Method(method) => usize::from(method.args),
                    _ => 1, // \_OSI
                };
                let mut given = Vec::new();
                if count > 0 {
                    let c = c.ok_or_else(|| Error::named("a method with arguments read as a value", self.ns.node(node).name))?;
                    for _ in 0..count {
                        given.push(self.arg(c, scope)?);
                    }
                }
                self.invoke(node, given)
            }
            Object::Field(field) => self.read_field(&field, node),
            Object::BufferField(field) => {
                let bytes = super::value::bits_of(&field.buffer.borrow(), field.bit_offset, field.bit_length);
                Ok(if field.bit_length <= usize::from(self.bits) {
                    Value::Integer(Value::buffer(bytes).to_integer(64)?)
                } else {
                    Value::buffer(bytes)
                })
            }
            _ => Ok(Value::Reference(Reference::Node(node))),
        }
    }

    /// A named object's value, a method called with no arguments.
    pub(super) fn node_value_plain(&mut self, node: usize) -> Result<Value> {
        self.node_value(node, None, ROOT)
    }

    /// Calls a method (or one of the interpreter's own) with `given`.
    pub(super) fn invoke(&mut self, node: usize, given: Vec<Value>) -> Result<Value> {
        let node = self.unalias(node);
        let method = match &self.ns.node(node).object {
            Object::Method(method) => method.clone(),
            Object::Builtin(Builtin::Osi) => {
                let asked = given.first().cloned().unwrap_or(Value::Uninitialized);
                let Value::String(name) = asked else {
                    return Err(Error::new("\\_OSI asked about something that is not a string"));
                };
                return Ok(self.boolean(osi(&name)));
            }
            _ => return Err(Error::named("a call of something that is not a method", self.ns.node(node).name)),
        };
        if self.frames.len() > MAX_DEPTH {
            return Err(Error::named("methods that call each other too deep", self.ns.node(node).name));
        }
        self.frames.push(Frame::new(true, given));
        let result = self.block(&mut Cursor::new(method.code, method.start, method.end), node);
        let frame = self.frames.pop().expect("pushed above");
        for created in frame.created.into_iter().rev() {
            self.ns.remove(created);
        }
        match result? {
            Flow::Return(value) => Ok(value),
            Flow::Value(_) => Ok(Value::Uninitialized),
            Flow::Break | Flow::Continue => Err(Error::named("a Break or Continue outside a loop", self.ns.node(node).name)),
        }
    }

    /// A value with any reference followed to what it refers to (at
    /// most 16 deep, as `integer`).
    fn through(&mut self, value: Value) -> Result<Value> {
        let mut value = value;
        for _ in 0..16 {
            match value {
                Value::Reference(r) => value = self.deref(&r)?,
                other => return Ok(other),
            }
        }
        Err(Error::new("a reference to a reference to ... too many"))
    }

    pub(super) fn deref(&mut self, r: &Reference) -> Result<Value> {
        match r {
            Reference::Node(n) => {
                let n = self.unalias(*n);
                match &self.ns.node(n).object {
                    // A reference to a method is the method, not its value.
                    Object::Method(_) | Object::Builtin(_) => Ok(Value::Reference(r.clone())),
                    _ => self.node_value(n, None, ROOT),
                }
            }
            Reference::Element(package, i) => {
                let element = package.borrow().get(*i).cloned().ok_or(Error::new("an index past a package's end"))?;
                match element {
                    Value::Unresolved(path, at) => {
                        let node = self.ns.resolve(at, &path).ok_or_else(|| Error::path("a name that names nothing", &path))?;
                        Ok(Value::Reference(Reference::Node(node)))
                    }
                    other => Ok(other),
                }
            }
            Reference::Byte(buffer, i) => {
                buffer.borrow().get(*i).map(|&b| Value::Integer(u64::from(b))).ok_or(Error::new("an index past a buffer's end"))
            }
        }
    }

    /// Reads a SuperName or a Target.
    fn place(&mut self, c: &mut Cursor, scope: usize) -> Result<Place> {
        let b = c.peek()?;
        match b {
            op::NULL_NAME => {
                c.at += 1;
                Ok(Place::Null)
            }
            op::LOCAL0..=op::LOCAL7 => {
                c.at += 1;
                Ok(Place::Local(usize::from(b - op::LOCAL0)))
            }
            op::ARG0..=op::ARG6 => {
                c.at += 1;
                Ok(Place::Arg(usize::from(b - op::ARG0)))
            }
            op::EXT if c.code.get(c.at + 1) == Some(&op::ext::DEBUG) => {
                c.at += 2;
                Ok(Place::Debug)
            }
            _ if c.at_name() => {
                let at = c.at;
                let path = c.name()?;
                let node = self.ns.resolve(scope, &path).ok_or_else(|| Error::path("a name that names nothing", &path).at(at))?;
                Ok(Place::Node(node))
            }
            _ => {
                // RefOf, DerefOf, Index: a term whose value is a reference.
                let at = c.at;
                match self.arg(c, scope)? {
                    Value::Reference(r) => Ok(Place::Ref(r)),
                    Value::Uninitialized => Err(Error::new("a store into something that is not a place").at(at)),
                    value => Ok(Place::Value(value)),
                }
            }
        }
    }

    fn reference_to(&mut self, place: Place) -> Result<Reference> {
        match place {
            Place::Node(n) => Ok(Reference::Node(n)),
            Place::Ref(r) => Ok(r),
            Place::Value(_) => Err(Error::new("RefOf a value that is not an object")),
            Place::Local(_) | Place::Arg(_) => {
                // An Arg or Local that holds a reference: that reference.
                match self.place_value(&place)? {
                    Value::Reference(r) => Ok(r),
                    _ => Err(Error::new("RefOf a local or an argument: not supported")),
                }
            }
            _ => Err(Error::new("RefOf something that cannot be referred to")),
        }
    }

    fn place_value(&mut self, place: &Place) -> Result<Value> {
        match place {
            Place::Local(i) => Ok(self.frame()?.locals[*i].clone()),
            Place::Arg(i) => Ok(self.frame()?.args[*i].clone()),
            Place::Node(n) => self.node_value(*n, None, ROOT),
            Place::Ref(r) => self.deref(r),
            Place::Value(value) => Ok(value.clone()),
            Place::Null | Place::Debug => Ok(Value::Uninitialized),
        }
    }

    /// Stores into a term's target (the last operand of most operators)
    /// and gives the value back.
    fn result(&mut self, c: &mut Cursor, scope: usize, value: Value) -> Result<Value> {
        let place = self.place(c, scope)?;
        self.store(&place, value.clone())?;
        Ok(value)
    }

    /// ACPI's Store: into a local, replaced; into an argument that holds
    /// a reference, through it; into a named object, converted to its
    /// type (an integer stays an integer, a field is written).
    fn store(&mut self, place: &Place, value: Value) -> Result<()> {
        match place {
            Place::Null => Ok(()),
            Place::Debug => {
                let text = match &value {
                    Value::Integer(n) => alloc::format!("{n:#x}"),
                    Value::String(s) => String::from_utf8_lossy(s).into_owned(),
                    // Not the contents: a package can hold a reference
                    // to itself, and printing it would never end.
                    Value::Buffer(b) => alloc::format!("a buffer of {} bytes", b.borrow().len()),
                    Value::Package(p) => alloc::format!("a package of {} elements", p.borrow().len()),
                    Value::Reference(_) | Value::Unresolved(..) => String::from("a reference"),
                    Value::Uninitialized => String::from("nothing"),
                };
                self.host.debug(&text);
                Ok(())
            }
            Place::Local(i) => {
                self.frame_mut()?.locals[*i] = value.copied();
                Ok(())
            }
            Place::Arg(i) => {
                if let Value::Reference(r) = self.frame()?.args[*i].clone() {
                    return self.store_ref(&r, value);
                }
                self.frame_mut()?.args[*i] = value.copied();
                Ok(())
            }
            Place::Node(n) => self.store_node(*n, value),
            Place::Ref(r) => self.store_ref(r, value),
            Place::Value(_) => Err(Error::new("a store into something that is not a place")),
        }
    }

    fn store_ref(&mut self, r: &Reference, value: Value) -> Result<()> {
        match r {
            Reference::Node(n) => self.store_node(*n, value),
            Reference::Element(package, i) => {
                let value = self.through(value)?;
                if value.nesting(MAX_PACKAGE_NESTING) >= MAX_PACKAGE_NESTING {
                    return Err(Error::new("packages nested more than 16 deep"));
                }
                let value = value.copied();
                let mut elements = package.borrow_mut();
                let slot = elements.get_mut(*i).ok_or(Error::new("an index past a package's end"))?;
                *slot = value;
                Ok(())
            }
            Reference::Byte(buffer, i) => {
                let n = self.integer(&value)?;
                let mut bytes = buffer.borrow_mut();
                let slot = bytes.get_mut(*i).ok_or(Error::new("an index past a buffer's end"))?;
                *slot = n as u8;
                Ok(())
            }
        }
    }

    fn store_node(&mut self, node: usize, value: Value) -> Result<()> {
        let node = self.unalias(node);
        let object = self.ns.node(node).object.clone();
        let value = self.through(value)?;
        let new = match object {
            Object::Value(Value::Integer(_)) => Value::Integer(self.integer(&value)?),
            Object::Value(Value::String(_)) => Value::String(value.to_text(self.bits)?),
            Object::Value(Value::Buffer(buffer)) => {
                // Into the buffer itself, its length kept: a buffer field
                // made over it goes on seeing it.
                let bytes = value.to_bytes(self.bits)?;
                let mut target = buffer.borrow_mut();
                let n = target.len().min(bytes.len());
                target[..n].copy_from_slice(&bytes[..n]);
                target[n..].fill(0);
                return Ok(());
            }
            Object::Value(_) | Object::Scope => value.copied(),
            Object::Field(field) => return self.write_field(&field, &value),
            Object::BufferField(field) => {
                let bytes = match &value {
                    Value::Integer(n) => n.to_le_bytes().to_vec(),
                    other => other.to_bytes(self.bits)?,
                };
                set_bits(&mut field.buffer.borrow_mut(), field.bit_offset, field.bit_length, &bytes);
                return Ok(());
            }
            _ => return Err(Error::named("a store into an object that holds no data", self.ns.node(node).name)),
        };
        self.ns.node_mut(node).object = Object::Value(new);
        Ok(())
    }

    fn concat(&mut self, a: Value, b: Value) -> Result<Value> {
        let a = self.through(a)?;
        let b = self.through(b)?;
        Ok(match &a {
            Value::Integer(_) => {
                let mut bytes = a.to_bytes(self.bits)?;
                let b = self.integer(&b)?;
                bytes.extend_from_slice(&Value::Integer(b).to_bytes(self.bits)?);
                Value::buffer(bytes)
            }
            Value::String(s) => {
                let mut text = s.clone();
                text.extend_from_slice(&b.to_text(self.bits)?);
                Value::String(text)
            }
            Value::Buffer(_) => {
                let mut bytes = a.to_bytes(self.bits)?;
                bytes.extend_from_slice(&b.to_bytes(self.bits)?);
                Value::buffer(bytes)
            }
            _ => return Err(Error::new("Concat of something that is not data")),
        })
    }

    /// LEqual, LGreater, LLess: integers as numbers, strings and buffers
    /// byte by byte (the second converted to the first's type).
    fn compare(&mut self, a: Value, b: Value) -> Result<core::cmp::Ordering> {
        let a = self.through(a)?;
        let b = self.through(b)?;
        Ok(match &a {
            Value::String(s) => s.as_slice().cmp(b.to_text(self.bits)?.as_slice()),
            Value::Buffer(x) => x.borrow().as_slice().cmp(b.to_bytes(self.bits)?.as_slice()),
            _ => {
                let a = self.integer(&a)?;
                a.cmp(&self.integer(&b)?)
            }
        })
    }

    /// Evaluates the object at `node`: a method is called with `args`.
    /// The budget starts afresh - unless this is one evaluation of an
    /// operation's many (`operation`).
    pub fn evaluate_node(&mut self, node: usize, args: Vec<Value>) -> Result<Value> {
        if !self.operation {
            self.steps = 0;
        }
        let node = self.unalias(node);
        match self.ns.node(node).object {
            Object::Method(_) | Object::Builtin(_) => self.invoke(node, args),
            _ => {
                self.frames.push(Frame::new(false, Vec::new()));
                let value = self.node_value(node, None, ROOT);
                self.frames.pop();
                value
            }
        }
    }

    /// Runs `work` - many evaluations - on one budget: a firmware table
    /// that makes each of them slow (a `_PRT` of 1024 entries, each link
    /// spinning) is stopped as one would be, not 1024 times over.
    pub fn operation<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.operation;
        if !outer {
            self.steps = 0;
            self.operation = true;
        }
        let result = work(self);
        self.operation = outer;
        result
    }

    /// Whether the budget is spent: an operation stops asking.
    pub fn spent(&self) -> bool {
        self.steps > self.budget
    }

    /// The `Notify`s since the last call.
    pub fn take_notifications(&mut self) -> Vec<Notification> {
        core::mem::take(&mut self.notifications)
    }
}

/// Where a term that failed at `start` ends, if it says: a term with a
/// PkgLength right after its opcode (a scope, a method, a device, an
/// If), or a Name of a constant.
fn skippable(c: &Cursor, start: usize) -> Option<usize> {
    let code = &c.code;
    let mut probe = Cursor::new(code.clone(), start, c.end);
    let opcode = probe.byte().ok()?;
    let packaged = match opcode {
        op::SCOPE | op::METHOD | op::IF | op::ELSE | op::WHILE => true,
        op::EXT => matches!(
            probe.byte().ok()?,
            op::ext::FIELD | op::ext::INDEX_FIELD | op::ext::BANK_FIELD | op::ext::DEVICE | op::ext::PROCESSOR | op::ext::POWER_RESOURCE | op::ext::THERMAL_ZONE
        ),
        _ => false,
    };
    if !packaged {
        return None;
    }
    probe.package_end().ok()
}

/// `Index`'s reference.
fn index_into(source: Value, index: u64) -> Result<Reference> {
    let i = usize::try_from(index).map_err(|_| Error::new("an index too big"))?;
    match source {
        Value::Package(p) if i < p.borrow().len() => Ok(Reference::Element(p, i)),
        Value::Buffer(b) if i < b.borrow().len() => Ok(Reference::Byte(b, i)),
        // A string's byte: read only, from a copy.
        Value::String(s) if i < s.len() => Ok(Reference::Byte(Rc::new(core::cell::RefCell::new(s)), i)),
        Value::Package(_) | Value::Buffer(_) | Value::String(_) => Err(Error::new("an index past the end")),
        _ => Err(Error::new("Index into something that is not a package, buffer or string")),
    }
}

/// Match's comparisons: true, ==, <=, <, >=, >.
fn matches(how: u8, element: u64, value: u64) -> bool {
    match how {
        0 => true,
        1 => element == value,
        2 => element <= value,
        3 => element < value,
        4 => element >= value,
        5 => element > value,
        _ => false,
    }
}

/// A field list's access type as a width in bytes (0: any).
fn access_width(kind: u8) -> u8 {
    match kind {
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        5 => 1, // buffer access: bytes
        _ => 0,
    }
}

/// `ToInteger` of a string: "0x" then hexadecimal, else decimal.
fn parse_integer(text: &[u8]) -> u64 {
    let text: &[u8] = {
        let start = text.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(text.len());
        &text[start..]
    };
    if let Some(hex) = text.strip_prefix(b"0x").or_else(|| text.strip_prefix(b"0X")) {
        hex.iter().map_while(|&b| (b as char).to_digit(16)).fold(0u64, |n, d| n.wrapping_mul(16).wrapping_add(u64::from(d)))
    } else {
        text.iter().map_while(|&b| (b as char).to_digit(10)).fold(0u64, |n, d| n.wrapping_mul(10).wrapping_add(u64::from(d)))
    }
}

fn from_bcd(mut n: u64) -> u64 {
    let (mut value, mut scale) = (0u64, 1u64);
    while n != 0 {
        value += (n & 0xF) * scale;
        scale *= 10;
        n >>= 4;
    }
    value
}

fn to_bcd(mut n: u64) -> u64 {
    let (mut value, mut shift) = (0u64, 0u32);
    while n != 0 && shift < 64 {
        value |= (n % 10) << shift;
        n /= 10;
        shift += 4;
    }
    value
}

/// Two resource templates as one: the first's end tag dropped, one end
/// tag after the second (checksum 0: "none").
pub(super) fn concat_resources(a: &[u8], b: &[u8]) -> Vec<u8> {
    let strip = |bytes: &[u8]| -> Vec<u8> {
        match bytes.len().checked_sub(2) {
            Some(n) if bytes[n] == 0x79 => bytes[..n].to_vec(),
            _ => bytes.to_vec(),
        }
    };
    let mut joined = strip(a);
    joined.extend_from_slice(&strip(b));
    joined.extend_from_slice(&[0x79, 0x00]);
    joined
}

/// The interfaces `\_OSI` says yes to: Windows' versions, and the
/// features Linux also claims.
fn osi(name: &[u8]) -> bool {
    const YES: &[&[u8]] = &[
        b"Windows 2000",
        b"Windows 2001",
        b"Windows 2001 SP1",
        b"Windows 2001.1",
        b"Windows 2001 SP2",
        b"Windows 2001.1 SP1",
        b"Windows 2006",
        b"Windows 2006.1",
        b"Windows 2006 SP1",
        b"Windows 2006 SP2",
        b"Windows 2009",
        b"Windows 2012",
        b"Windows 2013",
        b"Windows 2015",
        b"Windows 2016",
        b"Windows 2017",
        b"Windows 2017.2",
        b"Windows 2018",
        b"Windows 2018.2",
        b"Windows 2019",
        b"Windows 2020",
        b"Windows 2021",
        b"Windows 2022",
        b"Module Device",
        b"Processor Device",
        b"3.0 Thermal Model",
        b"3.0 _SCP Extensions",
        b"Processor Aggregator Device",
        b"Extended Address Space Descriptor",
    ];
    YES.contains(&name)
}
