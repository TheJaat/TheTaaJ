//! The file service's logic: the protocol, and the stores behind it.
//!
//! All pure logic, tested here on the host:
//!
//!   - the protocol: how a request and its reply are laid out in a
//!     channel message. Clients and the `fs` service both use it, so
//!     they cannot disagree about it.
//!   - `Store`: what the service needs from wherever files are kept, and
//!     `serve`, which turns one request message into one reply message
//!     by calling it.
//!   - two stores: `RamStore`, files in memory that vanish with the
//!     service, and `DiskStore`, a TaajFS volume on a block device,
//!     where every change is committed - copy-on-write - before the
//!     reply goes out, but plain writes, which the service holds for a
//!     commit of their own within 50 ms (`writeback`, write-batch-1).
//!
//! The service itself (user/src/bin/fs.rs) only moves messages between
//! a channel and `serve`.
//!
//! What a request names is a path: names separated by '/', from the
//! directory the channel it came on stands for. On the service's own
//! request channels that is the root - "docs/notes/today". A client can
//! also OPEN a file or a directory: it gets a channel of its own to it
//! (`nodes`), which speaks this same protocol - a file's with no name
//! at all, a directory's with names taken from there - and which follows
//! the file through a rename or a removal. There is still no "current
//! directory" here: that belongs to whoever types paths.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod changes;
pub mod dev;
pub mod disk;
pub mod exfat;
pub mod ext4;
#[cfg(test)]
mod long_names;
pub mod ntfs;
pub mod fat;
pub mod here;
pub mod held;
pub mod live;
pub mod locks;
pub mod mapcache;
pub mod resend;
pub mod shared;
pub mod shm;
pub mod sockets;
pub mod mounts;
pub mod nodes;
pub mod packages;
pub mod pagerhold;
pub mod path;
pub mod power;
pub mod proc;
pub mod lost;
pub mod view;
pub mod ram;
pub mod rings;
pub mod save;
pub mod unlock;
pub mod watch;
pub mod intent;
pub mod writeback;

pub use dev::DevStore;
pub use disk::DiskStore;
pub use exfat::ExFatStore;
pub use ext4::Ext4Store;
pub use ntfs::NtfsStore;
pub use fat::FatStore;
pub use proc::ProcStore;
pub use nodes::{NodeId, Nodes, Opened};
pub use packages::PackageStore;
pub use lost::LostStore;
pub use ram::RamStore;

/// The protocol: one request per message, one reply per request.
///
/// A request:   [op: u8] [path length: u16 LE] [path] [number: u64 LE] [data]
/// A reply:     [status: u8] [payload]
///
/// That is version 2 of the protocol (J118, names255-2). Version 1 said
/// a path's length in one byte, and numbered its requests from 1; version
/// 2 numbers them from LONG + 1, so a request of version 1 is never read
/// as one of 2 - it is answered OldProtocol, and nothing else is done.
///
/// `number` is an offset, a length or an index, depending on `op`. Each
/// request carries a channel end for its reply as its one handle, so a
/// client waiting for an answer from a service that crashed hears
/// PeerClosed - the reply end died with the service - and does not wait
/// forever.
pub mod protocol {
    pub const MESSAGE_MAX: usize = abi::MESSAGE_MAX as usize;

    /// The protocol's version (idl/files.idl): what VERSION is answered.
    /// 3 (k264-3): STAT's answer says which file it is (`file`), LIST
    /// may say it of each entry (`LIST_IDS`), OPEN takes NOFOLLOW and
    /// answers IsLink. Each is an addition a version 2 client never asks
    /// for or reads past, so it is served as before.
    pub const VERSION: u16 = 3;
    /// VERSION (op 0, every protocol's - K153): the client's version, a
    /// u16, in `number`; answered with the service's, the same way.
    pub const VERSION_OP: u8 = 0;
    /// Version 2's requests are numbered from here on: a first byte of 1
    /// to LONG is a request of version 1, whose path's length was one
    /// byte (`old_form`).
    pub const LONG: u8 = 64;

    /// Whether `message` is a request of the protocol's version 1.
    pub fn old_form(message: &[u8]) -> bool {
        message.first().is_some_and(|&op| (1..=LONG).contains(&op))
    }

    /// What is in the directory the path names ("" is the root), from
    /// the `number`th entry on: payload is entries of
    /// [name length: u8] [name] [kind: u8] [size: u64 LE], as many as
    /// fit. An empty payload means there are no more. With `data`
    /// LIST_IDS (version 3) each entry is followed by the file it names
    /// (u64 LE, as STAT's `file`), and the payload starts with a 0 byte -
    /// no name is empty, so the client tells the two layouts apart, and
    /// a service that does not know LIST_IDS (it ignores LIST's data)
    /// is read as before.
    pub const LIST: u8 = LONG + 1;
    /// LIST's `data`, one byte: each entry's file too.
    pub const LIST_IDS: u8 = 1;
    /// Up to READ_MAX bytes from `number` (an offset). Fewer than asked
    /// for means the end of the file.
    pub const READ: u8 = LONG + 2;
    /// Writes the data at `number` (an offset, or APPEND), creating the
    /// file if needed. Payload: the new size, u64 LE - and from fs-meta-1
    /// on, after it, the rest of the file's STAT answer as it is after
    /// the write (the whole is a STAT payload, whose first word is the
    /// size): a writer keeps it as its answer to a STAT of the file.
    pub const WRITE: u8 = LONG + 3;
    /// Sets the size to `number`, creating the file if needed; growing
    /// fills with zeros.
    pub const TRUNCATE: u8 = LONG + 4;
    pub const REMOVE: u8 = LONG + 5;
    /// Payload: the size, u64 LE, then the kind, u8, then the change
    /// stamp, u64 LE: of two files, the one changed later has the higher
    /// stamp (0: not since stamping began, and always for a directory);
    /// then the time of that change, u64 LE, in nanoseconds since 1970
    /// (0: not known - a directory, a file not changed since times
    /// began (TaajFS version 6), the memory store). 25 bytes in all; an
    /// older service sends the first 17.
    pub const STAT: u8 = LONG + 6;
    /// STAT's number for an fsync, or msync(MS_SYNC), of an open file
    /// (j79-shared-1): answered DiskError, unserved, if a page of a
    /// shared mapping of the file could not be written to it since the
    /// last one asked - Linux's write-back error, told once. A service
    /// that knows none answers it as any STAT (2 is not STAT_FOLLOW: a
    /// link the name ends in is not followed - an open file's own
    /// channel names nothing).
    pub const STAT_SYNC: u64 = 2;
    /// A test of what happens when the service stops answering: it
    /// answers this, then does nothing for `number` ticks (at most
    /// STALL_MAX). Only for clients that may change files - they can
    /// keep the service busy as long by other means. The service loop
    /// acts on it; `serve` only checks it.
    pub const STALL: u8 = LONG + 7;
    /// What this channel allows. Payload: one byte, 1 if it is
    /// read-only, 0 if files can be changed through it. With number
    /// ACCESS_VIEW, asked of the channel itself (no name), a second
    /// byte: 1 if the channel is a user's view (K108), then the view's
    /// home ("home/NAME"); 0 if not. A service that answers one byte
    /// does not tell: the asker takes it for no view.
    pub const ACCESS: u8 = LONG + 8;
    /// ACCESS's number asking whose view a channel is (publishers-1):
    /// the one answer a session cannot make up - the file service keeps
    /// the view with the channel - where a listing of /home was only a
    /// guess (a whole disk with one home listed one home too).
    pub const ACCESS_VIEW: u64 = 1;

    /// Makes an empty directory. The directory it goes in must exist.
    pub const MKDIR: u8 = LONG + 9;

    /// Gives what the path names a new path instead: the data is the
    /// new path. A new name, a new directory, or both; a file, or a
    /// directory with everything in it. Nothing is copied. What the new
    /// path names already is replaced, as POSIX's rename does - a file
    /// by a file, an empty directory by a directory - in one step; other
    /// pairs are refused (IsDirectory, NotDirectory, NotEmpty).
    pub const RENAME: u8 = LONG + 10;
    /// Fills the memory object that comes with the request - its second
    /// handle, after the reply channel - with the file's bytes from
    /// `number` (an offset) on, at the same offset in the object: up to
    /// READ_INTO_MAX of them, the end of the object or the end of the
    /// file. Payload: how many, u64 LE. For reading a big file - a
    /// program - in a few exchanges instead of one per READ_MAX bytes.
    pub const READ_INTO: u8 = LONG + 11;
    /// The most one READ_INTO reads: 4 MiB. The service does nothing
    /// else meanwhile, and init stops a service that does not answer it
    /// for 4 seconds: llc's 34 MB at once took longer than that, in
    /// QEMU without hardware help. 4 MiB takes about half a second.
    pub const READ_INTO_MAX: usize = 4 << 20;

    /// Marks the file changed now - a new, higher stamp (STAT) - and
    /// changes nothing in it, as `touch` does.
    pub const TOUCH: u8 = LONG + 12;
    /// STREAM_OUT name, number: a file as a program's output. The
    /// request carries, after its reply channel, one end of a channel:
    /// every stream DATA message that arrives on it is added to the end
    /// of the file, until the other end is closed. `number` 0 empties
    /// the file first (`>`), 1 keeps it (`>>`); either makes it if it is
    /// not there. A change, so refused on the read-only channel.
    pub const STREAM_OUT: u8 = LONG + 13;
    /// STREAM_IN name, number: a file as a program's input. As
    /// STREAM_OUT, but the service sends the file's bytes, from offset
    /// `number`, as DATA messages on the channel, and closes it at the
    /// end (`<`). Allowed on either channel.
    pub const STREAM_IN: u8 = LONG + 14;
    /// Most streams the service keeps open at once.
    pub const STREAMS_MAX: usize = 16;
    /// WRITE_FROM name, number: writes bytes that come in the memory
    /// object with the request - its second handle, after the reply
    /// channel - at `number` (an offset, or APPEND), creating the file
    /// if needed: one change, one commit, for up to WRITE_FROM_MAX bytes,
    /// where WRITE carries at most a message's worth. The data field is
    /// where they are in the object and how many: [from: u64 LE]
    /// [length: u64 LE]. Payload: the new size, u64 LE, as WRITE's.
    pub const WRITE_FROM: u8 = LONG + 15;
    /// The most one WRITE_FROM writes: 1 MiB. As READ_INTO_MAX, small
    /// enough that the service answers everyone else soon enough; and
    /// a write is slower than a read - every block goes to the disk.
    pub const WRITE_FROM_MAX: usize = 1 << 20;

    /// OPEN name, number: the file or directory `name` names, as a
    /// channel of its own. The request carries, after its reply channel,
    /// one end of a new channel: the service keeps it, and every request
    /// that comes on it is about what was opened (`nodes`). `number` is
    /// a set of `open` flags. Payload: STAT's, of what was opened.
    pub const OPEN: u8 = LONG + 16;
    /// What OPEN's `number` may say.
    pub mod open {
        /// To read. An open without WRITE reads whether or not it says
        /// so. A file opened with WRITE and without READ is written only
        /// (k275-chooser-1): its channel refuses what would give the
        /// file's bytes - READ, READ_INTO, READ_INTO_AT, MAP, STREAM_IN -
        /// with NotPermitted, and an OPEN on it that would read, as C's
        /// O_WRONLY; STAT and the attributes are still answered, as
        /// fstat and fgetxattr are on O_WRONLY. (A directory is always
        /// read.)
        pub const READ: u64 = 1;
        /// To change: a file's bytes, or what is in a directory. Refused
        /// on a channel that is for reading only.
        pub const WRITE: u64 = 2;
        /// It must be a directory; without this, a directory is refused
        /// (IsDirectory), as C's open does.
        pub const DIRECTORY: u64 = 4;
        /// Made if it is not there: an empty file. Needs a channel that
        /// may change files.
        pub const CREATE: u64 = 8;
        /// With CREATE: refused (Exists) if it is there already.
        pub const EXCLUSIVE: u64 = 16;
        /// With WRITE: a file is emptied.
        pub const TRUNCATE: u64 = 32;
        /// With DIRECTORY, on the root's channel for changing files only:
        /// the root as the user whose home the name is ("home/NAME") sees
        /// it - their home, the system read-only, other homes and the
        /// paths in etc/private not there (K108, `view`). With WRITE the
        /// channel changes files in the home; without, it only reads.
        pub const VIEW: u64 = 64;
        /// A symbolic link as the last name is not followed: the open is
        /// refused IsLink (C's O_NOFOLLOW, ELOOP), in the same request
        /// that would open what is there - so no link can be put there
        /// between a look and the open (k264-3). Links on the way to it
        /// are followed, as without it. A version 2 service refuses the
        /// flag (BadRequest): the client may then look first itself.
        pub const NOFOLLOW: u64 = 128;
        /// Every flag there is; others are a bad request.
        pub const ALL: u64 = READ | WRITE | DIRECTORY | CREATE | EXCLUSIVE | TRUNCATE | VIEW | NOFOLLOW | FIRST;
        /// The client will ask the opened channel some requests marked
        /// `protocol::HERE`, to be answered on that channel itself
        /// (j115-13). Not about what is opened, so not in ALL: only the
        /// request loop that answers in place (user/src/bin/common/
        /// serve.rs) takes it off before the open is served
        /// (`take_open_here`). Anything else that serves OPEN refuses it
        /// (BadRequest) - as every service from before does - and so a
        /// client learns, from the open itself, whether the service may
        /// be asked that way.
        pub const HERE: u64 = 256;
        /// With the name "" and no other flag but HERE (j115-13): a
        /// second channel to the directory the request came on, the
        /// same in every way - its path, what it allows, the user's view
        /// it sees through - so the client can ask path requests on a
        /// channel of its own, answered in place, as it would ask them
        /// on this one (`Nodes::twin`). Not in ALL: only the request loop
        /// that answers in place takes it, anything else refuses it
        /// (BadRequest) and the client goes on asking here.
        pub const TWIN: u64 = 512;
        /// With TWIN (unix-named-2's fourth review): the twin is for a
        /// program's named sockets' requests (SOCK_BIND, SOCK_CONNECT),
        /// which have no other channel to go on - the root's own would
        /// count them against every root holder. Not a saving of time,
        /// so not held to TWIN's three quarters of the open-files table:
        /// refused Busy only where an open is, at OPEN_MAX. Not in ALL.
        pub const SOCKETS: u64 = 1024;
        /// The answer carries, after the STAT, the whole file if it is a
        /// plain file of at most FIRST_MAX bytes opened only to read, not
        /// through a user's view (fs-meta-1): nothing more otherwise. A
        /// client whose kept answers (J115) say the file is unchanged
        /// reads from it with no message. A service from before refuses
        /// the flag (BadRequest), and is asked again without it.
        pub const FIRST: u64 = 2048;
        /// The most bytes FIRST carries: a page.
        pub const FIRST_MAX: u64 = 4096;
    }

    /// A request's first byte with this bit set (j115-13): answer it on
    /// the channel it came on, not on an answer channel it carries - it
    /// carries none, its handles are the request's own (OPEN's node, a
    /// READ_INTO's memory). No op reaches 128, so the bit is never part
    /// of one. A service takes such a request only on an open file's or
    /// directory's channel - one client's, made by the client for the
    /// OPEN - never on a channel many share, where the answer would go
    /// to whoever receives next; and a client sends one only on a
    /// channel opened with open::HERE, which the service accepted.
    pub const HERE: u8 = 0x80;

    /// Marks the encoded request `message` to be answered in place.
    pub fn mark_here(message: &mut [u8]) {
        if let Some(op) = message.first_mut() {
            *op |= HERE;
        }
    }

    /// Whether the request `message` is marked to be answered in place;
    /// the mark is taken off, leaving the request as it would be sent
    /// the old way.
    pub fn take_here(message: &mut [u8]) -> bool {
        match message.first_mut() {
            Some(op) if *op & HERE != 0 => {
                *op &= !HERE;
                true
            }
            _ => false,
        }
    }

    /// Whether the OPEN `message` asks open::HERE; the flag is taken off
    /// its `number`, so what serves the open sees only the flags about
    /// what is opened. A message that is not an OPEN, or not a request,
    /// is left as it is (false).
    pub fn take_open_here(message: &mut [u8]) -> bool {
        let Some(request) = Request::decode(message).filter(|request| request.op == OPEN) else {
            return false;
        };
        if request.number & open::HERE == 0 {
            return false;
        }
        // The number is after the op, the name's length and the name.
        let at = 3 + request.name.len();
        let number = request.number & !open::HERE;
        message[at..at + 8].copy_from_slice(&number.to_le_bytes());
        true
    }
    /// Most files and directories one service keeps open at once, for all
    /// its clients together. Each is a channel the service waits on,
    /// through one port (K?-port, TheTaaJ ipc-2): the limit is the
    /// service's handles (abi::HANDLES_MAX, 1024), with room left for its
    /// streams, watches and the rest. 200 until then, all in one
    /// object_wait.
    pub const OPEN_MAX: usize = 768;

    /// WATCH name: tell me when `name` changes (J69). The request carries,
    /// after its reply channel, one end of a new channel: the service
    /// keeps it, and sends an event on it after each change that touches
    /// what was watched - a file: its bytes or its time changed, it was
    /// removed, renamed, or something new took its name; a directory:
    /// a name made, changed, removed or renamed in it, or the directory
    /// itself removed or renamed. Only changes the service made, and on
    /// the disk: events go out after the commit, with the answers.
    /// Closing the channel ends the watch. Payload: STAT's, of what is
    /// watched.
    pub const WATCH: u8 = LONG + 17;
    /// Most watches one service keeps at once.
    pub const WATCHES_MAX: usize = 16;

    /// Sets what may be done with what the path names: `number` is the
    /// mode (0o7777 at most; TaajFS version 8, J76). Kept, not enforced:
    /// that waits for users (K108). A store that keeps no modes (memory,
    /// /dev) says yes and forgets.
    pub const CHMOD: u8 = LONG + 18;
    /// Sets who owns it: `number` is the owner, and the group above 32
    /// bits.
    pub const CHOWN: u8 = LONG + 19;
    /// Sets its times: the data is the time it was last read, then the
    /// time it last changed, u64 LE each, nanoseconds since 1970;
    /// TIME_LEAVE for one not to change.
    pub const UTIMES: u8 = LONG + 20;
    pub const TIME_LEAVE: u64 = u64::MAX;
    /// Makes a symbolic link (J77): the path names the link, the data is
    /// what it points to - any bytes, 1 to SYMLINK_MAX of them, looked
    /// at only when the link is followed.
    pub const SYMLINK: u8 = LONG + 21;
    pub const SYMLINK_MAX: usize = 1024;
    /// What the symbolic link the path names points to. Payload: those
    /// bytes. BadRequest if it is not a link.
    pub const READLINK: u8 = LONG + 22;
    /// A test of K148 (a request that crashes the service): the service
    /// dies serving it, unanswered. Only for clients that may change
    /// files, as STALL. The service loop acts on it; `serve` only checks
    /// it. The third time it is refused: Status::Poisoned.
    pub const CRASH: u8 = LONG + 23;
    /// Gives the file the path names a second name (J109): the second
    /// path travels where a WRITE's data does, as RENAME's. Not a
    /// directory (IsDirectory); not to a name there already (Exists); a
    /// store with no hard links (FAT, files in memory) refuses with
    /// NotPermitted.
    pub const LINK: u8 = LONG + 24;
    /// The file the path names, from `number` (an offset, a multiple of
    /// MAP_ALIGN) for the length the data says (u64 LE, 1 to MAP_MAX), as
    /// a sealed memory object (J79). The data may say a second u64 LE
    /// after the length: MAP_PROGRAM, or 0 (k212-images-2). The reply's
    /// handle may be
    /// mapped - read-only, or copy-on-write - and not changed. Bytes past
    /// the file's end are zeros. The service keeps it while it can, and
    /// gives the same object to everyone who asks for the same bytes of
    /// the same file, unchanged since: their pages are shared. Payload:
    /// how many of the object's bytes are the file's, u64 LE.
    /// NotPermitted where the store keeps no such objects (the client
    /// reads the file itself instead); Busy when the service holds as
    /// much of them as it may.
    pub const MAP: u8 = LONG + 25;
    /// MAP's offsets are multiples of this: the smallest page size
    /// (abi::PAGE_SIZE_MIN), of which every machine's is a multiple. The
    /// object's size is the length rounded up to the service's pages.
    pub const MAP_ALIGN: u64 = 4096;
    /// The most one MAP gives: as READ_INTO_MAX, the most the service
    /// reads before it answers anyone else.
    pub const MAP_MAX: u64 = READ_INTO_MAX as u64;
    /// MAP's flag (the data's second u64): the bytes are a program's image
    /// to be started (k212-images-2, K212), not a file mapped - counted in
    /// a room of the service's that only images may use (serve.rs,
    /// PROGRAM_BUDGET), so many long-running programs do not leave every
    /// mmap Busy, nor fill the room mmaps use. A program may take the
    /// mmaps' room too, as before. Any other bit set is BadRequest.
    pub const MAP_PROGRAM: u64 = 1;
    /// MAP's flag (J29 part 2, J79): a paged object is welcome. For a
    /// file of more than PAGED_MIN bytes, on a store that can hold a
    /// file's old bytes (TaajFS), the answer is then a clean paged object
    /// (`abi::pager::CLEAN`) of the bytes asked for: none read yet - each
    /// page read from the file, by this service, the first time anyone
    /// touches it - and the file as it was when the object was made,
    /// whatever is done to it later, for as long as anyone holds the
    /// object (the service keeps its old blocks meanwhile: a running
    /// program keeps its file's bytes, and a new start gets the new
    /// ones). With it the length may be up to PAGED_MAX, a whole program
    /// in one MAP; without it, or for a smaller file, as before.
    pub const MAP_PAGED: u64 = 2;
    /// MAP's flag (j79-shared-1, J79): the file mapped shared - the answer
    /// is the one object the service keeps of the file for every program
    /// mapping it so (`fileserver::shared`): its pages from the file's
    /// start, as long as the file or the longest mapping asked for, filled
    /// as they are touched, what any mapping writes seen by every other,
    /// by read() and by the file. The mapping is at `number` inside it.
    /// Only on an open file's channel, which holds the object while it is
    /// open (a mapping keeps a descriptor). With MAP_SHARE_WRITE the
    /// handle may map it writable: the channel must be open for writing
    /// (ReadOnly if not). Not with MAP_PROGRAM or MAP_PAGED. The length
    /// may be up to PAGED_MAX. NotPermitted where the store keeps no such
    /// objects (the client copies, as before); Busy past the room the
    /// service gives them. The reply's payload: how many of the
    /// mapping's bytes are the file's, u64 LE.
    pub const MAP_SHARE: u64 = 4;
    /// With MAP_SHARE: the mapping may be written.
    pub const MAP_SHARE_WRITE: u64 = 8;
    /// With MAP_SHARE alone (fs-pages-2): asked for by libc's read() to
    /// copy from, never mapped - a new object for it is refused (Busy)
    /// while fewer than `shared::READ_ONLY_RESERVE` places would be left
    /// for mappings. A service from before refuses it (BadRequest): the
    /// client reads with requests.
    pub const MAP_SHARE_READS: u64 = 16;
    /// The least a file must be, past it, to be answered with a paged
    /// object (MAP_PAGED): more than one MAP of a copy (MAP_MAX). A
    /// smaller file is read whole sooner than its pages are asked for
    /// one by one.
    pub const PAGED_MIN: u64 = MAP_MAX;
    /// The most one MAP_PAGED may ask for: as big as a memory object
    /// may be.
    pub const PAGED_MAX: u64 = 4 << 30;
    /// The attributes of the file the path names (J111): small named,
    /// typed values kept with it. Payload: for each, by name, its name
    /// (u8 length, then the bytes), its type (u32 LE, four letters, as
    /// taajfs::format::attribute_type) and its value's size (u16 LE) -
    /// all of them fit (TaajFS keeps a list's names and heads in 4 KiB,
    /// version 24: only values go past it). A store that keeps none:
    /// none. A directory has them where the store keeps them (TaajFS
    /// version 23, /tmp); the root's at the name "".
    /// TooBig for a value longer than the answer holds: ATTRIBUTE_SENT_MAX
    /// always fits, longer ones (to 64 KiB, written on the host) may not.
    pub const ATTRS: u8 = LONG + 26;
    /// One attribute: the data is its name. Payload: its type (u32 LE),
    /// then its value. NoAttribute if the file has no such one.
    pub const ATTR_READ: u8 = LONG + 27;
    /// Gives the file an attribute, in place of one of the same name:
    /// `number` is its type, the data its name (u8 length, then the
    /// bytes) and then its value (`attribute_data`). TooBig if the
    /// file's attributes would no longer fit, or the request does not
    /// fit a message (any value of ATTRIBUTE_SENT_MAX bytes does);
    /// BadRequest for a value its type does not allow (an INT32 of 3
    /// bytes); NotSupported where the store keeps none.
    pub const ATTR_WRITE: u8 = LONG + 28;
    /// Takes an attribute from the file: the data is its name.
    /// NoAttribute if it had no such one.
    pub const ATTR_REMOVE: u8 = LONG + 29;
    /// The longest attribute name, as TaajFS's.
    pub const ATTR_NAME_MAX: usize = 255;
    /// The longest value ATTR_WRITE and ATTR_READ always carry, whatever
    /// the path and the name (taajfs-attrs-2): 8 KiB, what one message
    /// holds after the longest of both, rounded down. TaajFS keeps values
    /// of up to 64 KiB (version 24); one longer than this is written and
    /// read whole by the volume's own tools (tfstool) until the protocol
    /// carries a value in pieces. libc's XATTR_SIZE_MAX is this.
    pub const ATTRIBUTE_SENT_MAX: usize = 8 << 10;
    const _: () = assert!(HEADER + NAME_MAX + 1 + ATTR_NAME_MAX + ATTRIBUTE_SENT_MAX <= MESSAGE_MAX);
    const _: () = assert!(4 + ATTRIBUTE_SENT_MAX < MESSAGE_MAX);
    /// The files under the directory the path names that match a query
    /// (J112): the data is its text (`MAIL:from == "alice" && rating >
    /// 3`, as taajfs::query). Payload: from the `number`th match on, the
    /// path of each from that directory (u16 LE length, then the bytes),
    /// as many as fit; an empty payload means there are no more. Only
    /// what the directory reaches is found. Answered from the volume's
    /// indexes, never by walking the tree: BadQuery if the text is not a
    /// query, NotIndexed if no index can answer it, NotSupported where
    /// the store keeps none.
    pub const QUERY: u8 = LONG + 30;
    /// The attributes indexed on the volume the path is on. Payload: for
    /// each, its name (u8 length, then the bytes) and the type the index
    /// holds (u32 LE) - the layout of ATTRS without the sizes.
    pub const INDEXES: u8 = LONG + 31;
    /// Indexes an attribute on the volume the path is on: `number` is
    /// its type, the data its name. Exists if it is indexed already;
    /// BadName for `name`, `size` and `modified`, which a query takes
    /// for a file's own; BadRequest for a type with no order (RAW).
    pub const MKINDEX: u8 = LONG + 32;
    /// Drops the index of the attribute the data names; NoAttribute if
    /// there is none.
    pub const RMINDEX: u8 = LONG + 33;

    /// A live query (J113): QUERY's directory and text, with a channel
    /// end for events, as WATCH's. The files that match are told at once
    /// (event::ENTERED each, then CURRENT), and after each commit that
    /// changes what it finds, the differences (ENTERED, LEFT); ENDED if
    /// it cannot be answered any more. Refused as QUERY is; Busy when
    /// the service keeps WATCHES_MAX of them. Closing the channel ends
    /// it. A channel for reading may ask one. Its number is flags:
    /// LIVE_MOVES; any other bit is BadRequest.
    pub const LIVE: u8 = LONG + 34;
    /// LIVE's flag (live-links-1, an addition to version 3): a match
    /// renamed in the directory that still matches is told as one
    /// event::MOVED, not a LEFT and an ENTERED. Without it, as before:
    /// a client of before takes an unknown event for ENDED. A service
    /// of before never read the number, and says LEFT and ENTERED.
    pub const LIVE_MOVES: u64 = 1;
    /// A scrub (J116, copies-2): answered when every metadata block of
    /// the volume has been read with its copy, and the bad one of each
    /// pair written again. Its answer is `scrub_counts`. (LONG + 35 is
    /// left for SPACE, df-1's request.)
    pub const SCRUB: u8 = LONG + 36;
    /// Every free block of the volume the path is on told to its disk
    /// (fstools-1: `fstrim`), but those a tree a crash could come back to
    /// reaches: in steps between other requests, like SCRUB, and answered
    /// when done with how many (a u64). NotSupported for a disk that takes
    /// no discards; Busy while one runs. Only on the root channel that may
    /// change files, as QUOTA_GET, QUOTA_SET and RESIZE.
    pub const TRIM: u8 = LONG + 37;
    /// TRIM's `number` that makes it a wipe (k184-rest-1, K184): every
    /// free block written with zeroes, not told to the disk - what files
    /// removed left, a key file's say, with every older copy copy-on-write
    /// left behind. The tree is committed once more first, so no tree a
    /// crash could come back to still reaches what was removed. Answered
    /// with two u64s - the blocks written, then WIPED - where a trim's
    /// answer is one: a file service from before this would trim instead,
    /// and its one-number answer says so. Not on an encrypted volume
    /// (NotSupported): its free blocks hold only what its key sealed.
    pub const TRIM_ZEROES: u64 = 1;
    /// A wipe's answer's second number (TRIM_ZEROES).
    pub const WIPED: u64 = 0x5749_5045;
    /// REMOVE's `number` (k184-wipe-1, `rm --wipe`): a file removed and
    /// its bytes wiped - for key material only. The removal and a record
    /// that a wipe of the free space is owed go to the disk in one commit
    /// (taajfs's `delete_wiped_begin`); the wipe is then stepped between
    /// requests, and a crash leaves it owed to the next mount. Answered
    /// WIPED (u64) then one of WIPE_OWED, WIPE_STILL_REACHED, WIPE_SEALED:
    /// a file service from before this removes and answers nothing, and
    /// the client says the file was not wiped. Not a directory
    /// (IsDirectory), nor a file open (Busy: its reader keeps its bytes).
    pub const REMOVE_WIPED: u64 = 1;
    /// REMOVE's `number` 2 (fs-meta-1): on the disk before its answer,
    /// as every change but a plain write was - a program's ordering step
    /// (a record removed before what it vouched for, a lock file let
    /// go). Without it, where the file service keeps an intent log, a
    /// removal is held as a write is: answered at once, on the disk at
    /// the next commit (at most 50 ms, or the next fsync or other change),
    /// as POSIX and Linux promise no more of unlink until the
    /// directory's fsync. A file service from before treats it as a plain
    /// removal, committed at once.
    pub const REMOVE_COMMIT: u64 = 2;
    /// REMOVE's `number` bit 4 (fs-small-1): only if `name` is not a
    /// directory - IsDirectory if it is, nothing removed: unlink's
    /// check, made in the same request as the removal, so a directory put
    /// there between a look and the removal is never taken. A symbolic
    /// link is itself, as unlink says. With REMOVE_COMMIT or without; not
    /// with REMOVE_DIRECTORY (BadRequest), nor with REMOVE_WIPED (which
    /// is the number 1 alone, a file only already). A client asks it as
    /// REMOVE_KIND, never on a plain REMOVE: a service from before
    /// ignores the bit there.
    pub const REMOVE_FILE: u64 = 4;
    /// REMOVE's `number` bit 8 (fs-small-1): only if `name` is a
    /// directory - NotDirectory if not, nothing removed: rmdir's check,
    /// as REMOVE_FILE's.
    pub const REMOVE_DIRECTORY: u64 = 8;
    /// REMOVE_KIND (fs-small-1): a REMOVE with REMOVE_FILE or
    /// REMOVE_DIRECTORY in its `number`, as a request of its own, laid
    /// out as REMOVE. A service from before does not know it and refuses
    /// it (BadRequest) - where it would take a REMOVE with either bit as
    /// a plain removal, and remove a directory unlink was asked - so a
    /// client looks and removes the old way there (`remove_kinded`). The
    /// service serves it as that REMOVE (`take_kind`, on receiving it).
    /// Not through a ring (BadRequest there, as any request not listed).
    pub const REMOVE_KIND: u8 = LONG + 58;
    /// A REMOVE_KIND `message` made the REMOVE it asks, in place: its
    /// byte REMOVE's, and - if its `number` is not one kind
    /// (REMOVE_FILE or REMOVE_DIRECTORY), with REMOVE_COMMIT or without,
    /// which is all a REMOVE_KIND may carry - both kinds, which is
    /// refused (BadRequest) rather than removing as something else.
    /// Any other message is left as it is. The service calls it on each
    /// message it receives, after `take_here`: everything after sees a
    /// REMOVE, which every check of a change (read-only channels, views,
    /// the intent log, the changes table) knows.
    pub fn take_kind(message: &mut [u8]) {
        if message.first() != Some(&REMOVE_KIND) {
            return;
        }
        message[0] = REMOVE;
        let Some(&[low, high]) = message.get(1..3) else { return };
        let at = 3 + usize::from(u16::from_le_bytes([low, high]));
        if let Some(bytes) = message.get_mut(at..at + 8) {
            let number = u64::from_le_bytes(bytes.try_into().expect("8 bytes"));
            let kinds = REMOVE_FILE | REMOVE_DIRECTORY;
            if number & kinds == 0 || number & !(kinds | REMOVE_COMMIT) != 0 {
                bytes.copy_from_slice(&(number | kinds).to_le_bytes());
            }
        }
    }
    /// Whether REMOVE's `number` asks the removal held where the service
    /// keeps an intent log (`writeback::judge_logged`): no bit but
    /// REMOVE_FILE or REMOVE_DIRECTORY - not on the disk first
    /// (REMOVE_COMMIT), not wiped (REMOVE_WIPED).
    pub fn remove_held(number: u64) -> bool {
        number & !(REMOVE_FILE | REMOVE_DIRECTORY) == 0
    }
    /// Removed; the wipe owed, under way.
    pub const WIPE_OWED: u8 = 0;
    /// Removed and the wipe owed, but another name of the file or a
    /// snapshot still reaches its bytes: the wipe does not.
    pub const WIPE_STILL_REACHED: u8 = 1;
    /// Removed only: an encrypted volume's free blocks hold only what its
    /// key sealed.
    pub const WIPE_SEALED: u8 = 2;
    /// The quotas (fstools-1): `number` an owner, or ALL_OWNERS. Payload:
    /// a QUOTA_RECORD for it (limits and use, a zero one if it has none),
    /// or one for each owner with a limit or anything charged.
    /// NotSupported where the volume keeps none.
    pub const QUOTA_GET: u8 = LONG + 38;
    /// An owner's limits set (fstools-1): `number` the owner, `data` the
    /// limits in blocks and in files (u64 each, 0 for none). The first
    /// makes the volume keep quotas.
    pub const QUOTA_SET: u8 = LONG + 39;
    /// The volume made bigger, online (fstools-1: `growfs`): to `number`
    /// blocks, or (0) to as many as its disk or partition holds. Payload:
    /// the old count and the new (u64 each). Smaller only when `data` is
    /// RESIZE_SMALLER (shrink-1: `shrinkfs`): what is past the new end
    /// moved below it, a Full if it does not fit. Smaller without it:
    /// BadRequest, as before.
    pub const RESIZE: u8 = LONG + 40;
    /// RESIZE's `data` that lets it make the volume smaller.
    pub const RESIZE_SMALLER: &[u8] = &[1];
    /// The file's whole contents made `data`, the file made if it is not
    /// there (write-whole-1): TRUNCATE to 0 and WRITE at 0, in one request
    /// - so one commit, where the two were two. Answered as WRITE: the
    /// size. Refused as WRITE is: read-only, a directory, a quota, a name
    /// too long. (105 and 106 are locks-1's.)
    pub const WRITE_WHOLE: u8 = LONG + 43;
    /// READ_INTO with the object's place named (cp-big-2): the file's
    /// bytes from `number` into the memory object at `data`'s place -
    /// where, u64 LE, and how many, u64 LE, up to READ_INTO_MAX - as
    /// WRITE_FROM names its. Answered as READ_INTO: how many, fewer at the
    /// end of the file. A place past the object, or longer than
    /// READ_INTO_MAX, is a BadRequest. READ_INTO puts each byte at its own
    /// offset in the object, so a big file read through it needs an object
    /// as big; this one reads it through a window.
    pub const READ_INTO_AT: u8 = LONG + 44;
    /// The volume's snapshots (J114, snap-3), by `number`: SNAP_TAKE,
    /// SNAP_LIST or SNAP_DELETE; `data` the snapshot's name (take,
    /// delete). LIST's payload: each name as a text8 (`text8_list`). Only on
    /// the root channel that may change files, as RESIZE; NotSupported
    /// where the store keeps none.
    pub const SNAPSHOT: u8 = LONG + 45;
    /// The volume's writable clones (snap-3), by `number`: SNAP_TAKE (make
    /// - `data` the snapshot's name and the clone's, a text8 each),
    /// SNAP_LIST, SNAP_DELETE (`data` the clone's name). As SNAPSHOT.
    pub const CLONE: u8 = LONG + 46;
    /// The volume rolled back to a snapshot (snap-3): `data` its name and
    /// the name to keep the live tree by (a text8 each; the second empty:
    /// one from the time), `number` ROLLBACK_NO_KEEP to keep none. The
    /// payload: the kept snapshot's name, empty for none. As SNAPSHOT.
    pub const ROLLBACK: u8 = LONG + 47;
    /// SNAPSHOT's and CLONE's `number`s.
    pub const SNAP_TAKE: u64 = 0;
    pub const SNAP_LIST: u64 = 1;
    pub const SNAP_DELETE: u64 = 2;
    /// SNAP_LIST with when each was taken (j114-rest-1): each record the
    /// time - nanoseconds since 1970, u64 LE, 0 if not known - then the
    /// name as a text8 (`timed_list`). An older service answers it
    /// BadRequest, and SNAP_LIST still answers names alone.
    pub const SNAP_LIST_TIMED: u64 = 3;
    /// ROLLBACK's `number` to keep no snapshot of the live tree.
    pub const ROLLBACK_NO_KEEP: u64 = 1;
    /// Per-user keys (K184, k184-2), by `number`: USER_KEY_ADD (`data` the
    /// user's number, u16 LE, then their 32-byte key - from their key ring,
    /// keyd's VolumeKey; since k184-3 counted, one a session, a second
    /// session's key the same as the first's or Exists), USER_KEY_REMOVE
    /// (`data` the number; the key let go when the last session ends), USER_KEY_SET
    /// (`name` an empty directory, `data` the number; 0 takes its key
    /// away), USER_KEY_VOLUME (the payload: the volume's 16-byte id, which
    /// the user's key is derived for). As SNAPSHOT: only on the root
    /// channel that may change files; NotSupported where the volume has no
    /// per-user keys.
    pub const USER_KEY: u8 = LONG + 49;
    pub const USER_KEY_ADD: u64 = 0;
    pub const USER_KEY_REMOVE: u64 = 1;
    pub const USER_KEY_SET: u64 = 2;
    pub const USER_KEY_VOLUME: u64 = 3;

    /// Shared memory objects by name (J59, POSIX shm_open, shm_unlink and
    /// ftruncate on one), in the file service's /shm: kept in memory
    /// only, the same object for everyone who opens a name. SHM_OPEN's
    /// `number` is SHM_CREATE, SHM_EXCLUSIVE and SHM_WRITE together;
    /// with SHM_CREATE its `data` is the mode (u32 LE). Answered a
    /// Described - and, once the object has a size, the object.
    /// SHM_SIZE's `number` is the size (SHM_SIZE_MAX at most), set once:
    /// a Written and the object. SHM_UNLINK frees the name; the object
    /// stays for whoever holds it.
    pub const SHM_OPEN: u8 = LONG + 50;
    pub const SHM_SIZE: u8 = LONG + 51;
    pub const SHM_UNLINK: u8 = LONG + 52;
    /// A ring for this channel's requests (K251 step 3, k251-rings-1;
    /// `crate::rings`): asked only in place (HERE) on an open file's or
    /// directory's channel - one client's - with one handle, the
    /// service's end of a new channel, the doorbell. Answered Ok with a
    /// memory object of `rings::MEMORY` bytes, the two rings; then the
    /// requests `rings::takes` names may come through it, each served
    /// as on this channel. BadRequest on a root channel or without the
    /// doorbell, Busy past `rings::RINGS_MAX`; a service from before
    /// answers BadRequest too, and the client keeps to messages. (53-54
    /// are unix-named-1's socket requests, 55 left free.)
    pub const RING: u8 = LONG + 56;
    /// What changed where (J115, j115-rest-1; `crate::changes`): asked
    /// only in place (HERE) on an open directory's channel - a client's
    /// private root (open::TWIN) - `name` "", no handle. Answered Ok with
    /// the service's table of changes, a memory object of at least
    /// `changes::BYTES` the client may only map to read: by it the client
    /// knows when an answer to a STAT it kept is still the answer.
    /// NotSupported where the service keeps no table (a view's channel
    /// too: it would tell of changes the view cannot see); a service from
    /// before answers BadRequest. The client then keeps nothing.
    pub const CHANGES: u8 = LONG + 57;

    pub const SHM_CREATE: u64 = 1;
    pub const SHM_EXCLUSIVE: u64 = 2;
    pub const SHM_WRITE: u64 = 4;
    /// The largest shared object: 1 GiB.
    pub const SHM_SIZE_MAX: u64 = 1 << 30;

    /// Named AF_UNIX sockets (unix-named-1; docs/journal's
    /// unix-named-1 says why so). SOCK_BIND makes `name` a socket node
    /// where the channel may make a file (as CREATE: ReadOnly, NotFound,
    /// Exists for any name there): its `number` the socket's type
    /// (SOCK_TYPE_STREAM or SOCK_TYPE_SEQPACKET), its `data` the mode
    /// (u32 LE) and the binder's pid (u32 LE), and after the answer
    /// channel one handle: the listener's port, an end of a channel the
    /// binder keeps the other end of. The service keeps that end, in
    /// memory only, for as long as the node is there and the listener
    /// holds its own; nothing else.
    ///
    /// SOCK_CONNECT reaches the listener at `name`, if the channel may
    /// write the node (as opening it to write would need: ReadOnly,
    /// NotFound): its `number` the type, its `data` the connector's pid
    /// (u32 LE), and after the answer channel one handle - the
    /// connector's end of a new channel, sent on to the listener on its
    /// port (SOCK_CONNECTION). Answered Ok and the listener's pid (u32
    /// LE); Refused for a node that is no socket or whose listener is
    /// gone; WrongType for another type; WouldBlock if the port's queue
    /// is full.
    ///
    /// A pid is what the program's own library said: a claim, never
    /// proof (the kernel does not say who sent a message).
    pub const SOCK_BIND: u8 = LONG + 53;
    pub const SOCK_CONNECT: u8 = LONG + 54;
    /// SOCK_BIND's and SOCK_CONNECT's `number`: C's SOCK_STREAM and
    /// SOCK_SEQPACKET.
    pub const SOCK_TYPE_STREAM: u64 = 1;
    pub const SOCK_TYPE_SEQPACKET: u64 = 5;
    /// The first byte of what a listener's port brings: a connection -
    /// then the connector's pid (u32 LE), and its end as the one handle.
    /// No request of this protocol begins so (unix-named-2; 'C' was
    /// WRITE's byte): 0xFF is HERE with LONG + 63, a number kept for
    /// this and never to be a request's, and not a version 1 request
    /// (`old_form`). A port that is really a channel to a file service
    /// - a binder's trick - is sent no request it would serve.
    pub const SOCK_CONNECTION: u8 = 0xFF;
    /// SOCK_CONNECTION's length.
    pub const SOCK_CONNECTION_BYTES: usize = 5;

    /// DROP_CACHE (fs-cache-2): every block the service's block cache
    /// keeps only to be read again let go now, its page given back to the
    /// machine; those held to be written stay, and the cache grows again
    /// as it is used. Payload: the bytes given back, u64 LE (0 for a
    /// store with no cache). The request loop (user/src/bin/common/
    /// serve.rs) lets go of the copies it kept for MAP too, and answers
    /// what the service's memory fell by. For `hibernate`, before the kernel's
    /// snapshot - whose image holds every page in use - and before a
    /// resume, which needs a free frame for each page of the image. Only
    /// for clients that may change files, as STALL: it costs everyone
    /// the reads the cache would have saved; and not through a user's
    /// view (`nodes`).
    pub const DROP_CACHE: u8 = LONG + 55;

    /// Whether `name` may name a shared object: one name, 1 to 255 bytes,
    /// with no '/' and no NUL in it, and not `.` or `..` - POSIX's
    /// "/name" with its '/' taken off by libc.
    pub fn shm_name_ok(name: &str) -> bool {
        (1..=255).contains(&name.len()) && !name.contains(['/', '\0']) && name != "." && name != ".."
    }

    /// Names as SNAPSHOT's list (and ROLLBACK's data) lays them out: each
    /// a text8.
    pub fn text8s(names: &[&str]) -> alloc::vec::Vec<u8> {
        let mut out = alloc::vec::Vec::new();
        for name in names {
            let bytes = &name.as_bytes()[..name.len().min(255)];
            out.push(bytes.len() as u8);
            out.extend_from_slice(bytes);
        }
        out
    }

    /// The text8s of `payload`; None if one runs past its end or is not
    /// UTF-8.
    pub fn text8_list(payload: &[u8]) -> Option<alloc::vec::Vec<&str>> {
        let mut out = alloc::vec::Vec::new();
        let mut at = 0;
        while at < payload.len() {
            let length = usize::from(payload[at]);
            let name = payload.get(at + 1..at + 1 + length)?;
            out.push(core::str::from_utf8(name).ok()?);
            at += 1 + length;
        }
        Some(out)
    }
    /// One record of SNAP_LIST_TIMED's answer: the time, then the name.
    pub fn timed(out: &mut alloc::vec::Vec<u8>, name: &str, time: u64) {
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&text8s(&[name]));
    }

    /// The records of a SNAP_LIST_TIMED answer; None if one runs past its
    /// end or its name is not UTF-8.
    pub fn timed_list(payload: &[u8]) -> Option<alloc::vec::Vec<(&str, u64)>> {
        let mut out = alloc::vec::Vec::new();
        let mut at = 0;
        while at < payload.len() {
            let time = u64::from_le_bytes(payload.get(at..at + 8)?.try_into().ok()?);
            let length = usize::from(*payload.get(at + 8)?);
            let name = payload.get(at + 9..at + 9 + length)?;
            out.push((core::str::from_utf8(name).ok()?, time));
            at += 9 + length;
        }
        Some(out)
    }

    /// QUOTA_GET's `number` for every owner.
    pub const ALL_OWNERS: u64 = u64::MAX;
    /// One owner's quota in QUOTA_GET's answer: the owner (u32), then the
    /// limits in blocks and in files, and the blocks and files it uses
    /// (u64 each).
    pub const QUOTA_RECORD: usize = 4 + 4 * 8;

    /// QUOTA_GET's records: owner, and limits and use.
    pub fn quota_records(payload: &[u8]) -> impl Iterator<Item = (u32, [u64; 4])> + '_ {
        payload.chunks_exact(QUOTA_RECORD).map(|record| {
            let word = |at: usize| u64::from_le_bytes(record[at..at + 8].try_into().expect("8 bytes"));
            (u32::from_le_bytes(record[..4].try_into().expect("4 bytes")), [word(4), word(12), word(20), word(28)])
        })
    }

    /// One QUOTA_GET record, at the end of `out`.
    pub fn quota_record(out: &mut alloc::vec::Vec<u8>, owner: u32, quota: [u64; 4]) {
        out.extend_from_slice(&owner.to_le_bytes());
        for value in quota {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }

    /// How big the volume the path is on is, and how much room is left
    /// (K227: `df`, libc's statvfs). Payload: a `Space`, SPACE_BYTES
    /// long. NotSupported where the store cannot say (files in memory,
    /// /proc). A channel for reading may ask it; its answer says
    /// read-only.
    pub const SPACE: u8 = LONG + 35;

    /// SPACE's payload: the block size (u32), the blocks, the free
    /// blocks and those a program may use (u64 each), the longest name
    /// (u32) and flags (u32, `SPACE_READ_ONLY`), all LE - then, from
    /// volid-1, the volume's id (VOLUME_ID_BYTES, zeros for none). A
    /// client of before reads the first SPACE_BYTES, as `decode` takes
    /// what is longer.
    pub const SPACE_BYTES: usize = 4 + 8 * 3 + 4 + 4;
    /// The volume id after SPACE's first SPACE_BYTES (volid-1).
    pub const VOLUME_ID_BYTES: usize = 16;
    /// The volume cannot be changed through this channel.
    pub const SPACE_READ_ONLY: u32 = 1;

    /// A volume's size and room, as SPACE says it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Space {
        /// The size of a block, in bytes.
        pub block_size: u32,
        /// How many blocks the volume has.
        pub blocks: u64,
        /// How many are free.
        pub free: u64,
        /// How many of those a program may have (the same, unless the
        /// store keeps some back).
        pub available: u64,
        /// The longest name a file may have, in bytes.
        pub name_max: u32,
        /// SPACE_READ_ONLY.
        pub flags: u32,
        /// The volume's id (volid-1: TaajFS's, version 20), if it has one.
        pub volume_id: Option<[u8; VOLUME_ID_BYTES]>,
    }

    impl Space {
        /// SPACE's payload.
        pub fn encode(&self) -> [u8; SPACE_BYTES + VOLUME_ID_BYTES] {
            let mut out = [0; SPACE_BYTES + VOLUME_ID_BYTES];
            out[0..4].copy_from_slice(&self.block_size.to_le_bytes());
            out[4..12].copy_from_slice(&self.blocks.to_le_bytes());
            out[12..20].copy_from_slice(&self.free.to_le_bytes());
            out[20..28].copy_from_slice(&self.available.to_le_bytes());
            out[28..32].copy_from_slice(&self.name_max.to_le_bytes());
            out[32..36].copy_from_slice(&self.flags.to_le_bytes());
            out[SPACE_BYTES..].copy_from_slice(&self.volume_id.unwrap_or_default());
            out
        }

        /// SPACE's payload read: None if it is too short. Longer is
        /// taken: a later service may say more after it.
        pub fn decode(payload: &[u8]) -> Option<Space> {
            let bytes = payload.get(..SPACE_BYTES)?;
            let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
            // The id, from a service that says one (zeros: none).
            let volume_id = payload
                .get(SPACE_BYTES..SPACE_BYTES + VOLUME_ID_BYTES)
                .map(|id| <[u8; VOLUME_ID_BYTES]>::try_from(id).expect("16 bytes"))
                .filter(|id| *id != [0; VOLUME_ID_BYTES]);
            Some(Space { block_size: u32_at(0), blocks: u64_at(4), free: u64_at(12), available: u64_at(20), name_max: u32_at(28), flags: u32_at(32), volume_id })
        }
    }

    /// The paths of a QUERY payload.
    pub fn query_entries(payload: &[u8]) -> impl Iterator<Item = &str> {
        let mut rest = payload;
        core::iter::from_fn(move || {
            let (length, tail) = rest.split_at_checked(2)?;
            let (path, tail) = tail.split_at_checked(usize::from(u16::from_le_bytes(length.try_into().ok()?)))?;
            rest = tail;
            core::str::from_utf8(path).ok()
        })
    }

    /// SCRUB's answer (J116): pairs read, mended, lost, unknown - four
    /// u64s, little-endian.
    pub fn scrub_counts(payload: &[u8]) -> Option<[u64; 4]> {
        let mut counts = [0u64; 4];
        for (n, count) in counts.iter_mut().enumerate() {
            *count = u64::from_le_bytes(payload.get(n * 8..n * 8 + 8)?.try_into().ok()?);
        }
        Some(counts)
    }

    /// The payload `scrub_counts` reads.
    pub fn scrub_payload(counts: [u64; 4]) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (n, count) in counts.iter().enumerate() {
            out[n * 8..n * 8 + 8].copy_from_slice(&count.to_le_bytes());
        }
        out
    }

    /// The indexes of an INDEXES payload: each one's attribute and type.
    pub fn index_entries(payload: &[u8]) -> impl Iterator<Item = (&str, u32)> {
        let mut rest = payload;
        core::iter::from_fn(move || {
            let (&length, tail) = rest.split_first()?;
            let (name, tail) = tail.split_at_checked(usize::from(length))?;
            let (kind, tail) = tail.split_at_checked(4)?;
            rest = tail;
            Some((core::str::from_utf8(name).ok()?, u32::from_le_bytes(kind.try_into().ok()?)))
        })
    }

    /// FLOCK, on an open file's or directory's own channel (`nodes`):
    /// flock's lock of the whole of it (`locks`), held by that channel -
    /// every descriptor sharing it - and let go when it closes.
    /// `number` is `flock` flags: SHARED or EXCLUSIVE, with NOWAIT, or
    /// UNLOCK. Answered Ok when it is held (or let go); WouldBlock with
    /// NOWAIT if another channel holds a lock in the way; Deadlock if
    /// waiting would never end. Without NOWAIT the answer waits until
    /// the lock can be had. (105: after every number the file protocol
    /// uses, version 2's 65-104 among them.)
    pub const FLOCK: u8 = 105;
    pub mod flock {
        pub const SHARED: u64 = 1;
        pub const EXCLUSIVE: u64 = 2;
        pub const NOWAIT: u64 = 4;
        pub const UNLOCK: u64 = 8;
    }
    /// LOCK, on an open file's own channel: fcntl's record locks - a
    /// range of bytes, to read or to write. `number` is the command,
    /// `data` the lock: [type u8: READ, WRITE, UNLOCK] [start u64 LE]
    /// [length u64 LE, 0: to the end, however far it grows], and then,
    /// optionally, [key u64 LE]: the process's own (`locks`), which then
    /// owns the lock whichever of its channels took it, as POSIX says.
    /// Without one the channel owns it, as Linux's open file description
    /// locks. GET answers Ok and the first lock in its way, the same
    /// three fields (type UNLOCK if there is none); SET and SET_WAIT as
    /// FLOCK does without and with waiting.
    pub const LOCK: u8 = 106;
    pub mod lock {
        pub const GET: u64 = 0;
        pub const SET: u64 = 1;
        pub const SET_WAIT: u64 = 2;
        pub const READ: u8 = 0;
        pub const WRITE: u8 = 1;
        pub const UNLOCK: u8 = 2;
        /// The data's length.
        pub const DATA: usize = 1 + 8 + 8;
        /// With the process's key after it.
        pub const DATA_OWNED: usize = DATA + 8;
    }

    /// ATTR_WRITE's data: the name, then the value; its length, or None
    /// if the name is empty or too long, or it does not fit `out`.
    pub fn attribute_data(out: &mut [u8], name: &str, value: &[u8]) -> Option<usize> {
        let length = 1 + name.len() + value.len();
        if name.is_empty() || name.len() > ATTR_NAME_MAX || length > out.len() {
            return None;
        }
        out[0] = name.len() as u8;
        out[1..1 + name.len()].copy_from_slice(name.as_bytes());
        out[1 + name.len()..length].copy_from_slice(value);
        Some(length)
    }

    /// ATTR_WRITE's data read: the name and the value.
    pub fn attribute_parts(data: &[u8]) -> Option<(&str, &[u8])> {
        let (&length, rest) = data.split_first()?;
        let (name, value) = rest.split_at_checked(usize::from(length))?;
        Some((core::str::from_utf8(name).ok().filter(|name| !name.is_empty())?, value))
    }

    /// The attributes of an ATTRS payload: each one's name, type and
    /// size.
    pub fn attribute_entries(payload: &[u8]) -> impl Iterator<Item = (&str, u32, usize)> {
        let mut rest = payload;
        core::iter::from_fn(move || {
            let (&length, tail) = rest.split_first()?;
            let (name, tail) = tail.split_at_checked(usize::from(length))?;
            let (kind, tail) = tail.split_at_checked(4)?;
            let (size, tail) = tail.split_at_checked(2)?;
            rest = tail;
            let name = core::str::from_utf8(name).ok()?;
            Some((name, u32::from_le_bytes(kind.try_into().ok()?), usize::from(u16::from_le_bytes(size.try_into().ok()?))))
        })
    }

    /// STAT's `number`: follow a symbolic link the path ends in, and say
    /// what it points to (as `stat`); 0 says what the path names itself
    /// (as `lstat`).
    pub const STAT_FOLLOW: u64 = 1;

    /// A file's owner, mode and times beyond STAT's first 25 bytes
    /// (TaajFS version 8, J76): owner, group, mode (u32 each), then the
    /// times its metadata last changed and it was last read (u64 each),
    /// then how many names it has (u32). 57 bytes in all; an older
    /// service sends 25, and then these are what `FileMeta::default_for`
    /// says. Version 3 adds which file it is (`file`, u64): 65.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FileMeta {
        pub owner: u32,
        pub group: u32,
        pub mode: u32,
        pub changed: u64,
        pub accessed: u64,
        pub links: u32,
    }

    /// STAT's payload, all of it (version 3).
    pub const STAT_SIZE: usize = 65;
    /// What a version 2 service sends: no `file`. Who checks that an
    /// answer has the metadata asks for at least this.
    pub const STAT_SIZE_META: usize = 57;

    /// A STAT payload's `file` (version 3, k264-3): which file the path
    /// led to, on the service's volume - the same number for each of its
    /// names, and no other file's while it has one. 0: the store numbers
    /// none, and the path it was reached by says which file it is (a file
    /// with one name: TaajFS's, every file of the other stores); and from
    /// a version 2 service. libc's st_ino.
    pub fn file(payload: &[u8]) -> u64 {
        payload.get(STAT_SIZE_META..STAT_SIZE).map_or(0, |bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
    }

    impl FileMeta {
        /// What a store that keeps none says: owner 0, a file 0o644, a
        /// directory 0o755, a link 0o777, the times not known.
        pub const fn default_for(kind: Kind) -> FileMeta {
            let mode = match kind {
                Kind::File => 0o644,
                Kind::Directory => 0o755,
                Kind::Symlink => 0o777,
                // As Linux's bind makes one under the usual umask 022.
                Kind::Socket => 0o755,
            };
            let links = if matches!(kind, Kind::Directory) { 2 } else { 1 };
            FileMeta { owner: 0, group: 0, mode, changed: 0, accessed: 0, links }
        }

        /// Its 32 bytes, at STAT's 25.
        pub fn write(&self, out: &mut [u8]) {
            out[..4].copy_from_slice(&self.owner.to_le_bytes());
            out[4..8].copy_from_slice(&self.group.to_le_bytes());
            out[8..12].copy_from_slice(&self.mode.to_le_bytes());
            out[12..20].copy_from_slice(&self.changed.to_le_bytes());
            out[20..28].copy_from_slice(&self.accessed.to_le_bytes());
            out[28..32].copy_from_slice(&self.links.to_le_bytes());
        }
    }

    /// A STAT payload's metadata; what `default_for` says if the service
    /// sent none.
    pub fn meta(payload: &[u8]) -> FileMeta {
        let kind = stat(payload).map_or(Kind::File, |(kind, _)| kind);
        let Some(more) = payload.get(25..STAT_SIZE_META) else { return FileMeta::default_for(kind) };
        let word = |at: usize| u32::from_le_bytes(more[at..at + 4].try_into().expect("4 bytes"));
        let long = |at: usize| u64::from_le_bytes(more[at..at + 8].try_into().expect("8 bytes"));
        FileMeta { owner: word(0), group: word(4), mode: word(8), changed: long(12), accessed: long(20), links: word(28) }
    }

    /// A Link answer's payload (`Status::Link`): how many bytes of the
    /// name the request sent lead to the link - the link's own name
    /// included - then the target's length and the target (u16 LE
    /// each, then the bytes). The client goes on from the target, with
    /// the rest of its path after it.
    pub fn link_encode(out: &mut [u8], consumed: usize, target: &[u8]) -> usize {
        out[..2].copy_from_slice(&(consumed as u16).to_le_bytes());
        out[2..4].copy_from_slice(&(target.len() as u16).to_le_bytes());
        out[4..4 + target.len()].copy_from_slice(target);
        4 + target.len()
    }

    pub fn link(payload: &[u8]) -> Option<(usize, &[u8])> {
        let consumed = u16::from_le_bytes(payload.get(..2)?.try_into().ok()?);
        let length = u16::from_le_bytes(payload.get(2..4)?.try_into().ok()?);
        Some((usize::from(consumed), payload.get(4..4 + usize::from(length))?))
    }

    /// Whether `op` with `number` acts on what a symbolic link the path
    /// ends in points to (true), or on the link itself.
    pub fn follows_last(op: u8, number: u64) -> bool {
        match op {
            REMOVE | RENAME | READLINK | SYMLINK | MKDIR | LINK | SOCK_BIND => false,
            // A bit (fs-bulk-1): fsync's STAT_SYNC may come with it.
            STAT => number & STAT_FOLLOW != 0,
            // open::NOFOLLOW: the last name is looked at itself (IsLink).
            OPEN => number & open::NOFOLLOW == 0,
            _ => true,
        }
    }
    /// What comes on a watch's channel: an event's code, then a name -
    /// in a watched directory, of what changed in it; empty for the
    /// watched thing itself.
    pub mod event {
        /// A name that was not there is: made, or moved here.
        pub const MADE: u8 = 1;
        /// A file's bytes or its time changed.
        pub const CHANGED: u8 = 2;
        /// A name is gone: removed, or moved away.
        pub const REMOVED: u8 = 3;
        /// A name changed to another, both in what is watched: the old
        /// name, a 0 byte, the new one. For what is watched itself, the
        /// name is empty and the new one its whole path from the root.
        pub const RENAMED: u8 = 4;
        /// Events were lost: the channel was full. What is watched may
        /// have changed in any way since the last event read.
        pub const OVERFLOWED: u8 = 5;
        /// A live query's (J113): a file, its path from the directory,
        /// that matches now and did not.
        pub const ENTERED: u8 = 6;
        /// A live query's: a file that matched and does not, or is gone.
        pub const LEFT: u8 = 7;
        /// A live query's: every file that matched when it was asked has
        /// been told (ENTERED); what comes after is change.
        pub const CURRENT: u8 = 8;
        /// A live query's: it cannot be answered any more - its
        /// directory gone, its index dropped - and has ended.
        pub const ENDED: u8 = 9;
        /// A live query's, asked with LIVE_MOVES (live-links-1): a file
        /// that matched at one path matches at another, moved there by
        /// renames in the directory (its own, or a directory's above
        /// it): the old path, a 0 byte, the new one, both from the
        /// directory. Neither path is in a LEFT or ENTERED of the same
        /// commit.
        pub const MOVED: u8 = 10;
    }

    /// The longest STALL: 30 seconds of 100 Hz ticks.
    pub const STALL_MAX: u64 = 3000;

    /// As a WRITE offset: the end of the file.
    pub const APPEND: u64 = u64::MAX;

    /// The room a path needs in C, its zero byte included: POSIX's
    /// PATH_MAX, as Linux has it (libc's PATH_MAX is this). 4 KiB.
    pub const PATH_ROOM: usize = 4 << 10;
    /// The longest path, in bytes: PATH_ROOM less C's zero byte. (Its
    /// length travels in two bytes, from version 2 on - J118.)
    pub const NAME_MAX: usize = PATH_ROOM - 1;
    /// The longest single name in a path: TaajFS's (version 17), and
    /// POSIX's usual NAME_MAX. libc's NAME_MAX is this.
    pub const COMPONENT_MAX: usize = 255;
    /// How many directories a path may go through.
    pub const DEPTH_MAX: usize = 16;

    /// What a name in a directory is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u8)]
    pub enum Kind {
        File = 0,
        Directory = 1,
        /// A symbolic link (J77): an older client takes it for a file.
        Symlink = 2,
        /// A socket's name (unix-named-1, SOCK_BIND): a node holding
        /// nothing, which a listening program's port is kept for while
        /// it listens. An older client takes it for a file.
        Socket = 3,
    }

    impl Kind {
        pub fn from_u8(byte: u8) -> Kind {
            match byte {
                1 => Kind::Directory,
                2 => Kind::Symlink,
                3 => Kind::Socket,
                _ => Kind::File,
            }
        }
    }

    const HEADER: usize = 1 + 2 + 8;
    /// Most bytes one READ returns.
    pub const READ_MAX: usize = MESSAGE_MAX - 1;

    /// Most data one WRITE to `name` can carry.
    pub const fn write_max(name: &str) -> usize {
        MESSAGE_MAX - HEADER - name.len()
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u8)]
    pub enum Status {
        Ok = 0,
        NotFound = 1,
        /// A name in the path is empty, too long, "." or "..", or has
        /// control characters; or the path is too long or too deep.
        BadName = 2,
        /// Not a request this service understands.
        BadRequest = 3,
        /// Bigger than a file may be.
        TooBig = 4,
        /// No room for another file, or another byte.
        Full = 5,
        /// The disk failed, or what is on it is damaged.
        DiskError = 6,
        /// The request would change something, and came on a channel
        /// that is for reading.
        ReadOnly = 7,
        /// A name on the way to the last one is a file.
        NotDirectory = 8,
        /// A directory, where only a file will do.
        IsDirectory = 9,
        /// Only an empty directory can be removed.
        NotEmpty = 10,
        /// A directory cannot be made where something already is.
        Exists = 11,
        /// A directory cannot be moved to a place inside itself.
        IntoItself = 12,
        /// The service has as many streams (STREAMS_MAX) or open files
        /// (OPEN_MAX) as it keeps.
        Busy = 13,
        /// Never sent by a service: a client's namespace (J62) says it.
        /// The two names are under different mounts - different
        /// directories, perhaps of different services - and one
        /// request can't reach both (C's EXDEV). Also a client given only
        /// a directory (`Files::confined`, k264-3) whose path meets a
        /// symbolic link leading out of it, as Linux's openat2 says with
        /// RESOLVE_BENEATH.
        CrossMount = 14,
        /// Never sent by a service either: the name is where something
        /// is mounted in the client's namespace, and can't be removed
        /// or renamed (C's EBUSY).
        MountPoint = 15,
        /// The path goes through a symbolic link (J77): the payload says
        /// where in the name it was, and what it points to
        /// (`protocol::link`). The client goes on from there - through
        /// its own mounts, which the service does not know.
        Link = 16,
        /// The service died serving this request before, twice: it is
        /// refused, unserved (K148), so that it cannot take the service
        /// down for everyone again.
        Poisoned = 17,
        /// What this store cannot do at all: a hard link on a FAT volume
        /// or among files in memory (J109). Also a read on a file's
        /// channel opened to write only (`open::READ`). C's EPERM.
        NotPermitted = 18,
        /// The file has no attribute of that name (J111). C's ENODATA.
        NoAttribute = 19,
        /// What this store does not keep: attributes outside TaajFS
        /// (J111), indexes outside TaajFS (J112). C's ENOTSUP.
        NotSupported = 20,
        /// The text of a QUERY is not a query (J112). C's EINVAL.
        BadQuery = 21,
        /// No index can answer the QUERY: none of its terms is on an
        /// indexed attribute that every match must have (J112).
        NotIndexed = 22,
        /// The change would take the owner of a file past its quota on
        /// the volume (J117). C's EDQUOT.
        Quota = 23,
        /// A request of the protocol's version 1 (J118): its path's length
        /// was one byte. Not read, and nothing done: the client must be
        /// built again.
        OldProtocol = 24,
        /// A name in the path is longer than COMPONENT_MAX bytes (C's
        /// ENAMETOOLONG): a name a FAT, exFAT or NTFS volume can hold -
        /// 255 UTF-16 units - can be longer than that in UTF-8.
        NameTooLong = 25,
        /// A lock another channel holds is in the way, and the request
        /// said not to wait (FLOCK, LOCK). C's EAGAIN (EWOULDBLOCK).
        /// (26: after 21-25, which version 2's branches took - 23 Quota,
        /// 24 OldProtocol, 25 NameTooLong.)
        WouldBlock = 26,
        /// Waiting for the lock would never end: what holds it waits,
        /// in the end, for this channel (`locks`). C's EDEADLK.
        Deadlock = 27,
        /// Nothing in the drive: the medium the name was on - a USB stick
        /// at /mnt/usb - was taken out (C's ENOMEDIUM).
        NoMedium = 28,
        /// The disk is encrypted and not unlocked yet (K109): its files
        /// are there from the first log-in on. Or (K184) the file is
        /// sealed with a user's key, and that user is not logged in. C's
        /// EACCES.
        Locked = 29,
        /// The last name is a symbolic link, and the request said not
        /// to follow it (open::NOFOLLOW, version 3, k264-3). C's ELOOP,
        /// as open's O_NOFOLLOW says it.
        IsLink = 30,
        /// Nobody takes connections at that name (unix-named-1): it is
        /// no socket, or its listener is gone. C's ECONNREFUSED.
        Refused = 31,
        /// A socket of another type listens there (unix-named-1): a
        /// SOCK_STREAM connect to a SOCK_SEQPACKET listener. C's
        /// EPROTOTYPE.
        WrongType = 32,
    }

    impl Status {
        pub fn from_u8(byte: u8) -> Status {
            match byte {
                0 => Status::Ok,
                1 => Status::NotFound,
                2 => Status::BadName,
                4 => Status::TooBig,
                5 => Status::Full,
                6 => Status::DiskError,
                7 => Status::ReadOnly,
                8 => Status::NotDirectory,
                9 => Status::IsDirectory,
                10 => Status::NotEmpty,
                11 => Status::Exists,
                12 => Status::IntoItself,
                13 => Status::Busy,
                14 => Status::CrossMount,
                15 => Status::MountPoint,
                16 => Status::Link,
                17 => Status::Poisoned,
                18 => Status::NotPermitted,
                19 => Status::NoAttribute,
                20 => Status::NotSupported,
                21 => Status::BadQuery,
                22 => Status::NotIndexed,
                23 => Status::Quota,
                24 => Status::OldProtocol,
                25 => Status::NameTooLong,
                26 => Status::WouldBlock,
                27 => Status::Deadlock,
                28 => Status::NoMedium,
                29 => Status::Locked,
                30 => Status::IsLink,
                31 => Status::Refused,
                32 => Status::WrongType,
                _ => Status::BadRequest,
            }
        }

        pub fn describe(self) -> &'static str {
            match self {
                Status::Ok => "ok",
                Status::NotFound => "no such file or directory",
                Status::BadName => "not a valid name",
                Status::BadRequest => "the file service did not understand",
                Status::TooBig => "too big for a file",
                Status::Full => "the file system is full",
                Status::DiskError => "the disk failed, or the file system on it is damaged",
                Status::ReadOnly => "the files are read-only here",
                Status::NotDirectory => "not a directory",
                Status::IsDirectory => "is a directory",
                Status::NotEmpty => "the directory is not empty",
                Status::Exists => "there is already something with that name",
                Status::IntoItself => "a directory cannot be moved into itself",
                Status::Busy => "the file service has too many streams or files open",
                Status::CrossMount => "not under the same mount",
                Status::MountPoint => "something is mounted there",
                Status::Link => "a symbolic link",
                Status::Poisoned => "the file service died serving this request twice before: it is refused",
                Status::NotPermitted => "not possible on this file system",
                Status::NoAttribute => "no such attribute",
                Status::NotSupported => "this file system keeps no attributes",
                Status::BadQuery => "not a query",
                Status::NotIndexed => "no index answers the query",
                Status::Quota => "over the disk quota",
                Status::OldProtocol => "the program speaks an older file protocol: it needs building again",
                Status::NameTooLong => "a name is longer than 255 bytes",
                Status::WouldBlock => "a lock is in the way",
                Status::Deadlock => "waiting for the lock would never end",
                Status::NoMedium => "nothing in the drive",
                Status::Locked => "locked: the disk until someone logs in, or a file until its user does",
                Status::IsLink => "is a symbolic link, and was not to be followed",
                Status::Refused => "nobody takes connections there",
                Status::WrongType => "a socket of another type is there",
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Request<'a> {
        pub op: u8,
        pub name: &'a str,
        pub number: u64,
        pub data: &'a [u8],
    }

    impl<'a> Request<'a> {
        pub fn new(op: u8, name: &'a str, number: u64) -> Request<'a> {
            Request { op, name, number, data: &[] }
        }

        /// Lays the request out in `out`; returns its length, or None if
        /// it does not fit in a message.
        pub fn encode(&self, out: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
            let length = HEADER + self.name.len() + self.data.len();
            if self.name.len() > NAME_MAX || length > MESSAGE_MAX {
                return None;
            }
            out[0] = self.op;
            out[1..3].copy_from_slice(&(self.name.len() as u16).to_le_bytes());
            let mut at = 3;
            for part in [self.name.as_bytes(), &self.number.to_le_bytes(), self.data] {
                out[at..at + part.len()].copy_from_slice(part);
                at += part.len();
            }
            Some(length)
        }

        /// Reads a request; None if it is malformed. The name is only
        /// checked to be UTF-8 - whether it is a good name is for the
        /// file table to say.
        /// A request of version 1 (`old_form`) is not one.
        pub fn decode(bytes: &'a [u8]) -> Option<Request<'a>> {
            if old_form(bytes) {
                return None;
            }
            let (&op, rest) = bytes.split_first()?;
            let (length, rest) = rest.split_at_checked(2)?;
            let name_length = u16::from_le_bytes([length[0], length[1]]);
            let (name, rest) = rest.split_at_checked(name_length as usize)?;
            let (number, data) = rest.split_at_checked(8)?;
            Some(Request {
                op,
                name: core::str::from_utf8(name).ok()?,
                number: u64::from_le_bytes(number.try_into().ok()?),
                data,
            })
        }
    }

    /// The entries of a LIST reply's payload.
    pub fn entries(payload: &[u8]) -> impl Iterator<Item = (&str, Kind, u64)> {
        entries_identified(payload).map(|(name, kind, size, _)| (name, kind, size))
    }

    /// The entries of a LIST reply's payload, each with its file (0 if
    /// the service said none: a payload of version 2's layout, which
    /// does not start with 0 - LIST_IDS).
    pub fn entries_identified(payload: &[u8]) -> impl Iterator<Item = (&str, Kind, u64, u64)> {
        let (ids, mut rest) = match payload.split_first() {
            Some((0, tail)) => (true, tail),
            _ => (false, payload),
        };
        core::iter::from_fn(move || {
            let (&length, tail) = rest.split_first()?;
            let (name, tail) = tail.split_at_checked(length as usize)?;
            let (&kind, tail) = tail.split_first()?;
            let (size, mut tail) = tail.split_at_checked(8)?;
            let mut file = 0;
            if ids {
                let (number, after) = tail.split_at_checked(8)?;
                file = u64::from_le_bytes(number.try_into().ok()?);
                tail = after;
            }
            rest = tail;
            let name = core::str::from_utf8(name).unwrap_or("?");
            Some((name, Kind::from_u8(kind), u64::from_le_bytes(size.try_into().ok()?), file))
        })
    }

    /// Whether a LIST's `data` asks for each entry's file (LIST_IDS).
    pub fn wants_ids(data: &[u8]) -> bool {
        data == [LIST_IDS]
    }

    /// A LIST reply's payload, written an entry at a time - by the
    /// service and by a view's listing (nodes) alike, so the two
    /// layouts are written in one place.
    pub struct Listing<'a> {
        out: &'a mut [u8],
        at: usize,
        ids: bool,
    }

    impl<'a> Listing<'a> {
        /// With `ids`, LIST_IDS's layout: a 0 byte first.
        pub fn new(out: &'a mut [u8], ids: bool) -> Listing<'a> {
            let ids = ids && !out.is_empty();
            if ids {
                out[0] = 0;
            }
            Listing { out, at: usize::from(ids), ids }
        }

        /// One entry, if it fits: false when it does not, and the
        /// listing is full.
        pub fn add(&mut self, name: &str, kind: Kind, size: u64, file: u64) -> bool {
            let at = self.at;
            let entry = 1 + name.len() + 1 + 8 + if self.ids { 8 } else { 0 };
            if at + entry > self.out.len() {
                return false;
            }
            self.out[at] = name.len() as u8;
            self.out[at + 1..at + 1 + name.len()].copy_from_slice(name.as_bytes());
            self.out[at + 1 + name.len()] = kind as u8;
            self.out[at + 2 + name.len()..at + 10 + name.len()].copy_from_slice(&size.to_le_bytes());
            if self.ids {
                self.out[at + 10 + name.len()..at + entry].copy_from_slice(&file.to_le_bytes());
            }
            self.at += entry;
            true
        }

        /// The payload's length: 0 - the end - if no entry was added,
        /// LIST_IDS's first byte or not.
        pub fn length(&self) -> usize {
            if self.at == usize::from(self.ids) {
                0
            } else {
                self.at
            }
        }
    }

    /// A u64 payload (WRITE; the size in STAT's).
    pub fn number(payload: &[u8]) -> Option<u64> {
        Some(u64::from_le_bytes(payload.get(..8)?.try_into().ok()?))
    }

    /// A STAT payload: what the path names, and its size.
    pub fn stat(payload: &[u8]) -> Option<(Kind, u64)> {
        Some((Kind::from_u8(*payload.get(8)?), number(payload)?))
    }

    /// A STAT payload's change stamp; 0 from a service that sends none.
    pub fn stamp(payload: &[u8]) -> u64 {
        payload.get(9..17).map_or(0, |bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
    }

    /// A STAT payload's time, in nanoseconds since 1970; 0 if not known
    /// or from a service that sends none.
    pub fn time(payload: &[u8]) -> u64 {
        payload.get(17..25).map_or(0, |bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
    }
}


use protocol::{Kind, Request, Status, COMPONENT_MAX, DEPTH_MAX, MESSAGE_MAX, NAME_MAX};

/// Whether `name` may be one name in a path, in any store.
pub fn valid_name(name: &str) -> bool {
    (1..=COMPONENT_MAX).contains(&name.len())
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c == '/' || c.is_control())
}

/// The names in a path, from the root down. Slashes at either end, and
/// doubled ones, mean nothing: "/a/", "a" and "//a" are the same path,
/// and a path with no names in it is the root.
pub fn names(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|name| !name.is_empty())
}

/// Whether `path` may name a directory: good names, not too many, and
/// possibly none at all - the root.
pub fn valid_directory(path: &str) -> bool {
    path.len() <= NAME_MAX && names(path).count() <= DEPTH_MAX + 1 && names(path).all(valid_name)
}

/// Whether `path` may name a file: as a directory, but not the root.
pub fn valid_path(path: &str) -> bool {
    valid_directory(path) && names(path).next().is_some()
}

/// A STAT answer's payload for `all` into `out` (at least
/// `protocol::STAT_SIZE` bytes): its length.
pub fn put_stat(out: &mut [u8], all: &StatAll) -> usize {
    out[..8].copy_from_slice(&all.size.to_le_bytes());
    out[8] = all.kind as u8;
    out[9..17].copy_from_slice(&all.stamp.to_le_bytes());
    out[17..25].copy_from_slice(&all.time.to_le_bytes());
    all.meta.write(&mut out[25..protocol::STAT_SIZE_META]);
    out[protocol::STAT_SIZE_META..protocol::STAT_SIZE].copy_from_slice(&all.file.to_le_bytes());
    protocol::STAT_SIZE
}

/// `Store::stat_all` from the store's single looks: `stat`, `stamp`,
/// `time`, `metadata` and `identity`, in that order, as STAT made them.
fn stat_all_parts<S: Store + ?Sized>(store: &mut S, path: &str, follow: bool) -> Result<StatAll, Status> {
    let (kind, size) = store.stat(path)?;
    if kind == Kind::Symlink && follow {
        return Err(Status::Link);
    }
    let stamp = store.stamp(path)?;
    let time = store.time(path)?;
    let meta = store.metadata(path)?;
    let file = store.identity(path).unwrap_or(0);
    Ok(StatAll { kind, size, stamp, time, meta, file })
}

/// unlink's and rmdir's checks (fs-small-1), for a REMOVE whose number
/// is `number`: with REMOVE_FILE, `name` must not be a directory; with
/// REMOVE_DIRECTORY, it must be one - what `name` is itself, a symbolic
/// link a link - looked at in the same request as its removal. Both:
/// BadRequest. What it is, if it was looked at (neither: it was not).
/// Every REMOVE that removes goes through it - `answer_request`'s and
/// `Nodes::remove`, the service's own.
pub(crate) fn remove_checked<S: Store + ?Sized>(store: &mut S, name: &str, number: u64) -> Result<Option<Kind>, Status> {
    let only = number & (protocol::REMOVE_FILE | protocol::REMOVE_DIRECTORY);
    if only == protocol::REMOVE_FILE | protocol::REMOVE_DIRECTORY {
        return Err(Status::BadRequest);
    }
    if only == 0 {
        return Ok(None);
    }
    let kind = store.stat(name)?.0;
    if only == protocol::REMOVE_FILE && kind == Kind::Directory {
        return Err(Status::IsDirectory);
    }
    if only == protocol::REMOVE_DIRECTORY && kind != Kind::Directory {
        return Err(Status::NotDirectory);
    }
    Ok(Some(kind))
}

/// A client's unlink or rmdir (fs-small-1), `kind` REMOVE_FILE or
/// REMOVE_DIRECTORY, on a service that may be from before REMOVE_KIND:
/// asked as a REMOVE_KIND (`kinded`) unless the service is known to be
/// from before (`before`). A service from before refuses it -
/// BadRequest, or NotSupported - and then, as before REMOVE_KIND, what
/// the name is itself is looked at (`look`, an lstat) and checked here,
/// as the service would (IsDirectory, NotDirectory), and the name
/// removed by a plain REMOVE (`plain`). `status` is the Status an error
/// refuses with, if it is a refusal; `refused` makes one. The answer,
/// and whether the service is known to be from before now.
pub fn remove_kinded<E>(
    kind: u64,
    before: bool,
    kinded: impl FnOnce() -> Result<(), E>,
    look: impl FnOnce() -> Result<Kind, E>,
    plain: impl FnOnce() -> Result<(), E>,
    status: impl Fn(&E) -> Option<Status>,
    refused: impl Fn(Status) -> E,
) -> (Result<(), E>, bool) {
    if !before {
        match kinded() {
            Err(error) if matches!(status(&error), Some(Status::BadRequest | Status::NotSupported)) => {}
            answered => return (answered, false),
        }
    }
    let looked = look().and_then(|found| match found {
        Kind::Directory if kind == protocol::REMOVE_FILE => Err(refused(Status::IsDirectory)),
        found if found != Kind::Directory && kind == protocol::REMOVE_DIRECTORY => Err(refused(Status::NotDirectory)),
        _ => Ok(()),
    });
    (looked.and_then(|()| plain()), true)
}

/// `Store::stat_first` as two requests' work: `stat_all`, then - for a
/// plain file of 1 to `out.len()` bytes - `read` of all of it.
pub(crate) fn stat_then_read<S: Store + ?Sized>(store: &mut S, path: &str, out: &mut [u8]) -> Result<(StatAll, Option<usize>), Status> {
    let all = store.stat_all(path, false)?;
    if all.kind != Kind::File || all.size == 0 || all.size > out.len() as u64 {
        return Ok((all, None));
    }
    let size = all.size as usize;
    let first = match store.read(path, 0, &mut out[..size]) {
        Ok(n) if n == size => Some(n),
        _ => None,
    };
    Ok((all, first))
}

/// What a STAT answers (`Store::stat_all`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatAll {
    pub kind: Kind,
    pub size: u64,
    pub stamp: u64,
    pub time: u64,
    pub meta: protocol::FileMeta,
    /// Which file (protocol::file): `Store::identity`'s number, 0 for
    /// none.
    pub file: u64,
}

/// What a re-seal came to (k184-wipe-1, `Store::reseal_step`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResealStep {
    /// Every file of `user`'s home sealed with their key: `files` written
    /// again, `others` left with another user's key.
    Done { user: u16, files: u64, others: u64 },
    /// Stopped: their key let go, or a step that failed. The volume's
    /// record keeps it owed, for their next log-in.
    Stopped { user: u16, status: Status },
}

/// Wherever files are kept. Each method is one request's worth of work;
/// a refused request must change nothing.
pub trait Store {
    /// Calls `each` with the name, kind and size of everything in
    /// `directory` ("" is the root) from the `from`th on, in name order,
    /// until it returns false.
    fn list(
        &mut self,
        directory: &str,
        from: usize,
        each: &mut dyn FnMut(&str, Kind, u64) -> bool,
    ) -> Result<(), Status>;
    /// As `list`, with each one's `identity` too (0 for none): LIST with
    /// LIST_IDS (k264-3), for readdir's d_ino to be the st_ino stat
    /// says. By default `list`'s, every one 0 - right for a store
    /// without numbers of its own. A store that has them says them here
    /// from the listing it reads anyway, not by a walk per name.
    fn list_identified(
        &mut self,
        directory: &str,
        from: usize,
        each: &mut dyn FnMut(&str, Kind, u64, u64) -> bool,
    ) -> Result<(), Status> {
        self.list(directory, from, &mut |name, kind, size| each(name, kind, size, 0))
    }
    /// What `path` names, and its size (0 for a directory).
    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status>;
    /// Whether nothing here can ever be changed, whoever asks (/proc,
    /// J66): every channel to it is then read-only, so an open to write
    /// is refused at once (EROFS), not at its first write.
    fn read_only(&self) -> bool {
        false
    }
    /// Whether a name means only itself: "HOME/BOB" is not "home/bob".
    /// A user's view (K108) compares names byte for byte, so it is opened
    /// only on a store that says so - not FAT, exFAT or NTFS, which fold
    /// case. False unless a store says otherwise: a view on a store that
    /// was not thought about is refused, not trusted.
    fn exact_names(&self) -> bool {
        false
    }
    /// When what `path` names last changed: a number that only grows
    /// (protocol::STAT). 0 for a directory.
    fn stamp(&mut self, path: &str) -> Result<u64, Status>;
    /// When it last changed, in nanoseconds since 1970: 0 if the store
    /// does not know (protocol::STAT).
    fn time(&mut self, _path: &str) -> Result<u64, Status> {
        Ok(0)
    }
    /// Marks the file changed now, changing nothing in it.
    fn touch(&mut self, name: &str) -> Result<(), Status>;
    /// The size of the file `path` names.
    fn size(&mut self, path: &str) -> Result<u64, Status> {
        match self.stat(path)? {
            (Kind::File, size) => Ok(size),
            (Kind::Directory, _) => Err(Status::IsDirectory),
            // Followed by the client (J77).
            (Kind::Symlink, _) => Err(Status::Link),
            // A socket's name holds no bytes (unix-named-1).
            (Kind::Socket, _) => Err(Status::NotSupported),
        }
    }
    /// Makes an empty directory, in a directory that exists.
    fn make_directory(&mut self, path: &str) -> Result<(), Status>;
    /// Who owns what `path` names, its mode and times beyond `time`, and
    /// how many names it has (J76). A store that keeps none says what
    /// `FileMeta::default_for` its kind does.
    /// Which file `path` is, where a file can have more than one name: the
    /// same number for every name of one file (`locks`: two names of one
    /// file share their locks; STAT's `file`, libc's st_ino - k264-3).
    /// None where the path says it - a store without hard links, or a
    /// file with one name. Never 0.
    fn identity(&mut self, _path: &str) -> Option<u64> {
        None
    }

    /// The memory object of this store's table of changes, if its changes
    /// are marked in one (`changes::Marked`): for CHANGES to hand out,
    /// read-only. None by default.
    fn changes(&self) -> Option<u64> {
        None
    }
    /// The number of the last change that may have changed anything
    /// (`changes::Table`'s `all`), 0 for a store whose changes are not
    /// marked: the service drops what read-only shared objects hold when
    /// it moves (fs-pages-2).
    fn all_changed_at(&self) -> u64 {
        0
    }
    /// A change of `path` about to be made by the request now served
    /// (an OPEN that may make or empty it): marked now, once, and not
    /// again for that path until `mark_ahead(None)`, which the serve loop
    /// says as soon as the request is served - so its client can tell its
    /// own change from anyone else's (`changes`). Nothing by default.
    fn mark_ahead(&mut self, _path: Option<&str>) {}

    /// The paths of the files mapped shared now (j115-rest-1): their
    /// mappings' writes reach the store only when a request names them,
    /// so clients answer nothing about them from what they kept
    /// meanwhile; marked afresh once not mapped. Told before every
    /// request while any is, and once more when none is. Nothing where
    /// no table is kept (`changes::Marked`).
    fn pin_changes(&mut self, _paths: &[&str]) {}

    fn metadata(&mut self, path: &str) -> Result<protocol::FileMeta, Status> {
        Ok(protocol::FileMeta::default_for(self.stat(path)?.0))
    }
    /// Everything a STAT answers about `path`: `stat`, `stamp`, `time`
    /// and `metadata` at once - or Link, if it is a symbolic link and
    /// `follow` (the client follows it, J77). By default those four calls,
    /// in that order, as STAT made them. A store that can find it all with
    /// one look says the same with one (`DiskStore`: one path walk, not
    /// four - smallfiles-2, J115).
    fn stat_all(&mut self, path: &str, follow: bool) -> Result<StatAll, Status> {
        stat_all_parts(self, path, follow)
    }
    /// STAT's answer for `path` itself (`stat_all` not following a last
    /// symbolic link), and for a plain file of 1 to `out.len()` bytes its
    /// whole contents read into `out`: Some of its size, None if it was
    /// not read whole (or is not such a file) - OPEN with open::FIRST
    /// (fs-small-1). A store that can find both with one look says the
    /// same with one (`DiskStore`: one path walk, not two).
    fn stat_first(&mut self, path: &str, out: &mut [u8]) -> Result<(StatAll, Option<usize>), Status> {
        stat_then_read(self, path, out)
    }
    /// What `stat_all` asks of every store that has no one look of its
    /// own: here only as `stat_all`'s parts.
    /// Sets the mode (CHMOD). A store that keeps none: yes, forgotten -
    /// a program that sets a mode on /tmp should not fail for it.
    fn set_mode(&mut self, path: &str, _mode: u16) -> Result<(), Status> {
        self.stat(path).map(|_| ())
    }
    /// Sets the owner and group (CHOWN), as `set_mode`.
    fn set_owner(&mut self, path: &str, _owner: u32, _group: u32) -> Result<(), Status> {
        self.stat(path).map(|_| ())
    }
    /// Sets the times last read and last changed (UTIMES; None: leave
    /// it). A store that keeps no times says NotSupported when asked to
    /// set one (libc-conf-1): not `set_mode`'s quiet yes, since a program
    /// reads the times back (make, tar, rsync) and a 0 from utimensat
    /// that changed nothing is a wrong answer. Nothing to set: yes.
    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        self.stat(path)?;
        if accessed.is_none() && modified.is_none() {
            return Ok(());
        }
        Err(Status::NotSupported)
    }
    /// Whether the service may keep sealed copies of this store's files
    /// for MAP (J79), and give one to everyone who asks for the same
    /// bytes until the file changes. Only a store no one else changes -
    /// every change through the service, where it is seen - says yes.
    /// The others answer MAP with NotPermitted.
    fn shares_maps(&self) -> bool {
        false
    }
    /// Whether MAP_PAGED is answered for this store even though it does
    /// not share copies (`shares_maps` false): with paged objects only,
    /// each read from a hold (`hold_file`), never a copy (j29-paged-2:
    /// /system's packages, whose big libraries imaged maps paged). A
    /// store that shares maps answers MAP_PAGED whatever this says.
    fn holds_files(&self) -> bool {
        false
    }
    /// Holds the file at `path` as it is now, for objects paged from it
    /// (J29 part 2, MAP_PAGED): `read_held` reads it as it was, whatever
    /// later writes it, cuts it, removes or replaces it, until
    /// `release_hold`. Its hold's id, and the file's size. NotPermitted
    /// where the store cannot keep a file's old bytes (every store but
    /// TaajFS's): MAP then answers a copy, as before.
    fn hold_file(&mut self, _path: &str) -> Result<(u64, u64), Status> {
        Err(Status::NotPermitted)
    }
    /// Bytes of the file held as `id` (`hold_file`) from `offset` into
    /// `out`, as it was when held; how many. Past its end: none.
    fn read_held(&mut self, _id: u64, _offset: u64, _out: &mut [u8]) -> Result<usize, Status> {
        Err(Status::NotPermitted)
    }
    /// Lets the hold `id` go: what only it kept is free.
    fn release_hold(&mut self, _id: u64) {}
    /// What tells the version of the file held as `id` from every other
    /// version of it (k88-restart-1), as bytes the service can keep - in
    /// its hold (K146), for `hold_again` once it is started again. None
    /// for no such hold, or where the store cannot say.
    fn held_version(&self, _id: u64) -> Option<alloc::vec::Vec<u8>> {
        None
    }
    /// Holds the file at `path` again, as `hold_file` does, but only if
    /// it is still the version `version` says (`held_version`): for the
    /// paged objects the service's last process made, which programs
    /// still run from (k88-restart-1). Its hold's id, and its size.
    /// NotFound if the file there is another version now, or none is
    /// there - the version is gone; NotPermitted where the store cannot
    /// hold a file.
    fn hold_again(&mut self, _path: &str, _version: &[u8]) -> Result<(u64, u64), Status> {
        Err(Status::NotPermitted)
    }
    /// Gives the file at `from` a second name, `to` (J109). A store that
    /// has no hard links: NotPermitted.
    fn link(&mut self, _from: &str, _to: &str) -> Result<(), Status> {
        Err(Status::NotPermitted)
    }
    /// Makes a symbolic link at `path` to `target` (J77). A store that
    /// has none: BadRequest.
    fn symlink(&mut self, _path: &str, _target: &[u8]) -> Result<(), Status> {
        Err(Status::BadRequest)
    }
    /// Makes a socket node at `path` (unix-named-1, SOCK_BIND): a name
    /// holding nothing, with `mode` its permission bits where the store
    /// keeps them. Exists if anything is there. A store that has none:
    /// NotSupported.
    fn make_socket(&mut self, _path: &str, _mode: u16) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// Which socket node `path` is (unix-named-2): a number that stays
    /// the same for as long as that node is there - through renames,
    /// and changes of its owner, mode and times - and that a node made
    /// at that path later, or one a roll back, a clone or another
    /// volume mounted there brings, does not have (each store says how
    /// far that holds: DiskStore's own doc; RamStore's stamps are a
    /// counter of the store's, never given twice while it is there). A listener's port is
    /// kept with it, and a connect that finds another is refused. By
    /// default the node's change stamp (`stamp`), which nothing changes
    /// on a node that holds no bytes; a store that has no socket nodes:
    /// NotSupported.
    fn socket_identity(&mut self, path: &str) -> Result<u64, Status> {
        match self.stat(path)? {
            (Kind::Socket, _) => self.stamp(path),
            _ => Err(Status::NotSupported),
        }
    }
    /// What the symbolic link at `path` points to. BadRequest if it is
    /// not one (EINVAL, as readlink says of a file).
    fn read_link(&mut self, _path: &str) -> Result<alloc::vec::Vec<u8>, Status> {
        Err(Status::BadRequest)
    }
    /// The first symbolic link on the way down `path` - its last name
    /// too if `last` - if there is one: how many bytes of `path` lead to
    /// it, its name included, and what it points to. Asked after a
    /// request failed, to tell a path through a link from a wrong one.
    fn find_link(&mut self, _path: &str, _last: bool) -> Option<(usize, alloc::vec::Vec<u8>)> {
        None
    }
    /// Bytes from `offset` into `out`; how many. Past the end: none.
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status>;
    /// Writes at `offset` (or protocol::APPEND), creating the file if
    /// needed and filling any gap with zeros; returns the new size.
    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status>;
    /// The file's whole contents made `data`, made if it is not there
    /// (WRITE_WHOLE): its size. As a TRUNCATE to 0 and a WRITE at 0 -
    /// a store that commits does it in one commit (DiskStore).
    fn write_whole(&mut self, name: &str, data: &[u8]) -> Result<u64, Status> {
        self.truncate(name, 0)?;
        self.write(name, 0, data)
    }
    /// Sets the size, creating the file if needed.
    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status>;
    /// Removes a file, or a directory with nothing in it.
    fn remove(&mut self, name: &str) -> Result<(), Status>;
    /// Gives what `from` names the path `to` instead - a file, or a
    /// directory and all that is in it. `to` must name nothing yet, in
    /// a directory that exists, and not be inside `from`. All of it
    /// happens or none of it.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status>;
    /// From now until `commit_held`, the changes requests make may wait
    /// and go to the disk together (J71, group commits): the request
    /// loop holds while it answers the requests already waiting, and
    /// sends their answers only after `commit_held`. Each request still
    /// succeeds or fails alone, and a request reads what the ones before
    /// it changed. A store with nothing to commit (memory, /dev, /proc)
    /// has nothing to hold.
    fn hold(&mut self) {}
    /// Puts on the disk what was changed since `hold`. Err if it could
    /// not: then none of it is there, though each request that made a
    /// change had succeeded - every answer held must say so instead.
    fn commit_held(&mut self) -> Result<(), Status> {
        Ok(())
    }
    /// Everything written so far on the medium, the device's own write
    /// cache included (the block protocol's FLUSH) - after `commit_held`,
    /// before the machine sleeps (fs-suspend-1). Nothing to do for a
    /// store with no disk.
    fn sync(&mut self) -> Result<(), Status> {
        Ok(())
    }
    /// Whether this store has done its work and the service is to end, so
    /// that the next one starts with a better: only `LostStore`'s, once
    /// its disk is back. Asked after each group of requests.
    fn over(&mut self) -> bool {
        false
    }
    /// Whether anything is held for `commit_held` to put on the disk.
    /// The service looks for more requests to share a commit only while
    /// there is one to share (smallfiles-2): a group that changed nothing
    /// is answered at once. By default yes - it always looks, as before.
    fn holds_changes(&self) -> bool {
        true
    }
    /// Whether STREAM_OUT and STREAM_IN are served. A stream has no
    /// answers: bytes a writer sent are taken as written, and a reader's
    /// stream closed is its end of file. A store whose writes and reads
    /// can fail after the fact for reasons other than the disk's - a
    /// server over the network (smbfs, smb-1) - says no, so that a
    /// program is told at the open (NotSupported) rather than losing
    /// bytes or reading a short file unknowing. By default yes.
    fn streams(&self) -> bool {
        true
    }
    /// Whether plain writes may be answered before their commit and held
    /// for a later one (write-batch-1, `writeback`): a store that commits
    /// - TaajFS's - and can say what it holds (`holds_changes`,
    /// `held_bytes`). By default no: every change is committed before it
    /// is answered, as before.
    fn defers_writes(&self) -> bool {
        false
    }
    /// The bytes of blocks given to the changes held since `hold`
    /// (write-batch-1): what the next commit writes, about. 0 for a
    /// store that holds nothing.
    fn held_bytes(&self) -> u64 {
        0
    }
    /// The bytes free on the store now, the held changes' blocks counted
    /// as used (write-batch-1). As many as can be for a store that does
    /// not say.
    fn free_for_writes(&self) -> u64 {
        u64::MAX
    }
    /// The number of the last commit on the disk, for a store that has
    /// one (TaajFS's superblock generation): a mark of held writes
    /// carries it, so a later commit - by anyone - makes the mark stale
    /// (write-batch-1, `writeback::HELD_MARK`).
    fn committed_generation(&self) -> Option<u64> {
        None
    }
    /// The intent log its changes are logged in (fs-meta-1, `intent`),
    /// if it keeps one: `changes::Marked`'s.
    fn intents(&mut self) -> Option<&mut intent::Log> {
        None
    }
    /// The intent log to log its changes in from now on: kept only by a
    /// store that keeps one (`changes::Marked`, over a store with commit
    /// numbers).
    fn set_intents(&mut self, _log: Option<intent::Log>) {}
    /// Reads of the store's block cache so far, if it has one: from
    /// memory, and from the disk (the file service's times).
    fn cache_counts(&self) -> Option<(u64, u64)> {
        None
    }
    /// The bytes the store's block cache keeps now (j115-9): 0 for a
    /// store without one.
    fn cache_bytes(&self) -> u64 {
        0
    }
    /// The block cache held to at most `bytes` from now (Some), letting
    /// go of what it must - never what is held to be written - or let
    /// grow again to its full size (None). The bytes let go (j115-9).
    fn cache_limit(&mut self, _bytes: Option<u64>) -> u64 {
        0
    }
    /// The block cache's clean blocks all let go now, their pages given
    /// back (DROP_CACHE, fs-cache-2); its limit unchanged. The bytes let
    /// go: 0 for a store without a cache.
    fn cache_drop(&mut self) -> u64 {
        0
    }
    /// The attributes of what `path` names (J111), by name. A store that
    /// keeps none: none, as a directory has.
    fn attributes(&mut self, path: &str) -> Result<alloc::vec::Vec<Attribute>, Status> {
        self.stat(path).map(|_| alloc::vec::Vec::new())
    }
    /// Gives the file at `path` the attribute, in place of one of the
    /// same name. A store that keeps none: NotSupported.
    fn set_attribute(&mut self, path: &str, _attribute: Attribute) -> Result<(), Status> {
        self.stat(path)?;
        Err(Status::NotSupported)
    }
    /// Takes the attribute `name` from the file at `path`: NoAttribute
    /// if it has no such one.
    fn remove_attribute(&mut self, path: &str, _name: &str) -> Result<(), Status> {
        self.stat(path)?;
        Err(Status::NoAttribute)
    }
    /// The paths of the files under the directory `path` that match the
    /// query `text` (J112), from that directory, in order. A store that
    /// keeps no indexes: NotSupported.
    fn query(&mut self, path: &str, _text: &str) -> Result<alloc::vec::Vec<alloc::string::String>, Status> {
        self.stat(path)?;
        Err(Status::NotSupported)
    }
    /// What `query(dir, text)` says of one file (J113, a live query's
    /// difference worked out from the changes): for the file at `path`
    /// (from `dir`), each of its names under `dir` - all of them, a file
    /// with hard links being found by each - and whether `query` finds
    /// it. None if `path` names no file (gone, or a directory). A store
    /// that cannot say (the default): NotSupported, and a live query is
    /// asked again whole.
    #[allow(clippy::type_complexity)]
    fn query_file(&mut self, _dir: &str, _path: &str, _text: &str) -> Result<Option<alloc::vec::Vec<(alloc::string::String, bool)>>, Status> {
        Err(Status::NotSupported)
    }
    /// The other names of the file at `path`, from the root (J109's hard
    /// links; J113, live-links-1): a change made through `path` changes
    /// what a query finds at each of them, and a live query whose
    /// directory holds only one of those is told through them. Empty
    /// for a file with one name, and for a store without hard links or
    /// queries (the default: nothing to tell).
    fn other_names(&mut self, _path: &str) -> Result<alloc::vec::Vec<alloc::string::String>, Status> {
        Ok(alloc::vec::Vec::new())
    }
    /// The attributes indexed on the store, and their types.
    fn indexes(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u32)>, Status> {
        Ok(alloc::vec::Vec::new())
    }
    /// Indexes the attribute `name` of type `kind`.
    fn make_index(&mut self, _name: &str, _kind: u32) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// Drops the index of the attribute `name`: NoAttribute if none.
    fn remove_index(&mut self, _name: &str) -> Result<(), Status> {
        Err(Status::NoAttribute)
    }
    /// How big the store is and how much room is left (SPACE, K227);
    /// the read-only flag is the service's to add. A store that cannot
    /// say: NotSupported.
    fn space(&mut self) -> Result<protocol::Space, Status> {
        Err(Status::NotSupported)
    }
    /// Starts a scrub (J116): each metadata block read with its copy,
    /// the bad one of a pair written again (`scrub_step`). A store with
    /// no copies to read - memory, /dev, /proc, FAT - NotSupported.
    fn scrub_start(&mut self) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// Up to `budget` more pairs of the scrub started: the counts - pairs,
    /// mended, lost, unknown - once it is done, else None.
    fn scrub_step(&mut self, _budget: usize) -> Result<Option<[u64; 4]>, Status> {
        Err(Status::NotSupported)
    }
    /// Metadata blocks found bad when read, and written again from their
    /// copies, since the store was opened (J116, j116-mend-1). A store
    /// with no copies: 0.
    fn mended_on_reads(&self) -> u64 {
        0
    }
    /// Starts a whole-volume trim (fstools-1, TRIM). A store with no disk
    /// that takes discards: NotSupported.
    fn trim_start(&mut self) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// Up to `budget` more blocks of the trim started looked at: how many
    /// were told, once it is done, else None.
    fn trim_step(&mut self, _budget: u32) -> Result<Option<u64>, Status> {
        Err(Status::NotSupported)
    }
    /// Starts a wipe of the free space (k184-rest-1, TRIM with
    /// TRIM_ZEROES), stepped by `trim_step`. NotSupported where there is
    /// no disk, or it is encrypted.
    fn wipe_start(&mut self) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// Whether blocks freed wait to be told to the disk (j115-commit-2,
    /// taajfs's `discard_waiting`): told by `discard_step` when no
    /// request has come for a while, not inside a request's commit.
    fn discards_waiting(&self) -> bool {
        false
    }
    /// Up to `runs` discard requests of the blocks that wait: how many
    /// blocks were told.
    fn discard_step(&mut self, _runs: usize) -> u32 {
        0
    }
    /// Whether a wipe owed since a crash is under way (k184-rest-4,
    /// taajfs's `delete_wiped` record), begun at the mount.
    fn owed_wipe(&self) -> bool {
        false
    }
    /// Up to `budget` more blocks of the owed wipe: once it is done (or
    /// stopped), how many blocks were written with zeroes, else None.
    fn owed_wipe_step(&mut self, _budget: u32) -> Option<Result<u32, Status>> {
        None
    }
    /// `name` removed and its bytes wiped (REMOVE with REMOVE_WIPED,
    /// k184-wipe-1): the removal and the wipe's record now, the wipe owed
    /// and stepped by `owed_wipe_step`. One of protocol::WIPE_OWED,
    /// WIPE_STILL_REACHED, WIPE_SEALED. NotSupported where nothing is
    /// wiped (no disk of TaajFS's).
    fn remove_wiped(&mut self, _name: &str) -> Result<u8, Status> {
        Err(Status::NotSupported)
    }
    /// Whether a home's files are being sealed with their user's key
    /// (k184-wipe-1, `user_key_set` on one that is not empty).
    fn reseal_owed(&self) -> bool {
        false
    }
    /// The next file or directory of the re-seal under way, if one is:
    /// once it is done or stopped, what came of it.
    fn reseal_step(&mut self) -> Option<ResealStep> {
        None
    }
    /// The quotas (QUOTA_GET): `owner`'s, or every owner's. NotSupported
    /// where none are kept.
    fn quotas(&mut self, _owner: Option<u32>) -> Result<alloc::vec::Vec<(u32, [u64; 4])>, Status> {
        Err(Status::NotSupported)
    }
    /// An owner's limits set (QUOTA_SET).
    fn set_quota(&mut self, _owner: u32, _blocks: u64, _files: u64) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// The volume grown, online (RESIZE): to `blocks`, or to what its
    /// device holds. The old count and the new.
    fn grow(&mut self, _blocks: Option<u32>) -> Result<(u32, u32), Status> {
        Err(Status::NotSupported)
    }
    /// The volume made smaller, online (RESIZE with RESIZE_SMALLER,
    /// shrink-1): to `blocks`, what is past them moved below. The old
    /// count and the new.
    fn shrink(&mut self, _blocks: u32) -> Result<(u32, u32), Status> {
        Err(Status::NotSupported)
    }
    /// The snapshots (SNAPSHOT, snap-3): one taken as `name`.
    /// NotSupported where the store keeps none (all but TaajFS).
    fn snapshot_take(&mut self, _name: &str) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// The snapshots: each one's name, and when it was taken
    /// (j114-rest-1) - nanoseconds since 1970, 0 if not known.
    fn snapshot_list(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u64)>, Status> {
        Err(Status::NotSupported)
    }
    /// The snapshot `name` deleted.
    fn snapshot_delete(&mut self, _name: &str) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// A writable clone `name` of the snapshot `snapshot` (CLONE).
    fn clone_make(&mut self, _snapshot: &str, _name: &str) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// The clones: each one's name, and when it was made, as
    /// `snapshot_list`.
    fn clone_list(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u64)>, Status> {
        Err(Status::NotSupported)
    }
    /// The clone `name` deleted.
    fn clone_delete(&mut self, _name: &str) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// The live tree rolled back to the snapshot `name` (ROLLBACK), the
    /// tree it was kept in the same commit as `keep` - Some("") a name
    /// from the time - or not (None). The name it was kept by.
    fn roll_back(&mut self, _name: &str, _keep: Option<&str>) -> Result<Option<alloc::string::String>, Status> {
        Err(Status::NotSupported)
    }
    /// Per-user keys (USER_KEY, K184): `user`'s key loaded - their files
    /// open from now on. NotSupported where the volume has none.
    fn user_key_add(&mut self, _user: u16, _key: &[u8; 32]) -> Result<(), Status> {
        Err(Status::NotSupported)
    }
    /// A session of `user`'s counted out; at their last, their key let go
    /// and every block of theirs cached forgotten. Whether it was let go
    /// (k184-rest-1: the log says which).
    fn user_key_remove(&mut self, _user: u16) -> Result<bool, Status> {
        Err(Status::NotSupported)
    }
    /// The directory `path` given `user`'s key (0: none, an empty one
    /// only). One that is not empty is sealed with it file by file
    /// (k184-wipe-1: `reseal_step`, between requests): true if that was
    /// begun, false if nothing was left to do.
    fn user_key_set(&mut self, _path: &str, _user: u16) -> Result<bool, Status> {
        Err(Status::NotSupported)
    }
    /// The volume's id, which a user's key is derived for.
    fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
        Err(Status::NotSupported)
    }
}

/// Whether an administrative request (fstools-1: TRIM, QUOTA_GET,
/// QUOTA_SET, RESIZE) may be answered: only on the root channel that may
/// change files. A channel for reading: ReadOnly; an opened file's or
/// directory's own channel: NotPermitted.
pub fn admin_allowed(access: Access, root: bool) -> Result<(), Status> {
    if !root {
        return Err(Status::NotPermitted);
    }
    if access == Access::ReadOnly {
        return Err(Status::ReadOnly);
    }
    Ok(())
}

/// The root of the tree an admin request replaces behind the requests,
/// if it is one (j114-rest-1): a ROLLBACK the live tree's, ""; a CLONE
/// made or deleted the clone's, `.clones/NAME`. Whatever watches, live
/// queries, the MAP cache and open nodes knew of it must be worked out
/// again once it answers OK. None for a channel it is not allowed on
/// (`admin_allowed`): the service then looks at nothing for it - a
/// refused request costs no look at every watched path.
pub fn replaced_tree(access: Access, root: bool, message: &[u8]) -> Option<alloc::string::String> {
    admin_allowed(access, root).ok()?;
    let request = Request::decode(message)?;
    match request.op {
        protocol::ROLLBACK => Some(alloc::string::String::new()),
        protocol::CLONE => {
            let clone = match request.number {
                protocol::SNAP_TAKE => match protocol::text8_list(request.data).as_deref() {
                    Some([_, clone]) => alloc::string::String::from(*clone),
                    _ => return None,
                },
                protocol::SNAP_DELETE => alloc::string::String::from(core::str::from_utf8(request.data).ok()?),
                _ => return None,
            };
            Some(alloc::format!("{}/{clone}", crate::disk::CLONES))
        }
        _ => None,
    }
}

/// QUOTA_GET, QUOTA_SET and RESIZE answered (fstools-1), `root` whether
/// the message came on a root channel: the reply's length - or None if
/// the message is none of them, for the rest of the service to answer.
/// (TRIM, in steps, is the request loop's: `admin_allowed`, then
/// `Store::trim_start`.)
pub fn serve_admin(store: &mut impl Store, access: Access, root: bool, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let op = *message.first()?;
    if ![protocol::QUOTA_GET, protocol::QUOTA_SET, protocol::RESIZE, protocol::SNAPSHOT, protocol::CLONE, protocol::ROLLBACK, protocol::USER_KEY].contains(&op) {
        return None;
    }
    let answered = (|| -> Result<alloc::vec::Vec<u8>, Status> {
        let request = Request::decode(message).ok_or(Status::BadRequest)?;
        admin_allowed(access, root)?;
        match op {
            protocol::QUOTA_GET => {
                let owner = match request.number {
                    protocol::ALL_OWNERS => None,
                    number => Some(u32::try_from(number).map_err(|_| Status::BadRequest)?),
                };
                let mut out = alloc::vec::Vec::new();
                for (owner, quota) in store.quotas(owner)? {
                    if out.len() + protocol::QUOTA_RECORD > MESSAGE_MAX - 1 {
                        break;
                    }
                    protocol::quota_record(&mut out, owner, quota);
                }
                Ok(out)
            }
            protocol::QUOTA_SET => {
                let owner = u32::try_from(request.number).map_err(|_| Status::BadRequest)?;
                let limit = |at: usize| request.data.get(at..at + 8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
                let (Some(blocks), Some(files), 16) = (limit(0), limit(8), request.data.len()) else { return Err(Status::BadRequest) };
                store.set_quota(owner, blocks, files).map(|()| alloc::vec::Vec::new())
            }
            protocol::SNAPSHOT | protocol::CLONE => {
                let name = || core::str::from_utf8(request.data).map_err(|_| Status::BadName);
                let snapshots = op == protocol::SNAPSHOT;
                match request.number {
                    protocol::SNAP_TAKE if snapshots => store.snapshot_take(name()?).map(|()| alloc::vec::Vec::new()),
                    protocol::SNAP_TAKE => match protocol::text8_list(request.data).as_deref() {
                        Some([snapshot, clone]) => store.clone_make(snapshot, clone).map(|()| alloc::vec::Vec::new()),
                        _ => Err(Status::BadRequest),
                    },
                    protocol::SNAP_LIST | protocol::SNAP_LIST_TIMED => {
                        let mut list = if snapshots { store.snapshot_list()? } else { store.clone_list()? };
                        list.sort();
                        // With the times (j114-rest-1): 8 bytes more each.
                        let timed = request.number == protocol::SNAP_LIST_TIMED;
                        let mut out = alloc::vec::Vec::new();
                        for (name, time) in &list {
                            let length = if timed { 9 } else { 1 } + name.len().min(255);
                            if out.len() + length > MESSAGE_MAX - 1 {
                                break;
                            }
                            match timed {
                                true => protocol::timed(&mut out, name, *time),
                                false => out.extend_from_slice(&protocol::text8s(&[name])),
                            }
                        }
                        Ok(out)
                    }
                    protocol::SNAP_DELETE if snapshots => store.snapshot_delete(name()?).map(|()| alloc::vec::Vec::new()),
                    protocol::SNAP_DELETE => store.clone_delete(name()?).map(|()| alloc::vec::Vec::new()),
                    _ => Err(Status::BadRequest),
                }
            }
            protocol::USER_KEY => {
                let user = request.data.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or(Status::BadRequest);
                match (request.number, request.data.len()) {
                    (protocol::USER_KEY_ADD, 34) => {
                        let key: [u8; 32] = request.data[2..34].try_into().map_err(|_| Status::BadRequest)?;
                        match user? {
                            0 => Err(Status::BadRequest),
                            user => store.user_key_add(user, &key).map(|()| alloc::vec::Vec::new()),
                        }
                    }
                    (protocol::USER_KEY_REMOVE, 2) => store.user_key_remove(user?).map(|_| alloc::vec::Vec::new()),
                    (protocol::USER_KEY_SET, 2) => store.user_key_set(request.name, user?).map(|began| alloc::vec![u8::from(began)]),
                    (protocol::USER_KEY_VOLUME, 0) => store.user_key_volume().map(|id| id.to_vec()),
                    _ => Err(Status::BadRequest),
                }
            }
            protocol::ROLLBACK => {
                let (snapshot, keep) = match protocol::text8_list(request.data).as_deref() {
                    Some([snapshot, keep]) => (*snapshot, *keep),
                    Some([snapshot]) => (*snapshot, ""),
                    _ => return Err(Status::BadRequest),
                };
                let keep = match request.number {
                    0 => Some(keep),
                    protocol::ROLLBACK_NO_KEEP => None,
                    _ => return Err(Status::BadRequest),
                };
                store.roll_back(snapshot, keep).map(|kept| kept.map(alloc::string::String::into_bytes).unwrap_or_default())
            }
            _ => {
                let blocks = match request.number {
                    0 => None,
                    number => Some(u32::try_from(number).map_err(|_| Status::TooBig)?),
                };
                let (old, new) = match (blocks, request.data) {
                    (Some(blocks), protocol::RESIZE_SMALLER) => store.shrink(blocks)?,
                    (None, protocol::RESIZE_SMALLER) => return Err(Status::BadRequest),
                    _ => store.grow(blocks)?,
                };
                let mut out = u64::from(old).to_le_bytes().to_vec();
                out.extend_from_slice(&u64::from(new).to_le_bytes());
                Ok(out)
            }
        }
    })();
    let (status, payload) = match answered {
        Ok(payload) => (Status::Ok, payload),
        Err(status) => (status, alloc::vec::Vec::new()),
    };
    reply[0] = status as u8;
    reply[1..1 + payload.len()].copy_from_slice(&payload);
    Some(1 + payload.len())
}

/// One attribute of a file (J111): TaajFS's, which every store uses.
pub use taajfs::format::Attribute;

/// Answers one request message: writes the reply into `reply` and
/// returns its length. Never fails - a bad request gets a reply saying
/// so.
pub fn serve(store: &mut impl Store, access: Access, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> usize {
    let (status, length) = match answer(store, access, message, &mut reply[1..]) {
        Ok(length) => (Status::Ok, length),
        Err(status) => (status, 0),
    };
    reply[0] = status as u8;
    1 + length
}

/// Where a READ_INTO's bytes go (K281, small-power-1): the client's
/// memory object - mapped whole, as a slice (`[u8]`), or reached by
/// copies with no mapping (fs's `Lent`, common/serve.rs: a mapping of
/// the whole object for a few kilobytes cost an unmap's TLB flush of
/// every page of it, memrw-1's measure).
pub trait IntoMemory {
    /// The object's size in bytes.
    fn size(&self) -> usize;
    /// `name`'s bytes from `offset` read from `store` into the object's
    /// bytes `start..end` (within `size`, checked by the caller): how
    /// many, or why not.
    fn read_into(&mut self, store: &mut impl Store, name: &str, offset: u64, start: usize, end: usize) -> Result<usize, Status>;
}

impl IntoMemory for [u8] {
    fn size(&self) -> usize {
        self.len()
    }

    fn read_into(&mut self, store: &mut impl Store, name: &str, offset: u64, start: usize, end: usize) -> Result<usize, Status> {
        store.read(name, offset, self.get_mut(start..end).ok_or(Status::BadRequest)?)
    }
}

/// Where a WRITE_FROM's bytes come from (K281): as `IntoMemory`, the
/// other way.
pub trait FromMemory {
    /// The object's bytes `start..end`, or None past its end (or when
    /// they cannot be had).
    fn bytes(&mut self, start: usize, end: usize) -> Option<&[u8]>;
}

impl FromMemory for [u8] {
    fn bytes(&mut self, start: usize, end: usize) -> Option<&[u8]> {
        self.get(start..end)
    }
}

/// The answer to a READ_INTO request, whose memory object the service
/// has mapped as `into` (all of it) or reaches by copies (`IntoMemory`):
/// the file's bytes, into the part
/// the request names, and the reply, into `reply`. Returns the reply's length; None if the message is not a
/// READ_INTO (and so is no business of this function). Reading needs
/// no permission beyond either channel's.
pub fn serve_into(store: &mut impl Store, message: &[u8], into: &mut (impl IntoMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let request = Request::decode(message).filter(|request| matches!(request.op, protocol::READ_INTO | protocol::READ_INTO_AT))?;
    Some(serve_into_request(store, &request, into, reply))
}

/// `serve_into`, for a request already read, whose name is a path from
/// the root (`nodes` works it out).
pub(crate) fn serve_into_request(store: &mut impl Store, request: &Request, into: &mut (impl IntoMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> usize {
    let size = into.size();
    // The window. READ_INTO: from the offset, at most READ_INTO_MAX,
    // and none of it past the object's end. READ_INTO_AT: the place the
    // request names, whole within the object and READ_INTO_MAX.
    let window = if request.op == protocol::READ_INTO_AT {
        let place = (request.data.len() == 16).then(|| {
            let start = u64::from_le_bytes(request.data[..8].try_into().expect("8 bytes"));
            let length = u64::from_le_bytes(request.data[8..].try_into().expect("8 bytes"));
            (start, length)
        });
        place.and_then(|(start, length)| {
            let start = usize::try_from(start).ok()?;
            let length = usize::try_from(length).ok().filter(|&length| length <= protocol::READ_INTO_MAX)?;
            let end = start.checked_add(length).filter(|&end| end <= size)?;
            Some((start, end))
        })
    } else {
        let start = usize::try_from(request.number).unwrap_or(usize::MAX).min(size);
        Some((start, start + (size - start).min(protocol::READ_INTO_MAX)))
    };
    let Some((start, end)) = window else {
        reply[0] = Status::BadRequest as u8;
        return 1;
    };
    match into.read_into(store, request.name, request.number, start, end) {
        Ok(n) => {
            reply[0] = Status::Ok as u8;
            reply[1..9].copy_from_slice(&(n as u64).to_le_bytes());
            9
        }
        Err(status) => {
            reply[0] = status as u8;
            1
        }
    }
}

/// The answer to a WRITE_FROM request, whose memory object the service
/// has mapped as `from` (all of it, to read): the bytes the request
/// names, written into the file, and the reply into `reply`. Returns
/// the reply's length; None if the message is not a WRITE_FROM. A
/// change: refused on the read-only channel.
pub fn serve_from(store: &mut impl Store, access: Access, message: &[u8], from: &mut (impl FromMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let request = Request::decode(message).filter(|request| request.op == protocol::WRITE_FROM)?;
    Some(serve_from_request(store, access, &request, from, reply))
}

/// `serve_from`, for a request already read, its name a path from the
/// root.
pub(crate) fn serve_from_request(store: &mut impl Store, access: Access, request: &Request, from: &mut (impl FromMemory + ?Sized), reply: &mut [u8; MESSAGE_MAX]) -> usize {
    let written = (|| {
        if access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let start = request.data.get(..8).and_then(protocol::number).ok_or(Status::BadRequest)?;
        let length = request.data.get(8..16).and_then(protocol::number).ok_or(Status::BadRequest)?;
        let start = usize::try_from(start).map_err(|_| Status::BadRequest)?;
        let length = usize::try_from(length).map_err(|_| Status::BadRequest)?;
        if length > protocol::WRITE_FROM_MAX {
            return Err(Status::BadRequest);
        }
        let bytes = start.checked_add(length).and_then(|end| from.bytes(start, end)).ok_or(Status::BadRequest)?;
        store.write(request.name, request.number, bytes)
    })();
    match written {
        Ok(size) => {
            reply[0] = Status::Ok as u8;
            reply[1..9].copy_from_slice(&size.to_le_bytes());
            9
        }
        Err(status) => {
            reply[0] = status as u8;
            1
        }
    }
}

/// The bytes of a message on an output stream, if it is a DATA message
/// with any: the rest is not part of the stream.
pub fn stream_data(message: &[u8]) -> Option<&[u8]> {
    match message.split_first() {
        Some((&abi::stream::DATA, bytes)) if !bytes.is_empty() => Some(bytes),
        _ => None,
    }
}

/// A file being written or read as a stream (protocol::STREAM_OUT,
/// STREAM_IN): what the service keeps for it between messages. The
/// channel it travels on is the service's business, not this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stream {
    /// Bytes that arrive are added to the end of `path`.
    Out { path: alloc::string::String },
    /// `path`'s bytes go out from `offset` on.
    In { path: alloc::string::String, offset: u64 },
}

/// Opens a stream for a STREAM_OUT or STREAM_IN request: the file made
/// ready (emptied, made), and what to keep. Writes the reply into
/// `reply` and returns its length, with the stream if the reply is Ok.
pub fn open_stream(store: &mut impl Store, access: Access, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<Stream>) {
    match Request::decode(message) {
        Some(request) => open_stream_request(store, access, &request, reply),
        None => {
            let status = if protocol::old_form(message) { Status::OldProtocol } else { Status::BadRequest };
            reply[0] = status as u8;
            (1, None)
        }
    }
}

/// `open_stream`, for a request already read, its name a path from the
/// root.
/// LINK, as both ways of serving it do (`answer_request`, and
/// `Nodes::dispatch` for a channel's requests): a second name for
/// `name`. A socket's node has one name (unix-named-2): its listener's
/// port is kept by that name, and a second would reach the node without
/// it - NotPermitted (EPERM, as link says where it may not), before any
/// store is asked.
pub(crate) fn link_node(store: &mut impl Store, name: &str, to: &str) -> Result<(), Status> {
    if matches!(store.stat(name), Ok((Kind::Socket, _))) {
        return Err(Status::NotPermitted);
    }
    store.link(name, to)
}

pub(crate) fn open_stream_request(store: &mut impl Store, access: Access, request: &Request, reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<Stream>) {
    let opened = (|| {
        let path = alloc::string::String::from(request.name);
        match (request.op, request.number) {
            // A store that cannot keep a stream's promise (`streams`).
            (protocol::STREAM_OUT | protocol::STREAM_IN, _) if !store.streams() => Err(Status::NotSupported),
            (protocol::STREAM_OUT, _) if access == Access::ReadOnly => Err(Status::ReadOnly),
            (protocol::STREAM_OUT, keep @ (0 | 1)) => {
                match store.stat(request.name) {
                    Ok((Kind::Directory, _)) => return Err(Status::IsDirectory),
                    Ok((Kind::Symlink, _)) => return Err(Status::Link),
                    Ok((Kind::Socket, _)) => return Err(Status::NotSupported),
                    Ok((Kind::File, _)) if keep == 0 => store.truncate(request.name, 0)?,
                    Ok((Kind::File, _)) => {}
                    Err(Status::NotFound) => {
                        store.write(request.name, protocol::APPEND, &[])?;
                    }
                    Err(status) => return Err(status),
                }
                Ok(Stream::Out { path })
            }
            (protocol::STREAM_IN, offset) => match store.stat(request.name)? {
                (Kind::Directory, _) => Err(Status::IsDirectory),
                (Kind::Symlink, _) => Err(Status::Link),
                (Kind::Socket, _) => Err(Status::NotSupported),
                (Kind::File, _) => Ok(Stream::In { path, offset }),
            },
            _ => Err(Status::BadRequest),
        }
    })();
    match opened {
        Ok(stream) => {
            reply[0] = Status::Ok as u8;
            (1, Some(stream))
        }
        Err(status) => {
            reply[0] = status as u8;
            (1, None)
        }
    }
}

impl Stream {
    /// Whether a request message is one that opens a stream.
    pub fn is_opened_by(message: &[u8]) -> bool {
        matches!(message.first(), Some(&(protocol::STREAM_OUT | protocol::STREAM_IN)))
    }

    /// A message that arrived on an output stream: a DATA message's
    /// bytes are added to the file; anything else is not part of the
    /// stream and is ignored. An error means the file cannot take
    /// more, and the stream should be closed.
    pub fn take(&mut self, store: &mut impl Store, message: &[u8]) -> Result<(), Status> {
        match stream_data(message) {
            Some(bytes) => self.add(store, bytes),
            None => Ok(()),
        }
    }

    /// Bytes of an output stream - the data of one message or of many
    /// gathered - added to the end of the file: one change.
    pub fn add(&mut self, store: &mut impl Store, bytes: &[u8]) -> Result<(), Status> {
        match self {
            Stream::Out { path } if !bytes.is_empty() => store.write(path, protocol::APPEND, bytes).map(|_| ()),
            _ => Ok(()),
        }
    }

    /// The next DATA message of an input stream, written into `out`:
    /// its length, or 0 at the end of the file. It counts as sent only
    /// once `sent` says so, so that a message the channel had no room
    /// for is made again.
    pub fn next(&mut self, store: &mut impl Store, out: &mut [u8; MESSAGE_MAX]) -> Result<usize, Status> {
        let Stream::In { path, offset } = self else { return Ok(0) };
        out[0] = abi::stream::DATA;
        let n = store.read(path, *offset, &mut out[1..])?;
        Ok(if n == 0 { 0 } else { 1 + n })
    }

    /// The message `next` made was sent.
    pub fn sent(&mut self, length: usize) {
        if let Stream::In { offset, .. } = self {
            *offset += length.saturating_sub(1) as u64;
        }
    }
}

/// What the channel a request came on allows. The service has one
/// channel for each: which one a client holds is its permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    ReadOnly,
}

/// REMOVE with REMOVE_WIPED (k184-wipe-1): `name` - a file, not a
/// directory - removed and its bytes wiped (`Store::remove_wiped`); the
/// answer WIPED, then what was done. Whether it is open is the caller's
/// to ask first (`nodes`).
pub(crate) fn remove_wiped(store: &mut impl Store, name: &str, out: &mut [u8]) -> Result<usize, Status> {
    if store.stat(name)?.0 == Kind::Directory {
        return Err(Status::IsDirectory);
    }
    let done = store.remove_wiped(name)?;
    out[..8].copy_from_slice(&protocol::WIPED.to_le_bytes());
    out[8] = done;
    Ok(9)
}

/// The payload of the reply, written into `out`.
fn answer(store: &mut impl Store, access: Access, message: &[u8], out: &mut [u8]) -> Result<usize, Status> {
    if protocol::old_form(message) {
        return Err(Status::OldProtocol);
    }
    // VERSION (K153): the service's, whatever the client's.
    if message.first() == Some(&protocol::VERSION_OP) {
        out[..2].copy_from_slice(&protocol::VERSION.to_le_bytes());
        return Ok(2);
    }
    // REMOVE_KIND: the REMOVE it is (fs-small-1).
    let mut kinded;
    let message = match message.first() {
        Some(&protocol::REMOVE_KIND) => {
            kinded = message.to_vec();
            protocol::take_kind(&mut kinded);
            &kinded[..]
        }
        _ => message,
    };
    let request = Request::decode(message).ok_or(Status::BadRequest)?;
    answer_request(store, access, &request, out, None)
}

/// The payload of the reply to a request already read, its name a path
/// from the root. `hidden`, if given, is a name LIST leaves out of the
/// directory it lists, with the place it is at: the entry numbers a

/// QUERY's answer (J113): the paths `found` gives, from the `from`th on,
/// as many as fit - each a u16 length and the path. A view (K108) gives
/// only those it shows.
pub(crate) fn query_answer<'a>(found: impl Iterator<Item = &'a alloc::string::String>, from: u64, out: &mut [u8]) -> Result<usize, Status> {
    let from = usize::try_from(from).unwrap_or(usize::MAX);
    let mut at = 0;
    for path in found.skip(from) {
        let entry = 2 + path.len();
        if path.len() > usize::from(u16::MAX) {
            return Err(Status::TooBig);
        }
        if at + entry > out.len() {
            break;
        }
        out[at..at + 2].copy_from_slice(&(path.len() as u16).to_le_bytes());
        out[at + 2..at + entry].copy_from_slice(path.as_bytes());
        at += entry;
    }
    Ok(at)
}

/// client gives are counted without it (`nodes`, for its REMOVED).
pub(crate) fn answer_request(store: &mut impl Store, access: Access, request: &Request, out: &mut [u8], hidden: Option<(&str, usize)>) -> Result<usize, Status> {
    let request = *request;
    // Checked here, once, before anything is done - not in each
    // operation, where a new one could forget.
    let changes = matches!(
        request.op,
        protocol::WRITE
            | protocol::WRITE_WHOLE
            | protocol::TRUNCATE
            | protocol::REMOVE
            | protocol::STALL
            | protocol::CRASH
            | protocol::DROP_CACHE
            | protocol::MKDIR
            | protocol::RENAME
            | protocol::TOUCH
            | protocol::CHMOD
            | protocol::CHOWN
            | protocol::UTIMES
            | protocol::SYMLINK
            | protocol::LINK
            | protocol::ATTR_WRITE
            | protocol::ATTR_REMOVE
            | protocol::MKINDEX
            | protocol::RMINDEX
    );
    if changes && access == Access::ReadOnly {
        return Err(Status::ReadOnly);
    }
    // A name past COMPONENT_MAX bytes is too long, not "not valid" (C's
    // ENAMETOOLONG) - the path's, and the new name of a RENAME or LINK.
    let too_long = |path: &str| names(path).any(|n| n.len() > COMPONENT_MAX);
    let second = matches!(request.op, protocol::RENAME | protocol::LINK).then(|| core::str::from_utf8(request.data).ok()).flatten();
    if too_long(request.name) || second.is_some_and(too_long) {
        return Err(Status::NameTooLong);
    }
    let name = request.name;
    let put_number = |out: &mut [u8], n: u64| {
        out[..8].copy_from_slice(&n.to_le_bytes());
        8
    };
    match request.op {
        protocol::LIST => {
            let mut from = usize::try_from(request.number).unwrap_or(usize::MAX);
            if let Some((_, place)) = hidden {
                if from >= place {
                    from = from.saturating_add(1);
                }
            }
            let mut listing = protocol::Listing::new(out, protocol::wants_ids(request.data));
            store.list_identified(name, from, &mut |name, kind, size, file| {
                if hidden.is_some_and(|(hidden, _)| hidden == name) {
                    return true;
                }
                listing.add(name, kind, size, file)
            })?;
            Ok(listing.length())
        }
        protocol::READ => store.read(name, request.number, out),
        // The file's STAT after it (fs-meta-1): its first word is the new
        // size, all a client from before reads; a writer keeps the rest
        // as its answer to a STAT of the file (`changes::write_tag`).
        protocol::WRITE => {
            let size = store.write(name, request.number, request.data)?;
            Ok(match store.stat_all(name, false) {
                Ok(all) if all.size == size => put_stat(out, &all),
                _ => put_number(out, size),
            })
        }
        protocol::WRITE_WHOLE => Ok(put_number(out, store.write_whole(name, request.data)?)),
        protocol::TRUNCATE => store.truncate(name, request.number).map(|()| 0),
        protocol::REMOVE if request.number == protocol::REMOVE_WIPED => remove_wiped(store, name, out),
        protocol::REMOVE => {
            remove_checked(store, name, request.number)?;
            store.remove(name).map(|()| 0)
        }
        protocol::STAT => {
            // `stat`, not `lstat`: the client follows the link (J77).
            let all = store.stat_all(name, request.number & protocol::STAT_FOLLOW != 0)?;
            Ok(put_stat(out, &all))
        }
        protocol::CHMOD if request.number <= 0o7777 => store.set_mode(name, request.number as u16).map(|()| 0),
        protocol::CHOWN => store.set_owner(name, request.number as u32, (request.number >> 32) as u32).map(|()| 0),
        protocol::UTIMES => {
            let time = |at: usize| request.data.get(at..at + 8).map(|bytes| u64::from_le_bytes(bytes.try_into().expect("8 bytes")));
            let (Some(accessed), Some(modified)) = (time(0), time(8)) else { return Err(Status::BadRequest) };
            let given = |time: u64| (time != protocol::TIME_LEAVE).then_some(time);
            // 0, the first nanosecond of 1970, is what STAT says of a
            // time not kept: set, it would read back as some other time.
            // Refused for every store (libc-conf-1): ENOTSUP, not a 0
            // from utimensat that a later stat contradicts.
            if accessed == 0 || modified == 0 {
                store.stat(name)?; // a missing file is NotFound first
                return Err(Status::NotSupported);
            }
            store.set_times(name, given(accessed), given(modified)).map(|()| 0)
        }
        protocol::SYMLINK if (1..=protocol::SYMLINK_MAX).contains(&request.data.len()) => store.symlink(name, request.data).map(|()| 0),
        protocol::READLINK => {
            let target = store.read_link(name)?;
            out[..target.len()].copy_from_slice(&target);
            Ok(target.len())
        }
        protocol::TOUCH => store.touch(name).map(|()| 0),
        protocol::MKDIR => store.make_directory(name).map(|()| 0),
        protocol::RENAME => {
            // The second path travels where a WRITE's data does.
            let to = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            store.rename(name, to).map(|()| 0)
        }
        protocol::LINK => {
            let to = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            link_node(store, name, to).map(|()| 0)
        }
        // Attributes (J111) are of what a symbolic link points to: the
        // client follows it (J77), as for a READ.
        // So is the directory a QUERY asks (J112).
        protocol::ATTRS | protocol::ATTR_READ | protocol::ATTR_WRITE | protocol::ATTR_REMOVE | protocol::QUERY
            if matches!(store.stat(name), Ok((Kind::Symlink, _))) =>
        {
            Err(Status::Link)
        }
        protocol::ATTRS => {
            let mut at = 0;
            for attribute in store.attributes(name)? {
                let entry = 1 + attribute.name.len() + 4 + 2;
                if at + entry > out.len() {
                    return Err(Status::TooBig);
                }
                out[at] = attribute.name.len() as u8;
                out[at + 1..at + 1 + attribute.name.len()].copy_from_slice(attribute.name.as_bytes());
                at += 1 + attribute.name.len();
                out[at..at + 4].copy_from_slice(&attribute.kind.to_le_bytes());
                out[at + 4..at + 6].copy_from_slice(&(attribute.value.len() as u16).to_le_bytes());
                at += 6;
            }
            Ok(at)
        }
        protocol::ATTR_READ => {
            let wanted = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            let attribute = store.attributes(name)?.into_iter().find(|a| a.name == wanted).ok_or(Status::NoAttribute)?;
            let length = 4 + attribute.value.len();
            if length > out.len() {
                return Err(Status::TooBig);
            }
            out[..4].copy_from_slice(&attribute.kind.to_le_bytes());
            out[4..length].copy_from_slice(&attribute.value);
            Ok(length)
        }
        protocol::ATTR_WRITE => {
            let (attribute, value) = protocol::attribute_parts(request.data).ok_or(Status::BadRequest)?;
            let kind = u32::try_from(request.number).map_err(|_| Status::BadRequest)?;
            store.set_attribute(name, Attribute::new(attribute, kind, value)).map(|()| 0)
        }
        protocol::ATTR_REMOVE => {
            let attribute = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            store.remove_attribute(name, attribute).map(|()| 0)
        }
        // Indexes and queries (J112). A QUERY's paths are from the
        // directory; one past `hidden` (REMOVED, at the root) is no
        // match a client may see.
        protocol::QUERY => {
            let text = core::str::from_utf8(request.data).map_err(|_| Status::BadQuery)?;
            let hidden = hidden.map(|(hidden, _)| hidden);
            let shown = |path: &&alloc::string::String| !hidden.is_some_and(|h| path.strip_prefix(h).is_some_and(|rest| rest.starts_with('/')));
            query_answer(store.query(name, text)?.iter().filter(shown), request.number, out)
        }
        protocol::SPACE => {
            store.stat(name)?;
            let mut space = store.space()?;
            if access == Access::ReadOnly || store.read_only() {
                space.flags |= protocol::SPACE_READ_ONLY;
            }
            let bytes = space.encode();
            out.get_mut(..bytes.len()).ok_or(Status::TooBig)?.copy_from_slice(&bytes);
            Ok(bytes.len())
        }
        protocol::INDEXES => {
            store.stat(name)?;
            let mut at = 0;
            for (attribute, kind) in store.indexes()? {
                let entry = 1 + attribute.len() + 4;
                if at + entry > out.len() {
                    return Err(Status::TooBig);
                }
                out[at] = attribute.len() as u8;
                out[at + 1..at + 1 + attribute.len()].copy_from_slice(attribute.as_bytes());
                out[at + 1 + attribute.len()..at + entry].copy_from_slice(&kind.to_le_bytes());
                at += entry;
            }
            Ok(at)
        }
        protocol::MKINDEX => {
            store.stat(name)?;
            let attribute = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            let kind = u32::try_from(request.number).map_err(|_| Status::BadRequest)?;
            if attribute.is_empty() || attribute.len() > protocol::ATTR_NAME_MAX {
                return Err(Status::BadName);
            }
            store.make_index(attribute, kind).map(|()| 0)
        }
        protocol::RMINDEX => {
            store.stat(name)?;
            let attribute = core::str::from_utf8(request.data).map_err(|_| Status::BadRequest)?;
            store.remove_index(attribute).map(|()| 0)
        }
        protocol::STALL if request.number <= protocol::STALL_MAX => Ok(0),
        protocol::CRASH => Ok(0),
        protocol::DROP_CACHE => Ok(put_number(out, store.cache_drop())),
        protocol::ACCESS => {
            out[0] = u8::from(access == Access::ReadOnly);
            Ok(1)
        }
        _ => Err(Status::BadRequest),
    }
}

#[cfg(test)]
mod idl_tests {
    //! The bytes are the ones idl/files.idl describes (K152): what is
    //! written here by hand and what tools/idl writes out agree.
    use crate::protocol::{self, Request, MESSAGE_MAX};
    use protocols::files as idl;

    #[test]
    fn every_request_is_laid_out_as_idl_files_says() {
        let (name, number, data) = ("docs/a.txt", 0x0102_0304_0506_0708u64, &b"some data"[..]);
        let mut written = [0u8; MESSAGE_MAX];
        macro_rules! same {
            ($($ty:ident = $op:expr),* $(,)?) => {$(
                let mut hand = [0u8; MESSAGE_MAX];
                let n = Request { op: $op, name, number, data }.encode(&mut hand).unwrap();
                let m = idl::$ty { name, number, data }.encode(&mut written).unwrap();
                assert_eq!(&hand[..n], &written[..m], stringify!($ty));
                assert_eq!(idl::$ty::OP, $op, stringify!($ty));
            )*};
        }
        same!(
            List = protocol::LIST, Read = protocol::READ, Write = protocol::WRITE, Truncate = protocol::TRUNCATE,
            Remove = protocol::REMOVE, Stat = protocol::STAT, Stall = protocol::STALL, Access = protocol::ACCESS,
            Mkdir = protocol::MKDIR, Rename = protocol::RENAME, ReadInto = protocol::READ_INTO, Touch = protocol::TOUCH,
            StreamOut = protocol::STREAM_OUT, StreamIn = protocol::STREAM_IN, WriteFrom = protocol::WRITE_FROM,
            Open = protocol::OPEN, Watch = protocol::WATCH, Chmod = protocol::CHMOD, Chown = protocol::CHOWN,
            Utimes = protocol::UTIMES, Symlink = protocol::SYMLINK, Readlink = protocol::READLINK, Crash = protocol::CRASH,
            Link = protocol::LINK, Map = protocol::MAP, Attrs = protocol::ATTRS, AttrRead = protocol::ATTR_READ,
            AttrWrite = protocol::ATTR_WRITE, AttrRemove = protocol::ATTR_REMOVE, Query = protocol::QUERY,
            Indexes = protocol::INDEXES, Mkindex = protocol::MKINDEX, Rmindex = protocol::RMINDEX, Live = protocol::LIVE,
            Space = protocol::SPACE,
            Scrub = protocol::SCRUB,
            Trim = protocol::TRIM, QuotaGet = protocol::QUOTA_GET, QuotaSet = protocol::QUOTA_SET, Resize = protocol::RESIZE,
            WriteWhole = protocol::WRITE_WHOLE, ReadIntoAt = protocol::READ_INTO_AT,
            Snapshot = protocol::SNAPSHOT, Clone = protocol::CLONE, Rollback = protocol::ROLLBACK, UserKey = protocol::USER_KEY,
            ShmOpen = protocol::SHM_OPEN, ShmSize = protocol::SHM_SIZE, ShmUnlink = protocol::SHM_UNLINK,
            SockBind = protocol::SOCK_BIND, SockConnect = protocol::SOCK_CONNECT,
            Ring = protocol::RING,
            DropCache = protocol::DROP_CACHE,
            RemoveKind = protocol::REMOVE_KIND,
        );
    }

    #[test]
    fn a_sockets_connection_is_no_request() {
        // Every request's byte as the IDL writes them out (protocols'
        // OPS: a request added later is in it), and FLOCK and LOCK,
        // which it does not list; the tag is HERE with a byte the IDL
        // reserves (RESERVED), which no request may be given.
        let ops = protocols::files::OPS.iter().copied().chain([protocol::FLOCK, protocol::LOCK]);
        let tag = protocol::SOCK_CONNECTION;
        assert_eq!(tag & protocol::HERE, protocol::HERE);
        assert!(protocols::files::RESERVED.contains(&(tag & !protocol::HERE)));
        for op in ops {
            assert_ne!(op, tag & !protocol::HERE, "op {op}");
            assert_ne!(op, tag, "op {op}");
        }
        assert!(protocols::files::OPS.contains(&protocol::SOCK_CONNECT), "OPS is every request's");
        assert!(!protocol::old_form(&[tag]) && !protocol::old_form(&[tag & !protocol::HERE]));
        assert_ne!(tag, b'C', "WRITE's byte, as unix-named-1 had it");
    }

    #[test]
    fn a_shared_objects_name_is_one_name() {
        for good in ["a", "sem.lock", "x y", &"n".repeat(255)] {
            assert!(protocol::shm_name_ok(good), "{good}");
        }
        for bad in ["", "/a", "a/b", "a/", ".", "..", "a\0b", &"n".repeat(256)] {
            assert!(!protocol::shm_name_ok(bad), "{bad:?}");
        }
        assert_eq!(protocol::SHM_CREATE & protocol::SHM_EXCLUSIVE & protocol::SHM_WRITE, 0);
        assert_eq!(protocol::SHM_CREATE | protocol::SHM_EXCLUSIVE | protocol::SHM_WRITE, 7);
    }

    #[test]
    fn a_stat_answer_and_a_link_answer_are_laid_out_as_idl_files_says() {
        let meta = protocol::FileMeta { owner: 1, group: 2, mode: 0o640, changed: 3, accessed: 4, links: 1 };
        let mut answer = [0u8; 1 + protocol::STAT_SIZE];
        answer[1..9].copy_from_slice(&42u64.to_le_bytes());
        answer[9] = protocol::Kind::File as u8;
        answer[10..18].copy_from_slice(&7u64.to_le_bytes());
        answer[18..26].copy_from_slice(&9u64.to_le_bytes());
        meta.write(&mut answer[26..]);
        answer[1 + protocol::STAT_SIZE_META..].copy_from_slice(&0x1_0000_0005u64.to_le_bytes());
        let read = idl::Described::decode(&answer).unwrap();
        assert_eq!((read.size, read.kind, read.stamp, read.modified), (42, 0, 7, 9));
        assert_eq!((read.owner, read.group, read.mode, read.changed, read.accessed, read.links), (1, 2, 0o640, 3, 4, 1));
        assert_eq!(protocol::meta(&answer[1..]), meta);
        // Version 3's `file` (k264-3); a version 2 answer has none: 0.
        assert_eq!((read.file, protocol::file(&answer[1..])), (0x1_0000_0005, 0x1_0000_0005));
        assert_eq!(protocol::file(&answer[1..=protocol::STAT_SIZE_META]), 0);
        assert_eq!(protocol::meta(&answer[1..=protocol::STAT_SIZE_META]), meta);
        let mut link = [0u8; 16];
        link[0] = protocol::Status::Link as u8;
        let n = protocol::link_encode(&mut link[1..], 5, b"real");
        let read = idl::Linked::decode(&link[..1 + n]).unwrap();
        assert_eq!((read.consumed, read.length, read.target), (5, 4, &b"real"[..]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{Request, STAT, TOUCH, WRITE};
    use taajfs::{format_volume, MemDevice};

    fn ask(store: &mut impl Store, access: Access, op: u8, name: &str, data: &[u8]) -> (Status, Vec<u8>) {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op, name, number: 0, data }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let n = serve(store, access, &message[..length], &mut reply);
        (Status::from_u8(reply[0]), reply[1..n].to_vec())
    }

    fn stamp(store: &mut impl Store, name: &str) -> u64 {
        let (status, payload) = ask(store, Access::ReadOnly, STAT, name, &[]);
        assert_eq!(status, Status::Ok, "{name}");
        assert_eq!(payload.len(), protocol::STAT_SIZE, "size, kind, stamp, time, and the metadata");
        protocol::stamp(&payload)
    }

    /// The same for every store: what changed later has the higher
    /// stamp, a touch is a change, and a read-only channel cannot touch.
    fn stamps_order_changes(store: &mut impl Store) {
        assert_eq!(ask(store, Access::ReadWrite, WRITE, "a.c", b"int a;").0, Status::Ok);
        assert_eq!(ask(store, Access::ReadWrite, WRITE, "a.o", b"object").0, Status::Ok);
        let (c, o) = (stamp(store, "a.c"), stamp(store, "a.o"));
        assert!(c > 0 && o > c, "{c} {o}");
        assert_eq!(ask(store, Access::ReadWrite, TOUCH, "a.c", &[]).0, Status::Ok);
        assert!(stamp(store, "a.c") > o);
        assert_eq!(ask(store, Access::ReadOnly, TOUCH, "a.o", &[]).0, Status::ReadOnly);
        assert_eq!(ask(store, Access::ReadWrite, TOUCH, "none", &[]).0, Status::NotFound);
        assert_eq!(stamp(store, ""), 0, "a directory has none");
        let (_, payload) = ask(store, Access::ReadOnly, STAT, "a.o", &[]);
        assert_eq!(protocol::stat(&payload), Some((Kind::File, 6)), "the old fields stay where they were");
    }

    /// DROP_CACHE (fs-cache-2): on a volume through a block cache, every
    /// clean block let go, the bytes answered, and the files read back
    /// the same after; refused on a channel for reading only; 0 from a
    /// store with no cache.
    #[test]
    fn drop_cache_empties_the_block_cache_and_only_where_files_may_change() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(taajfs::Cache::new(device, 128)).unwrap();
        assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "a.txt", &[7u8; 3000]).0, Status::Ok);
        assert_eq!(ask(&mut store, Access::ReadOnly, protocol::READ, "a.txt", &[]).0, Status::Ok);
        let held = store.cache_bytes();
        assert!(held > 0, "nothing kept to give back");
        assert_eq!(ask(&mut store, Access::ReadOnly, protocol::DROP_CACHE, "", &[]).0, Status::ReadOnly);
        assert_eq!(store.cache_bytes(), held, "a channel for reading only emptied the cache");
        let (status, payload) = ask(&mut store, Access::ReadWrite, protocol::DROP_CACHE, "", &[]);
        assert_eq!((status, protocol::number(&payload)), (Status::Ok, Some(held)));
        assert_eq!(store.cache_bytes(), 0);
        let (status, payload) = ask(&mut store, Access::ReadOnly, protocol::READ, "a.txt", &[]);
        assert_eq!((status, payload), (Status::Ok, alloc::vec![7u8; 3000]));
        assert!(store.cache_bytes() > 0, "the cache did not fill again");
        let (status, payload) = ask(&mut RamStore::new(), Access::ReadWrite, protocol::DROP_CACHE, "", &[]);
        assert_eq!((status, protocol::number(&payload)), (Status::Ok, Some(0)));
    }

    #[test]
    fn stamps_order_changes_in_memory() {
        stamps_order_changes(&mut RamStore::new());
    }

    #[test]
    fn stamps_order_changes_on_disk_and_survive_a_remount() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        stamps_order_changes(&mut store);
        let before = stamp(&mut store, "a.c");
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        assert_eq!(stamp(&mut store, "a.c"), before);
    }

    fn open(store: &mut impl Store, access: Access, op: u8, name: &str, number: u64) -> (Status, Option<Stream>) {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op, name, number, data: &[] }.encode(&mut message).expect("fits");
        assert!(Stream::is_opened_by(&message[..length]));
        let mut reply = [0u8; MESSAGE_MAX];
        let (n, stream) = open_stream(store, access, &message[..length], &mut reply);
        assert_eq!(n, 1);
        (Status::from_u8(reply[0]), stream)
    }

    fn contents(store: &mut impl Store, name: &str) -> Vec<u8> {
        let (status, payload) = ask(store, Access::ReadOnly, protocol::READ, name, &[]);
        assert_eq!(status, Status::Ok, "{name}");
        payload
    }

    /// The same for every store: `>` empties and adds, `>>` adds, `<`
    /// gives the bytes back in pieces and then says the end; what is
    /// not allowed is refused at the opening.
    fn streams_write_and_read_files(store: &mut impl Store) {
        use protocol::{STREAM_IN, STREAM_OUT};
        assert_eq!(ask(store, Access::ReadWrite, WRITE, "out", b"old contents").0, Status::Ok);
        let (status, stream) = open(store, Access::ReadWrite, STREAM_OUT, "out", 0);
        assert_eq!(status, Status::Ok);
        let mut stream = stream.expect("a stream");
        assert!(contents(store, "out").is_empty(), "> empties the file at once");
        let data = |bytes: &[u8]| [&[abi::stream::DATA][..], bytes].concat();
        for piece in [data(b"hello "), data(b"world\n"), vec![abi::stream::WANT], data(b""), vec![]] {
            stream.take(store, &piece).unwrap();
        }
        assert_eq!(contents(store, "out"), b"hello world\n", "DATA added; WANT, empty and nothing ignored");
        let (status, stream) = open(store, Access::ReadWrite, STREAM_OUT, "out", 1);
        assert_eq!(status, Status::Ok);
        stream.unwrap().take(store, &data(b"more\n")).unwrap();
        assert_eq!(contents(store, "out"), b"hello world\nmore\n", ">> keeps what was there");
        let (status, stream) = open(store, Access::ReadWrite, STREAM_OUT, "made", 1);
        assert!(status == Status::Ok && stream.is_some());
        assert!(contents(store, "made").is_empty(), "a missing file is made");

        // Reading: big enough for three messages.
        // Two and a half messages' worth: three messages.
        let piece = MESSAGE_MAX - 1;
        let big: Vec<u8> = (0..(piece * 5 / 2) as u32).map(|n| b'a' + (n % 26) as u8).collect();
        store.write("big", 0, &big).unwrap();
        let (status, stream) = open(store, Access::ReadOnly, STREAM_IN, "big", 0);
        assert_eq!(status, Status::Ok, "reading is allowed on the read-only channel");
        let mut stream = stream.unwrap();
        let mut got = Vec::new();
        let mut message = [0u8; MESSAGE_MAX];
        let mut messages = 0;
        loop {
            let n = stream.next(store, &mut message).unwrap();
            if n == 0 {
                break;
            }
            assert_eq!(message[0], abi::stream::DATA);
            // A message not sent is made again, the same.
            let again = stream.next(store, &mut [0u8; MESSAGE_MAX]).unwrap();
            assert_eq!(again, n);
            got.extend_from_slice(&message[1..n]);
            stream.sent(n);
            messages += 1;
        }
        assert_eq!(got, big);
        assert_eq!(messages, 3);
        let (_, stream) = open(store, Access::ReadOnly, STREAM_IN, "big", big.len() as u64 - 10);
        let n = stream.unwrap().next(store, &mut message).unwrap();
        assert_eq!(&message[1..n], &big[big.len() - 10..], "from an offset");

        assert_eq!(open(store, Access::ReadOnly, STREAM_OUT, "out", 0).0, Status::ReadOnly);
        assert_eq!(contents(store, "out"), b"hello world\nmore\n", "a refused > empties nothing");
        assert_eq!(open(store, Access::ReadWrite, STREAM_OUT, "out", 2).0, Status::BadRequest);
        assert_eq!(open(store, Access::ReadOnly, STREAM_IN, "none", 0).0, Status::NotFound);
        assert_eq!(ask(store, Access::ReadWrite, protocol::MKDIR, "dir", &[]).0, Status::Ok);
        assert_eq!(open(store, Access::ReadWrite, STREAM_OUT, "dir", 0).0, Status::IsDirectory);
        assert_eq!(open(store, Access::ReadOnly, STREAM_IN, "dir", 0).0, Status::IsDirectory);
        assert_eq!(open(store, Access::ReadWrite, STREAM_OUT, "none/x", 0).0, Status::NotFound);
        // Not a request that opens a stream: serve's business.
        assert_eq!(ask(store, Access::ReadWrite, protocol::STREAM_OUT, "out", &[]).0, Status::BadRequest);
    }

    /// A store that says it serves no streams (`Store::streams`, smb-1):
    /// both kinds refused at the open, the file not made or emptied.
    struct NoStreams(RamStore);

    impl Store for NoStreams {
        fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
            self.0.list(directory, from, each)
        }
        fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
            self.0.stat(path)
        }
        fn stamp(&mut self, path: &str) -> Result<u64, Status> {
            self.0.stamp(path)
        }
        fn touch(&mut self, name: &str) -> Result<(), Status> {
            self.0.touch(name)
        }
        fn make_directory(&mut self, path: &str) -> Result<(), Status> {
            self.0.make_directory(path)
        }
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.0.read(name, offset, out)
        }
        fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
            self.0.write(name, offset, data)
        }
        fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
            self.0.truncate(name, length)
        }
        fn remove(&mut self, name: &str) -> Result<(), Status> {
            self.0.remove(name)
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.0.rename(from, to)
        }
        fn streams(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_store_without_streams_refuses_them_at_the_open() {
        let mut store = NoStreams(RamStore::new());
        store.write("kept", 0, b"kept bytes").unwrap();
        assert_eq!(open(&mut store, Access::ReadWrite, protocol::STREAM_OUT, "kept", 0), (Status::NotSupported, None));
        assert_eq!(open(&mut store, Access::ReadWrite, protocol::STREAM_OUT, "new", 1), (Status::NotSupported, None));
        assert_eq!(open(&mut store, Access::ReadWrite, protocol::STREAM_IN, "kept", 0), (Status::NotSupported, None));
        assert_eq!(contents(&mut store, "kept"), b"kept bytes");
        assert_eq!(store.stat("new"), Err(Status::NotFound));
        // And a store that serves them (the default) still does.
        assert_eq!(open(&mut RamStore::new(), Access::ReadWrite, protocol::STREAM_OUT, "new", 1).0, Status::Ok);
    }

    #[test]
    fn streams_write_and_read_files_in_memory() {
        streams_write_and_read_files(&mut RamStore::new());
    }

    #[test]
    fn streams_write_and_read_files_on_disk() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        streams_write_and_read_files(&mut DiskStore::mount(device).unwrap());
    }

    fn write_from(store: &mut impl Store, access: Access, name: &str, number: u64, object: &[u8], start: u64, length: u64) -> (Status, Option<u64>) {
        let mut message = [0u8; MESSAGE_MAX];
        let data = [start.to_le_bytes(), length.to_le_bytes()].concat();
        let n = Request { op: protocol::WRITE_FROM, name, number, data: &data }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let length = serve_from(store, access, &message[..n], &mut object.to_vec()[..], &mut reply).expect("a WRITE_FROM");
        (Status::from_u8(reply[0]), protocol::number(&reply[1..length]))
    }

    /// The same for every store: what the request names of the object
    /// goes into the file, at the offset or the end; anything outside
    /// the object, too much, or on the read-only channel, is refused
    /// and changes nothing.
    fn writes_from_memory(store: &mut impl Store) {
        let object: Vec<u8> = (0..3 * 4096 + 100u32).map(|n| (n % 251) as u8).collect();
        assert_eq!(write_from(store, Access::ReadWrite, "f", 0, &object, 0, object.len() as u64), (Status::Ok, Some(object.len() as u64)));
        assert_eq!(contents_all(store, "f"), object, "one request, many blocks");
        assert_eq!(write_from(store, Access::ReadWrite, "f", protocol::APPEND, &object, 10, 5), (Status::Ok, Some(object.len() as u64 + 5)));
        assert_eq!(write_from(store, Access::ReadWrite, "f", 1, &object, 0, 2), (Status::Ok, Some(object.len() as u64 + 5)));
        let mut expected = object.clone();
        expected.extend_from_slice(&object[10..15]);
        expected[1..3].copy_from_slice(&object[0..2]);
        assert_eq!(contents_all(store, "f"), expected);
        let size = object.len() as u64;
        for (start, length, why) in [(size, 1, "past the object"), (0, size + 1, "longer than it"), (u64::MAX, 2, "wrapping round")] {
            assert_eq!(write_from(store, Access::ReadWrite, "f", 0, &object, start, length).0, Status::BadRequest, "{why}");
        }
        let big = vec![0u8; protocol::WRITE_FROM_MAX + 1];
        assert_eq!(write_from(store, Access::ReadWrite, "g", 0, &big, 0, big.len() as u64).0, Status::BadRequest, "more than WRITE_FROM_MAX");
        assert_eq!(write_from(store, Access::ReadOnly, "f", 0, &object, 0, 4).0, Status::ReadOnly);
        assert_eq!(contents_all(store, "f"), expected, "refused: nothing changed");
        assert_eq!(ask(store, Access::ReadOnly, STAT, "g", &[]).0, Status::NotFound);
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request::new(protocol::READ, "f", 0).encode(&mut message).unwrap();
        assert!(serve_from(store, Access::ReadWrite, &message[..n], &mut object.clone()[..], &mut [0u8; MESSAGE_MAX]).is_none(), "not a WRITE_FROM");
    }

    fn contents_all(store: &mut impl Store, name: &str) -> Vec<u8> {
        let size = store.size(name).unwrap() as usize;
        let mut out = vec![0u8; size];
        let mut at = 0;
        while at < size {
            at += store.read(name, at as u64, &mut out[at..]).unwrap();
        }
        out
    }

    #[test]
    fn writes_from_memory_in_memory() {
        writes_from_memory(&mut RamStore::new());
    }

    #[test]
    fn writes_from_memory_on_disk() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        writes_from_memory(&mut DiskStore::mount(device).unwrap());
    }

    /// fs-small-1: REMOVE_FILE and REMOVE_DIRECTORY look at what the name
    /// is in the removal's own request: the wrong kind is refused and
    /// nothing removed; the right one removed as a plain REMOVE would.
    /// `op` REMOVE with the bits, or REMOVE_KIND (as a client sends
    /// them: the same answers).
    fn removes_only_the_kind_asked(store: &mut impl Store, links: bool, op: u8) {
        let rw = Access::ReadWrite;
        let remove = |store: &mut _, name: &str, number: u64| ask_number(store, rw, op, name, number, &[]).0;
        assert_eq!(ask(store, rw, protocol::MKDIR, "d", &[]).0, Status::Ok);
        assert_eq!(ask(store, rw, protocol::WRITE, "f", b"x").0, Status::Ok);
        assert_eq!(ask(store, rw, protocol::WRITE, "d/g", b"y").0, Status::Ok);
        let file = protocol::REMOVE_FILE;
        let directory = protocol::REMOVE_DIRECTORY;
        assert_eq!(remove(store, "d", file), Status::IsDirectory, "unlink of a directory");
        assert_eq!(remove(store, "d", file | protocol::REMOVE_COMMIT), Status::IsDirectory);
        assert_eq!(remove(store, "f", directory), Status::NotDirectory, "rmdir of a file");
        assert_eq!(remove(store, "f", file | directory), Status::BadRequest, "both");
        assert_eq!(remove(store, "none", file), Status::NotFound);
        assert_eq!(remove(store, "none", directory), Status::NotFound);
        assert_eq!(remove(store, "f/x", file), store.stat("f/x").map(|_| ()).unwrap_err(), "through a file: as a look says");
        assert_eq!(ask(store, rw, STAT, "d", &[]).0, Status::Ok, "the directory still there");
        assert_eq!(ask(store, rw, STAT, "f", &[]).0, Status::Ok, "the file still there");
        assert_eq!(remove(store, "d", directory), Status::NotEmpty, "a directory with a file in it, as ever");
        assert_eq!(ask_number(store, Access::ReadOnly, op, "d/g", file, &[]).0, Status::ReadOnly, "a channel only to read: refused");
        assert_eq!(remove(store, "d/g", file), Status::Ok);
        assert_eq!(remove(store, "d", directory | protocol::REMOVE_COMMIT), Status::Ok);
        assert_eq!(remove(store, "f", file), Status::Ok);
        assert_eq!(ask(store, rw, STAT, "f", &[]).0, Status::NotFound);
        assert_eq!(ask(store, rw, STAT, "d", &[]).0, Status::NotFound);
        if links {
            // A symbolic link is itself: unlink's, even one to a
            // directory; never rmdir's.
            assert_eq!(ask(store, rw, protocol::MKDIR, "e", &[]).0, Status::Ok);
            assert_eq!(ask(store, rw, protocol::SYMLINK, "l", b"e").0, Status::Ok);
            assert_eq!(remove(store, "l", directory), Status::NotDirectory);
            assert_eq!(remove(store, "l", file), Status::Ok);
            assert_eq!(ask(store, rw, STAT, "e", &[]).0, Status::Ok, "what it led to stays");
        }
    }

    #[test]
    fn removes_only_the_kind_asked_in_memory() {
        for op in [protocol::REMOVE, protocol::REMOVE_KIND] {
            removes_only_the_kind_asked(&mut RamStore::new(), false, op);
        }
    }

    #[test]
    fn removes_only_the_kind_asked_on_disk() {
        for op in [protocol::REMOVE, protocol::REMOVE_KIND] {
            let mut device = MemDevice::new(256);
            format_volume(&mut device, 256).unwrap();
            removes_only_the_kind_asked(&mut DiskStore::mount(device).unwrap(), true, op);
        }
    }

    /// REMOVE_KIND made the REMOVE it asks, in place (`take_kind`):
    /// its byte, and both kinds - refused - for one that carries
    /// neither; nothing else touched, nor a message too short.
    #[test]
    fn a_remove_kind_is_served_as_its_remove() {
        let encoded = |op: u8, number: u64| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name: "a/b", number, data: b"z" }.encode(&mut message).unwrap();
            message[..n].to_vec()
        };
        let taken = |mut message: Vec<u8>| {
            protocol::take_kind(&mut message);
            message
        };
        for number in [protocol::REMOVE_FILE, protocol::REMOVE_DIRECTORY | protocol::REMOVE_COMMIT, protocol::REMOVE_FILE | protocol::REMOVE_DIRECTORY] {
            assert_eq!(taken(encoded(protocol::REMOVE_KIND, number)), encoded(protocol::REMOVE, number), "{number}");
        }
        let both = protocol::REMOVE_FILE | protocol::REMOVE_DIRECTORY;
        assert_eq!(taken(encoded(protocol::REMOVE_KIND, 0)), encoded(protocol::REMOVE, both), "neither: both, refused");
        assert_eq!(taken(encoded(protocol::REMOVE_KIND, protocol::REMOVE_COMMIT)), encoded(protocol::REMOVE, protocol::REMOVE_COMMIT | both));
        // Any other bit - REMOVE_WIPED's too: refused, not served as it.
        for stray in [protocol::REMOVE_WIPED, 16, 1 << 63] {
            let number = protocol::REMOVE_FILE | stray;
            assert_eq!(taken(encoded(protocol::REMOVE_KIND, number)), encoded(protocol::REMOVE, number | both), "{number}");
        }
        // Marked to be answered in place: the mark, then the kind.
        let mut marked = encoded(protocol::REMOVE_KIND, protocol::REMOVE_FILE);
        marked[0] |= protocol::HERE;
        assert!(protocol::take_here(&mut marked[..1]));
        assert_eq!(taken(marked), encoded(protocol::REMOVE, protocol::REMOVE_FILE));
        // A name's length past the end: only the byte.
        assert_eq!(taken(vec![protocol::REMOVE_KIND, 200, 0, b'a']), vec![protocol::REMOVE, 200, 0, b'a']);
        for other in [encoded(protocol::REMOVE, 0), encoded(protocol::REMOVE, protocol::REMOVE_FILE), encoded(protocol::STAT, 0), Vec::new()] {
            assert_eq!(taken(other.clone()), other);
        }
        // Too short for its number: only the byte, and refused when read.
        let short = taken(encoded(protocol::REMOVE_KIND, protocol::REMOVE_FILE)[..6].to_vec());
        assert_eq!(short[0], protocol::REMOVE);
        assert!(Request::decode(&short).is_none());
        assert_eq!(taken(vec![protocol::REMOVE_KIND]), vec![protocol::REMOVE]);
    }

    /// What a service from before fs-small-1 answers a REMOVE_KIND: any
    /// request it does not know, BadRequest, nothing removed - and a
    /// client then looks and removes as before (`remove_kinded`), with
    /// unlink's and rmdir's answers; on a service that knows it, one
    /// request. Simulated: the service from before is this one asked a
    /// request byte nobody is given, the look a STAT, the removal a
    /// plain REMOVE.
    #[test]
    fn a_client_looks_first_on_a_service_from_before_remove_kind() {
        let rw = Access::ReadWrite;
        let mut store = RamStore::new();
        assert_eq!(ask(&mut store, rw, protocol::MKDIR, "d", &[]).0, Status::Ok);
        assert_eq!(ask(&mut store, rw, protocol::WRITE, "f", b"x").0, Status::Ok);
        let unknown = protocol::LONG + 62;
        assert!(!protocols::files::OPS.contains(&unknown));
        assert_eq!(ask_number(&mut store, rw, unknown, "d", protocol::REMOVE_FILE, &[]).0, Status::BadRequest, "what a service from before says");
        assert_eq!(ask(&mut store, rw, STAT, "d", &[]).0, Status::Ok, "and removes nothing");
        // (asked, looked, removed) of one removal, and its answer.
        let unlink = |store: &mut RamStore, name: &str, kind: u64, old: bool, before: bool| {
            let store = core::cell::RefCell::new(store);
            let asked = core::cell::Cell::new((0, 0, 0));
            let bump = |which: usize| {
                let mut counts = asked.get();
                match which { 0 => counts.0 += 1, 1 => counts.1 += 1, _ => counts.2 += 1 }
                asked.set(counts);
            };
            let (answered, from_before) = remove_kinded(
                kind,
                before,
                || {
                    bump(0);
                    let op = if old { unknown } else { protocol::REMOVE_KIND };
                    match ask_number(*store.borrow_mut(), rw, op, name, kind, &[]).0 { Status::Ok => Ok(()), status => Err(status) }
                },
                || {
                    bump(1);
                    match ask(*store.borrow_mut(), rw, STAT, name, &[]) {
                        (Status::Ok, payload) => Ok(protocol::stat(&payload).unwrap().0),
                        (status, _) => Err(status),
                    }
                },
                || {
                    bump(2);
                    match ask(*store.borrow_mut(), rw, protocol::REMOVE, name, &[]).0 { Status::Ok => Ok(()), status => Err(status) }
                },
                |status| Some(*status),
                |status| status,
            );
            (answered, from_before, asked.get())
        };
        let (file, directory) = (protocol::REMOVE_FILE, protocol::REMOVE_DIRECTORY);
        // A service from before, not known to be yet: refused, then looked
        // at and removed the old way - and known from now on.
        assert_eq!(unlink(&mut store, "d", file, true, false), (Err(Status::IsDirectory), true, (1, 1, 0)), "unlink of a directory: EISDIR");
        assert_eq!(unlink(&mut store, "f", directory, true, false), (Err(Status::NotDirectory), true, (1, 1, 0)), "rmdir of a file: ENOTDIR");
        assert_eq!(unlink(&mut store, "none", file, true, false), (Err(Status::NotFound), true, (1, 1, 0)));
        assert_eq!(ask(&mut store, rw, STAT, "d", &[]).0, Status::Ok, "the directory still there");
        assert_eq!(ask(&mut store, rw, STAT, "f", &[]).0, Status::Ok, "the file still there");
        // Known to be from before: no refused request first.
        assert_eq!(unlink(&mut store, "d", file, true, true), (Err(Status::IsDirectory), true, (0, 1, 0)));
        assert_eq!(unlink(&mut store, "f", file, true, true), (Ok(()), true, (0, 1, 1)));
        assert_eq!(unlink(&mut store, "d", directory, true, true), (Ok(()), true, (0, 1, 1)));
        assert_eq!(ask(&mut store, rw, STAT, "d", &[]).0, Status::NotFound);
        // A service that knows it: one request, whatever it answers.
        assert_eq!(ask(&mut store, rw, protocol::MKDIR, "d", &[]).0, Status::Ok);
        assert_eq!(ask(&mut store, rw, protocol::WRITE, "f", b"x").0, Status::Ok);
        assert_eq!(unlink(&mut store, "d", file, false, false), (Err(Status::IsDirectory), false, (1, 0, 0)));
        assert_eq!(unlink(&mut store, "f", directory, false, false), (Err(Status::NotDirectory), false, (1, 0, 0)));
        assert_eq!(unlink(&mut store, "none", file, false, false), (Err(Status::NotFound), false, (1, 0, 0)));
        assert_eq!(unlink(&mut store, "f", file, false, false), (Ok(()), false, (1, 0, 0)));
        assert_eq!(unlink(&mut store, "d", directory, false, false), (Ok(()), false, (1, 0, 0)));
        // NotSupported is a service from before too.
        let (answered, from_before) = remove_kinded(file, false, || Err(Status::NotSupported), || Ok(Kind::Directory), || Ok(()), |s| Some(*s), |s| s);
        assert_eq!((answered, from_before), (Err(Status::IsDirectory), true));
        // A symbolic link (or a socket) is no directory: rmdir's NotDirectory,
        // unlink's removal - the link itself, as the service would.
        for found in [Kind::Symlink, Kind::Socket] {
            let removal = |kind: u64| remove_kinded(kind, true, || -> Result<(), Status> { unreachable!() }, || Ok(found), || Ok(()), |s| Some(*s), |s| s).0;
            assert_eq!(removal(directory), Err(Status::NotDirectory), "{found:?}");
            assert_eq!(removal(file), Ok(()), "{found:?}");
        }
    }

    #[test]
    fn only_plain_and_kind_checked_removals_may_be_held() {
        assert!(protocol::remove_held(0));
        assert!(protocol::remove_held(protocol::REMOVE_FILE));
        assert!(protocol::remove_held(protocol::REMOVE_DIRECTORY));
        assert!(!protocol::remove_held(protocol::REMOVE_COMMIT));
        assert!(!protocol::remove_held(protocol::REMOVE_COMMIT | protocol::REMOVE_FILE));
        assert!(!protocol::remove_held(protocol::REMOVE_WIPED));
        assert!(!protocol::remove_held(16));
    }

    #[test]
    fn many_stream_messages_are_one_change() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let (_, stream) = open(&mut store, Access::ReadWrite, protocol::STREAM_OUT, "out", 0);
        let mut stream = stream.unwrap();
        let before = stamp(&mut store, "out");
        let messages: Vec<Vec<u8>> = (0..5).map(|n| [&[abi::stream::DATA][..], format!("line {n}\n").as_bytes()].concat()).collect();
        let gathered: Vec<u8> = messages.iter().filter_map(|m| stream_data(m)).flatten().copied().collect();
        stream.add(&mut store, &gathered).unwrap();
        assert_eq!(contents(&mut store, "out"), b"line 0\nline 1\nline 2\nline 3\nline 4\n");
        assert_eq!(stamp(&mut store, "out"), before + 1, "one commit");
        assert_eq!(stream_data(&[abi::stream::WANT]), None);
        assert_eq!(stream_data(&[abi::stream::DATA]), None);
    }

    #[test]
    fn busy_is_a_status_of_its_own() {
        assert_eq!(Status::from_u8(Status::Busy as u8), Status::Busy);
        assert!(Status::Busy.describe().contains("streams"));
    }

    fn ask_number(store: &mut impl Store, access: Access, op: u8, name: &str, number: u64, data: &[u8]) -> (Status, Vec<u8>) {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op, name, number, data }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let n = serve(store, access, &message[..length], &mut reply);
        (Status::from_u8(reply[0]), reply[1..n].to_vec())
    }

    fn give(store: &mut impl Store, access: Access, file: &str, name: &str, kind: u32, value: &[u8]) -> Status {
        let mut data = [0u8; protocol::MESSAGE_MAX];
        let length = protocol::attribute_data(&mut data, name, value).expect("fits");
        ask_number(store, access, protocol::ATTR_WRITE, file, u64::from(kind), &data[..length]).0
    }

    fn listed(store: &mut impl Store, file: &str) -> Vec<(String, u32, usize)> {
        let (status, payload) = ask(store, Access::ReadOnly, protocol::ATTRS, file, &[]);
        assert_eq!(status, Status::Ok, "{file}");
        protocol::attribute_entries(&payload).map(|(n, k, s)| (String::from(n), k, s)).collect()
    }

    /// The same for both stores that keep attributes (J111): given, read,
    /// listed, replaced, taken; refused on a read-only channel, too many,
    /// of the wrong size; and kept by a rename. A directory's and the
    /// root's too (taajfs-attrs-2, TaajFS version 23), kept by a rename
    /// of the directory.
    fn attributes_work(store: &mut impl Store) {
        use taajfs::format::attribute_type::{INT32, STRING};
        assert_eq!(ask(store, Access::ReadWrite, WRITE, "mail", b"Hello").0, Status::Ok);
        assert_eq!(ask(store, Access::ReadWrite, protocol::MKDIR, "d", &[]).0, Status::Ok);
        assert_eq!(listed(store, "mail"), vec![]);
        assert_eq!(give(store, Access::ReadWrite, "mail", "MAIL:from", STRING, b"alice"), Status::Ok);
        assert_eq!(give(store, Access::ReadWrite, "mail", "rating", INT32, &4i32.to_le_bytes()), Status::Ok);
        assert_eq!(listed(store, "mail"), vec![(String::from("MAIL:from"), STRING, 5), (String::from("rating"), INT32, 4)]);
        let (status, payload) = ask(store, Access::ReadOnly, protocol::ATTR_READ, "mail", b"MAIL:from");
        assert_eq!(status, Status::Ok);
        assert_eq!((u32::from_le_bytes(payload[..4].try_into().unwrap()), &payload[4..]), (STRING, &b"alice"[..]));
        assert_eq!(ask(store, Access::ReadOnly, protocol::ATTR_READ, "mail", b"nothing").0, Status::NoAttribute);
        assert_eq!(give(store, Access::ReadWrite, "mail", "MAIL:from", STRING, b"bob"), Status::Ok);
        assert_eq!(ask(store, Access::ReadOnly, protocol::ATTR_READ, "mail", b"MAIL:from").1[4..], *b"bob");
        // Refused.
        assert_eq!(give(store, Access::ReadOnly, "mail", "x", STRING, b"1"), Status::ReadOnly);
        assert_eq!(ask(store, Access::ReadOnly, protocol::ATTR_REMOVE, "mail", b"rating").0, Status::ReadOnly);
        assert_eq!(give(store, Access::ReadWrite, "mail", "short", INT32, &[1, 2]), Status::BadRequest);
        assert_eq!(give(store, Access::ReadWrite, "none", "x", STRING, b"1"), Status::NotFound);
        assert_eq!(give(store, Access::ReadWrite, "none/deeper", "x", STRING, b"1"), Status::NotFound);
        // Values as long as a request carries (TaajFS version 24: past
        // one block), until the list holds no more.
        let long = |i: usize| (0..protocol::ATTRIBUTE_SENT_MAX).map(|j| (j * 7 + i) as u8).collect::<Vec<u8>>();
        for i in 0..8 {
            assert_eq!(give(store, Access::ReadWrite, "mail", &format!("v{i}"), STRING, &long(i)), Status::Ok, "v{i}");
        }
        assert_eq!(give(store, Access::ReadWrite, "mail", "v8", STRING, &long(8)), Status::TooBig);
        for i in 0..8 {
            let (status, payload) = ask(store, Access::ReadOnly, protocol::ATTR_READ, "mail", format!("v{i}").as_bytes());
            assert_eq!((status, &payload[4..]), (Status::Ok, &long(i)[..]), "v{i}");
            assert_eq!(ask(store, Access::ReadWrite, protocol::ATTR_REMOVE, "mail", format!("v{i}").as_bytes()).0, Status::Ok);
        }
        assert_eq!(ask_number(store, Access::ReadWrite, protocol::ATTR_WRITE, "mail", 0, &[9, b'a']).0, Status::BadRequest, "a name past the data");
        assert_eq!(listed(store, "d"), vec![]);
        // Kept by a rename; taken away.
        assert_eq!(ask(store, Access::ReadWrite, protocol::RENAME, "mail", b"d/kept").0, Status::Ok);
        assert_eq!(listed(store, "d/kept").len(), 2);
        assert_eq!(ask(store, Access::ReadWrite, protocol::ATTR_REMOVE, "d/kept", b"rating").0, Status::Ok);
        assert_eq!(ask(store, Access::ReadWrite, protocol::ATTR_REMOVE, "d/kept", b"rating").0, Status::NoAttribute);
        assert_eq!(listed(store, "d/kept"), vec![(String::from("MAIL:from"), STRING, 3)]);
        // A directory's, and the root's.
        assert_eq!(listed(store, "d"), vec![]);
        assert_eq!(give(store, Access::ReadWrite, "d", "window", STRING, b"10,10"), Status::Ok);
        assert_eq!(give(store, Access::ReadOnly, "d", "window", STRING, b"0,0"), Status::ReadOnly);
        assert_eq!(give(store, Access::ReadWrite, "", "volume", STRING, b"home"), Status::Ok);
        assert_eq!(ask(store, Access::ReadOnly, protocol::ATTR_READ, "d", b"window").1[4..], *b"10,10");
        assert_eq!(ask(store, Access::ReadWrite, protocol::RENAME, "d", b"e").0, Status::Ok);
        assert_eq!(listed(store, "e"), vec![(String::from("window"), STRING, 5)]);
        assert_eq!(listed(store, "e/kept"), vec![(String::from("MAIL:from"), STRING, 3)]);
        assert_eq!(listed(store, ""), vec![(String::from("volume"), STRING, 4)]);
        assert_eq!(ask(store, Access::ReadWrite, protocol::ATTR_REMOVE, "e", b"window").0, Status::Ok);
        assert_eq!(listed(store, "e"), vec![]);
        assert_eq!(ask(store, Access::ReadWrite, protocol::RENAME, "e", b"d").0, Status::Ok);
    }

    #[test]
    fn attributes_work_in_memory() {
        let mut store = RamStore::new();
        attributes_work(&mut store);
        // A file removed and made again has none.
        assert_eq!(ask(&mut store, Access::ReadWrite, protocol::REMOVE, "d/kept", &[]).0, Status::Ok);
        assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "d/kept", b"new").0, Status::Ok);
        assert_eq!(listed(&mut store, "d/kept"), vec![]);
    }

    #[test]
    fn attributes_work_on_disk_and_survive_a_remount() {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        attributes_work(&mut store);
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        assert_eq!(listed(&mut store, "d/kept").len(), 1);
    }

    fn queried(store: &mut impl Store, dir: &str, from: u64, text: &str) -> (Status, Vec<String>) {
        let (status, payload) = ask_number(store, Access::ReadOnly, protocol::QUERY, dir, from, text.as_bytes());
        (status, protocol::query_entries(&payload).map(String::from).collect())
    }

    /// Files in memory have no size of their own to say: SPACE is
    /// refused, NotSupported, and a payload is never made up.
    #[test]
    fn space_in_memory_is_not_said() {
        let mut store = RamStore::new();
        let (status, payload) = ask(&mut store, Access::ReadWrite, protocol::SPACE, "", &[]);
        assert_eq!((status, payload.len()), (Status::NotSupported, 0));
        assert_eq!(protocol::Space::decode(&[0; protocol::SPACE_BYTES - 1]), None, "too short");
        let space = protocol::Space { block_size: 512, blocks: 9, free: 8, available: 7, name_max: 255, flags: 1, volume_id: None };
        let bytes = space.encode();
        assert_eq!(protocol::Space::decode(&bytes), Some(space));
        let mut longer = bytes.to_vec();
        longer.push(0xff);
        assert_eq!(protocol::Space::decode(&longer), Some(space), "a later service may say more");
    }

    /// On a disk of its own: 400 files, too slow under Miri, whose
    /// big-endian run skips `disk::` (as the store's own tests).
    mod disk {
        use super::*;

        /// SPACE (K227): the volume's blocks and the free ones, which
        /// fall as a file is written and come back when it is removed;
        /// read-only said on a channel for reading; refused on a name
        /// that is not there.
        #[test]
        fn a_volume_says_its_space() {
            let mut device = MemDevice::new(512);
            format_volume(&mut device, 512).unwrap();
            let mut store = DiskStore::mount(device).unwrap();
            let space = |store: &mut DiskStore<MemDevice>, access, name: &str| {
                let (status, payload) = ask(store, access, protocol::SPACE, name, &[]);
                (status, protocol::Space::decode(&payload))
            };
            // The first change raises the volume to 22 (j115-3), whose last
            // commit's record keeps a block: counted from after it.
            assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "first", b"x").0, Status::Ok);
            assert_eq!(ask(&mut store, Access::ReadWrite, protocol::REMOVE, "first", &[]).0, Status::Ok);
            let (status, Some(before)) = space(&mut store, Access::ReadWrite, "") else { panic!("no space said") };
            assert_eq!(status, Status::Ok);
            assert_eq!((before.block_size as usize, before.blocks, before.flags), (taajfs::format::BLOCK_SIZE, 512, 0));
            assert!(before.free > 0 && before.free < before.blocks && before.available == before.free, "{before:?}");
            assert_eq!(before.name_max as usize, taajfs::format::LONG_NAME_MAX);

            let big = alloc::vec![7u8; 10 * taajfs::format::BLOCK_SIZE];
            // In pieces a message holds.
            const PIECE: usize = 1024;
            assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "big", &big[..PIECE]).0, Status::Ok);
            let mut at = PIECE;
            while at < big.len() {
                let end = (at + PIECE).min(big.len());
                assert_eq!(ask_number(&mut store, Access::ReadWrite, WRITE, "big", at as u64, &big[at..end]).0, Status::Ok);
                at = end;
            }
            let (_, Some(after)) = space(&mut store, Access::ReadWrite, "big") else { panic!("no space said") };
            assert!(after.free + 10 <= before.free, "ten blocks of data taken at least: {before:?} then {after:?}");
            assert_eq!(ask(&mut store, Access::ReadWrite, protocol::REMOVE, "big", &[]).0, Status::Ok);
            let (_, Some(removed)) = space(&mut store, Access::ReadWrite, "") else { panic!("no space said") };
            assert_eq!(removed.free, before.free, "every block came back");

            let (status, Some(look)) = space(&mut store, Access::ReadOnly, "") else { panic!("no space said") };
            assert_eq!((status, look.flags), (Status::Ok, protocol::SPACE_READ_ONLY));
            assert_eq!(space(&mut store, Access::ReadWrite, "nothing").0, Status::NotFound);
        }

        #[test]
        fn queries_on_disk_are_answered_from_indexes_and_page() {
            use taajfs::format::attribute_type::{INT32, RAW, STRING};
            let mut device = MemDevice::new(4096);
            format_volume(&mut device, 4096).unwrap();
            let mut store = DiskStore::mount(device).unwrap();
            assert_eq!(ask(&mut store, Access::ReadWrite, protocol::MKDIR, "mail", &[]).0, Status::Ok);
            let long = "x".repeat(50);
            for i in 0..400 {
                let path = format!("mail/{long}{i:03}");
                assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, &path, b"m").0, Status::Ok);
                assert_eq!(give(&mut store, Access::ReadWrite, &path, "rating", INT32, &(i as i32).to_le_bytes()), Status::Ok, "{path}");
            }
            assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "top", b"t").0, Status::Ok);
            assert_eq!(give(&mut store, Access::ReadWrite, "top", "rating", INT32, &999i32.to_le_bytes()), Status::Ok);
            assert_eq!(queried(&mut store, "", 0, "rating > 1").0, Status::NotIndexed);
            // Made; refused as it should be.
            let mkindex = |store: &mut DiskStore<MemDevice>, access, name: &str, kind: u32| ask_number(store, access, protocol::MKINDEX, "", u64::from(kind), name.as_bytes()).0;
            assert_eq!(mkindex(&mut store, Access::ReadOnly, "rating", INT32), Status::ReadOnly);
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "rating", INT32), Status::Ok);
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "rating", INT32), Status::Exists);
            // A file's own size: an int64, and no other type.
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "size", INT32), Status::BadRequest);
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "", INT32), Status::BadName);
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "blob", RAW), Status::BadRequest);
            assert_eq!(mkindex(&mut store, Access::ReadWrite, "from", STRING), Status::Ok);
            let (status, payload) = ask(&mut store, Access::ReadOnly, protocol::INDEXES, "mail", &[]);
            assert_eq!(status, Status::Ok);
            assert_eq!(protocol::index_entries(&payload).collect::<Vec<_>>(), [("from", STRING), ("rating", INT32)]);
            // Answered, from the directory asked; paged past what fits (a
            // reply holds 16 KiB).
            assert_eq!(queried(&mut store, "", 0, "rating > 500"), (Status::Ok, vec![String::from("top")]));
            assert_eq!(queried(&mut store, "mail", 0, "rating == 7"), (Status::Ok, vec![format!("{long}007")]));
            assert_eq!(queried(&mut store, "mail", 0, "rating > 500").1, Vec::<String>::new());
            let (status, first) = queried(&mut store, "mail", 0, "rating >= 0");
            assert_eq!(status, Status::Ok);
            assert!(first.len() > 5 && first.len() < 400, "{} fit", first.len());
            let mut all = first.clone();
            loop {
                let (_, more) = queried(&mut store, "mail", all.len() as u64, "rating >= 0");
                if more.is_empty() {
                    break;
                }
                all.extend(more);
            }
            assert_eq!(all.len(), 400);
            assert!(all.windows(2).all(|w| w[0] < w[1]), "in order, once each");
            assert_eq!(queried(&mut store, "", 0, "rating >").0, Status::BadQuery);
            assert_eq!(queried(&mut store, "", 0, "other == 1").0, Status::NotIndexed);
            assert_eq!(queried(&mut store, "top", 0, "rating > 1").0, Status::NotDirectory);
            assert_eq!(queried(&mut store, "none", 0, "rating > 1").0, Status::NotFound);
            // Dropped.
            assert_eq!(ask(&mut store, Access::ReadOnly, protocol::RMINDEX, "", b"rating").0, Status::ReadOnly);
            assert_eq!(ask(&mut store, Access::ReadWrite, protocol::RMINDEX, "", b"rating").0, Status::Ok);
            assert_eq!(ask(&mut store, Access::ReadWrite, protocol::RMINDEX, "", b"rating").0, Status::NoAttribute);
            assert_eq!(queried(&mut store, "", 0, "rating > 1").0, Status::NotIndexed);
            for status in [Status::BadQuery, Status::NotIndexed] {
                assert_eq!(Status::from_u8(status as u8), status);
            }
        }
    }

    #[test]
    fn a_store_without_indexes_says_so() {
        let mut store = RamStore::new();
        assert_eq!(ask(&mut store, Access::ReadWrite, protocol::MKDIR, "d", &[]).0, Status::Ok);
        assert_eq!(queried(&mut store, "d", 0, "rating > 1").0, Status::NotSupported);
        assert_eq!(ask_number(&mut store, Access::ReadWrite, protocol::MKINDEX, "", 0, b"rating").0, Status::NotSupported);
        let (status, payload) = ask(&mut store, Access::ReadOnly, protocol::INDEXES, "", &[]);
        assert_eq!((status, payload.len()), (Status::Ok, 0));
    }

    #[test]
    fn a_store_without_attributes_lists_none_and_refuses_them() {
        let mut store = crate::dev::DevStore::new(|_| false);
        let (status, payload) = ask(&mut store, Access::ReadOnly, protocol::ATTRS, "null", &[]);
        assert_eq!((status, payload.len()), (Status::Ok, 0));
        assert_eq!(give(&mut store, Access::ReadWrite, "null", "a", 0, b"1"), Status::NotSupported);
        assert_eq!(ask(&mut store, Access::ReadOnly, protocol::ATTR_READ, "null", b"a").0, Status::NoAttribute);
        assert_eq!(Status::from_u8(Status::NotSupported as u8), Status::NotSupported);
        assert_eq!(Status::from_u8(Status::NoAttribute as u8), Status::NoAttribute);
    }

    // ---- names of 255 bytes, paths of 4095 (J118, names255-2) --------------

    /// Through the protocol, on `store`: names of 64, 65, 200 and 255
    /// bytes made, listed, stated, renamed and removed; 256 refused; a path
    /// of NAME_MAX bytes - 4095 - through 16 directories of 255, and one
    /// of NAME_MAX + 1 refused, by the client and by the service.
    fn long_names_and_paths(store: &mut impl Store) {
        let rw = Access::ReadWrite;
        for length in [64, 65, 200, 255] {
            let name = "a".repeat(length);
            let renamed = "b".repeat(length);
            assert_eq!(ask(store, rw, WRITE, &name, b"long").0, Status::Ok, "{length}");
            let (status, listing) = ask(store, rw, protocol::LIST, "", &[]);
            assert_eq!(status, Status::Ok);
            assert!(protocol::entries(&listing).any(|(n, _, size)| n == name && size == 4), "{length} listed");
            assert_eq!(ask(store, rw, STAT, &name, &[]).0, Status::Ok, "{length}");
            assert_eq!(ask(store, rw, protocol::RENAME, &name, renamed.as_bytes()).0, Status::Ok, "{length}");
            let (status, data) = ask(store, rw, protocol::READ, &renamed, &[]);
            assert_eq!((status, &data[..]), (Status::Ok, &b"long"[..]), "{length} read back");
            assert_eq!(ask(store, rw, protocol::REMOVE, &renamed, &[]).0, Status::Ok, "{length}");
        }
        assert_eq!(ask(store, rw, WRITE, &"c".repeat(256), b"x").0, Status::NameTooLong, "256");
        assert_eq!(ask(store, rw, protocol::RENAME, "nothing", "d".repeat(256).as_bytes()).0, Status::NameTooLong);
        assert_eq!(ask(store, rw, protocol::LIST, &format!("{}/x", "e".repeat(256)), &[]).0, Status::NameTooLong);
        assert_eq!(Status::NameTooLong.describe(), "a name is longer than 255 bytes");
        assert_eq!(Status::from_u8(25), Status::NameTooLong);
        // 15 directories of 255 bytes and a name of 255: 15 * 256 + 255.
        let mut path = String::new();
        for depth in 0..15 {
            if depth > 0 {
                path.push('/');
            }
            path.push_str(&format!("{depth:x}").repeat(255)[..255]);
            assert_eq!(ask(store, rw, protocol::MKDIR, &path, &[]).0, Status::Ok, "depth {depth}");
        }
        let deepest = format!("{path}/{}", "z".repeat(255));
        assert_eq!(deepest.len(), protocol::NAME_MAX);
        assert_eq!(ask(store, rw, WRITE, &deepest, b"deep").0, Status::Ok);
        assert_eq!(ask(store, rw, protocol::READ, &deepest, &[]).1, b"deep");
        // One byte more: the client does not send it...
        let over = format!("{path}/y/{}", "z".repeat(254));
        assert_eq!(over.len(), protocol::NAME_MAX + 1);
        let mut message = [0u8; MESSAGE_MAX];
        assert_eq!(Request { op: WRITE, name: &over, number: 0, data: b"x" }.encode(&mut message), None);
        // ...and the service refuses it, made by hand.
        message[0] = WRITE;
        message[1..3].copy_from_slice(&(over.len() as u16).to_le_bytes());
        message[3..3 + over.len()].copy_from_slice(over.as_bytes());
        let mut reply = [0u8; MESSAGE_MAX];
        serve(store, rw, &message[..3 + over.len() + 8], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::BadName);
    }

    #[test]
    fn names_of_255_bytes_and_paths_of_4095_in_memory_and_on_a_disk() {
        long_names_and_paths(&mut ram::RamStore::new());
        let mut device = MemDevice::new(1024);
        format_volume(&mut device, 1024).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        long_names_and_paths(&mut store);
        // On the disk, as written.
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        let rw = Access::ReadWrite;
        let path: Vec<String> = (0..15).map(|d: usize| format!("{d:x}").repeat(255)[..255].to_string()).collect();
        let deepest = format!("{}/{}", path.join("/"), "z".repeat(255));
        assert_eq!(ask(&mut store, rw, protocol::READ, &deepest, &[]).1, b"deep", "after a remount");
    }

    #[test]
    fn a_request_of_version_1_is_refused_and_does_nothing() {
        let mut store = ram::RamStore::new();
        // Version 1's WRITE: op 3, the path's length in one byte.
        let mut old = vec![3u8, 5];
        old.extend_from_slice(b"notes");
        old.extend_from_slice(&0u64.to_le_bytes());
        old.extend_from_slice(b"hello");
        let mut reply = [0u8; MESSAGE_MAX];
        assert_eq!(serve(&mut store, Access::ReadWrite, &old, &mut reply), 1);
        assert_eq!(Status::from_u8(reply[0]), Status::OldProtocol);
        assert_eq!(Status::OldProtocol.describe(), "the program speaks an older file protocol: it needs building again");
        assert_eq!(ask(&mut store, Access::ReadWrite, STAT, "notes", &[]).0, Status::NotFound, "nothing written");
        // Every op of version 1, and a stream's, the same.
        for op in 1..=protocol::LONG {
            old[0] = op;
            serve(&mut store, Access::ReadWrite, &old, &mut reply);
            assert_eq!(Status::from_u8(reply[0]), Status::OldProtocol, "op {op}");
            assert!(Request::decode(&old).is_none());
        }
        old[0] = 14;
        let (n, stream) = open_stream(&mut store, Access::ReadWrite, &old, &mut reply);
        assert_eq!((n, Status::from_u8(reply[0]), stream.is_none()), (1, Status::OldProtocol, true));
        // VERSION, of any client: the service's, 3 (k264-3).
        let n = serve(&mut store, Access::ReadOnly, &[protocol::VERSION_OP, 1, 0], &mut reply);
        assert_eq!((Status::from_u8(reply[0]), &reply[1..n]), (Status::Ok, &3u16.to_le_bytes()[..]));
        assert_eq!(protocol::VERSION, protocols::files::VERSION);
    }

    // ---- TRIM, quotas and growth on the protocol (fstools-1) ---------------

    /// An administrative request answered through `serve_admin`: status
    /// and payload.
    fn admin(store: &mut impl Store, access: Access, root: bool, op: u8, number: u64, data: &[u8]) -> (Status, Vec<u8>) {
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op, name: "", number, data }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        let length = serve_admin(store, access, root, &message[..n], &mut reply).expect("one of them");
        (Status::from_u8(reply[0]), reply[1..length].to_vec())
    }

    fn limits(blocks: u64, files: u64) -> Vec<u8> {
        [blocks.to_le_bytes(), files.to_le_bytes()].concat()
    }

    #[test]
    fn snapshots_clones_and_a_roll_back_through_the_protocol() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let rw = Access::ReadWrite;
        let names = |payload: &[u8]| protocol::text8_list(payload).unwrap().into_iter().map(String::from).collect::<Vec<String>>();
        ask(&mut store, rw, WRITE, "app.cfg", b"version 1");
        // Only on the root channel that may change files.
        assert_eq!(admin(&mut store, Access::ReadOnly, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, b"s").0, Status::ReadOnly);
        assert_eq!(admin(&mut store, rw, false, protocol::SNAPSHOT, protocol::SNAP_LIST, &[]).0, Status::NotPermitted);
        assert_eq!(admin(&mut store, Access::ReadOnly, true, protocol::ROLLBACK, 0, &protocol::text8s(&["s"])).0, Status::ReadOnly);
        assert_eq!(admin(&mut store, Access::ReadOnly, true, protocol::CLONE, protocol::SNAP_LIST, &[]).0, Status::ReadOnly);
        // Taken, listed.
        assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, b"before").0, Status::Ok);
        assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, b"before").0, Status::Exists);
        assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, b"a/b").0, Status::BadName);
        assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, 9, b"x").0, Status::BadRequest);
        let (status, payload) = admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_LIST, &[]);
        assert_eq!((status, names(&payload)), (Status::Ok, vec!["before".to_string()]));
        // A bad change; a clone; a roll back keeping it by the time.
        ask(&mut store, rw, WRITE, "app.cfg", b"version 2, broken");
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["before", "trial"])).0, Status::Ok);
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["none", "x"])).0, Status::NotFound);
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_TAKE, b"\x05short").0, Status::BadRequest);
        assert_eq!(names(&admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_LIST, &[]).1), ["trial"]);
        let (status, kept) = admin(&mut store, rw, true, protocol::ROLLBACK, 0, &protocol::text8s(&["before", ""]));
        assert_eq!(status, Status::Ok);
        let kept = String::from_utf8(kept).unwrap();
        assert!(kept.starts_with("rolled-back-"), "{kept}");
        assert_eq!(ask(&mut store, rw, protocol::READ, "app.cfg", &[]).1, b"version 1");
        // Named, and none kept.
        assert_eq!(admin(&mut store, rw, true, protocol::ROLLBACK, 0, &protocol::text8s(&[&kept, "undone"])).1, b"undone");
        assert_eq!(ask(&mut store, rw, protocol::READ, "app.cfg", &[]).1, b"version 2, broken");
        let (status, none) = admin(&mut store, rw, true, protocol::ROLLBACK, protocol::ROLLBACK_NO_KEEP, &protocol::text8s(&["before"]));
        assert_eq!((status, none.len()), (Status::Ok, 0));
        assert_eq!(admin(&mut store, rw, true, protocol::ROLLBACK, 0, &protocol::text8s(&["none"])).0, Status::NotFound);
        assert_eq!(admin(&mut store, rw, true, protocol::ROLLBACK, 7, &protocol::text8s(&["before"])).0, Status::BadRequest);
        assert_eq!(names(&admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_LIST, &[]).1), ["before", kept.as_str(), "undone"]);
        // Deleted.
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_DELETE, b"trial").0, Status::Ok);
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_DELETE, b"trial").0, Status::NotFound);
        assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_DELETE, b"undone").0, Status::Ok);
        // A store that keeps none: NotSupported.
        let mut ram = RamStore::new();
        for op in [protocol::SNAPSHOT, protocol::CLONE] {
            assert_eq!(admin(&mut ram, rw, true, op, protocol::SNAP_LIST, &[]).0, Status::NotSupported);
        }
        assert_eq!(admin(&mut ram, rw, true, protocol::ROLLBACK, 0, &protocol::text8s(&["s"])).0, Status::NotSupported);
        let mut device = store.into_device();
        assert!(taajfs::check::check(&mut device).unwrap().problems.is_empty());
    }

    /// The tree a request replaces (j114-rest-1): a roll back the live
    /// one, a clone made or deleted the clone's, anything else none - and
    /// none on a channel the request will be refused on, so that the
    /// service looks at nothing for it.
    #[test]
    fn the_tree_a_request_replaces() {
        let message = |op, number, data: &[u8]| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name: "", number, data }.encode(&mut message).unwrap();
            message[..n].to_vec()
        };
        let rollback = message(protocol::ROLLBACK, 0, &protocol::text8s(&["s"]));
        let made = message(protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["s", "c"]));
        let deleted = message(protocol::CLONE, protocol::SNAP_DELETE, b"c");
        let listed = message(protocol::CLONE, protocol::SNAP_LIST, &[]);
        let snapshot = message(protocol::SNAPSHOT, protocol::SNAP_TAKE, b"s");
        let allowed = |m: &[u8]| replaced_tree(Access::ReadWrite, true, m);
        assert_eq!(allowed(&rollback).as_deref(), Some(""));
        assert_eq!(allowed(&made).as_deref(), Some(".clones/c"));
        assert_eq!(allowed(&deleted).as_deref(), Some(".clones/c"));
        assert_eq!(allowed(&listed), None);
        assert_eq!(allowed(&snapshot), None, "a snapshot taken changes no tree");
        for m in [&rollback, &made, &deleted] {
            assert_eq!(replaced_tree(Access::ReadOnly, true, m), None, "a read-only root channel is refused");
            assert_eq!(replaced_tree(Access::ReadWrite, false, m), None, "a file's channel is refused");
        }
    }

    /// SNAP_LIST_TIMED (j114-rest-1): each name with when it was taken or
    /// made, in name order; SNAP_LIST still the names alone; refused as
    /// SNAP_LIST is; and a name past 255 bytes or a list past a message
    /// never sent half.
    #[test]
    fn snapshots_and_clones_are_listed_with_their_times() {
        fn at_1765000000() -> u64 {
            1_765_000_000_000_000_000
        }
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        store.set_clock(at_1765000000);
        let rw = Access::ReadWrite;
        ask(&mut store, rw, WRITE, "f", b"x");
        for name in ["b", "a"] {
            assert_eq!(admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, name.as_bytes()).0, Status::Ok);
        }
        assert_eq!(admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_TAKE, &protocol::text8s(&["a", "c"])).0, Status::Ok);
        let (status, payload) = admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_LIST_TIMED, &[]);
        assert_eq!(status, Status::Ok);
        assert_eq!(protocol::timed_list(&payload).unwrap(), [("a", 1_765_000_000_000_000_000), ("b", 1_765_000_000_000_000_000)]);
        let (status, payload) = admin(&mut store, rw, true, protocol::CLONE, protocol::SNAP_LIST_TIMED, &[]);
        assert_eq!((status, protocol::timed_list(&payload).unwrap()), (Status::Ok, vec![("c", 1_765_000_000_000_000_000)]));
        assert_eq!(protocol::text8_list(&admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_LIST, &[]).1).unwrap(), ["a", "b"]);
        assert_eq!(admin(&mut store, Access::ReadOnly, true, protocol::SNAPSHOT, protocol::SNAP_LIST_TIMED, &[]).0, Status::ReadOnly);
        assert_eq!(admin(&mut ram::RamStore::new(), rw, true, protocol::CLONE, protocol::SNAP_LIST_TIMED, &[]).0, Status::NotSupported);
        // The records read back whole, or not at all.
        let mut out = Vec::new();
        protocol::timed(&mut out, "x", 7);
        assert_eq!(protocol::timed_list(&out), Some(vec![("x", 7)]));
        assert_eq!(protocol::timed_list(&out[..out.len() - 1]), None);
        assert_eq!(protocol::timed_list(&out[..5]), None);
        assert_eq!(protocol::timed_list(&[]), Some(vec![]));
        // As many as fit, each whole: 40 snapshots of 20-byte names.
        for n in 0..40 {
            admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_TAKE, alloc::format!("snapshot-{n:011}").as_bytes());
        }
        let (status, payload) = admin(&mut store, rw, true, protocol::SNAPSHOT, protocol::SNAP_LIST_TIMED, &[]);
        assert_eq!(status, Status::Ok);
        let listed = protocol::timed_list(&payload).unwrap();
        assert!(payload.len() < MESSAGE_MAX && listed.len() == 42 || payload.len() + 29 > MESSAGE_MAX - 1, "{} of 42 in {} bytes", listed.len(), payload.len());
    }

    #[test]
    fn quotas_are_set_and_said_and_held_to_through_the_protocol() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let rw = Access::ReadWrite;
        assert_eq!(admin(&mut store, rw, true, protocol::QUOTA_GET, 0, &[]).0, Status::NotSupported, "none kept yet");
        ask(&mut store, rw, WRITE, "mine", &[7; 3000]);
        assert_eq!(admin(&mut store, rw, true, protocol::QUOTA_SET, 0, &limits(1000, 0)).0, Status::Ok);
        let (status, payload) = admin(&mut store, rw, true, protocol::QUOTA_GET, 0, &[]);
        assert_eq!(status, Status::Ok);
        let records: Vec<(u32, [u64; 4])> = protocol::quota_records(&payload).collect();
        assert_eq!(records.len(), 1);
        let (owner, [block_limit, file_limit, blocks, files]) = records[0];
        assert_eq!((owner, block_limit, file_limit), (0, 1000, 0));
        // (3000 bytes: in its inode, on a volume of 19 - the inode alone.)
        assert!(blocks >= 1 && files >= 1, "{blocks} blocks, {files} files");
        // An owner with nothing: zeros. All: each with a limit or use.
        assert_eq!(protocol::quota_records(&admin(&mut store, rw, true, protocol::QUOTA_GET, 77, &[]).1).next(), Some((77, [0; 4])));
        admin(&mut store, rw, true, protocol::QUOTA_SET, 5, &limits(9, 9));
        let all: Vec<u32> = protocol::quota_records(&admin(&mut store, rw, true, protocol::QUOTA_GET, protocol::ALL_OWNERS, &[]).1).map(|r| r.0).collect();
        assert_eq!(all, [0, 5]);
        // Held to: a write past the limit is Quota (EDQUOT in libc).
        admin(&mut store, rw, true, protocol::QUOTA_SET, 0, &limits(blocks, 0));
        assert_eq!(ask(&mut store, rw, WRITE, "more", &[1; 5000]).0, Status::Quota);
        // Wrong forms.
        assert_eq!(admin(&mut store, rw, true, protocol::QUOTA_SET, 0, &[1, 2, 3]).0, Status::BadRequest);
        assert_eq!(admin(&mut store, rw, true, protocol::QUOTA_SET, 1 << 40, &limits(1, 1)).0, Status::BadRequest);
        // Elsewhere: not kept.
        assert_eq!(admin(&mut ram::RamStore::new(), rw, true, protocol::QUOTA_GET, 0, &[]).0, Status::NotSupported);
    }

    #[test]
    fn a_volume_grows_online_to_its_disk_and_shrinks_only_when_asked_to() {
        let mut device = MemDevice::new(1024);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let rw = Access::ReadWrite;
        ask(&mut store, rw, WRITE, "kept", b"through the growth");
        let size = |payload: &[u8]| (protocol::number(payload).unwrap(), protocol::number(&payload[8..]).unwrap());
        let (status, payload) = admin(&mut store, rw, true, protocol::RESIZE, 600, &[]);
        assert_eq!((status, size(&payload)), (Status::Ok, (512, 600)));
        assert_eq!(admin(&mut store, rw, true, protocol::RESIZE, 2000, &[]).0, Status::TooBig, "past the disk");
        assert_eq!(admin(&mut store, rw, true, protocol::RESIZE, 300, &[]).0, Status::BadRequest, "smaller, not asked to be");
        let (status, payload) = admin(&mut store, rw, true, protocol::RESIZE, 0, &[]);
        assert_eq!((status, size(&payload)), (Status::Ok, (600, 1024)), "to the disk's size");
        assert_eq!(store.total_blocks(), 1024);
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        assert_eq!(store.total_blocks(), 1024);
        assert_eq!(ask(&mut store, rw, protocol::READ, "kept", &[]).1, b"through the growth");
        assert_eq!(admin(&mut ram::RamStore::new(), rw, true, protocol::RESIZE, 0, &[]).0, Status::NotSupported);
        // Smaller (shrink-1), when asked to be: a file past the new end
        // moved below it.
        let small = protocol::RESIZE_SMALLER;
        // 70 files of 8 blocks (a piece in each): the next file is past
        // block 560.
        let fill = 70;
        for i in 0..fill {
            for block in 0..8u64 {
                let mut message = [0u8; MESSAGE_MAX];
                let length = Request { op: WRITE, name: &format!("fill{i}"), number: block * 4096, data: b"a piece" }.encode(&mut message).unwrap();
                let mut reply = [0u8; MESSAGE_MAX];
                serve(&mut store, rw, &message[..length], &mut reply);
                assert_eq!(Status::from_u8(reply[0]), Status::Ok);
            }
        }
        ask(&mut store, rw, WRITE, "high", b"written past block 600");
        // The last ten kept: 80 blocks.
        for i in 0..fill - 10 {
            ask(&mut store, rw, protocol::REMOVE, &format!("fill{i}"), &[]);
        }
        assert_eq!(admin(&mut store, rw, true, protocol::RESIZE, 60, small).0, Status::Full, "does not fit");
        assert_eq!(admin(&mut store, rw, true, protocol::RESIZE, 2000, small).0, Status::BadRequest, "not smaller");
        assert_eq!(admin(&mut store, rw, true, protocol::RESIZE, 0, small).0, Status::BadRequest, "smaller than what?");
        assert_eq!(admin(&mut store, Access::ReadOnly, true, protocol::RESIZE, 300, small).0, Status::ReadOnly);
        let (status, payload) = admin(&mut store, rw, true, protocol::RESIZE, 300, small);
        assert_eq!((status, size(&payload)), (Status::Ok, (1024, 300)));
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        assert_eq!(store.total_blocks(), 300);
        assert_eq!(ask(&mut store, rw, protocol::READ, "high", &[]).1, b"written past block 600");
        assert_eq!(ask(&mut store, rw, protocol::READ, "kept", &[]).1, b"through the growth");
        assert_eq!(admin(&mut ram::RamStore::new(), rw, true, protocol::RESIZE, 10, small).0, Status::NotSupported);
        let mut device = store.into_device();
        assert!(taajfs::check::check(&mut device).unwrap().problems.is_empty());
    }

    #[test]
    fn a_trim_runs_in_steps_and_says_how_many_it_told() {
        let mut device = MemDevice::new(1024);
        format_volume(&mut device, 1024).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        let rw = Access::ReadWrite;
        for name in ["g1", "g2", "g3", "g4"] {
            assert_eq!(ask(&mut store, rw, WRITE, name, &[3; 12_000]).0, Status::Ok);
            ask(&mut store, rw, protocol::REMOVE, name, &[]);
        }
        ask(&mut store, rw, WRITE, "after", b"x");
        store.trim_start().unwrap();
        assert_eq!(store.trim_start(), Err(Status::Busy));
        let mut steps = 0;
        let told = loop {
            steps += 1;
            if let Some(told) = store.trim_step(100).unwrap() {
                break told;
            }
        };
        assert!(steps >= 10 && told > 900, "{steps} steps, {told} told");
        assert_eq!(store.trim_step(100), Err(Status::BadRequest), "none under way");
        // A store with no disk that takes discards.
        assert_eq!(ram::RamStore::new().trim_start(), Err(Status::NotSupported));
    }

    #[test]
    fn administrative_requests_only_on_the_root_channel_that_may_change_files() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 256).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        for op in [protocol::QUOTA_GET, protocol::QUOTA_SET, protocol::RESIZE] {
            let data = if op == protocol::QUOTA_SET { limits(1, 1) } else { Vec::new() };
            assert_eq!(admin(&mut store, Access::ReadOnly, true, op, 0, &data).0, Status::ReadOnly, "op {op}: read-only");
            assert_eq!(admin(&mut store, Access::ReadWrite, false, op, 0, &data).0, Status::NotPermitted, "op {op}: an opened node's channel");
        }
        assert_eq!(store.total_blocks(), 256, "nothing grown");
        assert_eq!(admin_allowed(Access::ReadOnly, true), Err(Status::ReadOnly));
        assert_eq!(admin_allowed(Access::ReadWrite, false), Err(Status::NotPermitted));
        assert_eq!(admin_allowed(Access::ReadWrite, true), Ok(()));
        // Other requests are not serve_admin's.
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request::new(STAT, "", 0).encode(&mut message).unwrap();
        assert!(serve_admin(&mut store, Access::ReadWrite, true, &message[..n], &mut [0u8; MESSAGE_MAX]).is_none());
    }

    // ---- the raise to 19 at the first small write (inline-1) ----------------

    #[test]
    fn a_volume_of_18_mounted_and_read_stays_18_until_a_small_file_is_written() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut volume = taajfs::Volume::mount(device).unwrap();
        volume.put("notes", b"written at 18").unwrap();
        volume.set_quota(0, 0, 0).unwrap();
        assert_eq!(volume.superblock().version, 18);
        let device = volume.into_device();
        let before = device.blocks.clone();
        // Mounted by the file service, read every way: not written.
        let mut store = DiskStore::mount(device).unwrap();
        assert_eq!(ask(&mut store, Access::ReadOnly, protocol::READ, "notes", &[]).1, b"written at 18");
        assert_eq!(ask(&mut store, Access::ReadWrite, protocol::READ, "notes", &[]).1, b"written at 18");
        assert_eq!(ask(&mut store, Access::ReadWrite, STAT, "notes", &[]).0, Status::Ok);
        assert_eq!(ask(&mut store, Access::ReadWrite, protocol::LIST, "", &[]).0, Status::Ok);
        // A read-only channel's write is refused before the store: still
        // nothing written.
        assert_eq!(ask(&mut store, Access::ReadOnly, WRITE, "small", b"no").0, Status::ReadOnly);
        let device = store.into_device();
        assert!(device.blocks == before, "a mount, reads and a refused write wrote nothing");
        let mut store = DiskStore::mount(device).unwrap();
        // The first small file raises it - to 22 since j115-3 (commit
        // records), the same first change - with its files inline.
        assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "small", b"yes").0, Status::Ok);
        let volume = taajfs::Volume::mount(store.into_device()).unwrap();
        assert_eq!(volume.superblock().version, taajfs::format::VERSION_RECORD);
        assert_ne!(volume.superblock().features() & taajfs::format::FEATURE_INLINE, 0);
    }

    // ---- the volume id (volid-1) ----------------------------------------------

    fn test_id() -> [u8; 16] {
        *b"from the service"
    }

    #[test]
    fn a_volume_gets_its_id_at_its_first_change_and_space_says_it() {
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut volume = taajfs::Volume::mount(device).unwrap();
        volume.put("notes", b"before any id").unwrap();
        // (Of 18: the mount raises a volume below 8 to it, as it always
        // has - this is about what is written past that.)
        volume.set_quota(0, 0, 0).unwrap();
        let device = volume.into_device();
        let before = device.blocks.clone();
        let mut store = DiskStore::mount(device).unwrap();
        store.set_volume_id_source(test_id);
        // Read every way, SPACE asked, a read-only write refused: no id,
        // nothing written.
        assert_eq!(ask(&mut store, Access::ReadOnly, protocol::READ, "notes", &[]).1, b"before any id");
        assert_eq!(ask(&mut store, Access::ReadWrite, STAT, "notes", &[]).0, Status::Ok);
        let (status, payload) = ask(&mut store, Access::ReadOnly, protocol::SPACE, "", &[]);
        assert_eq!(status, Status::Ok);
        assert_eq!(protocol::Space::decode(&payload).unwrap().volume_id, None);
        assert_eq!(ask(&mut store, Access::ReadOnly, WRITE, "new", b"no").0, Status::ReadOnly);
        let device = store.into_device();
        assert!(device.blocks == before, "nothing written before a change");
        // The first change: the id, said by SPACE, and after a remount.
        let mut store = DiskStore::mount(device).unwrap();
        store.set_volume_id_source(test_id);
        assert_eq!(ask(&mut store, Access::ReadWrite, WRITE, "new", b"yes").0, Status::Ok);
        let payload = ask(&mut store, Access::ReadOnly, protocol::SPACE, "", &[]).1;
        assert_eq!(payload.len(), protocol::SPACE_BYTES + protocol::VOLUME_ID_BYTES);
        assert_eq!(protocol::Space::decode(&payload).unwrap().volume_id, Some(test_id()));
        let mut store = DiskStore::mount(store.into_device()).unwrap();
        let payload = ask(&mut store, Access::ReadOnly, protocol::SPACE, "", &[]).1;
        assert_eq!(protocol::Space::decode(&payload).unwrap().volume_id, Some(test_id()));
        // A client of before reads SPACE's first bytes as they were.
        let old = protocol::Space::decode(&payload[..protocol::SPACE_BYTES]).unwrap();
        assert_eq!((old.blocks, old.volume_id), (512, None));
    }
}
