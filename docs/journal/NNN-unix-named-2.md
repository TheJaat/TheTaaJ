# K264, unix-named-2: named AF_UNIX sockets after review - a client's share of the ports, a refused send that keeps the listener, a port tied to its node, one name per socket, nobody's credentials

*Journal entry · TheJat-WSL, 2026-12-25. From unix-named-1 (TheTaaJ c310c2a3e, TheKernel 5376423d); branch `unix-named-2` in both, new commits only. The fixes an independent review of unix-named-1 asked for.*

## Step 0: what was there before

- **The item**: K264 (docs/items/era-25.md), its named AF_UNIX sockets built in unix-named-1 (docs/journal/NNN-unix-named-1.md: the design, the file service the meeting place, never the carrier). unix-named-1 is pushed and not merged (`git merge-base --is-ancestor origin/unix-named-1 origin/main`: no; 31 commits past main). No other branch builds on it (`git branch -r | grep -i -E 'unix|named'`: unix-named-1, and named-sem-1, POSIX semaphores).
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

- **D, a client's share**: `Node::client` (nodes.rs): ROOT is client 0, ROOT_READ_ONLY 1; an OPEN (or a VIEW open, or a TWIN) on one of them gets a new number, never given twice while the service runs; an OPEN or TWIN on any other node takes that node's number. A session's view, its /tmp directory and everything opened from them are one client; so is a program's private root. `CLIENT_PORTS_MAX` = 32 ports per client; at the limit a bind first lets go of that client's own ports whose listeners are gone, then is Full (ENOBUFS). PORTS_MAX stays as the bound of the whole table, swept of everyone's gone ports first, as before. Ports a restarted service takes back from its hold have no client recorded (the hold's node bytes do not say it): they are counted under `RESTORED`, against PORTS_MAX only.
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

## Tests

- **Host**: fileserver 266 + 7 + 3 (new: the client numbering, a socket's identity with its volume's id, the share, room before the node, the version not raised, link refused, a stale port refused, a recreated node and a rolled-back one, the connection byte); taajfs 429 + 24 + 22 + 8 (link refused and the stamp kept through mode, owner, times and a rename; the quota asked before the raise); tfstool-rs 20 + 12 (the dump of a socket).
- **clib** (`named_sockets`, and `named_sockets_shared` at its end): the share (32, ENOBUFS, no node, room after a close), link of a socket on the disk EPERM, chmod of a socket on the disk and its listener still reached, SO_PEERCRED's uid and gid 65534.
- **Hand mutants**, each applied alone in a copy of the crates (build/mut), the crate's tests run, the file restored (`un2-mutants.py` in the lane's scratchpad):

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
- **CPython** (`make python64-suite`, k264-6's PYTHON_SUITE_IGNORE), against unix-named-1's numbers - none dropped:

| module | unix-named-1 | unix-named-2 |
|---|---|---|
| test_socket | 321/745 f33 e40 s351 | 321/745 f33 e40 s351 |
| test_asyncio.test_unix_events | 74/89 f0 e5 s10 | 74/89 f0 e5 s10 |
| test_multiprocessing_spawn.test_manager | 65/80 s15, all pass | 65/80 s15, all pass |

## What is left, and why

- **A program that holds a root's channel** can open directories on it and be a new client for each (bounded by the open-files table and PORTS_MAX). A holder of the root may change any file in the service already, those of other programs' sockets included; the share is for sessions and private roots.
- **A restarted service's ports** are counted against nobody's share (RESTORED): the hold's bytes for a node do not say its client, and changing them would break a running service's hold across an upgrade.
- **The listener's identity** is still none: SO_PEERCRED's pid is a claim until the kernel can say who sent a message.
- **The handle checks** run on TheTaaJ only: the waits they use are system calls, so the host tests exercise the table's rules with handles as numbers. A Rust program sending a bad port or end on purpose is not in the boots.
- **A temporary send failure from C**: a C program cannot make the kernel refuse its own end (libc makes it with every right) or the service run out of message room (40 KiB at most of 4 MiB), so clib cannot provoke `Sent::Refused` or OutOfMemory; the host test covers the table's side.
- **Disk full between the raise and the node**: `make_socket` asks the quota first, but a volume that fills between its raise to 25 and the node's commit stays at 25 without a socket; harmless to this code, and only a nearly full disk does it.

## Testing note

| Do | You should see |
|---|---|
| In a session, bind 33 AF_UNIX sockets in /tmp from one program | 32 bound; the 33rd fails with ENOBUFS and no node is left for it; close one listener and the next bind works |
| Bind a socket in your home, then `ln` it to another name | "Operation not permitted" (EPERM) |
| `chmod 700` a bound socket's node, then connect to it | the listener takes the connection |
| SO_PEERCRED on an accepted connection | pid the peer's, uid and gid 65534 |
| `tfstool ls` / `tfstool dump` of a disk holding a socket node | the name with "socket" |

Automated: `cargo test --release` in fileserver/, taajfs/ and tools/tfstool-rs/; `make boot64-test` (clib: "library: N checks, all passed"), `make python64-test`, `make eintr64-test`, `make fsbench64-test`, `make quickboot64-test`, `make aarch64-test`.

Reviewed: the whole diff read as a reviewer would before each commit - the client numbering at every place a node is made (open, view, twin, restore), the share's counting with a stale port at the path, the swept channels closed on every path (including Full), the send's errors and which ones may drop a port, the identity's stability (TaajFS `set_meta` keeps an inode's stamp; renames keep the inode) and what changes it (a new node, a roll back, another volume), the order of the bind's checks (name, room, node, identity) and that nothing is left in the store on any refusal, the watch's note only for a node kept, the handle checks' rights (SEND and RECEIVE for a port, SEND for an end), the tag against every op and HERE, no debug output. Found and fixed before committing: the swept ports' channels leaked on a Full bind (bug 8), a watch note made before the identity could still refuse the node, a `capped` test in `make_room` no caller could reach (mutant 4 missed it: removed), and - by the boot, not the reading - LINK's second path (bug 10).
