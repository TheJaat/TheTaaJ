# K264, unix-named-2: named AF_UNIX sockets after review - a client's share of the ports, a refused send that keeps the listener, a port tied to its node, one name per socket, nobody's credentials

*Journal entry · TheJat-WSL, 2026-12-25. From unix-named-1 (TheTaaJ c310c2a3e, TheKernel 5376423d); branch `unix-named-2` in both, new commits only. The fixes an independent review of unix-named-1 asked for, and then those a second review of this branch asked for (2026-12-26, "Bugs found by the second review").*

## Step 0: what was there before

- **The item**: K264 (docs/items/era-25.md), its named AF_UNIX sockets built in unix-named-1 (docs/journal/1503-unix-named-1.md: the design, the file service the meeting place, never the carrier). unix-named-1 is pushed and not merged (`git merge-base --is-ancestor origin/unix-named-1 origin/main`: no; 31 commits past main). No other branch builds on it (`git branch -r | grep -i -E 'unix|named'`: unix-named-1, and named-sem-1, POSIX semaphores).
- **The review's findings, checked against the code before anything was changed** (each one held):
  - fileserver/src/sockets.rs: PORTS_MAX (256) is the only limit - one program with a directory it may write binds 256 sockets and every other bind in that service is ENOBUFS until it lets go.
  - serve.rs `socket_request`: every send error but QueueFull became `Sent::Closed`, and `Ports::connect` then dropped a live listener's port.
  - SO_PEERCRED said uid 0 and gid 0 - root, to any code written for Linux - and a pid the connector chose.
  - Ports were kept by path alone: a ROLLBACK, a clone deleted and made again, or a volume mounted over the path brings another node to the same path, and connects reached the old listener.
  - `link` of a socket node worked on TaajFS (unix-named-1's own test linked one): a second name reached the node without its port.
  - The port a binder brings and the end a connector brings were never checked; the connection message's first byte, 'C' (0x43), is LONG + 3, WRITE.
  - TaajFS's `make_socket` raised the volume to 25 before the change that a quota could refuse; the service made the node before it knew the table had room.
  - tools/tfstool-rs did not know TYPE_SOCKET (`ls`, `dump`).
  - `Superblock::is_valid` refuses 23 and 24 (MaK-WSL's live-links-1's numbers).
- **How the service tells clients apart**: no existing per-client limit to copy - the kernel does not say who sent a message, and the root's two channels are shared by every program given them. What the service does know is which channel a request came on, and each session's channels are its own: session.rs hands a session its view of the disk (OPEN with open::VIEW on the root) and its directory in /tmp (an OPEN on the tmp service's root); j115-13 gives a program a private root (a twin of the root). So a *client* is built here: a node opened on a root's channel starts one, and nodes opened from it (and twins) are that client's.
- **The kernel's message account**: a queued message's bytes are charged to its sender (ipc.rs, K103: `Object::MessageBytes`, 4 MiB a program, account.rs's OBJECT_LIMITS); a channel holds at most CHANNEL_QUEUE_MAX (32) messages. Each connection is 5 bytes.
- **live-links-1** (origin/live-links-1, c99e8d57e, MaK-WSL's, not merged anywhere): its taajfs/src/format.rs has VERSION_DIR_ATTRIBUTES = 23 (a directory's attributes in the last eight bytes of its first block) and VERSION_BIG_ATTRIBUTES = 24 (attribute lists over several blocks), and VERSION_NEWEST = 24. Neither is on this branch's base.

## The design of each fix (written before the code)

- **D, a client's share**: `Node::client` (nodes.rs): ROOT is client 0, ROOT_READ_ONLY 1; an OPEN (or a VIEW open, or a TWIN) on one of them gets a new number, never given twice while the service runs; an OPEN or TWIN on any other node takes that node's number. A session's view, its /tmp directory and everything opened from them are one client; so is a program's private root. `CLIENT_PORTS_MAX` = 32 ports per client; at the limit a bind first lets go of that client's own ports whose listeners are gone, then is Full (ENOBUFS). PORTS_MAX stays as the bound of the whole table, swept of everyone's gone ports first, as before. (First round: ports a restarted service took back were counted under `RESTORED`, against PORTS_MAX only; the second review showed that wrong - see its bug 1.)
- **E, a refused send**: `Sent::Closed` only for PeerClosed. QueueFull and OutOfMemory are `Sent::Full` (WouldBlock: EAGAIN, a blocking connect tries again); anything else the kernel refuses (InvalidArgument - K66's cycle check - a right missing, not a handle) is `Sent::Refused`: ECONNREFUSED to the connector, the port kept. **Can never-accepting listeners push the service to OutOfMemory?** No: a port takes 32 messages at most (the kernel's QueueFull past them), each 5 bytes, so all 256 ports full hold 40 KiB of the service's 4 MiB MessageBytes - a pending connection already has a backlog, the channel's, and listen's backlog has nothing to add. OutOfMemory is still answered as a refusal for now, never as the listener gone.
- **F, SO_PEERCRED**: uid and gid 65534 (Linux's overflow id, nobody), never 0; said never to be authority in sys/socket.h, libc and here.
- **A port tied to its node**: `Store::socket_identity(path)` - by default the node's stamp; TaajFS's inode stamp is the generation of the commit that made it, which renames and changes of owner, mode and times keep (`set_meta` writes a v8 inode with its stamp; a socket has no bytes to change it) - with the volume's id mixed in, so a node of another volume mounted there, made in a commit of the same number, is not taken for it. The memory store gives a socket a stamp of its own when made. A port keeps the identity of the node it was bound for; a connect compares it with the node there now - another: Refused, the port let go. The hold keeps it too, and a restarted service takes a port back only if the node is still that one. (A roll back to a snapshot taken *after* the bind brings the very node back: the same identity, and its listener keeps it - which is right: it is the node it bound.)
- **One name**: LINK of a socket node is NotPermitted (EPERM) in the service, before any store is asked; TaajFS's `Volume::link` refuses one too (IsSocket).
- **Handle checks**: a bind's port must be a channel's end the service may send on and look at (SEND and RECEIVE: a wait for WRITABLE and one for READY with a deadline already past, which the kernel answers WrongType or AccessDenied for anything else); a connect's end must be a channel's end with SEND (the kernel checks TRANSFER as it moves it). BadRequest otherwise. The connection's first byte is 0xFF: HERE with LONG + 63, which no request is or may be (a host test lists every op), and no version 1 request.
- **No raise for a refused bind**: the service asks the table for room (`Ports::make_room`) after the access and name checks and before `make_socket`; TaajFS's `make_socket` asks the owner's quota (`quota_allows`) before `allow_sockets`.
- **tfstool**: `ls` (both, and in a snapshot) says "socket"; `dump` ends a socket's line with "  socket".
- **23 and 24**: not this branch's to decide; see below.

## What was done

- fileserver/src/nodes.rs: `Node::client`, `Nodes::client`, numbered as above (open, open_view, twinned, restore).
- fileserver/src/sockets.rs: `CLIENT_PORTS_MAX`, `RESTORED`; `Port::client`, `Port::node` (and the node in the hold's bytes); `Ports::make_room` (the client's sweep, then the table's; the channels let go returned even when it is still Full - unix-named-1's bind dropped them unclosed on that path); `Ports::bind` (room, then the stale port at the path replaced); `Ports::connect` (the node compared first; `Sent::Refused`); `Bound`; `bind_node` (Exists before room, room before the node, the identity read back, the node removed if it cannot be); `connect_node` (the identity).
- fileserver/src/lib.rs: `Store::socket_identity`; LINK of a socket NotPermitted (`link_node`, which `answer_request` and `Nodes::dispatch` both call); `SOCK_CONNECTION` = 0xFF. ram.rs: a socket's stamp. disk.rs: the identity with the volume's id. mounts.rs: passed on.
- user/src/bin/common/serve.rs: `socket_request` - the client, `port_end`, `connection_end`, room before the node, the send's errors as above; the hold's ports come back only to their own node.
- taajfs/src/volume.rs: `link` refuses a socket; `make_socket` asks the quota before the raise (`quota_allows`).
- libc: SO_PEERCRED's uid and gid 65534 (sockets.rs `PEER_NOBODY`), sys/socket.h says it is never authority.
- idl/files.idl (`make idl`: docs/protocols/files.md, protocols/; abi.lock unchanged - words only): the byte, the share, the refusals.
- tools/tfstool-rs: dump.rs and main.rs know TYPE_SOCKET.
- **No code uses SO_PEERCRED as authority**: `git grep` for SO_PEERCRED, ucred, getpeereid, peer_cred and peer_pid over the tree outside the ports' own sources finds libc's getsockopt and clib's check only; under ports/, only LLVM's raw_socket_stream.cpp, which sets it on a socket and never reads it, and LLVM libc's header. CPython's multiprocessing authenticates with its HMAC key, not the peer.

## Not ours to decide: TaajFS's 23 and 24

`Superblock::is_valid` here still refuses versions 23 and 24. They are live-links-1's (MaK-WSL's): directory attributes (23) and multi-block attribute lists (24). That code is not on this branch, so this branch cannot read such a volume: accepting 23 or 24 would let it mount a volume whose directory attribute blocks it does not know are in use, and give them to other files. The refusal is right for this branch as it is. When live-links-1 and unix-named-1/2 meet, the merge must take live-links-1's code for 23 and 24 and drop this refusal (`!(VERSION_RECORD + 1..VERSION_SOCKETS).contains(...)` in format.rs and its test) - a volume raised to 25 may then hold 23's and 24's structures too, and code of 25 must read them. That is the merger's change, said here so it is not missed.

## Bugs

1. **One program could take every named socket of a file service** (found by the review).
   - **Evidence**: PORTS_MAX was the only limit, and a bind into a full table swept only gone listeners.
   - **Fix**: `Node::client` and `CLIENT_PORTS_MAX` = 32 a client, the client's own gone ports swept first.
   - **Proof**: `one_client_takes_no_more_than_its_share_and_lets_go_of_its_own_gone_ones_first`, `a_node_opened_on_a_root_starts_a_client_and_those_opened_from_it_are_its`; clib: 32 bound, the 33rd ENOBUFS with no node made, room again once one closes.
2. **A connector could take a live listener's port away** (found by the review).
   - **Evidence**: any send error but QueueFull was `Sent::Closed` - OutOfMemory, and InvalidArgument from the kernel's cycle check on the end a connector brings.
   - **Fix**: Closed for PeerClosed alone; `Sent::Refused` keeps the port.
   - **Proof**: `a_port_takes_connections_of_its_type_until_its_listener_goes` (Refused, then the port still delivers); mutant 6.
3. **SO_PEERCRED said root** (found by the review).
   - **Evidence**: uid 0, gid 0 in the struct ucred.
   - **Fix**: 65534 for both.
   - **Proof**: clib's SO_PEERCRED check now wants 65534.
4. **A recreated node reached an old listener** (found by the review).
   - **Evidence**: ports keyed by path; ROLLBACK, CLONE and mounts change nodes without telling the table.
   - **Fix**: `Store::socket_identity`, kept with the port and compared on connect and on a restart's take-back.
   - **Proof**: `a_roll_back_or_a_clone_made_again_brings_another_node_and_its_port_is_refused` (a real TaajFS roll back and clone), `a_recreated_node_at_the_same_path_is_not_its_old_listeners`, `a_port_bound_for_another_node_is_refused_and_let_go`; clib: a node's mode changed on the disk and its listener still reached.
5. **A socket node could have two names** (found by the review): LINK refused (EPERM). Proof: `a_socket_node_has_one_name_link_is_not_permitted`, the TaajFS socket test, clib's link check on the disk.
6. **Ports and connections were not checked; 'C' was WRITE** (found by the review): `port_end`, `connection_end`, 0xFF. Proof: `a_sockets_connection_is_no_request`; the handle checks run in every bind and connect of the boots below.
7. **A refused bind raised the volume to 25** (found by the review). Proof: `a_bind_refused_for_room_leaves_a_volumes_version_as_it_was`, `a_socket_its_owners_quota_refuses_leaves_the_version_as_it_was`.
8. **A bind refused Full leaked the swept ports' channels** (found while fixing D): unix-named-1's `bind` returned `Err(Full)` after taking gone ports out of the table, and their channels were never closed. `make_room` returns them in every case; the caller closes them.
9. **tfstool did not know a socket node** (found by the review). Proof: `a_socket_node_dumps_as_one`.
10. **The link refusal was only on one of the two ways LINK is served** (found by boot64-test's clib, before any commit).
    - **Evidence**: "clib: FAILED: named socket: link of its node: EPERM, no second name" (library: 1 of 859 checks failed): the host test asked `answer_request`, but a client's LINK comes through `Nodes::dispatch`, which called `store.link` itself - and TaajFS's own refusal says NotSupported (ENOTSUP).
    - **Fix**: `link_node` in lib.rs, the one LINK both call.
    - **Proof**: `a_second_name_on_disk_and_none_in_memory` now links a socket through a channel (`Nodes`) and gets NotPermitted; the mutant that takes `Nodes::dispatch` past `link_node` is caught; clib's check passes in the boot below.

## Bugs found by the second review

The second review (2026-12-26) confirmed the LINK, rename, sweep, send-error and handle fixes, and found these. Each fix came with a test that failed first.

1. **A service restart gave every client its share anew** (nodes.rs `restore`, sockets.rs `Ports::restore`).
   - **Evidence**: each restored node got a new client, so a session with N directories open came back as N clients, N x 32 ports; restored ports were RESTORED, counted against no client. The first round's reason - "changing the node bytes would break an upgrade" - did not hold: this branch had already changed the port's bytes (the node at 12..20).
   - **Fix**: a node's record carries its client (flag CLIENT, 4, in the fourth byte; eight bytes after the first four); a port's carries it at 20..28. The new service maps the old numbers to its own (`Nodes::restored_client`: the roots' stay 0 and 1; any other a new number, the same for every node and port of that old client, never one it gave itself). A record from before (no flag) is still read: a view's nodes by their home one client, any other node a client of its own. `RESTORED` is gone.
   - **Proof**: `a_restored_node_is_still_its_clients` (a session's view, file and directory one client after the restart; a private root and what it opened another; neither taken for a client the new service made first; old records grouped by home), `one_client_takes_no_more_than_its_share_...` (32 restored ports of a client: its 33rd bind Full, another client's fine), the hold test reads the client back; mutants 1-7 below.
2. **Every program given the root bound as client 0** (user/src/files.rs `private_root_takes`).
   - **Evidence**: SOCK_BIND and SOCK_CONNECT were not among the requests a program sends on its private root, so every root holder - init's shell, every system service - bound on the root's own channel, client 0: one could fill the 32 and refuse the rest. And a TWIN or OPEN on the root makes a new client each time.
   - **Fix**: both go on the private root, which is opened at once for them (not after three requests, which would count a program's first binds against client 0). (The third review's hardening moved them to a twin of their own, with no fall-back to the root's channel: below.) The second half - a root holder minting clients - cannot be fixed without the service telling root holders apart: "What is left".
   - **Proof**: clib's new check: this program fills its 32 on the disk (its directory, through the root) and another program (`clib unix-listener`) still binds there. Without the files.rs change (built and booted so, before the change): FAILED - see the Testing note; with it, passed.
3. **Two socket nodes could share an identity** (taajfs `next_stamp`).
   - **Evidence**: the stamp is the next commit's generation, and the file service commits a group of up to GROUP_MAX (32) requests at once: sockets made in one group had one stamp, so a port bound for one matched another put at its path by a rename and a roll back. Volumes with no id all mixed the same zeros.
   - **Fix**: `Volume::make_socket` commits what is held before the socket (`commit_held_first`), so each socket's node is made in a commit of its own number; generations only go up (a roll back is a commit). The exact bound is written at `DiskStore::socket_identity`: unique per volume for 2^32 commits; across volumes, two with no id (only possible where the service has no random bytes, as every change gives an id first otherwise) may collide, and FNV-1a's 64 bits about 1 in 2^64.
   - **Proof**: `sockets_made_in_one_held_group_each_have_a_stamp_of_their_own` (four sockets, three in one held group with a file between: four stamps); mutant 14.
4. **The weaker ones**:
   - **A send refused for the port itself kept the port**: `sockets::sent` - a refusal that is neither no room nor PeerClosed asks whether the port is still a usable channel (`port_end`, without waiting); if not, it is the listener's doing and the port goes (Closed). Proof: `a_send_refused_for_the_port_itself_says_it_is_gone`; mutant 8.
   - **Stale ports lingered when a connect stopped before the port** (nothing there, a file, a directory, a link): `forget_stale` / `Ports::stale` - the port at that path goes if the node there is not its own (NotFound, NotSupported, another identity); a disk not there now keeps it. Proof: `a_connect_that_finds_no_socket_lets_a_stale_port_go`; mutants 9-11.
   - **The watch's Made note came before the port was kept**: `bind_node` notes nothing now; `bound_note` after `ports.bind` succeeds. Proof: `a_binds_watch_note_waits_for_its_port`; mutant 13. (Mutant 12 showed `bound_note`'s own watching check was `Nodes::note`'s again: removed.)
   - **0xFF was "kept" by a comment**: the IDL tool takes `reserved BYTE` (refused for a request, and a request for it), writes `RESERVED` and `OPS` for such a protocol (files only: the other 22 protocols are written out byte for byte as before), and files.idl reserves 127. `a_sockets_connection_is_no_request` is built from `protocols::files::OPS` and `RESERVED`. Proof: the IDL's tests; mutants 15-17.
   - **The version raise**: undoing it was not taken (two commits each way, the pattern of every TaajFS raise); all the cases are written at `Volume::make_socket` and under "What is left", and the cases refused before it are tested (a name taken, a missing directory, a quota).
   - **"One program's share"** was the wrong words: it is one client's - a session's programs share their view and /tmp. clib, files.idl, sockets.rs and the Testing note say so now.
   - **SO_PEERCRED 65534**: kept; "What is left" says what it breaks and when to revisit.
   - **The test count**: the first round's taajfs count was 428, not 429; with the second round's test it is 429.

## Hardening after the third review

The third review (2026-12-26) found no bugs; it asked for three things, done in one commit.

1. **A bind never falls back to the root's own channel** (user/src/files.rs `socket_way`). The second round sent SOCK_BIND and SOCK_CONNECT on the private root, but where that was not open - another thread opening it, the service refusing it once (Busy, a timeout), a twin found gone - `privately` went on with `requests`, client 0, shared by every root holder. Now a named socket's request whose way is `requests` goes on a twin of its own (`Files::socket_twin`), never on `requests`: opened under a lock, so a thread finding another opening it waits for that one; if there is none, or the one there is gone (its service ended), it is opened once more for this request; if the service will not make one, the bind or connect fails WouldBlock - EAGAIN in libc (`descriptors::reason`). (The fourth review found the lock held over the open's wait and the twin held to three quarters of the open-files table: both changed, below.) A twin of its own, not the private root's state machine made to wait: `PrivateRoot` is lock-free and shared with MaK-WSL's J115 paths, whose callers must never wait for a slow OPEN, and its NEVER is for good by design; the socket twin costs one more open file only for a program that binds or connects. A twin found gone is dropped from the slot but closed only when the last thread asking on it lets go (`Arc<File>`). `private_root_takes` no longer lists the socket requests. No host test (the user crate is built for TheTaaJ only): clib's share check in the boots runs on it.
2. **One pool for every client made from a root** (fileserver nodes.rs `ROOT_POOL`, sockets.rs `ROOT_POOL_MAX`, `from_root`). A twin of a root is a new client each time, so a root holder could open twins and bind 32 on each until the table (256) was full. A twin of a root now has bit 63 of its number set (`ROOT_POOL`), kept through a restart (`restored_client` keeps the bit; no record format change); the roots' own clients (0, 1) and every such client are counted together too: at most half the table (128) at once, a gone listener of the pool let go first, then Full. A session's clients - its view and what it opens (its /tmp, its directories) are OPENs, not twins - never count in it, so sessions always keep the other half. An OPEN of a directory on a root by a root holder is still a client of its own outside the pool: the service cannot tell that from a login opening a session's directory (both are an OPEN on the root's channel). So a root holder may still mint clients by opening directories, each held to 32 and all to the whole table (as under "What is left"); twins, the way the library makes them, are pooled.
3. **Three notes under "What is left"**: old unix-named-1 port records, a stick's port dropped by NotFound, the IDL reservation checked at build time only.

## Bugs found by the fourth review

The review of the hardening confirmed fork and spawn, a listener outliving its twin's replacement, bit 63, the pool's marking and `make_room`, and found these. Fixed in one commit.

1. **Sockets failed once the open-files table was three quarters full** (fileserver nodes.rs `twinned`, user/src/files.rs).
   - **Evidence**: a TWIN is refused Busy at OPEN_MAX/4*3 ("a twin only saves time"), which was true of a private root but not of the socket twin the hardening made necessary: a loaded service refused every program's bind (EAGAIN), and a blocking connect asked again every 2 ms (`CONNECT_AGAIN_NS`) for as long as the table stayed full.
   - **Fix**: a twin for sockets is asked with a new flag, `open::SOCKETS` (1024, with TWIN only; files.idl and the generated files say so), and may take the table's last quarter: refused Busy only at OPEN_MAX, where an open is. The comment says now that a private root only saves time and a socket twin does not. If even that fails, the library gives Busy: libc's bind says ENOBUFS, its connect EAGAIN at once, never asked again (only WouldBlock, a full listener's queue, is).
   - **Proof**: `a_twin_for_sockets_has_the_last_quarter_of_the_table_too` (at three quarters a private root Busy and a socket twin made, in the root pool; the table's last slot made, then Busy; SOCKETS alone, or on a plain open, BadRequest); mutants 1-4 below.
2. **The socket twin's lock was held across `open_twin`'s wait** (user/src/files.rs).
   - **Evidence**: `socket_way` locked `socket_twin` and opened the twin under it: the open waits for the service's answer, and a signal handler run during that wait that calls connect() on the same thread waited for a lock its own thread held - for ever. Other threads waited behind a slow open too.
   - **Fix**: the lock is only tried (`try_lock`) and held for a clone or a swap: no system call, no wait. `socket_exchange` takes the twin kept, or opens one with no lock held; `socket_twin_opened` puts it in the slot only if the slot still holds what was seen there, and the one it replaces is dropped after the lock is let go. A thread that finds the lock held - another thread for an instant, or itself in a handler - opens a twin for its one request, closed after it (the port outlives it, as a replaced twin's does). Two threads opening at once: the second's is used for its request and closed.
3. **"Ready" was taken for "gone"**: the hardening's check polled the twin, and readiness is also an answer lying there for another thread's request. Now nothing is checked before: a request refused PeerClosed on a twin that was kept (its channel closed) drops it, opens one more, and asks once more on that - the gone test is the kernel's own. (`PrivateRoot::get` still polls; it is MaK-WSL's J115 code and retires the root, which costs only time.) (The fifth review: only a request surely not sent is asked again - below.)

## Bugs found by the fifth review

The fifth review passed the SOCKETS flag's checks, the band's limit, the install only if unchanged, that nothing loops, and the Busy mapping; it found one bug and asked two more things. One commit.

1. **The PeerClosed retry could do a bind or connect twice** (user/src/files.rs `socket_exchange`).
   - **Evidence**: twins are kept in init's hold (serve.rs, `hold.keep` of each opened node) and served by the next file service: a twin does not close when its service dies. So the usual PeerClosed on one is not a closed channel but a request the dying service had taken (`wait_here`, or the old way's answer channel closing) - and it may have been done. A bind made its node; asked again it found the name taken: EADDRINUSE, and a daemon that binds once failed and left a dead node.
   - **Fix**: `exchange_for_noting` says with each failure whether the request was sent - false only where it surely was not: `send_request`'s send failed, `call_reply` said `sent: false`, or it never encoded. `exchange_here` returns that too; `exchange_for` drops it, so every other caller is as before. `socket_exchange` replaces the twin and asks again only for PeerClosed not sent. A request sent and failed is returned as it failed and the twin kept: libc says EIO for a bind (`descriptors::reason`) and ECONNRESET for a connect (new arm in `unix_connect`), neither asked again.
   - **Proof**: no host test reaches it (the user crate is built for TheTaaJ only), and a boot check would have to kill fs between a bind's send and its answer - no cheap one exists. Read: every path of `exchange_here` and `exchange_for_noting` and what it says (the table in `exchange_here`'s comment: not sent only where the send failed). The "retry always" mutant would pass every test there is: said here, not run.
2. **A service from before open::SOCKETS**: it refuses TWIN|SOCKETS BadRequest. `socket_twin_opened` then asks with plain TWIN, and remembers (`SocketTwin::plain`, shared as the twin is): plain TWIN from then on, held to three quarters of the table as before. `open_twin` returns the refusal now (a `Result`), so BadRequest can be told from Busy.
3. **This branch needs trylock-fix-1**: `socket_exchange` and `socket_twin_opened` rely on `taaj::sync::Mutex::try_lock` failing without touching the lock, and main's is broken - a try_lock that fails unlocks the holder (trylock-fix-1 fixes it; MaK-WSL has it in tonight's stack). Until it is merged in, two threads binding at once may both swap the slot; merge origin/trylock-fix-1 into unix-named-2 before this branch is merged. Merged in (origin/trylock-fix-1 281cc78de, 2026-12-26): its fix travels with this branch; whichever is merged first, the other's merge has nothing left to do there.

## Tests

- **Host**: fileserver 266 + 7 + 3 (new: the client numbering, a socket's identity with its volume's id, the share, room before the node, the version not raised, link refused, a stale port refused, a recreated node and a rolled-back one, the connection byte); taajfs 428 + 24 + 22 + 8 (link refused and the stamp kept through mode, owner, times and a rename; the quota asked before the raise); tfstool-rs 20 + 12 (the dump of a socket).
- **clib** (`named_sockets`, and `named_sockets_shared` at its end): the share (32, ENOBUFS, no node, room after a close), link of a socket on the disk EPERM, chmod of a socket on the disk and its listener still reached, SO_PEERCRED's uid and gid 65534.
- **Second round, host**: fileserver 270 + 7 + 3 (restored clients, restored ports' share, the send's outcome, stale ports on an early refusal, the watch note after the port, the connection byte from OPS); taajfs 429 + 24 + 22 + 8 (stamps in one held group; refused before the raise); tools/idl 6 (reserved bytes); `make idl-check`.
- **Second round, hand mutants** (build/mut-un2b, each alone, the crate's tests run, a mutant counted caught only if a test failed): 16 of 17 caught; 12 missed because `bound_note`'s watching check repeated `Nodes::note`'s - the check removed.

| # | Where | Mutant | Caught by |
|---|---|---|---|
| 1 | nodes.rs restore | a restored node a client of its own again | a_restored_node_is_still_its_clients |
| 2 | nodes.rs restored_client | an old client numbered anew each time | the same |
| 3 | nodes.rs restored_client | the roots' clients renumbered | the same |
| 4 | nodes.rs restore | an old record's view not grouped by home | the same |
| 5 | nodes.rs describe | the CLIENT flag left out | the same, open_files_are_kept_while_the_disk_is_gone, and the restore tests |
| 6 | sockets.rs Port::from_bytes | the client not read back | the_hold_is_told_... |
| 7 | sockets.rs Ports::restore | a restored port nobody's | one_client_takes_no_more_than_its_share_... |
| 8 | sockets.rs sent | a refusal never asks after the port | a_send_refused_for_the_port_itself_says_it_is_gone |
| 9 | sockets.rs stale | another socket's identity not stale | a_connect_that_finds_no_socket_lets_a_stale_port_go |
| 10 | sockets.rs stale | no socket there not stale | the same |
| 11 | sockets.rs forget_stale | the path from the root, not the channel's | the same |
| 12 | sockets.rs bound_note | a note with nobody watching | missed: `Nodes::note` checks it - the repeated check removed |
| 13 | sockets.rs bind_node | the note made before the port is kept | a_binds_watch_note_waits_for_its_port |
| 14 | volume.rs make_socket | held changes not committed before a socket | sockets_made_in_one_held_group_... |
| 15 | idl lib.rs | a request given a reserved byte | what_is_wrong_is_said_with_its_line |
| 16 | idl lib.rs | a byte reserved after a request has it | the same |
| 17 | idl lib.rs | OPS without Version | a_reserved_byte_is_no_requests_and_is_written_out |

The files.rs routing has no host test (the user crate is built for TheTaaJ only): its test is clib's, which failed without it - "clib: FAILED: named socket: this program's share full, another program binds on the same root" (library: 2 of 861 checks failed, the second its child's exit) - and passed with it.

- **Third round, host**: fileserver 271 + 7 + 3 (new: `root_holders_share_half_the_table_and_sessions_keep_the_rest` - four pooled clients at 32 each fill the pool, a fifth pooled client and the read-only root's client are Full with their own shares untouched, a session's client binds, a gone pooled listener is let go for a pooled bind and a session's gone one is not touched; the client numbering tests check the mark on a twin of a root and its absence on opens and views, and that a restart keeps it).
- **Third round, hand mutants** (build/mut-un2c, the same way as the second round's): 6 of 6 caught.

| # | Where | Mutant | Caught by |
|---|---|---|---|
| 1 | sockets.rs from_root | nobody counted in the pool | root_holders_share_half_the_table_... |
| 2 | sockets.rs make_room | a full pool not refused | the same |
| 3 | sockets.rs make_room | a full pool not swept of its gone listeners | the same |
| 4 | sockets.rs make_room | a full pool's sweep takes sessions' ports too | the same |
| 5 | nodes.rs twinned | a twin of a root not marked | a_node_opened_on_a_root_starts_a_client_..., a_restored_node_is_still_its_clients |
| 6 | nodes.rs restored_client | the mark lost in a restart | a_restored_node_is_still_its_clients |

- **Fourth round, host**: fileserver 272 + 7 + 3 (new: `a_twin_for_sockets_has_the_last_quarter_of_the_table_too`); `make idl-check` passed.
- **Fourth round, hand mutants** (build/mut-un2d, as before): 4 of 4 caught.

| # | Where | Mutant | Caught by |
|---|---|---|---|
| 1 | nodes.rs twinned | a socket twin held to three quarters | a_twin_for_sockets_has_the_last_quarter_... |
| 2 | nodes.rs twinned | a socket twin past the table's end | the same |
| 3 | nodes.rs twinned | every twin given the last quarter | twins_leave_a_quarter_of_the_open_files_table_to_real_opens, a_twin_for_sockets_... |
| 4 | nodes.rs twinned | SOCKETS taken without TWIN | a_twin_for_sockets_... |

The lock and the retry are in the user crate, built for TheTaaJ only: no host test; clib's share check binds and connects through them in boot64-test.

- **First round, hand mutants**, each applied alone in a copy of the crates (build/mut), the crate's tests run, the file restored (`un2-mutants.py` in the lane's scratchpad):

| # | Where | Mutant | Caught by |
|---|---|---|---|
| 1 | sockets.rs make_room | the client's share not held to | one_client_takes_no_more_than_its_share_... |
| 2 | sockets.rs make_room | a client's sweep takes others' gone ports | the same |
| 3 | sockets.rs count | the stale port at the path counted | the same |
| 4 | sockets.rs make_room | restored ports counted against the binder (`capped` always true) | missed: no caller passes RESTORED - the test removed as dead code |
| 5 | sockets.rs connect | a port of another node used | a_port_bound_for_another_node_..., a_roll_back_or_a_clone_... |
| 6 | sockets.rs connect | a refused send drops the port | a_port_takes_connections_of_its_type_... |
| 7 | sockets.rs bind_node | no room, the node made anyway | a_bind_with_no_room_..., a_bind_refused_for_room_leaves_a_volumes_version_... |
| 8 | sockets.rs bind_node | room asked before the name is found taken | a_bind_with_no_room_... |
| 9 | sockets.rs Port::from_bytes | the node not read back | the_hold_is_told_... |
| 10 | sockets.rs restore | a restored port keeps its client | one_client_takes_... |
| 11 | lib.rs link_node | a socket's LINK not refused | a_socket_node_has_one_name_... |
| 12 | nodes.rs dispatch | a channel's LINK past `link_node` | a_second_name_on_disk_and_none_in_memory (bug 10) |
| 13 | ram.rs make_socket | a socket in memory without a stamp of its own | a_recreated_node_at_the_same_path_... |
| 14 | nodes.rs client_from | every open a new client | a_node_opened_on_a_root_starts_a_client_..., the view twin test |
| 15 | nodes.rs twinned | a root's twin shares client 0 | a_node_opened_on_a_root_starts_a_client_... |
| 16 | volume.rs make_socket | the quota asked after the raise | a_socket_its_owners_quota_refuses_leaves_the_version_... |
| 17 | volume.rs link | a socket linked | a_socket_is_a_node_of_its_own_kind_... |
| 18 | volume.rs quota_allows | never refuses | a_socket_its_owners_quota_refuses_... |
| 19 | disk.rs mix_identity | the volume's id left out | a_socket_nodes_identity_is_its_volumes_too_... |
| 20 | disk.rs socket_identity | a file given an identity | the same |
- **Boots** (with every change; boot64-test also once before bug 10's fix, where it found it): `make boot64-test` ("library: 859 checks, all passed"), `make python64-test`, `make eintr64-test` (23 checks), `make fsbench64-test`, `make aarch64-test`, `make quickboot64-test`: all passed.
- **CPython** (`make python64-suite`, k264-6's PYTHON_SUITE_IGNORE), against unix-named-1's numbers - none dropped, in either round:

| module | unix-named-1 | unix-named-2 | unix-named-2, second round |
|---|---|---|---|
| test_socket | 321/745 f33 e40 s351 | 321/745 f33 e40 s351 | 321/745 f33 e40 s351 |
| test_asyncio.test_unix_events | 74/89 f0 e5 s10 | 74/89 f0 e5 s10 | 74/89 f0 e5 s10 |
| test_multiprocessing_spawn.test_manager | 65/80 s15, all pass | 65/80 s15, all pass | 65/80 s15, all pass |

- **Second round, boots**: `make python64-test`, `make eintr64-test`, `make fsbench64-test`, `make aarch64-test`, `make quickboot64-test`: passed. `make boot64-test`: clib "library: 861 checks, all passed" (the new check among them); passed on its third run. The first stopped in the kernel's own threads self-test, before any program ran (no line on the serial port for 20 s; the "churn" thread in `IrqClock::take`; this branch changes no kernel code; the host was running five boots at once); the second failed check-boot's "left processes, threads or channels behind" - power's settings watch made after the first `ps` (+1 channel, power and settingsd +1 handle each) with fs's handles 35 then 39 after its restarts - the very same numbers another lane's tree, without this branch, failed on the day before (k2's boot64-test log), so check-boot's late-watch exception, not this branch; the third passed.
- **Third round, boots**: `make python64-test`, `make quickboot64-test` and `make boot64-test` (clib "library: 861 checks, all passed" - its share check binds through the new socket twin, two programs on the disk's root): all passed on their first run.
- **Fourth round, boots**: `make python64-test`, `make quickboot64-test` and `make boot64-test` (clib "library: 861 checks, all passed", its share check binding and connecting through the socket twin taken without a lock held): all passed on their first run.
- **Fifth round**: fileserver 272 + 7 + 3 (unchanged there); `make python64-test`, `make quickboot64-test` and `make boot64-test` (clib "library: 861 checks, all passed") passed on their first run. The retry's "retry always" mutant has no test able to catch it (see the fifth review's bug 1): not run.
- **With trylock-fix-1 merged in** (281cc78de): `make boot64-test` (clib "library: 861 checks, all passed"), `make python64-test` and `make quickboot64-test` passed on their first run.

## What is left, and why

- **A program that holds a root's channel is not held to one share - an accepted limit, not fixed** (the second review's bug 2, its second half). The service numbers clients by the channel a request comes on, and the root's channel is one channel that every program given it shares: the kernel does not say who sent a message, so the service cannot tell two of its holders apart. What is done: a program's binds and connects on the root go on its private root (a twin of the root, one per program), so honest programs given the root - init's shell and the system services - are a client each, and none can fill another's share. What cannot be done this way: a holder of the root may open more twins, or directories, on it, each a new client, and bind 32 on each - bounded only by the open-files table (`OPEN_MAX`) and PORTS_MAX (256). Root opens cannot inherit the root's client instead: that is client 0, shared by every holder, the very starvation the review found. The real fix is per-program channels: the registry giving each program its own twin of the root at Give, or the kernel saying the sender. A holder of the root may already remove or replace any file of the service, other programs' sockets included, so the limit gives it nothing it lacked; sessions' programs (a view, their /tmp) are held to their session's share. Also: a program given the tmp service's root (init's shell and services) binds in /tmp on that root, client 0 of tmp, shared by all of them - the private root is the disk's channel only (`Files::privately` applies to the request channel, not to mounts; twinning a mount's channel, which may be answered in place, is MaK-WSL's J115 area and was left alone).
- **A record of a restarted service from this branch read by a service from before it**: the node record's new CLIENT flag is refused by the old `restore` (unknown flag), so a downgrade across a restart loses the open nodes, their clients told by their channels closing. Upgrades read old records (no client: grouped by view home, else a client of its own).
- **SO_PEERCRED's 65534 against getuid()'s 0**: kept for now. Programs that compare the peer's uid with their own - D-Bus's EXTERNAL authentication, ssh-agent and gpg-agent (getpeereid), Wayland's and X's local checks, coming with GTK/Qt - will refuse every peer. Revisit with the D-Bus work (K230), choosing between the peer's nominal uid from its session (what getuid says there) and the caller's own getuid(); neither is authority, only what those programs expect to read.
- **The listener's identity** is still none: SO_PEERCRED's pid is a claim until the kernel can say who sent a message.
- **The handle checks** run on TheTaaJ only: the waits they use are system calls, so the host tests exercise the table's rules with handles as numbers. A Rust program sending a bad port or end on purpose is not in the boots.
- **A temporary send failure from C**: a C program cannot make the kernel refuse its own end (libc makes it with every right) or the service run out of message room (40 KiB at most of 4 MiB), so clib cannot provoke `Sent::Refused` or OutOfMemory; the host test covers the table's side.
- **A change that fails after the raise to 25** leaves the volume at 25 with no socket: no room for the node's inode or its directory's blocks (NoSpace), the device failing, the held changes before it not committing. Every TaajFS raise behaves so (`raise_version` commits first). A name taken, a missing directory and a quota are refused before the raise (tested). This implementation reads such a volume as before; only one that does not know 25 refuses it (documented at `Volume::make_socket`).

- **One spurious failure when a held twin closes with a request on it**: a request already queued on a twin whose channel init's hold then lets go is "sent" and fails PeerClosed - EIO for a bind, ECONNRESET for a connect - and is not asked again; the next call finds the send refused (not sent), replaces the twin and works. A connect that fails this way says ECONNRESET, not ECONNREFUSED or EAGAIN: libc is not told whether it was sent (`FileError` carries no such flag), and adding one to the public type for this was not worth it.
- **`plain` lasts the process's life**: a program that once met a service from before open::SOCKETS asks plain TWIN from then on, so after the file service is upgraded in place its socket twins stay held to three quarters of the open-files table until the program starts again.
- **trylock-fix-1 is merged into this branch** (281cc78de): the socket twin's `try_lock` is the fixed one. If trylock-fix-1 is merged to main first, this branch's merge brings nothing more of it; if this branch goes first, it brings the fix with it.
- **check-boot's late-watch exception** (kernel64/scripts/check-boot.sh) lets power's late settings watch through only when no other process's handles changed; after the fs restart tests fs's differ (35, then 39), so a late watch fails boot64-test whatever the branch (seen here and in k2's tree). Not this branch's to change; for whoever keeps check-boot.

- **Old unix-named-1 port records are misread** after an upgrade from unix-named-1 (never merged; only a tree running it is hit): its port record had no client at 20..28, so the path's first bytes are read as a client and the path from 28 is short or wrong. The port's listener is lost (the connect finds no port, the stale port goes); the node and every other record are fine. Nothing is mis-sent: a port is only used where its node's identity matches.
- **A removable disk's port can be dropped by NotFound while the stick is out**: `Ports::stale` keeps a port only when the connect's refusal says nothing of the node (a disk not there); where a path under a stick taken out answers NotFound instead - nothing at that path now - the port is let go as stale. When the stick is back, a connect is refused (no listener) until the program binds again; its listener is not told. Telling "not there now" from "gone" needs the volume's identity in the port.
- **The IDL's reserved byte is checked at build time only**: `reserved 127` keeps the IDL tool (and `make idl-check`) from giving 127 to a request; the service refuses a request with it as an unknown op, but nothing at run time stops a hand-written client sending it on purpose - which is only a request the service refuses, as any unknown byte.

- **The root pool halves the table where there are no sessions** (K108: a system that never logs in, or a server whose services all hold the root): its programs share 128 ports, not 256. Raising the pool when no session holds a port would let the root holders take what a later session needs; left at half until K108 says what such systems need.
- **Twins' clients restored from an older service are not marked**: a service from before 504e19dcd (unix-named-1, or this branch's second round) wrote its twins' clients without bit 63, and `restored_client` keeps the bit only where it was set. After such an upgrade those clients' ports count against their own shares only, outside the pool, until the program opens a new twin (its next start). The records have no other sign of a twin to go by; it ends with the programs that held them.
- **A socket request that failed after it was sent is not asked again**: the file service died with it taken, and it may have been done. A bind then fails EIO, perhaps with its node made (the program sees the bind fail and the name taken next time, as after a crashed Linux program); a connect fails ECONNRESET, perhaps with a connection handed to the listener whose other end is closed (the listener reads end of file). Only a request surely not sent is asked again on a new twin.
- **A twin opened under contention serves one request**: its client's ports count against that client and the pool; a program whose binds race may spread its 32 over two clients, all inside the pool.

## Testing note

| Do | You should see |
|---|---|
| In a session, bind 33 AF_UNIX sockets in /tmp (from one program or several of the session: they share its /tmp channel, one client) | 32 bound; the 33rd fails with ENOBUFS and no node is left for it; close one listener and the next bind works |
| As init's shell (no users yet), fill one program's 32 in a directory on the disk, then bind from another program | the other program's bind works: each binds on a twin of the root of its own |
| As init's shell, bind from several programs until 128 are bound on the disk in all, then bind in a session's /tmp | the shell's next bind fails with ENOBUFS; the session's works |
| Restart the file service while a session holds sockets, then bind more in the session | still 32 in all for the session, counting those from before the restart |
| Bind a socket in your home, then `ln` it to another name | "Operation not permitted" (EPERM) |
| `chmod 700` a bound socket's node, then connect to it | the listener takes the connection |
| SO_PEERCRED on an accepted connection | pid the peer's, uid and gid 65534 |
| `tfstool ls` / `tfstool dump` of a disk holding a socket node | the name with "socket" |

Automated: `cargo test --release` in fileserver/, taajfs/, tools/tfstool-rs/ and tools/idl/; `make idl-check`; `make boot64-test` (clib: "library: N checks, all passed"), `make python64-test`, `make eintr64-test`, `make fsbench64-test`, `make quickboot64-test`, `make aarch64-test`.

Reviewed: the whole diff read as a reviewer would before each commit - the client numbering at every place a node is made (open, view, twin, restore), the share's counting with a stale port at the path, the swept channels closed on every path (including Full), the send's errors and which ones may drop a port, the identity's stability (TaajFS `set_meta` keeps an inode's stamp; renames keep the inode) and what changes it (a new node, a roll back, another volume), the order of the bind's checks (name, room, node, identity) and that nothing is left in the store on any refusal, the watch's note only for a node kept, the handle checks' rights (SEND and RECEIVE for a port, SEND for an end), the tag against every op and HERE, no debug output. Found and fixed before committing: the swept ports' channels leaked on a Full bind (bug 8), a watch note made before the identity could still refuse the node, a `capped` test in `make_room` no caller could reach (mutant 4 missed it: removed), and - by the boot, not the reading - LINK's second path (bug 10). Second round, read again as a reviewer before each commit: the client in both hold records and every reader of them (`restore`, `lost.rs`'s test, serve.rs's port take-back), old records still read and a new one refused by an old service (written under "What is left"), the old-to-new client map never landing on a number the new service gave, `commit_held_first`'s failure path (the held changes lost and said so: Corrupt, as `raise_version` has it), `sent`'s port check only for a refusal that could be the port's, `forget_stale` dropping a port only for NotFound, NotSupported or another identity (never for a disk gone a while), the watch note's place, a socket request never on the root's own channel (a twin of its own, open::SOCKETS, allowed the table's last quarter; the lock only tried and never held over a system call; a twin found gone by a PeerClosed not sent replaced once, a request sent never asked again; plain TWIN for a service from before SOCKETS; Busy as ENOBUFS for bind and EAGAIN, not repeated, for connect; one replaced closed only after its last user), the root pool's mark at every place a client is made (twin, restore) and its count with the path's own port left out, the IDL's reserved byte both ways round and the other 22 protocols' output unchanged (`make idl` rewrote only files'). Found: `bound_note`'s repeated check (mutant 12), and an order slip - the fileserver commit's connection-byte test reads `protocols::files::OPS`, which the next commit (the IDL's) writes out, so that one commit's host tests do not build alone.
