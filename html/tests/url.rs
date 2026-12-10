//! Web addresses (browse-3): read, joined with a page's links as RFC
//! 3986's examples (5.4) join them, and a form's answers as a query.

use html::url::{form_query, Scheme, Url};

fn url(text: &str) -> Url {
    Url::parse(text).unwrap_or_else(|| panic!("{text} not read"))
}

#[test]
fn read() {
    let u = url("HTTP://Taaj.Test:8080/a/b?x=1#part");
    assert_eq!((u.scheme, u.host.as_str(), u.port, u.target.as_str()), (Scheme::Http, "taaj.test", 8080, "/a/b?x=1"));
    assert_eq!(u.to_string(), "http://taaj.test:8080/a/b?x=1");
    let s = url("https://taaj.test");
    assert_eq!((s.port, s.target.as_str(), s.host_header().as_str()), (443, "/", "taaj.test"));
    assert_eq!(url("http://10.0.2.2:80/").to_string(), "http://10.0.2.2/");
    assert_eq!(url("http://h/x?q").path(), "/x");
    // Refused: other schemes, user names, no host, bad ports, IPv6 yet,
    // spaces and control characters.
    for bad in ["ftp://h/", "mailto:a@b", "http://user@evil/", "http:///x", "http://h:0/", "http://h:99999/", "http://[::1]/", "http://h/a b", "http://h/\tx", "/relative"] {
        assert_eq!(Url::parse(bad), None, "{bad}");
    }
}

#[test]
fn joined_as_rfc_3986_says() {
    // RFC 3986, 5.4.1's normal examples, from http://a/b/c/d;p?q.
    let base = url("http://a/b/c/d;p?q");
    for (href, want) in [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g/"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q"),
        ("g#s", "http://a/b/c/g"),
        (";x", "http://a/b/c/;x"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../g", "http://a/g"),
        // 5.4.2: never above the root.
        ("../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
    ] {
        assert_eq!(base.join(href).map(|u| u.to_string()).as_deref(), Some(want), "{href}");
    }
    assert_eq!(base.join("https://other.test/x").unwrap().to_string(), "https://other.test/x");
    assert_eq!(base.join("mailto:someone@a"), None);
    assert_eq!(base.join("javascript:alert(1)"), None);
    // A space in a link: escaped for the request line.
    assert_eq!(base.join("a file.html").unwrap().target, "/b/c/a%20file.html");
}

#[test]
fn forms() {
    assert_eq!(form_query(&[("q", "two words"), ("lang", "hi")]), "q=two+words&lang=hi");
    assert_eq!(form_query(&[("x", "a&b=c/é")]), "x=a%26b%3Dc%2F%C3%A9");
    assert_eq!(form_query(&[]), "");
    let action = url("http://h/search?old=1");
    assert_eq!(action.with_query("q=1").to_string(), "http://h/search?q=1");
}
