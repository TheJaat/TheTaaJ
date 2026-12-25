# K264, unix-named-1: named AF_UNIX sockets - bind, listen, connect and accept on a path, the file service the meeting place and never the carrier

*Journal entry · TheJat-WSL, 2026-12-25. From MaK-WSL's j115-files-1 (TheTaaJ b9e466cd4, TheKernel 7e953749, which holds j29-paged-1), with pipe-capacity-1 (and so k264-6) merged in; branch `unix-named-1` in both.*

## Step 0: what was there before

- **The item**: K264's row (docs/items/era-25.md) - CPython ported; its fifth to seventh steps (k264-4/5/6) and pipe-capacity-1 are mine. Named AF_UNIX sockets are not a row of their own: k264-5's journal designed them ("Named AF_UNIX sockets: the design (not built here)") and left them for a file protocol change near J115. No branch builds them (`git branch -r | grep -i -E 'unix|named|sock'`: only named-sem-1, POSIX semaphores).
- **libc's AF_UNIX** (libc/src/sockets.rs, origin/k264-6 43003de46): socketpair(AF_UNIX, SOCK_STREAM) of one plain channel (`Is::Pair`, k264-4), and socket(AF_UNIX) an `Is::Unnamed` that bind, connect and listen refuse EOPNOTSUPP. CPython's multiprocessing carries a patch hunk that takes its Listener to 127.0.0.1 for want of them (k264-5).
- **pipe-capacity-1** (4ca2745dc, TheKernel 65469dbd): stream channels (channel_create's STREAM flag): 64 KiB however small the writes, a reader takes what it asks for. It holds k264-6, so one merge brought both; libc's socketpair still made a plain channel ("left for k264-5's lane").
- **The file service**: `Access` is the channel's (ReadWrite on the root's read-write channel, ReadOnly otherwise), narrowed by a user's view (K108: other homes and private paths NotFound, outside the home read only); `Nodes::resolve` turns a name sent on a channel into a path and that access. Requests with a second handle (OPEN, WATCH, the streams, WRITE_FROM) are told apart in serve.rs's dispatch. /shm (shm.rs, J59) is the one table of names the service keeps in memory only. /tmp is a second file service on the memory store (ram.rs); /home and the rest are TaajFS (disk.rs).
- **TaajFS**: VERSION_RECORD = 22 on this base. MaK's live-links-1 (unmerged) takes 23 and 24 (stack.md). A socket node on the disk needs a number of its own: 25 asked for (the coordinator's mailbox 466 to MaK-WSL); built as the last commit so it can be renumbered or dropped; **agreed with MaK-WSL (mail 580)**: 25 is this branch's, raised only when a volume's first socket node is written.
- **Users and processes**: getuid is 0 for every program (libc/c/users.c); getpid is the kernel's process id; a channel message carries no sender identity.
- **Rust std** (ports/rust/std-taaj.patch): taaj is a unix target, so std's os::unix::net is libc's socket calls with a sockaddr_un.

## The design (written before the code)

**What a named socket is, and who holds what**:
- **The name** is a node in the file system - a new node kind, `Kind::Socket` (3) in the file protocol's Described and listings (an older client takes it for a file) - listed, stat'ed (S_IFSOCK), renamed and removed like any. It holds nothing but its name (and on TaajFS its owner, group and mode). It is made by bind and taken away by unlink, as on Unix; it outlives its listener (connect to it then: ECONNREFUSED), and a program that binds a path a stale socket holds gets EADDRINUSE - so programs unlink first, as they do on Linux.
- **The listener** is a channel the binding program makes: it keeps one end, and gives the other to the file service with the bind request. That end is the only thing the service keeps for the name, in memory (a table keyed by the node's path, moved by a rename, dropped by a remove): it is the listener's *port*. Nothing else reaches the listening program through the name.
- **A connection** is a channel the connecting program makes (a stream channel for SOCK_STREAM, plain for SOCK_SEQPACKET, so its messages keep their boundaries): it keeps one end and sends the other with its connect request. The service, after the checks below, sends that end to the listener over the held port, in one message, and answers the connector. From then on the two programs talk over their own channel - the data path is socketpair's, unchanged - and the service is out of it, as the registry is once it has answered a lookup. The service never carries a byte of the connection and never keeps an end of it.

**No ambient authority** - every step is a capability the caller already holds:
- **bind** goes on the caller's own file channel, through its own mounts, as CREATE would: the node is made only where that channel may change files (ReadOnly otherwise: EACCES), and only where its view shows (NotFound: ENOENT). Owning the port end is what makes a program the listener: nobody else can take connections from that name, and the name can only be made by a channel that could have made a file there.
- **connect** needs, like opening a file to write it (POSIX: write permission on the socket file), a channel that reaches the node with write access: a path outside the caller's view is NotFound (ENOENT), one it may only read is refused (EACCES), the same `Nodes::resolve` that guards every file. A program without a channel to that file service (no `tmp`, no `files`) cannot name the node at all. What it gets is only the connection it made itself: never the port, never another connection.
- **accept** takes the next message on the port: a connection end (moved by the kernel, rights checked) and nothing else.
- **The service** gains no authority it did not have: it holds the port end only to forward connection ends into it; it cannot read the listener's connections.
- **Credentials (SO_PEERCRED)**: the kernel does not tell a receiver who sent a message, so a peer's pid is what its own libc said with the request (bind's and connect's `data`), passed on by the service - a claim, not proof; uid and gid are 0, as getuid says for every program here. Said in the code and here: it must not be used for a decision until the kernel can vouch for a sender (a K-item for then).

**The protocol** (idl/files.idl, version 3 additions; LONG + 53 and 54):
- `SockBind` 117: `name` the path, `number` the socket's type (1 SOCK_STREAM, 5 SOCK_SEQPACKET), `data` the mode (u32) and the binder's pid (u32); handles: the answer channel, then the port end. Exists (EADDRINUSE) if the name is there - whatever it is; ReadOnly (EACCES); NotFound (ENOENT) for a directory not there; NotSupported where the store has no socket nodes (FAT, ext4, NTFS, /proc, /dev: EOPNOTSUPP); Full past the table's limit (ENOBUFS).
- `SockConnect` 118: `name`, `number` the type, `data` the connector's pid (u32); handles: the answer channel, then the connection end. Answered Ok and the listener's pid (u32); NotFound (ENOENT); ReadOnly (EACCES); Refused (new status 31: ECONNREFUSED) for a node that is no socket, a socket whose listener is gone or was never bound in this service's life; WrongType (new status 32: EPROTOTYPE) for another type; WouldBlock (26) when the port's queue is full (EAGAIN non-blocking; a blocking connect tries again until there is room or a signal ends it).
- `Remove` on a socket node: as for a file - the name gone, and the service lets go of the port (the listener reads its port closed: no more connections come; those accepted stay). `Rename`: the port follows the node.
- The connection message on the port: one byte (0x43, 'C'), the connector's pid (u32), and the connection end as its one handle.

**Cleanup when the listener dies**: its end of the port closes with it; the service's next send into it finds the peer closed: the connect is Refused and the entry dropped. A bind that finds the table full first drops every entry whose listener is gone. The node stays, as on Linux, until unlinked.

**libc** (sockets.rs): socket(AF_UNIX, SOCK_STREAM or SOCK_SEQPACKET) is a `Fresh` unix socket; bind makes the port and sends SockBind (the socket becomes `UnixBound`, listen makes it `UnixListening`; connections that come between bind and listen wait for listen, as TCP's do here - Linux refuses them); accept receives a connection end and makes a pair's end of it (`Is::Pair`, with the names: getsockname the bound path, getpeername unnamed); connect makes the channel, sends SockConnect, and becomes a pair's end whose peer is the path it named. read, write, send, recv, poll, shutdown, EPIPE and SIGPIPE are the pair's code. SOCK_STREAM socketpairs become stream channels too (pipe-capacity-1). Abstract names (a leading NUL) and SOCK_DGRAM names: EOPNOTSUPP, said below.

**Why not the others** (k264-5's reasons stand): the registry's names are capabilities made by init and login, not paths a program makes; a second table of names in libc or a new service would be a namespace ls, rm and stat do not see; TCP on 127.0.0.1 behind a file needs `net` and lets any program with `net` past the path's permission.

## What was done

**The file service** (fileserver/, user/src/bin/common/serve.rs):
- `Kind::Socket` (3) in the protocol, with two new statuses, `Refused` (31) and `WrongType` (32), and two requests, `SockBind` (117) and `SockConnect` (118), in idl/files.idl (`make idl` wrote protocols/, docs/protocols/files.md and abi.lock).
- `Store::make_socket` (NotSupported unless a store says otherwise): the memory store (/tmp, ram.rs) and, in the last commit, TaajFS (disk.rs) make one; mounts pass it on; the lost store and the packages refuse. Every other request treats a socket node as a file that has no bytes: OPEN, MAP, streams and SIZE are NotSupported, a path through one NotDirectory, stat and listings say socket.
- fileserver/src/sockets.rs (new): `Ports`, the table of listeners' ports by path (256 at most: a bind into a full table first lets go of those whose listener is gone), with `bind`, `connect`, `renamed`, `removed`; and `bind_node` / `connect_node`, the checks of the design (CREATE's for a bind, opening-for-write's for a connect), on `Nodes::resolve` as every request.
- serve.rs: the two requests in the dispatch beside OPEN's; REMOVE and RENAME tell the table when they succeed; the hold (K146) keeps each port as `port.N` (the bytes: type, pid, path), so a restarted service has its listeners back - each only if its node is still a socket.
- user/src/files.rs: `Files::sock_bind` and `sock_connect` (the port a plain channel; a connection a stream channel for SOCK_STREAM, plain for SOCK_SEQPACKET).
- The tools that match on a node's kind: ls (a magenta "socket"), cp (not copied, said), shell, httpd, libc's stat (S_IFSOCK, DT_SOCK).

**libc** (libc/src/sockets.rs, pipes.rs, status.rs, descriptors.rs; sys/socket.h, sys/un.h):
- bind of an AF_UNIX SOCK_STREAM or SOCK_SEQPACKET socket: the mode 0777 less the umask, the node made, the socket `UnixBound`; listen marks it; accept takes the next 'C' message and makes a pair's end (`Is::Pair`) with the listener's path as its name and the client's pid; a non-blocking accept with nothing there is EAGAIN, and a port the service let go of (unlink) is EAGAIN too, or a blocking wait a signal ends.
- connect: the channel made, SockConnect sent; WouldBlock tried again every 2 ms until there is room or a signal (EINTR); the socket becomes a pair's end whose peer is the path.
- getsockname, getpeername (sockaddr_un, the path and its NUL; an unnamed end the family alone), SO_TYPE, SO_PEERCRED (`struct ucred`: the pid the peer's library said, uid and gid 0), poll on a listener (a 1-byte receive peeks at the port).
- SOCK_SEQPACKET (cheap: plain channels keep records): socketpair and named, records read whole or cut to the room (`Reader::read_record`), past a message's 16383 bytes EMSGSIZE. SOCK_STREAM socketpairs are stream channels now (pipe-capacity-1's flag).
- The status mapping: Exists EADDRINUSE, ReadOnly EACCES, Refused ECONNREFUSED, WrongType EPROTOTYPE, NotSupported EOPNOTSUPP, Full ENOBUFS.
- Not built, said EOPNOTSUPP: abstract names, SOCK_DGRAM names; listen on an unbound socket is EINVAL (no autobind).

**CPython**: ports/python/python-taaj.patch loses its multiprocessing/connection.py hunk (k264-5: "When named AF_UNIX sockets come, the hunk goes"): a Listener, and every Manager, listens on an AF_UNIX path in its temporary directory again, as on Linux.

**Rust std**: os::unix::net (UnixListener, UnixStream) is built for taaj already (std/src/os/unix/mod.rs has no cfg on it) and is libc's socket calls with a sockaddr_un, so it is these calls; not run here.

**TaajFS** (the last commit, version 25, agreed with MaK-WSL in mail 580): `TYPE_SOCKET` (6), an inode with no bytes and no blocks, its owner, group and mode as a file's; `Volume::make_socket` raises the volume to `VERSION_SOCKETS` = 25 (after 8, in commits of their own, `raise_version`'s way) only when the first one is written; 23 and 24 are refused (MaK's live-links-1's). Read, write, truncate, touch and a file put over one: `Error::IsSocket` (NotSupported); a rename onto one replaces it, a hard link, set_mode and set_owner work; quotas charge its inode; check.rs knows the kind on a volume of 25 and finds one with bytes.

## Bugs

1. **A check that let a socket node with bytes through** (found by mutant 15, before any commit): check.rs's new socket rule (size 0, no blocks, nothing inline) could be weakened and no test failed.
   - **Evidence:** the mutant `size != 0 && block_count != 0` passed the whole taajfs suite.
   - **Fix:** a test that forges one (`a_socket_node_with_bytes_is_damage_a_check_finds`: an inode of 5 bytes, its entry agreeing, so only the socket rule can find it).
   - **Proof:** the mutant caught by that test; the rule as written passes it.

No other bug was found: the checks below passed the first time they ran on TheTaaJ.

## Tests

- **Host**: fileserver 256 + 7 + 3 (8 of them sockets': the table, the checks of bind and connect, renames and removes, the hold, a TaajFS socket node kept across a remount); taajfs 426 + 22 + 24 + 8 (3 new: the node, its damage, its quota charge; the superblock test refuses 23 and 24); `make libc-test`; tfstool-rs builds.
- **clib** (libc/programs/clib.c, `named_sockets`, and `clib pairs` runs it alone): bind in /tmp, S_ISSOCK, getsockname; EADDRINUSE (the path again, and a stale node), EINVAL (bound twice); listen, poll (nothing, then a connection waiting), a non-blocking accept's EAGAIN; two clients accepted and their bytes kept apart, echo back, 40000 bytes in order, the end after a close; getpeername, getsockname of each end; SO_PEERCRED (pid, uid, gid) and SO_TYPE; ECONNREFUSED to a file, ENOENT to nothing, EPROTOTYPE across types; the node not opened as a file; EACCES binding in /system (the program may not write there); EOPNOTSUPP for an abstract name and a SOCK_DGRAM name, EINVAL listening unbound; a rename (the old name ENOENT, the new one reaches the listener); unlink (ENOENT after, the listener takes no more, an accepted connection still carries bytes); ECONNREFUSED after its listener closed; SOCK_SEQPACKET named, its records kept; a listener in another program (clib `unix-listener`, posix_spawn'd): its echo, then ECONNREFUSED once that program has ended. The SOCK_SEQPACKET socketpair: records, a record cut to the room and its rest dropped, EMSGSIZE past 16383 bytes, the end. In `make boot64-test`: "library: 852 checks, all passed".
- **CPython** (`make python64-suite`, k264-6's PYTHON_SUITE_IGNORE; host; k264-5 or k264-6; now):

| module | host | before | unix-named-1 | why |
|---|---|---|---|---|
| test_socket | 515/746 s231 | 225/745 f3 e166 s351 (k264-6) | 321/745 f33 e40 s351 | TestUnixDomain, the Unix stream recvmsg/sendmsg classes, bindSock to a path: pass. Left: the SCM_RIGHTS classes (30 fail now, erred before: sendmsg's control data EOPNOTSUPP, no descriptors over a socket), testRecvmsgPeek (MSG_PEEK: Unix, TCP and UDP alike), testUnencodableAddr (a path not UTF-8: EINVAL) |
| test_asyncio.test_unix_events | 89/89 | 69/89 f1 e6 s13 (k264-5) | 74/89 f0 e5 s10 | the unix servers and connections pass; the five left are TestFork (no fork) |
| test_multiprocessing_spawn.test_manager | 69/82 s13 | no counts, hung (k264-5) | 65/80 s15, all pass | a Manager on an AF_UNIX path, the patch hunk gone |
| test_multiprocessing_spawn.test_misc | 72/81 s9 | 53/80 f6 e9 s12 (k264-5) | 54/80 f5 e9 s12 | the same causes as before (posix_spawn's passfds, start methods without fork) |
| test_concurrent_futures.test_wait | 33/33 | 17/33 e16 (k264-5) | 17/33 e16 | unchanged: fork's |

- **Hand mutants**, each alone, the crate's tests run (`mutants.py` in the lane's scratchpad):

| # | Where | Mutant | Caught by |
|---|---|---|---|
| 1 | sockets.rs connect | the type not compared | a_port_takes_connections_of_its_type_until_its_listener_goes |
| 2 | sockets.rs connect | a closed port kept | the same, and the_hold_is_told_... |
| 3 | sockets.rs bind | a full table sweeps nothing | a_full_table_lets_go_of_gone_listeners_first_... |
| 4 | sockets.rs at_or_under | a prefix, not a directory | ports_follow_renames_and_go_with_removes |
| 5 | sockets.rs renamed | the port at the new name not dropped | the same |
| 6 | sockets.rs bind_node | no write check | a_bind_makes_a_socket_node_where_a_file_could_be_made |
| 7 | sockets.rs connect_node | no write check | a_connect_needs_a_socket_a_channel_that_may_write_it_... |
| 8 | sockets.rs connect_node | a file taken for a socket | the same |
| 9 | sockets.rs bind | a stale port at the path kept | a_full_table_... |
| 10 | sockets.rs Port::from_bytes | the type not validated | the_hold_is_told_... |
| 11 | volume.rs put | a file put over a socket | a_socket_is_a_node_of_its_own_kind_... |
| 12 | volume.rs make_socket | no raise to 25 | the same, and a_socket_counts_against_... |
| 13 | format.rs is_valid | 23 and 24 accepted | a_superblock_of_a_volume_over_256_mib_is_new_codes_only |
| 14 | check.rs | a socket with bytes let through | missed, then a_socket_node_with_bytes_is_damage_a_check_finds (bug 1) |
| 15 | disk.rs kind_of | TYPE_SOCKET taken for a file | a_socket_node_is_kept_on_the_disk_and_is_no_file |

- **Boots** (with every change, the TaajFS commit's too; boot64-test also once before it): `make boot64-test` (clib 852 checks, all passed, twice), `make eintr64-test`, `make python64-test` (with the patch's hunk gone), `make fsbench64-test` (the exact blocks each request costs as before but one block fewer read mounting the full volume, which is the base's; times within the runs' spread), `make aarch64-test`, `make quickboot64-test`: all passed.

## What is left, and why

- **SOCK_DGRAM names**: a datagram socket bound to a path is a port with no connection: each sendto would go through the service (a message carried by it) or need a channel per sender. Not built; EOPNOTSUPP. socketpair(AF_UNIX, SOCK_DGRAM) works as before.
- **Abstract names** (a leading NUL): a second table of names nobody can list or protect by permission; EOPNOTSUPP, as the design said. Python's multiprocessing asks for them only on Linux.
- **Autobind** (listen or connect of an unbound socket giving it a name): EINVAL for listen; a client's own name is unnamed, which Linux also gives a client that never bound.
- **SCM_RIGHTS** (descriptors over a socket): a channel could carry handles, but a descriptor is more than its handle in libc (its kind, its state); test_socket's 30 SCM_RIGHTS failures and multiprocessing's forkserver wait for it.
- **MSG_PEEK** on a pair's end: not here for any socket family (TCP's and UDP's testRecvmsgPeek fail too).
- **The peer's pid is a claim**: SO_PEERCRED says what the peer's libc sent. When the kernel can say who sent a message (a K-item for then), the service should vouch for it; nothing here may decide on it.
- **A connect before listen** waits in the port's queue, as TCP's here, where Linux refuses it.
- **Rust's UnixListener/UnixStream**: built on these libc calls; not run on TheTaaJ here (no std program uses them yet).
- **A socket node on a FAT, ext4 or NTFS volume**: NotSupported (EOPNOTSUPP): those stores have no node kind for it.

## The goals

A Unix program's named sockets - a server binding a path, clients connecting to it, a Manager in Python - with the path's permissions the only door: the file service introduces the two ends and is out of the way after; the bytes go over a channel the two programs hold, never through anyone else. And a disk format raised only by a volume that holds the new kind.

## Testing note

| Do | You should see |
|---|---|
| `cd /tmp`, then a C program that binds `/tmp/s.sock`, listens and accepts, and `ls /tmp` | the node listed as `socket  s.sock` (magenta); a C `stat` of it says S_IFSOCK |
| A second program connects to `/tmp/s.sock` and writes | the first reads it; unlink, then a connect: ENOENT |
| Bind a path in your home on the disk | works; `tfstool check` of the disk says version 25 |
| Python: `multiprocessing.Manager()` | starts and answers (its server on an AF_UNIX path in the temporary directory) |

Automated: `make boot64-test` (clib: "library: N checks, all passed", named_sockets among them), host tests in fileserver/ and taajfs/ (`cargo test --release`), `make python64-test`; CPython's suite: `make python64-suite PYTHON_SUITE="test_socket test_asyncio.test_unix_events test_multiprocessing_spawn.test_manager"` beside the table above.
