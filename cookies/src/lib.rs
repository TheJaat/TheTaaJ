//! A cookie jar (K235): what a server's `Set-Cookie` asks kept, kept as
//! RFC 6265 (section 5) says, and the `Cookie` header a request carries.
//!
//! From the RFC's successor (RFC 6265bis, draft 19), what today's
//! browsers do and the web counts on:
//! - `SameSite`: a cookie of `Strict` goes only with a request from its
//!   own site, `Lax` (also a cookie that says nothing) with one from
//!   another site's top-level GET too, `None` with any - and only if
//!   `Secure`;
//! - the `__Secure-` and `__Host-` name prefixes;
//! - a plain-HTTP answer may not set a `Secure` cookie, nor replace one;
//! - no cookie lives past 400 days;
//! - a name or value with a control character in it is refused.
//!
//! What it does not have: the list of public suffixes. A `Domain` of one
//! label ("com", "localhost") is refused unless it is the host itself;
//! "co.uk" is not known to be a suffix, so a site under it could set a
//! cookie for its neighbours. Kept to a host and its subdomains
//! otherwise, as the RFC says.
//!
//! Times are seconds since 1970, given by the caller: nothing here reads
//! a clock, so the tests choose the time.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod date;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The most bytes of a cookie's name and value together (RFC 6265,
/// 6.1's least; browsers' most).
pub const COOKIE_MAX: usize = 4096;
/// The most bytes of one attribute's value (RFC 6265bis, 5.6).
pub const ATTRIBUTE_MAX: usize = 1024;
/// The most cookies kept for one domain, and in all (6.1's least is 50
/// and 3000).
pub const PER_DOMAIN: usize = 50;
pub const TOTAL: usize = 3000;
/// The longest a cookie lives: 400 days (RFC 6265bis, 5.6.1 and 5.6.2).
pub const LONGEST: i64 = 400 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

/// Where a request goes, as a cookie is matched against it.
#[derive(Clone, Copy, Debug)]
pub struct Site<'a> {
    pub host: &'a str,
    /// The path, without its query.
    pub path: &'a str,
    /// Whether the connection is secure (HTTPS).
    pub secure: bool,
}

/// How a request came to be sent, for `SameSite` (RFC 6265bis, 5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// From a page of the same site, or asked for by the user.
    SameSite,
    /// A top-level GET from another site's page (a link followed).
    CrossSiteNavigation,
    /// Anything else from another site: a picture, a POST.
    CrossSite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Lower case, no leading dot.
    pub domain: String,
    /// Sent to `domain` alone, not its subdomains (no `Domain` given).
    pub host_only: bool,
    pub path: String,
    /// When it ends; None: at the end of the session.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// Its place in the order cookies were made, and were last sent:
    /// counters, not times.
    pub created: u64,
    pub used: u64,
}

/// What a `Set-Cookie` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    Kept,
    /// It had already ended: a cookie of its name, domain and path, if
    /// one was kept, is gone.
    Removed,
}

/// Why a `Set-Cookie` was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No "name=value", no name, or a control character in either.
    Malformed,
    /// Name and value longer than COOKIE_MAX.
    TooBig,
    /// A `Domain` that is not the host or one above it, or is one label.
    Domain,
    /// `Secure` from a connection that is not, or a plain one replacing
    /// a secure cookie; or `SameSite=None` without `Secure`.
    Secure,
    /// A `__Secure-` or `__Host-` cookie without what its prefix needs.
    Prefix,
    /// A `SameSite` cookie set by another site's request.
    SameSite,
}

#[derive(Clone, Debug, Default)]
pub struct Jar {
    cookies: Vec<Cookie>,
    clock: u64,
}

/// A `Set-Cookie` read, before the jar's rules.
struct Parsed<'a> {
    name: &'a str,
    value: &'a str,
    expires: Option<i64>,
    domain: Option<String>,
    path: Option<&'a str>,
    secure: bool,
    http_only: bool,
    same_site: Option<SameSite>,
}

impl Jar {
    pub fn new() -> Jar {
        Jar::default()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    pub fn cookies(&self) -> &[Cookie] {
        &self.cookies
    }

    /// A `Set-Cookie` header's value, from the answer to a request to
    /// `site` that came about as `context` says.
    pub fn store(&mut self, site: &Site, context: Context, line: &str, now: i64) -> Result<Stored, Refused> {
        let parsed = parse(line, now)?;
        if parsed.name.len() + parsed.value.len() > COOKIE_MAX {
            return Err(Refused::TooBig);
        }
        let host = canonical(site.host);
        // The domain (5.3, steps 4-6).
        let (domain, host_only) = match parsed.domain {
            Some(domain) if !domain.contains('.') => {
                // One label: a suffix as far as this jar knows, unless it
                // is the host itself (which then gets it alone).
                if domain != host {
                    return Err(Refused::Domain);
                }
                (host.clone(), true)
            }
            Some(domain) => {
                if !domain_match(&host, &domain) {
                    return Err(Refused::Domain);
                }
                (domain, false)
            }
            None => (host.clone(), true),
        };
        let path = parsed.path.map_or_else(|| default_path(site.path), String::from);
        let same_site = parsed.same_site.unwrap_or(SameSite::Lax);
        if parsed.secure && !site.secure {
            return Err(Refused::Secure);
        }
        if same_site == SameSite::None && !parsed.secure {
            return Err(Refused::Secure);
        }
        let lower = parsed.name.to_ascii_lowercase();
        if lower.starts_with("__secure-") && !parsed.secure {
            return Err(Refused::Prefix);
        }
        if lower.starts_with("__host-") && !(parsed.secure && host_only && parsed.path == Some("/")) {
            return Err(Refused::Prefix);
        }
        if same_site != SameSite::None && context == Context::CrossSite {
            return Err(Refused::SameSite);
        }
        // A plain connection leaves secure cookies alone: it may not
        // set one of the same name over a domain and path it covers
        // (RFC 6265bis, 5.6, step 16).
        if !site.secure {
            let shadows = |c: &Cookie| {
                c.secure && c.name == parsed.name && (domain_match(&domain, &c.domain) || domain_match(&c.domain, &domain)) && path_match(&path, &c.path)
            };
            if self.cookies.iter().any(shadows) {
                return Err(Refused::Secure);
            }
        }
        self.clock += 1;
        let mut created = self.clock;
        if let Some(at) = self.cookies.iter().position(|c| c.name == parsed.name && c.domain == domain && c.host_only == host_only && c.path == path) {
            created = self.cookies.remove(at).created;
        }
        if parsed.expires.is_some_and(|end| end <= now) {
            return Ok(Stored::Removed);
        }
        let cookie = Cookie {
            name: String::from(parsed.name),
            value: String::from(parsed.value),
            domain,
            host_only,
            path,
            expires: parsed.expires,
            secure: parsed.secure,
            http_only: parsed.http_only,
            same_site,
            created,
            used: self.clock,
        };
        let domain = cookie.domain.clone();
        self.cookies.push(cookie);
        self.make_room(&domain, now);
        Ok(Stored::Kept)
    }

    /// The `Cookie` header for a request to `site` that comes about as
    /// `context` says, if any cookie goes with it: "name=value" pairs,
    /// those of longer paths first, then those made first (5.4).
    pub fn header(&mut self, site: &Site, context: Context, now: i64) -> Option<String> {
        self.cookies.retain(|c| !c.expires.is_some_and(|end| end <= now));
        let host = canonical(site.host);
        let mut chosen: Vec<usize> = (0..self.cookies.len())
            .filter(|&n| {
                let c = &self.cookies[n];
                let domain = if c.host_only { host == c.domain } else { domain_match(&host, &c.domain) };
                let same_site = match c.same_site {
                    SameSite::Strict => context == Context::SameSite,
                    SameSite::Lax => context != Context::CrossSite,
                    SameSite::None => true,
                };
                domain && path_match(site.path, &c.path) && (!c.secure || site.secure) && same_site
            })
            .collect();
        if chosen.is_empty() {
            return None;
        }
        chosen.sort_by(|&a, &b| {
            let (a, b) = (&self.cookies[a], &self.cookies[b]);
            b.path.len().cmp(&a.path.len()).then(a.created.cmp(&b.created))
        });
        self.clock += 1;
        let mut out = String::new();
        for (k, &n) in chosen.iter().enumerate() {
            let c = &mut self.cookies[n];
            c.used = self.clock;
            if k > 0 {
                out.push_str("; ");
            }
            out.push_str(&c.name);
            out.push('=');
            out.push_str(&c.value);
        }
        Some(out)
    }

    /// Every cookie gone that ends with the session (a browser's close).
    pub fn end_session(&mut self) {
        self.cookies.retain(|c| c.expires.is_some());
    }

    /// The cookies kept past the session, one a line, to be read back by
    /// `load`: domain, host-only, path, secure, http-only, SameSite,
    /// expiry, then name and value - tab-separated, a name's or value's
    /// "%", tab and line end as %25, %09, %0A, %0D.
    pub fn save(&self, now: i64) -> String {
        let mut out = String::new();
        for c in self.cookies.iter().filter(|c| c.expires.is_some_and(|end| end > now)) {
            let same_site = match c.same_site {
                SameSite::Strict => "strict",
                SameSite::Lax => "lax",
                SameSite::None => "none",
            };
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                c.domain,
                u8::from(c.host_only),
                escape(&c.path),
                u8::from(c.secure),
                u8::from(c.http_only),
                same_site,
                c.expires.unwrap_or(0),
                escape(&c.name),
                escape(&c.value),
            ));
        }
        out
    }

    /// A jar of what `save` wrote, less what has ended since. A line it
    /// cannot read is passed over.
    pub fn load(text: &str, now: i64) -> Jar {
        let mut jar = Jar::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [domain, host_only, path, secure, http_only, same_site, expires, name, value] = fields[..] else { continue };
            let same_site = match same_site {
                "strict" => SameSite::Strict,
                "lax" => SameSite::Lax,
                "none" => SameSite::None,
                _ => continue,
            };
            let Ok(expires) = expires.parse::<i64>() else { continue };
            let (Some(name), Some(value), Some(path)) = (unescape(name), unescape(value), unescape(path)) else { continue };
            if expires <= now || name.is_empty() || domain.is_empty() || !path.starts_with('/') || name.len() + value.len() > COOKIE_MAX {
                continue;
            }
            if controls(&name) || controls(&value) {
                continue;
            }
            jar.clock += 1;
            let domain = String::from(domain);
            jar.cookies.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
            jar.cookies.push(Cookie {
                name,
                value,
                domain: domain.clone(),
                host_only: host_only == "1",
                path,
                expires: Some(expires.min(now.saturating_add(LONGEST))),
                secure: secure == "1",
                http_only: http_only == "1",
                same_site,
                created: jar.clock,
                used: jar.clock,
            });
            jar.make_room(&domain, now);
        }
        jar
    }

    /// At most PER_DOMAIN for `domain` and TOTAL in all: the ended go
    /// first, then those sent longest ago (5.3, step 12).
    fn make_room(&mut self, domain: &str, now: i64) {
        let ended = |c: &Cookie| c.expires.is_some_and(|end| end <= now);
        if self.cookies.iter().filter(|c| c.domain == domain).count() > PER_DOMAIN || self.cookies.len() > TOTAL {
            self.cookies.retain(|c| !ended(c));
        }
        while self.cookies.iter().filter(|c| c.domain == domain).count() > PER_DOMAIN {
            let oldest = (0..self.cookies.len()).filter(|&n| self.cookies[n].domain == domain).min_by_key(|&n| self.cookies[n].used).expect("one of the domain's");
            self.cookies.remove(oldest);
        }
        while self.cookies.len() > TOTAL {
            let oldest = (0..self.cookies.len()).min_by_key(|&n| self.cookies[n].used).expect("one");
            self.cookies.remove(oldest);
        }
    }
}

/// A host as cookies compare it: lower case, without a final dot.
fn canonical(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// Whether `host` is an address, not a name: four numbers, or IPv6.
fn is_address(host: &str) -> bool {
    host.contains(':') || host.starts_with('[') || (host.split('.').count() == 4 && host.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
}

/// RFC 6265 5.1.3: the host is the domain, or a name under it - never
/// an address under it.
fn domain_match(host: &str, domain: &str) -> bool {
    host == domain || (!is_address(host) && host.len() > domain.len() && host.ends_with(domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

/// RFC 6265 5.1.4: the directory of the request's path.
fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(at) if path.starts_with('/') && at > 0 => String::from(&path[..at]),
        _ => String::from("/"),
    }
}

/// RFC 6265 5.1.4: the request's path is the cookie's, or under it.
fn path_match(request: &str, cookie: &str) -> bool {
    request == cookie || (request.starts_with(cookie) && (cookie.ends_with('/') || request.as_bytes()[cookie.len()] == b'/'))
}

/// Control characters but tab: a name or value with one is refused
/// (RFC 6265bis, 5.6, step 3).
fn controls(text: &str) -> bool {
    text.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
}

/// White space as cookies trim it: spaces and tabs.
fn trim(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

/// A `Set-Cookie` header's value read (RFC 6265, 5.2).
fn parse(line: &str, now: i64) -> Result<Parsed<'_>, Refused> {
    let (pair, attributes) = line.split_once(';').unwrap_or((line, ""));
    let (name, value) = pair.split_once('=').ok_or(Refused::Malformed)?;
    let (name, value) = (trim(name), trim(value));
    if name.is_empty() || controls(name) || controls(value) {
        return Err(Refused::Malformed);
    }
    let mut parsed = Parsed { name, value, expires: None, domain: None, path: None, secure: false, http_only: false, same_site: None };
    let mut expires = None;
    let mut max_age = None;
    for attribute in attributes.split(';') {
        let (key, value) = attribute.split_once('=').map_or((trim(attribute), ""), |(k, v)| (trim(k), trim(v)));
        if value.len() > ATTRIBUTE_MAX {
            continue;
        }
        match key.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(at) = date::parse(value) {
                    expires = Some(at);
                }
            }
            "max-age" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    // Past i64: as far as it goes (it is capped anyway).
                    let delta = digits.parse::<i64>().unwrap_or(i64::MAX);
                    max_age = Some(if value.starts_with('-') { -delta } else { delta });
                }
            }
            "domain" if !value.is_empty() => {
                let domain = value.strip_prefix('.').unwrap_or(value);
                if domain.is_empty() || !domain.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b)) {
                    return Err(Refused::Domain);
                }
                parsed.domain = Some(canonical(domain));
            }
            "path" => parsed.path = value.starts_with('/').then_some(value),
            "secure" => parsed.secure = true,
            "httponly" => parsed.http_only = true,
            "samesite" => {
                parsed.same_site = match value.to_ascii_lowercase().as_str() {
                    "strict" => Some(SameSite::Strict),
                    "lax" => Some(SameSite::Lax),
                    "none" => Some(SameSite::None),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    // Max-Age wins over Expires, whichever came first (5.3, step 3).
    parsed.expires = match (max_age, expires) {
        (Some(delta), _) if delta <= 0 => Some(i64::MIN),
        (Some(delta), _) => Some(now.saturating_add(delta.min(LONGEST))),
        (None, Some(at)) => Some(at.min(now.saturating_add(LONGEST))),
        (None, None) => None,
    };
    Ok(parsed)
}

fn escape(text: &str) -> String {
    text.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D")
}

fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3)?;
        out.push(match code {
            "25" => '%',
            "09" => '\t',
            "0A" => '\n',
            "0D" => '\r',
            _ => return None,
        });
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests;
