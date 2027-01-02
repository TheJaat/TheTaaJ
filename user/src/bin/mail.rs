//! mail (K236): email from the shell - sent by SMTP, read by IMAP, both
//! over TLS from the first byte (ports 465 and 993: RFC 8314), the
//! server's certificate checked against /etc/tls as `browse`'s is.
//!
//!   mail [-f CONFIG] send [-s SUBJECT] [-c CC]... TO...   (the text: standard input)
//!   mail [-f CONFIG] list
//!   mail [-f CONFIG] read UID
//!
//! CONFIG (default /etc/mail.conf), a setting a line:
//!
//!   address eve@example.org        who the messages are from
//!   user eve                        the name to log in with
//!   password-file /home/eve/.mailpass   the password: the file's first line
//!   smtp mail.example.org:465
//!   imap mail.example.org:993
//!   hello taaj.example.org          (optional) the name said in EHLO
//!
//! A TO or CC without `@` is a name in the address book, `~/Contacts`
//! (contacts-1): the one contact whose name is it - or, when none is, the
//! one with a word of its name starting with it - among those with an
//! email, gives its first email, if that is a bare address. None or
//! several is an error, never a guess.
//!
//! The password is in a file of its own, so that the settings can be
//! shown and kept apart from it (keyd, K182, will hold it later).

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/connect.rs"]
mod connect;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use http::client::{Address, Connection, Connector};
use taaj::println;

taaj::program!(main);

const CONFIG: &str = "/etc/mail.conf";
/// How long a server may take for each answer.
const WAIT_SECONDS: u64 = 30;
/// The most text `send` takes from standard input.
const TEXT_MAX: usize = 4 << 20;

fn main() -> i64 {
    let mut arguments = taaj::arguments();
    let mut config = String::from(CONFIG);
    if arguments.first().map(String::as_str) == Some("-f") && arguments.len() >= 2 {
        config = arguments[1].clone();
        arguments.drain(..2);
    }
    let Some(files) = taaj::file_service() else {
        complain("mail: it needs the files (its settings, /etc/tls)");
        return 2;
    };
    let settings = match Settings::read(&files, &config) {
        Ok(settings) => settings,
        Err(why) => {
            complain(&format!("mail: {config}: {why}"));
            return 2;
        }
    };
    let network = connect::Network::new(&files);
    let result = match arguments.first().map(String::as_str) {
        Some("send") => send(&settings, network, &files, &arguments[1..]),
        Some("list") if arguments.len() == 1 => list(&settings, network),
        Some("read") if arguments.len() == 2 => match arguments[1].parse() {
            Ok(uid) => read(&settings, network, uid),
            Err(_) => Err(String::from("read takes a message's number (its UID, as list shows)")),
        },
        _ => {
            complain("usage: mail [-f CONFIG] send [-s SUBJECT] [-c CC]... TO...\n       mail [-f CONFIG] list\n       mail [-f CONFIG] read UID");
            return 2;
        }
    };
    match result {
        Ok(()) => 0,
        Err(why) => {
            complain(&format!("mail: {why}"));
            1
        }
    }
}

fn complain(text: &str) {
    taaj::eprint_args(format_args!("{text}\n"));
}

struct Settings {
    address: String,
    user: String,
    password: String,
    smtp: (String, u16),
    imap: (String, u16),
    hello: String,
}

impl Settings {
    fn read(files: &taaj::files::Files, path: &str) -> Result<Settings, String> {
        let text = read_text(files, path)?;
        let mut found: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once(char::is_whitespace).ok_or_else(|| format!("{line:?}: a setting and its value"))?;
            found.push((String::from(key), String::from(value.trim())));
        }
        let get = |key: &str| found.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        let need = |key: &str| get(key).ok_or_else(|| format!("no {key} setting"));
        let server = |key: &str, default: u16| -> Result<(String, u16), String> {
            let value = need(key)?;
            match value.rsplit_once(':') {
                Some((host, port)) => Ok((String::from(host), port.parse().map_err(|_| format!("{key}: {port:?} is not a port"))?)),
                None => Ok((value, default)),
            }
        };
        let address = need("address")?;
        if !mail::valid_address(&address) {
            return Err(format!("address: {address:?} is not an address"));
        }
        let password_file = need("password-file")?;
        let password = String::from(read_text(files, &password_file)?.lines().next().unwrap_or(""));
        Ok(Settings {
            user: get("user").unwrap_or_else(|| address.clone()),
            hello: get("hello").unwrap_or_else(|| String::from("taaj.local")),
            address,
            password,
            smtp: server("smtp", 465)?,
            imap: server("imap", 993)?,
        })
    }
}

fn read_text(files: &taaj::files::Files, path: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    files.read(path.trim_start_matches('/'), |piece| bytes.extend_from_slice(piece)).map_err(|e| format!("cannot read {path}: {}", e.describe()))?;
    String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8"))
}

/// A `connect::Link` as the mail crate's transport.
struct Wire(connect::Link);

impl mail::Transport for Wire {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.send(bytes)
    }
    fn receive(&mut self, buffer: &mut [u8], deadline: u64) -> Result<Option<usize>, String> {
        self.0.receive(buffer, deadline)
    }
}

fn open(mut network: connect::Network, (host, port): &(String, u16)) -> Result<Wire, String> {
    let to = Address { secure: true, host: host.clone(), port: *port, target: String::new() };
    let deadline = taaj::ticks() + WAIT_SECONDS * abi::TICKS_PER_SECOND;
    network.connect(&to, deadline).map(Wire).map_err(|why| format!("{host}:{port}: {why}"))
}

fn now() -> u64 {
    taaj::ticks()
}

const WAIT: u64 = WAIT_SECONDS * abi::TICKS_PER_SECOND;

/// `~/Contacts` (`$HOME/Contacts`, `/Contacts` with no home), as the
/// address book keeps it: every contact of its `*.vcf` files, within the
/// same caps.
fn contacts(files: &taaj::files::Files) -> Vec<vcard::Contact> {
    let home = taaj::command_line().environment.iter().find_map(|entry| entry.strip_prefix("HOME=").map(String::from)).filter(|home| home.starts_with('/') && !home.split('/').any(|part| part == ".."));
    let folder = format!("{}/Contacts", home.as_deref().unwrap_or("").trim_end_matches('/'));
    let folder = folder.trim_start_matches('/');
    let mut names = Vec::new();
    let _ = files.list(folder, |name, kind, size| {
        if kind == taaj::files::Kind::File && name.ends_with(".vcf") && size <= vcard::FILE_MAX as u64 {
            names.push((String::from(name), size));
        }
    });
    names.sort();
    // The address book's caps: 64 MiB and CARDS_MAX, what it reads.
    let mut total = 0u64;
    let mut found = Vec::new();
    for (name, size) in names {
        total += size;
        if total > 64 << 20 {
            break;
        }
        let mut bytes = Vec::new();
        if files.read(&format!("{folder}/{name}"), |piece| bytes.extend_from_slice(piece)).is_ok() {
            if let Ok(parsed) = vcard::parse(&bytes, vcard::FILE_MAX) {
                found.extend(parsed.contacts);
            }
        }
        if found.len() >= vcard::CARDS_MAX {
            found.truncate(vcard::CARDS_MAX);
            break;
        }
    }
    found
}

/// A recipient: an address as it is, a name through the address book.
fn recipient(book: &mut Option<Vec<vcard::Contact>>, files: &taaj::files::Files, word: &str) -> Result<String, String> {
    if word.contains('@') {
        return Ok(String::from(word));
    }
    let book = book.get_or_insert_with(|| contacts(files));
    match vcard::find_by_name(book, word) {
        Ok(contact) => {
            let address = &contact.emails[0].value;
            if !mail::valid_address(address) {
                return Err(format!("{word:?}: the address book's email for it is not a bare address"));
            }
            println!("mail: {word} is {address} (the address book)");
            Ok(address.clone())
        }
        Err(0) => Err(format!("{word:?}: not an address, and no contact with an email has that name (~/Contacts)")),
        Err(many) => Err(format!("{word:?}: {many} contacts with an email have that name - give the address")),
    }
}

fn send(settings: &Settings, network: connect::Network, files: &taaj::files::Files, arguments: &[String]) -> Result<(), String> {
    let (mut subject, mut to, mut cc) = (String::new(), Vec::new(), Vec::new());
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-s" => subject = words.next().cloned().ok_or("-s takes a subject")?,
            "-c" => cc.push(words.next().cloned().ok_or("-c takes an address")?),
            _ => to.push(word.clone()),
        }
    }
    let mut book = None;
    for list in [&mut to, &mut cc] {
        for word in list.iter_mut() {
            *word = recipient(&mut book, files, word)?;
        }
    }
    if to.is_empty() {
        return Err(String::from("send to whom?"));
    }
    let mut text = Vec::new();
    let mut input = taaj::input();
    let mut piece = [0u8; 4096];
    loop {
        let n = input.read(&mut piece);
        if n == 0 {
            break;
        }
        text.extend_from_slice(&piece[..n]);
        if text.len() > TEXT_MAX {
            return Err(String::from("the text is longer than 4 MiB"));
        }
    }
    let body = String::from_utf8(text).map_err(|_| "the text is not UTF-8")?;
    let mut id = [0u8; 16];
    taaj::random(&mut id).map_err(|_| "no random numbers from the kernel")?;
    let outgoing = mail::message::Outgoing {
        from: &settings.address,
        to: &to,
        cc: &cc,
        subject: &subject,
        body: &body,
        date: (taaj::realtime_ns() / 1_000_000_000) as i64,
        id,
    };
    let message = mail::message::compose(&outgoing).map_err(|e| e.describe())?;
    let everyone: Vec<String> = to.iter().chain(cc.iter()).cloned().collect();
    let envelope = mail::smtp::Envelope { hello: &settings.hello, login: Some((&settings.user, &settings.password)), from: &settings.address, to: &everyone };
    let mut wire = open(network, &settings.smtp)?;
    mail::smtp::send(&mut wire, WAIT, &now, &envelope, &message).map_err(|e| e.describe())?;
    println!("mail: sent to {} ({} bytes)", everyone.join(", "), message.len());
    Ok(())
}

fn session<'w>(settings: &Settings, wire: &'w mut Wire) -> Result<(mail::imap::Session<'w>, u32), String> {
    let mut session = mail::imap::Session::login(wire, WAIT, &now, &settings.user, &settings.password).map_err(|e| e.describe())?;
    let exists = session.select("INBOX").map_err(|e| e.describe())?;
    Ok((session, exists))
}

fn list(settings: &Settings, network: connect::Network) -> Result<(), String> {
    let mut wire = open(network, &settings.imap)?;
    let (mut session, exists) = session(settings, &mut wire)?;
    let summaries = session.summaries(exists).map_err(|e| e.describe())?;
    println!("mail: {} message(s) in INBOX", summaries.len());
    for s in &summaries {
        let mark = if s.seen { ' ' } else { 'N' };
        println!("{mark} {:>5}  {:<28}  {}  ({} bytes)", s.uid, clip(&s.from, 28), clip(&s.subject, 60), s.size);
    }
    session.logout();
    Ok(())
}

fn read(settings: &Settings, network: connect::Network, uid: u32) -> Result<(), String> {
    let mut wire = open(network, &settings.imap)?;
    let (mut session, _) = session(settings, &mut wire)?;
    let bytes = session.message(uid).map_err(|e| e.describe())?;
    session.logout();
    let message = mail::message::Incoming::parse(&bytes);
    for name in ["Date", "From", "To", "Cc", "Subject"] {
        if let Some(value) = message.header(name) {
            println!("{name}: {}", clean(value));
        }
    }
    for note in &message.notes {
        println!("(mail: {note})");
    }
    println!();
    println!("{}", clean(&message.text));
    Ok(())
}

/// Text from a server as the terminal may show it: control characters
/// (an escape sequence would be the sender's to run) as U+FFFD, but
/// line breaks and tabs.
fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '\u{FFFD}' } else { c }).collect()
}

fn clip(text: &str, most: usize) -> String {
    let text = clean(text).replace('\n', " ");
    if text.chars().count() <= most {
        return text;
    }
    let mut out: String = text.chars().take(most - 1).collect();
    out.push('…');
    out
}
