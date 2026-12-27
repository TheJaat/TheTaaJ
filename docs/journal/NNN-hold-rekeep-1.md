# hold-rekeep-1 (K146, k251-rings-1): a rename or remove keeps again only the open nodes it moved; a keep or forget init's queue has no room for waits and is sent again, never dropped

*Journal entry · TheJat-WSL, 2026-12-27 (round 3, cause G of MaK-WSL's mail 626). On `stack-night-2` (ac9c354c8, TheKernel 6e6690ec). TheTaaJ only: `fileserver/src/nodes.rs` (the moves noted), `fileserver/src/held.rs` (new: the keeps owed), `fileserver/src/lib.rs`, `user/src/hold.rs` (`Hold::try_keep`), `user/src/bin/common/serve.rs`, `user/src/bin/init.rs` (`Keeper::send_kept`), `user/src/bin/survive.rs`, `Makefile` (EXPECT_SURVIVE). TheKernel: `kernel64/scripts/tcc-test.sh` (the second clib's wait) only - no kernel code.*

## Before starting (no rework)

- **The cause** (MaK-WSL 626, G; `docs/stack/stack-night-2.md`'s evidence): "[hold] node.N could not be kept: init's queue is full" - 16100 lines in fsbench64 (its last line lost), 122 in aarch64-tcc, 253 in aarch64-imaged, each failing on it. Every REMOVE or RENAME a file service serves kept every open node again (K146, entry 300: "kept again after a rename or a remove, which may move it"); k251-rings-1 made a burst of them cheap (fsbench's 1000 removes through a ring), and each one sent a KEEP per open node to init.
- **K146's row** (`docs/items/era-23.md`): done (entries 300, 323, 404, 585); nothing open on the re-keep. **Journals:** 300-services-5 (the hold, `node.ID`, `Nodes::describe`), NNN-k251-rings-1 ("K146's hold (a rename or remove moving open nodes) are kept for ring requests" - the second copy of the loop, in `serve_ring_request`), NNN-full-test-fixes-1 ("a refused keep is said": the line that now floods).
- **Branches:** no branch on the re-keep (`git branch -r | grep -i -E 'hold|rekeep|keep'`: registry-hold-1, swapd-keep-1, tick-keep-1 - other things, merged or unrelated). **small-term-1** (mine, DONE, round 3, not in stack-night-2) adds `Hold::keep_checked` - `keep` that says whether it was kept, and prints a line when not - for the terminal's history rooms; it does not touch the file service. Not ported here (see "How it combines with small-term-1").

## Why

A rename or remove moves at most the node it names and, for a directory, the nodes under it; a remove of a file nobody has open moves nothing at all. fsbench's 1000 removes of closed files with 16 nodes open sent 16000 KEEPs that changed nothing in init, filled init's queue, and each refused KEEP printed a line - the log lost the test's own last line. And a KEEP refused was dropped: the node kept its old record in init (or none), so a restart then would have brought it back wrong, or not at all.

## Design

- **The moves noted, in the node table** (`Nodes::track_moves`, `Nodes::take_moved`): the three places that change what `describe` says of an open node note its number - `rename` (a node on the name renamed or under it: its path), `set_aside` (an open file removed, or replaced by a rename: its path into REMOVED and `removed`), `put_back` (that undone when the rename failed). Nothing else changes a description: `forget` and `tree_replaced` set `gone`, which `describe` does not say. Noted only after `track_moves` (a service with a hold): the table used without one (fscpu, the tests) keeps no list that nobody empties. `take_moved` gives them sorted and once each.
- **Kept again: only those** (`rekeep_moved` in serve.rs, both copies - a channel's request and a ring's): after any request, `take_moved`; nothing moved, nothing done; else one pass over the open nodes, each whose node was moved described and kept again. The KEEPs sent are O(moved); the pass is a comparison per open node in memory, as `rename`'s own pass over the table already is. Taken after every request, not only RENAME/REMOVE, so no move is ever left noted for a later request.
- **A keep or forget with no room waits, and is sent again** (`fileserver::held::Owed`, by name: `Owe::Keep(id)` or `Owe::Forget`): every `node.ID` keep goes through `keep_node`, and every node's FORGET - at its close, and of each old name taken back at a start (nodes, watches, lives) - through `forget_held`. A forget owed replaces a keep owed under the same name (a node closed while its keep waited: the keep is never sent). A keep - tried at once with `Hold::try_keep` (quiet: it says why, prints nothing); refused for room (QueueFull, or a handle that could not be copied), the node's number is owed. While any is owed, new ones are owed without a try (init's queue is known full; no system call wasted). The loop's wait ends by the owed keeps' time (`Owed::deadline`), and the top of the loop, whatever the port has, sends what is due (`flush_keeps`) - as the timed duties run (k251-rings-1's second review: a port kept busy never times out). The first retry after 1 tick, doubling to 32 ticks (320 ms) while init stays full. Each is described when it is sent, not when it was owed: a node moved twice while waiting is sent once, as it is now (coalesced); a node closed meanwhile is not kept (`Attempt::Gone`). Found by the second boot64 (bug 1): a FORGET dropped is as bad as a KEEP dropped - init keeps the record, and the next restart takes back a node whose file is gone.
- **One line a burst, at most:** nothing is printed per keep. When the last owed one is sent, one line: `[fs] hold: N keeps and forgets waited for room in init's queue, up to T ms, and are sent now`. One refused for another reason than room (init's end gone: PeerClosed - init itself ended) can never be sent: counted, and said in that same line (`M open files and directories could not be kept: a restart of fs loses them`).
- **What a restart does with a node whose keep was still owed** (fs crashed inside the wait - init's queue full at that moment, a few ticks):
  - opened and never kept: init holds nothing for it; the new service does not have it; the client's channel closes (its file is lost, as K146 tells a client whose node cannot come back);
  - moved and not yet kept again: init holds the record from before the move; `Nodes::restore` looks for the old path - gone (the usual case of a rename or remove) and the node is not restored, the client's channel closes; if something of the same kind was made at the old path in those ticks, the node comes back on it.
  - closed and its forget not yet sent: init holds its last record; the new service takes it back - its file there, a node nobody holds (closed when its channel is found closed: the client's end is gone); its file gone, counted `gone`.
  Before this branch each of these was the case for every refused keep or forget, for ever; now only inside the wait.
- **init's forward to keeper** (`Keeper::send_kept`, found reading init's side of the hold): init takes up to a queue's worth (32) of a hold's requests a wake and forwards each to keeper - and a send keeper's queue had no room for was dropped without a word, the same loss one step further on. Now a KEEP or FORGET that finds keeper's queue full waits for room (`wait_writable`, at most `KEEPER_ROOM_WAIT`, 10 ticks) and is sent again; still refused, init says so once (`[init] keeper's queue stayed full: ...`) and does not wait again until a send goes through, so a keeper that is stuck cannot hold init up a tenth of a second a keep.
- **`Hold::try_keep`, `Hold::try_forget`** (user/src/hold.rs): copy the handles, send KEEP (or FORGET), and give `Err` - every copy closed, nothing kept - if a copy could not be made or the send was refused; print nothing. `keep` and `forget` are unchanged (other callers: watches, lives, ports, the pager's objects, the power watch - not in bursts).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which nodes are kept again | Those whose description changed, noted where it changes (`Nodes`) | Comparing every open node's description with the last sent: O(open) describes and allocations per request, and a copy of every record in the service |
| A full queue | Owed, sent again by a timer from the loop, coalesced by node | Waiting in the request for room: init may be waiting on this service (a stop, a TAKE answered while it is busy), and every client of the service would wait on init; binding the hold's channel to the port for WRITABLE: a new kind of port key in a list other branches extend, for a wait of a few ticks |
| Owed what | The open node's number; described when sent. A forget by its name | The bytes and handle copies at the time: stale after a second move, and holding copies of channels while they wait |
| The log | One summary line when a burst ends | small-term-1's `keep_checked` line per refused keep: the flood itself, in a burst |

## How it combines with small-term-1

- small-term-1 adds `Hold::keep_checked` right after `keep` (before `forget`); this branch adds `Hold::try_forget` and `Hold::try_keep` after `forget`. Different names and places: the two merge without a conflict in either order (`git merge-tree --write-tree` of this branch's tree and origin/small-term-1, both ways: clean). Neither uses the other.
- Against every round-3 branch of MaK-WSL 626/627's list (`git merge-tree` each with this branch's tree): no conflict this branch adds - every conflict found is there with stack-night-2 alone (the kernel and bootloader pointers, and hibernate.rs, init.rs, boot_state.rs, the keyring and window IDL for j102-pkg-1, k218-*, k233-popup-1, qt-popup-2, small-*: none in this branch's lines; j102-pkg-1's init.rs conflict is the same with or without it).
- After both are merged, `keep_checked` could be `try_keep` plus its line; left as it is, so neither branch has to be rebased on the other.

- **aarch64-tcc's second clib** (TheKernel `tcc-test.sh`): the clib built by `/src/build` is typed with one `~` after it - ten seconds before the next lines are typed, then the boot's last 40 s. The first clib (clib2) has the whole build's waits behind it. On this machine, under the load of five other lanes, the second clib was still running its children (process 300 and on) when the keys ran out, twice, with no hold line in the log - the test's limit, not the hold. Now `~~ ~~` (up to 180 s; each returns as soon as the line has run, so a fast run waits no longer).

## Bugs

1. **A FORGET refused for room left the record in init, and the next restart took back a node whose file was gone.**
   - Evidence: the second boot64 (with `Keeper::send_kept`): `[fs] taken back from the last one: 8 open files and directories, ...; 8 gone` at poisoned's crash, where the first said `0 gone`. A diagnostic boot (a line per node not restored, not committed) named them: `node.255`, `node.257`-`node.259`, each `restored false handles 1`, path `cfile.tmp` - `cfile check` opens its scratch file 300 times and closes them all (open-max-1), then removes it. 300 closes, 300 FORGETs fire-and-forget into a queue of 32; the refused ones were dropped (`Hold::forget` ignores the error), and the KEEPs for those nodes stayed in init.
   - Fix: forgets are owed too (`Owe::Forget`, `forget_held`, `Hold::try_forget`): a node's at its close, and each old name's at a start.
   - Proof: the final boot64: `0 gone` at both of poisoned's restarts, and `1 gone` at survive's - survive's own file removed while open, as designed.
2. **A test that a wrong change passed:** `owe_forget` starting no burst survived the first run of the forget's mutants (the test owed keeps first, which had started one) - a forget alone would have waited with no time to send it. Fix: the test owes a forget alone too. Proof: that mutant killed.
3. **A partial edit was built** by the boot chain running beside it (the third boot's make compiled `fileserver` between two edits and failed on `try_forget`). Not in the code; the boots after it were run on the finished tree, and no host mutant was run while a boot chain could rebuild.

## Tests

- **Host:** `cargo test --release` in `fileserver/`: 357 pass. New: `nodes::tests::only_the_nodes_a_request_moves_are_noted` (untracked notes nothing; a directory renamed notes it and the nodes under it, not "dx" beside it nor "other"; taken once; a remove of a file nobody has open, a read and a refused rename note nothing; an open file removed, an open file replaced by a rename - both nodes; two renames before a take - once; what is noted is what `describe` says now); `held::tests` (6: nothing owed; a burst waits 1, 2, 4, 8 ticks and ends in one summary, coalesced, in order, a node owed meanwhile joining; a forget replaces a keep owed and is sent too, and a forget alone starts a burst of its own; the wait stops at 32; a loss said, never dropped; only room is waited for).
- **Hand mutants, 17:** 16 killed, 1 survived. Killed: each of the three notes in `rename` and `set_aside` left out (3), no dedup, `track_moves` a no-op, no doubling, no ceiling on the wait, an id dropped on NoRoom, sent not counted, PeerClosed taken for room, a burst's start moved by each owe, `refused` starting no burst, a summary only when some waited, a forget that does not replace a keep owed, `owes_keep` true for a forget, `owe_forget` starting no burst. Survived: the note in `put_back` left out - equivalent: `put_back` only undoes a `set_aside` of the same request, which noted the same node, so it is kept again anyway, as it now is.
- **Boots** (x86_64 under KVM, AArch64 emulated, on the shared machine, one at a time in this worktree), on the final tree:
  - `make boot64-test` passed (smp64 with it). survive: `taken back from the last one: 111 open files and directories, 2 watches, ...; 1 gone`, then `100 open files renamed at once were kept as they became: kept` and `the open files moved before it were kept as they became: kept`; poisoned's two restarts `0 gone`.
  - `make fsbench64-test` passed (PC and AArch64, 1 and 2 CPUs; 1000 removes through a ring and by calls): **0** `[hold]` lines in every log (stack-night-2: 16100).
  - `make aarch64-tcc-test` passed (all 86 files byte for byte); 0 hold lines (stack-night-2: 122).
  - `make aarch64-imaged-test` passed (`libc.a and libc.so: library: 925 checks, all passed`); 0 hold lines (stack-night-2: 253).
  - `make quickboot64-test` passed.
- No `[fs] hold:` summary line came in any boot: init kept up with every burst once the re-keeps were only of what moved. The owed path itself is host-tested (`held::tests`, the mutants above); survive's 100-node rename is the boot's burst - more than init's queue holds, all 100 back after the restart.
- No .service or .manifest changed.

## Not done

- **A removed file still open is let go at a restart** (`Nodes::new` empties REMOVED before the hold's nodes come back): its client is told it is gone - as before this branch, now said in survive. Keeping it would mean taking the hold back before the orphans are emptied.
- **Watches', live queries', ports' and the power watch's keeps and forgets** still go through `keep`/`forget` (one line a refusal, a forget refused dropped). None comes in bursts; the same `Owed` takes them if one ever does.
- `Hold::keep_checked` (small-term-1) and `try_keep` could become one after both merge.

## The goals

- A rename or remove costs the hold only what it moved: a burst of removes of closed files sends init nothing.
- Nothing a service keeps through a restart is dropped without a word, at either step (the service to init, init to keeper).

## Testing note

Booted here: boot64-test, fsbench64-test, aarch64-tcc-test, aarch64-imaged-test and quickboot64-test, on the final tree (see Tests). Boot tests that cover the branch:
- `make boot64-test`, `boot64-uefi-test`, `intremap64-test` and `aarch64-test`: EXPECT_SURVIVE wants survive's new lines - `100 open files renamed at once were kept as they became: kept` and `the open files moved before it were kept as they became: kept`.
- `make fsbench64-test`, `aarch64-tcc-test`, `aarch64-imaged-test`: pass, with no `[hold]` line in their logs (`grep -c '\[hold\]' build/fsbench64.log.* build/aarch64/tcc.log build/aarch64/imaged.log` - all 0).

Reviewed: the whole diff as a reviewer before the commit - every node keep and forget in the file service goes through `keep_node`/`forget_held` (open, take-back at a start, close, rename/remove in both the channel's and the ring's copy); the moves are taken after every request, so none is left for a later one; owed keeps are described when sent and skipped once closed; a forget owed replaces a keep owed and a keep is never sent after its node's forget (a node is out of `opened` before its forget); the loop's wait ends by the owed deadline and the top of the loop flushes even when the port is never idle; borrows of the service's fields are disjoint; init's wait for keeper is bounded (10 ticks, then not again until a send goes through) and only on QueueFull. Found and fixed: bug 1 (by the boot), and a leftover `alloc::string::String` changed by a replace in an unrelated line, put back. The diagnostic lines of the investigation are not in the commit. No capability added: the service sends on the hold it was given, init on its own channel to keeper.

By hand, in `make run64`:

| Type | You should see |
|---|---|
| `with files survive` | `100 open files renamed at once were kept as they became: kept`, `the open files moved before it were kept as they became: kept`, and no `[hold]` line |
| `fsbench` | its lines, and no `[hold] ... could not be kept` line |
