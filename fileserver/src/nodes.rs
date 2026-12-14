//! Open files and directories: what a file service keeps for each
//! channel it serves, and the requests that come on them.
//!
//! Until J60 the service kept nothing about its clients. Every request
//! named a whole path from the root, so an open file lived only in the
//! client - libc kept a path and an offset - and it followed the *name*:
//! rename a file a program had open, and its next read found whatever
//! had that name now, or nothing; remove it, and its next write made a
//! new one (J36). And an open file could not be handed to another
//! program, only its name could.
//!
//! Now a client can OPEN a file or a directory. It sends one end of a
//! new channel with the request; the service keeps that end, and here
//! is what it stands for: a `Node`. Every request that later comes on
//! that channel is about that node:
//!
//!   - a **file**'s requests carry no name: READ, WRITE, STAT, ... of
//!     the file itself;
//!   - a **directory**'s carry names, taken from that directory - a
//!     channel rooted there. The service's own two request channels are
//!     simply the root directory, open for changing and open for reading
//!     (ROOT, ROOT_READ_ONLY): one protocol, whichever channel a request
//!     comes on.
//!
//! What a channel allows is fixed when it is opened: a node opened from
//! a read-only channel, or without `open::WRITE`, refuses every change
//! (ReadOnly) - so a program can be handed one file to read, and nothing
//! else. One exception, POSIX's: a file opened to read from a channel
//! that may change files may still be marked changed now (TOUCH), as
//! anyone who may write a file may stamp it (futimens on O_RDONLY).
//!
//! The service stays the only one who knows the node's path, and keeps
//! it right as names change:
//!
//!   - a RENAME moves the paths of the nodes open on what was renamed,
//!     or on anything inside a directory that was;
//!   - a REMOVE of a file that is open does not remove it yet: it is
//!     moved into REMOVED, a directory clients cannot name, and removed
//!     when its last node closes - as Unix keeps a file that was
//!     unlinked while open. A RENAME that replaces an open file does the
//!     same with the file it replaces. A directory can only be removed
//!     when it is empty; its nodes then answer NotFound.
//!
//! If the service stops (or the power does) while REMOVED holds files,
//! they are removed when it starts again (`Nodes::new`), as a Unix file
//! system empties its orphan list at mount.
//!
//! Nothing of this is in the kernel: a node is a row in this table, and
//! the channel is the only thing the kernel sees.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{self, open, Kind, Request, Status, MESSAGE_MAX};
use crate::watch::{Change, What};
use crate::{names, Access, Store, Stream};

/// The directory removed-but-open files wait in, at the root of the
/// volume. No client can name it (`Nodes::resolve`), and LIST leaves it
/// out; it exists only while it holds something.
pub const REMOVED: &str = ".taaj-removed";

/// What a MAP asks for (J79; `Nodes::map_target`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTarget {
    /// The file's path, stamp and size now, and the bytes asked for.
    pub key: crate::mapcache::Key,
    /// How many of those bytes the file has: the rest are zeros.
    pub file_bytes: u64,
    /// Whether a copy may be kept, and given to the next who asks
    /// (`mapcache::cacheable`).
    pub cache: bool,
}

/// Which node a channel stands for: an index into the table.
pub type NodeId = usize;

/// The service's channel for changing files: the root, open to change.
pub const ROOT: NodeId = 0;
/// Its channel for reading only: the root, open to read.
pub const ROOT_READ_ONLY: NodeId = 1;

/// One open file or directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Where it is now, from the root of the volume ("" is the root).
    pub path: String,
    pub kind: Kind,
    /// What its channel allows.
    pub access: Access,
    /// Whether it was opened from a channel that may change files: then
    /// it may be marked changed now (TOUCH) even if it was opened only to
    /// read, as POSIX lets anyone who may write a file stamp it
    /// (futimens on a descriptor opened O_RDONLY).
    pub may_touch: bool,
    /// A file removed while open: it waits in REMOVED.
    removed: bool,
    /// A directory that was removed: there is nothing here any more.
    gone: bool,
}

/// Every node the service has open.
pub struct Nodes {
    slots: Vec<Option<Node>>,
    /// The name the next file moved into REMOVED takes.
    next_removed: u64,
    /// Someone is watching (J69): the changes requests make are noted,
    /// for the service to tell the watches once they are committed. Set
    /// by the service; nothing is noted, and no extra question asked of
    /// the store, while nobody watches.
    pub watching: bool,
    changes: Vec<Change>,
    /// What the last OPEN changed in the store (smallfiles-3): the
    /// service may answer an OPEN that only made an empty file before
    /// that is committed - not one that emptied a file.
    pub last_opened: Opened,
}

/// What an OPEN changed in the store (`Nodes::last_opened`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// Nothing changed in the store: what was opened was there and is
    /// as it was, or the OPEN was refused before it changed anything.
    Unchanged,
    /// An empty file made, where there was nothing (CREATE).
    Made,
    /// A file emptied (TRUNCATE).
    Emptied,
}

impl Nodes {
    /// The table, with the root open twice (ROOT, ROOT_READ_ONLY); and
    /// whatever a service that stopped left in REMOVED, removed.
    pub fn new(store: &mut impl Store) -> Nodes {
        let root = |access| Some(Node { path: String::new(), kind: Kind::Directory, access, may_touch: access == Access::ReadWrite, removed: false, gone: false });
        let nodes = Nodes { slots: alloc::vec![root(Access::ReadWrite), root(Access::ReadOnly)], next_removed: 0, watching: false, changes: Vec::new(), last_opened: Opened::Unchanged };
        let mut left: Vec<String> = Vec::new();
        let _ = store.list(REMOVED, 0, &mut |name, _, _| {
            left.push(format!("{REMOVED}/{name}"));
            true
        });
        for path in &left {
            let _ = store.remove(path);
        }
        let _ = store.remove(REMOVED);
        nodes
    }

    /// The node `id` stands for, if it is open.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.slots.get(id).and_then(Option::as_ref)
    }

    /// How many files and directories are open, the root's two not
    /// counted.
    pub fn open_count(&self) -> usize {
        self.slots.iter().skip(2).filter(|slot| slot.is_some()).count()
    }

    /// The path from the root of the volume that `name`, sent on node
    /// `id`'s channel, means; and what that channel allows.
    pub fn resolve(&self, id: NodeId, name: &str) -> Result<(String, Access), Status> {
        let node = self.get(id).ok_or(Status::BadRequest)?;
        if node.gone {
            return Err(Status::NotFound);
        }
        if names(name).next().is_none() {
            return Ok((node.path.clone(), node.access));
        }
        if node.kind == Kind::File {
            return Err(Status::NotDirectory);
        }
        let path = if node.path.is_empty() { names(name).collect::<Vec<_>>().join("/") } else { format!("{}/{}", node.path, names(name).collect::<Vec<_>>().join("/")) };
        // Reached through a name: REMOVED is the service's own.
        if names(&path).next() == Some(REMOVED) {
            return Err(Status::NotFound);
        }
        if path.len() > protocol::NAME_MAX {
            return Err(Status::BadName);
        }
        Ok((path, node.access))
    }

    /// Answers one request that came on node `id`'s channel with only a
    /// reply channel: writes the reply, returns its length.
    pub fn serve(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> usize {
        let (status, length) = match self.answer(store, id, message, &mut reply[1..]) {
            Ok(length) => (Status::Ok, length),
            Err(status) => {
                if let Some(length) = self.link_reply(store, id, status, message, reply) {
                    return length;
                }
                (status, 0)
            }
        };
        reply[0] = status as u8;
        1 + length
    }

    /// After a request failed with `status`: if its path goes through a
    /// symbolic link (J77) - or ends in one, and the request acts on
    /// what a link points to - the Link answer, into `reply`, and its
    /// length. Where the link is, the answer says in the bytes of the
    /// name the client sent, its parts joined by "/" as `names` gives
    /// them: the client goes on from the target, through its own mounts.
    fn link_reply(&self, store: &mut impl Store, id: NodeId, status: Status, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
        if !matches!(status, Status::NotFound | Status::NotDirectory | Status::Link) {
            return None;
        }
        let request = Request::decode(message)?;
        let (path, _) = self.resolve(id, request.name).ok()?;
        let (consumed, target) = store.find_link(&path, protocol::follows_last(request.op, request.number))?;
        let sent = names(request.name).collect::<Vec<_>>().join("/");
        let before = path.len().checked_sub(sent.len())?;
        let consumed = consumed.checked_sub(before).filter(|&consumed| consumed > 0)?;
        reply[0] = Status::Link as u8;
        Some(1 + protocol::link_encode(&mut reply[1..], consumed, &target))
    }

    fn answer(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], out: &mut [u8]) -> Result<usize, Status> {
        let request = Request::decode(message).ok_or(Status::BadRequest)?;
        let (path, mut access) = self.resolve(id, request.name)?;
        // A file's own channel, opened to read from one that may change
        // files: it may still stamp the file.
        if request.op == protocol::TOUCH && request.name.is_empty() && self.get(id).is_some_and(|node| node.kind == Kind::File && node.may_touch) {
            access = Access::ReadWrite;
        }
        let changes = matches!(request.op, protocol::REMOVE | protocol::RENAME | protocol::LINK);
        if changes && access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        // Watched (J69): whether a WRITE or TRUNCATE makes the file, asked
        // before it does.
        let existed = self.watching && matches!(request.op, protocol::WRITE | protocol::WRITE_WHOLE | protocol::TRUNCATE) && store.stat(&path).is_ok();
        // RENAME's and LINK's second path, through this client's places
        // as the first is.
        let renamed_to = match request.op {
            protocol::RENAME | protocol::LINK => {
                let to = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
                Some(self.resolve(id, to)?.0)
            }
            _ => None,
        };
        let answered = self.dispatch(store, &path, access, &request, renamed_to.as_deref(), out);
        if self.watching && answered.is_ok() {
            let change = match request.op {
                // A file made whole (write-whole-1): Made, then Changed, as
                // the TRUNCATE and WRITE it replaces told - a watcher that
                // reads a file again only on Changed still sees a new
                // file's contents. A rewrite is one Changed (it was two).
                protocol::WRITE_WHOLE if !existed => {
                    self.changes.push(Change::new(What::Made, &path));
                    Some(Change::new(What::Changed, &path))
                }
                protocol::WRITE | protocol::TRUNCATE if !existed => Some(Change::new(What::Made, &path)),
                // An attribute given or taken (J111): the file changed,
                // for whoever watches it - and, later, live queries.
                protocol::WRITE | protocol::WRITE_WHOLE | protocol::TRUNCATE | protocol::TOUCH | protocol::ATTR_WRITE | protocol::ATTR_REMOVE => Some(Change::new(What::Changed, &path)),
                protocol::MKDIR => Some(Change::new(What::Made, &path)),
                protocol::REMOVE => Some(Change::new(What::Removed, &path)),
                protocol::RENAME => renamed_to.as_deref().map(|to| Change::renamed(&path, to)),
                // A second name (J109): made, where it is - and the
                // file's count of names changed, where it was.
                protocol::LINK => {
                    self.changes.push(Change::new(What::Changed, &path));
                    renamed_to.as_deref().map(|to| Change::new(What::Made, to))
                }
                _ => None,
            };
            self.changes.extend(change);
        }
        answered
    }

    /// The request on `path`, answered (`answer`'s second half).
    fn dispatch(&mut self, store: &mut impl Store, path: &str, access: Access, request: &Request, renamed_to: Option<&str>, out: &mut [u8]) -> Result<usize, Status> {
        let path = String::from(path);
        let request = *request;
        match request.op {
            protocol::REMOVE => self.remove(store, &path).map(|()| 0),
            protocol::RENAME => self.rename(store, &path, renamed_to.ok_or(Status::BadRequest)?).map(|()| 0),
            protocol::LINK => store.link(&path, renamed_to.ok_or(Status::BadRequest)?).map(|()| 0),
            // A file's removal or replacement is the service's business
            // alone: the bytes of REMOVED itself are not for listing.
            protocol::LIST | protocol::QUERY if path.is_empty() => {
                let hidden = self.hidden_place(store);
                crate::answer_request(store, access, &Request { name: &path, ..request }, out, hidden.map(|place| (REMOVED, place)))
            }
            // Needs the handle that comes with it: not a request for a
            // reply channel alone.
            protocol::OPEN => Err(Status::BadRequest),
            _ => crate::answer_request(store, access, &Request { name: &path, ..request }, out, None),
        }
    }

    /// Where REMOVED is among the root's names, if it is there: how many
    /// come before it.
    fn hidden_place(&self, store: &mut impl Store) -> Option<usize> {
        store.stat(REMOVED).ok()?;
        let mut place = 0;
        let mut found = false;
        let _ = store.list("", 0, &mut |name, _, _| {
            if name == REMOVED {
                found = true;
                return false;
            }
            place += 1;
            true
        });
        found.then_some(place)
    }

    /// An OPEN that came on node `id`'s channel: the node made, if it
    /// may be. Writes the reply (STAT's payload, of what was opened) and
    /// returns its length, and the new node - whose channel end the
    /// request brought; the service keeps it as that node's.
    pub fn open(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<NodeId>) {
        match self.opened(store, id, message, &mut reply[1..]) {
            Ok((length, node)) => {
                reply[0] = Status::Ok as u8;
                (1 + length, Some(node))
            }
            Err(status) => {
                if let Some(length) = self.link_reply(store, id, status, message, reply) {
                    return (length, None);
                }
                reply[0] = status as u8;
                (1, None)
            }
        }
    }

    fn opened(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], out: &mut [u8]) -> Result<(usize, NodeId), Status> {
        self.last_opened = Opened::Unchanged;
        let request = Request::decode(message).filter(|request| request.op == protocol::OPEN).ok_or(Status::BadRequest)?;
        let flags = request.number;
        if flags & !open::ALL != 0 {
            return Err(Status::BadRequest);
        }
        let (path, access) = self.resolve(id, request.name)?;
        let access = if store.read_only() { Access::ReadOnly } else { access };
        let writes = flags & open::WRITE != 0;
        if (writes || flags & open::CREATE != 0) && access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        if self.open_count() >= protocol::OPEN_MAX {
            return Err(Status::Busy);
        }
        let exclusive = flags & (open::CREATE | open::EXCLUSIVE) == open::CREATE | open::EXCLUSIVE;
        let kind = match store.stat(&path) {
            Ok(_) if exclusive => return Err(Status::Exists),
            // A symbolic link is followed by the client: the reply says
            // where it points (`link_reply`).
            Ok((Kind::Symlink, _)) => return Err(Status::Link),
            Ok((Kind::Directory, _)) if flags & open::DIRECTORY == 0 => return Err(Status::IsDirectory),
            Ok((Kind::Directory, _)) if flags & open::TRUNCATE != 0 => return Err(Status::IsDirectory),
            Ok((Kind::File, _)) if flags & open::DIRECTORY != 0 => return Err(Status::NotDirectory),
            Ok((Kind::File, _)) if writes && flags & open::TRUNCATE != 0 => {
                store.truncate(&path, 0)?;
                self.last_opened = Opened::Emptied;
                if self.watching {
                    self.changes.push(Change::new(What::Changed, &path));
                }
                Kind::File
            }
            Ok((kind, _)) => kind,
            Err(Status::NotFound) if flags & open::CREATE != 0 && flags & open::DIRECTORY == 0 => {
                // Adding nothing to a file that is not there makes it.
                store.write(&path, protocol::APPEND, &[])?;
                self.last_opened = Opened::Made;
                if self.watching {
                    self.changes.push(Change::new(What::Made, &path));
                }
                Kind::File
            }
            Err(status) => return Err(status),
        };
        // The new channel allows no more than the one it was asked on.
        let may_touch = access == Access::ReadWrite;
        let access = if writes { access } else { Access::ReadOnly };
        let node = Node { path, kind, access, may_touch, removed: false, gone: false };
        let length = crate::answer_request(store, access, &Request { op: protocol::STAT, name: &node.path, number: 0, data: &[] }, out, None)?;
        let id = match self.slots.iter().skip(2).position(Option::is_none) {
            Some(free) => {
                self.slots[free + 2] = Some(node);
                free + 2
            }
            None => {
                self.slots.push(Some(node));
                self.slots.len() - 1
            }
        };
        Ok((length, id))
    }

    /// A change made outside a request this table answered - the bytes
    /// an output stream added - noted for the watches, if any.
    pub fn note(&mut self, change: Change) {
        if self.watching {
            self.changes.push(change);
        }
    }

    /// The changes noted since `take_changes` last took them: for the
    /// MAP cache (J79), which must forget what they made stale before it
    /// gives anything out - within a group, before they are taken.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// A MAP on node `id`'s channel (J79): which bytes of which file it
    /// asks for, if it may have them. Reading needs no permission beyond
    /// either channel's. Otherwise the reply, into `reply`: the status,
    /// or the Link answer of a path through a symbolic link.
    pub fn map_target(&self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Result<MapTarget, usize> {
        self.mapped(store, id, message).map_err(|status| {
            if let Some(length) = self.link_reply(store, id, status, message, reply) {
                return length;
            }
            reply[0] = status as u8;
            1
        })
    }

    fn mapped(&self, store: &mut impl Store, id: NodeId, message: &[u8]) -> Result<MapTarget, Status> {
        let request = Request::decode(message).filter(|request| request.op == protocol::MAP).ok_or(Status::BadRequest)?;
        let offset = request.number;
        let length = <[u8; 8]>::try_from(request.data).map(u64::from_le_bytes).map_err(|_| Status::BadRequest)?;
        if offset % protocol::MAP_ALIGN != 0 || length == 0 {
            return Err(Status::BadRequest);
        }
        if length > protocol::MAP_MAX {
            return Err(Status::TooBig);
        }
        let (path, _) = self.resolve(id, request.name)?;
        let size = match store.stat(&path)? {
            (Kind::File, size) => size,
            (Kind::Directory, _) => return Err(Status::IsDirectory),
            // Followed by the client, as for OPEN (`link_reply`).
            (Kind::Symlink, _) => return Err(Status::Link),
        };
        let stamp = store.stamp(&path)?;
        let links = store.metadata(&path)?.links;
        let cache = crate::mapcache::cacheable(&path, links);
        let file_bytes = size.saturating_sub(offset).min(length);
        Ok(MapTarget { key: crate::mapcache::Key { path, stamp, size, offset, length }, file_bytes, cache })
    }

    /// The changes noted since the last time: for the service to tell
    /// the watches, once they are on the disk.
    pub fn take_changes(&mut self) -> Vec<Change> {
        core::mem::take(&mut self.changes)
    }

    /// A WATCH that came on node `id`'s channel (J69): what it watches - a
    /// path from the root, and whether it is a directory - if it may.
    /// Writes the reply (STAT's payload) and returns its length. Watching
    /// changes nothing: a channel for reading may watch.
    pub fn watch(&self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<(String, bool)>) {
        let answer = Request::decode(message)
            .filter(|request| request.op == protocol::WATCH)
            .ok_or(Status::BadRequest)
            .and_then(|request| self.resolve(id, request.name))
            .and_then(|(path, access)| {
                let directory = match store.stat(&path)?.0 {
                    Kind::Symlink => return Err(Status::Link),
                    kind => kind == Kind::Directory,
                };
                let length = crate::answer_request(store, access, &Request { op: protocol::STAT, name: &path, number: 0, data: &[] }, &mut reply[1..], None)?;
                Ok((length, path, directory))
            });
        match answer {
            Ok((length, path, directory)) => {
                reply[0] = Status::Ok as u8;
                (1 + length, Some((path, directory)))
            }
            Err(status) => {
                if let Some(length) = self.link_reply(store, id, status, message, reply) {
                    return (length, None);
                }
                reply[0] = status as u8;
                (1, None)
            }
        }
    }

    /// A LIVE that came on node `id`'s channel (J113): the live query,
    /// its first answer found, if it may be - its directory a path from
    /// the root. Writes the reply (a Status alone) and returns its length.
    /// Like a watch, it changes nothing: a channel for reading may ask.
    pub fn live(&self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<crate::live::Live>) {
        let answer = Request::decode(message)
            .filter(|request| request.op == protocol::LIVE)
            .ok_or(Status::BadRequest)
            .and_then(|request| {
                let (path, _) = self.resolve(id, request.name)?;
                match store.stat(&path)?.0 {
                    Kind::Symlink => return Err(Status::Link),
                    Kind::File => return Err(Status::NotDirectory),
                    Kind::Directory => {}
                }
                let text = core::str::from_utf8(request.data).map_err(|_| Status::BadQuery)?;
                crate::live::Live::new(store, &path, text)
            });
        match answer {
            Ok(live) => {
                reply[0] = Status::Ok as u8;
                (1, Some(live))
            }
            Err(status) => {
                if let Some(length) = self.link_reply(store, id, status, message, reply) {
                    return (length, None);
                }
                reply[0] = status as u8;
                (1, None)
            }
        }
    }

    /// Node `id`'s channel was closed: the node is let go - and if it was
    /// the last on a file removed while open, the file goes now.
    /// Open node `id`, in a few bytes (K146): for a service to keep with
    /// its hold, and `restore` when it is started again. None for the
    /// roots, or no such node.
    pub fn describe(&self, id: NodeId) -> Option<Vec<u8>> {
        if id == ROOT || id == ROOT_READ_ONLY {
            return None;
        }
        let node = self.slots.get(id)?.as_ref()?;
        let mut bytes = Vec::with_capacity(4 + node.path.len());
        bytes.extend_from_slice(&[node.kind as u8, u8::from(node.access == Access::ReadOnly), u8::from(node.may_touch), u8::from(node.removed)]);
        bytes.extend_from_slice(node.path.as_bytes());
        Some(bytes)
    }

    /// A node `describe` said, open again (K146): its new number - or
    /// None if what it named is not there any more (a directory removed,
    /// a file removed and closed), which the client is then told by its
    /// channel closing. With a disk that cannot say (`LostStore`), it is
    /// kept as described: the file may well be there when the disk is.
    pub fn restore(&mut self, store: &mut impl Store, bytes: &[u8]) -> Option<NodeId> {
        let (&[kind, read_only, may_touch, removed], path) = (bytes.first_chunk::<4>()?, bytes.get(4..)?);
        let path = String::from(core::str::from_utf8(path).ok()?);
        let kind = Kind::from_u8(kind);
        match store.stat(&path) {
            Ok((found, _)) if found == kind => {}
            Err(Status::DiskError) => {}
            _ => return None,
        }
        let access = if read_only == 1 { Access::ReadOnly } else { Access::ReadWrite };
        let node = Node { path, kind, access, may_touch: may_touch == 1, removed: removed == 1, gone: false };
        let id = match self.slots.iter().skip(2).position(Option::is_none) {
            Some(free) => {
                self.slots[free + 2] = Some(node);
                free + 2
            }
            None => {
                self.slots.push(Some(node));
                self.slots.len() - 1
            }
        };
        Some(id)
    }

    pub fn close(&mut self, store: &mut impl Store, id: NodeId) {
        if id == ROOT || id == ROOT_READ_ONLY {
            return;
        }
        let Some(node) = self.slots.get_mut(id).and_then(Option::take) else { return };
        if node.removed && !self.slots.iter().flatten().any(|other| other.path == node.path) {
            let _ = store.remove(&node.path);
            // Empty now? Then it goes too (a directory with files in it
            // is refused, and stays).
            let _ = store.remove(REMOVED);
        }
    }

    /// A READ_INTO on node `id`'s channel: as `crate::serve_into`.
    pub fn serve_into(&self, store: &mut impl Store, id: NodeId, message: &[u8], into: &mut [u8], reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
        let request = Request::decode(message).filter(|request| matches!(request.op, protocol::READ_INTO | protocol::READ_INTO_AT))?;
        Some(match self.resolve(id, request.name) {
            Ok((path, _)) => crate::serve_into_request(store, &Request { name: &path, ..request }, into, reply),
            Err(status) => {
                reply[0] = status as u8;
                1
            }
        })
    }

    /// A WRITE_FROM on node `id`'s channel: as `crate::serve_from`.
    pub fn serve_from(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], from: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
        let request = Request::decode(message).filter(|request| request.op == protocol::WRITE_FROM)?;
        Some(match self.resolve(id, request.name) {
            Ok((path, access)) => {
                let existed = self.watching && store.stat(&path).is_ok();
                let length = crate::serve_from_request(store, access, &Request { name: &path, ..request }, from, reply);
                if self.watching && reply[0] == Status::Ok as u8 {
                    self.changes.push(Change::new(if existed { What::Changed } else { What::Made }, &path));
                }
                length
            }
            Err(status) => {
                reply[0] = status as u8;
                1
            }
        })
    }

    /// A STREAM_OUT or STREAM_IN on node `id`'s channel: as
    /// `crate::open_stream`.
    pub fn open_stream(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<Stream>) {
        let resolved = Request::decode(message)
            .ok_or(Status::BadRequest)
            .and_then(|request| self.resolve(id, request.name).map(|(path, access)| (request, path, access)));
        match resolved {
            Ok((request, path, access)) => {
                let existed = self.watching && store.stat(&path).is_ok();
                let opened = crate::open_stream_request(store, access, &Request { name: &path, ..request }, reply);
                // An output stream's file is made or emptied as it opens.
                if self.watching && matches!(opened.1, Some(Stream::Out { .. })) {
                    self.changes.push(Change::new(if existed { What::Changed } else { What::Made }, &path));
                }
                opened
            }
            Err(status) => {
                reply[0] = status as u8;
                (1, None)
            }
        }
    }

    /// Whether a file node is open on `path`.
    fn file_open(&self, path: &str) -> bool {
        self.slots.iter().flatten().any(|node| node.kind == Kind::File && !node.removed && node.path == path)
    }

    /// Moves the file at `path`, which is open, into REMOVED; its nodes
    /// go with it.
    fn set_aside(&mut self, store: &mut impl Store, path: &str) -> Result<(), Status> {
        match store.make_directory(REMOVED) {
            Ok(()) | Err(Status::Exists) => {}
            Err(status) => return Err(status),
        }
        let aside = format!("{REMOVED}/{}", self.next_removed);
        self.next_removed += 1;
        if let Err(status) = store.rename(path, &aside) {
            let _ = store.remove(REMOVED); // made for nothing, if empty
            return Err(status);
        }
        for node in self.slots.iter_mut().flatten() {
            if node.kind == Kind::File && !node.removed && node.path == path {
                node.path = aside.clone();
                node.removed = true;
            }
        }
        Ok(())
    }

    /// REMOVE `path`: a file nobody has open, or an empty directory, at
    /// once; a file that is open, once its last node closes.
    fn remove(&mut self, store: &mut impl Store, path: &str) -> Result<(), Status> {
        if store.stat(path)?.0 == Kind::File && self.file_open(path) {
            // If it cannot be set aside (no room for REMOVED), it is
            // removed anyway - its nodes then find nothing - rather than
            // refusing a removal for something the caller cannot see.
            if self.set_aside(store, path).is_ok() {
                return Ok(());
            }
            store.remove(path)?;
            self.forget(path);
            return Ok(());
        }
        store.remove(path)?;
        self.forget(path);
        Ok(())
    }

    /// Nodes on `path`, which is not there any more, find nothing.
    fn forget(&mut self, path: &str) {
        for node in self.slots.iter_mut().flatten() {
            if !node.removed && node.path == path {
                node.gone = true;
            }
        }
    }

    /// RENAME `from` to `to`, and the open nodes' paths moved with it.
    fn rename(&mut self, store: &mut impl Store, from: &str, to: &str) -> Result<(), Status> {
        // A file replaced by a file: if the one replaced is open, it is
        // set aside first, so that its readers keep it.
        let replaces_open_file = from != to
            && matches!(store.stat(from), Ok((Kind::File, _)))
            && matches!(store.stat(to), Ok((Kind::File, _)))
            && self.file_open(to);
        let replaces_directory = from != to && matches!(store.stat(to), Ok((Kind::Directory, _)));
        if replaces_open_file {
            self.set_aside(store, to)?;
        }
        if let Err(status) = store.rename(from, to) {
            if replaces_open_file {
                self.put_back(store, to);
            }
            return Err(status);
        }
        if replaces_directory {
            self.forget(to);
        }
        if from == to {
            return Ok(());
        }
        let inside = format!("{from}/");
        for node in self.slots.iter_mut().flatten() {
            if node.removed || node.gone {
                continue;
            }
            if node.path == from {
                node.path = String::from(to);
            } else if let Some(rest) = node.path.strip_prefix(&inside) {
                node.path = format!("{to}/{rest}");
            }
        }
        Ok(())
    }

    /// Undoes `set_aside` of the file that was at `path`: the rename it
    /// was for failed.
    fn put_back(&mut self, store: &mut impl Store, path: &str) {
        let aside = format!("{REMOVED}/{}", self.next_removed - 1);
        if store.rename(&aside, path).is_ok() {
            for node in self.slots.iter_mut().flatten() {
                if node.removed && node.path == aside {
                    node.path = String::from(path);
                    node.removed = false;
                }
            }
            let _ = store.remove(REMOVED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapcache::Key;
    use crate::{DiskStore, RamStore};
    use alloc::vec;
    use taajfs::{format_volume, MemDevice};

    /// A request on node `id`'s channel: the status and the payload.
    fn ask(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, op: u8, name: &str, number: u64, data: &[u8]) -> (Status, Vec<u8>) {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op, name, number, data }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let n = nodes.serve(store, id, &message[..length], &mut reply);
        (Status::from_u8(reply[0]), reply[1..n].to_vec())
    }

    fn open_node(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, name: &str, flags: u64) -> Result<NodeId, Status> {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, name, flags).encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let (n, node) = nodes.open(store, id, &message[..length], &mut reply);
        match node {
            Some(node) => {
                assert_eq!(n, 1 + protocol::STAT_SIZE, "STAT's payload");
                Ok(node)
            }
            None => Err(Status::from_u8(reply[0])),
        }
    }

    fn read(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, name: &str) -> Result<Vec<u8>, Status> {
        match ask(nodes, store, id, protocol::READ, name, 0, &[]) {
            (Status::Ok, bytes) => Ok(bytes),
            (status, _) => Err(status),
        }
    }

    fn write(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, name: &str, data: &[u8]) -> Status {
        ask(nodes, store, id, protocol::WRITE, name, 0, data).0
    }

    fn listed(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, name: &str) -> Vec<String> {
        // One entry a request, as a client with a small reply would
        // page through: the numbering must not skip or repeat.
        let mut all = Vec::new();
        let mut from = 0;
        loop {
            let (status, payload) = ask(nodes, store, id, protocol::LIST, name, from, &[]);
            assert_eq!(status, Status::Ok);
            let got: Vec<String> = protocol::entries(&payload).map(|(name, _, _)| String::from(name)).collect();
            if got.is_empty() {
                return all;
            }
            // Take only the first, to test the paging.
            all.push(got[0].clone());
            from += 1;
        }
    }

    /// The same for every store.
    fn open_files_follow_their_file(store: &mut impl Store) {
        let mut nodes = Nodes::new(store);
        let nodes = &mut nodes;
        assert_eq!(write(nodes, store, ROOT, "a", b"first"), Status::Ok);
        assert_eq!(ask(nodes, store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);

        // A file opened: its requests carry no name.
        let file = open_node(nodes, store, ROOT, "a", open::READ | open::WRITE).unwrap();
        assert_eq!(read(nodes, store, file, ""), Ok(b"first".to_vec()));
        assert_eq!(read(nodes, store, file, "x"), Err(Status::NotDirectory), "a file has no names in it");

        // Renamed - even into another directory - it is still the same file.
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "a", 0, b"d/b").0, Status::Ok);
        assert_eq!(read(nodes, store, file, ""), Ok(b"first".to_vec()), "it follows the rename");
        assert_eq!(write(nodes, store, file, "", b"FIRST"), Status::Ok);
        assert_eq!(read(nodes, store, ROOT, "d/b"), Ok(b"FIRST".to_vec()), "and writes land in it");
        assert_eq!(read(nodes, store, ROOT, "a"), Err(Status::NotFound), "nothing was made at the old name");

        // A directory opened: names from there. Its rename moves what is open inside it.
        let dir = open_node(nodes, store, ROOT, "d", open::READ | open::DIRECTORY | open::WRITE).unwrap();
        assert_eq!(read(nodes, store, dir, "b"), Ok(b"FIRST".to_vec()));
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "d", 0, b"e").0, Status::Ok);
        assert_eq!(read(nodes, store, dir, "b"), Ok(b"FIRST".to_vec()), "the directory moved, and its node with it");
        assert_eq!(read(nodes, store, file, ""), Ok(b"FIRST".to_vec()), "and the file inside it");
        assert_eq!(nodes.get(file).unwrap().path, "e/b");

        // Removed while open: still readable and writable; the name is free.
        assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "e/b", 0, &[]).0, Status::Ok);
        assert_eq!(read(nodes, store, ROOT, "e/b"), Err(Status::NotFound), "the name is gone");
        assert_eq!(read(nodes, store, file, ""), Ok(b"FIRST".to_vec()), "the open file is not");
        assert_eq!(write(nodes, store, file, "", b"still"), Status::Ok);
        assert_eq!(listed(nodes, store, ROOT, ""), vec!["e"], "REMOVED is not listed");
        assert_eq!(read(nodes, store, ROOT, &format!("{REMOVED}/0")), Err(Status::NotFound), "nor reachable by name");
        assert_eq!(write(nodes, store, ROOT, "e/b", b"new"), Status::Ok, "a new file can take the name");
        nodes.close(store, file);
        assert!(store.stat(REMOVED).is_err(), "the last close removes it, and REMOVED with it");
        assert_eq!(read(nodes, store, ROOT, "e/b"), Ok(b"new".to_vec()), "the new file is untouched");

        // Replaced by a rename while open: the reader keeps the old one.
        assert_eq!(write(nodes, store, ROOT, "e/c", b"replacement"), Status::Ok);
        let old = open_node(nodes, store, ROOT, "e/b", open::READ).unwrap();
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "e/c", 0, b"e/b").0, Status::Ok);
        assert_eq!(read(nodes, store, old, ""), Ok(b"new".to_vec()), "the replaced file, still");
        assert_eq!(read(nodes, store, ROOT, "e/b"), Ok(b"replacement".to_vec()));
        nodes.close(store, old);
        assert!(store.stat(REMOVED).is_err());

        // What a channel allows.
        let reading = open_node(nodes, store, ROOT, "e/b", open::READ).unwrap();
        assert_eq!(write(nodes, store, reading, "", b"x"), Status::ReadOnly, "opened to read");
        assert_eq!(ask(nodes, store, reading, protocol::TOUCH, "", 0, &[]).0, Status::Ok, "but it may be stamped: it could have been opened to write");
        let only_reading = open_node(nodes, store, ROOT_READ_ONLY, "e/b", open::READ).unwrap();
        assert_eq!(ask(nodes, store, only_reading, protocol::TOUCH, "", 0, &[]).0, Status::ReadOnly, "from a read-only channel, not even that");
        nodes.close(store, only_reading);
        let from_read_only = open_node(nodes, store, ROOT_READ_ONLY, "e", open::DIRECTORY | open::WRITE);
        assert_eq!(from_read_only, Err(Status::ReadOnly), "a read-only channel gives no more");
        let readonly_dir = open_node(nodes, store, ROOT, "e", open::DIRECTORY).unwrap();
        assert_eq!(ask(nodes, store, readonly_dir, protocol::REMOVE, "b", 0, &[]).0, Status::ReadOnly);
        assert_eq!(read(nodes, store, readonly_dir, "../e/b"), Err(Status::BadName), "no way up and out");

        // The flags.
        assert_eq!(open_node(nodes, store, ROOT, "e", open::READ), Err(Status::IsDirectory));
        assert_eq!(open_node(nodes, store, ROOT, "e/b", open::DIRECTORY), Err(Status::NotDirectory));
        assert_eq!(open_node(nodes, store, ROOT, "e/b", open::CREATE | open::EXCLUSIVE | open::WRITE), Err(Status::Exists));
        assert_eq!(open_node(nodes, store, ROOT, "nothing", open::READ), Err(Status::NotFound));
        assert_eq!(open_node(nodes, store, ROOT_READ_ONLY, "made", open::CREATE), Err(Status::ReadOnly));
        let made = open_node(nodes, store, ROOT, "made", open::CREATE | open::WRITE).unwrap();
        assert_eq!(read(nodes, store, made, ""), Ok(vec![]));
        let emptied = open_node(nodes, store, ROOT, "e/b", open::WRITE | open::TRUNCATE).unwrap();
        assert_eq!(read(nodes, store, emptied, ""), Ok(vec![]));
        assert_eq!(open_node(nodes, store, ROOT, "a", 1 << 20), Err(Status::BadRequest), "an unknown flag");

        // An empty directory removed while open: its node finds nothing.
        assert_eq!(ask(nodes, store, ROOT, protocol::MKDIR, "empty", 0, &[]).0, Status::Ok);
        let empty = open_node(nodes, store, ROOT, "empty", open::DIRECTORY).unwrap();
        assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "empty", 0, &[]).0, Status::Ok);
        assert_eq!(ask(nodes, store, empty, protocol::LIST, "", 0, &[]).0, Status::NotFound);
        assert_eq!(ask(nodes, store, ROOT, protocol::MKDIR, "empty", 0, &[]).0, Status::Ok);
        assert_eq!(ask(nodes, store, empty, protocol::LIST, "", 0, &[]).0, Status::NotFound, "a new one of that name is not it");
        for id in [reading, readonly_dir, made, emptied, empty, dir] {
            nodes.close(store, id);
        }
        assert_eq!(nodes.open_count(), 0);
    }

    #[test]
    fn an_open_node_is_described_and_restored_in_a_service_started_again() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/f", b"kept"), Status::Ok);
        let file = open_node(&mut nodes, &mut store, ROOT, "d/f", open::READ).unwrap();
        let dir = open_node(&mut nodes, &mut store, ROOT, "d", open::READ | open::DIRECTORY).unwrap();
        let (file_bytes, dir_bytes) = (nodes.describe(file).unwrap(), nodes.describe(dir).unwrap());
        assert_eq!(nodes.describe(ROOT), None);
        assert_eq!(nodes.describe(99), None);
        // A new table, as a service started again has: the nodes back,
        // read as before - read only, as they were opened.
        let mut again = Nodes::new(&mut store);
        let file = again.restore(&mut store, &file_bytes).unwrap();
        assert_eq!(read(&mut again, &mut store, file, ""), Ok(b"kept".to_vec()));
        assert_eq!(write(&mut again, &mut store, file, "", b"x"), Status::ReadOnly);
        let dir = again.restore(&mut store, &dir_bytes).unwrap();
        assert_eq!(read(&mut again, &mut store, dir, "f"), Ok(b"kept".to_vec()));
        // What is not there any more is not restored; nor nonsense.
        assert_eq!(ask(&mut again, &mut store, ROOT, protocol::REMOVE, "d/f", 0, &[]).0, Status::Ok);
        assert_eq!(again.restore(&mut store, &file_bytes), None);
        assert_eq!(again.restore(&mut store, b"ab"), None);
        assert_eq!(again.restore(&mut store, &[0, 0, 0, 0, 0xff]), None);
    }

    fn map(nodes: &Nodes, store: &mut impl Store, id: NodeId, name: &str, offset: u64, length: u64) -> Result<MapTarget, Status> {
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op: protocol::MAP, name, number: offset, data: &length.to_le_bytes() }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        nodes.map_target(store, id, &message[..n], &mut reply).map_err(|_| Status::from_u8(reply[0]))
    }

    #[test]
    fn a_map_says_which_bytes_of_which_file_and_whether_to_keep_them() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/a", &[b'x'; 5000]), Status::Ok);
        let stamp = store.stamp("d/a").unwrap();
        let target = map(&nodes, &mut store, ROOT, "d/a", 4096, 8192).unwrap();
        assert_eq!(target.key, Key { path: "d/a".into(), stamp, size: 5000, offset: 4096, length: 8192 });
        assert_eq!((target.file_bytes, target.cache), (904, true), "the file's bytes past the offset; the rest zeros");
        assert_eq!(map(&nodes, &mut store, ROOT, "d/a", 8192, 4096).unwrap().file_bytes, 0, "past the end: all zeros");
        // Through a file's own channel, from a directory's, read-only.
        let file = open_node(&mut nodes, &mut store, ROOT, "d/a", open::READ).unwrap();
        assert_eq!(map(&nodes, &mut store, file, "", 0, 4096).unwrap().key.path, "d/a");
        let d = open_node(&mut nodes, &mut store, ROOT_READ_ONLY, "d", open::READ | open::DIRECTORY).unwrap();
        assert_eq!(map(&nodes, &mut store, d, "a", 0, 4096).unwrap().file_bytes, 4096);
        // What is refused.
        assert_eq!(map(&nodes, &mut store, ROOT, "d/a", 100, 4096), Err(Status::BadRequest), "not at a page");
        assert_eq!(map(&nodes, &mut store, ROOT, "d/a", 0, 0), Err(Status::BadRequest));
        assert_eq!(map(&nodes, &mut store, ROOT, "d/a", 0, protocol::MAP_MAX + 1), Err(Status::TooBig));
        assert_eq!(map(&nodes, &mut store, ROOT, "d", 0, 4096), Err(Status::IsDirectory));
        assert_eq!(map(&nodes, &mut store, ROOT, "nothing", 0, 4096), Err(Status::NotFound));
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op: protocol::MAP, name: "d/a", number: 0, data: &[1, 2, 3] }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        assert!(nodes.map_target(&mut store, ROOT, &message[..n], &mut reply).is_err() && reply[0] == Status::BadRequest as u8, "no length");
        // Through a symbolic link: the client follows it.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "l", 0, b"d/a").0, Status::Ok);
        assert_eq!(map(&nodes, &mut store, ROOT, "l", 0, 4096), Err(Status::Link));
        // A file with two names is not kept: written through the other,
        // its copy would be stale with no change to its path told.
        nodes.watching = true;
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "d/a", 0, b"b").0, Status::Ok);
        assert!(nodes.changes().contains(&Change::new(What::Changed, "d/a")), "the first name's copy forgotten");
        assert!(!map(&nodes, &mut store, ROOT, "d/a", 0, 4096).unwrap().cache);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "b", 0, &[]).0, Status::Ok);
        assert!(map(&nodes, &mut store, ROOT, "d/a", 0, 4096).unwrap().cache, "one name again");
        // A removed file still open: its place may be another's later.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "d/a", 0, &[]).0, Status::Ok);
        let target = map(&nodes, &mut store, file, "", 0, 4096).unwrap();
        assert!(target.key.path.starts_with(REMOVED) && !target.cache);
    }

    #[test]
    fn a_second_name_on_disk_and_none_in_memory() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let mut nodes = Nodes::new(&mut store);
        nodes.watching = true;
        assert_eq!(write(&mut nodes, &mut store, ROOT, "a", b"one file"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        nodes.take_changes();
        // From a directory opened, the second path is its too.
        let d = open_node(&mut nodes, &mut store, ROOT, "d", open::READ | open::DIRECTORY | open::WRITE).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "a", 0, b"d/b").0, Status::Ok);
        assert_eq!(nodes.take_changes(), [Change::new(What::Changed, "a"), Change::new(What::Made, "d/b")]);
        assert_eq!(ask(&mut nodes, &mut store, d, protocol::LINK, "b", 0, b"c").0, Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, ROOT, "d/c"), Ok(b"one file".to_vec()));
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/b", b"ONE"), Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, ROOT, "a"), Ok(b"ONE file".to_vec()), "one file, three names");
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "d", 0, b"e").0, Status::IsDirectory);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "a", 0, b"d/b").0, Status::Exists);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "a", 0, &[0xFF]).0, Status::BadRequest);
        // Removed by one name, the others still have it.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "a", 0, &[]).0, Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, ROOT, "d/c"), Ok(b"ONE file".to_vec()));
        // Files in memory have no hard links.
        let mut memory = RamStore::new();
        let mut nodes = Nodes::new(&mut memory);
        assert_eq!(write(&mut nodes, &mut memory, ROOT, "a", b"x"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut memory, ROOT, protocol::LINK, "a", 0, b"b").0, Status::NotPermitted);
    }

    #[test]
    fn remove_takes_a_symbolic_link_not_what_it_names() {
        // REMOVE acts on the link itself (protocol::follows_last): one to
        // a file leaves the file, one to nothing goes too (git's probe at
        // `git init`, K260), one to a directory leaves the directory.
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "file", b"kept"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "dir", 0, &[]).0, Status::Ok);
        for (link, target) in [("to-file", "file"), ("to-nothing", "testing"), ("to-dir", "dir")] {
            assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, link, 0, target.as_bytes()).0, Status::Ok, "{link}");
        }
        for link in ["to-file", "to-nothing", "to-dir"] {
            assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, link, 0, &[]).0, Status::Ok, "{link}");
            assert_eq!(store.stat(link), Err(Status::NotFound), "{link} is gone");
        }
        assert_eq!(read(&mut nodes, &mut store, ROOT, "file"), Ok(b"kept".to_vec()));
        assert_eq!(store.stat("dir"), Ok((Kind::Directory, 0)));
    }

    #[test]
    fn open_files_follow_their_file_in_memory() {
        open_files_follow_their_file(&mut RamStore::new());
    }

    #[test]
    fn open_files_follow_their_file_on_disk() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        open_files_follow_their_file(&mut DiskStore::mount(device).unwrap());
    }

    #[test]
    fn open_files_follow_their_file_on_ext4() {
        let Some(mut store) = crate::ext4::tests::empty_volume() else { return };
        open_files_follow_their_file(&mut store);
        // What was removed while open was on the orphan list, never in a
        // directory: e2fsck finds nothing left of it.
        assert_eq!(crate::ext4::tests::not_clean(store), None);
    }

    #[test]
    fn a_removed_open_file_on_ext4_left_by_a_stop_is_freed_at_the_next_mount() {
        let Some(mut store) = crate::ext4::tests::volume_written(true) else { return };
        let mut nodes = Nodes::new(&mut store);
        let before = store.free_bytes();
        assert_eq!(write(&mut nodes, &mut store, ROOT, "tmp", &[7u8; 2000]), Status::Ok);
        let open = open_node(&mut nodes, &mut store, ROOT, "tmp", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "tmp", 0, &[]).0, Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, open, ""), Ok(vec![7u8; 2000]), "still read");
        assert!(store.free_bytes() < before);
        // The service stops here, its node never closed; the volume is
        // mounted again: the orphan list emptied, its blocks free.
        let mut store = crate::ext4::Ext4Store::mount(store.into_device(), true).unwrap();
        assert!(store.stat(REMOVED).is_err(), "REMOVED was never on the disk");
        assert_eq!(store.free_bytes(), before, "freed at the mount");
        let _nodes = Nodes::new(&mut store);
        assert_eq!(crate::ext4::tests::not_clean(store), None);
    }

    #[test]
    fn a_removed_open_file_left_by_a_stop_is_removed_at_the_start() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "tmp", b"scratch"), Status::Ok);
        let _open = open_node(&mut nodes, &mut store, ROOT, "tmp", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "tmp", 0, &[]).0, Status::Ok);
        let free = store.free_blocks();
        // The service stops here, its node never closed; the volume is
        // mounted again.
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        assert!(store.stat(REMOVED).is_ok(), "it is on the disk");
        let _nodes = Nodes::new(&mut store);
        assert!(store.stat(REMOVED).is_err(), "and gone once a service starts");
        assert!(store.free_blocks() > free, "its blocks free again");
    }

    /// A TaajFS store, for what only it keeps (owners, modes, links).
    fn disk() -> DiskStore<MemDevice> {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        DiskStore::mount(device).unwrap()
    }

    #[test]
    fn modes_owners_and_times_are_kept_and_said() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"data"), Status::Ok);
        let (_, payload) = ask(&mut nodes, &mut store, ROOT, protocol::STAT, "f", 0, &[]);
        assert_eq!(payload.len(), protocol::STAT_SIZE);
        assert_eq!(protocol::meta(&payload).mode, 0o644);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::CHMOD, "f", 0o750, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::CHMOD, "f", 0o10000, &[]).0, Status::BadRequest, "past 0o7777");
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::CHOWN, "f", 1000 | 100 << 32, &[]).0, Status::Ok);
        let mut times = [0u8; 16];
        times[..8].copy_from_slice(&42u64.to_le_bytes());
        times[8..].copy_from_slice(&protocol::TIME_LEAVE.to_le_bytes());
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::UTIMES, "f", 0, &times).0, Status::Ok);
        let (_, payload) = ask(&mut nodes, &mut store, ROOT, protocol::STAT, "f", 0, &[]);
        let meta = protocol::meta(&payload);
        assert_eq!((meta.mode, meta.owner, meta.group, meta.accessed), (0o750, 1000, 100, 42));
        assert_eq!(protocol::stat(&payload), Some((Kind::File, 4)), "the old fields as they were");
        // A directory, and the root.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::CHMOD, "d", 0o700, &[]).0, Status::Ok);
        assert_eq!(protocol::meta(&ask(&mut nodes, &mut store, ROOT, protocol::STAT, "d", 0, &[]).1).mode, 0o700);
        // Not on a channel to read.
        assert_eq!(ask(&mut nodes, &mut store, ROOT_READ_ONLY, protocol::CHMOD, "f", 0o600, &[]).0, Status::ReadOnly);
        // A store that keeps none says yes, and the defaults.
        let mut ram = RamStore::new();
        let mut ram_nodes = Nodes::new(&mut ram);
        assert_eq!(write(&mut ram_nodes, &mut ram, ROOT, "g", b"x"), Status::Ok);
        assert_eq!(ask(&mut ram_nodes, &mut ram, ROOT, protocol::CHMOD, "g", 0o755, &[]).0, Status::Ok);
        assert_eq!(protocol::meta(&ask(&mut ram_nodes, &mut ram, ROOT, protocol::STAT, "g", 0, &[]).1).mode, 0o644);
        assert_eq!(ask(&mut ram_nodes, &mut ram, ROOT, protocol::SYMLINK, "l", 0, b"g").0, Status::BadRequest);
    }

    /// The file the chooser hands out (chooser-media-1, K279): a channel
    /// opened to read, read at any offset in any order - `video` reads an
    /// AVI's index at its end first, then chunk after chunk, and jumps on
    /// Left and Right - nothing on the channel keeping a place; and never
    /// written through.
    #[test]
    fn a_file_opened_to_read_is_read_at_any_offset_in_any_order() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        let bytes: Vec<u8> = (0..9000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(write(&mut nodes, &mut store, ROOT, "film.avi", &bytes), Status::Ok);
        let film = open_node(&mut nodes, &mut store, ROOT, "film.avi", open::READ).unwrap();
        for offset in [8990u64, 0, 4096, 17, 8999, 4000, 9000] {
            let (status, payload) = ask(&mut nodes, &mut store, film, protocol::READ, "", offset, &[]);
            assert_eq!(status, Status::Ok, "at {offset}");
            let end = (offset as usize + payload.len()).min(bytes.len());
            assert!(!payload.is_empty() || offset == 9000, "at {offset}");
            assert_eq!(payload, &bytes[offset as usize..end], "at {offset}");
        }
        assert_ne!(ask(&mut nodes, &mut store, film, protocol::WRITE, "", 0, b"x").0, Status::Ok, "opened to read only");
        let (status, payload) = ask(&mut nodes, &mut store, film, protocol::READ, "", 0, &[]);
        assert_eq!((status, payload[0]), (Status::Ok, 0), "the file as it was");
    }

    #[test]
    fn a_path_through_a_link_is_answered_with_the_link() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "real", 0, &[]).0, Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "real/f", b"in real"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "alias", 0, b"real").0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "abs", 0, b"/elsewhere/x").0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "empty", 0, b"").0, Status::BadRequest);
        // READLINK and lstat-STAT: the link itself.
        let (status, target) = ask(&mut nodes, &mut store, ROOT, protocol::READLINK, "alias", 0, &[]);
        assert_eq!((status, target.as_slice()), (Status::Ok, &b"real"[..]));
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::READLINK, "real/f", 0, &[]).0, Status::BadRequest);
        let (_, payload) = ask(&mut nodes, &mut store, ROOT, protocol::STAT, "alias", 0, &[]);
        assert_eq!(protocol::stat(&payload), Some((Kind::Symlink, 4)));
        // Through it, or following it: Link, where it ends in the name
        // sent, and its target.
        for (op, name, number) in [
            (protocol::READ, "alias/f", 0),
            (protocol::STAT, "alias/f", 0),
            (protocol::STAT, "alias", protocol::STAT_FOLLOW),
            (protocol::READ, "abs", 0),
            // A link's attributes are its target's (J111).
            (protocol::ATTRS, "abs", 0),
            (protocol::ATTR_READ, "abs", 0),
        ] {
            let (status, payload) = ask(&mut nodes, &mut store, ROOT, op, name, number, &[]);
            assert_eq!(status, Status::Link, "{name}");
            let (consumed, target) = protocol::link(&payload).unwrap();
            let link = name.split('/').next().unwrap();
            assert_eq!(consumed, link.len(), "{name}");
            assert_eq!(target, if link == "abs" { &b"/elsewhere/x"[..] } else { &b"real"[..] });
        }
        // From a directory's own channel: counted in the name it sent.
        let real = open_node(&mut nodes, &mut store, ROOT, "real", open::READ | open::DIRECTORY).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "real/up", 0, b"..").0, Status::Ok);
        let (status, payload) = ask(&mut nodes, &mut store, real, protocol::READ, "up/real/f", 0, &[]);
        assert_eq!(status, Status::Link);
        assert_eq!(protocol::link(&payload), Some((2, &b".."[..])));
        // Opening through it: Link too.
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, "alias/f", open::READ).encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        let (n, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
        assert!(node.is_none());
        assert_eq!((Status::from_u8(reply[0]), protocol::link(&reply[1..n])), (Status::Link, Some((5, &b"real"[..]))));
        // Opening the link itself: Link, the whole name consumed.
        let mut abs = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, "abs", open::READ).encode(&mut abs).unwrap();
        let (n, node) = nodes.open(&mut store, ROOT, &abs[..length], &mut reply);
        assert!(node.is_none());
        assert_eq!((Status::from_u8(reply[0]), protocol::link(&reply[1..n])), (Status::Link, Some((3, &b"/elsewhere/x"[..]))));
        // Removing it removes the link, not what it points to.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "alias", 0, &[]).0, Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, ROOT, "real/f"), Ok(b"in real".to_vec()));
        // A wrong path with no link in it: as before.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::READ, "nowhere/f", 0, &[]).0, Status::NotFound);
    }

    #[test]
    fn listing_the_root_pages_past_the_hidden_directory() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        for name in ["a", "m", "z"] {
            assert_eq!(write(&mut nodes, &mut store, ROOT, name, b"."), Status::Ok);
        }
        let open = open_node(&mut nodes, &mut store, ROOT, "m", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "m", 0, &[]).0, Status::Ok);
        assert_eq!(listed(&mut nodes, &mut store, ROOT, ""), vec!["a", "z"], "one at a time");
        let (_, payload) = ask(&mut nodes, &mut store, ROOT, protocol::LIST, "", 0, &[]);
        let all: Vec<&str> = protocol::entries(&payload).map(|(name, _, _)| name).collect();
        assert_eq!(all, vec!["a", "z"], "all at once");
        nodes.close(&mut store, open);
    }

    #[test]
    fn a_query_finds_what_its_directory_reaches_and_never_what_waits_removed() {
        use taajfs::format::attribute_type::INT32;
        let mut device = MemDevice::new(512);
        taajfs::format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        let mut data = [0u8; 64];
        for name in ["a", "d/b", "gone"] {
            assert_eq!(write(&mut nodes, &mut store, ROOT, name, b"."), Status::Ok);
            let length = protocol::attribute_data(&mut data, "rating", &3i32.to_le_bytes()).unwrap();
            assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_WRITE, name, u64::from(INT32), &data[..length]).0, Status::Ok);
        }
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKINDEX, "", u64::from(INT32), b"rating").0, Status::Ok);
        let open = open_node(&mut nodes, &mut store, ROOT, "gone", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "gone", 0, &[]).0, Status::Ok);
        let query = |nodes: &mut Nodes, store: &mut DiskStore<MemDevice>, id, dir: &str| {
            let (status, payload) = ask(nodes, store, id, protocol::QUERY, dir, 0, b"rating == 3");
            assert_eq!(status, Status::Ok);
            protocol::query_entries(&payload).map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(query(&mut nodes, &mut store, ROOT, ""), ["a", "d/b"]);
        // Asked on a directory's own channel: only what it reaches, by
        // paths from it.
        let d = open_node(&mut nodes, &mut store, ROOT, "d", open::READ | open::DIRECTORY).unwrap();
        assert_eq!(query(&mut nodes, &mut store, d, ""), ["b"]);
        nodes.close(&mut store, open);
        nodes.close(&mut store, d);
        assert_eq!(query(&mut nodes, &mut store, ROOT, ""), ["a", "d/b"]);
    }

    #[test]
    fn open_files_are_counted() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"."), Status::Ok);
        let ids: Vec<NodeId> = (0..protocol::OPEN_MAX).map(|_| open_node(&mut nodes, &mut store, ROOT, "f", open::READ).unwrap()).collect();
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "f", open::READ), Err(Status::Busy));
        nodes.close(&mut store, ids[7]);
        let again = open_node(&mut nodes, &mut store, ROOT, "f", open::READ).unwrap();
        assert_eq!(again, ids[7], "a free slot is used again");
        nodes.close(&mut store, ROOT);
        assert!(nodes.get(ROOT).is_some(), "the root channels are never closed");
    }
    #[test]
    fn changes_are_noted_while_someone_watches() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        // Nobody watching: nothing noted.
        assert_eq!(write(&mut nodes, &mut store, ROOT, "quiet", b"x"), Status::Ok);
        assert!(nodes.take_changes().is_empty());

        nodes.watching = true;
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::WATCH, "", 0).encode(&mut message).unwrap();
        let (n, watched) = nodes.watch(&mut store, ROOT, &message[..length], &mut reply);
        assert_eq!((Status::from_u8(reply[0]), n, watched), (Status::Ok, 1 + protocol::STAT_SIZE, Some((String::new(), true))));
        let length = Request::new(protocol::WATCH, "nowhere", 0).encode(&mut message).unwrap();
        assert_eq!(nodes.watch(&mut store, ROOT, &message[..length], &mut reply).1, None);
        assert_eq!(Status::from_u8(reply[0]), Status::NotFound);

        assert_eq!(write(&mut nodes, &mut store, ROOT, "a", b"one"), Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "a", b"two"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::RENAME, "a", 0, b"d/b").0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "quiet", 0, &[]).0, Status::Ok);
        // Refused: nothing changed, nothing noted.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "nowhere", 0, &[]).0, Status::NotFound);
        assert!(open_node(&mut nodes, &mut store, ROOT, "made", open::CREATE | open::WRITE).is_ok());
        assert_eq!(
            nodes.take_changes(),
            vec![
                Change::new(What::Made, "a"),
                Change::new(What::Changed, "a"),
                Change::new(What::Made, "d"),
                Change::renamed("a", "d/b"),
                Change::new(What::Removed, "quiet"),
                Change::new(What::Made, "made"),
            ]
        );
        assert!(nodes.take_changes().is_empty(), "taken");
    }

    // smallfiles-3: the file service answers an OPEN that only made an
    // empty file before committing it, and commits it with the next
    // change, the next request on an open file, or soon after. These
    // drive the same steps through Nodes on a TaajFS store: `hold`, the
    // requests, then `commit_held` - or a power cut instead (the store
    // mounted again from its device: what was not committed is gone).

    /// The store after a power cut: mounted again from what its device
    /// holds - checked clean first.
    fn after_power_cut(store: DiskStore<MemDevice>) -> DiskStore<MemDevice> {
        let mut device = store.into_device();
        let report = taajfs::check::check(&mut device).expect("a volume");
        assert!(report.is_clean(), "nothing corrupt: {:?}", report.problems);
        DiskStore::mount(device).unwrap()
    }

    const MAKE: u64 = open::WRITE | open::CREATE;

    #[test]
    fn an_open_says_what_it_changed() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        open_node(&mut nodes, &mut store, ROOT, "new", MAKE).unwrap();
        assert_eq!(nodes.last_opened, Opened::Made, "made where there was nothing");
        open_node(&mut nodes, &mut store, ROOT, "new", MAKE).unwrap();
        assert_eq!(nodes.last_opened, Opened::Unchanged, "there already: as it was");
        assert_eq!(write(&mut nodes, &mut store, ROOT, "full", b"bytes"), Status::Ok);
        open_node(&mut nodes, &mut store, ROOT, "full", MAKE | open::TRUNCATE).unwrap();
        assert_eq!(nodes.last_opened, Opened::Emptied, "a file emptied is not a file made");
        open_node(&mut nodes, &mut store, ROOT, "fresh", MAKE | open::TRUNCATE).unwrap();
        assert_eq!(nodes.last_opened, Opened::Made, "nothing there to empty: made");
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "new", MAKE | open::EXCLUSIVE), Err(Status::Exists));
        assert_eq!(nodes.last_opened, Opened::Unchanged, "refused: nothing changed");
        open_node(&mut nodes, &mut store, ROOT, "", open::DIRECTORY).unwrap();
        assert_eq!(nodes.last_opened, Opened::Unchanged);
    }

    #[test]
    fn a_file_made_and_not_yet_committed_is_there_for_everyone() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        store.hold();
        let made = open_node(&mut nodes, &mut store, ROOT, "a", MAKE).unwrap();
        assert!(store.holds_changes(), "held, not committed");
        // Looked up, by name and through the file.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::STAT, "a", protocol::STAT_FOLLOW, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, made, protocol::STAT, "", 0, &[]).0, Status::Ok);
        assert!(listed(&mut nodes, &mut store, ROOT, "").contains(&String::from("a")));
        // A second client making the same name: there already.
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "a", MAKE | open::EXCLUSIVE), Err(Status::Exists));
        let second = open_node(&mut nodes, &mut store, ROOT, "a", MAKE).unwrap();
        assert_eq!(nodes.last_opened, Opened::Unchanged, "the same file, not a second one");
        // Written by the second, read by the first: one file.
        assert_eq!(write(&mut nodes, &mut store, second, "", b"one file"), Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, made, ""), Ok(b"one file".to_vec()));
        store.commit_held().unwrap();
        let mut store = after_power_cut(store);
        let mut data = [0u8; 16];
        assert_eq!(store.read("a", 0, &mut data), Ok(8), "made and written: one commit, all of it");
    }

    #[test]
    fn a_file_made_then_renamed_or_removed_before_its_commit() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        store.hold();
        let renamed = open_node(&mut nodes, &mut store, ROOT, "first", MAKE).unwrap();
        let removed = open_node(&mut nodes, &mut store, ROOT, "gone", MAKE).unwrap();
        // A rename and a removal are changes: in the real service their
        // group commits, and the files made go with it.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::RENAME, "first", 0, b"second").0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "gone", 0, &[]).0, Status::Ok);
        // The open files follow: the renamed one by its new name; the
        // removed one still reads, as on Unix.
        assert_eq!(write(&mut nodes, &mut store, renamed, "", b"moved"), Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, removed, "", b"unnamed"), Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, removed, ""), Ok(b"unnamed".to_vec()));
        store.commit_held().unwrap();
        let mut store = after_power_cut(store);
        let mut data = [0u8; 16];
        assert_eq!(store.read("second", 0, &mut data), Ok(5));
        assert_eq!(store.stat("first"), Err(Status::NotFound));
        assert_eq!(store.stat("gone"), Err(Status::NotFound));
    }

    #[test]
    fn a_power_cut_loses_only_what_was_never_promised() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "kept", b"before"), Status::Ok);
        // 1. Made and answered, never written, the power cut before the
        //    commit: the empty file may be gone - and is. POSIX promises
        //    nothing of it before fsync; nothing else is touched.
        store.hold();
        open_node(&mut nodes, &mut store, ROOT, "empty", MAKE).unwrap();
        let mut store = after_power_cut(store);
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(store.stat("empty"), Err(Status::NotFound), "never promised: gone");
        let mut data = [0u8; 16];
        assert_eq!(store.read("kept", 0, &mut data), Ok(6), "what was committed is there");
        // 2. Made, then written: the write's answer comes after the
        //    commit, which carries the file made - both there.
        store.hold();
        let file = open_node(&mut nodes, &mut store, ROOT, "written", MAKE).unwrap();
        assert_eq!(write(&mut nodes, &mut store, file, "", b"promised"), Status::Ok);
        store.commit_held().unwrap();
        // 3. fsync's request on the file (a STAT on its channel) commits
        //    a file made and not written.
        store.hold();
        let synced = open_node(&mut nodes, &mut store, ROOT, "synced", MAKE).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, synced, protocol::STAT, "", 0, &[]).0, Status::Ok);
        store.commit_held().unwrap();
        // 4. Made and written, the power cut before that commit: the
        //    write was never answered - the file may be gone; nothing
        //    is half there.
        store.hold();
        let lost = open_node(&mut nodes, &mut store, ROOT, "unanswered", MAKE).unwrap();
        assert_eq!(write(&mut nodes, &mut store, lost, "", b"not yet"), Status::Ok);
        let mut store = after_power_cut(store);
        assert_eq!(store.read("written", 0, &mut data), Ok(8), "answered after its commit: there");
        assert_eq!(store.stat("synced"), Ok((Kind::File, 0)), "fsynced: there, empty");
        assert_eq!(store.stat("unanswered"), Err(Status::NotFound), "never answered: gone, whole");
        assert_eq!(store.read("kept", 0, &mut data), Ok(6));
    }

    #[test]
    fn a_file_made_whole_is_made_then_changed_and_a_rewrite_changed_once() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        nodes.watching = true;
        // New: Made, then Changed - as TRUNCATE and WRITE told, so a
        // watcher that reads again on Changed sees the new contents.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE_WHOLE, "w", 0, b"one").0, Status::Ok);
        assert_eq!(nodes.take_changes(), vec![Change::new(What::Made, "w"), Change::new(What::Changed, "w")]);
        // There: one Changed (TRUNCATE and WRITE told two).
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE_WHOLE, "w", 0, b"two").0, Status::Ok);
        assert_eq!(nodes.take_changes(), vec![Change::new(What::Changed, "w")]);
        // Refused: nothing.
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        nodes.take_changes();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE_WHOLE, "d", 0, b"x").0, Status::IsDirectory);
        assert!(nodes.take_changes().is_empty());
    }

    #[test]
    fn a_window_read_comes_through_a_node_as_from_the_root() {
        // READ_INTO_AT on a directory's channel, its name from there
        // (cp-big-2): the file's bytes at the object's place.
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/f", b"hello, window"), Status::Ok);
        let dir = open_node(&mut nodes, &mut store, ROOT, "d", open::DIRECTORY).unwrap();
        let mut message = [0u8; MESSAGE_MAX];
        let place = [3u64.to_le_bytes(), 8u64.to_le_bytes()].concat();
        let length = Request { op: protocol::READ_INTO_AT, name: "f", number: 7, data: &place }.encode(&mut message).unwrap();
        let mut into = [b'.'; 12];
        let mut reply = [0u8; MESSAGE_MAX];
        let n = nodes.serve_into(&mut store, dir, &message[..length], &mut into, &mut reply).expect("a READ_INTO_AT");
        assert_eq!((Status::from_u8(reply[0]), n), (Status::Ok, 9));
        assert_eq!(u64::from_le_bytes(reply[1..9].try_into().unwrap()), 6);
        assert_eq!(&into, b"...window...");
    }
}
