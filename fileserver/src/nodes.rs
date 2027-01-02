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
//! else. And a file opened with `open::WRITE` but not `open::READ` is
//! written only (k275-chooser-1): its channel refuses every request that
//! would give what is in the file (`gives_contents`: READ, READ_INTO,
//! READ_INTO_AT, MAP, STREAM_IN, ATTRS, ATTR_READ; and LIST, QUERY and
//! READLINK, which a file never answers anyway) with NotPermitted, and
//! no channel that reads can be opened from it - so a program can be
//! handed one file to write, as the file chooser hands a save, and not
//! read it. Its STAT is still said, as fstat on O_WRONLY. One
//! exception, POSIX's: a file opened to read from a channel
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
use alloc::sync::Arc;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::protocol::{self, open, Kind, Request, Status, MESSAGE_MAX};
use crate::disk::CLONES;
use crate::view::View;
use crate::watch::{Change, What};
use crate::{names, Access, Store, Stream};

/// The directory removed-but-open files wait in, at the root of the
/// volume. No client can name it (`Nodes::resolve`), and LIST leaves it
/// out; it exists only while it holds something.
pub const REMOVED: &str = ".taaj-removed";

/// The root of the tree `path` is in (j114-rest-1): a writable clone's,
/// `.clones/NAME`, for a path in one; the live tree's, "", for any other.
/// Each tree keeps its own REMOVED: a file is set aside by a rename, and
/// a rename never crosses from one tree to another (CrossMount).
fn tree_of(path: &str) -> String {
    let parts: Vec<&str> = names(path).take(2).collect();
    match parts[..] {
        [first, clone] if first == CLONES => format!("{CLONES}/{clone}"),
        _ => String::new(),
    }
}

/// `name` at the root `root` ("" the live tree's).
fn at_root(root: &str, name: &str) -> String {
    if root.is_empty() { String::from(name) } else { format!("{root}/{name}") }
}

/// The REMOVED a file at `path` waits in once removed while open: its
/// tree's.
pub fn removed_dir(path: &str) -> String {
    at_root(&tree_of(path), REMOVED)
}

/// Whether `path` is a REMOVED, or in one: the live tree's or a clone's.
pub fn in_removed(path: &str) -> bool {
    let dir = removed_dir(path);
    let parts: Vec<&str> = names(path).collect();
    let depth = names(&dir).count();
    parts.len() >= depth && parts[..depth].iter().copied().eq(names(&dir))
}

/// Whether the directory `dir` is a tree's root, where a REMOVED may be:
/// the live root, or a clone's (`.clones/NAME`).
pub fn holds_removed(dir: &str) -> bool {
    let parts: Vec<&str> = names(dir).collect();
    parts.is_empty() || (parts.len() == 2 && parts[0] == CLONES)
}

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
    /// Asked with protocol::MAP_PROGRAM: a program's image.
    pub program: bool,
    /// Asked with protocol::MAP_PAGED (J29 part 2): a paged object is
    /// welcome - and the length may be more than MAP_MAX.
    pub paged: bool,
    /// MAP_SHARE (j79-shared-1): the file's shared object.
    pub share: bool,
    /// MAP_SHARE_WRITE: it may be mapped writable (the channel may write).
    pub write: bool,
    /// MAP_SHARE_READS (fs-pages-2): for libc's read() to copy from.
    pub reads: bool,
}

/// Which node a channel stands for: an index into the table.
pub type NodeId = usize;

/// The service's channel for changing files: the root, open to change.
pub const ROOT: NodeId = 0;
/// Its channel for reading only: the root, open to read.
pub const ROOT_READ_ONLY: NodeId = 1;

/// A bit of a client's number (`Node::client`): a twin of a root's -
/// a program's own channel made from a root it holds (unix-named-2's
/// third review). With the roots' own clients they are counted together
/// as well as each alone (`sockets::from_root`, `ROOT_POOL_MAX`): a root
/// holder may make as many of them as it likes, the service being unable
/// to tell its holders apart. Kept through a restart with the number.
pub const ROOT_POOL: u64 = 1 << 63;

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
    /// Whether what is in it may be read through its channel: false only
    /// for a file opened with open::WRITE and without open::READ - written
    /// only (`gives_contents`), whatever `access` says of changing it.
    pub reads: bool,
    /// A file removed while open: it waits in REMOVED.
    removed: bool,
    /// A directory that was removed: there is nothing here any more.
    gone: bool,
    /// Opened through a user's view (K108, users-1): all it reaches is
    /// what the view shows, and it changes only inside the view's home.
    /// Kept by every node opened from it - a channel's rights only
    /// narrow.
    pub view: Option<Arc<View>>,
    /// Whose channel this is, as far as the service can tell
    /// (unix-named-2): a node opened on one of the root's two channels
    /// starts a client of its own - a session's view, its directory in
    /// /tmp, a program's private root - and every node opened from it,
    /// and its twins, are that client's too. The roots are clients 0 and
    /// 1, shared by every program given them. What the service limits
    /// per client (a named socket's ports, `sockets::CLIENT_PORTS_MAX`)
    /// is counted by it.
    pub client: u64,
}

impl Node {
    /// Whether its channel may be bound QUIET_END (speed-read-1): its
    /// client's close then queues its key at the service's port without
    /// running the service at once, and the node is closed at the next
    /// wake - before any request that comes after the close, which is
    /// queued after it. Only where nothing but the service's own answers
    /// can tell whether it is closed yet: a file or a directory opened
    /// only to read - nothing written through it, nothing for its close
    /// to commit. (What it asks can make it matter after all: `asks_loud`.)
    pub fn ends_quietly(&self) -> bool {
        self.access == Access::ReadOnly && matches!(self.kind, Kind::File | Kind::Directory)
    }
}

/// Whether a request on an open node's channel makes its close matter
/// to others (speed-read-1): a lock (FLOCK, LOCK - its close lets other
/// clients' waits have theirs), a mapping (MAP, SHM_* - its close writes
/// and lets go of shared pages) or a ring (RING - its close ends the
/// ring's requests). From then on its channel is bound READY: its close
/// is served at once, as before.
pub fn asks_loud(message: &[u8]) -> bool {
    crate::locks::Locks::asks(message) || matches!(message.first(), Some(&(protocol::MAP | protocol::RING | protocol::SHM_OPEN | protocol::SHM_SIZE | protocol::SHM_UNLINK)))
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
    /// The client the next node opened on a root's channel starts
    /// (`Node::client`): never given twice while the service runs.
    next_client: u64,
    /// The clients a service before this one numbered, by their old
    /// numbers, as this one numbers them (`restored_client`): its nodes
    /// and ports come back from its hold as their clients' still.
    restored_clients: BTreeMap<u64, u64>,
    /// The client given the nodes of a record from before clients were
    /// kept, by their view's home (`restore`).
    restored_homes: BTreeMap<String, u64>,
    /// Whether this service answers the tests' requests (CRASH, STALL)
    /// at all - on its own root channel, and only when its store can be
    /// changed. Off unless the service turns it on: the file service
    /// does (the disk's, and the kernel's selftest's); /tmp, /dev,
    /// /system, /proc and /mnt do not - every session is given some of
    /// them, and one program must not stop or hold what all wait on
    /// (k275-chooser-1, the last check).
    pub test_requests: bool,
    /// The open nodes whose description (`describe`) a request changed -
    /// renamed, or under a directory renamed; set aside in REMOVED, or
    /// put back - for the service to keep again with its hold (K146,
    /// hold-rekeep-1): only those, not every open node. None until
    /// `track_moves`: a table no service empties notes nothing.
    moved: Option<Vec<NodeId>>,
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
        let root = |access, client| Some(Node { path: String::new(), kind: Kind::Directory, access, may_touch: access == Access::ReadWrite, reads: true, removed: false, gone: false, view: None, client });
        let mut nodes = Nodes {
            slots: alloc::vec![root(Access::ReadWrite, ROOT as u64), root(Access::ReadOnly, ROOT_READ_ONLY as u64)],
            next_removed: 0,
            watching: false,
            changes: Vec::new(),
            last_opened: Opened::Unchanged,
            test_requests: false,
            next_client: ROOT_READ_ONLY as u64 + 1,
            restored_clients: BTreeMap::new(),
            restored_homes: BTreeMap::new(),
            moved: None,
        };
        // The live tree's REMOVED, and each writable clone's (j114-rest-1).
        let mut clones: Vec<String> = Vec::new();
        let _ = store.list(CLONES, 0, &mut |name, kind, _| {
            if kind == Kind::Directory {
                clones.push(format!("{CLONES}/{name}"));
            }
            true
        });
        nodes.tidy_removed(store, "");
        for clone in &clones {
            nodes.tidy_removed(store, clone);
        }
        nodes
    }

    /// The REMOVED of the tree whose root is `root` ("" the live one;
    /// `.clones/NAME`) emptied of every file no open node waits on, and
    /// removed if that leaves it empty.
    fn tidy_removed(&mut self, store: &mut impl Store, root: &str) {
        let dir = at_root(root, REMOVED);
        let mut left: Vec<String> = Vec::new();
        let _ = store.list(&dir, 0, &mut |name, _, _| {
            left.push(format!("{dir}/{name}"));
            true
        });
        for path in &left {
            if !self.slots.iter().flatten().any(|node| node.removed && !node.gone && node.path == *path) {
                let _ = store.remove(path);
            }
        }
        let _ = store.remove(&dir);
    }

    /// The tree whose root is `root` was replaced behind the requests
    /// (`crate::replaced_tree`, j114-rest-1): rolled back, or a clone
    /// made or deleted. The files that waited in its REMOVED went with
    /// it - their nodes find nothing - and what is there now (the
    /// snapshot's own, which waited for nodes long closed) is removed;
    /// a tree that is gone takes every node in it.
    pub fn tree_replaced(&mut self, store: &mut impl Store, root: &str) {
        let dir = at_root(root, REMOVED);
        let prefix = format!("{dir}/");
        let tree_gone = !root.is_empty() && store.stat(root).is_err();
        let inside = format!("{root}/");
        for node in self.slots.iter_mut().flatten() {
            let in_tree = !root.is_empty() && (node.path == root || node.path.starts_with(&inside));
            if (node.removed && node.path.starts_with(&prefix)) || (tree_gone && in_tree) {
                node.gone = true;
            }
        }
        self.tidy_removed(store, root);
    }

    /// The node `id` stands for, if it is open.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.slots.get(id).and_then(Option::as_ref)
    }

    /// From now on, the nodes a request moves are noted, for
    /// `take_moved` (a service with a hold, K146).
    pub fn track_moves(&mut self) {
        self.moved.get_or_insert_with(Vec::new);
    }

    /// The open nodes moved since the last call - those whose
    /// description changed - sorted, each once; and the list emptied.
    pub fn take_moved(&mut self) -> Vec<NodeId> {
        let Some(moved) = self.moved.as_mut() else { return Vec::new() };
        let mut moved = core::mem::take(moved);
        moved.sort_unstable();
        moved.dedup();
        moved
    }

    /// Notes node `id` as moved, if moves are tracked.
    fn note_moved(moved: &mut Option<Vec<NodeId>>, id: NodeId) {
        if let Some(moved) = moved {
            moved.push(id);
        }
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
            // The node itself. A file keeps what it was opened with, as a
            // Unix descriptor does (moved or removed since, it is still
            // the holder's to write); a directory of a view changes only
            // inside the home - the view's root, and the home itself,
            // never (their mode, owner, times, attributes).
            let access = match &node.view {
                Some(view) if node.kind == Kind::Directory && !view.writable(&node.path) => Access::ReadOnly,
                _ => node.access,
            };
            return Ok((node.path.clone(), access));
        }
        if node.kind == Kind::File {
            return Err(Status::NotDirectory);
        }
        // "." and ".." are the client's to work out, by name (J62): sent,
        // they are bad names here - before a view looks at the path, so
        // "home/ann/../bob" is never taken for a name in ann's home,
        // whatever a store would make of it.
        if names(name).any(|part| part == "." || part == "..") {
            return Err(Status::BadName);
        }
        let path = if node.path.is_empty() { names(name).collect::<Vec<_>>().join("/") } else { format!("{}/{}", node.path, names(name).collect::<Vec<_>>().join("/")) };
        // Reached through a name: REMOVED is the service's own (a
        // clone's too, j114-rest-1).
        if in_removed(&path) {
            return Err(Status::NotFound);
        }
        if path.len() > protocol::NAME_MAX {
            return Err(Status::BadName);
        }
        // A view (K108): what it does not show is not there, whatever is
        // asked - so a name's being there, or private, is not told
        // either (a CREATE too answers NotFound, not ReadOnly). The check
        // is on the whole path from the root, once `names` has taken out
        // "//", "." stays a bad name, and ".." cannot be sent (entry 115).
        // A symbolic link is never followed here: the client is told
        // (Link) and sends the target as a new name, checked in turn.
        if let Some(view) = &node.view {
            if !view.visible(&path) {
                return Err(Status::NotFound);
            }
            if !view.writable(&path) {
                return Ok((path, Access::ReadOnly));
            }
        }
        Ok((path, node.access))
    }

    /// NotPermitted if `op` would give what is in node `id`'s file and
    /// the file was opened to write only (`Node::reads`).
    fn may_read(&self, id: NodeId, op: u8) -> Result<(), Status> {
        match self.get(id) {
            Some(node) if !node.reads && gives_contents(op) => Err(Status::NotPermitted),
            _ => Ok(()),
        }
    }

    /// The view node `id` was opened through, if any (K108).
    pub fn view(&self, id: NodeId) -> Option<Arc<View>> {
        self.get(id).and_then(|node| node.view.clone())
    }

    /// Whether node `id`'s channel may be given the table of changes (the
    /// files protocol's CHANGES, j115-rest-1, `crate::changes`): the root
    /// itself, opened as a directory - a client's private root, a twin of
    /// it - and not through a user's view. The table tells of changes
    /// anywhere on the volume by paths from the root: a view may not even
    /// know that a name exists, and a client of a directory below sends
    /// paths from there.
    pub fn hands_changes(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|node| node.kind == Kind::Directory && node.path.is_empty() && node.view.is_none())
    }

    /// The client node `id`'s channel is (`Node::client`), if it is open.
    pub fn client(&self, id: NodeId) -> Option<u64> {
        self.get(id).map(|node| node.client)
    }

    /// The client a node opened on node `id`'s channel is: a new one if
    /// `id` is a root's, else `id`'s own.
    fn client_from(&mut self, id: NodeId) -> u64 {
        match self.get(id) {
            Some(node) if id != ROOT && id != ROOT_READ_ONLY => node.client,
            _ => self.new_client(),
        }
    }

    fn new_client(&mut self) -> u64 {
        let client = self.next_client;
        self.next_client += 1;
        client
    }

    /// The client that the service before this one numbered `old` is
    /// here (unix-named-2's second review): its nodes and ports, taken
    /// back from the hold, are one client's still - counted together
    /// against its share - and never taken for a client this service
    /// numbered itself. The roots' clients are the roots' here too.
    pub fn restored_client(&mut self, old: u64) -> u64 {
        if old == ROOT as u64 || old == ROOT_READ_ONLY as u64 {
            return old;
        }
        if let Some(&client) = self.restored_clients.get(&old) {
            return client;
        }
        let client = self.new_client() | (old & ROOT_POOL);
        self.restored_clients.insert(old, client);
        client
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
    /// `link_reply`, for a request served outside `serve` - SOCK_BIND's
    /// and SOCK_CONNECT's (unix-named-1, `crate::sockets`).
    pub fn link_answer(&self, store: &mut impl Store, id: NodeId, status: Status, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
        self.link_reply(store, id, status, message, reply)
    }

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
        self.may_read(id, request.op)?;
        let (path, mut access) = self.resolve(id, request.name)?;
        // A file's own channel, opened to read from one that may change
        // files: it may still stamp the file.
        if request.op == protocol::TOUCH && request.name.is_empty() && self.get(id).is_some_and(|node| node.kind == Kind::File && node.may_touch) {
            access = Access::ReadWrite;
        }
        // A user's view (K108) may not stop or stall the service for
        // everyone: those two are for the tests, on the root's channel.
        // Nor change the volume's indexes, which are everyone's: made or
        // removed through a path in a home, they would still be the whole
        // volume's - every user's queries broken, every write slowed
        // (escape-files-1, K248's view fuzzer, found them answered Ok).
        // Nor empty the block cache, which serves everyone (DROP_CACHE).
        if matches!(request.op, protocol::CRASH | protocol::STALL | protocol::DROP_CACHE | protocol::MKINDEX | protocol::RMINDEX) && self.get(id).is_some_and(|node| node.view.is_some()) {
            return Err(Status::NotPermitted);
        }
        // A wiped removal (k184-wipe-1) writes over the whole disk's free
        // space, as TRIM's wipe, which only the root channel may ask: not
        // a user's view's to ask.
        if request.op == protocol::REMOVE && request.number == protocol::REMOVE_WIPED && self.get(id).is_some_and(|node| node.view.is_some()) {
            return Err(Status::NotPermitted);
        }
        // Nor by a service that has not turned them on (`test_requests`:
        // the file service only), nor through any channel but the
        // service's own root: not a file's - what a program is given to
        // write a save or read an open (the file chooser) - nor a
        // directory's opened from it, which every user session has (its
        // `tmp`, a mount's channel); nor the root's of a store nothing
        // can change. One program would stop or hold a service every
        // program waits on, again and again (k275-chooser-1, the third
        // and final reviews, the last check). The tests send them on the
        // file service's root channel (survive, poisoned, the shell's
        // `fs stall`, fscheck); its read-only root's is answered ReadOnly
        // below, as it was.
        if matches!(request.op, protocol::CRASH | protocol::STALL) && (!self.test_requests || (id != ROOT && id != ROOT_READ_ONLY) || store.read_only()) {
            return Err(Status::NotPermitted);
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
        // Through a view (K108) both ends must be in the home: a second
        // name for a file the view may only read would be one it could
        // write (Linux's protected_hardlinks), and nothing leaves or
        // enters the home by a rename that the view could not make.
        let renamed_to = match request.op {
            protocol::RENAME | protocol::LINK => {
                let to = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
                let (to, to_access) = self.resolve(id, to)?;
                if to_access == Access::ReadOnly {
                    return Err(Status::ReadOnly);
                }
                Some(to)
            }
            _ => None,
        };
        let view = self.view(id);
        let answered = match (request.op, &view) {
            (protocol::LIST, Some(view)) => list_seen(store, &path, request.number, protocol::wants_ids(request.data), out, view),
            (protocol::QUERY, Some(view)) => {
                let text = core::str::from_utf8(request.data).map_err(|_| Status::BadQuery)?;
                let found = store.query(&path, text)?;
                crate::query_answer(found.iter().filter(|found| view.visible(&join(&path, found))), request.number, out)
            }
            (protocol::STAT, Some(view)) => self.dispatch(store, &path, access, &request, None, out).inspect(|_| hide_size(view, &path, out)),
            // Whose view the channel is (publishers-1): asked of the
            // channel itself, the home its view keeps - or that it has
            // none. A session's starters give a publisher's app `files`
            // only on an answer of a view.
            (protocol::ACCESS, _) if request.number == protocol::ACCESS_VIEW && request.name.is_empty() => {
                let length = self.dispatch(store, &path, access, &request, None, out)?;
                let home = view.as_ref().map_or("", |view| view.home.as_str());
                let end = length + 1 + home.len();
                if end > out.len() {
                    return Err(Status::TooBig);
                }
                out[length] = u8::from(view.is_some());
                out[length + 1..end].copy_from_slice(home.as_bytes());
                Ok(end)
            }
            _ => self.dispatch(store, &path, access, &request, renamed_to.as_deref(), out),
        };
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
            protocol::REMOVE if request.number == protocol::REMOVE_WIPED => self.remove_wiped(store, &path, out),
            protocol::REMOVE => self.remove(store, &path, request.number).map(|()| 0),
            protocol::RENAME => self.rename(store, &path, renamed_to.ok_or(Status::BadRequest)?).map(|()| 0),
            protocol::LINK => crate::link_node(store, &path, renamed_to.ok_or(Status::BadRequest)?).map(|()| 0),
            // A file's removal or replacement is the service's business
            // alone: the bytes of REMOVED itself are not for listing.
            protocol::LIST | protocol::QUERY if holds_removed(&path) => {
                let hidden = self.hidden_place(store, &path);
                crate::answer_request(store, access, &Request { name: &path, ..request }, out, hidden.map(|place| (REMOVED, place)))
            }
            // Needs the handle that comes with it: not a request for a
            // reply channel alone.
            protocol::OPEN => Err(Status::BadRequest),
            _ => crate::answer_request(store, access, &Request { name: &path, ..request }, out, None),
        }
    }

    /// Where REMOVED is among the names of the tree's root `root`, if it
    /// is there: how many come before it.
    fn hidden_place(&self, store: &mut impl Store, root: &str) -> Option<usize> {
        store.stat(&at_root(root, REMOVED)).ok()?;
        let mut place = 0;
        let mut found = false;
        let _ = store.list(root, 0, &mut |name, _, _| {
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
        if flags & open::VIEW != 0 {
            return self.open_view(store, id, request.name, flags, out);
        }
        let (path, mut access) = self.resolve(id, request.name)?;
        let writes = flags & open::WRITE != 0;
        // From a file written only: never a channel that reads (asked
        // with READ, or without WRITE - an open to read).
        if self.get(id).is_some_and(|node| !node.reads) && (flags & open::READ != 0 || !writes) {
            return Err(Status::NotPermitted);
        }
        // The home through its view (K108): not changed itself, but open
        // to change what is in it - each name then checked as it comes.
        if let Some(node) = self.get(id).filter(|node| node.view.as_ref().is_some_and(|view| view.home == path)) {
            access = node.access;
        }
        let access = if store.read_only() { Access::ReadOnly } else { access };
        if (writes || flags & open::CREATE != 0) && access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        if self.open_count() >= protocol::OPEN_MAX {
            return Err(Status::Busy);
        }
        let exclusive = flags & (open::CREATE | open::EXCLUSIVE) == open::CREATE | open::EXCLUSIVE;
        let view = self.view(id);
        // open::FIRST (fs-meta-1): a small file whole after its STAT - for
        // an open only to read (so a file's channel that reads), not
        // through a view.
        let first_wanted = flags & open::FIRST != 0 && !writes && view.is_none();
        // What is there, its STAT's answer and - with FIRST - a small
        // file's bytes, put after where the STAT goes: one look of the
        // store (fs-small-1: `stat`, then STAT's `stat_all`, then `read`
        // walked the path three times).
        let room = out.len().min(protocol::STAT_SIZE + open::FIRST_MAX as usize);
        let found = match first_wanted && room > protocol::STAT_SIZE {
            true => store.stat_first(&path, &mut out[protocol::STAT_SIZE..room]),
            false => store.stat_all(&path, false).map(|all| (all, None)),
        };
        let kind = match found.as_ref().map(|(all, _)| (all.kind, all.size)).map_err(|status| *status) {
            Ok(_) if exclusive => return Err(Status::Exists),
            // O_NOFOLLOW (k264-3): refused here, in the request that
            // would open it - a client that looked first and then opened
            // could be given a link put there in between.
            Ok((Kind::Symlink, _)) if flags & open::NOFOLLOW != 0 => return Err(Status::IsLink),
            // A symbolic link is followed by the client: the reply says
            // where it points (`link_reply`).
            Ok((Kind::Symlink, _)) => return Err(Status::Link),
            Ok((Kind::Directory, _)) if flags & open::DIRECTORY == 0 => return Err(Status::IsDirectory),
            Ok((Kind::Directory, _)) if flags & open::TRUNCATE != 0 => return Err(Status::IsDirectory),
            Ok((Kind::File | Kind::Socket, _)) if flags & open::DIRECTORY != 0 => return Err(Status::NotDirectory),
            // A socket's name is connected to, never opened (unix-named-1;
            // Linux's open says ENXIO).
            Ok((Kind::Socket, _)) => return Err(Status::NotSupported),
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
        // A file asked to write and not to read is written only. (A
        // directory is always read: what it gives is its names, which
        // every open of it is for.)
        let reads = !(kind == Kind::File && writes && flags & open::READ == 0);
        let client = self.client_from(id);
        let node = Node { path, kind, access, may_touch, reads, removed: false, gone: false, view, client };
        // The STAT of what was opened: what was found, if the open changed
        // nothing; else asked again, after the change. (STAT's own check
        // of a name too long comes after the store's look, as when STAT
        // was asked each time.)
        let mut length = match (&found, self.last_opened) {
            (Ok((all, _)), Opened::Unchanged) if !names(&node.path).any(|name| name.len() > protocol::COMPONENT_MAX) => crate::put_stat(out, all),
            _ => crate::answer_request(store, access, &Request { op: protocol::STAT, name: &node.path, number: 0, data: &[] }, out, None)?,
        };
        if let Some(view) = &node.view {
            hide_size(view, &node.path, out);
        }
        // open::FIRST (fs-meta-1): a small file whole after its STAT, read
        // in the same look - so of the file the STAT describes. Only the
        // whole file: a short read carries nothing (`stat_first`).
        if let (true, Ok((all, Some(size))), Opened::Unchanged) = (first_wanted, &found, self.last_opened) {
            if kind == Kind::File && node.reads && length == protocol::STAT_SIZE && *size as u64 == all.size && all.size <= open::FIRST_MAX {
                length += *size;
            }
        }
        Ok((length, self.insert(node)))
    }

    /// An OPEN with `open::VIEW` (K108, users-1): the root, seen as the
    /// user whose home `name` is would see it - a new channel to give
    /// their session in place of the root's. Only on the root's own
    /// channel for changing files: a view is never opened from a view,
    /// or from a channel that only reads, so rights only narrow. The
    /// channel changes files if `open::WRITE` is asked (a session's
    /// "files"), and only reads if not ("files.look").
    fn open_view(&mut self, store: &mut impl Store, id: NodeId, name: &str, flags: u64, out: &mut [u8]) -> Result<(usize, NodeId), Status> {
        if id != ROOT || flags & !(open::VIEW | open::DIRECTORY | open::READ | open::WRITE) != 0 || flags & open::DIRECTORY == 0 {
            return Err(Status::BadRequest);
        }
        let view = View::open(store, name)?;
        if store.stat(&view.home)?.0 != Kind::Directory {
            return Err(Status::NotDirectory);
        }
        if self.open_count() >= protocol::OPEN_MAX {
            return Err(Status::Busy);
        }
        let access = if flags & open::WRITE != 0 && !store.read_only() { Access::ReadWrite } else { Access::ReadOnly };
        let length = crate::answer_request(store, Access::ReadOnly, &Request { op: protocol::STAT, name: "", number: 0, data: &[] }, out, None)?;
        hide_size(&view, "", out);
        let client = self.new_client();
        let node = Node { path: String::new(), kind: Kind::Directory, access, may_touch: false, reads: true, removed: false, gone: false, view: Some(view), client };
        Ok((length, self.insert(node)))
    }

    /// An OPEN with open::TWIN (j115-13) - its HERE already taken off -
    /// on directory `id`'s channel: a second node the same as `id` in
    /// everything (path, access, view), so that a name sent on the new
    /// channel means what it means on this one, and is allowed or
    /// refused the same. As `open` replies. Counted as any open node, and
    /// refused Busy past three quarters of OPEN_MAX: the client then goes
    /// on with `id`'s channel. A twin for sockets (open::SOCKETS) is
    /// refused only at OPEN_MAX.
    pub fn twin(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<NodeId>) {
        self.last_opened = Opened::Unchanged;
        match self.twinned(store, id, message, &mut reply[1..]) {
            Ok((length, node)) => {
                reply[0] = Status::Ok as u8;
                (1 + length, Some(node))
            }
            Err(status) => {
                reply[0] = status as u8;
                (1, None)
            }
        }
    }

    fn twinned(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], out: &mut [u8]) -> Result<(usize, NodeId), Status> {
        let request = Request::decode(message).filter(|request| request.op == protocol::OPEN).ok_or(Status::BadRequest)?;
        if request.number & !open::SOCKETS != open::TWIN || !request.name.is_empty() {
            return Err(Status::BadRequest);
        }
        let for_sockets = request.number & open::SOCKETS != 0;
        let node = self.get(id).ok_or(Status::BadRequest)?;
        if node.gone {
            return Err(Status::NotFound);
        }
        if node.kind != Kind::Directory {
            return Err(Status::NotDirectory);
        }
        // A private root only saves time: refused while a quarter of the
        // table is all that is left, so that clients' twins never take
        // the room their real opens need - the client goes on without
        // (Busy). A twin for sockets (open::SOCKETS) is needed - its
        // requests go nowhere else - so it may take that last quarter, as
        // an open may.
        let most = if for_sockets { protocol::OPEN_MAX } else { protocol::OPEN_MAX / 4 * 3 };
        if self.open_count() >= most {
            return Err(Status::Busy);
        }
        let node = Node { path: node.path.clone(), kind: Kind::Directory, access: node.access, may_touch: node.may_touch, reads: true, removed: false, gone: false, view: node.view.clone(), client: node.client };
        // A twin of a root's channel is a program's private root: a
        // client of its own, as any node opened there.
        let node = if id == ROOT || id == ROOT_READ_ONLY { Node { client: self.new_client() | ROOT_POOL, ..node } } else { node };
        let length = crate::answer_request(store, Access::ReadOnly, &Request { op: protocol::STAT, name: &node.path, number: 0, data: &[] }, out, None)?;
        if let Some(view) = &node.view {
            hide_size(view, &node.path, out);
        }
        Ok((length, self.insert(node)))
    }

    /// A new node in the first free slot: its number.
    fn insert(&mut self, node: Node) -> NodeId {
        match self.slots.iter().skip(2).position(Option::is_none) {
            Some(free) => {
                self.slots[free + 2] = Some(node);
                free + 2
            }
            None => {
                self.slots.push(Some(node));
                self.slots.len() - 1
            }
        }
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
        // The length, and the flags after it if there are any.
        let word = |at: usize| request.data.get(at..at + 8).map(|bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")));
        let (length, flags) = match request.data.len() {
            8 => (word(0), Some(0)),
            16 => (word(0), word(8)),
            _ => (None, None),
        };
        let (Some(length), Some(flags)) = (length, flags) else {
            return Err(Status::BadRequest);
        };
        let known = protocol::MAP_PROGRAM | protocol::MAP_PAGED | protocol::MAP_SHARE | protocol::MAP_SHARE_WRITE | protocol::MAP_SHARE_READS;
        if offset % protocol::MAP_ALIGN != 0 || length == 0 || flags & !known != 0 {
            return Err(Status::BadRequest);
        }
        // Shared (j79-shared-1): alone, or with MAP_SHARE_WRITE.
        let share = flags & protocol::MAP_SHARE != 0;
        let write = flags & protocol::MAP_SHARE_WRITE != 0;
        // To read from (fs-pages-2): with MAP_SHARE alone.
        let reads = flags & protocol::MAP_SHARE_READS != 0;
        if (write && !share) || (reads && (!share || write)) || (share && flags & (protocol::MAP_PROGRAM | protocol::MAP_PAGED) != 0) {
            return Err(Status::BadRequest);
        }
        let paged = flags & protocol::MAP_PAGED != 0;
        if length > if paged || share { protocol::PAGED_MAX } else { protocol::MAP_MAX } {
            return Err(Status::TooBig);
        }
        // Mapped to read or to write, the pages hold what is in the file.
        self.may_read(id, request.op)?;
        let (path, access) = self.resolve(id, request.name)?;
        if write && access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let size = match store.stat(&path)? {
            (Kind::File, size) => size,
            (Kind::Directory, _) => return Err(Status::IsDirectory),
            // Followed by the client, as for OPEN (`link_reply`).
            (Kind::Symlink, _) => return Err(Status::Link),
            // A socket's name holds no bytes (unix-named-1).
            (Kind::Socket, _) => return Err(Status::NotSupported),
        };
        let stamp = store.stamp(&path)?;
        let links = store.metadata(&path)?.links;
        let cache = crate::mapcache::cacheable(&path, links);
        let file_bytes = size.saturating_sub(offset).min(length);
        Ok(MapTarget { key: crate::mapcache::Key { path, stamp, size, offset, length }, file_bytes, cache, program: flags & protocol::MAP_PROGRAM != 0, paged, share, write, reads })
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
                if let Some(view) = self.view(id) {
                    hide_size(&view, &path, &mut reply[1..]);
                }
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
                    Kind::File | Kind::Socket => return Err(Status::NotDirectory),
                    Kind::Directory => {}
                }
                let text = core::str::from_utf8(request.data).map_err(|_| Status::BadQuery)?;
                // Flags (live-links-1): a bit no service knows is refused,
                // so a later one is never taken for nothing asked.
                if request.number & !protocol::LIVE_MOVES != 0 {
                    return Err(Status::BadRequest);
                }
                let live = crate::live::Live::new(store, &path, text, self.view(id))?;
                Ok(crate::live::Live { moves: request.number & protocol::LIVE_MOVES != 0, ..live })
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
        let mut bytes = Vec::with_capacity(12 + node.path.len());
        // The fourth byte: 1 if removed, and VIEWED if it has a view - so a
        // view's record cut before its home is refused, not taken for a
        // node of the root (TheJat-WSL, mail 164) - and CLIENT: its client
        // (u64 LE) follows (unix-named-2's second review). And WRITTEN_ONLY
        // for a file opened to write only (k275-chooser-1): kept without
        // it, the node would come back readable.
        let flags = u8::from(node.removed) | if node.view.is_some() { VIEWED } else { 0 } | CLIENT | if node.reads { 0 } else { WRITTEN_ONLY };
        bytes.extend_from_slice(&[node.kind as u8, u8::from(node.access == Access::ReadOnly), u8::from(node.may_touch), flags]);
        bytes.extend_from_slice(&node.client.to_le_bytes());
        bytes.extend_from_slice(node.path.as_bytes());
        // A view's home after a 0 byte, which no path holds (K108): a
        // node kept without it would come back seeing everything.
        if let Some(view) = &node.view {
            bytes.push(0);
            bytes.extend_from_slice(view.describe().as_bytes());
        }
        Some(bytes)
    }

    /// A node `describe` said, open again (K146): its new number - or
    /// None if what it named is not there any more (a directory removed,
    /// a file removed and closed), which the client is then told by its
    /// channel closing. With a disk that cannot say (`LostStore`), it is
    /// kept as described: the file may well be there when the disk is.
    pub fn restore(&mut self, store: &mut impl Store, bytes: &[u8]) -> Option<NodeId> {
        let (&[kind, read_only, may_touch, flags], rest) = (bytes.first_chunk::<4>()?, bytes.get(4..)?);
        if flags & !(1 | VIEWED | CLIENT | WRITTEN_ONLY) != 0 || (flags & WRITTEN_ONLY != 0 && Kind::from_u8(kind) != Kind::File) {
            return None;
        }
        // Its client, as the service before numbered it - none in a
        // record from before they were kept.
        let (old_client, rest) = match flags & CLIENT {
            0 => (None, rest),
            _ => (Some(u64::from_le_bytes(*rest.first_chunk::<8>()?)), rest.get(8..)?),
        };
        let removed = flags & 1;
        let (path, home) = match (rest.iter().position(|&b| b == 0), flags & VIEWED != 0) {
            (Some(at), true) => (&rest[..at], Some(core::str::from_utf8(&rest[at + 1..]).ok()?)),
            (None, false) => (rest, None),
            _ => return None,
        };
        let path = String::from(core::str::from_utf8(path).ok()?);
        let kind = Kind::from_u8(kind);
        match store.stat(&path) {
            Ok((found, _)) if found == kind => {}
            Err(Status::DiskError) => {}
            _ => return None,
        }
        let access = if read_only == 1 { Access::ReadOnly } else { Access::ReadWrite };
        let view = match home {
            Some(home) => Some(View::restore(store, home)?),
            None => None,
        };
        // Its client's still (`restored_client`). From a record that
        // kept none: a view's nodes, by their home, one client - a
        // session's - and any other a client of its own.
        let client = match (old_client, &view) {
            (Some(old), _) => self.restored_client(old),
            (None, Some(view)) => match self.restored_homes.get(view.describe()) {
                Some(&client) => client,
                None => {
                    let client = self.new_client();
                    self.restored_homes.insert(String::from(view.describe()), client);
                    client
                }
            },
            (None, None) => self.new_client(),
        };
        let node = Node { path, kind, access, may_touch: may_touch == 1, reads: flags & WRITTEN_ONLY == 0, removed: removed == 1, gone: false, view, client };
        Some(self.insert(node))
    }

    pub fn close(&mut self, store: &mut impl Store, id: NodeId) {
        if id == ROOT || id == ROOT_READ_ONLY {
            return;
        }
        let Some(node) = self.slots.get_mut(id).and_then(Option::take) else { return };
        if node.removed && !node.gone && !self.slots.iter().flatten().any(|other| other.path == node.path) {
            let _ = store.remove(&node.path);
            // Empty now? Then it goes too (a directory with files in it
            // is refused, and stays).
            let _ = store.remove(&removed_dir(&node.path));
        }
    }

    /// A READ_INTO on node `id`'s channel: as `crate::serve_into`.
    pub fn serve_into(&self, store: &mut impl Store, id: NodeId, message: &[u8], into: &mut (impl crate::IntoMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
        let request = Request::decode(message).filter(|request| matches!(request.op, protocol::READ_INTO | protocol::READ_INTO_AT))?;
        Some(match self.may_read(id, request.op).and_then(|()| self.resolve(id, request.name)) {
            Ok((path, _)) => crate::serve_into_request(store, &Request { name: &path, ..request }, into, reply),
            Err(status) => {
                reply[0] = status as u8;
                1
            }
        })
    }

    /// A WRITE_FROM on node `id`'s channel: as `crate::serve_from`.
    pub fn serve_from(&mut self, store: &mut impl Store, id: NodeId, message: &[u8], from: &mut (impl crate::FromMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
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
            .and_then(|request| self.may_read(id, request.op).map(|()| request))
            .and_then(|request| self.resolve(id, request.name).map(|(path, access)| (request, path, access)));
        match resolved {
            Ok((request, path, access)) => {
                let existed = self.watching && store.streams() && store.stat(&path).is_ok();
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
        // Its own tree's REMOVED: a clone's file waits in the clone's.
        let dir = removed_dir(path);
        match store.make_directory(&dir) {
            Ok(()) | Err(Status::Exists) => {}
            Err(status) => return Err(status),
        }
        let aside = format!("{dir}/{}", self.next_removed);
        self.next_removed += 1;
        if let Err(status) = store.rename(path, &aside) {
            let _ = store.remove(&dir); // made for nothing, if empty
            return Err(status);
        }
        for (id, slot) in self.slots.iter_mut().enumerate() {
            let Some(node) = slot else { continue };
            if node.kind == Kind::File && !node.removed && node.path == path {
                node.path = aside.clone();
                node.removed = true;
                Self::note_moved(&mut self.moved, id);
            }
        }
        Ok(())
    }

    /// REMOVE `path`: a file nobody has open, or an empty directory, at
    /// once; a file that is open, once its last node closes. `number`,
    /// the request's: unlink's and rmdir's checks first
    /// (`crate::remove_checked`), before an open file is set aside.
    fn remove(&mut self, store: &mut impl Store, path: &str, number: u64) -> Result<(), Status> {
        let kind = match crate::remove_checked(store, path, number)? {
            Some(kind) => kind,
            None => store.stat(path)?.0,
        };
        if kind == Kind::File && self.file_open(path) {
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

    /// REMOVE with REMOVE_WIPED `path` (k184-wipe-1): a file nobody has
    /// open - an open one's reader keeps its bytes, which no wipe then
    /// reaches (Busy) - removed and its bytes wiped (`Store::remove_wiped`).
    /// The answer: WIPED, then what was done.
    fn remove_wiped(&mut self, store: &mut impl Store, path: &str, out: &mut [u8]) -> Result<usize, Status> {
        if store.stat(path)?.0 == Kind::File && self.file_open(path) {
            return Err(Status::Busy);
        }
        let length = crate::remove_wiped(store, path, out)?;
        self.forget(path);
        Ok(length)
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
        for (id, slot) in self.slots.iter_mut().enumerate() {
            let Some(node) = slot else { continue };
            if node.removed || node.gone {
                continue;
            }
            if node.path == from {
                node.path = String::from(to);
                Self::note_moved(&mut self.moved, id);
            } else if let Some(rest) = node.path.strip_prefix(&inside) {
                node.path = format!("{to}/{rest}");
                Self::note_moved(&mut self.moved, id);
            }
        }
        Ok(())
    }

    /// Undoes `set_aside` of the file that was at `path`: the rename it
    /// was for failed.
    fn put_back(&mut self, store: &mut impl Store, path: &str) {
        let dir = removed_dir(path);
        let aside = format!("{dir}/{}", self.next_removed - 1);
        if store.rename(&aside, path).is_ok() {
            for (id, slot) in self.slots.iter_mut().enumerate() {
                let Some(node) = slot else { continue };
                if node.removed && node.path == aside {
                    node.path = String::from(path);
                    node.removed = false;
                    Self::note_moved(&mut self.moved, id);
                }
            }
            let _ = store.remove(&dir);
        }
    }
}

/// `name` in the directory `dir` (paths from the root, "" the root).
fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { String::from(name) } else { format!("{dir}/{name}") }
}

/// LIST through a view (K108): only the names it shows, counted from
/// `from` among those - so a client that pages on sees each once.
fn list_seen(store: &mut impl Store, dir: &str, from: u64, ids: bool, out: &mut [u8], view: &View) -> Result<usize, Status> {
    let from = usize::try_from(from).unwrap_or(usize::MAX);
    let mut seen = 0;
    let mut listing = protocol::Listing::new(out, ids);
    store.list_identified(dir, 0, &mut |name, kind, size, file| {
        if !view.visible(&join(dir, name)) {
            return true;
        }
        seen += 1;
        if seen <= from {
            return true;
        }
        let size = if kind == Kind::Directory && !view.mine(&join(dir, name)) { 0 } else { size };
        listing.add(name, kind, size, file)
    })?;
    Ok(listing.length())
}

/// Whether request `op` gives what is in a file - its bytes, or its
/// attributes - and so is refused on a file's channel opened to write
/// only (`Node::reads`). MAP is here whether it is asked for reading or
/// writing: the pages hold the file's bytes either way. The attributes
/// (ATTRS, ATTR_READ) are user data on TaajFS (J111's tags, ratings),
/// and a kept save's file is given the replaced file's before the
/// rename (`save::put_in_place`): the channel is the whole permission
/// here, as Linux's inode MAY_READ check is there. LIST, QUERY and
/// READLINK no file answers at all (NotDirectory, not a link): here so
/// that none ever could. (`no_request_on_a_write_only_channel_gives_what_
/// the_file_holds` sends every request byte there is.)
///
/// ATTR_REMOVE too, though a change: its Ok or NoAttribute would tell
/// whether the file has an attribute of a name, one guess at a time
/// (the third review). Linux lets O_WRONLY remove one; here fremovexattr
/// on such a descriptor is EPERM.
///
/// Answered still: what says *of* the file - STAT, ACCESS, WATCH, LOCK's
/// GET - as fstat does on a descriptor opened O_WRONLY. Writing an
/// attribute (ATTR_WRITE) is a change, allowed; libc's fsetxattr, which
/// asks an attribute's type first to keep it, writes as given when that
/// is refused (`xattr.rs`'s `set`). ATTR_WRITE's TooBig still depends on
/// the attributes the file has (the journal's Not done).
fn gives_contents(op: u8) -> bool {
    matches!(
        op,
        protocol::READ
            | protocol::READ_INTO
            | protocol::READ_INTO_AT
            | protocol::MAP
            | protocol::STREAM_IN
            | protocol::ATTRS
            | protocol::ATTR_READ
            | protocol::ATTR_REMOVE
            | protocol::LIST
            | protocol::QUERY
            | protocol::READLINK
    )
}

/// A node's record (`describe`) has a view: a bit of its fourth byte.
const VIEWED: u8 = 2;
/// A node's record (`describe`) has its client, eight bytes after the
/// first four (unix-named-2's second review): a bit of its fourth byte.
/// A record without - from a service before - is still read.
const CLIENT: u8 = 4;
/// The same byte's bit for a file opened to write only (`Node::reads`,
/// k275-chooser-1). 8, not the 4 k275-chooser-1 gave it: unix-named-2's
/// CLIENT took 4 (stack-night-2 merged both).
const WRITTEN_ONLY: u8 = 8;

/// STAT's payload in `out`, of `path`, as `view` may see it: a directory
/// outside the home says no size, for `home`'s would tell how many users
/// there are (TheJat-WSL, mail 164).
fn hide_size(view: &View, path: &str, out: &mut [u8]) {
    if out.get(8) == Some(&(Kind::Directory as u8)) && !view.mine(path) {
        out[..8].fill(0);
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

    /// fs-meta-1: OPEN with open::FIRST carries a small plain file whole
    /// after its STAT, opened only to read - and nothing more for a file
    /// too big, an empty one, one opened to write, a directory.
    #[test]
    fn first_carries_a_small_file_whole() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        let small: Vec<u8> = (0..100u8).collect();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE, "small", 0, &small).0, Status::Ok);
        let page = vec![7u8; open::FIRST_MAX as usize];
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE, "page", 0, &page).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE, "big", 0, &vec![1u8; open::FIRST_MAX as usize + 1]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE, "empty", 0, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "dir", 0, &[]).0, Status::Ok);
        let mut open = |name: &str, flags: u64| {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request::new(protocol::OPEN, name, flags).encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let (n, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
            assert!(node.is_some(), "{name} opened");
            reply[1..n].to_vec()
        };
        let answer = open("small", open::READ | open::FIRST);
        assert_eq!((answer.len(), &answer[protocol::STAT_SIZE..]), (protocol::STAT_SIZE + 100, &small[..]));
        assert_eq!(protocol::stat(&answer), Some((Kind::File, 100)), "the STAT first, as without");
        assert_eq!(&open("page", open::FIRST)[protocol::STAT_SIZE..], &page[..], "FIRST_MAX bytes: carried; no READ is a read");
        assert_eq!(open("big", open::READ | open::FIRST).len(), protocol::STAT_SIZE, "too big");
        assert_eq!(open("empty", open::READ | open::FIRST).len(), protocol::STAT_SIZE, "empty");
        assert_eq!(open("small", open::READ | open::WRITE | open::FIRST).len(), protocol::STAT_SIZE, "opened to write");
        assert_eq!(open("dir", open::DIRECTORY | open::FIRST).len(), protocol::STAT_SIZE, "a directory");
        assert_eq!(open("small", open::READ).len(), protocol::STAT_SIZE, "not asked");
    }

    /// speed-read-1: only a file or a directory opened only to read ends
    /// quietly; and a lock, a mapping or a ring asked makes any node loud.
    #[test]
    fn only_what_is_opened_to_read_ends_quietly() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::WRITE, "file", 0, b"x").0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "dir", 0, &[]).0, Status::Ok);
        let mut open = |name: &str, flags: u64| {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request::new(protocol::OPEN, name, flags).encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let (_, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
            nodes.get(node.expect("opened")).expect("open").ends_quietly()
        };
        assert!(open("file", open::READ));
        assert!(open("file", open::READ | open::FIRST | open::NOFOLLOW));
        assert!(open("dir", open::DIRECTORY));
        assert!(!open("file", open::WRITE), "written through");
        assert!(!open("file", open::READ | open::WRITE));
        assert!(!open("file", open::READ | open::TRUNCATE | open::WRITE));
        assert!(!open("dir", open::DIRECTORY | open::WRITE), "a directory open to change");
        assert!(!nodes.get(ROOT).unwrap().ends_quietly(), "the root, open to change");
        let asked = |op: u8| {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request::new(op, "", 0).encode(&mut message).unwrap();
            asks_loud(&message[..length])
        };
        for op in [protocol::FLOCK, protocol::LOCK, protocol::MAP, protocol::RING, protocol::SHM_OPEN, protocol::SHM_SIZE, protocol::SHM_UNLINK] {
            assert!(asked(op), "{op}");
        }
        for op in [protocol::READ, protocol::STAT, protocol::LIST, protocol::WRITE, protocol::TOUCH] {
            assert!(!asked(op), "{op}");
        }
        assert!(!asks_loud(&[]));
    }

    /// fs-small-1: an OPEN's STAT, found in the open's one look, is
    /// what a STAT asked after it answers - for an open that changed
    /// nothing and for one that made or emptied its file - on the disk
    /// and in memory; and FIRST's bytes are the file's.
    #[test]
    fn an_opens_stat_is_what_a_stat_after_it_says() {
        fn check(store: &mut impl Store) {
            let mut nodes = Nodes::new(store);
            assert_eq!(ask(&mut nodes, store, ROOT, protocol::WRITE, "f", 0, b"some bytes").0, Status::Ok);
            assert_eq!(ask(&mut nodes, store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
            assert_eq!(ask(&mut nodes, store, ROOT, protocol::WRITE, "d/g", 0, &[3u8; 5000]).0, Status::Ok);
            for (name, flags) in [
                ("f", open::READ),
                ("f", open::READ | open::FIRST),
                ("f", open::WRITE),
                ("f", open::WRITE | open::CREATE),
                ("d", open::DIRECTORY),
                ("d/g", open::READ | open::FIRST),
                ("new", open::WRITE | open::CREATE),
                ("f", open::WRITE | open::TRUNCATE),
                ("new2", open::READ | open::CREATE | open::FIRST),
            ] {
                let mut message = [0u8; MESSAGE_MAX];
                let length = Request::new(protocol::OPEN, name, flags).encode(&mut message).unwrap();
                let mut reply = [0u8; MESSAGE_MAX];
                let (n, node) = nodes.open(store, ROOT, &message[..length], &mut reply);
                assert!(node.is_some(), "{name} {flags}");
                let (status, stat) = ask(&mut nodes, store, ROOT, protocol::STAT, name, 0, &[]);
                assert_eq!(status, Status::Ok);
                assert_eq!(&reply[1..1 + protocol::STAT_SIZE], &stat[..], "{name} {flags}: its STAT");
                let carried = &reply[1 + protocol::STAT_SIZE..n];
                if !carried.is_empty() {
                    let mut bytes = vec![0u8; carried.len()];
                    assert_eq!(store.read(name, 0, &mut bytes), Ok(carried.len()));
                    assert_eq!(carried, &bytes[..], "{name}: its bytes");
                    assert_eq!(protocol::number(&stat), Some(carried.len() as u64), "{name}: whole");
                }
            }
        }
        check(&mut disk());
        check(&mut crate::ram::RamStore::new());
    }

    /// A RamStore that counts its reads (`.1`), giving at most `.2`
    /// bytes a read (all it is asked for when that is 0).
    struct Counting(RamStore, usize, usize);
    impl Store for Counting {
        fn read(&mut self, n: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.1 += 1;
            let most = if self.2 == 0 { out.len() } else { out.len().min(self.2) };
            self.0.read(n, o, &mut out[..most])
        }
        fn list(&mut self, n: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> { self.0.list(n, from, each) }
        fn stat(&mut self, n: &str) -> Result<(Kind, u64), Status> { self.0.stat(n) }
        fn write(&mut self, n: &str, o: u64, d: &[u8]) -> Result<u64, Status> { self.0.write(n, o, d) }
        fn truncate(&mut self, n: &str, l: u64) -> Result<(), Status> { self.0.truncate(n, l) }
        fn remove(&mut self, n: &str) -> Result<(), Status> { self.0.remove(n) }
        fn rename(&mut self, f: &str, t: &str) -> Result<(), Status> { self.0.rename(f, t) }
        fn make_directory(&mut self, n: &str) -> Result<(), Status> { self.0.make_directory(n) }
        fn stamp(&mut self, n: &str) -> Result<u64, Status> { self.0.stamp(n) }
        fn touch(&mut self, n: &str) -> Result<(), Status> { self.0.touch(n) }
    }

    /// fs-small-1: unlink's and rmdir's checks in the service's own
    /// REMOVE (a review found them only in `answer_request`, which the
    /// service does not use for REMOVE): nothing of the wrong kind
    /// removed - an open file not set aside by rmdir - on the disk and in
    /// memory.
    #[test]
    fn the_services_remove_checks_the_kind_asked() {
        fn check(store: &mut impl Store) {
            let mut nodes = Nodes::new(store);
            let (nodes, file, directory) = (&mut nodes, protocol::REMOVE_FILE, protocol::REMOVE_DIRECTORY);
            assert_eq!(write(nodes, store, ROOT, "f", b"x"), Status::Ok);
            assert_eq!(ask(nodes, store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "d", file, &[]).0, Status::IsDirectory);
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "f", directory, &[]).0, Status::NotDirectory);
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "f", file | directory, &[]).0, Status::BadRequest);
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "none", file, &[]).0, Status::NotFound);
            let open = open_node(nodes, store, ROOT, "f", open::READ).unwrap();
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "f", directory, &[]).0, Status::NotDirectory);
            assert_eq!(store.stat("f").map(|(kind, _)| kind), Ok(Kind::File), "an open file not set aside by rmdir");
            assert_eq!(store.stat("d").map(|(kind, _)| kind), Ok(Kind::Directory), "still there");
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "f", file, &[]).0, Status::Ok, "unlink of an open file");
            assert_eq!(store.stat("f"), Err(Status::NotFound));
            nodes.close(store, open);
            assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "d", directory, &[]).0, Status::Ok);
            assert_eq!(store.stat("d"), Err(Status::NotFound));
        }
        check(&mut disk());
        check(&mut RamStore::new());
    }

    /// REMOVE_KIND as the service gets it (`take_kind` on receiving):
    /// a REMOVE to every check of a change - a view's system is not its
    /// to change. And one that reached `Nodes` untaken would be refused,
    /// never a plain removal.
    #[test]
    fn a_remove_kind_is_a_remove_to_a_view_and_refused_untaken() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        let kinded = |nodes: &mut Nodes, store: &mut DiskStore<MemDevice>, id: NodeId, name: &str, take: bool| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op: protocol::REMOVE_KIND, name, number: protocol::REMOVE_FILE, data: &[] }.encode(&mut message).unwrap();
            if take {
                protocol::take_kind(&mut message[..n]);
            }
            let mut reply = [0u8; MESSAGE_MAX];
            nodes.serve(store, id, &message[..n], &mut reply);
            Status::from_u8(reply[0])
        };
        assert_eq!(kinded(nodes, store, ann, "etc/hosts", true), Status::ReadOnly, "the system, through a view");
        assert_eq!(kinded(nodes, store, ann, "home/bob/notes", true), Status::NotFound, "another's home: not there");
        assert_eq!(kinded(nodes, store, ann, "home/ann", true), Status::ReadOnly, "the home itself, as a REMOVE");
        assert_eq!(kinded(nodes, store, ROOT, "etc/hosts", false), Status::BadRequest, "untaken: refused");
        assert_ne!(kinded(nodes, store, ann, "home/ann/mine", false), Status::Ok, "untaken through a view: refused");
        assert_eq!(kinded(nodes, store, ROOT_READ_ONLY, "etc/hosts", true), Status::ReadOnly, "the root only to read");
        assert_eq!(store.stat("etc/hosts").map(|(kind, _)| kind), Ok(Kind::File));
        assert_eq!(kinded(nodes, store, ann, "home/ann/mine", true), Status::Ok);
        assert_eq!(store.stat("home/ann/mine"), Err(Status::NotFound));
    }

    /// fs-small-1: an open reads the file's bytes only when FIRST asks
    /// for them; and `stat_first`'s two-look way carries none from a
    /// read that came back short - nor does the open.
    #[test]
    fn an_open_reads_only_for_first_and_carries_only_a_whole_read() {
        let mut store = Counting(RamStore::new(), 0, 0);
        store.write("f", 0, b"some bytes").unwrap();
        let mut nodes = Nodes::new(&mut store);
        let mut open = |store: &mut Counting, flags: u64| {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request::new(protocol::OPEN, "f", flags).encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let (n, node) = nodes.open(store, ROOT, &message[..length], &mut reply);
            assert!(node.is_some());
            n - 1
        };
        store.1 = 0;
        assert_eq!(open(&mut store, open::READ), protocol::STAT_SIZE);
        assert_eq!(store.1, 0, "no FIRST: nothing read");
        assert_eq!(open(&mut store, open::READ | open::FIRST), protocol::STAT_SIZE + 10);
        assert_eq!(store.1, 1, "FIRST: one read");
        // Reads of at most 3 bytes: the first comes back short.
        store.2 = 3;
        let mut out = [0u8; 100];
        let (all, first) = crate::stat_then_read(&mut store, "f", &mut out).unwrap();
        assert_eq!((all.kind, all.size, first), (Kind::File, 10, None), "a short read carries nothing");
        assert_eq!(open(&mut store, open::READ | open::FIRST), protocol::STAT_SIZE, "nor the open");
        store.2 = 0;
        assert_eq!(crate::stat_then_read(&mut store, "f", &mut out).unwrap().1, Some(10));
        assert_eq!(&out[..10], b"some bytes");
    }

    /// FIRST through a view carries no bytes (fs-meta-1's rule, kept by
    /// fs-small-1's one look); a path with a name too long is refused
    /// as STAT refuses it, though the store found it.
    #[test]
    fn first_carries_nothing_through_a_view_and_a_name_too_long_is_refused() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", false);
        fn opened(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, name: &str) -> Result<usize, Status> {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request::new(protocol::OPEN, name, open::READ | open::FIRST).encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let (n, node) = nodes.open(store, id, &message[..length], &mut reply);
            node.map(|_| n - 1).ok_or(Status::from_u8(reply[0]))
        }
        assert_eq!(opened(nodes, store, ROOT, "home/ann/mine"), Ok(protocol::STAT_SIZE + 5), "the root's open: the bytes");
        assert_eq!(opened(nodes, store, ann, "home/ann/mine"), Ok(protocol::STAT_SIZE), "the view's: none");
        // (No store here takes such a name: one that finds any name too
        // long as the file "long".)
        struct Lenient(RamStore);
        fn short(n: &str) -> &str {
            if names(n).any(|name| name.len() > protocol::COMPONENT_MAX) { "long" } else { n }
        }
        impl Store for Lenient {
            fn read(&mut self, n: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> { self.0.read(short(n), o, out) }
            fn list(&mut self, n: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> { self.0.list(short(n), from, each) }
            fn stat(&mut self, n: &str) -> Result<(Kind, u64), Status> { self.0.stat(short(n)) }
            fn write(&mut self, n: &str, o: u64, d: &[u8]) -> Result<u64, Status> { self.0.write(short(n), o, d) }
            fn truncate(&mut self, n: &str, l: u64) -> Result<(), Status> { self.0.truncate(short(n), l) }
            fn remove(&mut self, n: &str) -> Result<(), Status> { self.0.remove(short(n)) }
            fn rename(&mut self, f: &str, t: &str) -> Result<(), Status> { self.0.rename(short(f), short(t)) }
            fn make_directory(&mut self, n: &str) -> Result<(), Status> { self.0.make_directory(short(n)) }
            fn stamp(&mut self, n: &str) -> Result<u64, Status> { self.0.stamp(short(n)) }
            fn touch(&mut self, n: &str) -> Result<(), Status> { self.0.touch(short(n)) }
        }
        let mut lenient = Lenient(RamStore::new());
        lenient.write("long", 0, b"x").unwrap();
        let mut nodes = Nodes::new(&mut lenient);
        assert_eq!(opened(&mut nodes, &mut lenient, ROOT, "long"), Ok(protocol::STAT_SIZE + 1));
        let long = "n".repeat(protocol::COMPONENT_MAX + 1);
        assert_eq!(opened(&mut nodes, &mut lenient, ROOT, &long), Err(Status::NameTooLong));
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
        let made = open_node(nodes, store, ROOT, "made", open::READ | open::CREATE | open::WRITE).unwrap();
        assert_eq!(read(nodes, store, made, ""), Ok(vec![]));
        let emptied = open_node(nodes, store, ROOT, "e/b", open::READ | open::WRITE | open::TRUNCATE).unwrap();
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
        // The flags after the length (k212-images-2): MAP_PROGRAM, or
        // none; any other bit, or a length of another size, refused.
        fn flagged(nodes: &Nodes, store: &mut impl Store, flags: &[u8]) -> Result<bool, u8> {
            let mut data = [0u8; 24];
            data[..8].copy_from_slice(&4096u64.to_le_bytes());
            data[8..8 + flags.len()].copy_from_slice(flags);
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op: protocol::MAP, name: "d/a", number: 0, data: &data[..8 + flags.len()] }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            nodes.map_target(store, ROOT, &message[..n], &mut reply).map(|target| target.program).map_err(|_| reply[0])
        }
        let bad = Err(Status::BadRequest as u8);
        assert_eq!(flagged(&nodes, &mut store, &protocol::MAP_PROGRAM.to_le_bytes()), Ok(true));
        assert_eq!(flagged(&nodes, &mut store, &0u64.to_le_bytes()), Ok(false));
        assert!(!map(&nodes, &mut store, ROOT, "d/a", 0, 4096).unwrap().program, "8 bytes: no flags");
        assert_eq!(flagged(&nodes, &mut store, &16u64.to_le_bytes()), bad, "an unknown flag");
        assert_eq!(flagged(&nodes, &mut store, &(1u64 << 63 | 1).to_le_bytes()), bad, "an unknown flag beside MAP_PROGRAM");
        assert_eq!(flagged(&nodes, &mut store, &[1, 0, 0, 0]), bad, "12 bytes");
        assert_eq!(flagged(&nodes, &mut store, &[0; 16]), bad, "24 bytes");
        // MAP_PAGED (J29 part 2): said, and the length may be more than
        // MAP_MAX - up to PAGED_MAX.
        fn paged(nodes: &Nodes, store: &mut impl Store, length: u64, flags: u64) -> Result<(bool, bool, u64), u8> {
            let mut data = [0u8; 16];
            data[..8].copy_from_slice(&length.to_le_bytes());
            data[8..].copy_from_slice(&flags.to_le_bytes());
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op: protocol::MAP, name: "d/a", number: 0, data: &data }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            nodes.map_target(store, ROOT, &message[..n], &mut reply).map(|target| (target.paged, target.program, target.key.length)).map_err(|_| reply[0])
        }
        let both = protocol::MAP_PROGRAM | protocol::MAP_PAGED;
        assert_eq!(paged(&nodes, &mut store, 4096, protocol::MAP_PAGED), Ok((true, false, 4096)));
        assert_eq!(paged(&nodes, &mut store, protocol::PAGED_MAX, both), Ok((true, true, protocol::PAGED_MAX)));
        assert_eq!(paged(&nodes, &mut store, protocol::PAGED_MAX + 1, both), Err(Status::TooBig as u8));
        assert_eq!(paged(&nodes, &mut store, protocol::MAP_MAX + 1, protocol::MAP_PROGRAM), Err(Status::TooBig as u8), "not paged: MAP_MAX");
        assert_eq!(paged(&nodes, &mut store, 4096, 0), Ok((false, false, 4096)));
        // MAP_SHARE (j79-shared-1): alone or with MAP_SHARE_WRITE, never
        // with the others; up to PAGED_MAX; writable only on a channel
        // that may write.
        fn shared(nodes: &Nodes, store: &mut impl Store, id: NodeId, length: u64, flags: u64) -> Result<(bool, bool), u8> {
            let mut data = [0u8; 16];
            data[..8].copy_from_slice(&length.to_le_bytes());
            data[8..].copy_from_slice(&flags.to_le_bytes());
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op: protocol::MAP, name: "d/a", number: 0, data: &data }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            nodes.map_target(store, id, &message[..n], &mut reply).map(|target| (target.share, target.write)).map_err(|_| reply[0])
        }
        let write = protocol::MAP_SHARE | protocol::MAP_SHARE_WRITE;
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, protocol::MAP_SHARE), Ok((true, false)));
        assert_eq!(shared(&nodes, &mut store, ROOT, protocol::PAGED_MAX, write), Ok((true, true)));
        assert_eq!(shared(&nodes, &mut store, ROOT, protocol::PAGED_MAX + 1, write), Err(Status::TooBig as u8));
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, protocol::MAP_SHARE_WRITE), Err(Status::BadRequest as u8), "write without share");
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, protocol::MAP_SHARE | protocol::MAP_PAGED), Err(Status::BadRequest as u8));
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, protocol::MAP_SHARE | protocol::MAP_PROGRAM), Err(Status::BadRequest as u8));
        assert_eq!(shared(&nodes, &mut store, ROOT_READ_ONLY, 4096, write), Err(Status::ReadOnly as u8), "a channel that only reads");
        assert_eq!(shared(&nodes, &mut store, ROOT_READ_ONLY, 4096, protocol::MAP_SHARE), Ok((true, false)));
        // MAP_SHARE_READS (fs-pages-2): with MAP_SHARE alone.
        let reads = protocol::MAP_SHARE | protocol::MAP_SHARE_READS;
        assert_eq!(shared(&nodes, &mut store, ROOT_READ_ONLY, 4096, reads), Ok((true, false)));
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, protocol::MAP_SHARE_READS), Err(Status::BadRequest as u8), "reads without share");
        assert_eq!(shared(&nodes, &mut store, ROOT, 4096, reads | protocol::MAP_SHARE_WRITE), Err(Status::BadRequest as u8), "reads and write");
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
        // A socket's node keeps its one name (unix-named-2): EPERM.
        store.make_socket("sock", 0o700).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::LINK, "sock", 0, b"sock2").0, Status::NotPermitted);
        assert_eq!(store.stat("sock2"), Err(Status::NotFound));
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
    fn open_here_is_refused_unless_taken_off_first() {
        // j115-13: the file table does not know open::HERE, so anything
        // that serves OPEN with it and does not answer in place refuses
        // it - and makes nothing first - which is how a client learns to
        // open the old way. The request loop that answers in place takes
        // the flag off first (protocol::take_open_here).
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        let flags = open::READ | open::WRITE | open::CREATE;
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "new", flags | open::HERE), Err(Status::BadRequest));
        assert_eq!(store.stat("new"), Err(Status::NotFound), "nothing made");
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, "new", flags | open::HERE).encode(&mut message).unwrap();
        assert!(protocol::take_open_here(&mut message[..length]));
        let mut reply = [0u8; MESSAGE_MAX];
        let (_, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
        assert!(node.is_some());
        assert_eq!(store.stat("new"), Ok((Kind::File, 0)));
    }

    /// A twin (open::TWIN) of node `id`.
    fn twin_of(nodes: &mut Nodes, store: &mut impl Store, id: NodeId) -> Result<NodeId, Status> {
        twin_with(nodes, store, id, open::TWIN)
    }

    /// A twin of node `id` asked with `flags`.
    fn twin_with(nodes: &mut Nodes, store: &mut impl Store, id: NodeId, flags: u64) -> Result<NodeId, Status> {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, "", flags).encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        match nodes.twin(store, id, &message[..length], &mut reply) {
            (n, Some(node)) => {
                assert_eq!(n, 1 + protocol::STAT_SIZE, "STAT's payload");
                Ok(node)
            }
            (_, None) => Err(Status::from_u8(reply[0])),
        }
    }

    #[test]
    fn a_node_opened_on_a_root_starts_a_client_and_those_opened_from_it_are_its() {
        let mut store = RamStore::new();
        store.make_directory("d").unwrap();
        store.make_directory("d/e").unwrap();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!((nodes.client(ROOT), nodes.client(ROOT_READ_ONLY)), (Some(0), Some(1)));
        let session = open_node(&mut nodes, &mut store, ROOT, "d", open::DIRECTORY | open::READ | open::WRITE).unwrap();
        let other = open_node(&mut nodes, &mut store, ROOT, "d", open::DIRECTORY | open::READ).unwrap();
        let looks = open_node(&mut nodes, &mut store, ROOT_READ_ONLY, "d", open::DIRECTORY | open::READ).unwrap();
        let mine = nodes.client(session).unwrap();
        assert!(mine > 1 && nodes.client(other) != Some(mine) && nodes.client(looks) != Some(mine), "each open on a root a client of its own");
        assert_ne!(nodes.client(other), nodes.client(looks));
        // What it opens, and its twins, are its own: no more clients for
        // a program that opens more directories.
        let deeper = open_node(&mut nodes, &mut store, session, "e", open::DIRECTORY | open::READ | open::WRITE).unwrap();
        let twin = twin_of(&mut nodes, &mut store, session).unwrap();
        let twin_of_deeper = twin_of(&mut nodes, &mut store, deeper).unwrap();
        assert_eq!([nodes.client(deeper), nodes.client(twin), nodes.client(twin_of_deeper)], [Some(mine); 3]);
        // A twin of a root is a program's private root: a client of its own.
        let private = twin_of(&mut nodes, &mut store, ROOT).unwrap();
        let private_client = nodes.client(private).unwrap();
        assert!(private_client > 1 && private_client != mine);
        // Counted with the roots' (the third review): its number marked.
        assert_eq!(private_client & ROOT_POOL, ROOT_POOL);
        assert_eq!([mine & ROOT_POOL, nodes.client(other).unwrap() & ROOT_POOL], [0, 0], "opened, not twinned: no mark");
        let from_private = open_node(&mut nodes, &mut store, private, "d", open::DIRECTORY | open::READ).unwrap();
        assert_eq!(nodes.client(from_private), Some(private_client));
        // A number is never given again, even when a slot is.
        nodes.close(&mut store, session);
        let after = open_node(&mut nodes, &mut store, ROOT, "d", open::DIRECTORY | open::READ).unwrap();
        assert_eq!(after, session, "the slot used again");
        assert!(nodes.client(after).unwrap() > private_client & !ROOT_POOL);
        assert_eq!(nodes.client(999), None);
    }

    #[test]
    fn a_twin_of_a_root_answers_every_path_request_as_the_root_does() {
        // j115-13: the client's private root. Each request asked on the
        // root and on its twin, in turn: the same status and payload.
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        let twin = twin_of(&mut nodes, &mut store, ROOT).unwrap();
        let twin_read_only = twin_of(&mut nodes, &mut store, ROOT_READ_ONLY).unwrap();
        let steps: [(u8, &str, u64, &[u8]); 14] = [
            (protocol::MKDIR, "d", 0, b""),
            (protocol::WRITE, "d/f", 0, b"bytes"),
            (protocol::READ, "d/f", 0, b""),
            (protocol::STAT, "d/f", 0, b""),
            (protocol::LIST, "d", 0, b""),
            (protocol::SYMLINK, "l", 0, b"d"),
            (protocol::READ, "l/f", 0, b""),
            (protocol::STAT, "l", 0, b""),
            (protocol::RENAME, "d/f", 0, b"d/g"),
            (protocol::READ, "d/../x", 0, b""),
            (protocol::READ, ".taaj-removed", 0, b""),
            (protocol::TRUNCATE, "d/g", 2, b""),
            (protocol::REMOVE, "d/g", 0, b""),
            (protocol::REMOVE, "l", 0, b""),
        ];
        for (op, name, number, data) in steps {
            for (on, other) in [(ROOT, twin), (ROOT_READ_ONLY, twin_read_only)] {
                // Asked on the twin first, then (a change undone by
                // asking the root the same where it worked) on the root.
                let there = ask(&mut nodes, &mut store, other, op, name, number, data);
                if there.0 == Status::Ok && matches!(op, protocol::MKDIR | protocol::WRITE | protocol::SYMLINK | protocol::RENAME | protocol::TRUNCATE | protocol::REMOVE) {
                    continue;
                }
                let here = ask(&mut nodes, &mut store, on, op, name, number, data);
                assert_eq!(there, here, "op {op} {name:?} on node {on}'s twin");
            }
        }
        // The read-only twin changes nothing.
        assert_eq!(ask(&mut nodes, &mut store, twin_read_only, protocol::WRITE, "new", 0, b"x").0, Status::ReadOnly);
        assert_eq!(store.stat("new"), Err(Status::NotFound));
        // Only "" and only TWIN; a file has none.
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        for (name, flags) in [("d", open::TWIN), ("", open::TWIN | open::READ)] {
            let length = Request::new(protocol::OPEN, name, flags).encode(&mut message).unwrap();
            assert_eq!(nodes.twin(&mut store, ROOT, &message[..length], &mut reply).1, None);
            assert_eq!(reply[0], Status::BadRequest as u8);
        }
        assert_eq!(write(&mut nodes, &mut store, ROOT, "file", b"x"), Status::Ok);
        let file = open_node(&mut nodes, &mut store, ROOT, "file", open::READ).unwrap();
        assert_eq!(twin_of(&mut nodes, &mut store, file), Err(Status::NotDirectory));
        // Plain OPEN refuses TWIN: it is the request loop's to take.
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "", open::TWIN), Err(Status::BadRequest));
        // Kept in the hold as any node, and the same once restored.
        let bytes = nodes.describe(twin_read_only).unwrap();
        let mut again = Nodes::new(&mut store);
        let restored = again.restore(&mut store, &bytes).unwrap();
        assert_eq!(ask(&mut again, &mut store, restored, protocol::WRITE, "new", 0, b"x").0, Status::ReadOnly);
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

    /// A volume with room for a clone, its snapshot "s" taken with "b"
    /// in it, and the clone "c" made of it (j114-rest-1).
    fn with_a_clone() -> (DiskStore<MemDevice>, Nodes) {
        let mut device = MemDevice::new(2048);
        format_volume(&mut device, 2048).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "b", b"old"), Status::Ok);
        store.snapshot_take("s").unwrap();
        store.clone_make("s", "c").unwrap();
        (store, nodes)
    }

    /// In a clone as in the live tree, a file replaced by a RENAME, or
    /// removed, while open is kept for its readers - in the clone's own
    /// REMOVED, which a rename can reach (a rename never crosses trees) -
    /// and goes when they close it; the clone's REMOVED is neither listed
    /// nor reachable by name, as the live tree's is not.
    #[test]
    fn a_file_open_in_a_clone_is_kept_when_replaced_or_removed() {
        let (mut store, mut nodes) = with_a_clone();
        let nodes = &mut nodes;
        let store = &mut store;
        let open = open_node(nodes, store, ROOT, ".clones/c/b", open::READ).unwrap();
        assert_eq!(write(nodes, store, ROOT, ".clones/c/b.tmp", b"new"), Status::Ok);
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, ".clones/c/b.tmp", 0, b".clones/c/b").0, Status::Ok, "a file open in a clone replaced");
        assert_eq!(read(nodes, store, open, ""), Ok(b"old".to_vec()), "its reader keeps the old one");
        assert_eq!(read(nodes, store, ROOT, ".clones/c/b"), Ok(b"new".to_vec()));
        let aside = format!(".clones/c/{REMOVED}");
        assert!(store.stat(&aside).is_ok(), "kept in the clone's REMOVED");
        assert!(store.stat(REMOVED).is_err(), "not the live tree's");
        assert_eq!(listed(nodes, store, ROOT, ".clones/c"), vec!["b"], "the clone's REMOVED is not listed");
        assert_eq!(read(nodes, store, ROOT, &format!("{aside}/0")), Err(Status::NotFound), "nor reachable by name");
        let again = open_node(nodes, store, ROOT, ".clones/c/b", open::READ).unwrap();
        assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, ".clones/c/b", 0, &[]).0, Status::Ok);
        assert_eq!(read(nodes, store, again, ""), Ok(b"new".to_vec()), "removed while open: still read");
        assert_eq!(read(nodes, store, ROOT, ".clones/c/b"), Err(Status::NotFound));
        nodes.close(store, open);
        assert!(store.stat(&aside).is_ok(), "one still waits");
        nodes.close(store, again);
        assert!(store.stat(&aside).is_err(), "the last close takes the clone's REMOVED");
        assert_eq!(read(nodes, store, ROOT, "b"), Ok(b"old".to_vec()), "the live tree untouched");
    }

    /// A clone's REMOVED left by a service that stopped goes when one
    /// starts; one a clone was made with (its snapshot's, from the live
    /// tree, while a file waited there) goes when it is made; a clone
    /// deleted takes its open nodes; and a roll back takes the files that
    /// waited in the live REMOVED - their nodes find nothing - and what
    /// the snapshot's REMOVED had (j114-rest-1).
    #[test]
    fn a_tree_s_removed_is_tidied_when_the_tree_changes() {
        let (mut store, mut nodes) = with_a_clone();
        let reader = open_node(&mut nodes, &mut store, ROOT, ".clones/c/b", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, ".clones/c/b", 0, &[]).0, Status::Ok);
        let aside = format!(".clones/c/{REMOVED}");
        assert!(store.stat(&aside).is_ok());
        let _ = reader;
        // Stopped here; started again.
        let mut nodes = Nodes::new(&mut store);
        assert!(store.stat(&aside).is_err(), "a clone's REMOVED gone at the start");
        // A file open and removed in the live tree when a snapshot is
        // taken: the snapshot has it in its REMOVED.
        let live = open_node(&mut nodes, &mut store, ROOT, "b", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "b", 0, &[]).0, Status::Ok);
        store.snapshot_take("t").unwrap();
        let admin = |nodes: &mut Nodes, store: &mut DiskStore<MemDevice>, op: u8, number: u64, data: &[u8]| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name: "", number, data }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            crate::serve_admin(store, Access::ReadWrite, true, &message[..n], &mut reply).unwrap();
            assert_eq!(Status::from_u8(reply[0]), Status::Ok);
            nodes.tree_replaced(store, &crate::replaced_tree(Access::ReadWrite, true, &message[..n]).expect("a tree replaced"));
        };
        admin(&mut nodes, &mut store, protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["t", "d"]));
        assert!(store.stat(&format!(".clones/d/{REMOVED}")).is_err(), "a clone made does not keep its snapshot's REMOVED");
        assert_eq!(read(&mut nodes, &mut store, live, ""), Ok(b"old".to_vec()), "the live one's file still waits");
        let in_d = open_node(&mut nodes, &mut store, ROOT, ".clones/d", open::READ | open::DIRECTORY).unwrap();
        admin(&mut nodes, &mut store, protocol::CLONE, protocol::SNAP_DELETE, b"d");
        assert_eq!(ask(&mut nodes, &mut store, in_d, protocol::STAT, "", 0, &[]).0, Status::NotFound, "a clone deleted: its nodes find nothing");
        assert_eq!(ask(&mut nodes, &mut store, in_d, protocol::LIST, "", 0, &[]).0, Status::NotFound);
        admin(&mut nodes, &mut store, protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["t", "d"]));
        assert_eq!(ask(&mut nodes, &mut store, in_d, protocol::STAT, "", 0, &[]).0, Status::NotFound, "nor in another clone made by its name");
        admin(&mut nodes, &mut store, protocol::CLONE, protocol::SNAP_DELETE, b"d");
        // A roll back to "s", which has no REMOVED: the file that waited
        // went with the tree.
        admin(&mut nodes, &mut store, protocol::ROLLBACK, 0, &protocol::text8s(&["s"]));
        assert_eq!(read(&mut nodes, &mut store, live, ""), Err(Status::NotFound), "what waited is gone");
        nodes.close(&mut store, live);
        assert_eq!(read(&mut nodes, &mut store, ROOT, "b"), Ok(b"old".to_vec()), "the roll back's b, not removed by the close");
        // To "t", whose REMOVED held a file: removed, not shown.
        admin(&mut nodes, &mut store, protocol::ROLLBACK, 0, &protocol::text8s(&["t"]));
        assert!(store.stat(REMOVED).is_err(), "the snapshot's REMOVED, which no node waits on, removed");
        // A service started again numbers REMOVED from 0 again: a file
        // waiting at the name the snapshot's REMOVED has another at is
        // not taken for it.
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "y", b"y's"), Status::Ok);
        let waits = open_node(&mut nodes, &mut store, ROOT, "y", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "y", 0, &[]).0, Status::Ok);
        assert_eq!(read(&mut nodes, &mut store, waits, ""), Ok(b"y's".to_vec()));
        admin(&mut nodes, &mut store, protocol::ROLLBACK, 0, &protocol::text8s(&["t"]));
        assert_eq!(read(&mut nodes, &mut store, waits, ""), Err(Status::NotFound), "not the snapshot's file of that name");
        assert!(store.stat(REMOVED).is_err());
    }

    /// A TaajFS store, for what only it keeps (owners, modes, links).
    fn disk() -> DiskStore<MemDevice> {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        DiskStore::mount(device).unwrap()
    }

    /// REMOVE with REMOVE_WIPED (k184-wipe-1): refused for a file open
    /// (its reader keeps the bytes) and a directory; else removed, and
    /// answered WIPED then WIPE_OWED, the wipe owed to the store's steps.
    #[test]
    fn a_wiped_removal_is_answered_as_one_and_refused_for_an_open_file_or_a_directory() {
        const KEY: &[u8] = b"k184-wipe-1: a key rm --wipe takes";
        let holds = |store: &DiskStore<MemDevice>| store.device().blocks.iter().any(|b| b.windows(KEY.len()).any(|w| w == KEY));
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "k", KEY), Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "k", KEY), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        let reading = open_node(&mut nodes, &mut store, ROOT, "k", open::READ).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "k", protocol::REMOVE_WIPED, &[]).0, Status::Busy);
        assert_eq!(read(&mut nodes, &mut store, reading, ""), Ok(KEY.to_vec()), "not removed");
        nodes.close(&mut store, reading);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "d", protocol::REMOVE_WIPED, &[]).0, Status::IsDirectory);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "none", protocol::REMOVE_WIPED, &[]).0, Status::NotFound);
        let (status, payload) = ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "k", protocol::REMOVE_WIPED, &[]);
        assert_eq!(status, Status::Ok);
        let mut said = protocol::WIPED.to_le_bytes().to_vec();
        said.push(protocol::WIPE_OWED);
        assert_eq!(payload, said);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::STAT, "k", 0, &[]).0, Status::NotFound);
        assert!(holds(&store), "the wipe is owed, not done yet");
        assert!(store.owed_wipe());
        while store.owed_wipe() {
            if let Some(done) = store.owed_wipe_step(64) {
                assert!(done.unwrap() > 0);
            }
        }
        assert!(!holds(&store), "no copy of the key left");
        // A plain REMOVE still answers nothing (no WIPED).
        assert_eq!(write(&mut nodes, &mut store, ROOT, "plain", b"x"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "plain", 0, &[]), (Status::Ok, Vec::new()));
        assert!(!store.owed_wipe());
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
        // With NOFOLLOW (k264-3): the link itself refused, IsLink, in the
        // same request - also to make a file there - and nothing opened;
        // a link on the way still followed by the client; no link, opened.
        for flags in [open::READ, open::READ | open::WRITE | open::CREATE, open::READ | open::DIRECTORY] {
            let length = Request::new(protocol::OPEN, "abs", flags | open::NOFOLLOW).encode(&mut abs).unwrap();
            let (n, node) = nodes.open(&mut store, ROOT, &abs[..length], &mut reply);
            assert_eq!((node.is_none(), n, Status::from_u8(reply[0])), (true, 1, Status::IsLink), "flags {flags}");
        }
        assert!(!protocol::follows_last(protocol::OPEN, open::READ | open::NOFOLLOW));
        assert!(protocol::follows_last(protocol::OPEN, open::READ));
        // STAT_FOLLOW is a bit: with STAT_SYNC too, still followed.
        assert!(protocol::follows_last(protocol::STAT, protocol::STAT_FOLLOW | protocol::STAT_SYNC));
        assert!(!protocol::follows_last(protocol::STAT, protocol::STAT_SYNC));
        assert!(!protocol::follows_last(protocol::STAT, 0));
        let length = Request::new(protocol::OPEN, "alias/f", open::READ | open::NOFOLLOW).encode(&mut message).unwrap();
        let (n, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
        assert!(node.is_none());
        assert_eq!((Status::from_u8(reply[0]), protocol::link(&reply[1..n])), (Status::Link, Some((5, &b"real"[..]))));
        assert!(open_node(&mut nodes, &mut store, ROOT, "real/f", open::READ | open::NOFOLLOW).is_ok());
        assert!(open_node(&mut nodes, &mut store, ROOT, "real", open::READ | open::DIRECTORY | open::NOFOLLOW).is_ok());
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

    const MAKE: u64 = open::READ | open::WRITE | open::CREATE;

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
        let n = nodes.serve_into(&mut store, dir, &message[..length], &mut into[..], &mut reply).expect("a READ_INTO_AT");
        assert_eq!((Status::from_u8(reply[0]), n), (Status::Ok, 9));
        assert_eq!(u64::from_le_bytes(reply[1..9].try_into().unwrap()), 6);
        assert_eq!(&into, b"...window...");
    }

    /// Every request byte there is, on a write-only file's channel (the
    /// second review's W1): none answers with what the file holds - its
    /// bytes, an attribute's name or value - and each `gives_contents`
    /// names is refused NotPermitted. A request added later that gives
    /// them, and is not named there, fails here. The same requests on a
    /// channel that reads do give them (the check can see a leak).
    #[test]
    fn no_request_on_a_write_only_channel_gives_what_the_file_holds() {
        const BYTES: &[u8] = b"bytes-of-the-file";
        const NAME: &str = "name-of-an-attribute";
        const VALUE: &[u8] = b"value-of-an-attribute";
        let holds = |payload: &[u8]| [BYTES, NAME.as_bytes(), VALUE].iter().any(|secret| payload.windows(secret.len()).any(|w| w == *secret));
        let mut leaked_when_read = 0;
        for op in 0..=255u8 {
            for writes_only in [true, false] {
                let mut store = disk();
                let mut nodes = Nodes::new(&mut store);
                assert_eq!(write(&mut nodes, &mut store, ROOT, "f", BYTES), Status::Ok);
                let mut data = [0u8; 64];
                let length = protocol::attribute_data(&mut data, NAME, VALUE).unwrap();
                assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_WRITE, "f", u64::from(taajfs::format::attribute_type::RAW), &data[..length]).0, Status::Ok);
                let flags = if writes_only { open::WRITE } else { open::READ | open::WRITE };
                let id = open_node(&mut nodes, &mut store, ROOT, "f", flags).unwrap();
                // The attribute's name as the data: what ATTR_READ asks by.
                let (status, payload) = ask(&mut nodes, &mut store, id, op, "", 0, NAME.as_bytes());
                if !writes_only {
                    leaked_when_read += usize::from(holds(&payload));
                    continue;
                }
                assert!(!holds(&payload), "request {op} gave what the file holds ({status:?})");
                if gives_contents(op) {
                    assert_eq!(status, Status::NotPermitted, "request {op}");
                }
            }
        }
        assert!(leaked_when_read >= 3, "READ, ATTRS and ATTR_READ give them on a channel that reads ({leaked_when_read})");
    }

    /// k275-chooser-1, the third and final reviews: only the service's
    /// own root channel stops or holds it (CRASH, STALL). Not a file's -
    /// a save's, written only; an open's, read only; one opened to both -
    /// nor a directory's that may change files, as a user session's `tmp`
    /// is (session.rs), nor one opened from that; the read-only root's
    /// says ReadOnly, as fscheck expects.
    #[test]
    fn only_the_root_s_channel_stops_or_holds_the_service() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        nodes.test_requests = true;
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"x"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "tmp", 0, &[]).0, Status::Ok);
        let mut refused = Vec::new();
        for flags in [open::WRITE, open::READ, open::READ | open::WRITE, open::WRITE | open::CREATE] {
            refused.push(open_node(&mut nodes, &mut store, ROOT, "f", flags).unwrap());
        }
        // A session's `tmp`: a directory opened to change files.
        let tmp = open_node(&mut nodes, &mut store, ROOT, "tmp", open::DIRECTORY | open::READ | open::WRITE).unwrap();
        refused.push(tmp);
        refused.push(open_node(&mut nodes, &mut store, tmp, "", open::DIRECTORY | open::READ | open::WRITE).unwrap());
        refused.push(open_node(&mut nodes, &mut store, ROOT, "", open::DIRECTORY | open::READ | open::WRITE).unwrap());
        for id in refused {
            for op in [protocol::CRASH, protocol::STALL] {
                assert_eq!(ask(&mut nodes, &mut store, id, op, "", 1, &[]).0, Status::NotPermitted, "op {op}, node {id}");
            }
        }
        for op in [protocol::CRASH, protocol::STALL] {
            assert_eq!(ask(&mut nodes, &mut store, ROOT_READ_ONLY, op, "", 1, &[]).0, Status::ReadOnly, "op {op}");
            assert_eq!(ask(&mut nodes, &mut store, ROOT, op, "", 1, &[]).0, Status::Ok, "op {op}");
        }
    }

    /// k275-chooser-1, the last check: a service that has not turned the
    /// tests' requests on (/dev, /system, /proc, /mnt, /tmp: Nodes::new's
    /// default) refuses CRASH and STALL on every channel, its root's
    /// included; one that has, on a store nothing can change (/system's,
    /// /proc's), refuses them on its root's too.
    #[test]
    fn crash_and_stall_only_where_the_service_turned_them_on() {
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"x"), Status::Ok);
        let file = open_node(&mut nodes, &mut store, ROOT, "f", open::READ | open::WRITE).unwrap();
        for op in [protocol::CRASH, protocol::STALL] {
            for id in [ROOT, ROOT_READ_ONLY, file] {
                assert_eq!(ask(&mut nodes, &mut store, id, op, "", 1, &[]).0, Status::NotPermitted, "off: op {op}, node {id}");
            }
        }
        // A store nothing can change: the root's refused even when on.
        struct Nothing;
        impl crate::packages::Source for Nothing {
            fn read(&mut self, _: usize, _: u64, _: &mut [u8]) -> Result<usize, Status> {
                Ok(0)
            }
        }
        let mut packages = crate::packages::PackageStore::new(&[], Nothing, 1).unwrap();
        assert!(packages.read_only());
        let mut nodes = Nodes::new(&mut packages);
        nodes.test_requests = true;
        for op in [protocol::CRASH, protocol::STALL] {
            assert_eq!(ask(&mut nodes, &mut packages, ROOT, op, "", 1, &[]).0, Status::NotPermitted, "read-only store: op {op}");
        }
    }

    /// k275-chooser-1: a file opened with WRITE and not READ is written
    /// only - the file chooser hands a save so. Every request that would
    /// give what it holds is refused, and no channel that reads comes
    /// from it; a service started again keeps it so.
    #[test]
    fn a_file_opened_to_write_only_gives_nothing_of_what_it_holds() {
        use taajfs::format::attribute_type::INT32;
        let mut store = disk();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "secret", b"what was there"), Status::Ok);
        let mut data = [0u8; 64];
        let length = protocol::attribute_data(&mut data, "rating", &3i32.to_le_bytes()).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_WRITE, "secret", u64::from(INT32), &data[..length]).0, Status::Ok);
        let saving = open_node(&mut nodes, &mut store, ROOT, "secret", open::WRITE).unwrap();
        let both = open_node(&mut nodes, &mut store, ROOT, "secret", open::READ | open::WRITE).unwrap();
        let refused = |nodes: &mut Nodes, store: &mut DiskStore<MemDevice>, id| {
            for (op, data) in [(protocol::READ, &[][..]), (protocol::READLINK, &[][..]), (protocol::LIST, &[][..]), (protocol::QUERY, &b"rating == 3"[..])] {
                assert_eq!(ask(nodes, store, id, op, "", 0, data).0, Status::NotPermitted, "op {op}");
            }
            // Nor its attributes (user data: the replaced file's, after a
            // kept save).
            assert_eq!(ask(nodes, store, id, protocol::ATTR_READ, "", 0, b"rating").0, Status::NotPermitted);
            assert_eq!(ask(nodes, store, id, protocol::ATTRS, "", 0, &[]).0, Status::NotPermitted);
            assert_eq!(ask(nodes, store, id, protocol::STAT, "", 0, &[]).0, Status::Ok, "as fstat on O_WRONLY");
            let mut message = [0u8; MESSAGE_MAX];
            let mut reply = [0u8; MESSAGE_MAX];
            let mut into = [0u8; 8];
            let length = Request { op: protocol::READ_INTO, name: "", number: 0, data: &[] }.encode(&mut message).unwrap();
            assert!(nodes.serve_into(store, id, &message[..length], &mut into[..], &mut reply).is_some());
            assert_eq!(Status::from_u8(reply[0]), Status::NotPermitted, "READ_INTO");
            let place = [0u64.to_le_bytes(), 8u64.to_le_bytes()].concat();
            let length = Request { op: protocol::READ_INTO_AT, name: "", number: 0, data: &place }.encode(&mut message).unwrap();
            assert!(nodes.serve_into(store, id, &message[..length], &mut into[..], &mut reply).is_some());
            assert_eq!(Status::from_u8(reply[0]), Status::NotPermitted, "READ_INTO_AT");
            assert_eq!(into, [0; 8], "nothing of it came");
            assert_eq!(map(nodes, store, id, "", 0, 4096).err(), Some(Status::NotPermitted), "MAP");
            let length = Request { op: protocol::STREAM_IN, name: "", number: 0, data: &[] }.encode(&mut message).unwrap();
            let (_, stream) = nodes.open_stream(store, id, &message[..length], &mut reply);
            assert!(stream.is_none());
            assert_eq!(Status::from_u8(reply[0]), Status::NotPermitted, "STREAM_IN");
            // No channel that reads from it: asked to read, or not to write.
            for flags in [open::READ, 0, open::READ | open::WRITE] {
                assert_eq!(open_node(nodes, store, id, "", flags), Err(Status::NotPermitted), "flags {flags}");
            }
        };
        refused(&mut nodes, &mut store, saving);
        // What it is for: written, emptied, stamped, looked at.
        assert_eq!(write(&mut nodes, &mut store, saving, "", b"new"), Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, saving, protocol::TRUNCATE, "", 3, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, saving, protocol::TOUCH, "", 0, &[]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, saving, protocol::ATTR_WRITE, "", u64::from(INT32), &data[..length]).0, Status::Ok);
        // Not an attribute taken away: Ok or NoAttribute would say whether
        // the file has one of that name (the third review).
        for name in ["rating", "none-of-this-name"] {
            assert_eq!(ask(&mut nodes, &mut store, saving, protocol::ATTR_REMOVE, "", 0, name.as_bytes()).0, Status::NotPermitted, "{name}");
        }
        assert_eq!(ask(&mut nodes, &mut store, both, protocol::ATTR_REMOVE, "", 0, b"none-of-this-name").0, Status::NoAttribute, "a channel that reads still may");
        // A second channel from it is written only too.
        let again = open_node(&mut nodes, &mut store, saving, "", open::WRITE).unwrap();
        refused(&mut nodes, &mut store, again);
        // Opened to read too, it reads; and a directory opened with
        // WRITE alone is read (its names are what it is opened for).
        assert_eq!(read(&mut nodes, &mut store, both, ""), Ok(b"new".to_vec()));
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::MKDIR, "d", 0, &[]).0, Status::Ok);
        let dir = open_node(&mut nodes, &mut store, ROOT, "d", open::DIRECTORY | open::WRITE).unwrap();
        assert_eq!(ask(&mut nodes, &mut store, dir, protocol::LIST, "", 0, &[]).0, Status::Ok);
        // Renamed over another file, as a kept save is - the target's
        // attributes given to it first (save::put_in_place): still
        // written only, and the replaced file's attributes not said.
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/target", b"the user's"), Status::Ok);
        let tag = protocol::attribute_data(&mut data, "tag", b"private").unwrap();
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_WRITE, "d/target", u64::from(taajfs::format::attribute_type::RAW), &data[..tag]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_WRITE, "secret", u64::from(taajfs::format::attribute_type::RAW), &data[..tag]).0, Status::Ok);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::RENAME, "secret", 0, b"d/target").0, Status::Ok);
        refused(&mut nodes, &mut store, saving);
        assert_eq!(ask(&mut nodes, &mut store, saving, protocol::ATTR_READ, "", 0, b"tag").0, Status::NotPermitted);
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::ATTR_READ, "d/target", 0, b"tag").0, Status::Ok, "it is there");
        // Kept with the hold and restored: written only still. A record
        // saying a directory is written only is nonsense.
        let record = nodes.describe(saving).unwrap();
        let mut restarted = Nodes::new(&mut store);
        let restored = restarted.restore(&mut store, &record).unwrap();
        refused(&mut restarted, &mut store, restored);
        assert_eq!(write(&mut restarted, &mut store, restored, "", b"x"), Status::Ok);
        let mut dir_record = nodes.describe(dir).unwrap();
        dir_record[3] |= WRITTEN_ONLY;
        assert_eq!(restarted.restore(&mut store, &dir_record), None);
        // The chooser's open of TARGET.saving (user/src/bin/chooser.rs),
        // after save::clear_stale: anything planted there in between - a
        // link, a file, a second name of one - is refused, never reused
        // or emptied; and nothing there, a new file written only.
        let saving = open::WRITE | open::CREATE | open::EXCLUSIVE | open::NOFOLLOW;
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::SYMLINK, "d/x.saving", 0, b"d/target").0, Status::Ok);
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "d/x.saving", saving), Err(Status::Exists));
        assert_eq!(ask(&mut nodes, &mut store, ROOT, protocol::REMOVE, "d/x.saving", 0, &[]).0, Status::Ok);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "d/y.saving", b"planted"), Status::Ok);
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "d/y.saving", saving), Err(Status::Exists));
        assert_eq!(read(&mut nodes, &mut store, ROOT, "d/y.saving"), Ok(b"planted".to_vec()), "not emptied");
        let made = open_node(&mut nodes, &mut store, ROOT, "d/z.saving", saving).unwrap();
        assert_eq!(read(&mut nodes, &mut store, made, ""), Err(Status::NotPermitted), "made written only");
        assert_eq!(read(&mut nodes, &mut store, ROOT, "d/target"), Ok(b"xew".to_vec()), "not emptied: as the restored node wrote it");
    }

    #[test]
    fn the_table_of_changes_goes_only_to_the_whole_root() {
        let (mut store, mut nodes) = homes();
        let twin = twin_of(&mut nodes, &mut store, ROOT).unwrap();
        assert!(nodes.hands_changes(twin), "a private root: a twin of the root");
        let opened = open_node(&mut nodes, &mut store, ROOT, "", open::DIRECTORY | open::READ).unwrap();
        assert!(nodes.hands_changes(opened), "the root opened as a directory");
        let home = open_node(&mut nodes, &mut store, ROOT, "home", open::DIRECTORY | open::READ).unwrap();
        assert!(!nodes.hands_changes(home), "a directory below: its client's paths are from there");
        let home_twin = twin_of(&mut nodes, &mut store, home).unwrap();
        assert!(!nodes.hands_changes(home_twin), "nor a twin of it");
        let view = view_of(&mut nodes, &mut store, "home/ann", false);
        assert!(!nodes.hands_changes(view), "a user's view");
        let view_twin = twin_of(&mut nodes, &mut store, view).unwrap();
        assert!(!nodes.hands_changes(view_twin), "a twin of a view, though its path is the root's");
        let file = open_node(&mut nodes, &mut store, ROOT, "etc/hosts", open::READ).unwrap();
        assert!(!nodes.hands_changes(file), "a file");
        assert!(!nodes.hands_changes(NodeId::MAX), "no node");
    }

    // K108, users-1: a user's view. Two homes, a private file, the system.
    fn homes() -> (DiskStore<MemDevice>, Nodes) {
        let mut device = MemDevice::new(2048);
        format_volume(&mut device, 2048).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        for dir in ["home", "home/ann", "home/bob", "home/annex", "etc", "bin"] {
            store.make_directory(dir).unwrap();
        }
        for (path, bytes) in [("home/ann/mine", &b"ann's"[..]), ("home/bob/notes", b"bob's"), ("home/annex/x", b"annex"), ("etc/users", b"ann:secret"), ("etc/hosts", b"hosts"), ("bin/ls", b"ls"), ("home/plain", b"p")] {
            store.write(path, 0, bytes).unwrap();
        }
        store.write(crate::view::PRIVATE, 0, b"etc/users\n").unwrap();
        let nodes = Nodes::new(&mut store);
        (store, nodes)
    }

    fn view_of(nodes: &mut Nodes, store: &mut impl Store, home: &str, writes: bool) -> NodeId {
        let flags = open::VIEW | open::DIRECTORY | open::READ | if writes { open::WRITE } else { 0 };
        open_node(nodes, store, ROOT, home, flags).unwrap()
    }

    #[test]
    fn twins_leave_a_quarter_of_the_open_files_table_to_real_opens() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"x"), Status::Ok);
        while nodes.open_count() < protocol::OPEN_MAX / 4 * 3 - 1 {
            open_node(&mut nodes, &mut store, ROOT, "f", open::READ).unwrap();
        }
        assert!(twin_of(&mut nodes, &mut store, ROOT).is_ok(), "the last twin there is room for");
        assert_eq!(twin_of(&mut nodes, &mut store, ROOT), Err(Status::Busy));
        assert!(open_node(&mut nodes, &mut store, ROOT, "f", open::READ).is_ok(), "a real open still has room");
    }

    /// A twin for sockets (unix-named-2's fourth review) is what a
    /// program's binds and connects go on, nowhere else: at three
    /// quarters of the table, where a private root is refused, it is
    /// made - up to the table's end, where an open is refused too. A
    /// root's, it is in the root holders' pool.
    #[test]
    fn a_twin_for_sockets_has_the_last_quarter_of_the_table_too() {
        let mut store = RamStore::new();
        let mut nodes = Nodes::new(&mut store);
        assert_eq!(write(&mut nodes, &mut store, ROOT, "f", b"x"), Status::Ok);
        while nodes.open_count() < protocol::OPEN_MAX / 4 * 3 {
            open_node(&mut nodes, &mut store, ROOT, "f", open::READ).unwrap();
        }
        assert_eq!(twin_of(&mut nodes, &mut store, ROOT), Err(Status::Busy), "a private root: refused");
        let sockets = twin_with(&mut nodes, &mut store, ROOT, open::TWIN | open::SOCKETS).unwrap();
        assert_eq!(nodes.client(sockets).unwrap() & ROOT_POOL, ROOT_POOL);
        while nodes.open_count() < protocol::OPEN_MAX - 1 {
            open_node(&mut nodes, &mut store, ROOT, "f", open::READ).unwrap();
        }
        assert!(twin_with(&mut nodes, &mut store, ROOT, open::TWIN | open::SOCKETS).is_ok(), "the table's last slot");
        assert_eq!(twin_with(&mut nodes, &mut store, ROOT, open::TWIN | open::SOCKETS), Err(Status::Busy), "the table full");
        // SOCKETS is a TWIN's alone: not with a name, not on a plain open.
        nodes.close(&mut store, sockets);
        assert_eq!(twin_with(&mut nodes, &mut store, ROOT, open::SOCKETS), Err(Status::BadRequest));
        assert_eq!(open_node(&mut nodes, &mut store, ROOT, "", open::SOCKETS | open::DIRECTORY | open::READ), Err(Status::BadRequest));
    }

    #[test]
    fn a_twin_of_a_view_sees_and_changes_what_the_view_does() {
        // j115-13: a session's private root is a twin of its view - the
        // same home to change, the same system to read, nothing more.
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        for writes in [true, false] {
            let ann = view_of(nodes, store, "home/ann", writes);
            let twin = twin_of(nodes, store, ann).unwrap();
            // A session's view is a client of its own (unix-named-2), and
            // its twin is that client too.
            assert!(nodes.client(ann).is_some_and(|client| client > 1));
            assert_eq!(nodes.client(twin), nodes.client(ann));
            for (op, name, data) in [
                (protocol::READ, "home/ann/mine", &b""[..]),
                (protocol::READ, "home/bob/notes", b""),
                (protocol::READ, "etc/users", b""),
                (protocol::READ, "etc/hosts", b""),
                (protocol::STAT, "home", b""),
                (protocol::LIST, "home", b""),
                (protocol::WRITE, "etc/hosts", b"x"),
                (protocol::WRITE, "home/bob/x", b"x"),
                (protocol::CHMOD, "home/ann", b""),
            ] {
                assert_eq!(ask(nodes, store, twin, op, name, 0, data), ask(nodes, store, ann, op, name, 0, data), "op {op} {name:?}, writes {writes}");
            }
            let wrote = ask(nodes, store, twin, protocol::WRITE, "home/ann/t", 0, b"t").0;
            assert_eq!(wrote, if writes { Status::Ok } else { Status::ReadOnly });
            // Nor a view opened from it: rights only narrow.
            let flags = open::VIEW | open::DIRECTORY | open::READ;
            assert_eq!(open_node(nodes, store, twin, "home/ann", flags), Err(Status::BadRequest));
        }
    }

    #[test]
    fn a_view_is_opened_only_on_the_roots_channel_for_changing() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let flags = open::VIEW | open::DIRECTORY | open::READ;
        assert_eq!(open_node(nodes, store, ROOT_READ_ONLY, "home/ann", flags), Err(Status::BadRequest), "not from a channel that reads");
        let ann = view_of(nodes, store, "home/ann", true);
        assert_eq!(open_node(nodes, store, ann, "home/ann", flags), Err(Status::BadRequest), "not from a view: rights only narrow");
        let dir = open_node(nodes, store, ROOT, "home", open::DIRECTORY | open::READ | open::WRITE).unwrap();
        assert_eq!(open_node(nodes, store, dir, "ann", flags), Err(Status::BadRequest), "not from another directory");
        assert_eq!(open_node(nodes, store, ROOT, "home/ann", open::VIEW | open::READ), Err(Status::BadRequest), "a view is a directory");
        assert_eq!(open_node(nodes, store, ROOT, "home/ann", flags | open::CREATE), Err(Status::BadRequest));
        for bad in ["etc", "home", "home/ann/sub", "", "home/.."] {
            assert!(open_node(nodes, store, ROOT, bad, flags).is_err(), "{bad}");
        }
        assert_eq!(open_node(nodes, store, ROOT, "home/nobody", flags), Err(Status::NotFound));
        assert_eq!(open_node(nodes, store, ROOT, "home/ann/mine", flags), Err(Status::BadName), "a home is home/NAME");
        assert_eq!(open_node(nodes, store, ROOT, "home/plain", flags), Err(Status::NotDirectory));
        assert_eq!(open_node(nodes, store, ROOT, "//home//ann/", flags).map(|_| ()), Ok(()), "the same path, written another way");
    }

    #[test]
    fn a_view_reads_the_system_changes_its_home_and_sees_no_other() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        // Whose view it is (publishers-1): asked of the channel, the
        // home (after the byte ACCESS gives: its root only read); of the
        // root, none; with a name, as ACCESS always was.
        assert_eq!(ask(nodes, store, ann, protocol::ACCESS, "", protocol::ACCESS_VIEW, &[]), (Status::Ok, b"\x01\x01home/ann".to_vec()));
        assert_eq!(ask(nodes, store, ROOT, protocol::ACCESS, "", protocol::ACCESS_VIEW, &[]), (Status::Ok, vec![0, 0]));
        assert_eq!(ask(nodes, store, ann, protocol::ACCESS, "", 0, &[]), (Status::Ok, vec![1]));
        assert_eq!(ask(nodes, store, ann, protocol::ACCESS, "etc", protocol::ACCESS_VIEW, &[]), (Status::Ok, vec![1]));
        // Its home: read and changed.
        assert_eq!(read(nodes, store, ann, "home/ann/mine"), Ok(b"ann's".to_vec()));
        assert_eq!(write(nodes, store, ann, "home/ann/new", b"n"), Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::MKDIR, "home/ann/d", 0, &[]).0, Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::RENAME, "home/ann/new", 0, b"home/ann/d/new").0, Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::CHMOD, "home/ann/mine", 0o600, &[]).0, Status::Ok);
        // The system: read only.
        assert_eq!(read(nodes, store, ann, "etc/hosts"), Ok(b"hosts".to_vec()));
        assert_eq!(read(nodes, store, ann, "/bin//ls"), Ok(b"ls".to_vec()));
        for (op, name, data) in [(protocol::WRITE, "etc/hosts", &b"x"[..]), (protocol::WRITE, "tmpfile", b"x"), (protocol::TRUNCATE, "bin/ls", b""), (protocol::REMOVE, "bin/ls", b""), (protocol::MKDIR, "etc/d", b""), (protocol::CHMOD, "etc", b""), (protocol::CHOWN, "bin/ls", b""), (protocol::TOUCH, "etc/hosts", b""), (protocol::SYMLINK, "etc/l", b"x"), (protocol::RENAME, "etc/hosts", b"home/ann/hosts"), (protocol::WRITE_WHOLE, "etc/hosts", b"x")] {
            assert_eq!(ask(nodes, store, ann, op, name, 0, data).0, Status::ReadOnly, "{op} {name}");
        }
        // An index, from anywhere: not a view's to change (below).
        assert_eq!(ask(nodes, store, ann, protocol::MKINDEX, "", 0, b"rating").0, Status::NotPermitted);
        // The home itself, the root, and `home`: not changed through the view.
        for (op, name, data) in [(protocol::REMOVE, "home/ann", &b""[..]), (protocol::RENAME, "home/ann", b"home/ann2"), (protocol::CHMOD, "home/ann", b""), (protocol::CHOWN, "home/ann", b""), (protocol::CHMOD, "", b""), (protocol::TOUCH, "", b""), (protocol::MKDIR, "home/ann2", b"")] {
            let status = ask(nodes, store, ann, op, name, 0o777, data).0;
            assert!(matches!(status, Status::ReadOnly | Status::NotFound), "{op} {name}: {status:?}");
        }
        // Another home, and a private file: not there, whatever is asked -
        // the same answer as for a name that does not exist.
        for name in ["home/bob", "home/bob/notes", "home/bob/none", "home/annex/x", "home/an", "etc/users", "etc/private", "etc/users/x", ".taaj-removed", "home//bob/notes", "/home/bob/"] {
            for (op, data) in [(protocol::READ, &b""[..]), (protocol::STAT, b""), (protocol::WRITE, b"x"), (protocol::TRUNCATE, b""), (protocol::REMOVE, b""), (protocol::MKDIR, b""), (protocol::LIST, b""), (protocol::CHMOD, b""), (protocol::ATTRS, b""), (protocol::ACCESS, b""), (protocol::READLINK, b""), (protocol::SYMLINK, b"x")] {
                assert_eq!(ask(nodes, store, ann, op, name, 0, data).0, Status::NotFound, "{op} {name}");
            }
            assert_eq!(open_node(nodes, store, ann, name, open::READ), Err(Status::NotFound), "OPEN {name}");
            assert_eq!(open_node(nodes, store, ann, name, open::READ | open::WRITE | open::CREATE), Err(Status::NotFound), "CREATE {name}: NotFound, not ReadOnly");
            assert_eq!(map(nodes, store, ann, name, 0, 4096), Err(Status::NotFound), "MAP {name}");
        }
        // Nor by "." or "..", which the client works out (J62).
        for name in ["home/ann/../bob/notes", "home/./bob/notes", "home/ann/./mine", "..", "home/ann/.."] {
            assert_eq!(read(nodes, store, ann, name), Err(Status::BadName), "{name}");
            assert_eq!(write(nodes, store, ann, name, b"x"), Status::BadName, "{name}");
        }
        assert_eq!(ask(nodes, store, ann, protocol::RENAME, "home/ann/mine", 0, b"home/ann/../bob/x").0, Status::BadName);
        // Nothing reaches out of the home by a second name or a rename.
        assert_eq!(ask(nodes, store, ann, protocol::LINK, "etc/hosts", 0, b"home/ann/hosts").0, Status::ReadOnly, "a writable name for a read-only file");
        assert_eq!(ask(nodes, store, ann, protocol::LINK, "home/ann/mine", 0, b"home/bob/mine").0, Status::NotFound);
        assert_eq!(ask(nodes, store, ann, protocol::LINK, "home/ann/mine", 0, b"etc/mine").0, Status::ReadOnly);
        assert_eq!(ask(nodes, store, ann, protocol::RENAME, "home/ann/mine", 0, b"home/bob/mine").0, Status::NotFound);
        assert_eq!(ask(nodes, store, ann, protocol::RENAME, "home/ann/mine", 0, b"etc/mine").0, Status::ReadOnly);
        assert_eq!(ask(nodes, store, ann, protocol::RENAME, "home/bob/notes", 0, b"home/ann/notes").0, Status::NotFound);
        assert_eq!(ask(nodes, store, ann, protocol::LINK, "home/ann/mine", 0, b"home/ann/again").0, Status::Ok, "inside the home, it may");
        // The service is not stopped through a view.
        assert_eq!(ask(nodes, store, ann, protocol::CRASH, "home/ann/mine", 0, &[]).0, Status::NotPermitted);
        assert_eq!(ask(nodes, store, ann, protocol::STALL, "home/ann/mine", 0, &[]).0, Status::NotPermitted);
        // Nor the block cache, which serves everyone, emptied (fs-cache-2).
        assert_eq!(ask(nodes, store, ann, protocol::DROP_CACHE, "", 0, &[]).0, Status::NotPermitted);
        // Nor the volume's indexes changed through one, even from a path
        // in the home: an index is everyone's (escape-files-1).
        let int32 = u64::from(taajfs::format::attribute_type::INT32);
        assert_eq!(ask(nodes, store, ann, protocol::MKINDEX, "home/ann", int32, b"rating").0, Status::NotPermitted);
        assert_eq!(ask(nodes, store, ann, protocol::RMINDEX, "home/ann/mine", int32, b"rating").0, Status::NotPermitted);
        // Nor the whole free space written over by a wiped removal
        // (k184-wipe-1): her file stays.
        assert_eq!(ask(nodes, store, ann, protocol::REMOVE, "home/ann/again", protocol::REMOVE_WIPED, &[]).0, Status::NotPermitted);
        assert_eq!(read(nodes, store, ROOT, "home/ann/again").map(|_| ()), Ok(()));
        // Bob's things are as they were.
        assert_eq!(read(nodes, store, ROOT, "home/bob/notes"), Ok(b"bob's".to_vec()));
        assert_eq!(read(nodes, store, ROOT, "etc/hosts"), Ok(b"hosts".to_vec()));
    }

    #[test]
    fn a_view_lists_and_finds_only_what_it_shows() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", false);
        assert_eq!(listed(nodes, store, ann, "home"), ["ann"], "paged one at a time, numbered among what it shows");
        assert_eq!(listed(nodes, store, ann, "etc"), ["hosts"]);
        assert!(!listed(nodes, store, ann, "").contains(&String::from(REMOVED)));
        // A directory opened through it keeps it.
        let home = open_node(nodes, store, ann, "home", open::DIRECTORY | open::READ).unwrap();
        assert_eq!(listed(nodes, store, home, ""), ["ann"]);
        assert_eq!(read(nodes, store, home, "bob/notes"), Err(Status::NotFound));
        assert_eq!(read(nodes, store, home, "ann/mine"), Ok(b"ann's".to_vec()));
        // The view for reading changes nothing, not even in the home.
        assert_eq!(write(nodes, store, ann, "home/ann/mine", b"x"), Status::ReadOnly);
        assert_eq!(open_node(nodes, store, ann, "home/ann/mine", open::READ | open::WRITE), Err(Status::ReadOnly));
        // A query finds only its own (J113).
        use taajfs::format::attribute_type::INT32;
        use taajfs::format::Attribute;
        for path in ["home/ann/mine", "home/bob/notes", "etc/users"] {
            store.set_attribute(path, Attribute::new("rating", INT32, &5i32.to_le_bytes())).unwrap();
        }
        store.make_index("rating", INT32).unwrap();
        let found = |nodes: &mut Nodes, store: &mut DiskStore<MemDevice>, id, dir: &str| {
            let (status, payload) = ask(nodes, store, id, protocol::QUERY, dir, 0, b"rating > 3");
            assert_eq!(status, Status::Ok);
            protocol::query_entries(&payload).map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(found(nodes, store, ROOT, "").len(), 3, "the root sees all three");
        assert_eq!(found(nodes, store, ann, ""), ["home/ann/mine"]);
        assert_eq!(found(nodes, store, ann, "home"), ["ann/mine"]);
        assert_eq!(found(nodes, store, home, ""), ["ann/mine"]);
        // And a live one.
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op: protocol::LIVE, name: "", number: 0, data: b"rating > 3" }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        let live = nodes.live(store, ann, &message[..n], &mut reply).1.unwrap();
        assert_eq!(live.matches.iter().collect::<Vec<_>>(), ["home/ann/mine"]);
        let again = crate::live::Live::restore(store, &live.to_bytes()).unwrap().unwrap();
        assert_eq!(again.matches, live.matches, "kept in the hold with its view");
        assert_eq!(again.view.as_deref().map(View::describe), Some("home/ann"));
        assert!(!live.moves);
        // LIVE_MOVES (live-links-1): kept in the hold too; a bit no
        // service knows refused.
        let n = Request { op: protocol::LIVE, name: "", number: protocol::LIVE_MOVES, data: b"rating > 3" }.encode(&mut message).unwrap();
        let live = nodes.live(store, ann, &message[..n], &mut reply).1.unwrap();
        assert!(live.moves);
        let again = crate::live::Live::restore(store, &live.to_bytes()).unwrap().unwrap();
        assert!(again.moves && again.view.is_some());
        let n = Request { op: protocol::LIVE, name: "", number: 2, data: b"rating > 3" }.encode(&mut message).unwrap();
        assert!(nodes.live(store, ann, &message[..n], &mut reply).1.is_none());
        assert_eq!(reply[0], Status::BadRequest as u8);
    }

    #[test]
    fn a_view_follows_no_link_out_of_it() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        // Ann's own links, to Bob's file, by a relative and a whole path.
        assert_eq!(ask(nodes, store, ann, protocol::SYMLINK, "home/ann/rel", 0, b"../bob/notes").0, Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::SYMLINK, "home/ann/abs", 0, b"/home/bob").0, Status::Ok);
        // The service does not follow them: it says where they point, and
        // the client sends that path - which is not there for the view.
        assert_eq!(ask(nodes, store, ann, protocol::READ, "home/ann/rel", 0, &[]).0, Status::Link);
        assert_eq!(ask(nodes, store, ann, protocol::READ, "home/ann/abs/notes", 0, &[]).0, Status::Link);
        assert_eq!(open_node(nodes, store, ann, "home/ann/abs/notes", open::READ), Err(Status::Link));
        assert_eq!(read(nodes, store, ann, "home/bob/notes"), Err(Status::NotFound), "where the client goes next");
        // A link in Bob's home is not even told of.
        assert_eq!(ask(nodes, store, ROOT, protocol::SYMLINK, "home/bob/way", 0, b"/etc/users").0, Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::READ, "home/bob/way", 0, &[]).0, Status::NotFound);
        assert_eq!(ask(nodes, store, ann, protocol::READLINK, "home/bob/way", 0, &[]).0, Status::NotFound);
        // A link of the system's to a private file, read through the view.
        assert_eq!(ask(nodes, store, ROOT, protocol::SYMLINK, "etc/pw", 0, b"users").0, Status::Ok);
        assert_eq!(ask(nodes, store, ann, protocol::READ, "etc/pw", 0, &[]).0, Status::Link);
        assert_eq!(read(nodes, store, ann, "etc/users"), Err(Status::NotFound));
        // A hard link made by the root: the view goes by the name used.
        assert_eq!(ask(nodes, store, ROOT, protocol::LINK, "etc/hosts", 0, b"home/ann/hosts").0, Status::Ok);
        assert_eq!(write(nodes, store, ann, "etc/hosts", b"x"), Status::ReadOnly);
        assert_eq!(write(nodes, store, ann, "home/ann/hosts", b"H"), Status::Ok, "the root gave it a name in the home");
    }

    #[test]
    fn a_view_hears_of_changes_only_where_it_sees() {
        use crate::watch::{seen, Watcher};
        let (mut store, mut nodes) = homes();
        let id = view_of(&mut nodes, &mut store, "home/ann", false);
        let view = nodes.view(id).unwrap();
        let made = |path: &str| Change::new(What::Made, path);
        assert_eq!(seen(&view, &made("home/ann/x")), Some(made("home/ann/x")));
        assert_eq!(seen(&view, &made("home/bob/x")), None);
        assert_eq!(seen(&view, &made("home/carl")), None, "a new user's name is not told");
        assert_eq!(seen(&view, &made("etc/users")), None);
        assert_eq!(seen(&view, &Change::renamed("home/ann/x", "home/bob/x")), Some(Change::new(What::Removed, "home/ann/x")), "not where it went");
        assert_eq!(seen(&view, &Change::renamed("home/bob/x", "home/ann/x")), Some(made("home/ann/x")), "nor where it came from");
        assert_eq!(seen(&view, &Change::renamed("home/bob/x", "home/bob/y")), None);
        assert_eq!(seen(&view, &Change::renamed("etc/a", "etc/b")), Some(Change::renamed("etc/a", "etc/b")));
        // Through the service's watch list, with the events a watch hears.
        struct Sink(Vec<Vec<u8>>);
        impl crate::watch::WatchChannels for Sink {
            fn closed(&mut self, _: u64) -> bool { false }
            fn send(&mut self, _: u64, event: &[u8]) -> crate::watch::Sent { self.0.push(event.to_vec()); crate::watch::Sent::Done }
            fn bind(&mut self, _: u64, _: u64) {}
            fn let_go(&mut self, _: u64, _: u64) {}
        }
        let mut sink = Sink(Vec::new());
        let mut watchers = crate::watch::Watchers::new();
        let watcher = Watcher { channel: 1, path: String::from("home"), directory: true, key: 2, overflowed: false, told_overflowed: false, full: false, view: Some(view) };
        let kept = Watcher::restore(&mut store, &watcher.to_bytes(), 1, 2).unwrap();
        assert_eq!(kept.view.as_deref().map(View::describe), Some("home/ann"), "kept in the hold with its view");
        watchers.add(kept, &mut sink);
        watchers.tell(&[made("home/bob"), made("home/ann"), Change::renamed("home/ann", "home/bob")], &mut sink);
        assert_eq!(sink.0, [vec![protocol::event::MADE, b'a', b'n', b'n'], vec![protocol::event::REMOVED, b'a', b'n', b'n']]);
    }

    #[test]
    fn a_view_is_kept_with_its_nodes_in_the_hold() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        let file = open_node(nodes, store, ann, "home/ann/mine", open::READ | open::WRITE).unwrap();
        let dir = open_node(nodes, store, ann, "etc", open::READ | open::DIRECTORY).unwrap();
        let mut again = Nodes::new(store);
        for id in [ann, file, dir] {
            let bytes = nodes.describe(id).unwrap();
            let back = again.restore(store, &bytes).unwrap();
            assert_eq!(again.get(back).unwrap().view.as_deref().map(View::describe), Some("home/ann"), "node {id}");
            assert_eq!(again.get(back).unwrap().path, nodes.get(id).unwrap().path);
        }
        let ann2 = again.restore(store, &nodes.describe(ann).unwrap()).unwrap();
        assert_eq!(read(&mut again, store, ann2, "home/bob/notes"), Err(Status::NotFound), "and still sees no other");
        assert_eq!(write(&mut again, store, ann2, "home/ann/mine", b"x"), Status::Ok);
        assert_eq!(nodes.describe(ROOT), None);
    }

    /// A service started again takes its nodes back as their clients'
    /// (unix-named-2's second review): restored each as a client of its
    /// own, a session with N directories open had N shares of the ports.
    #[test]
    fn a_restored_node_is_still_its_clients() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        let file = open_node(nodes, store, ann, "home/ann/mine", open::READ | open::WRITE).unwrap();
        let dir = open_node(nodes, store, ann, "etc", open::READ | open::DIRECTORY).unwrap();
        let bob = view_of(nodes, store, "home/bob", true);
        let private = twin_of(nodes, store, ROOT).unwrap();
        let from_private = open_node(nodes, store, private, "etc", open::READ | open::DIRECTORY).unwrap();
        // The new service opens one of its own first: a client the old
        // numbers must not be taken for.
        let mut again = Nodes::new(store);
        let first = open_node(&mut again, store, ROOT, "etc", open::READ | open::DIRECTORY).unwrap();
        let mut back = Vec::new();
        for id in [ann, file, dir, bob, private, from_private] {
            let restored = again.restore(store, &nodes.describe(id).unwrap()).unwrap();
            back.push(again.client(restored).unwrap());
        }
        let first = again.client(first).unwrap();
        assert_eq!((back[0], back[1], back[2]), (back[0], back[0], back[0]), "ann's session, one client: {back:?}");
        assert_eq!(back[4], back[5], "the private root and what it opened");
        assert_eq!((back[0] & ROOT_POOL, back[4] & ROOT_POOL), (0, ROOT_POOL), "a twin of a root's mark kept, a session's view has none");
        let mut distinct = alloc::vec![back[0], back[3], back[4], first];
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 4, "{back:?} {first}");
        assert!(back.iter().all(|&client| client > 1));
        // The roots' clients are the roots' (a port bound on one).
        assert_eq!((again.restored_client(ROOT as u64), again.restored_client(ROOT_READ_ONLY as u64)), (0, 1));
        // A record from before clients were kept: a view's nodes by their
        // home, one client; any other, a client of its own.
        let old = |bytes: Vec<u8>| -> Vec<u8> {
            assert_ne!(bytes[3] & CLIENT, 0);
            let mut old = bytes[..4].to_vec();
            old[3] &= !CLIENT;
            old.extend_from_slice(&bytes[12..]);
            old
        };
        let mut third = Nodes::new(store);
        let mut back = Vec::new();
        for id in [ann, file, dir, bob, private, from_private] {
            let restored = third.restore(store, &old(nodes.describe(id).unwrap())).unwrap();
            back.push(third.client(restored).unwrap());
        }
        assert_eq!((back[1], back[2]), (back[0], back[0]), "{back:?}");
        assert!(back[3] != back[0] && back[4] != back[0] && back[4] != back[5], "{back:?}");
    }

    #[test]
    fn a_file_opened_through_a_view_is_the_holders_as_a_descriptor_is() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let ann = view_of(nodes, store, "home/ann", true);
        let file = open_node(nodes, store, ann, "home/ann/mine", open::READ | open::WRITE).unwrap();
        // Moved by the root out of the home, or removed: still the holder's.
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "home/ann/mine", 0, b"home/bob/taken").0, Status::Ok);
        assert_eq!(write(nodes, store, file, "", b"still"), Status::Ok);
        // A directory of the view opened in the home and moved: what is in
        // it is by its path now.
        let d = open_node(nodes, store, ann, "home/ann", open::READ | open::DIRECTORY | open::WRITE).unwrap();
        assert_eq!(ask(nodes, store, d, protocol::CHMOD, "", 0o700, &[]).0, Status::ReadOnly, "the home itself, not through its view");
        assert_eq!(write(nodes, store, d, "made", b"m"), Status::Ok);
        let root_view = view_of(nodes, store, "home/ann", true);
        assert_eq!(ask(nodes, store, root_view, protocol::CHOWN, "", 0, &[]).0, Status::ReadOnly, "the root, through its view");
    }

    #[test]
    fn a_held_record_never_comes_back_as_a_view_of_more() {
        // TheJat-WSL's probe (mail 164): path "", a 0, home "" - and the
        // other ways a record may be cut or damaged.
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        let dir = Kind::Directory as u8;
        for bad in [
            &[dir, 0, 0, VIEWED, 0][..],                      // home ""
            &[dir, 0, 0, 0, 0],                               // a home with no flag: home ""
            &[dir, 0, 0, VIEWED],                             // the flag, cut before the home
            b"\x01\x00\x00\x02home/ann",                      // the flag, no 0 byte
            b"\x01\x00\x00\x00\x00home/ann",                  // a home, no flag
            b"\x01\x00\x00\x02\x00home",                      // no user
            b"\x01\x00\x00\x02\x00home/ann/x",
            b"\x01\x00\x00\x02\x00home/Ann",
            b"\x01\x00\x00\x02\x00etc",
            b"\x01\x00\x00\x06\x00home/ann",                  // a flag no record has
        ] {
            assert_eq!(nodes.restore(store, bad), None, "{bad:?}");
        }
        let good = b"\x01\x00\x00\x02\x00home/ann";
        let back = nodes.restore(store, good).unwrap();
        assert!(!nodes.view(back).unwrap().visible("home/bob/notes"));
        // A watch's and a live query's records the same.
        use crate::watch::Watcher;
        for bad in [&b"\x03\x00"[..], b"\x01home\x00", b"\x03home\x00home/Ann", b"\x03home", b"\x01home\x00home/ann", b"\x05home"] {
            assert!(Watcher::restore(store, bad, 1, 1).is_none(), "{bad:?}");
        }
        assert!(Watcher::restore(store, b"\x03home\x00home/ann", 1, 1).is_some_and(|w| w.view.is_some() && w.directory));
        for bad in [&b"\xffhome\x00\x00rating > 3"[..], b"\xff\x00\x00rating > 3"] {
            assert!(crate::live::Live::restore(store, bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_view_does_not_count_the_users() {
        let (mut store, mut nodes) = homes();
        let (store, nodes) = (&mut store, &mut nodes);
        for n in 0..5 {
            store.make_directory(&alloc::format!("home/u{n}")).unwrap();
        }
        let ann = view_of(nodes, store, "home/ann", true);
        let size = |payload: &[u8]| u64::from_le_bytes(payload[..8].try_into().unwrap());
        let (status, root_says) = ask(nodes, store, ROOT, protocol::STAT, "home", 0, &[]);
        assert_eq!(status, Status::Ok);
        let (status, view_says) = ask(nodes, store, ann, protocol::STAT, "home", 0, &[]);
        assert_eq!(status, Status::Ok);
        assert_eq!(size(&view_says), 0, "the root says {}", size(&root_says));
        assert_eq!(view_says[8], Kind::Directory as u8);
        // Listed at the root, nor in an OPEN's or a WATCH's answer.
        let (_, listing) = ask(nodes, store, ann, protocol::LIST, "", 0, &[]);
        for (name, kind, size) in protocol::entries(&listing) {
            if kind == Kind::Directory {
                assert_eq!(size, 0, "{name}");
            }
        }
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let n = Request::new(protocol::OPEN, "home", open::DIRECTORY | open::READ).encode(&mut message).unwrap();
        assert!(nodes.open(store, ann, &message[..n], &mut reply).1.is_some());
        assert_eq!(size(&reply[1..]), 0);
        let n = Request::new(protocol::WATCH, "home", 0).encode(&mut message).unwrap();
        assert!(nodes.watch(store, ann, &message[..n], &mut reply).1.is_some());
        assert_eq!(size(&reply[1..]), 0);
        // Its own home's, and the files', it is told.
        let (_, mine) = ask(nodes, store, ann, protocol::STAT, "home/ann/mine", 0, &[]);
        assert_eq!(size(&mine), 5);
    }

    /// hold-rekeep-1: what a request moved is noted - a file renamed, the
    /// nodes under a directory renamed, an open file removed or replaced -
    /// and nothing else: not a node elsewhere, not a remove of a file
    /// nobody has open, not a refused rename; and only once tracked.
    #[test]
    fn only_the_nodes_a_request_moves_are_noted() {
        let mut store = RamStore::new();
        let store = &mut store;
        let mut nodes = Nodes::new(store);
        let nodes = &mut nodes;
        for dir in ["d", "d/sub", "other"] {
            assert_eq!(ask(nodes, store, ROOT, protocol::MKDIR, dir, 0, &[]).0, Status::Ok);
        }
        for file in ["d/a", "d/sub/b", "other/c", "other/closed", "dx"] {
            assert_eq!(write(nodes, store, ROOT, file, b"x"), Status::Ok);
        }
        let d = open_node(nodes, store, ROOT, "d", open::READ | open::DIRECTORY).unwrap();
        let a = open_node(nodes, store, ROOT, "d/a", open::READ).unwrap();
        let b = open_node(nodes, store, ROOT, "d/sub/b", open::READ).unwrap();
        let c = open_node(nodes, store, ROOT, "other/c", open::READ).unwrap();
        let dx = open_node(nodes, store, ROOT, "dx", open::READ).unwrap();
        // Not tracked: nothing noted, nothing kept to grow.
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "other/c", 0, b"other/c2").0, Status::Ok);
        assert!(nodes.take_moved().is_empty());
        assert!(nodes.moved.is_none());
        nodes.track_moves();
        // A directory renamed: it and what is open under it, not "dx"
        // (a name that begins the same) nor "other".
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "d", 0, b"e").0, Status::Ok);
        let mut want = vec![d, a, b];
        want.sort_unstable();
        assert_eq!(nodes.take_moved(), want);
        assert!(nodes.take_moved().is_empty(), "taken once");
        // A remove of a file nobody has open, a read, a refused rename:
        // nothing moved.
        assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "other/closed", 0, &[]).0, Status::Ok);
        assert_eq!(read(nodes, store, ROOT, "e/a"), Ok(b"x".to_vec()));
        assert_ne!(ask(nodes, store, ROOT, protocol::RENAME, "nothing", 0, b"e/n").0, Status::Ok);
        assert!(nodes.take_moved().is_empty());
        // An open file removed: set aside, its node moved.
        assert_eq!(ask(nodes, store, ROOT, protocol::REMOVE, "e/sub/b", 0, &[]).0, Status::Ok);
        assert_eq!(nodes.take_moved(), vec![b]);
        assert!(nodes.get(b).unwrap().removed);
        // An open file replaced by a rename: the replaced one set aside,
        // the renamed one moved - both noted.
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "dx", 0, b"other/c2").0, Status::Ok);
        let mut want = vec![c, dx];
        want.sort_unstable();
        assert_eq!(nodes.take_moved(), want);
        assert!(nodes.get(c).unwrap().removed);
        assert_eq!(nodes.get(dx).unwrap().path, "other/c2");
        // Several requests before one take: each node once.
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "e/a", 0, b"e/a2").0, Status::Ok);
        assert_eq!(ask(nodes, store, ROOT, protocol::RENAME, "e/a2", 0, b"e/a3").0, Status::Ok);
        assert_eq!(nodes.take_moved(), vec![a]);
        // What is noted is what describe now says.
        assert!(nodes.describe(a).unwrap().ends_with(b"e/a3"));
    }
}
