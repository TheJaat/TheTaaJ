//! What a redirect makes of a request (RFC 9110, 15.4).
//!
//! - 301 and 302: the same request at the new place - but a POST becomes
//!   a GET without its body, as every browser does and the RFC allows.
//! - 303 See Other: a GET, without a body (a HEAD stays a HEAD).
//! - 307 and 308: the same method and the same body; that is what they
//!   are for.

use alloc::string::String;

use crate::request::{Method, Request};

/// The request a redirect of `status` makes of `request`, sent to
/// `target` (on whatever host the caller's join of Location gave), or
/// None if `status` is not a redirect to follow.
pub fn follow(request: &Request, status: u16, target: &str) -> Option<Request> {
    let (method, keep_body) = match (status, request.method) {
        (301 | 302, Method::Post) => (Method::Get, false),
        (301 | 302, method) => (method, true),
        (303, Method::Head) => (Method::Head, false),
        (303, _) => (Method::Get, false),
        (307 | 308, method) => (method, true),
        _ => return None,
    };
    let mut next = request.clone();
    next.method = method;
    next.target = String::from(target);
    if !keep_body {
        next.body.clear();
        next.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
    }
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_redirect_keeps_or_drops_the_method_and_body_as_the_rfc_says() {
        let post = Request::post("/form", "text/plain", b"body".to_vec()).with("Accept", "x");
        for status in [301, 302, 303] {
            let next = follow(&post, status, "/done").unwrap();
            assert_eq!((next.method, next.target.as_str(), next.body.len()), (Method::Get, "/done", 0), "{status}");
            assert_eq!(next.header("content-type"), None);
            assert_eq!(next.header("accept"), Some("x"));
        }
        for status in [307, 308] {
            let next = follow(&post, status, "/again").unwrap();
            assert_eq!((next.method, next.body.as_slice()), (Method::Post, &b"body"[..]), "{status}");
            assert_eq!(next.header("content-type"), Some("text/plain"));
        }
        assert_eq!(follow(&Request::head("/"), 303, "/x").unwrap().method, Method::Head);
        assert_eq!(follow(&Request::head("/"), 301, "/x").unwrap().method, Method::Head);
        for status in [200, 300, 304, 305, 404] {
            assert_eq!(follow(&post, status, "/x"), None, "{status}");
        }
    }
}
