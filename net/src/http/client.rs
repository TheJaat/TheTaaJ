//! HTTP/1.1, the client's half (browse-3): the request a browser sends,
//! and its answer read as the bytes come (RFC 9112). Moved to the `http`
//! crate (K235), which keeps connections and cookies too; handed out
//! here as it was, for what used it from here (its tests,
//! `net/tests/http_client.rs`, read recorded answers through it).

pub use http::response::{request, Error, Reader, Response, HEAD_MAX, REDIRECTS_MAX};
