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
//!   - "net.admin": everything.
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
    /// "net.admin".
    Admin,
}

/// Whether a UDP socket may be bound to `asked` (0: any free one).
pub fn may_bind(asked: u16, asker: Asker) -> bool {
    asker == Asker::Admin || asked == 0 || asked >= PORTS_FOR_ALL
}

/// Whether a TCP listener may be made on `asked` (0: any free one).
pub fn may_listen(asked: u16, asker: Asker) -> bool {
    may_bind(asked, asker) || (asker == Asker::Ssh && asked == SSH_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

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
