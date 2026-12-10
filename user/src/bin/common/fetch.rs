//! Fetching over HTTP and HTTPS (browse-3): one GET, its answer read
//! by `net::http::client` within a size and a time, redirects followed.
//!
//! The connection is the network service's TCP (`taaj::net`), as
//! `tlsget`'s is; HTTPS is the `tls` crate's TLS 1.3 over it, the
//! server's chain checked up to an anchor this machine trusts - the
//! DER certificates in `/etc/tls` (Ed25519 ones: what the crate checks
//! today, so a site of the public web, whose chains are RSA or ECDSA,
//! is refused, not trusted blindly).
//!
//! Names: `/etc/hosts` first (ADDRESS NAME...), then the name server
//! (`Net::resolve`). The system's resolver has no hosts file yet; this
//! one is browse's own until it does (mailbox, browse-3).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::OnceCell;

use html::url::{Scheme, Url};
use net::http::client::{self as http, Reader, Response};
use taaj::files::{Files, Kind};
use taaj::net::{Ipv4, Net, TcpStream};
use tls::{Anchors, ClientConfig, Connection, Trust, CLIENT_RANDOM};

/// How long one exchange may take, connecting to the last byte: ten
/// seconds - a server slower than that is taken as gone.
pub const TIMEOUT: u64 = 10 * abi::TICKS_PER_SECOND;

/// Bytes read from the connection at a time.
const PIECE: usize = 16 << 10;

/// Where the trusted certificates are, and the names file.
const TRUST: &str = "/etc/tls";
const HOSTS: &str = "/etc/hosts";

pub struct Fetcher {
    /// Found when first needed: a page on the disk never asks for it.
    net: OnceCell<Option<Net>>,
    hosts: Vec<(String, Ipv4)>,
    anchors: Vec<Vec<u8>>,
}

impl Fetcher {
    pub fn new(files: &Files) -> Fetcher {
        let mut hosts = Vec::new();
        let mut text = Vec::new();
        if files.read(HOSTS, |piece| text.extend_from_slice(piece)).is_ok() {
            for line in String::from_utf8_lossy(&text).lines() {
                let line = line.split('#').next().unwrap_or("");
                let mut words = line.split_whitespace();
                let Some(address) = words.next().and_then(Ipv4::parse) else { continue };
                for name in words {
                    hosts.push((name.to_ascii_lowercase(), address));
                }
            }
        }
        let mut names = Vec::new();
        let _ = files.list(TRUST, |name, kind, _| {
            if kind == Kind::File && name.ends_with(".der") {
                names.push(format!("{TRUST}/{name}"));
            }
        });
        let mut anchors = Vec::new();
        for name in names {
            let mut der = Vec::new();
            if files.read(&name, |piece| der.extend_from_slice(piece)).is_ok() {
                anchors.push(der);
            }
        }
        Fetcher { net: OnceCell::new(), hosts, anchors }
    }

    /// How many names and trusted certificates it has, for the log.
    pub fn known(&self) -> (usize, usize) {
        (self.hosts.len(), self.anchors.len())
    }

    /// `url`'s answer, redirects followed (at most
    /// `http::REDIRECTS_MAX`), its body at most `most` bytes; the address
    /// it ended at with it. `log` is told each redirect.
    pub fn fetch(&self, mut url: Url, most: usize, log: &mut dyn FnMut(&str)) -> Result<(Url, Response), String> {
        for _ in 0..=http::REDIRECTS_MAX {
            let answer = self.exchange(&url, most)?;
            if let Some(location) = answer.location() {
                let next = url.join(location).ok_or_else(|| format!("{url} redirects to {location}, which it cannot fetch"))?;
                log(&format!("{url} redirects ({}) to {next}", answer.status));
                url = next;
                continue;
            }
            return Ok((url, answer));
        }
        Err(format!("more than {} redirects", http::REDIRECTS_MAX))
    }

    fn address(&self, net: &Net, host: &str) -> Result<Ipv4, String> {
        if let Some(address) = Ipv4::parse(host) {
            return Ok(address);
        }
        if let Some((_, address)) = self.hosts.iter().find(|(name, _)| name == host) {
            return Ok(*address);
        }
        match net.resolve(host, None) {
            Ok(addresses) if !addresses.is_empty() => Ok(addresses[0]),
            _ => Err(format!("{host}: no such name")),
        }
    }

    /// One request and its answer.
    fn exchange(&self, url: &Url, most: usize) -> Result<Response, String> {
        let net = self.net.get_or_init(Net::find).as_ref().ok_or("no network for this program")?;
        let address = self.address(net, &url.host)?;
        let deadline = taaj::ticks() + TIMEOUT;
        let mut stream = net.tcp_connect(address, url.port).map_err(|e| format!("{}:{}: {}", url.host, url.port, e.describe()))?;
        let request = http::request(&url.host_header(), &url.target);
        let reader = Reader::new(most);
        match url.scheme {
            Scheme::Http => {
                stream.write(request.as_bytes()).map_err(|e| String::from(e.describe()))?;
                plain(&mut stream, reader, deadline)
            }
            Scheme::Https => self.secure(&mut stream, &url.host, request.as_bytes(), reader, deadline),
        }
    }

    fn secure(&self, stream: &mut TcpStream, name: &str, request: &[u8], mut reader: Reader, deadline: u64) -> Result<Response, String> {
        if self.anchors.is_empty() {
            return Err(format!("no certificate this machine trusts ({TRUST})"));
        }
        let anchors = Anchors::new(self.anchors.clone()).map_err(|_| format!("a certificate in {TRUST} it cannot trust (Ed25519, DER)"))?;
        let mut random = [0u8; CLIENT_RANDOM];
        taaj::random(&mut random).map_err(|_| "no random numbers from the kernel")?;
        let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
        let config = ClientConfig { name: String::from(name), trust: Trust::Anchors(anchors), now, random };
        let mut tls = Connection::<crypto::Audited>::client(config).ok_or("not a name a certificate can have")?;
        let mut asked = false;
        let mut buffer = alloc::vec![0u8; PIECE];
        loop {
            let out = tls.take_output();
            if !out.is_empty() {
                stream.write(&out).map_err(|e| e.describe())?;
            }
            if tls.is_connected() && !asked {
                asked = true;
                tls.write(request).map_err(|e| format!("{e:?}"))?;
                continue;
            }
            loop {
                let n = tls.read(&mut buffer);
                if n == 0 {
                    break;
                }
                if reader.push(&buffer[..n]).map_err(|e| e.describe())? {
                    tls.close();
                    let _ = stream.write(&tls.take_output());
                    return reader.finish().map_err(|e| String::from(e.describe()));
                }
            }
            if tls.peer_closed() {
                return reader.finish().map_err(|e| String::from(e.describe()));
            }
            match stream.read_until(&mut buffer, deadline) {
                Ok(Some(0)) => return reader.finish().map_err(|e| String::from(e.describe())),
                Ok(Some(n)) => {
                    if let Err(error) = tls.receive(&buffer[..n]) {
                        let _ = stream.write(&tls.take_output());
                        return Err(match error {
                            tls::Error::Sent(alert) => format!("TLS refused: {}", alert.describe()),
                            tls::Error::Received(code) => format!("the server ended TLS: alert {code}"),
                            other => format!("TLS: {other:?}"),
                        });
                    }
                }
                Ok(None) => return Err(format!("no answer in {} seconds", TIMEOUT / abi::TICKS_PER_SECOND)),
                Err(error) => return Err(String::from(error.describe())),
            }
        }
    }
}

fn plain(stream: &mut TcpStream, mut reader: Reader, deadline: u64) -> Result<Response, String> {
    let mut buffer = alloc::vec![0u8; PIECE];
    loop {
        match stream.read_until(&mut buffer, deadline) {
            Ok(Some(0)) => return reader.finish().map_err(|e| String::from(e.describe())),
            Ok(Some(n)) => {
                if reader.push(&buffer[..n]).map_err(|e| e.describe())? {
                    return reader.finish().map_err(|e| String::from(e.describe()));
                }
            }
            Ok(None) => return Err(format!("no answer in {} seconds", TIMEOUT / abi::TICKS_PER_SECOND)),
            Err(error) => return Err(String::from(error.describe())),
        }
    }
}
