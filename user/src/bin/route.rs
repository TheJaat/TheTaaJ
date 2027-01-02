//! route - the routing table, changed (K209): what `netinfo` shows, and
//! the network service lets only a program given "net.admin" change.
//!
//!   route                                   the interfaces and the table
//!   route add NETWORK/PREFIX [via ADDRESS] [on N]
//!   route del NETWORK/PREFIX
//!   route default ADDRESS|none|dhcp [on N]  interface N's router: one set
//!                                           is kept over each lease's
//!   route address N ADDRESS/PREFIX [via ROUTER] [dns SERVER] [trial S]
//!   route address N dhcp [trial S]          interface N's IPv4 by hand,
//!   route address N keep|undo               or DHCP's again; a trial put
//!                                           back unless kept in time
//!                                           (settings-net-1)
//!   route address N save                    interface N's setting kept
//!                                           across a boot (net-keep-1)
//!   ... --keep                              a change made for good, and
//!                                           kept (common/routes.rs says
//!                                           which)
//!
//! Its manifest gives it "net.admin" as its "net", and the files (to
//! write /etc/network).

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
        return match routes::show_interfaces(&net).and_then(|()| {
            let _ = routes::show_addressing(&net);
            routes::show_routes(&net)
        }) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("route: {why}");
                1
            }
        };
    }
    routes::change("route", &net, &words)
}
