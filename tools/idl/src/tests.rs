use super::*;

const AUDIT: &str = "\
# The audit log.
protocol audit 1

# A record.
request Record 2
    text: text

request Read 3
    from: u64
    handle answer

reply Answer
    status: u8
    count: u16
    name: text8
    data: bytes
";

#[test]
fn a_protocol_is_read() {
    let p = parse(AUDIT).unwrap();
    assert_eq!((p.name.as_str(), p.version, p.doc.as_str()), ("audit", 1, "The audit log."));
    // Version first, always.
    assert_eq!(p.messages[0].name, "Version");
    assert_eq!(p.messages[1].op, Some(2));
    assert_eq!(p.messages[1].doc, "A record.");
    assert_eq!(p.messages[2].handles, vec!["answer"]);
    assert_eq!(p.messages[3].op, None);
    assert_eq!(p.messages[3].signature(), "Answer reply status:u8 count:u16 name:text8 data:bytes");
    assert_eq!(p.messages[2].signature(), "Read 3 from:u64 &answer");
}

#[test]
fn what_is_wrong_is_said_with_its_line() {
    for (text, line, what) in [
        ("request A 1", 1, "protocol NAME VERSION first"),
        ("reply A", 1, "protocol NAME VERSION first"),
        ("protocol a 1\nprotocol b 1", 2, "protocol NAME VERSION, once, first"),
        ("protocol a x", 1, "a version is a number"),
        ("protocol a 1\nrequest A 0", 2, "0 is every protocol's Version"),
        ("protocol a 1\nrequest A 300", 2, "a request's byte is 1 to 255"),
        ("protocol a 1\nrequest A 1\nrequest B 1", 3, "a second request of that byte or name"),
        ("protocol a 1\nreply Version", 2, "a second message of that name"),
        ("protocol a 1\n    x: u8", 2, "a field outside a message"),
        ("protocol a 1\nrequest A 1\n    x: float", 3, "no such type"),
        ("protocol a 1\nrequest A 1\n    x: u8\n    x: u8", 4, "a second field of that name"),
        ("protocol a 1\nrequest A 1\n    handle h\n    x: u8", 4, "fields come before handles"),
        ("protocol a 1\nrequest A 1\n    t: text\n    x: u8", 4, "nothing may follow a field that takes the rest"),
        ("protocol a 1\nrequest A 1\n    what", 3, "NAME: TYPE [secret], or handle NAME"),
        ("protocol a 1\nrequest A 1\n    x: bytes hidden", 3, "NAME: TYPE [secret], or handle NAME"),
        ("protocol a 1\nsomething", 2, "protocol, request or reply"),
        ("# nothing", 0, "no protocol line"),
        ("protocol a 1\nreserved 127\nrequest A 127", 3, "that byte is reserved"),
        ("protocol a 1\nrequest A 127\nreserved 127", 3, "a request has that byte"),
        ("protocol a 1\nreserved 9\nreserved 9", 3, "reserved twice"),
        ("protocol a 1\nreserved 0", 2, "a reserved byte is 1 to 255"),
        ("reserved 5", 1, "protocol NAME VERSION first"),
    ] {
        assert_eq!(parse(text).unwrap_err(), Error { line, what: String::from(what) }, "{text}");
    }
}

#[test]
fn it_is_written_out_as_rust_c_and_a_page() {
    let p = parse(AUDIT).unwrap();
    let rust = rust(&p);
    assert!(rust.contains("pub const VERSION: u16 = 1;"));
    assert!(rust.contains("pub const OP_RECORD: u8 = 2;"));
    assert!(rust.contains("pub struct Record<'a> {\n    pub text: &'a str,\n}"));
    assert!(rust.contains("pub struct Read {\n    pub from: u64,\n}"));
    assert!(rust.contains("put_text8(out, &mut at, self.name)?;"));
    assert!(rust.contains("pub enum Request<'a> {"));
    assert!(rust.contains("Record::OP => Record::decode(message).map(Request::Record),"));
    let c = c(&p);
    assert!(c.contains("#define AUDIT_VERSION 1"));
    assert!(c.contains("#define AUDIT_OP_RECORD 2"));
    assert!(c.contains("static inline size_t audit_read_encode(unsigned char *out, size_t room, uint64_t from)"));
    assert!(c.contains("const void *name, size_t name_length"));
    let page = page(&p);
    assert!(page.contains("## Read (request 3)"));
    assert!(page.contains("| 1 | from | u64 |"));
    assert!(page.contains("| 3 | name | text8 |"));
    assert!(page.contains("| after | data | bytes |"));
    assert!(page.contains("Handles, in order: answer."));
}

#[test]
fn a_released_layout_changed_without_a_new_version_is_refused() {
    let p = parse(AUDIT).unwrap();
    let lock = signatures(&p).join("\n");
    assert!(breaks(&p, &lock).is_empty());
    let changed = parse(&AUDIT.replace("from: u64", "from: u32")).unwrap();
    let broken = breaks(&changed, &lock);
    assert_eq!(broken.len(), 1);
    assert!(broken[0].contains("audit Read"), "{broken:?}");
    // A new version may change it.
    let newer = parse(&AUDIT.replace("from: u64", "from: u32").replace("protocol audit 1", "protocol audit 2")).unwrap();
    assert!(breaks(&newer, &lock).is_empty());
    // Another protocol's lines are not this one's.
    assert!(breaks(&p, "other 1 Read 3 x:u8").is_empty());
    assert_eq!(Type::I64.word(), "i64");
    assert_eq!(Type::Bytes8.size(), None);
}

#[test]
fn names_the_written_out_code_uses_are_refused() {
    for name in ["message", "at", "out", "room", "type", "int", "fn", "self"] {
        let text = format!("# A.\nprotocol p 1\n# B.\nrequest R 1\n    {name}: u8\n");
        assert!(parse(&text).is_err(), "{name}");
    }
    for (first, second) in [("data: bytes8", "data_length: u8"), ("data_length: u8", "data: bytes")] {
        let text = format!("# A.\nprotocol p 1\n# B.\nrequest R 1\n    {first}\n    {second}\n");
        assert!(parse(&text).is_err(), "{first}, {second}");
    }
    // A fixed-size field's C parameter has no length: that name is free.
    assert!(parse("# A.\nprotocol p 1\n# B.\nrequest R 1\n    size: u8\n    size_length: u8\n").is_ok());
    assert!(parse("# A.\nprotocol p 1\n# B.\nrequest R 1\n    data: bytes\n").is_ok());
}

#[test]
fn a_secret_field_is_never_formatted() {
    // k218-wifi-2: wlan's passphrases. The same layout (signature), and
    // a Debug of the message's own that shows the length alone.
    let text = "# A.\nprotocol p 1\n# B.\nrequest Join 1\n    ssid: bytes8\n    passphrase: bytes secret\n    handle answer\n";
    let p = parse(text).unwrap();
    assert!(p.messages[1].fields[1].secret && !p.messages[1].fields[0].secret);
    assert_eq!(p.messages[1].signature(), "Join 1 ssid:bytes8 passphrase:bytes &answer");
    let written = rust(&p);
    assert!(written.contains("#[derive(Clone, Copy, PartialEq, Eq)]\npub struct Join<'a> {"), "{written}");
    assert!(written.contains("impl<'a> core::fmt::Debug for Join<'a> {"));
    assert!(written.contains(".field(\"passphrase\", &format_args!(\"<{} bytes, not shown>\", self.passphrase.len()))"));
    assert!(written.contains(".field(\"ssid\", &self.ssid)"));
    assert!(page(&p).contains("| passphrase | bytes (secret: never formatted) |"));
    // Without `secret`, as before.
    let plain = rust(&parse(&text.replace(" secret", "")).unwrap());
    assert!(plain.contains("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct Join<'a> {") && !plain.contains("not shown"));
}

/// A byte a protocol keeps for something that is no request (unix-named-2:
/// files' 127, whose HERE form is a listener's connection message): no
/// request may take it, and the Rust says it - and every request's byte -
/// for a test that nothing else the protocol's peers send is a request.
#[test]
fn a_reserved_byte_is_no_requests_and_is_written_out() {
    let p = parse("# A test.\nprotocol t 1\n# Kept for the connection.\nreserved 127\nrequest A 1\nrequest B 9\n").unwrap();
    assert_eq!(p.reserved, vec![127]);
    let written = rust(&p);
    assert!(written.contains("pub const RESERVED: &[u8] = &[127];"), "{written}");
    assert!(written.contains("pub const OPS: &[u8] = &[0, 1, 9];"), "{written}");
    assert!(page(&p).contains("127"), "the page says it");
    // A protocol that reserves nothing is written out as before.
    let plain = rust(&parse("protocol t 1\nrequest A 1\n").unwrap());
    assert!(!plain.contains("RESERVED") && !plain.contains("OPS"));
}
