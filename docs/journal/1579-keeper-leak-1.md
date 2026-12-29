# keeper-leak-1 (L5 of stack-night-4): a KEEP or FORGET that finds a queue full waits, in order, and is never dropped - at init's forward to keeper, and at a service's forget

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2, TheKernel 6ac05e4d). TheTaaJ only: `servicefile/src/backlog.rs` (new), `servicefile/src/lib.rs`, `user/src/bin/init.rs` (`Keeper`), `user/src/hold.rs`, `user/src/bin/registry.rs`, and the loops of `user/src/bin/common/serve.rs`, `net.rs`, `display.rs`, `term.rs`. No kernel code, no IDL, no .service or .manifest.*

## Before starting (no rework)

- **The report** (`docs/stack/stack-night-4.md`, L5): intremap64's bridge boot, 19 minutes under load, ended with keeper holding 19 more channels (430 handles, then 449); fs said its burst line (`[fs] hold: N keeps and forgets waited for room in init's queue ...`) six times, against once in a passing boot; the quiet rerun passed. The lead given: keeps sent late and their forgets lost or out of order when init's queue is full (hold-rekeep-1).
- **hold-rekeep-1** (`docs/journal/1566-hold-rekeep-1.md`): the file service's node keeps and forgets owed and sent again (`fileserver::held::Owed`), and init's forward to keeper waiting for room within 10 ticks a pass. Its "Not done": watches', live queries', ports' and the power watch's forgets still through `Hold::forget`, "a forget refused dropped".
- No other branch on it (`git branch -r | grep -i -E 'keep|hold|leak'`: hold-rekeep-1, registry-hold-1, swapd-keep-1, tick-keep-1 - merged or other things).

## The cause

Read from the code, each step of a keep and a forget, from the service to keeper:

1. **The file service's node keeps and forgets** (`keep_node`, `forget_held`, `flush_keeps`; `Owed`): sound. Retried in the order owed; a forget owed replaces a keep owed under the same name (a keep never sent after its node's forget); a keep owed is described when sent, so one sent twice is the same record twice (keeper's KEEP replaces what is kept under the name: no second channel); the copies of a refused keep are closed (`try_keep`). A forget cannot overtake its keep: both go on the one hold channel, in order, and a keep not yet sent is replaced, not followed.
2. **init's forward to keeper** (`serve_hold` -> `Keeper::keep`/`forget` -> `send_kept`): **the leak.** init takes up to 32 of a hold's requests a wake and forwards each to keeper. One that found keeper's queue full waited for room within `KEEPER_ROOM_WAIT` (10 ticks) for the whole pass; once that was spent, every later send of the pass failed at once - and was dropped (`[init] keeper's queue stayed full: what was kept or let go just now is not`, said once). fs had sent it and its send had gone through, so fs never sends it again. A KEEP dropped is a record lost; **a FORGET dropped leaves keeper holding the copy of the client's channel for ever** - one channel more at the last `ps` for each. Under load keeper (one message a wake) is not run for 10 ticks easily; the six bursts are six times init's queue for fs was full, that is, init slow - and then keeper slow too. cfile's 300 opens and closes alone send 600 KEEPs and FORGETs in one burst.
3. **A service's other forgets** (`Hold::forget`): dropped without a word when init's queue for the service was full (`let _ = self.request(FORGET, ...)`). In fs these are the watches', live queries', ports', paged objects' and the power watch's forgets - on the same hold channel as the node bursts, so a watch closed during a burst lost its forget: a leak of the same kind. The same in display, net, term (their `Hold::forget`) and the registry (its own `Held::send` of `FORGET ns.N` when a program ends).

Not seen: the failing boot's log is on the tester's machine. The line that would tell 2 from 3 is init's `keeper's queue stayed full`, in the log of that boot (`grep -c "keeper's queue stayed full" build/intremap64.log*`); either one leaks, and both are fixed.

## Design

- **`servicefile::backlog`** (host-tested): `Backlog<M>`, messages that found no room, sent oldest first; `send` tries what waits first and puts the new one behind anything still waiting - never ahead. `Forgets`, a service's forgets by name, in order, once each, with hold-rekeep-1's wait (1 tick, doubling to 32 while none goes, 1 again after one went); `kept(name)` drops an owed forget once a KEEP of that name has been sent (keeper's KEEP replaces what is kept under a name, so the older forget must not follow it).
- **init** (`Keeper`): every KEEP and FORGET goes through `send_kept` into the backlog - sent at once if keeper's queue has room (within the pass's 10 ticks of waiting, as before), else kept with its handle copies and sent before anything later. Each pass sends what waits (`flush`, after the ALIVE ping, so the ping has its place). **While anything waits, init serves no hold**: the holds are left out of the pass's wait (and its wake is a tick away), and a hold's round of 32 stops. Their requests stay in the holds' queues; a service then finds its own queue full and waits (fs's `Owed`, the owed forgets below). So what waits in init is at most a request or two - the backlog is not a second unbounded queue. A TAKE or LIST first sends everything waiting (`settle`, up to a second whatever the pass's budget: its answer would be of before them), else is answered FAILED, as when keeper does not answer.
- **`Hold::forget`**: a forget refused for room is owed (`Forgets` in the hold, under a `taaj::sync::Mutex`: net's hold is shared between threads), sent before the hold's next request of any kind, and at its time by the service's loop (`flush_forgets`, `forgets_deadline`: fs, net, display, term). `keep`, `keep_checked`, `try_keep` drop the owed forget of their name once sent. `take` of a name whose forget is owed answers "nothing kept"; `list` leaves such names out.
- **The registry**: the same `Forgets` in its `Held` (`forget`, `flush_forgets`, its wake by `Held::wake`); `keep` sends owed forgets first.
- A forget refused for good (init's end gone) is dropped, as before: nothing is kept there any more.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| init and a full keeper queue | Wait, in order, and serve no hold meanwhile (the services wait) | Waiting longer and dropping later: a longer bound is still a bound, and a drop is still a leak; a sequence number per request: keeper only files what it is sent - nothing is reordered, only lost |
| What waits in init | The request, its handle copies included | Re-reading the hold later: a received message cannot be put back |
| A service's refused forget | Owed by name in `Hold`, for every holder | In fs only (`Owed`): display, net, term and the registry drop theirs too; threading `Owed` to the nine places fs forgets was more change for the same rule |
| A service's refused keep (not a node) | Round 2: owed too, with its copies, one owed a name - the newest asked in place of the older; at most KEEPS_MAX (256) keeps and HANDLES_OWED_MAX (192) handle copies in all, past them said (once a burst) and refused | Said and lost (round 1): the second review - init's turn-taking makes it more often, and a record lost is state lost at a restart; hold-rekeep-1's objection (copies held while they wait) is bounded by KEEPS_MAX |

## Bugs

1. **A FORGET forwarded by init was dropped when keeper's queue stayed full past the pass's 10 ticks**: keeper kept the client's channel for ever.
   - Evidence: L5 (keeper 430 -> 449 handles under load, six hold bursts); the code (`send_kept` gave Err, `forget` ignored it, `keep` closed the copies). Host: `backlog::tests::dropping_what_finds_no_room_leaks` - the old rule (drop what finds no room) with a burst of 32 opens and their 32 closes, keeper not running: 32 channels left kept; the same burst through `Backlog`: none.
   - Fix: `Backlog` in `Keeper`; no hold served while it waits.
   - Proof: `a_loaded_keeper_drops_nothing_and_keeps_nothing_closed` (300 opens and closes forwarded to a keeper filing 1, 3, 16, 32 or 64 a pass: nothing left kept, init never holds more than the one request it took); the mutant "no room drops the message" killed.
2. **A service's FORGET refused for room was dropped without a word** (fs's watches, live queries, ports, paged objects, power watch; display, net, term; the registry's namespaces).
   - Fix: owed forgets (`Forgets`) in `Hold` and the registry's `Held`.
   - Proof: `forgets_wait_in_order_once_each_and_back_off`, `a_keep_sent_takes_the_place_of_an_older_forget`, and their mutants.
3. **The test that a wrong change passed:** "a refused one stops the flush" survived the first mutant run - the test had nothing waiting after the refused message. Fix: a third message behind it. Proof: killed.

## Bugs found by review

The independent review (given the diff and the goal) found nothing blocking. Taken:

1. **A TAKE or LIST failed when anything still waited** (medium): init's callers take "no answer" much as "nothing kept" - `pair` would make a new channel for a kept one, and `let_go_of_hold` would list nothing and never let a given-up service's held channels go (this very leak). Fix: `Keeper::settle` sends what waits first, waiting for room up to `KEEPER_ANSWER_WAIT` (a second) whatever the pass's budget; only then is the TAKE refused.

Not taken, said: owed keeps and forgets live in the service's memory, so a service that crashes with some owed loses them (review 3; the next one takes back each name and finds the client's end closed). The first review's item 1 (a non-node KEEP refused for room is lost) was taken in round 2. On its item 4, round 1 said "no name is on both paths"; the second review showed a raw KEEP that was (fs's disk key, round 2's M1 below). What holds now: `try_keep`/`try_forget` (fs's `Owed`) carry only `node.N` and the last life's `watch.N`/`live.N` at a start, whose numbers this life never uses again (`ids_past`); every other keep and forget in a process goes through the one owed list.

## Round 2: the second review

The coordinator's second independent review of c8b252bde: no deadlock, the core sound, four medium findings and some low ones. All fixed:

1. **M1: fs's disk key went past the owed list.** fs finds its hold twice (its lock's and the served tree's), each `Hold` with its own owed list then; `keep_key` sent a raw KEEP of `volume.key` after a log-in. A FORGET of the key owed before it (refused for room) went after it at the next flush, and keeper let the new key go: the next restart of fs asked for a log-in again. Fix: one owed list a process (a static in `hold.rs`: a process has one hold); `keep_key` through `Hold::keep_checked` (its copies wiped: `request` and the owed payloads wipe their bytes); `reopen_kept` flushes first, asks for a log-in if the key's keep or forget is still owed, and waits for room for its TAKE. Raw KEEP/FORGET senders on hold channels, searched (`keeper::KEEP`, `keeper::FORGET`, `hold_request(`, `.channel()`): fs's key (fixed) and the registry, which has its own channel and list (now `Owed` too).
2. **M2: init's TAKE or LIST went into a full keeper queue** once the backlog was empty, and failed: `let_go_of_hold` listed nothing. Fix: `servicefile::backlog::settle` - what waits, then the request itself, each waiting for room until KEEPER_ANSWER_WAIT (`Keeper::ask`).
3. **M3: the lowest hold first.** The kernel's wait gives the lowest ready handle; while init gated the holds, each freed turn went to the lowest busy one, and net's, the registry's, display's queues filled - their KEEPs lost, a TAKE timing out. Fix: `Turns` (the holds listed from the one after the last served, around); a service's TAKE and LIST wait for room within ANSWER_WAIT (`Hold::ask`); and non-node keeps are owed now, not lost: `servicefile::backlog::Owed` holds one op a name, keep or forget, the newest asked in place of the older (keeper files only the last: a KEEP replaces, a FORGET lets go), while anything is owed new ones go behind; `take` answers an owed name from what is owed, `list` merges it.
4. **M4: a given-up service's hold** could still hold KEEPs when `let_go_of_hold` listed and forgot, served after it - kept for ever. Fix: `let_go_of_hold` reads and drops what is in the hold's queue first (its process has ended: nothing more comes).
5. **Lows:** an ALIVE that found keeper's queue full is said again next pass, not ALIVE_EVERY later (`alive` says whether it went; `alive_once` waits for room for the one-shot limits before a shutdown or a long wait); "keeper refused" said once until a send goes through; owed keeps bounded (KEEPS_MAX), forgets by the names (a `BTreeMap`, no O(n^2)); keep, forget and the owed list's flush under one lock (net's threads).

The re-review of round 2 (independent, the diff only) found nothing blocking; taken: M4's skip of given-up holds dropped - after a failed relaunch at a resume a service is given up without `let_go_of_hold`, and its hold would have gone unserved (draining at the let-go is enough); `reopen_kept`'s wait bounded by its deadline; comments (`try_forget`'s callers, `refused_said`); a test of a keep refused at the bound while a forget is owed under its name. Said, not changed: `keep_checked` is true for an owed keep, which a refusal for good (init's end gone) can still drop later; `take` of an owed keep hands the caller a copy of its bytes, unwiped like any answer.

## Round 3: the third review

The re-review of 7c5342ee1: M1-M4 and the lows fixed, no deadlock; one medium left:

1. **The owed keeps could fill the process's handle table.** KEEPS_MAX was 1024, the kernel's HANDLES_MAX (1024 a process); a keep holds up to 8 copies, so 128 owed keeps would have left net, display, term or the registry no handle for a channel or a copy - under the very load they wait in. Fix: `Owed` counts the copies each keep holds (`owe`'s `handles`); at most HANDLES_OWED_MAX (192, a compile-time check that it is at most a quarter of HANDLES_MAX) in all, and KEEPS_MAX 256 keeps; a keep past either is refused - its copies closed, said once until the list empties (`Hold`, the registry). Test `the_handles_owed_keeps_hold_are_bounded` (8-handle keeps stop at 24; one in place of an owed keep counted against the bound less the old one's; a forget frees its keep's handles; sent or refused, none counted); 6 mutants on the bound, all killed (no handle bound; `>=`; a replaced keep's handles not counted out; handles not added; not taken off; no keep-count bound).
2. Small: `take` of an owed keep whose handles cannot be copied is said, and an Err for `take_answered`'s callers - not "nothing kept"; its bytes are a copy that is the caller's, as an answer's are, and the one secret kept (fs's disk key) is never taken there (`reopen_kept` asks for a log-in while it is owed): written where it is; the registry's `try_send` (one caller) folded into `send`.

## Tests

- **Host:** `cargo test --release` in `servicefile/`: 84 + 9 pass. `backlog::tests` (11; round 3's: the handles owed keeps hold bounded): a loaded keeper drops nothing and keeps nothing closed; the old rule leaks, the backlog does not; the order given is kept; a message never goes ahead of one waiting; one refused for good given back and the rest go on; owed ones in order, one a name, backing off; the newest under a name takes the place of the older (a keep's payload given back); keeps bounded, forgets not, the bound whole again once sent, a keep refused at the bound leaving the forget owed; settle sends what waits, then the request, waiting for room for each; turns serve every busy hold.
- **Hand mutants, round 2: 18, all killed** (one survived first - keeps not uncounted when sent - and the bound test now owes KEEPS_MAX again after the flush): a keep past the bound accepted; one in place of an owed keep refused at the bound; the older under a name not taken out; its payload not given back; the deadline moved by each owe; keeps not counted; never doubling; no ceiling; always doubling; a refused keep reported sent; keeps not uncounted; settle's request sent while some wait; no wait for the request's own room; no wait at all; no turns; turns starting at the one served; the backlog dropping what finds no room; the new message tried while some wait.
- **Hand mutants, round 1, 14, all killed:** the new message tried while some wait; no room drops it (the old rule); no flush first; a refused one stops the flush; a refused one not given back; a forget owed twice; the deadline moved by each owe; `kept` a no-op; never doubling; no ceiling; always doubling; sent not counted; `owes` always false; no deadline. init's and the services' side (gating the holds, `settle`, the loops' deadlines) are not host-testable: proved by reading and the boots.
- **Boots, round 3:** `make quickboot64-test` and `make e1000-64-tcp-test` (net's take-back): both passed; `[net] taken back from the last one: sockets 2, listeners 1; gone 0` at each of its three restarts.
- **Boots, round 2** (x86_64 under KVM, one at a time in this worktree):
  - `make intremap64-test` passed; the bridge boot: fs's bursts (225 and 33 keeps and forgets waited, up to 70 ms), keeper **430 handles at both `ps`**.
  - `make boot64-test` passed (smp64 with it): fs's burst of 225; poisoned's restarts `0 gone`, survive's `1 gone` and its two lines `kept`; keeper 428 at both `ps`.
  - `make e1000-64-tcp-test` passed (net's take-back): `[net] taken back from the last one: sockets 2, listeners 1; gone 0` at each of its three restarts.
  - `make crypt-restart64-test` passed (fs's disk key, M1): `one log-in unlocked the disk; fs restarted and killed, and each time opened it again with the key in its hold, no log-in asked`.
  - `make quickboot64-test` passed.
  - After the re-review's fixes (init, fs, hold.rs), crypt-restart64-test and quickboot64-test again: both passed (no log-in asked at fs's restarts).
- **Boots, round 1**, on round 1's tree (`settle` included), one at a time in this worktree:
  - `make intremap64-test` passed (its four boots). **The bridge boot ran the new path:** `[init] keeper's queue is full: 1 kept or let go wait for room, and the services' holds wait meanwhile` three times - each a request that found keeper's queue still full after the pass's wait, which before this branch was dropped - beside fs's `[fs] hold: 226 keeps and forgets waited ..., up to 80 ms` and `7 ... up to 10 ms`; keeper **430 handles at both `ps`**, no channel left over.
  - `make boot64-test` passed (smp64 with it, 20, 2 and 1 CPUs): `[fs] hold: 225 keeps and forgets waited ..., up to 70 ms`; poisoned's restarts `0 gone`, survive's `111 open files and directories, 2 watches ...; 1 gone` (its removed file, as designed) and `100 open files renamed at once were kept as they became: kept`; keeper 428 handles at both `ps`.
  - `make quickboot64-test` passed (before and after the review's fix).
- No .service or .manifest changed; no IDL.

## Not done

- **Owed keeps and forgets die with their service** (a crash with some owed): the next one takes back each name and finds the client's end closed.
- **The registry's TAKEs at a start** are sent without waiting (init may be waiting on it): one refused for room is not asked again - as before.
- **A deterministic boot test of the full queue:** no knob makes keeper's or init's queue small, and keeper cannot be held still from a program. The host model is the test; a knob would be a kernel change.
- `keeper.alive` still sends plainly: one ping a pass, sent before what waits.

## The goals

- Nothing kept through a restart is let go of twice, or not at all: every FORGET reaches keeper, after its KEEP.
- A full queue makes the service wait, never lose a request.

## Testing note

Booted here: round 3 - quickboot64-test and e1000-64-tcp-test; round 2 - intremap64-test, boot64-test (with smp64-test), e1000-64-tcp-test, crypt-restart64-test and quickboot64-test, all passed; round 1 - intremap64-test, boot64-test and quickboot64-test (its bridge boot said init's backlog three times and ended with keeper's handles as it began). See Tests. Also cover it: `crypt-restart64-test` and its AArch64 copy (the disk key through the hold), `e1000-64-tcp-test` (net's take-back burst). Boot tests that cover the branch: every boot's check-boot compares the first and last `ps` (keeper's handles); `make intremap64-test`, `boot64-test` (survive: fs restarted with 100 open files renamed at once), `quickboot64-test`, `fsbench64-test` (bursts of keeps), and any test that restarts a held service.

Reviewed: the whole diff by an independent reviewer (see Bugs found by review), and by me before it: every KEEP and FORGET from init goes through `send_kept`; no hold is received while anything waits; TAKE and LIST settle first; the `RefCell` and `Mutex` borrows are not nested (`try_kept` does not touch the backlog, `request` does not take the hold's lock); a handle copy is closed only when refused for good.

By hand, in `make run64`:

| Type | You should see |
|---|---|
| `ps` before and after `with files survive` | keeper's handle count the same |
| `fsbench` | its lines, then keeper's count at `ps` as before it |
