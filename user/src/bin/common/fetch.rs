//! Fetching over HTTP and HTTPS (browse-3, K235): through the `http`
//! crate's client, which keeps a connection to each server for the next
//! request (a page's sheets and pictures go over the page's), carries
//! the session's cookies (the `cookies` crate's jar: kept in memory,
//! gone when browse ends - its files are read-only), sends forms by POST
//! as well as GET, and follows redirects as the RFC says (a POST
//! answered by 303 is fetched again by GET).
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

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{OnceCell, RefCell};

use cookies::Context;
use html::url::{Scheme, Url};
use http::client::{Address, Client, Connection, Connector};
use http::{Request, Response};
use taaj::files::{Files, Kind};
use taaj::net::{Ipv4, Net, TcpStream};
use tls::{Anchors, ClientConfig, Trust, CLIENT_RANDOM};

/// How long one exchange may take, connecting to the last byte: ten
/// seconds - a server slower than that is taken as gone.
pub const TIMEOUT: u64 = 10 * abi::TICKS_PER_SECOND;

/// Bytes read from the connection at a time.
const PIECE: usize = 16 << 10;

/// Where the trusted certificates are, and the names file.
const TRUST: &str = "/etc/tls";
const HOSTS: &str = "/etc/hosts";

/// What browse asks for: a page or what a page uses, as a GET or a
/// form's POST.
pub struct Ask {
    /// The longest body taken.
    pub most: usize,
    /// A POST's body and its type; None: a GET.
    pub post: Option<(&'static str, Vec<u8>)>,
    /// How the request comes about, for the cookies' SameSite.
    pub context: Context,
}

pub struct Fetcher {
    client: RefCell<Client<Network>>,
}

/// The connector the client is given: TCP, and TLS over it.
struct Network {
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
        Fetcher { client: RefCell::new(Client::new(Network { net: OnceCell::new(), hosts, anchors })) }
    }

    /// How many names and trusted certificates it has, for the log.
    pub fn known(&self) -> (usize, usize) {
        let client = self.client.borrow();
        (client.connector.hosts.len(), client.connector.anchors.len())
    }

    /// Connections made so far, requests sent on a kept one, and the
    /// cookies held: for the log.
    pub fn counts(&self) -> (u64, u64, usize) {
        let client = self.client.borrow();
        (client.opened, client.reused, client.jar.len())
    }

    /// `url`'s answer, redirects followed (at most
    /// `http::response::REDIRECTS_MAX`); the address it ended at with
    /// it. `log` is told each redirect.
    pub fn fetch(&self, url: Url, ask: Ask, log: &mut dyn FnMut(&str)) -> Result<(Url, Response), String> {
        let to = Address { secure: url.scheme == Scheme::Https, host: url.host.clone(), port: url.port, target: url.target.clone() };
        let request = match ask.post {
            Some((kind, body)) => Request::post(&url.target, kind, body),
            None => Request::get(&url.target),
        };
        let request = request.with("User-Agent", "TheTaaJ-browse/4").with("Accept", "text/html, text/css, image/png, image/jpeg, */*;q=0.5");
        let deadline = taaj::ticks() + TIMEOUT;
        let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
        let join = |from: &Address, location: &str| {
            let base = Url::parse(&format!("{from}"))?;
            let next = base.join(location)?;
            Some(Address { secure: next.scheme == Scheme::Https, host: next.host, port: next.port, target: next.target })
        };
        let (at, answer) = self.client.borrow_mut().fetch(to, request, ask.most, ask.context, deadline, now, &join, log).map_err(|e| match e {
            http::Error::Timeout => format!("no answer in {} seconds", TIMEOUT / abi::TICKS_PER_SECOND),
            e => e.describe(),
        })?;
        let at = Url::parse(&format!("{at}")).ok_or_else(|| format!("{at}: an address it cannot read back"))?;
        Ok((at, answer))
    }
}

impl Network {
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

    /// TLS 1.3 begun on `stream` with the server `name`, up to the end
    /// of the handshake.
    fn secure(&self, stream: &mut TcpStream, name: &str, deadline: u64) -> Result<Box<tls::Connection<crypto::Audited>>, String> {
        if self.anchors.is_empty() {
            return Err(format!("no certificate this machine trusts ({TRUST})"));
        }
        let anchors = Anchors::new(self.anchors.clone()).map_err(|_| format!("a certificate in {TRUST} it cannot trust (Ed25519, DER)"))?;
        let mut random = [0u8; CLIENT_RANDOM];
        taaj::random(&mut random).map_err(|_| "no random numbers from the kernel")?;
        let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
        let config = ClientConfig { name: String::from(name), trust: Trust::Anchors(anchors), now, random };
        let mut tls = Box::new(tls::Connection::<crypto::Audited>::client(config).ok_or("not a name a certificate can have")?);
        let mut buffer = alloc::vec![0u8; PIECE];
        loop {
            let out = tls.take_output();
            if !out.is_empty() {
                stream.write(&out).map_err(|e| String::from(e.describe()))?;
            }
            if tls.is_connected() {
                return Ok(tls);
            }
            match stream.read_until(&mut buffer, deadline) {
                Ok(Some(0)) => return Err(String::from("the server closed the connection during TLS's handshake")),
                Ok(Some(n)) => {
                    if let Err(error) = tls.receive(&buffer[..n]) {
                        let _ = stream.write(&tls.take_output());
                        return Err(refused(error));
                    }
                }
                Ok(None) => return Err(format!("no answer in {} seconds", TIMEOUT / abi::TICKS_PER_SECOND)),
                Err(error) => return Err(String::from(error.describe())),
            }
        }
    }
}

fn refused(error: tls::Error) -> String {
    match error {
        tls::Error::Sent(alert) => format!("TLS refused: {}", alert.describe()),
        tls::Error::Received(code) => format!("the server ended TLS: alert {code}"),
        other => format!("TLS: {other:?}"),
    }
}

impl Connector for Network {
    type Conn = Link;

    fn connect(&mut self, to: &Address, deadline: u64) -> Result<Link, String> {
        let net = self.net.get_or_init(Net::find).as_ref().ok_or("no network for this program")?;
        let address = self.address(net, &to.host)?;
        let mut stream = net.tcp_connect(address, to.port).map_err(|e| format!("{}:{}: {}", to.host, to.port, e.describe()))?;
        if !to.secure {
            return Ok(Link { stream, tls: None, raw: Vec::new() });
        }
        let tls = self.secure(&mut stream, &to.host, deadline)?;
        Ok(Link { stream, tls: Some(tls), raw: alloc::vec![0u8; PIECE] })
    }
}

/// A connection to a server: TCP, and TLS over it for HTTPS.
struct Link {
    stream: TcpStream,
    tls: Option<Box<tls::Connection<crypto::Audited>>>,
    /// TLS's records as they come, before they are opened.
    raw: Vec<u8>,
}

impl Connection for Link {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        match &mut self.tls {
            None => self.stream.write(bytes).map_err(|e| String::from(e.describe())),
            Some(tls) => {
                tls.write(bytes).map_err(|e| format!("TLS: {e:?}"))?;
                self.stream.write(&tls.take_output()).map_err(|e| String::from(e.describe()))
            }
        }
    }

    fn receive(&mut self, buffer: &mut [u8], deadline: u64) -> Result<Option<usize>, String> {
        let Some(tls) = &mut self.tls else {
            return self.stream.read_until(buffer, deadline).map_err(|e| String::from(e.describe()));
        };
        loop {
            let n = tls.read(buffer);
            if n > 0 {
                return Ok(Some(n));
            }
            if tls.peer_closed() {
                return Ok(Some(0));
            }
            match self.stream.read_until(&mut self.raw, deadline) {
                Ok(Some(0)) => return Ok(Some(0)),
                Ok(Some(n)) => {
                    let received = tls.receive(&self.raw[..n]);
                    // What TLS has to say back (an alert, a key update).
                    let out = tls.take_output();
                    if !out.is_empty() {
                        let _ = self.stream.write(&out);
                    }
                    received.map_err(refused)?;
                }
                Ok(None) => return Ok(None),
                Err(error) => return Err(String::from(error.describe())),
            }
        }
    }
}

impl Drop for Link {
    /// TLS ended as it should be (close_notify), so the server can tell
    /// a closed connection from a cut one.
    fn drop(&mut self) {
        if let Some(tls) = &mut self.tls {
            tls.close();
            let _ = self.stream.write(&tls.take_output());
        }
    }
}
