//! TheTaaJ's interface description language (K151).
//!
//! A protocol is described in `idl/NAME.idl`, and this writes it out as
//! Rust (`no_std`, the `protocols` crate), as C (a header), and as a
//! page (K155). A small language, for what TheTaaJ's protocols are:
//! messages of a first byte that says what they are, then fields one
//! after another, little-endian, and handles beside them.
//!
//! ```text
//! # The audit log (K113).
//! protocol audit 1
//!
//! request Record 2       # its first byte
//!     text: text         # the rest of the message, UTF-8
//!
//! request Read 3
//!     from: u64
//!     handle answer      # a handle, in order
//!
//! reply Answer           # no first byte of its own
//!     status: u8
//!     text: text
//! ```
//!
//! Field types: `u8` `u16` `u32` `u64` `i64`; `text8` and `bytes8`, a
//! length in a byte and that many bytes; `text16`, a length in two bytes
//! (little-endian) and that many (J118: a path of up to 4095); `text` and `bytes`, the rest of
//! the message - the last field only; `words`, the rest too, as texts
//! each ending in a zero byte (as abi::arguments lays out a command line). Every protocol also has request 0,
//! `Version` (K153): a client's version, answered with the service's.
//!
//! A field may end with `secret` (k218-wifi-2): a passphrase, a key.
//! Its message's `Debug` then shows it as `<N bytes, not shown>`, so
//! that no `{:?}` of a request - a log line, a panic's message - prints
//! it. Not part of the layout: the signature is the same.
//!
//! `reserved BYTE` keeps a first byte from every request (unix-named-2):
//! for a message the protocol has that is no request. The Rust then
//! says `RESERVED` and `OPS`, every request's byte, beside them.
//!
//! `signature` is a message's layout in one line, for the ABI check
//! (K154): what was released is kept in `idl/abi.lock`, and a layout
//! that changes without the protocol's version changing is refused.

use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    U8,
    U16,
    U32,
    U64,
    I64,
    Text8,
    Bytes8,
    Text16,
    Text,
    Bytes,
    /// Texts, each ending in a zero byte, to the end (abi::arguments).
    Words,
}

impl Type {
    fn parse(word: &str) -> Option<Type> {
        Some(match word {
            "u8" => Type::U8,
            "u16" => Type::U16,
            "u32" => Type::U32,
            "u64" => Type::U64,
            "i64" => Type::I64,
            "text8" => Type::Text8,
            "bytes8" => Type::Bytes8,
            "text16" => Type::Text16,
            "text" => Type::Text,
            "bytes" => Type::Bytes,
            "words" => Type::Words,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Type::U8 => "u8",
            Type::U16 => "u16",
            Type::U32 => "u32",
            Type::U64 => "u64",
            Type::I64 => "i64",
            Type::Text8 => "text8",
            Type::Bytes8 => "bytes8",
            Type::Text16 => "text16",
            Type::Text => "text",
            Type::Bytes => "bytes",
            Type::Words => "words",
        }
    }

    /// Its size, if fixed.
    pub fn size(self) -> Option<usize> {
        match self {
            Type::U8 => Some(1),
            Type::U16 => Some(2),
            Type::U32 => Some(4),
            Type::U64 | Type::I64 => Some(8),
            _ => None,
        }
    }

    /// Whether it takes the rest of the message.
    pub fn rest(self) -> bool {
        matches!(self, Type::Text | Type::Bytes | Type::Words)
    }

    fn rust(self) -> &'static str {
        match self {
            Type::U8 => "u8",
            Type::U16 => "u16",
            Type::U32 => "u32",
            Type::U64 => "u64",
            Type::I64 => "i64",
            Type::Text8 | Type::Text16 | Type::Text => "&'a str",
            Type::Bytes8 | Type::Bytes | Type::Words => "&'a [u8]",
        }
    }

    fn borrows(self) -> bool {
        self.size().is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    /// Never formatted (`secret`): a passphrase, a key.
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub name: String,
    /// Its first byte; None for a reply.
    pub op: Option<u8>,
    pub fields: Vec<Field>,
    pub handles: Vec<String>,
    /// What the file says of it: the comment lines just before it.
    pub doc: String,
}

impl Message {
    /// Its layout in one line (K154).
    pub fn signature(&self) -> String {
        let mut line = match self.op {
            Some(op) => format!("{} {op}", self.name),
            None => format!("{} reply", self.name),
        };
        for field in &self.fields {
            let _ = write!(line, " {}:{}", field.name, field.ty.word());
        }
        for handle in &self.handles {
            let _ = write!(line, " &{handle}");
        }
        line
    }

    fn borrows(&self) -> bool {
        self.fields.iter().any(|field| field.ty.borrows())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protocol {
    pub name: String,
    pub version: u16,
    pub doc: String,
    pub messages: Vec<Message>,
    /// First bytes no request may have (`reserved BYTE`): kept for a
    /// message of the protocol's that is no request (unix-named-2).
    pub reserved: Vec<u8>,
    /// What the protocol says of them (the comment before the first).
    pub reserved_doc: String,
}

/// What is wrong, and on which line (from 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub what: String,
}

fn ident(word: &str) -> bool {
    word.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A field's name the written-out code cannot take: its own locals and
/// parameters (Rust's `message` and `at`, C's `out`, `room` and `at`), or
/// a keyword of either language. A field named `message` once shadowed
/// `decode`'s input, so that every Sign request of `keyring` read as none
/// (K182) - Rust compiled it, and said nothing.
fn reserved(name: &str) -> bool {
    const OURS: &[&str] = &["message", "at", "out", "room", "self", "Self"];
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop",
        "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "abstract",
        "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try", "gen", "auto", "case", "char", "default",
        "double", "float", "goto", "int", "long", "register", "short", "signed", "sizeof", "switch", "typedef", "union", "unsigned", "void", "volatile",
        "inline", "restrict", "bool", "alignas", "alignof", "nullptr", "static_assert", "thread_local",
    ];
    OURS.contains(&name) || KEYWORDS.contains(&name)
}

/// The version request every protocol has (K153).
fn version_message() -> Message {
    Message {
        name: String::from("Version"),
        op: Some(0),
        fields: vec![Field { name: String::from("version"), ty: Type::U16, secret: false }],
        handles: vec![String::from("answer")],
        doc: String::from("The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older."),
    }
}

/// Reads a protocol's file.
pub fn parse(text: &str) -> Result<Protocol, Error> {
    let mut protocol: Option<Protocol> = None;
    let mut doc = String::new();
    for (n, raw) in text.lines().enumerate() {
        let line = n + 1;
        let fail = |what: &str| Error { line, what: String::from(what) };
        let indented = raw.starts_with(' ') || raw.starts_with('\t');
        let (code, comment) = match raw.split_once('#') {
            Some((code, comment)) => (code, Some(comment.trim())),
            None => (raw, None),
        };
        let words: Vec<&str> = code.split_whitespace().collect();
        if words.is_empty() {
            match comment {
                Some(comment) if !indented => {
                    if !doc.is_empty() {
                        doc.push(' ');
                    }
                    doc.push_str(comment);
                }
                _ if comment.is_none() => doc.clear(),
                _ => {}
            }
            continue;
        }
        let taken = core::mem::take(&mut doc);
        if indented {
            // (The first message is Version, every protocol's: not one a
            // field may be added to.)
            let Some(message) = protocol.as_mut().filter(|p| p.messages.len() > 1).and_then(|p| p.messages.last_mut()) else { return Err(fail("a field outside a message")) };
            match words[..] {
                // (Handles are not in the bytes: they may follow anything.)
                ["handle", name] if ident(name) => message.handles.push(String::from(name)),
                [name, ty] | [name, ty, "secret"] if name.ends_with(':') && ident(name.trim_end_matches(':')) => {
                    let secret = words.len() == 3;
                    if message.fields.last().is_some_and(|f| f.ty.rest()) {
                        return Err(fail("nothing may follow a field that takes the rest"));
                    }
                    let name = name.trim_end_matches(':');
                    if reserved(name) {
                        return Err(fail("a name the written-out code uses itself (message, at, out, room) or a keyword"));
                    }
                    let ty = Type::parse(ty).ok_or_else(|| fail("no such type"))?;
                    // C passes a field of no fixed size as NAME and
                    // NAME_length: no other field may be called that.
                    let lengths = |f: &Field| f.ty.size().is_none() && format!("{}_length", f.name) == name;
                    let its_length = ty.size().is_none() && message.fields.iter().any(|f| f.name == format!("{name}_length"));
                    if message.fields.iter().any(lengths) || its_length {
                        return Err(fail("a name C gives another field's length"));
                    }
                    if message.fields.iter().any(|f| f.name == name) {
                        return Err(fail("a second field of that name"));
                    }
                    if !message.handles.is_empty() {
                        return Err(fail("fields come before handles"));
                    }
                    message.fields.push(Field { name: String::from(name), ty, secret });
                }
                _ => return Err(fail("NAME: TYPE [secret], or handle NAME")),
            }
            continue;
        }
        match words[..] {
            ["protocol", name, version] if protocol.is_none() && ident(name) => {
                let version = version.parse().map_err(|_| fail("a version is a number"))?;
                protocol = Some(Protocol { name: String::from(name), version, doc: taken, messages: vec![version_message()], reserved: Vec::new(), reserved_doc: String::new() });
            }
            ["protocol", ..] => return Err(fail("protocol NAME VERSION, once, first")),
            ["request", name, op] if ident(name) => {
                let protocol = protocol.as_mut().ok_or_else(|| fail("protocol NAME VERSION first"))?;
                let op: u8 = op.parse().map_err(|_| fail("a request's byte is 1 to 255"))?;
                if op == 0 {
                    return Err(fail("0 is every protocol's Version"));
                }
                if protocol.messages.iter().any(|m| m.op == Some(op) || m.name == name) {
                    return Err(fail("a second request of that byte or name"));
                }
                if protocol.reserved.contains(&op) {
                    return Err(fail("that byte is reserved"));
                }
                protocol.messages.push(Message { name: String::from(name), op: Some(op), fields: Vec::new(), handles: Vec::new(), doc: taken });
            }
            ["reserved", op] => {
                let protocol = protocol.as_mut().ok_or_else(|| fail("protocol NAME VERSION first"))?;
                let op: u8 = op.parse().ok().filter(|&op| op != 0).ok_or_else(|| fail("a reserved byte is 1 to 255"))?;
                if protocol.messages.iter().any(|m| m.op == Some(op)) {
                    return Err(fail("a request has that byte"));
                }
                if protocol.reserved.contains(&op) {
                    return Err(fail("reserved twice"));
                }
                if protocol.reserved_doc.is_empty() {
                    protocol.reserved_doc = taken;
                }
                protocol.reserved.push(op);
            }
            ["reply", name] if ident(name) => {
                let protocol = protocol.as_mut().ok_or_else(|| fail("protocol NAME VERSION first"))?;
                if protocol.messages.iter().any(|m| m.name == name) {
                    return Err(fail("a second message of that name"));
                }
                protocol.messages.push(Message { name: String::from(name), op: None, fields: Vec::new(), handles: Vec::new(), doc: taken });
            }
            _ => return Err(fail("protocol, request or reply")),
        }
    }
    protocol.ok_or(Error { line: 0, what: String::from("no protocol line") })
}

fn upper(name: &str) -> String {
    let mut out = String::new();
    for (n, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && n > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn snake(name: &str) -> String {
    upper(name).to_ascii_lowercase()
}

/// The protocol in Rust: a module of the `protocols` crate.
pub fn rust(protocol: &Protocol) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "//! The `{}` protocol, version {}. {}", protocol.name, protocol.version, protocol.doc);
    let _ = writeln!(out, "//!\n//! Written by tools/idl from idl/{}.idl: change that, not this.\n", protocol.name);
    let _ = writeln!(out, "use crate::wire::*;\n");
    let _ = writeln!(out, "pub const NAME: &str = {:?};", protocol.name);
    let _ = writeln!(out, "pub const VERSION: u16 = {};\n", protocol.version);
    for message in protocol.messages.iter().filter(|m| m.op.is_some()) {
        let _ = writeln!(out, "pub const OP_{}: u8 = {};", upper(&message.name), message.op.unwrap_or(0));
    }
    // A protocol that keeps bytes for what is no request: those, and
    // every request's, for a test that the two never meet.
    if !protocol.reserved.is_empty() {
        let list = |bytes: Vec<u8>| bytes.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        let _ = writeln!(out, "\n/// No request's first byte. {}", protocol.reserved_doc);
        let _ = writeln!(out, "pub const RESERVED: &[u8] = &[{}];", list(protocol.reserved.clone()));
        let _ = writeln!(out, "/// Every request's first byte.");
        let _ = writeln!(out, "pub const OPS: &[u8] = &[{}];", list(protocol.messages.iter().filter_map(|m| m.op).collect()));
    }
    for message in &protocol.messages {
        let life = if message.borrows() { "<'a>" } else { "" };
        let _ = writeln!(out);
        if !message.doc.is_empty() {
            let _ = writeln!(out, "/// {}", message.doc);
        }
        if !message.handles.is_empty() {
            let _ = writeln!(out, "///\n/// Its handles, in order: {}.", message.handles.join(", "));
        }
        // A message with a secret field formats it as its length only.
        let secret = message.fields.iter().any(|field| field.secret);
        if secret {
            let _ = writeln!(out, "#[derive(Clone, Copy, PartialEq, Eq)]");
        } else {
            let _ = writeln!(out, "#[derive(Debug, Clone, Copy, PartialEq, Eq)]");
        }
        if message.fields.is_empty() {
            let _ = writeln!(out, "pub struct {};", message.name);
        } else {
            let _ = writeln!(out, "pub struct {}{life} {{", message.name);
            for field in &message.fields {
                let _ = writeln!(out, "    pub {}: {},", field.name, field.ty.rust());
            }
            let _ = writeln!(out, "}}");
        }
        if secret {
            let _ = writeln!(out, "\n/// Its secret fields shown as their length alone: never formatted.\nimpl{life} core::fmt::Debug for {}{life} {{", message.name);
            let _ = writeln!(out, "    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {{");
            let _ = writeln!(out, "        f.debug_struct({:?})", message.name);
            for field in &message.fields {
                if field.secret {
                    let _ = writeln!(out, "            .field({:?}, &format_args!(\"<{{}} bytes, not shown>\", self.{}.len()))", field.name, field.name);
                } else {
                    let _ = writeln!(out, "            .field({:?}, &self.{})", field.name, field.name);
                }
            }
            let _ = writeln!(out, "            .finish()\n    }}\n}}");
        }
        let _ = writeln!(out, "\nimpl{life} {}{life} {{", message.name);
        if let Some(op) = message.op {
            let _ = writeln!(out, "    pub const OP: u8 = {op};");
        }
        let _ = writeln!(out, "    pub const HANDLES: usize = {};\n", message.handles.len());
        let _ = writeln!(out, "    /// Written into `out`: its length, or None if it does not fit.");
        let _ = writeln!(out, "    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {{");
        let _ = writeln!(out, "        let mut at = 0;");
        if message.op.is_some() {
            let _ = writeln!(out, "        put_u8(out, &mut at, Self::OP)?;");
        }
        for field in &message.fields {
            let _ = writeln!(out, "        put_{}(out, &mut at, self.{})?;", field.ty.word(), field.name);
        }
        let _ = writeln!(out, "        Some(at)\n    }}\n");
        let _ = writeln!(out, "    /// Read from `message`: None if it is not one.");
        let input = if message.borrows() { "message: &'a [u8]" } else { "message: &[u8]" };
        let _ = writeln!(out, "    pub fn decode({input}) -> Option<Self> {{");
        let _ = writeln!(out, "        let mut at = 0;");
        if message.op.is_some() {
            let _ = writeln!(out, "        if get_u8(message, &mut at)? != Self::OP {{\n            return None;\n        }}");
        }
        for field in &message.fields {
            let _ = writeln!(out, "        let {} = get_{}(message, &mut at)?;", field.name, field.ty.word());
        }
        let names: Vec<&str> = message.fields.iter().map(|f| f.name.as_str()).collect();
        let built = if message.fields.is_empty() { message.name.clone() } else { format!("{} {{ {} }}", message.name, names.join(", ")) };
        let _ = writeln!(out, "        (at == message.len()).then_some({built})\n    }}\n}}");
    }
    // Every request, by its first byte.
    let any_borrows = protocol.messages.iter().any(|m| m.op.is_some() && m.borrows());
    let life = if any_borrows { "<'a>" } else { "" };
    let _ = writeln!(out, "\n/// Any request of the protocol.\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Request{life} {{");
    for message in protocol.messages.iter().filter(|m| m.op.is_some()) {
        let inner = if message.borrows() { "<'a>" } else { "" };
        let _ = writeln!(out, "    {}({}{inner}),", message.name, message.name);
    }
    let _ = writeln!(out, "}}\n\nimpl{life} Request{life} {{");
    let input = if any_borrows { "message: &'a [u8]" } else { "message: &[u8]" };
    let _ = writeln!(out, "    /// Read from `message`, by its first byte: None if it is no request of this protocol.");
    let _ = writeln!(out, "    pub fn decode({input}) -> Option<Self> {{\n        match *message.first()? {{");
    for message in protocol.messages.iter().filter(|m| m.op.is_some()) {
        let _ = writeln!(out, "            {}::OP => {}::decode(message).map(Request::{}),", message.name, message.name, message.name);
    }
    let _ = writeln!(out, "            _ => None,\n        }}\n    }}\n}}");
    // Every message, out and back (K151): what is written decodes to
    // what was encoded, and a request is found by its first byte.
    let std = if protocol.messages.iter().any(|m| m.fields.iter().any(|f| f.secret)) { "    extern crate std;\n" } else { "" };
    let _ = writeln!(out, "\n#[cfg(test)]\nmod written_tests {{\n{std}    use super::*;\n\n    #[test]\n    fn every_message_goes_out_and_comes_back() {{\n        let mut out = [0u8; 512];");
    for message in &protocol.messages {
        let value = if message.fields.is_empty() {
            message.name.clone()
        } else {
            let fields: Vec<String> = message.fields.iter().map(|f| format!("{}: {}", f.name, sample(f.ty))).collect();
            format!("{} {{ {} }}", message.name, fields.join(", "))
        };
        let _ = writeln!(out, "        let sent = {value};\n        let n = sent.encode(&mut out).unwrap();\n        assert_eq!({}::decode(&out[..n]), Some(sent));", message.name);
        // A secret field's sample is never in what is formatted.
        for field in message.fields.iter().filter(|f| f.secret) {
            let _ = writeln!(out, "        let shown = std::format!(\"{{sent:?}}\");\n        assert!(shown.contains(\"not shown\") && !shown.contains(&std::format!(\"{}: {{:?}}\", {})), \"{{shown}}\");", field.name, sample(field.ty));
        }
        if message.op.is_some() {
            let _ = writeln!(out, "        assert_eq!(Request::decode(&out[..n]), Some(Request::{}(sent)));", message.name);
        }
        // A byte too many is no such message - unless the last field takes
        // the rest, which it then is part of.
        if !message.fields.last().is_some_and(|f| f.ty.rest()) {
            let _ = writeln!(out, "        assert_eq!({}::decode(&out[..n + 1]), None);", message.name);
        }
    }
    let _ = writeln!(out, "    }}\n}}");
    out
}

/// A value of `ty` for the written-out tests.
fn sample(ty: Type) -> &'static str {
    match ty {
        Type::U8 => "7",
        Type::U16 => "0x1234",
        Type::U32 => "0x1234_5678",
        Type::U64 => "0x1234_5678_9abc_def0",
        Type::I64 => "-3",
        Type::Text8 | Type::Text16 | Type::Text => "\"x\"",
        Type::Bytes8 | Type::Bytes => "b\"x\"",
        Type::Words => "b\"x\\0\"",
    }
}

/// The protocol in C: a header.
pub fn c(protocol: &Protocol) -> String {
    let guard = format!("TAAJ_PROTOCOL_{}_H", upper(&protocol.name));
    let prefix = protocol.name.to_ascii_lowercase();
    let mut out = String::new();
    let _ = writeln!(out, "/* The `{}` protocol, version {}. {}", protocol.name, protocol.version, protocol.doc);
    let _ = writeln!(out, " * Written by tools/idl from idl/{}.idl: change that, not this. */", protocol.name);
    let _ = writeln!(out, "#ifndef {guard}\n#define {guard}\n\n#include <taaj/wire.h>\n");
    let _ = writeln!(out, "#define {}_VERSION {}", upper(&protocol.name), protocol.version);
    for message in protocol.messages.iter().filter(|m| m.op.is_some()) {
        let _ = writeln!(out, "#define {}_OP_{} {}", upper(&protocol.name), upper(&message.name), message.op.unwrap_or(0));
    }
    for message in &protocol.messages {
        let base = format!("{prefix}_{}", snake(&message.name));
        let mut params = String::from("unsigned char *out, size_t room");
        for field in &message.fields {
            match field.ty.size() {
                Some(_) => {
                    let _ = write!(params, ", {} {}", c_type(field.ty), field.name);
                }
                None => {
                    let _ = write!(params, ", const void *{0}, size_t {0}_length", field.name);
                }
            }
        }
        let _ = writeln!(out, "\n/* {} Handles: {}. Its length, or 0 if it does not fit. */", message.doc, if message.handles.is_empty() { String::from("none") } else { message.handles.join(", ") });
        let _ = writeln!(out, "static inline size_t {base}_encode({params})\n{{\n    size_t at = 0;");
        if let Some(op) = message.op {
            let _ = writeln!(out, "    if (!taaj_put_u8(out, room, &at, {op}))\n        return 0;");
        }
        for field in &message.fields {
            let call = match field.ty.size() {
                Some(_) => format!("taaj_put_{}(out, room, &at, {})", field.ty.word(), field.name),
                None => format!("taaj_put_{}(out, room, &at, {1}, {1}_length)", field.ty.word(), field.name),
            };
            let _ = writeln!(out, "    if (!{call})\n        return 0;");
        }
        let _ = writeln!(out, "    return at;\n}}");
    }
    let _ = writeln!(out, "\n#endif");
    out
}

fn c_type(ty: Type) -> &'static str {
    match ty {
        Type::U8 => "uint8_t",
        Type::U16 => "uint16_t",
        Type::U32 => "uint32_t",
        Type::U64 => "uint64_t",
        Type::I64 => "int64_t",
        _ => "const void *",
    }
}

/// The protocol as a page (K155): what each message is, byte by byte.
pub fn page(protocol: &Protocol) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# The `{}` protocol\n", protocol.name);
    let _ = writeln!(out, "*Version {}. Written by `tools/idl` from `idl/{}.idl`.*\n", protocol.version, protocol.name);
    if !protocol.doc.is_empty() {
        let _ = writeln!(out, "{}\n", protocol.doc);
    }
    let _ = writeln!(out, "Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.\n");
    if !protocol.reserved.is_empty() {
        let bytes = protocol.reserved.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        let _ = writeln!(out, "Reserved, no request's first byte: {bytes}. {}\n", protocol.reserved_doc);
    }
    for message in &protocol.messages {
        match message.op {
            Some(op) => {
                let _ = writeln!(out, "## {} (request {op})\n", message.name);
            }
            None => {
                let _ = writeln!(out, "## {} (a reply)\n", message.name);
            }
        }
        if !message.doc.is_empty() {
            let _ = writeln!(out, "{}\n", message.doc);
        }
        let _ = writeln!(out, "| Byte | Field | Type |\n|---|---|---|");
        let mut at = Some(0usize);
        let mut row = |name: &str, ty: &str, size: Option<usize>, at: &mut Option<usize>| {
            let place = at.map_or(String::from("after"), |n| n.to_string());
            let _ = writeln!(out, "| {place} | {name} | {ty} |");
            *at = at.zip(size).map(|(n, s)| n + s);
        };
        if let Some(op) = message.op {
            row("(what it is)", &format!("u8 = {op}"), Some(1), &mut at);
        }
        for field in &message.fields {
            let ty = if field.secret { format!("{} (secret: never formatted)", field.ty.word()) } else { String::from(field.ty.word()) };
            row(&field.name, &ty, field.ty.size(), &mut at);
        }
        if !message.handles.is_empty() {
            let _ = writeln!(out, "\nHandles, in order: {}.", message.handles.join(", "));
        }
        let _ = writeln!(out);
    }
    out
}

/// Every message's layout (K154): `PROTOCOL VERSION MESSAGE...`, a line
/// each, for `idl/abi.lock`.
pub fn signatures(protocol: &Protocol) -> Vec<String> {
    protocol.messages.iter().map(|m| format!("{} {} {}", protocol.name, protocol.version, m.signature())).collect()
}

/// What `lock` (the released layouts) says against `protocol`: each
/// message whose layout changed while the version stayed. Empty if none.
pub fn breaks(protocol: &Protocol, lock: &str) -> Vec<String> {
    let mut broken = Vec::new();
    let released: Vec<&str> = lock.lines().filter(|l| l.split(' ').next() == Some(protocol.name.as_str())).collect();
    for line in signatures(protocol) {
        let mut words = line.splitn(4, ' ');
        let (name, version, message) = (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
        let before = released.iter().find(|l| {
            let mut w = l.splitn(4, ' ');
            w.next() == Some(name) && w.next() == Some(version) && w.next() == Some(message)
        });
        if let Some(before) = before {
            if **before != line {
                broken.push(format!("{name} {message}: was `{before}`, now `{line}`, and the version is still {version}"));
            }
        }
    }
    broken
}

#[cfg(test)]
mod tests;
