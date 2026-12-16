//! Fetching over HTTP and HTTPS (browse-3, K235): through the `http`
//! crate's client, which keeps a connection to each server for the next
//! request (a page's sheets and pictures go over the page's), carries
//! the session's cookies (the `cookies` crate's jar: kept in memory,
//! gone when browse ends - its files are read-only), sends forms by POST
//! as well as GET, and follows redirects as the RFC says (a POST
//! answered by 303 is fetched again by GET).
//!
//! The connections are `connect.rs`'s: TCP, and TLS 1.3 for HTTPS.
//!
//! Bodies may come compressed (browse-gzip-1): browse asks for gzip and
//! deflate, and undoes them here (the image crate's inflate, which a
//! fuzzer has read), what comes out no bigger than the body could be -
//! a few kilobytes that say gigabytes are refused, as a page too big is.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::connect::Network;
use cookies::Context;
use html::url::{Scheme, Url};
use http::client::{Address, Client};
use http::{Request, Response};
use taaj::files::Files;

/// How long one exchange may take, connecting to the last byte: ten
/// seconds - a server slower than that is taken as gone.
pub const TIMEOUT: u64 = 10 * abi::TICKS_PER_SECOND;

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

impl Fetcher {
    pub fn new(files: &Files) -> Fetcher {
        Fetcher { client: RefCell::new(Client::new(Network::new(files))) }
    }

    /// How many names and trusted certificates it has, for the log.
    pub fn known(&self) -> (usize, usize, usize) {
        self.client.borrow().connector.known()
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
        let request = request
            .with("User-Agent", "TheTaaJ-browse/4")
            .with("Accept", "text/html, text/css, image/png, image/jpeg, */*;q=0.5")
            .with("Accept-Encoding", "gzip, deflate");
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
        Ok((at, decoded(answer, ask.most)?))
    }
}

/// The body as the server meant it: each of its Content-Encoding's
/// codings undone, the last applied first (RFC 9110, 8.4) - gzip (and
/// its old name x-gzip) and deflate; identity is none. At most `most`
/// bytes out of each. Another coding (br, zstd: not asked for) is
/// refused in words, not shown as text.
fn decoded(mut answer: Response, most: usize) -> Result<Response, String> {
    let Some(codings) = answer.header("content-encoding").map(str::to_ascii_lowercase) else { return Ok(answer) };
    let codings: Vec<&str> = codings.split(',').map(str::trim).filter(|coding| !coding.is_empty() && *coding != "identity").collect();
    // An empty body (a redirect's, a HEAD's) has nothing to undo.
    if codings.is_empty() || answer.body.is_empty() {
        return Ok(answer);
    }
    if codings.len() > 2 {
        return Err(format!("sent in {} encodings, one inside another", codings.len()));
    }
    let mut body = core::mem::take(&mut answer.body);
    for &coding in codings.iter().rev() {
        let undone = match coding {
            "gzip" | "x-gzip" => image::inflate::gzip(&body, most),
            "deflate" => image::inflate::http_deflate(&body, most),
            other => return Err(format!("sent in an encoding browse cannot read ({other})")),
        };
        body = undone.map_err(|error| match error {
            image::Error::TooBig => String::from("larger than this reader takes"),
            error => format!("its {coding} body is damaged ({})", error.describe()),
        })?;
    }
    answer.body = body;
    answer.headers.retain(|(name, _)| name != "content-encoding" && name != "content-length");
    Ok(answer)
}
