//! A client that keeps its connections and its cookies (K235).
//!
//! - **Keep-alive** (RFC 9112, 9.3): after an answer whose end its
//!   framing says (`Reader::reusable`), the connection is kept for the
//!   next request to the same scheme, host and port. A kept connection
//!   the server has closed meanwhile shows as one that ends before the
//!   first byte of the answer: a GET or HEAD is then sent once more, on
//!   a new connection. A POST is never sent on a kept connection, so it
//!   is never sent twice: a server may have acted on the first.
//! - **Cookies:** every request carries the jar's Cookie header for its
//!   address, and every answer's Set-Cookie goes into the jar - those of
//!   a redirect too, before the redirect is followed.
//! - **Redirects:** followed up to `REDIRECTS_MAX`, the request changed
//!   as `redirect::follow` says; Location is joined to the address by
//!   the caller's `join` (the URL rules are `html::url`'s, not this
//!   crate's).
//!
//! The bytes go through a `Connector`: TCP and TLS in TheTaaJ, a server
//! in memory in the tests.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use cookies::{Context, Jar, Site};

use crate::redirect;
use crate::request::{self, Method, Request};
use crate::response::{self, Reader, Response, REDIRECTS_MAX};

/// Where a request goes: the scheme (secure: HTTPS), host, port, and
/// the path and query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub target: String,
}

impl Address {
    /// The Host header: the name, and the port if it is not the
    /// scheme's own.
    pub fn host_header(&self) -> String {
        if self.port == self.default_port() {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    fn default_port(&self) -> u16 {
        if self.secure {
            443
        } else {
            80
        }
    }

    /// The path without its query, as cookies match it.
    pub fn path(&self) -> &str {
        self.target.split(['?', '#']).next().unwrap_or("/")
    }

    fn origin(&self) -> (bool, String, u16) {
        (self.secure, self.host.to_ascii_lowercase(), self.port)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}{}", if self.secure { "https" } else { "http" }, self.host_header(), self.target)
    }
}

/// A connection's bytes, both ways.
pub trait Connection {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Bytes into `buffer`: Ok(Some(n)), Ok(Some(0)) if the other side
    /// has closed, Ok(None) if nothing came by `deadline` (ticks of the
    /// caller's clock, which only the connection reads).
    fn receive(&mut self, buffer: &mut [u8], deadline: u64) -> Result<Option<usize>, String>;
}

/// What makes connections.
pub trait Connector {
    type Conn: Connection;
    fn connect(&mut self, to: &Address, deadline: u64) -> Result<Self::Conn, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Request(request::Error),
    Connect(String),
    /// The connection failed while the request or answer was under way.
    Lost(String),
    /// Nothing came by the deadline.
    Timeout,
    Answer(response::Error),
    /// More than REDIRECTS_MAX redirects.
    Redirects,
    /// A Location the caller cannot join to the address.
    Location(String),
    /// A streaming caller's sink refused a piece of the body (K260).
    Stopped(String),
}

impl Error {
    pub fn describe(&self) -> String {
        match self {
            Error::Request(error) => error.describe(),
            Error::Connect(why) | Error::Lost(why) => why.clone(),
            Error::Timeout => String::from("no answer in time"),
            Error::Answer(error) => String::from(error.describe()),
            Error::Redirects => format!("more than {REDIRECTS_MAX} redirects"),
            Error::Location(location) => format!("a redirect to {location}, which it cannot fetch"),
            Error::Stopped(why) => why.clone(),
        }
    }
}

/// How an exchange ended, before it is an answer or an error.
enum Ended {
    Whole,
    Closed,
    Lost(String),
    Timeout,
    Answer(response::Error),
    Stopped(String),
}

/// Where a streamed answer's body goes as it comes (K260: git's packs,
/// which may be far larger than memory should hold).
pub struct Stream<'a> {
    /// Each piece of the body, with the answer's status. An Err ends the
    /// exchange (the connection is not kept).
    pub sink: &'a mut dyn FnMut(u16, &[u8]) -> Result<(), String>,
    /// The deadline renewed after each piece: a long download is given
    /// up when the server goes quiet, not when it takes long.
    pub renew: &'a dyn Fn() -> u64,
}

/// Bytes read from a connection at a time.
const PIECE: usize = 16 << 10;

pub struct Client<C: Connector> {
    pub connector: C,
    pub jar: Jar,
    /// Connections kept, oldest first, each for its scheme, host and port.
    idle: Vec<((bool, String, u16), C::Conn)>,
    /// The most connections kept at once.
    pub idle_max: usize,
    /// Connections made, and requests sent on a kept one: for the log,
    /// and the tests.
    pub opened: u64,
    pub reused: u64,
}

impl<C: Connector> Client<C> {
    pub fn new(connector: C) -> Client<C> {
        Client { connector, jar: Jar::new(), idle: Vec::new(), idle_max: 4, opened: 0, reused: 0 }
    }

    /// Every kept connection closed (dropped).
    pub fn forget_connections(&mut self) {
        self.idle.clear();
    }

    /// How many connections are kept now.
    pub fn kept(&self) -> usize {
        self.idle.len()
    }

    /// `request` sent to `to`, its redirects followed: where it ended,
    /// and the answer (its body at most `most` bytes). `now` is the time
    /// for the cookies (seconds since 1970); `deadline` ends every
    /// exchange's wait. `log` is told each redirect.
    #[allow(clippy::too_many_arguments)]
    pub fn fetch(
        &mut self,
        mut to: Address,
        mut request: Request,
        most: usize,
        mut context: Context,
        deadline: u64,
        now: i64,
        join: &dyn Fn(&Address, &str) -> Option<Address>,
        log: &mut dyn FnMut(&str),
    ) -> Result<(Address, Response), Error> {
        for _ in 0..=REDIRECTS_MAX {
            let answer = self.exchange(&to, &request, most, context, deadline, now)?;
            let Some(location) = answer.location() else { return Ok((to, answer)) };
            let next = join(&to, location).ok_or_else(|| Error::Location(String::from(location)))?;
            let Some(mut again) = redirect::follow(&request, answer.status, &next.target) else { return Ok((to, answer)) };
            log(&format!("{to} redirects ({}) to {next}", answer.status));
            // A login is for the origin it was given to: not sent on to
            // another host or port, nor from HTTPS to plain HTTP (git-login-1,
            // as curl does - a redirect must not hand it to whoever the
            // Location names).
            if next.origin() != to.origin() {
                again.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
            }
            // Led to another host: as far as its cookies can tell, the
            // request comes from another site (RFC 6265bis, 5.2.1: a
            // redirect chain is as cross-site as its most).
            if next.host != to.host && context == Context::SameSite {
                context = if again.method == Method::Post { Context::CrossSite } else { Context::CrossSiteNavigation };
            }
            to = next;
            request = again;
        }
        Err(Error::Redirects)
    }

    /// One request and its answer, no redirect followed.
    pub fn exchange(&mut self, to: &Address, request: &Request, most: usize, context: Context, deadline: u64, now: i64) -> Result<Response, Error> {
        self.exchange_into(to, request, most, context, deadline, now, None)
    }

    /// The same, the body handed to `stream` as it comes instead of
    /// kept: the answer returned has its status and headers, and an
    /// empty body. No length limit - the sink decides. A kept
    /// connection the server had closed is tried again only if nothing
    /// had come, so the sink never sees a piece twice.
    pub fn exchange_streaming(&mut self, to: &Address, request: &Request, context: Context, deadline: u64, now: i64, stream: &mut Stream) -> Result<Response, Error> {
        self.exchange_into(to, request, usize::MAX, context, deadline, now, Some(stream))
    }

    #[allow(clippy::too_many_arguments)]
    fn exchange_into(&mut self, to: &Address, request: &Request, most: usize, context: Context, deadline: u64, now: i64, mut stream: Option<&mut Stream>) -> Result<Response, Error> {
        let site = Site { host: &to.host, path: to.path(), secure: to.secure };
        let cookie = self.jar.header(&site, context, now);
        let bytes = request.encode(&to.host_header(), cookie.as_deref(), true).map_err(Error::Request)?;
        let origin = to.origin();
        // A kept connection for a request that may be sent twice, and
        // only on the first try.
        let mut may_keep = request.method.idempotent();
        loop {
            let kept = if may_keep { self.idle.iter().position(|(o, _)| *o == origin).map(|at| self.idle.remove(at).1) } else { None };
            let was_kept = kept.is_some();
            let mut connection = match kept {
                Some(connection) => {
                    self.reused += 1;
                    connection
                }
                None => {
                    let connection = self.connector.connect(to, deadline).map_err(Error::Connect)?;
                    self.opened += 1;
                    connection
                }
            };
            let mut reader = if request.method == Method::Head { Reader::for_head() } else { Reader::new(most) };
            let mut heard = false;
            let ended = run(&mut connection, &bytes, &mut reader, &mut heard, deadline, stream.as_deref_mut());
            // A kept connection the server had closed: once more, new.
            if was_kept && !heard && matches!(ended, Ended::Closed | Ended::Lost(_)) {
                may_keep = false;
                continue;
            }
            let reusable = matches!(ended, Ended::Whole) && reader.reusable();
            let answer = match ended {
                Ended::Whole | Ended::Closed => reader.finish().map_err(Error::Answer)?,
                Ended::Lost(why) => return Err(Error::Lost(why)),
                Ended::Timeout => return Err(Error::Timeout),
                Ended::Answer(error) => return Err(Error::Answer(error)),
                Ended::Stopped(why) => return Err(Error::Stopped(why)),
            };
            if reusable {
                self.keep(origin, connection);
            }
            for line in answer.set_cookies() {
                let _ = self.jar.store(&site, context, line, now);
            }
            return Ok(answer);
        }
    }

    fn keep(&mut self, origin: (bool, String, u16), connection: C::Conn) {
        self.idle.retain(|(o, _)| *o != origin);
        self.idle.push((origin, connection));
        while self.idle.len() > self.idle_max {
            self.idle.remove(0);
        }
    }
}

fn run<T: Connection>(connection: &mut T, bytes: &[u8], reader: &mut Reader, heard: &mut bool, mut deadline: u64, mut stream: Option<&mut Stream>) -> Ended {
    if let Err(why) = connection.send(bytes) {
        return Ended::Lost(why);
    }
    let mut buffer = alloc::vec![0u8; PIECE];
    loop {
        match connection.receive(&mut buffer, deadline) {
            Ok(Some(0)) => {
                // An answer that ends when the connection does: its last
                // piece, to the sink.
                if let Some(stream) = stream.as_deref_mut() {
                    if let Err(why) = hand_on(reader, stream) {
                        return Ended::Stopped(why);
                    }
                }
                return Ended::Closed;
            }
            Ok(Some(n)) => {
                *heard = true;
                let pushed = reader.push(&buffer[..n]);
                if let Some(stream) = stream.as_deref_mut() {
                    if let Err(why) = hand_on(reader, stream) {
                        return Ended::Stopped(why);
                    }
                    deadline = (stream.renew)();
                }
                match pushed {
                    Ok(true) => return Ended::Whole,
                    Ok(false) => {}
                    Err(error) => return Ended::Answer(error),
                }
            }
            Ok(None) => return Ended::Timeout,
            Err(why) => return Ended::Lost(why),
        }
    }
}

/// The body read so far, to a streaming caller's sink.
fn hand_on(reader: &mut Reader, stream: &mut Stream) -> Result<(), String> {
    let Some(status) = reader.status() else { return Ok(()) };
    let piece = reader.take_body();
    if piece.is_empty() {
        return Ok(());
    }
    (stream.sink)(status, &piece)
}

#[cfg(test)]
mod tests;
