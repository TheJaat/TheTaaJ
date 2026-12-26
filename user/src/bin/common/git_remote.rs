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
//! Logging in (git-login-1): a server that answers 401 is asked again,
//! once, with HTTP Basic authentication (RFC 7617) - the address's own
//! `user:password@` if it has both, else what git's credential helpers
//! give (`git credential fill`, started here with git's environment, so
//! `credential.helper` and `-c` hold; then `approve` or `reject`, as
//! git-remote-curl does). The login goes only to the origin it was given
//! to: the http client leaves it out of a redirect elsewhere. git is not
//! let ask on the terminal (GIT_TERMINAL_PROMPT=0): its input is this
//! program's channel, and a prompt would wait for ever.
//!
//! Not yet: the dumb protocol, a proxy. Git's rights are its own: what
//! it starts, this included, has the services git was given
//! (git.manifest: `uses net` for this, `init` to start `git credential`).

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
    let line = taaj::command_line();
    let arguments = line.arguments;
    // `git-remote-https NAME URL`; a URL given straight to git
    // (`git clone https://...`) comes as both.
    let Some(url) = arguments.get(1).or(arguments.first()) else {
        eprintln!("usage: git-remote-http NAME URL (git starts it)");
        return 2;
    };
    // A login in the address is taken out before it is read: the URL
    // reader refuses `user@host` (a way to make a link look like
    // another site's, in a browser), and it is never sent as part of one.
    // git's settings are looked up with the user (never the password).
    let config_url = crate::git_trust::config_url(url);
    let (url, user, password) = split_login(url);
    let Some(url) = Url::parse(&url) else {
        eprintln!("git-remote-http: {url}: not an http:// or https:// address it can use");
        return 128;
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("git-remote-http: started without the file service (/etc/hosts, /etc/tls)");
        return 128;
    };
    let environment = line.environment;
    let network = match trusted(&files, &environment, &config_url) {
        Ok(network) => network,
        Err(why) => {
            eprintln!("fatal: {url}: {why}");
            return 128;
        }
    };
    let mut remote = Remote {
        client: Client::new(network),
        base: Address { secure: url.scheme == Scheme::Https, host: url.host.clone(), port: url.port, target: String::from(url.target.trim_end_matches('/')) },
        input: Input { stdin: taaj::input(), held: Vec::new() },
        user,
        password,
        login: None,
        environment,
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
    /// The address's own `user` and `password`, if it had them.
    user: Option<String>,
    password: Option<String>,
    /// The login the server took, once one was asked for.
    login: Option<Login>,
    /// git's environment, for the `git credential` started here.
    environment: Vec<String>,
}

/// A login a server took or is to be offered.
#[derive(Clone)]
struct Login {
    username: String,
    password: String,
    /// Given by git's credential helpers: told whether it worked.
    from_git: bool,
    /// Where it may be sent: the origin of the address it was asked for.
    origin: (bool, String, u16),
}

/// The connector, trusting what git's settings for `url` say
/// (git_trust.rs): /etc/tls, or the file http.sslCAInfo or
/// GIT_SSL_CAINFO names - read whole, or the helper stops; and never
/// with checking turned off.
fn trusted(files: &taaj::files::Files, environment: &[String], url: &str) -> Result<Network, String> {
    let mut network = Network::new(files);
    // http.* for this address, as git's http.c reads them (exit 1: none).
    // Its errors not read with them: a warning on standard error is not
    // a setting.
    let (code, config) = git(environment, &["config", "--get-urlmatch", "http", url], "", CONFIG_MAX, false)?;
    if code != 0 && code != 1 {
        return Err(format!("git config --get-urlmatch ended with {code}: {}", config.trim()));
    }
    // All of it, or nothing decided on it: a line cut off could be the
    // http.sslCAInfo that narrows what is trusted.
    if config.len() >= CONFIG_MAX {
        return Err(format!("git's http settings for this address are longer than {CONFIG_MAX} bytes"));
    }
    let config = if code == 0 { config } else { String::new() };
    if let Some(file) = crate::git_trust::ca_file(&config, environment)? {
        let mut bytes = Vec::new();
        files.read(&file, |piece| bytes.extend_from_slice(piece)).map_err(|e| format!("{file}: cannot read it ({})", e.describe()))?;
        let certificates = crate::git_trust::certificates(&bytes).map_err(|why| format!("{file}: {why}"))?;
        network.trust_only(&file, certificates)?;
    }
    Ok(network)
}

/// The most of git's http settings read (`git config --get-urlmatch`).
const CONFIG_MAX: usize = 64 << 10;

/// `git ARGUMENTS`, started with git's `environment` and given `input`
/// on its standard input: how it ended, and what it wrote (the first
/// `max` bytes) - its errors with its output if `errors`, else not read.
fn git(environment: &[String], arguments: &[&str], input: &str, max: usize, errors: bool) -> Result<(i64, String), String> {
    let (ours_in, theirs_in) = taaj::channel_create().map_err(|_| "no channel")?;
    let (theirs_out, ours_out) = match taaj::channel_create() {
        Ok(pair) => pair,
        Err(_) => {
            let _ = taaj::close(ours_in);
            let _ = taaj::close(theirs_in);
            return Err(String::from("no channel"));
        }
    };
    // Its errors come back with its output: said with ours if it fails.
    let rights = abi::rights::SEND | abi::rights::DUPLICATE | abi::rights::TRANSFER;
    let error = if errors { taaj::duplicate(theirs_out, rights).ok() } else { None };
    let given = taaj::start::Given { input: Some(theirs_in), output: Some(theirs_out), error, no_log: true, services: true, ..Default::default() };
    // git's, but never a prompt on the terminal: its input here is
    // this program's channel, not a keyboard. (libc's getpass reads
    // the terminal since j65-tty-1, so a prompt fails at once rather
    // than waiting on that channel for ever; and none is wanted.)
    // The address's login, or a helper's, it is.
    let mut environment: Vec<&str> = environment.iter().map(String::as_str).filter(|variable| !variable.starts_with("GIT_TERMINAL_PROMPT=")).collect();
    environment.push("GIT_TERMINAL_PROMPT=0");
    let process = match taaj::start::start_with_environment("git", arguments, &environment, given) {
        Ok(process) => process,
        Err(why) => {
            let _ = taaj::close(ours_in);
            let _ = taaj::close(ours_out);
            return Err(format!("git could not be started: {why}"));
        }
    };
    if !input.is_empty() {
        let mut message = Vec::with_capacity(1 + input.len());
        message.push(abi::stream::DATA);
        message.extend_from_slice(input.as_bytes());
        // Kept open until it is done: git credential's input ends at the
        // blank line (git-credential(1)), and a reader that asks for
        // input first takes an end it cannot ask on as the end of its
        // input, before what is waiting is read.
        let _ = taaj::send(ours_in, &message, &[]);
    }
    let mut said = Vec::new();
    let mut piece = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    while let Ok((n, _)) = taaj::receive(ours_out, &mut piece, &mut []) {
        if n >= 1 && piece[0] == abi::stream::DATA && said.len() < max {
            said.extend_from_slice(&piece[1..n.min(1 + max - said.len())]);
        }
    }
    let _ = taaj::close(ours_out);
    let _ = taaj::close(ours_in);
    let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(-1);
    let _ = taaj::close(process);
    Ok((code, String::from_utf8_lossy(&said).into_owned()))
}

fn origin(address: &Address) -> (bool, String, u16) {
    (address.secure, address.host.to_ascii_lowercase(), address.port)
}

impl Remote {
    fn at(&self, rest: &str) -> Address {
        Address { target: format!("{}{rest}", self.base.target), ..self.base.clone() }
    }

    /// `request` with the login, if there is one and `to` is its origin.
    fn logged_in(&self, request: Request, to: &Address) -> Request {
        match &self.login {
            Some(login) if login.origin == origin(to) => request.with("Authorization", &basic(&login.username, &login.password)),
            _ => request,
        }
    }

    /// What git's credential helpers are told of this repository
    /// (git-credential(1): protocol, host with its port if not the
    /// usual one, path), and of `login` if given.
    fn described(&self, login: Option<&Login>) -> String {
        let usual = if self.base.secure { 443 } else { 80 };
        let mut text = format!("protocol={}\nhost={}", if self.base.secure { "https" } else { "http" }, self.base.host);
        if self.base.port != usual {
            text.push_str(&format!(":{}", self.base.port));
        }
        text.push_str(&format!("\npath={}\n", self.base.target.trim_start_matches('/')));
        match login {
            Some(login) => text.push_str(&format!("username={}\npassword={}\n", login.username, login.password)),
            None => {
                if let Some(user) = &self.user {
                    text.push_str(&format!("username={user}\n"));
                }
            }
        }
        text.push('\n');
        text
    }

    /// The login to offer after a 401: the address's, or git's.
    fn ask_login(&self) -> Result<Login, String> {
        let origin = origin(&self.base);
        if let (Some(username), Some(password)) = (&self.user, &self.password) {
            return Ok(Login { username: username.clone(), password: password.clone(), from_git: false, origin });
        }
        let answer = self.credential("fill", &self.described(None)).map_err(|why| format!("the server asks to log in (HTTP 401), and git credential fill gave none: {why}"))?;
        let field = |name: &str| answer.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).map(String::from);
        match (field("username"), field("password")) {
            (Some(username), Some(password)) => Ok(Login { username, password, from_git: true, origin }),
            _ => Err(String::from("the server asks to log in (HTTP 401), and git credential fill gave no username and password")),
        }
    }

    /// `git credential OPERATION`, given `input`: what it wrote, if it
    /// ended well.
    fn credential(&self, operation: &str, input: &str) -> Result<String, String> {
        let (code, said) = git(&self.environment, &["credential", operation], input, SHOWN_MAX, true)?;
        if code != 0 {
            let last = said.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
            return Err(if last.is_empty() { format!("git credential {operation} ended with {code}") } else { format!("git credential {operation} ended with {code}: {last}") });
        }
        Ok(said)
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
        let first = self.logged_in(request.clone(), &self.at(&query));
        let (mut at, mut answer) = self.client.fetch(self.at(&query), first, 64 << 20, Context::SameSite, deadline, now(), &join, &mut log).map_err(|e| e.describe())?;
        // Asked to log in: once more, with a login (git-login-1).
        if answer.status == 401 && self.login.is_none() {
            // Where it asked (a redirect may have led there from http://):
            // the login is for that origin, and the request goes there.
            if let Some(repository) = at.target.strip_suffix(query.as_str()) {
                self.base = Address { target: String::from(repository), ..at.clone() };
            }
            let login = self.ask_login()?;
            self.login = Some(login.clone());
            let again = self.logged_in(request, &self.at(&query));
            let deadline = taaj::ticks() + QUIET;
            (at, answer) = self.client.fetch(self.at(&query), again, 64 << 20, Context::SameSite, deadline, now(), &join, &mut log).map_err(|e| e.describe())?;
            if login.from_git {
                let operation = if answer.status == 401 { "reject" } else { "approve" };
                if let Err(why) = self.credential(operation, &self.described(Some(&login))) {
                    eprintln!("git-remote-http: {why}");
                }
            }
            if answer.status == 401 {
                return Err(format!("the server did not take the login for {} (HTTP 401)", login.username));
            }
        }
        refused(answer.status, &answer.body)?;
        let Some(repository) = at.target.strip_suffix(query.as_str()) else {
            return Err(format!("redirected to {at}, which is not a repository's refs"));
        };
        self.base = Address { target: String::from(repository), ..at.clone() };
        // Redirected elsewhere: the login was not sent there, and is
        // not later either.
        if self.login.as_ref().is_some_and(|login| login.origin != origin(&self.base)) {
            self.login = None;
        }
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
        let request = self.logged_in(request, &self.at(&format!("/{service}")));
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
        401 => String::from("the server asks to log in (HTTP 401)"),
        403 => String::from("the server refuses (HTTP 403)"),
        404 => String::from("no repository there (HTTP 404)"),
        status => format!("the server answered HTTP {status}"),
    };
    let text = String::from_utf8_lossy(&body[..body.len().min(SHOWN_MAX)]);
    let text = text.trim();
    Err(if text.is_empty() || text.contains('<') { words } else { format!("{words}: {text}") })
}

/// The address `url` without its `user:password@`, and those
/// (percent-decoded), if it had them.
fn split_login(url: &str) -> (String, Option<String>, Option<String>) {
    let Some(scheme_end) = url.find("://") else { return (String::from(url), None, None) };
    let start = scheme_end + 3;
    let rest = &url[start..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let Some(at) = rest[..authority_end].rfind('@') else { return (String::from(url), None, None) };
    let userinfo = &rest[..at];
    let (user, password) = match userinfo.split_once(':') {
        Some((user, password)) => (user, Some(password)),
        None => (userinfo, None),
    };
    let without = format!("{}{}", &url[..start], &rest[at + 1..]);
    (without, Some(percent_decoded(user)), password.map(percent_decoded))
}

/// `%XX` as the byte it stands for; anything else as it is.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An Authorization header's value for HTTP Basic (RFC 7617).
fn basic(username: &str, password: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let plain = format!("{username}:{password}");
    let mut out = String::from("Basic ");
    for chunk in plain.as_bytes().chunks(3) {
        let word = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for n in 0..4 {
            if n <= chunk.len() {
                out.push(ALPHABET[(word >> (18 - 6 * n) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn write(bytes: &[u8]) {
    let _ = taaj::write(bytes);
}

/// Seconds since 1970, for the cookies.
fn now() -> i64 {
    (taaj::realtime_ns() / 1_000_000_000) as i64
}
