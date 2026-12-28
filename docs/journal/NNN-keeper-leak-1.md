# keeper-leak-1 (L5 of stack-night-4): a KEEP or FORGET that finds a queue full waits, in order, and is never dropped - at init's forward to keeper, and at a service's forget

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2, TheKernel 6ac05e4d). TheTaaJ only: `servicefile/src/backlog.rs` (new), `servicefile/src/lib.rs`, `user/src/bin/init.rs` (`Keeper`), `user/src/hold.rs`, `user/src/bin/registry.rs`, and the loops of `user/src/bin/common/serve.rs`, `net.rs`, `display.rs`, `term.rs`. No kernel code, no IDL, no .service or .manifest.*

## Before starting (no rework)

- **The report** (`docs/stack/stack-night-4.md`, L5): intremap64's bridge boot, 19 minutes under load, ended with keeper holding 19 more channels (430 handles, then 449); fs said its burst line (`[fs] hold: N keeps and forgets waited for room in init's queue ...`) six times, against once in a passing boot; the quiet rerun passed. The lead given: keeps sent late and their forgets lost or out of order when init's queue is full (hold-rekeep-1).
- **hold-rekeep-1** (`docs/journal/NNN-hold-rekeep-1.md`): the file service's node keeps and forgets owed and sent again (`fileserver::held::Owed`), and init's forward to keeper waiting for room within 10 ticks a pass. Its "Not done": watches', live queries', ports' and the power watch's forgets still through `Hold::forget`, "a forget refused dropped".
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
| A service's refused keep (not a node) | As before: said, not kept (see Not done) | Owing it with its handle copies: hold-rekeep-1 rejected holding copies while they wait; a lost keep is a lost record at a restart, not a channel held for ever |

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

Not taken, said: a service's non-node KEEP refused for room is still said and not kept (review 1, below); owed forgets live in the service's memory, so a service that crashes with some owed loses them (review 3; the next one takes back each name and finds the client's end closed); `try_keep`/`try_forget` do not look at `Hold`'s owed forgets - no name is on both paths (node names only through fs's `Owed`).

## Tests

- **Host:** `cargo test --release` in `servicefile/`: 80 + 9 pass. New, `backlog::tests` (7): a loaded keeper drops nothing and keeps nothing closed; the old rule leaks, the backlog does not; the order given is kept; a message never goes ahead of one waiting (room that comes between two tries goes to the oldest); one refused for good given back and the rest go on; forgets in order, once each, backing off; a keep sent takes the place of an older forget.
- **Hand mutants, 14, all killed:** the new message tried while some wait; no room drops it (the old rule); no flush first; a refused one stops the flush; a refused one not given back; a forget owed twice; the deadline moved by each owe; `kept` a no-op; never doubling; no ceiling; always doubling; sent not counted; `owes` always false; no deadline. init's and the services' side (gating the holds, `settle`, the loops' deadlines) are not host-testable: proved by reading and the boots.
- **Boots** (x86_64 under KVM, on the shared machine), on the final tree (`settle` included), one at a time in this worktree:
  - `make intremap64-test` passed (its four boots). **The bridge boot ran the new path:** `[init] keeper's queue is full: 1 kept or let go wait for room, and the services' holds wait meanwhile` three times - each a request that found keeper's queue still full after the pass's wait, which before this branch was dropped - beside fs's `[fs] hold: 226 keeps and forgets waited ..., up to 80 ms` and `7 ... up to 10 ms`; keeper **430 handles at both `ps`**, no channel left over.
  - `make boot64-test` passed (smp64 with it, 20, 2 and 1 CPUs): `[fs] hold: 225 keeps and forgets waited ..., up to 70 ms`; poisoned's restarts `0 gone`, survive's `111 open files and directories, 2 watches ...; 1 gone` (its removed file, as designed) and `100 open files renamed at once were kept as they became: kept`; keeper 428 handles at both `ps`.
  - `make quickboot64-test` passed (before and after the review's fix).
- No .service or .manifest changed; no IDL.

## Not done

- **A service's non-node KEEP refused for room** (fs's watches, live queries, ports, the power watch; net's sockets and listeners; display's and term's records) is said and not kept, as before - now more often, since init leaves the holds unserved while keeper's queue is full. A record lost at a restart, not a channel held for ever; owing it would mean holding its handle copies.
- **A deterministic boot test of the full queue:** no knob makes keeper's or init's queue small, and keeper cannot be held still from a program. The host model is the test; a knob would be a kernel change.
- `keeper.alive` still sends plainly: one ping a pass, sent before what waits.

## The goals

- Nothing kept through a restart is let go of twice, or not at all: every FORGET reaches keeper, after its KEEP.
- A full queue makes the service wait, never lose a request.

## Testing note

Booted here: intremap64-test, boot64-test (with smp64-test) and quickboot64-test, all passed (see Tests); intremap64's bridge boot said init's backlog three times and ended with keeper's handles as it began. Boot tests that cover the branch: every boot's check-boot compares the first and last `ps` (keeper's handles); `make intremap64-test`, `boot64-test` (survive: fs restarted with 100 open files renamed at once), `quickboot64-test`, `fsbench64-test` (bursts of keeps), and any test that restarts a held service.

Reviewed: the whole diff by an independent reviewer (see Bugs found by review), and by me before it: every KEEP and FORGET from init goes through `send_kept`; no hold is received while anything waits; TAKE and LIST settle first; the `RefCell` and `Mutex` borrows are not nested (`try_kept` does not touch the backlog, `request` does not take the hold's lock); a handle copy is closed only when refused for good.

By hand, in `make run64`:

| Type | You should see |
|---|---|
| `ps` before and after `with files survive` | keeper's handle count the same |
| `fsbench` | its lines, then keeper's count at `ps` as before it |
