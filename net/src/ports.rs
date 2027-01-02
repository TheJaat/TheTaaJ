//! Who may bind or listen on which port: the network service's rule
//! (K56), with sshd-k7's narrow name.
//!
//! A program asks on the request channel it was given, and the channel
//! says what it may do:
//!
//!   - "net": any port from PORTS_FOR_ALL (1024) up, or 0 (any free
//!     one); the ports below are a machine's own services';
//!   - "net.ssh" (sshd-k7, K185 step 7): what "net" may, and listening
//!     on TCP port 22 - the machine's sshd alone (`sshd.service`). Not
//!     another port below 1024, not a UDP port below it, and nothing
//!     else of net.admin's (the packet filter, routes, the clock, a
//!     restart): a broken sshd can listen where it already listens;
//!   - "net.mdns" (mdns-1): what "net" may, and the Multicast DNS
//!     socket (MDNS_BIND) - for the machine's mdnsd alone (`mdnsd.service`);
//!   - "net.admin": everything.
//!
//! Port 5353 (MDNS_PORT) is bound by nobody, net.admin included: it is
//! the mDNS socket's, which MDNS_BIND makes.
//!
//! Here, not in the service, so the rule is host-tested.

/// Ports below this are a machine's own services' (abi::net's
/// PORTS_FOR_ALL, K56).
pub const PORTS_FOR_ALL: u16 = 1024;

/// SSH's port (RFC 4253 4.1): the one "net.ssh" adds.
pub const SSH_PORT: u16 = 22;

/// The request channel a message came on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    /// "net".
    Net,
    /// "net.ssh": "net", and listening on SSH_PORT.
    Ssh,
    /// "net.mdns" (mdns-1): the mDNS socket and the interfaces, and
    /// nothing else of "net"'s (`may_ask`) - mdnsd parses what anyone on
    /// the link sends, and a broken one must not open connections.
    Mdns,
    /// "net.admin".
    Admin,
}

/// Whether the Multicast DNS socket may be made (mdns-1).
pub fn may_bind_mdns(asker: Asker) -> bool {
    asker == Asker::Mdns
}

/// Whether `asker` may make request `op` at all: "net.mdns" only the
/// ones in `mdns_ops` (net.rs: MdnsBind, Interfaces, Info6); every other
/// channel every request (each then checks its own rules).
pub fn may_ask(asker: Asker, op: u8, mdns_ops: &[u8]) -> bool {
    asker != Asker::Mdns || mdns_ops.contains(&op)
}

/// Whether a UDP socket may be bound to `asked` (0: any free one).
pub fn may_bind(asked: u16, asker: Asker) -> bool {
    asked != crate::MDNS_PORT && may_use(asked, asker)
}

/// The rule of K56: net.admin's any port, everyone's 0 and 1024 up.
fn may_use(asked: u16, asker: Asker) -> bool {
    asker == Asker::Admin || asked == 0 || asked >= PORTS_FOR_ALL
}

/// Whether a TCP listener may be made on `asked` (0: any free one).
pub fn may_listen(asked: u16, asker: Asker) -> bool {
    may_use(asked, asker) || (asker == Asker::Ssh && asked == SSH_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_5353_is_the_mdns_sockets_alone() {
        for asker in [Asker::Net, Asker::Ssh, Asker::Mdns, Asker::Admin] {
            assert!(!may_bind(crate::MDNS_PORT, asker), "{asker:?}");
            assert!(may_listen(crate::MDNS_PORT, asker), "TCP's 5353 is not mDNS's: {asker:?}");
            assert_eq!(may_bind_mdns(asker), asker == Asker::Mdns);
        }
        assert!(!may_bind(80, Asker::Mdns) && may_bind(0, Asker::Mdns));
    }

    #[test]
    fn net_mdns_asks_only_its_own_requests() {
        let ops = [30, 7, 9];
        for op in 0..=255u8 {
            assert_eq!(may_ask(Asker::Mdns, op, &ops), ops.contains(&op), "{op}");
            for asker in [Asker::Net, Asker::Ssh, Asker::Admin] {
                assert!(may_ask(asker, op, &ops));
            }
        }
    }

    #[test]
    fn net_ssh_adds_listening_on_22_and_nothing_else() {
        for asker in [Asker::Net, Asker::Ssh, Asker::Admin] {
            // Everyone: any free port, and 1024 up.
            for port in [0, 1024, 2222, 65535] {
                assert!(may_bind(port, asker) && may_listen(port, asker), "{asker:?} {port}");
            }
        }
        // Below 1024: net.admin's, and 22 for listening on net.ssh.
        for port in [1, 21, 22, 23, 80, 443, 1023] {
            assert!(!may_bind(port, Asker::Net) && !may_listen(port, Asker::Net), "net {port}");
            assert!(may_bind(port, Asker::Admin) && may_listen(port, Asker::Admin), "admin {port}");
            assert!(!may_bind(port, Asker::Ssh), "net.ssh binds no UDP port {port}");
            assert_eq!(may_listen(port, Asker::Ssh), port == SSH_PORT, "net.ssh listening on {port}");
        }
    }
}
