//! Named AF_UNIX sockets (unix-named-1): the listeners' ports, and the
//! checks SOCK_BIND and SOCK_CONNECT make before the service touches
//! one.
//!
//! The file service is where a program that listens on a path and one
//! that connects to it meet, and nothing more (docs/journal's
//! unix-named-1 has the design):
//!
//!   - the name is a socket node of the store (`Store::make_socket`),
//!     made where the binder's channel may make a file, and listed,
//!     stat'ed, renamed and removed as any;
//!   - the listener's *port* - an end of a channel whose other end the
//!     listener keeps - is kept here, in memory only, by the node's path
//!     (`Ports`): moved by a rename, let go by a remove;
//!   - a connect is checked as opening the node to write would be, then
//!     the connector's own end of a new channel is sent into the port.
//!     The service keeps nothing of the connection, and never carries a
//!     byte of it.
//!
//! A handle here is a number (the service's), as /shm's objects are: the
//! sending and closing are the caller's, so all of this is host-tested.

use alloc::string::String;
use alloc::vec::Vec;

use crate::nodes::Nodes;
use crate::protocol::{self, Kind, Request, Status};
use crate::{Access, Store};

/// Most ports at once in one service: past them, a bind first lets go
/// of every port whose listener is gone, then is refused Full.
pub const PORTS_MAX: usize = 256;

/// One listener's port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// Its number, never given twice while the service runs: its name
    /// in the service's hold ("port.ID", `Ports::take_held`).
    pub id: u64,
    /// The node's path from the service's root.
    pub path: String,
    /// SOCK_TYPE_STREAM or SOCK_TYPE_SEQPACKET.
    pub kind: u64,
    /// The binder's pid, as its library said it (a claim, not proof).
    pub pid: u32,
    /// The service's end of the port.
    pub channel: u64,
}

impl Port {
    /// What the hold keeps of it beside its channel: the type, the pid
    /// and the path.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.path.len());
        out.extend_from_slice(&self.kind.to_le_bytes());
        out.extend_from_slice(&self.pid.to_le_bytes());
        out.extend_from_slice(self.path.as_bytes());
        out
    }

    /// `to_bytes`, read back.
    pub fn from_bytes(id: u64, bytes: &[u8], channel: u64) -> Option<Port> {
        let kind = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
        let pid = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
        let path = String::from(core::str::from_utf8(bytes.get(12..)?).ok()?);
        kind_of(kind).ok()?;
        Some(Port { id, path, kind, pid, channel })
    }
}

/// What the service's hold must be told (K146: a service started again
/// takes its ports back, and its listeners never know).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// The port with this id is new or moved: kept again, as it is now.
    Keep(u64),
    /// The port with this id is gone.
    Forget(u64),
}

/// What a send into a port did (the caller's `taaj::send`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// The connection is in the listener's queue.
    Delivered,
    /// The queue is full: nothing sent, the connection's end still the
    /// caller's.
    Full,
    /// The listener let go of its end: it is gone.
    Closed,
}

/// The listeners' ports, by their nodes' paths.
#[derive(Debug, Default)]
pub struct Ports {
    ports: Vec<Port>,
    /// The next port's id.
    next: u64,
    /// What the hold has not been told yet.
    held: Vec<Held>,
}

/// Whether `path` is `dir` or under it.
fn at_or_under(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

impl Ports {
    pub fn new() -> Ports {
        Ports::default()
    }

    /// How many ports are kept.
    pub fn len(&self) -> usize {
        self.ports.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ports.is_empty()
    }

    /// The port with this id, if it is kept.
    pub fn get(&self, id: u64) -> Option<&Port> {
        self.ports.iter().find(|port| port.id == id)
    }

    /// What the hold has to be told since it was last asked.
    pub fn take_held(&mut self) -> Vec<Held> {
        core::mem::take(&mut self.held)
    }

    /// A port the hold kept, taken back by a service started again (its
    /// id given anew, the old name the caller's to forget); none if
    /// another is kept at its path.
    pub fn restore(&mut self, mut port: Port) -> Option<u64> {
        if self.ports.iter().any(|kept| kept.path == port.path) || self.ports.len() >= PORTS_MAX {
            return None;
        }
        port.id = self.next_id();
        self.held.push(Held::Keep(port.id));
        let id = port.id;
        self.ports.push(port);
        Some(id)
    }

    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// The port at `at` taken out, the hold told.
    fn take_out(&mut self, at: usize) -> u64 {
        let port = self.ports.swap_remove(at);
        self.held.push(Held::Forget(port.id));
        port.channel
    }

    /// A port kept for the node at `path`, just made. A port already kept
    /// there (its node gone behind the service's back - a roll back)
    /// is let go: its channel is among the handles returned, for the
    /// caller to close, with those of listeners found gone (`gone`) if
    /// the table was full. Full, and nothing kept, if it still is.
    pub fn bind(&mut self, path: &str, kind: u64, pid: u32, channel: u64, gone: impl Fn(u64) -> bool) -> Result<Vec<u64>, Status> {
        let mut closing = Vec::new();
        if let Some(at) = self.ports.iter().position(|port| port.path == path) {
            closing.push(self.take_out(at));
        }
        if self.ports.len() >= PORTS_MAX {
            let mut at = 0;
            while at < self.ports.len() {
                if gone(self.ports[at].channel) {
                    closing.push(self.take_out(at));
                } else {
                    at += 1;
                }
            }
            if self.ports.len() >= PORTS_MAX {
                return Err(Status::Full);
            }
        }
        let id = self.next_id();
        self.ports.push(Port { id, path: String::from(path), kind, pid, channel });
        self.held.push(Held::Keep(id));
        Ok(closing)
    }

    /// A connection of type `kind` to the listener at `path` (whose node
    /// the caller found a socket): `send` sends the connector's end into
    /// the port it is given. The listener's pid; Refused if no listener
    /// is kept there or it is gone (its port then let go: the handle
    /// returned with the refusal, for the caller to close), WrongType
    /// for another type, WouldBlock if its queue is full.
    pub fn connect(&mut self, path: &str, kind: u64, send: impl FnOnce(u64) -> Sent) -> Result<u32, (Status, Option<u64>)> {
        let at = self.ports.iter().position(|port| port.path == path).ok_or((Status::Refused, None))?;
        let port = &self.ports[at];
        if port.kind != kind {
            return Err((Status::WrongType, None));
        }
        match send(port.channel) {
            Sent::Delivered => Ok(port.pid),
            Sent::Full => Err((Status::WouldBlock, None)),
            Sent::Closed => Err((Status::Refused, Some(self.take_out(at)))),
        }
    }

    /// The node at `path` was removed: its port, if one is kept, to close.
    pub fn removed(&mut self, path: &str) -> Option<u64> {
        let at = self.ports.iter().position(|port| port.path == path)?;
        Some(self.take_out(at))
    }

    /// What was at `from` - a socket node, or a directory with some in
    /// it - is at `to` now: their ports follow. A port kept at `to`
    /// itself was of the node the rename replaced: returned, to close.
    pub fn renamed(&mut self, from: &str, to: &str) -> Option<u64> {
        if from == to {
            return None;
        }
        let replaced = self.removed(to);
        for port in &mut self.ports {
            if at_or_under(&port.path, from) {
                port.path = alloc::format!("{to}{}", &port.path[from.len()..]);
                self.held.push(Held::Keep(port.id));
            }
        }
        replaced
    }

    /// Every port, let go: the service is going (their channels, to
    /// close).
    pub fn take_all(&mut self) -> Vec<u64> {
        let ports: Vec<Port> = self.ports.drain(..).collect();
        self.held.extend(ports.iter().map(|port| Held::Forget(port.id)));
        ports.into_iter().map(|port| port.channel).collect()
    }
}

/// The mode and pid in SOCK_BIND's `data`; BadRequest if short.
fn mode_and_pid(data: &[u8]) -> Result<(u16, u32), Status> {
    let mode = data.get(..4).ok_or(Status::BadRequest)?;
    let pid = data.get(4..8).ok_or(Status::BadRequest)?;
    let mode = u32::from_le_bytes([mode[0], mode[1], mode[2], mode[3]]);
    Ok(((mode & 0o7777) as u16, u32::from_le_bytes([pid[0], pid[1], pid[2], pid[3]])))
}

/// A known socket type in `number`.
fn kind_of(number: u64) -> Result<u64, Status> {
    match number {
        protocol::SOCK_TYPE_STREAM | protocol::SOCK_TYPE_SEQPACKET => Ok(number),
        _ => Err(Status::BadRequest),
    }
}

/// What a SOCK_BIND asks, checked and done in the store: the node made
/// where the channel `id` may make a file. Its path, type and the
/// binder's pid, for the port to be kept by.
pub fn bind_node(nodes: &mut Nodes, store: &mut impl Store, id: crate::nodes::NodeId, request: &Request) -> Result<(String, u64, u32), Status> {
    let kind = kind_of(request.number)?;
    let (mode, pid) = mode_and_pid(request.data)?;
    if crate::names(request.name).next().is_none() {
        return Err(Status::Exists);
    }
    let (path, access) = nodes.resolve(id, request.name)?;
    if access == Access::ReadOnly || store.read_only() {
        return Err(Status::ReadOnly);
    }
    store.make_socket(&path, mode)?;
    if nodes.watching {
        nodes.note(crate::watch::Change::new(crate::watch::What::Made, &path));
    }
    Ok((path, kind, pid))
}

/// What a SOCK_CONNECT asks, checked: the node `request.name` names on
/// channel `id`, if that channel may write it - as opening it to write
/// would need - and it is a socket. Its path, the type asked, and the
/// connector's pid. A symbolic link as the last name: Link, for the
/// client to follow (`Nodes::link_answer`).
pub fn connect_node(nodes: &Nodes, store: &mut impl Store, id: crate::nodes::NodeId, request: &Request) -> Result<(String, u64, u32), Status> {
    let kind = kind_of(request.number)?;
    let pid = request.data.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(Status::BadRequest)?;
    let (path, access) = nodes.resolve(id, request.name)?;
    // Whether there is anything there is told before whether the
    // channel may write it, as OPEN does.
    let found = store.stat(&path)?.0;
    if access == Access::ReadOnly || store.read_only() {
        return Err(Status::ReadOnly);
    }
    match found {
        Kind::Socket => Ok((path, kind, pid)),
        Kind::Symlink => Err(Status::Link),
        // Linux's connect to a file or a directory: ECONNREFUSED.
        Kind::File | Kind::Directory => Err(Status::Refused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::{ROOT, ROOT_READ_ONLY};
    use crate::ram::RamStore;

    fn bind_request(name: &str, mode: u32, pid: u32) -> (alloc::vec::Vec<u8>, String) {
        let mut data = alloc::vec::Vec::new();
        data.extend_from_slice(&mode.to_le_bytes());
        data.extend_from_slice(&pid.to_le_bytes());
        (data, String::from(name))
    }

    fn bind(nodes: &mut Nodes, store: &mut RamStore, id: crate::nodes::NodeId, name: &str, kind: u64) -> Result<(String, u64, u32), Status> {
        let (data, name) = bind_request(name, 0o755, 7);
        bind_node(nodes, store, id, &Request { op: protocol::SOCK_BIND, name: &name, number: kind, data: &data })
    }

    fn connect(nodes: &Nodes, store: &mut RamStore, id: crate::nodes::NodeId, name: &str, kind: u64) -> Result<(String, u64, u32), Status> {
        connect_node(nodes, store, id, &Request { op: protocol::SOCK_CONNECT, name, number: kind, data: &9u32.to_le_bytes() })
    }

    #[test]
    fn a_bind_makes_a_socket_node_where_a_file_could_be_made() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM), Ok((String::from("s"), 1, 7)));
        assert_eq!(store.stat("s"), Ok((Kind::Socket, 0)));
        assert_eq!(store.metadata("s").map(|meta| meta.mode), Ok(0o755));
        // Taken: whatever holds the name, EADDRINUSE.
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM), Err(Status::Exists));
        store.write("f", 0, b"x").unwrap();
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "f", protocol::SOCK_TYPE_STREAM), Err(Status::Exists));
        // A channel for reading may not make one; nor in a directory not there.
        assert_eq!(bind(&mut nodes, &mut store, ROOT_READ_ONLY, "t", protocol::SOCK_TYPE_STREAM), Err(Status::ReadOnly));
        assert_eq!(store.stat("t"), Err(Status::NotFound));
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "no/t", protocol::SOCK_TYPE_STREAM), Err(Status::NotFound));
        // Nor of a type not known, nor without its mode and pid, nor at the root.
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "u", 2), Err(Status::BadRequest));
        let short = Request { op: protocol::SOCK_BIND, name: "u", number: 1, data: &[0; 4] };
        assert_eq!(bind_node(&mut nodes, &mut store, ROOT, &short), Err(Status::BadRequest));
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "", protocol::SOCK_TYPE_STREAM), Err(Status::Exists));
        assert_eq!(store.stat("u"), Err(Status::NotFound));
    }

    #[test]
    fn a_socket_node_is_listed_removed_and_renamed_as_a_file_and_holds_nothing() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        store.make_directory("d").unwrap();
        bind(&mut nodes, &mut store, ROOT, "d/s", protocol::SOCK_TYPE_STREAM).unwrap();
        let mut seen = alloc::vec::Vec::new();
        store.list("d", 0, &mut |name, kind, size| {
            seen.push((String::from(name), kind, size));
            true
        }).unwrap();
        assert_eq!(seen, alloc::vec![(String::from("s"), Kind::Socket, 0)]);
        let mut out = [0u8; 8];
        assert_eq!(store.read("d/s", 0, &mut out), Err(Status::NotSupported));
        assert_eq!(store.write("d/s", 0, b"x"), Err(Status::NotSupported));
        assert_eq!(store.list("d/s", 0, &mut |_, _, _| true), Err(Status::NotDirectory));
        assert_eq!(store.stat("d/s/x"), Err(Status::NotDirectory));
        store.rename("d", "e").unwrap();
        assert_eq!(store.stat("e/s"), Ok((Kind::Socket, 0)));
        store.remove("e/s").unwrap();
        assert_eq!(store.stat("e/s"), Err(Status::NotFound));
    }

    #[test]
    fn a_connect_needs_a_socket_a_channel_that_may_write_it_and_says_why_not() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        bind(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM).unwrap();
        store.write("f", 0, b"x").unwrap();
        store.make_directory("d").unwrap();
        assert_eq!(connect(&nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM), Ok((String::from("s"), 1, 9)));
        // The type is the port's to compare: asked here as given.
        assert_eq!(connect(&nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_SEQPACKET), Ok((String::from("s"), 5, 9)));
        assert_eq!(connect(&nodes, &mut store, ROOT_READ_ONLY, "s", protocol::SOCK_TYPE_STREAM), Err(Status::ReadOnly));
        assert_eq!(connect(&nodes, &mut store, ROOT, "none", protocol::SOCK_TYPE_STREAM), Err(Status::NotFound));
        // Nothing found is told first, even to a channel for reading.
        assert_eq!(connect(&nodes, &mut store, ROOT_READ_ONLY, "none", protocol::SOCK_TYPE_STREAM), Err(Status::NotFound));
        assert_eq!(connect(&nodes, &mut store, ROOT, "f", protocol::SOCK_TYPE_STREAM), Err(Status::Refused));
        assert_eq!(connect(&nodes, &mut store, ROOT, "d", protocol::SOCK_TYPE_STREAM), Err(Status::Refused));
        assert_eq!(connect(&nodes, &mut store, ROOT, "s", 3), Err(Status::BadRequest));
        let no_pid = Request { op: protocol::SOCK_CONNECT, name: "s", number: 1, data: &[] };
        assert_eq!(connect_node(&nodes, &mut store, ROOT, &no_pid), Err(Status::BadRequest));
    }

    #[test]
    fn a_port_takes_connections_of_its_type_until_its_listener_goes() {
        let mut ports = Ports::new();
        assert_eq!(ports.bind("a", 1, 70, 100, |_| false), Ok(alloc::vec![]));
        // Delivered: the listener's pid; into its port.
        let mut into = None;
        assert_eq!(ports.connect("a", 1, |port| { into = Some(port); Sent::Delivered }), Ok(70));
        assert_eq!(into, Some(100));
        // Another type: WrongType, nothing sent.
        assert_eq!(ports.connect("a", 5, |_| panic!("sent")), Err((Status::WrongType, None)));
        // A full queue: WouldBlock, the port kept.
        assert_eq!(ports.connect("a", 1, |_| Sent::Full), Err((Status::WouldBlock, None)));
        assert_eq!(ports.len(), 1);
        // No port there: Refused.
        assert_eq!(ports.connect("b", 1, |_| panic!("sent")), Err((Status::Refused, None)));
        // The listener gone: Refused, and its port let go to be closed.
        assert_eq!(ports.connect("a", 1, |_| Sent::Closed), Err((Status::Refused, Some(100))));
        assert!(ports.is_empty());
        assert_eq!(ports.connect("a", 1, |_| panic!("sent")), Err((Status::Refused, None)));
    }

    #[test]
    fn ports_follow_renames_and_go_with_removes() {
        let mut ports = Ports::new();
        ports.bind("d/a", 1, 1, 10, |_| false).unwrap();
        ports.bind("d/b/c", 1, 1, 11, |_| false).unwrap();
        ports.bind("dd", 1, 1, 12, |_| false).unwrap();
        ports.bind("x", 1, 1, 13, |_| false).unwrap();
        assert_eq!(ports.renamed("d", "e"), None);
        let at = |ports: &mut Ports, path: &str| ports.connect(path, 1, |port| if port > 0 { Sent::Delivered } else { Sent::Full }).is_ok();
        assert!(at(&mut ports, "e/a") && at(&mut ports, "e/b/c"));
        assert!(!at(&mut ports, "d/a"));
        // "dd" is not in "d".
        assert!(at(&mut ports, "dd"));
        // A rename onto a socket: the replaced node's port to close.
        assert_eq!(ports.renamed("e/a", "x"), Some(13));
        let mut into = None;
        ports.connect("x", 1, |port| { into = Some(port); Sent::Delivered }).unwrap();
        assert_eq!(into, Some(10));
        assert_eq!(ports.renamed("x", "x"), None);
        assert_eq!(ports.removed("x"), Some(10));
        assert_eq!(ports.removed("x"), None);
        let mut all = ports.take_all();
        all.sort();
        assert_eq!(all, alloc::vec![11, 12]);
    }

    #[test]
    fn the_hold_is_told_of_every_port_made_moved_and_gone_and_one_comes_back() {
        let mut ports = Ports::new();
        ports.bind("a", 1, 3, 10, |_| false).unwrap();
        ports.bind("d/b", 5, 4, 11, |_| false).unwrap();
        assert_eq!(ports.take_held(), alloc::vec![Held::Keep(1), Held::Keep(2)]);
        assert_eq!(ports.take_held(), alloc::vec![]);
        ports.renamed("d", "e");
        assert_eq!(ports.take_held(), alloc::vec![Held::Keep(2)]);
        assert_eq!(ports.get(2).map(|port| port.path.as_str()), Some("e/b"));
        let kept = ports.get(2).unwrap().to_bytes();
        ports.removed("a");
        assert_eq!(ports.connect("e/b", 5, |_| Sent::Closed), Err((Status::Refused, Some(11))));
        assert_eq!(ports.take_held(), alloc::vec![Held::Forget(1), Held::Forget(2)]);
        // A service started again: the port as the hold kept it.
        let mut again = Ports::new();
        let port = Port::from_bytes(2, &kept, 21).unwrap();
        assert_eq!((port.path.as_str(), port.kind, port.pid, port.channel), ("e/b", 5, 4, 21));
        assert_eq!(again.restore(port.clone()), Some(1));
        assert_eq!(again.take_held(), alloc::vec![Held::Keep(1)]);
        assert_eq!(again.restore(port), None);
        assert_eq!(again.connect("e/b", 5, |port| if port == 21 { Sent::Delivered } else { Sent::Full }), Ok(4));
        assert_eq!(Port::from_bytes(1, &kept[..11], 1), None);
        assert_eq!(Port::from_bytes(1, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1), None);
    }

    #[test]
    fn a_full_table_lets_go_of_gone_listeners_first_and_a_stale_port_is_replaced() {
        let mut ports = Ports::new();
        for at in 0..PORTS_MAX as u64 {
            ports.bind(&alloc::format!("s{at}"), 1, 0, at, |_| false).unwrap();
        }
        // Nobody gone: Full, nothing kept.
        assert_eq!(ports.bind("new", 1, 0, 999, |_| false), Err(Status::Full));
        assert_eq!(ports.len(), PORTS_MAX);
        // The even ones gone: let go, to close, and the new one kept.
        let mut closing = ports.bind("new", 1, 0, 999, |channel| channel % 2 == 0).unwrap();
        closing.sort();
        assert_eq!(closing, (0..PORTS_MAX as u64).step_by(2).collect::<alloc::vec::Vec<_>>());
        assert_eq!(ports.len(), PORTS_MAX / 2 + 1);
        // A port kept where a new node is bound (its node went behind the
        // service's back): replaced, the old one to close.
        assert_eq!(ports.bind("new", 1, 0, 1000, |_| false), Ok(alloc::vec![999]));
        assert_eq!(ports.len(), PORTS_MAX / 2 + 1);
    }
}
