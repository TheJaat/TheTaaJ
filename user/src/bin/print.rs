//! print (mdns-1): driverless printing - IPP Everywhere printers found
//! on the link (DNS-SD through mdnsd), spoken to over IPP/2.0 on HTTP
//! (RFC 8010, 8011; the `ipp` crate), PDF sent as it is and pictures as
//! PWG Raster.
//!
//!   print -l                          the printers on the link
//!   print -a [-P PRINTER] [-u]        a printer's state and what it takes
//!   print [-P PRINTER] [-c COPIES] [-s one|two] [-t TITLE] [-U NAME] [-u] FILE
//!   print -j [-P PRINTER] [-u] [JOB]  the printer's jobs, or one job
//!
//! PRINTER is an instance name as `print -l` shows it, or a URI
//! (`ipps://host:631/ipp/print`); left out, the only printer on the link.
//! A printer offering IPPS is spoken to over it, its certificate checked
//! against /etc/tls. Plain IPP carries the document, its title and the
//! user's name across the link unencrypted, so it takes `-u` - never a
//! silent fall back from IPPS, which someone advertising only `_ipp._tcp`
//! under a printer's name could otherwise force.
//!
//! The job is called "document" unless `-t` names it, and asked for by
//! "taaj" unless `-U` does: the file's name and the user's login do not
//! leave the machine unasked. FILE: a PDF, a PWG Raster file, or a PNG or
//! JPEG picture - sent as JPEG if the printer takes JPEG, else turned
//! into PWG Raster, fitted to the page and centred, a line at a time.
//! At most 64 MiB is sent (the HTTP request is whole in memory).
//!
//! What printers say is escaped before it is shown.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/connect.rs"]
mod connect;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use http::client::{Address, Client};
use http::request::Request;
use ipp::raster::{self, Page, PageWriter, SGRAY, SRGB};
use ipp::{Attribute, Message, Value};
use taaj::mdns::{escape, txt_value, Mdns};
use taaj::net::Ip;
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: print -l | print -a [-P PRINTER] [-u] | print [-P PRINTER] [-c COPIES] [-s one|two] [-t TITLE] [-U NAME] [-u] FILE | print -j [-P PRINTER] [-u] [JOB]";

/// The most sent, and the most an answer may be.
const DOCUMENT_MAX: usize = 64 << 20;
const ANSWER_MAX: usize = 1 << 20;
/// How long a job is followed.
const FOLLOW_SECONDS: u64 = 60;
/// How long an exchange may take: a printer taking a big document.
const EXCHANGE_SECONDS: u64 = 120;

/// What was asked.
#[derive(Default)]
struct Options {
    list: bool,
    attributes: bool,
    jobs: bool,
    printer: Option<String>,
    copies: u32,
    sides: Option<&'static str>,
    title: Option<String>,
    user: Option<String>,
    unencrypted: bool,
    rest: Vec<String>,
}

fn options(arguments: &[String]) -> Option<Options> {
    let mut o = Options { copies: 1, ..Options::default() };
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-l" => o.list = true,
            "-a" => o.attributes = true,
            "-j" => o.jobs = true,
            "-u" => o.unencrypted = true,
            "-P" => o.printer = Some(words.next()?.clone()),
            "-c" => o.copies = words.next()?.parse().ok().filter(|&n| (1..=99).contains(&n))?,
            "-s" => {
                o.sides = Some(match words.next()?.as_str() {
                    "one" => "one-sided",
                    "two" => "two-sided-long-edge",
                    _ => return None,
                })
            }
            "-t" => o.title = Some(words.next()?.clone()),
            "-U" => o.user = Some(words.next()?.clone()),
            flag if flag.starts_with('-') => return None,
            _ => o.rest.push(word.clone()),
        }
    }
    Some(o)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(o) = options(&arguments) else {
        eprintln!("{USAGE}");
        return 2;
    };
    if o.list {
        return list();
    }
    let printer = match find_printer(o.printer.as_deref(), o.unencrypted) {
        Ok(printer) => printer,
        Err(why) => {
            eprintln!("print: {why}");
            return 1;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("print: started without the file service");
        return 1;
    };
    let mut ipp = Ipp { client: Client::new(connect::Network::new(&files)), printer, request_id: 1 };
    let done = if o.attributes {
        ipp.describe()
    } else if o.jobs {
        ipp.jobs(o.rest.first().and_then(|job| job.parse().ok()))
    } else {
        match o.rest.as_slice() {
            [file] => print_file(&mut ipp, &files, file, &o),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("print: {why}");
            1
        }
    }
}

// ----- finding printers ----------------------------------------------------

/// A printer to speak to.
struct Printer {
    /// For the connection: the scheme, where, and the resource's path.
    address: Address,
    /// The printer-uri attribute: as the printer names itself.
    uri: String,
    /// For what is said: the instance's name, or the URI.
    name: String,
    /// Its plain IPP, when it offers both and `-u` was given: used if
    /// IPPS cannot be (most printers' certificates are self-signed, not
    /// trusted here), and said so - review 1, finding 18.
    plain: Option<alloc::boxed::Box<Printer>>,
}

/// A printer heard on the link.
struct Heard {
    instance: Vec<u8>,
    /// `_ipps._tcp`'s, `_ipp._tcp`'s.
    secure: Option<taaj::mdns::Found>,
    plain: Option<taaj::mdns::Found>,
}

const IPPS: &str = "_ipps._tcp.local";
const IPP: &str = "_ipp._tcp.local";

/// Every printer on the link: each instance of either type, looked up.
fn heard(mdns: &Mdns) -> Vec<Heard> {
    let mut heard: Vec<Heard> = Vec::new();
    for (kind, secure) in [(IPPS, true), (IPP, false)] {
        let Ok(instances) = mdns.browse(kind, 3000) else { continue };
        for instance in instances {
            let Ok(found) = mdns.lookup(&instance, kind, 2000) else { continue };
            let at = match heard.iter().position(|h| h.instance == instance) {
                Some(at) => at,
                None => {
                    heard.push(Heard { instance: instance.clone(), secure: None, plain: None });
                    heard.len() - 1
                }
            };
            if secure {
                heard[at].secure = Some(found);
            } else {
                heard[at].plain = Some(found);
            }
        }
    }
    heard
}

/// The resource path its TXT names (`rp`, RFC 8010's DNS-SD keys; IPP
/// Everywhere's default "ipp/print").
fn resource(found: &taaj::mdns::Found) -> String {
    let rp = txt_value(&found.txt, "rp").map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_else(|| String::from("ipp/print"));
    // Only what a path may hold: a printer's TXT is anyone's on the link.
    let rp: String = rp.chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '?' | '#' | '%' | '\\')).collect();
    format!("/{}", rp.trim_start_matches('/'))
}

fn list() -> i64 {
    let Some(mdns) = Mdns::find() else {
        eprintln!("print: no mdnsd for this program (\"mdns\")");
        return 1;
    };
    let heard = heard(&mdns);
    for printer in &heard {
        let found = printer.secure.as_ref().or(printer.plain.as_ref());
        let Some(found) = found else { continue };
        let kind = match (&printer.secure, &printer.plain) {
            (Some(_), Some(_)) => "ipps and ipp",
            (Some(_), None) => "ipps",
            _ => "ipp only (print -u)",
        };
        let what = txt_value(&found.txt, "ty").map(escape).unwrap_or_default();
        let formats = txt_value(&found.txt, "pdl").map(escape).unwrap_or_default();
        println!("{}  ({kind}) {what}", escape(&printer.instance));
        println!("    at {}:{}{}  takes {formats}", escape(&found.host), found.port, escape(resource(found).as_bytes()));
    }
    println!("{} printer(s) on the link", heard.len());
    i64::from(heard.is_empty())
}

/// The printer asked for - a URI, an instance name, or the only one.
fn find_printer(asked: Option<&str>, unencrypted: bool) -> Result<Printer, String> {
    if let Some(uri) = asked.filter(|a| a.starts_with("ipp://") || a.starts_with("ipps://")) {
        return from_uri(uri, unencrypted);
    }
    let mdns = Mdns::find().ok_or("no mdnsd for this program (\"mdns\"): name the printer by its URI")?;
    let heard = heard(&mdns);
    let chosen = match asked {
        Some(name) => heard.iter().find(|h| h.instance == name.as_bytes()).ok_or_else(|| format!("no printer called \"{name}\" on the link (print -l)"))?,
        None => match heard.as_slice() {
            [one] => one,
            [] => return Err(String::from("no printer on the link")),
            _ => return Err(String::from("more than one printer on the link: choose with -P (print -l)")),
        },
    };
    let name = escape(&chosen.instance);
    if let (Some(secure), Some(plain)) = (&chosen.secure, &chosen.plain) {
        let mut printer = printer_at(secure, true, &name)?;
        // Only the same machine's plain IPP (review 2, finding 2): anyone
        // on the link can advertise `_ipp._tcp` under a printer's name,
        // and -u accepts "unencrypted", not "to another machine".
        let same = secure.host.eq_ignore_ascii_case(&plain.host) && plain.addresses.iter().all(|a| secure.addresses.contains(a));
        if unencrypted && same {
            printer.plain = Some(alloc::boxed::Box::new(printer_at(plain, false, &name)?));
        } else if unencrypted {
            println!("print: \"{name}\": its plain IPP names another machine ({}): not used", escape(&plain.host));
        }
        return Ok(printer);
    }
    let (found, secure) = match (&chosen.secure, &chosen.plain) {
        (Some(found), _) => (found, true),
        (None, Some(found)) if unencrypted => (found, false),
        (None, Some(_)) => return Err(format!("\"{name}\" offers only plain IPP, which carries the document unencrypted: print -u if that is fine")),
        (None, None) => return Err(format!("\"{name}\" could not be looked up")),
    };
    printer_at(found, secure, &name)
}

/// The printer `found` describes, over IPPS or IPP.
fn printer_at(found: &taaj::mdns::Found, secure: bool, name: &str) -> Result<Printer, String> {
    let host = String::from_utf8_lossy(&found.host).trim_end_matches('.').to_ascii_lowercase();
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')) {
        return Err(format!("\"{name}\" names a host that is not a name: {}", escape(host.as_bytes())));
    }
    let path = resource(found);
    // Plain IPP to the address heard (no name to check); IPPS by name,
    // which its certificate must carry.
    let connect_host = match found.addresses.iter().find(|a| matches!(a, Ip::V4(_))) {
        Some(Ip::V4(v4)) if !secure => format!("{v4}"),
        _ => host.clone(),
    };
    let scheme = if secure { "ipps" } else { "ipp" };
    Ok(Printer {
        address: Address { secure, host: connect_host, port: found.port, target: path.clone() },
        uri: format!("{scheme}://{host}:{}{path}", found.port),
        name: String::from(name),
        plain: None,
    })
}

fn from_uri(uri: &str, unencrypted: bool) -> Result<Printer, String> {
    let (secure, rest) = match uri.split_once("://") {
        Some(("ipps", rest)) => (true, rest),
        Some(("ipp", rest)) => (false, rest),
        _ => return Err(format!("{uri}: not an ipp:// or ipps:// URI")),
    };
    if !secure && !unencrypted {
        return Err(String::from("plain IPP carries the document unencrypted: print -u if that is fine"));
    }
    let (authority, path) = rest.split_once('/').map_or((rest, String::from("/")), |(a, p)| (a, format!("/{p}")));
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| format!("{uri}: not a port"))?),
        None => (authority, 631),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')) {
        return Err(format!("{uri}: not a host it can use"));
    }
    Ok(Printer { address: Address { secure, host: String::from(host), port, target: path }, uri: String::from(uri), name: String::from(uri), plain: None })
}

// ----- speaking IPP --------------------------------------------------------

struct Ipp {
    client: Client<connect::Network>,
    printer: Printer,
    request_id: u32,
}

impl Ipp {
    fn request(&mut self, operation: u16) -> Message {
        self.request_id += 1;
        Message::request(operation, self.request_id, &self.printer.uri)
    }

    /// One operation and its answer: refused statuses are an error.
    /// `document` becomes the request's body after the message, in place
    /// (review 1, finding 19: not a second copy beside the file's).
    fn exchange(&mut self, message: &Message, mut document: Vec<u8>) -> Result<Message, String> {
        let head = ipp::encode(message);
        let head_length = head.len();
        document.splice(0..0, head);
        let mut request = Request::post(&self.printer.address.target, "application/ipp", document);
        let deadline = taaj::ticks() + EXCHANGE_SECONDS * abi::TICKS_PER_SECOND;
        let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
        let mut sent = self.client.exchange(&self.printer.address, &request, ANSWER_MAX, cookies::Context::SameSite, deadline, now);
        if let (Err(why), Some(plain)) = (&sent, self.printer.plain.take()) {
            // IPPS refused or failed, and -u allows plain IPP: said, and
            // plain from now on, the printer-uri naming it as it is.
            println!("print: {}: IPPS failed ({}); plain IPP, as -u allows - the document is not encrypted", self.printer.name, why.describe());
            self.printer = *plain;
            let mut again = message.clone();
            for group in again.groups.iter_mut().filter(|g| g.tag == ipp::OPERATION) {
                for attribute in group.attributes.iter_mut().filter(|a| a.name == "printer-uri") {
                    attribute.values = alloc::vec![Value::text(ipp::URI, &self.printer.uri)];
                }
            }
            let mut body = request.body.split_off(head_length);
            drop(request);
            body.splice(0..0, ipp::encode(&again));
            request = Request::post(&self.printer.address.target, "application/ipp", body);
            sent = self.client.exchange(&self.printer.address, &request, ANSWER_MAX, cookies::Context::SameSite, deadline, now);
        }
        drop(request);
        let response = sent.map_err(|e| format!("{}: {}", self.printer.name, e.describe()))?;
        if response.status != 200 {
            return Err(format!("{}: HTTP {}", self.printer.name, response.status));
        }
        let (answer, _) = ipp::decode(&response.body).map_err(|e| format!("{}: an answer that is not IPP ({e:?})", self.printer.name))?;
        if !answer.ok() {
            let said = answer.find(ipp::OPERATION, "status-message").and_then(|a| a.values.first()).and_then(Value::as_str).map(|s| format!(": {}", escape(s.as_bytes()))).unwrap_or_default();
            return Err(format!("{}: {}{said}", self.printer.name, ipp::status_name(answer.code)));
        }
        Ok(answer)
    }

    fn printer_attributes(&mut self) -> Result<Message, String> {
        let mut request = self.request(ipp::GET_PRINTER_ATTRIBUTES);
        let wanted = ["printer-state", "printer-state-reasons", "printer-make-and-model", "printer-info", "document-format-supported", "media-default", "media-supported", "color-supported", "sides-supported", "pwg-raster-document-resolution-supported", "pwg-raster-document-type-supported", "printer-resolution-default"];
        request.add(ipp::OPERATION, Attribute::new("requested-attributes", wanted.iter().map(|w| Value::text(ipp::KEYWORD, w)).collect()));
        self.exchange(&request, Vec::new())
    }

    fn describe(&mut self) -> Result<(), String> {
        let answer = self.printer_attributes()?;
        println!("{}", self.printer.uri);
        for group in answer.groups.iter().filter(|g| g.tag == ipp::PRINTER) {
            for attribute in &group.attributes {
                let values: Vec<String> = attribute.values.iter().map(show).collect();
                println!("  {}: {}", escape(attribute.name.as_bytes()), values.join(", "));
            }
        }
        Ok(())
    }

    fn jobs(&mut self, job: Option<i32>) -> Result<(), String> {
        let mut request = self.request(if job.is_some() { ipp::GET_JOB_ATTRIBUTES } else { ipp::GET_JOBS });
        if let Some(job) = job {
            request.add(ipp::OPERATION, Attribute::new("job-id", alloc::vec![Value::Integer(job)]));
        }
        request.add(ipp::OPERATION, Attribute::new("requested-attributes", ["job-id", "job-name", "job-state", "job-state-reasons"].iter().map(|w| Value::text(ipp::KEYWORD, w)).collect()));
        let answer = self.exchange(&request, Vec::new())?;
        let mut count = 0;
        for group in answer.groups.iter().filter(|g| g.tag == ipp::JOB) {
            let get = |name: &str| group.attributes.iter().find(|a| a.name == name).and_then(|a| a.values.first());
            let id = get("job-id").and_then(Value::as_integer).unwrap_or(0);
            let state = get("job-state").and_then(Value::as_integer).map_or("unknown", ipp::job_state_name);
            let name = get("job-name").and_then(Value::as_str).map(|s| escape(s.as_bytes())).unwrap_or_default();
            println!("job {id}: {state}  {name}");
            count += 1;
        }
        if count == 0 {
            println!("no jobs");
        }
        Ok(())
    }
}

/// A value as shown: text escaped.
fn show(value: &Value) -> String {
    match value {
        Value::Integer(n) | Value::Enum(n) => format!("{n}"),
        Value::Boolean(b) => String::from(if *b { "true" } else { "false" }),
        Value::Resolution(x, y, units) => format!("{x}x{y}{}", if *units == 3 { "dpi" } else { "dpcm" }),
        Value::Range(low, high) => format!("{low}-{high}"),
        Value::Collection(members) => format!("{{{} members}}", members.len()),
        Value::OutOfBand(tag) => format!("(out of band {tag:#x})"),
        other => other.as_str().map(|s| escape(s.as_bytes())).unwrap_or_else(|| String::from("(data)")),
    }
}

// ----- printing a file -----------------------------------------------------

/// What a file is, by its first bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Pdf,
    Raster,
    Jpeg,
    Png,
}

impl Format {
    fn of(bytes: &[u8]) -> Option<Format> {
        if bytes.starts_with(b"%PDF-") {
            Some(Format::Pdf)
        } else if bytes.starts_with(raster::SYNC) {
            Some(Format::Raster)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else {
            None
        }
    }
}

const PDF: &str = "application/pdf";
const PWG: &str = "image/pwg-raster";
const JPEG: &str = "image/jpeg";

fn print_file(ipp: &mut Ipp, files: &taaj::files::Files, file: &str, o: &Options) -> Result<(), String> {
    let mut bytes = Vec::new();
    let mut too_big = false;
    files
        .read(file, |piece| {
            if bytes.len() + piece.len() > DOCUMENT_MAX {
                too_big = true;
            } else {
                bytes.extend_from_slice(piece);
            }
        })
        .map_err(|e| format!("{file}: {}", e.describe()))?;
    if too_big {
        return Err(format!("{file}: more than 64 MiB"));
    }
    let format = Format::of(&bytes).ok_or_else(|| format!("{file}: not a PDF, a PWG Raster file, a PNG or a JPEG"))?;
    let attributes = ipp.printer_attributes()?;
    let strings = |name: &str| -> Vec<String> { attributes.find(ipp::PRINTER, name).map(|a| a.strings().map(String::from).collect()).unwrap_or_default() };
    let formats = strings("document-format-supported");
    let takes = |mime: &str| formats.iter().any(|f| f.eq_ignore_ascii_case(mime));
    let (document, mime) = match format {
        Format::Pdf if takes(PDF) => (bytes, PDF),
        Format::Pdf => return Err(format!("{}: takes no PDF (it takes {}); turning PDF into pictures is not done here yet", ipp.printer.name, escape(formats.join(", ").as_bytes()))),
        Format::Raster if takes(PWG) => (bytes, PWG),
        Format::Jpeg if takes(JPEG) => (bytes, JPEG),
        Format::Raster => return Err(format!("{}: takes no PWG Raster", ipp.printer.name)),
        Format::Jpeg | Format::Png if takes(PWG) => (to_raster(&bytes, &attributes)?, PWG),
        Format::Jpeg | Format::Png => return Err(format!("{}: takes neither this picture's format nor PWG Raster (it takes {})", ipp.printer.name, escape(formats.join(", ").as_bytes()))),
    };
    if document.len() > DOCUMENT_MAX {
        return Err(String::from("the document as sent would be more than 64 MiB"));
    }
    let mut request = ipp.request(ipp::PRINT_JOB);
    request.add(ipp::OPERATION, Attribute::new("requesting-user-name", alloc::vec![Value::text(ipp::NAME, o.user.as_deref().unwrap_or("taaj"))]));
    request.add(ipp::OPERATION, Attribute::new("job-name", alloc::vec![Value::text(ipp::NAME, o.title.as_deref().unwrap_or("document"))]));
    request.add(ipp::OPERATION, Attribute::new("document-format", alloc::vec![Value::text(ipp::MIME, mime)]));
    if o.copies > 1 {
        request.add(ipp::JOB, Attribute::new("copies", alloc::vec![Value::Integer(o.copies as i32)]));
    }
    if let Some(sides) = o.sides {
        request.add(ipp::JOB, Attribute::new("sides", alloc::vec![Value::text(ipp::KEYWORD, sides)]));
    }
    println!("sending {} bytes ({mime}) to {}", document.len(), ipp.printer.name);
    let answer = ipp.exchange(&request, document)?;
    let job = answer.find(ipp::JOB, "job-id").and_then(|a| a.values.first()).and_then(Value::as_integer).ok_or("the printer gave no job number")?;
    println!("job {job} at {}", ipp.printer.name);
    // Followed until it ends, or a minute.
    let until = taaj::ticks() + FOLLOW_SECONDS * abi::TICKS_PER_SECOND;
    let mut said = 0;
    loop {
        let mut ask = ipp.request(ipp::GET_JOB_ATTRIBUTES);
        ask.add(ipp::OPERATION, Attribute::new("job-id", alloc::vec![Value::Integer(job)]));
        let state = ipp.exchange(&ask, Vec::new()).ok().and_then(|a| a.find(ipp::JOB, "job-state").and_then(|s| s.values.first()).and_then(Value::as_integer));
        if let Some(state) = state.filter(|&s| s != said) {
            println!("job {job}: {}", ipp::job_state_name(state));
            said = state;
            if ipp::job_ended(state) {
                return if state == ipp::JOB_COMPLETED { Ok(()) } else { Err(format!("job {job} {}", ipp::job_state_name(state))) };
            }
        }
        if taaj::ticks() >= until {
            println!("job {job}: still not ended after {FOLLOW_SECONDS} s (print -j {job} asks again)");
            return Ok(());
        }
        taaj::sleep(abi::TICKS_PER_SECOND);
    }
}

/// A PNG or JPEG as one page of PWG Raster: at a resolution the printer
/// takes (300 dpi if it can), sRGB if it prints colour else sGray, fitted
/// to its default medium (A4 or Letter) and centred - built a line at a
/// time from the decoded picture.
fn to_raster(bytes: &[u8], attributes: &Message) -> Result<Vec<u8>, String> {
    // 16 megapixels at most (64 MiB decoded): a phone's photo.
    let picture = image::decode(bytes, image::Limits { side: 16384, pixels: 16 << 20 }).map_err(|e| format!("the picture cannot be read: {e:?}"))?;
    let printer = |name: &str| attributes.find(ipp::PRINTER, name);
    let dpi = printer("pwg-raster-document-resolution-supported")
        .map(|a| a.values.iter().filter_map(|v| if let Value::Resolution(x, y, 3) = v { Some((*x, *y)) } else { None }).collect::<Vec<_>>())
        .unwrap_or_default();
    let dpi = dpi.iter().copied().find(|&(x, y)| x == 300 && y == 300).or_else(|| dpi.iter().copied().filter(|&(x, y)| x == y && x <= 600).max()).unwrap_or((300, 300));
    let dpi = (dpi.0.clamp(72, 600) as u32, dpi.1.clamp(72, 600) as u32);
    let types: Vec<&str> = printer("pwg-raster-document-type-supported").map(|a| a.strings().collect()).unwrap_or_default();
    let colour = printer("color-supported").and_then(|a| a.values.first()).is_some_and(|v| *v == Value::Boolean(true)) && types.contains(&"srgb_8");
    if !colour && !types.is_empty() && !types.contains(&"sgray_8") {
        return Err(String::from("the printer takes neither srgb_8 nor sgray_8 raster"));
    }
    let medium = printer("media-default").and_then(|a| a.values.first()).and_then(Value::as_str).unwrap_or("iso_a4_210x297mm");
    let medium = if raster::media_points(medium).is_some() { medium } else { "iso_a4_210x297mm" };
    let points = raster::media_points(medium).unwrap_or((595, 842));
    let width = points.0 * dpi.0 / 72;
    let height = points.1 * dpi.1 / 72;
    // A quarter inch kept clear all round: most printers cannot print
    // to the edge.
    let margin = (dpi.0 / 4, dpi.1 / 4);
    let (area_w, area_h) = (width - 2 * margin.0, height - 2 * margin.1);
    let scale_w = u64::from(area_w) * u64::from(picture.height);
    let scale_h = u64::from(area_h) * u64::from(picture.width);
    let (drawn_w, drawn_h) = if scale_w <= scale_h {
        (area_w, (u64::from(area_w) * u64::from(picture.height) / u64::from(picture.width.max(1))) as u32)
    } else {
        ((u64::from(area_h) * u64::from(picture.width) / u64::from(picture.height.max(1))) as u32, area_h)
    };
    let left = (width - drawn_w) / 2;
    let top = (height - drawn_h) / 2;
    let color_space = if colour { SRGB } else { SGRAY };
    let page = Page { width, height, dpi, color_space, size_points: points, size_name: String::from(medium), pixels: Vec::new() };
    let channels = page.channels();
    let mut out = raster::start();
    let mut writer = PageWriter::start(&page, 1, &mut out);
    let white = alloc::vec![255u8; width as usize * channels];
    let mut line = white.clone();
    for y in 0..height {
        if y < top || y >= top + drawn_h {
            writer.line(&white, &mut out);
            continue;
        }
        line.copy_from_slice(&white);
        let source_y = (u64::from(y - top) * u64::from(picture.height) / u64::from(drawn_h.max(1))).min(u64::from(picture.height) - 1) as usize;
        for x in 0..drawn_w {
            let source_x = (u64::from(x) * u64::from(picture.width) / u64::from(drawn_w.max(1))).min(u64::from(picture.width) - 1) as usize;
            let [r, g, b, a] = picture.pixels[source_y * picture.width as usize + source_x];
            // Over white, by its alpha.
            let over = |c: u8| ((u16::from(c) * u16::from(a) + 255 * (255 - u16::from(a))) / 255) as u8;
            let (r, g, b) = (over(r), over(g), over(b));
            let at = (left + x) as usize * channels;
            if colour {
                line[at..at + 3].copy_from_slice(&[r, g, b]);
            } else {
                line[at] = ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8;
            }
        }
        writer.line(&line, &mut out);
        if out.len() > DOCUMENT_MAX {
            return Err(String::from("the picture as raster would be more than 64 MiB"));
        }
    }
    writer.finish(&mut out);
    Ok(out)
}
