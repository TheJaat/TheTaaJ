//! route - the routing table, changed (K209): what `netinfo` shows, and
//! the network service lets only a program given "net.admin" change.
//!
//!   route                                   the interfaces and the table
//!   route add NETWORK/PREFIX [via ADDRESS] [on N]
//!   route del NETWORK/PREFIX
//!   route default ADDRESS|none|dhcp [on N]  interface N's router: one set
//!                                           is kept over each lease's
//!
//! Its manifest gives it "net.admin" as its "net".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::eprintln;
use taaj::net::Net;

#[path = "common/routes.rs"]
mod routes;

taaj::program!(main);

fn main() -> i64 {
    let Some(net) = Net::find() else {
        eprintln!("route: no network for this program");
        return 1;
    };
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    if words.is_empty() {
        return match routes::show_interfaces(&net).and_then(|()| routes::show_routes(&net)) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("route: {why}");
                1
            }
        };
    }
    routes::change("route", &net, &words)
}
