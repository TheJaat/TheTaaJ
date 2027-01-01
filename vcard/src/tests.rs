//! The crate's host tests: reading (4.0, 3.0, 2.1, folding, escapes,
//! QUOTED-PRINTABLE, the caps, what is refused), writing (the round
//! trip, folding, escaping), search and sorting, and a fuzz of mutated
//! cards (no panic; what is written reads back the same).

use alloc::string::String;
use alloc::vec::Vec;

use crate::order::Searched;
use crate::*;

fn one(text: &str) -> Contact {
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.refused, 0, "{:?}", parsed.first_refusal);
    assert_eq!(parsed.contacts.len(), 1);
    parsed.contacts.into_iter().next().unwrap()
}

fn round_trip(contact: &Contact) -> Contact {
    one(&write(contact))
}

const V4: &str = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:urn:uuid:4fbe8971-0bc3-424c-9c26-36c3e1eff6b1\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\nORG:Analytical Engines;Research\r\nTEL;TYPE=cell;PREF=1:+44 20 7946 0001\r\nTEL;TYPE=work,voice:+44 20 7946 0002\r\nEMAIL;TYPE=home:ada@example.org\r\nADR;TYPE=home:;;12 St James's Square;London;;SW1Y 4JH;United Kingdom\r\nBDAY:18151210\r\nNOTE:First programmer\\, really.\\nSecond line\r\nURL:https://example.org/ada\r\nitem1.X-ABLabel:assistant\r\nEND:VCARD\r\n";

#[test]
fn a_4_0_card_is_read() {
    let c = one(V4);
    assert_eq!(c.uid, "urn:uuid:4fbe8971-0bc3-424c-9c26-36c3e1eff6b1");
    assert_eq!(c.name, "Ada Lovelace");
    assert_eq!(c.company(), "Analytical Engines");
    assert_eq!(c.org, ["Analytical Engines", "Research"]);
    assert_eq!(c.phones.len(), 2);
    assert_eq!((c.phones[0].kind, c.phones[0].value.as_str()), (Kind::Mobile, "+44 20 7946 0001"));
    assert_eq!(c.phones[1].kind, Kind::Work);
    assert_eq!(c.phones[1].extra.types, ["voice"]);
    assert_eq!(c.emails[0].kind, Kind::Home);
    let address = c.address.clone().unwrap();
    assert_eq!((address.street.as_str(), address.locality.as_str(), address.code.as_str()), ("12 St James's Square", "London", "SW1Y 4JH"));
    assert_eq!(c.birthday, Birthday::new(Some(1815), 12, 10));
    assert_eq!(c.note, "First programmer, really.\nSecond line");
    assert_eq!(c.kept.len(), 2);
    assert_eq!(c.kept[1].group.as_deref(), Some("item1"));
    assert_eq!(round_trip(&c), c);
}

#[test]
fn a_3_0_card_with_folding_and_pref_is_read() {
    let text = "BEGIN:VCARD\nVERSION:3.0\nN:Hopper;Grace;Brewster Murray;Rear Admiral;\nFN:Grace Hopper\nEMAIL;TYPE=INTERNET;TYPE=WORK:grace@\n example.mil\nEMAIL;TYPE=INTERNET,HOME,pref:g@example.org\nTEL;TYPE=CELL:+1 555 0100\nBDAY:1906-12-09\nLABEL;TYPE=WORK:somewhere\nPHOTO;ENCODING=b;TYPE=JPEG:AAAA\nEND:VCARD\n";
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.dropped, 2, "LABEL and the photo");
    let c = &parsed.contacts[0];
    assert_eq!(c.emails[0].value, "g@example.org", "the preferred first");
    assert_eq!(c.emails[1].value, "grace@example.mil", "unfolded");
    assert_eq!(c.emails[1].kind, Kind::Work);
    assert!(c.emails.iter().all(|e| e.extra.types.is_empty()), "INTERNET and pref dropped");
    assert_eq!(c.birthday, Birthday::new(Some(1906), 12, 9));
    assert_eq!(c.n.as_ref().unwrap()[1], ["Grace"]);
    let again = round_trip(c);
    assert_eq!(&again, c);
    assert!(write(c).contains("EMAIL;TYPE=home;PREF=1:g@example.org"));
}

#[test]
fn a_2_1_card_with_quoted_printable_is_read() {
    // Android's export: bare parameters, a soft break, UTF-8 in QP, a
    // backslash that 2.1 does not take as an escape.
    let text = "BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BCller;Zo=C3=AB;;;\r\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Zo=C3=AB M=C3=\r\n=BCller\r\nTEL;CELL;PREF:+49 30 1234567\r\nNOTE;ENCODING=QUOTED-PRINTABLE:line one=0D=0Aline two\r\nX-PATH:C:\\new\r\nEND:VCARD\r\n";
    let c = one(text);
    assert_eq!(c.name, "Zoë Müller");
    assert_eq!(c.phones[0].kind, Kind::Mobile);
    assert_eq!(c.note, "line one\nline two");
    assert_eq!(c.kept[0].value, "C:\\\\new", "made 4.0's wire form");
    let again = round_trip(&c);
    assert_eq!(again, c);
    assert_eq!(again.kept[0].value, "C:\\\\new");
}

#[test]
fn latin1_and_windows_1252_bytes_are_read() {
    let mut bytes = Vec::from(&b"BEGIN:VCARD\nVERSION:3.0\nFN:Ren\xe9 \x93Q\x94\nEND:VCARD\n"[..]);
    let parsed = parse(&bytes, IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts[0].name, "René \u{201C}Q\u{201D}");
    // A CHARSET given reads every byte so, even ones that look like UTF-8.
    bytes = Vec::from(&b"BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET=ISO-8859-1:\xc3\xa9\nEND:VCARD\n"[..]);
    assert_eq!(parse(&bytes, IMPORT_MAX).unwrap().contacts[0].name, "Ã©");
}

#[test]
fn quoted_printable_cannot_make_lines() {
    // =0D=0A in a kept property: a line break in its value, never a new
    // line - so no UID, END or card can be smuggled in.
    let text = "BEGIN:VCARD\nVERSION:3.0\nFN:A\nX-A;ENCODING=QUOTED-PRINTABLE:x=0D=0AUID:evil=0D=0AEND:VCARD=0D=0ABEGIN:VCARD=00\nEND:VCARD\n";
    let c = one(text);
    assert_eq!(c.uid, "");
    assert_eq!(c.kept[0].value, "x\\nUID:evil\\nEND:VCARD\\nBEGIN:VCARD");
    let written = write(&c);
    assert!(written.lines().all(|l| !l.starts_with("UID") && l != "BEGIN:VCARD\r" || l.starts_with("BEGIN")));
    assert_eq!(written.matches("BEGIN:VCARD").count(), 2, "one card's edge, and the text inside a value");
    assert_eq!(parse(written.as_bytes(), IMPORT_MAX).unwrap().contacts.len(), 1);
    assert_eq!(round_trip(&c), c);
}

#[test]
fn a_soft_break_never_swallows_the_end() {
    let text = "BEGIN:VCARD\nVERSION:2.1\nFN:A\nNOTE;ENCODING=QUOTED-PRINTABLE:abc=\nEND:VCARD\nBEGIN:VCARD\nVERSION:2.1\nFN:B\nEND:VCARD\n";
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts.len(), 2);
    assert_eq!(parsed.contacts[0].note, "abc=");
}

#[test]
fn several_cards_and_text_around_them() {
    let text = alloc::format!("junk before\n{V4}between\r\nBEGIN:vcard\nversion:4.0\nfn:Alan Turing\nend:vcard\ntrailing");
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts.len(), 2);
    assert_eq!(parsed.contacts[1].name, "Alan Turing");
}

#[test]
fn bad_cards_are_refused_one_at_a_time() {
    let text = "BEGIN:VCARD\nVERSION:4.0\nFN:Good\nEND:VCARD\nBEGIN:VCARD\nVERSION:4.0\nFN:Bad\nno colon here\nEND:VCARD\nBEGIN:VCARD\nVERSION:5.0\nFN:Future\nEND:VCARD\nBEGIN:VCARD\nFN:No version\nEND:VCARD\nBEGIN:VCARD\nVERSION:4.0\nEND:VCARD\nBEGIN:VCARD\nVERSION:4.0\nTEL;TYPE=\"unclosed:1\nEND:VCARD\nBEGIN:VCARD\nVERSION:4.0\nFN:Never ended\n";
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts.len(), 1);
    assert_eq!(parsed.refused, 6);
    assert_eq!(parsed.first_refusal, Some(Refusal { line: 8, why: "a line with no colon after its name" }));
}

#[test]
fn nested_cards_are_dropped_and_the_outer_kept() {
    let text = "BEGIN:VCARD\nVERSION:2.1\nFN:Boss\nAGENT:\nBEGIN:VCARD\nVERSION:2.1\nFN:Assistant\nEND:VCARD\nTEL:1\nEND:VCARD\n";
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts.len(), 1);
    assert_eq!(parsed.contacts[0].name, "Boss");
    assert_eq!(parsed.contacts[0].phones.len(), 1);
    let mut deep = String::from("BEGIN:VCARD\nVERSION:4.0\nFN:x\n");
    for _ in 0..20 {
        deep.push_str("BEGIN:VCARD\n");
    }
    for _ in 0..21 {
        deep.push_str("END:VCARD\n");
    }
    let parsed = parse(deep.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!((parsed.contacts.len(), parsed.refused), (0, 1));
}

#[test]
fn the_caps_hold() {
    assert!(parse(&[b'x'; 100], 99).is_err());
    assert!(parse(b"\xff\xfeB\0", IMPORT_MAX).is_err(), "UTF-16");
    // A line past LINE_MAX, folded: the card refused, the next read.
    let mut text = String::from("BEGIN:VCARD\nVERSION:4.0\nFN:x\nNOTE:");
    for _ in 0..(LINE_MAX / 60 + 10) {
        text.push_str("\n ");
        text.push_str(&"y".repeat(60));
    }
    text.push_str("\nEND:VCARD\nBEGIN:VCARD\nVERSION:4.0\nFN:next\nEND:VCARD\n");
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!((parsed.contacts.len(), parsed.refused), (1, 1));
    assert_eq!(parsed.contacts[0].name, "next");
    // Too many properties.
    let mut text = String::from("BEGIN:VCARD\nVERSION:4.0\nFN:x\n");
    for _ in 0..PROPERTIES_MAX {
        text.push_str("X-A:1\n");
    }
    text.push_str("END:VCARD\n");
    assert_eq!(parse(text.as_bytes(), IMPORT_MAX).unwrap().refused, 1);
    // A long note is cut, and the cut counted.
    let text = alloc::format!("BEGIN:VCARD\nVERSION:4.0\nFN:x\nNOTE:{}é\nEND:VCARD\n", "n".repeat(NOTE_MAX - 1));
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!(parsed.contacts[0].note.len(), NOTE_MAX - 1, "cut before the two bytes of é");
    assert_eq!(parsed.dropped, 1);
    // A kept property past KEPT_MAX dropped.
    let text = alloc::format!("BEGIN:VCARD\nVERSION:4.0\nFN:x\nPHOTO:data:image/png;base64,{}\nEND:VCARD\n", "A".repeat(KEPT_MAX));
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert!(parsed.contacts[0].kept.is_empty());
    assert_eq!(parsed.dropped, 1);
    // Cards past CARDS_MAX are not read.
    let text = "BEGIN:VCARD\nVERSION:4.0\nFN:x\nEND:VCARD\n".repeat(CARDS_MAX + 1);
    let parsed = parse(text.as_bytes(), usize::MAX).unwrap();
    assert_eq!(parsed.contacts.len(), CARDS_MAX);
    assert!(parsed.cut_short);
}

#[test]
fn once_only_properties_are_dropped_the_second_time() {
    let text = "BEGIN:VCARD\nVERSION:4.0\nFN:x\nN:a;b;;;\nN:c;d;;;\nUID:1\nUID:2\nBDAY:circa 1800\nBDAY:20000101\nGENDER:F\nGENDER:M\nEND:VCARD\n";
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    let c = &parsed.contacts[0];
    assert_eq!(parsed.dropped, 4);
    assert_eq!(c.uid, "1");
    assert_eq!(c.birthday, None);
    assert_eq!(c.kept.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["BDAY", "GENDER"]);
    // A birthday set replaces the unreadable one: one BDAY written.
    let mut c = c.clone();
    c.birthday = Birthday::new(None, 2, 29);
    let written = write(&c);
    assert_eq!(written.matches("BDAY").count(), 1);
    assert!(written.contains("BDAY:--0229"));
}

#[test]
fn text_is_cleaned() {
    let text = "BEGIN:VCARD\nVERSION:4.0\nFN:\u{202E}evil\u{200B}\u{2028} name\\nnext\t\u{7}\r\nORG:\u{0645}\u{200C}\u{0645}\nEND:VCARD\n";
    let c = one(text);
    assert_eq!(c.name, "evil name next", "U+2028 removed, not a break");
    assert_eq!(c.company(), "\u{0645}\u{200C}\u{0645}", "the zero-width non-joiner kept");
}

#[test]
fn a_card_without_a_name_is_named_or_refused() {
    let c = one("BEGIN:VCARD\nVERSION:3.0\nN:Curie;Marie;;;\nEND:VCARD\n");
    assert_eq!(c.name, "Marie Curie");
    assert_eq!(round_trip(&c), c);
    assert_eq!(one("BEGIN:VCARD\nVERSION:3.0\nEMAIL:x@example.org\nEND:VCARD\n").name, "x@example.org");
    let parsed = parse(b"BEGIN:VCARD\nVERSION:3.0\nNOTE:only a note\nEND:VCARD\n", IMPORT_MAX).unwrap();
    assert_eq!(parsed.refused, 1);
}

#[test]
fn parameters_quoted_and_carets() {
    let c = one("BEGIN:VCARD\nVERSION:4.0\nFN:x\nX-Q;LABEL=\"a;b:c, ^'q^' ^^ ^n\";Y=1,2:v\nEND:VCARD\n");
    assert_eq!(c.kept[0].params[0].values, ["a;b:c, \"q\" ^ \n"]);
    assert_eq!(c.kept[0].params[1].values, ["1", "2"]);
    assert_eq!(round_trip(&c), c);
}

#[test]
fn birthdays() {
    use crate::read::birthday;
    assert_eq!(birthday("19850412"), Birthday::new(Some(1985), 4, 12));
    assert_eq!(birthday("1985-04-12"), Birthday::new(Some(1985), 4, 12));
    assert_eq!(birthday("--0412"), Birthday::new(None, 4, 12));
    assert_eq!(birthday("--04-12"), Birthday::new(None, 4, 12));
    assert_eq!(birthday("19850412T000000Z"), Birthday::new(Some(1985), 4, 12));
    assert_eq!(birthday("--0229"), Birthday::new(None, 2, 29));
    for bad in ["19850229", "1985-13-01", "1985-04-31", "0000-01-01", "1985", "198504", "1985-0412", "--13", "circa 1800", "", "--0", "19850412x", "é9850412"] {
        assert_eq!(birthday(bad), None, "{bad}");
    }
}

#[test]
fn written_lines_are_folded_and_escaped() {
    let mut c = Contact { uid: uuid([7; 16]), name: String::from("Ünïcödé ".repeat(20)), ..Contact::default() };
    c.name = String::from(c.name.trim());
    c.note = String::from("a,b;c\\d\ne");
    c.emails.push(Typed::new(Kind::Work, "w@example.org"));
    c.phones.push(Typed::new(Kind::Mobile, "1"));
    c.phones.push(Typed::new(Kind::Fax, "2"));
    let written = write(&c);
    for line in written.split("\r\n").filter(|l| !l.is_empty()) {
        assert!(line.len() <= 75, "{line}");
        assert!(!line.chars().any(|c| c.is_control() && c != '\t'));
    }
    assert!(written.ends_with("END:VCARD\r\n"));
    assert!(written.contains("NOTE:a\\,b\\;c\\\\d\\ne"));
    assert!(written.contains("TEL;TYPE=cell;PREF=1:1\r\n"));
    assert!(written.contains("TEL;TYPE=fax:2\r\n"));
    assert!(written.contains("EMAIL;TYPE=work:w@example.org"));
    assert!(!written.contains("\nN:"), "no N made when none came");
    assert_eq!(round_trip(&c), c);
    assert_eq!(c.uid, "urn:uuid:07070707-0707-4707-8707-070707070707");
}

#[test]
fn a_changed_name_gets_a_new_n() {
    let mut c = one(V4);
    c.name = String::from("Augusta Ada King");
    let written = write(&c);
    assert!(written.contains("\r\nN:King;Augusta Ada;;;\r\n"));
    assert!(!written.contains("Lovelace;Ada"));
    let again = round_trip(&c);
    assert_eq!(again.n.as_ref().unwrap()[0], ["King"]);
}

#[test]
fn company_is_orgs_first_part() {
    let mut c = Contact::default();
    c.set_company("Acme");
    assert_eq!(c.org, ["Acme"]);
    c.org.push(String::from("Unit"));
    c.set_company("");
    assert_eq!(c.org, ["", "Unit"]);
    c.org.pop();
    c.set_company("");
    assert!(c.org.is_empty());
}

#[test]
fn file_names_and_uids_are_from_the_random_bytes_only() {
    assert_eq!(file_name([0xab; 16]), "abababababababababababababababab.vcf");
    let uid = uuid([0xff; 16]);
    assert_eq!(uid, "urn:uuid:ffffffff-ffff-4fff-bfff-ffffffffffff");
}

#[test]
fn folding_for_order_and_search() {
    assert_eq!(fold("Émile ŁUKASZ Straße Æon Œuvre İ"), "emile lukasz strasse aeon oeuvre i");
    assert_eq!(fold("e\u{0301}"), "e");
    let named = |name: &str| Contact { name: String::from(name), ..Contact::default() };
    let mut list = [named("zoë"), named("Émile"), named("emma"), named("Ada"), named("ada"), named("Łukasz"), named("Борис"), named("Lars")];
    list.sort_by(order);
    let names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Ada", "ada", "Émile", "emma", "Lars", "Łukasz", "zoë", "Борис"]);
}

#[test]
fn search() {
    let mut c = one(V4);
    c.note = alloc::format!("{}needle", "x".repeat(300));
    let searched = Searched::of(&c);
    for hit in ["ada", "LOVE", "analytical", "ada@example", "xxxx", "7946 0001", "79460002", "", "  "] {
        assert!(Query::new(hit).matches(&searched), "{hit}");
    }
    for miss in ["zed", "needle", "12", "lovelace ada", "ada7946"] {
        assert!(!Query::new(miss).matches(&searched), "{miss}");
    }
    assert!(Query::new("émi").matches(&Searched::of(&Contact { name: String::from("Emile"), ..Contact::default() })));
}

#[test]
fn a_recipient_by_name() {
    let with = |name: &str, email: &str| {
        let mut c = Contact { name: String::from(name), ..Contact::default() };
        if !email.is_empty() {
            c.emails.push(Typed::new(Kind::Home, email));
        }
        c
    };
    let list = [with("Ada Lovelace", "ada@example.org"), with("Alan Turing", "alan@example.org"), with("Ada", "other@example.org"), with("Grace Hopper", "")];
    assert_eq!(find_by_name(&list, "ada").unwrap().emails[0].value, "other@example.org", "the whole name first");
    assert_eq!(find_by_name(&list, "lovelace").unwrap().name, "Ada Lovelace");
    assert_eq!(find_by_name(&list, "a").err(), Some(3));
    assert_eq!(find_by_name(&list, "grace").err(), Some(0), "no email");
    assert_eq!(find_by_name(&list, "").err(), Some(0));
}

/// A small, fixed pseudo-random sequence (xorshift64*).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// What every input must give: no panic (the test itself); and what is
/// read, written and read again is the same, every written line one
/// content line of at most 75 octets with no control character.
fn holds(bytes: &[u8]) {
    let Ok(parsed) = parse(bytes, IMPORT_MAX) else { return };
    for contact in &parsed.contacts {
        let written = write(contact);
        for line in written.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(line.len() <= 75);
            assert!(!line.chars().any(|c| c.is_control() && c != '\t'), "{line:?}");
        }
        let again = parse(written.as_bytes(), IMPORT_MAX).unwrap();
        assert_eq!(again.refused, 0, "{:?} from {written:?}", again.first_refusal);
        assert_eq!(again.contacts.len(), 1, "{written:?}");
        assert_eq!(&again.contacts[0], contact, "{written:?} from {:?}", String::from_utf8_lossy(bytes));
    }
}

#[test]
fn fuzzed_cards() {
    let seeds: [&[u8]; 6] = [
        V4.as_bytes(),
        b"BEGIN:VCARD\nVERSION:3.0\nN:Hopper;Grace;;;\nFN:Grace\nEMAIL;TYPE=INTERNET,pref:g@x\nADR;TYPE=WORK:;;1\\, Main St;Town;;;\nBDAY:1906-12-09\nX-Y;A=\"q\":v\\,w\nEND:VCARD\n",
        b"BEGIN:VCARD\r\nVERSION:2.1\r\nFN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Zo=C3=AB=\r\n M\r\nTEL;CELL;PREF:1\r\nADR;HOME:;;1, Main;X;;;\r\nX-P:C:\\new\\;x\r\nEND:VCARD\r\n",
        b"BEGIN:VCARD\nVERSION:4.0\nFN:x\nAGENT:\nBEGIN:VCARD\nEND:VCARD\nTEL;VALUE=uri:tel:+1-555\nX-Q;L=\"^n^'\":\xff\xfe\nEND:VCARD\n",
        b"BEGIN:VCARD\nVERSION:4.0\nitem1.EMAIL;TYPE=work;PREF=3:a@b\nitem1.X-ABLabel:x\nORG:a\\;b;c\nN:a,b;c\\,d;;;\nEND:VCARD\n",
        b"BEGIN:VCARD\nVERSION:3.0\nFN:\xe9\x93\nNOTE:a\\nb\\\\c\\;\nEND:VCARD\n",
    ];
    let pieces: [&[u8]; 16] = [b"\r\n", b"\n ", b"=", b"=0D=0A", b";", b":", b",", b"\\", b"\"", b"^", b"BEGIN:VCARD\n", b"END:VCARD\n", b"\xc3", b"\x00", b";ENCODING=QUOTED-PRINTABLE", b"\t"];
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for seed in seeds {
        holds(seed);
    }
    for _ in 0..100_000 {
        let mut input = Vec::from(seeds[random.below(seeds.len())]);
        for _ in 0..1 + random.below(6) {
            let at = random.below(input.len() + 1);
            match random.below(4) {
                0 => input.splice(at..at, pieces[random.below(pieces.len())].iter().copied()).for_each(drop),
                1 if at < input.len() => input[at] = random.next() as u8,
                2 if at < input.len() => {
                    let end = (at + 1 + random.below(8)).min(input.len());
                    input.drain(at..end);
                }
                _ => input.insert(at, random.next() as u8),
            }
        }
        holds(&input);
    }
}

/// A UID past FIELD_MAX refuses its card: cut, two such UIDs alike in
/// their first FIELD_MAX bytes would be taken for one contact.
#[test]
fn a_uid_too_long_refuses_its_card() {
    let text = std::format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nUID:{}\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:4.0\r\nFN:B\r\nUID:{}\r\nEND:VCARD\r\n", "u".repeat(FIELD_MAX + 1), "u".repeat(FIELD_MAX));
    let parsed = parse(text.as_bytes(), IMPORT_MAX).unwrap();
    assert_eq!((parsed.refused, parsed.contacts.len()), (1, 1));
    assert_eq!(parsed.first_refusal.unwrap().why, "a UID longer than the most");
    assert_eq!(parsed.contacts[0].name, "B");
}

/// What libFuzzer found (fuzz/src/bin/vcard.rs, contacts-1's journal,
/// "Bugs"): each made small, and kept.
#[test]
fn fuzz_findings_hold() {
    let card = |body: &str| std::format!("BEGIN:VCARD\r\nVERSION:4.0\r\n{body}END:VCARD\r\n");
    // 1. A NOTE that cleans to nothing, then another: the second is the
    //    note (before, it was kept as a NOTE property, and the written
    //    NOTE read back as the note).
    let text = card("FN:A\r\nNOTE:\u{12}\u{12}\r\nNOTE:second\r\n");
    holds(text.as_bytes());
    assert_eq!(one(&text).note, "second");
    let text = card("FN:\u{12}\r\nFN:Named\r\nUID:\r\nUID:u-2\r\nADR:;;;;;;\r\nADR:;;1 Street;;;;\r\nORG:\r\nORG:Org\r\n");
    holds(text.as_bytes());
    let c = one(&text);
    assert_eq!((c.name.as_str(), c.uid.as_str(), c.company()), ("Named", "u-2", "Org"));
    assert_eq!(c.address.unwrap().street, "1 Street");
    // 2. QUOTED-PRINTABLE named by a parameter that is not ENCODING (or
    //    inside another value) joins no soft breaks: it is not decoded
    //    either, so the value, kept and written back, reads the same.
    holds(b"BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=UENCODING=QUOTED-PRINTABLE:Zo=\r\nTEL:1\r\nEND:VCARD\r\n");
    holds(b"BEGIN:VCARD\r\nVERSION:2.1\r\nFN:A\r\nX-A;X-B=QUOTED-PRINTABLE:a=\r\nb\r\nEND:VCARD\r\n");
    // 3. A name made from a long N: cut as FN is, so that it reads back.
    let long = "\u{e9}".repeat(FIELD_MAX);
    let text = card(&std::format!("N:{long} x;y;;;\r\n"));
    holds(text.as_bytes());
    assert!(one(&text).name.len() <= FIELD_MAX);
    // 4. An ADR component's list over FIELD_MAX, and 5. a street cut just
    //    after a ", ": each reads back as written.
    let items = std::vec!["word"; 400].join(",");
    holds(card(&std::format!("FN:A\r\nADR:;;;{items};;;\r\n")).as_bytes());
    let street = std::format!("{},{}", "s".repeat(FIELD_MAX - 2), "tail");
    holds(card(&std::format!("FN:A\r\nADR:;;{street};;;;\r\n")).as_bytes());
    let street = std::format!("{},{}", "s".repeat(FIELD_MAX - 1), "tail");
    holds(card(&std::format!("FN:A\r\nADR:;;{street};;;;\r\n")).as_bytes());
}
