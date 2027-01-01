//! Connections for the `http` crate's client (K235, K260): the network
//! service's TCP (`taaj::net`), as `tlsget`'s is, and for HTTPS the
//! `tls` crate's TLS 1.3 over it, the server's chain checked up to an
//! anchor this machine trusts - the DER certificates in `/etc/tls`: the
//! public web's roots (Mozilla's, put on a disk by tools/put-roots.sh,
//! https-roots-1), and any a user adds. Chains of Ed25519, ECDSA on P-256
//! and P-384, and RSA (tls-2). Shared by `browse` and `git-remote-http`.
//!
//! Names: `/etc/hosts` first (ADDRESS NAME...), then the name server
//! (`Net::resolve`). The system's resolver has no hosts file yet; this
//! one is these programs' own until it does (mailbox, browse-3).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::OnceCell;

use http::client::{Address, Connection, Connector};
use taaj::files::{Files, Kind};
use taaj::net::{Ipv4, Net, TcpStream};
use tls::{Anchors, ClientConfig, Trust, CLIENT_RANDOM};

/// Bytes read from the connection at a time.
const PIECE: usize = 16 << 10;

/// Where the trusted certificates are, and the names file.
const TRUST: &str = "/etc/tls";
const HOSTS: &str = "/etc/hosts";

/// The connector an `http::Client` is given: TCP, and TLS over it.
pub struct Network {
    /// Found when first needed: a page on the disk never asks for it.
    net: OnceCell<Option<Net>>,
    hosts: Vec<(String, Ipv4)>,
    anchors: Vec<Vec<u8>>,
    /// Files in /etc/tls left out: not a certificate the crate reads.
    unread: usize,
    /// Where the anchors came from, for what is said when none serves:
    /// /etc/tls, or the file `trust_only` was given.
    from: String,
}

impl Network {
    /// Its names (/etc/hosts) and trusted certificates (/etc/tls/*.der),
    /// read from `files`; the network service found when first needed.
    pub fn new(files: &Files) -> Network {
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
        // Each one read here, and one the crate cannot read left out:
        // `Anchors::new` refuses a set with any such, and one file (a
        // P-521 root, say) must not take away every other's trust.
        let mut anchors = Vec::new();
        let mut unread = 0;
        for name in names {
            let mut der = Vec::new();
            if files.read(&name, |piece| der.extend_from_slice(piece)).is_ok() && tls::x509::Certificate::parse(&der).is_ok() {
                anchors.push(der);
            } else {
                unread += 1;
            }
        }
        Network { net: OnceCell::new(), hosts, anchors, unread, from: String::from(TRUST) }
    }

    /// These certificates trusted in place of /etc/tls's (git's
    /// `http.sslCAInfo`, k261-rest-1), `from` naming them. Refused - and
    /// nothing changed - if there are none, or if any is one the TLS code
    /// cannot read: a file named for trust is used whole or not at all.
    #[allow(dead_code)]
    pub fn trust_only(&mut self, from: &str, anchors: Vec<Vec<u8>>) -> Result<(), String> {
        if anchors.is_empty() {
            return Err(format!("{from}: no certificate in it"));
        }
        if anchors.iter().any(|der| tls::x509::Certificate::parse(der).is_err()) || Anchors::new(anchors.clone()).is_err() {
            return Err(format!("{from}: a certificate it cannot read"));
        }
        self.anchors = anchors;
        self.unread = 0;
        self.from = String::from(from);
        Ok(())
    }

    /// How many names and trusted certificates it has, and how many
    /// files in /etc/tls it left out, for a log (browse's;
    /// git-remote-http says nothing until something fails).
    #[allow(dead_code)]
    pub fn known(&self) -> (usize, usize, usize) {
        (self.hosts.len(), self.anchors.len(), self.unread)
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

    /// TLS 1.3 begun on `stream` with the server `name`, up to the end
    /// of the handshake.
    fn secure(&self, stream: &mut TcpStream, name: &str, deadline: u64) -> Result<Box<tls::Connection<crypto::Chosen>>, String> {
        if self.anchors.is_empty() {
            return Err(format!("no certificate this machine trusts ({})", self.from));
        }
        let anchors = Anchors::new(self.anchors.clone()).map_err(|_| format!("a certificate in {} it cannot read", self.from))?;
        let mut random = [0u8; CLIENT_RANDOM];
        taaj::random(&mut random).map_err(|_| "no random numbers from the kernel")?;
        let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
        let config = ClientConfig { name: String::from(name), trust: Trust::Anchors(anchors), now, random };
        let mut tls = Box::new(tls::Connection::<crypto::Chosen>::client(config).ok_or("not a name a certificate can have")?);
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
                Ok(None) => return Err(String::from("no answer during TLS's handshake")),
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
pub struct Link {
    stream: TcpStream,
    tls: Option<Box<tls::Connection<crypto::Chosen>>>,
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
