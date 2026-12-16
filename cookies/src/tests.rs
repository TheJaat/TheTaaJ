//! The jar's rules, one test each, at a time chosen by the test.

use super::*;

const NOW: i64 = 1_700_000_000;

// Borrowed, not leaked: Miri's leak check (bigendian-cookies) counts
// every leaked String.
fn http<'a>(host: &'a str, path: &'a str) -> Site<'a> {
    Site { host, path, secure: false }
}

fn https<'a>(host: &'a str, path: &'a str) -> Site<'a> {
    Site { secure: true, ..http(host, path) }
}

fn set(jar: &mut Jar, site: &Site, line: &str) -> Result<Stored, Refused> {
    jar.store(site, Context::SameSite, line, NOW)
}

fn sent(jar: &mut Jar, site: &Site) -> Option<String> {
    jar.header(site, Context::SameSite, NOW)
}

#[test]
fn a_cookie_goes_back_to_its_host_alone() {
    let mut jar = Jar::new();
    assert_eq!(set(&mut jar, &http("www.example.com", "/"), "id=42"), Ok(Stored::Kept));
    assert_eq!(sent(&mut jar, &http("www.example.com", "/")).as_deref(), Some("id=42"));
    assert_eq!(sent(&mut jar, &http("WWW.Example.COM.", "/a")).as_deref(), Some("id=42"), "a host's case and final dot");
    assert_eq!(sent(&mut jar, &http("sub.www.example.com", "/")), None, "host-only: not its subdomains");
    assert_eq!(sent(&mut jar, &http("example.com", "/")), None);
    assert_eq!(sent(&mut jar, &http("other.org", "/")), None);
}

#[test]
fn a_domain_covers_its_subdomains_and_must_cover_the_host() {
    let mut jar = Jar::new();
    let www = http("www.example.com", "/");
    assert_eq!(set(&mut jar, &www, "a=1; Domain=.Example.com"), Ok(Stored::Kept));
    for host in ["example.com", "www.example.com", "deep.sub.example.com"] {
        assert_eq!(sent(&mut jar, &http(host, "/")).as_deref(), Some("a=1"), "{host}");
    }
    assert_eq!(sent(&mut jar, &http("badexample.com", "/")), None, "a suffix that is not a label");
    assert_eq!(set(&mut jar, &www, "b=2; Domain=other.org"), Err(Refused::Domain));
    assert_eq!(set(&mut jar, &www, "b=2; Domain=sub.www.example.com"), Err(Refused::Domain), "below the host");
    assert_eq!(set(&mut jar, &www, "b=2; Domain=com"), Err(Refused::Domain), "one label: a suffix");
    // The host itself of one label may: the cookie is its alone.
    let mut local = Jar::new();
    assert_eq!(set(&mut local, &http("localhost", "/"), "c=3; Domain=localhost"), Ok(Stored::Kept));
    assert!(local.cookies()[0].host_only);
    // An empty Domain is passed over, not refused.
    assert_eq!(set(&mut jar, &www, "d=4; Domain="), Ok(Stored::Kept));
    assert!(jar.cookies().iter().any(|c| c.name == "d" && c.host_only));
}

#[test]
fn an_address_has_no_subdomains() {
    let mut jar = Jar::new();
    let ip = http("10.0.2.2", "/");
    assert_eq!(set(&mut jar, &ip, "a=1; Domain=10.0.2.2"), Ok(Stored::Kept));
    assert_eq!(set(&mut jar, &ip, "b=2; Domain=0.2.2"), Err(Refused::Domain));
    assert_eq!(sent(&mut jar, &ip).as_deref(), Some("a=1"));
    assert!(!domain_match("10.0.2.2", "0.2.2"), "an address is no name under another");
    assert!(domain_match("a.10.0.2.2", "10.0.2.2"), "five numbers are a name, not an address");
}

#[test]
fn a_path_is_its_directory_by_default_and_matches_below_itself() {
    let mut jar = Jar::new();
    assert_eq!(set(&mut jar, &http("h.org", "/docs/page.html"), "a=1"), Ok(Stored::Kept));
    assert_eq!(jar.cookies()[0].path, "/docs");
    for path in ["/docs", "/docs/", "/docs/a/b"] {
        assert_eq!(sent(&mut jar, &http("h.org", path)).as_deref(), Some("a=1"), "{path}");
    }
    for path in ["/", "/doc", "/docsx", "/other/docs"] {
        assert_eq!(sent(&mut jar, &http("h.org", path)), None, "{path}");
    }
    assert_eq!(set(&mut jar, &http("h.org", "/x/y"), "b=2; Path=relative"), Ok(Stored::Kept));
    assert_eq!(jar.cookies()[1].path, "/x", "a Path not starting with / is the default");
    assert_eq!(set(&mut jar, &http("h.org", "/x/y"), "c=3; Path=/x/"), Ok(Stored::Kept));
    assert_eq!(sent(&mut jar, &http("h.org", "/x/z")).as_deref(), Some("c=3; b=2"), "longer path first");
    assert_eq!(default_path(""), "/");
    assert_eq!(default_path("/top"), "/");
    assert_eq!(default_path("no-slash"), "/");
}

#[test]
fn max_age_wins_over_expires_and_an_ended_cookie_removes_its_namesake() {
    let mut jar = Jar::new();
    let site = http("h.org", "/");
    set(&mut jar, &site, "a=1; Max-Age=60; Expires=Thu, 01 Jan 1970 00:00:00 GMT").unwrap();
    assert_eq!(jar.cookies()[0].expires, Some(NOW + 60));
    set(&mut jar, &site, "b=2; Expires=Wed, 09 Jun 2021 10:18:14 GMT; Max-Age=600").unwrap();
    assert_eq!(jar.cookies()[1].expires, Some(NOW + 600));
    assert_eq!(jar.header(&site, Context::SameSite, NOW + 61).as_deref(), Some("b=2"), "a's minute is up");
    assert_eq!(set(&mut jar, &site, "b=gone; Max-Age=0"), Ok(Stored::Removed));
    assert_eq!(jar.header(&site, Context::SameSite, NOW), None);
    set(&mut jar, &site, "c=3").unwrap();
    assert_eq!(set(&mut jar, &site, "c=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT"), Ok(Stored::Removed));
    assert!(jar.is_empty());
    set(&mut jar, &site, "d=4; Max-Age=-5").unwrap_or(Stored::Removed);
    assert!(jar.is_empty(), "a negative Max-Age has ended");
    set(&mut jar, &site, "e=5; Max-Age=99999999999999999999999").unwrap();
    assert_eq!(jar.cookies()[0].expires, Some(NOW + LONGEST), "400 days at most");
    set(&mut jar, &site, "f=6; Expires=Fri, 31 Dec 9999 23:59:59 GMT").unwrap();
    assert_eq!(jar.cookies()[1].expires, Some(NOW + LONGEST));
    set(&mut jar, &site, "g=7; Max-Age=soon; Expires=not a date").unwrap();
    assert_eq!(jar.cookies()[2].expires, None, "attributes that cannot be read are passed over: a session cookie");
}

#[test]
fn secure_cookies_come_from_and_go_to_secure_connections_only() {
    let mut jar = Jar::new();
    assert_eq!(set(&mut jar, &http("h.org", "/"), "s=1; Secure"), Err(Refused::Secure));
    assert_eq!(set(&mut jar, &https("h.org", "/"), "s=1; secure"), Ok(Stored::Kept));
    assert_eq!(sent(&mut jar, &http("h.org", "/")), None);
    assert_eq!(sent(&mut jar, &https("h.org", "/")).as_deref(), Some("s=1"));
    // A plain answer may not set its namesake over it, at its path or
    // above, from its domain or one that covers it.
    assert_eq!(set(&mut jar, &http("h.org", "/"), "s=2"), Err(Refused::Secure));
    assert_eq!(set(&mut jar, &http("www.h.org", "/"), "s=2; Domain=h.org"), Err(Refused::Secure));
    assert_eq!(set(&mut jar, &http("h.org", "/"), "t=2"), Ok(Stored::Kept), "another name");
}

#[test]
fn prefixes_ask_for_what_they_promise() {
    let mut jar = Jar::new();
    let site = https("h.org", "/a/b");
    assert_eq!(set(&mut jar, &site, "__Secure-a=1"), Err(Refused::Prefix));
    assert_eq!(set(&mut jar, &site, "__Secure-a=1; Secure"), Ok(Stored::Kept));
    assert_eq!(set(&mut jar, &site, "__secure-b=1"), Err(Refused::Prefix), "either case");
    assert_eq!(set(&mut jar, &site, "__Host-c=1; Secure"), Err(Refused::Prefix), "no Path=/");
    assert_eq!(set(&mut jar, &site, "__Host-c=1; Secure; Path=/; Domain=h.org"), Err(Refused::Prefix), "a Domain");
    assert_eq!(set(&mut jar, &site, "__Host-c=1; Path=/"), Err(Refused::Prefix), "not Secure");
    assert_eq!(set(&mut jar, &site, "__Host-c=1; Secure; Path=/"), Ok(Stored::Kept));
}

#[test]
fn same_site_says_which_requests_from_other_sites_carry_it() {
    let mut jar = Jar::new();
    let site = https("h.org", "/");
    set(&mut jar, &site, "strict=1; SameSite=Strict").unwrap();
    set(&mut jar, &site, "lax=1; SameSite=Lax").unwrap();
    set(&mut jar, &site, "unsaid=1").unwrap();
    set(&mut jar, &site, "none=1; SameSite=None; Secure").unwrap();
    assert_eq!(jar.header(&site, Context::SameSite, NOW).as_deref(), Some("strict=1; lax=1; unsaid=1; none=1"));
    assert_eq!(jar.header(&site, Context::CrossSiteNavigation, NOW).as_deref(), Some("lax=1; unsaid=1; none=1"));
    assert_eq!(jar.header(&site, Context::CrossSite, NOW).as_deref(), Some("none=1"));
    assert_eq!(set(&mut jar, &site, "loose=1; SameSite=None"), Err(Refused::Secure), "None needs Secure");
    assert_eq!(jar.store(&site, Context::CrossSite, "x=1", NOW), Err(Refused::SameSite));
    assert_eq!(jar.store(&site, Context::CrossSite, "x=1; SameSite=None; Secure", NOW), Ok(Stored::Kept));
    assert_eq!(jar.store(&site, Context::CrossSiteNavigation, "y=1", NOW), Ok(Stored::Kept));
    set(&mut jar, &site, "odd=1; SameSite=sometimes").unwrap();
    assert_eq!(jar.cookies().last().unwrap().same_site, SameSite::Lax, "a value it does not know: as none said");
}

#[test]
fn a_replaced_cookie_keeps_its_place_in_the_order() {
    let mut jar = Jar::new();
    let site = http("h.org", "/");
    for line in ["a=1", "b=2", "c=3"] {
        set(&mut jar, &site, line).unwrap();
    }
    set(&mut jar, &site, "a=new").unwrap();
    assert_eq!(sent(&mut jar, &site).as_deref(), Some("a=new; b=2; c=3"));
    assert_eq!(jar.len(), 3);
    // Another path is another cookie.
    set(&mut jar, &http("h.org", "/p/x"), "a=deeper").unwrap();
    assert_eq!(sent(&mut jar, &http("h.org", "/p/q")).as_deref(), Some("a=deeper; a=new; b=2; c=3"));
}

#[test]
fn what_cannot_be_a_cookie_is_refused() {
    let mut jar = Jar::new();
    let site = http("h.org", "/");
    for line in ["no-equals", "=value", " \t=x", "a\u{1}b=c", "a=b\u{7f}", "a=b\nc"] {
        assert_eq!(set(&mut jar, &site, line), Err(Refused::Malformed), "{line:?}");
    }
    assert_eq!(set(&mut jar, &site, &format!("big={}", "x".repeat(COOKIE_MAX))), Err(Refused::TooBig));
    assert_eq!(set(&mut jar, &site, &format!("ok={}", "x".repeat(COOKIE_MAX - 2))), Ok(Stored::Kept));
    assert_eq!(set(&mut jar, &site, "  spaced\t= a value with spaces  ; HttpOnly"), Ok(Stored::Kept));
    let spaced = jar.cookies().last().unwrap();
    assert_eq!((spaced.name.as_str(), spaced.value.as_str(), spaced.http_only), ("spaced", "a value with spaces", true));
    assert_eq!(set(&mut jar, &site, "q=\"quoted\"; MAX-AGE=5; SeCuRe"), Err(Refused::Secure), "attribute names in any case");
    assert_eq!(set(&mut jar, &site, "eq=a=b"), Ok(Stored::Kept));
    assert_eq!(jar.cookies().last().unwrap().value, "a=b", "the first = splits");
}

#[test]
fn a_domain_keeps_fifty_and_the_least_recently_sent_go_first() {
    let mut jar = Jar::new();
    let site = http("h.org", "/");
    for n in 0..PER_DOMAIN {
        set(&mut jar, &site, &format!("c{n}=1")).unwrap();
    }
    // c0 sent now: c1 is the one sent longest ago.
    assert!(jar.header(&http("h.org", "/"), Context::SameSite, NOW).is_some());
    set(&mut jar, &http("h.org", "/only-here"), "fresh=1; Path=/only-here").unwrap();
    assert_eq!(jar.len(), PER_DOMAIN);
    assert!(!jar.cookies().iter().any(|c| c.name == "c0"), "all were sent at once: the first made is the first to go");
    // Another domain is counted on its own.
    set(&mut jar, &http("other.org", "/"), "x=1").unwrap();
    assert_eq!(jar.len(), PER_DOMAIN + 1);
}

#[test]
fn the_least_recently_sent_goes_when_a_domain_is_full() {
    let mut jar = Jar::new();
    for n in 0..PER_DOMAIN {
        set(&mut jar, &http("h.org", &format!("/p{n}/x")), &format!("c{n}=1")).unwrap();
    }
    // Each sent but c7, in turn.
    for n in (0..PER_DOMAIN).filter(|&n| n != 7) {
        assert!(sent(&mut jar, &http("h.org", &format!("/p{n}/y"))).is_some());
    }
    set(&mut jar, &http("h.org", "/new/x"), "new=1").unwrap();
    assert!(!jar.cookies().iter().any(|c| c.name == "c7"));
    assert!(jar.cookies().iter().any(|c| c.name == "c0"));
}

#[test]
fn saved_cookies_load_back_less_the_session_s_and_the_ended() {
    let mut jar = Jar::new();
    let site = https("www.h.org", "/a/b");
    set(&mut jar, &site, "kept=v%1\ttab; Max-Age=3600; Domain=h.org; Secure; HttpOnly; SameSite=Strict").unwrap_or(Stored::Removed);
    set(&mut jar, &site, "plain=x; Max-Age=60; Path=/").unwrap();
    set(&mut jar, &site, "session=y").unwrap();
    let text = jar.save(NOW);
    assert_eq!(text.lines().count(), 2, "{text}");
    let mut back = Jar::load(&text, NOW);
    let header = back.header(&https("deep.h.org", "/a"), Context::SameSite, NOW);
    assert_eq!(header.as_deref(), Some("kept=v%1\ttab"), "{text}");
    let cookie = &back.cookies()[0];
    assert!(cookie.secure && cookie.http_only && !cookie.host_only && cookie.same_site == SameSite::Strict);
    assert_eq!(back.header(&https("www.h.org", "/x"), Context::SameSite, NOW).as_deref(), Some("plain=x"));
    assert_eq!(Jar::load(&text, NOW + 61).len(), 1, "plain's minute ended");
    // Lines it cannot read are passed over; the rest are kept.
    let damaged = format!("garbage\nh.org\t1\t/\t0\t0\tweird\t{}\ta\tb\nh.org\t1\t/\t0\t0\tlax\t{}\tbad%zz\tb\n{text}", NOW + 9, NOW + 9);
    assert_eq!(Jar::load(&damaged, NOW).len(), 2);
    jar.end_session();
    assert_eq!(jar.len(), 2);
}
