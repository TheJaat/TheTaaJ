//! HTTP/1.1 for a client (K235): requests of any method as bytes
//! (`request`), forms as bodies (`form`), answers read as they come
//! (`response`), what redirects make of a request (`redirect`), and a
//! client that keeps its connections and its cookies (`client`, over the
//! `cookies` crate's jar).
//!
//! Nothing here opens a connection: the client is given a `Connector`,
//! which `browse` makes of the network service's TCP and the `tls`
//! crate, and the tests make of a server in memory. So every rule here
//! is tested on the host.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

/// The C names (taaj/http.h, k235-web-1).
#[cfg(feature = "c")]
pub mod c;
pub mod client;
pub mod form;
pub mod redirect;
pub mod request;
pub mod response;

pub use client::{Address, Client, Connection, Connector, Error, Stream};
pub use request::{Method, Request};
pub use response::{Reader, Response};
