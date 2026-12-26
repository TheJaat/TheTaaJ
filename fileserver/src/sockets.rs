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

/// Most ports at once of one client (unix-named-2, `Node::client`: the
/// channel a bind comes on and those opened from it - a session's view
/// or /tmp, shared by its programs; a program's private root, where a
/// program given a root sends its binds; the root's own channel, for
/// what is still sent there): past them, a bind first lets go of that
/// client's ports whose listeners are gone, then is refused Full - so
/// that one client with a directory it may write cannot take the whole
/// table and refuse every other's bind. Not a bound on a program that
/// holds a root: it may open as many clients as it likes there (the
/// service cannot tell who sends; the journal's Not done) - PORTS_MAX
/// is.
pub const CLIENT_PORTS_MAX: usize = 32;

/// Most ports at once of the clients made from a root (the third
/// review): the roots' own and every twin of one (`nodes::ROOT_POOL`),
/// together - half the table, so that however many twins a root holder
/// opens, sessions (a view, a /tmp directory: opened, not twinned) keep
/// the other half.
pub const ROOT_POOL_MAX: usize = PORTS_MAX / 2;

/// Whether `client` is one of a root's holders' (`ROOT_POOL_MAX`).
pub fn from_root(client: u64) -> bool {
    client == crate::nodes::ROOT as u64 || client == crate::nodes::ROOT_READ_ONLY as u64 || client & crate::nodes::ROOT_POOL != 0
}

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
    /// The client that bound it (`Node::client`) - kept in the hold, and
    /// a service started again's number for it once taken back
    /// (`Nodes::restored_client`).
    pub client: u64,
    /// Which node it was bound for (`Store::socket_identity`,
    /// unix-named-2): a connect reaching another node at the path - one
    /// a roll back, a clone or a mount put there - is refused, and the
    /// port let go.
    pub node: u64,
    /// The service's end of the port.
    pub channel: u64,
}

impl Port {
    /// What the hold keeps of it beside its channel: the type, the pid,
    /// the node, the client and the path.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(28 + self.path.len());
        out.extend_from_slice(&self.kind.to_le_bytes());
        out.extend_from_slice(&self.pid.to_le_bytes());
        out.extend_from_slice(&self.node.to_le_bytes());
        out.extend_from_slice(&self.client.to_le_bytes());
        out.extend_from_slice(self.path.as_bytes());
        out
    }

    /// `to_bytes`, read back: the client as the service that kept it
    /// numbered it, for the caller to make its own
    /// (`Nodes::restored_client`).
    pub fn from_bytes(id: u64, bytes: &[u8], channel: u64) -> Option<Port> {
        let kind = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
        let pid = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
        let node = u64::from_le_bytes(bytes.get(12..20)?.try_into().ok()?);
        let client = u64::from_le_bytes(bytes.get(20..28)?.try_into().ok()?);
        let path = String::from(core::str::from_utf8(bytes.get(28..)?).ok()?);
        kind_of(kind).ok()?;
        Some(Port { id, path, kind, pid, client, node, channel })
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
    /// The queue is full, or the kernel had no room for the message
    /// (OutOfMemory): nothing sent, the connection's end still the
    /// caller's. A refusal for now - WouldBlock, EAGAIN - and the port
    /// kept.
    Full,
    /// Refused for what was sent, not for the port (the end not
    /// movable: InvalidArgument, a right missing, not a handle): nothing
    /// sent, the end still the caller's, the port kept - Refused,
    /// ECONNREFUSED. Only `Closed` says the listener is gone.
    Refused,
    /// The listener let go of its end (PeerClosed): it is gone.
    Closed,
}

/// Why the kernel refused a send into a port (the caller's
/// `taaj::send`'s error, in the words `sent` needs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// The port's queue is full.
    QueueFull,
    /// The kernel had no room for the message.
    OutOfMemory,
    /// The listener let go of its end.
    PeerClosed,
    /// Anything else: about what was sent, or about the port itself.
    Other,
}

/// What a send into a port did, from what the kernel said and - only
/// asked for a refusal that could be either's - whether the port is
/// still a channel's end the service may send on and look at
/// (`port_usable`; the service asks the kernel without waiting): a port
/// that is not was the listener's doing, and it is let go, as one whose
/// listener left (unix-named-2's second review). A refusal of what the
/// connector sent never costs the listener its port.
pub fn sent(outcome: Result<(), SendError>, port_usable: impl FnOnce() -> bool) -> Sent {
    match outcome {
        Ok(()) => Sent::Delivered,
        Err(SendError::QueueFull | SendError::OutOfMemory) => Sent::Full,
        Err(SendError::PeerClosed) => Sent::Closed,
        Err(SendError::Other) if port_usable() => Sent::Refused,
        Err(SendError::Other) => Sent::Closed,
    }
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
    /// id given anew, the old name the caller's to forget; its client
    /// the caller's number for the one that bound it, counted against
    /// that client's share as before); none if another is kept at its
    /// path, or the table is full.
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

    /// How many ports `client` has, the one at `path` not counted: a
    /// bind there succeeds only if nothing is at `path`, so a port kept
    /// there is a stale one, which `bind` replaces.
    fn count(&self, client: u64, path: &str) -> usize {
        self.ports.iter().filter(|port| port.client == client && port.path != path).count()
    }

    /// Every port that `which` picks and whose listener is `gone`, let
    /// go: their channels, to close.
    fn sweep(&mut self, which: impl Fn(&Port) -> bool, gone: &impl Fn(u64) -> bool, closing: &mut Vec<u64>) {
        let mut at = 0;
        while at < self.ports.len() {
            if which(&self.ports[at]) && gone(self.ports[at].channel) {
                closing.push(self.take_out(at));
            } else {
                at += 1;
            }
        }
    }

    /// Room for one more port, `client`'s, at `path` (unix-named-2:
    /// asked before the node is made, so a bind refused for want of room
    /// changes nothing in the store - not even its version). A client at
    /// CLIENT_PORTS_MAX first lets go of its own ports whose listeners
    /// are `gone`; a root holder's at a full pool (`ROOT_POOL_MAX`), the
    /// pool's; a full table, of everyone's. The channels let go are
    /// returned to be closed, whether or not that made room; Full if it
    /// did not.
    pub fn make_room(&mut self, client: u64, path: &str, gone: impl Fn(u64) -> bool) -> (Vec<u64>, Result<(), Status>) {
        let mut closing = Vec::new();
        if self.count(client, path) >= CLIENT_PORTS_MAX {
            self.sweep(|port| port.client == client && port.path != path, &gone, &mut closing);
        }
        let pooled = from_root(client);
        let in_pool = |ports: &Ports| ports.ports.iter().filter(|port| from_root(port.client) && port.path != path).count();
        if pooled && in_pool(self) >= ROOT_POOL_MAX {
            self.sweep(|port| from_root(port.client) && port.path != path, &gone, &mut closing);
        }
        let others = |ports: &Ports| ports.ports.iter().filter(|port| port.path != path).count();
        if others(self) >= PORTS_MAX {
            self.sweep(|port| port.path != path, &gone, &mut closing);
        }
        let full = self.count(client, path) >= CLIENT_PORTS_MAX || others(self) >= PORTS_MAX || (pooled && in_pool(self) >= ROOT_POOL_MAX);
        let room = if full { Err(Status::Full) } else { Ok(()) };
        (closing, room)
    }

    /// A port kept for the node at `path`, just made - `node` its
    /// identity (`Store::socket_identity`), bound by `client`. A port
    /// already kept there (its node gone behind the service's back - a
    /// roll back) is let go, and so are those `make_room` lets go: their
    /// channels returned, to close. Full, and nothing kept, if there is
    /// no room (`make_room` asked first says so before the node is made).
    pub fn bind(&mut self, path: &str, kind: u64, pid: u32, client: u64, node: u64, channel: u64, gone: impl Fn(u64) -> bool) -> (Vec<u64>, Result<(), Status>) {
        let (mut closing, room) = self.make_room(client, path, gone);
        if room.is_err() {
            return (closing, room);
        }
        if let Some(at) = self.ports.iter().position(|port| port.path == path) {
            closing.push(self.take_out(at));
        }
        let id = self.next_id();
        self.ports.push(Port { id, path: String::from(path), kind, pid, client, node, channel });
        self.held.push(Held::Keep(id));
        (closing, Ok(()))
    }

    /// A connection of type `kind` to the listener at `path`, whose node
    /// the caller found a socket with identity `node`: `send` sends the
    /// connector's end into the port it is given. The listener's pid;
    /// Refused if no listener is kept there, or it is gone, or it was
    /// bound for another node than the one there now (unix-named-2: a
    /// roll back, a clone or a mount put it there) - the port then let
    /// go: its channel returned with the refusal, for the caller to
    /// close; WrongType for another type; WouldBlock if its queue is
    /// full or the kernel has no room now; Refused, the port kept, if
    /// the send refused what it was given.
    pub fn connect(&mut self, path: &str, kind: u64, node: u64, send: impl FnOnce(u64) -> Sent) -> Result<u32, (Status, Option<u64>)> {
        let at = self.ports.iter().position(|port| port.path == path).ok_or((Status::Refused, None))?;
        let port = &self.ports[at];
        if port.node != node {
            return Err((Status::Refused, Some(self.take_out(at))));
        }
        if port.kind != kind {
            return Err((Status::WrongType, None));
        }
        match send(port.channel) {
            Sent::Delivered => Ok(port.pid),
            Sent::Full => Err((Status::WouldBlock, None)),
            Sent::Refused => Err((Status::Refused, None)),
            Sent::Closed => Err((Status::Refused, Some(self.take_out(at)))),
        }
    }

    /// A connect found `identity` at `path` (`Store::socket_identity`):
    /// a port kept there for another node, or where there is no socket
    /// now (NotFound, NotSupported), is stale - its listener never to be
    /// reached by that path again - and let go: its channel, to close
    /// (unix-named-2's second review). Any other refusal (a disk not
    /// there now) says nothing of the node: the port kept.
    pub fn stale(&mut self, path: &str, identity: Result<u64, Status>) -> Option<u64> {
        let at = self.ports.iter().position(|port| port.path == path)?;
        let stale = match identity {
            Ok(node) => node != self.ports[at].node,
            Err(status) => matches!(status, Status::NotFound | Status::NotSupported),
        };
        stale.then(|| self.take_out(at))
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

/// What a SOCK_BIND made: the node's path, the socket's type, the
/// binder's pid and the node's identity - what its port is kept by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    pub path: String,
    pub kind: u64,
    pub pid: u32,
    pub node: u64,
}

/// What a SOCK_BIND asks, checked and done in the store: the node made
/// where the channel `id` may make a file - once `room` (the ports'
/// `make_room`, given the path) says a port may be kept for it, so a
/// bind refused for want of room makes nothing (unix-named-2).
pub fn bind_node(nodes: &mut Nodes, store: &mut impl Store, id: crate::nodes::NodeId, request: &Request, room: impl FnOnce(&str) -> Result<(), Status>) -> Result<Bound, Status> {
    let kind = kind_of(request.number)?;
    let (mode, pid) = mode_and_pid(request.data)?;
    if crate::names(request.name).next().is_none() {
        return Err(Status::Exists);
    }
    let (path, access) = nodes.resolve(id, request.name)?;
    if access == Access::ReadOnly || store.read_only() {
        return Err(Status::ReadOnly);
    }
    // Taken, whatever is there: told before Full, as Linux's EADDRINUSE.
    match store.stat(&path) {
        Err(Status::NotFound) => {}
        Ok(_) => return Err(Status::Exists),
        Err(status) => return Err(status),
    }
    room(&path)?;
    store.make_socket(&path, mode)?;
    let node = match store.socket_identity(&path) {
        Ok(node) => node,
        Err(status) => {
            // A node no port can be kept for: not left behind.
            let _ = store.remove(&path);
            return Err(status);
        }
    };
    Ok(Bound { path, kind, pid, node })
}

/// A bind's node made, and its port kept: noted for the watches, if any
/// (`Nodes::note` asks; the second review: not before the port is kept -
/// a bind refused after `bind_node` removes the node again, and a watch
/// would have been told of a node never there).
pub fn bound_note(nodes: &mut Nodes, path: &str) {
    nodes.note(crate::watch::Change::new(crate::watch::What::Made, path));
}

/// A SOCK_CONNECT on channel `id` to `name` was refused before it
/// reached a port (`connect_node`): a port kept at the path it names,
/// stale now (`Ports::stale`), let go - its channel, to close.
pub fn forget_stale(nodes: &Nodes, store: &mut impl Store, ports: &mut Ports, id: crate::nodes::NodeId, name: &str) -> Option<u64> {
    let (path, _) = nodes.resolve(id, name).ok()?;
    if ports.ports.iter().all(|port| port.path != path) {
        return None;
    }
    let identity = store.socket_identity(&path);
    ports.stale(&path, identity)
}

/// What a SOCK_CONNECT asks, checked: the node `request.name` names on
/// channel `id`, if that channel may write it - as opening it to write
/// would need - and it is a socket. Its path, the type asked, the
/// connector's pid and the node's identity (`Bound`'s fields). A
/// symbolic link as the last name: Link, for the client to follow
/// (`Nodes::link_answer`).
pub fn connect_node(nodes: &Nodes, store: &mut impl Store, id: crate::nodes::NodeId, request: &Request) -> Result<Bound, Status> {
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
        Kind::Socket => {
            let node = store.socket_identity(&path)?;
            Ok(Bound { path, kind, pid, node })
        }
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

    /// A SOCK_BIND's checks and node, with room for its port.
    fn bind(nodes: &mut Nodes, store: &mut impl Store, id: crate::nodes::NodeId, name: &str, kind: u64) -> Result<(String, u64, u32), Status> {
        bind_with(nodes, store, id, name, kind, |_| Ok(())).map(|bound| (bound.path, bound.kind, bound.pid))
    }

    fn bind_with(nodes: &mut Nodes, store: &mut impl Store, id: crate::nodes::NodeId, name: &str, kind: u64, room: impl FnOnce(&str) -> Result<(), Status>) -> Result<Bound, Status> {
        let (data, name) = bind_request(name, 0o755, 7);
        bind_node(nodes, store, id, &Request { op: protocol::SOCK_BIND, name: &name, number: kind, data: &data }, room)
    }

    fn connect(nodes: &Nodes, store: &mut impl Store, id: crate::nodes::NodeId, name: &str, kind: u64) -> Result<(String, u64, u32), Status> {
        connect_bound(nodes, store, id, name, kind).map(|bound| (bound.path, bound.kind, bound.pid))
    }

    fn connect_bound(nodes: &Nodes, store: &mut impl Store, id: crate::nodes::NodeId, name: &str, kind: u64) -> Result<Bound, Status> {
        connect_node(nodes, store, id, &Request { op: protocol::SOCK_CONNECT, name, number: kind, data: &9u32.to_le_bytes() })
    }

    /// A port kept for `path`: client 1, node 0, nobody gone.
    /// The directory `name`, opened on the root to write.
    fn open_dir(nodes: &mut Nodes, store: &mut impl Store, name: &str) -> crate::nodes::NodeId {
        let mut message = [0u8; protocol::MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, name, protocol::open::DIRECTORY | protocol::open::READ | protocol::open::WRITE).encode(&mut message).unwrap();
        let mut reply = [0u8; protocol::MESSAGE_MAX];
        nodes.open(store, ROOT, &message[..length], &mut reply).1.expect("opened")
    }

    fn kept(ports: &mut Ports, path: &str, kind: u64, pid: u32, channel: u64) -> Vec<u64> {
        let (closing, room) = ports.bind(path, kind, pid, 1, 0, channel, |_| false);
        room.unwrap();
        closing
    }

    /// A connect to `path` (node 0) that delivers into any port.
    fn reaches(ports: &mut Ports, path: &str) -> Option<u64> {
        let mut into = None;
        ports.connect(path, 1, 0, |port| {
            into = Some(port);
            Sent::Delivered
        })
        .ok()?;
        into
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
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "f/t", protocol::SOCK_TYPE_STREAM), Err(Status::NotDirectory));
        // Nor of a type not known, nor without its mode and pid, nor at the root.
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "u", 2), Err(Status::BadRequest));
        let short = Request { op: protocol::SOCK_BIND, name: "u", number: 1, data: &[0; 4] };
        assert_eq!(bind_node(&mut nodes, &mut store, ROOT, &short, |_| Ok(())), Err(Status::BadRequest));
        assert_eq!(bind(&mut nodes, &mut store, ROOT, "", protocol::SOCK_TYPE_STREAM), Err(Status::Exists));
        assert_eq!(store.stat("u"), Err(Status::NotFound));
    }

    #[test]
    fn a_bind_with_no_room_for_its_port_makes_nothing_and_room_is_asked_after_the_other_checks() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        let mut asked = alloc::vec::Vec::new();
        let full = |path: &str, asked: &mut alloc::vec::Vec<String>| {
            asked.push(String::from(path));
            Err(Status::Full)
        };
        assert_eq!(bind_with(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM, |path| full(path, &mut asked)), Err(Status::Full));
        assert_eq!(store.stat("s"), Err(Status::NotFound), "no node left behind");
        assert_eq!(asked, ["s"], "asked with the node's path");
        // The name taken, or no write: said before Full.
        bind(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM).unwrap();
        assert_eq!(bind_with(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM, |path| full(path, &mut asked)), Err(Status::Exists));
        assert_eq!(bind_with(&mut nodes, &mut store, ROOT_READ_ONLY, "t", protocol::SOCK_TYPE_STREAM, |path| full(path, &mut asked)), Err(Status::ReadOnly));
        assert_eq!(asked.len(), 1);
    }

    #[test]
    fn a_bind_refused_for_room_leaves_a_volumes_version_as_it_was() {
        let mut store = crate::disk::tests::fresh();
        let mut nodes = Nodes::new(&mut store);
        let before = store.version();
        assert!(before < taajfs::format::VERSION_SOCKETS);
        assert_eq!(bind_with(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM, |_| Err(Status::Full)), Err(Status::Full));
        assert_eq!(store.version(), before, "not raised for a bind refused");
        assert_eq!(store.stat("s"), Err(Status::NotFound));
        bind(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM).unwrap();
        assert_eq!(store.version(), taajfs::format::VERSION_SOCKETS, "raised by the first socket made");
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
    fn a_socket_node_has_one_name_link_is_not_permitted() {
        let mut ram = RamStore::new();
        ram.make_socket("s", 0o700).unwrap();
        let link = Request { op: protocol::LINK, name: "s", number: 0, data: b"t" };
        let mut out = [0u8; 64];
        assert_eq!(crate::answer_request(&mut ram, Access::ReadWrite, &link, &mut out, None), Err(Status::NotPermitted));
        let mut disk = crate::disk::tests::fresh();
        disk.make_socket("s", 0o700).unwrap();
        assert_eq!(crate::answer_request(&mut disk, Access::ReadWrite, &link, &mut out, None), Err(Status::NotPermitted));
        assert_eq!(disk.stat("t"), Err(Status::NotFound));
        // The store's own refusal too, for a caller that did not ask first.
        assert_eq!(disk.link("s", "t"), Err(Status::NotSupported));
        // A file links as before.
        disk.write("f", 0, b"x").unwrap();
        let file = Request { op: protocol::LINK, name: "f", number: 0, data: b"g" };
        assert_eq!(crate::answer_request(&mut disk, Access::ReadWrite, &file, &mut out, None), Ok(0));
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
        assert_eq!(kept(&mut ports, "a", 1, 70, 100), alloc::vec![]);
        // Delivered: the listener's pid; into its port.
        let mut into = None;
        assert_eq!(ports.connect("a", 1, 0, |port| { into = Some(port); Sent::Delivered }), Ok(70));
        assert_eq!(into, Some(100));
        // Another type: WrongType, nothing sent.
        assert_eq!(ports.connect("a", 5, 0, |_| panic!("sent")), Err((Status::WrongType, None)));
        // A full queue, or no room in the kernel: WouldBlock, the port kept.
        assert_eq!(ports.connect("a", 1, 0, |_| Sent::Full), Err((Status::WouldBlock, None)));
        // What was sent refused (unix-named-2): Refused, the port kept -
        // a connector cannot take a live listener's port away.
        assert_eq!(ports.connect("a", 1, 0, |_| Sent::Refused), Err((Status::Refused, None)));
        assert_eq!(ports.len(), 1);
        assert_eq!(reaches(&mut ports, "a"), Some(100), "still the listener's");
        // No port there: Refused.
        assert_eq!(ports.connect("b", 1, 0, |_| panic!("sent")), Err((Status::Refused, None)));
        // The listener gone: Refused, and its port let go to be closed.
        assert_eq!(ports.connect("a", 1, 0, |_| Sent::Closed), Err((Status::Refused, Some(100))));
        assert!(ports.is_empty());
        assert_eq!(ports.connect("a", 1, 0, |_| panic!("sent")), Err((Status::Refused, None)));
    }

    #[test]
    fn a_port_bound_for_another_node_is_refused_and_let_go() {
        let mut ports = Ports::new();
        let (closing, room) = ports.bind("s", 1, 70, 3, 0xAAAA, 100, |_| false);
        assert_eq!((closing, room), (alloc::vec![], Ok(())));
        // The node there now is another (a roll back, a clone, a mount):
        // nothing sent, the stale port to close.
        assert_eq!(ports.connect("s", 1, 0xBBBB, |_| panic!("sent to a stale port")), Err((Status::Refused, Some(100))));
        assert!(ports.is_empty());
        assert_eq!(ports.take_held(), alloc::vec![Held::Keep(1), Held::Forget(1)]);
        // Before the type is compared: the port is stale whatever is asked.
        ports.bind("s", 1, 70, 3, 0xAAAA, 101, |_| false).1.unwrap();
        assert_eq!(ports.connect("s", 5, 0xBBBB, |_| panic!("sent")), Err((Status::Refused, Some(101))));
    }

    #[test]
    fn a_recreated_node_at_the_same_path_is_not_its_old_listeners() {
        // In memory: the node removed behind the service's back and made
        // again - a new identity.
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        let first = bind_with(&mut nodes, &mut store, ROOT, "s", 1, |_| Ok(())).unwrap();
        assert_eq!(connect_bound(&nodes, &mut store, ROOT, "s", 1).map(|bound| bound.node), Ok(first.node), "the same node, the same identity");
        store.remove("s").unwrap();
        store.make_socket("s", 0o700).unwrap();
        let again = connect_bound(&nodes, &mut store, ROOT, "s", 1).unwrap();
        assert_ne!(again.node, first.node);
        // A rename keeps it.
        store.rename("s", "t").unwrap();
        assert_eq!(connect_bound(&nodes, &mut store, ROOT, "t", 1).map(|bound| bound.node), Ok(again.node));
        assert_eq!(store.socket_identity("missing"), Err(Status::NotFound));
        store.write("f", 0, b"x").unwrap();
        assert_eq!(store.socket_identity("f"), Err(Status::NotSupported), "a file has none");
    }

    #[test]
    fn a_roll_back_or_a_clone_made_again_brings_another_node_and_its_port_is_refused() {
        let mut store = crate::disk::tests::fresh();
        let mut nodes = Nodes::new(&mut store);
        // Node A, in the snapshot.
        let a = bind_with(&mut nodes, &mut store, ROOT, "s", 1, |_| Ok(())).unwrap();
        store.snapshot_take("before").unwrap();
        // Unlinked and bound again: node B, a listener's port for it.
        store.remove("s").unwrap();
        let b = bind_with(&mut nodes, &mut store, ROOT, "s", 1, |_| Ok(())).unwrap();
        assert_ne!(a.node, b.node, "a node made later is another");
        let mut ports = Ports::new();
        ports.bind("s", 1, 7, 2, b.node, 100, |_| false).1.unwrap();
        // Its owner, mode and times change: still B.
        store.set_mode("s", 0o700).unwrap();
        store.set_owner("s", 5, 5).unwrap();
        store.set_times("s", Some(1), Some(2)).unwrap();
        assert_eq!(connect_bound(&nodes, &mut store, ROOT, "s", 1).map(|bound| bound.node), Ok(b.node));
        // Rolled back: node A at "s" again - not B's listener's.
        store.roll_back("before", None).unwrap();
        let now = connect_bound(&nodes, &mut store, ROOT, "s", 1).unwrap();
        assert_eq!(now.node, a.node, "the snapshot's node");
        assert_eq!(ports.connect("s", 1, now.node, |_| panic!("sent to B's listener")), Err((Status::Refused, Some(100))));
        // A clone with a socket bound in it, deleted and made again from
        // the snapshot: the node at that path is the snapshot's.
        store.clone_make("before", "c").unwrap();
        store.remove(".clones/c/s").unwrap();
        let in_clone = bind_with(&mut nodes, &mut store, ROOT, ".clones/c/s", 1, |_| Ok(())).unwrap();
        ports.bind(".clones/c/s", 1, 7, 2, in_clone.node, 101, |_| false).1.unwrap();
        store.clone_delete("c").unwrap();
        store.clone_make("before", "c").unwrap();
        let remade = connect_bound(&nodes, &mut store, ROOT, ".clones/c/s", 1).unwrap();
        assert_ne!(remade.node, in_clone.node);
        assert_eq!(ports.connect(".clones/c/s", 1, remade.node, |_| panic!("sent")), Err((Status::Refused, Some(101))));
    }

    #[test]
    fn ports_follow_renames_and_go_with_removes() {
        let mut ports = Ports::new();
        kept(&mut ports, "d/a", 1, 1, 10);
        kept(&mut ports, "d/b/c", 1, 1, 11);
        kept(&mut ports, "dd", 1, 1, 12);
        kept(&mut ports, "x", 1, 1, 13);
        assert_eq!(ports.renamed("d", "e"), None);
        assert!(reaches(&mut ports, "e/a").is_some() && reaches(&mut ports, "e/b/c").is_some());
        assert!(reaches(&mut ports, "d/a").is_none());
        // "dd" is not in "d".
        assert!(reaches(&mut ports, "dd").is_some());
        // A rename onto a socket: the replaced node's port to close.
        assert_eq!(ports.renamed("e/a", "x"), Some(13));
        assert_eq!(reaches(&mut ports, "x"), Some(10));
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
        ports.bind("a", 1, 3, 4, 0x55, 10, |_| false).1.unwrap();
        ports.bind("d/b", 5, 4, 4, 0x66, 11, |_| false).1.unwrap();
        assert_eq!(ports.take_held(), alloc::vec![Held::Keep(1), Held::Keep(2)]);
        assert_eq!(ports.take_held(), alloc::vec![]);
        ports.renamed("d", "e");
        assert_eq!(ports.take_held(), alloc::vec![Held::Keep(2)]);
        assert_eq!(ports.get(2).map(|port| port.path.as_str()), Some("e/b"));
        let kept_bytes = ports.get(2).unwrap().to_bytes();
        ports.removed("a");
        assert_eq!(ports.connect("e/b", 5, 0x66, |_| Sent::Closed), Err((Status::Refused, Some(11))));
        assert_eq!(ports.take_held(), alloc::vec![Held::Forget(1), Held::Forget(2)]);
        // A service started again: the port as the hold kept it, its
        // node and its client with it (the second review: a restart
        // must not give a client its share again).
        let mut again = Ports::new();
        let port = Port::from_bytes(2, &kept_bytes, 21).unwrap();
        assert_eq!((port.path.as_str(), port.kind, port.pid, port.node, port.client, port.channel), ("e/b", 5, 4, 0x66, 4, 21));
        assert_eq!(again.restore(port.clone()), Some(1));
        assert_eq!(again.take_held(), alloc::vec![Held::Keep(1)]);
        assert_eq!(again.restore(port), None);
        assert_eq!(again.connect("e/b", 5, 0x66, |port| if port == 21 { Sent::Delivered } else { Sent::Full }), Ok(4));
        assert_eq!(Port::from_bytes(1, &kept_bytes[..27], 1), None);
        let mut bad_type = kept_bytes.clone();
        bad_type[0] = 2;
        assert_eq!(Port::from_bytes(1, &bad_type, 1), None);
    }

    /// What a send into a port says of it (the second review): only a
    /// listener gone - its end closed, or the port no channel to be
    /// sent on any more - costs the port; no room, or a refusal of what
    /// was sent, does not.
    #[test]
    fn a_send_refused_for_the_port_itself_says_it_is_gone() {
        let usable = || true;
        let unusable = || false;
        assert_eq!(sent(Ok(()), unusable), Sent::Delivered);
        assert_eq!(sent(Err(SendError::QueueFull), unusable), Sent::Full);
        assert_eq!(sent(Err(SendError::OutOfMemory), unusable), Sent::Full);
        assert_eq!(sent(Err(SendError::PeerClosed), usable), Sent::Closed);
        assert_eq!(sent(Err(SendError::Other), usable), Sent::Refused, "the connector's end refused");
        assert_eq!(sent(Err(SendError::Other), unusable), Sent::Closed, "the port no channel any more");
    }

    /// A connect that finds no socket at a port's path - nothing, a
    /// file, a directory, a link, another socket - lets the port go (the
    /// second review): it never would reach that listener again.
    #[test]
    fn a_connect_that_finds_no_socket_lets_a_stale_port_go() {
        let mut store = crate::disk::tests::fresh();
        let mut nodes = Nodes::new(&mut store);
        let mut ports = Ports::new();
        let keep = |ports: &mut Ports, store: &mut crate::disk::DiskStore<taajfs::device::MemDevice>, nodes: &mut Nodes, name: &str, channel: u64| {
            let bound = bind_with(nodes, store, ROOT, name, protocol::SOCK_TYPE_STREAM, |_| Ok(())).unwrap();
            ports.bind(&bound.path, bound.kind, bound.pid, 2, bound.node, channel, |_| false).1.unwrap();
        };
        store.make_directory("d").unwrap();
        for (name, channel) in [("gone", 1), ("file", 2), ("dir", 3), ("link", 4), ("other", 5), ("kept", 6), ("d/s", 7)] {
            keep(&mut ports, &mut store, &mut nodes, name, channel);
        }
        // Behind the service's back (a roll back's way): the nodes gone
        // or something else put there.
        for name in ["gone", "file", "dir", "link", "other"] {
            store.remove(name).unwrap();
        }
        store.write("file", 0, b"x").unwrap();
        store.make_directory("dir").unwrap();
        store.symlink("link", b"kept").unwrap();
        store.make_socket("other", 0o700).unwrap();
        let ask = |ports: &mut Ports, store: &mut crate::disk::DiskStore<taajfs::device::MemDevice>, nodes: &Nodes, id, name: &str| forget_stale(nodes, store, ports, id, name);
        for (name, channel) in [("gone", 1), ("file", 2), ("dir", 3), ("link", 4), ("other", 5)] {
            assert_eq!(ask(&mut ports, &mut store, &nodes, ROOT, name), Some(channel), "{name}");
            assert!(reaches(&mut ports, name).is_none(), "{name}");
        }
        // Its own node there: kept, asked from anywhere.
        assert_eq!(ask(&mut ports, &mut store, &nodes, ROOT, "kept"), None);
        let d = open_dir(&mut nodes, &mut store, "d");
        assert_eq!(ask(&mut ports, &mut store, &nodes, d, "s"), None);
        assert_eq!(ask(&mut ports, &mut store, &nodes, ROOT, "nothing-kept-here"), None);
        assert_eq!(ports.len(), 2);
        // Asked through a directory: the path from there.
        store.remove("d/s").unwrap();
        assert_eq!(ask(&mut ports, &mut store, &nodes, d, "s"), Some(7));
        assert_eq!(ports.len(), 1);
    }

    /// A bind's watch note is made only once its port is kept (the
    /// second review): `bind_node` notes nothing - `bound` does, after.
    #[test]
    fn a_binds_watch_note_waits_for_its_port() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        nodes.watching = true;
        let bound = bind_with(&mut nodes, &mut store, ROOT, "s", protocol::SOCK_TYPE_STREAM, |_| Ok(())).unwrap();
        assert!(nodes.changes().is_empty(), "nothing noted before the port is kept");
        bound_note(&mut nodes, &bound.path);
        assert_eq!(nodes.take_changes().len(), 1);
        nodes.watching = false;
        bound_note(&mut nodes, "t");
        assert!(nodes.changes().is_empty(), "nobody watching: nothing noted");
    }

    /// Clients a root's holders make - the roots' own (0, 1) and every
    /// twin of a root (`nodes::ROOT_POOL`) - share one pool, half the
    /// table (the third review): however many twins a root holder opens,
    /// sessions keep the other half.
    #[test]
    fn root_holders_share_half_the_table_and_sessions_keep_the_rest() {
        use crate::nodes::ROOT_POOL;
        let mut ports = Ports::new();
        let mut at = 0u64;
        // Private roots, each at its own share, until the pool is full;
        // the root's own client among them.
        let pooled: Vec<u64> = [0].into_iter().chain((10..).map(|n| ROOT_POOL | n)).take(ROOT_POOL_MAX / CLIENT_PORTS_MAX).collect();
        for &client in &pooled {
            for _ in 0..CLIENT_PORTS_MAX {
                ports.bind(&alloc::format!("p{at}"), 1, 0, client, 0, at, |_| false).1.unwrap();
                at += 1;
            }
        }
        // One more private root, its own share untouched: Full - and so
        // is the read-only root's client.
        assert_eq!(ports.bind("more", 1, 0, ROOT_POOL | 99, 0, 900, |_| false), (alloc::vec![], Err(Status::Full)));
        assert_eq!(ports.make_room(1, "more", |_| false), (alloc::vec![], Err(Status::Full)));
        // A session's client (a view, a /tmp directory) binds.
        assert_eq!(ports.bind("session", 1, 0, 5, 0, 901, |_| false), (alloc::vec![], Ok(())));
        // A gone pooled listener is let go for a pooled bind; a session's
        // gone one is not touched for it.
        ports.bind("session2", 1, 0, 6, 0, 902, |_| false).1.unwrap();
        let (closing, room) = ports.bind("more", 1, 0, ROOT_POOL | 99, 0, 900, |channel| channel == 3 || channel == 902);
        assert_eq!((closing, room), (alloc::vec![3], Ok(())));
        assert!(reaches(&mut ports, "session2").is_some());
        assert!(from_root(0) && from_root(1) && from_root(ROOT_POOL | 7) && !from_root(2) && !from_root(5));
    }

    #[test]
    fn a_full_table_lets_go_of_gone_listeners_first_and_a_stale_port_is_replaced() {
        let mut ports = Ports::new();
        // From as many clients as it takes, each at its own limit.
        for at in 0..PORTS_MAX as u64 {
            let client = 100 + at / CLIENT_PORTS_MAX as u64;
            ports.bind(&alloc::format!("s{at}"), 1, 0, client, 0, at, |_| false).1.unwrap();
        }
        // Nobody gone: Full, nothing kept - for a new client too.
        assert_eq!(ports.bind("new", 1, 0, 1, 0, 999, |_| false), (alloc::vec![], Err(Status::Full)));
        assert_eq!(ports.len(), PORTS_MAX);
        // The even ones gone: let go, to close, and the new one kept.
        let (mut closing, room) = ports.bind("new", 1, 0, 1, 0, 999, |channel| channel % 2 == 0);
        room.unwrap();
        closing.sort();
        assert_eq!(closing, (0..PORTS_MAX as u64).step_by(2).collect::<alloc::vec::Vec<_>>());
        assert_eq!(ports.len(), PORTS_MAX / 2 + 1);
        // A port kept where a new node is bound (its node went behind the
        // service's back): replaced, the old one to close.
        assert_eq!(ports.bind("new", 1, 0, 1, 0, 1000, |_| false), (alloc::vec![999], Ok(())));
        assert_eq!(ports.len(), PORTS_MAX / 2 + 1);
    }

    #[test]
    fn one_client_takes_no_more_than_its_share_and_lets_go_of_its_own_gone_ones_first() {
        let mut ports = Ports::new();
        for at in 0..CLIENT_PORTS_MAX as u64 {
            ports.bind(&alloc::format!("a{at}"), 1, 0, 7, 0, at, |_| false).1.unwrap();
        }
        // Client 7 at its limit: Full, though the table has room.
        assert_eq!(ports.bind("a-more", 1, 0, 7, 0, 500, |_| false), (alloc::vec![], Err(Status::Full)));
        assert_eq!(ports.make_room(7, "a-more", |_| false), (alloc::vec![], Err(Status::Full)));
        // Another client binds as before.
        assert_eq!(ports.bind("b0", 1, 0, 8, 0, 600, |_| false), (alloc::vec![], Ok(())));
        // Client 7's own gone ones let go, never another's.
        let (closing, room) = ports.bind("a-more", 1, 0, 7, 0, 500, |channel| channel == 3 || channel == 600);
        assert_eq!((closing, room), (alloc::vec![3], Ok(())));
        assert!(reaches(&mut ports, "b0").is_some(), "the other client's port kept, gone or not");
        // A stale port at the very path is not counted: binding there
        // replaces it.
        assert_eq!(ports.bind("a0", 1, 0, 7, 0, 501, |_| false), (alloc::vec![0], Ok(())));
        assert_eq!(ports.len(), CLIENT_PORTS_MAX + 1);
        // Ports taken back from the hold are still their client's (the
        // second review): a service started again gives no client its
        // share anew.
        let mut again = Ports::new();
        for at in 0..CLIENT_PORTS_MAX as u64 {
            let port = Port { id: 0, path: alloc::format!("r{at}"), kind: 1, pid: 0, client: 7, node: 0, channel: at };
            assert!(again.restore(port).is_some());
        }
        assert!(again.get(1).is_some_and(|port| port.client == 7));
        assert_eq!(again.bind("mine", 1, 0, 7, 0, 99, |_| false), (alloc::vec![], Err(Status::Full)));
        assert_eq!(again.bind("theirs", 1, 0, 8, 0, 98, |_| false), (alloc::vec![], Ok(())));
    }
}
