//! `git-remote-http` and `git-remote-https` (K260): git's remote helper
//! for `http://` and `https://` repositories, so that git on TheTaaJ -
//! built without curl - clones, fetches and pushes over the network.
//! Git starts it as `git-remote-https NAME URL` and talks to it on its
//! standard input and output (gitremote-helpers).
//!
//! It offers one capability, `connect`: git then speaks its own protocol
//! to this program as it would to `git upload-pack` or `git
//! receive-pack` at the far end of an SSH connection, and this program
//! carries it over HTTP (the `gitwire` crate says how, and why
//! fetching is in protocol version 2):
//!
//! - fetching: `GET URL/info/refs?service=git-upload-pack` (asking for
//!   version 2), then each of git's requests up to its flush-pkt a
//!   `POST URL/git-upload-pack`, its answer handed back as it comes;
//! - pushing: `GET URL/info/refs?service=git-receive-pack`, then git's
//!   commands, and the pack after them up to the end of git's input,
//!   one `POST URL/git-receive-pack`, its answer handed back.
//!
//! The connections are the `http` crate's client over `connect.rs`
//! (TCP, TLS 1.3 trusting /etc/tls), one kept for the whole session.
//! Answers stream: a pack is never held whole here. What git sends is
//! (a push's pack is in memory until it is sent).
//!
//! Not yet: logging in (a server that answers 401 is refused with that
//! said; git's credential helpers are not asked), the dumb protocol, a
//! proxy. Git's rights are its own: what it starts, this included, has
//! the services git was given (git.manifest: `uses net` for this).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::connect::Network;
use cookies::Context;
use gitwire::Push;
use html::url::{Scheme, Url};
use http::client::{Address, Client, Stream};
use http::Request;
use taaj::eprintln;

/// How long the server may stay silent: connecting, or between two
/// pieces of an answer. A pack being made can take a while to start.
const QUIET: u64 = 60 * abi::TICKS_PER_SECOND;

/// The longest error page shown from the server.
const SHOWN_MAX: usize = 2048;

/// What git is told this is. Servers that speak the smart protocol only
/// to git (GitHub's do) look for "git/" first.
const AGENT: &str = "git/2.56.1 (TheTaaJ git-remote-http)";

const UPLOAD: &str = "git-upload-pack";
const RECEIVE: &str = "git-receive-pack";

pub fn main() -> i64 {
    let arguments = taaj::arguments();
    // `git-remote-https NAME URL`; a URL given straight to git
    // (`git clone https://...`) comes as both.
    let Some(url) = arguments.get(1).or(arguments.first()) else {
        eprintln!("usage: git-remote-http NAME URL (git starts it)");
        return 2;
    };
    let Some(url) = Url::parse(url) else {
        eprintln!("git-remote-http: {url}: not an http:// or https:// address it can use");
        return 128;
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("git-remote-http: started without the file service (/etc/hosts, /etc/tls)");
        return 128;
    };
    let mut remote = Remote {
        client: Client::new(Network::new(&files)),
        base: Address { secure: url.scheme == Scheme::Https, host: url.host.clone(), port: url.port, target: String::from(url.target.trim_end_matches('/')) },
        input: Input { stdin: taaj::input(), held: Vec::new() },
    };
    loop {
        let Some(line) = remote.input.line() else { return 0 };
        match line.as_str() {
            "capabilities" => write(b"connect\n\n"),
            "" => return 0,
            command => {
                let Some(service) = command.strip_prefix("connect ") else {
                    eprintln!("git-remote-http: git asked for \"{command}\", which this helper does not do");
                    return 128;
                };
                let done = match service {
                    UPLOAD => remote.fetch(),
                    RECEIVE => remote.push(),
                    other => Err(format!("{other}: not a service this helper carries")),
                };
                return match done {
                    Ok(()) => 0,
                    Err(why) => {
                        eprintln!("fatal: {}: {why}", remote.base);
                        128
                    }
                };
            }
        }
    }
}

/// Git's commands and conversation, as they come on standard input.
struct Input {
    stdin: taaj::Input,
    /// Read and not yet used.
    held: Vec<u8>,
}

impl Input {
    /// More bytes; false at the end of the input.
    fn fill(&mut self) -> bool {
        let mut piece = [0u8; 16 << 10];
        let n = self.stdin.read(&mut piece);
        self.held.extend_from_slice(&piece[..n]);
        n > 0
    }

    /// A command line of git's, without its newline; None at the end.
    fn line(&mut self) -> Option<String> {
        loop {
            if let Some(end) = self.held.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&self.held[..end]).into_owned();
                self.held.drain(..=end);
                return Some(line);
            }
            if !self.fill() {
                return None;
            }
        }
    }

    /// Git's next message, as long as `end` says it is once enough has
    /// come; None if the input ended before any of it did.
    fn message(&mut self, end: impl Fn(&[u8]) -> Result<Option<usize>, gitwire::Error>) -> Result<Option<Vec<u8>>, String> {
        loop {
            if let Some(n) = end(&self.held).map_err(|e| String::from(e.describe()))? {
                return Ok(Some(self.held.drain(..n).collect()));
            }
            if !self.fill() {
                return if self.held.is_empty() { Ok(None) } else { Err(String::from("git's input ended in the middle of a message")) };
            }
        }
    }

    /// Everything up to the end of the input.
    fn rest(&mut self) -> Vec<u8> {
        while self.fill() {}
        core::mem::take(&mut self.held)
    }
}

struct Remote {
    client: Client<Network>,
    /// The repository's address, without a "/" at its end.
    base: Address,
    input: Input,
}

impl Remote {
    fn at(&self, rest: &str) -> Address {
        Address { target: format!("{}{rest}", self.base.target), ..self.base.clone() }
    }

    /// The server's first message for `service`: its advertisement,
    /// following redirects (an http:// address moved to https://), the
    /// repository's address taken from where it ended.
    fn advertised(&mut self, service: &str, version2: bool) -> Result<Vec<u8>, String> {
        let query = format!("/info/refs?service={service}");
        let mut request = Request::get(&self.at(&query).target).with("User-Agent", AGENT).with("Cache-Control", "no-cache");
        if version2 {
            request = request.with("Git-Protocol", "version=2");
        }
        let join = |from: &Address, location: &str| {
            let next = Url::parse(&format!("{from}"))?.join(location)?;
            Some(Address { secure: next.scheme == Scheme::Https, host: next.host, port: next.port, target: next.target })
        };
        let mut log = |line: &str| eprintln!("git-remote-http: {line}");
        let deadline = taaj::ticks() + QUIET;
        let (at, answer) = self.client.fetch(self.at(&query), request, 64 << 20, Context::SameSite, deadline, now(), &join, &mut log).map_err(|e| e.describe())?;
        refused(answer.status, &answer.body)?;
        let Some(repository) = at.target.strip_suffix(query.as_str()) else {
            return Err(format!("redirected to {at}, which is not a repository's refs"));
        };
        self.base = Address { target: String::from(repository), ..at.clone() };
        if answer.media_type().as_deref() != Some(format!("application/x-{service}-advertisement").as_str()) {
            return Err(String::from(gitwire::Error::NotSmart.describe()));
        }
        Ok(gitwire::advertisement(&answer.body, service).map_err(|e| String::from(e.describe()))?.to_vec())
    }

    /// `body` POSTed to `service`, the answer streamed to git.
    fn post(&mut self, service: &str, body: Vec<u8>) -> Result<(), String> {
        let request = Request::post(&self.at(&format!("/{service}")).target, if service == UPLOAD { "application/x-git-upload-pack-request" } else { "application/x-git-receive-pack-request" }, body)
            .with("User-Agent", AGENT)
            .with("Accept", if service == UPLOAD { "application/x-git-upload-pack-result" } else { "application/x-git-receive-pack-result" });
        let request = if service == UPLOAD { request.with("Git-Protocol", "version=2") } else { request };
        // An error's page kept to be shown, not handed to git as if it
        // were the protocol.
        let mut shown = Vec::new();
        let mut sink = |status: u16, piece: &[u8]| {
            if status == 200 {
                write(piece);
            } else if shown.len() < SHOWN_MAX {
                shown.extend_from_slice(&piece[..piece.len().min(SHOWN_MAX - shown.len())]);
            }
            Ok(())
        };
        let renew = || taaj::ticks() + QUIET;
        let mut stream = Stream { sink: &mut sink, renew: &renew };
        let to = self.at(&format!("/{service}"));
        let answer = self.client.exchange_streaming(&to, &request, Context::SameSite, taaj::ticks() + QUIET, now(), &mut stream).map_err(|e| e.describe())?;
        refused(answer.status, &shown)?;
        Ok(())
    }

    /// `connect git-upload-pack`: version 2's requests, one POST each.
    fn fetch(&mut self) -> Result<(), String> {
        let first = self.advertised(UPLOAD, true)?;
        if !gitwire::is_v2(&first) {
            return Err(String::from(gitwire::Error::NotV2.describe()));
        }
        write(b"\n");
        write(&first);
        loop {
            let Some(request) = self.input.message(gitwire::v2_request_end)? else { return Ok(()) };
            // A flush-pkt alone: git is done (it sends one as it closes).
            if request == b"0000" {
                continue;
            }
            self.post(UPLOAD, request)?;
        }
    }

    /// `connect git-receive-pack`: the commands, the pack after them if
    /// there is one, and the report back - one POST.
    fn push(&mut self) -> Result<(), String> {
        let first = self.advertised(RECEIVE, false)?;
        write(b"\n");
        write(&first);
        let Some(commands) = self.input.message(|bytes| {
            gitwire::push_request(bytes).map(|p| {
                p.map(|p| match p {
                    Push::Whole(n) | Push::PackFollows(n) => n,
                })
            })
        })?
        else {
            return Ok(());
        };
        let pack = matches!(gitwire::push_request(&commands), Ok(Some(Push::PackFollows(_))));
        // Nothing to push: git sent a flush-pkt alone, and waits for
        // nothing.
        if commands == b"0000" {
            return Ok(());
        }
        let mut push = commands;
        if pack {
            push.extend_from_slice(&self.input.rest());
        }
        self.post(RECEIVE, push)
    }
}

/// An answer that is not 200, said in words.
fn refused(status: u16, body: &[u8]) -> Result<(), String> {
    let words = match status {
        200 => return Ok(()),
        401 => String::from("the server asks to log in (HTTP 401); logging in is not supported yet"),
        403 => String::from("the server refuses (HTTP 403)"),
        404 => String::from("no repository there (HTTP 404)"),
        status => format!("the server answered HTTP {status}"),
    };
    let text = String::from_utf8_lossy(&body[..body.len().min(SHOWN_MAX)]);
    let text = text.trim();
    Err(if text.is_empty() || text.contains('<') { words } else { format!("{words}: {text}") })
}

fn write(bytes: &[u8]) {
    let _ = taaj::write(bytes);
}

/// Seconds since 1970, for the cookies.
fn now() -> i64 {
    (taaj::realtime_ns() / 1_000_000_000) as i64
}
