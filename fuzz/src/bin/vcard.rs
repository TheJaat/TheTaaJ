//! vCards (vcard/, contacts-1): a file to import is anyone's - any
//! bytes. The reader may refuse cards; it may not panic. And what it
//! reads, written and read again, is the same contact, written as lines
//! of at most 75 octets with no control character but a tab.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    check(data);
});

fn check(data: &[u8]) {
    let Ok(parsed) = vcard::parse(data, vcard::IMPORT_MAX) else { return };
    for contact in &parsed.contacts {
        let written = vcard::write(contact);
        for line in written.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(line.len() <= 75, "a line longer than 75 octets");
            assert!(!line.chars().any(|c| c.is_control() && c != '\t'), "a control character written");
        }
        let again = vcard::parse(written.as_bytes(), vcard::IMPORT_MAX).expect("what was written is read");
        assert_eq!(again.refused, 0, "what was written is refused");
        assert_eq!(again.contacts.len(), 1, "one card written, not one read");
        assert_eq!(&again.contacts[0], contact, "the round trip changed the contact");
    }
}
